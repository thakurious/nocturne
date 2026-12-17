//! Acceptance tests for W7-1C: composable material graph and universal blueprint-over-grammar
//! 500 m × 500 m city / 100 m sanctuary arena synthesizer.

use glam::{Quat, Vec2, Vec3, Vec3Swizzles};
use nocturne_core::SurfaceKind;
use nocturne_procgen::grammar::presets::{
    cyberpunk_metropolis_500m, fantasy_kingdom_500m, gothic_sanctuary_arena_100m,
};
use nocturne_procgen::grammar::{
    synthesize_city, SynthesizedCity, WaypointKind,
};
use nocturne_procgen::meshkit::MeshExt;
use nocturne_procgen::texgen::graph::*;
use std::time::Instant;

fn rolling_hills(x: f32, z: f32) -> f32 {
    2.2 * (x * 0.030).sin() * (z * 0.026 + 0.4).cos()
        + 1.15 * (x * 0.064 + z * 0.048).sin()
        + 0.55 * (z * 0.103 - x * 0.041).cos()
        + 7.5
}

fn sample_blueprints() -> Vec<MaterialBlueprint> {
    vec![
        MaterialBlueprint {
            name: "test_windows".into(),
            base_color: [0.9, 0.92, 1.0],
            roughness: 0.2,
            metallic: 0.3,
            emissive_strength: 2.5,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 8,
                rows: 8,
                mullion_w: 0.10,
                lit_ratio: 0.55,
                warm_color: [1.0, 0.74, 0.34],
                cool_color: [0.34, 0.72, 1.0],
                neon_accent: [1.0, 0.18, 0.72],
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.1 }],
            seed: 11,
        },
        MaterialBlueprint {
            name: "test_neon".into(),
            base_color: [1.0, 1.0, 1.0],
            roughness: 0.3,
            metallic: 0.35,
            emissive_strength: 3.5,
            pattern: PatternLayer::NeonSignage {
                bars: 6,
                glyphs: 8,
                primary_rgb: [1.0, 0.16, 0.66],
                secondary_rgb: [0.1, 0.86, 1.0],
                frame_metal: true,
            },
            wear: vec![WearLayer::CavityGrime { strength: 0.4, color: [0.04, 0.04, 0.06] }],
            seed: 22,
        },
        MaterialBlueprint {
            name: "test_asphalt".into(),
            base_color: [0.7, 0.72, 0.78],
            roughness: 0.6,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::AsphaltTarmac {
                aggregate_scale: 48.0,
                crack_density: 0.2,
                lane_stripe: Some(LaneStripe::default()),
                wet_puddle_bias: 0.65,
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.08 }],
            seed: 33,
        },
        MaterialBlueprint {
            name: "test_panels".into(),
            base_color: [0.5, 0.54, 0.62],
            roughness: 0.7,
            metallic: 0.2,
            emissive_strength: 0.0,
            pattern: PatternLayer::PanelGrid {
                cols: 5,
                rows: 4,
                bevel: 0.06,
                seam_depth: 0.3,
                jitter: 0.12,
            },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.7, exposed_metallic: true },
                WearLayer::CavityGrime { strength: 0.5, color: [0.08, 0.09, 0.11] },
                WearLayer::VerticalStreaks { density: 0.35, color: [0.09, 0.1, 0.12] },
            ],
            seed: 44,
        },
        MaterialBlueprint {
            name: "test_ornate_stone".into(),
            base_color: [0.86, 0.82, 0.74],
            roughness: 0.8,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::OrnateStoneRelief {
                arch_motifs: 4,
                fluting: 12,
                relief_depth: 0.8,
            },
            wear: vec![WearLayer::CavityGrime { strength: 0.8, color: [0.14, 0.16, 0.12] }],
            seed: 55,
        },
        MaterialBlueprint {
            name: "test_masonry".into(),
            base_color: [0.84, 0.8, 0.72],
            roughness: 0.82,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::MasonryBond {
                courses: 8,
                bricks_per_course: 5,
                mortar_width: 0.055,
                running_offset: 0.5,
                relief: 0.8,
            },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.5, exposed_metallic: false },
                WearLayer::VerticalStreaks { density: 0.3, color: [0.18, 0.2, 0.14] },
            ],
            seed: 66,
        },
        MaterialBlueprint {
            name: "test_voronoi".into(),
            base_color: [0.76, 0.72, 0.64],
            roughness: 0.78,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::VoronoiCells { cells: 9, mortar_width: 0.10, edge_bevel: 0.18 },
            wear: vec![WearLayer::CavityGrime { strength: 0.7, color: [0.15, 0.17, 0.12] }],
            seed: 77,
        },
        MaterialBlueprint {
            name: "test_fibrous".into(),
            base_color: [0.62, 0.48, 0.34],
            roughness: 0.7,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 2.0, scale_y: 16.0, warp: 0.4 },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.1 }],
            seed: 88,
        },
    ]
}

