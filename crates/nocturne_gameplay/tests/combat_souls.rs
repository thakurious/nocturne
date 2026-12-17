//! Milestone 1C acceptance tests: action-combat timeline/input buffer/hit-resolution priority and the
//! free-orbit / lock-on Souls boss camera rig on humanoid and giant winged targets.

use glam::Vec3;
use nocturne_core::Obb;
use nocturne_gameplay::{
    CancelKind, CancelWindow, CombatActionDef, CombatActionId, CombatInput, CombatantState, CombatantStats,
    HitResolution, IncomingHit, InputBuffer, LockOnTarget, SoulsCameraRig, StaticProbe, LIGHT_HITSTOP_S,
};
use nocturne_render::Camera;

fn light() -> CombatActionDef {
    CombatActionDef {
        id: CombatActionId::LIGHT_ATTACK,
        name: "light".into(),
        clip_name: "combo_1".into(),
        duration_s: 0.60,
        active_start_s: 0.15,
        active_end_s: 0.28,
        tracking_lock_s: 0.15,
        stamina_cost: 15.0,
        damage: 20.0,
        poise_damage: 20.0,
        hitstop_s: LIGHT_HITSTOP_S,
        cancel_windows: vec![
            CancelWindow::new(CancelKind::Dodge, 0.30, 0.52),
            CancelWindow::new(CancelKind::ComboChain(CombatActionId::LIGHT_ATTACK), 0.30, 0.55),
        ],
        max_turn_rate_rad_s: 6.0,
        ..CombatActionDef::default()
    }
}

fn dodge() -> CombatActionDef {
    CombatActionDef {
        id: CombatActionId::DODGE,
        name: "dodge".into(),
        clip_name: "dodge_roll".into(),
        duration_s: 0.65,
        active_start_s: 0.0,
        active_end_s: 0.0,
        tracking_lock_s: 0.0,
        iframe_start_s: 0.05,
        iframe_end_s: 0.38,
        stamina_cost: 22.0,
        damage: 0.0,
        poise_damage: 0.0,
        hitstop_s: 0.0,
        cancel_windows: Vec::new(),
        max_turn_rate_rad_s: 9.0,
        ..CombatActionDef::default()
    }
}

fn parry() -> CombatActionDef {
    CombatActionDef {
        id: CombatActionId::PARRY,
        name: "parry".into(),
        clip_name: "parry_deflect".into(),
        duration_s: 0.55,
        active_start_s: 0.12,
        active_end_s: 0.18,
        tracking_lock_s: 0.12,
        parry_start_s: 0.05,
        parry_end_s: 0.25,
        stamina_cost: 18.0,
        damage: 0.0,
        poise_damage: 0.0,
        hitstop_s: 0.0,
        cancel_windows: vec![CancelWindow::new(CancelKind::Dodge, 0.25, 0.50)],
        max_turn_rate_rad_s: 8.0,
        ..CombatActionDef::default()
    }
}

fn boss_heavy() -> CombatActionDef {
    CombatActionDef {
        id: CombatActionId::HEAVY_ATTACK,
        name: "boss_slam".into(),
        clip_name: "rear_double_claw".into(),
        duration_s: 1.20,
        active_start_s: 0.65,
        active_end_s: 0.82,
        tracking_lock_s: 0.50,
        stamina_cost: 0.0,
        damage: 55.0,
        poise_damage: 45.0,
        hitstop_s: 0.095,
        camera_trauma: 0.75,
        attack_reach_m: 4.5,
        warp_start_s: 0.35,
        warp_end_s: 0.65,
        cancel_windows: vec![CancelWindow::new(CancelKind::Dodge, 0.90, 1.10)],
        max_turn_rate_rad_s: 1.8,
        ..CombatActionDef::default()
    }
}

fn actions() -> Vec<CombatActionDef> {
    vec![light(), dodge(), parry(), boss_heavy()]
}

