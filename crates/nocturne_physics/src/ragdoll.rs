//! Active ragdoll chains: kinematic root anchor + dynamic capsule links driven
//! toward animated target poses by 3-DOF spherical PD motors, so collisions and
//! blade/claw impacts cause genuine physical recoil and smooth recovery.

use glam::{Quat, Vec3};

use crate::body::{BodyDesc, BodyHandle};
use crate::joint::{AngularLimits, AngularPdMotor, JointDesc, JointHandle};
use crate::shape::Shape;
use crate::world::PhysicsWorld;

/// Configuration for an [`ActiveRagdollChain`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollChainConfig {
    pub link_count: usize,
    /// Distance between consecutive joint pivots (metres).
    pub link_length: f32,
    pub radius: f32,
    pub density: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub max_torque: f32,
    /// Optional symmetric swing half-angle limit (radians).
    pub swing_limit: Option<f32>,
    /// Optional twist range `(min, max)` radians about the bone axis.
    pub twist_limit: Option<(f32, f32)>,
    pub gravity_scale: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub friction: f32,
}

impl Default for RagdollChainConfig {
    fn default() -> Self {
        Self {
            link_count: 4,
            link_length: 0.35,
            radius: 0.07,
            density: 300.0,
            stiffness: 220.0,
            damping: 36.0,
            max_torque: 120.0,
            swing_limit: Some(1.0),
            twist_limit: Some((-0.9, 0.9)),
            gravity_scale: 1.0,
            linear_damping: 0.15,
            angular_damping: 0.35,
            friction: 0.5,
        }
    }
}

/// Kinematic root anchor followed by a chain of dynamic capsule links joined by
/// 3-DOF spherical PD motors.
#[derive(Clone, Debug)]
pub struct ActiveRagdollChain {
    pub config: RagdollChainConfig,
    pub anchor: BodyHandle,
    pub links: Vec<BodyHandle>,
    pub joints: Vec<JointHandle>,
    /// Rotation of every capsule's local Y axis in the anchor frame at rest.
    pub rest_rot_local: Quat,
    pub half_height: f32,
}

impl ActiveRagdollChain {
    /// Build the chain extending from `anchor_pos` along `rest_dir_local`
    /// (expressed in the anchor frame). Returns `None` for invalid inputs.
    pub fn spawn(
        world: &mut PhysicsWorld,
        mut config: RagdollChainConfig,
        anchor_pos: Vec3,
        anchor_rot: Quat,
        rest_dir_local: Vec3,
    ) -> Option<Self> {
        if !anchor_pos.is_finite() || !anchor_rot.is_finite() || config.link_count == 0 {
            return None;
        }
        if !rest_dir_local.is_finite() || rest_dir_local.length_squared() < 1e-10 {
            return None;
        }
        if !config.link_length.is_finite()
            || !config.radius.is_finite()
            || !config.density.is_finite()
            || !config.stiffness.is_finite()
            || !config.damping.is_finite()
            || !config.max_torque.is_finite()
        {
            return None;
        }
        config.link_count = config.link_count.min(64);
        config.link_length = config.link_length.max(0.02);
        config.radius = config.radius.max(0.005);
        config.stiffness = config.stiffness.max(0.0);
        config.damping = config.damping.max(0.0);
        config.max_torque = config.max_torque.max(0.0);
        let anchor_rot = if anchor_rot.length_squared() > 1e-10 {
            anchor_rot.normalize()
        } else {
            Quat::IDENTITY
        };
        let rest_dir_local = rest_dir_local.normalize();
        let rest_rot_local = Quat::from_rotation_arc(Vec3::Y, rest_dir_local);
        let half_height = config.link_length * 0.5;

        let mut anchor_desc = BodyDesc::new(Shape::Sphere { radius: config.radius.max(0.02) }, anchor_pos);
        // The anchor shares the rest orientation of the first link so identity
        // per-joint targets keep the whole chain along `rest_dir_local`.
        anchor_desc.rot = anchor_rot * rest_rot_local;
        anchor_desc.fixed = true;
        anchor_desc.can_sleep = false;
        anchor_desc.gravity_scale = 0.0;
        anchor_desc.friction = config.friction;
        let anchor = world.add_body(anchor_desc);

        let world_dir = anchor_rot * rest_dir_local;
        let limits = if config.swing_limit.is_some() || config.twist_limit.is_some() {
            Some(AngularLimits { swing_rad: config.swing_limit, twist_rad: config.twist_limit })
        } else {
            None
        };
        let mut links = Vec::with_capacity(config.link_count);
        let mut joints = Vec::with_capacity(config.link_count);
        for i in 0..config.link_count {
            let center = anchor_pos + world_dir * ((i as f32 + 0.5) * config.link_length);
            let mut desc = BodyDesc::new(
                Shape::Capsule { radius: config.radius, half_height },
                center,
            );
            desc.rot = anchor_rot * rest_rot_local;
            desc.density = config.density;
            desc.gravity_scale = config.gravity_scale;
            desc.linear_damping = config.linear_damping;
            desc.angular_damping = config.angular_damping;
            desc.friction = config.friction;
            desc.can_sleep = false;
            let link = world.add_body(desc);
            let parent = if i == 0 { anchor } else { links[i - 1] };
            let anchor_a = if i == 0 { Vec3::ZERO } else { Vec3::new(0.0, half_height, 0.0) };
            let anchor_b = Vec3::new(0.0, -half_height, 0.0);
            let motor = AngularPdMotor {
                stiffness: config.stiffness,
                damping: config.damping,
                max_torque: config.max_torque,
                target_rot: Quat::IDENTITY,
            };
            let Some(joint) = world.add_joint(JointDesc::SphericalMotor {
                body_a: parent,
                body_b: link,
                anchor_a,
                anchor_b,
                motor,
                limits,
            }) else {
                // Roll back whatever was created so the world is not left half-built.
                for h in links.iter().rev().copied() {
                    world.remove_body(h);
                }
                world.remove_body(anchor);
                return None;
            };
            links.push(link);
            joints.push(joint);
        }
        Some(Self { config, anchor, links, joints, rest_rot_local, half_height })
    }

