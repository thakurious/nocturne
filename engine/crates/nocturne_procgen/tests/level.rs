//! Level + kit validation (fast params). Generation is done once and shared between tests.

use glam::{Quat, Vec3};
use nocturne_core::{Obb, SurfaceKind};
use nocturne_procgen::level::check::*;
use nocturne_procgen::meshkit::kit;
use nocturne_procgen::meshkit::{Detail, MeshExt};
use nocturne_procgen::*;
use std::sync::OnceLock;

fn level() -> &'static LevelDesc {
    static L: OnceLock<LevelDesc> = OnceLock::new();
    L.get_or_init(|| {
        let t = std::time::Instant::now();
        let l = generate_level(&LevelGenParams::fast());
        eprintln!("generate_level(fast) took {:.2}s", t.elapsed().as_secs_f32());
        l
    })
}

#[test]
fn indices_materials_and_meshes_valid() {
    let l = level();
    for (i, m) in l.meshes.iter().enumerate() {
        assert!(m.mesh.is_consistent(), "mesh {i} {} inconsistent", m.name);
        if !m.name.starts_with("terrain_chunk") {
            m.mesh.validate().unwrap_or_else(|e| panic!("mesh {} ({}): {e}", i, m.name));
        }
    }
    for s in &l.statics {
        assert!(s.mesh < l.meshes.len() && s.material < l.materials.len());
        for c in &s.colliders {
            assert!(c.half.min_element() > 0.0 && c.half.is_finite() && c.center.is_finite());
        }
    }
    for b in &l.scatter {
        assert!(b.mesh < l.meshes.len() && b.material < l.materials.len() && !b.transforms.is_empty());
    }
    assert_eq!(l.prop_defs.len(), 12);
    for k in PropKind::ALL {
        let d = l.prop_def(k).unwrap_or_else(|| panic!("missing prop def {k:?}"));
        let bb = l.meshes[d.mesh].mesh.aabb();
        let he = bb.half_extents();
        match d.shape {
            PropShape::Box { half } => assert!((he - half).abs().max_element() < 0.12, "{k:?}: mesh half {he:?} vs shape {half:?}"),
            PropShape::Sphere { radius } => assert!((he.max_element() - radius).abs() < 0.05),
            PropShape::Capsule { radius, half_height } => assert!((he.y - (half_height + radius)).abs() < 0.06 && (he.x - radius).abs() < 0.06),
        }
        assert!(bb.center().length() < 0.06, "{k:?} origin not at centre: {:?}", bb.center());
    }
    for d in &l.dynamics {
        assert!(l.prop_def(d.kind).is_some());
    }
}

#[test]
fn counts_and_budgets() {
    let l = level();
    let tris: usize = l.statics.iter().map(|s| l.meshes[s.mesh].mesh.tri_count()).sum::<usize>()
        + l.scatter.iter().map(|b| l.meshes[b.mesh].mesh.tri_count() * b.transforms.len()).sum::<usize>()
        + l.dynamics.iter().map(|d| l.meshes[l.prop_def(d.kind).unwrap().mesh].mesh.tri_count()).sum::<usize>();
    let scatter_n: usize = l.scatter.iter().map(|b| b.transforms.len()).sum();
    let terrain_tris: usize = l.statics.iter().filter(|s| s.is_terrain).map(|s| l.meshes[s.mesh].mesh.tri_count()).sum();
    eprintln!(
        "statics {} (terrain {}), scatter instances {}, dynamics {}, lights {}, meshes {}, rendered triangles at LOD0 {} (terrain {}), enemy spawns {}",
        l.statics.len(),
        l.statics.iter().filter(|s| s.is_terrain).count(),
        scatter_n,
        l.dynamics.len(),
        l.lights.len(),
        l.meshes.len(),
        tris,
        terrain_tris,
        l.enemy_spawns.len()
    );
    assert!(tris < 3_200_000, "triangle total {tris}");
    assert!(l.statics.len() <= 900, "{} static draw instances", l.statics.len());
    assert!((40..=70).contains(&l.lights.len()), "{} lights", l.lights.len());
    assert!((12..=20).contains(&l.enemy_spawns.len()));
    assert!(scatter_n >= 3000, "scatter {scatter_n}");
    assert!(l.patrol_points.len() >= 20);
    for n in ["spawn", "yard", "toybox", "bunkers", "radar", "containers", "range", "hangar", "tanks", "tower_ne", "tower_nw", "tower_sw", "gate", "overlook"] {
        assert!(l.points_of_interest.iter().any(|(k, _)| k == n), "missing POI {n}");
    }
    // LOD naming: every mesh above 2000 tris that is not terrain/scatter-lod has #lod1 and #lod2 siblings
    for m in &l.meshes {
        if m.mesh.tri_count() > 2000 && !m.name.contains('#') && !m.name.starts_with("terrain") && !m.name.starts_with("rubble") {
            let lod1 = l.mesh_index(&format!("{}#lod1", m.name));
            assert!(lod1.is_some(), "{} ({} tris) has no #lod1", m.name, m.mesh.tri_count());
            let lo = &l.meshes[lod1.unwrap()].mesh;
            assert!(lo.tri_count() <= m.mesh.tri_count(), "{}: lod1 not smaller", m.name);
        }
    }
}

