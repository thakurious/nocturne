//! Universal city / sanctuary synthesizer.
//!
//! One engine builds GPU-instancing-friendly output for any `SiteBlueprint`: modular `KitMesh`
//! archetypes, per-instance transforms, terrain-conforming unique meshes for streets/plazas/walls,
//! enterable hero interiors, Rapier-ready colliders, lights, banner anchors and walk waypoints.
//! Geometry decisions are data-driven; there are no theme switches or hardcoded maps here.

use super::blueprint::*;
use super::building::{build_grammar_hero, HERO_JAMB_CLEARANCE_M};
use super::facade::{
    build_architecture_meshes, build_bridge_meshes, finalize_mesh_checked, push_quad, SlotMeshes,
};
use super::props::{
    build_prop_kits, build_ruined_gothic_arch, build_ruined_watchtower, PropKind, PropKit,
};
use crate::building::{DoorSpec, StairStepInfo};
use crate::interior::{BannerAnchor, ColliderBox, LightAnchor, PortalSpec};
use crate::meshkit::prims;
use crate::texgen::graph::MaterialBlueprint;
use glam::{Mat4, Vec2, Vec3};
use nocturne_core::{Aabb, MeshData, Rng};
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

// ================================================================================================
// Output contract
// ================================================================================================

/// Reusable single-material modular mesh for GPU instancing, tagged with its material slot and
/// local-space AABB.
#[derive(Clone, Debug)]
pub struct KitMesh {
    pub name: String,
    pub mesh: MeshData,
    pub mat_slot: MatSlot,
    pub aabb: Aabb,
    pub local_aabb: Aabb,
}

/// One GPU instance of a `KitMesh`.
#[derive(Clone, Debug)]
pub struct CityInstance {
    pub kit_mesh: usize,
    pub transform: Mat4,
    pub tint: [f32; 4],
    pub emissive: f32,
    pub district: u8,
    pub cast_shadow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaypointKind {
    Street,
    Sidewalk,
    Plaza,
    Stairway,
    Skybridge,
    Alley,
    Interior,
    Landmark,
}

#[derive(Clone, Debug)]
pub struct WalkWaypoint {
    pub name: String,
    pub kind: WaypointKind,
    pub district: u8,
    pub position: Vec3,
    pub pos: Vec3,
    pub yaw: f32,
}

/// Warm/neon/brazier light record in world space.
#[derive(Clone, Copy, Debug)]
pub struct CityLight {
    pub pos: Vec3,
    pub position: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
    pub flicker: f32,
    pub district: u8,
}

/// Fully enterable ground-floor hero interior (all metadata in world space except `meshes`,
/// which stays in building-local space alongside the local-to-world `transform`).
#[derive(Clone, Debug)]
pub struct EnterableInterior {
    pub name: String,
    pub archetype: String,
    pub transform: Mat4,
    pub center: Vec3,
    pub floor_y: f32,
    pub footprint_m: [f32; 2],
    pub meshes: BTreeMap<MatSlot, MeshData>,
    pub doors: Vec<DoorSpec>,
    pub stair_steps: Vec<StairStepInfo>,
    pub shelter_boxes: Vec<([f32; 3], [f32; 3])>,
    pub acoustic_portals: Vec<PortalSpec>,
    pub collider_boxes: Vec<ColliderBox>,
    pub furniture_colliders: Vec<ColliderBox>,
    pub doorway_clearance_boxes: Vec<ColliderBox>,
    pub light_anchors: Vec<LightAnchor>,
    pub banner_anchors: Vec<BannerAnchor>,
    pub jamb_clearance_m: f32,
    pub doorway_clearance_m: f32,
    pub jamb_clearance: f32,
    pub waypoints: Vec<Vec3>,
}

/// Terrain-grounded placed building record (world space).
#[derive(Clone, Debug)]
pub struct CityBuilding {
    pub name: String,
    pub archetype_index: usize,
    pub archetype: usize,
    pub district: u8,
    pub center: [f32; 2],
    pub base_y: f32,
    pub yaw: f32,
    pub footprint_m: [f32; 2],
    pub height_m: f32,
    pub stories: u32,
    pub seed: u64,
    pub foundation_depth_m: f32,
    pub foundation_bottom_world: f32,
    pub lowest_terrain_corner: f32,
    pub footprint_corners_world: [[f32; 3]; 4],
    pub corner_terrain_y: [f32; 4],
    pub kit_mesh: usize,
    pub enterable: bool,
}

/// Complete synthesized city output.
#[derive(Clone, Debug)]
pub struct SynthesizedCity {
    pub site_name: String,
    pub seed: u64,
    pub extent_m: f32,
    pub kit_meshes: Vec<KitMesh>,
    pub instances: Vec<CityInstance>,
    pub unique_meshes: Vec<(MatSlot, MeshData)>,
    pub hero_enterables: Vec<EnterableInterior>,
    pub colliders: Vec<ColliderBox>,
    pub lights: Vec<CityLight>,
    pub banner_anchors: Vec<BannerAnchor>,
    pub walkable_waypoints: Vec<WalkWaypoint>,
    pub buildings: Vec<CityBuilding>,
    pub material_palette: Vec<MaterialBlueprint>,
}

// ================================================================================================
// Small deterministic geometry/placement helpers
// ================================================================================================

#[derive(Clone, Copy)]
struct Corridor {
    center: Vec2,
    half: Vec2,
    yaw: f32,
}

impl Corridor {
    fn from_segment(a: Vec2, b: Vec2, half_width: f32) -> Self {
        let d = b - a;
        let len = d.length().max(1e-4);
        let dir = d / len;
        let yaw = (-dir.y).atan2(dir.x);
        Self {
            center: (a + b) * 0.5,
            half: Vec2::new(len * 0.5, half_width.max(0.05)),
            yaw,
        }
    }
}

fn rot_y(yaw: f32) -> Mat4 {
    Mat4::from_rotation_y(yaw)
}

fn obb_corners(center: Vec2, yaw: f32, half: Vec2) -> [Vec2; 4] {
    let (s, c) = yaw.sin_cos();
    let ax = Vec2::new(c, -s);
    let az = Vec2::new(s, c);
    [
        center - ax * half.x - az * half.y,
        center + ax * half.x - az * half.y,
        center + ax * half.x + az * half.y,
        center - ax * half.x + az * half.y,
    ]
}

fn obb_axes(yaw: f32) -> (Vec2, Vec2) {
    let (s, c) = yaw.sin_cos();
    (Vec2::new(c, -s), Vec2::new(s, c))
}

fn obb_overlap(ca: Vec2, ya: f32, ha: Vec2, cb: Vec2, yb: f32, hb: Vec2) -> bool {
    let corners_a = obb_corners(ca, ya, ha);
    let corners_b = obb_corners(cb, yb, hb);
    for axis in [obb_axes(ya).0, obb_axes(ya).1, obb_axes(yb).0, obb_axes(yb).1] {
        let (mut amin, mut amax) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut bmin, mut bmax) = (f32::INFINITY, f32::NEG_INFINITY);
        for p in &corners_a {
            let d = p.dot(axis);
            amin = amin.min(d);
            amax = amax.max(d);
        }
        for p in &corners_b {
            let d = p.dot(axis);
            bmin = bmin.min(d);
            bmax = bmax.max(d);
        }
        if amax <= bmin + 1e-4 || bmax <= amin + 1e-4 {
            return false;
        }
    }
    true
}

fn corridor_overlap(corr: &Corridor, center: Vec2, yaw: f32, half: Vec2) -> bool {
    obb_overlap(corr.center, corr.yaw, corr.half, center, yaw, half)
}

fn rotate_xz(p: Vec2, yaw: f32) -> Vec2 {
    let (s, c) = yaw.sin_cos();
    Vec2::new(c * p.x + s * p.y, -s * p.x + c * p.y)
}

fn transform_collider(c: &ColliderBox, xf: &Mat4, yaw_offset: f32) -> ColliderBox {
    ColliderBox {
        center: xf.transform_point3(c.center),
        half_extents: c.half_extents,
        yaw: c.yaw + yaw_offset,
    }
}

fn transform_mesh(mesh: &MeshData, xf: &Mat4) -> MeshData {
    let mut out = MeshData::default();
    out.append(mesh, xf);
    finalize_mesh_checked(out)
}

fn push_unique_slot_meshes(unique: &mut Vec<(MatSlot, MeshData)>, rm: SlotMeshes) {
    for (slot, mesh) in rm.finish() {
        if !mesh.indices.is_empty() {
            unique.push((slot, finalize_mesh_checked(mesh)));
        }
    }
}

fn aperture_emissive(a: ApertureKind) -> f32 {
    match a {
        ApertureKind::CurtainGlassBay => 0.62,
        ApertureKind::NeonSignBay => 0.68,
        ApertureKind::RecessedRectWindow => 0.52,
        ApertureKind::PointedGothicArch => 0.72,
        ApertureKind::RoseWindow => 0.95,
        ApertureKind::IndustrialVent => 0.05,
        ApertureKind::ArcadeColonnade => 0.58,
    }
}

fn facade_neon(arch: &ArchitectureBlueprint) -> bool {
    arch.ground_facade.neon_trim_color.is_some() || arch.upper_facade.neon_trim_color.is_some()
}

// ================================================================================================
// Kit compilation
// ================================================================================================

struct ArchetypeKit {
    parts: Vec<(usize, MatSlot, f32)>,
    foundation_kit: usize,
    base_footprint: [f32; 2],
    base_height: f32,
    stories: u32,
}

struct PropKitRef {
    parts: Vec<(usize, MatSlot, f32)>,
    colliders: Vec<(Vec3, Vec3)>,
    banners: Vec<(Vec3, f32, f32)>,
    light_anchor: Option<Vec3>,
    casts_shadow: bool,
}

fn compile_prop_kits(
    rules: &StreetFurnitureRule,
    stone_style: bool,
    kit_meshes: &mut Vec<KitMesh>,
) -> BTreeMap<PropKind, PropKitRef> {
    let kits: Vec<PropKit> = build_prop_kits(rules, stone_style);
    let mut map = BTreeMap::new();
    for kit in kits {
        let kind = kit.kind;
        let mut parts = Vec::new();
        for part in kit.parts {
            let aabb = part.mesh.aabb();
            let idx = kit_meshes.len();
            kit_meshes.push(KitMesh {
                name: part.name,
                mesh: part.mesh,
                mat_slot: part.slot,
                aabb,
                local_aabb: aabb,
            });
            parts.push((idx, part.slot, part.emissive));
        }
        map.insert(
            kind,
            PropKitRef {
                parts,
                colliders: kit.colliders,
                banners: kit.banners,
                light_anchor: kit.light_anchor,
                casts_shadow: kit.casts_shadow,
            },
        );
    }
    map
}

