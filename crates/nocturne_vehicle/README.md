# nocturne_vehicle

Physically authentic raycast-suspension vehicle dynamics crate for Nocturne: wheel-radius sphere-cast
suspension with a multi-point wheel-arc fallback, load-sensitive Pacejka Magic Formula tires with a
combined-slip friction ellipse and surface/weather grip scaling, a torque-curve engine with a 6-speed
automatic gearbox and differentials, selectable arcade-sim vs raw-sim driver assists (ABS/TCS/ESC,
counter-steer assist, steering smoothing), audio/FX telemetry, per-wheel ground-track stamps, a
velocity-blended reversing-aware chase camera and a live proving-ground showcase. It is fully decoupled
from any specific game, mesh or renderer scene.

Depends on (workspace crates only, no third-party physics/audio engines):
`nocturne_core`, `nocturne_physics` (Rapier 0.36.1 backend with deterministic `Heightfield`
raycasts), `nocturne_gameplay` (`SpringArmCamera`, `CameraShake`, `StaticProbe`) and
`nocturne_render::Camera` plus `nocturne_render::GroundTrackStamp` (public camera/track stamp types).

## Coordinate and Unit Conventions

- Right-handed, **+Y up**, **-Z forward**, **+X right**; metres, kilograms, seconds, radians.
- Chassis origin is the centre of mass; wheel hardpoints are local positions ordered
  `[FL, FR, RL, RR]` (`0 = front-left`, `1 = front-right`, `2 = rear-left`, `3 = rear-right`).
- Positive `VehicleInput::steer` steers **right**; positive internal Ackermann `steer_angle` is
  also right. Wheel `spin_angle` increases as the wheel rolls forward.
- `WheelState::slip_angle` and `steer_angle` are in radians, `skid_intensity` is in `0..=1`, and
  `compression` is metres from full droop (`0`) to full bump (`rest_length`).
- Fixed simulation tick is `nocturne_core::SIM_DT` (`1/60 s`); the vehicle is deterministic from
  inputs and spawn state.

## Module Map

| Module | Responsibility |
|---|---|
| `config.rs` | `VehicleDesc`, `WheelDesc`, `SuspensionDesc`, `TireDesc`, `EngineDesc`, `GearboxDesc`, `DrivetrainKind`, `AssistConfig` and the calibrated presets `offroad_truck`, `rally_coupe`, `buggy`. |
| `suspension.rs` | Wheel-radius sphere-cast suspension strut (plus 3-ray longitudinal arc fallback), chassis exclusion, asymmetric bump/rebound damping, progressive quadratic bump stop, front/rear anti-roll bars. |
| `tire.rs` | Pacejka Magic Formula lateral/longitudinal forces, low-speed `sqrt(v_long^2 + eps^2)` regularization, combined-slip friction ellipse, `SurfaceKind` grip table, tire load sensitivity and weather grip scaling. |
| `drivetrain.rs` | Piecewise-linear engine torque curve with soft rev limiter, automatic 6-speed + Reverse/Neutral gearbox with shift hysteresis, differential split, Ackermann steering, ABS modulation, traction-control torque trimming and aero drag/downforce. |
| `controller.rs` | `Vehicle` runtime body, `VehicleInput`, `VehicleTelemetry`, assist steering/yaw logic, force/torque integration into `PhysicsWorld`, cached pose, `wheel_world_pose`, grounding, `SkidEvent` and `ground_track_stamps()` emission. |
| `archetypes.rs` | Nine engine-generic road/utility `VehicleClass` archetypes (`LuxurySedan`, `CyberHypercar`, `MuscleCoupe`, `CorpInterceptor`, `CityTaxi`, `CompactHatchback`, `UrbanSuv`, `DeliveryVan`, `HeavyFreightTruck`) bundling calibrated `VehicleDesc`, top speed/acceleration/turn/roll metadata, interior anchors and door/steering hinge points. |
| `articulation.rs` | `VehicleArticulation`: spring-damped four-door hinges (`0..=1.08 rad`) with latch events, driver enter/exit state machine, auto-close above 12 km/h, multi-turn steering wheel tracking, brake/reverse/turn/hazard lamps and emergency strobe phase. |
| `camera.rs` | `VehicleCameraRig` built on `SpringArmCamera` + `CameraShake`: third-person look-ahead chase yaw, smooth reverse flip, 60°→74° speed FOV, landing/bump shake and `StaticProbe` pull-in, plus `FpsCockpit` / `Hood` modes with `CockpitCameraConfig`, apex look, acceleration pitch, road bob and clamped free look. |

