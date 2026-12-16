//! Rays per second on one thread: a 200,000-triangle mesh, then 2,000 instances of a 2,000-triangle mesh.
use glam::{Mat4, Quat, Vec3};
use nocturne_core::Rng;
use nocturne_trace::{Instance, MeshBvh, Scene};
use std::time::Instant;

fn blob(tris: usize, seed: u64) -> (Vec<[f32; 3]>, Vec<u32>) {
    // A bumpy sphere: connected surface, like real meshes (random soup would flatter the tree less).
    let n = ((tris / 2) as f32).sqrt() as usize;
    let mut r = Rng::new(seed);
    let bump: Vec<f32> = (0..64).map(|_| r.range(0.0, 6.283)).collect();
    let (mut p, mut idx) = (Vec::new(), Vec::new());
    for j in 0..=n {
        for i in 0..=n {
            let (u, v) = (i as f32 / n as f32 * 6.2832, j as f32 / n as f32 * 3.1416);
            let rad = 1.0 + 0.08 * (7.0 * u + bump[3]).sin() * (9.0 * v + bump[9]).sin() + 0.02 * (31.0 * u).sin() * (27.0 * v).cos();
            p.push([rad * v.sin() * u.cos(), rad * v.cos(), rad * v.sin() * u.sin()]);
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = (j * (n + 1) + i) as u32;
            let b = a + n as u32 + 1;
            idx.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    (p, idx)
}

fn main() {
    let (p, idx) = blob(200_000, 1);
    let t = Instant::now();
    let bvh = MeshBvh::build(&p, &idx);
    let build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut r = Rng::new(2);
    let rays: Vec<(Vec3, Vec3)> = (0..400_000).map(|_| { let o = r.unit_sphere() * 4.0; (o, (r.in_sphere() * 1.2 - o).normalize()) }).collect();
    let t = Instant::now();
    let mut hits = 0u32;
    for (o, d) in &rays {
        hits += bvh.intersect(*o, *d, 0.0, 100.0).is_some() as u32;
    }
    let mesh_mrays = rays.len() as f64 / t.elapsed().as_secs_f64() / 1e6;

    let (p2, i2) = blob(2_000, 3);
    let inst: Vec<Instance> = (0..2000).map(|k| Instance {
        mesh: 0,
        world_from_local: Mat4::from_scale_rotation_translation(Vec3::splat(r.range(0.5, 3.0)), Quat::from_rotation_y(r.range(0.0, 6.28)), Vec3::new(r.range(-150.0, 150.0), r.range(0.0, 8.0), r.range(-150.0, 150.0))),
        tag: k,
    }).collect();
    let t = Instant::now();
    let scene = Scene::build(vec![MeshBvh::build(&p2, &i2)], &inst);
    let scene_build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let rays: Vec<(Vec3, Vec3)> = (0..400_000).map(|_| (Vec3::new(r.range(-150.0, 150.0), r.range(0.5, 6.0), r.range(-150.0, 150.0)), r.unit_sphere())).collect();
    let t = Instant::now();
    let mut shits = 0u32;
    for (o, d) in &rays {
        shits += scene.intersect(*o, *d, 0.0, 400.0).is_some() as u32;
    }
    let scene_mrays = rays.len() as f64 / t.elapsed().as_secs_f64() / 1e6;
    println!(
        "{{\"mesh_triangles\":{},\"mesh_build_ms\":{:.1},\"mesh_mrays_per_s\":{:.2},\"mesh_hit_rate\":{:.2},\"scene_instances\":{},\"scene_triangles\":{},\"scene_build_ms\":{:.1},\"scene_mrays_per_s\":{:.2},\"scene_hit_rate\":{:.2}}}",
        bvh.triangle_count(), build_ms, mesh_mrays, hits as f64 / 400_000.0, scene.instance_count(), scene.triangle_count(), scene_build_ms, scene_mrays, shits as f64 / 400_000.0
    );
}
