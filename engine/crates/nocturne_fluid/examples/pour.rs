mod common;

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
            min: Vec3::new(0.275, 0.0, 0.075),
            max: Vec3::new(0.725, 0.03, 0.425),
        },
        Collider::Box {
            min: Vec3::new(0.275, 0.03, 0.075),
            max: Vec3::new(0.30, 0.30, 0.425),
        },
        Collider::Box {
            min: Vec3::new(0.70, 0.03, 0.075),
            max: Vec3::new(0.725, 0.30, 0.425),
        },
        Collider::Box {
            min: Vec3::new(0.30, 0.03, 0.075),
            max: Vec3::new(0.70, 0.30, 0.10),
        },
        Collider::Box {
            min: Vec3::new(0.30, 0.03, 0.40),
            max: Vec3::new(0.70, 0.30, 0.425),
        },
    ];
    for c in &colliders {
        world.add_collider(*c);
    }

    let view = common::View {
        x_min: -0.11,
        x_max: 1.11,
        y_min: -0.03,
        y_max: 0.58,
    };
    let dir = common::captures_dir();
    let outline = [230, 138, 48];
    let source_color = [60, 190, 220];
    let tank = [66, 78, 92];
    let total_steps = 360u32;
    let mut image = 0usize;
    let dt = 1.0 / 60.0;
    let half = 0.032f32;
    let half_h = 0.013f32;

    let source_center = |t: f32| -> (Vec3, Vec3) {
        let omega = std::f32::consts::TAU * 0.5;
        let cx = 0.5 + 0.10 * (omega * t).sin();
        let vx = 0.10 * omega * (omega * t).cos();
        (Vec3::new(cx, 0.555, 0.25), Vec3::new(vx, -1.4, 0.0))
    };

    let mut render = |world: &FluidWorld, t: f32| {
        let mut canvas = common::Canvas::new(800, 400, [12, 15, 20]);
        canvas.line_world(&view, (0.0, 0.0), (1.0, 0.0), tank);
        canvas.line_world(&view, (0.0, 0.0), (0.0, view.y_max), tank);
        canvas.line_world(&view, (1.0, 0.0), (1.0, view.y_max), tank);
        for c in &colliders {
            canvas.outline_collider(&view, c, outline);
        }
        let (sc, _) = source_center(t);
        canvas.outline_box(
            &view,
            sc - Vec3::new(half, half_h, half),
            sc + Vec3::new(half, half_h, half),
            source_color,
        );
        canvas.draw_particles(&view, world.positions(), world.velocities(), 4.0, 2.0);
        let path = dir.join(format!("pour_{image:02}.png"));
        canvas.save_png(&path);
        image += 1;
    };

    render(&world, 0.0);
    for step in 1..=total_steps {
        let t = (step - 1) as f32 * dt;
        let (center, velocity) = source_center(t);
        let extent = Vec3::new(half, half_h, half);
        world.spawn_box(center - extent, center + extent, velocity);
        world.step(dt);
        if step % 15 == 0 {
            render(&world, step as f32 * dt);
        }
    }
    let s = world.stats();
    println!(
        "pour: {} images, {} particles, max_speed {:.3}, max_density {:.1}",
        image, s.particles, s.max_speed, s.max_density
    );
}
