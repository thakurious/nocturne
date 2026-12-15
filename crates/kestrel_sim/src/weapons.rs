//! Weapon state machines and the hitscan / projectile weapons (Pulse Rifle, Scattergun, Launcher).
//! The Grav Gauntlet and the Fabricator live in tools.rs.
//!
//! No Blueprint Bin guide covers weapon feel; the mechanisms (carried fire-timer remainder, three recoil channels,
//! fixed pellet rosette, camera-origin ray with muzzle-origin tracer, bounded kick) are from
//! docs/references/gameplay-ai-feel-level.md 3.1 and 4.1. The Celeste guide contributed the "buffer one press for a
//! few ticks" idea (semi-automatic weapons accept a trigger press slightly before they are ready).

use crate::core::{Core, HitWhat};
use crate::ents::EntKind;
use crate::util::*;
use glam::{Vec2, Vec3};
use kestrel_enemies::EnemySystem;
use kestrel_proto::*;
use std::f32::consts::TAU;

pub const MAG: [u32; 5] = [40, 6, 4, 0, 0];
pub const RESERVE_MAX: [u32; 5] = [240, 36, 16, 0, 0];

const RIFLE_INTERVAL: f32 = 0.1;
const SCATTER_INTERVAL: f32 = 0.85;
const LAUNCHER_INTERVAL: f32 = 1.0;
const SWITCH_TIME: f32 = 0.45;
const ADS_TIME: f32 = 0.16;
pub const GRENADE_SPEED: f32 = 22.0;
pub const GRENADE_FUSE: f32 = 2.2;
const MAX_PUNCH_PITCH: f32 = 12.0 * std::f32::consts::PI / 180.0;
const MAX_PUNCH_YAW: f32 = 8.0 * std::f32::consts::PI / 180.0;

