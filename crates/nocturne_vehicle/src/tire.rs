//! Pacejka Magic Formula tire model with combined-slip friction ellipse, low-speed regularization
//! and a surface-aware grip table keyed by `nocturne_core::SurfaceKind`.
//!
//! Per-wheel state (`WheelState`) records slip ratio, slip angle, skid intensity, contact point,
//! contact normal, surface, compression, spin and steer angles so rendering, audio, smoke and
//! ground-track systems can read everything from one place.

use crate::config::TireDesc;
use glam::Vec3;
use nocturne_core::SurfaceKind;

/// Speed regularisation for slip ratio and slip angle (m/s): `sqrt(v_long^2 + eps^2)`.
pub const LOW_SPEED_EPS: f32 = 1.0;

/// Tire load-sensitivity coefficient `k_ls` in `f_eff = f_z / (1 + k_ls * f_z / f_z_nom)`.
/// Higher load per tire reduces its friction coefficient, so weight transfer onto the front axle
/// sharpens turn-in under trail braking and unloading the rear on lift-off frees the tail.
pub const TIRE_LOAD_SENSITIVITY: f32 = 0.16;
/// Nominal single-tire reference load `f_z_nom` (N) for load sensitivity (rally corner ~3.3 kN).
pub const TIRE_NOMINAL_LOAD: f32 = 4000.0;

/// Load-sensitive effective tire friction multiplier for a given normal load (N).
pub fn load_sensitive_grip_scale(normal_load: f32) -> f32 {
    if !normal_load.is_finite() || normal_load <= 0.0 {
        return 1.0;
    }
    let ratio = normal_load / TIRE_NOMINAL_LOAD;
    (1.0 / (1.0 + TIRE_LOAD_SENSITIVITY * ratio)).clamp(0.35, 1.0)
}

/// Grip and rolling parameters for a surface material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceGrip {
    /// Peak lateral friction coefficient.
    pub mu: f32,
    /// Peak longitudinal friction coefficient.
    pub long_mu: f32,
    /// Lateral stiffness multiplier (lower = wider peak slip angle on loose surfaces).
    pub b_scale: f32,
    /// Rolling resistance coefficient.
    pub rolling_resistance: f32,
    /// Dust / skid visibility gain in `0..=1`.
    pub skid_gain: f32,
}

/// Surface grip table. Concrete/Rock act as tarmac/stone, Sand as dirt/gravel, Wood as
/// grass/mud and Metal as low-grip metal/ice.
pub fn grip_for_surface(surface: SurfaceKind) -> SurfaceGrip {
    match surface {
        SurfaceKind::Concrete => SurfaceGrip { mu: 1.12, long_mu: 1.12, b_scale: 1.00, rolling_resistance: 0.012, skid_gain: 0.35 },
        SurfaceKind::Rock => SurfaceGrip { mu: 1.05, long_mu: 1.06, b_scale: 0.95, rolling_resistance: 0.020, skid_gain: 0.42 },
        SurfaceKind::Rubber => SurfaceGrip { mu: 1.08, long_mu: 1.10, b_scale: 1.00, rolling_resistance: 0.015, skid_gain: 0.30 },
        SurfaceKind::Sand => SurfaceGrip { mu: 0.78, long_mu: 0.80, b_scale: 0.68, rolling_resistance: 0.055, skid_gain: 0.92 },
        SurfaceKind::Wood => SurfaceGrip { mu: 0.62, long_mu: 0.64, b_scale: 0.82, rolling_resistance: 0.045, skid_gain: 0.72 },
        SurfaceKind::Machine => SurfaceGrip { mu: 0.66, long_mu: 0.68, b_scale: 0.86, rolling_resistance: 0.032, skid_gain: 0.60 },
        SurfaceKind::Metal => SurfaceGrip { mu: 0.42, long_mu: 0.44, b_scale: 0.80, rolling_resistance: 0.022, skid_gain: 0.66 },
        SurfaceKind::Energy => SurfaceGrip { mu: 0.25, long_mu: 0.25, b_scale: 0.78, rolling_resistance: 0.010, skid_gain: 0.80 },
    }
}

