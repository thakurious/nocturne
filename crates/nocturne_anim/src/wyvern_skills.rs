//! Built-in Abyssal Stag-Wyvern boss skill library (74-bone winged quadruped
//! `Skeleton::winged_quadruped_wyvern()` template).

use nocturne_core::{Quat, Vec3};
use nocturne_rig::Skeleton;

use crate::clip::{Clip, RootKey, RootMotionTrack};
use crate::ik::{clamp_joint_limit, fk_globals, solve_two_bone_ik_hinge};
use crate::pose::{AnimNotifyEvent, AnimNotifyKind, FootId, FootSide, Pose};
use crate::skill_compiler::{bake_pose_clip, curve1, foot_lock, rot_xyz, smoothstep01, window_notifies};

const FOOT_ORDER: [FootId; 4] = [FootId::FrontLeft, FootId::FrontRight, FootId::HindLeft, FootId::HindRight];
const CLAW_COLOR: [f32; 3] = [0.78, 0.42, 1.0];

fn tail_q(yaw: f32, pitch: f32) -> Quat {
    rot_xyz(pitch, yaw, 0.0)
}

fn wing_quat(sign: f32, raise: f32, sweep_back: f32, fold: f32, elbow_extra: f32, wrist_extra: f32, tip_extra: f32) -> [Quat; 4] {
    let shoulder = (Quat::from_rotation_y(-sign * sweep_back) * Quat::from_rotation_z(sign * raise)).normalize();
    let elbow = (Quat::from_rotation_z(sign * raise * 0.18)
        * Quat::from_rotation_y(-sign * (sweep_back * 0.35 + fold * 1.05 + elbow_extra)))
        .normalize();
    let wrist = (Quat::from_rotation_z(sign * raise * 0.10)
        * Quat::from_rotation_y(-sign * (fold * 0.85 + wrist_extra)))
        .normalize();
    let tip = Quat::from_rotation_y(-sign * (fold * 0.42 + tip_extra)).normalize();
    [shoulder, elbow, wrist, tip]
}

#[derive(Clone, Copy, Debug)]
struct WVPose {
    pelvis_pos: Vec3,
    pelvis_rot: Quat,
    spine: [Quat; 4],
    neck: [Quat; 3],
    head: Quat,
    jaw: Quat,
    feet: [Vec3; 4],
    foot_rots: [Quat; 4],
    toe_curl: [f32; 4],
    wing_l: [Quat; 4],
    wing_r: [Quat; 4],
    tail: [Quat; 8],
}

struct WyvernRig<'a> {
    skel: &'a Skeleton,
    pelvis: usize,
    spine: [usize; 4],
    neck: [usize; 3],
    head: usize,
    jaw: usize,
    leg_root: [usize; 4],
    leg_mid: [usize; 4],
    leg_tip: [usize; 4],
    leg_toe: [usize; 4],
    leg_claw: [usize; 4],
    foot_bind: [Vec3; 4],
    wings_l: [usize; 4],
    wings_r: [usize; 4],
    tail: [usize; 8],
}

impl<'a> WyvernRig<'a> {
    fn new(skel: &'a Skeleton) -> Self {
        let idx = |n: &str| skel.joint_index(n).unwrap_or(0);
        let labels = ["front_l", "front_r", "hind_l", "hind_r"];
        let mut leg_root = [0usize; 4];
        let mut leg_mid = [0usize; 4];
        let mut leg_tip = [0usize; 4];
        let mut leg_toe = [0usize; 4];
        let mut leg_claw = [0usize; 4];
        for (i, label) in labels.iter().enumerate() {
            leg_root[i] = idx(&format!("thigh_{label}"));
            leg_mid[i] = idx(&format!("shin_{label}"));
            leg_tip[i] = idx(&format!("foot_{label}"));
            leg_toe[i] = idx(&format!("toe_{label}"));
            leg_claw[i] = idx(&format!("claw_{label}"));
        }
        let bind = skel.bind_positions();
        let mut foot_bind = [Vec3::ZERO; 4];
        for (i, label) in labels.iter().enumerate() {
            foot_bind[i] = bind[idx(&format!("foot_{label}"))];
        }
        Self {
            skel,
            pelvis: idx("pelvis"),
            spine: [idx("spine_0"), idx("spine_1"), idx("spine_2"), idx("chest")],
            neck: [idx("neck_0"), idx("neck_1"), idx("neck_2")],
            head: idx("head"),
            jaw: idx("jaw"),
            leg_root,
            leg_mid,
            leg_tip,
            leg_toe,
            leg_claw,
            foot_bind,
            wings_l: [
                idx("wing_shoulder_l"),
                idx("wing_elbow_l"),
                idx("wing_wrist_l"),
                idx("wing_tip_l"),
            ],
            wings_r: [
                idx("wing_shoulder_r"),
                idx("wing_elbow_r"),
                idx("wing_wrist_r"),
                idx("wing_tip_r"),
            ],
            tail: [
                idx("tail_0"),
                idx("tail_1"),
                idx("tail_2"),
                idx("tail_3"),
                idx("tail_4"),
                idx("tail_5"),
                idx("tail_6"),
                idx("tail_7"),
            ],
        }
    }

    fn base_pose(&self) -> WVPose {
        let fly = wing_quat(-1.0, 0.12, 0.25, 1.0, 0.0, 0.0, 0.0);
        let fry = wing_quat(1.0, 0.12, 0.25, 1.0, 0.0, 0.0, 0.0);
        WVPose {
            pelvis_pos: Vec3::new(0.0, -0.10, 0.0),
            pelvis_rot: rot_xyz(0.02, 0.0, 0.0),
            spine: [
                rot_xyz(0.04, 0.0, 0.0),
                rot_xyz(0.03, 0.0, 0.0),
                rot_xyz(0.01, 0.0, 0.0),
                rot_xyz(0.02, 0.0, 0.0),
            ],
            neck: [rot_xyz(-0.03, 0.0, 0.0), rot_xyz(-0.03, 0.0, 0.0), rot_xyz(0.02, 0.0, 0.0)],
            head: rot_xyz(-0.12, 0.0, 0.0),
            jaw: Quat::from_rotation_x(-0.10),
            feet: self.foot_bind,
            foot_rots: [Quat::IDENTITY; 4],
            toe_curl: [0.0; 4],
            wing_l: fly,
            wing_r: fry,
            tail: [
                tail_q(0.06, 0.04),
                tail_q(0.06, 0.04),
                tail_q(0.05, 0.03),
                tail_q(0.04, 0.03),
                tail_q(0.03, 0.02),
                tail_q(0.02, 0.02),
                tail_q(0.01, 0.01),
                tail_q(0.0, 0.01),
            ],
        }
    }

