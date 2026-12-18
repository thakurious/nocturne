//! Multi-class vehicle archetype library: nine calibrated road/utility archetypes spanning a
//! compact hatchback up to a heavy freight truck and a cyber hypercar.
//!
//! Each archetype bundles a complete physics [`VehicleDesc`] plus gameplay/AI-facing metadata
//! (top speed, 0-100 estimate, comfortable braking deceleration, minimum turn radius, body-roll
//! gain), interior/cockpit anchor points, door hinge pivots, steering wheel placement and the id of
//! its matching parametric engine sound profile. Nothing here is tied to a game or mesh.

use crate::config::{
    DrivetrainKind, EngineDesc, GearboxDesc, SuspensionDesc, TireDesc, VehicleDesc, WheelDesc,
};
use glam::Vec3;

/// The nine road and utility vehicle classes covered by the archetype library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleClass {
    LuxurySedan,
    CyberHypercar,
    MuscleCoupe,
    CorpInterceptor,
    CityTaxi,
    CompactHatchback,
    UrbanSuv,
    DeliveryVan,
    HeavyFreightTruck,
}

impl VehicleClass {
    /// Stable lowercase identifier for save data, config lookup and debugging.
    pub fn id(self) -> &'static str {
        match self {
            VehicleClass::LuxurySedan => "luxury_sedan",
            VehicleClass::CyberHypercar => "cyber_hypercar",
            VehicleClass::MuscleCoupe => "muscle_coupe",
            VehicleClass::CorpInterceptor => "corp_interceptor",
            VehicleClass::CityTaxi => "city_taxi",
            VehicleClass::CompactHatchback => "compact_hatchback",
            VehicleClass::UrbanSuv => "urban_suv",
            VehicleClass::DeliveryVan => "delivery_van",
            VehicleClass::HeavyFreightTruck => "heavy_freight_truck",
        }
    }

    /// All classes in a fixed deterministic order.
    pub const fn all() -> [VehicleClass; 9] {
        [
            VehicleClass::LuxurySedan,
            VehicleClass::CyberHypercar,
            VehicleClass::MuscleCoupe,
            VehicleClass::CorpInterceptor,
            VehicleClass::CityTaxi,
            VehicleClass::CompactHatchback,
            VehicleClass::UrbanSuv,
            VehicleClass::DeliveryVan,
            VehicleClass::HeavyFreightTruck,
        ]
    }
}

/// Complete calibrated vehicle archetype.
#[derive(Clone, Copy, Debug)]
pub struct VehicleArchetype {
    /// Archetype class.
    pub class: VehicleClass,
    /// Human-readable archetype name.
    pub name: &'static str,
    /// Complete raycast/Pacejka/drivetrain physics specification.
    pub desc: VehicleDesc,
    /// Calibrated top speed in km/h.
    pub top_speed_kmh: f32,
    /// Calibrated 0-100 km/h acceleration time in seconds.
    pub accel_0_100_s: f32,
    /// Comfortable steady deceleration used by AI traffic planning (m/s^2).
    pub comfortable_decel_mps2: f32,
    /// Minimum low-speed turning radius at full lock (m).
    pub min_turn_radius_m: f32,
    /// Body-roll gain in radians of roll per g of lateral acceleration.
    pub body_roll_gain: f32,
    /// Driver eye position in chassis-local coordinates (metres).
    pub driver_eye_local: Vec3,
    /// Door hinge pivots in chassis-local coordinates ordered `[FL, FR, RL, RR]`.
    pub door_hinges_local: [Vec3; 4],
    /// Steering wheel hub position in chassis-local coordinates.
    pub steering_wheel_local: Vec3,
    /// Steering column tilt in radians (positive tilts the rim upward).
    pub steering_column_pitch_rad: f32,
    /// Identifier of the matching parametric engine sound profile ("luxury_v8_hybrid", ...).
    pub sound_profile_id: &'static str,
}

