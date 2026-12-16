//! Drivetrain: engine torque curve integration, automatic 6-speed gearbox with shift hysteresis,
//! differential torque split, speed-sensitive Ackermann steering, ABS/handbrake braking and aero.

use crate::config::{TireDesc, VehicleDesc};
use crate::controller::VehicleInput;
use crate::tire::WheelState;
use glam::Vec3;
use std::f32::consts::TAU;

/// Runtime engine/gearbox state owned by a vehicle.
#[derive(Clone, Copy, Debug)]
pub struct Drivetrain {
    /// Current gear: `-1` reverse, `0` neutral, `1..=6` forward.
    pub gear: i32,
    /// Current engine speed (RPM).
    pub rpm: f32,
    /// Remaining shift duration (s) during which drive torque is cut.
    pub shift_timer: f32,
    /// Accumulated time holding brake at standstill before engaging reverse (s).
    pub reverse_timer: f32,
    /// Accumulated time holding handbrake + brake at standstill before neutral (s).
    pub neutral_timer: f32,
    /// Per-wheel ABS brake torque scale in `0.2..=1.0`.
    pub abs_factor: [f32; 4],
    /// Per-wheel traction-control drive torque scale in `0.25..=1.0`.
    pub tcs_factor: [f32; 4],
}

impl Drivetrain {
    /// Fresh drivetrain in first gear at idle.
    pub fn new(desc: &VehicleDesc) -> Self {
        Self {
            gear: 1,
            rpm: desc.engine.idle_rpm,
            shift_timer: 0.0,
            reverse_timer: 0.0,
            neutral_timer: 0.0,
            abs_factor: [1.0; 4],
            tcs_factor: [1.0; 4],
        }
    }

    /// Reset to first gear at idle.
    pub fn reset(&mut self, desc: &VehicleDesc) {
        *self = Self::new(desc);
        self.abs_factor = [1.0; 4];
        self.tcs_factor = [1.0; 4];
    }

    /// Signed total gear ratio currently engaged.
    pub fn total_ratio(&self, desc: &VehicleDesc) -> f32 {
        desc.gearbox.total_ratio(self.gear)
    }

    /// Average angular speed of the driven wheels (rad/s).
    pub fn driven_average_omega(&self, desc: &VehicleDesc, wheel_omega: &[f32; 4]) -> f32 {
        let mut sum = 0.0;
        let mut n = 0.0;
        for (i, w) in desc.wheels.iter().enumerate() {
            let driven = if w.is_front { desc.drivetrain.drives_front() } else { desc.drivetrain.drives_rear() };
            if driven {
                sum += wheel_omega[i];
                n += 1.0;
            }
        }
        if n > 0.0 {
            sum / n
        } else {
            0.0
        }
    }

    /// Engine torque delivered for the current gear and throttle (`0` during shifts/neutral;
    /// negative engine-braking torque when throttle is closed).
    pub fn engine_torque(&self, desc: &VehicleDesc, throttle: f32) -> f32 {
        let throttle = if throttle.is_finite() { throttle.clamp(0.0, 1.0) } else { 0.0 };
        if self.gear == 0 || self.shift_timer > 0.0 {
            return 0.0;
        }
        let drive = desc.engine.torque_at_rpm(self.rpm) * throttle;
        if throttle > 0.02 {
            drive
        } else {
            let span = (desc.engine.redline_rpm - desc.engine.idle_rpm).max(1.0);
            let frac = ((self.rpm - desc.engine.idle_rpm) / span).clamp(0.0, 1.0);
            -desc.engine.engine_braking.max(0.0) * frac * (1.0 - throttle)
        }
    }

    /// Per-wheel drive torque (N m) split through the differentials.
    pub fn wheel_drive_torques(&self, desc: &VehicleDesc, throttle: f32) -> [f32; 4] {
        let ratio = self.total_ratio(desc);
        if ratio.abs() < 1e-5 || self.shift_timer > 0.0 {
            return [0.0; 4];
        }
        let eff = if desc.gearbox.efficiency.is_finite() { desc.gearbox.efficiency.clamp(0.0, 1.0) } else { 0.9 };
        let total = self.engine_torque(desc, throttle) * ratio * eff;
        let front = desc.drivetrain.front_bias();
        let rear = desc.drivetrain.rear_bias();
        let mut out = [0.0f32; 4];
        for (i, w) in desc.wheels.iter().enumerate() {
            let bias = if w.is_front { front } else { rear };
            out[i] = total * bias * 0.5;
        }
        out
    }

