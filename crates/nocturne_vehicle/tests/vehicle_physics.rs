//! Deterministic CPU physics verification suite for `nocturne_vehicle`.

use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, SurfaceKind, SIM_DT};
use nocturne_gameplay::StaticProbe;
use nocturne_physics::PhysicsWorld;
use nocturne_vehicle::{
    ackermann_steer, combined_slip_clamp, compute_tire_forces, grip_for_surface, magic_formula, AssistConfig,
    Vehicle, VehicleCameraRig, VehicleDesc, VehicleInput, WHEEL_COUNT,
};
use std::f32::consts::TAU;
use std::time::Instant;

fn flat_world(size: usize, cell: f32, surface: SurfaceKind) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let half = (size as f32 - 1.0) * cell * 0.5;
    let hf = Heightfield::new_flat(size, size, cell, Vec3::new(-half, 0.0, -half));
    world.set_heightfield(hf, surface);
    world
}

fn spawn_on_flat(world: &mut PhysicsWorld, desc: VehicleDesc) -> Vehicle {
    Vehicle::spawn(world, desc, Vec3::new(0.0, desc.ride_height(), 0.0), Quat::IDENTITY)
}

fn assert_finite_vehicle(v: &Vehicle) {
    assert!(v.pose_pos.is_finite(), "non-finite chassis pos: {:?}", v.pose_pos);
    assert!(v.pose_rot.is_finite(), "non-finite chassis rot: {:?}", v.pose_rot);
    assert!(v.velocity.is_finite(), "non-finite velocity: {:?}", v.velocity);
    assert!(v.angular_velocity.is_finite(), "non-finite angular velocity: {:?}", v.angular_velocity);
    assert!(v.rpm().is_finite(), "non-finite rpm");
    for i in 0..4 {
        let w = v.wheel_state(i);
        assert!(w.contact_point.is_finite(), "wheel {i} contact point non-finite");
        assert!(w.contact_normal.is_finite(), "wheel {i} normal non-finite");
        assert!(w.slip_ratio.is_finite(), "wheel {i} slip ratio non-finite");
        assert!(w.slip_angle.is_finite(), "wheel {i} slip angle non-finite");
        assert!(w.skid_intensity.is_finite() && (0.0..=1.0).contains(&w.skid_intensity));
        assert!(w.compression.is_finite() && w.compression >= 0.0);
        let (pos, rot) = v.wheel_world_pose(i);
        assert!(pos.is_finite(), "wheel {i} world pos non-finite");
        assert!(rot.is_finite(), "wheel {i} world rot non-finite");
    }
}

