//! Wave 6 W6-7 acceptance tests: physical presence (weapon obstruction, lean clearance, body inertia,
//! foot IK) and per-part armor penetration (obliquity, ricochet, layered materials, degradation, perf).

use glam::{Quat, Vec3};
use nocturne_core::{Obb, SurfaceKind};
use nocturne_gameplay::{
    ArmorLayer, ArmorMaterial, DamageKind, FootIkSolver, HitZone, HitZoneShape, HitboxRig, ImpactOutcome,
    LeanController, ProjectileSpec, WeaponObstructionConfig, WeaponObstructionSolver,
};
use nocturne_physics::PhysicsWorld;
use std::time::Instant;

fn single_zone_rig(half: Vec3, layers: Vec<ArmorLayer>) -> HitboxRig {
    HitboxRig::new(vec![HitZone {
        id: 1,
        name: "test_plate",
        part_tag: 1,
        damage_multiplier: 1.0,
        local_pos: Vec3::ZERO,
        local_rot: Quat::IDENTITY,
        shape: HitZoneShape::Box { half_extents: half },
        layers,
    }])
}

fn ray_at_obliquity(deg: f32) -> (Vec3, Vec3) {
    let t = deg.to_radians();
    let dir = Vec3::new(-t.sin(), 0.0, -t.cos());
    let origin = -dir * 2.0;
    (origin, dir)
}

#[test]
fn obliquity_increases_effective_thickness_and_triggers_glancing_ricochet() {
    let proj = ProjectileSpec::ap_rifle();
    let mk = || single_zone_rig(Vec3::new(0.4, 0.4, 0.04), vec![ArmorLayer::new(ArmorMaterial::ROLLED_STEEL, 10.0)]);

    let (o0, d0) = ray_at_obliquity(0.0);
    let r0 = mk().resolve_impact(o0, d0, 5.0, &proj, 11).expect("0 deg hit");
    assert!(matches!(r0.outcome, ImpactOutcome::FullPenetration), "0 deg outcome {:?}", r0.outcome);
    assert!(r0.obliquity_deg.abs() < 0.1, "0 deg hit should be normal incidence: {}", r0.obliquity_deg);

    let (o45, d45) = ray_at_obliquity(45.0);
    let r45 = mk().resolve_impact(o45, d45, 5.0, &proj, 12).expect("45 deg hit");
    assert!(
        matches!(r45.outcome, ImpactOutcome::FullPenetration),
        "45 deg should still penetrate thin steel: {:?}",
        r45.outcome
    );
    let ratio = r45.effective_thickness_mm / r0.effective_thickness_mm;
    assert!((ratio - std::f32::consts::SQRT_2).abs() < 0.01, "45 deg t_eff ratio {ratio}, expected sqrt(2)");
    assert!((r45.obliquity_deg - 45.0).abs() < 0.1, "45 deg obliquity {}", r45.obliquity_deg);

    let (o75, d75) = ray_at_obliquity(75.0);
    let mut rig75 = mk();
    let r75 = rig75.resolve_impact(o75, d75, 5.0, &proj, 13).expect("75 deg hit");
    match r75.outcome {
        ImpactOutcome::Ricochet { deflected_dir, residual_velocity_mps, spark_intensity } => {
            assert!(
                deflected_dir.dot(r75.hit_normal) > 0.0,
                "deflected dir must leave the surface: {deflected_dir:?} vs {:?}",
                r75.hit_normal
            );
            assert!(residual_velocity_mps > 0.0 && residual_velocity_mps < proj.velocity_mps);
            assert!(spark_intensity > 0.3, "glancing ricochet should spark brightly: {spark_intensity}");
        }
        other => panic!("75 deg on steel should ricochet, got {other:?}"),
    }
    assert!(r75.armor_damage > 0.0, "grazing ricochet should abrade the outer layer");
    assert!(rig75.zones[0].layers[0].integrity < 1.0, "outer layer integrity must drop on ricochet");
    assert!(r75.residual_velocity_mps > 0.0);
}

