//! PhysicsWorld: storage, broadphase, persistent manifolds, islands/sleeping, the step pipeline.
//!
//! Step order: refit awake proxies -> pair candidates (swept fat-AABB queries) -> narrowphase on persistent
//! manifolds (wakes sleepers that get touched, then repeats for them) -> soft-step solver (solver.rs) ->
//! CCD clamp -> islands + sleep. Everything iterates in index / sorted-key order, so a run is bit-for-bit
//! reproducible on one machine.

use crate::body::*;
use crate::narrow::{self, ColShape, CP};
use crate::shape::Shape;
use crate::solver::{SolverConfig, SolverScratch};
use crate::terrain::Terrain;
use crate::tree::DynTree;
use glam::{Quat, Vec3};
use nocturne_core::{Aabb, Heightfield, Obb, SurfaceKind};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

pub(crate) const STATIC_FLAG: u32 = 0x4000_0000;
pub(crate) const TERRAIN_ID: u32 = 0x8000_0000;
const FAT_MARGIN: f32 = 0.1;

#[derive(Default, Clone, Copy)]
pub(crate) struct FxHasher(u64);
impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}
type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColliderRef {
    Terrain,
    Static(StaticHandle),
    Body(BodyHandle),
}

#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub collider: ColliderRef,
    pub surface: SurfaceKind,
    pub user: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct ContactEvent {
    pub a: ColliderRef,
    pub b: ColliderRef,
    pub point: Vec3,
    /// From a toward b.
    pub normal: Vec3,
    /// Total normal impulse applied this step (kg m/s).
    pub impulse: f32,
    /// Closing speed along the normal before the solve (m/s).
    pub rel_speed: f32,
    pub surface_a: SurfaceKind,
    pub surface_b: SurfaceKind,
}

