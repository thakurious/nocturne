mod common;

use std::fs;

use glam::{UVec3, Vec3};
use nocturne_fluid::{Collider, FluidConfig, FluidWorld};

fn main() {
    let cfg = FluidConfig {
        origin: Vec3::ZERO,
        cell: 0.025,
        dims: UVec3::new(40, 40, 20),
        ..Default::default()
    };
    let mut world = FluidWorld::new(cfg).expect("valid tank configuration");
    let colliders = vec![
        Collider::Box {
            min: Vec3::new(0.40, 0.0, 0.15),
            max: Vec3::new(0.55, 0.12, 0.35),
        },
        Collider::Sphere {
            center: Vec3::new(0.75, 0.15, 0.25),
            radius: 0.1,
            velocity: Vec3::ZERO,
        },
    ];
    for c in &colliders {
        world.add_collider(*c);
    }
    let spawned = world.spawn_box(Vec3::ZERO, Vec3::new(0.25, 0.4, 0.5), Vec3::ZERO);
    println!("dam_break: spawned {spawned} particles");

    let view = common::View {
        x_min: -0.04,
        x_max: 1.04,
        y_min: -0.03,
        y_max: 0.51,
    };
    let dir = common::captures_dir();
    let outline = [230, 138, 48];
    let tank = [66, 78, 92];
    let mut entries: Vec<String> = Vec::new();
    let total_steps = 240u32;
    let mut image = 0usize;

    let mut render = |world: &FluidWorld, time: f32| {
        let mut canvas = common::Canvas::new(800, 400, [12, 15, 20]);
        canvas.line_world(&view, (0.0, 0.0), (1.0, 0.0), tank);
        canvas.line_world(&view, (0.0, 0.0), (0.0, view.y_max), tank);
        canvas.line_world(&view, (1.0, 0.0), (1.0, view.y_max), tank);
        for c in &colliders {
            canvas.outline_collider(&view, c, outline);
        }
        canvas.draw_particles(&view, world.positions(), world.velocities(), 4.5, 2.2);
        let path = dir.join(format!("dam_break_{image:02}.png"));
        canvas.save_png(&path);
        entries.push(common::stats_json_entry(image, time, &world.stats()));
        image += 1;
    };

    render(&world, 0.0);
    for step in 1..=total_steps {
        world.step(1.0 / 60.0);
        if step % 15 == 0 {
            let time = step as f32 / 60.0;
            render(&world, time);
        }
    }
    let json = format!("[\n{}\n]\n", entries.join(",\n"));
    fs::write(dir.join("stats.json"), json).expect("write stats.json");
    let s = world.stats();
    println!(
        "dam_break: {} images, {} particles, max_speed {:.3}, max_density {:.1}",
        image, s.particles, s.max_speed, s.max_density
    );
}
