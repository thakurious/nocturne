//! Wheel-sphere suspension cast against `nocturne_physics::PhysicsWorld`: a wheel-radius sphere
//! sweep plus a 3-ray longitudinal wheel-arc fallback gives smooth curb / ramp-lip rollover
//! (no center-pinhole popping), with asymmetric bump/rebound damping, a progressive bump stop
//! near full compression and front/rear anti-roll (sway) bars.

use crate::config::SuspensionDesc;
use glam::Vec3;
use nocturne_core::{Ray, SurfaceKind};
use nocturne_physics::{BodyHandle, PhysicsWorld, QueryFilter};

/// Result of one downward suspension raycast that reached the ground.
#[derive(Clone, Copy, Debug)]
pub struct WheelContact {
    /// Chassis hardpoint (ray origin) in world space.
    pub hardpoint: Vec3,
    /// Distance from hardpoint to the ground hit along the strut (m).
    pub distance: f32,
    /// Suspension compression in `[0, rest_length]` (m).
    pub compression: f32,
    /// Ground contact point in world space.
    pub point: Vec3,
    /// Ground contact normal (unit, pointing up toward the chassis).
    pub normal: Vec3,
    /// Surface material at the hit.
    pub surface: SurfaceKind,
    /// Wheel centre in world space (contact point lifted by wheel radius along the normal).
    pub wheel_center: Vec3,
}

/// Suspension force breakdown for one wheel (all along the contact normal, newtons).
#[derive(Clone, Copy, Debug, Default)]
pub struct SuspensionForces {
    /// Linear spring force `k * compression`.
    pub spring: f32,
    /// Asymmetric hydraulic damper force (signed: positive pushes chassis up).
    pub damper: f32,
    /// Progressive bump-stop force.
    pub bump_stop: f32,
    /// Anti-roll bar contribution (signed).
    pub anti_roll: f32,
    /// Clamped total upward force actually applied (`>= 0`).
    pub total: f32,
}

/// Cast a wheel strut downward from `origin` along `down` using a wheel-radius sphere sweep and
/// return contact information if the tire touches within `rest_length + wheel_radius`. The vehicle
/// chassis body is ignored.
///
/// The sphere sweep replaces the old single center pinhole ray: because the tire volume (not a
/// point) contacts the terrain, curbs, ramp lips and triangle seams engage smoothly over the wheel
/// radius and produce a progressive compression ramp instead of a vertical pop. Three longitudinal
/// wheel-arc rays serve as a robust multi-point fallback for numerical edge cases.
pub fn cast_wheel(
    world: &PhysicsWorld,
    chassis: BodyHandle,
    origin: Vec3,
    down: Vec3,
    rest_length: f32,
    wheel_radius: f32,
) -> Option<WheelContact> {
    cast_wheel_arc(world, chassis, origin, down, Vec3::ZERO, rest_length, wheel_radius)
}

