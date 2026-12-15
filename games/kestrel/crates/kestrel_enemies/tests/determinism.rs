mod support;
use glam::Vec3;
use kestrel_enemies::EnemySystem;
use kestrel_proto::EnemyKind;
use support::{real_part_library, MockHost};

const DT: f32 = 1.0 / 60.0;

/// Same seed + the same scripted host => identical views after 1200 ticks (WAVE3.md section 3:
/// "Determinism... Same seed + same inputs => identical world").
fn run(seed: u64, ticks: u32) -> Vec<kestrel_proto::EntityView> {
    let parts = real_part_library();
    let mut host = MockHost::with_obstacles(
        40.0,
        vec![support::aabb_box((5.0, 3.0), Vec3::new(1.5, 2.0, 1.5), 0.0), support::aabb_box((-6.0, -4.0), Vec3::new(1.0, 2.5, 1.0), 0.0)],
    );
    let mut sys = EnemySystem::new(&parts, seed);
    sys.spawn(&mut host, EnemyKind::Wasp, Vec3::new(10.0, 0.0, 3.0));
    sys.spawn(&mut host, EnemyKind::Tick, Vec3::new(-9.0, 0.0, 2.0));
    sys.spawn(&mut host, EnemyKind::Sentry, Vec3::new(0.0, 0.0, -8.0));

    for i in 0..ticks {
        // deterministic scripted player, not wall-clock: a lissajous walk through the arena
        let t = i as f32 * DT;
        host.player.pos = Vec3::new(8.0 * (t * 0.11).sin(), 1.0, 8.0 * (t * 0.07).cos());
        host.player.eye = host.player.pos + Vec3::Y * 0.6;
        host.player.vel = Vec3::new(8.0 * 0.11 * (t * 0.11).cos(), 0.0, -8.0 * 0.07 * (t * 0.07).sin());
        host.noises.clear();
        if i % 97 == 0 {
            host.noises.push(kestrel_proto::Noise { pos: host.player.pos, loudness: 30.0, age: 0.0, by_player: true });
        }
        sys.tick(&mut host, DT);
        host.advance(DT);
    }

    let mut entities = Vec::new();
    let mut lights = Vec::new();
    let mut beams = Vec::new();
    sys.views_with_host(&host, &mut entities, &mut lights, &mut beams);
    entities
}

#[test]
fn same_seed_and_scripted_host_give_identical_views_after_1200_ticks() {
    let a = run(42, 1200);
    let b = run(42, 1200);
    assert_eq!(a.len(), b.len(), "entity counts diverged");
    for (ea, eb) in a.iter().zip(b.iter()) {
        assert_eq!(ea.id, eb.id);
        assert_eq!(ea.pos.to_array(), eb.pos.to_array(), "position diverged for {:?}", ea.id);
        assert_eq!(ea.rot.to_array(), eb.rot.to_array(), "rotation diverged for {:?}", ea.id);
        assert_eq!(ea.emissive.to_bits(), eb.emissive.to_bits());
        assert_eq!(ea.tint, eb.tint);
    }
}

#[test]
fn different_seed_eventually_diverges() {
    // sanity check that the determinism test above isn't trivially passing because nothing moves
    let a = run(1, 300);
    let b = run(2, 300);
    let any_different = a.iter().zip(b.iter()).any(|(ea, eb)| ea.pos.distance(eb.pos) > 1e-4);
    assert!(any_different, "two different seeds produced byte-identical views: the determinism test above would be meaningless");
}
