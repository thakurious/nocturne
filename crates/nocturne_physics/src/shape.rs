//! Collision shapes: Box, Sphere, Capsule (axis = local Y). Mass properties and bounds.

use glam::{Mat3, Quat, Vec3};
use nocturne_core::Aabb;

/// Convex primitive. For `Capsule`, `half_height` is the half-length of the core segment between the two
/// hemisphere centres (total height = 2 * (half_height + radius)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Box { half: Vec3 },
    Sphere { radius: f32 },
    Capsule { radius: f32, half_height: f32 },
}

impl Shape {
    pub fn volume(&self) -> f32 {
        use std::f32::consts::PI;
        match *self {
            Shape::Box { half } => 8.0 * half.x * half.y * half.z,
            Shape::Sphere { radius } => 4.0 / 3.0 * PI * radius * radius * radius,
            Shape::Capsule { radius, half_height } => {
                PI * radius * radius * 2.0 * half_height + 4.0 / 3.0 * PI * radius * radius * radius
            }
        }
    }

    /// Principal moments of inertia (diagonal, local frame) for total mass `m`.
    pub fn inertia_diag(&self, m: f32) -> Vec3 {
        match *self {
            Shape::Box { half } => {
                let (x, y, z) = (half.x * 2.0, half.y * 2.0, half.z * 2.0);
                Vec3::new(y * y + z * z, x * x + z * z, x * x + y * y) * (m / 12.0)
            }
            Shape::Sphere { radius } => Vec3::splat(0.4 * m * radius * radius),
            Shape::Capsule { radius, half_height } => {
                let r = radius;
                let vc = std::f32::consts::PI * r * r * 2.0 * half_height;
                let vs = 4.0 / 3.0 * std::f32::consts::PI * r * r * r;
                let (mc, ms) = (m * vc / (vc + vs), m * vs / (vc + vs));
                let h = 2.0 * half_height;
                let iy = 0.5 * mc * r * r + 0.4 * ms * r * r;
                // cylinder about a transverse axis + two hemispheres (parallel axis through the capsule centre)
                let ix_cyl = mc * (3.0 * r * r + h * h) / 12.0;
                let mh = ms * 0.5;
                let hh = half_height;
                let ix_hemi = 0.4 * mh * r * r + mh * hh * hh + mh * hh * 0.75 * r;
                let ix = ix_cyl + 2.0 * ix_hemi;
                Vec3::new(ix, iy, ix)
            }
        }
    }

    pub fn aabb(&self, pos: Vec3, rot: Quat) -> Aabb {
        match *self {
            Shape::Sphere { radius } => Aabb { min: pos - Vec3::splat(radius), max: pos + Vec3::splat(radius) },
            Shape::Box { half } => {
                let m = Mat3::from_quat(rot);
                let e = m.x_axis.abs() * half.x + m.y_axis.abs() * half.y + m.z_axis.abs() * half.z;
                Aabb { min: pos - e, max: pos + e }
            }
            Shape::Capsule { radius, half_height } => {
                let a = (rot * Vec3::Y).abs() * half_height + Vec3::splat(radius);
                Aabb { min: pos - a, max: pos + a }
            }
        }
    }

    /// Radius of a sphere centred on the body that contains the shape.
    pub fn bound_radius(&self) -> f32 {
        match *self {
            Shape::Box { half } => half.length(),
            Shape::Sphere { radius } => radius,
            Shape::Capsule { radius, half_height } => radius + half_height,
        }
    }

    /// Radius of a sphere that fits inside the shape (used by CCD sweeps).
    pub fn inner_radius(&self) -> f32 {
        match *self {
            Shape::Box { half } => half.min_element(),
            Shape::Sphere { radius } => radius,
            Shape::Capsule { radius, .. } => radius,
        }
    }

    /// Radius used for rolling resistance (0 for boxes).
    pub fn rolling_radius(&self) -> f32 {
        match *self {
            Shape::Box { .. } => 0.0,
            Shape::Sphere { radius } => radius,
            Shape::Capsule { radius, .. } => radius,
        }
    }

    pub(crate) fn kind_order(&self) -> u8 {
        match self {
            Shape::Sphere { .. } => 0,
            Shape::Capsule { .. } => 1,
            Shape::Box { .. } => 2,
        }
    }
}
