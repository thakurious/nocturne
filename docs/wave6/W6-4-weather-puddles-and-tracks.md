# W6-4: Highly Realistic Dynamic Weather, Wet Puddles & GPU Toroidal Ground Deformation Tracks

Workspace: `/data/nocturne` (standalone MIT engine repo).
MIT shader/material references (read-only):
- `/data/nocturne-scratch/refs/glsl-studies/urban/lib/04_wet_asphalt_puddle_and_oil_slick.glsl` (puddle basins & specular reflection contrast)
- `/data/nocturne-scratch/refs/glsl-studies/ice/lib/10_compressed_footprint_with_displaced_snow.glsl` (compressed track trough + displaced rim shoulders)
- `/data/nocturne-scratch/refs/glsl-studies/wear/lib/16_water_staining.glsl` (damp darkening)

## Goal

Add a deeply realistic, physically grounded **Dynamic Weather & Ground Deformation** system natively into `nocturne_render` (100% generic & game-agnostic, zero breaking API changes to `RenderFrame` or `Environment` so `/data/kestrel-range` and `nocturne_samples` require zero edits!), and prove it live in `tools/lab`'s multi-biome terrain + village showcase across clear, rainstorm/puddles, snowstorm/blizzard, and ground tracks!

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-1d and W6-3):**
- `crates/nocturne_render/src/weather.rs` (new — `WeatherState`, `WeatherPreset`, `GroundTrackStamp`, continuous wetness/puddle/snow accumulation & drying integrator!)
- `crates/nocturne_render/src/passes/weather.rs` & `crates/nocturne_render/src/shaders/weather.wgsl` (new — GPU precipitation pass: wind-tilted velocity-stretched rain streaks + tumbling 3D snowflakes + lightning flash sky/cloud boost + **roof/indoor occlusion check so ZERO rain or snow falls inside cottages!**)
- `crates/nocturne_render/src/passes/tracks.rs` & `crates/nocturne_render/src/shaders/tracks.wgsl` (new — GPU toroidal `512×512` `Rg16Float` ground deformation/track height+rim buffer centered on camera/focus covering `64×64 m`, scrolling cleanly on world movement, with stamp compute/update + gradual snow infill!)
- `crates/nocturne_render/src/globals.rs` & `crates/nocturne_render/src/shaders/common.wgsl` (add `weather: vec4f` = `rain, snow, wetness, puddle_level` and `weather2: vec4f` = `snow_cover, lightning_flash, track_origin_x, track_origin_z` + `track_params: vec4f` = `track_size_m, inv_track_size_m, track_strength, active`!)
- `crates/nocturne_render/src/shaders/material_textures.wgsl`, `crates/nocturne_render/src/shaders/forward.wgsl`, `crates/nocturne_render/src/shaders/grass.wgsl`, `crates/nocturne_render/src/shaders/sky.wgsl`, `crates/nocturne_render/src/shaders/clouds.wgsl`, `crates/nocturne_render/src/shaders/shafts.wgsl` (surface wetness, reflective raindrop-rippled puddles, upward-face snow cover, lightning cloud flash, subtle rain-mist shaft/fog boost, toroidal ground-track depression & displaced rim normals on terrain!)
- `crates/nocturne_render/src/layouts.rs`, `crates/nocturne_render/src/passes/mod.rs`, `crates/nocturne_render/src/shader.rs`, `crates/nocturne_render/src/timing.rs`, `crates/nocturne_render/src/renderer.rs`, `crates/nocturne_render/src/lib.rs`, `crates/nocturne_render/README.md`
- `crates/nocturne_render/tests/weather_tracks.rs` (new GPU integration tests!)
- `tools/lab/src/cli.rs`, `tools/lab/src/main.rs`, `tools/lab/src/terrainscene.rs` (add `--weather clear|rain|storm|snow|blizzard` CLI option, stamp sample footprint & vehicle/cart wheel tracks along the village lane & snowy hillside, add weather showcase captures & MP4 option!)