#[test]
fn ap_vs_fmj_vs_slash_against_layered_armor() {
    // Ceramic + Kevlar vest: AP punches through, hollow point stops with reduced blunt trauma.
    let vest_layers = || vec![
        ArmorLayer::new(ArmorMaterial::CERAMIC_COMPOSITE, 18.0),
        ArmorLayer::new(ArmorMaterial::KEVLAR, 12.0),
    ];
    let ap = ProjectileSpec::ap_rifle();
    let hp = ProjectileSpec::hollow_point_rifle();
    let ap_rep = single_zone_rig(Vec3::new(0.3, 0.3, 0.12), vest_layers())
        .resolve_impact(Vec3::new(0.0, 0.0, 2.0), Vec3::NEG_Z, 5.0, &ap, 21)
        .expect("AP hit");
    let hp_rep = single_zone_rig(Vec3::new(0.3, 0.3, 0.12), vest_layers())
        .resolve_impact(Vec3::new(0.0, 0.0, 2.0), Vec3::NEG_Z, 5.0, &hp, 22)
        .expect("HP hit");
    assert!(matches!(ap_rep.outcome, ImpactOutcome::FullPenetration), "AP outcome {:?}", ap_rep.outcome);
    assert!(matches!(hp_rep.outcome, ImpactOutcome::Stopped), "HP outcome {:?}", hp_rep.outcome);
    assert!(hp_rep.health_damage < ap_rep.health_damage, "HP stopped blunt {} vs AP {}", hp_rep.health_damage, ap_rep.health_damage);
    assert!(hp_rep.layer_results.last().map_or(false, |l| !l.penetrated));

    // Melee vs hardened plate: slash glances off, thrust and blunt deliver more armor/blunt transfer.
    let plate_layers = || vec![
        ArmorLayer::new(ArmorMaterial::HARDENED_PLATE, 4.0),
        ArmorLayer::new(ArmorMaterial::FLESH, 100.0),
    ];
    let plate = || single_zone_rig(Vec3::new(0.3, 0.3, 0.03), plate_layers());
    let slash = ProjectileSpec::sword_slash();
    let thrust = ProjectileSpec::sword_thrust();
    let blunt = ProjectileSpec::mace_blunt();

    let (os, ds) = ray_at_obliquity(55.0);
    let slash_rep = plate().resolve_impact(os, ds, 5.0, &slash, 23).expect("slash hit");
    assert!(matches!(slash_rep.outcome, ImpactOutcome::Ricochet { .. }), "slash should glance: {:?}", slash_rep.outcome);

    let thrust_rep = plate()
        .resolve_impact(Vec3::new(0.0, 0.0, 2.0), Vec3::NEG_Z, 5.0, &thrust, 24)
        .expect("thrust hit");
    assert!(
        matches!(thrust_rep.outcome, ImpactOutcome::PartialPenetration | ImpactOutcome::FullPenetration),
        "thrust should bite into the plate: {:?}",
        thrust_rep.outcome
    );
    let blunt_rep = plate()
        .resolve_impact(Vec3::new(0.0, 0.0, 2.0), Vec3::NEG_Z, 5.0, &blunt, 25)
        .expect("blunt hit");
    assert!(matches!(blunt_rep.outcome, ImpactOutcome::Stopped), "blunt should stop on plate: {:?}", blunt_rep.outcome);

    assert!(thrust_rep.armor_damage > slash_rep.armor_damage, "thrust armor {} vs slash {}", thrust_rep.armor_damage, slash_rep.armor_damage);
    assert!(blunt_rep.armor_damage > slash_rep.armor_damage, "blunt armor {} vs slash {}", blunt_rep.armor_damage, slash_rep.armor_damage);
    assert!(blunt_rep.health_damage > slash_rep.health_damage, "blunt trauma {} vs slash {}", blunt_rep.health_damage, slash_rep.health_damage);
    assert!(thrust_rep.health_damage > slash_rep.health_damage, "thrust damage {} vs slash {}", thrust_rep.health_damage, slash_rep.health_damage);
    assert_eq!(slash.damage_kind, DamageKind::MeleeSlash);
    assert_eq!(blunt.damage_kind, DamageKind::MeleeBlunt);
    let _fmj = ProjectileSpec::fmj_rifle();
}

#[test]
fn repeated_hits_degrade_ceramic_plate_until_penetration() {
    let mut rig = single_zone_rig(
        Vec3::new(0.3, 0.3, 0.12),
        vec![
            ArmorLayer::new(ArmorMaterial::CERAMIC_COMPOSITE, 18.0),
            ArmorLayer::new(ArmorMaterial::KEVLAR, 12.0),
        ],
    );
    let mut proj = ProjectileSpec::ap_rifle();
    proj.penetration_rha_mm = 33.0; // just below the pristine ceramic + kevlar resistance

    let origin = Vec3::new(0.0, 0.0, 2.0);
    let dir = Vec3::NEG_Z;
    let mut integrities = Vec::new();
    let mut outcomes = Vec::new();
    for shot in 0..8u64 {
        let before = rig.zones[0].layers[0].integrity;
        let rep = rig.resolve_impact(origin, dir, 5.0, &proj, 100 + shot).expect("shot hit");
        let after = rig.zones[0].layers[0].integrity;
        assert!(after < before, "shot {shot}: integrity must drop ({before} -> {after})");
        integrities.push(after);
        outcomes.push(rep.outcome);
        if matches!(rep.outcome, ImpactOutcome::FullPenetration) {
            break;
        }
    }
    assert!(
        !matches!(outcomes[0], ImpactOutcome::FullPenetration),
        "first shot should be stopped by pristine ceramic, got {:?}",
        outcomes[0]
    );
    assert!(
        matches!(outcomes[0], ImpactOutcome::Stopped | ImpactOutcome::PartialPenetration),
        "first shot should fail to fully penetrate: {:?}",
        outcomes[0]
    );
    let final_outcome = *outcomes.last().unwrap();
    assert!(
        matches!(final_outcome, ImpactOutcome::FullPenetration),
        "degraded ceramic plate must eventually be penetrated, outcomes {outcomes:?}"
    );
    assert!(integrities.len() <= 6, "should penetrate within a few repeated hits: {integrities:?}");
    assert!(integrities[0] < 0.9, "first stop should visibly crack the ceramic: {integrities:?}");
}

