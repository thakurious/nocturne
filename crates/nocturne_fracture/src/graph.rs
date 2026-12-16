//! Shard connectivity & ground-anchor support graph (`FractureStructure`).
//!
//! Every pair of Voronoi shards sharing a bisector face with area > 1e-4 m^2 gets a structural bond whose
//! strength scales with the shared area and material tensile strength. Shards touching the support plane
//! (ground or wall anchor) are seeded as anchored. A localized impact breaks only bonds inside the stress
//! radius, keeps the anchored island static, shatters the direct blast core into individual convex hulls,
//! and spawns every detached multi-shard island as one connected `Shape::Compound` rigid body. When such
//! a compound chunk later slams into static ground above `impact_break_speed`, its internal bonds fracture
//! and it breaks apart into tumbling `Shape::ConvexHull` rubble.

use crate::destructible::ImpactImpulse;
use crate::shard::{FractureResult, FractureShard};
use glam::{Quat, Vec3};
use nocturne_core::rng::Rng;
use nocturne_core::{SurfaceKind, Transform};
use nocturne_physics::{
    BodyDesc, BodyHandle, ColliderRef, CompoundHandle, ContactEvent, HullHandle, PhysicsWorld, Shape,
};
use std::collections::BTreeMap;

/// Optional wall/support anchor plane. Shards with any vertex at `normal . (p - point) <= band` are
/// considered attached to the wall (normal points from the wall into the structure).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallAnchor {
    pub point: Vec3,
    pub normal: Vec3,
    pub band: f32,
}

impl WallAnchor {
    pub fn new(point: Vec3, normal: Vec3, band: f32) -> Self {
        let n = if normal.is_finite() && normal.length_squared() > 1e-10 {
            normal.normalize()
        } else {
            Vec3::Y
        };
        Self {
            point,
            normal: n,
            band: if band.is_finite() { band.abs() } else { 0.12 },
        }
    }
}

/// Tuning for the structural support graph and destruction behavior.
#[derive(Clone, Copy, Debug)]
pub struct StructureConfig {
    /// Shards whose lowest point is within this band above the global base plane are anchored.
    pub anchor_band: f32,
    /// Material tensile strength in N/m^2; `bond_strength = shared_area * tensile_strength`.
    pub tensile_strength: f32,
    /// Minimum pre-solve contact speed (m/s) against static ground that shatters a falling compound.
    pub impact_break_speed: f32,
    /// Fraction of the impact radius treated as the direct blast core (individual shatter shards).
    pub core_fraction: f32,
    /// Optional wall anchor plane in source-local space.
    pub wall_anchor: Option<WallAnchor>,
}

impl Default for StructureConfig {
    fn default() -> Self {
        Self {
            anchor_band: 0.14,
            tensile_strength: 140_000.0,
            impact_break_speed: 2.0,
            core_fraction: 0.46,
            wall_anchor: None,
        }
    }
}

/// One structural bond between two shards (their shared interior bisector face).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FractureBond {
    pub a: usize,
    pub b: usize,
    /// Shared bisector face area in m^2.
    pub shared_area: f32,
    /// `shared_area * material_tensile_strength`.
    pub bond_strength: f32,
    /// Area-weighted shared face centroid in source-local coordinates.
    pub centroid: Vec3,
    pub broken: bool,
}

/// A detached multi-shard island currently simulated as one `Shape::Compound` body.
#[derive(Clone, Debug)]
pub struct DetachedChunk {
    pub body: BodyHandle,
    pub compound: Option<CompoundHandle>,
    /// Source shard indices composing this chunk.
    pub shards: Vec<usize>,
    /// Shard centers in the compound body's local frame (scale already applied).
    pub local_offsets: Vec<Vec3>,
    pub mass: f32,
    pub shattered: bool,
}

/// A single shard simulated as an individual `Shape::ConvexHull` rigid body.
#[derive(Clone, Copy, Debug)]
pub struct FreeShardBody {
    pub body: BodyHandle,
    pub hull: HullHandle,
    pub shard_index: usize,
    pub mass: f32,
}

/// Result of `FractureStructure::apply_impact` (graph decision before physics spawning).
#[derive(Clone, Debug, Default)]
pub struct ImpactReport {
    pub broken_bonds: usize,
    pub core_shards: Vec<usize>,
    pub detached_islands: Vec<Vec<usize>>,
    pub anchored_shards: Vec<usize>,
    pub hit_shards: Vec<usize>,
}

/// Result of physics body spawning for pending destruction decisions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpawnSummary {
    pub core_shards: usize,
    pub compounds: usize,
    pub singleton_islands: usize,
    pub total_bodies: usize,
}

