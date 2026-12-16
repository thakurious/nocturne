//! Data-driven procedural interior props, room kits and the shared cross-system metadata types
//! (`MaterialRole`, `LightAnchor`, `ColliderBox`, `PortalSpec`, `BannerAnchor`) used by buildings
//! and settlements.
//!
//! Every prop is built from `meshkit` primitives into hard-edged metric-UV meshes grouped by
//! `MaterialRole`. Placement is collision-checked against previously placed furniture and keeps
//! the doorway clearance corridor, staircase footprint and hearth zone completely unobstructed.

use crate::meshkit::core::MeshExt;
use crate::meshkit::prims;
use glam::{Mat4, Vec3};
use nocturne_core::{MeshData, Rng};
use std::collections::BTreeMap;

/// Material buckets every generated architectural/prop mesh is grouped into. Games map each role
/// to their own PBR materials (e.g. `texgen::materials` sets in the showcase).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MaterialRole {
    Stone,
    Plaster,
    Timber,
    Roof,
    Cobble,
    Iron,
    Fabric,
    Ember,
    LanternGlass,
}

impl MaterialRole {
    pub const ALL: [MaterialRole; 9] = [
        MaterialRole::Stone,
        MaterialRole::Plaster,
        MaterialRole::Timber,
        MaterialRole::Roof,
        MaterialRole::Cobble,
        MaterialRole::Iron,
        MaterialRole::Fabric,
        MaterialRole::Ember,
        MaterialRole::LanternGlass,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MaterialRole::Stone => "stone",
            MaterialRole::Plaster => "plaster",
            MaterialRole::Timber => "timber",
            MaterialRole::Roof => "roof",
            MaterialRole::Cobble => "cobble",
            MaterialRole::Iron => "iron",
            MaterialRole::Fabric => "fabric",
            MaterialRole::Ember => "ember",
            MaterialRole::LanternGlass => "lantern_glass",
        }
    }
}

/// Warm/point light placement metadata (zero renderer/audio coupling).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightAnchor {
    pub position: Vec3,
    /// Scene-linear RGB colour.
    pub color: [f32; 3],
    pub intensity: f32,
    /// Influence radius, metres.
    pub radius: f32,
}

/// Oriented box collider descriptor (yaw around +Y, radians).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderBox {
    pub center: Vec3,
    pub half_extents: Vec3,
    pub yaw: f32,
}

impl ColliderBox {
    pub fn new(center: Vec3, half_extents: Vec3, yaw: f32) -> Self {
        Self {
            center,
            half_extents,
            yaw,
        }
    }

    /// World/room-space AABB enclosing this oriented box.
    pub fn aabb(&self) -> (Vec3, Vec3) {
        let (s, c) = self.yaw.sin_cos();
        let ex = self.half_extents.x;
        let ez = self.half_extents.z;
        let w = (c * ex).abs() + (s * ez).abs();
        let d = (s * ex).abs() + (c * ez).abs();
        let min = Vec3::new(
            self.center.x - w,
            self.center.y - self.half_extents.y,
            self.center.z - d,
        );
        let max = Vec3::new(
            self.center.x + w,
            self.center.y + self.half_extents.y,
            self.center.z + d,
        );
        (min, max)
    }

    /// True when two oriented boxes overlap (AABB approximation in XZ with yaw handled by bounds).
    pub fn intersects(&self, other: &ColliderBox) -> bool {
        let (a0, a1) = self.aabb();
        let (b0, b1) = other.aabb();
        a0.x < b1.x - 1e-4
            && a1.x > b0.x + 1e-4
            && a0.y < b1.y - 1e-4
            && a1.y > b0.y + 1e-4
            && a0.z < b1.z - 1e-4
            && a1.z > b0.z + 1e-4
    }
}

/// Doorway or window opening for spatial-audio diffraction (W6-6) and generic portal queries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortalSpec {
    pub center: Vec3,
    /// Outward-facing unit normal of the wall plane.
    pub normal: Vec3,
    pub width: f32,
    pub height: f32,
    pub is_door: bool,
}

/// Cloth banner pole anchor for settlement dressing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BannerAnchor {
    /// Position at the top of the pole (where the banner hangs).
    pub position: Vec3,
    /// Horizontal outward normal of the banner face.
    pub normal: Vec3,
    pub height: f32,
    pub width: f32,
}

