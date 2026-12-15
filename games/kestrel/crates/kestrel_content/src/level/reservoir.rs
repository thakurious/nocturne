//! level::reservoir: one man-made open concrete reservoir placed deterministically in the compound.
//!
//! The basin is 22 x 12 m inside, with 0.4 m concrete walls 1.3 m above the surrounding ground, a floor
//! slab whose top is the basin bed, a 1.2 m apron around the walls and an access ladder on the south long side.
//! Water surface sits 0.35 m below the wall tops (depth 0.95 m). Walls and the basin floor carry colliders;
//! the floor collider extends high enough to make the basin interior unwalkable on the navigation grid while
//! staying below the still water surface.

use super::builder::Builder;
use super::check::obb_penetration;
use super::world::{spurs, RING_R};
use crate::kit::{self, arch};
use crate::materials::MaterialKind;
use nocturne_procgen::meshkit::{Detail, MeshExt, Part, Xf};
use crate::types::{EnemySpawn, ScatterBatch, WaterVolume};
use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::{MeshData, Obb, Rng, SurfaceKind};
use std::f32::consts::FRAC_PI_2;

/// Inner basin half extents (22 m x 12 m inside).
pub const INNER_HALF: Vec2 = Vec2::new(11.0, 6.0);
/// Concrete wall thickness.
pub const WALL_T: f32 = 0.4;
/// Wall height above the surrounding ground.
pub const WALL_H: f32 = 1.3;
/// Water surface below the wall tops.
pub const WATER_BELOW_TOP: f32 = 0.35;
/// Water depth below the still surface.
pub const WATER_DEPTH: f32 = 0.95;
/// Concrete apron width around the outer walls.
pub const APRON_W: f32 = 1.2;
/// Outer wall half extents.
pub const OUTER_HALF: Vec2 = Vec2::new(INNER_HALF.x + WALL_T, INNER_HALF.y + WALL_T);
/// Half extents of the whole footprint including the apron.
pub const FOOTPRINT_HALF: Vec2 = Vec2::new(OUTER_HALF.x + APRON_W, OUTER_HALF.y + APRON_W);
/// Wall embedment below the low ground of the footprint.
const FOOTING: f32 = 0.35;
/// Vertical extent of the floor/nav-blocking collider above the bed.
const BASIN_COLLIDER_TOP: f32 = 0.85;

fn wall_mesh(len: f32, thick: f32) -> MeshData {
    let mut p = Part::with(Detail::High);
    let base = -FOOTING;
    let body_top = WALL_H - 0.06;
    let body_h = body_top - base;
    p.bevel_box(Xf::at(0.0, base + body_h * 0.5, 0.0), Vec3::new(len * 0.5, body_h * 0.5, thick * 0.5), 0.025);
    p.bevel_box(Xf::at(0.0, WALL_H - 0.03, 0.0), Vec3::new(len * 0.5, 0.03, thick * 0.5), 0.015);
    let mut m = p.finish();
    kit::weather(&mut m, 0.55, 31);
    m.bake_ao(4, 0.6, 0.7);
    m
}

fn furniture_mesh(seed: u32) -> MeshData {
    // Expansion joints and tie-hole bands in the stained concrete material the kit already uses.
    let mut p = Part::with(Detail::High);
    let zc = INNER_HALF.y + WALL_T * 0.5; // 6.2
    let xc = INNER_HALF.x + WALL_T * 0.5; // 11.2
    let y_mid = (WALL_H - 0.06 + (-0.30)) * 0.5;
    let y_half = ((WALL_H - 0.06) - (-0.30)) * 0.5;
    for x in [-9.0f32, -6.0, -3.0, 0.0, 3.0, 6.0, 9.0] {
        for s in [-1.0f32, 1.0] {
            p.box_(Xf::at(x, y_mid, s * zc), Vec3::new(0.011, y_half, WALL_T * 0.5 + 0.004));
        }
    }
    for z in [-3.0f32, 0.0, 3.0] {
        for s in [-1.0f32, 1.0] {
            p.box_(Xf::at(s * xc, y_mid, z), Vec3::new(WALL_T * 0.5 + 0.004, y_half, 0.011));
        }
    }
    let mut m = p.finish();
    kit::weather(&mut m, 0.25, seed);
    m
}