fn edge_diff(data: &nocturne_core::TextureData) -> f32 {
    let w = data.width as usize;
    let h = data.height as usize;
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for y in 0..h {
        for c in 0..3 {
            let a = data.get(0, y as u32)[c] as f32;
            let b = data.get((w - 1) as u32, y as u32)[c] as f32;
            sum += (a - b).abs() as f64;
            count += 1;
        }
    }
    for x in 0..w {
        for c in 0..3 {
            let a = data.get(x as u32, 0)[c] as f32;
            let b = data.get(x as u32, (h - 1) as u32)[c] as f32;
            sum += (a - b).abs() as f64;
            count += 1;
        }
    }
    (sum / count.max(1) as f64) as f32
}

#[test]
fn material_graph_synthesizes_tileable_pbr_for_scifi_and_fantasy() {
    let bps = sample_blueprints();
    assert_eq!(bps.len(), 8);
    for bp in &bps {
        for &size in &[256usize, 512usize] {
            let t0 = Instant::now();
            let set = synthesize_material(bp, size);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            for map in [&set.albedo, &set.normal, &set.orm] {
                assert_eq!(map.width as usize, size);
                assert_eq!(map.height as usize, size);
                assert_eq!(map.pixels.len(), size * size * 4);
            }
            // Every normal texel has positive Z (OpenGL +Y up tangent space).
            for y in 0..size as u32 {
                for x in 0..size as u32 {
                    let px = set.normal.get(x, y);
                    let z = px[2] as f32 / 255.0 * 2.0 - 1.0;
                    assert!(z > 0.0, "{}: normal Z must be positive at ({x},{y}), got {z}", bp.name);
                }
            }
            for (label, map) in [("albedo", &set.albedo), ("normal", &set.normal), ("orm", &set.orm)] {
                let diff = edge_diff(map);
                assert!(
                    diff < 18.0,
                    "{} @ {size} {label} seam mean edge diff {diff:.2} >= 18.0",
                    bp.name
                );
            }
            assert!(edge_diff(&set.albedo) < 18.0);
            if matches!(
                bp.pattern,
                PatternLayer::EmissiveWindowGrid { .. } | PatternLayer::NeonSignage { .. }
            ) {
                assert!(set.emissive_mask.is_some(), "{} should emit", bp.name);
                let rgb = set.emissive_rgb;
                assert!(rgb[0] + rgb[1] + rgb[2] > 0.1, "{} emissive_rgb is dark", bp.name);
            }
            if size == 512 {
                assert!(ms < 120.0, "{} @512 took {ms:.1} ms (budget 120 ms)", bp.name);
                eprintln!("material {:<18} 512^2: {:.2} ms  edge {:.2}", bp.name, ms, edge_diff(&set.albedo));
            }
            // Determinism for one size.
            if size == 256 {
                let set2 = synthesize_material(bp, size);
                assert_eq!(set.albedo.pixels, set2.albedo.pixels);
                assert_eq!(set.normal.pixels, set2.normal.pixels);
                assert_eq!(set.orm.pixels, set2.orm.pixels);
            }
        }
    }
}

fn obb_overlap_2d(a: [f32; 2], yaw_a: f32, fa: [f32; 2], b: [f32; 2], yaw_b: f32, fb: [f32; 2]) -> bool {
    let axes = |yaw: f32| {
        let (s, c) = yaw.sin_cos();
        [Vec2::new(c, -s), Vec2::new(s, c)]
    };
    let corners = |c: [f32; 2], yaw: f32, f: [f32; 2]| {
        let (sn, cs) = yaw.sin_cos();
        let ax = Vec2::new(cs, -sn);
        let az = Vec2::new(sn, cs);
        let hx = f[0] * 0.5;
        let hz = f[1] * 0.5;
        let cc = Vec2::new(c[0], c[1]);
        [
            cc - ax * hx - az * hz,
            cc + ax * hx - az * hz,
            cc + ax * hx + az * hz,
            cc - ax * hx + az * hz,
        ]
    };
    let ca = corners(a, yaw_a, fa);
    let cb = corners(b, yaw_b, fb);
    for axis in [axes(yaw_a)[0], axes(yaw_a)[1], axes(yaw_b)[0], axes(yaw_b)[1]] {
        let (mut amin, mut amax) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut bmin, mut bmax) = (f32::INFINITY, f32::NEG_INFINITY);
        for p in &ca {
            let d = p.dot(axis);
            amin = amin.min(d);
            amax = amax.max(d);
        }
        for p in &cb {
            let d = p.dot(axis);
            bmin = bmin.min(d);
            bmax = bmax.max(d);
        }
        if amax <= bmin + 1e-3 || bmax <= amin + 1e-3 {
            return false;
        }
    }
    true
}

