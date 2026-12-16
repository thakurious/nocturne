//! Runtime character animator: clip sampling + inertialization + foot/weapon IK
//! + FABRIK + clavicle/twist post-pass + spring chains + DQS bone palette.

use nocturne_core::{Transform, Vec3};
use nocturne_rig::{DualQuat, JointRole, Skeleton};

use crate::blend::Inertializer;
use crate::clip::Clip;
use crate::ik::{
    apply_clavicle_and_twist_postpass, apply_foot_locking, apply_two_handed_weapon_ik, fk_globals,
    solve_fabrik, FootLockState, SpringBoneChain, SpringBoneConfig, SpringWorld,
    GREATSWORD_HILT_SECONDARY_LOCAL,
};
use crate::pose::{
    AnimNotifyEvent, FootLockInterval, Pose, POSE_FLAG_TWO_HANDED_SOLVED,
};
use crate::skill_compiler::{curve1, smoothstep01};
use crate::pose::quat_from_rotvec;

/// Output of one [`CharacterAnimator::step`].
#[derive(Clone, Debug)]
pub struct CharacterStep {
    pub pose: Pose,
    pub notifies: Vec<AnimNotifyEvent>,
    pub root_world: Transform,
}

/// Full runtime animation rig driver for one character (works for both the
/// 58-bone warrior and the 74-bone wyvern).
#[derive(Clone, Debug)]
pub struct CharacterAnimator {
    pub clip: Clip,
    pub time_s: f32,
    pub prev_time_s: f32,
    pub root_world: Transform,
    pub inertializer: Inertializer,
    pub foot_state: FootLockState,
    pub springs: Vec<SpringBoneChain>,
    pub neck_chain: Vec<usize>,
    pub tail_chain: Vec<usize>,
    pub look_target_local: Vec3,
    pub tail_target_local: Vec3,
    pub lock_on: bool,
    pub two_handed_grip: bool,
    pub spring_world: SpringWorld,
    pub active_events: Vec<AnimNotifyEvent>,
    pub frozen_time_s: f32,
    pub stop_duration_s: f32,
    pub prev_pose: Pose,
    pub prev_prev_pose: Pose,
    pub current_pose: Pose,
}

