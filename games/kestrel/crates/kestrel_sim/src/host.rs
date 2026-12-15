//! `EnemyHost` for the sim core, plus machine projectiles (plasma bolts).

use crate::core::*;
use crate::util::*;
use glam::{Quat, Vec3};
use kestrel_proto::*;
use nocturne_core::SurfaceKind;

/// Node expansions allowed for one machine path query. Measured on the real level: legitimate queries need at most
/// ~1300 expansions (p99 1100), so 8000 is generous and a hopeless search costs well under 1 ms.
pub const PATH_BUDGET: u32 = 8_000;
/// Node expansions all machines together may spend per tick.
pub const PATH_TICK_POOL: u32 = 24_000;

impl Core {
    /// World + props + (optionally) the player capsule, nearest hit.
    pub fn trace_host(&self, from: Vec3, dir: Vec3, max_t: f32, hit_player: bool, player_extra: f32) -> Option<HostHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO || !(max_t > 0.0) {
            return None;
        }
        let world = self.ray_world(from, dir, max_t);
        let wt = world.map_or(max_t, |h| h.t);
        let mut best = world.map(|h| HostHit {
            t: h.t,
            point: h.point,
            normal: h.normal,
            surface: h.surface,
            entity: match h.collider {
                nocturne_physics::ColliderRef::Body(b) => self.ents.idx_of_body(b).and_then(|i| self.ents.get(i)).map_or(EntityId::NONE, |e| EntityId(e.id)),
                _ => EntityId::NONE,
            },
            is_player: false,
        });
        if hit_player && self.player.alive {
            let a = self.cs.pos - Vec3::Y * self.ctrl.half_height;
            let b = self.cs.pos + Vec3::Y * self.ctrl.half_height;
            if let Some((t, n)) = ray_capsule(from, dir, a, b, crate::player::RADIUS + player_extra, wt) {
                best = Some(HostHit { t, point: from + dir * t, normal: n, surface: SurfaceKind::Machine, entity: EntityId::NONE, is_player: true });
            }
        }
        best
    }

    pub(crate) fn step_bolts(&mut self, dt: f32) {
        if self.bolts.is_empty() {
            return;
        }
        let mut bolts = std::mem::take(&mut self.bolts);
        let mut keep: Vec<Bolt> = Vec::with_capacity(bolts.len());
        for mut b in bolts.drain(..) {
            b.prev = b.pos;
            b.age += dt;
            let step = b.vel * dt;
            let len = step.length();
            let dir = if len > 1e-6 { step / len } else { Vec3::ZERO };
            let mut done = b.age > 8.0 || !finite3(b.pos);
            if len > 1e-6 {
                if let Some(h) = self.trace_host(b.pos, dir, len + 0.05, true, 0.12) {
                    done = true;
                    if h.is_player {
                        self.hurt_player(b.damage, b.prev, false);
                        self.ev.push(GameEvent::Impact { kind: ImpactKind::Plasma, pos: h.point, normal: h.normal, surface: SurfaceKind::Energy, target: EntityId::NONE, strength: 1.0 });
                    } else {
                        if h.entity != EntityId::NONE {
                            if let Some(idx) = self.ents.idx_of_id(h.entity.0) {
                                let handle = self.ents.get(idx).unwrap().body;
                                self.damage_body(handle, b.damage, false, h.point);
                                self.phys.apply_impulse(handle, dir * 6.0, Some(h.point));
                            }
                        }
                        self.ev.push(GameEvent::Impact { kind: ImpactKind::Plasma, pos: h.point, normal: h.normal, surface: h.surface, target: h.entity, strength: 1.0 });
                    }
                    b.pos = h.point;
                } else {
                    b.pos += step;
                }
            }
            if b.pos.x < self.lv.bounds_min.x || b.pos.x > self.lv.bounds_max.x || b.pos.z < self.lv.bounds_min.y || b.pos.z > self.lv.bounds_max.y {
                done = true;
            }
            if !done {
                keep.push(b);
            }
        }
        self.bolts = keep;
    }
}