/// Hard-edged quad with explicit face normal and metric planar UVs.
pub(crate) fn add_flat_quad(
    mesh: &mut MeshData,
    p0: Vec3,
    p1: Vec3,
    p2: Vec3,
    p3: Vec3,
    normal: Vec3,
) {
    let n = normal.normalize_or_zero();
    let a = n.abs();
    let uv = |p: Vec3| -> [f32; 2] {
        if a.x >= a.y && a.x >= a.z {
            [p.z, p.y]
        } else if a.y >= a.z {
            [p.x, p.z]
        } else {
            [p.x, p.y]
        }
    };
    let base = mesh.positions.len() as u32;
    for p in [p0, p1, p2, p3] {
        mesh.positions.push(p.to_array());
        mesh.normals.push(n.to_array());
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push(uv(p));
        mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

pub(crate) fn add_flat_tri(mesh: &mut MeshData, p0: Vec3, p1: Vec3, p2: Vec3, normal: Vec3) {
    let n = normal.normalize_or_zero();
    let a = n.abs();
    let uv = |p: Vec3| -> [f32; 2] {
        if a.x >= a.y && a.x >= a.z {
            [p.z, p.y]
        } else if a.y >= a.z {
            [p.x, p.z]
        } else {
            [p.x, p.y]
        }
    };
    let base = mesh.positions.len() as u32;
    for p in [p0, p1, p2] {
        mesh.positions.push(p.to_array());
        mesh.normals.push(n.to_array());
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push(uv(p));
        mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
}

pub(crate) fn add_flat_box(mesh: &mut MeshData, min: Vec3, max: Vec3) {
    if max.x - min.x <= 1e-5 || max.y - min.y <= 1e-5 || max.z - min.z <= 1e-5 {
        return;
    }
    let (x0, y0, z0) = (min.x, min.y, min.z);
    let (x1, y1, z1) = (max.x, max.y, max.z);
    add_flat_quad(
        mesh,
        Vec3::new(x1, y0, z0),
        Vec3::new(x1, y1, z0),
        Vec3::new(x1, y1, z1),
        Vec3::new(x1, y0, z1),
        Vec3::X,
    );
    add_flat_quad(
        mesh,
        Vec3::new(x0, y0, z0),
        Vec3::new(x0, y0, z1),
        Vec3::new(x0, y1, z1),
        Vec3::new(x0, y1, z0),
        Vec3::NEG_X,
    );
    add_flat_quad(
        mesh,
        Vec3::new(x0, y1, z0),
        Vec3::new(x0, y1, z1),
        Vec3::new(x1, y1, z1),
        Vec3::new(x1, y1, z0),
        Vec3::Y,
    );
    add_flat_quad(
        mesh,
        Vec3::new(x0, y0, z0),
        Vec3::new(x1, y0, z0),
        Vec3::new(x1, y0, z1),
        Vec3::new(x0, y0, z1),
        Vec3::NEG_Y,
    );
    add_flat_quad(
        mesh,
        Vec3::new(x0, y0, z1),
        Vec3::new(x1, y0, z1),
        Vec3::new(x1, y1, z1),
        Vec3::new(x0, y1, z1),
        Vec3::Z,
    );
    add_flat_quad(
        mesh,
        Vec3::new(x0, y0, z0),
        Vec3::new(x0, y1, z0),
        Vec3::new(x1, y1, z0),
        Vec3::new(x1, y0, z0),
        Vec3::NEG_Z,
    );
}

pub(crate) fn add_box(mesh: &mut MeshData, min: Vec3, max: Vec3) {
    let half = (max - min) * 0.5;
    if half.x <= 1e-5 || half.y <= 1e-5 || half.z <= 1e-5 {
        return;
    }
    let center = (min + max) * 0.5;
    mesh.merge_xf(&prims::box_(half), &Mat4::from_translation(center));
}

pub(crate) fn add_box_rot(mesh: &mut MeshData, center: Vec3, half: Vec3, rot: Mat4) {
    mesh.merge_xf(&prims::box_(half), &(Mat4::from_translation(center) * rot));
}

pub(crate) fn add_cylinder_rot(
    mesh: &mut MeshData,
    center: Vec3,
    radius: f32,
    height: f32,
    segs: usize,
    rot: Mat4,
) {
    mesh.merge_xf(
        &prims::cylinder(radius, height, segs, 0.0),
        &(Mat4::from_translation(center) * rot),
    );
}

pub(crate) fn finalize_mesh(mut mesh: MeshData) -> MeshData {
    mesh.fill_missing();
    mesh.recompute_tangents();
    mesh
}

/// Convenience builder collecting meshes per `MaterialRole` (BTreeMap keeps deterministic order).
pub(crate) struct RoleMeshes {
    pub map: BTreeMap<MaterialRole, MeshData>,
}

impl RoleMeshes {
    pub fn new() -> Self {
        Self {
            map: BTreeMap::new(),
        }
    }

    pub fn role(&mut self, role: MaterialRole) -> &mut MeshData {
        self.map.entry(role).or_default()
    }

    pub fn add_box(&mut self, role: MaterialRole, min: Vec3, max: Vec3) {
        add_box(self.role(role), min, max);
    }

    pub fn add_flat_box(&mut self, role: MaterialRole, min: Vec3, max: Vec3) {
        add_flat_box(self.role(role), min, max);
    }

    pub fn merge(&mut self, role: MaterialRole, mesh: &MeshData, xf: &Mat4) {
        self.role(role).merge_xf(mesh, xf);
    }

    pub fn finish(self) -> BTreeMap<MaterialRole, MeshData> {
        self.map
            .into_iter()
            .filter(|(_, m)| !m.indices.is_empty())
            .map(|(r, m)| (r, finalize_mesh(m)))
            .collect()
    }
}

/// Which furnished room kit to generate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    LivingRoom,
    TavernHall,
    Guardhouse,
    Bedroom,
    Storage,
}

/// Inputs for `populate_room`. All coordinates are in the building/room local frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomFurnitureSpec {
    pub room_min: Vec3,
    pub room_max: Vec3,
    /// Doorway threshold point on the inner wall face.
    pub doorway_pos: Vec3,
    /// Unit horizontal direction pointing from the doorway into the room.
    pub doorway_dir: Vec3,
    /// Fireplace/flame anchor (optional).
    pub hearth_pos: Option<Vec3>,
    /// Axis-aligned staircase footprint `(min, max)` to keep clear (optional).
    pub stair_footprint: Option<(Vec3, Vec3)>,
    pub room_kind: RoomKind,
    pub seed: u64,
}

/// Generated interior kit: merged meshes per material role, light anchors and box colliders.
#[derive(Clone, Debug)]
pub struct InteriorLayout {
    pub meshes: BTreeMap<MaterialRole, MeshData>,
    pub light_anchors: Vec<LightAnchor>,
    pub collider_boxes: Vec<ColliderBox>,
}

/// Axis-aligned corridor box at a doorway (used as placement exclusion and by building metadata).
pub fn doorway_clearance_box(spec: &RoomFurnitureSpec) -> ColliderBox {
    let mut dir = Vec3::new(spec.doorway_dir.x, 0.0, spec.doorway_dir.z);
    if dir.length_squared() < 1e-6 {
        dir = Vec3::NEG_Z;
    }
    dir = dir.normalize();
    let perp = Vec3::new(-dir.z, 0.0, dir.x);
    let half_w = 0.88f32;
    let back = 0.30f32;
    let front = 2.05f32;
    let p = spec.doorway_pos;
    let y0 = spec.room_min.y;
    let y1 = (spec.room_min.y + 2.35).min(spec.room_max.y + 0.20);
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for &d in &[-back, front] {
        for &s in &[-half_w, half_w] {
            let q = p + dir * d + perp * s;
            min = min.min(Vec3::new(q.x, y0, q.z));
            max = max.max(Vec3::new(q.x, y1, q.z));
        }
    }
    let center = (min + max) * 0.5;
    let half = (max - min) * 0.5;
    ColliderBox::new(center, half, 0.0)
}

fn aabb_overlap(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3, pad: f32) -> bool {
    a0.x < b1.x + pad
        && a1.x > b0.x - pad
        && a0.y < b1.y + pad
        && a1.y > b0.y - pad
        && a0.z < b1.z + pad
        && a1.z > b0.z - pad
}

struct Occupancy {
    /// Occupied AABBs `(min, max)` including clearance zones.
    zones: Vec<(Vec3, Vec3)>,
}

impl Occupancy {
    fn new() -> Self {
        Self { zones: Vec::new() }
    }

    fn add(&mut self, min: Vec3, max: Vec3) {
        self.zones.push((min, max));
    }

    fn add_collider(&mut self, c: &ColliderBox) {
        let (a, b) = c.aabb();
        self.add(a, b);
    }

    fn free(&self, min: Vec3, max: Vec3) -> bool {
        self.zones
            .iter()
            .all(|&(b0, b1)| !aabb_overlap(min, max, b0, b1, 0.04))
    }
}

fn room_bounds(spec: &RoomFurnitureSpec) -> (Vec3, Vec3) {
    let lo = spec.room_min.min(spec.room_max);
    let hi = spec.room_min.max(spec.room_max);
    (lo, hi)
}

/// Try a deterministic random position for an item with footprint half extents `(hx, hz)` and
/// height `height`, keeping it inside the room and clear of all occupied zones.
fn try_place(
    rng: &mut Rng,
    spec: &RoomFurnitureSpec,
    occ: &Occupancy,
    hx: f32,
    hz: f32,
    height: f32,
    floor_y: f32,
    attempts: usize,
) -> Option<Vec3> {
    let (lo, hi) = room_bounds(spec);
    let inset = 0.06f32;
    let min_x = lo.x + inset + hx;
    let max_x = hi.x - inset - hx;
    let min_z = lo.z + inset + hz;
    let max_z = hi.z - inset - hz;
    if max_x < min_x || max_z < min_z {
        return None;
    }
    let top_limit = hi.y - 0.05;
    if floor_y + height > top_limit {
        return None;
    }
    for _ in 0..attempts {
        let x = rng.range(min_x, max_x);
        let z = rng.range(min_z, max_z);
        let min = Vec3::new(x - hx, floor_y, z - hz);
        let max = Vec3::new(x + hx, floor_y + height, z + hz);
        if occ.free(min, max) {
            return Some(Vec3::new(x, floor_y, z));
        }
    }
    None
}

// ------------------------------------------------------------------------------------------------
// Prop builders

fn emit_table_group(rm: &mut RoleMeshes, base: Vec3, len: f32, width: f32, seed: u64) -> Vec<ColliderBox> {
    let th = 0.76f32;
    let top_th = 0.085f32;
    let hx = len * 0.5;
    let hz = width * 0.5;
    // Plank top (3 boards with tiny seams to avoid coplanar overlap).
    let boards = 3usize;
    for i in 0..boards {
        let z0 = base.z - hz + width * i as f32 / boards as f32 + 0.004;
        let z1 = base.z - hz + width * (i + 1) as f32 / boards as f32 - 0.004;
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x - hx, base.y + th - top_th, z0),
            Vec3::new(base.x + hx, base.y + th, z1),
        );
    }
    // Aprons.
    for sz in [-1.0f32, 1.0] {
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x - hx + 0.12, base.y + th - 0.20, base.z + sz * (hz - 0.13) - 0.035),
            Vec3::new(base.x + hx - 0.12, base.y + th - top_th, base.z + sz * (hz - 0.13) + 0.035),
        );
    }
    // Trestle legs at both ends.
    for sx in [-1.0f32, 1.0] {
        let lx = base.x + sx * (hx - 0.36);
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(lx - 0.07, base.y, base.z - hz + 0.12),
            Vec3::new(lx + 0.07, base.y + th - 0.13, base.z - hz + 0.26),
        );
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(lx - 0.07, base.y, base.z + hz - 0.26),
            Vec3::new(lx + 0.07, base.y + th - 0.13, base.z + hz - 0.12),
        );
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(lx - 0.055, base.y + th - 0.28, base.z - hz + 0.14),
            Vec3::new(lx + 0.055, base.y + th - 0.16, base.z + hz - 0.14),
        );
    }
    // Stretcher beam.
    let bulge = 0.02 * ((seed & 0xff) as f32 / 255.0 - 0.5);
    rm.add_box(
        MaterialRole::Timber,
        Vec3::new(base.x - hx + 0.40, base.y + 0.22 + bulge, base.z - 0.05),
        Vec3::new(base.x + hx - 0.40, base.y + 0.32 + bulge, base.z + 0.05),
    );
    // A wooden trencher / mug cluster on top.
    rm.merge(
        MaterialRole::Timber,
        &prims::cylinder(0.085, 0.10, 10, 0.0),
        &Mat4::from_translation(Vec3::new(base.x + hx * 0.35, base.y + th + 0.05, base.z + 0.08)),
    );
    rm.merge(
        MaterialRole::Timber,
        &prims::cylinder(0.075, 0.075, 10, 0.0),
        &Mat4::from_translation(Vec3::new(base.x - hx * 0.28, base.y + th + 0.04, base.z - 0.12)),
    );

    let mut cols = vec![ColliderBox::new(
        Vec3::new(base.x, base.y + 0.40, base.z),
        Vec3::new(hx, 0.40, hz),
        0.0,
    )];
    // Benches on both long sides.
    let bench_off = hz + 0.32;
    let bench_half_x = (hx - 0.08).max(0.4);
    let bench_seat = 0.46f32;
    for sz in [-1.0f32, 1.0] {
        let bz = base.z + sz * bench_off;
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x - bench_half_x, base.y + bench_seat - 0.075, bz - 0.17),
            Vec3::new(base.x + bench_half_x, base.y + bench_seat, bz + 0.17),
        );
        for sx in [-1.0f32, 1.0] {
            let lx = base.x + sx * (bench_half_x - 0.16);
            rm.add_box(
                MaterialRole::Timber,
                Vec3::new(lx - 0.055, base.y, bz - 0.13),
                Vec3::new(lx + 0.055, base.y + bench_seat - 0.075, bz + 0.13),
            );
        }
        cols.push(ColliderBox::new(
            Vec3::new(base.x, base.y + bench_seat * 0.5, bz),
            Vec3::new(bench_half_x, bench_seat * 0.5, 0.17),
            0.0,
        ));
    }
    cols
}

