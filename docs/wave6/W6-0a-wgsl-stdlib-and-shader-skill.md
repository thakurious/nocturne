# W6-0a: Verified WGSL Shader Stdlib, `SHADER_SKILL.md`, Cloud Depth Early-Out & Volumetric Light Shafts

Workspace: `/data/nocturne` (standalone MIT Rust game engine repo).
Reference repo (MIT, read-only): `/data/nocturne-scratch/refs/shader-skills/` (`gokayfem/shader-skills`).

## Goal

Soak the high-value MIT shader engineering foundations from `gokayfem/shader-skills` directly into Nocturne:
1. **License attribution** in `THIRD_PARTY_NOTICES.md` (MIT notices for `gokayfem/shader-skills` and `gokayfem/glsl-studies`).
2. **Verified WGSL standard library** (`crates/nocturne_render/src/shaders/lib/{hash_noise,sdf,color_fog}.wgsl`) registered in `shader.rs` so any Nocturne or future-game WGSL shader can `#include "lib/hash_noise.wgsl"`, `#include "lib/sdf.wgsl"`, or `#include "lib/color_fog.wgsl"`.
3. **Automated GPU shader-math QA test suite** (`crates/nocturne_render/tests/shader_stdlib.rs`) modeled on `shader-skills/tests/properties.py` (Lipschitz/Eikonal gradient bounds, exactness, operator invariants, hash/noise NaN-freedom and analytic-derivative accuracy, OkLab/sRGB round-trips, and volumetric shafts pass validation).
4. **Agent shader authoring guide** (`docs/SHADER_SKILL.md`, linked from `AGENTS.md`) distilling `shader-skills`'s discipline (zero `sin()` hashes, `@exact`/`@bound`/`@approx` SDF contract, NaN guards, pre-exposed linear HDR pipeline, visual review & frame-budget measurement) specifically for Nocturne WGSL.
5. **Cloud depth-occluded ridge/geometry early-out** in `passes/clouds.rs` + `shaders/clouds.wgsl`: bind scene depth into `cs_clouds` and skip cloud raymarching when the entire reduced-res cloud texel footprint (+ 1-texel bilinear-upsample safety margin) is occluded by foreground terrain/mountains/buildings (`depth > 0.0` in reverse-Z).
6. **Half-resolution volumetric sun light-shafts pass** (`passes/shafts.rs` + `shaders/shafts.wgsl`), ported from `shader-skills/worlds/dive/source/src/shaders.js` (`W_RAYS` + `W_RBLUR` + depth-aware upsample) and wired into Nocturne's existing `settings.volumetric_fog_quality` knob (`Off` = skip, `Low` = 12 steps, `Medium` = 16 steps, `High` = 24 steps).

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-0b — do NOT touch `crates/nocturne_procgen/**`, `tools/lab/**`, `docs/ROADMAP.md`, or `docs/WAVE6.md`):**
- `THIRD_PARTY_NOTICES.md` (new)
- `docs/SHADER_SKILL.md` (new)
- `AGENTS.md` (link `docs/SHADER_SKILL.md` cleanly)
- `crates/nocturne_render/src/shaders/lib/hash_noise.wgsl` (new)
- `crates/nocturne_render/src/shaders/lib/sdf.wgsl` (new)
- `crates/nocturne_render/src/shaders/lib/color_fog.wgsl` (new)
- `crates/nocturne_render/src/shaders/shafts.wgsl` (new)
- `crates/nocturne_render/src/passes/shafts.rs` (new)
- `crates/nocturne_render/src/shader.rs`
- `crates/nocturne_render/src/passes/clouds.rs`
- `crates/nocturne_render/src/shaders/clouds.wgsl`
- `crates/nocturne_render/src/passes/mod.rs`
- `crates/nocturne_render/src/timing.rs`
- `crates/nocturne_render/src/renderer.rs`
- `crates/nocturne_render/README.md`
- `crates/nocturne_render/tests/shader_stdlib.rs` (new)

