//! Chase camera built on `nocturne_gameplay::{SpringArmCamera, CameraShake}`:
//! velocity-blended look-ahead yaw, smooth reversing view flip, dynamic speed FOV (`60 -> 74` deg),
//! landing/bump shake impulses and optional `StaticProbe` collision pull-in.

use crate::controller::Vehicle;
use glam::{Vec2, Vec3};
use nocturne_gameplay::{smootherstep, wrap_pi, CameraShake, SpringArmCamera, StaticProbe};
use nocturne_render::Camera;

/// Third-person vehicle chase camera rig.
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
        }
    }

    /// Set the desired chase distance (clamped to the rig limits).
    pub fn set_distance(&mut self, distance: f32) {
        if distance.is_finite() {
            self.distance = distance.clamp(self.min_distance, self.max_distance);
        }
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

        // Dynamic FOV: 60 deg at rest -> 74 deg at speed.
        let t = (vehicle.speed_kmh() / self.boost_speed_kmh.max(1.0)).clamp(0.0, 1.0);
        let target_fov = self.base_fov_deg + (self.max_fov_deg - self.base_fov_deg) * smootherstep(t);
        let fov_k = 1.0 - (-dt * 3.5).exp();
        self.fov_deg += (target_fov - self.fov_deg) * fov_k;
        if !self.fov_deg.is_finite() {
            self.fov_deg = self.base_fov_deg;
        }

        // Pitch stays fixed so the horizon is steady through jumps; the pivot springs vertically.
        self.arm.yaw = self.yaw;
        self.arm.pitch = self.pitch;
        self.arm.target_distance = self.distance;
        self.arm.min_distance = self.min_distance;
        self.arm.max_distance = self.max_distance;
        self.arm.fov_deg = self.fov_deg;
        let pivot = pos + Vec3::Y * self.height_offset;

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

    /// Resolved camera for this frame (spring arm with shake applied).
    pub fn camera(&self) -> Camera {
        self.shake.apply(self.arm.camera())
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
