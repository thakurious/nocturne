//! nocturne_rig: universal any-topology skeleton, Geodesic Voxel Binding,
//! rigid-plate locking, GLB skin exporter, and automated Mesh + 12-Pose
//! Deformation Stress QA.
//!
//! Pure Rust, zero `unsafe`, deterministic; shared contracts come from
//! `nocturne_core`.
//!
//! - [`skeleton`]: `JointRole`, `SwingTwistLimit`, `JointDesc`, `SocketDesc`,
//!   `Skeleton` (+ humanoid warrior / winged quadruped wyvern templates) and
//!   GPU-matched `DualQuat` math.
//! - [`gvb`]: Geodesic Voxel Binding, rigid island locking and layered
//!   garment weight transfer.
//! - [`qa`]: mesh topology QA and 12-pose deformation stress QA.
//! - [`glb_export`]: clean glTF 2.0 binary `.glb` rigged exporter with
//!   embedded PNG PBR textures.
//! - [`fit`]: anatomical landmark skeleton fitting for real sculpted hero
//!   meshes (humanoid warrior and winged quadruped wyvern).

pub mod fit;
pub mod glb_export;
pub mod gvb;
pub mod qa;
pub mod skeleton;

pub use fit::{fit_humanoid_warrior_to_mesh, fit_winged_quadruped_wyvern_to_mesh, HeroFitConfig};
pub use glb_export::{export_rigged_glb, GlbPbrMaterial, RiggedGlbPart};
pub use gvb::{
    bind_geodesic_voxel, enforce_jaw_separation, transfer_weights_from_body,
    unify_uv_seam_weights, uv_seam_groups, BindConfig, RigidIslandRule, SkinWeights,
    SEAM_WELD_EPS,
};
pub use qa::{
    verify_mesh_topology, verify_rig_deformation, DeformationQaConfig, DeformationQaReport,
    MeshQaReport, PoseQaReport,
};
pub use skeleton::{DualQuat, JointDesc, JointRole, Skeleton, SocketDesc, SwingTwistLimit};
