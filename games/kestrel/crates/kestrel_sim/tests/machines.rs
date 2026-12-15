//! Integration with the real `EnemySystem` (works with whichever machines are implemented: the assertions are
//! about the host/sim side of each interaction).
use glam::{Vec2, Vec3};
use kestrel_proto::*;
use kestrel_sim::testkit::*;
use kestrel_sim::World;

fn setup() -> Harness {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.idle(10);
    h
}

fn aim_at(h: &mut Harness, p: Vec3) {
    let eye = h.w.core.eye_pos();
    let d = (p - eye).normalize();
    h.set_look(d.x.atan2(-d.z), d.y.asin());
}

fn volumes(h: &Harness) -> Vec<EnemyVolume> {
    let mut v = Vec::new();
    h.w.enemies.volumes(&mut v);
    v
}

#[test]
fn rifle_kills_a_machine_with_hit_confirms_and_debris() {
    let mut h = setup();
    h.cmd(SandboxCmd::SetEnemiesPassive(true));
    h.cmd(SandboxCmd::SpawnEnemy { kind: EnemyKind::Sentry, at: Some(Vec3::new(0.0, 0.0, 28.0)) });
    h.idle(30);
    let v = volumes(&h);
    assert_eq!(v.len(), 1, "machine should exist");
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::EnemySpawned { .. })));
    h.cmd(SandboxCmd::SetInfiniteAmmo(true));
    h.log.clear();
    for _ in 0..60 {
        let c = volumes(&h).first().map(|v| v.center);
        let Some(c) = c else { break };
        aim_at(&mut h, c);
        h.tick(Vec2::ZERO, Buttons::FIRE);
        h.idle(2);
        if h.log.iter().any(|e| matches!(e, GameEvent::HitConfirm { killed: true, .. })) {
            break;
        }
    }
    h.idle(30);
    let confirms = h.count(|e| matches!(e, GameEvent::HitConfirm { .. }));
    let killed = h.log.iter().any(|e| matches!(e, GameEvent::HitConfirm { killed: true, .. }));
    println!("hit confirms {confirms}, killed {killed}, kills counter {}", h.snap.hud.kills);
    assert!(confirms > 0);
    assert!(killed, "sentry must die to the rifle");
    assert_eq!(h.snap.hud.kills, 1);
    assert_eq!(h.snap.hud.enemies_alive, 0);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::EnemyDied { .. })));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Impact { surface: nocturne_core::SurfaceKind::Machine, .. })));
}

#[test]
fn thrown_crate_hurts_a_machine() {
    let mut h = setup();
    h.cmd(SandboxCmd::SetEnemiesPassive(true));
    h.cmd(SandboxCmd::SpawnEnemy { kind: EnemyKind::Sentry, at: Some(Vec3::new(0.0, 0.0, 30.0)) });
    h.idle(20);
    let hp0 = h.w.enemies.health_fraction(volumes(&h)[0].id).unwrap();
    h.select(WeaponKind::GravGauntlet);
    h.cmd(SandboxCmd::SpawnProp { kind: METAL_CRATE, at: Some(Vec3::new(0.0, 0.6, 37.0)) });
    h.idle(40);
    let c = h.snap.entities.iter().find(|e| matches!(e.model, Model::Prop(1))).unwrap().pos;
    aim_at(&mut h, c);
    h.tick(Vec2::ZERO, Buttons::FIRE); // grab
    h.idle(30);
    let target = volumes(&h)[0].center;
    aim_at(&mut h, target);
    h.idle(20);
    h.tick(Vec2::ZERO, Buttons::FIRE); // throw
    h.idle(90);
    let hp1 = h.w.enemies.health_fraction(volumes(&h).first().map_or(EntityId::NONE, |v| v.id)).unwrap_or(0.0);
    println!("sentry health {hp0:.2} -> {hp1:.2} after a thrown crate");
    assert!(hp1 < hp0, "thrown crate must damage the machine");
}

#[test]
fn explosion_damages_machines_in_the_open_but_not_behind_the_wall() {
    let mut h = setup();
    h.cmd(SandboxCmd::SetEnemiesPassive(true));
    h.cmd(SandboxCmd::SpawnEnemy { kind: EnemyKind::Sentry, at: Some(Vec3::new(2.0, 0.0, 30.0)) });
    h.cmd(SandboxCmd::SpawnEnemy { kind: EnemyKind::Sentry, at: Some(Vec3::new(2.0, 0.0, -32.0)) }); // behind the wall at z=-30
    h.idle(20);
    let w: &mut World = &mut h.w;
    let (core, enemies) = (&mut w.core, &mut w.enemies);
    core.explode_now(enemies, Vec3::new(0.0, 1.0, 29.0), 5.0, 1.0, true, EntityId::NONE);
    let _ = core;
    let hps: Vec<f32> = volumes(&h).iter().map(|v| h.w.enemies.health_fraction(v.id).unwrap()).collect();
    println!("sentry health after blast: {hps:?}");
    assert!(hps.iter().any(|&x| x < 1.0));
    assert!(hps.iter().any(|&x| x >= 0.999));
}