## Types and Functions

| Item | Purpose |
|---|---|
| `VehicleDesc` | Complete data-driven vehicle specification including mass, chassis box, wheels, suspension, tire, engine, gearbox and drivetrain. |
| `WheelDesc` | Single wheel mounting geometry, radius/width, front-axle flag and rotational inertia. |
| `SuspensionDesc` | Max travel, spring rate, asymmetric bump/rebound damping, bump-stop start/rate and anti-roll stiffness. |
| `TireDesc` | Pacejka B/C/E longitudinal and lateral shape factors, max steer angle, speed taper and high-speed floor. |
| `EngineDesc` | Idle/redline RPM, peak torque and RPM, engine inertia and engine-braking torque. |
| `GearboxDesc` | Six forward ratios, reverse ratio, final drive, shift-up/down RPM thresholds, shift time, brake torque/bias and handbrake torque. |
| `DrivetrainKind` | `Fwd`, `Rwd`, or `Awd { front_bias }` differential torque split. |
| `AssistConfig` | Driver assists: `abs`, `tcs`, `esc_strength`, `countersteer_assist`, `steer_smoothing_rate` with `arcade_sim()` and `simulation()` presets. |
| `AssistConfig::arcade_sim` | Forza-style arcade feel: smooth steering, gentler drift counter-steer/ESC and traction control. |
| `AssistConfig::simulation` | Raw Dirt-Rally-style simulation feel: minimal intervention, near-direct steering. |
| `AssistConfig::sanitized` | Clamp assist strengths and steering smoothing rate to finite valid ranges. |
| `VehicleTelemetry` | Per-tick audio/FX telemetry: `rpm_norm`, `throttle_load`, `gear`, `turbo_boost`, `shift_impulse`, `max_skid_intensity`, `suspension_impact_speed`. |
| `GRAVITY` | Standard gravity used for static sag calibration (`9.81 m/s²`). |
| `VehicleInput` | Driver command: `throttle`, `brake`, `steer` in `-1..=1` (steer `+` = right), and `handbrake`. |
| `Vehicle` | Runtime vehicle bound to a `PhysicsWorld` chassis body with drivetrain, wheel states, pose, assists, weather grip scale and skid events. |
| `SkidEvent` | Grounded-wheel skid report `pos`, `surface`, `intensity` for smoke, audio and ground tracks. |
| `WheelState` | Per-wheel slip ratio, slip angle, skid intensity, contact point/normal/surface, compression, spin/steer angles and suspension force breakdown. |
| `SurfaceGrip` | Surface grip entry: lateral/longitudinal friction, lateral stiffness scale, rolling resistance and skid gain. |
| `SuspensionForces` | Spring, damper, bump-stop, anti-roll and clamped total suspension force for one wheel. |
| `WheelContact` | Result of a grounded sphere-cast wheel query: compression, contact point/normal/surface and wheel centre. |
| `TireResult` | Clamped combined-slip forces plus signed slip ratio/angle and skid intensity. |
| `Drivetrain` | Engine/gearbox runtime state: gear, RPM, shift timers, reverse/neutral timers, per-wheel ABS and TCS factors. |
| `VehicleCameraRig` | Chase camera rig with `arm`, `shake`, yaw/pitch/distance/FOV parameters and reverse flip. |
| `WHEEL_COUNT` | Number of wheels (`4`). |
| `LOW_SPEED_EPS` | Low-speed slip regularization speed constant (`1.0 m/s`). |
| `TIRE_LOAD_SENSITIVITY` | Tire load-sensitivity coefficient `k_ls` (`0.16`) for effective friction loss under load. |
| `TIRE_NOMINAL_LOAD` | Nominal single-tire reference load `f_z_nom` (`4000 N`) for load sensitivity. |
| `VehicleDesc::offroad_truck` | Heavy off-road truck preset: 0.38 m travel, softer springs, AWD 45/55, high-profile all-terrain tires. |
| `VehicleDesc::rally_coupe` | Rally coupe preset: 0.24 m travel, AWD 40/60, punchy turbo torque curve, responsive drift balance. |
| `VehicleDesc::buggy` | Lightweight desert buggy preset: RWD, long lively travel, snappy steering. |
| `VehicleDesc::ride_height` | Static chassis origin height above flat ground from spring sag and wheel radius. |
| `VehicleDesc::track_width` | Track width between left and right hardpoints. |
| `VehicleDesc::wheelbase` | Wheelbase between front and rear axles. |
| `VehicleDesc::front_bias` | Front axle torque share from `DrivetrainKind`. |
| `DrivetrainKind::front_bias` | Fraction of torque to the front axle. |
| `DrivetrainKind::rear_bias` | Fraction of torque to the rear axle. |
| `DrivetrainKind::drives_front` | Whether the front axle is driven. |
| `DrivetrainKind::drives_rear` | Whether the rear axle is driven. |
| `SuspensionDesc::static_sag` | Linear static sag for a corner mass. |
| `EngineDesc::torque_at_rpm` | Piecewise-linear torque curve with soft rev limiter. |
| `GearboxDesc::total_ratio` | Signed total ratio for gear code `-1, 0, 1..=6`. |
| `Vehicle::spawn` | Create the chassis body in a `PhysicsWorld` and return the runtime `Vehicle`. |
| `Vehicle::step` | Advance suspension, tire, drivetrain, assists, aero, apply impulses, integrate wheels and step the world by `dt`. |
| `Vehicle::set_weather_grip_scale` | Set weather/surface grip scale (`1.0` dry, `0.78` rain, `0.58` snow/ice), e.g. from `WorldEnvironmentSnapshot::vehicle_grip_scale`. |
| `Vehicle::weather_grip_scale` | Current weather/surface grip scale. |
| `Vehicle::set_assists` | Apply a sanitized `AssistConfig`. |
| `Vehicle::assists` | Current `AssistConfig` (also available as the public `assists` field). |
| `Vehicle::telemetry` | Latest per-tick `VehicleTelemetry` copy (also available as the public `telemetry` field). |
| `Vehicle::ground_track_stamps` | Per-wheel `GroundTrackStamp` array for the latest tick (grounded wheels emit speed/slip/surface-sized ruts ready for `renderer.stamp_ground_track`). |
| `Vehicle::chassis_pose` | Cached chassis `(position, rotation)`. |
| `Vehicle::wheel_world_pose` | World `(position, rotation)` of a wheel with suspension travel, Ackermann steer and wheel roll. |
| `Vehicle::speed_kmh` | Speed magnitude in km/h. |
| `Vehicle::forward_speed` | Signed forward speed in m/s. |
| `Vehicle::rpm` | Current engine RPM. |
| `Vehicle::gear` | Current gear code (`-1` R, `0` N, `1..=6`). |
| `Vehicle::is_grounded` | True when at least one wheel is grounded. |
| `Vehicle::is_airborne` | True when all wheels are off the ground. |
| `Vehicle::wheel_state` | Copy of a wheel's `WheelState` (out-of-range returns default). |
| `Vehicle::skid_events` | Skid events emitted during the most recent step. |
| `Vehicle::body_handle` | Chassis physics `BodyHandle`. |
| `Vehicle::desc` | Reference to the vehicle specification. |
| `VehicleInput::new` | Construct a driver input. |
| `VehicleInput::sanitized` | Clamp finite ranges for throttle, brake and steer. |
| `VehicleCameraRig::new` | Create a chase rig with 5.6 m arm and 60°..74° dynamic FOV. |
| `VehicleCameraRig::update` | Advance yaw, reverse flip, FOV, shake and the spring arm from vehicle state and optional probe; updates cockpit/hood poses too. |
| `VehicleCameraRig::camera` | Resolved `Camera` for the active mode with shake applied. |
| `VehicleCameraRig::fov_deg` | Current smoothed vertical FOV in degrees. |
| `VehicleCameraRig::yaw` | Current camera look yaw in radians. |
| `VehicleCameraRig::shake` | Read-only access to `CameraShake`. |
| `VehicleCameraRig::set_distance` | Set desired chase distance within rig limits. |
| `VehicleCameraRig::mode` | Current `VehicleCameraMode` (`TpsChase`, `FpsCockpit`, `Hood`). |
| `VehicleCameraRig::set_mode` | Select a camera presentation mode. |
| `VehicleCameraRig::cycle_mode` | Advance to the next camera mode and return it. |
| `VehicleCameraRig::set_cockpit_config` | Replace and sanitize the first-person `CockpitCameraConfig`. |
| `VehicleCameraRig::cockpit_config` | Current sanitized first-person configuration. |
| `VehicleCameraRig::set_free_look` | Set relative cockpit/hood free-look yaw/pitch (clamped to config limits). |
| `VehicleCameraRig::free_look` | Current smoothed free-look `(yaw, pitch)` radians. |
| `VehicleCameraMode` | Camera mode enum: `TpsChase`, `FpsCockpit`, `Hood`. |
| `VehicleCameraMode::next` | Next mode in the deterministic cycle. |
| `CockpitCameraConfig` | First-person config: `eye_local`, `fov_deg`, `apex_look_max_rad`, `accel_pitch_rad`, `road_bob_scale`, free-look yaw/pitch limits. |
| `CockpitCameraConfig::sanitized` | Clamp cockpit config fields to finite safe ranges. |
| `VehicleClass` | Nine road/utility archetype classes with `id()` and `all()`. |
| `VehicleClass::id` | Stable lowercase class identifier. |
| `VehicleClass::all` | All nine classes in fixed deterministic order. |
| `VehicleArchetype` | Full calibrated archetype bundle: `desc`, `top_speed_kmh`, `accel_0_100_s`, `comfortable_decel_mps2`, `min_turn_radius_m`, `body_roll_gain`, `driver_eye_local`, `door_hinges_local`, `steering_wheel_local`, `steering_column_pitch_rad` and `sound_profile_id`. |
| `VehicleArchetype::for_class` | Look up the calibrated archetype for a `VehicleClass`. |
| `VehicleArchetype::all` | All nine archetypes in fixed order. |
| `DoorSlot` | Door slot enum: `FrontLeft`, `FrontRight`, `RearLeft`, `RearRight`. |
| `DoorSlot::all` | All door slots in fixed `[FL, FR, RL, RR]` order. |
| `DoorSlot::index` | Array index (`0..=3`) of a door slot. |
| `DoorLatchEvent` | Door latch event enum: `Opened(DoorSlot)`, `Closed(DoorSlot)`. |
| `OccupancyState` | Driver occupancy enum: `Empty`, `Entering { progress }`, `DriverSeated`, `Exiting { progress }`. |
| `VehicleLightsState` | Light state: headlights, high beams, `brake_intensity`, reverse, turn signals/hazard, blink phase/lit, emergency strobe phase. |
| `VehicleArticulation` | Per-vehicle articulation state: spring-damped door hinges, occupancy transition, steering wheel angle and lights. |
| `VehicleArticulation::new` | Create articulation anchored to an archetype's interior/hinge layout. |
| `VehicleArticulation::door_angle` | Current hinge angle for a door slot in radians (`0..=1.08`). |
| `VehicleArticulation::door_target_open` | Whether a door slot is commanded open. |
| `VehicleArticulation::toggle_door` | Toggle a door's open/closed target. |
| `VehicleArticulation::set_door_target` | Command a door open or shut. |
| `VehicleArticulation::begin_enter` | Start the driver entry sequence (wake door, enter, close). |
| `VehicleArticulation::begin_exit` | Start the driver exit sequence (wake door, exit, close). |
| `VehicleArticulation::step` | Advance doors, occupancy, steering wheel, lights and blink/strobe phases by `dt`; returns latch events. |
| `MAX_DOOR_ANGLE_RAD` | Maximum door hinge swing in radians (`1.08`, ~62°). |
| `cast_wheel` | Sphere-cast one suspension strut against statics/terrain/other bodies, ignoring the chassis. |
| `cast_wheel_arc` | Sphere-cast plus heading-aware 3-ray longitudinal wheel-arc fallback contact query. |
| `wheel_force` | Spring + asymmetric damper + progressive bump-stop force for one wheel. |
| `anti_roll_transfer` | Left/right force transfer across an axle from compression difference. |
| `magic_formula` | Pacejka Magic Formula `F = D sin(C atan(Bx - E(Bx - atan(Bx))))` with finite guards. |
| `combined_slip_clamp` | Smooth friction-ellipse clamp for `(F_long, F_lat)`. |
| `compute_tire_forces` | Full tire force evaluation from wheel-frame velocities, wheel speed, load and surface (dry grip scale `1.0`). |
| `compute_tire_forces_scaled` | Tire force evaluation with load sensitivity and an explicit weather/surface grip scale. |
| `load_sensitive_grip_scale` | Load-sensitive effective friction multiplier for a normal load (`f_eff = f_z / (1 + k_ls * f_z / f_z_nom)`). |
| `grip_for_surface` | `SurfaceKind -> SurfaceGrip` lookup. |
| `ackermann_steer` | Speed-sensitive Ackermann angles `[FL, FR, RL, RR]`. |
| `aero_force` | Aerodynamic drag plus downforce along the chassis up axis. |
| `wheel_effective_inertia` | Wheel inertia plus reflected engine inertia for the current gear. |
| `Drivetrain::new` | Fresh drivetrain in first gear at idle. |
| `Drivetrain::reset` | Reset gearbox/ABS/TCS state. |
| `Drivetrain::total_ratio` | Current signed total gear ratio. |
| `Drivetrain::driven_average_omega` | Average angular speed of driven wheels. |
| `Drivetrain::engine_torque` | Engine drive torque or engine-braking torque at current RPM. |
| `Drivetrain::wheel_drive_torques` | Per-wheel drive torques through the front/rear differential split. |
| `Drivetrain::base_brake_torques` | Foot-brake and handbrake torques before ABS scaling. |
| `Drivetrain::wheel_brake_torques` | Brake torques with foot-brake ABS modulation applied. |
| `Drivetrain::update` | Shift logic, RPM tracking, reverse/neutral engagement and shift timers. |
| `Drivetrain::update_abs` | Per-wheel ABS modulation from current slip ratios (ABS enabled). |
| `Drivetrain::update_abs_with` | Per-wheel ABS modulation with an explicit enable flag. |
| `Drivetrain::update_tcs` | Per-wheel traction-control drive torque scale from driven-wheel longitudinal slip. |
| `Drivetrain::apply_tcs` | Scale raw drive torques by the current per-wheel TCS factors. |

