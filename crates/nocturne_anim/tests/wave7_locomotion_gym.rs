//! Wave 7 Pillar 1 headless integration gym:
//!   1. biped flat + 18° slope + 0.22 m stair + 180° pivot locomotion through
//!      AnimGraph + MotionMatching + PoseWarping + MotionWarping + foot locking;
//!   2. quadruped multi-paw terrain adaptation on ±0.35 m sinusoidal hills;
//!   3. articulated PD-motor ragdoll flinch and recovery under a lateral hit.

use std::collections::BTreeMap;

use glam::{Quat, Vec3};
use nocturne_anim::*;
use nocturne_core::{Obb, Transform, SIM_DT};
use nocturne_physics::*;
use nocturne_rig::Skeleton;

const DT: f32 = 1.0 / 60.0;

// ---------------------------------------------------------------------------
// 1. Biped locomotion + warping + foot locking gym
// ---------------------------------------------------------------------------

const SLOPE_START_Z: f32 = -3.0;
const SLOPE_END_Z: f32 = -6.0;
const STEP_Z: f32 = -7.0;
const STEP_HEIGHT: f32 = 0.22;

fn gym_ground(_x: f32, z: f32) -> f32 {
    let slope = 18.0f32.to_radians().tan();
    if z > SLOPE_START_Z {
        0.0
    } else if z > SLOPE_END_Z {
        (SLOPE_START_Z - z) * slope
    } else {
        let base = (SLOPE_START_Z - SLOPE_END_Z) * slope;
        base + if z < STEP_Z { STEP_HEIGHT } else { 0.0 }
    }
}

fn gym_ground_normal(z: f32) -> Vec3 {
    if z <= SLOPE_START_Z && z > SLOPE_END_Z {
        let slope = 18.0f32.to_radians().tan();
        Vec3::new(0.0, 1.0, slope).normalize()
    } else {
        Vec3::Y
    }
}