fn emit_stool(rm: &mut RoleMeshes, base: Vec3, rng: &mut Rng) -> ColliderBox {
    let r = rng.range(0.16, 0.20);
    let h = 0.46f32;
    rm.merge(
        MaterialRole::Timber,
        &prims::cylinder(r, 0.065, 10, 0.012),
        &Mat4::from_translation(Vec3::new(base.x, base.y + h - 0.032, base.z)),
    );
    for i in 0..3 {
        let a = i as f32 * std::f32::consts::TAU / 3.0 + 0.3;
        let p = Vec3::new(base.x + a.cos() * r * 0.62, base.y, base.z + a.sin() * r * 0.62);
        rm.merge(
            MaterialRole::Timber,
            &prims::cylinder(0.026, h - 0.06, 6, 0.0),
            &Mat4::from_translation(p + Vec3::Y * (h - 0.06) * 0.5),
        );
    }
    ColliderBox::new(
        Vec3::new(base.x, base.y + h * 0.5, base.z),
        Vec3::new(r, h * 0.5, r),
        0.0,
    )
}

fn emit_barrel(rm: &mut RoleMeshes, base: Vec3, r: f32, h: f32, yaw: f32) -> ColliderBox {
    let profile = [
        (0.0, -h * 0.5),
        (r * 0.78, -h * 0.5),
        (r * 0.92, -h * 0.32),
        (r, -h * 0.06),
        (r, h * 0.06),
        (r * 0.92, h * 0.32),
        (r * 0.78, h * 0.5),
        (0.0, h * 0.5),
    ];
    let body = prims::lathe(&profile, 14, false, 50.0);
    let xf = Mat4::from_translation(base + Vec3::Y * (h * 0.5));
    rm.merge(MaterialRole::Timber, &body, &xf);
    for yfrac in [-0.30f32, 0.02] {
        let rr = r * (0.90 + 0.10 * (1.0 - (yfrac * 2.5).abs()).min(1.0));
        let band = prims::torus(rr + 0.012, 0.024, 14, 5);
        rm.merge(
            MaterialRole::Iron,
            &band,
            &Mat4::from_translation(base + Vec3::Y * (h * 0.5 + yfrac * h)),
        );
    }
    rm.merge(
        MaterialRole::Stone,
        &prims::cylinder(r * 0.72, 0.05, 12, 0.0),
        &Mat4::from_translation(base + Vec3::Y * (h - 0.03)),
    );
    ColliderBox::new(
        Vec3::new(base.x, base.y + h * 0.5, base.z),
        Vec3::new(r, h * 0.5, r),
        yaw,
    )
}

fn emit_crate(rm: &mut RoleMeshes, base: Vec3, hx: f32, hy: f32, hz: f32, seed: u64) -> ColliderBox {
    let center = base + Vec3::new(0.0, hy, 0.0);
    rm.add_box(
        MaterialRole::Timber,
        Vec3::new(base.x - hx, base.y, base.z - hz),
        Vec3::new(base.x + hx, base.y + hy * 2.0, base.z + hz),
    );
    // Raised plank frames on faces so edges read cleanly and never z-fight.
    let bar = 0.045f32;
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            rm.add_box(
                MaterialRole::Timber,
                Vec3::new(
                    base.x + sx * hx - bar * 0.5,
                    base.y,
                    base.z + sz * hz - bar * 0.5,
                ),
                Vec3::new(
                    base.x + sx * hx + bar * 0.5,
                    base.y + hy * 2.0,
                    base.z + sz * hz + bar * 0.5,
                ),
            );
        }
    }
    for &y in &[base.y + bar * 0.5, base.y + hy * 2.0 - bar * 0.5] {
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x - hx - 0.012, y - bar * 0.5, base.z - hz - 0.012),
            Vec3::new(base.x + hx + 0.012, y + bar * 0.5, base.z - hz + 0.012),
        );
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x - hx - 0.012, y - bar * 0.5, base.z + hz - 0.012),
            Vec3::new(base.x + hx + 0.012, y + bar * 0.5, base.z + hz + 0.012),
        );
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x - hx - 0.012, y - bar * 0.5, base.z - hz),
            Vec3::new(base.x - hx + 0.012, y + bar * 0.5, base.z + hz),
        );
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x + hx - 0.012, y - bar * 0.5, base.z - hz),
            Vec3::new(base.x + hx + 0.012, y + bar * 0.5, base.z + hz),
        );
    }
    // Diagonal brace on front and iron corner straps.
    let s = if seed & 1 == 0 { 1.0 } else { -1.0 };
    let diag_len = (hx * hx + hy * hy).sqrt() * 0.82;
    let ang = (hy / hx).atan();
    let rot = Mat4::from_rotation_z(s * ang);
    add_box_rot(
        rm.role(MaterialRole::Timber),
        Vec3::new(base.x, base.y + hy, base.z + hz + 0.018),
        Vec3::new(diag_len * 0.5, 0.032, 0.018),
        rot,
    );
    add_box_rot(
        rm.role(MaterialRole::Timber),
        Vec3::new(base.x, base.y + hy, base.z - hz - 0.018),
        Vec3::new(diag_len * 0.5, 0.032, 0.018),
        rot,
    );
    ColliderBox::new(center, Vec3::new(hx, hy, hz), 0.0)
}

