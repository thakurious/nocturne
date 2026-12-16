//! Grounded physical presence for first/third-person games.
//!
//! Four small, deterministic systems that make a body feel like it occupies the world:
//! - [`WeaponObstructionSolver`]: retracts and cants a held weapon when a wall is closer than the barrel.
//! - [`LeanController`]: clamps a tactical lean/peek against lateral geometry so the head never enters walls.
//! - [`BodyPresenceRig`]: critically damped inertia (turn sway, strafe roll, figure-8 stride bob, landing
//!   compression, recoil kick + recovery and a subtle breathing cycle).
//! - [`FootIkSolver`]: dual vertical foot rays against ground geometry for stair/step/slope grounding.

use crate::spring::Spring;
use glam::{Quat, Vec2, Vec3};
use nocturne_core::Ray;
use nocturne_physics::{PhysicsWorld, QueryFilter};
use std::f32::consts::{E, TAU};

fn finite_vec(v: Vec3) -> Vec3 {
    if v.is_finite() {
        v
    } else {
        Vec3::ZERO
    }
}

fn finite_f32(x: f32, fallback: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        fallback
    }
}

fn safe_normalize(v: Vec3, fallback: Vec3) -> Vec3 {
    if v.is_finite() && v.length_squared() > 1e-12 {
        v.normalize()
    } else {
        fallback
    }
}

// ---------------------------------------------------------------------------------------------------
// Weapon obstruction

/// Tuning for [`WeaponObstructionSolver`]. Distances are metres, angles radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponObstructionConfig {
    /// Full barrel length from the shoulder/pivot to the muzzle.
    pub barrel_length_m: f32,
    /// Radius of the clearance envelope around the barrel.
    pub clearance_radius_m: f32,
    /// Extra fanned cone rays around the centre ray (the lateral ring always has four rays).
    pub cone_rays: u32,
    /// Half angle of the clearance cone around the barrel axis.
    pub cone_angle_rad: f32,
    /// Upper bound for retraction. The solver still allows retracting the full barrel length so a muzzle
    /// can never pass through geometry.
    pub max_pullback_m: f32,
    /// Maximum upward cant when pressed against a wall.
    pub max_cant_pitch_rad: f32,
    /// Maximum sideways cant when pressed against a wall edge/corner.
    pub max_cant_yaw_rad: f32,
    /// Pullback above which `obstructed` is reported.
    pub obstructed_threshold_m: f32,
    /// Spring angular frequency for pullback recovery (rad/s).
    pub pullback_omega: f32,
    /// Spring damping ratio for pullback (1 = critical).
    pub pullback_zeta: f32,
    /// Spring angular frequency for canting (rad/s).
    pub cant_omega: f32,
    /// Spring damping ratio for canting (1 = critical).
    pub cant_zeta: f32,
}

impl Default for WeaponObstructionConfig {
    fn default() -> Self {
        Self {
            barrel_length_m: 0.85,
            clearance_radius_m: 0.035,
            cone_rays: 4,
            cone_angle_rad: 0.08,
            max_pullback_m: 1.2,
            max_cant_pitch_rad: 0.55,
            max_cant_yaw_rad: 0.35,
            obstructed_threshold_m: 0.012,
            pullback_omega: 26.0,
            pullback_zeta: 1.0,
            cant_omega: 18.0,
            cant_zeta: 1.0,
        }
    }
}

/// Result of one [`WeaponObstructionSolver`] update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeaponObstructionState {
    pub pullback_m: f32,
    pub cant_pitch_rad: f32,
    pub cant_yaw_rad: f32,
    pub obstructed: bool,
    pub hit_distance_m: Option<f32>,
    pub hit_normal: Vec3,
}

/// Keeps a held weapon from clipping into static world geometry.
///
/// Each update casts a centre ray, a four-ray ring at `clearance_radius_m` and optional fanned cone rays
/// from the shoulder/pivot along the barrel. The nearest hit produces the required pullback, which is
/// smoothed with a critically damped [`Spring`] while a hard floor guarantees the muzzle never enters the wall.
/// The hit normal drives an upward pitch cant and a sideways yaw cant away from the obstruction.
#[derive(Clone, Debug)]
pub struct WeaponObstructionSolver {
    pub config: WeaponObstructionConfig,
    pub pullback_m: f32,
    pub cant_pitch_rad: f32,
    pub cant_yaw_rad: f32,
    pub obstructed: bool,
    pub hit_distance_m: Option<f32>,
    pub hit_normal: Vec3,
    pullback_spring: Spring,
    pitch_spring: Spring,
    yaw_spring: Spring,
}

impl Default for WeaponObstructionSolver {
    fn default() -> Self {
        Self::new(WeaponObstructionConfig::default())
    }
}

impl WeaponObstructionSolver {
    pub fn new(config: WeaponObstructionConfig) -> Self {
        let c = Self::sanitize_config(config);
        Self {
            config: c,
            pullback_m: 0.0,
            cant_pitch_rad: 0.0,
            cant_yaw_rad: 0.0,
            obstructed: false,
            hit_distance_m: None,
            hit_normal: Vec3::Y,
            pullback_spring: Spring::default(),
            pitch_spring: Spring::default(),
            yaw_spring: Spring::default(),
        }
    }

