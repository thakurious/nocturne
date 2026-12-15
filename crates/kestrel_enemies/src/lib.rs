//! kestrel_enemies: the range's machines (Wasp drone, Tick walker, Sentry turret) on top of nocturne_ai.
//! OWNER (wave 3): machines agent. The machines see and act on the world only through
//! `kestrel_proto::EnemyHost` (docs/WAVE3.md section 3): pure CPU, deterministic
//! (`nocturne_core::Rng` only, no wall clock, no `HashMap` iteration order), no physics crate of our own.
//!
//! Architecture: each machine kind (`wasp`, `tick`, `sentry`) is an explicit state machine built on
//! `nocturne_ai::{nav, perception, steering}` rather than `nocturne_ai::bt`'s generic `Node<C>` runtime — that
//! runtime requires its context type `C` to be `'static` (leaf closures are `'static`), which does not
//! fit a context that borrows `&mut dyn EnemyHost` fresh every tick; WAVE3.md explicitly allows "an
//! equivalent clear state structure", so each machine keeps a small `enum State` plus timers instead.
//! See `docs/guide-notes/wave3-machines.md` for the full account and `parts.rs`/`geom.rs`/`perceive.rs`
//! for the shared plumbing (part/socket lookup, two-bone IK, springs, perception wiring).

mod geom;
mod parts;
mod perceive;
mod sentry;
mod tick;
mod wasp;

use kestrel_proto::{BeamView, EnemyHost, EnemyKind, EnemyRayHit, EnemyVolume, EntityId, EntityView, GameEvent, LightView, Vec3};
use nocturne_core::Rng;
use nocturne_procgen::types::PartLibrary;
use parts::PartTables;

pub struct EnemySystem {
    parts: PartTables,
    rng: Rng,
    passive: bool,
    next_serial: u32,
    wasps: Vec<wasp::Wasp>,
    ticks: Vec<tick::Tick>,
    sentries: Vec<sentry::Sentry>,
}

impl EnemySystem {
    pub fn new(parts: &PartLibrary, seed: u64) -> Self {
        Self { parts: PartTables::build(parts), rng: Rng::new(seed), passive: false, next_serial: 0, wasps: Vec::new(), ticks: Vec::new(), sentries: Vec::new() }
    }

    fn alloc_id(&mut self) -> EntityId {
        let id = EntityId(kestrel_proto::ENEMY_ID_BASE + self.next_serial);
        self.next_serial = self.next_serial.wrapping_add(1);
        id
    }

    /// Spawn a machine near `pos` (snapped to valid ground / hover height). Raises `GameEvent::EnemySpawned`.
    pub fn spawn(&mut self, host: &mut dyn EnemyHost, kind: EnemyKind, pos: Vec3) -> EntityId {
        let id = self.alloc_id();
        let ground = host.ground_height(pos.x, pos.z);
        match kind {
            EnemyKind::Wasp => {
                let p = Vec3::new(pos.x, ground + self.parts.drone_hover_height, pos.z);
                self.wasps.push(wasp::Wasp::new(id, p, self.rng.next_u64()));
                host.emit(GameEvent::EnemySpawned { kind, id, pos: p });
            }
            EnemyKind::Tick => {
                let p = Vec3::new(pos.x, ground + self.parts.body_height, pos.z);
                self.ticks.push(tick::Tick::new(id, p, &self.parts, self.rng.next_u64()));
                host.emit(GameEvent::EnemySpawned { kind, id, pos: p });
            }
            EnemyKind::Sentry => {
                let p = Vec3::new(pos.x, ground, pos.z);
                let yaw = self.rng.range(-std::f32::consts::PI, std::f32::consts::PI);
                self.sentries.push(sentry::Sentry::new(id, p, yaw, self.rng.next_u64()));
                host.emit(GameEvent::EnemySpawned { kind, id, pos: p });
            }
        }
        id
    }

    pub fn remove(&mut self, id: EntityId) {
        self.wasps.retain(|w| w.id != id);
        self.ticks.retain(|t| t.id != id);
        self.sentries.retain(|s| s.id != id);
    }

