use std::sync::OnceLock;

use glam::{UVec3, Vec3};
use nocturne_fluid::{Collider, FluidConfig, FluidWorld};

fn tank_config(threads: Option<usize>) -> FluidConfig {
    FluidConfig {
        origin: Vec3::ZERO,
        cell: 0.025,
        dims: UVec3::new(40, 40, 20),
        threads,
        ..Default::default()
    }
}

fn spawn_dam_break(world: &mut FluidWorld) -> u32 {
    world.spawn_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.25, 0.4, 0.5), Vec3::ZERO)
}

fn assert_finite(world: &FluidWorld, label: &str) {
    for (i, p) in world.positions().iter().enumerate() {
        assert!(p.is_finite(), "{label}: position {i} is not finite: {p:?}");
    }
    for (i, v) in world.velocities().iter().enumerate() {
        assert!(v.is_finite(), "{label}: velocity {i} is not finite: {v:?}");
    }
}

fn front_x(world: &FluidWorld, cell: f32) -> f32 {
    let limit = 2.0 * cell;
    let mut front = 0.0f32;
    for p in world.positions() {
        if p.y <= limit && p.x > front {
            front = p.x;
        }
    }
    front
}

struct DamBreakData {
    initial_particles: u32,
    initial_mass: f32,
    counts: Vec<u32>,
    masses: Vec<f32>,
    energies: Vec<f64>,
    fronts: Vec<f32>,
}

static DAM_BREAK: OnceLock<DamBreakData> = OnceLock::new();

fn dam_break_data() -> &'static DamBreakData {
    DAM_BREAK.get_or_init(|| {
        let mut world = FluidWorld::new(tank_config(None)).expect("valid tank config");
        let spawned = spawn_dam_break(&mut world);
        assert!(spawned > 20_000, "dam break spawned only {spawned} particles");
        let s0 = world.stats();
        let mut counts = Vec::with_capacity(601);
        let mut masses = Vec::with_capacity(601);
        let mut energies = Vec::with_capacity(601);
        let mut fronts = Vec::with_capacity(601);
        counts.push(s0.particles);
        masses.push(s0.total_mass);
        energies.push((s0.kinetic_energy + s0.potential_energy) as f64);
        fronts.push(front_x(&world, 0.025));
        for step in 0..600 {
            world.step(1.0 / 60.0);
            assert_finite(&world, &format!("dam break step {}", step + 1));
            let s = world.stats();
            counts.push(s.particles);
            masses.push(s.total_mass);
            energies.push((s.kinetic_energy + s.potential_energy) as f64);
            fronts.push(front_x(&world, 0.025));
        }
        let last_stats = world.stats();
        eprintln!(
            "dam_break: particles={} steps=600 substeps={} last_step_ms={:.2} max_speed={:.3} max_density={:.1}",
            spawned, last_stats.substeps, last_stats.step_ms, last_stats.max_speed, last_stats.max_density
        );
        DamBreakData {
            initial_particles: spawned,
            initial_mass: s0.total_mass,
            counts,
            masses,
            energies,
            fronts,
        }
    })
}

fn crossing_time(fronts: &[f32], x: f32, dt: f32) -> Option<f32> {
    for i in 1..fronts.len() {
        if fronts[i - 1] < x && fronts[i] >= x {
            let frac = (x - fronts[i - 1]) / (fronts[i] - fronts[i - 1]);
            return Some(((i - 1) as f32 + frac) * dt);
        }
    }
    None
}

#[test]
fn criterion_01_mass_constant() {
    let d = dam_break_data();
    assert!(d.initial_particles > 0);
    for (step, (&count, &mass)) in d.counts.iter().zip(d.masses.iter()).enumerate() {
        assert_eq!(count, d.initial_particles, "particle count changed at step {step}");
        assert_eq!(
            mass.to_bits(),
            d.initial_mass.to_bits(),
            "total mass changed at step {step}: {mass} vs {}",
            d.initial_mass
        );
    }
}

