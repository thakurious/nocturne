//! Engine-generic procedural multi-legged locomotion and contact-locked
//! full-body IK: stance feet stay pinned in world space, swing feet use
//! velocity + angular-velocity predicted landing targets with a bell-shaped
//! clearance arc, and the body (pelvis height/tilt, spine/neck S-curve, tail
//! counterbalance, optional wing lag) couples dynamically to the planted paws.

use std::f32::consts::{PI, TAU};

use nocturne_core::{Mat3, Mat4, Quat, Transform, Vec3};
use nocturne_rig::{JointRole, Skeleton};

use crate::ik::{clamp_joint_limit, fk_globals};
use crate::pose::{
    quat_from_rotvec, quat_to_rotvec, FootId, Pose, POSE_FLAG_FOOT_LOCKED,
    POSE_FLAG_FULL_BODY_IK,
};

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn smootherstep(x: f32) -> f32 {
    let x = finite_or(x, 0.0).clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

fn wrap_pi(mut a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    while a > PI {
        a -= 2.0 * PI;
    }
    while a <= -PI {
        a += 2.0 * PI;
    }
    a
}

fn fract01(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let f = x - x.floor();
    if f >= 1.0 || f < 0.0 {
        0.0
    } else {
        f
    }
}

fn safe_ground(ground_height_fn: &dyn Fn(f32, f32) -> f32, x: f32, z: f32) -> f32 {
    if !x.is_finite() || !z.is_finite() {
        return 0.0;
    }
    let h = ground_height_fn(x, z);
    if h.is_finite() {
        h.clamp(-1000.0, 1000.0)
    } else {
        0.0
    }
}

fn facing_yaw_of_quat(q: Quat) -> f32 {
    let f = q * Vec3::NEG_Z;
    if f.x.hypot(f.z) < 1e-6 {
        0.0
    } else {
        (-f.x).atan2(-f.z)
    }
}

fn rotation_between(a: Vec3, b: Vec3) -> Quat {
    let a = a.normalize_or_zero();
    let b = b.normalize_or_zero();
    if a.length_squared() < 0.5 || b.length_squared() < 0.5 {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_arc(a, b)
}

#[inline]
fn mat4_rot(m: Mat4) -> Quat {
    m.to_scale_rotation_translation().1
}

fn sanitize_transform(t: &Transform) -> Transform {
    let mut pos = if t.pos.is_finite() { t.pos } else { Vec3::ZERO };
    if pos.length() > 1.0e5 {
        pos = Vec3::ZERO;
    }
    let rot = if t.rot.is_finite() && t.rot.length_squared() > 1e-10 {
        t.rot.normalize()
    } else {
        Quat::IDENTITY
    };
    Transform { pos, rot, scale: Vec3::ONE }
}

// ---------------------------------------------------------------------------
// Gait descriptions
// ---------------------------------------------------------------------------

/// Locomotion gait style. Phase offsets, duty factor, step height and stride
/// frequency scaling are all configurable through [`GaitParams`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GaitKind {
    Idle,
    Stalk,
    Walk,
    Trot,
    Gallop,
    PivotInPlace,
}

/// Tuning for one gait mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaitParams {
    pub kind: GaitKind,
    /// Per-limb cycle phase offsets (`limbs[i % 4]`). Order matches the solver's
    /// limb list (auto-detected order is FrontLeft, FrontRight, HindLeft, HindRight).
    pub phase_offsets: [f32; 4],
    /// Fraction of each cycle spent in stance (duty factor).
    pub stance_ratio: f32,
    /// Peak paw clearance during swing (metres).
    pub step_height: f32,
    /// Base stride frequency at `stride_speed_ref` (Hz).
    pub stride_frequency_hz: f32,
    /// Ground speed (m/s) at which the base stride frequency is reached.
    pub stride_speed_ref: f32,
    /// Yaw rate (rad/s) at which [`GaitKind::PivotInPlace`] reaches base frequency.
    pub pivot_yaw_ref: f32,
    /// Static crouch offset lowering the pelvis (metres).
    pub crouch_m: f32,
    /// Maximum horizontal stance drift from the rest slot before forcing a step.
    pub max_stride_radius: f32,
    /// Maximum yaw change since plant before forcing a pivot step (radians).
    pub pivot_trigger_rad: f32,
}

impl GaitParams {
    pub fn for_kind(kind: GaitKind) -> Self {
        match kind {
            GaitKind::Idle => Self {
                kind,
                phase_offsets: [0.0, 0.5, 0.75, 0.25],
                stance_ratio: 1.0,
                step_height: 0.0,
                stride_frequency_hz: 0.0,
                stride_speed_ref: 1.0,
                pivot_yaw_ref: 3.0,
                crouch_m: 0.0,
                max_stride_radius: 0.45,
                pivot_trigger_rad: 0.50,
            },
            GaitKind::Stalk => Self {
                kind,
                phase_offsets: [0.0, 0.5, 0.75, 0.25],
                stance_ratio: 0.72,
                step_height: 0.09,
                stride_frequency_hz: 2.0,
                stride_speed_ref: 1.0,
                pivot_yaw_ref: 3.0,
                crouch_m: 0.09,
                max_stride_radius: 0.45,
                pivot_trigger_rad: 0.45,
            },
            GaitKind::Walk => Self {
                kind,
                phase_offsets: [0.25, 0.75, 0.0, 0.5],
                stance_ratio: 0.65,
                step_height: 0.10,
                stride_frequency_hz: 1.8,
                stride_speed_ref: 1.5,
                pivot_yaw_ref: 3.0,
                crouch_m: 0.03,
                max_stride_radius: 0.45,
                pivot_trigger_rad: 0.45,
            },
            GaitKind::Trot => Self {
                kind,
                phase_offsets: [0.0, 0.5, 0.5, 0.0],
                stance_ratio: 0.50,
                step_height: 0.14,
                stride_frequency_hz: 2.3,
                stride_speed_ref: 2.4,
                pivot_yaw_ref: 3.0,
                crouch_m: 0.04,
                max_stride_radius: 0.45,
                pivot_trigger_rad: 0.45,
            },
            GaitKind::Gallop => Self {
                kind,
                phase_offsets: [0.0, 0.15, 0.55, 0.70],
                stance_ratio: 0.40,
                step_height: 0.22,
                stride_frequency_hz: 2.9,
                stride_speed_ref: 4.5,
                pivot_yaw_ref: 3.0,
                crouch_m: 0.06,
                max_stride_radius: 0.45,
                pivot_trigger_rad: 0.45,
            },
            GaitKind::PivotInPlace => Self {
                kind,
                phase_offsets: [0.0, 0.5, 0.5, 0.0],
                stance_ratio: 0.55,
                step_height: 0.10,
                stride_frequency_hz: 1.9,
                stride_speed_ref: 1.0,
                pivot_yaw_ref: 3.0,
                crouch_m: 0.04,
                max_stride_radius: 0.45,
                pivot_trigger_rad: 0.45,
            },
        }
    }

    fn sanitize(mut self) -> Self {
        for (i, o) in self.phase_offsets.iter_mut().enumerate() {
            *o = fract01(finite_or(*o, [0.0, 0.5, 0.75, 0.25][i % 4]));
        }
        self.stance_ratio = finite_or(self.stance_ratio, 0.6).clamp(0.05, 1.0);
        self.step_height = finite_or(self.step_height, 0.1).clamp(0.0, 1.5);
        self.stride_frequency_hz = finite_or(self.stride_frequency_hz, 0.0).clamp(0.0, 12.0);
        self.stride_speed_ref = finite_or(self.stride_speed_ref, 1.0).clamp(0.05, 100.0);
        self.pivot_yaw_ref = finite_or(self.pivot_yaw_ref, 3.0).clamp(0.05, 100.0);
        self.crouch_m = finite_or(self.crouch_m, 0.0).clamp(0.0, 0.8);
        self.max_stride_radius = finite_or(self.max_stride_radius, 0.45).clamp(0.03, 2.0);
        self.pivot_trigger_rad = finite_or(self.pivot_trigger_rad, 0.45).clamp(0.02, 3.0);
        self
    }
}

impl Default for GaitParams {
    fn default() -> Self {
        Self::for_kind(GaitKind::Idle)
    }
}

/// One leg chain bound to the gait solver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimbSpec {
    /// Upper/hip joint index.
    pub root_joint: usize,
    /// Mid/knee/hock joint index.
    pub mid_joint: usize,
    /// Tip/paw joint index.
    pub tip_joint: usize,
    /// Nominal stance offset in character/root local space (`x` right, `-z`
    /// forward). Only X/Z are used; the paw rest height comes from the skeleton
    /// bind pose.
    pub rest_offset: Vec3,
    /// Direction in character space from the paw toward the knee bend pole.
    pub pole_dir: Vec3,
    /// Maximum hip-to-tip reach (metres). Clamped to the bind chain length.
    pub max_reach: f32,
    /// Maximum allowed stance lock slip before the solver flags a violation.
    pub stance_lock_tolerance: f32,
}

impl LimbSpec {
    /// Auto-build a limb spec from one of the template foot joint names
    /// (`foot_l`, `foot_r`, `foot_front_l`, ...). Returns `None` when the
    /// skeleton does not contain that three-joint leg chain.
    pub fn from_foot(skeleton: &Skeleton, foot: FootId) -> Option<Self> {
        let tip = skeleton.joint_index(foot.joint_name())?;
        let mid = skeleton.joints.get(tip)?.parent?;
        let root = skeleton.joints.get(mid)?.parent?;
        let bind = skeleton.bind_positions();
        let p_root = *bind.get(root)?;
        let p_mid = *bind.get(mid)?;
        let p_tip = *bind.get(tip)?;
        let l1 = p_root.distance(p_mid);
        let l2 = p_mid.distance(p_tip);
        if l1 < 1e-4 || l2 < 1e-4 {
            return None;
        }
        // Knee bend direction: the bind knee offset perpendicular to the
        // hip->paw line (stable under stride/pitch changes, unlike a raw
        // paw->knee vector that is nearly anti-parallel to the leg).
        let line = (p_tip - p_root).normalize_or_zero();
        let mut pole = (p_mid - p_root) - line * (p_mid - p_root).dot(line);
        if pole.length_squared() < 1e-8 {
            pole = p_mid - p_tip;
        }
        let pole_dir = if pole.length_squared() > 1e-8 {
            pole.normalize()
        } else {
            Vec3::NEG_Z
        };
        Some(Self {
            root_joint: root,
            mid_joint: mid,
            tip_joint: tip,
            rest_offset: Vec3::new(p_tip.x, 0.0, p_tip.z),
            pole_dir,
            max_reach: l1 + l2,
            stance_lock_tolerance: 0.002,
        })
    }
}

