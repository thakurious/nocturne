//! Named scripted input sequences: they drive the real sim through `PlayerInput` and `SandboxCmd`, so a capture can show a
//! gameplay moment (rifle firing, an explosion in progress, props mid-flight, machines engaging) and a bench has a
//! reproducible firefight. Scripts read the snapshot (to aim at machines) but never the sim's internals.
//!
//! Guide: `seeded-scenario-replay--kevintngo-hollowcore` is the closest Blueprint Bin idea (a seeded start state advanced
//! with scripted inputs); `deterministic-scene-capture--remorses-castle-valley` for "same inputs, same picture".

use glam::{Vec2, Vec3};
use kestrel_proto::{Buttons, EnemyKind, GameEvent, PlayerInput, SandboxCmd, Snapshot, WeaponKind, ENEMY_ID_BASE};
use nocturne_procgen::LevelDesc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptKind {
    /// Nothing happens (settle).
    Idle,
    /// Hold the rifle aimed down sights.
    Ads,
    /// Fire one shot with the chosen weapon and stop while the kick is at its peak.
    Fire(WeaponKind),
    /// Rifle burst fired continuously at a patch of ground ahead (muzzle flash, tracers, impacts, heat).
    Burst,
    /// Switch to the rifle and reload it (mid-reload pose).
    Reload,
    /// Switch to the rifle, fire the magazine dry and reload from empty (bolt locked back, 2.4 s reload). // W4-W3
    ReloadEmpty, // W4-W3
    /// Sprint forward.
    Sprint,
    /// Walk up to the nearest yard lamp and stand under it (weapon under artificial light).
    Lamp,
    /// Spawn a Wasp, a Tick and a Sentry in front of the player and fight them with an aim-assisted rifle.
    Firefight,
    /// Launcher grenade at the toybox: stops a few ticks after the first explosion.
    Explosion,
    /// Launcher into a stack of props so crates and barrels are in flight.
    Props,
    /// Machines spawn close and engage the player, who stands still with the rifle.
    Machines,
    /// Effects review (events injected into the presenter, nothing touches the sim): a grenade explosion 8 m ahead.
    FxExplosion,
    /// Effects review: an explosive barrel (strength 1.4) 8 m ahead.
    FxBarrel,
    /// Effects review: rifle burst into the concrete ground 8 m ahead (real sim hits).
    FxConcrete,
    /// Effects review: a metal crate spawned 8 m ahead and shot with the rifle (real sim hits).
    FxMetal,
    /// Effects review: a wooden crate spawned 8 m ahead and shot with the rifle (real sim hits).
    FxWood,
    /// Effects review: bullet impacts into sand 7 m ahead (events injected; the ground there is the yard slab).
    FxSand,
    /// Effects review: one bullet impact per surface kind in a row 4.5 m ahead, to judge the decals (events injected).
    FxDecals,
}

pub struct ScriptInfo {
    pub name: &'static str,
    pub kind: ScriptKind,
    pub default_ticks: u64,
    pub help: &'static str,
}

