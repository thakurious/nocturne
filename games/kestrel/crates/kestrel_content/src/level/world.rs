//! level::world: the actual layout. See level/mod.rs for the site plan.

use super::builder::*;
use super::nature;
use crate::kit::{arch, equip, site, toybox, vnoise, Piece};
use crate::materials::{self, MaterialKind};
use crate::types::*;
use nocturne_procgen::meshkit::{Detail, Mb, MeshExt};
use nocturne_procgen::terrain::{self, FlatPad, TerrainParams};
use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::{MeshData, Obb, Rng, SurfaceKind, Transform};
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

pub const RING_R: f32 = 92.0;
pub const FENCE_R: f32 = 104.0;
pub const TOWER_R: f32 = 98.0;

pub(crate) fn yaw_z_to(dir: Vec3) -> f32 {
    dir.x.atan2(dir.z)
}
pub(crate) fn yaw_x_to(dir: Vec3) -> f32 {
    (-dir.z).atan2(dir.x)
}

/// Pads for every built area. `base` = flat floor height.
fn make_pads(base: f32) -> Vec<FlatPad> {
    let mut p = vec![];
    let mut add = |x: f32, z: f32, r: f32, f: f32, h: f32| p.push(FlatPad { center: v2(x, z), radius: r, falloff: f, height: Some(h) });
    add(4.0, 12.0, 38.0, 14.0, base); // yard
    add(-42.0, 8.0, 14.0, 10.0, base); // landing pad
    add(0.0, -37.0, 31.0, 10.0, base); // bunker cluster
    add(-32.0, -66.0, 8.0, 18.0, base + 7.0); // radar hill
    add(45.0, -68.0, 7.0, 9.0, base); // antenna
    add(61.0, -11.0, 34.0, 12.0, base); // container yard
    for z in [30.0, 16.0, 2.0, -12.0, -26.0, -40.0, -54.0, -68.0, -82.0] {
        add(-61.0, z, 15.0, 8.0, base); // range lanes
    }
    add(8.0, 54.0, 44.0, 14.0, base); // hangar + tanks
    add(0.0, 100.0, 11.0, 8.0, base); // gate
    for k in 0..3 {
        let a = TAU * [-0.125f32, -0.375, 0.375][k];
        add(TOWER_R * a.cos(), TOWER_R * a.sin(), 7.0, 8.0, base);
    }
    // ring road + spurs
    let n = 70;
    for i in 0..n {
        let a = TAU * i as f32 / n as f32;
        add(RING_R * a.cos(), RING_R * a.sin(), 7.0, 6.0, base);
    }
    for (a, b) in spurs() {
        let len = (b - a).length();
        let k = (len / 8.0).ceil() as usize;
        for i in 0..=k {
            let q = a.lerp(b, i as f32 / k as f32);
            add(q.x, q.y, 6.0, 5.0, base);
        }
    }
    p
}

/// Road spurs (start on the ring, end at an area edge).
pub fn spurs() -> Vec<(Vec2, Vec2)> {
    vec![(v2(0.0, RING_R), v2(0.0, FENCE_R - 1.0)), (v2(0.0, RING_R), v2(0.0, 36.0)), (v2(14.0, -RING_R), v2(14.0, -14.0)), (v2(RING_R, 14.0), v2(32.0, 14.0))]
}

fn ring_pts(r: f32, n: usize) -> Vec<Vec2> {
    (0..=n).map(|i| {
        let a = TAU * i as f32 / n as f32;
        v2(r * a.cos(), r * a.sin())
    }).collect()
}

fn road_ribbon(b: &Builder, mb: &mut Mb, pts: &[Vec2], width: f32, y_off: f32, uv_scale: f32) {
    let mut dist = 0.0;
    let mut prev: Option<(u32, u32)> = None;
    for i in 0..pts.len() {
        let p = pts[i];
        let t = if i + 1 < pts.len() { pts[i + 1] - p } else { p - pts[i - 1] };
        let n = Vec2::new(-t.y, t.x).normalize_or_zero();
        let (l, r) = (p - n * width / 2.0, p + n * width / 2.0);
        if i > 0 {
            dist += (p - pts[i - 1]).length();
        }
        let (yl, yr) = (b.ground(l.x, l.y) + y_off, b.ground(r.x, r.y) + y_off);
        let nl = b.hf.normal_at(l.x, l.y);
        let nr = b.hf.normal_at(r.x, r.y);
        let a = mb.v(Vec3::new(l.x, yl, l.y), nl, v2(0.0, dist * uv_scale));
        let c = mb.v(Vec3::new(r.x, yr, r.y), nr, v2(width * uv_scale, dist * uv_scale));
        if let Some((pa, pc)) = prev {
            // strip orientation: left->right with travel direction; CCW from above
            mb.quad(pa, pc, c, a);
        }
        prev = Some((a, c));
    }
}

fn polar(r: f32, a: f32) -> Vec2 {
    v2(r * a.cos(), r * a.sin())
}

/// Place a line of pieces merged into per-mesh statics (fences, walls, jersey lines).
fn place_merged(b: &mut Builder, key: &str, name: &str, xfs: &[Mat4], extra_cols: Vec<Obb>) {
    let (meshes, cols, surface) = {
        let ps = &b.pieces[key];
        let meshes: Vec<(MeshData, MaterialKind, String)> = ps.piece.meshes.iter().map(|m| (m.mesh.clone(), m.material, m.name.clone())).collect();
        (meshes, ps.piece.colliders.clone(), ps.piece.surface)
    };
    let mut all_cols = extra_cols;
    for x in xfs {
        let (s, r, t) = x.to_scale_rotation_translation();
        let _ = s;
        for c in &cols {
            all_cols.push(Obb::new(t + r * c.center, c.half, r * c.rot));
        }
    }
    for (k, (m, mat, mname)) in meshes.iter().enumerate() {
        let mut merged = MeshData::default();
        for x in xfs {
            merged.merge_xf(m, x);
        }
        b.static_mesh(&format!("{name}/{mname}"), merged, *mat, if k == 0 { std::mem::take(&mut all_cols) } else { vec![] }, surface, true);
    }
}

fn sand_drift(len: f32, h: f32, depth: f32, seed: u32) -> MeshData {
    // low asymmetric wedge: tall against the wall (z=0), tapering out to z=depth; ends taper
    let (nx, nz) = (14usize, 5usize);
    let mut mb = Mb::new();
    let mut ids = vec![];
    for j in 0..=nz {
        for i in 0..=nx {
            let x = -len / 2.0 + len * i as f32 / nx as f32;
            let z = depth * j as f32 / nz as f32;
            let tz = j as f32 / nz as f32;
            let tx = ((1.0 - (2.0 * i as f32 / nx as f32 - 1.0).powi(2)).max(0.0)).sqrt();
            let nse = 0.8 + 0.4 * vnoise(Vec3::new(x * 1.3, 0.0, z * 1.3), seed);
            let y = h * (1.0 - tz).powf(1.6) * tx * nse;
            ids.push(mb.v(Vec3::new(x, y - 0.05 * tz, z), Vec3::Y, v2(x, z)));
        }
    }
    for j in 0..nz {
        for i in 0..nx {
            let (a, c, d, e) = (ids[j * (nx + 1) + i], ids[(j + 1) * (nx + 1) + i], ids[(j + 1) * (nx + 1) + i + 1], ids[j * (nx + 1) + i + 1]);
            mb.quad(a, c, d, e);
        }
    }
    let mut m = mb.0;
    m.shade_smooth();
    m.fill_color([1.0; 4]);
    m
}

