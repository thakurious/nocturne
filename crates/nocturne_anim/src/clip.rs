//! Quantized joint tracks, root-motion tracks, notifies and `Clip` sampling.

use nocturne_core::{Quat, Transform, Vec3};
use nocturne_rig::Skeleton;

use crate::pose::{
    quat_from_rotvec, quat_to_rotvec, slerp, AnimNotifyEvent, FootLockInterval, FootSide, Pose,
};

/// Interpolation mode of a keyframe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interp {
    Linear,
    CubicHermite,
}

/// Translation / scale keyframe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vec3Key {
    pub time_s: f32,
    pub value: Vec3,
    /// Incoming tangent (per second) used by `CubicHermite`.
    pub in_tangent: Vec3,
    /// Outgoing tangent (per second) used by `CubicHermite`.
    pub out_tangent: Vec3,
    pub interp: Interp,
}

impl Vec3Key {
    pub fn linear(time_s: f32, value: Vec3) -> Self {
        Self { time_s, value, in_tangent: Vec3::ZERO, out_tangent: Vec3::ZERO, interp: Interp::Linear }
    }
    pub fn cubic(time_s: f32, value: Vec3, in_tangent: Vec3, out_tangent: Vec3) -> Self {
        Self { time_s, value, in_tangent, out_tangent, interp: Interp::CubicHermite }
    }
}

/// Rotation keyframe. Component-wise `CubicHermite` is evaluated with sign
/// continuity and renormalized; `Linear` uses shortest-arc slerp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuatKey {
    pub time_s: f32,
    pub value: Quat,
    pub in_tangent: Quat,
    pub out_tangent: Quat,
    pub interp: Interp,
}

impl QuatKey {
    pub fn linear(time_s: f32, value: Quat) -> Self {
        let value = if value.length_squared() < 1e-12 { Quat::IDENTITY } else { value.normalize() };
        Self { time_s, value, in_tangent: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), out_tangent: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), interp: Interp::Linear }
    }
    pub fn cubic(time_s: f32, value: Quat, in_tangent: Quat, out_tangent: Quat) -> Self {
        let value = if value.length_squared() < 1e-12 { Quat::IDENTITY } else { value.normalize() };
        Self { time_s, value, in_tangent, out_tangent, interp: Interp::CubicHermite }
    }
}

/// One joint's animation tracks.
#[derive(Clone, Debug, Default)]
pub struct JointTrack {
    pub joint: usize,
    pub translation: Vec<Vec3Key>,
    pub rotation: Vec<QuatKey>,
    pub scale: Vec<Vec3Key>,
}

impl JointTrack {
    pub fn new(joint: usize) -> Self {
        Self { joint, ..Default::default() }
    }
}

/// Make quaternion keys sign-continuous so adjacent keys never take the long
/// way around a circle (critical for 360-degree spins).
pub fn enforce_quat_continuity(keys: &mut [QuatKey]) {
    if keys.is_empty() {
        return;
    }
    if keys[0].value.w < 0.0 {
        keys[0].value = -keys[0].value;
    }
    for i in 1..keys.len() {
        if keys[i - 1].value.dot(keys[i].value) < 0.0 {
            keys[i].value = -keys[i].value;
            keys[i].in_tangent = -keys[i].in_tangent;
            keys[i].out_tangent = -keys[i].out_tangent;
        }
    }
}

fn sample_vec3(keys: &[Vec3Key], t: f32, fallback: Vec3) -> Vec3 {
    if keys.is_empty() {
        return fallback;
    }
    if t <= keys[0].time_s {
        return keys[0].value;
    }
    let last = keys.len() - 1;
    if t >= keys[last].time_s {
        return keys[last].value;
    }
    let i = keys.partition_point(|k| k.time_s <= t).saturating_sub(1);
    let a = &keys[i];
    let b = &keys[i + 1];
    let span = (b.time_s - a.time_s).max(1e-6);
    let u = ((t - a.time_s) / span).clamp(0.0, 1.0);
    match (a.interp, b.interp) {
        (Interp::CubicHermite, Interp::CubicHermite) => {
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            a.value * h00 + a.out_tangent * (h10 * span) + b.value * h01 + b.in_tangent * (h11 * span)
        }
        _ => a.value.lerp(b.value, u),
    }
}

