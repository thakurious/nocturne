//! Third-person action-RPG "Souls-like" camera rig with seamless free orbit and lock-on boss framing.
//!
//! Lock-on framing works for any target scale: a 1.85 m humanoid and a 4.0 m tall / 8.4 m wingspan giant boss use
//! the same data. The rig keeps a weighted look-at point between the player's shoulder and the boss chest
//! (`boss_height_bias`), widens the pullback distance from the boss radius/height and close-loom proximity, smooths
//! follow and look-at with closed-form critically-damped springs, clears walls through `StaticProbe`, and layers
//! directional impact micro-punch, deterministic trauma shake and a subtle FOV breathe.

use crate::camera_rig::CameraShake;
use crate::interp::{camera_rot, wrap_pi};
use crate::probe::StaticProbe;
use crate::spring::{Spring, Spring3};
use glam::{Quat, Vec2, Vec3};
use nocturne_render::Camera;

/// Minimum FOV widen for heavy slams/parries/dashes, in degrees.
pub const FOV_BREATHE_MIN_DEG: f32 = 3.0;
/// Maximum FOV widen for heavy slams/parries/dashes, in degrees.
pub const FOV_BREATHE_MAX_DEG: f32 = 6.0;

fn fin(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn fin_nonneg(v: f32) -> f32 {
    fin(v, 0.0).max(0.0)
}

fn finite_vec3(v: Vec3) -> Vec3 {
    if v.is_finite() {
        v
    } else {
        Vec3::ZERO
    }
}

fn yaw_pitch_from_dir(dir: Vec3) -> (f32, f32) {
    let d = if dir.is_finite() { dir.normalize_or_zero() } else { Vec3::ZERO };
    if d.length_squared() < 1e-8 {
        return (0.0, 0.0);
    }
    let yaw = wrap_pi(d.x.atan2(-d.z));
    let pitch = d.y.clamp(-1.0, 1.0).asin();
    (yaw, pitch)
}

/// Tunable framing/feel parameters for [`SoulsCameraRig`]. All values are sanitised on use so mutating the public
/// struct to hostile numbers cannot produce NaN or panic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoulsCameraConfig {
    /// Base vertical field of view in degrees.
    pub fov_deg: f32,
    /// Minimum and maximum camera arm length in metres.
    pub min_distance: f32,
    pub max_distance: f32,
    /// Baseline lock-on distance before boss fit/loom/separation terms.
    pub base_distance: f32,
    /// Initial free-orbit distance.
    pub free_distance: f32,
    /// Camera pivot height above the player root.
    pub pivot_height_m: f32,
    /// Player shoulder height above the player root used for the weighted look-at point.
    pub player_shoulder_height_m: f32,
    /// Fraction of boss height used as the boss chest/center look-at anchor (e.g. 0.62).
    pub boss_height_bias: f32,
    /// Weight of the boss chest in the weighted look-at point (`0` = player shoulder, `1` = boss chest).
    pub boss_look_weight: f32,
    /// Assumed viewport aspect ratio (width / height) for horizontal framing needs.
    pub aspect_ratio: f32,
    /// Multiplier on the boss size fit requirement.
    pub fit_scale: f32,
    /// Close-loom proximity starts widening once `player_to_boss_dist < boss_radius * close_loom_factor`.
    pub close_loom_factor: f32,
    /// Extra pullback metres per metre of looming overlap.
    pub close_loom_pullback_scale: f32,
    /// Pullback per metre of player-to-boss separation (clamped by `max_separation_pullback_m`).
    pub separation_pullback_scale: f32,
    pub max_separation_pullback_m: f32,
    /// Free-orbit pitch limits in radians.
    pub min_pitch_rad: f32,
    pub max_pitch_rad: f32,
    /// Critically-damped spring halflives.
    pub follow_halflife_s: f32,
    pub look_halflife_s: f32,
    pub distance_halflife_s: f32,
    /// Clearance kept between the camera and a probed wall, and the snappy pull-in halflife.
    pub wall_clearance_m: f32,
    pub wall_pull_in_halflife_s: f32,
    /// Maximum FOV breathe in degrees and its relaxation halflife.
    pub fov_breathe_max_deg: f32,
    pub fov_breathe_halflife_s: f32,
    /// Impact micro-punch tuning (world-space positional scale, yaw/pitch angular scales, halflife).
    pub punch_position_scale: f32,
    pub punch_yaw_scale: f32,
    pub punch_pitch_scale: f32,
    pub punch_halflife_s: f32,
    /// Seed for deterministic trauma-shake noise.
    pub shake_seed: u64,
    /// Lock target position jumps larger than this snap the boss follow spring instead of sweeping.
    pub lock_teleport_snap_m: f32,
}

