use glam::{Vec2, Vec3};
use kestrel_proto::*;
use kestrel_sim::bot::Bot;
use kestrel_sim::testkit::*;
use kestrel_sim::World;

fn fingerprint(s: &Snapshot) -> String {
    format!("{:?}", (s.tick, s.time, s.time_of_day, s.time_scale, &s.player, &s.entities, &s.lights, &s.beams, &s.hud))
}

/// Run a bot-driven world for `n` ticks, recording every input; returns (world, inputs, per-tick event debug).
fn drive(level: &nocturne_procgen::types::LevelDesc, n: usize) -> (World, Vec<(PlayerInput, Vec<SandboxCmd>)>, Vec<String>) {
    let mut w = World::new(level, 99);
    let mut bot = Bot::new(99);
    let mut rec = Vec::new();
    let mut evs = Vec::new();
    let mut ev = Vec::new();
    for _ in 0..n {
        let (inp, cmds) = bot.step(&w);
        ev.clear();
        w.tick(&inp, &cmds, &mut ev);
        evs.push(format!("{ev:?}"));
        rec.push((inp, cmds));
    }
    (w, rec, evs)
}

#[test]
fn two_worlds_same_seed_same_inputs_are_identical_after_600_ticks() {
    let level = flat_level();
    let (wa, rec, evs_a) = drive(&level, 600);
    // replay the recorded inputs on a fresh world
    let mut wb = World::new(&level, 99);
    let mut evs_b = Vec::new();
    let mut ev = Vec::new();
    for (inp, cmds) in &rec {
        ev.clear();
        wb.tick(inp, cmds, &mut ev);
        evs_b.push(format!("{ev:?}"));
    }
    let (mut sa, mut sb) = (Snapshot::default(), Snapshot::default());
    wa.snapshot(&mut sa);
    wb.snapshot(&mut sb);
    assert_eq!(fingerprint(&sa), fingerprint(&sb), "snapshots diverged");
    assert_eq!(evs_a, evs_b, "event streams diverged");
    assert!(sa.entities.len() > 3, "the bot should have made things happen");
}

#[test]
fn determinism_holds_on_the_real_level_too() {
    let level = nocturne_procgen::generate_level(&nocturne_procgen::types::LevelGenParams::fast());
    let (wa, rec, _) = drive(&level, 600);
    let mut wb = World::new(&level, 99);
    let mut ev = Vec::new();
    for (inp, cmds) in &rec {
        ev.clear();
        wb.tick(inp, cmds, &mut ev);
    }
    let (mut sa, mut sb) = (Snapshot::default(), Snapshot::default());
    wa.snapshot(&mut sa);
    wb.snapshot(&mut sb);
    assert_eq!(fingerprint(&sa), fingerprint(&sb), "real-level snapshots diverged");
}

#[test]
fn different_seed_gives_different_pellets() {
    let level = flat_level();
    let run = |seed| {
        let mut h = Harness::with_level(&level);
        h.w.core.seed = seed;
        h.teleport(Vec3::new(0.0, 0.0, 40.0));
        h.select(WeaponKind::Scattergun);
        h.tick(Vec2::ZERO, Buttons::FIRE);
        format!("{:?}", h.events.iter().filter(|e| matches!(e, GameEvent::Tracer { .. })).collect::<Vec<_>>())
    };
    assert_ne!(run(1), run(2));
    assert_eq!(run(1), run(1));
}

#[test]
fn save_load_round_trip() {
    let level = flat_level();
    let (mut w, _, _) = drive(&level, 700);
    // give it a frozen prop and a primed state too
    let mut ev = Vec::new();
    w.tick(&PlayerInput::default(), &[SandboxCmd::SpawnProp { kind: WOOD_CRATE, at: Some(Vec3::new(3.0, 1.0, 20.0)) }], &mut ev);
    for _ in 0..60 {
        w.tick(&PlayerInput::default(), &[], &mut ev);
    }
    let bytes = w.save();
    println!("save size: {} bytes for {} entities", bytes.len(), { let mut s = Snapshot::default(); w.snapshot(&mut s); s.entities.len() });
    let mut s0 = Snapshot::default();
    w.snapshot(&mut s0);

    // 1) load into a fresh world: state is re-saved byte for byte, and the snapshot matches
    let mut w2 = World::new(&level, 99);
    w2.load(&bytes).expect("load");
    assert_eq!(w2.save(), bytes, "save(load(save)) must be identical");
    let mut s2 = Snapshot::default();
    w2.snapshot(&mut s2);
    let key = |s: &Snapshot| {
        let mut v: Vec<_> = s.entities.iter().map(|e| (e.id.0, format!("{:?}", e.model), e.pos.to_array().map(|x| x.to_bits()), e.rot.to_array().map(|x| x.to_bits()), e.flags & view_flags::FROZEN)).collect();
        v.sort();
        v
    };
    assert_eq!(key(&s0), key(&s2));
    assert_eq!(s0.player.health, s2.player.health);
    assert_eq!(s0.player.weapon.ammo, s2.player.weapon.ammo);
    assert_eq!(s0.player.weapon.kind, s2.player.weapon.kind);
    assert_eq!(s0.time_of_day, s2.time_of_day);
    assert_eq!(s0.hud.kills, s2.hud.kills);

    // 2) load back into the SAME world after it moved on: it rewinds
    for _ in 0..200 {
        w.tick(&PlayerInput { move_axis: Vec2::new(0.0, 1.0), ..Default::default() }, &[], &mut ev);
    }
    w.load(&bytes).expect("load into running world");
    let mut s3 = Snapshot::default();
    w.snapshot(&mut s3);
    assert_eq!(key(&s0), key(&s3));

    // 3) the loaded world keeps ticking without trouble
    for _ in 0..300 {
        w2.tick(&PlayerInput::default(), &[], &mut ev);
    }
    let mut s4 = Snapshot::default();
    w2.snapshot(&mut s4);
    assert!(kestrel_sim::check_invariants(&w2, &s4).is_none());
}

#[test]
fn load_rejects_garbage_and_leaves_the_world_alone() {
    let level = flat_level();
    let mut w = World::new(&level, 1);
    let mut ev = Vec::new();
    w.tick(&PlayerInput::default(), &[SandboxCmd::SpawnProp { kind: 0, at: Some(Vec3::new(0.0, 1.0, 5.0)) }], &mut ev);
    let before = w.save();
    assert!(w.load(&[1, 2, 3]).is_err());
    let mut bad = before.clone();
    bad.truncate(bad.len() / 2);
    assert!(w.load(&bad).is_err());
    let mut bad2 = before.clone();
    bad2[0] ^= 0xFF;
    assert!(w.load(&bad2).is_err());
    let mut bad3 = before.clone();
    bad3.push(0);
    assert!(w.load(&bad3).is_err(), "trailing bytes must be rejected");
    assert_eq!(w.save(), before, "a failed load must not touch the world");
}

#[test]
fn explosions_chain_through_save_load_with_primed_barrel() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.cmd(SandboxCmd::SpawnProp { kind: EXPLOSIVE_BARREL, at: Some(Vec3::new(0.0, 0.6, 30.0)) });
    h.idle(40);
    let bytes = h.w.save();
    let mut w2 = World::new(&flat_level(), 7);
    w2.load(&bytes).unwrap();
    assert_eq!(w2.save(), bytes);
}