## Physics Model Notes

### Suspension (`crates/nocturne_vehicle/src/suspension.rs`)

Each wheel sweeps a wheel-radius **sphere** downward from its chassis-local hardpoint along
`-chassis_up` for `rest_length` (sphere-center travel) with `QueryFilter::excluding(chassis)`.
Compression is `clamp(rest_length - t, 0, rest_length)`. Because the tire volume contacts curb
edges and ramp lips incrementally before the wheel centre arrives, rollover is smooth and never
pops like a single center-ray pinhole cast. A heading-aware 3-ray longitudinal wheel-arc fallback
(`cast_wheel_arc`) samples leading/center/trailing patches if the swept sphere misses thin or
grazing geometry.

Force along the contact normal:

- Spring: `F_s = spring_rate * compression`.
- Damper: `F_d = damping * compression_velocity`, where `damping = bump_damping` while compressing
  and `rebound_damping` while extending (rebound is stiffer, so landings settle without pogo).
- Progressive bump stop: for `compression > bump_stop_start * rest_length`,
  `F_b = bump_stop_stiffness * over^2 / bump_len` with `bump_len = (1 - bump_stop_start) * rest_length`.
- Anti-roll bars: `transfer = stiffness * (comp_left - comp_right)` added to the more compressed
  grounded wheel and subtracted from the other (clamped to `>= 0` so an unloaded wheel lifts).

