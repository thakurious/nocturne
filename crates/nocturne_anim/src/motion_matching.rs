//! Data-driven Motion Matching: critically damped trajectory prediction,
//! normalized motion features, a flat searchable pose database and a runtime
//! matcher with quintic inertialization and anti-chatter hysteresis.

use std::collections::BTreeSet;

use nocturne_core::{Quat, Transform, Vec3};
use nocturne_rig::{JointRole, Skeleton};

use crate::blend::Inertializer;
use crate::clip::{Clip, RootMotionTrack, RootSample};
use crate::ik::fk_globals;
use crate::pose::{AnimNotifyEvent, FootId, Pose};

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn wrap_pi(mut a: f32) -> f32 {
    use std::f32::consts::PI;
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

fn facing_yaw_rad(dir: Vec3) -> Option<f32> {
    if !dir.is_finite() {
        return None;
    }
    if dir.x.hypot(dir.z) < 1e-6 {
        return None;
    }
    Some((-dir.x).atan2(-dir.z))
}

fn sanitize_velocity(v: Vec3) -> Vec3 {
    if !v.is_finite() {
        return Vec3::ZERO;
    }
    let mut out = Vec3::new(v.x, 0.0, v.z);
    let len = out.length();
    if len > 50.0 {
        out *= 50.0 / len;
    }
    out
}

fn sanitize_horizontal(dir: Vec3) -> Option<Vec3> {
    if !dir.is_finite() {
        return None;
    }
    let v = Vec3::new(dir.x, 0.0, dir.z);
    if v.length_squared() > 1e-10 {
        Some(v.normalize())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Trajectory prediction
// ---------------------------------------------------------------------------

/// One future trajectory sample in the character's local XZ frame (`-Z` is
/// forward, `+X` is right).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TrajectorySample {
    pub offset_s: f32,
    pub local_pos_xz: [f32; 2],
    pub local_facing_xz: [f32; 2],
}

/// Critically damped spring trajectory predictor at `+0.2s`, `+0.4s` and
/// `+0.6s`. Works for both free movement and lock-on strafing because velocity
/// and facing are predicted independently in the character's local frame.
#[derive(Clone, Debug)]
pub struct TrajectoryPredictor {
    /// Spring stiffness (rad/s); higher reacts faster to desired velocity.
    pub omega: f32,
    pub offsets_s: [f32; 3],
}

impl Default for TrajectoryPredictor {
    fn default() -> Self {
        Self { omega: 9.0, offsets_s: [0.2, 0.4, 0.6] }
    }
}

impl TrajectoryPredictor {
    pub fn new(omega: f32) -> Self {
        let mut p = Self::default();
        p.omega = if omega.is_finite() && omega > 0.0 { omega.clamp(0.1, 100.0) } else { 9.0 };
        p
    }

    pub fn with_offsets(mut self, offsets_s: [f32; 3]) -> Self {
        for (i, o) in offsets_s.iter().enumerate() {
            self.offsets_s[i] = if o.is_finite() { o.clamp(0.0, 5.0) } else { [0.2, 0.4, 0.6][i] };
        }
        self
    }

    /// Predict three local-space trajectory samples.
    ///
    /// `current_velocity` and `desired_velocity` are horizontal character-local
    /// velocities (metres/second). `current_facing` / `desired_facing` are
    /// local direction vectors. All inputs are sanitized; zero or non-finite
    /// inputs degrade to a straight forward/zero prediction without NaNs.
    pub fn predict(
        &self,
        current_velocity: Vec3,
        desired_velocity: Vec3,
        current_facing: Vec3,
        desired_facing: Vec3,
    ) -> [TrajectorySample; 3] {
        let omega = if self.omega.is_finite() && self.omega > 0.0 {
            self.omega.clamp(0.1, 100.0)
        } else {
            9.0
        };
        let v0 = sanitize_velocity(current_velocity);
        let v_des = sanitize_velocity(desired_velocity);
        let cur_face = sanitize_horizontal(current_facing).unwrap_or(Vec3::NEG_Z);
        let des_face = sanitize_horizontal(desired_facing).unwrap_or(cur_face);
        let cur_yaw = facing_yaw_rad(cur_face).unwrap_or(0.0);
        let des_yaw = facing_yaw_rad(des_face).unwrap_or(cur_yaw);
        let dv = v0 - v_des;
        let mut out = [TrajectorySample::default(); 3];
        for (i, &offset) in self.offsets_s.iter().enumerate() {
            let t = if offset.is_finite() { offset.max(0.0).min(10.0) } else { 0.0 };
            let wt = omega * t;
            let exp = (-wt).exp();
            // Integral of critically damped velocity spring (initial accel 0).
            let spring_integral = (2.0 - (wt + 2.0) * exp) / omega;
            let pos = v_des * t + dv * spring_integral;
            // Critically damped step response with zero initial yaw rate: starts
            // at the current yaw and converges monotonically to the desired yaw.
            let dyaw0 = wrap_pi(des_yaw - cur_yaw);
            let yaw = cur_yaw + dyaw0 * (1.0 - (1.0 + wt) * exp);
            let facing = [-yaw.sin(), -yaw.cos()];
            out[i] = TrajectorySample {
                offset_s: t,
                local_pos_xz: [finite_or(pos.x, 0.0), finite_or(pos.z, 0.0)],
                local_facing_xz: [finite_or(facing[0], 0.0), finite_or(facing[1], -1.0)],
            };
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Motion feature + weights
// ---------------------------------------------------------------------------

/// Raw searchable feature vector of one pose/time. Stored in local character
/// coordinates (root-space XZ, `-Z` forward).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MotionFeature {
    pub trajectory: Vec<TrajectorySample>,
    pub foot_positions: Vec<[f32; 2]>,
    pub foot_velocities: Vec<[f32; 2]>,
    pub hip_position: [f32; 2],
    pub hip_velocity: [f32; 2],
    pub foot_contacts: Vec<f32>,
}

impl MotionFeature {
    /// Total scalar channel count in the flat layout.
    pub fn channel_count(&self) -> usize {
        self.trajectory.len() * 4
            + self.foot_positions.len() * 2
            + self.foot_velocities.len() * 2
            + 4
            + self.foot_contacts.len()
    }

    /// Flatten to a deterministic scalar vector matching the database layout.
    pub fn flat_values(&self) -> Vec<f32> {
        let mut v = Vec::with_capacity(self.channel_count());
        for s in &self.trajectory {
            v.push(finite_or(s.local_pos_xz[0], 0.0));
            v.push(finite_or(s.local_pos_xz[1], 0.0));
            v.push(finite_or(s.local_facing_xz[0], 0.0));
            v.push(finite_or(s.local_facing_xz[1], -1.0));
        }
        for p in &self.foot_positions {
            v.push(finite_or(p[0], 0.0));
            v.push(finite_or(p[1], 0.0));
        }
        for p in &self.foot_velocities {
            v.push(finite_or(p[0], 0.0));
            v.push(finite_or(p[1], 0.0));
        }
        v.push(finite_or(self.hip_position[0], 0.0));
        v.push(finite_or(self.hip_position[1], 0.0));
        v.push(finite_or(self.hip_velocity[0], 0.0));
        v.push(finite_or(self.hip_velocity[1], 0.0));
        for c in &self.foot_contacts {
            v.push(finite_or(*c, 0.0).clamp(0.0, 1.0));
        }
        v
    }
}

/// Per-feature-group weights used after per-channel standard-deviation
/// normalization. Values are squared internally when computing distances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeatureWeights {
    pub trajectory_pos: f32,
    pub trajectory_facing: f32,
    pub foot_position: f32,
    pub foot_velocity: f32,
    pub hip_position: f32,
    pub hip_velocity: f32,
    pub foot_contact: f32,
}

impl Default for FeatureWeights {
    fn default() -> Self {
        // Trajectory channels carry the movement intent (including stopping
        // and lock-on direction changes); foot/hip pose channels refine pose
        // continuity without overpowering acceleration/deceleration intent.
        Self {
            trajectory_pos: 4.0,
            trajectory_facing: 1.5,
            foot_position: 0.75,
            foot_velocity: 0.35,
            hip_position: 0.5,
            hip_velocity: 0.35,
            foot_contact: 0.5,
        }
    }
}

impl FeatureWeights {
    pub fn uniform(weight: f32) -> Self {
        let w = finite_or(weight, 1.0).max(0.0);
        Self {
            trajectory_pos: w,
            trajectory_facing: w,
            foot_position: w,
            foot_velocity: w,
            hip_position: w,
            hip_velocity: w,
            foot_contact: w,
        }
    }
}

// ---------------------------------------------------------------------------
// MotionDatabase
// ---------------------------------------------------------------------------

/// Auto-resolved or custom foot joint binding for the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MotionFoot {
    pub id: FootId,
    pub joint: usize,
}

/// One animation clip stored in the database with searchable tags.
#[derive(Clone, Debug)]
pub struct MotionClip {
    pub clip: Clip,
    pub tags: Vec<String>,
}

/// One flat searchable database frame.
#[derive(Clone, Debug)]
pub struct MotionFrame {
    pub clip_idx: usize,
    pub time_s: f32,
    pub raw_feature: Vec<f32>,
}

/// Best database match for one query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionMatch {
    pub clip_idx: usize,
    pub time_s: f32,
    pub frame_index: usize,
    pub cost: f32,
    pub continuation: bool,
}

/// Resolve the skeleton's foot joints: template names first (`foot_l`,
/// `foot_r`, quadruped `foot_front_l`, ...), then `JointRole::FootL/FootR`.
pub fn resolve_feet(skeleton: &Skeleton) -> Vec<MotionFoot> {
    let mut feet = Vec::new();
    let mut seen = BTreeSet::new();
    let all = [
        FootId::Left,
        FootId::Right,
        FootId::FrontLeft,
        FootId::FrontRight,
        FootId::HindLeft,
        FootId::HindRight,
    ];
    for foot in all {
        if let Some(j) = skeleton.joint_index(foot.joint_name()) {
            if seen.insert(j) {
                feet.push(MotionFoot { id: foot, joint: j });
            }
        }
    }
    // Role fallback for non-template skeletons with generic joint names.
    let mut generic_idx = 0usize;
    for (j, desc) in skeleton.joints.iter().enumerate() {
        if matches!(desc.role, JointRole::FootL | JointRole::FootR) && seen.insert(j) {
            let lower = desc.name.to_ascii_lowercase();
            let id = match desc.role {
                JointRole::FootL => {
                    if lower.contains("front") {
                        FootId::FrontLeft
                    } else if lower.contains("hind") {
                        FootId::HindLeft
                    } else {
                        FootId::Left
                    }
                }
                JointRole::FootR => {
                    if lower.contains("front") {
                        FootId::FrontRight
                    } else if lower.contains("hind") {
                        FootId::HindRight
                    } else {
                        FootId::Right
                    }
                }
                _ => FootId::Left,
            };
            let id = if feet.iter().any(|f: &MotionFoot| f.id == id) {
                let fallback = [FootId::Left, FootId::Right, FootId::FrontLeft, FootId::FrontRight, FootId::HindLeft, FootId::HindRight]
                    .get(generic_idx % 6)
                    .copied()
                    .unwrap_or(FootId::Left);
                generic_idx += 1;
                fallback
            } else {
                id
            };
            feet.push(MotionFoot { id, joint: j });
        }
    }
    feet
}

fn find_pelvis_joint(skeleton: &Skeleton) -> usize {
    skeleton
        .find_joint(JointRole::Pelvis)
        .or_else(|| skeleton.joints.iter().position(|j| j.parent.is_none()))
        .unwrap_or(0)
}

fn root_sample_at(track: &RootMotionTrack, dur: f32, looping: bool, t: f32) -> RootSample {
    let fallback = RootSample { pos: Vec3::ZERO, yaw_rad: 0.0, pitch_rad: 0.0, roll_rad: 0.0 };
    if track.keys.is_empty() {
        return fallback;
    }
    let dur = if dur.is_finite() && dur > 1e-4 { dur } else { track.duration_s.max(1e-4) };
    let t = if t.is_finite() { t } else { 0.0 };
    if looping {
        let cycles = (t / dur).floor();
        let local = (t - cycles * dur).clamp(0.0, dur);
        let s = track.sample(local);
        let s0 = track.sample(0.0);
        let se = track.sample(dur);
        let c = if cycles.is_finite() { cycles } else { 0.0 };
        RootSample {
            pos: s.pos + (se.pos - s0.pos) * c,
            yaw_rad: s.yaw_rad + (se.yaw_rad - s0.yaw_rad) * c,
            pitch_rad: s.pitch_rad + (se.pitch_rad - s0.pitch_rad) * c,
            roll_rad: s.roll_rad + (se.roll_rad - s0.roll_rad) * c,
        }
    } else {
        track.sample(t.clamp(0.0, dur))
    }
}

fn compute_clip_trajectory(clip: &Clip, time_s: f32, offsets_s: &[f32; 3]) -> Vec<TrajectorySample> {
    let dur = clip.duration_s.max(1e-4);
    let t = if time_s.is_finite() { time_s } else { 0.0 };
    let cur = root_sample_at(&clip.root_motion, dur, clip.looping, t);
    let mut out = Vec::with_capacity(offsets_s.len());
    for &off in offsets_s.iter() {
        let off = if off.is_finite() { off.max(0.0) } else { 0.0 };
        let fut = root_sample_at(&clip.root_motion, dur, clip.looping, t + off);
        let delta = fut.pos - cur.pos;
        let inv = Quat::from_rotation_y(-cur.yaw_rad);
        let local = inv * delta;
        let dyaw = wrap_pi(fut.yaw_rad - cur.yaw_rad);
        let facing = [-dyaw.sin(), -dyaw.cos()];
        out.push(TrajectorySample {
            offset_s: off,
            local_pos_xz: [finite_or(local.x, 0.0), finite_or(local.z, 0.0)],
            local_facing_xz: [finite_or(facing[0], 0.0), finite_or(facing[1], -1.0)],
        });
    }
    out
}

fn extract_feature_parts(
    skeleton: &Skeleton,
    clip: &Clip,
    time_s: f32,
    feet: &[MotionFoot],
    pelvis: usize,
    sample_rate_hz: f32,
) -> (Vec<[f32; 2]>, Vec<[f32; 2]>, [f32; 2], [f32; 2], Vec<f32>) {
    let t = if time_s.is_finite() { time_s } else { 0.0 };
    let rate = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
        sample_rate_hz.clamp(1.0, 240.0)
    } else {
        30.0
    };
    let eps = (0.5 / rate).clamp(1e-3, 0.05);
    let bind = skeleton.bind_positions();
    let pose = clip.sample_pose(skeleton, t);
    let pose_prev = clip.sample_pose(skeleton, t - eps);
    let pose_next = clip.sample_pose(skeleton, t + eps);
    let g = fk_globals(skeleton, &pose.locals);
    let gp = fk_globals(skeleton, &pose_prev.locals);
    let gn = fk_globals(skeleton, &pose_next.locals);
    let mut foot_positions = Vec::with_capacity(feet.len());
    let mut foot_velocities = Vec::with_capacity(feet.len());
    let mut contacts = Vec::with_capacity(feet.len());
    for foot in feet {
        let j = foot.joint;
        if j >= g.len() || j >= gp.len() || j >= gn.len() {
            foot_positions.push([0.0, 0.0]);
            foot_velocities.push([0.0, 0.0]);
            contacts.push(0.0);
            continue;
        }
        let p = g[j].w_axis.truncate();
        let pp = gp[j].w_axis.truncate();
        let pn = gn[j].w_axis.truncate();
        let vel = (pn - pp) / (2.0 * eps);
        let speed = finite_or(vel.x, 0.0).hypot(finite_or(vel.z, 0.0));
        foot_positions.push([finite_or(p.x, 0.0), finite_or(p.z, 0.0)]);
        foot_velocities.push([finite_or(vel.x, 0.0), finite_or(vel.z, 0.0)]);
        let rest_h = bind.get(j).map(|b| b.y).unwrap_or(0.0);
        let locked = clip.is_foot_locked(foot.id, t);
        let planted = speed < 0.45 && (p.y - rest_h) < 0.045;
        contacts.push(if locked || planted { 1.0 } else { 0.0 });
    }
    let (hip_position, hip_velocity) = if pelvis < g.len() && pelvis < gp.len() && pelvis < gn.len() {
        let p = g[pelvis].w_axis.truncate();
        let pp = gp[pelvis].w_axis.truncate();
        let pn = gn[pelvis].w_axis.truncate();
        let v = (pn - pp) / (2.0 * eps);
        ([finite_or(p.x, 0.0), finite_or(p.z, 0.0)], [finite_or(v.x, 0.0), finite_or(v.z, 0.0)])
    } else {
        ([0.0, 0.0], [0.0, 0.0])
    };
    (foot_positions, foot_velocities, hip_position, hip_velocity, contacts)
}

