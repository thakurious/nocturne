//! Tick (hexapod walker). Body follows the nav grid via `nocturne_ai::nav::PathFollower`; the six legs are
//! placed procedurally: predictive, velocity-adjusted foot "homes" (Blueprint Bin
//! `animate-characters/procedural-animation`, PhilS94 spider-IK: schedule a step when a planted foot
//! drifts too far from a moving home point) raycast onto the real ground, alternating tripod gait
//! (`gameplay-ai-feel-level.md` Brief 3.5 / S22), two-bone analytic IK (law of cosines + pole vector,
//! `geom::two_bone_ik`) from the hip sockets using `PartLibrary::scalars`. See
//! `docs/guide-notes/wave3-machines.md`.

use crate::geom::{compose, two_bone_ik, Spring1, SpringAngle};
use crate::parts::PartTables;
use crate::perceive::{self, PLAYER_ID};
use kestrel_proto::{EnemyHost, EnemyKind, EntityId, EntityView, GameEvent, TracerKind, Vec3};
use nocturne_ai::nav::{FollowParams, PathFollower};
use nocturne_ai::perception::{AwarenessState, Perceiver};
use nocturne_core::{Quat, Rng, Transform};

pub const MAX_HEALTH: f32 = 90.0;
const WALK_SPEED: f32 = 3.0;
const STALK_SPEED: f32 = 1.8;
const CHARGE_SPEED: f32 = 4.0;
const POUNCE_SPEED: f32 = 8.5;
const POUNCE_LAUNCH_ANGLE: f32 = 0.61; // ~35 deg
const GRAVITY: f32 = 9.81;
const STEP_HEIGHT: f32 = 0.16;
const STEP_LEN: f32 = 0.35;
const STEP_THRESHOLD_FRAC: f32 = 0.6;
/// The authored `walker.rest_stance_radius` (0.98 m) puts the hip-to-ground distance at ~97% of
/// `leg_upper_len + leg_lower_len` even standing still, leaving almost no room for a stride's sway
/// before the two-bone IK has to compress; stand narrower than the asset's own rest pose so normal
/// walking stays comfortably within reach (see `docs/guide-notes/wave3-machines.md`).
const STANCE_FRAC: f32 = 0.55;
const FIRST_SHOT_GUARD_S: f32 = 0.85;
const WINDUP_POUNCE_S: f32 = 0.5; // brief: pounce always telegraphed >= 0.45 s
const WINDUP_BURST_S: f32 = 0.35;
const RECOVER_S: f32 = 0.8;
const POUNCE_RANGE: (f32, f32) = (3.0, 6.0);
const BURST_RANGE: (f32, f32) = (6.0, 20.0);
const POUNCE_COOLDOWN: f32 = 3.0;
const BURST_COOLDOWN: f32 = 2.0;
const BURST_SHOTS: u32 = 3;
const BURST_SPACING: f32 = 0.15;
const CONTACT_RADIUS: f32 = 1.3;
const POUNCE_DAMAGE: f32 = 22.0;
const BURST_DAMAGE: f32 = 6.0;

/// hip0..hip5 go FL, ML, BL, BR, MR, FR (see `nocturne_procgen::meshkit::kit::machines::walker`'s doc
/// comment); the alternating tripod groups are the two sets that form a stable triangle each.
const GROUP_A: [usize; 3] = [0, 4, 2]; // front-left, middle-right, back-left
const GROUP_B: [usize; 3] = [5, 1, 3]; // front-right, middle-left, back-right

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Patrol,
    Stalk,
    Search,
    WindupPounce,
    WindupBurst,
    Pounce,
    Fire(u32),
    Recover,
}

#[derive(Clone, Copy, Debug)]
struct Leg {
    hip_idx: usize,
    group: u8,
    world_pos: Vec3,
    planted: bool,
    swing_from: Vec3,
    swing_to: Vec3,
    swing_t: f32,
    swing_dur: f32,
}

pub struct Tick {
    pub id: EntityId,
    pub pos: Vec3,
    pub prev_pos: Vec3,
    pub rot: Quat,
    pub prev_rot: Quat,
    pub health: f32,
    vel_xz: Vec3,
    yaw: f32,
    height_spring: Spring1,
    pitch_spring: SpringAngle,
    roll_spring: SpringAngle,
    legs: [Leg; 6],
    swinging_group: Option<u8>,
    head_yaw: SpringAngle,
    state: State,
    timer: f32,
    cooldown_pounce: f32,
    cooldown_burst: f32,
    pounce_vel: Vec3,
    perceiver: Perceiver,
    since_detected: f32,
    alert_broadcast: bool,
    follower: PathFollower,
    path_scratch: Vec<Vec3>,
    repath_timer: f32,
    dest: Vec3,
    patrol_idx: usize,
    rng: Rng,
    tint_hurt: f32,
    pending_impulse: Vec3,
    body_height_seed: f32,
}