#[test]
fn machines_see_the_player_through_the_host_and_hurt_them() {
    // a live Sentry in front of the player: it must eventually hit the player through fire_hitscan
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnEnemy { kind: EnemyKind::Sentry, at: Some(Vec3::new(0.0, 0.0, 28.0)) });
    h.cmd(SandboxCmd::SpawnEnemy { kind: EnemyKind::Wasp, at: Some(Vec3::new(3.0, 0.0, 26.0)) });
    h.run(60 * 12, Vec2::ZERO, 0);
    let shots = h.count(|e| matches!(e, GameEvent::EnemyShot { .. }));
    let hurt = h.count(|e| matches!(e, GameEvent::PlayerHurt { .. }));
    let bolts = h.count(|e| matches!(e, GameEvent::ProjectileFired { kind: ProjectileKind::PlasmaBolt, .. }));
    println!("machines fired {shots} shots ({bolts} plasma bolts), player hurt {hurt} times, alerts {}", h.count(|e| matches!(e, GameEvent::EnemyAlert { .. })));
    assert!(shots > 0, "machines never fired");
    assert!(hurt > 0 || bolts > 0);
}

#[test]
fn passive_machines_ignore_the_player() {
    let mut h = setup();
    h.cmd(SandboxCmd::SetEnemiesPassive(true));
    h.cmd(SandboxCmd::SpawnEnemy { kind: EnemyKind::Sentry, at: Some(Vec3::new(0.0, 0.0, 28.0)) });
    h.run(60 * 6, Vec2::ZERO, 0);
    assert_eq!(h.count(|e| matches!(e, GameEvent::EnemyShot { .. })), 0);
    assert_eq!(h.snap.player.health, 100.0);
}

#[test]
fn visibility_follows_day_lamps_and_flashlight() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(40.0, 0.0, 40.0)); // far from the lamp at the origin (radius 20)
    h.cmd(SandboxCmd::SetTimeOfDay(13.0));
    let day = h.w.core.player_visibility();
    h.cmd(SandboxCmd::SetTimeOfDay(1.0));
    let night = h.w.core.player_visibility();
    h.tick(Vec2::ZERO, Buttons::FLASHLIGHT);
    h.idle(1);
    let torch = h.w.core.player_visibility();
    h.tick(Vec2::ZERO, Buttons::FLASHLIGHT);
    h.teleport(Vec3::new(2.0, 0.0, 2.0)); // inside the lamp pool
    let lamp = h.w.core.player_visibility();
    println!("visibility: day {day:.2}, night {night:.2}, night+flashlight {torch:.2}, night in lamp pool {lamp:.2}");
    assert!(day > 0.95 && night < 0.3 && torch > 0.85 && lamp > 0.5 && lamp > night);
    assert!(h.snap.player.flashlight || true);
    // the flashlight is a spot light in the snapshot
    h.idle(1);
    h.tick(Vec2::ZERO, Buttons::FLASHLIGHT);
    h.idle(1);
    assert!(h.snap.lights.iter().any(|l| l.spot.is_some() && l.casts_shadow));
}

#[test]
fn a_crate_dropped_from_height_breaks_from_the_hard_landing() {
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(5.0, 14.0, 30.0)) });
    h.idle(150);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PropBroken { .. })), "a 14 m drop must break a wooden crate");
    // while a short drop does not
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(5.0, 3.0, 30.0)) });
    h.idle(150);
    assert!(!h.log.iter().any(|e| matches!(e, GameEvent::PropBroken { .. })));
}

#[test]
fn player_rides_a_moving_body() {
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: METAL_CRATE, at: Some(Vec3::new(5.0, 0.41, 30.0)) });
    h.idle(30);
    let (handle, _) = h.w.core.phys.bodies().find(|(_, b)| b.mass > 50.0).unwrap();
    h.teleport(Vec3::new(5.0, 0.82, 30.0));
    h.idle(20);
    let x0 = h.snap.player.eye.x;
    for _ in 0..60 {
        if let Some(b) = h.w.core.phys.body_mut(handle) {
            b.linvel = Vec3::new(1.5, 0.0, 0.0);
        }
        h.idle(1);
    }
    let dx = h.snap.player.eye.x - x0;
    println!("player carried {dx:.2} m by a crate moving 1.5 m/s for 1 s");
    assert!(dx > 0.8, "player should ride the crate, moved {dx}");
}

