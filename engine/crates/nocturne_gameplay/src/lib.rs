//! Reusable gameplay feel primitives for any 3D game: closed-form damped springs, angle/pose interpolation, a fly
//! camera, static geometry probing, and generic 3D camera rigs (spring arm, orbit, deterministic trauma shake).
//!
//! This crate depends only on `glam`, `nocturne_core` and `nocturne_render`; it has no game-specific types.

pub mod camera_rig;
pub mod freecam;
pub mod interp;
pub mod probe;
pub mod spring;

pub use camera_rig::{CameraShake, OrbitCamera, SpringArmCamera, SPRING_ARM_CLEARANCE};
pub use freecam::{FlyInput, FreeCam};
pub use interp::{camera_rot, late_look, lerp_angle, lerp_pose, pose_matrix, rot_lerp, wrap_pi};
pub use probe::{ray_obb, wall_penetration, StaticProbe};
pub use spring::{omega_from_halflife, smootherstep, step, Spring, Spring3};
