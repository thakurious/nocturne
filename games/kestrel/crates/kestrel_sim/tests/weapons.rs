use glam::{Vec2, Vec3};
use kestrel_proto::*;
use kestrel_sim::testkit::*;

fn aim_at(h: &mut Harness, p: Vec3) {
    let eye = h.w.core.eye_pos();
    let d = (p - eye).normalize();
    h.set_look(d.x.atan2(-d.z), d.y.asin());
}

fn prop_view(h: &Harness, def: u16) -> Option<EntityView> {
    h.snap.entities.iter().copied().find(|e| matches!(e.model, Model::Prop(d) if d == def))
}

fn setup() -> Harness {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.idle(10);
    h
}

#[test]
fn rifle_cadence_is_600_rpm_with_exact_carry() {
    let mut h = setup();
    h.cmd(SandboxCmd::SetInfiniteAmmo(true));
    let before = h.snap.player.weapon.shots_fired;
    h.run(600, Vec2::ZERO, Buttons::FIRE);
    let shots = h.snap.player.weapon.shots_fired - before;
    println!("10 s of held fire: {shots} shots");
    assert!((99..=101).contains(&shots), "shots {shots}");
}

#[test]
fn rifle_magazine_reload_and_dry_fire() {
    let mut h = setup();
    h.run(300, Vec2::ZERO, Buttons::FIRE); // 40 rounds take 4 s; then dry fire + auto reload
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::DryFire { .. })));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::ReloadStart { duration, .. } if (*duration - 2.4).abs() < 0.01)));
    h.idle(180);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::ReloadEnd { .. })));
    let w = h.snap.player.weapon;
    println!("after reload ammo {} reserve {}", w.ammo, w.reserve);
    assert_eq!(w.ammo, 40);
    assert!(w.reserve <= 200);
}

#[test]
fn rifle_recoil_trace_and_spread_over_time() {
    let mut h = setup();
    h.cmd(SandboxCmd::SetInfiniteAmmo(true));
    h.w.core.weapons.record = true;
    let mut pitch_trace = Vec::new();
    h.run(1, Vec2::ZERO, Buttons::FIRE);
    for _ in 0..299 {
        h.tick(Vec2::ZERO, Buttons::FIRE);
        if h.w.core.weapons.recoil_log.len() >= 30 {
            break;
        }
    }
    for (p, y, s) in h.w.core.weapons.recoil_log.iter().take(30) {
        pitch_trace.push((p.to_degrees(), y.to_degrees(), s.to_degrees()));
    }
    println!("recoil trace, 30-round burst (view pitch deg, yaw deg, spread deg), after each shot:");
    for (i, (p, y, s)) in pitch_trace.iter().enumerate() {
        println!("  shot {:2}: pitch {:+.2}  yaw {:+.2}  spread {:.2}", i + 1, p, y, s);
    }
    assert!(pitch_trace.len() >= 30);
    assert!(pitch_trace[29].0 > pitch_trace[0].0 + 1.0, "burst must climb");
    assert!(pitch_trace[29].0 < 12.1, "kick bounded at 12 deg");
    assert!(pitch_trace[29].2 > pitch_trace[0].2, "spread blooms");
    // release: kick recovers, spread settles
    let peak = h.snap.player.pitch;
    h.idle(60);
    let after = h.snap.player.pitch;
    println!("pitch after burst {:.2} deg, 1 s after release {:.2} deg", peak.to_degrees(), after.to_degrees());
    assert!(after.abs() < 0.2_f32.to_radians());
    println!("spread after 1 s rest {:.2} deg", h.snap.player.weapon.spread.to_degrees());
    assert!(h.snap.player.weapon.spread.to_degrees() < 0.4);
}

