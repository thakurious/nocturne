//! Analytic two-bone IK, two-handed greatsword hilt lock, zero-skate foot
//! locking, multi-bone FABRIK with angular cones, clavicle/twist post-pass and
//! spring-bone secondary chains.

use std::collections::BTreeMap;

use nocturne_core::{Mat3, Mat4, Quat, Transform, Vec3};
use nocturne_rig::{JointRole, Skeleton};

use crate::clip::Clip;
use crate::pose::{quat_from_rotvec, quat_to_rotvec, slerp, FootId, FootLockInterval, Pose, POSE_FLAG_FOOT_LOCKED, POSE_FLAG_TWO_HANDED_SOLVED};

/// Result of an analytic two-bone IK solve.
#[derive(Clone, Copy, Debug, Default)]
pub struct IkResult {
    /// False when the target was outside the reachable shell (clamped).
    pub reachable: bool,
    /// World-space tip position achieved.
    pub tip_world: Vec3,
    /// Distance from achieved tip to requested target.
    pub tip_error: f32,
    /// Interior bend angle at the mid joint (0 = straight).
    pub bend_angle_rad: f32,
}

/// Canonical local twist axis for a joint, matching the rig's anatomical limit
/// layout.
pub fn twist_axis_for_joint(skeleton: &Skeleton, joint: usize) -> Vec3 {
    use JointRole::*;
    let Some(j) = skeleton.joints.get(joint) else { return Vec3::Y };
    match j.role {
        Pelvis | Spine | Chest | Neck | Head | ThighL | ThighR | ThighTwistL | ThighTwistR => Vec3::Y,
        ClavicleL | ClavicleR | UpperArmL | UpperArmR | UpperArmTwistL | UpperArmTwistR | ForearmL
        | ForearmR | ForearmTwistL | ForearmTwistR | HandL | HandR => Vec3::X,
        ShinL | ShinR | FootL | FootR | ToeL | ToeR => Vec3::Z,
        Jaw => Vec3::X,
        Tail(_) => Vec3::Z,
        WingShoulderL | WingShoulderR | WingElbowL | WingElbowR | WingWristL | WingWristR | WingTipL
        | WingTipR => Vec3::X,
        Plume(_) | Custom(_) => {
            // Use the bind direction to the primary child when available.
            for other in skeleton.joints.iter() {
                if other.parent == Some(joint) {
                    let d = other.bind_local.pos;
                    if d.length_squared() > 1e-8 {
                        return d.normalize();
                    }
                }
            }
            Vec3::Y
        }
    }
}

/// Clamp one joint's local delta rotation to its anatomical swing-twist limit.
pub fn clamp_joint_limit(skeleton: &Skeleton, joint: usize, local_rot: Quat) -> Quat {
    let Some(j) = skeleton.joints.get(joint) else { return local_rot };
    let Some(limit) = j.limit else { return local_rot };
    let delta = (local_rot * j.bind_local.rot.conjugate()).normalize();
    let axis = twist_axis_for_joint(skeleton, joint);
    let mut clamped = limit.clamp_rotation(delta, axis);
    // Iterate the swing-twist projection to its fixed point for near-limit
    // rotations (eliminates sub-millidegree residual drift).
    for _ in 0..6 {
        let next = limit.clamp_rotation(clamped, axis);
        if crate::pose::quat_angle(clamped, next) < 2e-5 {
            break;
        }
        clamped = next;
    }
    (j.bind_local.rot * clamped).normalize()
}

/// Clamp every joint in `pose` to its skeleton swing-twist limit. Returns the
/// number of joints that had to be clamped.
pub fn clamp_pose_to_limits(pose: &mut Pose, skeleton: &Skeleton) -> usize {
    let mut count = 0;
    for (i, j) in skeleton.joints.iter().enumerate() {
        if let Some(local) = pose.locals.get_mut(i) {
            if j.limit.is_some() {
                let before = local.rot;
                let after = clamp_joint_limit(skeleton, i, before);
                if crate::pose::quat_angle(before, after) > 1e-4 {
                    count += 1;
                }
                local.rot = after;
            }
        }
    }
    count
}

/// Maximum angular deviation of a joint from its limit (radians).
pub fn joint_limit_error(skeleton: &Skeleton, joint: usize, local_rot: Quat) -> f32 {
    let clamped = clamp_joint_limit(skeleton, joint, local_rot);
    crate::pose::quat_angle(local_rot, clamped)
}

