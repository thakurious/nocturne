#![allow(dead_code)]
//! Synthetic worlds shared by the integration tests.
use glam::{Quat, Vec3};
use nocturne_ai::nav::{NavGrid, NavParams};
use nocturne_core::{Heightfield, Obb, Rng};

pub fn flat(size_m: usize) -> Heightfield {
    let n = size_m + 1;
    Heightfield::new_flat(n, n, 1.0, Vec3::new(-(size_m as f32) / 2.0, 0.0, -(size_m as f32) / 2.0))
}

/// Axis-aligned wall box: from (x0,z0) to (x1,z1) footprint, `h` tall, standing on y=0.
pub fn wall(x0: f32, z0: f32, x1: f32, z1: f32, h: f32) -> Obb {
    Obb::axis_aligned(Vec3::new((x0 + x1) / 2.0, h / 2.0, (z0 + z1) / 2.0), Vec3::new((x1 - x0) / 2.0, h / 2.0, (z1 - z0) / 2.0))
}

pub fn params(radius: f32, extra: &[f32]) -> NavParams {
    NavParams { agent_radius: radius, extra_component_radii: extra.to_vec(), ..NavParams::default() }
}

/// A serpentine "maze of containers": horizontal walls with alternating gaps at the ends.
pub fn maze_obstacles() -> Vec<Obb> {
    let mut v = Vec::new();
    for (k, z) in [-18.0f32, -9.0, 0.0, 9.0, 18.0].iter().enumerate() {
        if k % 2 == 0 {
            v.push(wall(-30.0, z - 0.5, 22.0, z + 0.5, 3.0)); // gap on the +x side
        } else {
            v.push(wall(-22.0, z - 0.5, 30.0, z + 0.5, 3.0)); // gap on the -x side
        }
    }
    v
}

/// ~1M-cell world: a basin with a rim, 300 random boxes (some rotated) in the middle.
pub fn big_world() -> (Heightfield, Vec<Obb>) {
    let n = 513;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-256.0, 0.0, -256.0));
    for iz in 0..n {
        for ix in 0..n {
            let x = ix as f32 - 256.0;
            let z = iz as f32 - 256.0;
            let r = (x * x + z * z).sqrt();
            let rim = ((r - 200.0) / 20.0).max(0.0);
            hf.heights[iz * n + ix] = rim * rim * 6.0 + (x * 0.05).sin() * (z * 0.05).cos() * 0.8;
        }
    }
    let mut rng = Rng::new(7);
    let mut obs = Vec::new();
    for _ in 0..300 {
        let c = Vec3::new(rng.range(-170.0, 170.0), 0.0, rng.range(-170.0, 170.0));
        let half = Vec3::new(rng.range(1.0, 5.0), rng.range(1.0, 2.5), rng.range(1.0, 5.0));
        let y = hf.height_at(c.x, c.z) + half.y * 0.9;
        obs.push(Obb::new(Vec3::new(c.x, y, c.z), half, Quat::from_rotation_y(rng.range(0.0, 3.14))));
    }
    (hf, obs)
}

pub fn build(hf: &Heightfield, obs: &[Obb], p: &NavParams) -> NavGrid {
    NavGrid::build(hf, obs, p)
}
