//! nocturne_physics: 3D rigid-body physics behind a clean engine API, plus a kinematic character controller.
//!
//! The public API of this crate is stable and deliberately backend-agnostic: `rapier3d` is a private
//! dependency whose types never appear in any `pub` item. Conventions: +Y up, metres/kg/seconds,
//! right-handed. Capsule axis = local Y; `half_height` is the half-length of the capsule's core segment
//! (excluding the hemispheres).

mod geom;
mod math;
pub mod query;
pub mod shape;
mod terrain;
mod world;

pub mod testkit;
pub mod body;
pub mod character;
pub mod joint;
pub mod ragdoll;

pub use body::{Body, BodyDesc, BodyHandle, StaticHandle, LAYER_DEFAULT};
pub use character::{CharacterController, CharacterState};
pub use shape::{CompoundHandle, HullHandle, Shape, TriMeshHandle};
pub use world::{
    ColliderRef, ContactEvent, ContactEventConfig, PhysicsStats, PhysicsWorld, QueryFilter, RayHit,
    SolverConfig,
};
pub use joint::{
    angular_motor_target_angles, AngularLimits, AngularPdMotor, JointDesc, JointHandle, JointMotor,
};
pub use query::{sweep_blade_against_hurtboxes, BladeHit, HurtboxCapsule, Penetration};
pub use ragdoll::{ActiveRagdollChain, RagdollChainConfig};

#[cfg(test)]
mod milestone1b_tests;
#[cfg(test)]
mod wave6_tests;