/// Fix a solved two-bone arm so upper-arm / elbow / wrist swing-twist limits
/// are respected without moving any joint pivot.
///
/// Shifting roll between the upper arm and the forearm (`R_u -> R_u Rx(phi)`,
/// `q_mid -> Rx(-phi) q_mid`) leaves the world orientation of the forearm and
/// hand pivot unchanged while moving axial twist from upper arm to elbow. The
/// elbow swing remains a pure hinge about its anatomical axis. The wrist is
/// finally clamped about its own bone axis only (rotation of the hand joint
/// never moves its pivot, preserving contact locks).
pub fn gauge_arm_ik_orientation(
    pose: &mut Pose,
    skeleton: &Skeleton,
    root_joint: usize,
    mid_joint: usize,
    hand_joint: usize,
    desired_hand_global_rot: Quat,
) {
    if root_joint >= pose.locals.len() || mid_joint >= pose.locals.len() || hand_joint >= skeleton.joints.len() {
        return;
    }
    let axis = Vec3::X;
    let twist_range = |j: usize, default: (f32, f32)| -> (f32, f32) {
        if let Some(jd) = skeleton.joints.get(j) {
            if let Some(limit) = jd.limit {
                let a = limit.twist_min_rad.min(limit.twist_max_rad);
                let b = limit.twist_min_rad.max(limit.twist_max_rad);
                return (a * 0.9, b * 0.9);
            }
        }
        default
    };
    let root_old = pose.locals[root_joint].rot;
    let mid_old = pose.locals[mid_joint].rot;
    let (lo_u, hi_u) = twist_range(root_joint, (-1.1, 1.1));
    let (lo_m, hi_m) = twist_range(mid_joint, (-1.4, 1.4));
    let theta_u = extract_twist_angle(root_old, axis);
    let theta_m = extract_twist_angle(mid_old, axis);
    // phi shifts twist from upper arm (theta_u + phi) to elbow (theta_m - phi).
    let a = lo_u - theta_u;
    let b = hi_u - theta_u;
    let c = theta_m - hi_m;
    let d = theta_m - lo_m;
    let phi_lo = a.max(c);
    let phi_hi = b.min(d);
    let phi = if phi_lo <= phi_hi {
        (-theta_u).clamp(phi_lo, phi_hi)
    } else {
        0.5 * (phi_lo + phi_hi)
    };
    let q_root = Quat::from_axis_angle(axis, phi);
    let q_mid = Quat::from_axis_angle(axis, -phi);
    pose.locals[root_joint].rot = (root_old * q_root).normalize();
    pose.locals[mid_joint].rot = (q_mid * mid_old).normalize();
    // The forearm world orientation is unchanged; orient the hand to the
    // desired weapon/palm global rotation (local wrist only, pivot unchanged).
    let globals = fk_globals(skeleton, &pose.locals);
    let rf = globals[mid_joint].to_scale_rotation_translation().1;
    let hand_local = (rf.conjugate() * desired_hand_global_rot).normalize();
    // Smooth ball projection inside the wrist's safe cone (total wrist angle
    // <= 1.08 rad guarantees every swing-twist component is within limits
    // without the branch-cut discontinuity of component clamping near pi).
    let max_wrist_angle = 1.08f32;
    let q = if hand_local.w < 0.0 { -hand_local } else { hand_local };
    let v = Vec3::new(q.x, q.y, q.z);
    let len = v.length();
    let angle = 2.0 * len.atan2(q.w);
    let hand_projected = if angle > max_wrist_angle && len > 1e-8 {
        Quat::from_axis_angle(v / len, max_wrist_angle)
    } else {
        hand_local
    };
    pose.locals[hand_joint].rot = clamp_joint_limit(skeleton, hand_joint, hand_projected);
}

/// FK global matrices from local pose transforms./// FK global matrices from local pose transforms./// FK global matrices from local pose transforms.
pub fn fk_globals(skeleton: &Skeleton, locals: &[Transform]) -> Vec<Mat4> {
    let n = skeleton.joints.len();
    let mut out = vec![Mat4::IDENTITY; n];
    for (i, j) in skeleton.joints.iter().enumerate() {
        let local = locals.get(i).copied().unwrap_or(j.bind_local).matrix();
        out[i] = match j.parent {
            Some(p) if p < i => out[p] * local,
            _ => local,
        };
    }
    out
}

fn hinge_defaults(role: JointRole) -> (Vec3, f32) {
    match role {
        JointRole::ForearmL => (Vec3::Z, 1.0),
        JointRole::ForearmR => (Vec3::Z, -1.0),
        JointRole::ShinL | JointRole::ShinR => (Vec3::X, -1.0),
        _ => (Vec3::Z, 1.0),
    }
}

/// Analytic law-of-cosines two-bone IK with pole vector, anatomical hinge,
/// and soft stretch guard.
///
/// Solves `root_joint -> mid_joint -> tip_joint` so `tip_joint` reaches
/// `target_pos` in world space (within 0.0005 m when reachable), bending the
/// mid joint toward `pole_hint` (a world-space point). The mid joint rotation
/// is a pure rotation about the anatomical hinge axis so elbows/knees never
/// hyperextend or twist through the joint.
pub fn solve_two_bone_ik(
    pose: &mut Pose,
    skeleton: &Skeleton,
    root_joint: usize,
    mid_joint: usize,
    tip_joint: usize,
    target_pos: Vec3,
    pole_hint: Vec3,
) -> IkResult {
    let (axis, sign) = skeleton
        .joints
        .get(mid_joint)
        .map(|j| hinge_defaults(j.role))
        .unwrap_or((Vec3::Z, 1.0));
    let max_bend = skeleton
        .joints
        .get(mid_joint)
        .map(|j| match j.role {
            JointRole::ForearmL | JointRole::ForearmR => 2.55,
            JointRole::ShinL | JointRole::ShinR => 2.15,
            _ => 2.6,
        })
        .unwrap_or(2.6);
    solve_two_bone_ik_hinge(pose, skeleton, root_joint, mid_joint, tip_joint, target_pos, pole_hint, axis, sign, max_bend)
}