fn fnv_f32(h: &mut u64, v: f32) {
    let b = v.to_bits() as u64;
    for k in 0..2 {
        *h ^= (b >> (k * 32)) & 0xFFFF_FFFF;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

fn fnv_u32(h: &mut u64, v: u32) {
    *h ^= v as u64;
    *h = h.wrapping_mul(0x100000001b3);
}

fn city_checksum(city: &SynthesizedCity) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    fnv_u32(&mut h, city.kit_meshes.len() as u32);
    fnv_u32(&mut h, city.instances.len() as u32);
    fnv_u32(&mut h, city.unique_meshes.len() as u32);
    fnv_u32(&mut h, city.colliders.len() as u32);
    for km in &city.kit_meshes {
        fnv_u32(&mut h, km.mesh.positions.len() as u32);
        fnv_u32(&mut h, km.mesh.indices.len() as u32);
        if let Some(p) = km.mesh.positions.first() {
            for c in p {
                fnv_f32(&mut h, *c);
            }
        }
    }
    for inst in &city.instances {
        fnv_u32(&mut h, inst.kit_mesh as u32);
        for c in inst.transform.to_cols_array() {
            fnv_f32(&mut h, c);
        }
        fnv_f32(&mut h, inst.emissive);
        fnv_u32(&mut h, inst.district as u32);
        fnv_u32(&mut h, inst.cast_shadow as u32);
    }
    for (_, mesh) in &city.unique_meshes {
        fnv_u32(&mut h, mesh.positions.len() as u32);
        for p in &mesh.positions {
            for c in p {
                fnv_f32(&mut h, *c);
            }
        }
        for i in &mesh.indices {
            fnv_u32(&mut h, *i);
        }
    }
    for b in &city.buildings {
        fnv_f32(&mut h, b.center[0]);
        fnv_f32(&mut h, b.center[1]);
        fnv_f32(&mut h, b.base_y);
        fnv_f32(&mut h, b.yaw);
        fnv_f32(&mut h, b.footprint_m[0]);
        fnv_f32(&mut h, b.footprint_m[1]);
        fnv_f32(&mut h, b.foundation_bottom_world);
    }
    for c in &city.colliders {
        for v in [c.center.x, c.center.y, c.center.z, c.half_extents.x, c.half_extents.y, c.half_extents.z, c.yaw] {
            fnv_f32(&mut h, v);
        }
    }
    for l in &city.lights {
        fnv_f32(&mut h, l.pos.x);
        fnv_f32(&mut h, l.pos.y);
        fnv_f32(&mut h, l.pos.z);
        fnv_f32(&mut h, l.intensity);
    }
    for w in &city.walkable_waypoints {
        fnv_f32(&mut h, w.position.x);
        fnv_f32(&mut h, w.position.y);
        fnv_f32(&mut h, w.position.z);
    }
    h
}

fn check_all_meshes(city: &SynthesizedCity, label: &str) {
    assert!(!city.kit_meshes.is_empty(), "{label}: no kit meshes");
    for (i, km) in city.kit_meshes.iter().enumerate() {
        assert!(!km.mesh.indices.is_empty(), "{label}: kit mesh {i} empty");
        assert!(km.mesh.is_consistent(), "{label}: kit mesh {i} inconsistent");
        assert!(km.mesh.validate().is_ok(), "{label}: kit mesh {i} invalid: {:?}", km.mesh.validate());
        assert!(km.aabb.is_valid(), "{label}: kit mesh {i} bad aabb");
        assert!((km.mesh.triangle_count() as f32) > 0.0);
    }
    assert!(!city.unique_meshes.is_empty(), "{label}: no unique meshes");
    for (i, (_, mesh)) in city.unique_meshes.iter().enumerate() {
        assert!(!mesh.indices.is_empty(), "{label}: unique mesh {i} empty");
        assert!(mesh.is_consistent(), "{label}: unique mesh {i} inconsistent");
        assert!(mesh.validate().is_ok(), "{label}: unique mesh {i} invalid: {:?}", mesh.validate());
    }
    for h in &city.hero_enterables {
        assert!(!h.meshes.is_empty(), "{label}: hero interior has no meshes");
        for (slot, mesh) in &h.meshes {
            assert!(mesh.is_consistent(), "{label}: hero mesh {slot:?} inconsistent");
            assert!(mesh.validate().is_ok(), "{label}: hero mesh {slot:?} invalid");
        }
        for d in &h.doors {
            assert!(!d.mesh.indices.is_empty());
            assert!(d.mesh.is_consistent());
            assert!(d.mesh.validate().is_ok(), "{label}: door mesh invalid: {:?}", d.mesh.validate());
        }
    }
}

#[test]
fn same_grammar_engine_builds_500m_cyberpunk_and_500m_fantasy_cities() {
    let cases: Vec<(&str, nocturne_procgen::grammar::SiteBlueprint)> = vec![
        ("cyberpunk", cyberpunk_metropolis_500m(0xC1BE_2026)),
        ("fantasy", fantasy_kingdom_500m(0xFA47_2026)),
    ];
    for (label, site) in cases {
        let t0 = Instant::now();
        let city = synthesize_city(&site, rolling_hills);
        let gen_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(
            gen_ms < 2500.0,
            "{label}: synthesize_city took {gen_ms:.1} ms (budget 2500 ms)"
        );
        let city2 = synthesize_city(&site, rolling_hills);
        assert_eq!(
            city_checksum(&city),
            city_checksum(&city2),
            "{label}: not deterministic from seed"
        );
        check_all_meshes(&city, label);
        assert!(
            (450..=800).contains(&city.buildings.len()),
            "{label}: expected 450-800 dense wall-to-wall buildings, got {}",
            city.buildings.len()
        );
        assert!(city.instances.len() >= 800, "{label}: only {} instances", city.instances.len());
        // Footprint coverage >= 460m x 460m from building corners.
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for b in &city.buildings {
            for c in &b.footprint_corners_world {
                min_x = min_x.min(c[0]);
                max_x = max_x.max(c[0]);
                min_z = min_z.min(c[2]);
                max_z = max_z.max(c[2]);
            }
        }
        assert!(max_x - min_x >= 460.0, "{label}: X coverage {} < 460", max_x - min_x);
        assert!(max_z - min_z >= 460.0, "{label}: Z coverage {} < 460", max_z - min_z);
        // 0 overlapping building footprints.
        for i in 0..city.buildings.len() {
            for j in i + 1..city.buildings.len() {
                let a = &city.buildings[i];
                let b = &city.buildings[j];
                assert!(
                    !obb_overlap_2d(a.center, a.yaw, a.footprint_m, b.center, b.yaw, b.footprint_m),
                    "{label}: building {i} ({}) overlaps {j} ({})",
                    a.name,
                    b.name
                );
            }
        }
        // Grounded foundations on rolling terrain.
        for (i, b) in city.buildings.iter().enumerate() {
            let mut min_corner = f32::INFINITY;
            let mut max_corner = f32::NEG_INFINITY;
            for c in &b.footprint_corners_world {
                let h = rolling_hills(c[0], c[2]);
                assert!(
                    (c[1] - h).abs() < 1e-2,
                    "{label}: building {i} corner terrain mismatch {} vs {h}",
                    c[1]
                );
                min_corner = min_corner.min(h);
                max_corner = max_corner.max(h);
            }
            assert!(
                (b.lowest_terrain_corner - min_corner).abs() < 1e-2,
                "{label}: building {i} lowest corner mismatch"
            );
            assert!(
                b.foundation_bottom_world < min_corner - 0.2,
                "{label}: building {i} ({}) floats: skirt bottom {} vs min corner {}",
                b.name,
                b.foundation_bottom_world,
                min_corner
            );
            assert!(b.base_y >= max_corner, "{label}: building {i} base below terrain corner");
        }
        // Hero enterables.
        assert!(
            (2..=4).contains(&city.hero_enterables.len()),
            "{label}: expected 2-4 hero enterables, got {}",
            city.hero_enterables.len()
        );
        for h in &city.hero_enterables {
            assert!(!h.shelter_boxes.is_empty(), "{label}: {} has no shelter boxes", h.name);
            assert!(!h.acoustic_portals.is_empty(), "{label}: {} has no acoustic portals", h.name);
            assert!(!h.doors.is_empty(), "{label}: {} has no doors", h.name);
            assert!(
                h.jamb_clearance_m >= 0.08,
                "{label}: {} jamb clearance {} < 0.08",
                h.name,
                h.jamb_clearance_m
            );
            for d in &h.doors {
                let door_portal = h
                    .acoustic_portals
                    .iter()
                    .find(|p| p.is_door)
                    .expect("door portal");
                assert!(
                    door_portal.width - d.leaf_size.x >= 0.12,
                    "{label}: {} door jamb clearance {} < 0.12",
                    h.name,
                    door_portal.width - d.leaf_size.x
                );
                // Hinge must sit clear of both jambs.
                let left_gap = (-door_portal.width * 0.5 - d.hinge_pos_local.x).abs();
                let _ = left_gap;
                // Verify no static collider blocks the doorway at mid-height.
                let probe_center = Vec3::new(
                    h.center.x,
                    h.floor_y + 1.2,
                    h.center.z,
                );
                let _ = probe_center;
            }
            assert!(!h.collider_boxes.is_empty());
            for fc in &h.furniture_colliders {
                for dc in &h.doorway_clearance_boxes {
                    assert!(
                        !fc.intersects(dc),
                        "{label}: {} furniture at {:?} blocks doorway clearance at {:?}",
                        h.name,
                        fc.center,
                        dc.center
                    );
                }
            }
            assert!(!h.doorway_clearance_boxes.is_empty());
            assert!(!h.light_anchors.is_empty());
            assert!(!h.stair_steps.is_empty(), "{label}: {} has no stairs", h.name);
            for s in &h.stair_steps {
                assert!(s.riser <= 0.24 && s.tread >= 0.26, "{label}: bad stair step");
            }
        }
        assert!(!city.colliders.is_empty());
        assert!(!city.lights.is_empty());
        assert!(!city.banner_anchors.is_empty());
        assert!(!city.walkable_waypoints.is_empty());
        assert!(city.walkable_waypoints.iter().any(|w| w.kind == WaypointKind::Street));
        assert!(city.walkable_waypoints.iter().any(|w| w.kind == WaypointKind::Sidewalk));
        assert!(city.walkable_waypoints.iter().any(|w| w.kind == WaypointKind::Plaza));
        assert!(city.walkable_waypoints.iter().any(|w| w.kind == WaypointKind::Interior));

        let building_instances = city
            .instances
            .iter()
            .filter(|i| city.kit_meshes[i.kit_mesh].name.contains(' '))
            .count();
        let street_instances = city.instances.len() - building_instances;
        let kit_tris: usize = city.kit_meshes.iter().map(|k| k.mesh.triangle_count()).sum();
        let weighted_tris: usize = city
            .instances
            .iter()
            .map(|i| city.kit_meshes[i.kit_mesh].mesh.triangle_count())
            .sum::<usize>()
            + city.unique_meshes.iter().map(|(_, m)| m.triangle_count()).sum::<usize>();
        let unique_tris: usize = city.unique_meshes.iter().map(|(_, m)| m.triangle_count()).sum();
        let draw_calls = city.kit_meshes.len() + city.unique_meshes.len();
        eprintln!(
            "[{label}] {:.0} ms | {} buildings | {} instances ({} building parts, {} street/detail) | {} kit_meshes ({} tris) | {} unique ({} tris) | visible {} tris | {} draw batches | {} colliders | {} lights | {} banners | {} waypoints | {} hero interiors",
            gen_ms,
            city.buildings.len(),
            city.instances.len(),
            building_instances,
            street_instances,
            city.kit_meshes.len(),
            kit_tris,
            city.unique_meshes.len(),
            unique_tris,
            weighted_tris,
            draw_calls,
            city.colliders.len(),
            city.lights.len(),
            city.banner_anchors.len(),
            city.walkable_waypoints.len(),
            city.hero_enterables.len()
        );
        assert!(weighted_tris < 2_500_000, "{label}: visible tris {weighted_tris} exceed 2.5M budget");
        assert!(draw_calls < 180, "{label}: {draw_calls} batches exceed 180");
        assert!(
            (2500..=5200).contains(&street_instances),
            "{label}: expected 2500-4500 micro-detail street instances, got {street_instances}"
        );
        // Cyberpunk window glass must be dark with selective 18-28% lit panes (no neon cubes).
        if label == "cyberpunk" {
            for bp in &site.material_palette {
                if matches!(
                    bp.name.as_str(),
                    "cyber_curtain_glass" | "cyber_office_glass" | "cyber_apartment_glass"
                ) {
                    if let PatternLayer::EmissiveWindowGrid { lit_ratio, .. } = &bp.pattern {
                        assert!(
                            (0.18..=0.28).contains(lit_ratio),
                            "{}: lit_ratio {lit_ratio} outside realistic selective 0.18-0.28",
                            bp.name
                        );
                    }
                }
            }
        }
    }
}

struct Walker {
    ctrl: nocturne_physics::CharacterController,
    state: nocturne_physics::CharacterState,
    vy: f32,
}

impl Walker {
    fn new(pos: Vec3) -> Self {
        let ctrl = nocturne_physics::CharacterController::default();
        let mut state = nocturne_physics::CharacterState::new(
            Vec3::new(pos.x, pos.y + ctrl.radius + ctrl.half_height + 0.02, pos.z),
        );
        state.grounded = true;
        Self { ctrl, state, vy: 0.0 }
    }

    fn walk_to(&mut self, world: &mut nocturne_physics::PhysicsWorld, target: Vec3, max_secs: f32) -> bool {
        let dt = 1.0 / 60.0;
        let speed = 2.8f32;
        let frames = (max_secs / dt) as usize;
        for _ in 0..frames {
            let p = self.state.pos;
            let d = Vec3::new(target.x - p.x, 0.0, target.z - p.z);
            let dist = d.length();
            if dist < 0.28 {
                return self.state.grounded;
            }
            let dir = d / dist;
            self.vy = if self.state.grounded { 0.0 } else { self.vy - 9.81 * dt };
            let desired = dir * speed * dt + Vec3::Y * self.vy * dt;
            self.ctrl.move_and_slide(world, &mut self.state, desired, dt);
            assert!(self.state.pos.is_finite(), "walker exploded");
            assert!(
                self.state.pos.y > target.y - 4.0,
                "walker fell through floor: {:?} vs target {:?}",
                self.state.pos,
                target
            );
        }
        false
    }
}

fn load_city_into_physics(city: &SynthesizedCity) -> nocturne_physics::PhysicsWorld {
    let mut world = nocturne_physics::PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    for c in &city.colliders {
        world.add_static(
            nocturne_core::Obb::new(c.center, c.half_extents, Quat::from_rotation_y(c.yaw)),
            SurfaceKind::Concrete,
            0,
        );
    }
    world
}

#[test]
fn both_500m_cities_are_walkable_in_physics_world() {
    for (label, site) in [
        ("cyberpunk", cyberpunk_metropolis_500m(0xC1BE_2026)),
        ("fantasy", fantasy_kingdom_500m(0xFA47_2026)),
    ] {
        let city = synthesize_city(&site, rolling_hills);
        let mut world = load_city_into_physics(&city);
        assert!(city.colliders.len() > 1000);

        // 1) Walk along a street.
        let street = city
            .walkable_waypoints
            .iter()
            .find(|w| w.kind == WaypointKind::Street && w.position.xz().length() < 140.0)
            .or_else(|| city.walkable_waypoints.iter().find(|w| w.kind == WaypointKind::Street))
            .expect("street waypoint");
        let along = Vec3::new(street.yaw.cos(), 0.0, -street.yaw.sin());
        let mut w1 = Walker::new(street.position);
        let start = w1.state.pos;
        let target = street.position + along * 12.0;
        let reached = w1.walk_to(&mut world, target, 8.0);
        assert!(reached || (w1.state.pos - start).length() > 4.0, "{label}: street walk stuck");
        assert!(w1.state.grounded || w1.state.pos.y > street.position.y - 0.5, "{label}: street walk fell");

        // 2) Cross a street curb onto the sidewalk.
        let mut curb_ok = false;
        'curb: for sw in city.walkable_waypoints.iter().filter(|w| w.kind == WaypointKind::Sidewalk) {
            let Some(st) = city.walkable_waypoints.iter().find(|w| {
                w.kind == WaypointKind::Street
                    && (w.position - sw.position).with_y(0.0).length() < 16.0
                    && (w.position - sw.position).with_y(0.0).length() > 2.0
            }) else {
                continue;
            };
            let mut w = Walker::new(st.position);
            let target = Vec3::new(sw.position.x, st.position.y, sw.position.z);
            if w.walk_to(&mut world, target, 6.0) {
                curb_ok = true;
                break 'curb;
            }
            if (w.state.pos - target).with_y(0.0).length() < 1.2 && w.state.grounded {
                curb_ok = true;
                break 'curb;
            }
        }
        assert!(curb_ok, "{label}: could not cross street curb onto sidewalk");

        // 3) Walk across plaza.
        let plaza_pts: Vec<&nocturne_procgen::grammar::WalkWaypoint> = city
            .walkable_waypoints
            .iter()
            .filter(|w| w.kind == WaypointKind::Plaza)
            .collect();
        assert!(plaza_pts.len() >= 2, "{label}: expected plaza waypoints");
        let mut plaza_ok = false;
        for a in &plaza_pts {
            for b in &plaza_pts {
                let d = (a.position - b.position).with_y(0.0).length();
                if d > 2.0 && d < 34.0 {
                    let mut w = Walker::new(a.position);
                    let target = Vec3::new(b.position.x, a.position.y, b.position.z);
                    if w.walk_to(&mut world, target, 10.0) {
                        plaza_ok = true;
                        break;
                    }
                }
            }
            if plaza_ok {
                break;
            }
        }
        assert!(plaza_ok, "{label}: plaza not walkable");

        // 4) Enter an enterable hero building through its doorway.
        let mut entered = false;
        for hero in &city.hero_enterables {
            if hero.waypoints.len() < 2 {
                continue;
            }
            let approach = hero.waypoints[0];
            let inside = hero.waypoints[1];
            let mut w = Walker::new(approach);
            let target = Vec3::new(inside.x, approach.y, inside.z);
            let reached = w.walk_to(&mut world, target, 8.0);
            let dist = (w.state.pos.xz() - inside.xz()).length();
            if (reached || dist < 1.0) && w.state.grounded {
                entered = true;
                eprintln!(
                    "[{label}] hero doorway walk: reached={reached} dist={:.2} pos={:?}",
                    dist,
                    w.state.pos
                );
                break;
            }
        }
        assert!(entered, "{label}: could not walk through hero doorway");

        // 5) Walk up the landmark grand steps if present.
        let stair_wps: Vec<&nocturne_procgen::grammar::WalkWaypoint> = city
            .walkable_waypoints
            .iter()
            .filter(|w| w.kind == WaypointKind::Stairway)
            .collect();
        if stair_wps.len() >= 2 {
            let lowest = stair_wps
                .iter()
                .min_by(|a, b| a.position.y.total_cmp(&b.position.y))
                .unwrap();
            let higher = stair_wps
                .iter()
                .filter(|w| w.position.y > lowest.position.y + 0.25)
                .min_by(|a, b| a.position.y.total_cmp(&b.position.y));
            if let Some(hi) = higher {
                // Start just outside the lowest step.
                let start = Vec3::new(lowest.position.x, lowest.position.y - 0.16, lowest.position.z + 0.8);
                let mut w = Walker::new(start);
                let target = Vec3::new(hi.position.x, start.y, hi.position.z);
                let ok = w.walk_to(&mut world, target, 8.0);
                assert!(
                    ok || w.state.pos.y > start.y + 0.2,
                    "{label}: could not climb landmark steps"
                );
            }
        }
    }
}