fn sample_quat(keys: &[QuatKey], t: f32, fallback: Quat) -> Quat {
    if keys.is_empty() {
        return fallback;
    }
    if t <= keys[0].time_s {
        return keys[0].value;
    }
    let last = keys.len() - 1;
    if t >= keys[last].time_s {
        return keys[last].value;
    }
    let i = keys.partition_point(|k| k.time_s <= t).saturating_sub(1);
    let a = &keys[i];
    let b = &keys[i + 1];
    let span = (b.time_s - a.time_s).max(1e-6);
    let u = ((t - a.time_s) / span).clamp(0.0, 1.0);
    match (a.interp, b.interp) {
        (Interp::CubicHermite, Interp::CubicHermite) => {
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            let mut bq = b.value;
            let mut bin = b.in_tangent;
            let mut aout = a.out_tangent;
            if a.value.dot(bq) < 0.0 {
                bq = -bq;
                bin = -bin;
                aout = -aout;
            }
            let q = Quat::from_xyzw(
                a.value.x * h00 + aout.x * (h10 * span) + bq.x * h01 + bin.x * (h11 * span),
                a.value.y * h00 + aout.y * (h10 * span) + bq.y * h01 + bin.y * (h11 * span),
                a.value.z * h00 + aout.z * (h10 * span) + bq.z * h01 + bin.z * (h11 * span),
                a.value.w * h00 + aout.w * (h10 * span) + bq.w * h01 + bin.w * (h11 * span),
            );
            if q.length_squared() < 1e-12 {
                slerp(a.value, bq, u)
            } else {
                q.normalize()
            }
        }
        _ => slerp(a.value, b.value, u),
    }
}

/// Root-motion keyframe: cumulative character displacement, ballistic height,
/// and root orientation (yaw + optional somersault pitch/roll for flips/rolls).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootKey {
    pub time_s: f32,
    pub pos: Vec3,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
}