### Tires (`crates/nocturne_vehicle/src/tire.rs`)

`v_denom = sqrt(v_long^2 + LOW_SPEED_EPS^2)` regularizes both slip ratio
`kappa = (omega_wheel * R - v_long) / v_denom` and slip angle
`alpha = atan(v_lat / v_denom)`. Longitudinal and lateral forces use `magic_formula`, are combined
through the friction ellipse `sqrt((F_long/L_long)^2 + (F_lat/L_lat)^2) <= 1`, and include smooth
rolling resistance.

Tire load sensitivity reduces effective friction as vertical load rises:
`eff = weather_grip_scale / (1 + TIRE_LOAD_SENSITIVITY * f_z / TIRE_NOMINAL_LOAD)`.
Trail braking loads the front axle for sharper turn-in, while unloading the rear on lift-off
shifts balance cleanly into power-on oversteer. `Vehicle::set_weather_grip_scale` feeds the global
weather scale (`1.0` dry, `0.78` rain, `0.58` snow/ice) straight from
`WorldEnvironmentSnapshot::vehicle_grip_scale`. Grip table (`grip_for_surface`):

| Surface | `mu` | `long_mu` | `b_scale` | rolling | skid gain |
|---|---:|---:|---:|---:|---:|
| Concrete (asphalt) | 1.12 | 1.12 | 1.00 | 0.012 | 0.35 |
| Rock (stone) | 1.05 | 1.06 | 0.95 | 0.020 | 0.42 |
| Rubber | 1.08 | 1.10 | 1.00 | 0.015 | 0.30 |
| Sand (dirt/gravel) | 0.78 | 0.80 | 0.68 | 0.055 | 0.92 |
| Wood (grass/mud) | 0.62 | 0.64 | 0.82 | 0.045 | 0.72 |
| Machine | 0.66 | 0.68 | 0.86 | 0.032 | 0.60 |
| Metal (ice) | 0.42 | 0.44 | 0.80 | 0.022 | 0.66 |
| Energy | 0.25 | 0.25 | 0.78 | 0.010 | 0.80 |