    fn sanitize_config(mut c: WeaponObstructionConfig) -> WeaponObstructionConfig {
        c.barrel_length_m = finite_f32(c.barrel_length_m, 0.85).clamp(0.05, 5.0);
        c.clearance_radius_m = finite_f32(c.clearance_radius_m, 0.035).clamp(0.0, 0.5);
        c.cone_rays = c.cone_rays.min(16);
        c.cone_angle_rad = finite_f32(c.cone_angle_rad, 0.08).clamp(0.0, 0.6);
        c.max_pullback_m = finite_f32(c.max_pullback_m, 1.2).clamp(0.0, 5.0);
        c.max_cant_pitch_rad = finite_f32(c.max_cant_pitch_rad, 0.55).clamp(0.0, 1.5);
        c.max_cant_yaw_rad = finite_f32(c.max_cant_yaw_rad, 0.35).clamp(0.0, 1.5);
        c.obstructed_threshold_m = finite_f32(c.obstructed_threshold_m, 0.012).clamp(0.0, 1.0);
        c.pullback_omega = finite_f32(c.pullback_omega, 26.0).clamp(1.0, 120.0);
        c.pullback_zeta = finite_f32(c.pullback_zeta, 1.0).clamp(0.1, 3.0);
        c.cant_omega = finite_f32(c.cant_omega, 18.0).clamp(1.0, 120.0);
        c.cant_zeta = finite_f32(c.cant_zeta, 1.0).clamp(0.1, 3.0);
        c
    }

    /// Clear all dynamic state (for example after teleporting or switching weapons).
    pub fn reset(&mut self) {
        self.pullback_m = 0.0;
        self.cant_pitch_rad = 0.0;
        self.cant_yaw_rad = 0.0;
        self.obstructed = false;
        self.hit_distance_m = None;
        self.hit_normal = Vec3::Y;
        self.pullback_spring = Spring::default();
        self.pitch_spring = Spring::default();
        self.yaw_spring = Spring::default();
    }

    /// Current distance from pivot to the muzzle after pullback.
    pub fn effective_barrel_length_m(&self) -> f32 {
        (self.config.barrel_length_m - self.pullback_m).max(0.0)
    }

    /// Probe the world and update public state. `up` is the character's world up hint.
    pub fn update(&mut self, world: &PhysicsWorld, pivot: Vec3, dir: Vec3, up: Vec3, dt: f32) -> WeaponObstructionState {
        let cfg = self.config;
        let pivot = finite_vec(pivot);
        let forward = safe_normalize(dir, Vec3::NEG_Z);
        let up_hint = safe_normalize(up, Vec3::Y);
        let right = safe_normalize(forward.cross(up_hint), Vec3::X);
        let up_ortho = safe_normalize(right.cross(forward), Vec3::Y);
        let length = cfg.barrel_length_m.max(0.05);

        let mut nearest_t: Option<f32> = None;
        let mut nearest_n = Vec3::Y;
        let filter = QueryFilter::statics_only();

        let mut probe = |origin: Vec3, ray_dir: Vec3, max_t: f32| {
            if let Some(hit) = world.raycast(Ray::new(origin, ray_dir), max_t, filter) {
                if hit.t.is_finite() && hit.t >= 0.0 {
                    // Axial distance along the barrel axis drives the retraction, even for fanned cone rays.
                    let axial = (hit.point - pivot).dot(forward).clamp(0.0, length);
                    if nearest_t.map_or(true, |t| axial < t) {
                        nearest_t = Some(axial);
                        nearest_n = safe_normalize(hit.normal, -ray_dir);
                    }
                }
            }
        };

        probe(pivot, forward, length);

        let ring = 4u32.max(cfg.cone_rays.min(12));
        let r = cfg.clearance_radius_m;
        let tangent = if cfg.cone_angle_rad > 1e-4 { cfg.cone_angle_rad.tan() } else { 0.0 };
        for i in 0..ring {
            let a = TAU * i as f32 / ring as f32;
            let ring_dir = (right * a.cos() + up_ortho * a.sin()).normalize_or_zero();
            if r > 0.0 {
                // Parallel ring approximates a capsule/cylinder clearance envelope around the barrel.
                probe(pivot + ring_dir * r, forward, length);
            }
            if tangent > 0.0 {
                // Fanned cone rays catch corners and doorway jambs just outside the muzzle path.
                let fan_dir = (forward + ring_dir * tangent).normalize_or_zero();
                probe(pivot, fan_dir, length / fan_dir.dot(forward).max(0.2));
            }
        }

        let hit_within = nearest_t;
        let required = match hit_within {
            Some(t) => (length - t).clamp(0.0, length),
            None => 0.0,
        };

        // Critically damped retraction, with a hard no-penetration floor at the required distance.
        self.pullback_spring.update(required, cfg.pullback_omega, cfg.pullback_zeta, dt.max(0.0));
        let max_pull = length.max(cfg.max_pullback_m.min(length));
        let pullback = self.pullback_spring.x.clamp(required, max_pull).clamp(0.0, length);
        self.pullback_m = pullback;
        self.hit_distance_m = hit_within;
        self.hit_normal = nearest_n;

        let urgency = (required / (length * 0.55).max(1e-4)).clamp(0.0, 1.0);
        let (pitch_goal, yaw_goal) = if urgency > 0.0 {
            let n_up = nearest_n.dot(up_ortho);
            let n_right = nearest_n.dot(right);
            let pitch = urgency * cfg.max_cant_pitch_rad * (0.78 + 0.22 * (1.0 - n_up.abs()));
            let side = (n_right * 1.35 + 0.18).clamp(-1.0, 1.0);
            let yaw = urgency * cfg.max_cant_yaw_rad * side;
            (pitch.clamp(0.0, cfg.max_cant_pitch_rad), yaw.clamp(-cfg.max_cant_yaw_rad, cfg.max_cant_yaw_rad))
        } else {
            (0.0, 0.0)
        };
        self.pitch_spring.update(pitch_goal, cfg.cant_omega, cfg.cant_zeta, dt.max(0.0));
        self.yaw_spring.update(yaw_goal, cfg.cant_omega, cfg.cant_zeta, dt.max(0.0));
        self.cant_pitch_rad = self.pitch_spring.x.clamp(0.0, cfg.max_cant_pitch_rad);
        self.cant_yaw_rad = self.yaw_spring.x.clamp(-cfg.max_cant_yaw_rad, cfg.max_cant_yaw_rad);
        self.obstructed = required > 1e-4 || pullback > cfg.obstructed_threshold_m;

        WeaponObstructionState {
            pullback_m: self.pullback_m,
            cant_pitch_rad: self.cant_pitch_rad,
            cant_yaw_rad: self.cant_yaw_rad,
            obstructed: self.obstructed,
            hit_distance_m: self.hit_distance_m,
            hit_normal: self.hit_normal,
        }
    }
}