#[derive(Clone, Copy, Debug)]
pub struct QueryFilter {
    pub mask: u32,
    pub exclude_body: Option<BodyHandle>,
    /// Statics and terrain.
    pub include_statics: bool,
    pub include_bodies: bool,
}
impl Default for QueryFilter {
    fn default() -> Self {
        Self { mask: u32::MAX, exclude_body: None, include_statics: true, include_bodies: true }
    }
}
impl QueryFilter {
    pub fn all() -> Self {
        Self::default()
    }
    pub fn statics_only() -> Self {
        Self { include_bodies: false, ..Self::default() }
    }
    pub fn bodies_only() -> Self {
        Self { include_statics: false, ..Self::default() }
    }
    pub fn excluding(mut self, b: BodyHandle) -> Self {
        self.exclude_body = Some(b);
        self
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicsStats {
    pub bodies: usize,
    pub awake: usize,
    pub sleeping: usize,
    pub statics: usize,
    pub manifolds: usize,
    /// Contact points handed to the solver last step.
    pub contacts: usize,
    pub islands: usize,
    pub sleeping_islands: usize,
    pub pairs: usize,
    pub step_ms: f32,
    pub collide_ms: f32,
    pub solve_ms: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct ContactEventConfig {
    pub min_begin_speed: f32,
    pub min_impact_speed: f32,
    pub cooldown_s: f32,
    pub max_queued: usize,
}
impl Default for ContactEventConfig {
    fn default() -> Self {
        Self { min_begin_speed: 0.4, min_impact_speed: 1.5, cooldown_s: 0.12, max_queued: 512 }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct MPoint {
    pub pos: Vec3,
    pub normal: Vec3,
    pub sep: f32,
    pub id: u32,
    pub jn: f32,
    pub jt: Vec3,
}

pub(crate) struct Manifold {
    pub alive: bool,
    pub a: u32,
    pub b: u32,
    pub n: usize,
    pub pts: [MPoint; 4],
    pub friction: f32,
    pub restitution: f32,
    pub last_frame: u32,
    pub touching: bool,
    pub last_event_frame: u32,
    pub roll_imp: Vec3,
}

pub(crate) struct BodySlot {
    pub gen: u32,
    pub body: Option<Body>,
}

pub(crate) struct StaticCol {
    pub obb: Obb,
    pub surface: SurfaceKind,
    pub user: u64,
    pub layer: u32,
    pub mask: u32,
    pub friction: f32,
    pub restitution: f32,
    pub proxy: i32,
}
pub(crate) struct StaticSlot {
    pub gen: u32,
    pub col: Option<StaticCol>,
}

pub struct PhysicsWorld {
    pub gravity: Vec3,
    pub config: SolverConfig,
    pub event_config: ContactEventConfig,
    /// Seconds a body must stay slow before its island may sleep.
    pub time_to_sleep: f32,
    pub sleep_linear: f32,
    pub(crate) slots: Vec<BodySlot>,
    free: Vec<u32>,
    pub(crate) statics: Vec<StaticSlot>,
    static_free: Vec<u32>,
    pub(crate) terrain: Option<Terrain>,
    pub(crate) tree_dyn: DynTree,
    pub(crate) tree_static: DynTree,
    pub(crate) manifolds: Vec<Manifold>,
    mfree: Vec<u32>,
    mmap: FxMap<u64, u32>,
    pub(crate) frame: u32,
    pub(crate) awake: Vec<u32>,
    cand: Vec<u64>,
    pub(crate) touched: Vec<u32>,
    pub(crate) events: Vec<ContactEvent>,
    islands: Vec<Vec<u32>>,
    island_free: Vec<u32>,
    pub(crate) scratch: SolverScratch,
    np_pts: Vec<CP>,
    np_samples: Vec<(Vec3, f32)>,
    uf: Vec<u32>,
    uf_min: Vec<f32>,
    uf_island: Vec<u32>,
    pub(crate) stats: PhysicsStats,
}

#[inline]
fn pair_key(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

impl PhysicsWorld {
    pub fn new(gravity: Vec3) -> Self {
        Self {
            gravity,
            config: SolverConfig::default(),
            event_config: ContactEventConfig::default(),
            time_to_sleep: 0.5,
            sleep_linear: 0.06,
            slots: Vec::new(),
            free: Vec::new(),
            statics: Vec::new(),
            static_free: Vec::new(),
            terrain: None,
            tree_dyn: DynTree::new(),
            tree_static: DynTree::new(),
            manifolds: Vec::new(),
            mfree: Vec::new(),
            mmap: FxMap::default(),
            frame: 0,
            awake: Vec::new(),
            cand: Vec::new(),
            touched: Vec::new(),
            events: Vec::new(),
            islands: Vec::new(),
            island_free: Vec::new(),
            scratch: SolverScratch::default(),
            np_pts: Vec::new(),
            np_samples: Vec::new(),
            uf: Vec::new(),
            uf_min: Vec::new(),
            uf_island: Vec::new(),
            stats: PhysicsStats::default(),
        }
    }

    // ------------------------------------------------------------------ static world
    pub fn set_heightfield(&mut self, hf: Heightfield, surface: SurfaceKind) {
        self.terrain = Some(Terrain::new(hf, surface));
        // manifolds against the old terrain are meaningless
        for i in 0..self.manifolds.len() {
            if self.manifolds[i].alive && self.manifolds[i].b == TERRAIN_ID {
                self.destroy_manifold(i as u32);
            }
        }
        self.wake_all();
    }

    pub fn add_static(&mut self, obb: Obb, surface: SurfaceKind, user: u64) -> StaticHandle {
        let (f, r) = surface.physical();
        self.add_static_with(obb, surface, user, f, r, LAYER_DEFAULT)
    }

    pub fn add_static_with(&mut self, obb: Obb, surface: SurfaceKind, user: u64, friction: f32, restitution: f32, layer: u32) -> StaticHandle {
        let aabb = obb.aabb();
        let col = StaticCol { obb, surface, user, layer, mask: u32::MAX, friction, restitution, proxy: -1 };
        let idx = if let Some(i) = self.static_free.pop() {
            i
        } else {
            self.statics.push(StaticSlot { gen: 0, col: None });
            self.statics.len() as u32 - 1
        };
        let proxy = self.tree_static.insert(aabb.expanded(0.02), idx);
        let slot = &mut self.statics[idx as usize];
        slot.col = Some(StaticCol { proxy, ..col });
        // wake anything resting nearby
        let mut hit = Vec::new();
        self.tree_dyn.query(&aabb.expanded(0.1), |j| {
            hit.push(j);
            true
        });
        for j in hit {
            self.wake_island(j);
        }
        StaticHandle(idx, self.statics[idx as usize].gen)
    }

    pub fn remove_static(&mut self, h: StaticHandle) {
        let Some(slot) = self.statics.get_mut(h.0 as usize) else { return };
        if slot.gen != h.1 || slot.col.is_none() {
            return;
        }
        let col = slot.col.take().unwrap();
        slot.gen = slot.gen.wrapping_add(1);
        self.static_free.push(h.0);
        self.tree_static.remove(col.proxy);
        let raw = h.0 | STATIC_FLAG;
        let mut to_wake = Vec::new();
        for i in 0..self.manifolds.len() {
            let m = &self.manifolds[i];
            if m.alive && m.b == raw {
                to_wake.push(m.a);
                self.destroy_manifold(i as u32);
            }
        }
        for a in to_wake {
            self.wake_island(a);
        }
    }

    pub fn static_obb(&self, h: StaticHandle) -> Option<Obb> {
        let s = self.statics.get(h.0 as usize)?;
        if s.gen != h.1 {
            return None;
        }
        s.col.as_ref().map(|c| c.obb)
    }

    pub fn heightfield(&self) -> Option<&Heightfield> {
        self.terrain.as_ref().map(|t| &t.hf)
    }

    // ------------------------------------------------------------------ bodies
    pub fn add_body(&mut self, mut desc: BodyDesc) -> BodyHandle {
        // never let garbage inputs poison the tree/solver
        if !crate::math::is_finite3(desc.pos) {
            desc.pos = Vec3::ZERO;
        }
        if !crate::math::is_finite3(desc.linvel) {
            desc.linvel = Vec3::ZERO;
        }
        if !crate::math::is_finite3(desc.angvel) {
            desc.angvel = Vec3::ZERO;
        }
        if !desc.rot.is_finite() || desc.rot.length_squared() < 1e-6 {
            desc.rot = Quat::IDENTITY;
        }
        let mut body = Body::from_desc(&desc);
        let fat = body.aabb().expanded(FAT_MARGIN);
        let idx = if let Some(i) = self.free.pop() {
            i
        } else {
            self.slots.push(BodySlot { gen: 0, body: None });
            self.slots.len() as u32 - 1
        };
        body.proxy = self.tree_dyn.insert(fat, idx);
        body.fat = fat;
        let slot = &mut self.slots[idx as usize];
        slot.body = Some(body);
        BodyHandle(idx, slot.gen)
    }

    pub fn remove_body(&mut self, h: BodyHandle) {
        if self.body(h).is_none() {
            return;
        }
        self.wake_island(h.0);
        let slot = &mut self.slots[h.0 as usize];
        let body = slot.body.take().unwrap();
        slot.gen = slot.gen.wrapping_add(1);
        self.free.push(h.0);
        self.tree_dyn.remove(body.proxy);
        let mut wake = Vec::new();
        for i in 0..self.manifolds.len() {
            let m = &self.manifolds[i];
            if m.alive && (m.a == h.0 || m.b == h.0) {
                let other = if m.a == h.0 { m.b } else { m.a };
                if other < STATIC_FLAG {
                    wake.push(other);
                }
                self.destroy_manifold(i as u32);
            }
        }
        for o in wake {
            self.wake_island(o);
        }
    }

    pub fn body(&self, h: BodyHandle) -> Option<&Body> {
        let s = self.slots.get(h.0 as usize)?;
        if s.gen != h.1 {
            return None;
        }
        s.body.as_ref()
    }

    /// Mutable access. Also wakes the body (and its island) since the caller may change its state.
    pub fn body_mut(&mut self, h: BodyHandle) -> Option<&mut Body> {
        self.body(h)?;
        self.wake_island(h.0);
        self.slots[h.0 as usize].body.as_mut()
    }

    pub fn bodies(&self) -> impl Iterator<Item = (BodyHandle, &Body)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.body.as_ref().map(|b| (BodyHandle(i as u32, s.gen), b)))
    }

    pub fn handle_of(&self, idx: u32) -> Option<BodyHandle> {
        let s = self.slots.get(idx as usize)?;
        s.body.as_ref().map(|_| BodyHandle(idx, s.gen))
    }

    pub fn wake(&mut self, h: BodyHandle) {
        if self.body(h).is_some() {
            self.wake_island(h.0);
        }
    }

    pub fn wake_all(&mut self) {
        for i in 0..self.slots.len() as u32 {
            self.wake_island(i);
        }
    }

    /// Wake a body and everything in its sleeping island. Fixed bodies never wake.
    pub(crate) fn wake_island(&mut self, idx: u32) {
        let Some(b) = self.slots.get_mut(idx as usize).and_then(|s| s.body.as_mut()) else { return };
        if b.fixed || !b.sleeping {
            b.sleep_time = 0.0;
            return;
        }
        let isl = b.sleep_island;
        if isl == u32::MAX {
            b.sleeping = false;
            b.sleep_time = 0.0;
            b.prev_pos = b.pos;
            b.prev_rot = b.rot;
            return;
        }
        let members = std::mem::take(&mut self.islands[isl as usize]);
        self.island_free.push(isl);
        for &m in &members {
            if let Some(b) = self.slots[m as usize].body.as_mut() {
                b.sleeping = false;
                b.sleep_time = 0.0;
                b.sleep_island = u32::MAX;
                b.prev_pos = b.pos;
                b.prev_rot = b.rot;
            }
        }
        let mut members = members;
        members.clear();
        self.islands[isl as usize] = members;
    }

    pub fn apply_impulse(&mut self, h: BodyHandle, impulse: Vec3, world_point: Option<Vec3>) {
        if self.body(h).is_none() {
            return;
        }
        self.wake_island(h.0);
        let b = self.slots[h.0 as usize].body.as_mut().unwrap();
        if b.fixed {
            return;
        }
        b.linvel += impulse * b.inv_mass;
        if let Some(p) = world_point {
            b.angvel += b.inv_inertia_world() * (p - b.pos).cross(impulse);
        }
    }

    /// Explosion-style impulse. Impulse magnitude = `strength * falloff` (kg m/s, so light bodies fly further),
    /// applied at the body's point closest to `center` so off-centre hits tumble. falloff = 1 - d/radius.
    pub fn apply_radial_impulse(&mut self, center: Vec3, radius: f32, strength: f32) -> Vec<(BodyHandle, f32)> {
        let mut hits: Vec<u32> = Vec::new();
        let q = Aabb::from_center_half(center, Vec3::splat(radius));
        self.tree_dyn.query(&q, |j| {
            hits.push(j);
            true
        });
        hits.sort_unstable();
        let mut out = Vec::new();
        for j in hits {
            let Some(b) = self.slots[j as usize].body.as_ref() else { continue };
            if b.fixed {
                continue;
            }
            let cp = closest_point_on_body(b, center);
            let d = (cp - center).length();
            if d >= radius {
                continue;
            }
            let falloff = 1.0 - d / radius;
            let dir = crate::math::safe_normalize(cp - center, crate::math::safe_normalize(b.pos - center, Vec3::Y));
            let h = BodyHandle(j, self.slots[j as usize].gen);
            self.apply_impulse(h, dir * (strength * falloff), Some(cp));
            out.push((h, falloff));
        }
        out
    }

    pub fn drain_contact_events(&mut self, out: &mut Vec<ContactEvent>) {
        out.append(&mut self.events);
    }

    /// Deepest current penetration (m, positive) over all contact points with real overlap; 0 if none.
    pub fn max_penetration(&self) -> f32 {
        let mut worst = 0.0f32;
        for m in &self.manifolds {
            if m.alive {
                for p in &m.pts[..m.n] {
                    worst = worst.max(-p.sep);
                }
            }
        }
        worst
    }

    pub fn stats(&self) -> PhysicsStats {
        let mut s = self.stats;
        s.bodies = 0;
        s.awake = 0;
        s.sleeping = 0;
        for sl in &self.slots {
            if let Some(b) = &sl.body {
                s.bodies += 1;
                if b.is_awake() {
                    s.awake += 1;
                } else if !b.fixed {
                    s.sleeping += 1;
                }
            }
        }
        s.statics = self.statics.iter().filter(|x| x.col.is_some()).count();
        s.manifolds = self.manifolds.iter().filter(|m| m.alive).count();
        s
    }

    pub(crate) fn collider_ref(&self, raw: u32) -> ColliderRef {
        if raw == TERRAIN_ID {
            ColliderRef::Terrain
        } else if raw & STATIC_FLAG != 0 {
            let i = raw & !STATIC_FLAG;
            ColliderRef::Static(StaticHandle(i, self.statics[i as usize].gen))
        } else {
            ColliderRef::Body(BodyHandle(raw, self.slots[raw as usize].gen))
        }
    }

    pub(crate) fn surface_of(&self, raw: u32) -> SurfaceKind {
        if raw == TERRAIN_ID {
            self.terrain.as_ref().map_or(SurfaceKind::Sand, |t| t.surface)
        } else if raw & STATIC_FLAG != 0 {
            self.statics[(raw & !STATIC_FLAG) as usize].col.as_ref().map_or(SurfaceKind::Sand, |c| c.surface)
        } else {
            self.slots[raw as usize].body.as_ref().map_or(SurfaceKind::Sand, |b| b.surface)
        }
    }

    // ------------------------------------------------------------------ manifolds
    fn destroy_manifold(&mut self, mi: u32) {
        let m = &mut self.manifolds[mi as usize];
        if !m.alive {
            return;
        }
        m.alive = false;
        let key = pair_key(m.a, m.b);
        self.mmap.remove(&key);
        self.mfree.push(mi);
    }

    fn get_or_create_manifold(&mut self, key: u64) -> u32 {
        if let Some(&i) = self.mmap.get(&key) {
            return i;
        }
        let m = Manifold {
            alive: true,
            a: (key >> 32) as u32,
            b: key as u32,
            n: 0,
            pts: [MPoint::default(); 4],
            friction: 0.5,
            restitution: 0.0,
            last_frame: u32::MAX,
            touching: false,
            last_event_frame: 0,
            roll_imp: Vec3::ZERO,
        };
        let i = if let Some(i) = self.mfree.pop() {
            self.manifolds[i as usize] = m;
            i
        } else {
            self.manifolds.push(m);
            self.manifolds.len() as u32 - 1
        };
        self.mmap.insert(key, i);
        i
    }

    fn col_shape(&self, raw: u32) -> Option<ColShape> {
        if raw & STATIC_FLAG != 0 {
            let c = self.statics[(raw & !STATIC_FLAG) as usize].col.as_ref()?;
            Some(ColShape { shape: Shape::Box { half: c.obb.half }, pos: c.obb.center, rot: c.obb.rot })
        } else {
            let b = self.slots[raw as usize].body.as_ref()?;
            Some(ColShape { shape: b.shape, pos: b.pos, rot: b.rot })
        }
    }

    fn coll_material(&self, raw: u32) -> (f32, f32) {
        if raw == TERRAIN_ID {
            self.terrain.as_ref().map_or((0.8, 0.0), |t| t.surface.physical())
        } else if raw & STATIC_FLAG != 0 {
            self.statics[(raw & !STATIC_FLAG) as usize].col.as_ref().map_or((0.5, 0.0), |c| (c.friction, c.restitution))
        } else {
            self.slots[raw as usize].body.as_ref().map_or((0.5, 0.0), |b| (b.friction, b.restitution))
        }
    }

    fn update_manifold(&mut self, mi: u32, dt: f32) {
        let (a_raw, b_raw) = (self.manifolds[mi as usize].a, self.manifolds[mi as usize].b);
        let Some(sa) = self.col_shape(a_raw) else {
            self.manifolds[mi as usize].n = 0;
            return;
        };
        let ba = self.slots[a_raw as usize].body.as_ref().unwrap();
        // relative speed -> speculative margin
        let mut vrel = ba.linvel.length() + ba.angvel.length() * ba.shape.bound_radius();
        if b_raw < STATIC_FLAG {
            let bb = self.slots[b_raw as usize].body.as_ref().unwrap();
            vrel += bb.linvel.length() + bb.angvel.length() * bb.shape.bound_radius();
        }
        let margin = (0.02 + vrel * dt * 1.2).min(2.0);
        let mut pts = std::mem::take(&mut self.np_pts);
        pts.clear();
        if b_raw == TERRAIN_ID {
            if let Some(t) = self.terrain.as_ref() {
                let bb = sa.shape.aabb(sa.pos, sa.rot);
                if t.max_height_in(bb.min, bb.max) + margin >= bb.min.y {
                    let mut samples = std::mem::take(&mut self.np_samples);
                    narrow::collide_terrain(&sa.shape, sa.pos, sa.rot, t, margin, &mut samples, &mut pts);
                    self.np_samples = samples;
                }
            }
        } else if let Some(sb) = self.col_shape(b_raw) {
            let ab = sa.shape.aabb(sa.pos, sa.rot).expanded(margin);
            let bb = sb.shape.aabb(sb.pos, sb.rot);
            if ab.overlaps(&bb) {
                narrow::collide(&sa, &sb, margin, &mut pts);
            }
        }
        let (fa, ra) = self.coll_material(a_raw);
        let (fb, rb) = self.coll_material(b_raw);
        let m = &mut self.manifolds[mi as usize];
        m.friction = (fa * fb).max(0.0).sqrt();
        m.restitution = ra.max(rb);
        let old = m.pts;
        let old_n = m.n;
        m.n = pts.len().min(4);
        for (k, p) in pts.iter().take(4).enumerate() {
            let mut np = MPoint { pos: p.pos, normal: p.normal, sep: p.sep, id: p.id, jn: 0.0, jt: Vec3::ZERO };
            for o in old.iter().take(old_n) {
                if o.id == p.id {
                    np.jn = o.jn;
                    np.jt = o.jt;
                    break;
                }
            }
            m.pts[k] = np;
        }
        if m.n == 0 {
            m.roll_imp = Vec3::ZERO;
        }
        self.np_pts = pts;
    }

    // ------------------------------------------------------------------ step
    pub fn step(&mut self, dt: f32) {
        if !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        // Wall-clock is read ONLY to fill `stats().step_ms`; it never feeds back into the simulation.
        let t0 = std::time::Instant::now();
        self.frame = self.frame.wrapping_add(1);
        self.awake.clear();
        for (i, s) in self.slots.iter().enumerate() {
            if let Some(b) = &s.body {
                if b.is_awake() {
                    self.awake.push(i as u32);
                }
            }
        }
        self.touched.clear();
        self.stats.pairs = 0;
        self.stats.contacts = 0;
        if self.awake.is_empty() {
            self.stats.islands = 0;
            self.stats.step_ms = t0.elapsed().as_secs_f32() * 1000.0;
            self.stats.collide_ms = 0.0;
            self.stats.solve_ms = 0.0;
            return;
        }
        for k in 0..self.awake.len() {
            let i = self.awake[k] as usize;
            let b = self.slots[i].body.as_mut().unwrap();
            b.prev_pos = b.pos;
            b.prev_rot = b.rot;
        }
        self.update_proxies(dt);

        let mut frontier = self.awake.clone();
        loop {
            self.gen_candidates(&frontier, dt);
            self.process_candidates(dt);
            let newly = self.wake_touched();
            if newly.is_empty() {
                break;
            }
            self.awake.extend_from_slice(&newly);
            self.update_proxies_list(&newly, dt);
            frontier = newly;
        }
        self.awake.sort_unstable();
        self.remove_stale();
        let t1 = std::time::Instant::now();
        self.solve(dt);
        let t2 = std::time::Instant::now();
        self.ccd_pass();
        self.update_sleep(dt);
        self.stats.collide_ms = (t1 - t0).as_secs_f32() * 1000.0;
        self.stats.solve_ms = (t2 - t1).as_secs_f32() * 1000.0;
        self.stats.step_ms = t0.elapsed().as_secs_f32() * 1000.0;
    }

    fn update_proxies(&mut self, dt: f32) {
        let list = std::mem::take(&mut self.awake);
        self.update_proxies_list(&list, dt);
        self.awake = list;
    }

    fn update_proxies_list(&mut self, list: &[u32], dt: f32) {
        for &i in list {
            let b = self.slots[i as usize].body.as_mut().unwrap();
            let tight = b.shape.aabb(b.pos, b.rot);
            if b.fat.min.cmple(tight.min).all() && tight.max.cmple(b.fat.max).all() {
                continue;
            }
            let ext = b.linvel * (dt * 2.0);
            let mut fat = tight.expanded(FAT_MARGIN);
            fat.min += ext.min(Vec3::ZERO);
            fat.max += ext.max(Vec3::ZERO);
            b.fat = fat;
            self.tree_dyn.move_proxy(b.proxy, fat);
        }
    }

    fn gen_candidates(&mut self, frontier: &[u32], dt: f32) {
        let mut cand = std::mem::take(&mut self.cand);
        cand.clear();
        for &i in frontier {
            let b = self.slots[i as usize].body.as_ref().unwrap();
            let tight = b.shape.aabb(b.pos, b.rot);
            let mut swept = tight;
            let d = b.linvel * dt;
            swept.min += d.min(Vec3::ZERO);
            swept.max += d.max(Vec3::ZERO);
            let swept = swept.expanded(0.03 + b.angvel.length() * b.shape.bound_radius() * dt);
            let slots = &self.slots;
            self.tree_dyn.query(&swept, |j| {
                if j != i {
                    if let Some(o) = slots[j as usize].body.as_ref() {
                        if (b.mask & o.layer) != 0 && (o.mask & b.layer) != 0 {
                            let (lo, hi) = if i < j { (i, j) } else { (j, i) };
                            cand.push(pair_key(lo, hi));
                        }
                    }
                }
                true
            });
            let statics = &self.statics;
            self.tree_static.query(&swept, |s| {
                if let Some(c) = statics[s as usize].col.as_ref() {
                    if (b.mask & c.layer) != 0 && (c.mask & b.layer) != 0 {
                        cand.push(pair_key(i, s | STATIC_FLAG));
                    }
                }
                true
            });
            if let Some(t) = self.terrain.as_ref() {
                if t.max_height_in(swept.min, swept.max) + 0.03 >= swept.min.y && (b.mask & 1) != 0 {
                    cand.push(pair_key(i, TERRAIN_ID));
                }
            }
        }
        cand.sort_unstable();
        cand.dedup();
        self.cand = cand;
    }

    fn process_candidates(&mut self, dt: f32) {
        let cand = std::mem::take(&mut self.cand);
        self.stats.pairs += cand.len();
        for &key in &cand {
            let mi = self.get_or_create_manifold(key);
            if self.manifolds[mi as usize].last_frame == self.frame {
                continue;
            }
            self.manifolds[mi as usize].last_frame = self.frame;
            self.touched.push(mi);
            self.update_manifold(mi, dt);
        }
        self.cand = cand;
    }

    /// Wake sleeping dynamic bodies that an awake body now has contact points with. Returns newly-awake bodies.
    fn wake_touched(&mut self) -> Vec<u32> {
        let mut newly = Vec::new();
        for k in 0..self.touched.len() {
            let m = &self.manifolds[self.touched[k] as usize];
            if m.n == 0 {
                continue;
            }
            let (a, b) = (m.a, m.b);
            for raw in [a, b] {
                if raw < STATIC_FLAG {
                    let bd = self.slots[raw as usize].body.as_ref().unwrap();
                    if bd.sleeping && !bd.fixed {
                        // wake whole island, collect members
                        let isl = bd.sleep_island;
                        if isl == u32::MAX {
                            newly.push(raw);
                        } else {
                            newly.extend_from_slice(&self.islands[isl as usize]);
                        }
                        self.wake_island(raw);
                    }
                }
            }
        }
        newly.sort_unstable();
        newly.dedup();
        newly
    }

    fn remove_stale(&mut self) {
        for i in 0..self.manifolds.len() {
            let m = &self.manifolds[i];
            if !m.alive || m.last_frame == self.frame {
                continue;
            }
            let awake = |raw: u32| raw < STATIC_FLAG && self.slots[raw as usize].body.as_ref().map_or(false, |b| b.is_awake());
            if awake(m.a) || awake(m.b) {
                self.destroy_manifold(i as u32);
            }
        }
    }

    fn ccd_pass(&mut self) {
        for k in 0..self.awake.len() {
            let i = self.awake[k] as usize;
            let b = self.slots[i].body.as_ref().unwrap();
            if !b.ccd {
                continue;
            }
            let delta = b.pos - b.prev_pos;
            let dist = delta.length();
            let r = b.shape.inner_radius();
            if dist <= 0.5 * r {
                continue;
            }
            let dir = delta / dist;
            let hit = self.cast_static_world(b.prev_pos, b.prev_pos, r, dir, dist, b.mask);
            if let Some(h) = hit {
                if h.t < dist - 1e-4 {
                    let b = self.slots[i].body.as_mut().unwrap();
                    b.pos = b.prev_pos + dir * h.t.max(0.0);
                }
            }
        }
    }

    fn update_sleep(&mut self, dt: f32) {
        let n = self.awake.len();
        // sleep timers
        for k in 0..n {
            let i = self.awake[k] as usize;
            let b = self.slots[i].body.as_mut().unwrap();
            let speed = b.linvel.length().max(b.angvel.length() * b.shape.bound_radius() * 0.7);
            if speed < self.sleep_linear && b.can_sleep {
                b.sleep_time += dt;
            } else {
                b.sleep_time = 0.0;
            }
        }
        // union-find over awake bodies via manifolds
        self.uf.clear();
        self.uf.extend(0..n as u32);
        let sidx = &self.scratch.sidx;
        for &mi in &self.touched {
            let m = &self.manifolds[mi as usize];
            if m.n == 0 || m.a >= STATIC_FLAG || m.b >= STATIC_FLAG {
                continue;
            }
            let (sa, sb) = (sidx[m.a as usize], sidx[m.b as usize]);
            if sa == 0 || sb == 0 {
                continue;
            }
            let (ra, rb) = (find(&mut self.uf, sa - 1), find(&mut self.uf, sb - 1));
            if ra != rb {
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                self.uf[hi as usize] = lo;
            }
        }
        self.uf_min.clear();
        self.uf_min.resize(n, f32::INFINITY);
        for k in 0..n {
            let r = find(&mut self.uf, k as u32) as usize;
            let t = self.slots[self.awake[k] as usize].body.as_ref().unwrap().sleep_time;
            if t < self.uf_min[r] {
                self.uf_min[r] = t;
            }
        }
        self.uf_island.clear();
        self.uf_island.resize(n, u32::MAX);
        let mut islands = 0;
        let mut sleeping_now = 0;
        for k in 0..n {
            let r = find(&mut self.uf, k as u32) as usize;
            if r == k {
                islands += 1;
            }
            if self.uf_min[r] < self.time_to_sleep {
                continue;
            }
            if self.uf_island[r] == u32::MAX {
                let id = if let Some(i) = self.island_free.pop() {
                    i
                } else {
                    self.islands.push(Vec::new());
                    self.islands.len() as u32 - 1
                };
                self.uf_island[r] = id;
                sleeping_now += 1;
            }
            let id = self.uf_island[r];
            let bi = self.awake[k];
            self.islands[id as usize].push(bi);
            let b = self.slots[bi as usize].body.as_mut().unwrap();
            b.sleeping = true;
            b.sleep_island = id;
            b.linvel = Vec3::ZERO;
            b.angvel = Vec3::ZERO;
            b.prev_pos = b.pos;
            b.prev_rot = b.rot;
        }
        self.stats.islands = islands;
        self.stats.sleeping_islands = sleeping_now;
    }
}

fn find(uf: &mut [u32], mut x: u32) -> u32 {
    while uf[x as usize] != x {
        uf[x as usize] = uf[uf[x as usize] as usize];
        x = uf[x as usize];
    }
    x
}

pub(crate) fn closest_point_on_body(b: &Body, p: Vec3) -> Vec3 {
    match b.shape {
        Shape::Sphere { radius } => {
            let d = p - b.pos;
            let l = d.length();
            if l <= radius {
                p
            } else {
                b.pos + d * (radius / l)
            }
        }
        Shape::Capsule { radius, half_height } => {
            let ax = b.rot * Vec3::Y * half_height;
            let (_, q) = crate::geom::closest_on_segment(p, b.pos - ax, b.pos + ax);
            let d = p - q;
            let l = d.length();
            if l <= radius {
                p
            } else {
                q + d * (radius / l)
            }
        }
        Shape::Box { half } => {
            let inv = b.rot.inverse();
            let q = inv * (p - b.pos);
            let (d, cl, _) = crate::geom::box_closest(q, half);
            if d <= 0.0 {
                p
            } else {
                b.pos + b.rot * cl
            }
        }
    }
}