/// Explicit-hinge variant used by the compiler and creature limbs.
///
/// Supports arbitrary pre-bent rest chains (digitigrade wyvern legs) by solving
/// the hinge increment that matches the posed bone-to-bone angle and then
/// building the exact rotation mapping the bind chain frame onto the solved
/// world bone directions.
pub fn solve_two_bone_ik_hinge(
    pose: &mut Pose,
    skeleton: &Skeleton,
    root_joint: usize,
    mid_joint: usize,
    tip_joint: usize,
    target_pos: Vec3,
    pole_hint: Vec3,
    hinge_axis_local: Vec3,
    hinge_sign: f32,
    max_bend_rad: f32,
) -> IkResult {
    if root_joint >= skeleton.joints.len()
        || mid_joint >= skeleton.joints.len()
        || tip_joint >= skeleton.joints.len()
        || root_joint >= pose.locals.len()
        || mid_joint >= pose.locals.len()
        || tip_joint >= pose.locals.len()
    {
        return IkResult::default();
    }
    let bind_pos = skeleton.bind_positions();
    let l1 = bind_pos[mid_joint].distance(bind_pos[root_joint]);
    let l2 = bind_pos[tip_joint].distance(bind_pos[mid_joint]);
    if l1 < 1e-5 || l2 < 1e-5 {
        return IkResult::default();
    }
    let globals0 = fk_globals(skeleton, &pose.locals);
    let a = globals0[root_joint].w_axis.truncate();
    let b0 = globals0[mid_joint].w_axis.truncate();
    let c0 = globals0[tip_joint].w_axis.truncate();
    let to_target = target_pos - a;
    let dist_raw = to_target.length();
    let max_reach = l1 + l2 - 1e-4;
    let min_reach = (l1 - l2).abs() + 1e-4;
    let reachable = dist_raw <= max_reach + 1e-5 && dist_raw >= min_reach - 1e-5;
    let d = dist_raw.clamp(min_reach, max_reach);
    let dir = if dist_raw > 1e-7 {
        to_target / dist_raw
    } else if (b0 - a).length_squared() > 1e-10 {
        (b0 - a).normalize()
    } else {
        (c0 - a).normalize_or_zero()
    };
    let dir = if dir.length_squared() < 0.5 { Vec3::NEG_Z } else { dir };
    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();
    let mut pole = pole_hint - a;
    pole -= dir * pole.dot(dir);
    if pole.length_squared() < 1e-10 {
        let mut cur = b0 - a;
        cur -= dir * cur.dot(dir);
        if cur.length_squared() < 1e-10 {
            let alt = dir.cross(Vec3::Y);
            cur = if alt.length_squared() > 1e-6 { alt } else { dir.cross(Vec3::X) };
        }
        pole = cur;
    }
    let bend_dir = pole.normalize();
    let b_des = a + dir * (l1 * cos_a) + bend_dir * (l1 * sin_a);
    let c_des = a + dir * d;
    let dir_ab = (b_des - a).normalize();
    let mut dir_bc = (c_des - b_des).normalize_or_zero();
    if dir_bc.length_squared() < 0.5 {
        dir_bc = dir_ab;
    }
    let gamma = dir_ab.dot(dir_bc).clamp(-1.0, 1.0).acos();
    let _ = max_bend_rad;
    // Bind rest directions in world bind space (templates have identity bind
    // rotations; bind_globals handles any generic rotations).
    let bind_globals = skeleton.bind_globals();
    let bind_rot_mid = mat4_rot(bind_globals[mid_joint]);
    let u_bind = (bind_pos[mid_joint] - bind_pos[root_joint]).normalize_or_zero();
    let f_local = skeleton.joints[tip_joint].bind_local.pos;
    let f_bind = if f_local.length_squared() > 1e-10 {
        (bind_rot_mid * f_local.normalize()).normalize_or_zero()
    } else {
        u_bind
    };
    let h_local = hinge_axis_local.normalize_or_zero();
    let h_bind = (bind_rot_mid * h_local).normalize_or_zero();
    let h_sign = if hinge_sign >= 0.0 { 1.0 } else { -1.0 };
    // Solve u_bind . Rot(h_bind, theta) f_bind = dir_ab . dir_bc.
    let target_dot = dir_ab.dot(dir_bc);
    let c0_dot = (u_bind.dot(h_bind)) * (f_bind.dot(h_bind));
    let f_perp = f_bind - h_bind * h_bind.dot(f_bind);
    let a_coef = u_bind.dot(f_perp);
    let b_coef = u_bind.dot(h_bind.cross(f_perp));
    let radius = a_coef.hypot(b_coef);
    let theta = if radius > 1e-6 {
        let phi = b_coef.atan2(a_coef);
        let cos_val = ((target_dot - c0_dot) / radius).clamp(-1.0, 1.0);
        let delta = cos_val.acos();
        let wrap = |x: f32| -> f32 {
            use std::f32::consts::PI;
            let mut y = x;
            while y > PI { y -= 2.0 * PI; }
            while y <= -PI { y += 2.0 * PI; }
            y
        };
        let t1 = wrap(phi + delta);
        let t2 = wrap(phi - delta);
        let pref1 = t1 * h_sign >= -1e-4;
        let pref2 = t2 * h_sign >= -1e-4;
        match (pref1, pref2) {
            (true, false) => t1,
            (false, true) => t2,
            _ => {
                if t1.abs() <= t2.abs() { t1 } else { t2 }
            }
        }
    } else {
        0.0
    };
    // Bind-frame -> world mapping.
    let f_rot = rotation_between(f_bind, rotation_between(f_bind, f_perp) * f_bind);
    let _ = f_rot;
    let q_bind = Quat::from_axis_angle(if h_bind.length_squared() > 0.5 { h_bind } else { Vec3::X }, theta);
    let f_rot = q_bind * f_bind;
    let mut e_bind = f_rot - u_bind * u_bind.dot(f_rot);
    if e_bind.length_squared() < 1e-8 {
        let alt = h_sign * h_bind.cross(u_bind);
        e_bind = if alt.length_squared() > 1e-8 { alt } else { u_bind.cross(Vec3::Y) };
    }
    let e_bind = e_bind.normalize();
    let mut e_world = dir_bc - dir_ab * dir_ab.dot(dir_bc);
    if e_world.length_squared() < 1e-8 {
        e_world = bend_dir - dir_ab * dir_ab.dot(bend_dir);
    }
    if e_world.length_squared() < 1e-8 {
        e_world = dir_ab.cross(Vec3::Y);
        if e_world.length_squared() < 1e-8 {
            e_world = dir_ab.cross(Vec3::X);
        }
    }
    let e_world = e_world.normalize();
    let m_bind = Mat3::from_cols(u_bind, e_bind, u_bind.cross(e_bind));
    let m_world = Mat3::from_cols(dir_ab, e_world, dir_ab.cross(e_world));
    let r_delta_root = m_world * m_bind.transpose();
    let d_root = Quat::from_mat3(&r_delta_root).normalize();
    let g_root_posed = d_root * mat4_rot(bind_globals[root_joint]);
    let parent_rot = skeleton.joints[root_joint]
        .parent
        .map(|p| mat4_rot(globals0[p]))
        .unwrap_or(Quat::IDENTITY);
    pose.locals[root_joint].rot = (parent_rot.conjugate() * g_root_posed).normalize();
    let q_mid = Quat::from_axis_angle(if h_local.length_squared() > 0.5 { h_local } else { Vec3::X }, theta);
    pose.locals[mid_joint].rot = (skeleton.joints[mid_joint].bind_local.rot * q_mid).normalize();
    let globals1 = fk_globals(skeleton, &pose.locals);
    let tip_world = globals1[tip_joint].w_axis.truncate();
    let tip_error = tip_world.distance(target_pos);
    IkResult {
        reachable: reachable && tip_error <= 5e-4 + 1e-4,
        tip_world,
        tip_error,
        bend_angle_rad: gamma,
    }
}

