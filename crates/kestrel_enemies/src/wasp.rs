//! Wasp (hover drone). Flight model: `nocturne_ai::steering::Vehicle3` (thrust-limited accel, turn-rate
//! limited heading) plus whisker obstacle probes and separation from other Wasps; banking/bob/altitude
//! band from `docs/references/gameplay-ai-feel-level.md` Brief 3.5. States: Patrol -> Investigate ->
//! Engage (strafe + burst fire) -> Reposition (break LOS when hurt) -> dies into debris immediately
//! (the sim's physics tumbles the parts; see `EnemySystem::damage`).

use crate::geom::{compose, look_rotation, Spring1};
use crate::parts::PartTables;
use crate::perceive::{self, PLAYER_ID};
use kestrel_proto::{EnemyHost, EnemyKind, EntityId, EntityView, GameEvent, LightView, ProjectileKind, Vec3};
use nocturne_ai::perception::{AwarenessState, Perceiver};
use nocturne_ai::steering::{predictive_avoid, pursue, Arbiter, Neighbor, Strafe, StrafeParams, Vehicle3, WhiskerParams, Whiskers};
use nocturne_core::{Quat, Rng, Transform};

pub const MAX_HEALTH: f32 = 40.0;
const CRUISE_SPEED: f32 = 7.0;
const STRAFE_SPEED: f32 = 9.0;
const MAX_ACCEL: f32 = 14.0;
const TURN_RATE: f32 = std::f32::consts::FRAC_PI_2 * 2.4; // ~220 deg/s
const HOVER_AGL_MIN: f32 = 3.0;
const HOVER_AGL_MAX: f32 = 8.0;
const SEPARATION_RADIUS: f32 = 2.2;
const FIRST_SHOT_GUARD_S: f32 = 0.85; // fairness target: WAVE3 brief asks for >= 0.8 s sight->first shot
const BOLT_SPEED: f32 = 14.0; // slow and readable: dodgeable by strafing at engagement range
const BURST_COUNT: u32 = 3;
const BURST_SPACING: f32 = 0.22;
const BURST_COOLDOWN: f32 = 2.2;
const TELEGRAPH_S: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Patrol,
    Investigate,
    Engage,
    Reposition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FireState {
    Idle,
    Telegraph,
    Burst(u32),
    Cooldown,
}

pub struct Wasp {
    pub id: EntityId,
    pub pos: Vec3,
    pub prev_pos: Vec3,
    pub rot: Quat,
    pub prev_rot: Quat,
    pub health: f32,
    vel: Vec3,
    vehicle_vel: Vec3,
    /// Horizontal heading, tracked independently of `rot`'s pitch/roll (see `integrate`'s comment: deriving
    /// facing from the already-tilted body would feed pitch back into itself).
    yaw: f32,
    roll: Spring1,
    pitch: Spring1,
    bob_phase: f32,
    eye_yaw: f32,
    eye_pitch: f32,
    state: State,
    patrol_idx: usize,
    patrol_wait: f32,
    perceiver: Perceiver,
    since_detected: f32,
    alert_broadcast: bool,
    fire: FireState,
    fire_timer: f32,
    strafe: Strafe,
    whiskers: Whiskers,
    rng: Rng,
    tint_hurt: f32,
    pending_impulse: Vec3,
}

impl Wasp {
    pub fn new(id: EntityId, pos: Vec3, seed: u64) -> Self {
        let sight = perceive::sight_cfg(60.0, 60f32.to_radians(), 45f32.to_radians());
        let hearing = perceive::hearing_cfg(1.0);
        let awareness = perceive::awareness_cfg(0.8, 0.3, 0.12, 8.0);
        Self {
            id,
            pos,
            prev_pos: pos,
            rot: Quat::IDENTITY,
            prev_rot: Quat::IDENTITY,
            health: MAX_HEALTH,
            vel: Vec3::ZERO,
            vehicle_vel: Vec3::ZERO,
            yaw: 0.0,
            roll: Spring1::default(),
            pitch: Spring1::default(),
            bob_phase: nocturne_core::rng::hash01(id.0, 0, 0xB0B) * std::f32::consts::TAU,
            eye_yaw: 0.0,
            eye_pitch: 0.0,
            state: State::Patrol,
            patrol_idx: 0,
            patrol_wait: 0.0,
            perceiver: Perceiver::new(sight, hearing, awareness, seed),
            since_detected: 1e9,
            alert_broadcast: false,
            fire: FireState::Idle,
            fire_timer: 0.0,
            strafe: Strafe::new(seed ^ 0x5A5),
            whiskers: Whiskers::new(WhiskerParams { length: 10.0, ..WhiskerParams::default() }),
            rng: Rng::new(seed),
            tint_hurt: 0.0,
            pending_impulse: Vec3::ZERO,
        }
    }

