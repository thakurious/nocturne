//! Shared geometric contract types.

use glam::{Mat4, Quat, Vec2, Vec3};

/// Rigid transform with non-uniform scale. `matrix() = T * R * S`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self { pos: Vec3::ZERO, rot: Quat::IDENTITY, scale: Vec3::ONE };

    pub fn from_pos(pos: Vec3) -> Self {
        Self { pos, ..Self::IDENTITY }
    }
    pub fn from_pos_rot(pos: Vec3, rot: Quat) -> Self {
        Self { pos, rot, scale: Vec3::ONE }
    }
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rot, self.pos)
    }
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        self.pos + self.rot * (p * self.scale)
    }
    pub fn transform_dir(&self, d: Vec3) -> Vec3 {
        self.rot * d
    }
    /// Interpolate (lerp pos/scale, slerp rot). Used for render interpolation between sim ticks.
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        Self {
            pos: self.pos.lerp(other.pos, t),
            rot: self.rot.slerp(other.rot, t),
            scale: self.scale.lerp(other.scale, t),
        }
    }
}

/// Axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    /// An inverted box: `grow` any point to make it valid.
    pub const EMPTY: Self = Self { min: Vec3::splat(f32::INFINITY), max: Vec3::splat(f32::NEG_INFINITY) };

    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }
    pub fn from_center_half(center: Vec3, half: Vec3) -> Self {
        Self { min: center - half, max: center + half }
    }
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
    pub fn half_extents(&self) -> Vec3 {
        (self.max - self.min) * 0.5
    }
    pub fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    pub fn expanded(&self, by: f32) -> Aabb {
        Aabb { min: self.min - Vec3::splat(by), max: self.max + Vec3::splat(by) }
    }
    pub fn overlaps(&self, o: &Aabb) -> bool {
        self.min.cmple(o.max).all() && o.min.cmple(self.max).all()
    }
    pub fn contains_point(&self, p: Vec3) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }
    pub fn is_valid(&self) -> bool {
        self.min.cmple(self.max).all()
    }
    /// World-space AABB of this box after an affine transform.
    pub fn transformed(&self, m: &Mat4) -> Aabb {
        let c = m.transform_point3(self.center());
        let h = self.half_extents();
        let ax = m.x_axis.truncate().abs() * h.x;
        let ay = m.y_axis.truncate().abs() * h.y;
        let az = m.z_axis.truncate().abs() * h.z;
        let e = ax + ay + az;
        Aabb { min: c - e, max: c + e }
    }
}

/// Oriented box: used for static level collision, nav obstacle stamping and audio occlusion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obb {
    pub center: Vec3,
    pub half: Vec3,
    pub rot: Quat,
}

impl Obb {
    pub fn new(center: Vec3, half: Vec3, rot: Quat) -> Self {
        Self { center, half, rot }
    }
    pub fn axis_aligned(center: Vec3, half: Vec3) -> Self {
        Self { center, half, rot: Quat::IDENTITY }
    }
    pub fn aabb(&self) -> Aabb {
        let m = glam::Mat3::from_quat(self.rot);
        let e = m.x_axis.abs() * self.half.x + m.y_axis.abs() * self.half.y + m.z_axis.abs() * self.half.z;
        Aabb { min: self.center - e, max: self.center + e }
    }
    pub fn contains_point(&self, p: Vec3) -> bool {
        let l = self.rot.inverse() * (p - self.center);
        l.abs().cmple(self.half).all()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    /// Must be normalised.
    pub dir: Vec3,
}

impl Ray {
    pub fn new(origin: Vec3, dir: Vec3) -> Self {
        Self { origin, dir: dir.normalize_or_zero() }
    }
    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
    }
}

/// Regular-grid terrain heightfield. THE terrain contract shared by procgen (creates it),
/// physics (collides with it), ai (builds nav from it) and render (meshes it).
///
/// Sample (ix, iz) sits at world `(origin.x + ix*cell, origin.y + h, origin.z + iz*cell)`.
/// `heights.len() == nx * nz`, row-major with z as the row: `heights[iz * nx + ix]`.
#[derive(Clone, Debug)]
pub struct Heightfield {
    pub nx: usize,
    pub nz: usize,
    /// Metres between samples (same on x and z).
    pub cell: f32,
    /// World position of sample (0,0) with height 0.
    pub origin: Vec3,
    pub heights: Vec<f32>,
}