/// Extract a motion feature from a clip/time using an externally supplied
/// trajectory (used by the runtime matcher with the predicted trajectory).
pub fn extract_motion_feature(
    skeleton: &Skeleton,
    clip: &Clip,
    time_s: f32,
    feet: &[MotionFoot],
    pelvis_joint: usize,
    trajectory: Vec<TrajectorySample>,
    sample_rate_hz: f32,
) -> MotionFeature {
    let (foot_positions, foot_velocities, hip_position, hip_velocity, foot_contacts) =
        extract_feature_parts(skeleton, clip, time_s, feet, pelvis_joint, sample_rate_hz);
    MotionFeature {
        trajectory,
        foot_positions,
        foot_velocities,
        hip_position,
        hip_velocity,
        foot_contacts,
    }
}

fn auto_tags(name: &str) -> Vec<String> {
    let mut tags = BTreeSet::new();
    let full = name.trim().to_ascii_lowercase();
    if !full.is_empty() {
        tags.insert(full.clone());
    }
    for tok in full.split(|c: char| !c.is_ascii_alphanumeric()) {
        if !tok.is_empty() {
            tags.insert(tok.to_string());
        }
    }
    tags.into_iter().collect()
}

/// Flat searchable motion database built from a slice of clips on one
/// skeleton. Supports tag filtering, per-channel standard-deviation
/// normalization and continuation hysteresis.
#[derive(Clone, Debug)]
pub struct MotionDatabase {
    pub skeleton: Skeleton,
    pub sample_rate_hz: f32,
    pub clips: Vec<MotionClip>,
    pub frames: Vec<MotionFrame>,
    pub feet: Vec<MotionFoot>,
    pub pelvis_joint: usize,
    pub trajectory_predictor: TrajectoryPredictor,
    pub feature_weights: FeatureWeights,
    pub feature_means: Vec<f32>,
    pub feature_std: Vec<f32>,
    pub channel_count: usize,
    pub continuation_bonus: f32,
    pub continuation_window_s: f32,
    pub min_switch_improvement: f32,
}