impl Tick {
    pub fn new(id: EntityId, pos: Vec3, parts: &PartTables, seed: u64) -> Self {
        let sight = perceive::sight_cfg(45.0, 75f32.to_radians(), 45f32.to_radians());
        let hearing = perceive::hearing_cfg(1.0);
        let awareness = perceive::awareness_cfg(0.6, 0.25, 0.15, 10.0);
        let mut legs = [Leg { hip_idx: 0, group: 0, world_pos: pos, planted: true, swing_from: pos, swing_to: pos, swing_t: 0.0, swing_dur: 0.3 }; 6];
        for (k, leg) in legs.iter_mut().enumerate() {
            let hip_local = parts.walker.socket(&format!("hip{k}"));
            let hip_world = compose(Transform::from_pos(pos), hip_local);
            let out = (hip_world.rot * Vec3::X).normalize_or_zero();
            let out = if out == Vec3::ZERO { Vec3::X } else { out };
            // `pos.y` is ground + body_height (the caller's job, see `EnemySystem::spawn`): approximate
            // the ground right under the foot the same way, so the very first rest pose does not start
            // with every foot floating at HIP height (that bug cascaded into wild body/foot motion for
            // the first ~40 ticks while `finish_pose`'s height spring fought to correct it).
            let ground_approx = pos.y - parts.body_height;
            let stance_xz = hip_world.pos + Vec3::new(out.x, 0.0, out.z) * (parts.rest_stance_radius * STANCE_FRAC);
            let stance = Vec3::new(stance_xz.x, ground_approx, stance_xz.z);
            *leg = Leg {
                hip_idx: k,
                group: if GROUP_A.contains(&k) {
                    debug_assert!(!GROUP_B.contains(&k), "hip {k} cannot be in both tripod groups");
                    0
                } else {
                    debug_assert!(GROUP_B.contains(&k), "hip {k} missing from both tripod groups");
                    1
                },
                world_pos: stance,
                planted: true,
                swing_from: stance,
                swing_to: stance,
                swing_t: 0.0,
                swing_dur: 0.3,
            };
        }
        Self {
            id,
            pos,
            prev_pos: pos,
            rot: Quat::IDENTITY,
            prev_rot: Quat::IDENTITY,
            health: MAX_HEALTH,
            vel_xz: Vec3::ZERO,
            yaw: 0.0,
            height_spring: Spring1::snap(parts.body_height),
            pitch_spring: SpringAngle::default(),
            roll_spring: SpringAngle::default(),
            legs,
            swinging_group: None,
            head_yaw: SpringAngle::default(),
            state: State::Patrol,
            timer: 0.0,
            cooldown_pounce: 0.0,
            cooldown_burst: 0.0,
            pounce_vel: Vec3::ZERO,
            perceiver: Perceiver::new(sight, hearing, awareness, seed),
            since_detected: 1e9,
            alert_broadcast: false,
            follower: PathFollower::new(FollowParams { radius: 0.5, arrive_radius: 0.8, ..FollowParams::default() }),
            path_scratch: Vec::new(),
            repath_timer: 0.0,
            dest: pos,
            patrol_idx: 0,
            rng: Rng::new(seed ^ 0x71CC),
            tint_hurt: 0.0,
            pending_impulse: Vec3::ZERO,
            body_height_seed: parts.body_height,
        }
    }

    pub fn health_fraction(&self) -> f32 {
        (self.health / MAX_HEALTH).clamp(0.0, 1.0)
    }

    pub fn perceiver_mut(&mut self) -> &mut Perceiver {
        &mut self.perceiver
    }

    /// Accumulate a knock-back impulse; used as the death debris's initial velocity bias.
    pub fn apply_hit(&mut self, impulse: Vec3) {
        self.pending_impulse += impulse;
    }

    fn speed_mult(&self) -> f32 {
        // limps when badly hurt
        0.55 + 0.45 * self.health_fraction().clamp(0.0, 1.0)
    }

