//! Generic 3D camera rigs: a spring-arm chase camera for third-person / RPG / driving games, an orbit camera for
//! inspection or strategy views, and deterministic trauma-based camera shake with impulse kicks.
//!
//! Guides: Blueprint Bin `third-person-camera--godotengine-godot` (sweep from the pivot toward the desired camera
//! position and keep a small clearance margin) and `camera-shake--unity-technologies-com-unity-cinemachine` (trauma
//! curve, multi-channel smooth noise; the spatial impulse machinery is omitted because a single local camera does not
//! need propagating world-space signals). Shake follows Eiserloh's trauma model in
//! `docs/references/gameplay-ai-feel-level.md` Brief 3.3: amplitude = trauma^2, linear decay, deterministic smooth
//! noise seeded by the caller (no wall clock, no RNG state).

use crate::interp::{camera_rot, wrap_pi};
use crate::probe::StaticProbe;
use crate::spring::{Spring, Spring3};
use glam::{Quat, Vec2, Vec3};
use nocturne_render::Camera;

/// Clearance kept between the spring-arm camera and the wall it stopped against, in metres.
pub const SPRING_ARM_CLEARANCE: f32 = 0.20;

/// Third-person spring-arm chase camera. The pivot follows its target with a critically damped spring; the arm
/// extends behind the pivot along `-forward`, pulls in quickly when a probe ray hits solid geometry, and relaxes back
/// out smoothly when the way is clear.
#[derive(Clone, Copy, Debug)]
pub struct SpringArmCamera {
    /// Target pivot the rig follows (the last requested pivot, not the smoothed one).
    pub pivot: Vec3,
    /// Yaw about +Y, radians; positive turns the view toward +X. Always wrapped to (-pi, pi].
    pub yaw: f32,
    /// Pitch in radians; positive looks up, clamped to `pitch_limits`.
    pub pitch: f32,
    /// Desired arm length in metres (clamped to `[min_distance, max_distance]`).
    pub target_distance: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    /// Allowed pitch range `(min, max)` in radians.
    pub pitch_limits: (f32, f32),
    /// World-space offset added to the smoothed pivot for the aim point and arm origin (over-the-shoulder rigs).
    pub shoulder_offset: Vec3,
    /// Vertical field of view in degrees.
    pub fov_deg: f32,
    /// Halflife in seconds for the smoothed pivot following the target.
    pub follow_halflife: f32,
    /// Halflife in seconds for pulling the arm in when blocked (short = snappy).
    pub arm_pull_in_halflife: f32,
    /// Halflife in seconds for relaxing the arm back out when clear (longer = smooth).
    pub arm_relax_halflife: f32,
    smoothed_pivot: Spring3,
    distance: Spring,
}

impl SpringArmCamera {
    /// A rig at `pivot` with typical third-person defaults (5 m arm, 75 degree FOV, lightly raised view).
    pub fn new(pivot: Vec3) -> Self {
        let target_distance = 5.0;
        Self {
            pivot,
            yaw: 0.0,
            pitch: -0.25,
            target_distance,
            min_distance: 0.5,
            max_distance: 12.0,
            pitch_limits: (-1.2, 1.2),
            shoulder_offset: Vec3::ZERO,
            fov_deg: 75.0,
            follow_halflife: 0.08,
            arm_pull_in_halflife: 0.03,
            arm_relax_halflife: 0.25,
            smoothed_pivot: Spring3 { x: pivot, v: Vec3::ZERO },
            distance: Spring::new(target_distance),
        }
    }

    /// Current arm distance after obstruction smoothing, in metres.
    pub fn arm_distance(&self) -> f32 {
        self.distance.x
    }