    fn solve_leg(&self, pose: &mut Pose, leg: usize, target: Vec3, foot_rot_world: Quat, toe_curl: f32) {
        let root = self.leg_root[leg];
        let mid = self.leg_mid[leg];
        let tip = self.leg_tip[leg];
        let pole_offset = if leg < 2 {
            Vec3::new(0.0, 0.14, 0.60)
        } else {
            Vec3::new(0.0, 0.14, -0.60)
        };
        let _ = solve_two_bone_ik_hinge(
            pose,
            self.skel,
            root,
            mid,
            tip,
            target,
            target + pole_offset,
            Vec3::X,
            -1.0,
            2.12,
        );
        let globals = fk_globals(self.skel, &pose.locals);
        if let Some(parent) = self.skel.joints[tip].parent {
            let parent_rot = globals[parent].to_scale_rotation_translation().1;
            let local_full = (parent_rot.conjugate() * foot_rot_world).normalize();
            pose.locals[tip].rot = clamp_joint_limit(self.skel, tip, local_full);
        }
        let toe = self.leg_toe[leg];
        let claw = self.leg_claw[leg];
        let bind_toe = self.skel.joints[toe].bind_local.rot;
        pose.locals[toe].rot = clamp_joint_limit(self.skel, toe, (bind_toe * Quat::from_rotation_x(toe_curl)).normalize());
        let bind_claw = self.skel.joints[claw].bind_local.rot;
        pose.locals[claw].rot = clamp_joint_limit(self.skel, claw, (bind_claw * Quat::from_rotation_x(toe_curl * 0.8)).normalize());
    }

    fn build(&self, p: &WVPose) -> Pose {
        let skel = self.skel;
        let mut pose = Pose::bind_pose(skel);
        pose.locals[self.pelvis].pos = skel.joints[self.pelvis].bind_local.pos + p.pelvis_pos;
        pose.locals[self.pelvis].rot = (skel.joints[self.pelvis].bind_local.rot * p.pelvis_rot).normalize();
        for i in 0..4 {
            let j = self.spine[i];
            pose.locals[j].rot = (skel.joints[j].bind_local.rot * p.spine[i]).normalize();
        }
        for i in 0..3 {
            let j = self.neck[i];
            pose.locals[j].rot = (skel.joints[j].bind_local.rot * p.neck[i]).normalize();
        }
        pose.locals[self.head].rot = (skel.joints[self.head].bind_local.rot * p.head).normalize();
        pose.locals[self.jaw].rot = (skel.joints[self.jaw].bind_local.rot * p.jaw).normalize();
        for i in 0..4 {
            let jl = self.wings_l[i];
            pose.locals[jl].rot = (skel.joints[jl].bind_local.rot * p.wing_l[i]).normalize();
            let jr = self.wings_r[i];
            pose.locals[jr].rot = (skel.joints[jr].bind_local.rot * p.wing_r[i]).normalize();
        }
        for i in 0..8 {
            let j = self.tail[i];
            pose.locals[j].rot = (skel.joints[j].bind_local.rot * p.tail[i]).normalize();
        }
        for leg in 0..4 {
            self.solve_leg(&mut pose, leg, p.feet[leg], p.foot_rots[leg], p.toe_curl[leg]);
        }
        pose
    }
}

fn audio(t: f32, tag: &str, intensity: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::AudioCue { tag: tag.to_string(), intensity } }
}
fn camera(t: f32, trauma: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::CameraShake { trauma } }
}
fn dust(t: f32, socket: &str, intensity: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::DustBurst { socket: socket.to_string(), intensity } }
}
fn hitstop(t: f32, duration_s: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::HitStop { duration_s } }
}
fn foot_plant(t: f32, foot: FootSide, intensity: f32) -> AnimNotifyEvent {
    AnimNotifyEvent { time_s: t, kind: AnimNotifyKind::FootPlant { foot, intensity } }
}
fn cancel_window(t_on: f32, t_off: f32) -> Vec<AnimNotifyEvent> {
    vec![
        AnimNotifyEvent { time_s: t_on, kind: AnimNotifyKind::ComboCancelWindow { active: true } },
        AnimNotifyEvent { time_s: t_off, kind: AnimNotifyKind::ComboCancelWindow { active: false } },
    ]
}
fn claw_window(t_on: f32, t_off: f32, id: u16, sockets: (&str, &str)) -> Vec<AnimNotifyEvent> {
    window_notifies(t_on, t_off, Some(id), sockets, Some(CLAW_COLOR), 1.15)
}

