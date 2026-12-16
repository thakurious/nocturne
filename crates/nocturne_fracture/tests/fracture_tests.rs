//! Automated verification for `nocturne_fracture` (W6-2).

use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, MeshData, Obb, SurfaceKind, Transform, SIM_DT};
use nocturne_fracture::{
    box_mesh, fracture_concave_mesh, fracture_hollow_box, fracture_mesh, fracture_mesh_with_options,
    slice_mesh_by_plane, spawn_fracture_shards, FractureMode, FractureOptions, FracturePattern,
    FractureStructure, ImpactImpulse, StructureConfig,
};
use nocturne_physics::shape::ShapeData;
use nocturne_physics::{ContactEvent, PhysicsWorld};
use std::collections::BTreeMap;
use std::time::Instant;

fn mesh_volume(mesh: &MeshData) -> f64 {
    let mut vol = 0.0f64;
    for tri in mesh.indices.chunks_exact(3) {
        let a = Vec3::from_array(mesh.positions[tri[0] as usize]).as_dvec3();
        let b = Vec3::from_array(mesh.positions[tri[1] as usize]).as_dvec3();
        let c = Vec3::from_array(mesh.positions[tri[2] as usize]).as_dvec3();
        vol += a.dot(b.cross(c)) / 6.0;
    }
    vol
}

fn assert_clean_mesh(mesh: &MeshData, label: &str) {
    assert!(mesh.is_consistent(), "{label}: inconsistent mesh arrays");
    for p in &mesh.positions {
        assert!(p.iter().all(|v| v.is_finite()), "{label}: non-finite position");
    }
    for n in &mesh.normals {
        assert!(n.iter().all(|v| v.is_finite()), "{label}: non-finite normal");
        let len = Vec3::from_array(*n).length();
        assert!((len - 1.0).abs() < 0.05, "{label}: non-unit normal {len}");
    }
    for t in &mesh.tangents {
        assert!(t.iter().all(|v| v.is_finite()), "{label}: non-finite tangent");
        let len = Vec3::new(t[0], t[1], t[2]).length();
        assert!((len - 1.0).abs() < 0.05, "{label}: non-unit tangent {len}");
    }
    for uv in &mesh.uvs {
        assert!(uv[0].is_finite() && uv[1].is_finite(), "{label}: non-finite uv");
    }
    for tri in mesh.indices.chunks_exact(3) {
        let a = Vec3::from_array(mesh.positions[tri[0] as usize]);
        let b = Vec3::from_array(mesh.positions[tri[1] as usize]);
        let c = Vec3::from_array(mesh.positions[tri[2] as usize]);
        let area2 = (b - a).cross(c - a).length();
        assert!(area2 > 1e-10, "{label}: degenerate triangle area2={area2}");
    }
}

#[test]
fn volume_conservation_and_watertight_shards() {
    let patterns = [
        FracturePattern::Uniform,
        FracturePattern::ImpactClustered { local_point: Vec3::new(0.5, 0.0, 0.0), concentration: 1.5 },
        FracturePattern::WoodSplinters { grain_axis: Vec3::Y, anisotropy: 3.0 },
        FracturePattern::StoneMasonry { courses: 4 },
    ];
    let counts = [16usize, 24, 32];
    let density = 2400.0f32;
    let source = box_mesh(Vec3::new(1.0, 2.0, 1.0));
    let source_volume = 2.0f32;
    let mut worst_error = 0.0f32;

    for (pi, pattern) in patterns.iter().enumerate() {
        for &count in &counts {
            let seed = 1234 + pi as u32 * 97 + count as u32;
            let result = fracture_mesh(&source, count, *pattern, seed, density);
            assert_eq!(
                result.shards.len(),
                count,
                "pattern {pattern:?} count {count}: expected {count} shards, got {}",
                result.shards.len()
            );
            assert!((result.source_volume - source_volume).abs() < 1e-4);
            let err = (result.total_volume - source_volume).abs() / source_volume;
            worst_error = worst_error.max(err);
            assert!(
                err < 0.02,
                "pattern {pattern:?} count {count}: volume error {err:.4} >= 2%"
            );

            for (si, shard) in result.shards.iter().enumerate() {
                let label = format!("{pattern:?}/{count}/shard{si}");
                assert!(shard.volume.is_finite() && shard.volume > 0.0, "{label}: bad volume");
                assert!(shard.mass.is_finite() && (shard.mass - shard.volume * density).abs() <= 1e-3 * shard.mass.max(1.0));
                assert!(shard.local_centroid.is_finite(), "{label}: bad centroid");
                assert!(shard.hull_points.len() >= 4, "{label}: hull point cloud too small");
                for p in &shard.hull_points {
                    assert!(p.is_finite(), "{label}: non-finite hull point");
                }
                assert_clean_mesh(&shard.exterior_mesh, &format!("{label}/ext"));
                assert_clean_mesh(&shard.interior_mesh, &format!("{label}/int"));
                let combined = shard.combined_mesh();
                assert!(combined.triangle_count() > 0, "{label}: empty combined mesh");
                let mesh_vol = mesh_volume(&combined).abs();
                let rel = ((mesh_vol as f32) - shard.volume).abs() / shard.volume.max(1e-9);
                assert!(rel < 0.01, "{label}: mesh volume {mesh_vol:.6} vs shard volume {:.6} ({rel:.4})", shard.volume);

                // Interior fracture faces must exist for multi-shard cells and carry planar metre UVs.
                if count > 1 {
                    assert!(shard.interior_mesh.triangle_count() > 0, "{label}: no interior faces");
                }
            }

            // Determinism: identical seed + inputs reproduce the exact same shard geometry.
            let repeat = fracture_mesh(&source, count, *pattern, seed, density);
            assert_eq!(result.shards.len(), repeat.shards.len());
            for (a, b) in result.shards.iter().zip(repeat.shards.iter()) {
                assert_eq!(a.local_centroid, b.local_centroid);
                assert_eq!(a.volume, b.volume);
                assert_eq!(a.hull_points.len(), b.hull_points.len());
                assert_eq!(a.exterior_mesh.positions, b.exterior_mesh.positions);
                assert_eq!(a.interior_mesh.positions, b.interior_mesh.positions);
                assert_eq!(a.exterior_mesh.uvs, b.exterior_mesh.uvs);
                assert_eq!(a.interior_mesh.uvs, b.interior_mesh.uvs);
            }
        }
    }
    println!(
        "[fracture_tests] volume conservation across 12 runs: worst relative error {:.4}%",
        worst_error * 100.0
    );

    // 28-shard pillar generation timing (target < 15 ms in release).
    let _ = fracture_mesh(&source, 28, FracturePattern::Uniform, 777, density);
    let mut best_ms = f64::INFINITY;
    for _ in 0..5 {
        let t0 = Instant::now();
        let r = fracture_mesh(&source, 28, FracturePattern::Uniform, 777, density);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(r.shards.len(), 28);
        best_ms = best_ms.min(ms);
    }
    println!("[fracture_tests] 28-shard generation best {:.3} ms", best_ms);
    if !cfg!(debug_assertions) {
        assert!(best_ms < 15.0, "28-shard generation too slow: {:.3} ms", best_ms);
    }
}

