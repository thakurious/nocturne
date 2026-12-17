//! Procedural animation warping: stride matching, lock-on body orientation,
//! terrain slope alignment and target-aligned root-motion warping.
//!
//! All warpers are engine-generic, deterministic and read/write only plain
//! [`Pose`] / [`Transform`] data for any skeleton topology.

use nocturne_core::{Quat, Transform, Vec3};
use nocturne_rig::{JointRole, Skeleton};

use crate::clip::Clip;
use crate::ik::{
    clamp_joint_limit, fk_globals, solve_two_bone_ik,
};
use crate::pose::{quat_from_rotvec, quat_to_rotvec, slerp, FootId, Pose, POSE_FLAG_POSE_WARPED};

fn smootherstep01(x: f32) -> f32 {
    let x = if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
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

/// Signed yaw angle (radians) of a character facing vector in local/world XZ.
/// Character forward convention is `-Z`; `+X` is right.
pub fn facing_yaw_rad(dir: Vec3) -> Option<f32> {
    if !dir.is_finite() {
        return None;
    }
    let x = dir.x;
    let z = dir.z;
    if x.hypot(z) < 1e-6 {
        return None;
    }
    Some((-x).atan2(-z))
}

fn yaw_of_quat(q: Quat) -> f32 {
    let f = q * Vec3::NEG_Z;
    facing_yaw_rad(f).unwrap_or(0.0)
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn sanitize_dir_horizontal(dir: Vec3) -> Vec3 {
    if !dir.is_finite() {
        return Vec3::ZERO;
    }
    let v = Vec3::new(dir.x, 0.0, dir.z);
    if v.length_squared() > 1e-10 {
        v.normalize()
    } else {
        Vec3::ZERO
    }
}

struct LimbChain {
    root: usize,
    mid: usize,
    tip: usize,
    rest_height: f32,
}

fn resolve_foot_chains(skeleton: &Skeleton) -> Vec<LimbChain> {
    let bind = skeleton.bind_positions();
    let mut out = Vec::new();
    let all = [
        FootId::Left,
        FootId::Right,
        FootId::FrontLeft,
        FootId::FrontRight,
        FootId::HindLeft,
        FootId::HindRight,
    ];
    for foot in all {
        let Some(tip) = skeleton.joint_index(foot.joint_name()) else { continue };
        let Some(mid) = skeleton.joints.get(tip).and_then(|j| j.parent) else { continue };
        let Some(root) = skeleton.joints.get(mid).and_then(|j| j.parent) else { continue };
        if root >= skeleton.joints.len() || mid >= skeleton.joints.len() || tip >= skeleton.joints.len() {
            continue;
        }
        let rest_height = bind.get(tip).map(|p| p.y).unwrap_or(0.0);
        out.push(LimbChain { root, mid, tip, rest_height });
    }
    out
}

fn find_pelvis(skeleton: &Skeleton) -> usize {
    skeleton
        .joints
        .iter()
        .position(|j| j.parent.is_none())
        .or_else(|| skeleton.find_joint(JointRole::Pelvis))
        .unwrap_or(0)
}

fn leg_lengths(skeleton: &Skeleton, chain: &LimbChain) -> (f32, f32) {
    let bind = skeleton.bind_positions();
    let l1 = bind.get(chain.mid).zip(bind.get(chain.root)).map(|(m, r)| m.distance(*r)).unwrap_or(0.0);
    let l2 = bind.get(chain.tip).zip(bind.get(chain.mid)).map(|(t, m)| t.distance(*m)).unwrap_or(0.0);
    (l1, l2)
}

fn drop_pelvis_local(pose: &mut Pose, skeleton: &Skeleton, pelvis: usize, globals: &[nocturne_core::Mat4], drop_m: f32) {
    if drop_m <= 0.0 || !drop_m.is_finite() {
        return;
    }
    let Some(local) = pose.locals.get_mut(pelvis) else { return };
    let down = Vec3::new(0.0, -drop_m, 0.0);
    let local_delta = match skeleton.joints.get(pelvis).and_then(|j| j.parent) {
        Some(p) => globals
            .get(p)
            .map(|m| m.to_scale_rotation_translation().1.conjugate() * down)
            .unwrap_or(down),
        None => down,
    };
    local.pos += local_delta;
}

/// Squared reach deficit of a leg target relative to the current hip.
fn leg_overreach(hip: Vec3, target: Vec3, l1: f32, l2: f32) -> f32 {
    let max_reach = (l1 + l2 - 0.004).max(0.01);
    let dist = hip.distance(target);
    if dist <= max_reach {
        return 0.0;
    }
    let dy = (hip.y - target.y).abs().max(0.02);
    let dxz2 = (dist * dist - dy * dy).max(0.0);
    let allowed_dy = (max_reach * max_reach - dxz2).max(0.0).sqrt();
    (dy - allowed_dy).max(0.0)
}

// ---------------------------------------------------------------------------
// StrideWarper
// ---------------------------------------------------------------------------

/// Dynamic leg-stride matching: scales authored leg reach to the ratio between
/// actual physics speed and clip-authored speed so planted feet do not skate
/// when moving slower or faster than the clip.
#[derive(Clone, Debug)]
pub struct StrideWarper {
    pub enabled: bool,
    /// Minimum safe speed ratio (clamped to avoid collapsing the stance).
    pub min_scale: f32,
    /// Maximum safe speed ratio (clamped to avoid overstretch).
    pub max_scale: f32,
    pub clip_speed_epsilon: f32,
    pub smoothing_lambda: f32,
    pub max_pelvis_drop_m: f32,
    pub current_scale: f32,
}

impl Default for StrideWarper {
    fn default() -> Self {
        Self {
            enabled: true,
            min_scale: 0.55,
            max_scale: 1.7,
            clip_speed_epsilon: 0.05,
            smoothing_lambda: 12.0,
            max_pelvis_drop_m: 0.35,
            current_scale: 1.0,
        }
    }
}

impl StrideWarper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.current_scale = 1.0;
    }

    /// Scale factor that maps authored clip speed to actual physics speed.
    pub fn compute_scale(&self, actual_speed: f32, clip_speed: f32) -> f32 {
        let actual = finite_or(actual_speed, 0.0).abs();
        let clip_speed = finite_or(clip_speed, 0.0).abs();
        let lo = finite_or(self.min_scale, 0.05).clamp(0.05, 1.0);
        let hi = finite_or(self.max_scale, 1.0).clamp(lo, 4.0).max(lo);
        if clip_speed <= self.clip_speed_epsilon.max(1e-4) {
            return 1.0;
        }
        (actual / clip_speed).clamp(lo, hi)
    }

    /// Warp one frame's leg targets and pelvis offset in place.
    pub fn apply(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        actual_speed: f32,
        clip_speed: f32,
        dt: f32,
    ) -> StrideWarpReport {
        let dt = finite_or(dt, 0.0).clamp(0.0, 0.1);
        let target_ratio = self.compute_scale(actual_speed, clip_speed);
        if !self.enabled {
            self.current_scale = 1.0;
            return StrideWarpReport { target_ratio, scale: 1.0, ..Default::default() };
        }
        let lambda = finite_or(self.smoothing_lambda, 12.0).max(0.0);
        let alpha = if dt > 0.0 { 1.0 - (-lambda * dt).exp() } else { 0.0 };
        let alpha = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 };
        if !self.current_scale.is_finite() || self.current_scale <= 0.0 {
            self.current_scale = 1.0;
        }
        self.current_scale += (target_ratio - self.current_scale) * alpha;
        if !self.current_scale.is_finite() {
            self.current_scale = 1.0;
        }
        let scale = self.current_scale.clamp(0.05, 4.0);
        let mut report = StrideWarpReport { target_ratio, scale, ..Default::default() };
        if (scale - 1.0).abs() < 1e-3 || pose.locals.is_empty() || skeleton.joints.is_empty() {
            return report;
        }
        let pelvis = find_pelvis(skeleton);
        if pelvis >= pose.locals.len() || pelvis >= skeleton.joints.len() {
            return report;
        }
        let chains = resolve_foot_chains(skeleton);
        if chains.is_empty() {
            return report;
        }
        let globals0 = fk_globals(skeleton, &pose.locals);
        let pelvis_pos = globals0[pelvis].w_axis.truncate();
        let mut targets: Vec<(usize, Vec3, Vec3)> = Vec::with_capacity(chains.len());
        for (ci, chain) in chains.iter().enumerate() {
            if chain.tip >= globals0.len() || chain.root >= globals0.len() || chain.mid >= globals0.len() {
                continue;
            }
            let foot0 = globals0[chain.tip].w_axis.truncate();
            // Scale horizontal stride around the pelvis vertical axis; keep the
            // foot's height so ground contact stays flat.
            let target = Vec3::new(
                pelvis_pos.x + (foot0.x - pelvis_pos.x) * scale,
                foot0.y,
                pelvis_pos.z + (foot0.z - pelvis_pos.z) * scale,
            );
            let hip = globals0[chain.root].w_axis.truncate();
            targets.push((ci, target, hip));
        }
        if targets.is_empty() {
            return report;
        }
        let mut max_drop = 0.0f32;
        for &(ci, target, hip) in &targets {
            let chain = &chains[ci];
            let (l1, l2) = leg_lengths(skeleton, chain);
            max_drop = max_drop.max(leg_overreach(hip, target, l1, l2));
        }
        let drop = max_drop.min(finite_or(self.max_pelvis_drop_m, 0.35).max(0.0));
        if drop > 1e-5 {
            drop_pelvis_local(pose, skeleton, pelvis, &globals0, drop);
            report.pelvis_offset_m = -drop;
        }
        let mut max_err = 0.0f32;
        for (ci, target, _) in targets {
            let chain = &chains[ci];
            let mid0 = globals0[chain.mid].w_axis.truncate();
            // Pole hint: preserve the authored knee bend plane using the old
            // mid joint plus a small outward bias.
            let pole = mid0 + (mid0 - target) * 0.05;
            let res = solve_two_bone_ik(pose, skeleton, chain.root, chain.mid, chain.tip, target, pole);
            if res.tip_error.is_finite() {
                max_err = max_err.max(res.tip_error);
            }
        }
        report.max_ik_error = max_err;
        report.applied = true;
        pose.flags |= POSE_FLAG_POSE_WARPED;
        report
    }
}