fn build_prowl_idle(skel: &Skeleton, rig: &WyvernRig) -> Clip {
    let duration = 2.8f32;
    let pose_fn = |t: f32| -> Pose {
        let w = t / duration * std::f32::consts::TAU;
        let mut p = rig.base_pose();
        p.pelvis_pos = Vec3::new(0.015 * w.sin(), -0.135 + 0.01 * (2.0 * w).sin(), 0.0);
        p.pelvis_rot = rot_xyz(0.03 + 0.015 * (2.0 * w).sin(), 0.05 * w.sin(), 0.015 * (w + 0.5).sin());
        let breathe = 0.025 * (2.0 * w + 0.3).sin();
        p.spine = [
            rot_xyz(0.05 + breathe * 0.35, 0.05 * (w - 0.10).sin(), 0.015 * (w * 2.0).sin()),
            rot_xyz(0.02 + breathe * 0.45, 0.06 * (w - 0.28).sin(), 0.01 * (w * 2.0 + 0.4).sin()),
            rot_xyz(0.01 + breathe * 0.6, 0.05 * (w - 0.48).sin(), 0.01 * (w * 2.0 + 0.8).sin()),
            rot_xyz(0.02 + breathe, 0.04 * (w - 0.65).sin(), 0.0),
        ];
        p.neck = [
            rot_xyz(-0.04, 0.18 * (w - 0.25).sin(), 0.0),
            rot_xyz(-0.02, 0.20 * (w - 0.50).sin(), 0.0),
            rot_xyz(0.03, 0.18 * (w - 0.75).sin(), 0.0),
        ];
        p.head = rot_xyz(-0.14 + 0.025 * (2.0 * w).sin(), -0.28 * (w - 0.82).sin(), 0.04 * (w * 2.0).sin());
        p.jaw = Quat::from_rotation_x(-0.12 - 0.06 * (2.0 * w + 0.4).sin());
        // Folded wings breathe subtly.
        let flutter = 0.035 * (w * 2.0 + 0.8).sin();
        p.wing_l = wing_quat(-1.0, 0.14 + flutter, 0.30, 1.0, 0.0, flutter, 0.0);
        p.wing_r = wing_quat(1.0, 0.14 + flutter, 0.30, 1.0, 0.0, flutter, 0.0);
        // Sinuous counter-balancing tail wave.
        for i in 0..8 {
            let fi = i as f32;
            let yaw = 0.12 + 0.15 * (w - fi * 0.34).sin() + 0.03 * fi * 0.15;
            let pitch = 0.05 + 0.035 * (w * 2.0 - fi * 0.28).sin();
            p.tail[i] = tail_q(yaw, pitch);
        }
        rig.build(&p)
    };
    let locks = vec![
        foot_lock(FootId::FrontLeft, 0.0, duration),
        foot_lock(FootId::FrontRight, 0.0, duration),
        foot_lock(FootId::HindLeft, 0.0, duration),
        foot_lock(FootId::HindRight, 0.0, duration),
    ];
    let notifies = vec![
        audio(0.0, "wyvern_prowl_breath", 0.35),
        audio(1.4, "wyvern_prowl_breath", 0.35),
        AnimNotifyEvent { time_s: 0.9, kind: AnimNotifyKind::FootPlant { foot: FootSide::Left, intensity: 0.15 } },
    ];
    bake_pose_clip(skel, "prowl_idle", duration, true, 30.0, &pose_fn, RootMotionTrack::new(duration), notifies, locks, false)
}

fn build_stalk_circle(skel: &Skeleton, rig: &WyvernRig) -> Clip {
    let duration = 2.4f32;
    let radius = 0.52f32;
    let gait_cycles = 3.0f32;
    let pose_fn = |t: f32| -> Pose {
        let phase = t / duration * std::f32::consts::TAU;
        let w = phase;
        let gphase = (t / duration * gait_cycles).fract();
        let mut p = rig.base_pose();
        p.pelvis_pos = Vec3::new(0.03 * (phase * 2.0).sin(), -0.145 + 0.018 * (gphase * 2.0 * std::f32::consts::TAU).cos(), 0.0);
        p.pelvis_rot = rot_xyz(0.04, 0.08 * (phase * 2.0).sin(), 0.04 * (phase * 2.0 + 0.6).sin());
        p.spine = [
            rot_xyz(0.04, 0.07 * (w - 0.1).sin(), 0.06 * (phase * 2.0).sin()),
            rot_xyz(0.02, 0.08 * (w - 0.28).sin(), 0.04 * (phase * 2.0 + 0.4).sin()),
            rot_xyz(0.02, 0.07 * (w - 0.48).sin(), 0.02 * (phase * 2.0 + 0.8).sin()),
            rot_xyz(0.03, 0.05 * (w - 0.65).sin(), 0.0),
        ];
        p.neck = [
            rot_xyz(-0.03, 0.22 * (w - 0.25).sin(), 0.0),
            rot_xyz(-0.02, 0.24 * (w - 0.50).sin(), 0.0),
            rot_xyz(0.02, 0.20 * (w - 0.75).sin(), 0.0),
        ];
        p.head = rot_xyz(-0.16, -0.32 * (w - 0.85).sin(), 0.05 * (phase * 2.0).sin());
        p.jaw = Quat::from_rotation_x(-0.18 - 0.05 * (2.0 * w).sin());
        let beat = 0.08 * (phase * 2.0).sin();
        p.wing_l = wing_quat(-1.0, 0.25 + beat, 0.28, 0.85, 0.0, 0.05, 0.0);
        p.wing_r = wing_quat(1.0, 0.25 + beat, 0.28, 0.85, 0.0, 0.05, 0.0);
        for i in 0..8 {
            let fi = i as f32;
            let yaw = 0.10 + 0.20 * (w * 2.0 - fi * 0.32).sin();
            let pitch = 0.06 + 0.04 * (w * 2.0 - fi * 0.24).cos();
            p.tail[i] = tail_q(yaw, pitch);
        }
        // Diagonal walking pairs: FL+HR (phase 0), FR+HL (phase 0.5).
        let stance = 0.45f32;
        for (leg, offset) in [(0usize, 0.0f32), (1, 0.5), (2, 0.5), (3, 0.0)] {
            let p_local = (gphase + offset).rem_euclid(1.0);
            let base = rig.foot_bind[leg];
            let (dz, lift) = if p_local < stance {
                let u = p_local / stance;
                (-0.19 + 0.38 * u, 0.0)
            } else {
                let s = (p_local - stance) / (1.0 - stance);
                (0.19 - 0.38 * smoothstep01(s), 0.13 * (s * std::f32::consts::PI).sin())
            };
            p.feet[leg] = Vec3::new(base.x, base.y + lift, base.z + dz);
            p.toe_curl[leg] = if lift > 0.04 { -0.35 } else { 0.0 };
        }
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 120.0, |t| {
        let phi = t / duration * std::f32::consts::TAU;
        let x = -radius * (1.0 - phi.cos());
        let z = -radius * phi.sin();
        RootKey::new(t, Vec3::new(x, 0.0, z), phi)
    });
    let mut notifies = vec![
        audio(0.0, "wyvern_stalk_growl", 0.3),
        audio(1.2, "wyvern_stalk_growl", 0.3),
    ];
    let mut locks = Vec::new();
    let step_dur = duration / gait_cycles;
    for cycle in 0..gait_cycles as usize {
        let base_t = cycle as f32 * step_dur;
        let t_a = base_t;
        let t_a_end = base_t + 0.45 * step_dur;
        let t_b = base_t + 0.5 * step_dur;
        let t_b_end = base_t + 0.95 * step_dur;
        notifies.push(foot_plant(t_a, FootSide::Left, 0.35));
        notifies.push(foot_plant(t_b, FootSide::Right, 0.35));
        locks.push(foot_lock(FootId::FrontLeft, t_a, t_a_end));
        locks.push(foot_lock(FootId::HindRight, t_a, t_a_end));
        locks.push(foot_lock(FootId::FrontRight, t_b, t_b_end));
        locks.push(foot_lock(FootId::HindLeft, t_b, t_b_end));
    }
    bake_pose_clip(skel, "stalk_circle", duration, true, 30.0, &pose_fn, root, notifies, locks, false)
}