#[test]
fn impact_clustered_produces_smaller_shards_near_impact() {
    let local_point = Vec3::new(0.5, 0.0, 0.1);
    let source = box_mesh(Vec3::new(1.0, 2.0, 1.0));
    let result = fracture_mesh(
        &source,
        32,
        FracturePattern::ImpactClustered { local_point, concentration: 2.0 },
        9001,
        2400.0,
    );
    assert_eq!(result.shards.len(), 32);
    let mut items: Vec<(f32, f32)> = result
        .shards
        .iter()
        .map(|s| ((s.local_centroid - local_point).length(), s.volume))
        .collect();
    items.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let half = items.len() / 2;
    let near_mean: f32 = items[..half].iter().map(|x| x.1).sum::<f32>() / half as f32;
    let far_mean: f32 = items[half..].iter().map(|x| x.1).sum::<f32>() / (items.len() - half) as f32;
    println!(
        "[fracture_tests] impact clustered: near mean {near_mean:.5} m3, far mean {far_mean:.5} m3, ratio {:.3}",
        near_mean / far_mean
    );
    assert!(
        near_mean < far_mean * 0.6,
        "near impact mean volume {near_mean} is not < 0.6x far mean {far_mean}"
    );
}

fn shard_extent(points: &[Vec3], axis: Vec3) -> f32 {
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for p in points {
        let d = p.dot(axis);
        lo = lo.min(d);
        hi = hi.max(d);
    }
    (hi - lo).max(0.0)
}

#[test]
fn wood_splinters_elongated_along_grain() {
    let grain = Vec3::Y;
    let source = box_mesh(Vec3::new(1.0, 2.0, 1.0));
    let result = fracture_mesh(
        &source,
        24,
        FracturePattern::WoodSplinters { grain_axis: grain, anisotropy: 3.0 },
        4242,
        650.0,
    );
    assert_eq!(result.shards.len(), 24);
    let mut ratios = Vec::new();
    for shard in &result.shards {
        let along = shard_extent(&shard.hull_points, grain);
        let cross_x = shard_extent(&shard.hull_points, Vec3::X);
        let cross_z = shard_extent(&shard.hull_points, Vec3::Z);
        let cross = (cross_x + cross_z) * 0.5;
        ratios.push(along / cross.max(1e-4));
    }
    let mean_ratio = ratios.iter().sum::<f32>() / ratios.len() as f32;
    let min_ratio = ratios.iter().copied().fold(f32::INFINITY, f32::min);
    println!(
        "[fracture_tests] wood splinters: mean aspect {mean_ratio:.2}x, min {:.2}x",
        min_ratio
    );
    assert!(
        mean_ratio > 2.0,
        "mean grain aspect ratio {mean_ratio:.2} is not > 2.0x cross-grain width"
    );
}

fn rolling_terrain() -> Heightfield {
    let n = 65usize;
    let cell = 0.75f32;
    let half = (n as f32 - 1.0) * cell * 0.5;
    let mut hf = Heightfield::new_flat(n, n, cell, Vec3::new(-half, 0.0, -half));
    for iz in 0..n {
        for ix in 0..n {
            let x = hf.origin.x + ix as f32 * cell;
            let z = hf.origin.z + iz as f32 * cell;
            let h = 0.025 * ((x * 0.42).sin() + (z * 0.37).cos() * 0.7 + (x * 0.8 + z * 0.6).sin() * 0.3);
            hf.heights[iz * n + ix] = h;
        }
    }
    hf
}