/// Only compile kits for archetypes that can actually be instanced (skips the bespoke cathedral
/// landmark archetype which is built by unique geometry instead of instanced kits).
fn compile_archetype_kits(
    site: &SiteBlueprint,
    kit_meshes: &mut Vec<KitMesh>,
) -> Vec<ArchetypeKit> {
    let mut out = Vec::with_capacity(site.archetypes.len());
    for (ai, arch) in site.archetypes.iter().enumerate() {
        let skip_kit = site.hero_landmark.archetype_index == ai
            && site.hero_landmark.style == LandmarkStyle::CruciformCathedral;
        if skip_kit {
            let first = arch.tiers.first();
            let (sx, sz) = first
                .map(|t| (t.footprint_scale[0].abs().max(0.4), t.footprint_scale[1].abs().max(0.4)))
                .unwrap_or((1.0, 1.0));
            let stories = arch.tiers.iter().map(|t| t.stories).sum();
            out.push(ArchetypeKit {
                parts: Vec::new(),
                foundation_kit: 0,
                base_footprint: [10.0 * sx, 10.0 * sz],
                base_height: arch.tiers.iter().map(|t| t.height_m).sum(),
                stories,
            });
            continue;
        }
        let slot_map = build_architecture_meshes(arch);
        let mut parts = Vec::new();
        let mut max_y = 1.0f32;
        for (slot, mesh) in slot_map {
            let aabb = mesh.aabb();
            max_y = max_y.max(aabb.max.y);
            let emissive = if slot == arch.ground_facade.window_mat
                || slot == arch.upper_facade.window_mat
            {
                aperture_emissive(arch.ground_facade.aperture)
                    .max(aperture_emissive(arch.upper_facade.aperture) * 0.92)
            } else if slot == arch.ground_facade.accent_mat
                || slot == arch.upper_facade.accent_mat
            {
                if facade_neon(arch) {
                    1.05
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let idx = kit_meshes.len();
            kit_meshes.push(KitMesh {
                name: format!("{}_{}", arch.name, slot.0),
                mesh,
                mat_slot: slot,
                aabb,
                local_aabb: aabb,
            });
            parts.push((idx, slot, emissive));
        }
        let first = arch.tiers.first();
        let (sx, sz) = first
            .map(|t| (t.footprint_scale[0].abs().max(0.4), t.footprint_scale[1].abs().max(0.4)))
            .unwrap_or((1.0, 1.0));
        let base_hx = 5.0 * sx;
        let base_hz = 5.0 * sz;
        // Foundation skirt kit: local x/z match base footprint, local y spans [-1, 0].
        let fslot = arch.ground_facade.trim_mat;
        let mut frm = SlotMeshes::new();
        frm.add_bevel_box(
            fslot,
            Vec3::new(0.0, -0.5, 0.0),
            Vec3::new(base_hx + 0.16, 0.5, base_hz + 0.16),
            0.10,
            &Mat4::IDENTITY,
        );
        frm.add_bevel_box(
            fslot,
            Vec3::new(0.0, -0.88, 0.0),
            Vec3::new(base_hx + 0.34, 0.12, base_hz + 0.34),
            0.05,
            &Mat4::IDENTITY,
        );
        let fmap = frm.finish();
        let mut foundation_kit = 0usize;
        for (slot, mesh) in fmap {
            let aabb = mesh.aabb();
            foundation_kit = kit_meshes.len();
            kit_meshes.push(KitMesh {
                name: format!("{}_foundation", arch.name),
                mesh,
                mat_slot: slot,
                aabb,
                local_aabb: aabb,
            });
        }
        let stories = arch.tiers.iter().map(|t| t.stories).sum();
        out.push(ArchetypeKit {
            parts,
            foundation_kit,
            base_footprint: [base_hx * 2.0, base_hz * 2.0],
            base_height: max_y,
            stories,
        });
    }
    out
}

// ================================================================================================
// Road network, dense blocks and terrain-aware building rows
// ================================================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoadKind {
    Arterial,
    Secondary,
    Ring,
    Radial,
    Diagonal,
    Alley,
}

#[derive(Clone)]
struct RoadSeg {
    a: Vec2,
    b: Vec2,
    half_width: f32,
    kind: RoadKind,
}

struct RoadNetwork {
    segs: Vec<RoadSeg>,
    grid_xs: Vec<(f32, f32)>,
    grid_zs: Vec<(f32, f32)>,
    ring_radii: Vec<f32>,
    /// (pos, corridor half width, is_arterial) for grid lines.
    grid_meta: Vec<(f32, f32, bool)>,
}

fn plan_roads(site: &SiteBlueprint) -> RoadNetwork {
    let half = site.extent_m * 0.5;
    let mut segs = Vec::new();
    let mut grid_xs = Vec::new();
    let mut grid_zs = Vec::new();
    let mut grid_meta = Vec::new();
    let mut ring_radii = Vec::new();
    match site.topology {
        StreetTopology::GridWithDiagonals | StreetTopology::MultiLevelBoulevard => {
            let grid_half = half - 34.0;
            // Explicit 56 m grid lines at ±48/±104/±160/±216 scaled to the site extent.
            let scale = grid_half / 216.0;
            let lines: [f32; 8] = [
                -216.0 * scale,
                -160.0 * scale,
                -104.0 * scale,
                -48.0 * scale,
                48.0 * scale,
                104.0 * scale,
                160.0 * scale,
                216.0 * scale,
            ];
            for &pos in &lines {
                // Arterial boulevards form two rings: inner (±48) and middle (±160).
                let arterial = (pos.abs() - 48.0 * scale).abs() < 2.0
                    || (pos.abs() - 160.0 * scale).abs() < 2.0;
                let rw = if arterial {
                    site.arterial_width_m
                } else {
                    site.secondary_width_m
                };
                let corridor_half = rw * 0.5 + site.sidewalk_width_m;
                grid_xs.push((pos, corridor_half));
                grid_zs.push((pos, corridor_half));
                grid_meta.push((pos, corridor_half, arterial));
                segs.push(RoadSeg {
                    a: Vec2::new(pos, -grid_half),
                    b: Vec2::new(pos, grid_half),
                    half_width: rw * 0.5,
                    kind: if arterial { RoadKind::Arterial } else { RoadKind::Secondary },
                });
                segs.push(RoadSeg {
                    a: Vec2::new(-grid_half, pos),
                    b: Vec2::new(grid_half, pos),
                    half_width: rw * 0.5,
                    kind: if arterial { RoadKind::Arterial } else { RoadKind::Secondary },
                });
            }
            grid_xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            grid_zs.sort_by(|a, b| a.0.total_cmp(&b.0));
            grid_meta.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        StreetTopology::ConcentricTerracedCitadel | StreetTopology::OrganicRadial => {
            let radii = [50.0f32, 116.0, 196.0, 222.0];
            let segs_per_ring = 72usize;
            for (idx, r) in radii.iter().enumerate() {
                let r = r.min(half - 20.0).max(12.0);
                ring_radii.push(r);
                let rw = if idx == 1 {
                    site.arterial_width_m
                } else {
                    site.secondary_width_m
                };
                for s in 0..segs_per_ring {
                    let a0 = TAU * s as f32 / segs_per_ring as f32;
                    let a1 = TAU * (s + 1) as f32 / segs_per_ring as f32;
                    segs.push(RoadSeg {
                        a: Vec2::new(a0.cos() * r, a0.sin() * r),
                        b: Vec2::new(a1.cos() * r, a1.sin() * r),
                        half_width: rw * 0.5,
                        kind: RoadKind::Ring,
                    });
                }
            }
            let n_rad = 8usize;
            let inner_r = (site.hero_landmark.podium_radius_m + 3.0).max(34.0);
            let outer_r = half - 12.0;
            for k in 0..n_rad {
                let ang = k as f32 * TAU / n_rad as f32;
                let dir = Vec2::new(ang.cos(), ang.sin());
                let rw = if k % 2 == 0 {
                    site.arterial_width_m * 0.78
                } else {
                    site.secondary_width_m
                };
                segs.push(RoadSeg {
                    a: dir * inner_r,
                    b: dir * outer_r,
                    half_width: rw * 0.5,
                    kind: RoadKind::Radial,
                });
            }
            // Narrow radial service alleys between the grand avenues.
            let alley_hw = site.alley_width_m.max(3.4) * 0.5;
            for k in 0..n_rad {
                let ang = (k as f32 + 0.5) * TAU / n_rad as f32;
                let dir = Vec2::new(ang.cos(), ang.sin());
                segs.push(RoadSeg {
                    a: dir * (inner_r + 26.0),
                    b: dir * (outer_r - 4.0),
                    half_width: alley_hw,
                    kind: RoadKind::Alley,
                });
            }
        }
    }
    RoadNetwork { segs, grid_xs, grid_zs, ring_radii, grid_meta }
}

struct Block {
    x0: f32,
    x1: f32,
    z0: f32,
    z1: f32,
    left: bool,
    right: bool,
    bottom: bool,
    top: bool,
    /// For blocks with two opposite road fronts: true = rows face ±Z, alley runs along X.
    use_z_rows: bool,
}

fn free_intervals(lines: &[(f32, f32)], limit: f32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let mut start = -limit;
    for &(center, corr) in lines {
        let lo = center - corr;
        let hi = center + corr;
        if lo > start + 3.0 {
            out.push((start, lo));
        }
        start = start.max(hi);
    }
    if limit > start + 3.0 {
        out.push((start, limit));
    }
    out
}

fn near_line(lines: &[(f32, f32)], value: f32) -> bool {
    lines.iter().any(|&(p, c)| (p + c - value).abs() < 0.02 || (p - c - value).abs() < 0.02)
}

/// Computes the wall-to-wall grid blocks and carves a narrow paved alley through each full block.
fn grid_blocks_with_alleys(site: &SiteBlueprint, net: &mut RoadNetwork) -> Vec<Block> {
    let half = site.extent_m * 0.5;
    let limit = half - 8.5;
    let xs = free_intervals(&net.grid_xs, limit);
    let zs = free_intervals(&net.grid_zs, limit);
    let alley_w = site.alley_width_m.clamp(3.4, 4.6);
    let mut blocks = Vec::new();
    for (ix, &(x0, x1)) in xs.iter().enumerate() {
        for (iz, &(z0, z1)) in zs.iter().enumerate() {
            let left = near_line(&net.grid_xs, x0) && x0 > -limit + 0.5;
            let right = near_line(&net.grid_xs, x1) && x1 < limit - 0.5;
            let bottom = near_line(&net.grid_zs, z0) && z0 > -limit + 0.5;
            let top = near_line(&net.grid_zs, z1) && z1 < limit - 0.5;
            let has_z_pair = bottom && top;
            let has_x_pair = left && right;
            let is_art = |v: f32| -> bool {
                net.grid_meta.iter().any(|&(p, c, a)| {
                    a && ((p + c - v).abs() < 0.03 || (p - c - v).abs() < 0.03)
                })
            };
            let x_art_both = left && right && is_art(x0) && is_art(x1);
            let z_art_both = bottom && top && is_art(z0) && is_art(z1);
            let x_art_any = (left && is_art(x0)) || (right && is_art(x1));
            let z_art_any = (bottom && is_art(z0)) || (top && is_art(z1));
            let use_z_rows = if has_z_pair && has_x_pair {
                if x_art_both && !z_art_both {
                    false
                } else if z_art_both && !x_art_both {
                    true
                } else if x_art_any != z_art_any {
                    z_art_any
                } else {
                    (ix + iz) % 2 == 0
                }
            } else {
                has_z_pair
            };
            let b = Block { x0, x1, z0, z1, left, right, bottom, top, use_z_rows };
            // Carve one narrow mid-block alley when the block has two opposite street frontages.
            if has_z_pair || has_x_pair {
                if use_z_rows {
                    let zc = (z0 + z1) * 0.5;
                    net.segs.push(RoadSeg {
                        a: Vec2::new(x0, zc),
                        b: Vec2::new(x1, zc),
                        half_width: alley_w * 0.5,
                        kind: RoadKind::Alley,
                    });
                } else {
                    let xc = (x0 + x1) * 0.5;
                    net.segs.push(RoadSeg {
                        a: Vec2::new(xc, z0),
                        b: Vec2::new(xc, z1),
                        half_width: alley_w * 0.5,
                        kind: RoadKind::Alley,
                    });
                }
            }
            blocks.push(b);
        }
    }
    blocks
}

#[derive(Clone)]
enum RowShape {
    Line { p0: Vec2, along: Vec2 },
    Arc { r: f32, a0: f32, a1: f32 },
    /// Arc around an arbitrary plaza centre; buildings face inward toward the plaza.
    PlazaArc { center: Vec2, r: f32, a0: f32, a1: f32 },
}

#[derive(Clone)]
struct BuildRow {
    shape: RowShape,
    radial_out: bool,
    inward: Vec2,
    yaw: f32,
    len: f32,
    max_depth: f32,
    carved: Vec<(f32, f32)>,
}

#[derive(Clone, Copy)]
struct RowView {
    fc: Vec2,
    inward: Vec2,
    yaw: f32,
}

impl BuildRow {
    fn at(&self, s: f32) -> RowView {
        match self.shape {
            RowShape::Line { p0, along } => RowView {
                fc: p0 + along * s,
                inward: self.inward,
                yaw: self.yaw,
            },
            RowShape::Arc { r, a0, a1 } => {
                let ang = (a0 + s / r.max(0.1)).min(a1);
                let (sn, cs) = ang.sin_cos();
                let radial = Vec2::new(cs, sn);
                let front_normal = if self.radial_out { radial } else { -radial };
                let inward = -front_normal;
                RowView {
                    fc: radial * r,
                    inward,
                    yaw: front_normal.x.atan2(front_normal.y),
                }
            }
            RowShape::PlazaArc { center, r, a0, a1 } => {
                let ang = (a0 + s / r.max(0.1)).min(a1);
                let (sn, cs) = ang.sin_cos();
                let radial = Vec2::new(cs, sn);
                let front_normal = -radial;
                let inward = radial;
                RowView {
                    fc: center + radial * r,
                    inward,
                    yaw: front_normal.x.atan2(front_normal.y),
                }
            }
        }
    }

    /// Fraction of the front width available at full depth (arc rows curving toward the centre).
    fn narrow_factor(&self, depth: f32) -> f32 {
        match self.shape {
            RowShape::Line { .. } => 1.0,
            RowShape::Arc { r, .. } => {
                if self.radial_out {
                    ((r - depth * 0.92).max(1.0) / r.max(1.0)).clamp(0.35, 1.0)
                } else {
                    1.0
                }
            }
            RowShape::PlazaArc { .. } => 1.0,
        }
    }

    fn carve(&mut self, a: f32, b: f32) {
        let a = a.clamp(0.0, self.len);
        let b = b.clamp(0.0, self.len);
        if b > a {
            self.carved.push((a, b));
            self.carved.sort_by(|x, y| x.0.total_cmp(&y.0));
        }
    }

    fn free_intervals(&self) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        let mut cursor = 0.0f32;
        for &(a, b) in &self.carved {
            if a > cursor + 0.5 {
                out.push((cursor, a));
            }
            cursor = cursor.max(b);
        }
        if self.len > cursor + 0.5 {
            out.push((cursor, self.len));
        }
        out
    }

    fn is_free(&self, a: f32, b: f32) -> bool {
        if a < 0.0 || b > self.len {
            return false;
        }
        self.carved.iter().all(|&(c0, c1)| b <= c0 + 1e-3 || a >= c1 - 1e-3)
    }
}

/// Shrinks a row's usable depth so it stops short of cliffs / steep terrain bands.
fn terrain_limited_depth(
    shape: &RowShape,
    radial_out: bool,
    inward: Vec2,
    yaw: f32,
    len: f32,
    desired: f32,
    height: &dyn Fn(f32, f32) -> f32,
) -> f32 {
    let row = BuildRow {
        shape: shape.clone(),
        radial_out,
        inward,
        yaw,
        len,
        max_depth: desired,
        carved: Vec::new(),
    };
    let samples = 13usize;
    let mut min_d = desired;
    for i in 0..samples {
        let s = len * (i as f32 + 0.5) / samples as f32;
        let v = row.at(s);
        let h0 = height(v.fc.x, v.fc.y);
        let mut last_ok = 0.0f32;
        let mut d = 0.7f32;
        while d <= desired {
            let p = v.fc + v.inward * d;
            let h = height(p.x, p.y);
            if (h - h0).abs() > 1.9 + d * 0.20 {
                break;
            }
            last_ok = d;
            d += 0.45;
        }
        min_d = min_d.min(last_ok);
    }
    min_d.max(0.0)
}

#[allow(clippy::too_many_arguments)]
fn push_line_row(
    rows: &mut Vec<BuildRow>,
    p0: Vec2,
    along: Vec2,
    len: f32,
    front_normal: Vec2,
    inward: Vec2,
    desired_depth: f32,
    height: &dyn Fn(f32, f32) -> f32,
) {
    if len < 3.0 || desired_depth < 2.0 {
        return;
    }
    let yaw = front_normal.x.atan2(front_normal.y);
    let shape = RowShape::Line { p0, along };
    let md = terrain_limited_depth(&shape, false, inward, yaw, len, desired_depth, height);
    if md < 4.2 {
        return;
    }
    rows.push(BuildRow {
        shape,
        radial_out: false,
        inward,
        yaw,
        len,
        max_depth: md,
        carved: Vec::new(),
    });
}

fn build_grid_rows(
    site: &SiteBlueprint,
    blocks: &[Block],
    height: &dyn Fn(f32, f32) -> f32,
) -> Vec<BuildRow> {
    let alley_w = site.alley_width_m.clamp(3.4, 4.6);
    let mut rows = Vec::new();
    for b in blocks {
        let has_z_pair = b.bottom && b.top;
        let has_x_pair = b.left && b.right;
        if has_z_pair || has_x_pair {
            if b.use_z_rows {
                let depth = ((b.z1 - b.z0) - alley_w) * 0.5 - 0.48;
                if depth > 4.2 {
                    push_line_row(
                        &mut rows,
                        Vec2::new(b.x0, b.z0),
                        Vec2::new(1.0, 0.0),
                        b.x1 - b.x0,
                        Vec2::new(0.0, -1.0),
                        Vec2::new(0.0, 1.0),
                        depth,
                        height,
                    );
                    push_line_row(
                        &mut rows,
                        Vec2::new(b.x0, b.z1),
                        Vec2::new(1.0, 0.0),
                        b.x1 - b.x0,
                        Vec2::new(0.0, 1.0),
                        Vec2::new(0.0, -1.0),
                        depth,
                        height,
                    );
                }
            } else {
                let depth = ((b.x1 - b.x0) - alley_w) * 0.5 - 0.48;
                if depth > 4.2 {
                    push_line_row(
                        &mut rows,
                        Vec2::new(b.x0, b.z0),
                        Vec2::new(0.0, 1.0),
                        b.z1 - b.z0,
                        Vec2::new(-1.0, 0.0),
                        Vec2::new(1.0, 0.0),
                        depth,
                        height,
                    );
                    push_line_row(
                        &mut rows,
                        Vec2::new(b.x1, b.z0),
                        Vec2::new(0.0, 1.0),
                        b.z1 - b.z0,
                        Vec2::new(1.0, 0.0),
                        Vec2::new(-1.0, 0.0),
                        depth,
                        height,
                    );
                }
            }
        } else {
            // Edge / corner blocks: rows face each road-bearing side.
            let w = b.x1 - b.x0;
            let d = b.z1 - b.z0;
            if b.bottom {
                push_line_row(
                    &mut rows,
                    Vec2::new(b.x0, b.z0),
                    Vec2::new(1.0, 0.0),
                    w,
                    Vec2::new(0.0, -1.0),
                    Vec2::new(0.0, 1.0),
                    (d - 0.5).min(22.0),
                    height,
                );
            }
            if b.top {
                push_line_row(
                    &mut rows,
                    Vec2::new(b.x0, b.z1),
                    Vec2::new(1.0, 0.0),
                    w,
                    Vec2::new(0.0, 1.0),
                    Vec2::new(0.0, -1.0),
                    (d - 0.5).min(22.0),
                    height,
                );
            }
            if b.left {
                push_line_row(
                    &mut rows,
                    Vec2::new(b.x0, b.z0),
                    Vec2::new(0.0, 1.0),
                    d,
                    Vec2::new(-1.0, 0.0),
                    Vec2::new(1.0, 0.0),
                    (w - 0.5).min(22.0),
                    height,
                );
            }
            if b.right {
                push_line_row(
                    &mut rows,
                    Vec2::new(b.x1, b.z0),
                    Vec2::new(0.0, 1.0),
                    d,
                    Vec2::new(1.0, 0.0),
                    Vec2::new(-1.0, 0.0),
                    (w - 0.5).min(22.0),
                    height,
                );
            }
        }
    }
    rows
}

fn free_arc_intervals(
    net: &RoadNetwork,
    r_front: f32,
    r_narrow: f32,
    sidewalk_w: f32,
) -> Vec<(f32, f32)> {
    let mut blocked: Vec<(f32, f32)> = Vec::new();
    let _ = r_narrow;
    let r_ref = r_front.max(4.0);
    for seg in &net.segs {
        if seg.kind != RoadKind::Radial && seg.kind != RoadKind::Alley {
            continue;
        }
        let dir = seg.b - seg.a;
        if dir.length() < 1.0 {
            continue;
        }
        let ang = seg.a.y.atan2(seg.a.x);
        let sw = if seg.kind == RoadKind::Alley { 0.0 } else { sidewalk_w };
        let corr = seg.half_width + sw + 0.16;
        // Buildings are ~10 m deep: use the inner corner radius of an inward-facing row so the
        // flush street wall slides right up to the sidewalk without clipping the radial corridor.
        let r_corner = if r_narrow < r_front - 1.0 {
            (r_front - 11.0).max(r_front * 0.55)
        } else {
            r_ref
        };
        let half = (corr / r_corner).min(PI * 0.45);
        let mut lo = (ang - half).rem_euclid(TAU);
        let hi = lo + 2.0 * half;
        if hi <= TAU {
            blocked.push((lo, hi));
        } else {
            blocked.push((lo, TAU));
            blocked.push((0.0, hi - TAU));
            lo = 0.0;
            let _ = lo;
        }
    }
    blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (lo, hi) in blocked {
        if let Some(last) = merged.last_mut() {
            if lo <= last.1 + 1e-4 {
                last.1 = last.1.max(hi);
                continue;
            }
        }
        merged.push((lo, hi));
    }
    let mut free = Vec::new();
    let mut cursor = 0.0f32;
    for (lo, hi) in merged {
        if lo > cursor + 1e-4 {
            free.push((cursor, lo));
        }
        cursor = cursor.max(hi);
    }
    if TAU > cursor + 1e-4 {
        free.push((cursor, TAU));
    }
    free
}

fn build_polar_rows(
    site: &SiteBlueprint,
    net: &RoadNetwork,
    height: &dyn Fn(f32, f32) -> f32,
) -> Vec<BuildRow> {
    let half = site.extent_m * 0.5;
    let sw = site.sidewalk_width_m;
    let mut corridors: Vec<(f32, f32)> = Vec::new();
    for (idx, &r) in net.ring_radii.iter().enumerate() {
        let rw = if idx == 1 {
            site.arterial_width_m
        } else {
            site.secondary_width_m
        };
        corridors.push((r - rw * 0.5 - sw, r + rw * 0.5 + sw));
    }
    corridors.sort_by(|a, b| a.0.total_cmp(&b.0));
    let inner_limit = (site.hero_landmark.podium_radius_m + 1.0).max(30.0);
    let outer_limit = half - 10.0;
    let alley_w = site.alley_width_m.clamp(3.4, 4.6);
    let mut gaps: Vec<(f32, f32, bool, bool)> = Vec::new();
    let mut cursor = inner_limit;
    let mut has_low_road = false;
    for &(c0, c1) in &corridors {
        if c0 > cursor + 3.0 {
            gaps.push((cursor, c0, has_low_road, true));
        }
        cursor = cursor.max(c1);
        has_low_road = true;
    }
    if outer_limit > cursor + 3.0 {
        gaps.push((cursor, outer_limit, has_low_road, false));
    }
    let mut rows = Vec::new();
    for (lo, hi, road_low, road_high) in gaps {
        let width = hi - lo;
        if width < 4.0 {
            continue;
        }
        let mut add_arc_rows = |r_front: f32,
                                radial_out: bool,
                                desired_depth: f32,
                                rows: &mut Vec<BuildRow>| {
            let shape_full = RowShape::Arc { r: r_front, a0: 0.0, a1: TAU };
            let len_full = r_front * TAU;
            let fnorm = if radial_out {
                Vec2::new(0.0, 1.0)
            } else {
                Vec2::new(0.0, -1.0)
            };
            let inward = -fnorm;
            let md = terrain_limited_depth(
                &shape_full,
                radial_out,
                inward,
                0.0,
                len_full,
                desired_depth,
                height,
            );
            if md < 4.0 {
                return;
            }
            let r_narrow = if radial_out {
                (r_front - md).max(r_front * 0.35)
            } else {
                r_front
            };
            for (a0, a1) in free_arc_intervals(net, r_front, r_narrow, sw) {
                let arc_len = r_front * (a1 - a0);
                if arc_len < 4.5 {
                    continue;
                }
                rows.push(BuildRow {
                    shape: RowShape::Arc { r: r_front, a0, a1 },
                    radial_out,
                    inward: Vec2::ZERO,
                    yaw: 0.0,
                    len: arc_len,
                    max_depth: md,
                    carved: Vec::new(),
                });
            }
        };
        if road_low && road_high {
            let depth_pair = (width - alley_w) * 0.5 - 0.30;
            if depth_pair >= 4.2 {
                add_arc_rows(lo, false, depth_pair, &mut rows);
                add_arc_rows(hi, true, depth_pair, &mut rows);
            } else {
                // Narrow band between two ring streets: one row faces the outer/inner street.
                add_arc_rows(lo, false, (width - 0.35).max(4.2).min(14.0), &mut rows);
            }
        } else if road_low {
            add_arc_rows(lo, false, (width - 0.35).min(22.0), &mut rows);
        } else if road_high {
            add_arc_rows(hi, true, (width - 0.35).min(22.0), &mut rows);
        }
        let _ = outer_limit;
    }
    rows
}

fn district_for(site: &SiteBlueprint, frac: f32) -> Option<usize> {
    let frac = frac.clamp(0.0, 1.0);
    for (i, d) in site.districts.iter().enumerate() {
        if frac >= d.radial_range[0] && frac <= d.radial_range[1] {
            return Some(i);
        }
    }
    if site.districts.is_empty() {
        None
    } else {
        Some(site.districts.len() - 1)
    }
}


// ================================================================================================
// Terrain-conforming street / plaza / wall mesh builders
// ================================================================================================

fn push_terrain_quad(mesh: &mut MeshData, p: [Vec3; 4]) {
    let mut n = (p[1] - p[0]).cross(p[2] - p[0]);
    if n.length_squared() < 1e-12 {
        return;
    }
    if n.y < 0.0 {
        n = -n;
    }
    push_quad(mesh, p, n.normalize());
}

fn build_road_network_meshes(
    site: &SiteBlueprint,
    net: &RoadNetwork,
    height: &dyn Fn(f32, f32) -> f32,
    unique: &mut Vec<(MatSlot, MeshData)>,
    colliders: &mut Vec<ColliderBox>,
    waypoints: &mut Vec<WalkWaypoint>,
) {
    let modern = matches!(site.topology, StreetTopology::GridWithDiagonals | StreetTopology::MultiLevelBoulevard)
        || site.street_furniture.overhead_cables
        || site.street_furniture.neon_pylons;
    let mut road_rm = SlotMeshes::new();
    let mut side_rm = SlotMeshes::new();
    let mut mark_rm = SlotMeshes::new();
    let mut center_rm = SlotMeshes::new();
    let road_slot = site.road_mat;
    let side_slot = site.sidewalk_mat;
    let edge_slot = site.plaza_mat;
    let lane_slot = site.lane_mark_mat;
    let center_slot = site.center_mark_mat;
    let sidewalk_w = site.sidewalk_width_m.max(1.4);
    let curb_h = site.curb_height_m.clamp(0.06, 0.30);

    let mut push_mark_rect = |rm: &mut SlotMeshes, slot: MatSlot, center: Vec2, dir: Vec2, side: Vec2, half_along: f32, half_across: f32, lift: f32| {
        let a = center - dir * half_along - side * half_across;
        let b = center + dir * half_along - side * half_across;
        let c = center + dir * half_along + side * half_across;
        let d = center - dir * half_along + side * half_across;
        let y = |p: Vec2| height(p.x, p.y) + lift;
        push_terrain_quad(
            rm.role(slot),
            [
                Vec3::new(a.x, y(a), a.y),
                Vec3::new(b.x, y(b), b.y),
                Vec3::new(c.x, y(c), c.y),
                Vec3::new(d.x, y(d), d.y),
            ],
        );
    };

    for seg in &net.segs {
        let d = seg.b - seg.a;
        let len = d.length();
        if len < 0.5 {
            continue;
        }
        let dir = d / len;
        let side = Vec2::new(-dir.y, dir.x);
        let hw = seg.half_width;
        let sw = if seg.kind == RoadKind::Alley { 0.0 } else { sidewalk_w };
        let n_sub = ((len / 4.4).ceil() as usize).max(1);
        let mut prev: Option<[(Vec3, Vec3, Vec3, Vec3); 4]> = None;
        for i in 0..=n_sub {
            let t = i as f32 / n_sub as f32;
            let c = seg.a + d * t;
            let l = c - side * hw;
            let r = c + side * hw;
            let li = c - side * (hw + sw);
            let ri = c + side * (hw + sw);
            let yl = height(l.x, l.y) + 0.035;
            let yr = height(r.x, r.y) + 0.035;
            let yc = height(c.x, c.y) + 0.055;
            let yli = height(li.x, li.y) + curb_h + 0.02;
            let ylo = height(li.x, li.y) + curb_h;
            let yro = height(ri.x, ri.y) + curb_h;
            let cur = [
                (Vec3::new(l.x, yl, l.y), Vec3::new(c.x, yc, c.y), Vec3::new(r.x, yr, r.y), Vec3::new(r.x, yr, r.y)),
                (Vec3::new(li.x, yli, li.y), Vec3::new(l.x, yl + curb_h, l.y), Vec3::new(l.x, yl, l.y), Vec3::new(li.x, ylo - 0.30, li.y)),
                (Vec3::new(r.x, yr + curb_h, r.y), Vec3::new(r.x, yr, r.y), Vec3::new(ri.x, yro, ri.y), Vec3::new(ri.x, yro - 0.30, ri.y)),
                (Vec3::new(li.x, height(li.x, li.y) + 0.02, li.y), Vec3::new(l.x, yl + curb_h + 0.025, l.y), Vec3::new(r.x, yr + curb_h + 0.025, r.y), Vec3::new(ri.x, height(ri.x, ri.y) + 0.02, ri.y)),
            ];
            if let Some(p) = prev {
                push_terrain_quad(road_rm.role(road_slot), [p[0].0, cur[0].0, cur[0].1, p[0].1]);
                push_terrain_quad(road_rm.role(road_slot), [p[0].1, cur[0].1, cur[0].2, p[0].2]);
                if sw > 0.02 {
                    // Raised sidewalks with outward-facing curb faces and outer skirts.
                    let side3 = Vec3::new(side.x, 0.0, side.y);
                    push_terrain_quad(side_rm.role(side_slot), [p[1].0, cur[1].0, cur[1].1, p[1].1]);
                    push_quad(side_rm.role(side_slot), [p[1].1, cur[1].1, cur[1].2, p[1].2], side3);
                    push_quad(side_rm.role(side_slot), [p[1].0, p[1].3, cur[1].3, cur[1].0], -side3);
                    push_terrain_quad(side_rm.role(side_slot), [p[2].0, cur[2].0, cur[2].2, p[2].2]);
                    push_quad(side_rm.role(side_slot), [p[2].0, cur[2].0, cur[2].1, p[2].1], -side3);
                    push_quad(side_rm.role(side_slot), [p[2].2, p[2].3, cur[2].3, cur[2].2], side3);
                    // Chamfer strip along the curb lip.
                    let ch = 0.07f32;
                    let l0 = c - side * (hw - 0.16);
                    let l1 = c - side * hw;
                    let r0 = c + side * hw;
                    let r1 = c + side * (hw + 0.16);
                    let y_l0 = height(l0.x, l0.y) + 0.075;
                    let y_r1 = height(r1.x, r1.y) + curb_h;
                    let _ = (l1, r0, y_l0, y_r1, ch);
                }
            }
            prev = Some(cur);
        }

        // Colliders: road strips + both sidewalks chunked at ~6 m.
        let n_chunks = ((len / 6.0).ceil() as usize).max(1);
        for ci in 0..n_chunks {
            let t0 = ci as f32 / n_chunks as f32;
            let t1 = (ci + 1) as f32 / n_chunks as f32;
            let a = seg.a + d * t0;
            let b = seg.a + d * t1;
            let mid = (a + b) * 0.5;
            let seg_len = (b - a).length();
            let yaw = (-dir.y).atan2(dir.x);
            // Ground-hugging slab collider: capped at the lowest terrain height across the chunk so
            // steep ramp roads never produce protruding box lips (terrain heightfield / stairs carry
            // the walkable slope).
            let h_a = height(a.x, a.y);
            let h_b = height(b.x, b.y);
            let h_m = height(mid.x, mid.y);
            let h_road = h_a.min(h_b).min(h_m) + 0.035;
            let half_len = seg_len * 0.5 + 0.06;
            colliders.push(ColliderBox::new(
                Vec3::new(mid.x, h_road - 0.20, mid.y),
                Vec3::new(half_len, 0.20, hw),
                yaw,
            ));
            if sw > 0.02 {
                for sgn in [-1.0f32, 1.0] {
                    let off = hw + sw * 0.5;
                    let c = mid + side * (sgn * off);
                    let ca = a + side * (sgn * off);
                    let cb = b + side * (sgn * off);
                    let h = height(c.x, c.y)
                        .min(height(ca.x, ca.y))
                        .min(height(cb.x, cb.y))
                        + curb_h;
                    colliders.push(ColliderBox::new(
                        Vec3::new(c.x, h - 0.10, c.y),
                        Vec3::new(half_len, 0.10, sw * 0.5),
                        yaw,
                    ));
                }
            }
        }

        // Crisp road paint: yellow double centreline on arterials, dashed white lane lines.
        if modern && seg.kind != RoadKind::Diagonal && seg.kind != RoadKind::Alley {
            let inset = 5.5f32;
            if len > inset * 2.0 + 3.0 {
                // White dashed lane separators at ±hw*0.47 (arterials) or dashed centreline (secondary).
                let dash_len = if seg.kind == RoadKind::Arterial { 2.8 } else { 2.2 };
                let gap = if seg.kind == RoadKind::Arterial { 3.0 } else { 3.4 };
                let lane_offsets: &[f32] = if seg.kind == RoadKind::Arterial {
                    &[-hw * 0.47, hw * 0.47]
                } else {
                    &[0.0]
                };
                let mut s = inset;
                while s + dash_len < len - inset {
                    let p0 = seg.a + dir * s;
                    let p1 = seg.a + dir * (s + dash_len);
                    let cm = (p0 + p1) * 0.5;
                    for &off in lane_offsets {
                        push_mark_rect(&mut mark_rm, lane_slot, cm + side * off, dir, side, (p1 - p0).length() * 0.5, 0.085, 0.082);
                    }
                    s += dash_len + gap;
                }
                if seg.kind == RoadKind::Arterial {
                    // Solid double yellow centreline along the median.
                    let mut s = inset;
                    while s < len - inset {
                        let e = (s + 8.0).min(len - inset);
                        let p0 = seg.a + dir * s;
                        let p1 = seg.a + dir * e;
                        let cm = (p0 + p1) * 0.5;
                        for off in [-0.17f32, 0.17] {
                            push_mark_rect(&mut center_rm, center_slot, cm + side * off, dir, side, (p1 - p0).length() * 0.5, 0.075, 0.084);
                        }
                        s = e + 0.4;
                    }
                } else {
                    // Short yellow no-parking curb ticks on secondary streets.
                    let mut s = inset + 4.0;
                    while s < len - inset - 2.0 {
                        let p0 = seg.a + dir * s;
                        let cm = p0 + side * (hw - 0.55);
                        push_mark_rect(&mut center_rm, center_slot, cm, dir, side, 0.55, 0.06, 0.083);
                        s += 9.5;
                    }
                }
            }
        } else if !modern && seg.kind != RoadKind::Alley {
            // Central flagstone drainage band for the old-town cobbled roads.
            let mut s = 0.0f32;
            while s + 4.0 < len {
                let p0 = seg.a + dir * s;
                let p1 = seg.a + dir * (s + 4.0);
                let cm = (p0 + p1) * 0.5;
                push_mark_rect(&mut mark_rm, edge_slot, cm, dir, side, 2.0, 0.28, 0.060);
                s += 4.4;
            }
        }

        // Waypoints along the road + sidewalk (and alleys).
        let wp_step = if seg.kind == RoadKind::Arterial {
            34.0
        } else if seg.kind == RoadKind::Alley {
            30.0
        } else {
            42.0
        };
        let n_wp = ((len / wp_step).floor() as usize).max(1);
        for i in 0..=n_wp.min(6) {
            let t = ((i as f32 + 0.5) / (n_wp.min(6) as f32 + 0.0001)).clamp(0.05, 0.95);
            let c = seg.a + d * t;
            let frac = (c.length() / (site.extent_m * 0.5)).min(1.0);
            let district = district_for(site, frac).unwrap_or(0) as u8;
            let yaw = (-dir.y).atan2(dir.x);
            let kind = if seg.kind == RoadKind::Alley || seg.half_width <= 2.3 {
                WaypointKind::Alley
            } else {
                WaypointKind::Street
            };
            let lateral = if modern && kind == WaypointKind::Street {
                side * (hw * 0.26)
            } else {
                Vec2::ZERO
            };
            let p = c + lateral;
            let y = height(p.x, p.y) + 0.058;
            waypoints.push(WalkWaypoint {
                name: format!("street_{:?}_{}", seg.kind, waypoints.len()),
                kind,
                district,
                position: Vec3::new(p.x, y, p.y),
                pos: Vec3::new(p.x, y, p.y),
                yaw,
            });
            if i % 2 == 0 && sw > 0.02 {
                let sp = c + side * (hw + sw * 0.55) * if i % 4 == 0 { 1.0 } else { -1.0 };
                let sy = height(sp.x, sp.y) + curb_h + 0.02;
                waypoints.push(WalkWaypoint {
                    name: format!("sidewalk_{}", waypoints.len()),
                    kind: WaypointKind::Sidewalk,
                    district,
                    position: Vec3::new(sp.x, sy, sp.y),
                    pos: Vec3::new(sp.x, sy, sp.y),
                    yaw,
                });
            }
        }
    }

    // Zebra crosswalks at every modern grid intersection.
    if modern && !net.grid_xs.is_empty() {
        let mut half_w_x = |gx: f32, gz: f32| -> (f32, f32) {
            let mut wx = 0.0f32;
            let mut wz = 0.0f32;
            for s in &net.segs {
                if s.kind == RoadKind::Diagonal || s.kind == RoadKind::Alley {
                    continue;
                }
                if (s.a.x - gx).abs() < 2.0 && (s.b.x - gx).abs() < 2.0 && (s.a.y - gz).abs() < (s.b.y - gz).abs() {
                    // vertical line at gx
                }
                if (s.a.x - gx).abs() < 0.6 && (s.b.x - gx).abs() < 0.6 {
                    wx = wx.max(s.half_width);
                }
                if (s.a.y - gz).abs() < 0.6 && (s.b.y - gz).abs() < 0.6 {
                    wz = wz.max(s.half_width);
                }
            }
            (wx, wz)
        };
        for &(gx, _) in &net.grid_xs {
            for &(gz, _) in &net.grid_zs {
                let (wx, wz) = half_w_x(gx, gz);
                if wx <= 0.0 || wz <= 0.0 {
                    continue;
                }
                // Cross the N/S approaches (vertical road) on the north and south sides of the junction.
                for sign in [-1.0f32, 1.0] {
                    let zc = gz + sign * (wz + 1.55);
                    let n_bars = ((wx * 2.0 - 0.7) / 0.92).floor().max(2.0) as i32;
                    for b in 0..n_bars {
                        let x = gx - wx + 0.55 + (wx * 2.0 - 1.1) * b as f32 / (n_bars - 1).max(1) as f32;
                        push_mark_rect(&mut mark_rm, lane_slot, Vec2::new(x, zc), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0), 1.05, 0.20, 0.085);
                    }
                    // Cross the E/W approaches (horizontal road) on the east and west sides.
                    let xc = gx + sign * (wx + 1.55);
                    let n_bars_h = ((wz * 2.0 - 0.7) / 0.92).floor().max(2.0) as i32;
                    for b in 0..n_bars_h {
                        let z = gz - wz + 0.55 + (wz * 2.0 - 1.1) * b as f32 / (n_bars_h - 1).max(1) as f32;
                        push_mark_rect(&mut mark_rm, lane_slot, Vec2::new(xc, z), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), 1.05, 0.20, 0.085);
                    }
                }
            }
        }
    }

    push_unique_slot_meshes(unique, road_rm);
    push_unique_slot_meshes(unique, side_rm);
    push_unique_slot_meshes(unique, mark_rm);
    push_unique_slot_meshes(unique, center_rm);
}

// ================================================================================================
// Plaza construction
// ================================================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlazaKind {
    Landmark,
    Fountain,
    Market,
}

struct Plaza {
    center: Vec2,
    radius: f32,
    kind: PlazaKind,
    market: bool,
}

fn build_plaza(
    site: &SiteBlueprint,
    plaza: &Plaza,
    height: &dyn Fn(f32, f32) -> f32,
    whole: &dyn Fn(f32, f32) -> f32,
    unique: &mut Vec<(MatSlot, MeshData)>,
    colliders: &mut Vec<ColliderBox>,
    waypoints: &mut Vec<WalkWaypoint>,
) {
    let c = plaza.center;
    let r = plaza.radius.max(4.0);
    let floor_y = height(c.x, c.y) + 0.085;
    let mut rm = SlotMeshes::new();
    let plaza_slot = site.plaza_mat;
    let trim_slot = site.sidewalk_mat;
    let segs = 40usize;
    let rings = 6usize;
    for ri in 0..rings {
        let rr = r * (ri + 1) as f32 / rings as f32;
        let r_prev = r * ri as f32 / rings as f32;
        for s in 0..segs {
            let a0 = TAU * s as f32 / segs as f32;
            let a1 = TAU * (s + 1) as f32 / segs as f32;
            let y = |x: f32, z: f32| whole(x, z) + 0.085;
            let p00 = Vec3::new(c.x + a0.cos() * r_prev, 0.0, c.y + a0.sin() * r_prev);
            let p10 = Vec3::new(c.x + a1.cos() * r_prev, 0.0, c.y + a1.sin() * r_prev);
            let p11 = Vec3::new(c.x + a1.cos() * rr, 0.0, c.y + a1.sin() * rr);
            let p01 = Vec3::new(c.x + a0.cos() * rr, 0.0, c.y + a0.sin() * rr);
            let p00 = Vec3::new(p00.x, y(p00.x, p00.z), p00.z);
            let p10 = Vec3::new(p10.x, y(p10.x, p10.z), p10.z);
            let p11 = Vec3::new(p11.x, y(p11.x, p11.z), p11.z);
            let p01 = Vec3::new(p01.x, y(p01.x, p01.z), p01.z);
            let slot = if ri == rings - 1 || ri == 0 { trim_slot } else { plaza_slot };
            push_terrain_quad(rm.role(slot), [p00, p01, p11, p10]);
        }
    }
    // Central medallion and radial spokes.
    let r_med = (r * 0.20).max(1.4);
    for s in 0..segs {
        let a0 = TAU * s as f32 / segs as f32;
        let a1 = TAU * (s + 1) as f32 / segs as f32;
        let center = Vec3::new(c.x, floor_y + 0.008, c.y);
        let p0 = Vec3::new(c.x + a0.cos() * r_med, floor_y + 0.008, c.y + a0.sin() * r_med);
        let p1 = Vec3::new(c.x + a1.cos() * r_med, floor_y + 0.008, c.y + a1.sin() * r_med);
        rm.add_tri(trim_slot, [center, p0, p1], Vec3::Y);
    }
    for k in 0..8 {
        let a = TAU * k as f32 / 8.0;
        let dx = a.cos();
        let dz = a.sin();
        let nx = -dz;
        let nz = dx;
        let w = 0.12f32;
        let p0 = Vec3::new(c.x + nx * w + dx * r_med, floor_y + 0.012, c.y + nz * w + dz * r_med);
        let p1 = Vec3::new(c.x - nx * w + dx * r_med, floor_y + 0.012, c.y - nz * w + dz * r_med);
        let p2 = Vec3::new(c.x - nx * w + dx * r * 0.92, floor_y + 0.012, c.y - nz * w + dz * r * 0.92);
        let p3 = Vec3::new(c.x + nx * w + dx * r * 0.92, floor_y + 0.012, c.y + nz * w + dz * r * 0.92);
        push_terrain_quad(rm.role(trim_slot), [p0, p1, p2, p3]);
    }
    let skirt_bottom = height(c.x, c.y) - 1.6;
    for s in 0..segs {
        let a0 = TAU * s as f32 / segs as f32;
        let a1 = TAU * (s + 1) as f32 / segs as f32;
        let p0 = Vec3::new(c.x + a0.cos() * r, floor_y, c.y + a0.sin() * r);
        let p1 = Vec3::new(c.x + a1.cos() * r, floor_y, c.y + a1.sin() * r);
        let b0 = Vec3::new(p0.x, skirt_bottom, p0.z);
        let b1 = Vec3::new(p1.x, skirt_bottom, p1.z);
        let n = Vec3::new(a0.cos(), 0.0, a0.sin());
        rm.add_quad(trim_slot, [p0, b0, b1, p1], n);
    }
    push_unique_slot_meshes(unique, rm);

    let strips: [(f32, f32, f32); 5] = [
        (0.0, 0.32, 0.94),
        (0.57, 0.25, 0.80),
        (-0.57, 0.25, 0.80),
        (0.91, 0.10, 0.40),
        (-0.91, 0.10, 0.40),
    ];
    for (zoff, hz, hx) in strips {
        colliders.push(ColliderBox::new(
            Vec3::new(c.x, floor_y - 0.12, c.y + zoff * r),
            Vec3::new(hx * r, 0.12, hz * r),
            0.0,
        ));
    }
    let frac = (c.length() / (site.extent_m * 0.5)).min(1.0);
    let district = district_for(site, frac).unwrap_or(0) as u8;
    let cw_r = (r * 0.34).max(1.8);
    let cw = Vec3::new(c.x + cw_r, floor_y + 0.02, c.y);
    waypoints.push(WalkWaypoint {
        name: format!("plaza_{:?}_center", plaza.kind),
        kind: WaypointKind::Plaza,
        district,
        position: cw,
        pos: cw,
        yaw: 0.0,
    });
    for k in 0..8 {
        let a = TAU * k as f32 / 8.0;
        let rr = r * 0.46;
        let p = Vec3::new(c.x + a.cos() * rr, floor_y + 0.02, c.y + a.sin() * rr);
        waypoints.push(WalkWaypoint {
            name: format!("plaza_ring_{k}"),
            kind: WaypointKind::Plaza,
            district,
            position: p,
            pos: p,
            yaw: 0.0,
        });
    }
}

