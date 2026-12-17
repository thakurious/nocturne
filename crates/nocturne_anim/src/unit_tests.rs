//! Focused unit tests for the non-acceptance building blocks of `nocturne_anim`.

use nocturne_core::{Quat, Transform, Vec3};
use nocturne_rig::{JointRole, Skeleton};

use crate::blend::{BlendSpace2D, Inertializer};
use crate::clip::{Clip, RootKey, RootMotionTrack};
use crate::graph::{AdditiveLayer, AnimGraph, AnimGraphContext, AnimLayer};
use crate::ik::{
    apply_two_handed_weapon_ik, clamp_pose_to_limits, fk_globals, joint_limit_error,
    solve_fabrik, solve_two_bone_ik, SpringBoneChain, SpringBoneConfig, SpringWorld,
    GREATSWORD_HILT_SECONDARY_LOCAL,
};
use crate::motion_matching::{
    extract_motion_feature, MotionDatabase, MotionMatcher, TrajectoryPredictor,
};
use crate::pose::{
    lerp_transform, quat_angle, slerp, AnimNotifyEvent, AnimNotifyKind, BoneMask, FootId,
    FootLockInterval, Pose, POSE_FLAG_FULL_BODY_IK, POSE_FLAG_TWO_HANDED_SOLVED,
};
use crate::retarget::retarget_clip;
use crate::skill_compiler::{
    bake_pose_clip, ArcKey, ComKeyframe, CurvePoint, EffectorArc, EffectorKind, SkillBlueprint,
    SkillCompiler,
};
use crate::warping::{MotionWarpTarget, MotionWarper, OrientationWarper, SlopeWarper, StrideWarper};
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

// ---------------------------------------------------------------------------
// Track A Milestone 1A: AnimGraph / MotionMatching / Warping
// ---------------------------------------------------------------------------

