//! W7-2A acceptance tests for `nocturne_anim`.

use std::time::Instant;

use glam::{Quat, Vec3};
use nocturne_core::Transform;
use nocturne_rig::{DualQuat, JointRole, Skeleton};

use nocturne_anim::*;

fn warrior() -> Skeleton {
    Skeleton::humanoid_warrior()
}

fn wyvern() -> Skeleton {
    Skeleton::winged_quadruped_wyvern()
}

fn warrior_clips(skel: &Skeleton) -> Vec<Clip> {
    warrior_skills::build_all(skel)
}

fn wyvern_clips(skel: &Skeleton) -> Vec<Clip> {
    wyvern_skills::build_all(skel)
}

fn find_clip<'a>(clips: &'a [Clip], name: &str) -> &'a Clip {
    clips
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("missing clip {name}"))
}

fn integrate_root(root: &mut Transform, delta: &Transform) {
    let world_delta = root.rot * delta.pos;
    root.pos += world_delta;
    root.rot = (delta.rot * root.rot).normalize();
}

fn max_joint_angle_diff(a: &Pose, b: &Pose) -> f32 {
    let n = a.locals.len().min(b.locals.len());
    let mut worst = 0.0f32;
    for i in 0..n {
        worst = worst.max(quat_angle(a.locals[i].rot, b.locals[i].rot));
    }
    worst
}

// ---------------------------------------------------------------------------
// A1.1
// ---------------------------------------------------------------------------
#[test]
fn inertialization_transition_is_c2_smooth_without_pop() {
    let skel = warrior();
    let clips = warrior_clips(&skel);
    let combo = find_clip(&clips, "combo_1_diagonal_cleave");
    let dodge = find_clip(&clips, "dodge_roll_forward");
    let dt = 1.0 / 60.0;

    // Step combo up to t = 0.35 s (mid-swing interrupt).
    let mut times = Vec::new();
    let mut t = 0.0f32;
    while t <= 0.35 + 1e-6 {
        times.push(t);
        t += dt;
    }
    let mut poses: Vec<Pose> = Vec::new();
    for (i, &tt) in times.iter().enumerate() {
        let prev = if i == 0 { 0.0 } else { times[i - 1] };
        poses.push(combo.sample_pose(&skel, tt).clone());
        let (p, _) = combo.sample(&skel, tt, prev);
        poses[i] = p;
    }
    let prev_pose = poses[poses.len() - 1].clone();
    let prev_prev_pose = poses[poses.len() - 2].clone();
    let new_pose = dodge.sample_pose(&skel, 0.0);

    let mut inertializer = Inertializer::new(&skel);
    let blend_s = 0.24f32;
    inertializer.trigger_transition(&prev_pose, &prev_prev_pose, &new_pose, dt, blend_s);
    assert!(inertializer.is_active(), "inertializer should be active after trigger");

    let mut last = prev_pose.clone();
    let mut max_step = 0.0f32;
    let mut max_step_at = 0.0f32;
    let mut target_final = new_pose;
    let mut t_dodge = 0.0f32;
    let frames = 90;
    for f in 0..frames {
        t_dodge += dt;
        let mut target = dodge.sample_pose(&skel, t_dodge);
        inertializer.apply(&mut target, dt);
        let step = max_joint_angle_diff(&last, &target);
        if step > max_step {
            max_step = step;
            max_step_at = f as f32 * dt;
        }
        last = target.clone();
        target_final = target;
    }
    // Converges cleanly to the target once the inertialization window is done.
    let final_target = dodge.sample_pose(&skel, t_dodge);
    let convergence = max_joint_angle_diff(&target_final, &final_target);
    println!(
        "A1.1 inertialization: max per-frame joint step = {:.4} rad @ {:.3}s (limit 0.35), convergence = {:.6} rad",
        max_step, max_step_at, convergence
    );
    assert!(
        max_step < 0.35,
        "transition popped: max joint angular step {max_step:.4} rad/frame at {max_step_at:.3}s"
    );
    assert!(
        convergence < 0.01,
        "pose failed to converge to target after inertialization: {convergence:.5} rad"
    );
    assert!(!inertializer.is_active(), "inertializer should be done after 1.5 s");
}

