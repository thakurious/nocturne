use kestrel_proto::*;
use kestrel_sim::testkit::*;
use kestrel_sim::*;
use std::sync::OnceLock;

fn real_level() -> &'static nocturne_procgen::types::LevelDesc {
    static L: OnceLock<nocturne_procgen::types::LevelDesc> = OnceLock::new();
    L.get_or_init(|| {
        let t = std::time::Instant::now();
        let l = nocturne_procgen::generate_level(&nocturne_procgen::types::LevelGenParams::fast());
        eprintln!("level generated in {:.1}s: {} statics, {} dynamics, {} enemy spawns", t.elapsed().as_secs_f32(), l.statics.len(), l.dynamics.len(), l.enemy_spawns.len());
        l
    })
}

#[test]
fn flat_level_bot_soak_3600_ticks_has_no_invariant_failures() {
    let r = run_headless(&flat_level(), 3600, true);
    println!("{}", r.json);
    assert!(r.failures.is_empty(), "failures: {:#?}", r.failures);
    assert!(r.json.contains("\"WeaponFired\""));
    assert!(r.json.contains("\"Explosion\""));
    assert!(r.json.contains("\"GravGrab\""));
    assert!(r.json.contains("\"Spawned\""));
}

#[test]
fn real_level_bot_soak_3600_ticks_and_perf() {
    let level = real_level();
    let t = std::time::Instant::now();
    let r = run_headless(level, 3600, true);
    println!("wall {:.2}s for 3600 ticks incl. world build", t.elapsed().as_secs_f32());
    println!("{}", r.json);
    assert!(r.failures.is_empty(), "failures: {:#?}", r.failures);
}

#[test]
fn real_level_idle_world_perf() {
    let level = real_level();
    let r = run_headless(level, 600, false);
    println!("idle: {}", r.json);
    assert!(r.failures.is_empty(), "failures: {:#?}", r.failures);
}

#[test]
fn killed_machines_shed_rigid_body_debris_on_the_real_level() {
    use glam::Vec3;
    let level = real_level();
    let mut h = Harness::with_level(level);
    h.cmd(SandboxCmd::ClearEnemies);
    h.cmd(SandboxCmd::SetEnemiesPassive(true));
    let spawn = level.player_spawn.pos;
    for kind in [EnemyKind::Wasp, EnemyKind::Tick, EnemyKind::Sentry] {
        let before = h.snap.entities.iter().filter(|e| !e.id.is_enemy() && matches!(e.model, Model::Part { .. })).count();
        h.cmd(SandboxCmd::SpawnEnemy { kind, at: Some(spawn + Vec3::new(6.0, 1.0, -6.0)) });
        h.idle(30);
        let mut vols = Vec::new();
        h.w.enemies.volumes(&mut vols);
        let v = vols[0];
        let World { core, enemies } = &mut h.w;
        let killed = enemies.damage(core, v.id, 1000.0, Vec3::ZERO, v.center);
        assert!(killed);
        h.idle(30);
        let after = h.snap.entities.iter().filter(|e| !e.id.is_enemy() && matches!(e.model, Model::Part { .. })).count();
        println!("{kind:?}: {} sim-owned debris bodies after the kill", after - before);
        assert!(after >= before + 3, "{kind:?} should shed parts");
        h.cmd(SandboxCmd::ClearProps);
    }
}

/// Long soak over several seeds. `cargo test --release -p kestrel_sim --test soak -- --ignored --nocapture`
#[test]
#[ignore]
fn long_soak_many_seeds() {
    let flat = flat_level();
    for seed in 1..=6u64 {
        let r = run_headless_seeded(&flat, 18000, true, seed);
        println!("flat seed {seed}: {}", &r.json[..r.json.len().min(300)]);
        assert!(r.failures.is_empty(), "seed {seed}: {:#?}", r.failures);
    }
    let level = real_level();
    for seed in [11u64, 12, 13] {
        let r = run_headless_seeded(level, 18000, true, seed);
        println!("real seed {seed}: {}", &r.json[..r.json.len().min(420)]);
        assert!(r.failures.is_empty(), "seed {seed}: {:#?}", r.failures);
    }
}

/// Where do the physics spikes come from? `--ignored --nocapture`
#[test]
#[ignore]
fn physics_spike_census() {
    let level = real_level();
    let mut w = World::new(level, 13);
    let mut bot = kestrel_sim::bot::Bot::new(13);
    let mut snap = Snapshot::default();
    let mut ev = Vec::new();
    for t in 0..18000u64 {
        let (inp, cmds) = bot.step(&w);
        ev.clear();
        w.tick(&inp, &cmds, &mut ev);
        w.snapshot(&mut snap);
        if snap.stats.physics_ms > 1.5 {
            let names: Vec<&str> = ev.iter().map(event_name).filter(|n| !matches!(*n, "Footstep" | "EnemyStep")).collect();
            println!("t{} physics {:.2} ms awake {} contacts {} bodies {} events {:?}", t + 1, snap.stats.physics_ms, snap.stats.awake_bodies, snap.stats.contacts, snap.stats.bodies, names);
        }
    }
}

#[test]
#[ignore]
fn bot_walk_census() {
    let level = flat_level();
    let mut w = World::new(&level, 5);
    let mut bot = kestrel_sim::bot::Bot::new(5);
    let mut ev = Vec::new();
    for t in 0..6000u64 {
        let (inp, cmds) = bot.step(&w);
        ev.clear();
        w.tick(&inp, &cmds, &mut ev);
        if t % 240 == 0 {
            let c = &w.core;
            println!("bot t{} feet {:?} alive {} crouched {} speed {:.2} weapon {:?} held {:?} stride {:.0}", t, c.feet_pos(), c.player.alive, c.player.crouched, c.player_speed_h(), c.weapons.kind, c.gauntlet.held, c.player.stride);
        }
    }
}

#[test]
fn real_level_spawn_state_is_sane() {
    use glam::Vec2;
    let level = real_level();
    let mut h = Harness::with_level(level);
    h.cmd(SandboxCmd::SetEnemiesPassive(true));
    h.idle(60);
    let p = h.snap.player;
    let spawn = level.player_spawn.pos;
    println!("spawn {spawn:?}, eye {:?}, grounded {}, yaw {:.2}, entities {}, enemies {}", p.eye, p.grounded, p.yaw, h.snap.entities.len(), h.snap.hud.enemies_alive);
    assert!(p.grounded && p.alive);
    assert!((p.eye.y - (spawn.y + 1.62)).abs() < 0.12, "eye {:?} vs spawn {spawn:?}", p.eye);
    assert!((p.eye.x - spawn.x).abs() < 0.2 && (p.eye.z - spawn.z).abs() < 0.2);
    assert_eq!(h.snap.hud.props_alive as usize, level.dynamics.len());
    assert_eq!(h.snap.hud.enemies_alive as usize, level.enemy_spawns.len());
    // walk 20 m forward across the yard without getting stuck
    h.run(300, Vec2::new(0.0, 1.0), 0);
    let d = (h.snap.player.eye - p.eye).length();
    println!("walked {:.1} m in 5 s", (h.snap.player.eye - Vec3::new(spawn.x, spawn.y + 1.62, spawn.z)).length());
    assert!(d > 4.0, "the player should be able to walk away from the spawn, moved {d}");
}
use glam::Vec3;