/// Result of one [`StrideWarper::apply`] call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StrideWarpReport {
    pub target_ratio: f32,
    pub scale: f32,
    pub applied: bool,
    pub max_ik_error: f32,
    pub pelvis_offset_m: f32,
}

// ---------------------------------------------------------------------------
// OrientationWarper
// ---------------------------------------------------------------------------

/// Lock-on strafing orientation warp: turns the pelvis/lower body toward the
/// movement direction while counter-rotating spine/chest toward the character's
/// target facing, respecting anatomical spine twist limits.
#[derive(Clone, Debug)]
pub struct OrientationWarper {
    pub enabled: bool,
    /// Hard clamp on lower-body movement alignment yaw (radians).
    pub max_lower_yaw_rad: f32,
    pub smoothing_lambda: f32,
    pub current_lower_yaw: f32,
    pub current_counter_yaw: f32,
}

impl Default for OrientationWarper {
    fn default() -> Self {
        Self {
            enabled: true,
            max_lower_yaw_rad: 2.2,
            smoothing_lambda: 16.0,
            current_lower_yaw: 0.0,
            current_counter_yaw: 0.0,
        }
    }
}

impl OrientationWarper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.current_lower_yaw = 0.0;
        self.current_counter_yaw = 0.0;
    }

    /// Apply orientation warping to `pose`. `movement_dir_local` and
    /// `target_facing_local` are direction vectors in the character root's
    /// local space (`-Z` forward, `+X` right).
    pub fn apply(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        movement_dir_local: Vec3,
        target_facing_local: Vec3,
        dt: f32,
    ) -> OrientationWarpReport {
        let dt = finite_or(dt, 0.0).clamp(0.0, 0.1);
        let move_dir = sanitize_dir_horizontal(movement_dir_local);
        let target_dir = sanitize_dir_horizontal(target_facing_local);
        let movement_yaw = facing_yaw_rad(move_dir).unwrap_or(0.0);
        let target_yaw = facing_yaw_rad(target_dir).unwrap_or(0.0);
        let max_lower = finite_or(self.max_lower_yaw_rad, 2.2).abs().clamp(0.0, std::f32::consts::PI);
        let lower_target = movement_yaw.clamp(-max_lower, max_lower);
        let counter_target = wrap_pi(target_yaw - lower_target);
        let lambda = finite_or(self.smoothing_lambda, 16.0).max(0.0);
        let alpha = if dt > 0.0 { 1.0 - (-lambda * dt).exp() } else { 0.0 };
        let alpha = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 };
        if !self.current_lower_yaw.is_finite() {
            self.current_lower_yaw = 0.0;
        }
        if !self.current_counter_yaw.is_finite() {
            self.current_counter_yaw = 0.0;
        }
        self.current_lower_yaw = wrap_pi(self.current_lower_yaw + wrap_pi(lower_target - self.current_lower_yaw) * alpha);
        self.current_counter_yaw = wrap_pi(self.current_counter_yaw + wrap_pi(counter_target - self.current_counter_yaw) * alpha);
        let mut report = OrientationWarpReport {
            movement_yaw_rad: movement_yaw,
            target_yaw_rad: target_yaw,
            lower_target_yaw_rad: lower_target,
            pelvis_yaw_rad: self.current_lower_yaw,
            counter_yaw_applied_rad: 0.0,
            remaining_counter_error_rad: 0.0,
            clamped: (movement_yaw - lower_target).abs() > 1e-4,
            applied: false,
        };
        if !self.enabled || pose.locals.is_empty() || skeleton.joints.is_empty() {
            return report;
        }
        let pelvis = find_pelvis(skeleton);
        if pelvis >= pose.locals.len() || pelvis >= skeleton.joints.len() {
            return report;
        }
        // Apply lower-body yaw at the pelvis/root pivot so both legs rotate as
        // a coherent stance around the character's vertical axis.
        if self.current_lower_yaw.abs() > 1e-6 {
            let q_lower = Quat::from_rotation_y(self.current_lower_yaw);
            pose.locals[pelvis].rot = (q_lower * pose.locals[pelvis].rot).normalize();
        }
        // Counter-rotate spine + chest back toward the lock-on target facing.
        let mut spine_joints: Vec<usize> = skeleton
            .joints
            .iter()
            .enumerate()
            .filter(|(_, j)| matches!(j.role, JointRole::Spine | JointRole::Chest))
            .map(|(i, _)| i)
            .filter(|i| *i < pose.locals.len())
            .collect();
        spine_joints.sort_unstable();
        if spine_joints.is_empty() {
            // Generic skeleton fallback: all ancestors between pelvis and head.
            if let Some(head) = skeleton.find_joint(JointRole::Head) {
                let mut cur = skeleton.joints.get(head).and_then(|j| j.parent);
                while let Some(p) = cur {
                    if p == pelvis {
                        break;
                    }
                    spine_joints.push(p);
                    cur = skeleton.joints.get(p).and_then(|j| j.parent);
                }
                spine_joints.sort_unstable();
                spine_joints.dedup();
            }
        }
        if spine_joints.is_empty() {
            report.remaining_counter_error_rad = wrap_pi(target_yaw - self.current_lower_yaw);
            return report;
        }
        let per_joint = self.current_counter_yaw / spine_joints.len() as f32;
        let mut applied_counter = 0.0f32;
        for &j in &spine_joints {
            let q = Quat::from_rotation_y(per_joint);
            let proposed = (q * pose.locals[j].rot).normalize();
            let final_rot = if skeleton.joints[j].limit.is_some() {
                clamp_joint_limit(skeleton, j, proposed)
            } else {
                proposed
            };
            pose.locals[j].rot = final_rot;
            applied_counter += per_joint;
        }
        report.counter_yaw_applied_rad = applied_counter;
        report.remaining_counter_error_rad =
            wrap_pi(target_yaw - (self.current_lower_yaw + applied_counter));
        if report.remaining_counter_error_rad.abs() > 1e-3 {
            report.clamped = true;
        }
        report.applied = true;
        pose.flags |= POSE_FLAG_POSE_WARPED;
        report
    }
}

