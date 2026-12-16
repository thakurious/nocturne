//! Data-driven vehicle, wheel, suspension, tire, engine and gearbox specifications plus the three
//! built-in calibrated presets (`offroad_truck`, `rally_coupe`, `buggy`).
//!
//! Coordinate convention: right-handed, +Y up, -Z forward, +X right. Chassis origin is the centre of
//! mass; wheel attachment points are local positions relative to that origin (ordered FL, FR, RL, RR).

use glam::Vec3;

/// Standard gravity used for suspension calibration (m/s^2).
pub const GRAVITY: f32 = 9.81;

/// Driver-assist configuration: ABS, traction control, yaw stability (ESC), drift counter-steer
/// assist and steering-rate smoothing. Select a preset or tune individual fields per vehicle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssistConfig {
    /// Enable anti-lock brake modulation on the foot brake.
    pub abs: bool,
    /// Enable traction control that trims drive torque when a driven wheel spins up.
    pub tcs: bool,
    /// Yaw-stability intervention strength in `0..=1` (`0` = no ESC).
    pub esc_strength: f32,
    /// Drift counter-steer assistance in `0..=1` (`0` = driver steers every degree).
    pub countersteer_assist: f32,
    /// Steering input smoothing rate in 1/s (`0` = instantaneous, higher = more direct).
    pub steer_smoothing_rate: f32,
}

impl Default for AssistConfig {
    fn default() -> Self {
        Self::arcade_sim()
    }
}

impl AssistConfig {
    /// Forza Horizon-style arcade-sim feel: smooth speed-sensitive steering, gentle drift
    /// counter-steer/yaw stability and traction control so keyboard/gamepad players hold
    /// sweeping slides cleanly.
    pub fn arcade_sim() -> Self {
        Self {
            abs: true,
            tcs: true,
            esc_strength: 0.80,
            countersteer_assist: 0.80,
            steer_smoothing_rate: 7.5,
        }
    }

    /// Dirt Rally raw simulation feel: minimal electronic intervention and near-direct
    /// steering input for clean driver control.
    pub fn simulation() -> Self {
        Self {
            abs: false,
            tcs: false,
            esc_strength: 0.0,
            countersteer_assist: 0.0,
            steer_smoothing_rate: 30.0,
        }
    }

    /// Clamp assist strengths and smoothing rate to finite, sane ranges.
    pub fn sanitized(self) -> Self {
        let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let rate = if self.steer_smoothing_rate.is_finite() {
            self.steer_smoothing_rate.clamp(0.0, 60.0)
        } else {
            0.0
        };
        Self {
            abs: self.abs,
            tcs: self.tcs,
            esc_strength: unit(self.esc_strength),
            countersteer_assist: unit(self.countersteer_assist),
            steer_smoothing_rate: rate,
        }
    }
}

/// Drivetrain layout and default torque split.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrivetrainKind {
    /// Front-wheel drive (100 % front torque).
    Fwd,
    /// Rear-wheel drive (100 % rear torque).
    Rwd,
    /// All-wheel drive with a fixed front axle torque bias in `0..=1`.
    Awd { front_bias: f32 },
}

impl DrivetrainKind {
    /// Fraction of engine torque sent to the front axle.
    pub fn front_bias(self) -> f32 {
        match self {
            DrivetrainKind::Fwd => 1.0,
            DrivetrainKind::Rwd => 0.0,
            DrivetrainKind::Awd { front_bias } => {
                if front_bias.is_finite() {
                    front_bias.clamp(0.0, 1.0)
                } else {
                    0.5
                }
            }
        }
    }

    /// Fraction of engine torque sent to the rear axle.
    pub fn rear_bias(self) -> f32 {
        1.0 - self.front_bias()
    }

    /// True when the front axle receives drive torque.
    pub fn drives_front(self) -> bool {
        self.front_bias() > 1e-4
    }

    /// True when the rear axle receives drive torque.
    pub fn drives_rear(self) -> bool {
        self.rear_bias() > 1e-4
    }
}

/// One wheel's mounting geometry and rotational inertia.
#[derive(Clone, Copy, Debug)]
pub struct WheelDesc {
    /// Strut hardpoint in chassis local coordinates (raycast origin).
    pub attach: Vec3,
    /// Tire radius (m).
    pub radius: f32,
    /// Tire section width (m), used for visuals and contact patch estimates.
    pub width: f32,
    /// True for the front axle pair (indices 0 and 1).
    pub is_front: bool,
    /// Wheel + brake rotor rotational inertia (kg m^2).
    pub inertia: f32,
}