impl Default for SoulsCameraConfig {
    fn default() -> Self {
        Self {
            fov_deg: 60.0,
            min_distance: 1.2,
            max_distance: 14.0,
            base_distance: 3.8,
            free_distance: 4.2,
            pivot_height_m: 1.55,
            player_shoulder_height_m: 1.35,
            boss_height_bias: 0.62,
            boss_look_weight: 0.45,
            aspect_ratio: 16.0 / 9.0,
            fit_scale: 1.0,
            close_loom_factor: 1.6,
            close_loom_pullback_scale: 0.55,
            separation_pullback_scale: 0.15,
            max_separation_pullback_m: 3.0,
            min_pitch_rad: -1.15,
            max_pitch_rad: 0.85,
            follow_halflife_s: 0.07,
            look_halflife_s: 0.09,
            distance_halflife_s: 0.22,
            wall_clearance_m: 0.22,
            wall_pull_in_halflife_s: 0.03,
            fov_breathe_max_deg: FOV_BREATHE_MAX_DEG,
            fov_breathe_halflife_s: 0.22,
            punch_position_scale: 2.0,
            punch_yaw_scale: 1.0,
            punch_pitch_scale: 0.8,
            punch_halflife_s: 0.08,
            shake_seed: 0x5eed_5a11_ca0e,
            lock_teleport_snap_m: 20.0,
        }
    }
}

impl SoulsCameraConfig {
    fn sanitized(self) -> Self {
        let mut c = self;
        c.fov_deg = fin(c.fov_deg, 60.0).clamp(10.0, 150.0);
        c.min_distance = fin(c.min_distance, 1.2).clamp(0.1, 50.0);
        c.max_distance = fin(c.max_distance, 14.0).clamp(c.min_distance, 100.0);
        c.base_distance = fin(c.base_distance, 3.8).clamp(c.min_distance, c.max_distance);
        c.free_distance = fin(c.free_distance, 4.2).clamp(c.min_distance, c.max_distance);
        c.pivot_height_m = fin(c.pivot_height_m, 1.55).clamp(0.0, 10.0);
        c.player_shoulder_height_m = fin(c.player_shoulder_height_m, 1.35).clamp(0.0, 10.0);
        c.boss_height_bias = fin(c.boss_height_bias, 0.62).clamp(0.0, 1.5);
        c.boss_look_weight = fin(c.boss_look_weight, 0.45).clamp(0.0, 1.0);
        c.aspect_ratio = fin(c.aspect_ratio, 16.0 / 9.0).clamp(0.5, 4.0);
        c.fit_scale = fin(c.fit_scale, 1.0).clamp(0.1, 4.0);
        c.close_loom_factor = fin(c.close_loom_factor, 1.6).clamp(0.0, 10.0);
        c.close_loom_pullback_scale = fin(c.close_loom_pullback_scale, 0.55).clamp(0.0, 5.0);
        c.separation_pullback_scale = fin(c.separation_pullback_scale, 0.15).clamp(0.0, 2.0);
        c.max_separation_pullback_m = fin(c.max_separation_pullback_m, 3.0).clamp(0.0, 50.0);
        let pmin = fin(c.min_pitch_rad, -1.15);
        let pmax = fin(c.max_pitch_rad, 0.85);
        let (lo, hi) = if pmin <= pmax { (pmin, pmax) } else { (pmax, pmin) };
        c.min_pitch_rad = lo.clamp(-1.5, 1.5);
        c.max_pitch_rad = hi.clamp(c.min_pitch_rad, 1.5);
        c.follow_halflife_s = fin(c.follow_halflife_s, 0.07).clamp(0.001, 2.0);
        c.look_halflife_s = fin(c.look_halflife_s, 0.09).clamp(0.001, 2.0);
        c.distance_halflife_s = fin(c.distance_halflife_s, 0.22).clamp(0.001, 3.0);
        c.wall_clearance_m = fin(c.wall_clearance_m, 0.22).clamp(0.0, 5.0);
        c.wall_pull_in_halflife_s = fin(c.wall_pull_in_halflife_s, 0.03).clamp(0.001, 2.0);
        c.fov_breathe_max_deg = fin(c.fov_breathe_max_deg, FOV_BREATHE_MAX_DEG).clamp(0.0, 30.0);
        c.fov_breathe_halflife_s = fin(c.fov_breathe_halflife_s, 0.22).clamp(0.001, 3.0);
        c.punch_position_scale = fin(c.punch_position_scale, 2.0).clamp(0.0, 20.0);
        c.punch_yaw_scale = fin(c.punch_yaw_scale, 1.0).clamp(0.0, 20.0);
        c.punch_pitch_scale = fin(c.punch_pitch_scale, 0.8).clamp(0.0, 20.0);
        c.punch_halflife_s = fin(c.punch_halflife_s, 0.08).clamp(0.001, 2.0);
        c.lock_teleport_snap_m = fin(c.lock_teleport_snap_m, 20.0).clamp(0.0, 1000.0);
        c
    }
}