**Constraints:**
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` command with `nice -n 10`.
- Wrap EVERY GPU command (GPU tests, `nocturne_lab` captures/benches) with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Benchmarks must run `--seconds 3` or `--seconds 4` max.
- Zero compiler warnings, zero `unsafe`, zero wgpu validation errors, zero regressions in existing `nocturne_render` tests (`water`, `headless`, `foliage`, unit tests).
- Preserve all public APIs of `nocturne_render` so `/data/kestrel-range` continues to compile without edits.

---

## Detailed Design

### 1. `THIRD_PARTY_NOTICES.md`
Create a concise root `THIRD_PARTY_NOTICES.md` acknowledging:
- `gokayfem/shader-skills` (MIT License) — WGSL ports of hash/noise/SDF/color/fog utilities, shader verification methodology, `docs/SHADER_SKILL.md` workflow conventions, and half-res depth-aware volumetric light-shaft technique.
- `gokayfem/glsl-studies` (MIT License) — procedural PBR material recipes (used in `nocturne_procgen::texgen::materials`).
Include standard MIT copyright/permission text referencing the upstream repositories.

### 2. Verified WGSL Standard Library (`crates/nocturne_render/src/shaders/lib/`)

Register all three files in `crates/nocturne_render/src/shader.rs`'s `FILES` slice:
- `("lib/hash_noise.wgsl", include_str!("shaders/lib/hash_noise.wgsl"))`
- `("lib/sdf.wgsl", include_str!("shaders/lib/sdf.wgsl"))`
- `("lib/color_fog.wgsl", include_str!("shaders/lib/color_fog.wgsl"))`
- `("shafts.wgsl", include_str!("shaders/shafts.wgsl"))`

All functions MUST be self-contained (do NOT require `common.wgsl` unless they only define local constants like `STD_PI`), MUST NOT collide with existing function names in `common.wgsl` / `sky_common.wgsl` / `pbr.wgsl` / `clouds.wgsl`, and MUST NEVER use `sin()` for hashing.

Reference `/data/nocturne-scratch/refs/shader-skills/skills/shader-art-coding/glsl/{hash,noise,sdf2d,sdf3d,operators,color,atmosphere,volume}.glsl` and port cleanly to idiomatic WGSL (`vec2f`, `vec3f`, `vec4f`, `u32`, `bitcast<u32>`):

- **`lib/hash_noise.wgsl`:**
  - Integer PCG / bit-mix hashes (`u32`, `vec2u`, `vec3u`) and float hashes in `[0, 1)`: `std_pcg_u32`, `std_hash11`, `std_hash12`, `std_hash13`, `std_hash22`, `std_hash23`, `std_hash33`.
  - Screen-space dithers: `std_ign(pixel: vec2f, frame: f32) -> f32`, `std_r2_dither(pixel: vec2f) -> f32`.
  - Quintic fade & derivative helpers; `std_value_noise2_d(p: vec2f) -> vec3f` (`x` = value in `[0,1]`, `yz` = analytic `d/dx, d/dy`), `std_value_noise2(p: vec2f) -> f32`, `std_value_noise3(p: vec3f) -> f32`.
  - Gradient noise with analytic derivatives: `std_grad_noise2_d(p: vec2f) -> vec3f` (`x` in `[-1,1]`, `yz` = analytic gradient), `std_grad_noise2(p: vec2f) -> f32`, `std_grad_noise3(p: vec3f) -> f32`.
  - Fractal & cellular recipes: `std_fbm2(p: vec2f, octaves: i32, lacunarity: f32, gain: f32) -> f32`, `std_fbm3(p: vec3f, octaves: i32, lacunarity: f32, gain: f32) -> f32`, `std_ridged_fbm2(p: vec2f, octaves: i32) -> f32`, `std_billow_fbm2(p: vec2f, octaves: i32) -> f32`, `std_warped_fbm2(p: vec2f, strength: f32, octaves: i32) -> f32`, `std_voronoi2(p: vec2f, jitter: f32) -> vec4f` (`(f1_dist, f2_dist, cell_x, cell_y)`), `std_voronoi_border2(p: vec2f, jitter: f32) -> vec3f` (`(edge_dist, cell_x, cell_y)`), `std_curl_noise2(p: vec2f) -> vec2f`.

- **`lib/sdf.wgsl`:**
  - Every function carries a doc comment tagging `@exact`, `@bound`, or `@approx`.
  - 2D primitives: `sd_circle` (`@exact`), `sd_box2` (`@exact`), `sd_round_box2` (`@exact`), `sd_segment2` (`@exact`).
  - 3D primitives: `sd_sphere` (`@exact`), `sd_box` (`@exact`), `sd_round_box` (`@exact`), `sd_plane` (`@exact`), `sd_capsule` (`@exact`), `sd_cylinder` (`@exact`), `sd_torus` (`@exact`), `sd_capped_cone` (`@exact`), `sd_octahedron` (`@bound` or `@exact`), `sd_ellipsoid` (`@bound`).
  - Operators: `op_smooth_union(a, b, k)` (`@bound`), `op_smooth_subtraction(d_cut, d_base, k)` (`@bound`), `op_smooth_intersection(a, b, k)` (`@bound`), `op_round(d, r)` (`@exact`), `op_onion(d, thickness)` (`@exact`), `op_repeat_limited3(p, spacing, limit)`.
  - Guard against zero-length vectors / `k <= 0.0` (when `k <= 1e-6`, smooth operators degrade cleanly to exact `min`/`max`).

- **`lib/color_fog.wgsl`:**
  - Color space: `std_srgb_to_linear(c: vec3f) -> vec3f`, `std_linear_to_srgb(c: vec3f) -> vec3f`, `std_luminance(c: vec3f) -> f32`, `std_linear_to_oklab(c: vec3f) -> vec3f`, `std_oklab_to_linear(lab: vec3f) -> vec3f`, `std_cosine_palette(t: f32, a: vec3f, b: vec3f, c: vec3f, d: vec3f) -> vec3f`, `std_dither_tpdf(pixel: vec2f, frame: f32) -> f32` (triangular PDF dither in `[-1, 1]`).
  - Scattering & fog: `std_hg_phase(g: f32, cos_theta: f32) -> f32`, `std_dual_lobe_phase(cos_theta: f32, g_fwd: f32, g_back: f32, back_weight: f32) -> f32`, `std_powder(od: f32, cos_theta: f32) -> f32`, `std_height_fog_optical_depth(ray_y0: f32, ray_dy: f32, dist: f32, base_density: f32, falloff: f32) -> f32` (singularity-safe for `|ray_dy * falloff| < 1e-4`).

### 3. Cloud Depth-Occluded Early-Out (`passes/clouds.rs` + `shaders/clouds.wgsl`)
- Include `#include "lib/hash_noise.wgsl"` and `#include "lib/color_fog.wgsl"` in `clouds.wgsl` (compute kernel) and replace the duplicate local `ign`, `hg_phase`, `dual_lobe_phase`, `powder` with calls to the verified stdlib helpers (keeping identical visual constants: `g_fwd = 0.75, g_back = -0.25, back_weight = 0.35`).
- In `passes/clouds.rs`, add `@group(0) @binding(6) var cloud_depth: texture_depth_2d;` to `compute_layout` and cache `compute_bg` alongside `depth_key` + `cloud_gen` (just like `CompositeCache`), passing `&ctx.targets.depth.view` in `CloudsPass::record`.
- In `cs_clouds` (`clouds.wgsl`), right after the `dir.y <= 0.005` horizon early-out:
  - Map the reduced-res texel `gid.xy` to its full-res `cloud_depth` footprint (`scale = render_dims / out_dims`) expanded by 1 full-res pixel on each side so bilinear upsampling in `fs_clouds_composite` NEVER samples an uncomputed texel at a mountain/tree/roof silhouette!
  - Sample 9 depth taps (center + 4 corners + 4 edge midpoints of that expanded footprint) via `textureLoad(cloud_depth, clamp(p, vec2i(0), depth_max), 0)`.
  - If `min_depth > 0.0` (remember Nocturne is reverse-Z: sky == `0.0`, all opaque geometry > `0.0`), EVERY pixel in the bilinear support is occluded by terrain/buildings/foliage → write `vec4f(0.0, 0.0, 0.0, 1.0)` and `return` immediately!
  - Result: 0 silhouette fringe, identical sky pixels, and big GPU time savings on mountain/village/interior views.