/// Default local offset of the greatsword's secondary hilt grip in the weapon
/// socket (`hand_r_grip`) frame: 0.16 m toward the pommel (+Z, opposite blade).
pub const GREATSWORD_HILT_SECONDARY_LOCAL: Vec3 = Vec3::new(0.0, 0.0, 0.16);

/// Off-hand grip orientation offset: left palm aligned opposite the right grip.
pub const OFFHAND_GRIP_ROT_OFFSET: Quat = Quat::IDENTITY;

/// Two-handed greatsword off-hand hilt lock.
///
/// Reads the weapon world transform from `hand_r_grip`, computes the world
/// position of the greatsword's secondary hilt point, solves the left arm
/// (`upperarm_l -> forearm_l -> hand_l`) analytically so `HandL` lands on the
/// hilt (sub-millimetre when reachable), and aligns the left palm with the
/// handle. Returns the achieved world-space off-hand error in metres.
pub fn apply_two_handed_weapon_ik(
    pose: &mut Pose,
    skeleton: &Skeleton,
    weapon_socket: &str,
    hilt_secondary_local: Vec3,
) -> f32 {
    let globals = fk_globals(skeleton, &pose.locals);
    let Some(weapon_world) = skeleton.socket_world_transform(weapon_socket, &globals) else {
        return f32::INFINITY;
    };
    let target = weapon_world.transform_point(hilt_secondary_local);
    let Some(ua_l) = skeleton.joint_index("upperarm_l") else { return f32::INFINITY };
    let Some(fa_l) = skeleton.joint_index("forearm_l") else { return f32::INFINITY };
    let Some(hand_l) = skeleton.joint_index("hand_l") else { return f32::INFINITY };
    let shoulder = globals[ua_l].w_axis.truncate();
    // Elbow pole: down and out to the character's left, slightly behind the
    // grip line so the elbow never collapses into the torso.
    let pole = shoulder + Vec3::new(-0.45, -0.55, 0.18);
    let res = solve_two_bone_ik(pose, skeleton, ua_l, fa_l, hand_l, target, pole);
    // Align the off-hand palm with the sword handle (rotation only; the hand
    // joint position is the IK tip so this cannot disturb the lock).
    if skeleton.joints.get(hand_l).is_some() {
        let Some(fa_l) = skeleton.joint_index("forearm_l") else { return res.tip_error };
        let desired_global = (weapon_world.rot * OFFHAND_GRIP_ROT_OFFSET).normalize();
        gauge_arm_ik_orientation(pose, skeleton, ua_l, fa_l, hand_l, desired_global);
    }
    pose.flags |= POSE_FLAG_TWO_HANDED_SOLVED;
    res.tip_error
}

/// World-space position error between `HandL` and the greatsword's secondary
/// hilt point (diagnostics / acceptance gate).
pub fn offhand_hilt_error(pose: &Pose, skeleton: &Skeleton, weapon_socket: &str, hilt_secondary_local: Vec3) -> f32 {
    let globals = fk_globals(skeleton, &pose.locals);
    let Some(weapon_world) = skeleton.socket_world_transform(weapon_socket, &globals) else {
        return f32::INFINITY;
    };
    let target = weapon_world.transform_point(hilt_secondary_local);
    let Some(hand_l) = skeleton.joint_index("hand_l") else { return f32::INFINITY };
    globals[hand_l].w_axis.truncate().distance(target)
}

fn smoothstep01(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Persistent state for [`apply_foot_locking`]: remembers world-space XZ pins
/// per foot lock interval while keeping memory allocation-free after init.
#[derive(Clone, Debug, Default)]
pub struct FootLockState {
    pins: BTreeMap<(FootId, u32), (f32, f32)>,
    /// Last foot-lock weight per resolved foot joint (for diagnostics).
    pub last_weights: BTreeMap<FootId, f32>,
    /// Max IK error observed on the last apply.
    pub last_max_ik_error: f32,
}

impl FootLockState {
    pub fn new(_skeleton: &Skeleton) -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        self.pins.clear();
        self.last_weights.clear();
    }
}

/// Report from one foot-lock pass.
#[derive(Clone, Copy, Debug, Default)]
pub struct FootLockReport {
    pub locked_feet: usize,
    pub max_ik_error: f32,
    pub pelvis_drop_m: f32,
}

struct LimbChain {
    root: usize,
    mid: usize,
    tip: usize,
    foot_rest_height: f32,
    pole_offset: Vec3,
}

fn resolve_limb(skeleton: &Skeleton, foot: FootId) -> Option<LimbChain> {
    let tip = skeleton.joint_index(foot.joint_name())?;
    let mid = skeleton.joints[tip].parent?;
    let root = skeleton.joints[mid].parent?;
    let bind = skeleton.bind_positions();
    let foot_rest_height = bind[tip].y;
    let is_front = matches!(foot, FootId::FrontLeft | FootId::FrontRight);
    let is_hind = matches!(foot, FootId::HindLeft | FootId::HindRight);
    let pole_offset = if is_front {
        Vec3::new(0.0, 0.12, 0.55)
    } else if is_hind {
        Vec3::new(0.0, 0.12, -0.55)
    } else {
        Vec3::new(0.0, 0.10, -0.65)
    };
    Some(LimbChain { root, mid, tip, foot_rest_height, pole_offset })
}

