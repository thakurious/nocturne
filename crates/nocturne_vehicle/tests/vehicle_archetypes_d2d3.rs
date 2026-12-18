//! Deterministic tests for the nine calibrated vehicle archetypes, articulated doors/cockpit
//! controls and the multi-mode TPS/FPS/Hood camera rig.

use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, SurfaceKind, SIM_DT};
use nocturne_physics::PhysicsWorld;
use nocturne_vehicle::{
    CockpitCameraConfig, DoorLatchEvent, DoorSlot, OccupancyState, Vehicle, VehicleArchetype,
    VehicleArticulation, VehicleCameraMode, VehicleCameraRig, VehicleClass, VehicleInput,
    MAX_DOOR_ANGLE_RAD,
};

fn flat_world(size: usize, cell: f32) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let half = (size as f32 - 1.0) * cell * 0.5;
    let hf = Heightfield::new_flat(size, size, cell, Vec3::new(-half, 0.0, -half));
    world.set_heightfield(hf, SurfaceKind::Concrete);
    world
}

fn spawn_flat(world: &mut PhysicsWorld, arch: &VehicleArchetype) -> Vehicle {
    Vehicle::spawn(
        world,
        arch.desc,
        Vec3::new(0.0, arch.desc.ride_height(), 0.0),
        Quat::IDENTITY,
    )
}

#[test]
fn archetypes_spawn_finite_and_order_by_top_speed() {
    let all = VehicleArchetype::all();
    assert_eq!(all.len(), 9);
    assert_eq!(VehicleClass::all().len(), 9);
    let mut ids = Vec::new();

    for arch in all {
        assert!(!ids.contains(&arch.class.id()), "duplicate class id {}", arch.class.id());
        ids.push(arch.class.id());
        assert!(arch.top_speed_kmh >= 110.0 && arch.top_speed_kmh <= 310.0);
        assert!(arch.accel_0_100_s.is_finite() && arch.accel_0_100_s > 0.0);
        assert!(arch.comfortable_decel_mps2.is_finite() && arch.comfortable_decel_mps2 > 0.0);
        assert!(arch.min_turn_radius_m.is_finite() && arch.min_turn_radius_m > 0.0);
        assert!(arch.body_roll_gain.is_finite() && arch.body_roll_gain > 0.0);
        assert!(arch.driver_eye_local.is_finite());
        assert!(arch.steering_wheel_local.is_finite());
        assert!(arch.door_hinges_local.iter().all(|h| h.is_finite()));
        assert!(!arch.sound_profile_id.is_empty());
        assert_eq!(arch.desc.name, arch.name);

        let mut world = flat_world(160, 1.0);
        let mut v = spawn_flat(&mut world, &arch);
        assert!(v.pose_pos.is_finite());
        assert!(v.desc.ride_height().is_finite() && v.desc.ride_height() > 0.0);
        for _ in 0..45 {
            v.step(&mut world, VehicleInput::default(), SIM_DT);
            assert!(v.pose_pos.is_finite(), "{} chassis pos non-finite", arch.name);
            assert!(v.pose_rot.is_finite(), "{} chassis rot non-finite", arch.name);
            assert!(v.velocity.is_finite(), "{} velocity non-finite", arch.name);
            assert!(v.rpm().is_finite() && v.rpm() > 0.0, "{} rpm invalid", arch.name);
            for i in 0..4 {
                let w = v.wheel_state(i);
                assert!(w.contact_point.is_finite() && w.slip_ratio.is_finite() && w.slip_angle.is_finite());
            }
        }
        assert!(v.is_grounded(), "{} should settle grounded", arch.name);
        assert!(v.speed_kmh() < 1.0, "{} crept at rest: {} km/h", arch.name, v.speed_kmh());
        let art = VehicleArticulation::new(&arch);
        assert_eq!(art.occupancy, OccupancyState::Empty);
        assert_eq!(art.door_angle(DoorSlot::FrontLeft), 0.0);
    }

    // Calibrated top-speed ordering across the class spectrum.
    let order = [
        VehicleClass::CyberHypercar,
        VehicleClass::CorpInterceptor,
        VehicleClass::MuscleCoupe,
        VehicleClass::LuxurySedan,
        VehicleClass::CityTaxi,
        VehicleClass::UrbanSuv,
        VehicleClass::CompactHatchback,
        VehicleClass::DeliveryVan,
        VehicleClass::HeavyFreightTruck,
    ];
    for pair in order.windows(2) {
        let a = VehicleArchetype::for_class(pair[0]);
        let b = VehicleArchetype::for_class(pair[1]);
        assert!(
            a.top_speed_kmh > b.top_speed_kmh,
            "{:?} ({}) should be faster than {:?} ({})",
            pair[0],
            a.top_speed_kmh,
            pair[1],
            b.top_speed_kmh
        );
    }
    assert_eq!(VehicleArchetype::for_class(VehicleClass::CyberHypercar).top_speed_kmh, 310.0);
    assert_eq!(VehicleArchetype::for_class(VehicleClass::HeavyFreightTruck).top_speed_kmh, 110.0);

    // Physics acceleration check: hypercar pulls away decisively faster than the freight truck.
    let hyper = VehicleArchetype::for_class(VehicleClass::CyberHypercar);
    let truck = VehicleArchetype::for_class(VehicleClass::HeavyFreightTruck);
    let mut w1 = flat_world(220, 2.0);
    let mut w2 = flat_world(220, 2.0);
    let mut vh = spawn_flat(&mut w1, &hyper);
    let mut vt = spawn_flat(&mut w2, &truck);
    for _ in 0..180 {
        vh.step(&mut w1, VehicleInput { throttle: 1.0, ..Default::default() }, SIM_DT);
        vt.step(&mut w2, VehicleInput { throttle: 1.0, ..Default::default() }, SIM_DT);
    }
    assert!(vh.pose_pos.is_finite() && vt.pose_pos.is_finite());
    assert!(
        vh.speed_kmh() > vt.speed_kmh() * 1.5,
        "hypercar {} km/h vs truck {} km/h after 3 s",
        vh.speed_kmh(),
        vt.speed_kmh()
    );
}

