//! Whole-body biomechanical skill compiler.
//!
//! High-level [`SkillBlueprint`] descriptions (phases, centre-of-mass curves,
//! spine coil yaw with kinetic-chain lag, 3D effector arcs, foot-lock schedule,
//! notifies, two-handed grip flag) compile into complete [`Clip`]s with dense
//! shortest-arc tracks and frame-accurate notifies.

use nocturne_core::{Quat, Vec3};
use nocturne_rig::{JointRole, Skeleton};

use crate::clip::{Clip, JointTrack, QuatKey, RootKey, RootMotionTrack, Vec3Key};
use crate::ik::{
    clamp_pose_to_limits, fk_globals, solve_fabrik, solve_two_bone_ik, solve_two_bone_ik_hinge,
};
use crate::pose::{AnimNotifyEvent, FootId, FootLockInterval, Pose};

pub use crate::{warrior_skills, wyvern_skills};

/// Phase of a combat maneuver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseKind {
    /// Windup / coil.
    Anticipation,
    /// Active strike / release.
    ActiveStrike,
    /// Follow-through overshoot.
    FollowThrough,
    /// Return to guard / stance.
    Recovery,
}

/// Easing curve for a [`SkillPhase`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    Linear,
    Smoothstep,
    EaseInCubic,
    ExplosiveQuintic,
    HeavyOvershoot,
}

impl Easing {
    pub fn eval(self, u: f32) -> f32 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Easing::Linear => u,
            Easing::Smoothstep => u * u * (3.0 - 2.0 * u),
            Easing::EaseInCubic => u * u * u,
            Easing::ExplosiveQuintic => u * u * u * u * u,
            Easing::HeavyOvershoot => {
                let c1 = 1.70158f32;
                let c3 = c1 + 1.0;
                let x = u - 1.0;
                1.0 + c3 * x * x * x + c1 * x * x
            }
        }
    }
}

/// One phase of a skill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkillPhase {
    pub kind: PhaseKind,
    pub duration_s: f32,
    pub easing: Easing,
}

/// Centre-of-mass keyframe: pelvis height offset, root displacement and torso
/// lean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComKeyframe {
    pub time_s: f32,
    /// Pelvis height offset from bind (negative = crouch), metres.
    pub pelvis_height_m: f32,
    /// Forward root displacement (positive = character forward `-Z`), metres.
    pub forward_m: f32,
    /// Lateral root displacement (positive = character right `+X`), metres.
    pub lateral_m: f32,
    /// Extra ballistic vertical arc, metres.
    pub ballistic_height_m: f32,
    /// Torso pitch (positive = lean back, negative = forward), radians.
    pub torso_pitch_rad: f32,
    /// Torso roll (positive = lean left), radians.
    pub torso_roll_rad: f32,
}

/// Scalar curve point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    pub time_s: f32,
    pub value: f32,
}

/// Target effector for a 3D arc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectorKind {
    SwordTip,
    HandR,
    ClawFrontL,
    ClawFrontR,
    TailTip,
    Jaw,
    WingTipL,
    WingTipR,
}

/// One key of an effector trajectory arc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcKey {
    pub time_s: f32,
    pub pos: [f32; 3],
    pub roll_rad: f32,
}

/// 3D Catmull-Rom / Bezier trajectory for a sword tip, hand or creature claw,
/// wing tip, jaw or tail tip.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectorArc {
    pub effector: EffectorKind,
    pub keys: Vec<ArcKey>,
}

/// High-level description of a whole-body combat maneuver.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillBlueprint {
    pub name: String,
    pub phases: Vec<SkillPhase>,
    pub com_keyframes: Vec<ComKeyframe>,
    pub spine_coil_yaw_curve: Vec<CurvePoint>,
    pub effector_arcs: Vec<EffectorArc>,
    pub foot_locks: Vec<FootLockInterval>,
    pub notifies: Vec<AnimNotifyEvent>,
    pub two_handed_grip: bool,
    pub looping: bool,
}

