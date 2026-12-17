//! Poses, animation notifies, root-motion tracks and foot-lock intervals.
//!
//! Conventions match `nocturne_core` / `nocturne_rig`: right-handed, `+Y` up,
//! `-Z` forward, metres, seconds. A [`Pose`] stores one local TRS transform per
//! skeleton joint (same order as `Skeleton::joints`) plus the root-motion delta.

use nocturne_core::{Quat, Transform, Vec3};

use nocturne_rig::Skeleton;

/// Which foot a notify or contact refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FootSide {
    Left,
    Right,
}

/// A single animation notify marker. Window-style notifies carry an `active`
/// boolean: the skill compiler emits an opening (`true`) and closing (`false`)
/// event at frame-accurate times.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimNotifyKind {
    HitboxActive {
        id: u16,
        socket_start: String,
        socket_end: String,
        active: bool,
    },
    IFrameWindow {
        active: bool,
    },
    ParryWindow {
        active: bool,
    },
    ComboCancelWindow {
        active: bool,
    },
    FootPlant {
        foot: FootSide,
        intensity: f32,
    },
    BladeTrail {
        active: bool,
        intensity: f32,
        color: [f32; 3],
    },
    AudioCue {
        tag: String,
        intensity: f32,
    },
    CameraShake {
        trauma: f32,
    },
    HitStop {
        duration_s: f32,
    },
    DustBurst {
        socket: String,
        intensity: f32,
    },
}

/// One timed notify inside a [`crate::clip::Clip`].
#[derive(Clone, Debug, PartialEq)]
pub struct AnimNotifyEvent {
    pub time_s: f32,
    pub kind: AnimNotifyKind,
}

/// Identifies a foot/paw for ground-contact locking. Humanoids use `Left` /
/// `Right`; quadruped creatures use the four paw slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FootId {
    Left,
    Right,
    FrontLeft,
    FrontRight,
    HindLeft,
    HindRight,
}

impl FootId {
    /// Joint name of the foot / hock / paw joint in the template skeletons.
    pub fn joint_name(self) -> &'static str {
        match self {
            FootId::Left => "foot_l",
            FootId::Right => "foot_r",
            FootId::FrontLeft => "foot_front_l",
            FootId::FrontRight => "foot_front_r",
            FootId::HindLeft => "foot_hind_l",
            FootId::HindRight => "foot_hind_r",
        }
    }

    /// Notify side used by [`AnimNotifyKind::FootPlant`].
    pub fn side(self) -> FootSide {
        match self {
            FootId::Left | FootId::FrontLeft | FootId::HindLeft => FootSide::Left,
            FootId::Right | FootId::FrontRight | FootId::HindRight => FootSide::Right,
        }
    }

    /// The four quadruped paws.
    pub const ALL_QUAD: [FootId; 4] = [
        FootId::FrontLeft,
        FootId::FrontRight,
        FootId::HindLeft,
        FootId::HindRight,
    ];

    /// The two humanoid feet.
    pub const ALL_BIPED: [FootId; 2] = [FootId::Left, FootId::Right];
}

/// Explicit ground-contact window for one foot/paw. The foot-lock solver pins
/// the foot for the whole interval (with a 0.06 s smooth ramp at the edges).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootLockInterval {
    pub foot: FootId,
    pub t_start: f32,
    pub t_end: f32,
}

impl FootLockInterval {
    pub fn new(foot: FootId, t_start: f32, t_end: f32) -> Self {
        Self { foot, t_start: t_start.min(t_end), t_end: t_start.max(t_end) }
    }

    pub fn contains(&self, t: f32) -> bool {
        t >= self.t_start && t <= self.t_end
    }
}

/// One frame's local skeletal pose plus extracted root-motion delta.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// Local TRS per joint, matching `Skeleton::joints.len()`.
    pub locals: Vec<Transform>,
    /// Frame root-motion displacement & rotation delta (world/character space).
    pub root_delta: Transform,
    /// Free-form flags (bit 0 = two-handed grip solved, bit 1 = foot lock
    /// applied, bit 2 = inertialized, bit 3 = hit-stop frozen).
    pub flags: u32,
}