impl VehicleArchetype {
    /// Look up the calibrated archetype for a class.
    pub fn for_class(class: VehicleClass) -> VehicleArchetype {
        match class {
            VehicleClass::LuxurySedan => luxury_sedan(),
            VehicleClass::CyberHypercar => cyber_hypercar(),
            VehicleClass::MuscleCoupe => muscle_coupe(),
            VehicleClass::CorpInterceptor => corp_interceptor(),
            VehicleClass::CityTaxi => city_taxi(),
            VehicleClass::CompactHatchback => compact_hatchback(),
            VehicleClass::UrbanSuv => urban_suv(),
            VehicleClass::DeliveryVan => delivery_van(),
            VehicleClass::HeavyFreightTruck => heavy_freight_truck(),
        }
    }

    /// All nine archetypes in a fixed deterministic order (matches [`VehicleClass::all`]).
    pub fn all() -> [VehicleArchetype; 9] {
        let classes = VehicleClass::all();
        [
            Self::for_class(classes[0]),
            Self::for_class(classes[1]),
            Self::for_class(classes[2]),
            Self::for_class(classes[3]),
            Self::for_class(classes[4]),
            Self::for_class(classes[5]),
            Self::for_class(classes[6]),
            Self::for_class(classes[7]),
            Self::for_class(classes[8]),
        ]
    }
}

fn wheel(x: f32, y: f32, z: f32, front: bool, radius: f32, width: f32, inertia: f32) -> WheelDesc {
    WheelDesc { attach: Vec3::new(x, y, z), radius, width, is_front: front, inertia }
}

#[allow(clippy::too_many_arguments)]
fn make_desc(
    name: &'static str,
    mass: f32,
    chassis_half_extents: Vec3,
    half_wb: f32,
    half_track: f32,
    attach_y: f32,
    radius: f32,
    width: f32,
    wheel_inertia: f32,
    rest_length: f32,
    spring_rate: f32,
    tire: TireDesc,
    engine: EngineDesc,
    gearbox: GearboxDesc,
    drivetrain: DrivetrainKind,
    drag_area: f32,
    downforce_area: f32,
) -> VehicleDesc {
    let corner_mass = (mass * 0.25).max(1.0);
    let c_crit = 2.0 * (spring_rate * corner_mass).sqrt();
    let suspension = SuspensionDesc {
        rest_length,
        spring_rate,
        bump_damping: 0.36 * c_crit,
        rebound_damping: 0.72 * c_crit,
        bump_stop_start: 0.85,
        bump_stop_stiffness: spring_rate * 6.2,
        anti_roll_front: spring_rate * 0.60,
        anti_roll_rear: spring_rate * 0.50,
    };
    VehicleDesc {
        name,
        mass,
        chassis_half_extents,
        wheels: [
            wheel(-half_track, attach_y, -half_wb, true, radius, width, wheel_inertia),
            wheel(half_track, attach_y, -half_wb, true, radius, width, wheel_inertia),
            wheel(-half_track, attach_y, half_wb, false, radius, width, wheel_inertia),
            wheel(half_track, attach_y, half_wb, false, radius, width, wheel_inertia),
        ],
        suspension,
        tire,
        engine,
        gearbox,
        drivetrain,
        drag_area,
        downforce_area,
        air_density: 1.225,
    }
}

fn tire(
    b_lat: f32,
    c_lat: f32,
    b_long: f32,
    max_steer_angle: f32,
    steer_taper_speed: f32,
    steer_high_speed_floor: f32,
) -> TireDesc {
    TireDesc {
        b_lat,
        c_lat,
        e_lat: 0.88,
        b_long,
        c_long: 1.62,
        e_long: 0.82,
        max_steer_angle,
        steer_taper_speed,
        steer_high_speed_floor,
    }
}

fn engine(idle: f32, redline: f32, peak_torque: f32, peak_rpm: f32, inertia: f32, braking: f32) -> EngineDesc {
    EngineDesc { idle_rpm: idle, redline_rpm: redline, peak_torque, peak_torque_rpm: peak_rpm, engine_inertia: inertia, engine_braking: braking }
}

