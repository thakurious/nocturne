//! Acoustic geometry: materials, portals, a compact AABB BVH and a concrete `AcousticScene`.
//!
//! Everything here is pure, allocation-light geometry intended for the control/simulation thread.
//! No audio-thread code ever calls into this module directly; propagation results are pushed to the
//! mixer over the lock-free command ring (see `acoustics.rs`).

use nocturne_core::{Quat, Vec3};

/// Frequency-dependent wall properties. `transmission` and `absorption` hold low (~250 Hz),
/// mid (~1 kHz) and high (~4 kHz) factors in `[0, 1]`; `scattering` is the diffuse scatter fraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AcousticMaterial {
    pub transmission: [f32; 3],
    pub absorption: [f32; 3],
    pub scattering: f32,
}

impl AcousticMaterial {
    pub const AIR: Self = Self { transmission: [1.0, 1.0, 1.0], absorption: [0.0, 0.02, 0.04], scattering: 0.0 };
    pub const STONE: Self = Self { transmission: [0.18, 0.06, 0.01], absorption: [0.04, 0.07, 0.13], scattering: 0.25 };
    pub const CONCRETE: Self = Self { transmission: [0.14, 0.05, 0.012], absorption: [0.06, 0.10, 0.17], scattering: 0.28 };
    pub const BRICK: Self = Self { transmission: [0.12, 0.06, 0.025], absorption: [0.08, 0.14, 0.22], scattering: 0.35 };
    pub const TIMBER: Self = Self { transmission: [0.36, 0.20, 0.09], absorption: [0.12, 0.20, 0.32], scattering: 0.35 };
    pub const GLASS: Self = Self { transmission: [0.78, 0.60, 0.44], absorption: [0.03, 0.05, 0.07], scattering: 0.08 };
    pub const FOLIAGE: Self = Self { transmission: [0.50, 0.26, 0.08], absorption: [0.30, 0.45, 0.65], scattering: 0.80 };
    pub const FABRIC: Self = Self { transmission: [0.34, 0.17, 0.05], absorption: [0.40, 0.55, 0.75], scattering: 0.70 };
    pub const METAL: Self = Self { transmission: [0.40, 0.55, 0.50], absorption: [0.03, 0.02, 0.03], scattering: 0.22 };
    pub const SOIL: Self = Self { transmission: [0.10, 0.04, 0.015], absorption: [0.50, 0.60, 0.75], scattering: 0.85 };
    pub const WATER: Self = Self { transmission: [0.72, 0.55, 0.35], absorption: [0.05, 0.04, 0.06], scattering: 0.18 };

    pub const fn new(transmission: [f32; 3], absorption: [f32; 3], scattering: f32) -> Self {
        Self { transmission, absorption, scattering }
    }

    pub fn air() -> Self {
        Self::AIR
    }
    pub fn stone() -> Self {
        Self::STONE
    }
    pub fn concrete() -> Self {
        Self::CONCRETE
    }
    pub fn brick() -> Self {
        Self::BRICK
    }
    pub fn timber() -> Self {
        Self::TIMBER
    }
    pub fn glass() -> Self {
        Self::GLASS
    }
    pub fn foliage() -> Self {
        Self::FOLIAGE
    }
    pub fn fabric() -> Self {
        Self::FABRIC
    }
    pub fn metal() -> Self {
        Self::METAL
    }
    pub fn soil() -> Self {
        Self::SOIL
    }
    pub fn water() -> Self {
        Self::WATER
    }

    /// Linear blend of two materials (used for portal doors opening/closing).
    pub fn lerp(a: &Self, b: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let m = |x: f32, y: f32| x + (y - x) * t;
        Self {
            transmission: [m(a.transmission[0], b.transmission[0]), m(a.transmission[1], b.transmission[1]), m(a.transmission[2], b.transmission[2])],
            absorption: [m(a.absorption[0], b.absorption[0]), m(a.absorption[1], b.absorption[1]), m(a.absorption[2], b.absorption[2])],
            scattering: m(a.scattering, b.scattering),
        }
    }