#[test]
fn physics_convex_hull_shatter_simulation() {
    let hf = rolling_terrain();
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.set_heightfield(hf.clone(), SurfaceKind::Rock);

    // Stone pillar (16 shards) + brick wall (12 shards) = 28 shards total.
    let pillar_mesh = box_mesh(Vec3::new(0.8, 1.8, 0.8));
    let pillar_result = fracture_mesh(
        &pillar_mesh,
        16,
        FracturePattern::ImpactClustered { local_point: Vec3::new(0.4, 0.1, 0.0), concentration: 1.5 },
        3001,
        2400.0,
    );
    let wall_mesh = box_mesh(Vec3::new(2.0, 1.1, 0.35));
    let wall_result = fracture_mesh(
        &wall_mesh,
        12,
        FracturePattern::StoneMasonry { courses: 3 },
        3002,
        2000.0,
    );
    assert_eq!(pillar_result.shards.len(), 16);
    assert_eq!(wall_result.shards.len(), 12);

    let pillar_x = -1.25f32;
    let pillar_z = 0.0f32;
    let pillar_base = hf.height_at(pillar_x, pillar_z);
    let pillar_xf = Transform::from_pos(Vec3::new(pillar_x, pillar_base + 0.9 + 0.03, pillar_z));
    let pillar_impact = ImpactImpulse {
        world_point: pillar_xf.transform_point(Vec3::new(0.4, 0.1, 0.0)),
        direction: Vec3::new(-0.92, 0.25, 0.15).normalize(),
        strength: 5.2,
        radial_spread: 1.0,
    };
    let pillar_spawned = spawn_fracture_shards(
        &mut world,
        &pillar_result,
        pillar_xf,
        Vec3::ZERO,
        Vec3::ZERO,
        Some(pillar_impact),
        SurfaceKind::Rock,
        2400.0,
        5000,
    );

    let wall_x = 1.35f32;
    let wall_z = -0.2f32;
    let wall_base = hf.height_at(wall_x, wall_z);
    let wall_xf = Transform::from_pos(Vec3::new(wall_x, wall_base + 0.55 + 0.03, wall_z));
    let wall_impact = ImpactImpulse {
        world_point: wall_xf.transform_point(Vec3::new(-1.0, 0.05, 0.0)),
        direction: Vec3::new(0.90, 0.28, 0.12).normalize(),
        strength: 5.2,
        radial_spread: 1.0,
    };
    let wall_spawned = spawn_fracture_shards(
        &mut world,
        &wall_result,
        wall_xf,
        Vec3::ZERO,
        Vec3::ZERO,
        Some(wall_impact),
        SurfaceKind::Concrete,
        2000.0,
        6000,
    );
    assert_eq!(pillar_spawned.len() + wall_spawned.len(), 28);

    let handles: Vec<_> = pillar_spawned.iter().chain(wall_spawned.iter()).map(|s| s.body).collect();
    let initial: Vec<(Vec3, Quat)> = handles
        .iter()
        .map(|h| {
            let b = world.body(*h).expect("spawned body exists");
            (b.pos, b.rot)
        })
        .collect();

    let mut max_height_gain = 0.0f32;
    let mut max_speed_seen = 0.0f32;
    let mut finite = true;
    for tick in 0..180 {
        world.step(SIM_DT);
        for (k, h) in handles.iter().enumerate() {
            let Some(b) = world.body(*h) else {
                finite = false;
                continue;
            };
            if !b.pos.is_finite() || !b.rot.is_finite() || !b.linvel.is_finite() || !b.angvel.is_finite() {
                finite = false;
            }
            max_speed_seen = max_speed_seen.max(b.linvel.length());
            if tick >= 3 {
                max_height_gain = max_height_gain.max(b.pos.y - initial[k].0.y);
            }
        }
        if !finite {
            break;
        }
    }
    assert!(finite, "non-finite shard state during simulation");

    let mut moved = 0usize;
    let mut tumbled = 0usize;
    let mut max_rot = 0.0f32;
    let mut max_final_speed = 0.0f32;
    let mut max_final_angvel = 0.0f32;
    let mut sum_final_speed = 0.0f32;
    for (k, h) in handles.iter().enumerate() {
        let b = world.body(*h).expect("shard body remains alive");
        let disp = (b.pos - initial[k].0).length();
        if disp > 0.25 {
            moved += 1;
        }
        let rel = b.rot * initial[k].1.conjugate();
        let angle = 2.0 * rel.w.abs().clamp(0.0, 1.0).acos();
        max_rot = max_rot.max(angle);
        if angle > 0.35 {
            tumbled += 1;
        }
        let speed = b.linvel.length();
        let ang = b.angvel.length();
        sum_final_speed += speed;
        max_final_speed = max_final_speed.max(speed);
        max_final_angvel = max_final_angvel.max(ang);
    }
    let avg_final_speed = sum_final_speed / handles.len() as f32;
    let penetration = world.max_penetration();
    let sleeping = world.stats().sleeping;
    println!(
        "[fracture_tests] physics shatter: 28 shards, max speed seen {max_speed_seen:.2} m/s, moved {moved}/28, \
         tumbled {tumbled}/28 (max rot {max_rot:.2} rad), max height gain {max_height_gain:.3} m, \
         final avg speed {avg_final_speed:.3} m/s, max speed {max_final_speed:.3} m/s, max angvel {max_final_angvel:.2}, \
         sleeping {sleeping}/28, penetration {penetration:.5} m"
    );

    assert!(moved >= 14, "shards did not disperse realistically: only {moved} moved > 0.25 m");
    assert!(tumbled >= 8, "shards did not tumble: only {tumbled} rotated > 0.35 rad");
    assert!(max_height_gain > 0.03 || max_speed_seen > 1.5, "shards did not bounce/lift");
    assert!(penetration < 0.01, "final penetration {penetration:.5} m >= 1 cm");
    assert!(avg_final_speed < 0.12, "shards did not settle near rest: avg speed {avg_final_speed:.3}");
    assert!(max_final_speed < 0.35, "one shard still moving fast: {max_final_speed:.3} m/s");
    let _ = max_final_angvel;
}

