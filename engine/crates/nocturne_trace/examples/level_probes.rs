//! Measure probe tracing on the real procedural level: scene build time, rays per second, share of valid probes.
use glam::{UVec3, Vec3};
use nocturne_procgen::{generate_level, LevelGenParams};
use nocturne_trace::probes::{trace_probes, ProbeGrid, TraceSettings, DIRS};
use nocturne_trace::{Instance, MeshBvh, Scene};
use std::time::Instant;

fn main() {
    let level = generate_level(&LevelGenParams::fast());
    let t = Instant::now();
    let meshes: Vec<MeshBvh> = level.meshes.iter().map(|m| MeshBvh::build(&m.mesh.positions, &m.mesh.indices)).collect();
    let mesh_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut inst = Vec::new();
    for s in &level.statics {
        inst.push(Instance { mesh: s.mesh as u32, world_from_local: s.transform.matrix(), tag: s.material as u32 });
    }
    for b in &level.scatter {
        for tr in &b.transforms {
            inst.push(Instance { mesh: b.mesh as u32, world_from_local: tr.matrix(), tag: b.material as u32 });
        }
    }
    let t = Instant::now();
    let scene = Scene::build(meshes, &inst);
    let scene_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (mn, mx) = scene.bounds();
    let c = level.player_spawn.transform_point(Vec3::ZERO);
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