pub fn generate_level(p: &LevelGenParams) -> LevelDesc {
    let mut rng = Rng::new(p.seed ^ 0x6C65_7665);
    let base = terrain::FLOOR_HEIGHT;
    let pads = make_pads(base);
    let cell = 512.0 / (p.terrain_samples as f32 - 1.0);
    let tp = TerrainParams { seed: p.seed, samples: p.terrain_samples, cell, erosion_droplets: p.erosion_droplets, pads: pads.clone(), playable_radius: 125.0, rim_height: 55.0 };
    let td = terrain::generate_terrain(&tp);
    let hf = td.heightfield.clone();
    let mats = materials::material_defs(MaterialKind::all(), p.texture_size, p.seed);
    let mut b = Builder {
        hf,
        mats,
        meshes: vec![],
        mesh_ix: HashMap::new(),
        statics: vec![],
        dynamics: vec![],
        lights: vec![],
        pieces: HashMap::new(),
        base,
        tri_stats: HashMap::new(),
    };

    // ---------------------------------------------------------------- terrain chunks (with LOD1/LOD2 variants)
    for (i, c) in terrain::build_chunk_lods(&td, 64, &pads).into_iter().enumerate() {
        let name = format!("terrain_chunk_{i}");
        let mi = b.add_mesh(&name, c.lods[0].mesh.clone());
        b.add_mesh(&format!("{name}#lod1"), c.lods[1].mesh.clone());
        b.add_mesh(&format!("{name}#lod2"), c.lods[2].mesh.clone());
        b.statics.push(StaticProp { mesh: mi, material: mat_index(MaterialKind::Sand), transform: Transform::IDENTITY, colliders: vec![], surface: SurfaceKind::Sand, casts_shadow: true, is_terrain: true });
    }
    let terrain_end = b.statics.len();

    // ---------------------------------------------------------------- props (dynamic defs)
    let mut prop_defs = vec![];
    for dp in toybox::all(Detail::High) {
        let name = format!("prop/{:?}", dp.kind);
        let mi = b.add_mesh(&name, dp.mesh.clone());
        if dp.mesh.tri_count() > 2000 {
            let med = toybox::all(Detail::Medium).into_iter().find(|q| q.kind == dp.kind).unwrap();
            let lo = toybox::all(Detail::Low).into_iter().find(|q| q.kind == dp.kind).unwrap();
            b.add_mesh(&format!("{name}#lod1"), med.mesh);
            b.add_mesh(&format!("{name}#lod2"), lo.mesh);
        }
        prop_defs.push(PropDef { kind: dp.kind, mesh: mi, material: mat_index(dp.material), shape: dp.shape, density: dp.density, surface: dp.surface, health: dp.health, explosive: dp.explosive });
    }
    let parts = build_parts(&mut b);

    // ---------------------------------------------------------------- ground surfaces: roads, yard apron
    build_roads(&mut b);
    let yard_c = v2(4.0, 12.0);
    {
        let m = arch::slab_mesh(56.0, 44.0, 0.5, 5.6, 0.1);
        let mut m2 = m.clone();
        crate::kit::weather(&mut m2, 0.15, 5);
        let col = Obb::axis_aligned(Vec3::new(yard_c.x, base - 0.15, yard_c.y), Vec3::new(28.0, 0.25, 22.0));
        let mut mm = MeshData::default();
        mm.merge_xf(&m2, &Mat4::from_translation(Vec3::new(yard_c.x, base, yard_c.y)));
        b.static_mesh("yard_apron", mm, MaterialKind::Concrete, vec![col], SurfaceKind::Concrete, false);
    }
    let yard_top = base + 0.1;
    yard_dressing(&mut b, yard_top);

    // ---------------------------------------------------------------- toybox
    toybox_area(&mut b, yard_top);

    // ---------------------------------------------------------------- north: bunkers, walls, radar, antenna
    let bunker_a = b.piece("bunker_12x8", &|d| arch::bunker(12.0, 8.0, d));
    let bunker_b = b.piece("bunker_8x6", &|d| arch::bunker(8.0, 6.0, d));
    let mut bunker_roofs = vec![];
    for (key, x, z, yaw, w, d) in [(bunker_a.clone(), 0.0f32, -38.0f32, 0.0f32, 12.0f32, 8.0f32), (bunker_b.clone(), -23.0, -34.0, 0.12, 8.0, 6.0), (bunker_b.clone(), 24.0, -35.0, -0.1, 8.0, 6.0)] {
        let y = b.ground(x, z);
        let first = b.place(&key, Vec3::new(x, y, z), yaw, 1.0);
        let _ = (first, w, d);
        bunker_roofs.push(Vec3::new(x, y + 3.38 + 0.02, z));
        // interior lights (cool white), position from the lamp fixtures
        let rot = Quat::from_rotation_y(yaw);
        for s in [-1.0f32, 1.0] {
            let local = Vec3::new(s * w * 0.22, 2.4, 0.0);
            b.light(Vec3::new(x, y, z) + rot * local, [0.72, 0.84, 1.0], 6.0, 8.5, None, 0.05);
        }
    }
    // connecting low walls and a jersey line in front of the bunkers
    let low = b.piece("low_wall", &|d| site::low_wall(false, d));
    let jersey = b.piece("jersey", &|d| site::jersey(3.05, d));
    let sandbag = b.piece("sandbag_berm", &|d| site::sandbag_berm(d));
    let mut wall_xf = vec![];
    for k in 0..4 {
        let x = -19.0 + k as f32 * 3.05;
        let z = -31.6;
        wall_xf.push(Mat4::from_translation(Vec3::new(x, b.ground(x, z), z)) * Mat4::from_rotation_y(0.03));
    }
    for k in 0..4 {
        let x = 8.0 + k as f32 * 3.05;
        let z = -32.2;
        wall_xf.push(Mat4::from_translation(Vec3::new(x, b.ground(x, z), z)) * Mat4::from_rotation_y(-0.04));
    }
    place_merged(&mut b, &low, "bunker_walls", &wall_xf, vec![]);
    let mut j_xf = vec![];
    for k in 0..8 {
        let x = -14.0 + k as f32 * 3.9;
        let z = -24.0 + (k as f32 * 0.9).sin() * 0.4;
        j_xf.push(Mat4::from_translation(Vec3::new(x, b.ground(x, z), z)) * Mat4::from_rotation_y((k as f32 * 1.3).sin() * 0.05));
    }
    place_merged(&mut b, &jersey, "bunker_jersey", &j_xf, vec![]);
    for (x, z, yaw) in [(-9.0f32, -27.5f32, 0.2f32), (11.0, -27.0, -0.3), (19.0, -29.0, 0.4)] {
        b.place(&sandbag, Vec3::new(x, b.ground(x, z), z), yaw, 1.0);
    }
    // radar on its hill
    let radar = b.piece("radar", &|d| equip::radar(d));
    let rp = v2(-32.0, -66.0);
    b.place(&radar, Vec3::new(rp.x, b.ground(rp.x, rp.y), rp.y), 0.35, 1.0);
    // antenna tower
    let ant = b.piece("antenna_tower", &|d| equip::antenna_tower(d));
    let ap = v2(45.0, -68.0);
    let ay = b.ground(ap.x, ap.y);
    b.place(&ant, Vec3::new(ap.x, ay, ap.y), 0.0, 1.0);
    let beacon = b.piece("beacon", &|d| equip::beacon(d));
    b.place(&beacon, Vec3::new(ap.x, ay + 36.45, ap.y), 0.0, 1.0);
    b.light(Vec3::new(ap.x, ay + 37.0, ap.y), [1.0, 0.06, 0.03], 7.0, 30.0, None, 0.9);
    b.light(Vec3::new(ap.x, ay + 18.0, ap.y), [1.0, 0.06, 0.03], 4.0, 18.0, None, 0.9);

    // ---------------------------------------------------------------- east: container yard
    let tower_data = container_yard(&mut b, &mut rng);
    let _ = tower_data;

    // ---------------------------------------------------------------- west: firing range
    range_area(&mut b, &mut rng);

    // ---------------------------------------------------------------- south: hangar, tank farm, trailer
    hangar_area(&mut b, &mut rng, yard_top);

    // ---------------------------------------------------------------- ring road furniture, towers, fence, gate
    let towers = perimeter(&mut b);

    // ---------------------------------------------------------------- landing pad + yard dressing
    let pad = b.piece("landing_pad", &|d| site::landing_pad(11.0, d));
    b.place(&pad, Vec3::new(-42.0, b.ground(-42.0, 8.0), 8.0), 0.0, 1.0);
    b.light(Vec3::new(-42.0, base + 3.0, 8.0), [1.0, 0.6, 0.3], 10.0, 20.0, Some((Vec3::NEG_Y, 0.9, 1.4)), 0.0);
    // yard floodlights on tripods
    let flood = b.piece("floodlight", &|d| equip::floodlight(d));
    for (x, z, yaw) in [(-20.0f32, 28.0f32, 0.8f32), (30.0, 20.0, -0.9)] {
        b.place(&flood, Vec3::new(x, yard_top, z), yaw, 1.0);
        let rot = Quat::from_rotation_y(yaw);
        let lp = Vec3::new(x, yard_top + 2.2, z) + rot * Vec3::new(0.0, 0.0, -0.3);
        b.light(lp, [1.0, 0.78, 0.5], 14.0, 24.0, Some((rot * Vec3::new(0.0, -0.3, -1.0).normalize(), 0.45, 0.9)), 0.0);
    }

    // Night rig (lighting owner). Palette: blue moonlight, amber sodium on the ring road, pale green-white mercury
    // masts over the yard, warm tungsten work lights and bunker doors, red beacons. Only three masts, with tight
    // cones, placed to the side and behind the spawn view: separate pools with moonlit gaps between them read far
    // better than an evenly floodlit slab. Each mast's arm points at the yard centre; the lamp aims down and inward.
    let mast = b.piece("light_pylon", &|d| equip::light_pylon(d));
    let yard_c = v2(4.0, 12.0);
    for (x, z) in [(-25.5f32, 10.0f32), (33.5, -11.5), (-12.0, -12.0)] {
        let inward = (yard_c - v2(x, z)).normalize();
        let yaw = (-inward.y).atan2(inward.x); // local +X (the arm) -> inward
        let y = b.ground(x, z);
        b.place(&mast, Vec3::new(x, y, z), yaw, 1.0);
        let rot = Quat::from_rotation_y(yaw);
        let lp = Vec3::new(x, y, z) + rot * equip::LAMP_OFFSET + Vec3::new(0.0, -0.12, 0.0);
        let aim = (Vec3::new(inward.x, 0.0, inward.y) * 0.75 + Vec3::NEG_Y).normalize();
        // Pale mercury-vapour green-white: the complement of the sodium road, cooler than the tungsten work lights.
        b.light(lp, [0.70, 0.95, 0.84], 40.0, 34.0, Some((aim, 0.50, 0.95)), 0.0);
    }
    // Two low work lights raking across the toybox stacks from the side: long shadows, strong shape.
    for (x, z, tx, tz) in [(-12.5f32, 27.5f32, 6.0f32, 16.0f32), (20.5, 6.5, 6.0, 16.0)] {
        let to = v2(tx - x, tz - z).normalize();
        let yaw = (-to.x).atan2(-to.y); // lamp head faces local -Z
        b.place(&flood, Vec3::new(x, yard_top, z), yaw, 1.0);
        let lp = Vec3::new(x, yard_top + 2.2, z) + Vec3::new(to.x, 0.0, to.y) * 0.3;
        b.light(lp, [1.0, 0.80, 0.55], 26.0, 28.0, Some((Vec3::new(to.x, -0.20, to.y).normalize(), 0.42, 0.85)), 0.0);
    }

    // ---------------------------------------------------------------- nature + dressing
    let rubble = nature::populate(&mut b, &mut rng, &pads);
    dress_bases(&mut b, &mut rng);

    // ---------------------------------------------------------------- gameplay data
    let spawn = Vec3::new(6.0, yard_top, 31.5);
    let mut enemies = vec![];
    for (x, h, z) in [(52.0f32, 6.0f32, -14.0f32), (70.0, 7.5, -6.0), (62.0, 5.5, -20.0), (78.0, 6.5, -18.0), (-32.0, 9.0, -64.0), (-38.0, 8.0, -70.0), (-26.0, 10.0, -68.0)] {
        let y = b.ground(x, z) + h;
        enemies.push(EnemySpawn { kind: EnemyKind::Drone, pos: Vec3::new(x, y, z) });
    }
    for (x, z) in [(-4.0f32, 44.0f32), (-28.0, 44.0), (8.0, 62.0), (-62.0, -20.0), (-58.0, -48.0), (-66.0, 8.0)] {
        enemies.push(EnemySpawn { kind: EnemyKind::Walker, pos: Vec3::new(x, b.ground(x, z), z) });
    }
    for r in &bunker_roofs {
        enemies.push(EnemySpawn { kind: EnemyKind::Turret, pos: *r });
    }
    for x in [-8.0f32, 8.0] {
        enemies.push(EnemySpawn { kind: EnemyKind::Turret, pos: Vec3::new(x, b.ground(x, FENCE_R - 7.0), FENCE_R - 7.0) });
    }
    let mut patrol = vec![];
    for i in 0..24 {
        let a = TAU * i as f32 / 24.0 + 0.05;
        let q = polar(RING_R, a);
        patrol.push(Vec3::new(q.x, b.ground(q.x, q.y), q.y));
    }
    for (a, c) in spurs() {
        let m = (a + c) * 0.5;
        patrol.push(Vec3::new(m.x, b.ground(m.x, m.y), m.y));
    }
    let mut pois: Vec<(String, Vec3)> = vec![];
    // W4-W11
    let mut rubble = rubble; // W4-W11
    let water = super::reservoir::place_reservoir(&mut b, p.seed, spawn, &enemies, &patrol, &mut rubble); // W4-W11
    if let Some(w) = water.first() { // W4-W11
        pois.push(("reservoir".into(), Vec3::new(w.center.x, w.center.y, w.center.z))); // W4-W11
    } // W4-W11
    let gp = |b: &Builder, x: f32, z: f32| Vec3::new(x, b.ground(x, z), z);
    pois.push(("spawn".into(), spawn));
    pois.push(("yard".into(), gp(&b, 4.0, 12.0)));
    pois.push(("toybox".into(), gp(&b, 6.0, 16.0)));
    pois.push(("bunkers".into(), gp(&b, 0.0, -29.0)));
    pois.push(("radar".into(), gp(&b, -32.0, -58.0)));
    pois.push(("containers".into(), gp(&b, 58.0, 2.0)));
    pois.push(("range".into(), gp(&b, -61.0, 26.0)));
    pois.push(("hangar".into(), gp(&b, -16.0, 44.0)));
    pois.push(("tanks".into(), gp(&b, 24.0, 44.0)));
    pois.push(("tower_ne".into(), towers[0]));
    pois.push(("tower_nw".into(), towers[1]));
    pois.push(("tower_sw".into(), towers[2]));
    pois.push(("gate".into(), gp(&b, 0.0, FENCE_R - 8.0)));
    // overlook: a high, fairly flat rim point 130..190 m out on the north-west side (looking back over everything)
    let mut best = (f32::MIN, Vec3::ZERO);
    for r in (128..190).step_by(2) {
        for a in 0..48 {
            let ang = -PI + 0.15 * PI + a as f32 * 0.022 * PI;
            let q = polar(r as f32, ang);
            if !b.hf.contains_xz(q.x, q.y) {
                continue;
            }
            let h = b.ground(q.x, q.y);
            let n = b.hf.normal_at(q.x, q.y);
            let score = h - r as f32 * 0.25 + n.y * 10.0;
            if h > base + 12.0 && n.y > 0.85 && score > best.0 {
                best = (score, Vec3::new(q.x, h, q.y));
            }
        }
    }
    if best.0 == f32::MIN {
        // fall back to the highest sample in that sector
        for r in (128..190).step_by(2) {
            for a in 0..48 {
                let ang = -PI + 0.15 * PI + a as f32 * 0.022 * PI;
                let q = polar(r as f32, ang);
                let h = b.ground(q.x, q.y);
                if h > best.1.y {
                    best.1 = Vec3::new(q.x, h, q.y);
                    best.0 = 0.0;
                }
            }
        }
    }
    pois.push(("overlook".into(), best.1 + Vec3::new(0.0, 1.7, 0.0)));

    let _ = terrain_end;
    let tri_total: usize = b.meshes.iter().map(|m| m.mesh.tri_count()).sum();
    let _ = tri_total;
    LevelDesc {
        seed: p.seed,
        heightfield: b.hf.clone(),
        meshes: b.meshes,
        materials: b.mats,
        statics: b.statics,
        scatter: rubble,
        prop_defs,
        dynamics: b.dynamics,
        lights: b.lights,
        player_spawn: Transform::from_pos_rot(spawn, Quat::IDENTITY),
        enemy_spawns: enemies,
        patrol_points: patrol,
        points_of_interest: pois,
        parts,
        water, // W4-W11
    }
}