/// Pacejka Magic Formula: `F = D * sin(C * atan(B*x - E * (B*x - atan(B*x))))`.
pub fn magic_formula(x: f32, b: f32, c: f32, d: f32, e: f32) -> f32 {
    if !x.is_finite() || !b.is_finite() || !c.is_finite() || !d.is_finite() || !e.is_finite() || d <= 0.0 {
        return 0.0;
    }
    let bx = b * x;
    let inner = bx - e * (bx - bx.atan());
    let y = d * (c * inner.atan()).sin();
    if y.is_finite() {
        y
    } else {
        0.0
    }
}

/// Combined-slip friction ellipse: scales `(f_long, f_lat)` smoothly so that
/// `(f_long / limit_long)^2 + (f_lat / limit_lat)^2 <= 1`.
pub fn combined_slip_clamp(f_long: f32, f_lat: f32, limit_long: f32, limit_lat: f32) -> (f32, f32) {
    if !f_long.is_finite() || !f_lat.is_finite() {
        return (0.0, 0.0);
    }
    if !(limit_long > 1e-3) || !(limit_lat > 1e-3) {
        return (0.0, 0.0);
    }
    let a = f_long / limit_long;
    let b = f_lat / limit_lat;
    let mag = (a * a + b * b).sqrt();
    if mag > 1.0 && mag.is_finite() {
        (f_long / mag, f_lat / mag)
    } else {
        (f_long, f_lat)
    }
}

/// Per-wheel runtime state, including all contract fields used by FX/audio/rendering.
#[derive(Clone, Copy, Debug)]
pub struct WheelState {
    /// True when the raycast suspension found ground within reach.
    pub grounded: bool,
    /// Longitudinal slip ratio `(wheel_speed - v_long) / sqrt(v_long^2 + eps^2)`.
    pub slip_ratio: f32,
    /// Lateral slip angle in radians (positive when the contact patch moves to the right).
    pub slip_angle: f32,
    /// Skid / smoke intensity in `0..=1`.
    pub skid_intensity: f32,
    /// World contact point.
    pub contact_point: Vec3,
    /// World contact normal.
    pub contact_normal: Vec3,
    /// Surface material at the contact.
    pub contact_surface: SurfaceKind,
    /// Suspension compression in metres.
    pub compression: f32,
    /// Wheel roll angle in radians (accumulated, wrapped to `0..TAU`).
    pub spin_angle: f32,
    /// Wheel steer angle in radians (positive = steering right).
    pub steer_angle: f32,
    /// Wheel angular velocity (rad/s).
    pub angular_speed: f32,
    /// Normal load used by the tire (N).
    pub normal_load: f32,
    /// Linear spring force component (N).
    pub spring_force: f32,
    /// Damper force component (N, signed).
    pub damper_force: f32,
    /// Progressive bump-stop force component (N).
    pub bump_stop_force: f32,
    /// Anti-roll bar contribution (N, signed).
    pub anti_roll_force: f32,
    /// Contact-patch longitudinal force on the chassis (N, forward positive).
    pub longitudinal_force: f32,
    /// Contact-patch lateral force on the chassis (N, right positive).
    pub lateral_force: f32,
    /// Suspension compression velocity (m/s, positive compressing).
    pub compression_velocity: f32,
}

impl Default for WheelState {
    fn default() -> Self {
        Self {
            grounded: false,
            slip_ratio: 0.0,
            slip_angle: 0.0,
            skid_intensity: 0.0,
            contact_point: Vec3::ZERO,
            contact_normal: Vec3::Y,
            contact_surface: SurfaceKind::Concrete,
            compression: 0.0,
            spin_angle: 0.0,
            steer_angle: 0.0,
            angular_speed: 0.0,
            normal_load: 0.0,
            spring_force: 0.0,
            damper_force: 0.0,
            bump_stop_force: 0.0,
            anti_roll_force: 0.0,
            longitudinal_force: 0.0,
            lateral_force: 0.0,
            compression_velocity: 0.0,
        }
    }
}