// ---------------------------------------------------------------------------------------------------
// Tactical lean

/// Tuning for [`LeanController`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeanConfig {
    /// Maximum lateral head offset at full lean (`target_lean = ±1`).
    pub max_offset_m: f32,
    /// Maximum camera roll at full lean.
    pub max_roll_rad: f32,
    /// Chest probe height above the base point.
    pub chest_height_m: f32,
    /// Head probe height above the base point.
    pub head_height_m: f32,
    /// Sphere/ray clearance kept between the head and walls.
    pub clearance_radius_m: f32,
    /// Extra safety margin subtracted from probe distances.
    pub probe_margin_m: f32,
    /// Lean spring angular frequency (rad/s).
    pub omega: f32,
    /// Lean spring damping ratio.
    pub zeta: f32,
}

impl Default for LeanConfig {
    fn default() -> Self {
        Self {
            max_offset_m: 0.38,
            max_roll_rad: 0.24,
            chest_height_m: 1.15,
            head_height_m: 1.58,
            clearance_radius_m: 0.12,
            probe_margin_m: 0.02,
            omega: 24.0,
            zeta: 1.0,
        }
    }
}

/// Clamps left/right tactical leaning against lateral world geometry.
#[derive(Clone, Debug)]
pub struct LeanController {
    pub config: LeanConfig,
    /// Requested lean in `-1..=1` (negative left, positive right).
    pub target_lean: f32,
    /// Smoothed, wall-clamped lean actually applied.
    pub effective_lean: f32,
    /// World-space lateral offset of the head/eye.
    pub offset: Vec3,
    /// Camera roll matching the lean.
    pub roll_rad: f32,
    spring: Spring,
}

impl Default for LeanController {
    fn default() -> Self {
        Self::new(LeanConfig::default())
    }
}

impl LeanController {
    pub fn new(config: LeanConfig) -> Self {
        let mut c = config;
        c.max_offset_m = finite_f32(c.max_offset_m, 0.38).clamp(0.0, 2.0);
        c.max_roll_rad = finite_f32(c.max_roll_rad, 0.24).clamp(0.0, 1.2);
        c.chest_height_m = finite_f32(c.chest_height_m, 1.15).clamp(0.0, 3.0);
        c.head_height_m = finite_f32(c.head_height_m, 1.58).clamp(0.0, 3.5);
        c.clearance_radius_m = finite_f32(c.clearance_radius_m, 0.12).clamp(0.0, 1.0);
        c.probe_margin_m = finite_f32(c.probe_margin_m, 0.02).clamp(0.0, 0.5);
        c.omega = finite_f32(c.omega, 24.0).clamp(1.0, 120.0);
        c.zeta = finite_f32(c.zeta, 1.0).clamp(0.1, 3.0);
        Self {
            config: c,
            target_lean: 0.0,
            effective_lean: 0.0,
            offset: Vec3::ZERO,
            roll_rad: 0.0,
            spring: Spring::default(),
        }
    }

    pub fn set_target(&mut self, lean: f32) {
        self.target_lean = finite_f32(lean, 0.0).clamp(-1.0, 1.0);
    }