#[test]
fn anim_graph_masked_override_and_additive_flinch_preserve_locomotion_and_notifies() {
    let skel = humanoid();
    let clips = warrior_skills::build_all(&skel);
    let walk = clips.iter().find(|c| c.name == "walk_forward").unwrap().clone();
    let guard = clips.iter().find(|c| c.name == "guard_idle").unwrap().clone();
    let bind = Pose::bind_pose(&skel);
    let spine = skel.joint_index("spine").unwrap();
    let chest = skel.joint_index("chest").unwrap();
    let neck = skel.joint_index("neck").unwrap();
    let mut flinch_pose = bind.clone();
    flinch_pose.locals[spine].rot = (bind.locals[spine].rot * Quat::from_rotation_x(0.28)).normalize();
    flinch_pose.locals[chest].rot = (bind.locals[chest].rot * Quat::from_rotation_z(0.20)).normalize();
    flinch_pose.locals[neck].rot = (bind.locals[neck].rot * Quat::from_rotation_y(0.18)).normalize();

    let guard_mask = BoneMask::upper_body(&skel);
    let override_layer = AnimLayer::from_clip(guard.clone(), guard_mask)
        .with_weight(1.0)
        .with_blend(0.05, 0.12);
    let flinch_layer = AdditiveLayer::from_poses("hit_flinch", &bind, &flinch_pose, 1.0)
        .with_blend(0.05, 0.12);
    let mut graph = AnimGraph::new(&skel)
        .with_base_clip(walk.clone())
        .with_override_layer(override_layer)
        .with_additive_layer(flinch_layer);

    let dt = 1.0 / 60.0;
    let mut notifies = Vec::new();
    let mut last = None;
    for _ in 0..=90 {
        let ctx = AnimGraphContext::new(dt);
        let out = graph.evaluate(&skel, &ctx);
        assert!(out.pose.is_finite(), "graph pose must be finite");
        notifies.extend(out.notifies.iter().cloned());
        last = Some(out);
    }
    let out = last.unwrap();

    // Base clip time at the final frame is 0.5 s (looping), layer time 1.5 s.
    let base_ref = walk.sample_pose(&skel, 0.5);
    let guard_ref = guard.sample_pose(&skel, 1.5);
    for name in ["pelvis", "thigh_l", "thigh_r", "shin_l", "shin_r", "foot_l", "foot_r", "toe_l", "toe_r"] {
        let j = skel.joint_index(name).unwrap();
        assert!(
            quat_angle(out.pose.locals[j].rot, base_ref.locals[j].rot) < 2e-4,
            "lower body joint {name} clobbered by upper-body/additive layer"
        );
        assert!(
            out.pose.locals[j].pos.distance(base_ref.locals[j].pos) < 2e-5,
            "lower body joint {name} translated by upper-body/additive layer"
        );
    }
    // Upper body: override matches guard idle, plus the exact 0.20 rad chest
    // additive flinch delta.
    let upper_override_diff = quat_angle(out.pose.locals[chest].rot, base_ref.locals[chest].rot);
    assert!(upper_override_diff > 0.01, "upper-body override did not affect chest ({upper_override_diff})");
    let flinch_delta = quat_angle(out.pose.locals[chest].rot, guard_ref.locals[chest].rot);
    assert!(
        (flinch_delta - 0.20).abs() < 0.02,
        "additive flinch delta on chest {flinch_delta:.4} rad, expected ~0.20"
    );
    let neck_delta = quat_angle(out.pose.locals[neck].rot, guard_ref.locals[neck].rot);
    assert!((neck_delta - 0.18).abs() < 0.02, "additive neck flinch {neck_delta:.4}");
    // Notifies fired from the base walk clip (foot plants / armor steps).
    assert!(notifies.iter().any(|e| matches!(e.kind, AnimNotifyKind::FootPlant { .. })), "no FootPlant notify fired");
    assert!(notifies.iter().any(|e| matches!(e.kind, AnimNotifyKind::AudioCue { .. })), "no AudioCue notify fired");
    // Post hooks never bypassed.
    assert!(out.pose.flags & POSE_FLAG_FULL_BODY_IK != 0, "full-body IK hook flag missing");
    assert!(out.pose.flags & POSE_FLAG_TWO_HANDED_SOLVED != 0, "two-handed IK hook flag missing");

    // Fade-out: lowering the layer target weight ramps smoothly to zero.
    graph.set_layer_target_weight("guard_idle", 0.0);
    let mut weights = Vec::new();
    for _ in 0..20 {
        let out = graph.evaluate(&skel, &AnimGraphContext::new(dt));
        assert!(out.pose.is_finite());
        let layer = &graph.override_layers[0];
        weights.push(layer.weight);
    }
    assert!(weights.windows(2).all(|w| w[1] <= w[0] + 1e-6), "fade-out weight not monotonic: {weights:?}");
    assert!(weights.iter().any(|w| *w > 0.05 && *w < 0.95), "fade-out skipped smooth intermediate weights");
    assert!(*weights.last().unwrap() < 1e-4, "fade-out did not reach zero");
}