impl SkillBlueprint {
    pub fn total_duration_s(&self) -> f32 {
        self.phases.iter().map(|p| p.duration_s.max(0.0)).sum::<f32>().max(1e-3)
    }
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            phases: Vec::new(),
            com_keyframes: Vec::new(),
            spine_coil_yaw_curve: Vec::new(),
            effector_arcs: Vec::new(),
            foot_locks: Vec::new(),
            notifies: Vec::new(),
            two_handed_grip: false,
            looping: false,
        }
    }
    pub fn with_phases(mut self, phases: Vec<SkillPhase>) -> Self {
        self.phases = phases;
        self
    }
    pub fn with_com(mut self, keys: Vec<ComKeyframe>) -> Self {
        self.com_keyframes = keys;
        self
    }
    pub fn with_spine_coil(mut self, curve: Vec<CurvePoint>) -> Self {
        self.spine_coil_yaw_curve = curve;
        self
    }
    pub fn with_arc(mut self, arc: EffectorArc) -> Self {
        self.effector_arcs.push(arc);
        self
    }
    pub fn with_foot_locks(mut self, locks: Vec<FootLockInterval>) -> Self {
        self.foot_locks = locks;
        self
    }
    pub fn with_notifies(mut self, notifies: Vec<AnimNotifyEvent>) -> Self {
        self.notifies = notifies;
        self
    }
    pub fn with_two_handed_grip(mut self, on: bool) -> Self {
        self.two_handed_grip = on;
        self
    }
    pub fn with_looping(mut self, on: bool) -> Self {
        self.looping = on;
        self
    }
}

/// 1D Catmull-Rom curve sampler with clamped end tangents.
pub fn curve1(keys: &[(f32, f32)], t: f32) -> f32 {
    if keys.is_empty() {
        return 0.0;
    }
    if keys.len() == 1 || t <= keys[0].0 {
        return keys[0].1;
    }
    let last = keys.len() - 1;
    if t >= keys[last].0 {
        return keys[last].1;
    }
    let mut i = 0;
    while i + 1 < keys.len() && keys[i + 1].0 <= t {
        i += 1;
    }
    let i = i.min(last - 1);
    let (t0, v0) = keys[i];
    let (t1, v1) = keys[i + 1];
    let span = (t1 - t0).max(1e-6);
    let m0 = if i == 0 {
        (v1 - v0) / span
    } else {
        (v1 - keys[i - 1].1) / (t1 - keys[i - 1].0).max(1e-6)
    };
    let m1 = if i + 1 == last {
        (v1 - v0) / span
    } else {
        (keys[i + 2].1 - v0) / (keys[i + 2].0 - t0).max(1e-6)
    };
    let u = ((t - t0) / span).clamp(0.0, 1.0);
    let u2 = u * u;
    let u3 = u2 * u;
    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
    let h10 = u3 - 2.0 * u2 + u;
    let h01 = -2.0 * u3 + 3.0 * u2;
    let h11 = u3 - u2;
    h00 * v0 + h10 * span * m0 + h01 * v1 + h11 * span * m1
}

/// 3D Catmull-Rom sampler.
pub fn curve3(keys: &[(f32, Vec3)], t: f32) -> Vec3 {
    if keys.is_empty() {
        return Vec3::ZERO;
    }
    if keys.len() == 1 || t <= keys[0].0 {
        return keys[0].1;
    }
    let last = keys.len() - 1;
    if t >= keys[last].0 {
        return keys[last].1;
    }
    let mut i = 0;
    while i + 1 < keys.len() && keys[i + 1].0 <= t {
        i += 1;
    }
    let i = i.min(last - 1);
    let (t0, p0v) = keys[i];
    let (t1, p1v) = keys[i + 1];
    let span = (t1 - t0).max(1e-6);
    let m0 = if i == 0 {
        (p1v - p0v) / span
    } else {
        (p1v - keys[i - 1].1) / (t1 - keys[i - 1].0).max(1e-6)
    };
    let m1 = if i + 1 == last {
        (p1v - p0v) / span
    } else {
        (keys[i + 2].1 - p0v) / (keys[i + 2].0 - t0).max(1e-6)
    };
    let u = ((t - t0) / span).clamp(0.0, 1.0);
    let u2 = u * u;
    let u3 = u2 * u;
    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
    let h10 = u3 - 2.0 * u2 + u;
    let h01 = -2.0 * u3 + 3.0 * u2;
    let h11 = u3 - u2;
    p0v * h00 + m0 * (h10 * span) + p1v * h01 + m1 * (h11 * span)
}