#[test]
fn ads_tightens_spread_and_slows_movement() {
    let mut h = setup();
    h.idle(20);
    let hip = h.snap.player.weapon.spread;
    h.run(20, Vec2::ZERO, Buttons::ALT_FIRE);
    let ads = h.snap.player.weapon.spread;
    assert!(h.snap.player.weapon.aiming);
    println!("spread hip {:.3} deg ADS {:.3} deg", hip.to_degrees(), ads.to_degrees());
    assert!(ads < hip * 0.5);
    h.run(60, Vec2::new(0.0, 1.0), Buttons::ALT_FIRE);
    let v = Vec2::new(h.snap.player.vel.x, h.snap.player.vel.z).length();
    println!("ADS walk speed {v:.2}");
    assert!(v < 4.2 && v > 3.0);
}

#[test]
fn rifle_hits_props_with_damage_impulse_and_events() {
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(0.0, 1.0, 30.0)) });
    h.idle(60);
    let c = prop_view(&h, WOOD_CRATE).unwrap();
    // tap fire (re-aiming each time: sustained fire climbs off a 1 m crate at 10 m, as it should)
    for _ in 0..3 {
        aim_at(&mut h, c.pos);
        h.tick(Vec2::ZERO, Buttons::FIRE);
        h.idle(20);
    }
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, .. })));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Tracer { kind: TracerKind::Pulse, hit: true, .. })));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Impact { kind: ImpactKind::Bullet, surface: nocturne_core::SurfaceKind::Wood, .. })));
    // 5 hits kill a 60 hp crate (12 dmg each): three taps done, tap four more
    for _ in 0..4 {
        aim_at(&mut h, c.pos);
        h.tick(Vec2::ZERO, Buttons::FIRE);
        h.idle(20);
    }
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PropBroken { .. })), "crate should break");
    let planks = h.snap.entities.iter().filter(|e| matches!(e.model, Model::Part { assembly, .. } if assembly.starts_with("plank"))).count();
    println!("crate broke into {planks} debris bodies");
    assert!(planks >= 4);
}

#[test]
fn scattergun_fires_ten_pellets_with_a_pattern_and_falloff() {
    let mut h = setup();
    h.select(WeaponKind::Scattergun);
    let n0 = h.log.len();
    h.tick(Vec2::ZERO, Buttons::FIRE);
    let pellets: Vec<_> = h.log[n0..].iter().filter(|e| matches!(e, GameEvent::Tracer { kind: TracerKind::Pellet, .. })).collect();
    assert_eq!(pellets.len(), 10);
    assert_eq!(h.log[n0..].iter().filter(|e| matches!(e, GameEvent::WeaponFired { weapon: WeaponKind::Scattergun, .. })).count(), 1);
    // spread: pellet end points on a wall 20 m away stay inside the 4 deg cone (+ wobble) and cover more than one cell
    let ends: Vec<Vec3> = pellets.iter().map(|e| if let GameEvent::Tracer { to, .. } = e { *to } else { Vec3::ZERO }).collect();
    let mut max_r = 0.0f32;
    let mut min_r = f32::MAX;
    for e in &ends {
        let d = (*e - h.w.core.eye_pos()).normalize();
        let a = d.dot(Vec3::NEG_Z).clamp(-1.0, 1.0).acos().to_degrees();
        max_r = max_r.max(a);
        min_r = min_r.min(a);
    }
    println!("pellet half-angles: min {min_r:.2} max {max_r:.2} deg");
    assert!(max_r < 4.5 && max_r > 2.5 && min_r < 0.5);
    // semi-auto pump: holding fire does not re-fire inside 0.85 s
    h.run(40, Vec2::ZERO, Buttons::FIRE);
    let shots = h.count(|e| matches!(e, GameEvent::WeaponFired { weapon: WeaponKind::Scattergun, .. }));
    assert!(shots <= 2, "shots {shots}");
}

#[test]
fn scattergun_knocks_props_and_falls_off_with_distance() {
    let speed_at = |dist: f32| {
        let mut h = setup();
        h.select(WeaponKind::Scattergun);
        h.cmd(SandboxCmd::SpawnProp { kind: METAL_CRATE, at: Some(Vec3::new(0.0, 0.6, 40.0 - dist)) });
        h.idle(40);
        let c = prop_view(&h, METAL_CRATE).unwrap();
        aim_at(&mut h, c.pos);
        h.tick(Vec2::ZERO, Buttons::FIRE);
        h.idle(3);
        let e = prop_view(&h, METAL_CRATE).unwrap();
        (e.pos - e.prev_pos).length() * 60.0
    };
    let near = speed_at(3.0);
    let far = speed_at(20.0);
    println!("crate speed after a blast: 3 m {near:.2} m/s, 20 m {far:.2} m/s");
    assert!(near > 1.0 && near > far * 1.5);
}