impl MotionDatabase {
    pub fn new(skeleton: &Skeleton) -> Self {
        let feet = resolve_feet(skeleton);
        let pelvis = find_pelvis_joint(skeleton);
        Self {
            skeleton: skeleton.clone(),
            sample_rate_hz: 30.0,
            clips: Vec::new(),
            frames: Vec::new(),
            feet,
            pelvis_joint: pelvis,
            trajectory_predictor: TrajectoryPredictor::default(),
            feature_weights: FeatureWeights::default(),
            feature_means: Vec::new(),
            feature_std: Vec::new(),
            channel_count: 0,
            continuation_bonus: 0.15,
            continuation_window_s: 0.35,
            min_switch_improvement: 0.04,
        }
    }

    pub fn with_sample_rate(mut self, hz: f32) -> Self {
        if hz.is_finite() && hz > 0.0 {
            self.sample_rate_hz = hz.clamp(1.0, 240.0);
        }
        self
    }

    pub fn with_feature_weights(mut self, weights: FeatureWeights) -> Self {
        self.feature_weights = weights;
        self
    }

    pub fn with_continuation(mut self, bonus: f32, window_s: f32, min_switch_improvement: f32) -> Self {
        self.continuation_bonus = finite_or(bonus, 0.0).max(0.0);
        self.continuation_window_s = finite_or(window_s, 0.35).max(0.0);
        self.min_switch_improvement = finite_or(min_switch_improvement, 0.0).max(0.0);
        self
    }