// ---------------------------------------------------------------------------------------------------
// W6-2b: AAA structural destruction tests

fn welded_mesh_stats(mesh: &MeshData, tol: f32) -> (usize, usize) {
    let inv = 1.0 / tol.max(1e-6);
    let key_of = |i: u32| -> (i64, i64, i64) {
        let p = Vec3::from_array(mesh.positions[i as usize]) * inv;
        (
            p.x.round() as i64,
            p.y.round() as i64,
            p.z.round() as i64,
        )
    };
    // key pair -> (count, orientation_sum)
    let mut edges: BTreeMap<((i64, i64, i64), (i64, i64, i64)), (usize, i32)> = BTreeMap::new();
    for tri in mesh.indices.chunks_exact(3) {
        let k = [key_of(tri[0]), key_of(tri[1]), key_of(tri[2])];
        if k[0] == k[1] || k[1] == k[2] || k[0] == k[2] {
            continue;
        }
        for e in 0..3 {
            let a = k[e];
            let b = k[(e + 1) % 3];
            let (key, dir) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
            let entry = edges.entry(key).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += dir;
        }
    }
    let mut boundary = 0usize;
    let mut inconsistent = 0usize;
    for (_, (count, orient)) in edges {
        if count != 2 {
            boundary += 1;
        }
        if count != 2 || orient != 0 {
            inconsistent += 1;
        }
    }
    (boundary, inconsistent)
}

fn interior_dihedral_stats(mesh: &MeshData) -> (f32, f32, usize) {
    // Weld by quantized position, map undirected edge -> first geometric normal.
    let inv = 1000.0f32;
    let key_of = |i: u32| -> (i64, i64, i64) {
        let p = Vec3::from_array(mesh.positions[i as usize]) * inv;
        (p.x.round() as i64, p.y.round() as i64, p.z.round() as i64)
    };
    let mut edge_normals: BTreeMap<((i64, i64, i64), (i64, i64, i64)), Vec3> = BTreeMap::new();
    let mut total_angle = 0.0f32;
    let mut max_angle = 0.0f32;
    let mut shared = 0usize;
    for tri in mesh.indices.chunks_exact(3) {
        let p0 = Vec3::from_array(mesh.positions[tri[0] as usize]);
        let p1 = Vec3::from_array(mesh.positions[tri[1] as usize]);
        let p2 = Vec3::from_array(mesh.positions[tri[2] as usize]);
        let cr = (p1 - p0).cross(p2 - p0);
        if cr.length_squared() <= 1e-20 {
            continue;
        }
        let n = cr.normalize();
        let k = [key_of(tri[0]), key_of(tri[1]), key_of(tri[2])];
        for e in 0..3 {
            let a = k[e];
            let b = k[(e + 1) % 3];
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(prev) = edge_normals.get(&key) {
                let angle = prev.dot(n).clamp(-1.0, 1.0).acos();
                total_angle += angle;
                max_angle = max_angle.max(angle);
                shared += 1;
            } else {
                edge_normals.insert(key, n);
            }
        }
    }
    (total_angle, max_angle, shared)
}