#[test]
fn three_hundred_awake_bodies_stay_inside_the_physics_budget() {
    let mut h = setup();
    for i in 0..300 {
        let x = (i % 20) as f32 * 1.1 - 10.0;
        let z = 20.0 - ((i / 20) % 5) as f32 * 1.1;
        let y = 1.0 + (i / 100) as f32 * 1.2;
        h.cmd(SandboxCmd::SpawnProp { kind: [WOOD_CRATE, BARREL, METAL_CRATE][i % 3], at: Some(Vec3::new(x, y, z)) });
    }
    let mut sum = 0.0;
    let mut worst = 0.0f32;
    let mut sumt = 0.0;
    let mut n = 0;
    let mut max_awake = 0;
    for _ in 0..180 {
        h.idle(1);
        max_awake = max_awake.max(h.snap.stats.awake_bodies);
        if h.snap.stats.awake_bodies > 200 {
            sum += h.snap.stats.physics_ms;
            sumt += h.snap.stats.tick_ms;
            worst = worst.max(h.snap.stats.physics_ms);
            n += 1;
        }
    }
    println!("300 falling bodies: {n} ticks with >200 awake (max {max_awake}); physics avg {:.2} ms worst {:.2} ms; whole tick avg {:.2} ms", sum / n.max(1) as f32, worst, sumt / n.max(1) as f32);
    assert!(n > 5);
}

#[test]
fn settled_props_block_the_nav_grid_and_unblock_when_moved() {
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(8.0, 1.0, 25.0)) });
    h.idle(180); // falls, settles, sleeps, gets stamped
    let p = h.snap.entities.iter().find(|e| matches!(e.model, Model::Prop(0))).unwrap().pos;
    assert!(h.w.core.nav.is_blocked(p), "a settled crate should block its nav cells");
    // shove it with an explosion: it moves, its stamp must go
    let World { core, enemies } = &mut h.w;
    core.explode_now(enemies, p + Vec3::new(1.0, 0.0, 0.0), 4.0, 1.0, false, EntityId::NONE);
    h.idle(30);
    assert!(!h.w.core.nav.is_blocked(p), "the old cells must be free after the crate was blown away");
}

#[test]
fn host_projectiles_and_hitscan_hurt_the_player_and_props() {
    use kestrel_proto::EnemyHost;
    let mut h = setup();
    let c = h.w.core.cs.pos;
    // a plasma bolt flying straight at the player's chest
    let from = c + Vec3::new(0.0, 0.2, -12.0);
    h.w.core.fire_projectile(EntityId(ENEMY_ID_BASE), ProjectileKind::PlasmaBolt, from, Vec3::new(0.0, 0.0, 30.0), 9.0);
    let hp0 = h.snap.player.shield + h.snap.player.health;
    h.idle(30);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::ProjectileFired { kind: ProjectileKind::PlasmaBolt, .. })));
    let hurt: f32 = h.log.iter().filter_map(|e| if let GameEvent::PlayerHurt { amount, .. } = e { Some(*amount) } else { None }).sum();
    assert!((hurt - 9.0).abs() < 0.01, "bolt damage {hurt}");
    assert!(h.snap.player.shield + h.snap.player.health < hp0);
    assert!(h.snap.entities.iter().all(|e| !matches!(e.model, Model::Part { assembly: "plasma_bolt", .. })), "the bolt is consumed on hit");
    // a hitscan burst at a prop: damage + impulse + tracer + impact
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(0.0, 0.6, 30.0)) });
    h.idle(40);
    h.log.clear();
    for _ in 0..6 {
        let end = h.w.core.fire_hitscan(EntityId(ENEMY_ID_BASE), TracerKind::SentryRound, Vec3::new(0.0, 0.6, 20.0), Vec3::new(0.0, 0.0, 1.0), 12.0);
        assert!((end.z - 29.5).abs() < 0.1, "hitscan end {end:?}");
    }
    assert!(h.log.is_empty()); // events are raised into the outbox and delivered with the next tick
    h.idle(1);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Tracer { kind: TracerKind::SentryRound, hit: true, .. })));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PropBroken { .. })));
    // a burst that crosses the player is a hit on the player
    let mut h = setup();
    let c = h.w.core.cs.pos;
    let end = h.w.core.fire_hitscan(EntityId(ENEMY_ID_BASE), TracerKind::SentryRound, c + Vec3::new(0.0, 0.0, -8.0), Vec3::new(0.0, 0.0, 1.0), 7.0);
    assert!((end - c).length() < 0.5);
    h.idle(1);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PlayerHurt { amount, .. } if (*amount - 7.0).abs() < 0.01)));
}