    pub fn health_fraction(&self) -> f32 {
        (self.health / MAX_HEALTH).clamp(0.0, 1.0)
    }

    /// For `EnemySystem`'s cross-machine alert propagation (feeds a `Voice` noise chirp to this
    /// Wasp's perceiver when a nearby machine just spotted the player).
    pub fn perceiver_mut(&mut self) -> &mut Perceiver {
        &mut self.perceiver
    }

    /// Accumulate a knock-back impulse; used as the death debris's initial velocity bias.
    pub fn apply_hit(&mut self, impulse: Vec3) {
        self.pending_impulse += impulse;
    }

    fn forward(&self) -> Vec3 {
        self.rot * Vec3::NEG_Z
    }

    /// Returns `Some(alert_ping_pos)` the first tick this Wasp newly reaches Alert/Combat (for the
    /// system's cross-machine alert propagation).
    pub fn tick(&mut self, host: &mut dyn EnemyHost, passive: bool, neighbours: &[Vec3], dt: f32) -> Option<Vec3> {
        self.prev_pos = self.pos;
        self.prev_rot = self.rot;
        let target = host.player();

        let was_alerted = perceive::state(&self.perceiver) >= AwarenessState::Alert;
        let fwd = self.forward();
        let gain = perceive::perceive(&mut self.perceiver, host, self.pos, fwd, 60.0, dt, passive);
        let aw_state = perceive::state(&self.perceiver);
        if aw_state >= AwarenessState::Alert {
            self.since_detected += dt;
        } else {
            self.since_detected = 0.0;
        }
        let mut ping = None;
        if aw_state >= AwarenessState::Alert && !was_alerted {
            host.emit(GameEvent::EnemyAlert { kind: EnemyKind::Wasp, id: self.id, pos: self.pos });
        }
        if aw_state >= AwarenessState::Alert && !self.alert_broadcast {
            self.alert_broadcast = true;
            ping = Some(self.pos);
        } else if aw_state < AwarenessState::Suspicious {
            self.alert_broadcast = false;
        }
        if was_alerted && aw_state < AwarenessState::Suspicious {
            host.emit(GameEvent::EnemyLostTarget { kind: EnemyKind::Wasp, id: self.id, pos: self.pos });
        }

        let prev_state = self.state;
        self.state = self.choose_state(aw_state, gain > 0.0, &target.pos);
        if prev_state != self.state && (self.state == State::Patrol) {
            self.fire = FireState::Idle;
        }

        let desired = self.steer(host, &target, neighbours, dt);
        self.integrate(host, desired, dt);
        self.update_look(&target, dt);
        if !passive && self.state == State::Engage && self.health > 0.0 {
            self.update_fire(host, &target, dt);
        } else {
            self.fire = FireState::Idle;
        }
        ping
    }

    fn choose_state(&self, aw: AwarenessState, visible_now: bool, player_pos: &Vec3) -> State {
        if self.health_fraction() < 0.4 && aw >= AwarenessState::Alert {
            return State::Reposition;
        }
        match aw {
            AwarenessState::Unaware => State::Patrol,
            AwarenessState::Suspicious => State::Investigate,
            AwarenessState::Alert | AwarenessState::Combat => {
                if visible_now || (self.pos - *player_pos).length() < 40.0 {
                    State::Engage
                } else {
                    State::Investigate
                }
            }
        }
    }