fn build_rear_double_claw(skel: &Skeleton, rig: &WyvernRig) -> Clip {
    let duration = 1.9f32;
    let pose_fn = |t: f32| -> Pose {
        let rear = curve1(&[(0.0, 0.0), (0.28, 0.65), (0.56, 1.0), (0.72, 0.70), (0.92, 0.52), (1.20, 0.46), (1.48, 0.15), (1.9, 0.0)], t);
        let slam_r = curve1(&[(0.0, 0.0), (0.50, 0.0), (0.60, 0.45), (0.70, 0.92), (0.77, 1.0), (1.0, 1.0), (1.12, 0.85), (1.9, 0.75)], t);
        let rend_l = curve1(&[(0.0, 0.0), (0.84, 0.0), (0.96, 0.55), (1.10, 0.95), (1.17, 1.0), (1.35, 1.0), (1.55, 0.85), (1.9, 0.80)], t);
        let mut p = rig.base_pose();
        let sway = curve1(&[(0.0, 0.0), (0.56, -0.10), (0.78, 0.16), (1.0, -0.26), (1.17, 0.28), (1.5, 0.02), (1.9, 0.0)], t);
        p.pelvis_pos = Vec3::new(curve1(&[(0.0, 0.0), (0.56, -0.02), (0.78, 0.03), (1.17, -0.02), (1.9, 0.0)], t), -0.10 - 0.03 * rear + 0.04 * slam_r * (1.0 - smoothstep01((t - 0.78) / 0.2)), curve1(&[(0.0, 0.0), (0.40, 0.14), (0.56, 0.18), (0.80, 0.10), (1.16, 0.10), (1.48, 0.04), (1.9, 0.0)], t));
        p.pelvis_rot = rot_xyz(0.12 * rear + 0.03, sway * 0.34, sway * 0.22);
        p.spine = [
            rot_xyz(0.145 * rear + 0.02, sway * 0.44, sway * 0.20),
            rot_xyz(0.155 * rear + 0.02, sway * 0.44, sway * 0.15),
            rot_xyz(0.145 * rear + 0.02, sway * 0.40, sway * 0.12),
            rot_xyz(0.135 * rear + 0.02 - 0.10 * smoothstep01((t - 0.56) / 0.18) * (1.0 - smoothstep01((t - 1.30) / 0.28)) + 0.06 * rend_l * 0.2, sway * 0.35, sway * 0.08),
        ];
        p.neck = [
            rot_xyz(-0.09 * rear + 0.04 * slam_r, -sway * 0.30, 0.0),
            rot_xyz(-0.06 * rear + 0.04 * slam_r, -sway * 0.35, 0.0),
            rot_xyz(0.04 - 0.07 * rear - 0.04 * rend_l, -sway * 0.30, 0.0),
        ];
        p.head = rot_xyz(-0.10 - 0.10 * rear - 0.08 * slam_r + 0.06 * rend_l, -sway * 0.25, 0.0);
        let roar = curve1(&[(0.0, 0.08), (0.22, 0.52), (0.48, 0.60), (0.68, 0.15), (0.80, 0.08), (0.98, 0.56), (1.22, 0.35), (1.55, 0.10), (1.9, 0.08)], t);
        p.jaw = Quat::from_rotation_x(-roar);
        let flare = curve1(&[(0.0, 0.14), (0.16, 0.82), (0.36, 1.28), (0.56, 1.22), (0.78, 0.92), (1.02, 1.12), (1.35, 0.72), (1.65, 0.25), (1.9, 0.14)], t);
        let fold = curve1(&[(0.0, 1.0), (0.22, 0.34), (0.56, 0.20), (1.05, 0.26), (1.42, 0.72), (1.9, 1.0)], t);
        let sweep = curve1(&[(0.0, 0.30), (0.35, 0.08), (1.0, 0.12), (1.5, 0.26), (1.9, 0.30)], t);
        let flap = 0.08 * (t * 7.0).sin() * (1.0 - fold);
        p.wing_l = wing_quat(-1.0, flare + flap, sweep, fold, 0.0, 0.0, 0.0);
        p.wing_r = wing_quat(1.0, flare - flap, sweep, fold, 0.0, 0.0, 0.0);
        for i in 0..8 {
            let fi = i as f32;
            let lag = fi * 0.025;
            let y = curve1(&[(0.0, 0.05), (0.42, 0.28), (0.58, 0.15), (0.80, -0.30), (1.16, 0.34), (1.52, 0.10), (1.9, 0.05)], t - lag);
            let pt = curve1(&[(0.0, 0.04), (0.42, -0.20), (0.80, 0.13), (1.18, -0.08), (1.6, 0.04), (1.9, 0.04)], t - lag);
            p.tail[i] = tail_q(y * (0.45 + 0.075 * fi), pt * (0.5 + 0.08 * fi));
        }
        // Front scythe-claws: bind ground -> raised -> right slam plant -> left cross plant.
        let raised_l = Vec3::new(-0.27, 1.16, -0.42);
        let raised_r = Vec3::new(0.27, 1.12, -0.44);
        let slam_r_pos = Vec3::new(0.21, 0.38, -0.44);
        let cross_l_pos = Vec3::new(0.02, 0.38, -0.38);
        for (i, _) in FOOT_ORDER.iter().enumerate() {
            match i {
                0 => {
                    // left front paw
                    let bind = rig.foot_bind[0];
                    let lift = smoothstep01((t - 0.20) / 0.22);
                    let mut pos = bind.lerp(raised_l, lift);
                    let down = smoothstep01((t - 0.98) / 0.16);
                    pos = pos.lerp(cross_l_pos, down);
                    p.feet[0] = pos;
                    p.foot_rots[0] = Quat::from_rotation_x(-0.22 * (lift - down));
                    p.toe_curl[0] = -0.45 * lift * (1.0 - down);
                }
                1 => {
                    // right front paw
                    let bind = rig.foot_bind[1];
                    let lift = smoothstep01((t - 0.20) / 0.22) * (1.0 - smoothstep01((t - 0.50) / 0.12));
                    let mut pos = bind.lerp(raised_r, lift);
                    let down = smoothstep01((t - 0.52) / 0.21);
                    pos = pos.lerp(slam_r_pos, down);
                    p.feet[1] = pos;
                    p.foot_rots[1] = Quat::from_rotation_x(-0.20 * (lift - down));
                    p.toe_curl[1] = -0.45 * lift * (1.0 - down);
                }
                _ => {
                    p.feet[i] = rig.foot_bind[i];
                    p.foot_rots[i] = Quat::IDENTITY;
                    p.toe_curl[i] = 0.0;
                }
            }
        }
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 90.0, |t| {
        let z = -0.12 * smoothstep01((t - 0.36) / 0.42);
        RootKey::new(t, Vec3::new(0.0, 0.0, z), 0.0)
    });
    let mut notifies = claw_window(0.52, 0.84, 10, ("claw_front_r", "claw_front_r_tip"));
    notifies.extend(claw_window(0.90, 1.24, 11, ("claw_front_l", "claw_front_l_tip")));
    notifies.extend(cancel_window(1.28, 1.84));
    notifies.push(audio(0.10, "wyvern_rear_roar", 0.95));
    notifies.push(audio(0.64, "wyvern_claw_slam", 1.0));
    notifies.push(audio(0.94, "wyvern_claw_rend", 1.0));
    notifies.push(camera(0.80, 0.48));
    notifies.push(hitstop(0.80, 0.045));
    notifies.push(dust(0.80, "claw_front_r", 0.85));
    notifies.push(camera(1.18, 0.52));
    notifies.push(hitstop(1.18, 0.048));
    notifies.push(dust(1.18, "claw_front_l", 0.9));
    notifies.push(foot_plant(0.80, FootSide::Right, 0.9));
    notifies.push(foot_plant(1.18, FootSide::Left, 0.9));
    let locks = vec![
        foot_lock(FootId::HindLeft, 0.0, duration),
        foot_lock(FootId::HindRight, 0.0, duration),
        foot_lock(FootId::FrontLeft, 0.0, 0.12),
        foot_lock(FootId::FrontRight, 0.0, 0.12),
        foot_lock(FootId::FrontRight, 0.80, duration),
        foot_lock(FootId::FrontLeft, 1.22, duration),
    ];
    bake_pose_clip(skel, "rear_double_claw_combo", duration, false, 30.0, &pose_fn, root, notifies, locks, false)
}

