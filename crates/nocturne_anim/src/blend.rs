//! Inertialization (GDC 2018 quintic pose-velocity blending), 2D blend spaces,
//! bone masks (in `pose`) and a combat-aware animation state machine with hit-stop.

use std::collections::BTreeMap;

use nocturne_core::{Quat, Vec3};
use nocturne_rig::Skeleton;

use crate::clip::Clip;
use crate::pose::{
    quat_from_rotvec, quat_to_rotvec, AnimNotifyEvent, AnimNotifyKind, Pose,
    POSE_FLAG_HITSTOP, POSE_FLAG_INERTIALIZED,
};

/// C2-continuous quintic inertialization blender.
///
/// On a transition it captures the position/rotation offset and velocity
/// between the outgoing pose and the incoming clip pose, then decays both
/// analytically with the GDC 2018 quintic polynomial:
///
/// `x(u) = a u^5 + b u^4 + c u^3 + v u + x0`, with
/// `a = -6 x0 - 3 v`, `b = 15 x0 + 8 v`, `c = -10 x0 - 6 v`, `v = v0 * T`.
///
/// Translation offsets are applied only to root joints so limb lengths never
/// shrink; rotations are offset by a shortest-arc exponential-map vector.
#[derive(Clone, Debug)]
pub struct Inertializer {
    pub blend_duration_s: f32,
    pub active: bool,
    elapsed_s: f32,
    x0: Vec<Vec3>,
    v0: Vec<Vec3>,
    r0: Vec<Vec3>,
    w0: Vec<Vec3>,
    root_x0: Vec3,
    root_v0: Vec3,
    root_r0: Vec3,
    root_w0: Vec3,
    is_root: Vec<bool>,
}

impl Inertializer {
    pub fn new(skeleton: &Skeleton) -> Self {
        let n = skeleton.joints.len();
        let is_root = skeleton.joints.iter().map(|j| j.parent.is_none()).collect();
        Self {
            blend_duration_s: 0.18,
            active: false,
            elapsed_s: 0.0,
            x0: vec![Vec3::ZERO; n],
            v0: vec![Vec3::ZERO; n],
            r0: vec![Vec3::ZERO; n],
            w0: vec![Vec3::ZERO; n],
            root_x0: Vec3::ZERO,
            root_v0: Vec3::ZERO,
            root_r0: Vec3::ZERO,
            root_w0: Vec3::ZERO,
            is_root,
        }
    }

