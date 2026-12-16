//! Collision shapes: Box, Sphere, Capsule (axis = local Y) and Copy-preserving handles for
//! world-owned convex hulls, triangle meshes and compounds. Mass properties and bounds.

use glam::{Mat3, Quat, Vec3};
use nocturne_core::Aabb;

/// Generational handle to a convex hull stored in a `PhysicsWorld`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HullHandle(pub u32, pub u32);
/// Generational handle to a triangle mesh stored in a `PhysicsWorld`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TriMeshHandle(pub u32, pub u32);
/// Generational handle to a compound shape stored in a `PhysicsWorld`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CompoundHandle(pub u32, pub u32);

/// NaN payload tags used to carry handle shapes inside the `Box` variant without adding new enum
/// variants. Keeping the enum at the original three variants is what lets existing downstream
/// exhaustive matches (Kestrel Range) keep compiling with zero edits while `Shape` stays `Copy`.
const TAG_BASE: u32 = 0x7fc0_0000;
const TAG_HULL: u32 = TAG_BASE | 1;
const TAG_TRIMESH: u32 = TAG_BASE | 2;
const TAG_COMPOUND: u32 = TAG_BASE | 3;

/// Primitive payload of a shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeData {
    Box { half: Vec3 },
    Sphere { radius: f32 },
    Capsule { radius: f32, half_height: f32 },
    ConvexHull(HullHandle),
    TriMesh(TriMeshHandle),
    Compound(CompoundHandle),
}

/// Collision shape. For `Capsule`, `half_height` is the half-length of the core segment between the two
/// hemisphere centres (total height = 2 * (half_height + radius)).
///
/// Hull, trimesh and compound shapes are constructed with `Shape::ConvexHull(handle)`,
/// `Shape::TriMesh(handle)` and `Shape::Compound(handle)` using handles returned by the matching
/// `PhysicsWorld::add_*` builders. They are still `Copy` values and compare by value.
#[derive(Clone, Copy)]
pub enum Shape {
    Box { half: Vec3 },
    Sphere { radius: f32 },
    Capsule { radius: f32, half_height: f32 },
}

impl Shape {
    /// Handle-carrying shape for a convex hull added with `PhysicsWorld::add_convex_hull`.
    #[allow(non_snake_case)]
    pub fn ConvexHull(h: HullHandle) -> Shape {
        encode(TAG_HULL, h.0, h.1)
    }
    /// Handle-carrying shape for a triangle mesh added with `PhysicsWorld::add_trimesh`.
    #[allow(non_snake_case)]
    pub fn TriMesh(h: TriMeshHandle) -> Shape {
        encode(TAG_TRIMESH, h.0, h.1)
    }
    /// Handle-carrying shape for a compound added with `PhysicsWorld::add_compound`.
    #[allow(non_snake_case)]
    pub fn Compound(h: CompoundHandle) -> Shape {
        encode(TAG_COMPOUND, h.0, h.1)
    }

    /// Alias for `Shape::ConvexHull`.
    pub fn convex_hull(h: HullHandle) -> Shape {
        encode(TAG_HULL, h.0, h.1)
    }
    /// Alias for `Shape::TriMesh`.
    pub fn trimesh(h: TriMeshHandle) -> Shape {
        encode(TAG_TRIMESH, h.0, h.1)
    }
    /// Alias for `Shape::Compound`.
    pub fn compound(h: CompoundHandle) -> Shape {
        encode(TAG_COMPOUND, h.0, h.1)
    }

    /// Decode the shape into its primitive or handle payload.
    pub fn data(&self) -> ShapeData {
        match *self {
            Shape::Box { half } => {
                if let Some(kind) = decode_tag(half.x) {
                    let a = half.y.to_bits();
                    let b = half.z.to_bits();
                    match kind {
                        TAG_HULL => ShapeData::ConvexHull(HullHandle(a, b)),
                        TAG_TRIMESH => ShapeData::TriMesh(TriMeshHandle(a, b)),
                        _ => ShapeData::Compound(CompoundHandle(a, b)),
                    }
                } else {
                    ShapeData::Box { half }
                }
            }
            Shape::Sphere { radius } => ShapeData::Sphere { radius },
            Shape::Capsule { radius, half_height } => ShapeData::Capsule { radius, half_height },
        }
    }

    /// True if this shape is a world-owned handle variant.
    pub fn is_handle_shape(&self) -> bool {
        !matches!(self.data(), ShapeData::Box { .. } | ShapeData::Sphere { .. } | ShapeData::Capsule { .. })
    }

    pub fn volume(&self) -> f32 {
        use std::f32::consts::PI;
        match self.data() {
            ShapeData::Box { half } => 8.0 * half.x * half.y * half.z,
            ShapeData::Sphere { radius } => 4.0 / 3.0 * PI * radius * radius * radius,
            ShapeData::Capsule { radius, half_height } => {
                PI * radius * radius * 2.0 * half_height + 4.0 / 3.0 * PI * radius * radius * radius
            }
            // Conservative fallback: exact mass properties for hulls/meshes/compounds are resolved
            // from the world-owned shape table inside `PhysicsWorld::add_body`.
            ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => 1.0,
        }
    }