pub const POSE_FLAG_TWO_HANDED_SOLVED: u32 = 1 << 0;
pub const POSE_FLAG_FOOT_LOCKED: u32 = 1 << 1;
pub const POSE_FLAG_INERTIALIZED: u32 = 1 << 2;
pub const POSE_FLAG_HITSTOP: u32 = 1 << 3;
/// Pose-warping post-graph hook ran on this frame.
pub const POSE_FLAG_POSE_WARPED: u32 = 1 << 4;
/// Motion-warping post-graph hook ran on this frame.
pub const POSE_FLAG_MOTION_WARPED: u32 = 1 << 5;
/// Full-body IK post-graph hook ran on this frame.
pub const POSE_FLAG_FULL_BODY_IK: u32 = 1 << 6;

impl Pose {
    /// Bind/T-pose for a skeleton.
    pub fn bind_pose(skel: &Skeleton) -> Self {
        Self {
            locals: skel.joints.iter().map(|j| j.bind_local).collect(),
            root_delta: Transform::IDENTITY,
            flags: 0,
        }
    }

    /// Blend two poses with shortest-arc slerp for rotations.
    pub fn lerp(a: &Pose, b: &Pose, t: f32) -> Pose {
        let t = t.clamp(0.0, 1.0);
        let n = a.locals.len().min(b.locals.len());
        let mut locals = Vec::with_capacity(n);
        for i in 0..n {
            locals.push(lerp_transform(&a.locals[i], &b.locals[i], t));
        }
        Pose {
            locals,
            root_delta: lerp_transform(&a.root_delta, &b.root_delta, t),
            flags: a.flags | b.flags,
        }
    }

    /// Masked blend `base -> overlay` using per-joint weights in `[0,1]`.
    ///
    /// `mask` is sampled with `mask.weight(i) * weight`.
    pub fn blend_masked(base: &Pose, overlay: &Pose, mask: &BoneMask, weight: f32) -> Pose {
        let n = base.locals.len().min(overlay.locals.len());
        let w_all = weight.clamp(0.0, 1.0);
        let mut locals = Vec::with_capacity(n);
        for i in 0..n {
            let w = (mask.weight(i) * w_all).clamp(0.0, 1.0);
            locals.push(lerp_transform(&base.locals[i], &overlay.locals[i], w));
        }
        Pose { locals, root_delta: lerp_transform(&base.root_delta, &overlay.root_delta, w_all), flags: base.flags | overlay.flags }
    }

    /// Compose an additive local-delta pose onto `base` at `weight`.
    ///
    /// `additive_delta` is a delta relative to the bind/identity pose (rotation
    /// identity = no offset, translation zero = no offset, scale one = no
    /// offset). Use [`Pose::additive_from_reference`] to extract an exact delta
    /// from any animated pose against a reference pose (bind or a base frame),
    /// so breathing/flinch layers compose with zero drift.
    pub fn apply_additive(base: &Pose, additive_delta: &Pose, weight: f32) -> Pose {
        let w = weight.clamp(0.0, 1.0);
        let n = base.locals.len().min(additive_delta.locals.len());
        let mut locals = Vec::with_capacity(n);
        for i in 0..n {
            let b = base.locals[i];
            let d = additive_delta.locals[i];
            let rot = if d.rot.length_squared() < 1e-12 {
                b.rot
            } else {
                b.rot * slerp_identity(d.rot.normalize(), w)
            };
            let pos = b.pos + d.pos * w;
            let scale = Vec3::new(
                b.scale.x * (1.0 + (d.scale.x - 1.0) * w),
                b.scale.y * (1.0 + (d.scale.y - 1.0) * w),
                b.scale.z * (1.0 + (d.scale.z - 1.0) * w),
            );
            locals.push(Transform { pos, rot: rot.normalize(), scale });
        }
        let root_pos = base.root_delta.pos + additive_delta.root_delta.pos * w;
        let root_rot = base.root_delta.rot * slerp_identity(additive_delta.root_delta.rot.normalize(), w);
        Pose {
            locals,
            root_delta: Transform { pos: root_pos, rot: root_rot.normalize(), scale: base.root_delta.scale },
            flags: base.flags | additive_delta.flags,
        }
    }

    /// Alias for [`Pose::additive_from_reference`]: exact additive delta that
    /// takes `reference` to `pose`.
    pub fn difference_from_ref(reference: &Pose, pose: &Pose) -> Pose {
        Self::additive_from_reference(reference, pose)
    }

