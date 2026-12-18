//! Vehicle cameras built on `nocturne_gameplay::{SpringArmCamera, CameraShake}`:
//! third-person velocity-blended chase view with look-ahead yaw, smooth reversing view flip, dynamic
//! speed FOV (`60 -> 74` deg), landing/bump shake and optional `StaticProbe` collision pull-in, plus
//! first-person cockpit and hood modes with steering apex look, acceleration pitch, road bob and
//! clamped free look.

use crate::controller::Vehicle;
use glam::{Quat, Vec2, Vec3};
use nocturne_gameplay::{smootherstep, wrap_pi, CameraShake, SpringArmCamera, StaticProbe};
use nocturne_render::Camera;

/// Camera presentation mode for a drivable vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleCameraMode {
    /// Third-person chase camera with spring-arm collision pull-in.
    TpsChase,
    /// First-person driver eye camera anchored inside the cabin.
    FpsCockpit,
    /// First-person camera mounted on the hood looking forward.
    Hood,
}

impl VehicleCameraMode {
    /// Next mode in the deterministic cycle (`TpsChase -> FpsCockpit -> Hood -> TpsChase`).
    pub fn next(self) -> Self {
        match self {
            VehicleCameraMode::TpsChase => VehicleCameraMode::FpsCockpit,
            VehicleCameraMode::FpsCockpit => VehicleCameraMode::Hood,
            VehicleCameraMode::Hood => VehicleCameraMode::TpsChase,
        }
    }
}

/// Tunable first-person cockpit/hood camera behavior.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CockpitCameraConfig {
    /// Driver eye position in chassis-local coordinates (metres).
    pub eye_local: Vec3,
    /// First-person vertical FOV in degrees.
    pub fov_deg: f32,
    /// Maximum yaw look-in toward the steering apex (radians).
    pub apex_look_max_rad: f32,
    /// Maximum pitch response to longitudinal acceleration (radians).
    pub accel_pitch_rad: f32,
    /// Scale applied to the deterministic road surface bob.
    pub road_bob_scale: f32,
    /// Maximum relative free-look yaw in radians.
    pub free_look_yaw_limit_rad: f32,
    /// Maximum relative free-look pitch in radians.
    pub free_look_pitch_limit_rad: f32,
}

impl Default for CockpitCameraConfig {
    fn default() -> Self {
        Self {
            eye_local: Vec3::new(-0.36, 0.56, -0.05),
            fov_deg: 68.0,
            apex_look_max_rad: 0.20,
            accel_pitch_rad: 0.035,
            road_bob_scale: 1.0,
            free_look_yaw_limit_rad: 1.35,
            free_look_pitch_limit_rad: 0.65,
        }
    }
}

impl CockpitCameraConfig {
    /// Clamp all fields to finite, safe ranges.
    pub fn sanitized(self) -> Self {
        let def = Self::default();
        let eye = if self.eye_local.is_finite() { self.eye_local } else { def.eye_local };
        let f = |v: f32, fallback: f32, lo: f32, hi: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fallback }
        };
        Self {
            eye_local: eye,
            fov_deg: f(self.fov_deg, def.fov_deg, 35.0, 110.0),
            apex_look_max_rad: f(self.apex_look_max_rad, def.apex_look_max_rad, 0.0, 0.8),
            accel_pitch_rad: f(self.accel_pitch_rad, def.accel_pitch_rad, 0.0, 0.15),
            road_bob_scale: f(self.road_bob_scale, def.road_bob_scale, 0.0, 2.5),
            free_look_yaw_limit_rad: f(self.free_look_yaw_limit_rad, def.free_look_yaw_limit_rad, 0.0, std::f32::consts::PI),
            free_look_pitch_limit_rad: f(self.free_look_pitch_limit_rad, def.free_look_pitch_limit_rad, 0.0, 1.45),
        }
    }
}

/// Third-person / first-person vehicle camera rig.
#[derive(Clone, Debug)]
pub struct VehicleCameraRig {
    /// Underlying spring-arm rig (pivot smoothing, collision pull-in, FOV).
    pub arm: SpringArmCamera,
    /// Deterministic camera shake (trauma + kick springs).
    pub shake: CameraShake,
    /// Smoothed camera yaw in radians (positive looks toward +X).
    pub yaw: f32,
    /// Camera pitch in radians (negative looks down toward the car).
    pub pitch: f32,
    /// Desired arm length in metres.
    pub distance: f32,
    /// Minimum arm length.
    pub min_distance: f32,
    /// Maximum arm length.
    pub max_distance: f32,
    /// Height of the aim pivot above the chassis origin (m).
    pub height_offset: f32,
    /// Current smoothed vertical FOV in degrees.
    pub fov_deg: f32,
    /// Base FOV at rest (degrees).
    pub base_fov_deg: f32,
    /// Maximum FOV at/above `boost_speed_kmh` (degrees).
    pub max_fov_deg: f32,
    /// Speed at which the FOV boost approaches its maximum (km/h).
    pub boost_speed_kmh: f32,
    /// Yaw smoothing rate (1/s).
    pub yaw_rate: f32,
    /// How strongly the yaw blends toward travel direction when drifting/reversing (`0..=1`).
    pub velocity_blend: f32,
    mode: VehicleCameraMode,
    cockpit: CockpitCameraConfig,
    free_look_target: Vec2,
    free_look: Vec2,
    apex_yaw: f32,
    accel_smoothed: f32,
    prev_forward_speed: f32,
    bob_phase: f32,
    first_person_cam: Camera,
}

