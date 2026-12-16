//! Focused unit tests for the non-acceptance building blocks of `nocturne_anim`.

use nocturne_core::{Quat, Transform, Vec3};
use nocturne_rig::{JointRole, Skeleton};

use crate::blend::{BlendSpace2D, Inertializer};
use crate::clip::{Clip, RootKey, RootMotionTrack};
use crate::ik::{
    apply_two_handed_weapon_ik, clamp_pose_to_limits, fk_globals, joint_limit_error,
    solve_fabrik, solve_two_bone_ik, SpringBoneChain, SpringBoneConfig, SpringWorld,
    GREATSWORD_HILT_SECONDARY_LOCAL,
};
use crate::pose::{
    lerp_transform, quat_angle, slerp, AnimNotifyEvent, AnimNotifyKind, BoneMask, FootId,
    FootLockInterval, Pose,
};
use crate::retarget::retarget_clip;
use crate::skill_compiler::{
    ComKeyframe, CurvePoint, EffectorArc, EffectorKind, ArcKey, SkillBlueprint, SkillCompiler,
};
use crate::warrior_skills;

fn humanoid() -> Skeleton {
    Skeleton::humanoid_warrior()
}

#[test]
fn pose_lerp_slerp_and_additive_roundtrip() {
    let skel = humanoid();
    let bind = Pose::bind_pose(&skel);
    let mut a = bind.clone();
    let mut b = bind.clone();
    let rot_a = Quat::from_rotation_z(0.4);
    let rot_b = Quat::from_rotation_z(-0.9);
    for i in 0..10 {
        a.locals[i].rot = (bind.locals[i].rot * rot_a).normalize();
        b.locals[i].rot = (bind.locals[i].rot * rot_b).normalize();
        a.locals[i].pos += Vec3::new(0.01 * i as f32, 0.0, 0.0);
    }
    let l = Pose::lerp(&a, &b, 0.5);
    let expected = (bind.locals[0].rot * slerp(rot_a, rot_b, 0.5)).normalize();
    assert!(quat_angle(l.locals[0].rot, expected) < 1e-5);
    // Additive delta against the reference bind pose composes exactly at weight 1.
    let delta = Pose::additive_from_reference(&bind, &a);
    let composed = Pose::apply_additive(&bind, &delta, 1.0);
    for i in 0..a.locals.len() {
        assert!(quat_angle(composed.locals[i].rot, a.locals[i].rot) < 1e-5);
        assert!(composed.locals[i].pos.distance(a.locals[i].pos) < 1e-5);
    }
    // Half-weight additive blend sits halfway along the shortest arc.
    let half = Pose::apply_additive(&bind, &delta, 0.5);
    assert!(quat_angle(half.locals[0].rot, (bind.locals[0].rot * Quat::from_rotation_z(0.2)).normalize()) < 1e-4);
}

#[test]
fn masked_blend_only_touches_upper_body() {
    let skel = humanoid();
    let base = Pose::bind_pose(&skel);
    let mut overlay = base.clone();
    for local in &mut overlay.locals {
        local.rot = (local.rot * Quat::from_rotation_x(0.5)).normalize();
    }
    let mask = BoneMask::upper_body(&skel);
    let blended = Pose::blend_masked(&base, &overlay, &mask, 1.0);
    let pelvis = skel.find_joint(JointRole::Pelvis).unwrap();
    let chest = skel.find_joint(JointRole::Chest).unwrap();
    assert!(quat_angle(blended.locals[pelvis].rot, base.locals[pelvis].rot) < 1e-6);
    assert!(quat_angle(blended.locals[chest].rot, overlay.locals[chest].rot) < 1e-6);
    // Subtree mask covers a joint and its children only.
    let hand_r = skel.joint_index("hand_r").unwrap();
    let sub = BoneMask::subtree(&skel, hand_r);
    assert!(sub.weight(hand_r) > 0.5);
    assert!(sub.weight(chest) < 0.5);
    let inverted = sub.inverted();
    assert!((inverted.weight(hand_r) + sub.weight(hand_r) - 1.0).abs() < 1e-6);
}