    /// Advance the rig. `look_delta` is `(dyaw, dpitch)` in radians; `zoom_delta` is metres added to
    /// `target_distance`; `probe` is the static geometry the arm tests against. `dt` is seconds.
    pub fn update(&mut self, target_pivot: Vec3, look_delta: Vec2, zoom_delta: f32, probe: Option<&StaticProbe>, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if target_pivot.is_finite() {
            self.pivot = target_pivot;
        }
        let dyaw = if look_delta.x.is_finite() { look_delta.x } else { 0.0 };
        let dpitch = if look_delta.y.is_finite() { look_delta.y } else { 0.0 };
        self.yaw = wrap_pi(self.yaw + dyaw);
        let (pitch_min, pitch_max) =
            if self.pitch_limits.0 <= self.pitch_limits.1 { self.pitch_limits } else { (self.pitch_limits.1, self.pitch_limits.0) };
        self.pitch = (self.pitch + dpitch).clamp(pitch_min, pitch_max);

        let (dmin, dmax) =
            if self.min_distance <= self.max_distance { (self.min_distance, self.max_distance) } else { (self.max_distance, self.min_distance) };
        let min_d = dmin.max(0.0);
        let max_d = dmax.max(min_d);
        let dz = if zoom_delta.is_finite() { zoom_delta } else { 0.0 };
        self.target_distance = (self.target_distance + dz).clamp(min_d, max_d);

        self.smoothed_pivot.update_h(self.pivot, self.follow_halflife, dt);

        let aim = self.smoothed_pivot.x + self.shoulder_offset;
        let forward = camera_rot(self.yaw, self.pitch, 0.0) * Vec3::NEG_Z;
        let back = -forward;
        let desired = self.target_distance;
        let allowed = match probe {
            Some(p) => match p.distance(aim, back, desired) {
                Some(hit) => (hit - SPRING_ARM_CLEARANCE).clamp(0.0, desired),
                None => desired,
            },
            None => desired,
        };
        let halflife = if allowed < self.distance.x { self.arm_pull_in_halflife } else { self.arm_relax_halflife };
        self.distance.update_h(allowed, halflife, dt);
    }

    /// Camera at the resolved arm endpoint looking at the smoothed pivot plus shoulder offset.
    pub fn camera(&self) -> Camera {
        let aim = self.smoothed_pivot.x + self.shoulder_offset;
        let rotation = camera_rot(self.yaw, self.pitch, 0.0);
        let forward = rotation * Vec3::NEG_Z;
        let pos = aim - forward * self.distance.x.max(0.0);
        Camera::new(pos, rotation, self.fov_deg.to_radians())
    }
}

/// Orbit camera looking at a fixed target, for inspection or strategy views. Yaw and pitch follow `camera_rot`:
/// positive yaw turns toward +X and positive pitch tilts the view up (so the camera sits below the target).
#[derive(Clone, Copy, Debug)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub fov_deg: f32,
}

impl OrbitCamera {
    /// An orbit camera around `target` at 8 m with a 60 degree FOV, slightly above the target.
    pub fn new(target: Vec3) -> Self {
        Self { target, yaw: 0.0, pitch: -0.35, distance: 8.0, min_distance: 0.5, max_distance: 100.0, fov_deg: 60.0 }
    }

    fn distance_bounds(&self) -> (f32, f32) {
        let (lo, hi) = if self.min_distance <= self.max_distance {
            (self.min_distance, self.max_distance)
        } else {
            (self.max_distance, self.min_distance)
        };
        let lo = lo.max(0.0);
        (lo, hi.max(lo))
    }

    /// Rotate around the target by `(dyaw, dpitch)` in radians.
    pub fn orbit(&mut self, dyaw: f32, dpitch: f32) {
        let dyaw = if dyaw.is_finite() { dyaw } else { 0.0 };
        let dpitch = if dpitch.is_finite() { dpitch } else { 0.0 };
        self.yaw = wrap_pi(self.yaw + dyaw);
        // Stay just short of straight up/down so the up vector never flips.
        self.pitch = (self.pitch + dpitch).clamp(-1.54, 1.54);
    }

    /// Slide the target parallel to the camera's right and up vectors, keeping the view orientation.
    pub fn pan(&mut self, right: f32, up: f32) {
        let rot = camera_rot(self.yaw, self.pitch, 0.0);
        let right_v = rot * Vec3::X;
        let up_v = rot * Vec3::Y;
        if right.is_finite() {
            self.target += right_v * right;
        }
        if up.is_finite() {
            self.target += up_v * up;
        }
    }