impl RootKey {
    pub fn new(time_s: f32, pos: Vec3, yaw_rad: f32) -> Self {
        Self { time_s, pos, yaw_rad, pitch_rad: 0.0, roll_rad: 0.0 }
    }
    pub fn with_tumble(time_s: f32, pos: Vec3, yaw_rad: f32, pitch_rad: f32, roll_rad: f32) -> Self {
        Self { time_s, pos, yaw_rad, pitch_rad, roll_rad }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootSample {
    pub pos: Vec3,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
}

impl RootSample {
    pub fn rot(&self) -> Quat {
        let yaw = Quat::from_rotation_y(self.yaw_rad);
        let pitch = Quat::from_rotation_x(self.pitch_rad);
        let roll = Quat::from_rotation_z(self.roll_rad);
        (yaw * pitch * roll).normalize()
    }
}

/// Sampled pelvis/root XZ displacement + Y ballistic arc + root rotation.
#[derive(Clone, Debug, Default)]
pub struct RootMotionTrack {
    pub duration_s: f32,
    pub keys: Vec<RootKey>,
}

impl RootMotionTrack {
    pub fn new(duration_s: f32) -> Self {
        Self { duration_s, keys: Vec::new() }
    }

    pub fn from_keys(duration_s: f32, mut keys: Vec<RootKey>) -> Self {
        keys.sort_by(|a, b| a.time_s.partial_cmp(&b.time_s).unwrap_or(std::cmp::Ordering::Equal));
        Self { duration_s, keys }
    }

    /// Build a track by sampling an analytic function densely (deterministic).
    pub fn sampled(duration_s: f32, rate_hz: f32, f: impl Fn(f32) -> RootKey) -> Self {
        let dur = duration_s.max(1e-4);
        let n = ((dur * rate_hz).ceil() as usize).max(2);
        let mut keys = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let t = dur * i as f32 / n as f32;
            let mut k = f(t);
            k.time_s = t;
            keys.push(k);
        }
        Self { duration_s: dur, keys }
    }

    pub fn sample(&self, t: f32) -> RootSample {
        if self.keys.is_empty() {
            return RootSample { pos: Vec3::ZERO, yaw_rad: 0.0, pitch_rad: 0.0, roll_rad: 0.0 };
        }
        let t = if self.duration_s > 0.0 { t.clamp(0.0, self.duration_s) } else { 0.0 };
        if t <= self.keys[0].time_s {
            let k = self.keys[0];
            return RootSample { pos: k.pos, yaw_rad: k.yaw_rad, pitch_rad: k.pitch_rad, roll_rad: k.roll_rad };
        }
        let last = self.keys.len() - 1;
        if t >= self.keys[last].time_s {
            let k = self.keys[last];
            return RootSample { pos: k.pos, yaw_rad: k.yaw_rad, pitch_rad: k.pitch_rad, roll_rad: k.roll_rad };
        }
        let i = self.keys.partition_point(|k| k.time_s <= t).saturating_sub(1);
        let a = self.keys[i];
        let b = self.keys[i + 1];
        let span = (b.time_s - a.time_s).max(1e-6);
        let u = ((t - a.time_s) / span).clamp(0.0, 1.0);
        RootSample {
            pos: a.pos.lerp(b.pos, u),
            yaw_rad: a.yaw_rad + (b.yaw_rad - a.yaw_rad) * u,
            pitch_rad: a.pitch_rad + (b.pitch_rad - a.pitch_rad) * u,
            roll_rad: a.roll_rad + (b.roll_rad - a.roll_rad) * u,
        }
    }

    /// Delta between two clip times. Handles loop wrap-around when `looping`.
    pub fn sample_delta(&self, t0: f32, t1: f32, looping: bool) -> Transform {
        if self.keys.is_empty() || self.duration_s <= 0.0 {
            return Transform::IDENTITY;
        }
        let dur = self.duration_s;
        if looping {
            // Periodic-linear extension: value(t) = floor(t/dur) * loop_delta + sample(local).
            let c0 = (t0 / dur).floor();
            let c1 = (t1 / dur).floor();
            let a_local = (t0 - c0 * dur).clamp(0.0, dur);
            let b_local = (t1 - c1 * dur).clamp(0.0, dur);
            let sa = self.sample(a_local);
            let sb = self.sample(b_local);
            let start = self.sample(0.0);
            let end = self.sample(dur);
            let cycles = c1 - c0;
            let d_pos = (end.pos - start.pos) * cycles + (sb.pos - sa.pos);
            let d_yaw = (end.yaw_rad - start.yaw_rad) * cycles + (sb.yaw_rad - sa.yaw_rad);
            let d_pitch = (end.pitch_rad - start.pitch_rad) * cycles + (sb.pitch_rad - sa.pitch_rad);
            let d_roll = (end.roll_rad - start.roll_rad) * cycles + (sb.roll_rad - sa.roll_rad);
            return delta_transform(RootSample { pos: d_pos, yaw_rad: d_yaw, pitch_rad: d_pitch, roll_rad: d_roll });
        }
        let a = self.sample(t0);
        let b = self.sample(t1);
        delta_transform(RootSample {
            pos: b.pos - a.pos,
            yaw_rad: b.yaw_rad - a.yaw_rad,
            pitch_rad: b.pitch_rad - a.pitch_rad,
            roll_rad: b.roll_rad - a.roll_rad,
        })
    }
}

fn delta_transform(d: RootSample) -> Transform {
    Transform { pos: d.pos, rot: d.rot(), scale: Vec3::ONE }
}

/// A compiled animation clip: joint tracks, root motion, notifies and explicit
/// foot-lock contact windows.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub name: String,
    pub duration_s: f32,
    pub looping: bool,
    pub tracks: Vec<JointTrack>,
    pub root_motion: RootMotionTrack,
    pub notifies: Vec<AnimNotifyEvent>,
    pub foot_locks: Vec<FootLockInterval>,
    /// True when the clip authors a two-handed weapon grip (off-hand IK lock).
    pub two_handed_grip: bool,
}

