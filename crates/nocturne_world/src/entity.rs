//! Deterministic generational entity storage with dense typed component columns.
//!
//! Decision: keep `World` dependency-free (no `hecs`/`bevy_ecs`). A slot map with
//! a dense `SparseSet<T>` per built-in component is small, deterministic, and easy
//! to serialise for command/script workflows. Archetype ECS crates can be adopted
//! later only if archetype-scale query counts demand them.

use std::fmt;

use glam::{Quat, Vec3};

use crate::anim_player::AnimPlayer;

/// A stable handle to a spawned entity. Reusing a slot bumps its generation, so a
/// stale handle is rejected instead of addressing the new occupant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId {
    pub index: u32,
    pub generation: u32,
}

impl EntityId {
    pub const fn new(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }
}

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.index, self.generation)
    }
}

/// Dense typed component column keyed by entity slot index.
#[derive(Clone, Debug)]
pub struct SparseSet<T> {
    sparse: Vec<Option<u32>>,
    dense: Vec<T>,
    entities: Vec<u32>,
}

impl<T> Default for SparseSet<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SparseSet<T> {
    pub fn new() -> Self {
        Self { sparse: Vec::new(), dense: Vec::new(), entities: Vec::new() }
    }

    fn ensure_sparse(&mut self, index: usize) {
        if self.sparse.len() <= index {
            self.sparse.resize(index + 1, None);
        }
    }

    pub fn insert(&mut self, index: u32, value: T) -> Option<T> {
        let idx = index as usize;
        self.ensure_sparse(idx);
        if let Some(dense_idx) = self.sparse[idx] {
            let old = std::mem::replace(&mut self.dense[dense_idx as usize], value);
            return Some(old);
        }
        let dense_idx = self.dense.len() as u32;
        self.dense.push(value);
        self.entities.push(index);
        self.sparse[idx] = Some(dense_idx);
        None
    }

    pub fn get(&self, index: u32) -> Option<&T> {
        let dense_idx = (*self.sparse.get(index as usize)?)?;
        self.dense.get(dense_idx as usize)
    }

    pub fn get_mut(&mut self, index: u32) -> Option<&mut T> {
        let dense_idx = (*self.sparse.get(index as usize)?)?;
        self.dense.get_mut(dense_idx as usize)
    }

    pub fn remove(&mut self, index: u32) -> Option<T> {
        let idx = index as usize;
        let dense_idx = self.sparse.get_mut(idx).and_then(|slot| slot.take())? as usize;
        let removed = self.dense.swap_remove(dense_idx);
        let _ = self.entities.swap_remove(dense_idx);
        if dense_idx < self.entities.len() {
            let moved = self.entities[dense_idx];
            if let Some(slot) = self.sparse.get_mut(moved as usize) {
                *slot = Some(dense_idx as u32);
            }
        }
        Some(removed)
    }

    pub fn contains(&self, index: u32) -> bool {
        self.sparse.get(index as usize).and_then(|s| *s).is_some()
    }

    pub fn len(&self) -> usize {
        self.dense.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dense.is_empty()
    }

    pub fn clear(&mut self) {
        self.sparse.clear();
        self.dense.clear();
        self.entities.clear();
    }

    /// Entries sorted by entity slot index so iteration is independent of swap-remove history.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        let mut order: Vec<usize> = (0..self.entities.len()).collect();
        order.sort_by_key(|&i| self.entities[i]);
        order.into_iter().map(move |i| (self.entities[i], &self.dense[i]))
    }

    /// Mutable entries sorted by entity slot index. Reorders the dense column once so
    /// the returned iterator borrows the dense slice directly (safe, no `unsafe`).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (u32, &mut T)> + '_ {
        let entities_old = std::mem::take(&mut self.entities);
        let dense_old = std::mem::take(&mut self.dense);
        let mut pairs: Vec<(u32, T)> = entities_old.into_iter().zip(dense_old).collect();
        pairs.sort_by_key(|(index, _)| *index);
        let n = pairs.len();
        let mut entities = Vec::with_capacity(n);
        let mut dense = Vec::with_capacity(n);
        self.sparse.clear();
        for (dense_idx, (index, value)) in pairs.into_iter().enumerate() {
            self.ensure_sparse(index as usize);
            self.sparse[index as usize] = Some(dense_idx as u32);
            entities.push(index);
            dense.push(value);
        }
        self.entities = entities;
        self.dense = dense;
        self.entities.iter().copied().zip(self.dense.iter_mut())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Name(pub String);

impl Name {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self { pos: Vec3::ZERO, rot: Quat::IDENTITY, scale: Vec3::ONE };

    pub const fn new(pos: Vec3, rot: Quat, scale: Vec3) -> Self {
        Self { pos, rot, scale }
    }

    pub const fn from_pos(pos: Vec3) -> Self {
        Self { pos, rot: Quat::IDENTITY, scale: Vec3::ONE }
    }