    pub fn tick(&mut self, host: &mut dyn EnemyHost, parts: &PartTables, passive: bool, neighbours: &[Vec3], dt: f32) -> Option<Vec3> {
        self.prev_pos = self.pos;
        self.prev_rot = self.rot;
        let target = host.player();

        let was_alerted = perceive::state(&self.perceiver) >= AwarenessState::Alert;
        let fwd = self.rot * Vec3::NEG_Z;
        let gain = perceive::perceive(&mut self.perceiver, host, self.pos + Vec3::Y * 0.5, fwd, 45.0, dt, passive);
        let aw = perceive::state(&self.perceiver);
        if aw >= AwarenessState::Alert {
            self.since_detected += dt;
        } else {
            self.since_detected = 0.0;
        }
        let mut ping = None;
        if aw >= AwarenessState::Alert && !was_alerted {
            host.emit(GameEvent::EnemyAlert { kind: EnemyKind::Tick, id: self.id, pos: self.pos });
        }
        if aw >= AwarenessState::Alert && !self.alert_broadcast {
            self.alert_broadcast = true;
            ping = Some(self.pos);
        } else if aw < AwarenessState::Suspicious {
            self.alert_broadcast = false;
        }
        if was_alerted && aw < AwarenessState::Suspicious {
            host.emit(GameEvent::EnemyLostTarget { kind: EnemyKind::Tick, id: self.id, pos: self.pos });
        }

        self.cooldown_pounce = (self.cooldown_pounce - dt).max(0.0);
        self.cooldown_burst = (self.cooldown_burst - dt).max(0.0);

        self.decide(host, aw, gain > 0.0, &target, passive, dt);
        let mut desired_xz = self.locomote(host, dt);
        if desired_xz != Vec3::ZERO && !neighbours.is_empty() {
            let sep = nocturne_ai::steering::separation(self.pos, neighbours.iter().copied(), 1.6, self.current_speed());
            desired_xz = (desired_xz + sep).clamp_length_max(self.current_speed());
        }
        self.integrate_body(host, parts, desired_xz, dt);
        self.step_gait(host, parts, dt);
        self.update_head(&target);
        if !passive {
            self.act(host, parts, &target, dt);
        }
        ping
    }

    fn decide(&mut self, host: &mut dyn EnemyHost, aw: AwarenessState, visible: bool, target: &kestrel_proto::PlayerTarget, passive: bool, _dt: f32) {
        if matches!(self.state, State::WindupPounce | State::WindupBurst | State::Pounce | State::Fire(_) | State::Recover) {
            return; // committed to the current action
        }
        let dist = (self.pos - target.pos).length();
        let los = host.line_clear(self.pos + Vec3::Y * 0.5, target.eye);
        if passive || aw < AwarenessState::Suspicious {
            self.state = State::Patrol;
            let pts = host.patrol_points();
            if !pts.is_empty() {
                if (self.pos - pts[self.patrol_idx % pts.len()]).length() < 1.5 {
                    self.patrol_idx = (self.patrol_idx + 1) % pts.len();
                }
                self.dest = pts[self.patrol_idx % pts.len()];
            }
            return;
        }
        if aw < AwarenessState::Alert || !visible {
            self.state = State::Search;
            self.dest = perceive::search_point(&self.perceiver).unwrap_or(target.pos);
            return;
        }
        // Alert/Combat and currently visible.
        let ready = self.since_detected >= FIRST_SHOT_GUARD_S;
        if ready && los && dist >= POUNCE_RANGE.0 && dist <= POUNCE_RANGE.1 && self.cooldown_pounce <= 0.0 {
            self.state = State::WindupPounce;
            self.timer = WINDUP_POUNCE_S;
            host.emit(GameEvent::EnemyWindup { kind: EnemyKind::Tick, id: self.id, pos: self.pos, lead: WINDUP_POUNCE_S });
            return;
        }
        if ready && los && dist > BURST_RANGE.0 && dist <= BURST_RANGE.1 && self.cooldown_burst <= 0.0 {
            self.state = State::WindupBurst;
            self.timer = WINDUP_BURST_S;
            host.emit(GameEvent::EnemyWindup { kind: EnemyKind::Tick, id: self.id, pos: self.pos, lead: WINDUP_BURST_S });
            return;
        }
        self.state = State::Stalk;
        // stalk toward the preferred band, slightly off-axis so several Ticks do not stack on one line
        let to_tick = (self.pos - target.pos).normalize_or_zero();
        let side = if (self.id.0 & 1) == 0 { 1.0 } else { -1.0 };
        let ang = side * 0.5;
        let dir = Quat::from_rotation_y(ang) * to_tick;
        self.dest = target.pos + dir * (BURST_RANGE.0 * 0.8);
    }

