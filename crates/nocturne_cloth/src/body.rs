//! Analytic body colliders (capsules, spheres and ground planes) with exact SDF query.

use glam::Vec3;

/// Player / scene collider that cloth vertices collide against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyCollider {
    Capsule { a: Vec3, b: Vec3, r: f32 },
    Sphere { c: Vec3, r: f32 },
    GroundPlane { y: f32 },
}

impl BodyCollider {
    pub fn capsule(a: Vec3, b: Vec3, r: f32) -> Self {
        BodyCollider::Capsule { a, b, r }
    }
    pub fn sphere(c: Vec3, r: f32) -> Self {
        BodyCollider::Sphere { c, r }
    }
    pub fn ground_plane(y: f32) -> Self {
        BodyCollider::GroundPlane { y }
    }
    /// Compatibility alias for `ground_plane`.
    pub fn plane(y: f32) -> Self {
        BodyCollider::GroundPlane { y }
    }

    /// Signed distance to the collider surface (negative inside), outward unit normal,
    /// and the collider's displacement from `prev` at the closest point.
    #[inline]
    pub fn contact_info(&self, x: Vec3, prev: Option<&BodyCollider>) -> (f32, Vec3, Vec3) {
        match *self {
            BodyCollider::GroundPlane { y } => (x.y - y, Vec3::Y, Vec3::ZERO),
            BodyCollider::Sphere { c, r } => {
                let d = x - c;
                let len = d.length();
                let n = if len > 1e-8 { d / len } else { Vec3::Y };
                let disp = match prev {
                    Some(BodyCollider::Sphere { c: pc, .. }) => c - *pc,
                    _ => Vec3::ZERO,
                };
                (len - r, n, disp)
            }
            BodyCollider::Capsule { a, b, r } => {
                let ab = b - a;
                let len2 = ab.length_squared();
                let t = if len2 > 1e-12 { ((x - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let q = a + ab * t;
                let d = x - q;
                let len = d.length();
                let n = if len > 1e-8 { d / len } else { Vec3::Y };
                let disp = match prev {
                    Some(BodyCollider::Capsule { a: pa, b: pb, .. }) => {
                        let pab = *pa + (*pb - *pa) * t;
                        q - pab
                    }
                    _ => Vec3::ZERO,
                };
                (len - r, n, disp)
            }
        }
    }

    #[inline]
    pub fn sdf_and_normal(&self, x: Vec3) -> (f32, Vec3) {
        let (d, n, _) = self.contact_info(x, None);
        (d, n)
    }

    /// Interpolate between two colliders of matching kind (fallback snaps at the end).
    pub fn lerp(&self, other: &BodyCollider, t: f32) -> BodyCollider {
        match (*self, *other) {
            (BodyCollider::GroundPlane { y: y0 }, BodyCollider::GroundPlane { y: y1 }) => {
                BodyCollider::GroundPlane { y: y0 + (y1 - y0) * t }
            }
            (BodyCollider::Sphere { c: c0, r: r0 }, BodyCollider::Sphere { c: c1, r: r1 }) => {
                BodyCollider::Sphere { c: c0.lerp(c1, t), r: r0 + (r1 - r0) * t }
            }
            (
                BodyCollider::Capsule { a: a0, b: b0, r: r0 },
                BodyCollider::Capsule { a: a1, b: b1, r: r1 },
            ) => BodyCollider::Capsule {
                a: a0.lerp(a1, t),
                b: b0.lerp(b1, t),
                r: r0 + (r1 - r0) * t,
            },
            (_, b) => {
                if t >= 0.999 {
                    b
                } else {
                    *self
                }
            }
        }
    }

    /// Approximate bounding sphere (center, radius) for broad-phase culling.
    pub fn bound_sphere(&self) -> (Vec3, f32) {
        match *self {
            BodyCollider::GroundPlane { .. } => (Vec3::ZERO, f32::INFINITY),
            BodyCollider::Sphere { c, r } => (c, r),
            BodyCollider::Capsule { a, b, r } => ((a + b) * 0.5, (b - a).length() * 0.5 + r),
        }
    }

    /// Shift / interpolate a list of colliders, keeping the length of `self`.
    pub fn lerp_list(a: &[BodyCollider], b: &[BodyCollider], t: f32) -> Vec<BodyCollider> {
        a.iter()
            .zip(b.iter())
            .map(|(x, y)| x.lerp(y, t))
            .collect()
    }
}

/// Hard post-step SDF clearance projection against all colliders.
pub fn project_clearance_bodies(x: &mut [Vec3], colliders: &[BodyCollider], margin: f32) {
    if colliders.is_empty() {
        return;
    }
    for p in x.iter_mut() {
        for _pass in 0..3 {
            let mut changed = false;
            for c in colliders {
                let (sdf, n) = c.sdf_and_normal(*p);
                if sdf < margin {
                    *p += n * (margin - sdf);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdf_plane_sphere_capsule() {
        let p = BodyCollider::ground_plane(0.0);
        assert!((p.sdf_and_normal(Vec3::new(1.0, 2.0, -3.0)).0 - 2.0).abs() < 1e-6);
        let s = BodyCollider::sphere(Vec3::new(0.0, 1.0, 0.0), 0.5);
        let (d, n) = s.sdf_and_normal(Vec3::new(0.5, 1.0, 0.0));
        assert!((d).abs() < 1e-6);
        assert!((n - Vec3::X).length() < 1e-6);
        let c = BodyCollider::capsule(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0), 0.25);
        let (d2, n2) = c.sdf_and_normal(Vec3::new(0.3, 0.7, 0.0));
        assert!((d2 - 0.05).abs() < 1e-6);
        assert!((n2 - Vec3::X).length() < 1e-6);
        let (_, _, disp) = c.contact_info(
            Vec3::new(0.3, 0.7, 0.0),
            Some(&BodyCollider::capsule(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0), 0.25)),
        );
        assert!(disp.length() < 1e-6);
    }

    #[test]
    fn clearance_projection_is_non_penetrating() {
        let cols = vec![
            BodyCollider::ground_plane(0.0),
            BodyCollider::sphere(Vec3::new(0.0, 1.0, 0.0), 0.3),
        ];
        let mut x = vec![Vec3::new(0.0, -0.2, 0.0), Vec3::new(0.1, 1.0, 0.0), Vec3::new(0.0, 2.0, 0.0)];
        project_clearance_bodies(&mut x, &cols, 0.004);
        for p in &x {
            for c in &cols {
                assert!(c.sdf_and_normal(*p).0 >= 0.004 - 1e-5);
            }
        }
    }
}