fn apron_mesh() -> MeshData {
    let mut p = Part::with(Detail::High);
    let top = 0.04;
    let thick = 0.22;
    let cy = top - thick * 0.5;
    let zc = OUTER_HALF.y + APRON_W * 0.5;
    let xc = OUTER_HALF.x + APRON_W * 0.5;
    for s in [-1.0f32, 1.0] {
        p.bevel_box(Xf::at(0.0, cy, s * zc), Vec3::new(FOOTPRINT_HALF.x, thick * 0.5, APRON_W * 0.5), 0.015);
        p.bevel_box(Xf::at(s * xc, cy, 0.0), Vec3::new(APRON_W * 0.5, thick * 0.5, OUTER_HALF.y), 0.015);
    }
    let mut m = p.finish();
    kit::weather(&mut m, 0.45, 41);
    m
}

fn ladder_mesh() -> MeshData {
    let mut p = Part::with(Detail::High);
    let x0 = 6.5f32;
    let z_wall = OUTER_HALF.y; // 6.4, south long side
    let z_rail = z_wall + 0.08;
    let (y0, y1) = (0.05f32, 1.75f32);
    for s in [-1.0f32, 1.0] {
        let x = x0 + s * 0.22;
        p.rod(Vec3::new(x, y0, z_rail), Vec3::new(x, y1, z_rail), 0.025, 8);
        for y in [0.35f32, 1.10] {
            p.rod(Vec3::new(x, y, z_wall), Vec3::new(x, y, z_rail + 0.015), 0.018, 6);
        }
    }
    let mut y = 0.25f32;
    while y < 1.58 {
        p.rod(Vec3::new(x0 - 0.22, y, z_rail), Vec3::new(x0 + 0.22, y, z_rail), 0.018, 6);
        y += 0.30;
    }
    let mut m = p.finish();
    kit::weather(&mut m, 0.2, 53);
    m
}

fn rot_y(yaw: f32) -> Quat {
    Quat::from_rotation_y(yaw)
}

fn point_rect_dist(p: Vec2, center: Vec2, half: Vec2, yaw: f32) -> f32 {
    let l = rot_y(-yaw) * Vec3::new(p.x - center.x, 0.0, p.y - center.y);
    let q = Vec2::new(l.x.abs() - half.x, l.z.abs() - half.y).max(Vec2::ZERO);
    q.length()
}

fn inside_rect(p: Vec2, center: Vec2, half: Vec2, yaw: f32) -> bool {
    let l = rot_y(-yaw) * Vec3::new(p.x - center.x, 0.0, p.y - center.y);
    l.x.abs() <= half.x && l.z.abs() <= half.y
}

fn footprint_obb(center: Vec2, y: f32, half: Vec2, yaw: f32) -> Obb {
    Obb::new(Vec3::new(center.x, y, center.y), Vec3::new(half.x, 1000.0, half.y), rot_y(yaw))
}

fn yard_pad_obb() -> Obb {
    Obb::new(Vec3::new(4.0, 0.0, 12.0), Vec3::new(28.0 + 0.5, 1000.0, 22.0 + 0.5), Quat::IDENTITY)
}

fn road_obbs() -> Vec<Obb> {
    let mut out = vec![];
    for (a, b) in spurs() {
        let d = b - a;
        let len = d.length();
        if len < 1e-3 {
            continue;
        }
        let dir = d / len;
        let mid = (a + b) * 0.5;
        let yaw = (-dir.y).atan2(dir.x);
        out.push(Obb::new(Vec3::new(mid.x, 0.0, mid.y), Vec3::new(len * 0.5 + 0.5, 1000.0, 2.5 + 0.5), rot_y(yaw)));
    }
    out
}

/// Ground height range over the wall/floor footprint sampled on a 13 x 9 grid.
fn footprint_height_range(b: &Builder, center: Vec2, yaw: f32) -> (f32, f32) {
    let mut mn = f32::MAX;
    let mut mx = f32::MIN;
    let nx = 13usize;
    let nz = 9usize;
    for j in 0..nz {
        for i in 0..nx {
            let lx = -OUTER_HALF.x + 2.0 * OUTER_HALF.x * i as f32 / (nx - 1) as f32;
            let lz = -OUTER_HALF.y + 2.0 * OUTER_HALF.y * j as f32 / (nz - 1) as f32;
            let w = center + Vec2::new((rot_y(yaw) * Vec3::new(lx, 0.0, lz)).x, (rot_y(yaw) * Vec3::new(lx, 0.0, lz)).z);
            let h = b.ground(w.x, w.y);
            mn = mn.min(h);
            mx = mx.max(h);
        }
    }
    (mn, mx)
}

