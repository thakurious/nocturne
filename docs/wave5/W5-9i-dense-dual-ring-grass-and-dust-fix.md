# W5-9i — Dense Dual-Ring Flowing Grass & Multi-Biome Dust Overlay Fix

## Visual Audit Findings on W5-9h (`review7`)
Inspecting `/data/kestrel-scratch/w5-foliage/review7/{grassland_low,forest_floor,forest,grassland}.png` exposed two major root causes behind the remaining "sparse dark hairs on pale muddy ground" look:

1. **Kestrel's desert dust overlay was leaking onto the entire 5×5 km multi-biome world.**
   - `terrainscene` built `RenderSettings::preset(High)` (which defaults to `material.dust = 0.5, material.skirt = 0.7` for Kestrel's desert compound).
   - Because the multi-biome terrain uses a single-layer triplanar `MaterialDesc::standard` (`m.ids.z == 1u`, `m.ids.y == 0u`), `material_textures.wgsl::world_overlays` painted bright tan desert dust (`vec3f(0.34, 0.25, 0.15)`) in repeating 3.3 m blotches/stripes over the green Grassland (`[0.058, 0.108, 0.022]`) and Forest (`[0.036, 0.064, 0.018]`) terrain.
   - This both caused visible 3.3 m beige stripes across the distant hills in `forest.png` / `grassland.png` and inverted the grass-to-ground contrast (pale beige mud with dark green hairs).
2. **Single uniform toroidal square (`288×288` over `92×92 m`) was 9× too sparse in the foreground and wasted ~82% of anchors off-screen.**
   - `cell = 0.319 m` × 4 thin `2.6 cm` blades = only `39 blades/m²` (~10% horizontal pixel fill → 90% bare ground visible, plus 1-px stair-step aliasing).
   - `side_raw = flow_side + face_side * (0.35 * edge_on)` also lacked sign alignment (`dot(flow_side, face_side) < 0` shrunk/twisted ribbons).

## Goal
Make `grassland_low` and `forest_floor` read as **dense, continuous, plush, sunlit *Ghost of Tsushima*–style flowing grass carpets** (zero naked ground gaps, zero cornfield leaves, zero 1-px stair-stepping, zero desert-dust stripes on green hills) while maintaining **>= 65 FPS @ 1920×1200 High DRS-off** on Intel Arc 140V.

## Owned Files (ONLY modify these files)
- `engine/crates/nocturne_render/src/passes/grass.rs`
- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `engine/crates/nocturne_foliage/src/presets.rs`
- `tools/lab/src/terrainscene.rs`
- `tools/lab/src/app.rs`
- `engine/samples/src/foliage_world.rs`

Do NOT touch any `Cargo.toml`, Kestrel crate, `nocturne_terrain`, or `docs/` files. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

## Exact Specification

### 1. Disable Kestrel's Desert Dust & Compound Skirt on Multi-Biome Terrain Scenes
- In `tools/lab/src/terrainscene.rs`, add a helper `pub fn terrain_render_settings(preset: QualityPreset) -> RenderSettings` that starts from `RenderSettings::preset(preset)` and sets:
  - `settings.material.dust = 0.0;`
  - `settings.material.skirt = 0.0;`
- Use `terrain_render_settings` in `terrainscene::capture`, `terrainscene::bench`, and in `tools/lab/src/app.rs` whenever `scene == SceneKind::Terrain` (calling `cli.apply_overrides(&mut settings)` *after* so explicit `--knob dust=...` overrides still work).
- In `engine/samples/src/foliage_world.rs`, also set `settings.material.dust = 0.0; settings.material.skirt = 0.0;` on the sample's `RenderSettings` so the reference sample shows clean multi-biome terrain.
- Do NOT alter `RenderSettings::preset(...)` in `nocturne_render/src/settings.rs` so Kestrel's desert compound look stays 100% unchanged.

### 2. Dual-Ring Frustum-Biased Toroidal Grass (`passes/grass.rs` + `shaders/grass.wgsl`)
Upgrade `GrassPass` (keeping `GrassField` and `GrassPatchData` public API 100% unchanged!) to draw **two nested frustum-biased toroidal rings** inside the single `"grass"` render pass:

- **Blade geometry (`passes/grass.rs`):**
  - `pub const BLADES_PER_ANCHOR: u32 = 6;`
  - `pub const VERTS_PER_BLADE: u32 = 7;` (quadratic Bézier stations `t = 0.0, 0.33, 0.67, 1.0`, zero alpha cutout / zero discard)
  - `pub const INDICES_PER_BLADE: usize = 15;`
  - `BLADE_INDICES: [u16; 90]` (6 blades × 15 indices = 90 indices / 30 triangles per anchor).
  - Update the unit test in `passes/grass.rs` (`six_blade_bezier_index_layout_matches_7_vertex_strips`) to assert `BLADES_PER_ANCHOR == 6`, `90` indices, `42` vertices, `30` triangles.

- **Two persistent static anchor buffers + two uniform buffers / bind groups (`passes/grass.rs`):**
  - Keep `GrassPass::anchor_rebuilds` incrementing by **1** (NOT 2!) whenever `(grid_n, radius_m)` changes so `renderer.rs`'s `assert_eq!(r.grass.anchor_rebuilds, 1)` continues to pass!
  - Given `radius_m = grass.radius_m` and `grid_n = grass.grid_n.clamp(32, 320)`:
    - **Ring 0 (Near Plush Carpet):**
      - `near_radius = (radius_m * 0.34).clamp(10.0, 16.0)` (for `44.0 m` → `14.96 m`, `S0 = 29.92 m`).
      - `near_grid_n = ((grid_n as f32 * 0.78).round() as u32).clamp(32, 232)` (for `288` → `224`, `50,176` anchors, `cell0 = 0.1336 m` → **`336 blades/m²`**!).
      - Frustum-biased toroidal center: `c0 = [center[0] + fwd_x * (0.50 * near_radius), center[1] + fwd_z * (0.50 * near_radius)]`.
        (Toroidal wrap `floor((anchor - c0 + 0.5*S0) / S0)` keeps every anchor 100% world-locked when `c0` moves or turns!)
    - **Ring 1 (Mid/Far Rolling Carpet):**
      - `far_radius = radius_m` (`44.0 m`, `S1 = 88.0 m`).
      - `far_grid_n = near_grid_n` (`224`, `50,176` anchors, `cell1 = 0.393 m`).
      - Frustum-biased toroidal center: `c1 = [center[0] + fwd_x * (0.38 * far_radius), center[1] + fwd_z * (0.38 * far_radius)]` (covers out to **`60.7 m` ahead** of the camera!).
  - `GrassUniforms` adds `ring: [f32; 4]`:
    - Ring 0: `ring = [c0[0], c0[1], 0.0, 1.0]` (`ring.z == 0.0` signals Ring 0; `ring.w = 1.0` width scale).
    - Ring 1: `ring = [c0[0], c0[1], near_radius, 2.15]` (`ring.z > 0.0` signals Ring 1 with inner-hole center `c0` and radius `near_radius`; `ring.w = 2.15` width compensation so Ring 1 matches Ring 0's visual ground coverage seamlessly!).
  - Maintain two uniform buffers (`uniform_buf_near`, `uniform_buf_far`) and two bind groups (`patch_bg_near`, `patch_bg_far`) sharing the same 3 patch textures (`height_view`, `color_view`, `tip_view`), plus `last_uniform_near` / `last_uniform_far` change guards so stationary frames do zero uniform uploads.
  - Inside `GrassPass::record`, open **one** render pass (`begin_render_pass`), draw Ring 0 (`draw_indexed(0..90, 0, 0..near_count)`), then bind `patch_bg_far` + `anchors_far` and draw Ring 1 (`draw_indexed(0..60, 0, 0..far_count)` — **only 4 blades per anchor (`0..60` indices)** for Ring 1!).
  - Increment `ctx.counters.draw_calls += 2`, `ctx.counters.triangles += 30 * near_count + 20 * far_count`, `ctx.counters.instances += near_count + far_count`, and `self.draws += 1`.

### 3. Plush Two-Tier Flowing Blades, Sign-Fixed Ribbons & Sunlit Shading (`shaders/grass.wgsl`)
- **Ring handoff (seamless, zero pop, zero inner overdraw):**
  - Compute `wave_macro = grass_value_noise(wrapped * 0.05)` and `wave_mid = grass_value_noise(wrapped * 0.18)` and `wave_micro = grass_value_noise(wrapped * 0.55)`.
  - Define `is_far_ring = U.ring.z > 0.5;`.
  - Compute `edge_noise_near = (wave_macro - 0.5) * (0.18 * near_r) + (wave_mid - 0.5) * (0.08 * near_r)` where `near_r = select(U.center_radius.z, U.ring.z, is_far_ring)`.
  - For **Ring 0** (`!is_far_ring`):
    - `d0 = length(wrapped - U.center_radius.xy)`.
    - `dist_fade = 1.0 - smoothstep(0.74 * near_r, 0.98 * near_r, d0 + edge_noise_near)`.
    - If `dist_fade <= 0.001` → `collapsed_vertex()`.
  - For **Ring 1** (`is_far_ring`):
    - `d0 = length(wrapped - U.ring.xy)`.
    - Early exit BEFORE heavy texture/noise if `length(wrapped0 - U.ring.xy) < 0.60 * U.ring.z` → `collapsed_vertex()`.
    - `inner_fade = smoothstep(0.72 * U.ring.z, 0.96 * U.ring.z, d0 + edge_noise_near)`.
    - `edge_dist = length(wrapped - U.center_radius.xy)`.
    - `edge_noise_far = (wave_macro - 0.5) * (0.28 * radius) + (wave_mid - 0.5) * (0.10 * radius)`.
    - `outer_fade = 1.0 - smoothstep(0.46 * radius, 0.96 * radius, edge_dist + edge_noise_far)`.
    - `dist_fade = inner_fade * outer_fade`.
    - If `dist_fade <= 0.001` → `collapsed_vertex()`.
  - Remove the old `d_near`/`d_far` `blade_limit` culling on Ring 0 (all 6 blades render across Ring 0's compact 15 m radius!). On Ring 1, indices already draw 4 blades (`0..60`), and beyond `0.62 * radius` you may thin `blade_idx >= 2u` with `width_lod = 1.45` to keep distant GPU cost tiny.

- **Two-tier meadow carpet (`blade_idx` 0..2 vs 3..5):**
  - Keep uniform disc spread across the whole cell (`place_r = sqrt(rnd_r) * 0.62 * cell`) so blades weave evenly everywhere without pinched V-tufts.
  - **Under-carpet tier (`!is_far_ring && blade_idx < 3u`):**
    - `tier_h = 0.62 + 0.22 * rnd_h` (shorter lush under-layer), `tier_w = 1.20` (slightly broader soft blades), stronger graceful lay (`lean_mul = 0.72 + 0.32 * rnd_arch`, `tip_y_scale = 0.62`) so the ground beneath is **completely blanketed** even when viewed steeply downward!
  - **Flowing crest tier (`is_far_ring || blade_idx >= 3u`):**
    - `tier_h = 0.88 + 0.44 * rnd_h` (tall sweeping meadow blades arching gracefully above the under-carpet), `tier_w = 1.0`, flowing arch (`lean_mul = 0.58 + 0.38 * rnd_arch`, `tip_y_scale = 0.74`).
  - Keep exact `now`/`prev` positions for TAA velocity!

- **Plush width + sign-fixed ribbon orientation + AA floor:**
  - `base_w = max(hd.w, 0.0) * (2.35 + 0.70 * rnd_w) * tier_w * U.ring.w * width_lod * sqrt(max(dist_fade, 0.0))` (~`4.0–5.2 cm` base in Grassland Ring 0, tapering smoothly along `pow(max(1.0 - h_frac, 0.0), 0.78)` to a soft delicate tip).
  - View-distance anti-aliasing floor (eliminates 1-px stair-stepping):
    - `let cam_dist = length(G.camera_pos.xyz - center_now);`
    - `let min_half_w = cam_dist * 0.0015 * (1.0 - 0.55 * h_frac) * smoothstep(0.0, 0.25, dist_fade);`
    - `let half_w = max(0.5 * base_w * pow(max(1.0 - h_frac, 0.0), 0.78), min_half_w);`
  - **Fix `side_dir` sign bug:**
    ```wgsl
    let flow_side = vec2f(-flow_dir.y, flow_dir.x);
    let to_cam_v = G.camera_pos.xz - blade_xz;
    let to_cam = to_cam_v / max(length(to_cam_v), 1e-4);
    let face_side_raw = vec2f(-to_cam.y, to_cam.x);
    let face_side = select(-face_side_raw, face_side_raw, dot(flow_side, face_side_raw) >= 0.0);
    let side_dir = normalize(mix(flow_side, face_side, 0.55));
    ```

- **Ghost of Tsushima sunlit lighting & wind-wave shimmer (`fs_main`):**
  - Keep silky terrain-blended normal: `n = normalize(mix(vec3f(0.0, 1.0, 0.0), bn, 0.16))`.
  - Soften root AO floor so roots never turn black: `ao = mix(0.60, 1.0, pow(t, 0.60))`.
  - Soft wrap diffuse + rolling wave crest sheen:
    - `let wrap_ndl = clamp((dot(n, sun_l) + 0.28) / 1.28, 0.0, 1.0);`
    - `let crest = 0.22 * gust * t;`
    - `let direct = albedo * (G.sun_illum.xyz / PI) * ((wrap_ndl * sun_vis + crest * (0.35 + 0.65 * sun_vis)) * ao);`
  - Warm golden-green sunlit specular sheen (`pow(max(dot(n, h_vec), 0.0), 18.0) * 0.20 * t * sun_vis * (0.55 + 0.45 * gust)`) + warm backlit translucency (`0.65 * t * max(sun_vis, 0.22)`).
  - Far albedo blend (`far_blend = smoothstep(0.55 * radius, 0.96 * radius, edge_dist) * 0.50`, only active on Ring 1 or near outer edge) blending gently toward `in.base_rgb * 1.25` so distant waves melt invisibly into the green hills.

### 4. Harmonized Sunlit Meadow & Woodland Floor Presets (`presets.rs` + `terrainscene.rs`)
- In `engine/crates/nocturne_foliage/src/presets.rs` (preserve test-checked `density` 0.92/0.98 and `blade_width_m` 0.016/0.017 and all species names!):
  - **Forest (`1`):** `min_height_m: 0.28`, `max_height_m: 0.52`, `base_color: [0.026, 0.056, 0.012]`, `tip_color: [0.078, 0.152, 0.026]`, `wind_bend: 0.35`.
  - **Grassland (`3`):** `min_height_m: 0.42`, `max_height_m: 0.76`, `base_color: [0.044, 0.086, 0.016]`, `tip_color: [0.135, 0.235, 0.038]`, `wind_bend: 0.62`.
  - **RiverBed (`5`) & Oasis (`7`):** `min_height_m: 0.30`, `max_height_m: 0.62`, `base_color: [0.024, 0.058, 0.012]`, `tip_color: [0.075, 0.165, 0.026]`.
- In `tools/lab/src/terrainscene.rs`:
  - `GRASS_RADIUS_M = 44.0`
  - `GRASS_GRID_N = 288`
  - `GRASS_SPAN_M = 160.0` (guarantees Ring 1's 60.7 m forward reach always stays inside the grass patch!)
  - `GRASS_BLADES_PER_ANCHOR = 6` (update `bench_summary` / capture log blade count calculation to reflect Ring 0 + Ring 1 or `near_n^2 * 6 + far_n^2 * 4`).

## Acceptance Criteria
1. **A1 (Unit & GPU tests):**
   - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 100% pass (including `renderer.rs`'s `anchor_rebuilds == 1` and the updated 6-blade index test).
   - `nice -n 10 cargo test --release -p nocturne_terrain -p nocturne_foliage -p nocturne_lab` — 100% pass.
   - `nice -n 10 python3 tools/check_docs.py` — exit 0.
2. **A2 (Zero-error captures in `/data/kestrel-scratch/w5-foliage/review8` and `review8-motion`):**
   - Capture `grassland_low,forest_floor,mountain_pines,desert_close,forest,grassland` at `1280x800` High into `/data/kestrel-scratch/w5-foliage/review8`.
   - Capture 6-frame motion (`NOCTURNE_TERRAIN_MOTION_FRAMES=6`) for `grassland_low,forest_floor` into `/data/kestrel-scratch/w5-foliage/review8-motion`.
   - Confirm 0 wgpu validation errors.
3. **A3 (Performance gate @ 1920×1200 High DRS-off):**
   - Run 4 s pipelined terrain bench (`--scene terrain --bench --pipelined --size 1920x1200 --preset high --drs off --seconds 4`).
   - Report `avg_fps`, `p99_ms`, `grass` GPU pass ms, `impostors` ms, and `peak_upload_ms`. Target: **`avg_fps >= 65.0`** (hard floor `>= 60.0`).
