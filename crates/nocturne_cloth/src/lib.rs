//! Hybrid real-time cloth simulation crate combining a fast sub-stepped XPBD solver
//! with a fused, batched NVIDIA NeDO learned-optimizer GPU solver (Apache-2.0).

pub mod archetypes;
pub mod body;
pub mod gpu_nedo;
pub mod material;
pub mod mesh;
pub mod model;
pub mod nedo;
pub mod weights;
pub mod wind;
pub mod world;
pub mod xpbd;

pub use body::BodyCollider;
pub use material::ClothMaterial;
pub use mesh::{build_cylinder_skirt, build_grid_cloth, pack_double_sided_mesh, update_double_sided_mesh, ClothMesh};
pub use model::{
    measure_cloth, project_clearance, ClothConfig, ClothMetrics, ClothModel, Control, InitMode,
    PhysicsParams,
};
pub use weights::{History, MeshGraph, NeDoWeights, OptScratch};
pub use wind::WindField;
pub use world::{ClothBackend, ClothDesc, ClothHandle, ClothWorld};
pub use xpbd::XpbdSolver;

/// Crate version reported in diagnostics.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
