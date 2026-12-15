//! Simulated rigid objects owned by the sim: dynamic props, debris and grenades. Each one is a physics body whose
//! `user` field carries the entity id; bodies are looked up by slot through `Ents::by_slot`.

use glam::{Quat, Vec3};
use kestrel_proto::Model;
use nocturne_core::Obb;
use nocturne_physics::BodyHandle;
use std::collections::HashMap;

pub const LAYER_DEFAULT: u32 = 1;
/// Body held by the Grav Gauntlet: collides with the world, does not collide with the player capsule.
pub const LAYER_HELD: u32 = 2;
/// Small debris: collides with the world and props, never with other debris, never blocks the player.
pub const LAYER_DEBRIS: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EntKind {
    /// Index into `LevelDesc::prop_defs`.
    Prop { def: u16 },
    Debris { model: Model },
    Grenade { fuse: f32, by_player: bool },
}

#[derive(Clone, Debug)]
pub struct Ent {
    pub id: u32,
    pub body: BodyHandle,
    pub kind: EntKind,
    pub health: f32,
    pub max_health: f32,
    pub mass: f32,
    pub frozen: bool,
    /// Mass properties stashed while frozen (inv_mass, inv_inertia_local).
    pub saved_inv: (f32, Vec3),
    /// Seconds until an explosive prop detonates (primed by damage), and who started the chain.
    pub fuse: Option<f32>,
    pub fuse_by_player: bool,
    /// Seconds the body still counts as "thrown by the player" (damage attribution for machine hits).
    pub thrown: f32,
    /// Cooldown before this body can hurt a machine again.
    pub hit_cd: f32,
    pub age: f32,
    pub asleep_time: f32,
    pub stamped: Option<Obb>,
    pub held: bool,
    /// Breakage queued by damage (processed once per tick).
    pub doomed: bool,
}

#[derive(Default)]
pub struct Ents {
    pub slab: Vec<Option<Ent>>,
    free: Vec<u32>,
    /// body slot index -> slab index + 1 (0 = none)
    by_slot: Vec<u32>,
    by_id: HashMap<u32, u32>,
    pub live: u32,
}

impl Ents {
    pub fn insert(&mut self, e: Ent) -> usize {
        let idx = if let Some(i) = self.free.pop() {
            self.slab[i as usize] = Some(e.clone());
            i as usize
        } else {
            self.slab.push(Some(e.clone()));
            self.slab.len() - 1
        };
        let slot = e.body.0 as usize;
        if self.by_slot.len() <= slot {
            self.by_slot.resize(slot + 1, 0);
        }
        self.by_slot[slot] = idx as u32 + 1;
        self.by_id.insert(e.id, idx as u32);
        self.live += 1;
        idx
    }
    pub fn remove(&mut self, idx: usize) -> Option<Ent> {
        let e = self.slab.get_mut(idx)?.take()?;
        if let Some(s) = self.by_slot.get_mut(e.body.0 as usize) {
            if *s == idx as u32 + 1 {
                *s = 0;
            }
        }
        self.by_id.remove(&e.id);
        self.free.push(idx as u32);
        self.live -= 1;
        Some(e)
    }
    pub fn clear(&mut self) {
        self.slab.clear();
        self.free.clear();
        self.by_slot.clear();
        self.by_id.clear();
        self.live = 0;
    }
    /// Slab index for a body handle (checks the entity really owns that handle generation).
    pub fn idx_of_body(&self, h: BodyHandle) -> Option<usize> {
        let i = *self.by_slot.get(h.0 as usize)?;
        if i == 0 {
            return None;
        }
        let e = self.slab[i as usize - 1].as_ref()?;
        (e.body == h).then_some(i as usize - 1)
    }
    pub fn idx_of_id(&self, id: u32) -> Option<usize> {
        self.by_id.get(&id).map(|&i| i as usize)
    }
    pub fn get(&self, idx: usize) -> Option<&Ent> {
        self.slab.get(idx)?.as_ref()
    }
    pub fn get_mut(&mut self, idx: usize) -> Option<&mut Ent> {
        self.slab.get_mut(idx)?.as_mut()
    }
    pub fn iter(&self) -> impl Iterator<Item = (usize, &Ent)> {
        self.slab.iter().enumerate().filter_map(|(i, e)| e.as_ref().map(|e| (i, e)))
    }
    pub fn count_props(&self) -> u32 {
        self.iter().filter(|(_, e)| matches!(e.kind, EntKind::Prop { .. })).count() as u32
    }
}

pub fn yaw_rot(yaw: f32) -> Quat {
    Quat::from_rotation_y(-yaw)
}
