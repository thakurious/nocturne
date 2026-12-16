//! Built-in Elden-Ring-inspired armored warrior skill library (two-handed
//! greatsword, 58-bone `Skeleton::humanoid_warrior()` template).

use nocturne_core::{Quat, Vec3};
use nocturne_rig::Skeleton;

use crate::clip::{Clip, RootKey, RootMotionTrack};
use crate::ik::{
    clamp_joint_limit, fk_globals, gauge_arm_ik_orientation, solve_two_bone_ik,
    solve_two_bone_ik_hinge, GREATSWORD_HILT_SECONDARY_LOCAL,
};
use crate::pose::{AnimNotifyEvent, AnimNotifyKind, FootId, FootSide, Pose};
use crate::skill_compiler::{
    bake_pose_clip, curve1, curve3, foot_lock, rot_xyz, smoothstep01, window_notifies,
};

fn sword_rot(yaw: f32, pitch: f32, roll: f32) -> Quat {
    rot_xyz(pitch, yaw, roll)
}

#[derive(Clone, Copy, Debug)]
struct WPose {
    pelvis_pos: Vec3,
    pelvis_rot: Quat,
    spine: Quat,
    chest: Quat,
    neck: Quat,
    head: Quat,
    foot_l: Vec3,
    foot_r: Vec3,
    foot_l_rot: Quat,
    foot_r_rot: Quat,
    grip: Vec3,
    sword_rot: Quat,
    toe_l: f32,
    toe_r: f32,
}

impl WPose {
    fn guard() -> Self {
        Self {
            pelvis_pos: Vec3::new(0.0, -0.085, 0.0),
            pelvis_rot: rot_xyz(0.0, -0.10, 0.0),
            spine: rot_xyz(-0.06, -0.07, 0.0),
            chest: rot_xyz(-0.05, 0.03, 0.0),
            neck: rot_xyz(0.04, 0.09, 0.0),
            head: rot_xyz(0.02, 0.10, 0.0),
            foot_l: Vec3::new(-0.19, 0.09, -0.12),
            foot_r: Vec3::new(0.20, 0.09, 0.14),
            foot_l_rot: Quat::IDENTITY,
            foot_r_rot: Quat::IDENTITY,
            grip: Vec3::new(0.055, 1.25, -0.30),
            sword_rot: sword_rot(-0.35, 1.05, 0.55),
            toe_l: 0.0,
            toe_r: 0.0,
        }
    }
}

struct WarriorRig<'a> {
    skel: &'a Skeleton,
    pelvis: usize,
    spine: usize,
    chest: usize,
    neck: usize,
    head: usize,
    ua_l: usize,
    fa_l: usize,
    hand_l: usize,
    ua_r: usize,
    fa_r: usize,
    hand_r: usize,
    fingers_l: Vec<usize>,
    fingers_r: Vec<usize>,
    grip_socket_local: Vec3,
}

impl<'a> WarriorRig<'a> {
    fn new(skel: &'a Skeleton) -> Self {
        let idx = |n: &str| skel.joint_index(n).unwrap_or(0);
        let is_finger = |name: &str, suffix: &str| -> bool {
            ["thumb", "index", "middle", "ring", "pinky"]
                .iter()
                .any(|p| name.starts_with(p) && name.ends_with(suffix))
        };
        let fingers_l = (0..skel.joints.len())
            .filter(|&i| is_finger(&skel.joints[i].name, "_l"))
            .collect();
        let fingers_r = (0..skel.joints.len())
            .filter(|&i| is_finger(&skel.joints[i].name, "_r"))
            .collect();
        let grip_socket_local = skel
            .sockets
            .iter()
            .find(|s| s.name == "hand_r_grip")
            .map(|s| s.local.pos)
            .unwrap_or(Vec3::ZERO);
        Self {
            skel,
            pelvis: idx("pelvis"),
            spine: idx("spine"),
            chest: idx("chest"),
            neck: idx("neck"),
            head: idx("head"),
            ua_l: idx("upperarm_l"),
            fa_l: idx("forearm_l"),
            hand_l: idx("hand_l"),
            ua_r: idx("upperarm_r"),
            fa_r: idx("forearm_r"),
            hand_r: idx("hand_r"),
            fingers_l,
            fingers_r,
            grip_socket_local,
        }
    }

    fn solve_leg(&self, pose: &mut Pose, foot: FootId, target: Vec3, foot_rot_world: Quat, toe_pitch: f32) {
        let Some(tip) = self.skel.joint_index(foot.joint_name()) else { return };
        let Some(mid) = self.skel.joints[tip].parent else { return };
        let Some(root) = self.skel.joints[mid].parent else { return };
        let pole = target + Vec3::new(0.0, 0.10, -0.65);
        let _ = solve_two_bone_ik_hinge(pose, self.skel, root, mid, tip, target, pole, Vec3::X, -1.0, 2.12);
        // Plant the foot flat in world space.
        let globals = fk_globals(self.skel, &pose.locals);
        if let Some(parent) = self.skel.joints[tip].parent {
            let parent_rot = globals[parent].to_scale_rotation_translation().1;
            let local_full = (parent_rot.conjugate() * foot_rot_world).normalize();
            pose.locals[tip].rot = clamp_joint_limit(self.skel, tip, local_full);
        }
        // Toe pitch (small claw/toe curl on push-off / landing).
        if let Some(toe) = self.skel.joints.iter().position(|j| j.parent == Some(tip)) {
            let bind = self.skel.joints[toe].bind_local.rot;
            let q = Quat::from_rotation_x(toe_pitch);
            pose.locals[toe].rot = clamp_joint_limit(self.skel, toe, (bind * q).normalize());
        }
    }