#[test]
fn criterion_02_free_fall() {
    let cfg = FluidConfig {
        origin: Vec3::ZERO,
        cell: 0.05,
        dims: UVec3::new(60, 60, 60),
        ..Default::default()
    };
    let mut world = FluidWorld::new(cfg).expect("large domain config");
    let added = world.spawn_box(
        Vec3::new(1.4, 1.4, 1.4),
        Vec3::new(1.6, 1.6, 1.6),
        Vec3::ZERO,
    );
    assert!(added > 0);
    let com = |w: &FluidWorld| {
        let mut s = Vec3::ZERO;
        for p in w.positions() {
            s += *p;
        }
        s / w.positions().len() as f32
    };
    let com0 = com(&world);
    let t = 0.25f32;
    for _ in 0..15 {
        world.step(1.0 / 60.0);
        assert_finite(&world, "free fall");
    }
    let com1 = com(&world);
    let g = 9.81f32;
    let expected = 0.5 * g * t * t;
    let fallen = com0.y - com1.y;
    let rel_err = (fallen - expected).abs() / expected;
    eprintln!("free_fall: fallen={fallen:.5} expected={expected:.5} rel_err={rel_err:.5}");
    assert!(rel_err < 0.02, "fall {fallen} vs expected {expected} ({rel_err})");
    let s = world.stats();
    let mut p_h = Vec3::ZERO;
    for v in world.velocities() {
        p_h += *v;
    }
    p_h *= world.stats().total_mass / world.positions().len() as f32;
    let horiz = (p_h.x * p_h.x + p_h.z * p_h.z).sqrt();
    let bound = 1.0e-4 * s.total_mass * g * t;
    eprintln!("free_fall: horizontal_momentum={horiz:.6e} bound={bound:.6e}");
    assert!(
        horiz < bound,
        "horizontal momentum {horiz} exceeds {bound}"
    );
}

#[test]
fn criterion_03_rest() {
    let mut world = FluidWorld::new(tank_config(None)).expect("tank config");
    let added = world.spawn_box(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.25, 0.5),
        Vec3::ZERO,
    );
    assert!(added > 20_000);
    let t0 = std::time::Instant::now();
    for step in 0..300 {
        world.step(1.0 / 60.0);
        if step % 60 == 59 {
            assert_finite(&world, "rest");
        }
    }
    let elapsed = t0.elapsed().as_secs_f32();
    assert_finite(&world, "rest final");
    let s = world.stats();
    let highest = world
        .positions()
        .iter()
        .map(|p| p.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let rest = 1000.0f32;
    let within = world
        .densities()
        .iter()
        .filter(|&&d| (d - rest).abs() <= 0.05 * rest)
        .count();
    let fraction = within as f32 / world.densities().len() as f32;
    let height_err = (highest - 0.25).abs();
    let height_tol = 0.04 * 0.25 + 0.5 * 0.025;
    eprintln!(
        "rest: particles={} elapsed_s={:.2} max_speed={:.5} highest={:.5} height_err={:.5} tol={:.5} density_frac={:.5} min_d={:.1} max_d={:.1} substeps={}",
        s.particles,
        elapsed,
        s.max_speed,
        highest,
        height_err,
        height_tol,
        fraction,
        s.min_density,
        s.max_density,
        s.substeps
    );
    assert!(s.max_speed < 0.05, "rest max_speed {} >= 0.05", s.max_speed);
    assert!(
        height_err <= height_tol,
        "highest particle {highest} not within {height_tol} of 0.25"
    );
    assert!(
        fraction >= 0.99,
        "only {:.3} of particles have density within 5% of rest",
        fraction
    );
}

#[test]
fn criterion_04_dam_break_front_speed() {
    let d = dam_break_data();
    let dt = 1.0 / 60.0;
    let t1 = crossing_time(&d.fronts, 0.35, dt).expect("front never passed 0.35");
    let t2 = crossing_time(&d.fronts, 0.75, dt).expect("front never passed 0.75");
    let speed = (0.75 - 0.35) / (t2 - t1);
    let g = 9.81f32;
    let h_col = 0.4f32;
    let vref = (g * h_col).sqrt();
    let lo = 1.3 * vref;
    let hi = 2.1 * vref;
    eprintln!(
        "dam_break_front: t1={t1:.4} t2={t2:.4} mean_speed={speed:.3} allowed=[{lo:.3},{hi:.3}]"
    );
    assert!(t2 > t1);
    assert!(
        speed >= lo && speed <= hi,
        "front speed {speed} outside [{lo}, {hi}]"
    );
}