fn emit_shelf_group(
    rm: &mut RoleMeshes,
    base: Vec3,
    width: f32,
    wall_dir: Vec3,
    rng: &mut Rng,
) -> Vec<ColliderBox> {
    // wall_dir points from the shelf toward the room (away from the wall).
    let wd = Vec3::new(wall_dir.x, 0.0, wall_dir.z).normalize_or_zero();
    let perp = Vec3::new(-wd.z, 0.0, wd.x);
    let depth = 0.30f32;
    let half_w = width * 0.5;
    let levels = [1.15f32, 1.62, 2.06];
    for &ly in &levels {
        let cy = base.y + ly;
        // Plank box oriented along perp (walls are axis aligned in rooms, so build with box).
        let p0 = base + wd * (depth * 0.5);
        if perp.x.abs() > 0.5 {
            // shelf runs along X
            rm.add_box(
                MaterialRole::Timber,
                Vec3::new(p0.x - half_w, cy, p0.z - depth * 0.5),
                Vec3::new(p0.x + half_w, cy + 0.055, p0.z + depth * 0.5),
            );
        } else {
            rm.add_box(
                MaterialRole::Timber,
                Vec3::new(p0.x - depth * 0.5, cy, p0.z - half_w),
                Vec3::new(p0.x + depth * 0.5, cy + 0.055, p0.z + half_w),
            );
        }
        // Brackets.
        for su in [-1.0f32, 1.0] {
            let bp = base + perp * (su * (half_w - 0.12));
            let bq = bp + wd * (depth * 0.8);
            let bx0 = bp.x.min(bq.x) - if perp.x.abs() > 0.5 { 0.025 } else { 0.0 };
            let bx1 = bp.x.max(bq.x) + if perp.x.abs() > 0.5 { 0.025 } else { 0.0 };
            let bz0 = bp.z.min(bq.z) - if perp.x.abs() > 0.5 { 0.0 } else { 0.025 };
            let bz1 = bp.z.max(bq.z) + if perp.x.abs() > 0.5 { 0.0 } else { 0.025 };
            rm.add_box(
                MaterialRole::Timber,
                Vec3::new(bx0, cy - 0.22, bz0),
                Vec3::new(bx1, cy, bz1),
            );
        }
    }
    // Crates, jugs and folded sacks on the shelves.
    for &ly in &levels {
        let count = 2 + rng.range_u32(0, 2) as usize;
        for i in 0..count {
            let u = -half_w + 0.28 + (width - 0.56) * (i as f32 + 0.5) / count as f32;
            let pp = base + perp * u + wd * (depth * 0.48);
            let top = base.y + ly + 0.055;
            if rng.chance(0.55) {
                let s = rng.range(0.11, 0.18);
                rm.add_box(
                    MaterialRole::Timber,
                    Vec3::new(pp.x - s, top, pp.z - s),
                    Vec3::new(pp.x + s, top + s * 1.7, pp.z + s),
                );
            } else {
                let r = rng.range(0.055, 0.085);
                let h = rng.range(0.22, 0.34);
                let body = prims::lathe(
                    &[
                        (0.0, 0.0),
                        (r, 0.0),
                        (r * 1.15, h * 0.35),
                        (r * 0.72, h * 0.72),
                        (r * 0.42, h * 0.86),
                        (r * 0.42, h),
                        (0.0, h),
                    ],
                    10,
                    false,
                    50.0,
                );
                rm.merge(
                    MaterialRole::Stone,
                    &body,
                    &Mat4::from_translation(Vec3::new(pp.x, top, pp.z)),
                );
            }
        }
    }
    let (lo, hi) = {
        let c = base + wd * (depth * 0.5);
        let hw = if perp.x.abs() > 0.5 {
            Vec3::new(half_w, 0.0, depth * 0.5 + 0.04)
        } else {
            Vec3::new(depth * 0.5 + 0.04, 0.0, half_w)
        };
        (Vec3::new(c.x - hw.x, base.y + 1.02, c.z - hw.z), Vec3::new(c.x + hw.x, base.y + 2.45, c.z + hw.z))
    };
    vec![ColliderBox::new(
        (lo + hi) * 0.5,
        (hi - lo) * 0.5,
        0.0,
    )]
}

fn emit_bed(rm: &mut RoleMeshes, base: Vec3) -> Vec<ColliderBox> {
    let half_w = 0.72f32;
    let half_l = 1.02f32;
    // Frame.
    rm.add_box(
        MaterialRole::Timber,
        Vec3::new(base.x - half_w, base.y + 0.16, base.z - half_l),
        Vec3::new(base.x + half_w, base.y + 0.38, base.z + half_l),
    );
    for sx in [-1.0f32, 1.0] {
        rm.add_box(
            MaterialRole::Timber,
            Vec3::new(base.x + sx * half_w - 0.06, base.y, base.z - half_l + 0.06),
            Vec3::new(base.x + sx * half_w + 0.06, base.y + 0.36, base.z + half_l - 0.06),
        );
    }
    // Headboard at -Z, footboard at +Z.
    rm.add_box(
        MaterialRole::Timber,
        Vec3::new(base.x - half_w - 0.04, base.y, base.z - half_l - 0.07),
        Vec3::new(base.x + half_w + 0.04, base.y + 1.10, base.z - half_l),
    );
    rm.add_box(
        MaterialRole::Timber,
        Vec3::new(base.x - half_w - 0.04, base.y, base.z + half_l),
        Vec3::new(base.x + half_w + 0.04, base.y + 0.72, base.z + half_l + 0.07),
    );
    // Mattress.
    rm.add_box(
        MaterialRole::Fabric,
        Vec3::new(base.x - half_w + 0.06, base.y + 0.38, base.z - half_l + 0.10),
        Vec3::new(base.x + half_w - 0.06, base.y + 0.55, base.z + half_l - 0.06),
    );
    // Folded blanket covering the lower two thirds (slightly wider, no coplanar face with mattress).
    rm.add_box(
        MaterialRole::Fabric,
        Vec3::new(base.x - half_w + 0.02, base.y + 0.55, base.z - 0.15),
        Vec3::new(base.x + half_w - 0.02, base.y + 0.60, base.z + half_l - 0.02),
    );
    rm.add_box(
        MaterialRole::Fabric,
        Vec3::new(base.x - half_w + 0.02, base.y + 0.60, base.z - 0.15),
        Vec3::new(base.x + half_w - 0.02, base.y + 0.68, base.z + 0.10),
    );
    // Pillow near the headboard.
    rm.add_box(
        MaterialRole::Fabric,
        Vec3::new(base.x - half_w + 0.16, base.y + 0.55, base.z - half_l + 0.14),
        Vec3::new(base.x + half_w - 0.16, base.y + 0.67, base.z - half_l + 0.52),
    );
    vec![ColliderBox::new(
        Vec3::new(base.x, base.y + 0.50, base.z),
        Vec3::new(half_w + 0.04, 0.50, half_l + 0.07),
        0.0,
    )]
}

fn emit_rug(rm: &mut RoleMeshes, base: Vec3, half_x: f32, half_z: f32) -> ColliderBox {
    rm.add_box(
        MaterialRole::Fabric,
        Vec3::new(base.x - half_x, base.y + 0.002, base.z - half_z),
        Vec3::new(base.x + half_x, base.y + 0.018, base.z + half_z),
    );
    rm.add_box(
        MaterialRole::Fabric,
        Vec3::new(base.x - half_x + 0.09, base.y + 0.018, base.z - half_z + 0.09),
        Vec3::new(base.x + half_x - 0.09, base.y + 0.026, base.z + half_z - 0.09),
    );
    ColliderBox::new(
        Vec3::new(base.x, base.y + 0.014, base.z),
        Vec3::new(half_x, 0.014, half_z),
        0.0,
    )
}

