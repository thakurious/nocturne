use glam::Vec3;
use nocturne_cloth::archetypes::{ArchetypeGarment, GarmentKind};
use nocturne_cloth::model::measure_cloth;
use nocturne_cloth::world::{ClothBackend, ClothHandle, ClothWorld};
use nocturne_cloth::wind::WindField;

const FRAMES: u32 = 180;
const DT: f32 = 1.0 / 60.0;

fn test_wind() -> WindField {
    WindField::new(Vec3::new(-2.5, 0.12, -2.0), 0.45, 1.25, 1.0, 0.3)
}

fn build_world(
    backend: ClothBackend,
) -> (ClothWorld, Vec<ArchetypeGarment>, Vec<ClothHandle>, Option<nocturne_render::Gpu>) {
    let wind = test_wind();
    let gpu = if backend == ClothBackend::NeDoHero {
        Some(nocturne_render::create_device(None).expect("create GPU device"))
    } else {
        None
    };
    let mut world = match &gpu {
        Some(g) => ClothWorld::with_gpu(wind, &g.device, &g.queue),
        None => ClothWorld::new(wind),
    };
    let kinds = [
        GarmentKind::Cape,
        GarmentKind::Banner,
        GarmentKind::Flag,
        GarmentKind::Tunic,
    ];
    let mut garments = Vec::new();
    let mut handles = Vec::new();
    for k in kinds {
        let g = ArchetypeGarment::build(k).expect("build archetype");
        let h = g.add_to_world(&mut world, backend).expect("add garment");
        garments.push(g);
        handles.push(h);
    }
    (world, garments, handles, gpu)
}

#[test]
fn xpbd_fast_180_frames_all_archetypes_stable_and_fold_rich() {
    let (mut world, garments, handles, _) = build_world(ClothBackend::XpbdFast);
    // W6-1a raw XPBD baseline (60 iterations, 180 frames) per archetype:
    // (fold_angle_mean_deg, fold_angle_p95_deg)
    let raw_xpbd_baseline = [(4.0f32, 13.9f32), (7.9, 19.7), (0.7, 2.3), (7.5, 23.2)];
    let mut worst_min = vec![f32::INFINITY; 4];
    let mut worst_max = vec![0.0f32; 4];
    let mut worst_pen = vec![0.0f32; 4];
    for f in 1..=FRAMES {
        let t = f as f32 * DT;
        for (g, &h) in garments.iter().zip(&handles) {
            g.apply_control(&mut world, h, t).expect("apply control");
        }
        world.step(DT).expect("step world");
        for (i, &h) in handles.iter().enumerate() {
            let pos = world.positions(h).expect("positions");
            assert!(
                pos.iter().all(|p| p.is_finite()),
                "NaN/Inf in {} at frame {f}",
                garments[i].name
            );
            let m = measure_cloth(world.model(h).expect("model"), pos);
            worst_min[i] = worst_min[i].min(m.min_edge_ratio);
            worst_max[i] = worst_max[i].max(m.max_edge_ratio);
            let ctrl = garments[i].control_at(t);
            for p in pos {
                for c in &ctrl.colliders {
                    let (sdf, _) = c.sdf_and_normal(*p);
                    let pen_mm = (-sdf).max(0.0) * 1000.0;
                    worst_pen[i] = worst_pen[i].max(pen_mm);
                }
            }
            assert!(
                worst_pen[i] < 1e-4,
                "{} body penetration {:.4} mm at frame {f}",
                garments[i].name,
                worst_pen[i]
            );
            assert!(
                worst_min[i] >= 0.88 && worst_max[i] <= 1.12,
                "{} edge stretch out of [0.88,1.12]: [{:.3},{:.3}] at frame {f}",
                garments[i].name,
                worst_min[i],
                worst_max[i]
            );
        }
    }
    for (i, &h) in handles.iter().enumerate() {
        let m = measure_cloth(
            world.model(h).expect("model"),
            world.positions(h).expect("positions"),
        );
        let (base_mean, base_p95) = raw_xpbd_baseline[i];
        println!(
            "XpbdFast {:12} worst_edge=[{:.3},{:.3}] fold_mean={:.1} (raw XPBD {:.1}) p95={:.1} (raw {:.1}) folds={} pen={:.4}mm",
            garments[i].name,
            worst_min[i],
            worst_max[i],
            m.fold_angle_mean_deg,
            base_mean,
            m.fold_angle_p95_deg,
            base_p95,
            m.fold_count,
            worst_pen[i]
        );
        assert!(
            m.fold_angle_mean_deg > base_mean * 1.1,
            "{} XpbdFast mean fold angle {:.2} not visibly above W6-1a raw XPBD {:.2}",
            garments[i].name,
            m.fold_angle_mean_deg,
            base_mean
        );
        assert!(
            m.fold_angle_p95_deg > base_p95 * 1.1,
            "{} XpbdFast p95 fold angle {:.2} not visibly above W6-1a raw XPBD {:.2}",
            garments[i].name,
            m.fold_angle_p95_deg,
            base_p95
        );
    }
}

