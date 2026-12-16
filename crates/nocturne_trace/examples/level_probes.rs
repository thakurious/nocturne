//! Measure probe tracing on a generic procedural scene (terrain chunks + box structures):
//! scene build time, rays per second, share of valid probes.
use glam::{Mat4, UVec3, Vec2, Vec3};
use nocturne_procgen::meshkit::bevel_box;
use nocturne_procgen::terrain::{build_chunks, generate_terrain, FlatPad, TerrainParams};
use nocturne_trace::probes::{trace_probes, ProbeGrid, TraceSettings, DIRS};
use nocturne_trace::{Instance, MeshBvh, Scene};
use std::time::Instant;

fn main() {
    let params = TerrainParams {
        seed: 2026,
        samples: 129,
        cell: 4.0,
        erosion_droplets: 6_000,
        pads: vec![FlatPad { center: Vec2::ZERO, radius: 16.0, falloff: 12.0, height: Some(8.0) }],
        playable_radius: 190.0,
        rim_height: 32.0,
    };
    let terrain = generate_terrain(&params);
    let chunks = build_chunks(&terrain, 64, &params.pads);

    let t = Instant::now();
    let mut meshes: Vec<MeshBvh> = chunks.iter().map(|c| MeshBvh::build(&c.mesh.positions, &c.mesh.indices)).collect();
    let box_mesh = bevel_box(Vec3::new(2.0, 1.5, 2.0), 0.08, 2);
    let box_idx = meshes.len() as u32;
    meshes.push(MeshBvh::build(&box_mesh.positions, &box_mesh.indices));
    let mesh_ms = t.elapsed().as_secs_f64() * 1000.0;

    let mut inst = Vec::new();
    for (i, c) in chunks.iter().enumerate() {
        inst.push(Instance { mesh: i as u32, world_from_local: Mat4::IDENTITY, tag: 0 });
        let _ = c;
    }
    for (i, &(x, z)) in [(0.0f32, 0.0f32), (10.0, 4.0), (-9.0, 7.0), (6.0, -12.0), (-12.0, -6.0), (16.0, 14.0), (-16.0, 16.0), (4.0, 18.0), (-4.0, -18.0), (20.0, -4.0), (-20.0, -10.0), (12.0, -20.0)].iter().enumerate() {
        let y = terrain.heightfield.height_at(x, z) + 1.5;
        let xf = Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_rotation_y(i as f32 * 0.55);
        inst.push(Instance { mesh: box_idx, world_from_local: xf, tag: 1 });
    }

    let t = Instant::now();
    let scene = Scene::build(meshes, &inst);
    let scene_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (mn, mx) = scene.bounds();
    let c = Vec3::new(0.0, terrain.heightfield.height_at(0.0, 0.0) + 1.7, 0.0);
    for (name, spacing, dims) in [("near 2 m", 2.0f32, UVec3::new(64, 6, 64)), ("mid 6 m", 6.0, UVec3::new(64, 6, 64))] {
        let half = Vec3::new(dims.x as f32, 0.0, dims.z as f32) * spacing * 0.5;
        let grid = ProbeGrid { origin: Vec3::new(c.x, c.y - 1.0, c.z) - half, spacing: Vec3::new(spacing, spacing.min(3.0), spacing), dims };
        let t = Instant::now();
        let d = trace_probes(&scene, grid, &TraceSettings::default(), &|_| [0.5, 0.5, 0.5]);
        let s = t.elapsed().as_secs_f64();
        let valid = d.probes.iter().filter(|p| p.valid).count();
        let sky = d.texels.iter().filter(|t| t.is_sky()).count();
        let moved = d.probes.iter().enumerate().filter(|(i, p)| p.position != grid.rest_position(*i)).count();
        println!(
            "{{\"grid\":\"{name}\",\"probes\":{},\"rays\":{},\"seconds\":{:.2},\"mrays_per_s\":{:.2},\"valid\":{:.3},\"moved\":{:.3},\"sky\":{:.3},\"texel_mb\":{:.1},\"depth_mb\":{:.1}}}",
            d.probes.len(), d.texels.len(), s, d.texels.len() as f64 / s / 1e6, valid as f64 / d.probes.len() as f64, moved as f64 / d.probes.len() as f64,
            sky as f64 / d.texels.len() as f64, (d.texels.len() * 16) as f64 / 1e6, (d.depth_moments.len() * 8) as f64 / 1e6
        );
        let _ = DIRS;
    }
    println!("{{\"instances\":{},\"triangles\":{},\"mesh_bvh_ms\":{:.0},\"scene_bvh_ms\":{:.1},\"bounds_min\":[{:.0},{:.0},{:.0}],\"bounds_max\":[{:.0},{:.0},{:.0}]}}", scene.instance_count(), scene.triangle_count(), mesh_ms, scene_ms, mn.x, mn.y, mn.z, mx.x, mx.y, mx.z);
}