// ---------------------------------------------------------------------------
// A1.2
// ---------------------------------------------------------------------------
#[test]
fn two_handed_greatsword_offhand_ik_locks_within_1mm() {
    let skel = warrior();
    let clips = warrior_clips(&skel);
    let targets = [
        "guard_idle",
        "combo_1_diagonal_cleave",
        "combo_2_rising_backhand",
        "combo_3_lions_claw_flip",
        "parry_deflect",
    ];
    let mut worst_error = 0.0f32;
    let mut worst_clip = "";
    let mut locked_frames = 0usize;
    for name in targets {
        let clip = find_clip(&clips, name);
        assert!(clip.two_handed_grip, "{name} must author a two-handed grip");
        let mut animator = CharacterAnimator::new(&skel, clip.clone());
        let dt = clip.duration_s / 180.0;
        for _ in 0..180 {
            let step = animator.step(&skel, dt, &|_, _| 0.0);
            let err = offhand_hilt_error(
                &step.pose,
                &skel,
                "hand_r_grip",
                GREATSWORD_HILT_SECONDARY_LOCAL,
            );
            if err > worst_error {
                worst_error = err;
                worst_clip = name;
            }
            locked_frames += 1;
            assert!(
                err < 0.001,
                "off-hand hilt error {:.5} m on {} at t={:.3}s (> 1 mm)",
                err,
                name,
                animator.time_s
            );
        }
    }
    println!(
        "A1.2 off-hand hilt lock: max error = {:.4} mm over {} frames (worst clip {}), limit 1.0 mm",
        worst_error * 1000.0,
        locked_frames,
        worst_clip
    );
}

// ---------------------------------------------------------------------------
// A1.3
// ---------------------------------------------------------------------------
#[test]
fn foot_locking_eliminates_foot_skate_on_humanoid_and_wyvern() {
    fn check_clip(skel: &Skeleton, clip: &Clip, frames: usize, label: &str) -> (f32, f32) {
        let bind = skel.bind_positions();
        let mut state = FootLockState::new(skel);
        let mut root = Transform::IDENTITY;
        let dt = clip.duration_s / frames as f32;
        let mut t = 0.0f32;
        let mut pins: std::collections::BTreeMap<(FootId, u32), Vec3> = std::collections::BTreeMap::new();
        let mut max_drift = 0.0f32;
        let mut max_v_err = 0.0f32;
        for _ in 0..frames {
            let prev_t = t;
            let next_t = if clip.looping {
                (t + dt) % clip.duration_s
            } else {
                (t + dt).min(clip.duration_s)
            };
            if next_t < prev_t - 1e-6 {
                pins.clear();
            }
            let (mut pose, _) = clip.sample(skel, next_t, prev_t);
            integrate_root(&mut root, &pose.root_delta.clone());
            let _report = apply_foot_locking(
                &mut pose,
                skel,
                clip,
                next_t,
                dt,
                &mut state,
                &root,
                &|_, _| 0.0,
            );
            let globals = fk_globals(skel, &pose.locals);
            for interval in &clip.foot_locks {
                if !interval.contains(next_t) {
                    continue;
                }
                let Some(joint) = skel.joint_index(interval.foot.joint_name()) else { continue };
                let foot_local = globals[joint].w_axis.truncate();
                let foot_world = root.pos + root.rot * foot_local;
                let key = (interval.foot, (interval.t_start * 1000.0).round() as u32);
                let pin = *pins.entry(key).or_insert(foot_world);
                let drift = (foot_world.x - pin.x).hypot(foot_world.z - pin.z);
                max_drift = max_drift.max(drift);
                let rest_h = bind[joint].y;
                let v_err = (foot_world.y - rest_h).abs();
                max_v_err = max_v_err.max(v_err);
            }
            t = next_t;
        }
        println!(
            "A1.3 foot lock {}: max horizontal skate = {:.3} mm, max vertical ground error = {:.3} mm",
            label,
            max_drift * 1000.0,
            max_v_err * 1000.0
        );
        (max_drift, max_v_err)
    }
    let w = warrior();
    let wclips = warrior_clips(&w);
    for name in ["walk_forward", "combo_1_diagonal_cleave"] {
        let clip = find_clip(&wclips, name);
        let (drift, verr) = check_clip(&w, clip, 180, name);
        assert!(drift < 0.005, "{name}: foot drift {:.4} m >= 5 mm", drift);
        assert!(verr < 0.002, "{name}: vertical ground error {:.4} m >= 2 mm", verr);
    }
    let wy = wyvern();
    let yclips = wyvern_clips(&wy);
    for name in ["prowl_idle", "rear_double_claw_combo"] {
        let clip = find_clip(&yclips, name);
        let (drift, verr) = check_clip(&wy, clip, 180, name);
        assert!(drift < 0.005, "{name}: foot drift {:.4} m >= 5 mm", drift);
        assert!(verr < 0.002, "{name}: vertical ground error {:.4} m >= 2 mm", verr);
    }
}