fn build_roads(b: &mut Builder) {
    let mut mb = Mb::new();
    road_ribbon(b, &mut mb, &ring_pts(RING_R, 180), 6.0, 0.05, 1.0);
    for (a, c) in spurs() {
        let n = ((c - a).length() / 4.0).ceil() as usize;
        let pts: Vec<Vec2> = (0..=n).map(|i| a.lerp(c, i as f32 / n as f32)).collect();
        road_ribbon(b, &mut mb, &pts, 5.0, 0.055, 1.0);
    }
    let mut m = mb.0;
    m.recompute_tangents();
    m.fill_color([1.0; 4]);
    b.static_mesh("roads", m, MaterialKind::Asphalt, vec![], SurfaceKind::Concrete, false);
    // dashed centre line on the ring (white) and edge lines
    let mut mk = Mb::new();
    let n = 180;
    for i in 0..n {
        if i % 3 != 0 {
            continue;
        }
        let a0 = TAU * i as f32 / n as f32;
        let a1 = TAU * (i as f32 + 1.2) / n as f32;
        let pts: Vec<Vec2> = (0..=3).map(|k| polar(RING_R, a0 + (a1 - a0) * k as f32 / 3.0)).collect();
        road_ribbon(b, &mut mk, &pts, 0.15, 0.075, 1.0);
    }
    let mut mm = mk.0;
    mm.recompute_tangents();
    mm.fill_color([1.0; 4]);
    b.static_mesh("road_markings", mm, MaterialKind::PaintedMetalWhite, vec![], SurfaceKind::Concrete, false);
}

