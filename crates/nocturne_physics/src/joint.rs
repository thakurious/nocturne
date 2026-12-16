//! Articulated joints: warm-started Rapier impulse joints behind a stable, backend-free API.

use crate::body::BodyHandle;
use glam::Vec3;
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

/// Joint description. Anchors are local to each body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointDesc {
    Spherical { body_a: BodyHandle, body_b: BodyHandle, anchor_a: Vec3, anchor_b: Vec3 },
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

pub(crate) struct JointRecord {
    pub rp_handle: rp::ImpulseJointHandle,
    pub body_a: BodyHandle,
    pub body_b: BodyHandle,
    pub anchor_a: Vec3,
    pub anchor_b: Vec3,
}

pub(crate) struct JointSlot {
    pub gen: u32,
    pub joint: Option<JointRecord>,
}