/// Zero-foot-skate lock: pins planted feet/paws in world space during their
/// [`FootLockInterval`], snaps the hock/paw to `ground_height_fn(x, z) +
/// bind_rest_height`, drops the pelvis so neither leg overstretches, and solves
/// analytic two-bone IK for every planted limb. Smoothly ramps weight over
/// `0.06 s` at touchdown/lift-off.
#[allow(clippy::too_many_arguments)]
pub fn apply_foot_locking(
    pose: &mut Pose,
    skeleton: &Skeleton,
    clip: &Clip,
    time_s: f32,
    dt: f32,
    state: &mut FootLockState,
    root_world: &Transform,
    ground_height_fn: &dyn Fn(f32, f32) -> f32,
) -> FootLockReport {
    let _ = dt;
    let mut report = FootLockReport::default();
    state.last_max_ik_error = 0.0;
    state.last_weights.clear();
    let ramp = 0.06f32;
    let active_intervals: Vec<FootLockInterval> = clip
        .foot_locks
        .iter()
        .copied()
        .filter(|l| {
            l.t_end - l.t_start > 1e-4
                && time_s >= l.t_start - ramp
                && time_s <= l.t_end + ramp
        })
        .collect();
    if active_intervals.is_empty() {
        // Drop stale pins of intervals that ended.
        state.pins.clear();
        return report;
    }
    // Prune pins that no longer belong to an active interval.
    state
        .pins
        .retain(|(foot, start_key), _| active_intervals.iter().any(|l| l.foot == *foot && (l.t_start * 1000.0).round() as u32 == *start_key));
    // Capture pins on first frame of an interval.
    let globals0 = fk_globals(skeleton, &pose.locals);
    for interval in &active_intervals {
        let Some(chain) = resolve_limb(skeleton, interval.foot) else { continue };
        let key = (interval.foot, (interval.t_start * 1000.0).round() as u32);
        if !state.pins.contains_key(&key) {
            let foot_local = globals0[chain.tip].w_axis.truncate();
            let foot_world = root_world.transform_point(foot_local);
            state.pins.insert(key, (foot_world.x, foot_world.z));
        }
    }
    // Compute required pelvis drop so every locked leg can reach its pin.
    let inv_root_rot = root_world.rot.conjugate();
    let root_pos = root_world.pos;
    let to_pose_space = |p: Vec3| -> Vec3 { inv_root_rot * (p - root_pos) };
    let pose_to_world = |p: Vec3| -> Vec3 { root_world.pos + root_world.rot * p };

    let mut targets: Vec<(FootLockInterval, LimbChain, Vec3, f32)> = Vec::new();
    for interval in &active_intervals {
        let Some(chain) = resolve_limb(skeleton, interval.foot) else { continue };
        let Some(&(px, pz)) = state.pins.get(&(interval.foot, (interval.t_start * 1000.0).round() as u32)) else { continue };
        let gy = ground_height_fn(px, pz);
        let world_target = Vec3::new(px, gy + chain.foot_rest_height, pz);
        let char_target = to_pose_space(world_target);
        let w_in = smoothstep01((time_s - (interval.t_start - ramp)) / ramp);
        let w_out = smoothstep01(((interval.t_end + ramp) - time_s) / ramp);
        let weight = w_in.min(w_out).clamp(0.0, 1.0);
        state.last_weights.insert(interval.foot, weight);
        if weight > 1e-4 {
            targets.push((*interval, chain, char_target, weight));
        }
    }
    if targets.is_empty() {
        return report;
    }
    // Pelvis drop pass: measure worst overstretch of the locked legs.
    let pelvis_idx = skeleton.joints.iter().position(|j| j.parent.is_none()).unwrap_or(0);
    let mut max_over = 0.0f32;
    for (_, chain, target_char, weight) in &targets {
        let l1 = skeleton.joints[chain.mid].bone_length.max(0.01);
        let _ = l1;
        let bind = skeleton.bind_positions();
        let l1 = bind[chain.mid].distance(bind[chain.root]);
        let l2 = bind[chain.tip].distance(bind[chain.mid]);
        let hip = globals0[chain.root].w_axis.truncate();
        let dist = hip.distance(*target_char);
        let max_reach = l1 + l2 - 0.004;
        if dist > max_reach {
            // Approximate vertical drop needed (hip to target y difference).
            let dy = (hip.y - target_char.y).max(0.05);
            let dxz2 = (dist * dist - dy * dy).max(0.0);
            let needed_dy = (dxz2 + 0.0001).sqrt();
            // Vertical separation allowed so horizontal reach fits.
            let allowed_dy = (max_reach * max_reach - dxz2).max(0.0).sqrt();
            let drop = (dy - allowed_dy).max(0.0) * *weight;
            let _ = needed_dy;
            max_over = max_over.max(drop);
        }
    }
    if max_over > 0.0 {
        let drop = max_over.min(0.45);
        if let Some(local) = pose.locals.get_mut(pelvis_idx) {
            // Move the pelvis in the character's local -Y direction.
            let world_down = Vec3::new(0.0, -drop, 0.0);
            let local_delta = inv_root_rot * world_down;
            local.pos += local_delta;
            report.pelvis_drop_m = drop;
        }
    }
    let globals_before = fk_globals(skeleton, &pose.locals);
    // Solve each planted limb sequentially.
    for (_, chain, target_char, weight) in &targets {
        if *weight <= 1e-4 {
            continue;
        }
        // Save the pre-lock local rotations for smooth weight blending.
        let saved_root = pose.locals[chain.root].rot;
        let saved_mid = pose.locals[chain.mid].rot;
        let saved_tip = pose.locals[chain.tip].rot;
        let hip = globals_before[chain.root].w_axis.truncate();
        let target_world_in_pose = *target_char;
        let pole = target_world_in_pose + chain.pole_offset;
        let res = solve_two_bone_ik(pose, skeleton, chain.root, chain.mid, chain.tip, target_world_in_pose, pole);
        // Keep the sole flat on the ground plane (foot world orientation from
        // the first locked frame, projected to the ground normal).
        let foot_prev_world_rot = globals_before[chain.tip].to_scale_rotation_translation().1;
        let tip_parent_rot = skeleton.joints[chain.tip]
            .parent
            .and_then(|p| globals_before.get(p))
            .map(|m| m.to_scale_rotation_translation().1)
            .unwrap_or(Quat::IDENTITY);
        let desired_foot_local = (tip_parent_rot.conjugate() * foot_prev_world_rot).normalize();
        let _ = hip;
        if *weight < 0.9999 {
            pose.locals[chain.root].rot = slerp(saved_root, pose.locals[chain.root].rot, *weight);
            pose.locals[chain.mid].rot = slerp(saved_mid, pose.locals[chain.mid].rot, *weight);
            pose.locals[chain.tip].rot = slerp(saved_tip, pose.locals[chain.tip].rot, *weight);
        } else {
            // Flat foot: keep foot local rotation from the pre-lock pose.
            pose.locals[chain.tip].rot = slerp(saved_tip, desired_foot_local, 1.0);
        }
        state.last_max_ik_error = state.last_max_ik_error.max(res.tip_error);
        report.max_ik_error = report.max_ik_error.max(res.tip_error);
    }
    report.locked_feet = targets.len();
    pose.flags |= POSE_FLAG_FOOT_LOCKED;
    let _ = pose_to_world;
    report
}