fn lay_box(b: &mut Builder, kind: PropKind, centre_xz: Vec2, y_base: f32, half_y: f32, rot: Quat) {
    b.dynamic(kind, Vec3::new(centre_xz.x, y_base + half_y + 0.0015, centre_xz.y), rot);
}

fn toybox_area(b: &mut Builder, top: f32) {
    let g = 1.0015f32;
    // ---- wood crate pyramid (4-3-2-1)
    let c0 = v2(-4.0, 14.0);
    for lvl in 0..4 {
        let n = 4 - lvl;
        for i in 0..n {
            let x = c0.x + (i as f32 - (n as f32 - 1.0) / 2.0) * g;
            b.dynamic(PropKind::WoodCrate, Vec3::new(x, top + 0.5 + 0.0015 + lvl as f32 * g, c0.y), Quat::IDENTITY);
        }
    }
    // ---- metal crate cube 2x2x2
    for ix in 0..2 {
        for iy in 0..2 {
            for iz in 0..2 {
                b.dynamic(PropKind::MetalCrate, Vec3::new(11.0 + ix as f32 * 0.8015, top + 0.4 + 0.0015 + iy as f32 * 0.8015, 16.0 + iz as f32 * 0.8015), Quat::IDENTITY);
            }
        }
    }
    // ---- barrel pyramid (3-2-1) of plain barrels, standing
    let bc = v2(1.5, 22.0);
    for lvl in 0..3 {
        let n = 3 - lvl;
        for i in 0..n {
            let x = bc.x + (i as f32 - (n as f32 - 1.0) / 2.0) * 0.5815;
            b.dynamic(PropKind::Barrel, Vec3::new(x, top + 0.44 + 0.0015 + lvl as f32 * 0.8815, bc.y), Quat::IDENTITY);
        }
    }
    // ---- row of explosive barrels at a safe distance
    for i in 0..6 {
        b.dynamic(PropKind::ExplosiveBarrel, Vec3::new(26.5, top + 0.44 + 0.0015, -2.0 + i as f32 * 0.6215), Quat::IDENTITY);
    }
    for i in 0..4 {
        b.dynamic(PropKind::GasCanister, Vec3::new(24.2, top + 0.45 + 0.0015, -1.5 + i as f32 * 0.3), Quat::IDENTITY);
    }
    // ---- concrete block wall, running bond
    for row in 0..4 {
        for i in 0..4 {
            let off = if row % 2 == 0 { 0.0 } else { 0.3 };
            b.dynamic(PropKind::ConcreteBlock, Vec3::new(-14.0 + i as f32 * 0.6015 + off, top + 0.15 + 0.0015 + row as f32 * 0.3015, 22.0), Quat::IDENTITY);
        }
    }
    // ---- tyre stacks
    for (x, z, n) in [(17.0f32, 24.0f32, 4usize), (19.0, 23.0, 3), (-18.0, 20.0, 5)] {
        for k in 0..n {
            b.dynamic(PropKind::Tire, Vec3::new(x, top + 0.11 + 0.0015 + k as f32 * 0.2215, z), Quat::IDENTITY);
        }
    }
    // ---- pallets with crates
    for k in 0..3 {
        b.dynamic(PropKind::Pallet, Vec3::new(-9.0, top + 0.072 + 0.0015 + k as f32 * 0.1455, 24.0), Quat::IDENTITY);
    }
    b.dynamic(PropKind::WoodCrate, Vec3::new(-9.0, top + 0.0015 + 0.4365 + 0.5 + 0.0015, 24.0), Quat::IDENTITY);
    // ---- leaning planks against a crate (ramp up to the crate top)
    for (cx, cz, flip) in [(2.5f32, 27.0f32, 1.0f32), (-14.0, 15.0, -1.0)] {
        b.dynamic(PropKind::WoodCrate, Vec3::new(cx, top + 0.5 + 0.0015, cz), Quat::IDENTITY);
        let (xe, ye) = (0.5f32, 1.0f32);
        let theta = 25f32.to_radians();
        let d = ye / theta.tan();
        let g0 = Vec2::new(xe + d, 0.0);
        let u = Vec2::new(-theta.cos(), theta.sin());
        let n = Vec2::new(theta.sin(), theta.cos());
        let centre = g0 + u * 1.2 + n * (0.025 + 0.0015);
        let rot = Quat::from_rotation_z(PI - theta);
        let rot = if flip < 0.0 { Quat::from_rotation_y(PI) * rot } else { rot };
        let x = cx + flip * centre.x;
        b.dynamic(PropKind::Plank, Vec3::new(x, top + 0.0015 + centre.y, cz), rot);
    }
    // ---- flat planks stacked
    for k in 0..4 {
        b.dynamic(PropKind::Plank, Vec3::new(12.0, top + 0.025 + 0.0015 + k as f32 * 0.0515, 28.5), Quat::IDENTITY);
    }
    // ---- ramp with spheres on the plateau (see ramp piece)
    let ramp = b.piece("toy_ramp", &|d| toy_ramp(d));
    let rp = Vec3::new(-13.0, top, 4.0);
    b.place(&ramp, rp, 0.0, 1.0);
    for i in 0..3 {
        b.dynamic(PropKind::Sphere, Vec3::new(rp.x - 1.5 + i as f32 * 1.5015, top + 1.5 + 0.5 + 0.0015, rp.z - 1.1), Quat::IDENTITY);
    }
    // ---- cones along the edge + dummies
    for i in 0..5 {
        b.dynamic(PropKind::Cone, Vec3::new(-20.0 + i as f32 * 2.0, top + 0.35 + 0.0015, 31.0), Quat::IDENTITY);
    }
    for (x, z, yaw) in [(18.0f32, 9.0f32, 0.3f32), (22.0, 12.0, -0.2), (14.0, 5.0, 0.1)] {
        b.dynamic(PropKind::TargetDummy, Vec3::new(x, top + 0.86 + 0.0015, z), Quat::from_rotation_y(yaw));
    }
}

