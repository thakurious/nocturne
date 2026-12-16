//! nocturne_anim: AAA runtime skeletal animation engine — clips, root motion,
//! `AnimNotify` bus, Inertialization blending, 2D blend spaces, analytic 2-bone
//! & FABRIK IK, spring chains, Biomechanical Skill Compiler, mocap retargeter,
//! swept blade hitboxes and trail ribbons.
//!
//! Pure Rust, zero `unsafe`, deterministic.

pub mod blend;
pub mod clip;
pub mod combat;
pub mod ik;
pub mod pose;
pub mod retarget;
pub mod runtime;
pub mod skill_compiler;
pub mod warrior_skills;
pub mod wyvern_skills;

pub use blend::{
    smooth_damp, AnimState, AnimStateMachine, BlendSpace2D, BlendSpaceSample, Inertializer,
    StateMachineUpdate,
};
pub use clip::{
    enforce_quat_continuity, Clip, Interp, JointTrack, QuatKey, RawChannelTarget,
    RawImportedChannel, RootKey, RootMotionTrack, RootSample, Vec3Key,
};
pub use combat::{BladeSample, BladeTrailMesh, SweptHitSegment, SweptWeaponTracker};
pub use ik::{
    apply_clavicle_and_twist_postpass, apply_foot_locking, apply_two_handed_weapon_ik, gauge_arm_ik_orientation,
    clamp_joint_limit, clamp_pose_to_limits, fk_globals, joint_limit_error, offhand_hilt_error,
    physics_ground_height, solve_fabrik, solve_two_bone_ik, solve_two_bone_ik_hinge,
    twist_axis_for_joint, FootLockReport, FootLockState, IkResult, SpringBoneChain,
    SpringBoneConfig, SpringCapsule, SpringWorld, GREATSWORD_HILT_SECONDARY_LOCAL,
    OFFHAND_GRIP_ROT_OFFSET,
};
pub use pose::{
    lerp_transform, quat_angle, quat_from_rotvec, quat_to_rotvec, slerp, slerp_identity,
    AnimNotifyEvent, AnimNotifyKind, BoneMask, FootId, FootLockInterval, FootSide, Pose,
    POSE_FLAG_FOOT_LOCKED, POSE_FLAG_HITSTOP, POSE_FLAG_INERTIALIZED,
    POSE_FLAG_TWO_HANDED_SOLVED,
};
pub use retarget::retarget_clip;
pub use runtime::{sample_with_breathing, skin_palette, CharacterAnimator, CharacterStep};
pub use skill_compiler::{
    bake_pose_clip, curve1, curve3, ArcKey, ComKeyframe, CurvePoint, Easing, EffectorArc,
    EffectorKind, PhaseKind, SkillBlueprint, SkillCompiler, SkillPhase,
};

#[cfg(test)]
mod unit_tests;
