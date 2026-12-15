//! Classic steering behaviours as pure functions returning a *desired velocity*. Generic over
//! `Vec2` (walkers on the XZ plane) and `Vec3` (drones). Reynolds / GDQuest-framework vocabulary.

use super::vehicle::Vector;
use crate::nav::FollowOutput;
use glam::{Vec2, Vec3};
use nocturne_core::Rng;

pub fn seek<V: Vector>(pos: V, target: V, max_speed: f32) -> V {
    (target - pos).normalize_or_zero() * max_speed
}

pub fn flee<V: Vector>(pos: V, threat: V, max_speed: f32) -> V {
    (pos - threat).normalize_or_zero() * max_speed
}

/// Arrive: full speed far away, braking so the vehicle can stop exactly on the target without
/// overshoot or oscillation. Speed profile `v = sqrt(2 * decel * 0.8 * d)`, and never more than `d/dt`
/// (so the last step lands on the target instead of jumping over it).
pub fn arrive<V: Vector>(pos: V, target: V, max_speed: f32, decel: f32, dt: f32) -> V {
    let to = target - pos;
    let d = to.length();
    if d < 1e-4 {
        return V::ZERO;
    }
    let v = (2.0 * decel * 0.8 * d).sqrt().min(max_speed).min(d / dt.max(1e-4));
    to * (v / d)
}

/// Time to intercept a target moving at constant velocity from a chaser of speed `speed`
/// (closed form). None if it cannot be caught.
pub fn intercept_time<V: Vector>(pos: V, speed: f32, tpos: V, tvel: V) -> Option<f32> {
    let d = tpos - pos;
    let a = tvel.dot(tvel) - speed * speed;
    let b = 2.0 * d.dot(tvel);
    let c = d.dot(d);
    if a.abs() < 1e-6 {
        return if b < 0.0 { Some(-c / b) } else { None };
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return None;
    }
    let s = disc.sqrt();
    let (t1, t2) = ((-b - s) / (2.0 * a), (-b + s) / (2.0 * a));
    let t = [t1, t2].into_iter().filter(|t| *t > 0.0).fold(f32::INFINITY, f32::min);
    if t.is_finite() {
        Some(t)
    } else {
        None
    }
}

/// Pursue: seek the predicted intercept point (falls back to a distance/speed lead when uncatchable).
pub fn pursue<V: Vector>(pos: V, max_speed: f32, tpos: V, tvel: V) -> V {
    let t = intercept_time(pos, max_speed, tpos, tvel).unwrap_or_else(|| (tpos - pos).length() / max_speed.max(1e-3)).min(5.0);
    seek(pos, tpos + tvel * t, max_speed)
}

pub fn evade<V: Vector>(pos: V, max_speed: f32, tpos: V, tvel: V) -> V {
    let t = ((tpos - pos).length() / (max_speed + tvel.length()).max(1e-3)).min(4.0);
    flee(pos, tpos + tvel * t, max_speed)
}

/// Smooth seeded wander: the heading's turn *rate* is a damped random process, so direction changes are
/// gradual (bounded by `max_turn_rate`) and the heading stays within `max_deviation` of the vehicle's
/// own forward direction.
#[derive(Clone, Debug)]
pub struct Wander {
    heading: f32,
    omega: f32,
    pitch: f32,
    pitch_rate: f32,
    init: bool,
    rng: Rng,
    /// Max deviation from the current forward direction (radians).
    pub max_deviation: f32,
    pub max_turn_rate: f32,
    /// Random kick strength on the turn rate (rad/s per sqrt-second).
    pub jerk: f32,
}

fn wrap_pi(mut d: f32) -> f32 {
    while d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    while d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}

impl Wander {
    pub fn new(seed: u64) -> Self {
        Self { heading: 0.0, omega: 0.0, pitch: 0.0, pitch_rate: 0.0, init: false, rng: Rng::new(seed), max_deviation: 1.2, max_turn_rate: 1.5, jerk: 5.0 }
    }

    fn advance(&mut self, fa: f32, dt: f32) {
        if !self.init {
            self.heading = fa;
            self.init = true;
        }
        self.omega += self.rng.gauss() * self.jerk * dt.sqrt() - self.omega * 1.5 * dt;
        self.omega = self.omega.clamp(-self.max_turn_rate, self.max_turn_rate);
        self.heading += self.omega * dt;
        let dev = wrap_pi(self.heading - fa).clamp(-self.max_deviation, self.max_deviation);
        if dev.abs() >= self.max_deviation && dev.signum() == self.omega.signum() {
            self.omega = 0.0;
        }
        self.heading = fa + dev;
    }

    /// 2D: desired velocity on the XZ plane (x,z packed as Vec2).
    pub fn desired2(&mut self, forward: Vec2, dt: f32, speed: f32) -> Vec2 {
        let fa = if forward.length_squared() > 1e-6 { forward.y.atan2(forward.x) } else { self.heading };
        self.advance(fa, dt);
        Vec2::new(self.heading.cos(), self.heading.sin()) * speed
    }