// ================================================================================================
// Main entry point
// ================================================================================================

/// Synthesize a full site purely from its data blueprint and a terrain height query.
pub fn synthesize_city(
    site: &SiteBlueprint,
    height_fn: impl Fn(f32, f32) -> f32,
) -> SynthesizedCity {
    let height = |x: f32, z: f32| height_fn(x, z);
    if site.arena.is_some() {
        return synthesize_arena(site, &height);
    }
    let hash = |x: f32, z: f32| height(x, z);
    let mut kit_meshes: Vec<KitMesh> = Vec::new();
    let mut instances: Vec<CityInstance> = Vec::new();
    let mut unique_meshes: Vec<(MatSlot, MeshData)> = Vec::new();
    let mut hero_enterables: Vec<EnterableInterior> = Vec::new();
    let mut colliders: Vec<ColliderBox> = Vec::new();
    let mut lights: Vec<CityLight> = Vec::new();
    let mut banner_anchors: Vec<BannerAnchor> = Vec::new();
    let mut walkable_waypoints: Vec<WalkWaypoint> = Vec::new();
    let mut buildings: Vec<CityBuilding> = Vec::new();

    let creature_style_stone =
        !site.street_furniture.neon_pylons
            && (site.street_furniture.lanterns || site.street_furniture.braziers || site.street_furniture.stone_arches);
    let archetype_kits = compile_archetype_kits(site, &mut kit_meshes);
    let prop_kits = compile_prop_kits(
        &site.street_furniture,
        creature_style_stone,
        &mut kit_meshes,
    );

    let mut rng = Rng::new(site.seed ^ 0x7A11_C17E);
    let half = site.extent_m * 0.5;
    let sidewalk_w = site.sidewalk_width_m.max(1.4);
    let mut net = plan_roads(site);
    let blocks = match site.topology {
        StreetTopology::GridWithDiagonals | StreetTopology::MultiLevelBoulevard => {
            Some(grid_blocks_with_alleys(site, &mut net))
        }
        _ => None,
    };
    let corridors: Vec<Corridor> = net
        .segs
        .iter()
        .map(|s| {
            let sw = if s.kind == RoadKind::Alley { 0.0 } else { sidewalk_w };
            let pad = if s.kind == RoadKind::Alley { 0.12 } else { 0.06 };
            Corridor::from_segment(s.a, s.b, s.half_width + sw + pad)
        })
        .collect();

    // Plazas: landmark plaza + any explicit public squares from the blueprint.
    let mut plazas: Vec<Plaza> = vec![Plaza {
        center: Vec2::ZERO,
        radius: (site.hero_landmark.podium_radius_m + 1.0).max(18.0).min(half * 0.5),
        kind: PlazaKind::Landmark,
        market: false,
    }];
    for pr in &site.plazas {
        plazas.push(Plaza {
            center: Vec2::new(pr.center[0], pr.center[1]),
            radius: pr.radius_m.max(5.0),
            kind: if pr.market { PlazaKind::Market } else { PlazaKind::Fountain },
            market: pr.market,
        });
    }

    build_road_network_meshes(
        site,
        &net,
        &hash,
        &mut unique_meshes,
        &mut colliders,
        &mut walkable_waypoints,
    );
    for plaza in &plazas {
        build_plaza(
            site,
            plaza,
            &hash,
            &hash,
            &mut unique_meshes,
            &mut colliders,
            &mut walkable_waypoints,
        );
    }

    let landmark = &site.hero_landmark;
    let landmark_half = [landmark.footprint_m[0] * 0.5, landmark.footprint_m[1] * 0.5];
    let landmark_reserve = landmark
        .podium_radius_m
        .max(landmark_half[0].max(landmark_half[1]) + 4.0);
    let wall_inner_limit = half - 8.5;
    let r_limit = half - 8.2;
    let topo_is_grid = matches!(
        site.topology,
        StreetTopology::GridWithDiagonals | StreetTopology::MultiLevelBoulevard
    );

    let can_place = |pos: Vec2,
                     yaw: f32,
                     half_fp: Vec2,
                     placed: &[(Vec2, f32, Vec2)]|
     -> bool {
        if pos.length() < landmark_reserve + half_fp.length() * 0.55 {
            return false;
        }
        for p in &plazas {
            if (pos - p.center).length() < p.radius + half_fp.length() * 0.58 + 0.35 {
                return false;
            }
        }
        for c in &corridors {
            if corridor_overlap(c, pos, yaw, half_fp + Vec2::splat(0.05)) {
                return false;
            }
        }
        let corners = obb_corners(pos, yaw, half_fp);
        if topo_is_grid {
            for p in &corners {
                if p.x.abs() > wall_inner_limit || p.y.abs() > wall_inner_limit {
                    return false;
                }
            }
        } else {
            for p in &corners {
                if p.length() > r_limit {
                    return false;
                }
            }
        }
        for &(pc, pyaw, phalf) in placed {
            if obb_overlap(pos, yaw, half_fp + Vec2::splat(0.05), pc, pyaw, phalf) {
                return false;
            }
        }
        true
    };

    // ---------------- Building frontage rows (wall-to-wall blocks / terraced rings) ----------------
    let mut rows = if let Some(blocks) = &blocks {
        build_grid_rows(site, blocks, &hash)
    } else {
        build_polar_rows(site, &net, &hash)
    };
    // Explicit public squares (concentric wards): ring the square with townhouses facing inward
    // so it reads as a dense enclosed plaza rather than a gap in the urban fabric.
    if !topo_is_grid && !site.plazas.is_empty() {
        let mut plaza_rows: Vec<BuildRow> = Vec::new();
        for pr in &site.plazas {
            if pr.radius_m < 6.0 {
                continue;
            }
            let c = Vec2::new(pr.center[0], pr.center[1]);
            let r_front = pr.radius_m + 0.55;
            let shape = RowShape::PlazaArc { center: c, r: r_front, a0: 0.0, a1: TAU };
            let len = r_front * TAU;
            let md = terrain_limited_depth(
                &shape,
                false,
                Vec2::ZERO,
                0.0,
                len,
                (half - pr.radius_m - 3.0).min(10.5),
                &hash,
            );
            if md >= 4.0 {
                plaza_rows.push(BuildRow {
                    shape,
                    radial_out: false,
                    inward: Vec2::ZERO,
                    yaw: 0.0,
                    len,
                    max_depth: md.min(10.5),
                    carved: Vec::new(),
                });
            }
        }
        if !plaza_rows.is_empty() {
            let mut combined = plaza_rows;
            combined.extend(rows);
            rows = combined;
        }
    }

    // ---------------- Hero enterables (carve generous frontage slots out of the rows) ----------------
    let enterable_arches: Vec<usize> = site
        .archetypes
        .iter()
        .enumerate()
        .filter(|(_, a)| a.enterable_ground_floor)
        .map(|(i, _)| i)
        .collect();
    let mut placed_obbs: Vec<(Vec2, f32, Vec2)> = Vec::new();
    let mut hero_meta: Vec<(usize, usize, Vec2, f32, [f32; 2], u64)> = Vec::new();
    for (hi_idx, &arch_idx) in enterable_arches.iter().take(3).enumerate() {
        let kit = &archetype_kits[arch_idx];
        let hw = (kit.base_footprint[0].max(12.0)).min(18.0);
        let hd = (kit.base_footprint[1].max(8.5)).min(14.0);
        let ang = 0.85 + hi_idx as f32 * 2.15 + ((site.seed & 0xff) as f32) * 0.003;
        let rad = half * (0.40 + 0.12 * hi_idx as f32);
        let target = Vec2::new(ang.cos() * rad, ang.sin() * rad);
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|&a, &b| {
            let pa = rows[a].at(rows[a].len * 0.5).fc;
            let pb = rows[b].at(rows[b].len * 0.5).fc;
            (pa - target)
                .length_squared()
                .total_cmp(&(pb - target).length_squared())
                .then(a.cmp(&b))
        });
        'search: for ri in order {
            let row_len = rows[ri].len;
            let max_depth = rows[ri].max_depth;
            if max_depth < hd + 0.45 {
                continue;
            }
            let factor = rows[ri].narrow_factor(hd + 0.45);
            let half_span = (hw * 0.5 + 0.45) / factor.max(0.2);
            if row_len < half_span * 2.0 + 1.0 {
                continue;
            }
            let mut s_vals: Vec<f32> = Vec::new();
            let mut s = half_span;
            while s <= row_len - half_span {
                s_vals.push(s);
                s += 1.6;
            }
            let row_clone = rows[ri].clone();
            s_vals.sort_by(|&a, &b| {
                let pa = row_clone.at(a).fc;
                let pb = row_clone.at(b).fc;
                (pa - target)
                    .length_squared()
                    .total_cmp(&(pb - target).length_squared())
                    .then(a.total_cmp(&b))
            });
            for s in s_vals.into_iter().take(48) {
                if !row_clone.is_free(s - half_span, s + half_span) {
                    continue;
                }
                let v = row_clone.at(s);
                let center = v.fc + v.inward * (0.50 + hd * 0.5);
                let half_fp = Vec2::new(hw * 0.5, hd * 0.5);
                if !can_place(center, v.yaw, half_fp, &placed_obbs) {
                    continue;
                }
                // Reject cliff-edge lots with a large terrain jump across the footprint.
                let mut hmin = f32::INFINITY;
                let mut hmax = f32::NEG_INFINITY;
                for c in [
                    Vec2::new(-half_fp.x, -half_fp.y),
                    Vec2::new(half_fp.x, -half_fp.y),
                    Vec2::new(half_fp.x, half_fp.y),
                    Vec2::new(-half_fp.x, half_fp.y),
                ] {
                    let w = rotate_xz(c, v.yaw) + center;
                    let h = hash(w.x, w.y);
                    hmin = hmin.min(h);
                    hmax = hmax.max(h);
                }
                if hmax - hmin > 3.0 {
                    continue;
                }
                rows[ri].carve(s - half_span, s + half_span);
                placed_obbs.push((center, v.yaw, half_fp));
                let district = district_for(site, (center.length() / half).min(1.0)).unwrap_or(0);
                hero_meta.push((
                    arch_idx,
                    district,
                    center,
                    v.yaw,
                    [hw, hd],
                    (s * 100.0) as u64 ^ site.seed,
                ));
                break 'search;
            }
        }
    }

    // ---------------- Build hero interiors + records ----------------
    for &(arch_idx, district, pos, yaw, footprint, salt) in &hero_meta {
        let arch = &site.archetypes[arch_idx];
        let kit = &archetype_kits[arch_idx];
        let [hw, hd] = footprint;
        let wall_height = (arch.ground_facade.story_height_m * 2.05).clamp(6.8, 9.5);
        let hero = build_grammar_hero(arch, hw, hd, wall_height, arch.seed ^ salt ^ 0xC17E_0001);
        let corners_xz = [
            Vec2::new(-hw * 0.5, -hd * 0.5),
            Vec2::new(hw * 0.5, -hd * 0.5),
            Vec2::new(hw * 0.5, hd * 0.5),
            Vec2::new(-hw * 0.5, hd * 0.5),
        ];
        let mut corner_y = [0.0f32; 4];
        for (i, c) in corners_xz.iter().enumerate() {
            let w = rotate_xz(*c, yaw) + pos;
            corner_y[i] = hash(w.x, w.y);
        }
        let highest = corner_y.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let lowest = corner_y.iter().copied().fold(f32::INFINITY, f32::min);
        let base_y = highest + 0.10;
        let foundation_depth = (base_y - lowest + 0.85).max(6.2);
        let foundation_bottom = base_y - foundation_depth;
        let xf = Mat4::from_translation(Vec3::new(pos.x, base_y, pos.y)) * rot_y(yaw);
        let world_center = xf.transform_point3(Vec3::new(0.0, hero.floor_y, 0.0));
        let mut interior_meshes: BTreeMap<MatSlot, MeshData> = BTreeMap::new();
        for (slot, mesh) in &hero.meshes {
            let world_mesh = transform_mesh(mesh, &xf);
            unique_meshes.push((*slot, world_mesh));
            interior_meshes.insert(*slot, mesh.clone());
        }
        let fxf = Mat4::from_translation(Vec3::new(pos.x, base_y, pos.y))
            * rot_y(yaw)
            * Mat4::from_scale(Vec3::new(
                hw / kit.base_footprint[0].max(0.5),
                foundation_depth,
                hd / kit.base_footprint[1].max(0.5),
            ));
        instances.push(CityInstance {
            kit_mesh: kit.foundation_kit,
            transform: fxf,
            tint: [0.95, 0.95, 0.98, 1.0],
            emissive: 0.0,
            district: district as u8,
            cast_shadow: true,
        });
        let world_colliders: Vec<ColliderBox> = hero
            .collider_boxes
            .iter()
            .map(|c| transform_collider(c, &xf, yaw))
            .collect();
        let world_furn: Vec<ColliderBox> = hero
            .furniture_colliders
            .iter()
            .map(|c| transform_collider(c, &xf, yaw))
            .collect();
        let world_clear: Vec<ColliderBox> = hero
            .doorway_clearance_boxes
            .iter()
            .map(|c| transform_collider(c, &xf, yaw))
            .collect();
        colliders.extend(world_colliders.iter().copied());
        let doors: Vec<DoorSpec> = hero
            .doors
            .iter()
            .map(|d| {
                let mut dd = d.clone();
                dd.hinge_pos_local = xf.transform_point3(d.hinge_pos_local);
                dd.closed_yaw += yaw;
                dd
            })
            .collect();
        let portals: Vec<PortalSpec> = hero
            .acoustic_portals
            .iter()
            .map(|p| PortalSpec {
                center: xf.transform_point3(p.center),
                normal: (rot_y(yaw).transform_vector3(p.normal)).normalize_or_zero(),
                width: p.width,
                height: p.height,
                is_door: p.is_door,
            })
            .collect();
        let lights_world: Vec<LightAnchor> = hero
            .light_anchors
            .iter()
            .map(|l| LightAnchor {
                position: xf.transform_point3(l.position),
                color: l.color,
                intensity: l.intensity,
                radius: l.radius,
            })
            .collect();
        for l in &lights_world {
            lights.push(CityLight {
                pos: l.position,
                position: l.position,
                color: l.color,
                intensity: l.intensity,
                radius: l.radius,
                flicker: 0.12,
                district: district as u8,
            });
        }
        let banners_world: Vec<BannerAnchor> = hero
            .banner_anchors
            .iter()
            .map(|b| BannerAnchor {
                position: xf.transform_point3(b.position),
                normal: (rot_y(yaw).transform_vector3(b.normal)).normalize_or_zero(),
                height: b.height,
                width: b.width,
            })
            .collect();
        banner_anchors.extend(banners_world.iter().copied());
        let shelter_boxes: Vec<([f32; 3], [f32; 3])> = hero
            .shelter_boxes
            .iter()
            .map(|(mn, mx)| {
                let mut wmin = Vec3::splat(f32::INFINITY);
                let mut wmax = Vec3::splat(f32::NEG_INFINITY);
                for ix in [mn[0], mx[0]] {
                    for iy in [mn[1], mx[1]] {
                        for iz in [mn[2], mx[2]] {
                            let p = xf.transform_point3(Vec3::new(ix, iy, iz));
                            wmin = wmin.min(p);
                            wmax = wmax.max(p);
                        }
                    }
                }
                (wmin.to_array(), wmax.to_array())
            })
            .collect();
        let stair_steps: Vec<StairStepInfo> = hero
            .stair_steps
            .iter()
            .map(|s| StairStepInfo {
                center: xf.transform_point3(s.center),
                half_extents: s.half_extents,
                riser: s.riser,
                tread: s.tread,
                story: s.story,
            })
            .collect();
        let approach = xf.transform_point3(hero.door_approach_local);
        let inside = xf.transform_point3(hero.interior_waypoint_local);
        let stair_wp = xf.transform_point3(hero.stair_waypoint_local);
        let interior_waypoints = vec![approach, inside, stair_wp];
        for (wi, wp) in interior_waypoints.iter().enumerate() {
            walkable_waypoints.push(WalkWaypoint {
                name: format!("{}_wp{}", arch.name, wi),
                kind: WaypointKind::Interior,
                district: district as u8,
                position: *wp,
                pos: *wp,
                yaw,
            });
        }
        let jamb_clearance_m = hero.jamb_clearance_m.max(HERO_JAMB_CLEARANCE_M);
        hero_enterables.push(EnterableInterior {
            name: format!("{} Lobby", arch.name),
            archetype: arch.name.clone(),
            transform: xf,
            center: world_center,
            floor_y: base_y + hero.floor_y,
            footprint_m: [hw, hd],
            meshes: interior_meshes,
            doors,
            stair_steps,
            shelter_boxes,
            acoustic_portals: portals,
            collider_boxes: world_colliders,
            furniture_colliders: world_furn,
            doorway_clearance_boxes: world_clear,
            light_anchors: lights_world,
            banner_anchors: banners_world,
            jamb_clearance_m,
            doorway_clearance_m: jamb_clearance_m,
            jamb_clearance: jamb_clearance_m,
            waypoints: interior_waypoints,
        });
        let mut corners_world = [[0.0f32; 3]; 4];
        for (i, c) in corners_xz.iter().enumerate() {
            let w = rotate_xz(*c, yaw) + pos;
            corners_world[i] = [w.x, corner_y[i], w.y];
        }
        buildings.push(CityBuilding {
            name: arch.name.clone(),
            archetype_index: arch_idx,
            archetype: arch_idx,
            district: district as u8,
            center: [pos.x, pos.y],
            base_y,
            yaw,
            footprint_m: footprint,
            height_m: hero.wall_height + 1.0,
            stories: kit.stories,
            seed: salt,
            foundation_depth_m: foundation_depth,
            foundation_bottom_world: foundation_bottom,
            lowest_terrain_corner: lowest,
            footprint_corners_world: corners_world,
            corner_terrain_y: corner_y,
            kit_mesh: kit.parts.first().map(|p| p.0).unwrap_or(0),
            enterable: true,
        });
    }

    // ---------------- Regular instanced buildings (wall-to-wall dense fabric) ----------------
    let max_buildings = 760usize;
    for ri in 0..rows.len() {
        if buildings.len() >= max_buildings {
            break;
        }
        let row = rows[ri].clone();
        let narrow = row.narrow_factor(row.max_depth);
        for (a, b) in row.free_intervals() {
            if buildings.len() >= max_buildings {
                break;
            }
            let ival_len = b - a;
            if ival_len < 4.5 {
                continue;
            }
            let lot_goal = if topo_is_grid { 8.58 } else { 7.8 };
            let target_front = (lot_goal / narrow.max(0.35)).max(5.0);
            let mut n = ((ival_len / target_front).round() as usize).max(1);
            while n > 1 && ival_len / (n as f32) * narrow < 6.0 {
                n -= 1;
            }
            let chunk = ival_len / n as f32;
            let lot_w = chunk * narrow;
            if lot_w < 5.4 {
                continue;
            }
            for k in 0..n {
                if buildings.len() >= max_buildings {
                    break;
                }
                let s_c = a + (k as f32 + 0.5) * chunk;
                let v = row.at(s_c);
                let frac = (v.fc.length() / half).min(1.0);
                let Some(district_idx) = district_for(site, frac) else { continue };
                let district = &site.districts[district_idx];
                if district.building_archetypes.is_empty() {
                    continue;
                }
                if rng.f32() > district.density.clamp(0.0, 1.0) {
                    continue;
                }
                let mut chosen: Option<(usize, f32, Vec2, Vec2, f32)> = None;
                for _attempt in 0..7 {
                    let ai = district.building_archetypes[(rng.next_u32() as usize) % district.building_archetypes.len()];
                    if ai >= site.archetypes.len() {
                        continue;
                    }
                    let kit = &archetype_kits[ai];
                    if kit.parts.is_empty() {
                        continue;
                    }
                    let bw = kit.base_footprint[0].max(1.0);
                    let bd = kit.base_footprint[1].max(1.0);
                    let scale_x = lot_w * 0.97 / bw;
                    let scale_d = row.max_depth * 0.97 / bd;
                    let scale = scale_x.min(scale_d).min(1.72);
                    if scale < 0.55 {
                        continue;
                    }
                    let half_fp = Vec2::new(bw * scale * 0.5, bd * scale * 0.5);
                    let center = v.fc + v.inward * (0.50 + half_fp.y);
                    if !can_place(center, v.yaw, half_fp, &placed_obbs) {
                        continue;
                    }
                    chosen = Some((ai, scale, center, half_fp, v.yaw));
                    break;
                }
                let Some((ai, scale, center, half_fp, yaw)) = chosen else { continue };
                let corners_xz = [
                    Vec2::new(-half_fp.x, -half_fp.y),
                    Vec2::new(half_fp.x, -half_fp.y),
                    Vec2::new(half_fp.x, half_fp.y),
                    Vec2::new(-half_fp.x, half_fp.y),
                ];
                let mut corner_y = [0.0f32; 4];
                for (i, c) in corners_xz.iter().enumerate() {
                    let w = rotate_xz(*c, yaw) + center;
                    corner_y[i] = hash(w.x, w.y);
                }
                let highest = corner_y.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                let lowest = corner_y.iter().copied().fold(f32::INFINITY, f32::min);
                if highest - lowest > 3.0 {
                    continue;
                }
                let kit = &archetype_kits[ai];
                let y_scale = rng.range(district.height_scale[0], district.height_scale[1]);
                let tint_j = rng.range(0.90, 1.05);
                placed_obbs.push((center, yaw, half_fp));
                let base_y = highest + 0.12;
                let foundation_depth = (base_y - lowest + 0.85).max(1.0);
                let foundation_bottom = base_y - foundation_depth;
                let xf = Mat4::from_translation(Vec3::new(center.x, base_y, center.y))
                    * rot_y(yaw)
                    * Mat4::from_scale(Vec3::new(scale, scale * y_scale, scale));
                let tint = [tint_j, tint_j, tint_j, 1.0];
                for &(kit_idx, _slot, emissive) in &kit.parts {
                    instances.push(CityInstance {
                        kit_mesh: kit_idx,
                        transform: xf,
                        tint,
                        emissive,
                        district: district_idx as u8,
                        cast_shadow: emissive < 0.40,
                    });
                }
                let fxf = Mat4::from_translation(Vec3::new(center.x, base_y, center.y))
                    * rot_y(yaw)
                    * Mat4::from_scale(Vec3::new(scale, foundation_depth, scale));
                instances.push(CityInstance {
                    kit_mesh: kit.foundation_kit,
                    transform: fxf,
                    tint,
                    emissive: 0.0,
                    district: district_idx as u8,
                    cast_shadow: false,
                });
                let height_m = kit.base_height * scale * y_scale;
                let wall_t = 0.45f32;
                let hx = half_fp.x;
                let hz = half_fp.y;
                let walls = [
                    (Vec3::new(0.0, height_m * 0.5, hz - wall_t * 0.5), Vec3::new(hx, height_m * 0.5, wall_t * 0.5)),
                    (Vec3::new(0.0, height_m * 0.5, -hz + wall_t * 0.5), Vec3::new(hx, height_m * 0.5, wall_t * 0.5)),
                    (Vec3::new(hx - wall_t * 0.5, height_m * 0.5, 0.0), Vec3::new(wall_t * 0.5, height_m * 0.5, hz)),
                    (Vec3::new(-hx + wall_t * 0.5, height_m * 0.5, 0.0), Vec3::new(wall_t * 0.5, height_m * 0.5, hz)),
                ];
                for (lc, lh) in walls {
                    let wc = Vec3::new(center.x, base_y, center.y) + rot_y(yaw).transform_vector3(lc);
                    colliders.push(ColliderBox::new(wc, lh, yaw));
                }
                let fh = (base_y - foundation_bottom) * 0.5;
                colliders.push(ColliderBox::new(
                    Vec3::new(center.x, (base_y + foundation_bottom) * 0.5, center.y),
                    Vec3::new(half_fp.x, fh, half_fp.y),
                    yaw,
                ));
                let mut corners_world = [[0.0f32; 3]; 4];
                for (i, c) in corners_xz.iter().enumerate() {
                    let w = rotate_xz(*c, yaw) + center;
                    corners_world[i] = [w.x, corner_y[i], w.y];
                }
                let arch = &site.archetypes[ai];
                buildings.push(CityBuilding {
                    name: arch.name.clone(),
                    archetype_index: ai,
                    archetype: ai,
                    district: district_idx as u8,
                    center: [center.x, center.y],
                    base_y,
                    yaw,
                    footprint_m: [half_fp.x * 2.0, half_fp.y * 2.0],
                    height_m,
                    stories: kit.stories,
                    seed: site.seed ^ (buildings.len() as u64 + 1) * 0x9E37,
                    foundation_depth_m: foundation_depth,
                    foundation_bottom_world: foundation_bottom,
                    lowest_terrain_corner: lowest,
                    footprint_corners_world: corners_world,
                    corner_terrain_y: corner_y,
                    kit_mesh: kit.parts.first().map(|p| p.0).unwrap_or(0),
                    enterable: false,
                });
            }
        }
    }

    // ---------------- Landmark (podium, grand steps, cathedral / citadel, beacon) ----------------
    build_landmark(
        site,
        &archetype_kits,
        &hash,
        &mut instances,
        &mut unique_meshes,
        &mut colliders,
        &mut lights,
        &mut walkable_waypoints,
        &mut buildings,
    );

    // ---------------- Perimeter wall ----------------
    if let Some(wall) = &site.perimeter_wall {
        build_perimeter_wall(
            site,
            wall,
            &hash,
            &mut unique_meshes,
            &mut colliders,
        );
    }

    // ---------------- Elevated bridges / viaducts ----------------
    build_elevated_bridges(
        site,
        &net,
        &hash,
        &buildings,
        &mut kit_meshes,
        &mut instances,
        &mut unique_meshes,
        &mut colliders,
        &mut lights,
        &mut walkable_waypoints,
    );

    // ---------------- Street furniture props, signage & lights ----------------
    let avoid_pts: Vec<Vec3> = hero_enterables
        .iter()
        .filter_map(|h| h.waypoints.first().copied())
        .chain(
            walkable_waypoints
                .iter()
                .filter(|w| w.kind == WaypointKind::Landmark)
                .map(|w| w.position),
        )
        .collect();
    place_street_props(
        site,
        &net,
        &plazas,
        &buildings,
        &hash,
        &avoid_pts,
        &prop_kits,
        &mut instances,
        &mut colliders,
        &mut lights,
        &mut banner_anchors,
    );

    let material_palette = site.material_palette.clone();
    let mut city = SynthesizedCity {
        site_name: site.name.clone(),
        seed: site.seed,
        extent_m: site.extent_m,
        kit_meshes,
        instances,
        unique_meshes,
        hero_enterables,
        colliders,
        lights,
        banner_anchors,
        walkable_waypoints,
        buildings,
        material_palette,
    };
    sanitize_waypoints(&mut city);
    finalize_city_meshes(&mut city);
    city
}

/// Exact 3D oriented-box overlap (SAT) used by waypoint sanitising.
fn obb3_overlap(ac: Vec3, ayaw: f32, ah: Vec3, bc: Vec3, byaw: f32, bh: Vec3) -> bool {
    let (asn, acs) = ayaw.sin_cos();
    let (bsn, bcs) = byaw.sin_cos();
    let axes_a = [Vec3::new(acs, 0.0, -asn), Vec3::Y, Vec3::new(asn, 0.0, acs)];
    let axes_b = [Vec3::new(bcs, 0.0, -bsn), Vec3::Y, Vec3::new(bsn, 0.0, bcs)];
    let d = bc - ac;
    for axis in axes_a.iter().chain(axes_b.iter()) {
        let ra = ah.x * axes_a[0].dot(*axis).abs()
            + ah.y * axes_a[1].dot(*axis).abs()
            + ah.z * axes_a[2].dot(*axis).abs();
        let rb = bh.x * axes_b[0].dot(*axis).abs()
            + bh.y * axes_b[1].dot(*axis).abs()
            + bh.z * axes_b[2].dot(*axis).abs();
        if d.dot(*axis).abs() > ra + rb + 1e-4 {
            return false;
        }
    }
    true
}

fn sanitize_waypoints(city: &mut SynthesizedCity) {
    let colliders = &city.colliders;
    city.walkable_waypoints.retain(|wp| {
        let probe_c = Vec3::new(wp.position.x, wp.position.y + 0.95, wp.position.z);
        let probe_h = Vec3::new(0.30, 0.72, 0.30);
        !colliders.iter().any(|c| obb3_overlap(probe_c, 0.0, probe_h, c.center, c.yaw, c.half_extents))
    });
}