fn ground_y(l: &LevelDesc, x: f32, z: f32) -> f32 {
    l.heightfield.height_at(x, z)
}

#[test]
fn colliders_sit_on_terrain() {
    let l = level();
    for s in l.statics.iter().filter(|s| !s.is_terrain && !s.colliders.is_empty()) {
        let name = &l.meshes[s.mesh].name;
        if s.transform.pos == Vec3::ZERO {
            continue; // world-space merged mesh (apron, fences)
        }
        let mut miny = f32::MAX;
        for c in &s.colliders {
            miny = miny.min(c.aabb().min.y);
        }
        let g = ground_y(l, s.transform.pos.x, s.transform.pos.z);
        // not buried by more than the sunk footing, and (unless stacked) not floating above the ground
        assert!(miny > g - 2.5, "{name} buried: collider min {miny} vs ground {g}");
        let stacked = name.starts_with("beacon") || name.starts_with("container") && s.transform.pos.y > g + 1.0;
        if !stacked && !name.starts_with("fence") && !name.starts_with("range_divider") {
            assert!(miny < g + 1.0, "{name} floats: collider min {miny} vs ground {g} at {:?}", s.transform.pos);
        }
        assert!(s.transform.pos.y > g - 1.0, "{name} is buried: y {} ground {g}", s.transform.pos.y);
    }
}

#[test]
fn buildings_have_flat_pads() {
    let l = level();
    for s in l.statics.iter().filter(|s| !s.is_terrain && !s.colliders.is_empty()) {
        let name = &l.meshes[s.mesh].name;
        let building = ["bunker", "hangar", "container", "watchtower", "fuel_tank", "radar", "generator", "gate", "landing_pad", "antenna", "flatbed"].iter().any(|k| name.starts_with(k));
        if !building {
            continue;
        }
        let mut bb = nocturne_core::Aabb::EMPTY;
        for c in &s.colliders {
            let a = c.aabb();
            bb.grow(a.min);
            bb.grow(a.max);
        }
        let hs: Vec<f32> = [(bb.min.x, bb.min.z), (bb.max.x, bb.min.z), (bb.max.x, bb.max.z), (bb.min.x, bb.max.z), (bb.center().x, bb.center().z)].iter().map(|&(x, z)| ground_y(l, x, z)).collect();
        let (mn, mx) = hs.iter().fold((f32::MAX, f32::MIN), |a, &h| (a.0.min(h), a.1.max(h)));
        assert!(mx - mn < 0.45, "{name} footprint not flat: heights {hs:?}");
    }
}