#[test]
fn motion_matcher_transitions_start_run_pivot_stop_smoothly_without_chatter() {
    let skel = humanoid();
    let clips = warrior_skills::build_all(&skel);
    let find = |n: &str| clips.iter().find(|c| c.name == n).unwrap().clone();
    let idle = find("guard_idle");
    let walk = find("walk_forward");
    let sprint = find("sprint_forward");
    let strafe_l = find("strafe_left");
    let strafe_r = find("strafe_right");
    let mut run_back = sprint.clone();
    run_back.name = "run_backward".to_string();
    run_back.root_motion = RootMotionTrack::sampled(sprint.duration_s, 120.0, |t| {
        RootKey::new(t, Vec3::new(0.0, 0.0, 3.2 * t), 0.0)
    });

    let mut db = MotionDatabase::new(&skel)
        .with_sample_rate(30.0)
        .with_continuation(0.12, 0.30, 0.04);
    for clip in [idle.clone(), walk.clone(), sprint.clone(), run_back.clone()] {
        db.add_clip_tagged(clip, &["locomotion"]);
    }
    db.add_clip_tagged(strafe_l.clone(), &["locomotion", "strafe"]);
    db.add_clip_tagged(strafe_r.clone(), &["locomotion", "strafe"]);
    assert!(db.frame_count() > 100);

    // Tag filtering picks only strafe clips.
    let traj = db
        .trajectory_predictor
        .predict(Vec3::ZERO, Vec3::ZERO, Vec3::NEG_Z, Vec3::NEG_Z)
        .to_vec();
    let q = extract_motion_feature(
        &skel,
        &idle,
        0.0,
        &db.feet,
        db.pelvis_joint,
        traj,
        db.sample_rate_hz,
    );
    let strafe_match = db.search_best(&q, None, Some("strafe")).expect("strafe match");
    let strafe_name = &db.clip(strafe_match.clip_idx).unwrap().name;
    assert!(strafe_name.starts_with("strafe"), "tag filter returned {strafe_name}");
    // Automatic "locomotion" tag covers looping clips (redundant explicit tags ok).
    assert!(db
        .frames
        .iter()
        .all(|f| db.clip_tags(f.clip_idx).unwrap().iter().any(|t| t == "locomotion")));

    let mut matcher = MotionMatcher::new(&skel, db)
        .with_search_interval(0.10)
        .with_blend_duration(0.22);
    let dt = 1.0 / 60.0;
    let mut current_vel = Vec3::ZERO;
    let mut prev_pose: Option<Pose> = None;
    let mut max_step = 0.0f32;
    let mut max_step_time = 0.0f32;
    let mut transitions = 0usize;
    let mut last_clip: Option<usize> = None;
    let mut last_clip_name = String::new();
    let mut transition_log: Vec<(f32, String)> = Vec::new();
    for f in 0..240 {
        let t = f as f32 * dt;
        let desired = if t < 0.55 {
            Vec3::ZERO
        } else if t < 1.55 {
            Vec3::new(0.0, 0.0, -3.2)
        } else if t < 2.55 {
            // 180-degree pivot: reverse desired travel direction.
            Vec3::new(0.0, 0.0, 3.2)
        } else {
            Vec3::ZERO
        };
        // The 180-degree pivot reverses travel direction while the root
        // keeps its forward convention; the database contains a matched
        // reverse-travel clip for the pivot phase.
        let desired_facing = Vec3::NEG_Z;
        let alpha = 1.0 - (-8.0 * dt).exp();
        current_vel += (desired - current_vel) * alpha;
        let out = matcher.update(
            &skel,
            dt,
            current_vel,
            desired,
            Vec3::NEG_Z,
            desired_facing,
            Some("locomotion"),
        );
        assert!(out.pose.is_finite(), "non-finite matcher pose at t={t}");
        assert!(out.root_delta.pos.is_finite() && out.root_delta.rot.is_finite());
        assert!(out.notifies.iter().all(|n| n.time_s.is_finite()));
        if let Some(pp) = &prev_pose {
            let mut step = 0.0f32;
            for (a, b) in pp.locals.iter().zip(out.pose.locals.iter()) {
                step = step.max(quat_angle(a.rot, b.rot));
            }
            if step > max_step {
                max_step = step;
                max_step_time = t;
            }
        }
        prev_pose = Some(out.pose.clone());
        transitions = out.transition_count;
        if out.clip_idx != last_clip {
            last_clip = out.clip_idx;
        }
        if let Some(ci) = out.clip_idx {
            let name = matcher.database.clip(ci).unwrap().name.clone();
            if out.transitioned && name != last_clip_name {
                transition_log.push((t, name.clone()));
            }
            last_clip_name = name;
        }
    }
    println!(
        "motion matcher: transitions={transitions}, log={transition_log:?}, final clip={last_clip_name}, max joint step={max_step:.4} rad @ {max_step_time:.3}s"
    );
    assert!(transitions >= 3, "matcher never transitioned through the phases ({transitions})");
    assert!(transitions <= 12, "matcher chattered ({transitions} transitions in 4 s)");
    assert_eq!(last_clip_name, "guard_idle", "matcher did not settle into idle at stop");
    assert!(max_step < 0.40, "matcher transition angular spike {max_step:.4} rad/frame at {max_step_time:.3}s");
}