**Do NOT touch** root `Cargo.toml`, `Cargo.lock`, `crates/nocturne_cloth/**`, `crates/nocturne_vehicle/**`, `crates/nocturne_fracture/**`, `crates/nocturne_physics/**`, `crates/nocturne_procgen/**`, `THIRD_PARTY_NOTICES.md`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- **ZERO breaking changes to `RenderFrame`, `Environment`, `RenderSettings`, or `MaterialDesc`!** Expose weather & ground tracks cleanly via methods on `Renderer`:
  - `renderer.set_weather(&WeatherState)` / `renderer.weather() -> &WeatherState`
  - `renderer.set_shelter_boxes(&[Aabb])` (generic indoor/roof exclusion volumes so rain/snow particles & indoor wetness/puddles/snow accumulation stay 100% DRY inside cottages, caves, garages, or under overhangs in ANY game!)
  - `renderer.stamp_ground_track(stamp: GroundTrackStamp)` / `renderer.clear_ground_tracks()`
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Benchmarks run ≤ 4 seconds.
- Zero compiler warnings, zero `unsafe`, 0 wgpu validation errors, all existing `nocturne_render` tests (`water`, `headless`, `foliage`, `shader_stdlib`, unit) continue passing!

---

## Detailed Design

### 1. Generic `WeatherState` & Accumulation (`crates/nocturne_render/src/weather.rs`)
- `WeatherPreset`: `Clear`, `Overcast`, `LightRain`, `HeavyRain`, `Thunderstorm`, `LightSnow`, `Blizzard`, `DustStorm`.
- `WeatherState`:
  - `rain_intensity: f32` (`0..1`)
  - `snow_intensity: f32` (`0..1`)
  - `wetness: f32` (`0..1` — darkens porous surfaces, drops roughness)
  - `puddle_level: f32` (`0..1` — fills flat horizontal low spots with mirror-like rippled water puddles)
  - `snow_cover: f32` (`0..1` — settles crisp snow blankets on upward-facing surfaces, roofs, rocks, terrain)
  - `wind_boost: Vec2` (extra storm wind velocity added to foliage/rain slant)
  - `fog_boost: f32` (extra storm mist/haze density, `1/m`)
  - `cloud_coverage_override: Option<f32>` (e.g. `0.85` for storm/blizzard overcast!)
  - `lightning_flash: f32` (`0..1` — deterministic occasional flash pulse in `Thunderstorm`, illuminating sky/clouds & casting crisp brief storm light!)
  - `WeatherState::advance(&mut self, target: &WeatherState, dt: f32, seed: u32)`: physically plausible smooth transition — rain wets surfaces quickly (`~15 s`), surfaces dry slower when rain stops (`~45 s`), puddles drain after wetness drops, snow accumulates gradually and melts smoothly, deterministic lightning pulses during thunderstorms!
- `GroundTrackStamp`:
  - `pos_xz: Vec2`, `radius: f32`, `depth: f32` (positive = depresses ground, e.g. `0.06–0.18 m`), `rim_height: f32` (raised displaced mud/snow shoulder around edges, e.g. `0.02–0.06 m`), `dir_xz: Vec2` (optional directional tire tread/footprint orientation!).

### 2. Physically Grounded Wetness, Raindrop-Rippled Puddles & Snow Accumulation (`material_textures.wgsl` + `forward.wgsl`)
All driven by `G.weather` / `G.weather2` — **when `wetness == 0 && puddle_level == 0 && snow_cover == 0`, ZERO overhead and bit-identical to current Clear visuals!**
- **Shelter / Indoor Exclusion (CRITICAL for realism!):**
  - Upload up to 16 generic `shelter_boxes: [Aabb]` (each stored as 2 `vec4f` in a small uniform/storage slot or globals, or checked in `material_textures.wgsl` + `weather.wgsl`!) — any world point inside a shelter AABB gets `outdoor_exposure = 0.0`!
  - Result: **cottage interiors stay 100% warm, dry, puddle-free, snow-free, and rain-free even during a raging thunderstorm or blizzard!** (Meanwhile rooftops & exterior cobbles right outside the doorway get wet, puddled, or snow-blanketed!)
- **Surface Wetness (`wetness > 0`):**
  - Porous darkening (`porosity = (1.0 - o.metallic) * clamp(o.roughness, 0.2, 1.0)`): `o.albedo *= mix(1.0, 0.48, porosity * w)` — wet cobblestones, timber, dirt, and stone visibly deepen in richness just like real rain!
  - Specular sheen: `o.roughness = mix(o.roughness, min(o.roughness, 0.18), w * (0.65 + 0.35 * up))`.