fn finalize_city_meshes(city: &mut SynthesizedCity) {
    for km in &mut city.kit_meshes {
        km.mesh.fill_missing();
        if km.mesh.indices.is_empty() {
            km.mesh = prims::box_(Vec3::splat(0.05));
        }
        km.mesh = finalize_mesh_checked(std::mem::take(&mut km.mesh));
    }
    for (_, mesh) in &mut city.unique_meshes {
        *mesh = finalize_mesh_checked(std::mem::take(mesh));
    }
    for hero in &mut city.hero_enterables {
        for d in &mut hero.doors {
            d.mesh = finalize_mesh_checked(std::mem::take(&mut d.mesh));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_landmark(
    site: &SiteBlueprint,
    kits: &[ArchetypeKit],
    height: &dyn Fn(f32, f32) -> f32,
    instances: &mut Vec<CityInstance>,
    unique: &mut Vec<(MatSlot, MeshData)>,
    colliders: &mut Vec<ColliderBox>,
    lights: &mut Vec<CityLight>,
    waypoints: &mut Vec<WalkWaypoint>,
    buildings: &mut Vec<CityBuilding>,
) {
    let rule = &site.hero_landmark;
    if rule.style == LandmarkStyle::CruciformCathedral {
        build_cathedral_landmark(
            site,
            height,
            unique,
            colliders,
            lights,
            waypoints,
            buildings,
        );
        return;
    }
    if rule.archetype_index >= site.archetypes.len() || rule.archetype_index >= kits.len() {
        return;
    }
    let arch = &site.archetypes[rule.archetype_index];
    let kit = &kits[rule.archetype_index];
    let scale = (rule.height_m / kit.base_height.max(1.0)).clamp(0.55, 3.0);
    let bw = kit.base_footprint[0] * scale;
    let bd = kit.base_footprint[1] * scale;
    let half_bw = bw * 0.5;
    let half_bd = bd * 0.5;
    let requested_steps = rule.grand_steps.clamp(0, 12) as usize;
    let tread = 0.42f32;
    let step_w = rule.step_width_m.clamp(2.0, 14.0);
    let podium_extra = 1.9f32;
    let phx = half_bw + podium_extra;
    let phz = half_bd + podium_extra;
    // Terrain at the landmark footprint / podium corners.
    let mut min_h = f32::INFINITY;
    let mut max_h = f32::NEG_INFINITY;
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let h = height(sx * phx, sz * phz);
            min_h = min_h.min(h);
            max_h = max_h.max(h);
        }
    }
    // Choose podium height from the requested steps, then adapt the stair count so every
    // riser stays comfortably below the character controller autostep height on slopes.
    let podium_h = requested_steps as f32 * 0.18;
    let mut foot_probe_z = phz + requested_steps.max(1) as f32 * tread + 0.5;
    let mut foot_ground = height(0.0, foot_probe_z);
    let mut steps = requested_steps;
    if steps > 0 {
        let needed = ((max_h + podium_h - foot_ground).max(0.2) / 0.20).ceil() as usize;
        steps = steps.max(needed).min(36);
        foot_probe_z = phz + steps as f32 * tread + 0.5;
        foot_ground = height(0.0, foot_probe_z);
        let needed2 = ((max_h + podium_h - foot_ground).max(0.2) / 0.20).ceil() as usize;
        if needed2 > steps && needed2 <= 40 {
            steps = needed2;
            foot_probe_z = phz + steps as f32 * tread + 0.5;
            foot_ground = height(0.0, foot_probe_z);
        }
    }
    let rise = if steps > 0 {
        ((max_h + podium_h - foot_ground) / steps as f32).clamp(0.02, 0.22)
    } else {
        0.18
    };
    let podium_top = foot_ground + steps as f32 * rise;
    let base_y = podium_top + 0.05;
    let actual_lowest_h = [(-half_bw, -half_bd), (half_bw, -half_bd), (half_bw, half_bd), (-half_bw, half_bd)]
        .iter()
        .map(|(x, z)| height(*x, *z))
        .fold(f32::INFINITY, f32::min);
    let foundation_depth = (base_y - actual_lowest_h + 1.2).max(2.0);
    let foundation_bottom = base_y - foundation_depth;
    let xf = Mat4::from_translation(Vec3::new(0.0, base_y, 0.0)) * Mat4::from_scale(Vec3::splat(scale));
    for &(kit_idx, _slot, emissive) in &kit.parts {
        instances.push(CityInstance {
            kit_mesh: kit_idx,
            transform: xf,
            tint: [1.0, 0.99, 0.97, 1.0],
            emissive,
            district: 0,
            cast_shadow: emissive < 2.0,
        });
    }
    let fxf = Mat4::from_translation(Vec3::new(0.0, base_y, 0.0))
        * Mat4::from_scale(Vec3::new(scale, foundation_depth, scale));
    instances.push(CityInstance {
        kit_mesh: kit.foundation_kit,
        transform: fxf,
        tint: [1.0, 1.0, 1.0, 1.0],
        emissive: 0.0,
        district: 0,
        cast_shadow: false,
    });

    // Podium + grand steps unique mesh.
    let mut rm = SlotMeshes::new();
    let mat = rule.material;
    let trim = rule.trim_material;
    let base_bottom = min_h - 1.5;
    rm.add_bevel_box(
        mat,
        Vec3::new(0.0, (podium_top - 0.35 + base_bottom) * 0.5, 0.0),
        Vec3::new(phx + 0.55, (podium_top - 0.35 - base_bottom) * 0.5, phz + 0.55),
        0.12,
        &Mat4::IDENTITY,
    );
    rm.add_bevel_box(
        trim,
        Vec3::new(0.0, podium_top - 0.17, 0.0),
        Vec3::new(phx, 0.18, phz),
        0.08,
        &Mat4::IDENTITY,
    );
    // Top deck inlay strips.
    rm.add_box(
        mat,
        Vec3::new(-phx + 0.6, podium_top, -phz + 0.6),
        Vec3::new(phx - 0.6, podium_top + 0.035, -phz + 0.8),
    );
    rm.add_box(
        mat,
        Vec3::new(-phx + 0.6, podium_top, phz - 0.8),
        Vec3::new(phx - 0.6, podium_top + 0.035, phz - 0.6),
    );
    // Grand steps on the +Z face, descending to the local foot terrain.
    for k in 0..steps {
        let top_y = foot_ground + (k + 1) as f32 * rise;
        let zc = phz + (steps - k) as f32 * tread - tread * 0.5;
        let bottom = min_h.min(foot_ground) - 1.2;
        let half_y = (top_y - bottom) * 0.5;
        let cy = bottom + half_y;
        rm.add_bevel_box(
            mat,
            Vec3::new(0.0, cy, zc),
            Vec3::new(step_w * 0.5, half_y, tread * 0.5 + 0.02),
            0.035,
            &Mat4::IDENTITY,
        );
        // Step nosing trim.
        rm.add_box(
            trim,
            Vec3::new(-step_w * 0.5, top_y - 0.05, zc + tread * 0.5 - 0.06),
            Vec3::new(step_w * 0.5, top_y + 0.015, zc + tread * 0.5 + 0.02),
        );
        colliders.push(ColliderBox::new(
            Vec3::new(0.0, cy, zc),
            Vec3::new(step_w * 0.5, half_y, tread * 0.5),
            0.0,
        ));
        if k % 2 == 0 {
            let district = district_for(site, 0.0).unwrap_or(0) as u8;
            waypoints.push(WalkWaypoint {
                name: format!("landmark_step_{k}"),
                kind: WaypointKind::Stairway,
                district,
                position: Vec3::new(0.0, top_y + 0.02, zc),
                pos: Vec3::new(0.0, top_y + 0.02, zc),
                yaw: 0.0,
            });
        }
    }
    // Podium platform collider.
    let pc_y = (podium_top + base_bottom) * 0.5;
    colliders.push(ColliderBox::new(
        Vec3::new(0.0, pc_y, 0.0),
        Vec3::new(phx, (podium_top - base_bottom) * 0.5, phz),
        0.0,
    ));
    // Flying buttresses (data-driven flag).
    if rule.flying_buttresses {
        let bh = rule.height_m.min(kit.base_height * scale);
        for sx in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                let px = sx * (phx + 1.6);
                let pz = sz * (phz * 0.62);
                let pier_top = podium_top + bh * 0.46;
                let half_h = (pier_top - podium_top) * 0.5;
                rm.add_bevel_box(
                    mat,
                    Vec3::new(px, podium_top + half_h, pz),
                    Vec3::new(0.52, half_h, 0.72),
                    0.05,
                    &Mat4::IDENTITY,
                );
                rm.add_bevel_box(
                    trim,
                    Vec3::new(px, pier_top + 0.16, pz),
                    Vec3::new(0.64, 0.16, 0.84),
                    0.05,
                    &Mat4::IDENTITY,
                );
                // Sloped flying strut from pier to the nave wall.
                let wall_x = sx * half_bw;
                let wall_y = podium_top + bh * 0.64;
                let dx = wall_x - px;
                let dy = wall_y - pier_top;
                let len = (dx * dx + dy * dy).sqrt().max(0.5);
                let ang = dy.atan2(dx);
                rm.add_bevel_box(
                    trim,
                    Vec3::new((px + wall_x) * 0.5, (pier_top + wall_y) * 0.5, pz),
                    Vec3::new(len * 0.5, 0.22, 0.34),
                    0.04,
                    &Mat4::from_rotation_z(ang),
                );
                // Pinnacle on the pier.
                rm.add_cone(trim, Vec3::new(px, pier_top + 0.32, pz), 0.42, 1.6, 6);
                colliders.push(ColliderBox::new(
                    Vec3::new(px, podium_top + half_h, pz),
                    Vec3::new(0.56, half_h, 0.78),
                    0.0,
                ));
            }
        }
    }
    // Beacon spire + light.
    let top_y = base_y + kit.base_height * scale;
    if rule.beacon_spire_m > 0.5 {
        let sh = rule.beacon_spire_m.min(20.0);
        rm.add_cyl(trim, Vec3::new(0.0, top_y, 0.0), 0.22, sh, 8);
        rm.add_bevel_box(
            accent_slot_for(arch),
            Vec3::new(0.0, top_y + sh + 0.25, 0.0),
            Vec3::new(0.42, 0.42, 0.42),
            0.12,
            &Mat4::IDENTITY,
        );
        rm.add_cone(trim, Vec3::new(0.0, top_y + sh + 0.67, 0.0), 0.18, 1.1, 6);
        lights.push(CityLight {
            pos: Vec3::new(0.0, top_y + sh + 0.25, 0.0),
            position: Vec3::new(0.0, top_y + sh + 0.25, 0.0),
            color: rule.beacon_color,
            intensity: rule.light_intensity,
            radius: 55.0,
            flicker: 0.05,
            district: 0,
        });
    }
    push_unique_slot_meshes(unique, rm);
    // Landmark hull colliders.
    let wall_t = 0.8f32;
    let hm = kit.base_height * scale;
    let walls = [
        (Vec3::new(0.0, base_y + hm * 0.5, half_bd - wall_t * 0.5), Vec3::new(half_bw, hm * 0.5, wall_t * 0.5)),
        (Vec3::new(0.0, base_y + hm * 0.5, -half_bd + wall_t * 0.5), Vec3::new(half_bw, hm * 0.5, wall_t * 0.5)),
        (Vec3::new(half_bw - wall_t * 0.5, base_y + hm * 0.5, 0.0), Vec3::new(wall_t * 0.5, hm * 0.5, half_bd)),
        (Vec3::new(-half_bw + wall_t * 0.5, base_y + hm * 0.5, 0.0), Vec3::new(wall_t * 0.5, hm * 0.5, half_bd)),
    ];
    for (c, h) in walls {
        colliders.push(ColliderBox::new(c, h, 0.0));
    }
    let district = district_for(site, 0.0).unwrap_or(0) as u8;
    let entrance_z = phz + steps as f32 * tread + 1.2;
    let entrance_y = height(0.0, entrance_z).max(foot_ground) + 0.06;
    waypoints.push(WalkWaypoint {
        name: "landmark_entrance".into(),
        kind: WaypointKind::Landmark,
        district,
        position: Vec3::new(0.0, entrance_y, entrance_z),
        pos: Vec3::new(0.0, entrance_y, entrance_z),
        yaw: PI,
    });
    let mut corners_world = [[0.0f32; 3]; 4];
    let corner_data = [
        Vec2::new(-half_bw, -half_bd),
        Vec2::new(half_bw, -half_bd),
        Vec2::new(half_bw, half_bd),
        Vec2::new(-half_bw, half_bd),
    ];
    let mut corner_y = [0.0f32; 4];
    for (i, c) in corner_data.iter().enumerate() {
        let h = height(c.x, c.y);
        corner_y[i] = h;
        corners_world[i] = [c.x, h, c.y];
    }
    let lowest_corner = corner_y.iter().copied().fold(f32::INFINITY, f32::min);
    let _ = accent_slot_for(arch);
    buildings.push(CityBuilding {
        name: rule.name.clone(),
        archetype_index: rule.archetype_index,
        archetype: rule.archetype_index,
        district: 0,
        center: [0.0, 0.0],
        base_y,
        yaw: 0.0,
        footprint_m: [bw, bd],
        height_m: hm + rule.beacon_spire_m,
        stories: kit.stories,
        seed: site.seed ^ 0x1A4D_4A2C,
        foundation_depth_m: foundation_depth,
        foundation_bottom_world: foundation_bottom,
        lowest_terrain_corner: lowest_corner,
        footprint_corners_world: corners_world,
        corner_terrain_y: corner_y,
        kit_mesh: kit.parts.first().map(|p| p.0).unwrap_or(0),
        enterable: false,
    });
}



/// Pointed stained-glass lancet window on an arbitrary vertical plane.
#[allow(clippy::too_many_arguments)]
fn add_gothic_lancet(
    rm: &mut SlotMeshes,
    wall_slot: MatSlot,
    trim_slot: MatSlot,
    glass_slot: MatSlot,
    base: Vec3,
    right: Vec3,
    normal: Vec3,
    width: f32,
    height: f32,
) {
    let hw = width * 0.5;
    let spring = height * 0.68;
    let apex = height;
    let p = |u: f32, y: f32, d: f32| base + right * u + normal * d + Vec3::Y * y;
    // Stone spandrel fills on either side of the pointed head.
    let n = normal.normalize_or_zero();
    let head_segs = 5usize;
    let mut left: Vec<(f32, f32)> = Vec::new();
    let mut right_pts: Vec<(f32, f32)> = Vec::new();
    for i in 0..=head_segs {
        let t = i as f32 / head_segs as f32;
        let x = hw * (1.0 - t).powf(1.25);
        let y = spring + (apex - spring) * t.powf(0.85);
        left.push((-x, y));
        right_pts.push((x, y));
    }
    // Recessed dark backing to make the glass read deep.
    rm.add_quad(
        wall_slot,
        [p(-hw - 0.25, 0.0, 0.02), p(hw + 0.25, 0.0, 0.02), p(hw + 0.25, apex + 0.25, 0.02), p(-hw - 0.25, apex + 0.25, 0.02)],
        n,
    );
    // Glass body + pointed head.
    rm.add_quad(glass_slot, [p(-hw, 0.15, 0.075), p(hw, 0.15, 0.075), p(hw, spring, 0.075), p(-hw, spring, 0.075)], n);
    for i in 0..head_segs {
        let (l0, y0) = left[i];
        let (l1, y1) = left[i + 1];
        let a = p(l0, y0, 0.075);
        let b = p(l1, y1, 0.075);
        let c = p(-l1, y1, 0.075);
        let d = p(-l0, y0, 0.075);
        if i + 1 == head_segs {
            rm.add_tri(glass_slot, [a, b, c], n);
        } else {
            rm.add_quad(glass_slot, [a, b, c, d], n);
        }
    }
    // Raised stone jambs, sill, hood mould and central mullion.
    for sx in [-1.0f32, 1.0] {
        let u = sx * (hw + 0.11);
        let q = if sx > 0.0 {
            [p(u - 0.18, 0.0, 0.13), p(u, 0.0, 0.13), p(u, apex + 0.30, 0.13), p(u - 0.18, apex + 0.30, 0.13)]
        } else {
            [p(u, 0.0, 0.13), p(u + 0.18, 0.0, 0.13), p(u + 0.18, apex + 0.30, 0.13), p(u, apex + 0.30, 0.13)]
        };
        rm.add_quad(trim_slot, q, n);
    }
    rm.add_quad(
        trim_slot,
        [p(-hw - 0.28, -0.18, 0.16), p(hw + 0.28, -0.18, 0.16), p(hw + 0.28, 0.06, 0.16), p(-hw - 0.28, 0.06, 0.16)],
        n,
    );
    rm.add_quad(
        trim_slot,
        [p(-0.07, 0.10, 0.11), p(0.07, 0.10, 0.11), p(0.07, spring, 0.11), p(-0.07, spring, 0.11)],
        n,
    );
    // Pointed hood mould ribs.
    for i in 0..head_segs {
        let (l0, y0) = left[i];
        let (l1, y1) = left[i + 1];
        let w = 0.13;
        rm.add_quad(trim_slot, [p(l0 - w, y0, 0.16), p(l1 - w, y1, 0.16), p(l1, y1 + w * 0.5, 0.16), p(l0, y0 + w * 0.5, 0.16)], n);
        rm.add_quad(trim_slot, [p(-l1, y1 + w * 0.5, 0.16), p(-l1 + w, y1, 0.16), p(-l0 + w, y0, 0.16), p(-l0, y0 + w * 0.5, 0.16)], n);
    }
    // Tracery trefoil ring in the head.
    let hub_y = spring + (apex - spring) * 0.42;
    for k in 0..6 {
        let a0 = TAU * k as f32 / 6.0;
        let a1 = TAU * (k + 1) as f32 / 6.0;
        let r = width * 0.19;
        rm.add_quad(
            trim_slot,
            [
                p(a0.cos() * r * 0.82, hub_y + a0.sin() * r * 0.82, 0.15),
                p(a1.cos() * r * 0.82, hub_y + a1.sin() * r * 0.82, 0.15),
                p(a1.cos() * r, hub_y + a1.sin() * r, 0.15),
                p(a0.cos() * r, hub_y + a0.sin() * r, 0.15),
            ],
            n,
        );
    }
    let _ = wall_slot;
}

/// Sculpted Gothic rose window (stained glass petals + stone tracery ring and spokes).
#[allow(clippy::too_many_arguments)]
fn add_gothic_rose(
    rm: &mut SlotMeshes,
    wall_slot: MatSlot,
    trim_slot: MatSlot,
    glass_slot: MatSlot,
    center: Vec3,
    right: Vec3,
    normal: Vec3,
    radius: f32,
) {
    let r = radius.max(0.6);
    let n = normal.normalize_or_zero();
    let p = |u: f32, v: f32, d: f32| center + right * u + Vec3::Y * v + n * d;
    // Dark stone backing circle.
    let segs = 24usize;
    for i in 0..segs {
        let a0 = TAU * i as f32 / segs as f32;
        let a1 = TAU * (i + 1) as f32 / segs as f32;
        rm.add_tri(
            wall_slot,
            [p(0.0, 0.0, 0.03), p(a0.cos() * r * 0.96, a0.sin() * r * 0.96, 0.04), p(a1.cos() * r * 0.96, a1.sin() * r * 0.96, 0.04)],
            n,
        );
    }
    // 12 stained glass petals + outer band.
    let petals = 12usize;
    for i in 0..petals {
        let a0 = TAU * i as f32 / petals as f32;
        let a1 = TAU * (i + 1) as f32 / petals as f32;
        let am = (a0 + a1) * 0.5;
        let c = p(0.0, 0.0, 0.075);
        let p0 = p(a0.cos() * r * 0.84, a0.sin() * r * 0.84, 0.075);
        let p1 = p(a1.cos() * r * 0.84, a1.sin() * r * 0.84, 0.075);
        rm.add_tri(glass_slot, [c, p0, p1], n);
        let pm = p(am.cos() * r * 0.93, am.sin() * r * 0.93, 0.075);
        let p0o = p(a0.cos() * r * 0.93, a0.sin() * r * 0.93, 0.075);
        let p1o = p(a1.cos() * r * 0.93, a1.sin() * r * 0.93, 0.075);
        rm.add_tri(glass_slot, [p0o, pm, p1o], n);
    }
    // Stone tracery rim, inner ring and radial spokes.
    for i in 0..segs {
        let a0 = TAU * i as f32 / segs as f32;
        let a1 = TAU * (i + 1) as f32 / segs as f32;
        let q = [
            p(a0.cos() * r * 0.86, a0.sin() * r * 0.86, 0.19),
            p(a0.cos() * r, a0.sin() * r, 0.19),
            p(a1.cos() * r, a1.sin() * r, 0.19),
            p(a1.cos() * r * 0.86, a1.sin() * r * 0.86, 0.19),
        ];
        rm.add_quad(trim_slot, q, n);
        let q2 = [
            p(a0.cos() * r * 0.42, a0.sin() * r * 0.42, 0.17),
            p(a0.cos() * r * 0.50, a0.sin() * r * 0.50, 0.17),
            p(a1.cos() * r * 0.50, a1.sin() * r * 0.50, 0.17),
            p(a1.cos() * r * 0.42, a1.sin() * r * 0.42, 0.17),
        ];
        rm.add_quad(trim_slot, q2, n);
    }
    for k in 0..8 {
        let ang = TAU * (k as f32 + 0.5) / 8.0;
        let dx = ang.cos();
        let dy = ang.sin();
        let w = 0.055;
        let nx = -dy;
        let ny = dx;
        rm.add_quad(
            trim_slot,
            [
                p(nx * w, ny * w, 0.17),
                p(dx * r * 0.86 + nx * w * 0.6, dy * r * 0.86 + ny * w * 0.6, 0.17),
                p(dx * r * 0.86 - nx * w * 0.6, dy * r * 0.86 - ny * w * 0.6, 0.17),
                p(-nx * w, -ny * w, 0.17),
            ],
            n,
        );
    }
    // Hub boss.
    let hub = prims::cylinder(r * 0.16, 0.22, 10, 0.02);
    let m = Mat4::from_translation(center + n * 0.16);
    rm.merge_mesh(trim_slot, &hub, &m);
}

/// Grounded flying buttress: outer stone pier planted into the foundation + arch strut into the
/// upper clerestory wall + pinnacle.
#[allow(clippy::too_many_arguments)]
fn add_flying_buttress(
    rm: &mut SlotMeshes,
    wall_slot: MatSlot,
    trim_slot: MatSlot,
    roof_slot: MatSlot,
    pier_base: Vec3,
    wall_x: f32,
    wall_y: f32,
    x_sign: f32,
    z: f32,
) {
    // Stepped plinth footing.
    rm.add_box(wall_slot, Vec3::new(pier_base.x - 1.05, pier_base.y - 0.9, z - 0.95), Vec3::new(pier_base.x + 1.05, pier_base.y + 1.15, z + 0.95));
    rm.add_box(trim_slot, Vec3::new(pier_base.x - 1.16, pier_base.y + 1.15, z - 1.06), Vec3::new(pier_base.x + 1.16, pier_base.y + 1.34, z + 1.06));
    let shaft_top = pier_base.y + 14.4;
    let shaft_bottom = pier_base.y + 1.3;
    rm.add_bevel_box(
        wall_slot,
        Vec3::new(pier_base.x, (shaft_top + shaft_bottom) * 0.5, z),
        Vec3::new(0.72, (shaft_top - shaft_bottom) * 0.5, 0.68),
        0.04,
        &Mat4::IDENTITY,
    );
    // Weathering bands + cap.
    for frac in [0.32f32, 0.66] {
        let yy = shaft_bottom + (shaft_top - shaft_bottom) * frac;
        rm.add_box(trim_slot, Vec3::new(pier_base.x - 0.84, yy - 0.16, z - 0.80), Vec3::new(pier_base.x + 0.84, yy + 0.16, z + 0.80));
    }
    rm.add_bevel_box(
        trim_slot,
        Vec3::new(pier_base.x, shaft_top + 0.2, z),
        Vec3::new(0.92, 0.24, 0.86),
        0.04,
        &Mat4::IDENTITY,
    );
    // Pinnacle.
    rm.add_frustum(wall_slot, Vec3::new(pier_base.x, shaft_top + 0.42, z), 0.72, 0.18, 2.6, 4);
    rm.add_cone(trim_slot, Vec3::new(pier_base.x, shaft_top + 3.02, z), 0.20, 0.85, 4);
    // Sloped flying arch strut from pier top into the upper clerestory wall.
    let start = Vec3::new(pier_base.x - x_sign * 0.35, pier_base.y + 13.8, z);
    let end = Vec3::new(wall_x, wall_y, z);
    let mid = (start + end) * 0.5;
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len = (dx * dx + dy * dy).sqrt().max(0.5);
    let ang = dy.atan2(dx);
    rm.add_bevel_box(
        trim_slot,
        mid,
        Vec3::new(len * 0.5, 0.34, 0.48),
        0.04,
        &Mat4::from_rotation_z(ang),
    );
    // Secondary lower strut + small pinnacle block at wall junction.
    let start2 = Vec3::new(pier_base.x - x_sign * 0.25, pier_base.y + 9.6, z);
    let end2 = Vec3::new(wall_x, wall_y - 4.2, z);
    let mid2 = (start2 + end2) * 0.5;
    let dx2 = end2.x - start2.x;
    let dy2 = end2.y - start2.y;
    let len2 = (dx2 * dx2 + dy2 * dy2).sqrt().max(0.5);
    let ang2 = dy2.atan2(dx2);
    rm.add_bevel_box(
        trim_slot,
        mid2,
        Vec3::new(len2 * 0.5, 0.24, 0.38),
        0.03,
        &Mat4::from_rotation_z(ang2),
    );
    rm.add_bevel_box(
        trim_slot,
        Vec3::new(wall_x, wall_y + 0.35, z),
        Vec3::new(0.42, 0.42, 0.42),
        0.04,
        &Mat4::IDENTITY,
    );
    let _ = roof_slot;
}

