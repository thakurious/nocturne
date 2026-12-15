//! `run_headless`: the full sim without a GPU, optionally driven by the scripted bot, with per-tick invariant
//! checks and a JSON report.

use crate::bot::Bot;
use crate::core::MAX_BODIES;
use crate::util::finite3;
use crate::world::World;
use crate::HeadlessReport;
use kestrel_proto::*;
use nocturne_procgen::types::LevelDesc;
use std::collections::BTreeMap;

pub fn event_name(e: &GameEvent) -> &'static str {
    use GameEvent::*;
    match e {
        WeaponFired { .. } => "WeaponFired",
        Tracer { .. } => "Tracer",
        Impact { .. } => "Impact",
        DryFire { .. } => "DryFire",
        ReloadStart { .. } => "ReloadStart",
        ReloadEnd { .. } => "ReloadEnd",
        WeaponSwitch { .. } => "WeaponSwitch",
        GravGrab { .. } => "GravGrab",
        GravRelease { .. } => "GravRelease",
        GravShockwave { .. } => "GravShockwave",
        HitConfirm { .. } => "HitConfirm",
        ProjectileFired { .. } => "ProjectileFired",
        ProjectileBounce { .. } => "ProjectileBounce",
        Explosion { .. } => "Explosion",
        Collision { .. } => "Collision",
        PropBroken { .. } => "PropBroken",
        Spawned { .. } => "Spawned",
        Deleted { .. } => "Deleted",
        Footstep { .. } => "Footstep",
        Jump { .. } => "Jump",
        Land { .. } => "Land",
        SlideStart { .. } => "SlideStart",
        SlideEnd => "SlideEnd",
        PlayerHurt { .. } => "PlayerHurt",
        ShieldRechargeStart => "ShieldRechargeStart",
        PlayerDied => "PlayerDied",
        PlayerRespawned { .. } => "PlayerRespawned",
        EnemySpawned { .. } => "EnemySpawned",
        EnemyAlert { .. } => "EnemyAlert",
        EnemyLostTarget { .. } => "EnemyLostTarget",
        EnemyShot { .. } => "EnemyShot",
        EnemyStep { .. } => "EnemyStep",
        EnemyWindup { .. } => "EnemyWindup",
        EnemyHurt { .. } => "EnemyHurt",
        EnemyDied { .. } => "EnemyDied",
        UiDeny => "UiDeny",
    }
}

fn ev_finite(e: &GameEvent) -> bool {
    use GameEvent::*;
    match e {
        WeaponFired { muzzle, dir, .. } => finite3(*muzzle) && finite3(*dir),
        Tracer { from, to, .. } => finite3(*from) && finite3(*to),
        Impact { pos, normal, strength, .. } => finite3(*pos) && finite3(*normal) && strength.is_finite(),
        Explosion { pos, radius, strength, .. } => finite3(*pos) && radius.is_finite() && strength.is_finite(),
        Collision { pos, normal, impulse, rel_speed, .. } => finite3(*pos) && finite3(*normal) && impulse.is_finite() && rel_speed.is_finite(),
        PlayerHurt { amount, from, .. } => amount.is_finite() && finite3(*from),
        Footstep { pos, speed, .. } => finite3(*pos) && speed.is_finite(),
        _ => true,
    }
}

/// Every NaN / bounds / budget check the soak runs after each tick. Returns the first problem found.
pub fn check_invariants(w: &World, snap: &Snapshot) -> Option<String> {
    let c = &w.core;
    let p = &snap.player;
    if !finite3(p.eye) || !finite3(p.vel) || !p.yaw.is_finite() || !p.pitch.is_finite() {
        return Some(format!("non-finite player view: {p:?}"));
    }
    if !p.health.is_finite() || !p.shield.is_finite() || p.health > 100.001 || p.health < 0.0 || p.shield < 0.0 || p.shield > 50.001 {
        return Some(format!("player health/shield out of range: {} / {}", p.health, p.shield));
    }
    if !finite3(c.cs.pos) {
        return Some("non-finite capsule position".into());
    }
    let (mn, mx) = (c.lv.bounds_min, c.lv.bounds_max);
    let q = c.cs.pos;
    if q.x < mn.x || q.x > mx.x || q.z < mn.y || q.z > mx.y {
        return Some(format!("player left the world: {q:?}"));
    }
    let ground = c.ground_h(q.x, q.z);
    if q.y < ground - 1.0 {
        return Some(format!("player below the terrain: y {} ground {}", q.y, ground));
    }
    let mut bodies = 0usize;
    for (h, b) in c.phys.bodies() {
        bodies += 1;
        if !finite3(b.pos) || !finite3(b.linvel) || !finite3(b.angvel) || !b.rot.is_finite() {
            return Some(format!("non-finite body {h:?}: pos {:?} vel {:?}", b.pos, b.linvel));
        }
        if b.pos.x < mn.x - 1.0 || b.pos.x > mx.x + 1.0 || b.pos.z < mn.y - 1.0 || b.pos.z > mx.y + 1.0 {
            return Some(format!("body {h:?} outside the world: {:?}", b.pos));
        }
        let g = c.ground_h(b.pos.x, b.pos.z);
        if b.pos.y < g - 2.0 {
            return Some(format!("body {h:?} fell through the terrain: y {} ground {}", b.pos.y, g));
        }
        if b.linvel.length() > 190.0 {
            return Some(format!("body {h:?} absurd speed {}", b.linvel.length()));
        }
    }
    if bodies > MAX_BODIES {
        return Some(format!("body count {bodies} over budget {MAX_BODIES}"));
    }
    for e in &snap.entities {
        if !finite3(e.pos) || !e.rot.is_finite() || !finite3(e.prev_pos) {
            return Some(format!("non-finite entity view {:?}", e.id));
        }
    }
    for l in &snap.lights {
        if !finite3(l.pos) || !l.intensity.is_finite() {
            return Some("non-finite light".into());
        }
    }
    None
}

