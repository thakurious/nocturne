//! PhysicsWorld: public engine-facing physics API backed by a private `rapier3d` simulation.

use crate::body::*;
use crate::joint::{
    angular_motor_target_angles, AngularLimits, AngularPdMotor, JointDesc, JointHandle, JointMotor,
    JointRecord, JointSlot,
};
use crate::shape::{CompoundHandle, HullHandle, Shape, ShapeData, TriMeshHandle};
use crate::terrain::Terrain;
use glam::{Quat, Vec3};
use nocturne_core::{Aabb, Heightfield, Obb, SurfaceKind};
use rapier3d::prelude as rp;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

pub(crate) const STATIC_FLAG: u32 = 0x4000_0000;
pub(crate) const TERRAIN_ID: u32 = 0x8000_0000;

// ---------------------------------------------------------------------------------------------------
// Conversions between glam and Rapier math (private to this crate).

#[inline]
pub(crate) fn rv(v: Vec3) -> rp::Vector {
    rp::Vector::new(v.x, v.y, v.z)
}
#[inline]
pub(crate) fn gv(v: rp::Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}
#[inline]
pub(crate) fn rq(q: Quat) -> rp::Rotation {
    rp::Rotation::from_xyzw(q.x, q.y, q.z, q.w)
}
#[inline]
pub(crate) fn gq(q: &rp::Rotation) -> Quat {
    Quat::from_xyzw(q.x, q.y, q.z, q.w)
}
#[inline]
pub(crate) fn rpose(pos: Vec3, rot: Quat) -> rp::Pose {
    rp::Pose::from_parts(rv(pos), rq(rot))
}
#[inline]
pub(crate) fn groups(layer: u32, mask: u32) -> rp::InteractionGroups {
    rp::InteractionGroups::new(rp::Group::from_bits_truncate(layer), rp::Group::from_bits_truncate(mask), rp::InteractionTestMode::And)
}

#[inline]
fn safe_rot(r: Quat) -> Quat {
    if r.is_finite() && r.length_squared() > 1e-6 {
        r.normalize()
    } else {
        Quat::IDENTITY
    }
}
#[inline]
fn finite_or_zero(v: Vec3) -> Vec3 {
    if crate::math::is_finite3(v) {
        v
    } else {
        Vec3::ZERO
    }
}

// ---------------------------------------------------------------------------------------------------
// Public API data types (unchanged signatures).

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

/// Legacy tuning knobs kept for API compatibility; mapped onto Rapier's solver parameters.
#[derive(Clone, Copy, Debug)]
pub struct SolverConfig {
    pub substeps: u32,
    pub contact_hertz: f32,
    pub contact_damping_ratio: f32,
    /// Max speed at which penetration is pushed out (m/s).
    pub push_velocity: f32,
    /// Allowed penetration before the soft bias engages (m).
    pub slop: f32,
    pub restitution_threshold: f32,
    pub max_linear_speed: f32,
    pub max_angular_speed: f32,
    /// Rolling resistance coefficient (torque arm = coefficient * radius).
    pub rolling_resistance: f32,
}
impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            substeps: 4,
            contact_hertz: 30.0,
            contact_damping_ratio: 10.0,
            push_velocity: 3.0,
            slop: 0.003,
            restitution_threshold: 1.0,
            max_linear_speed: 200.0,
            max_angular_speed: 60.0,
            rolling_resistance: 0.05,
        }
    }
}

// ---------------------------------------------------------------------------------------------------
// Private storage.

#[derive(Clone)]
pub(crate) struct ShapeEntry {
    pub gen: u32,
    pub shape: rp::SharedShape,
    pub local_min: Vec3,
    pub local_max: Vec3,
    pub volume: f32,
}

impl ShapeEntry {
    fn new(shape: rp::SharedShape, gen: u32) -> Self {
        let aabb = shape.compute_aabb(&rp::Pose::IDENTITY);
        let local_min = Vec3::new(aabb.mins.x, aabb.mins.y, aabb.mins.z);
        let local_max = Vec3::new(aabb.maxs.x, aabb.maxs.y, aabb.maxs.z);
        let (local_min, local_max) = if crate::math::is_finite3(local_min) && crate::math::is_finite3(local_max) {
            (local_min, local_max)
        } else {
            (Vec3::splat(-0.5), Vec3::splat(0.5))
        };
        let volume = shape.mass_properties(1.0).mass().max(0.0);
        Self { gen, shape, local_min, local_max, volume }
    }
}

pub(crate) struct ShapeTable {
    entries: Vec<ShapeEntry>,
}

impl ShapeTable {
    fn new() -> Self {
        Self { entries: Vec::new() }
    }
    fn get(&self, idx: u32, gen: u32) -> Option<&ShapeEntry> {
        let e = self.entries.get(idx as usize)?;
        if e.gen == gen {
            Some(e)
        } else {
            None
        }
    }
    fn push(&mut self, shape: rp::SharedShape) -> Option<(u32, u32)> {
        let idx = u32::try_from(self.entries.len()).ok()?;
        let gen = 0;
        self.entries.push(ShapeEntry::new(shape, gen));
        Some((idx, gen))
    }
}

pub(crate) struct BodySlot {
    pub gen: u32,
    pub body: Option<Body>,
    pub rp_body: Option<rp::RigidBodyHandle>,
    pub rp_collider: Option<rp::ColliderHandle>,
    pub dirty: Cell<bool>,
}

impl BodySlot {
    fn empty(gen: u32) -> Self {
        Self { gen, body: None, rp_body: None, rp_collider: None, dirty: Cell::new(false) }
    }
}

pub(crate) struct StaticCol {
    pub shape: Shape,
    pub pos: Vec3,
    pub rot: Quat,
    pub obb: Option<Obb>,
    pub surface: SurfaceKind,
    pub user: u64,
    pub layer: u32,
    pub rp_collider: rp::ColliderHandle,
}

pub(crate) struct StaticSlot {
    pub gen: u32,
    pub col: Option<StaticCol>,
}

pub(crate) struct ResolvedShape {
    pub shape: rp::SharedShape,
    pub local_min: Vec3,
    pub local_max: Vec3,
    pub volume: f32,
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
    terrain_col: Option<rp::ColliderHandle>,
    pub(crate) events: Vec<ContactEvent>,
    pub(crate) stats: PhysicsStats,
    hulls: ShapeTable,
    trimeshes: ShapeTable,
    compounds: ShapeTable,
    joints: Vec<JointSlot>,
    joint_free: Vec<u32>,
    rw: RefCell<rp::PhysicsWorld>,
    query_dirty: Cell<bool>,
    dirty_any: Cell<bool>,
    frame: u32,
    prev_vels: Vec<(Vec3, Vec3, Vec3)>,
    prev_touching: HashSet<u64>,
    last_event_frame: HashMap<u64, u32>,
    applied_sleep_linear: Cell<f32>,
    applied_time_to_sleep: Cell<f32>,
}