    /// Effective energy transmission through a portal door at `openness` (0 = closed timber door,
    /// 1 = air).
    pub fn portal(openness: f32) -> Self {
        Self::lerp(&Self::TIMBER, &Self::AIR, openness)
    }
}

/// A dynamic opening in an acoustic wall (door, window, breach). `openness` is updated every frame.
#[derive(Clone, Copy, Debug)]
pub struct AcousticPortal {
    pub id: u32,
    pub center: Vec3,
    pub normal: Vec3,
    pub half_extents: [f32; 2],
    pub openness: f32,
}

impl AcousticPortal {
    pub fn new(id: u32, center: Vec3, normal: Vec3, half_extents: [f32; 2], openness: f32) -> Self {
        Self { id, center, normal: normalize_or(normal, Vec3::Z), half_extents, openness: openness.clamp(0.0, 1.0) }
    }
}

/// One ray hit along an acoustic ray. `is_portal` is `Some(portal.id)` for a portal plane.
#[derive(Clone, Copy, Debug)]
pub struct AcousticHit {
    pub t: f32,
    pub normal: Vec3,
    pub material: AcousticMaterial,
    pub is_portal: Option<u32>,
}

/// Anything that can answer acoustic ray queries. Implement this to plug `nocturne_physics` or
/// procedural buildings straight into the propagation solver.
pub trait AcousticGeometry {
    /// Append every intersection with `t` in `[0, max_dist]` to `out` (order unspecified).
    fn raycast_all(&self, origin: Vec3, dir: Vec3, max_dist: f32, out: &mut Vec<AcousticHit>);
    /// Optional list of dynamic portals (default: none, so diffraction paths are skipped).
    fn portals(&self) -> &[AcousticPortal] {
        &[]
    }
}

/// Oriented acoustic box primitive.
#[derive(Clone, Copy, Debug)]
pub struct AcousticBox {
    pub center: Vec3,
    pub half_extents: Vec3,
    pub rotation: Quat,
    pub material: AcousticMaterial,
}

/// Triangle primitive.
#[derive(Clone, Copy, Debug)]
pub struct AcousticTriangle {
    pub vertices: [Vec3; 3],
    pub material: AcousticMaterial,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    min: Vec3,
    max: Vec3,
    left: u32,
    right: u32,
    start: u32,
    count: u32,
    leaf: bool,
}

/// Concrete acoustic scene with boxes, triangle meshes, portals and a flat median-split BVH.
#[derive(Clone, Debug, Default)]
pub struct AcousticScene {
    boxes: Vec<AcousticBox>,
    triangles: Vec<AcousticTriangle>,
    portals: Vec<AcousticPortal>,
    nodes: Vec<Node>,
    order: Vec<u32>,
    dirty: bool,
}

