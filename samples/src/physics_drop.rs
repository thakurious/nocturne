//! physics_drop: drop 20 boxes onto a static floor, step 300 fixed ticks at 60 Hz, report final heights.

use glam::Vec3;
use nocturne_core::{Obb, SurfaceKind, SIM_DT};
use nocturne_physics::{BodyDesc, PhysicsWorld, Shape};

pub struct PhysicsDropResult {
    pub heights: Vec<f32>,
    pub ticks: u32,
    pub bodies: u32,
    pub awake: u32,
}

/// Build the world, simulate 5 seconds of fixed 60 Hz steps, and return each box's final centre height.
pub fn run() -> Result<PhysicsDropResult, String> {
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    // Top surface at y = 0 so a box with half-extent 0.25 rests with its centre at y = 0.25.
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0)),
        SurfaceKind::Concrete,
        0,
    );

    let mut handles = Vec::new();
    for row in 0..4 {
        for col in 0..5 {
            let i = row * 5 + col;
            let x = (col as f32 - 2.0) * 0.8;
            let z = (row as f32 - 1.5) * 0.8;
            let y = 0.5 + 0.15 * i as f32;
            let desc = BodyDesc::new(Shape::Box { half: Vec3::splat(0.25) }, Vec3::new(x, y, z))
                .with_surface(SurfaceKind::Wood);
            handles.push(world.add_body(desc));
        }
    }

    let ticks = 300u32;
    for _ in 0..ticks {
        world.step(SIM_DT);
    }

    let mut heights = Vec::with_capacity(handles.len());
    for h in &handles {
        let b = world.body(*h).ok_or_else(|| format!("body {h:?} disappeared"))?;
        if !b.pos.is_finite() {
            return Err(format!("non-finite position on body {h:?}: {:?}", b.pos));
        }
        heights.push(b.pos.y);
    }
    let stats = world.stats();
    Ok(PhysicsDropResult { heights, ticks, bodies: stats.bodies as u32, awake: stats.awake as u32 })
}

impl PhysicsDropResult {
    pub fn to_json(&self) -> String {
        let heights: Vec<String> = self.heights.iter().map(|h| format!("{h:.4}")).collect();
        let min = self.heights.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = self.heights.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        format!(
            "{{\"sample\":\"physics_drop\",\"ticks\":{},\"bodies\":{},\"awake\":{},\"final_heights\":[{}],\"min_height\":{:.4},\"max_height\":{:.4}}}",
            self.ticks,
            self.bodies,
            self.awake,
            heights.join(","),
            min,
            max
        )
    }
}