// ---------------------------------------------------------------------------
// A1.4
// ---------------------------------------------------------------------------
#[test]
fn all_warrior_and_wyvern_skills_respect_joint_limits_and_pass_deformation_qa() {
    let w = warrior();
    let wy = wyvern();
    let wclips = warrior_clips(&w);
    let yclips = wyvern_clips(&wy);

    // Every named skill required by the wave-7 spec is compiled.
    for name in warrior_skills::WARRIOR_CLIP_NAMES {
        assert!(wclips.iter().any(|c| c.name == name), "missing warrior clip {name}");
    }
    for name in wyvern_skills::WYVERN_CLIP_NAMES {
        assert!(yclips.iter().any(|c| c.name == name), "missing wyvern clip {name}");
    }
    println!(
        "A1.4 skills: {} warrior clips, {} wyvern clips",
        wclips.len(),
        yclips.len()
    );
    assert_eq!(wclips.len(), warrior_skills::WARRIOR_CLIP_NAMES.len());
    assert_eq!(yclips.len(), wyvern_skills::WYVERN_CLIP_NAMES.len());

    let mut worst_limit_err = 0.0f32;
    let mut worst_limit_clip = String::new();
    let mut worst_limit_joint = String::new();
    for (skel, clips) in [(w.clone(), wclips.clone()), (wy.clone(), yclips.clone())] {
        for clip in &clips {
            assert!(clip.duration_s > 0.1, "{}: invalid duration", clip.name);
            // Notify window validity.
            let mut open_windows: std::collections::BTreeMap<String, f32> = std::collections::BTreeMap::new();
            let mut prev_time = -1.0f32;
            for ev in &clip.notifies {
                assert!(ev.time_s.is_finite(), "{}: non-finite notify time", clip.name);
                assert!(ev.time_s >= 0.0 && ev.time_s <= clip.duration_s + 1e-5, "{}: notify out of range {}", clip.name, ev.time_s);
                assert!(ev.time_s >= prev_time - 1e-6, "{}: notifies not sorted", clip.name);
                prev_time = ev.time_s;
                match &ev.kind {
                    AnimNotifyKind::HitboxActive { id, socket_start, socket_end, active } => {
                        assert!(!socket_start.is_empty() && !socket_end.is_empty());
                        let key = format!("hitbox:{id}");
                        if *active {
                            assert!(open_windows.insert(key, ev.time_s).is_none(), "{}: nested hitbox {id}", clip.name);
                        } else {
                            let t_on = open_windows.remove(&key).unwrap_or_else(|| panic!("{}: hitbox {id} closed without opening", clip.name));
                            assert!(ev.time_s > t_on, "{}: zero-length hitbox {id}", clip.name);
                        }
                    }
                    AnimNotifyKind::IFrameWindow { active } => {
                        let key = "iframe".to_string();
                        if *active {
                            assert!(open_windows.insert(key, ev.time_s).is_none());
                        } else {
                            let t_on = open_windows.remove(&key).unwrap_or_else(|| panic!("{}: iframe closed without opening", clip.name));
                            assert!(ev.time_s > t_on);
                        }
                    }
                    AnimNotifyKind::ParryWindow { active } => {
                        let key = "parry".to_string();
                        if *active {
                            assert!(open_windows.insert(key, ev.time_s).is_none());
                        } else {
                            let t_on = open_windows.remove(&key).unwrap_or_else(|| panic!("{}: parry closed without opening", clip.name));
                            assert!(ev.time_s > t_on);
                        }
                    }
                    AnimNotifyKind::ComboCancelWindow { active } => {
                        let key = "cancel".to_string();
                        if *active {
                            assert!(open_windows.insert(key, ev.time_s).is_none());
                        } else {
                            let t_on = open_windows.remove(&key).unwrap_or_else(|| panic!("{}: cancel closed without opening", clip.name));
                            assert!(ev.time_s > t_on);
                        }
                    }
                    AnimNotifyKind::BladeTrail { active, intensity, color } => {
                        assert!(intensity.is_finite() && color.iter().all(|c| c.is_finite()));
                        let key = "trail".to_string();
                        if *active {
                            assert!(open_windows.insert(key, ev.time_s).is_none());
                        } else {
                            let t_on = open_windows.remove(&key).unwrap_or_else(|| panic!("{}: trail closed without opening", clip.name));
                            assert!(ev.time_s > t_on);
                        }
                    }
                    AnimNotifyKind::FootPlant { intensity, .. } => assert!(intensity.is_finite()),
                    AnimNotifyKind::AudioCue { tag, intensity } => {
                        assert!(!tag.is_empty() && intensity.is_finite());
                    }
                    AnimNotifyKind::CameraShake { trauma } => assert!(trauma.is_finite() && *trauma >= 0.0),
                    AnimNotifyKind::HitStop { duration_s } => assert!(duration_s.is_finite() && *duration_s > 0.0),
                    AnimNotifyKind::DustBurst { socket, intensity } => {
                        assert!(!socket.is_empty() && intensity.is_finite());
                    }
                }
            }
            assert!(open_windows.is_empty(), "{}: unclosed notify windows {:?}", clip.name, open_windows.keys().collect::<Vec<_>>());

            // Per-frame pose, joint limit and DQS QA.
            let samples = 90usize;
            for s in 0..=samples {
                let t = clip.duration_s * s as f32 / samples as f32;
                let pose = clip.sample_pose(&skel, t);
                assert!(pose.is_finite(), "{}: non-finite pose at t={t}", clip.name);
                for (j, tr) in pose.locals.iter().enumerate() {
                    assert!(tr.pos.is_finite() && tr.scale.is_finite() && tr.rot.is_finite());
                    assert!((tr.rot.length() - 1.0).abs() < 1e-3, "{}: non-unit quat joint {j}", clip.name);
                }
                // Joint limits: exact swing-twist clamp error.
                for (j, jd) in skel.joints.iter().enumerate() {
                    if jd.limit.is_some() {
                        let err = joint_limit_error(&skel, j, pose.locals[j].rot);
                        if err > worst_limit_err {
                            worst_limit_err = err;
                            worst_limit_clip = clip.name.clone();
                            worst_limit_joint = jd.name.clone();
                        }
                        assert!(
                            err < 0.03,
                            "{}: joint {} exceeds limits by {:.4} rad at t={:.3}s",
                            clip.name,
                            jd.name,
                            err,
                            t
                        );
                    }
                }
                // Elbows/knees: verify anatomical bend direction (no hyperextension).
                for (role, max_bend) in [
                    (JointRole::ForearmL, 2.6f32),
                    (JointRole::ForearmR, 2.6),
                    (JointRole::ShinL, 2.25),
                    (JointRole::ShinR, 2.25),
                ] {
                    for (j, jd) in skel.joints.iter().enumerate() {
                        if jd.role != role {
                            continue;
                        }
                        let delta = (pose.locals[j].rot * jd.bind_local.rot.conjugate()).normalize();
                        let angle = 2.0 * delta.w.abs().min(1.0).acos();
                        assert!(
                            angle <= max_bend + 0.15,
                            "{}: joint {} hyperextended {:.3} rad at t={:.3}s",
                            clip.name,
                            jd.name,
                            angle,
                            t
                        );
                    }
                }
                // DQS palette generation: valid unit dual quaternions.
                let palette = skin_palette(&skel, &pose);
                assert_eq!(palette.len(), skel.joints.len());
                for dq in &palette {
                    assert!(dq.real.is_finite() && dq.dual.is_finite(), "{}: non-finite DQS", clip.name);
                    assert!((dq.real.length() - 1.0).abs() < 1e-3, "{}: non-unit DQS real", clip.name);
                    assert!(dq.real.dot(dq.dual).abs() < 1e-2, "{}: DQS dual not orthogonal", clip.name);
                    let p = Vec3::new(0.2, 1.1, -0.3);
                    assert!(dq.transform_point(p).is_finite());
                }
            }
        }
    }
    println!(
        "A1.4 joint limit QA: max clamp error = {:.5} rad ({} / {})",
        worst_limit_err, worst_limit_clip, worst_limit_joint
    );

    // Specific skill requirements.
    let combo1 = find_clip(&wclips, "combo_1_diagonal_cleave");
    let combo2 = find_clip(&wclips, "combo_2_rising_backhand");
    let combo3 = find_clip(&wclips, "combo_3_lions_claw_flip");
    let dodge_f = find_clip(&wclips, "dodge_roll_forward");
    let dodge_s = find_clip(&wclips, "dodge_roll_side");
    let parry = find_clip(&wclips, "parry_deflect");
    let riposte = find_clip(&wclips, "riposte_lunge_thrust");
    let stagger = find_clip(&wclips, "hit_stagger_heavy");
    for c in [combo1, combo2, combo3, riposte, parry] {
        assert!(c.two_handed_grip, "{}: must be two-handed", c.name);
    }
    for c in [combo1, combo2, combo3, riposte] {
        assert!(c.notifies.iter().any(|e| matches!(e.kind, AnimNotifyKind::HitboxActive { active: true, .. })), "{}: missing hitbox", c.name);
        assert!(c.notifies.iter().any(|e| matches!(e.kind, AnimNotifyKind::BladeTrail { active: true, .. })), "{}: missing blade trail", c.name);
    }
    for c in [dodge_f, dodge_s] {
        assert!(c.iframe_active_at(c.duration_s * 0.2), "{}: IFrameWindow not active mid-roll", c.name);
        assert!(!c.iframe_active_at(c.duration_s * 0.95), "{}: IFrameWindow should have closed at end", c.name);
    }
    assert!(parry.parry_active_at(parry.duration_s * 0.3), "parry_deflect: ParryWindow not active");
    assert!(!parry.parry_active_at(0.01), "parry_deflect: ParryWindow active too early");

    let yrear = find_clip(&yclips, "rear_double_claw_combo");
    let ytail = find_clip(&yclips, "whip_tail_spin_270");
    let ypounce = find_clip(&yclips, "wing_leaping_pounce");
    for c in [yrear, ytail, ypounce] {
        assert!(c.notifies.iter().any(|e| matches!(e.kind, AnimNotifyKind::HitboxActive { active: true, .. })));
        assert!(c.notifies.iter().any(|e| matches!(e.kind, AnimNotifyKind::BladeTrail { active: true, .. })));
    }

    // Non-zero root motion on lunges / rolls / pounces / leaps / staggers.
    let total_motion = |c: &Clip| -> f32 {
        let d = c.root_motion.sample_delta(0.0, c.duration_s, c.looping);
        d.pos.length() + (quat_angle(d.rot, Quat::IDENTITY) * 0.5)
    };
    for c in [riposte, dodge_f, dodge_s, combo3, ytail, ypounce, stagger] {
        let m = total_motion(c);
        assert!(m > 0.5, "{}: root motion {:.3} is not non-zero", c.name, m);
    }
    let pounce_total = ypounce.root_motion.sample_delta(0.0, ypounce.duration_s, false);
    assert!(pounce_total.pos.z.abs() > 5.5, "wing_leaping_pounce must launch ~6 m, got {:.2}", pounce_total.pos.z);
    let peak_y = (0..60)
        .map(|k| {
            let t = 1.28 - 0.40;
            let _ = t;
            let tt = 0.40 + 0.88 * k as f32 / 59.0;
            ypounce.root_motion.sample(tt).pos.y
        })
        .fold(0.0f32, f32::max);
    assert!(peak_y > 1.5, "wing_leaping_pounce ballistic arc peak too low: {:.2}", peak_y);
    let riposte_total = riposte.root_motion.sample_delta(0.0, riposte.duration_s, false);
    assert!(riposte_total.pos.z < -1.0, "riposte_lunge_thrust must lunge > 1 m forward");
    let dodge_f_total = dodge_f.root_motion.sample_delta(0.0, dodge_f.duration_s, false);
    assert!(dodge_f_total.pos.z < -2.0, "dodge_roll_forward must roll > 2 m");
    let tail_yaw = ytail.root_motion.sample(ytail.duration_s).yaw_rad - ytail.root_motion.sample(0.0).yaw_rad;
    assert!(
        tail_yaw > 4.5,
        "whip_tail_spin_270 must rotate ~270 degrees, got {:.2} rad",
        tail_yaw
    );
    let _ = (RootMotionTrack::new(0.1), JointRole::Pelvis);
}