fn emit_chest(rm: &mut RoleMeshes, base: Vec3) -> ColliderBox {
    let hx = 0.52f32;
    let hz = 0.33f32;
    let h = 0.46f32;
    rm.add_box(
        MaterialRole::Timber,
        Vec3::new(base.x - hx, base.y + 0.04, base.z - hz),
        Vec3::new(base.x + hx, base.y + h, base.z + hz),
    );
    // Domed lid approximated by raised slab + iron bands.
    rm.add_box(
        MaterialRole::Timber,
        Vec3::new(base.x - hx - 0.02, base.y + h, base.z - hz - 0.02),
        Vec3::new(base.x + hx + 0.02, base.y + h + 0.10, base.z + hz + 0.02),
    );
    for sx in [-0.32f32, 0.32] {
        rm.add_box(
            MaterialRole::Iron,
            Vec3::new(base.x + sx - 0.035, base.y + 0.04, base.z - hz - 0.018),
            Vec3::new(base.x + sx + 0.035, base.y + h + 0.11, base.z + hz + 0.018),
        );
    }
    rm.add_box(
        MaterialRole::Iron,
        Vec3::new(base.x - 0.09, base.y + h - 0.08, base.z + hz + 0.005),
        Vec3::new(base.x + 0.09, base.y + h + 0.02, base.z + hz + 0.035),
    );
    ColliderBox::new(
        Vec3::new(base.x, base.y + 0.30, base.z),
        Vec3::new(hx + 0.02, 0.30, hz + 0.02),
        0.0,
    )
}

fn emit_weapon_rack(rm: &mut RoleMeshes, base: Vec3, wall_dir: Vec3) -> ColliderBox {
    let wd = Vec3::new(wall_dir.x, 0.0, wall_dir.z).normalize_or_zero();
    let perp = Vec3::new(-wd.z, 0.0, wd.x);
    let p0 = base + wd * 0.16;
    let half_w = 0.72f32;
    for &y in &[0.95f32, 1.65] {
        let cy = base.y + y;
        if perp.x.abs() > 0.5 {
            rm.add_box(
                MaterialRole::Timber,
                Vec3::new(p0.x - half_w, cy, p0.z - 0.07),
                Vec3::new(p0.x + half_w, cy + 0.08, p0.z + 0.07),
            );
        } else {
            rm.add_box(
                MaterialRole::Timber,
                Vec3::new(p0.x - 0.07, cy, p0.z - half_w),
                Vec3::new(p0.x + 0.07, cy + 0.08, p0.z + half_w),
            );
        }
    }
    for i in 0..4 {
        let u = -0.50 + i as f32 * 0.33;
        let sp = p0 + perp * u;
        // Spear shaft.
        rm.merge(
            MaterialRole::Timber,
            &prims::strut_cyl(
                Vec3::new(sp.x, base.y + 0.08, sp.z),
                Vec3::new(sp.x, base.y + 1.95, sp.z),
                0.022,
                6,
            ),
            &Mat4::IDENTITY,
        );
        // Iron spearhead.
        rm.merge(
            MaterialRole::Iron,
            &prims::cone(0.055, 0.24, 6),
            &Mat4::from_translation(Vec3::new(sp.x, base.y + 2.06, sp.z)),
        );
    }
    ColliderBox::new(
        Vec3::new(base.x, base.y + 1.10, base.z),
        Vec3::new(if perp.x.abs() > 0.5 { half_w } else { 0.22 }, 1.10, if perp.x.abs() > 0.5 { 0.22 } else { half_w }),
        0.0,
    )
}

fn emit_hearth_grate(rm: &mut RoleMeshes, hearth: Vec3) -> LightAnchor {
    let base = Vec3::new(hearth.x, hearth.y - 0.55, hearth.z);
    // Iron grate frame and bars.
    for sx in [-0.42f32, 0.42] {
        rm.merge(
            MaterialRole::Iron,
            &prims::strut_box(
                Vec3::new(base.x + sx, base.y + 0.02, base.z - 0.28),
                Vec3::new(base.x + sx, base.y + 0.02, base.z + 0.28),
                0.045,
            ),
            &Mat4::IDENTITY,
        );
    }
    for i in 0..7 {
        let z = base.z - 0.24 + i as f32 * 0.08;
        rm.merge(
            MaterialRole::Iron,
            &prims::strut_box(
                Vec3::new(base.x - 0.44, base.y + 0.06, z),
                Vec3::new(base.x + 0.44, base.y + 0.06, z),
                0.024,
            ),
            &Mat4::IDENTITY,
        );
    }
    for sx in [-0.40f32, 0.40] {
        rm.merge(
            MaterialRole::Iron,
            &prims::strut_cyl(
                Vec3::new(base.x + sx, base.y + 0.04, base.z + 0.28),
                Vec3::new(base.x + sx, base.y + 0.36, base.z + 0.28),
                0.018,
                6,
            ),
            &Mat4::IDENTITY,
        );
    }
    // Charred logs resting on the grate.
    for (k, (zoff, yoff)) in [(-0.11f32, 0.14f32), (0.08, 0.15), (0.0, 0.25)]
        .into_iter()
        .enumerate()
    {
        let rot = Mat4::from_rotation_y(0.28 * (k as f32 - 1.0))
            * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        add_cylinder_rot(
            rm.role(MaterialRole::Timber),
            Vec3::new(base.x, base.y + yoff, base.z + zoff),
            0.062,
            0.72,
            9,
            rot,
        );
    }
    // Glowing ember bed nestled cleanly around and above the grate base.
    add_box_rot(
        rm.role(MaterialRole::Ember),
        Vec3::new(base.x, base.y + 0.16, base.z),
        Vec3::new(0.38, 0.065, 0.24),
        Mat4::from_rotation_y(0.08),
    );
    for i in 0..6 {
        let x = base.x - 0.30 + i as f32 * 0.12;
        rm.merge(
            MaterialRole::Ember,
            &prims::icosphere(0.072, 1),
            &Mat4::from_translation(Vec3::new(x, base.y + 0.25, base.z + 0.08 * ((i % 2) as f32 - 0.5))),
        );
    }
    LightAnchor {
        position: Vec3::new(hearth.x, base.y + 0.48, hearth.z),
        color: [1.0, 0.46, 0.16],
        intensity: 16.0,
        radius: 10.0,
    }
}

fn emit_sconce(rm: &mut RoleMeshes, wall_pos: Vec3, inward: Vec3, rng: &mut Rng) -> LightAnchor {
    let p = wall_pos + inward * 0.02;
    // Wall plate.
    let plate_center = p + inward * 0.02;
    let (px, pz) = if inward.x.abs() > 0.5 {
        (0.045, 0.11)
    } else {
        (0.11, 0.045)
    };
    rm.add_box(
        MaterialRole::Iron,
        Vec3::new(plate_center.x - px, p.y + 1.85, plate_center.z - pz),
        Vec3::new(plate_center.x + px, p.y + 2.12, plate_center.z + pz),
    );
    // Arm and cup.
    let tip = p + inward * 0.30 + Vec3::Y * 1.98;
    rm.merge(
        MaterialRole::Iron,
        &prims::strut_box(Vec3::new(p.x, p.y + 1.95, p.z), tip, 0.04),
        &Mat4::IDENTITY,
    );
    rm.merge(
        MaterialRole::Iron,
        &prims::cylinder(0.075, 0.07, 10, 0.01),
        &Mat4::from_translation(tip + Vec3::Y * 0.04),
    );
    // Glowing candle / lantern glass.
    let glow = tip + Vec3::Y * 0.17;
    rm.merge(
        MaterialRole::LanternGlass,
        &prims::cylinder(0.045, 0.16 + rng.range(-0.01, 0.02), 8, 0.01),
        &Mat4::from_translation(glow),
    );
    LightAnchor {
        position: glow,
        color: [1.0, 0.70, 0.38],
        intensity: 5.0,
        radius: 6.5,
    }
}