#[allow(clippy::too_many_arguments)]
fn build_cathedral_landmark(
    site: &SiteBlueprint,
    height: &dyn Fn(f32, f32) -> f32,
    unique: &mut Vec<(MatSlot, MeshData)>,
    colliders: &mut Vec<ColliderBox>,
    lights: &mut Vec<CityLight>,
    waypoints: &mut Vec<WalkWaypoint>,
    buildings: &mut Vec<CityBuilding>,
) {
    let rule = &site.hero_landmark;
    let arch = &site.archetypes[rule.archetype_index.min(site.archetypes.len().saturating_sub(1))];
    let stone = rule.material;
    let trim = rule.trim_material;
    let stained = arch.ground_facade.window_mat;
    let roof_slot = arch.upper_facade.accent_mat;
    let wood = site.street_furniture.wood_mat;
    let iron = site.street_furniture.metal_mat;

    let phx = 21.5f32;
    let phz = 21.5f32;
    let requested_steps = rule.grand_steps.clamp(0, 12) as usize;
    let tread = 0.42f32;
    let step_w = rule.step_width_m.clamp(2.0, 14.0).min(phx * 2.0 - 2.0);
    let podium_h = requested_steps as f32 * 0.18;
    let mut foot_probe_z = phz + requested_steps.max(1) as f32 * tread + 0.5;
    let mut foot_ground = height(0.0, foot_probe_z);
    let mut steps = requested_steps;
    let mut max_h = f32::NEG_INFINITY;
    let mut min_h = f32::INFINITY;
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let h = height(sx * phx, sz * phz);
            min_h = min_h.min(h);
            max_h = max_h.max(h);
        }
    }
    if steps > 0 {
        let needed = ((max_h + podium_h - foot_ground).max(0.2) / 0.20).ceil() as usize;
        steps = steps.max(needed).min(36);
        foot_probe_z = phz + steps as f32 * tread + 0.5;
        foot_ground = height(0.0, foot_probe_z);
    }
    let rise = if steps > 0 {
        ((max_h + podium_h - foot_ground) / steps as f32).clamp(0.02, 0.22)
    } else {
        0.18
    };
    let podium_top = foot_ground + steps as f32 * rise;
    let base_y = podium_top + 0.05;
    let foundation_depth = (base_y - min_h + 1.2).max(2.0);
    let foundation_bottom = base_y - foundation_depth;
    let base_bottom = min_h - 1.5;

    // ---------------- Podium + grand steps ----------------
    let mut prm = SlotMeshes::new();
    prm.add_bevel_box(
        stone,
        Vec3::new(0.0, (podium_top - 0.35 + base_bottom) * 0.5, 0.0),
        Vec3::new(phx + 0.55, (podium_top - 0.35 - base_bottom) * 0.5, phz + 0.55),
        0.12,
        &Mat4::IDENTITY,
    );
    prm.add_bevel_box(
        trim,
        Vec3::new(0.0, podium_top - 0.17, 0.0),
        Vec3::new(phx, 0.18, phz),
        0.08,
        &Mat4::IDENTITY,
    );
    // Paving inlay border around the podium deck.
    for (min, max) in [
        (Vec3::new(-phx + 0.5, podium_top, -phz + 0.5), Vec3::new(phx - 0.5, podium_top + 0.035, -phz + 0.85)),
        (Vec3::new(-phx + 0.5, podium_top, phz - 0.85), Vec3::new(phx - 0.5, podium_top + 0.035, phz - 0.5)),
        (Vec3::new(-phx + 0.5, podium_top, -phz + 0.85), Vec3::new(-phx + 0.85, podium_top + 0.035, phz - 0.85)),
        (Vec3::new(phx - 0.85, podium_top, -phz + 0.85), Vec3::new(phx - 0.5, podium_top + 0.035, phz - 0.85)),
    ] {
        prm.add_box(trim, min, max);
    }
    for k in 0..steps {
        let top_y = foot_ground + (k + 1) as f32 * rise;
        let zc = phz + (steps - k) as f32 * tread - tread * 0.5;
        let bottom = min_h.min(foot_ground) - 1.2;
        let half_y = (top_y - bottom) * 0.5;
        let cy = bottom + half_y;
        prm.add_bevel_box(stone, Vec3::new(0.0, cy, zc), Vec3::new(step_w * 0.5, half_y, tread * 0.5 + 0.02), 0.035, &Mat4::IDENTITY);
        prm.add_box(
            trim,
            Vec3::new(-step_w * 0.5, top_y - 0.05, zc + tread * 0.5 - 0.07),
            Vec3::new(step_w * 0.5, top_y + 0.015, zc + tread * 0.5 + 0.02),
        );
        colliders.push(ColliderBox::new(Vec3::new(0.0, cy, zc), Vec3::new(step_w * 0.5, half_y, tread * 0.5), 0.0));
        if k % 2 == 0 {
            let district = district_for(site, 0.0).unwrap_or(0) as u8;
            waypoints.push(WalkWaypoint {
                name: format!("landmark_step_{k}"),
                kind: WaypointKind::Stairway,
                district,
                position: Vec3::new(0.0, top_y + 0.02, zc),
                pos: Vec3::new(0.0, top_y + 0.02, zc),
                yaw: 0.0,
            });
        }
    }
    // Stair cheek walls / carved balustrades on both sides of the grand steps.
    for sx in [-1.0f32, 1.0] {
        let x = sx * (step_w * 0.5 + 0.42);
        let z_mid = phz + steps as f32 * tread * 0.5;
        let run = steps as f32 * tread;
        let h_top = foot_ground + steps as f32 * rise + 1.05;
        let bot = min_h.min(foot_ground) - 1.0;
        prm.add_bevel_box(stone, Vec3::new(x, (h_top + bot) * 0.5, z_mid), Vec3::new(0.36, (h_top - bot) * 0.5, run * 0.5), 0.05, &Mat4::IDENTITY);
        prm.add_bevel_box(trim, Vec3::new(x, h_top + 0.10, z_mid), Vec3::new(0.46, 0.10, run * 0.5 + 0.12), 0.04, &Mat4::IDENTITY);
        colliders.push(ColliderBox::new(Vec3::new(x, (h_top + bot) * 0.5, z_mid), Vec3::new(0.36, (h_top - bot) * 0.5, run * 0.5), 0.0));
        // Carved newel posts with glowing brazier bowls at the foot of the stairs.
        for sz in [-1.0f32, 1.0] {
            let pz = z_mid + sz * (run * 0.5 - 0.25);
            prm.add_bevel_box(stone, Vec3::new(x, h_top + 0.45, pz), Vec3::new(0.56, 0.55, 0.56), 0.05, &Mat4::IDENTITY);
            prm.add_frustum(iron, Vec3::new(x, h_top + 1.0, pz), 0.26, 0.44, 0.32, 10);
            prm.add_cyl(site.street_furniture.emissive_mat, Vec3::new(x, h_top + 1.28, pz), 0.32, 0.12, 8);
            for k in 0..4 {
                let a = TAU * k as f32 / 4.0 + 0.25;
                prm.add_cone(
                    site.street_furniture.emissive_mat,
                    Vec3::new(x + a.cos() * 0.12, h_top + 1.38, pz + a.sin() * 0.12),
                    0.12,
                    0.38,
                    5,
                );
            }
            let lp = Vec3::new(x, h_top + 1.8, pz);
            lights.push(CityLight {
                pos: lp,
                position: lp,
                color: [1.0, 0.56, 0.22],
                intensity: 1.6,
                radius: 12.0,
                flicker: 0.5,
                district: 0,
            });
        }
    }
    // Podium platform collider.
    let pc_y = (podium_top + base_bottom) * 0.5;
    colliders.push(ColliderBox::new(
        Vec3::new(0.0, pc_y, 0.0),
        Vec3::new(phx, (podium_top - base_bottom) * 0.5, phz),
        0.0,
    ));
    push_unique_slot_meshes(unique, prm);

    // ---------------- True cruciform Gothic cathedral ----------------
    let mut rm = SlotMeshes::new();
    let by = base_y;
    // Solid nave body (x ±6.5, z -13.5..14.5, y 0..18).
    rm.add_box(stone, Vec3::new(-6.5, by, -13.5), Vec3::new(6.5, by + 18.0, 14.5));
    // Lower side aisles with lean-to slate roofs.
    for sx in [-1.0f32, 1.0] {
        let x0 = sx * 6.5;
        let x1 = sx * 11.2;
        let (xa, xb) = if x0 < x1 { (x0, x1) } else { (x1, x0) };
        rm.add_box(stone, Vec3::new(xa, by, -10.3), Vec3::new(xb, by + 9.0, 11.6));
        rm.add_bevel_box(trim, Vec3::new((x0 + x1) * 0.5, by + 9.05, 0.65), Vec3::new(2.35, 0.12, 10.95), 0.03, &Mat4::IDENTITY);
        // Lean-to aisle roof plane.
        let xr = sx * 6.55;
        let xe = sx * 11.55;
        let n = Vec3::new(sx * 2.6, 2.3, 0.0).normalize();
        let q = [
            Vec3::new(xr, by + 12.2, -10.4),
            Vec3::new(xr, by + 12.2, 11.7),
            Vec3::new(xe, by + 8.5, 11.7),
            Vec3::new(xe, by + 8.5, -10.4),
        ];
        rm.add_quad(roof_slot, q, n);
        // Aisle outer-wall stained lancets.
        let face_n = Vec3::new(sx, 0.0, 0.0);
        for zc in [-7.8f32, -3.8, 0.4, 4.6, 8.8] {
            let base = Vec3::new(sx * 11.23, by + 1.6, zc);
            add_gothic_lancet(&mut rm, stone, trim, stained, base, Vec3::new(0.0, 0.0, 1.0), face_n, 1.5, 5.6);
        }
    }
    // Nave clerestory lancets on both side walls (between buttress bays).
    for sx in [-1.0f32, 1.0] {
        let face_n = Vec3::new(sx, 0.0, 0.0);
        for zc in [-10.8f32, -5.2, 9.2] {
            let base = Vec3::new(sx * 6.53, by + 11.2, zc);
            add_gothic_lancet(&mut rm, stone, trim, stained, base, Vec3::new(0.0, 0.0, 1.0), face_n, 1.9, 6.4);
        }
    }
    // Nave pitched slate roof (ridge along Z).
    for sx in [-1.0f32, 1.0] {
        let n = Vec3::new(sx * (25.5 - 18.2), 7.3, 0.0).normalize();
        let q = [
            Vec3::new(0.0, by + 25.5, -13.6),
            Vec3::new(0.0, by + 25.5, 14.8),
            Vec3::new(sx * 7.25, by + 18.2, 14.8),
            Vec3::new(sx * 7.25, by + 18.2, -13.6),
        ];
        rm.add_quad(roof_slot, q, n);
        rm.add_box(trim, Vec3::new(sx * 7.0 - 0.14, by + 18.0, -13.6), Vec3::new(sx * 7.0 + 0.14, by + 18.35, 14.8));
    }
    rm.add_box(trim, Vec3::new(-0.18, by + 25.35, -13.6), Vec3::new(0.18, by + 25.8, 14.8));

    // Transept arms (z -3.0..7.0, x ±6.5..19.5).
    for sx in [-1.0f32, 1.0] {
        let (xa, xb) = if sx > 0.0 { (6.5, 19.5) } else { (-19.5, -6.5) };
        rm.add_box(stone, Vec3::new(xa, by, -3.0), Vec3::new(xb, by + 17.0, 7.0));
        // Transept gable walls at outer x end.
        let x_end = if sx > 0.0 { 19.5 } else { -19.5 };
        let face_n = Vec3::new(sx, 0.0, 0.0);
        // Gable triangle.
        rm.add_tri(
            stone,
            [
                Vec3::new(x_end, by + 17.0, -3.0),
                Vec3::new(x_end, by + 22.4, 2.0),
                Vec3::new(x_end, by + 17.0, 7.0),
            ],
            face_n,
        );
        // Transept pitched roof planes (ridge along X at y 22.4).
        for sz in [-1.0f32, 1.0] {
            let z_eave = 2.0 + sz * 5.35;
            let n = Vec3::new(0.0, 5.4, sz * 5.35).normalize();
            let xa_e = if sx > 0.0 { 6.5 } else { -19.8 };
            let xb_e = if sx > 0.0 { 19.8 } else { -6.5 };
            let q = [
                Vec3::new(xa_e, by + 22.4, 2.0),
                Vec3::new(xb_e, by + 22.4, 2.0),
                Vec3::new(xb_e, by + 17.2, z_eave),
                Vec3::new(xa_e, by + 17.2, z_eave),
            ];
            rm.add_quad(roof_slot, q, n);
        }
        // Great pointed stained-glass window on the transept gable end.
        let base = Vec3::new(x_end + sx * 0.05, by + 4.6, 2.0);
        add_gothic_lancet(&mut rm, stone, trim, stained, base, Vec3::new(0.0, 0.0, 1.0), face_n, 4.0, 11.0);
        // Transept side lancets (z faces).
        for zs in [-3.0f32, 7.0] {
            let sz = if zs < 0.0 { -1.0 } else { 1.0 };
            for xc in [10.6f32, 15.6] {
                let bx = sx * xc;
                let base = Vec3::new(bx, by + 2.6, zs + sz * 0.05);
                add_gothic_lancet(&mut rm, stone, trim, stained, base, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, sz), 1.8, 7.2);
            }
        }
    }

    // Semicircular apse (semicircle on the -Z side, centre z = -13.5).
    let apse_c = Vec2::new(0.0, -13.5);
    let apse_r = 6.5f32;
    let apse_segs = 10usize;
    let mut apse_pts: Vec<Vec2> = Vec::new();
    for i in 0..=apse_segs {
        let th = PI * i as f32 / apse_segs as f32;
        apse_pts.push(Vec2::new(apse_r * th.cos(), apse_c.y - apse_r * th.sin()));
    }
    for i in 0..apse_segs {
        let a = apse_pts[i];
        let b = apse_pts[i + 1];
        let mid = (a + b) * 0.5;
        let d = b - a;
        let len = d.length();
        let dir = d / len;
        let yaw = (-dir.y).atan2(dir.x);
        rm.add_bevel_box(stone, Vec3::new(mid.x, by + 9.0, mid.y), Vec3::new(len * 0.5 + 0.05, 9.0, 0.62), 0.04, &Mat4::from_rotation_y(yaw));
        // Apse lancets on every other bay.
        if i % 2 == 0 {
            let outward = Vec2::new(mid.x, mid.y - apse_c.y).normalize_or_zero();
            let tangent = Vec2::new(-outward.y, outward.x);
            let base = Vec3::new(mid.x + outward.x * 0.66, by + 3.2, mid.y + outward.y * 0.66);
            add_gothic_lancet(
                &mut rm,
                stone,
                trim,
                stained,
                base,
                Vec3::new(tangent.x, 0.0, tangent.y),
                Vec3::new(outward.x, 0.0, outward.y),
                1.7,
                8.2,
            );
        }
    }
    // Apse half-cone slate roof.
    let apex = Vec3::new(0.0, by + 23.8, -13.5);
    for i in 0..apse_segs {
        let a = apse_pts[i] * (7.15 / apse_r);
        let b = apse_pts[i + 1] * (7.15 / apse_r);
        let mid = (a + b) * 0.5;
        let radial = Vec3::new(mid.x, 0.0, mid.y - apse_c.y).normalize_or_zero();
        let n = (Vec3::Y * 0.9 + radial * 0.45).normalize();
        rm.add_tri(
            roof_slot,
            [apex, Vec3::new(a.x, by + 18.1, a.y), Vec3::new(b.x, by + 18.1, b.y)],
            n,
        );
    }
    // Apse flying buttresses (grounded piers radiating to apse walls).
    for ang_deg in [35.0f32, 90.0, 145.0] {
        let th = ang_deg.to_radians();
        let radial = Vec2::new(th.cos(), -th.sin());
        let pier_pos = apse_c + radial * 11.0;
        let wall_x = pier_pos.x - radial.x * 4.0;
        let _ = wall_x;
        // Rotated buttress: approximate with strut into the apse wall built in local rotated frame.
        rm.add_box(stone, Vec3::new(pier_pos.x - 0.95, by - 0.9, pier_pos.y - 0.95), Vec3::new(pier_pos.x + 0.95, by + 1.15, pier_pos.y + 0.95));
        rm.add_bevel_box(stone, Vec3::new(pier_pos.x, by + 7.8, pier_pos.y), Vec3::new(0.68, 6.6, 0.68), 0.04, &Mat4::from_rotation_y(-th));
        rm.add_frustum(stone, Vec3::new(pier_pos.x, by + 14.4, pier_pos.y), 0.70, 0.16, 2.4, 4);
        let start = Vec3::new(pier_pos.x - radial.x * 0.4, by + 13.6, pier_pos.y - radial.y * 0.4);
        let end = Vec3::new(apse_c.x + radial.x * 6.6, by + 17.0, apse_c.y + radial.y * 6.6);
        let mid = (start + end) * 0.5;
        let horiz = Vec2::new(end.x - start.x, end.z - start.z);
        let hlen = horiz.length().max(0.5);
        let yaw_s = (-horiz.y).atan2(horiz.x);
        // Sloped strut: use box rotated around local axis (approx with yaw + pitch via Z rotation
        // in a frame aligned to horizontal radial).
        let dy = end.y - start.y;
        let len = (hlen * hlen + dy * dy).sqrt();
        let pitch = dy.atan2(hlen);
        let rot = Mat4::from_rotation_y(yaw_s) * Mat4::from_rotation_z(pitch);
        rm.add_bevel_box(trim, mid, Vec3::new(len * 0.5, 0.32, 0.46), 0.04, &rot);
    }

    // Crossing tower + octagonal central spire (total ~72 m above cathedral base).
    let cz = 2.0f32;
    rm.add_box(stone, Vec3::new(-4.2, by + 18.0, cz - 4.2), Vec3::new(4.2, by + 41.0, cz + 4.2));
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            rm.add_box(trim, Vec3::new(sx * 4.2 - 0.36, by + 18.0, cz + sz * 4.2 - 0.36), Vec3::new(sx * 4.2 + 0.36, by + 41.5, cz + sz * 4.2 + 0.36));
        }
    }
    for yb in [18.0f32, 27.5, 36.5, 40.4] {
        rm.add_box(trim, Vec3::new(-4.45, by + yb, cz - 4.45), Vec3::new(4.45, by + yb + 0.38, cz + 4.45));
    }
    // Paired belfry lancets on all four faces of the crossing tower.
    for face in 0..4 {
        let (normal, right, off) = match face {
            0 => (Vec3::X, Vec3::NEG_Z, Vec3::new(4.25, 0.0, cz)),
            1 => (Vec3::NEG_X, Vec3::Z, Vec3::new(-4.25, 0.0, cz)),
            2 => (Vec3::Z, Vec3::X, Vec3::new(0.0, 0.0, cz + 4.25)),
            _ => (Vec3::NEG_Z, Vec3::NEG_X, Vec3::new(0.0, 0.0, cz - 4.25)),
        };
        for u in [-1.35f32, 1.35] {
            let base = off + right * u + Vec3::Y * by;
            let _ = base;
            let base = Vec3::new(off.x + right.x * u, by + 29.5, off.z + right.z * u);
            add_gothic_lancet(&mut rm, stone, trim, stained, base, right, normal, 2.0, 6.4);
        }
        let base = Vec3::new(off.x, by + 21.0, off.z);
        add_gothic_lancet(&mut rm, stone, trim, stained, base, right, normal, 3.0, 5.0);
    }
    // Battlements + corner pinnacles on the crossing tower.
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let px = sx * 3.9;
            let pz = cz + sz * 3.9;
            rm.add_frustum(stone, Vec3::new(px, by + 41.3, pz), 0.75, 0.16, 3.4, 4);
            rm.add_cone(trim, Vec3::new(px, by + 44.7, pz), 0.18, 0.9, 4);
        }
    }
    for i in 0..4 {
        let x0 = -4.2 + i as f32 * 2.1;
        for sz in [-4.2f32, 4.2] {
            rm.add_box(stone, Vec3::new(x0, by + 41.2, cz + sz - 0.28), Vec3::new(x0 + 1.05, by + 42.4, cz + sz + 0.28));
        }
        let z0 = cz - 4.2 + i as f32 * 2.1;
        for sx in [-4.2f32, 4.2] {
            rm.add_box(stone, Vec3::new(sx - 0.28, by + 41.2, z0), Vec3::new(sx + 0.28, by + 42.4, z0 + 1.05));
        }
    }
    // Octagonal drum + tall ribbed spire (to local y ~72) + cross finial.
    rm.add_cyl(stone, Vec3::new(0.0, by + 41.0, cz), 3.55, 3.2, 8);
    rm.add_cyl(trim, Vec3::new(0.0, by + 44.1, cz), 3.78, 0.35, 8);
    let spire_top = by + 71.0;
    let mut y = by + 44.4;
    let mut r = 3.35f32;
    let stages = 6usize;
    let stage_h = (spire_top - y) / stages as f32;
    for i in 0..stages {
        let r_next = r * (1.0 - (i as f32 + 1.0) / stages as f32 * 0.94);
        rm.add_frustum(roof_slot, Vec3::new(0.0, y, cz), r, r_next.max(0.06), stage_h + 0.06, 8);
        // Stone ribs along the spire corners.
        for k in 0..8 {
            let a = TAU * (k as f32 + 0.5) / 8.0;
            let p0 = Vec3::new(a.cos() * r, y, cz + a.sin() * r);
            let p1 = Vec3::new(a.cos() * r_next, y + stage_h, cz + a.sin() * r_next);
            let mid = (p0 + p1) * 0.5;
            let d = p1 - p0;
            let len = d.length().max(0.2);
            let yaw_r = (-d.z).atan2(d.x);
            let pitch = d.y.atan2(Vec2::new(d.x, d.z).length());
            let rot = Mat4::from_rotation_y(yaw_r) * Mat4::from_rotation_z(pitch);
            rm.add_bevel_box(trim, mid, Vec3::new(len * 0.5, 0.10, 0.12), 0.02, &rot);
        }
        y += stage_h;
        r = r_next;
    }
    rm.add_cyl(trim, Vec3::new(0.0, spire_top, cz), 0.16, 0.9, 6);
    rm.add_box(trim, Vec3::new(-0.55, by + 72.25, cz - 0.08), Vec3::new(0.55, by + 72.48, cz + 0.08));
    rm.add_box(trim, Vec3::new(-0.08, by + 71.9, cz - 0.08), Vec3::new(0.08, by + 73.7, cz + 0.08));

    // Front facade gable wall + grand pointed portal + rose window + twin bell towers.
    rm.add_box(stone, Vec3::new(-6.5, by, 14.1), Vec3::new(6.5, by + 18.0, 14.9));
    rm.add_tri(
        stone,
        [Vec3::new(-6.5, by + 18.0, 14.5), Vec3::new(0.0, by + 25.4, 14.5), Vec3::new(6.5, by + 18.0, 14.5)],
        Vec3::Z,
    );
    // Gable rose window.
    add_gothic_rose(
        &mut rm,
        stone,
        trim,
        stained,
        Vec3::new(0.0, by + 13.4, 14.98),
        Vec3::X,
        Vec3::Z,
        3.05,
    );
    // Recessed pointed portal with wooden double doors and iron strapwork.
    rm.add_box(trim, Vec3::new(-3.2, by, 14.9), Vec3::new(-2.45, by + 8.6, 15.45));
    rm.add_box(trim, Vec3::new(2.45, by, 14.9), Vec3::new(3.2, by + 8.6, 15.45));
    for k in 0..6 {
        let t0 = k as f32 / 6.0;
        let t1 = (k + 1) as f32 / 6.0;
        for sx in [-1.0f32, 1.0] {
            let x0 = sx * (3.2 - 0.75 * t0);
            let x1 = sx * (3.2 - 0.75 * t1);
            let y0 = by + 8.6 + 2.6 * t0.powf(0.9);
            let y1 = by + 8.6 + 2.6 * t1.powf(0.9);
            let (xa, xb) = if x0 < x1 { (x0, x1) } else { (x1, x0) };
            let (ya, yb) = if y0 < y1 { (y0, y1) } else { (y1, y0) };
            rm.add_box(trim, Vec3::new(xa, ya, 14.9), Vec3::new(xb.max(xa + 0.18), yb.max(ya + 0.18), 15.42));
        }
    }
    rm.add_box(trim, Vec3::new(-2.9, by + 11.1, 14.9), Vec3::new(2.9, by + 11.55, 15.55));
    // Dark portal recess + timber doors.
    rm.add_box(wood, Vec3::new(-2.3, by, 15.0), Vec3::new(0.0, by + 7.9, 15.32));
    rm.add_box(wood, Vec3::new(0.0, by, 15.0), Vec3::new(2.3, by + 7.9, 15.32));
    rm.add_tri(wood, [Vec3::new(-2.3, by + 7.9, 15.32), Vec3::new(0.0, by + 10.0, 15.32), Vec3::new(-2.3, by + 10.0, 15.32)], Vec3::Z);
    rm.add_tri(wood, [Vec3::new(2.3, by + 7.9, 15.32), Vec3::new(2.3, by + 10.0, 15.32), Vec3::new(0.0, by + 10.0, 15.32)], Vec3::Z);
    for k in 0..5 {
        let yy = by + 1.1 + k as f32 * 1.45;
        rm.add_box(iron, Vec3::new(-2.25, yy - 0.10, 15.34), Vec3::new(2.25, yy + 0.10, 15.40));
    }
    rm.add_box(iron, Vec3::new(-0.09, by + 0.2, 15.34), Vec3::new(0.09, by + 9.6, 15.42));
    for sx in [-1.0f32, 1.0] {
        rm.add_box(trim, Vec3::new(sx * 3.05 - 0.22, by, 15.4), Vec3::new(sx * 3.05 + 0.22, by + 9.0, 15.95));
        rm.add_bevel_box(trim, Vec3::new(sx * 3.05, by + 9.2, 15.7), Vec3::new(0.34, 0.24, 0.42), 0.04, &Mat4::IDENTITY);
    }
    // Twin square Gothic bell towers.
    for sx in [-1.0f32, 1.0] {
        let tx = sx * 10.2;
        let tz = 13.0;
        let half = 2.9f32;
        rm.add_box(stone, Vec3::new(tx - half, by, tz - half), Vec3::new(tx + half, by + 38.5, tz + half));
        // Heavy battered plinth.
        rm.add_bevel_box(trim, Vec3::new(tx, by + 1.2, tz), Vec3::new(half + 0.35, 1.2, half + 0.35), 0.05, &Mat4::IDENTITY);
        // Corner buttress strips and string courses.
        for cx in [-1.0f32, 1.0] {
            for cz in [-1.0f32, 1.0] {
                rm.add_box(trim, Vec3::new(tx + cx * half - 0.28, by + 2.0, tz + cz * half - 0.28), Vec3::new(tx + cx * half + 0.28, by + 38.5, tz + cz * half + 0.28));
            }
        }
        for yb in [9.5f32, 19.0, 28.5, 37.8] {
            rm.add_box(trim, Vec3::new(tx - half - 0.20, by + yb, tz - half - 0.20), Vec3::new(tx + half + 0.20, by + yb + 0.40, tz + half + 0.20));
        }
        // Front belfry + lower lancets (face z+).
        let front_n = Vec3::Z;
        add_gothic_lancet(&mut rm, stone, trim, stained, Vec3::new(tx, by + 21.0, tz + half + 0.03), Vec3::X, front_n, 1.5, 6.2);
        add_gothic_lancet(&mut rm, stone, trim, stained, Vec3::new(tx, by + 5.0, tz + half + 0.03), Vec3::X, front_n, 1.3, 5.6);
        // Belfry louvered opening.
        rm.add_box(stone, Vec3::new(tx - 1.15, by + 30.0, tz + half - 0.02), Vec3::new(tx + 1.15, by + 36.4, tz + half + 0.12));
        rm.add_box(trim, Vec3::new(tx - 1.30, by + 29.8, tz + half + 0.10), Vec3::new(tx + 1.30, by + 30.15, tz + half + 0.26));
        rm.add_box(trim, Vec3::new(tx - 1.30, by + 36.25, tz + half + 0.10), Vec3::new(tx + 1.30, by + 36.6, tz + half + 0.26));
        for k in 0..4 {
            let ly = by + 31.0 + k as f32 * 1.25;
            rm.add_bevel_box(trim, Vec3::new(tx, ly, tz + half + 0.22), Vec3::new(0.95, 0.10, 0.16), 0.03, &Mat4::from_rotation_x(0.5));
        }
        // Side (outer X) lancets.
        let side_n = Vec3::new(sx, 0.0, 0.0);
        add_gothic_lancet(&mut rm, stone, trim, stained, Vec3::new(tx + sx * (half + 0.03), by + 21.0, tz), Vec3::Z, side_n, 1.4, 6.0);
        add_gothic_lancet(&mut rm, stone, trim, stained, Vec3::new(tx + sx * (half + 0.03), by + 5.4, tz), Vec3::Z, side_n, 1.2, 5.4);
        // Crenellated parapet + corner pinnacles.
        rm.add_box(trim, Vec3::new(tx - half - 0.18, by + 38.5, tz - half - 0.18), Vec3::new(tx + half + 0.18, by + 39.0, tz + half + 0.18));
        for cx in [-1.0f32, 1.0] {
            for cz in [-1.0f32, 1.0] {
                rm.add_box(stone, Vec3::new(tx + cx * half - 0.34, by + 39.0, tz + cz * half - 0.34), Vec3::new(tx + cx * half + 0.34, by + 41.0, tz + cz * half + 0.34));
                rm.add_frustum(stone, Vec3::new(tx + cx * (half + 0.02), by + 39.0, tz + cz * (half + 0.02)), 0.62, 0.14, 2.8, 4);
                rm.add_cone(trim, Vec3::new(tx + cx * (half + 0.02), by + 41.8, tz + cz * (half + 0.02)), 0.16, 0.7, 4);
            }
        }
        // Steep octagonal spire with stone ribs + cross finial.
        let sp_base = by + 40.6;
        rm.add_cyl(stone, Vec3::new(tx, by + 39.2, tz), 2.2, 1.5, 8);
        rm.add_frustum(roof_slot, Vec3::new(tx, sp_base, tz), 2.35, 0.07, 9.4, 8);
        for k in 0..8 {
            let a = TAU * (k as f32 + 0.5) / 8.0;
            let p0 = Vec3::new(tx + a.cos() * 2.35, sp_base, tz + a.sin() * 2.35);
            let p1 = Vec3::new(tx + a.cos() * 0.12, sp_base + 9.4, tz + a.sin() * 0.12);
            let mid = (p0 + p1) * 0.5;
            let d = p1 - p0;
            let len = d.length();
            let yaw_r = (-d.z).atan2(d.x);
            let pitch = d.y.atan2(Vec2::new(d.x, d.z).length());
            let rot = Mat4::from_rotation_y(yaw_r) * Mat4::from_rotation_z(pitch);
            rm.add_bevel_box(trim, mid, Vec3::new(len * 0.5, 0.08, 0.10), 0.02, &rot);
        }
        rm.add_cyl(trim, Vec3::new(tx, sp_base + 9.4, tz), 0.10, 1.0, 6);
        rm.add_box(trim, Vec3::new(tx - 0.42, sp_base + 10.1, tz - 0.06), Vec3::new(tx + 0.42, sp_base + 10.28, tz + 0.06));
        rm.add_box(trim, Vec3::new(tx - 0.06, sp_base + 9.9, tz - 0.06), Vec3::new(tx + 0.06, sp_base + 11.1, tz + 0.06));
    }

    // Nave flying buttresses: piers planted on podium, struts into upper clerestory wall.
    for sx in [-1.0f32, 1.0] {
        for z in [-10.5f32, -5.2, 9.2] {
            let pier_x = sx * 13.0;
            add_flying_buttress(
                &mut rm,
                stone,
                trim,
                roof_slot,
                Vec3::new(pier_x, by, z),
                sx * 6.85,
                by + 17.1,
                sx,
                z,
            );
        }
    }

    push_unique_slot_meshes(unique, rm);

    // ---------------- Colliders for the cathedral hull ----------------
    let hull = |x0: f32, x1: f32, y0: f32, y1: f32, z0: f32, z1: f32, out: &mut Vec<ColliderBox>| {
        out.push(ColliderBox::new(
            Vec3::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, (z0 + z1) * 0.5),
            Vec3::new((x1 - x0) * 0.5, (y1 - y0) * 0.5, (z1 - z0) * 0.5),
            0.0,
        ));
    };
    hull(-6.5, 6.5, by, by + 25.5, -13.5, 14.9, colliders);
    hull(-19.5, 19.5, by, by + 22.4, -3.0, 7.0, colliders);
    hull(-6.8, 6.8, by, by + 23.8, -20.0, -13.5, colliders);
    hull(-13.1, -7.3, by, by + 51.8, 10.1, 15.9, colliders);
    hull(7.3, 13.1, by, by + 51.8, 10.1, 15.9, colliders);
    hull(-4.2, 4.2, by + 18.0, by + 72.5, cz - 4.2, cz + 4.2, colliders);
    hull(-11.5, -6.5, by, by + 9.2, -10.3, 11.6, colliders);
    hull(6.5, 11.5, by, by + 9.2, -10.3, 11.6, colliders);

    // Warm beacon / facade lights.
    let top_l = Vec3::new(0.0, by + 39.0, cz);
    lights.push(CityLight {
        pos: top_l,
        position: top_l,
        color: rule.beacon_color,
        intensity: rule.light_intensity,
        radius: 42.0,
        flicker: 0.05,
        district: 0,
    });
    let portal_l = Vec3::new(0.0, by + 5.5, 17.0);
    lights.push(CityLight {
        pos: portal_l,
        position: portal_l,
        color: [1.0, 0.68, 0.34],
        intensity: 1.8,
        radius: 16.0,
        flicker: 0.08,
        district: 0,
    });

    // Landmark waypoints.
    let district = district_for(site, 0.0).unwrap_or(0) as u8;
    let entrance_z = phz + steps as f32 * tread + 1.2;
    let entrance_y = height(0.0, entrance_z).max(foot_ground) + 0.06;
    waypoints.push(WalkWaypoint {
        name: "landmark_entrance".into(),
        kind: WaypointKind::Landmark,
        district,
        position: Vec3::new(0.0, entrance_y, entrance_z),
        pos: Vec3::new(0.0, entrance_y, entrance_z),
        yaw: PI,
    });
    // Building record (corners follow terrain for grounding invariants).
    let mut corners_world = [[0.0f32; 3]; 4];
    let corner_data = [
        Vec2::new(-phx, -phz),
        Vec2::new(phx, -phz),
        Vec2::new(phx, phz),
        Vec2::new(-phx, phz),
    ];
    let mut corner_y = [0.0f32; 4];
    for (i, c) in corner_data.iter().enumerate() {
        let h = height(c.x, c.y);
        corner_y[i] = h;
        corners_world[i] = [c.x, h, c.y];
    }
    let lowest_corner = corner_y.iter().copied().fold(f32::INFINITY, f32::min);
    buildings.push(CityBuilding {
        name: rule.name.clone(),
        archetype_index: rule.archetype_index,
        archetype: rule.archetype_index,
        district: 0,
        center: [0.0, 0.0],
        base_y,
        yaw: 0.0,
        footprint_m: [phx * 2.0, phz * 2.0],
        height_m: 72.0,
        stories: 5,
        seed: site.seed ^ 0x1A4D_4A2C,
        foundation_depth_m: foundation_depth,
        foundation_bottom_world: foundation_bottom,
        lowest_terrain_corner: lowest_corner,
        footprint_corners_world: corners_world,
        corner_terrain_y: corner_y,
        kit_mesh: 0,
        enterable: false,
    });
}