#[test]
fn orientation_warper_counter_rotates_spine_within_limits_for_90_degree_strafes() {
    let skel = humanoid();
    let dt = 1.0 / 60.0;
    let pelvis = skel.joint_index("pelvis").unwrap();
    let chest = skel.joint_index("chest").unwrap();
    let dirs = [
        (Vec3::new(-1.0, 0.0, 0.0), "left"),  // movement left, lock-on target forward
        (Vec3::new(1.0, 0.0, 0.0), "right"),
    ];
    for (move_dir, label) in dirs {
        let mut warper = OrientationWarper::default();
        let mut pose = Pose::bind_pose(&skel);
        let mut report = Default::default();
        for _ in 0..180 {
            pose = Pose::bind_pose(&skel);
            report = warper.apply(&mut pose, &skel, move_dir, Vec3::NEG_Z, dt);
        }
        let globals = fk_globals(&skel, &pose.locals);
        let pelvis_fwd = globals[pelvis].to_scale_rotation_translation().1 * Vec3::NEG_Z;
        let chest_fwd = globals[chest].to_scale_rotation_translation().1 * Vec3::NEG_Z;
        let pelvis_dot = pelvis_fwd.dot(move_dir).clamp(-1.0, 1.0);
        let chest_dot = chest_fwd.dot(Vec3::NEG_Z).clamp(-1.0, 1.0);
        assert!(
            pelvis_dot > 0.999,
            "{label}: pelvis did not face movement dir (dot {pelvis_dot:.5}, report {report:?})"
        );
        assert!(
            chest_dot > 0.998,
            "{label}: chest did not counter-rotate to lock-on target (dot {chest_dot:.5}, report {report:?})"
        );
        assert!(report.applied, "{label}: warper not applied");
        assert!(
            report.counter_yaw_applied_rad.abs() > 1.3,
            "{label}: counter-rotation too small ({})",
            report.counter_yaw_applied_rad
        );
        // Spine / chest stay anatomically clamped.
        for (j, jd) in skel.joints.iter().enumerate() {
            if matches!(jd.role, nocturne_rig::JointRole::Spine | nocturne_rig::JointRole::Chest)
                && jd.limit.is_some()
            {
                let err = joint_limit_error(&skel, j, pose.locals[j].rot);
                assert!(err < 2e-3, "{label}: joint {} exceeds limit by {err:.4} rad", jd.name);
            }
        }
        assert!(pose.is_finite());
    }
}

fn synthetic_attack_clip(skel: &Skeleton, name: &str, raw_distance_m: f32) -> Clip {
    let duration = 1.0f32;
    let pose_fn = |_t: f32| -> Pose {
        let mut p = Pose::bind_pose(skel);
        if let Some(chest) = skel.joint_index("chest") {
            p.locals[chest].rot = (p.locals[chest].rot * Quat::from_rotation_x(0.05)).normalize();
        }
        p
    };
    let root = RootMotionTrack::sampled(duration, 90.0, |t| {
        RootKey::new(t, Vec3::new(0.0, 0.0, -raw_distance_m * t), 0.0)
    });
    bake_pose_clip(
        skel,
        name,
        duration,
        false,
        30.0,
        &pose_fn,
        root,
        Vec::new(),
        Vec::new(),
        false,
    )
}

#[test]
fn motion_warper_lands_attack_clip_on_1_2m_and_3_5m_targets_and_freezes_yaw_after_lock() {
    let skel = humanoid();
    let clip = synthetic_attack_clip(&skel, "attack_2m", 2.0);
    let raw_total = clip.root_motion.sample_delta(0.0, clip.duration_s, false);
    assert!((raw_total.pos.z + 2.0).abs() < 1e-3, "synthetic clip raw root motion must be 2.0 m");
    let dt = 1.0 / 60.0;
    for distance in [1.2f32, 3.5] {
        let mut warper = MotionWarper::default();
        let lock_rot_s = 0.35f32;
        let target = MotionWarpTarget::new(
            Vec3::new(0.0, 0.0, -distance),
            Vec3::NEG_Z,
            0.0,
            [0.0, clip.duration_s],
            lock_rot_s,
        );
        let mut root_world = Transform {
            pos: Vec3::ZERO,
            rot: Quat::from_rotation_y(0.6),
            scale: Vec3::ONE,
        };
        let mut locked_yaw: Option<f32> = None;
        let mut max_post_lock_delta = 0.0f32;
        let frames = (clip.duration_s / dt).round() as usize;
        let mut report = Default::default();
        for i in 0..frames {
            let prev_t = i as f32 * dt;
            let t = (i + 1) as f32 * dt;
            report = warper.apply(&clip, prev_t, t, &mut root_world, Some(&target));
            assert!(root_world.pos.is_finite() && root_world.rot.is_finite());
            assert!(report.warped_delta.pos.is_finite() && report.warped_delta.rot.is_finite());
            let yaw = {
                let f = root_world.rot * Vec3::NEG_Z;
                (-f.x).atan2(-f.z)
            };
            if t >= lock_rot_s + 1e-4 {
                if let Some(ly) = locked_yaw {
                    let mut d = yaw - ly;
                    while d > std::f32::consts::PI {
                        d -= std::f32::consts::TAU;
                    }
                    while d <= -std::f32::consts::PI {
                        d += std::f32::consts::TAU;
                    }
                    max_post_lock_delta = max_post_lock_delta.max(d.abs());
                } else {
                    locked_yaw = Some(yaw);
                }
            }
        }
        let endpoint = target.endpoint_world_pos();
        let error = root_world.pos.distance(endpoint);
        let face = root_world.rot * Vec3::NEG_Z;
        let face_err = 1.0 - face.dot(Vec3::NEG_Z).clamp(-1.0, 1.0);
        println!(
            "motion warper target {distance:.1} m: final error = {:.4} mm, yaw post-lock drift = {:.2e} rad, report err = {:.4} mm",
            error * 1000.0,
            max_post_lock_delta,
            report.target_error_m * 1000.0
        );
        assert!(error < 0.005, "target {distance} m: landing error {error:.5} m >= 5 mm");
        assert!(report.target_error_m < 0.005, "report target error too large: {}", report.target_error_m);
        assert!(report.locked, "report should be locked at clip end");
        assert!(face_err < 1e-3, "character did not reach desired facing (cos diff {face_err})");
        assert!(
            max_post_lock_delta < 1e-5,
            "yaw rotated after lock_rot_s by {max_post_lock_delta:.6} rad"
        );
    }
}