/// Result of one [`OrientationWarper::apply`] call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrientationWarpReport {
    pub movement_yaw_rad: f32,
    pub target_yaw_rad: f32,
    pub lower_target_yaw_rad: f32,
    pub pelvis_yaw_rad: f32,
    pub counter_yaw_applied_rad: f32,
    pub remaining_counter_error_rad: f32,
    pub clamped: bool,
    pub applied: bool,
}

// ---------------------------------------------------------------------------
// SlopeWarper
// ---------------------------------------------------------------------------

/// Terrain-slope alignment: smoothly tilts the pelvis/root pitch and roll
/// toward the surface normal, compensates leg heights to the slope plane and
/// adds a small knee/hip compression so legs stay bent and reachable.
#[derive(Clone, Debug)]
pub struct SlopeWarper {
    pub enabled: bool,
    pub max_slope_rad: f32,
    pub smoothing_lambda: f32,
    pub compression_m_per_rad: f32,
    pub max_pelvis_drop_m: f32,
    pub current_tilt: Quat,
}

impl Default for SlopeWarper {
    fn default() -> Self {
        Self {
            enabled: true,
            max_slope_rad: 0.65,
            smoothing_lambda: 12.0,
            compression_m_per_rad: 0.12,
            max_pelvis_drop_m: 0.4,
            current_tilt: Quat::IDENTITY,
        }
    }
}