    pub fn with_feet(mut self, feet: Vec<MotionFoot>) -> Self {
        if !feet.is_empty() {
            self.feet = feet;
        }
        self
    }

    pub fn with_trajectory_predictor(mut self, predictor: TrajectoryPredictor) -> Self {
        self.trajectory_predictor = predictor;
        self
    }

    /// Build a database from every clip using automatic name-token tags.
    pub fn build(skeleton: &Skeleton, clips: &[Clip]) -> Self {
        let mut db = Self::new(skeleton);
        for clip in clips {
            db.add_clip(clip.clone());
        }
        db
    }

    /// Add a clip with automatic tags tokenized from the clip name.
    pub fn add_clip(&mut self, clip: Clip) -> usize {
        let tags = auto_tags(&clip.name);
        self.add_clip_with_tags(clip, &tags)
    }

    /// Add a clip with explicit lowercase tags (plus automatic name tokens
    /// retained for convenience). Accepts `&[&str]` or `&[String]`.
    pub fn add_clip_with_tags<S: AsRef<str>>(&mut self, clip: Clip, tags: &[S]) -> usize {
        let idx = self.clips.len();
        let mut all = BTreeSet::new();
        for t in auto_tags(&clip.name) {
            all.insert(t);
        }
        // Looping clips form the default locomotion set; name tokens such as
        // "strafe"/"walk"/"sprint" remain available for finer filtering.
        if clip.looping {
            all.insert("locomotion".to_string());
        }
        for t in tags {
            let t = t.as_ref().trim().to_ascii_lowercase();
            if !t.is_empty() {
                all.insert(t);
            }
        }
        let tag_vec: Vec<String> = all.into_iter().collect();
        let skeleton = self.skeleton.clone();
        let dur = clip.duration_s;
        let dur = if dur.is_finite() && dur > 1e-4 { dur } else { 1e-4 };
        let rate = if self.sample_rate_hz.is_finite() && self.sample_rate_hz > 0.0 {
            self.sample_rate_hz.clamp(1.0, 240.0)
        } else {
            30.0
        };
        let n = ((dur * rate).ceil() as usize).clamp(1, 20000);
        let count = if clip.looping { n } else { n + 1 };
        let mut new_frames = Vec::with_capacity(count);
        let feet = self.feet.clone();
        let pelvis = self.pelvis_joint;
        let offsets = self.trajectory_predictor.offsets_s;
        for i in 0..count {
            let t = if count <= 1 {
                0.0
            } else if clip.looping {
                dur * i as f32 / n as f32
            } else {
                dur * i as f32 / n as f32
            };
            let trajectory = compute_clip_trajectory(&clip, t, &offsets);
            let feature = extract_motion_feature(&skeleton, &clip, t, &feet, pelvis, trajectory, rate);
            new_frames.push(MotionFrame { clip_idx: idx, time_s: t, raw_feature: feature.flat_values() });
        }
        self.clips.push(MotionClip { clip, tags: tag_vec });
        self.frames.extend(new_frames);
        self.rebuild_stats();
        idx
    }