/// Raycast suspension parameters. Travel equals `rest_length` from full droop to full bump.
#[derive(Clone, Copy, Debug)]
pub struct SuspensionDesc {
    /// Maximum suspension extension from full bump to full droop (m).
    pub rest_length: f32,
    /// Linear spring rate at the wheel (N/m).
    pub spring_rate: f32,
    /// Hydraulic bump (compression) damping (N s/m) -- softer than rebound.
    pub bump_damping: f32,
    /// Hydraulic rebound (extension) damping (N s/m) -- stiffer than bump.
    pub rebound_damping: f32,
    /// Fraction of travel where the progressive bump stop starts engaging.
    pub bump_stop_start: f32,
    /// Bump-stop spring rate at full travel (N/m). The force is quadratic in the residual travel:
    /// `F = bump_stop_stiffness * over^2 / bump_len`.
    pub bump_stop_stiffness: f32,
    /// Front anti-roll bar stiffness (N/m per metre of left/right compression difference).
    pub anti_roll_front: f32,
    /// Rear anti-roll bar stiffness (N/m per metre of left/right compression difference).
    pub anti_roll_rear: f32,
}

impl SuspensionDesc {
    /// Linear static sag (m) for a corner supporting `corner_mass` kg.
    pub fn static_sag(&self, corner_mass: f32) -> f32 {
        if self.spring_rate > 1e-3 && corner_mass.is_finite() {
            (corner_mass * GRAVITY / self.spring_rate).max(0.0)
        } else {
            0.0
        }
    }
}

/// Pacejka Magic Formula shape factors and steering geometry limits.
#[derive(Clone, Copy, Debug)]
pub struct TireDesc {
    /// Lateral stiffness factor B.
    pub b_lat: f32,
    /// Lateral shape factor C.
    pub c_lat: f32,
    /// Lateral curvature factor E.
    pub e_lat: f32,
    /// Longitudinal stiffness factor B.
    pub b_long: f32,
    /// Longitudinal shape factor C.
    pub c_long: f32,
    /// Longitudinal curvature factor E.
    pub e_long: f32,
    /// Maximum front wheel steer angle at standstill (radians).
    pub max_steer_angle: f32,
    /// Speed (m/s) at which the steering limit has tapered to roughly half its low-speed authority.
    pub steer_taper_speed: f32,
    /// High-speed steering floor as a fraction of `max_steer_angle`.
    pub steer_high_speed_floor: f32,
}

/// Engine torque curve and inertia.
#[derive(Clone, Copy, Debug)]
pub struct EngineDesc {
    /// Idle engine speed (RPM).
    pub idle_rpm: f32,
    /// Redline (RPM).
    pub redline_rpm: f32,
    /// Peak torque (N m) reached at `peak_torque_rpm`.
    pub peak_torque: f32,
    /// Engine speed of peak torque (RPM).
    pub peak_torque_rpm: f32,
    /// Engine + flywheel rotational inertia (kg m^2), reflected through the gearbox.
    pub engine_inertia: f32,
    /// Peak engine-braking torque at redline with the throttle closed (N m).
    pub engine_braking: f32,
}