    pub fn reset(&mut self) {
        self.effective_lean = 0.0;
        self.offset = Vec3::ZERO;
        self.roll_rad = 0.0;
        self.spring = Spring::default();
    }

    fn lateral_clearance(world: &PhysicsWorld, base: Vec3, right: Vec3, side: f32, cfg: LeanConfig, max_dist: f32) -> f32 {
        if max_dist <= 0.0 {
            return 0.0;
        }
        let dir = right * side;
        let filter = QueryFilter::statics_only();
        let mut limit = max_dist;
        let origins = [base + Vec3::Y * cfg.chest_height_m, base + Vec3::Y * cfg.head_height_m];
        for origin in origins {
            if let Some(hit) = world.raycast(Ray::new(origin, dir), max_dist + cfg.clearance_radius_m, filter) {
                if hit.t.is_finite() {
                    let allowed = (hit.t - cfg.clearance_radius_m - cfg.probe_margin_m).max(0.0);
                    limit = limit.min(allowed);
                }
            }
            if cfg.clearance_radius_m > 0.0 {
                if let Some(hit) = world.sphere_cast(origin, cfg.clearance_radius_m, dir, max_dist, filter) {
                    if hit.t.is_finite() {
                        let allowed = (hit.t - cfg.probe_margin_m).max(0.0);
                        limit = limit.min(allowed);
                    }
                }
            }
        }
        limit.clamp(0.0, max_dist)
    }

    /// Probe chest and head laterally and update `effective_lean`, `offset` and `roll_rad`.
    /// `base_pos` is the character's foot/root position; chest and head heights are added internally.
    pub fn update(&mut self, world: &PhysicsWorld, base_pos: Vec3, right: Vec3, up: Vec3, dt: f32) {
        let base = finite_vec(base_pos);
        let right_n = safe_normalize(right, Vec3::X);
        let _ = safe_normalize(up, Vec3::Y);
        let cfg = self.config;
        let max_dist = cfg.max_offset_m;
        let target = self.target_lean.clamp(-1.0, 1.0);

        // Probe the maximum full offset in both directions once; this handles sign changes cleanly.
        let limit_pos = Self::lateral_clearance(world, base, right_n, 1.0, cfg, max_dist);
        let limit_neg = Self::lateral_clearance(world, base, right_n, -1.0, cfg, max_dist);
        let max_pos_lean = if max_dist > 1e-5 { (limit_pos / max_dist).clamp(0.0, 1.0) } else { 0.0 };
        let max_neg_lean = if max_dist > 1e-5 { (limit_neg / max_dist).clamp(0.0, 1.0) } else { 0.0 };

        let goal = if target >= 0.0 {
            target.min(max_pos_lean)
        } else {
            target.max(-max_neg_lean)
        };

        self.spring.update(goal, cfg.omega, cfg.zeta, dt.max(0.0));
        let eff = if self.spring.x >= 0.0 {
            self.spring.x.min(max_pos_lean)
        } else {
            self.spring.x.max(-max_neg_lean)
        };
        self.effective_lean = eff.clamp(-1.0, 1.0);
        self.offset = right_n * (self.effective_lean * max_dist);
        self.roll_rad = self.effective_lean * cfg.max_roll_rad;
    }
}

// ---------------------------------------------------------------------------------------------------
// Body presence rig

/// Tuning for [`BodyPresenceRig`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyPresenceConfig {
    /// Stride length used to derive step phase from horizontal speed.
    pub stride_length_m: f32,
    /// Figure-8 bob amplitude at full walk speed.
    pub bob_amplitude_m: f32,
    /// Lateral sway per rad/s of turning (metres per rad/s).
    pub turn_sway_scale_m: f32,
    /// Clamp for turn sway (metres).
    pub max_turn_sway_m: f32,
    /// Roll per m/s of lateral velocity (radians per m/s).
    pub strafe_roll_scale: f32,
    /// Clamp for strafe roll (radians).
    pub max_strafe_roll_rad: f32,
    /// Eye drop per m/s of landing impact speed.
    pub land_dip_per_mps: f32,
    /// Clamp for landing compression (metres, positive magnitude).
    pub max_land_dip_m: f32,
    /// Scale applied to `add_recoil` kick_back (metres per metre).
    pub recoil_back_scale: f32,
    /// Scale applied to `add_recoil` pitch/yaw kicks.
    pub recoil_rot_scale: f32,
    /// Breathing rate in Hz.
    pub breathing_rate_hz: f32,
    /// Breathing vertical eye/weapon travel in metres.
    pub breathing_amplitude_m: f32,
    /// Breathing rotation amplitude in radians.
    pub breathing_rot_rad: f32,
    /// Critically damped spring angular frequency (rad/s).
    pub omega: f32,
    /// Spring damping ratio (1 = critical).
    pub zeta: f32,
}

impl Default for BodyPresenceConfig {
    fn default() -> Self {
        Self {
            stride_length_m: 1.5,
            bob_amplitude_m: 0.024,
            turn_sway_scale_m: 0.014,
            max_turn_sway_m: 0.065,
            strafe_roll_scale: 0.030,
            max_strafe_roll_rad: 0.13,
            land_dip_per_mps: 0.055,
            max_land_dip_m: 0.16,
            recoil_back_scale: 0.45,
            recoil_rot_scale: 0.65,
            breathing_rate_hz: 0.23,
            breathing_amplitude_m: 0.0035,
            breathing_rot_rad: 0.004,
            omega: 18.0,
            zeta: 1.0,
        }
    }
}