/// Emitted when a falling compound chunk shatters on ground impact.
#[derive(Clone, Debug)]
pub struct StructureShatterEvent {
    pub chunk_index: usize,
    pub point: Vec3,
    pub rel_speed: f32,
    pub shard_indices: Vec<usize>,
    pub bodies: Vec<BodyHandle>,
}

/// World pose of one shard for rendering/debugging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShardWorldPose {
    pub pos: Vec3,
    pub rot: Quat,
    pub anchored: bool,
    pub in_compound: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShardRole {
    Intact,
    Static,
    PendingCore,
    PendingIsland(usize),
    Compound(usize),
    Free,
}

/// Structural connectivity, support anchoring and cascading destruction runtime for one fractured object.
#[derive(Clone, Debug)]
pub struct FractureStructure {
    shards: Vec<FractureShard>,
    bonds: Vec<FractureBond>,
    anchored: Vec<bool>,
    static_mask: Vec<bool>,
    roles: Vec<ShardRole>,
    pending_core: Vec<usize>,
    pending_islands: Vec<Vec<usize>>,
    chunks: Vec<DetachedChunk>,
    free_bodies: Vec<FreeShardBody>,
    transform: Transform,
    config: StructureConfig,
    impacted: bool,
    anchor_body: Option<BodyHandle>,
    seed: u64,
}

fn finite_or_zero(v: Vec3) -> Vec3 {
    if v.is_finite() { v } else { Vec3::ZERO }
}

fn safe_normalize(v: Vec3, fallback: Vec3) -> Vec3 {
    if v.is_finite() && v.length_squared() > 1e-10 {
        v.normalize()
    } else {
        fallback
    }
}

