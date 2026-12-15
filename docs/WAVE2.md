# Wave 2: visuals. Coordination sheet

Read with `docs/ARCHITECTURE.md` (contract) and `crates/kiln_render/README.md` (renderer handbook).
Where this file disagrees with those two, THIS FILE WINS (it is newer). R = the workspace root.

**PLUMBING STATUS: LANDED** (14 Dec). What now exists, and what each owner does with it:
- `G.exposure`, `G.celestial_sun`, `G.celestial_moon`, `G.moon_color`, `G.ambient_fill` are in `Globals` (common.wgsl / globals.rs).
  `G.exposure.w` is a day factor (1 = full day, 0 = night). `G.sun_illum.w` is 1.0.
- forward.wgsl and the placeholder sky.wgsl already multiply by `G.exposure.x`; post.wgsl no longer applies exposure.
- `Environment::at_time(hours)` now comes from `lighting.rs` (`SkyLight`): real klx values, sun and moon paths
  (sunrise about 05:00, sunset about 19:00, 17.5 h = sun 17 degrees up in the WNW), key-light switching, `ev100`.
  `sky_zenith / sky_horizon / ground_ambient` are placeholder radiances in kilonits for the analytic sky; the
  atmosphere owner replaces their use.
- `RenderSettings::auto_exposure` exists (captures force it off). `renderer.rs` calls
  `self.exposure.update(env.ev100, env.exposure_bias, None, settings.auto_exposure, dt)`: **post owner (C)**, replace
  that `None` with your `self.post.measured_log2_luminance()` once it exists (one-line edit).