impl Clip {
    /// Build a clip from tracks and metadata, enforcing deterministic ordering
    /// and quaternion sign continuity.
    pub fn from_tracks(
        name: impl Into<String>,
        duration_s: f32,
        looping: bool,
        mut tracks: Vec<JointTrack>,
        root_motion: RootMotionTrack,
        mut notifies: Vec<AnimNotifyEvent>,
        foot_locks: Vec<FootLockInterval>,
    ) -> Self {
        tracks.sort_by_key(|t| t.joint);
        for tr in &mut tracks {
            tr.translation.sort_by(|a, b| a.time_s.partial_cmp(&b.time_s).unwrap_or(std::cmp::Ordering::Equal));
            tr.rotation.sort_by(|a, b| a.time_s.partial_cmp(&b.time_s).unwrap_or(std::cmp::Ordering::Equal));
            tr.scale.sort_by(|a, b| a.time_s.partial_cmp(&b.time_s).unwrap_or(std::cmp::Ordering::Equal));
            if !tr.rotation.is_empty() {
                enforce_quat_continuity(&mut tr.rotation);
            }
        }
        notifies.sort_by(|a, b| a.time_s.partial_cmp(&b.time_s).unwrap_or(std::cmp::Ordering::Equal));
        Self {
            name: name.into(),
            duration_s: duration_s.max(1e-4),
            looping,
            tracks,
            root_motion,
            notifies,
            foot_locks,
            two_handed_grip: false,
        }
    }

    /// Build a `Clip` from raw imported channels (the engine-agnostic shape of
    /// `nocturne_asset` glTF `ImportedClip` channels).
    pub fn from_imported(
        name: impl Into<String>,
        duration_s: f32,
        looping: bool,
        skeleton: &Skeleton,
        channels: &[RawImportedChannel],
    ) -> Result<Self, String> {
        use std::collections::BTreeMap;
        let mut by_joint: BTreeMap<usize, JointTrack> = BTreeMap::new();
        for ch in channels {
            if ch.joint_index >= skeleton.joints.len() {
                return Err(format!("channel joint {} out of range", ch.joint_index));
            }
            let track = by_joint.entry(ch.joint_index).or_insert_with(|| JointTrack::new(ch.joint_index));
            match &ch.target {
                RawChannelTarget::Translation(values) => {
                    let n = ch.times.len().min(values.len());
                    track.translation = (0..n)
                        .map(|i| {
                            let k = Vec3Key::linear(ch.times[i], Vec3::from_array(values[i]));
                            k
                        })
                        .collect();
                }
                RawChannelTarget::Rotation(values) => {
                    let n = ch.times.len().min(values.len());
                    track.rotation = (0..n)
                        .map(|i| {
                            let [x, y, z, w] = values[i];
                            QuatKey::linear(ch.times[i], Quat::from_xyzw(x, y, z, w))
                        })
                        .collect();
                }
                RawChannelTarget::Scale(values) => {
                    let n = ch.times.len().min(values.len());
                    track.scale = (0..n)
                        .map(|i| Vec3Key::linear(ch.times[i], Vec3::from_array(values[i])))
                        .collect();
                }
            }
        }
        let root = RootMotionTrack::new(duration_s.max(1e-4));
        Ok(Self::from_tracks(name, duration_s, looping, by_joint.into_values().collect(), root, Vec::new(), Vec::new()))
    }