fn seed_hash(index: usize, centroid: Vec3) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for v in [centroid.x, centroid.y, centroid.z] {
        h ^= v.to_bits() as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl FractureStructure {
    /// Build the contact adjacency graph and ground/wall anchor flags from a fracture result.
    pub fn from_result(result: &FractureResult, config: StructureConfig) -> Self {
        let shards = result.shards.clone();
        let n = shards.len();
        let mut config = config;
        if !config.anchor_band.is_finite() || config.anchor_band < 0.0 {
            config.anchor_band = 0.14;
        }
        if !config.tensile_strength.is_finite() || config.tensile_strength <= 0.0 {
            config.tensile_strength = 140_000.0;
        }
        if !config.impact_break_speed.is_finite() || config.impact_break_speed <= 0.0 {
            config.impact_break_speed = 2.0;
        }
        if !config.core_fraction.is_finite() {
            config.core_fraction = 0.46;
        } else {
            config.core_fraction = config.core_fraction.clamp(0.05, 0.95);
        }

        // Global base height over all shard hull vertices (hull_points are recentered around local_centroid).
        let mut min_y = f32::INFINITY;
        for shard in &shards {
            let base = shard.local_centroid.y;
            for p in &shard.hull_points {
                let y = base + p.y;
                if y.is_finite() {
                    min_y = min_y.min(y);
                }
            }
            if base.is_finite() {
                min_y = min_y.min(base);
            }
        }
        if !min_y.is_finite() {
            min_y = 0.0;
        }

        let mut anchored = vec![false; n];
        for (i, shard) in shards.iter().enumerate() {
            let mut shard_min_y = f32::INFINITY;
            let mut wall_min = f32::INFINITY;
            if let Some(wa) = config.wall_anchor {
                let wn = safe_normalize(wa.normal, Vec3::Y);
                let base = shard.local_centroid;
                wall_min = wn.dot(base - wa.point);
                for p in &shard.hull_points {
                    wall_min = wall_min.min(wn.dot(base + *p - wa.point));
                }
            }
            let base = shard.local_centroid;
            shard_min_y = shard_min_y.min(base.y);
            for p in &shard.hull_points {
                shard_min_y = shard_min_y.min(base.y + p.y);
            }
            let ground = shard_min_y <= min_y + config.anchor_band;
            let wall = config.wall_anchor.map_or(false, |wa| wall_min <= wa.band.max(0.0));
            anchored[i] = ground || wall;
        }

        // Pairwise adjacency from shared bisector contacts (dedup both sides, keep the larger measured area).
        struct PairAccum {
            area: f32,
            centroid: Vec3,
        }
        let mut pairs: BTreeMap<(usize, usize), PairAccum> = BTreeMap::new();
        for (i, shard) in shards.iter().enumerate() {
            for c in &shard.contacts {
                let j = c.neighbor;
                if j >= n || j == i || !c.area.is_finite() || c.area <= 0.0 {
                    continue;
                }
                let key = if i < j { (i, j) } else { (j, i) };
                match pairs.get_mut(&key) {
                    Some(acc) => {
                        if c.area > acc.area {
                            acc.area = c.area;
                            acc.centroid = c.centroid;
                        }
                    }
                    None => {
                        pairs.insert(key, PairAccum { area: c.area, centroid: c.centroid });
                    }
                }
            }
        }
        let mut bonds = Vec::new();
        for ((a, b), acc) in pairs {
            if acc.area > 1e-4 {
                bonds.push(FractureBond {
                    a,
                    b,
                    shared_area: acc.area,
                    bond_strength: acc.area * config.tensile_strength,
                    centroid: acc.centroid,
                    broken: false,
                });
            }
        }

        Self {
            shards,
            bonds,
            anchored,
            static_mask: vec![true; n],
            roles: vec![ShardRole::Intact; n],
            pending_core: Vec::new(),
            pending_islands: Vec::new(),
            chunks: Vec::new(),
            free_bodies: Vec::new(),
            transform: Transform::IDENTITY,
            config,
            impacted: false,
            anchor_body: None,
            seed: 0x51D7_7A2C_0F45_9E13,
        }
    }

    /// Place the structure in world space (default identity).
    pub fn with_transform(mut self, transform: Transform) -> Self {
        self.transform = transform;
        self
    }

    pub fn set_transform(&mut self, transform: Transform) {
        self.transform = transform;
    }

    pub fn transform(&self) -> Transform {
        self.transform
    }

    pub fn config(&self) -> StructureConfig {
        self.config
    }

    pub fn shards(&self) -> &[FractureShard] {
        &self.shards
    }

    pub fn bonds(&self) -> &[FractureBond] {
        &self.bonds
    }

    pub fn anchored(&self) -> &[bool] {
        &self.anchored
    }

    pub fn static_mask(&self) -> &[bool] {
        &self.static_mask
    }

    pub fn chunks(&self) -> &[DetachedChunk] {
        &self.chunks
    }

    pub fn free_bodies(&self) -> &[FreeShardBody] {
        &self.free_bodies
    }

    pub fn is_impacted(&self) -> bool {
        self.impacted
    }

    pub fn anchor_body(&self) -> Option<BodyHandle> {
        self.anchor_body
    }

    fn local_to_world(&self, p: Vec3) -> Vec3 {
        self.transform.transform_point(p)
    }

    fn world_to_local(&self, p: Vec3) -> Vec3 {
        let s = Vec3::new(
            if self.transform.scale.x.abs() > 1e-5 { self.transform.scale.x } else { 1.0 },
            if self.transform.scale.y.abs() > 1e-5 { self.transform.scale.y } else { 1.0 },
            if self.transform.scale.z.abs() > 1e-5 { self.transform.scale.z } else { 1.0 },
        );
        self.transform.rot.inverse() * ((p - self.transform.pos) / s)
    }

    /// Apply a localized impact, breaking only bonds inside `radius` weighted by `1/dist^2`.
    ///
    /// Shards in the direct blast core (not grounded) detach for immediate individual shattering, the
    /// anchored island stays static & intact, and every remaining detached connected island is queued
    /// for spawning as one connected `Shape::Compound` body by `spawn_detached`.
    pub fn apply_impact(&mut self, world_point: Vec3, radius: f32, force: f32) -> ImpactReport {
        let mut report = ImpactReport::default();
        if !world_point.is_finite() || !radius.is_finite() || !force.is_finite() || radius <= 0.0 || force <= 0.0 {
            return report;
        }
        let scale = self.transform.scale.abs().max_element().clamp(0.05, 100.0);
        let local_point = self.world_to_local(world_point);
        let local_radius = radius / scale;
        let n = self.shards.len();
        if n == 0 {
            return report;
        }
        let core_radius = (local_radius * self.config.core_fraction).max(0.0);

        let active = |role: ShardRole| matches!(role, ShardRole::Intact | ShardRole::Static);
        let mut core_set = vec![false; n];
        for i in 0..n {
            if !active(self.roles[i]) {
                continue;
            }
            let d = (self.shards[i].local_centroid - local_point).length();
            if d <= local_radius {
                report.hit_shards.push(i);
            }
            if !self.anchored[i] && d <= core_radius && d <= local_radius {
                core_set[i] = true;
            }
        }

        // Break bonds inside the stress radius weighted by 1/dist^2, plus all bonds incident to core shards.
        for bond in &mut self.bonds {
            if bond.broken {
                continue;
            }
            if !active(self.roles[bond.a]) || !active(self.roles[bond.b]) {
                continue;
            }
            if core_set[bond.a] || core_set[bond.b] {
                bond.broken = true;
                report.broken_bonds += 1;
                continue;
            }
            let dist = (bond.centroid - local_point).length();
            if dist <= local_radius {
                let stress = force / (dist * dist + 2.5e-3);
                if stress > bond.bond_strength {
                    bond.broken = true;
                    report.broken_bonds += 1;
                }
            }
        }

        // Adjacency among unbroken bonds (active shards only, excluding detached core).
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for bond in &self.bonds {
            if bond.broken {
                continue;
            }
            if !active(self.roles[bond.a]) || !active(self.roles[bond.b]) {
                continue;
            }
            if core_set[bond.a] || core_set[bond.b] {
                continue;
            }
            adj[bond.a].push(bond.b);
            adj[bond.b].push(bond.a);
        }

        // BFS from all grounded/anchored shards: that island stays static and intact.
        let mut visited = vec![false; n];
        let mut stack: Vec<usize> = Vec::new();
        for i in 0..n {
            if active(self.roles[i]) && !core_set[i] && self.anchored[i] {
                visited[i] = true;
                stack.push(i);
            }
        }
        while let Some(cur) = stack.pop() {
            for &next in &adj[cur] {
                if !visited[next] && active(self.roles[next]) && !core_set[next] {
                    visited[next] = true;
                    stack.push(next);
                }
            }
        }

        self.static_mask = vec![false; n];
        for i in 0..n {
            if !active(self.roles[i]) {
                self.static_mask[i] = self.roles[i] == ShardRole::Static;
                continue;
            }
            if !core_set[i] && visited[i] {
                self.static_mask[i] = true;
                self.roles[i] = ShardRole::Static;
                report.anchored_shards.push(i);
            }
        }

        // Core shards detach immediately as individual convex hull bodies.
        for i in 0..n {
            if core_set[i] {
                self.roles[i] = ShardRole::PendingCore;
                self.pending_core.push(i);
                report.core_shards.push(i);
            }
        }

        // Every remaining unreached active shard forms detached connected islands (BFS components).
        let mut component_seen = vec![false; n];
        let mut new_islands: Vec<Vec<usize>> = Vec::new();
        for i in 0..n {
            if !active(self.roles[i]) || core_set[i] || visited[i] || component_seen[i] {
                continue;
            }
            let mut comp = Vec::new();
            let mut q = Vec::new();
            component_seen[i] = true;
            q.push(i);
            while let Some(cur) = q.pop() {
                comp.push(cur);
                for &next in &adj[cur] {
                    if !component_seen[next] && active(self.roles[next]) && !core_set[next] && !visited[next] {
                        component_seen[next] = true;
                        q.push(next);
                    }
                }
            }
            comp.sort_unstable();
            new_islands.push(comp);
        }
        for island in new_islands {
            let island_idx = self.pending_islands.len();
            for &si in &island {
                self.roles[si] = ShardRole::PendingIsland(island_idx);
            }
            report.detached_islands.push(island.clone());
            self.pending_islands.push(island);
        }
        self.impacted = true;
        report
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_free_hull(
        &mut self,
        world: &mut PhysicsWorld,
        shard_index: usize,
        world_pos: Vec3,
        rot: Quat,
        linvel: Vec3,
        angvel: Vec3,
        surface: SurfaceKind,
        density: f32,
        user: u64,
    ) -> Option<FreeShardBody> {
        let shard = self.shards.get(shard_index)?;
        if shard.hull_points.len() < 4 || !shard.local_centroid.is_finite() || !(shard.volume > 0.0) {
            return None;
        }
        let hull = world.add_convex_hull(&shard.hull_points)?;
        let body_mass = if (shard.volume * density).is_finite() && shard.volume * density > 1e-4 {
            shard.volume * density
        } else if shard.mass.is_finite() && shard.mass > 1e-4 {
            shard.mass
        } else {
            1e-4
        };
        let mut desc = BodyDesc::new(Shape::ConvexHull(hull), world_pos).with_surface(surface);
        desc.rot = if rot.is_finite() && rot.length_squared() > 1e-6 { rot.normalize() } else { Quat::IDENTITY };
        desc.linvel = finite_or_zero(linvel);
        desc.angvel = finite_or_zero(angvel);
        desc.density = density;
        desc.mass = Some(body_mass);
        desc.linear_damping = 0.06;
        desc.angular_damping = 0.22;
        desc.ccd = true;
        desc.can_sleep = true;
        desc.user = user;
        let body = world.add_body(desc);
        let entry = FreeShardBody { body, hull, shard_index, mass: body_mass };
        self.free_bodies.push(entry);
        Some(entry)
    }

    /// Spawn all bodies queued by previous `apply_impact` calls and refresh the fixed anchored collider.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_detached(
        &mut self,
        world: &mut PhysicsWorld,
        parent_linvel: Vec3,
        parent_angvel: Vec3,
        surface: SurfaceKind,
        density: f32,
        impulse: Option<ImpactImpulse>,
        user_base: u64,
    ) -> SpawnSummary {
        let parent_linvel = finite_or_zero(parent_linvel);
        let parent_angvel = finite_or_zero(parent_angvel);
        let density = if density.is_finite() && density > 0.0 { density } else { 1000.0 };
        let parent_pos = self.transform.pos;
        let parent_rot = if self.transform.rot.is_finite() && self.transform.rot.length_squared() > 1e-6 {
            self.transform.rot.normalize()
        } else {
            Quat::IDENTITY
        };
        let scale = Vec3::new(
            if self.transform.scale.x.abs() > 1e-5 { self.transform.scale.x } else { 1.0 },
            if self.transform.scale.y.abs() > 1e-5 { self.transform.scale.y } else { 1.0 },
            if self.transform.scale.z.abs() > 1e-5 { self.transform.scale.z } else { 1.0 },
        );
        let impulse_clean = impulse.and_then(|imp| {
            let strength = if imp.strength.is_finite() { imp.strength.max(0.0) } else { 0.0 };
            if strength <= 0.0 {
                None
            } else {
                Some(ImpactImpulse {
                    world_point: finite_or_zero(imp.world_point),
                    direction: safe_normalize(imp.direction, Vec3::NEG_Z),
                    strength,
                    radial_spread: if imp.radial_spread.is_finite() {
                        imp.radial_spread.clamp(0.0, 2.0)
                    } else {
                        1.0
                    },
                })
            }
        });

        let mut summary = SpawnSummary::default();

        // 1) Direct blast core: individual convex hull shards with radial/directional impulses.
        let pending_core = std::mem::take(&mut self.pending_core);
        for shard_index in pending_core {
            let Some(shard) = self.shards.get(shard_index) else { continue };
            let local_centroid = shard.local_centroid;
            let world_pos = self.local_to_world(local_centroid);
            if !world_pos.is_finite() {
                continue;
            }
            let offset = world_pos - parent_pos;
            let inherited = parent_linvel + parent_angvel.cross(offset);
            let body_mass = (shard.volume * density).max(1e-4);
            let Some(spawned) = self.spawn_free_hull(
                world,
                shard_index,
                world_pos,
                parent_rot,
                inherited,
                Vec3::ZERO,
                surface,
                density,
                user_base.wrapping_add(shard_index as u64),
            ) else {
                continue;
            };
            if let Some(imp) = impulse_clean {
                let mut rng = Rng::new(seed_hash(shard_index, local_centroid) ^ self.seed);
                let jitter = rng.range(0.82, 1.18);
                let spin_scale = rng.range(0.45, 1.15);
                let spin_dir = rng.unit_sphere();
                let to_shard = world_pos - imp.world_point;
                let dist = to_shard.length();
                let radial_dir = safe_normalize(
                    to_shard,
                    safe_normalize(world_pos - parent_pos, imp.direction),
                );
                let falloff = 1.0 / (1.0 + 0.35 * dist);
                let mut delta = imp.direction * imp.strength;
                if imp.radial_spread > 0.0 {
                    delta += radial_dir * (imp.strength * imp.radial_spread * 0.85);
                }
                delta.y += imp.strength * 0.18;
                world.apply_impulse(spawned.body, delta * (falloff * jitter) * body_mass, None);
                if let Some(b) = world.body_mut(spawned.body) {
                    b.angvel += spin_dir * (imp.strength * 0.9 * spin_scale);
                }
            }
            self.roles[shard_index] = ShardRole::Free;
            summary.core_shards += 1;
            summary.total_bodies += 1;
        }

        // 2) Detached islands: multi-shard islands become one connected Shape::Compound body.
        let pending_islands = std::mem::take(&mut self.pending_islands);
        for island in pending_islands {
            if island.is_empty() {
                continue;
            }
            if island.len() == 1 {
                let shard_index = island[0];
                let Some(shard) = self.shards.get(shard_index) else { continue };
                let local_centroid = shard.local_centroid;
                let shard_volume = shard.volume;
                let world_pos = self.local_to_world(local_centroid);
                if !world_pos.is_finite() {
                    continue;
                }
                let offset = world_pos - parent_pos;
                let inherited = parent_linvel + parent_angvel.cross(offset);
                let body_mass = (shard_volume * density).max(1e-4);
                let Some(spawned) = self.spawn_free_hull(
                    world,
                    shard_index,
                    world_pos,
                    parent_rot,
                    inherited,
                    parent_angvel,
                    surface,
                    density,
                    user_base.wrapping_add(shard_index as u64),
                ) else {
                    continue;
                };
                if let Some(imp) = impulse_clean {
                    let mut rng = Rng::new(seed_hash(shard_index, local_centroid) ^ self.seed);
                    let jitter = rng.range(0.85, 1.15);
                    let delta = imp.direction * (imp.strength * 0.55 * jitter);
                    world.apply_impulse(spawned.body, delta * body_mass, None);
                }
                self.roles[shard_index] = ShardRole::Free;
                summary.singleton_islands += 1;
                summary.total_bodies += 1;
                continue;
            }

            // Multi-shard island -> one compound body.
            let mut total_volume = 0.0f32;
            let mut weighted_centroid = Vec3::ZERO;
            let mut valid_shards: Vec<usize> = Vec::new();
            let mut hulls: Vec<(usize, HullHandle)> = Vec::new();
            for &si in &island {
                let Some(shard) = self.shards.get(si) else { continue };
                if shard.hull_points.len() < 4 || !(shard.volume > 0.0) || !shard.local_centroid.is_finite() {
                    continue;
                }
                let Some(hull) = world.add_convex_hull(&shard.hull_points) else { continue };
                hulls.push((si, hull));
                valid_shards.push(si);
                total_volume += shard.volume;
                weighted_centroid += shard.local_centroid * shard.volume;
            }
            if valid_shards.is_empty() {
                continue;
            }
            if valid_shards.len() == 1 {
                let si = valid_shards[0];
                if let Some(shard) = self.shards.get(si) {
                    let world_pos = self.local_to_world(shard.local_centroid);
                    let offset = world_pos - parent_pos;
                    let inherited = parent_linvel + parent_angvel.cross(offset);
                    if self
                        .spawn_free_hull(
                            world,
                            si,
                            world_pos,
                            parent_rot,
                            inherited,
                            parent_angvel,
                            surface,
                            density,
                            user_base.wrapping_add(si as u64),
                        )
                        .is_some()
                    {
                        self.roles[si] = ShardRole::Free;
                        summary.singleton_islands += 1;
                        summary.total_bodies += 1;
                    }
                }
                continue;
            }
            let com_local = if total_volume > 1e-12 {
                weighted_centroid / total_volume
            } else {
                self.shards[valid_shards[0]].local_centroid
            };
            let world_com = self.local_to_world(com_local);
            if !world_com.is_finite() {
                continue;
            }
            let mut parts: Vec<(Vec3, Quat, Shape)> = Vec::with_capacity(hulls.len());
            let mut local_offsets: Vec<Vec3> = Vec::with_capacity(hulls.len());
            let mut local_centroids: Vec<Vec3> = Vec::with_capacity(hulls.len());
            for &(si, hull) in &hulls {
                let delta = (self.shards[si].local_centroid - com_local) * scale;
                parts.push((delta, Quat::IDENTITY, Shape::ConvexHull(hull)));
                local_offsets.push(delta);
                local_centroids.push(self.shards[si].local_centroid);
            }
            let Some(compound) = world.add_compound(&parts) else {
                // Fallback: spawn each shard individually if the compound builder rejects degenerate input.
                for (k, &(si, _)) in hulls.iter().enumerate() {
                    let world_pos = self.local_to_world(self.shards[si].local_centroid);
                    let offset = world_pos - parent_pos;
                    let inherited = parent_linvel + parent_angvel.cross(offset);
                    if self
                        .spawn_free_hull(
                            world,
                            si,
                            world_pos,
                            parent_rot,
                            inherited,
                            Vec3::ZERO,
                            surface,
                            density,
                            user_base.wrapping_add(si as u64),
                        )
                        .is_some()
                    {
                        self.roles[si] = ShardRole::Free;
                        summary.core_shards += 1;
                        summary.total_bodies += 1;
                    }
                    let _ = k;
                }
                continue;
            };
            let total_mass = if (total_volume * density).is_finite() && total_volume * density > 1e-4 {
                total_volume * density
            } else {
                hulls.iter().map(|(si, _)| self.shards[*si].mass.max(0.0)).sum::<f32>().max(1e-4)
            };
            let offset = world_com - parent_pos;
            let inherited = parent_linvel + parent_angvel.cross(offset);
            let chunk_index = self.chunks.len();
            let mut desc = BodyDesc::new(Shape::Compound(compound), world_com).with_surface(surface);
            desc.rot = parent_rot;
            desc.linvel = inherited;
            desc.angvel = parent_angvel;
            desc.density = density;
            desc.mass = Some(total_mass);
            desc.linear_damping = 0.04;
            desc.angular_damping = 0.12;
            desc.ccd = true;
            desc.can_sleep = true;
            desc.user = user_base.wrapping_add(300_000 + chunk_index as u64);
            let body = world.add_body(desc);
            if let Some(imp) = impulse_clean {
                let mut rng = Rng::new(
                    seed_hash(chunk_index, com_local)
                        ^ self.seed
                        ^ (valid_shards.len() as u64).wrapping_mul(0x9E37_79B9),
                );
                let jitter = rng.range(0.9, 1.1);
                let to_chunk = world_com - imp.world_point;
                let dist = to_chunk.length();
                let radial_dir = safe_normalize(to_chunk, imp.direction);
                let falloff = 1.0 / (1.0 + 0.22 * dist);
                let mut delta = imp.direction * (imp.strength * 0.46);
                if imp.radial_spread > 0.0 {
                    delta += radial_dir * (imp.strength * imp.radial_spread * 0.22);
                }
                delta.y += imp.strength * 0.04;
                world.apply_impulse(body, delta * (falloff * jitter) * total_mass, None);
                // Topple torque: horizontal push makes the top lean toward the push direction.
                let dir_h = Vec3::new(imp.direction.x, 0.0, imp.direction.z);
                if dir_h.length_squared() > 1e-6 {
                    let dir_h = dir_h.normalize();
                    let spin_axis = Vec3::Y.cross(dir_h);
                    if let Some(b) = world.body_mut(body) {
                        b.angvel += spin_axis * (imp.strength * 0.28 * jitter);
                    }
                }
                let _ = local_centroids;
            }
            for &si in &valid_shards {
                self.roles[si] = ShardRole::Compound(chunk_index);
            }
            self.chunks.push(DetachedChunk {
                body,
                compound: Some(compound),
                shards: valid_shards.clone(),
                local_offsets,
                mass: total_mass,
                shattered: false,
            });
            summary.compounds += 1;
            summary.total_bodies += 1;
        }

        // 3) Refresh the fixed compound collider for the anchored island so debris/compounds collide with it.
        self.refresh_anchor_collider(world, surface, user_base);
        summary
    }

    fn refresh_anchor_collider(&mut self, world: &mut PhysicsWorld, surface: SurfaceKind, user_base: u64) {
        if let Some(old) = self.anchor_body.take() {
            world.remove_body(old);
        }
        let mut static_indices: Vec<usize> = Vec::new();
        for (i, &is_static) in self.static_mask.iter().enumerate() {
            if is_static {
                static_indices.push(i);
            }
        }
        if static_indices.is_empty() {
            return;
        }
        let scale = Vec3::new(
            if self.transform.scale.x.abs() > 1e-5 { self.transform.scale.x } else { 1.0 },
            if self.transform.scale.y.abs() > 1e-5 { self.transform.scale.y } else { 1.0 },
            if self.transform.scale.z.abs() > 1e-5 { self.transform.scale.z } else { 1.0 },
        );
        let mut parts: Vec<(Vec3, Quat, Shape)> = Vec::with_capacity(static_indices.len());
        for &si in &static_indices {
            let shard = &self.shards[si];
            if shard.hull_points.len() < 4 {
                continue;
            }
            let Some(hull) = world.add_convex_hull(&shard.hull_points) else { continue };
            parts.push((shard.local_centroid * scale, Quat::IDENTITY, Shape::ConvexHull(hull)));
        }
        if parts.is_empty() {
            return;
        }
        let Some(compound) = world.add_compound(&parts) else { return };
        let parent_rot = if self.transform.rot.is_finite() && self.transform.rot.length_squared() > 1e-6 {
            self.transform.rot.normalize()
        } else {
            Quat::IDENTITY
        };
        let mut desc = BodyDesc::new(Shape::Compound(compound), self.transform.pos).with_surface(surface);
        desc.rot = parent_rot;
        desc.fixed = true;
        desc.can_sleep = true;
        desc.layer = 1;
        desc.mask = u32::MAX;
        desc.user = user_base.wrapping_add(900_000);
        self.anchor_body = Some(world.add_body(desc));
    }

    /// Detect ground impacts on falling compound chunks and shatter them into individual convex hulls.
    ///
    /// Feed the `ContactEvent`s collected with `PhysicsWorld::drain_contact_events` after stepping the world.
    pub fn handle_contact_events(
        &mut self,
        world: &mut PhysicsWorld,
        events: &[ContactEvent],
        surface: SurfaceKind,
        density: f32,
        user_base: u64,
    ) -> Vec<StructureShatterEvent> {
        let density = if density.is_finite() && density > 0.0 { density } else { 1000.0 };
        let mut triggers: Vec<(usize, Vec3, f32)> = Vec::new();
        for ev in events {
            if ev.rel_speed < self.config.impact_break_speed || !ev.rel_speed.is_finite() {
                continue;
            }
            let (body_opt, other) = match (ev.a, ev.b) {
                (ColliderRef::Body(b), other) => (Some(b), other),
                (other, ColliderRef::Body(b)) => (Some(b), other),
                _ => (None, ColliderRef::Body(BodyHandle(u32::MAX, 0))),
            };
            let Some(body) = body_opt else { continue };
            // Ground / static environment only (not another shard or the anchored fixed body).
            if !matches!(other, ColliderRef::Static(_) | ColliderRef::Terrain) {
                continue;
            }
            if triggers.iter().any(|(ci, _, _)| *ci < self.chunks.len() && self.chunks[*ci].body == body) {
                continue;
            }
            if let Some(ci) = self.chunks.iter().position(|c| c.body == body && !c.shattered) {
                if !triggers.iter().any(|(idx, _, _)| *idx == ci) {
                    triggers.push((ci, ev.point, ev.rel_speed));
                }
            }
        }
        triggers.sort_by_key(|(ci, _, _)| *ci);
        let mut out = Vec::new();
        for (chunk_index, contact_point, rel_speed) in triggers {
            let Some(chunk) = self.chunks.get(chunk_index).cloned() else { continue };
            if chunk.shattered {
                continue;
            }
            let Some(body_state) = world.body(chunk.body) else {
                if let Some(c) = self.chunks.get_mut(chunk_index) {
                    c.shattered = true;
                }
                continue;
            };
            let body_pos = body_state.pos;
            let body_rot = body_state.rot;
            let body_linvel = body_state.linvel;
            let body_angvel = body_state.angvel;
            world.remove_body(chunk.body);
            if let Some(c) = self.chunks.get_mut(chunk_index) {
                c.shattered = true;
            }

            // Internal bonds of this chunk fracture on secondary contact.
            for bond in &mut self.bonds {
                if bond.a.min(bond.b) < self.roles.len() {
                    let a_in = chunk.shards.contains(&bond.a);
                    let b_in = chunk.shards.contains(&bond.b);
                    if a_in && b_in {
                        bond.broken = true;
                    }
                }
            }

            let mut spawned_bodies = Vec::with_capacity(chunk.shards.len());
            for (k, &shard_index) in chunk.shards.iter().enumerate() {
                let Some(shard) = self.shards.get(shard_index) else { continue };
                let local_offset = chunk.local_offsets.get(k).copied().unwrap_or(Vec3::ZERO);
                let world_offset = body_rot * local_offset;
                let world_pos = body_pos + world_offset;
                if !world_pos.is_finite() {
                    continue;
                }
                let inherited = body_linvel + body_angvel.cross(world_offset);
                let mut rng = Rng::new(seed_hash(shard_index, shard.local_centroid) ^ self.seed ^ 0x5A7C);
                let jitter = rng.range(0.75, 1.25);
                let spin_dir = rng.unit_sphere();
                let radial = safe_normalize(world_pos - contact_point, Vec3::Y);
                let tangent = Vec3::new(rng.range(-1.0, 1.0), rng.range(0.0, 0.7), rng.range(-1.0, 1.0));
                let scatter = (0.95 + 0.30 * rel_speed).clamp(0.8, 4.0) * jitter;
                let delta_vel = radial * scatter + tangent * (scatter * 0.55) + Vec3::Y * (0.60 * scatter);
                let spin = spin_dir * (1.4 + 0.45 * rel_speed) * jitter;
                let Some(spawned) = self.spawn_free_hull(
                    world,
                    shard_index,
                    world_pos,
                    body_rot,
                    inherited + delta_vel,
                    body_angvel + spin,
                    surface,
                    density,
                    user_base.wrapping_add(shard_index as u64),
                ) else {
                    continue;
                };
                spawned_bodies.push(spawned.body);
                self.roles[shard_index] = ShardRole::Free;
            }
            out.push(StructureShatterEvent {
                chunk_index,
                point: contact_point,
                rel_speed,
                shard_indices: chunk.shards.clone(),
                bodies: spawned_bodies,
            });
        }
        out
    }

    /// Current world pose of one shard (anchored static, in a compound body, or free convex hull body).
    pub fn shard_world_pose(&self, world: &PhysicsWorld, shard_index: usize) -> Option<ShardWorldPose> {
        let shard = self.shards.get(shard_index)?;
        match self.roles.get(shard_index).copied().unwrap_or(ShardRole::Intact) {
            ShardRole::Intact | ShardRole::Static | ShardRole::PendingCore | ShardRole::PendingIsland(_) => {
                Some(ShardWorldPose {
                    pos: self.local_to_world(shard.local_centroid),
                    rot: self.transform.rot,
                    anchored: self.roles.get(shard_index).copied() == Some(ShardRole::Static)
                        || !self.impacted,
                    in_compound: false,
                })
            }
            ShardRole::Compound(ci) => {
                let chunk = self.chunks.get(ci)?;
                if chunk.shattered {
                    return None;
                }
                let k = chunk.shards.iter().position(|&s| s == shard_index)?;
                let body = world.body(chunk.body)?;
                let local_offset = chunk.local_offsets.get(k).copied().unwrap_or(Vec3::ZERO);
                Some(ShardWorldPose {
                    pos: body.pos + body.rot * local_offset,
                    rot: body.rot,
                    anchored: false,
                    in_compound: true,
                })
            }
            ShardRole::Free => {
                let entry = self.free_bodies.iter().find(|e| e.shard_index == shard_index)?;
                let body = world.body(entry.body)?;
                Some(ShardWorldPose {
                    pos: body.pos,
                    rot: body.rot,
                    anchored: false,
                    in_compound: false,
                })
            }
        }
    }
}
