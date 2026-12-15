# W5-9h — Ghost of Tsushima–Style Soft Flowing Curved Grass (Coherent Wind Waves, Velvety Shading, Smooth Ground)

**Wave:** 5 (Batch 3b — Final Grass Craft Upgrade)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Hard Architectural Rule:** 100% engine-native inside `engine/crates/nocturne_render/` (`passes/grass.rs`, `shaders/grass.wgsl`), keeping `GrassField` / `GrassPatchData` API completely unchanged!

---

## 1. Why Review 6 Still Looked Like "Spikes Buried in Ground" (vs Ghost of Tsushima)

Review 6 fixed the color and got `90.3 FPS`, **but** alpha-cutout pinched-root V-tufts still read as **separate spiky vertical bunches stuck into lumpy bare clay** — the opposite of *Ghost of Tsushima*'s famous soft, smooth, flowing sea of grass.

**The 5 exact GDC 2021 *Ghost of Tsushima* techniques implemented here:**
1. **Coherent Flowing Wind Sweep (NOT random vertical spikes!):** All blades in a 10 m patch sweep smoothly together at **`45°–68°`** along a curling world-space wind flow field (`swirl + rolling gust waves`). Leaning blades overlap their neighbors horizontally like soft flowing fur/waves, sealing the ground softly without wide corn leaves or pinched V-bunches!
2. **Continuous Uniform-Organic Blade Distribution (NO pinched clumps with bare gaps!):** Pure smooth 7-vertex quadratic Bézier blades scattered continuously across every `0.32 m` cell (`4` smooth blades per anchor × `288²` anchors = `331,776` flowing blades, average spacing `~15 cm` everywhere, zero isolated pineapple bunches!).
3. **View-Assisted Ribbon Softening:** Gently twist each blade's cross-width toward the camera when viewed edge-on so thin curving blades stay velvety and continuous instead of aliasing into harsh 1-pixel slits.
4. **Silky Terrain-Blended Normal + Seamless Root-to-Ground Color + Rolling Wind Sheen:**
   - Shading normal = `82% +Y` + `18%` smooth blade curve (zero harsh faceted strips!).
   - Root color matches the terrain tint cleanly and grades softly up to sunlit chlorophyll green at the arching tip, with soft golden-green specular sheen + backlit translucency glowing along the rolling wind-wave crests!
5. **Smooth Organic Terrain Underneath:** Lower `terrain_pbr_texture`'s exaggerated `NORMAL_STRENGTH` (`1.8` → `0.65`) so ground under meadows looks soft and natural instead of lumpy Worley pebbles!

---

## 2. Exact Engineering Specification

### 2.1 Smooth 4-Blade Flowing Bézier Geometry (`engine/crates/nocturne_render/src/passes/grass.rs`)

- Replace the 4 alpha-cutout quad cards with **4 smooth 7-vertex, 5-triangle quadratic Bézier blades per anchor** (`28` vertices, `60` indices = `20` triangles per anchor):
  - Stations along each blade (`local_vi = vi % 7u`, `blade_idx = vi / 7u`):
    - `0, 1`: `t = 0.0`, `side = -1, +1`
    - `2, 3`: `t = 0.33`, `side = -1, +1`
    - `4, 5`: `t = 0.67`, `side = -1, +1`
    - `6`: `t = 1.0`, `side = 0.0` (tapered graceful tip)
  - Local indices per blade `b` (`base = b * 7`): `[0,1,3, 0,3,2, 2,3,5, 2,5,4, 4,5,6]` (`15` indices × `4` blades = `60` indices).
- **Remove the alpha-cutout tuft texture array from `GrassPass`** (zero `discard`, zero alpha-test crunch, zero pixel aliasing — pure smooth geometry with TAA!). Keep Group 3 clean with just bindings `0` (`GrassUniforms`), `1` (`height_density`), `2` (`color_wind`), `3` (`tip_color`)!
  - Remove `debug_tuft_contact_sheet` and the tuft-atlas tests cleanly; keep all toroidal wrap, anchor determinism, zero-upload camera move, and GPU render tests green (add a unit test verifying the `4 × 7`-vertex `60`-index smooth Bézier layout!).

### 2.2 Ghost of Tsushima Coherent Wind Flow & Silky Shading (`engine/crates/nocturne_render/src/shaders/grass.wgsl`)

1. **Continuous Organic Placement (ZERO Pinched Clumps, ZERO Grid Rows):**
   - Keep floor-based toroidal wrap around `center` + smooth world-space ±0.65 cell warp (`wrapped`).
   - Spread the 4 blades of each anchor **evenly-yet-randomly across the entire cell** (`offset_r = sqrt(rnd_r) * 0.58 * cell` at independent random angles — NOT pinched at one center point!), so blades weave into a **single continuous velvety meadow**!
   - Keep fast vertex frustum culling (behind camera & outside horizontal clip bounds) and distance-adaptive LOD:
     - `cam_d <= 0.38 * radius`: all **4** blades (`width_lod = 1.0`)
     - `0.38 * radius < cam_d <= 0.68 * radius`: **3** blades (`width_lod = 1.30`)
     - `cam_d > 0.68 * radius`: **2** blades (`width_lod = 1.65`)