impl Heightfield {
    pub fn new_flat(nx: usize, nz: usize, cell: f32, origin: Vec3) -> Self {
        Self { nx, nz, cell, origin, heights: vec![0.0; nx * nz] }
    }
    #[inline]
    pub fn sample(&self, ix: usize, iz: usize) -> f32 {
        self.heights[iz.min(self.nz - 1) * self.nx + ix.min(self.nx - 1)]
    }
    pub fn size_x(&self) -> f32 {
        (self.nx - 1) as f32 * self.cell
    }
    pub fn size_z(&self) -> f32 {
        (self.nz - 1) as f32 * self.cell
    }
    pub fn world_min(&self) -> Vec2 {
        Vec2::new(self.origin.x, self.origin.z)
    }
    pub fn world_max(&self) -> Vec2 {
        Vec2::new(self.origin.x + self.size_x(), self.origin.z + self.size_z())
    }
    pub fn contains_xz(&self, x: f32, z: f32) -> bool {
        let (mn, mx) = (self.world_min(), self.world_max());
        x >= mn.x && x <= mx.x && z >= mn.y && z <= mx.y
    }
    /// Bilinear world-space height (clamped to the field's edge outside its bounds).
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let fx = ((x - self.origin.x) / self.cell).clamp(0.0, (self.nx - 1) as f32);
        let fz = ((z - self.origin.z) / self.cell).clamp(0.0, (self.nz - 1) as f32);
        let ix = (fx.floor() as usize).min(self.nx - 2);
        let iz = (fz.floor() as usize).min(self.nz - 2);
        let tx = fx - ix as f32;
        let tz = fz - iz as f32;
        let h00 = self.sample(ix, iz);
        let h10 = self.sample(ix + 1, iz);
        let h01 = self.sample(ix, iz + 1);
        let h11 = self.sample(ix + 1, iz + 1);
        let a = h00 + (h10 - h00) * tx;
        let b = h01 + (h11 - h01) * tx;
        self.origin.y + a + (b - a) * tz
    }
    /// Smooth (central-difference) world-space normal.
    pub fn normal_at(&self, x: f32, z: f32) -> Vec3 {
        let e = self.cell;
        let dx = self.height_at(x + e, z) - self.height_at(x - e, z);
        let dz = self.height_at(x, z + e) - self.height_at(x, z - e);
        Vec3::new(-dx, 2.0 * e, -dz).normalize()
    }
    pub fn min_max_height(&self) -> (f32, f32) {
        let mut mn = f32::INFINITY;
        let mut mx = f32::NEG_INFINITY;
        for &h in &self.heights {
            mn = mn.min(h);
            mx = mx.max(h);
        }
        (self.origin.y + mn, self.origin.y + mx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heightfield_bilinear() {
        let mut hf = Heightfield::new_flat(3, 3, 2.0, Vec3::new(-2.0, 1.0, -2.0));
        hf.heights[1 * 3 + 1] = 4.0; // centre sample at world (0, _, 0)
        assert!((hf.height_at(0.0, 0.0) - 5.0).abs() < 1e-5);
        assert!((hf.height_at(-1.0, 0.0) - 3.0).abs() < 1e-5);
        assert!((hf.height_at(-100.0, -100.0) - 1.0).abs() < 1e-5);
        assert!(hf.normal_at(1.9, 1.9).y > 0.0);
    }

    #[test]
    fn aabb_transform() {
        let a = Aabb::from_center_half(Vec3::ZERO, Vec3::ONE);
        let m = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
        let t = a.transformed(&m);
        assert!((t.max.x - 2f32.sqrt()).abs() < 1e-4);
        assert!((t.max.y - 1.0).abs() < 1e-5);
    }
}