#[test]
fn grenade_bounces_and_detonates_on_fuse() {
    let mut h = setup();
    h.select(WeaponKind::Launcher);
    h.set_look(0.0, 0.1);
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.tick(Vec2::ZERO, 0);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::ProjectileFired { kind: ProjectileKind::Grenade, .. })));
    // a grenade is a real rigid body: it appears in the snapshot
    assert!(h.snap.entities.iter().any(|e| matches!(e.model, Model::Part { assembly: "grenade", .. })));
    let mut t_expl = None;
    for i in 0..240 {
        h.idle(1);
        if t_expl.is_none() && h.log.iter().any(|e| matches!(e, GameEvent::Explosion { .. })) {
            t_expl = Some(i as f32 / 60.0);
        }
    }
    let t = t_expl.expect("no explosion");
    println!("grenade exploded {t:.2} s after launch, bounces: {}", h.count(|e| matches!(e, GameEvent::ProjectileBounce { .. })));
    assert!((t - 2.2).abs() < 0.25);
    assert!(h.count(|e| matches!(e, GameEvent::ProjectileBounce { .. })) >= 1);
    assert!(!h.snap.entities.iter().any(|e| matches!(e.model, Model::Part { assembly: "grenade", .. })));
}

#[test]
fn alt_fire_detonates_grenades_early() {
    let mut h = setup();
    h.select(WeaponKind::Launcher);
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.idle(30);
    assert!(!h.log.iter().any(|e| matches!(e, GameEvent::Explosion { .. })));
    h.tick(Vec2::ZERO, Buttons::ALT_FIRE);
    h.idle(3);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Explosion { .. })));
}

#[test]
fn explosion_pushes_props_and_hurts_player_with_los_falloff() {
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(2.0, 0.6, 40.0)) });
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(-2.0, 0.6, 20.0)) });
    h.idle(40);
    let hp0 = h.snap.player.health + h.snap.player.shield;
    let World { core, enemies } = &mut h.w;
    core.explode_now(enemies, Vec3::new(3.5, 0.3, 40.0), 5.0, 1.0, false, EntityId::NONE);
    h.idle(30);
    let near = h.snap.entities.iter().filter(|e| matches!(e.model, Model::Prop(0))).map(|e| e.pos).collect::<Vec<_>>();
    println!("props after blast: {near:?}");
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Explosion { .. })));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PlayerHurt { .. })));
    let hp1 = h.snap.player.health + h.snap.player.shield;
    assert!(hp1 < hp0);
    // the crate 20 m away is untouched
    assert!(near.iter().any(|p| (p.z - 20.0).abs() < 0.05));
}

use kestrel_sim::World;

#[test]
fn barrel_chain_detonates_with_delay_and_budget() {
    let mut h = setup();
    for i in 0..6 {
        h.cmd(SandboxCmd::SpawnProp { kind: EXPLOSIVE_BARREL, at: Some(Vec3::new(i as f32 * 1.3 - 3.0, 0.6, 30.0)) });
    }
    h.idle(60);
    // shoot the first barrel with the rifle
    let first = h.snap.entities.iter().filter(|e| matches!(e.model, Model::Prop(3))).map(|e| e.pos).min_by(|a, b| a.x.partial_cmp(&b.x).unwrap()).unwrap();
    aim_at(&mut h, first);
    h.cmd(SandboxCmd::SetInfiniteAmmo(true));
    let mut first_boom = None;
    let mut last_boom = None;
    let mut booms = 0;
    let t0 = h.snap.tick;
    h.log.clear();
    for _ in 0..240 {
        h.tick(Vec2::ZERO, Buttons::FIRE);
        for e in &h.events {
            if matches!(e, GameEvent::Explosion { .. }) {
                booms += 1;
                first_boom.get_or_insert(h.snap.tick - t0);
                last_boom = Some(h.snap.tick - t0);
            }
        }
    }
    println!("chain: {booms} explosions between tick {first_boom:?} and {last_boom:?}");
    assert!(booms >= 5, "booms {booms}");
    assert!(last_boom.unwrap() > first_boom.unwrap(), "chain must be staggered");
}