2. **Coherent Flowing Wind Field & Graceful 45°–68° Arch (THE KEY!):**
   - Compute base wind direction `base_dir` from `G.wind.xy` (default `normalize(vec2f(0.85, 0.52))` when wind speed is small so grass STILL has a gentle natural prevailing-breeze lay even in light wind, while actual *motion* stops when `length(G.wind.xy) <= 1e-3`!).
   - Broad sweeping wind swirl across the hills:
     - `swirl_angle = (grass_value_noise(blade_xz * 0.032) - 0.5) * 1.10 + (rnd_angle - 0.5) * 0.45` (coherent broad currents ±31° + gentle per-blade organic ±13° — blades flow **together** like soft fur/hair instead of fighting in spiky V-shapes!).
     - Rotate `base_dir` by `swirl_angle` → `flow_dir`.
   - Rolling gust wave sweeping across the meadow:
     - `speed = length(G.wind.xy);`
     - `wave_phase_now = dot(blade_xz, base_dir) * 0.24 - G.time.x * (1.35 + 0.28 * min(speed, 10.0)) + grass_value_noise(blade_xz * 0.075) * 4.2;`
     - `wave_phase_prev = dot(blade_xz, base_dir) * 0.24 - (G.time.x - G.time.y) * (1.35 + 0.28 * min(speed, 10.0)) + grass_value_noise(blade_xz * 0.075) * 4.2;`
     - `gust_now = select(0.35, 0.5 + 0.5 * sin(wave_phase_now), speed > 1e-3);`
     - `gust_prev = select(0.35, 0.5 + 0.5 * sin(wave_phase_prev), speed > 1e-3);`
   - **Smooth Sweeping Quadratic Bézier Arc (Overlapping Like Waves!):**
     - Blade length `H = max(hd.z, 0.0) * height_mul * (0.72 + 0.52 * rnd_h) * dist_fade` (with smooth organic macro height waves `mix(0.68, 1.32, h_wave)`).
     - Horizontal sweeping lean:
       - `lean_now = H * (0.58 + 0.36 * rnd_arch + 0.38 * gust_now * wind_bend)`
       - `lean_prev = H * (0.58 + 0.36 * rnd_arch + 0.38 * gust_prev * wind_bend)`
     - Graceful arched tip height (blades bend over cleanly to `~45°–68°`!):
       - `tip_y_now = H * clamp(0.76 - 0.22 * rnd_arch - 0.18 * gust_now * wind_bend, 0.32, 0.78)`
       - `tip_y_prev = H * clamp(0.76 - 0.22 * rnd_arch - 0.18 * gust_prev * wind_bend, 0.32, 0.78)`
     - Control points:
       - `P0 = vec3f(blade_xz.x, ground_y - 0.035, blade_xz.y)`
       - `P1_now = P0 + vec3f(flow_dir.x * lean_now * 0.30, H * 0.56, flow_dir.y * lean_now * 0.30)`
       - `P2_now = P0 + vec3f(flow_dir.x * lean_now, tip_y_now, flow_dir.y * lean_now)`
       - (Same for `P1_prev`, `P2_prev` so TAA motion vectors are 100% exact!)
     - **Slender, Soft Ribbon Width + View-Assisted Softening:**
       - `base_w = max(hd.w, 0.0) * (1.35 + 0.45 * rnd_w) * width_lod * sqrt(dist_fade)` (for Grassland `hd.w = 0.019`, base is `~2.6–3.4 cm`, tapering along `pow(1.0 - t, 0.72)` to `~1.5 cm` at mid-arch and `0` at tip — slender & graceful, NEVER 12 cm corn!).
       - Orient ribbon width perpendicular to `flow_dir`, gently blended `35%` toward camera-facing `face_side` when edge-on so blades stay smooth and lush from every angle!