    pub fn clear(&mut self) {
        self.wasps.clear();
        self.ticks.clear();
        self.sentries.clear();
    }

    pub fn set_passive(&mut self, passive: bool) {
        self.passive = passive;
    }

    /// Advance every machine by `dt` (the sim's scaled tick). Order: Wasps, then Ticks, then Sentries
    /// (fixed, so results are deterministic regardless of spawn order within a kind); a second pass then
    /// delivers this tick's alert "chirps" to every other machine (`Perceiver::hear`, `NoiseKind::Voice`),
    /// so a machine that just spotted the player makes nearby machines suspicious next tick.
    pub fn tick(&mut self, host: &mut dyn EnemyHost, dt: f32) {
        let wasp_positions: Vec<Vec3> = self.wasps.iter().map(|w| w.pos).collect();
        let tick_positions: Vec<Vec3> = self.ticks.iter().map(|t| t.pos).collect();

        let mut pings: Vec<Vec3> = Vec::new();
        for i in 0..self.wasps.len() {
            let neighbours: Vec<Vec3> = wasp_positions.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| *p).collect();
            if let Some(p) = self.wasps[i].tick(host, self.passive, &neighbours, dt) {
                pings.push(p);
            }
        }
        for i in 0..self.ticks.len() {
            let neighbours: Vec<Vec3> = tick_positions.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| *p).collect();
            if let Some(p) = self.ticks[i].tick(host, &self.parts, self.passive, &neighbours, dt) {
                pings.push(p);
            }
        }
        for s in self.sentries.iter_mut() {
            if let Some(p) = s.tick(host, &self.parts, self.passive, dt) {
                pings.push(p);
            }
        }

        if !self.passive && !pings.is_empty() {
            self.broadcast_alerts(&pings);
        }

        self.resolve_deaths(host);
    }

    fn broadcast_alerts(&mut self, pings: &[Vec3]) {
        const ALERT_RADIUS: f32 = 22.0;
        for ping in pings {
            for w in self.wasps.iter_mut() {
                let pos = w.pos;
                if (pos - *ping).length() > 1e-3 {
                    alert_chirp(w.perceiver_mut(), pos, *ping, ALERT_RADIUS);
                }
            }
            for t in self.ticks.iter_mut() {
                let pos = t.pos;
                if (pos - *ping).length() > 1e-3 {
                    alert_chirp(t.perceiver_mut(), pos, *ping, ALERT_RADIUS);
                }
            }
            for s in self.sentries.iter_mut() {
                let pos = s.pos;
                if (pos - *ping).length() > 1e-3 {
                    alert_chirp(s.perceiver_mut(), pos, *ping, ALERT_RADIUS);
                }
            }
        }
    }

    fn resolve_deaths(&mut self, host: &mut dyn EnemyHost) {
        let mut dead_w = Vec::new();
        for (i, w) in self.wasps.iter().enumerate() {
            if w.health <= 0.0 {
                dead_w.push(i);
            }
        }
        for &i in dead_w.iter().rev() {
            let mut w = self.wasps.remove(i);
            w.die(host, &self.parts);
        }
        let mut dead_t = Vec::new();
        for (i, t) in self.ticks.iter().enumerate() {
            if t.health <= 0.0 {
                dead_t.push(i);
            }
        }
        for &i in dead_t.iter().rev() {
            let mut t = self.ticks.remove(i);
            t.die(host, &self.parts);
        }
        let mut dead_s = Vec::new();
        for (i, s) in self.sentries.iter().enumerate() {
            if s.health <= 0.0 {
                dead_s.push(i);
            }
        }
        for &i in dead_s.iter().rev() {
            let mut s = self.sentries.remove(i);
            s.die(host, &self.parts);
        }
    }

    /// Nearest machine hit by the ray, against each live machine's weak-spot/body hit volumes.
    pub fn raycast(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<EnemyRayHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO {
            return None;
        }
        let mut best: Option<EnemyRayHit> = None;
        let mut consider = |id: EntityId, kind: EnemyKind, hit: Option<(f32, Vec3, Vec3)>, weak: bool| {
            if let Some((t, point, normal)) = hit {
                if best.map_or(true, |b| t < b.t) {
                    best = Some(EnemyRayHit { id, kind, t, point, normal, weak_spot: weak });
                }
            }
        };
        for w in &self.wasps {
            for (shape, weak) in wasp_volumes(&self.parts, w) {
                consider(w.id, EnemyKind::Wasp, geom::ray_sphere(from, dir, max_t, shape), weak);
            }
        }
        for t in &self.ticks {
            for (shape, weak) in tick_volumes(t) {
                consider(t.id, EnemyKind::Tick, geom::ray_sphere(from, dir, max_t, shape), weak);
            }
        }
        for s in &self.sentries {
            for (shape, weak) in sentry_volumes(&self.parts, s) {
                consider(s.id, EnemyKind::Sentry, geom::ray_sphere(from, dir, max_t, shape), weak);
            }
        }
        best
    }

    /// Hit volumes of every live machine (cleared and refilled), for the sim's own broad queries
    /// (thrown props, explosions, the Gauntlet shockwave).
    pub fn volumes(&self, out: &mut Vec<EnemyVolume>) {
        out.clear();
        for w in &self.wasps {
            out.push(EnemyVolume { id: w.id, kind: EnemyKind::Wasp, center: w.pos, radius: 0.65, vel: (w.pos - w.prev_pos) / nocturne_core::SIM_DT });
        }
        for t in &self.ticks {
            out.push(EnemyVolume { id: t.id, kind: EnemyKind::Tick, center: t.pos + Vec3::Y * 0.3, radius: 0.75, vel: (t.pos - t.prev_pos) / nocturne_core::SIM_DT });
        }
        for s in &self.sentries {
            out.push(EnemyVolume { id: s.id, kind: EnemyKind::Sentry, center: s.pos + Vec3::Y * 0.8, radius: 0.9, vel: Vec3::ZERO });
        }
    }

    /// Apply damage and a knock-back impulse (kg m/s) at `point`. Returns true if this killed the machine
    /// (the next `tick()`/explicit call resolves debris; see `resolve_deaths`). Any weak-spot multiplier
    /// is the sim's own responsibility (`EnemyRayHit::weak_spot`'s doc comment): this just subtracts.
    pub fn damage(&mut self, host: &mut dyn EnemyHost, id: EntityId, amount: f32, impulse: Vec3, point: Vec3) -> bool {
        let _ = point;
        // `amount` 0 is a stagger (the Gauntlet shockwave): the impulse applies, but nothing was hurt, so no event.
        if let Some(i) = self.wasps.iter().position(|w| w.id == id) {
            let w = &mut self.wasps[i];
            w.health = (w.health - amount).max(0.0);
            w.apply_hit(impulse);
            if amount > 0.0 {
                host.emit(GameEvent::EnemyHurt { kind: EnemyKind::Wasp, id, pos: w.pos, amount });
            }
            if w.health <= 0.0 {
                self.wasps.remove(i).die(host, &self.parts);
                return true;
            }
            return false;
        }
        if let Some(i) = self.ticks.iter().position(|t| t.id == id) {
            let t = &mut self.ticks[i];
            t.health = (t.health - amount).max(0.0);
            t.apply_hit(impulse);
            if amount > 0.0 {
                host.emit(GameEvent::EnemyHurt { kind: EnemyKind::Tick, id, pos: t.pos, amount });
            }
            if t.health <= 0.0 {
                self.ticks.remove(i).die(host, &self.parts);
                return true;
            }
            return false;
        }
        if let Some(i) = self.sentries.iter().position(|s| s.id == id) {
            let s = &mut self.sentries[i];
            s.health = (s.health - amount).max(0.0);
            s.apply_hit(impulse);
            if amount > 0.0 {
                host.emit(GameEvent::EnemyHurt { kind: EnemyKind::Sentry, id, pos: s.pos, amount });
            }
            if s.health <= 0.0 {
                self.sentries.remove(i).die(host, &self.parts);
                return true;
            }
            return false;
        }
        false
    }

    pub fn health_fraction(&self, id: EntityId) -> Option<f32> {
        if let Some(w) = self.wasps.iter().find(|w| w.id == id) {
            return Some(w.health_fraction());
        }
        if let Some(t) = self.ticks.iter().find(|t| t.id == id) {
            return Some(t.health_fraction());
        }
        if let Some(s) = self.sentries.iter().find(|s| s.id == id) {
            return Some(s.health_fraction());
        }
        None
    }

    pub fn alive_count(&self) -> u32 {
        (self.wasps.len() + self.ticks.len() + self.sentries.len()) as u32
    }

    /// Append this tick's drawable parts, lights and beams.
    pub fn views(&self, entities: &mut Vec<EntityView>, lights: &mut Vec<LightView>, beams: &mut Vec<BeamView>) {
        for w in &self.wasps {
            w.views(&self.parts, entities, lights);
        }
        for t in &self.ticks {
            t.views(&self.parts, entities);
        }
        let _ = beams;
    }

    /// Variant of `views` that can also draw the Sentry's laser, which needs a host raycast to find
    /// where the beam ends. `kestrel_sim` should call this one; `views` above omits Sentries' beams only
    /// when no host is available (kept for exact facade-signature compatibility, see final report).
    pub fn views_with_host(&self, host: &dyn EnemyHost, entities: &mut Vec<EntityView>, lights: &mut Vec<LightView>, beams: &mut Vec<BeamView>) {
        for w in &self.wasps {
            w.views(&self.parts, entities, lights);
        }
        for t in &self.ticks {
            t.views(&self.parts, entities);
        }
        for s in &self.sentries {
            s.views(&self.parts, entities, beams, lights, host);
        }
    }
}