#[test]
fn connectivity_graph_keeps_base_anchored_and_topples_upper_compound() {
    let size = Vec3::new(0.8, 2.2, 0.8);
    let result = fracture_mesh(
        &box_mesh(size),
        30,
        FracturePattern::StoneMasonry { courses: 5 },
        7001,
        2400.0,
    );
    assert_eq!(result.shards.len(), 30);
    let xf = Transform::from_pos(Vec3::new(0.0, size.y * 0.5, 0.0));
    let config = StructureConfig { anchor_band: 0.16, ..StructureConfig::default() };
    let mut structure = FractureStructure::from_result(&result, config).with_transform(xf);
    assert!(structure.anchored().iter().any(|&a| a));
    assert!(structure.anchored().iter().any(|&a| !a));
    assert!(!structure.bonds().is_empty(), "expected Voronoi contact adjacency bonds");
    assert!(
        structure.bonds().iter().all(|b| (b.bond_strength - b.shared_area * config.tensile_strength).abs() < 1e-2 * b.bond_strength.max(1.0)),
        "bond strength must scale with shared area * tensile strength"
    );

    let hit_world = xf.transform_point(Vec3::new(0.4, 0.0, 0.0));
    let report = structure.apply_impact(hit_world, 0.95, 9000.0);
    println!(
        "[w6-2b] impact report: broken {} bonds, anchored {} shards, core {} shards, islands {:?}",
        report.broken_bonds,
        report.anchored_shards.len(),
        report.core_shards.len(),
        report.detached_islands.iter().map(|i| i.len()).collect::<Vec<_>>()
    );
    assert!(report.broken_bonds > 0, "impact did not break any bonds");
    assert!(!report.anchored_shards.is_empty(), "base should stay anchored");
    assert!(!report.core_shards.is_empty(), "direct blast core should detach shards");
    assert!(
        !report.anchored_shards.iter().any(|a| report.core_shards.contains(a)),
        "anchored base shards must not be in the shattered core"
    );
    let upper_island = report
        .detached_islands
        .iter()
        .filter(|i| i.len() >= 3)
        .max_by_key(|i| i.len())
        .expect("expected detached upper multi-shard island");
    assert!(
        upper_island.iter().all(|i| !report.anchored_shards.contains(i)),
        "detached island overlaps anchored base"
    );

    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, -0.5, 0.0), Vec3::new(8.0, 0.5, 8.0)),
        SurfaceKind::Concrete,
        1,
    );
    let impulse = ImpactImpulse::new(
        hit_world,
        Vec3::new(0.90, 0.06, 0.32).normalize(),
        5.2,
        0.55,
    );
    let summary = structure.spawn_detached(
        &mut world,
        Vec3::ZERO,
        Vec3::ZERO,
        SurfaceKind::Rock,
        2400.0,
        Some(impulse),
        10_000,
    );
    println!(
        "[w6-2b] spawn summary: core {}, compounds {}, singletons {}, total bodies {}",
        summary.core_shards, summary.compounds, summary.singleton_islands, summary.total_bodies
    );
    assert!(summary.core_shards > 0);
    assert!(summary.compounds >= 1, "upper island must spawn as a connected compound");

    // Anchored base shards stay static & untouched (never spawned into chunks/free bodies).
    for &si in &report.anchored_shards {
        assert!(structure.static_mask()[si], "anchored shard {si} not static");
        assert!(!structure.free_bodies().iter().any(|e| e.shard_index == si));
        assert!(!structure.chunks().iter().any(|c| c.shards.contains(&si)));
        let pose = structure.shard_world_pose(&world, si).expect("anchored pose");
        assert!(pose.anchored);
        let expected = xf.transform_point(result.shards[si].local_centroid);
        assert!((pose.pos - expected).length() < 1e-4, "anchored base moved");
    }

    // The largest detached compound contains the upper island and uses Shape::Compound.
    let chunk = structure
        .chunks()
        .iter()
        .filter(|c| !c.shattered)
        .max_by_key(|c| c.shards.len())
        .expect("detached compound chunk");
    let chunk_body = world.body(chunk.body).expect("compound body exists");
    assert!(
        matches!(chunk_body.shape.data(), ShapeData::Compound(_)),
        "detached upper chunk must be a Shape::Compound, got {:?}",
        chunk_body.shape.data()
    );
    let chunk_shards = chunk.shards.clone();
    assert!(chunk_shards.len() >= 3);
    let start_rot = chunk_body.rot;
    let start_y = chunk_body.pos.y;
    let mut max_tilt = 0.0f32;
    let mut min_y = start_y;
    for _ in 0..120 {
        world.step(SIM_DT);
        if let Some(b) = world.body(chunk.body) {
            let rel = b.rot * start_rot.conjugate();
            let angle = 2.0 * rel.w.abs().clamp(0.0, 1.0).acos();
            max_tilt = max_tilt.max(angle);
            min_y = min_y.min(b.pos.y);
        }
    }
    println!(
        "[w6-2b] toppling chunk: {} shards, start y {:.3}, min y {:.3}, max tilt {:.2} rad",
        chunk_shards.len(),
        start_y,
        min_y,
        max_tilt
    );
    assert!(max_tilt > 0.20, "upper compound did not tilt/topple: max tilt {max_tilt:.3} rad");
    assert!(min_y < start_y - 0.15, "upper compound did not fall/topple downward");
}