    pub fn new_default(joint_count: usize) -> Self {
        Self {
            blend_duration_s: 0.18,
            active: false,
            elapsed_s: 0.0,
            x0: vec![Vec3::ZERO; joint_count],
            v0: vec![Vec3::ZERO; joint_count],
            r0: vec![Vec3::ZERO; joint_count],
            w0: vec![Vec3::ZERO; joint_count],
            root_x0: Vec3::ZERO,
            root_v0: Vec3::ZERO,
            root_r0: Vec3::ZERO,
            root_w0: Vec3::ZERO,
            is_root: (0..joint_count).map(|i| i == 0).collect(),
        }
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.elapsed_s = 0.0;
        for i in 0..self.x0.len() {
            self.x0[i] = Vec3::ZERO;
            self.v0[i] = Vec3::ZERO;
            self.r0[i] = Vec3::ZERO;
            self.w0[i] = Vec3::ZERO;
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn elapsed(&self) -> f32 {
        self.elapsed_s
    }

    /// Trigger a transition from `prev_pose` (outgoing frame) into `new_pose`
    /// (incoming clip's first frame).
    pub fn trigger_transition(
        &mut self,
        prev_pose: &Pose,
        prev_prev_pose: &Pose,
        new_pose: &Pose,
        dt: f32,
        blend_duration_s: f32,
    ) {
        let n = self.is_root.len().min(prev_pose.locals.len()).min(new_pose.locals.len());
        let dt = dt.max(1e-4);
        let duration = blend_duration_s.max(1e-3);
        self.blend_duration_s = duration;
        self.elapsed_s = 0.0;
        for i in 0..n {
            let p = prev_pose.locals[i];
            let pp = prev_prev_pose.locals.get(i).copied().unwrap_or(p);
            let q = new_pose.locals[i];
            // Translation: only root-level joints may drift; child joints keep
            // exact bone lengths (zero limb shrinkage).
            if self.is_root[i] {
                let x0 = p.pos - q.pos;
                let v0 = (p.pos - pp.pos) / dt;
                self.x0[i] = x0;
                self.v0[i] = v0;
            } else {
                self.x0[i] = Vec3::ZERO;
                self.v0[i] = Vec3::ZERO;
            }
            // Rotation offset (left-multiplied) and angular velocity.
            let q_off = (p.rot * q.rot.conjugate()).normalize();
            let r0 = quat_to_rotvec(q_off);
            let q_vel = (p.rot * pp.rot.conjugate()).normalize();
            let w0 = quat_to_rotvec(q_vel) / dt;
            self.r0[i] = r0;
            self.w0[i] = w0;
        }
        // Root motion delta inertialization.
        let pr = prev_pose.root_delta;
        let ppr = prev_prev_pose.root_delta;
        let nr = new_pose.root_delta;
        self.root_x0 = pr.pos - nr.pos;
        self.root_v0 = (pr.pos - ppr.pos) / dt;
        let q_off = (pr.rot * nr.rot.conjugate()).normalize();
        self.root_r0 = quat_to_rotvec(q_off);
        let q_vel = (pr.rot * ppr.rot.conjugate()).normalize();
        self.root_w0 = quat_to_rotvec(q_vel) / dt;
        self.active = true;
    }

    /// Decay offsets onto `pose` for one frame and advance the timer.
    pub fn apply(&mut self, pose: &mut Pose, dt: f32) {
        if !self.active {
            return;
        }
        if self.elapsed_s >= self.blend_duration_s {
            self.active = false;
            return;
        }
        let t = self.blend_duration_s;
        let u = (self.elapsed_s / t).clamp(0.0, 1.0);
        let n = self.is_root.len().min(pose.locals.len());
        for i in 0..n {
            let x = quintic_vec(self.x0[i], self.v0[i], t, u);
            let r = quintic_vec(self.r0[i], self.w0[i], t, u);
            let mut local = pose.locals[i];
            if self.is_root[i] && x.length_squared() > 0.0 {
                local.pos += x;
            }
            if r.length_squared() > 1e-12 {
                let q_off = quat_from_rotvec(r);
                local.rot = (q_off * local.rot).normalize();
            }
            if local.pos.is_finite() && local.rot.is_finite() && local.rot.length_squared() > 1e-12 {
                pose.locals[i] = local;
            }
        }
        let rx = quintic_vec(self.root_x0, self.root_v0, t, u);
        let rr = quintic_vec(self.root_r0, self.root_w0, t, u);
        pose.root_delta.pos += rx;
        if rr.length_squared() > 1e-12 {
            pose.root_delta.rot = (quat_from_rotvec(rr) * pose.root_delta.rot).normalize();
        }
        pose.flags |= POSE_FLAG_INERTIALIZED;
        self.elapsed_s += dt.max(0.0);
        if self.elapsed_s >= t {
            self.active = false;
        }
    }

    /// Evaluate the quintic offset at normalized time `u` (test helper).
    pub fn quintic(x0: Vec3, v0: Vec3, duration_s: f32, u: f32) -> Vec3 {
        quintic_vec(x0, v0, duration_s, u)
    }
}

fn quintic_vec(x0: Vec3, v0: Vec3, duration_s: f32, u: f32) -> Vec3 {
    if u >= 1.0 {
        return Vec3::ZERO;
    }
    if u <= 0.0 {
        return x0;
    }
    let t = duration_s.max(1e-5);
    let v = v0 * t;
    let a = x0 * -6.0 - v * 3.0;
    let b = x0 * 15.0 + v * 8.0;
    let c = x0 * -10.0 - v * 6.0;
    let u2 = u * u;
    let u3 = u2 * u;
    let u4 = u3 * u;
    let u5 = u4 * u;
    a * u5 + b * u4 + c * u3 + v * u + x0
}

/// One directional clip in a [`BlendSpace2D`].
#[derive(Clone, Debug)]
pub struct BlendSpaceSample {
    /// `x` = strafe right/left, `y` = forward/back speed (metres/sec-ish).
    pub pos: [f32; 2],
    pub clip: Clip,
}

/// Smooth 2D directional blend space (inverse-distance over the nearest three
/// samples, exact snap on a sample point).
#[derive(Clone, Debug, Default)]
pub struct BlendSpace2D {
    pub samples: Vec<BlendSpaceSample>,
}

impl BlendSpace2D {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_clip(&mut self, pos: [f32; 2], clip: Clip) {
        self.samples.push(BlendSpaceSample { pos, clip });
    }

    /// Weights for a query `(x, z)` using nearest-three inverse-distance.
    pub fn weights(&self, x: f32, z: f32) -> Vec<f32> {
        let n = self.samples.len();
        let mut out = vec![0.0; n];
        if n == 0 {
            return out;
        }
        let mut idx: Vec<(f32, usize)> = self
            .samples
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let dx = x - s.pos[0];
                let dz = z - s.pos[1];
                (dx * dx + dz * dz, i)
            })
            .collect();
        idx.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        if idx[0].0 < 1e-8 {
            out[idx[0].1] = 1.0;
            return out;
        }
        let k = n.min(3);
        let mut inv_sum = 0.0;
        for &(d2, i) in idx.iter().take(k) {
            let w = 1.0 / (d2 + 1e-3);
            out[i] = w;
            inv_sum += w;
        }
        if inv_sum > 1e-12 {
            for w in &mut out {
                *w /= inv_sum;
            }
        } else {
            out[idx[0].1] = 1.0;
        }
        out
    }

