//! Milestone 1B physics tests: 3-DOF spherical PD motors, active ragdoll chain
//! recovery and deterministic swept blade-vs-hurtbox queries.

use crate::*;
use glam::{Quat, Vec3};
use nocturne_core::{Obb, SurfaceKind, SIM_DT};

fn build_spherical_motor_world(target: Quat, limits: Option<AngularLimits>) -> (PhysicsWorld, BodyHandle, JointHandle) {
    let mut w = PhysicsWorld::new(Vec3::ZERO);
    let mut ad = BodyDesc::new(Shape::Sphere { radius: 0.05 }, Vec3::ZERO);
    ad.fixed = true;
    let anchor = w.add_body(ad);
    let mut ld = BodyDesc::new(Shape::Capsule { radius: 0.1, half_height: 0.25 }, Vec3::ZERO);
    ld.density = 800.0;
    ld.can_sleep = false;
    ld.linear_damping = 0.0;
    ld.angular_damping = 0.0;
    let link = w.add_body(ld);
    let joint = w
        .add_joint(JointDesc::SphericalMotor {
            body_a: anchor,
            body_b: link,
            anchor_a: Vec3::ZERO,
            anchor_b: Vec3::ZERO,
            motor: AngularPdMotor { stiffness: 120.0, damping: 20.0, max_torque: 500.0, target_rot: target },
            limits,
        })
        .expect("spherical motor joint");
    (w, link, joint)
}

#[test]
fn spherical_pd_motor_tracks_quaternion_targets_and_runtime_updates() {
    let target = Quat::from_rotation_z(0.6);
    let (mut w, link, joint) = build_spherical_motor_world(target, None);
    for _ in 0..180 {
        w.step(SIM_DT);
    }
    let rot = w.body(link).unwrap().rot;
    assert!(rot.is_finite());
    let err = rot.angle_between(target);
    println!("spherical motor initial target err {:.4} rad", err);
    assert!(err < 0.05, "PD motor did not reach target: {err}");

    // Runtime target retargeting through the wrapper API.
    let target2 = (Quat::from_rotation_x(0.35) * Quat::from_rotation_y(-0.4)).normalize();
    assert!(w.set_joint_target_rotation(joint, target2, 120.0, 20.0, 500.0));
    for _ in 0..180 {
        w.step(SIM_DT);
    }
    let rot2 = w.body(link).unwrap().rot;
    let err2 = rot2.angle_between(target2);
    println!("spherical motor retarget err {:.4} rad", err2);
    assert!(err2 < 0.05, "PD motor did not track runtime target: {err2}");

    // Invalid wrapper inputs must be rejected without panicking.
    assert!(!w.set_joint_target_rotation(joint, Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0), 10.0, 1.0, 10.0));
    assert!(!w.set_joint_target_rotation(joint, target2, -1.0, 1.0, 10.0));
    assert!(!w.set_joint_target_rotation(JointHandle(999, 0), target2, 10.0, 1.0, 10.0));
}

#[test]
fn spherical_motor_limits_clamp_swing_and_plain_joint_rejects_target() {
    let target = Quat::from_rotation_z(1.2);
    let limits = Some(AngularLimits { swing_rad: Some(0.35), twist_rad: None });
    let (mut w, link, _joint) = build_spherical_motor_world(target, limits);
    for _ in 0..180 {
        w.step(SIM_DT);
    }
    let rot = w.body(link).unwrap().rot;
    let (axis, angle) = rot.to_axis_angle();
    // Rotation stays around Z (axis == +Z or -Z) and is limited near 0.35 rad.
    assert!(axis.z.abs() > 0.99 || angle < 1e-4, "unexpected swing axis {axis:?}");
    println!("spherical motor limited angle {:.4} rad", angle);
    assert!(angle <= 0.38, "swing limit exceeded: {angle}");
    assert!(angle > 0.20, "motor did not approach limit: {angle}");

    // A plain spherical joint has no motor axes and must reject target updates.
    let mut w2 = PhysicsWorld::new(Vec3::ZERO);
    let mut ad = BodyDesc::new(Shape::Sphere { radius: 0.05 }, Vec3::ZERO);
    ad.fixed = true;
    let a = w2.add_body(ad);
    let b = w2.add_body(BodyDesc::new(Shape::Sphere { radius: 0.1 }, Vec3::ZERO));
    let plain = w2
        .add_joint(JointDesc::Spherical { body_a: a, body_b: b, anchor_a: Vec3::ZERO, anchor_b: Vec3::ZERO })
        .unwrap();
    assert!(!w2.set_joint_target_rotation(plain, Quat::IDENTITY, 10.0, 1.0, 1.0));
}

