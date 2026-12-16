# W6-4b: Unified Environment & Weather Framework + AAA Weather Realism (`bevy_atmos` MIT/Apache-2.0 Soak)

Workspace: `/data/nocturne` (standalone MIT engine repo).
Reference repo (MIT / Apache-2.0, read-only): `/data/nocturne-scratch/refs/bevy_atmos/src/{rain.wgsl, wet.wgsl, clouds.wgsl, weather.rs, shelter.rs}`.

## Goal

Elevate Nocturne's weather & environment stack to match the complete 4-layer **Environment & Weather Framework** architecture AND close the visual gap toward *Ghost of Tsushima* / *Red Dead Redemption 2* realism:

1. **Top & Bottom Framework Layers — `crates/nocturne_world/src/environment.rs`:**
   Build a clean, generic, deterministic **`EnvironmentController`** (pure CPU, zero `nocturne_render` dependency so `check_arch.py` foundation layering stays 100% clean!):
   - **Time & Calendar:** `time_of_day_hours` (`0..24`), `day_of_year` (`0..365`), `latitude_deg`, `time_scale`.
   - **Seasons (`Season::{Spring, Summer, Autumn, Winter}`):** drives daylight length bias, base temperature (°C), snowline altitude, **foliage seasonal tint** (Spring fresh vibrant green, Summer deep lush green, Autumn rich golden/amber/russet canopy & grass tint, Winter frosted/desaturated dormant foliage!).
   - **Climate (`ClimateProfile::{Temperate, Alpine, Arid, Coastal}`):** realistic weather preset probability weights, wind baseline, fog tendency, and temperature curve.
   - **Weather Transitions:** smooth stateful transitions between weather presets (`Clear`, `Overcast`, `LightRain`, `HeavyRain`, `Thunderstorm`, `LightSnow`, `Blizzard`, `DustStorm`) with physically grounded soak/dry rates, puddle fill/drain lag, snow accumulation/melt lag, wind gust envelope (periodic sweeping storm gusts!), and deterministic thunderstorm lightning schedule.
   - **World Integration Layer Output (`WorldEnvironmentSnapshot`):** one clean struct every engine subsystem reads each tick:
     - `time_of_day`, `season`, `temperature_c`
     - `rain`, `snow`, `wetness`, `puddle_level`, `snow_cover`, `fog_density`, `cloud_coverage`, `lightning_flash`
     - `wind_world_xz: Vec2`, `wind_gust_strength: f32` (feeds vegetation grass/tree sway AND `nocturne_cloth::WindField`!)
     - `foliage_season_tint: [f32; 3]` (feeds 3D trees, impostors, and grass!)
     - `vehicle_grip_scale: f32` (`1.0` dry → `0.78` wet rain → `0.58` blizzard snow/ice — feeds `nocturne_vehicle`!)
     - `audio_rain_level: f32`, `audio_wind_level: f32`, `audio_thunder_trigger: Option<f32>` (feeds `nocturne_audio`!)

2. **AAA Weather Realism Upgrades in `crates/nocturne_render/` (inspired by `Nilbong/bevy_atmos` MIT/Apache-2.0):**
   - **Fix chrome-glazed grass/meadow puddles (`material_textures.wgsl`):**
     - Port `bevy_atmos/src/wet.wgsl`'s **domain-warped 4-octave gradient-noise `puddle_field(p.xz)`** with `fwidth(n)` anti-aliased puddle shorelines (`smoothstep(0.65 - soft, 0.65 + soft, n)`).
     - **CRITICAL:** Gate puddles strictly away from green vegetated grass/meadows! Compute a subtle vegetation/greenness suppression factor (`veg = clamp((o.albedo.g - max(o.albedo.r, o.albedo.b)) * 4.5, 0.0, 1.0)`) on terrain so puddles pool naturally on **cobblestones, stone paths, bare dirt, asphalt, and rocky hollows** (with crisp specular reflection + animated concentric raindrop ripples!), while grassy hillsides merely get damp darker-green soil — **ZERO metallic chrome sheets over meadows or under grass edges!**
   - **Multi-layer precipitation + distant rain curtains (`passes/weather.rs` + `shaders/weather.wgsl`):**
     - Upgrade `weather.wgsl` with `bevy_atmos/src/rain.wgsl`'s proven techniques:
       1. **Near + Far rain streaks** (2 concentric toroidal shells: near `14×10×14 m` + far `34×16×34 m` excluding near box) with distance-compensated width (`width = max(0.0024, dist * 0.00075)` and `fade *= 0.0024 / width`) + brightness variation `0.35 + 0.65 * pow(r, 3.0)` so rain looks gossamer-fine and volumetric at every range!
       2. **Distant wind-swept rain curtains** (`32` large translucent vertical noise-textured haze sheets at `28..110 m` distance drifting smoothly with the wind across the forest and hills — true *Ghost of Tsushima* storm atmosphere!).
       3. **Near + Far tumbling snowflakes** (2 shells: crisp small near flakes `0.4–1.0 cm` + deeper far flakes `0.8–1.8 cm`, soft lamp halos, shelter-occluded!).
       4. **Sweeping storm gust streaks / wind-borne mist wisps** in heavy storm/blizzard!
   - **Brooding overcast storm sky (`sky.wgsl` + `clouds.wgsl`):**
     - Keep our fixed `atmo_noise.rs` period math intact!
     - When `cloud_coverage > 0.65` (rain/storm/blizzard), blend a soft, multi-octave brooding slate-grey stratus overcast blanket behind the volumetric storm puffs so stormy skies look genuinely moody and dramatic instead of dark blue gaps with stark white patches, AND softly veil the distant horizon tree line in damp storm mist!
   - **Snow on 3D foliage & impostor canopies + grass flattening inside carved tracks (`forward.wgsl`, `impostor.wgsl`, `grass.wgsl`):**
     - In `forward.wgsl` (for `FOLIAGE_CUTOUT` / `FOLIAGE_TWO_SIDED`) and `impostor.wgsl`: apply **upward-facing snow dusting** (`snow_cover * smoothstep(0.25, 0.80, ng.y)`) onto tree canopies when `snow_cover > 0.1` so blizzard/winter forests have real snow-laden boughs instead of summer dark-green trees!
     - Also apply **seasonal foliage tint** (`G.season_tint.rgb`, default `[1.0, 1.0, 1.0]` when summer/unset!) to foliage leaves, impostors, and grass so `--season autumn` turns the hillside forest into golden-amber autumn leaves automatically!
     - In `grass.wgsl`: sample the toroidal ground track texture (`tracks_tex` if bound, OR pass `G.track_origin` / sample in vertex shader if available in Group 2!) so **grass blades physically bend down and flatten inside carved wheel ruts & footprints**! (Also enhance storm wind gust wave speed & bend amplitude in `grass.wgsl` when `length(G.wind.xy)` is high!)
   - **Zero breaking API changes:** add `renderer.set_season_tint([f32; 3])` (default `[1.0, 1.0, 1.0]`, zero visual change unless called!) so `/data/kestrel-range`, `nocturne_samples`, `W6-1d`, `W6-2`, and `W6-3` compile with zero edits!