/// Lock-on target description. Works for humanoids and giant / wide creatures with the same data fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LockOnTarget {
    /// World-space root/feet position of the target.
    pub position: Vec3,
    /// Total standing height in metres (top of head/horns/wings).
    pub height_m: f32,
    /// Horizontal half-extent/radius in metres (wing half-span for a wide boss).
    pub radius_m: f32,
}

impl Default for LockOnTarget {
    fn default() -> Self {
        Self::humanoid(Vec3::ZERO)
    }
}

impl LockOnTarget {
    pub fn new(position: Vec3, height_m: f32, radius_m: f32) -> Self {
        Self { position, height_m, radius_m }
    }

    /// Typical 1.85 m humanoid warrior.
    pub fn humanoid(position: Vec3) -> Self {
        Self { position, height_m: 1.85, radius_m: 0.45 }
    }

    /// Typical 4.0 m tall, 8.4 m wingspan giant boss preset.
    pub fn giant_boss(position: Vec3) -> Self {
        Self { position, height_m: 4.0, radius_m: 4.2 }
    }

    fn sanitized(self) -> Self {
        Self {
            position: finite_vec3(self.position),
            height_m: fin(self.height_m, 1.85).clamp(0.2, 100.0),
            radius_m: fin(self.radius_m, 0.45).clamp(0.05, 100.0),
        }
    }
}

/// Generic third-person action camera with free orbit and lock-on boss framing.
#[derive(Clone, Debug)]
pub struct SoulsCameraRig {
    pub config: SoulsCameraConfig,
    /// True after the most recent update used a lock-on target.
    pub locked_on: bool,
    /// Last camera yaw (radians, wrapped; yaw 0 looks toward -Z, positive toward +X).
    pub yaw: f32,
    /// Last camera pitch (radians; positive looks up).
    pub pitch: f32,
    /// Free-orbit target distance in metres (driven by `zoom_delta`).
    pub orbit_distance: f32,
    player_smooth: Spring3,
    boss_smooth: Spring3,
    look_smooth: Spring3,
    distance: Spring,
    punch_pos: Spring3,
    punch_rot: Spring3,
    fov_breathe: Spring,
    shake: CameraShake,
    base_camera: Camera,
    focus_point: Vec3,
    desired_distance: f32,
    current_distance: f32,
    initialized: bool,
}

impl Default for SoulsCameraRig {
    fn default() -> Self {
        Self::new()
    }
}

impl SoulsCameraRig {
    pub fn new() -> Self {
        let config = SoulsCameraConfig::default();
        let fov = config.fov_deg.to_radians();
        Self {
            config,
            locked_on: false,
            yaw: 0.0,
            pitch: -0.25,
            orbit_distance: config.free_distance,
            player_smooth: Spring3::default(),
            boss_smooth: Spring3::default(),
            look_smooth: Spring3::default(),
            distance: Spring::new(config.free_distance),
            punch_pos: Spring3::default(),
            punch_rot: Spring3::default(),
            fov_breathe: Spring::default(),
            shake: CameraShake::new(config.shake_seed),
            base_camera: Camera::new(Vec3::new(0.0, config.pivot_height_m, config.free_distance), Quat::IDENTITY, fov),
            focus_point: Vec3::ZERO,
            desired_distance: config.free_distance,
            current_distance: config.free_distance,
            initialized: false,
        }
    }

    pub fn with_config(config: SoulsCameraConfig) -> Self {
        let mut rig = Self::new();
        rig.config = config.sanitized();
        rig.shake = CameraShake::new(rig.config.shake_seed);
        rig.orbit_distance = rig.config.free_distance;
        rig.base_camera = Camera::new(
            Vec3::new(0.0, rig.config.pivot_height_m, rig.config.free_distance),
            Quat::IDENTITY,
            rig.config.fov_deg.to_radians(),
        );
        rig
    }

    /// Focus point the camera is framing (smoothed weighted look-at in lock-on, orbit pivot in free mode).
    pub fn focus_point(&self) -> Vec3 {
        self.focus_point
    }

    /// Collision-resolved camera distance currently in use, in metres.
    pub fn current_distance(&self) -> f32 {
        self.current_distance
    }

    /// Desired (pre-wall-clearance, post-framing) distance in metres.
    pub fn desired_distance(&self) -> f32 {
        self.desired_distance
    }