impl PhysicsWorld {
    pub fn new(gravity: Vec3) -> Self {
        let mut rw = rp::PhysicsWorld::default();
        rw.gravity = rv(finite_or_zero(gravity));
        {
            let ip = &mut rw.integration_parameters;
            ip.contact_softness = rp::SpringCoefficients::new(30.0, 10.0);
            ip.static_contact_softness = rp::SpringCoefficients::new(60.0, 10.0);
            ip.num_solver_iterations = 8;
            ip.normalized_max_corrective_velocity = 3.0;
            ip.normalized_allowed_linear_error = 0.003;
            ip.normalized_prediction_distance = 0.20;
            ip.max_ccd_substeps = 4;
            ip.contact_clustering = true;
            ip.contact_recycling = true;
            ip.warmstart_joints = true;
            ip.normalized_max_linear_velocity = 200.0;
        }
        Self {
            gravity,
            config: SolverConfig::default(),
            event_config: ContactEventConfig::default(),
            time_to_sleep: 0.35,
            sleep_linear: 0.12,
            slots: Vec::new(),
            free: Vec::new(),
            statics: Vec::new(),
            static_free: Vec::new(),
            terrain: None,
            terrain_col: None,
            events: Vec::new(),
            stats: PhysicsStats::default(),
            hulls: ShapeTable::new(),
            trimeshes: ShapeTable::new(),
            compounds: ShapeTable::new(),
            joints: Vec::new(),
            joint_free: Vec::new(),
            rw: RefCell::new(rw),
            query_dirty: Cell::new(false),
            dirty_any: Cell::new(false),
            frame: 0,
            prev_vels: Vec::new(),
            prev_touching: HashSet::new(),
            last_event_frame: HashMap::new(),
            applied_sleep_linear: Cell::new(0.12),
            applied_time_to_sleep: Cell::new(0.35),
        }
    }

    // ------------------------------------------------------------------ raw ids / shape resolution

    fn shape_data(shape: Shape) -> ShapeData {
        shape.data()
    }

    fn primitive_shape(shape: ShapeData) -> Option<ResolvedShape> {
        match shape {
            ShapeData::Box { half } => {
                let h = half.abs().max(Vec3::splat(1e-4));
                Some(ResolvedShape {
                    shape: rp::SharedShape::cuboid(h.x, h.y, h.z),
                    local_min: -h,
                    local_max: h,
                    volume: 8.0 * h.x * h.y * h.z,
                })
            }
            ShapeData::Sphere { radius } => {
                let r = radius.abs().max(1e-4);
                Some(ResolvedShape {
                    shape: rp::SharedShape::ball(r),
                    local_min: Vec3::splat(-r),
                    local_max: Vec3::splat(r),
                    volume: 4.0 / 3.0 * std::f32::consts::PI * r * r * r,
                })
            }
            ShapeData::Capsule { radius, half_height } => {
                let r = radius.abs().max(1e-4);
                let hh = half_height.abs();
                Some(ResolvedShape {
                    shape: rp::SharedShape::capsule_y(hh, r),
                    local_min: Vec3::new(-r, -hh - r, -r),
                    local_max: Vec3::new(r, hh + r, r),
                    volume: std::f32::consts::PI * r * r * 2.0 * hh
                        + 4.0 / 3.0 * std::f32::consts::PI * r * r * r,
                })
            }
            _ => None,
        }
    }

    fn resolve_shape(&self, shape: Shape) -> Option<ResolvedShape> {
        let data = Self::shape_data(shape);
        if let Some(p) = Self::primitive_shape(data) {
            return Some(p);
        }
        let entry = match data {
            ShapeData::ConvexHull(h) => self.hulls.get(h.0, h.1),
            ShapeData::TriMesh(h) => self.trimeshes.get(h.0, h.1),
            ShapeData::Compound(h) => self.compounds.get(h.0, h.1),
            _ => None,
        }?;
        Some(ResolvedShape {
            shape: entry.shape.clone(),
            local_min: entry.local_min,
            local_max: entry.local_max,
            volume: entry.volume,
        })
    }

    pub(crate) fn shape_entry(&self, shape: Shape) -> Option<&ShapeEntry> {
        match Self::shape_data(shape) {
            ShapeData::ConvexHull(h) => self.hulls.get(h.0, h.1),
            ShapeData::TriMesh(h) => self.trimeshes.get(h.0, h.1),
            ShapeData::Compound(h) => self.compounds.get(h.0, h.1),
            _ => None,
        }
    }

    pub(crate) fn raw_info(&self, raw: u32) -> Option<(ColliderRef, SurfaceKind, u64)> {
        if raw == TERRAIN_ID {
            let t = self.terrain.as_ref()?;
            return Some((ColliderRef::Terrain, t.surface, 0));
        }
        if raw & STATIC_FLAG != 0 {
            let i = (raw & !STATIC_FLAG) as usize;
            let s = self.statics.get(i)?;
            let c = s.col.as_ref()?;
            return Some((ColliderRef::Static(StaticHandle(i as u32, s.gen)), c.surface, c.user));
        }
        let s = self.slots.get(raw as usize)?;
        let b = s.body.as_ref()?;
        Some((ColliderRef::Body(BodyHandle(raw, s.gen)), b.surface, b.user))
    }

    // ------------------------------------------------------------------ static world

    pub fn set_heightfield(&mut self, hf: Heightfield, surface: SurfaceKind) {
        // Remove the old terrain collider (if any).
        let old = self.terrain_col.take();
        {
            let rw = self.rw.get_mut();
            if let Some(h) = old {
                let _ = rw.remove_collider(h);
            }
        }
        self.terrain = None;
        let valid = hf.nx >= 2 && hf.nz >= 2 && hf.heights.len() >= hf.nx * hf.nz;
        if valid {
            let terrain = Terrain::new(hf, surface);
            let nx = terrain.hf.nx;
            let nz = terrain.hf.nz;
            // Parry's heightfield matrix is column-major: column = x, row = z.
            let mut data = Vec::with_capacity(nx * nz);
            for j in 0..nx {
                for i in 0..nz {
                    let h = terrain.hf.heights[i * nx + j];
                    data.push(if h.is_finite() { h } else { 0.0 });
                }
            }
            let arr = rp::Array2::new(nz, nx, data);
            let sx = (nx as f32 - 1.0) * terrain.hf.cell;
            let sz = (nz as f32 - 1.0) * terrain.hf.cell;
            let shape = rp::SharedShape::heightfield(arr, rv(Vec3::new(sx.max(1e-4), 1.0, sz.max(1e-4))));
            let center = Vec3::new(
                terrain.hf.origin.x + sx * 0.5,
                terrain.hf.origin.y,
                terrain.hf.origin.z + sz * 0.5,
            );
            let (f, r) = surface.physical();
            let builder = rp::ColliderBuilder::new(shape)
                .position(rpose(center, Quat::IDENTITY))
                .friction(f)
                .restitution(r)
                .friction_combine_rule(rp::CoefficientCombineRule::Average)
                .restitution_combine_rule(rp::CoefficientCombineRule::Max)
                .collision_groups(groups(LAYER_DEFAULT, u32::MAX))
                .user_data(TERRAIN_ID as u128);
            let handle = self.rw.get_mut().insert_collider(builder, None);
            self.terrain_col = Some(handle);
            self.terrain = Some(terrain);
        }
        self.query_dirty.set(true);
        self.wake_all();
    }

    pub fn add_static(&mut self, obb: Obb, surface: SurfaceKind, user: u64) -> StaticHandle {
        let (f, r) = surface.physical();
        self.add_static_with(obb, surface, user, f, r, LAYER_DEFAULT)
    }