    fn locomote(&mut self, host: &mut dyn EnemyHost, dt: f32) -> Vec3 {
        match self.state {
            State::WindupPounce | State::WindupBurst | State::Fire(_) | State::Recover => return Vec3::ZERO,
            State::Pounce => return Vec3::ZERO, // integrated separately (ballistic)
            _ => {}
        }
        self.repath_timer -= dt;
        let need_replan = !self.follower.has_path() || self.repath_timer <= 0.0 || (self.follower.goal().unwrap_or(self.dest) - self.dest).length() > 2.0;
        if need_replan {
            self.path_scratch.clear();
            if host.find_path(self.pos, self.dest, &mut self.path_scratch) {
                self.follower.set_path(&self.path_scratch, 0);
            } else if let Some(p) = host.nearest_walkable(self.dest, 6.0) {
                self.path_scratch.clear();
                if host.find_path(self.pos, p, &mut self.path_scratch) {
                    self.follower.set_path(&self.path_scratch, 0);
                }
            }
            self.repath_timer = 0.6 + self.rng.range(0.0, 0.2);
        }
        let speed = self.current_speed() ;
        let out = self.follower.update(None, self.pos, speed, dt);
        if out.status == nocturne_ai::nav::FollowStatus::Idle || out.status == nocturne_ai::nav::FollowStatus::Arrived {
            return Vec3::ZERO;
        }
        nocturne_ai::steering::follow_path(self.pos, &out, speed, 4.0, dt)
    }

    fn current_speed(&self) -> f32 {
        // only Patrol/Search/Stalk ever call this from `locomote` (every other state returns early with
        // zero desired velocity); CHARGE_SPEED is reserved for a future "closing in fast" sub-state and
        // intentionally unused here so a missing match arm cannot silently fall back to it again.
        let base = match self.state {
            State::Patrol | State::Search => WALK_SPEED,
            State::Stalk => STALK_SPEED,
            State::WindupPounce | State::WindupBurst | State::Pounce | State::Fire(_) | State::Recover => CHARGE_SPEED,
        };
        base * self.speed_mult()
    }

    fn integrate_body(&mut self, host: &mut dyn EnemyHost, parts: &PartTables, desired_xz: Vec3, dt: f32) {
        match self.state {
            State::Pounce => {
                self.pos += self.pounce_vel * dt;
                self.pounce_vel.y -= GRAVITY * dt;
                self.yaw = self.vel_xz_to_yaw();
                let ground = host.ground_height(self.pos.x, self.pos.z);
                if self.pos.y <= ground + 0.05 {
                    self.pos.y = ground;
                    let d = (self.pos - host.player().pos).length();
                    if d <= CONTACT_RADIUS {
                        host.damage_player(POUNCE_DAMAGE, self.pos);
                    }
                    self.state = State::Recover;
                    self.timer = RECOVER_S;
                    self.cooldown_pounce = POUNCE_COOLDOWN + self.rng.range(-0.3, 0.3);
                    self.snap_legs_to_ground(host, parts);
                }
                self.finish_pose(host);
                return;
            }
            State::WindupPounce | State::WindupBurst | State::Fire(_) | State::Recover => {
                self.vel_xz = Vec3::ZERO;
                self.finish_pose(host);
                return;
            }
            _ => {}
        }
        // acceleration-limited horizontal integration (no turn-rate limit needed: ORCA/path already
        // produce a smooth heading, and a hexapod can reorient faster than it can translate).
        let accel = 10.0 * self.speed_mult();
        let dv = (desired_xz - self.vel_xz).clamp_length_max(accel * dt);
        self.vel_xz = (self.vel_xz + dv).clamp_length_max(self.current_speed().max(0.2));
        self.pos += self.vel_xz * dt;
        if self.vel_xz.length() > 0.2 {
            self.yaw = self.vel_xz_to_yaw();
        }
        self.finish_pose(host);
    }

    fn vel_xz_to_yaw(&self) -> f32 {
        let v = if self.state == State::Pounce { self.pounce_vel } else { self.vel_xz };
        if v.x.abs() + v.z.abs() < 1e-4 {
            self.yaw
        } else {
            v.x.atan2(v.z) * -1.0 + std::f32::consts::PI
        }
    }