- kiln_lab converts level lamp strengths to kcd and emissive to kilonits in `levelscene.rs` (lighting owner's block).
- Night is being tuned by the lighting owner right now (moonlight level, lamp rig); expect night captures to change.
The files listed in the ownership table are now safe to edit by their owners.

## 1. Who owns what in wave 2

| owner | files (edit only your own) |
|---|---|
| **Lighting (orchestrator)** | `kiln_render/src/lighting.rs`, `exposure.rs`, `passes/shadows.rs`, `passes/clusters.rs`, `shaders/shadow_sampling.wgsl`, `shadow_depth.wgsl`, `local_lights.wgsl`, `lighting_bindings.wgsl`, `globals.rs`, `shaders/common.wgsl`, `types.rs::{Environment, Light}`, light/emissive unit conversion in `kiln_lab/src/levelscene.rs` |
| **A. Foundation performance + material shading** | `kiln_render/src/{resources.rs, culling.rs, targets.rs, layouts.rs, shader.rs, timing.rs, settings.rs, renderer.rs}`, `passes/{prepass.rs, forward.rs}`, `shaders/{forward, prepass, material, material_textures, surface, pbr}.wgsl`, new `bcn.rs` (texture compression), `crates/kiln_lab/**` except the lighting conversion block |
| **B. Atmosphere** | `passes/{sky.rs, clouds.rs}`, `shaders/{sky, sky_model, ambient, clouds, cloud_shadow}.wgsl`, new `atmosphere.rs` (CPU-side model) |
| **C. AO, temporal, post** | `passes/{gtao.rs, taa.rs, post.rs}`, `shaders/{gtao, taa, post, bloom, upscale}.wgsl`, new `drs.rs` (dynamic resolution controller) |
| **D. Materials** | `kiln_procgen/src/texgen/**`, `kiln_procgen/examples/procgen_preview.rs` |

Shared files (`renderer.rs` glue lines, `settings.rs`, `types.rs`, `shader::FILES/VARIANTS`, `timing::pass_names`,
`passes/mod.rs`, `lib.rs` re-exports): additive, minimal edits are expected from everyone. Make them in ONE small
edit, run `cargo check --release -p kiln_render` immediately, and never leave the crate non-compiling between tool
calls. If the build is broken by someone else's file, wait 60 to 90 s and retry; do not touch their file.
A broken shader panics `Renderer::new` for EVERYONE: run `cargo test --release -p kiln_render shader` (naga
validation, no GPU, seconds) after every WGSL edit before doing anything else.

## 2. Machine courtesy (the user works on this laptop)

- Prefix every cargo/test/run with `nice -n 10`. One heavy command at a time. cargo is capped at 3 jobs.
- **GPU lock.** Wrap EVERY GPU run (captures, benches, kiln_render GPU tests) in
  `flock R/target/gpu.lock <command>`. Reasons: concurrent benches corrupt each other's timings, and Mesa
  crashes when several wgpu devices are created at once. Keep benches at `--seconds 4` or less.
- Bench numbers from a loaded machine are rough: take the best of 2 runs and say so.
- No windows, no mouse grab, no audio playback.

## 3. How to look at your work

```
flock target/gpu.lock nice -n 10 cargo run --release -p kiln_lab -- --capture spawn,closeup,bunkers,containers,aerial,overlook --out captures/<yours> --size 1280x800 [--time-of-day 17.5] [--preset high] [--tex 512] [--set key=value ...]
flock target/gpu.lock nice -n 10 ./target/release/kiln_lab --bench --seconds 4 --size 1920x1200 --preset high [--set ...]
kiln_lab --list-views          # named views of the real level (default scene); --scene test = the synthetic scene
```
`--set` keys: scale, lights, parallax, aniso, lod (add your own in `kiln_lab/src/cli.rs::apply_overrides`).
Captures are deterministic. OPEN the PNGs with the Read tool and judge them against the fidelity bar in
ARCHITECTURE.md section 1. Check 17.5 h (golden hour), 12 h (noon) and 23 h (night) for anything light-dependent.

Measured baseline, real level, 1920x1200, High, before wave 2 (single 4 s runs): GPU 13.6 ms = forward 11.1 +
prepass 1.6 + rest; 1.9 M triangles. Ablations: 8 lights instead of 56 => forward 4.4; lod_bias 0.5 (1.5 M tris)
=> forward 6.7; textures 256 instead of 512 => forward 7.7; parallax off => 9.7; anisotropy off => 9.9;
render scale 0.7 => 6.4. Target for the whole frame at High: 14.6 ms GPU or less.

## 4. Light units and pre-exposure (the lighting contract; owner: orchestrator)

- **Units.** Illuminance is in **kilolux (klx)**, luminance/radiance in **kilonits (knit = 1000 cd/m2)**, luminous
  intensity of local lights in **kilocandela (kcd)**: irradiance at distance d = `color * intensity / d^2` klx.
  A white Lambertian surface under illuminance E has radiance E/pi. Reference values: noon sun about 100 klx,
  golden-hour sun 20 to 50 klx, clear-sky ambient 10 to 20 klx, a lamp pool at night 0.02 to 0.1 klx,
  moonlight (deliberately stylised brighter than real) 0.002 to 0.005 klx. Emissive: material emissive colour x
  instance emissive = luminance in knit (a lamp lens is 5 to 20 knit).
- **Pre-exposure.** Every pass that WRITES the HDR targets multiplies its radiance by `G.exposure.x` first
  (forward, sky, fog in-scatter, clouds, particles, lines). The HDR buffer therefore holds values near display
  range at any time of day (mid-grey near 0.18) and never overflows or goes subnormal in fp16.
  Post does NOT apply exposure again: it tonemaps what is there. `G.sun_illum.w` is now always 1.0 (legacy).
- `G.exposure = (current multiplier, previous frame's multiplier, EV100 in use, 0)`. TAA must rescale history by
  `exposure.x / exposure.y` before blending. Anything that needs scene-referred luminance divides by `exposure.x`.
- **Who sets exposure.** `lighting.rs` computes a target EV100 for the time of day (`Environment::ev100`).
  `exposure.rs::ExposureController` (lighting) turns target + optional measurement into the multiplier, with
  smoothing and clamps. The post owner supplies the measurement (average log luminance of the pre-exposed HDR,
  read back to the CPU, a few frames late is fine) through `PostPass::measured_log2_luminance() -> Option<f32>`.
  `RenderSettings::auto_exposure` (default true; `--capture` turns it OFF so captures stay deterministic).
- **Key light.** `G.sun_dir` / `G.sun_illum.xyz` mean "the key directional light": the sun by day, the moon at
  night (lighting cross-fades through zero at twilight so there is no pop). Shadows follow the key light.
  The real bodies are in `G.celestial_sun` (xyz dir towards the sun, w = top-of-atmosphere illuminance, klx) and
  `G.celestial_moon` (xyz dir, w = moon illuminance at ground, klx) and `G.moon_color`: the sky pass draws from these.
- **Ambient.** The atmosphere owner computes sky ambient from its model and adds `G.ambient_fill.xyz` (klx, a
  small uniform irradiance the lighting owner uses so night shadows are never pure black).
- **Cloud shadow hook** (atmosphere owns the body, lighting calls it inside `sun_shadow`):
  `fn cloud_shadow(world_pos: vec3f) -> f32` in `shaders/cloud_shadow.wgsl` (stub returns 1.0).
- **Atmosphere owner (added, landed):** `cloud_shadow.wgsl` is implemented (self-contained 2D hash-noise fbm
  through the cloud-plane sun projection, no texture bindings since it lives inside `forward.wgsl`'s pipeline
  via `shadow_sampling.wgsl`; approximates rather than samples the real cloud density field -- see
  `docs/guide-notes/wave2-atmosphere.md` for the better version this should become if revisited). New CPU module
  `src/atmosphere.rs` (physically based Hillaire model, same desert Rayleigh/Mie/ozone coefficients as the GPU
  LUTs in `shaders/sky_luts.wgsl`), exposing:
  `pub fn sun_transmittance(sun_dir: Vec3, altitude_m: f32) -> Vec3` (also `body_transmittance` for the moon) and
  `pub fn sky_irradiance_sh(sun_dir: Vec3, altitude_m: f32) -> AmbientTerms { zenith, horizon, ground_bounce }`
  ("or equivalent" per the brief: not true SH, a 2-direction unit-sun radiance oracle). `lighting.rs` already has
  its own cheaper single-air-mass transmittance for `Environment`/`SkyLight` and does not currently call these;
  they are offered for closer physical consistency between the lighting and visual-sky models if that is ever
  wanted (not currently bit-for-bit consistent: the sky LUTs are full multi-scatter Rayleigh+Mie+ozone, the
  lighting model is a single Kasten-Young air-mass exponential). `passes/clouds.rs` does use them (CPU, once per
  frame) for the cumulus layer's sun/moon/ambient colour at cloud altitude.
- **ambient.wgsl ownership moved to lighting on 14 Dec** (ARCHITECTURE.md section 8: "if you need a change
  elsewhere... if it is not small, stop and report"; this one was lighting's own fix, not mine, recorded here
  for the record): the atmosphere owner's LUT-sampling version cost about 5 ms/frame and had a missing `1/pi`
  (see WAVE2.md section 7). It is now a CPU-integrated "ambient cube" in `lighting.rs`, reading the OLD
  placeholder `G.sky_zenith`/`sky_horizon`/`ground_ambient` fields from `Environment::at_time`, not the new
  physically based sky-view LUTs. The visible sky (what the player looks at directly) and the ambient term
  (what lights the ground/props) can therefore show slightly different colours/brightness at the same hour; full
  consistency would mean lighting's ambient-cube integration sampling `sky_lut_a`/`sky_lut_b` (group 1 bindings
  7/8) the way `sky_model.wgsl::sky_radiance` already does, instead of `Environment`'s placeholder fields.
  Flagging as a known follow-up, not fixing myself since the file is no longer mine.

