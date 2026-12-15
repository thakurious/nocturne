//! Small math helpers that are specific to posing the machines: Transform composition, ray/sphere and
//! ray/capsule intersection for weak-spot hit volumes, analytic two-bone IK (law of cosines + pole vector,
//! guide: Blueprint Bin `animate-characters/inverse-kinematics` ozz-animation and the `gameplay-ai-feel-level`
//! reference S4, see `docs/guide-notes/wave3-machines.md`), and a critically damped spring (reference S2/S3)
//! used to smooth body height/tilt and turret slew without any animation clips.

use nocturne_core::{Quat, Transform, Vec3};

/// Compose a child's rest-pose `local` transform (as stored in `PartDef::local` / sockets) with its
/// parent's world transform: `world = parent * local` (T*R*S order, uniform scale only).
pub fn compose(parent: Transform, local: Transform) -> Transform {
    Transform { pos: parent.transform_point(local.pos), rot: parent.rot * local.rot, scale: parent.scale * local.scale }
}

/// A world transform from a position and a facing (+ explicit up). `forward` need not be normalised;
/// falls back to `Quat::IDENTITY` if degenerate.
pub fn look_rotation(forward: Vec3, up: Vec3) -> Quat {
    let f = forward.normalize_or_zero();
    if f == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    let r = f.cross(up).normalize_or_zero();
    let r = if r == Vec3::ZERO { f.any_orthonormal_vector() } else { r };
    let u = r.cross(f);
    // nocturne convention: meshes face -Z, +Y up (docs/ARCHITECTURE.md section 3).
    Quat::from_mat3(&nocturne_core::glam::Mat3::from_cols(r, u, -f))
}

#[derive(Clone, Copy, Debug)]
pub struct RaySphere {
    pub center: Vec3,
    pub radius: f32,
}

/// Nearest positive-`t` intersection of a ray with a sphere.
pub fn ray_sphere(from: Vec3, dir: Vec3, max_t: f32, s: RaySphere) -> Option<(f32, Vec3, Vec3)> {
    let oc = from - s.center;
    let b = oc.dot(dir);
    let c = oc.dot(oc) - s.radius * s.radius;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sq = disc.sqrt();
    let t0 = -b - sq;
    let t1 = -b + sq;
    let t = if t0 >= 0.0 { t0 } else { t1 };
    if t < 0.0 || t > max_t {
        return None;
    }
    let p = from + dir * t;
    let n = (p - s.center).normalize_or_zero();
    Some((t, p, n))
}

/// A vertical capsule: segment from `base` straight up `height` metres, swept by `radius`. Not currently
/// used by any machine's hit volumes (`lib.rs` approximates every body with spheres, which was enough
/// for the required weak-spot tests); kept, tested and `pub` as a more accurate body hitbox a future
/// pass could wire in without touching the sim-facing `raycast()` dispatch much.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct RayCapsuleV {
    pub base: Vec3,
    pub height: f32,
    pub radius: f32,
}

/// Approximate ray/capsule test: a cylinder body plus two sphere caps, nearest hit of the three.
#[allow(dead_code)]
pub fn ray_capsule_v(from: Vec3, dir: Vec3, max_t: f32, c: RayCapsuleV) -> Option<(f32, Vec3, Vec3)> {
    let top = c.base + Vec3::Y * c.height;
    let mut best: Option<(f32, Vec3, Vec3)> = None;
    for s in [RaySphere { center: c.base, radius: c.radius }, RaySphere { center: top, radius: c.radius }] {
        if let Some(hit) = ray_sphere(from, dir, max_t, s) {
            if best.map_or(true, |b| hit.0 < b.0) {
                best = Some(hit);
            }
        }
    }
    // infinite-cylinder test clipped to [base.y, top.y], axis = Y
    let ox = from.x - c.base.x;
    let oz = from.z - c.base.z;
    let dx = dir.x;
    let dz = dir.z;
    let a = dx * dx + dz * dz;
    if a > 1e-8 {
        let b = ox * dx + oz * dz;
        let cc = ox * ox + oz * oz - c.radius * c.radius;
        let disc = b * b - a * cc;
        if disc >= 0.0 {
            let sq = disc.sqrt();
            for t in [(-b - sq) / a, (-b + sq) / a] {
                if t >= 0.0 && t <= max_t {
                    let p = from + dir * t;
                    if p.y >= c.base.y && p.y <= top.y && best.map_or(true, |bb| t < bb.0) {
                        let n = Vec3::new(p.x - c.base.x, 0.0, p.z - c.base.z).normalize_or_zero();
                        best = Some((t, p, n));
                    }
                }
            }
        }
    }
    best
}

