//! Mesh primitives, mesh operations and the generic part-assembly builder.
//!
//! - `core`: Xf transform chain, MeshExt (shading, tangents, colour, UV, AO, subdivision, displacement), triangulation
//! - `prims`: box/bevel box/lathe family/sweep/extrude/stairs/arch/beams/corrugated/lattice
//! - `part`: `Part` assembly builder, `Piece` (static kit piece) and `Assembly` (multi-part object) output types,
//!   generic over the material key type so games can choose their own material vocabulary
//! - `ao`: BVH hemisphere-ray vertex AO bake

pub mod ao;
pub mod core;
pub mod part;
pub mod prims;

pub use self::core::{MeshExt, Mesh, Xf};
pub use self::part::{AsmPart, Assembly, Detail, Part, Piece, PieceMesh};
pub use self::prims::*;