fn build_whip_tail_spin(skel: &Skeleton, rig: &WyvernRig) -> Clip {
    let duration = 1.55f32;
    let pose_fn = |t: f32| -> Pose {
        let spin_lift = smoothstep01((t - 0.28) / 0.12) * (1.0 - smoothstep01((t - 0.90) / 0.14));
        let spin_yaw = curve1(&[(0.0, 0.0), (0.28, -0.25), (0.40, -0.55), (0.68, 0.15), (0.95, 0.32), (1.20, 0.05), (1.55, 0.0)], t);
        let mut p = rig.base_pose();
        p.pelvis_pos = Vec3::new(0.0, -0.11 - 0.08 * spin_lift, 0.0);
        p.pelvis_rot = rot_xyz(0.03 + 0.02 * spin_lift, spin_yaw * 0.45, spin_yaw * 0.25);
        let w = (t * 9.0).sin() * spin_lift * 0.10;
        p.spine = [
            rot_xyz(0.04, spin_yaw * 0.55 + w * 0.2, spin_yaw * 0.18),
            rot_xyz(0.02, spin_yaw * 0.60, spin_yaw * 0.14),
            rot_xyz(0.01, spin_yaw * 0.65, spin_yaw * 0.10),
            rot_xyz(-0.02, spin_yaw * 0.70, spin_yaw * 0.06),
        ];
        p.neck = [
            rot_xyz(-0.04, -spin_yaw * 0.35, 0.0),
            rot_xyz(-0.02, -spin_yaw * 0.45, 0.0),
            rot_xyz(0.02, -spin_yaw * 0.40, 0.0),
        ];
        p.head = rot_xyz(-0.12 + 0.08 * spin_lift, -spin_yaw * 0.30, 0.0);
        p.jaw = Quat::from_rotation_x(-(0.18 + 0.30 * spin_lift));
        // Wings half spread for centrifugal balance.
        let spread = curve1(&[(0.0, 0.14), (0.24, 0.75), (0.50, 1.05), (0.90, 0.95), (1.15, 0.42), (1.55, 0.14)], t);
        let fold = curve1(&[(0.0, 1.0), (0.26, 0.45), (0.95, 0.40), (1.3, 0.86), (1.55, 1.0)], t);
        let sweep = curve1(&[(0.0, 0.30), (0.30, 0.10), (0.95, 0.12), (1.55, 0.30)], t);
        let beat = 0.14 * (t * 8.0).sin() * spin_lift;
        p.wing_l = wing_quat(-1.0, spread + beat, sweep, fold, 0.0, 0.0, 0.0);
        p.wing_r = wing_quat(1.0, spread - beat, sweep, fold, 0.0, 0.0, 0.0);
        // Progressive whip wave lag down tail_0..tail_7.
        for i in 0..8 {
            let fi = i as f32;
            let lag = fi * 0.032;
            let base_keys: [(f32, f32); 8] = [
                (0.0, 0.05),
                (0.24, -0.62),
                (0.36, -0.35),
                (0.52, -0.78),
                (0.66, 0.15),
                (0.80, 0.88),
                (1.02, 0.38),
                (1.55, 0.05),
            ];
            let yaw = curve1(&base_keys, t - lag) * (0.68 + 0.035 * fi) + 0.10 * fi * 0.15;
            let pitch = 0.06 + 0.10 * (t * 8.0 - fi * 0.45).sin() * spin_lift - 0.04 * fi * 0.15;
            p.tail[i] = tail_q(yaw, pitch);
        }
        // Hind legs pivot; front legs lift and tuck during the spin.
        for i in 0..4 {
            if i < 2 {
                let sign = if i == 0 { -1.0 } else { 1.0 };
                let lifted = Vec3::new(sign * 0.32, 0.72, -0.16);
                p.feet[i] = rig.foot_bind[i].lerp(lifted, spin_lift);
                p.foot_rots[i] = Quat::from_rotation_x(-0.45 * spin_lift);
                p.toe_curl[i] = -0.35 * spin_lift;
            } else {
                p.feet[i] = rig.foot_bind[i];
                p.foot_rots[i] = Quat::IDENTITY;
                p.toe_curl[i] = 0.0;
            }
        }
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 120.0, |t| {
        let u = smoothstep01((t - 0.28) / 0.68);
        let yaw = 1.5 * std::f32::consts::PI * u;
        let x = 0.10 * (u * std::f32::consts::PI).sin();
        let z = -0.10 * (u * std::f32::consts::PI).sin();
        RootKey::new(t, Vec3::new(x, 0.0, z), yaw)
    });
    let mut notifies = vec![
        audio(0.02, "wyvern_tail_coil", 0.6),
        audio(0.34, "wyvern_tail_whip", 1.0),
        camera(0.62, 0.38),
        hitstop(0.62, 0.05),
        dust(0.62, "tail_tip", 0.75),
        dust(0.88, "tail_tip", 0.6),
    ];
    notifies.extend(claw_window(0.36, 0.94, 12, ("tail_0", "tail_tip")));
    notifies.extend(cancel_window(1.14, 1.50));
    notifies.push(foot_plant(0.30, FootSide::Left, 0.7));
    notifies.push(foot_plant(1.04, FootSide::Left, 0.85));
    notifies.push(foot_plant(1.04, FootSide::Right, 0.85));
    let locks = vec![
        foot_lock(FootId::FrontLeft, 0.0, 0.26),
        foot_lock(FootId::FrontRight, 0.0, 0.26),
        foot_lock(FootId::HindLeft, 0.0, 0.26),
        foot_lock(FootId::HindRight, 0.0, 0.26),
        foot_lock(FootId::FrontLeft, 1.04, duration),
        foot_lock(FootId::FrontRight, 1.04, duration),
        foot_lock(FootId::HindLeft, 1.04, duration),
        foot_lock(FootId::HindRight, 1.04, duration),
    ];
    bake_pose_clip(skel, "whip_tail_spin_270", duration, false, 30.0, &pose_fn, root, notifies, locks, false)
}

