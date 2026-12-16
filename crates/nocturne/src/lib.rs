//! nocturne: the single facade crate for games built on the Nocturne engine.
//!
//! Future games depend only on `nocturne` and import `nocturne::prelude::*`; each subsystem is
//! re-exported under its own module name so focused code can still reach `nocturne::render`,
//! `nocturne::world`, `nocturne::physics` and so on.

pub use nocturne_core as core;
pub use nocturne_world as world;

pub use nocturne_physics as physics;
pub use nocturne_audio as audio;
pub use nocturne_procgen as procgen;
pub use nocturne_ai as ai;
pub use nocturne_render as render;
pub use nocturne_asset as asset;
pub use nocturne_ui as ui;
pub use nocturne_gameplay as gameplay;
pub use nocturne_terrain as terrain;
pub use nocturne_foliage as foliage;
pub use nocturne_platform as platform;
pub use nocturne_app as app;
pub use nocturne_cloth as cloth;
pub use nocturne_fracture as fracture;
pub use nocturne_vehicle as vehicle;
pub use nocturne_rig as rig;
pub use nocturne_anim as anim;

pub use glam;

/// Clean game hook trait. A minimal game only needs `name` and `tick`; command handling defaults
/// to the world crate's validated JSON command bus.
pub trait Game {
    fn name(&self) -> &str;

    fn tick(&mut self, world: &mut nocturne_world::World, dt: f32);

    fn on_command(
        &mut self,
        world: &mut nocturne_world::World,
        cmd_json: &str,
    ) -> nocturne_world::CommandResult {
        nocturne_world::handle_command_json(world, cmd_json)
    }
}

/// Essential types for writing a game against Nocturne.
pub mod prelude {
    pub use crate::core::time::FixedStep;
    pub use crate::foliage::FoliageBlueprint;
    pub use crate::render::{
        Camera, Environment, QualityPreset, RenderFrame, RenderSettings,
    };
    pub use crate::terrain::{TerrainBlueprint, WorldTerrain};
    pub use crate::world::{
        CommandBus, EntityId, Transform, World,
    };
    pub use crate::Game;
    pub use glam::{Mat4, Quat, Vec2, Vec3};
}