pub const SCRIPTS: &[ScriptInfo] = &[
    ScriptInfo { name: "idle", kind: ScriptKind::Idle, default_ticks: 30, help: "do nothing" },
    ScriptInfo { name: "ads", kind: ScriptKind::Ads, default_ticks: 40, help: "rifle aimed down sights" },
    ScriptInfo { name: "fire_rifle", kind: ScriptKind::Fire(WeaponKind::PulseRifle), default_ticks: 24, help: "one rifle shot, captured at the kick" },
    ScriptInfo { name: "fire_scattergun", kind: ScriptKind::Fire(WeaponKind::Scattergun), default_ticks: 26, help: "one scattergun blast" },
    ScriptInfo { name: "fire_launcher", kind: ScriptKind::Fire(WeaponKind::Launcher), default_ticks: 26, help: "one grenade launched" },
    ScriptInfo { name: "fire_gauntlet", kind: ScriptKind::Fire(WeaponKind::GravGauntlet), default_ticks: 26, help: "gauntlet shockwave" },
    ScriptInfo { name: "fire_fabricator", kind: ScriptKind::Fire(WeaponKind::Fabricator), default_ticks: 26, help: "fabricator places an item" },
    ScriptInfo { name: "burst", kind: ScriptKind::Burst, default_ticks: 36, help: "rifle held fire at the ground ahead" },
    ScriptInfo { name: "reload", kind: ScriptKind::Reload, default_ticks: 50, help: "rifle reload in progress" },
    ScriptInfo { name: "reload_empty", kind: ScriptKind::ReloadEmpty, default_ticks: 420, help: "rifle magazine fired dry, then empty reload (bolt locked back, 2.4 s)" }, // W4-W3
    ScriptInfo { name: "reload_tactical", kind: ScriptKind::Reload, default_ticks: 140, help: "rifle tactical reload with rounds left (bolt stays forward, 2.0 s)" }, // W4-W3
    ScriptInfo { name: "lamp", kind: ScriptKind::Lamp, default_ticks: 420, help: "walk to the nearest yard lamp and stop under it" },
    ScriptInfo { name: "sprint", kind: ScriptKind::Sprint, default_ticks: 90, help: "sprinting forward" },
    ScriptInfo { name: "firefight", kind: ScriptKind::Firefight, default_ticks: 420, help: "three machines vs the aim-assisted rifle" },
    ScriptInfo { name: "explosion", kind: ScriptKind::Explosion, default_ticks: 400, help: "grenade explosion in progress" },
    ScriptInfo { name: "props", kind: ScriptKind::Props, default_ticks: 400, help: "props thrown by an explosion" },
    ScriptInfo { name: "machines", kind: ScriptKind::Machines, default_ticks: 240, help: "machines engaging the player" },
    ScriptInfo { name: "fx_explosion", kind: ScriptKind::FxExplosion, default_ticks: 200, help: "effects review: grenade explosion 8 m ahead (injected event; trigger at tick 6)" },
    ScriptInfo { name: "fx_barrel", kind: ScriptKind::FxBarrel, default_ticks: 300, help: "effects review: explosive barrel 8 m ahead (injected event; trigger at tick 6)" },
    ScriptInfo { name: "fx_concrete", kind: ScriptKind::FxConcrete, default_ticks: 70, help: "effects review: rifle burst into the concrete ground 8 m ahead" },
    ScriptInfo { name: "fx_metal", kind: ScriptKind::FxMetal, default_ticks: 70, help: "effects review: rifle burst into a metal crate 8 m ahead" },
    ScriptInfo { name: "fx_wood", kind: ScriptKind::FxWood, default_ticks: 70, help: "effects review: rifle burst into a wooden crate 8 m ahead" },
    ScriptInfo { name: "fx_decals", kind: ScriptKind::FxDecals, default_ticks: 200, help: "effects review: one impact per surface in a row 4.5 m ahead (injected events)" },
    ScriptInfo { name: "fx_sand", kind: ScriptKind::FxSand, default_ticks: 70, help: "effects review: bullet impacts into sand 7 m ahead (injected events)" },
];

pub struct Script {
    pub kind: ScriptKind,
    /// Total ticks; the run also ends early `extra` ticks after the trigger event for Explosion / Props.
    pub ticks: u64,
    tick: u64,
    trigger_tick: Option<u64>,
    /// Ticks to keep running after the trigger event.
    extra: u64,
    spawned: bool,
}

/// Parse `name[:ticks]`.
pub fn parse(spec: &str) -> Result<Script, String> {
    let (name, ticks) = match spec.split_once(':') {
        Some((n, t)) => (n, Some(t.parse::<u64>().map_err(|_| format!("bad tick count in --script '{spec}'"))?)),
        None => (spec, None),
    };
    let info = SCRIPTS.iter().find(|s| s.name == name).ok_or_else(|| format!("unknown script '{name}' (see --list-scripts)"))?;
    let extra = match info.kind {
        ScriptKind::Explosion => 7,
        ScriptKind::Props => 16,
        _ => 0,
    };
    Ok(Script { kind: info.kind, ticks: ticks.unwrap_or(info.default_ticks), tick: 0, trigger_tick: None, extra, spawned: false })
}

pub fn list() {
    for s in SCRIPTS {
        println!("{:<16} {:>4} ticks  {}", s.name, s.default_ticks, s.help);
    }
}

fn weapon_key(w: WeaponKind) -> Option<WeaponKind> {
    Some(w)
}

