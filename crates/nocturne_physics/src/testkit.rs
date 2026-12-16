//! Reusable scenarios for tests and the bench example (deterministic: all randomness from `nocturne_core::Rng`).

use crate::*;
use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, Obb, Rng, SurfaceKind};

/// 65x65 bumpy terrain (1 m cells) centred on the origin.
pub fn bumpy_terrain(amplitude: f32) -> Heightfield {
    let n = 65;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-32.0, 0.0, -32.0));
    for iz in 0..n {
        for ix in 0..n {
            let (x, z) = (ix as f32 * 0.35, iz as f32 * 0.31);
            hf.heights[iz * n + ix] = amplitude * ((x).sin() * (z * 1.3).cos() + 0.5 * (x * 2.1 + z).sin());
        }
    }
    hf
}

/// Walled 20x20 m arena on bumpy terrain. Returns the world.
pub fn arena_world() -> PhysicsWorld {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    w.set_heightfield(bumpy_terrain(0.25), SurfaceKind::Sand);
    for (c, h) in [
        (Vec3::new(10.25, 2.0, 0.0), Vec3::new(0.25, 4.0, 10.5)),
        (Vec3::new(-10.25, 2.0, 0.0), Vec3::new(0.25, 4.0, 10.5)),
        (Vec3::new(0.0, 2.0, 10.25), Vec3::new(10.5, 4.0, 0.25)),
        (Vec3::new(0.0, 2.0, -10.25), Vec3::new(10.5, 4.0, 0.25)),
    ] {
        w.add_static(Obb::axis_aligned(c, h), SurfaceKind::Concrete, 1);
    }
    w
}

/// Drop `n` mixed bodies (boxes, spheres, capsules) into the arena.
pub fn spawn_pile(w: &mut PhysicsWorld, n: usize, seed: u64) -> Vec<BodyHandle> {
    let mut rng = Rng::new(seed);
    let mut out = Vec::new();
    for i in 0..n {
        let pos = Vec3::new(rng.range(-8.5, 8.5), 1.5 + (i as f32) * 0.06 + rng.range(0.0, 1.0), rng.range(-8.5, 8.5));
        let rot = Quat::from_euler(glam::EulerRot::XYZ, rng.range(0.0, 6.28), rng.range(0.0, 6.28), rng.range(0.0, 6.28));
        let shape = match i % 3 {
            0 => Shape::Box { half: Vec3::new(rng.range(0.15, 0.45), rng.range(0.15, 0.45), rng.range(0.15, 0.45)) },
            1 => Shape::Sphere { radius: rng.range(0.15, 0.4) },
            _ => Shape::Capsule { radius: rng.range(0.15, 0.3), half_height: rng.range(0.2, 0.5) },
        };
        let mut d = BodyDesc::new(shape, pos).with_surface(if i % 2 == 0 { SurfaceKind::Wood } else { SurfaceKind::Metal });
        d.rot = rot;
        d.user = i as u64;
        out.push(w.add_body(d));
    }
    out
}

/// A flat field of `sleepers` resting boxes (asleep after settling) plus `awake` bodies dropped on top.
pub fn sleeping_field(sleepers: usize, awake: usize, seed: u64) -> (PhysicsWorld, Vec<BodyHandle>) {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let mut hf = Heightfield::new_flat(129, 129, 1.0, Vec3::new(-64.0, 0.0, -64.0));
    for v in hf.heights.iter_mut() {
        *v = 0.0;
    }
    w.set_heightfield(hf, SurfaceKind::Sand);
    let side = (sleepers as f32).sqrt().ceil() as usize;
    for i in 0..sleepers {
        let (x, z) = ((i % side) as f32 * 1.6 - side as f32 * 0.8, (i / side) as f32 * 1.6 - side as f32 * 0.8);
        let mut d = BodyDesc::new(Shape::Box { half: Vec3::splat(0.4) }, Vec3::new(x, 0.4 + (i % 3) as f32 * 0.8, z));
        d.restitution = 0.0;
        w.add_body(d);
    }
    // settle until the sleepers are asleep
    for _ in 0..240 {
        w.step(nocturne_core::SIM_DT);
    }
    let mut rng = Rng::new(seed);
    let mut hs = Vec::new();
    for _ in 0..awake {
        let pos = Vec3::new(rng.range(-20.0, 20.0), rng.range(3.0, 8.0), rng.range(-20.0, 20.0));
        let mut d = BodyDesc::new(Shape::Sphere { radius: 0.3 }, pos);
        d.restitution = 0.3;
        hs.push(w.add_body(d));
    }
    (w, hs)
}

/// FNV-1a style hash of all body poses (bit patterns) + sleep flags, in handle order.
pub fn state_hash(w: &PhysicsWorld) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u32| {
        h ^= v as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    };
    for (_, b) in w.bodies() {
        for f in [b.pos.x, b.pos.y, b.pos.z, b.rot.x, b.rot.y, b.rot.z, b.rot.w, b.linvel.x, b.linvel.y, b.linvel.z] {
            mix(f.to_bits());
        }
        mix(b.sleeping as u32);
    }
    h
}