    fn build(&self, p: &WPose) -> Pose {
        let skel = self.skel;
        let mut pose = Pose::bind_pose(skel);
        pose.locals[self.pelvis].pos = skel.joints[self.pelvis].bind_local.pos + p.pelvis_pos;
        pose.locals[self.pelvis].rot = (skel.joints[self.pelvis].bind_local.rot * p.pelvis_rot).normalize();
        pose.locals[self.spine].rot = (skel.joints[self.spine].bind_local.rot * p.spine).normalize();
        pose.locals[self.chest].rot = (skel.joints[self.chest].bind_local.rot * p.chest).normalize();
        pose.locals[self.neck].rot = (skel.joints[self.neck].bind_local.rot * p.neck).normalize();
        pose.locals[self.head].rot = (skel.joints[self.head].bind_local.rot * p.head).normalize();
        // Legs (foot targets are in character pose space).
        self.solve_leg(&mut pose, FootId::Left, p.foot_l, p.foot_l_rot, p.toe_l);
        self.solve_leg(&mut pose, FootId::Right, p.foot_r, p.foot_r_rot, p.toe_r);
        // Curl fingers around the greatsword grip.
        for &f in &self.fingers_l {
            let q = Quat::from_rotation_z(0.52);
            pose.locals[f].rot = (skel.joints[f].bind_local.rot * q).normalize();
        }
        for &f in &self.fingers_r {
            let q = Quat::from_rotation_z(-0.52);
            pose.locals[f].rot = (skel.joints[f].bind_local.rot * q).normalize();
        }
        // ---- Right arm: drive the weapon socket to `p.grip` with orientation `p.sword_rot`.
        let q_hand = p.sword_rot;
        let pivot_target = p.grip - q_hand * self.grip_socket_local;
        let globals = fk_globals(skel, &pose.locals);
        let shoulder_r = globals[self.ua_r].w_axis.truncate();
        let pole_r = shoulder_r + Vec3::new(0.60, -0.48, 0.16);
        let _ = solve_two_bone_ik(&mut pose, skel, self.ua_r, self.fa_r, self.hand_r, pivot_target, pole_r);
        gauge_arm_ik_orientation(&mut pose, skel, self.ua_r, self.fa_r, self.hand_r, q_hand);
        // ---- Left arm: off-hand hilt lock using the actual weapon transform.
        let globals3 = fk_globals(skel, &pose.locals);
        if let Some(weapon) = skel.socket_world_transform("hand_r_grip", &globals3) {
            let hilt_world = weapon.transform_point(GREATSWORD_HILT_SECONDARY_LOCAL);
            let shoulder_l = globals3[self.ua_l].w_axis.truncate();
            let pole_l = shoulder_l + Vec3::new(-0.58, -0.48, 0.18);
            let _ = solve_two_bone_ik(&mut pose, skel, self.ua_l, self.fa_l, self.hand_l, hilt_world, pole_l);
            gauge_arm_ik_orientation(&mut pose, skel, self.ua_l, self.fa_l, self.hand_l, weapon.rot);
        }
        pose
    }
}

fn hit_window(
    t_on: f32,
    t_off: f32,
    id: u16,
    sockets: (&str, &str),
    color: Option<[f32; 3]>,
    trail_intensity: f32,
) -> Vec<AnimNotifyEvent> {
    window_notifies(t_on, t_off, Some(id), sockets, color, trail_intensity)
}

fn cancel_window(t_on: f32, t_off: f32) -> Vec<AnimNotifyEvent> {
    vec![
        AnimNotifyEvent { time_s: t_on, kind: AnimNotifyKind::ComboCancelWindow { active: true } },
        AnimNotifyEvent { time_s: t_off, kind: AnimNotifyKind::ComboCancelWindow { active: false } },
    ]
}

fn audio(t: f32, tag: &str, intensity: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::AudioCue { tag: tag.to_string(), intensity } }
}

fn camera(t: f32, trauma: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::CameraShake { trauma } }
}

fn foot_plant(t: f32, foot: FootSide, intensity: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::FootPlant { foot, intensity } }
}

const BLADE_COLOR: [f32; 3] = [0.75, 0.88, 1.0];
const PARRY_COLOR: [f32; 3] = [1.0, 0.72, 0.32];

fn build_guard_idle(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 2.4f32;
    let pose_fn = |t: f32| -> Pose {
        let w = t / duration * std::f32::consts::TAU;
        let s = w.sin();
        let s2 = (w + 0.7).sin();
        let mut p = WPose::guard();
        p.pelvis_pos.y += 0.007 * s;
        p.spine = rot_xyz(-0.06 + 0.018 * s, -0.07 + 0.012 * s2, 0.006 * s);
        p.chest = rot_xyz(-0.05 + 0.018 * s2, 0.03 - 0.010 * s, -0.005 * s);
        p.neck = rot_xyz(0.04 - 0.012 * s, 0.09 + 0.010 * s2, 0.0);
        p.head = rot_xyz(0.02 - 0.010 * s2, 0.10 + 0.008 * s, 0.0);
        p.grip += Vec3::new(0.006 * s2, 0.012 * s, 0.008 * s2);
        p.sword_rot = sword_rot(-0.35 + 0.025 * s2, 1.05 + 0.03 * s, 0.55 + 0.02 * s);
        rig.build(&p)
    };
    let notifies = vec![audio(0.0, "guard_breath", 0.25), audio(1.2, "guard_breath", 0.22)];
    let locks = vec![foot_lock(FootId::Left, 0.0, duration), foot_lock(FootId::Right, 0.0, duration)];
    bake_pose_clip(
        skel,
        "guard_idle",
        duration,
        true,
        30.0,
        &pose_fn,
        RootMotionTrack::new(duration),
        notifies,
        locks,
        true,
    )
}

fn gait_foot(phase: f32, stance_frac: f32, start: f32, end: f32, lift: f32) -> (f32, f32) {
    let p = phase.rem_euclid(1.0);
    if p < stance_frac {
        let u = p / stance_frac;
        (start + (end - start) * u, 0.0)
    } else {
        let s = (p - stance_frac) / (1.0 - stance_frac);
        let u = smoothstep01(s);
        (end + (start - end) * u, lift * (s * std::f32::consts::PI).sin())
    }
}