    fn sanitize_pose(pos: Vec3, rot: Quat) -> Option<(Vec3, Quat)> {
        if !pos.is_finite() || !rot.is_finite() {
            return None;
        }
        let rot = if rot.length_squared() > 1e-10 { rot.normalize() } else { Quat::IDENTITY };
        Some((pos, rot))
    }

    fn move_anchor(&mut self, world: &mut PhysicsWorld, pos: Vec3, anchor_rot: Quat) {
        if let Some(b) = world.body_mut(self.anchor) {
            b.pos = pos;
            b.rot = (anchor_rot * self.rest_rot_local).normalize();
            b.linvel = Vec3::ZERO;
            b.angvel = Vec3::ZERO;
        }
    }

    fn drive_internal(
        &mut self,
        world: &mut PhysicsWorld,
        anchor_pos: Vec3,
        anchor_rot: Quat,
        targets: Option<&[Quat]>,
        stiffness: f32,
        damping: f32,
        max_torque: f32,
    ) -> usize {
        let Some((pos, rot)) = Self::sanitize_pose(anchor_pos, anchor_rot) else {
            return 0;
        };
        self.move_anchor(world, pos, rot);
        let mut driven = 0usize;
        for (i, &handle) in self.joints.iter().enumerate() {
            let target = targets
                .and_then(|t| t.get(i).copied())
                .filter(|q| q.is_finite() && q.length_squared() > 1e-10)
                .map(|q| q.normalize())
                .unwrap_or(Quat::IDENTITY);
            if world.set_joint_target_rotation(handle, target, stiffness, damping, max_torque) {
                driven += 1;
            }
        }
        driven
    }

    /// Move the kinematic anchor and drive every joint toward the straight rest
    /// pose using the chain's configured gains.
    pub fn drive_rest(&mut self, world: &mut PhysicsWorld, anchor_pos: Vec3, anchor_rot: Quat) -> usize {
        let cfg = self.config;
        self.drive_internal(world, anchor_pos, anchor_rot, None, cfg.stiffness, cfg.damping, cfg.max_torque)
    }

    /// Move the kinematic anchor and drive each joint toward a relative local
    /// rotation of its child link in its parent frame (identity = straight rest).
    /// Missing trailing entries default to identity.
    pub fn drive_local(
        &mut self,
        world: &mut PhysicsWorld,
        anchor_pos: Vec3,
        anchor_rot: Quat,
        joint_targets_local: &[Quat],
    ) -> usize {
        let cfg = self.config;
        self.drive_internal(
            world,
            anchor_pos,
            anchor_rot,
            Some(joint_targets_local),
            cfg.stiffness,
            cfg.damping,
            cfg.max_torque,
        )
    }

    /// Like [`Self::drive_local`] with explicit PD gains and torque cap.
    pub fn drive_local_with_gains(
        &mut self,
        world: &mut PhysicsWorld,
        anchor_pos: Vec3,
        anchor_rot: Quat,
        joint_targets_local: &[Quat],
        stiffness: f32,
        damping: f32,
        max_torque: f32,
    ) -> usize {
        self.drive_internal(world, anchor_pos, anchor_rot, Some(joint_targets_local), stiffness, damping, max_torque)
    }

    /// Drive from world-space target orientations of every link (for example
    /// from skeletal FK), converting them to per-joint relative rotations.
    pub fn drive_world(
        &mut self,
        world: &mut PhysicsWorld,
        anchor_pos: Vec3,
        anchor_rot: Quat,
        link_world_targets: &[Quat],
    ) -> usize {
        let Some((pos, rot)) = Self::sanitize_pose(anchor_pos, anchor_rot) else {
            return 0;
        };
        let mut targets = Vec::with_capacity(self.links.len());
        let mut parent = (rot * self.rest_rot_local).normalize();
        for i in 0..self.links.len() {
            let child = link_world_targets
                .get(i)
                .copied()
                .filter(|q| q.is_finite() && q.length_squared() > 1e-10)
                .map(|q| q.normalize())
                .unwrap_or(parent);
            targets.push((parent.conjugate() * child).normalize());
            parent = child;
        }
        let cfg = self.config;
        self.drive_internal(world, pos, rot, Some(&targets), cfg.stiffness, cfg.damping, cfg.max_torque)
    }

    /// World-space `(position, rotation)` of a link center.
    pub fn link_pose(&self, world: &PhysicsWorld, index: usize) -> Option<(Vec3, Quat)> {
        let &handle = self.links.get(index)?;
        let body = world.body(handle)?;
        Some((body.pos, body.rot))
    }

    /// World-space center of the +Y capsule tip of a link.
    pub fn link_tip_world(&self, world: &PhysicsWorld, index: usize) -> Option<Vec3> {
        let &handle = self.links.get(index)?;
        let body = world.body(handle)?;
        Some(body.pos + body.rot * Vec3::Y * self.half_height)
    }

    /// Remove all linked bodies and the anchor from the world.
    pub fn despawn(&self, world: &mut PhysicsWorld) {
        for &h in self.links.iter().rev() {
            world.remove_body(h);
        }
        world.remove_body(self.anchor);
    }
}