#[test]
fn weapon_obstruction_retracts_and_cants_before_wall_clip() {
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    // Wall front face sits at z = -0.90.
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, 1.0, -1.0), Vec3::new(2.0, 1.5, 0.1)),
        SurfaceKind::Concrete,
        1,
    );
    // Adjacent pillar for the lean clamp: inner face at x = +0.44.
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.62, 1.2, 0.0), Vec3::new(0.18, 1.4, 0.6)),
        SurfaceKind::Concrete,
        2,
    );
    let wall_face_z = -0.90f32;
    let dt = 1.0 / 60.0;
    let cfg = WeaponObstructionConfig {
        barrel_length_m: 0.85,
        clearance_radius_m: 0.035,
        ..WeaponObstructionConfig::default()
    };
    let mut solver = WeaponObstructionSolver::new(cfg);

    let mut pivot = Vec3::new(0.0, 1.35, 0.25);
    let aim_dir = Vec3::NEG_Z;
    let up = Vec3::Y;
    let mut last_pullback = 0.0f32;
    let mut max_step = 0.0f32;
    let mut first_obstructed_tip_z: Option<f32> = None;
    let mut pullback_at_first_obstruction = 0.0f32;
    for _ in 0..80 {
        pivot.z -= 1.6 * dt;
        if pivot.z < -0.70 {
            pivot.z = -0.70;
        }
        solver.update(&world, pivot, aim_dir, up, dt);
        let tip_z = pivot.z - solver.effective_barrel_length_m();
        assert!(
            tip_z >= wall_face_z - 1e-3,
            "barrel penetrated wall: tip_z {tip_z} < face {wall_face_z} (pivot {}, pullback {})",
            pivot.z,
            solver.pullback_m
        );
        let step = (solver.pullback_m - last_pullback).abs();
        max_step = max_step.max(step);
        last_pullback = solver.pullback_m;
        if solver.obstructed && first_obstructed_tip_z.is_none() {
            first_obstructed_tip_z = Some(tip_z);
            pullback_at_first_obstruction = solver.pullback_m;
        }
        if pivot.z <= -0.70 {
            break;
        }
    }
    assert!(solver.obstructed, "solver should report obstruction near the wall");
    assert!(solver.pullback_m > 0.55, "barrel should retract substantially: {}", solver.pullback_m);
    assert!(solver.cant_pitch_rad > 0.15, "weapon should cant upward near wall: {}", solver.cant_pitch_rad);
    assert!(solver.cant_yaw_rad.abs() > 0.01, "weapon should cant aside near wall: {}", solver.cant_yaw_rad);
    assert!(max_step < 0.08, "pullback should increase smoothly, max step {max_step}");
    assert!(first_obstructed_tip_z.map_or(false, |z| z >= wall_face_z - 1e-3));
    assert!(pullback_at_first_obstruction > 0.0);

    // Stationary settle: no oscillation/jitter and barrel still clear of the wall.
    let settled_before = solver.pullback_m;
    for _ in 0..60 {
        solver.update(&world, pivot, aim_dir, up, dt);
    }
    let settled = solver.pullback_m;
    assert!((settled - settled_before).abs() < 0.03, "pullback should settle without jitter: {settled_before} -> {settled}");
    for _ in 0..10 {
        let a = solver.pullback_m;
        solver.update(&world, pivot, aim_dir, up, dt);
        assert!((solver.pullback_m - a).abs() < 1e-3, "stationary jitter: {} -> {}", a, solver.pullback_m);
    }

    // Lean clamp against the pillar on the right.
    let mut lean = LeanController::default();
    let base = Vec3::new(0.0, 0.0, 0.0);
    lean.set_target(1.0);
    for _ in 0..120 {
        lean.update(&world, base, Vec3::X, Vec3::Y, dt);
    }
    assert!(lean.effective_lean > 0.4 && lean.effective_lean < 0.95, "pillar should clamp lean: {}", lean.effective_lean);
    assert!(lean.offset.x <= 0.32 + 1e-3, "lean offset clips pillar: {:?}", lean.offset);
    assert!(lean.offset.x > 0.2);
    assert!(lean.roll_rad.abs() <= lean.config.max_roll_rad + 1e-4);

    lean.set_target(-1.0);
    for _ in 0..120 {
        lean.update(&world, base, Vec3::X, Vec3::Y, dt);
    }
    assert!(lean.effective_lean < -0.95, "open side should allow full lean: {}", lean.effective_lean);
    assert!((lean.offset.x + 0.38).abs() < 0.02, "full left lean offset {:?}", lean.offset);
}

