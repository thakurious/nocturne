//! Prop health and breakage, collision events and damage, thrown bodies hurting machines, debris lifetime,
//! nav stamping of settled props, grenade fuses.
//!
//! Chain reactions: explosive props primed by damage detonate after a short randomised fuse and at most
//! `MAX_DETONATIONS_PER_TICK` per tick (docs/references/physics-movement.md 3.5.1 point 5; gameplay brief 3.7).
//! No Blueprint Bin guide covers destruction at this level (the mesh-fracture guide was skimmed: it describes
//! offline fracture plans, we use pre-modelled debris pieces instead).

use crate::core::*;
use crate::ents::*;
use crate::util::*;
use glam::{Quat, Vec3};
use kestrel_enemies::EnemySystem;
use kestrel_proto::*;
use nocturne_core::{Obb, SurfaceKind};
use nocturne_physics::{BodyHandle, ColliderRef, Shape};
use nocturne_procgen::types::PropKind;

const MAX_DETONATIONS_PER_TICK: u32 = 3;

impl Core {
    /// Apply damage to the entity owning `handle`. Returns (entity id or 0, destroyed).
    pub fn damage_body(&mut self, handle: BodyHandle, amount: f32, by_player: bool, _point: Vec3) -> (u32, bool) {
        let Some(idx) = self.ents.idx_of_body(handle) else { return (0, false) };
        let fuse_delay = 0.10 + self.rng.f32() * 0.18;
        let (def, explosive) = match self.ents.get(idx).map(|e| e.kind) {
            Some(EntKind::Prop { def }) => (def, self.lv.props.get(def as usize).map_or(false, |p| p.explosive)),
            _ => return (self.ents.get(idx).map_or(0, |e| e.id), false),
        };
        let _ = def;
        let e = self.ents.get_mut(idx).unwrap();
        e.health -= amount.max(0.0);
        let id = e.id;
        if e.health <= 0.0 && !e.doomed {
            if explosive {
                if e.fuse.is_none() {
                    e.fuse = Some(fuse_delay);
                    e.fuse_by_player = by_player;
                }
            } else {
                e.doomed = true;
            }
            return (id, true);
        }
        (id, false)
    }

    pub fn damage_ent_by_idx(&mut self, idx: usize, amount: f32, by_player: bool) {
        if let Some(h) = self.ents.get(idx).map(|e| e.body) {
            self.damage_body(h, amount, by_player, Vec3::ZERO);
        }
    }

    /// Queue an explosion for the end of this tick's machine update.
    pub fn queue_explosion(&mut self, pos: Vec3, radius: f32, strength: f32, by_player: bool, owner: EntityId, delay: f32) {
        self.explosions.push(PendingExplosion { pos, radius, strength, by_player, owner, delay });
    }

    pub(crate) fn break_prop(&mut self, idx: usize) {
        let Some(e) = self.ents.get(idx) else { return };
        let EntKind::Prop { def } = e.kind else { return };
        let handle = e.body;
        let Some(b) = self.phys.body(handle) else {
            self.remove_ent(idx);
            return;
        };
        let (pos, rot, vel, angvel) = (b.pos, b.rot, b.linvel, b.angvel);
        let info = self.lv.props[def as usize].clone();
        self.remove_ent(idx);
        self.stats.props_broken += 1;
        self.ev.push(GameEvent::PropBroken { kind: def, pos, surface: info.surface });
        self.noise(pos, 20.0, true);
        let (pool, count) = match info.surface {
            SurfaceKind::Wood => (self.lv.wood_debris.clone(), (info.mass / 7.0).clamp(4.0, 9.0) as usize),
            SurfaceKind::Metal | SurfaceKind::Machine => (self.lv.metal_debris.clone(), (info.mass / 25.0).clamp(2.0, 5.0) as usize),
            _ => (Vec::new(), 0),
        };
        if pool.is_empty() {
            return;
        }
        for _ in 0..count {
            let d = &pool[self.rng.index(pool.len())];
            let local = Vec3::new(self.rng.range(-1.0, 1.0), self.rng.range(-1.0, 1.0), self.rng.range(-1.0, 1.0)) * info.half * 0.7;
            let p = pos + rot * local;
            let out = (p - pos).normalize_or_zero();
            let v = vel * 0.6 + out * self.rng.range(1.5, 4.5) + Vec3::Y * self.rng.range(0.5, 2.5);
            let av = angvel * 0.5 + Vec3::new(self.rng.range(-8.0, 8.0), self.rng.range(-8.0, 8.0), self.rng.range(-8.0, 8.0));
            let r = Quat::from_euler(glam::EulerRot::XYZ, self.rng.range(0.0, 6.28), self.rng.range(0.0, 6.28), self.rng.range(0.0, 6.28)) * rot;
            self.spawn_debris_ent(d.model, p, r, v, av, d.half, d.mass, d.surface);
        }
    }