/// Toy ramp piece: 5 m wide, plateau 2.2 m deep at height 1.4 (z in [-2.2,0]), slope 6 m long down to +Z.
/// Colliders: plateau box + a slab whose top coincides with the slope surface.
fn toy_ramp(d: Detail) -> Piece {
    use nocturne_procgen::meshkit::*;
    let (w, h, plat, run) = (5.0f32, 1.4f32, 2.2f32, 6.0f32);
    let mut p = Part::with(d);
    p.add(&wedge(Vec3::new(w, h, run)), Xf::at(0.0, 0.0, run / 2.0));
    p.bevel_box(Xf::at(0.0, h / 2.0, -plat / 2.0), Vec3::new(w / 2.0, h / 2.0, plat / 2.0), 0.04);
    let mut m = p.finish();
    crate::kit::weather(&mut m, 0.5, 17);
    let len = (h * h + run * run).sqrt();
    let dir = Vec3::new(0.0, -h, run).normalize();
    let nrm = Vec3::new(0.0, run, h).normalize();
    let c = Vec3::new(0.0, h / 2.0, run / 2.0) - nrm * 0.1;
    Piece::new("toy_ramp", SurfaceKind::Concrete)
        .mesh("body", m, MaterialKind::Concrete)
        .col_obb(c, Vec3::new(w / 2.0, 0.1, len / 2.0), Quat::from_rotation_arc(Vec3::Z, dir))
        .col(Vec3::new(0.0, h / 2.0, -plat / 2.0), Vec3::new(w / 2.0, h / 2.0, plat / 2.0))
}