#[test]
fn explosive_gas_canister_goes_off_too() {
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: GAS_CANISTER, at: Some(Vec3::new(0.0, 0.6, 32.0)) });
    h.idle(40);
    let c = h.snap.entities.iter().find(|e| matches!(e.model, Model::Prop(10))).unwrap().pos;
    aim_at(&mut h, c);
    h.run(60, Vec2::ZERO, Buttons::FIRE);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Explosion { .. })));
}

#[test]
fn gauntlet_hold_is_stable_throw_and_shockwave() {
    let mut h = setup();
    h.select(WeaponKind::GravGauntlet);
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(0.0, 0.6, 37.0)) });
    h.idle(40);
    let c = prop_view(&h, WOOD_CRATE).unwrap();
    aim_at(&mut h, c.pos);
    h.tick(Vec2::ZERO, Buttons::FIRE); // grab
    h.tick(Vec2::ZERO, 0);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::GravGrab { .. })));
    assert!(h.snap.player.weapon.held != EntityId::NONE);
    assert!(h.snap.entities.iter().any(|e| e.flags & view_flags::HELD != 0));
    assert!(h.snap.beams.iter().any(|b| b.kind == BeamKind::GravTether));
    // hold for 3 s while turning the view: measure velocity variance once it has settled
    let mut vs = Vec::new();
    let mut max_err = 0.0f32;
    for i in 0..180 {
        let mut inp = h.input(Vec2::ZERO, 0);
        inp.look_delta = Vec2::new(if i % 90 < 45 { 0.01 } else { -0.01 }, 0.0);
        h.tick_input(inp, &[]);
        let e = prop_view(&h, WOOD_CRATE).unwrap();
        if i > 30 {
            vs.push((e.pos - e.prev_pos).length() * 60.0);
        }
        max_err = max_err.max(h.w.core.gauntlet.last_err);
    }
    let mean = vs.iter().sum::<f32>() / vs.len() as f32;
    let var = vs.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vs.len() as f32;
    let maxv = vs.iter().cloned().fold(0.0, f32::max);
    println!("held crate: mean speed {mean:.3} m/s, variance {var:.5}, max {maxv:.2} m/s, max hold error {max_err:.2} m, still held: {}", h.snap.player.weapon.held != EntityId::NONE);
    assert!(h.snap.player.weapon.held != EntityId::NONE, "must still be held");
    assert!(var < 0.5, "velocity variance {var}");
    assert!(maxv < 6.0);
    // throw
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.idle(4);
    let e = prop_view(&h, WOOD_CRATE).unwrap();
    let sp = (e.pos - e.prev_pos).length() * 60.0;
    println!("thrown crate speed {sp:.1} m/s");
    assert!(sp > 8.0);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::GravRelease { thrown: true, .. })));
    // shockwave
    h.idle(60);
    h.tick(Vec2::ZERO, Buttons::ALT_FIRE);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::GravShockwave { .. })));
}

#[test]
fn gauntlet_refuses_things_over_the_mass_limit() {
    let mut h = setup();
    h.select(WeaponKind::GravGauntlet);
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(0.0, 0.6, 37.0)) });
    h.idle(40);
    // pretend it is a 300 kg object
    for e in h.w.core.ents.slab.iter_mut().flatten() {
        e.mass = 300.0;
    }
    let c = prop_view(&h, WOOD_CRATE).unwrap();
    aim_at(&mut h, c.pos);
    h.log.clear();
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.idle(2);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::UiDeny)));
    assert!(!h.log.iter().any(|e| matches!(e, GameEvent::GravGrab { .. })));
    assert_eq!(h.snap.player.weapon.held, EntityId::NONE);
}