    fn steer(&mut self, host: &dyn EnemyHost, target: &kestrel_proto::PlayerTarget, neighbours: &[Vec3], dt: f32) -> Vec3 {
        let mut arb: Arbiter<Vec3> = Arbiter::new();

        let nbrs: Vec<Neighbor<Vec3>> = neighbours.iter().filter(|p| **p != self.pos).map(|p| Neighbor { pos: *p, vel: Vec3::ZERO, radius: SEPARATION_RADIUS * 0.5 }).collect();
        let avoid_n = predictive_avoid(self.pos, self.vel, SEPARATION_RADIUS * 0.5, &nbrs, 2.0, STRAFE_SPEED);
        arb.add(3, 1.0, avoid_n);

        let whisk = self.whiskers.update(self.pos, if self.vel.length() > 0.5 { self.vel } else { self.forward() }, dt, &mut |o, d, len| {
            host.raycast(o, d, len, false).map(|h| (h.t, h.normal))
        });
        arb.add(3, 1.0, whisk * STRAFE_SPEED);

        let move_speed = match self.state {
            State::Engage => STRAFE_SPEED,
            _ => CRUISE_SPEED,
        };
        // horizontal-only targets (altitude is handled separately below): flatten to the drone's own
        // height so `seek`/`arrive`/`flee` (generic over Vec3) do not fold a vertical pull into what is
        // meant to be a purely horizontal desired velocity.
        let flat = |p: Vec3| Vec3::new(p.x, self.pos.y, p.z);
        let goal_h = match self.state {
            State::Patrol => {
                let pts = host.patrol_points();
                if pts.is_empty() {
                    Vec3::ZERO
                } else {
                    let p = flat(pts[self.patrol_idx % pts.len()]);
                    if (self.pos - p).length() < 3.0 {
                        nocturne_ai::steering::seek(self.pos, p, move_speed * 0.5)
                    } else {
                        nocturne_ai::steering::seek(self.pos, p, move_speed)
                    }
                }
            }
            State::Investigate => {
                let p = flat(perceive::search_point(&self.perceiver).unwrap_or(target.pos));
                nocturne_ai::steering::arrive(self.pos, p, move_speed, 6.0, dt)
            }
            State::Engage => self.strafe.desired(self.pos, target.pos, &StrafeParams { min_range: 12.0, max_range: 28.0, speed: STRAFE_SPEED, switch_min: 1.5, switch_max: 3.0 }, dt),
            State::Reposition => nocturne_ai::steering::flee(self.pos, flat(target.pos), CRUISE_SPEED),
        };
        arb.add(1, 1.0, goal_h);

        let resolved = arb.resolve(STRAFE_SPEED.max(CRUISE_SPEED));

        // altitude: ground clearance via raycast down (robust to props) plus the heightfield fallback,
        // held within the hover band, climbing early if an obstacle is ahead at the current level.
        let ground = self.ground_height(host);
        let mut band = HOVER_AGL_MIN + (HOVER_AGL_MAX - HOVER_AGL_MIN) * 0.5;
        if let Some(hit) = host.raycast(self.pos, self.forward(), 6.0, false) {
            if (hit.point.y - self.pos.y).abs() < 1.2 {
                band = band.max(HOVER_AGL_MAX);
            }
        }
        if self.state == State::Reposition {
            band *= 1.3; // climb to break line of sight when hurt
        }
        let target_y = ground + band + self.hover_bob();
        let vy = nocturne_ai::steering::hover_altitude(self.pos.y, target_y, 3.0, 6.0);
        Vec3::new(resolved.x, vy, resolved.z)
    }

    fn ground_height(&self, host: &dyn EnemyHost) -> f32 {
        let mut g = host.ground_height(self.pos.x, self.pos.z);
        if let Some(hit) = host.raycast(self.pos + Vec3::Y * 0.1, Vec3::NEG_Y, 50.0, false) {
            g = g.max(hit.point.y);
        }
        g
    }

    fn hover_bob(&self) -> f32 {
        let t = self.bob_phase;
        0.04 * (t * std::f32::consts::TAU * 0.35).sin() + 0.02 * (t * std::f32::consts::TAU * 0.83).sin()
    }