impl SlopeWarper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.current_tilt = Quat::IDENTITY;
    }

    pub fn apply(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        terrain_normal_local: Vec3,
        dt: f32,
    ) -> SlopeWarpReport {
        let dt = finite_or(dt, 0.0).clamp(0.0, 0.1);
        let mut report = SlopeWarpReport::default();
        let normal = if terrain_normal_local.is_finite() && terrain_normal_local.length_squared() > 1e-8 {
            let n = terrain_normal_local.normalize();
            if n.y > 0.05 {
                n
            } else {
                Vec3::Y
            }
        } else {
            Vec3::Y
        };
        let max_slope = finite_or(self.max_slope_rad, 0.65).abs().clamp(0.0, 1.4);
        let raw_tilt = Quat::from_rotation_arc(Vec3::Y, normal);
        let raw_rv = quat_to_rotvec(raw_tilt);
        let raw_angle = raw_rv.length();
        let tilt_rv = if raw_angle > max_slope && raw_angle > 1e-6 {
            raw_rv * (max_slope / raw_angle)
        } else {
            raw_rv
        };
        let target_tilt = quat_from_rotvec(tilt_rv);
        let lambda = finite_or(self.smoothing_lambda, 12.0).max(0.0);
        let alpha = if dt > 0.0 { 1.0 - (-lambda * dt).exp() } else { 0.0 };
        let alpha = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 };
        if !self.current_tilt.is_finite() || self.current_tilt.length_squared() < 1e-8 {
            self.current_tilt = Quat::IDENTITY;
        }
        self.current_tilt = slerp(self.current_tilt, target_tilt, alpha);
        let tilt_angle = quat_to_rotvec(self.current_tilt).length();
        report.tilt_angle_rad = tilt_angle;
        report.clamped = raw_angle > max_slope + 1e-4;
        if !self.enabled || tilt_angle < 1e-4 || pose.locals.is_empty() || skeleton.joints.is_empty() {
            return report;
        }
        let pelvis = find_pelvis(skeleton);
        if pelvis >= pose.locals.len() || pelvis >= skeleton.joints.len() {
            return report;
        }
        let globals0 = fk_globals(skeleton, &pose.locals);
        let chains = resolve_foot_chains(skeleton);
        let slope_plane_y = |x: f32, z: f32| -> f32 {
            let ny = normal.y.max(0.05);
            -(normal.x * x + normal.z * z) / ny
        };
        let mut targets: Vec<(usize, Vec3, Vec3)> = Vec::with_capacity(chains.len());
        for (ci, chain) in chains.iter().enumerate() {
            if chain.tip >= globals0.len() || chain.root >= globals0.len() || chain.mid >= globals0.len() {
                continue;
            }
            let foot0 = globals0[chain.tip].w_axis.truncate();
            let target = Vec3::new(foot0.x, slope_plane_y(foot0.x, foot0.z) + chain.rest_height, foot0.z);
            let hip = globals0[chain.root].w_axis.truncate();
            targets.push((ci, target, hip));
        }
        // Apply body tilt at the pelvis.
        pose.locals[pelvis].rot = (self.current_tilt * pose.locals[pelvis].rot).normalize();
        // Knee/hip compression grows with slope, then additional drop if any
        // leg target is still out of reach.
        let mut drop = tilt_angle * finite_or(self.compression_m_per_rad, 0.12).max(0.0);
        for &(ci, target, hip) in &targets {
            let chain = &chains[ci];
            let (l1, l2) = leg_lengths(skeleton, chain);
            drop = drop.max(leg_overreach(hip, target, l1, l2) + tilt_angle * finite_or(self.compression_m_per_rad, 0.12).max(0.0));
        }
        let drop = drop.clamp(0.0, finite_or(self.max_pelvis_drop_m, 0.4).max(0.0));
        if drop > 1e-5 {
            drop_pelvis_local(pose, skeleton, pelvis, &globals0, drop);
            report.pelvis_drop_m = drop;
        }
        let mut max_err = 0.0f32;
        for (ci, target, _) in targets {
            let chain = &chains[ci];
            let mid0 = globals0[chain.mid].w_axis.truncate();
            let pole = mid0 + (mid0 - target) * 0.05;
            let res = solve_two_bone_ik(pose, skeleton, chain.root, chain.mid, chain.tip, target, pole);
            if res.tip_error.is_finite() {
                max_err = max_err.max(res.tip_error);
            }
        }
        report.max_ik_error = max_err;
        report.applied = true;
        pose.flags |= POSE_FLAG_POSE_WARPED;
        report
    }
}