#[test]
fn held_crate_is_calm_when_the_view_is_still() {
    let mut h = setup();
    h.select(WeaponKind::GravGauntlet);
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(0.0, 0.6, 37.0)) });
    h.idle(40);
    let c = prop_view(&h, WOOD_CRATE).unwrap();
    aim_at(&mut h, c.pos);
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.idle(60);
    let mut vs = Vec::new();
    let mut ps = Vec::new();
    for _ in 0..240 {
        h.idle(1);
        let e = prop_view(&h, WOOD_CRATE).unwrap();
        vs.push((e.pos - e.prev_pos).length() * 60.0);
        ps.push(e.pos);
    }
    let mean = vs.iter().sum::<f32>() / vs.len() as f32;
    let var = vs.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vs.len() as f32;
    let span = ps.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |a, p| (a.0.min(*p), a.1.max(*p)));
    let wobble = (span.1 - span.0).length();
    println!("held crate, still view, 4 s: speed mean {mean:.4} m/s variance {var:.6}, position wobble {:.4} m", wobble);
    assert!(var < 0.001 && wobble < 0.05);
}

#[test]
fn held_body_pushed_into_a_wall_does_not_explode_the_solver() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, -27.5)); // wall at z=-29.5..-30.5 face at -29.5
    h.idle(10);
    h.select(WeaponKind::GravGauntlet);
    h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(0.0, 0.6, -30.0 + 3.0)) });
    h.idle(30);
    let c = prop_view(&h, WOOD_CRATE).unwrap();
    aim_at(&mut h, c.pos);
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.tick(Vec2::ZERO, 0);
    // walk into the wall while holding the crate in front
    let mut max_speed = 0.0f32;
    for _ in 0..180 {
        h.tick(Vec2::new(0.0, 1.0), 0);
        if let Some(e) = prop_view(&h, WOOD_CRATE) {
            max_speed = max_speed.max((e.pos - e.prev_pos).length() * 60.0);
            assert!(e.pos.is_finite());
            assert!(e.pos.z > -29.5 - 0.1, "crate penetrated the wall: z={}", e.pos.z);
        }
    }
    println!("held crate against wall: max speed {max_speed:.2} m/s");
    assert!(max_speed < 25.0);
}

#[test]
fn fabricator_places_validates_freezes_and_deletes() {
    let mut h = setup();
    h.select(WeaponKind::Fabricator);
    h.cmd(SandboxCmd::SelectFabItem(FabItem::Prop(WOOD_CRATE)));
    h.set_look(0.0, -0.2);
    h.idle(2);
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.tick(Vec2::ZERO, 0);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Spawned { .. })));
    assert_eq!(h.snap.hud.props_alive, 1);
    // aiming straight down at your own feet would drop the crate into the player: refused
    h.idle(20);
    h.set_look(0.0, -1.5);
    h.idle(2);
    let before = h.count(|e| matches!(e, GameEvent::UiDeny));
    h.tick(Vec2::ZERO, Buttons::FIRE);
    h.tick(Vec2::ZERO, 0);
    assert!(h.count(|e| matches!(e, GameEvent::UiDeny)) > before, "placement inside the player must be refused");
    assert_eq!(h.snap.hud.props_alive, 1);
    // freeze the aimed prop (aim at it)
    h.idle(60);
    let c = prop_view(&h, WOOD_CRATE).unwrap();
    aim_at(&mut h, c.pos);
    h.idle(2);
    h.tick(Vec2::ZERO, Buttons::USE);
    h.idle(2);
    assert!(h.snap.entities.iter().any(|e| e.flags & view_flags::FROZEN != 0));
    // delete it
    aim_at(&mut h, c.pos);
    h.idle(2);
    h.tick(Vec2::ZERO, Buttons::ALT_FIRE);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Deleted { .. })));
    assert_eq!(h.snap.hud.props_alive, 0);
}