fn candidate_ok(
    b: &Builder,
    center: Vec2,
    yaw: f32,
    spawn: Vec3,
    enemies: &[EnemySpawn],
    patrol: &[Vec3],
    dyn_centers: &[Vec2],
    colliders: &[Obb],
    roads: &[Obb],
    pad: &Obb,
) -> Option<f32> {
    // Inside the compound and clear of the ring road.
    let limit = RING_R - 3.0 - 0.5;
    let rot = rot_y(yaw);
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let w = center + Vec2::new((rot * Vec3::new(sx * FOOTPRINT_HALF.x, 0.0, sz * FOOTPRINT_HALF.y)).x, (rot * Vec3::new(sx * FOOTPRINT_HALF.x, 0.0, sz * FOOTPRINT_HALF.y)).z);
        if w.length() > limit {
            return None;
        }
    }
    let foot = footprint_obb(center, 0.0, FOOTPRINT_HALF, yaw);
    // Off the spur roads and the paved yard pad.
    for r in roads {
        if obb_penetration(&foot, r) > 0.0 {
            return None;
        }
    }
    if obb_penetration(&foot, pad) > 0.0 {
        return None;
    }
    // At least 25 m from the player spawn.
    if point_rect_dist(Vec2::new(spawn.x, spawn.z), center, FOOTPRINT_HALF, yaw) < 25.0 {
        return None;
    }
    // Keep 5 m clear of every patrol point and enemy spawn.
    for p in patrol {
        if point_rect_dist(Vec2::new(p.x, p.z), center, FOOTPRINT_HALF, yaw) < 5.0 {
            return None;
        }
    }
    for e in enemies {
        if point_rect_dist(Vec2::new(e.pos.x, e.pos.z), center, FOOTPRINT_HALF, yaw) < 5.0 {
            return None;
        }
    }
    // Keep dynamic props out of the basin and its apron.
    for d in dyn_centers {
        if point_rect_dist(*d, center, FOOTPRINT_HALF, yaw) < 2.0 {
            return None;
        }
    }
    // Ground must be flat within 0.15 m over the wall/floor footprint.
    let (mn, mx) = footprint_height_range(b, center, yaw);
    if mx - mn > 0.14 {
        return None;
    }
    // At least 6 m from every other static prop's collider.
    let clearance = footprint_obb(center, mx, OUTER_HALF + Vec2::splat(6.0), yaw);
    for c in colliders {
        if obb_penetration(&clearance, c) > 0.0 {
            return None;
        }
    }
    Some(mx)
}

/// Search candidate positions deterministically from the level seed and place the reservoir.
/// Returns the water volumes added (empty when no candidate satisfies every rule).
pub(crate) fn place_reservoir(
    b: &mut Builder,
    seed: u64,
    spawn: Vec3,
    enemies: &[EnemySpawn],
    patrol: &[Vec3],
    scatter: &mut Vec<ScatterBatch>,
) -> Vec<WaterVolume> {
    let colliders: Vec<Obb> = b.statics.iter().flat_map(|s| s.colliders.iter().copied()).collect();
    let dyn_centers: Vec<Vec2> = b.dynamics.iter().map(|d| Vec2::new(d.transform.pos.x, d.transform.pos.z)).collect();
    let roads = road_obbs();
    let pad = yard_pad_obb();

    let mut candidates = vec![];
    for yaw in [0.0f32, FRAC_PI_2] {
        let mut z = -78.0f32;
        while z <= 78.0 {
            let mut x = -78.0f32;
            while x <= 78.0 {
                candidates.push((Vec2::new(x, z), yaw));
                x += 1.0;
            }
            z += 1.0;
        }
    }
    let mut rng = Rng::new(seed ^ 0x5245_5345_5256);
    for i in (1..candidates.len()).rev() {
        let j = rng.index(i + 1);
        candidates.swap(i, j);
    }

    for (center, yaw) in candidates {
        let Some(y0) = candidate_ok(b, center, yaw, spawn, enemies, patrol, &dyn_centers, &colliders, &roads, &pad) else {
            continue;
        };
        let water = build_reservoir(b, center, y0, yaw, seed);
        // Scatter has no colliders and the rule only clears colliders, so clear plants and loose debris
        // out of the finished basin and apron instead of rejecting the site.
        let keep_half = FOOTPRINT_HALF + Vec2::splat(0.6);
        for batch in scatter.iter_mut() {
            batch.transforms.retain(|t| !inside_rect(Vec2::new(t.pos.x, t.pos.z), center, keep_half, yaw));
        }
        scatter.retain(|batch| !batch.transforms.is_empty());
        return water;
    }
    vec![]
}