    /// Foot-brake + handbrake torques per wheel before ABS modulation (N m).
    pub fn base_brake_torques(&self, desc: &VehicleDesc, brake: f32, handbrake: bool) -> [f32; 4] {
        let brake = if brake.is_finite() { brake.clamp(0.0, 1.0) } else { 0.0 };
        let front_bias = if desc.gearbox.front_brake_bias.is_finite() {
            desc.gearbox.front_brake_bias.clamp(0.0, 1.0)
        } else {
            0.62
        };
        let total = desc.gearbox.max_brake_torque.max(0.0) * brake;
        let handbrake_t = if handbrake { desc.gearbox.handbrake_torque.max(0.0) } else { 0.0 };
        let mut out = [0.0f32; 4];
        for (i, w) in desc.wheels.iter().enumerate() {
            out[i] = if w.is_front { total * front_bias * 0.5 } else { total * (1.0 - front_bias) * 0.5 + handbrake_t };
        }
        out
    }

    /// Brake torques with ABS scaling applied to the foot-brake share (handbrake is never modulated).
    pub fn wheel_brake_torques(&self, desc: &VehicleDesc, brake: f32, handbrake: bool) -> [f32; 4] {
        let base = self.base_brake_torques(desc, brake, handbrake);
        let mut out = [0.0f32; 4];
        for i in 0..4 {
            let handbrake_t = if handbrake && !desc.wheels[i].is_front {
                desc.gearbox.handbrake_torque.max(0.0)
            } else {
                0.0
            };
            let foot = (base[i] - handbrake_t).max(0.0);
            let abs = self.abs_factor[i].clamp(0.15, 1.0);
            out[i] = foot * abs + handbrake_t;
        }
        out
    }

    /// Update gear, RPM and shift timers from driver inputs and wheel speed.
    pub fn update(
        &mut self,
        desc: &VehicleDesc,
        speed_forward: f32,
        driven_wheel_omega: f32,
        input: &VehicleInput,
        grounded: bool,
        dt: f32,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let speed = if speed_forward.is_finite() { speed_forward } else { 0.0 };
        let omega = if driven_wheel_omega.is_finite() { driven_wheel_omega } else { 0.0 };
        let throttle = input.throttle.clamp(0.0, 1.0);
        let brake = input.brake.clamp(0.0, 1.0);

        self.shift_timer = (self.shift_timer - dt).max(0.0);

        // Automatic clutch / torque-converter stall speed builds launch RPM.
        let ratio = desc.gearbox.total_ratio(self.gear).abs();
        let wheel_rpm = omega.abs() * ratio * 60.0 / TAU;
        let stall = if self.gear != 0 {
            desc.engine.idle_rpm
                + desc.gearbox.stall_rpm_gain.max(0.0) * throttle * (1.0 - (speed.abs() / 7.0).clamp(0.0, 1.0))
        } else {
            desc.engine.idle_rpm
        };
        let target_rpm = wheel_rpm.max(stall.max(desc.engine.idle_rpm));
        let max_rpm = desc.engine.redline_rpm + 350.0;
        // Track engine inertia lightly so rpm is smooth across a shift.
        let blend = 1.0 - (-dt * 16.0).exp();
        self.rpm = (self.rpm + (target_rpm.clamp(desc.engine.idle_rpm, max_rpm) - self.rpm) * blend)
            .clamp(desc.engine.idle_rpm, max_rpm);

        if self.shift_timer > 0.0 || !grounded {
            // While airborne the drivetrain holds its gear (prevents runaway air-shifts and
            // keeps landing wheel-speed ratios predictable).
            return;
        }
        let gb = &desc.gearbox;
        match self.gear {
            -1 => {
                if brake > 0.4 && throttle < 0.1 && speed > -0.3 {
                    self.reverse_timer += dt;
                    if self.reverse_timer >= 0.15 {
                        self.gear = 1;
                        self.shift_timer = gb.shift_time.max(0.0);
                        self.reverse_timer = 0.0;
                    }
                } else {
                    self.reverse_timer = 0.0;
                }
            }
            0 => {
                if throttle > 0.1 {
                    self.gear = 1;
                    self.shift_timer = gb.shift_time.max(0.0);
                    self.neutral_timer = 0.0;
                } else if brake > 0.5 && speed.abs() < 0.3 {
                    self.reverse_timer += dt;
                    if self.reverse_timer >= 0.25 {
                        self.gear = -1;
                        self.shift_timer = gb.shift_time.max(0.0);
                        self.reverse_timer = 0.0;
                    }
                } else {
                    self.reverse_timer = 0.0;
                }
            }
            g if g >= 1 => {
                if throttle > 0.15 && self.rpm > gb.shift_up_rpm && g < 6 {
                    self.gear += 1;
                    self.shift_timer = gb.shift_time.max(0.0);
                    self.reverse_timer = 0.0;
                    self.neutral_timer = 0.0;
                } else if g > 1 && self.rpm < gb.shift_down_rpm && throttle < 0.85 {
                    self.gear -= 1;
                    self.shift_timer = gb.shift_time.max(0.0);
                }

                if speed < 0.4 && throttle < 0.08 && brake > 0.5 {
                    self.reverse_timer += dt;
                    if self.reverse_timer >= 0.25 {
                        self.gear = -1;
                        self.shift_timer = gb.shift_time.max(0.0);
                        self.reverse_timer = 0.0;
                    }
                } else {
                    self.reverse_timer = 0.0;
                }

                if brake > 0.8 && input.handbrake && speed.abs() < 0.05 {
                    self.neutral_timer += dt;
                    if self.neutral_timer >= 0.6 {
                        self.gear = 0;
                        self.shift_timer = 0.0;
                        self.neutral_timer = 0.0;
                    }
                } else {
                    self.neutral_timer = 0.0;
                }
            }
            _ => self.gear = 1,
        }
    }