/// Multi-point / sphere-cast wheel contact with an explicit rolling direction `heading` used by
/// the 3-ray longitudinal wheel-arc fallback. A zero or degenerate `heading` uses the central ray
/// only for the fallback.
#[allow(clippy::too_many_arguments)]
pub fn cast_wheel_arc(
    world: &PhysicsWorld,
    chassis: BodyHandle,
    origin: Vec3,
    down: Vec3,
    heading: Vec3,
    rest_length: f32,
    wheel_radius: f32,
) -> Option<WheelContact> {
    if !origin.is_finite() || !down.is_finite() || down.length_squared() < 1e-8 {
        return None;
    }
    if !(rest_length > 0.0 && rest_length.is_finite()) || !(wheel_radius > 0.0 && wheel_radius.is_finite()) {
        return None;
    }
    let down = down.normalize();
    let filter = QueryFilter::default().excluding(chassis);
    // Primary: sweep a sphere of wheel radius from the strut hardpoint down through full droop.
    // `t` is the sphere-center travel, so compression = rest_length - t exactly matches the old
    // pinhole ray on flat ground while rolling smoothly over edges and lips.
    if let Some(hit) = world.sphere_cast(origin, wheel_radius, down, rest_length, filter) {
        if hit.t.is_finite() && hit.t >= 0.0 && hit.t <= rest_length + 1e-4 {
            if let Some(contact) = sphere_hit_to_contact(
                origin,
                down,
                rest_length,
                wheel_radius,
                hit.t,
                hit.point,
                hit.normal,
                hit.surface,
            ) {
                return Some(contact);
            }
        }
    }
    // Fallback: sample the ground along the longitudinal wheel arc (leading / centre / trailing
    // contact patches) and pick the strongest support. This keeps thin or edge-grazing geometry
    // from dropping the wheel entirely if the swept sphere misses it.
    let up_hint = -down;
    let fwd = if heading.is_finite() {
        let h = heading - down * heading.dot(down);
        if h.length_squared() > 1e-8 {
            h.normalize()
        } else {
            Vec3::ZERO
        }
    } else {
        Vec3::ZERO
    };
    let offsets: [f32; 3] = if fwd == Vec3::ZERO {
        [0.0, 0.0, 0.0]
    } else {
        [-0.55 * wheel_radius, 0.0, 0.55 * wheel_radius]
    };
    let max_t = rest_length + wheel_radius;
    let mut best: Option<WheelContact> = None;
    for off in offsets {
        let o = origin + fwd * off;
        let Some(hit) = world.raycast(Ray::new(o, down), max_t, filter) else { continue };
        if !hit.t.is_finite() || hit.t < 0.0 || hit.t > max_t + 1e-4 || !hit.point.is_finite() {
            continue;
        }
        let normal = if hit.normal.is_finite() && hit.normal.length_squared() > 1e-8 {
            let n = hit.normal.normalize();
            if n.dot(up_hint) > 0.15 {
                n
            } else {
                up_hint
            }
        } else {
            up_hint
        };
        let t = hit.t.max(0.0);
        let raw_comp = rest_length + wheel_radius - t;
        if raw_comp <= 0.0 {
            continue;
        }
        let comp = raw_comp.clamp(0.0, rest_length);
        if comp <= 0.0 {
            continue;
        }
        let better = best.map_or(true, |b| comp > b.compression);
        if better {
            let wheel_center = hit.point + normal * wheel_radius;
            best = Some(WheelContact {
                hardpoint: origin,
                distance: t,
                compression: comp,
                point: hit.point,
                normal,
                surface: hit.surface,
                wheel_center,
            });
        }
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn sphere_hit_to_contact(
    origin: Vec3,
    down: Vec3,
    rest_length: f32,
    wheel_radius: f32,
    t: f32,
    point: Vec3,
    raw_normal: Vec3,
    surface: SurfaceKind,
) -> Option<WheelContact> {
    let t = t.max(0.0).min(rest_length);
    let raw_comp = rest_length - t;
    if raw_comp <= 0.0 {
        return None;
    }
    let up_hint = -down;
    let normal = if raw_normal.is_finite() && raw_normal.length_squared() > 1e-8 {
        let n = raw_normal.normalize();
        if n.dot(up_hint) > 0.15 {
            n
        } else {
            up_hint
        }
    } else {
        up_hint
    };
    let fallback_center = origin + down * t;
    let wheel_center = if point.is_finite() {
        let p = point + normal * wheel_radius;
        if p.is_finite() {
            p
        } else {
            fallback_center
        }
    } else {
        fallback_center
    };
    let point = if point.is_finite() { point } else { fallback_center - normal * wheel_radius };
    let compression = raw_comp.clamp(0.0, rest_length);
    Some(WheelContact {
        hardpoint: origin,
        distance: t + wheel_radius,
        compression,
        point,
        normal,
        surface,
        wheel_center,
    })
}

/// Linear spring + progressive bump stop + asymmetric damper for one wheel.
///
/// `compression` is in metres (`0` at full droop, `rest_length` at full bump) and
/// `compression_velocity` is positive while compressing, negative while extending. Rebound damping
/// is intentionally stiffer than bump damping so landings and potholes absorb without pogo bounce.
pub fn wheel_force(desc: &SuspensionDesc, compression: f32, compression_velocity: f32) -> SuspensionForces {
    let rest = if desc.rest_length.is_finite() { desc.rest_length.max(1e-4) } else { 0.3 };
    let comp = if compression.is_finite() { compression.clamp(0.0, rest) } else { 0.0 };
    let cvel = if compression_velocity.is_finite() { compression_velocity } else { 0.0 };
    let spring = if desc.spring_rate.is_finite() { desc.spring_rate.max(0.0) * comp } else { 0.0 };

    let start = if desc.bump_stop_start.is_finite() { desc.bump_stop_start.clamp(0.05, 0.98) } else { 0.85 };
    let bump_start = rest * start;
    let bump_len = (rest * (1.0 - start)).max(1e-4);
    let bump_stop = if comp > bump_start && desc.bump_stop_stiffness.is_finite() && desc.bump_stop_stiffness > 0.0 {
        let over = comp - bump_start;
        desc.bump_stop_stiffness * over * over / bump_len
    } else {
        0.0
    };

    let damping = if cvel >= 0.0 {
        if desc.bump_damping.is_finite() { desc.bump_damping.max(0.0) } else { 0.0 }
    } else if desc.rebound_damping.is_finite() {
        desc.rebound_damping.max(0.0)
    } else {
        0.0
    };
    let damper = damping * cvel;
    let total = (spring + damper + bump_stop).max(0.0);
    SuspensionForces { spring, damper, bump_stop, anti_roll: 0.0, total }
}

/// Anti-roll bar transfer between the left and right wheel of one axle.
///
/// Returns `(delta_left, delta_right)` in newtons to add to each grounded wheel's suspension force.
/// The more compressed side receives extra upward force and the more extended side an equal
/// downward force (clamped to zero by the caller when the wheel would be lifted off the ground).
pub fn anti_roll_transfer(
    stiffness: f32,
    comp_left: f32,
    comp_right: f32,
    left_grounded: bool,
    right_grounded: bool,
) -> (f32, f32) {
    if !(stiffness > 0.0 && stiffness.is_finite()) {
        return (0.0, 0.0);
    }
    let cl = if comp_left.is_finite() { comp_left.max(0.0) } else { 0.0 };
    let cr = if comp_right.is_finite() { comp_right.max(0.0) } else { 0.0 };
    let d = stiffness * (cl - cr);
    let dl = if left_grounded { d } else { 0.0 };
    let dr = if right_grounded { -d } else { 0.0 };
    (dl, dr)
}
