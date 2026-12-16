//! meshkit::part: the assembly-style builder (`Part`) and the kit output types (`Piece`, `Assembly`).
//!
//! ```ignore
//! let mut p = Part::new();
//! p.bevel_box(Xf::at(0., 1., 0.), Vec3::new(1., 1., 1.), 0.05).cyl(Xf::at(0., 2., 0.), 0.3, 1.0, 12, 0.02);
//! ```

use super::core::{MeshExt, Mesh, Xf};
use super::prims::*;
use glam::{Vec2, Vec3};
use nocturne_core::{Obb, SurfaceKind, Transform};

/// Level of detail for kit generation. LOD0 = High; the level registers "#lod1" (Medium) and "#lod2" (Low)
/// variants built by running the same code at a lower setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Detail {
    Low,
    Medium,
    High,
}

impl Detail {
    /// Scale a radial segment count: High = n, Medium ~ 2/3, Low ~ 1/3 (min 5).
    pub fn seg(self, n: usize) -> usize {
        match self {
            Detail::High => n,
            Detail::Medium => (n * 2 / 3).max(6),
            Detail::Low => (n / 3).max(5),
        }
    }
    /// Bevel segments for a bevel of radius `r` (metres).
    pub fn bevel_segs(self, r: f32) -> usize {
        match self {
            Detail::High => if r >= 0.04 { 3 } else if r >= 0.009 { 2 } else { 1 },
            Detail::Medium => if r >= 0.03 { 2 } else { 1 },
            Detail::Low => 1,
        }
    }
    /// Emit fasteners, seams and other fine greeble.
    pub fn fine(self) -> bool {
        self == Detail::High
    }
    /// Emit mid-scale detail (frames, brackets, hinges).
    pub fn mid(self) -> bool {
        self >= Detail::Medium
    }
}

#[derive(Clone)]
pub struct Part {
    pub mesh: Mesh,
    pub d: Detail,
}

impl Default for Part {
    fn default() -> Self {
        Part::new()
    }
}