pub fn run_headless(level: &LevelDesc, ticks: u64, bot: bool) -> HeadlessReport {
    run_headless_seeded(level, ticks, bot, level.seed)
}

/// Same as `run_headless` with an explicit world/bot seed (soaks over many seeds).
pub fn run_headless_seeded(level: &LevelDesc, ticks: u64, bot: bool, seed: u64) -> HeadlessReport {
    let mut w = World::new(level, seed);
    let mut driver = Bot::new(seed);
    let mut ev: Vec<GameEvent> = Vec::new();
    let mut snap = Snapshot::default();
    let mut failures: Vec<String> = Vec::new();
    let mut counts: BTreeMap<&'static str, u64> = BTreeMap::new();
    let (mut sum_ms, mut worst_ms, mut sum_phys, mut worst_phys, mut sum_en) = (0.0f64, 0.0f32, 0.0f64, 0.0f32, 0.0f64);
    let mut tick_ms_all: Vec<f32> = Vec::with_capacity(ticks as usize);
    let mut max_bodies = 0u32;
    let mut max_awake = 0u32;
    let mut worst_tick = 0u64;
    let idle = PlayerInput::default();
    for i in 0..ticks {
        ev.clear();
        if bot {
            let (inp, cmds) = driver.step(&w);
            w.tick(&inp, &cmds, &mut ev);
        } else {
            w.tick(&idle, &[], &mut ev);
        }
        w.snapshot(&mut snap);
        for e in &ev {
            *counts.entry(event_name(e)).or_insert(0) += 1;
            if !ev_finite(e) && failures.len() < 20 {
                failures.push(format!("tick {}: non-finite event {e:?}", i + 1));
            }
        }
        let s = snap.stats;
        sum_ms += s.tick_ms as f64;
        tick_ms_all.push(s.tick_ms);
        sum_phys += s.physics_ms as f64;
        sum_en += s.enemies_ms as f64;
        if s.tick_ms > worst_ms {
            worst_ms = s.tick_ms;
            worst_tick = i + 1;
        }
        worst_phys = worst_phys.max(s.physics_ms);
        if s.tick_ms > 3.0 && std::env::var("KESTREL_SIM_PROFILE").is_ok() {
            eprintln!("slow tick {} ({:.2} ms): phases cmds/player/weapons/machines/bolts/ents/physics/contacts = {:?}", i + 1, s.tick_ms, w.core.prof);
        }
        max_bodies = max_bodies.max(s.bodies);
        max_awake = max_awake.max(s.awake_bodies);
        if let Some(f) = check_invariants(&w, &snap) {
            if failures.len() < 20 {
                failures.push(format!("tick {}: {f}", i + 1));
            }
        }
        if failures.len() >= 20 {
            break;
        }
    }
    let n = ticks.max(1) as f64;
    tick_ms_all.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pct = |p: f32| tick_ms_all.get(((tick_ms_all.len() as f32 * p) as usize).min(tick_ms_all.len().saturating_sub(1))).copied().unwrap_or(0.0);
    let (p50, p99) = (pct(0.5), pct(0.99));
    let c = &w.core;
    let shots = counts.get("WeaponFired").copied().unwrap_or(0);
    let mut json = String::new();
    json.push_str(&format!(
        "{{\"ticks\":{},\"bot\":{},\"avg_tick_ms\":{:.4},\"p50_tick_ms\":{:.4},\"p99_tick_ms\":{:.4},\"worst_tick_ms\":{:.4},\"worst_tick\":{},\"avg_physics_ms\":{:.4},\"worst_physics_ms\":{:.4},\"avg_enemies_ms\":{:.4},",
        ticks, bot, sum_ms / n, p50, p99, worst_ms, worst_tick, sum_phys / n, worst_phys, sum_en / n
    ));
    let (nav_calls, nav_fail, nav_ms, nav_worst) = c.nav_stats.get();
    json.push_str(&format!("\"nav_queries\":{{\"calls\":{nav_calls},\"failed\":{nav_fail},\"total_ms\":{nav_ms:.2},\"worst_ms\":{nav_worst:.2}}},"));
    json.push_str(&format!(
        "\"walked_m\":{:.0},\"bodies\":{},\"awake_final\":{},\"max_bodies\":{},\"max_awake\":{},\"shots\":{},\"kills\":{},\"damage_taken\":{:.1},\"deaths\":{},\"props_broken\":{},\"explosions\":{},\"collisions_raised\":{},\"collisions_dropped\":{},\"time_of_day\":{:.2},",
        snap.player.stride, snap.stats.bodies, snap.stats.awake_bodies, max_bodies, max_awake, shots, c.stats.kills, c.stats.damage_taken, c.stats.deaths, c.stats.props_broken, c.stats.explosions, c.stats.contacts_raised, c.stats.contacts_dropped, snap.time_of_day
    ));
    json.push_str("\"events\":{");
    let mut first = true;
    for (k, v) in &counts {
        if !first {
            json.push(',');
        }
        first = false;
        json.push_str(&format!("\"{k}\":{v}"));
    }
    json.push_str("},\"failures\":[");
    for (i, f) in failures.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!("\"{}\"", f.replace('\\', "\\\\").replace('"', "'")));
    }
    json.push_str("]}");
    HeadlessReport { ticks, json, failures }
}