#[test]
fn quat_angle_is_precise_for_tiny_rotations() {
    let a = Quat::IDENTITY;
    let b = Quat::from_rotation_x(1e-5);
    let angle = quat_angle(a, b);
    assert!((angle - 1e-5).abs() < 2e-7, "tiny angle precision {angle}");
}

#[test]
fn inertializer_quintic_matches_boundary_conditions() {
    let x0 = Vec3::new(0.5, -0.2, 0.1);
    let v0 = Vec3::new(2.0, -1.0, 0.5);
    let t = 0.24f32;
    assert!(Inertializer::quintic(x0, v0, t, 0.0).distance(x0) < 1e-6);
    assert!(Inertializer::quintic(x0, v0, t, 1.0).length() < 1e-6);
    // Initial derivative w.r.t. time equals v0, final derivative is zero.
    let dt = 1e-4;
    let p_dt = Inertializer::quintic(x0, v0, t, dt / t);
    let d0 = (p_dt - x0) / dt;
    assert!(d0.distance(v0) < 0.02, "initial velocity {d0:?} vs {v0:?}");
    let p_near_end = Inertializer::quintic(x0, v0, t, 1.0 - dt / t);
    let slope_end = p_near_end.length() / dt;
    assert!(slope_end < 0.05, "final velocity not zero: {slope_end}");
}