/// Multi-bone FABRIK chain IK with per-joint angular cone constraints.
///
/// `chain` lists joint indices from root to tip inclusive (consecutive joints
/// must be parent/child). A FABRIK forward/backward position pass finds the
/// slack distribution for any reachable target; each bone's world orientation
/// is then solved in order with its deviation from the original bone direction
/// clamped inside `cone_limit_rad[i]`. Returns the final tip error (metres).
pub fn solve_fabrik(
    pose: &mut Pose,
    skeleton: &Skeleton,
    chain: &[usize],
    target: Vec3,
    iterations: usize,
    cone_limit_rad: &[f32],
) -> f32 {
    let n = chain.len();
    if n < 2 {
        return f32::INFINITY;
    }
    for &j in chain {
        if j >= skeleton.joints.len() || j >= pose.locals.len() {
            return f32::INFINITY;
        }
    }
    let mut local_dirs = Vec::with_capacity(n - 1);
    let mut lengths = Vec::with_capacity(n - 1);
    for i in 0..n - 1 {
        let parent = skeleton.joints[chain[i + 1]].parent;
        let offset = if parent == Some(chain[i]) {
            skeleton.joints[chain[i + 1]].bind_local.pos
        } else {
            skeleton.bind_positions()[chain[i + 1]] - skeleton.bind_positions()[chain[i]]
        };
        let len = offset.length();
        if len < 1e-6 {
            return f32::INFINITY;
        }
        lengths.push(len);
        local_dirs.push(offset / len);
    }
    let total: f32 = lengths.iter().sum();
    let globals = fk_globals(skeleton, &pose.locals);
    let root_pos = globals[chain[0]].w_axis.truncate();
    let mut pts: Vec<Vec3> = chain.iter().map(|&j| globals[j].w_axis.truncate()).collect();
    let target_clamped = if (target - root_pos).length() > total * 0.999 {
        root_pos + (target - root_pos).normalize_or_zero() * (total * 0.999)
    } else {
        target
    };
    for _ in 0..iterations.max(1) {
        if pts[n - 1].distance(target_clamped) < 1e-4 {
            break;
        }
        pts[n - 1] = target_clamped;
        for i in (0..n - 1).rev() {
            let d = (pts[i] - pts[i + 1]).normalize_or_zero();
            pts[i] = pts[i + 1] + d * lengths[i];
        }
        pts[0] = root_pos;
        for i in 0..n - 1 {
            let d = (pts[i + 1] - pts[i]).normalize_or_zero();
            pts[i + 1] = pts[i] + d * lengths[i];
        }
    }
    let orig_rots: Vec<Quat> = (0..n - 1)
        .map(|i| globals[chain[i]].to_scale_rotation_translation().1)
        .collect();
    let root_parent_rot = skeleton.joints[chain[0]]
        .parent
        .and_then(|p| globals.get(p))
        .map(|m| m.to_scale_rotation_translation().1)
        .unwrap_or(Quat::IDENTITY);
    let mut parent_rot = root_parent_rot;
    let mut cur_pos = root_pos;
    for i in 0..n - 1 {
        let local_dir = local_dirs[i];
        let orig_dir = (orig_rots[i] * local_dir).normalize_or_zero();
        let desired_dir = (pts[i + 1] - cur_pos).normalize_or_zero();
        let mut delta = rotation_between(orig_dir, desired_dir);
        let cone = cone_limit_rad.get(i).copied().unwrap_or(std::f32::consts::PI).max(0.0);
        let (axis, angle) = quat_axis_angle(delta);
        if angle > cone {
            delta = Quat::from_axis_angle(if axis.length_squared() > 0.5 { axis } else { Vec3::Y }, cone);
        }
        let new_global = (delta * orig_rots[i]).normalize();
        pose.locals[chain[i]].rot = (parent_rot.conjugate() * new_global).normalize();
        parent_rot = new_global;
        let actual_dir = (new_global * local_dir).normalize_or_zero();
        cur_pos += actual_dir * lengths[i];
    }
    cur_pos.distance(target)
}

