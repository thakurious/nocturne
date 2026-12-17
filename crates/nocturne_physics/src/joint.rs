//! Articulated joints: warm-started Rapier impulse joints behind a stable, backend-free API.

use crate::body::BodyHandle;
use glam::{Quat, Vec3};
use rapier3d::prelude as rp;

/// Generational handle to a joint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JointHandle(pub u32, pub u32);

/// Motor parameters shared by revolute and prismatic joints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointMotor {
    pub target_pos: Option<f32>,
    pub target_vel: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub max_force: f32,
}

/// 3-DOF angular PD motor for spherical joints.
///
/// `target_rot` is the target relative rotation of body B expressed in body A's
/// local frame (`rot_a^-1 * rot_b`). The three angular axes are driven by
/// Rapier force-based motors; the target quaternion is projected onto exact
/// per-axis sine targets so a full 3-axis orientation is reachable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngularPdMotor {
    pub stiffness: f32,
    pub damping: f32,
    pub max_torque: f32,
    pub target_rot: Quat,
}

impl Default for AngularPdMotor {
    fn default() -> Self {
        Self {
            stiffness: 80.0,
            damping: 16.0,
            max_torque: 60.0,
            target_rot: Quat::IDENTITY,
        }
    }
}

/// Optional angular limits for [`JointDesc::SphericalMotor`].
///
/// Capsule-limb convention: local Y is the bone/twist axis, X and Z are the
/// swing axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngularLimits {
    /// Symmetric swing half-angle (radians) on the local X and Z axes.
    pub swing_rad: Option<f32>,
    /// Optional twist range `(min, max)` radians on the local Y axis.
    pub twist_rad: Option<(f32, f32)>,
}

/// Joint description. Anchors are local to each body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointDesc {
    Spherical {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
    },
    SphericalMotor {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
        motor: AngularPdMotor,
        limits: Option<AngularLimits>,
    },
    Revolute {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
        axis: Vec3,
        limits: Option<(f32, f32)>,
        motor: Option<JointMotor>,
    },
    Prismatic {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
        axis: Vec3,
        limits: Option<(f32, f32)>,
        motor: Option<JointMotor>,
    },
    Spring {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
        rest_length: f32,
        stiffness: f32,
        damping: f32,
    },
}

/// Per-axis target angles for Rapier's angular motors from a desired relative
/// quaternion. Rapier's angular motor error compares `sin(angle/2) * axis`
/// components, so `2 * asin(q.xyz)` reproduces the exact target rotation.
pub fn angular_motor_target_angles(rot: Quat) -> [f32; 3] {
    let q = if rot.is_finite() && rot.length_squared() > 1e-10 {
        rot.normalize()
    } else {
        Quat::IDENTITY
    };
    let q = if q.w < 0.0 {
        Quat::from_xyzw(-q.x, -q.y, -q.z, -q.w)
    } else {
        q
    };
    let conv = |v: f32| 2.0 * v.clamp(-1.0, 1.0).asin();
    [conv(q.x), conv(q.y), conv(q.z)]
}

pub(crate) struct JointRecord {
    pub rp_handle: rp::ImpulseJointHandle,
    pub body_a: BodyHandle,
    pub body_b: BodyHandle,
    pub anchor_a: Vec3,
    pub anchor_b: Vec3,
    /// True for [`JointDesc::SphericalMotor`] joints whose 3-DOF angular
    /// targets can be updated through `set_joint_target_rotation`.
    pub spherical_motor: bool,
}

pub(crate) struct JointSlot {
    pub gen: u32,
    pub joint: Option<JointRecord>,
}
