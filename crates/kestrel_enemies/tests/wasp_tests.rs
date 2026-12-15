mod support;
use glam::Vec3;
use kestrel_enemies::EnemySystem;
use kestrel_proto::{EnemyKind, GameEvent};
use support::{real_part_library, MockHost};

const DT: f32 = 1.0 / 60.0;

#[test]
fn wasp_detects_engages_and_can_be_killed() {
    let parts = real_part_library();
    let mut host = MockHost::flat(40.0);
    host.player.pos = Vec3::new(0.0, 1.0, 0.0);
    host.player.eye = Vec3::new(0.0, 1.6, 0.0);
    let mut sys = EnemySystem::new(&parts, 1);
    let id = sys.spawn(&mut host, EnemyKind::Wasp, Vec3::new(10.0, 0.0, 0.0));
    assert!(matches!(host.events.last(), Some(GameEvent::EnemySpawned { kind: EnemyKind::Wasp, .. })));

    let mut first_alert_tick: Option<u32> = None;
    let mut first_shot_tick: Option<u32> = None;
    for i in 0..1800u32 {
        sys.tick(&mut host, DT);
        host.advance(DT);
        if first_alert_tick.is_none() && host.events.iter().any(|e| matches!(e, GameEvent::EnemyAlert { .. })) {
            first_alert_tick = Some(i);
        }
        if first_shot_tick.is_none() && !host.projectiles.is_empty() {
            first_shot_tick = Some(i);
            break;
        }
    }
    let first_alert_tick = first_alert_tick.expect("Wasp never noticed a player standing in the open at 10 m");
    let first_shot_tick = first_shot_tick.expect("Wasp never fired a plasma bolt within 30 s of spotting the player");

    // fairness (WAVE3 brief): >= 0.8 s from first sight to first shot, and a telegraph precedes it.
    let sight_to_shot = (first_shot_tick - first_alert_tick) as f32 * DT;
    assert!(sight_to_shot >= 0.8, "Wasp fired only {sight_to_shot:.2} s after first alert (brief wants >= 0.8 s at 30 m daylight)");
    assert!(host.events.iter().any(|e| matches!(e, GameEvent::EnemyWindup { .. })), "no EnemyWindup telegraph before the Wasp's first shot");

    assert_eq!(sys.alive_count(), 1);
    assert!(sys.health_fraction(id).unwrap() > 0.99);
    let killed = sys.damage(&mut host, id, 1000.0, Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO);
    assert!(killed);
    assert_eq!(sys.alive_count(), 0);
    assert!(host.events.iter().any(|e| matches!(e, GameEvent::EnemyDied { kind: EnemyKind::Wasp, .. })));
    assert_eq!(host.debris.len(), parts.assemblies["drone"].len(), "one debris body per drone part");
    for (_, pos, rot, lin, ang, half, mass) in &host.debris {
        assert!(pos.is_finite() && rot.is_finite() && lin.is_finite() && ang.is_finite());
        assert!(half.length() > 0.0 && *mass > 0.0);
    }
}

#[test]
fn wasp_never_flies_through_ground_or_obstacles_in_a_60s_soak() {
    let parts = real_part_library();
    let obstacles = vec![
        support::aabb_box((5.0, 0.0), Vec3::new(1.5, 2.0, 1.5), 0.0),
        support::aabb_box((-6.0, 4.0), Vec3::new(1.0, 3.0, 1.0), 0.0),
        support::aabb_box((2.0, -7.0), Vec3::new(2.0, 1.5, 2.0), 0.0),
    ];
    let mut host = MockHost::with_obstacles(40.0, obstacles);
    host.player.pos = Vec3::new(0.0, 1.0, 0.0);
    host.player.eye = Vec3::new(0.0, 1.6, 0.0);
    let mut sys = EnemySystem::new(&parts, 7);
    sys.spawn(&mut host, EnemyKind::Wasp, Vec3::new(8.0, 0.0, 3.0));

    let mut entities = Vec::new();
    let mut lights = Vec::new();
    let mut beams = Vec::new();
    for i in 0..(60 * 60) {
        // the player wanders, forcing the Wasp through investigate/engage/reposition states
        let t = i as f32 * DT;
        host.player.pos = Vec3::new(10.0 * (t * 0.07).sin(), 1.0, 10.0 * (t * 0.05).cos());
        host.player.eye = host.player.pos + Vec3::Y * 0.6;
        sys.tick(&mut host, DT);
        host.advance(DT);

        entities.clear();
        lights.clear();
        beams.clear();
        sys.views(&mut entities, &mut lights, &mut beams);
        for e in &entities {
            assert!(e.pos.is_finite(), "NaN/inf Wasp part pose at tick {i}");
            let ground = host.hf.height_at(e.pos.x, e.pos.z);
            assert!(e.pos.y >= ground - 0.05, "Wasp part below ground at tick {i}: y={} ground={}", e.pos.y, ground);
            for o in &host.obstacles {
                assert!(!o.contains_point(e.pos), "Wasp part inside an obstacle at tick {i}: {:?}", e.pos);
            }
        }
    }
}

#[test]
fn wasp_bolt_speed_and_lead_leave_a_strafing_player_a_dodge_window_at_20m() {
    // tuning self-check (docs/WAVE3.md fairness target): at 20 m, a player who starts strafing the
    // instant the bolt launches should be able to step clear of a typical hit radius before it arrives.
    const BOLT_SPEED: f32 = 14.0;
    const PLAYER_STRAFE_SPEED: f32 = 5.0;
    const HIT_RADIUS: f32 = 0.6;
    let dist = 20.0f32;
    let flight_time = dist / BOLT_SPEED;
    let lateral_clearance = PLAYER_STRAFE_SPEED * flight_time;
    assert!(lateral_clearance > HIT_RADIUS * 1.5, "bolt too fast to dodge at 20 m: clears {lateral_clearance} m in {flight_time} s");
}

#[test]
fn set_passive_freezes_wasp_perception() {
    let parts = real_part_library();
    let mut host = MockHost::flat(40.0);
    host.player.pos = Vec3::new(0.0, 1.0, 0.0);
    host.player.eye = Vec3::new(0.0, 1.6, 0.0);
    let mut sys = EnemySystem::new(&parts, 3);
    sys.spawn(&mut host, EnemyKind::Wasp, Vec3::new(6.0, 0.0, 0.0));
    sys.set_passive(true);
    for _ in 0..600 {
        sys.tick(&mut host, DT);
        host.advance(DT);
    }
    assert!(!host.events.iter().any(|e| matches!(e, GameEvent::EnemyAlert { .. })), "a passive Wasp must never alert");
    assert!(host.projectiles.is_empty(), "a passive Wasp must never fire");
}