    /// Per-tick entity bookkeeping: ageing, fuses, breakage, out-of-world cleanup, nav stamps.
    pub(crate) fn step_ents(&mut self, enemies: &mut EnemySystem, dt: f32) {
        self.detonations_this_tick = 0;
        self.stamp_budget = 2;
        // anything that reaches the edge of the heightfield leaves the world (the level fences the compound with
        // cliffs, so this only catches things blown off the mesa)
        let bmin = self.lv.bounds_min;
        let bmax = self.lv.bounds_max;
        let floor = self.lv.floor_y - 40.0;
        let n = self.ents.slab.len();
        let mut to_remove: Vec<usize> = Vec::new();
        let mut to_break: Vec<usize> = Vec::new();
        let mut to_explode: Vec<(usize, Vec3, f32, f32, bool)> = Vec::new();
        for i in 0..n {
            let Some(e) = self.ents.get(i) else { continue };
            let handle = e.body;
            let Some(b) = self.phys.body(handle) else {
                to_remove.push(i);
                continue;
            };
            let (pos, sleeping, fixed) = (b.pos, b.sleeping, b.fixed);
            if !finite3(pos) || pos.x < bmin.x || pos.x > bmax.x || pos.z < bmin.y || pos.z > bmax.y || pos.y < floor {
                to_remove.push(i);
                continue;
            }
            let e = self.ents.get_mut(i).unwrap();
            e.age += dt;
            e.thrown = (e.thrown - dt).max(0.0);
            e.hit_cd = (e.hit_cd - dt).max(0.0);
            if sleeping || fixed {
                e.asleep_time += dt;
            } else {
                e.asleep_time = 0.0;
            }
            match e.kind {
                EntKind::Debris { .. } => {
                    if e.age > 28.0 || e.asleep_time > 7.0 {
                        to_remove.push(i);
                    }
                }
                EntKind::Prop { def } => {
                    if e.doomed {
                        to_break.push(i);
                        continue;
                    }
                    if let Some(f) = e.fuse.as_mut() {
                        *f -= dt;
                        if *f <= 0.0 {
                            let (r, s) = match self.lv.props[def as usize].kind {
                                PropKind::GasCanister => (3.5, 0.6),
                                _ => (5.5, 1.3),
                            };
                            to_explode.push((i, pos, r, s, e.fuse_by_player));
                        }
                    }
                }
                EntKind::Grenade { .. } => {}
            }
        }
        for i in to_remove {
            self.remove_ent(i);
        }
        for i in to_break {
            self.break_prop(i);
        }
        for (i, pos, r, s, by_player) in to_explode {
            if self.detonations_this_tick >= MAX_DETONATIONS_PER_TICK {
                break; // the rest stay primed with an expired fuse and go off next tick
            }
            self.detonations_this_tick += 1;
            self.remove_ent(i);
            self.explode_now(enemies, pos, r, s, by_player, EntityId::NONE);
        }
        self.step_grenades(enemies, dt);
        self.stamp_nav(dt);
    }

    fn step_grenades(&mut self, enemies: &mut EnemySystem, dt: f32) {
        let mut vols = Vec::new();
        let mut have_vols = false;
        let n = self.ents.slab.len();
        for i in 0..n {
            let Some(e) = self.ents.get(i) else { continue };
            let EntKind::Grenade { fuse, by_player } = e.kind else { continue };
            let handle = e.body;
            let Some(b) = self.phys.body(handle) else { continue };
            let pos = b.pos;
            let mut boom = fuse - dt <= 0.0;
            let mut direct: Option<EnemyVolume> = None;
            if !boom && by_player {
                if !have_vols {
                    enemies.volumes(&mut vols);
                    have_vols = true;
                }
                for v in &vols {
                    if (v.center - pos).length() < v.radius + 0.12 {
                        direct = Some(*v);
                        boom = true;
                        break;
                    }
                }
            }
            if boom {
                if let Some(v) = direct {
                    // contact detonation: direct-hit damage on top of the blast
                    let killed = enemies.damage(self, v.id, 60.0, Vec3::ZERO, pos);
                    if killed {
                        self.stats.kills += 1;
                    }
                    self.ev.push(GameEvent::HitConfirm { killed, weak_spot: false });
                }
                self.remove_ent(i);
                self.explode_now(enemies, pos, 5.0, 1.0, by_player, EntityId::NONE);
            } else if let Some(Ent { kind: EntKind::Grenade { fuse: f, .. }, .. }) = self.ents.get_mut(i) {
                *f -= dt;
            }
        }
    }