#[test]
fn player_spawn_is_valid() {
    let l = level();
    let p = l.player_spawn.pos;
    let apron_top = 6.1; // FLOOR_HEIGHT + 0.1 slab
    let g = ground_y(l, p.x, p.z);
    assert!((p.y - g).abs() < 0.2 || (p.y - apron_top).abs() < 0.05, "spawn y {} vs ground {g}", p.y);
    let centre = p + Vec3::new(0.0, 0.9, 0.0);
    for s in &l.statics {
        for c in &s.colliders {
            let d = point_obb_dist(centre, c);
            assert!(d > 0.4, "spawn inside/near a collider of {}", l.meshes[s.mesh].name);
        }
    }
    let fwd = l.player_spawn.rot * Vec3::NEG_Z;
    assert!(fwd.z < -0.9, "spawn must face north (-Z)");
    for s in &l.statics {
        for c in &s.colliders {
            if let Some(t) = ray_obb(centre, fwd, c) {
                assert!(t > 14.0, "line forward blocked by {} at {t}", l.meshes[s.mesh].name);
            }
        }
    }
    // bunker cluster should be the first thing in view
    let b = l.points_of_interest.iter().find(|(n, _)| n == "bunkers").unwrap().1;
    assert!(b.z < p.z - 50.0);
}

#[test]
fn dynamics_start_resting() {
    let l = level();
    let defs: std::collections::HashMap<_, _> = l.prop_defs.iter().map(|d| (d.kind, d)).collect();
    let mut tight = 0usize;
    for (i, a) in l.dynamics.iter().enumerate() {
        let da = defs[&a.kind];
        // vs statics
        for s in &l.statics {
            for c in &s.colliders {
                let pen = prop_vs_static(&da.shape, &a.transform, c);
                assert!(pen < 0.0006, "dynamic {i} {:?} at {:?} penetrates static {} by {pen}", a.kind, a.transform.pos, l.meshes[s.mesh].name);
            }
        }
        // vs terrain: lowest corner above ground
        let o = prop_obb(&da.shape, &a.transform);
        let aabb = o.aabb();
        let gmax = [(aabb.min.x, aabb.min.z), (aabb.max.x, aabb.min.z), (aabb.max.x, aabb.max.z), (aabb.min.x, aabb.max.z)].iter().map(|&(x, z)| ground_y(l, x, z)).fold(f32::MIN, f32::max);
        let on_apron = (aabb.min.x > -24.0 && aabb.max.x < 32.0 && aabb.min.z > -10.0 && aabb.max.z < 34.0) as i32;
        if on_apron == 0 {
            assert!(aabb.min.y > gmax - 0.02, "dynamic {i} {:?} sunk into terrain: min {} ground {gmax}", a.kind, aabb.min.y);
        }
        for (j, b) in l.dynamics.iter().enumerate().skip(i + 1) {
            let db = defs[&b.kind];
            if (a.transform.pos - b.transform.pos).length() > 3.2 {
                continue;
            }
            let pen = match (da.shape, db.shape) {
                (PropShape::Sphere { radius: ra }, PropShape::Sphere { radius: rb }) => ra + rb - (a.transform.pos - b.transform.pos).length(),
                (PropShape::Sphere { radius }, _) => prop_vs_static(&PropShape::Sphere { radius }, &a.transform, &prop_obb(&db.shape, &b.transform)),
                (_, PropShape::Sphere { radius }) => prop_vs_static(&PropShape::Sphere { radius }, &b.transform, &prop_obb(&da.shape, &a.transform)),
                _ => obb_penetration(&prop_obb(&da.shape, &a.transform), &prop_obb(&db.shape, &b.transform)),
            };
            assert!(pen < 0.0006, "dynamics {i} {:?} and {j} {:?} interpenetrate by {pen} at {:?}", a.kind, b.kind, a.transform.pos);
            if pen > -0.003 && pen <= 0.0006 {
                tight += 1;
            }
        }
    }
    eprintln!("{} dynamic props, {} stacked contacts with 0-3 mm gaps", l.dynamics.len(), tight);
    assert!(tight >= 40, "expected stacks aligned with ~1.5 mm gaps");
}

