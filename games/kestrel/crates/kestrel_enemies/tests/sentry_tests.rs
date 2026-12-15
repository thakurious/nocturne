mod support;
use glam::Vec3;
use kestrel_enemies::EnemySystem;
use kestrel_proto::{EnemyKind, GameEvent};
use support::{real_part_library, MockHost};

const DT: f32 = 1.0 / 60.0;

#[test]
fn sentry_detects_engages_and_can_be_killed() {
    let parts = real_part_library();
    let mut host = MockHost::flat(40.0);
    host.player.pos = Vec3::new(0.0, 1.0, 10.0);
    host.player.eye = Vec3::new(0.0, 1.6, 10.0);
    let mut sys = EnemySystem::new(&parts, 4);
    let id = sys.spawn(&mut host, EnemyKind::Sentry, Vec3::new(0.0, 0.0, 0.0));

    let mut first_alert: Option<u32> = None;
    let mut first_shot: Option<u32> = None;
    for i in 0..3600u32 {
        sys.tick(&mut host, DT);
        host.advance(DT);
        if first_alert.is_none() && host.events.iter().any(|e| matches!(e, GameEvent::EnemyAlert { .. })) {
            first_alert = Some(i);
        }
        if first_shot.is_none() && !host.hitscans.is_empty() {
            first_shot = Some(i);
            break;
        }
    }
    let first_alert = first_alert.expect("Sentry never noticed a player at 10 m");
    let first_shot = first_shot.expect("Sentry never fired within 60 s");
    let sight_to_shot = (first_shot - first_alert) as f32 * DT;
    assert!(sight_to_shot >= 0.6, "Sentry's lock-on delay should give >= 0.6 s from alert to first burst, got {sight_to_shot:.2} s");
    assert!(host.events.iter().any(|e| matches!(e, GameEvent::EnemyWindup { .. })), "no EnemyWindup before the Sentry's first burst");

    let killed = sys.damage(&mut host, id, 1000.0, Vec3::ZERO, Vec3::ZERO);
    assert!(killed);
    assert_eq!(sys.alive_count(), 0);
    assert!(host.events.iter().any(|e| matches!(e, GameEvent::EnemyDied { kind: EnemyKind::Sentry, .. })));
    assert_eq!(host.debris.len(), parts.assemblies["turret"].len());
    for (_, pos, rot, lin, ang, half, mass) in &host.debris {
        assert!(pos.is_finite() && rot.is_finite() && lin.is_finite() && ang.is_finite());
        assert!(half.length() > 0.0 && *mass > 0.0);
    }
}

#[test]
fn sentry_respects_its_yaw_and_pitch_slew_rate_limits() {
    let parts = real_part_library();
    let mut host = MockHost::flat(40.0);
    // snap the player from one side to the other repeatedly to try to provoke an instant turn
    let mut sys = EnemySystem::new(&parts, 6);
    sys.spawn(&mut host, EnemyKind::Sentry, Vec3::new(0.0, 0.0, 0.0));

    const YAW_RATE: f32 = 90f32.to_radians();
    const PITCH_RATE: f32 = 90f32.to_radians();
    let max_delta_per_tick = (YAW_RATE.max(PITCH_RATE)) * DT * 1.05; // 5% slack for float error

    let mut entities = Vec::new();
    let mut prev_yaw_world: Option<Vec3> = None;
    for i in 0..600 {
        if i % 30 == 0 {
            let side = if (i / 30) % 2 == 0 { 1.0 } else { -1.0 };
            host.player.pos = Vec3::new(side * 15.0, 1.0, 10.0);
            host.player.eye = host.player.pos + Vec3::Y * 0.6;
        }
        sys.tick(&mut host, DT);
        host.advance(DT);
        entities.clear();
        let mut lights = Vec::new();
        let mut beams = Vec::new();
        sys.views(&mut entities, &mut lights, &mut beams);
        let yaw_part = parts.assemblies["turret"].iter().position(|p| p.name == "yaw").unwrap() as u16;
        if let Some(e) = entities.iter().find(|e| matches!(e.model, kestrel_proto::Model::Part { part, .. } if part == yaw_part)) {
            let fwd = e.rot * Vec3::NEG_Z;
            if let Some(prev) = prev_yaw_world {
                let turned = fwd.angle_between(prev);
                assert!(turned <= max_delta_per_tick, "turret yaw turned {:.4} rad in one tick (cap {:.4}) at tick {i}", turned, max_delta_per_tick);
            }
            prev_yaw_world = Some(fwd);
        }
    }
}

#[test]
fn sentry_loses_lock_behind_cover() {
    let parts = real_part_library();
    // a wall between the sentry and where the player will hide
    let obstacles = vec![support::aabb_box((0.0, 5.0), Vec3::new(4.0, 2.0, 0.3), 0.0)];
    let mut host = MockHost::with_obstacles(40.0, obstacles);
    host.player.pos = Vec3::new(0.0, 1.0, 2.0); // in the open, in front of the wall from the sentry's side
    host.player.eye = host.player.pos + Vec3::Y * 0.6;
    let mut sys = EnemySystem::new(&parts, 8);
    sys.spawn(&mut host, EnemyKind::Sentry, Vec3::new(0.0, 0.0, 0.0));

    let mut acquired = false;
    for _ in 0..180 {
        sys.tick(&mut host, DT);
        host.advance(DT);
        if host.events.iter().any(|e| matches!(e, GameEvent::EnemyWindup { .. })) {
            acquired = true;
            break;
        }
    }
    assert!(acquired, "Sentry never acquired a clearly visible player");

    // now hide behind the wall (z=8, wall centered at z=5 with half-depth 0.3 facing the sentry at z=0)
    host.player.pos = Vec3::new(0.0, 1.0, 8.0);
    host.player.eye = host.player.pos + Vec3::Y * 0.6;
    for _ in 0..180 {
        sys.tick(&mut host, DT);
        host.advance(DT);
    }
    assert!(host.events.iter().any(|e| matches!(e, GameEvent::EnemyLostTarget { .. })), "Sentry never reported losing the target behind cover");
    assert!(host.hitscans.len() < 50, "Sentry kept firing through a wall it should not see through");
}

#[test]
fn set_passive_freezes_sentry_perception() {
    let parts = real_part_library();
    let mut host = MockHost::flat(30.0);
    host.player.pos = Vec3::new(0.0, 1.0, 5.0);
    host.player.eye = Vec3::new(0.0, 1.6, 5.0);
    let mut sys = EnemySystem::new(&parts, 10);
    sys.spawn(&mut host, EnemyKind::Sentry, Vec3::new(0.0, 0.0, 0.0));
    sys.set_passive(true);
    for _ in 0..600 {
        sys.tick(&mut host, DT);
        host.advance(DT);
    }
    assert!(!host.events.iter().any(|e| matches!(e, GameEvent::EnemyAlert { .. })), "a passive Sentry must never alert");
    assert!(host.hitscans.is_empty(), "a passive Sentry must never fire");
}