    /// Sample the blend space at normalized phase `phase_01` in `[0,1]`.
    pub fn sample(&self, skeleton: &Skeleton, x: f32, z: f32, phase_01: f32, prev_phase_01: f32) -> (Pose, Vec<AnimNotifyEvent>) {
        if self.samples.is_empty() {
            return (Pose::bind_pose(skeleton), Vec::new());
        }
        let w = self.weights(x, z);
        let mut acc: Option<Pose> = None;
        let mut acc_w = 0.0f32;
        let mut notifies: Vec<AnimNotifyEvent> = Vec::new();
        for (i, s) in self.samples.iter().enumerate() {
            let wi = w[i];
            if wi <= 1e-6 {
                continue;
            }
            let dur = s.clip.duration_s.max(1e-4);
            let t = phase_01.clamp(0.0, 1.0) * dur;
            let prev_t = prev_phase_01.clamp(0.0, 1.0) * dur;
            let (mut pose, evs) = s.clip.sample(skeleton, t, prev_t);
            if acc.is_none() {
                acc = Some(pose);
                acc_w = wi;
                if wi > 0.5 {
                    notifies = evs;
                }
            } else {
                let base = acc.as_mut().expect("pose");
                let denom = acc_w + wi;
                let blend_t = wi / denom;
                for j in 0..base.locals.len().min(pose.locals.len()) {
                    base.locals[j] = crate::pose::lerp_transform(&base.locals[j], &pose.locals[j], blend_t);
                }
                base.root_delta = crate::pose::lerp_transform(&base.root_delta, &pose.root_delta, blend_t);
                pose.flags = 0;
                acc_w = denom;
            }
        }
        (acc.unwrap_or_else(|| Pose::bind_pose(skeleton)), notifies)
    }
}

/// Named high-level animation states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnimState {
    Idle,
    Locomotion,
    Skill(String),
    Dodge,
    Parry,
    Stagger,
    Riposte,
}