#[inline]
fn rad(d: f32) -> f32 {
    d.to_radians()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Slot {
    pub ammo: u32,
    pub reserve: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Ready,
    /// Elapsed, total duration, rounds already loaded (shell-by-shell weapons).
    Reloading { t: f32, dur: f32, loaded: u32, need: u32 },
    Switching { t: f32, to: WeaponKind, flipped: bool },
}

#[derive(Clone, Debug)]
pub struct Weapons {
    pub kind: WeaponKind,
    pub slots: [Slot; 5],
    pub phase: Phase,
    pub next_fire: f32,
    pub trigger_buf: f32,
    pub shot_index: u32,
    pub last_shot: f32,
    /// Sustained-fire spread bloom in degrees.
    pub sustained: f32,
    pub heat: f32,
    pub aim: f32,
    pub shots_fired: u32,
    pub shockwave_cd: f32,
    pub spread_now: f32,
    pub dry_cd: f32,
    /// Mass-based movement penalty while the gauntlet holds something (0..1).
    pub burden: f32,
    pub fab_cd: f32,
    /// Optional recorder used by tests/tools: (pitch, yaw) of the total view after every shot, plus spread.
    pub record: bool,
    pub recoil_log: Vec<(f32, f32, f32)>,
}

impl Weapons {
    pub fn new() -> Self {
        let mut w = Self {
            kind: WeaponKind::PulseRifle,
            slots: [Slot::default(); 5],
            phase: Phase::Ready,
            next_fire: 0.0,
            trigger_buf: 0.0,
            shot_index: 0,
            last_shot: -10.0,
            sustained: 0.0,
            heat: 0.0,
            aim: 0.0,
            shots_fired: 0,
            shockwave_cd: 0.0,
            spread_now: 0.0,
            dry_cd: 0.0,
            burden: 0.0,
            fab_cd: 0.0,
            record: false,
            recoil_log: Vec::new(),
        };
        w.refill();
        w
    }
    pub fn refill(&mut self) {
        for i in 0..5 {
            self.slots[i] = Slot { ammo: MAG[i], reserve: RESERVE_MAX[i] };
        }
        self.phase = Phase::Ready;
    }
    pub fn slot(&self) -> &Slot {
        &self.slots[self.kind as usize]
    }
    pub fn mag_size(&self) -> u32 {
        MAG[self.kind as usize]
    }
    pub fn move_factor(&self) -> f32 {
        let base = match self.kind {
            WeaponKind::PulseRifle => 1.0,
            WeaponKind::Scattergun => 0.97,
            WeaponKind::Launcher => 0.94,
            WeaponKind::GravGauntlet => 0.96,
            WeaponKind::Fabricator => 1.0,
        };
        base * (1.0 - 0.4 * self.aim) * (1.0 - 0.35 * self.burden)
    }
    /// (normal, while-trigger-held) halflife of the recoil punch recovery.
    pub fn punch_halflives(&self) -> (f32, f32) {
        match self.kind {
            WeaponKind::PulseRifle => (0.12, 0.30),
            WeaponKind::Scattergun => (0.20, 0.20),
            WeaponKind::Launcher => (0.20, 0.20),
            _ => (0.15, 0.15),
        }
    }
    pub fn fires_automatic_or_recent(&self) -> bool {
        self.kind == WeaponKind::PulseRifle
    }
    pub fn view_phase(&self) -> WeaponPhase {
        match self.phase {
            Phase::Ready => WeaponPhase::Idle,
            Phase::Reloading { t, dur, .. } => WeaponPhase::Reloading((t / dur).clamp(0.0, 1.0)),
            Phase::Switching { t, .. } => WeaponPhase::Switching((t / SWITCH_TIME).clamp(0.0, 1.0)),
        }
    }
}

impl Core {
    pub(crate) fn weapons_refill(&mut self) {
        self.weapons.refill();
    }

    /// Camera basis (forward, right, up) including recoil punch; right stays horizontal.
    pub fn view_basis(&self) -> (Vec3, Vec3, Vec3) {
        let f = self.view_dir();
        let yaw = self.player.view_yaw();
        let r = Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let u = r.cross(f).normalize_or_zero();
        (f, r, u)
    }

    /// World position of the muzzle / emitter for the current weapon (never inside a wall).
    pub fn muzzle_pos(&self, weapon: WeaponKind) -> Vec3 {
        let (f, r, u) = self.view_basis();
        let aim = self.weapons.aim;
        let (side, down, fwd) = match weapon {
            WeaponKind::PulseRifle => (0.16 * (1.0 - aim), -0.14 + 0.07 * aim, 0.85),
            WeaponKind::Scattergun => (0.18 * (1.0 - aim), -0.14 + 0.07 * aim, 0.88),
            WeaponKind::Launcher => (0.20, -0.16, 0.75),
            WeaponKind::GravGauntlet => (0.22, -0.18, 0.45),
            WeaponKind::Fabricator => (0.20, -0.14, 0.30),
        };
        let eye = self.eye_pos();
        let want = eye + r * side + u * down + f * fwd;
        let d = want - eye;
        let l = d.length();
        if l > 1e-4 {
            if let Some(h) = self.ray_world(eye, d / l, l + 0.05) {
                return eye + d / l * (h.t - 0.06).max(0.1);
            }
        }
        want
    }

    pub fn current_spread(&self) -> f32 {
        let w = &self.weapons;
        let hs = self.player_speed_h();
        let air = !self.cs.grounded;
        let moving = (hs / 6.0).min(1.4);
        let crouch_k = if self.player.crouched { 0.8 } else { 1.0 };
        let deg = match w.kind {
            WeaponKind::PulseRifle => {
                let base = 0.35 + (0.10 - 0.35) * w.aim;
                let mv = moving * 0.30 * (1.0 - 0.5 * w.aim) + if self.player.sprinting { 0.4 } else { 0.0 };
                (base + mv) * crouch_k + w.sustained + if air { 0.6 } else { 0.0 }
            }
            WeaponKind::Scattergun => {
                let base = 4.0 + (2.6 - 4.0) * w.aim;
                base + moving * 0.5 + if air { 0.8 } else { 0.0 }
            }
            WeaponKind::Launcher => 0.3 + moving * 0.3,
            _ => 0.0,
        };
        rad(deg)
    }

    fn base_spread_rifle(&self) -> f32 {
        rad(0.35 + (0.10 - 0.35) * self.weapons.aim)
    }

    pub(crate) fn update_weapons(&mut self, enemies: &mut EnemySystem, inp: &PlayerInput, dt: f32) {
        let alive = self.player.alive;
        let time = self.time;
        {
            let w = &mut self.weapons;
            w.shockwave_cd = (w.shockwave_cd - dt).max(0.0);
            w.dry_cd = (w.dry_cd - dt).max(0.0);
            w.fab_cd = (w.fab_cd - dt).max(0.0);
            if inp.pressed.has(Buttons::FIRE) {
                w.trigger_buf = 0.15;
            } else {
                w.trigger_buf = (w.trigger_buf - dt).max(0.0);
            }
            // heat cools slower when hot
            let cool = if w.heat > 0.7 { 0.12 } else { 0.25 };
            w.heat = (w.heat - cool * dt).max(0.0);
            // spread bloom recovers once the trigger has been up briefly
            if time - w.last_shot > 0.14 {
                w.sustained = (w.sustained - 4.0 * dt).max(0.0);
            }
            if time - w.last_shot > 0.25 {
                w.shot_index = 0;
            }
            // ADS
            let can_aim = matches!(w.kind, WeaponKind::PulseRifle | WeaponKind::Scattergun) && matches!(w.phase, Phase::Ready) && alive;
            let target = if can_aim && inp.held.has(Buttons::ALT_FIRE) { 1.0 } else { 0.0 };
            w.aim = move_toward(w.aim, target, dt / ADS_TIME);
            w.burden = if w.kind == WeaponKind::GravGauntlet { w.burden } else { 0.0 };
        }
        if !alive {
            self.weapons.spread_now = self.current_spread();
            return;
        }

        // ---- switching
        let mut want: Option<WeaponKind> = inp.select_weapon;
        if want.is_none() && inp.weapon_scroll != 0 {
            let i = self.weapons.kind as i32 + inp.weapon_scroll.signum() as i32;
            let i = i.rem_euclid(5) as usize;
            want = Some(WeaponKind::ALL[i]);
        }
        if let Some(to) = want {
            if to != self.weapons.kind && !matches!(self.weapons.phase, Phase::Switching { .. }) {
                let from = self.weapons.kind;
                if from == WeaponKind::GravGauntlet {
                    self.release_held(false);
                }
                self.weapons.phase = Phase::Switching { t: 0.0, to, flipped: false };
                self.weapons.aim = 0.0;
                self.ev.push(GameEvent::WeaponSwitch { from, to });
            }
        }
        if let Phase::Switching { t, to, flipped } = self.weapons.phase {
            let t = t + dt;
            let mut flipped = flipped;
            if !flipped && t >= SWITCH_TIME * 0.5 {
                self.weapons.kind = to;
                self.weapons.shot_index = 0;
                flipped = true;
            }
            if t >= SWITCH_TIME {
                self.weapons.phase = Phase::Ready;
                self.weapons.next_fire = self.weapons.next_fire.max(time);
            } else {
                self.weapons.phase = Phase::Switching { t, to, flipped };
            }
            self.weapons.spread_now = self.current_spread();
            return;
        }

        // ---- reloading
        if let Phase::Reloading { t, dur, loaded, need } = self.weapons.phase {
            let k = self.weapons.kind as usize;
            let t = t + dt;
            let shell = matches!(self.weapons.kind, WeaponKind::Scattergun | WeaponKind::Launcher);
            let (start, per) = match self.weapons.kind {
                WeaponKind::Scattergun => (0.40, 0.50),
                WeaponKind::Launcher => (0.40, 0.65),
                _ => (dur, 0.0),
            };
            let mut loaded = loaded;
            if shell {
                while loaded < need && t >= start + per * (loaded + 1) as f32 - 1e-4 {
                    loaded += 1;
                    let s = &mut self.weapons.slots[k];
                    s.ammo += 1;
                    if !self.inf_ammo {
                        s.reserve = s.reserve.saturating_sub(1);
                    }
                }
            }
            // cancel-to-fire for shell reloads
            let cancel = shell && self.weapons.slots[k].ammo >= 1 && (inp.pressed.has(Buttons::FIRE));
            if cancel || t >= dur {
                if !shell {
                    let s = &mut self.weapons.slots[k];
                    let take = need.min(if self.inf_ammo { need } else { s.reserve });
                    s.ammo += take;
                    if !self.inf_ammo {
                        s.reserve -= take;
                    }
                }
                self.weapons.phase = Phase::Ready;
                let kind = self.weapons.kind;
                self.ev.push(GameEvent::ReloadEnd { weapon: kind });
                if !cancel {
                    self.weapons.spread_now = self.current_spread();
                    return;
                }
            } else {
                self.weapons.phase = Phase::Reloading { t, dur, loaded, need };
                self.weapons.spread_now = self.current_spread();
                return;
            }
        }

        // ---- manual reload
        let kind = self.weapons.kind;
        if inp.pressed.has(Buttons::RELOAD) {
            self.start_reload();
        }

        // ---- fire
        match kind {
            WeaponKind::PulseRifle => {
                if inp.held.has(Buttons::FIRE) && time >= self.weapons.next_fire {
                    self.shoot_rifle(enemies);
                }
            }
            WeaponKind::Scattergun => {
                if self.weapons.trigger_buf > 0.0 && time >= self.weapons.next_fire {
                    self.shoot_scatter(enemies);
                }
            }
            WeaponKind::Launcher => {
                if self.weapons.trigger_buf > 0.0 && time >= self.weapons.next_fire {
                    self.shoot_launcher();
                }
                if inp.pressed.has(Buttons::ALT_FIRE) {
                    self.detonate_player_grenades();
                }
            }
            WeaponKind::GravGauntlet => self.update_gauntlet(enemies, inp, dt),
            WeaponKind::Fabricator => self.update_fabricator(enemies, inp, dt),
        }
        self.weapons.spread_now = self.current_spread();
    }

    fn start_reload(&mut self) {
        let kind = self.weapons.kind;
        if !matches!(kind, WeaponKind::PulseRifle | WeaponKind::Scattergun | WeaponKind::Launcher) {
            return;
        }
        if !matches!(self.weapons.phase, Phase::Ready) {
            return;
        }
        let k = kind as usize;
        let s = self.weapons.slots[k];
        let need = MAG[k] - s.ammo.min(MAG[k]);
        if need == 0 || (s.reserve == 0 && !self.inf_ammo) {
            return;
        }
        let avail = if self.inf_ammo { need } else { need.min(s.reserve) };
        let dur = match kind {
            WeaponKind::PulseRifle => {
                if s.ammo == 0 {
                    2.4
                } else {
                    2.0
                }
            }
            WeaponKind::Scattergun => 0.40 + 0.50 * avail as f32,
            _ => 0.40 + 0.65 * avail as f32,
        };
        self.weapons.phase = Phase::Reloading { t: 0.0, dur, loaded: 0, need: avail };
        self.weapons.aim = 0.0;
        self.ev.push(GameEvent::ReloadStart { weapon: kind, duration: dur });
    }

    fn dry_fire(&mut self) {
        let kind = self.weapons.kind;
        if self.weapons.dry_cd <= 0.0 {
            self.weapons.dry_cd = 0.3;
            self.ev.push(GameEvent::DryFire { weapon: kind });
        }
        self.weapons.next_fire = self.time + 0.2;
        self.weapons.trigger_buf = 0.0;
        self.start_reload();
    }

    fn consume_ammo(&mut self) -> bool {
        let k = self.weapons.kind as usize;
        if self.weapons.slots[k].ammo == 0 {
            self.dry_fire();
            return false;
        }
        if !self.inf_ammo {
            self.weapons.slots[k].ammo -= 1;
        }
        true
    }

    fn carry_fire_timer(&mut self, interval: f32) {
        let t = self.time;
        let w = &mut self.weapons;
        // carry the remainder so the average cadence is exact; never schedule in the past by more than one tick
        if t - w.next_fire < crate::core::TICK_DT * 1.5 {
            w.next_fire += interval;
        } else {
            w.next_fire = t + interval;
        }
        w.last_shot = t;
        w.shots_fired += 1;
        w.trigger_buf = 0.0;
    }

    fn add_kick(&mut self, pitch: f32, yaw: f32, hl: f32) {
        let y = 2.0 * std::f32::consts::LN_2 / hl.max(1e-3);
        let e = std::f32::consts::E;
        let p = &mut self.player;
        p.punch.x += pitch * 0.5;
        p.punch_vel.x += pitch * 0.5 * e * y;
        p.punch.y += yaw * 0.5;
        p.punch_vel.y += yaw * 0.5 * e * y;
        p.punch.x = p.punch.x.clamp(-MAX_PUNCH_PITCH, MAX_PUNCH_PITCH);
        p.punch.y = p.punch.y.clamp(-MAX_PUNCH_YAW, MAX_PUNCH_YAW);
    }

    fn log_shot(&mut self) {
        if self.weapons.record {
            let s = self.weapons.spread_now;
            let p = self.player.view_pitch();
            let y = self.player.view_yaw() - self.player.yaw;
            self.weapons.recoil_log.push((p, y, s));
        }
    }

    fn shoot_rifle(&mut self, enemies: &mut EnemySystem) {
        if !self.consume_ammo() {
            return;
        }
        let i = self.weapons.shot_index;
        let spread = if i == 0 { self.base_spread_rifle() } else { self.current_spread() };
        let fwd = self.view_dir();
        let r = self.rng.f32().sqrt() * spread;
        let phi = self.rng.f32() * TAU;
        let dir = cone_dir(fwd, r, phi);
        let muzzle = self.muzzle_pos(WeaponKind::PulseRifle);
        self.ev.push(GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, muzzle, dir });
        let eye = self.eye_pos();
        self.player_hitscan(enemies, eye, dir, muzzle, TracerKind::Pulse, ImpactKind::Bullet, 12.0, (35.0, 90.0, 0.6), 3.0);
        self.noise(muzzle, 40.0, true);
        // recoil: deterministic pattern + bounded jitter, three channels (view kick, spread bloom, heat)
        let t = (i.min(14)) as f32 / 14.0;
        let jit = 1.0 + (self.rng.f32() - 0.5) * 0.3;
        let pitch = rad(0.65 + (0.45 - 0.65) * t) * jit;
        let yaw = rad(0.30) * (0.9 * i as f32).sin() * (i as f32 / 6.0).min(1.0) * (1.0 + (self.rng.f32() - 0.5) * 0.3);
        self.add_kick(pitch, yaw, 0.12);
        let w = &mut self.weapons;
        w.shot_index += 1;
        w.sustained = (w.sustained + 0.04).min(0.9);
        w.heat = (w.heat + 0.035).min(1.0);
        self.carry_fire_timer(RIFLE_INTERVAL);
        self.weapons.spread_now = self.current_spread();
        self.log_shot();
    }

    fn shoot_scatter(&mut self, enemies: &mut EnemySystem) {
        if !self.consume_ammo() {
            return;
        }
        let spread = self.current_spread();
        let fwd = self.view_dir();
        let muzzle = self.muzzle_pos(WeaponKind::Scattergun);
        self.ev.push(GameEvent::WeaponFired { weapon: WeaponKind::Scattergun, muzzle, dir: fwd });
        let eye = self.eye_pos();
        // fixed rosette: centre + 3 inner + 6 outer, random rotation per blast, small per-pellet wobble
        let rot = self.rng.f32() * TAU;
        let mut pellets: [(f32, f32); 10] = [(0.0, 0.0); 10];
        for k in 0..3 {
            pellets[1 + k] = (0.42, rot + k as f32 * TAU / 3.0);
        }
        for k in 0..6 {
            pellets[4 + k] = (0.92, rot + 0.5 + k as f32 * TAU / 6.0);
        }
        for (rr, ang) in pellets {
            let wobble = 1.0 + (self.rng.f32() - 0.5) * 0.16;
            let a = (rr * wobble).min(1.0) * spread;
            let dir = cone_dir(fwd, a, ang + (self.rng.f32() - 0.5) * 0.25);
            self.player_hitscan(enemies, eye, dir, muzzle, TracerKind::Pellet, ImpactKind::Pellet, 9.0, (6.0, 25.0, 0.2), 55.0);
        }
        self.noise(muzzle, 55.0, true);
        let side = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
        let yaw = rad(1.5) * side * (0.6 + 0.4 * self.rng.f32());
        self.add_kick(rad(5.0), yaw, 0.20);
        self.weapons.sustained = 0.0;
        self.carry_fire_timer(SCATTER_INTERVAL);
        self.log_shot();
    }

    fn shoot_launcher(&mut self) {
        if !self.consume_ammo() {
            return;
        }
        let fwd = self.view_dir();
        let spread = self.current_spread();
        let r = self.rng.f32().sqrt() * spread;
        let phi = self.rng.f32() * TAU;
        let dir = cone_dir(fwd, r, phi);
        let eye = self.eye_pos();
        // spawn at the muzzle unless the muzzle is behind a corner, then at the eye
        let muzzle = self.muzzle_pos(WeaponKind::Launcher);
        let to_m = muzzle - eye;
        let blocked = self.ray_world(eye, to_m.normalize_or_zero(), to_m.length()).is_some();
        let pos = if blocked { eye + dir * 0.3 } else { muzzle };
        let vel = dir * GRENADE_SPEED + self.player.vel * 0.6;
        self.ev.push(GameEvent::WeaponFired { weapon: WeaponKind::Launcher, muzzle: pos, dir });
        if let Some(id) = self.spawn_grenade(pos, vel, true) {
            self.ev.push(GameEvent::ProjectileFired { kind: ProjectileKind::Grenade, id: EntityId(id), pos, vel });
        }
        self.noise(pos, 30.0, true);
        let jy = rad(0.3) * (self.rng.f32() - 0.5);
        self.add_kick(rad(3.2), jy, 0.20);
        self.carry_fire_timer(LAUNCHER_INTERVAL);
        self.log_shot();
    }

    fn detonate_player_grenades(&mut self) {
        for e in self.ents.slab.iter_mut().flatten() {
            if let EntKind::Grenade { fuse, by_player: true } = &mut e.kind {
                *fuse = 0.0;
            }
        }
    }

    /// One hitscan from the eye along `dir` with damage falloff `(full_range, max_range, min_mult)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn player_hitscan(
        &mut self,
        enemies: &mut EnemySystem,
        eye: Vec3,
        dir: Vec3,
        muzzle: Vec3,
        tracer: TracerKind,
        impact: ImpactKind,
        damage: f32,
        falloff: (f32, f32, f32),
        impulse: f32,
    ) {
        const MAX_T: f32 = 300.0;
        let hit = self.trace_player_shot(enemies, eye, dir, MAX_T);
        let weapon = self.weapons.kind;
        let _ = weapon;
        match hit {
            None => {
                let to = eye + dir * 150.0;
                self.ev.push(GameEvent::Tracer { kind: tracer, from: muzzle, to, hit: false });
            }
            Some(h) => {
                let mult = {
                    let (full, maxr, minm) = falloff;
                    if h.t <= full {
                        1.0
                    } else if h.t >= maxr {
                        minm
                    } else {
                        1.0 + (minm - 1.0) * (h.t - full) / (maxr - full)
                    }
                };
                // the camera ray may see past a corner the muzzle cannot: stop the visible trail at the blocker
                let mut to = h.point;
                let md = to - muzzle;
                let ml = md.length();
                if ml > 0.2 {
                    if let Some(b) = self.ray_world(muzzle, md / ml, ml - 0.1) {
                        to = b.point;
                    }
                }
                self.ev.push(GameEvent::Tracer { kind: tracer, from: muzzle, to, hit: true });
                match h.what {
                    HitWhat::Enemy { id, kind, weak_spot } => {
                        let dmg = damage * mult * if weak_spot { 2.0 } else { 1.0 };
                        let killed = enemies.damage(self, id, dmg, dir * impulse, h.point);
                        if killed {
                            self.stats.kills += 1;
                        }
                        self.ev.push(GameEvent::Impact { kind: impact, pos: h.point, normal: h.normal, surface: nocturne_core::SurfaceKind::Machine, target: id, strength: (dmg / 12.0).clamp(0.2, 3.0) });
                        self.ev.push(GameEvent::HitConfirm { killed, weak_spot });
                        let _ = kind;
                    }
                    HitWhat::Body(handle) => {
                        let (id, _) = self.damage_body(handle, damage * mult, true, h.point);
                        if let Some(m) = self.phys.body(handle).map(|b| b.mass) {
                            // strong shove, but light props are not turned into bullets: at most 6 m/s per hit
                            let j = (impulse * mult.max(0.3)).min(m * 6.0);
                            self.phys.apply_impulse(handle, dir * j, Some(h.point));
                        }
                        self.ev.push(GameEvent::Impact { kind: impact, pos: h.point, normal: h.normal, surface: h.surface, target: EntityId(id), strength: (damage / 12.0).clamp(0.2, 3.0) });
                    }
                    HitWhat::Terrain | HitWhat::Static => {
                        self.ev.push(GameEvent::Impact { kind: impact, pos: h.point, normal: h.normal, surface: h.surface, target: EntityId::NONE, strength: (damage / 12.0).clamp(0.2, 3.0) });
                    }
                }
            }
        }
    }

    pub fn weapon_view(&self) -> WeaponView {
        let w = &self.weapons;
        let k = w.kind as usize;
        WeaponView {
            kind: w.kind,
            ammo: w.slots[k].ammo,
            mag_size: MAG[k],
            reserve: if self.inf_ammo && MAG[k] > 0 { 999 } else { w.slots[k].reserve },
            phase: if w.kind == WeaponKind::GravGauntlet && w.shockwave_cd > 0.0 && matches!(w.phase, Phase::Ready) {
                // the shockwave cooling down shows as a charge filling back up
                WeaponPhase::Charging((1.0 - w.shockwave_cd / 1.6).clamp(0.0, 1.0))
            } else {
                w.view_phase()
            },
            shots_fired: w.shots_fired,
            spread: w.spread_now,
            heat: w.heat,
            aiming: w.aim > 0.5,
            held: self.gauntlet.held_id(),
        }
    }
}

#[allow(dead_code)]
fn _unused(_: Vec2) {}