### 4. Half-Resolution Volumetric Sun Light Shafts (`passes/shafts.rs` + `shaders/shafts.wgsl`)

Modeled cleanly on `gokayfem/shader-skills/worlds/dive/source/src/shaders.js` (`W_RAYS`, `W_RBLUR`, depth-aware upsample) adapted for Nocturne's outdoor/forest/village atmosphere:
- **Gating:** Runs in `renderer.rs` right after `clouds` and BEFORE `taa` (inside `if debug_scene`, gated by `settings.volumetric_fog_quality != Level::Off`, timed under `pass_names::SHAFTS = "shafts"`). Also skip cleanly when `G.exposure.w <= 0.02` (night — moon shafts off or negligible) or `G.celestial_sun.y <= 0.01` (sun below horizon) or `u32(shadow.params.x) == 0u` (no shadows enabled).
- **Resolution & targets:** Allocated at half render resolution (`(render_w.div_ceil(2).max(1), render_h.div_ceil(2).max(1))`), two `Rgba16Float` textures: `raw_tex` (rgb = scattered radiance before pre-exposure or pre-exposed? Keep `raw_tex` in **un-pre-exposed kilonits** and multiply by `G.exposure.x` only in the final composite into `hdr[0]` so values stay well-scaled in `f16`!) and `blur_tex`, with `alpha = linear_view_depth` for bilateral edge preservation. Reallocate only when `render_size` changes (`shafts.resize(&self.device, self.targets.render_size)` in `Renderer::new` and `ensure_size`). Cache bind groups keyed by `depth_key` + `gen` (zero per-frame bind group allocations!).
- **Pass 1 — Compute raymarch (`cs_shafts`, workgroup `8×8`):**
  - Quality steps: `Low => 12`, `Medium => 16`, `High => 24`.
  - Read scene depth from `lighting_bg` binding 10 (`prepass_depth`) at full-res pixel `min(gid * 2, depth_dims - 1)`.
  - Reconstruct world ray `rd` from `G.inv_view_proj` and linear ray distance `max_dist`:
    - If `depth == 0.0` (sky pixel), march out to `110.0 m` (so sunbeams stream through gaps in forest canopies and past cottage rooflines against the sky!).
    - If `depth > 0.0`, compute world hit distance `length(world_hit - G.camera_pos.xyz)` and clamp `max_dist = min(hit_dist, 110.0)`.
    - Also skip/return zero quickly if `dot(rd, sun_dir) < -0.25` (back-facing away from sun has negligible Mie forward scatter) — actually evaluate a tiny smooth floor so there is zero hard cutoff edge! Better: use smooth phase weight `phase = std_hg_phase(0.72, cos_vs)` which naturally concentrates energy in the sun cone and drops smoothly away from the sun; only early-out when `max_dist < 0.5`.
  - Raymarch `steps` samples along `[0.5, max_dist]` with `std_ign(vec2f(gid.xy), f32(G.params.x % 64u))` jitter (TAA after this pass temporally smooths the IGN pattern!).
  - At each sample `p = cam + rd * t`:
    - Evaluate fast 1-tap shadow visibility against Nocturne's directional cascades (`shadow.view_proj[0..count]` + world layer `4` if valid — pick first cascade where `shadow_coords` is inside `[0.01, 0.99]` and `c.z > 0.0 && c.z < 1.0`, do 1 hardware `textureSampleCompareLevel` tap with tiny bias `c.z + 0.0005` — no PCF needed inside volume march!). Multiply by `cloud_shadow(p)`.
    - Weight by exponential height haze (`exp(-max(p.y - cam.y + 8.0, 0.0) * 0.018)`) and single-scattering transmittance `exp(-sigma_ext * t)`.
  - **Physical calibration (CRITICAL — do NOT over-brighten or wash out existing scenes!):**
    - Base scattering coefficient scales with `max(G.sky_horizon.w, 0.00025)` (clamped to `[0.00025, 0.0025]` so clear noon stays crisp and misty/low-sun dawn gets soft golden beams).
    - Low-sun boost: crepuscular rays shine strongest at dawn/golden hour (`low_sun = 1.0 - smoothstep(0.12, 0.55, sun_dir.y)`), and stay very subtle at high noon (`mix(0.28, 1.0, low_sun)`).
    - Compute sunbeam color from `G.sun_illum.xyz * (1.0 / PI)` (note: `G.sun_illum.xyz` is in klx, so dividing by `PI` converts to kilonits radiance consistent with `sky.wgsl` and `forward.wgsl`!).
    - Clamp final shaft radiance smoothly (`min(shaft_rgb, vec3f(2.5))`) so shafts NEVER blow out highlights or clip white.
    - Store `vec4f(shaft_rgb, linear_depth)` in `raw_tex` (store `linear_depth = min(hit_dist, 500.0)` for sky so bilateral weights stay clean and finite).