impl EngineDesc {
    /// Piecewise-linear torque curve `(rpm -> N m)` including a soft rev limiter.
    pub fn torque_at_rpm(&self, rpm: f32) -> f32 {
        if !rpm.is_finite() || !self.peak_torque.is_finite() || self.peak_torque <= 0.0 {
            return 0.0;
        }
        let idle = self.idle_rpm.max(1.0);
        let red = self.redline_rpm.max(idle + 100.0);
        let peak_rpm = self.peak_torque_rpm.clamp(idle + 50.0, red - 50.0);
        let anchors = [
            (idle, 0.55),
            ((idle + (peak_rpm - idle) * 0.30).min(red), 0.76),
            ((idle + (peak_rpm - idle) * 0.65).min(red), 0.90),
            (peak_rpm, 1.00),
            ((peak_rpm + (red - peak_rpm) * 0.45).min(red), 0.93),
            ((peak_rpm + (red - peak_rpm) * 0.80).min(red), 0.78),
            (red, 0.58),
        ];
        let r = rpm.clamp(idle, red);
        let mut scale = anchors[0].1;
        for w in anchors.windows(2) {
            let (r0, s0) = w[0];
            let (r1, s1) = w[1];
            if r <= r1 {
                let t = if (r1 - r0).abs() > 1e-4 { ((r - r0) / (r1 - r0)).clamp(0.0, 1.0) } else { 1.0 };
                scale = s0 + (s1 - s0) * t;
                break;
            }
            scale = s1;
        }
        // Soft rev limiter: fades the last few hundred RPM smoothly to zero.
        let band = (red * 0.06).max(120.0);
        let limiter = if rpm > red - band {
            1.0 - ((rpm - (red - band)) / band).clamp(0.0, 1.0).powi(2)
        } else {
            1.0
        };
        (self.peak_torque * scale * limiter).max(0.0)
    }
}

/// Automatic 6-speed gearbox, final drive, shift hysteresis and braking hardware.
#[derive(Clone, Copy, Debug)]
pub struct GearboxDesc {
    /// Forward gear ratios (gears 1..=6).
    pub ratios: [f32; 6],
    /// Reverse gear ratio magnitude.
    pub reverse_ratio: f32,
    /// Final drive ratio.
    pub final_drive: f32,
    /// Upshift RPM threshold.
    pub shift_up_rpm: f32,
    /// Downshift RPM threshold (hysteresis gap below `shift_up_rpm`).
    pub shift_down_rpm: f32,
    /// Shift duration with drive torque cut (seconds).
    pub shift_time: f32,
    /// Driveline efficiency.
    pub efficiency: f32,
    /// Total foot-brake torque capability at the wheels (N m).
    pub max_brake_torque: f32,
    /// Front brake torque bias (0..=1).
    pub front_brake_bias: f32,
    /// Handbrake torque applied to each rear wheel (N m).
    pub handbrake_torque: f32,
    /// Extra launch RPM built by the torque converter at full throttle from standstill.
    pub stall_rpm_gain: f32,
}

impl GearboxDesc {
    /// Signed total ratio for a gear code (`-1` = reverse, `0` = neutral, `1..=6` = forward gears).
    pub fn total_ratio(&self, gear: i32) -> f32 {
        let final_drive = if self.final_drive.is_finite() { self.final_drive.max(0.1) } else { 3.5 };
        match gear {
            -1 => -self.reverse_ratio.max(0.1) * final_drive,
            1..=6 => self.ratios[(gear - 1) as usize].max(0.1) * final_drive,
            _ => 0.0,
        }
    }
}

/// Complete vehicle specification.
#[derive(Clone, Copy, Debug)]
pub struct VehicleDesc {
    /// Human-readable preset name.
    pub name: &'static str,
    /// Chassis mass excluding wheels (kg).
    pub mass: f32,
    /// Chassis collision box half extents (m).
    pub chassis_half_extents: Vec3,
    /// Four wheels ordered front-left, front-right, rear-left, rear-right.
    pub wheels: [WheelDesc; 4],
    /// Raycast suspension tuning.
    pub suspension: SuspensionDesc,
    /// Tire Pacejka shape factors and steering limits.
    pub tire: TireDesc,
    /// Engine torque curve and inertia.
    pub engine: EngineDesc,
    /// Gearbox, differentials and brakes.
    pub gearbox: GearboxDesc,
    /// Drivetrain layout and torque split.
    pub drivetrain: DrivetrainKind,
    /// Aerodynamic drag area `Cd * A` (m^2).
    pub drag_area: f32,
    /// Aerodynamic downforce area `Cl * A` (m^2).
    pub downforce_area: f32,
    /// Air density (kg/m^3).
    pub air_density: f32,
}

impl VehicleDesc {
    /// Static ride height of the chassis origin above a flat ground plane (m).
    pub fn ride_height(&self) -> f32 {
        let corner = self.mass / 4.0;
        let sag = self.suspension.static_sag(corner);
        let attach_y = self.wheels.iter().map(|w| w.attach.y).sum::<f32>() / 4.0;
        let radius = self.wheels.iter().map(|w| w.radius).sum::<f32>() / 4.0;
        (radius + self.suspension.rest_length - sag - attach_y).max(0.05)
    }

