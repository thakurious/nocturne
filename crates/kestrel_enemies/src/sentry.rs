//! Sentry (fixed turret). Sweeps its arc, locks on with a visible brightening laser, then fires accurate
//! hitscan bursts; rate-limited yaw/pitch (`geom::move_toward_angle`) rather than a free-spinning gimbal.
//! Numbers (sweep period/arc, lock delay, slew caps) from `docs/references/gameplay-ai-feel-level.md`
//! Brief 3.5 / section 4.2, reconciled with `docs/WAVE3.md`'s health table.

use crate::geom::{compose, move_toward_angle, SpringAngle};
use crate::parts::PartTables;
use crate::perceive::{self, PLAYER_ID};
use kestrel_proto::{BeamKind, BeamView, EnemyHost, EnemyKind, EntityId, EntityView, GameEvent, LightView, TracerKind, Vec3};
use nocturne_ai::perception::{AwarenessState, Perceiver};
use nocturne_ai::steering::pursue;
use nocturne_core::{Quat, Rng, Transform};

pub const MAX_HEALTH: f32 = 160.0;
const YAW_RATE: f32 = 90f32.to_radians();
const PITCH_RATE: f32 = 90f32.to_radians();
const SWEEP_ARC: f32 = 60f32.to_radians(); // +/- from the rest facing (120 deg total, Brief 3.5)
const SWEEP_PERIOD: f32 = 8.0;
const LOCK_DELAY_S: f32 = 0.6;
const LOCK_LOST_GRACE_S: f32 = 0.5;
const BURST_ROUNDS: u32 = 5;
const BURST_RATE: f32 = 8.0; // rounds/s
const ROUND_DAMAGE: f32 = 7.0;
const COOLDOWN_S: f32 = 1.2;
const SEARCH_SWEEP_S: f32 = 4.0;
const FIRST_SHOT_GUARD_S: f32 = 0.8; // brief: >= 0.8 s sight -> first shot at 30 m daylight
const LEAD_BULLET_SPEED: f32 = 220.0;
const ACCURACY_START: f32 = 4f32.to_radians();
const ACCURACY_END: f32 = 1f32.to_radians();
const ACCURACY_RAMP_S: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Sweep,
    Acquire,
    Burst(u32),
    Cooldown,
    Search,
}

pub struct Sentry {
    pub id: EntityId,
    pub pos: Vec3,
    pub rest_yaw: f32,
    yaw: SpringAngle,
    pitch: SpringAngle,
    yaw_goal: f32,
    pitch_goal: f32,
    pub health: f32,
    state: State,
    timer: f32,
    perceiver: Perceiver,
    since_detected: f32,
    alert_broadcast: bool,
    accuracy_timer: f32,
    rng: Rng,
    tint_hurt: f32,
    pending_impulse: Vec3,
    prev_yaw: f32,
    prev_pitch: f32,
}