fn project_in_fov(cam: &Camera, point: Vec3, aspect: f32) -> bool {
    let rel = point - cam.pos;
    let depth = rel.dot(cam.forward());
    if depth <= cam.near {
        return false;
    }
    let tan_v = (cam.fov_y * 0.5).tan();
    let tan_h = tan_v * aspect;
    (rel.dot(cam.up()).abs() / depth <= tan_v * 0.98) && (rel.dot(cam.right()).abs() / depth <= tan_h * 0.98)
}

#[test]
fn souls_framing_frames_warrior_and_giant_boss_at_all_ranges() {
    let player = Vec3::ZERO;
    let player_head = player + Vec3::Y * 1.85;
    let aspect = 16.0 / 9.0;

    for &dist in &[2.5f32, 6.0, 15.0] {
        let boss_pos = Vec3::new(0.0, 0.0, -dist);
        let mut human = SoulsCameraRig::new();
        let mut boss_rig = SoulsCameraRig::new();
        let human_target = LockOnTarget::humanoid(boss_pos);
        let boss_target = LockOnTarget::giant_boss(boss_pos);
        for _ in 0..240 {
            human.update_lock_on(player, human_target, None, 1.0 / 60.0);
            boss_rig.update_lock_on(player, boss_target, None, 1.0 / 60.0);
        }
        let hc = human.camera();
        let dc = boss_rig.camera();
        for (cam, target, name) in [(hc, human_target, "humanoid"), (dc, boss_target, "giant_boss")] {
            assert!(cam.pos.is_finite() && cam.rot.is_finite() && cam.fov_y.is_finite(), "{name} NaN");
            assert!(cam.pos.y > 0.4, "{name} camera underground: {}", cam.pos.y);
            assert!(cam.pos.z > 0.0, "{name} camera should be behind the player");
            assert!(cam.forward().z < -0.5, "{name} camera should face the boss side");
            // Pitch is gentle: never pointing straight at the sky or ground.
            let pitch_deg = cam.forward().y.clamp(-1.0, 1.0).asin().to_degrees().abs();
            assert!(pitch_deg < 25.0, "{name} at {dist} m pitch {pitch_deg} deg");

            // Both the player's feet/head and the boss's top/wing tips stay in frame.
            let boss_top = target.position + Vec3::Y * target.height_m;
            let wing_left = target.position + Vec3::new(-target.radius_m, target.height_m * 0.55, 0.0);
            let wing_right = target.position + Vec3::new(target.radius_m, target.height_m * 0.55, 0.0);
            for (label, point) in [
                ("player_feet", player),
                ("player_head", player_head),
                ("boss_top", boss_top),
                ("wing_left", wing_left),
                ("wing_right", wing_right),
            ] {
                assert!(
                    project_in_fov(&cam, point, aspect),
                    "{name} at {dist} m: {label} {point:?} is outside the FOV from {:?}",
                    cam.pos
                );
            }
        }
        assert!(
            boss_rig.current_distance() > human.current_distance() + 0.2,
            "giant boss at {dist} m should pull back further: {} vs {}",
            boss_rig.current_distance(),
            human.current_distance()
        );
    }

    // Close looming giant widens framing compared with a distant boss.
    let mut near = SoulsCameraRig::new();
    let mut far = SoulsCameraRig::new();
    for _ in 0..240 {
        near.update_lock_on(Vec3::ZERO, LockOnTarget::giant_boss(Vec3::new(0.0, 0.0, -2.5)), None, 1.0 / 60.0);
        far.update_lock_on(Vec3::ZERO, LockOnTarget::giant_boss(Vec3::new(0.0, 0.0, -15.0)), None, 1.0 / 60.0);
    }
    assert!(near.current_distance() > far.current_distance() + 0.2);
}