fn gearbox(
    ratios: [f32; 6],
    reverse: f32,
    final_drive: f32,
    shift_up: f32,
    shift_down: f32,
    efficiency: f32,
    max_brake: f32,
    handbrake: f32,
    stall_gain: f32,
) -> GearboxDesc {
    GearboxDesc {
        ratios,
        reverse_ratio: reverse,
        final_drive,
        shift_up_rpm: shift_up,
        shift_down_rpm: shift_down,
        shift_time: 0.14,
        efficiency,
        max_brake_torque: max_brake,
        front_brake_bias: 0.64,
        handbrake_torque: handbrake,
        stall_rpm_gain: stall_gain,
    }
}

fn luxury_sedan() -> VehicleArchetype {
    let desc = make_desc(
        "luxury_sedan",
        1880.0,
        Vec3::new(0.94, 0.28, 2.45),
        1.52,
        0.83,
        -0.16,
        0.345,
        0.25,
        1.25,
        0.27,
        48000.0,
        tire(8.2, 1.50, 10.8, 0.56, 15.0, 0.34),
        engine(650.0, 6500.0, 520.0, 4200.0, 0.24, 72.0),
        gearbox([3.60, 2.35, 1.68, 1.28, 1.02, 0.84], 3.40, 3.90, 5600.0, 2200.0, 0.89, 10800.0, 12000.0, 1350.0),
        DrivetrainKind::Awd { front_bias: 0.35 },
        0.78,
        0.32,
    );
    VehicleArchetype {
        class: VehicleClass::LuxurySedan,
        name: "luxury_sedan",
        desc,
        top_speed_kmh: 250.0,
        accel_0_100_s: 5.4,
        comfortable_decel_mps2: 3.6,
        min_turn_radius_m: 5.6,
        body_roll_gain: 0.055,
        driver_eye_local: Vec3::new(-0.36, 0.56, -0.05),
        door_hinges_local: [
            Vec3::new(-0.95, 0.12, -0.78),
            Vec3::new(0.95, 0.12, -0.78),
            Vec3::new(-0.95, 0.12, 0.44),
            Vec3::new(0.95, 0.12, 0.44),
        ],
        steering_wheel_local: Vec3::new(-0.36, 0.40, -0.52),
        steering_column_pitch_rad: 0.36,
        sound_profile_id: "luxury_v8_hybrid",
    }
}

fn cyber_hypercar() -> VehicleArchetype {
    let desc = make_desc(
        "cyber_hypercar",
        1420.0,
        Vec3::new(1.01, 0.22, 2.28),
        1.42,
        0.90,
        -0.13,
        0.355,
        0.32,
        1.15,
        0.15,
        62000.0,
        tire(10.8, 1.55, 14.0, 0.50, 17.0, 0.30),
        engine(1000.0, 8500.0, 820.0, 5600.0, 0.16, 82.0),
        gearbox([3.40, 2.15, 1.55, 1.20, 0.99, 0.89], 3.20, 4.00, 7900.0, 3100.0, 0.91, 12500.0, 14000.0, 1100.0),
        DrivetrainKind::Awd { front_bias: 0.32 },
        0.62,
        1.15,
    );
    VehicleArchetype {
        class: VehicleClass::CyberHypercar,
        name: "cyber_hypercar",
        desc,
        top_speed_kmh: 310.0,
        accel_0_100_s: 2.4,
        comfortable_decel_mps2: 4.0,
        min_turn_radius_m: 5.1,
        body_roll_gain: 0.025,
        driver_eye_local: Vec3::new(-0.34, 0.42, -0.08),
        door_hinges_local: [
            Vec3::new(-1.00, 0.03, -0.70),
            Vec3::new(1.00, 0.03, -0.70),
            Vec3::new(-1.00, 0.03, 0.58),
            Vec3::new(1.00, 0.03, 0.58),
        ],
        steering_wheel_local: Vec3::new(-0.34, 0.26, -0.54),
        steering_column_pitch_rad: 0.22,
        sound_profile_id: "hypercar_v10",
    }
}