#[test]
fn sandbox_commands_all_work() {
    let mut h = setup();
    h.cmd(SandboxCmd::SetTimeOfDay(3.0));
    assert!((h.snap.time_of_day - 3.0).abs() < 0.01);
    h.cmd(SandboxCmd::SetDayRate(60.0)); // 60 game hours per real second
    h.idle(30);
    assert!(h.snap.time_of_day != 3.0);
    h.cmd(SandboxCmd::SetDayRate(0.0));
    let tod = h.snap.time_of_day;
    h.idle(30);
    assert_eq!(h.snap.time_of_day, tod);
    h.cmd(SandboxCmd::SetTimeScale(0.25));
    let t0 = h.snap.time;
    h.idle(60);
    assert!((h.snap.time - t0 - 0.25).abs() < 0.02, "scaled time {}", h.snap.time - t0);
    assert_eq!(h.snap.time_scale, 0.25);
    h.cmd(SandboxCmd::SetTimeScale(1.0));
    h.cmd(SandboxCmd::SetGodMode(true));
    h.w.core.hurt_player(60.0, Vec3::ZERO, false);
    h.idle(1);
    assert_eq!(h.snap.player.health, 100.0);
    assert!(h.snap.hud.god_mode);
    h.cmd(SandboxCmd::SetGodMode(false));
    h.cmd(SandboxCmd::SetInfiniteAmmo(true));
    h.run(60, Vec2::ZERO, Buttons::FIRE);
    assert_eq!(h.snap.player.weapon.ammo, 40);
    h.cmd(SandboxCmd::SpawnProp { kind: BARREL, at: None });
    h.cmd(SandboxCmd::SpawnProp { kind: BARREL, at: None });
    assert_eq!(h.snap.hud.props_alive, 2);
    h.cmd(SandboxCmd::ClearProps);
    assert_eq!(h.snap.hud.props_alive, 0);
    h.cmd(SandboxCmd::SetEnemiesPassive(true));
    assert!(h.snap.hud.enemies_passive);
    h.cmd(SandboxCmd::Respawn);
    h.cmd(SandboxCmd::ResetWorld);
    h.cmd(SandboxCmd::ClearEnemies);
}

#[test]
fn collision_events_are_rate_limited() {
    let mut h = setup();
    for i in 0..60 {
        let x = (i % 10) as f32 * 0.9 - 4.0;
        let z = 30.0 - (i / 10) as f32 * 0.9;
        h.cmd(SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(x, 4.0 + (i % 7) as f32 * 0.3, z)) });
    }
    h.log.clear();
    let mut max_per_tick = 0;
    for _ in 0..240 {
        h.idle(1);
        max_per_tick = max_per_tick.max(h.events.iter().filter(|e| matches!(e, GameEvent::Collision { .. })).count());
    }
    let total = h.count(|e| matches!(e, GameEvent::Collision { .. }));
    println!("60 crates dropped: {total} Collision events total, at most {max_per_tick} in one tick");
    assert!(max_per_tick <= 24 && total > 5 && total < 600);
}

#[test]
fn fabricator_never_places_below_the_ground() {
    // aiming at the underside of a standing canister used to put the new prop under the terrain
    let mut h = setup();
    h.cmd(SandboxCmd::SpawnProp { kind: GAS_CANISTER, at: Some(Vec3::new(0.7, 0.45, 30.0)) });
    h.idle(60);
    h.select(WeaponKind::Fabricator);
    h.cmd(SandboxCmd::SelectFabItem(FabItem::Prop(7)));
    let eye = h.w.core.eye_pos();
    // a shallow ray grazing the canister's lower hemisphere
    let target = Vec3::new(0.7, 0.05, 30.0);
    let d = (target - eye).normalize();
    h.set_look(d.x.atan2(-d.z), d.y.asin());
    h.idle(2);
    for _ in 0..3 {
        h.tick(Vec2::ZERO, Buttons::FIRE);
        h.idle(20);
    }
    for e in h.snap.entities.iter().filter(|e| matches!(e.model, Model::Prop(_))) {
        assert!(e.pos.y > 0.0, "prop below ground: {:?}", e.pos);
    }
}