#[test]
fn motion_warper_ignores_retargeted_facing_after_rotation_lock() {
    let skel = humanoid();
    let clip = synthetic_attack_clip(&skel, "attack_2m_lock", 2.0);
    let dt = 1.0 / 60.0;
    let target0 = MotionWarpTarget::new(
        Vec3::new(0.0, 0.0, -1.2),
        Vec3::NEG_Z,
        0.0,
        [0.0, clip.duration_s],
        0.35,
    );
    let mut target_moved = target0;
    target_moved.desired_facing = Vec3::X;
    target_moved.world_pos = Vec3::new(2.0, 0.0, -1.2);
    let mut root_world = Transform {
        pos: Vec3::ZERO,
        rot: Quat::from_rotation_y(-0.5),
        scale: Vec3::ONE,
    };
    let mut warper = MotionWarper::default();
    let frames = (clip.duration_s / dt).round() as usize;
    let mut yaw_at_lock: Option<f32> = None;
    let mut max_drift = 0.0f32;
    for i in 0..frames {
        let prev_t = i as f32 * dt;
        let t = (i + 1) as f32 * dt;
        let target = if t < 0.35 { &target0 } else { &target_moved };
        let _ = warper.apply(&clip, prev_t, t, &mut root_world, Some(target));
        let f = root_world.rot * Vec3::NEG_Z;
        let yaw = (-f.x).atan2(-f.z);
        if t >= 0.35 {
            if let Some(y0) = yaw_at_lock {
                let mut d = yaw - y0;
                while d > std::f32::consts::PI {
                    d -= std::f32::consts::TAU;
                }
                while d <= -std::f32::consts::PI {
                    d += std::f32::consts::TAU;
                }
                max_drift = max_drift.max(d.abs());
            } else {
                yaw_at_lock = Some(yaw);
            }
        }
    }
    assert!(max_drift < 1e-6, "heading tracked moved target after lock: {max_drift:.6} rad");
    // Original target endpoint still hit (dodging enemy does not re-aim the lunge).
    let err = root_world.pos.distance(target0.endpoint_world_pos());
    assert!(err < 0.005, "original target endpoint error {err:.5} m >= 5 mm");
}