fn synthetic_attack_clip(skel: &Skeleton, name: &str, raw_distance_m: f32) -> Clip {
    let duration = 0.85f32;
    let pose_fn = |_t: f32| -> Pose {
        let mut p = Pose::bind_pose(skel);
        if let Some(chest) = skel.joint_index("chest") {
            p.locals[chest].rot = (p.locals[chest].rot * Quat::from_rotation_x(0.12)).normalize();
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
fn biped_locomotion_gym_flat_slope_stair_pivot_and_motion_warp() {
    let skel = Skeleton::humanoid_warrior();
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
        .with_trajectory_predictor(TrajectoryPredictor::default())
        .with_continuation(0.12, 0.30, 0.04);
    for clip in [idle.clone(), walk.clone(), sprint.clone(), run_back.clone()] {
        db.add_clip_tagged(clip, &["locomotion"]);
    }
    db.add_clip_tagged(strafe_l.clone(), &["locomotion", "strafe"]);
    db.add_clip_tagged(strafe_r.clone(), &["locomotion", "strafe"]);
    let mut matcher = MotionMatcher::new(&skel, db)
        .with_search_interval(0.10)
        .with_blend_duration(0.20);

    let mut graph = AnimGraph::new(&skel)
        .with_pose_warping(true)
        .with_motion_warping(false)
        .with_two_handed_weapon_ik(false);
    let mut foot_state = FootLockState::new(&skel);

    let mut root = Transform {
        pos: Vec3::new(0.0, gym_ground(0.0, 0.0), 0.0),
        rot: Quat::IDENTITY,
        scale: Vec3::ONE,
    };
    let mut vel_world = Vec3::ZERO;
    let mut prev_keys: BTreeMap<(FootId, u32, usize), Vec3> = BTreeMap::new();
    let mut pins: BTreeMap<(usize, FootId, u32), Vec3> = BTreeMap::new();
    let mut last_clip_idx: Option<usize> = None;
    let mut prev_clip_time = 0.0f32;
    let mut max_step_slip = 0.0f32;
    let mut max_pin_slip = 0.0f32;
    let mut pose_warped_slope = 0usize;
    let mut pose_warped_pivot = 0usize;
    let mut pivot_start_yaw = 0.0f32;
    let mut pivot_end_yaw = 0.0f32;
    let mut locked_frames = 0usize;
    let mut clip_transitions = 0usize;
    let total_frames = 360usize; // 6.0 s @ 60 Hz

    for frame in 0..total_frames {
        let t = frame as f32 * DT;
        // Schedule: flat, 18° uphill slope, 0.22 m stair riser, 180° pivot.
        let (desired_speed, pivot_rate) = if t < 1.4 {
            (1.9f32, 0.0f32)
        } else if t < 3.0 {
            (1.8, 0.0)
        } else if t < 4.7 {
            (1.7, 0.0)
        } else if t < 5.7 {
            (0.0, std::f32::consts::PI)
        } else {
            (0.0, 0.0)
        };
        let forward_world = Vec3::NEG_Z;
        let desired_vel_world = forward_world * desired_speed;
        let alpha = 1.0 - (-8.0 * DT).exp();
        vel_world += (desired_vel_world - vel_world) * alpha;
        if desired_speed <= 1e-4 && t >= 4.7 {
            vel_world = Vec3::ZERO;
        }
        // Integrate root on the terrain; during the pivot rotate the character in place.
        root.pos.x += vel_world.x * DT;
        root.pos.z += vel_world.z * DT;
        if pivot_rate > 0.0 {
            if pivot_start_yaw == 0.0 {
                let f = root.rot * Vec3::NEG_Z;
                pivot_start_yaw = (-f.x).atan2(-f.z);
            }
            root.rot = (Quat::from_rotation_y(pivot_rate * DT) * root.rot).normalize();
            pivot_end_yaw = {
                let f = root.rot * Vec3::NEG_Z;
                (-f.x).atan2(-f.z)
            };
        }
        root.pos.y = gym_ground(root.pos.x, root.pos.z);
        let inv_root = root.rot.conjugate();
        let speed = vel_world.length();

        let current_vel_local = inv_root * vel_world;
        let desired_vel_local = inv_root * desired_vel_world;
        let current_facing_local = Vec3::NEG_Z;
        // Desired local facing during pivot counter-rotates as the root spins in place.
        let desired_facing_local = if pivot_rate > 0.0 || t >= 4.7 {
            (inv_root * Vec3::NEG_Z).normalize_or_zero()
        } else {
            Vec3::NEG_Z
        };

        let out = matcher.update(
            &skel,
            DT,
            current_vel_local,
            desired_vel_local,
            current_facing_local,
            desired_facing_local,
            Some("locomotion"),
        );
        if out.transitioned {
            clip_transitions += 1;
        }
        assert!(out.pose.is_finite(), "matcher pose non-finite at frame {frame}");
        assert!(out.root_delta.pos.is_finite() && out.root_delta.rot.is_finite());

        let Some(clip_idx) = out.clip_idx else {
            panic!("motion matcher produced no clip at frame {frame}");
        };
        if last_clip_idx != Some(clip_idx) || out.time_s + 1e-5 < prev_clip_time {
            foot_state.clear();
            pins.clear();
            prev_keys.clear();
            last_clip_idx = Some(clip_idx);
        }
        prev_clip_time = out.time_s;
        let clip = matcher.database.clip(clip_idx).expect("clip").clone();
        let clip_speed = {
            let d = clip.root_motion.sample_delta(0.0, clip.duration_s.max(1e-4), clip.looping);
            d.pos.length() / clip.duration_s.max(1e-4)
        };

        let move_dir_local = if speed > 0.05 {
            (inv_root * vel_world.normalize()).normalize_or_zero()
        } else {
            Vec3::NEG_Z
        };
        let normal_world = gym_ground_normal(root.pos.z);
        let normal_local = (inv_root * normal_world).normalize();
        let ctx = AnimGraphContext::new(DT)
            .with_external_pose(out.pose.clone(), out.root_delta, out.notifies.clone())
            .with_stride_input(speed, clip_speed)
            .with_orientation_input(move_dir_local, desired_facing_local)
            .with_slope_input(normal_local);
        let graph_out = graph.evaluate(&skel, &ctx);
        assert!(graph_out.pose.is_finite(), "graph pose non-finite at frame {frame}");
        let posed = graph_out.pose.flags & POSE_FLAG_POSE_WARPED != 0;
        if posed && t >= 1.4 && t < 3.0 {
            pose_warped_slope += 1;
        }
        if posed && t >= 4.7 && t < 5.7 {
            pose_warped_pivot += 1;
        }
        let mut pose = graph_out.pose;

        let lock_report =
            apply_foot_locking(&mut pose, &skel, &clip, out.time_s, DT, &mut foot_state, &root, &gym_ground);
        assert!(pose.is_finite(), "foot-locked pose non-finite at frame {frame}");
        assert!(lock_report.max_ik_error.is_finite());

        let globals = fk_globals(&skel, &pose.locals);
        for (j, m) in globals.iter().enumerate() {
            assert!(m.w_axis.truncate().is_finite(), "joint {j} non-finite at frame {frame}");
        }
        let mut current_keys: BTreeMap<(FootId, u32, usize), Vec3> = BTreeMap::new();
        for interval in &clip.foot_locks {
            let key_time = (interval.t_start * 1000.0).round() as u32;
            let key = (interval.foot, key_time, clip_idx);
            // Only measure the fully locked interior of an interval.
            if out.time_s < interval.t_start + 1e-4 || out.time_s > interval.t_end - 1e-4 {
                continue;
            }
            let Some(joint) = skel.joint_index(interval.foot.joint_name()) else { continue };
            let foot_local = globals[joint].w_axis.truncate();
            let foot_world = root.pos + root.rot * foot_local;
            if !foot_world.is_finite() {
                continue;
            }
            locked_frames += 1;
            let k2 = (clip_idx, interval.foot, key_time);
            let pin = *pins.entry(k2).or_insert(foot_world);
            let pin_err = foot_world.distance(pin);
            max_pin_slip = max_pin_slip.max(pin_err);
            current_keys.insert(key, foot_world);
            if let Some(prev) = prev_keys.get(&key) {
                let step = foot_world.distance(*prev);
                max_step_slip = max_step_slip.max(step);
            }
        }
        prev_keys = current_keys;
    }

    // Final root should have travelled past the slope + stair and pivoted ~180°.
    assert!(root.pos.z < STEP_Z - 0.5, "root did not cross the stair: {:?}", root.pos);
    assert!(
        root.pos.y > 1.0,
        "root did not climb the 18° slope + 0.22 m stair: y = {:.3}",
        root.pos.y
    );
    let yaw_err = (pivot_end_yaw - pivot_start_yaw).abs() - std::f32::consts::PI;
    assert!(
        yaw_err.abs() < 0.15,
        "180° pivot yaw delta {:.3} rad (err {:.3})",
        (pivot_end_yaw - pivot_start_yaw).abs(),
        yaw_err
    );
    assert!(locked_frames > 100, "expected many locked stance frames, got {locked_frames}");
    assert!(clip_transitions >= 1, "motion matcher never transitioned clips");
    assert!(pose_warped_slope > 0, "pose warping never ran on the slope");
    assert!(pose_warped_pivot > 0, "pose warping never ran during the pivot");
    assert!(
        max_step_slip < 0.002,
        "biped stance foot step slip {:.5} m >= 2.0 mm",
        max_step_slip
    );
    assert!(
        max_pin_slip < 0.002,
        "biped stance foot pin slip {:.5} m >= 2.0 mm",
        max_pin_slip
    );
    println!(
        "biped gym: locked_frames={locked_frames} transitions={clip_transitions} \
         max_step_slip={:.4} mm max_pin_slip={:.4} mm root=({:.2},{:.2},{:.2}) \
         slope_warped={pose_warped_slope} pivot_warped={pose_warped_pivot}",
        max_step_slip * 1000.0,
        max_pin_slip * 1000.0,
        root.pos.x,
        root.pos.y,
        root.pos.z,
    );

    // ---- Motion Warping target arrival ----
    let attack = synthetic_attack_clip(&skel, "gym_attack_2m", 2.0);
    let mut warp_graph = AnimGraph::new(&skel)
        .with_base_clip(attack.clone())
        .with_motion_warping(true)
        .with_two_handed_weapon_ik(false);
    let start = Vec3::new(0.0, 0.0, 0.0);
    let target_pos = Vec3::new(0.75, 0.0, -3.1);
    let target = MotionWarpTarget::new(target_pos, Vec3::NEG_Z, 0.0, [0.0, attack.duration_s], 0.30);
    let mut root_world = Transform {
        pos: start,
        rot: Quat::from_rotation_y(0.55),
        scale: Vec3::ONE,
    };
    let frames = (attack.duration_s / DT).round() as usize;
    let mut last_out = None;
    for _ in 0..=frames {
        let ctx = AnimGraphContext::new(DT).with_motion_warp(target, root_world);
        let out = warp_graph.evaluate(&skel, &ctx);
        assert!(out.pose.is_finite(), "motion-warped pose non-finite");
        if let Some(rw) = out.root_world {
            assert!(rw.pos.is_finite() && rw.rot.is_finite());
            root_world = rw;
        }
        last_out = Some(out);
    }
    let last = last_out.expect("motion warp output");
    let endpoint = target.endpoint_world_pos();
    let arrival_err = root_world.pos.distance(endpoint);
    assert!(
        arrival_err < 0.005,
        "motion-warp arrival error {:.5} m >= 5 mm",
        arrival_err
    );
    let report = last.motion_warp.expect("motion warp report");
    assert!(report.applied && report.locked, "motion warp report {:?}", report);
    assert!(report.target_error_m < 0.005, "motion warp report error {:.5} m", report.target_error_m);
    assert!(last.pose.flags & POSE_FLAG_MOTION_WARPED != 0);
    let facing = root_world.rot * Vec3::NEG_Z;
    assert!(1.0 - facing.dot(Vec3::NEG_Z) < 1e-3, "motion warp facing {:?}", facing);
    println!(
        "motion warp gym: arrival_error={:.4} mm report_error={:.4} mm locked={}",
        arrival_err * 1000.0,
        report.target_error_m * 1000.0,
        report.locked
    );
}

// ---------------------------------------------------------------------------
// 2. Quadruped multi-paw terrain adaptation gym
// ---------------------------------------------------------------------------

fn hilly_terrain(x: f32, z: f32) -> f32 {
    0.35 * (x * 0.55 + 0.4).sin() * (z * 0.50 + 0.3).cos()
}

#[test]
fn quadruped_multi_paw_tracks_sinusoidal_hills_without_nan() {
    let skel = Skeleton::winged_quadruped_wyvern();
    let mut solver = QuadrupedGaitSolver::from_skeleton(&skel);
    assert_eq!(solver.limbs.len(), 4, "expected four auto-detected paws");

    let bind = skel.bind_positions();
    let rest_heights: Vec<f32> = solver
        .limbs
        .iter()
        .map(|l| bind.get(l.tip_joint).map(|p| p.y).unwrap_or(0.0))
        .collect();
    let yaw = -std::f32::consts::FRAC_PI_4;
    let root_rot = Quat::from_rotation_y(yaw);
    let speed = 1.15f32;
    let dir = root_rot * Vec3::NEG_Z;
    let mut max_paw_error = 0.0f32;
    let mut max_slip = 0.0f32;
    let mut max_ik_err = 0.0f32;
    let mut max_limit_err = 0.0f32;
    let mut grounded_frames = [0usize; 4];
    let mut min_pitch = f32::INFINITY;
    let mut max_pitch = f32::NEG_INFINITY;
    let mut min_roll = f32::INFINITY;
    let mut max_roll = f32::NEG_INFINITY;
    let mut max_pitch_step = 0.0f32;
    let mut max_roll_step = 0.0f32;
    let mut prev_pitch = 0.0f32;
    let mut prev_roll = 0.0f32;
    let mut prev_valid = false;
    let mut max_tilt = 0.0f32;
    let frames = 240usize; // 4.0 s @ 60 Hz
    let settle_frames = 18usize; // 0.30 s idle foothold before moving

    for frame in 0..frames {
        let t = frame as f32 * SIM_DT;
        let moving = frame >= settle_frames;
        if moving {
            solver.set_gait(GaitKind::Walk);
        } else {
            solver.set_gait(GaitKind::Idle);
        }
        let travel = if moving { (frame - settle_frames) as f32 * SIM_DT * speed } else { 0.0 };
        let pos = Vec3::new(dir.x * travel, 0.0, dir.z * travel);
        let root = Transform {
            pos: Vec3::new(pos.x, hilly_terrain(pos.x, pos.z), pos.z),
            rot: root_rot,
            scale: Vec3::ONE,
        };
        let vel = if moving { dir * speed } else { Vec3::ZERO };
        let mut pose = Pose::bind_pose(&skel);
        let report = solver.update(&mut pose, &skel, SIM_DT, &root, vel, 0.0, &hilly_terrain);
        assert!(report.max_stance_slip_m.is_finite());
        assert!(report.max_ik_error_m.is_finite());
        assert!(report.pelvis_world_rot.is_finite());
        assert!(report.pelvis_pitch_rad.is_finite() && report.pelvis_roll_rad.is_finite());
        assert!(pose.is_finite(), "quadruped pose non-finite at frame {frame}");
        let globals = fk_globals(&skel, &pose.locals);
        for (j, m) in globals.iter().enumerate() {
            assert!(m.w_axis.truncate().is_finite(), "joint {j} non-finite at frame {frame}");
        }
        assert_eq!(
            report.stance_slip_violations, 0,
            "stance slip violation at frame {frame}: t={t:.3} root={:?} max_slip={:.5} m limbs={:?}",
            root.pos,
            report.max_stance_slip_m,
            report.limbs.iter().map(|l| (l.is_swinging, l.stance_slip_m, l.ik_error_m, l.reachable, l.foot_world, l.planted_world)).collect::<Vec<_>>()
        );
        max_slip = max_slip.max(report.max_stance_slip_m);
        max_ik_err = max_ik_err.max(report.max_ik_error_m);
        max_tilt = max_tilt.max(report.pelvis_tilt_angle_rad);
        for (j, local) in pose.locals.iter().enumerate() {
            assert!(local.pos.is_finite() && local.rot.is_finite());
            let err = joint_limit_error(&skel, j, local.rot);
            assert!(err.is_finite());
            max_limit_err = max_limit_err.max(err);
        }
        for (i, limb) in report.limbs.iter().enumerate() {
            let foot_world = limb.foot_world;
            assert!(foot_world.is_finite(), "paw {i} non-finite at frame {frame}");
            if !limb.is_swinging && limb.stance_weight > 0.92 {
                grounded_frames[i] += 1;
                let expected_y = hilly_terrain(foot_world.x, foot_world.z) + rest_heights[i];
                let err = (foot_world.y - expected_y).abs();
                max_paw_error = max_paw_error.max(err);
                assert!(
                    err < 0.006,
                    "paw {i} terrain height error {:.5} m at frame {frame}",
                    err
                );
            }
        }
        let pitch = report.pelvis_pitch_rad;
        let roll = report.pelvis_roll_rad;
        min_pitch = min_pitch.min(pitch);
        max_pitch = max_pitch.max(pitch);
        min_roll = min_roll.min(roll);
        max_roll = max_roll.max(roll);
        if prev_valid {
            max_pitch_step = max_pitch_step.max((pitch - prev_pitch).abs());
            max_roll_step = max_roll_step.max((roll - prev_roll).abs());
        }
        prev_pitch = pitch;
        prev_roll = roll;
        prev_valid = true;
    }

    assert!(grounded_frames.iter().all(|&n| n > 40), "not all paws grounded: {grounded_frames:?}");
    assert!(report_touchdowns(&solver) > 8, "quadruped gait did not step enough");
    assert!(max_slip < 0.002, "quadruped stance slip {:.5} m >= 2 mm", max_slip);
    assert!(max_paw_error < 0.006, "paw terrain tracking error {:.5} m", max_paw_error);
    assert!(max_ik_err < 0.06, "quadruped IK error {:.5} m", max_ik_err);
    assert!(max_limit_err < 0.02, "joint limit error {:.3} rad", max_limit_err);
    assert!(
        max_pitch - min_pitch > 3.0f32.to_radians(),
        "pelvis pitch did not adapt: range {:.2} deg",
        (max_pitch - min_pitch).to_degrees()
    );
    assert!(
        max_roll - min_roll > 2.0f32.to_radians(),
        "pelvis roll did not adapt: range {:.2} deg",
        (max_roll - min_roll).to_degrees()
    );
    assert!(
        max_pitch_step < 0.12 && max_roll_step < 0.12,
        "pelvis orientation stepped abruptly: pitch {:.4}, roll {:.4} rad/frame",
        max_pitch_step,
        max_roll_step
    );
    assert!(max_tilt <= 0.70, "pelvis tilt exceeded slope clamp: {:.3} rad", max_tilt);
    println!(
        "quadruped gym: paw_tracking_err={:.4} mm stance_slip={:.4} mm ik_err={:.4} mm \
         pitch_range={:.2} deg roll_range={:.2} deg max_step=({:.4},{:.4}) rad grounded={grounded_frames:?}",
        max_paw_error * 1000.0,
        max_slip * 1000.0,
        max_ik_err * 1000.0,
        (max_pitch - min_pitch).to_degrees(),
        (max_roll - min_roll).to_degrees(),
        max_pitch_step,
        max_roll_step,
    );
}

fn report_touchdowns(solver: &QuadrupedGaitSolver) -> u32 {
    solver.limb_states.iter().map(|s| s.sweep_count).sum()
}

// ---------------------------------------------------------------------------
// 3. Articulated PD-motor impact flinch & recovery gym
// ---------------------------------------------------------------------------

#[test]
fn articulated_pd_motor_impact_flinch_and_recovery() {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let floor = Obb::new(Vec3::new(0.0, -0.25, 0.0), Vec3::new(10.0, 0.25, 10.0), Quat::IDENTITY);
    w.add_static(floor, nocturne_core::SurfaceKind::Rock, 0);
    let cfg = RagdollChainConfig {
        link_count: 4,
        link_length: 0.32,
        radius: 0.06,
        density: 250.0,
        stiffness: 240.0,
        damping: 34.0,
        max_torque: 140.0,
        swing_limit: Some(0.9),
        twist_limit: Some((-0.7, 0.7)),
        ..Default::default()
    };
    let anchor_pos = Vec3::new(0.0, 1.8, 0.0);
    let anchor_rot = Quat::IDENTITY;
    let mut chain = ActiveRagdollChain::spawn(&mut w, cfg, anchor_pos, anchor_rot, Vec3::NEG_Y)
        .expect("ragdoll spawn");
    let last = cfg.link_count - 1;

    // Settle the chain held upright by its 3-DOF spherical PD motors.
    for _ in 0..150 {
        chain.drive_rest(&mut w, anchor_pos, anchor_rot);
        w.step(SIM_DT);
    }
    let rest_tip = chain.link_tip_world(&w, last).expect("rest tip");
    let rest_tip_center = chain.link_pose(&w, last).expect("rest center").0;
    let rest_err = rest_tip.distance(anchor_pos + Vec3::NEG_Y * (cfg.link_count as f32 * cfg.link_length));
    assert!(rest_err < 0.08, "chain did not settle at rest pose: {rest_err:.4} m");

    // Sharp lateral hit impulse at the tip link.
    let hit_point = rest_tip + Vec3::new(0.0, 0.05, 0.0);
    assert!(w.apply_impulse_at_point(chain.links[last], Vec3::new(4.5, 0.4, 0.0), hit_point));
    let mut peak_lateral = 0.0f32;
    let mut peak_velocity = 0.0f32;
    for _ in 0..14 {
        chain.drive_rest(&mut w, anchor_pos, anchor_rot);
        w.step(SIM_DT);
        let tip = chain.link_tip_world(&w, last).expect("tip after hit");
        assert!(tip.is_finite(), "tip non-finite after impact");
        peak_lateral = peak_lateral.max((tip - rest_tip).dot(Vec3::X).abs());
        for &h in &chain.links {
            let b = w.body(h).expect("link body");
            assert!(b.pos.is_finite() && b.rot.is_finite());
            assert!(b.linvel.is_finite() && b.angvel.is_finite());
            peak_velocity = peak_velocity.max(b.linvel.length());
        }
    }

    // PD motors pull the chain back toward the animated rest pose.
    for _ in 0..220 {
        chain.drive_rest(&mut w, anchor_pos, anchor_rot);
        w.step(SIM_DT);
    }
    let recovered_tip = chain.link_tip_world(&w, last).expect("recovered tip");
    let recovered_center = chain.link_pose(&w, last).expect("recovered center").0;
    let recovery_err = recovered_tip.distance(rest_tip);
    let center_err = recovered_center.distance(rest_tip_center);
    assert!(peak_lateral > 0.08, "impact did not flinch the chain: {peak_lateral:.4} m");
    assert!(peak_lateral < 2.0, "ragdoll exploded on impact: {peak_lateral:.3} m");
    assert!(peak_velocity < 30.0, "impact velocity exploded: {peak_velocity:.2} m/s");
    assert!(recovered_tip.is_finite() && recovered_center.is_finite());
    assert!(recovery_err < 0.08, "chain did not recover toward target pose: {recovery_err:.4} m");
    assert!(center_err < 0.08, "tip link center did not recover: {center_err:.4} m");
    for &h in &chain.links {
        let b = w.body(h).expect("link body");
        assert!(b.pos.is_finite() && b.rot.is_finite());
        assert!(b.linvel.is_finite() && b.angvel.is_finite());
        assert!(b.pos.distance(anchor_pos) < 4.0, "link drifted/exploded: {:?}", b.pos);
    }
    println!(
        "pd impact gym: rest_err={:.2} mm peak_lateral={:.1} mm peak_vel={:.2} m/s \
         recovery_err={:.2} mm center_err={:.2} mm",
        rest_err * 1000.0,
        peak_lateral * 1000.0,
        peak_velocity,
        recovery_err * 1000.0,
        center_err * 1000.0
    );
}