fn aim_at(snap: &Snapshot, target: Vec3, rate: f32) -> Vec2 {
    let pv = &snap.player;
    let d = (target - pv.eye).normalize_or_zero();
    let want_yaw = d.x.atan2(-d.z);
    let want_pitch = d.y.clamp(-1.0, 1.0).asin();
    let dy = crate::interp::wrap_pi(want_yaw - pv.yaw);
    let dp = want_pitch - pv.pitch;
    Vec2::new(dy.clamp(-rate, rate), dp.clamp(-rate, rate))
}

impl Script {
    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn finished(&self) -> bool {
        self.tick >= self.ticks || self.trigger_tick.map_or(false, |t| self.tick >= t + self.extra)
    }

    /// Look at what happened last tick (for scripts that wait for an event).
    pub fn observe(&mut self, events: &[GameEvent]) {
        if self.trigger_tick.is_none() && matches!(self.kind, ScriptKind::Explosion | ScriptKind::Props) && events.iter().any(|e| matches!(e, GameEvent::Explosion { .. })) {
            self.trigger_tick = Some(self.tick);
        }
    }

    /// Presentation-only events for the capture mode (never the sim): effects-review scripts inject them so an effect
    /// happens at a known place in front of the camera. Called right after `step` with the same snapshot.
    pub fn inject(&mut self, snap: &Snapshot, level: &LevelDesc) -> Vec<GameEvent> {
        let t = self.tick.saturating_sub(1);
        let pv = &snap.player;
        let (sy, cy) = pv.yaw.sin_cos();
        let fwd = Vec3::new(sy, 0.0, -cy);
        let ground = |f: f32, r: f32| {
            let p = pv.eye + fwd * f + Vec3::new(cy, 0.0, sy) * r;
            Vec3::new(p.x, level.heightfield.height_at(p.x, p.z), p.z)
        };
        let mut ev = Vec::new();
        match self.kind {
            ScriptKind::FxExplosion if t % 300 == 6 => {
                ev.push(GameEvent::Explosion { pos: ground(8.0, 0.0) + Vec3::Y * 0.12, radius: 5.0, strength: 1.0, surface: nocturne_core::SurfaceKind::Concrete });
            }
            ScriptKind::FxBarrel if t % 300 == 6 => {
                ev.push(GameEvent::Explosion { pos: ground(8.0, 0.0) + Vec3::Y * 0.45, radius: 6.0, strength: 1.4, surface: nocturne_core::SurfaceKind::Concrete });
            }
            ScriptKind::FxSand if t >= 6 && (t - 6) % 4 == 0 && t < 40 => {
                let r = (((t - 6) / 4) as f32 * 0.9 - 2.0).clamp(-2.5, 2.5);
                ev.push(GameEvent::Impact { kind: kestrel_proto::ImpactKind::Bullet, pos: ground(7.0, r), normal: Vec3::Y, surface: nocturne_core::SurfaceKind::Sand, target: kestrel_proto::EntityId::NONE, strength: 1.0 });
            }
            ScriptKind::FxDecals if t == 6 => {
                use nocturne_core::SurfaceKind as S;
                let rows = [(S::Concrete, kestrel_proto::ImpactKind::Bullet), (S::Metal, kestrel_proto::ImpactKind::Bullet), (S::Wood, kestrel_proto::ImpactKind::Bullet), (S::Sand, kestrel_proto::ImpactKind::Bullet), (S::Energy, kestrel_proto::ImpactKind::Plasma)];
                for (i, (surface, kind)) in rows.iter().enumerate() {
                    eprintln!("[kestrel] fx_decals row {i} {:?} at {:?}", surface, ground(4.5, i as f32 * 0.7 - 1.4));
                    ev.push(GameEvent::Impact { kind: *kind, pos: ground(4.5, i as f32 * 0.7 - 1.4), normal: Vec3::Y, surface: *surface, target: kestrel_proto::EntityId::NONE, strength: 1.0 });
                }
            }
            _ => {}
        }
        ev
    }