    /// Track width between left and right wheel hardpoints (m).
    pub fn track_width(&self) -> f32 {
        let xl = self.wheels[0].attach.x.abs().max(self.wheels[2].attach.x.abs());
        let xr = self.wheels[1].attach.x.abs().max(self.wheels[3].attach.x.abs());
        (xl + xr).max(0.2)
    }

    /// Wheelbase between front and rear axles (m).
    pub fn wheelbase(&self) -> f32 {
        let zf = self.wheels.iter().filter(|w| w.is_front).map(|w| w.attach.z).sum::<f32>() / 2.0;
        let zr = self.wheels.iter().filter(|w| !w.is_front).map(|w| w.attach.z).sum::<f32>() / 2.0;
        (zf - zr).abs().max(0.4)
    }

    /// Front axle torque share.
    pub fn front_bias(&self) -> f32 {
        self.drivetrain.front_bias()
    }

    /// Number of driven wheels (2 for FWD/RWD, 4 for AWD).
    pub fn driven_wheel_count(&self) -> usize {
        if self.drivetrain.drives_front() && self.drivetrain.drives_rear() {
            4
        } else {
            2
        }
    }

    /// Calibrated heavy off-road truck: long travel, soft springs, AWD 45/55, high-profile all-terrain tires.
    pub fn offroad_truck() -> Self {
        let mass = 2150.0;
        let attach_y = -0.18;
        let radius = 0.42;
        let half_track = 0.88;
        let half_wb = 1.42;
        let wheel = |x: f32, front: bool| WheelDesc {
            attach: Vec3::new(x, attach_y, if front { -half_wb } else { half_wb }),
            radius,
            width: 0.30,
            is_front: front,
            inertia: 1.6,
        };
        Self {
            name: "offroad_truck",
            mass,
            chassis_half_extents: Vec3::new(0.88, 0.16, 1.42),
            wheels: [wheel(-half_track, true), wheel(half_track, true), wheel(-half_track, false), wheel(half_track, false)],
            suspension: SuspensionDesc {
                rest_length: 0.38,
                spring_rate: 40000.0,
                bump_damping: 3500.0,
                rebound_damping: 6800.0,
                bump_stop_start: 0.85,
                bump_stop_stiffness: 220000.0,
                anti_roll_front: 26000.0,
                anti_roll_rear: 20000.0,
            },
            tire: TireDesc {
                b_lat: 7.2,
                c_lat: 1.45,
                e_lat: 0.85,
                b_long: 10.5,
                c_long: 1.60,
                e_long: 0.75,
                max_steer_angle: 0.52,
                steer_taper_speed: 14.0,
                steer_high_speed_floor: 0.35,
            },
            engine: EngineDesc {
                idle_rpm: 900.0,
                redline_rpm: 7200.0,
                peak_torque: 560.0,
                peak_torque_rpm: 4000.0,
                engine_inertia: 0.28,
                engine_braking: 95.0,
            },
            gearbox: GearboxDesc {
                ratios: [3.40, 2.15, 1.50, 1.10, 0.86, 0.68],
                reverse_ratio: 3.20,
                final_drive: 3.70,
                shift_up_rpm: 5900.0,
                shift_down_rpm: 2450.0,
                shift_time: 0.12,
                efficiency: 0.90,
                max_brake_torque: 9000.0,
                front_brake_bias: 0.62,
                handbrake_torque: 13000.0,
                stall_rpm_gain: 1500.0,
            },
            drivetrain: DrivetrainKind::Awd { front_bias: 0.45 },
            drag_area: 1.05,
            downforce_area: 0.35,
            air_density: 1.225,
        }
    }