    /// Scale the orbit distance by `factor` (e.g. 0.9 to zoom in), clamped to `[min_distance, max_distance]`.
    pub fn zoom(&mut self, factor: f32) {
        let (lo, hi) = self.distance_bounds();
        if factor.is_finite() && factor > 0.0 {
            self.distance = (self.distance * factor).clamp(lo, hi);
        } else {
            self.distance = self.distance.clamp(lo, hi);
        }
    }

    /// Camera placed on the orbit sphere around `target` and looking straight at it.
    pub fn camera(&self) -> Camera {
        let rot = camera_rot(self.yaw, self.pitch, 0.0);
        let (lo, hi) = self.distance_bounds();
        let distance = self.distance.clamp(lo, hi);
        let pos = self.target - (rot * Vec3::NEG_Z) * distance;
        Camera::new(pos, rot, self.fov_deg.to_radians())
    }
}

fn hash_u64(i: i64, channel: u64, seed: u64) -> f32 {
    let mut h = seed ^ channel.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (i as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    let u = (h >> 40) as f32 / ((1u64 << 24) - 1) as f32;
    u * 2.0 - 1.0
}

/// Smooth 1D value noise in [-1, 1] (quintic interpolation, so it is C2 continuous), fully deterministic for a seed.
fn noise(t: f32, channel: u64, seed: u64) -> f32 {
    let i = t.floor();
    let f = t - i;
    let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = hash_u64(i as i64, channel, seed);
    let b = hash_u64(i as i64 + 1, channel, seed);
    a + (b - a) * s
}

/// Deterministic camera shake: trauma-driven smooth noise (amplitude = trauma^2, linear decay) plus damped
/// positional and rotational kick springs for recoil or impact impulses.
#[derive(Clone, Copy, Debug)]
pub struct CameraShake {
    /// Current trauma in [0, 1]; shake amplitude scales with `trauma^2`.
    pub trauma: f32,
    /// Trauma lost per second.
    pub decay_rate: f32,
    /// Peak rotational shake per axis at full trauma, radians.
    pub max_angle_rad: f32,
    /// Peak positional shake at full trauma, metres.
    pub max_offset_m: f32,
    /// Base oscillation frequency in Hz (noise is sampled on an integer grid scaled by this).
    pub frequency_hz: f32,
    /// Halflife in seconds of the rotational and positional kick springs.
    pub kick_halflife: f32,
    /// Seed for the noise channels; same seed and inputs give bit-identical results.
    pub seed: u64,
    clock: f32,
    kick_pos: Spring3,
    kick_rot: Spring3,
}

impl CameraShake {
    pub fn new(seed: u64) -> Self {
        Self {
            trauma: 0.0,
            decay_rate: 1.0,
            max_angle_rad: 0.035,
            max_offset_m: 0.05,
            frequency_hz: 7.0,
            kick_halflife: 0.12,
            seed,
            clock: 0.0,
            kick_pos: Spring3::default(),
            kick_rot: Spring3::default(),
        }
    }

    /// Add trauma (clamped to [0, 1]); non-finite input is ignored.
    pub fn add_trauma(&mut self, amount: f32) {
        if amount.is_finite() {
            self.trauma = (self.trauma + amount).clamp(0.0, 1.0);
        }
    }

    /// Add velocity impulses to the damped positional and rotational kick springs (metres/s, radians/s).
    pub fn add_kick(&mut self, pos_impulse: Vec3, rot_impulse: Vec3) {
        if pos_impulse.is_finite() {
            self.kick_pos.kick(pos_impulse);
        }
        if rot_impulse.is_finite() {
            self.kick_rot.kick(rot_impulse);
        }
    }

    /// Advance the shake clock, decay trauma and settle the kick springs by `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if dt == 0.0 {
            return;
        }
        self.clock += dt;
        let decay = if self.decay_rate.is_finite() { self.decay_rate.max(0.0) } else { 0.0 };
        self.trauma = (self.trauma - decay * dt).clamp(0.0, 1.0);
        self.kick_pos.update_h(Vec3::ZERO, self.kick_halflife, dt);
        self.kick_rot.update_h(Vec3::ZERO, self.kick_halflife, dt);
    }

    /// Apply the current shake and kick offsets to a base camera. With zero trauma and no kick the base camera is
    /// returned unchanged.
    pub fn apply(&self, base: Camera) -> Camera {
        let trauma = if self.trauma.is_finite() { self.trauma.clamp(0.0, 1.0) } else { 0.0 };
        let sh = trauma * trauma;
        let max_angle = if self.max_angle_rad.is_finite() { self.max_angle_rad } else { 0.0 };
        let max_offset = if self.max_offset_m.is_finite() { self.max_offset_m } else { 0.0 };
        let freq = if self.frequency_hz.is_finite() { self.frequency_hz } else { 0.0 };
        let t = self.clock * freq;
        let rot_off = self.kick_rot.x
            + Vec3::new(
                max_angle * sh * noise(t, 0, self.seed),
                max_angle * sh * noise(t, 1, self.seed),
                max_angle * sh * noise(t, 2, self.seed),
            );
        let pos_off = self.kick_pos.x
            + Vec3::new(
                max_offset * sh * noise(t, 3, self.seed),
                max_offset * sh * noise(t, 4, self.seed),
                max_offset * sh * noise(t, 5, self.seed),
            );
        if rot_off == Vec3::ZERO && pos_off == Vec3::ZERO {
            return base;
        }
        let rot = base.rot
            * Quat::from_rotation_y(rot_off.x)
            * Quat::from_rotation_x(rot_off.y)
            * Quat::from_rotation_z(rot_off.z);
        Camera { pos: base.pos + base.rot * pos_off, rot, ..base }
    }
}