#[test]
fn criterion_05_no_energy_gain() {
    let d = dam_break_data();
    let start = d.energies[0];
    assert!(start > 0.0);
    let limit = start * 1.01;
    let mut worst = start;
    let mut worst_step = 0usize;
    for (step, &e) in d.energies.iter().enumerate() {
        if e > worst {
            worst = e;
            worst_step = step;
        }
        assert!(
            e <= limit,
            "energy at step {step} is {e:.4}, above starting {start:.4} by more than 1% (limit {limit:.4})"
        );
    }
    eprintln!(
        "energy: start={start:.4} worst={worst:.4} at_step={worst_step} ratio={:.5}",
        worst / start
    );
}

fn box_inside_depth(p: Vec3, min: Vec3, max: Vec3) -> f32 {
    if p.x > min.x && p.x < max.x && p.y > min.y && p.y < max.y && p.z > min.z && p.z < max.z {
        let dx = (p.x - min.x).min(max.x - p.x);
        let dy = (p.y - min.y).min(max.y - p.y);
        let dz = (p.z - min.z).min(max.z - p.z);
        dx.min(dy).min(dz)
    } else {
        0.0
    }
}

#[test]
fn criterion_06_containment() {
    let cfg = tank_config(None);
    let mut world = FluidWorld::new(cfg).expect("tank config");
    let box_min = Vec3::new(0.40, 0.0, 0.15);
    let box_max = Vec3::new(0.55, 0.12, 0.35);
    let sphere_center = Vec3::new(0.75, 0.15, 0.25);
    let sphere_radius = 0.1f32;
    world.add_collider(Collider::Box { min: box_min, max: box_max });
    world.add_collider(Collider::Sphere {
        center: sphere_center,
        radius: sphere_radius,
        velocity: Vec3::ZERO,
    });
    let added = spawn_dam_break(&mut world);
    assert!(added > 0);
    let domain_max = Vec3::new(1.0, 1.0, 0.5);
    let half_cell = 0.0125f32;
    let mut worst_box = 0.0f32;
    let mut worst_sphere = 0.0f32;
    for step in 0..600 {
        world.step(1.0 / 60.0);
        for (i, p) in world.positions().iter().enumerate() {
            assert!(
                p.x >= 0.0 && p.x <= domain_max.x
                    && p.y >= 0.0 && p.y <= domain_max.y
                    && p.z >= 0.0 && p.z <= domain_max.z,
                "step {step}: particle {i} outside domain: {p:?}"
            );
            let bd = box_inside_depth(*p, box_min, box_max);
            if bd > worst_box {
                worst_box = bd;
            }
            assert!(
                bd <= half_cell,
                "step {step}: particle {i} is {bd} inside box collider"
            );
            let sd = sphere_radius - (*p - sphere_center).length();
            if sd > worst_sphere {
                worst_sphere = sd;
            }
            assert!(
                sd <= half_cell,
                "step {step}: particle {i} is {sd} inside sphere collider"
            );
        }
        if step % 60 == 0 {
            assert_finite(&world, "containment");
        }
    }
    assert_finite(&world, "containment final");
    eprintln!(
        "containment: worst_box_inside={worst_box:.6} worst_sphere_inside={worst_sphere:.6} half_cell={half_cell}"
    );
}

fn run_dam_break_hash(threads: Option<usize>) -> u64 {
    let mut world = FluidWorld::new(tank_config(threads)).expect("tank config");
    spawn_dam_break(&mut world);
    for _ in 0..300 {
        world.step(1.0 / 60.0);
    }
    assert_finite(&world, "determinism");
    world.state_hash()
}

#[test]
fn criterion_07_determinism() {
    let a = run_dam_break_hash(Some(3));
    let b = run_dam_break_hash(Some(3));
    let c = run_dam_break_hash(Some(1));
    eprintln!("determinism: hash3a={a:016x} hash3b={b:016x} hash1={c:016x}");
    assert_eq!(a, b, "same-thread-count runs differ");
    assert_eq!(a, c, "thread counts 1 and 3 differ");
}