impl AcousticScene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_box(&mut self, center: Vec3, half_extents: Vec3, material: AcousticMaterial) -> usize {
        self.add_oriented_box(center, half_extents, Quat::IDENTITY, material)
    }

    pub fn add_oriented_box(&mut self, center: Vec3, half_extents: Vec3, rotation: Quat, material: AcousticMaterial) -> usize {
        let id = self.boxes.len();
        self.boxes.push(AcousticBox { center, half_extents: half_extents.abs(), rotation, material });
        self.dirty = true;
        id
    }

    pub fn add_triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, material: AcousticMaterial) -> usize {
        let id = self.triangles.len();
        self.triangles.push(AcousticTriangle { vertices: [a, b, c], material });
        self.dirty = true;
        id
    }

    pub fn add_triangle_mesh(&mut self, vertices: &[Vec3], indices: &[[u32; 3]], material: AcousticMaterial) {
        for tri in indices {
            if let (Some(&a), Some(&b), Some(&c)) =
                (vertices.get(tri[0] as usize), vertices.get(tri[1] as usize), vertices.get(tri[2] as usize))
            {
                self.add_triangle(a, b, c, material);
            }
        }
    }

    pub fn add_portal(&mut self, portal: AcousticPortal) -> usize {
        let id = self.portals.len();
        let mut p = portal;
        p.normal = normalize_or(p.normal, Vec3::Z);
        p.openness = p.openness.clamp(0.0, 1.0);
        self.portals.push(p);
        id
    }

    pub fn set_portal_openness(&mut self, id: u32, openness: f32) {
        for p in self.portals.iter_mut() {
            if p.id == id {
                p.openness = openness.clamp(0.0, 1.0);
                return;
            }
        }
    }

    pub fn boxes(&self) -> &[AcousticBox] {
        &self.boxes
    }

    pub fn triangles(&self) -> &[AcousticTriangle] {
        &self.triangles
    }

    pub fn portal_count(&self) -> usize {
        self.portals.len()
    }

    /// Rebuild the flat BVH over every box and triangle. Portals are tested directly per ray.
    pub fn rebuild_bvh(&mut self) {
        self.nodes.clear();
        self.order.clear();
        let n = self.boxes.len() + self.triangles.len();
        if n == 0 {
            self.dirty = false;
            return;
        }
        self.order.extend(0..n as u32);
        self.nodes.reserve(n * 2);
        let order = std::mem::take(&mut self.order);
        let mut order = order;
        let boxes = &self.boxes;
        let triangles = &self.triangles;
        let mut nodes = std::mem::take(&mut self.nodes);
        build_node(&mut nodes, &mut order, 0, n, boxes, triangles);
        self.nodes = nodes;
        self.order = order;
        self.dirty = false;
    }

    fn raycast_primitive(&self, id: u32, origin: Vec3, dir: Vec3, max_dist: f32, out: &mut Vec<AcousticHit>) {
        if (id as usize) < self.boxes.len() {
            let b = self.boxes[id as usize];
            if let Some((t, normal)) = ray_box(&b, origin, dir, max_dist) {
                out.push(AcousticHit { t, normal, material: b.material, is_portal: None });
            }
        } else {
            let tri = self.triangles[id as usize - self.boxes.len()];
            if let Some((t, normal)) = ray_triangle(tri.vertices, origin, dir, max_dist) {
                out.push(AcousticHit { t, normal, material: tri.material, is_portal: None });
            }
        }
    }

    fn raycast_portals(&self, origin: Vec3, dir: Vec3, max_dist: f32, out: &mut Vec<AcousticHit>) {
        for p in &self.portals {
            if let Some(t) = ray_portal(p, origin, dir, max_dist) {
                out.push(AcousticHit {
                    t,
                    normal: p.normal,
                    material: AcousticMaterial::portal(p.openness),
                    is_portal: Some(p.id),
                });
            }
        }
    }

    fn raycast_bruteforce(&self, origin: Vec3, dir: Vec3, max_dist: f32, out: &mut Vec<AcousticHit>) {
        for i in 0..self.boxes.len() {
            self.raycast_primitive(i as u32, origin, dir, max_dist, out);
        }
        for i in 0..self.triangles.len() {
            self.raycast_primitive((self.boxes.len() + i) as u32, origin, dir, max_dist, out);
        }
        self.raycast_portals(origin, dir, max_dist, out);
    }
}

impl AcousticGeometry for AcousticScene {
    fn raycast_all(&self, origin: Vec3, dir: Vec3, max_dist: f32, out: &mut Vec<AcousticHit>) {
        if max_dist <= 0.0 || dir.length_squared() < 1e-12 {
            return;
        }
        if self.dirty || self.nodes.is_empty() {
            self.raycast_bruteforce(origin, dir, max_dist, out);
            return;
        }
        let mut stack = [0u32; 128];
        let mut sp = 0usize;
        stack[sp] = 0;
        sp += 1;
        while sp > 0 {
            sp -= 1;
            let ni = stack[sp] as usize;
            let node = self.nodes[ni];
            if !slab_hit(origin, dir, node.min, node.max, max_dist) {
                continue;
            }
            if node.leaf {
                for k in 0..node.count {
                    let id = self.order[(node.start + k) as usize];
                    self.raycast_primitive(id, origin, dir, max_dist, out);
                }
            } else {
                // Push children near-to-far? Order is unspecified, so just push both (guard stack).
                if sp + 2 <= stack.len() {
                    stack[sp] = node.left;
                    stack[sp + 1] = node.right;
                    sp += 2;
                }
            }
        }
        self.raycast_portals(origin, dir, max_dist, out);
    }