fn accent_slot_for(arch: &ArchitectureBlueprint) -> MatSlot {
    if facade_neon(arch) {
        arch.ground_facade.accent_mat
    } else {
        arch.upper_facade.window_mat
    }
}

// ================================================================================================
// Perimeter wall
// ================================================================================================

fn build_perimeter_wall(
    site: &SiteBlueprint,
    wall: &PerimeterWallRule,
    height: &dyn Fn(f32, f32) -> f32,
    unique: &mut Vec<(MatSlot, MeshData)>,
    colliders: &mut Vec<ColliderBox>,
) {
    let half = site.extent_m * 0.5;
    let mut rm = SlotMeshes::new();
    let h = wall.height_m.max(2.0);
    let th = wall.thickness_m.clamp(0.8, 4.0);
    let mat = wall.material;
    let trim = wall.trim_material;
    match wall.style {
        PerimeterStyle::IndustrialBarrier => {
            let wall_half = half - 5.5;
            let gate = wall.gate_width_m.min(site.extent_m * 0.25);
            let gate_half = gate * 0.5;
            let sides = [
                (Vec2::new(-wall_half, -wall_half), Vec2::new(wall_half, -wall_half)),
                (Vec2::new(wall_half, -wall_half), Vec2::new(wall_half, wall_half)),
                (Vec2::new(wall_half, wall_half), Vec2::new(-wall_half, wall_half)),
                (Vec2::new(-wall_half, wall_half), Vec2::new(-wall_half, -wall_half)),
            ];
            for (si, (a, b)) in sides.into_iter().enumerate() {
                let d = b - a;
                let len = d.length();
                let dir = d / len;
                let side_mid = (a + b) * 0.5;
                let n_seg = ((len / 7.2).ceil() as i32).max(2);
                for k in 0..n_seg {
                    let t0 = k as f32 / n_seg as f32;
                    let t1 = (k + 1) as f32 / n_seg as f32;
                    let seg_a = a + d * t0;
                    let seg_b = a + d * t1;
                    let mid = (seg_a + seg_b) * 0.5;
                    if (mid - side_mid).length() < gate_half + 0.5 {
                        continue;
                    }
                    let yaw = (-dir.y).atan2(dir.x);
                    let rot = rot_y(yaw);
                    let ha = height(seg_a.x, seg_a.y);
                    let hb = height(seg_b.x, seg_b.y);
                    let base = ha.min(hb) - 1.4;
                    let top = ha.max(hb) + h;
                    let seg_len = (seg_b - seg_a).length();
                    let center = Vec3::new(mid.x, (base + top) * 0.5, mid.y);
                    // Massive poured-concrete megawall segment with battered base.
                    rm.add_bevel_box(mat, center, Vec3::new(seg_len * 0.5 + 0.02, (top - base) * 0.5, th * 0.5), 0.0, &rot);
                    rm.add_bevel_box(
                        mat,
                        Vec3::new(mid.x, base + 0.9, mid.y),
                        Vec3::new(seg_len * 0.5 + 0.05, 0.9, th * 0.5 + 0.45),
                        0.0,
                        &rot,
                    );
                    // Chamfered heavy coping cap + recessed shadow channel.
                    rm.add_bevel_box(trim, Vec3::new(mid.x, top + 0.28, mid.y), Vec3::new(seg_len * 0.5 + 0.08, 0.30, th * 0.5 + 0.30), 0.0, &rot);
                    rm.add_box(
                        trim,
                        Vec3::new(mid.x, top - 1.55, mid.y) - rot.transform_vector3(Vec3::new(seg_len * 0.5, 0.14, th * 0.5 + 0.05)),
                        Vec3::new(mid.x, top - 1.27, mid.y) + rot.transform_vector3(Vec3::new(seg_len * 0.5, 0.0, th * 0.5 + 0.05)),
                    );
                    // Structural vertical fins + conduit tray along the wall top.
                    for fin_t in [0.0f32, 0.5] {
                        let fp = seg_a + (seg_b - seg_a) * fin_t;
                        rm.add_bevel_box(
                            trim,
                            Vec3::new(fp.x, base + (top - base) * 0.55, fp.y),
                            Vec3::new(0.42, (top - base) * 0.45, th * 0.5 + 0.42),
                            0.0,
                            &rot,
                        );
                    }
                    let tray_c = Vec3::new(mid.x, top + 1.15, mid.y);
                    rm.add_box(
                        trim,
                        tray_c - rot.transform_vector3(Vec3::new(seg_len * 0.5, 0.10, 0.14)),
                        tray_c + rot.transform_vector3(Vec3::new(seg_len * 0.5, 0.10, 0.14)),
                    );
                    colliders.push(ColliderBox::new(center, Vec3::new(seg_len * 0.5, (top - base) * 0.5, th * 0.5), yaw));
                    // Bastion megatowers at spacing intervals.
                    let spacing = wall.bastion_spacing_m.max(20.0);
                    if (k as f32 * (len / n_seg as f32) / spacing) as i32
                        != ((k + 1) as f32 * (len / n_seg as f32) / spacing) as i32
                    {
                        let br = wall.bastion_radius_m.clamp(1.8, 5.0);
                        let btop = top + wall.bastion_height_m.max(4.0);
                        let bc = Vec3::new(mid.x, (base + btop) * 0.5, mid.y);
                        rm.add_bevel_box(mat, bc, Vec3::new(br, (btop - base) * 0.5, br), 0.0, &rot);
                        rm.add_bevel_box(trim, Vec3::new(mid.x, btop + 0.3, mid.y), Vec3::new(br + 0.45, 0.35, br + 0.45), 0.0, &rot);
                        // Twin industrial exhaust stacks silhouette.
                        for sx in [-0.45f32, 0.45] {
                            let sp = Vec3::new(mid.x, btop + 0.6, mid.y) + rot.transform_vector3(Vec3::new(sx * br, 0.0, 0.0));
                            rm.add_cyl(trim, sp, 0.52, 7.5, 8);
                            rm.add_cyl(mat, sp + Vec3::Y * 7.5, 0.62, 0.55, 8);
                        }
                        colliders.push(ColliderBox::new(
                            Vec3::new(mid.x, (base + btop) * 0.5, mid.y),
                            Vec3::new(br + 0.25, (btop - base) * 0.5, br + 0.25),
                            yaw,
                        ));
                    }
                    if si == 0 && k == 1 {
                        // keep builder branch side-agnostic
                    }
                }
                // Heavy megawall gate portal.
                let side_mid = (a + b) * 0.5;
                let gh = wall.gate_height_m.max(3.0);
                let gy = height(side_mid.x, side_mid.y);
                let yaw_s = (-dir.y).atan2(dir.x);
                let rot_s = rot_y(yaw_s);
                for sgn in [-1.0f32, 1.0] {
                    let p = side_mid + dir * (sgn * (gate_half + 0.5));
                    rm.add_bevel_box(mat, Vec3::new(p.x, gy + gh * 0.5, p.y), Vec3::new(1.15, gh * 0.5 + 1.2, th * 0.68), 0.0, &rot_s);
                    rm.add_bevel_box(trim, Vec3::new(p.x, gy + gh + 1.35, p.y), Vec3::new(1.35, 0.28, th * 0.68 + 0.25), 0.0, &rot_s);
                    colliders.push(ColliderBox::new(Vec3::new(p.x, gy + gh * 0.5, p.y), Vec3::new(1.15, gh * 0.5 + 1.2, th * 0.68), yaw_s));
                }
                let qmid = side_mid;
                rm.add_bevel_box(trim, Vec3::new(qmid.x, gy + gh + 1.1, qmid.y), Vec3::new(gate_half + 1.0, 0.55, th * 0.72), 0.0, &rot_s);
                // Overhead sign gantry arm (unlit steel) extending over the approach.
                rm.add_box(
                    trim,
                    Vec3::new(qmid.x, gy + gh + 2.3, qmid.y) - rot_s.transform_vector3(Vec3::new(gate_half * 0.7, 0.12, 0.9)),
                    Vec3::new(qmid.x, gy + gh + 2.54, qmid.y) + rot_s.transform_vector3(Vec3::new(gate_half * 0.7, 0.0, 0.9)),
                );
            }
        }
        PerimeterStyle::StoneCurtainWall => {
            let radius = half - 8.0;
            let n_seg = 112usize;
            let gate_angles = [0.0f32, FRAC_PI_2, PI, PI * 1.5];
            let gate_half_arc = wall.gate_width_m * 0.5 / radius.max(1.0);
            let gate_h = wall.gate_height_m.max(4.0);
            for k in 0..n_seg {
                let a0 = TAU * k as f32 / n_seg as f32;
                let a1 = TAU * (k + 1) as f32 / n_seg as f32;
                let amid = (a0 + a1) * 0.5;
                let mut is_gate = false;
                for ga in gate_angles {
                    let d_ang = (amid - ga + PI).rem_euclid(TAU) - PI;
                    if d_ang.abs() < gate_half_arc {
                        is_gate = true;
                    }
                }
                if is_gate {
                    continue;
                }
                let p0 = Vec2::new(a0.cos() * radius, a0.sin() * radius);
                let p1 = Vec2::new(a1.cos() * radius, a1.sin() * radius);
                let d = p1 - p0;
                let len = d.length();
                let dir = d / len;
                let mid = (p0 + p1) * 0.5;
                let yaw = (-dir.y).atan2(dir.x);
                let rot = rot_y(yaw);
                let ya = height(p0.x, p0.y);
                let yb = height(p1.x, p1.y);
                let base = ya.min(yb) - 1.6;
                let top = ya.max(yb) + h;
                let center = Vec3::new(mid.x, (base + top) * 0.5, mid.y);
                // Battered stone curtain wall body.
                rm.add_bevel_box(mat, center, Vec3::new(len * 0.5 + 0.06, (top - base) * 0.5, th * 0.5), 0.0, &rot);
                rm.add_bevel_box(mat, Vec3::new(mid.x, base + 0.65, mid.y), Vec3::new(len * 0.5 + 0.06, 0.65, th * 0.5 + 0.34), 0.0, &rot);
                // Masonry string courses.
                rm.add_bevel_box(trim, Vec3::new(mid.x, top - 0.55, mid.y), Vec3::new(len * 0.5 + 0.05, 0.16, th * 0.5 + 0.22), 0.0, &rot);
                rm.add_bevel_box(trim, Vec3::new(mid.x, base + (top - base) * 0.5, mid.y), Vec3::new(len * 0.5 + 0.04, 0.11, th * 0.5 + 0.14), 0.0, &rot);
                // Wall-walk parapet + crenellation merlons on the outer edge.
                let parapet_h = if wall.crenellated { 0.90 } else { 0.45 };
                let outward = Vec3::new(amid.cos(), 0.0, amid.sin());
                let inward = -outward;
                for edge in [outward, inward] {
                    let pc = Vec3::new(mid.x, top + parapet_h * 0.5, mid.y) + edge * (th * 0.5 - 0.30);
                    rm.add_bevel_box(mat, pc, Vec3::new(len * 0.5 + 0.04, parapet_h * 0.5, 0.32), 0.0, &rot);
                }
                if wall.crenellated {
                    let merlons = ((len / 1.7).floor() as i32).max(1);
                    for m in 0..merlons {
                        if m % 2 == 1 {
                            continue;
                        }
                        let u = -len * 0.5 + len * (m as f32 + 0.5) / merlons as f32;
                        let local = Vec3::new(u, 0.0, 0.0);
                        let wp = Vec3::new(mid.x, top + parapet_h + 0.44, mid.y)
                            + rot.transform_vector3(local)
                            + outward * (th * 0.5 - 0.30);
                        rm.add_box(mat, wp - Vec3::new(0.42, 0.44, 0.36), wp + Vec3::new(0.42, 0.44, 0.36));
                    }
                }
                // Buttress pier every third segment with a sloping stone weather cap.
                if k % 3 == 0 {
                    let bp = Vec3::new(mid.x, base + (top - base) * 0.40, mid.y) + outward * (th * 0.5 + 0.55);
                    rm.add_bevel_box(mat, bp, Vec3::new(0.75, (top - base) * 0.40, 0.62), 0.0, &rot_y(amid));
                    rm.add_frustum(trim, bp + Vec3::Y * ((top - base) * 0.40), 0.72, 0.16, 1.0, 4);
                }
                colliders.push(ColliderBox::new(center, Vec3::new(len * 0.5, (top - base) * 0.5, th * 0.5), yaw));
            }
            // Fortified twin-tower gatehouses at the four cardinal breaches.
            let tower_half = 3.4f32;
            let open_half = gate_h + 0.4; // not used directly; opening determined by corridor clearance
            let _ = open_half;
            let open_clear = 8.6f32;
            for ga in gate_angles {
                let dir = Vec2::new(ga.cos(), ga.sin());
                let tangent = Vec2::new(-ga.sin(), ga.cos());
                let gy = height(dir.x * radius, dir.y * radius);
                let tower_h = gate_h + 7.0;
                for sgn in [-1.0f32, 1.0] {
                    let pos = dir * radius + tangent * (sgn * (open_clear + tower_half));
                    let p3 = Vec3::new(pos.x, 0.0, pos.y);
                    // Tower body with stepped battered base.
                    rm.add_bevel_box(mat, p3 + Vec3::Y * (gy + tower_h * 0.5 - 1.0), Vec3::new(tower_half, tower_h * 0.5 + 1.0, tower_half), 0.04, &Mat4::IDENTITY);
                    rm.add_bevel_box(trim, p3 + Vec3::Y * (gy + 1.0), Vec3::new(tower_half + 0.42, 1.5, tower_half + 0.42), 0.05, &Mat4::IDENTITY);
                    for yb in [gy + 5.0, gy + gate_h + 1.5, gy + tower_h - 0.8] {
                        rm.add_bevel_box(trim, p3 + Vec3::Y * yb, Vec3::new(tower_half + 0.26, 0.24, tower_half + 0.26), 0.04, &Mat4::IDENTITY);
                    }
                    // Crenellated parapet around the square tower top.
                    for side_i in 0..4 {
                        let (nx, nz) = match side_i {
                            0 => (1.0f32, 0.0f32),
                            1 => (-1.0, 0.0),
                            2 => (0.0, 1.0),
                            _ => (0.0, -1.0),
                        };
                        for m in 0..3 {
                            if m == 1 && side_i % 2 == 0 {
                                continue;
                            }
                            let off_t = (m as f32 - 1.0) * 2.0;
                            let cx = pos.x + nx * (tower_half - 0.30) + if nx == 0.0 { off_t } else { 0.0 };
                            let cz = pos.y + nz * (tower_half - 0.30) + if nz == 0.0 { off_t } else { 0.0 };
                            rm.add_box(
                                mat,
                                Vec3::new(cx - if nx == 0.0 { 0.82 } else { 0.36 }, gy + tower_h + 0.35, cz - if nz == 0.0 { 0.82 } else { 0.36 }),
                                Vec3::new(cx + if nx == 0.0 { 0.82 } else { 0.36 }, gy + tower_h + 1.45, cz + if nz == 0.0 { 0.82 } else { 0.36 }),
                            );
                        }
                    }
                    // Corner bartizan turrets with conical slate caps.
                    for cx in [-1.0f32, 1.0] {
                        for cz in [-1.0f32, 1.0] {
                            let bx = pos.x + cx * (tower_half - 0.25);
                            let bz = pos.y + cz * (tower_half - 0.25);
                            rm.add_cyl(trim, Vec3::new(bx, gy + tower_h - 1.8, bz), 0.72, 3.1, 8);
                            rm.add_cyl(trim, Vec3::new(bx, gy + tower_h + 1.3, bz), 0.84, 0.28, 8);
                            rm.add_cone(trim, Vec3::new(bx, gy + tower_h + 1.58, bz), 0.82, 1.9, 8);
                        }
                    }
                    // Tall arrow-slit windows with warm steel frames.
                    let face_n = if (pos - dir * radius).dot(tangent).abs() > 0.1 {
                        Vec2::new(-tangent.x * sgn, -tangent.y * sgn)
                    } else {
                        dir
                    };
                    let _ = face_n;
                    // Dark arrow slits on front and rear faces.
                    for yy in [gy + tower_h * 0.45, gy + tower_h * 0.76] {
                        for side_n in [-1.0f32, 1.0] {
                            let wp = p3 + Vec3::new(dir.x, 0.0, dir.y) * (tower_half + 0.06) * side_n + Vec3::Y * yy;
                            rm.add_box(trim, wp - Vec3::new(0.30, 1.05, 0.30), wp + Vec3::new(0.30, 1.05, 0.30));
                        }
                    }
                    colliders.push(ColliderBox::new(
                        p3 + Vec3::Y * (gy + tower_h * 0.5),
                        Vec3::new(tower_half + 0.25, tower_h * 0.5 + 1.0, tower_half + 0.25),
                        0.0,
                    ));
                }
                // Heavy gate arch/lintel spanning the twin towers + raised portcullis teeth.
                let gq = dir * radius;
                let rot_g = rot_y((-tangent.y).atan2(tangent.x));
                rm.add_bevel_box(trim, Vec3::new(gq.x, gy + gate_h + 1.1, gq.y), Vec3::new(open_clear + 0.4, 0.85, th * 0.62), 0.05, &rot_g);
                rm.add_bevel_box(mat, Vec3::new(gq.x, gy + gate_h + 2.15, gq.y), Vec3::new(open_clear * 0.82, 0.55, th * 0.55), 0.04, &rot_g);
                for tooth in 0..7 {
                    let u = -open_clear * 0.76 + open_clear * 1.52 * tooth as f32 / 6.0;
                    let tp = Vec2::new(gq.x, gq.y) + tangent * u;
                    rm.add_box(
                        trim,
                        Vec3::new(tp.x - 0.12, gy + gate_h - 1.0, tp.y - 0.12),
                        Vec3::new(tp.x + 0.12, gy + gate_h + 0.35, tp.y + 0.12),
                    );
                }
                // Heraldic keystone block on the gate arch.
                rm.add_bevel_box(trim, Vec3::new(gq.x, gy + gate_h + 1.75, gq.y), Vec3::new(0.62, 0.70, 0.42), 0.05, &rot_g);
            }
        }
    }
    push_unique_slot_meshes(unique, rm);
}

// ================================================================================================
// Elevated bridges / viaducts
// ================================================================================================