#[test]
fn secondary_impact_shatters_falling_compound() {
    let size = Vec3::new(0.8, 2.2, 0.8);
    let result = fracture_mesh(
        &box_mesh(size),
        30,
        FracturePattern::StoneMasonry { courses: 5 },
        7001,
        2400.0,
    );
    let xf = Transform::from_pos(Vec3::new(0.0, size.y * 0.5, 0.0));
    let config = StructureConfig { anchor_band: 0.16, ..StructureConfig::default() };
    let mut structure = FractureStructure::from_result(&result, config).with_transform(xf);
    let hit_world = xf.transform_point(Vec3::new(0.4, 0.0, 0.0));
    let _report = structure.apply_impact(hit_world, 0.95, 9000.0);
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, -0.5, 0.0), Vec3::new(8.0, 0.5, 8.0)),
        SurfaceKind::Concrete,
        1,
    );
    let impulse = ImpactImpulse::new(
        hit_world,
        Vec3::new(0.90, 0.06, 0.32).normalize(),
        5.2,
        0.55,
    );
    structure.spawn_detached(
        &mut world,
        Vec3::ZERO,
        Vec3::ZERO,
        SurfaceKind::Rock,
        2400.0,
        Some(impulse),
        20_000,
    );
    let compound_before = structure.chunks().iter().filter(|c| !c.shattered).count();
    assert!(compound_before >= 1, "expected a falling compound before secondary impact");
    let total_shards_in_chunks: usize = structure.chunks().iter().map(|c| c.shards.len()).sum();

    let mut events: Vec<ContactEvent> = Vec::new();
    let mut shatter_events = Vec::new();
    for _tick in 0..300 {
        world.step(SIM_DT);
        events.clear();
        world.drain_contact_events(&mut events);
        let evs = structure.handle_contact_events(
            &mut world,
            &events,
            SurfaceKind::Rock,
            2400.0,
            20_000,
        );
        if !evs.is_empty() {
            shatter_events = evs;
            break;
        }
    }
    assert!(
        !shatter_events.is_empty(),
        "falling compound never shattered on ground impact above threshold"
    );
    let ev = &shatter_events[0];
    println!(
        "[w6-2b] secondary shatter: chunk {} ({} shards) at {:.2} m/s, contact {:?}",
        ev.chunk_index,
        ev.shard_indices.len(),
        ev.rel_speed,
        ev.point
    );
    assert!(structure.chunks()[ev.chunk_index].shattered);
    assert_eq!(structure.chunks().iter().filter(|c| !c.shattered).count(), compound_before - 1);
    assert!(ev.shard_indices.len() >= 3);

    // Every shard of the shattered chunk is now an individual Shape::ConvexHull body.
    let mut bodies = Vec::new();
    for &si in &ev.shard_indices {
        let entry = structure
            .free_bodies()
            .iter()
            .find(|e| e.shard_index == si)
            .unwrap_or_else(|| panic!("shattered shard {si} has no individual free body"));
        let body = world.body(entry.body).expect("free body exists");
        assert!(
            matches!(body.shape.data(), ShapeData::ConvexHull(_)),
            "shattered piece must be Shape::ConvexHull, got {:?}",
            body.shape.data()
        );
        bodies.push(entry.body);
    }
    assert!(structure.free_bodies().len() >= total_shards_in_chunks);

    // Internal bonds of the shattered chunk are broken.
    for bond in structure.bonds() {
        if ev.shard_indices.contains(&bond.a) && ev.shard_indices.contains(&bond.b) {
            assert!(bond.broken, "internal bond of shattered chunk still intact");
        }
    }

    // Rubble tumbles and disperses after secondary impact.
    let start_positions: Vec<Vec3> = bodies
        .iter()
        .map(|&h| world.body(h).map(|b| b.pos).unwrap_or(Vec3::ZERO))
        .collect();
    let start_rots: Vec<Quat> = bodies
        .iter()
        .map(|&h| world.body(h).map(|b| b.rot).unwrap_or(Quat::IDENTITY))
        .collect();
    let mut any_moved = false;
    let mut any_tumbled = false;
    for _ in 0..45 {
        world.step(SIM_DT);
        for (k, &h) in bodies.iter().enumerate() {
            let Some(b) = world.body(h) else { continue };
            if (b.pos - start_positions[k]).length() > 0.05 {
                any_moved = true;
            }
            let rel = b.rot * start_rots[k].conjugate();
            let angle = 2.0 * rel.w.abs().clamp(0.0, 1.0).acos();
            if angle > 0.12 {
                any_tumbled = true;
            }
            assert!(b.pos.is_finite() && b.rot.is_finite() && b.linvel.is_finite());
        }
    }
    assert!(any_moved, "shattered rubble pieces did not move");
    assert!(any_tumbled, "shattered rubble pieces did not tumble");
}