    pub fn add_static_with(
        &mut self,
        obb: Obb,
        surface: SurfaceKind,
        user: u64,
        friction: f32,
        restitution: f32,
        layer: u32,
    ) -> StaticHandle {
        let center = finite_or_zero(obb.center);
        let half = if crate::math::is_finite3(obb.half) {
            obb.half.abs().max(Vec3::splat(1e-4))
        } else {
            Vec3::splat(0.5)
        };
        let rot = safe_rot(obb.rot);
        let obb = Obb::new(center, half, rot);
        let shape = Shape::Box { half };
        let idx = self.alloc_static_slot();
        let raw = STATIC_FLAG | idx;
        let builder = rp::ColliderBuilder::cuboid(half.x, half.y, half.z)
            .position(rpose(center, rot))
            .friction(if friction.is_finite() { friction.max(0.0) } else { 0.5 })
            .restitution(if restitution.is_finite() { restitution.max(0.0) } else { 0.0 })
            .friction_combine_rule(rp::CoefficientCombineRule::Average)
            .restitution_combine_rule(rp::CoefficientCombineRule::Max)
            .collision_groups(groups(layer, u32::MAX))
            .user_data(raw as u128);
        let rp_collider = self.rw.get_mut().insert_collider(builder, None);
        let col = StaticCol {
            shape,
            pos: center,
            rot,
            obb: Some(obb),
            surface,
            user,
            layer,
            rp_collider,
        };
        self.statics[idx as usize].col = Some(col);
        self.query_dirty.set(true);
        self.wake_bodies_near_aabb(obb.aabb().expanded(0.1));
        StaticHandle(idx, self.statics[idx as usize].gen)
    }

    /// Add a fixed collider of any supported shape (primitive, hull, trimesh or compound).
    pub fn add_static_shape(
        &mut self,
        shape: Shape,
        pos: Vec3,
        rot: Quat,
        surface: SurfaceKind,
        user: u64,
    ) -> StaticHandle {
        let pos = finite_or_zero(pos);
        let rot = safe_rot(rot);
        let resolved = self.resolve_shape(shape).or_else(|| Self::primitive_shape(ShapeData::Sphere { radius: 0.5 }));
        let (rl_shape, rl_min, rl_max) = match resolved {
            Some(r) => (r.shape, r.local_min, r.local_max),
            None => (rp::SharedShape::ball(0.5), Vec3::splat(-0.5), Vec3::splat(0.5)),
        };
        let (f, r) = surface.physical();
        let idx = self.alloc_static_slot();
        let raw = STATIC_FLAG | idx;
        let builder = rp::ColliderBuilder::new(rl_shape)
            .position(rpose(pos, rot))
            .friction(f)
            .restitution(r)
            .friction_combine_rule(rp::CoefficientCombineRule::Average)
            .restitution_combine_rule(rp::CoefficientCombineRule::Max)
            .collision_groups(groups(LAYER_DEFAULT, u32::MAX))
            .user_data(raw as u128);
        let rp_collider = self.rw.get_mut().insert_collider(builder, None);
        self.statics[idx as usize].col = Some(StaticCol {
            shape,
            pos,
            rot,
            obb: None,
            surface,
            user,
            layer: LAYER_DEFAULT,
            rp_collider,
        });
        self.query_dirty.set(true);
        let c = (rl_min + rl_max) * 0.5;
        let half = (rl_max - rl_min) * 0.5;
        let m = glam::Mat3::from_quat(rot);
        let e = m.x_axis.abs() * half.x + m.y_axis.abs() * half.y + m.z_axis.abs() * half.z;
        let center = pos + rot * c;
        self.wake_bodies_near_aabb(Aabb { min: center - e, max: center + e }.expanded(0.1));
        StaticHandle(idx, self.statics[idx as usize].gen)
    }

    fn alloc_static_slot(&mut self) -> u32 {
        if let Some(i) = self.static_free.pop() {
            i
        } else {
            self.statics.push(StaticSlot { gen: 0, col: None });
            self.statics.len() as u32 - 1
        }
    }

    pub fn remove_static(&mut self, h: StaticHandle) {
        let Some(slot) = self.statics.get(h.0 as usize) else { return };
        if slot.gen != h.1 || slot.col.is_none() {
            return;
        }
        let raw = STATIC_FLAG | h.0;
        // Wake any dynamic bodies resting against this collider before removing it.
        let collider = slot.col.as_ref().unwrap().rp_collider;
        let mut wake_raw: Vec<u32> = Vec::new();
        {
            let rw = self.rw.get_mut();
            for pair in rw.contact_pairs() {
                if pair.collider1 == collider || pair.collider2 == collider {
                    let other = if pair.collider1 == collider { pair.collider2 } else { pair.collider1 };
                    if let Some(c) = rw.colliders.get(other) {
                        let r = c.user_data as u32;
                        if r < STATIC_FLAG {
                            wake_raw.push(r);
                        }
                    }
                }
            }
            let _ = rw.remove_collider(collider);
        }
        let _ = raw;
        let slot = &mut self.statics[h.0 as usize];
        slot.col = None;
        slot.gen = slot.gen.wrapping_add(1);
        self.static_free.push(h.0);
        for r in wake_raw {
            self.wake_body_raw(r);
        }
        self.query_dirty.set(true);
    }

    pub fn static_obb(&self, h: StaticHandle) -> Option<Obb> {
        let s = self.statics.get(h.0 as usize)?;
        if s.gen != h.1 {
            return None;
        }
        s.col.as_ref().and_then(|c| c.obb)
    }

    pub fn heightfield(&self) -> Option<&Heightfield> {
        self.terrain.as_ref().map(|t| &t.hf)
    }

    // ------------------------------------------------------------------ shape builders

    pub fn add_convex_hull(&mut self, points: &[Vec3]) -> Option<HullHandle> {
        if points.len() < 4 || !points.iter().all(|p| crate::math::is_finite3(*p)) {
            return None;
        }
        let pts: Vec<rp::Vector> = points.iter().map(|p| rv(*p)).collect();
        let shape = rp::SharedShape::convex_hull(&pts)?;
        let entry = ShapeEntry::new(shape.clone(), 0);
        if !entry.volume.is_finite() || entry.volume <= 1e-10 {
            return None;
        }
        let (idx, gen) = self.hulls.push(shape)?;
        Some(HullHandle(idx, gen))
    }