/// Composed physical presence offsets for the camera/eye and the held weapon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresencePose {
    pub eye_offset: Vec3,
    pub eye_rot: Quat,
    pub weapon_offset: Vec3,
    pub weapon_rot: Quat,
    pub weapon_obstructed: bool,
}

impl Default for PresencePose {
    fn default() -> Self {
        Self {
            eye_offset: Vec3::ZERO,
            eye_rot: Quat::IDENTITY,
            weapon_offset: Vec3::ZERO,
            weapon_rot: Quat::IDENTITY,
            weapon_obstructed: false,
        }
    }
}

/// Spring-driven body inertia: turn sway, strafe roll, stride bob, landing compression, recoil and breathing.
#[derive(Clone, Debug)]
pub struct BodyPresenceRig {
    pub config: BodyPresenceConfig,
    /// Current lateral/pitch turn-lag sway in metres (x = lateral, y = vertical).
    pub turn_sway: Vec2,
    /// Current strafe roll in radians.
    pub strafe_roll: f32,
    /// Current landing compression offset (negative metres, 0 when grounded neutral).
    pub landing_dip_m: f32,
    /// Current weapon recoil pull-back (positive metres toward the camera).
    pub recoil_back_m: f32,
    /// Current weapon recoil pitch (radians).
    pub recoil_pitch_rad: f32,
    /// Current weapon recoil yaw (radians).
    pub recoil_yaw_rad: f32,
    /// Whether the held weapon is obstructed (copied into [`PresencePose::weapon_obstructed`]).
    pub weapon_obstructed: bool,
    /// Stride cycle phase in radians.
    pub stride_phase: f32,
    /// Breathing cycle phase in radians.
    pub breath_phase: f32,
    bob_weight: f32,
    turn_x: Spring,
    turn_y: Spring,
    strafe: Spring,
    land: Spring,
    recoil_back: Spring,
    recoil_pitch: Spring,
    recoil_yaw: Spring,
    bob: Spring,
}

impl Default for BodyPresenceRig {
    fn default() -> Self {
        Self::new(BodyPresenceConfig::default())
    }
}

impl BodyPresenceRig {
    pub fn new(config: BodyPresenceConfig) -> Self {
        let mut c = config;
        c.stride_length_m = finite_f32(c.stride_length_m, 1.5).clamp(0.3, 4.0);
        c.bob_amplitude_m = finite_f32(c.bob_amplitude_m, 0.024).clamp(0.0, 0.3);
        c.turn_sway_scale_m = finite_f32(c.turn_sway_scale_m, 0.014).clamp(0.0, 0.5);
        c.max_turn_sway_m = finite_f32(c.max_turn_sway_m, 0.065).clamp(0.0, 1.0);
        c.strafe_roll_scale = finite_f32(c.strafe_roll_scale, 0.030).clamp(0.0, 1.0);
        c.max_strafe_roll_rad = finite_f32(c.max_strafe_roll_rad, 0.13).clamp(0.0, 1.0);
        c.land_dip_per_mps = finite_f32(c.land_dip_per_mps, 0.055).clamp(0.0, 1.0);
        c.max_land_dip_m = finite_f32(c.max_land_dip_m, 0.16).clamp(0.0, 1.0);
        c.recoil_back_scale = finite_f32(c.recoil_back_scale, 0.45).clamp(0.0, 5.0);
        c.recoil_rot_scale = finite_f32(c.recoil_rot_scale, 0.65).clamp(0.0, 5.0);
        c.breathing_rate_hz = finite_f32(c.breathing_rate_hz, 0.23).clamp(0.0, 2.0);
        c.breathing_amplitude_m = finite_f32(c.breathing_amplitude_m, 0.0035).clamp(0.0, 0.1);
        c.breathing_rot_rad = finite_f32(c.breathing_rot_rad, 0.004).clamp(0.0, 0.2);
        c.omega = finite_f32(c.omega, 18.0).clamp(1.0, 120.0);
        c.zeta = finite_f32(c.zeta, 1.0).clamp(0.1, 3.0);
        Self {
            config: c,
            turn_sway: Vec2::ZERO,
            strafe_roll: 0.0,
            landing_dip_m: 0.0,
            recoil_back_m: 0.0,
            recoil_pitch_rad: 0.0,
            recoil_yaw_rad: 0.0,
            weapon_obstructed: false,
            stride_phase: 0.0,
            breath_phase: 0.0,
            bob_weight: 0.0,
            turn_x: Spring::default(),
            turn_y: Spring::default(),
            strafe: Spring::default(),
            land: Spring::default(),
            recoil_back: Spring::default(),
            recoil_pitch: Spring::default(),
            recoil_yaw: Spring::default(),
            bob: Spring::default(),
        }
    }