    /// Add a clip with explicit string slice tags.
    pub fn add_clip_tagged(&mut self, clip: Clip, tags: &[&str]) -> usize {
        self.add_clip_with_tags(clip, tags)
    }

    pub fn set_clip_tags(&mut self, clip_idx: usize, tags: &[&str]) {
        if let Some(c) = self.clips.get_mut(clip_idx) {
            let mut all = BTreeSet::new();
            for t in auto_tags(&c.clip.name) {
                all.insert(t);
            }
            for t in tags {
                let t = t.trim().to_ascii_lowercase();
                if !t.is_empty() {
                    all.insert(t);
                }
            }
            c.tags = all.into_iter().collect();
        }
    }

    pub fn clip(&self, idx: usize) -> Option<&Clip> {
        self.clips.get(idx).map(|c| &c.clip)
    }

    pub fn clip_tags(&self, idx: usize) -> Option<&[String]> {
        self.clips.get(idx).map(|c| c.tags.as_slice())
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    fn rebuild_stats(&mut self) {
        let channels = self.frames.first().map(|f| f.raw_feature.len()).unwrap_or(0);
        self.channel_count = channels;
        if channels == 0 {
            self.feature_means.clear();
            self.feature_std.clear();
            return;
        }
        let n = self.frames.len().max(1) as f32;
        let mut means = vec![0.0f32; channels];
        for f in &self.frames {
            for i in 0..channels {
                means[i] += f.raw_feature.get(i).copied().unwrap_or(0.0);
            }
        }
        for m in &mut means {
            *m /= n;
        }
        let mut vars = vec![0.0f32; channels];
        for f in &self.frames {
            for i in 0..channels {
                let d = f.raw_feature.get(i).copied().unwrap_or(0.0) - means[i];
                vars[i] += d * d;
            }
        }
        let mut stds = Vec::with_capacity(channels);
        for v in vars {
            let sd = (v / n).max(0.0).sqrt();
            // Degenerate constant channels act as unscaled offsets, never as a
            // near-zero divisor that amplifies noise.
            stds.push(if sd.is_finite() && sd > 1e-5 { sd } else { 1.0 });
        }
        self.feature_means = means;
        self.feature_std = stds;
    }

    fn channel_weight(&self, i: usize) -> f32 {
        let traj_channels = self.trajectory_predictor.offsets_s.len() * 4;
        let foot_pos_start = traj_channels;
        let foot_vel_start = foot_pos_start + self.feet.len() * 2;
        let hip_pos_start = foot_vel_start + self.feet.len() * 2;
        let hip_vel_start = hip_pos_start + 2;
        let contact_start = hip_vel_start + 2;
        let w = if i < traj_channels {
            if i % 4 < 2 {
                self.feature_weights.trajectory_pos
            } else {
                self.feature_weights.trajectory_facing
            }
        } else if i < foot_vel_start {
            self.feature_weights.foot_position
        } else if i < hip_pos_start {
            self.feature_weights.foot_velocity
        } else if i < hip_vel_start {
            self.feature_weights.hip_position
        } else if i < contact_start {
            self.feature_weights.hip_velocity
        } else {
            self.feature_weights.foot_contact
        };
        let w = finite_or(w, 1.0).max(0.0);
        w.sqrt()
    }

    fn scaled_vector(&self, raw: &[f32]) -> Vec<f32> {
        let n = self.channel_count;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let val = raw.get(i).copied().unwrap_or(0.0);
            let mean = self.feature_means.get(i).copied().unwrap_or(0.0);
            let std = self.feature_std.get(i).copied().unwrap_or(1.0).max(1e-6);
            let w = self.channel_weight(i);
            out.push(((finite_or(val, 0.0) - mean) / std) * w);
        }
        out
    }