#[test]
fn apply_impulse_at_point_validates_and_produces_torque() {
    let mut w = PhysicsWorld::new(Vec3::ZERO);
    let mut desc = BodyDesc::new(Shape::Box { half: Vec3::splat(0.5) }, Vec3::ZERO);
    desc.density = 10.0;
    let b = w.add_body(desc);
    assert!(w.apply_impulse_at_point(b, Vec3::new(0.0, 0.0, 40.0), Vec3::new(0.5, 0.0, 0.0)));
    let body = w.body(b).unwrap();
    assert!(body.linvel.z > 1.0, "linear velocity not applied: {:?}", body.linvel);
    assert!(body.angvel.y.abs() > 0.5, "point impulse did not create torque: {:?}", body.angvel);
    assert!(!w.apply_impulse_at_point(b, Vec3::new(f32::NAN, 0.0, 0.0), Vec3::ZERO));
    assert!(!w.apply_impulse_at_point(BodyHandle(404, 0), Vec3::X, Vec3::ZERO));
    let mut fixed_desc = BodyDesc::new(Shape::Sphere { radius: 0.2 }, Vec3::ZERO);
    fixed_desc.fixed = true;
    let fixed = w.add_body(fixed_desc);
    assert!(!w.apply_impulse_at_point(fixed, Vec3::X, Vec3::ZERO));
}

#[test]
fn active_ragdoll_chain_recoils_from_impulse_and_recovers_to_animation() {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let floor = Obb::new(Vec3::new(0.0, -0.25, 0.0), Vec3::new(10.0, 0.25, 10.0), Quat::IDENTITY);
    w.add_static(floor, SurfaceKind::Rock, 0);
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

    // Settle held by PD motors against gravity.
    for _ in 0..150 {
        chain.drive_rest(&mut w, anchor_pos, anchor_rot);
        w.step(SIM_DT);
    }
    let rest_tip = chain.link_tip_world(&w, last).unwrap();
    let expect_tip = anchor_pos + Vec3::NEG_Y * (cfg.link_count as f32 * cfg.link_length);
    println!(
        "ragdoll rest tip {:?} ideal {:?} err {:.4}",
        rest_tip,
        expect_tip,
        rest_tip.distance(expect_tip)
    );
    assert!(
        rest_tip.distance(expect_tip) < 0.08,
        "chain did not settle near rest pose: tip {:?} vs {:?}",
        rest_tip,
        expect_tip
    );

    // Impulse at a point on the tip link causes genuine physical recoil.
    let hit_point = rest_tip + Vec3::new(0.0, 0.05, 0.0);
    let ok = w.apply_impulse_at_point(chain.links[last], Vec3::new(3.5, 1.0, 0.0), hit_point);
    assert!(ok);
    let mut max_recoil = 0.0f32;
    for _ in 0..12 {
        chain.drive_rest(&mut w, anchor_pos, anchor_rot);
        w.step(SIM_DT);
        if let Some(tip) = chain.link_tip_world(&w, last) {
            assert!(tip.is_finite());
            max_recoil = max_recoil.max(tip.distance(rest_tip));
        }
    }
    println!("ragdoll peak recoil {:.4} m", max_recoil);
    assert!(max_recoil > 0.08, "impact did not produce visible recoil: {max_recoil}");

    // PD motors pull the chain smoothly back toward the animated rest pose.
    for _ in 0..200 {
        chain.drive_rest(&mut w, anchor_pos, anchor_rot);
        w.step(SIM_DT);
    }
    let recovered_tip = chain.link_tip_world(&w, last).unwrap();
    let recovered_err = recovered_tip.distance(rest_tip);
    println!("ragdoll recovery error {:.4} m", recovered_err);
    assert!(recovered_tip.is_finite());
    assert!(recovered_err < 0.08, "chain did not recover toward rest pose: {recovered_err}");

    // Driving toward a bent animated target bends the chain away from straight.
    let bend = [
        Quat::from_rotation_z(0.22),
        Quat::from_rotation_z(0.22),
        Quat::from_rotation_z(0.18),
        Quat::from_rotation_z(0.15),
    ];
    for _ in 0..150 {
        chain.drive_local(&mut w, anchor_pos, anchor_rot, &bend);
        w.step(SIM_DT);
    }
    let bent_tip = chain.link_tip_world(&w, last).unwrap();
    let bend_disp = bent_tip.distance(recovered_tip);
    println!("ragdoll bent target displacement {:.4} m", bend_disp);
    assert!(bent_tip.is_finite() && bend_disp > 0.05, "target pose did not bend chain: {bend_disp}");
    for &b in &chain.links {
        let body = w.body(b).unwrap();
        assert!(body.pos.is_finite() && body.rot.is_finite());
        assert!(body.linvel.is_finite() && body.angvel.is_finite());
    }
}