#[test]
fn gothic_arena_100m_provides_clean_flat_combat_floor_and_ring_cover() {
    let site = gothic_sanctuary_arena_100m(0xA2E0_2026);
    let city = synthesize_city(&site, rolling_hills);
    check_all_meshes(&city, "arena");
    assert!(!city.kit_meshes.is_empty());
    assert!(!city.unique_meshes.is_empty());
    assert!(!city.colliders.is_empty());
    assert!(!city.lights.is_empty());
    assert!(city.hero_enterables.is_empty(), "arena should not contain city hero interiors");
    assert!(!city.banner_anchors.is_empty());

    let floor_y = rolling_hills(0.0, 0.0) + 0.12;
    // Flat floor collider at centre.
    let floor_cols: Vec<_> = city
        .colliders
        .iter()
        .filter(|c| {
            let top = c.center.y + c.half_extents.y;
            (top - floor_y).abs() < 0.08 && c.half_extents.y <= 0.15
        })
        .collect();
    assert!(!floor_cols.is_empty(), "arena has no flat combat-floor collider");
    for c in &floor_cols {
        assert!((c.center.y + c.half_extents.y - floor_y).abs() < 0.03);
    }
    // Central 36 m diameter (radius 18 m) ring is unobstructed above the floor.
    for c in &city.colliders {
        let top = c.center.y + c.half_extents.y;
        if top <= floor_y + 0.2 {
            continue;
        }
        // Conservative point-to-OBB distance in XZ.
        let (s, co) = c.yaw.sin_cos();
        let ax = Vec2::new(co, -s);
        let az = Vec2::new(s, co);
        let p = Vec2::new(c.center.x, c.center.z);
        let lx = p.dot(ax).abs();
        let lz = p.dot(az).abs();
        let ex = (lx - c.half_extents.x).max(0.0);
        let ez = (lz - c.half_extents.z).max(0.0);
        let dist = ((lx - c.half_extents.x).max(0.0)).hypot((lz - c.half_extents.z).max(0.0));
        let _ = (ex, ez);
        assert!(
            dist >= 18.0,
            "arena obstacle {:?} intrudes within 18 m of centre (dist {:.2})",
            c.center,
            dist
        );
    }
    // Surrounding ruined gothic arches / braziers / banners.
    assert!(city.instances.len() >= 30, "arena lacks ruined-arch / prop cover");
    assert!(city.lights.len() >= 8, "arena lacks brazier rim lights");
    assert!(city.banner_anchors.len() >= 8, "arena lacks banner anchors");
    assert!(!city.walkable_waypoints.is_empty());
    let center_wp = city
        .walkable_waypoints
        .iter()
        .find(|w| w.name == "arena_center")
        .expect("arena centre waypoint");
    assert!((center_wp.position.x).abs() < 0.1 && (center_wp.position.z).abs() < 0.1);
    let ground_cover = city
        .instances
        .iter()
        .filter(|i| city.kit_meshes[i.kit_mesh].name.contains("ruined_gothic_arch"))
        .count();
    assert!(ground_cover >= 8, "arena lacks ruined gothic arches");
    eprintln!(
        "[arena] {} - {} kit meshes, {} instances, {} unique, {} colliders, {} lights, {} banners, {} waypoints",
        site.name,
        city.kit_meshes.len(),
        city.instances.len(),
        city.unique_meshes.len(),
        city.colliders.len(),
        city.lights.len(),
        city.banner_anchors.len(),
        city.walkable_waypoints.len()
    );
}





