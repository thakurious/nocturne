# W6-3: `nocturne_vehicle` — Realistic Raycast Suspension, Pacejka Tires, Drivetrain & Chase Camera

Workspace: `/data/nocturne` (standalone MIT engine repo).
Depends on (read-only): `nocturne_core`, `nocturne_physics` (Rapier 0.36.1 backend with terrain heightfield + raycasts!), `nocturne_gameplay` (`SpringArmCamera`, `CameraShake`, `Spring`).

## Goal

Build a generic, physically authentic, deeply satisfying 3D vehicle dynamics crate `crates/nocturne_vehicle` capable of realistic tarmac grip, controlled gravel/mud drifting, suspension articulation over rough off-road terrain, and smooth jumps/landings — completely decoupled from any specific game or mesh!

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-1d and W6-4):**
- `crates/nocturne_vehicle/**` (note: `Cargo.toml` is already registered in the root workspace!)

**Do NOT touch** root `Cargo.toml`, `Cargo.lock`, `crates/nocturne_physics/**`, `crates/nocturne_render/**`, `crates/nocturne_cloth/**`, `crates/nocturne_fracture/**`, `tools/**`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command (`examples/vehicle_showcase`) with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Benchmarks run ≤ 4 seconds.
- Zero compiler warnings, zero `unsafe`, deterministic from inputs/seed, never panics on extreme inputs (wheel airborne, zero speed, 100 m/s jump landing, steep slope).

---

## Detailed Engineering Design

### 1. Core Vehicle Architecture (`crates/nocturne_vehicle/src/`)
Organize cleanly into focused modules:
- **`config.rs`** — Data-driven vehicle & wheel specs (`VehicleDesc`, `WheelDesc`, `SuspensionDesc`, `TireDesc`, `EngineDesc`, `GearboxDesc`, `DrivetrainKind::{Fwd, Rwd, Awd { front_bias: f32 }}`) + 3 built-in calibrated presets:
  - `VehicleDesc::offroad_truck()` (long suspension travel `0.38 m`, softer springs, AWD 45/55 split, high-profile all-terrain tires)
  - `VehicleDesc::rally_coupe()` (crisp mid travel `0.24 m`, AWD 40/60, punchy turbo torque curve, responsive drift balance)
  - `VehicleDesc::buggy()` (lightweight fast desert/dune buggy, RWD, snappy steering)
- **`suspension.rs`** — Per-wheel raycast / sphere-cast suspension against `nocturne_physics::PhysicsWorld`:
  - Casts downward along chassis `-up` from wheel hardpoint through `rest_length + wheel_radius`, ignoring the vehicle chassis body (`QueryFilter { ignore_body: Some(chassis), .. }`).
  - **Asymmetric bump vs rebound damping:** stiffer rebound damping than bump damping (realistic hydraulic shock absorbers!) so jumps & potholes absorb smoothly without pogo oscillation!
  - **Progressive bump-stop** near full compression (`compression > 0.85 * max_travel`) so chassis never bottoms violently through terrain!
  - **Front & rear anti-roll bars (sway bars):** transfers corrective force between left/right wheels on the same axle proportional to compression difference `(comp_L - comp_R) * anti_roll_stiffness` — gives crisp flat cornering with realistic body lean and zero tip-over on hard tarmac turns!
- **`tire.rs`** — **Pacejka Magic Formula** tire model (`F = D * sin(C * atan(B * x - E * (B * x - atan(B * x))))`) with combined slip & surface-aware friction:
  - Computes wheel contact patch velocity in wheel-local frame (including Ackermann-steered heading, chassis angular velocity `ω × r`, and wheel spin velocity `ω_wheel * R`).
  - Smooth low-speed regularization (`sqrt(v_long^2 + v_eps^2)`) so the vehicle holds cleanly on slopes at `0 m/s` without numerical chatter or creeping!
  - **Combined-slip friction ellipse:** clamps `(F_long, F_lat)` smoothly to `μ_surface * F_load` so hard braking or wheelspin naturally breaks rear traction into a controllable power-oversteer drift!
  - **Surface grip table keyed by `nocturne_core::SurfaceKind`:** maps asphalt/concrete/stone (`μ ~ 1.05–1.15`, low rolling drag), dirt/gravel/sand (`μ ~ 0.72–0.85`, wider peak slip angle for natural rally slides, medium rolling drag), grass/mud/wood (`μ ~ 0.55–0.70`, higher rolling drag), metal/ice (`μ ~ 0.35–0.45`).
  - Tracks per-wheel `slip_ratio`, `slip_angle`, `skid_intensity` (`0..1`, ready for audio screech + tire smoke + W6-4 ground track stamping!), `contact_point`, `contact_normal`, `contact_surface`, `compression`, `spin_angle`, `steer_angle`.
- **`drivetrain.rs`** — Engine, clutch, gearbox & differential:
  - Piecewise-linear realistic torque curve `(rpm -> Nm)` from idle (`900 RPM`) through peak torque (`4,000 RPM`) to redline (`7,200 RPM`) + soft rev limiter.
  - 6-speed automatic gearbox (plus Reverse `R` and Neutral `N`) with hysteresis shift-up / shift-down RPM thresholds and brief shift duration (`0.12 s`) so gears never hunt rapidly on hills.
  - Speed-sensitive **Ackermann steering** (inner wheel steers tighter than outer wheel; max steer angle tapers gently at high speed so highway driving feels rock-steady while hairpins stay nimble!).
  - Foot brake (front-biased + simple ABS modulation preventing instant lockup) + **handbrake** (locks rear wheels cleanly for Scandinavian flicks & hairpin drifts!).
  - Aerodynamic drag (`0.5 * Cd * A * rho * v^2`) + subtle downforce at high speed.