fn build_wing_leaping_pounce(skel: &Skeleton, rig: &WyvernRig) -> Clip {
    let duration = 1.9f32;
    let pose_fn = |t: f32| -> Pose {
        let air = smoothstep01((t - 0.40) / 0.12) * (1.0 - smoothstep01((t - 1.24) / 0.06));
        let crouch = curve1(&[(0.0, -0.11), (0.32, -0.32), (0.46, -0.04), (0.80, 0.0), (1.05, -0.06), (1.28, -0.34), (1.42, -0.28), (1.7, -0.15), (1.9, -0.11)], t);
        let stretch = curve1(&[(0.0, 0.0), (0.36, 0.55), (0.50, -0.35), (0.85, -0.15), (1.10, 0.25), (1.28, -0.45), (1.48, 0.1), (1.9, 0.0)], t);
        let mut p = rig.base_pose();
        p.pelvis_pos = Vec3::new(0.0, crouch, curve1(&[(0.0, 0.0), (0.32, 0.05), (0.44, -0.06), (1.28, 0.02), (1.9, 0.0)], t));
        p.pelvis_rot = rot_xyz(0.02 + 0.14 * stretch, 0.0, 0.02 * (t * 5.0).sin() * air);
        p.spine = [
            rot_xyz(0.04 + 0.10 * stretch, 0.0, 0.02 * (t * 5.0).sin() * air),
            rot_xyz(0.03 + 0.10 * stretch, 0.0, 0.0),
            rot_xyz(0.02 + 0.10 * stretch, 0.0, 0.0),
            rot_xyz(0.02 + 0.10 * stretch, 0.0, 0.0),
        ];
        let neck_reach = curve1(&[(0.0, 0.0), (0.30, -0.18), (0.50, 0.10), (0.95, 0.25), (1.25, 0.05), (1.42, -0.16), (1.9, 0.0)], t);
        p.neck = [
            rot_xyz(-0.05 + neck_reach, 0.0, 0.0),
            rot_xyz(-0.03 + neck_reach * 0.8, 0.0, 0.0),
            rot_xyz(0.02 + neck_reach * 0.6, 0.0, 0.0),
        ];
        p.head = rot_xyz(-0.10 - neck_reach * 0.4, 0.0, 0.0);
        let jaw = curve1(&[(0.0, 0.08), (0.30, 0.25), (0.50, 0.45), (0.95, 0.60), (1.26, 0.12), (1.45, 0.28), (1.9, 0.08)], t);
        p.jaw = Quat::from_rotation_x(-jaw);
        // Powerful wing beats: raise/fold curves.
        let raise = curve1(&[
            (0.0, 0.14),
            (0.18, 0.95),
            (0.36, 1.35),
            (0.46, -0.42),
            (0.58, -0.30),
            (0.72, 0.95),
            (0.86, -0.36),
            (0.98, 0.75),
            (1.12, 0.20),
            (1.28, 0.95),
            (1.45, 0.35),
            (1.7, 0.16),
            (1.9, 0.14),
        ], t);
        let fold = curve1(&[(0.0, 1.0), (0.18, 0.40), (0.40, 0.12), (1.20, 0.15), (1.42, 0.55), (1.72, 0.95), (1.9, 1.0)], t);
        let sweep = curve1(&[(0.0, 0.30), (0.35, 0.05), (1.15, 0.05), (1.5, 0.24), (1.9, 0.30)], t);
        p.wing_l = wing_quat(-1.0, raise, sweep, fold, 0.0, 0.0, 0.0);
        p.wing_r = wing_quat(1.0, raise, sweep, fold, 0.0, 0.0, 0.0);
        for i in 0..8 {
            let fi = i as f32;
            let yaw = 0.07 + 0.12 * (t * 6.0 - fi * 0.32).sin() * (0.3 + 0.7 * air) + 0.05;
            let pitch = 0.02 - 0.12 * air + 0.06 * (t * 6.0 - fi * 0.25).cos() * air;
            p.tail[i] = tail_q(yaw, pitch);
        }
        // Legs: crouch, launch, talons outstretched, heavy 4-leg landing.
        for i in 0..4 {
            let sign = if i == 0 || i == 2 { -1.0 } else { 1.0 };
            let ground = rig.foot_bind[i];
            let front = i < 2;
            let tuck = if front {
                Vec3::new(sign * 0.20, 0.95, -0.10)
            } else {
                Vec3::new(sign * 0.22, 0.82, 0.82)
            };
            let talons = if front {
                Vec3::new(sign * 0.24, 0.42, -0.82)
            } else {
                Vec3::new(sign * 0.21, 0.40, 0.55)
            };
            let mut pos = ground;
            // Push-off tuck near 0.44..0.56.
            pos = pos.lerp(tuck, smoothstep01((t - 0.40) / 0.14) * (1.0 - smoothstep01((t - 0.58) / 0.16)));
            // Airborne talons out.
            pos = pos.lerp(talons, smoothstep01((t - 0.72) / 0.26) * (1.0 - smoothstep01((t - 1.22) / 0.08)));
            // Landing compression target follows bind ground under root (partial before lock).
            pos = pos.lerp(ground, smoothstep01((t - 1.24) / 0.08));
            p.feet[i] = pos;
            p.foot_rots[i] = Quat::from_rotation_x(-0.55 * air + 0.25 * smoothstep01((t - 1.24) / 0.1));
            p.toe_curl[i] = -0.65 * air + 0.20 * smoothstep01((t - 1.24) / 0.1);
        }
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 150.0, |t| {
        if t < 0.40 {
            RootKey::new(t, Vec3::ZERO, 0.0)
        } else if t <= 1.28 {
            let u = (t - 0.40) / 0.88;
            let z = -6.0 * smoothstep01(u.min(1.0));
            let y = 4.0 * 2.0 * u * (1.0 - u);
            RootKey::new(t, Vec3::new(0.0, y, z), 0.0)
        } else {
            RootKey::new(t, Vec3::new(0.0, 0.0, -6.0), 0.0)
        }
    });
    let mut notifies = claw_window(0.56, 1.30, 13, ("claw_front_l", "claw_front_r"));
    notifies.extend(cancel_window(1.44, 1.84));
    notifies.push(audio(0.36, "wyvern_wing_downbeat", 1.0));
    notifies.push(audio(0.70, "wyvern_wing_downbeat_2", 0.95));
    notifies.push(audio(0.42, "wyvern_pounce_launch", 0.95));
    notifies.push(audio(1.28, "wyvern_pounce_land", 1.0));
    notifies.push(camera(1.28, 0.92));
    notifies.push(hitstop(1.28, 0.06));
    notifies.push(dust(1.28, "saddle", 1.0));
    notifies.push(dust(1.28, "tail_tip", 0.7));
    notifies.push(foot_plant(0.40, FootSide::Left, 0.8));
    notifies.push(foot_plant(1.28, FootSide::Left, 1.0));
    notifies.push(foot_plant(1.28, FootSide::Right, 1.0));
    let locks = vec![
        foot_lock(FootId::FrontLeft, 0.0, 0.38),
        foot_lock(FootId::FrontRight, 0.0, 0.38),
        foot_lock(FootId::HindLeft, 0.0, 0.38),
        foot_lock(FootId::HindRight, 0.0, 0.38),
        foot_lock(FootId::FrontLeft, 1.28, duration),
        foot_lock(FootId::FrontRight, 1.28, duration),
        foot_lock(FootId::HindLeft, 1.28, duration),
        foot_lock(FootId::HindRight, 1.28, duration),
    ];
    bake_pose_clip(skel, "wing_leaping_pounce", duration, false, 30.0, &pose_fn, root, notifies, locks, false)
}