impl Default for CameraShake {
    fn default() -> Self {
        Self::new(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::StaticProbe;
    use nocturne_core::Obb;
    use std::f32::consts::PI;

    fn step_arm(cam: &mut SpringArmCamera, look: Vec2, zoom: f32, probe: Option<&StaticProbe>, ticks: usize) {
        for _ in 0..ticks {
            let pivot = cam.pivot;
            cam.update(pivot, look, zoom, probe, 1.0 / 60.0);
        }
    }

    #[test]
    fn spring_arm_clamps_pitch_and_wraps_yaw() {
        let mut cam = SpringArmCamera::new(Vec3::new(0.0, 1.0, 0.0));
        cam.pitch_limits = (-0.6, 0.8);
        step_arm(&mut cam, Vec2::new(0.0, 10.0), 0.0, None, 1);
        assert!((cam.pitch - 0.8).abs() < 1e-5, "pitch {}", cam.pitch);
        step_arm(&mut cam, Vec2::new(0.0, -10.0), 0.0, None, 1);
        assert!((cam.pitch + 0.6).abs() < 1e-5, "pitch {}", cam.pitch);
        step_arm(&mut cam, Vec2::new(3.0 * PI + 0.2, 0.0), 0.0, None, 1);
        assert!(cam.yaw > -PI - 1e-5 && cam.yaw <= PI + 1e-5, "yaw {}", cam.yaw);
        assert!((cam.yaw - wrap_pi(cam.yaw)).abs() < 1e-5);
        // Zoom clamps the target distance to the configured range.
        step_arm(&mut cam, Vec2::ZERO, 1000.0, None, 1);
        assert_eq!(cam.target_distance, cam.max_distance);
        step_arm(&mut cam, Vec2::ZERO, -1000.0, None, 1);
        assert_eq!(cam.target_distance, cam.min_distance);
    }

    #[test]
    fn spring_arm_unobstructed_stays_at_target_distance() {
        let mut cam = SpringArmCamera::new(Vec3::ZERO);
        cam.yaw = 0.0;
        cam.pitch = 0.0;
        cam.target_distance = 4.0;
        cam.min_distance = 0.2;
        cam.max_distance = 20.0;
        let probe = StaticProbe::empty();
        step_arm(&mut cam, Vec2::ZERO, 0.0, Some(&probe), 180);
        let c = cam.camera();
        let d = c.pos.distance(Vec3::ZERO);
        assert!((d - 4.0).abs() < 1e-2, "unobstructed arm distance {d}");
        assert!((c.forward().dot((Vec3::ZERO - c.pos).normalize()) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn spring_arm_pulls_in_before_wall_and_relaxes_when_clear() {
        let mut cam = SpringArmCamera::new(Vec3::ZERO);
        cam.yaw = 0.0;
        cam.pitch = 0.0;
        cam.target_distance = 5.0;
        cam.min_distance = 0.2;
        cam.max_distance = 10.0;
        // yaw 0, pitch 0: camera looks down -Z, so the arm extends toward +Z. Wall face sits at z = 2.8.
        let wall_dist = 2.8f32;
        let wall = Obb::axis_aligned(Vec3::new(0.0, 0.0, 3.0), Vec3::new(2.0, 2.0, 0.2));
        let probe = StaticProbe::from_geometry(vec![wall], None);
        step_arm(&mut cam, Vec2::ZERO, 0.0, Some(&probe), 60);
        let blocked = cam.camera().pos.distance(Vec3::ZERO);
        assert!(blocked < wall_dist, "camera at {blocked} should be in front of wall at {wall_dist}");
        assert!(blocked > 1.0, "camera should still be behind the pivot, got {blocked}");
        assert!((blocked - (wall_dist - SPRING_ARM_CLEARANCE)).abs() < 0.05, "blocked {blocked}");

        // Remove the wall: the pay-out is gradual (not an instant snap), then reaches the target distance.
        let empty = StaticProbe::empty();
        step_arm(&mut cam, Vec2::ZERO, 0.0, Some(&empty), 1);
        let after_one = cam.camera().pos.distance(Vec3::ZERO);
        assert!(after_one > blocked + 1e-4, "arm should start relaxing out: {blocked} -> {after_one}");
        assert!(after_one < 4.9, "relax should be smooth, not instant: {after_one}");
        step_arm(&mut cam, Vec2::ZERO, 0.0, Some(&empty), 600);
        let relaxed = cam.camera().pos.distance(Vec3::ZERO);
        assert!((relaxed - 5.0).abs() < 1e-2, "relaxed arm distance {relaxed}");
    }

    #[test]
    fn orbit_camera_always_faces_target() {
        let mut cam = OrbitCamera::new(Vec3::new(3.0, 1.0, -2.0));
        for (dyaw, dpitch, pan_r, pan_u, zoom) in [
            (0.0, 0.0, 0.0, 0.0, 0.9),
            (0.7, 0.2, 1.0, 0.0, 1.1),
            (-2.5, -0.9, 0.0, 2.0, 0.8),
            (PI * 0.9, 0.4, -1.5, 1.5, 1.2),
            (0.0, 5.0, 0.0, 0.0, 1.0),
            (0.0, -10.0, 0.0, 0.0, 1.0),
        ] {
            cam.orbit(dyaw, dpitch);
            cam.pan(pan_r, pan_u);
            cam.zoom(zoom);
            let c = cam.camera();
            let to = (cam.target - c.pos).normalize();
            assert!(c.forward().dot(to) > 0.999, "forward {:?} vs to-target {:?}", c.forward(), to);
            assert!(c.pos.is_finite() && c.rot.is_finite());
        }
    }

    #[test]
    fn orbit_zoom_clamps_to_limits() {
        let mut cam = OrbitCamera::new(Vec3::ZERO);
        cam.min_distance = 2.0;
        cam.max_distance = 10.0;
        for _ in 0..50 {
            cam.zoom(0.5);
        }
        assert_eq!(cam.distance, 2.0);
        assert!((cam.camera().pos.distance(Vec3::ZERO) - 2.0).abs() < 1e-4);
        for _ in 0..50 {
            cam.zoom(2.0);
        }
        assert_eq!(cam.distance, 10.0);
        cam.zoom(-1.0);
        assert_eq!(cam.distance, 10.0, "invalid zoom factor must not escape the range");
        cam.zoom(f32::NAN);
        assert_eq!(cam.distance, 10.0);
        cam.distance = 100.0;
        assert!((cam.camera().pos.distance(Vec3::ZERO) - 10.0).abs() < 1e-4);
    }

    #[test]
    fn orbit_pan_moves_parallel_to_camera_right_and_up() {
        let mut cam = OrbitCamera::new(Vec3::new(1.0, 2.0, 3.0));
        cam.yaw = 0.7;
        cam.pitch = -0.3;
        let before_target = cam.target;
        let before_cam = cam.camera();
        cam.pan(2.0, -1.5);
        let delta = cam.target - before_target;
        assert!((delta.dot(before_cam.right()) - 2.0).abs() < 1e-4, "right component {}", delta.dot(before_cam.right()));
        assert!((delta.dot(before_cam.up()) + 1.5).abs() < 1e-4, "up component {}", delta.dot(before_cam.up()));
        assert!(delta.dot(before_cam.forward()).abs() < 1e-4, "pan must not move along the view axis");
        let after = cam.camera();
        assert!(after.rot.angle_between(before_cam.rot) < 1e-5, "pan keeps orientation");
        assert!((after.pos.distance(cam.target) - before_cam.pos.distance(before_target)).abs() < 1e-4);
    }

    #[test]
    fn shake_is_deterministic_for_same_seed_and_inputs() {
        let mut a = CameraShake::new(0xfeed_beef);
        let mut b = CameraShake::new(0xfeed_beef);
        let base = Camera::new(Vec3::new(1.0, 2.0, 3.0), camera_rot(0.4, -0.2, 0.1), 1.2);
        for tick in 0..120 {
            a.add_trauma(0.03);
            b.add_trauma(0.03);
            if tick % 17 == 0 {
                let pos = Vec3::new(1.5, -2.0, 0.75);
                let rot = Vec3::new(0.25, -0.1, 0.3);
                a.add_kick(pos, rot);
                b.add_kick(pos, rot);
            }
            a.update(1.0 / 60.0);
            b.update(1.0 / 60.0);
            let (ca, cb) = (a.apply(base), b.apply(base));
            assert_eq!(ca.pos.to_array().map(f32::to_bits), cb.pos.to_array().map(f32::to_bits));
            assert_eq!(ca.rot.to_array().map(f32::to_bits), cb.rot.to_array().map(f32::to_bits));
        }
        let mut other = CameraShake::new(0x1234);
        other.add_trauma(0.5);
        other.update(1.0 / 60.0);
        let mut same = CameraShake::new(0xfeed_beef);
        same.add_trauma(0.5);
        same.update(1.0 / 60.0);
        assert_ne!(same.apply(base).pos.to_array().map(f32::to_bits), other.apply(base).pos.to_array().map(f32::to_bits));
    }

    #[test]
    fn shake_zero_trauma_is_exactly_identity() {
        let mut shake = CameraShake::new(7);
        let base = Camera::new(Vec3::new(1.0, 2.0, 3.0), camera_rot(0.3, 0.1, 0.2), 1.0);
        for _ in 0..30 {
            shake.update(1.0 / 60.0);
            let c = shake.apply(base);
            assert_eq!(c.pos.to_array().map(f32::to_bits), base.pos.to_array().map(f32::to_bits));
            assert_eq!(c.rot.to_array().map(f32::to_bits), base.rot.to_array().map(f32::to_bits));
            assert_eq!(c.fov_y.to_bits(), base.fov_y.to_bits());
        }
        assert_eq!(shake.trauma, 0.0);
    }

    #[test]
    fn shake_trauma_decays_to_zero_and_never_nans() {
        let mut shake = CameraShake::new(99);
        let base = Camera::new(Vec3::new(0.0, 1.7, 0.0), camera_rot(0.0, 0.0, 0.0), 1.0);
        shake.add_trauma(50.0);
        assert!(shake.trauma <= 1.0);
        shake.add_kick(Vec3::new(3.0, -4.0, 1.0), Vec3::new(1.0, 0.5, -0.5));
        let mut moved = false;
        for _ in 0..300 {
            shake.update(1.0 / 60.0);
            assert!(shake.trauma.is_finite() && shake.trauma >= 0.0);
            let c = shake.apply(base);
            assert!(c.pos.is_finite() && c.rot.is_finite());
            if (c.pos - base.pos).length() > 1e-6 || c.rot.angle_between(base.rot) > 1e-6 {
                moved = true;
            }
        }
        assert!(moved, "shake and kick should perturb the camera while active");
        assert_eq!(shake.trauma, 0.0, "trauma must decay all the way to zero");
        // Hostile inputs never produce NaN.
        shake.add_trauma(f32::NAN);
        shake.add_kick(Vec3::splat(f32::NAN), Vec3::splat(f32::INFINITY));
        shake.update(f32::NAN);
        let c = shake.apply(base);
        assert!(c.pos.is_finite() && c.rot.is_finite());
    }
}