- **`controller.rs`** — `Vehicle` runtime struct & `VehicleInput` (`throttle: 0..1`, `brake: 0..1`, `steer: -1..1`, `handbrake: bool`):
  - `Vehicle::spawn(world: &mut PhysicsWorld, desc: VehicleDesc, pos: Vec3, rot: Quat) -> Self`
  - `Vehicle::step(&mut self, world: &mut PhysicsWorld, input: VehicleInput, dt: f32)`
  - Helpers: `speed_kmh()`, `rpm()`, `gear()`, `chassis_pose()`, `wheel_world_pose(idx) -> (Vec3, Quat)` (exact visual placement with suspension travel, Ackermann steer, and wheel roll!), `wheel_state(idx)`, `is_grounded()`, `skid_events()` (emits `(world_pos, surface, intensity)` for ground tracks/particles/audio!).
- **`camera.rs`** — `VehicleCameraRig` built on `nocturne_gameplay::{SpringArmCamera, CameraShake}`:
  - Velocity-blended look-ahead yaw (smoothly swings behind travel direction when drifting, smoothly flips view when reversing, keeps horizon steady during jumps!).
  - Dynamic FOV boost with speed (`60° -> 74°`) + subtle landing/bump `CameraShake` impulses proportional to suspension impact velocity + optional `StaticProbe` collision pull-in!

### 2. Automated Physics Verification Suite (`crates/nocturne_vehicle/tests/vehicle_physics.rs`)
Write comprehensive deterministic tests covering real driving behavior (all CPU, `dt = SIM_DT = 1/60`):
1. `rest_settling_no_drift`: spawns on flat ground & 12° slope with handbrake — settles cleanly within 1 s, zero NaNs, zero vertical bounce oscillation, speed stays `< 0.05 m/s` on flat ground.
2. `acceleration_and_gear_shifts`: full throttle on tarmac for 8 s → shifts cleanly through gears 1 → 2 → 3 → 4+, reaches realistic speed (`> 80 km/h`), straight-line lateral drift `< 0.25 m`.
3. `braking_and_abs_stop`: accelerates to `> 60 km/h`, slams brakes → decelerates smoothly to `< 0.2 m/s` within realistic stopping distance (`< 35 m`) without flipping or spinning out.
4. `cornering_and_surface_grip_difference`: executes a sustained turn at `50 km/h` on high-grip stone/asphalt vs low-grip dirt/sand — verifies realistic body roll (no rollover!), higher slip angle & wider drift arc on dirt/sand than tarmac!
5. `offroad_rough_terrain_and_jump_landing`: drives over sinusoidal moguls + a `1.2 m` launch ramp on a `Heightfield` → all 4 wheels leave ground (airborne), lands smoothly with progressive bump-stop absorbing shock, no chassis tunneling through heightfield, drives away cleanly!
6. `chase_camera_follows_and_shakes`: verifies `VehicleCameraRig` stays behind vehicle, smoothly tracks turns, boosts FOV at speed, and stays finite on landing impacts.

### 3. Live Visual Proving Ground Showcase (`crates/nocturne_vehicle/examples/vehicle_showcase.rs`)
Build a visually rich headless proving ground using `nocturne_render::Renderer` + `nocturne_procgen::texgen::materials::{asphalt, cobblestones, sand_ripples, cracked_mud, dry_stone_wall, forged_iron, brushed_aluminum, board_concrete}`:
- Sculpted proving ground heightfield with a tarmac/cobble straightaway, dirt/sand sweeping drift bend, undulating suspension mogul bumps, and a launch jump ramp with stone marker posts!
- Clean procedural 3D off-road rally vehicle mesh (sculpted chassis body with hood/cab/wheel arches, distinct spinning treaded wheels mounted at each live `wheel_world_pose(i)` so suspension travel, steering angle, and wheel spin are unmistakably visible!).
- Scripted 5-second dynamic driving run (300 ticks @ 60 Hz): launch off the line → hit suspension moguls → high-speed sweeping drift around the bend → launch off the jump ramp and land cleanly!
- Output to `/data/nocturne-scratch/w6-3/`:
  - 4 keyframe PNGs at `1280×800` High: `start_grid.png`, `suspension_moguls.png`, `drift_corner.png`, `jump_landing.png`
  - **`vehicle_demo.mp4`** (`960×600`, 150 frames = 5.0 s @ 30 fps, H.264 `yuv420p` via `nice -n 10 ffmpeg`) showing the vehicle driving, suspending, steering, drifting, and jumping live!
  - Report CPU physics ms/tick for the vehicle (target `< 0.3 ms/tick`).

### 4. Update `crates/nocturne_vehicle/README.md`
Document all modules, public entry points, presets, and test commands cleanly so `tools/check_docs.py` and `tools/check_arch.py` exit 0.

## Acceptance Criteria

- **A1 (Tests & CPU cost):**
  `nice -n 10 cargo test --release -p nocturne_vehicle` → 0 warnings, 0 failed (all 6+ physics & camera tests pass). Report vehicle physics CPU ms/tick (`< 0.3 ms`).
- **A2 (Visual proving ground captures & MP4):**
  `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_vehicle --example vehicle_showcase` → 0 wgpu validation errors; writes all 4 PNGs + `vehicle_demo.mp4` into `/data/nocturne-scratch/w6-3/`.
- **A3 (Docs & arch gates):**
  `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` → both exit 0.

Return a concise summary with files, test counts, vehicle telemetry (top speed km/h, stopping dist m, peak slip angle deg, jump air time s, physics ms/tick), capture/video paths, and gate outputs.