fn emit_chandelier(rm: &mut RoleMeshes, center: Vec3, ceiling_y: f32) -> LightAnchor {
    // Chain from ceiling to ring.
    rm.merge(
        MaterialRole::Iron,
        &prims::strut_cyl(
            Vec3::new(center.x, ceiling_y - 0.02, center.z),
            Vec3::new(center.x, center.y, center.z),
            0.018,
            6,
        ),
        &Mat4::IDENTITY,
    );
    rm.merge(
        MaterialRole::Iron,
        &prims::torus(0.46, 0.035, 16, 6),
        &Mat4::from_translation(center),
    );
    for i in 0..6 {
        let a = i as f32 * std::f32::consts::TAU / 6.0;
        let p = center + Vec3::new(a.cos() * 0.46, 0.0, a.sin() * 0.46);
        rm.merge(
            MaterialRole::Iron,
            &prims::cylinder(0.035, 0.05, 8, 0.0),
            &Mat4::from_translation(p + Vec3::Y * 0.06),
        );
        rm.merge(
            MaterialRole::LanternGlass,
            &prims::cylinder(0.026, 0.14, 8, 0.0),
            &Mat4::from_translation(p + Vec3::Y * 0.17),
        );
    }
    LightAnchor {
        position: center + Vec3::Y * 0.2,
        color: [1.0, 0.66, 0.34],
        intensity: 10.0,
        radius: 9.0,
    }
}

fn emit_cart(rm: &mut RoleMeshes, base: Vec3, yaw: f32) -> Vec<ColliderBox> {
    let xf = Mat4::from_translation(base) * Mat4::from_rotation_y(yaw);
    // Bed frame.
    add_box_rot(
        rm.role(MaterialRole::Timber),
        Vec3::new(0.0, 0.62, 0.0),
        Vec3::new(1.05, 0.05, 0.58),
        xf,
    );
    for sz in [-0.56f32, 0.56] {
        add_box_rot(
            rm.role(MaterialRole::Timber),
            Vec3::new(0.0, 0.78, sz),
            Vec3::new(1.05, 0.16, 0.04),
            xf,
        );
    }
    for sx in [-1.02f32, 1.02] {
        add_box_rot(
            rm.role(MaterialRole::Timber),
            Vec3::new(sx, 0.78, 0.0),
            Vec3::new(0.04, 0.20, 0.58),
            xf,
        );
    }
    for sx in [-0.92f32, 0.92] {
        // Wheels (axis along Z).
        let wheel = prims::cylinder(0.48, 0.10, 16, 0.02);
        let wxf = xf * Mat4::from_translation(Vec3::new(sx, 0.50, 0.68))
            * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        rm.merge(MaterialRole::Timber, &wheel, &wxf);
        let rim = prims::torus(0.48, 0.045, 16, 6);
        let rxf = xf * Mat4::from_translation(Vec3::new(sx, 0.50, 0.73))
            * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        rm.merge(MaterialRole::Iron, &rim, &rxf);
    }
    // Cart shafts.
    for sz in [-0.44f32, 0.44] {
        rm.merge(
            MaterialRole::Timber,
            &prims::strut_box(
                xf.transform_point3(Vec3::new(1.0, 0.66, sz)),
                xf.transform_point3(Vec3::new(1.85, 0.40, sz * 0.8)),
                0.06,
            ),
            &Mat4::IDENTITY,
        );
    }
    let (min, max) = {
        let mut mn = Vec3::splat(f32::INFINITY);
        let mut mx = Vec3::splat(f32::NEG_INFINITY);
        for sx in [-1.15f32, 1.15] {
            for sz in [-0.78f32, 0.78] {
                let p = xf.transform_point3(Vec3::new(sx, 0.5, sz));
                mn = mn.min(Vec3::new(p.x, base.y, p.z));
                mx = mx.max(Vec3::new(p.x, base.y + 1.05, p.z));
            }
        }
        (mn, mx)
    };
    vec![ColliderBox::new((min + max) * 0.5, (max - min) * 0.5, 0.0)]
}