    /// Current FOV breathe offset in degrees (>= 0).
    pub fn fov_breathe_deg(&self) -> f32 {
        let cfg = self.config.sanitized();
        fin(self.fov_breathe.x, 0.0).clamp(0.0, cfg.fov_breathe_max_deg)
    }

    /// Current trauma in `0..1`.
    pub fn trauma(&self) -> f32 {
        fin(self.shake.trauma, 0.0).clamp(0.0, 1.0)
    }

    /// Current positional impact micro-punch offset in metres.
    pub fn punch_offset(&self) -> Vec3 {
        finite_vec3(self.punch_pos.x)
    }

    /// Add camera trauma (clamped to 0..1) for deterministic shake.
    pub fn add_trauma(&mut self, amount: f32) {
        self.shake.add_trauma(amount);
    }

    /// Directional impact micro-punch: `world_dir` is the world-space blow/impact direction, `strength` scales the
    /// positional and rotational kick. The offset is applied by [`Self::camera`] and decays critically to zero.
    pub fn trigger_punch(&mut self, world_dir: Vec3, strength: f32) {
        let cfg = self.config.sanitized();
        let strength = fin(strength, 0.0).clamp(0.0, 10.0);
        if strength <= 0.0 || !world_dir.is_finite() || !self.base_camera.rot.is_finite() {
            return;
        }
        let dir = world_dir.normalize_or_zero();
        if dir.length_squared() < 1e-8 {
            return;
        }
        let right = self.base_camera.rot * Vec3::X;
        let up = self.base_camera.rot * Vec3::Y;
        self.punch_pos.kick(dir * (strength * cfg.punch_position_scale));
        let yaw_kick = dir.dot(right) * strength * cfg.punch_yaw_scale;
        let pitch_kick = dir.dot(up) * strength * cfg.punch_pitch_scale;
        self.punch_rot.kick(Vec3::new(yaw_kick, pitch_kick, 0.0));
    }

    /// Widen the FOV by `widen_deg` degrees (clamped to `0..fov_breathe_max_deg`); it relaxes smoothly back to the
    /// base FOV. Repeated triggers take the larger active widen.
    pub fn trigger_fov_breathe(&mut self, widen_deg: f32) {
        let cfg = self.config.sanitized();
        let widen = fin(widen_deg, 0.0).clamp(0.0, cfg.fov_breathe_max_deg);
        if widen > self.fov_breathe.x {
            self.fov_breathe.x = widen;
            self.fov_breathe.v = 0.0;
        }
    }

    /// Convenience: map event weight `0..1` to a `+3..+6` degree FOV breathe (clamped by configuration).
    pub fn trigger_fov_breathe_weight(&mut self, weight: f32) {
        let cfg = self.config.sanitized();
        let w = fin(weight, 0.0).clamp(0.0, 1.0);
        let max_w = cfg.fov_breathe_max_deg.max(0.0);
        let lo = FOV_BREATHE_MIN_DEG.min(max_w);
        let hi = FOV_BREATHE_MAX_DEG.min(max_w);
        self.trigger_fov_breathe(lo + (hi - lo) * w);
    }

    fn clearance_along(
        &self,
        pivot: Vec3,
        dir: Vec3,
        desired_distance: f32,
        probe: Option<&StaticProbe>,
        clearance: f32,
    ) -> f32 {
        let desired = fin_nonneg(desired_distance);
        if desired <= 0.0 || !dir.is_finite() || !pivot.is_finite() {
            return 0.0;
        }
        let dir_n = dir.normalize_or_zero();
        if dir_n.length_squared() < 0.5 {
            return 0.0;
        }
        match probe {
            Some(p) if !p.is_empty() => match p.distance(pivot, dir_n, desired) {
                Some(hit) if hit.is_finite() => (hit - fin_nonneg(clearance)).clamp(0.0, desired),
                _ => desired,
            },
            _ => desired,
        }
    }

    fn lock_distance(cfg: &SoulsCameraConfig, target: LockOnTarget, player_to_boss_dist: f32) -> f32 {
        let vfov = cfg.fov_deg.to_radians().clamp(0.3, 2.5);
        let tan_half = (vfov * 0.5).tan().max(0.1);
        let aspect = cfg.aspect_ratio.clamp(0.5, 4.0);
        let height = fin(target.height_m, 1.85).clamp(0.2, 100.0);
        let radius = fin(target.radius_m, 0.45).clamp(0.05, 100.0);
        let dist = fin_nonneg(player_to_boss_dist);

        let needed_v = (height * 0.55 + 0.45) / tan_half;
        let needed_h = (radius * 1.15 + 0.55) / (tan_half * aspect);
        let fit = needed_v.max(needed_h) * cfg.fit_scale;
        let proximity = ((radius * cfg.close_loom_factor) - dist).max(0.0) * cfg.close_loom_pullback_scale;
        let separation = (dist * cfg.separation_pullback_scale).clamp(0.0, cfg.max_separation_pullback_m);
        (cfg.base_distance.max(fit) + proximity + separation).clamp(cfg.min_distance, cfg.max_distance)
    }