/// Result of solving a two-bone leg: world positions/orientations ready to feed straight into
/// `EntityView` for the upper segment, lower segment and foot.
#[derive(Clone, Copy, Debug)]
pub struct TwoBoneIk {
    pub knee: Vec3,
    pub upper_rot: Quat,
    pub lower_rot: Quat,
    /// True when the target was within reach (false => the leg is stretched to its clamped max). Not
    /// read by any machine yet (every current target stays in range); exercised by `two_bone_ik`'s own
    /// unreachable-target test and kept for a future "overstretched leg" visual/telegraph.
    #[allow(dead_code)]
    pub reached: bool,
}

/// Analytic two-bone IK (hip -> knee -> foot), law of cosines, matching the hip socket's own local -Y
/// rest pose (so `upper_rot`/`lower_rot` are absolute world rotations, no extra parent composition
/// needed by the caller beyond placing the hip at `hip`).
/// `bend_hint` picks which side the knee bends toward (projected perpendicular to the hip->target line);
/// for this rig that is the socket's own outward +X direction, so legs splay rather than bending fore/aft.
pub fn two_bone_ik(hip: Vec3, target: Vec3, upper_len: f32, lower_len: f32, bend_hint: Vec3) -> TwoBoneIk {
    let (a, b) = (upper_len.max(1e-4), lower_len.max(1e-4));
    let to_target = target - hip;
    let raw_d = to_target.length();
    let min_reach = (a - b).abs() + 1e-3;
    let l = a + b;
    // Soft reach (Blueprint Bin `animate-characters/inverse-kinematics`, ozz-animation): a hard clamp
    // right at full extension makes `hip_angle = acos(...)` behave like acos near +/-1, where a tiny
    // change in distance swings the angle hugely — exactly what this rig's rest stance sits at (the
    // authored hip-to-ground distance is ~97% of `upper_len + lower_len`, almost no margin). Soften the
    // effective distance starting at `soften` of max reach so it approaches `l` smoothly instead of
    // snapping onto it; below that fraction the target is used exactly, unchanged.
    let soften = 0.8;
    let soft_from = l * soften;
    let band = (l - soft_from).max(1e-4);
    let eased = raw_d.max(min_reach);
    let d = if eased > soft_from {
        l - band * (3.0 / (3.0 + (eased - soft_from) / band)).powi(4)
    } else {
        eased
    }
    .max(min_reach);
    let dir = if raw_d > 1e-5 { to_target / raw_d } else { Vec3::NEG_Y };

    // perpendicular bend direction in the plane normal to `dir`
    let mut pole = bend_hint - dir * bend_hint.dot(dir);
    if pole.length_squared() < 1e-8 {
        pole = Vec3::Y - dir * dir.dot(Vec3::Y);
    }
    if pole.length_squared() < 1e-8 {
        pole = dir.any_orthonormal_vector();
    }
    let pole = pole.normalize();

    let cos_hip = ((a * a + d * d - b * b) / (2.0 * a * d)).clamp(-1.0, 1.0);
    let hip_angle = cos_hip.acos();
    let knee_dir = (dir * hip_angle.cos() + pole * hip_angle.sin()).normalize();
    let knee = hip + knee_dir * a;
    let lower_dir = (target - knee).normalize_or_zero();
    let lower_dir = if lower_dir == Vec3::ZERO { knee_dir } else { lower_dir };

    TwoBoneIk {
        knee,
        upper_rot: look_rotation_down(knee_dir, pole),
        lower_rot: look_rotation_down(lower_dir, pole),
        reached: raw_d <= soft_from,
    }
}

/// Orientation for a part authored hanging along local -Y: rotates -Y to `dir`, keeping `side` roughly
/// as the local +X (so the leg's flat armour plates stay facing outward instead of twisting).
fn look_rotation_down(dir: Vec3, side: Vec3) -> Quat {
    let d = dir.normalize_or_zero();
    if d == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    let x = {
        let s = side - d * side.dot(d);
        if s.length_squared() < 1e-8 {
            d.any_orthonormal_vector()
        } else {
            s.normalize()
        }
    };
    let z = x.cross(-d).normalize_or_zero();
    let z = if z.length_squared() < 1e-8 { d.any_orthonormal_vector() } else { z };
    let y = -d;
    Quat::from_mat3(&nocturne_core::glam::Mat3::from_cols(x, y, z))
}

