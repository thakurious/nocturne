//! `World`: the facade the shell calls. Pairs the sim `Core` with the machines' `EnemySystem` so the machines can
//! borrow the core as their host while it ticks.

use crate::core::*;
use crate::ents::*;
use glam::{Quat, Vec3};
use kestrel_enemies::EnemySystem;
use kestrel_proto::*;
use nocturne_core::{rng::splitmix64, Rng};
use nocturne_procgen::types::LevelDesc;
use std::time::Instant;

pub struct World {
    pub core: Core,
    pub enemies: EnemySystem,
}

impl World {
    /// Build the simulated world from the generated level. Deterministic for a given level + seed.
    pub fn new(level: &LevelDesc, seed: u64) -> Self {
        let mut core = Core::build(level, seed);
        let mut enemies = EnemySystem::new(&level.parts, seed ^ 0xE4E5);
        let spawns = core.lv.enemy_spawns.clone();
        for (k, p) in spawns {
            enemies.spawn(&mut core, k, p);
        }
        World { core, enemies }
    }

    /// Advance one fixed 60 Hz tick (scaled by the sandbox time scale). `events` is appended to.
    pub fn tick(&mut self, input: &PlayerInput, cmds: &[SandboxCmd], events: &mut Vec<GameEvent>) {
        let t0 = Instant::now();
        let World { core, enemies } = self;
        // never let a bad input poison the sim: NaN look or axis is dropped, absurd look deltas are clamped
        let mut input = *input;
        if !input.move_axis.is_finite() {
            input.move_axis = glam::Vec2::ZERO;
        }
        if !input.look_delta.is_finite() {
            input.look_delta = glam::Vec2::ZERO;
        }
        input.look_delta = input.look_delta.clamp(glam::Vec2::splat(-1.5), glam::Vec2::splat(1.5));
        let input = &input;
        core.tick += 1;
        let dt = TICK_DT * core.time_scale;
        core.dt = dt;
        core.time += dt;
        // the day rate is hours per REAL second: slow motion slows the sim but not the sky
        core.tod = (core.tod + core.day_rate * TICK_DT).rem_euclid(24.0);
        // all sim randomness is re-derived per tick, so a save needs no RNG state
        core.rng = Rng::new(splitmix64(core.seed ^ core.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)));

        let mut tp = Instant::now();
        let mut lap = |slot: usize, prof: &mut [f32; 8]| {
            let n = Instant::now();
            prof[slot] = (n - tp).as_secs_f32() * 1000.0;
            tp = n;
        };
        for c in cmds {
            core.apply_cmd(enemies, *c);
        }
        lap(0, &mut core.prof);
        for n in core.noises.iter_mut() {
            n.age += dt;
        }
        core.noises.retain(|n| n.age < 4.0);

        if core.player.alive {
            core.step_player(input, dt);
        } else {
            core.step_player_dead(dt);
        }
        lap(1, &mut core.prof);
        core.update_aim(enemies);
        if core.player.alive {
            core.update_weapons(enemies, input, dt);
        }
        lap(2, &mut core.prof);
        if core.gauntlet.held.is_some() && !core.player.alive {
            core.release_held(false);
        }

        core.path_pool.set(crate::host::PATH_TICK_POOL);
        let te = Instant::now();
        enemies.tick(core, dt);
        core.enemies_ms = te.elapsed().as_secs_f32() * 1000.0;
        lap(3, &mut core.prof);
        core.process_explosions(enemies, dt);
        core.step_bolts(dt);
        lap(4, &mut core.prof);
        core.step_ents(enemies, dt);
        lap(5, &mut core.prof);
        core.phys.step(dt);
        core.phys_ms = core.phys.stats().step_ms;
        lap(6, &mut core.prof);
        core.process_contacts(dt);
        core.bodies_hit_machines(enemies);
        core.process_explosions(enemies, 0.0);
        lap(7, &mut core.prof);