#[test]
fn blend_space_weights_are_normalized_and_snap() {
    let skel = humanoid();
    let mut space = BlendSpace2D::new();
    let clips = warrior_skills::build_all(&skel);
    let names = ["walk_forward", "strafe_left", "strafe_right", "sprint_forward"];
    let dirs = [[0.0, 1.0], [-1.0, 0.0], [1.0, 0.0], [0.0, 3.0]];
    for (name, pos) in names.iter().zip(dirs) {
        let clip = clips.iter().find(|c| c.name == *name).unwrap().clone();
        space.add_clip(pos, clip);
    }
    let w = space.weights(-1.0, 0.0);
    assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    assert!(w[1] > 0.99);
    let w_mid = space.weights(-0.5, 0.5);
    assert!((w_mid.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    let (pose, _) = space.sample(&skel, -0.5, 0.5, 0.25, 0.24);
    assert!(pose.is_finite());
}

#[test]
fn root_motion_wrap_is_continuous() {
    let duration = 1.0;
    let track = RootMotionTrack::sampled(duration, 90.0, |t| RootKey::new(t, Vec3::new(0.0, 0.0, -t), 0.0));
    let normal = track.sample_delta(0.25, 0.5, true);
    assert!((normal.pos.z + 0.25).abs() < 1e-4);
    let wrapped = track.sample_delta(0.98, 1.02, true);
    assert!((wrapped.pos.z + 0.04).abs() < 2e-3, "wrap delta {:?}", wrapped.pos);
    let full = track.sample_delta(0.0, 1.0, true);
    assert!((full.pos.z + 1.0).abs() < 1e-4);
}

#[test]
fn retarget_scales_root_motion_by_pelvis_height() {
    let src = humanoid();
    let mut joints = src.joints.clone();
    let scale = 1.2f32;
    for j in &mut joints {
        j.bind_local.pos *= scale;
        j.inverse_bind = nocturne_core::Mat4::IDENTITY;
    }
    let sockets = src.sockets.clone();
    let dst = Skeleton::new(joints, sockets).unwrap();
    let clips = warrior_skills::build_all(&src);
    let combo = clips.iter().find(|c| c.name == "combo_1_diagonal_cleave").unwrap();
    let out = retarget_clip(combo, &src, &dst);
    assert!((out.duration_s - combo.duration_s).abs() < 1e-6);
    assert!(out.pelvis_checked(&dst));
    let src_d = combo.root_motion.sample_delta(0.0, combo.duration_s, false);
    let dst_d = out.root_motion.sample_delta(0.0, out.duration_s, false);
    assert!((dst_d.pos.z - src_d.pos.z * scale).abs() < 1e-3);
    assert_eq!(out.foot_locks.len(), combo.foot_locks.len());
    assert!(out.is_finite());
}

trait PelvisCheck {
    fn pelvis_checked(&self, skel: &Skeleton) -> bool;
}
impl PelvisCheck for Clip {
    fn pelvis_checked(&self, skel: &Skeleton) -> bool {
        let Some(p) = skel.find_joint(JointRole::Pelvis) else { return false };
        self.sample_pose(skel, 0.0).locals[p].pos.is_finite()
    }
}

impl Clip {
    fn is_finite(&self) -> bool {
        self.tracks.iter().all(|t| {
            t.translation.iter().all(|k| k.value.is_finite())
                && t.rotation.iter().all(|k| k.value.is_finite())
                && t.scale.iter().all(|k| k.value.is_finite())
        }) && self.notifies.iter().all(|n| n.time_s.is_finite())
    }
}

#[test]
fn generic_skill_blueprint_compiles() {
    let skel = humanoid();
    let bp = SkillBlueprint::new("unit_test_swing")
        .with_looping(false)
        .with_two_handed_grip(true)
        .with_phases(vec![])
        .with_com(vec![
            ComKeyframe {
                time_s: 0.0,
                pelvis_height_m: 0.0,
                forward_m: 0.0,
                lateral_m: 0.0,
                ballistic_height_m: 0.0,
                torso_pitch_rad: 0.0,
                torso_roll_rad: 0.0,
            },
            ComKeyframe {
                time_s: 0.6,
                pelvis_height_m: -0.08,
                forward_m: 0.4,
                lateral_m: 0.0,
                ballistic_height_m: 0.0,
                torso_pitch_rad: -0.25,
                torso_roll_rad: 0.0,
            },
        ])
        .with_spine_coil(vec![
            CurvePoint { time_s: 0.0, value: 0.0 },
            CurvePoint { time_s: 0.3, value: -0.6 },
            CurvePoint { time_s: 0.6, value: 0.5 },
        ])
        .with_arc(EffectorArc {
            effector: EffectorKind::HandR,
            keys: vec![
                ArcKey { time_s: 0.0, pos: [0.18, 1.25, -0.30], roll_rad: 0.0 },
                ArcKey { time_s: 0.3, pos: [0.10, 1.10, -0.20], roll_rad: 0.4 },
                ArcKey { time_s: 0.6, pos: [0.0, 1.30, -0.40], roll_rad: 0.2 },
            ],
        })
        .with_foot_locks(vec![
            FootLockInterval::new(FootId::Left, 0.0, 0.6),
            FootLockInterval::new(FootId::Right, 0.0, 0.6),
        ])
        .with_notifies(vec![AnimNotifyEvent {
            time_s: 0.1,
            kind: AnimNotifyKind::AudioCue { tag: "swing".into(), intensity: 0.8 },
        }]);
    // Blueprint needs at least one phase to get a non-minimal duration.
    let mut bp = bp;
    bp.phases.push(crate::skill_compiler::SkillPhase {
        kind: crate::skill_compiler::PhaseKind::ActiveStrike,
        duration_s: 0.6,
        easing: crate::skill_compiler::Easing::ExplosiveQuintic,
    });
    let clip = SkillCompiler::default().compile_blueprint(&bp, &skel);
    assert_eq!(clip.name, "unit_test_swing");
    assert!((clip.duration_s - 0.6).abs() < 1e-3);
    assert!(clip.two_handed_grip);
    assert_eq!(clip.foot_locks.len(), 2);
    assert!(!clip.tracks.is_empty());
    let delta = clip.root_motion.sample_delta(0.0, clip.duration_s, false);
    assert!(delta.pos.z < -0.3);
    let pose = clip.sample_pose(&skel, 0.3);
    assert!(pose.is_finite());
    assert!(clamp_pose_to_limits(&mut pose.clone(), &skel) == 0);
}

#[test]
fn fabrik_tail_chain_reaches_target_within_cone() {
    let wy = Skeleton::winged_quadruped_wyvern();
    let mut pose = Pose::bind_pose(&wy);
    let chain: Vec<usize> = (0..8u8)
        .filter_map(|i| wy.joints.iter().position(|j| j.role == JointRole::Tail(i)))
        .collect();
    let root = fk_globals(&wy, &pose.locals)[chain[0]].w_axis.truncate();
    let target = root + Vec3::new(0.28, 0.14, 1.06);
    let err = solve_fabrik(&mut pose, &wy, &chain, target, 16, &[1.0; 8]);
    assert!(err < 0.02, "fabrik tip error {err}");
    for &j in &chain {
        let jd = &wy.joints[j];
        if jd.limit.is_some() {
            assert!(joint_limit_error(&wy, j, pose.locals[j].rot) < 1e-3);
        }
    }
}

#[test]
fn spring_bone_chain_stays_finite_and_inside_cone() {
    let skel = humanoid();
    let mut pose = Pose::bind_pose(&skel);
    let chain_idx: Vec<usize> = ["plume_0", "plume_1", "plume_2"]
        .iter()
        .filter_map(|n| skel.joint_index(n))
        .collect();
    let cfg = SpringBoneConfig {
        cone_rad: 0.5,
        stiffness_hz: 4.0,
        damping_ratio: 0.3,
        ..Default::default()
    };
    let mut chain = SpringBoneChain::new(chain_idx, cfg);
    let world = SpringWorld { gravity: Vec3::new(0.0, -9.81, 0.0), wind: Vec3::new(3.0, 1.0, 0.5), anchor_accel: Vec3::new(0.5, 0.0, 0.0) };
    for _ in 0..180 {
        chain.apply(&mut pose, &skel, Quat::IDENTITY, &world, 1.0 / 60.0);
    }
    assert!(pose.is_finite());
    // Applied rotation delta must stay within the configured cone.
    for j in ["plume_0", "plume_1", "plume_2"] {
        let idx = skel.joint_index(j).unwrap();
        let bind = Pose::bind_pose(&skel);
        assert!(quat_angle(pose.locals[idx].rot, bind.locals[idx].rot) <= cfg.cone_rad + 1e-3);
    }
}

#[test]
fn two_bone_ik_hits_reachable_target_and_twist_gauge_keeps_lock() {
    let skel = humanoid();
    let clips = warrior_skills::build_all(&skel);
    let guard = clips.iter().find(|c| c.name == "guard_idle").unwrap();
    let mut pose = guard.sample_pose(&skel, 0.4);
    // Twist gauge must keep the off-hand lock exact while satisfying limits.
    let err = apply_two_handed_weapon_ik(&mut pose, &skel, "hand_r_grip", GREATSWORD_HILT_SECONDARY_LOCAL);
    assert!(err < 5e-4, "off-hand lock error {err}");
    for (j, jd) in skel.joints.iter().enumerate() {
        if jd.limit.is_some() {
            assert!(joint_limit_error(&skel, j, pose.locals[j].rot) < 1e-4);
        }
    }
    // Direct two-bone IK target accuracy on a reachable leg target.
    let mut p = Pose::bind_pose(&skel);
    p.locals[skel.joint_index("pelvis").unwrap()].pos.y -= 0.12;
    let thigh_l = skel.joint_index("thigh_l").unwrap();
    let shin_l = skel.joint_index("shin_l").unwrap();
    let foot_l = skel.joint_index("foot_l").unwrap();
    let target = Vec3::new(-0.12, 0.09, -0.10);
    let res = solve_two_bone_ik(&mut p, &skel, thigh_l, shin_l, foot_l, target, target + Vec3::new(0.0, 0.1, -0.6));
    assert!(res.reachable && res.tip_error < 5e-4, "ik error {}", res.tip_error);
    let g = fk_globals(&skel, &p.locals);
    assert!(g[foot_l].w_axis.truncate().distance(target) < 5e-4);
    let _ = lerp_transform(&Transform::default(), &Transform::default(), 0.5);
}