#[test]
fn chipped_interior_relief_preserves_watertight_edges_and_adds_normal_variance() {
    let source = box_mesh(Vec3::new(0.9, 1.3, 0.9));
    let count = 18usize;
    let seed = 8802u32;
    let density = 2400.0f32;
    let flat = fracture_mesh_with_options(
        &source,
        count,
        FracturePattern::Uniform,
        seed,
        density,
        FractureOptions::default(),
    );
    let options = FractureOptions::stone(0.03);
    let relief = fracture_mesh_with_options(
        &source,
        count,
        FracturePattern::Uniform,
        seed,
        density,
        options,
    );
    assert_eq!(flat.shards.len(), count);
    assert_eq!(relief.shards.len(), count);

    let mut flat_tris = 0usize;
    let mut relief_tris = 0usize;
    let mut flat_dihedral = 0.0f32;
    let mut relief_dihedral = 0.0f32;
    let mut relief_max_dihedral = 0.0f32;
    for (si, shard) in relief.shards.iter().enumerate() {
        assert_clean_mesh(&shard.exterior_mesh, &format!("relief/ext/{si}"));
        assert_clean_mesh(&shard.interior_mesh, &format!("relief/int/{si}"));
        assert!(shard.interior_mesh.triangle_count() > 0);
        relief_tris += shard.interior_mesh.triangle_count();
        let (total, max, shared) = interior_dihedral_stats(&shard.interior_mesh);
        assert!(shared > 0, "relief interior mesh has no shared edges");
        relief_dihedral += total;
        relief_max_dihedral = relief_max_dihedral.max(max);

        let combined = shard.combined_mesh();
        let (boundary, inconsistent) = welded_mesh_stats(&combined, 1e-3);
        assert_eq!(
            boundary, 0,
            "relief shard {si} has {boundary} open boundary edges (watertight boundary moved?)"
        );
        assert_eq!(inconsistent, 0, "relief shard {si} mesh is non-manifold/inconsistent");

        let (ftotal, _, _) = interior_dihedral_stats(&flat.shards[si].interior_mesh);
        flat_dihedral += ftotal;
        flat_tris += flat.shards[si].interior_mesh.triangle_count();
    }
    let unique_normals = |mesh: &MeshData| -> usize {
        let mut set = std::collections::BTreeSet::new();
        for n in &mesh.normals {
            set.insert(((n[0] * 1000.0) as i32, (n[1] * 1000.0) as i32, (n[2] * 1000.0) as i32));
        }
        set.len()
    };
    let flat_unique: usize = flat.shards.iter().map(|s| unique_normals(&s.interior_mesh)).sum();
    let relief_unique: usize = relief.shards.iter().map(|s| unique_normals(&s.interior_mesh)).sum();
    println!(
        "[w6-2b] relief: tris flat {} -> relief {}, unique normals {} -> {}, total shared-edge dihedral {:.2} -> {:.2} rad, max {:.3} rad",
        flat_tris, relief_tris, flat_unique, relief_unique, flat_dihedral, relief_dihedral, relief_max_dihedral
    );
    assert!(
        relief_tris > flat_tris * 3,
        "interior faces were not subdivided enough: flat {flat_tris}, relief {relief_tris}"
    );
    assert!(
        relief_unique > flat_unique * 5,
        "relief did not add per-facet normal variation: unique normals flat {flat_unique}, relief {relief_unique}"
    );
    assert!(
        relief_dihedral > flat_dihedral * 3.0,
        "relief did not add creased facet curvature: flat {flat_dihedral:.2}, relief {relief_dihedral:.2}"
    );
    assert!(relief_max_dihedral > 0.35, "relief lacks dramatic creased facets: max {relief_max_dihedral:.3} rad");

    // Determinism of relief from seed.
    let repeat = fracture_mesh_with_options(
        &source,
        count,
        FracturePattern::Uniform,
        seed,
        density,
        options,
    );
    for (a, b) in relief.shards.iter().zip(repeat.shards.iter()) {
        assert_eq!(a.interior_mesh.positions, b.interior_mesh.positions);
        assert_eq!(a.interior_mesh.normals, b.interior_mesh.normals);
        assert_eq!(a.local_centroid, b.local_centroid);
    }
}

#[test]
fn hollow_shell_crate_fractures_into_planks() {
    let size = Vec3::new(0.85, 0.85, 0.85);
    let thickness = 0.055f32;
    let result = fracture_hollow_box(size, thickness, 28, 7004, 650.0);
    assert_eq!(result.shards.len(), 28);
    let solid_volume = size.x * size.y * size.z;
    let inner = Vec3::new(size.x - 2.0 * thickness, size.y - 2.0 * thickness, size.z - 2.0 * thickness);
    let shell_volume = solid_volume - inner.x * inner.y * inner.z;
    assert!((result.source_volume - shell_volume).abs() < 1e-3 * shell_volume);
    let rel_err = (result.total_volume - shell_volume).abs() / shell_volume;
    assert!(rel_err < 0.03, "hollow volume error {rel_err:.4} (shell {shell_volume:.5})");

    let half = size * 0.5;
    let cavity = half - Vec3::splat(thickness);
    let mut plank_like = 0usize;
    let mut max_aspect = 0.0f32;
    for (si, shard) in result.shards.iter().enumerate() {
        assert!(shard.volume > 0.0 && shard.volume < solid_volume * 0.12);
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for p in &shard.hull_points {
            let wp = shard.local_centroid + *p;
            assert!(wp.is_finite());
            let inside_cavity = wp.x.abs() < cavity.x - 1e-3
                && wp.y.abs() < cavity.y - 1e-3
                && wp.z.abs() < cavity.z - 1e-3;
            assert!(
                !inside_cavity,
                "shard {si} vertex {wp:?} lies inside hollow cavity (solid block, not shell)"
            );
            lo = lo.min(wp);
            hi = hi.max(wp);
        }
        let ext = hi - lo;
        let min_ext = ext.min_element().max(1e-4);
        let max_ext = ext.max_element();
        let aspect = max_ext / min_ext;
        max_aspect = max_aspect.max(aspect);
        if aspect > 2.0 || min_ext <= thickness * 1.35 {
            plank_like += 1;
        }
        // Every plank stays thin in at least one dimension (real wall thickness, not a solid chunk).
        assert!(
            min_ext <= thickness * 1.45 + 0.01,
            "shard {si} is not plank-thin: extents {ext:?}, thickness {thickness}"
        );
        assert_clean_mesh(&shard.exterior_mesh, &format!("hollow/ext/{si}"));
        let combined = shard.combined_mesh();
        assert!(combined.triangle_count() > 0);
    }
    println!(
        "[w6-2b] hollow crate: {} planks, shell volume {:.4}, volume err {:.4}%, plank-like {}/{}, max aspect {:.2}",
        result.shards.len(), shell_volume, rel_err * 100.0, plank_like, result.shards.len(), max_aspect
    );
    assert!(plank_like >= 18, "expected mostly plank-like shell pieces, got {plank_like}");
    assert!(max_aspect > 3.0, "planks are not elongated/splintered enough: max aspect {max_aspect:.2}");

    // FractureMode::HollowShell routes a box mesh through the hollow plank path.
    let via_mode = fracture_mesh_with_options(
        &box_mesh(size),
        12,
        FracturePattern::WoodSplinters { grain_axis: Vec3::Y, anisotropy: 2.6 },
        7005,
        650.0,
        FractureOptions::wood(0.008, Vec3::Y).with_mode(FractureMode::HollowShell { wall_thickness: thickness }),
    );
    assert!(via_mode.shards.len() >= 12);
    let rel_mode = (via_mode.total_volume - shell_volume).abs() / shell_volume;
    assert!(rel_mode < 0.03, "FractureMode::HollowShell volume error {rel_mode:.4}");
}