    pub fn set_weapon_obstructed(&mut self, obstructed: bool) {
        self.weapon_obstructed = obstructed;
    }

    /// Landing impact: `impact_speed_mps` is the downward speed at contact (m/s). Adds compression
    /// that recovers through the critically damped landing spring.
    pub fn on_land(&mut self, impact_speed_mps: f32) {
        let speed = finite_f32(impact_speed_mps, 0.0).max(0.0);
        if speed <= 0.0 {
            return;
        }
        let cfg = self.config;
        let dip = (speed * cfg.land_dip_per_mps).clamp(0.0, cfg.max_land_dip_m);
        self.land.x -= dip;
        self.land.v -= dip * cfg.omega * 0.85;
    }

    /// Recoil impulse: `kick_back` metres toward the camera, `pitch_rad` muzzle rise, `yaw_rad` sideways.
    /// Each component kicks a critically damped spring that recovers smoothly to zero.
    pub fn add_recoil(&mut self, kick_back: f32, pitch_rad: f32, yaw_rad: f32) {
        let cfg = self.config;
        let w = cfg.omega;
        let kb = finite_f32(kick_back, 0.0).max(0.0) * cfg.recoil_back_scale;
        let p = finite_f32(pitch_rad, 0.0) * cfg.recoil_rot_scale;
        let y = finite_f32(yaw_rad, 0.0) * cfg.recoil_rot_scale;
        self.recoil_back.v += kb * w * E;
        self.recoil_pitch.v += p * w * E;
        self.recoil_yaw.v += y * w * E;
    }

    /// Advance the rig by `dt` given linear velocity (world or local, convention: right = +X, forward = -Z),
    /// look delta this tick in radians (x = yaw, y = pitch), and whether the character is grounded.
    pub fn update(&mut self, velocity: Vec3, look_delta: Vec2, grounded: bool, dt: f32) -> PresencePose {
        if !(dt > 0.0 && dt.is_finite()) {
            return self.pose();
        }
        let cfg = self.config;
        let dt = dt.min(0.25);
        let vel = finite_vec(velocity);
        let look = if look_delta.is_finite() { look_delta } else { Vec2::ZERO };
        let speed = (vel.x * vel.x + vel.z * vel.z).sqrt();
        let moving = grounded && speed > 0.08;

        self.stride_phase = (self.stride_phase + (speed / cfg.stride_length_m) * TAU * dt).rem_euclid(TAU);
        self.bob.update(if moving { 1.0 } else { 0.0 }, cfg.omega * 1.4, cfg.zeta, dt);
        self.bob_weight = self.bob.x.clamp(0.0, 1.0);

        let turn_rate = look.x / dt;
        let pitch_rate = look.y / dt;
        let sway_x_goal = (-turn_rate * cfg.turn_sway_scale_m).clamp(-cfg.max_turn_sway_m, cfg.max_turn_sway_m);
        let sway_y_goal = (pitch_rate * cfg.turn_sway_scale_m * 0.35).clamp(-cfg.max_turn_sway_m, cfg.max_turn_sway_m);
        self.turn_x.update(sway_x_goal, cfg.omega, cfg.zeta, dt);
        self.turn_y.update(sway_y_goal, cfg.omega, cfg.zeta, dt);
        self.turn_sway = Vec2::new(
            self.turn_x.x.clamp(-cfg.max_turn_sway_m, cfg.max_turn_sway_m),
            self.turn_y.x.clamp(-cfg.max_turn_sway_m, cfg.max_turn_sway_m),
        );

        let strafe_goal = (-vel.x * cfg.strafe_roll_scale).clamp(-cfg.max_strafe_roll_rad, cfg.max_strafe_roll_rad);
        self.strafe.update(strafe_goal, cfg.omega, cfg.zeta, dt);
        self.strafe_roll = self.strafe.x.clamp(-cfg.max_strafe_roll_rad, cfg.max_strafe_roll_rad);

        self.land.update(0.0, cfg.omega * 1.15, 1.0, dt);
        self.landing_dip_m = self.land.x.clamp(-cfg.max_land_dip_m, 0.0);

        self.recoil_back.update(0.0, cfg.omega, cfg.zeta, dt);
        self.recoil_pitch.update(0.0, cfg.omega, cfg.zeta, dt);
        self.recoil_yaw.update(0.0, cfg.omega, cfg.zeta, dt);
        self.recoil_back_m = self.recoil_back.x.max(0.0);
        self.recoil_pitch_rad = self.recoil_pitch.x;
        self.recoil_yaw_rad = self.recoil_yaw.x;

        self.breath_phase = (self.breath_phase + TAU * cfg.breathing_rate_hz * dt).rem_euclid(TAU);
        self.pose()
    }