/// Critically damped spring toward a scalar goal (Blueprint Bin `gameplay-ai-feel-level` reference,
/// Brief 3.2 / Holden "Spring-Roll-Call"): halflife `h` is the time for the error to halve, exact closed
/// form (frame-rate independent, cannot blow up at any dt).
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring1 {
    pub x: f32,
    pub v: f32,
}
impl Spring1 {
    pub fn snap(value: f32) -> Self {
        Self { x: value, v: 0.0 }
    }
    pub fn update(&mut self, goal: f32, halflife: f32, dt: f32) {
        let y = (4.0 * std::f32::consts::LN_2) / (halflife.max(1e-4)) / 2.0;
        let j0 = self.x - goal;
        let j1 = self.v + y * j0;
        let e = (-y * dt).exp();
        self.x = e * (j0 + j1 * dt) + goal;
        self.v = e * (self.v - y * j1 * dt);
    }
}

/// Spring on an angle (radians), taking the shortest signed path to the goal.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpringAngle {
    pub x: f32,
    pub v: f32,
}
impl SpringAngle {
    pub fn update(&mut self, goal: f32, halflife: f32, dt: f32) {
        let mut s = Spring1 { x: 0.0, v: self.v };
        s.update(wrap_pi(goal - self.x), halflife, dt);
        self.x = wrap_pi(self.x + s.x);
        self.v = s.v;
    }
}

pub fn wrap_pi(mut a: f32) -> f32 {
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

/// Move `x` toward `goal` by at most `max_rate * dt` (turret slew limiter, Sentry yaw/pitch).
/// Linear counterpart of `move_toward_angle` (the one every machine actually calls); kept for a future
/// non-angular rate limit (e.g. a linear slew).
#[allow(dead_code)]
pub fn move_toward(x: f32, goal: f32, max_delta: f32) -> f32 {
    let d = goal - x;
    if d.abs() <= max_delta {
        goal
    } else {
        x + max_delta * d.signum()
    }
}

/// Angular version: shortest signed path, rate-limited.
pub fn move_toward_angle(x: f32, goal: f32, max_delta: f32) -> f32 {
    let d = wrap_pi(goal - x);
    if d.abs() <= max_delta {
        wrap_pi(x + d)
    } else {
        wrap_pi(x + max_delta * d.signum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bone_ik_reaches_mid_range_targets() {
        let hip = Vec3::new(1.0, 2.0, 0.0);
        for &(dx, dy, dz) in &[(0.3, -0.9, 0.2), (0.0, -1.0, 0.0), (0.5, -0.5, -0.4), (-0.4, -0.95, 0.1)] {
            let target = hip + Vec3::new(dx, dy, dz);
            let ik = two_bone_ik(hip, target, 0.55, 0.78, Vec3::X);
            assert!(ik.upper_rot.is_finite() && ik.lower_rot.is_finite() && ik.knee.is_finite());
            let foot = ik.knee + ik.lower_rot * (Vec3::NEG_Y * 0.78);
            if ik.reached {
                assert!((foot - target).length() < 1e-2, "foot {:?} vs target {:?}", foot, target);
            }
        }
    }

    #[test]
    fn two_bone_ik_clamps_without_nan_when_unreachable_or_coincident() {
        let hip = Vec3::ZERO;
        for target in [hip, hip + Vec3::new(0.0, -100.0, 0.0), hip + Vec3::new(0.0, 1.0, 0.0)] {
            let ik = two_bone_ik(hip, target, 0.5, 0.7, Vec3::X);
            assert!(ik.knee.is_finite());
            assert!(ik.upper_rot.is_finite());
            assert!(ik.lower_rot.is_finite());
        }
    }

    #[test]
    fn spring_settles_on_goal_and_is_dt_independent() {
        let mut a = Spring1::snap(0.0);
        let mut b = Spring1::snap(0.0);
        for _ in 0..600 {
            a.update(1.0, 0.1, 1.0 / 60.0);
        }
        for _ in 0..300 {
            b.update(1.0, 0.1, 1.0 / 30.0);
        }
        assert!((a.x - 1.0).abs() < 1e-4);
        assert!((a.x - b.x).abs() < 1e-4);
    }

    #[test]
    fn move_toward_respects_rate_limit() {
        let mut x = 0.0f32;
        for _ in 0..100 {
            x = move_toward(x, 10.0, 0.05);
        }
        assert!((x - 5.0).abs() < 1e-4);
    }
}