impl CharacterAnimator {
    /// Build an animator and generate default secondary spring chains by
    /// inspecting the skeleton's joint names/roles.
    pub fn new(skeleton: &Skeleton, clip: Clip) -> Self {
        let bind = Pose::bind_pose(skeleton);
        let two_handed_grip = clip.two_handed_grip;
        let spring_cfg = SpringBoneConfig::default();
        let mut springs: Vec<SpringBoneChain> = Vec::new();
        // Plume / braid / cape chains on humanoids.
        let mut add_chain = |names: &[&str], cfg: SpringBoneConfig| {
            let joints: Vec<usize> = names.iter().filter_map(|n| skeleton.joint_index(n)).collect();
            if joints.len() >= 1 {
                springs.push(SpringBoneChain::new(joints, cfg));
            }
        };
        add_chain(&["plume_0", "plume_1", "plume_2"], SpringBoneConfig { stiffness_hz: 3.6, damping_ratio: 0.32, cone_rad: 0.75, ..spring_cfg });
        add_chain(&["cape_l_0", "cape_l_1"], SpringBoneConfig { stiffness_hz: 2.4, damping_ratio: 0.38, cone_rad: 0.65, ..spring_cfg });
        add_chain(&["cape_r_0", "cape_r_1"], SpringBoneConfig { stiffness_hz: 2.4, damping_ratio: 0.38, cone_rad: 0.65, ..spring_cfg });
        add_chain(&["braid_0", "braid_1", "braid_2"], SpringBoneConfig { stiffness_hz: 3.0, damping_ratio: 0.36, cone_rad: 0.6, ..spring_cfg });
        add_chain(&["wing_rib_1_l", "wing_rib_2_l"], SpringBoneConfig { stiffness_hz: 2.8, damping_ratio: 0.4, cone_rad: 0.55, ..spring_cfg });
        add_chain(&["wing_rib_1_r", "wing_rib_2_r"], SpringBoneConfig { stiffness_hz: 2.8, damping_ratio: 0.4, cone_rad: 0.55, ..spring_cfg });
        add_chain(&["tail_fin_0", "tail_fin_1"], SpringBoneConfig { stiffness_hz: 2.6, damping_ratio: 0.34, cone_rad: 0.6, ..spring_cfg });
        add_chain(&["mane_0", "mane_1", "mane_2", "mane_3"], SpringBoneConfig { stiffness_hz: 3.4, damping_ratio: 0.35, cone_rad: 0.5, ..spring_cfg });
        // Neck FABRIK chain (3 neck bones + head) and tail chain.
        let neck_chain: Vec<usize> = ["neck_0", "neck_1", "neck_2", "head"]
            .iter()
            .filter_map(|n| skeleton.joint_index(n))
            .collect();
        let tail_chain: Vec<usize> = (0..8u8)
            .filter_map(|i| skeleton.joints.iter().position(|j| j.role == JointRole::Tail(i)))
            .collect();
        Self {
            clip,
            time_s: 0.0,
            prev_time_s: 0.0,
            root_world: Transform::IDENTITY,
            inertializer: Inertializer::new(skeleton),
            foot_state: FootLockState::new(skeleton),
            springs,
            neck_chain,
            tail_chain,
            look_target_local: Vec3::new(0.0, 1.35, -3.0),
            tail_target_local: Vec3::new(0.0, 0.85, 1.95),
            lock_on: false,
            two_handed_grip,
            spring_world: SpringWorld { gravity: Vec3::new(0.0, -9.81, 0.0), wind: Vec3::new(0.4, 0.0, 0.15), anchor_accel: Vec3::ZERO },
            active_events: Vec::new(),
            frozen_time_s: 0.0,
            stop_duration_s: 0.0,
            prev_pose: bind.clone(),
            prev_prev_pose: bind.clone(),
            current_pose: bind,
        }
    }

    pub fn with_lock_on(mut self, on: bool) -> Self {
        self.lock_on = on;
        self
    }

    /// Switch clips with an inertialized transition.
    pub fn transition_to(&mut self, skeleton: &Skeleton, clip: Clip, dt: f32, blend_s: f32) {
        let new_pose = clip.sample_pose(skeleton, 0.0);
        let dt = dt.max(1e-4);
        if blend_s > 1e-4 {
            self.inertializer.trigger_transition(&self.current_pose, &self.prev_pose, &new_pose, dt, blend_s);
        } else {
            self.inertializer.reset();
        }
        self.two_handed_grip = clip.two_handed_grip;
        self.clip = clip;
        self.time_s = 0.0;
        self.prev_time_s = 0.0;
        self.foot_state.clear();
    }

    fn integrate_root(&mut self, delta: &Transform) {
        let world_delta = self.root_world.rot * delta.pos;
        self.root_world.pos += world_delta;
        self.root_world.rot = (delta.rot * self.root_world.rot).normalize();
    }