        events.append(&mut core.ev);
        core.last_tick_ms = t0.elapsed().as_secs_f32() * 1000.0;
    }

    /// Fill `out` with the state after the latest tick (clears the vectors first).
    pub fn snapshot(&self, out: &mut Snapshot) {
        let c = &self.core;
        out.entities.clear();
        out.lights.clear();
        out.beams.clear();
        out.tick = c.tick;
        out.time = c.time;
        out.time_of_day = c.tod;
        out.time_scale = c.time_scale;
        out.day_rate = c.day_rate;
        // Wind: a steady desert breeze whose strength and heading drift slowly (deterministic, from sim time).
        let (gust, veer) = (1.0 + 0.35 * (c.time * 0.11).sin() + 0.15 * (c.time * 0.37 + 1.3).sin(), 0.25 * (c.time * 0.05).sin());
        out.wind = kestrel_proto::Vec2::from_angle(0.32 + veer) * (3.2 * gust);

        let p = &c.player;
        out.player = PlayerView {
            eye: c.eye_pos(),
            prev_eye: p.prev_eye,
            yaw: p.view_yaw(),
            pitch: p.view_pitch(),
            prev_yaw: p.prev_yaw,
            prev_pitch: p.prev_pitch,
            vel: p.vel,
            grounded: c.cs.grounded,
            ground_surface: c.cs.ground_surface,
            crouch: p.crouch,
            sliding: p.sliding,
            sprinting: p.sprinting && c.player_speed_h() > 3.0,
            alive: p.alive,
            health: p.health,
            max_health: crate::player::MAX_HEALTH,
            shield: p.shield,
            max_shield: crate::player::MAX_SHIELD,
            flashlight: p.flashlight,
            weapon: c.weapon_view(),
            stride: p.stride,
        };

        let aimed_ok = matches!(c.weapons.kind, WeaponKind::Fabricator | WeaponKind::GravGauntlet);
        for (_, e) in c.ents.iter() {
            let Some(b) = c.phys.body(e.body) else { continue };
            let mut flags = 0u32;
            let mut tint = [1.0f32; 4];
            let mut emissive = 0.0f32;
            if e.frozen {
                flags |= view_flags::FROZEN;
                tint = [0.82, 0.92, 1.08, 1.0];
            }
            if e.held {
                flags |= view_flags::HELD;
            }
            if aimed_ok && e.id == c.aim_ent {
                flags |= view_flags::AIMED;
            }
            let model = match e.kind {
                EntKind::Prop { def } => {
                    if let Some(f) = e.fuse {
                        // primed explosive: flicker towards hot red as the fuse runs down
                        let k = 0.5 + 0.5 * (c.time * 38.0).sin();
                        let heat = (1.0 - f / 0.3).clamp(0.0, 1.0);
                        tint = [1.0 + 0.8 * k * heat, 1.0 - 0.45 * heat, 1.0 - 0.55 * heat, 1.0];
                    }
                    Model::Prop(def)
                }
                EntKind::Debris { model } => {
                    if e.mass < 0.8 {
                        flags |= view_flags::NO_SHADOW;
                    }
                    model
                }
                EntKind::Grenade { fuse, .. } => {
                    let blink = if fuse < 0.8 { 0.5 + 0.5 * (c.time * 30.0).sin() } else { 0.5 + 0.5 * (c.time * 6.0).sin().max(0.0) };
                    emissive = 1.5 + 5.0 * blink;
                    Model::Part { assembly: "grenade", part: 0 }
                }
            };
            out.entities.push(EntityView {
                id: EntityId(e.id),
                model,
                pos: b.pos,
                rot: b.rot,
                prev_pos: b.prev_pos,
                prev_rot: b.prev_rot,
                scale: 1.0,
                emissive,
                tint,
                flags,
            });
        }
        for b in &c.bolts {
            let dir = b.vel.normalize_or_zero();
            let rot = if dir == Vec3::ZERO { Quat::IDENTITY } else { Quat::from_rotation_arc(Vec3::NEG_Z, dir) };
            out.entities.push(EntityView {
                id: EntityId(b.id),
                model: Model::Part { assembly: "plasma_bolt", part: 0 },
                pos: b.pos,
                rot,
                prev_pos: b.prev,
                prev_rot: rot,
                scale: 1.0,
                emissive: 8.0,
                tint: [1.0; 4],
                flags: view_flags::NO_SHADOW,
            });
            out.lights.push(LightView { pos: b.pos, color: [0.35, 0.8, 1.0], intensity: 1.2, radius: 7.0, spot: None, casts_shadow: false });
        }

        if p.flashlight && p.alive {
            let (f, r, u) = c.view_basis();
            out.lights.push(LightView {
                pos: c.eye_pos() + r * 0.12 - u * 0.06 + f * 0.1,
                color: [1.0, 0.95, 0.84],
                intensity: 8.0,
                radius: 45.0,
                spot: Some((f, 0.16, 0.42)),
                casts_shadow: true,
            });
        }

        if let Some(id) = c.gauntlet.held {
            if let Some(b) = c.ents.idx_of_id(id).and_then(|i| c.ents.get(i)).and_then(|e| c.phys.body(e.body)) {
                let from = c.muzzle_pos(WeaponKind::GravGauntlet);
                let slack = (c.gauntlet.last_err * 2.0).clamp(0.0, 1.0);
                out.beams.push(BeamView { kind: BeamKind::GravTether, from, to: b.pos, intensity: 0.7 + 0.3 * slack });
            }
        }
        if c.weapons.kind == WeaponKind::Fabricator && p.alive {
            if let Some(h) = c.aim {
                if c.fab.flash > 0.0 {
                    out.beams.push(BeamView { kind: BeamKind::FabricatorRay, from: c.muzzle_pos(WeaponKind::Fabricator), to: h.point, intensity: c.fab.flash });
                }
            }
        }

        self.enemies.views_with_host(&self.core, &mut out.entities, &mut out.lights, &mut out.beams);

        let target_health = match c.aim {
            Some(Hit { what: HitWhat::Enemy { id, .. }, .. }) => self.enemies.health_fraction(id),
            _ => None,
        };
        out.hud = HudView {
            fab_item: c.fab.item,
            god_mode: c.god,
            infinite_ammo: c.inf_ammo,
            enemies_passive: c.passive,
            kills: c.stats.kills,
            enemies_alive: self.enemies.alive_count(),
            props_alive: c.ents.count_props(),
            target_health,
        };
        let ps = c.phys.stats();
        out.stats = SimStats {
            tick_ms: c.last_tick_ms,
            physics_ms: c.phys_ms,
            enemies_ms: c.enemies_ms,
            bodies: ps.bodies as u32,
            awake_bodies: ps.awake as u32,
            contacts: ps.contacts as u32,
        };
    }

    /// Fabricator placement ghost for the shell (position, rotation, valid), if the aim hits a surface.
    pub fn fab_preview(&self) -> Option<crate::tools::FabPreview> {
        if self.core.weapons.kind != WeaponKind::Fabricator {
            return None;
        }
        self.core.fab_preview()
    }
}

