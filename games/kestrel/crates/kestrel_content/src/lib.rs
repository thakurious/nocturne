//! kestrel_content: Kestrel Range level layout, material recipes, and themed procedural mesh kits.
//!
//! Built strictly on top of the generic engine tools in `nocturne_procgen` (noise, terrain, scatter, mesh primitives,
//! texture synthesis kit, and the generic level-description contract re-exported here as `types`).

pub mod kit;
pub mod level;
pub mod materials;

pub use level::generate_level;
pub use nocturne_procgen::types;
pub use nocturne_procgen::types::*;