#[test]
fn foot_ik_grounds_both_feet_on_stair_step() {
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    // Floor top y = 0.
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, -0.5, 0.0), Vec3::new(6.0, 0.5, 6.0)),
        SurfaceKind::Concrete,
        1,
    );
    // 0.30 m step on the right side: x in [0.10, 1.20], top y = 0.30.
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.65, 0.15, 0.0), Vec3::new(0.55, 0.15, 1.0)),
        SurfaceKind::Concrete,
        2,
    );

    let mut ik = FootIkSolver::default();
    let pose = ik.update(&world, Vec3::new(0.0, 1.0, 0.0), Vec3::X, Vec3::NEG_Z, 1.0 / 60.0);
    assert!(pose.left_grounded && pose.right_grounded, "both feet should be grounded");
    assert!((pose.left_foot_y - 0.0).abs() < 0.005, "left foot y {} expected 0", pose.left_foot_y);
    assert!((pose.right_foot_y - 0.30).abs() < 0.005, "right foot y {} expected 0.30", pose.right_foot_y);
    assert!((ik.left_foot_y - 0.0).abs() < 0.005);
    assert!((ik.right_foot_y - 0.30).abs() < 0.005);
    assert!(pose.left_normal.dot(Vec3::Y) > 0.999);
    assert!(pose.right_normal.dot(Vec3::Y) > 0.999);
    assert!(pose.pelvis_drop_y <= 0.0, "pelvis drop must be non-positive: {}", pose.pelvis_drop_y);
    assert!((pose.pelvis_drop_y + 0.08).abs() < 0.005, "expected -0.08 m pelvic drop, got {}", pose.pelvis_drop_y);
    assert!((pose.left_foot_pos.x + 0.15).abs() < 1e-4);
    assert!((pose.right_foot_pos.x - 0.15).abs() < 1e-4);
    assert!(pose.left_foot_pos.y.abs() < 0.005);
    assert!((pose.right_foot_pos.y - 0.30).abs() < 0.005);
}

#[test]
fn hitbox_raycast_perf_budget() {
    let mut warm = HitboxRig::armored_knight();
    assert_eq!(warm.zones.len(), 10);
    for i in 0..20u64 {
        let x = (i as f32 / 20.0 - 0.5) * 0.3;
        let origin = Vec3::new(x, 1.16, 3.0);
        let dir = Vec3::new(0.0, 1.16, 0.0) - origin;
        let _ = warm.resolve_impact(origin, dir, 5.0, &ProjectileSpec::ap_rifle(), i);
    }

    let mut rig = HitboxRig::armored_knight();
    let proj = ProjectileSpec::ap_rifle();
    let start = Instant::now();
    let mut hits = 0u32;
    for i in 0..1000u64 {
        let fx = (i % 23) as f32 / 23.0;
        let fy = ((i * 7) % 19) as f32 / 19.0;
        let target = if i % 2 == 0 {
            Vec3::new((fx - 0.5) * 0.30, 0.96 + fy * 0.42, 0.0) // cuirass/fauld
        } else {
            Vec3::new((fx - 0.5) * 0.14, 1.56 + fy * 0.16, 0.0) // helmet
        };
        let origin = Vec3::new((fx - 0.5) * 0.5, target.y + 0.05, 3.0);
        let dir = (target - origin).normalize();
        if rig.resolve_impact(origin, dir, 5.0, &proj, i).is_some() {
            hits += 1;
        }
    }
    let elapsed = start.elapsed();
    let total_ms = elapsed.as_secs_f64() * 1000.0;
    let per_impact_us = elapsed.as_secs_f64() * 1e6 / 1000.0;
    println!(
        "[W6-7 perf] 1000 impacts on 10-zone HitboxRig: {:.4} ms total, {:.4} us/impact, {hits} hits",
        total_ms, per_impact_us
    );
    assert_eq!(hits, 1000, "all benchmark rays should hit a zone");
    assert!(total_ms < 2.0, "1000 impacts exceeded 2.0 ms budget: {total_ms:.4} ms");
    assert!(per_impact_us < 2.0, "per-impact time exceeded 2 us: {per_impact_us:.4} us");
}