// ---------------------------------------------------------------------------
// Per-limb state and reports
// ---------------------------------------------------------------------------

/// Live state of one limb tracked by [`QuadrupedGaitSolver`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimbGaitState {
    /// World-space locked paw position (valid while in stance; the last plant
    /// position while swinging).
    pub planted_world: Vec3,
    /// World position where the current swing lifted off.
    pub swing_from_world: Vec3,
    /// Predicted world landing target of the current swing.
    pub swing_to_world: Vec3,
    /// Current world-space IK target (planted position in stance, arc point in swing).
    pub target_world: Vec3,
    /// Actual solved paw world position from the last frame.
    pub foot_world: Vec3,
    pub is_swinging: bool,
    /// Smoothed grounded blend weight (1 planted, 0 lifting/swinging).
    pub blend_weight: f32,
    /// Smooth swing clearance weight (0 at ground, 1 at arc apex).
    pub lift_weight: f32,
    /// Swing progress in `0..=1` (0 in stance).
    pub swing_progress: f32,
    pub swing_duration_s: f32,
    pub swing_elapsed_s: f32,
    /// Number of completed swings/plants.
    pub sweep_count: u32,
    /// Root yaw at the last plant (used for the pivot threshold).
    pub planted_yaw_rad: f32,
}

impl Default for LimbGaitState {
    fn default() -> Self {
        Self {
            planted_world: Vec3::ZERO,
            swing_from_world: Vec3::ZERO,
            swing_to_world: Vec3::ZERO,
            target_world: Vec3::ZERO,
            foot_world: Vec3::ZERO,
            is_swinging: false,
            blend_weight: 1.0,
            lift_weight: 0.0,
            swing_progress: 0.0,
            swing_duration_s: 0.2,
            swing_elapsed_s: 0.0,
            sweep_count: 0,
            planted_yaw_rad: 0.0,
        }
    }
}

/// Per-limb diagnostics from one solver update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimbGaitReport {
    pub is_swinging: bool,
    pub planted_world: Vec3,
    pub target_world: Vec3,
    pub foot_world: Vec3,
    pub stance_weight: f32,
    pub lift_weight: f32,
    pub swing_progress: f32,
    /// World-space distance between the solved paw and the locked plant while
    /// in stance (0 while swinging).
    pub stance_slip_m: f32,
    /// Distance between the solved paw and the IK target this frame.
    pub ik_error_m: f32,
    pub reachable: bool,
    pub stance_slip_exceeded: bool,
}

/// Summary returned by [`QuadrupedGaitSolver::update`].
#[derive(Clone, Debug, PartialEq)]
pub struct GaitReport {
    pub gait_phase: f32,
    pub stride_frequency_hz: f32,
    pub speed: f32,
    pub grounded_limbs: usize,
    pub swinging_limbs: usize,
    pub max_stance_slip_m: f32,
    pub max_ik_error_m: f32,
    pub stance_slip_violations: usize,
    pub touchdown_count: u32,
    pub pelvis_world_y: f32,
    pub pelvis_world_rot: Quat,
    pub pelvis_tilt_angle_rad: f32,
    pub pelvis_pitch_rad: f32,
    pub pelvis_roll_rad: f32,
    pub limbs: Vec<LimbGaitReport>,
}