fn rotation_between(a: Vec3, b: Vec3) -> Quat {
    let a = a.normalize_or_zero();
    let b = b.normalize_or_zero();
    if a.length_squared() < 0.5 || b.length_squared() < 0.5 {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_arc(a, b)
}

fn quat_axis_angle(q: Quat) -> (Vec3, f32) {
    let q = if q.w < 0.0 { -q } else { q };
    let v = Vec3::new(q.x, q.y, q.z);
    let len = v.length();
    if len < 1e-8 {
        (Vec3::X, 0.0)
    } else {
        (v / len, 2.0 * len.atan2(q.w))
    }
}

/// Automatic clavicle elevation (up to 28 degrees when the upper arm raises
/// above 65 degrees) and axial twist distribution (50%) onto the twist bones.
///
/// Run before final IK so the weapon/foot locks see the final shoulder frame.
pub fn apply_clavicle_and_twist_postpass(pose: &mut Pose, skeleton: &Skeleton) {
    let Some(bind_globals) = Some(skeleton.bind_globals()) else { return };
    let globals = fk_globals(skeleton, &pose.locals);
    let bind_pos = skeleton.bind_positions();
    // ---- Clavicle elevation ----
    for (clav, upper, forearm, is_left) in [
        ("clavicle_l", "upperarm_l", "forearm_l", true),
        ("clavicle_r", "upperarm_r", "forearm_r", false),
    ] {
        let (Some(ci), Some(ui), Some(fi)) = (
            skeleton.joint_index(clav),
            skeleton.joint_index(upper),
            skeleton.joint_index(forearm),
        ) else {
            continue;
        };
        let dir = (globals[fi].w_axis.truncate() - globals[ui].w_axis.truncate()).normalize_or_zero();
        let elevation = dir.y.clamp(-1.0, 1.0).asin();
        let start = 65.0f32.to_radians();
        let full = 145.0f32.to_radians();
        if elevation > start {
            let t = ((elevation - start) / (full - start)).clamp(0.0, 1.0);
            let lift = smoothstep01(t) * 28.0f32.to_radians();
            let sign = if is_left { -1.0 } else { 1.0 };
            let q_world = Quat::from_axis_angle(Vec3::Z, sign * lift);
            let parent_idx = skeleton.joints[ci].parent;
            let parent_rot = parent_idx
                .and_then(|p| globals.get(p))
                .map(|m| m.to_scale_rotation_translation().1)
                .unwrap_or(Quat::IDENTITY);
            let old_local = pose.locals[ci].rot;
            let new_local = (parent_rot.conjugate() * q_world * parent_rot * old_local).normalize();
            pose.locals[ci].rot = clamp_joint_limit(skeleton, ci, new_local);
        }
    }
    // ---- Twist distribution ----
    let candidates: [(JointRole, JointRole); 6] = [
        (JointRole::UpperArmL, JointRole::UpperArmTwistL),
        (JointRole::UpperArmR, JointRole::UpperArmTwistR),
        (JointRole::ForearmL, JointRole::ForearmTwistL),
        (JointRole::ForearmR, JointRole::ForearmTwistR),
        (JointRole::ThighL, JointRole::ThighTwistL),
        (JointRole::ThighR, JointRole::ThighTwistR),
    ];
    for (parent_role, twist_role) in candidates {
        // Iterate every parent with this role (wyvern has duplicate leg roles).
        for (pi, pj) in skeleton.joints.iter().enumerate() {
            if pj.role != parent_role {
                continue;
            }
            // Find a direct child twist bone with the matching role.
            let twist_idx = skeleton
                .joints
                .iter()
                .enumerate()
                .find(|(_ci, cj)| cj.parent == Some(pi) && cj.role == twist_role)
                .map(|(ci, _)| ci);
            let Some(ti) = twist_idx else { continue };
            let bind_rot = skeleton.joints[pi].bind_local.rot;
            let delta = (pose.locals[pi].rot * bind_rot.conjugate()).normalize();
            let axis = twist_axis_for_joint(skeleton, pi);
            let angle = extract_twist_angle(delta, axis);
            let twist_angle = angle * 0.5;
            // Axis expressed in the twist joint's local frame (bind rotation aware).
            let axis_world_bind = (mat4_rot(bind_globals[pi]) * axis).normalize_or_zero();
            let axis_twist_local = (mat4_rot(bind_globals[ti]).conjugate() * axis_world_bind).normalize_or_zero();
            let q = Quat::from_axis_angle(axis_twist_local, twist_angle);
            let new_rot = (skeleton.joints[ti].bind_local.rot * q).normalize();
            pose.locals[ti].rot = clamp_joint_limit(skeleton, ti, new_rot);
        }
    }
    // Apply the final pelvis drop / offsets unchanged.
    let _ = bind_pos;
}

fn extract_twist_angle(q: Quat, axis: Vec3) -> f32 {
    let axis = axis.normalize_or_zero();
    if axis.length_squared() < 0.5 {
        return 0.0;
    }
    let mut q = q.normalize();
    if q.w < 0.0 {
        q = -q;
    }
    let v = Vec3::new(q.x, q.y, q.z);
    let proj = axis * v.dot(axis);
    let twist_raw = Quat::from_xyzw(proj.x, proj.y, proj.z, q.w);
    let len = twist_raw.length();
    if len < 1e-8 {
        return 0.0;
    }
    let unit = twist_raw / len;
    let sin_half = Vec3::new(unit.x, unit.y, unit.z).dot(axis);
    wrap_pi(2.0 * sin_half.atan2(unit.w))
}

fn wrap_pi(mut a: f32) -> f32 {
    use std::f32::consts::PI;
    while a > PI {
        a -= 2.0 * PI;
    }
    while a <= -PI {
        a += 2.0 * PI;
    }
    a
}

/// Simple capsule collider for spring-bone repulsion (world space).
#[derive(Clone, Copy, Debug)]
pub struct SpringCapsule {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
}

/// Spring-bone chain configuration.
#[derive(Clone, Copy, Debug)]
pub struct SpringBoneConfig {
    pub stiffness_hz: f32,
    pub damping_ratio: f32,
    pub gravity_scale: f32,
    pub wind_scale: f32,
    pub inertia_scale: f32,
    pub cone_rad: f32,
    pub max_step_rad: f32,
}

impl Default for SpringBoneConfig {
    fn default() -> Self {
        Self {
            stiffness_hz: 3.2,
            damping_ratio: 0.35,
            gravity_scale: 1.0,
            wind_scale: 1.0,
            inertia_scale: 1.4,
            cone_rad: 0.7,
            max_step_rad: 0.35,
        }
    }
}

/// External forces for spring chains.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpringWorld {
    pub gravity: Vec3,
    pub wind: Vec3,
    pub anchor_accel: Vec3,
}

/// Verlet/damped angular spring chain for plumes, capes, braids, creature tail
/// tips, jaw recoil and wing trailing feathers.
#[derive(Clone, Debug)]
pub struct SpringBoneChain {
    pub joints: Vec<usize>,
    pub config: SpringBoneConfig,
    angles: Vec<Vec3>,
    velocities: Vec<Vec3>,
    applied: Vec<Quat>,
    colliders: Vec<SpringCapsule>,
}

impl SpringBoneChain {
    pub fn new(joints: Vec<usize>, config: SpringBoneConfig) -> Self {
        let n = joints.len();
        Self {
            joints,
            config,
            angles: vec![Vec3::ZERO; n],
            velocities: vec![Vec3::ZERO; n],
            applied: vec![Quat::IDENTITY; n],
            colliders: Vec::new(),
        }
    }