#[test]
fn souls_camera_wall_clearance_punch_fov_and_smooth_orbit() {
    // Wall behind the player (camera arm points toward +Z at yaw 0).
    let wall_face_z = 2.8f32;
    let wall = Obb::axis_aligned(Vec3::new(0.0, 2.0, 3.0), Vec3::new(4.0, 4.0, 0.2));
    let probe = StaticProbe::from_geometry(vec![wall], None);

    let mut rig = SoulsCameraRig::new();
    rig.config.base_distance = 5.0;
    for _ in 0..240 {
        rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), Some(&probe), 1.0 / 60.0);
        let c = rig.camera();
        assert!(c.pos.is_finite() && c.rot.is_finite());
        assert!(
            c.pos.z <= wall_face_z - rig.config.wall_clearance_m + 1e-3,
            "lock camera penetrated wall: z={}",
            c.pos.z
        );
        assert!(!(c.pos.x.abs() < 4.0 && c.pos.z > wall_face_z && c.pos.y < 6.0), "camera inside wall box");
    }

    // Free orbit also clears the wall.
    let mut free = SoulsCameraRig::new();
    free.pitch = 0.0;
    free.orbit_distance = 5.0;
    for _ in 0..240 {
        free.update_free(Vec3::ZERO, glam::Vec2::ZERO, 0.0, Some(&probe), 1.0 / 60.0);
        let c = free.camera();
        assert!(c.pos.z <= wall_face_z - free.config.wall_clearance_m + 1e-3);
    }

    // Directional impact micro-punch and FOV breathe.
    let before = rig.camera();
    rig.trigger_punch(Vec3::new(-1.0, 0.0, 0.0), 1.2);
    rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), Some(&probe), 1.0 / 60.0);
    let punched = rig.camera();
    assert!((punched.pos - before.pos).dot(Vec3::NEG_X) > 1e-4, "punch should move along impact dir");
    assert!(rig.punch_offset().length() < 0.3);

    let base_fov = before.fov_y.to_degrees();
    rig.trigger_fov_breathe_weight(0.0);
    let boost_min = rig.camera().fov_y.to_degrees() - base_fov;
    assert!((boost_min - 3.0).abs() < 1e-3, "weight 0 should breathe +3 deg, got {boost_min}");
    rig.trigger_fov_breathe_weight(1.0);
    let boost_max = rig.camera().fov_y.to_degrees() - base_fov;
    assert!((boost_max - 6.0).abs() < 1e-3, "weight 1 should breathe +6 deg, got {boost_max}");

    for _ in 0..240 {
        rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), Some(&probe), 1.0 / 60.0);
    }
    assert!(rig.punch_offset().length() < 1e-4, "punch decays");
    assert!(rig.fov_breathe_deg() < 0.05, "fov breathe relaxes");

    // Deterministic and continuous while rolling around a giant boss.
    let mut a = SoulsCameraRig::new();
    let mut b = SoulsCameraRig::new();
    let boss = LockOnTarget::giant_boss(Vec3::new(0.0, 0.0, 0.0));
    let dt = 1.0 / 60.0;
    let mut prev: Option<Camera> = None;
    for tick in 0..900 {
        let angle = tick as f32 * dt * 1.5;
        let player = Vec3::new(2.0 * angle.sin(), 0.0, 2.0 * angle.cos());
        a.update_lock_on(player, boss, None, dt);
        b.update_lock_on(player, boss, None, dt);
        let ca = a.camera();
        let cb = b.camera();
        assert_eq!(ca.pos.to_array().map(f32::to_bits), cb.pos.to_array().map(f32::to_bits));
        assert!(ca.pos.is_finite() && ca.rot.is_finite());
        if let Some(p) = prev {
            assert!(ca.pos.distance(p.pos) < 0.5, "camera snapped {} m at tick {tick}", ca.pos.distance(p.pos));
            assert!(ca.rot.angle_between(p.rot) < 0.12, "camera rotation snapped at tick {tick}");
        }
        prev = Some(ca);
    }
}