/// Output of one tire force evaluation.
#[derive(Clone, Copy, Debug, Default)]
pub struct TireResult {
    /// Clamped combined-slip longitudinal force on the chassis (N).
    pub long_force: f32,
    /// Clamped combined-slip lateral force on the chassis (N).
    pub lat_force: f32,
    /// Signed slip ratio.
    pub slip_ratio: f32,
    /// Signed slip angle (radians).
    pub slip_angle: f32,
    /// Skid intensity in `0..=1`.
    pub skid_intensity: f32,
}

/// Evaluate Pacejka lateral + longitudinal forces with a combined-slip ellipse and the standard
/// dry-surface grip scale (`1.0`). See [`compute_tire_forces_scaled`] for weather surface grip.
pub fn compute_tire_forces(
    v_long: f32,
    v_lat: f32,
    wheel_speed: f32,
    normal_load: f32,
    surface: SurfaceKind,
    tire: &TireDesc,
) -> TireResult {
    compute_tire_forces_scaled(v_long, v_lat, wheel_speed, normal_load, surface, tire, 1.0)
}

/// Evaluate Pacejka lateral + longitudinal forces with a combined-slip ellipse, load-sensitive
/// grip and a global weather/surface friction scale (e.g. `0.78` rain, `0.58` snow/ice).
///
/// `v_long` and `v_lat` are the contact patch velocity in the steered wheel frame (forward and
/// right), `wheel_speed` is `wheel_angular_speed * radius`, `normal_load` is the suspension
/// support force and `surface` selects the grip table entry.
pub fn compute_tire_forces_scaled(
    v_long: f32,
    v_lat: f32,
    wheel_speed: f32,
    normal_load: f32,
    surface: SurfaceKind,
    tire: &TireDesc,
    grip_scale: f32,
) -> TireResult {
    if !normal_load.is_finite() || normal_load <= 0.0 || !v_long.is_finite() || !v_lat.is_finite() || !wheel_speed.is_finite() {
        return TireResult::default();
    }
    let grip = grip_for_surface(surface);
    let weather = if grip_scale.is_finite() { grip_scale.clamp(0.25, 1.5) } else { 1.0 };
    let load_scale = load_sensitive_grip_scale(normal_load);
    let eff = weather * load_scale;
    let denom = (v_long * v_long + LOW_SPEED_EPS * LOW_SPEED_EPS).sqrt().max(1e-3);
    let slip_ratio = ((wheel_speed - v_long) / denom).clamp(-4.0, 4.0);
    let slip_angle = (v_lat / denom).atan();

    let limit_long = grip.long_mu * normal_load * eff;
    let limit_lat = grip.mu * normal_load * eff;
    let b_lat = (tire.b_lat * grip.b_scale).max(0.1);
    let mut f_long = magic_formula(slip_ratio, tire.b_long, tire.c_long, limit_long, tire.e_long);
    let f_lat = magic_formula(-slip_angle, b_lat, tire.c_lat, limit_lat, tire.e_lat);

    // Rolling drag (smoothly sign-preserving so it never chatters at zero speed).
    let roll_dir = (v_long / (v_long.abs() + 0.15)).clamp(-1.0, 1.0);
    f_long -= grip.rolling_resistance * normal_load * roll_dir;

    let (f_long, f_lat) = combined_slip_clamp(f_long, f_lat, limit_long, limit_lat);

    let lat_metric = ((slip_angle.abs() - 0.08).max(0.0) / 0.32).min(1.0);
    let long_metric = ((slip_ratio.abs() - 0.10).max(0.0) / 0.55).min(1.0);
    let base = (lat_metric * lat_metric + long_metric * long_metric).sqrt().min(1.0);
    let low_grip_boost = 1.0 + (1.0 - weather).clamp(0.0, 1.0) * 0.22;
    let skid_intensity = (base * (0.55 + 0.45 * grip.skid_gain) * low_grip_boost).clamp(0.0, 1.0);

    TireResult {
        long_force: f_long,
        lat_force: f_lat,
        slip_ratio,
        slip_angle,
        skid_intensity,
    }
}