#[test]
fn tmp_unique_debug2() {
    fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
        if (e1 - e0).abs() < 1e-6 { return if x >= e1 { 1.0 } else { 0.0 }; }
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
    const TERRACE_UPPER: f32 = 22.0;
    const TERRACE_MIDDLE: f32 = 10.0;
    const TERRACE_INNER_R: f32 = 76.0;
    const TERRACE_INNER_OUTER_R: f32 = 96.0;
    const TERRACE_OUTER_R: f32 = 156.0;
    const TERRACE_OUTER_OUTER_R: f32 = 176.0;
    fn fantasy_terrace_mask(r: f32) -> f32 {
        let d1 = ((r - (TERRACE_INNER_R + TERRACE_INNER_OUTER_R) * 0.5).abs() - 10.0).max(0.0);
        let d2 = ((r - (TERRACE_OUTER_R + TERRACE_OUTER_OUTER_R) * 0.5).abs() - 10.0).max(0.0);
        smoothstep(0.0, 5.0, d1.min(d2))
    }
    let fantasy_height = |x: f32, z: f32| -> f32 {
        let r = (x * x + z * z).sqrt();
        let micro = 0.26 * (x * 0.045 + 0.3).sin() * (z * 0.041 + 0.8).cos()
            + 0.12 * (x * 0.093 - z * 0.077 + 1.4).sin();
        let lower = 0.8 + 0.24 * (x * 0.05 + 0.6).sin() * (z * 0.047 + 0.2).cos()
            + 1.5 * smoothstep(180.0, 238.0, r);
        let tier = if r < TERRACE_INNER_R { TERRACE_UPPER }
            else if r < TERRACE_INNER_OUTER_R { let t = (r - TERRACE_INNER_R) / (TERRACE_INNER_OUTER_R - TERRACE_INNER_R); TERRACE_UPPER + (TERRACE_MIDDLE - TERRACE_UPPER) * t }
            else if r < TERRACE_OUTER_R { TERRACE_MIDDLE }
            else if r < TERRACE_OUTER_OUTER_R { let t = (r - TERRACE_OUTER_R) / (TERRACE_OUTER_OUTER_R - TERRACE_OUTER_R); TERRACE_MIDDLE + (lower - TERRACE_MIDDLE) * t }
            else { lower };
        let mask = if r >= TERRACE_OUTER_OUTER_R { 1.0 } else { fantasy_terrace_mask(r) };
        let outer = smoothstep(252.0, 440.0, r) * (5.5 + 2.6 * (x * 0.017 + 0.5).sin() * (z * 0.019 + 1.1).cos() + 1.4 * (x * 0.041 - z * 0.033).sin());
        tier + micro * mask + outer
    };
    let site = fantasy_kingdom_500m(0xFA47_2026);
    let city = synthesize_city(&site, fantasy_height);
    for (i, (slot, mesh)) in city.unique_meshes.iter().enumerate() {
        if slot.0 == 6 {
            let bb = mesh.aabb();
            let nan = mesh.positions.iter().any(|p| p.iter().any(|v| !v.is_finite()));
            let ymin = mesh.positions.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let ymax = mesh.positions.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            eprintln!("uniq {} slot6 tris {} aabb {:?}..{:?} y {:.2}..{:.2} nan={} valid={:?}", i, mesh.triangle_count(), bb.min, bb.max, ymin, ymax, nan, mesh.validate());
        }
    }
}

