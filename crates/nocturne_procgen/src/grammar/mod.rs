//! Universal blueprint-over-grammar architectural engine.
//!
//! One theme-agnostic data-driven pipeline turns a `SiteBlueprint` plus a terrain height query
//! into GPU-instancing-ready cities, citadels and arenas with modular kit meshes, reusable
//! instances, terrain-conforming unique meshes, enterable hero interiors, colliders, lights,
//! banner anchors and walk waypoints.

pub mod blueprint;
pub mod building;
pub mod city;
pub mod facade;
pub mod presets;
pub mod props;

pub use blueprint::*;
pub use city::*;
pub use presets::{
    cyberpunk_materials, cyberpunk_metropolis_500m, fantasy_kingdom_500m, fantasy_materials,
    gothic_arena_materials, gothic_sanctuary_arena_100m,
};
