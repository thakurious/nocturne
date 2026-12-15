#![allow(dead_code)]
use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, SurfaceKind, SIM_DT};
use nocturne_physics::*;

pub fn flat_world(size: usize, h: f32) -> PhysicsWorld {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let half = (size - 1) as f32 * 0.5;
    let mut hf = Heightfield::new_flat(size, size, 1.0, Vec3::new(-half, 0.0, -half));
    for v in hf.heights.iter_mut() {
        *v = h;
    }
    w.set_heightfield(hf, SurfaceKind::Concrete);
    w
}

pub fn run(w: &mut PhysicsWorld, seconds: f32) {
    let n = (seconds / SIM_DT).round() as usize;
    for _ in 0..n {
        w.step(SIM_DT);
    }
}

pub fn boxd(half: f32, pos: Vec3) -> BodyDesc {
    let mut d = BodyDesc::new(Shape::Box { half: Vec3::splat(half) }, pos);
    d.friction = 0.6;
    d.restitution = 0.0;
    d.density = 500.0;
    d
}
pub fn q_x(a: f32) -> Quat {
    Quat::from_rotation_x(a)
}