3. **Soft, Velvety Ghost of Tsushima Shading (`fs_main`):**
   - **Silky terrain-blended normal:** `n = normalize(mix(vec3f(0.0, 1.0, 0.0), in.normal, 0.18))` — ZERO harsh faceted strips!
   - **Seamless Root-to-Tip Color Gradient:**
     - `var albedo = mix(in.base_rgb, in.tip_rgb, smoothstep(0.0, 1.0, t));`
     - Subtle broad sunlit meadow waves (emerald ↔ warm sunlit green drift from world macro noise + gentle `±8%` per-blade variation — smooth and cohesive, NOT noisy!).
     - **Rolling wind-wave crest sheen:** pass `gust_now` from `vs_main` (e.g. in `VsOut`) so wave crests where blades bend together catch a **soft velvety sun highlight (`+0.12 * gust * t`) and warm golden-green backlit subsurface translucency** (`pow(clamp(dot(v, -sun_l), 0.0, 1.0), 2.2) * 0.55 * t * max(sun_vis, 0.20)`), creating iconic sweeping sunlit ripples across the meadow!
     - Soft root AO: `ao = mix(0.42, 1.0, pow(t, 0.65))` (grounded depth without harsh dark black dots!).
     - Noise-warped outer distance fade (`0.42 * radius .. 0.96 * radius`) + smooth far albedo blend (`60%` toward terrain-matched `base_rgb * 1.35` over `0.45 * radius .. 0.95 * radius`) so the far edge melts invisibly into the hillside!

### 2.3 Tune Dimensions, Density & Soft Terrain Micro-Normal (`presets.rs`, `terrainscene.rs`)

- In `engine/crates/nocturne_foliage/src/presets.rs`:
  - Keep existing test-compatible densities (`0.92` Forest, `0.98` Grassland) and widths (`0.017` Grassland, `0.016` Forest — wait: `grass.wgsl` scales `hd.w * 1.45` so `0.017 → 2.5 cm` slender arched ribbons!).
  - Tune heights for graceful sweeping arches (remember an arched blade's vertical height is `~0.65 × H`, so `H = 0.32..0.58 m` arches gracefully to `~0.20..0.38 m` off the ground!):
    - **Grassland (`3`):** `min_height_m: 0.30`, `max_height_m: 0.56`, `base_color: [0.032, 0.072, 0.014]` (matches Grassland terrain tint seamlessly!), `tip_color: [0.095, 0.175, 0.028]` (soft lush sunlit meadow green!).
    - **Forest (`1`):** `min_height_m: 0.20`, `max_height_m: 0.38`, `base_color: [0.018, 0.048, 0.010]`, `tip_color: [0.048, 0.112, 0.018]` (matches ferns & dark woodland soil!).
    - **Mountains (`0`):** `min_height_m: 0.12`, `max_height_m: 0.26`, `base_color: [0.026, 0.048, 0.014]`, `tip_color: [0.068, 0.105, 0.032]`.
    - **Desert (`2`):** `min_height_m: 0.16`, `max_height_m: 0.34`, `base_color: [0.075, 0.062, 0.028]`, `tip_color: [0.16, 0.135, 0.065]`.
- In `tools/lab/src/terrainscene.rs`:
  - `GRASS_RADIUS_M = 46.0`, `GRASS_GRID_N = 288` (`82,944` anchors × 4 flowing blades = **`331,776`** smooth arched blades!), `GRASS_SPAN_M = 132.0`, `GRASS_REBUILD_DIST_M = 14.0` (tune `GRASS_GRID_N` within `256..288` if needed to hold **`>= 75 FPS`** @ 1920×1200 High DRS off!).
  - Soften `terrain_pbr_texture` `NORMAL_STRENGTH` from `1.8` → **`0.65`** so the ground beneath meadows looks like soft organic soil/turf instead of lumpy wet clay cobblestones!
  - Remove the `NOCTURNE_DUMP_GRASS_TUFTS` call (since tuft texture array is removed).

---

## 3. Owned Files (Strict Scope)

Edit ONLY these 4 files:
- `engine/crates/nocturne_render/src/passes/grass.rs`
- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `engine/crates/nocturne_foliage/src/presets.rs`
- `tools/lab/src/terrainscene.rs`

Do NOT edit `Cargo.toml`, `kestrel*`, or run `git commit` / `git reset` / `git checkout` / `git stash`.

---

## 4. Acceptance Criteria (All Must Pass)

- **A1 — Unit & GPU Tests:**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 0 failures.
  - `nice -n 10 cargo test --release -p nocturne_terrain -p nocturne_foliage -p nocturne_lab` — 0 failures.
  - `nice -n 10 python3 -I tools/check_docs.py` — exits 0.
- **A2 — Fresh Review 7 Captures + Motion Sequence:**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture grassland_low,forest_floor,mountain_pines,desert_close,forest,grassland --out /data/kestrel-scratch/w5-foliage/review7 --size 1280x800 --time-of-day 10.5`
  - `NOCTURNE_TERRAIN_MOTION_FRAMES=6 flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture grassland_low,forest_floor --out /data/kestrel-scratch/w5-foliage/review7-motion --size 1280x800 --time-of-day 10.5`
  - 0 wgpu errors, all PNGs non-black.
- **A3 — 1920×1200 Live Streaming Benchmark (High, DRS off, Pipelined):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --size 1920x1200 --preset high --pipelined --drs off --seconds 4`
  - 0 wgpu errors, `avg_fps >= 70.0` (hard floor `>= 65.0`), report full JSON including `pass_gpu_ms.grass`.