fn build_reservoir(b: &mut Builder, center: Vec2, y0: f32, yaw: f32, seed: u64) -> Vec<WaterVolume> {
    let world_rot = rot_y(yaw);
    let world_xf = Mat4::from_rotation_translation(world_rot, Vec3::new(center.x, y0, center.y));
    let col_half_y = (WALL_H + FOOTING) * 0.5;
    let col_center_y = (WALL_H - FOOTING) * 0.5;

    let walls = [
        ("reservoir_wall_n", 0.0f32, -1.0f32, true),
        ("reservoir_wall_s", 0.0f32, 1.0f32, true),
        ("reservoir_wall_e", 1.0f32, 0.0f32, false),
        ("reservoir_wall_w", -1.0f32, 0.0f32, false),
    ];
    let long_len = OUTER_HALF.x * 2.0;
    let short_len = INNER_HALF.y * 2.0;
    for (name, sx, sz, long) in walls {
        let len = if long { long_len } else { short_len };
        let local = wall_mesh(len, WALL_T);
        let (offset, extra_rot, col_half, col_local) = if long {
            // Long walls run along local X at z = +-6.2.
            let zc = sz * (INNER_HALF.y + WALL_T * 0.5);
            (Vec3::new(0.0, 0.0, zc), Quat::IDENTITY, Vec3::new(len * 0.5, col_half_y, WALL_T * 0.5), Vec3::new(0.0, col_center_y, zc))
        } else {
            // Short walls run along local Z at x = +-11.2.
            let xc = sx * (INNER_HALF.x + WALL_T * 0.5);
            (Vec3::new(xc, 0.0, 0.0), rot_y(FRAC_PI_2), Vec3::new(len * 0.5, col_half_y, WALL_T * 0.5), Vec3::new(xc, col_center_y, 0.0))
        };
        let xf = world_xf * Mat4::from_translation(offset) * Mat4::from_quat(extra_rot);
        let m = local.transformed(&xf);
        let col = Obb::new(world_xf.transform_point3(col_local), col_half, world_rot * extra_rot);
        b.static_mesh(name, m, MaterialKind::Concrete, vec![col], SurfaceKind::Concrete, true);
    }

    // Floor slab: top at the basin bed (y0), thickness 0.4 m.
    let mut floor = arch::slab_mesh(OUTER_HALF.x * 2.0, OUTER_HALF.y * 2.0, 0.4, 2.85, 0.0);
    kit::weather(&mut floor, 0.25, seed as u32 ^ 0x41);
    let floor_w = floor.transformed(&world_xf);
    let floor_bottom = -0.4f32;
    let floor_col = Obb::new(
        Vec3::new(center.x, y0 + (BASIN_COLLIDER_TOP + floor_bottom) * 0.5, center.y),
        Vec3::new(OUTER_HALF.x, (BASIN_COLLIDER_TOP - floor_bottom) * 0.5, OUTER_HALF.y),
        world_rot,
    );
    b.static_mesh("reservoir_floor", floor_w, MaterialKind::ConcreteStained, vec![floor_col], SurfaceKind::Concrete, true);

    // Apron ring, expansion joints and access ladder.
    let apron = apron_mesh().transformed(&world_xf);
    b.static_mesh("reservoir_apron", apron, MaterialKind::Concrete, vec![], SurfaceKind::Concrete, true);
    let joints = furniture_mesh(seed as u32 ^ 0x42).transformed(&world_xf);
    b.static_mesh("reservoir_joints", joints, MaterialKind::ConcreteStained, vec![], SurfaceKind::Concrete, false);
    let ladder = ladder_mesh().transformed(&world_xf);
    b.static_mesh("reservoir_ladder", ladder, MaterialKind::GalvanizedSteel, vec![], SurfaceKind::Metal, true);

    let level = y0 + WALL_H - WATER_BELOW_TOP;
    let half_extent = if (yaw - FRAC_PI_2).abs() < 1e-3 { Vec2::new(INNER_HALF.y, INNER_HALF.x) } else { INNER_HALF };
    vec![WaterVolume { center: Vec3::new(center.x, y0, center.y), half_extent, level, depth: WATER_DEPTH }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::check::level_hash;
    use crate::level::world::generate_level;
    use crate::types::{LevelDesc, LevelGenParams};

    fn footprint_of(l: &LevelDesc) -> Option<(Vec2, Vec2, f32)> {
        let w = l.water.first()?;
        // Water is axis aligned; long side decides yaw.
        let yaw = if w.half_extent.x >= w.half_extent.y { 0.0 } else { FRAC_PI_2 };
        Some((Vec2::new(w.center.x, w.center.z), w.half_extent, yaw))
    }

    fn reservoir_static<'a>(l: &'a LevelDesc, prefix: &str) -> Vec<&'a crate::types::StaticProp> {
        l.statics
            .iter()
            .filter(|s| l.meshes[s.mesh].name.starts_with(prefix))
            .collect()
    }

    fn validate_rules(l: &LevelDesc) {
        let Some(w) = l.water.first().copied() else { return };
        assert_eq!(l.water.len(), 1, "at most one reservoir");
        let (center, _half, yaw) = footprint_of(l).unwrap();
        let rot = rot_y(yaw);

        // Off the roads and paved pad, inside the compound.
        let limit = RING_R - 3.0;
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let lx = sx * FOOTPRINT_HALF.x;
            let lz = sz * FOOTPRINT_HALF.y;
            let p = center + Vec2::new((rot * Vec3::new(lx, 0.0, lz)).x, (rot * Vec3::new(lx, 0.0, lz)).z);
            assert!(p.length() <= limit + 1e-3, "reservoir outside compound: {:?} r={}", p, p.length());
        }
        let foot = footprint_obb(center, w.level, FOOTPRINT_HALF, yaw);
        for r in road_obbs() {
            assert!(obb_penetration(&foot, &r) <= 1e-4, "reservoir overlaps a spur road");
        }
        assert!(obb_penetration(&foot, &yard_pad_obb()) <= 1e-4, "reservoir overlaps the paved yard pad");

        // Flat within 0.15 m over the footprint (dense sample).
        let mut mn = f32::MAX;
        let mut mx = f32::MIN;
        for j in 0..31 {
            for i in 0..51 {
                let lx = -OUTER_HALF.x + 2.0 * OUTER_HALF.x * i as f32 / 50.0;
                let lz = -OUTER_HALF.y + 2.0 * OUTER_HALF.y * j as f32 / 30.0;
                let wv = rot * Vec3::new(lx, 0.0, lz);
                let h = l.heightfield.height_at(center.x + wv.x, center.y + wv.z);
                mn = mn.min(h);
                mx = mx.max(h);
            }
        }
        assert!(mx - mn <= 0.15 + 1e-4, "reservoir footprint not flat: span {}", mx - mn);

        // 25 m from player spawn.
        let spawn = Vec2::new(l.player_spawn.pos.x, l.player_spawn.pos.z);
        assert!(point_rect_dist(spawn, center, FOOTPRINT_HALF, yaw) >= 25.0, "reservoir too close to spawn");

        // 5 m from patrol points and enemy spawns.
        for p in &l.patrol_points {
            assert!(point_rect_dist(Vec2::new(p.x, p.z), center, FOOTPRINT_HALF, yaw) >= 5.0, "reservoir across patrol point {p:?}");
        }
        for e in &l.enemy_spawns {
            assert!(point_rect_dist(Vec2::new(e.pos.x, e.pos.z), center, FOOTPRINT_HALF, yaw) >= 5.0, "reservoir across enemy spawn {:?}", e.pos);
        }

        // 6 m from every other static prop's collider.
        let clearance = footprint_obb(center, mx, OUTER_HALF + Vec2::splat(6.0), yaw);
        for s in &l.statics {
            if l.meshes[s.mesh].name.starts_with("reservoir_") {
                continue;
            }
            for c in &s.colliders {
                assert!(obb_penetration(&clearance, c) <= 1e-4, "reservoir within 6 m of {}", l.meshes[s.mesh].name);
            }
        }

        // Four walls and floor exist with colliders.
        let wall_sets = ["reservoir_wall_n", "reservoir_wall_s", "reservoir_wall_e", "reservoir_wall_w"];
        let mut wall_cols = vec![];
        for name in wall_sets {
            let set = reservoir_static(l, name);
            assert!(!set.is_empty(), "missing static {name}");
            let cols: Vec<Obb> = set.iter().flat_map(|s| s.colliders.iter().copied()).collect();
            assert!(!cols.is_empty(), "{name} has no collider");
            wall_cols.extend(cols);
        }
        let floors = reservoir_static(l, "reservoir_floor");
        assert!(!floors.is_empty() && floors.iter().any(|s| !s.colliders.is_empty()), "floor missing collider");
        let wall_top = wall_cols.iter().map(|c| c.aabb().max.y).fold(f32::MIN, f32::max);
        assert!((wall_top - w.level - WATER_BELOW_TOP).abs() < 1e-4, "water surface not 0.35 below wall tops: top {wall_top} level {}", w.level);
        assert!((w.depth - WATER_DEPTH).abs() < 1e-6);
        assert!((wall_top - (mx + WALL_H)).abs() < 0.02, "walls not 1.3 m above surrounding ground: top {wall_top} ground {mx}");

        // B2: water lies entirely inside the inner faces of the walls and touches all four.
        let wx0 = w.center.x - w.half_extent.x;
        let wx1 = w.center.x + w.half_extent.x;
        let wz0 = w.center.z - w.half_extent.y;
        let wz1 = w.center.z + w.half_extent.y;
        let boxes: Vec<nocturne_core::Aabb> = wall_cols.iter().map(|c| c.aabb()).collect();
        let cx = w.center.x;
        let cz = w.center.z;
        let pos_x = boxes.iter().filter(|b| b.center().x > cx + 1e-2).map(|b| b.min.x).fold(f32::INFINITY, f32::min);
        let neg_x = boxes.iter().filter(|b| b.center().x < cx - 1e-2).map(|b| b.max.x).fold(f32::NEG_INFINITY, f32::max);
        let pos_z = boxes.iter().filter(|b| b.center().z > cz + 1e-2).map(|b| b.min.z).fold(f32::INFINITY, f32::min);
        let neg_z = boxes.iter().filter(|b| b.center().z < cz - 1e-2).map(|b| b.max.z).fold(f32::NEG_INFINITY, f32::max);
        assert!((wx1 - pos_x).abs() < 1e-3, "water crosses +X inner wall face: {wx1} vs {pos_x}");
        assert!((wx0 - neg_x).abs() < 1e-3, "water crosses -X inner wall face: {wx0} vs {neg_x}");
        assert!((wz1 - pos_z).abs() < 1e-3, "water crosses +Z inner wall face: {wz1} vs {pos_z}");
        assert!((wz0 - neg_z).abs() < 1e-3, "water crosses -Z inner wall face: {wz0} vs {neg_z}");
        // No water corner outside any wall collider footprint.
        for b in &boxes {
            let ox = wx0 < b.max.x - 1e-3 && wx1 > b.min.x + 1e-3;
            let oz = wz0 < b.max.z - 1e-3 && wz1 > b.min.z + 1e-3;
            assert!(!(ox && oz), "water overlaps a wall collider");
        }
            }

    #[test]
    fn reservoir_placement_rules_default_and_five_seeds() {
        let default_seed = LevelGenParams::default().seed;
        let seeds = [default_seed, 1u64, 7, 42, 1234, 2026];
        let mut placed = 0;
        for seed in seeds {
            let params = LevelGenParams { seed, ..LevelGenParams::fast() };
            let l = generate_level(&params);
            if seed == default_seed {
                assert_eq!(l.water.len(), 1, "default seed must place the reservoir");
            }
            if l.water.is_empty() {
                eprintln!("seed {seed}: no reservoir position qualifies");
                continue;
            }
            placed += 1;
            validate_rules(&l);
            eprintln!("seed {seed}: reservoir at {:?} level {:.2} half {:?}", l.water[0].center, l.water[0].level, l.water[0].half_extent);
        }
        assert!(placed >= 1, "reservoir must be placed for at least the default seed");
    }

    #[test]
    fn reservoir_deterministic_for_same_seed() {
        let params = LevelGenParams::fast();
        let a = generate_level(&params);
        let b = generate_level(&params);
        assert_eq!(level_hash(&a), level_hash(&b));
        assert_eq!(a.water, b.water);
        assert_eq!(a.water.len(), 1);
        assert_eq!(a.statics.len(), b.statics.len());
    }
}
