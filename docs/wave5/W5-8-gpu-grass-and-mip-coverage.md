# W5-8: Anti-Flicker Mip Alpha-Coverage + GPU Toroidal Bézier Grass Pass (`nocturne_render`)

Read these files FIRST (do NOT skip the Blueprint Bin guide!):
1. `AGENTS.md` (NOTE rule #1: hard two-part engine vs. game separation!)
2. `docs/WAVE5.md` and `docs/wave5/RESEARCH-foliage-and-rocks.md`
3. Blueprint Bin guide (MANDATORY):
   - `/data/blueprintbin/library/guides/vegetation/grass-rendering/grass-rendering--brunosimon-folio-2025.md`
4. `engine/crates/nocturne_render/src/resources.rs` (`build_mips`, `downsample`, `create_imported`)
5. `engine/crates/nocturne_render/src/types.rs` (`RenderFrame`), `engine/crates/nocturne_render/src/renderer.rs`, `engine/crates/nocturne_render/src/passes/{mod,forward,prepass}.rs`, `engine/crates/nocturne_render/src/shaders/{common,forward}.wgsl`

Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agent W5-7 is concurrently creating `engine/crates/nocturne_foliage/` and exporting GLBs to `assets/plants/` — strictly disjoint file ownership!).

## Goal

Build two core anti-flicker, high-performance foliage rendering pillars directly in `nocturne_render`:
1. **Mipmap Alpha-Coverage Preservation (`resources.rs`):** Prevents distant alpha-cutout trees & foliage from thinning out and flickering/strobing as mip levels transition!
2. **GPU Toroidal Bézier Grass Pass (`passes/grass.rs` + `shaders/grass.wgsl`):** Renders tens of thousands of lively, curved, wind-swayed solid grass blades around the camera with **ZERO alpha-cutout overdraw**, **ZERO CPU vertex uploads on movement**, **ZERO crawling/flicker** (world-locked anchors + smooth outer fade), exact **TAA velocity vectors**, and full physical sun + sky + shadow lighting — completely generic and data-driven for any terrain or game!

## Files you own

- `engine/crates/nocturne_render/src/resources.rs` (mip alpha-coverage preservation + unit tests)
- `engine/crates/nocturne_render/src/passes/grass.rs` (NEW)
- `engine/crates/nocturne_render/src/shaders/grass.wgsl` (NEW)
- `engine/crates/nocturne_render/src/shader.rs` (register `grass.wgsl` include)
- `engine/crates/nocturne_render/src/passes/mod.rs`
- `engine/crates/nocturne_render/src/types.rs` (add `GrassField` / `GrassPatchData` on `RenderFrame`, defaulting to `None`)
- `engine/crates/nocturne_render/src/renderer.rs` (own `GrassPass`, draw in prepass/forward or directly into HDR + depth + velocity targets, report `"grass"` pass CPU/GPU timings!)
- `engine/crates/nocturne_render/README.md` (document `GrassField` / `GrassPatchData` / `preserve_alpha_coverage`)
- Do NOT edit ANY `Cargo.toml`, `engine/crates/nocturne_foliage/*`, `tools/lab/*`, `assets/*`, or any `kestrel*` crate. Do NOT run `git commit/reset/checkout/stash`.

## What to build

### Part 1: Mipmap Alpha-Coverage Preservation (`resources.rs`)
- Add `pub fn preserve_alpha_coverage(mip: &mut [u8], target_coverage: f32, cutoff: f32)`:
  - Computes the fraction of pixels with `alpha / 255.0 >= cutoff` in `base` (mip 0).
  - For each generated mip level `1..`, runs 10 iterations of binary search for a scalar `scale in [0.5, 4.0]` multiplying each texel's alpha (clamped to `[0, 255]`) so the mip's passing fraction matches `target_coverage` as closely as possible!
- Add `pub fn build_mips_cutout(base: Vec<u8>, size: u32, kind: MipKind, alpha_cutoff: f32) -> Vec<Vec<u8>>` (keeps `build_mips` unchanged for opaque textures!).
- In `MaterialTable::create_imported` (when `d.alpha_cutoff` is `Some(cutoff)`): use `build_mips_cutout` for the albedo mip chain! (Also ensure BC7/uncompressed upload uses the preserved-coverage mip chain!)