3. **`tools/lab` Visual Proof (`cli.rs`, `terrainscene.rs`):**
   - Add `--season spring|summer|autumn|winter` CLI flag wired through `EnvironmentController`!
   - Fix the tiny edge gap on `build_cobble_strip` in `terrainscene.rs` (drop strip edge skirt or lower offset slightly so cobble edges sit flush in the hillside dirt/snow!).
   - Capture the upgraded AAA weather & seasons proof suite at `1280×800` High into `/data/nocturne-scratch/w6-4b/`:
     - `rain_village_day.png` (`--weather rain --time-of-day 13.0` — brooding overcast sky, distant drifting rain curtains over the forest, organic puddles ONLY on cobbles/dirt — ZERO chrome grass-edges!)
     - `storm_village_night.png` (`--weather storm --time-of-day 23.0` — gossamer lantern-lit rain + wet cobble ripples + cozy glowing cottages!)
     - `blizzard_village_day.png` (`--weather blizzard --season winter --time-of-day 11.0` — snow-dusted tree canopies, snow-blanketed roofs, tumbling near+far snowflakes, carved tracks with flattened grass!)
     - `autumn_golden_hour.png` (`--weather clear --season autumn --time-of-day 17.0` — golden-amber autumn forest + volumetric golden-hour sun shafts!)
     - **`weather_aaa_demo.mp4`** (`960×600`, 90 frames = 3.0 s @ 30 fps, H.264 `yuv420p` via `nice -n 10 ffmpeg`) showing the upgraded rainy storm village with drifting rain curtains, fine multi-layer rain streaks, puddle ripples, and wind-whipped grass!

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from running W6-1d and W6-2):**
- `crates/nocturne_world/src/environment.rs` (new)
- `crates/nocturne_world/src/lib.rs`
- `crates/nocturne_world/README.md`
- `crates/nocturne_render/src/weather.rs`
- `crates/nocturne_render/src/globals.rs`
- `crates/nocturne_render/src/renderer.rs`
- `crates/nocturne_render/src/passes/weather.rs`
- `crates/nocturne_render/src/shaders/{common.wgsl, weather.wgsl, material_textures.wgsl, forward.wgsl, grass.wgsl, impostor.wgsl, sky.wgsl, clouds.wgsl}`
- `crates/nocturne_render/tests/weather_tracks.rs`
- `crates/nocturne_render/README.md`
- `tools/lab/src/{cli.rs, terrainscene.rs}`

**Do NOT touch** `THIRD_PARTY_NOTICES.md`, `Cargo.toml`, `Cargo.lock`, `crates/nocturne_cloth/**`, `crates/nocturne_fracture/**`, `crates/nocturne_vehicle/**`, `crates/nocturne_physics/**`, `crates/nocturne_procgen/**`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Benchmarks run ≤ 4 seconds; zero compiler warnings; zero `unsafe`; 0 wgpu validation errors.

## Acceptance Criteria

- **A1 (Tests):**
  - `nice -n 10 cargo test --release -p nocturne_world` → 0 warnings, all existing + new `environment` tests (seasons, climate transitions, soak/dry lag, gust envelope, vehicle grip scaling, determinism) pass!
  - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` → 0 warnings, 0 failed, 0 wgpu errors (all 166+ tests pass!).
  - `nice -n 10 cargo check --release --manifest-path /data/kestrel-range/Cargo.toml` → exit 0 with zero edits to `/data/kestrel-range`.
- **A2 (Visual captures & MP4):**
  All 4 PNGs (`rain_village_day.png`, `storm_village_night.png`, `blizzard_village_day.png`, `autumn_golden_hour.png`) + `weather_aaa_demo.mp4` exist under `/data/nocturne-scratch/w6-4b/`. Report mean luma8 and clipped % for each.
- **A3 (Perf & Gates):**
  3-second `--pipelined` benchmark on `1920×1200` High DRS-off `--weather storm`: `weather` pass GPU `<= 0.8 ms`.
  `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` → both exit 0.

Return a concise summary with modified/created files, test counts, capture/video paths + stats, storm weather pass GPU ms, and gate outputs.