    /// Compose the current state into offsets and rotations without advancing time.
    pub fn pose(&self) -> PresencePose {
        let cfg = self.config;
        let bob_w = self.bob_weight.clamp(0.0, 1.0);
        let bob_x = self.stride_phase.sin() * cfg.bob_amplitude_m * bob_w;
        let bob_y = (2.0 * self.stride_phase).sin() * cfg.bob_amplitude_m * 0.55 * bob_w;

        let breath = self.breath_phase.sin();
        let breath_m = breath * cfg.breathing_amplitude_m;
        let breath_r = breath * cfg.breathing_rot_rad;

        let eye_offset = Vec3::new(
            bob_x + self.turn_sway.x,
            bob_y + self.turn_sway.y + self.landing_dip_m + breath_m,
            0.0,
        );
        let eye_rot = Quat::from_rotation_z(self.strafe_roll * 0.6 + breath_r * 0.5)
            * Quat::from_rotation_x(-self.landing_dip_m * 0.8 + breath_r)
            * Quat::from_rotation_y(self.turn_sway.x * 0.45);

        let weapon_offset = Vec3::new(
            eye_offset.x * 0.62 - self.strafe_roll * 0.045,
            eye_offset.y * 0.85 + breath_m * 0.6,
            self.recoil_back_m,
        );
        let weapon_rot = Quat::from_rotation_y(-self.recoil_yaw_rad + self.turn_sway.x * 0.8)
            * Quat::from_rotation_x(self.recoil_pitch_rad + breath_r + bob_y * 1.4)
            * Quat::from_rotation_z(self.strafe_roll * 0.75 + self.turn_sway.x * 1.2 + breath_r * 0.5);

        PresencePose { eye_offset, eye_rot, weapon_offset, weapon_rot, weapon_obstructed: self.weapon_obstructed }
    }
}

// ---------------------------------------------------------------------------------------------------
// Foot IK

/// Tuning for [`FootIkSolver`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootIkConfig {
    /// Lateral half distance between left and right hip anchors.
    pub stance_half_width_m: f32,
    /// Maximum hip-to-foot reach of a straight leg (used for pelvis drop).
    pub leg_length_m: f32,
    /// Start the vertical probes this far above the pelvis.
    pub probe_up_m: f32,
    /// Maximum vertical probe length (metres).
    pub max_ray_length_m: f32,
    /// Maximum pelvis lowering allowed on extreme terrain (metres).
    pub max_pelvis_drop_m: f32,
    /// Clamp for ankle slope alignment (radians).
    pub max_ankle_angle_rad: f32,
    /// Strength (0..1) of ankle alignment toward the ground normal.
    pub ankle_align_strength: f32,
}

impl Default for FootIkConfig {
    fn default() -> Self {
        Self {
            stance_half_width_m: 0.15,
            leg_length_m: 0.92,
            probe_up_m: 0.45,
            max_ray_length_m: 4.0,
            max_pelvis_drop_m: 0.6,
            max_ankle_angle_rad: 0.55,
            ankle_align_strength: 0.85,
        }
    }
}

/// Output of one [`FootIkSolver::update`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootIkPose {
    pub left_foot_pos: Vec3,
    pub right_foot_pos: Vec3,
    pub left_foot_y: f32,
    pub right_foot_y: f32,
    pub left_normal: Vec3,
    pub right_normal: Vec3,
    pub left_grounded: bool,
    pub right_grounded: bool,
    pub left_ankle_pitch_rad: f32,
    pub left_ankle_roll_rad: f32,
    pub right_ankle_pitch_rad: f32,
    pub right_ankle_roll_rad: f32,
    pub pelvis_drop_y: f32,
}

/// Grounds both feet with vertical raycasts from left/right hip anchors.
#[derive(Clone, Debug)]
pub struct FootIkSolver {
    pub config: FootIkConfig,
    pub left_foot_pos: Vec3,
    pub right_foot_pos: Vec3,
    pub left_foot_y: f32,
    pub right_foot_y: f32,
    pub left_normal: Vec3,
    pub right_normal: Vec3,
    pub left_grounded: bool,
    pub right_grounded: bool,
    pub left_ankle_pitch_rad: f32,
    pub left_ankle_roll_rad: f32,
    pub right_ankle_pitch_rad: f32,
    pub right_ankle_roll_rad: f32,
    pub pelvis_drop_y: f32,
}

impl Default for FootIkSolver {
    fn default() -> Self {
        Self::new(FootIkConfig::default())
    }
}

impl FootIkSolver {
    pub fn new(config: FootIkConfig) -> Self {
        let mut c = config;
        c.stance_half_width_m = finite_f32(c.stance_half_width_m, 0.15).clamp(0.02, 1.0);
        c.leg_length_m = finite_f32(c.leg_length_m, 0.92).clamp(0.2, 2.5);
        c.probe_up_m = finite_f32(c.probe_up_m, 0.45).clamp(0.0, 2.0);
        c.max_ray_length_m = finite_f32(c.max_ray_length_m, 4.0).clamp(0.5, 20.0);
        c.max_pelvis_drop_m = finite_f32(c.max_pelvis_drop_m, 0.6).clamp(0.0, 2.0);
        c.max_ankle_angle_rad = finite_f32(c.max_ankle_angle_rad, 0.55).clamp(0.0, 1.2);
        c.ankle_align_strength = finite_f32(c.ankle_align_strength, 0.85).clamp(0.0, 1.0);
        Self {
            config: c,
            left_foot_pos: Vec3::ZERO,
            right_foot_pos: Vec3::ZERO,
            left_foot_y: 0.0,
            right_foot_y: 0.0,
            left_normal: Vec3::Y,
            right_normal: Vec3::Y,
            left_grounded: false,
            right_grounded: false,
            left_ankle_pitch_rad: 0.0,
            left_ankle_roll_rad: 0.0,
            right_ankle_pitch_rad: 0.0,
            right_ankle_roll_rad: 0.0,
            pelvis_drop_y: 0.0,
        }
    }