    /// Advance the camera rig by `dt` seconds.
    ///
    /// * `player_pos` — player root/feet world position.
    /// * `lock_target` — `Some` to lock onto a boss/creature, `None` for free orbit.
    /// * `look_delta` — mouse/stick look delta in radians (used only in free orbit).
    /// * `zoom_delta` — free-orbit distance change in metres.
    /// * `probe` — static geometry used to pull the camera in front of walls.
    pub fn update(
        &mut self,
        player_pos: Vec3,
        lock_target: Option<LockOnTarget>,
        look_delta: Vec2,
        zoom_delta: f32,
        probe: Option<&StaticProbe>,
        dt: f32,
    ) {
        let cfg = self.config.sanitized();
        let dt = fin(dt, 0.0).max(0.0).min(0.25);
        let player_pos = finite_vec3(player_pos);
        let target = lock_target.filter(|t| t.position.is_finite()).map(|t| t.sanitized());
        let was_locked = self.locked_on;
        let cold_start = !self.initialized;

        // Transient feel springs always settle in real time.
        self.punch_pos.update_h(Vec3::ZERO, cfg.punch_halflife_s, dt);
        self.punch_rot.update_h(Vec3::ZERO, cfg.punch_halflife_s, dt);
        self.fov_breathe.update_h(0.0, cfg.fov_breathe_halflife_s, dt);
        self.shake.update(dt);

        if let Some(target) = target {
            // ---------------- Lock-on boss framing ----------------
            if cold_start {
                self.player_smooth = Spring3 { x: player_pos, v: Vec3::ZERO };
                self.boss_smooth = Spring3 { x: target.position, v: Vec3::ZERO };
            } else {
                if !was_locked
                    || self.boss_smooth.x.distance(target.position) > cfg.lock_teleport_snap_m.max(0.01)
                {
                    self.boss_smooth = Spring3 { x: target.position, v: Vec3::ZERO };
                }
                self.player_smooth.update_h(player_pos, cfg.follow_halflife_s, dt);
                self.boss_smooth.update_h(target.position, cfg.follow_halflife_s, dt);
            }

            let player_root = self.player_smooth.x;
            let boss_root = self.boss_smooth.x;
            let pivot = player_root + Vec3::Y * cfg.pivot_height_m;
            let player_anchor = player_root + Vec3::Y * cfg.player_shoulder_height_m;
            let boss_chest = boss_root + Vec3::Y * (target.height_m * cfg.boss_height_bias);
            let look_desired = player_anchor.lerp(boss_chest, cfg.boss_look_weight);

            if cold_start {
                self.look_smooth = Spring3 { x: look_desired, v: Vec3::ZERO };
            } else {
                self.look_smooth.update_h(look_desired, cfg.look_halflife_s, dt);
            }

            let mut to_boss = Vec3::new(boss_root.x - player_root.x, 0.0, boss_root.z - player_root.z);
            let mut dist = to_boss.length();
            if !dist.is_finite() {
                to_boss = Vec3::NEG_Z;
                dist = 0.0;
            }
            let to_boss_dir = if dist > 1e-4 {
                to_boss / dist
            } else {
                let y = fin(self.yaw, 0.0);
                Vec3::new(y.sin(), 0.0, -y.cos())
            };
            let back = -to_boss_dir;

            let desired = Self::lock_distance(&cfg, target, dist);
            let allowed = self.clearance_along(pivot, back, desired, probe, cfg.wall_clearance_m);
            if cold_start {
                self.distance = Spring { x: allowed, v: 0.0 };
            } else {
                let blocked = allowed < desired - 1e-4;
                let target_distance = if blocked { allowed } else { desired };
                let halflife = if self.distance.x > allowed {
                    cfg.wall_pull_in_halflife_s
                } else {
                    cfg.distance_halflife_s
                };
                self.distance.update_h(target_distance, halflife, dt);
            }
            let actual = if allowed > 0.0 { self.distance.x.min(allowed) } else { 0.0 }.max(0.0);
            let eye = pivot + back * actual;
            let to_look = self.look_smooth.x - eye;
            let dir = if to_look.is_finite() && to_look.length_squared() > 1e-8 {
                to_look.normalize()
            } else {
                let last = self.base_camera.rot * Vec3::NEG_Z;
                if last.is_finite() && last.length_squared() > 1e-8 {
                    last.normalize()
                } else {
                    Vec3::NEG_Z
                }
            };
            let (yaw, pitch) = yaw_pitch_from_dir(dir);
            let rot = camera_rot(yaw, pitch, 0.0);

            self.yaw = yaw;
            self.pitch = pitch;
            self.locked_on = true;
            self.desired_distance = desired;
            self.current_distance = actual;
            self.focus_point = self.look_smooth.x;
            self.base_camera = Camera::new(eye, rot, cfg.fov_deg.to_radians());
        } else {
            // ---------------- Free orbit ----------------
            if was_locked {
                // Keep the view direction continuous when releasing lock.
                let f = self.base_camera.rot * Vec3::NEG_Z;
                if f.is_finite() && f.length_squared() > 1e-8 {
                    let f = f.normalize();
                    let (yaw, pitch) = yaw_pitch_from_dir(f);
                    self.yaw = yaw;
                    self.pitch = pitch.clamp(cfg.min_pitch_rad, cfg.max_pitch_rad);
                }
                self.orbit_distance = self.current_distance.clamp(cfg.min_distance, cfg.max_distance);
            }

            let dyaw = fin(look_delta.x, 0.0);
            let dpitch = fin(look_delta.y, 0.0);
            self.yaw = wrap_pi(fin(self.yaw, 0.0) + dyaw);
            self.pitch = (fin(self.pitch, -0.25) + dpitch).clamp(cfg.min_pitch_rad, cfg.max_pitch_rad);
            let dz = fin(zoom_delta, 0.0);
            self.orbit_distance = (fin(self.orbit_distance, cfg.free_distance) + dz)
                .clamp(cfg.min_distance, cfg.max_distance);

            if cold_start {
                self.player_smooth = Spring3 { x: player_pos, v: Vec3::ZERO };
            } else {
                self.player_smooth.update_h(player_pos, cfg.follow_halflife_s, dt);
            }
            let pivot = self.player_smooth.x + Vec3::Y * cfg.pivot_height_m;
            let rot = camera_rot(self.yaw, self.pitch, 0.0);
            let forward = rot * Vec3::NEG_Z;
            let back = if forward.is_finite() && forward.length_squared() > 1e-8 {
                -forward.normalize()
            } else {
                Vec3::Z
            };

            let desired = self.orbit_distance.clamp(cfg.min_distance, cfg.max_distance);
            let allowed = self.clearance_along(pivot, back, desired, probe, cfg.wall_clearance_m);
            if cold_start {
                self.distance = Spring { x: allowed, v: 0.0 };
            } else {
                let blocked = allowed < desired - 1e-4;
                let target_distance = if blocked { allowed } else { desired };
                let halflife = if self.distance.x > allowed {
                    cfg.wall_pull_in_halflife_s
                } else {
                    cfg.distance_halflife_s
                };
                self.distance.update_h(target_distance, halflife, dt);
            }
            let actual = if allowed > 0.0 { self.distance.x.min(allowed) } else { 0.0 }.max(0.0);
            let eye = pivot + back * actual;

            self.locked_on = false;
            self.desired_distance = desired;
            self.current_distance = actual;
            self.focus_point = pivot;
            self.look_smooth = Spring3 { x: pivot, v: Vec3::ZERO };
            self.base_camera = Camera::new(eye, rot, cfg.fov_deg.to_radians());
        }

        self.initialized = true;
    }

