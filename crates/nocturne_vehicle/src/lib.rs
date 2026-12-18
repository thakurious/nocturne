//! Realistic raycast-suspension, Pacejka tire, drivetrain and multi-mode vehicle camera engine.
//!
//! `nocturne_vehicle` is a self-contained, renderer-agnostic vehicle dynamics crate built on
//! `nocturne_physics` (Rapier 0.36.1 + deterministic `Heightfield` raycasts) and `nocturne_gameplay`
//! (`SpringArmCamera`, `CameraShake`). It is completely decoupled from any specific game or mesh.

pub mod archetypes;
pub mod articulation;
pub mod camera;
pub mod config;
pub mod controller;
pub mod drivetrain;
pub mod suspension;
pub mod tire;

pub use archetypes::{VehicleArchetype, VehicleClass};
pub use articulation::{
    DoorLatchEvent, DoorSlot, OccupancyState, VehicleArticulation, VehicleLightsState,
    MAX_DOOR_ANGLE_RAD,
};
pub use camera::{CockpitCameraConfig, VehicleCameraMode, VehicleCameraRig};
pub use config::{
    AssistConfig, DrivetrainKind, EngineDesc, GearboxDesc, SuspensionDesc, TireDesc, VehicleDesc, WheelDesc,
    GRAVITY,
};
pub use controller::{SkidEvent, Vehicle, VehicleInput, VehicleTelemetry, WHEEL_COUNT};
pub use drivetrain::{ackermann_steer, aero_force, Drivetrain};
pub use nocturne_render::GroundTrackStamp;
pub use suspension::{
    anti_roll_transfer, cast_wheel, cast_wheel_arc, wheel_force, SuspensionForces, WheelContact,
};
pub use tire::{
    combined_slip_clamp, compute_tire_forces, compute_tire_forces_scaled, grip_for_surface,
    load_sensitive_grip_scale, magic_formula, SurfaceGrip, TireResult, WheelState, LOW_SPEED_EPS,
    TIRE_LOAD_SENSITIVITY, TIRE_NOMINAL_LOAD,
};