    /// Sample the clip at `t`; returns the pose and notifies fired in
    /// `(prev_t, t]` (handling loop wrap-around).
    pub fn sample(&self, skeleton: &Skeleton, t: f32, prev_t: f32, ) -> (Pose, Vec<AnimNotifyEvent>) {
        let dur = self.duration_s.max(1e-4);
        let sample_t = if self.looping {
            let mut x = t % dur;
            if x < 0.0 {
                x += dur;
            }
            x
        } else {
            t.clamp(0.0, dur)
        };
        let mut locals: Vec<Transform> = skeleton.joints.iter().map(|j| j.bind_local).collect();
        for track in &self.tracks {
            if let Some(local) = locals.get_mut(track.joint) {
                if !track.translation.is_empty() {
                    local.pos = sample_vec3(&track.translation, sample_t, local.pos);
                }
                if !track.rotation.is_empty() {
                    local.rot = sample_quat(&track.rotation, sample_t, local.rot);
                }
                if !track.scale.is_empty() {
                    local.scale = sample_vec3(&track.scale, sample_t, local.scale);
                }
            }
        }
        // Enforce anatomical swing-twist limits at the sampled frame so linear
        // interpolation between keys never drifts past a joint limit.
        for (i, j) in skeleton.joints.iter().enumerate() {
            if j.limit.is_some() {
                if let Some(local) = locals.get_mut(i) {
                    local.rot = crate::ik::clamp_joint_limit(skeleton, i, local.rot);
                }
            }
        }
        let root_delta = if prev_t.is_finite() && prev_t >= 0.0 && (t - prev_t).abs() > 1e-9 {
            if self.looping && t < prev_t && (prev_t - t) < dur {
                // Caller clamped/wrapped; sample_delta handles wrap below.
                self.root_motion.sample_delta(prev_t, t + dur, true)
            } else {
                self.root_motion.sample_delta(prev_t, t, self.looping)
            }
        } else {
            Transform::IDENTITY
        };
        let fired = self.notifies_between(prev_t, t);
        let pose = Pose { locals, root_delta, flags: 0 };
        (pose, fired)
    }

    /// Notifies whose event time lies in `(prev_t, t]` (loop-aware).
    pub fn notifies_between(&self, prev_t: f32, t: f32) -> Vec<AnimNotifyEvent> {
        let dur = self.duration_s.max(1e-4);
        let mut out = Vec::new();
        if !prev_t.is_finite() || prev_t < 0.0 || prev_t == t {
            if prev_t < 0.0 && t >= 0.0 {
                // First frame: fire events at time 0.
                for ev in &self.notifies {
                    if ev.time_s.abs() < 1e-6 && t >= 0.0 {
                        out.push(ev.clone());
                    }
                }
            }
            return out;
        }
        if t >= prev_t {
            if self.looping && t - prev_t >= dur {
                return self.notifies.clone();
            }
            let (a, b) = if self.looping { (prev_t % dur, t % dur) } else { (prev_t, t) };
            if self.looping && b < a {
                for ev in &self.notifies {
                    if ev.time_s > a || ev.time_s <= b {
                        out.push(ev.clone());
                    }
                }
            } else {
                for ev in &self.notifies {
                    if ev.time_s > a && ev.time_s <= b {
                        out.push(ev.clone());
                    }
                }
            }
        } else if self.looping {
            let a = prev_t.rem_euclid(dur);
            let b = t.rem_euclid(dur);
            if b >= a {
                for ev in &self.notifies {
                    if ev.time_s > a || ev.time_s <= b {
                        out.push(ev.clone());
                    }
                }
            } else {
                for ev in &self.notifies {
                    if ev.time_s > a && ev.time_s <= b {
                        out.push(ev.clone());
                    }
                }
            }
        }
        out
    }