fn container_yard(b: &mut Builder, rng: &mut Rng) -> usize {
    // (x, z, yaw, tint, stacked, open)
    let rows: Vec<(f32, f32, f32, usize, bool, bool)> = vec![
        (44.0, -24.0, 0.0, 0, false, false), (50.8, -24.0, 0.0, 1, true, false), (57.6, -24.0, 0.0, 2, false, false), (64.4, -24.0, 0.0, 3, true, false),
        (47.5, -17.2, 0.0, 4, false, false), (54.3, -17.2, 0.0, 1, false, false), (62.0, -17.2, 0.0, 2, false, true),
        (44.0, -9.6, 0.0, 3, false, false), (50.8, -9.6, 0.0, 0, false, false), (70.0, -9.6, 0.0, 1, false, false), (76.8, -9.6, 0.0, 4, false, false),
        (80.5, -19.0, FRAC_PI_2, 2, false, false), (70.2, -23.0, 0.0, 3, false, false), (58.0, -2.2, 0.0, 0, false, false),
    ];
    let mut n = 0;
    for (x, z, yaw, tint, stacked, open) in rows {
        let jx = rng.range(-0.25, 0.25);
        let jz = rng.range(-0.12, 0.12);
        let jy = rng.range(-0.012, 0.012);
        let (px, pz, py) = (x + jx, z + jz, yaw + jy);
        let key = if open { format!("container_open_{tint}") } else { format!("container_{tint}") };
        let key = b.piece(&key, &move |d| {
            let _ = d;
            if open { arch::container_open(tint) } else { arch::container_closed(tint) }
        });
        let gy = b.ground(px, pz);
        b.place(&key, Vec3::new(px, gy, pz), py, 1.0);
        n += 1;
        if stacked {
            let k2 = b.piece("container_1", &|_| arch::container_closed(1));
            b.place(&k2, Vec3::new(px + 0.02, gy + 2.59 + 0.0015, pz + 0.01), py + 0.002, 1.0);
            n += 1;
        }
    }
    // fill lights in the lanes (cool + warm mix) and a floodlight
    for (x, z, c) in [(52.0f32, -20.5f32, [0.7f32, 0.85, 1.0f32]), (68.0, -13.0, [1.0, 0.7, 0.4]), (54.0, -6.0, [0.7, 0.85, 1.0]), (76.0, -4.0, [1.0, 0.7, 0.4])] {
        b.light(Vec3::new(x, b.ground(x, z) + 3.6, z), c, 9.0, 14.0, None, 0.05);
    }
    // pallets, crates and tyres in the lanes (as real dynamics, resting on the ground)
    let top = b.base;
    for (x, z) in [(49.0f32, -20.5f32), (56.5, -13.2)] {
        let gy = b.ground(x, z);
        b.dynamic(PropKind::Pallet, Vec3::new(x, gy + 0.072 + 0.0015, z), Quat::IDENTITY);
        b.dynamic(PropKind::WoodCrate, Vec3::new(x, gy + 0.144 + 0.5 + 0.003, z), Quat::IDENTITY);
    }
    for k in 0..3 {
        let gy = b.ground(66.0, -20.2);
        b.dynamic(PropKind::Barrel, Vec3::new(66.0 + k as f32 * 0.5815, gy + 0.44 + 0.0015, -20.2), Quat::IDENTITY);
    }
    let _ = top;
    n
}

fn range_area(b: &mut Builder, rng: &mut Rng) {
    let low = b.piece("low_wall", &|d| site::low_wall(false, d));
    // lane dividers (low walls along Z), merged per divider
    for xd in [-68.5f32, -63.5, -58.5, -53.5] {
        let mut xfs = vec![];
        let mut z = 27.0;
        while z > -32.0 {
            let y = b.ground(xd, z);
            xfs.push(Mat4::from_translation(Vec3::new(xd, y, z)) * Mat4::from_rotation_y(FRAC_PI_2));
            z -= 3.05;
        }
        place_merged(b, &low, &format!("range_divider_{}", xd as i32), &xfs, vec![]);
    }
    // firing line slab + shooting benches
    let slab = b.piece("slab_16x5", &|_| site::slab(16.0, 5.0, 4.0));
    let fl = Vec3::new(-61.0, b.ground(-61.0, 31.5), 31.5);
    b.place(&slab, fl, 0.0, 1.0);
    for k in 0..3 {
        let x = -66.0 + k as f32 * 5.0;
        let y = b.ground(x, 30.0) + 0.1;
        b.place(&low, Vec3::new(x, y, 30.0), 0.0, 1.0);
    }
    // targets at 25/50/100 m from the firing line (z = 29)
    for (lane, dist, dia) in [(-66.0f32, 25.0f32, 0.6f32), (-61.0, 50.0, 0.9), (-56.0, 100.0, 1.6), (-66.0, 100.0, 1.6), (-61.0, 25.0, 0.6), (-56.0, 50.0, 0.9)] {
        let key = format!("target_frame_{}", (dia * 100.0) as i32);
        let key = b.piece(&key, &move |d| site::target_frame(dia, d));
        let z = 29.0 - dist;
        b.place(&key, Vec3::new(lane, b.ground(lane, z), z), 0.0, 1.0);
    }
    // bullet trap
    let bt = b.piece("bullet_trap", &|d| site::bullet_trap(d));
    b.place(&bt, Vec3::new(-61.0, b.ground(-61.0, -78.0), -78.0), 0.0, 1.0);
    for (x, z) in [(-66.0f32, 12.0f32), (-61.0, -6.0), (-56.0, 4.0)] {
        let y = b.ground(x, z);
        b.dynamic(PropKind::TargetDummy, Vec3::new(x, y + 0.86 + 0.0015, z), Quat::from_rotation_y(rng.range(-0.2, 0.2)));
    }
    b.light(Vec3::new(-61.0, b.base + 4.0, 31.0), [1.0, 0.8, 0.55], 12.0, 20.0, None, 0.0);
}

fn hangar_area(b: &mut Builder, rng: &mut Rng, _yard_top: f32) {
    let hangar = b.piece("hangar", &|d| arch::hangar(d));
    let hp = Vec3::new(-16.0, b.ground(-16.0, 58.0), 66.0);
    b.place(&hangar, hp, PI, 1.0);
    let rot = Quat::from_rotation_y(PI);
    for i in 0..3 {
        for j in 0..2 {
            let local = Vec3::new(-5.0 + i as f32 * 5.0, 4.9, -3.15 + j as f32 * 3.15);
            b.light(hp + rot * local, [0.78, 0.88, 1.0], 9.0, 11.0, None, 0.03);
        }
    }
    // tank farm
    let tank = b.piece("fuel_tank", &|d| equip::fuel_tank(d));
    for z in [52.0f32, 61.0] {
        b.place(&tank, Vec3::new(22.0, b.ground(22.0, z), z), 0.0, 1.0);
    }
    let gen = b.piece("generator", &|d| equip::generator(d));
    for (x, z) in [(38.0f32, 51.0f32), (38.0, 57.0)] {
        b.place(&gen, Vec3::new(x, b.ground(x, z), z), -FRAC_PI_2, 1.0);
        b.light(Vec3::new(x + 1.6, b.ground(x, z) + 1.4, z), [1.0, 0.82, 0.55], 3.0, 6.0, None, 0.1);
    }
    let pipe = b.piece("pipe_run", &|d| equip::pipe_run(d));
    b.place(&pipe, Vec3::new(31.0, b.ground(31.0, 66.0), 66.0), 0.0, 1.0);
    b.place(&pipe, Vec3::new(31.0, b.ground(31.0, 44.0), 44.0), 0.0, 1.0);
    let reel = b.piece("cable_reel", &|d| equip::cable_reel(d));
    for (x, z, yaw) in [(-4.0f32, 46.0f32, 0.3f32), (-1.0, 47.5, 1.2)] {
        b.place(&reel, Vec3::new(x, b.ground(x, z), z), yaw, 1.0);
    }
    let trailer = b.piece("flatbed_trailer", &|d| equip::flatbed_trailer(d));
    b.place(&trailer, Vec3::new(-40.0, b.ground(-40.0, 40.0), 40.0), 0.18, 1.0);
    // chain-reaction cluster: explosive barrels + gas canisters between the tanks and the generators
    let c = v2(31.5, 54.0);
    for i in 0..3 {
        for j in 0..2 {
            let x = c.x + i as f32 * 0.5815;
            let z = c.y + j as f32 * 0.5815;
            b.dynamic(PropKind::ExplosiveBarrel, Vec3::new(x, b.ground(x, z) + 0.44 + 0.0015, z), Quat::IDENTITY);
        }
    }
    for i in 0..5 {
        let x = 29.0 + i as f32 * 0.32;
        b.dynamic(PropKind::GasCanister, Vec3::new(x, b.ground(x, 49.0) + 0.45 + 0.0015, 49.0), Quat::IDENTITY);
    }
    for k in 0..4 {
        let x = -22.0;
        let y = b.ground(x, 44.0);
        b.dynamic(PropKind::Tire, Vec3::new(x, y + 0.11 + 0.0015 + k as f32 * 0.2215, 44.0), Quat::IDENTITY);
    }
    for k in 0..3 {
        let y = b.ground(-9.0, 42.0);
        b.dynamic(PropKind::MetalCrate, Vec3::new(-9.0, y + 0.4015 + k as f32 * 0.8015, 42.0 + rng.range(0.0, 0.0)), Quat::IDENTITY);
    }
}