    /// Extract the exact additive local delta that takes `reference` to `pose`.
    pub fn additive_from_reference(reference: &Pose, pose: &Pose) -> Pose {
        let n = reference.locals.len().min(pose.locals.len());
        let mut locals = Vec::with_capacity(n);
        for i in 0..n {
            let r = reference.locals[i];
            let p = pose.locals[i];
            let rot = (p.rot * r.rot.conjugate()).normalize();
            let pos = p.pos - r.pos;
            let scale = Vec3::new(
                if r.scale.x.abs() > 1e-8 { p.scale.x / r.scale.x } else { 1.0 },
                if r.scale.y.abs() > 1e-8 { p.scale.y / r.scale.y } else { 1.0 },
                if r.scale.z.abs() > 1e-8 { p.scale.z / r.scale.z } else { 1.0 },
            );
            locals.push(Transform { pos, rot, scale });
        }
        let root_rot = (pose.root_delta.rot * reference.root_delta.rot.conjugate()).normalize();
        Pose {
            locals,
            root_delta: Transform {
                pos: pose.root_delta.pos - reference.root_delta.pos,
                rot: root_rot,
                scale: Vec3::ONE,
            },
            flags: pose.flags,
        }
    }

    /// Number of joints in this pose.
    pub fn joint_count(&self) -> usize {
        self.locals.len()
    }

    /// True when every transform contains only finite values.
    pub fn is_finite(&self) -> bool {
        self.locals.iter().all(transform_is_finite) && transform_is_finite(&self.root_delta)
    }
}

/// Per-joint blend mask.
#[derive(Clone, Debug, PartialEq)]
pub struct BoneMask {
    weights: Vec<f32>,
}

impl BoneMask {
    pub fn none(skel: &Skeleton) -> Self {
        Self { weights: vec![0.0; skel.joints.len()] }
    }

    pub fn full(skel: &Skeleton) -> Self {
        Self { weights: vec![1.0; skel.joints.len()] }
    }

    /// Upper body mask: pelvis/legs stay at 0, spine/chest/neck/head/arms and
    /// secondary head/chest attachments get weight 1.
    pub fn upper_body(skel: &Skeleton) -> Self {
        use nocturne_rig::JointRole::*;
        let mut weights = vec![0.0; skel.joints.len()];
        for (i, j) in skel.joints.iter().enumerate() {
            let upper = matches!(
                j.role,
                Spine
                    | Chest
                    | Neck
                    | Head
                    | Jaw
                    | ClavicleL
                    | ClavicleR
                    | UpperArmL
                    | UpperArmR
                    | UpperArmTwistL
                    | UpperArmTwistR
                    | ForearmL
                    | ForearmR
                    | ForearmTwistL
                    | ForearmTwistR
                    | HandL
                    | HandR
                    | Plume(_)
                    | WingShoulderL
                    | WingShoulderR
                    | WingElbowL
                    | WingElbowR
                    | WingWristL
                    | WingWristR
                    | WingTipL
                    | WingTipR
            );
            let is_upper = upper
                || matches!(j.role, Custom(id) if id == 20 || id == 21 || id == 22 || id == 23 || (24..=26).contains(&id));
            if is_upper {
                // Inherit from ancestors so a mask never produces a detached
                // child when the parent is masked out.
                weights[i] = 1.0;
            }
        }
        // Everything descending from spine/chest is upper body; legs stay 0.
        let mut weights = weights;
        for (i, j) in skel.joints.iter().enumerate() {
            if weights[i] == 0.0 {
                if let Some(p) = j.parent {
                    if weights[p] > 0.0 && !is_leg_role(j.role) {
                        weights[i] = 1.0;
                    }
                }
            }
        }
        Self { weights }
    }

    /// Weight 1 for `root_joint` and every descendant, 0 elsewhere.
    pub fn subtree(skel: &Skeleton, root_joint: usize) -> Self {
        let mut weights = vec![0.0; skel.joints.len()];
        if root_joint < weights.len() {
            weights[root_joint] = 1.0;
        }
        for i in 0..skel.joints.len() {
            if let Some(p) = skel.joints[i].parent {
                if p < i && weights[p] > 0.0 && i != root_joint {
                    weights[i] = weights[p];
                }
            }
        }
        Self { weights }
    }

    pub fn from_joint(skel: &Skeleton, joint: usize) -> Self {
        Self::subtree(skel, joint)
    }

    pub fn set(&mut self, joint: usize, w: f32) {
        if joint < self.weights.len() {
            self.weights[joint] = w.clamp(0.0, 1.0);
        }
    }