    fn stamp_nav(&mut self, dt: f32) {
        self.nav_dirty += dt;
        let n = self.ents.slab.len();
        for i in 0..n {
            if self.stamp_budget == 0 {
                break;
            }
            let Some(e) = self.ents.get(i) else { continue };
            if !matches!(e.kind, EntKind::Prop { .. }) {
                continue;
            }
            let handle = e.body;
            let Some(b) = self.phys.body(handle) else { continue };
            let (pos, rot, shape) = (b.pos, b.rot, b.shape);
            if let Some(o) = e.stamped {
                // moved away from where it was stamped: unstamp
                if (o.center - pos).length() > 0.12 && !(b.sleeping || b.fixed) {
                    self.nav.stamp_obstacle(&o, false);
                    self.ents.get_mut(i).unwrap().stamped = None;
                    self.stamp_budget -= 1;
                }
                continue;
            }
            if e.asleep_time < 1.2 || e.held {
                continue;
            }
            let (half, rot) = match shape {
                Shape::Box { half } => (half, rot),
                Shape::Sphere { radius } => (Vec3::splat(radius), Quat::IDENTITY),
                Shape::Capsule { radius, half_height } => {
                    let a = (rot * Vec3::Y).abs() * half_height + Vec3::splat(radius);
                    (a, Quat::IDENTITY)
                }
            };
            let o = Obb::new(pos, half, rot);
            let bb = o.aabb();
            // only things that block a walker: tall enough
            if bb.max.y - bb.min.y < 0.5 {
                continue;
            }
            self.nav.stamp_obstacle(&o, true);
            self.ents.get_mut(i).unwrap().stamped = Some(o);
            self.stamp_budget -= 1;
        }
    }