#[test]
fn combat_and_camera_60hz_boss_duel_soak() {
    let actions = actions();
    let dt = 1.0 / 60.0;
    let mut player = CombatantState::new(CombatantStats::default());
    let mut boss = CombatantState::new(CombatantStats {
        max_hp: 1200.0,
        max_poise: 260.0,
        stamina_regen_per_s: 0.0,
        stamina_regen_delay_s: 0.0,
        ..CombatantStats::default()
    });
    let mut player_buf = InputBuffer::default();
    let mut boss_buf = InputBuffer::default();
    let mut cam = SoulsCameraRig::new();
    let wall = Obb::axis_aligned(Vec3::new(0.0, 3.0, 18.0), Vec3::new(30.0, 6.0, 0.3));
    let probe = StaticProbe::from_geometry(vec![wall], None);

    player.facing_yaw_rad = 0.0;
    boss.facing_yaw_rad = std::f32::consts::PI;
    let mut resolutions = [0usize; 6];

    for tick in 0..1800u32 {
        // Player pressure: combos, last-moment dodges, parries.
        match tick % 71 {
            0 | 18 => player_buf.push(CombatInput::LightAttack),
            34 => player_buf.push(CombatInput::Dodge { dir_local: glam::Vec2::new(1.0, 0.0) }),
            48 => player_buf.push(CombatInput::Parry),
            _ => {}
        }
        // Boss telegraphs heavy slams periodically.
        if tick % 130 == 5 {
            boss_buf.push(CombatInput::HeavyAttack);
        }

        let pr = player.step(dt, &actions, &mut player_buf);
        let br = boss.step(dt, &actions, &mut boss_buf);

        // Boss active hitbox resolves against the player with facing/guard/parry/i-frame checks.
        if br.hitbox_active && boss.register_hit_target(1) {
            let incoming = IncomingHit::new(55.0, 45.0, 0.095, boss.facing_dir())
                .with_attacker(2)
                .with_stamina_damage(35.0);
            let res = player.resolve_incoming_hit(&incoming, Some(&mut boss));
            match res {
                HitResolution::Evaded => resolutions[0] += 1,
                HitResolution::Parried => resolutions[1] += 1,
                HitResolution::Blocked { .. } => resolutions[2] += 1,
                HitResolution::GuardBroken { .. } => resolutions[3] += 1,
                HitResolution::Hit { .. } => resolutions[4] += 1,
                HitResolution::StanceBroken { .. } => resolutions[5] += 1,
            }
        }
        // Player active hitbox resolves against the boss (no double-hit per swing).
        if pr.hitbox_active && player.register_hit_target(2) {
            let incoming = IncomingHit::new(20.0, 20.0, LIGHT_HITSTOP_S, player.facing_dir()).with_attacker(1);
            let _ = boss.resolve_incoming_hit(&incoming, Some(&mut player));
        }

        // Camera lock-on stays framed and clear of the arena wall.
        let boss_offset = 6.5 + 1.5 * ((tick as f32) * dt * 0.4).sin();
        let player_pos = Vec3::new(0.0, 0.0, boss_offset - 6.5);
        let boss_pos = Vec3::new(0.0, 0.0, -6.5);
        cam.update_lock_on(player_pos, LockOnTarget::giant_boss(boss_pos), Some(&probe), dt);
        let c = cam.camera();
        assert!(c.pos.is_finite() && c.rot.is_finite() && c.fov_y.is_finite());
        assert!(c.pos.z <= 18.0 - cam.config.wall_clearance_m + 1e-3);
        assert!(c.pos.y > 0.3);

        for v in [player.hp, player.stamina, player.poise, boss.hp, boss.poise, c.pos.y, c.fov_y] {
            assert!(v.is_finite(), "non-finite at tick {tick}");
        }
    }
    assert!(boss.hp < 1200.0, "player should land at least some damage in the soak");
    assert!(resolutions.iter().sum::<usize>() > 0, "boss should attack and resolve against player");
}
