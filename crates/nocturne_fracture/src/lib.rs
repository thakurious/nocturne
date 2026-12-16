//! Deterministic 3D Voronoi volumetric mesh fracture and convex-shard destruction.
//!
//! Splits closed convex `MeshData` (boxes, pillars, walls, crates, convex hulls) into watertight
//! convex Voronoi shards with preserved exterior UVs, chipped/creased interior fracture relief,
//! planar-projected interior UVs, exact signed-tetrahedron volume/centroid/mass, shard connectivity
//! and ground-anchor support graphs with compound-body toppling/secondary shattering, hollow-shell
//! plank fracture, general concave triangle-mesh plane slicing, and live `nocturne_physics` bodies.

pub mod concave;
pub mod config;
pub mod destructible;
pub mod graph;
pub mod hollow;
mod relief;
pub mod shard;
pub mod voronoi;

pub use concave::{
    fracture_concave_mesh, slice_mesh_by_plane, ConcaveFractureResult, ConcavePiece,
};
pub use config::{FractureMode, FractureOptions};
pub use destructible::{spawn_fracture_shards, ImpactImpulse, SpawnedShard};
pub use graph::{
    DetachedChunk, FractureBond, FractureStructure, FreeShardBody, ImpactReport, ShardWorldPose,
    SpawnSummary, StructureConfig, StructureShatterEvent, WallAnchor,
};
pub use hollow::{fracture_hollow_box, fracture_hollow_box_with_options};
pub use shard::{FractureResult, FractureShard, ShardContact};
pub use voronoi::{
    box_mesh, fracture_box, fracture_box_with_options, fracture_mesh, fracture_mesh_with_options,
    FracturePattern,
};