fn l_prism_mesh() -> MeshData {
    // L-shaped prism: L polygon in XY, extruded along Z in [0, 0.6].
    let l2: [(f32, f32); 6] = [
        (0.0, 0.0),
        (1.0, 0.0),
        (1.0, 0.4),
        (0.4, 0.4),
        (0.4, 1.0),
        (0.0, 1.0),
    ];
    let h = 0.6f32;
    let mut mesh = MeshData::default();
    let mut add_tri = |a: Vec3, b: Vec3, c: Vec3| {
        let base = mesh.positions.len() as u32;
        mesh.positions.push(a.to_array());
        mesh.positions.push(b.to_array());
        mesh.positions.push(c.to_array());
        mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
    };
    let v = |i: usize, z: f32| Vec3::new(l2[i].0, l2[i].1, z);
    // Top cap (+Z), CCW polygons triangulated manually.
    add_tri(v(0, h), v(1, h), v(2, h));
    add_tri(v(0, h), v(2, h), v(3, h));
    add_tri(v(0, h), v(3, h), v(4, h));
    add_tri(v(0, h), v(4, h), v(5, h));
    // Bottom cap (-Z).
    add_tri(v(0, 0.0), v(2, 0.0), v(1, 0.0));
    add_tri(v(0, 0.0), v(3, 0.0), v(2, 0.0));
    add_tri(v(0, 0.0), v(4, 0.0), v(3, 0.0));
    add_tri(v(0, 0.0), v(5, 0.0), v(4, 0.0));
    // Side walls.
    for i in 0..6 {
        let j = (i + 1) % 6;
        add_tri(v(i, 0.0), v(j, 0.0), v(j, h));
        add_tri(v(i, 0.0), v(j, h), v(i, h));
    }
    mesh.fill_missing();
    mesh
}

#[test]
fn concave_l_shape_mesh_slices_into_closed_halves() {
    let mesh = l_prism_mesh();
    let source_volume = 1.0 * 0.4 * 0.6 + 0.4 * 0.6 * 0.6; // 0.384
    let mesh_vol = mesh_volume(&mesh).abs();
    assert!(
        (mesh_vol - source_volume as f64).abs() < 1e-4,
        "L-mesh volume {mesh_vol} vs expected {source_volume}"
    );
    let (pos, neg) = slice_mesh_by_plane(&mesh, Vec3::new(0.5, 0.5, 0.3), Vec3::Z)
        .expect("concave L mesh should slice");
    assert!(pos.triangle_count() > 0 && neg.triangle_count() > 0);
    let vp = mesh_volume(&pos).abs();
    let vn = mesh_volume(&neg).abs();
    println!(
        "[w6-2b] concave slice: source {:.4}, positive {:.4} ({} tris), negative {:.4} ({} tris)",
        source_volume, vp, pos.triangle_count(), vn, neg.triangle_count()
    );
    assert!((vp + vn - source_volume as f64).abs() < 1e-4, "slice volume not conserved: {vp}+{vn}");
    assert!((vp - source_volume as f64 * 0.5).abs() < 1e-4);
    assert!((vn - source_volume as f64 * 0.5).abs() < 1e-4);
    for (label, half) in [("positive", &pos), ("negative", &neg)] {
        assert_clean_mesh(half, &format!("l-slice/{label}"));
        let (boundary, inconsistent) = welded_mesh_stats(half, 1e-3);
        assert_eq!(boundary, 0, "{label} half has {boundary} open edges (not closed)");
        assert_eq!(inconsistent, 0, "{label} half is non-manifold/inconsistent");
        // The concave L-shaped cap must be triangulated (at least 4 cap triangles besides side walls).
        assert!(half.triangle_count() >= 16, "{label} half lacks triangulated cap triangles: {}", half.triangle_count());
    }

    // General concave fracture into multiple closed pieces conserves volume.
    let fractured = fracture_concave_mesh(&mesh, 4, 4321, 700.0);
    assert!(fractured.pieces.len() >= 2, "expected multiple concave pieces, got {}", fractured.pieces.len());
    let total: f64 = fractured.pieces.iter().map(|p| p.volume as f64).sum();
    assert!(
        (total - source_volume as f64).abs() / (source_volume as f64) < 0.02,
        "concave fracture volume error: {total} vs {source_volume}"
    );
    for (i, piece) in fractured.pieces.iter().enumerate() {
        assert_clean_mesh(&piece.mesh, &format!("concave-piece/{i}"));
        let (boundary, inconsistent) = welded_mesh_stats(&piece.mesh, 1e-3);
        assert_eq!(boundary, 0, "concave piece {i} has {boundary} open edges");
        assert_eq!(inconsistent, 0, "concave piece {i} is non-manifold/inconsistent");
        assert!(piece.mass > 7.0 * piece.volume);
    }
}