#[test]
fn swept_blade_hurtbox_exact_contact_and_no_tunneling() {
    // Vertical torso capsule along Y from 0..1, radius 0.25.
    let torso = HurtboxCapsule {
        id: 7,
        a: Vec3::new(0.0, 0.0, 0.0),
        b: Vec3::new(0.0, 1.0, 0.0),
        radius: 0.25,
        zone_tag: 3,
    };
    // Horizontal blade along X at y=0.5 swinging in +Z from z=-1 to z=+1.
    let base_prev = Vec3::new(-0.5, 0.5, -1.0);
    let tip_prev = Vec3::new(0.5, 0.5, -1.0);
    let base_curr = Vec3::new(-0.5, 0.5, 1.0);
    let tip_curr = Vec3::new(0.5, 0.5, 1.0);
    let hits = sweep_blade_against_hurtboxes(base_prev, tip_prev, base_curr, tip_curr, &[torso], 8);
    assert_eq!(hits.len(), 1, "expected a single first-contact hit");
    let h = hits[0];
    assert_eq!(h.capsule_id, 7);
    assert_eq!(h.zone_tag, 3);
    // Contact happens at z = -radius = -0.25 -> t = (-0.25 - (-1)) / 2 = 0.375.
    assert!((h.t_sweep - 0.375).abs() < 1e-4, "t_sweep {}", h.t_sweep);
    assert!(h.hit_point.distance(Vec3::new(0.0, 0.5, -0.25)) < 2e-3, "hit_point {:?}", h.hit_point);
    assert!(h.hit_normal.distance(Vec3::new(0.0, 0.0, -1.0)) < 2e-3, "hit_normal {:?}", h.hit_normal);
    assert!((h.hit_normal.length() - 1.0).abs() < 1e-5);
    assert!(h.hit_normal.dot(Vec3::new(0.0, 0.5, -0.25) - Vec3::new(0.0, 0.5, 0.0)) > 0.0);

    // Extreme single-step sweep (substeps=1) still cannot tunnel; auto
    // sub-stepping resolves the exact same first contact.
    let fast = sweep_blade_against_hurtboxes(base_prev, tip_prev, base_curr, tip_curr, &[torso], 1);
    assert_eq!(fast.len(), 1);
    assert!((fast[0].t_sweep - 0.375).abs() < 1e-4);
    assert!(fast[0].hit_point.distance(Vec3::new(0.0, 0.5, -0.25)) < 2e-3);

    // A miss returns no hits.
    let miss = sweep_blade_against_hurtboxes(
        Vec3::new(-0.5, 2.0, -1.0),
        Vec3::new(0.5, 2.0, -1.0),
        Vec3::new(-0.5, 2.0, 1.0),
        Vec3::new(0.5, 2.0, 1.0),
        &[torso],
        8,
    );
    assert!(miss.is_empty());

    // Multiple capsules: deterministic sorted first contacts with correct ids/zones.
    let arm = HurtboxCapsule {
        id: 2,
        a: Vec3::new(0.0, 0.5, 0.7),
        b: Vec3::new(0.0, 0.5, 1.0),
        radius: 0.1,
        zone_tag: 9,
    };
    let hits_multi = sweep_blade_against_hurtboxes(base_prev, tip_prev, base_curr, tip_curr, &[torso, arm], 8);
    assert_eq!(hits_multi.len(), 2);
    assert!(hits_multi[0].t_sweep <= hits_multi[1].t_sweep);
    assert_eq!(hits_multi[0].capsule_id, 7);
    assert_eq!(hits_multi[1].capsule_id, 2);
    assert_eq!(hits_multi[1].zone_tag, 9);

    // Starting already touching records t_sweep = 0 without NaN.
    let overlap = sweep_blade_against_hurtboxes(
        Vec3::new(-0.5, 0.5, -0.1),
        Vec3::new(0.5, 0.5, -0.1),
        Vec3::new(-0.5, 0.5, 0.2),
        Vec3::new(0.5, 0.5, 0.2),
        &[torso],
        4,
    );
    assert_eq!(overlap.len(), 1);
    assert!(overlap[0].t_sweep.abs() < 1e-6);
    assert!(overlap[0].hit_point.is_finite() && overlap[0].hit_normal.is_finite());
    assert!((overlap[0].hit_normal.length() - 1.0).abs() < 1e-4);

    // Garbage inputs never panic.
    let bad = [HurtboxCapsule { id: 1, a: Vec3::ZERO, b: Vec3::ZERO, radius: f32::NAN, zone_tag: 0 }];
    assert!(sweep_blade_against_hurtboxes(base_prev, tip_prev, base_curr, tip_curr, &bad, 4).is_empty());
    assert!(sweep_blade_against_hurtboxes(
        Vec3::new(f32::NAN, 0.0, 0.0),
        tip_prev,
        base_curr,
        tip_curr,
        &[torso],
        4
    )
    .is_empty());
}