#[allow(clippy::too_many_arguments)]
fn build_elevated_bridges(
    site: &SiteBlueprint,
    net: &RoadNetwork,
    height: &dyn Fn(f32, f32) -> f32,
    buildings: &[CityBuilding],
    kit_meshes: &mut Vec<KitMesh>,
    instances: &mut Vec<CityInstance>,
    unique: &mut Vec<(MatSlot, MeshData)>,
    colliders: &mut Vec<ColliderBox>,
    lights: &mut Vec<CityLight>,
    waypoints: &mut Vec<WalkWaypoint>,
) {
    let half = site.extent_m * 0.5;

    // ---------------- Anchored pedestrian skybridges ----------------
    if let Some(rule) = &site.elevated_bridges {
        if rule.kind == BridgeKind::Skybridge {
            let elevation = rule.heights_m.first().copied().unwrap_or(16.0).max(6.0);
            let meshes = build_bridge_meshes(
                rule.kind,
                rule.span_m,
                rule.width_m,
                rule.deck_thickness_m,
                rule.arch_radius_m,
                elevation,
                rule.material,
                rule.trim_material,
                rule.accent_material,
                site.seed ^ 0xB21D6E,
            );
            let mut parts = Vec::new();
            for (slot, mesh) in meshes {
                let aabb = mesh.aabb();
                let idx = kit_meshes.len();
                kit_meshes.push(KitMesh {
                    name: format!("bridge_{}_{}", slot.0, idx),
                    mesh,
                    mat_slot: slot,
                    aabb,
                    local_aabb: aabb,
                });
                let emissive = if slot == rule.accent_material { 1.2 } else { 0.0 };
                parts.push((idx, slot, emissive));
            }
            let span = rule.span_m.max(6.0);
            let deck_w = rule.width_m.max(2.5);
            let mut rng = Rng::new(site.seed ^ 0xB21D6E ^ 0x5555);
            let mut placed_centers: Vec<Vec2> = Vec::new();
            let mut placed_count = 0usize;
            let max_bridges = 28usize;
            let mut seg_order: Vec<&RoadSeg> = net
                .segs
                .iter()
                .filter(|s| {
                    !matches!(
                        s.kind,
                        RoadKind::Diagonal | RoadKind::Ring | RoadKind::Radial
                    )
                })
                .collect();
            seg_order.sort_by_key(|s| match s.kind {
                RoadKind::Alley => 0u8,
                RoadKind::Secondary => 1,
                RoadKind::Arterial => 2,
                _ => 3,
            });
            'seg_loop: for seg in seg_order {
                if seg.kind == RoadKind::Diagonal || seg.kind == RoadKind::Ring || seg.kind == RoadKind::Radial {
                    continue;
                }
                if seg.kind == RoadKind::Alley && seg.half_width * 2.0 > 5.0 {
                    continue;
                }
                let d = seg.b - seg.a;
                let len = d.length();
                if len < if seg.kind == RoadKind::Alley { 20.0 } else { 46.0 } {
                    continue;
                }
                let dir = d / len;
                let side = Vec2::new(-dir.y, dir.x);
                let n_st = ((len / 26.0).floor() as usize).max(2);
                for ck in 0..n_st {
                    if placed_count >= max_bridges {
                        break 'seg_loop;
                    }
                    let t = ((ck as f32 + 0.5) / n_st as f32 + rng.range(-0.03, 0.03)).clamp(0.08, 0.92);
                    let center = seg.a + d * t;
                    let frac = (center.length() / half).min(1.0);
                    let Some(district_idx) = district_for(site, frac) else { continue };
                    let district = &site.districts[district_idx];
                    let want = if seg.kind == RoadKind::Alley {
                        0.72 * rule.density.clamp(0.0, 1.0)
                    } else {
                        (0.17 + district.elevated_walkway_chance.clamp(0.0, 1.0) * 0.28)
                            * rule.density.clamp(0.0, 1.0)
                    };
                    if rng.f32() > want {
                        continue;
                    }
                    if placed_centers.iter().any(|p| (*p - center).length() < 15.0) {
                        continue;
                    }
                    // Find the nearest flanking building on each side of the street.
                    let mut wall_neg: Option<(f32, f32)> = None; // (wall_lat, top_y)
                    let mut wall_pos: Option<(f32, f32)> = None;
                    for b in buildings {
                        if b.enterable {
                            continue;
                        }
                        if b.center[0].abs() < 1.0 && b.center[1].abs() < 1.0 {
                            continue; // landmark
                        }
                        let bc = Vec2::new(b.center[0], b.center[1]);
                        if (bc - center).length() > 34.0 {
                            continue;
                        }
                        let rel = bc - center;
                        let along = rel.dot(dir);
                        if along.abs() > 5.2 {
                            continue;
                        }
                        let lat = rel.dot(side);
                        let (ax, az) = obb_axes(b.yaw);
                        let half_lat = b.footprint_m[0] * 0.5 * ax.dot(side).abs()
                            + b.footprint_m[1] * 0.5 * az.dot(side).abs();
                        let top_y = b.base_y + b.height_m;
                        if lat > 0.5 {
                            let wl = lat - half_lat;
                            if wl > 0.8
                                && wall_pos.map_or(true, |(best, _)| wl < best)
                            {
                                wall_pos = Some((wl, top_y));
                            }
                        } else if lat < -0.5 {
                            let wl = lat + half_lat;
                            if wl < -0.8
                                && wall_neg.map_or(true, |(best, _)| wl > best)
                            {
                                wall_neg = Some((wl, top_y));
                            }
                        }
                    }
                    let (Some((wl_pos, top_pos)), Some((wl_neg, top_neg))) = (wall_pos, wall_neg) else {
                        continue;
                    };
                    let gap = wl_pos - wl_neg;
                    if !(3.4..=22.0).contains(&gap) {
                        continue;
                    }
                    let ground_y = height(center.x, center.y);
                    let heights = if rule.heights_m.is_empty() {
                        vec![16.0f32]
                    } else {
                        rule.heights_m.clone()
                    };
                    let start_idx = placed_count % heights.len();
                    let mut chosen_y: Option<f32> = None;
                    for off in 0..heights.len() {
                        let yh = heights[(start_idx + off) % heights.len()].max(6.0);
                        let wy = ground_y + yh;
                        if wy + 3.2 < top_pos && wy + 3.2 < top_neg {
                            chosen_y = Some(wy);
                            break;
                        }
                    }
                    let Some(bridge_y) = chosen_y else { continue };
                    let total_len = gap + 3.0;
                    let sx = (total_len / span).clamp(0.35, 2.4);
                    let mid_lat = (wl_pos + wl_neg) * 0.5;
                    let bc = center + side * mid_lat;
                    let bridge_yaw = (-side.y).atan2(side.x);
                    let xf = Mat4::from_translation(Vec3::new(bc.x, bridge_y, bc.y))
                        * rot_y(bridge_yaw)
                        * Mat4::from_scale(Vec3::new(sx, 1.0, 1.0));
                    for &(kit_idx, _slot, emissive) in &parts {
                        instances.push(CityInstance {
                            kit_mesh: kit_idx,
                            transform: xf,
                            tint: [0.94, 0.96, 1.0, 1.0],
                            emissive,
                            district: district_idx as u8,
                            cast_shadow: true,
                        });
                    }
                    let half_len = span * sx * 0.5;
                    colliders.push(ColliderBox::new(
                        Vec3::new(bc.x, bridge_y - rule.deck_thickness_m * 0.5, bc.y),
                        Vec3::new(half_len, rule.deck_thickness_m * 0.5 + 0.02, deck_w * 0.5),
                        bridge_yaw,
                    ));
                    for sgn in [-1.0f32, 1.0] {
                        let p = Vec3::new(bc.x, bridge_y + 0.9, bc.y)
                            + rot_y(bridge_yaw).transform_vector3(Vec3::new(0.0, 0.0, sgn * (deck_w * 0.5 - 0.10)));
                        colliders.push(ColliderBox::new(p, Vec3::new(half_len, 0.9, 0.10), bridge_yaw));
                    }
                    // One soft under-deck light per bridge.
                    let lp = Vec3::new(bc.x, bridge_y - 0.8, bc.y);
                    lights.push(CityLight {
                        pos: lp,
                        position: lp,
                        color: rule.light_color,
                        intensity: rule.light_intensity * 0.55,
                        radius: 10.0,
                        flicker: 0.05,
                        district: district_idx as u8,
                    });
                    for sgn in [-0.35f32, 0.0, 0.35] {
                        let wp = Vec3::new(bc.x, bridge_y + 0.04, bc.y)
                            + rot_y(bridge_yaw).transform_vector3(Vec3::new(sgn * span * sx, 0.0, 0.0));
                        waypoints.push(WalkWaypoint {
                            name: format!("skybridge_{}_{}", placed_count, waypoints.len()),
                            kind: WaypointKind::Skybridge,
                            district: district_idx as u8,
                            position: wp,
                            pos: wp,
                            yaw: bridge_yaw,
                        });
                    }
                    placed_centers.push(center);
                    placed_count += 1;
                }
            }
        }
    }

    // ---------------- Grounded elevated highway / monorail viaducts ----------------
    if let Some(rule) = &site.highway_viaducts {
        let elevation = rule.heights_m.first().copied().unwrap_or(10.0).max(5.0);
        let spacing = rule.span_m.max(12.0);
        let deck_w = rule.width_m.max(3.5);
        let deck_t = rule.deck_thickness_m.max(0.4);
        let mut rm = SlotMeshes::new();
        // Two central vertical arterial boulevards (inner ring at ±48 in the preset grid).
        let mut line_positions: Vec<f32> = Vec::new();
        for &(pos, _corr, arterial) in &net.grid_meta {
            if arterial && pos.abs() < 100.0 && !line_positions.iter().any(|p: &f32| (*p - pos).abs() < 1.0) {
                line_positions.push(pos);
            }
        }
        line_positions.sort_by(|a, b| a.total_cmp(b));
        for &line_x in &line_positions {
            // Find the vertical road segment along this avenue for its extent.
            let mut z_min = f32::INFINITY;
            let mut z_max = f32::NEG_INFINITY;
            for s in &net.segs {
                if s.kind == RoadKind::Arterial
                    && (s.a.x - line_x).abs() < 0.5
                    && (s.b.x - line_x).abs() < 0.5
                {
                    z_min = z_min.min(s.a.y.min(s.b.y));
                    z_max = z_max.max(s.a.y.max(s.b.y));
                }
            }
            if !(z_min.is_finite() && z_max.is_finite()) || z_max - z_min < spacing * 1.5 {
                continue;
            }
            let n_spans = (((z_max - z_min) / spacing).round() as usize).max(1);
            let step = (z_max - z_min) / n_spans as f32;
            let mut stations: Vec<(f32, f32, f32)> = Vec::new(); // (z, ground, deck_y)
            for k in 0..=n_spans {
                let z = z_min + step * k as f32;
                let g = height(line_x, z);
                stations.push((z, g, g + elevation));
            }
            let hw = deck_w * 0.5;
            // Continuous deck spans.
            for k in 0..n_spans {
                let (z0, _, y0) = stations[k];
                let (z1, _, y1) = stations[k + 1];
                let zc = (z0 + z1) * 0.5;
                let seg_len = z1 - z0;
                let yc = (y0 + y1) * 0.5;
                let rot = Mat4::IDENTITY;
                // Deck slab.
                rm.add_bevel_box(
                    rule.material,
                    Vec3::new(line_x, yc - deck_t * 0.5, zc),
                    Vec3::new(hw, deck_t * 0.5, seg_len * 0.5 + 0.05),
                    0.04,
                    &rot,
                );
                // Dark steel road-bed plate on top.
                rm.add_box(
                    rule.trim_material,
                    Vec3::new(line_x - hw + 0.35, yc, zc - seg_len * 0.5),
                    Vec3::new(line_x + hw - 0.35, yc + 0.03, zc + seg_len * 0.5),
                );
                // Side girder + concrete jersey barriers + steel handrail.
                for sgn in [-1.0f32, 1.0] {
                    let sx = line_x + sgn * (hw - 0.16);
                    rm.add_box(
                        rule.trim_material,
                        Vec3::new(sx - 0.14, yc - deck_t, zc - seg_len * 0.5),
                        Vec3::new(sx + 0.14, yc + 0.10, zc + seg_len * 0.5),
                    );
                    rm.add_box(
                        rule.material,
                        Vec3::new(sx - 0.20, yc + 0.05, zc - seg_len * 0.5),
                        Vec3::new(sx + 0.20, yc + 0.86, zc + seg_len * 0.5),
                    );
                    rm.add_box(
                        rule.trim_material,
                        Vec3::new(sx - 0.08, yc + 0.86, zc - seg_len * 0.5),
                        Vec3::new(sx + 0.08, yc + 0.98, zc + seg_len * 0.5),
                    );
                    // Thin accent light strip under the fascia.
                    rm.add_box(
                        rule.accent_material,
                        Vec3::new(sx - 0.06, yc - deck_t - 0.14, zc - seg_len * 0.5 + 0.4),
                        Vec3::new(sx + 0.06, yc - deck_t - 0.04, zc + seg_len * 0.5 - 0.4),
                    );
                }
                // Central steel box girder below the deck.
                rm.add_bevel_box(
                    rule.trim_material,
                    Vec3::new(line_x, yc - deck_t - 0.32, zc),
                    Vec3::new(0.95, 0.30, seg_len * 0.5 + 0.04),
                    0.03,
                    &rot,
                );
            }
            // Grounded chamfered concrete T-piers at every station.
            for (si, &(z, ground, deck_y)) in stations.iter().enumerate() {
                let col_top = deck_y - deck_t - 0.62;
                let col_bot = ground - 0.9;
                let col_h = (col_top - col_bot).max(1.0);
                // Base footing plinth.
                rm.add_bevel_box(
                    rule.material,
                    Vec3::new(line_x, ground + 0.42, z),
                    Vec3::new(1.35, 0.72, 1.10),
                    0.06,
                    &Mat4::IDENTITY,
                );
                // Main chamfered column planted into the median.
                rm.add_bevel_box(
                    rule.material,
                    Vec3::new(line_x, (col_top + col_bot) * 0.5, z),
                    Vec3::new(0.86, col_h * 0.5, 0.74),
                    0.05,
                    &Mat4::IDENTITY,
                );
                // Vertical reinforcement ribs.
                for sgn in [-1.0f32, 1.0] {
                    rm.add_box(
                        rule.trim_material,
                        Vec3::new(line_x + sgn * 0.86 - 0.07, ground + 1.2, z - 0.26),
                        Vec3::new(line_x + sgn * 0.86 + 0.07, col_top - 0.2, z + 0.26),
                    );
                }
                // Massive cantilever T-cap beam under the deck spanning the road.
                rm.add_bevel_box(
                    rule.material,
                    Vec3::new(line_x, deck_y - deck_t - 0.40, z),
                    Vec3::new(deck_w * 0.5 + 0.42, 0.42, 0.82),
                    0.05,
                    &Mat4::IDENTITY,
                );
                rm.add_box(
                    rule.trim_material,
                    Vec3::new(line_x - deck_w * 0.5 - 0.44, deck_y - deck_t - 0.80, z - 0.10),
                    Vec3::new(line_x + deck_w * 0.5 + 0.44, deck_y - deck_t - 0.72, z + 0.10),
                );
                // Grounded pier collider.
                colliders.push(ColliderBox::new(
                    Vec3::new(line_x, (col_top + col_bot) * 0.5, z),
                    Vec3::new(0.90, col_h * 0.5, 0.78),
                    0.0,
                ));
                // Warm/cool under-deck lamps every other station.
                if si % 2 == 0 {
                    let lp = Vec3::new(line_x, deck_y - deck_t - 1.4, z);
                    lights.push(CityLight {
                        pos: lp,
                        position: lp,
                        color: rule.light_color,
                        intensity: rule.light_intensity * 0.55,
                        radius: 10.0,
                        flicker: 0.04,
                        district: 0,
                    });
                }
            }
        }
        push_unique_slot_meshes(unique, rm);
    }
}

// ================================================================================================
// Street furniture & props
// ================================================================================================