    fn time_distance(&self, clip_idx: usize, a: f32, b: f32) -> f32 {
        let d = (a - b).abs();
        if let Some(c) = self.clip(clip_idx) {
            if c.looping {
                let dur = c.duration_s.max(1e-4);
                let dmod = d % dur;
                dmod.min((dur - dmod).abs())
            } else {
                d
            }
        } else {
            d
        }
    }

    /// Find the best matching database frame.
    ///
    /// `current` is the matcher's current `(clip_idx, time_s)` used for
    /// continuation bonus / anti-chatter hysteresis. `tag_filter` restricts the
    /// search to clips carrying the matching tag (case-insensitive).
    pub fn search_best(
        &self,
        query: &MotionFeature,
        current: Option<(usize, f32)>,
        tag_filter: Option<&str>,
    ) -> Option<MotionMatch> {
        if self.frames.is_empty() || self.channel_count == 0 {
            return None;
        }
        let raw_q = query.flat_values();
        let q = self.scaled_vector(&raw_q);
        let n_ch = q.len().max(1) as f32;
        let filter = tag_filter.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let mut best: Option<(f32, f32, MotionMatch)> = None; // (adjusted, raw, match)
        let mut best_cont: Option<(f32, MotionMatch)> = None; // (raw cost, match)
        let mut best_non_cont: Option<(f32, MotionMatch)> = None;
        for (fi, frame) in self.frames.iter().enumerate() {
            if let Some(tag) = &filter {
                let Some(mc) = self.clips.get(frame.clip_idx) else { continue };
                if !mc.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                    continue;
                }
            }
            let mut sum = 0.0f32;
            for i in 0..self.channel_count {
                let val = frame.raw_feature.get(i).copied().unwrap_or(0.0);
                let mean = self.feature_means.get(i).copied().unwrap_or(0.0);
                let std = self.feature_std.get(i).copied().unwrap_or(1.0).max(1e-6);
                let w = self.channel_weight(i);
                let fv = ((finite_or(val, 0.0) - mean) / std) * w;
                let d = fv - q.get(i).copied().unwrap_or(0.0);
                sum += d * d;
            }
            let cost = finite_or(sum / n_ch, f32::MAX);
            let continuation = current
                .map(|(cc, ct)| {
                    frame.clip_idx == cc && self.time_distance(frame.clip_idx, frame.time_s, ct) <= self.continuation_window_s
                })
                .unwrap_or(false);
            let adjusted = if continuation { (cost - self.continuation_bonus).max(0.0) } else { cost };
            let m = MotionMatch {
                clip_idx: frame.clip_idx,
                time_s: frame.time_s,
                frame_index: fi,
                cost,
                continuation,
            };
            if best.as_ref().map(|(ba, _, _)| adjusted < *ba).unwrap_or(true) {
                best = Some((adjusted, cost, m));
            }
            if continuation {
                if best_cont.as_ref().map(|(bc, _)| cost < *bc).unwrap_or(true) {
                    best_cont = Some((cost, m));
                }
            } else if best_non_cont.as_ref().map(|(bc, _)| cost < *bc).unwrap_or(true) {
                best_non_cont = Some((cost, m));
            }
        }
        let (_, _, best_match) = best?;
        if let Some((cont_cost, cont_match)) = best_cont {
            if let Some((non_cost, non_match)) = best_non_cont {
                if non_cost + self.min_switch_improvement < cont_cost {
                    return Some(non_match);
                }
            }
            return Some(cont_match);
        }
        Some(best_match)
    }
}

// ---------------------------------------------------------------------------
// MotionMatcher runtime controller
// ---------------------------------------------------------------------------

/// Output of one [`MotionMatcher::update`] frame.
#[derive(Clone, Debug)]
pub struct MotionMatcherOutput {
    pub pose: Pose,
    pub root_delta: Transform,
    pub notifies: Vec<AnimNotifyEvent>,
    pub clip_idx: Option<usize>,
    pub time_s: f32,
    pub transitioned: bool,
    pub transition_count: usize,
    pub match_cost: f32,
}

/// Runtime motion-matching controller owning current `(clip_idx, time_s)`,
/// inertializer state, search cadence and anti-chatter hysteresis.
#[derive(Clone, Debug)]
pub struct MotionMatcher {
    pub database: MotionDatabase,
    pub inertializer: Inertializer,
    pub clip_idx: Option<usize>,
    pub time_s: f32,
    pub prev_time_s: f32,
    pub search_interval_s: f32,
    pub blend_duration_s: f32,
    search_timer_s: f32,
    last_desired_velocity: Vec3,
    last_desired_facing: Vec3,
    prev_pose: Pose,
    prev_prev_pose: Pose,
    current_pose: Pose,
    has_pose: bool,
    pub transition_count: usize,
    pub last_match_cost: f32,
    pub last_transitioned: bool,
}

impl MotionMatcher {
    pub fn new(skeleton: &Skeleton, database: MotionDatabase) -> Self {
        let bind = Pose::bind_pose(skeleton);
        Self {
            database,
            inertializer: Inertializer::new(skeleton),
            clip_idx: None,
            time_s: 0.0,
            prev_time_s: 0.0,
            search_interval_s: 0.1,
            blend_duration_s: 0.18,
            search_timer_s: 0.0,
            last_desired_velocity: Vec3::ZERO,
            last_desired_facing: Vec3::NEG_Z,
            prev_pose: bind.clone(),
            prev_prev_pose: bind.clone(),
            current_pose: bind,
            has_pose: false,
            transition_count: 0,
            last_match_cost: 0.0,
            last_transitioned: false,
        }
    }