    fn integrate(&mut self, host: &dyn EnemyHost, desired: Vec3, dt: f32) {
        self.bob_phase += dt;
        let mut veh = Vehicle3::new(self.pos, STRAFE_SPEED.max(CRUISE_SPEED) * 1.2, MAX_ACCEL).with_turn_rate(TURN_RATE);
        veh.vel = self.vehicle_vel;
        veh.step(desired, dt);
        self.vehicle_vel = veh.vel;
        let accel = (veh.vel - self.vel) / dt.max(1e-4);
        self.vel = veh.vel;

        let min_agl = 0.8;
        let mut next = self.pos + self.vel * dt;
        let floor = self.ground_height(host) + min_agl;
        if next.y < floor {
            next.y = floor;
            self.vel.y = self.vel.y.max(0.0);
        }
        self.pos = next;

        // banking from lateral/forward acceleration (reference doc Brief 3.5). `yaw` (horizontal facing)
        // is tracked explicitly and independently of `rot`'s own pitch/roll: falling back to
        // `self.forward()` (derived from `rot`, which already carries the current pitch) when hovering
        // created a feedback loop — a climb tilts `fwd` upward, which then reads more of the vertical
        // climb acceleration as "forward", growing the pitch further, every tick, well past its clamp.
        // Tracking yaw on its own means hovering/climbing straight up never touches facing at all; a
        // literal climb shows up only through the separate, clamped `pitch` spring below.
        let horiz_vel = Vec3::new(self.vel.x, 0.0, self.vel.z);
        if horiz_vel.length() > 0.3 {
            self.yaw = horiz_vel.x.atan2(-horiz_vel.z);
        }
        let fwd = Vec3::new(self.yaw.sin(), 0.0, -self.yaw.cos());
        let right = fwd.cross(Vec3::Y).normalize_or_zero();
        let lateral_a = accel.dot(right);
        let forward_a = accel.dot(fwd) + accel.y * 0.5; // climbing/diving reads as a touch of nose pitch
        self.roll.update((lateral_a / 12.0).clamp(-1.0, 1.0) * 22f32.to_radians(), 0.18, dt);
        self.pitch.update((forward_a / 12.0).clamp(-1.0, 1.0) * 18f32.to_radians(), 0.18, dt);

        let base = look_rotation(fwd, Vec3::Y);
        self.rot = base * Quat::from_rotation_z(-self.roll.x) * Quat::from_rotation_x(self.pitch.x);

        self.tint_hurt = (1.0 - self.health_fraction()).clamp(0.0, 1.0);

        if self.state == State::Patrol {
            let pts = host.patrol_points();
            if !pts.is_empty() && (self.pos - pts[self.patrol_idx % pts.len()]).length() < 1.5 {
                self.patrol_wait += dt;
                if self.patrol_wait > 1.0 {
                    self.patrol_idx = (self.patrol_idx + 1) % pts.len();
                    self.patrol_wait = 0.0;
                }
            }
        }
    }

    fn update_look(&mut self, target: &kestrel_proto::PlayerTarget, _dt: f32) {
        if self.state == State::Engage || self.state == State::Investigate {
            let to = target.pos - self.pos;
            let local = self.rot.inverse() * to;
            self.eye_yaw = local.z.atan2(local.x).clamp(-1.3, 1.3);
            self.eye_pitch = local.y.atan2(Vec3::new(local.x, 0.0, local.z).length()).clamp(-1.0, 1.0);
        } else {
            self.eye_yaw *= 0.9;
            self.eye_pitch *= 0.9;
        }
    }

    fn update_fire(&mut self, host: &mut dyn EnemyHost, target: &kestrel_proto::PlayerTarget, dt: f32) {
        self.fire_timer -= dt;
        let ready_to_engage = self.since_detected >= FIRST_SHOT_GUARD_S;
        match self.fire {
            FireState::Idle => {
                if ready_to_engage && self.fire_timer <= 0.0 {
                    self.fire = FireState::Telegraph;
                    self.fire_timer = TELEGRAPH_S;
                    host.emit(GameEvent::EnemyWindup { kind: EnemyKind::Wasp, id: self.id, pos: self.pos, lead: TELEGRAPH_S });
                }
            }
            FireState::Telegraph => {
                if self.fire_timer <= 0.0 {
                    self.fire = FireState::Burst(0);
                    self.fire_timer = 0.0;
                }
            }
            FireState::Burst(n) => {
                if self.fire_timer <= 0.0 {
                    self.fire_one_bolt(host, target);
                    if n + 1 >= BURST_COUNT {
                        self.fire = FireState::Cooldown;
                        self.fire_timer = BURST_COOLDOWN + self.rng.range(-0.4, 0.4);
                    } else {
                        self.fire = FireState::Burst(n + 1);
                        self.fire_timer = BURST_SPACING;
                    }
                }
            }
            FireState::Cooldown => {
                if self.fire_timer <= 0.0 {
                    self.fire = FireState::Idle;
                }
            }
        }
    }

    fn fire_one_bolt(&mut self, host: &mut dyn EnemyHost, target: &kestrel_proto::PlayerTarget) {
        let muzzle = self.pos + self.rot * Vec3::new(0.0, -0.18, -0.41);
        // lead prediction, then deliberate inaccuracy so the bolt is dodgeable (brief: strafing at 20 m).
        let lead = pursue(muzzle, BOLT_SPEED, target.pos, target.vel);
        let aim = (lead - muzzle).normalize_or_zero();
        let spread = 0.05; // radians, small cone
        let jitter = Vec3::new(self.rng.range(-1.0, 1.0), self.rng.range(-0.3, 0.3), self.rng.range(-1.0, 1.0)) * spread;
        let dir = (aim + jitter).normalize_or_zero();
        let vel = dir * BOLT_SPEED;
        host.fire_projectile(self.id, ProjectileKind::PlasmaBolt, muzzle, vel, 9.0);
        host.emit(GameEvent::EnemyShot { kind: EnemyKind::Wasp, id: self.id, muzzle, dir });
    }