#[allow(clippy::too_many_arguments)]
fn place_street_props(
    site: &SiteBlueprint,
    net: &RoadNetwork,
    plazas: &[Plaza],
    buildings: &[CityBuilding],
    height: &dyn Fn(f32, f32) -> f32,
    avoid_pts: &[Vec3],
    kits: &BTreeMap<PropKind, PropKitRef>,
    instances: &mut Vec<CityInstance>,
    colliders: &mut Vec<ColliderBox>,
    lights: &mut Vec<CityLight>,
    banners: &mut Vec<BannerAnchor>,
) {
    let sf = &site.street_furniture;
    let half = site.extent_m * 0.5;
    let sidewalk_w = site.sidewalk_width_m.max(1.4);
    let curb_h = site.curb_height_m.clamp(0.06, 0.30);
    let mut rng = Rng::new(site.seed ^ 0xF00D_C0DE);
    let mut light_spacing_counter = 0usize;
    let modern = matches!(
        site.topology,
        StreetTopology::GridWithDiagonals | StreetTopology::MultiLevelBoulevard
    ) || sf.overhead_cables
        || sf.neon_pylons;

    let spawn = |kind: PropKind,
                 pos: Vec3,
                 yaw: f32,
                 district: usize,
                 scale: f32,
                 instances: &mut Vec<CityInstance>,
                 colliders: &mut Vec<ColliderBox>,
                 lights: &mut Vec<CityLight>,
                 banners: &mut Vec<BannerAnchor>,
                 rng: &mut Rng| {
        if avoid_pts.iter().any(|p| (Vec3::new(p.x, pos.y, p.z) - pos).length() < 3.2) {
            return;
        }
        let Some(kit) = kits.get(&kind) else { return };
        let xf = Mat4::from_translation(pos) * rot_y(yaw) * Mat4::from_scale(Vec3::splat(scale));
        let district_rule = site.districts.get(district);
        let tint = [
            rng.range(0.92, 1.04),
            rng.range(0.92, 1.04),
            rng.range(0.92, 1.04),
            1.0,
        ];
        for &(kit_idx, _slot, emissive) in &kit.parts {
            instances.push(CityInstance {
                kit_mesh: kit_idx,
                transform: xf,
                tint,
                emissive,
                district: district as u8,
                cast_shadow: kit.casts_shadow,
            });
        }
        for (lc, lh) in &kit.colliders {
            let wc = xf.transform_point3(*lc);
            colliders.push(ColliderBox::new(
                wc,
                Vec3::new(lh.x * scale, lh.y * scale, lh.z * scale),
                yaw,
            ));
        }
        for (bp, bh, bw) in &kit.banners {
            banners.push(BannerAnchor {
                position: xf.transform_point3(*bp),
                normal: (rot_y(yaw).transform_vector3(Vec3::Z)).normalize_or_zero(),
                height: *bh * scale,
                width: *bw * scale,
            });
        }
        if let (Some(off), Some(d)) = (kit.light_anchor, district_rule) {
            let p = xf.transform_point3(off);
            lights.push(CityLight {
                pos: p,
                position: p,
                color: d.light_color,
                intensity: d.light_intensity,
                radius: 13.0,
                flicker: if kind == PropKind::Brazier { 0.55 } else { 0.08 },
                district: district as u8,
            });
        }
    };

    // ---------------- Along roads ----------------
    for (si, seg) in net.segs.iter().enumerate() {
        let d = seg.b - seg.a;
        let len = d.length();
        if len < 6.0 {
            continue;
        }
        let dir = d / len;
        let side = Vec2::new(-dir.y, dir.x);
        let hw = seg.half_width;
        let yaw_along = (-dir.y).atan2(dir.x);
        let mid = (seg.a + seg.b) * 0.5;
        let mid_frac = (mid.length() / half).min(1.0);
        let district_idx = district_for(site, mid_frac).unwrap_or(0);
        let district = site.districts.get(district_idx);
        let prop_density = district.map(|d| d.street_prop_density).unwrap_or(0.7) * sf.density;

        if seg.kind == RoadKind::Alley {
            // Overhead cables / stone arches spanning the tight alleys.
            let need_half = hw + 0.30;
            let step = if sf.overhead_cables { 26.0f32 } else { 28.0f32 };
            let mut s = 5.0f32;
            while s < len - 4.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let y = height(c.x, c.y);
                let yaw_across = yaw_along + FRAC_PI_2;
                if sf.overhead_cables {
                    if let Some(kit) = kits.get(&PropKind::OverheadConduit) {
                        let scale_x = (need_half / 7.6).clamp(0.30, 2.4);
                        let xf = Mat4::from_translation(Vec3::new(c.x, y, c.y))
                            * rot_y(yaw_across)
                            * Mat4::from_scale(Vec3::new(scale_x, 1.0, 1.0));
                        for &(kit_idx, _slot, emissive) in &kit.parts {
                            instances.push(CityInstance {
                                kit_mesh: kit_idx,
                                transform: xf,
                                tint: [1.0, 1.0, 1.0, 1.0],
                                emissive,
                                district: dist as u8,
                                cast_shadow: true,
                            });
                        }
                        for (lc, lh) in &kit.colliders {
                            let wc = xf.transform_point3(*lc);
                            colliders.push(ColliderBox::new(wc, Vec3::new(lh.x * scale_x, lh.y, lh.z), yaw_across));
                        }
                        let dr = site.districts.get(dist);
                        if let (Some(off), Some(dr)) = (kit.light_anchor, dr) {
                            let p = xf.transform_point3(off);
                            lights.push(CityLight {
                                pos: p,
                                position: p,
                                color: dr.light_color,
                                intensity: dr.light_intensity * 0.55,
                                radius: 10.0,
                                flicker: 0.05,
                                district: dist as u8,
                            });
                        }
                    }
                } else if sf.stone_arches {
                    if let Some(kit) = kits.get(&PropKind::StoneArch) {
                        let scale_x = (need_half / 3.6).clamp(0.55, 2.4);
                        let xf = Mat4::from_translation(Vec3::new(c.x, y, c.y))
                            * rot_y(yaw_across)
                            * Mat4::from_scale(Vec3::new(scale_x, 1.0, 1.0));
                        for &(kit_idx, _slot, emissive) in &kit.parts {
                            instances.push(CityInstance {
                                kit_mesh: kit_idx,
                                transform: xf,
                                tint: [1.0, 0.98, 0.94, 1.0],
                                emissive,
                                district: dist as u8,
                                cast_shadow: true,
                            });
                        }
                        for (lc, lh) in &kit.colliders {
                            let wc = xf.transform_point3(*lc);
                            colliders.push(ColliderBox::new(wc, Vec3::new(lh.x * scale_x, lh.y, lh.z), yaw_across));
                        }
                        if let Some(off) = kit.light_anchor {
                            let p = xf.transform_point3(off);
                            lights.push(CityLight {
                                pos: p,
                                position: p,
                                color: [1.0, 0.56, 0.22],
                                intensity: 1.1,
                                radius: 11.0,
                                flicker: 0.45,
                                district: dist as u8,
                            });
                        }
                    }
                }
                s += step;
            }
            continue;
        }

        // Ring streets are dressed by the dedicated polar ring pass below (no chord duplication).
        if seg.kind == RoadKind::Ring {
            continue;
        }

        // Lamps / neon pylons.
        if sf.lanterns || sf.neon_pylons {
            let kind = if sf.neon_pylons {
                PropKind::NeonPylon
            } else {
                PropKind::StreetLamp
            };
            let spacing = district
                .map(|d| d.light_spacing_m.max(14.0))
                .unwrap_or(24.0)
                / prop_density.clamp(0.35, 1.6);
            let step = spacing.max(15.0) * if si % 3 == 0 { 1.0 } else { 1.35 };
            let mut s = 4.0 + rng.range(0.0, 4.0);
            while s < len - 3.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if light_spacing_counter % 2 == 0 { 1.0 } else { -1.0 };
                let p = c + side * (sgn * (hw + sidewalk_w * 0.38));
                let y = height(p.x, p.y) + curb_h;
                spawn(
                    kind,
                    Vec3::new(p.x, y, p.y),
                    yaw_along + if sgn > 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
                    dist,
                    1.0,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut rng,
                );
                light_spacing_counter += 1;
                s += step;
            }
        }
        // Bollards along the curb.
        if sf.bollards && seg.kind != RoadKind::Diagonal {
            let step = 11.5f32 / prop_density.clamp(0.4, 1.4);
            let mut s = 2.0;
            while s < len - 2.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if ((s / step) as i32) % 2 == 0 { 1.0 } else { -1.0 };
                let p = c + side * (sgn * (hw + 0.42));
                let y = height(p.x, p.y) + curb_h;
                if rng.f32() < 0.68 {
                    spawn(
                        PropKind::Bollard,
                        Vec3::new(p.x, y, p.y),
                        yaw_along,
                        dist,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
                s += step;
            }
        }
        // Drainage grates on the gutter.
        if sf.grates && seg.kind != RoadKind::Ring {
            let step = 19.0f32;
            let mut s = 5.0;
            while s < len - 4.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if ((s / step) as i32) % 2 == 0 { 1.0 } else { -1.0 };
                let p = c + side * (sgn * (hw - 0.34));
                let y = height(p.x, p.y) + 0.04;
                if rng.f32() < 0.7 {
                    spawn(
                        PropKind::Grate,
                        Vec3::new(p.x, y, p.y),
                        yaw_along,
                        dist,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
                s += step;
            }
        }
        // Benches on the sidewalk.
        if sf.benches && seg.kind != RoadKind::Ring && len > 20.0 {
            let step = 31.0f32 / prop_density.clamp(0.5, 1.3);
            let mut s = 12.0 + rng.range(0.0, 6.0);
            while s < len - 10.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if ((s / step) as i32) % 2 == 0 { 1.0 } else { -1.0 };
                let p = c + side * (sgn * (hw + sidewalk_w * 0.70));
                let y = height(p.x, p.y) + curb_h;
                if rng.f32() < 0.62 {
                    spawn(
                        PropKind::Bench,
                        Vec3::new(p.x, y, p.y),
                        yaw_along + if sgn > 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
                        dist,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
                s += step;
            }
        }
        // Banner poles.
        if sf.banners && seg.kind != RoadKind::Ring && !sf.neon_pylons {
            let step = 34.0f32 / prop_density.clamp(0.5, 1.3);
            let mut s = 18.0;
            while s < len - 10.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if ((s / step) as i32) % 2 == 0 { -1.0 } else { 1.0 };
                let p = c + side * (sgn * (hw + sidewalk_w * 0.80));
                let y = height(p.x, p.y) + curb_h;
                if rng.f32() < 0.60 {
                    spawn(
                        PropKind::BannerPole,
                        Vec3::new(p.x, y, p.y),
                        yaw_along + if sgn > 0.0 { FRAC_PI_2 } else { -FRAC_PI_2 },
                        dist,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
                s += step;
            }
        }
        // Overhead conduits / stone arches spanning main streets.
        if (sf.overhead_cables || sf.stone_arches)
            && (seg.kind == RoadKind::Arterial || seg.kind == RoadKind::Secondary)
            && len > 60.0
        {
            let kind = if sf.overhead_cables {
                PropKind::OverheadConduit
            } else {
                PropKind::StoneArch
            };
            let base_span = if sf.overhead_cables { 7.6f32 } else { 3.6f32 };
            let need_half = hw + sidewalk_w + 0.25;
            let scale_x = (need_half / base_span).clamp(0.55, 2.6);
            let step = 96.0f32 / prop_density.clamp(0.5, 1.3);
            let mut s = step * 0.6;
            while s < len - 20.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let y = height(c.x, c.y);
                let yaw_across = yaw_along + FRAC_PI_2;
                let Some(kit) = kits.get(&kind) else { break };
                let xf = Mat4::from_translation(Vec3::new(c.x, y, c.y))
                    * rot_y(yaw_across)
                    * Mat4::from_scale(Vec3::new(scale_x, 1.0, 1.0));
                let tint = [1.0, 1.0, 1.0, 1.0];
                for &(kit_idx, _slot, emissive) in &kit.parts {
                    instances.push(CityInstance {
                        kit_mesh: kit_idx,
                        transform: xf,
                        tint,
                        emissive,
                        district: dist as u8,
                        cast_shadow: true,
                    });
                }
                if sf.stone_arches && !sf.overhead_cables {
                    banners.push(BannerAnchor {
                        position: xf.transform_point3(Vec3::new(0.0, 5.2, 0.12)),
                        normal: (rot_y(yaw_across).transform_vector3(Vec3::Z)).normalize_or_zero(),
                        height: 1.4,
                        width: 1.1,
                    });
                }
                let dr = site.districts.get(dist);
                if let (Some(off), Some(d)) = (kit.light_anchor, dr) {
                    let p = xf.transform_point3(off);
                    lights.push(CityLight {
                        pos: p,
                        position: p,
                        color: if sf.stone_arches { [1.0, 0.56, 0.22] } else { d.light_color },
                        intensity: d.light_intensity * 0.65,
                        radius: 14.0,
                        flicker: if sf.stone_arches { 0.45 } else { 0.05 },
                        district: dist as u8,
                    });
                }
                for (lc, lh) in &kit.colliders {
                    let wc = xf.transform_point3(*lc);
                    colliders.push(ColliderBox::new(
                        wc,
                        Vec3::new(lh.x * scale_x, lh.y, lh.z),
                        yaw_across,
                    ));
                }
                s += step;
            }
        }
        // Parked angular cyber vehicles along the curb lane.
        if sf.cyber_vehicles && (seg.kind == RoadKind::Arterial || seg.kind == RoadKind::Secondary) {
            let step = 19.5f32 / prop_density.clamp(0.5, 1.4);
            let mut s = if seg.kind == RoadKind::Arterial { 12.0 } else { 16.0 };
            let mut station = si % 2;
            while s < len - 10.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if station % 2 == 0 { 1.0 } else { -1.0 };
                let p = c + side * (sgn * (hw - 1.15));
                let y = height(p.x, p.y) + 0.058;
                let mut yaw_v = dir.x.atan2(dir.y);
                if station % 4 >= 2 {
                    yaw_v += PI;
                }
                if rng.f32() < 0.64 {
                    spawn(
                        PropKind::CyberVehicle,
                        Vec3::new(p.x, y, p.y),
                        yaw_v,
                        dist,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
                s += step;
                station += 1;
            }
        }
        // Illuminated sidewalk vending machines close to the building walls.
        if sf.vending_machines {
            let step = 25.0f32 / prop_density.clamp(0.5, 1.4);
            let mut s = 17.0;
            let mut station = si % 2;
            while s < len - 12.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if station % 2 == 0 { 1.0 } else { -1.0 };
                let p = c + side * (sgn * (hw + sidewalk_w * 0.84));
                let y = height(p.x, p.y) + curb_h;
                let normal = -side * sgn;
                let yaw_vm = normal.x.atan2(normal.y);
                if rng.f32() < 0.55 {
                    spawn(
                        PropKind::VendingMachine,
                        Vec3::new(p.x, y, p.y),
                        yaw_vm,
                        dist,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
                s += step;
                station += 1;
            }
        }
        // Market stalls / kiosks along boulevards.
        if (sf.market_stalls || sf.kiosks)
            && (seg.kind == RoadKind::Secondary || seg.kind == RoadKind::Arterial)
            && len > 50.0
        {
            let kind = if sf.kiosks { PropKind::Kiosk } else { PropKind::MarketStall };
            let step = 68.0f32 / prop_density.clamp(0.5, 1.3);
            let mut s = 34.0 + rng.range(0.0, 12.0);
            while s < len - 24.0 {
                let c = seg.a + dir * s;
                let frac = (c.length() / half).min(1.0);
                let dist = district_for(site, frac).unwrap_or(district_idx);
                let sgn = if ((s / step) as i32) % 2 == 0 { 1.0 } else { -1.0 };
                let p = c + side * (sgn * (hw + sidewalk_w * 0.70));
                let y = height(p.x, p.y) + curb_h;
                if rng.f32() < 0.45 {
                    let norm = -side * sgn;
                    let yaw = norm.x.atan2(norm.y);
                    spawn(
                        kind,
                        Vec3::new(p.x, y, p.y),
                        yaw,
                        dist,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
                s += step;
            }
        }
    }

    // ---------------- Ring-street dressing (concentric topologies) ----------------
    if !net.ring_radii.is_empty() {
        let dist_to_radial = |p: Vec2| -> f32 {
            let mut best = f32::INFINITY;
            for s in &net.segs {
                if s.kind != RoadKind::Radial && s.kind != RoadKind::Alley {
                    continue;
                }
                let d = s.b - s.a;
                let l2 = d.length_squared().max(1e-4);
                let t = ((p - s.a).dot(d) / l2).clamp(0.0, 1.0);
                let q = s.a + d * t;
                let sw = if s.kind == RoadKind::Alley { 0.0 } else { sidewalk_w };
                let clear = (p - q).length() - (s.half_width + sw + 0.5);
                best = best.min(clear);
            }
            best
        };
        for (ridx, &r) in net.ring_radii.iter().enumerate() {
            let rw = if ridx == 1 {
                site.arterial_width_m
            } else {
                site.secondary_width_m
            };
            let frac = (r / half).min(1.0);
            let district_idx = district_for(site, frac).unwrap_or(0);
            let district = site.districts.get(district_idx);
            let prop_density = district.map(|d| d.street_prop_density).unwrap_or(0.8) * sf.density;
            let circ = TAU * r;
            // Lamps / braziers / neon pylons along alternating ring sidewalks.
            if sf.lanterns || sf.neon_pylons || sf.braziers {
                let period = 16.0f32 / prop_density.clamp(0.5, 1.4);
                let n = ((circ / period).floor() as usize).clamp(12, 160);
                for k in 0..n {
                    let a = TAU * (k as f32 + 0.15) / n as f32;
                    let sgn = if k % 2 == 0 { 1.0f32 } else { -1.0f32 };
                    let rad = r + sgn * (rw * 0.5 + sidewalk_w * 0.40);
                    let p = Vec2::new(a.cos() * rad, a.sin() * rad);
                    if dist_to_radial(p) < 0.8 {
                        continue;
                    }
                    if p.length() > half - 8.5 {
                        continue;
                    }
                    let y = height(p.x, p.y) + curb_h;
                    let kind = if sf.braziers && k % 2 == 0 {
                        PropKind::Brazier
                    } else if sf.lanterns {
                        PropKind::StreetLamp
                    } else if sf.neon_pylons {
                        PropKind::NeonPylon
                    } else {
                        PropKind::StreetLamp
                    };
                    let radial = Vec2::new(a.cos(), a.sin());
                    let face = if sgn > 0.0 { -radial } else { radial };
                    let yaw = face.x.atan2(face.y);
                    spawn(
                        kind,
                        Vec3::new(p.x, y, p.y),
                        yaw,
                        district_idx,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
            }
            // Stone bollards along the inner curb of each ring street.
            if sf.bollards {
                let period = 8.0f32 / prop_density.clamp(0.5, 1.4);
                let n = ((circ / period).floor() as usize).clamp(10, 240);
                for k in 0..n {
                    let a = TAU * (k as f32 + 0.37) / n as f32;
                    let sgn = if k % 3 == 0 { 1.0f32 } else { -1.0f32 };
                    let rad = r + sgn * (rw * 0.5 + 0.42);
                    let p = Vec2::new(a.cos() * rad, a.sin() * rad);
                    if dist_to_radial(p) < 0.8 || p.length() > half - 8.5 {
                        continue;
                    }
                    let y = height(p.x, p.y) + curb_h;
                    if rng.f32() < 0.90 {
                        spawn(
                            PropKind::Bollard,
                            Vec3::new(p.x, y, p.y),
                            a,
                            district_idx,
                            1.0,
                            instances,
                            colliders,
                            lights,
                            banners,
                            &mut rng,
                        );
                    }
                }
            }
            // Benches & banner poles every ~34 m around the ring.
            if sf.benches || sf.banners {
                let n = ((circ / 19.0).floor() as usize).clamp(8, 64);
                for k in 0..n {
                    let a = TAU * (k as f32 + 0.55) / n as f32;
                    let sgn = if k % 2 == 0 { 1.0f32 } else { -1.0f32 };
                    let rad = r + sgn * (rw * 0.5 + sidewalk_w * 0.74);
                    let p = Vec2::new(a.cos() * rad, a.sin() * rad);
                    if dist_to_radial(p) < 0.8 || p.length() > half - 8.0 {
                        continue;
                    }
                    let y = height(p.x, p.y) + curb_h;
                    let radial = Vec2::new(a.cos(), a.sin());
                    let face = if sgn > 0.0 { -radial } else { radial };
                    let yaw = face.x.atan2(face.y);
                    if sf.benches && k % 2 == 0 {
                        spawn(
                            PropKind::Bench,
                            Vec3::new(p.x, y, p.y),
                            yaw,
                            district_idx,
                            1.0,
                            instances,
                            colliders,
                            lights,
                            banners,
                            &mut rng,
                        );
                    } else if sf.banners {
                        spawn(
                            PropKind::BannerPole,
                            Vec3::new(p.x, y, p.y),
                            yaw,
                            district_idx,
                            1.0,
                            instances,
                            colliders,
                            lights,
                            banners,
                            &mut rng,
                        );
                    }
                }
            }
            // A few market stalls, carts and barrel stacks along the ring streets.
            if sf.market_stalls || sf.market_carts {
                let n = ((circ / 28.0).floor() as usize).clamp(8, 48);
                for k in 0..n {
                    let a = TAU * (k as f32 + 0.28) / n as f32;
                    let sgn = if k % 2 == 0 { 1.0f32 } else { -1.0f32 };
                    let rad = r + sgn * (rw * 0.5 + sidewalk_w * 0.72);
                    let p = Vec2::new(a.cos() * rad, a.sin() * rad);
                    if dist_to_radial(p) < 0.8 || p.length() > half - 8.0 {
                        continue;
                    }
                    let y = height(p.x, p.y) + curb_h;
                    let radial = Vec2::new(a.cos(), a.sin());
                    let face = if sgn > 0.0 { -radial } else { radial };
                    let yaw = face.x.atan2(face.y);
                    if rng.f32() > 0.78 * prop_density.clamp(0.4, 1.2) {
                        continue;
                    }
                    let kind = if sf.market_carts && k % 3 == 0 {
                        PropKind::MarketCart
                    } else if sf.market_carts && k % 3 == 1 {
                        PropKind::BarrelStack
                    } else if sf.market_stalls && kits.contains_key(&PropKind::MarketStallAlt) && k % 2 == 1 {
                        PropKind::MarketStallAlt
                    } else {
                        PropKind::MarketStall
                    };
                    spawn(
                        kind,
                        Vec3::new(p.x, y, p.y),
                        yaw,
                        district_idx,
                        1.0,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut rng,
                    );
                }
            }
        }
    }

    // ---------------- Plazas dressing ----------------
    for plaza in plazas {
        let frac = (plaza.center.length() / half).min(1.0);
        let district_idx = district_for(site, frac).unwrap_or(0);
        let district = site.districts.get(district_idx);
        let prop_density = district.map(|d| d.street_prop_density).unwrap_or(0.8) * sf.density;
        let gy = height(plaza.center.x, plaza.center.y) + 0.09;
        if sf.fountains && plaza.radius >= 8.0 {
            let scale = (plaza.radius / 16.0).clamp(0.72, 1.05);
            spawn(
                PropKind::Fountain,
                Vec3::new(plaza.center.x, gy, plaza.center.y),
                0.0,
                district_idx,
                scale,
                instances,
                colliders,
                lights,
                banners,
                &mut rng,
            );
            // Soft warm pool light around the fountain.
            lights.push(CityLight {
                pos: Vec3::new(plaza.center.x, gy + 2.2, plaza.center.y),
                position: Vec3::new(plaza.center.x, gy + 2.2, plaza.center.y),
                color: if modern { [1.0, 0.78, 0.50] } else { [1.0, 0.68, 0.36] },
                intensity: if modern { 0.8 } else { 1.3 },
                radius: 12.0,
                flicker: 0.05,
                district: district_idx as u8,
            });
        }
        // Ring of braziers / lanterns / neon pylons.
        let ring_r = plaza.radius * 0.72;
        let n_ring = ((TAU * ring_r / 5.0).floor() as usize).clamp(10, 22);
        for k in 0..n_ring {
            let a = TAU * k as f32 / n_ring as f32 + 0.18;
            let p2 = plaza.center + Vec2::new(a.cos(), a.sin()) * ring_r;
            let y = height(p2.x, p2.y) + 0.085;
            let kind = if sf.braziers && k % 2 == 0 {
                PropKind::Brazier
            } else if sf.lanterns {
                PropKind::StreetLamp
            } else if sf.neon_pylons {
                PropKind::NeonPylon
            } else {
                PropKind::Brazier
            };
            let outward = Vec2::new(a.cos(), a.sin());
            let yaw_rad = outward.x.atan2(outward.y);
            if rng.f32() < (0.85 * prop_density).clamp(0.2, 1.0) {
                spawn(
                    kind,
                    Vec3::new(p2.x, y, p2.y),
                    yaw_rad,
                    district_idx,
                    1.0,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut rng,
                );
            }
        }
        // Market stalls, carts, barrels, benches and banners around the square.
        if (sf.market_stalls || sf.kiosks) && plaza.radius >= 8.0 {
            let n_stalls = if plaza.market { 10usize } else { 6usize };
            let stall_r = plaza.radius * 0.85;
            for k in 0..n_stalls {
                let a = TAU * (k as f32 + 0.25) / n_stalls as f32;
                let p3 = plaza.center + Vec2::new(a.cos(), a.sin()) * stall_r;
                let y3 = height(p3.x, p3.y) + 0.085;
                let kind = if sf.kiosks && (!plaza.market || k % 2 == 0) {
                    PropKind::Kiosk
                } else if plaza.market && k % 2 == 1 && kits.contains_key(&PropKind::MarketStallAlt) {
                    PropKind::MarketStallAlt
                } else {
                    PropKind::MarketStall
                };
                let norm = Vec2::new(-a.cos(), -a.sin());
                let yaw = norm.x.atan2(norm.y);
                spawn(
                    kind,
                    Vec3::new(p3.x, y3, p3.y),
                    yaw,
                    district_idx,
                    1.0,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut rng,
                );
            }
        }
        if sf.market_carts && plaza.market {
            // Wooden carts & barrel stacks pulled up between the stalls.
            for k in 0..4 {
                let a = TAU * (k as f32 + 0.62) / 4.0;
                let rr = plaza.radius * 0.66;
                let p3 = plaza.center + Vec2::new(a.cos(), a.sin()) * rr;
                let y3 = height(p3.x, p3.y) + 0.085;
                let norm = Vec2::new(-a.cos(), -a.sin());
                let yaw = norm.x.atan2(norm.y);
                spawn(
                    PropKind::MarketCart,
                    Vec3::new(p3.x, y3, p3.y),
                    yaw + 0.45 * if k % 2 == 0 { 1.0 } else { -1.0 },
                    district_idx,
                    1.0,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut rng,
                );
            }
            for k in 0..5 {
                let a = TAU * (k as f32 + 0.12) / 5.0 + 0.35;
                let rr = plaza.radius * 0.78;
                let p3 = plaza.center + Vec2::new(a.cos(), a.sin()) * rr;
                let y3 = height(p3.x, p3.y) + 0.085;
                spawn(
                    PropKind::BarrelStack,
                    Vec3::new(p3.x, y3, p3.y),
                    a + 0.4,
                    district_idx,
                    1.0,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut rng,
                );
            }
        }
        // Benches + banner poles just inside the plaza rim.
        let n_rim = ((TAU * plaza.radius / 7.5).floor() as usize).clamp(6, 16);
        for k in 0..n_rim {
            let a = TAU * (k as f32 + 0.5) / n_rim as f32;
            let p3 = plaza.center + Vec2::new(a.cos(), a.sin()) * (plaza.radius * 0.93);
            let y3 = height(p3.x, p3.y) + 0.085;
            let norm = Vec2::new(-a.cos(), -a.sin());
            let yaw = norm.x.atan2(norm.y);
            if sf.benches && k % 2 == 0 {
                spawn(
                    PropKind::Bench,
                    Vec3::new(p3.x, y3, p3.y),
                    yaw,
                    district_idx,
                    1.0,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut rng,
                );
            }
            if sf.banners && k % 3 == 0 {
                spawn(
                    PropKind::BannerPole,
                    Vec3::new(p3.x, y3, p3.y),
                    yaw,
                    district_idx,
                    1.0,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut rng,
                );
            }
        }
    }

    // ---------------- Building-mounted neon blades & rooftop holographic billboards ----------------
    if sf.neon_signs || sf.holo_billboards {
        let mut brng = Rng::new(site.seed ^ 0x516E_51A1);
        for b in buildings {
            if b.center[0].abs() < 1.0 && b.center[1].abs() < 1.0 {
                continue;
            }
            let len_sq = b.center[0] * b.center[0] + b.center[1] * b.center[1];
            let frac = (len_sq.sqrt() / half).min(1.0);
            let Some(dist_json) = district_for(site, frac) else { continue };
            let district = &site.districts[dist_json];
            let yaw = b.yaw;
            let half_w = b.footprint_m[0] * 0.5;
            let half_d = b.footprint_m[1] * 0.5;
            // Projecting vertical neon sign blades on the street-facing facade.
            if sf.neon_signs && b.height_m > 7.0 {
                let chance = 0.48 + district.elevated_walkway_chance.clamp(0.0, 1.0) * 0.18;
                if brng.f32() < chance {
                    let local_x = if brng.f32() < 0.5 { -(half_w - 0.65) } else { half_w - 0.65 };
                    let local = Vec3::new(local_x, 0.0, half_d - 0.02);
                    let wp = Vec3::new(b.center[0], b.base_y, b.center[1])
                        + rot_y(yaw).transform_vector3(local);
                    let s = brng.range(0.82, 1.12);
                    spawn(
                        PropKind::NeonSignBlade,
                        wp,
                        yaw,
                        dist_json,
                        s,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut brng,
                    );
                }
            }
            // Secondary blade signs on the rear/back facade so narrow service alleys glow too.
            if sf.neon_signs && b.height_m > 9.0 && brng.f32() < 0.34 {
                let local_x = if brng.f32() < 0.5 { -(half_w - 0.65) } else { half_w - 0.65 };
                let back_yaw = yaw + PI;
                let local = Vec3::new(-local_x, 0.0, half_d - 0.02);
                let wp = Vec3::new(b.center[0], b.base_y, b.center[1])
                    + rot_y(yaw).transform_vector3(local);
                let s = brng.range(0.75, 1.02);
                spawn(
                    PropKind::NeonSignBlade,
                    wp,
                    back_yaw,
                    dist_json,
                    s,
                    instances,
                    colliders,
                    lights,
                    banners,
                    &mut brng,
                );
            }
            // Rooftop holographic billboards on the taller towers, planted on steel truss legs.
            if sf.holo_billboards && b.height_m > 21.0 && half_w > 3.2 {
                let chance = 0.30 + district.elevated_walkway_chance.clamp(0.0, 1.0) * 0.16;
                if brng.f32() < chance {
                    let local = Vec3::new(0.0, 0.0, half_d * 0.42);
                    let wp = Vec3::new(b.center[0], b.base_y + b.height_m - 0.35, b.center[1])
                        + rot_y(yaw).transform_vector3(local);
                    let s = (half_w / 3.6).clamp(0.86, 1.55);
                    spawn(
                        PropKind::HoloBillboard,
                        wp,
                        yaw,
                        dist_json,
                        s,
                        instances,
                        colliders,
                        lights,
                        banners,
                        &mut brng,
                    );
                }
            }
        }
    }
}

// ================================================================================================
// 100 m ruined sanctuary arena
// ================================================================================================

fn synthesize_arena(
    site: &SiteBlueprint,
    height: &dyn Fn(f32, f32) -> f32,
) -> SynthesizedCity {
    let Some(arena) = &site.arena else {
        // Defensive fallback: return an empty but consistent city.
        return SynthesizedCity {
            site_name: site.name.clone(),
            seed: site.seed,
            extent_m: site.extent_m,
            kit_meshes: Vec::new(),
            instances: Vec::new(),
            unique_meshes: Vec::new(),
            hero_enterables: Vec::new(),
            colliders: Vec::new(),
            lights: Vec::new(),
            banner_anchors: Vec::new(),
            walkable_waypoints: Vec::new(),
            buildings: Vec::new(),
            material_palette: site.material_palette.clone(),
        };
    };
    let mut kit_meshes: Vec<KitMesh> = Vec::new();
    let mut instances: Vec<CityInstance> = Vec::new();
    let mut unique_meshes: Vec<(MatSlot, MeshData)> = Vec::new();
    let mut colliders: Vec<ColliderBox> = Vec::new();
    let mut lights: Vec<CityLight> = Vec::new();
    let mut banner_anchors: Vec<BannerAnchor> = Vec::new();
    let mut waypoints: Vec<WalkWaypoint> = Vec::new();
    let center_h = height(0.0, 0.0);
    let floor_y = center_h + 0.12;
    let floor_r = arena.floor_radius_m.clamp(18.5, 30.0);
    let arch_r = arena.arch_radius_m.max(floor_r + 2.0);
    let outer_r = arena.perimeter_radius_m.max(arch_r + 8.0);
    let mut rng = Rng::new(site.seed ^ 0xA2E0_5EED);

    // ---------------- Arena floor + terrace unique meshes ----------------
    let mut rm = SlotMeshes::new();
    let floor_slot = arena.floor_mat;
    let wall_slot = arena.wall_mat;
    let trim_slot = arena.trim_mat;
    let segs = 56usize;
    let rings = 8usize;
    let terrace_r = (arch_r + 3.0).min(outer_r - 3.0);
    for ri in 0..rings {
        let r0 = floor_r * ri as f32 / rings as f32;
        let r1 = floor_r * (ri + 1) as f32 / rings as f32;
        for s in 0..segs {
            let a0 = TAU * s as f32 / segs as f32;
            let a1 = TAU * (s + 1) as f32 / segs as f32;
            let y0 = floor_y + if ri == 0 { 0.006 } else { 0.0 };
            let p00 = Vec3::new(a0.cos() * r0, y0, a0.sin() * r0);
            let p10 = Vec3::new(a1.cos() * r0, y0, a1.sin() * r0);
            let p11 = Vec3::new(a1.cos() * r1, y0, a1.sin() * r1);
            let p01 = Vec3::new(a0.cos() * r1, y0, a0.sin() * r1);
            let slot = if ri == rings - 1 || ri == rings - 2 || ri == 0 {
                trim_slot
            } else {
                floor_slot
            };
            push_terrain_quad(rm.role(slot), [p00, p01, p11, p10]);
        }
    }
    // Radial inlaid stone bands + central ring medallion.
    for k in 0..12 {
        let a = TAU * k as f32 / 12.0;
        let dx = a.cos();
        let dz = a.sin();
        let nx = -dz;
        let nz = dx;
        let w = 0.16f32;
        let p0 = Vec3::new(nx * w + dx * 2.8, floor_y + 0.012, nz * w + dz * 2.8);
        let p1 = Vec3::new(-nx * w + dx * 2.8, floor_y + 0.012, -nz * w + dz * 2.8);
        let p2 = Vec3::new(-nx * w + dx * (floor_r - 0.6), floor_y + 0.010, -nz * w + dz * (floor_r - 0.6));
        let p3 = Vec3::new(nx * w + dx * (floor_r - 0.6), floor_y + 0.010, nz * w + dz * (floor_r - 0.6));
        push_terrain_quad(rm.role(trim_slot), [p0, p1, p2, p3]);
    }
    for s in 0..segs {
        let a0 = TAU * s as f32 / segs as f32;
        let a1 = TAU * (s + 1) as f32 / segs as f32;
        let c = Vec3::new(0.0, floor_y + 0.012, 0.0);
        let p0 = Vec3::new(a0.cos() * 2.6, floor_y + 0.012, a0.sin() * 2.6);
        let p1 = Vec3::new(a1.cos() * 2.6, floor_y + 0.012, a1.sin() * 2.6);
        rm.add_tri(trim_slot, [c, p0, p1], Vec3::Y);
        let p2 = Vec3::new(a0.cos() * 1.5, floor_y + 0.015, a0.sin() * 1.5);
        let p3 = Vec3::new(a1.cos() * 1.5, floor_y + 0.015, a1.sin() * 1.5);
        rm.add_tri(floor_slot, [c, p2, p3], Vec3::Y);
    }
    // Outer flat terrace ring between the combat disc and the ruined colonnade.
    let rings_t = 3usize;
    for ri in 0..rings_t {
        let r0 = floor_r + (terrace_r - floor_r) * ri as f32 / rings_t as f32;
        let r1 = floor_r + (terrace_r - floor_r) * (ri + 1) as f32 / rings_t as f32;
        for s in 0..segs {
            let a0 = TAU * s as f32 / segs as f32;
            let a1 = TAU * (s + 1) as f32 / segs as f32;
            let p00 = Vec3::new(a0.cos() * r0, floor_y - 0.015, a0.sin() * r0);
            let p10 = Vec3::new(a1.cos() * r0, floor_y - 0.015, a1.sin() * r0);
            let p11 = Vec3::new(a1.cos() * r1, floor_y - 0.015, a1.sin() * r1);
            let p01 = Vec3::new(a0.cos() * r1, floor_y - 0.015, a0.sin() * r1);
            let slot = if ri == 0 || ri == rings_t - 1 { trim_slot } else { wall_slot };
            push_terrain_quad(rm.role(slot), [p00, p01, p11, p10]);
        }
    }
    // Retaining skirt around terrace edge down into the cliffside.
    let skirt_bottom = floor_y - 3.5;
    for s in 0..segs {
        let a0 = TAU * s as f32 / segs as f32;
        let a1 = TAU * (s + 1) as f32 / segs as f32;
        let p0 = Vec3::new(a0.cos() * terrace_r, floor_y - 0.015, a0.sin() * terrace_r);
        let p1 = Vec3::new(a1.cos() * terrace_r, floor_y - 0.015, a1.sin() * terrace_r);
        let b0 = Vec3::new(p0.x, skirt_bottom, p0.z);
        let b1 = Vec3::new(p1.x, skirt_bottom, p1.z);
        rm.add_quad(wall_slot, [p0, b0, b1, p1], Vec3::new(a0.cos(), 0.0, a0.sin()));
    }
    // Broken outer perimeter wall ring (ruined crenellated segments with gaps).
    let outer_segs = 40usize;
    for s in 0..outer_segs {
        if s % 5 == 2 || s % 7 == 4 {
            continue;
        }
        let a0 = TAU * s as f32 / outer_segs as f32;
        let a1 = TAU * (s + 1) as f32 / outer_segs as f32;
        let p0 = Vec2::new(a0.cos() * outer_r, a0.sin() * outer_r);
        let p1 = Vec2::new(a1.cos() * outer_r, a1.sin() * outer_r);
        let dir = (p1 - p0).normalize();
        let mid = (p0 + p1) * 0.5;
        let len = (p1 - p0).length();
        let yaw = (-dir.y).atan2(dir.x);
        let rot = rot_y(yaw);
        let gh0 = height(p0.x, p0.y);
        let gh1 = height(p1.x, p1.y);
        let base = gh0.min(gh1) - 1.4;
        let top = gh0.max(gh1) + 4.8 + (s % 3) as f32 * 0.8;
        let hh = (top - base) * 0.5;
        rm.add_bevel_box(
            wall_slot,
            Vec3::new(mid.x, base + hh, mid.y),
            Vec3::new(len * 0.5 + 0.03, hh, 0.95),
            0.07,
            &rot,
        );
        // Broken jagged merlons.
        for m in 0..2 {
            if (s + m) % 3 == 0 {
                continue;
            }
            let u = if m == 0 { -len * 0.25 } else { len * 0.25 };
            let p = Vec3::new(mid.x, top + 0.35, mid.y) + rot.transform_vector3(Vec3::new(u, 0.0, 0.0));
            rm.add_bevel_box(
                wall_slot,
                p,
                Vec3::new(len * 0.24, 0.42 + ((s + m) % 2) as f32 * 0.35, 1.05),
                0.06,
                &rot,
            );
        }
        colliders.push(ColliderBox::new(
            Vec3::new(mid.x, base + hh, mid.y),
            Vec3::new(len * 0.5, hh, 0.95),
            yaw,
        ));
    }
    push_unique_slot_meshes(&mut unique_meshes, rm);

    // Central flat combat floor colliders: thin overlapping strips cover the whole disc
    // while leaving everything above floor_y + 0.2 clear inside the fight ring.
    for (zoff, half_z, half_x) in [
        (0.0f32, 0.22f32, 0.99f32),
        (0.30, 0.17, 0.96),
        (-0.30, 0.17, 0.96),
        (0.58, 0.17, 0.81),
        (-0.58, 0.17, 0.81),
        (0.82, 0.14, 0.56),
        (-0.82, 0.14, 0.56),
    ] {
        colliders.push(ColliderBox::new(
            Vec3::new(0.0, floor_y - 0.10, zoff * floor_r),
            Vec3::new(half_x * floor_r, 0.10, half_z * floor_r),
            0.0,
        ));
    }
    // Terrace ring colliders (outside the combat disc).
    for k in 0..16 {
        let a = TAU * k as f32 / 16.0;
        let rr = (floor_r + terrace_r) * 0.5;
        let c = Vec2::new(a.cos() * rr, a.sin() * rr);
        let half = Vec2::new((terrace_r - floor_r) * 0.5 + 0.2, (TAU * rr / 16.0) * 0.55);
        // Local X along tangent here; swap half axes accordingly.
        colliders.push(ColliderBox::new(
            Vec3::new(c.x, floor_y - 0.13, c.y),
            Vec3::new(half.y, 0.12, half.x),
            FRAC_PI_2 - a,
        ));
    }

    // ---------------- Ruined arches, braziers, banners, watchtower ----------------
    let mut prop_rules = site.street_furniture.clone();
    prop_rules.stone_mat = arena.wall_mat;
    prop_rules.metal_mat = arena.trim_mat;
    prop_rules.emissive_mat = arena.emissive_mat;
    prop_rules.fabric_mat = site
        .street_furniture
        .fabric_mat;
    let mut compile_single = |kit: PropKit, kit_meshes: &mut Vec<KitMesh>| -> PropKitRef {
        let mut parts = Vec::new();
        for part in kit.parts {
            let aabb = part.mesh.aabb();
            let idx = kit_meshes.len();
            let emissive = part.emissive;
            kit_meshes.push(KitMesh {
                name: part.name,
                mesh: part.mesh,
                mat_slot: part.slot,
                aabb,
                local_aabb: aabb,
            });
            parts.push((idx, part.slot, emissive));
        }
        PropKitRef {
            parts,
            colliders: kit.colliders,
            banners: kit.banners,
            light_anchor: kit.light_anchor,
            casts_shadow: kit.casts_shadow,
        }
    };
    let arch_kit = compile_single(build_ruined_gothic_arch(&prop_rules), &mut kit_meshes);
    let brazier_kit = compile_single(super::props::build_brazier(&prop_rules, true), &mut kit_meshes);
    let banner_kit = compile_single(super::props::build_banner_pole(&prop_rules), &mut kit_meshes);
    let watch_kit = compile_single(
        build_ruined_watchtower(&prop_rules, arena.watchtower_height_m),
        &mut kit_meshes,
    );
    let district = 0u8;
    let spawn = |kit: &PropKitRef,
                  pos: Vec3,
                  yaw: f32,
                  scale: f32,
                  instances: &mut Vec<CityInstance>,
                  colliders: &mut Vec<ColliderBox>,
                  lights: &mut Vec<CityLight>,
                  banner_anchors: &mut Vec<BannerAnchor>,
                  rng: &mut Rng| {
        let xf = Mat4::from_translation(pos) * rot_y(yaw) * Mat4::from_scale(Vec3::splat(scale));
        let tint = [
            rng.range(0.92, 1.04),
            rng.range(0.92, 1.04),
            rng.range(0.92, 1.04),
            1.0,
        ];
        for &(kit_idx, _slot, emissive) in &kit.parts {
            instances.push(CityInstance {
                kit_mesh: kit_idx,
                transform: xf,
                tint,
                emissive,
                district,
                cast_shadow: kit.casts_shadow,
            });
        }
        for (lc, lh) in &kit.colliders {
            let wc = xf.transform_point3(*lc);
            colliders.push(ColliderBox::new(
                wc,
                Vec3::new(lh.x * scale, lh.y * scale, lh.z * scale),
                yaw,
            ));
        }
        for (bp, bh, bw) in &kit.banners {
            banner_anchors.push(BannerAnchor {
                position: xf.transform_point3(*bp),
                normal: (rot_y(yaw).transform_vector3(Vec3::Z)).normalize_or_zero(),
                height: *bh * scale,
                width: *bw * scale,
            });
        }
        if let Some(off) = kit.light_anchor {
            let p = xf.transform_point3(off);
            lights.push(CityLight {
                pos: p,
                position: p,
                color: [1.0, 0.52, 0.22],
                intensity: 3.2,
                radius: 15.0,
                flicker: 0.55,
                district,
            });
        }
    };
    // Broken gothic arches around the ring (with a few missing / broken gaps).
    let arch_count = arena.broken_arches.clamp(4, 16) as usize;
    for k in 0..arch_count {
        let a = TAU * (k as f32 + 0.5) / arch_count as f32;
        let p2 = Vec2::new(a.cos() * arch_r, a.sin() * arch_r);
        let y = floor_y - 0.015;
        let yaw = PI - a;
        spawn(
            &arch_kit,
            Vec3::new(p2.x, y, p2.y),
            yaw,
            1.0,
            &mut instances,
            &mut colliders,
            &mut lights,
            &mut banner_anchors,
            &mut rng,
        );
    }
    // Braziers around the inner rim of the combat ring (outside 18 m radius).
    let brazier_r = (floor_r - 0.45).max(18.6);
    let brazier_count = arena.brazier_count.clamp(4, 12) as usize;
    for k in 0..brazier_count {
        let a = TAU * k as f32 / brazier_count as f32 + 0.25;
        let p2 = Vec2::new(a.cos() * brazier_r, a.sin() * brazier_r);
        spawn(
            &brazier_kit,
            Vec3::new(p2.x, floor_y, p2.y),
            0.0,
            1.12,
            &mut instances,
            &mut colliders,
            &mut lights,
            &mut banner_anchors,
            &mut rng,
        );
    }
    // Banner poles along the colonnade ring.
    let banner_r = (arch_r - 1.6).max(floor_r + 0.6);
    let banner_count = arena.banner_count.clamp(4, 12) as usize;
    for k in 0..banner_count {
        let a = TAU * (k as f32 + 0.25) / banner_count as f32;
        let p2 = Vec2::new(a.cos() * banner_r, a.sin() * banner_r);
        spawn(
            &banner_kit,
            Vec3::new(p2.x, floor_y - 0.015, p2.y),
            PI - a,
            1.0,
            &mut instances,
            &mut colliders,
            &mut lights,
            &mut banner_anchors,
            &mut rng,
        );
    }
    // Crumbling watchtower silhouette.
    let wt = Vec2::new(arena.watchtower_offset_m[0], arena.watchtower_offset_m[1]);
    let wt_y = height(wt.x, wt.y);
    spawn(
        &watch_kit,
        Vec3::new(wt.x, wt_y, wt.y),
        0.4,
        1.0,
        &mut instances,
        &mut colliders,
        &mut lights,
        &mut banner_anchors,
        &mut rng,
    );

    // Waypoints: center, inner ring, colonnade ring.
    waypoints.push(WalkWaypoint {
        name: "arena_center".into(),
        kind: WaypointKind::Plaza,
        district,
        position: Vec3::new(0.0, floor_y + 0.02, 0.0),
        pos: Vec3::new(0.0, floor_y + 0.02, 0.0),
        yaw: 0.0,
    });
    for k in 0..8 {
        let a = TAU * k as f32 / 8.0;
        let p2 = Vec2::new(a.cos() * 12.0, a.sin() * 12.0);
        waypoints.push(WalkWaypoint {
            name: format!("arena_ring_{k}"),
            kind: WaypointKind::Plaza,
            district,
            position: Vec3::new(p2.x, floor_y + 0.02, p2.y),
            pos: Vec3::new(p2.x, floor_y + 0.02, p2.y),
            yaw: 0.0,
        });
    }

    let mut city = SynthesizedCity {
        site_name: site.name.clone(),
        seed: site.seed,
        extent_m: site.extent_m,
        kit_meshes,
        instances,
        unique_meshes,
        hero_enterables: Vec::new(),
        colliders,
        lights,
        banner_anchors,
        walkable_waypoints: waypoints,
        buildings: Vec::new(),
        material_palette: site.material_palette.clone(),
    };
    sanitize_waypoints(&mut city);
    finalize_city_meshes(&mut city);
    city
}