fn muscle_coupe() -> VehicleArchetype {
    let desc = make_desc(
        "muscle_coupe",
        1680.0,
        Vec3::new(0.95, 0.26, 2.42),
        1.48,
        0.86,
        -0.16,
        0.355,
        0.29,
        1.35,
        0.25,
        46000.0,
        tire(8.0, 1.48, 11.8, 0.54, 14.0, 0.30),
        engine(750.0, 6400.0, 560.0, 4400.0, 0.26, 78.0),
        gearbox([3.30, 2.15, 1.55, 1.20, 0.98, 0.85], 3.20, 3.80, 5500.0, 2200.0, 0.88, 9800.0, 13000.0, 1600.0),
        DrivetrainKind::Rwd,
        0.78,
        0.25,
    );
    VehicleArchetype {
        class: VehicleClass::MuscleCoupe,
        name: "muscle_coupe",
        desc,
        top_speed_kmh: 255.0,
        accel_0_100_s: 4.4,
        comfortable_decel_mps2: 3.3,
        min_turn_radius_m: 5.7,
        body_roll_gain: 0.060,
        driver_eye_local: Vec3::new(-0.37, 0.52, 0.02),
        door_hinges_local: [
            Vec3::new(-0.96, 0.10, -0.72),
            Vec3::new(0.96, 0.10, -0.72),
            Vec3::new(-0.96, 0.10, 0.52),
            Vec3::new(0.96, 0.10, 0.52),
        ],
        steering_wheel_local: Vec3::new(-0.37, 0.38, -0.50),
        steering_column_pitch_rad: 0.42,
        sound_profile_id: "muscle_v8",
    }
}

fn corp_interceptor() -> VehicleArchetype {
    let desc = make_desc(
        "corp_interceptor",
        1720.0,
        Vec3::new(0.97, 0.25, 2.44),
        1.50,
        0.86,
        -0.15,
        0.345,
        0.27,
        1.30,
        0.22,
        54000.0,
        tire(9.2, 1.52, 12.2, 0.54, 16.0, 0.32),
        engine(850.0, 6800.0, 560.0, 4800.0, 0.21, 74.0),
        gearbox([3.50, 2.25, 1.58, 1.20, 0.98, 0.85], 3.30, 3.80, 6100.0, 2400.0, 0.90, 11200.0, 13500.0, 1450.0),
        DrivetrainKind::Awd { front_bias: 0.38 },
        0.72,
        0.45,
    );
    VehicleArchetype {
        class: VehicleClass::CorpInterceptor,
        name: "corp_interceptor",
        desc,
        top_speed_kmh: 265.0,
        accel_0_100_s: 4.1,
        comfortable_decel_mps2: 3.8,
        min_turn_radius_m: 5.3,
        body_roll_gain: 0.045,
        driver_eye_local: Vec3::new(-0.36, 0.52, -0.02),
        door_hinges_local: [
            Vec3::new(-0.98, 0.10, -0.76),
            Vec3::new(0.98, 0.10, -0.76),
            Vec3::new(-0.98, 0.10, 0.46),
            Vec3::new(0.98, 0.10, 0.46),
        ],
        steering_wheel_local: Vec3::new(-0.36, 0.38, -0.52),
        steering_column_pitch_rad: 0.34,
        sound_profile_id: "interceptor_turbo_v6",
    }
}