    /// Turn physics contact events into `Collision` events (thresholded, token-bucket limited) and damage.
    pub(crate) fn process_contacts(&mut self, dt: f32) {
        self.collision_tokens = (self.collision_tokens + 45.0 * dt).min(24.0);
        let mut buf = std::mem::take(&mut self.contact_buf);
        buf.clear();
        self.phys.drain_contact_events(&mut buf);
        // strongest first so the token bucket keeps the interesting ones
        buf.sort_by(|a, b| b.impulse.partial_cmp(&a.impulse).unwrap_or(std::cmp::Ordering::Equal));
        for c in buf.iter() {
            let ia = match c.a {
                ColliderRef::Body(h) => self.ents.idx_of_body(h),
                _ => None,
            };
            let ib = match c.b {
                ColliderRef::Body(h) => self.ents.idx_of_body(h),
                _ => None,
            };
            // grenade bounce
            let mut grenade_bounce = false;
            for (ix, other_surface, flip) in [(ia, c.surface_b, true), (ib, c.surface_a, false)] {
                if let Some(i) = ix {
                    if let Some(Ent { kind: EntKind::Grenade { .. }, .. }) = self.ents.get(i) {
                        grenade_bounce = true;
                        if c.rel_speed > 1.5 && self.collision_tokens >= 1.0 {
                            let n = if flip { -c.normal } else { c.normal };
                            self.ev.push(GameEvent::ProjectileBounce { kind: ProjectileKind::Grenade, pos: c.point, normal: n, surface: other_surface, speed: c.rel_speed });
                            self.collision_tokens -= 1.0;
                            self.noise(c.point, 12.0, true);
                        }
                    }
                }
            }
            if grenade_bounce {
                continue;
            }
            if c.rel_speed >= 1.5 && c.impulse >= 2.0 {
                if self.collision_tokens >= 1.0 {
                    self.collision_tokens -= 1.0;
                    self.stats.contacts_raised += 1;
                    self.ev.push(GameEvent::Collision { pos: c.point, normal: c.normal, surface_a: c.surface_a, surface_b: c.surface_b, impulse: c.impulse, rel_speed: c.rel_speed });
                    if c.rel_speed >= 9.0 {
                        self.ev.push(GameEvent::Impact { kind: ImpactKind::Blunt, pos: c.point, normal: c.normal, surface: c.surface_b, target: EntityId::NONE, strength: (c.rel_speed / 20.0).clamp(0.2, 2.0) });
                    }
                    if c.impulse > 25.0 {
                        let loud = (c.impulse.sqrt() * 2.5).clamp(5.0, 24.0);
                        self.noise(c.point, loud, false);
                    }
                } else {
                    self.stats.contacts_dropped += 1;
                }
            }
            // hard collisions hurt props: damage grows with the square of the speed above 7 m/s, shared by mass
            if c.rel_speed > 7.0 {
                let base = (c.rel_speed - 7.0).powi(2) * 1.2;
                let ma = ia.and_then(|i| self.ents.get(i)).map(|e| e.mass);
                let mb = ib.and_then(|i| self.ents.get(i)).map(|e| e.mass);
                let by_player = ia.and_then(|i| self.ents.get(i)).map_or(false, |e| e.thrown > 0.0) || ib.and_then(|i| self.ents.get(i)).map_or(false, |e| e.thrown > 0.0);
                if let (Some(i), ma_) = (ia, ma) {
                    let share = match mb {
                        Some(mb) => (2.0 * mb / (ma_.unwrap_or(1.0) + mb)).min(2.0),
                        None => 1.0,
                    };
                    self.damage_ent_by_idx(i, base * share, by_player);
                }
                if let (Some(i), mb_) = (ib, mb) {
                    let share = match ma {
                        Some(ma) => (2.0 * ma / (mb_.unwrap_or(1.0) + ma)).min(2.0),
                        None => 1.0,
                    };
                    self.damage_ent_by_idx(i, base * share, by_player);
                }
            }
        }
        self.contact_buf = buf;
    }

    /// Fast bodies hurt machines they hit (thrown crates, swung barrels, shockwave-launched props).
    pub(crate) fn bodies_hit_machines(&mut self, enemies: &mut EnemySystem) {
        if enemies.alive_count() == 0 {
            return;
        }
        let mut vols = Vec::new();
        enemies.volumes(&mut vols);
        if vols.is_empty() {
            return;
        }
        let n = self.ents.slab.len();
        for i in 0..n {
            let Some(e) = self.ents.get(i) else { continue };
            if !matches!(e.kind, EntKind::Prop { .. }) || e.hit_cd > 0.0 {
                continue;
            }
            let (handle, mass, thrown) = (e.body, e.mass, e.thrown > 0.0);
            let Some(b) = self.phys.body(handle) else { continue };
            if b.sleeping || b.fixed {
                continue;
            }
            let speed = b.linvel.length();
            if speed < 5.0 || mass < 3.0 {
                continue;
            }
            let bb = b.aabb();
            let (pos, vel) = (b.pos, b.linvel);
            for v in &vols {
                let cp = closest_on_aabb(v.center, bb.min, bb.max);
                if (cp - v.center).length() > v.radius {
                    continue;
                }
                let rel = (vel - v.vel).length();
                if rel < 5.0 {
                    continue;
                }
                let dmg = (0.5 * mass * rel * rel / 40.0).clamp(5.0, 80.0) * if thrown { 1.0 } else { 0.6 };
                let dir = (v.center - pos).normalize_or_zero();
                let killed = enemies.damage(self, v.id, dmg, dir * (mass * rel * 0.25), cp);
                self.ev.push(GameEvent::Impact { kind: ImpactKind::Blunt, pos: cp, normal: -dir, surface: SurfaceKind::Machine, target: v.id, strength: (rel / 15.0).clamp(0.3, 2.0) });
                if thrown {
                    if killed {
                        self.stats.kills += 1;
                    }
                    self.ev.push(GameEvent::HitConfirm { killed, weak_spot: false });
                }
                // momentum goes into the machine: the body slows
                if let Some(bm) = self.phys.body_mut(handle) {
                    bm.linvel *= 0.45;
                }
                if let Some(em) = self.ents.get_mut(i) {
                    em.hit_cd = 0.5;
                }
                break;
            }
        }
    }
}