#[test]
fn doorways_are_walkable() {
    let l = level();
    // every bunker: a 1.0 x 2.1 m box at the door must be free of that bunker's colliders
    let mut found = 0;
    for (i, s) in l.statics.iter().enumerate() {
        let name = &l.meshes[s.mesh].name;
        if !name.starts_with("bunker_") || !name.ends_with("/walls") {
            continue;
        }
        found += 1;
        let rot = s.transform.rot;
        let d = if name.contains("12x8") { 4.0 } else { 3.0 };
        let mut cols: Vec<Obb> = s.colliders.clone();
        // collect the metal mesh's collider siblings: pieces attach all colliders to the first mesh, so already included
        let _ = i;
        for z in [d - 0.9, d - 0.25, d + 0.2] {
            let centre = s.transform.pos + rot * Vec3::new(0.0, 0.08 + 1.05 + 0.02, z);
            let probe = Obb::new(centre, Vec3::new(0.5, 1.05, 0.04), rot);
            for c in &cols {
                let pen = obb_penetration(&probe, c);
                assert!(pen <= 0.0, "{name}: doorway blocked at z={z} (pen {pen})");
            }
        }
        cols.clear();
    }
    assert!(found >= 3);
    // containers: the open tunnel must pass a 1.0 x 2.1 box along its length
    let mut tunnels = 0;
    for s in l.statics.iter().filter(|s| l.meshes[s.mesh].name.starts_with("container_open")) {
        tunnels += 1;
        for k in -2..=2 {
            let centre = s.transform.pos + s.transform.rot * Vec3::new(k as f32 * 1.2, 0.2 + 1.05, 0.0);
            let probe = Obb::new(centre, Vec3::new(0.04, 1.05 - 0.0, 0.5), s.transform.rot);
            for c in &s.colliders {
                assert!(obb_penetration(&probe, c) <= 0.0, "tunnel blocked");
            }
        }
    }
    assert!(tunnels >= 1);
}

#[test]
fn level_is_deterministic() {
    let a = generate_level(&LevelGenParams::fast());
    let b = level();
    assert_eq!(level_hash(&a), level_hash(b));
    assert_eq!(a.statics.len(), b.statics.len());
    assert_eq!(a.dynamics.len(), b.dynamics.len());
}

#[test]
fn part_library_complete() {
    let l = level();
    let p = &l.parts;
    let need: &[(&str, &[&str], &[&str], &[&str])] = &[
        ("drone", &["pod", "frame", "rotor0", "rotor1", "rotor2", "rotor3", "eye", "eye_gimbal", "gun"], &["muzzle", "eye"], &["drone.rotor_radius"]),
        (
            "walker",
            &["body", "head", "eye", "leg_upper", "leg_lower", "foot"],
            &["hip0", "hip1", "hip2", "hip3", "hip4", "hip5"],
            &["walker.leg_upper_len", "walker.leg_lower_len", "walker.leg_count", "walker.rest_stance_radius", "walker.body_height"],
        ),
        ("turret", &["base", "yaw", "pitch", "sensor"], &["yaw_pivot", "pitch_pivot", "muzzle"], &[]),
        ("vm_rifle", &["body", "barrel", "mag", "charging_handle", "sight", "cell"], &["muzzle"], &[]),
        ("vm_scattergun", &["body", "barrels", "pump", "stock"], &["muzzle"], &[]),
        ("vm_launcher", &["body", "drum", "barrel"], &["muzzle"], &[]),
        ("vm_gauntlet", &["body", "prong0", "prong1", "prong2", "core"], &["emitter"], &[]),
        ("vm_fabricator", &["body", "emitter", "dish"], &["emitter"], &[]),
        ("grenade", &["mesh"], &[], &[]),
        ("plasma_bolt", &["mesh"], &[], &[]),
        ("casing", &["mesh"], &[], &[]),
    ];
    for (asm, parts, sockets, scalars) in need {
        let a = p.assemblies.get(*asm).unwrap_or_else(|| panic!("missing assembly {asm}"));
        for n in *parts {
            assert!(a.iter().any(|d| d.name == *n), "{asm} missing part {n}");
        }
        for n in *sockets {
            assert!(p.socket(asm, n).is_some(), "{asm} missing socket {n}");
        }
        for n in *scalars {
            assert!(p.scalar(n).is_some(), "missing scalar {n}");
        }
        for d in a {
            assert!(d.mesh < l.meshes.len() && d.material < l.materials.len());
        }
    }
    for i in 0..8 {
        assert!(p.assemblies.contains_key(&format!("debris{i}")));
    }
    assert!(p.assemblies.contains_key("plank_piece0") && p.assemblies.contains_key("splinter0"));
    assert_eq!(p.scalar("walker.leg_count"), Some(6.0));
    // emissive parts
    for (asm, part) in [("drone", "eye"), ("walker", "eye"), ("vm_rifle", "cell"), ("vm_gauntlet", "core"), ("vm_fabricator", "emitter"), ("plasma_bolt", "mesh")] {
        assert!(p.assemblies[asm].iter().find(|d| d.name == part).unwrap().emissive > 0.0);
    }
}

