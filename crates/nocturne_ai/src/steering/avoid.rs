//! Avoidance: (1) cheap predictive avoidance usable in 3D (GDQuest framework idea: find the earliest
//! closest approach among nearby agents and steer away from the predicted contact point) and
//! (2) static-obstacle avoidance by whisker probes through a caller-supplied closure.

use super::vehicle::Vector;
use glam::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct Neighbor<V: Vector> {
    pub pos: V,
    pub vel: V,
    pub radius: f32,
}

/// Predictive avoidance. Returns a desired-velocity offset (magnitude up to `max_speed`) pointing away
/// from the predicted contact point with the earliest threatening neighbour, scaled by urgency
/// (1 when contact is imminent, 0 at `horizon`). Zero if nothing threatens within `horizon` seconds.
///
/// Differences from the guide's scalar estimate: we use the true closest-approach vector
/// `p + v t` (not `|p| - |v| t`), so near misses that clearly pass are ignored.
pub fn predictive_avoid<V: Vector>(pos: V, vel: V, radius: f32, others: &[Neighbor<V>], horizon: f32, max_speed: f32) -> V {
    let mut best: Option<(f32, V)> = None;
    for o in others {
        let p = o.pos - pos;
        let v = o.vel - vel;
        let vv = v.length_squared();
        let (t, offset) = if vv < 1e-8 {
            (0.0, p)
        } else {
            let t = (-(p.dot(v)) / vv).max(0.0);
            (t, p + v * t)
        };
        if t > horizon {
            continue;
        }
        let rsum = radius + o.radius;
        let already = p.length_squared() < rsum * rsum;
        if !already && offset.length_squared() > rsum * rsum {
            continue;
        }
        if vv < 1e-8 && !already {
            continue;
        }
        let t_eff = if already { 0.0 } else { t };
        if best.map_or(true, |(bt, _)| t_eff < bt) {
            // avoid direction: away from the contact offset; head-on (offset ~ 0) -> sideways handled by caller bias
            let away = if already { -p } else { -offset };
            best = Some((t_eff, away));
        }
    }
    match best {
        Some((t, away)) => {
            let urgency = (1.0 - t / horizon).clamp(0.0, 1.0);
            away.normalize_or_zero() * (max_speed * urgency)
        }
        None => V::ZERO,
    }
}

#[derive(Clone, Debug)]
pub struct WhiskerParams {
    /// Feeler length in metres.
    pub length: f32,
    /// Feeler angles around the heading in radians (yaw). First entry should be the centre (0).
    pub angles: Vec<f32>,
    /// Max probes per `update` call (round robin). >= angles.len() probes everything every tick.
    pub budget: usize,
    /// Seconds to stick with the chosen side once a wall is in the way (prevents dithering).
    pub side_commit: f32,
    /// Cached whisker results are discarded after this many seconds without a refresh.
    pub max_age: f32,
}

impl Default for WhiskerParams {
    fn default() -> Self {
        Self { length: 4.0, angles: vec![0.0, 0.6, -0.6, 1.2, -1.2], budget: 5, side_commit: 1.5, max_age: 0.3 }
    }
}

#[derive(Clone, Copy, Debug)]
struct Cached {
    dist: f32,
    normal: Vec3,
    age: f32,
}

#[derive(Clone, Debug)]
pub struct Whiskers {
    pub params: WhiskerParams,
    cursor: usize,
    cache: Vec<Option<Cached>>,
    slide: Vec3,
    side_timer: f32,
    /// Probes issued by the last `update` (budget diagnostic).
    pub probes_used: usize,
}

impl Whiskers {
    pub fn new(params: WhiskerParams) -> Self {
        let n = params.angles.len();
        Self { params, cursor: 0, cache: vec![None; n], slide: Vec3::ZERO, side_timer: 0.0, probes_used: 0 }
    }