/// `ev.time` is not read by `Perceiver::hear` for its awareness/decay math (it uses its own internal
/// clock, advanced by `tick(dt)`); the field exists only for the caller-visible `Heard` it returns, so
/// 0.0 here is harmless.
fn alert_chirp(perceiver: &mut nocturne_ai::perception::Perceiver, listener: Vec3, source: Vec3, radius: f32) {
    let ev = nocturne_ai::perception::NoiseEvent { pos: source, loudness: radius, kind: nocturne_ai::perception::NoiseKind::Voice, time: 0.0 };
    perceiver.hear(listener, &ev, None, None);
}

fn wasp_volumes(parts: &PartTables, w: &wasp::Wasp) -> [(geom::RaySphere, bool); 2] {
    let eye = geom::compose(nocturne_core::Transform::from_pos_rot(w.pos, w.rot), parts.drone.socket("eye"));
    [(geom::RaySphere { center: w.pos, radius: 0.5 }, false), (geom::RaySphere { center: eye.pos, radius: 0.1 }, true)]
}

fn tick_volumes(t: &tick::Tick) -> [(geom::RaySphere, bool); 2] {
    [
        (geom::RaySphere { center: t.pos, radius: 0.55 }, false),
        (geom::RaySphere { center: t.pos + t.rot * Vec3::new(0.0, 0.1, 0.62), radius: 0.22 }, true), // abdomen / power cell
    ]
}

fn sentry_volumes(parts: &PartTables, s: &sentry::Sentry) -> [(geom::RaySphere, bool); 3] {
    let yaw_root = nocturne_core::Transform::from_pos_rot(s.pos, nocturne_core::Quat::from_rotation_y(s.yaw_now()));
    let pitch = geom::compose(yaw_root, parts.turret.socket("pitch_pivot"));
    [
        (geom::RaySphere { center: s.pos + Vec3::Y * 0.55, radius: 0.5 }, false),
        (geom::RaySphere { center: pitch.pos, radius: 0.35 }, false),
        (geom::RaySphere { center: pitch.pos + pitch.rot * Vec3::new(0.0, 0.1, -0.2), radius: 0.12 }, true), // sensor
    ]
}