/// Result of one [`AnimStateMachine::update`] tick.
#[derive(Clone, Debug)]
pub struct StateMachineUpdate {
    pub pose: Pose,
    pub notifies: Vec<AnimNotifyEvent>,
    pub hit_stop_active: bool,
    pub finished: bool,
    pub combo_cancel_open: bool,
    pub camera_trauma: f32,
}

/// Combat animation state machine with inertialized transitions, combo-cancel
/// queuing and an active hit-stop timer with subtle micro-vibration.
#[derive(Clone, Debug)]
pub struct AnimStateMachine {
    pub clips: BTreeMap<String, Clip>,
    pub state: AnimState,
    pub clip_name: String,
    pub time_s: f32,
    pub prev_time_s: f32,
    pub looping: bool,
    pub inertializer: Inertializer,
    pub hit_stop_remaining_s: f32,
    pub hit_stop_vibration_s: f32,
    pub camera_trauma: f32,
    pub pending_combo: Option<String>,
    pub prev_pose: Pose,
    pub prev_prev_pose: Pose,
    pub current_pose: Pose,
    pub default_blend_s: f32,
    last_joint_count: usize,
}

impl AnimStateMachine {
    pub fn new(skeleton: &Skeleton) -> Self {
        let bind = Pose::bind_pose(skeleton);
        Self {
            clips: BTreeMap::new(),
            state: AnimState::Idle,
            clip_name: String::new(),
            time_s: 0.0,
            prev_time_s: 0.0,
            looping: true,
            inertializer: Inertializer::new(skeleton),
            hit_stop_remaining_s: 0.0,
            hit_stop_vibration_s: 0.0,
            camera_trauma: 0.0,
            pending_combo: None,
            prev_pose: bind.clone(),
            prev_prev_pose: bind.clone(),
            current_pose: bind,
            default_blend_s: 0.16,
            last_joint_count: skeleton.joints.len(),
        }
    }

    pub fn add_clip(&mut self, clip: Clip) {
        self.clips.insert(clip.name.clone(), clip);
    }

    pub fn trigger_hit_stop(&mut self, duration_s: f32, camera_trauma: f32) {
        self.hit_stop_remaining_s = self.hit_stop_remaining_s.max(duration_s.clamp(0.0, 0.12));
        self.hit_stop_vibration_s = self.hit_stop_vibration_s.max(duration_s.clamp(0.0, 0.12));
        self.camera_trauma = (self.camera_trauma + camera_trauma).clamp(0.0, 1.0);
    }

    pub fn queue_combo(&mut self, clip_name: impl Into<String>) {
        let name = clip_name.into();
        if self.clips.contains_key(&name) {
            self.pending_combo = Some(name);
        }
    }

    /// Manually transition to a state/clip (uses inertialization).
    pub fn transition_to(&mut self, skeleton: &Skeleton, state: AnimState, clip_name: &str, dt: f32, blend_s: f32) {
        let Some(clip) = self.clips.get(clip_name) else { return };
        let new_pose = clip.sample_pose(skeleton, 0.0);
        let dt = dt.max(1e-4);
        if blend_s > 1e-4 {
            self.inertializer.trigger_transition(&self.current_pose, &self.prev_pose, &new_pose, dt, blend_s);
        } else {
            self.inertializer.reset();
        }
        self.prev_pose = self.current_pose.clone();
        self.prev_prev_pose = self.prev_pose.clone();
        self.state = state;
        self.clip_name = clip_name.to_string();
        self.time_s = 0.0;
        self.prev_time_s = 0.0;
        self.looping = clip.looping;
    }