    /// Calibrated rally coupe: crisp mid travel, AWD 40/60, punchy turbo torque curve, responsive drift balance.
    pub fn rally_coupe() -> Self {
        let mass = 1350.0;
        let attach_y = -0.15;
        let radius = 0.34;
        let half_track = 0.78;
        let half_wb = 1.28;
        let wheel = |x: f32, front: bool| WheelDesc {
            attach: Vec3::new(x, attach_y, if front { -half_wb } else { half_wb }),
            radius,
            width: 0.24,
            is_front: front,
            inertia: 1.0,
        };
        Self {
            name: "rally_coupe",
            mass,
            chassis_half_extents: Vec3::new(0.78, 0.14, 1.28),
            wheels: [wheel(-half_track, true), wheel(half_track, true), wheel(-half_track, false), wheel(half_track, false)],
            suspension: SuspensionDesc {
                rest_length: 0.24,
                spring_rate: 44000.0,
                bump_damping: 2800.0,
                rebound_damping: 5600.0,
                bump_stop_start: 0.85,
                bump_stop_stiffness: 280000.0,
                anti_roll_front: 26000.0,
                anti_roll_rear: 22000.0,
            },
            tire: TireDesc {
                b_lat: 9.2,
                c_lat: 1.55,
                e_lat: 0.90,
                b_long: 12.0,
                c_long: 1.65,
                e_long: 0.85,
                max_steer_angle: 0.58,
                steer_taper_speed: 15.0,
                steer_high_speed_floor: 0.32,
            },
            engine: EngineDesc {
                idle_rpm: 900.0,
                redline_rpm: 7200.0,
                peak_torque: 400.0,
                peak_torque_rpm: 4000.0,
                engine_inertia: 0.20,
                engine_braking: 65.0,
            },
            gearbox: GearboxDesc {
                ratios: [3.25, 2.10, 1.48, 1.10, 0.86, 0.70],
                reverse_ratio: 3.10,
                final_drive: 3.90,
                shift_up_rpm: 5900.0,
                shift_down_rpm: 2500.0,
                shift_time: 0.12,
                efficiency: 0.90,
                max_brake_torque: 7200.0,
                front_brake_bias: 0.62,
                handbrake_torque: 10500.0,
                stall_rpm_gain: 1700.0,
            },
            drivetrain: DrivetrainKind::Awd { front_bias: 0.40 },
            drag_area: 0.68,
            downforce_area: 0.55,
            air_density: 1.225,
        }
    }

    /// Calibrated lightweight desert/dune buggy: RWD, long lively travel, snappy steering.
    pub fn buggy() -> Self {
        let mass = 980.0;
        let attach_y = -0.16;
        let radius = 0.36;
        let half_track = 0.84;
        let half_wb = 1.25;
        let wheel = |x: f32, front: bool| WheelDesc {
            attach: Vec3::new(x, attach_y, if front { -half_wb } else { half_wb }),
            radius,
            width: 0.26,
            is_front: front,
            inertia: 0.9,
        };
        Self {
            name: "buggy",
            mass,
            chassis_half_extents: Vec3::new(0.78, 0.14, 1.24),
            wheels: [wheel(-half_track, true), wheel(half_track, true), wheel(-half_track, false), wheel(half_track, false)],
            suspension: SuspensionDesc {
                rest_length: 0.30,
                spring_rate: 23000.0,
                bump_damping: 1600.0,
                rebound_damping: 3300.0,
                bump_stop_start: 0.84,
                bump_stop_stiffness: 150000.0,
                anti_roll_front: 15000.0,
                anti_roll_rear: 12000.0,
            },
            tire: TireDesc {
                b_lat: 8.0,
                c_lat: 1.50,
                e_lat: 0.85,
                b_long: 11.0,
                c_long: 1.60,
                e_long: 0.80,
                max_steer_angle: 0.60,
                steer_taper_speed: 13.0,
                steer_high_speed_floor: 0.30,
            },
            engine: EngineDesc {
                idle_rpm: 900.0,
                redline_rpm: 7200.0,
                peak_torque: 290.0,
                peak_torque_rpm: 4000.0,
                engine_inertia: 0.14,
                engine_braking: 42.0,
            },
            gearbox: GearboxDesc {
                ratios: [3.10, 2.00, 1.40, 1.05, 0.84, 0.68],
                reverse_ratio: 3.00,
                final_drive: 3.80,
                shift_up_rpm: 5900.0,
                shift_down_rpm: 2500.0,
                shift_time: 0.12,
                efficiency: 0.90,
                max_brake_torque: 4600.0,
                front_brake_bias: 0.60,
                handbrake_torque: 7000.0,
                stall_rpm_gain: 1600.0,
            },
            drivetrain: DrivetrainKind::Rwd,
            drag_area: 0.78,
            downforce_area: 0.20,
            air_density: 1.225,
        }
    }
}