- **Puddles with Animated Raindrop Ripples (`puddle_level > 0` on flat upward faces `ng.y > 0.82`):**
  - Combine macro/micro `tex_grunge` basins + surface cavity (`1.0 - o.ao` / height) so puddles naturally pool in flat cobblestone depressions & low dirt hollows rather than uniformly coating hills!
  - Inside puddles (`puddle_mask`):
    - Flatten surface normal toward `vec3f(0, 1, 0)`.
    - Drop roughness to mirror-slick **`0.045`**, darken submerged bed albedo slightly, boost Fresnel sky/lantern reflection naturally via Nocturne's existing PBR + IBL/ambient + local lights (so village lanterns shimmer vividly in wet cobblestone puddles at night!).
    - **Animated concentric raindrop ripples** when `rain_intensity > 0`: multi-cell tiled hash-jittered expanding ring waves (using `#include "lib/hash_noise.wgsl"`!) perturbing the puddle normal cleanly with smooth fade-out per drop!
- **Snow Accumulation (`snow_cover > 0`):**
  - Upward-facing slope mask (`smoothstep(0.45, 0.82, ng.y)`) broken up organically by `tex_grunge` so snow clings realistically to cottage roofs, stone ledges, tree boughs, and meadows while vertical plaster walls & sheltered overhangs stay clear!
  - Crisp bright cool-white snow albedo (`vec3f(0.78, 0.83, 0.89)` linear ~`0.58–0.72` — calibrated so snow NEVER blows out/clips white under midday sun!), sparkle micro-roughness (`0.38–0.55`), softened normal toward `ng`, metallic `0.0`.
  - Also pass subtle snow tint / frost tip into `grass.wgsl` when `snow_cover > 0.3` and slightly dampen grass roughness when `wetness > 0.3` so grass matches snowy/rainy terrain seamlessly!

### 3. GPU Weather Precipitation Pass (`passes/weather.rs` + `shaders/weather.wgsl`)
Runs right after `taa` (in the transparents stage, reading scene depth `prepass_depth` and writing HDR `hdr[resolved]` pre-exposed by `G.exposure.x`!) — skipped completely (`0.00 ms`) when `rain_intensity <= 0.001 && snow_intensity <= 0.001`:
- **Toroidal 3D particle volume centered on the camera** (e.g., `24×16×24 m` wrap box, `4,096` instanced raindrop quads for `HeavyRain` / `3,072` snowflake quads for `Blizzard`, zero CPU per-particle loops — 100% deterministic GPU position from `instance_index + G.time.x + G.wind.xy` wrapped toroidally around `G.camera_pos.xyz`!).
- **Rain streaks:**
  - Velocity-stretched thin diagonal streaks aligned to `normalize(fall_vel + wind_vel)` (steep fast streaks `~14 m/s` down + wind slant), soft anti-aliased edge falloff, subtle warm/cool sky + nearby lantern illumination, smooth near/far camera fade (`1.2..22 m`), **scene depth occlusion + shelter AABB discard** (zero streaks ever render through walls or inside cottages!).
- **Snowflakes:**
  - Tumbling soft radial flakes falling gently (`1.2–2.2 m/s`) with dual-frequency sinusoidal wind drift & turbulence, distance-scaled crisp sizes, gently lit by sun/moon/lanterns, scene depth + shelter AABB occlusion!
- **Lightning flash (`lightning_flash > 0`):**
  - Briefly illuminates volumetric clouds (`clouds.wgsl`), sky horizon (`sky.wgsl`), and atmospheric shafts (`shafts.wgsl`) with cool blue-white storm flashes!

### 4. GPU Toroidal Ground Deformation / Tracks (`passes/tracks.rs` + terrain sampling)
- Camera/focus-anchored `512×512` `Rg16Float` toroidal displacement texture covering **`64×64 m`** (`12.5 cm/texel`, smoothly scrolled as camera moves without clearing retained tracks inside the window!):
  - `R` = depression depth (`m`, `0..0.35 m`), `G` = displaced rim height (`m`, `0..0.15 m`).
- `stamp_ground_track(stamp)` queues CPU stamps uploaded once per frame and rasterized/blended via a tiny compute shader (`cs_track_stamp`) into the toroidal map (depressing center `R` with smooth profile and raising displaced rim shoulders `G` along the edges, matching `glsl-studies/ice/10_compressed_footprint_with_displaced_snow.glsl`!).
- Slow optional snow infill (`cs_track_decay`) when `snow_intensity > 0`.
- Bound cleanly into terrain / material evaluation (e.g. a dedicated slot in Group 2 `material_bg` alongside `tex_grunge`, defaulting to a 1×1 zero texture when no tracks exist — ZERO cost when unused!):
  - On terrain (`is_terrain`), samples the toroidal map using finite-difference gradient `(dH/dx, dH/dz)` to **visibly carve crisp recessed ruts & raised rims into terrain shading normals**, **darken muddy rut troughs**, **reveal dark earth/mud beneath compressed snow tracks** when `snow_cover > 0`, and **collect tiny dark water sheen in rain-filled tire ruts** when `wetness > 0.4`!
  - Also flatten grass height (`grass.wgsl`) along depressed tracks if easy/clean (or at minimum visibly carve terrain tracks cleanly along the village lane & snowy slope!).