    /// Turn every part into debris with a "losing lift, tumbling, breaking up" initial velocity set.
    pub fn die(&mut self, host: &mut dyn EnemyHost, parts: &PartTables) {
        let impulse = self.pending_impulse;
        host.emit(GameEvent::EnemyDied { kind: EnemyKind::Wasp, id: self.id, pos: self.pos });
        let root = Transform::from_pos_rot(self.pos, self.rot);
        for &(name, _) in &parts.drone.parts {
            let local = parts.drone.socket(name);
            let local = if local.pos == Vec3::ZERO && name != "pod" && name != "frame" {
                // parts with no socket entry keep their PartDef::local offset baked at build time;
                // for debris placement we only need the assembly origin (close enough for scatter).
                Transform::IDENTITY
            } else {
                local
            };
            let world = compose(root, local);
            let (half, mass) = parts.drone.debris_size(name);
            let outward = (world.pos - self.pos).normalize_or_zero();
            let fallback = self.rng.unit_sphere();
            let outward = if outward == Vec3::ZERO { fallback } else { outward };
            let lin = impulse * 0.15 + outward * self.rng.range(1.5, 4.0) + Vec3::new(0.0, -2.0, 0.0);
            let ang = self.rng.unit_sphere() * self.rng.range(2.0, 8.0);
            host.spawn_debris(parts.drone.model(name), world.pos, world.rot, lin, ang, half, mass);
        }
    }

    pub fn views(&self, parts: &PartTables, out: &mut Vec<EntityView>, lights: &mut Vec<LightView>) {
        let root = Transform { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
        let prev_root = Transform { pos: self.prev_pos, rot: self.prev_rot, scale: Vec3::ONE };
        let push = |out: &mut Vec<EntityView>, name: &str, local: Transform, emissive: f32, tint: [f32; 4]| {
            let world = compose(root, local);
            let prev = compose(prev_root, local);
            out.push(EntityView { id: self.id, model: parts.drone.model(name), pos: world.pos, rot: world.rot, prev_pos: prev.pos, prev_rot: prev.rot, scale: 1.0, emissive, tint, flags: 0 });
        };
        push(out, "pod", Transform::IDENTITY, 0.0, [1.0, 1.0 - self.tint_hurt * 0.5, 1.0 - self.tint_hurt * 0.6, 1.0]);
        push(out, "frame", Transform::IDENTITY, 0.0, [1.0, 1.0, 1.0, 1.0]);
        let gimbal_local = compose_rot(parts.drone.socket("eye"), Quat::from_rotation_y(self.eye_yaw) * Quat::from_rotation_x(self.eye_pitch));
        push(out, "eye_gimbal", gimbal_local, 0.0, [1.0, 1.0, 1.0, 1.0]);
        let eye_emissive = 3.0 * (0.5 + 0.5 * perceive_alert_brightness(&self.perceiver));
        push(out, "eye", gimbal_local, eye_emissive, [1.0, 1.0, 1.0, 1.0]);
        push(out, "gun", Transform::IDENTITY, 0.0, [1.0, 1.0, 1.0, 1.0]);
        for i in 0..4u16 {
            let name = format!("rotor{i}");
            let spin = (self.bob_phase * 40.0 + i as f32).rem_euclid(std::f32::consts::TAU);
            let local = compose_rot(parts.drone.socket(&name), Quat::from_rotation_y(spin));
            push(out, &name, local, 0.0, [1.0, 1.0, 1.0, 1.0]);
        }
        let eye_world = compose(root, gimbal_local);
        lights.push(LightView {
            pos: eye_world.pos,
            color: [0.55, 0.85, 1.0],
            intensity: 0.6 + 1.2 * perceive_alert_brightness(&self.perceiver),
            radius: 10.0,
            spot: Some((eye_world.rot * Vec3::NEG_Z, 0.2, 0.5)),
            casts_shadow: false,
        });
    }
}

fn compose_rot(base: Transform, extra: Quat) -> Transform {
    Transform { pos: base.pos, rot: base.rot * extra, scale: base.scale }
}

fn perceive_alert_brightness(p: &Perceiver) -> f32 {
    p.awareness(PLAYER_ID).map(|a| a.level).unwrap_or(0.0).clamp(0.0, 1.0)
}