impl Part {
    pub fn new() -> Self {
        Part { mesh: Mesh::default(), d: Detail::High }
    }
    pub fn with(d: Detail) -> Self {
        Part { mesh: Mesh::default(), d }
    }
    pub fn fine(&self) -> bool {
        self.d.fine()
    }
    pub fn mid(&self) -> bool {
        self.d.mid()
    }
    pub fn seg(&self, n: usize) -> usize {
        self.d.seg(n)
    }
    pub fn add(&mut self, m: &Mesh, xf: Xf) -> &mut Self {
        self.mesh.merge_xf(m, &xf.0);
        self
    }
    /// Add with an rgb vertex-colour multiplier (per-board / per-panel variation).
    pub fn add_c(&mut self, m: &Mesh, xf: Xf, rgb: [f32; 3]) -> &mut Self {
        let mut t = m.clone();
        t.tint(rgb);
        self.mesh.merge_xf(&t, &xf.0);
        self
    }
    pub fn box_c(&mut self, xf: Xf, half: Vec3, rgb: [f32; 3]) -> &mut Self {
        self.add_c(&box_(half), xf, rgb)
    }
    pub fn add_part(&mut self, p: &Part, xf: Xf) -> &mut Self {
        self.add(&p.mesh, xf)
    }
    /// `half` = half extents.
    pub fn bevel_box(&mut self, xf: Xf, half: Vec3, bevel: f32) -> &mut Self {
        if bevel < 0.0008 || (self.d == Detail::Low && bevel < 0.012) {
            return self.add(&box_(half), xf);
        }
        self.add(&bevel_box(half, bevel, self.d.bevel_segs(bevel)), xf)
    }
    pub fn box_(&mut self, xf: Xf, half: Vec3) -> &mut Self {
        self.add(&box_(half), xf)
    }
    /// Box from min corner to max corner (world/local coords), bevelled.
    pub fn slab(&mut self, min: Vec3, max: Vec3, bevel: f32) -> &mut Self {
        let c = (min + max) * 0.5;
        self.bevel_box(Xf::pos(c), (max - min) * 0.5, bevel)
    }
    pub fn cyl(&mut self, xf: Xf, r: f32, h: f32, segs: usize, bevel: f32) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&cylinder(r, h, sg, if self.d == Detail::Low { 0.0 } else { bevel }), xf)
    }
    pub fn frustum(&mut self, xf: Xf, r0: f32, r1: f32, h: f32, segs: usize) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&frustum(r0, r1, h, sg, 0.0), xf)
    }
    pub fn cone(&mut self, xf: Xf, r: f32, h: f32, segs: usize) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&cone(r, h, sg), xf)
    }
    pub fn tube(&mut self, xf: Xf, ro: f32, ri: f32, h: f32, segs: usize, bevel: f32) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&tube(ro, ri, h, sg, if self.d == Detail::Low { 0.0 } else { bevel }), xf)
    }
    pub fn sphere(&mut self, xf: Xf, r: f32, segs: usize) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&uv_sphere(r, sg, (sg / 2).max(3)), xf)
    }
    pub fn capsule(&mut self, xf: Xf, r: f32, h: f32, segs: usize) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&capsule(r, h, sg, (sg / 4).max(2)), xf)
    }
    pub fn torus(&mut self, xf: Xf, big: f32, small: f32, major: usize, minor: usize) -> &mut Self {
        let (a, b) = (self.d.seg(major), self.d.seg(minor));
        self.add(&torus(big, small, a, b), xf)
    }
    pub fn lathe(&mut self, xf: Xf, profile: &[(f32, f32)], segs: usize, closed: bool) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&lathe(profile, sg, closed, 50.0), xf)
    }
    pub fn extrude(&mut self, xf: Xf, poly: &[Vec2], depth: f32) -> &mut Self {
        self.add(&extrude(poly, depth), xf)
    }
    pub fn strut(&mut self, a: Vec3, b: Vec3, w: f32) -> &mut Self {
        self.add(&strut_box(a, b, w), Xf::ID)
    }
    pub fn rod(&mut self, a: Vec3, b: Vec3, r: f32, segs: usize) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&strut_cyl(a, b, r, sg), Xf::ID)
    }
    pub fn pipe(&mut self, path: &[Vec3], r: f32, segs: usize, bend: f32) -> &mut Self {
        let sg = self.d.seg(segs);
        self.add(&pipe(path, r, sg, bend), Xf::ID)
    }
    pub fn mirror_x(&mut self) -> &mut Self {
        let m = self.mesh.mirrored(0);
        self.mesh.merge(&m);
        self
    }
    pub fn finish(self) -> Mesh {
        self.mesh
    }
    /// Finish with crease shading unchanged, grime tint and ground-bias AO.
    pub fn finish_tinted(mut self, rgb: [f32; 3]) -> Mesh {
        self.mesh.tint(rgb);
        self.mesh
    }
}

/// One mesh of a kit piece with its (single) material key.
#[derive(Clone)]
pub struct PieceMesh<M> {
    pub name: String,
    pub mesh: Mesh,
    pub material: M,
    /// 0 = not emissive.
    pub emissive: f32,
}

/// A static kit piece in its local frame (origin at ground centre unless documented).
#[derive(Clone)]
pub struct Piece<M> {
    pub name: String,
    pub meshes: Vec<PieceMesh<M>>,
    /// Local-space collision boxes.
    pub colliders: Vec<Obb>,
    pub surface: SurfaceKind,
}

