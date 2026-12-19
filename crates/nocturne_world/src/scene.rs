//! Unified data-driven scene description and deterministic snapshot round-trip.

use glam::Vec3;

use crate::anim_player::AnimPlayer;
use crate::entity::{
    Bounds, ColliderRef, EntityId, Kind, LightNode, MeshRef, Name, Tags, Transform, Velocity, World,
};

/// One entity in a [`SceneDesc`]. Optional fields preserve component presence exactly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntitySpec {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub transform: Option<Transform>,
    pub velocity: Option<Vec3>,
    pub bounds: Option<Vec3>,
    pub tags: Option<Vec<String>>,
    pub light: Option<LightNode>,
    pub mesh: Option<String>,
    pub collider: Option<String>,
    pub anim_player: Option<AnimPlayer>,
}

impl EntitySpec {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    pub fn with_transform(mut self, transform: Transform) -> Self {
        self.transform = Some(transform);
        self
    }

    pub fn with_anim_player(mut self, player: AnimPlayer) -> Self {
        self.anim_player = Some(player);
        self
    }
}

/// Complete world description that can be applied and snapshotted without losing components.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneDesc {
    pub name: String,
    pub seed: u64,
    pub time_of_day: f32,
    pub entities: Vec<EntitySpec>,
}

impl Default for SceneDesc {
    fn default() -> Self {
        Self { name: String::new(), seed: 0, time_of_day: 12.0, entities: Vec::new() }
    }
}

impl SceneDesc {
    pub fn new(name: impl Into<String>, seed: u64) -> Self {
        Self { name: name.into(), seed, time_of_day: 12.0, entities: Vec::new() }
    }

    pub fn with_time_of_day(mut self, hours: f32) -> Self {
        self.time_of_day = hours;
        self
    }

    pub fn push(&mut self, spec: EntitySpec) {
        self.entities.push(spec);
    }

    /// Spawn every described entity into `world` in declaration order and return their ids.
    pub fn apply_to(&self, world: &mut World) -> Vec<EntityId> {
        let mut ids = Vec::with_capacity(self.entities.len());
        for spec in &self.entities {
            let id = world.spawn();
            if let Some(name) = &spec.name {
                world.insert(id, Name(name.clone()));
            }
            if let Some(kind) = &spec.kind {
                world.insert(id, Kind(kind.clone()));
            }
            if let Some(transform) = spec.transform {
                world.insert(id, transform);
            }
            if let Some(velocity) = spec.velocity {
                world.insert(id, Velocity(velocity));
            }
            if let Some(bounds) = spec.bounds {
                world.insert(id, Bounds::new(bounds));
            }
            if let Some(tags) = &spec.tags {
                world.insert(id, Tags(tags.clone()));
            }
            if let Some(light) = &spec.light {
                world.insert(id, light.clone());
            }
            if let Some(mesh) = &spec.mesh {
                world.insert(id, MeshRef(mesh.clone()));
            }
            if let Some(collider) = &spec.collider {
                world.insert(id, ColliderRef(collider.clone()));
            }
            if let Some(player) = &spec.anim_player {
                world.set_anim_player(id, player.clone());
            }
            ids.push(id);
        }
        ids
    }

    /// Snapshot the world in deterministic ascending slot order.
    pub fn snapshot(world: &World) -> Self {
        let mut entities = Vec::with_capacity(world.len());
        for id in world.iter() {
            let spec = EntitySpec {
                name: world.get::<Name>(id).map(|n| n.0.clone()),
                kind: world.get::<Kind>(id).map(|k| k.0.clone()),
                transform: world.get::<Transform>(id).copied(),
                velocity: world.get::<Velocity>(id).map(|v| v.0),
                bounds: world.get::<Bounds>(id).map(|b| b.half_extents),
                tags: world.get::<Tags>(id).map(|t| t.0.clone()),
                light: world.get::<LightNode>(id).cloned(),
                mesh: world.get::<MeshRef>(id).map(|m| m.0.clone()),
                collider: world.get::<ColliderRef>(id).map(|c| c.0.clone()),
                anim_player: world.anim_player(id).cloned(),
            };
            entities.push(spec);
        }
        Self { name: String::new(), seed: 0, time_of_day: 12.0, entities }
    }

    /// Snapshot into a named scene preserving metadata (name/seed/time_of_day).
    pub fn snapshot_named(&self, world: &World) -> Self {
        let mut out = Self::snapshot(world);
        out.name = self.name.clone();
        out.seed = self.seed;
        out.time_of_day = self.time_of_day;
        out
    }
}