    /// Update per-wheel ABS modulation from current wheel slip ratios (ABS enabled).
    pub fn update_abs(
        &mut self,
        states: &[WheelState; 4],
        desc: &VehicleDesc,
        brake: f32,
        handbrake: bool,
        speed: f32,
        dt: f32,
    ) {
        self.update_abs_with(states, desc, brake, handbrake, speed, dt, true);
    }

    /// Update per-wheel ABS modulation with an explicit enable flag; when disabled all ABS
    /// factors relax back to `1.0` (unmodulated driver braking).
    #[allow(clippy::too_many_arguments)]
    pub fn update_abs_with(
        &mut self,
        states: &[WheelState; 4],
        desc: &VehicleDesc,
        brake: f32,
        handbrake: bool,
        speed: f32,
        dt: f32,
        enabled: bool,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let k = 1.0 - (-dt * 18.0).exp();
        for i in 0..4 {
            let modulated = enabled
                && brake > 0.05
                && speed.abs() > 1.5
                && states[i].grounded
                && !(handbrake && !desc.wheels[i].is_front);
            let target = if !modulated {
                1.0
            } else if states[i].slip_ratio < -0.20 {
                0.28
            } else if states[i].slip_ratio < -0.11 {
                0.62
            } else {
                1.0
            };
            self.abs_factor[i] = (self.abs_factor[i] + (target - self.abs_factor[i]) * k).clamp(0.15, 1.0);
        }
    }

    /// Update per-wheel traction-control drive torque scales from driven-wheel longitudinal slip.
    pub fn update_tcs(
        &mut self,
        states: &[WheelState; 4],
        desc: &VehicleDesc,
        throttle: f32,
        dt: f32,
        enabled: bool,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let k = 1.0 - (-dt * 22.0).exp();
        let drive = if throttle.is_finite() { throttle.clamp(0.0, 1.0) } else { 0.0 };
        for i in 0..4 {
            let wheel = desc.wheels[i];
            let driven = if wheel.is_front { desc.drivetrain.drives_front() } else { desc.drivetrain.drives_rear() };
            let target = if !enabled || !driven || !states[i].grounded || drive < 0.08 {
                1.0
            } else if states[i].slip_ratio > 0.36 {
                0.38
            } else if states[i].slip_ratio > 0.22 {
                0.66
            } else if states[i].slip_ratio > 0.14 {
                0.86
            } else {
                1.0
            };
            self.tcs_factor[i] = (self.tcs_factor[i] + (target - self.tcs_factor[i]) * k).clamp(0.25, 1.0);
        }
    }