#[test]
fn nedo_hero_180_frames_batched_all_archetypes_stable() {
    let (mut world, garments, handles, gpu) = build_world(ClothBackend::NeDoHero);
    let mut worst_min = vec![f32::INFINITY; 4];
    let mut worst_max = vec![0.0f32; 4];
    let mut worst_pen = vec![0.0f32; 4];
    for f in 1..=FRAMES {
        let t = f as f32 * DT;
        for (g, &h) in garments.iter().zip(&handles) {
            g.apply_control(&mut world, h, t).expect("apply control");
        }
        world.step(DT).expect("step world");
        let stats = world.batch_stats().expect("GPU batch stats");
        assert_eq!(stats.submits, 1, "NeDoHero frame must use exactly one submit");
        assert_eq!(stats.readbacks, 1, "one frame-end readback only");
        assert_eq!(stats.readbacks_between_iterations, 0);
        assert_eq!(stats.passes_per_iteration, 8);
        assert_eq!(stats.iterations, 8);
        for (i, &h) in handles.iter().enumerate() {
            let pos = world.positions(h).expect("positions");
            assert!(
                pos.iter().all(|p| p.is_finite()),
                "NaN/Inf in {} at frame {f}",
                garments[i].name
            );
            let m = measure_cloth(world.model(h).expect("model"), pos);
            worst_min[i] = worst_min[i].min(m.min_edge_ratio);
            worst_max[i] = worst_max[i].max(m.max_edge_ratio);
            let ctrl = garments[i].control_at(t);
            for p in pos {
                for c in &ctrl.colliders {
                    let (sdf, _) = c.sdf_and_normal(*p);
                    let pen_mm = (-sdf).max(0.0) * 1000.0;
                    worst_pen[i] = worst_pen[i].max(pen_mm);
                }
            }
            assert!(
                worst_pen[i] < 1e-4,
                "{} body penetration {:.4} mm at frame {f}",
                garments[i].name,
                worst_pen[i]
            );
            assert!(
                worst_min[i] >= 0.88 && worst_max[i] <= 1.12,
                "{} edge stretch out of [0.88,1.12]: [{:.3},{:.3}] at frame {f}",
                garments[i].name,
                worst_min[i],
                worst_max[i]
            );
        }
    }
    for (i, &h) in handles.iter().enumerate() {
        let m = measure_cloth(
            world.model(h).expect("model"),
            world.positions(h).expect("positions"),
        );
        println!(
            "NeDoHero {:12} worst_edge=[{:.3},{:.3}] fold_mean={:.1} p95={:.1} folds={} pen={:.4}mm",
            garments[i].name,
            worst_min[i],
            worst_max[i],
            m.fold_angle_mean_deg,
            m.fold_angle_p95_deg,
            m.fold_count,
            worst_pen[i]
        );
    }
    let gpu = gpu.expect("gpu");
    assert_eq!(gpu.errors(), 0, "wgpu validation errors");
}

#[test]
fn nedo_hero_four_packed_garments_one_submit_zero_readback() {
    let (mut world, garments, handles, gpu) = build_world(ClothBackend::NeDoHero);
    let rest: Vec<Vec<Vec3>> = handles
        .iter()
        .map(|&h| world.positions(h).expect("positions").to_vec())
        .collect();
    let t = DT;
    for (g, &h) in garments.iter().zip(&handles) {
        g.apply_control(&mut world, h, t).expect("control");
    }
    world.step(DT).expect("step");
    let stats = world.batch_stats().expect("stats");
    assert_eq!(stats.garments, 4);
    assert_eq!(stats.vertices, 1992);
    assert_eq!(stats.submits, 1, "all 4 packed garments in one submit");
    assert_eq!(stats.readbacks, 1, "only end-of-frame readback");
    assert_eq!(stats.readbacks_between_iterations, 0);
    assert_eq!(stats.passes_per_iteration, 8, "fused energy + 7 NN passes per iteration");
    assert_eq!(stats.iterations, 8);
    assert_eq!(stats.passes, 1 + 8 * 8 + 4, "predict + iters*8 + clear/clamp/clear/finish");
    let mut moved = [false; 4];
    for (i, &h) in handles.iter().enumerate() {
        let pos = world.positions(h).expect("positions");
        assert_eq!(pos.len(), world.model(h).unwrap().rest.len());
        assert!(pos.iter().all(|p| p.is_finite()));
        moved[i] = pos
            .iter()
            .zip(&rest[i])
            .any(|(a, b)| (*a - *b).length() > 1e-7);
    }
    assert!(moved.iter().all(|&m| m), "all 4 garments stepped: {moved:?}");
    let gpu = gpu.expect("gpu");
    assert_eq!(gpu.errors(), 0);
}
