//! nocturne_procgen: deterministic procedural content for any 3D game, generated from a seed.
//! Noise and fractals, heightfield terrain with erosion, Poisson scatter, mesh primitives/builder, the PBR
//! texture-synthesis toolkit and a generic level-description contract (`types`).
//! See docs/ARCHITECTURE.md section 5.3.
//!
//! Module ownership:
//!   noise, terrain, texgen, scatter  -> "terrain + materials" owner
//!   meshkit, types                   -> "mesh kit + level layout" owner

#![allow(unused_mut)]

pub mod arch;
pub mod building;
pub mod city_plan;
pub mod grammar;
pub mod interior;
pub mod meshkit;
pub mod noise;
pub mod scatter;
pub mod settlement;
pub mod terrain;
pub mod texgen;
pub mod types;
pub mod wfc3d;

pub use city_plan::*;
pub use types::*;