impl Core {
    pub(crate) fn apply_cmd(&mut self, enemies: &mut EnemySystem, cmd: SandboxCmd) {
        match cmd {
            SandboxCmd::SpawnProp { kind, at } => {
                if self.ents.count_props() >= MAX_PROPS || kind as usize >= self.lv.props.len() {
                    self.ev.push(GameEvent::UiDeny);
                    return;
                }
                let pos = at.unwrap_or_else(|| match self.aim {
                    Some(h) if !matches!(h.what, HitWhat::Enemy { .. }) => self.fab_placement(FabItem::Prop(kind), &h).0,
                    _ => self.eye_pos() + self.view_dir() * 4.0,
                });
                let rot = yaw_rot(self.player.yaw);
                if self.spawn_prop(kind, pos, rot, Vec3::ZERO).is_some() {
                    self.ev.push(GameEvent::Spawned { pos });
                } else {
                    self.ev.push(GameEvent::UiDeny);
                }
            }
            SandboxCmd::SpawnEnemy { kind, at } => {
                if enemies.alive_count() >= 24 {
                    self.ev.push(GameEvent::UiDeny);
                    return;
                }
                let pos = at.unwrap_or_else(|| match self.aim {
                    Some(h) => h.point + Vec3::Y * 0.2,
                    None => self.eye_pos() + self.view_dir() * 8.0,
                });
                enemies.spawn(self, kind, pos);
            }
            SandboxCmd::SelectFabItem(item) => {
                self.fab.item = item;
            }
            SandboxCmd::DeleteAimed => self.fab_delete_aimed(enemies),
            SandboxCmd::FreezeAimed => self.fab_freeze_aimed(),
            SandboxCmd::ClearProps => {
                let mut n = 0;
                let idxs: Vec<usize> = self.ents.iter().map(|(i, _)| i).collect();
                for i in idxs {
                    if let Some(e) = self.ents.get(i) {
                        let pos = self.phys.body(e.body).map_or(Vec3::ZERO, |b| b.pos);
                        if matches!(e.kind, EntKind::Prop { .. }) && n < 24 {
                            self.ev.push(GameEvent::Deleted { pos });
                            n += 1;
                        }
                    }
                    self.remove_ent(i);
                }
                self.gauntlet.held = None;
                self.weapons.burden = 0.0;
            }
            SandboxCmd::ClearEnemies => enemies.clear(),
            SandboxCmd::ResetWorld => self.reset_world(enemies),
            SandboxCmd::SetTimeOfDay(h) => self.tod = if h.is_finite() { h.rem_euclid(24.0) } else { self.tod },
            SandboxCmd::SetDayRate(r) => self.day_rate = if r.is_finite() { r.max(0.0) } else { 0.0 },
            SandboxCmd::SetTimeScale(s) => self.time_scale = if s.is_finite() { s.clamp(0.05, 4.0) } else { 1.0 },
            SandboxCmd::SetGodMode(b) => self.god = b,
            SandboxCmd::SetInfiniteAmmo(b) => self.inf_ammo = b,
            SandboxCmd::SetEnemiesPassive(b) => {
                self.passive = b;
                enemies.set_passive(b);
            }
            SandboxCmd::Respawn => {
                self.release_held(false);
                self.respawn_player();
            }
        }
    }

    pub fn reset_world(&mut self, enemies: &mut EnemySystem) {
        self.release_held(false);
        let idxs: Vec<usize> = self.ents.iter().map(|(i, _)| i).collect();
        for i in idxs {
            self.remove_ent(i);
        }
        self.bolts.clear();
        self.explosions.clear();
        self.noises.clear();
        enemies.clear();
        self.spawn_level_dynamics();
        let spawns = self.lv.enemy_spawns.clone();
        for (k, p) in spawns {
            enemies.spawn(self, k, p);
        }
        self.respawn_player();
    }
}