fn build_walk_forward(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 1.0f32;
    let speed = 1.0f32;
    let stance = 0.55f32;
    let half = speed * stance * duration * 0.5;
    let pose_fn = |t: f32| -> Pose {
        let phase = t / duration;
        let (dz_l, lift_l) = gait_foot(phase, stance, -half, half, 0.10);
        let (dz_r, lift_r) = gait_foot(phase + 0.5, stance, -half, half, 0.10);
        let bob = 0.5 - 0.5 * (4.0 * std::f32::consts::PI * phase).cos();
        let sway = (2.0 * std::f32::consts::PI * phase).sin();
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(0.012 * sway, -0.095 + 0.026 * bob, 0.0);
        p.pelvis_rot = rot_xyz(-0.02, -0.10 + 0.10 * sway, 0.015 * sway);
        p.spine = rot_xyz(-0.07, -0.05 - 0.07 * sway, -0.01 * sway);
        p.chest = rot_xyz(-0.05, 0.02 - 0.05 * sway, 0.0);
        p.neck = rot_xyz(0.05, 0.08 + 0.03 * sway, 0.0);
        p.head = rot_xyz(0.02, 0.10 + 0.02 * sway, 0.0);
        p.foot_l = Vec3::new(-0.115, 0.09 + lift_l, dz_l);
        p.foot_r = Vec3::new(0.115, 0.09 + lift_r, dz_r);
        let toe_l = if dz_l > 0.15 { 0.22 } else { 0.0 };
        let toe_r = if dz_r > 0.15 { 0.22 } else { 0.0 };
        p.toe_l = toe_l;
        p.toe_r = toe_r;
        p.grip = Vec3::new(0.055 + 0.008 * sway, 1.25 + 0.012 * (bob - 0.5), -0.30 - 0.012 * sway);
        p.sword_rot = sword_rot(-0.35 + 0.04 * sway, 1.05 + 0.025 * sway, 0.55);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 90.0, |t| {
        RootKey::new(t, Vec3::new(0.0, 0.0, -speed * t), 0.0)
    });
    let notifies = vec![
        foot_plant(0.0, FootSide::Left, 0.75),
        foot_plant(0.5, FootSide::Right, 0.75),
        audio(0.0, "armor_step_l", 0.6),
        audio(0.5, "armor_step_r", 0.6),
    ];
    let locks = vec![
        foot_lock(FootId::Left, 0.0, 0.0 + 0.55),
        foot_lock(FootId::Right, 0.0, 0.05),
        foot_lock(FootId::Right, 0.5, 1.0),
    ];
    bake_pose_clip(skel, "walk_forward", duration, true, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_strafe(skel: &Skeleton, rig: &WarriorRig, left: bool) -> Clip {
    let duration = 1.0f32;
    let speed = 0.9f32;
    let sign = if left { -1.0f32 } else { 1.0f32 };
    let pose_fn = |t: f32| -> Pose {
        let phase = t / duration;
        // Leading foot starts on the strafe side; trailing foot closes.
        let (x_lead, lift_lead) = if left {
            gait_foot(phase, 0.55, -0.32, 0.175, 0.085)
        } else {
            // right moves: right foot is lead, moving -X relative body (+X world)
            let (x, l) = gait_foot(phase, 0.55, -0.32, 0.175, 0.085);
            (-x, l)
        };
        let (x_trail, lift_trail) = if left {
            gait_foot(phase + 0.5, 0.55, -0.175, 0.32, 0.085)
        } else {
            let (x, l) = gait_foot(phase + 0.5, 0.55, -0.175, 0.32, 0.085);
            (-x, l)
        };
        let bob = 0.5 - 0.5 * (4.0 * std::f32::consts::PI * phase).cos();
        let lean = sign * (0.055 + 0.02 * (2.0 * std::f32::consts::PI * phase).sin());
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(lean * 0.6, -0.10 + 0.024 * bob, 0.0);
        p.pelvis_rot = rot_xyz(-0.02, -0.06 * sign, sign * -0.045);
        p.spine = rot_xyz(-0.07, 0.03 * sign, sign * -0.04);
        p.chest = rot_xyz(-0.05, 0.05 * sign, sign * -0.02);
        p.neck = rot_xyz(0.04, -0.04 * sign, 0.0);
        p.head = rot_xyz(0.02, -0.02 * sign, 0.0);
        let (fl_x, fl_y, fr_x, fr_y) = if left {
            (x_lead, lift_lead, x_trail, lift_trail)
        } else {
            (x_trail, lift_trail, x_lead, lift_lead)
        };
        p.foot_l = Vec3::new(fl_x, 0.09 + fl_y, -0.10);
        p.foot_r = Vec3::new(fr_x, 0.09 + fr_y, 0.10);
        p.grip = Vec3::new(0.055 + 0.02 * sign * (2.0 * std::f32::consts::PI * phase).sin(), 1.24, -0.30);
        p.sword_rot = sword_rot(-0.35 + 0.05 * sign, 1.02, 0.55);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 90.0, |t| {
        RootKey::new(t, Vec3::new(sign * speed * t, 0.0, 0.0), 0.0)
    });
    let notifies = if left {
        vec![
            foot_plant(0.0, FootSide::Left, 0.7),
            foot_plant(0.5, FootSide::Right, 0.65),
            audio(0.0, "strafe_step_l", 0.5),
            audio(0.5, "strafe_step_r", 0.5),
        ]
    } else {
        vec![
            foot_plant(0.0, FootSide::Right, 0.7),
            foot_plant(0.5, FootSide::Left, 0.65),
            audio(0.0, "strafe_step_r", 0.5),
            audio(0.5, "strafe_step_l", 0.5),
        ]
    };
    let locks = if left {
        vec![
            foot_lock(FootId::Left, 0.0, 0.55),
            foot_lock(FootId::Right, 0.0, 0.05),
            foot_lock(FootId::Right, 0.5, 1.0),
        ]
    } else {
        vec![
            foot_lock(FootId::Right, 0.0, 0.55),
            foot_lock(FootId::Left, 0.0, 0.05),
            foot_lock(FootId::Left, 0.5, 1.0),
        ]
    };
    let name = if left { "strafe_left" } else { "strafe_right" };
    bake_pose_clip(skel, name, duration, true, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_sprint_forward(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 0.55f32;
    let speed = 3.2f32;
    let stance = 0.386f32;
    let half = speed * stance * duration * 0.5;
    let pose_fn = |t: f32| -> Pose {
        let phase = t / duration;
        let (dz_l, lift_l) = gait_foot(phase, stance, -half, half, 0.17);
        let (dz_r, lift_r) = gait_foot(phase + 0.5, stance, -half, half, 0.17);
        let bob = (4.0 * std::f32::consts::PI * phase).sin();
        let sway = (2.0 * std::f32::consts::PI * phase).sin();
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(0.015 * sway, -0.105 + 0.028 * bob, -0.02);
        p.pelvis_rot = rot_xyz(-0.16, -0.10 + 0.14 * sway, 0.02 * sway);
        p.spine = rot_xyz(-0.16, -0.02 - 0.12 * sway, 0.0);
        p.chest = rot_xyz(-0.10, 0.02 - 0.08 * sway, 0.0);
        p.neck = rot_xyz(0.16, 0.06 + 0.04 * sway, 0.0);
        p.head = rot_xyz(0.10, 0.08 + 0.03 * sway, 0.0);
        p.foot_l = Vec3::new(-0.115, 0.09 + lift_l, dz_l);
        p.foot_r = Vec3::new(0.115, 0.09 + lift_r, dz_r);
        p.toe_l = if dz_l > 0.15 { 0.35 } else { 0.10 };
        p.toe_r = if dz_r > 0.15 { 0.35 } else { 0.10 };
        p.grip = Vec3::new(0.05 + 0.015 * sway, 1.18 + 0.018 * bob, -0.26 - 0.02 * sway);
        p.sword_rot = sword_rot(-0.30 + 0.05 * sway, 1.10 + 0.04 * bob, 0.50);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 120.0, |t| {
        RootKey::new(t, Vec3::new(0.0, 0.0, -speed * t), 0.0)
    });
    let notifies = vec![
        foot_plant(0.0, FootSide::Left, 0.95),
        foot_plant(0.275, FootSide::Right, 0.95),
        audio(0.0, "sprint_step_l", 0.85),
        audio(0.275, "sprint_step_r", 0.85),
    ];
    let locks = vec![
        foot_lock(FootId::Left, 0.0, stance * duration),
        foot_lock(FootId::Right, 0.5 * duration, (0.5 + stance) * duration),
    ];
    bake_pose_clip(skel, "sprint_forward", duration, true, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_combo_1(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 1.15f32;
    let pose_fn = |t: f32| -> Pose {
        let pelvis_yaw = curve1(&[(0.0, -0.10), (0.29, -0.32), (0.355, -0.32), (0.45, 0.04), (0.58, 0.24), (0.78, 0.26), (1.0, 0.02), (1.15, -0.10)], t);
        let spine_yaw = curve1(&[(0.0, -0.07), (0.30, -0.36), (0.375, -0.36), (0.48, 0.12), (0.61, 0.34), (0.80, 0.30), (1.03, 0.0), (1.15, -0.07)], t);
        let chest_yaw = curve1(&[(0.0, 0.03), (0.31, -0.38), (0.395, -0.38), (0.51, 0.18), (0.64, 0.40), (0.82, 0.28), (1.05, 0.02), (1.15, 0.03)], t);
        let pelvis_pitch = curve1(&[(0.0, 0.0), (0.30, 0.06), (0.36, 0.06), (0.52, -0.16), (0.66, -0.22), (0.95, -0.04), (1.15, 0.0)], t);
        let spine_pitch = curve1(&[(0.0, -0.06), (0.30, -0.02), (0.375, -0.02), (0.50, -0.14), (0.66, -0.22), (0.92, -0.10), (1.15, -0.06)], t);
        let chest_pitch = curve1(&[(0.0, -0.05), (0.31, 0.0), (0.395, 0.0), (0.53, -0.15), (0.68, -0.20), (0.95, -0.08), (1.15, -0.05)], t);
        let pelvis_roll = curve1(&[(0.0, 0.0), (0.30, 0.05), (0.36, 0.05), (0.56, -0.08), (0.72, -0.10), (1.0, 0.0), (1.15, 0.0)], t);
        let py = curve1(&[(0.0, -0.085), (0.30, -0.14), (0.36, -0.14), (0.48, -0.105), (0.60, -0.155), (0.78, -0.125), (1.02, -0.09), (1.15, -0.085)], t);
        let px = curve1(&[(0.0, 0.0), (0.30, 0.055), (0.36, 0.055), (0.55, -0.02), (0.64, -0.06), (0.85, -0.02), (1.15, 0.0)], t);
        let pz = curve1(&[(0.0, 0.0), (0.30, 0.02), (0.36, 0.02), (0.58, -0.04), (0.78, -0.05), (1.15, 0.0)], t);
        let grip = curve3(
            &[
                (0.0, Vec3::new(0.055, 1.25, -0.30)),
                (0.30, Vec3::new(0.13, 1.19, 0.01)),
                (0.355, Vec3::new(0.13, 1.19, 0.01)),
                (0.48, Vec3::new(0.02, 1.12, -0.30)),
                (0.60, Vec3::new(-0.05, 1.00, -0.31)),
                (0.80, Vec3::new(0.00, 1.15, -0.29)),
                (1.15, Vec3::new(0.055, 1.25, -0.30)),
            ],
            t,
        );
        let yaw = curve1(&[(0.0, -0.35), (0.30, -1.22), (0.355, -1.22), (0.45, 0.22), (0.60, 1.05), (0.75, 1.24), (0.96, 0.45), (1.15, -0.35)], t);
        let pitch = curve1(&[(0.0, 1.05), (0.31, 0.58), (0.375, 0.58), (0.49, 0.30), (0.60, -0.22), (0.75, -0.42), (0.98, 0.35), (1.15, 1.05)], t);
        let roll = curve1(&[(0.0, 0.55), (0.31, -0.22), (0.375, -0.22), (0.55, 0.32), (0.75, 0.66), (1.15, 0.55)], t);
        let head_yaw = -0.45 * (spine_yaw + chest_yaw) * 0.5;
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(px, py, pz);
        p.pelvis_rot = rot_xyz(pelvis_pitch, pelvis_yaw, pelvis_roll);
        p.spine = rot_xyz(spine_pitch, spine_yaw, pelvis_roll * -0.4);
        p.chest = rot_xyz(chest_pitch, chest_yaw, pelvis_roll * -0.4);
        p.neck = rot_xyz(0.05, head_yaw, 0.0);
        p.head = rot_xyz(0.02, head_yaw, 0.0);
        p.grip = grip;
        p.sword_rot = sword_rot(yaw, pitch, roll);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 90.0, |t| {
        let z = if t < 0.36 {
            0.0
        } else if t < 0.62 {
            let u = smoothstep01((t - 0.36) / 0.26);
            -0.22 * u
        } else {
            -0.22
        };
        RootKey::new(t, Vec3::new(0.0, 0.0, z), 0.0)
    });
    let mut notifies = hit_window(0.40, 0.64, 0, ("blade_base", "blade_tip"), Some(BLADE_COLOR), 1.0);
    notifies.extend(cancel_window(0.56, 0.98));
    notifies.push(audio(0.37, "greatsword_swing_heavy", 0.9));
    notifies.push(camera(0.52, 0.22));
    notifies.push(foot_plant(0.58, FootSide::Left, 0.4));
    let locks = vec![foot_lock(FootId::Left, 0.0, duration), foot_lock(FootId::Right, 0.0, duration)];
    bake_pose_clip(skel, "combo_1_diagonal_cleave", duration, false, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_combo_2(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 1.0f32;
    let pose_fn = |t: f32| -> Pose {
        let pelvis_yaw = curve1(&[(0.0, 0.24), (0.22, 0.38), (0.36, 0.10), (0.50, -0.24), (0.68, -0.28), (0.88, -0.04), (1.0, 0.0)], t);
        let spine_yaw = curve1(&[(0.0, 0.30), (0.24, 0.44), (0.39, 0.05), (0.54, -0.32), (0.72, -0.30), (0.92, -0.04), (1.0, 0.0)], t);
        let chest_yaw = curve1(&[(0.0, 0.26), (0.26, 0.40), (0.42, 0.0), (0.58, -0.36), (0.76, -0.26), (0.95, 0.0), (1.0, 0.0)], t);
        let pelvis_pitch = curve1(&[(0.0, -0.12), (0.22, -0.20), (0.38, -0.06), (0.55, 0.07), (0.75, 0.03), (1.0, -0.02)], t);
        let spine_pitch = curve1(&[(0.0, -0.14), (0.22, -0.24), (0.40, -0.04), (0.58, 0.09), (0.78, 0.02), (1.0, -0.04)], t);
        let chest_pitch = curve1(&[(0.0, -0.10), (0.24, -0.20), (0.42, 0.0), (0.60, 0.11), (0.80, 0.02), (1.0, -0.04)], t);
        let py = curve1(&[(0.0, -0.14), (0.22, -0.19), (0.40, -0.11), (0.58, -0.05), (0.78, -0.08), (1.0, -0.085)], t);
        let px = curve1(&[(0.0, -0.04), (0.22, -0.06), (0.48, 0.03), (0.62, 0.06), (0.85, 0.02), (1.0, 0.0)], t);
        let grip = curve3(
            &[
                (0.0, Vec3::new(-0.02, 1.06, -0.31)),
                (0.22, Vec3::new(-0.08, 0.98, -0.28)),
                (0.38, Vec3::new(-0.04, 1.04, -0.31)),
                (0.52, Vec3::new(0.06, 1.22, -0.31)),
                (0.64, Vec3::new(0.10, 1.29, -0.25)),
                (0.85, Vec3::new(0.06, 1.26, -0.29)),
                (1.0, Vec3::new(0.055, 1.25, -0.30)),
            ],
            t,
        );
        let yaw = curve1(&[(0.0, 1.20), (0.20, 1.36), (0.36, 0.95), (0.50, -0.20), (0.62, -1.08), (0.78, -1.20), (0.95, -0.55), (1.0, -0.35)], t);
        let pitch = curve1(&[(0.0, -0.38), (0.22, -0.50), (0.40, -0.10), (0.54, 0.55), (0.64, 1.02), (0.80, 1.10), (1.0, 1.05)], t);
        let roll = curve1(&[(0.0, 0.55), (0.22, 0.30), (0.50, -0.15), (0.64, -0.55), (0.82, 0.1), (1.0, 0.55)], t);
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(px, py, -0.02 * smoothstep01(t / duration));
        p.pelvis_rot = rot_xyz(pelvis_pitch, pelvis_yaw, 0.0);
        p.spine = rot_xyz(spine_pitch, spine_yaw, 0.0);
        p.chest = rot_xyz(chest_pitch, chest_yaw, 0.0);
        p.neck = rot_xyz(0.04, -0.35 * (spine_yaw + chest_yaw) * 0.5, 0.0);
        p.head = rot_xyz(0.02, -0.35 * (spine_yaw + chest_yaw) * 0.5, 0.0);
        p.grip = grip;
        p.sword_rot = sword_rot(yaw, pitch, roll);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 90.0, |t| {
        let z = if t < 0.24 {
            0.0
        } else if t < 0.52 {
            -0.18 * smoothstep01((t - 0.24) / 0.28)
        } else {
            -0.18
        };
        RootKey::new(t, Vec3::new(0.0, 0.0, z), 0.0)
    });
    let mut notifies = hit_window(0.32, 0.58, 1, ("blade_base", "blade_tip"), Some(BLADE_COLOR), 1.0);
    notifies.extend(cancel_window(0.50, 0.92));
    notifies.push(audio(0.27, "greatsword_backhand", 0.9));
    notifies.push(camera(0.46, 0.20));
    notifies.push(foot_plant(0.48, FootSide::Right, 0.35));
    let locks = vec![foot_lock(FootId::Left, 0.0, duration), foot_lock(FootId::Right, 0.0, duration)];
    bake_pose_clip(skel, "combo_2_rising_backhand", duration, false, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_combo_3(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 1.45f32;
    let pose_fn = |t: f32| -> Pose {
        // Phase timing: 0..0.32 crouch, 0.32..0.95 airborne spin, 0.95..1.12 slam, 1.12..1.45 recover.
        let air = smoothstep01((t - 0.30) / 0.12) * (1.0 - smoothstep01((t - 0.86) / 0.10));
        let crouch = curve1(&[(0.0, -0.085), (0.30, -0.30), (0.42, -0.02), (0.70, 0.04), (0.90, -0.02), (0.99, -0.30), (1.16, -0.24), (1.45, -0.085)], t);
        let fold = curve1(&[(0.0, 0.0), (0.34, -0.15), (0.50, -0.45), (0.72, -0.52), (0.94, -0.25), (1.02, -0.30), (1.25, -0.12), (1.45, 0.0)], t);
        let yaw_torso = curve1(&[(0.0, -0.10), (0.30, -0.30), (0.45, 0.22), (0.70, 0.55), (0.90, 1.0), (1.02, 0.0), (1.45, -0.10)], t);
        let grip = curve3(
            &[
                (0.0, Vec3::new(0.055, 1.25, -0.30)),
                (0.30, Vec3::new(0.10, 1.02, -0.05)),
                (0.45, Vec3::new(0.06, 1.30, -0.16)),
                (0.65, Vec3::new(0.02, 1.40, -0.20)),
                (0.88, Vec3::new(0.0, 1.22, -0.28)),
                (1.00, Vec3::new(0.0, 0.92, -0.34)),
                (1.16, Vec3::new(0.0, 0.88, -0.34)),
                (1.30, Vec3::new(0.04, 1.14, -0.31)),
                (1.45, Vec3::new(0.055, 1.25, -0.30)),
            ],
            t,
        );
        let yaw = curve1(&[(0.0, -0.35), (0.30, -1.45), (0.50, -0.60), (0.72, 0.60), (0.92, 1.55), (1.00, 0.12), (1.20, 0.10), (1.45, -0.35)], t);
        let pitch = curve1(&[(0.0, 1.05), (0.30, 0.35), (0.48, 1.45), (0.72, 2.20), (0.92, 1.75), (1.00, -0.75), (1.2, -0.82), (1.45, 1.05)], t);
        let roll = curve1(&[(0.0, 0.55), (0.30, -0.1), (0.70, 0.3), (0.96, 0.1), (1.45, 0.55)], t);
        let leg_tuck = curve1(&[(0.0, 0.0), (0.28, -0.18), (0.42, 0.85), (0.72, 1.0), (0.93, 0.55), (1.02, 0.0), (1.45, 0.0)], t);
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(0.0, crouch, -0.03 * air);
        p.pelvis_rot = rot_xyz(fold * 0.55, yaw_torso * 0.28, 0.0);
        p.spine = rot_xyz(fold * 0.65, yaw_torso * 0.36, 0.0);
        p.chest = rot_xyz(fold * 0.55, yaw_torso * 0.36, 0.0);
        p.neck = rot_xyz(-fold * 0.35, -yaw_torso * 0.35, 0.0);
        p.head = rot_xyz(-fold * 0.35, -yaw_torso * 0.35, 0.0);
        // Legs: targeted feet during ground phases, tucked during the airborne flip.
        let stand_l = Vec3::new(-0.19, 0.09, -0.12);
        let stand_r = Vec3::new(0.20, 0.09, 0.14);
        let pelvis_y = 1.0 + crouch;
        let tuck_l = Vec3::new(-0.17, pelvis_y - 0.42 + 0.10 * leg_tuck, 0.16 + 0.26 * leg_tuck);
        let tuck_r = Vec3::new(0.18, pelvis_y - 0.44 + 0.10 * leg_tuck, 0.12 + 0.24 * leg_tuck);
        let foot_mix = smoothstep01((leg_tuck - 0.15) / 0.55);
        p.foot_l = stand_l.lerp(tuck_l, foot_mix);
        p.foot_r = stand_r.lerp(tuck_r, foot_mix);
        p.foot_l_rot = Quat::IDENTITY;
        p.foot_r_rot = Quat::IDENTITY;
        p.grip = grip;
        p.sword_rot = sword_rot(yaw, pitch, roll);
        rig.build(&p)
    };
    // Root motion: push-off, 1.6 m ballistic leap with 360-degree spin, landing.
    let root = RootMotionTrack::sampled(duration, 120.0, |t| {
        let (z, y, yaw) = if t < 0.30 {
            (0.0, 0.0, 0.0)
        } else if t <= 0.96 {
            let u = (t - 0.30) / 0.66;
            let z = -1.6 * smoothstep01(u);
            let arc = 4.0 * 1.15 * u * (1.0 - u);
            // 360-degree spin during the airborne window, eased in/out.
            let yaw = std::f32::consts::TAU * smoothstep01(((t - 0.34) / 0.58).clamp(0.0, 1.0));
            (z, arc, yaw)
        } else {
            (-1.6, 0.0, std::f32::consts::TAU)
        };
        RootKey::new(t, Vec3::new(0.0, y, z), yaw)
    });
    let mut notifies = hit_window(0.66, 1.02, 2, ("blade_base", "blade_tip"), Some(BLADE_COLOR), 1.35);
    notifies.extend(cancel_window(0.88, 1.30));
    notifies.push(audio(0.30, "lions_claw_launch", 0.95));
    notifies.push(audio(0.98, "lions_claw_slam", 1.0));
    notifies.push(AnimNotifyEvent { time_s: 0.98, kind: AnimNotifyKind::HitStop { duration_s: 0.055 } });
    notifies.push(camera(0.98, 0.75));
    notifies.push(AnimNotifyEvent {
        time_s: 0.98,
        kind: AnimNotifyKind::DustBurst { socket: "blade_tip".to_string(), intensity: 1.0 },
    });
    notifies.push(foot_plant(0.98, FootSide::Left, 1.0));
    notifies.push(foot_plant(0.98, FootSide::Right, 1.0));
    let locks = vec![
        foot_lock(FootId::Left, 0.0, 0.30),
        foot_lock(FootId::Right, 0.0, 0.30),
        foot_lock(FootId::Left, 0.98, duration),
        foot_lock(FootId::Right, 0.98, duration),
    ];
    bake_pose_clip(skel, "combo_3_lions_claw_flip", duration, false, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_dodge(skel: &Skeleton, rig: &WarriorRig, forward: bool) -> Clip {
    let duration = if forward { 0.95f32 } else { 0.90f32 };
    let pose_fn = move |t: f32| -> Pose {
        let tuck_in = smoothstep01((t - 0.06) / 0.20);
        let tuck_out = smoothstep01((t - 0.62) / 0.24);
        let tuck = tuck_in * (1.0 - tuck_out);
        let crouch = curve1(&[(0.0, -0.085), (0.14, -0.20), (0.36, -0.25), (0.66, -0.22), (0.82, -0.16), (duration, -0.085)], t);
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(0.0, crouch, -0.015 * tuck);
        p.pelvis_rot = rot_xyz(-0.17 * tuck, -0.08 * (1.0 - tuck), if forward { 0.0 } else { 0.14 * tuck });
        p.spine = rot_xyz(-0.30 * tuck - 0.06 * (1.0 - tuck), -0.05 * (1.0 - tuck), if forward { 0.0 } else { 0.14 * tuck });
        p.chest = rot_xyz(-0.24 * tuck - 0.05 * (1.0 - tuck), 0.02 * (1.0 - tuck), if forward { 0.0 } else { 0.12 * tuck });
        p.neck = rot_xyz(0.22 * tuck + 0.04 * (1.0 - tuck), 0.0, 0.0);
        p.head = rot_xyz(0.18 * tuck + 0.02 * (1.0 - tuck), 0.0, 0.0);
        // Legs tuck partway to a compact roll silhouette.
        let pelvis_y = 1.0 + crouch;
        let stand_l = Vec3::new(-0.19, 0.09, -0.12);
        let stand_r = Vec3::new(0.20, 0.09, 0.14);
        let tuck_l = Vec3::new(-0.16, pelvis_y - 0.42, -0.08);
        let tuck_r = Vec3::new(0.17, pelvis_y - 0.44, 0.02);
        let mix = tuck.clamp(0.0, 1.0);
        p.foot_l = stand_l.lerp(tuck_l, mix);
        p.foot_r = stand_r.lerp(tuck_r, mix);
        p.grip = Vec3::new(0.055, 1.25 - 0.09 * tuck, -0.30 - 0.025 * tuck);
        p.sword_rot = sword_rot(-0.35 + 0.08 * tuck, 1.05 - 0.14 * tuck, 0.55);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 120.0, |t| {
        let span = (duration - 0.10).max(0.1);
        let u = ((t - 0.04) / span).clamp(0.0, 1.0);
        let pos = smoothstep01(u);
        let y = 0.10 * (std::f32::consts::PI * u).sin();
        let spin = smoothstep01(((t - 0.08) / (span - 0.04)).clamp(0.0, 1.0));
        if forward {
            RootKey::with_tumble(t, Vec3::new(0.0, y, -2.6 * pos), 0.0, -std::f32::consts::TAU * spin, 0.0)
        } else {
            RootKey::with_tumble(t, Vec3::new(-2.2 * pos, y, 0.0), 0.0, 0.0, std::f32::consts::TAU * spin)
        }
    });
    let iframe_on = 0.10f32;
    let iframe_off = if forward { 0.56 } else { 0.53 };
    let mut notifies = vec![
        AnimNotifyEvent { time_s: iframe_on, kind: AnimNotifyKind::IFrameWindow { active: true } },
        AnimNotifyEvent { time_s: iframe_off, kind: AnimNotifyKind::IFrameWindow { active: false } },
        audio(0.07, if forward { "dodge_roll_fwd" } else { "dodge_roll_side" }, 0.85),
        camera(0.12, 0.15),
        AnimNotifyEvent {
            time_s: 0.14,
            kind: AnimNotifyKind::DustBurst { socket: "pelvis".to_string(), intensity: 0.45 },
        },
        foot_plant(0.74, FootSide::Left, 0.8),
        foot_plant(0.76, FootSide::Right, 0.8),
    ];
    notifies.extend(cancel_window(0.72, duration - 0.02));
    let locks = vec![
        foot_lock(FootId::Left, 0.0, 0.10),
        foot_lock(FootId::Right, 0.0, 0.10),
        foot_lock(FootId::Left, 0.76, duration),
        foot_lock(FootId::Right, 0.78, duration),
    ];
    let name = if forward { "dodge_roll_forward" } else { "dodge_roll_side" };
    bake_pose_clip(skel, name, duration, false, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_parry(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 0.75f32;
    let pose_fn = |t: f32| -> Pose {
        let coil = curve1(&[(0.0, 0.0), (0.10, 1.0), (0.22, 0.0), (0.75, 0.0)], t);
        let deflect = curve1(&[(0.0, 0.0), (0.08, 0.0), (0.20, 1.0), (0.36, 1.0), (0.58, 0.0), (0.75, 0.0)], t);
        let recoil = curve1(&[(0.0, 0.0), (0.22, 0.0), (0.27, 1.0), (0.42, 0.35), (0.62, 0.0), (0.75, 0.0)], t);
        let mut p = WPose::guard();
        let yaw = curve1(&[(0.0, -0.35), (0.10, -0.95), (0.22, 0.35), (0.34, 0.85), (0.48, 0.70), (0.75, -0.35)], t);
        let pitch = curve1(&[(0.0, 1.05), (0.10, 0.85), (0.22, 0.12), (0.36, 0.15), (0.55, 0.55), (0.75, 1.05)], t);
        let roll = curve1(&[(0.0, 0.55), (0.10, 0.35), (0.22, -0.95), (0.36, -1.15), (0.55, 0.0), (0.75, 0.55)], t);
        p.grip = curve3(
            &[
                (0.0, Vec3::new(0.055, 1.25, -0.30)),
                (0.10, Vec3::new(0.15, 1.26, -0.13)),
                (0.22, Vec3::new(0.02, 1.27, -0.34)),
                (0.32, Vec3::new(-0.05, 1.29, -0.32)),
                (0.55, Vec3::new(0.03, 1.26, -0.30)),
                (0.75, Vec3::new(0.055, 1.25, -0.30)),
            ],
            t,
        );
        p.pelvis_pos = Vec3::new(0.03 * coil - 0.02 * recoil, -0.085 - 0.035 * coil - 0.02 * deflect, 0.03 * recoil);
        p.pelvis_rot = rot_xyz(-0.02 * deflect + 0.05 * recoil, -0.10 - 0.18 * coil + 0.16 * deflect, 0.0);
        p.spine = rot_xyz(-0.06 - 0.04 * deflect + 0.10 * recoil, -0.07 - 0.20 * coil + 0.22 * deflect, 0.0);
        p.chest = rot_xyz(-0.05 - 0.02 * deflect + 0.12 * recoil, 0.03 - 0.24 * coil + 0.28 * deflect, 0.0);
        p.neck = rot_xyz(0.04 - 0.07 * recoil, 0.09 + 0.10 * coil - 0.10 * deflect, 0.0);
        p.head = rot_xyz(0.02 - 0.05 * recoil, 0.10 + 0.08 * coil - 0.08 * deflect, 0.0);
        p.foot_r = Vec3::new(0.21, 0.09, 0.17 + 0.02 * coil);
        p.sword_rot = sword_rot(yaw, pitch, roll);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 60.0, |t| {
        let z = curve1(&[(0.0, 0.0), (0.22, 0.03), (0.42, 0.09), (0.75, 0.06)], t);
        RootKey::new(t, Vec3::new(0.0, 0.0, z), 0.0)
    });
    let mut notifies = vec![
        AnimNotifyEvent { time_s: 0.13, kind: AnimNotifyKind::ParryWindow { active: true } },
        AnimNotifyEvent { time_s: 0.36, kind: AnimNotifyKind::ParryWindow { active: false } },
        audio(0.15, "parry_ready", 0.7),
        audio(0.24, "parry_clang", 1.0),
        camera(0.24, 0.45),
        AnimNotifyEvent {
            time_s: 0.24,
            kind: AnimNotifyKind::DustBurst { socket: "blade_base".to_string(), intensity: 0.8 },
        },
    ];
    notifies.extend(window_notifies(0.10, 0.34, None, ("blade_base", "blade_tip"), Some(PARRY_COLOR), 1.0));
    notifies.extend(cancel_window(0.40, 0.70));
    notifies.push(foot_plant(0.0, FootSide::Right, 0.5));
    let locks = vec![foot_lock(FootId::Left, 0.0, duration), foot_lock(FootId::Right, 0.0, duration)];
    bake_pose_clip(skel, "parry_deflect", duration, false, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_riposte(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 1.05f32;
    let pose_fn = |t: f32| -> Pose {
        let coil = curve1(&[(0.0, 0.0), (0.28, 1.0), (0.40, 0.0), (1.05, 0.0)], t);
        let thrust = curve1(&[(0.0, 0.0), (0.28, 0.0), (0.47, 1.0), (0.66, 1.0), (0.95, 0.0), (1.05, 0.0)], t);
        let mut p = WPose::guard();
        let yaw = curve1(&[(0.0, -0.35), (0.28, -0.90), (0.44, -0.05), (0.58, 0.02), (0.80, -0.20), (1.05, -0.35)], t);
        let pitch = curve1(&[(0.0, 1.05), (0.28, 0.80), (0.42, 0.02), (0.64, -0.03), (0.90, 0.55), (1.05, 1.05)], t);
        let roll = curve1(&[(0.0, 0.55), (0.28, 0.30), (0.46, 0.0), (1.05, 0.55)], t);
        p.grip = curve3(
            &[
                (0.0, Vec3::new(0.055, 1.25, -0.30)),
                (0.28, Vec3::new(0.12, 1.08, 0.06)),
                (0.42, Vec3::new(0.03, 1.14, -0.34)),
                (0.50, Vec3::new(0.0, 1.16, -0.50)),
                (0.64, Vec3::new(-0.005, 1.15, -0.50)),
                (0.86, Vec3::new(0.02, 1.22, -0.30)),
                (1.05, Vec3::new(0.055, 1.25, -0.30)),
            ],
            t,
        );
        let py = curve1(&[(0.0, -0.085), (0.28, -0.22), (0.46, -0.19), (0.62, -0.21), (0.85, -0.11), (1.05, -0.085)], t);
        let pz = curve1(&[(0.0, 0.0), (0.28, 0.06), (0.48, -0.10), (0.64, -0.12), (0.88, -0.03), (1.05, 0.0)], t);
        p.pelvis_pos = Vec3::new(0.0, py, pz);
        p.pelvis_rot = rot_xyz(curve1(&[(0.0, 0.0), (0.28, 0.08), (0.46, -0.22), (0.64, -0.24), (0.9, -0.04), (1.05, 0.0)], t), -0.10 - 0.24 * coil + 0.18 * thrust, 0.0);
        p.spine = rot_xyz(curve1(&[(0.0, -0.06), (0.28, 0.02), (0.46, -0.24), (0.64, -0.26), (0.9, -0.09), (1.05, -0.06)], t), -0.07 - 0.28 * coil + 0.26 * thrust, 0.0);
        p.chest = rot_xyz(curve1(&[(0.0, -0.05), (0.28, 0.04), (0.48, -0.20), (0.66, -0.22), (0.92, -0.07), (1.05, -0.05)], t), 0.03 - 0.30 * coil + 0.30 * thrust, 0.0);
        p.neck = rot_xyz(0.10 + 0.10 * thrust, 0.08 + 0.16 * coil - 0.26 * thrust, 0.0);
        p.head = rot_xyz(0.06 + 0.06 * thrust, 0.10 + 0.12 * coil - 0.22 * thrust, 0.0);
        // Front foot steps forward into the lunge, rear foot stays planted.
        let step = smoothstep01((t - 0.24) / 0.18) * (1.0 - smoothstep01((t - 0.80) / 0.18));
        p.foot_l = Vec3::new(-0.19, 0.09 + 0.09 * ((step * 0.5 - 0.25).sin().abs() * 0.0), -0.12 - 0.42 * step);
        p.toe_l = 0.18 * step;
        p.sword_rot = sword_rot(yaw, pitch, roll);
        rig.build(&p)
    };
    // Root motion: deep forward lunge 1.35 m then hold.
    let root = RootMotionTrack::sampled(duration, 120.0, |t| {
        let z = if t < 0.28 {
            0.0
        } else if t < 0.64 {
            -1.35 * smoothstep01((t - 0.28) / 0.36)
        } else {
            -1.35
        };
        RootKey::new(t, Vec3::new(0.0, 0.0, z), 0.0)
    });
    let mut notifies = hit_window(0.36, 0.58, 4, ("blade_base", "blade_tip"), Some(BLADE_COLOR), 1.15);
    notifies.extend(cancel_window(0.58, 0.98));
    notifies.push(audio(0.31, "riposte_thrust", 1.0));
    notifies.push(camera(0.44, 0.32));
    notifies.push(AnimNotifyEvent { time_s: 0.40, kind: AnimNotifyKind::DustBurst { socket: "blade_tip".to_string(), intensity: 0.55 } });
    notifies.push(foot_plant(0.42, FootSide::Left, 1.0));
    let locks = vec![
        foot_lock(FootId::Left, 0.0, 0.22),
        foot_lock(FootId::Left, 0.44, duration),
        foot_lock(FootId::Right, 0.0, duration),
    ];
    bake_pose_clip(skel, "riposte_lunge_thrust", duration, false, 30.0, &pose_fn, root, notifies, locks, true)
}

fn build_stagger(skel: &Skeleton, rig: &WarriorRig) -> Clip {
    let duration = 0.95f32;
    let pose_fn = |t: f32| -> Pose {
        let impact = curve1(&[(0.0, 0.0), (0.06, 1.0), (0.22, 0.55), (0.48, 0.15), (0.72, 0.0), (0.95, 0.0)], t);
        let step = smoothstep01((t - 0.14) / 0.20) * (1.0 - smoothstep01((t - 0.78) / 0.16));
        let mut p = WPose::guard();
        p.pelvis_pos = Vec3::new(-0.02 * impact, -0.085 - 0.08 * impact, 0.06 * impact);
        p.pelvis_rot = rot_xyz(0.15 * impact, -0.10 + 0.10 * impact, 0.08 * impact);
        p.spine = rot_xyz(-0.06 + 0.30 * impact, -0.07 + 0.16 * impact, 0.10 * impact);
        p.chest = rot_xyz(-0.05 + 0.32 * impact, 0.03 + 0.18 * impact, 0.08 * impact);
        p.neck = rot_xyz(0.04 + 0.25 * impact, 0.09 - 0.08 * impact, 0.0);
        p.head = rot_xyz(0.02 + 0.35 * impact, 0.10 - 0.12 * impact, 0.0);
        p.foot_r = Vec3::new(0.20, 0.09, 0.14 + 0.32 * step);
        p.toe_r = 0.20 * step;
        p.grip = Vec3::new(0.055 + 0.03 * impact, 1.25 - 0.06 * impact, -0.30 + 0.05 * impact);
        p.sword_rot = sword_rot(-0.35 + 0.20 * impact, 1.05 + 0.25 * impact, 0.55 + 0.15 * impact);
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 90.0, |t| {
        let z = if t < 0.05 {
            0.0
        } else if t < 0.30 {
            0.55 * smoothstep01((t - 0.05) / 0.25)
        } else {
            0.55
        };
        RootKey::new(t, Vec3::new(0.0, 0.0, z), 0.0)
    });
    let mut notifies = vec![
        audio(0.02, "stagger_grunt", 0.9),
        camera(0.03, 0.38),
        foot_plant(0.32, FootSide::Right, 0.9),
        AnimNotifyEvent { time_s: 0.03, kind: AnimNotifyKind::HitStop { duration_s: 0.04 } },
    ];
    notifies.extend(cancel_window(0.55, 0.90));
    let locks = vec![
        foot_lock(FootId::Left, 0.0, 0.18),
        foot_lock(FootId::Left, 0.38, duration),
        foot_lock(FootId::Right, 0.0, 0.08),
        foot_lock(FootId::Right, 0.32, duration),
    ];
    bake_pose_clip(skel, "hit_stagger_heavy", duration, false, 30.0, &pose_fn, root, notifies, locks, true)
}

/// Build the complete built-in warrior skill library on `skeleton`.
pub fn build_all(skeleton: &Skeleton) -> Vec<Clip> {
    let rig = WarriorRig::new(skeleton);
    vec![
        build_guard_idle(skeleton, &rig),
        build_strafe(skeleton, &rig, true),
        build_strafe(skeleton, &rig, false),
        build_walk_forward(skeleton, &rig),
        build_sprint_forward(skeleton, &rig),
        build_combo_1(skeleton, &rig),
        build_combo_2(skeleton, &rig),
        build_combo_3(skeleton, &rig),
        build_dodge(skeleton, &rig, true),
        build_dodge(skeleton, &rig, false),
        build_parry(skeleton, &rig),
        build_riposte(skeleton, &rig),
        build_stagger(skeleton, &rig),
    ]
}

/// Names of every built-in warrior clip, in `build_all` order.
pub const WARRIOR_CLIP_NAMES: [&str; 13] = [
    "guard_idle",
    "strafe_left",
    "strafe_right",
    "walk_forward",
    "sprint_forward",
    "combo_1_diagonal_cleave",
    "combo_2_rising_backhand",
    "combo_3_lions_claw_flip",
    "dodge_roll_forward",
    "dodge_roll_side",
    "parry_deflect",
    "riposte_lunge_thrust",
    "hit_stagger_heavy",
];