#[test]
fn criterion_08_robustness_moving_sphere() {
    let cfg = tank_config(None);
    let mut world = FluidWorld::new(cfg).expect("tank config");
    world.spawn_box(
        Vec3::new(0.15, 0.0, 0.08),
        Vec3::new(0.85, 0.22, 0.42),
        Vec3::ZERO,
    );
    let radius = 0.08f32;
    let speed = 5.0f32;
    let mut center = Vec3::new(0.02, 0.12, 0.25);
    let vel = Vec3::new(speed, 0.0, 0.0);
    let idx = world.add_collider(Collider::Sphere { center, radius, velocity: vel });
    let dt = 1.0 / 60.0;
    let mut peak_speed = 0.0f32;
    for step in 0..90 {
        center.x += speed * dt;
        world.set_collider(idx, Collider::Sphere { center, radius, velocity: vel });
        world.step(dt);
        assert_finite(&world, &format!("moving sphere step {step}"));
        let s = world.stats();
        if s.max_speed > peak_speed {
            peak_speed = s.max_speed;
        }
        assert!(
            s.max_speed < 25.0,
            "step {step}: max_speed {} >= 25",
            s.max_speed
        );
    }
    eprintln!("moving_sphere: peak_speed={peak_speed:.3}");
}

#[test]
fn criterion_09_bad_input() {
    let base = tank_config(None);
    let bad: Vec<FluidConfig> = vec![
        FluidConfig { cell: 0.0, ..base.clone() },
        FluidConfig { cell: -0.025, ..base.clone() },
        FluidConfig { cell: f32::NAN, ..base.clone() },
        FluidConfig { cell: f32::INFINITY, ..base.clone() },
        FluidConfig { dims: UVec3::new(0, 10, 10), ..base.clone() },
        FluidConfig { dims: UVec3::new(10, 0, 10), ..base.clone() },
        FluidConfig { dims: UVec3::new(10, 10, 0), ..base.clone() },
        FluidConfig { dims: UVec3::new(257, 10, 10), ..base.clone() },
        FluidConfig { dims: UVec3::new(10, 257, 10), ..base.clone() },
        FluidConfig { dims: UVec3::new(10, 10, 257), ..base.clone() },
        FluidConfig { origin: Vec3::new(f32::NAN, 0.0, 0.0), ..base.clone() },
        FluidConfig { origin: Vec3::new(0.0, 0.0, f32::INFINITY), ..base.clone() },
        FluidConfig { gravity: Vec3::new(f32::NAN, -9.81, 0.0), ..base.clone() },
        FluidConfig { gravity: Vec3::new(0.0, f32::NEG_INFINITY, 0.0), ..base.clone() },
        FluidConfig { rest_density: 0.0, ..base.clone() },
        FluidConfig { rest_density: f32::NAN, ..base.clone() },
        FluidConfig { rest_density: f32::INFINITY, ..base.clone() },
        FluidConfig { stiffness: f32::NAN, ..base.clone() },
        FluidConfig { stiffness: f32::INFINITY, ..base.clone() },
        FluidConfig { stiffness: -1.0, ..base.clone() },
        FluidConfig { viscosity: f32::NAN, ..base.clone() },
        FluidConfig { viscosity: -0.1, ..base.clone() },
        FluidConfig { friction: f32::NAN, ..base.clone() },
        FluidConfig { friction: -0.01, ..base.clone() },
        FluidConfig { friction: 1.01, ..base.clone() },
        FluidConfig { particles_per_cell: 0, ..base.clone() },
    ];
    for (i, cfg) in bad.into_iter().enumerate() {
        assert!(FluidWorld::new(cfg).is_err(), "bad config {i} was accepted");
    }
    let mut world = FluidWorld::new(base).expect("valid base config");
    world.step(f32::NAN);
    world.step(-1.0);
    world.step(0.0);
    assert_eq!(world.positions().len(), 0);
    let (_d, dims) = world.density_grid();
    assert_eq!(dims, UVec3::new(40, 40, 20));
}