    /// Convenience wrapper for free orbit.
    pub fn update_free(
        &mut self,
        player_pos: Vec3,
        look_delta: Vec2,
        zoom_delta: f32,
        probe: Option<&StaticProbe>,
        dt: f32,
    ) {
        self.update(player_pos, None, look_delta, zoom_delta, probe, dt);
    }

    /// Convenience wrapper for lock-on framing.
    pub fn update_lock_on(
        &mut self,
        player_pos: Vec3,
        target: LockOnTarget,
        probe: Option<&StaticProbe>,
        dt: f32,
    ) {
        self.update(player_pos, Some(target), Vec2::ZERO, 0.0, probe, dt);
    }

    /// Resolved camera including directional impact micro-punch, FOV breathe and deterministic trauma shake.
    pub fn camera(&self) -> Camera {
        let cfg = self.config.sanitized();
        let mut cam = self.base_camera;
        if !cam.pos.is_finite() || !cam.rot.is_finite() {
            cam = Camera::new(Vec3::new(0.0, cfg.pivot_height_m, cfg.free_distance), Quat::IDENTITY, cfg.fov_deg.to_radians());
        }
        let pos_off = finite_vec3(self.punch_pos.x);
        let rot_off = finite_vec3(self.punch_rot.x);
        cam.pos += pos_off;
        if rot_off != Vec3::ZERO {
            let rot = cam.rot
                * Quat::from_rotation_y(rot_off.x)
                * Quat::from_rotation_x(rot_off.y)
                * Quat::from_rotation_z(rot_off.z);
            if rot.is_finite() {
                cam.rot = rot.normalize();
            }
        }
        let breathe = fin(self.fov_breathe.x, 0.0).clamp(0.0, cfg.fov_breathe_max_deg);
        cam.fov_y = (cfg.fov_deg + breathe).clamp(1.0, 179.0).to_radians();
        let out = self.shake.apply(cam);
        if !out.pos.is_finite() || !out.rot.is_finite() || !out.fov_y.is_finite() {
            return Camera::new(
                Vec3::new(0.0, cfg.pivot_height_m, cfg.free_distance),
                Quat::IDENTITY,
                cfg.fov_deg.to_radians(),
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_core::Obb;

    fn deg(rad: f32) -> f32 {
        rad.to_degrees()
    }

    #[test]
    fn lock_framing_scales_for_warrior_and_giant_boss() {
        let distances = [2.5f32, 6.0, 15.0];
        for &d in &distances {
            let player = Vec3::ZERO;
            let boss_pos = Vec3::new(0.0, 0.0, -d);
            let mut human = SoulsCameraRig::new();
            let mut boss_rig = SoulsCameraRig::new();
            for _ in 0..120 {
                human.update_lock_on(player, LockOnTarget::humanoid(boss_pos), None, 1.0 / 60.0);
                boss_rig.update_lock_on(player, LockOnTarget::giant_boss(boss_pos), None, 1.0 / 60.0);
            }
            let hc = human.camera();
            let dc = boss_rig.camera();
            assert!(hc.pos.is_finite() && hc.rot.is_finite() && hc.fov_y.is_finite());
            assert!(dc.pos.is_finite() && dc.rot.is_finite() && dc.fov_y.is_finite());
            assert!(boss_rig.current_distance() > human.current_distance(), "d={d}: giant boss must pull back further");
            // Camera sits behind the player, opposite the boss, looking toward the target.
            assert!(hc.pos.z > 0.0 && dc.pos.z > 0.0, "d={d}");
            assert!(hc.forward().z < -0.5 && dc.forward().z < -0.5, "d={d}");
            assert!(dc.pos.y > 0.5 && dc.pos.y < 3.5, "d={d}: camera height {}", dc.pos.y);
            // Pitch stays subtle (never pointing at the sky or straight down).
            assert!(deg(dc.forward().y.asin().clamp(-1.0, 1.0)).abs() < 25.0);
            assert!(deg(hc.forward().y.asin().clamp(-1.0, 1.0)).abs() < 25.0);
        }
        // A giant boss looming at 2.5 m pulls the camera back more than at 15 m.
        let mut near = SoulsCameraRig::new();
        let mut far = SoulsCameraRig::new();
        for _ in 0..180 {
            near.update_lock_on(Vec3::ZERO, LockOnTarget::giant_boss(Vec3::new(0.0, 0.0, -2.5)), None, 1.0 / 60.0);
            far.update_lock_on(Vec3::ZERO, LockOnTarget::giant_boss(Vec3::new(0.0, 0.0, -15.0)), None, 1.0 / 60.0);
        }
        assert!(
            near.current_distance() > far.current_distance() + 0.2,
            "looming giant boss should widen framing: near {} vs far {}",
            near.current_distance(),
            far.current_distance()
        );
    }

    #[test]
    fn wall_probe_prevents_clipping_and_pulls_back_in_smoothly() {
        let wall_face_z = 2.8f32;
        let wall = Obb::axis_aligned(Vec3::new(0.0, 2.0, 3.0), Vec3::new(4.0, 4.0, 0.2));
        let probe = StaticProbe::from_geometry(vec![wall], None);
        let mut rig = SoulsCameraRig::new();
        rig.config.base_distance = 5.0;
        for _ in 0..180 {
            rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), Some(&probe), 1.0 / 60.0);
            let c = rig.camera();
            assert!(c.pos.z <= wall_face_z - rig.config.wall_clearance_m + 1e-3, "clipped wall at {}", c.pos.z);
            assert!(!(c.pos.x.abs() < 4.0 && c.pos.z > 2.8 && c.pos.y < 6.0), "camera inside wall");
        }
        // Remove wall: distance smoothly relaxes back out (not an instant snap).
        let mut before = rig.current_distance();
        for tick in 0..30 {
            rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
            let now = rig.current_distance();
            if tick == 0 {
                assert!(now > before && now < rig.desired_distance() - 1e-3, "relax should be gradual: {before} -> {now}");
            }
            assert!(now >= before - 1e-5);
            before = now;
        }
        for _ in 0..600 {
            rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
        }
        assert!((rig.current_distance() - rig.desired_distance()).abs() < 0.05);
    }

    #[test]
    fn punch_is_directional_deterministic_and_decays() {
        let mut rig = SoulsCameraRig::new();
        let mut twin = SoulsCameraRig::new();
        for _ in 0..120 {
            rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
            twin.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
        }
        let before = rig.camera();
        rig.trigger_punch(Vec3::X, 1.0);
        twin.trigger_punch(Vec3::X, 1.0);
        rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
        twin.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
        let punched = rig.camera();
        let offset = punched.pos - before.pos;
        assert!(offset.dot(Vec3::X) > 1e-4, "punch should move camera along impact dir: {offset:?}");
        assert!(offset.length() < 0.25, "micro-punch should stay subtle: {}", offset.length());
        assert_eq!(
            punched.pos.to_array().map(f32::to_bits),
            twin.camera().pos.to_array().map(f32::to_bits),
            "same seed/inputs must be bit-identical"
        );
        for _ in 0..240 {
            rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
        }
        assert!(rig.punch_offset().length() < 1e-4, "punch must decay to zero");
        // Hostile values ignored.
        rig.trigger_punch(Vec3::splat(f32::NAN), f32::INFINITY);
        assert!(rig.camera().pos.is_finite());
    }

    #[test]
    fn fov_breathe_widens_three_to_six_degrees_and_relaxes() {
        let mut rig = SoulsCameraRig::new();
        for _ in 0..60 {
            rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
        }
        let base = deg(rig.camera().fov_y);
        assert!((base - 60.0).abs() < 1e-3);
        rig.trigger_fov_breathe_weight(0.5);
        let boost = deg(rig.camera().fov_y) - base;
        assert!(boost >= 3.0 - 1e-3 && boost <= 6.0 + 1e-3, "boost {boost}");
        // Clamp extremes.
        rig.trigger_fov_breathe(100.0);
        assert!(deg(rig.camera().fov_y) - base <= 6.0 + 1e-3);
        rig.trigger_fov_breathe(-5.0);
        assert!(deg(rig.camera().fov_y) - base <= 6.0 + 1e-3);
        // Relaxes smoothly back to base.
        let mut last = deg(rig.camera().fov_y) - base;
        for _ in 0..180 {
            rig.update_lock_on(Vec3::ZERO, LockOnTarget::humanoid(Vec3::new(0.0, 0.0, -6.0)), None, 1.0 / 60.0);
            let cur = deg(rig.camera().fov_y) - base;
            assert!(cur <= last + 1e-4, "fov bounce {last} -> {cur}");
            last = cur;
        }
        assert!(last.abs() < 0.05, "fov should relax back: {last}");
    }

    #[test]
    fn rolling_around_boss_is_continuous_and_frames_both() {
        let mut rig = SoulsCameraRig::new();
        let boss = Vec3::new(0.0, 0.0, 0.0);
        let target = LockOnTarget::humanoid(boss);
        let radius = 3.0f32;
        let omega = 1.4f32;
        let dt = 1.0 / 60.0;
        let mut prev_cam: Option<Camera> = None;
        let mut max_pos_step = 0.0f32;
        let mut max_rot_step = 0.0f32;
        for tick in 0..720 {
            let t = tick as f32 * dt;
            let angle = omega * t;
            let player = Vec3::new(radius * angle.sin(), 0.0, radius * angle.cos());
            rig.update_lock_on(player, target, None, dt);
            let c = rig.camera();
            assert!(c.pos.is_finite() && c.rot.is_finite());
            let to_focus = rig.focus_point() - c.pos;
            if to_focus.length() > 0.1 {
                assert!(c.forward().dot(to_focus.normalize()) > 0.99, "lock-on must keep look target centered");
            }
            if let Some(prev) = prev_cam {
                let pos_step = c.pos.distance(prev.pos);
                let rot_step = c.rot.angle_between(prev.rot);
                max_pos_step = max_pos_step.max(pos_step);
                max_rot_step = max_rot_step.max(rot_step);
                assert!(pos_step < 0.40, "camera position snapped: {pos_step} m at tick {tick}");
                assert!(rot_step < 0.10, "camera rotation snapped: {rot_step} rad at tick {tick}");
            }
            prev_cam = Some(c);
        }
        assert!(max_pos_step > 1e-3 && max_rot_step > 1e-3, "camera should actually orbit");
    }
}
