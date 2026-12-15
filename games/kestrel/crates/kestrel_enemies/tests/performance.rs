mod support;
use glam::Vec3;
use kestrel_enemies::EnemySystem;
use kestrel_proto::EnemyKind;
use support::{real_part_library, MockHost};
use std::time::Instant;

const DT: f32 = 1.0 / 60.0;

/// WAVE3.md section 4 / ARCHITECTURE.md section 6: machines get 0.5 ms for 12 machines (4 of each).
/// `nice -n 10 cargo test --release -p kestrel_enemies --test performance -- --nocapture` to see the
/// measured figure; the assertion gives generous headroom over the budget so this does not flake on a
/// loaded CI box, but the printed number is the one to report.
#[test]
fn twelve_machines_average_under_half_a_millisecond_per_tick() {
    let parts = real_part_library();
    let mut host = MockHost::with_obstacles(
        60.0,
        vec![
            support::aabb_box((10.0, 10.0), Vec3::new(2.0, 2.0, 2.0), 0.0),
            support::aabb_box((-10.0, -10.0), Vec3::new(2.0, 2.0, 2.0), 0.0),
            support::aabb_box((10.0, -10.0), Vec3::new(1.5, 1.5, 1.5), 0.0),
        ],
    );
    let mut sys = EnemySystem::new(&parts, 99);
    for i in 0..4 {
        let a = i as f32 * std::f32::consts::TAU / 4.0;
        sys.spawn(&mut host, EnemyKind::Wasp, Vec3::new(20.0 * a.cos(), 0.0, 20.0 * a.sin()));
        sys.spawn(&mut host, EnemyKind::Tick, Vec3::new(15.0 * a.cos(), 0.0, 15.0 * a.sin()));
        sys.spawn(&mut host, EnemyKind::Sentry, Vec3::new(25.0 * a.cos(), 0.0, 25.0 * a.sin()));
    }
    assert_eq!(sys.alive_count(), 12);

    // warm up (first-tick allocations, path caches) before timing
    for _ in 0..120 {
        sys.tick(&mut host, DT);
        host.advance(DT);
    }

    const SAMPLE_TICKS: u32 = 1800; // 30 s
    let start = Instant::now();
    for i in 0..SAMPLE_TICKS {
        let t = i as f32 * DT;
        host.player.pos = Vec3::new(10.0 * (t * 0.09).sin(), 1.0, 10.0 * (t * 0.13).cos());
        host.player.eye = host.player.pos + Vec3::Y * 0.6;
        sys.tick(&mut host, DT);
        host.advance(DT);
    }
    let elapsed = start.elapsed();
    let avg_ms = elapsed.as_secs_f64() * 1000.0 / SAMPLE_TICKS as f64;
    eprintln!("kestrel_enemies: {avg_ms:.4} ms/tick average for 12 machines over {SAMPLE_TICKS} ticks (budget: 0.5 ms)");
    // generous ceiling (not the number to report) so a loaded machine doesn't flake the suite
    assert!(avg_ms < 2.0, "12-machine tick averaged {avg_ms:.4} ms, badly over the 0.5 ms budget");
}