Lower `b_scale` on sand gives a wider peak slip angle for controllable rally slides.

### Driver Assists and Telemetry (`crates/nocturne_vehicle/src/controller.rs`)

- `AssistConfig::arcade_sim()` enables ABS, TCS, yaw-stability ESC (`esc_strength 0.80`), gentle
  drift counter-steer assist (`countersteer_assist 0.80`) and steering smoothing (`7.5 1/s`).
- `AssistConfig::simulation()` is raw sim feel: ABS/TCS off, no ESC/counter-steer, near-direct
  steering (`30 1/s`).
- Steering smoothing filters rapid keyboard taps with a faster self-aligning return-to-center;
  counter-steer assist only engages when the car is actually oversteering beyond a dead-zone, and
  ESC applies a stabilizing yaw impulse against excess yaw rate/body slip.
- TCS trims per-wheel drive torque when a driven wheel spins up; ABS modulates foot-brake torque
  on excessive braking slip (handbrake is never ABS-modulated).
- `VehicleTelemetry` reports `rpm_norm`, smoothed `throttle_load`, `gear`, spooling `turbo_boost`,
  decaying `shift_impulse` on gear changes, `max_skid_intensity` and `suspension_impact_speed`.
- `Vehicle::ground_track_stamps()` returns four `GroundTrackStamp`s per tick with surface/slip/speed
  dependent depth, rim and travel direction ready for one-line
  `renderer.stamp_ground_track(stamp)` wiring.

