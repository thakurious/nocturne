//! nocturne_procgen: every mesh, texture and placement in Kestrel Range, generated from a seed.
//! See docs/ARCHITECTURE.md section 5.3.
//!
//! Module ownership:
//!   noise, terrain, texgen, scatter  -> "terrain + materials" owner
//!   meshkit, level                   -> "mesh kit + level layout" owner
//!   types                            -> frozen contract (additive changes only, report them)

pub mod level;
pub mod meshkit;
pub mod noise;
pub mod scatter;
pub mod terrain;
pub mod texgen;
pub mod types;

pub use level::generate_level;
pub use types::*;