    pub fn is_finite(&self) -> bool {
        self.pos.is_finite()
            && self.rot.is_finite()
            && self.scale.is_finite()
            && self.rot.length_squared() > 1.0e-12
            && self.scale.x > 0.0
            && self.scale.y > 0.0
            && self.scale.z > 0.0
    }

    pub fn matrix(&self) -> glam::Mat4 {
        glam::Mat4::from_scale_rotation_translation(self.scale, self.rot, self.pos)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub half_extents: Vec3,
}

impl Bounds {
    pub const fn new(half_extents: Vec3) -> Self {
        Self { half_extents }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags(pub Vec<String>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kind(pub String);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Velocity(pub Vec3);

#[derive(Clone, Debug, PartialEq)]
pub struct LightNode {
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
    pub casts_shadow: bool,
}

impl Default for LightNode {
    fn default() -> Self {
        Self { color: [1.0, 1.0, 1.0], intensity: 1.0, radius: 10.0, casts_shadow: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshRef(pub String);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColliderRef(pub String);

/// Backwards-compatible aliases matching the roadmap vocabulary.
pub type LightComponent = LightNode;
pub type TagSet = Tags;

/// Marker implemented by every component stored in a typed [`World`] column.
pub trait Component: Sized + 'static {
    fn insert_column(self, world: &mut World, index: u32);
    fn get_column(world: &World, index: u32) -> Option<&Self>;
    fn get_column_mut(world: &mut World, index: u32) -> Option<&mut Self>;
    fn remove_column(world: &mut World, index: u32) -> Option<Self>;
}

macro_rules! impl_component {
    ($ty:ty, $field:ident) => {
        impl Component for $ty {
            fn insert_column(self, world: &mut World, index: u32) {
                world.$field.insert(index, self);
            }
            fn get_column(world: &World, index: u32) -> Option<&Self> {
                world.$field.get(index)
            }
            fn get_column_mut(world: &mut World, index: u32) -> Option<&mut Self> {
                world.$field.get_mut(index)
            }
            fn remove_column(world: &mut World, index: u32) -> Option<Self> {
                world.$field.remove(index)
            }
        }
    };
}

impl_component!(Name, names);
impl_component!(Transform, transforms);
impl_component!(Bounds, bounds);
impl_component!(Tags, tags);
impl_component!(Kind, kinds);
impl_component!(Velocity, velocities);
impl_component!(LightNode, lights);
impl_component!(MeshRef, meshes);
impl_component!(ColliderRef, colliders);
impl_component!(AnimPlayer, anim_players);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    generation: u32,
    alive: bool,
}

/// Deterministic generational world: sorted-slot iteration, dense component columns.
#[derive(Clone, Debug, Default)]
pub struct World {
    slots: Vec<Slot>,
    free: Vec<u32>,
    names: SparseSet<Name>,
    transforms: SparseSet<Transform>,
    bounds: SparseSet<Bounds>,
    tags: SparseSet<Tags>,
    kinds: SparseSet<Kind>,
    velocities: SparseSet<Velocity>,
    lights: SparseSet<LightNode>,
    meshes: SparseSet<MeshRef>,
    colliders: SparseSet<ColliderRef>,
    anim_players: SparseSet<AnimPlayer>,
}

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    /// Spawn an entity, reusing the lowest-cost freed slot (LIFO) and bumping generation.
    pub fn spawn(&mut self) -> EntityId {
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.alive = true;
            slot.generation = slot.generation.wrapping_add(1).max(1);
            EntityId::new(index, slot.generation)
        } else {
            let index = self.slots.len() as u32;
            self.slots.push(Slot { generation: 1, alive: true });
            EntityId::new(index, 1)
        }
    }

    /// Remove an entity and every component attached to its slot. Stale ids are ignored.
    pub fn despawn(&mut self, id: EntityId) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        let index = id.index;
        self.slots[index as usize].alive = false;
        let _ = self.names.remove(index);
        let _ = self.transforms.remove(index);
        let _ = self.bounds.remove(index);
        let _ = self.tags.remove(index);
        let _ = self.kinds.remove(index);
        let _ = self.velocities.remove(index);
        let _ = self.lights.remove(index);
        let _ = self.meshes.remove(index);
        let _ = self.colliders.remove(index);
        let _ = self.anim_players.remove(index);
        self.free.push(index);
        true
    }

    pub fn is_alive(&self, id: EntityId) -> bool {
        self.slots
            .get(id.index as usize)
            .map(|s| s.alive && s.generation == id.generation)
            .unwrap_or(false)
    }

    /// Current generation of a slot even when dead; `None` if the index was never used.
    pub fn generation_of(&self, index: u32) -> Option<u32> {
        self.slots.get(index as usize).map(|s| s.generation)
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn free_slot_count(&self) -> usize {
        self.free.len()
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.alive).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Alive entity ids in ascending slot order (deterministic).
    pub fn iter(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.slots.iter().enumerate().filter_map(|(i, s)| {
            s.alive.then_some(EntityId::new(i as u32, s.generation))
        })
    }

    pub fn insert<T: Component>(&mut self, id: EntityId, component: T) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        component.insert_column(self, id.index);
        true
    }

    pub fn get<T: Component>(&self, id: EntityId) -> Option<&T> {
        if !self.is_alive(id) {
            return None;
        }
        T::get_column(self, id.index)
    }

    pub fn get_mut<T: Component>(&mut self, id: EntityId) -> Option<&mut T> {
        if !self.is_alive(id) {
            return None;
        }
        T::get_column_mut(self, id.index)
    }

    pub fn remove<T: Component>(&mut self, id: EntityId) -> Option<T> {
        if !self.is_alive(id) {
            return None;
        }
        T::remove_column(self, id.index)
    }

    /// Attach (or replace) an [`AnimPlayer`] on a live entity.
    pub fn set_anim_player(&mut self, id: EntityId, player: AnimPlayer) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        self.anim_players.insert(id.index, player);
        true
    }