- **Pass 2 — Depth-aware 3×3 bilateral blur (`cs_shafts_blur`, workgroup `8×8`):**
  - Port `W_RBLUR` from `shader-skills/worlds/dive`: 3×3 neighborhood weighted by `w = 1.0 / (0.04 + abs(r.a - c.a) / max(c.a, 0.5))` to hide IGN dither while preserving sharp silhouettes around tree trunks, rooflines, and foreground objects.
- **Pass 3 — Depth-aware additive composite (`vs_shafts_composite` / `fs_shafts_composite`):**
  - Fullscreen triangle over `ctx.targets.scene_color()` (`HDR_FORMAT`), additive blend (`Src = One, Dst = One`).
  - 2×2 bilinear depth-aware upsample from `blur_tex` comparing against full-res `prepass_depth` linear depth so there is ZERO halo bleeding around foreground silhouettes.
  - Multiply by `G.exposure.x` (pre-exposure contract!) and guard against NaN/Inf (`max(rgb, vec3f(0.0))`).

### 5. `docs/SHADER_SKILL.md` & `AGENTS.md`
- Write a crisp, practical, Nocturne-native `docs/SHADER_SKILL.md` adapted from `gokayfem/shader-skills/skills/shader-art-coding/SKILL.md` and its references:
  - Nocturne coordinate/depth/HDR/pre-exposure conventions.
  - How to `#include` and use `lib/hash_noise.wgsl`, `lib/sdf.wgsl`, `lib/color_fog.wgsl` (with full function index table and exactness tiers `@exact`/`@bound`/`@approx`).
  - Hard shader hygiene rules (zero `sin()` hashes, `smoothstep` edge ordering, NaN guards, `fwidth` outside non-uniform branches, bind-group caching).
  - Visual-review & GPU-budget measurement protocol (warm runs, fixed camera/preset, GPU pass timestamps, matched crops).
  - How to run the automated GPU shader-math QA suite (`cargo test --release -p nocturne_render --test shader_stdlib`).