    /// Step the state machine.
    pub fn update(&mut self, skeleton: &Skeleton, dt: f32) -> StateMachineUpdate {
        let dt = dt.clamp(0.0, 0.1);
        let mut hit_stop_active = false;
        let mut anim_dt = dt;
        if self.hit_stop_remaining_s > 0.0 {
            hit_stop_active = true;
            let decay = dt.min(self.hit_stop_remaining_s);
            self.hit_stop_remaining_s = (self.hit_stop_remaining_s - decay).max(0.0);
            self.hit_stop_vibration_s = (self.hit_stop_vibration_s - decay).max(0.0);
            anim_dt = 0.0;
        }
        let Some(clip) = self.clips.get(&self.clip_name).cloned() else {
            return StateMachineUpdate {
                pose: self.current_pose.clone(),
                notifies: Vec::new(),
                hit_stop_active,
                finished: false,
                combo_cancel_open: false,
                camera_trauma: self.camera_trauma,
            };
        };
        let dur = clip.duration_s.max(1e-4);
        let prev_t = self.time_s;
        let mut t = self.time_s + anim_dt;
        let mut finished = false;
        if clip.looping {
            t %= dur;
            if t < 0.0 {
                t += dur;
            }
        } else if t >= dur {
            t = dur;
            finished = true;
        }
        let (mut pose, mut notifies) = clip.sample(skeleton, t, prev_t);
        // Handle hit-stop micro-vibration on the chest/head joints.
        if hit_stop_active {
            let vib = (self.hit_stop_vibration_s * 60.0 * 2.0 * std::f32::consts::PI).sin() * 0.0015;
            if let Some(chest) = skeleton.joint_index("chest").or_else(|| skeleton.find_joint(nocturne_rig::JointRole::Chest)) {
                if let Some(local) = pose.locals.get_mut(chest) {
                    local.rot = (Quat::from_rotation_x(vib) * local.rot).normalize();
                }
            }
            if let Some(head) = skeleton.joint_index("head").or_else(|| skeleton.find_joint(nocturne_rig::JointRole::Head)) {
                if let Some(local) = pose.locals.get_mut(head) {
                    local.rot = (Quat::from_rotation_z(-vib * 1.3) * local.rot).normalize();
                }
            }
            pose.flags |= POSE_FLAG_HITSTOP;
        }
        // Auto-trigger queued combo when the cancel window is open.
        if let Some(next) = self.pending_combo.clone() {
            if clip.combo_cancel_active_at(t) {
                self.pending_combo = None;
                let dt_eff = if anim_dt > 0.0 { anim_dt } else { dt.max(1e-4) };
                self.transition_to(skeleton, AnimState::Skill(next.clone()), &next, dt_eff, self.default_blend_s);
                let new_clip = self.clips.get(&self.clip_name).expect("queued clip exists");
                let (p, mut evs) = new_clip.sample(skeleton, 0.0, 0.0);
                notifies.extend(evs.drain(..));
                pose = p;
            }
        }
        self.inertializer.apply(&mut pose, if anim_dt > 0.0 { anim_dt } else { dt.max(1e-4) });
        // Accumulate camera trauma decay.
        self.camera_trauma = (self.camera_trauma - dt * 0.9).max(0.0);
        for ev in &notifies {
            match &ev.kind {
                AnimNotifyKind::CameraShake { trauma } => {
                    self.camera_trauma = (self.camera_trauma + *trauma).clamp(0.0, 1.0);
                }
                AnimNotifyKind::HitStop { duration_s } => {
                    self.trigger_hit_stop(*duration_s, 0.0);
                }
                _ => {}
            }
        }
        self.prev_prev_pose = self.prev_pose.clone();
        self.prev_pose = self.current_pose.clone();
        self.current_pose = pose.clone();
        self.prev_time_s = prev_t;
        self.time_s = t;
        if self.last_joint_count != skeleton.joints.len() {
            self.last_joint_count = skeleton.joints.len();
        }
        let combo_cancel_open = clip.combo_cancel_active_at(t);
        StateMachineUpdate {
            pose,
            notifies,
            hit_stop_active,
            finished,
            combo_cancel_open,
            camera_trauma: self.camera_trauma,
        }
    }
}

/// Small utility used by additive breathing/flinch layering: exponential
/// smoothing of a scalar.
pub fn smooth_damp(current: f32, target: f32, lambda: f32, dt: f32) -> f32 {
    let t = 1.0 - (-lambda * dt.max(0.0)).exp();
    current + (target - current) * t.clamp(0.0, 1.0)
}