    /// Borrow the entity's [`AnimPlayer`], if present.
    pub fn anim_player(&self, id: EntityId) -> Option<&AnimPlayer> {
        if !self.is_alive(id) {
            return None;
        }
        self.anim_players.get(id.index)
    }

    /// Mutably borrow the entity's [`AnimPlayer`], if present.
    pub fn anim_player_mut(&mut self, id: EntityId) -> Option<&mut AnimPlayer> {
        if !self.is_alive(id) {
            return None;
        }
        self.anim_players.get_mut(id.index)
    }

    /// Remove and return the entity's [`AnimPlayer`], if present.
    pub fn remove_anim_player(&mut self, id: EntityId) -> Option<AnimPlayer> {
        if !self.is_alive(id) {
            return None;
        }
        self.anim_players.remove(id.index)
    }

    /// Iterate every live entity with an [`AnimPlayer`] in deterministic slot order.
    pub fn anim_players_iter(&self) -> impl Iterator<Item = (EntityId, &AnimPlayer)> + '_ {
        self.anim_players.iter().filter_map(move |(index, player)| {
            let slot = self.slots.get(index as usize)?;
            slot.alive
                .then_some((EntityId::new(index, slot.generation), player))
        })
    }

    /// Mutably iterate every live entity with an [`AnimPlayer`] in deterministic slot order.
    pub fn anim_players_iter_mut(
        &mut self,
    ) -> impl Iterator<Item = (EntityId, &mut AnimPlayer)> + '_ {
        let slots = &self.slots;
        self.anim_players
            .iter_mut()
            .filter_map(move |(index, player)| {
                let slot = slots.get(index as usize)?;
                slot.alive
                    .then_some((EntityId::new(index, slot.generation), player))
            })
    }

    /// Fixed-step semi-implicit Euler position integration over entities with Velocity + Transform.
    /// Iterates slots in ascending index order so results are independent of spawn/despawn history.
    pub fn integrate_velocity(&mut self, dt: f32) -> usize {
        let mut moved = 0usize;
        for i in 0..self.slots.len() {
            if !self.slots[i].alive {
                continue;
            }
            let index = i as u32;
            let Some(velocity) = self.velocities.get(index).copied() else {
                continue;
            };
            let Some(transform) = self.transforms.get_mut(index) else {
                continue;
            };
            transform.pos += velocity.0 * dt;
            moved += 1;
        }
        moved
    }

    pub fn stats(&self) -> WorldStats {
        WorldStats {
            entities: self.len(),
            slots: self.slots.len(),
            free_slots: self.free.len(),
            names: self.names.len(),
            transforms: self.transforms.len(),
            bounds: self.bounds.len(),
            tags: self.tags.len(),
            kinds: self.kinds.len(),
            velocities: self.velocities.len(),
            lights: self.lights.len(),
            meshes: self.meshes.len(),
            colliders: self.colliders.len(),
            anim_players: self.anim_players.len(),
        }
    }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldStats {
    pub entities: usize,
    pub slots: usize,
    pub free_slots: usize,
    pub names: usize,
    pub transforms: usize,
    pub bounds: usize,
    pub tags: usize,
    pub kinds: usize,
    pub velocities: usize,
    pub lights: usize,
    pub meshes: usize,
    pub colliders: usize,
    pub anim_players: usize,
}

impl WorldStats {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"entities\":{},\"slots\":{},\"free_slots\":{},\"names\":{},\"transforms\":{},\"bounds\":{},\"tags\":{},\"kinds\":{},\"velocities\":{},\"lights\":{},\"meshes\":{},\"colliders\":{},\"anim_players\":{}}}",
            self.entities,
            self.slots,
            self.free_slots,
            self.names,
            self.transforms,
            self.bounds,
            self.tags,
            self.kinds,
            self.velocities,
            self.lights,
            self.meshes,
            self.colliders,
            self.anim_players
        )
    }
}