    /// Body height/tilt from the planted feet and the ground normal; spring-smoothed (Brief 3.2/3.5).
    fn finish_pose(&mut self, host: &dyn EnemyHost) {
        let mut sum_y = 0.0;
        let mut n = 0.0;
        for leg in &self.legs {
            if leg.planted {
                sum_y += leg.world_pos.y;
                n += 1.0;
            }
        }
        let feet_y = if n > 0.0 { sum_y / n } else { host.ground_height(self.pos.x, self.pos.z) };
        self.height_spring.update(feet_y + self.body_height_scalar(), 0.1, 1.0 / 60.0);
        self.pos.y = self.height_spring.x;

        let normal = host.ground_normal(self.pos.x, self.pos.z);
        let forward = Quat::from_rotation_y(self.yaw) * Vec3::NEG_Z;
        let right = Quat::from_rotation_y(self.yaw) * Vec3::X;
        let pitch_goal = (-normal.dot(forward)).clamp(-1.0, 1.0).asin();
        let roll_goal = normal.dot(right).clamp(-1.0, 1.0).asin();
        self.pitch_spring.update(pitch_goal, 0.12, 1.0 / 60.0);
        self.roll_spring.update(roll_goal, 0.12, 1.0 / 60.0);

        self.rot = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch_spring.x) * Quat::from_rotation_z(-self.roll_spring.x);
        self.tint_hurt = (1.0 - self.health_fraction()).clamp(0.0, 1.0);
    }

    fn body_height_scalar(&self) -> f32 {
        self.body_height_seed
    }

    fn step_gait(&mut self, host: &mut dyn EnemyHost, parts: &PartTables, dt: f32) {
        if matches!(self.state, State::Pounce | State::WindupPounce) {
            return; // airborne / coiling: feet stay as last planted (tucked look handled in `views`)
        }
        let yaw_root = Transform { pos: self.pos, rot: Quat::from_rotation_y(self.yaw), scale: Vec3::ONE };
        let speed = self.vel_xz.length().max(0.3);
        let swing_dur = (STEP_LEN / speed).clamp(0.1, 0.6);
        let lead_time = swing_dur * 0.5;

        // At the authored rest stance the hip-to-foot distance is already ~97% of `leg_upper_len +
        // leg_lower_len` (almost no margin), so a stride's lead/velocity offset alone can push a foot
        // target past the leg's physical reach; the two-bone IK then has to compress it, and since that
        // compression depends on the hip's own (moving) position, a foot that is nominally "planted"
        // would visibly creep as the body walks underneath it. Clamp every foot target's distance from
        // its hip to a safe fraction of reach so gait targets always stay solidly reachable.
        let max_leg_reach = (parts.leg_upper_len + parts.leg_lower_len) * 0.92;

        for k in 0..6 {
            let hip_local = parts.walker.socket(&format!("hip{k}"));
            let hip_world = compose(yaw_root, hip_local);
            let out = (hip_world.rot * Vec3::X).normalize_or_zero();
            let out = if out == Vec3::ZERO { Vec3::X } else { out };
            let home_xz = hip_world.pos + Vec3::new(out.x, 0.0, out.z) * (parts.rest_stance_radius * STANCE_FRAC) + self.vel_xz * lead_time;
            let ground_y = ground_at(host, home_xz.x, home_xz.z);
            let mut home = Vec3::new(home_xz.x, ground_y, home_xz.z);
            let from_hip = home - hip_world.pos;
            if from_hip.length() > max_leg_reach {
                home = hip_world.pos + from_hip.normalize() * max_leg_reach;
            }

            let leg = &mut self.legs[k];
            if leg.planted {
                let drift = (leg.world_pos - home).length();
                let hip_to_foot = (leg.world_pos - hip_world.pos).length();
                let group_free = self.swinging_group.map_or(true, |g| g == leg.group);
                // Step either because the stride carried the stance far from its moving home point, or
                // because the (fixed) planted foot is approaching the hip's own max reach as the body
                // walks underneath/past it — the second case matters even when `drift` is still small.
                // Proactively at 80% of reach so a leg normally steps well before it is ever in trouble.
                let should_step = drift > parts.rest_stance_radius * STANCE_FRAC * STEP_THRESHOLD_FRAC || hip_to_foot > max_leg_reach * 0.8;
                // Hard safety override: if waiting for the other tripod group would stretch this leg
                // past its *physical* max reach, step anyway. Losing strict single-group alternation for
                // one tick is far better than a foot that has to render stretched/compressed because the
                // gait scheduler made it wait too long (which is what produced multi-metre single-tick
                // "teleports" before this override existed — see docs/guide-notes/wave3-machines.md).
                let urgent = hip_to_foot > max_leg_reach * 0.99;
                if should_step && (group_free || urgent) {
                    leg.planted = false;
                    leg.swing_from = leg.world_pos;
                    leg.swing_to = home;
                    leg.swing_t = 0.0;
                    // An overdue step can be a backlog of several nominal strides' worth of distance; the
                    // nominal duration (sized for one stride) would make it fly across that distance far
                    // too fast. Cap the effective foot speed instead of the duration.
                    const MAX_FOOT_SPEED: f32 = 6.0;
                    let dist = (home - leg.swing_from).length();
                    leg.swing_dur = swing_dur.max(dist / MAX_FOOT_SPEED);
                    if group_free {
                        self.swinging_group = Some(leg.group);
                    }
                }
            } else {
                // `swing_to` stays fixed for the whole swing (set once above, at trigger). Retargeting it
                // every tick toward the live, still-moving `home` was tried and made things worse: lerping
                // from a fixed `swing_from` to a *moving* `swing_to` with a smoothstep weight that grows
                // over the swing compounds the home's own drift into the interpolation (its effective
                // speed keeps accelerating through the swing instead of staying bounded). A fixed target
                // reached by a fixed-duration ease is what actually stays smooth.
                leg.swing_t += dt / leg.swing_dur.max(1e-3);
                if leg.swing_t >= 1.0 {
                    leg.world_pos = leg.swing_to;
                    leg.planted = true;
                    let my_group = leg.group;
                    let landed_at = leg.world_pos;
                    let surface = host.ground_surface(landed_at.x, landed_at.z);
                    host.emit(GameEvent::EnemyStep { kind: EnemyKind::Tick, pos: landed_at, surface });
                    if !self.legs.iter().any(|l| l.group == my_group && !l.planted) {
                        self.swinging_group = None;
                    }
                } else {
                    let t = leg.swing_t.clamp(0.0, 1.0);
                    let s = t * t * (3.0 - 2.0 * t); // smoothstep horizontal
                    let xz = leg.swing_from.lerp(leg.swing_to, s);
                    let y = leg.swing_from.y + (leg.swing_to.y - leg.swing_from.y) * t + STEP_HEIGHT * (std::f32::consts::PI * t).sin();
                    leg.world_pos = Vec3::new(xz.x, y, xz.z);
                }
            }
        }
    }

    /// After landing a pounce: replant every leg exactly where the IK already has it (a resting tuck
    /// just above the ground), so gait resumes without a frame of popping.
    fn snap_legs_to_ground(&mut self, host: &dyn EnemyHost, parts: &PartTables) {
        let yaw_root = Transform { pos: self.pos, rot: Quat::from_rotation_y(self.yaw), scale: Vec3::ONE };
        for k in 0..6 {
            let hip_local = parts.walker.socket(&format!("hip{k}"));
            let hip_world = compose(yaw_root, hip_local);
            let out = (hip_world.rot * Vec3::X).normalize_or_zero();
            let out = if out == Vec3::ZERO { Vec3::X } else { out };
            let p = hip_world.pos + Vec3::new(out.x, 0.0, out.z) * (parts.rest_stance_radius * STANCE_FRAC);
            let y = ground_at(host, p.x, p.z);
            let leg = &mut self.legs[k];
            leg.world_pos = Vec3::new(p.x, y, p.z);
            leg.planted = true;
        }
        self.swinging_group = None;
    }

    fn update_head(&mut self, target: &kestrel_proto::PlayerTarget) {
        let to = target.pos - self.pos;
        let local = Quat::from_rotation_y(-self.yaw) * to;
        let goal = local.x.atan2(-local.z).clamp(-70f32.to_radians(), 70f32.to_radians());
        self.head_yaw.update(goal, 0.12, 1.0 / 60.0);
    }

    fn act(&mut self, host: &mut dyn EnemyHost, parts: &PartTables, target: &kestrel_proto::PlayerTarget, dt: f32) {
        self.timer -= dt;
        match self.state {
            State::WindupPounce => {
                if self.timer <= 0.0 {
                    let launch = self.pos + Vec3::Y * (self.body_height_seed * 0.3);
                    let predicted = target.pos + target.vel * 0.25;
                    let d = Vec3::new(predicted.x - launch.x, 0.0, predicted.z - launch.z);
                    let dist = d.length().max(0.2);
                    let dir_xz = d / dist;
                    self.pounce_vel = dir_xz * (POUNCE_SPEED * POUNCE_LAUNCH_ANGLE.cos()) + Vec3::Y * (POUNCE_SPEED * POUNCE_LAUNCH_ANGLE.sin());
                    self.pos = launch;
                    self.state = State::Pounce;
                }
            }
            State::WindupBurst => {
                if self.timer <= 0.0 {
                    self.state = State::Fire(0);
                    self.timer = 0.0;
                }
            }
            State::Fire(n) => {
                if self.timer <= 0.0 {
                    let muzzle = compose(Transform::from_pos_rot(self.pos, self.rot), parts.walker.socket("muzzle")).pos;
                    let spread = 0.03 + 0.02 * n as f32;
                    let jitter = Vec3::new(self.rng.range(-1.0, 1.0), self.rng.range(-0.3, 0.3), self.rng.range(-1.0, 1.0)) * spread;
                    let dir = (target.eye - muzzle + jitter).normalize_or_zero();
                    host.fire_hitscan(self.id, TracerKind::Pellet, muzzle, dir, BURST_DAMAGE);
                    host.emit(GameEvent::EnemyShot { kind: EnemyKind::Tick, id: self.id, muzzle, dir });
                    if n + 1 >= BURST_SHOTS {
                        self.state = State::Stalk;
                        self.cooldown_burst = BURST_COOLDOWN + self.rng.range(-0.2, 0.2);
                    } else {
                        self.state = State::Fire(n + 1);
                        self.timer = BURST_SPACING;
                    }
                }
            }
            State::Recover => {
                if self.timer <= 0.0 {
                    self.state = State::Stalk;
                }
            }
            _ => {}
        }
    }

    pub fn die(&mut self, host: &mut dyn EnemyHost, parts: &PartTables) {
        let impulse = self.pending_impulse;
        host.emit(GameEvent::EnemyDied { kind: EnemyKind::Tick, id: self.id, pos: self.pos });
        let root = Transform::from_pos_rot(self.pos, self.rot);
        for &(name, _) in &parts.walker.parts {
            if name == "leg_upper" || name == "leg_lower" || name == "foot" {
                continue; // legs are spawned per-instance below (6 copies of one shared mesh each)
            }
            let local = parts.walker.socket(name);
            let world = compose(root, local);
            let (half, mass) = parts.walker.debris_size(name);
            scatter_debris(host, &mut self.rng, parts.walker.model(name), world, self.pos, impulse, half, mass);
        }
        for leg in &self.legs {
            let hip_local = parts.walker.socket(&format!("hip{}", leg.hip_idx));
            let hip_world = compose(root, hip_local);
            let ik = two_bone_ik(hip_world.pos, leg.world_pos, parts.leg_upper_len, parts.leg_lower_len, hip_world.rot * Vec3::X);
            let (half_u, mass_u) = parts.walker.debris_size("leg_upper");
            scatter_debris(host, &mut self.rng, parts.walker.model("leg_upper"), Transform::from_pos_rot(hip_world.pos, ik.upper_rot), self.pos, impulse, half_u, mass_u);
            let (half_l, mass_l) = parts.walker.debris_size("leg_lower");
            scatter_debris(host, &mut self.rng, parts.walker.model("leg_lower"), Transform::from_pos_rot(ik.knee, ik.lower_rot), self.pos, impulse, half_l, mass_l);
            let (half_f, mass_f) = parts.walker.debris_size("foot");
            scatter_debris(host, &mut self.rng, parts.walker.model("foot"), Transform::from_pos_rot(leg.world_pos, ik.lower_rot), self.pos, impulse, half_f, mass_f);
        }
    }

    pub fn views(&self, parts: &PartTables, out: &mut Vec<EntityView>) {
        let root = Transform { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
        let prev_root = Transform { pos: self.prev_pos, rot: self.prev_rot, scale: Vec3::ONE };
        let tint = [1.0, 1.0 - self.tint_hurt * 0.5, 1.0 - self.tint_hurt * 0.6, 1.0];
        let push = |out: &mut Vec<EntityView>, name: &str, local: Transform, emissive: f32| {
            let world = compose(root, local);
            let prev = compose(prev_root, local);
            out.push(EntityView { id: self.id, model: parts.walker.model(name), pos: world.pos, rot: world.rot, prev_pos: prev.pos, prev_rot: prev.rot, scale: 1.0, emissive, tint, flags: 0 });
        };
        push(out, "body", Transform::IDENTITY, 0.0);
        push(out, "frame", Transform::IDENTITY, 0.0);
        push(out, "abdomen", Transform::IDENTITY, 0.0);
        let alert = self.perceiver.awareness(PLAYER_ID).map(|a| a.level).unwrap_or(0.0);
        push(out, "core", Transform::IDENTITY, 2.5 * (0.4 + 0.6 * alert));
        let head_rot = Quat::from_rotation_y(self.head_yaw.x);
        let head_pivot = Vec3::new(0.0, 0.02, -0.46);
        push(out, "head", Transform::from_pos_rot(head_pivot, head_rot), 0.0);
        push(out, "eye", Transform::from_pos_rot(head_pivot, head_rot), 3.0 * (0.4 + 0.6 * alert));
        push(out, "mandible_l", Transform::from_pos(head_pivot + Vec3::new(-0.07, -0.05, -0.27)), 0.0);
        push(out, "mandible_r", Transform::from_pos(head_pivot + Vec3::new(0.07, -0.05, -0.27)), 0.0);

        for leg in &self.legs {
            let hip_local = parts.walker.socket(&format!("hip{}", leg.hip_idx));
            let hip_world = compose(root, hip_local);
            // the foot mesh itself spans from the ankle down to the ground contact (`foot_len`), so the
            // two-bone chain (upper+lower) should reach the ANKLE, not the ground point directly.
            let ground_target = self.leg_target(leg);
            let ankle_target = ground_target + Vec3::Y * parts.foot_len;
            let ik = two_bone_ik(hip_world.pos, ankle_target, parts.leg_upper_len, parts.leg_lower_len, hip_world.rot * Vec3::X);
            let hip_prev = compose(prev_root, hip_local);
            let ik_prev = two_bone_ik(hip_prev.pos, ankle_target, parts.leg_upper_len, parts.leg_lower_len, hip_prev.rot * Vec3::X);
            let ankle = hip_world.pos + (ik.knee - hip_world.pos) + ik.lower_rot * (Vec3::NEG_Y * parts.leg_lower_len);
            let ankle_prev = hip_prev.pos + (ik_prev.knee - hip_prev.pos) + ik_prev.lower_rot * (Vec3::NEG_Y * parts.leg_lower_len);
            out.push(EntityView { id: self.id, model: parts.walker.model("leg_upper"), pos: hip_world.pos, rot: ik.upper_rot, prev_pos: hip_prev.pos, prev_rot: ik_prev.upper_rot, scale: 1.0, emissive: 0.0, tint, flags: 0 });
            out.push(EntityView { id: self.id, model: parts.walker.model("leg_lower"), pos: ik.knee, rot: ik.lower_rot, prev_pos: ik_prev.knee, prev_rot: ik_prev.lower_rot, scale: 1.0, emissive: 0.0, tint, flags: 0 });
            out.push(EntityView { id: self.id, model: parts.walker.model("foot"), pos: ankle, rot: ik.lower_rot, prev_pos: ankle_prev, prev_rot: ik_prev.lower_rot, scale: 1.0, emissive: 0.0, tint, flags: 0 });
        }
    }

    /// Current IK target for a leg: its ground position normally, or a tucked point near the hip while
    /// airborne/coiling (keeps the same IK code path live in every state, so it never has to special-case
    /// around a missing target and can never NaN).
    fn leg_target(&self, leg: &Leg) -> Vec3 {
        if matches!(self.state, State::Pounce | State::WindupPounce) {
            let root = Transform { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
            root.pos + Vec3::new(0.0, -self.body_height_seed * 0.55, 0.0) + (leg.world_pos - root.pos).normalize_or_zero() * 0.25
        } else {
            leg.world_pos
        }
    }
}

fn ground_at(host: &dyn EnemyHost, x: f32, z: f32) -> f32 {
    let mut g = host.ground_height(x, z);
    if let Some(hit) = host.raycast(Vec3::new(x, g + 3.0, z), Vec3::NEG_Y, 10.0, false) {
        g = g.max(hit.point.y);
    }
    g
}

fn scatter_debris(host: &mut dyn EnemyHost, rng: &mut Rng, model: kestrel_proto::Model, world: Transform, body_center: Vec3, impulse: Vec3, half: Vec3, mass: f32) {
    let outward = (world.pos - body_center).normalize_or_zero();
    let outward = if outward == Vec3::ZERO { rng.unit_sphere() } else { outward };
    let lin = impulse * 0.12 + outward * rng.range(1.0, 3.5) + Vec3::Y * rng.range(0.5, 2.0);
    let ang = rng.unit_sphere() * rng.range(1.5, 6.0);
    host.spawn_debris(model, world.pos, world.rot, lin, ang, half, mass);
}