- Add a clean pointer to `docs/SHADER_SKILL.md` in `AGENTS.md` (and verify `python3 -I tools/check_docs.py` exits 0!).
- Update `crates/nocturne_render/README.md` with the new `shaders/lib/*`, `passes/shafts.rs`, and `volumetric_fog_quality` documentation so `tools/check_docs.py` stays 100% happy.

### 6. Automated GPU Shader-Math QA Suite (`crates/nocturne_render/tests/shader_stdlib.rs`)
Write a headless GPU test suite (using `nocturne_render::Gpu::headless()`) that compiles a WGSL compute shader including all three `lib/*.wgsl` modules and verifies on the real GPU (or skips gracefully if no adapter):
1. `stdlib_sdf_exactness_and_eikonal`:
   - Tests `sd_sphere`, `sd_box`, `sd_round_box`, `sd_capsule`, `sd_cylinder`, `sd_torus`, `sd_plane`, `sd_circle`, `sd_box2`, `sd_segment2` at known interior/surface/exterior points (exact distance error `< 1e-4`).
   - Checks finite-difference gradient magnitude `|∇d|` at 64 off-surface points: `| |∇d| - 1.0 | < 0.03` for every `@exact` SDF; `|∇d| <= 1.05` for `@bound` SDFs and smooth boolean ops (`op_smooth_union`, `op_smooth_subtraction`, `op_smooth_intersection`).
   - Verifies smooth boolean ordering (`op_smooth_union(a, b, k) <= min(a, b) + 1e-5`, `op_smooth_intersection(a, b, k) >= max(a, b) - 1e-5`, `k = 0` equals exact `min`/`max`).