    fn portals(&self) -> &[AcousticPortal] {
        &self.portals
    }
}

fn build_node(
    nodes: &mut Vec<Node>,
    order: &mut [u32],
    start: usize,
    end: usize,
    boxes: &[AcousticBox],
    triangles: &[AcousticTriangle],
) -> u32 {
    let count = end - start;
    let mut mn = Vec3::splat(f32::INFINITY);
    let mut mx = Vec3::splat(f32::NEG_INFINITY);
    let mut cmn = Vec3::splat(f32::INFINITY);
    let mut cmx = Vec3::splat(f32::NEG_INFINITY);
    for &id in &order[start..end] {
        let (pmn, pmx, c) = prim_bounds_static(id, boxes, triangles);
        mn = mn.min(pmn);
        mx = mx.max(pmx);
        cmn = cmn.min(c);
        cmx = cmx.max(c);
    }
    let node_idx = nodes.len() as u32;
    if count <= 4 {
        nodes.push(Node { min: mn, max: mx, left: 0, right: 0, start: start as u32, count: count as u32, leaf: true });
        return node_idx;
    }
    let ext = mx - mn;
    let axis = if ext.x >= ext.y && ext.x >= ext.z {
        0
    } else if ext.y >= ext.z {
        1
    } else {
        2
    };
    let centroid_ext = cmx - cmn;
    let split_axis = if centroid_ext[axis] > 1e-5 {
        axis
    } else if centroid_ext.x >= centroid_ext.y && centroid_ext.x >= centroid_ext.z {
        0
    } else if centroid_ext.y >= centroid_ext.z {
        1
    } else {
        2
    };
    let mid = (start + end) / 2;
    let slice = &mut order[start..end];
    let split_val = 0.5 * (cmn[split_axis] + cmx[split_axis]);
    slice.sort_unstable_by(|&a, &b| {
        let ca = prim_centroid_static(a, boxes, triangles)[split_axis];
        let cb = prim_centroid_static(b, boxes, triangles)[split_axis];
        ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut split = mid;
    for (i, &id) in slice.iter().enumerate() {
        if prim_centroid_static(id, boxes, triangles)[split_axis] > split_val {
            split = start + i.max(1);
            break;
        }
    }
    let split = split.clamp(start + 1, end - 1);
    nodes.push(Node { min: mn, max: mx, left: 0, right: 0, start: 0, count: 0, leaf: false });
    let left = build_node(nodes, order, start, split, boxes, triangles);
    let right = build_node(nodes, order, split, end, boxes, triangles);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

fn prim_bounds_static(id: u32, boxes: &[AcousticBox], triangles: &[AcousticTriangle]) -> (Vec3, Vec3, Vec3) {
    if (id as usize) < boxes.len() {
        let b = boxes[id as usize];
        let (mn, mx) = box_aabb(&b);
        (mn, mx, b.center)
    } else {
        let tri = triangles[id as usize - boxes.len()];
        let mn = tri.vertices[0].min(tri.vertices[1]).min(tri.vertices[2]) - Vec3::splat(1e-4);
        let mx = tri.vertices[0].max(tri.vertices[1]).max(tri.vertices[2]) + Vec3::splat(1e-4);
        let c = (tri.vertices[0] + tri.vertices[1] + tri.vertices[2]) / 3.0;
        (mn, mx, c)
    }
}

fn prim_centroid_static(id: u32, boxes: &[AcousticBox], triangles: &[AcousticTriangle]) -> Vec3 {
    if (id as usize) < boxes.len() {
        boxes[id as usize].center
    } else {
        let tri = triangles[id as usize - boxes.len()];
        (tri.vertices[0] + tri.vertices[1] + tri.vertices[2]) / 3.0
    }
}

fn box_aabb(b: &AcousticBox) -> (Vec3, Vec3) {
    let ex = b.rotation * (Vec3::X * b.half_extents.x);
    let ey = b.rotation * (Vec3::Y * b.half_extents.y);
    let ez = b.rotation * (Vec3::Z * b.half_extents.z);
    let ext = Vec3::new(ex.x.abs() + ey.x.abs() + ez.x.abs(), ex.y.abs() + ey.y.abs() + ez.y.abs(), ex.z.abs() + ey.z.abs() + ez.z.abs());
    (b.center - ext, b.center + ext)
}

fn normalize_or(v: Vec3, fallback: Vec3) -> Vec3 {
    if v.length_squared() > 1e-10 {
        v.normalize()
    } else {
        fallback
    }
}

pub(crate) fn slab_hit(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3, max_dist: f32) -> bool {
    let mut tmin = 0.0f32;
    let mut tmax = max_dist;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        if d.abs() < 1e-8 {
            if o < min[axis] || o > max[axis] {
                return false;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (min[axis] - o) * inv;
            let mut t2 = (max[axis] - o) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return false;
            }
        }
    }
    true
}

fn ray_box(b: &AcousticBox, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<(f32, Vec3)> {
    let inv = b.rotation.conjugate();
    let lo = inv * (origin - b.center);
    let ld = inv * dir;
    let mut tmin = 0.0f32;
    let mut tmax = max_dist;
    let mut normal_axis = 0usize;
    let mut normal_sign = 0.0f32;
    for axis in 0..3 {
        let o = lo[axis];
        let d = ld[axis];
        let h = b.half_extents[axis];
        if d.abs() < 1e-8 {
            if o < -h || o > h {
                return None;
            }
        } else {
            let invd = 1.0 / d;
            let mut t1 = (-h - o) * invd;
            let mut t2 = (h - o) * invd;
            let mut s1 = -1.0f32;
            let mut s2 = 1.0f32;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
                std::mem::swap(&mut s1, &mut s2);
            }
            if t1 > tmin {
                tmin = t1;
                normal_axis = axis;
                normal_sign = s1;
            }
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    if tmin < 0.0 || tmin > max_dist {
        return None;
    }
    let mut ln = Vec3::ZERO;
    ln[normal_axis] = normal_sign;
    let n = (b.rotation * ln).normalize_or_zero();
    Some((tmin, if n == Vec3::ZERO { -dir } else { n }))
}

fn ray_triangle(v: [Vec3; 3], origin: Vec3, dir: Vec3, max_dist: f32) -> Option<(f32, Vec3)> {
    let e1 = v[1] - v[0];
    let e2 = v[2] - v[0];
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-8 {
        return None;
    }
    let inv = 1.0 / det;
    let s = origin - v[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let w = dir.dot(q) * inv;
    if w < 0.0 || u + w > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    if t <= 0.0 || t > max_dist {
        return None;
    }
    let n = e1.cross(e2).normalize_or_zero();
    let n = if n.dot(dir) > 0.0 { -n } else { n };
    Some((t, n))
}

/// Orthonormal basis of a portal plane: `u` horizontal tangent, `v` vertical tangent.
pub(crate) fn portal_basis(normal: Vec3) -> (Vec3, Vec3) {
    let n = normalize_or(normal, Vec3::Z);
    let up = if n.y.abs() < 0.95 { Vec3::Y } else { Vec3::Z };
    let u = normalize_or(n.cross(up), Vec3::X);
    let v = normalize_or(u.cross(n), Vec3::Y);
    (u, v)
}

fn ray_portal(p: &AcousticPortal, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<f32> {
    let n = normalize_or(p.normal, Vec3::Z);
    let denom = dir.dot(n);
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (p.center - origin).dot(n) / denom;
    if t <= 1e-4 || t > max_dist {
        return None;
    }
    let hit = origin + dir * t;
    let (u, v) = portal_basis(n);
    let d = hit - p.center;
    if d.dot(u).abs() <= p.half_extents[0] && d.dot(v).abs() <= p.half_extents[1] {
        Some(t)
    } else {
        None
    }
}