    fn probe_foot(world: &PhysicsWorld, hip: Vec3, cfg: FootIkConfig) -> (Vec3, f32, Vec3, bool) {
        let origin = hip + Vec3::Y * cfg.probe_up_m;
        let filter = QueryFilter::statics_only();
        if let Some(hit) = world.raycast(Ray::new(origin, Vec3::NEG_Y), cfg.max_ray_length_m, filter) {
            if hit.t.is_finite() && hit.point.is_finite() {
                let y = hit.point.y;
                let n = safe_normalize(hit.normal, Vec3::Y);
                let n = if n.y < 0.0 { -n } else { n };
                return (Vec3::new(hip.x, y, hip.z), y, n, true);
            }
        }
        let fallback_y = hip.y - cfg.leg_length_m;
        (Vec3::new(hip.x, fallback_y, hip.z), fallback_y, Vec3::Y, false)
    }

    fn ankle_angles(normal: Vec3, right: Vec3, forward: Vec3, cfg: FootIkConfig) -> (f32, f32) {
        let ny = normal.y.max(0.15);
        let pitch = (normal.dot(forward) / ny).atan().clamp(-cfg.max_ankle_angle_rad, cfg.max_ankle_angle_rad)
            * cfg.ankle_align_strength;
        let roll = (-normal.dot(right) / ny).atan().clamp(-cfg.max_ankle_angle_rad, cfg.max_ankle_angle_rad)
            * cfg.ankle_align_strength;
        (pitch, roll)
    }

    /// Probe the ground beneath both hip anchors. `pelvis_pos` is the pelvis/hip centre in world space;
    /// `right` and `forward` are the character's horizontal basis vectors. `dt` is accepted for API
    /// consistency with the other presence controllers (grounding is applied directly so feet never float).
    pub fn update(
        &mut self,
        world: &PhysicsWorld,
        pelvis_pos: Vec3,
        right: Vec3,
        forward: Vec3,
        dt: f32,
    ) -> FootIkPose {
        let _ = dt;
        let cfg = self.config;
        let pelvis = finite_vec(pelvis_pos);
        let right_n = safe_normalize(right, Vec3::X);
        let fwd_raw = forward - right_n * forward.dot(right_n);
        let forward_n = safe_normalize(fwd_raw, Vec3::NEG_Z);

        let hip_l = pelvis - right_n * cfg.stance_half_width_m;
        let hip_r = pelvis + right_n * cfg.stance_half_width_m;

        let (lpos, ly, ln, lg) = Self::probe_foot(world, hip_l, cfg);
        let (rpos, ry, rn, rg) = Self::probe_foot(world, hip_r, cfg);
        let (lpitch, lroll) = Self::ankle_angles(ln, right_n, forward_n, cfg);
        let (rpitch, rroll) = Self::ankle_angles(rn, right_n, forward_n, cfg);

        let mut lowest_ground = f32::INFINITY;
        if lg {
            lowest_ground = lowest_ground.min(ly);
        }
        if rg {
            lowest_ground = lowest_ground.min(ry);
        }
        let drop = if lowest_ground.is_finite() {
            let overreach = (pelvis.y - lowest_ground) - cfg.leg_length_m;
            if overreach > 0.0 {
                -overreach.min(cfg.max_pelvis_drop_m)
            } else {
                0.0
            }
        } else {
            0.0
        };

        self.left_foot_pos = lpos;
        self.right_foot_pos = rpos;
        self.left_foot_y = ly;
        self.right_foot_y = ry;
        self.left_normal = ln;
        self.right_normal = rn;
        self.left_grounded = lg;
        self.right_grounded = rg;
        self.left_ankle_pitch_rad = lpitch;
        self.left_ankle_roll_rad = lroll;
        self.right_ankle_pitch_rad = rpitch;
        self.right_ankle_roll_rad = rroll;
        self.pelvis_drop_y = drop;

        self.pose()
    }

    pub fn pose(&self) -> FootIkPose {
        FootIkPose {
            left_foot_pos: self.left_foot_pos,
            right_foot_pos: self.right_foot_pos,
            left_foot_y: self.left_foot_y,
            right_foot_y: self.right_foot_y,
            left_normal: self.left_normal,
            right_normal: self.right_normal,
            left_grounded: self.left_grounded,
            right_grounded: self.right_grounded,
            left_ankle_pitch_rad: self.left_ankle_pitch_rad,
            left_ankle_roll_rad: self.left_ankle_roll_rad,
            right_ankle_pitch_rad: self.right_ankle_pitch_rad,
            right_ankle_roll_rad: self.right_ankle_roll_rad,
            pelvis_drop_y: self.pelvis_drop_y,
        }
    }
}