    pub fn with_search_interval(mut self, interval_s: f32) -> Self {
        if interval_s.is_finite() && interval_s > 0.0 {
            self.search_interval_s = interval_s.clamp(0.01, 2.0);
        }
        self
    }

    pub fn with_blend_duration(mut self, blend_s: f32) -> Self {
        if blend_s.is_finite() && blend_s >= 0.0 {
            self.blend_duration_s = blend_s.clamp(0.0, 1.0);
        }
        self
    }

    fn bind_query_feature(&self, skeleton: &Skeleton, trajectory: Vec<TrajectorySample>) -> MotionFeature {
        let bind = skeleton.bind_positions();
        let pelvis = self.database.pelvis_joint;
        let hip_pos = bind
            .get(pelvis)
            .map(|p| [finite_or(p.x, 0.0), finite_or(p.z, 0.0)])
            .unwrap_or([0.0, 0.0]);
        let foot_positions: Vec<[f32; 2]> = self
            .database
            .feet
            .iter()
            .map(|f| {
                bind.get(f.joint)
                    .map(|p| [finite_or(p.x, 0.0), finite_or(p.z, 0.0)])
                    .unwrap_or([0.0, 0.0])
            })
            .collect();
        let n = foot_positions.len();
        MotionFeature {
            trajectory,
            foot_positions,
            foot_velocities: vec![[0.0, 0.0]; n],
            hip_position: hip_pos,
            hip_velocity: [0.0, 0.0],
            foot_contacts: vec![0.0; n],
        }
    }

    fn build_query_feature(
        &self,
        skeleton: &Skeleton,
        trajectory: Vec<TrajectorySample>,
    ) -> MotionFeature {
        if let Some(ci) = self.clip_idx {
            if let Some(clip) = self.database.clip(ci) {
                return extract_motion_feature(
                    skeleton,
                    clip,
                    self.time_s,
                    &self.database.feet,
                    self.database.pelvis_joint,
                    trajectory,
                    self.database.sample_rate_hz,
                );
            }
        }
        self.bind_query_feature(skeleton, trajectory)
    }

    fn sharp_input_change(&self, desired_velocity: Vec3, desired_facing: Vec3) -> bool {
        let last_speed = self.last_desired_velocity.length();
        let new_speed = desired_velocity.length();
        if last_speed > 0.5 && new_speed < 0.2 {
            return true;
        }
        if last_speed > 0.3 && new_speed > 0.3 {
            let dot = (self.last_desired_velocity.normalize().dot(desired_velocity.normalize())).clamp(-1.0, 1.0);
            if dot < 50.0f32.to_radians().cos() {
                return true;
            }
        }
        let lf = sanitize_horizontal(self.last_desired_facing);
        let nf = sanitize_horizontal(desired_facing);
        if let (Some(a), Some(b)) = (lf, nf) {
            let dot = a.dot(b).clamp(-1.0, 1.0);
            if dot < 60.0f32.to_radians().cos() {
                return true;
            }
        }
        false
    }