#[test]
fn new_modules_edge_cases_are_finite_and_panic_free() {
    let skel = humanoid();
    // Empty database: search returns None, matcher returns finite bind pose.
    let empty_db = MotionDatabase::new(&skel);
    let predictor = TrajectoryPredictor::default();
    let pred = predictor.predict(
        Vec3::new(f32::NAN, f32::INFINITY, 0.0),
        Vec3::ZERO,
        Vec3::ZERO,
        Vec3::new(f32::NAN, 0.0, 0.0),
    );
    for s in &pred {
        assert!(s.local_pos_xz.iter().all(|v| v.is_finite()));
        assert!(s.local_facing_xz.iter().all(|v| v.is_finite()));
    }
    let mut empty_matcher = MotionMatcher::new(&skel, empty_db);
    let out = empty_matcher.update(
        &skel,
        f32::NAN,
        Vec3::new(f32::NAN, 0.0, 0.0),
        Vec3::ZERO,
        Vec3::NEG_Z,
        Vec3::ZERO,
        Some("missing"),
    );
    assert!(out.pose.is_finite());
    assert!(out.clip_idx.is_none());
    assert!(out.root_delta.pos.is_finite());

    // Zero-length clip still indexes at least one frame without panic.
    let zero_clip = Clip::from_tracks(
        "zero_len",
        0.0,
        false,
        Vec::new(),
        RootMotionTrack::new(0.0),
        Vec::new(),
        Vec::new(),
    );
    let mut db = MotionDatabase::new(&skel);
    let idx = db.add_clip(zero_clip);
    assert_eq!(idx, 0);
    assert!(db.frame_count() >= 1);
    let query = extract_motion_feature(
        &skel,
        db.clip(0).unwrap(),
        0.0,
        &db.feet,
        db.pelvis_joint,
        pred.to_vec(),
        db.sample_rate_hz,
    );
    assert!(db.search_best(&query, None, None).is_some());

    // Warpers tolerate NaN/zero inputs and stay finite.
    let mut pose = Pose::bind_pose(&skel);
    let mut stride = StrideWarper::default();
    let r = stride.apply(&mut pose, &skel, f32::NAN, 0.0, f32::NAN);
    assert!(r.scale.is_finite());
    let mut orient = OrientationWarper::default();
    let r = orient.apply(&mut pose, &skel, Vec3::ZERO, Vec3::ZERO, f32::NAN);
    assert!(r.pelvis_yaw_rad.is_finite() && r.counter_yaw_applied_rad.is_finite());
    let mut slope = SlopeWarper::default();
    let r = slope.apply(&mut pose, &skel, Vec3::new(f32::NAN, 0.0, 0.0), f32::NAN);
    assert!(r.tilt_angle_rad.is_finite());
    let mut motion = MotionWarper::default();
    let mut root = Transform::IDENTITY;
    let bad_target = MotionWarpTarget::new(
        Vec3::new(f32::NAN, 0.0, 0.0),
        Vec3::ZERO,
        0.0,
        [0.0, 1.0],
        0.2,
    );
    let rr = motion.apply(
        db.clip(0).unwrap(),
        0.0,
        f32::NAN,
        &mut root,
        Some(&bad_target),
    );
    assert!(root.pos.is_finite() && rr.warped_delta.pos.is_finite());
    assert!(pose.is_finite());
}

#[test]
fn stride_and_slope_warpers_keep_finite_ik_and_respect_speed_and_slope() {
    let skel = humanoid();
    let clips = warrior_skills::build_all(&skel);
    let walk = clips.iter().find(|c| c.name == "walk_forward").unwrap().clone();
    let dt = 1.0 / 60.0;

    // Speed ratio 1.0 leaves the pose untouched beyond kernel reuse.
    let mut stride = StrideWarper::default();
    let mut pose = walk.sample_pose(&skel, 0.25);
    let r0 = stride.apply(&mut pose, &skel, 1.0, 1.0, dt);
    assert!(!r0.applied && (r0.scale - 1.0).abs() < 1e-4);

    // Faster-than-authored speed scales stride up smoothly (clamped) while IK
    // still reaches the scaled foot targets.
    let mut stride_fast = StrideWarper::default();
    let mut report = Default::default();
    for _ in 0..120 {
        let mut p = walk.sample_pose(&skel, 0.25);
        report = stride_fast.apply(&mut p, &skel, 1.6, 1.0, dt);
        assert!(p.is_finite());
    }
    assert!(report.applied, "stride warper did not apply");
    assert!(report.scale > 1.45 && report.scale <= 1.7 + 1e-4, "stride scale {}", report.scale);
    assert!(report.max_ik_error < 0.01, "stride warper IK error {}", report.max_ik_error);

    // Excess speed clamps safely at max_scale.
    let mut stride_huge = StrideWarper::default();
    for _ in 0..120 {
        let mut p = walk.sample_pose(&skel, 0.25);
        let r = stride_huge.apply(&mut p, &skel, 50.0, 1.0, dt);
        assert!(r.scale <= stride_huge.max_scale + 1e-4);
    }

    // Slope tilt: pelvis tilts smoothly and legs compress onto the slope plane.
    let mut slope = SlopeWarper::default();
    let normal = Vec3::new(0.25, 1.0, 0.0).normalize();
    let mut srep = Default::default();
    for _ in 0..120 {
        let mut p = Pose::bind_pose(&skel);
        srep = slope.apply(&mut p, &skel, normal, dt);
        assert!(p.is_finite());
    }
    let expected_tilt = normal.y.clamp(-1.0, 1.0).acos();
    assert!(srep.applied, "slope warper did not apply");
    assert!(
        (srep.tilt_angle_rad - expected_tilt).abs() < 0.02,
        "slope tilt {} vs expected {}",
        srep.tilt_angle_rad,
        expected_tilt
    );
    assert!(srep.pelvis_drop_m > 0.0, "slope warper did not compress pelvis");
    assert!(srep.max_ik_error < 0.01, "slope warper IK error {}", srep.max_ik_error);
}