impl Default for GaitReport {
    fn default() -> Self {
        Self {
            gait_phase: 0.0,
            stride_frequency_hz: 0.0,
            speed: 0.0,
            grounded_limbs: 0,
            swinging_limbs: 0,
            max_stance_slip_m: 0.0,
            max_ik_error_m: 0.0,
            stance_slip_violations: 0,
            touchdown_count: 0,
            pelvis_world_y: 0.0,
            pelvis_world_rot: Quat::IDENTITY,
            pelvis_tilt_angle_rad: 0.0,
            pelvis_pitch_rad: 0.0,
            pelvis_roll_rad: 0.0,
            limbs: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Solver
// ---------------------------------------------------------------------------

/// Procedural quadruped / multi-legged gait and contact-locked full-body IK
/// solver. Provide a base/animated [`Pose`] each frame; the solver layers gait
/// planning, stance locking, body coupling and secondary motion onto it.
#[derive(Clone, Debug)]
pub struct QuadrupedGaitSolver {
    pub limbs: Vec<LimbSpec>,
    /// Currently smoothed gait parameters.
    pub gait_params: GaitParams,
    /// Target gait parameters (set through [`Self::set_gait`]).
    pub target_params: GaitParams,
    pub params_smoothing_lambda: f32,
    pub max_slope_rad: f32,
    pub slope_smoothing_lambda: f32,
    pub height_smoothing_lambda: f32,
    /// Downward velocity kick (m/s) injected into the body spring at touchdown.
    pub touchdown_dip_kick: f32,
    pub wing_coupling_enabled: bool,
    pub wing_coupling_gain: f32,
    pub spine_turn_gain: f32,
    pub tail_turn_gain: f32,
    pub tail_accel_gain: f32,
    /// Live per-limb states in the same order as [`Self::limbs`].
    pub limb_states: Vec<LimbGaitState>,

    // Static skeleton bindings (resolved once for the supplied skeleton).
    pelvis_joint: usize,
    spine_chain: Vec<usize>,
    neck_chain: Vec<usize>,
    head_joint: Option<usize>,
    tail_chain: Vec<usize>,
    wing_shoulders: Vec<(usize, f32)>,
    wing_elbows: Vec<(usize, f32)>,
    wing_wrists: Vec<(usize, f32)>,
    resolved_poles: Vec<Vec3>,
    paw_rest_heights: Vec<f32>,
    leg_total_lengths: Vec<f32>,
    effective_max_reach: Vec<f32>,
    bind_tip_rots: Vec<Quat>,
    limb_valid: Vec<bool>,
    pelvis_rest_offset_y: f32,
    cached_joint_count: usize,

    // Runtime state.
    initialized: bool,
    phase: f32,
    prev_in_swing_phase: Vec<bool>,
    current_freq_hz: f32,
    freq_init: bool,
    last_root: Transform,
    last_avg_planted_y: f32,
    smoothed_pelvis_world_y: f32,
    smoothed_normal_world: Vec3,
    normal_init: bool,
    dip: f32,
    dip_vel: f32,
    smoothed_yaw_rate: f32,
    prev_velocity_world: Vec3,
    prev_velocity_valid: bool,
    smoothed_lat_acc_local_x: f32,
    stalk_weight: f32,
    tail_angles: Vec<f32>,
    tail_vels: Vec<f32>,
    wing_phase: f32,
    wing_flare: f32,
    touchdown_count: u32,
}

impl QuadrupedGaitSolver {
    /// Build a solver for `limbs` on `skeleton`. Invalid limb chains are kept
    /// in the list but skipped safely during updates.
    pub fn new(skeleton: &Skeleton, limbs: Vec<LimbSpec>) -> Self {
        let bind = skeleton.bind_positions();
        let bind_globals = skeleton.bind_globals();
        let pelvis_joint = skeleton
            .find_joint(JointRole::Pelvis)
            .or_else(|| skeleton.joints.iter().position(|j| j.parent.is_none()))
            .unwrap_or(0);
        let mut spine_chain = Vec::new();
        let mut neck_chain = Vec::new();
        let mut head_joint = None;
        let mut tail_entries: Vec<(u8, usize)> = Vec::new();
        let mut wing_shoulders = Vec::new();
        let mut wing_elbows = Vec::new();
        let mut wing_wrists = Vec::new();
        for (i, j) in skeleton.joints.iter().enumerate() {
            match j.role {
                JointRole::Spine | JointRole::Chest => spine_chain.push(i),
                JointRole::Neck => neck_chain.push(i),
                JointRole::Head => {
                    if head_joint.is_none() {
                        head_joint = Some(i);
                    }
                }
                JointRole::Tail(t) => tail_entries.push((t, i)),
                JointRole::WingShoulderL => wing_shoulders.push((i, -1.0)),
                JointRole::WingShoulderR => wing_shoulders.push((i, 1.0)),
                JointRole::WingElbowL => wing_elbows.push((i, -1.0)),
                JointRole::WingElbowR => wing_elbows.push((i, 1.0)),
                JointRole::WingWristL => wing_wrists.push((i, -1.0)),
                JointRole::WingWristR => wing_wrists.push((i, 1.0)),
                _ => {}
            }
        }
        tail_entries.sort_by_key(|(t, idx)| (*t, *idx));
        let tail_chain: Vec<usize> = tail_entries.into_iter().map(|(_, idx)| idx).collect();

        let n = limbs.len();
        let mut resolved_poles = Vec::with_capacity(n);
        let mut paw_rest_heights = Vec::with_capacity(n);
        let mut leg_total_lengths = Vec::with_capacity(n);
        let mut effective_max_reach = Vec::with_capacity(n);
        let mut bind_tip_rots = Vec::with_capacity(n);
        let mut limb_valid = Vec::with_capacity(n);
        let mut valid_tip_y_sum = 0.0f32;
        let mut valid_tip_count = 0usize;
        for spec in &limbs {
            let valid = spec.root_joint < skeleton.joints.len()
                && spec.mid_joint < skeleton.joints.len()
                && spec.tip_joint < skeleton.joints.len()
                && spec.root_joint < bind.len()
                && spec.mid_joint < bind.len()
                && spec.tip_joint < bind.len()
                && skeleton.joints[spec.mid_joint].parent == Some(spec.root_joint)
                && skeleton.joints[spec.tip_joint].parent == Some(spec.mid_joint);
            limb_valid.push(valid);
            if !valid {
                resolved_poles.push(Vec3::NEG_Z);
                paw_rest_heights.push(0.0);
                leg_total_lengths.push(0.01);
                effective_max_reach.push(0.01);
                bind_tip_rots.push(Quat::IDENTITY);
                continue;
            }
            let l1 = bind[spec.mid_joint].distance(bind[spec.root_joint]);
            let l2 = bind[spec.tip_joint].distance(bind[spec.mid_joint]);
            let total = (l1 + l2).max(0.02);
            leg_total_lengths.push(total);
            let eff = if spec.max_reach.is_finite() && spec.max_reach > 0.01 {
                spec.max_reach.min(total).max(0.02)
            } else {
                total
            };
            effective_max_reach.push(eff);
            let pole = if spec.pole_dir.is_finite() && spec.pole_dir.length_squared() > 1e-6 {
                spec.pole_dir.normalize()
            } else {
                let fallback = bind[spec.mid_joint] - bind[spec.tip_joint];
                if fallback.length_squared() > 1e-6 {
                    fallback.normalize()
                } else {
                    Vec3::NEG_Z
                }
            };
            resolved_poles.push(pole);
            let rest_h = finite_or(bind[spec.tip_joint].y, 0.0);
            paw_rest_heights.push(rest_h);
            valid_tip_y_sum += rest_h;
            valid_tip_count += 1;
            let tip_rot = bind_globals.get(spec.tip_joint).map(|m| mat4_rot(*m)).unwrap_or(Quat::IDENTITY);
            bind_tip_rots.push(if tip_rot.is_finite() { tip_rot } else { Quat::IDENTITY });
        }
        let avg_tip_y = if valid_tip_count > 0 { valid_tip_y_sum / valid_tip_count as f32 } else { 0.0 };
        let bind_pelvis_y = bind.get(pelvis_joint).map(|p| p.y).unwrap_or(0.0);
        let pelvis_rest_offset_y = if valid_tip_count > 0 && bind_pelvis_y.is_finite() {
            bind_pelvis_y - avg_tip_y
        } else {
            0.0
        };
        let tail_len = tail_chain.len();
        let limb_count = limbs.len();
        let default_params = GaitParams::default();
        Self {
            limbs,
            gait_params: default_params,
            target_params: default_params,
            params_smoothing_lambda: 6.0,
            max_slope_rad: 0.65,
            slope_smoothing_lambda: 9.0,
            height_smoothing_lambda: 10.0,
            touchdown_dip_kick: 0.22,
            wing_coupling_enabled: true,
            wing_coupling_gain: 1.0,
            spine_turn_gain: 0.10,
            tail_turn_gain: 0.14,
            tail_accel_gain: 0.012,
            limb_states: vec![LimbGaitState::default(); limb_count],
            pelvis_joint,
            spine_chain,
            neck_chain,
            head_joint,
            tail_chain,
            wing_shoulders,
            wing_elbows,
            wing_wrists,
            resolved_poles,
            paw_rest_heights,
            leg_total_lengths,
            effective_max_reach,
            bind_tip_rots,
            limb_valid,
            pelvis_rest_offset_y,
            cached_joint_count: skeleton.joints.len(),
            initialized: false,
            phase: 0.0,
            prev_in_swing_phase: vec![false; limb_count],
            current_freq_hz: 0.0,
            freq_init: false,
            last_root: Transform::IDENTITY,
            last_avg_planted_y: 0.0,
            smoothed_pelvis_world_y: 0.0,
            smoothed_normal_world: Vec3::Y,
            normal_init: false,
            dip: 0.0,
            dip_vel: 0.0,
            smoothed_yaw_rate: 0.0,
            prev_velocity_world: Vec3::ZERO,
            prev_velocity_valid: false,
            smoothed_lat_acc_local_x: 0.0,
            stalk_weight: 0.0,
            tail_angles: vec![0.0; tail_len],
            tail_vels: vec![0.0; tail_len],
            wing_phase: 0.0,
            wing_flare: 0.0,
            touchdown_count: 0,
        }
    }

    /// Auto-detect up to four template paws (`FrontLeft`, `FrontRight`,
    /// `HindLeft`, `HindRight`) and build their limb specs from bind geometry.
    pub fn from_skeleton(skeleton: &Skeleton) -> Self {
        let mut limbs = Vec::new();
        for foot in FootId::ALL_QUAD {
            if let Some(spec) = LimbSpec::from_foot(skeleton, foot) {
                limbs.push(spec);
            }
        }
        Self::new(skeleton, limbs)
    }

    /// Switch to a new gait kind; numeric parameters blend smoothly.
    pub fn set_gait(&mut self, kind: GaitKind) {
        self.target_params = GaitParams::for_kind(kind);
    }

    /// Set explicit custom gait parameters (sanitized; blended smoothly).
    pub fn set_gait_params(&mut self, params: GaitParams) {
        self.target_params = params.sanitize();
    }

    /// Enable/disable optional wing lag coupling and set its gain.
    pub fn set_wing_coupling(&mut self, enabled: bool, gain: f32) {
        self.wing_coupling_enabled = enabled;
        self.wing_coupling_gain = finite_or(gain, 1.0).clamp(0.0, 4.0);
    }

    fn swing_duration_for(&self, params: &GaitParams) -> f32 {
        let swing_frac = if params.stance_ratio >= 0.999 {
            0.35
        } else {
            (1.0 - params.stance_ratio).max(0.12)
        };
        (swing_frac / self.current_freq_hz.max(0.6)).clamp(0.06, 0.35)
    }

    fn update_gait_params(&mut self, dt: f32) {
        let target = self.target_params.sanitize();
        if !self.initialized {
            self.gait_params = target;
            return;
        }
        let mut a = self.gait_params;
        a.kind = target.kind;
        if dt > 0.0 {
            let alpha = (1.0 - (-self.params_smoothing_lambda.max(0.0) * dt).exp()).clamp(0.0, 1.0);
            for i in 0..4 {
                let delta = wrap_pi((target.phase_offsets[i] - a.phase_offsets[i]) * TAU) / TAU;
                a.phase_offsets[i] = fract01(a.phase_offsets[i] + delta * alpha);
            }
            a.stance_ratio += (target.stance_ratio - a.stance_ratio) * alpha;
            a.step_height += (target.step_height - a.step_height) * alpha;
            a.stride_frequency_hz += (target.stride_frequency_hz - a.stride_frequency_hz) * alpha;
            a.stride_speed_ref += (target.stride_speed_ref - a.stride_speed_ref) * alpha;
            a.pivot_yaw_ref += (target.pivot_yaw_ref - a.pivot_yaw_ref) * alpha;
            a.crouch_m += (target.crouch_m - a.crouch_m) * alpha;
            a.max_stride_radius += (target.max_stride_radius - a.max_stride_radius) * alpha;
            a.pivot_trigger_rad += (target.pivot_trigger_rad - a.pivot_trigger_rad) * alpha;
        }
        self.gait_params = a.sanitize();
    }

    fn apply_local_y(&self, pose: &mut Pose, skeleton: &Skeleton, joint: usize, angle: f32) {
        let Some(local) = pose.locals.get_mut(joint) else { return };
        if !angle.is_finite() || skeleton.joints.get(joint).is_none() {
            return;
        }
        if skeleton.joints[joint].limit.is_none() && angle.abs() < 1e-9 {
            return;
        }
        let q = Quat::from_rotation_y(angle);
        let new_rot = (q * local.rot).normalize();
        if new_rot.is_finite() && new_rot.length_squared() > 1e-10 {
            local.rot = clamp_joint_limit(skeleton, joint, new_rot);
        }
    }

    fn apply_local_z(&self, pose: &mut Pose, skeleton: &Skeleton, joint: usize, angle: f32) {
        let Some(local) = pose.locals.get_mut(joint) else { return };
        if !angle.is_finite() || skeleton.joints.get(joint).is_none() {
            return;
        }
        let q = Quat::from_rotation_z(angle);
        let new_rot = (q * local.rot).normalize();
        if new_rot.is_finite() && new_rot.length_squared() > 1e-10 {
            local.rot = clamp_joint_limit(skeleton, joint, new_rot);
        }
    }

    /// Solve one frame of procedural quadruped locomotion.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        dt: f32,
        root_world: &Transform,
        velocity: Vec3,
        yaw_rate: f32,
        ground_height_fn: &dyn Fn(f32, f32) -> f32,
    ) -> GaitReport {
        let mut report = GaitReport::default();
        if skeleton.joints.is_empty() || pose.locals.len() < skeleton.joints.len() {
            return report;
        }
        if self.limb_states.len() != self.limbs.len() {
            self.limb_states = vec![LimbGaitState::default(); self.limbs.len()];
            self.prev_in_swing_phase = vec![false; self.limbs.len()];
        }
        if self.cached_joint_count != skeleton.joints.len() {
            // The solver was built for another skeleton; degrade safely to a
            // no-op rather than indexing stale chains.
            return report;
        }
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let root = if root_world.pos.is_finite() && root_world.rot.is_finite() {
            self.last_root = sanitize_transform(root_world);
            self.last_root
        } else {
            self.last_root
        };
        let mut vel = if velocity.is_finite() {
            Vec3::new(velocity.x, 0.0, velocity.z)
        } else {
            Vec3::ZERO
        };
        let vlen = vel.length();
        if vlen > 100.0 {
            vel *= 100.0 / vlen;
        }
        let yaw_rate = finite_or(yaw_rate, 0.0).clamp(-20.0, 20.0);
        let speed = vel.length();
        let root_inv_rot = root.rot.conjugate();
        let root_yaw = facing_yaw_of_quat(root.rot);
        let limbs_n = self.limbs.len();
        let pelvis = self.pelvis_joint;
        if pelvis >= skeleton.joints.len() || pelvis >= pose.locals.len() {
            return report;
        }

        self.update_gait_params(dt);
        let params = self.gait_params;

        // ---- Gait clock ----
        let target_freq = match params.kind {
            GaitKind::Idle => 0.0,
            GaitKind::PivotInPlace => {
                let yr = (yaw_rate.abs() / params.pivot_yaw_ref.max(0.05)).clamp(0.0, 3.0);
                params.stride_frequency_hz * yr
            }
            _ => {
                let st = (speed / params.stride_speed_ref.max(0.05)).clamp(0.0, 3.0);
                params.stride_frequency_hz * st
            }
        };
        if !self.freq_init {
            self.current_freq_hz = target_freq;
            self.freq_init = true;
        } else if dt > 0.0 {
            let a = (1.0 - (-6.0 * dt).exp()).clamp(0.0, 1.0);
            self.current_freq_hz += (target_freq - self.current_freq_hz) * a;
        }
        self.current_freq_hz = finite_or(self.current_freq_hz, 0.0).clamp(0.0, 12.0);
        let swing_duration = self.swing_duration_for(&params);
        let stance_time = (params.stance_ratio / self.current_freq_hz.max(0.5)).clamp(0.05, 0.70);
        let max_lead = params.max_stride_radius * 0.85;

        // ---- Limb initialization ----
        if !self.initialized {
            self.phase = 0.0;
            for i in 0..limbs_n {
                let spec = self.limbs[i];
                let (rp_x, rp_z) = if self.limb_valid[i] {
                    let p = root.pos + root.rot * Vec3::new(spec.rest_offset.x, 0.0, spec.rest_offset.z);
                    (p.x, p.z)
                } else {
                    (root.pos.x, root.pos.z)
                };
                let gy = safe_ground(ground_height_fn, rp_x, rp_z);
                let rest_h = self.paw_rest_heights.get(i).copied().unwrap_or(0.0);
                let planted = Vec3::new(rp_x, gy + rest_h, rp_z);
                self.limb_states[i] = LimbGaitState {
                    planted_world: planted,
                    swing_from_world: planted,
                    swing_to_world: planted,
                    target_world: planted,
                    foot_world: planted,
                    is_swinging: false,
                    blend_weight: 1.0,
                    lift_weight: 0.0,
                    swing_progress: 0.0,
                    swing_duration_s: swing_duration,
                    swing_elapsed_s: 0.0,
                    sweep_count: 0,
                    planted_yaw_rad: root_yaw,
                };
                let init_lp = fract01(self.phase + params.phase_offsets[i % 4]);
                self.prev_in_swing_phase[i] = params.stance_ratio < 0.999
                    && init_lp >= params.stance_ratio;
            }
            self.initialized = true;
        } else {
            if dt > 0.0 {
                self.phase = fract01(self.phase + self.current_freq_hz * dt);
            }
            let mut swinging_now = self.limb_states.iter().filter(|s| s.is_swinging).count();
            let max_forced_concurrent = (limbs_n / 2).max(1);
            for i in 0..limbs_n {
                let valid = self.limb_valid.get(i).copied().unwrap_or(false);
                let spec = self.limbs[i];
                let new_lp = fract01(self.phase + params.phase_offsets[i % 4]);
                // Advance existing swings first. Landing targets are
                // re-predicted from current root motion each frame so any
                // acceleration, stop or turn mid-swing stays reachable.
                if self.limb_states[i].is_swinging {
                    let rest_local = Vec3::new(spec.rest_offset.x, 0.0, spec.rest_offset.z);
                    let rest_h = self.paw_rest_heights.get(i).copied().unwrap_or(0.0);
                    let prev_elapsed = self.limb_states[i].swing_elapsed_s;
                    let dur = self.limb_states[i].swing_duration_s.max(0.02);
                    let elapsed = prev_elapsed + dt;
                    let u = (elapsed / dur).clamp(0.0, 1.0);
                    let remaining = if u >= 1.0 - 1e-6 {
                        0.0
                    } else {
                        (dur - elapsed).max(0.0)
                    };
                    let landing = predict_landing_target(
                        rest_local,
                        rest_h,
                        max_lead,
                        &root,
                        vel,
                        yaw_rate,
                        root_yaw,
                        remaining,
                        stance_time,
                        ground_height_fn,
                    );
                    if u >= 1.0 - 1e-6 {
                        let gy = safe_ground(ground_height_fn, landing.x, landing.z);
                        let planted = Vec3::new(landing.x, gy + rest_h, landing.z);
                        let st = &mut self.limb_states[i];
                        st.swing_elapsed_s = elapsed;
                        st.planted_world = planted;
                        st.target_world = planted;
                        st.swing_to_world = planted;
                        st.is_swinging = false;
                        st.swing_progress = 1.0;
                        st.lift_weight = 0.0;
                        st.sweep_count = st.sweep_count.saturating_add(1);
                        st.planted_yaw_rad = root_yaw;
                        self.touchdown_count = self.touchdown_count.saturating_add(1);
                        let kick = finite_or(self.touchdown_dip_kick, 0.0).clamp(0.0, 1.0);
                        self.dip_vel = (self.dip_vel + kick).clamp(-2.0, 5.0);
                        if swinging_now > 0 {
                            swinging_now -= 1;
                        }
                    } else {
                        let h = smootherstep(u);
                        let st = &mut self.limb_states[i];
                        st.swing_elapsed_s = elapsed;
                        st.swing_to_world = landing;
                        let from = st.swing_from_world;
                        let step_h = finite_or(params.step_height, 0.0).max(0.0);
                        let arc = step_h * 4.0 * u * (1.0 - u);
                        let target = Vec3::new(
                            from.x + (landing.x - from.x) * h,
                            from.y + (landing.y - from.y) * h + arc,
                            from.z + (landing.z - from.z) * h,
                        );
                        st.target_world = target;
                        st.swing_progress = u;
                        st.lift_weight = (4.0 * u * (1.0 - u)).clamp(0.0, 1.0);
                    }
                }
                if !self.limb_states[i].is_swinging && valid {
                    let in_swing_phase = params.stance_ratio < 0.999
                        && new_lp >= params.stance_ratio;
                    let was_in_swing_phase = self
                        .prev_in_swing_phase
                        .get(i)
                        .copied()
                        .unwrap_or(false);
                    let scheduled = in_swing_phase && !was_in_swing_phase;
                    let rest_local = Vec3::new(spec.rest_offset.x, 0.0, spec.rest_offset.z);
                    let ideal = root.pos + root.rot * rest_local;
                    let planted = self.limb_states[i].planted_world;
                    let dx = planted.x - ideal.x;
                    let dz = planted.z - ideal.z;
                    let stretch = dx.hypot(dz);
                    let yaw_since = wrap_pi(root_yaw - self.limb_states[i].planted_yaw_rad).abs();
                    let rest_radius = rest_local.x.hypot(rest_local.z);
                    let stretched = stretch > params.max_stride_radius;
                    let pivoted = rest_radius > 0.05 && yaw_since > params.pivot_trigger_rad;
                    let can_force = swinging_now < max_forced_concurrent;
                    if scheduled || ((stretched || pivoted) && can_force) {
                        let t_swing = swing_duration;
                        let rest_h = self.paw_rest_heights.get(i).copied().unwrap_or(0.0);
                        let to = predict_landing_target(
                            rest_local,
                            rest_h,
                            max_lead,
                            &root,
                            vel,
                            yaw_rate,
                            root_yaw,
                            t_swing,
                            stance_time,
                            ground_height_fn,
                        );
                        let st = &mut self.limb_states[i];
                        st.swing_from_world = st.planted_world;
                        st.swing_to_world = to;
                        st.is_swinging = true;
                        st.swing_elapsed_s = 0.0;
                        st.swing_duration_s = t_swing;
                        st.swing_progress = 0.0;
                        st.lift_weight = 0.0;
                        st.target_world = st.swing_from_world;
                        swinging_now += 1;
                    } else {
                        self.limb_states[i].target_world = self.limb_states[i].planted_world;
                        self.limb_states[i].swing_progress = 0.0;
                        self.limb_states[i].lift_weight = 0.0;
                    }
                }
                let in_swing_now = params.stance_ratio < 0.999
                    && new_lp >= params.stance_ratio;
                if i < self.prev_in_swing_phase.len() {
                    self.prev_in_swing_phase[i] = in_swing_now;
                }
            }
        }
        // Ensure stance targets and smooth lift/plant blend weights are coherent.
        let blend_alpha = if dt > 0.0 {
            (1.0 - (-12.0 * dt).exp()).clamp(0.0, 1.0)
        } else {
            0.2
        };
        for i in 0..limbs_n {
            let st = &mut self.limb_states[i];
            if !st.is_swinging {
                st.target_world = st.planted_world;
            }
            let target_w = if st.is_swinging { 0.0 } else { 1.0 };
            st.blend_weight += (target_w - st.blend_weight) * blend_alpha;
            st.blend_weight = finite_or(st.blend_weight, target_w).clamp(0.0, 1.0);
            if !st.is_swinging {
                st.lift_weight = 0.0;
            }
        }

        // ---- Dynamic body coupling ----
        // 1. Pelvis height from grounded paw heights + crouch + touchdown dip.
        let mut planted_sum = 0.0f32;
        let mut planted_w = 0.0f32;
        for i in 0..limbs_n {
            if self.limb_valid[i] && !self.limb_states[i].is_swinging {
                let w = self.limb_states[i].blend_weight.max(0.01);
                planted_sum += self.limb_states[i].planted_world.y * w;
                planted_w += w;
            }
        }
        let avg_planted_y = if planted_w > 1e-4 {
            planted_sum / planted_w
        } else {
            self.last_avg_planted_y
        };
        self.last_avg_planted_y = finite_or(avg_planted_y, self.last_avg_planted_y);
        // Damped body-mass spring that compresses on touchdown and settles.
        if dt > 0.0 {
            let acc = -180.0 * self.dip - 16.0 * self.dip_vel;
            self.dip_vel = (self.dip_vel + acc * dt).clamp(-3.0, 5.0);
            self.dip = (self.dip + self.dip_vel * dt).clamp(-0.02, 0.30);
            if self.dip < 0.0 {
                self.dip = 0.0;
                if self.dip_vel < 0.0 {
                    self.dip_vel *= 0.5;
                }
            }
        }
        let dip = finite_or(self.dip, 0.0).max(0.0);
        let desired_pelvis_y = self.last_avg_planted_y + self.pelvis_rest_offset_y - params.crouch_m - dip;
        if !self.normal_init {
            self.smoothed_pelvis_world_y = desired_pelvis_y;
        } else if dt > 0.0 {
            let a = (1.0 - (-self.height_smoothing_lambda.max(0.0) * dt).exp()).clamp(0.0, 1.0);
            self.smoothed_pelvis_world_y += (desired_pelvis_y - self.smoothed_pelvis_world_y) * a;
        }
        self.smoothed_pelvis_world_y = finite_or(self.smoothed_pelvis_world_y, desired_pelvis_y);
        {
            let globals0 = fk_globals(skeleton, &pose.locals);
            let cur_pelvis = globals0
                .get(pelvis)
                .map(|m| root.pos + root.rot * m.w_axis.truncate())
                .unwrap_or(root.pos);
            let delta = Vec3::new(0.0, self.smoothed_pelvis_world_y - cur_pelvis.y, 0.0);
            apply_joint_world_translation(pose, skeleton, pelvis, &globals0, &root, delta);
        }

        // 2. Pelvis pitch/roll alignment to the plane of grounded paws.
        let target_normal = compute_ground_normal(&self.limb_states, &self.limb_valid, &root, ground_height_fn);
        let target_normal = clamp_normal_slope(target_normal, self.max_slope_rad);
        if !self.normal_init {
            self.smoothed_normal_world = target_normal;
            self.normal_init = true;
        } else if dt > 0.0 {
            let a = (1.0 - (-self.slope_smoothing_lambda.max(0.0) * dt).exp()).clamp(0.0, 1.0);
            let q = rotation_between(self.smoothed_normal_world, target_normal);
            let rv = quat_to_rotvec(q) * a;
            let n = quat_from_rotvec(rv) * self.smoothed_normal_world;
            if n.is_finite() && n.length_squared() > 1e-8 {
                self.smoothed_normal_world = n.normalize();
            } else {
                self.smoothed_normal_world = Vec3::Y;
            }
        }
        {
            let globals0 = fk_globals(skeleton, &pose.locals);
            let pelvis_world_rot = root.rot * globals0.get(pelvis).map(|m| mat4_rot(*m)).unwrap_or(Quat::IDENTITY);
            let cur_up = (pelvis_world_rot * Vec3::Y).normalize_or_zero();
            if cur_up.length_squared() > 0.25 {
                let q_world = rotation_between(cur_up, self.smoothed_normal_world);
                let angle = quat_to_rotvec(q_world).length();
                if angle > 1e-5 {
                    apply_world_rotation_to_joint(pose, skeleton, pelvis, &globals0, &root, q_world);
                }
            }
        }

        // 3. Secondary motion: smoothed turn rate and lateral acceleration.
        if dt > 0.0 {
            let a_yaw = (1.0 - (-6.0 * dt).exp()).clamp(0.0, 1.0);
            self.smoothed_yaw_rate += (yaw_rate - self.smoothed_yaw_rate) * a_yaw;
            let acc_world = if self.prev_velocity_valid {
                let dv = (vel - self.prev_velocity_world) / dt.max(1e-4);
                if dv.is_finite() && dv.length() < 80.0 {
                    dv
                } else {
                    Vec3::ZERO
                }
            } else {
                Vec3::ZERO
            };
            let acc_local = root_inv_rot * acc_world;
            let a_acc = (1.0 - (-8.0 * dt).exp()).clamp(0.0, 1.0);
            self.smoothed_lat_acc_local_x +=
                (acc_local.x.clamp(-25.0, 25.0) - self.smoothed_lat_acc_local_x) * a_acc;
            let swing_target = if params.kind == GaitKind::Stalk { 1.0 } else { 0.0 };
            let a_stalk = (1.0 - (-4.0 * dt).exp()).clamp(0.0, 1.0);
            self.stalk_weight += (swing_target - self.stalk_weight) * a_stalk;
        }
        self.prev_velocity_world = vel;
        self.prev_velocity_valid = true;
        self.smoothed_yaw_rate = finite_or(self.smoothed_yaw_rate, 0.0).clamp(-20.0, 20.0);
        self.smoothed_lat_acc_local_x = finite_or(self.smoothed_lat_acc_local_x, 0.0).clamp(-25.0, 25.0);
        self.stalk_weight = finite_or(self.stalk_weight, 0.0).clamp(0.0, 1.0);

        // Spine/neck S-curve into the turn.
        {
            let turn_bend = (self.smoothed_yaw_rate * self.spine_turn_gain).clamp(-0.45, 0.45);
            let weave = (self.phase * TAU).sin() * 0.05 * self.stalk_weight;
            let n_spine = self.spine_chain.len();
            let n_neck = self.neck_chain.len();
            if n_spine > 0 {
                let per = ((turn_bend + weave) / n_spine as f32).clamp(-0.35, 0.35);
                for &j in &self.spine_chain {
                    self.apply_local_y(pose, skeleton, j, per);
                }
            }
            if n_neck > 0 {
                let per = ((-1.35 * turn_bend - 1.1 * weave) / n_neck as f32).clamp(-0.45, 0.45);
                for &j in &self.neck_chain {
                    self.apply_local_y(pose, skeleton, j, per);
                }
            }
            if let Some(head) = self.head_joint {
                let angle = (0.35 * turn_bend + 0.1 * weave).clamp(-0.35, 0.35);
                self.apply_local_y(pose, skeleton, head, angle);
            }
        }

        // Tail counterbalance: damped, phase-lagged states down the chain.
        if !self.tail_chain.is_empty() {
            let n = self.tail_chain.len();
            if self.tail_angles.len() != n {
                self.tail_angles.resize(n, 0.0);
                self.tail_vels.resize(n, 0.0);
            }
            let tail_total = (-(self.smoothed_yaw_rate * self.tail_turn_gain)
                - self.smoothed_lat_acc_local_x * self.tail_accel_gain)
                .clamp(-0.9, 0.9);
            let mut weight_sum = 0.0f32;
            for i in 0..n {
                let frac = if n <= 1 { 0.0 } else { i as f32 / (n - 1) as f32 };
                weight_sum += 0.55 + 0.9 * frac;
            }
            let weight_sum = weight_sum.max(1e-4);
            for i in 0..n {
                let frac = if n <= 1 { 0.0 } else { i as f32 / (n - 1) as f32 };
                let weight = (0.55 + 0.9 * frac) / weight_sum;
                let target = (tail_total * weight).clamp(-0.6, 0.6);
                let hz = (4.6 - 2.6 * frac).clamp(1.2, 6.0);
                let omega = TAU * hz;
                let k = omega * omega;
                let c = 2.0 * 0.45 * omega;
                if dt > 0.0 {
                    let acc = k * (target - self.tail_angles[i]) - c * self.tail_vels[i];
                    self.tail_vels[i] = (self.tail_vels[i] + acc * dt).clamp(-12.0, 12.0);
                    self.tail_angles[i] = (self.tail_angles[i] + self.tail_vels[i] * dt).clamp(-0.65, 0.65);
                }
                let angle = finite_or(self.tail_angles[i], 0.0).clamp(-0.65, 0.65);
                let j = self.tail_chain[i];
                self.apply_local_y(pose, skeleton, j, angle);
            }
        }

        // Optional wing beat / aerodynamic lag coupling for winged creatures.
        if self.wing_coupling_enabled && !self.wing_shoulders.is_empty() {
            let gain = self.wing_coupling_gain.max(0.0);
            if dt > 0.0 {
                let hz = (1.3 + 0.25 * speed.min(6.0)).clamp(0.5, 4.0);
                self.wing_phase = fract01(self.wing_phase + hz * dt);
                let flare_target = (yaw_rate.abs() * 0.08
                    + self.smoothed_lat_acc_local_x.abs() * 0.015
                    + speed * 0.015)
                    .clamp(0.0, 0.35);
                let a = (1.0 - (-5.0 * dt).exp()).clamp(0.0, 1.0);
                self.wing_flare += (flare_target - self.wing_flare) * a;
            }
            self.wing_flare = finite_or(self.wing_flare, 0.0).clamp(0.0, 0.5);
            let beat = (self.wing_phase * TAU).sin();
            let amp = ((0.03 + speed * 0.012).clamp(0.0, 0.12)) * gain;
            let flare = self.wing_flare * gain;
            for (idx, side) in &self.wing_shoulders {
                let lift = flare * 0.5 + beat * amp;
                self.apply_local_z(pose, skeleton, *idx, side * lift.clamp(-0.5, 0.5));
            }
            for (idx, side) in &self.wing_elbows {
                let lag_beat = (self.wing_phase * TAU - 0.7).sin();
                let lift = flare * 0.22 + lag_beat * amp * 0.5;
                self.apply_local_z(pose, skeleton, *idx, side * lift.clamp(-0.35, 0.35));
            }
            for (idx, side) in &self.wing_wrists {
                let lag_beat = (self.wing_phase * TAU - 1.2).sin();
                let lift = flare * 0.10 + lag_beat * amp * 0.25;
                self.apply_local_z(pose, skeleton, *idx, side * lift.clamp(-0.25, 0.25));
            }
        }

        // 4. Reachability pelvis drop pass over the final body pose.
        let globals_pre = fk_globals(skeleton, &pose.locals);
        let mut required_drop = 0.0f32;
        for i in 0..limbs_n {
            if !self.limb_valid[i] {
                continue;
            }
            let spec = self.limbs[i];
            let target_world = self.limb_states[i].target_world;
            let target_char = root_inv_rot * (target_world - root.pos);
            let Some(hip) = globals_pre.get(spec.root_joint).map(|m| m.w_axis.truncate()) else {
                continue;
            };
            let reach = (self.effective_max_reach[i] - 0.004).max(0.02);
            let dxz = (hip.x - target_char.x).hypot(hip.z - target_char.z);
            if dxz >= reach - 1e-4 {
                continue;
            }
            let allowed_dy = (reach * reach - dxz * dxz).max(0.0).sqrt();
            let max_hip_y = target_char.y + allowed_dy;
            if hip.y > max_hip_y {
                required_drop = required_drop.max(hip.y - max_hip_y);
            }
        }
        let required_drop = required_drop.clamp(0.0, 0.5);
        if required_drop > 1e-5 {
            let delta = Vec3::new(0.0, -required_drop, 0.0);
            apply_joint_world_translation(pose, skeleton, pelvis, &globals_pre, &root, delta);
        }

        // 5. Contact-locked limb IK.
        let mut limb_reports = Vec::with_capacity(limbs_n);
        let mut max_slip = 0.0f32;
        let mut max_ik_err = 0.0f32;
        let mut violations = 0usize;
        for i in 0..limbs_n {
            let spec = self.limbs[i];
            let valid = self.limb_valid[i]
                && spec.root_joint < pose.locals.len()
                && spec.mid_joint < pose.locals.len()
                && spec.tip_joint < pose.locals.len()
                && spec.root_joint < skeleton.joints.len()
                && spec.mid_joint < skeleton.joints.len()
                && spec.tip_joint < skeleton.joints.len();
            if !valid {
                limb_reports.push(LimbGaitReport::default());
                continue;
            }
            let state_snapshot = self.limb_states[i];
            let target_world = state_snapshot.target_world;
            let target_char = root_inv_rot * (target_world - root.pos);
            let pole = self.resolved_poles[i];
            let pole_hint = target_char + pole * self.leg_total_lengths[i].max(0.05);
            let globals_before_limb = fk_globals(skeleton, &pose.locals);
            let res = solve_limb_ik_hinge(
                pose,
                skeleton,
                &globals_before_limb,
                spec.root_joint,
                spec.mid_joint,
                spec.tip_joint,
                target_char,
                pole_hint,
            );
            // Enforce anatomical swing-twist limits on solved limb joints.
            for &j in &[spec.root_joint, spec.mid_joint] {
                if let Some(local) = pose.locals.get(j) {
                    let clamped = clamp_joint_limit(skeleton, j, local.rot);
                    if clamped.is_finite() && clamped.length_squared() > 1e-10 {
                        pose.locals[j].rot = clamped;
                    }
                }
            }
            // Keep the paw level in character space (purely rotational on the
            // tip joint, so the contact pivot never moves).
            {
                let g = fk_globals(skeleton, &pose.locals);
                let parent_rot = skeleton.joints[spec.tip_joint]
                    .parent
                    .and_then(|p| g.get(p))
                    .map(|m| mat4_rot(*m))
                    .unwrap_or(Quat::IDENTITY);
                let bind_tip_rot = self.bind_tip_rots.get(i).copied().unwrap_or(Quat::IDENTITY);
                let desired_local = (parent_rot.conjugate() * bind_tip_rot).normalize();
                if desired_local.is_finite() && desired_local.length_squared() > 1e-10 {
                    let clamped = clamp_joint_limit(skeleton, spec.tip_joint, desired_local);
                    if clamped.is_finite() && clamped.length_squared() > 1e-10 {
                        pose.locals[spec.tip_joint].rot = clamped;
                    }
                }
            }
            let g = fk_globals(skeleton, &pose.locals);
            let actual_char = g[spec.tip_joint].w_axis.truncate();
            let actual_world = root.pos + root.rot * actual_char;
            let ik_err = if actual_world.is_finite() {
                actual_world.distance(target_world)
            } else {
                f32::INFINITY
            };
            let slip = if state_snapshot.is_swinging {
                0.0
            } else if actual_world.is_finite() {
                actual_world.distance(state_snapshot.planted_world)
            } else {
                f32::INFINITY
            };
            let tolerance = if spec.stance_lock_tolerance.is_finite() {
                spec.stance_lock_tolerance.max(0.0)
            } else {
                0.002
            };
            let exceeded = !state_snapshot.is_swinging && slip > tolerance;
            if exceeded {
                violations += 1;
            }
            max_slip = max_slip.max(if slip.is_finite() { slip } else { 0.0 });
            max_ik_err = max_ik_err.max(if ik_err.is_finite() { ik_err } else { 0.0 });
            self.limb_states[i].foot_world = if actual_world.is_finite() { actual_world } else { target_world };
            limb_reports.push(LimbGaitReport {
                is_swinging: state_snapshot.is_swinging,
                planted_world: state_snapshot.planted_world,
                target_world,
                foot_world: actual_world,
                stance_weight: state_snapshot.blend_weight,
                lift_weight: state_snapshot.lift_weight,
                swing_progress: state_snapshot.swing_progress,
                stance_slip_m: slip,
                ik_error_m: ik_err,
                reachable: res.reachable && ik_err <= 0.002,
                stance_slip_exceeded: exceeded,
            });
        }

        // ---- Final FK diagnostics ----
        let globals_final = fk_globals(skeleton, &pose.locals);
        let pelvis_char = globals_final.get(pelvis).map(|m| m.w_axis.truncate()).unwrap_or(Vec3::ZERO);
        let pelvis_world_pos = root.pos + root.rot * pelvis_char;
        let pelvis_world_rot =
            root.rot * globals_final.get(pelvis).map(|m| mat4_rot(*m)).unwrap_or(Quat::IDENTITY);
        let up = (pelvis_world_rot * Vec3::Y).normalize_or_zero();
        let fwd = (pelvis_world_rot * Vec3::NEG_Z).normalize_or_zero();
        let right = (pelvis_world_rot * Vec3::X).normalize_or_zero();
        let grounded = limb_reports.iter().filter(|l| !l.is_swinging).count();
        let swinging = limb_reports.len().saturating_sub(grounded);
        pose.flags |= POSE_FLAG_FULL_BODY_IK;
        if grounded > 0 {
            pose.flags |= POSE_FLAG_FOOT_LOCKED;
        }
        report = GaitReport {
            gait_phase: self.phase,
            stride_frequency_hz: self.current_freq_hz,
            speed,
            grounded_limbs: grounded,
            swinging_limbs: swinging,
            max_stance_slip_m: max_slip,
            max_ik_error_m: max_ik_err,
            stance_slip_violations: violations,
            touchdown_count: self.touchdown_count,
            pelvis_world_y: pelvis_world_pos.y,
            pelvis_world_rot,
            pelvis_tilt_angle_rad: up.y.clamp(-1.0, 1.0).acos(),
            pelvis_pitch_rad: fwd.y.clamp(-1.0, 1.0).asin(),
            pelvis_roll_rad: right.y.clamp(-1.0, 1.0).asin(),
            limbs: limb_reports,
        };
        report
    }
}


struct LimbIkOutcome {
    reachable: bool,
}

#[allow(clippy::too_many_arguments)]
fn solve_limb_ik_hinge(
    pose: &mut Pose,
    skeleton: &Skeleton,
    globals: &[Mat4],
    root_joint: usize,
    mid_joint: usize,
    tip_joint: usize,
    target: Vec3,
    pole_hint: Vec3,
) -> LimbIkOutcome {
    if root_joint >= skeleton.joints.len()
        || mid_joint >= skeleton.joints.len()
        || tip_joint >= skeleton.joints.len()
        || root_joint >= pose.locals.len()
        || mid_joint >= pose.locals.len()
        || tip_joint >= pose.locals.len()
    {
        return LimbIkOutcome { reachable: false };
    }
    let u = skeleton.joints[mid_joint].bind_local.pos;
    let v_mid = skeleton.joints[tip_joint].bind_local.pos;
    let l1 = u.length();
    let l2 = v_mid.length();
    if l1 < 1e-5 || l2 < 1e-5 || !u.is_finite() || !v_mid.is_finite() {
        return LimbIkOutcome { reachable: false };
    }
    let u = u / l1;
    let v_mid = v_mid / l2;
    let q_mid_bind = skeleton.joints[mid_joint].bind_local.rot;
    let v_root = (q_mid_bind * v_mid).normalize_or_zero();
    let gamma_bind = u.dot(v_root).clamp(-1.0, 1.0).acos();
    let mut n_bind = u.cross(v_root);
    if n_bind.length_squared() < 1e-8 {
        let mut alt = u.cross(Vec3::Y);
        if alt.length_squared() < 1e-8 {
            alt = u.cross(Vec3::X);
        }
        n_bind = alt;
    }
    if n_bind.length_squared() < 1e-8 || !n_bind.is_finite() {
        return LimbIkOutcome { reachable: false };
    }
    let n_bind = n_bind.normalize();

    let root_pos = globals
        .get(root_joint)
        .map(|m| m.w_axis.truncate())
        .unwrap_or(target);
    let to_target = target - root_pos;
    let dist_raw = to_target.length();
    let max_reach = l1 + l2 - 1e-4;
    let min_reach = (l1 - l2).abs() + 1e-4;
    let reachable = dist_raw.is_finite()
        && dist_raw <= max_reach + 1e-5
        && dist_raw >= min_reach - 1e-5;
    let d = if dist_raw.is_finite() {
        dist_raw.clamp(min_reach, max_reach)
    } else {
        l1 + l2
    };
    let current_root_rot = globals
        .get(root_joint)
        .map(|m| mat4_rot(*m))
        .unwrap_or(Quat::IDENTITY);
    let current_u = current_root_rot * u;
    let dir = if dist_raw > 1e-7 {
        to_target / dist_raw
    } else if current_u.length_squared() > 0.5 {
        current_u.normalize()
    } else {
        Vec3::NEG_Y
    };
    if !dir.is_finite() {
        return LimbIkOutcome { reachable: false };
    }
    let target_clamped = root_pos + dir * d;

    // Knee pole perpendicular to the root->target axis.
    let mut pole_vec = pole_hint - root_pos;
    pole_vec -= dir * pole_vec.dot(dir);
    if pole_vec.length_squared() < 1e-10 {
        let cur_mid = globals
            .get(mid_joint)
            .map(|m| m.w_axis.truncate())
            .unwrap_or(root_pos + current_u * l1);
        let mut cur = cur_mid - root_pos;
        cur -= dir * cur.dot(dir);
        if cur.length_squared() < 1e-12 {
            let alt = dir.cross(Vec3::Y);
            cur = if alt.length_squared() > 1e-8 { alt } else { dir.cross(Vec3::X) };
        }
        pole_vec = cur;
    }
    let k = pole_vec.normalize();

    let cos_alpha = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_alpha = (1.0 - cos_alpha * cos_alpha).max(0.0).sqrt();
    let knee = root_pos + dir * (l1 * cos_alpha) + k * (l1 * sin_alpha);
    let dir_ab = (knee - root_pos).normalize_or_zero();
    let mut dir_bc = (target_clamped - knee).normalize_or_zero();
    if dir_bc.length_squared() < 0.5 {
        dir_bc = dir_ab;
    }
    if dir_ab.length_squared() < 0.5 {
        return LimbIkOutcome { reachable: false };
    }
    let mut n_des = dir_ab.cross(dir_bc);
    if n_des.length_squared() < 1e-8 {
        n_des = -(dir_ab.cross(k));
    }
    if n_des.length_squared() < 1e-8 {
        n_des = n_bind;
    }
    let n_des = n_des.normalize();
    let bind_basis = Mat3::from_cols(u, n_bind, u.cross(n_bind));
    let des_basis = Mat3::from_cols(dir_ab, n_des, dir_ab.cross(n_des));
    let root_global = Quat::from_mat3(&(des_basis * bind_basis.transpose())).normalize();
    let parent_pose_rot = skeleton.joints[root_joint]
        .parent
        .and_then(|p| globals.get(p))
        .map(|m| mat4_rot(*m))
        .unwrap_or(Quat::IDENTITY);
    let root_local = (parent_pose_rot.conjugate() * root_global).normalize();
    if root_local.is_finite() && root_local.length_squared() > 1e-8 {
        pose.locals[root_joint].rot = root_local;
    }
    let gamma_des = dir_ab.dot(dir_bc).clamp(-1.0, 1.0).acos();
    let delta = gamma_des - gamma_bind;
    let mid_local = (Quat::from_axis_angle(n_bind, delta) * q_mid_bind).normalize();
    if mid_local.is_finite() && mid_local.length_squared() > 1e-8 {
        pose.locals[mid_joint].rot = mid_local;
    }
    LimbIkOutcome { reachable }
}

#[allow(clippy::too_many_arguments)]
fn predict_landing_target(
    rest_local: Vec3,
    rest_height: f32,
    max_lead: f32,
    root: &Transform,
    velocity: Vec3,
    yaw_rate: f32,
    root_yaw: f32,
    t_swing: f32,
    stance_time: f32,
    ground_height_fn: &dyn Fn(f32, f32) -> f32,
) -> Vec3 {
    let pred_pos = root.pos + velocity * t_swing;
    let pred_yaw = root_yaw + yaw_rate * t_swing;
    let pred_rot = Quat::from_rotation_y(pred_yaw);
    let r_world = pred_rot * rest_local;
    let pred_rest = pred_pos + r_world;
    let omega = Vec3::new(0.0, yaw_rate, 0.0);
    let v_point = velocity + omega.cross(r_world);
    let mut lead = v_point * (stance_time * 0.5);
    lead.y = 0.0;
    let max_lead = finite_or(max_lead, 0.3).max(0.0);
    let l = lead.length();
    if l > max_lead && l > 1e-6 {
        lead *= max_lead / l;
    }
    let tx = pred_rest.x + lead.x;
    let tz = pred_rest.z + lead.z;
    let gy = safe_ground(ground_height_fn, tx, tz);
    Vec3::new(tx, gy + rest_height, tz)
}

fn compute_ground_normal(
    states: &[LimbGaitState],
    valid: &[bool],
    root: &Transform,
    ground_height_fn: &dyn Fn(f32, f32) -> f32,
) -> Vec3 {
    // Prefer the best-area triangle of grounded planted paws (plane of the paws).
    let mut pts: Vec<Vec3> = Vec::new();
    for (i, st) in states.iter().enumerate() {
        if valid.get(i).copied().unwrap_or(false) && !st.is_swinging && st.planted_world.is_finite() {
            pts.push(st.planted_world);
        }
    }
    if pts.len() >= 3 {
        let mut best_area = 0.0f32;
        let mut best_normal = Vec3::Y;
        for a in 0..pts.len() {
            for b in (a + 1)..pts.len() {
                for c in (b + 1)..pts.len() {
                    let n = (pts[b] - pts[a]).cross(pts[c] - pts[a]);
                    let area = n.length();
                    if area > best_area {
                        best_area = area;
                        if n.length_squared() > 1e-12 {
                            let mut nn = n / area;
                            if nn.y < 0.0 {
                                nn = -nn;
                            }
                            best_normal = nn;
                        }
                    }
                }
            }
        }
        if best_area > 1e-5 && best_normal.y > 0.05 && best_normal.is_finite() {
            return best_normal;
        }
    }
    // Fallback: terrain gradient under the root.
    let eps = 0.15f32;
    let h0 = safe_ground(ground_height_fn, root.pos.x, root.pos.z);
    let hx = (safe_ground(ground_height_fn, root.pos.x + eps, root.pos.z) - h0) / eps;
    let hz = (safe_ground(ground_height_fn, root.pos.x, root.pos.z + eps) - h0) / eps;
    let n = Vec3::new(-hx, 1.0, -hz);
    if n.is_finite() && n.length_squared() > 1e-8 && n.y > 0.05 {
        n.normalize()
    } else {
        Vec3::Y
    }
}

fn clamp_normal_slope(normal: Vec3, max_slope_rad: f32) -> Vec3 {
    let n = if normal.is_finite() && normal.length_squared() > 1e-8 {
        normal.normalize()
    } else {
        return Vec3::Y;
    };
    if n.y < 0.05 {
        return Vec3::Y;
    }
    let max_slope = finite_or(max_slope_rad, 0.65).clamp(0.0, 1.4);
    let q = Quat::from_rotation_arc(Vec3::Y, n);
    let rv = quat_to_rotvec(q);
    let len = rv.length();
    let clamped = if len > max_slope && len > 1e-6 {
        quat_from_rotvec(rv * (max_slope / len))
    } else {
        q
    };
    let out = clamped * Vec3::Y;
    if out.is_finite() && out.length_squared() > 1e-8 {
        out.normalize()
    } else {
        Vec3::Y
    }
}

fn apply_joint_world_translation(
    pose: &mut Pose,
    skeleton: &Skeleton,
    joint: usize,
    globals: &[Mat4],
    root: &Transform,
    world_delta: Vec3,
) {
    if !world_delta.is_finite() || world_delta.length_squared() < 1e-14 {
        return;
    }
    let pose_delta = root.rot.conjugate() * world_delta;
    let local_delta = match skeleton.joints.get(joint).and_then(|j| j.parent) {
        Some(p) => {
            let pr = globals
                .get(p)
                .map(|m| mat4_rot(*m))
                .unwrap_or(Quat::IDENTITY);
            pr.conjugate() * pose_delta
        }
        None => pose_delta,
    };
    if let Some(local) = pose.locals.get_mut(joint) {
        if local_delta.is_finite() {
            local.pos += local_delta;
        }
    }
}

fn apply_world_rotation_to_joint(
    pose: &mut Pose,
    skeleton: &Skeleton,
    joint: usize,
    globals: &[Mat4],
    root: &Transform,
    q_world: Quat,
) {
    if !q_world.is_finite() || q_world.length_squared() < 1e-12 {
        return;
    }
    let q_world = q_world.normalize();
    let pose_q = (root.rot.conjugate() * q_world * root.rot).normalize();
    let parent_rot_pose = skeleton.joints.get(joint).and_then(|j| j.parent).and_then(|p| globals.get(p)).map(|m| mat4_rot(*m)).unwrap_or(Quat::IDENTITY);
    let Some(local) = pose.locals.get_mut(joint) else { return };
    let new_local = (parent_rot_pose.conjugate() * pose_q * parent_rot_pose * local.rot).normalize();
    if new_local.is_finite() && new_local.length_squared() > 1e-10 {
        local.rot = clamp_joint_limit(skeleton, joint, new_local);
    }
}

#[cfg(test)]
mod gym_tests {
    use super::*;
    use crate::ik::{fk_globals, joint_limit_error};
    use nocturne_core::SIM_DT;
    use nocturne_rig::Skeleton;

    fn smooth01(x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }

    /// Flat ground near the origin that transitions smoothly into a 15-degree
    /// inclined plane tilted across both world axes (so pelvis pitch and roll
    /// both respond).
    fn test_terrain(x: f32, z: f32) -> f32 {
        let mask = smooth01((z + 3.2) / 0.8);
        let tan15 = 15.0f32.to_radians().tan();
        mask * tan15 * (0.6 * x + 0.8 * (z + 3.2))
    }

    struct PhaseState {
        gait: GaitKind,
        speed: f32,
        yaw_rate: f32,
    }

    fn schedule(t: f32) -> PhaseState {
        if t < 0.35 {
            PhaseState { gait: GaitKind::Idle, speed: 0.0, yaw_rate: 0.0 }
        } else if t < 1.15 {
            PhaseState { gait: GaitKind::Stalk, speed: 0.85, yaw_rate: 0.0 }
        } else if t < 2.35 {
            PhaseState { gait: GaitKind::Trot, speed: 2.2, yaw_rate: 0.0 }
        } else if t < 3.35 {
            // 180-degree pivot in place over one second.
            PhaseState { gait: GaitKind::PivotInPlace, speed: 0.0, yaw_rate: PI }
        } else if t < 4.45 {
            // Climb forward (+Z after the half turn) up the 15-degree ramp.
            PhaseState { gait: GaitKind::Trot, speed: 1.7, yaw_rate: 0.0 }
        } else {
            // Decelerate smoothly to a standing stop on the slope.
            let u = ((t - 4.45) / 0.55).clamp(0.0, 1.0);
            PhaseState { gait: GaitKind::Idle, speed: 1.7 * (1.0 - smooth01(u)), yaw_rate: 0.0 }
        }
    }

    #[test]
    fn wyvern_five_second_manoeuvre_locks_every_stance_paw_under_2mm() {
        let skel = Skeleton::winged_quadruped_wyvern();
        assert_eq!(skel.joints.len(), 74, "expected 74-bone wyvern");
        let mut solver = QuadrupedGaitSolver::from_skeleton(&skel);
        assert_eq!(solver.limbs.len(), 4, "auto-detected four paws");

        let mut root = Transform::IDENTITY; // pos: world XZ + ground base, rot: yaw
        let mut yaw = 0.0f32;
        let mut max_slip_step = 0.0f32;
        let mut max_slip_lock = 0.0f32;
        let mut max_ik_err = 0.0f32;
        let mut max_limit_err = 0.0f32;
        let mut max_swing_height = 0.0f32;
        let mut peak_tilt = 0.0f32;
        let mut final_tilt = 0.0f32;
        let mut final_pitch = 0.0f32;
        let mut final_roll = 0.0f32;
        let mut max_slope_pitch = 0.0f32;
        let mut max_slope_roll = 0.0f32;
        let mut prev_stance = vec![false; solver.limbs.len()];
        let mut prev_foot_world = vec![Vec3::ZERO; solver.limbs.len()];
        let mut total_swings = 0u32;
        let mut frames = 0usize;
        let dt = SIM_DT;
        let frames_total = (5.0 / dt).round() as usize;

        for frame in 0..frames_total {
            let t = frame as f32 * dt;
            let phase = schedule(t);
            solver.set_gait(phase.gait);

            // Velocity follows the current heading (so turning generates true
            // centripetal acceleration for tail counterbalance).
            let forward = Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
            let vel = forward * phase.speed;
            let gy = test_terrain(root.pos.x, root.pos.z);
            root.pos.y = gy;
            root.rot = Quat::from_rotation_y(yaw);

            let mut pose = Pose::bind_pose(&skel);
            let report = solver.update(&mut pose, &skel, dt, &root, vel, phase.yaw_rate, &test_terrain);
            frames += 1;

            assert!(report.max_stance_slip_m.is_finite());
            assert!(report.pelvis_world_rot.is_finite());
            assert_eq!(report.stance_slip_violations, 0, "solver slip violation at frame {frame} t={t}");
            assert!(pose.is_finite(), "pose not finite at frame {frame} t={t}");
            let globals = fk_globals(&skel, &pose.locals);
            for (j, m) in globals.iter().enumerate() {
                assert!(m.w_axis.truncate().is_finite(), "joint {j} NaN at frame {frame}");
            }
            for (j, local) in pose.locals.iter().enumerate() {
                assert!(local.pos.is_finite() && local.rot.is_finite(), "local {j} NaN");
                let err = joint_limit_error(&skel, j, local.rot);
                assert!(err.is_finite());
                max_limit_err = max_limit_err.max(err);
            }
            max_ik_err = max_ik_err.max(report.max_ik_error_m);
            max_slip_lock = max_slip_lock.max(report.max_stance_slip_m);
            total_swings += report
                .limbs
                .iter()
                .filter(|l| l.is_swinging)
                .count() as u32;

            // Independent FK-based stance slip verification.
            for (i, limb) in report.limbs.iter().enumerate() {
                let tip = solver.limbs[i].tip_joint;
                let foot_world = root.pos + root.rot * globals[tip].w_axis.truncate();
                if !limb.is_swinging && prev_stance[i] {
                    let step_slip = foot_world.distance(prev_foot_world[i]);
                    let lock_slip = foot_world.distance(solver.limb_states[i].planted_world);
                    assert!(
                        step_slip < 0.002,
                        "limb {i} step slip {step_slip:.5} m at t={t} frame {frame}"
                    );
                    assert!(
                        lock_slip < 0.002,
                        "limb {i} lock slip {lock_slip:.5} m at t={t} frame {frame}"
                    );
                    max_slip_step = max_slip_step.max(step_slip);
                    max_slip_lock = max_slip_lock.max(lock_slip);
                }
                prev_stance[i] = !limb.is_swinging;
                prev_foot_world[i] = foot_world;
                if limb.is_swinging {
                    max_swing_height = max_swing_height.max(limb.lift_weight);
                }
            }

            // Pelvis tilt diagnostics on the climbing / stop phases.
            if t >= 3.4 {
                peak_tilt = peak_tilt.max(report.pelvis_tilt_angle_rad);
            }
            if t >= 4.0 && t < 4.45 {
                max_slope_pitch = max_slope_pitch.max(report.pelvis_pitch_rad.abs());
                max_slope_roll = max_slope_roll.max(report.pelvis_roll_rad.abs());
            }
            final_tilt = report.pelvis_tilt_angle_rad;
            final_pitch = report.pelvis_pitch_rad;
            final_roll = report.pelvis_roll_rad;

            // Integrate the root after evaluating the current frame.
            if phase.gait != GaitKind::PivotInPlace {
                root.pos.x += vel.x * dt;
                root.pos.z += vel.z * dt;
            }
            yaw += phase.yaw_rate * dt;
        }

        let expected_tilt = 15.0f32.to_radians();
        println!(
            "gait gym: frames {frames} swings {total_swings} max_step_slip {:.6} m max_lock_slip {:.6} m \
             max_ik_err {:.6} m max_limit_err {:.6} max_lift {:.3} peak_tilt {:.2} deg final_tilt {:.2} deg \
             final_pitch {:.2} deg final_roll {:.2} deg max_pitch {:.2} max_roll {:.2}",
            max_slip_step,
            max_slip_lock,
            max_ik_err,
            max_limit_err,
            max_swing_height,
            peak_tilt.to_degrees(),
            final_tilt.to_degrees(),
            final_pitch.to_degrees(),
            final_roll.to_degrees(),
            max_slope_pitch.to_degrees(),
            max_slope_roll.to_degrees(),
        );

        assert!(max_slip_step < 0.002, "max stance slip {max_slip_step} m exceeds 2 mm");
        assert!(max_slip_lock < 0.002, "max paw lock error {max_slip_lock} m exceeds 2 mm");
        assert!(max_ik_err < 0.003, "max IK error {max_ik_err} m");
        assert!(max_limit_err < 1e-3, "anatomical limit exceeded by {max_limit_err} rad");
        assert!(total_swings > 10, "gait did not step: {total_swings} swing-limb frames");
        assert!(max_swing_height > 0.8, "swing lift bell weight did not peak: {max_swing_height}");
        assert!(
            (final_tilt - expected_tilt).abs() < 3.5f32.to_radians(),
            "pelvis tilt {:.2} deg did not track 15-degree slope (target {:.2})",
            final_tilt.to_degrees(),
            expected_tilt.to_degrees()
        );
        assert!(
            final_pitch.abs() > 6.0f32.to_radians() && final_roll.abs() > 5.0f32.to_radians(),
            "pelvis did not respond in both pitch ({:.2} deg) and roll ({:.2} deg)",
            final_pitch.to_degrees(),
            final_roll.to_degrees()
        );
        // Orientation matches the geometric 15-degree plane on both axes.
        let expected_pitch = (0.8f32 * expected_tilt.sin()).clamp(-1.0, 1.0).asin();
        let expected_roll = -(0.6f32 * expected_tilt.sin()).clamp(-1.0, 1.0).asin();
        assert!(
            (final_pitch - expected_pitch).abs() < 4.0f32.to_radians(),
            "pitch {:.2} deg vs expected {:.2} deg",
            final_pitch.to_degrees(),
            expected_pitch.to_degrees()
        );
        assert!(
            (final_roll - expected_roll).abs() < 4.0f32.to_radians(),
            "roll {:.2} deg vs expected {:.2} deg",
            final_roll.to_degrees(),
            expected_roll.to_degrees()
        );
        assert!(
            max_slope_pitch > 8.0f32.to_radians() && max_slope_roll > 6.0f32.to_radians(),
            "slope climb pitch/roll response too small: {:.2}/{:.2} deg",
            max_slope_pitch.to_degrees(),
            max_slope_roll.to_degrees()
        );
    }

    #[test]
    fn quadruped_solver_handles_edge_inputs_without_nan() {
        let skel = Skeleton::winged_quadruped_wyvern();
        let mut solver = QuadrupedGaitSolver::from_skeleton(&skel);
        let mut pose = Pose::bind_pose(&skel);
        let bad_root = Transform {
            pos: Vec3::new(f32::NAN, f32::INFINITY, f32::NAN),
            rot: Quat::from_xyzw(f32::NAN, 0.0, f32::NAN, 1.0),
            scale: Vec3::ONE,
        };
        let report = solver.update(
            &mut pose,
            &skel,
            f32::NAN,
            &bad_root,
            Vec3::new(f32::NAN, f32::INFINITY, f32::NAN),
            f32::NAN,
            &|_, _| f32::NAN,
        );
        assert!(report.max_stance_slip_m.is_finite());
        assert!(report.pelvis_world_rot.is_finite());
        assert!(pose.is_finite());

        // Unknown skeleton size safely degrades to a no-op report.
        let other = Skeleton::humanoid_warrior();
        let mut pose_other = Pose::bind_pose(&other);
        let second = solver.update(
            &mut pose_other,
            &other,
            SIM_DT,
            &Transform::IDENTITY,
            Vec3::ZERO,
            0.0,
            &|_, _| 0.0,
        );
        assert_eq!(second.grounded_limbs, 0);
        assert!(pose_other.is_finite());
    }
}