    pub fn add_trimesh(&mut self, verts: &[Vec3], tris: &[[u32; 3]]) -> Option<TriMeshHandle> {
        if verts.len() < 3 || tris.is_empty() || !verts.iter().all(|v| crate::math::is_finite3(*v)) {
            return None;
        }
        let n = verts.len() as u32;
        let mut good: Vec<[u32; 3]> = Vec::with_capacity(tris.len());
        for t in tris {
            if t[0] >= n || t[1] >= n || t[2] >= n {
                return None;
            }
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                continue;
            }
            let a = verts[t[0] as usize];
            let b = verts[t[1] as usize];
            let c = verts[t[2] as usize];
            if (b - a).cross(c - a).length_squared() <= 1e-16 {
                continue;
            }
            good.push(*t);
        }
        if good.is_empty() {
            return None;
        }
        let na: Vec<rp::Vector> = verts.iter().map(|v| rv(*v)).collect();
        let shape = rp::SharedShape::trimesh(na, good).ok()?;
        let entry = ShapeEntry::new(shape.clone(), 0);
        if !entry.volume.is_finite() {
            return None;
        }
        let (idx, gen) = self.trimeshes.push(shape)?;
        Some(TriMeshHandle(idx, gen))
    }

    pub fn add_compound(&mut self, parts: &[(Vec3, Quat, Shape)]) -> Option<CompoundHandle> {
        if parts.is_empty() {
            return None;
        }
        let mut children: Vec<(rp::Pose, rp::SharedShape)> = Vec::with_capacity(parts.len());
        for (p, r, s) in parts {
            if !crate::math::is_finite3(*p) || !r.is_finite() {
                return None;
            }
            let resolved = self.resolve_shape(*s)?;
            children.push((rpose(*p, safe_rot(*r)), resolved.shape));
        }
        let shape = rp::SharedShape::compound(children);
        let entry = ShapeEntry::new(shape.clone(), 0);
        if !entry.local_min.is_finite() || !entry.local_max.is_finite() || !entry.volume.is_finite() {
            return None;
        }
        let (idx, gen) = self.compounds.push(shape)?;
        Some(CompoundHandle(idx, gen))
    }

    // ------------------------------------------------------------------ bodies

    pub fn add_body(&mut self, mut desc: BodyDesc) -> BodyHandle {
        // Never let garbage inputs poison the world.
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
        } else {
            desc.rot = desc.rot.normalize();
        }
        let resolved = self.resolve_shape(desc.shape).unwrap_or_else(|| {
            desc.shape = Shape::Sphere { radius: 0.5 };
            Self::primitive_shape(ShapeData::Sphere { radius: 0.5 }).unwrap()
        });
        let mut body = Body::from_desc(&desc);
        body.set_local_bounds(resolved.local_min, resolved.local_max);
        let vol = match desc.shape.data() {
            ShapeData::Box { .. } | ShapeData::Sphere { .. } | ShapeData::Capsule { .. } => {
                desc.shape.volume().max(1e-9)
            }
            _ => resolved.volume.max(1e-9),
        };
        if !desc.fixed {
            let m = desc.mass.unwrap_or(desc.density * vol).max(1e-4);
            body.mass = m;
            body.inv_mass = 1.0 / m;
            let i = desc.shape.inertia_diag(m);
            body.inv_inertia_local = Vec3::new(
                1.0 / i.x.max(1e-9),
                1.0 / i.y.max(1e-9),
                1.0 / i.z.max(1e-9),
            );
        }
        let idx = if let Some(i) = self.free.pop() {
            i
        } else {
            self.slots.push(BodySlot::empty(0));
            self.slots.len() as u32 - 1
        };
        let raw = idx;
        let collider_mass = if desc.fixed { 0.0 } else { body.mass.max(1e-4) };
        let rb_builder = if desc.fixed {
            rp::RigidBodyBuilder::fixed()
        } else {
            rp::RigidBodyBuilder::dynamic()
        }
        .pose(rpose(desc.pos, desc.rot))
        .linvel(rv(desc.linvel))
        .angvel(rv(desc.angvel))
        .gravity_scale(if desc.gravity_scale.is_finite() { desc.gravity_scale } else { 1.0 })
        .linear_damping(desc.linear_damping.max(0.0))
        .angular_damping(desc.angular_damping.max(0.0))
        .can_sleep(desc.can_sleep)
        .ccd_enabled(desc.ccd)
        .user_data(raw as u128);
        let collider_builder = rp::ColliderBuilder::new(resolved.shape)
            .friction(if desc.friction.is_finite() { desc.friction.max(0.0) } else { 0.5 })
            .restitution(if desc.restitution.is_finite() { desc.restitution.max(0.0) } else { 0.0 })
            .friction_combine_rule(rp::CoefficientCombineRule::Average)
            .restitution_combine_rule(rp::CoefficientCombineRule::Max)
            .collision_groups(groups(desc.layer, desc.mask))
            .user_data(raw as u128)
            .mass(if desc.fixed { 1.0 } else { collider_mass });
        let (rbh, ch) = {
            let rw = self.rw.get_mut();
            let (rbh, ch) = rw.insert(rb_builder, collider_builder);
            {
                let rb = &mut rw.bodies[rbh];
                let act = rb.activation_mut();
                if desc.can_sleep && !desc.fixed {
                    act.normalized_linear_threshold = self.sleep_linear;
                    act.angular_threshold = 0.5;
                    act.time_until_sleep = self.time_to_sleep;
                } else {
                    act.normalized_linear_threshold = -1.0;
                }
                if !desc.fixed && !desc.shape.is_handle_shape() {
                    // keep mirror mass/inertia; Rapier computes the same from the collider mass
                } else if !desc.fixed {
                    let inv = rb.mass_properties().local_mprops.inv_principal_inertia;
                    body.inv_inertia_local = Vec3::new(inv.x, inv.y, inv.z);
                }
            }
            (rbh, ch)
        };
        let slot = &mut self.slots[idx as usize];
        slot.body = Some(body);
        slot.rp_body = Some(rbh);
        slot.rp_collider = Some(ch);
        slot.dirty.set(false);
        self.query_dirty.set(true);
        BodyHandle(idx, slot.gen)
    }

    pub fn remove_body(&mut self, h: BodyHandle) {
        let Some(slot) = self.slots.get(h.0 as usize) else { return };
        if slot.gen != h.1 || slot.body.is_none() {
            return;
        }
        // Remove joints attached to this body.
        let mut joint_handles: Vec<JointHandle> = Vec::new();
        for (i, js) in self.joints.iter().enumerate() {
            if let Some(j) = &js.joint {
                if j.body_a.0 == h.0 || j.body_b.0 == h.0 {
                    joint_handles.push(JointHandle(i as u32, js.gen));
                }
            }
        }
        let rbh = slot.rp_body;
        for jh in joint_handles {
            let _ = self.remove_joint(jh);
        }
        let other_raws: Vec<u32> = {
            let rw = self.rw.get_mut();
            let mut out = Vec::new();
            if let Some(rbh) = rbh {
                if let Some(rb) = rw.bodies.get(rbh) {
                    let colliders: Vec<_> = rb.colliders().to_vec();
                    for pair in rw.contact_pairs() {
                        if colliders.contains(&pair.collider1) || colliders.contains(&pair.collider2) {
                            let h1 = pair.collider1;
                            let h2 = pair.collider2;
                            let other = if colliders.contains(&h1) { h2 } else { h1 };
                            if let Some(c) = rw.colliders.get(other) {
                                let r = c.user_data as u32;
                                if r < STATIC_FLAG {
                                    out.push(r);
                                }
                            }
                        }
                    }
                }
                let _ = rw.remove_body(rbh);
            }
            out
        };
        for r in other_raws {
            self.wake_body_raw(r);
        }
        let slot = &mut self.slots[h.0 as usize];
        slot.body = None;
        slot.rp_body = None;
        slot.rp_collider = None;
        slot.dirty.set(false);
        slot.gen = slot.gen.wrapping_add(1);
        self.free.push(h.0);
        self.query_dirty.set(true);
    }

    pub fn body(&self, h: BodyHandle) -> Option<&Body> {
        let s = self.slots.get(h.0 as usize)?;
        if s.gen != h.1 {
            return None;
        }
        s.body.as_ref()
    }

    /// Mutable access. Also wakes the body since the caller may change its state.
    pub fn body_mut(&mut self, h: BodyHandle) -> Option<&mut Body> {
        let s = self.slots.get(h.0 as usize)?;
        if s.gen != h.1 || s.body.is_none() {
            return None;
        }
        let is_fixed = s.body.as_ref().unwrap().fixed;
        self.slots[h.0 as usize].dirty.set(true);
        self.dirty_any.set(true);
        self.query_dirty.set(true);
        if !is_fixed {
            if let Some(b) = self.slots[h.0 as usize].body.as_mut() {
                b.sleeping = false;
            }
            if let Some(rbh) = self.slots[h.0 as usize].rp_body {
                let rw = self.rw.get_mut();
                if let Some(rb) = rw.bodies.get_mut(rbh) {
                    rb.wake_up(true);
                }
            }
        }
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
            self.wake_body_raw(h.0);
        }
    }

    pub fn wake_all(&mut self) {
        let n = self.slots.len() as u32;
        for i in 0..n {
            self.wake_body_raw(i);
        }
    }

    fn wake_body_raw(&mut self, idx: u32) {
        let Some(slot) = self.slots.get_mut(idx as usize) else { return };
        let Some(b) = slot.body.as_mut() else { return };
        if b.fixed {
            return;
        }
        b.sleeping = false;
        b.prev_pos = b.pos;
        b.prev_rot = b.rot;
        let Some(rbh) = slot.rp_body else { return };
        let rw = self.rw.get_mut();
        if let Some(rb) = rw.bodies.get_mut(rbh) {
            rb.wake_up(true);
        }
    }

    fn wake_bodies_near_aabb(&mut self, aabb: Aabb) {
        let mut to_wake = Vec::new();
        for (i, s) in self.slots.iter().enumerate() {
            if let Some(b) = &s.body {
                if b.fixed || !b.sleeping {
                    continue;
                }
                let bb = b.aabb();
                if aabb.overlaps(&bb) {
                    to_wake.push(i as u32);
                }
            }
        }
        for i in to_wake {
            self.wake_body_raw(i);
        }
    }

    pub fn apply_impulse(&mut self, h: BodyHandle, impulse: Vec3, world_point: Option<Vec3>) {
        if self.body(h).is_none() {
            return;
        }
        if !crate::math::is_finite3(impulse) || world_point.map_or(false, |p| !crate::math::is_finite3(p)) {
            return;
        }
        self.wake_body_raw(h.0);
        let idx = h.0 as usize;
        let fixed = self.slots[idx].body.as_ref().map_or(true, |b| b.fixed);
        if fixed {
            return;
        }
        let b = self.slots[idx].body.as_mut().unwrap();
        b.linvel += impulse * b.inv_mass;
        if let Some(p) = world_point {
            b.angvel += b.inv_inertia_world() * (p - b.pos).cross(impulse);
        }
        self.slots[idx].dirty.set(true);
        self.dirty_any.set(true);
    }

    /// Apply an impulse at a specific world-space point on a dynamic body.
    /// Returns `true` when the impulse was applied, `false` for stale/fixed
    /// handles or non-finite inputs.
    pub fn apply_impulse_at_point(&mut self, handle: BodyHandle, impulse: Vec3, world_point: Vec3) -> bool {
        let Some(b) = self.body(handle) else { return false };
        if b.fixed || !crate::math::is_finite3(impulse) || !crate::math::is_finite3(world_point) {
            return false;
        }
        self.apply_impulse(handle, impulse, Some(world_point));
        true
    }

    /// Explosion-style impulse. Impulse magnitude = `strength * falloff` (kg m/s, so light bodies fly further),
    /// applied at the body's point closest to `center` so off-centre hits tumble. falloff = 1 - d/radius.
    pub fn apply_radial_impulse(&mut self, center: Vec3, radius: f32, strength: f32) -> Vec<(BodyHandle, f32)> {
        if !crate::math::is_finite3(center) || !(radius > 0.0) || !radius.is_finite() || !strength.is_finite() {
            return Vec::new();
        }
        let mut hits: Vec<(u32, Vec3, f32)> = Vec::new();
        for (i, s) in self.slots.iter().enumerate() {
            let Some(b) = &s.body else { continue };
            if b.fixed {
                continue;
            }
            let cp = closest_point_on_body(b, center);
            let d = (cp - center).length();
            if d >= radius {
                continue;
            }
            hits.push((i as u32, cp, d));
        }
        hits.sort_unstable_by_key(|h| h.0);
        let mut out = Vec::new();
        for (raw, cp, d) in hits {
            let Some(s) = self.slots.get(raw as usize) else { continue };
            let Some(b) = &s.body else { continue };
            let falloff = 1.0 - d / radius;
            let dir = crate::math::safe_normalize(
                cp - center,
                crate::math::safe_normalize(b.pos - center, Vec3::Y),
            );
            let h = BodyHandle(raw, s.gen);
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
        let rw = self.rw.borrow();
        let mut worst = 0.0f32;
        for pair in rw.narrow_phase.contact_pairs() {
            for m in pair.manifolds() {
                for p in &m.points {
                    if p.dist < 0.0 {
                        worst = worst.max(-p.dist);
                    }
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
        s
    }

    // ------------------------------------------------------------------ joints

    pub fn add_joint(&mut self, desc: JointDesc) -> Option<JointHandle> {
        let is_spherical_motor = matches!(desc, JointDesc::SphericalMotor { .. });
        let (ha, hb, aa, ab) = match desc {
            JointDesc::Spherical { body_a, body_b, anchor_a, anchor_b } => (body_a, body_b, anchor_a, anchor_b),
            JointDesc::SphericalMotor { body_a, body_b, anchor_a, anchor_b, .. } => (body_a, body_b, anchor_a, anchor_b),
            JointDesc::Revolute { body_a, body_b, anchor_a, anchor_b, .. } => (body_a, body_b, anchor_a, anchor_b),
            JointDesc::Prismatic { body_a, body_b, anchor_a, anchor_b, .. } => (body_a, body_b, anchor_a, anchor_b),
            JointDesc::Spring { body_a, body_b, anchor_a, anchor_b, .. } => (body_a, body_b, anchor_a, anchor_b),
        };
        if !crate::math::is_finite3(aa) || !crate::math::is_finite3(ab) {
            return None;
        }
        let ra = self.body(ha)?.rot;
        let rb = self.body(hb)?.rot;
        let rpa = *self.slots.get(ha.0 as usize)?.rp_body.as_ref()?;
        let rpb = *self.slots.get(hb.0 as usize)?.rp_body.as_ref()?;
        if rpa == rpb {
            return None;
        }
        let generic: rp::GenericJoint = match desc {
            JointDesc::Spherical { anchor_a, anchor_b, .. } => rp::SphericalJointBuilder::new()
                .contacts_enabled(false)
                .local_anchor1(rv(anchor_a))
                .local_anchor2(rv(anchor_b))
                .build()
                .into(),
            JointDesc::SphericalMotor { anchor_a, anchor_b, motor, limits, .. } => {
                build_spherical_motor_builder(anchor_a, anchor_b, motor, limits)?.build().into()
            }
            JointDesc::Revolute { anchor_a, anchor_b, axis, limits, motor, .. } => {
                if !crate::math::is_finite3(axis) || axis.length_squared() <= 1e-12 {
                    return None;
                }
                let axis_w = axis.normalize();
                let la1 = ra.inverse() * axis_w;
                let la2 = rb.inverse() * axis_w;
                let mut b = rp::GenericJointBuilder::new(rp::JointAxesMask::LOCKED_REVOLUTE_AXES)
                    .contacts_enabled(false)
                    .local_anchor1(rv(anchor_a))
                    .local_anchor2(rv(anchor_b))
                    .local_axis1(rv(la1))
                    .local_axis2(rv(la2));
                if let Some((lo, hi)) = limits {
                    if !lo.is_finite() || !hi.is_finite() || lo > hi {
                        return None;
                    }
                    b = b.limits(rp::JointAxis::AngX, [lo, hi]);
                }
                if let Some(m) = motor {
                    b = apply_motor(b, rp::JointAxis::AngX, m)?;
                }
                b.build()
            }
            JointDesc::Prismatic { anchor_a, anchor_b, axis, limits, motor, .. } => {
                if !crate::math::is_finite3(axis) || axis.length_squared() <= 1e-12 {
                    return None;
                }
                let axis_w = axis.normalize();
                let la1 = ra.inverse() * axis_w;
                let la2 = rb.inverse() * axis_w;
                let mut b = rp::GenericJointBuilder::new(rp::JointAxesMask::LOCKED_PRISMATIC_AXES)
                    .contacts_enabled(false)
                    .local_anchor1(rv(anchor_a))
                    .local_anchor2(rv(anchor_b))
                    .local_axis1(rv(la1))
                    .local_axis2(rv(la2));
                if let Some((lo, hi)) = limits {
                    if !lo.is_finite() || !hi.is_finite() || lo > hi {
                        return None;
                    }
                    b = b.limits(rp::JointAxis::LinX, [lo, hi]);
                }
                if let Some(m) = motor {
                    b = apply_motor(b, rp::JointAxis::LinX, m)?;
                }
                b.build()
            }
            JointDesc::Spring { anchor_a, anchor_b, rest_length, stiffness, damping, .. } => {
                if !rest_length.is_finite()
                    || rest_length <= 0.0
                    || !stiffness.is_finite()
                    || stiffness < 0.0
                    || !damping.is_finite()
                    || damping < 0.0
                {
                    return None;
                }
                rp::SpringJointBuilder::new(rest_length, stiffness, damping)
                    .contacts_enabled(false)
                    .local_anchor1(rv(anchor_a))
                    .local_anchor2(rv(anchor_b))
                    .build()
                    .into()
            }
        };
        let idx = if let Some(i) = self.joint_free.pop() {
            i
        } else {
            self.joints.push(JointSlot { gen: 0, joint: None });
            self.joints.len() as u32 - 1
        };
        let rp_handle = {
            let rw = self.rw.get_mut();
            rw.impulse_joints.insert(rpa, rpb, generic, true)
        };
        self.joints[idx as usize].joint = Some(JointRecord {
            rp_handle,
            body_a: ha,
            body_b: hb,
            anchor_a: aa,
            anchor_b: ab,
            spherical_motor: is_spherical_motor,
        });
        Some(JointHandle(idx, self.joints[idx as usize].gen))
    }

    /// Update the target relative rotation and PD gains of a
    /// [`JointDesc::SphericalMotor`] joint at runtime.
    ///
    /// `target_local_rot` is the desired rotation of body B in body A's local
    /// frame. Returns `false` for stale handles, non-spherical-motor joints,
    /// non-finite inputs or negative gains/torque.
    pub fn set_joint_target_rotation(
        &mut self,
        handle: JointHandle,
        target_local_rot: Quat,
        stiffness: f32,
        damping: f32,
        max_torque: f32,
    ) -> bool {
        if !target_local_rot.is_finite()
            || !stiffness.is_finite()
            || !damping.is_finite()
            || !max_torque.is_finite()
            || stiffness < 0.0
            || damping < 0.0
            || max_torque < 0.0
        {
            return false;
        }
        let Some(slot) = self.joints.get(handle.0 as usize) else { return false };
        if slot.gen != handle.1 {
            return false;
        }
        let Some(rec) = slot.joint.as_ref() else { return false };
        if !rec.spherical_motor {
            return false;
        }
        let rp_handle = rec.rp_handle;
        let body_a = rec.body_a;
        let body_b = rec.body_b;
        let target = safe_rot(target_local_rot);
        let targets = angular_motor_target_angles(target);
        {
            let rw = self.rw.get_mut();
            let Some(joint) = rw.impulse_joints.get_mut(rp_handle, true) else { return false };
            let axes = [rp::JointAxis::AngX, rp::JointAxis::AngY, rp::JointAxis::AngZ];
            for (i, axis) in axes.into_iter().enumerate() {
                joint
                    .data
                    .set_motor_model(axis, rp::MotorModel::ForceBased)
                    .set_motor(axis, targets[i], 0.0, stiffness, damping)
                    .set_motor_max_force(axis, max_torque);
            }
        }
        // Keep the mirrored sleep state and Rapier activation coherent.
        self.wake_body_raw(body_a.0);
        self.wake_body_raw(body_b.0);
        true
    }

    pub fn remove_joint(&mut self, h: JointHandle) -> bool {
        let Some(slot) = self.joints.get_mut(h.0 as usize) else { return false };
        if slot.gen != h.1 {
            return false;
        }
        let Some(rec) = slot.joint.take() else { return false };
        slot.gen = slot.gen.wrapping_add(1);
        self.joint_free.push(h.0);
        let rw = self.rw.get_mut();
        let _ = rw.remove_impulse_joint(rec.rp_handle);
        true
    }

    pub fn joint_anchor_error(&self, h: JointHandle) -> Option<f32> {
        let slot = self.joints.get(h.0 as usize)?;
        if slot.gen != h.1 {
            return None;
        }
        let j = slot.joint.as_ref()?;
        let ba = self.body(j.body_a)?;
        let bb = self.body(j.body_b)?;
        let pa = ba.pos + ba.rot * j.anchor_a;
        let pb = bb.pos + bb.rot * j.anchor_b;
        let d = (pa - pb).length();
        d.is_finite().then_some(d)
    }

    // ------------------------------------------------------------------ stepping

    fn sync_global_params(&self, dt: f32) {
        let mut rw = self.rw.borrow_mut();
        rw.gravity = rv(finite_or_zero(self.gravity));
        let ip = &mut rw.integration_parameters;
        ip.dt = dt;
        ip.contact_softness.natural_frequency = self.config.contact_hertz.max(0.0) * 2.0;
        ip.contact_softness.damping_ratio = self.config.contact_damping_ratio.max(0.0);
        ip.static_contact_softness.natural_frequency = (self.config.contact_hertz * 4.0).max(0.0);
        ip.static_contact_softness.damping_ratio = self.config.contact_damping_ratio.max(0.0);
        ip.normalized_max_corrective_velocity = self.config.push_velocity.max(0.01);
        ip.normalized_allowed_linear_error = self.config.slop.max(0.0);
        ip.normalized_max_linear_velocity = self.config.max_linear_speed.max(1.0);
        ip.num_solver_iterations = ((self.config.substeps as usize) * 2).clamp(4, 32);
        let sleep_changed = (self.sleep_linear - self.applied_sleep_linear.get()).abs() > 1e-6
            || (self.time_to_sleep - self.applied_time_to_sleep.get()).abs() > 1e-6;
        if sleep_changed {
            let lin = self.sleep_linear;
            let tt = self.time_to_sleep;
            let allow = |can_sleep: bool| if can_sleep { lin } else { -1.0 };
            for slot in &self.slots {
                let (Some(b), Some(rbh)) = (slot.body.as_ref(), slot.rp_body) else { continue };
                if let Some(rb) = rw.bodies.get_mut(rbh) {
                    let act = rb.activation_mut();
                    act.normalized_linear_threshold = allow(b.can_sleep && !b.fixed);
                    act.angular_threshold = 0.5;
                    act.time_until_sleep = tt;
                }
            }
            self.applied_sleep_linear.set(lin);
            self.applied_time_to_sleep.set(tt);
        }
    }

    /// Push mirror mutations made through `body_mut` back into Rapier.
    fn sync_dirty(&self) {
        if !self.dirty_any.get() {
            return;
        }
        let mut rw = self.rw.borrow_mut();
        for slot in &self.slots {
            if !slot.dirty.get() {
                continue;
            }
            let (Some(b), Some(rbh), Some(ch)) = (slot.body.as_ref(), slot.rp_body, slot.rp_collider) else {
                slot.dirty.set(false);
                continue;
            };
            let Some(rb) = rw.bodies.get_mut(rbh) else {
                slot.dirty.set(false);
                continue;
            };
            if b.fixed {
                if !rb.is_fixed() {
                    rb.set_body_type(rp::RigidBodyType::Fixed, false);
                    rb.set_linvel(rp::Vector::ZERO, false);
                    rb.set_angvel(rp::Vector::ZERO, false);
                }
                rb.set_position(rpose(b.pos, safe_rot(b.rot)), false);
            } else {
                if rb.is_fixed() {
                    rb.set_body_type(rp::RigidBodyType::Dynamic, true);
                }
                rb.set_position(rpose(b.pos, safe_rot(b.rot)), false);
                rb.set_linvel(rv(finite_or_zero(b.linvel)), false);
                rb.set_angvel(rv(finite_or_zero(b.angvel)), false);
                rb.set_gravity_scale(if b.gravity_scale.is_finite() { b.gravity_scale } else { 1.0 }, false);
                rb.set_linear_damping(b.linear_damping.max(0.0));
                rb.set_angular_damping(b.angular_damping.max(0.0));
                rb.enable_ccd(b.ccd);
                let act = rb.activation_mut();
                if b.can_sleep {
                    act.normalized_linear_threshold = self.sleep_linear;
                    act.angular_threshold = 0.5;
                    act.time_until_sleep = self.time_to_sleep;
                } else {
                    act.normalized_linear_threshold = -1.0;
                }
                if b.sleeping {
                    rb.sleep();
                }
            }
            if let Some(c) = rw.colliders.get_mut(ch) {
                c.set_friction(if b.friction.is_finite() { b.friction.max(0.0) } else { 0.5 });
                c.set_restitution(if b.restitution.is_finite() { b.restitution.max(0.0) } else { 0.0 });
                c.set_collision_groups(groups(b.layer, b.mask));
            }
            slot.dirty.set(false);
        }
        self.dirty_any.set(false);
    }

    fn sync_queries_if_needed(&self) {
        self.sync_dirty();
        if self.query_dirty.get() {
            let mut rw = self.rw.borrow_mut();
            rw.detect_collisions(&(), &());
            drop(rw);
            self.query_dirty.set(false);
        }
    }

    /// Run a scene query against the private Rapier world with a synced broadphase.
    pub(crate) fn with_rp_query<R>(&self, f: impl FnOnce(&rp::PhysicsWorld) -> R) -> R {
        self.sync_queries_if_needed();
        let rw = self.rw.borrow();
        f(&rw)
    }

    pub fn step(&mut self, dt: f32) {
        if !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        let t0 = std::time::Instant::now();
        self.frame = self.frame.wrapping_add(1);
        self.sync_global_params(dt);
        self.sync_dirty();
        self.stats.pairs = 0;
        self.stats.contacts = 0;

        // Snapshot pre-step velocities + previous poses (for contact events and CCD-style bookkeeping).
        let n = self.slots.len();
        self.prev_vels.clear();
        self.prev_vels.resize(n, (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO));
        let mut any_active = false;
        for (i, s) in self.slots.iter_mut().enumerate() {
            if let Some(b) = s.body.as_mut() {
                self.prev_vels[i] = (b.linvel, b.angvel, b.pos);
                if !b.fixed && !b.sleeping {
                    any_active = true;
                    b.prev_pos = b.pos;
                    b.prev_rot = b.rot;
                }
            }
        }
        if !any_active {
            self.stats.islands = 0;
            self.stats.sleeping_islands = 0;
            self.stats.step_ms = t0.elapsed().as_secs_f32() * 1000.0;
            self.stats.collide_ms = 0.0;
            self.stats.solve_ms = 0.0;
            return;
        }

        {
            let rw = self.rw.get_mut();
            rw.step();
        }
        self.query_dirty.set(false);

        // Optional extra rolling resistance for spheres/capsules in contact (kept mild; Rapier's
        // simplified friction model already includes twist friction).
        self.apply_rolling_resistance(dt);

        // Collect contact pair snapshots before releasing the Rapier borrow.
        let mut snaps: Vec<PairSnap> = Vec::new();
        let mut pair_count = 0usize;
        let mut manifold_count = 0usize;
        let mut contact_count = 0usize;
        {
            let rw = self.rw.get_mut();
            for pair in rw.narrow_phase.contact_pairs() {
                pair_count += 1;
                let c1h = pair.collider1;
                let c2h = pair.collider2;
                let (Some(c1), Some(c2)) = (rw.colliders.get(c1h), rw.colliders.get(c2h)) else { continue };
                let r1 = c1.user_data as u32;
                let r2 = c2.user_data as u32;
                if r1 == r2 {
                    continue;
                }
                let mut deepest: Option<(f32, Vec3, Vec3)> = None;
                let mut active_pts = 0usize;
                for m in pair.manifolds() {
                    if !m.points.is_empty() {
                        manifold_count += 1;
                    }
                    for p in &m.points {
                        contact_count += 1;
                        if p.dist <= 0.01 {
                            active_pts += 1;
                        }
                        let p1 = c1.position() * p.local_p1;
                        let p2 = c2.position() * p.local_p2;
                        let mid = (p1 + p2) * 0.5;
                        let n = m.data.normal;
                        let candidate = (p.dist, gv(mid), gv(n));
                        if deepest.as_ref().map_or(true, |d| candidate.0 < d.0) {
                            deepest = Some(candidate);
                        }
                    }
                }
                let impulse = pair.total_impulse_magnitude();
                let touching = is_touching(active_pts, impulse);
                if let Some((_dist, point, n)) = deepest {
                    let (ra, rb, normal) = if r1 < r2 {
                        (r1, r2, n)
                    } else {
                        (r2, r1, -n)
                    };
                    snaps.push(PairSnap { raw_a: ra, raw_b: rb, point, normal_a_b: normal, impulse, touching });
                }
            }
        }
        self.stats.pairs = pair_count;
        self.stats.manifolds = manifold_count;
        self.stats.contacts = contact_count;

        // Sync Rapier transforms/velocities/sleep flags back into the Body mirror.
        {
            let rw = self.rw.get_mut();
            for s in self.slots.iter_mut() {
                let (Some(b), Some(rbh)) = (s.body.as_mut(), s.rp_body) else { continue };
                if b.fixed {
                    b.sleeping = true;
                    b.linvel = Vec3::ZERO;
                    b.angvel = Vec3::ZERO;
                    continue;
                }
                let Some(rb) = rw.bodies.get(rbh) else { continue };
                let pos = gv(rb.translation());
                let rot = gq(rb.rotation());
                let lv = gv(rb.linvel());
                let av = gv(rb.angvel());
                let sleeping = rb.is_sleeping();
                if crate::math::is_finite3(pos) && rot.is_finite() {
                    b.pos = pos;
                    b.rot = rot;
                } else {
                    b.pos = b.prev_pos;
                    b.rot = b.prev_rot;
                }
                b.linvel = finite_or_zero(lv);
                b.angvel = finite_or_zero(av);
                b.sleeping = sleeping;
            }
        }

        self.update_contact_events(dt, &snaps);
        self.stats.islands = self.slots.iter().filter(|s| s.body.as_ref().map_or(false, |b| b.is_awake())).count();
        self.stats.sleeping_islands = self.slots.iter().filter(|s| s.body.as_ref().map_or(false, |b| b.sleeping && !b.fixed)).count();
        self.stats.step_ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.stats.collide_ms = 0.0;
        self.stats.solve_ms = 0.0;
    }

    fn apply_rolling_resistance(&mut self, dt: f32) {
        let coeff = self.config.rolling_resistance;
        if !(coeff > 0.0 && coeff.is_finite()) {
            return;
        }
        let rw = self.rw.get_mut();
        for s in self.slots.iter() {
            let (Some(b), Some(rbh), Some(ch)) = (s.body.as_ref(), s.rp_body, s.rp_collider) else { continue };
            if b.fixed || b.sleeping {
                continue;
            }
            let r = match b.shape.data() {
                ShapeData::Sphere { radius } => radius.max(0.0),
                ShapeData::Capsule { radius, .. } => radius.max(0.0),
                _ => 0.0,
            };
            if r <= 1e-4 {
                continue;
            }
            let in_contact = rw
                .narrow_phase
                .contact_pairs_with(ch)
                .any(|p| p.has_any_active_contact() || p.manifolds().iter().any(|m| m.points.iter().any(|pt| pt.dist <= 0.01)));
            if !in_contact {
                continue;
            }
            if let Some(rb) = rw.bodies.get_mut(rbh) {
                let w = rb.angvel();
                let l = w.length();
                if l > 1e-6 {
                    let decel = coeff * 9.81 / (0.4 * r.max(0.05));
                    let nl = (l - decel * dt).max(0.0);
                    rb.set_angvel(w * (nl / l), false);
                }
            }
        }
    }

    fn update_contact_events(&mut self, dt: f32, snaps: &[PairSnap]) {
        let ec = self.event_config;
        let min_gap = if dt > 0.0 { (ec.cooldown_s.max(0.0) / dt).ceil() as u32 } else { 0 };
        let max_queued = ec.max_queued;
        let frame = self.frame;
        let mut new_touching: HashSet<u64> = HashSet::new();
        for sn in snaps {
            if !sn.touching {
                continue;
            }
            let key = pair_key(sn.raw_a, sn.raw_b);
            new_touching.insert(key);
            if self.events.len() >= max_queued {
                continue;
            }
            let began = !self.prev_touching.contains(&key);
            // Relative approach speed from pre-step velocities at the contact point.
            let va = self.pre_velocity_at(sn.raw_a, sn.point);
            let vb = self.pre_velocity_at(sn.raw_b, sn.point);
            let approach = (-(vb - va).dot(sn.normal_a_b)).max(0.0);
            let last_ok = match self.last_event_frame.get(&key) {
                None => true,
                Some(&f) => frame.wrapping_sub(f) >= min_gap,
            };
            let trigger = (began && approach > ec.min_begin_speed) || approach > ec.min_impact_speed;
            if trigger && last_ok {
                if let (Some((ca, sa, _)), Some((cb, sb, _))) =
                    (self.raw_info(sn.raw_a), self.raw_info(sn.raw_b))
                {
                    self.last_event_frame.insert(key, frame);
                    self.events.push(ContactEvent {
                        a: ca,
                        b: cb,
                        point: sn.point,
                        normal: sn.normal_a_b,
                        impulse: sn.impulse,
                        rel_speed: approach,
                        surface_a: sa,
                        surface_b: sb,
                    });
                }
            }
        }
        self.prev_touching = new_touching;
        if self.last_event_frame.len() > 4096 {
            let cutoff = frame.saturating_sub(3600);
            self.last_event_frame.retain(|_, f| *f >= cutoff);
        }
    }

    fn pre_velocity_at(&self, raw: u32, point: Vec3) -> Vec3 {
        if raw == TERRAIN_ID || raw & STATIC_FLAG != 0 {
            return Vec3::ZERO;
        }
        let Some((lv, av, pos)) = self.prev_vels.get(raw as usize).copied() else {
            return Vec3::ZERO;
        };
        lv + av.cross(point - pos)
    }
}

fn is_touching(active_pts: usize, impulse: f32) -> bool {
    active_pts > 0 || impulse > 0.0
}

fn build_spherical_motor_builder(
    anchor_a: Vec3,
    anchor_b: Vec3,
    motor: AngularPdMotor,
    limits: Option<AngularLimits>,
) -> Option<rp::GenericJointBuilder> {
    if !motor.stiffness.is_finite()
        || !motor.damping.is_finite()
        || !motor.max_torque.is_finite()
        || motor.stiffness < 0.0
        || motor.damping < 0.0
        || motor.max_torque < 0.0
        || !motor.target_rot.is_finite()
    {
        return None;
    }
    let target_rot = if motor.target_rot.length_squared() > 1e-10 {
        motor.target_rot.normalize()
    } else {
        Quat::IDENTITY
    };
    let targets = angular_motor_target_angles(target_rot);
    let mut b = rp::GenericJointBuilder::new(rp::JointAxesMask::LOCKED_SPHERICAL_AXES)
        .contacts_enabled(false)
        .local_anchor1(rv(anchor_a))
        .local_anchor2(rv(anchor_b));
    let axes = [rp::JointAxis::AngX, rp::JointAxis::AngY, rp::JointAxis::AngZ];
    for (i, axis) in axes.into_iter().enumerate() {
        b = b
            .motor_model(axis, rp::MotorModel::ForceBased)
            .set_motor(axis, targets[i], 0.0, motor.stiffness, motor.damping)
            .motor_max_force(axis, motor.max_torque);
    }
    if let Some(lim) = limits {
        if let Some(swing) = lim.swing_rad {
            if !swing.is_finite() || swing < 0.0 {
                return None;
            }
            let s = swing.abs();
            b = b
                .limits(rp::JointAxis::AngX, [-s, s])
                .limits(rp::JointAxis::AngZ, [-s, s]);
        }
        if let Some((lo, hi)) = lim.twist_rad {
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                return None;
            }
            b = b.limits(rp::JointAxis::AngY, [lo, hi]);
        }
    }
    Some(b)
}

fn apply_motor(
    mut b: rp::GenericJointBuilder,
    axis: rp::JointAxis,
    m: JointMotor,
) -> Option<rp::GenericJointBuilder> {
    if !m.target_vel.is_finite()
        || !m.stiffness.is_finite()
        || !m.damping.is_finite()
        || !m.max_force.is_finite()
        || m.target_pos.map_or(false, |p| !p.is_finite())
        || m.max_force < 0.0
        || m.stiffness < 0.0
        || m.damping < 0.0
    {
        return None;
    }
    let (target_pos, stiffness) = match m.target_pos {
        Some(p) => (p, m.stiffness),
        None => (0.0, 0.0),
    };
    b = b
        .motor_model(axis, rp::MotorModel::ForceBased)
        .set_motor(axis, target_pos, m.target_vel, stiffness, m.damping)
        .motor_max_force(axis, m.max_force);
    Some(b)
}

#[inline]
fn pair_key(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

struct PairSnap {
    raw_a: u32,
    raw_b: u32,
    point: Vec3,
    normal_a_b: Vec3,
    impulse: f32,
    touching: bool,
}

pub(crate) fn closest_point_on_body(b: &Body, p: Vec3) -> Vec3 {
    match b.shape.data() {
        ShapeData::Sphere { radius } => {
            let d = p - b.pos;
            let l = d.length();
            if l <= radius {
                p
            } else {
                b.pos + d * (radius / l)
            }
        }
        ShapeData::Capsule { radius, half_height } => {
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
        ShapeData::Box { half } => {
            let inv = b.rot.inverse();
            let q = inv * (p - b.pos);
            let (d, cl, _) = crate::geom::box_closest(q, half);
            if d <= 0.0 {
                p
            } else {
                b.pos + b.rot * cl
            }
        }
        ShapeData::ConvexHull(_) | ShapeData::TriMesh(_) | ShapeData::Compound(_) => {
            // Conservative fallback: clamp to the body's local AABB.
            let c = (b.local_aabb_min + b.local_aabb_max) * 0.5;
            let h = (b.local_aabb_max - b.local_aabb_min) * 0.5;
            let inv = b.rot.inverse();
            let q = inv * (p - b.pos) - c;
            let cl = q.clamp(-h, h);
            if (q - cl).length_squared() <= 1e-12 {
                p
            } else {
                b.pos + b.rot * (cl + c)
            }
        }
    }
}