    /// Advance one frame and evaluate the complete runtime pipeline.
    pub fn step(
        &mut self,
        skeleton: &Skeleton,
        dt: f32,
        ground_height_fn: &dyn Fn(f32, f32) -> f32,
    ) -> CharacterStep {
        let dt = dt.clamp(0.0, 0.1);
        let dur = self.clip.duration_s.max(1e-4);
        self.prev_time_s = self.time_s % dur;
        if self.clip.looping {
            self.time_s = (self.time_s + dt) % dur;
        } else {
            self.time_s = (self.time_s + dt).min(dur);
        }
        let (mut pose, notifies) = self.clip.sample(skeleton, self.time_s, self.prev_time_s);
        // Root motion update (use dt interval without wrap issue: for loop,
        // sample_delta handled internal modulo).
        let delta = self.clip.root_motion.sample_delta(self.prev_time_s, self.time_s, self.clip.looping);
        let _ = delta;
        // Integrate using the actual sample's root_delta when available.
        if pose.root_delta.pos.length_squared() > 0.0 || (pose.root_delta.rot.to_axis_angle().1).abs() > 1e-7 {
            self.integrate_root(&pose.root_delta.clone());
        } else {
            // Fall back to sampling the delta between wrapped times.
            let t0 = self.prev_time_s;
            let t1 = self.time_s;
            let d = self.clip.root_motion.sample_delta(t0, t1, self.clip.looping);
            let d = if self.clip.looping && t1 >= t0 && (t1 - t0) < dur * 0.5 {
                self.clip.root_motion.sample_delta(t0, t1, true)
            } else if self.clip.looping && t1 < t0 {
                self.clip.root_motion.sample_delta(t0, dur, true)
            } else {
                d
            };
            self.integrate_root(&d);
        }
        // Inertialization.
        self.inertializer.apply(&mut pose, dt.max(1e-4));
        // Foot locking (all explicit contact intervals).
        apply_foot_locking(
            &mut pose,
            skeleton,
            &self.clip,
            self.time_s,
            dt,
            &mut self.foot_state,
            &self.root_world,
            ground_height_fn,
        );
        // Clavicle auto-elevation + axial twist distribution.
        apply_clavicle_and_twist_postpass(&mut pose, skeleton);
        // Two-handed greatsword off-hand hilt lock.
        if self.two_handed_grip {
            apply_two_handed_weapon_ik(&mut pose, skeleton, "hand_r_grip", GREATSWORD_HILT_SECONDARY_LOCAL);
            pose.flags |= POSE_FLAG_TWO_HANDED_SOLVED;
        }
        // Lock-on FABRIK: creature neck/head tracking and tail targeting;
        // warrior upper spine aim.
        if self.lock_on && self.neck_chain.len() >= 2 {
            let target_world = self.root_world.transform_point(self.look_target_local);
            let _ = solve_fabrik(&mut pose, skeleton, &self.neck_chain, target_world, 4, &[0.5, 0.5, 0.5, 0.5]);
            if self.tail_chain.len() >= 2 {
                let tail_target = self.root_world.transform_point(self.tail_target_local);
                let _ = solve_fabrik(&mut pose, skeleton, &self.tail_chain, tail_target, 3, &[0.4; 8]);
            }
        }
        // Spring chains (plume, cape, braid, wing ribs, mane, tail fins).
        let spring_world = self.spring_world;
        for chain in &mut self.springs {
            chain.apply(&mut pose, skeleton, self.root_world.rot, &spring_world, dt.max(1e-4));
        }
        self.prev_prev_pose = self.prev_pose.clone();
        self.prev_pose = self.current_pose.clone();
        self.current_pose = pose.clone();
        self.active_events = notifies.clone();
        CharacterStep { pose, notifies, root_world: self.root_world }
    }
}

/// Generate the GPU-ready DQS bone palette (one dual quaternion per joint) from
/// a pose in a single FK pass.
pub fn skin_palette(skeleton: &Skeleton, pose: &Pose) -> Vec<DualQuat> {
    let globals = fk_globals(skeleton, &pose.locals);
    globals
        .iter()
        .enumerate()
        .map(|(i, g)| DualQuat::from_mat4(*g * skeleton.joints[i].inverse_bind))
        .collect()
}

/// Small helper used by tooling: evaluate one clip frame at time `t` with
/// optional additive breathing layer.
pub fn sample_with_breathing(skeleton: &Skeleton, clip: &Clip, t: f32, breathing_amp: f32) -> Pose {
    let mut pose = clip.sample_pose(skeleton, t);
    if breathing_amp.abs() > 1e-6 {
        let s = (t * 1.7).sin() * breathing_amp;
        if let Some(chest) = skeleton.find_joint(JointRole::Chest) {
            pose.locals[chest].rot = (quat_from_rotvec(Vec3::new(s * 0.02, 0.0, 0.0)) * pose.locals[chest].rot).normalize();
        }
        if let Some(pelvis) = skeleton.find_joint(JointRole::Pelvis) {
            pose.locals[pelvis].pos.y += s * 0.004;
        }
    }
    let _ = (curve1, smoothstep01, FootLockInterval::new);
    pose
}