## 5. Other decisions taken from the research (docs/references/*.md)

- **Pass order change:** transparents (decals, particles, lines) will move AFTER the TAA resolve in wave 3.
  TAA owner: do not rely on particles being in the TAA input.
- **AO texture** becomes `Rgba8Unorm`: rgb = bent normal (world space, *0.5+0.5), a = ambient occlusion.
  (wgpu 31 cannot write R8Unorm from compute by default.) The forward shader reads `.a`; the atmosphere owner may
  use the bent normal for the ambient lookup. GTAO owner makes this change including the stub and the binding type.
- **Presets:** Ultra shadow maps are capped at 2048 (4 x 4096 D32 is 256 MB, too much here).
- **Frame-rate target:** hold 60 (GPU 14.6 ms) with dynamic resolution, rather than settling at 45.
- **Gun models:** the user has allowed gun models from `/data/stealth-game/game/core/kits/weapons/` to be used
  (wave 3 import). Everything else in sibling project folders stays off limits.

## 6. Reference material and notes

- Blueprint Bin guides: `/data/blueprintbin/library/guides/...` (the library the user is evaluating).
- External research briefs: `R/docs/references/<area>.md` (read the one(s) for your area; they contain
  implementation briefs tailored to this renderer; cost figures in them are estimates, measure instead).
  Implement from the briefs' descriptions; do not open or copy third-party engine source code.