#[test]
fn rest_settling_no_drift() {
    let desc = VehicleDesc::rally_coupe();
    // --- flat tarmac: settles within 1 s, no bounce, speed < 0.05 m/s ---
    let mut world = flat_world(160, 1.0, SurfaceKind::Concrete);
    let mut v = spawn_on_flat(&mut world, desc);
    let start = v.pose_pos;
    let mut y_min = f32::INFINITY;
    let mut y_max = f32::NEG_INFINITY;
    let mut max_vy_after_1s = 0.0f32;
    let mut max_speed_after_1s = 0.0f32;
    for tick in 0..120 {
        v.step(&mut world, VehicleInput { handbrake: true, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        if tick >= 60 {
            y_min = y_min.min(v.pose_pos.y);
            y_max = y_max.max(v.pose_pos.y);
            max_vy_after_1s = max_vy_after_1s.max(v.velocity.y.abs());
            max_speed_after_1s = max_speed_after_1s.max(v.speed_kmh() / 3.6);
        }
    }
    let drift = (v.pose_pos - start).truncate().length();
    eprintln!(
        "[rest flat] speed {:.4} m/s, max|vy| {:.4}, y_pp {:.4} m, drift {:.4} m",
        max_speed_after_1s,
        max_vy_after_1s,
        y_max - y_min,
        drift
    );
    assert!(max_speed_after_1s < 0.05, "flat rest creep: {max_speed_after_1s} m/s");
    assert!(max_vy_after_1s < 0.05, "vertical bounce too high: {max_vy_after_1s}");
    assert!(y_max - y_min < 0.03, "vertical oscillation too large: {}", y_max - y_min);
    assert!(drift < 0.1, "flat rest drifted {drift} m");
    assert!(v.is_grounded());

    // --- 12 degree slope with handbrake ---
    let theta = 12f32.to_radians();
    let slope = theta.tan();
    let n = 160usize;
    let cell = 1.0f32;
    let half = (n as f32 - 1.0) * cell * 0.5;
    let mut hf = Heightfield::new_flat(n, n, cell, Vec3::new(-half, 0.0, -half));
    for iz in 0..n {
        for ix in 0..n {
            let z = hf.origin.z + iz as f32 * cell;
            hf.heights[iz * n + ix] = -z * slope;
        }
    }
    let normal = Vec3::new(0.0, 1.0, slope).normalize();
    let rot = Quat::from_rotation_x(theta);
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.set_heightfield(hf, SurfaceKind::Concrete);
    let pos = normal * desc.ride_height();
    let mut v = Vehicle::spawn(&mut world, desc, pos, rot);
    let start = v.pose_pos;
    let mut max_speed_after_1s = 0.0f32;
    let mut max_vy_after_1s = 0.0f32;
    for tick in 0..120 {
        v.step(&mut world, VehicleInput { handbrake: true, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        if tick >= 60 {
            max_speed_after_1s = max_speed_after_1s.max(v.speed_kmh() / 3.6);
            max_vy_after_1s = max_vy_after_1s.max(v.velocity.length());
        }
    }
    let slide = (v.pose_pos - start).length();
    let up = v.pose_rot * Vec3::Y;
    eprintln!(
        "[rest slope] max speed after 1s {:.4} m/s, final {:.4}, up.y {:.4}, slide {:.4} m",
        max_speed_after_1s, v.speed_kmh()/3.6, up.y, slide
    );
    assert!(max_speed_after_1s < 0.20, "slope crept at {max_speed_after_1s} m/s");
    assert!(v.speed_kmh() / 3.6 < 0.08, "slope did not settle: {} m/s", v.speed_kmh() / 3.6);
    assert!(max_vy_after_1s < 0.25, "slope oscillation too high: {max_vy_after_1s}");
    assert!(slide < 0.3, "slope slid {slide} m");
    assert!(up.y > 0.95, "slope vehicle tipped: up.y={}", up.y);
}

#[test]
fn acceleration_and_gear_shifts() {
    let desc = VehicleDesc::rally_coupe();
    let mut world = flat_world(260, 2.0, SurfaceKind::Concrete);
    let mut v = spawn_on_flat(&mut world, desc);
    let mut gears_seen = [false; 7];
    let mut max_lateral = 0.0f32;
    let mut top_speed = 0.0f32;
    let mut shift_count = 0usize;
    let mut last_gear = v.gear();
    let start = v.pose_pos;
    for _ in 0..480 {
        v.step(&mut world, VehicleInput { throttle: 1.0, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        let g = v.gear();
        if g != last_gear {
            shift_count += 1;
            last_gear = g;
        }
        if (1..=6).contains(&g) {
            gears_seen[g as usize] = true;
        }
        max_lateral = max_lateral.max((v.pose_pos.x - start.x).abs());
        top_speed = top_speed.max(v.speed_kmh());
    }
    let dist = (v.pose_pos - start).length();
    eprintln!(
        "[accel] 8s speed {:.1} km/h, top {:.1} km/h, gear {}, shifts {}, lateral {:.3} m, dist {:.1} m, rpm {:.0}",
        v.speed_kmh(), top_speed, v.gear(), shift_count, max_lateral, dist, v.rpm()
    );
    assert!(gears_seen[1] && gears_seen[2] && gears_seen[3] && gears_seen[4], "gears seen: {gears_seen:?}");
    assert!(shift_count >= 3, "too few shifts: {shift_count}");
    assert!(v.speed_kmh() > 80.0, "too slow after 8 s: {}", v.speed_kmh());
    assert!(max_lateral < 0.25, "straight-line lateral drift {max_lateral} m");
    assert!(v.rpm() >= desc.engine.idle_rpm - 1.0 && v.rpm() <= desc.engine.redline_rpm + 350.0);
}

#[test]
fn braking_and_abs_stop() {
    let desc = VehicleDesc::rally_coupe();
    let mut world = flat_world(220, 2.0, SurfaceKind::Concrete);
    let mut v = spawn_on_flat(&mut world, desc);
    let mut ticks = 0;
    while v.speed_kmh() < 66.0 && ticks < 600 {
        v.step(&mut world, VehicleInput { throttle: 1.0, ..Default::default() }, SIM_DT);
        ticks += 1;
    }
    let pre_brake_speed = v.speed_kmh();
    assert!(pre_brake_speed > 60.0, "failed to accelerate before braking: {pre_brake_speed}");
    let start = v.pose_pos;
    let start_fwd = v.pose_rot * Vec3::NEG_Z;
    let mut min_abs = 1.0f32;
    let mut stop_ticks = 0usize;
    let mut max_up_tilt = 0.0f32;
    for _ in 0..600 {
        v.step(&mut world, VehicleInput { brake: 1.0, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        stop_ticks += 1;
        min_abs = min_abs.min(v.drivetrain.abs_factor[0]);
        let up = v.pose_rot * Vec3::Y;
        max_up_tilt = max_up_tilt.max((up.dot(Vec3::Y).clamp(-1.0, 1.0)).acos().to_degrees());
        if v.speed_kmh() < 0.72 {
            break;
        }
    }
    let stop_dist = (v.pose_pos - start).dot(start_fwd).abs();
    eprintln!(
        "[brake] from {:.1} km/h to {:.2} km/h in {:.2} s, distance {:.2} m, min abs {:.2}, max tilt {:.2} deg",
        pre_brake_speed, v.speed_kmh(), stop_ticks as f32 * SIM_DT, stop_dist, min_abs, max_up_tilt
    );
    assert!(v.speed_kmh() < 0.75, "did not stop: {:.2} km/h", v.speed_kmh());
    assert!(stop_dist < 35.0, "stopping distance too long: {stop_dist} m");
    assert!(stop_dist > 2.0, "stopped unrealistically fast: {stop_dist} m");
    assert!(max_up_tilt < 15.0, "vehicle pitched/rolled excessively: {max_up_tilt} deg");
    assert!(min_abs < 0.98, "ABS never modulated: {min_abs}");
}

#[derive(Clone, Copy, Debug, Default)]
struct CornerMetrics {
    max_roll_deg: f32,
    min_up_y: f32,
    max_slip_deg: f32,
    max_body_slip_deg: f32,
    turn_radius: f32,
    final_speed: f32,
}

fn drive_corner(surface: SurfaceKind) -> CornerMetrics {
    let desc = VehicleDesc::rally_coupe();
    let mut world = flat_world(320, 1.0, surface);
    let mut v = spawn_on_flat(&mut world, desc);
    let mut ticks = 0;
    while v.speed_kmh() < 50.0 && ticks < 900 {
        let err = 50.0 - v.speed_kmh();
        let throttle = (0.5 + err * 0.12).clamp(0.0, 1.0);
        v.step(&mut world, VehicleInput { throttle, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        ticks += 1;
    }
    let start_yaw = {
        let f = v.pose_rot * Vec3::NEG_Z;
        f.x.atan2(-f.z)
    };
    let start_pos = v.pose_pos;
    let mut m = CornerMetrics { min_up_y: 1.0, ..Default::default() };
    let mut travel = 0.0f32;
    for _ in 0..150 {
        let speed_err = 50.0 - v.speed_kmh();
        let throttle = (0.42 + speed_err * 0.10).clamp(0.0, 1.0);
        let brake = if speed_err < -6.0 { (-speed_err / 25.0).clamp(0.0, 0.6) } else { 0.0 };
        v.step(
            &mut world,
            VehicleInput { throttle, brake, steer: 0.55, ..Default::default() },
            SIM_DT,
        );
        assert_finite_vehicle(&v);
        let up = v.pose_rot * Vec3::Y;
        let roll = up.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees();
        m.max_roll_deg = m.max_roll_deg.max(roll);
        m.min_up_y = m.min_up_y.min(up.y);
        for i in 0..4 {
            m.max_slip_deg = m.max_slip_deg.max(v.wheel_state(i).slip_angle.abs().to_degrees());
        }
        let fwd = v.pose_rot * Vec3::NEG_Z;
        let right = v.pose_rot * Vec3::X;
        let v_long = v.velocity.dot(fwd);
        let v_lat = v.velocity.dot(right);
        if v_long > 1.0 {
            m.max_body_slip_deg = m.max_body_slip_deg.max(v_lat.atan2(v_long).abs().to_degrees());
        }
        travel = (v.pose_pos - start_pos).length();
    }
    let end_fwd = v.pose_rot * Vec3::NEG_Z;
    let end_yaw = end_fwd.x.atan2(-end_fwd.z);
    let mut dyaw = end_yaw - start_yaw;
    while dyaw > std::f32::consts::PI {
        dyaw -= TAU;
    }
    while dyaw < -std::f32::consts::PI {
        dyaw += TAU;
    }
    m.turn_radius = travel / dyaw.abs().max(0.05);
    m.final_speed = v.speed_kmh();
    m
}

#[test]
fn cornering_and_surface_grip_difference() {
    let tarmac = drive_corner(SurfaceKind::Concrete);
    let stone = drive_corner(SurfaceKind::Rock);
    let sand = drive_corner(SurfaceKind::Sand);
    let dirt = drive_corner(SurfaceKind::Wood);
    eprintln!("[corner tarmac] {tarmac:?}");
    eprintln!("[corner stone ] {stone:?}");
    eprintln!("[corner sand  ] {sand:?}");
    eprintln!("[corner wood  ] {dirt:?}");

    // Real body roll without rollover.
    assert!(tarmac.max_roll_deg > 1.0, "body roll too small: {}", tarmac.max_roll_deg);
    assert!(tarmac.max_roll_deg < 12.0, "body roll excessive: {}", tarmac.max_roll_deg);
    assert!(tarmac.min_up_y > 0.90, "tarmac rollover: min_up_y={}", tarmac.min_up_y);
    assert!(sand.min_up_y > 0.85, "sand rollover: min_up_y={}", sand.min_up_y);
    // Low-grip sand must slide more and trace a wider arc.
    assert!(
        sand.max_slip_deg > tarmac.max_slip_deg * 1.15,
        "sand slip {} deg vs tarmac {} deg",
        sand.max_slip_deg,
        tarmac.max_slip_deg
    );
    assert!(
        sand.max_body_slip_deg > tarmac.max_body_slip_deg + 0.5,
        "sand body slip {} vs tarmac {}",
        sand.max_body_slip_deg,
        tarmac.max_body_slip_deg
    );
    assert!(
        sand.turn_radius > tarmac.turn_radius * 1.05,
        "sand arc radius {} m not wider than tarmac {} m",
        sand.turn_radius,
        tarmac.turn_radius
    );
    // Surface table sanity.
    assert!(grip_for_surface(SurfaceKind::Concrete).mu > grip_for_surface(SurfaceKind::Sand).mu);
    assert!(grip_for_surface(SurfaceKind::Rock).mu > grip_for_surface(SurfaceKind::Wood).mu);
    assert!(grip_for_surface(SurfaceKind::Wood).mu > grip_for_surface(SurfaceKind::Metal).mu);
}

#[test]
fn offroad_rough_terrain_and_jump_landing() {
    let desc = VehicleDesc::rally_coupe();
    let nx = 81usize;
    let nz = 700usize;
    let cell = 0.5f32;
    let origin = Vec3::new(-20.0, 0.0, -200.0);
    let mut hf = Heightfield::new_flat(nx, nz, cell, origin);
    let ramp_start = -44.0f32;
    let ramp_end = -50.0f32; // 6 m long, 1.2 m high -> 11.3 degree launch
    let ramp_height = 1.2f32;
    let mogul_start = -10.0f32;
    let mogul_end = -38.0f32;
    let height = |x: f32, z: f32| -> f32 {
        let mut h = 0.0f32;
        if z <= mogul_start && z >= mogul_end {
            let env = ((mogul_start - z) / 3.0).clamp(0.0, 1.0) * ((z - mogul_end) / 3.0).clamp(0.0, 1.0);
            let wave = 0.5 * (1.0 - ((z - mogul_start) * 2.1).cos());
            let cross = 0.25 * (x * 1.6 + z * 0.4).sin();
            h += (0.11 * wave + 0.035 * cross * wave) * env;
        }
        if z <= ramp_start && z >= ramp_end {
            let t = (ramp_start - z) / (ramp_start - ramp_end);
            h += ramp_height * t;
        }
        h
    };
    for iz in 0..nz {
        for ix in 0..nx {
            let x = origin.x + ix as f32 * cell;
            let z = origin.z + iz as f32 * cell;
            hf.heights[iz * nx + ix] = height(x, z);
        }
    }
    let hf_copy = hf.clone();
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.set_heightfield(hf, SurfaceKind::Sand);
    let mut v = Vehicle::spawn(&mut world, desc, Vec3::new(0.0, desc.ride_height(), 8.0), Quat::IDENTITY);

    let mut saw_airborne = false;
    let mut airborne_after_ramp = false;
    let mut air_time_ramp = 0.0f32;
    let mut max_bump_stop = 0.0f32;
    let mut min_clearance = f32::INFINITY;
    let mut landed_after_ramp = false;
    let mut was_air_after_ramp = false;
    let mut max_ramp_speed = 0.0f32;
    for tick in 0..500 {
        v.step(&mut world, VehicleInput { throttle: 1.0, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);

        let pos = v.pose_pos;
        let ground = hf_copy.height_at(pos.x, pos.z);
        min_clearance = min_clearance.min(pos.y - ground);
        for i in 0..4 {
            let ws = v.wheel_state(i);
            max_bump_stop = max_bump_stop.max(ws.bump_stop_force);
        }
        let all_air = (0..4).all(|i| !v.wheel_state(i).grounded);
        if all_air {
            saw_airborne = true;
        }
        if pos.z < ramp_end - 0.5 {
            max_ramp_speed = max_ramp_speed.max(v.speed_kmh());
            if all_air {
                airborne_after_ramp = true;
                was_air_after_ramp = true;
                air_time_ramp += SIM_DT;
            } else if was_air_after_ramp {
                landed_after_ramp = true;
            }
        }
        if landed_after_ramp && tick > 420 {
            break;
        }
    }
    let up = v.pose_rot * Vec3::Y;
    eprintln!(
        "[jump] pos {:?}, speed {:.1} km/h, saw_air {saw_airborne}, air_after_ramp {airborne_after_ramp}, ramp air {:.2} s, max bump stop {:.0} N, min clearance {:.3} m, landed {landed_after_ramp}, up.y {:.3}, max ramp speed {:.1}",
        v.pose_pos, v.speed_kmh(), air_time_ramp, max_bump_stop, min_clearance, up.y, max_ramp_speed
    );
    assert!(saw_airborne && airborne_after_ramp, "never left the ground over the ramp");
    assert!(air_time_ramp > 0.15, "ramp air time too short: {air_time_ramp} s");
    assert!(landed_after_ramp, "never landed after ramp jump (z={})", v.pose_pos.z);
    assert!(max_bump_stop > 500.0, "bump stop never absorbed landing: {max_bump_stop} N");
    assert!(min_clearance > 0.12, "chassis tunneled/too close to terrain: {min_clearance} m");
    assert!(up.y > 0.55, "vehicle flipped on landing: up.y={}", up.y);
    assert!(v.speed_kmh() > 10.0, "did not drive away cleanly: {:.1} km/h", v.speed_kmh());
    assert!(v.pose_pos.z < ramp_end - 8.0, "did not clear landing zone: z={}", v.pose_pos.z);
}

#[test]
fn chase_camera_follows_and_shakes() {
    let desc = VehicleDesc::rally_coupe();
    let mut world = flat_world(200, 2.0, SurfaceKind::Concrete);
    let mut v = spawn_on_flat(&mut world, desc);
    let mut rig = VehicleCameraRig::new(0xC0FFEE);
    let mut max_fov = rig.fov_deg();
    let mut behind_ok = true;
    for tick in 0..250 {
        let input = if tick < 150 {
            VehicleInput { throttle: 1.0, steer: if tick > 50 { 0.28 } else { 0.0 }, ..Default::default() }
        } else {
            VehicleInput { throttle: 0.7, steer: -0.20, ..Default::default() }
        };
        v.step(&mut world, input, SIM_DT);
        rig.update(&v, None, SIM_DT);
        let cam = rig.camera();
        assert!(cam.pos.is_finite(), "camera pos non-finite");
        assert!(cam.rot.is_finite(), "camera rot non-finite");
        assert!(cam.fov_y.is_finite() && cam.fov_y > 0.5 && cam.fov_y < 1.8);
        let fwd = v.pose_rot * Vec3::NEG_Z;
        let to_car = v.pose_pos - cam.pos;
        if tick > 20 && to_car.dot(fwd) <= 0.0 {
            behind_ok = false;
        }
        max_fov = max_fov.max(cam.fov_y.to_degrees());
    }
    let heading = {
        let f = v.pose_rot * Vec3::NEG_Z;
        f.x.atan2(-f.z)
    };
    let mut yaw_err = rig.yaw() - heading;
    while yaw_err > std::f32::consts::PI {
        yaw_err -= TAU;
    }
    while yaw_err < -std::f32::consts::PI {
        yaw_err += TAU;
    }
    eprintln!(
        "[camera] speed {:.1} km/h, fov {:.2} deg (max {:.2}), yaw err {:.3} rad behind_ok {behind_ok}",
        v.speed_kmh(), rig.fov_deg(), max_fov, yaw_err
    );
    assert!(behind_ok, "camera was not behind the vehicle while driving forward");
    assert!(yaw_err.abs() < 0.6, "camera yaw did not track the turn: {yaw_err} rad");
    assert!(max_fov > 62.0, "dynamic FOV did not boost with speed: {max_fov}");
    assert!(rig.fov_deg() <= 74.5 && rig.fov_deg() >= 60.0);

    // StaticProbe collision pull-in: put a wall 3 m behind the car along camera view.
    let cam = rig.camera();
    let back = -(cam.rot * Vec3::NEG_Z);
    let wall_center = v.pose_pos + back * 3.0 + Vec3::Y * 0.5;
    let wall = nocturne_core::Obb::axis_aligned(wall_center, Vec3::new(2.5, 2.5, 0.25));
    let probe = StaticProbe::from_geometry(vec![wall], None);
    let before = rig.arm.arm_distance();
    for _ in 0..30 {
        rig.update(&v, Some(&probe), SIM_DT);
    }
    let after = rig.arm.arm_distance();
    eprintln!("[camera probe] arm {before:.2} -> {after:.2} m");
    assert!(after < before - 0.3, "probe did not pull camera in: {before} -> {after}");

    // Landing impact: drop from height with downward velocity, expect finite camera + trauma.
    if let Some(b) = world.body_mut(v.body_handle()) {
        b.pos.y += 5.0;
        b.linvel = Vec3::new(b.linvel.x, -14.0, b.linvel.z);
    }
    let mut saw_impact = false;
    let mut max_trauma = 0.0f32;
    for _ in 0..240 {
        v.step(&mut world, VehicleInput::default(), SIM_DT);
        if v.landing_impact > 1.0 {
            saw_impact = true;
        }
        rig.update(&v, None, SIM_DT);
        let cam = rig.camera();
        assert!(cam.pos.is_finite() && cam.rot.is_finite() && cam.fov_y.is_finite());
        max_trauma = max_trauma.max(rig.shake().trauma);
        if saw_impact && v.is_grounded() {
            break;
        }
    }
    eprintln!("[camera landing] saw_impact {saw_impact}, trauma {:.3}", rig.shake().trauma);
    assert!(saw_impact, "landing impact was not reported");
    assert!(max_trauma > 0.05, "landing did not add camera trauma: {max_trauma}");
    let cam = rig.camera();
    assert!(cam.pos.is_finite() && cam.rot.is_finite() && cam.fov_y.is_finite() && cam.fov_y > 0.5);
}

#[test]
fn helper_primitives_are_deterministic_and_safe() {
    // Magic formula saturates and handles garbage inputs.
    assert!(magic_formula(0.0, 10.0, 1.6, 1000.0, 0.8).abs() < 1e-3);
    assert!(magic_formula(0.2, 10.0, 1.6, 1000.0, 0.8) > 100.0);
    assert!(magic_formula(0.2, 10.0, 1.6, 1000.0, 0.8) <= 1000.0);
    assert_eq!(magic_formula(f32::NAN, 10.0, 1.6, 1000.0, 0.8), 0.0);
    assert_eq!(magic_formula(0.2, 10.0, 1.6, -5.0, 0.8), 0.0);
    // Friction ellipse never exceeds its limits.
    let (fx, fy) = combined_slip_clamp(20000.0, -15000.0, 5000.0, 5000.0);
    assert!((fx / 5000.0).powi(2) + (fy / 5000.0).powi(2) <= 1.0001);
    // Tire forces finite even with impossible inputs.
    let d = VehicleDesc::rally_coupe();
    let r = compute_tire_forces(0.0, 0.0, 0.0, 0.0, SurfaceKind::Sand, &d.tire);
    assert_eq!(r.long_force, 0.0);
    assert_eq!(r.lat_force, 0.0);
    let r = compute_tire_forces(f32::NAN, 1.0, 0.0, 3000.0, SurfaceKind::Concrete, &d.tire);
    assert_eq!(r.long_force, 0.0);
    // Ackermann inner wheel steers tighter than outer; speed tapers max angle.
    let slow = ackermann_steer(&d.tire, 1.0, 0.0, d.wheelbase(), d.track_width());
    let fast = ackermann_steer(&d.tire, 1.0, 40.0, d.wheelbase(), d.track_width());
    assert!(slow[1] > slow[0] && slow[0] > 0.0, "ackermann right turn: {slow:?}");
    let left = ackermann_steer(&d.tire, -1.0, 0.0, d.wheelbase(), d.track_width());
    assert!(left[0] < left[1] && left[1] < 0.0, "ackermann left turn: {left:?}");
    assert!(fast[1].abs() < slow[1].abs() * 0.8, "speed taper failed: {slow:?} vs {fast:?}");
    assert_eq!(slow[2], 0.0);
    assert_eq!(slow[3], 0.0);
    // Extreme 100 m/s drop on rough-ish flat terrain must remain finite.
    let desc = VehicleDesc::offroad_truck();
    let mut world = flat_world(160, 1.0, SurfaceKind::Rock);
    let mut v = Vehicle::spawn(&mut world, desc, Vec3::new(0.0, 30.0, 0.0), Quat::IDENTITY);
    if let Some(b) = world.body_mut(v.body_handle()) {
        b.linvel = Vec3::new(0.0, -100.0, 0.0);
        b.angvel = Vec3::new(3.0, 1.0, -2.0);
    }
    for _ in 0..360 {
        v.step(&mut world, VehicleInput::default(), SIM_DT);
        assert_finite_vehicle(&v);
    }
    eprintln!("[extreme] pos {:?} vel {:?} up {:?}", v.pose_pos, v.velocity, v.pose_rot * Vec3::Y);
    let up = v.pose_rot * Vec3::Y;
    assert!(up.is_finite());
}

#[test]
fn curb_and_ramp_lip_smooth_rollover() {
    let desc = VehicleDesc::rally_coupe();
    let mut world = flat_world(160, 1.0, SurfaceKind::Concrete);
    // 0.14 m curb strip at z = -5.0 and a raised 2.6 m platform lip (z -11.8..-9.2).
    let curb = nocturne_core::Obb::axis_aligned(Vec3::new(0.0, 0.07, -5.0), Vec3::new(4.0, 0.07, 0.18));
    world.add_static(curb, SurfaceKind::Concrete, 0);
    let lip = nocturne_core::Obb::axis_aligned(Vec3::new(0.0, 0.07, -10.5), Vec3::new(4.0, 0.07, 1.30));
    world.add_static(lip, SurfaceKind::Concrete, 0);
    let mut v = spawn_on_flat(&mut world, desc);
    let mut prev_comp = [0.0f32; WHEEL_COUNT];
    let mut max_comp_jump = 0.0f32;
    let mut max_vy_jump = 0.0f32;
    let mut max_roll_deg = 0.0f32;
    let mut crossed = false;
    let mut min_speed_after_curb = f32::INFINITY;
    let mut passed_curb = false;
    for _ in 0..260 {
        v.step(&mut world, VehicleInput { throttle: 0.34, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        let up = v.pose_rot * Vec3::Y;
        max_roll_deg = max_roll_deg.max(up.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees());
        max_vy_jump = max_vy_jump.max(v.velocity.y.abs());
        for i in 0..WHEEL_COUNT {
            let c = v.wheel_state(i).compression;
            max_comp_jump = max_comp_jump.max((c - prev_comp[i]).abs());
            prev_comp[i] = c;
        }
        if v.pose_pos.z < -6.0 {
            passed_curb = true;
        }
        if passed_curb && v.pose_pos.z < -9.0 {
            min_speed_after_curb = min_speed_after_curb.min(v.velocity.length());
        }
        if v.pose_pos.z < -12.6 {
            crossed = true;
            break;
        }
    }
    eprintln!(
        "[curb rollover] crossed {crossed}, max comp jump {:.3} m/tick, max |vy| {:.2} m/s, max roll {:.1} deg, post-curb min speed {:.2} m/s",
        max_comp_jump, max_vy_jump, max_roll_deg, min_speed_after_curb
    );
    assert!(crossed, "vehicle snagged on curb/platform lip (z={:.2})", v.pose_pos.z);
    assert!(
        max_comp_jump < 0.10,
        "sphere-cast tire popped over the curb: compression jumped {max_comp_jump:.3} m in one tick"
    );
    assert!(max_vy_jump < 4.5, "curb caused vertical pop: max |vy| {max_vy_jump:.2}");
    assert!(max_roll_deg < 8.0, "curb rolled chassis excessively: {max_roll_deg:.1} deg");
    assert!(
        min_speed_after_curb > 1.5,
        "curb snagged speed: {min_speed_after_curb:.2} m/s"
    );
}

fn braking_distance(desc: VehicleDesc, grip: f32) -> f32 {
    let mut world = flat_world(240, 2.0, SurfaceKind::Concrete);
    let mut v = spawn_on_flat(&mut world, desc);
    v.set_weather_grip_scale(grip);
    let mut ticks = 0;
    while v.speed_kmh() < 65.0 && ticks < 900 {
        v.step(&mut world, VehicleInput { throttle: 1.0, ..Default::default() }, SIM_DT);
        ticks += 1;
    }
    let start = v.pose_pos;
    let fwd = v.pose_rot * Vec3::NEG_Z;
    let mut stop_ticks = 0;
    while v.speed_kmh() > 1.0 && stop_ticks < 600 {
        v.step(&mut world, VehicleInput { brake: 1.0, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        stop_ticks += 1;
    }
    (v.pose_pos - start).dot(fwd).abs()
}

fn corner_body_slip(desc: VehicleDesc, grip: f32) -> (f32, f32) {
    let mut world = flat_world(320, 1.0, SurfaceKind::Concrete);
    let mut v = spawn_on_flat(&mut world, desc);
    v.set_weather_grip_scale(grip);
    let mut ticks = 0;
    while v.speed_kmh() < 50.0 && ticks < 900 {
        let err = 50.0 - v.speed_kmh();
        let throttle = (0.5 + err * 0.12).clamp(0.0, 1.0);
        v.step(&mut world, VehicleInput { throttle, ..Default::default() }, SIM_DT);
        ticks += 1;
    }
    let start = v.pose_pos;
    let start_f = v.pose_rot * Vec3::NEG_Z;
    let start_yaw = start_f.x.atan2(-start_f.z);
    let mut max_slip = 0.0f32;
    for _ in 0..150 {
        let err = 50.0 - v.speed_kmh();
        let throttle = (0.42 + err * 0.10).clamp(0.0, 1.0);
        let brake = if err < -6.0 { (-err / 25.0).clamp(0.0, 0.6) } else { 0.0 };
        v.step(
            &mut world,
            VehicleInput { throttle, brake, steer: 0.55, ..Default::default() },
            SIM_DT,
        );
        assert_finite_vehicle(&v);
        let fwd = v.pose_rot * Vec3::NEG_Z;
        let right = v.pose_rot * Vec3::X;
        let v_long = v.velocity.dot(fwd);
        let v_lat = v.velocity.dot(right);
        if v_long > 1.0 {
            max_slip = max_slip.max(v_lat.atan2(v_long).abs().to_degrees());
        }
    }
    let end_f = v.pose_rot * Vec3::NEG_Z;
    let mut dyaw = end_f.x.atan2(-end_f.z) - start_yaw;
    while dyaw > std::f32::consts::PI {
        dyaw -= TAU;
    }
    while dyaw < -std::f32::consts::PI {
        dyaw += TAU;
    }
    let travel = (v.pose_pos - start).length();
    (max_slip, travel / dyaw.abs().max(0.05))
}

#[test]
fn weather_grip_scale_increases_stopping_and_drift_slip() {
    let desc = VehicleDesc::rally_coupe();
    let dry_stop = braking_distance(desc, 1.0);
    let snow_stop = braking_distance(desc, 0.58);
    let (dry_slip, dry_radius) = corner_body_slip(desc, 1.0);
    let (snow_slip, snow_radius) = corner_body_slip(desc, 0.58);
    eprintln!(
        "[weather grip] stop dry {:.2} m vs snow {:.2} m; slip dry {:.2} deg vs snow {:.2} deg; radius dry {:.1} vs snow {:.1}",
        dry_stop, snow_stop, dry_slip, snow_slip, dry_radius, snow_radius
    );
    assert!(
        snow_stop > dry_stop * 1.18,
        "weather grip 0.58 did not lengthen braking: {dry_stop:.2} -> {snow_stop:.2} m"
    );
    assert!(
        snow_slip > dry_slip * 1.5 && snow_slip > dry_slip + 0.2,
        "weather grip 0.58 did not increase corner slip: {dry_slip:.2} -> {snow_slip:.2} deg"
    );
    assert!(
        snow_radius > dry_radius * 1.08,
        "weather grip 0.58 did not widen corner arc: {dry_radius:.1} -> {snow_radius:.1} m"
    );
}

fn high_speed_kick(assists: AssistConfig) -> (f32, f32, f32, f32) {
    let desc = VehicleDesc::rally_coupe();
    let mut world = flat_world(256, 2.0, SurfaceKind::Concrete);
    let mut v = spawn_on_flat(&mut world, desc);
    v.set_assists(assists);
    let mut ticks = 0;
    while v.speed_kmh() < 90.0 && ticks < 900 {
        v.step(&mut world, VehicleInput { throttle: 1.0, ..Default::default() }, SIM_DT);
        ticks += 1;
    }
    assert!(v.speed_kmh() >= 89.5, "failed to reach 90 km/h for kick: {}", v.speed_kmh());
    // Kick the rear out hard at ~90 km/h, then hold a neutral throttle with no counter-steer input.
    let right = v.pose_rot * Vec3::X;
    if let Some(b) = world.body_mut(v.body_handle()) {
        b.angvel = Vec3::new(0.0, 2.6, 0.0);
        b.linvel += right * 2.2;
    }
    let mut max_body_slip = 0.0f32;
    let mut max_yaw_rate = 0.0f32;
    let mut min_up_y = 1.0f32;
    let mut final_slip = 0.0f32;
    let mut final_yaw_rate = 0.0f32;
    for tick in 0..180 {
        let throttle = if tick < 45 { 0.45 } else { 0.55 };
        v.step(&mut world, VehicleInput { throttle, ..Default::default() }, SIM_DT);
        assert_finite_vehicle(&v);
        let fwd = v.pose_rot * Vec3::NEG_Z;
        let rgt = v.pose_rot * Vec3::X;
        let up = v.pose_rot * Vec3::Y;
        min_up_y = min_up_y.min(up.y);
        let v_long = v.velocity.dot(fwd);
        let v_lat = v.velocity.dot(rgt);
        let slip = v_lat.atan2(v_long.max(0.5)).abs().to_degrees();
        max_body_slip = max_body_slip.max(slip);
        max_yaw_rate = max_yaw_rate.max(v.angular_velocity.dot(up).abs());
        if tick == 179 {
            final_slip = slip;
            final_yaw_rate = v.angular_velocity.dot(up).abs();
        }
    }
    (max_body_slip, final_slip, max_yaw_rate, final_yaw_rate.min(99.0) * if min_up_y > 0.5 { 0.0 } else { 1.0 })
}

#[test]
fn esc_and_countersteer_assist_stabilize_high_speed_drift() {
    let sim = high_speed_kick(AssistConfig::simulation());
    let arcade = high_speed_kick(AssistConfig::arcade_sim());
    eprintln!(
        "[assist kick] arcade max slip {:.1} deg final {:.1} deg max yaw {:.2} final yaw {:.2}; sim max slip {:.1} deg final {:.1} deg max yaw {:.2} final yaw {:.2}",
        arcade.0, arcade.1, arcade.2, arcade.3, sim.0, sim.1, sim.2, sim.3
    );
    assert!(
        arcade.0 < 38.0,
        "arcade_sim did not hold the 90 km/h kick: max body slip {:.1} deg",
        arcade.0
    );
    assert!(
        arcade.1 < 10.0 && arcade.3 < 0.6,
        "arcade_sim did not settle after 3 s: slip {:.1} deg yaw {:.2} rad/s",
        arcade.1,
        arcade.3
    );
    assert!(
        sim.0 > arcade.0 + 4.0,
        "assists should meaningfully reduce kick slip: arcade {:.1} deg vs sim {:.1} deg",
        arcade.0,
        sim.0
    );
}

#[test]
fn telemetry_and_ground_track_stamps_emitted() {
    let desc = VehicleDesc::rally_coupe();
    let mut world = flat_world(260, 2.0, SurfaceKind::Sand);
    let mut v = spawn_on_flat(&mut world, desc);
    let mut saw_shift = false;
    let mut peak_boost = 0.0f32;
    let mut peak_load = 0.0f32;
    let mut peak_skid = 0.0f32;
    let mut max_rpm_norm = 0.0f32;
    let mut saw_suspension_impact = false;
    let mut last_gear = v.gear();
    let mut max_stamp_depth = 0.0f32;
    let mut grounded_stamps_checked = 0usize;
    let t0 = Instant::now();
    let mut measured_ticks = 0usize;
    for tick in 0..420 {
        let input = if tick < 260 {
            VehicleInput { throttle: 1.0, ..Default::default() }
        } else {
            VehicleInput { brake: 1.0, handbrake: tick > 330, ..Default::default() }
        };
        v.step(&mut world, input, SIM_DT);
        measured_ticks += 1;
        assert_finite_vehicle(&v);
        let tel = v.telemetry();
        assert!((0.0..=1.0).contains(&tel.rpm_norm), "rpm_norm {}", tel.rpm_norm);
        assert!((0.0..=1.0).contains(&tel.throttle_load), "throttle_load {}", tel.throttle_load);
        assert!((0.0..=1.0).contains(&tel.turbo_boost), "turbo_boost {}", tel.turbo_boost);
        assert!((0.0..=1.0).contains(&tel.shift_impulse), "shift_impulse {}", tel.shift_impulse);
        assert!((0.0..=1.0).contains(&tel.max_skid_intensity), "skid {}", tel.max_skid_intensity);
        assert!(tel.suspension_impact_speed >= 0.0 && tel.suspension_impact_speed.is_finite());
        assert_eq!(tel.gear, v.gear());
        if tick >= 20 && tick < 260 {
            peak_boost = peak_boost.max(tel.turbo_boost);
            peak_load = peak_load.max(tel.throttle_load);
            max_rpm_norm = max_rpm_norm.max(tel.rpm_norm);
        }
        if v.gear() != last_gear && tel.shift_impulse > 0.8 {
            saw_shift = true;
        }
        last_gear = v.gear();
        peak_skid = peak_skid.max(tel.max_skid_intensity);
        if tel.suspension_impact_speed > 0.15 {
            saw_suspension_impact = true;
        }
        if tick == 120 {
            let stamps = v.ground_track_stamps();
            assert_eq!(stamps.len(), WHEEL_COUNT);
            for (i, st) in stamps.iter().enumerate() {
                assert!(st.pos_xz.is_finite() && st.dir_xz.is_finite(), "stamp {i} non-finite");
                assert!(st.radius > 0.0 && st.radius <= 0.35, "stamp {i} radius {}", st.radius);
                if v.wheel_state(i).grounded {
                    grounded_stamps_checked += 1;
                    assert!(st.depth > 0.02, "sand rut depth too shallow on wheel {i}: {}", st.depth);
                    assert!(st.rim_height > 0.0, "sand rut rim missing on wheel {i}");
                    max_stamp_depth = max_stamp_depth.max(st.depth);
                }
            }
        }
    }
    let avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / measured_ticks as f64;
    // Drop the car from 1.4 m to verify landing-impact telemetry fires cleanly.
    if let Some(b) = world.body_mut(v.body_handle()) {
        b.pos.y += 1.4;
        b.linvel = Vec3::new(0.0, -1.0, 0.0);
    }
    let mut landed_impact = 0.0f32;
    for tick in 0..180 {
        v.step(&mut world, VehicleInput {..Default::default()}, SIM_DT);
        assert_finite_vehicle(&v);
        if tick < 150 {
            landed_impact = landed_impact.max(v.telemetry().suspension_impact_speed);
        }
        if tick > 20 && v.telemetry().suspension_impact_speed > 0.5 && v.is_grounded() {
            saw_suspension_impact = true;
        }
    }
    eprintln!(
        "[telemetry] shift {saw_shift}, peak boost {:.2}, load {:.2}, rpm_norm {:.2}, skid {:.2}, suspension impact {saw_suspension_impact} ({:.2} m/s), sand stamps {grounded_stamps_checked}/4 depth {:.3} m, physics {:.4} ms/tick",
        peak_boost, peak_load, max_rpm_norm, peak_skid, landed_impact, max_stamp_depth, avg_ms
    );
    assert!(peak_load > 0.5, "throttle_load never rose: {peak_load}");
    assert!(max_rpm_norm > 0.45, "rpm_norm never rose: {max_rpm_norm}");
    assert!(peak_boost > 0.35, "turbo_boost never spooled: {peak_boost}");
    assert!(saw_shift, "no shift_impulse emitted on gear changes");
    assert!(peak_skid > 0.2, "max_skid_intensity never rose under sand braking: {peak_skid}");
    assert!(saw_suspension_impact, "suspension_impact_speed never fired on landing/bumps");
    assert!(grounded_stamps_checked >= 3, "too few grounded wheels sampled: {grounded_stamps_checked}");
    assert!(max_stamp_depth > 0.03, "sand tracks too shallow: {max_stamp_depth}");
    assert!(avg_ms < 0.08, "vehicle physics too slow: {avg_ms:.4} ms/tick (target <0.08)");
}