### Drivetrain (`crates/nocturne_vehicle/src/drivetrain.rs`)

- Engine torque is piecewise linear from 900 RPM idle through peak torque at 4000 RPM to 7200 RPM
  redline, with a quadratic soft limiter over the last ~6 % of RPM.
- Automatic 6-speed plus Reverse (`-1`) and Neutral (`0`) with upshift/downshift hysteresis
  (5900 / 2500 RPM configurable per preset), 0.12 s torque-cut shift windows and torque-converter
  stall RPM at launch. Brake at standstill engages Reverse; handbrake+brake at standstill engages
  Neutral; throttle returns to first gear.
- Differential split: `Fwd` front 100 %, `Rwd` rear 100 %, `Awd { front_bias }` splits between
  front and rear axles, each axle sharing its torque equally between its two wheels.
- Ackermann steering reduces max angle with speed using a high-speed floor and gives the inner
  wheel a tighter angle than the outer wheel.
- Foot brake is front-biased with per-wheel ABS modulation; handbrake applies full locking torque
  to the rear wheels.
- Aerodynamics applies `0.5 * rho * CdA * |v| * v` drag and
  `0.5 * rho * ClA * |v|^2` downforce along `-up`.
- The chase camera smoothly swings around toward travel direction when reversing (including low
  reverse speeds in reverse gear) so backing out is framed like forward driving.

### Presets

| Preset | Mass | Travel | Spring | Drivetrain | Peak torque | Character |
|---|---:|---:|---:|---|---:|---|
| `offroad_truck` | 2150 kg | 0.38 m | 40 kN/m | AWD 45/55 | 560 N m | Soft long-travel articulation, stable heavy off-road grip |
| `rally_coupe` | 1350 kg | 0.24 m | 44 kN/m | AWD 40/60 | 400 N m | Crisp tarmac grip with controllable power-oversteer drift |
| `buggy` | 980 kg | 0.30 m | 23 kN/m | RWD | 290 N m | Light snappy dune buggy with lively steering |