/// Ring-road pylons, jersey barriers at junctions, watchtowers, fence + gate. Returns the tower POI positions.
fn perimeter(b: &mut Builder) -> Vec<Vec3> {
    let pylon = b.piece("light_pylon", &|d| equip::light_pylon(d));
    let n = 25;
    for i in 0..n {
        let a = TAU * (i as f32 + 0.5) / n as f32;
        let p = polar(RING_R - 4.2, a);
        // skip where a spur junction would collide
        if (p.x.abs() < 6.0 && p.y.abs() > RING_R - 12.0) || (p.y.abs() < 20.0 && p.x > RING_R - 10.0) || (p.x - 14.0).abs() < 4.5 && p.y < -(RING_R - 12.0) {
            continue;
        }
        let y = b.ground(p.x, p.y);
        let yaw = -a; // arm (+X) points radially outward over the road
        b.place(&pylon, Vec3::new(p.x, y, p.y), yaw, 1.0);
        let rot = Quat::from_rotation_y(yaw);
        let lp = Vec3::new(p.x, y, p.y) + rot * equip::LAMP_OFFSET + Vec3::new(0.0, -0.12, 0.0);
        b.light(lp, [1.0, 0.62, 0.28], 26.0, 24.0, Some((Vec3::NEG_Y, 0.55, 1.05)), 0.02);
    }
    // spur pylons
    for (x, z, yaw) in [(4.0f32, 76.0f32, FRAC_PI_2), (-4.0, 58.0, PI + FRAC_PI_2), (18.5, -56.0, -FRAC_PI_2 + PI), (56.0, 18.0, PI)] {
        let y = b.ground(x, z);
        b.place(&pylon, Vec3::new(x, y, z), yaw, 1.0);
        let rot = Quat::from_rotation_y(yaw);
        b.light(Vec3::new(x, y, z) + rot * equip::LAMP_OFFSET + Vec3::new(0.0, -0.12, 0.0), [1.0, 0.62, 0.28], 26.0, 24.0, Some((Vec3::NEG_Y, 0.55, 1.05)), 0.02);
    }
    // jersey barriers flanking each spur junction
    let jersey = b.piece("jersey", &|d| site::jersey(3.05, d));
    let mut xfs = vec![];
    for (a, dir) in spurs() .into_iter().skip(1).map(|(a, c)| (a, (c - a).normalize())) {
        let side = v2(-dir.y, dir.x);
        for s in [-1.0f32, 1.0] {
            for k in 0..2 {
                let q = a + dir * (7.0 + k as f32 * 3.4) + side * s * 3.6;
                let yaw = yaw_x_to(Vec3::new(dir.x, 0.0, dir.y));
                xfs.push(Mat4::from_translation(Vec3::new(q.x, b.ground(q.x, q.y), q.y)) * Mat4::from_rotation_y(yaw));
            }
        }
    }
    place_merged(b, &jersey, "junction_jersey", &xfs, vec![]);
    // watchtowers
    let tower = b.piece("watchtower", &|d| arch::watchtower(d));
    let bk = b.piece("beacon", &|d| equip::beacon(d));
    let mut pois = vec![];
    for a in [-0.125f32, -0.375, 0.375] {
        let ang = TAU * a;
        let p = polar(TOWER_R, ang);
        let y = b.ground(p.x, p.y);
        let to_c = Vec3::new(-p.x, 0.0, -p.y);
        let yaw = yaw_x_to(to_c);
        b.place(&tower, Vec3::new(p.x, y, p.y), yaw, 1.0);
        let rot = Quat::from_rotation_y(yaw);
        let bp = Vec3::new(p.x, y, p.y) + rot * Vec3::new(0.0, 8.95, 0.0);
        b.place(&bk, bp, 0.0, 1.0);
        b.light(bp + Vec3::new(0.0, 0.3, 0.0), [1.0, 0.06, 0.03], 6.0, 26.0, None, 0.9);
        b.light(Vec3::new(p.x, y, p.y) + rot * Vec3::new(-2.2, 6.9, 2.2), [1.0, 0.85, 0.6], 12.0, 18.0, Some((rot * Vec3::new(0.3, -0.5, 1.0).normalize(), 0.3, 0.7)), 0.0);
        pois.push(Vec3::new(p.x, y + 6.4, p.y));
    }
    // fence ring with the gate gap
    let fence = b.piece("fence_panel", &|d| site::fence_panel(d));
    let np = (TAU * FENCE_R / 3.0).ceil() as usize;
    let mut chunk: Vec<Mat4> = vec![];
    let mut cols: Vec<Obb> = vec![];
    let mut ci = 0;
    for i in 0..np {
        let a0 = TAU * i as f32 / np as f32;
        let a1 = TAU * (i + 1) as f32 / np as f32;
        let (p0, p1) = (polar(FENCE_R, a0), polar(FENCE_R, a1));
        if ((p0.x + p1.x) * 0.5).abs() < 10.5 && p0.y > 0.0 {
            continue;
        }
        let (h0, h1) = (b.ground(p0.x, p0.y), b.ground(p1.x, p1.y));
        let a3 = Vec3::new(p0.x, h0, p0.y);
        let b3 = Vec3::new(p1.x, h1, p1.y);
        let xa = (b3 - a3).normalize();
        let ya = (Vec3::Y - xa * xa.y).normalize();
        let za = xa.cross(ya);
        let mid = (a3 + b3) * 0.5;
        let len = (b3 - a3).length();
        let m = Mat4::from_cols(xa.extend(0.0), ya.extend(0.0), za.extend(0.0), mid.extend(1.0)) * Mat4::from_scale(Vec3::new(len / 3.0, 1.0, 1.0));
        let rot = Quat::from_mat3(&glam::Mat3::from_cols(xa, ya, za));
        cols.push(Obb::new(mid + ya * 1.05, Vec3::new(len / 2.0, 1.05, 0.1), rot));
        // panel local x spans -1.5..1.5 centred: matrix already centred on the midpoint
        chunk.push(m);
        if chunk.len() == 12 {
            // colliders are attached separately: pieces carry their own collider so drop them here
            place_fence_chunk(b, &fence, &format!("fence_chunk_{ci}"), &chunk, std::mem::take(&mut cols));
            chunk.clear();
            ci += 1;
        }
    }
    if !chunk.is_empty() {
        place_fence_chunk(b, &fence, &format!("fence_chunk_{ci}"), &chunk, cols);
    }
    // gate
    let gate = b.piece("gate", &|d| site::gate(d));
    let gy = b.ground(0.0, FENCE_R);
    b.place(&gate, Vec3::new(0.0, gy, FENCE_R - 0.4), 0.0, 1.0);
    for s in [-1.0f32, 1.0] {
        b.light(Vec3::new(s * 4.45, gy + 3.7, FENCE_R - 0.4), [1.0, 0.7, 0.35], 14.0, 16.0, Some((Vec3::NEG_Y, 0.8, 1.3)), 0.05);
    }
    pois
}

