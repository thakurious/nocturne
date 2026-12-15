//! Steering: kinematics, behaviours, collision avoidance (ORCA for 2D walkers, predictive for 3D
//! drones, whisker probes for static geometry) and arbitration. Every behaviour returns a desired
//! velocity; `Vehicle::step` turns that into acceleration- and turn-rate-limited motion.

mod avoid;
mod behaviors;
mod blend;
mod orca;
mod vehicle;

pub use avoid::{predictive_avoid, Neighbor, WhiskerParams, Whiskers};
pub use behaviors::*;
pub use blend::Arbiter;
pub use orca::{Orca, OrcaAgent, OrcaParams};
pub use vehicle::{Vector, Vehicle, Vehicle2, Vehicle3};