    pub fn weight(&self, joint: usize) -> f32 {
        self.weights.get(joint).copied().unwrap_or(0.0)
    }

    /// Element-wise product of two masks.
    pub fn multiply(&self, other: &BoneMask) -> BoneMask {
        let n = self.weights.len().min(other.weights.len());
        BoneMask {
            weights: (0..n).map(|i| self.weights[i] * other.weights[i]).collect(),
        }
    }

    pub fn inverted(&self) -> BoneMask {
        BoneMask { weights: self.weights.iter().map(|w| 1.0 - *w).collect() }
    }
}

fn is_leg_role(role: nocturne_rig::JointRole) -> bool {
    use nocturne_rig::JointRole::*;
    matches!(
        role,
        Pelvis
            | ThighL
            | ThighR
            | ThighTwistL
            | ThighTwistR
            | ShinL
            | ShinR
            | FootL
            | FootR
            | ToeL
            | ToeR
    )
}

/// Transform interpolation with shortest-arc quaternion slerp.
pub fn lerp_transform(a: &Transform, b: &Transform, t: f32) -> Transform {
    Transform {
        pos: a.pos.lerp(b.pos, t),
        rot: slerp(a.rot, b.rot, t),
        scale: a.scale.lerp(b.scale, t),
    }
}

/// Rotate `q` toward identity by fraction `w` (shortest arc).
pub fn slerp_identity(q: Quat, w: f32) -> Quat {
    if w <= 0.0 {
        return Quat::IDENTITY;
    }
    if w >= 1.0 {
        return q;
    }
    slerp(Quat::IDENTITY, q, w)
}

/// Shortest-arc quaternion spherical interpolation.
pub fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let t = t.clamp(0.0, 1.0);
    let mut b = b;
    let mut dot = a.dot(b);
    if dot < 0.0 {
        b = Quat::from_xyzw(-b.x, -b.y, -b.z, -b.w);
        dot = -dot;
    }
    if dot > 0.9995 {
        let r = Quat::from_xyzw(
            a.x + (b.x - a.x) * t,
            a.y + (b.y - a.y) * t,
            a.z + (b.z - a.z) * t,
            a.w + (b.w - a.w) * t,
        );
        return r.normalize();
    }
    let theta_0 = dot.clamp(-1.0, 1.0).acos();
    let theta = theta_0 * t;
    let sin_0 = theta_0.sin();
    let sin_1 = theta.sin();
    let s0 = (theta_0 - theta).sin() / sin_0;
    let s1 = sin_1 / sin_0;
    let r = Quat::from_xyzw(
        a.x * s0 + b.x * s1,
        a.y * s0 + b.y * s1,
        a.z * s0 + b.z * s1,
        a.w * s0 + b.w * s1,
    );
    if r.length_squared() < 1e-12 {
        a
    } else {
        r.normalize()
    }
}

/// Shortest-arc angle between two rotations in radians `[0, pi]`.
/// Computed from the relative quaternion's `atan2` so tiny angles keep full
/// f32 precision (no `acos` cancellation near identity).
pub fn quat_angle(a: Quat, b: Quat) -> f32 {
    let d = (a.normalize() * b.conjugate()).normalize();
    let v = Vec3::new(d.x, d.y, d.z).length();
    2.0 * v.atan2(d.w.abs())
}

/// Rotation vector (`axis * angle`, shortest arc) for a quaternion.
pub fn quat_to_rotvec(q: Quat) -> Vec3 {
    let q = if q.w < 0.0 {
        Quat::from_xyzw(-q.x, -q.y, -q.z, -q.w)
    } else {
        q
    };
    let v = Vec3::new(q.x, q.y, q.z);
    let len = v.length();
    if len < 1e-8 {
        return v * 2.0;
    }
    let angle = 2.0 * len.atan2(q.w);
    (v / len) * angle
}

/// Quaternion from a rotation vector (`axis * angle`).
pub fn quat_from_rotvec(v: Vec3) -> Quat {
    let angle = v.length();
    if angle < 1e-8 {
        return Quat::IDENTITY;
    }
    Quat::from_axis_angle(v / angle, angle)
}

pub fn transform_is_finite(t: &Transform) -> bool {
    t.pos.is_finite() && t.rot.is_finite() && t.scale.is_finite() && t.rot.length_squared() > 1e-12
}
