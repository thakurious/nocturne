//! Small math helpers shared by the physics modules.

use glam::{Mat3, Quat, Vec3};

#[inline]
pub fn safe_normalize(v: Vec3, fallback: Vec3) -> Vec3 {
    let l2 = v.length_squared();
    if l2 > 1e-16 {
        v / l2.sqrt()
    } else {
        fallback
    }
}

#[inline]
pub fn inv_inertia_world(rot: Quat, inv_local: Vec3) -> Mat3 {
    let r = Mat3::from_quat(rot);
    let rd = Mat3::from_cols(r.x_axis * inv_local.x, r.y_axis * inv_local.y, r.z_axis * inv_local.z);
    rd * r.transpose()
}

#[inline]
pub fn is_finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}