    /// Whether a notify window is open at exact time `t`.
    pub fn window_active(&self, t: f32, matches: impl Fn(&crate::pose::AnimNotifyKind) -> Option<bool>) -> bool {
        let dur = self.duration_s.max(1e-4);
        let t = t.rem_euclid(dur);
        let mut active = false;
        for ev in &self.notifies {
            if ev.time_s > t + 1e-6 {
                break;
            }
            if let Some(a) = matches(&ev.kind) {
                active = a;
            }
        }
        if self.looping {
            // Events after `t` belong to the current snapshot; a window that
            // closed before t stays closed, one that opened late in the cycle
            // and closes after t is still open.
            for ev in &self.notifies {
                if ev.time_s > t + 1e-6 {
                    if let Some(a) = matches(&ev.kind) {
                        active = !a;
                    }
                    break;
                }
            }
        }
        active
    }

    /// Whether `FootSide` is locked to the ground at time `t`.
    pub fn is_foot_locked(&self, foot: impl FootIdLike, t: f32) -> bool {
        let name = foot.joint_name();
        let _ = name;
        self.foot_locks.iter().any(|l| l.foot == foot.foot_id() && l.contains(t))
    }

    /// Convenience: is any hitbox window active at `t`?
    pub fn hitbox_active_at(&self, t: f32, id: u16) -> bool {
        self.window_active(t, |k| match k {
            crate::pose::AnimNotifyKind::HitboxActive { id: i, active, .. } if *i == id => Some(*active),
            _ => None,
        })
    }

    pub fn iframe_active_at(&self, t: f32) -> bool {
        self.window_active(t, |k| match k {
            crate::pose::AnimNotifyKind::IFrameWindow { active } => Some(*active),
            _ => None,
        })
    }

    pub fn parry_active_at(&self, t: f32) -> bool {
        self.window_active(t, |k| match k {
            crate::pose::AnimNotifyKind::ParryWindow { active } => Some(*active),
            _ => None,
        })
    }

    pub fn combo_cancel_active_at(&self, t: f32) -> bool {
        self.window_active(t, |k| match k {
            crate::pose::AnimNotifyKind::ComboCancelWindow { active } => Some(*active),
            _ => None,
        })
    }

    /// Sample a pose without notifies (used for retargeting / tooling).
    pub fn sample_pose(&self, skeleton: &Skeleton, t: f32) -> Pose {
        self.sample(skeleton, t, -1.0).0
    }
}

/// Tiny helper trait so `is_foot_locked` accepts `FootId` and `FootSide`.
pub trait FootIdLike {
    fn joint_name(&self) -> &'static str;
    fn foot_id(&self) -> crate::pose::FootId;
}

impl FootIdLike for crate::pose::FootId {
    fn joint_name(&self) -> &'static str {
        (*self).joint_name()
    }
    fn foot_id(&self) -> crate::pose::FootId {
        *self
    }
}

impl FootIdLike for FootSide {
    fn joint_name(&self) -> &'static str {
        match self {
            FootSide::Left => "foot_l",
            FootSide::Right => "foot_r",
        }
    }
    fn foot_id(&self) -> crate::pose::FootId {
        match self {
            FootSide::Left => crate::pose::FootId::Left,
            FootSide::Right => crate::pose::FootId::Right,
        }
    }
}

/// Raw imported channel target for [`Clip::from_imported`].
#[derive(Clone, Debug)]
pub enum RawChannelTarget {
    Translation(Vec<[f32; 3]>),
    Rotation(Vec<[f32; 4]>),
    Scale(Vec<[f32; 3]>),
}

/// Raw imported channel for [`Clip::from_imported`].
#[derive(Clone, Debug)]
pub struct RawImportedChannel {
    pub joint_index: usize,
    pub times: Vec<f32>,
    pub target: RawChannelTarget,
}

/// Helper used by the retargeter and skill compiler: hold a Quat's components
/// as a Vec3 (sign-continuous) for spline math.
pub fn quat_delta_rotvec(a: Quat, b: Quat) -> Vec3 {
    quat_to_rotvec((b * a.conjugate()).normalize())
}

pub fn apply_rotvec_delta(q: Quat, v: Vec3) -> Quat {
    (quat_from_rotvec(v) * q).normalize()
}