    /// Principal moments of inertia (diagonal, local frame) for total mass `m`.
    pub fn inertia_diag(&self, m: f32) -> Vec3 {
        match self.data() {
            ShapeData::Box { half } => {
                let (x, y, z) = (half.x * 2.0, half.y * 2.0, half.z * 2.0);
                Vec3::new(y * y + z * z, x * x + z * z, x * x + y * y) * (m / 12.0)
            }
            ShapeData::Sphere { radius } => Vec3::splat(0.4 * m * radius * radius),
            ShapeData::Capsule { radius, half_height } => {
                let r = radius;
                let vc = std::f32::consts::PI * r * r * 2.0 * half_height;
                let vs = 4.0 / 3.0 * std::f32::consts::PI * r * r * r;
                let (mc, ms) = (m * vc / (vc + vs), m * vs / (vc + vs));
                let h = 2.0 * half_height;
                let iy = 0.5 * mc * r * r + 0.4 * ms * r * r;
                let ix_cyl = mc * (3.0 * r * r + h * h) / 12.0;
                let mh = ms * 0.5;
                let hh = half_height;
                let ix_hemi = 0.4 * mh * r * r + mh * hh * hh + mh * hh * 0.75 * r;
                let ix = ix_cyl + 2.0 * ix_hemi;
                Vec3::new(ix, iy, ix)
            }
            ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => {
                Vec3::splat(0.4 * m)
            }
        }
    }

    pub fn aabb(&self, pos: Vec3, rot: Quat) -> Aabb {
        match self.data() {
            ShapeData::Sphere { radius } => Aabb { min: pos - Vec3::splat(radius), max: pos + Vec3::splat(radius) },
            ShapeData::Box { half } => {
                let m = Mat3::from_quat(rot);
                let e = m.x_axis.abs() * half.x + m.y_axis.abs() * half.y + m.z_axis.abs() * half.z;
                Aabb { min: pos - e, max: pos + e }
            }
            ShapeData::Capsule { radius, half_height } => {
                let a = (rot * Vec3::Y).abs() * half_height + Vec3::splat(radius);
                Aabb { min: pos - a, max: pos + a }
            }
            ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => {
                let h = Vec3::splat(1.0);
                Aabb { min: pos - h, max: pos + h }
            }
        }
    }

    /// Radius of a sphere centred on the body that contains the shape.
    pub fn bound_radius(&self) -> f32 {
        match self.data() {
            ShapeData::Box { half } => half.length(),
            ShapeData::Sphere { radius } => radius,
            ShapeData::Capsule { radius, half_height } => radius + half_height,
            ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => 1.0,
        }
    }

    /// Radius of a sphere that fits inside the shape (used by CCD sweeps).
    pub fn inner_radius(&self) -> f32 {
        match self.data() {
            ShapeData::Box { half } => half.min_element(),
            ShapeData::Sphere { radius } => radius,
            ShapeData::Capsule { radius, .. } => radius,
            ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => 0.05,
        }
    }

    /// Radius used for rolling resistance (0 for boxes).
    pub fn rolling_radius(&self) -> f32 {
        match self.data() {
            ShapeData::Box { .. } => 0.0,
            ShapeData::Sphere { radius } => radius,
            ShapeData::Capsule { radius, .. } => radius,
            ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => 0.0,
        }
    }
}

fn encode(kind: u32, a: u32, b: u32) -> Shape {
    Shape::Box { half: Vec3::new(f32::from_bits(kind), f32::from_bits(a), f32::from_bits(b)) }
}

fn decode_tag(tag: f32) -> Option<u32> {
    let bits = tag.to_bits();
    if bits == TAG_HULL || bits == TAG_TRIMESH || bits == TAG_COMPOUND {
        Some(bits)
    } else {
        None
    }
}

impl PartialEq for Shape {
    fn eq(&self, other: &Self) -> bool {
        self.data() == other.data()
    }
}

impl std::fmt::Debug for Shape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.data() {
            ShapeData::Box { half } => f.debug_struct("Box").field("half", &half).finish(),
            ShapeData::Sphere { radius } => f.debug_struct("Sphere").field("radius", &radius).finish(),
            ShapeData::Capsule { radius, half_height } => {
                f.debug_struct("Capsule").field("radius", &radius).field("half_height", &half_height).finish()
            }
            ShapeData::ConvexHull(h) => f.debug_tuple("ConvexHull").field(&h).finish(),
            ShapeData::TriMesh(h) => f.debug_tuple("TriMesh").field(&h).finish(),
            ShapeData::Compound(h) => f.debug_tuple("Compound").field(&h).finish(),
        }
    }
}