impl<M> Piece<M> {
    pub fn new(name: &str, surface: SurfaceKind) -> Self {
        Piece { name: name.to_string(), meshes: vec![], colliders: vec![], surface }
    }
    pub fn mesh(mut self, name: &str, mesh: Mesh, material: M) -> Self {
        self.meshes.push(PieceMesh { name: name.to_string(), mesh, material, emissive: 0.0 });
        self
    }
    pub fn glow(mut self, name: &str, mesh: Mesh, material: M, emissive: f32) -> Self {
        self.meshes.push(PieceMesh { name: name.to_string(), mesh, material, emissive });
        self
    }
    pub fn col(mut self, center: Vec3, half: Vec3) -> Self {
        self.colliders.push(Obb::axis_aligned(center, half));
        self
    }
    pub fn col_obb(mut self, center: Vec3, half: Vec3, rot: glam::Quat) -> Self {
        self.colliders.push(Obb::new(center, half, rot));
        self
    }
    /// Approximate a long cylinder (axis = `axis` unit vector through `center`, radius r, half length hl) with 4 rotated boxes.
    pub fn col_cylinder(mut self, center: Vec3, axis: Vec3, r: f32, hl: f32) -> Self {
        let a = axis.normalize();
        let q0 = glam::Quat::from_rotation_arc(Vec3::X, a);
        let (big, small) = (r * (std::f32::consts::PI / 8.0).cos(), r * (std::f32::consts::PI / 8.0).sin());
        for k in 0..4 {
            let q = q0 * glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_4 * k as f32);
            self.colliders.push(Obb::new(center, Vec3::new(hl, big, small), q));
        }
        self
    }
    /// Approximate a flat disc/pad (normal +Y) with 4 rotated boxes between y0 and y1.
    pub fn col_disc(mut self, center: Vec3, r: f32, y0: f32, y1: f32) -> Self {
        let (big, small) = (r * (std::f32::consts::PI / 8.0).cos(), r * (std::f32::consts::PI / 8.0).sin());
        for k in 0..4 {
            let q = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_4 * k as f32);
            self.colliders.push(Obb::new(center + Vec3::new(0.0, (y0 + y1) * 0.5, 0.0), Vec3::new(big, (y1 - y0) * 0.5, small), q));
        }
        self
    }
    pub fn col_min_max(self, min: Vec3, max: Vec3) -> Self {
        self.col((min + max) * 0.5, (max - min) * 0.5)
    }
    pub fn tris(&self) -> usize {
        self.meshes.iter().map(|m| m.mesh.tri_count()).sum()
    }
}

/// A named part of an assembly.
#[derive(Clone)]
pub struct AsmPart<M> {
    pub name: String,
    pub mesh: Mesh,
    pub material: M,
    pub local: Transform,
    pub emissive: f32,
}

/// Multi-part object (enemy, viewmodel, projectile).
#[derive(Clone)]
pub struct Assembly<M> {
    pub name: String,
    pub parts: Vec<AsmPart<M>>,
    pub sockets: Vec<(String, Transform)>,
    pub scalars: Vec<(String, f32)>,
}

impl<M> Default for Assembly<M> {
    fn default() -> Self {
        Assembly { name: String::new(), parts: Vec::new(), sockets: Vec::new(), scalars: Vec::new() }
    }
}

impl<M> Assembly<M> {
    pub fn new(name: &str) -> Self {
        Assembly { name: name.to_string(), ..Default::default() }
    }
    pub fn part(&mut self, name: &str, mesh: Mesh, material: M, local: Xf, emissive: f32) -> &mut Self {
        self.parts.push(AsmPart { name: name.to_string(), mesh, material, local: local.to_transform(), emissive });
        self
    }
    pub fn socket(&mut self, name: &str, xf: Xf) -> &mut Self {
        self.sockets.push((name.to_string(), xf.to_transform()));
        self
    }
    pub fn scalar(&mut self, name: &str, v: f32) -> &mut Self {
        self.scalars.push((name.to_string(), v));
        self
    }
    pub fn tris(&self) -> usize {
        self.parts.iter().map(|p| p.mesh.tri_count()).sum()
    }
}
