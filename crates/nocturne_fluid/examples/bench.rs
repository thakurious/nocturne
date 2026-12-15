use std::io::Write;
use std::time::Instant;

use glam::{UVec3, Vec3};
use nocturne_fluid::{FluidConfig, FluidWorld};

fn setup_for_target(target: u32) -> (FluidConfig, u32) {
    let mut best: Option<(FluidConfig, u32, u32)> = None;
    for n in 8u32..=160 {
        let cell = 1.0 / n as f32;
        let nz = ((n as f32) * 0.5).round().max(1.0) as u32;
        let dx = (0.25 / (cell * 0.5)).floor() as u32;
        let dy = (0.4 / (cell * 0.5)).floor() as u32;
        let dz = ((nz as f32 * cell) / (cell * 0.5)).floor() as u32;
        let count = dx.saturating_mul(dy).saturating_mul(dz);
        let diff = count.abs_diff(target);
        if best.as_ref().map_or(true, |(_, _, best_diff)| diff < *best_diff) {
            let cfg = FluidConfig {
                origin: Vec3::ZERO,
                cell,
                dims: UVec3::new(n, n, nz),
                ..Default::default()
            };
            best = Some((cfg, count, diff));
        }
    }
    let (cfg, count, _) = best.expect("a grid size exists");
    (cfg, count)
}

fn main() {
    let targets = [5_000u32, 20_000, 50_000, 100_000];
    for target in targets {
        let (cfg, predicted) = setup_for_target(target);
        let dims = cfg.dims;
        let cell = cfg.cell;
        let mut world = FluidWorld::new(cfg).expect("valid bench configuration");
        let depth = dims.z as f32 * cell;
        let spawned = world.spawn_box(Vec3::ZERO, Vec3::new(0.25, 0.4, depth), Vec3::ZERO);
        debug_assert_eq!(spawned, predicted);
        let mut total_ms = 0.0f64;
        let mut worst_ms = 0.0f64;
        let steps = 120u32;
        let dt = 1.0 / 60.0;
        for _ in 0..steps {
            let t0 = Instant::now();
            world.step(dt);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            total_ms += ms;
            if ms > worst_ms {
                worst_ms = ms;
            }
        }
        let stats = world.stats();
        let mean_ms = total_ms / steps as f64;
        println!(
            "{{\"target_particles\": {}, \"particles\": {}, \"cell\": {:.6}, \"mean_ms\": {:.3}, \"worst_ms\": {:.3}, \"substeps\": {}}}",
            target, spawned, cell, mean_ms, worst_ms, stats.substeps
        );
        std::io::stdout().flush().ok();
    }
}
