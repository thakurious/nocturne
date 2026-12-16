# W6-3b: AAA Vehicle Feel, Control Polish & Proving-Ground Visual Upgrade (`nocturne_vehicle`)

Workspace: `/data/nocturne` (standalone MIT engine repo).
Depends on (read-only): `nocturne_core`, `nocturne_physics`, `nocturne_gameplay`, `nocturne_render` (including `GroundTrackStamp` / `stamp_ground_track` & `WeatherState`!), `nocturne_procgen`.

## Goal

Elevate `crates/nocturne_vehicle` from solid baseline physics to **AAA driving feel & visual presentation** (*Forza Horizon* / *Dirt Rally* bar):

1. **Multi-Point / Sphere-Cast Tire Contact (`suspension.rs`):**
   - Replace the single center pinhole raycast with a **wheel-radius sphere-cast** (or 3-ray longitudinal wheel-arc sweep) so tires roll smoothly over curbs, ramp lips, rocks, and moguls without wheel-edge snagging or vertical popping!
2. **Load-Sensitive Pacejka Grip & Weather Surface Integration (`tire.rs`, `controller.rs`):**
   - Add realistic **tire load sensitivity** (`f_eff = f_z / (1.0 + k_ls * (f_z / f_z_nom))`) so braking weight-transfer sharpens front turn-in (trail braking) and lift-off shifts balance cleanly into controlled oversteer!
   - Expose `Vehicle::set_weather_grip_scale(&mut self, scale: f32)` (default `1.0`; connects directly to `nocturne_world::WorldEnvironmentSnapshot::vehicle_grip_scale`, e.g., `0.78` rain, `0.58` snow/ice) so driving in storms immediately feels authentically slick!
3. **Driver Assists & Playable Control Feel (`config.rs`, `drivetrain.rs`, `controller.rs`):**
   - Add `AssistConfig` (`abs: bool`, `tcs: bool`, `esc_strength: f32`, `countersteer_assist: f32`, `steer_smoothing_rate: f32`) with two crisp presets:
     - `AssistConfig::arcade_sim()` (Forza Horizon feel: smooth speed-sensitive steering, gentle drift counter-steer assist + yaw stability so keyboard/gamepad players hold sweeping drifts cleanly!)
     - `AssistConfig::simulation()` (Dirt Rally raw sim feel: minimal intervention, pure driver control!)
   - Add **steering rate smoothing & self-aligning return-to-center** so rapid keyboard steer taps never snap-spin at 120 km/h!
   - Emit clean per-tick **Audio & FX telemetry (`VehicleTelemetry`)**: `rpm_norm`, `throttle_load`, `gear`, `turbo_boost`, `shift_impulse`, `max_skid_intensity`, `suspension_impact_speed`, and per-wheel `ground_track_stamps()` (ready for 1-line wiring into `renderer.stamp_ground_track(...)`!).