    /// Input and commands for the next tick.
    pub fn step(&mut self, snap: &Snapshot, level: &LevelDesc, time_of_day: Option<f32>) -> (PlayerInput, Vec<SandboxCmd>) {
        let t = self.tick;
        self.tick += 1;
        let mut inp = PlayerInput::default();
        let mut cmds = Vec::new();
        if t == 0 {
            if let Some(h) = time_of_day {
                cmds.push(SandboxCmd::SetTimeOfDay(h));
            }
            cmds.push(SandboxCmd::SetEnemiesPassive(true));
        }
        let pv = &snap.player;
        let ground = |x: f32, z: f32| level.heightfield.height_at(x, z);
        // Position and heading helpers relative to the player's spawn pose.
        let (sy, cy) = pv.yaw.sin_cos();
        let fwd = Vec3::new(sy, 0.0, -cy);
        let right = Vec3::new(cy, 0.0, sy);
        let at = |f: f32, r: f32| {
            let p = pv.eye + fwd * f + right * r;
            Vec3::new(p.x, ground(p.x, p.z) + 0.05, p.z)
        };
        let press = |inp: &mut PlayerInput, b: u32, edge: bool| {
            inp.held.set(b, true);
            if edge {
                inp.pressed.set(b, true);
            }
        };
        match self.kind {
            ScriptKind::Idle => {}
            ScriptKind::Ads => {
                if t >= 2 {
                    press(&mut inp, Buttons::ALT_FIRE, t == 2);
                }
            }
            ScriptKind::Sprint => {
                inp.move_axis = Vec2::new(0.0, 1.0);
                if t >= 6 {
                    press(&mut inp, Buttons::SPRINT, t == 6);
                }
            }
            ScriptKind::Lamp => {
                // Nearest strong lamp at least 7 m away (so there is a walk), pole top or lamp head; steer toward it.
                let target = level
                    .lights
                    .iter()
                    .filter(|l| l.intensity >= 8.0 && Vec3::new(l.pos.x - pv.eye.x, 0.0, l.pos.z - pv.eye.z).length() > 4.5)
                    .min_by(|a, b| a.pos.distance(pv.eye).total_cmp(&b.pos.distance(pv.eye)))
                    .map(|l| l.pos);
                if let Some(tp) = target {
                    let flat = Vec3::new(tp.x - pv.eye.x, 0.0, tp.z - pv.eye.z).length();
                    let look = aim_at(snap, Vec3::new(tp.x, pv.eye.y, tp.z), 0.04);
                    inp.look_delta = Vec2::new(look.x, (-pv.pitch).clamp(-0.03, 0.03));
                    if flat > 5.0 && t > 5 {
                        inp.move_axis = Vec2::new(0.0, 1.0);
                    }
                }
            }
            ScriptKind::Fire(w) => {
                if t == 1 {
                    inp.select_weapon = weapon_key(w);
                }
                // Look slightly down so the shot (and the muzzle effects) hit the ground ahead.
                if t == 2 {
                    inp.look_delta = Vec2::new(0.0, -0.05);
                }
                if t == 12 {
                    press(&mut inp, Buttons::FIRE, true);
                }
                if w == WeaponKind::GravGauntlet && t == 12 {
                    inp.held.set(Buttons::FIRE, false);
                    inp.pressed.set(Buttons::FIRE, false);
                    press(&mut inp, Buttons::ALT_FIRE, true);
                }
            }
            ScriptKind::Burst => {
                if t == 2 {
                    inp.look_delta = Vec2::new(0.0, -0.04);
                }
                if t >= 6 {
                    press(&mut inp, Buttons::FIRE, t == 6);
                }
            }
            ScriptKind::Reload => {
                if t == 4 {
                    press(&mut inp, Buttons::FIRE, true); // spend a round so there is something to reload
                }
                if t == 10 {
                    press(&mut inp, Buttons::RELOAD, true);
                }
            }
            ScriptKind::ReloadEmpty => { // W4-W3: hold fire from tick 6 until the magazine is empty, then press reload with the trigger released
                if !self.spawned && t >= 6 { // W4-W3
                    if pv.weapon.ammo > 0 { // W4-W3
                        press(&mut inp, Buttons::FIRE, t == 6); // W4-W3
                    } else { // W4-W3
                        press(&mut inp, Buttons::RELOAD, true); // W4-W3
                        self.spawned = true; // W4-W3
                    } // W4-W3
                } // W4-W3
            } // W4-W3
            ScriptKind::Explosion | ScriptKind::Props => {
                if t == 0 && self.kind == ScriptKind::Props && !self.spawned {
                    self.spawned = true;
                    // A stack in front of the player: crates, a barrel and an explosive barrel (prop kinds by index in prop_defs).
                    let pick = |kinds: &[nocturne_procgen::PropKind]| -> Vec<u16> {
                        kinds.iter().filter_map(|k| level.prop_defs.iter().position(|d| d.kind == *k).map(|i| i as u16)).collect()
                    };
                    use nocturne_procgen::PropKind as K;
                    let kinds = pick(&[K::WoodCrate, K::MetalCrate, K::Barrel, K::ExplosiveBarrel, K::WoodCrate, K::ConcreteBlock, K::Pallet, K::WoodCrate]);
                    for (i, k) in kinds.iter().enumerate() {
                        let (row, col) = (i / 3, i % 3);
                        let p = at(11.0 + row as f32 * 0.2, col as f32 * 1.1 - 1.1) + Vec3::Y * (0.45 + row as f32 * 0.9);
                        cmds.push(SandboxCmd::SpawnProp { kind: *k, at: Some(p) });
                    }
                }
                if t == 1 {
                    inp.select_weapon = Some(WeaponKind::Launcher);
                }
                if t == 40 {
                    inp.look_delta = Vec2::new(0.0, -0.03); // aim slightly down: the grenade lands among the props
                }
                if t == 60 {
                    press(&mut inp, Buttons::FIRE, true);
                }
            }
            ScriptKind::FxExplosion | ScriptKind::FxBarrel | ScriptKind::FxSand | ScriptKind::FxDecals => {}
            ScriptKind::FxConcrete | ScriptKind::FxMetal | ScriptKind::FxWood => {
                if t == 0 && self.kind != ScriptKind::FxConcrete {
                    let want = if self.kind == ScriptKind::FxMetal { nocturne_procgen::PropKind::MetalCrate } else { nocturne_procgen::PropKind::WoodCrate };
                    if let Some(k) = level.prop_defs.iter().position(|d| d.kind == want) {
                        cmds.push(SandboxCmd::SpawnProp { kind: k as u16, at: Some(at(8.0, 0.0) + Vec3::Y * 0.6) });
                    }
                }
                // Aim at the crate (or the slab) 8 m ahead; hold the trigger from tick 40 so the prop has settled.
                let target = if self.kind == ScriptKind::FxConcrete { at(8.0, 0.0) } else { at(8.0, 0.0) + Vec3::Y * 0.4 };
                inp.look_delta = aim_at(snap, target, 0.05);
                if t >= 40 {
                    press(&mut inp, Buttons::FIRE, t == 40);
                }
            }
            ScriptKind::Machines | ScriptKind::Firefight => {
                if t == 0 {
                    cmds.push(SandboxCmd::SetEnemiesPassive(false));
                    cmds.push(SandboxCmd::ClearEnemies);
                    let spots = [
                        (EnemyKind::Wasp, 15.0, -4.0, 3.2),
                        (EnemyKind::Tick, 13.0, 5.0, 0.0),
                        (EnemyKind::Sentry, 24.0, 9.0, 0.0),
                        (EnemyKind::Wasp, 19.0, 6.0, 4.0),
                    ];
                    let n = if self.kind == ScriptKind::Firefight { 4 } else { 3 };
                    for (k, f, r, h) in spots.iter().take(n) {
                        let p = at(*f, *r) + Vec3::Y * *h;
                        cmds.push(SandboxCmd::SpawnEnemy { kind: *k, at: Some(p) });
                    }
                    if self.kind == ScriptKind::Machines {
                        cmds.push(SandboxCmd::SetGodMode(true));
                    }
                }
                if self.kind == ScriptKind::Firefight && t >= 20 {
                    // Aim assist: nearest machine, turn-rate limited, fire in bursts when roughly on target.
                    let mut best: Option<(f32, Vec3)> = None;
                    for e in &snap.entities {
                        if e.id.0 >= ENEMY_ID_BASE {
                            let d = e.pos.distance(pv.eye);
                            if best.map_or(true, |b| d < b.0) {
                                best = Some((d, e.pos));
                            }
                        }
                    }
                    if let Some((d, target)) = best {
                        let look = aim_at(snap, target, 0.06);
                        inp.look_delta = look;
                        let on = look.length() < 0.05 && d < 55.0;
                        let burst = (t % 70) < 45;
                        if on && burst {
                            press(&mut inp, Buttons::FIRE, (t % 70) == 0);
                        }
                    }
                    inp.move_axis = Vec2::new(((t as f32) * 0.045).sin(), 0.0);
                    if pv.weapon.ammo == 0 && matches!(pv.weapon.phase, kestrel_proto::WeaponPhase::Idle) {
                        press(&mut inp, Buttons::RELOAD, true);
                    }
                }
            }
        }
        (inp, cmds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_names_and_ticks() {
        assert_eq!(parse("firefight").unwrap().ticks, 420);
        assert_eq!(parse("firefight:99").unwrap().ticks, 99);
        assert!(parse("nope").is_err());
        assert!(parse("idle:x").is_err());
        assert!(SCRIPTS.iter().all(|s| parse(s.name).is_ok()));
    }

    #[test]
    fn trigger_event_shortens_the_run() {
        let mut s = parse("explosion").unwrap();
        s.tick = 100;
        assert!(!s.finished());
        s.observe(&[GameEvent::Explosion { pos: Vec3::ZERO, radius: 5.0, strength: 1.0, surface: Default::default() }]);
        s.tick = 100 + 7;
        assert!(s.finished());
    }

    /// W4-W3: the reload / fire scripts hit the rifle phases at deterministic ticks (used to place the review captures).
    #[test]
    fn rifle_scripts_hit_reload_and_shot_ticks() {
        let level = nocturne_procgen::generate_level(&nocturne_procgen::LevelGenParams::fast());
        let run = |name: &str, ticks: u64| -> (Option<(u64, u32)>, u64) {
            let mut s = parse(name).unwrap();
            let mut world = kestrel_sim::World::new(&level, 1);
            let mut snap = Snapshot::default();
            world.snapshot(&mut snap);
            let mut ev = Vec::new();
            let mut reload_start = None;
            let mut shot_at = None;
            let mut last_shots = snap.player.weapon.shots_fired;
            for i in 0..ticks {
                let (inp, cmds) = s.step(&snap, &level, None);
                world.tick(&inp, &cmds, &mut ev);
                world.snapshot(&mut snap);
                if snap.player.weapon.shots_fired != last_shots {
                    if shot_at.is_none() {
                        shot_at = Some(i + 1);
                    }
                    last_shots = snap.player.weapon.shots_fired;
                }
                if matches!(snap.player.weapon.phase, kestrel_proto::WeaponPhase::Reloading(_)) && reload_start.is_none() {
                    reload_start = Some((i + 1, snap.player.weapon.ammo));
                }
            }
            eprintln!("[script {name}] reload starts after tick {:?}, first shot after tick {shot_at:?}", reload_start);
            (reload_start, shot_at.unwrap_or(0))
        };
        let (empty, _) = run("reload_empty", 420);
        let (empty_start, empty_ammo) = empty.expect("reload_empty must start a reload");
        assert_eq!(empty_ammo, 0, "reload_empty must reload with an empty magazine");
        assert_eq!(empty_start, 243, "empty reload starts after tick 243: the review captures spread over ticks 243..387");
        let (tac, _) = run("reload_tactical", 140);
        let (tac_start, tac_ammo) = tac.expect("reload_tactical must start a reload");
        assert!(tac_ammo > 0, "reload_tactical must reload with rounds left");
        assert_eq!(tac_start, 11, "tactical reload starts after tick 11: 2.0 s = 120 ticks, ends at tick 131");
        let (rel, _) = run("reload", 140);
        assert_eq!(rel, Some((11, tac_ammo)), "the old reload script is the tactical reload");
        // The shot of fire_rifle (tick 13) is the reference for the "within 0.08 s of a shot" captures (ticks 13..17).
        let (_, shot) = run("fire_rifle", 30);
        assert_eq!(shot, 13, "fire_rifle fires its shot during tick 13");
    }

    #[test]
    fn scripts_are_deterministic() {
        let level = nocturne_procgen::generate_level(&nocturne_procgen::LevelGenParams::fast());
        let snap = Snapshot::default();
        for info in SCRIPTS {
            let mut a = parse(info.name).unwrap();
            let mut b = parse(info.name).unwrap();
            for _ in 0..80 {
                let (ia, ca) = a.step(&snap, &level, Some(23.0));
                let (ib, cb) = b.step(&snap, &level, Some(23.0));
                assert_eq!((ia.held, ia.pressed, ia.move_axis, ia.look_delta), (ib.held, ib.pressed, ib.move_axis, ib.look_delta), "{}", info.name);
                assert_eq!(ca, cb);
            }
        }
    }
}
