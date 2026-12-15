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

/// Deterministic orthonormal tangent basis for unit normal `n` (Duff et al. branchless).
#[inline]
pub fn tangent_basis(n: Vec3) -> (Vec3, Vec3) {
    let sign = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    (
        Vec3::new(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x),
        Vec3::new(b, sign + n.y * n.y * a, -n.y),
    )
}

#[inline]
pub fn inv_inertia_world(rot: Quat, inv_local: Vec3) -> Mat3 {
    let r = Mat3::from_quat(rot);
    let rd = Mat3::from_cols(r.x_axis * inv_local.x, r.y_axis * inv_local.y, r.z_axis * inv_local.z);
    rd * r.transpose()
}

#[inline]
pub fn integrate_quat(q: Quat, w: Vec3, h: f32) -> Quat {
    let dq = Quat::from_xyzw(w.x, w.y, w.z, 0.0) * q;
    Quat::from_xyzw(q.x + 0.5 * h * dq.x, q.y + 0.5 * h * dq.y, q.z + 0.5 * h * dq.z, q.w + 0.5 * h * dq.w)
        .normalize()
}

#[inline]
pub fn trace3(m: &Mat3) -> f32 {
    m.x_axis.x + m.y_axis.y + m.z_axis.z
}

#[inline]
pub fn is_finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}