#[test]
fn anim_graph_base_transition_is_smooth_and_post_hooks_flags_and_motion_warp_apply() {
    let skel = humanoid();
    let clips = warrior_skills::build_all(&skel);
    let guard = clips.iter().find(|c| c.name == "guard_idle").unwrap().clone();
    let sprint = clips.iter().find(|c| c.name == "sprint_forward").unwrap().clone();
    let dt = 1.0 / 60.0;
    let mut graph = AnimGraph::new(&skel).with_base_clip(guard).with_blend_duration(0.22);
    let mut prev: Option<Pose> = None;
    for _ in 0..20 {
        let out = graph.evaluate(&skel, &AnimGraphContext::new(dt));
        prev = Some(out.pose);
    }
    graph.transition_base_clip(&skel, sprint, dt, 0.22);
    let mut max_step = 0.0f32;
    for _ in 0..90 {
        let out = graph.evaluate(&skel, &AnimGraphContext::new(dt));
        assert!(out.pose.is_finite());
        if let Some(p) = &prev {
            for (a, b) in p.locals.iter().zip(out.pose.locals.iter()) {
                max_step = max_step.max(quat_angle(a.rot, b.rot));
            }
        }
        prev = Some(out.pose);
    }
    assert!(max_step < 0.45, "graph base transition popped: {max_step:.4} rad/frame");

    // Pose-warping hook input sets its flag.
    let out = graph.evaluate(
        &skel,
        &AnimGraphContext::new(dt).with_orientation_input(Vec3::new(-1.0, 0.0, 0.0), Vec3::NEG_Z),
    );
    assert!(out.pose.flags & crate::pose::POSE_FLAG_POSE_WARPED != 0);
    assert!(out.applied_hooks.pose_warping);

    // Motion-warping hook in the graph lands the attack clip and flags it.
    let attack = synthetic_attack_clip(&skel, "graph_attack_2m", 2.0);
    let mut mw_graph = AnimGraph::new(&skel).with_base_clip(attack.clone()).with_motion_warping(true);
    let target = MotionWarpTarget::new(
        Vec3::new(0.0, 0.0, -3.5),
        Vec3::NEG_Z,
        0.0,
        [0.0, attack.duration_s],
        0.35,
    );
    let mut root_world = Transform::IDENTITY;
    let frames = (attack.duration_s / dt).round() as usize;
    let mut last_out = None;
    for _ in 0..=frames {
        let ctx = AnimGraphContext::new(dt).with_motion_warp(target, root_world);
        let out = mw_graph.evaluate(&skel, &ctx);
        assert!(out.pose.is_finite());
        if let Some(rw) = out.root_world {
            root_world = rw;
        }
        last_out = Some(out);
    }
    let out = last_out.unwrap();
    assert!(out.pose.flags & crate::pose::POSE_FLAG_MOTION_WARPED != 0);
    assert!(out.motion_warp.is_some());
    let err = root_world.pos.distance(target.endpoint_world_pos());
    assert!(err < 0.005, "graph motion warp landing error {err:.5} m");
}