/// Generates all furniture and props for one room.
pub fn populate_room(spec: &RoomFurnitureSpec) -> InteriorLayout {
    let (lo, hi) = room_bounds(spec);
    let floor_y = lo.y;
    let mut rng = Rng::new(spec.seed ^ 0x51A7_7E11);
    let mut rm = RoleMeshes::new();
    let mut colliders: Vec<ColliderBox> = Vec::new();
    let mut lights: Vec<LightAnchor> = Vec::new();
    let mut occ = Occupancy::new();

    // Doorway clearance corridor (exclusion).
    let door_clear = doorway_clearance_box(spec);
    occ.add_collider(&door_clear);

    // Stair footprint + landing exclusion.
    if let Some((a, b)) = spec.stair_footprint {
        let mn = a.min(b) - Vec3::new(0.18, 0.0, 0.18);
        let mx = a.max(b) + Vec3::new(0.18, 0.0, 0.18);
        occ.add(
            Vec3::new(mn.x, floor_y - 0.05, mn.z),
            Vec3::new(mx.x, hi.y, mx.z),
        );
    }

    // Hearth zone exclusion + grate/embers + light.
    if let Some(hp) = spec.hearth_pos {
        let nearest = {
            let dx0 = (hp.x - lo.x).abs();
            let dx1 = (hi.x - hp.x).abs();
            let dz0 = (hp.z - lo.z).abs();
            let dz1 = (hi.z - hp.z).abs();
            let m = dx0.min(dx1).min(dz0).min(dz1);
            if m == dx0 {
                Vec3::X
            } else if m == dx1 {
                Vec3::NEG_X
            } else if m == dz0 {
                Vec3::Z
            } else {
                Vec3::NEG_Z
            }
        };
        let center = Vec3::new(hp.x, floor_y, hp.z) + nearest * 0.85;
        occ.add(
            Vec3::new(center.x - 1.1, floor_y, center.z - 1.1),
            Vec3::new(center.x + 1.1, hi.y, center.z + 1.1),
        );
        lights.push(emit_hearth_grate(&mut rm, hp));
    }

    // Chandelier for tavern hall / living room anchor.
    if matches!(spec.room_kind, RoomKind::TavernHall | RoomKind::LivingRoom | RoomKind::Guardhouse) {
        let cx = (lo.x + hi.x) * 0.5;
        let cz = (lo.z + hi.z) * 0.5;
        let center = Vec3::new(cx, floor_y + 2.02, cz);
        if center.y + 0.2 < hi.y {
            lights.push(emit_chandelier(&mut rm, center, hi.y));
        }
    }

    // Wall sconces: place 1-2 on non-door walls.
    let mut wall_spots: Vec<(Vec3, Vec3)> = Vec::new();
    let sconce_y = floor_y;
    wall_spots.push((Vec3::new(lo.x, sconce_y, (lo.z + hi.z) * 0.5), Vec3::X));
    wall_spots.push((Vec3::new(hi.x, sconce_y, (lo.z + hi.z) * 0.5), Vec3::NEG_X));
    wall_spots.push((Vec3::new((lo.x + hi.x) * 0.5, sconce_y, lo.z), Vec3::Z));
    wall_spots.push((Vec3::new((lo.x + hi.x) * 0.5, sconce_y, hi.z), Vec3::NEG_Z));
    let mut sconces_placed = 0usize;
    for (wp, inward) in wall_spots {
        let toward_door = (spec.doorway_pos - wp).dot(inward);
        let away = wp - spec.doorway_pos;
        let door_dist = (away.x * away.x + away.z * away.z).sqrt();
        if toward_door > 0.0 && door_dist < 2.0 {
            continue;
        }
        if (wp.z == lo.z || wp.z == hi.z) && (spec.doorway_pos - wp).length() < 2.2 {
            continue;
        }
        if sconces_placed >= 2 {
            break;
        }
        // Avoid putting sconce into stair footprint.
        let mut blocked = false;
        if let Some((a, b)) = spec.stair_footprint {
            let mn = a.min(b);
            let mx = a.max(b);
            if wp.x >= mn.x - 0.4 && wp.x <= mx.x + 0.4 && wp.z >= mn.z - 0.4 && wp.z <= mx.z + 0.4 {
                blocked = true;
            }
        }
        if blocked {
            continue;
        }
        // Skip the sconce if it would land on the hearth wall.
        if let Some(hp) = spec.hearth_pos {
            let d = ((hp.x - wp.x).powi(2) + (hp.z - wp.z).powi(2)).sqrt();
            if d < 1.6 {
                continue;
            }
        }
        lights.push(emit_sconce(&mut rm, wp, inward, &mut rng));
        sconces_placed += 1;
    }

    // ---------- Room-kind furniture batches ----------
    let mut place_table = |rm: &mut RoleMeshes,
                           occ: &mut Occupancy,
                           colliders: &mut Vec<ColliderBox>,
                           rng: &mut Rng,
                           len: f32,
                           width: f32| {
        let hx = len * 0.5;
        let hz = width * 0.5 + 0.52;
        if let Some(base) = try_place(rng, spec, occ, hx, hz, 1.0, floor_y, 220) {
            // Position group so the table center matches base; group AABB spans benches too.
            let cols = emit_table_group(rm, base, len, width, spec.seed.wrapping_add(colliders.len() as u64));
            let min = Vec3::new(base.x - hx, floor_y, base.z - hz);
            let max = Vec3::new(base.x + hx, floor_y + 1.0, base.z + hz);
            occ.add(min, max);
            colliders.extend(cols);
            // Stools at the ends of the table.
            for sx in [-1.0f32, 1.0] {
                let sp = Vec3::new(base.x + sx * (hx + 0.34), floor_y, base.z);
                let smn = Vec3::new(sp.x - 0.22, floor_y, sp.z - 0.22);
                let smx = Vec3::new(sp.x + 0.22, floor_y + 0.52, sp.z + 0.22);
                if occ.free(smn, smx)
                    && smx.x < hi.x - 0.05
                    && smn.x > lo.x + 0.05
                    && smx.z < hi.z - 0.05
                    && smn.z > lo.z + 0.05
                {
                    let col = emit_stool(rm, sp, rng);
                    occ.add(smn, smx);
                    colliders.push(col);
                }
            }
        }
    };

    let walls: [(Vec3, Vec3); 4] = [
        (Vec3::new(lo.x, floor_y, lo.z), Vec3::Z),
        (Vec3::new(lo.x, floor_y, hi.z), Vec3::NEG_Z),
        (Vec3::new(lo.x, floor_y, lo.z), Vec3::X),
        (Vec3::new(hi.x, floor_y, lo.z), Vec3::NEG_X),
    ];

    let place_shelf = |rm: &mut RoleMeshes,
                       occ: &mut Occupancy,
                       colliders: &mut Vec<ColliderBox>,
                       rng: &mut Rng,
                       attempts: usize| {
        let width = rng.range(1.35, 1.85);
        for k in 0..attempts {
            // Pick a wall and a position along it.
            let wall = k % 4;
            let (corner, inward) = walls[wall];
            let base = match wall {
                0 => Vec3::new(rng.range(lo.x + 0.4 + width * 0.5, hi.x - 0.4 - width * 0.5), floor_y, lo.z),
                1 => Vec3::new(rng.range(lo.x + 0.4 + width * 0.5, hi.x - 0.4 - width * 0.5), floor_y, hi.z),
                2 => Vec3::new(lo.x, floor_y, rng.range(lo.z + 0.4 + width * 0.5, hi.z - 0.4 - width * 0.5)),
                _ => Vec3::new(hi.x, floor_y, rng.range(lo.z + 0.4 + width * 0.5, hi.z - 0.4 - width * 0.5)),
            };
            let _ = corner;
            // Check footprint against occupancy (depth 0.36 into the room).
            let (hx, hz) = if inward.x.abs() > 0.5 {
                (0.36, width * 0.5)
            } else {
                (width * 0.5, 0.36)
            };
            let c = base + inward * (0.36);
            let min = Vec3::new(c.x - hx, floor_y + 1.0, c.z - hz);
            let max = Vec3::new(c.x + hx, floor_y + 2.5, c.z + hz);
            if max.y > hi.y - 0.03 {
                continue;
            }
            if !occ.free(min, max) {
                // Also require floor-level clearance in front isn't occupied by tall furniture.
                continue;
            }
            let cols = emit_shelf_group(rm, base, width, inward, rng);
            occ.add(min, max);
            colliders.extend(cols);
            return;
        }
    };

    let place_barrel = |rm: &mut RoleMeshes,
                        occ: &mut Occupancy,
                        colliders: &mut Vec<ColliderBox>,
                        rng: &mut Rng| {
        for _ in 0..120 {
            let r = rng.range(0.30, 0.36);
            let h = rng.range(0.82, 0.92);
            if let Some(base) = try_place(rng, spec, occ, r + 0.05, r + 0.05, h, floor_y, 1) {
                let yaw = rng.range(0.0, std::f32::consts::TAU);
                let col = emit_barrel(rm, base, r, h, yaw);
                occ.add(
                    Vec3::new(base.x - r - 0.05, floor_y, base.z - r - 0.05),
                    Vec3::new(base.x + r + 0.05, floor_y + h, base.z + r + 0.05),
                );
                colliders.push(col);
                return;
            }
        }
    };

    let place_crate = |rm: &mut RoleMeshes,
                       occ: &mut Occupancy,
                       colliders: &mut Vec<ColliderBox>,
                       rng: &mut Rng,
                       stack: bool| {
        for _ in 0..120 {
            let hx = rng.range(0.27, 0.40);
            let hy = rng.range(0.24, 0.34);
            let hz = rng.range(0.27, 0.40);
            if let Some(base) = try_place(rng, spec, occ, hx + 0.04, hz + 0.04, hy * 2.0, floor_y, 1) {
                let col = emit_crate(rm, base, hx, hy, hz, spec.seed ^ rng.next_u64());
                let min = Vec3::new(base.x - hx - 0.04, floor_y, base.z - hz - 0.04);
                let max = Vec3::new(base.x + hx + 0.04, floor_y + hy * 2.0, base.z + hz + 0.04);
                occ.add(min, max);
                colliders.push(col);
                if stack && base.y + hy * 4.0 + 0.1 < hi.y {
                    // A small crate stacked on top if it fits within the same footprint.
                    let s2 = hy * 0.55;
                    let top_base = base + Vec3::Y * (hy * 2.0);
                    let c2 = emit_crate(
                        rm,
                        top_base,
                        hx * 0.62,
                        s2,
                        hz * 0.62,
                        spec.seed ^ 0x55AA ^ rng.next_u64(),
                    );
                    let _ = c2;
                    occ.add(
                        Vec3::new(top_base.x - hx * 0.62, floor_y + hy * 2.0, top_base.z - hz * 0.62),
                        Vec3::new(
                            top_base.x + hx * 0.62,
                            floor_y + hy * 2.0 + s2 * 2.0,
                            top_base.z + hz * 0.62,
                        ),
                    );
                }
                return;
            }
        }
        let _ = stack;
    };

    match spec.room_kind {
        RoomKind::LivingRoom => {
            place_table(&mut rm, &mut occ, &mut colliders, &mut rng, 1.85, 0.82);
            place_shelf(&mut rm, &mut occ, &mut colliders, &mut rng, 12);
            for _ in 0..2 {
                place_barrel(&mut rm, &mut occ, &mut colliders, &mut rng);
            }
            for _ in 0..2 {
                place_crate(&mut rm, &mut occ, &mut colliders, &mut rng, true);
            }
            if let Some(base) = try_place(&mut rng, spec, &occ, 1.0, 0.7, 0.05, floor_y, 80) {
                let col = emit_rug(&mut rm, base, 1.0, 0.7);
                occ.add(
                    Vec3::new(base.x - 1.0, floor_y, base.z - 0.7),
                    Vec3::new(base.x + 1.0, floor_y + 0.05, base.z + 0.7),
                );
                let _ = col;
            }
        }
        RoomKind::TavernHall => {
            place_table(&mut rm, &mut occ, &mut colliders, &mut rng, 2.15, 0.88);
            place_table(&mut rm, &mut occ, &mut colliders, &mut rng, 2.15, 0.88);
            place_table(&mut rm, &mut occ, &mut colliders, &mut rng, 1.65, 0.80);
            for _ in 0..2 {
                place_shelf(&mut rm, &mut occ, &mut colliders, &mut rng, 10);
            }
            for _ in 0..5 {
                place_barrel(&mut rm, &mut occ, &mut colliders, &mut rng);
            }
            for _ in 0..3 {
                place_crate(&mut rm, &mut occ, &mut colliders, &mut rng, true);
            }
            // Extra stools.
            for _ in 0..4 {
                if let Some(base) = try_place(&mut rng, spec, &occ, 0.23, 0.23, 0.5, floor_y, 60) {
                    let col = emit_stool(&mut rm, base, &mut rng);
                    occ.add(
                        Vec3::new(base.x - 0.23, floor_y, base.z - 0.23),
                        Vec3::new(base.x + 0.23, floor_y + 0.5, base.z + 0.23),
                    );
                    colliders.push(col);
                }
            }
        }
        RoomKind::Guardhouse => {
            place_table(&mut rm, &mut occ, &mut colliders, &mut rng, 1.45, 0.78);
            // Weapon rack along a wall.
            let (corner, inward) = walls[(spec.seed as usize) % 2];
            let _ = corner;
            let width = 1.5f32;
            let base = if inward.x.abs() > 0.5 {
                Vec3::new(if inward.x > 0.0 { lo.x } else { hi.x }, floor_y, (lo.z + hi.z) * 0.5)
            } else {
                Vec3::new((lo.x + hi.x) * 0.5, floor_y, if inward.z > 0.0 { lo.z } else { hi.z })
            };
            let hx = if inward.x.abs() > 0.5 { 0.26 } else { width * 0.5 };
            let hz = if inward.x.abs() > 0.5 { width * 0.5 } else { 0.26 };
            let c = base + inward * 0.22;
            let min = Vec3::new(c.x - hx, floor_y, c.z - hz);
            let max = Vec3::new(c.x + hx, floor_y + 2.2, c.z + hz);
            if occ.free(min, max) {
                let col = emit_weapon_rack(&mut rm, base, inward);
                occ.add(min, max);
                colliders.push(col);
            }
            place_shelf(&mut rm, &mut occ, &mut colliders, &mut rng, 10);
            for _ in 0..2 {
                place_crate(&mut rm, &mut occ, &mut colliders, &mut rng, false);
            }
            place_barrel(&mut rm, &mut occ, &mut colliders, &mut rng);
        }
        RoomKind::Bedroom => {
            // Bed against a wall away from the doorway.
            let mut placed_bed = false;
            for wall in [0usize, 1, 2, 3] {
                if placed_bed {
                    break;
                }
                let (inward, base) = match wall {
                    0 => (Vec3::Z, Vec3::new(lo.x + 0.76, floor_y, lo.z + 1.10)),
                    1 => (Vec3::NEG_Z, Vec3::new(hi.x - 0.76, floor_y, hi.z - 1.10)),
                    2 => (Vec3::X, Vec3::new(lo.x + 1.10, floor_y, lo.z + 0.76)),
                    _ => (Vec3::NEG_X, Vec3::new(hi.x - 1.10, floor_y, hi.z - 0.76)),
                };
                let (hx, hz) = if wall < 2 { (0.76, 1.09) } else { (1.09, 0.76) };
                let center = base + inward * 0.0;
                let _ = center;
                let min = Vec3::new(base.x - hx, floor_y, base.z - hz);
                let max = Vec3::new(base.x + hx, floor_y + 1.1, base.z + hz);
                if max.x > hi.x - 0.05 || min.x < lo.x + 0.05 || max.z > hi.z - 0.05 || min.z < lo.z + 0.05 {
                    continue;
                }
                if occ.free(min, max) {
                    let cols = emit_bed(&mut rm, base);
                    occ.add(min, max);
                    colliders.extend(cols);
                    placed_bed = true;
                }
            }
            if let Some(base) = try_place(&mut rng, spec, &occ, 0.62, 0.45, 0.6, floor_y, 120) {
                let col = emit_chest(&mut rm, base);
                occ.add(
                    Vec3::new(base.x - 0.62, floor_y, base.z - 0.45),
                    Vec3::new(base.x + 0.62, floor_y + 0.6, base.z + 0.45),
                );
                colliders.push(col);
            }
            if let Some(base) = try_place(&mut rng, spec, &occ, 0.62, 0.80, 0.9, floor_y, 100) {
                // Small side table with a stool.
                let cols = emit_table_group(&mut rm, base, 1.08, 0.60, spec.seed ^ 0x9);
                occ.add(
                    Vec3::new(base.x - 0.62, floor_y, base.z - 0.80),
                    Vec3::new(base.x + 0.62, floor_y + 0.9, base.z + 0.80),
                );
                colliders.extend(cols);
            }
            place_shelf(&mut rm, &mut occ, &mut colliders, &mut rng, 12);
            if let Some(base) = try_place(&mut rng, spec, &occ, 0.9, 0.62, 0.04, floor_y, 80) {
                let _ = emit_rug(&mut rm, base, 0.9, 0.62);
                occ.add(
                    Vec3::new(base.x - 0.9, floor_y, base.z - 0.62),
                    Vec3::new(base.x + 0.9, floor_y + 0.04, base.z + 0.62),
                );
            }
            place_crate(&mut rm, &mut occ, &mut colliders, &mut rng, false);
        }
        RoomKind::Storage => {
            place_shelf(&mut rm, &mut occ, &mut colliders, &mut rng, 14);
            place_shelf(&mut rm, &mut occ, &mut colliders, &mut rng, 14);
            for _ in 0..7 {
                place_barrel(&mut rm, &mut occ, &mut colliders, &mut rng);
            }
            for _ in 0..6 {
                place_crate(&mut rm, &mut occ, &mut colliders, &mut rng, true);
            }
            for _ in 0..2 {
                // Folded sacks on the floor (Fabric).
                if let Some(base) = try_place(&mut rng, spec, &occ, 0.34, 0.26, 0.38, floor_y, 80) {
                    rm.add_box(
                        MaterialRole::Fabric,
                        Vec3::new(base.x - 0.34, base.y, base.z - 0.26),
                        Vec3::new(base.x + 0.34, base.y + 0.32, base.z + 0.26),
                    );
                    rm.merge(
                        MaterialRole::Fabric,
                        &prims::icosphere(0.22, 1),
                        &Mat4::from_scale_rotation_translation(
                            Vec3::new(1.25, 0.75, 0.9),
                            glam::Quat::IDENTITY,
                            Vec3::new(base.x, base.y + 0.36, base.z),
                        ),
                    );
                    occ.add(
                        Vec3::new(base.x - 0.34, base.y, base.z - 0.26),
                        Vec3::new(base.x + 0.34, base.y + 0.5, base.z + 0.26),
                    );
                    colliders.push(ColliderBox::new(
                        Vec3::new(base.x, base.y + 0.25, base.z),
                        Vec3::new(0.34, 0.25, 0.26),
                        0.0,
                    ));
                }
            }
        }
    }

    InteriorLayout {
        meshes: rm.finish(),
        light_anchors: lights,
        collider_boxes: colliders,
    }
}

/// Outdoor settlement props (merged into settlement role meshes by `settlement.rs`).
pub(crate) fn emit_settlement_prop_meshes(
    rm: &mut RoleMeshes,
    cart_base: Vec3,
    cart_yaw: f32,
    crate_base: Vec3,
    crate_seed: u64,
    barrel_base: Vec3,
    barrel_yaw: f32,
) -> Vec<ColliderBox> {
    let mut cols = Vec::new();
    cols.extend(emit_cart(rm, cart_base, cart_yaw));
    cols.push(emit_crate(rm, crate_base, 0.38, 0.30, 0.38, crate_seed));
    cols.push(emit_barrel(rm, barrel_base, 0.33, 0.86, barrel_yaw));
    cols
}