// ---------------------------------------------------------------------------
// A1.5
// ---------------------------------------------------------------------------
#[test]
fn swept_blade_tracker_and_ribbon_produce_valid_mesh() {
    let skel = warrior();
    let clips = warrior_clips(&skel);
    let clip = find_clip(&clips, "combo_1_diagonal_cleave");
    let mut tracker = SweptWeaponTracker::new([0.75, 0.88, 1.0]).with_substeps(8).with_history(48, 0.30);
    let mut animator = CharacterAnimator::new(&skel, clip.clone());
    let frames = 120usize;
    let dt = clip.duration_s / frames as f32;
    let mut active_frames = 0usize;
    let mut last_time = 0.0f32;
    for _ in 0..frames {
        let step = animator.step(&skel, dt, &|_, _| 0.0);
        let t = last_time + dt;
        last_time = t;
        let active = clip.hitbox_active_at(t, 0);
        if active {
            active_frames += 1;
        }
        let globals = fk_globals(&skel, &step.pose.locals);
        let base = skel
            .socket_world_transform("blade_base", &globals)
            .map(|tr| step.root_world.transform_point(tr.pos))
            .expect("blade_base socket");
        let tip = skel
            .socket_world_transform("blade_tip", &globals)
            .map(|tr| step.root_world.transform_point(tr.pos))
            .expect("blade_tip socket");
        tracker.push_frame(base, tip, t, active, 1.0);
    }
    assert!(active_frames >= 10, "hitbox window never became active ({active_frames} frames)");
    assert!(!tracker.hit_segments.is_empty(), "no swept hit segments recorded");
    // Continuity: consecutive sub-segments connect exactly.
    for pair in tracker.hit_segments.windows(2) {
        let a = pair[0];
        let b = pair[1];
        assert!(a.base_end.distance(b.base_start) < 1e-4, "base discontinuity between swept segments");
        assert!(a.tip_end.distance(b.tip_start) < 1e-4, "tip discontinuity between swept segments");
    }
    // Sub-stepping: fast swing creates more segments than frames.
    assert!(tracker.hit_segments.len() > active_frames, "swept tracker did not sub-step");
    let arc = tracker.total_hit_arc_length();
    assert!(arc > 2.0, "blade sweep arc too small: {arc:.2} m");
    // No single sub-segment can jump across the whole huge gap (tunnel guard).
    let max_step = tracker
        .hit_segments
        .iter()
        .map(|s| s.tip_start.distance(s.tip_end))
        .fold(0.0f32, f32::max);
    assert!(max_step < 0.35, "swept tip sub-step too large ({max_step:.3} m) — tunneling risk");

    let mesh = tracker.build_trail_mesh(last_time);
    assert!(!mesh.is_empty(), "blade trail mesh is empty");
    assert!(mesh.is_consistent(), "blade trail mesh attributes inconsistent");
    assert!(mesh.positions.len() >= 8, "too few trail vertices: {}", mesh.positions.len());
    assert!(mesh.indices.len() >= 12, "too few trail indices: {}", mesh.indices.len());
    assert!(mesh.indices.len() % 3 == 0);
    let max_alpha = mesh.colors.iter().map(|c| c[3]).fold(0.0f32, f32::max);
    assert!(max_alpha > 0.05, "trail alpha is fully decayed: {max_alpha}");
    println!(
        "A1.5 blade tracker: {} swept segments ({} active frames), arc {:.2} m, max sub-step {:.3} m, mesh {} verts / {} tris",
        tracker.hit_segments.len(),
        active_frames,
        arc,
        max_step,
        mesh.positions.len(),
        mesh.indices.len() / 3
    );
}