    /// Scale raw per-wheel drive torques by the current traction-control factors.
    pub fn apply_tcs(&self, torques: [f32; 4], desc: &VehicleDesc) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        for i in 0..4 {
            let wheel = desc.wheels[i];
            let driven = if wheel.is_front { desc.drivetrain.drives_front() } else { desc.drivetrain.drives_rear() };
            let factor = if driven && self.tcs_factor[i].is_finite() {
                self.tcs_factor[i].clamp(0.25, 1.0)
            } else {
                1.0
            };
            out[i] = if torques[i].is_finite() { torques[i] * factor } else { 0.0 };
        }
        out
    }
}

/// Effective wheel rotational inertia including the engine reflected through the current gear.
pub fn wheel_effective_inertia(desc: &VehicleDesc, wheel_idx: usize, gear: i32) -> f32 {
    let wheel = desc.wheels[wheel_idx];
    let ratio = desc.gearbox.total_ratio(gear).abs();
    let driven = if wheel.is_front { desc.drivetrain.drives_front() } else { desc.drivetrain.drives_rear() };
    let n = desc.driven_wheel_count().max(1) as f32;
    let reflected = if driven && ratio > 0.0 {
        desc.engine.engine_inertia.max(0.0) * ratio * ratio / n
    } else {
        0.0
    };
    (wheel.inertia.max(0.05) + reflected).clamp(0.05, 80.0)
}

/// Speed-sensitive Ackermann steering angles `[FL, FR, RL, RR]` in radians (positive = right).
pub fn ackermann_steer(
    tire: &TireDesc,
    steer_input: f32,
    speed: f32,
    wheelbase: f32,
    track_width: f32,
) -> [f32; 4] {
    let input = if steer_input.is_finite() { steer_input.clamp(-1.0, 1.0) } else { 0.0 };
    let speed = if speed.is_finite() { speed.abs() } else { 0.0 };
    let taper_speed = tire.steer_taper_speed.max(1.0);
    let floor = tire.steer_high_speed_floor.clamp(0.05, 1.0);
    let speed_factor = floor + (1.0 - floor) / (1.0 + (speed / taper_speed).powi(2));
    let max_angle = tire.max_steer_angle.max(0.05) * speed_factor;
    let delta = input * max_angle;
    if delta.abs() < 1e-5 {
        return [0.0; 4];
    }
    let l = wheelbase.max(0.5);
    let half_track = (track_width * 0.5).max(0.1);
    let t = delta.tan();
    let denom_r = (l - half_track * t).max(0.15 * l);
    let denom_l = (l + half_track * t).max(0.15 * l);
    let right = (l * t / denom_r).atan().clamp(-0.78, 0.78);
    let left = (l * t / denom_l).atan().clamp(-0.78, 0.78);
    [left, right, 0.0, 0.0]
}

/// Aerodynamic drag and downforce on the chassis (newtons, world space).
pub fn aero_force(desc: &VehicleDesc, linvel: Vec3, up: Vec3) -> Vec3 {
    if !linvel.is_finite() {
        return Vec3::ZERO;
    }
    let rho = if desc.air_density.is_finite() { desc.air_density.max(0.0) } else { 1.225 };
    let speed = linvel.length();
    if !speed.is_finite() || speed <= 1e-4 {
        return Vec3::ZERO;
    }
    let drag_area = if desc.drag_area.is_finite() { desc.drag_area.max(0.0) } else { 0.0 };
    let down_area = if desc.downforce_area.is_finite() { desc.downforce_area.max(0.0) } else { 0.0 };
    let drag = linvel * (-0.5 * rho * drag_area * speed);
    let up_n = up.normalize_or_zero();
    let downforce = if up_n != Vec3::ZERO {
        -up_n * (0.5 * rho * down_area * speed * speed)
    } else {
        Vec3::ZERO
    };
    let f = drag + downforce;
    if f.is_finite() {
        f
    } else {
        Vec3::ZERO
    }
}
