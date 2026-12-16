//! nocturne_physics: from-scratch 3D rigid-body physics and a kinematic character controller.
//!
//! Guides informing the design (see docs/guide-notes/physics.md): Catto's solver2d "SoftStep" (solver.rs),
//! Box2D determinism notes (ordered iteration, world.rs), Rapier character controller (character.rs).
//! Conventions: +Y up, metres/kg/seconds, right-handed. Capsule axis = local Y; `half_height` is the
//! half-length of the capsule's core segment (excluding the hemispheres).

mod geom;
mod math;
mod narrow;
pub mod query;
pub mod shape;
mod solver;
mod terrain;
mod tree;
mod world;

pub mod testkit;
pub mod body;
pub mod character;

pub use body::{Body, BodyDesc, BodyHandle, StaticHandle, LAYER_DEFAULT};
pub use character::{CharacterController, CharacterState};
pub use shape::Shape;
pub use solver::SolverConfig;
pub use world::{ColliderRef, ContactEvent, ContactEventConfig, PhysicsStats, PhysicsWorld, QueryFilter, RayHit};
pub use query::Penetration;