impl VehicleCameraRig {
    /// Create a chase rig with typical rally-game defaults (5.6 m arm, 60..74 deg FOV).
    pub fn new(seed: u64) -> Self {
        let mut arm = SpringArmCamera::new(Vec3::ZERO);
        arm.follow_halflife = 0.055;
        arm.arm_pull_in_halflife = 0.04;
        arm.arm_relax_halflife = 0.28;
        arm.target_distance = 5.6;
        arm.min_distance = 2.0;
        arm.max_distance = 9.5;
        arm.pitch = -0.16;
        arm.pitch_limits = (-0.55, 0.25);
        arm.shoulder_offset = Vec3::new(0.0, 0.32, 0.0);
        arm.fov_deg = 60.0;
        Self {
            arm,
            shake: CameraShake::new(seed),
            yaw: 0.0,
            pitch: -0.16,
            distance: 5.6,
            min_distance: 2.0,
            max_distance: 9.5,
            height_offset: 0.38,
            fov_deg: 60.0,
            base_fov_deg: 60.0,
            max_fov_deg: 74.0,
            boost_speed_kmh: 135.0,
            yaw_rate: 6.5,
            velocity_blend: 0.78,
            mode: VehicleCameraMode::TpsChase,
            cockpit: CockpitCameraConfig::default(),
            free_look_target: Vec2::ZERO,
            free_look: Vec2::ZERO,
            apex_yaw: 0.0,
            accel_smoothed: 0.0,
            prev_forward_speed: 0.0,
            bob_phase: 0.0,
            first_person_cam: Camera::new(Vec3::ZERO, Quat::IDENTITY, 68.0f32.to_radians()),
        }
    }

    /// Set the desired chase distance (clamped to the rig limits).
    pub fn set_distance(&mut self, distance: f32) {
        if distance.is_finite() {
            self.distance = distance.clamp(self.min_distance, self.max_distance);
        }
    }

    /// Current camera presentation mode.
    pub fn mode(&self) -> VehicleCameraMode {
        self.mode
    }

    /// Select a camera mode (`TpsChase`, `FpsCockpit` or `Hood`).
    pub fn set_mode(&mut self, mode: VehicleCameraMode) {
        self.mode = mode;
    }

    /// Advance to the next camera mode and return it.
    pub fn cycle_mode(&mut self) -> VehicleCameraMode {
        self.mode = self.mode.next();
        self.mode
    }

    /// Replace the first-person cockpit/hood configuration (sanitized to finite ranges).
    pub fn set_cockpit_config(&mut self, config: CockpitCameraConfig) {
        self.cockpit = config.sanitized();
        self.free_look_target.x = self
            .free_look_target
            .x
            .clamp(-self.cockpit.free_look_yaw_limit_rad, self.cockpit.free_look_yaw_limit_rad);
        self.free_look_target.y = self
            .free_look_target
            .y
            .clamp(-self.cockpit.free_look_pitch_limit_rad, self.cockpit.free_look_pitch_limit_rad);
        let yaw_clamp = self.cockpit.free_look_yaw_limit_rad;
        let pitch_clamp = self.cockpit.free_look_pitch_limit_rad;
        self.free_look_target.x = self.free_look_target.x.clamp(-yaw_clamp, yaw_clamp);
        self.free_look_target.y = self.free_look_target.y.clamp(-pitch_clamp, pitch_clamp);
        self.free_look.x = self.free_look.x.clamp(-yaw_clamp, yaw_clamp);
        self.free_look.y = self.free_look.y.clamp(-pitch_clamp, pitch_clamp);
    }

    /// Current first-person configuration.
    pub fn cockpit_config(&self) -> CockpitCameraConfig {
        self.cockpit
    }

    /// Set relative first-person free-look yaw/pitch offsets in radians (clamped to the config limits).
    pub fn set_free_look(&mut self, yaw_rad: f32, pitch_rad: f32) {
        let yaw = if yaw_rad.is_finite() { yaw_rad } else { 0.0 };
        let pitch = if pitch_rad.is_finite() { pitch_rad } else { 0.0 };
        self.free_look_target = Vec2::new(
            yaw.clamp(-self.cockpit.free_look_yaw_limit_rad, self.cockpit.free_look_yaw_limit_rad),
            pitch.clamp(-self.cockpit.free_look_pitch_limit_rad, self.cockpit.free_look_pitch_limit_rad),
        );
    }