impl Sentry {
    pub fn new(id: EntityId, pos: Vec3, rest_yaw: f32, seed: u64) -> Self {
        let sight = perceive::sight_cfg(55.0, 45f32.to_radians(), 35f32.to_radians());
        let hearing = perceive::hearing_cfg(1.0);
        let awareness = perceive::awareness_cfg(0.8, 0.3, 0.12, 6.0);
        Self {
            id,
            pos,
            rest_yaw,
            yaw: SpringAngle { x: rest_yaw, v: 0.0 },
            pitch: SpringAngle::default(),
            yaw_goal: rest_yaw,
            pitch_goal: 0.0,
            health: MAX_HEALTH,
            state: State::Sweep,
            timer: 0.0,
            perceiver: Perceiver::new(sight, hearing, awareness, seed),
            since_detected: 1e9,
            alert_broadcast: false,
            accuracy_timer: 0.0,
            rng: Rng::new(seed ^ 0x5E27),
            tint_hurt: 0.0,
            pending_impulse: Vec3::ZERO,
            prev_yaw: rest_yaw,
            prev_pitch: 0.0,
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

    pub fn yaw_now(&self) -> f32 {
        self.yaw.x
    }

    fn aim_dir(&self, yaw: f32, pitch: f32) -> Vec3 {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        Vec3::new(sy * cp, sp, -cy * cp)
    }

    pub fn tick(&mut self, host: &mut dyn EnemyHost, parts: &PartTables, passive: bool, dt: f32) -> Option<Vec3> {
        self.prev_yaw = self.yaw.x;
        self.prev_pitch = self.pitch.x;
        let target = host.player();
        let eye = compose(Transform::from_pos_rot(self.pos, Quat::from_rotation_y(self.yaw.x)), parts.turret.socket("pitch_pivot")).pos;

        let was_alerted = perceive::state(&self.perceiver) >= AwarenessState::Alert;
        let cur_dir = self.aim_dir(self.yaw.x, self.pitch.x);
        let gain = perceive::perceive(&mut self.perceiver, host, eye, cur_dir, 55.0, dt, passive);
        let aw = perceive::state(&self.perceiver);
        if aw >= AwarenessState::Alert {
            self.since_detected += dt;
        } else {
            self.since_detected = 0.0;
        }
        let mut ping = None;
        if aw >= AwarenessState::Alert && !was_alerted {
            host.emit(GameEvent::EnemyAlert { kind: EnemyKind::Sentry, id: self.id, pos: self.pos });
        }
        if aw >= AwarenessState::Alert && !self.alert_broadcast {
            self.alert_broadcast = true;
            ping = Some(self.pos);
        } else if aw < AwarenessState::Suspicious {
            self.alert_broadcast = false;
        }

        let los_now = host.line_clear(eye, target.eye) && gain > 0.0;
        self.decide(host, aw, los_now, &target, passive, dt);
        self.slew(parts, &target, dt);
        self.tint_hurt = (1.0 - self.health_fraction()).clamp(0.0, 1.0);
        if !passive {
            self.act(host, &target, dt);
        }
        ping
    }

    fn decide(&mut self, host: &mut dyn EnemyHost, aw: AwarenessState, los_now: bool, target: &kestrel_proto::PlayerTarget, passive: bool, dt: f32) {
        if passive || aw < AwarenessState::Suspicious {
            if !matches!(self.state, State::Sweep) {
                self.state = State::Sweep;
            }
            return;
        }
        match self.state {
            State::Sweep | State::Search => {
                if aw >= AwarenessState::Alert && los_now {
                    self.state = State::Acquire;
                    self.timer = 0.0;
                    self.accuracy_timer = 0.0;
                    host.emit(GameEvent::EnemyWindup { kind: EnemyKind::Sentry, id: self.id, pos: self.pos, lead: LOCK_DELAY_S });
                } else if self.state == State::Sweep && aw >= AwarenessState::Suspicious {
                    self.state = State::Search;
                    self.timer = SEARCH_SWEEP_S;
                } else if self.state == State::Search {
                    self.timer -= dt;
                    if self.timer <= 0.0 {
                        self.state = State::Sweep;
                        host.emit(GameEvent::EnemyLostTarget { kind: EnemyKind::Sentry, id: self.id, pos: self.pos });
                    }
                }
            }
            State::Acquire => {
                if los_now {
                    self.timer += dt;
                    let ready = self.since_detected >= FIRST_SHOT_GUARD_S;
                    if self.timer >= LOCK_DELAY_S && ready {
                        self.state = State::Burst(0);
                        self.timer = 0.0;
                    }
                } else {
                    self.timer -= dt;
                    if self.timer < -LOCK_LOST_GRACE_S {
                        self.state = State::Search;
                        self.timer = SEARCH_SWEEP_S;
                        host.emit(GameEvent::EnemyLostTarget { kind: EnemyKind::Sentry, id: self.id, pos: self.pos });
                    }
                }
            }
            State::Burst(_) => {
                if !los_now {
                    self.timer -= dt;
                    if self.timer < -LOCK_LOST_GRACE_S {
                        self.state = State::Cooldown;
                        self.timer = COOLDOWN_S;
                    }
                }
            }
            State::Cooldown => {
                self.timer -= dt;
                if self.timer <= 0.0 {
                    self.state = if los_now { State::Acquire } else { State::Sweep };
                    self.timer = 0.0;
                    self.accuracy_timer = 0.0;
                }
            }
        }
        let _ = target;
    }

    fn slew(&mut self, parts: &PartTables, target: &kestrel_proto::PlayerTarget, dt: f32) {
        match self.state {
            State::Sweep => {
                let t = (self.timer_phase(dt)).sin();
                self.yaw_goal = self.rest_yaw + t * SWEEP_ARC;
                self.pitch_goal = 0.0;
            }
            State::Search => {
                self.yaw_goal = self.rest_yaw + (self.timer_phase(dt) * 1.5).sin() * SWEEP_ARC;
            }
            State::Acquire | State::Burst(_) | State::Cooldown => {
                let eye = compose(Transform::from_pos_rot(self.pos, Quat::from_rotation_y(self.yaw.x)), Transform::from_pos(Vec3::new(0.0, 1.30, 0.0))).pos;
                let lead = pursue(eye, LEAD_BULLET_SPEED, target.pos, target.vel);
                let to = lead - self.pos;
                self.yaw_goal = to.x.atan2(-to.z);
                let horiz = Vec3::new(to.x, 0.0, to.z).length().max(1e-3);
                self.pitch_goal = (to.y / horiz).atan().clamp(parts.pitch_min, parts.pitch_max);
            }
        }
        self.yaw.x = move_toward_angle(self.yaw.x, self.yaw_goal, YAW_RATE * dt);
        self.pitch.x = move_toward_angle(self.pitch.x, self.pitch_goal, PITCH_RATE * dt);
    }

    fn timer_phase(&mut self, dt: f32) -> f32 {
        self.timer += dt;
        std::f32::consts::TAU * self.timer / SWEEP_PERIOD
    }

    fn act(&mut self, host: &mut dyn EnemyHost, target: &kestrel_proto::PlayerTarget, dt: f32) {
        if matches!(self.state, State::Acquire | State::Burst(_)) {
            self.accuracy_timer += dt;
        }
        if let State::Burst(n) = self.state {
            self.timer -= dt;
            if self.timer <= 0.0 {
                let t = (self.accuracy_timer / ACCURACY_RAMP_S).clamp(0.0, 1.0);
                let cone = ACCURACY_START + (ACCURACY_END - ACCURACY_START) * t;
                let dir_base = self.aim_dir(self.yaw.x, self.pitch.x);
                let jitter = Vec3::new(self.rng.range(-1.0, 1.0), self.rng.range(-1.0, 1.0), self.rng.range(-1.0, 1.0)) * cone;
                let dir = (dir_base + jitter).normalize_or_zero();
                let muzzle = self.pos + dir_base * 0.3 + Vec3::Y * 1.3;
                host.fire_hitscan(self.id, TracerKind::SentryRound, muzzle, dir, ROUND_DAMAGE);
                host.emit(GameEvent::EnemyShot { kind: EnemyKind::Sentry, id: self.id, muzzle, dir });
                if n + 1 >= BURST_ROUNDS {
                    self.state = State::Cooldown;
                    self.timer = COOLDOWN_S;
                } else {
                    self.state = State::Burst(n + 1);
                    self.timer = 1.0 / BURST_RATE;
                }
            }
        }
        let _ = target;
    }

    pub fn die(&mut self, host: &mut dyn EnemyHost, parts: &PartTables) {
        let impulse = self.pending_impulse;
        host.emit(GameEvent::EnemyDied { kind: EnemyKind::Sentry, id: self.id, pos: self.pos });
        let base_root = Transform::from_pos(self.pos);
        let yaw_root = Transform::from_pos_rot(self.pos, Quat::from_rotation_y(self.yaw.x));
        let pitch_root = compose(yaw_root, Transform::from_pos(Vec3::new(0.0, 0.35, 0.0)) ); // approx offset to pitch trunnion above yaw pivot
        for &(name, _) in &parts.turret.parts {
            let root = match name {
                "base" => base_root,
                "yaw" => yaw_root,
                _ => pitch_root,
            };
            let local = parts.turret.socket(name);
            let world = compose(root, local);
            let (half, mass) = parts.turret.debris_size(name);
            let outward = (world.pos - self.pos).normalize_or_zero();
            let outward = if outward == Vec3::ZERO { self.rng.unit_sphere() } else { outward };
            let lin = impulse * 0.1 + outward * self.rng.range(1.0, 3.0) + Vec3::Y * self.rng.range(0.5, 2.0);
            let ang = self.rng.unit_sphere() * self.rng.range(1.0, 5.0);
            host.spawn_debris(parts.turret.model(name), world.pos, world.rot, lin, ang, half, mass);
        }
    }

    pub fn views(&self, parts: &PartTables, out: &mut Vec<EntityView>, beams: &mut Vec<BeamView>, lights: &mut Vec<LightView>, host: &dyn EnemyHost) {
        let yaw_root = Transform::from_pos_rot(self.pos, Quat::from_rotation_y(self.yaw.x));
        let yaw_prev = Transform::from_pos_rot(self.pos, Quat::from_rotation_y(self.prev_yaw));
        let pitch_local = parts.turret.socket("pitch_pivot");
        let pitch_rot = Quat::from_rotation_x(-self.pitch.x);
        let pitch_world = compose(yaw_root, Transform { pos: pitch_local.pos, rot: pitch_rot, scale: Vec3::ONE });
        let pitch_world_prev = compose(yaw_prev, Transform { pos: pitch_local.pos, rot: Quat::from_rotation_x(-self.prev_pitch), scale: Vec3::ONE });

        let tint = [1.0, 1.0 - self.tint_hurt * 0.5, 1.0 - self.tint_hurt * 0.6, 1.0];
        let base_world = compose(Transform::from_pos(self.pos), parts.turret.socket("base"));
        out.push(EntityView { id: self.id, model: parts.turret.model("base"), pos: base_world.pos, rot: base_world.rot, prev_pos: base_world.pos, prev_rot: base_world.rot, scale: 1.0, emissive: 0.0, tint, flags: 0 });
        let yaw_world = compose(yaw_root, parts.turret.socket("yaw"));
        let yaw_world_prev = compose(yaw_prev, parts.turret.socket("yaw"));
        out.push(EntityView { id: self.id, model: parts.turret.model("yaw"), pos: yaw_world.pos, rot: yaw_world.rot, prev_pos: yaw_world_prev.pos, prev_rot: yaw_world_prev.rot, scale: 1.0, emissive: 0.0, tint, flags: 0 });
        let pitch_part = compose(pitch_world, Transform::IDENTITY);
        let pitch_part_prev = compose(pitch_world_prev, Transform::IDENTITY);
        out.push(EntityView { id: self.id, model: parts.turret.model("pitch"), pos: pitch_part.pos, rot: pitch_part.rot, prev_pos: pitch_part_prev.pos, prev_rot: pitch_part_prev.rot, scale: 1.0, emissive: 0.0, tint, flags: 0 });
        out.push(EntityView { id: self.id, model: parts.turret.model("sensor_body"), pos: pitch_part.pos, rot: pitch_part.rot, prev_pos: pitch_part_prev.pos, prev_rot: pitch_part_prev.rot, scale: 1.0, emissive: 0.0, tint, flags: 0 });
        let lock_level = self.lock_brightness();
        // idle glow rises with general suspicion even before a lock (same "eye brightens" language as
        // the Wasp/Tick), then the lock sequence takes over and dominates.
        let alert = self.perceiver.awareness(PLAYER_ID).map(|a| a.level).unwrap_or(0.0);
        let glow = lock_level.max(alert * 0.4);
        out.push(EntityView { id: self.id, model: parts.turret.model("sensor"), pos: pitch_part.pos, rot: pitch_part.rot, prev_pos: pitch_part_prev.pos, prev_rot: pitch_part_prev.rot, scale: 1.0, emissive: 3.0 * (0.3 + 0.7 * glow), tint, flags: 0 });

        if lock_level > 0.0 {
            let muzzle_world = compose(yaw_root, parts.turret.socket("muzzle"));
            let to = pitch_world.rot * Vec3::NEG_Z;
            let max_t = 80.0;
            let end = host.raycast(muzzle_world.pos, to, max_t, true).map(|h| h.point).unwrap_or(muzzle_world.pos + to * max_t);
            beams.push(BeamView { kind: BeamKind::SentryLaser, from: muzzle_world.pos, to: end, intensity: lock_level });
            lights.push(LightView { pos: muzzle_world.pos, color: [1.0, 0.35 + 0.65 * lock_level, 0.2 * (1.0 - lock_level)], intensity: 1.5 * lock_level, radius: 8.0, spot: Some((to, 0.05, 0.1)), casts_shadow: false });
        }
    }

    fn lock_brightness(&self) -> f32 {
        match self.state {
            State::Acquire => (self.timer / LOCK_DELAY_S).clamp(0.0, 1.0),
            State::Burst(_) | State::Cooldown => 1.0,
            _ => 0.0,
        }
    }
}