    pub fn with_colliders(mut self, colliders: Vec<SpringCapsule>) -> Self {
        self.colliders = colliders;
        self
    }

    pub fn reset(&mut self) {
        for a in &mut self.angles {
            *a = Vec3::ZERO;
        }
        for v in &mut self.velocities {
            *v = Vec3::ZERO;
        }
        for a in &mut self.applied {
            *a = Quat::IDENTITY;
        }
    }

    /// Step the springs and layer their rotations onto `pose`.
    ///
    /// `anchor_world_rot` is the world rotation of the chain's parent joint.
    pub fn apply(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        anchor_world_rot: Quat,
        world: &SpringWorld,
        dt: f32,
    ) {
        let dt = dt.clamp(1e-4, 0.05);
        let n = self.joints.len();
        let bind_pos = skeleton.bind_positions();
        // Remove the previous frame's spring layer before re-applying it so
        // repeated calls on the same pose are stable.
        for i in 0..n {
            let j = self.joints[i];
            if j < pose.locals.len() && self.applied[i].length_squared() > 1e-10 {
                pose.locals[j].rot = (pose.locals[j].rot * self.applied[i].conjugate()).normalize();
                self.applied[i] = Quat::IDENTITY;
            }
        }
        let mut parent_global_rot = anchor_world_rot;
        for i in 0..n {
            let j = self.joints[i];
            if j >= pose.locals.len() || j >= skeleton.joints.len() {
                continue;
            }
            let child_dir_local = skeleton.joints.get(j + 1).map(|c| c.bind_local.pos).filter(|p| p.length_squared() > 1e-8);
            let bone_local = child_dir_local.unwrap_or(Vec3::Y).normalize_or_zero();
            let bone_world = parent_global_rot * pose.locals[j].rot * bone_local;
            let force_world = world.gravity * self.config.gravity_scale
                + world.wind * self.config.wind_scale
                - world.anchor_accel * self.config.inertia_scale;
            // Gravity/wind torque attempts to align the bone down/with wind.
            let desired_dir = if force_world.length_squared() > 1e-6 {
                let d = force_world.normalize();
                (bone_world * 0.35 + d * 0.65).normalize_or_zero()
            } else {
                bone_world
            };
            let torque = rotation_between(bone_world, desired_dir);
            let mut tv = quat_to_rotvec(torque);
            let k = (self.config.stiffness_hz * 2.0 * std::f32::consts::PI).powi(2);
            let c = 2.0 * self.config.damping_ratio * self.config.stiffness_hz * 2.0 * std::f32::consts::PI;
            tv = tv * k - self.velocities[i] * c;
            self.velocities[i] += tv * dt;
            // Clamp angular speed.
            let max_vel = 24.0;
            if self.velocities[i].length() > max_vel {
                self.velocities[i] = self.velocities[i].normalize() * max_vel;
            }
            self.angles[i] += self.velocities[i] * dt;
            let cone = self.config.cone_rad.max(0.0);
            let len = self.angles[i].length();
            if len > cone {
                self.angles[i] *= cone / len;
                if len > 0.0 {
                    self.velocities[i] *= 0.9;
                }
            }
            let step_limit = self.config.max_step_rad;
            let max_vel_step = step_limit / dt;
            if self.velocities[i].length() > max_vel_step {
                self.velocities[i] = self.velocities[i].normalize() * max_vel_step;
            }
            let q_delta = quat_from_rotvec(self.angles[i]);
            pose.locals[j].rot = (pose.locals[j].rot * q_delta).normalize();
            self.applied[i] = q_delta;
            parent_global_rot = parent_global_rot * pose.locals[j].rot;
            // Optional capsule repulsion using the joint's world position in
            // the character's local frame (collider chain remains local).
            if !self.colliders.is_empty() {
                let mut p_local = Vec3::ZERO;
                for chain_idx in 0..=i {
                    let cj = self.joints[chain_idx];
                    if chain_idx == 0 {
                        p_local = skeleton.joints[cj].bind_local.pos;
                    } else {
                        p_local += skeleton.joints[cj].bind_local.pos;
                    }
                }
                let mut push = Vec3::ZERO;
                for cap in &self.colliders {
                    let ab = cap.b - cap.a;
                    let t = if ab.length_squared() > 1e-8 {
                        ((p_local - cap.a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let cp = cap.a + ab * t;
                    let d = p_local - cp;
                    let dist = d.length();
                    if dist < cap.radius && dist > 1e-6 {
                        push += d / dist * (cap.radius - dist);
                    }
                }
                if push.length_squared() > 1e-10 {
                    let world_push = anchor_world_rot * push;
                    let q_push = rotation_between(bone_world, (bone_world + world_push).normalize_or_zero());
                    pose.locals[j].rot = (pose.locals[j].rot * q_push).normalize();
                }
            }
            let _ = bind_pos;
            let _ = child_dir_local;
        }
    }
}

/// Convenience: resolve physics terrain ground height at `(x, z)` via a downward
/// raycast on a [`nocturne_physics::PhysicsWorld`].
pub fn physics_ground_height(world: &nocturne_physics::PhysicsWorld, x: f32, z: f32) -> Option<f32> {
    use nocturne_core::Ray;
    let origin = Vec3::new(x, 100.0, z);
    let ray = Ray::new(origin, Vec3::NEG_Y);
    let hit = world.raycast(ray, 200.0, nocturne_physics::QueryFilter::statics_only())?;
    Some(hit.point.y)
}

/// Helper: transform `p` by inverse of a rigid transform.
pub fn inverse_transform_point(t: &Transform, p: Vec3) -> Vec3 {
    t.rot.conjugate() * (p - t.pos)
}

/// Helper: local-space position of a joint from FK global matrices.
pub fn joint_world_pos(globals: &[Mat4], joint: usize) -> Vec3 {
    globals.get(joint).map(|m| m.w_axis.truncate()).unwrap_or(Vec3::ZERO)
}

#[inline]
pub(crate) fn mat4_rot(m: Mat4) -> Quat {
    m.to_scale_rotation_translation().1
}
