//! Bodies, handles and descriptors.

use crate::shape::{Shape, ShapeData};
use glam::{Mat3, Quat, Vec3};
use nocturne_core::{Aabb, SurfaceKind};

/// Generational handle to a dynamic body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyHandle(pub u32, pub u32);
/// Generational handle to a static collider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StaticHandle(pub u32, pub u32);

/// Default collision layer for bodies/statics (bit 0).
pub const LAYER_DEFAULT: u32 = 1;

#[derive(Clone, Debug)]
pub struct BodyDesc {
    pub shape: Shape,
    pub pos: Vec3,
    pub rot: Quat,
    pub linvel: Vec3,
    pub angvel: Vec3,
    /// kg/m^3, used unless `mass` is `Some`.
    pub density: f32,
    pub mass: Option<f32>,
    pub friction: f32,
    pub restitution: f32,
    pub surface: SurfaceKind,
    pub user: u64,
    pub can_sleep: bool,
    pub gravity_scale: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Sweep against statics + terrain so fast small bodies cannot tunnel.
    pub ccd: bool,
    pub layer: u32,
    pub mask: u32,
    /// Infinite mass, never moves, still collides (frozen props, player proxy). Move it via `body_mut`.
    pub fixed: bool,
}

impl Default for BodyDesc {
    fn default() -> Self {
        Self {
            shape: Shape::Sphere { radius: 0.5 },
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            linvel: Vec3::ZERO,
            angvel: Vec3::ZERO,
            density: 600.0,
            mass: None,
            friction: 0.6,
            restitution: 0.1,
            surface: SurfaceKind::Wood,
            user: 0,
            can_sleep: true,
            gravity_scale: 1.0,
            linear_damping: 0.01,
            angular_damping: 0.05,
            ccd: false,
            layer: LAYER_DEFAULT,
            mask: u32::MAX,
            fixed: false,
        }
    }
}

impl BodyDesc {
    pub fn new(shape: Shape, pos: Vec3) -> Self {
        Self { shape, pos, ..Default::default() }
    }
    /// Take friction/restitution defaults from a surface.
    pub fn with_surface(mut self, s: SurfaceKind) -> Self {
        let (f, r) = s.physical();
        self.surface = s;
        self.friction = f;
        self.restitution = r;
        self
    }
}

#[derive(Clone, Debug)]
pub struct Body {
    pub pos: Vec3,
    pub rot: Quat,
    pub linvel: Vec3,
    pub angvel: Vec3,
    pub mass: f32,
    pub inv_mass: f32,
    /// Inverse principal inertia (local frame, diagonal).
    pub inv_inertia_local: Vec3,
    pub shape: Shape,
    pub surface: SurfaceKind,
    pub user: u64,
    pub friction: f32,
    pub restitution: f32,
    pub sleeping: bool,
    pub can_sleep: bool,
    pub gravity_scale: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub ccd: bool,
    pub layer: u32,
    pub mask: u32,
    pub fixed: bool,
    pub prev_pos: Vec3,
    pub prev_rot: Quat,
    pub(crate) local_aabb_min: Vec3,
    pub(crate) local_aabb_max: Vec3,
    pub(crate) local_bound_radius: f32,
}

impl Body {
    pub(crate) fn from_desc(d: &BodyDesc) -> Self {
        let vol = d.shape.volume().max(1e-9);
        let (mass, inv_mass, inv_i) = if d.fixed {
            (0.0, 0.0, Vec3::ZERO)
        } else {
            let m = d.mass.unwrap_or(d.density * vol).max(1e-4);
            let i = d.shape.inertia_diag(m);
            (
                m,
                1.0 / m,
                Vec3::new(1.0 / i.x.max(1e-9), 1.0 / i.y.max(1e-9), 1.0 / i.z.max(1e-9)),
            )
        };
        let rot = if d.rot.is_finite() && d.rot.length_squared() > 1e-6 {
            d.rot.normalize()
        } else {
            Quat::IDENTITY
        };
        // Primitive local bounds; the world overrides these for handle shapes.
        let (local_aabb_min, local_aabb_max, local_bound_radius) = match d.shape.data() {
            ShapeData::Box { half } => {
                let h = half.abs();
                (-h, h, h.length())
            }
            ShapeData::Sphere { radius } => {
                let r = radius.max(0.0);
                (Vec3::splat(-r), Vec3::splat(r), r)
            }
            ShapeData::Capsule { radius, half_height } => {
                let (r, hh) = (radius.max(0.0), half_height.abs());
                (Vec3::new(-r, -hh - r, -r), Vec3::new(r, hh + r, r), r + hh)
            }
            ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => {
                (Vec3::splat(0.5), Vec3::splat(0.5), 1.0)
            }
        };
        Body {
            pos: d.pos,
            rot,
            linvel: d.linvel,
            angvel: d.angvel,
            mass,
            inv_mass,
            inv_inertia_local: inv_i,
            shape: d.shape,
            surface: d.surface,
            user: d.user,
            friction: d.friction,
            restitution: d.restitution,
            sleeping: d.fixed,
            can_sleep: d.can_sleep,
            gravity_scale: d.gravity_scale,
            linear_damping: d.linear_damping,
            angular_damping: d.angular_damping,
            ccd: d.ccd,
            layer: d.layer,
            mask: d.mask,
            fixed: d.fixed,
            prev_pos: d.pos,
            prev_rot: rot,
            local_aabb_min,
            local_aabb_max,
            local_bound_radius,
        }
    }

    pub(crate) fn set_local_bounds(&mut self, min: Vec3, max: Vec3) {
        if min.is_finite() && max.is_finite() && min.cmple(max).all() {
            self.local_aabb_min = min;
            self.local_aabb_max = max;
            self.local_bound_radius = max.abs().max_element().max(min.abs().max_element());
        }
    }

    pub fn inv_inertia_world(&self) -> Mat3 {
        crate::math::inv_inertia_world(self.rot, self.inv_inertia_local)
    }
    pub fn aabb(&self) -> Aabb {
        let center_local = (self.local_aabb_min + self.local_aabb_max) * 0.5;
        let half = (self.local_aabb_max - self.local_aabb_min) * 0.5;
        let m = Mat3::from_quat(self.rot);
        let e = m.x_axis.abs() * half.x + m.y_axis.abs() * half.y + m.z_axis.abs() * half.z;
        let c = self.pos + self.rot * center_local;
        Aabb { min: c - e, max: c + e }
    }
    /// Velocity of the material point at world position `p`.
    pub fn velocity_at(&self, p: Vec3) -> Vec3 {
        self.linvel + self.angvel.cross(p - self.pos)
    }
    pub fn is_awake(&self) -> bool {
        !self.sleeping && !self.fixed
    }

}