fn build_poise_break_stagger(skel: &Skeleton, rig: &WyvernRig) -> Clip {
    let duration = 1.55f32;
    let pose_fn = |t: f32| -> Pose {
        let recoil = curve1(&[(0.0, 0.0), (0.05, 1.0), (0.20, 0.85), (0.46, 0.45), (0.72, 0.18), (1.0, 0.05), (1.55, 0.0)], t);
        let plant = smoothstep01((t - 0.44) / 0.12);
        let recover = smoothstep01((t - 0.55) / 0.55);
        let mut p = rig.base_pose();
        let wobble = (t * 11.0).sin() * 0.05 * (1.0 - recover) * recoil;
        p.pelvis_pos = Vec3::new(0.02 * wobble, -0.10 - 0.10 * recoil * (1.0 - plant * 0.4), curve1(&[(0.0, 0.0), (0.12, 0.16), (0.48, 0.06), (1.55, 0.0)], t));
        p.pelvis_rot = rot_xyz(0.06 * recoil + wobble, 0.08 * wobble, 0.05 * recoil * (1.0 - recover));
        p.spine = [
            rot_xyz(0.04 + 0.22 * recoil * (1.0 - 0.4 * recover), 0.04 * wobble, 0.10 * recoil * (1.0 - recover)),
            rot_xyz(0.03 + 0.24 * recoil * (1.0 - 0.4 * recover), 0.03 * wobble, 0.12 * recoil * (1.0 - recover)),
            rot_xyz(0.02 + 0.24 * recoil * (1.0 - 0.4 * recover), 0.02 * wobble, 0.10 * recoil * (1.0 - recover)),
            rot_xyz(0.02 + 0.22 * recoil * (1.0 - 0.4 * recover), 0.0, 0.08 * recoil * (1.0 - recover)),
        ];
        p.neck = [
            rot_xyz(-0.04 + 0.28 * recoil, -0.10 * recoil * (1.0 - recover), 0.0),
            rot_xyz(-0.02 + 0.26 * recoil, -0.12 * recoil * (1.0 - recover), 0.0),
            rot_xyz(0.04 + 0.22 * recoil, -0.10 * recoil * (1.0 - recover), 0.0),
        ];
        p.head = rot_xyz(-0.12 + 0.46 * recoil * (1.0 - 0.3 * recover), 0.10 * wobble, 0.08 * recoil * (1.0 - recover));
        let jaw_open = curve1(&[(0.0, 0.1), (0.06, 0.82), (0.28, 0.78), (0.58, 0.48), (0.95, 0.20), (1.55, 0.1)], t);
        p.jaw = Quat::from_rotation_x(-jaw_open);
        // Wings fold defensively around the body, then relax.
        let fold = curve1(&[(0.0, 1.0), (0.10, 1.35), (0.45, 1.30), (0.85, 0.85), (1.25, 1.0), (1.55, 1.0)], t);
        let tuck_raise = curve1(&[(0.0, 0.14), (0.12, -0.05), (0.46, 0.02), (1.0, 0.12), (1.55, 0.14)], t);
        let sweep = curve1(&[(0.0, 0.30), (0.12, 0.52), (0.48, 0.48), (1.0, 0.34), (1.55, 0.30)], t);
        let shield = 0.16 * recoil * (1.0 - recover);
        p.wing_l = wing_quat(-1.0, tuck_raise, sweep, fold.min(1.4), shield, shield * 0.5, 0.0);
        p.wing_r = wing_quat(1.0, tuck_raise, sweep, fold.min(1.4), shield, shield * 0.5, 0.0);
        // Tail curls between legs then lashes out for balance.
        for i in 0..8 {
            let fi = i as f32;
            let lag = fi * 0.02;
            let yaw = curve1(&[(0.0, 0.05), (0.12, -0.18), (0.42, 0.28), (0.78, -0.12), (1.15, 0.06), (1.55, 0.05)], t - lag) * (0.6 + 0.06 * fi);
            let pitch = curve1(&[(0.0, 0.04), (0.12, 0.35), (0.46, 0.18), (0.9, -0.06), (1.55, 0.04)], t - lag) * (0.7 + 0.05 * fi);
            p.tail[i] = tail_q(yaw, pitch);
        }
        // Front legs buckle off the ground, then catch the weight.
        for i in 0..4 {
            if i < 2 {
                let sign = if i == 0 { -1.0 } else { 1.0 };
                let bind = rig.foot_bind[i];
                let buckle = Vec3::new(sign * 0.24, 0.62, -0.42);
                let lift = smoothstep01((t - 0.08) / 0.12) * (1.0 - smoothstep01((t - 0.42) / 0.08));
                p.feet[i] = bind.lerp(buckle, lift);
                p.foot_rots[i] = Quat::from_rotation_x(-0.35 * lift);
                p.toe_curl[i] = -0.30 * lift;
            } else {
                p.feet[i] = rig.foot_bind[i];
                p.foot_rots[i] = Quat::IDENTITY;
                p.toe_curl[i] = 0.0;
            }
        }
        rig.build(&p)
    };
    let root = RootMotionTrack::sampled(duration, 120.0, |t| {
        let z = if t < 0.05 {
            0.0
        } else if t < 0.40 {
            1.1 * smoothstep01((t - 0.05) / 0.35)
        } else {
            1.1
        };
        RootKey::new(t, Vec3::new(0.0, 0.0, z), 0.0)
    });
    let mut notifies = vec![
        audio(0.02, "wyvern_poise_break_roar", 1.0),
        audio(0.95, "wyvern_stagger_recover", 0.6),
        camera(0.02, 0.65),
        hitstop(0.02, 0.035),
        dust(0.50, "saddle", 0.65),
        foot_plant(0.50, FootSide::Left, 0.95),
        foot_plant(0.50, FootSide::Right, 0.95),
    ];
    notifies.extend(cancel_window(1.06, 1.48));
    let locks = vec![
        foot_lock(FootId::FrontLeft, 0.0, 0.12),
        foot_lock(FootId::FrontRight, 0.0, 0.12),
        foot_lock(FootId::HindLeft, 0.0, 0.12),
        foot_lock(FootId::HindRight, 0.0, 0.12),
        foot_lock(FootId::FrontLeft, 0.50, duration),
        foot_lock(FootId::FrontRight, 0.50, duration),
        foot_lock(FootId::HindLeft, 0.50, duration),
        foot_lock(FootId::HindRight, 0.50, duration),
    ];
    bake_pose_clip(skel, "poise_break_stagger", duration, false, 30.0, &pose_fn, root, notifies, locks, false)
}

/// Build the complete built-in Stag-Wyvern skill library on `skeleton`.
pub fn build_all(skeleton: &Skeleton) -> Vec<Clip> {
    let rig = WyvernRig::new(skeleton);
    vec![
        build_prowl_idle(skeleton, &rig),
        build_stalk_circle(skeleton, &rig),
        build_rear_double_claw(skeleton, &rig),
        build_whip_tail_spin(skeleton, &rig),
        build_wing_leaping_pounce(skeleton, &rig),
        build_poise_break_stagger(skeleton, &rig),
    ]
}

/// Names of every built-in wyvern clip, in `build_all` order.
pub const WYVERN_CLIP_NAMES: [&str; 6] = [
    "prowl_idle",
    "stalk_circle",
    "rear_double_claw_combo",
    "whip_tail_spin_270",
    "wing_leaping_pounce",
    "poise_break_stagger",
];