    /// Probe the world ahead and return an avoidance steering vector (horizontal, magnitude 0..1; scale
    /// it by max speed). `heading` is the direction the agent WANTS to travel (e.g. toward its path
    /// target), `probe(origin, dir, dist) -> Option<(hit_dist, normal)>` is the caller's ray/sphere cast.
    ///
    /// Hits are averaged into a surface normal; the output slides along that surface (tangent) with a
    /// small push out of it, scaled by how close the nearest hit is. The slide side follows the heading
    /// when it is clear-cut, otherwise the side with more free space, and is then committed in world
    /// space for `side_commit` seconds so the agent does not dither on a head-on wall.
    pub fn update(&mut self, origin: Vec3, heading: Vec3, dt: f32, probe: &mut dyn FnMut(Vec3, Vec3, f32) -> Option<(f32, Vec3)>) -> Vec3 {
        let h = Vec3::new(heading.x, 0.0, heading.z).normalize_or_zero();
        self.probes_used = 0;
        if h == Vec3::ZERO {
            return Vec3::ZERO;
        }
        let n = self.params.angles.len();
        let right = Vec3::new(-h.z, 0.0, h.x);
        for c in self.cache.iter_mut() {
            if let Some(k) = c {
                k.age += dt;
                if k.age > self.params.max_age {
                    *c = None;
                }
            }
        }
        let budget = self.params.budget.min(n);
        for _ in 0..budget {
            let i = self.cursor % n;
            self.cursor = (self.cursor + 1) % n;
            let (s, c) = self.params.angles[i].sin_cos();
            let dir = h * c + right * s;
            self.probes_used += 1;
            self.cache[i] = probe(origin, dir, self.params.length).map(|(d, nrm)| Cached { dist: d, normal: nrm, age: 0.0 });
        }
        self.side_timer -= dt;
        let mut nsum = Vec3::ZERO;
        let mut strength = 0.0f32;
        for c in self.cache.iter().flatten() {
            let w = (1.0 - c.dist / self.params.length).clamp(0.0, 1.0);
            nsum += Vec3::new(c.normal.x, 0.0, c.normal.z).normalize_or_zero() * w;
            strength = strength.max(w);
        }
        if strength <= 0.0 {
            // nothing in the way: keep drifting along the committed side for a moment (fading out) so the
            // agent clears the corner instead of turning straight back into it
            if self.side_timer > 0.0 && self.slide != Vec3::ZERO {
                return self.slide * (0.6 * (self.side_timer / self.params.side_commit).min(1.0));
            }
            self.slide = Vec3::ZERO;
            return Vec3::ZERO;
        }
        let nrm = nsum.normalize_or_zero();
        let tangent = Vec3::new(-nrm.z, 0.0, nrm.x);
        if self.slide == Vec3::ZERO {
            let d = tangent.dot(h);
            let sign = if d.abs() > 0.25 {
                d.signum()
            } else {
                // head-on: pick the flank with more free space; keep the old side on a tie
                let free = |sign: f32| -> f32 {
                    let (mut m, mut k) = (0.0, 0.0);
                    for (i, a) in self.params.angles.iter().enumerate() {
                        if a * sign > 0.0 {
                            m += self.cache[i].map_or(self.params.length, |c| c.dist);
                            k += 1.0;
                        }
                    }
                    if k > 0.0 { m / k } else { self.params.length }
                };
                let (fr, fl) = (free(1.0), free(-1.0));
                let right_t = if right.dot(tangent) >= 0.0 { 1.0 } else { -1.0 }; // tangent sign that points to the right
                if (fr - fl).abs() < 0.05 {
                    if self.slide != Vec3::ZERO { tangent.dot(self.slide).signum() } else { right_t }
                } else if fr > fl {
                    right_t
                } else {
                    -right_t
                }
            };
            self.slide = tangent * sign;
            self.side_timer = self.params.side_commit;
        } else {
            // keep the committed world-space direction, re-projected onto the current tangent
            let s = tangent.dot(self.slide).signum();
            self.slide = tangent * if s == 0.0 { 1.0 } else { s };
        }
        self.side_timer = self.params.side_commit;
        let mag = (0.5 + strength).min(1.0);
        (self.slide + nrm * 0.25).normalize_or_zero() * mag
    }
}
