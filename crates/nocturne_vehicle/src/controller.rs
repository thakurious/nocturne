//! Runtime vehicle controller: owns the physics chassis body, integrates raycast suspension,
//! Pacejka tire forces, drivetrain torque and aero into `PhysicsWorld`, and exposes telemetry,
//! wheel poses and skid events for gameplay/FX.

use crate::config::{AssistConfig, VehicleDesc};
use crate::drivetrain::{aero_force, ackermann_steer, wheel_effective_inertia, Drivetrain};
use crate::suspension::{anti_roll_transfer, cast_wheel_arc, wheel_force, SuspensionForces, WheelContact};
use crate::tire::{compute_tire_forces_scaled, load_sensitive_grip_scale, WheelState};
use glam::{Quat, Vec2, Vec3};
use nocturne_core::SurfaceKind;
use nocturne_physics::{BodyDesc, BodyHandle, PhysicsWorld, Shape};
use nocturne_render::GroundTrackStamp;
use std::f32::consts::TAU;

/// Number of wheels on every vehicle (FL, FR, RL, RR).
pub const WHEEL_COUNT: usize = 4;
const MAX_LINVEL: f32 = 130.0;
const MAX_ANGVEL: f32 = 28.0;

/// Clean per-tick audio & FX telemetry emitted by [`Vehicle`] (read after each [`Vehicle::step`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleTelemetry {
    /// Engine speed normalised between idle (`0`) and redline (`1`).
    pub rpm_norm: f32,
    /// Smoothed engine load / throttle demand in `0..=1`.
    pub throttle_load: f32,
    /// Current gear code (`-1` reverse, `0` neutral, `1..=6`).
    pub gear: i32,
    /// Turbo boost pressure / spool level in `0..=1` (0 at idle/off-throttle).
    pub turbo_boost: f32,
    /// Shift event impulse in `0..=1` (spikes to `1` on the tick a gear change engages, then decays).
    pub shift_impulse: f32,
    /// Maximum skid intensity over all four wheels this tick in `0..=1`.
    pub max_skid_intensity: f32,
    /// Maximum suspension compression/landing impact speed this tick (m/s, `>= 0`).
    pub suspension_impact_speed: f32,
}

/// Driver inputs, all optional fields default to coasting straight.
#[derive(Clone, Copy, Debug, Default)]
pub struct VehicleInput {
    /// Throttle `0..=1`.
    pub throttle: f32,
    /// Foot brake `0..=1`.
    pub brake: f32,
    /// Steering `-1..=1` (positive steers right).
    pub steer: f32,
    /// Handbrake locks the rear wheels.
    pub handbrake: bool,
}

impl VehicleInput {
    /// Construct a driver input.
    pub fn new(throttle: f32, brake: f32, steer: f32, handbrake: bool) -> Self {
        Self { throttle, brake, steer, handbrake }
    }

    /// Clamp throttle/brake/steer to valid finite ranges.
    pub fn sanitized(self) -> Self {
        Self {
            throttle: if self.throttle.is_finite() { self.throttle.clamp(0.0, 1.0) } else { 0.0 },
            brake: if self.brake.is_finite() { self.brake.clamp(0.0, 1.0) } else { 0.0 },
            steer: if self.steer.is_finite() { self.steer.clamp(-1.0, 1.0) } else { 0.0 },
            handbrake: self.handbrake,
        }
    }
}

/// Skid event emitted per grounded wheel with significant slip, for smoke, audio and ground tracks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkidEvent {
    /// World position of the contact patch.
    pub pos: Vec3,
    /// Surface material being scrubbed.
    pub surface: SurfaceKind,
    /// Skid intensity in `0..=1`.
    pub intensity: f32,
}

/// A live vehicle bound to a `PhysicsWorld` chassis body.
#[derive(Clone, Debug)]
pub struct Vehicle {
    /// Vehicle specification.
    pub desc: VehicleDesc,
    /// Chassis rigid body inside the physics world.
    pub body: BodyHandle,
    /// Engine / gearbox / ABS state.
    pub drivetrain: Drivetrain,
    /// Latest per-wheel state (slip, contact, compression, spin, steer).
    pub wheels: [WheelState; WHEEL_COUNT],
    /// Per-wheel angular speed (rad/s).
    pub wheel_omega: [f32; WHEEL_COUNT],
    /// Last cached chassis position.
    pub pose_pos: Vec3,
    /// Last cached chassis orientation.
    pub pose_rot: Quat,
    /// Last cached linear velocity (m/s).
    pub velocity: Vec3,
    /// Last cached angular velocity (rad/s).
    pub angular_velocity: Vec3,
    /// Downward impact speed on the tick the vehicle touches down (m/s, `0` otherwise).
    pub landing_impact: f32,
    /// Time spent fully airborne so far (s).
    pub air_time: f32,
    /// True when at least one wheel was grounded last tick.
    pub was_grounded: bool,
    /// Active driver-assist configuration (ABS / TCS / ESC / counter-steer / steering smoothing).
    pub assists: AssistConfig,
    /// Weather / surface friction scale (`1.0` dry, `0.78` rain, `0.58` snow/ice).
    pub weather_grip_scale: f32,
    /// Latest per-tick audio & FX telemetry.
    pub telemetry: VehicleTelemetry,
    steer_smoothed: f32,
    skid_events: Vec<SkidEvent>,
}