#[test]
fn articulation_doors_occupancy_steering_and_lights() {
    let arch = VehicleArchetype::for_class(VehicleClass::LuxurySedan);
    let mut art = VehicleArticulation::new(&arch);
    assert_eq!(art.occupancy, OccupancyState::Empty);

    // Door open then close with latch events.
    art.toggle_door(DoorSlot::FrontLeft);
    assert!(art.door_target_open(DoorSlot::FrontLeft));
    let mut opened = 0;
    let mut closed = 0;
    let mut max_angle = 0.0f32;
    for _ in 0..90 {
        for ev in art.step(SIM_DT, 0.0, 0.0, 1, 0.0, false, false) {
            match ev {
                DoorLatchEvent::Opened(DoorSlot::FrontLeft) => opened += 1,
                DoorLatchEvent::Closed(DoorSlot::FrontLeft) => closed += 1,
                _ => {}
            }
        }
        max_angle = max_angle.max(art.door_angle(DoorSlot::FrontLeft));
    }
    assert_eq!(opened, 1, "opened latch events");
    assert_eq!(closed, 0);
    assert!(max_angle > MAX_DOOR_ANGLE_RAD * 0.90 && max_angle <= MAX_DOOR_ANGLE_RAD + 1e-4);

    art.set_door_target(DoorSlot::FrontLeft, false);
    for _ in 0..90 {
        for ev in art.step(SIM_DT, 0.0, 0.0, 1, 0.0, false, false) {
            if let DoorLatchEvent::Closed(DoorSlot::FrontLeft) = ev {
                closed += 1;
            }
        }
    }
    assert_eq!(closed, 1, "closed latch events");
    assert!(art.door_angle(DoorSlot::FrontLeft) < 0.04);

    // Enter sequence opens driver door, holds, closes and seats driver.
    art.begin_enter();
    assert!(matches!(art.occupancy, OccupancyState::Entering { .. }));
    let mut enter_open = 0;
    let mut enter_close = 0;
    let mut seated = false;
    for _ in 0..480 {
        for ev in art.step(SIM_DT, 0.0, 0.0, 1, 0.0, false, false) {
            match ev {
                DoorLatchEvent::Opened(DoorSlot::FrontLeft) => enter_open += 1,
                DoorLatchEvent::Closed(DoorSlot::FrontLeft) => enter_close += 1,
                _ => {}
            }
        }
        if art.occupancy == OccupancyState::DriverSeated {
            seated = true;
            break;
        }
    }
    assert!(seated, "driver did not finish entering: {:?}", art.occupancy);
    assert_eq!(enter_open, 1);
    assert_eq!(enter_close, 1);
    assert!(art.door_angle(DoorSlot::FrontLeft) < 0.04);

    // Exit sequence and empty state.
    art.begin_exit();
    assert!(matches!(art.occupancy, OccupancyState::Exiting { .. }));
    let mut empty = false;
    for _ in 0..480 {
        art.step(SIM_DT, 0.0, 0.0, 1, 0.0, false, false);
        if art.occupancy == OccupancyState::Empty {
            empty = true;
            break;
        }
    }
    assert!(empty, "driver did not exit: {:?}", art.occupancy);
    assert!(art.door_angle(DoorSlot::FrontLeft) < 0.04);

    // Multi-turn steering wheel tracks road-wheel angle.
    let mut max_wheel = 0.0f32;
    for _ in 0..180 {
        art.step(SIM_DT, 0.0, 0.0, 1, 1.1, false, false);
        max_wheel = max_wheel.max(art.steering_wheel_rad);
    }
    assert!(max_wheel > std::f32::consts::TAU, "steering wheel did not multi-turn: {max_wheel}");
    for _ in 0..180 {
        art.step(SIM_DT, 0.0, 0.0, 1, -1.1, false, false);
    }
    assert!(art.steering_wheel_rad < -std::f32::consts::TAU);

    // Lights: brake smoothing, reverse lamp, turn/hazard blink, emergency strobe and beams.
    for _ in 0..60 {
        art.step(SIM_DT, 0.0, 1.0, -1, 0.0, true, true);
    }
    assert!(art.lights.headlights);
    assert!(art.lights.brake_intensity > 0.9);
    assert!(art.lights.reverse);
    assert!(art.lights.emergency_strobe_phase > 0.0);
    art.lights.turn_left = true;
    let before = art.lights.turn_signal_phase;
    art.lights.high_beams = true;
    art.step(SIM_DT, 0.0, 0.0, 1, 0.0, false, false);
    assert!(art.lights.turn_signal_phase != before || art.lights.turn_signal_phase == 0.0);
    assert!(!art.lights.high_beams, "high beams should clear with headlights off");
    assert_eq!(art.lights.emergency_strobe_phase, 0.0);

    // Auto-close doors above 12 km/h, but not below it.
    art.lights.turn_left = false;
    art.set_door_target(DoorSlot::RearRight, true);
    for _ in 0..90 {
        art.step(SIM_DT, 0.0, 0.0, 1, 0.0, false, false);
    }
    assert!(art.door_angle(DoorSlot::RearRight) > 0.9);
    art.step(SIM_DT, 3.0, 0.0, 1, 0.0, false, false); // 10.8 km/h < 12
    assert!(art.door_target_open(DoorSlot::RearRight), "door closed below 12 km/h threshold");
    let mut auto_closed = false;
    for _ in 0..120 {
        for ev in art.step(SIM_DT, 4.0, 0.0, 1, 0.0, false, false) {
            if ev == DoorLatchEvent::Closed(DoorSlot::RearRight) {
                auto_closed = true;
            }
        }
    }
    assert!(!art.door_target_open(DoorSlot::RearRight));
    assert!(auto_closed, "auto-close latch event not emitted above 12 km/h");
    assert!(art.door_angle(DoorSlot::RearRight) < 0.05);

    // Bad/NaN inputs never panic or corrupt state.
    art.step(f32::NAN, f32::NAN, f32::NAN, 1, f32::NAN, true, true);
    for _ in 0..10 {
        art.step(SIM_DT, -5.0, f32::INFINITY, 1, f32::INFINITY, false, false);
    }
    assert!(art.steering_wheel_rad.is_finite());
    assert!(art.lights.brake_intensity.is_finite());
    for slot in DoorSlot::all() {
        assert!(art.door_angle(slot).is_finite());
    }
}