### 5. `tools/lab` Integration & Visual Proof Captures
- Add `--weather clear|rain|storm|snow|blizzard` CLI flag to `tools/lab/src/{cli.rs, main.rs}` and wire it into `terrainscene.rs`:
  - Pass the 3 cottage interior bounding boxes to `renderer.set_shelter_boxes(...)` so interiors stay 100% dry during rain/snow!
  - Stamp realistic curving wheel ruts + footsteps along the approach to the village lane & across the hillside meadow so ground tracks are unmistakably visible in both muddy rain AND snowy blizzard captures!
  - Automatically apply `WeatherState::preset(...)` (wetness, puddles, rain/snow intensity, storm cloud coverage, wind boost, fog boost).
- Capture a complete **weather & tracks proof suite** at `1280×800` High into `/data/nocturne-scratch/w6-4/`:
  - `rain_village_day.png` (`--weather rain --time-of-day 13:00` — wet cobbles, reflective rippled puddles, visible diagonal rain streaks, moody overcast!)
  - `storm_village_night.png` (`--weather storm --time-of-day 23:00` — lantern reflections shimmering in wet cobblestone puddles + illuminated rain streaks in lantern cones!)
  - `storm_cottage_interior.png` (`--weather storm --time-of-day 23:00` — proves cottage interior stays 100% DRY and rain-free while rain streaks are visible outside through the window!)
  - `snow_village_day.png` (`--weather blizzard --time-of-day 11:00` — snow-blanketed cottage roofs & hillside, tumbling snowflakes, AND carved vehicle/footstep tracks cutting through the snow!)
  - `tracks_closeup.png` (tight ground-level view of carved wheel ruts & footprints with raised displaced rims in snow/mud!)
  - Also render a short **`weather_demo.mp4`** (`960×600`, 90 frames = 3.0 s @ 30 fps, H.264 `yuv420p` via `nice -n 10 ffmpeg`) of the rainy village (showing animated falling rain streaks + expanding puddle ripples + wind-swaying grass/trees)!

---

## Acceptance Criteria

- **A1 (All `nocturne_render` tests + new `weather_tracks` tests):**
  `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` → 0 warnings, 0 failed, 0 wgpu validation errors:
  - New `weather_tracks.rs` tests: (a) Clear weather matches baseline cleanly (0 weather pass cost), (b) Rain/puddle wetness darkens porous albedo & lowers roughness vs Clear, (c) Shelter AABB keeps sheltered interior completely dry/unaffected, (d) Toroidal track stamping modifies terrain pixels deterministically and survives camera scroll without seam/pop, (e) Rain & Blizzard precipitation render with finite HDR output & 0 wgpu errors.
- **A2 (Zero-edit downstream compatibility):**
  `nice -n 10 cargo check --release --manifest-path /data/kestrel-range/Cargo.toml` → exit 0 with ZERO edits to `/data/kestrel-range`!
- **A3 (Visual proof captures & MP4):**
  All 5 PNGs (`rain_village_day.png`, `storm_village_night.png`, `storm_cottage_interior.png`, `snow_village_day.png`, `tracks_closeup.png`) + `weather_demo.mp4` exist under `/data/nocturne-scratch/w6-4/`. Report mean luma8 and clipped % for each.
- **A4 (Performance budget):**
  Run 3-second `--pipelined` benchmarks at `1920×1200` High DRS-off for `--weather clear` AND `--weather storm` (under `flock /data/nocturne/target/gpu.lock nice -n 10 ...`), reporting total GPU ms, FPS, and `weather` + `tracks` pass GPU ms (target: `weather <= 0.8 ms`, `tracks <= 0.2 ms`, clear baseline overhead `<= 0.05 ms`!).
- **A5 (Docs & arch gates):**
  `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` → both exit 0.

Return a concise summary with modified/created files, test counts, capture/video paths + luma/clipped stats, Clear vs Storm GPU ms breakdown, and gate outputs.