/// Result of one [`SlopeWarper::apply`] call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SlopeWarpReport {
    pub tilt_angle_rad: f32,
    pub pelvis_drop_m: f32,
    pub max_ik_error: f32,
    pub clamped: bool,
    pub applied: bool,
}

// ---------------------------------------------------------------------------
// MotionWarper
// ---------------------------------------------------------------------------

/// World-space target for [`MotionWarper`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionWarpTarget {
    /// World position of the target (enemy/root/landing point).
    pub world_pos: Vec3,
    /// World-space horizontal direction the character should face.
    pub desired_facing: Vec3,
    /// Distance to stop in front of `world_pos` along the facing direction.
    pub stand_off_distance: f32,
    /// Clip-time start of the translation warp window.
    pub warp_start_s: f32,
    /// Clip-time end of the translation warp window.
    pub warp_end_s: f32,
    /// Clip time after which yaw is strictly frozen.
    pub lock_rot_s: f32,
}

impl MotionWarpTarget {
    pub fn new(
        world_pos: Vec3,
        desired_facing: Vec3,
        stand_off_distance: f32,
        warp_window: [f32; 2],
        lock_rot_s: f32,
    ) -> Self {
        let start = warp_window[0].min(warp_window[1]);
        let end = warp_window[0].max(warp_window[1]);
        Self {
            world_pos,
            desired_facing,
            stand_off_distance,
            warp_start_s: start,
            warp_end_s: end,
            lock_rot_s,
        }
    }