    /// 3D (drones): yaw as above, pitch a small damped random process.
    pub fn desired3(&mut self, forward: Vec3, dt: f32, speed: f32) -> Vec3 {
        let fa = if forward.x * forward.x + forward.z * forward.z > 1e-6 { forward.z.atan2(forward.x) } else { self.heading };
        self.advance(fa, dt);
        self.pitch_rate += self.rng.gauss() * 1.0 * dt.sqrt() - self.pitch_rate * 1.5 * dt - self.pitch * 2.0 * dt;
        self.pitch = (self.pitch + self.pitch_rate * dt).clamp(-0.25, 0.25);
        Vec3::new(self.heading.cos() * self.pitch.cos(), self.pitch.sin(), self.heading.sin() * self.pitch.cos()) * speed
    }
}

/// Push away from neighbours closer than `radius` (weight rises linearly as they get closer).
pub fn separation<V: Vector>(pos: V, neighbours: impl Iterator<Item = V>, radius: f32, max_speed: f32) -> V {
    let mut acc = V::ZERO;
    for n in neighbours {
        let d = pos - n;
        let l = d.length();
        if l > 1e-5 && l < radius {
            acc = acc + d * ((1.0 - l / radius) / l);
        }
    }
    acc.clamp_length_max(1.0) * max_speed
}

/// Move toward the centroid of the neighbours.
pub fn cohesion<V: Vector>(pos: V, neighbours: impl Iterator<Item = V>, max_speed: f32) -> V {
    let (mut sum, mut n) = (V::ZERO, 0.0);
    for p in neighbours {
        sum = sum + p;
        n += 1.0;
    }
    if n == 0.0 {
        return V::ZERO;
    }
    seek(pos, sum * (1.0 / n), max_speed)
}

/// Match the average heading of the neighbours.
pub fn alignment<V: Vector>(vels: impl Iterator<Item = V>, max_speed: f32) -> V {
    let (mut sum, mut n) = (V::ZERO, 0.0);
    for v in vels {
        sum = sum + v;
        n += 1.0;
    }
    if n == 0.0 {
        return V::ZERO;
    }
    (sum * (1.0 / n)).normalize_or_zero() * max_speed
}

/// Path-follow hookup: take the nav `PathFollower` output and turn it into a desired velocity
/// (arrive on the final leg, seek otherwise). Works on XZ (Vec2) positions.
pub fn follow_path(pos: Vec3, out: &FollowOutput, max_speed: f32, decel: f32, dt: f32) -> Vec3 {
    let p = Vec2::new(pos.x, pos.z);
    let t = Vec2::new(out.target.x, out.target.z);
    let v = if out.final_leg { arrive(p, t, max_speed, decel, dt) } else { seek(p, t, max_speed) };
    Vec3::new(v.x, 0.0, v.y)
}

// ---------------------------------------------------------------- drone combat moves

#[derive(Clone, Debug)]
pub struct StrafeParams {
    /// Preferred horizontal range band around the target.
    pub min_range: f32,
    pub max_range: f32,
    /// Tangential speed.
    pub speed: f32,
    /// Seconds between random direction reversals (uniform in [switch_min, switch_max]).
    pub switch_min: f32,
    pub switch_max: f32,
}

impl Default for StrafeParams {
    fn default() -> Self {
        Self { min_range: 9.0, max_range: 14.0, speed: 5.0, switch_min: 2.0, switch_max: 5.0 }
    }
}

/// Orbit/strafe state: which way round the target, and when to reverse.
#[derive(Clone, Debug)]
pub struct Strafe {
    pub dir: f32,
    timer: f32,
    rng: Rng,
}

impl Strafe {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let dir = if rng.chance(0.5) { 1.0 } else { -1.0 };
        Self { dir, timer: 0.0, rng }
    }

    /// Horizontal desired velocity that circles `target` while holding the range band: tangential
    /// motion plus a proportional radial correction that stays out of the way inside the band.
    pub fn desired(&mut self, pos: Vec3, target: Vec3, p: &StrafeParams, dt: f32) -> Vec3 {
        self.timer -= dt;
        if self.timer <= 0.0 {
            self.timer = self.rng.range(p.switch_min, p.switch_max);
            if self.rng.chance(0.5) {
                self.dir = -self.dir;
            }
        }
        let r = Vec3::new(pos.x - target.x, 0.0, pos.z - target.z);
        let dist = r.length();
        let out = if dist > 1e-4 { r / dist } else { Vec3::X };
        let tangent = Vec3::new(-out.z, 0.0, out.x) * self.dir;
        let mid = 0.5 * (p.min_range + p.max_range);
        let half = 0.5 * (p.max_range - p.min_range).max(0.1);
        let err = dist - mid; // + too far, - too close
        // gentle inside the band, strong outside it
        let radial = -(err / half).clamp(-2.0, 2.0) * p.speed * if err.abs() > half { 1.0 } else { 0.5 };
        let tangent_scale = if err.abs() > half { 0.4 } else { 1.0 };
        (tangent * p.speed * tangent_scale + out * radial).clamp_length_max(p.speed * 1.5)
    }
}

/// Vertical speed to hold `target_y` (hover). Proportional with a speed cap.
pub fn hover_altitude(y: f32, target_y: f32, gain: f32, max_climb: f32) -> f32 {
    ((target_y - y) * gain).clamp(-max_climb, max_climb)
}