4. **AAA Proving-Ground Visual Upgrade (`examples/vehicle_showcase.rs`):**
   - **Fix every visual flaw from W6-3:**
     - Eliminate the stray black diagonal bar artifact on the side cab window!
     - Sculpt a sleek, believable **beveled/chamfered rally coupe** using `nocturne_procgen::meshkit` (rounded wheel arches, beveled hood & roof, clean tinted windshield/side windows, visible suspension struts/axles connecting chassis to moving hubs, 5-spoke brushed-aluminum rims inside grooved rubber tires, **dynamic glowing red brake lights** that light up under braking, bright warm headlights!).
     - Replace the spiky/holed background origami rocks with clean organic boulders & banked terrain borders; blend track surfaces cleanly without jarring flat rectangle edges.
     - **Wire live `renderer.stamp_ground_track(...)` on all 4 wheels** so the rally coupe visibly carves real twin tire tracks & sweeping drift ruts with displaced rims into the sand/mud across the proving ground!
   - Choreograph a **full 15-second (900 physics ticks @ 60 Hz → 450 rendered frames @ 30 fps) multi-stage proving-ground showcase** that cleanly demonstrates EVERY vehicle capability:
     1. **0.0–2.5 s (Launch & Tarmac Pull):** standing start → squat & gears 1→4 acceleration with chase-cam FOV punch.
     2. **2.5–5.5 s (Curb & Washboard Moguls):** drives over curbs & alternating cracked-mud moguls showcasing smooth sphere-cast wheel rollover and independent asymmetric suspension travel.
     3. **5.5–9.0 s (Tarmac-to-Sand Handbrake Drift):** wide sweeping counter-steered drift (`arcade_sim` assist) off tarmac onto sand dunes, throwing dust plumes AND carving twin tire ruts into the sand via `stamp_ground_track`!
     4. **9.0–12.0 s (Launch Ramp & Touchdown):** full airborne jump off the sculpted ramp with smooth camera horizon tracking, progressive bump-stop landing absorption + dust burst, driving away cleanly.
     5. **12.0–15.0 s (Hard ABS Stop + Reverse):** hard braking with blazing red brake lights & nose-dive weight transfer to a dead stop (`< 0.1 m/s`), followed by a brief reverse gear demonstration (chase camera smoothly flips / tracks reverse!).
   - Capture to `/data/nocturne-scratch/w6-3b/`:
     - `hero_three_quarter.png` (`1280×800` — crisp close-up hero shot of sculpted rally coupe, clean windows, suspension arms, brake lights/headlights, carved tracks!)
     - `drift_with_ruts.png` (`1280×800` — sweeping counter-steered sand drift with dust plumes AND carved twin tire ruts trailing behind the rear wheels!)
     - `jump_crest_landing.png` (`1280×800` — dramatic jump touchdown with suspension compression & brake lights/dust!)
     - **`vehicle_aaa_demo.mp4`** (`960×600`, **450 frames = 15.0 s @ 30 fps**, H.264 `yuv420p` via `nice -n 10 ffmpeg`)!

## Hard Rules & File Ownership

**Owned files ONLY:**
- `crates/nocturne_vehicle/**`

**Do NOT touch** root `Cargo.toml`, `Cargo.lock`, `crates/nocturne_render/**`, `crates/nocturne_world/**`, `crates/nocturne_cloth/**`, `crates/nocturne_fracture/**`, `crates/nocturne_physics/**`, `tools/**`, or `THIRD_PARTY_NOTICES.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command (`examples/vehicle_showcase`) with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Zero compiler warnings, zero `unsafe`, deterministic, 0 wgpu validation errors.

## Acceptance Criteria

- **A1 (Tests):**
  `nice -n 10 cargo test --release -p nocturne_vehicle --lib --tests` → 0 warnings, 0 failed:
  - All 7 original vehicle tests pass.
  - New tests pass:
    1. `curb_and_ramp_lip_smooth_rollover` (sphere-cast / multi-ray rolls over a 0.14 m curb cleanly without snagging!)
    2. `weather_grip_scale_increases_stopping_and_drift_slip` (`0.58` snow/wet grip measurably increases braking distance & corner slip vs `1.0` dry!)
    3. `esc_and_countersteer_assist_stabilize_high_speed_drift` (`arcade_sim` assist recovers from a 90 km/h kick without spinning out!)
    4. `telemetry_and_ground_track_stamps_emitted`
  - Vehicle physics CPU cost stays `< 0.08 ms/tick` avg!
- **A2 (Visual captures & MP4):**
  All 3 PNGs (`hero_three_quarter.png`, `drift_with_ruts.png`, `jump_crest_landing.png`) + `vehicle_aaa_demo.mp4` exist under `/data/nocturne-scratch/w6-3b/` with 0 wgpu validation errors.
- **A3 (Docs & arch gates):**
  Update `crates/nocturne_vehicle/README.md`; verify `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` exit 0.

Return a concise summary with files, test counts, physics ms/tick, capture/video paths, and gate outputs.