impl EnemyHost for Core {
    fn player(&self) -> PlayerTarget {
        PlayerTarget {
            pos: self.cs.pos,
            eye: self.eye_pos(),
            vel: self.player.vel,
            alive: self.player.alive,
            crouched: self.player.crouched,
            visibility: self.player_visibility(),
        }
    }
    fn raycast(&self, from: Vec3, dir: Vec3, max_t: f32, hit_player: bool) -> Option<HostHit> {
        self.trace_host(from, dir, max_t, hit_player, 0.0)
    }
    fn line_clear(&self, from: Vec3, to: Vec3) -> bool {
        self.line_clear_pts(from, to)
    }
    fn ground_height(&self, x: f32, z: f32) -> f32 {
        self.ground_h(x, z)
    }
    fn ground_normal(&self, x: f32, z: f32) -> Vec3 {
        self.phys.heightfield().map_or(Vec3::Y, |h| h.normal_at(x, z))
    }
    fn ground_surface(&self, x: f32, z: f32) -> SurfaceKind {
        let top = self.ground_h(x, z) + 3.0;
        match self.phys.raycast(nocturne_core::Ray::new(Vec3::new(x, top, z), -Vec3::Y), 6.0, nocturne_physics::QueryFilter::statics_only()) {
            Some(h) => h.surface,
            None => SurfaceKind::Sand,
        }
    }
    fn find_path(&self, from: Vec3, to: Vec3, out: &mut Vec<Vec3>) -> bool {
        use nocturne_ai::nav::SearchStatus;
        let t = std::time::Instant::now();
        let key = ((to.x * 0.5).round() as i32, (to.z * 0.5).round() as i32);
        let cached_fail = self.path_fail.borrow().iter().any(|(k, until)| *k == key && *until > self.time);
        let pool = self.path_pool.get();
        let ok = if pool == 0 {
            // the machines used this tick's whole search budget: ask again next tick (not remembered as unreachable)
            out.clear();
            false
        } else if cached_fail || self.nav.reachable(from, to, 0.4) == Some(false) {
            // known (or recently found) unreachable: skip a whole-map flood, ~40 ms at 1M cells
            out.clear();
            false
        } else {
            let mut s = self.path_search.borrow_mut();
            s.begin(&self.nav, from, to, 0.4);
            // bounded search so one unlucky query cannot blow the tick budget; a failure is remembered for 2.5 s
            let budget = PATH_BUDGET.min(pool);
            let st = s.step(&self.nav, budget);
            self.path_pool.set(pool.saturating_sub(s.expanded.max(1)));
            match st {
                SearchStatus::Found => {
                    s.extract(&self.nav, out, true);
                    true
                }
                _ => {
                    out.clear();
                    let mut f = self.path_fail.borrow_mut();
                    f.retain(|(_, until)| *until > self.time);
                    if f.len() < 32 {
                        f.push((key, self.time + 2.5));
                    }
                    false
                }
            }
        };
        let ms = t.elapsed().as_secs_f32() * 1000.0;
        let (c, f, tot, worst) = self.nav_stats.get();
        self.nav_stats.set((c + 1, f + (!ok) as u32, tot + ms, worst.max(ms)));
        ok
    }
    fn nearest_walkable(&self, p: Vec3, max_radius: f32) -> Option<Vec3> {
        self.nav.nearest_walkable(p, max_radius)
    }
    fn walkable_line(&self, from: Vec3, to: Vec3) -> bool {
        self.nav.raycast_walkable(from, to)
    }
    fn patrol_points(&self) -> &[Vec3] {
        &self.lv.patrol
    }
    fn noises(&self) -> &[Noise] {
        &self.noises
    }
    fn time(&self) -> f32 {
        self.time
    }
    fn day_factor(&self) -> f32 {
        Core::day_factor(self)
    }

    fn fire_hitscan(&mut self, owner: EntityId, kind: TracerKind, from: Vec3, dir: Vec3, damage: f32) -> Vec3 {
        let dir = dir.normalize_or_zero();
        let hit = self.trace_host(from, dir, 250.0, true, 0.0);
        let impact_kind = match kind {
            TracerKind::Plasma => ImpactKind::Plasma,
            TracerKind::Pellet => ImpactKind::Pellet,
            _ => ImpactKind::Bullet,
        };
        let _ = owner;
        match hit {
            None => {
                let to = from + dir * 200.0;
                self.ev.push(GameEvent::Tracer { kind, from, to, hit: false });
                to
            }
            Some(h) => {
                self.ev.push(GameEvent::Tracer { kind, from, to: h.point, hit: true });
                if h.is_player {
                    self.hurt_player(damage, from, false);
                } else {
                    if h.entity != EntityId::NONE {
                        if let Some(idx) = self.ents.idx_of_id(h.entity.0) {
                            let handle = self.ents.get(idx).unwrap().body;
                            self.damage_body(handle, damage, false, h.point);
                            self.phys.apply_impulse(handle, dir * (damage * 0.5), Some(h.point));
                        }
                    }
                    self.ev.push(GameEvent::Impact { kind: impact_kind, pos: h.point, normal: h.normal, surface: h.surface, target: h.entity, strength: (damage / 8.0).clamp(0.2, 2.0) });
                }
                self.noise(from, 30.0, false);
                h.point
            }
        }
    }
    fn fire_projectile(&mut self, owner: EntityId, kind: ProjectileKind, pos: Vec3, vel: Vec3, damage: f32) {
        match kind {
            ProjectileKind::PlasmaBolt => {
                if self.bolts.len() >= 64 {
                    return;
                }
                let id = self.alloc_id();
                self.bolts.push(Bolt { id, owner, pos, prev: pos, vel, damage, age: 0.0 });
                self.ev.push(GameEvent::ProjectileFired { kind, id: EntityId(id), pos, vel });
                self.noise(pos, 25.0, false);
            }
            ProjectileKind::Grenade => {
                if let Some(id) = self.spawn_grenade(pos, vel, false) {
                    self.ev.push(GameEvent::ProjectileFired { kind, id: EntityId(id), pos, vel });
                }
            }
        }
    }
    fn damage_player(&mut self, amount: f32, from: Vec3) {
        self.hurt_player(amount, from, false);
    }
    fn explode(&mut self, owner: EntityId, pos: Vec3, radius: f32, strength: f32) {
        self.queue_explosion(pos, radius, strength, false, owner, 0.0);
    }
    fn spawn_debris(&mut self, model: Model, pos: Vec3, rot: Quat, linvel: Vec3, angvel: Vec3, half_extents: Vec3, mass: f32) {
        self.spawn_debris_ent(model, pos, rot, linvel, angvel, half_extents, mass, SurfaceKind::Machine);
    }
    fn emit(&mut self, ev: GameEvent) {
        self.ev.push(ev);
    }
}
