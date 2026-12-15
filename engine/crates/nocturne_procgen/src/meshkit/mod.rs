//! Mesh primitives, mesh operations and the Kestrel Range prop kit. OWNER: mesh kit + level layout agent.
//!
//! - `core`: Xf transform chain, MeshExt (shading, tangents, colour, UV, AO, subdivision, displacement), triangulation
//! - `prims`: box/bevel box/lathe family/sweep/extrude/stairs/arch/beams/corrugated/lattice
//! - `part`: `Part` assembly builder, `Piece` (static kit piece) and `Assembly` (multi-part object) output types
//! - `ao`: BVH hemisphere-ray vertex AO bake
//! - `kit`: the actual models (architecture, equipment, nature, toybox props, machines, weapons)

pub mod ao;
pub mod core;
pub mod kit;
pub mod part;
pub mod prims;

pub use self::core::{MeshExt, Mesh, Xf};
pub use self::part::{AsmPart, Assembly, Detail, Part, Piece, PieceMesh};
pub use self::prims::*;