    /// Character root position at the end of the warp window.
    pub fn endpoint_world_pos(&self) -> Vec3 {
        let face = sanitize_dir_horizontal(self.desired_facing);
        let face = if face.length_squared() > 0.5 { face } else { Vec3::NEG_Z };
        let stand = finite_or(self.stand_off_distance, 0.0);
        self.world_pos - face * stand
    }

    pub fn target_yaw_rad(&self) -> f32 {
        facing_yaw_rad(sanitize_dir_horizontal(self.desired_facing)).unwrap_or(0.0)
    }
}

/// Result of one [`MotionWarper::apply`] call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionWarpReport {
    /// Character-local delta matching the root transform integration.
    pub warped_delta: Transform,
    pub warp_weight: f32,
    pub yaw_delta_rad: f32,
    pub locked: bool,
    pub target_error_m: f32,
    pub applied: bool,
}

impl Default for MotionWarpReport {
    fn default() -> Self {
        Self {
            warped_delta: Transform::IDENTITY,
            warp_weight: 0.0,
            yaw_delta_rad: 0.0,
            locked: false,
            target_error_m: 0.0,
            applied: false,
        }
    }
}

#[derive(Clone, Debug)]
struct WarpSession {
    clip_name: String,
    target: MotionWarpTarget,
    start_yaw: f32,
    target_yaw: f32,
    target_rot: Quat,
    window_start_pos: Option<Vec3>,
    correction_world: Vec3,
    lock_reached: bool,
    last_time_s: f32,
}

/// Target-aligned root-motion warp for melee attacks, gap-closers and boss
/// pounces. Root translation is smoothly corrected across the warp window so
/// the character lands exactly at the target's stand-off endpoint; rotation
/// warps toward the target facing and then locks strictly at `lock_rot_s`.
#[derive(Clone, Debug)]
pub struct MotionWarper {
    pub enabled: bool,
    pub warp_translation: bool,
    pub warp_rotation: bool,
    session: Option<WarpSession>,
}

impl Default for MotionWarper {
    fn default() -> Self {
        Self {
            enabled: true,
            warp_translation: true,
            warp_rotation: true,
            session: None,
        }
    }
}