// ---------------------------------------------------------------------------
// A1.6
// ---------------------------------------------------------------------------
#[test]
fn runtime_perf_budget_2_heroes_full_ik_and_springs() {
    let w = warrior();
    let wy = wyvern();
    let wclips = warrior_clips(&w);
    let yclips = wyvern_clips(&wy);
    let wclip = find_clip(&wclips, "combo_1_diagonal_cleave").clone();
    let yclip = find_clip(&yclips, "rear_double_claw_combo").clone();
    let mut wa = CharacterAnimator::new(&w, wclip).with_lock_on(true);
    let mut ya = CharacterAnimator::new(&wy, yclip).with_lock_on(true);
    let dt = 1.0f32 / 60.0;
    let ground = |_: f32, _: f32| 0.0f32;
    // Warm-up.
    for _ in 0..32 {
        let ws = wa.step(&w, dt, &ground);
        let pal_w = skin_palette(&w, &ws.pose);
        let ys = ya.step(&wy, dt, &ground);
        let pal_y = skin_palette(&wy, &ys.pose);
        assert_eq!(pal_w.len(), 58);
        assert_eq!(pal_y.len(), 74);
        assert_eq!(ws.pose.locals.len(), 58);
        assert_eq!(ys.pose.locals.len(), 74);
    }
    let iterations = 600usize;
    let start = Instant::now();
    let mut checksum = 0.0f32;
    for _ in 0..iterations {
        let ws = wa.step(&w, dt, &ground);
        let pal_w: Vec<DualQuat> = skin_palette(&w, &ws.pose);
        checksum += pal_w[0].real.w + ws.pose.locals[0].pos.y;
        let ys = ya.step(&wy, dt, &ground);
        let pal_y: Vec<DualQuat> = skin_palette(&wy, &ys.pose);
        checksum += pal_y[0].real.w + ys.pose.locals[0].pos.y;
    }
    let elapsed = start.elapsed();
    let ms_per_frame = elapsed.as_secs_f64() * 1000.0 / iterations as f64;
    println!(
        "A1.6 runtime perf: 2 heroes (58 + 74 bones, full pipeline) = {:.4} ms/frame (budget 0.5 ms/frame), checksum {:.3}",
        ms_per_frame, checksum
    );
    assert!(checksum.is_finite());
    assert!(
        ms_per_frame < 0.5,
        "2-hero runtime exceeded 0.5 ms/frame budget: {:.4} ms/frame",
        ms_per_frame
    );
}