fn place_fence_chunk(b: &mut Builder, key: &str, name: &str, xfs: &[Mat4], cols: Vec<Obb>) {
    // reuse place_merged but suppress the piece's own collider (per-panel colliders were computed with slope)
    let saved = std::mem::take(&mut b.pieces.get_mut(key).unwrap().piece.colliders);
    place_merged(b, key, name, xfs, cols);
    b.pieces.get_mut(key).unwrap().piece.colliders = saved;
}

/// Sand drifts against walls/containers, rubble at bases, cable runs: geometry clutter where things meet.
fn dress_bases(b: &mut Builder, rng: &mut Rng) {
    // drifted sand wedges against the container yard (south faces) and the hangar rear
    let mut wedges = MeshData::default();
    let mut n = 0;
    let place_w = |b: &Builder, x: f32, z: f32, yaw: f32, len: f32, h: f32, dep: f32, seed: u32, w: &mut MeshData| {
        let m = sand_drift(len, h, dep, seed);
        let y = b.ground(x, z) - 0.02;
        w.merge_xf(&m, &(Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_rotation_y(yaw)));
    };
    for (x, z, yaw, len) in [(44.0f32, -22.4f32, 0.0f32, 5.0f32), (58.0, -22.4, 0.0, 4.0), (71.0, -22.4, 0.0, 3.5), (82.5, -19.0, -FRAC_PI_2, 5.0), (64.0, -7.6, PI, 4.0), (77.0, -7.6, PI, 4.5)] {
        place_w(b, x, z, yaw, len, 0.32, 1.4, n, &mut wedges);
        n += 1;
    }
    let hp = Vec3::new(-16.0, 0.0, 65.5);
    for k in 0..3 {
        place_w(b, hp.x - 6.0 + k as f32 * 6.0, hp.z + 0.3, PI, 5.5, 0.4, 1.6, 20 + k, &mut wedges);
    }
    for (x, z, yaw) in [(0.0f32, -42.3f32, PI), (-23.0, -37.5, PI), (24.0, -38.5, PI)] {
        place_w(b, x, z, yaw, 6.0, 0.35, 1.5, 30, &mut wedges);
    }
    let mut w2 = wedges;
    w2.fill_color([1.0; 4]);
    b.static_mesh("sand_drifts", w2, MaterialKind::Sand, vec![], SurfaceKind::Sand, false);
    // cable runs from the generators to the tank farm (flat black cables on the ground)
    let mut cab = nocturne_procgen::meshkit::Part::new();
    let ys = |b: &Builder, x: f32, z: f32| b.ground(x, z) + 0.03;
    for (k, off) in [0.0f32, 0.12, 0.24].iter().enumerate() {
        let pts = [
            Vec3::new(36.5, ys(b, 36.5, 51.0 + off), 51.0 + off),
            Vec3::new(33.0, ys(b, 33.0, 51.0 + off), 51.0 + off + k as f32 * 0.1),
            Vec3::new(30.0, ys(b, 30.0, 56.0 + off), 56.0 + off),
            Vec3::new(26.5, ys(b, 26.5, 56.0 + off), 54.5 + off),
        ];
        cab.pipe(&pts, 0.022, 8, 1.2);
    }
    let cm = cab.finish();
    b.static_mesh("cable_runs", cm, MaterialKind::Rubber, vec![], SurfaceKind::Rubber, false);
    let _ = rng;
}

/// Painted lines on the apron, barrier groups, a parked trailer, reels and sandbag berms around the yard edge.
fn yard_dressing(b: &mut Builder, top: f32) {
    let mut mb = Mb::new();
    let y = top + 0.004;
    let mut strip = |a: Vec2, c: Vec2, w: f32| {
        let d = (c - a).normalize();
        let n = Vec2::new(-d.y, d.x) * w / 2.0;
        let p = [a - n, a + n, c + n, c - n];
        let ids: Vec<u32> = p.iter().map(|q| mb.v(Vec3::new(q.x, y, q.y), Vec3::Y, *q)).collect();
        // CCW from above: reverse order of (x,z) walk
        mb.quad(ids[0], ids[3], ids[2], ids[1]);
    };
    // border (inset 1 m), bay ticks along the north edge, dashed centre lines
    let (x0, x1, z0, z1) = (-23.0f32, 31.0f32, -9.0f32, 33.0f32);
    strip(v2(x0, z0), v2(x1, z0), 0.16);
    strip(v2(x0, z1), v2(x1, z1), 0.16);
    strip(v2(x0, z0), v2(x0, z1), 0.16);
    strip(v2(x1, z0), v2(x1, z1), 0.16);
    for k in 0..10 {
        let x = x0 + 3.0 + k as f32 * 5.0;
        strip(v2(x, z0), v2(x, z0 + 4.5), 0.12);
    }
    for row in [4.0f32, 26.0] {
        let mut x = x0 + 2.0;
        while x < x1 - 4.0 {
            strip(v2(x, row), v2(x + 2.4, row), 0.14);
            x += 4.4;
        }
    }
    let m = mb.finish();
    b.static_mesh("yard_markings", m, MaterialKind::PaintedMetalWhite, vec![], SurfaceKind::Concrete, false);
    let jersey = b.piece("jersey", &|d| site::jersey(3.05, d));
    let mut xfs = vec![];
    for k in 0..3 {
        xfs.push(Mat4::from_translation(Vec3::new(-19.0 + k as f32 * 3.1, top, -7.0)) * Mat4::from_rotation_y(0.02 * k as f32));
        xfs.push(Mat4::from_translation(Vec3::new(18.0 + k as f32 * 3.1, top, -7.4)) * Mat4::from_rotation_y(-0.03 * k as f32));
    }
    place_merged(b, &jersey, "yard_jersey", &xfs, vec![]);
    let trailer = b.piece("flatbed_trailer", &|d| equip::flatbed_trailer(d));
    b.place(&trailer, Vec3::new(24.0, top, 28.5), 0.04, 1.0);
    let reel = b.piece("cable_reel", &|d| equip::cable_reel(d));
    b.place(&reel, Vec3::new(-20.5, top, -4.5), 0.4, 1.0);
    b.place(&reel, Vec3::new(-18.8, top, -5.2), 1.1, 1.0);
    let sb = b.piece("sandbag_berm", &|d| site::sandbag_berm(d));
    b.place(&sb, Vec3::new(8.0, top, -5.0), 0.1, 1.0);
    b.place(&sb, Vec3::new(11.0, top, -5.6), -0.12, 1.0);
}