- Guide notes: write `R/docs/guide-notes/wave2-<area>.md` using the template in ARCHITECTURE.md section 9, with TWO
  sections: "Blueprint Bin guides" and "External references" (rate both honestly, 0 to 5, per source).

## 7. Lighting balance targets (lighting owner, added 15:55)

Clustered lighting and key-light shadows (stable cascades + a whole-level layer) have landed. New debug views isolate
each term: `--debug-view shadow | direct | ambient | local | lights`. Use them.

**Atmosphere owner: the ambient term is currently several times too bright** (at 17.5 h the `ambient` view is
brighter than the `direct` view and clips to blue-white; the lit frame looks like overcast snow). Targets, measured on
open horizontal ground in pre-exposed units (values the debug views show):
- 17.5 h: direct about 0.30 to 0.40 (it is now), ambient about 0.08 to 0.13 (sun : sky horizontal illuminance roughly
  3:1; sky dome about 6 to 9 klx on a horizontal surface, key light 79 klx x sin(17 deg) = 23 klx).
- 12 h: sun about 108 klx at 75 degrees elevation; sky dome about 15 to 20 klx (sun : sky about 5:1 to 6:1).
- Night (23 h): moonlight 0.016 klx at ground is the key; sky + `G.ambient_fill` together about 20 to 30 percent of it.
- Shadowed surfaces must read clearly darker and cooler than sunlit ones at every daytime hour (shade about 2 stops
  under sun at noon, about 1.5 stops at golden hour).
If the LUT radiance is right physically and the mismatch comes from exposure, say so in your report rather than
scaling silently: the exposure target (`lighting.rs`, `SkyLight::ev100`) assumes the sky illuminance above.

## 8. Notes from the lighting owner (16:50)

- **Correction (17:40): the dotted rows in the night sky were NOT a TAA fault.** They were the cirrus layer aliasing:
  its 256 px noise texture had a single mip and was sampled at mip 0 on a shell kilometres away. Fixed in
  `passes/sky.rs` (full mip chain) and `shaders/sky.wgsl::cirrus_layer` (mip chosen from the pixel's footprint on the
  shell). TAA was only what made the aliasing visible; with TAA off the dots happened to miss the pixel centres.
- The night sky was reworked by the lighting owner (`shaders/sky.wgsl`: star field in three brightness tiers, Milky Way,
  extinction toward the horizon, moon aureole, darker desaturated moonlit sky; `sky_model.wgsl`: twilight fade so no
  sun glow survives past astronomical dusk). `shaders/ambient.wgsl` is also lighting's now.
- Lamps cast shadows: up to four spot lights nearest the view (`ShadowPass::select_spots`), in extra layers of the
  shadow array. `Light::casts_shadow` selects candidates.