#[test]
fn camera_modes_cockpit_hood_freelook_and_backcompat() {
    let arch = VehicleArchetype::for_class(VehicleClass::MuscleCoupe);
    let mut world = flat_world(200, 2.0);
    let mut v = spawn_flat(&mut world, &arch);
    for tick in 0..90 {
        let input = VehicleInput {
            throttle: 0.7,
            steer: if tick > 30 { 0.25 } else { 0.0 },
            ..Default::default()
        };
        v.step(&mut world, input, SIM_DT);
    }
    let (pos, rot) = v.chassis_pose();
    let forward = rot * Vec3::NEG_Z;

    let mut rig = VehicleCameraRig::new(0xC0FFEE);
    assert_eq!(rig.mode(), VehicleCameraMode::TpsChase);
    rig.update(&v, None, SIM_DT);
    let chase = rig.camera();
    assert!(chase.pos.is_finite() && chase.rot.is_finite() && chase.fov_y.is_finite());
    assert!((pos - chase.pos).dot(forward) > 0.0, "TPS chase camera should sit behind the car");
    assert!(rig.fov_deg() >= 60.0 && rig.fov_deg() <= 74.5);

    // Cycle into FPS cockpit, apply a custom config and verify eye placement.
    assert_eq!(rig.cycle_mode(), VehicleCameraMode::FpsCockpit);
    assert_eq!(rig.mode(), VehicleCameraMode::FpsCockpit);
    let cfg = CockpitCameraConfig {
        eye_local: Vec3::new(-0.37, 0.52, 0.02),
        fov_deg: 72.0,
        apex_look_max_rad: 0.25,
        accel_pitch_rad: 0.04,
        road_bob_scale: 0.5,
        free_look_yaw_limit_rad: 1.2,
        free_look_pitch_limit_rad: 0.5,
    };
    rig.set_cockpit_config(cfg);
    let sanitized = rig.cockpit_config();
    assert!((sanitized.fov_deg - 72.0).abs() < 1e-4);
    for _ in 0..120 {
        rig.update(&v, None, SIM_DT);
    }
    let cockpit = rig.camera();
    let expected = pos + rot * cfg.eye_local;
    assert!(
        (cockpit.pos - expected).length() < 0.15,
        "cockpit eye mismatch: {:?} vs {:?}",
        cockpit.pos,
        expected
    );
    assert!(cockpit.pos.is_finite() && cockpit.rot.is_finite() && cockpit.fov_y.is_finite());
    let cockpit_fov_deg = cockpit.fov_y.to_degrees();
    assert!((cockpit_fov_deg - 72.0).abs() < 3.0, "cockpit FOV {cockpit_fov_deg}");

    // Free look clamps and rotates the view smoothly.
    rig.set_free_look(10.0, -10.0);
    for _ in 0..90 {
        rig.update(&v, None, SIM_DT);
    }
    let look = rig.free_look();
    assert!((look.x - 1.2).abs() < 0.03, "free look yaw not clamped: {}", look.x);
    assert!((look.y + 0.5).abs() < 0.03, "free look pitch not clamped: {}", look.y);
    rig.set_free_look(f32::NAN, f32::INFINITY);
    for _ in 0..30 {
        rig.update(&v, None, SIM_DT);
    }
    assert!(rig.free_look().is_finite());
    rig.set_free_look(0.0, 0.0);

    // Hood mode mounts ahead of the chassis origin.
    rig.set_mode(VehicleCameraMode::Hood);
    for _ in 0..30 {
        rig.update(&v, None, SIM_DT);
    }
    let hood = rig.camera();
    assert!(hood.pos.is_finite() && hood.rot.is_finite() && hood.fov_y.is_finite());
    assert!(
        (hood.pos - pos).dot(forward) > 0.5,
        "hood camera should sit ahead of chassis centre"
    );
    assert!(hood.pos.y > pos.y, "hood camera should sit above chassis origin");

    // Moving the rig back to chase preserves the original camera contract.
    assert_eq!(rig.cycle_mode(), VehicleCameraMode::TpsChase);
    for _ in 0..120 {
        rig.update(&v, None, SIM_DT);
    }
    let chase2 = rig.camera();
    assert!((pos - chase2.pos).dot(forward) > 0.0, "chase camera lost behind-car placement");
    assert!(chase2.pos.is_finite() && chase2.rot.is_finite());
    assert!(rig.fov_deg() > 60.0);

    // NaN config sanitizes back to finite defaults and update remains safe.
    rig.set_cockpit_config(CockpitCameraConfig {
        eye_local: Vec3::new(f32::NAN, 0.0, 0.0),
        fov_deg: f32::NAN,
        apex_look_max_rad: f32::INFINITY,
        accel_pitch_rad: f32::NAN,
        road_bob_scale: f32::NAN,
        free_look_yaw_limit_rad: f32::NAN,
        free_look_pitch_limit_rad: f32::NAN,
    });
    let safe = rig.cockpit_config();
    assert!(safe.eye_local.is_finite() && safe.fov_deg.is_finite());
    assert!(safe.apex_look_max_rad.is_finite() && safe.accel_pitch_rad.is_finite());
    assert!(safe.road_bob_scale.is_finite());
    assert!(safe.free_look_yaw_limit_rad.is_finite() && safe.free_look_pitch_limit_rad.is_finite());
    rig.set_mode(VehicleCameraMode::FpsCockpit);
    rig.update(&v, None, f32::NAN);
    let cam = rig.camera();
    assert!(cam.pos.is_finite() && cam.rot.is_finite() && cam.fov_y.is_finite());
}