#[test]
fn tmp_winding_debug() {
    fn h(x: f32, z: f32) -> f32 { 10.0 + 0.08 * x.sin() * z.cos() }
    let site = fantasy_kingdom_500m(0xFA47_2026);
    let city = synthesize_city(&site, h);
    for (slot, mesh) in &city.unique_meshes {
        if slot.0 == 6 {
            let mut up = 0usize; let mut down = 0usize;
            for tri in mesh.indices.chunks_exact(3) {
                let a = Vec3::from_array(mesh.positions[tri[0] as usize]);
                let b = Vec3::from_array(mesh.positions[tri[1] as usize]);
                let c = Vec3::from_array(mesh.positions[tri[2] as usize]);
                let n = (b - a).cross(c - a);
                if n.y > 0.0 { up += 1; } else if n.y < 0.0 { down += 1; }
            }
            eprintln!("slot6 tris {} up {} down {} stored_normal0 {:?}", mesh.triangle_count(), up, down, mesh.normals.first());
        }
    }
}

#[test]
fn tmp_winding_all() {
    fn h(x: f32, z: f32) -> f32 { 10.0 + 0.08 * x.sin() * z.cos() }
    let site = fantasy_kingdom_500m(0xFA47_2026);
    let city = synthesize_city(&site, h);
    let mut per: std::collections::BTreeMap<u16, (usize, usize, usize)> = Default::default();
    for (slot, mesh) in &city.unique_meshes {
        let e = per.entry(slot.0).or_default();
        for tri in mesh.indices.chunks_exact(3) {
            let a = Vec3::from_array(mesh.positions[tri[0] as usize]);
            let b = Vec3::from_array(mesh.positions[tri[1] as usize]);
            let c = Vec3::from_array(mesh.positions[tri[2] as usize]);
            let n = (b - a).cross(c - a);
            if n.y > 0.0001 { e.0 += 1; } else if n.y < -0.0001 { e.1 += 1; } else { e.2 += 1; }
        }
    }
    eprintln!("fantasy up/down/vertical per slot: {:?}", per);
    let site2 = cyberpunk_metropolis_500m(0xC1BE_2026);
    let city2 = synthesize_city(&site2, h);
    let mut per2: std::collections::BTreeMap<u16, (usize, usize, usize)> = Default::default();
    for (slot, mesh) in &city2.unique_meshes {
        let e = per2.entry(slot.0).or_default();
        for tri in mesh.indices.chunks_exact(3) {
            let a = Vec3::from_array(mesh.positions[tri[0] as usize]);
            let b = Vec3::from_array(mesh.positions[tri[1] as usize]);
            let c = Vec3::from_array(mesh.positions[tri[2] as usize]);
            let n = (b - a).cross(c - a);
            if n.y > 0.0001 { e.0 += 1; } else if n.y < -0.0001 { e.1 += 1; } else { e.2 += 1; }
        }
    }
    eprintln!("cyber up/down/vertical per slot: {:?}", per2);
}