fn city_taxi() -> VehicleArchetype {
    let desc = make_desc(
        "city_taxi",
        1620.0,
        Vec3::new(0.92, 0.29, 2.32),
        1.43,
        0.80,
        -0.15,
        0.32,
        0.23,
        1.15,
        0.27,
        41000.0,
        tire(8.6, 1.50, 10.6, 0.58, 14.0, 0.36),
        engine(900.0, 6000.0, 260.0, 3000.0, 0.20, 48.0),
        gearbox([3.90, 2.50, 1.75, 1.32, 1.05, 0.89], 3.70, 4.00, 5400.0, 2100.0, 0.89, 9400.0, 11000.0, 900.0),
        DrivetrainKind::Fwd,
        0.72,
        0.15,
    );
    VehicleArchetype {
        class: VehicleClass::CityTaxi,
        name: "city_taxi",
        desc,
        top_speed_kmh: 200.0,
        accel_0_100_s: 8.9,
        comfortable_decel_mps2: 3.0,
        min_turn_radius_m: 5.4,
        body_roll_gain: 0.080,
        driver_eye_local: Vec3::new(-0.35, 0.56, -0.10),
        door_hinges_local: [
            Vec3::new(-0.93, 0.10, -0.74),
            Vec3::new(0.93, 0.10, -0.74),
            Vec3::new(-0.93, 0.10, 0.52),
            Vec3::new(0.93, 0.10, 0.52),
        ],
        steering_wheel_local: Vec3::new(-0.35, 0.38, -0.50),
        steering_column_pitch_rad: 0.38,
        sound_profile_id: "ev_magrail_whine",
    }
}

fn compact_hatchback() -> VehicleArchetype {
    let desc = make_desc(
        "compact_hatchback",
        1150.0,
        Vec3::new(0.82, 0.25, 1.92),
        1.23,
        0.72,
        -0.14,
        0.31,
        0.20,
        0.95,
        0.24,
        34000.0,
        tire(8.4, 1.48, 10.4, 0.60, 13.0, 0.38),
        engine(850.0, 6200.0, 220.0, 3800.0, 0.13, 38.0),
        gearbox([3.80, 2.40, 1.65, 1.25, 1.02, 0.94], 3.60, 4.60, 5400.0, 2100.0, 0.90, 6600.0, 8000.0, 1300.0),
        DrivetrainKind::Fwd,
        0.68,
        0.12,
    );
    VehicleArchetype {
        class: VehicleClass::CompactHatchback,
        name: "compact_hatchback",
        desc,
        top_speed_kmh: 165.0,
        accel_0_100_s: 9.8,
        comfortable_decel_mps2: 3.4,
        min_turn_radius_m: 5.2,
        body_roll_gain: 0.075,
        driver_eye_local: Vec3::new(-0.31, 0.48, -0.08),
        door_hinges_local: [
            Vec3::new(-0.84, 0.08, -0.62),
            Vec3::new(0.84, 0.08, -0.62),
            Vec3::new(-0.84, 0.08, 0.46),
            Vec3::new(0.84, 0.08, 0.46),
        ],
        steering_wheel_local: Vec3::new(-0.31, 0.34, -0.42),
        steering_column_pitch_rad: 0.40,
        sound_profile_id: "compact_i4",
    }
}

fn urban_suv() -> VehicleArchetype {
    let desc = make_desc(
        "urban_suv",
        2060.0,
        Vec3::new(0.97, 0.34, 2.40),
        1.48,
        0.86,
        -0.20,
        0.36,
        0.25,
        1.45,
        0.32,
        48000.0,
        tire(7.8, 1.46, 10.6, 0.56, 14.0, 0.36),
        engine(750.0, 5600.0, 380.0, 3600.0, 0.22, 58.0),
        gearbox([4.30, 2.80, 1.90, 1.42, 1.13, 0.98], 4.00, 4.10, 4900.0, 2000.0, 0.89, 10400.0, 12500.0, 1400.0),
        DrivetrainKind::Awd { front_bias: 0.42 },
        1.18,
        0.22,
    );
    VehicleArchetype {
        class: VehicleClass::UrbanSuv,
        name: "urban_suv",
        desc,
        top_speed_kmh: 185.0,
        accel_0_100_s: 10.6,
        comfortable_decel_mps2: 3.1,
        min_turn_radius_m: 5.8,
        body_roll_gain: 0.095,
        driver_eye_local: Vec3::new(-0.37, 0.66, -0.12),
        door_hinges_local: [
            Vec3::new(-0.98, 0.18, -0.82),
            Vec3::new(0.98, 0.18, -0.82),
            Vec3::new(-0.98, 0.18, 0.52),
            Vec3::new(0.98, 0.18, 0.52),
        ],
        steering_wheel_local: Vec3::new(-0.37, 0.46, -0.55),
        steering_column_pitch_rad: 0.44,
        sound_profile_id: "commuter_v6",
    }
}