Use `desc.ride_height()` to spawn the chassis origin on flat ground.

## Tests and Verification

Run all CPU tests (release, zero warnings):

```sh
nice -n 10 cargo test --release -p nocturne_vehicle
```

`crates/nocturne_vehicle/tests/vehicle_physics.rs` covers eleven deterministic 60 Hz suites:
all seven original checks plus four W6-3b checks:
1. `curb_and_ramp_lip_smooth_rollover` — sphere-cast wheels roll smoothly over a 0.14 m curb and
   raised platform lip without pinhole compression pops, snagging or excessive roll.
2. `weather_grip_scale_increases_stopping_and_drift_slip` — `0.58` weather grip measurably lengthens
   braking distance, increases corner body slip and widens the corner arc vs `1.0` dry.
3. `esc_and_countersteer_assist_stabilize_high_speed_drift` — `arcade_sim` recovers from a 90 km/h
   yaw/lateral kick without spinning out compared with raw `simulation` assists.
4. `telemetry_and_ground_track_stamps_emitted` — per-tick telemetry ranges/peak values, shift and
   landing impacts, sand rut ground-track stamps and `< 0.08 ms/tick` physics CPU budget.

`crates/nocturne_vehicle/tests/vehicle_archetypes_d2d3.rs` adds three D2/D3 suites covering all nine
archetype spawns/top-speed ordering/hypercar-vs-truck physics, articulated doors/occupancy/steering/
lights/auto-close and multi-mode TPS/FPS/Hood/free-look cameras.

Docs/architecture gates:

```sh
nice -n 10 python3 -I tools/check_docs.py
nice -n 10 python3 -I tools/check_arch.py
```

## Proving-Ground Showcase

`crates/nocturne_vehicle/examples/vehicle_showcase.rs` builds a sculpted desert proving ground from
`nocturne_procgen::texgen::materials` (`asphalt`, `cobblestones`, `sand_ripples`, `cracked_mud`,
`dry_stone_wall`, `forged_iron`, `brushed_aluminum`, `board_concrete`), a sculpture-kit rally coupe
(`nocturne_procgen::meshkit` bevel boxes, lofts, pipe wheel arches, grooved tires, 5-spoke rims,
coilover struts/springs/control arms, clean tinted glass, dynamic red brake lights and warm
headlights/roof lamps), smooth displaced-icosphere boulders and terrain-blended track ribbons with
rounded shoulders. Live `renderer.stamp_ground_track(...)` on all four wheels carves real twin tire
ruts into the sand/mud across the run.

The scripted 15-second, five-stage choreography runs 900 physics ticks @ 60 Hz and is captured as
450 frames @ 30 fps:

1. **0.0–2.5 s** — standing start, suspension squat and tarmac pull with dynamic chase-cam FOV.
2. **2.5–5.5 s** — curb strips and alternating cracked-mud washboard moguls with asymmetric travel.
3. **5.5–9.0 s** — tarmac-to-sand handbrake flick and sweeping counter-steered drift (`arcade_sim`)
   with dust plumes and carved twin ruts.
4. **9.0–12.0 s** — asphalt run-up, concrete ramp jump, smooth airborne arc and progressive
   bump-stop landing with dust burst and brake-light tap.
5. **12.0–15.0 s** — hard ABS stop on sand to `< 0.1 m/s` with blazing brake lights and nose dive,
   then reverse gear with the chase camera flipping to track the car backwards.

Run under the shared GPU lock:

```sh
flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_vehicle --example vehicle_showcase
```

Outputs to `/data/nocturne-scratch/w6-3b/`:

- `hero_three_quarter.png` — 1280×800 High close-up hero shot (sculpted coupe, clean glass,
  suspension, brake lights/lamp pods, sand ruts and dust).
- `drift_with_ruts.png` — 1280×800 High sweeping counter-steered sand drift with dust plume and
  carved twin ruts trailing behind the wheels.
- `jump_crest_landing.png` — 1280×800 High bump-stop landing with suspension compression, dust
  burst and brake lights.
- `vehicle_aaa_demo.mp4` — 960×600, 450 frames = 15.0 s @ 30 fps H.264 `yuv420p` live driving
  capture.

The example reports CPU physics ms/tick (target `< 0.08 ms/tick` averaged on this host around
`0.016 ms/tick`) and wgpu validation error count (`0`).