2. `stdlib_hash_noise_and_derivatives`:
   - Evaluates hashes & noises across negative, zero, fractional, and large (`±10_000`) inputs: zero NaN/Inf, hash values in `[0, 1)`, mean in `[0.42, 0.58]`, `std_value_noise2_d.yz` and `std_grad_noise2_d.yz` match central finite differences within `< 0.02` across 32 points.
3. `stdlib_color_and_fog_invariants`:
   - Verifies `std_srgb_to_linear` ↔ `std_linear_to_srgb` round-trip error `< 1e-4`, `std_linear_to_oklab` ↔ `std_oklab_to_linear` round-trip error `< 1e-3`, `std_hg_phase` positive & finite for `g ∈ [-0.8, 0.8]`, and `std_height_fog_optical_depth` finite & non-negative at `ray_dy = 0.0`, `+0.5`, `-0.5`.
4. `shafts_pass_levels_and_stability`:
   - Renders a simple backlit shadowed scene (e.g., tall pillars + ground plane with low sun `elevation = 12°`, camera looking toward the sun) at `volumetric_fog_quality = Off, Low, Medium, High` with `Renderer::new` → 0 wgpu validation errors, finite output, `High` produces visibly higher radiance in lit beam regions behind pillars than `Off`, and `Off` matches baseline cleanly.

---

## Acceptance Criteria

- **A1 (Build & all `nocturne_render` tests):**
  `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render`
  → 0 warnings, 0 failed tests (including all new `shader_stdlib` tests AND all pre-existing `water`, `headless`, `foliage`, and unit tests!).
- **A2 (Docs & architecture gates):**
  `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py`
  → both exit 0.
- **A3 (Visual proof captures for orchestrator audit):**
  Capture dawn (`--time 06:30`) and golden-hour (`--time 17:30`) views from `nocturne_lab --scene terrain` at `1280×800` High (`--set vfog=medium` and `--set vfog=off` comparison for `forest_edge` and `village_exterior`) into `/data/nocturne-scratch/w6-0a/`:
  - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --time 06:30 --set vfog=medium --capture forest_edge,village_exterior,meadow_close --size 1280x800 --out /data/nocturne-scratch/w6-0a/dawn_on`
  - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --time 06:30 --set vfog=off --capture forest_edge,village_exterior --size 1280x800 --out /data/nocturne-scratch/w6-0a/dawn_off`
  - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --time 17:30 --set vfog=medium --capture forest_edge,village_exterior --size 1280x800 --out /data/nocturne-scratch/w6-0a/dusk_on`
  Report exact PNG paths and mean luma / clipped % for each.
- **A4 (Performance budget):**
  Run a 3-second benchmark on `nocturne_lab --scene terrain --quality high --drs off --size 1920x1200 --seconds 3` (under `flock /data/nocturne/target/gpu.lock nice -n 10 ...`) and report FPS, total GPU ms, `clouds` GPU ms, and `shafts` GPU ms. Target: **≥ 60 FPS** on AC (`shafts` ≤ 1.0 ms, `clouds` ≤ 0.35 ms).

Report all results concisely with file paths, test counts, capture paths, and benchmark numbers.