    /// Step the matcher and return an inertialized pose plus exact clip root
    /// motion delta and notifies.
    ///
    /// Velocities/facings are character-local horizontal vectors (`-Z`
    /// forward, `+X` right). `tag_filter` optionally restricts searches to a
    /// clip tag such as `"locomotion"` or `"strafe"`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        skeleton: &Skeleton,
        dt: f32,
        current_velocity: Vec3,
        desired_velocity: Vec3,
        current_facing: Vec3,
        desired_facing: Vec3,
        tag_filter: Option<&str>,
    ) -> MotionMatcherOutput {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let current_velocity = sanitize_velocity(current_velocity);
        let desired_velocity = sanitize_velocity(desired_velocity);
        let current_facing = sanitize_horizontal(current_facing).unwrap_or(Vec3::NEG_Z);
        let desired_facing = sanitize_horizontal(desired_facing).unwrap_or(current_facing);
        let predictor = self.database.trajectory_predictor.clone();
        let samples = predictor.predict(current_velocity, desired_velocity, current_facing, desired_facing);
        let trajectory = samples.to_vec();

        let sharp = self.sharp_input_change(desired_velocity, desired_facing);
        self.search_timer_s += dt;
        let need_search = self.clip_idx.is_none() || self.search_timer_s >= self.search_interval_s.max(1e-4) || sharp;
        let mut transitioned = false;
        if need_search {
            self.search_timer_s = 0.0;
            if !self.database.frames.is_empty() {
                let query = self.build_query_feature(skeleton, trajectory.clone());
                let current = self.clip_idx.map(|ci| (ci, self.time_s));
                if let Some(best) = self.database.search_best(&query, current, tag_filter) {
                    self.last_match_cost = best.cost;
                    let same_clip = self.clip_idx == Some(best.clip_idx);
                    let near_time = same_clip
                        && self
                            .database
                            .time_distance(best.clip_idx, best.time_s, self.time_s)
                            <= self.database.continuation_window_s.max(0.2);
                    if !same_clip || !near_time {
                        let Some(new_clip) = self.database.clip(best.clip_idx).cloned() else {
                            self.update_last(desired_velocity, desired_facing);
                            return self.output_empty(skeleton);
                        };
                        let new_pose = new_clip.sample_pose(skeleton, best.time_s);
                        if self.has_pose && self.blend_duration_s > 1e-4 {
                            self.inertializer.trigger_transition(
                                &self.current_pose,
                                &self.prev_pose,
                                &new_pose,
                                dt.max(1e-4),
                                self.blend_duration_s,
                            );
                        } else {
                            self.inertializer.reset();
                        }
                        if self.clip_idx.is_some() {
                            self.transition_count += 1;
                            transitioned = true;
                        }
                        self.clip_idx = Some(best.clip_idx);
                        self.time_s = best.time_s;
                        self.prev_time_s = best.time_s;
                    }
                }
            }
        }
        self.update_last(desired_velocity, desired_facing);
        self.last_transitioned = transitioned;
        let Some(ci) = self.clip_idx else {
            let bind = Pose::bind_pose(skeleton);
            return MotionMatcherOutput {
                pose: bind.clone(),
                root_delta: bind.root_delta,
                notifies: Vec::new(),
                clip_idx: None,
                time_s: 0.0,
                transitioned,
                transition_count: self.transition_count,
                match_cost: self.last_match_cost,
            };
        };
        let Some(clip) = self.database.clip(ci).cloned() else {
            let bind = Pose::bind_pose(skeleton);
            return MotionMatcherOutput {
                pose: bind.clone(),
                root_delta: bind.root_delta,
                notifies: Vec::new(),
                clip_idx: None,
                time_s: 0.0,
                transitioned,
                transition_count: self.transition_count,
                match_cost: self.last_match_cost,
            };
        };
        let dur = clip.duration_s.max(1e-4);
        let prev_t = self.time_s;
        let new_t = if clip.looping {
            let mut x = (prev_t + dt) % dur;
            if x < 0.0 {
                x += dur;
            }
            x
        } else {
            (prev_t + dt).min(dur)
        };
        let (mut pose, notifies) = clip.sample(skeleton, new_t, prev_t);
        let exact_root_delta = pose.root_delta;
        if self.inertializer.is_active() {
            self.inertializer.apply(&mut pose, dt.max(1e-4));
        }
        // Keep root motion exact (not visually blended) for deterministic
        // gameplay integration.
        pose.root_delta = exact_root_delta;
        self.prev_time_s = prev_t;
        self.time_s = new_t;
        self.prev_prev_pose = self.prev_pose.clone();
        self.prev_pose = self.current_pose.clone();
        self.current_pose = pose.clone();
        self.has_pose = true;
        MotionMatcherOutput {
            pose,
            root_delta: exact_root_delta,
            notifies,
            clip_idx: Some(ci),
            time_s: new_t,
            transitioned,
            transition_count: self.transition_count,
            match_cost: self.last_match_cost,
        }
    }

    fn update_last(&mut self, desired_velocity: Vec3, desired_facing: Vec3) {
        self.last_desired_velocity = desired_velocity;
        self.last_desired_facing = desired_facing;
    }

    fn output_empty(&mut self, skeleton: &Skeleton) -> MotionMatcherOutput {
        let bind = Pose::bind_pose(skeleton);
        MotionMatcherOutput {
            pose: bind.clone(),
            root_delta: bind.root_delta,
            notifies: Vec::new(),
            clip_idx: None,
            time_s: 0.0,
            transitioned: false,
            transition_count: self.transition_count,
            match_cost: self.last_match_cost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sample_yaw(s: TrajectorySample) -> f32 {
        (-s.local_facing_xz[0]).atan2(-s.local_facing_xz[1])
    }

    #[test]
    fn trajectory_predict_starts_at_current_facing_and_converges_monotonically() {
        // Current facing = -Z (yaw 0); desired facing = +X (yaw -pi/2).
        let current = Vec3::NEG_Z;
        let desired = Vec3::X;
        let target_yaw = -PI * 0.5;

        // Near t = 0 the prediction must start at the current facing, not the
        // desired facing (guards against an inverted decaying sign bug).
        let near_zero = TrajectoryPredictor::default().with_offsets([0.0, 0.02, 0.05]);
        let s0 = near_zero.predict(Vec3::ZERO, Vec3::ZERO, current, desired);
        assert!(sample_yaw(s0[0]).abs() < 1e-5, "t=0 yaw {}", sample_yaw(s0[0]));
        assert!((sample_yaw(s0[0]) - target_yaw).abs() > 1.0);
        assert!(sample_yaw(s0[1]).abs() < 0.05, "t=0.02 yaw should stay near current: {}", sample_yaw(s0[1]));

        // At +0.2, +0.4, +0.6 s the yaw converges monotonically to the desired yaw.
        let pred = TrajectoryPredictor::default();
        let samples = pred.predict(Vec3::ZERO, Vec3::ZERO, current, desired);
        assert_eq!(samples[0].offset_s, 0.2);
        assert_eq!(samples[1].offset_s, 0.4);
        assert_eq!(samples[2].offset_s, 0.6);
        let mut prev_err = (target_yaw - 0.0f32).abs();
        let mut prev_yaw = 0.0f32;
        for s in samples {
            let yaw = sample_yaw(s);
            let err = wrap_pi(target_yaw - yaw).abs();
            assert!(err < prev_err - 1e-4, "yaw error did not decrease: {err} vs {prev_err}");
            assert!(yaw < prev_yaw - 1e-4, "yaw did not move monotonically toward target: {yaw} vs {prev_yaw}");
            prev_err = err;
            prev_yaw = yaw;
        }
        assert!(prev_err < 0.05, "final prediction should be near desired yaw: err {prev_err}");

        // Opposite-direction prediction moves from the current facing toward
        // the desired facing without an inverted sign.
        let s_opp = pred.predict(Vec3::ZERO, Vec3::ZERO, desired, current);
        let opp_yaw = sample_yaw(s_opp[0]);
        assert!(opp_yaw > target_yaw - 0.2 && opp_yaw < 0.0, "opposite yaw {opp_yaw}");
    }
}