impl Vehicle {
    /// Spawn a vehicle in `world` at the chassis pose `pos`/`rot`.
    pub fn spawn(world: &mut PhysicsWorld, desc: VehicleDesc, pos: Vec3, rot: Quat) -> Self {
        let pos = if pos.is_finite() { pos } else { Vec3::new(0.0, desc.ride_height(), 0.0) };
        let rot = if rot.is_finite() && rot.length_squared() > 1e-6 { rot.normalize() } else { Quat::IDENTITY };
        let half = Vec3::new(
            desc.chassis_half_extents.x.abs().max(0.1),
            desc.chassis_half_extents.y.abs().max(0.1),
            desc.chassis_half_extents.z.abs().max(0.1),
        );
        let mut bd = BodyDesc::new(Shape::Box { half }, pos);
        bd.rot = rot;
        bd.mass = Some(desc.mass.max(10.0));
        bd.friction = 0.25;
        bd.restitution = 0.05;
        bd.can_sleep = false;
        bd.ccd = true;
        bd.linear_damping = 0.0;
        bd.angular_damping = 0.15;
        bd.gravity_scale = 0.0; // gravity is applied as an explicit vehicle impulse so substeps stay consistent
        bd.surface = SurfaceKind::Metal;
        let body = world.add_body(bd);
        Self {
            drivetrain: Drivetrain::new(&desc),
            desc,
            body,
            wheels: [WheelState::default(); WHEEL_COUNT],
            wheel_omega: [0.0; WHEEL_COUNT],
            pose_pos: pos,
            pose_rot: rot,
            velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            landing_impact: 0.0,
            air_time: 0.0,
            was_grounded: false,
            assists: AssistConfig::arcade_sim(),
            weather_grip_scale: 1.0,
            telemetry: VehicleTelemetry {
                gear: 1,
                ..Default::default()
            },
            steer_smoothed: 0.0,
            skid_events: Vec::new(),
        }
    }

    /// Set the weather / surface tire grip scale (`1.0` dry, e.g. `0.78` rain, `0.58` snow/ice;
    /// wire directly from `nocturne_world::WorldEnvironmentSnapshot::vehicle_grip_scale`).
    pub fn set_weather_grip_scale(&mut self, scale: f32) {
        self.weather_grip_scale = if scale.is_finite() { scale.clamp(0.25, 1.5) } else { 1.0 };
    }

    /// Current weather / surface tire grip scale.
    pub fn weather_grip_scale(&self) -> f32 {
        self.weather_grip_scale
    }

    /// Select driver assists (see [`AssistConfig::arcade_sim`] / [`AssistConfig::simulation`]).
    pub fn set_assists(&mut self, assists: AssistConfig) {
        self.assists = assists.sanitized();
    }

    /// Current driver-assist configuration.
    pub fn assists(&self) -> AssistConfig {
        self.assists
    }

    /// Latest per-tick audio & FX telemetry.
    pub fn telemetry(&self) -> VehicleTelemetry {
        self.telemetry
    }

