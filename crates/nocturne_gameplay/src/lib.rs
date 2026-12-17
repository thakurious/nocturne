//! Reusable gameplay feel primitives for any 3D game: closed-form damped springs, angle/pose interpolation, a fly
//! camera, static geometry probing, generic 3D camera rigs (spring arm, orbit, deterministic trauma shake),
//! grounded physical presence (weapon obstruction, tactical lean, body inertia and foot IK), per-part compound
//! hitboxes with obliquity/durability-aware armor penetration, a data-driven action-combat timeline/state machine
//! and a free-orbit / lock-on boss camera rig.

pub mod armor;
pub mod camera_rig;
pub mod combat;
pub mod freecam;
pub mod interp;
pub mod presence;
pub mod probe;
pub mod souls_camera;
pub mod spring;

pub use armor::{
    ArmorLayer, ArmorMaterial, DamageKind, HitZone, HitZoneShape, HitboxRig, ImpactOutcome, ImpactReport,
    LayerResult, ProjectileSpec,
};
pub use camera_rig::{CameraShake, OrbitCamera, SpringArmCamera, SPRING_ARM_CLEARANCE};
pub use combat::{
    ActionPhase, ActiveAction, BufferedInput, CancelKind, CancelWindow, CombatActionDef, CombatActionId,
    CombatInput, CombatStepReport, CombatantState, CombatantStats, HitResolution, IncomingHit, InputBuffer,
    BLOCK_HITSTOP_SCALE, DEFENDER_HITSTOP_SCALE, HEAVY_HITSTOP_S, INPUT_BUFFER_HORIZON_S, LIGHT_HITSTOP_S,
    PARRY_HITSTOP_S, PARRY_INTERRUPT_STAGGER_S, PARRY_POISE_DAMAGE, STANCE_BREAK_HITSTOP_S,
};
pub use freecam::{FlyInput, FreeCam};
pub use interp::{camera_rot, late_look, lerp_angle, lerp_pose, pose_matrix, rot_lerp, wrap_pi};
pub use presence::{
    BodyPresenceConfig, BodyPresenceRig, FootIkConfig, FootIkPose, FootIkSolver, LeanConfig, LeanController,
    PresencePose, WeaponObstructionConfig, WeaponObstructionSolver, WeaponObstructionState,
};
pub use probe::{ray_obb, wall_penetration, StaticProbe};
pub use souls_camera::{
    LockOnTarget, SoulsCameraConfig, SoulsCameraRig, FOV_BREATHE_MAX_DEG, FOV_BREATHE_MIN_DEG,
};
pub use spring::{omega_from_halflife, smootherstep, step, Spring, Spring3};