impl MotionWarper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.session = None;
    }

    fn raw_apply(clip: &Clip, prev_t: f32, t: f32, root: &mut Transform) -> Transform {
        let delta = clip.root_motion.sample_delta(prev_t, t, clip.looping);
        let world = root.rot * delta.pos;
        root.pos += world;
        root.rot = (delta.rot * root.rot).normalize();
        delta
    }

    fn rotation_at(session: &WarpSession, lock_rot_s: f32, t: f32, fallback: Quat) -> Quat {
        if session.lock_reached {
            return fallback;
        }
        let lock = finite_or(lock_rot_s, 0.0).max(0.0);
        let s = if lock <= 1e-6 {
            1.0
        } else {
            smootherstep01(t / lock)
        };
        let yaw = session.start_yaw + wrap_pi(session.target_yaw - session.start_yaw) * s;
        Quat::from_rotation_y(yaw)
    }

    /// Warp one frame of root motion and integrate it into `root_world`.
    ///
    /// `prev_time_s` / `time_s` are clip times before and after the frame.
    /// When `target` is `None` the clip's raw root motion is applied unchanged.
    pub fn apply(
        &mut self,
        clip: &Clip,
        prev_time_s: f32,
        time_s: f32,
        root_world: &mut Transform,
        target: Option<&MotionWarpTarget>,
    ) -> MotionWarpReport {
        let mut prev_t = finite_or(prev_time_s, 0.0).max(0.0);
        let t = finite_or(time_s, prev_t).max(0.0);
        if t < prev_t {
            // A looping clip wrapped back to the start; treat as fresh frame.
            prev_t = t;
        }
        if !self.enabled {
            self.session = None;
            let delta = Self::raw_apply(clip, prev_t, t, root_world);
            return MotionWarpReport { warped_delta: delta, ..Default::default() };
        }
        let valid_target = target.and_then(|tg| {
            if !tg.world_pos.is_finite() || !tg.desired_facing.is_finite() {
                return None;
            }
            let face = sanitize_dir_horizontal(tg.desired_facing);
            if face.length_squared() < 0.5 {
                return None;
            }
            let mut tg2 = *tg;
            tg2.desired_facing = face;
            if !tg2.warp_start_s.is_finite() || !tg2.warp_end_s.is_finite() || !tg2.lock_rot_s.is_finite() || !tg2.stand_off_distance.is_finite() {
                return None;
            }
            tg2.warp_start_s = tg2.warp_start_s.max(0.0);
            tg2.warp_end_s = tg2.warp_end_s.max(tg2.warp_start_s);
            tg2.lock_rot_s = tg2.lock_rot_s.max(0.0);
            Some(tg2)
        });
        let Some(target) = valid_target else {
            self.session = None;
            let delta = Self::raw_apply(clip, prev_t, t, root_world);
            return MotionWarpReport { warped_delta: delta, ..Default::default() };
        };
        // Detect a new warp session: first call or clip time restarting
        // (looping/retriggered attack). Once a session is active its captured
        // target stays authoritative so a dodging target cannot re-aim the
        // heading after `lock_rot_s`.
        let need_new = match &self.session {
            None => true,
            Some(s) => t + 1e-4 < s.last_time_s || s.clip_name != clip.name,
        };
        if need_new {
            let start_yaw = yaw_of_quat(root_world.rot);
            let target_yaw = target.target_yaw_rad();
            let target_rot = Quat::from_rotation_y(target_yaw);
            self.session = Some(WarpSession {
                clip_name: clip.name.clone(),
                target,
                start_yaw,
                target_yaw,
                target_rot,
                window_start_pos: None,
                correction_world: Vec3::ZERO,
                lock_reached: false,
                last_time_s: prev_t,
            });
        }
        let start_root_pos = root_world.pos;
        let start_root_rot = root_world.rot;
        let target = {
            let s = self.session.as_ref().expect("session initialized");
            s.target
        };
        let lock_rot_s = finite_or(target.lock_rot_s, 0.0).max(0.0);
        let warp_start = finite_or(target.warp_start_s, 0.0).max(0.0);
        let warp_end = finite_or(target.warp_end_s, warp_start).max(warp_start);
        let desired_end = target.endpoint_world_pos();
        let window_dur = (warp_end - warp_start).max(1e-5);

        // Rotation warp: smoothly reach target facing before lock, then freeze
        // (no further rotation delta is applied after lock_rot_s).
        let session_snapshot = self.session.as_ref().expect("session initialized").clone();
        let mut yaw_delta = 0.0f32;
        if self.warp_rotation {
            if !session_snapshot.lock_reached {
                let s = if lock_rot_s <= 1e-6 {
                    1.0
                } else {
                    smootherstep01(t / lock_rot_s)
                };
                let yaw = session_snapshot.start_yaw + wrap_pi(session_snapshot.target_yaw - session_snapshot.start_yaw) * s;
                let new_rot = Quat::from_rotation_y(yaw);
                yaw_delta = wrap_pi(yaw - yaw_of_quat(root_world.rot));
                root_world.rot = new_rot;
                if t >= lock_rot_s - 1e-5 || lock_rot_s <= 1e-6 {
                    let sess = self.session.as_mut().expect("session");
                    sess.lock_reached = true;
                    root_world.rot = Quat::from_rotation_y(sess.target_yaw);
                }
            }
        } else {
            // Rotation warp disabled: apply the clip's raw rotation delta.
            let raw_delta = clip.root_motion.sample_delta(prev_t, t, clip.looping);
            let new_rot = (raw_delta.rot * root_world.rot).normalize();
            yaw_delta = wrap_pi(yaw_of_quat(new_rot) - yaw_of_quat(root_world.rot));
            root_world.rot = new_rot;
        }

        // Translation: split [prev_t, t] at the warp-window boundaries so the
        // raw portions and warped portion compose exactly even on partial frames.
        if self.warp_translation {
            let mut sorted: Vec<f32> = vec![prev_t, t];
            if warp_start > prev_t + 1e-7 && warp_start < t - 1e-7 {
                sorted.push(warp_start);
            }
            if warp_end > prev_t + 1e-7 && warp_end < t - 1e-7 {
                sorted.push(warp_end);
            }
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            sorted.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
            let mut cur = prev_t.min(t);
            for &b in &sorted {
                if b <= cur + 1e-8 {
                    continue;
                }
                let a = cur;
                let b = if b > t { t } else { b };
                if b <= a + 1e-8 {
                    continue;
                }
                if b <= warp_start + 1e-6 {
                    // Before the warp window: raw root translation.
                    let raw = clip.root_motion.sample_delta(a, b, clip.looping).pos;
                    let rot = if self.warp_rotation {
                        Self::rotation_at(&session_snapshot, lock_rot_s, a, root_world.rot)
                    } else {
                        start_root_rot
                    };
                    let d = rot * raw;
                    if d.is_finite() {
                        root_world.pos += d;
                    }
                } else if a >= warp_end - 1e-6 {
                    // After the window: raw continuation in the current heading.
                    let raw = clip.root_motion.sample_delta(a, b, clip.looping).pos;
                    let d = root_world.rot * raw;
                    if d.is_finite() {
                        root_world.pos += d;
                    }
                } else {
                    // Inside [warp_start, warp_end].
                    if a <= warp_start + 1e-6 {
                        let sess = self.session.as_mut().expect("session");
                        if sess.window_start_pos.is_none() {
                            sess.window_start_pos = Some(root_world.pos);
                            let p_total = clip.root_motion.sample_delta(warp_start, warp_end, clip.looping).pos;
                            let raw_end = root_world.pos + sess.target_rot * p_total;
                            let mut c = desired_end - raw_end;
                            if !c.is_finite() {
                                c = Vec3::ZERO;
                            }
                            sess.correction_world = c;
                        }
                    }
                    let (correction, target_rot) = {
                        let sess = self.session.as_ref().expect("session");
                        (sess.correction_world, sess.target_rot)
                    };
                    let ca = a.clamp(warp_start, warp_end);
                    let cb = b.clamp(warp_start, warp_end);
                    let pa = clip.root_motion.sample_delta(warp_start, ca, clip.looping).pos;
                    let pb = clip.root_motion.sample_delta(warp_start, cb, clip.looping).pos;
                    let raw_world = target_rot * (pb - pa);
                    let wa = smootherstep01((ca - warp_start) / window_dur);
                    let wb = smootherstep01((cb - warp_start) / window_dur);
                    let d = raw_world + correction * (wb - wa);
                    if d.is_finite() {
                        root_world.pos += d;
                    }
                }
                cur = b;
            }
        } else {
            let raw = clip.root_motion.sample_delta(prev_t, t, clip.looping).pos;
            let d = root_world.rot * raw;
            if d.is_finite() {
                root_world.pos += d;
            }
        }
        // Guarantee exact landing even if floating-point times stopped a
        // hair short of `warp_end` on the final frame.
        if self.warp_translation && t >= warp_end - 1e-6 && prev_t <= warp_end + 1e-6 {
            let sess = self.session.as_mut().expect("session");
            if sess.window_start_pos.is_some() {
                // Account for any raw continuation that belongs after warp_end.
                let tail = if t > warp_end {
                    let raw = clip.root_motion.sample_delta(warp_end, t, clip.looping).pos;
                    root_world.rot * raw
                } else {
                    Vec3::ZERO
                };
                root_world.pos = desired_end + tail;
            }
        }
        // Update session bookkeeping.
        let warp_weight = if t <= warp_start {
            0.0
        } else if t >= warp_end {
            1.0
        } else {
            smootherstep01((t - warp_start) / window_dur)
        };
        let locked = lock_rot_s <= 1e-6 || t >= lock_rot_s - 1e-6;
        let target_error_m = if t >= warp_end - 1e-6 && t <= warp_end + 1e-6 {
            root_world.pos.distance(desired_end)
        } else {
            0.0
        };
        let world_translation_delta = root_world.pos - start_root_pos;
        let local_translation_delta = start_root_rot.conjugate() * world_translation_delta;
        let rot_delta = (root_world.rot * start_root_rot.conjugate()).normalize();
        let warped_delta = Transform {
            pos: if local_translation_delta.is_finite() { local_translation_delta } else { Vec3::ZERO },
            rot: if rot_delta.is_finite() && rot_delta.length_squared() > 1e-12 { rot_delta } else { Quat::IDENTITY },
            scale: Vec3::ONE,
        };
        {
            let sess = self.session.as_mut().expect("session");
            sess.last_time_s = t;
        }
        MotionWarpReport {
            warped_delta,
            warp_weight,
            yaw_delta_rad: yaw_delta,
            locked,
            target_error_m,
            applied: true,
        }
    }
}