    /// Advance the vehicle by `dt` seconds and step the physics world once.
    pub fn step(&mut self, world: &mut PhysicsWorld, input: VehicleInput, dt: f32) {
        self.skid_events.clear();
        self.landing_impact = 0.0;
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let Some(body) = world.body(self.body) else { return };
        let pos = if body.pos.is_finite() { body.pos } else { Vec3::ZERO };
        let rot = if body.rot.is_finite() && body.rot.length_squared() > 1e-6 {
            body.rot.normalize()
        } else {
            Quat::IDENTITY
        };
        let linvel = if body.linvel.is_finite() { body.linvel } else { Vec3::ZERO };
        let angvel = if body.angvel.is_finite() { body.angvel } else { Vec3::ZERO };
        let forward = (rot * Vec3::NEG_Z).normalize_or_zero();
        let chassis_up = (rot * Vec3::Y).normalize_or_zero();
        let up = if chassis_up == Vec3::ZERO { Vec3::Y } else { chassis_up };
        let forward = if forward == Vec3::ZERO { Vec3::NEG_Z } else { forward };
        let input = input.sanitized();
        let dt = dt.clamp(1e-4, 0.05);

        let speed_forward = linvel.dot(forward);
        let speed_abs = linvel.length();
        let assists = self.assists.sanitized();
        let old_gear = self.drivetrain.gear;

        // 1. Cast suspension struts with a wheel-radius sphere sweep + multi-point arc fallback.
        let mut contacts: [Option<WheelContact>; WHEEL_COUNT] = [None; WHEEL_COUNT];
        let mut origins = [Vec3::ZERO; WHEEL_COUNT];
        for i in 0..WHEEL_COUNT {
            let w = &self.desc.wheels[i];
            let origin = pos + rot * w.attach;
            origins[i] = origin;
            contacts[i] = cast_wheel_arc(
                world,
                self.body,
                origin,
                -up,
                forward,
                self.desc.suspension.rest_length,
                w.radius,
            );
        }

        // Drivetrain / gearbox / ABS / TCS use last tick's wheel states and current grounding.
        let any_grounded_now = contacts.iter().any(|c| c.is_some());
        let driven_omega = self.drivetrain.driven_average_omega(&self.desc, &self.wheel_omega);
        self.drivetrain.update_abs_with(
            &self.wheels,
            &self.desc,
            input.brake,
            input.handbrake,
            speed_abs,
            dt,
            assists.abs,
        );
        self.drivetrain
            .update_tcs(&self.wheels, &self.desc, input.throttle, dt, assists.tcs);
        self.drivetrain.update(&self.desc, speed_forward, driven_omega, &input, any_grounded_now, dt);
        let drive_torques = self
            .drivetrain
            .apply_tcs(self.drivetrain.wheel_drive_torques(&self.desc, input.throttle), &self.desc);
        let brake_torques = self.drivetrain.wheel_brake_torques(&self.desc, input.brake, input.handbrake);

        // Steering rate smoothing + self-aligning return-to-center + drift counter-steer assist.
        let target_steer = input.steer;
        let rate = assists.steer_smoothing_rate;
        if rate > 0.0 {
            let returning = target_steer.abs() < self.steer_smoothed.abs() * 0.5 || target_steer.abs() < 0.02;
            let eff_rate = if returning { rate * 1.8 } else { rate };
            let k = 1.0 - (-eff_rate * dt).exp();
            self.steer_smoothed += (target_steer - self.steer_smoothed) * k;
        } else {
            self.steer_smoothed = target_steer;
        }
        if !self.steer_smoothed.is_finite() {
            self.steer_smoothed = 0.0;
        }
        let wheelbase = self.desc.wheelbase();
        let track_width = self.desc.track_width();
        let steer_nominal = ackermann_steer(
            &self.desc.tire,
            self.steer_smoothed,
            speed_abs,
            wheelbase,
            track_width,
        );
        let driver_steer_avg = 0.5 * (steer_nominal[0] + steer_nominal[1]);
        // Positive steer turns right = negative rotation about +Y.
        let driver_desired_yaw = (-speed_forward.max(0.0) * driver_steer_avg.tan() / wheelbase).clamp(-3.5, 3.5);
        let yaw_rate_now = angvel.dot(up);
        let v_lat0 = linvel.dot(rot * Vec3::X);
        let beta_now = if speed_abs > 1.0 { v_lat0.atan2(speed_forward.max(1.0)) } else { 0.0 };
        let oversteering = yaw_rate_now.abs() > driver_desired_yaw.abs() * 1.06 + 0.10 || beta_now.abs() > 0.30;
        let mut steer_cmd = self.steer_smoothed;
        if assists.countersteer_assist > 0.0 && any_grounded_now && speed_abs > 5.0 && oversteering {
            if speed_forward > 2.0 && beta_now.is_finite() {
                let dead = 0.14f32;
                if beta_now.abs() > dead {
                    let excess = beta_now - dead.copysign(beta_now);
                    steer_cmd += (excess * 2.1 * assists.countersteer_assist).clamp(-1.0, 1.0);
                }
            }
        }
        let steer_cmd = if steer_cmd.is_finite() { steer_cmd.clamp(-1.0, 1.0) } else { 0.0 };
        let steer = ackermann_steer(&self.desc.tire, steer_cmd, speed_abs, wheelbase, track_width);

        // 2. Spring / damper / bump-stop forces at each corner.
        let mut forces: [SuspensionForces; WHEEL_COUNT] = [SuspensionForces::default(); WHEEL_COUNT];
        let mut comp_vels = [0.0f32; WHEEL_COUNT];
        for i in 0..WHEEL_COUNT {
            if let Some(c) = contacts[i] {
                let hp_vel = linvel + angvel.cross(origins[i] - pos);
                let cv = -hp_vel.dot(up);
                comp_vels[i] = if cv.is_finite() { cv } else { 0.0 };
                forces[i] = wheel_force(&self.desc.suspension, c.compression, comp_vels[i]);
            }
        }

        // 3. Anti-roll bars transfer force across each axle.
        let comp = |i: usize| contacts[i].map_or(0.0, |c| c.compression);
        let grounded = |i: usize| contacts[i].is_some();
        let (fl_d, fr_d) = anti_roll_transfer(
            self.desc.suspension.anti_roll_front,
            comp(0),
            comp(1),
            grounded(0),
            grounded(1),
        );
        let (rl_d, rr_d) = anti_roll_transfer(
            self.desc.suspension.anti_roll_rear,
            comp(2),
            comp(3),
            grounded(2),
            grounded(3),
        );
        for (i, delta) in [(0, fl_d), (1, fr_d), (2, rl_d), (3, rr_d)] {
            forces[i].anti_roll = if delta.is_finite() { delta } else { 0.0 };
            forces[i].total = (forces[i].total + forces[i].anti_roll).max(0.0);
        }

        // 4. Landing detection for chassis/impact telemetry.
        let any_grounded = contacts.iter().any(|c| c.is_some());
        if any_grounded && !self.was_grounded {
            self.landing_impact = (-linvel.dot(up)).max(0.0);
        }
        if !any_grounded {
            self.air_time += dt;
        }
        self.was_grounded = any_grounded;

        // 5. Tire forces, wheel spin dynamics and telemetry.
        let mut total_impulse = Vec3::ZERO;
        let mut total_ang_impulse = Vec3::ZERO;
        let gear = self.drivetrain.gear;

        for i in 0..WHEEL_COUNT {
            let wheel = self.desc.wheels[i];
            let radius = wheel.radius.max(0.05);
            let old_state = self.wheels[i];
            let old_omega = self.wheel_omega[i];
            let drive_t = if drive_torques[i].is_finite() { drive_torques[i] } else { 0.0 };
            let brake_t = if brake_torques[i].is_finite() { brake_torques[i].max(0.0) } else { 0.0 };
            let steer_a = steer[i];
            let i_eff = wheel_effective_inertia(&self.desc, i, gear);
            let mut state = WheelState::default();
            state.steer_angle = steer_a;

            let mut omega: f32;
            if let Some(c) = contacts[i] {
                let n = c.normal;
                let mut f0 = forward - n * forward.dot(n);
                if f0.length_squared() < 1e-6 {
                    f0 = Vec3::NEG_Z - n * Vec3::NEG_Z.dot(n);
                }
                let f0 = f0.normalize_or_zero();
                let f0 = if f0 == Vec3::ZERO { Vec3::NEG_Z } else { f0 };
                let mut r0 = f0.cross(n);
                if r0.length_squared() < 1e-6 {
                    r0 = rot * Vec3::X;
                }
                let r0 = r0.normalize_or_zero();
                let r0 = if r0 == Vec3::ZERO { Vec3::X } else { r0 };
                let (sa, ca) = steer_a.sin_cos();
                let f_w = (f0 * ca + r0 * sa).normalize_or_zero();
                let f_w = if f_w == Vec3::ZERO { f0 } else { f_w };
                let mut r_w = f_w.cross(n);
                if r_w.length_squared() < 1e-6 {
                    r_w = r0;
                }
                let r_w = r_w.normalize_or_zero();
                let r_w = if r_w == Vec3::ZERO { r0 } else { r_w };

                let arm = c.point - pos;
                let v_contact = linvel + angvel.cross(arm);
                let v_long = v_contact.dot(f_w);
                let v_lat = v_contact.dot(r_w);
                let normal_load = forces[i].total.max(0.0);

                // Solve the wheel angular speed implicitly against the tire slip curve (stable at
                // 60 Hz even with huge landing loads), then apply brake friction and redline cap.
                let mut new_omega = solve_ground_wheel_spin(
                    old_omega,
                    i_eff,
                    drive_t,
                    brake_t,
                    dt,
                    radius,
                    v_long,
                    v_lat,
                    normal_load,
                    c.surface,
                    &self.desc.tire,
                    self.weather_grip_scale,
                );
                if driven_wheel(&self.desc, i) {
                    let redline = redline_wheel_omega(&self.desc, gear).min(220.0 / radius);
                    if new_omega.is_finite() && redline.is_finite() {
                        new_omega = new_omega.clamp(-redline, redline);
                    }
                }
                omega = new_omega;
                let tire = compute_tire_forces_scaled(
                    v_long,
                    v_lat,
                    omega * radius,
                    normal_load,
                    c.surface,
                    &self.desc.tire,
                    self.weather_grip_scale,
                );
                let force = n * normal_load + f_w * tire.long_force + r_w * tire.lat_force;
                if force.is_finite() {
                    let impulse = force * dt;
                    total_impulse += impulse;
                    total_ang_impulse += arm.cross(impulse);
                }

                state.grounded = true;
                state.slip_ratio = tire.slip_ratio;
                state.slip_angle = tire.slip_angle;
                state.skid_intensity = tire.skid_intensity;
                state.contact_point = c.point;
                state.contact_normal = n;
                state.contact_surface = c.surface;
                state.compression = c.compression;
                state.normal_load = normal_load;
                state.longitudinal_force = tire.long_force;
                state.lateral_force = tire.lat_force;
                state.spring_force = forces[i].spring;
                state.damper_force = forces[i].damper;
                state.bump_stop_force = forces[i].bump_stop;
                state.anti_roll_force = forces[i].anti_roll;
                state.compression_velocity = comp_vels[i];

                if tire.skid_intensity > 0.25 {
                    self.skid_events.push(SkidEvent {
                        pos: c.point,
                        surface: c.surface,
                        intensity: tire.skid_intensity,
                    });
                }
            } else {
                // Airborne: wheel spins freely under drivetrain/brake torque, capped at redline.
                omega = update_air_wheel_spin(old_omega, i_eff, drive_t, brake_t, dt, radius);
                if driven_wheel(&self.desc, i) {
                    let redline = redline_wheel_omega(&self.desc, gear).min(220.0 / radius);
                    if omega.is_finite() && redline.is_finite() {
                        omega = omega.clamp(-redline, redline);
                    }
                }
                let local_droop = wheel.attach - Vec3::Y * self.desc.suspension.rest_length;
                state.grounded = false;
                state.contact_point = pos + rot * local_droop - up * radius;
                state.contact_normal = up;
                state.contact_surface = old_state.contact_surface;
                state.compression = 0.0;
                state.normal_load = 0.0;
                state.compression_velocity = 0.0;
                state.spring_force = 0.0;
                state.damper_force = 0.0;
                state.bump_stop_force = 0.0;
                state.anti_roll_force = 0.0;
            }

            state.angular_speed = omega;
            state.spin_angle = (old_state.spin_angle + omega * dt).rem_euclid(TAU);
            self.wheel_omega[i] = if omega.is_finite() { omega } else { 0.0 };
            self.wheels[i] = state;
        }

        // 6. Aero drag + downforce and gravity at the centre of mass. Gravity is integrated here
        // (the chassis body has `gravity_scale = 0`) so suspension impulses and gravity are treated
        // uniformly across Rapier's internally substep-integrated positions.
        let aero = aero_force(&self.desc, linvel, up);
        total_impulse += aero * dt;
        let gravity = if world.gravity.is_finite() { world.gravity } else { Vec3::new(0.0, -9.81, 0.0) };
        total_impulse += gravity * (self.desc.mass.max(10.0) * dt);

        // 6b. Electronic stability control: gently damp excess yaw rate / body slip beyond the
        // dead-zone so a high-speed kick settles instead of spinning out (strength 0 = disabled).
        if assists.esc_strength > 0.0 && any_grounded_now && speed_abs > 6.0 && speed_forward > 2.0 {
            let yaw_rate = angvel.dot(up);
            let v_lat = linvel.dot(rot * Vec3::X);
            let beta = v_lat.atan2(speed_forward.max(1.0));
            let err = driver_desired_yaw - yaw_rate;
            if err.abs() > 0.30 || beta.abs() > 0.20 {
                let inertia_est = self.desc.mass.max(10.0) * (wheelbase * wheelbase).max(1.0) / 12.0;
                let k = 2.8 * assists.esc_strength;
                let moment = (err.clamp(-4.0, 4.0) - beta.clamp(-0.9, 0.9) * 1.8) * k * inertia_est * dt;
                if moment.is_finite() {
                    total_ang_impulse += up * moment;
                }
            }
        }

        // 7. Apply accumulated impulses to the chassis and step the physics world.
        if let Some(b) = world.body_mut(self.body) {
            let inv_m = if b.inv_mass.is_finite() { b.inv_mass.max(0.0) } else { 0.0 };
            let inv_i = b.inv_inertia_world();
            let mut new_lv = linvel + total_impulse * inv_m;
            let mut new_av = angvel + inv_i * total_ang_impulse;
            if !new_lv.is_finite() {
                new_lv = Vec3::ZERO;
            }
            if !new_av.is_finite() {
                new_av = Vec3::ZERO;
            }
            let l = new_lv.length();
            if l > MAX_LINVEL {
                new_lv = new_lv * (MAX_LINVEL / l);
            }
            if !any_grounded_now && new_av.is_finite() {
                // Light aerodynamic attitude damping while airborne keeps jumps settled and the
                // vehicle lands pointing along its travel direction.
                new_av *= (-dt * 5.5).exp();
            }
            let a = new_av.length();
            if a > MAX_ANGVEL {
                new_av = new_av * (MAX_ANGVEL / a);
            }
            // Static brake/handbrake hold: when nearly stopped, cancel the tangential gravity
            // component only if the locked wheels have enough friction capacity to hold.
            let braking = input.brake > 0.05 || input.handbrake;
            if braking && input.throttle <= 0.05 && speed_abs < 0.35 && any_grounded_now {
                let mut avail = 0.0f32;
                for i in 0..WHEEL_COUNT {
                    if let Some(c) = contacts[i] {
                        let foot = input.brake > 0.05;
                        let hand = input.handbrake && !self.desc.wheels[i].is_front;
                        if foot || hand {
                            let grip = crate::tire::grip_for_surface(c.surface);
                            let weather = if self.weather_grip_scale.is_finite() {
                                self.weather_grip_scale.clamp(0.25, 1.5)
                            } else {
                                1.0
                            };
                            let load = forces[i].total.max(0.0);
                            avail += grip.mu * load * load_sensitive_grip_scale(load) * weather;
                        }
                    }
                }
                let tangential = (gravity - up * gravity.dot(up)).length() * self.desc.mass.max(10.0);
                if tangential <= avail * 0.92 {
                    new_lv.x = 0.0;
                    new_lv.z = 0.0;
                    new_av = Vec3::ZERO;
                }
            }
            b.linvel = new_lv;
            b.angvel = new_av;
        }
        world.step(dt);

        // 8. Cache post-step pose/velocities for callers.
        if let Some(b) = world.body(self.body) {
            if b.pos.is_finite() {
                self.pose_pos = b.pos;
            }
            if b.rot.is_finite() && b.rot.length_squared() > 1e-6 {
                self.pose_rot = b.rot.normalize();
            }
            self.velocity = if b.linvel.is_finite() { b.linvel } else { Vec3::ZERO };
            self.angular_velocity = if b.angvel.is_finite() { b.angvel } else { Vec3::ZERO };
        }

        // 9. Emit clean audio & FX telemetry for this tick.
        let rpm = self.drivetrain.rpm;
        let idle = self.desc.engine.idle_rpm.max(1.0);
        let redline = self.desc.engine.redline_rpm.max(idle + 100.0);
        let rpm_norm = ((rpm - idle) / (redline - idle)).clamp(0.0, 1.0);
        let t = &mut self.telemetry;
        t.rpm_norm = if rpm_norm.is_finite() { rpm_norm } else { 0.0 };
        t.gear = self.drivetrain.gear;
        let target_load = (input.throttle * (0.58 + 0.42 * (1.0 - rpm_norm))).clamp(0.0, 1.0);
        let load_k = 1.0 - (-dt * 9.0).exp();
        t.throttle_load = (t.throttle_load + (target_load - t.throttle_load) * load_k).clamp(0.0, 1.0);
        let boost_target = if input.throttle > 0.12
            && self.drivetrain.gear != 0
            && self.drivetrain.shift_timer <= 0.0
            && rpm_norm > 0.20
        {
            input.throttle * ((rpm_norm - 0.20) / 0.48).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let boost_rate = if boost_target > t.turbo_boost { 4.2 } else { 6.5 };
        let boost_k = 1.0 - (-dt * boost_rate).exp();
        t.turbo_boost = (t.turbo_boost + (boost_target - t.turbo_boost) * boost_k).clamp(0.0, 1.0);
        if self.drivetrain.gear != old_gear {
            t.shift_impulse = 1.0;
        } else {
            t.shift_impulse = (t.shift_impulse - dt * 6.5).max(0.0);
        }
        let mut max_skid = 0.0f32;
        let mut max_comp_vel = 0.0f32;
        for i in 0..WHEEL_COUNT {
            let s = self.wheels[i];
            if s.skid_intensity.is_finite() {
                max_skid = max_skid.max(s.skid_intensity.clamp(0.0, 1.0));
            }
            if s.grounded && s.compression_velocity.is_finite() {
                max_comp_vel = max_comp_vel.max(s.compression_velocity.max(0.0));
            }
        }
        t.max_skid_intensity = max_skid;
        let impact = self.landing_impact.max(max_comp_vel);
        t.suspension_impact_speed = if impact.is_finite() { impact.max(0.0) } else { 0.0 };
    }

    /// Per-wheel ground deformation stamps for the latest tick, ready to pass straight to
    /// `renderer.stamp_ground_track(stamp)`. Grounded wheels emit a rut footprint sized by tire
    /// width, surface type, slip and speed (airborne wheels emit zero-depth stamps).
    pub fn ground_track_stamps(&self) -> [GroundTrackStamp; WHEEL_COUNT] {
        let mut out = [GroundTrackStamp::default(); WHEEL_COUNT];
        let speed = self.velocity.length();
        let vh = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        for i in 0..WHEEL_COUNT {
            let state = self.wheels[i];
            let wheel = self.desc.wheels[i];
            let base_radius = (wheel.width * 0.5 * 1.15 + (speed * 0.012).min(0.09)).clamp(0.12, 0.34);
            if !state.grounded || !state.contact_point.is_finite() {
                let p = if state.contact_point.is_finite() { state.contact_point } else { self.pose_pos };
                out[i] = GroundTrackStamp::new(Vec2::new(p.x, p.z), base_radius, 0.0, 0.0, Vec2::ZERO);
                continue;
            }
            let base_depth = match state.contact_surface {
                SurfaceKind::Sand => 0.098,
                SurfaceKind::Wood => 0.086,
                SurfaceKind::Rock => 0.050,
                SurfaceKind::Machine => 0.044,
                SurfaceKind::Metal => 0.032,
                SurfaceKind::Rubber => 0.022,
                SurfaceKind::Concrete => 0.024,
                SurfaceKind::Energy => 0.022,
            };
            let skid = if state.skid_intensity.is_finite() {
                state.skid_intensity.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let depth = (base_depth * (0.62 + 0.92 * skid)).clamp(0.008, 0.24);
            let rim = (depth * 0.48).clamp(0.0, 0.12);
            let dir = if vh.length_squared() > 0.25 {
                vh.normalize()
            } else {
                let steer = if state.steer_angle.is_finite() { state.steer_angle } else { 0.0 };
                let wf = self.pose_rot * Quat::from_axis_angle(Vec3::Y, -steer) * Vec3::NEG_Z;
                Vec3::new(wf.x, 0.0, wf.z).normalize_or_zero()
            };
            let dir_xz = if dir.length_squared() > 1e-6 && dir.is_finite() {
                let d = Vec2::new(dir.x, dir.z);
                d.normalize_or_zero()
            } else {
                Vec2::ZERO
            };
            out[i] = GroundTrackStamp::new(
                Vec2::new(state.contact_point.x, state.contact_point.z),
                if base_radius.is_finite() { base_radius } else { 0.16 },
                if depth.is_finite() { depth } else { 0.0 },
                if rim.is_finite() { rim } else { 0.0 },
                dir_xz,
            );
        }
        out
    }

    /// Chassis pose `(position, rotation)`.
    pub fn chassis_pose(&self) -> (Vec3, Quat) {
        (self.pose_pos, self.pose_rot)
    }

    /// World pose `(position, rotation)` of wheel `idx` including suspension travel, Ackermann steer
    /// and wheel roll. Returns the chassis pose for out-of-range indices.
    pub fn wheel_world_pose(&self, idx: usize) -> (Vec3, Quat) {
        if idx >= WHEEL_COUNT {
            return (self.pose_pos, self.pose_rot);
        }
        let wheel = self.desc.wheels[idx];
        let state = &self.wheels[idx];
        let comp = if state.compression.is_finite() { state.compression } else { 0.0 };
        let local_center = wheel.attach - Vec3::Y * (self.desc.suspension.rest_length - comp);
        let pos = self.pose_pos + self.pose_rot * local_center;
        let spin = if state.spin_angle.is_finite() { state.spin_angle } else { 0.0 };
        let steer = if state.steer_angle.is_finite() { state.steer_angle } else { 0.0 };
        let rot = self.pose_rot * Quat::from_axis_angle(Vec3::Y, -steer) * Quat::from_rotation_x(-spin);
        (pos, rot)
    }

    /// Current speed magnitude in km/h.
    pub fn speed_kmh(&self) -> f32 {
        self.velocity.length() * 3.6
    }

    /// Signed forward speed in m/s (positive along chassis forward).
    pub fn forward_speed(&self) -> f32 {
        self.velocity.dot(self.pose_rot * Vec3::NEG_Z)
    }

    /// Current engine speed (RPM).
    pub fn rpm(&self) -> f32 {
        self.drivetrain.rpm
    }

    /// Current gear code (`-1` reverse, `0` neutral, `1..=6`).
    pub fn gear(&self) -> i32 {
        self.drivetrain.gear
    }

    /// True when at least one wheel is grounded.
    pub fn is_grounded(&self) -> bool {
        self.wheels.iter().any(|w| w.grounded)
    }

    /// True when every wheel is off the ground.
    pub fn is_airborne(&self) -> bool {
        !self.is_grounded()
    }

    /// Snapshot of wheel `idx` (all slip/contact/suspension fields). Out-of-range returns default.
    pub fn wheel_state(&self, idx: usize) -> WheelState {
        self.wheels.get(idx).copied().unwrap_or_default()
    }

    /// Skid events produced during the most recent step.
    pub fn skid_events(&self) -> &[SkidEvent] {
        &self.skid_events
    }

    /// Chassis physics body handle.
    pub fn body_handle(&self) -> BodyHandle {
        self.body
    }

    /// Vehicle specification.
    pub fn desc(&self) -> &VehicleDesc {
        &self.desc
    }
}

fn driven_wheel(desc: &VehicleDesc, i: usize) -> bool {
    let w = desc.wheels[i];
    if w.is_front {
        desc.drivetrain.drives_front()
    } else {
        desc.drivetrain.drives_rear()
    }
}

fn redline_wheel_omega(desc: &VehicleDesc, gear: i32) -> f32 {
    let ratio = desc.gearbox.total_ratio(gear).abs();
    if ratio > 1e-4 {
        let red_rad = desc.engine.redline_rpm.max(1.0) * std::f32::consts::TAU / 60.0;
        red_rad / ratio
    } else {
        f32::INFINITY
    }
}

/// Implicit solve for wheel angular speed with drive torque, tire longitudinal force and brakes.
/// Solves `w = old + dt * (drive - F_long(w) * R) / I` via bisection (monotonic bracket) so the
/// stiff Pacejka slip curve is always stable, then applies Coulomb brake friction and a lock clamp.
#[allow(clippy::too_many_arguments)]
fn solve_ground_wheel_spin(
    old: f32,
    inertia: f32,
    drive_torque: f32,
    brake_torque: f32,
    dt: f32,
    radius: f32,
    v_long: f32,
    v_lat: f32,
    normal_load: f32,
    surface: SurfaceKind,
    tire_desc: &crate::config::TireDesc,
    grip_scale: f32,
) -> f32 {
    let radius = radius.max(0.05);
    let inv_i = 1.0 / inertia.max(0.05);
    let old = if old.is_finite() { old } else { 0.0 };
    let cap = 220.0 / radius;
    if normal_load <= 0.0 || !normal_load.is_finite() || !v_long.is_finite() || !v_lat.is_finite() {
        let mut w = old + dt * drive_torque * inv_i;
        if brake_torque > 0.0 {
            let dw = brake_torque * inv_i * dt;
            if w > 0.0 {
                w = (w - dw).max(0.0);
            } else if w < 0.0 {
                w = (w + dw).min(0.0);
            }
        }
        return if w.is_finite() { w.clamp(-cap, cap) } else { 0.0 };
    }
    let g = |w: f32| -> f32 {
        let f_long = compute_tire_forces_scaled(
            v_long,
            v_lat,
            w * radius,
            normal_load,
            surface,
            tire_desc,
            grip_scale,
        )
        .long_force;
        w - old - dt * (drive_torque - f_long * radius) * inv_i
    };
    let mut lo = -cap;
    let mut hi = cap;
    let glo = g(lo);
    let ghi = g(hi);
    let w_solved = if !glo.is_finite() || !ghi.is_finite() {
        old
    } else if glo > 0.0 {
        lo
    } else if ghi < 0.0 {
        hi
    } else {
        for _ in 0..18 {
            let mid = 0.5 * (lo + hi);
            let gm = g(mid);
            if gm > 0.0 {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let mut w = w_solved;
    if brake_torque > 0.0 {
        let dw = brake_torque * inv_i * dt;
        if w > 0.0 {
            w = (w - dw).max(0.0);
        } else if w < 0.0 {
            w = (w + dw).min(0.0);
        }
    }
    if w.is_finite() {
        w.clamp(-cap, cap)
    } else {
        0.0
    }
}

fn update_air_wheel_spin(old: f32, inertia: f32, drive_torque: f32, brake_torque: f32, dt: f32, radius: f32) -> f32 {
    let radius = radius.max(0.05);
    let inv_i = 1.0 / inertia.max(0.05);
    let old = if old.is_finite() { old } else { 0.0 };
    let mut w = old + dt * drive_torque * inv_i;
    if brake_torque > 0.0 {
        let dw = brake_torque * inv_i * dt;
        if w > 0.0 {
            w = (w - dw).max(0.0);
        } else if w < 0.0 {
            w = (w + dw).min(0.0);
        }
    }
    let cap = 220.0 / radius;
    if w.is_finite() {
        w.clamp(-cap, cap)
    } else {
        0.0
    }
}