fn delivery_van() -> VehicleArchetype {
    let desc = make_desc(
        "delivery_van",
        2860.0,
        Vec3::new(1.04, 0.48, 2.86),
        1.72,
        0.92,
        -0.20,
        0.37,
        0.24,
        1.85,
        0.30,
        56000.0,
        tire(7.4, 1.46, 10.0, 0.54, 12.0, 0.40),
        engine(750.0, 4000.0, 450.0, 2400.0, 0.32, 78.0),
        gearbox([4.20, 2.80, 1.95, 1.45, 1.12, 0.90], 4.00, 4.20, 3400.0, 1600.0, 0.88, 12800.0, 15000.0, 1100.0),
        DrivetrainKind::Rwd,
        1.90,
        0.10,
    );
    VehicleArchetype {
        class: VehicleClass::DeliveryVan,
        name: "delivery_van",
        desc,
        top_speed_kmh: 145.0,
        accel_0_100_s: 14.5,
        comfortable_decel_mps2: 2.8,
        min_turn_radius_m: 6.4,
        body_roll_gain: 0.11,
        driver_eye_local: Vec3::new(-0.40, 0.88, -1.28),
        door_hinges_local: [
            Vec3::new(-1.05, 0.24, -1.48),
            Vec3::new(1.05, 0.24, -1.48),
            Vec3::new(-1.05, 0.24, 0.12),
            Vec3::new(1.05, 0.24, 0.12),
        ],
        steering_wheel_local: Vec3::new(-0.40, 0.70, -1.22),
        steering_column_pitch_rad: 0.52,
        sound_profile_id: "diesel_van",
    }
}

fn heavy_freight_truck() -> VehicleArchetype {
    let desc = make_desc(
        "heavy_freight_truck",
        14200.0,
        Vec3::new(1.16, 0.72, 3.55),
        2.10,
        1.04,
        -0.26,
        0.52,
        0.34,
        4.20,
        0.26,
        115000.0,
        tire(6.8, 1.45, 9.6, 0.52, 9.0, 0.42),
        engine(600.0, 2200.0, 2400.0, 1250.0, 1.25, 320.0),
        gearbox([5.40, 3.80, 2.70, 1.90, 1.32, 0.94], 4.80, 4.10, 1850.0, 900.0, 0.85, 46000.0, 52000.0, 500.0),
        DrivetrainKind::Rwd,
        6.00,
        0.05,
    );
    VehicleArchetype {
        class: VehicleClass::HeavyFreightTruck,
        name: "heavy_freight_truck",
        desc,
        top_speed_kmh: 110.0,
        accel_0_100_s: 22.0,
        comfortable_decel_mps2: 2.2,
        min_turn_radius_m: 8.8,
        body_roll_gain: 0.14,
        driver_eye_local: Vec3::new(-0.44, 1.08, -1.55),
        door_hinges_local: [
            Vec3::new(-1.17, 0.26, -2.22),
            Vec3::new(1.17, 0.26, -2.22),
            Vec3::new(-1.17, 0.26, -0.10),
            Vec3::new(1.17, 0.26, -0.10),
        ],
        steering_wheel_local: Vec3::new(-0.44, 0.90, -1.48),
        steering_column_pitch_rad: 0.60,
        sound_profile_id: "heavy_freight_diesel",
    }
}