### Part 2: GPU Toroidal Bézier Grass Pass (`passes/grass.rs` + `shaders/grass.wgsl`)
Follow Blueprint Bin `grass-rendering--brunosimon-folio-2025.md` + *Ghost of Tsushima* curved Bézier blades:
1. **Data contract (`types.rs`):**
   - `pub struct GrassPatchData`: a compact camera-centered CPU-generated 2D data map (e.g. `128 × 128` or `256 × 256` texels covering `[origin_xz .. origin_xz + span_m]`):
     - `pub map_size: u32` (power of 2, e.g. `128`)
     - `pub origin_xz: [f32; 2]` (world/render-space SW corner of the data map)
     - `pub span_m: f32` (metres covered by the data map, e.g. `140.0`, larger than `2 * radius`!)
     - `pub height_density: Vec<[f32; 4]>` (`[ground_y, density (0..1), blade_height_m, blade_width_m]` per texel, uploaded to `Rgba32Float` or `Rgba16Float`!)
     - `pub color_wind: Vec<[u8; 4]>` (`[base_r, base_g, base_b, wind_bend_u8]` per texel — or two RGBA8 textures `base_rgb + wind`, `tip_rgb + slope_ao` so grassland green, desert golden-tan, and alpine short grass blend seamlessly across biome borders!)
     - `pub tip_color: Vec<[u8; 4]>` (`[tip_r, tip_g, tip_b, 255]` in sRGB/linear — specify clearly in doc comments: linear unorm8 matching `vcol`!)
     - `pub revision: u64` (only re-uploads the 3 small textures to GPU when `revision` changes! Zero GPU uploads on frames where the camera hasn't shifted the map window!)
   - `pub struct GrassField`:
     - `pub radius_m: f32` (default `55.0` m; toroidal square side `S = 2.0 * radius_m`)
     - `pub grid_n: u32` (default `224` -> `50,176` world-locked curved blades; clamped to `32..=320`)
     - `pub center_xz: [f32; 2]` (render-space camera XZ center for toroidal wrapping)
     - `pub patch: Option<Arc<GrassPatchData>>`
   - Add `pub grass: Option<&'a GrassField>` (with `None` default in `RenderFrame::new` / `Default`!) to `RenderFrame<'a>`.
2. **Toroidal World-Locked Vertex Buffer (`passes/grass.rs`):**
   - Pre-generate ONE persistent static vertex/instance buffer for `grid_n × grid_n` jittered anchors `[(ax, az, rand_h, rand_yaw)]` (rebuilt ONLY if `grid_n` or `radius_m` changes — NEVER when camera moves!).
   - Each blade is a **5-vertex, 3-triangle curved tapered ribbon** (base-L, base-R, mid-L, mid-R, tip — 9 indices per blade, instanced over `grid_n * grid_n` anchors via `draw_indexed(0..9, 0, 0..blade_count)`!).
3. **Vertex & Fragment Shader (`shaders/grass.wgsl`):**
   - **Floor-based toroidal wrap** (per Blueprint Bin guide — NEVER signed `%`!):
     `let s = U.params.x;` (`2 * radius_m`)
     `let rel = anchor - U.center_xz + vec2f(0.5 * s);`
     `let wrapped = U.center_xz + (rel - floor(rel / s) * s) - vec2f(0.5 * s);`
   - Sample `height_density`, `color_wind`, `tip_color` bilinearly at `uv = (wrapped - U.map_origin) / U.map_span` (if outside `[0.01, 0.99]` or `density < 0.04`, collapse blade vertices to degenerate zero-area triangle behind camera so it discards cleanly with ZERO aerial grass artifacts!).
   - **Smooth outer fade:** `let edge_dist = length(wrapped - U.center_xz); let dist_fade = 1.0 - smoothstep(0.68 * radius, 0.96 * radius, edge_dist);` Scale blade height & width by `density * dist_fade` so blades NEVER pop at the wrap boundary!
   - **Clump variation + Ghost of Tsushima Cubic Bézier bend:**
     - Evaluate smooth low-frequency clump sway & **dual-wave rolling wind gusts** (`G.wind.xy`, `G.time.x`, scaled by `wind_bend`) at BOTH `t = G.time.x` AND `t_prev = G.time.x - G.time.y`!
     - Curve the blade along its height fraction `h_frac in {0.0, 0.5, 1.0}` (`bend = h_frac * h_frac`) with a slight camera-facing twist so edge-on blades don't disappear to sub-pixel hairlines!
     - Write **exact motion vector (`clip_nj`, `prev_clip_nj`)** into the velocity buffer so TAA stays razor-sharp on blowing grass!
   - **Fragment shading (exact same lighting units as `forward.wgsl`!):**
     - Blend `base_rgb` → `tip_rgb` along `h_frac`, darken root gently (`ao = mix(0.45, 1.0, h_frac)`).
     - Curved blade normal tilted slightly across blade width for rounded volume + tilted up toward sky normal.
     - Direct sun lighting (`G.sun_dir`, `G.sun_color`) with `eval_sun_shadow` (from existing shadow map bind group!) + **soft warm translucent backlight** when the sun is behind the blade (`pow(clamp(dot(view_dir, -sun_dir), 0.0, 1.0), 3.0) * 0.35 * h_frac`)!
     - Sky ambient irradiance matching `forward.wgsl` + aerial perspective fog (`aerial_perspective`) + pre-expose by `G.exposure.x`!
   - **Render pass integration (`renderer.rs`):**
     - Draw `GrassPass` when `frame.grass` is `Some(...)` (with `patch.is_some()`), writing into the HDR colour target, reverse-Z depth buffer (test `Greater`, write `true`!), and velocity target (matching `ForwardPass` attachments so TAA + GTAO/post work seamlessly!).
     - Record pass timing under `"grass"` in `FrameStats`!

## Acceptance criteria (all must pass)

A1. `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -- --nocapture` passes with 0 failures, including new tests:
    - **Mip alpha-coverage unit test:** generate a synthetic 64×64 leaf-alpha texture (~42% coverage at cutoff `0.43`), run `build_mips_cutout`, verify mips 1, 2, 3, and 4 all preserve passing coverage within `±0.05` of mip 0 (whereas naive `build_mips` drifts down!).
    - **Toroidal wrap math unit test (exact Blueprint Bin `brunosimon/folio-2025` fixture!):** `S = 40`, center `(-2, 3)`, anchor `(19, -19)` -> wrapped `(-21, 21)`; `+20` and `-20` both map to `-20`; `-21` maps to `+19` (proving floor-based modulo works across negative coordinates!).
    - **GPU headless grass render test:** create a headless `Renderer`, populate a flat ground plane + `GrassField` (`grid_n = 128`, `radius_m = 40`, green grass patch with a zero-density road stripe down the middle), render 2 frames, verify `gpu_errors == 0`, non-black image, green pixels visibly present, and moving `center_xz` by 10 m does NOT trigger buffer reallocation or errors!
A2. `nice -n 10 cargo build --release --workspace` succeeds with 0 errors and 0 new warnings in `nocturne_render`.
A3. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).

## Finishing

Do NOT run `git commit` or `git push`. Report exact files changed, test counts (including mip coverage numbers & GPU grass test pass timing), and A1–A3 results.