#[test]
fn terrain_layers_by_name() {
    let l = level();
    for n in ["sand", "rock", "packed_dirt"] {
        assert!(l.material_index(n).is_some(), "material {n}");
    }
    assert!(l.statics.iter().any(|s| s.is_terrain && s.material == l.material_index("sand").unwrap()));
}

// ------------------------------------------------------------------ kit tests

#[test]
fn kit_pieces_consistent_and_budgeted() {
    for p in kit::all_pieces() {
        for m in &p.meshes {
            m.mesh.validate().unwrap_or_else(|e| panic!("{}/{}: {e}", p.name, m.name));
        }
        let tris = p.tris();
        let limit = if ["bunker", "hangar", "watchtower", "antenna", "flatbed"].iter().any(|k| p.name.contains(k)) { 30_000 } else { 14_000 };
        assert!(tris <= limit, "{} has {tris} tris (limit {limit})", p.name);
        assert!(!p.colliders.is_empty(), "{} has no colliders", p.name);
        let mut bb = nocturne_core::Aabb::EMPTY;
        for m in &p.meshes {
            let b = m.mesh.aabb();
            bb.grow(b.min);
            bb.grow(b.max);
        }
        let bb = bb.expanded(0.35);
        for c in &p.colliders {
            let a = c.aabb();
            assert!(bb.contains_point(a.min) && bb.contains_point(a.max), "{} collider {:?} outside inflated mesh bounds {:?}", p.name, a, bb);
        }
        // walls at least 0.2 m thick (smallest collider dimension) except thin fences / rails / targets / pipes
        let thin_ok = ["fence", "target", "pole", "light", "floodlight", "pipe", "gate", "radar", "antenna", "tower", "watchtower", "reel", "jersey", "hangar", "beacon", "trailer", "bullet", "bunker", "container", "tank", "generator", "tree", "sandbag", "landing", "slab", "low_wall"].iter().any(|k| p.name.contains(k));
        if !thin_ok {
            for c in &p.colliders {
                assert!(c.half.min_element() * 2.0 >= 0.2 - 1e-4, "{} thin collider", p.name);
            }
        }
    }
}

#[test]
fn kit_lods_shrink() {
    let hi = kit::arch::bunker(12.0, 8.0, Detail::High);
    let lo = kit::arch::bunker(12.0, 8.0, Detail::Low);
    assert!(lo.tris() * 4 < hi.tris(), "low {} vs high {}", lo.tris(), hi.tris());
    assert_eq!(hi.colliders.len(), lo.colliders.len());
    let d_hi = kit::machines::drone(Detail::High);
    let d_lo = kit::machines::drone(Detail::Low);
    assert!(d_lo.tris() * 3 < d_hi.tris());
}

#[test]
fn assemblies_valid() {
    for a in kit::all_assemblies(Detail::High) {
        for p in &a.parts {
            p.mesh.validate().unwrap_or_else(|e| panic!("{}/{}: {e}", a.name, p.name));
        }
        let t = a.tris();
        let limit = if a.name.starts_with("vm_") || ["drone", "walker", "turret"].contains(&a.name.as_str()) { 25_000 } else { 3_000 };
        assert!(t <= limit, "{} has {t} tris", a.name);
    }
}

#[test]
fn rocks_trees_shrubs() {
    for v in 0..5 {
        let r = kit::nature::rock(v, Detail::High);
        r.mesh.validate().unwrap();
        assert!(r.box_half.min_element() > 0.2);
    }
    for v in 0..3 {
        let t = kit::nature::dead_tree(v, Detail::High);
        for m in &t.meshes {
            m.mesh.validate().unwrap();
        }
        assert!(t.tris() < 20_000);
    }
    let s = kit::nature::shrub(0, Detail::High);
    s.validate().unwrap();
    assert!(s.colors.iter().any(|c| c[3] > 0.9) && s.colors.iter().any(|c| c[3] < 0.1), "wind weight range");
    let _ = (Quat::IDENTITY, SurfaceKind::Sand);
}