    /// Current smoothed free-look offsets `(yaw, pitch)` in radians.
    pub fn free_look(&self) -> Vec2 {
        self.free_look
    }

    /// Update yaw/FOV/shake/pivot from the vehicle state and advance the spring arm.
    pub fn update(&mut self, vehicle: &Vehicle, probe: Option<&StaticProbe>, dt: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let (pos, rot) = vehicle.chassis_pose();
        let pos = if pos.is_finite() { pos } else { Vec3::ZERO };
        let forward = rot * Vec3::NEG_Z;
        let fh = Vec3::new(forward.x, 0.0, forward.z);
        let heading_yaw = if fh.length_squared() > 1e-6 {
            let fhn = fh.normalize();
            fhn.x.atan2(-fhn.z)
        } else {
            self.yaw
        };

        let vel = vehicle.velocity;
        let vh = if vel.is_finite() { Vec3::new(vel.x, 0.0, vel.z) } else { Vec3::ZERO };
        let speed = vh.length();
        let forward_vel = if vel.is_finite() { vel.dot(rot * Vec3::NEG_Z) } else { 0.0 };
        let reverse_gear = vehicle.gear() < 0;
        let reversing = reverse_gear || forward_vel < -0.15;
        let mut target_yaw = heading_yaw;
        if reversing {
            // Smoothly swing the chase camera around toward the direction of travel so reverse
            // driving is framed like forward driving even at low reverse speeds.
            let vel_yaw = if speed > 0.12 {
                let vel_n = vh / speed;
                vel_n.x.atan2(-vel_n.z)
            } else {
                heading_yaw + std::f32::consts::PI
            };
            let blend = self.velocity_blend.clamp(0.0, 1.0).max(0.94);
            target_yaw = heading_yaw + wrap_pi(vel_yaw - heading_yaw) * blend;
        } else if speed > 0.6 {
            let vel_n = vh / speed;
            let vel_yaw = vel_n.x.atan2(-vel_n.z);
            let blend = (speed / 4.5).clamp(0.0, 1.0) * self.velocity_blend.clamp(0.0, 1.0);
            target_yaw = heading_yaw + wrap_pi(vel_yaw - heading_yaw) * blend;
        }
        let yaw_rate = if reversing { self.yaw_rate.max(9.5) } else { self.yaw_rate.max(0.1) };
        let yaw_k = 1.0 - (-dt * yaw_rate).exp();
        self.yaw = wrap_pi(self.yaw + wrap_pi(target_yaw - self.yaw) * yaw_k);

        // Dynamic FOV: 60 deg at rest -> 74 deg at speed in chase view, fixed cockpit FOV otherwise.
        let t = (vehicle.speed_kmh() / self.boost_speed_kmh.max(1.0)).clamp(0.0, 1.0);
        let chase_target_fov = self.base_fov_deg + (self.max_fov_deg - self.base_fov_deg) * smootherstep(t);
        let target_fov = match self.mode {
            VehicleCameraMode::TpsChase => chase_target_fov,
            VehicleCameraMode::FpsCockpit | VehicleCameraMode::Hood => self.cockpit.fov_deg,
        };
        let fov_k = 1.0 - (-dt * 3.5).exp();
        self.fov_deg += (target_fov - self.fov_deg) * fov_k;
        if !self.fov_deg.is_finite() {
            self.fov_deg = target_fov;
        }

        // Pitch stays fixed so the horizon is steady through jumps; the pivot springs vertically.
        self.arm.yaw = self.yaw;
        self.arm.pitch = self.pitch;
        self.arm.target_distance = self.distance;
        self.arm.min_distance = self.min_distance;
        self.arm.max_distance = self.max_distance;
        self.arm.fov_deg = match self.mode {
            VehicleCameraMode::TpsChase => self.fov_deg,
            VehicleCameraMode::FpsCockpit | VehicleCameraMode::Hood => chase_target_fov,
        };
        let pivot = pos + Vec3::Y * self.height_offset;

        // First-person steering apex, acceleration pitch, free look and deterministic road bob.
        let steer_mid = {
            let a = vehicle.wheels[0].steer_angle;
            let b = vehicle.wheels[1].steer_angle;
            if a.is_finite() && b.is_finite() { 0.5 * (a + b) } else { 0.0 }
        };
        let max_steer = if vehicle.desc.tire.max_steer_angle.is_finite() {
            vehicle.desc.tire.max_steer_angle.abs().max(0.1)
        } else {
            0.5
        };
        let speed_factor = (speed / 12.0).clamp(0.0, 1.0) * 0.75 + 0.25;
        let apex_target = (steer_mid / max_steer).clamp(-1.0, 1.0) * self.cockpit.apex_look_max_rad * speed_factor;
        if dt > 0.0 {
            let apex_k = 1.0 - (-dt * 4.5).exp();
            self.apex_yaw += (apex_target - self.apex_yaw) * apex_k;
            if !self.apex_yaw.is_finite() {
                self.apex_yaw = 0.0;
            }
            let look_k = 1.0 - (-dt * 12.0).exp();
            self.free_look += (self.free_look_target - self.free_look) * look_k;
            if !self.free_look.is_finite() {
                self.free_look = Vec2::ZERO;
            }
            let raw_accel = ((forward_vel - self.prev_forward_speed) / dt).clamp(-40.0, 40.0);
            let accel_k = 1.0 - (-dt * 5.0).exp();
            self.accel_smoothed += (raw_accel - self.accel_smoothed) * accel_k;
            if !self.accel_smoothed.is_finite() {
                self.accel_smoothed = 0.0;
            }
            let bob_rate = 2.0 + speed * 0.14;
            self.bob_phase = (self.bob_phase + dt * bob_rate).rem_euclid(std::f32::consts::TAU);
            if !self.bob_phase.is_finite() {
                self.bob_phase = 0.0;
            }
        }
        self.prev_forward_speed = forward_vel;

        let bob_amp = (speed / 25.0).clamp(0.0, 1.0).sqrt() * self.cockpit.road_bob_scale;
        let bob = (self.bob_phase.sin() * 0.005 + (self.bob_phase * 2.3 + 0.7).sin() * 0.0018) * bob_amp;
        let yaw_off = self.apex_yaw + self.free_look.x;
        let accel_pitch = (self.accel_smoothed / 9.81).clamp(-1.0, 1.0) * self.cockpit.accel_pitch_rad;
        let pitch_off = accel_pitch + self.free_look.y;
        let first_rot = rot * Quat::from_rotation_y(-yaw_off) * Quat::from_rotation_x(pitch_off);
        let first_local = match self.mode {
            VehicleCameraMode::FpsCockpit => self.cockpit.eye_local + Vec3::Y * bob,
            VehicleCameraMode::Hood => {
                let hx = vehicle.desc.chassis_half_extents;
                let half_y = if hx.y.is_finite() { hx.y.abs().clamp(0.2, 3.0) } else { 0.3 };
                let half_z = if hx.z.is_finite() { hx.z.abs().clamp(0.5, 6.0) } else { 2.0 };
                Vec3::new(0.0, half_y + 0.42, -half_z * 0.42) + Vec3::Y * bob
            }
            VehicleCameraMode::TpsChase => self.cockpit.eye_local,
        };
        let first_pos = pos + rot * first_local;
        let first_pos = if first_pos.is_finite() { first_pos } else { pos };
        let first_rot = if first_rot.is_finite() && first_rot.length_squared() > 1e-6 {
            first_rot.normalize()
        } else {
            rot
        };
        let fov_rad = if self.fov_deg.is_finite() { self.fov_deg.to_radians() } else { 1.0 };
        self.first_person_cam = Camera::new(first_pos, first_rot, fov_rad);

        // Landing / bump shake impulses.
        let impact = if vehicle.landing_impact.is_finite() { vehicle.landing_impact.max(0.0) } else { 0.0 };
        if impact > 0.5 {
            self.shake.add_trauma((impact / 14.0).clamp(0.0, 0.65));
            self.shake.add_kick(Vec3::new(0.0, -impact * 0.012, 0.0), Vec3::new(0.0, impact * 0.01, 0.0));
        }
        let mut max_cv = 0.0f32;
        for w in &vehicle.wheels {
            if w.compression_velocity.is_finite() {
                max_cv = max_cv.max(w.compression_velocity);
            }
        }
        if max_cv > 2.0 {
            self.shake.add_trauma(((max_cv - 2.0) / 30.0).clamp(0.0, 0.22));
        }
        self.shake.update(dt);

        self.arm.update(pivot, Vec2::ZERO, 0.0, probe, dt);
    }

    /// Resolved camera for this frame with shake applied (chase, cockpit or hood depending on mode).
    pub fn camera(&self) -> Camera {
        match self.mode {
            VehicleCameraMode::TpsChase => self.shake.apply(self.arm.camera()),
            VehicleCameraMode::FpsCockpit | VehicleCameraMode::Hood => self.shake.apply(self.first_person_cam),
        }
    }

    /// Current smoothed vertical FOV in degrees.
    pub fn fov_deg(&self) -> f32 {
        self.fov_deg
    }

    /// Current camera look yaw in radians.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// Read-only access to the camera shake state.
    pub fn shake(&self) -> &CameraShake {
        &self.shake
    }
}