pub(crate) fn smoothstep01(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Sample a pose function densely into linear, shortest-arc-continuous tracks.
pub fn bake_pose_clip(
    skeleton: &Skeleton,
    name: &str,
    duration_s: f32,
    looping: bool,
    sample_hz: f32,
    pose_fn: &dyn Fn(f32) -> Pose,
    root_motion: RootMotionTrack,
    notifies: Vec<AnimNotifyEvent>,
    foot_locks: Vec<FootLockInterval>,
    two_handed_grip: bool,
) -> Clip {
    let duration_s = duration_s.max(1e-3);
    let n_samples = ((duration_s * sample_hz).ceil() as usize).max(4);
    let n_keys = n_samples + 1;
    let mut times = Vec::with_capacity(n_keys);
    for k in 0..n_keys {
        let mut t = duration_s * k as f32 / n_samples as f32;
        if looping && k == n_samples {
            // Close the loop exactly on the first sample.
            t = duration_s;
        }
        times.push(t);
    }
    let joint_count = skeleton.joints.len();
    let mut poses: Vec<Pose> = Vec::with_capacity(n_keys);
    for &t in &times {
        let eval_t = if looping && (t - duration_s).abs() < 1e-6 { 0.0 } else { t };
        let mut pose = pose_fn(eval_t);
        clamp_pose_to_limits(&mut pose, skeleton);
        poses.push(pose);
    }
    let mut tracks: Vec<JointTrack> = Vec::new();
    let bind = Pose::bind_pose(skeleton);
    for j in 0..joint_count {
        let mut translation = Vec::new();
        let mut rotation = Vec::new();
        let mut scale = Vec::new();
        let mut move_pos = false;
        let mut move_rot = false;
        for pose in &poses {
            let local = pose.locals.get(j).copied().unwrap_or(bind.locals[j]);
            let bl = bind.locals[j];
            if local.pos.distance_squared(bl.pos) > 1e-10 {
                move_pos = true;
            }
            if crate::pose::quat_angle(local.rot, bl.rot) > 1e-5 {
                move_rot = true;
            }
        }
        if move_pos {
            for (k, &t) in times.iter().enumerate() {
                let pose = &poses[k];
                let local = pose.locals.get(j).copied().unwrap_or(bind.locals[j]);
                translation.push(Vec3Key::linear(t, local.pos));
            }
        }
        if move_rot {
            for (k, &t) in times.iter().enumerate() {
                let pose = &poses[k];
                let local = pose.locals.get(j).copied().unwrap_or(bind.locals[j]);
                rotation.push(QuatKey::linear(t, local.rot));
            }
        }
        if !scale.is_empty() || move_pos || move_rot {
            tracks.push(JointTrack { joint: j, translation, rotation, scale: scale.drain(..).collect() });
        }
    }
    let mut clip = Clip::from_tracks(name, duration_s, looping, tracks, root_motion, notifies, foot_locks);
    clip.two_handed_grip = two_handed_grip;
    clip
}

/// Compiler for generic [`SkillBlueprint`]s (builds a full clip from phases,
/// CoM keys, spine coil yaw, effector arcs, foot locks and notifies).
#[derive(Clone, Copy, Debug)]
pub struct SkillCompiler {
    pub sample_hz: f32,
}

impl Default for SkillCompiler {
    fn default() -> Self {
        Self { sample_hz: 30.0 }
    }
}

impl SkillCompiler {
    pub fn compile_blueprint(&self, blueprint: &SkillBlueprint, skeleton: &Skeleton) -> Clip {
        let duration = blueprint.total_duration_s();
        // CoM curves.
        let com_keys: Vec<(f32, ComKeyframe)> = blueprint.com_keyframes.iter().map(|k| (k.time_s, *k)).collect();
        let sample_com = |t: f32| -> ComKeyframe {
            if com_keys.is_empty() {
                return ComKeyframe {
                    time_s: 0.0,
                    pelvis_height_m: 0.0,
                    forward_m: 0.0,
                    lateral_m: 0.0,
                    ballistic_height_m: 0.0,
                    torso_pitch_rad: 0.0,
                    torso_roll_rad: 0.0,
                };
            }
            let f = |get: &dyn Fn(&ComKeyframe) -> f32| -> f32 {
                let keys: Vec<(f32, f32)> = com_keys.iter().map(|(t, k)| (*t, get(k))).collect();
                curve1(&keys, t)
            };
            ComKeyframe {
                time_s: t,
                pelvis_height_m: f(&|k| k.pelvis_height_m),
                forward_m: f(&|k| k.forward_m),
                lateral_m: f(&|k| k.lateral_m),
                ballistic_height_m: f(&|k| k.ballistic_height_m),
                torso_pitch_rad: f(&|k| k.torso_pitch_rad),
                torso_roll_rad: f(&|k| k.torso_roll_rad),
            }
        };
        let spine_keys: Vec<(f32, f32)> = blueprint.spine_coil_yaw_curve.iter().map(|p| (p.time_s, p.value)).collect();
        let arc_curves: Vec<(EffectorKind, Vec<(f32, Vec3)>, Vec<(f32, f32)>)> = blueprint
            .effector_arcs
            .iter()
            .map(|a| {
                let pk: Vec<(f32, Vec3)> = a.keys.iter().map(|k| (k.time_s, Vec3::from_array(k.pos))).collect();
                let rk: Vec<(f32, f32)> = a.keys.iter().map(|k| (k.time_s, k.roll_rad)).collect();
                (a.effector, pk, rk)
            })
            .collect();
        let pelvis = skeleton.find_joint(JointRole::Pelvis).unwrap_or(0);
        let spine_chain: Vec<usize> = skeleton
            .joints
            .iter()
            .enumerate()
            .filter(|(_, j)| matches!(j.role, JointRole::Spine | JointRole::Chest))
            .map(|(i, _)| i)
            .collect();
        let pose_fn = |t: f32| -> Pose {
            let mut pose = Pose::bind_pose(skeleton);
            let com = sample_com(t);
            if pelvis < pose.locals.len() {
                pose.locals[pelvis].pos.y += com.pelvis_height_m;
                let q = Quat::from_rotation_x(com.torso_pitch_rad * 0.25) * Quat::from_rotation_z(com.torso_roll_rad * 0.25);
                pose.locals[pelvis].rot = (skeleton.joints[pelvis].bind_local.rot * q).normalize();
            }
            let n = skeleton.joints.len();
            for (k, &j) in spine_chain.iter().enumerate() {
                let lag = 0.025 * (k as f32 + 1.0);
                let yaw = if spine_keys.is_empty() {
                    0.0
                } else {
                    curve1(&spine_keys, t - lag) / spine_chain.len().max(1) as f32
                };
                let pitch = com.torso_pitch_rad / spine_chain.len().max(1) as f32;
                let roll = com.torso_roll_rad / spine_chain.len().max(1) as f32;
                let q = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(roll);
                pose.locals[j].rot = (skeleton.joints[j].bind_local.rot * q).normalize();
            }
            let _ = n;
            // Effector arcs.
            for (kind, pk, rk) in &arc_curves {
                let target = curve3(pk, t);
                let roll = curve1(rk, t);
                match kind {
                    EffectorKind::HandR => {
                        if let (Some(ua), Some(fa), Some(h)) = (
                            skeleton.joint_index("upperarm_r"),
                            skeleton.joint_index("forearm_r"),
                            skeleton.joint_index("hand_r"),
                        ) {
                            let globals = fk_globals(skeleton, &pose.locals);
                            let shoulder = globals[ua].w_axis.truncate();
                            let pole = shoulder + Vec3::new(0.5, -0.4, 0.2);
                            solve_two_bone_ik(&mut pose, skeleton, ua, fa, h, target, pole);
                        }
                    }
                    EffectorKind::SwordTip => {
                        if let (Some(ua), Some(fa), Some(h)) = (
                            skeleton.joint_index("upperarm_r"),
                            skeleton.joint_index("forearm_r"),
                            skeleton.joint_index("hand_r"),
                        ) {
                            let globals = fk_globals(skeleton, &pose.locals);
                            let shoulder = globals[ua].w_axis.truncate();
                            let dir = (target - shoulder).normalize_or_zero();
                            let grip = shoulder + dir * 0.36;
                            let pole = shoulder + Vec3::new(0.5, -0.4, 0.2);
                            solve_two_bone_ik(&mut pose, skeleton, ua, fa, h, grip, pole);
                        }
                    }
                    EffectorKind::ClawFrontL | EffectorKind::ClawFrontR => {
                        let name = if matches!(kind, EffectorKind::ClawFrontL) { "foot_front_l" } else { "foot_front_r" };
                        if let Some(tip) = skeleton.joint_index(name) {
                            if let Some(mid) = skeleton.joints[tip].parent {
                                if let Some(root) = skeleton.joints[mid].parent {
                                    let pole = target + Vec3::new(0.0, 0.12, 0.5);
                                    solve_two_bone_ik_hinge(&mut pose, skeleton, root, mid, tip, target, pole, Vec3::X, -1.0, 2.15);
                                }
                            }
                        }
                    }
                    EffectorKind::TailTip => {
                        let tail: Vec<usize> = (0..8u8).filter_map(|i| skeleton.find_joint(JointRole::Tail(i))).collect();
                        if tail.len() >= 2 {
                            let _ = solve_fabrik(&mut pose, skeleton, &tail, target, 6, &[0.45; 8]);
                        }
                    }
                    EffectorKind::WingTipL | EffectorKind::WingTipR => {
                        let suffix = if matches!(kind, EffectorKind::WingTipL) { "l" } else { "r" };
                        let chain: Vec<usize> = ["wing_shoulder_", "wing_elbow_", "wing_wrist_", "wing_tip_"]
                            .iter()
                            .filter_map(|p| skeleton.joint_index(&format!("{p}{suffix}")))
                            .collect();
                        if chain.len() >= 2 {
                            let _ = solve_fabrik(&mut pose, skeleton, &chain, target, 6, &[0.8; 4]);
                        }
                    }
                    EffectorKind::Jaw => {
                        if let Some(j) = skeleton.find_joint(JointRole::Jaw) {
                            let q = Quat::from_rotation_x(-roll.abs());
                            pose.locals[j].rot = (skeleton.joints[j].bind_local.rot * q).normalize();
                        }
                    }
                }
            }
            clamp_pose_to_limits(&mut pose, skeleton);
            pose
        };
        let root_motion = if blueprint.com_keyframes.len() >= 2 {
            RootMotionTrack::sampled(duration, 60.0, |t| {
                let com = sample_com(t);
                RootKey::new(t, Vec3::new(com.lateral_m, com.ballistic_height_m, -com.forward_m), 0.0)
            })
        } else {
            RootMotionTrack::new(duration)
        };
        bake_pose_clip(
            skeleton,
            &blueprint.name,
            duration,
            blueprint.looping,
            self.sample_hz,
            &pose_fn,
            root_motion,
            blueprint.notifies.clone(),
            blueprint.foot_locks.clone(),
            blueprint.two_handed_grip,
        )
    }
}

// Re-export helper so submodules can use compact quaternion construction.
pub(crate) fn rot_xyz(x: f32, y: f32, z: f32) -> Quat {
    (Quat::from_rotation_y(y) * Quat::from_rotation_x(x) * Quat::from_rotation_z(z)).normalize()
}

/// Helper to build a pair of `HitboxActive`/`BladeTrail` window notifies.
pub(crate) fn window_notifies(
    t_on: f32,
    t_off: f32,
    hitbox_id: Option<u16>,
    sockets: (&str, &str),
    trail_color: Option<[f32; 3]>,
    trail_intensity: f32,
) -> Vec<AnimNotifyEvent> {
    use crate::pose::AnimNotifyKind;
    let mut out = Vec::new();
    if let Some(id) = hitbox_id {
        out.push(AnimNotifyEvent {
            time_s: t_on,
            kind: AnimNotifyKind::HitboxActive {
                id,
                socket_start: sockets.0.to_string(),
                socket_end: sockets.1.to_string(),
                active: true,
            },
        });
        out.push(AnimNotifyEvent {
            time_s: t_off,
            kind: AnimNotifyKind::HitboxActive {
                id,
                socket_start: sockets.0.to_string(),
                socket_end: sockets.1.to_string(),
                active: false,
            },
        });
    }
    if let Some(color) = trail_color {
        out.push(AnimNotifyEvent {
            time_s: t_on,
            kind: AnimNotifyKind::BladeTrail { active: true, intensity: trail_intensity, color },
        });
        out.push(AnimNotifyEvent {
            time_s: t_off,
            kind: AnimNotifyKind::BladeTrail { active: false, intensity: 0.0, color },
        });
    }
    out
}

pub(crate) fn foot_lock(foot: FootId, t_start: f32, t_end: f32) -> FootLockInterval {
    FootLockInterval::new(foot, t_start, t_end)
}
