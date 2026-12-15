# W5-9j — Seamless Dual-Ring Grass Handoff, Horizon Melt & Alpine Snow Fade

## Visual Audit Findings on W5-9i (`review8`)
`review8` (`73.95 FPS`, `grass 3.53 ms`, `0` wgpu errors) transformed `grassland_low` and `forest_floor` into dense, plush, flowing grass carpets and completely eliminated Kestrel's 3.3 m beige desert-dust stripes across the 5×5 km world. Three specific remaining seams were caught in the `review8` audit:

1. **Curved Ring 0 → Ring 1 seam ridge in `grassland_low.png` and `mountain_pines.png`:**
   - Shrinking `H` via `dist_fade` in the Ring 0 ↔ Ring 1 overlap band mowed a visible half-height trench at `~0.85 * near_r`, and giving Ring 1 all-crest heights (`tier_h = 0.88..1.32`) while Ring 0 mixed under-carpet (`0.62..0.82`) + crest (`0.88..1.32`) created a sharp height step right outside Ring 0.
2. **Slight outer horizon luminance step on the left of `grassland_low.png`:**
   - Outer Ring 1 (`~55 m`) stayed brighter lime-chartreuse than the olive-green terrain behind it (`[0.058, 0.108, 0.022]`) because `far_blend` only blended 50% and left `crest`/`sheen`/`backlight` active at the outer edge.
3. **Green alpine grass sprouting on white snow slopes in `mountain_pines.png`:**
   - `sample_grass_at` faded snow only across `0.25..0.35`, whereas terrain vertex colour already looks snowy white at `sample.snow >= 0.12..0.28`, and `Mountains` grass tint was bright lawn green.

## Owned Files (ONLY modify these 4 files)
- `engine/crates/nocturne_render/src/passes/grass.rs`
- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `engine/crates/nocturne_foliage/src/presets.rs`
- `engine/crates/nocturne_foliage/src/palette.rs`

Do NOT touch any `Cargo.toml`, Kestrel crate, `nocturne_terrain`, `tools/lab`, or `docs/` files. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

## Exact Specification

### 1. Stochastic Full-Height Ring 0 ↔ Ring 1 Handoff (`passes/grass.rs` + `shaders/grass.wgsl`)
- In `passes/grass.rs`:
  - Change Ring 1's `ring.w` width scale from `2.15` to **`1.70`** (matches Ring 0's widened transition blades smoothly without over-bulking Ring 1).
- In `shaders/grass.wgsl`:
  - **Wide wavy handoff band:** compute `near_r = select(U.center_radius.z, U.ring.z, is_far_ring)` and `near_center = select(U.center_radius.xy, U.ring.xy, is_far_ring)`.
  - Compute `d0 = length(wrapped - near_center)` and `edge_noise_near = (wave_macro - 0.5) * (0.24 * near_r) + (wave_mid - 0.5) * (0.10 * near_r)`.
  - Define `t_band = smoothstep(0.48 * near_r, 0.98 * near_r, d0 + edge_noise_near)`.
  - Compute deterministic per-(anchor, blade) handoff roll `let h_rnd = blade_rand(cs, 14.0);`.
  - **For Ring 0 (`!is_far_ring`):**
    - NEVER shrink `H` across `t_band` (`dist_fade = 1.0`, `horizon_fade = 0.0`).
    - Instead, thin blades stochastically across `t_band`: if `d0 + edge_noise_near >= 0.98 * near_r || h_rnd < t_band` → `collapsed_vertex()`.
    - Gently widen surviving Ring 0 blades across the band (`handoff_w = 1.0 + 0.45 * t_band`) so they thicken smoothly toward Ring 1's `1.70` width.
  - **For Ring 1 (`is_far_ring`):**
    - Early-exit before heavy work if `length(wrapped0 - U.ring.xy) < 0.36 * U.ring.z` → `collapsed_vertex()`.
    - Across `t_band`, admit blades stochastically: if `t_band <= 0.001 || h_rnd >= t_band` → `collapsed_vertex()`.
    - **NO inner height shrinkage!** Ring 1 enters at **100% full height**.
    - Give Ring 1 the **exact same 2-tier height mix** as Ring 0:
      - `is_under = (!is_far_ring && blade_idx < 3u) || (is_far_ring && blade_idx < 2u);`
      - `tier_h` and `tier_w` and `lean_mul` and `tip_y_scale` depend ONLY on `is_under` (NOT `is_far_ring`!), so Ring 0 and Ring 1 have **identical average height, profile, and silhouette**!
    - Compute outer horizon fade ONLY on Ring 1:
      - `edge_dist = length(wrapped - U.center_radius.xy)`.
      - `edge_noise_far = (wave_macro - 0.5) * (0.30 * radius) + (wave_mid - 0.5) * (0.12 * radius)`.
      - `outer_fade = 1.0 - smoothstep(0.50 * radius, 0.98 * radius, edge_dist + edge_noise_far)`.
      - `horizon_fade = smoothstep(0.35 * radius, 0.95 * radius, edge_dist + edge_noise_far)`.
      - `dist_fade = outer_fade` (if `dist_fade <= 0.001` → `collapsed_vertex()`).
    - Pass `horizon_fade` from `vs_main` to `fs_main` (add `@location(9) horizon_fade: f32` to `VsOut` / `FsIn`; `0.0` on Ring 0, `horizon_fade` on Ring 1).

### 2. Seamless Horizon Melt & Richer Velvety Wave Contrast (`shaders/grass.wgsl` + `presets.rs`)
- In `shaders/grass.wgsl` `fs_main`:
  - Slightly richer grounded root depth: `ao = mix(0.50, 1.0, pow(t, 0.66))`.
  - Broad velvety *Ghost of Tsushima* wave-band tonal depth: modulate `albedo` smoothly by `mix(vec3f(0.84, 0.96, 0.86), vec3f(1.14, 1.05, 0.80), clamp(in.drift, 0.0, 1.0))` and subtle gust luminance lift (`0.94 + 0.14 * gust * t`) so rolling wind waves read as rich sweeping emerald-to-sunlit-gold ribbons rather than flat lime.
  - **Seamless horizon melt using `in.horizon_fade`:**
    - `let hf = clamp(in.horizon_fade, 0.0, 1.0);`
    - Blend `albedo` up to **90%** toward the exact terrain-matched ground tone (`in.base_rgb * 1.18`) across `hf`!
    - Damp `crest`, `sheen`, `backlight`, and wrap-diffuse lift by `(1.0 - hf)` (and lift `ao` toward `1.0` by `mix(ao, 1.0, hf * 0.75)`) so the outer 20 m of Ring 1 matches the exact shaded radiance of the distant terrain mesh and melts invisibly into the hillside!
- In `engine/crates/nocturne_foliage/src/presets.rs` (preserve EVERY test-checked constant: `Mountains.density = 0.45`, `Forest.density = 0.92`, `Grassland.density = 0.98`, `blade_width_m` `0.016`/`0.017`, all species names!):
  - **Grassland (`3`):** refine `tip_color` slightly richer/more natural from `[0.135, 0.235, 0.038]` to `[0.108, 0.196, 0.030]` (keep `base_color: [0.044, 0.086, 0.016]`).
  - **Mountains (`0`):** muted natural alpine-tundra sedge tint `base_color: [0.036, 0.048, 0.022]`, `tip_color: [0.082, 0.098, 0.046]` (keep `density: 0.45`!).

### 3. Clean Alpine Snow-Edge Exclusion (`engine/crates/nocturne_foliage/src/palette.rs`)
- In `FoliageBlueprint::sample_grass_at`:
  - Keep `if sample.snow > 0.35 { density = 0.0; }` (or tighten hard cutoff to `0.28` — note `lib.rs` tests `s.snow > 0.36 => density == 0.0`, which still passes!) and smooth-fade grass out earlier across snow onset:
    `density *= 1.0 - smoothstep(0.08, 0.26, sample.snow);`
    `if sample.snow > 0.28 { density = 0.0; }`
  - So white snowbanks in `mountain_pines` stay crisp and snow-clean while lower snow-free slopes keep natural alpine sedge.

## Acceptance Criteria
1. **A1 (Unit & GPU tests + docs):**
   - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 100% pass.
   - `nice -n 10 cargo test --release -p nocturne_terrain -p nocturne_foliage -p nocturne_lab` — 100% pass.
   - `nice -n 10 python3 tools/check_docs.py` — exit 0.
2. **A2 (Zero-error captures in `/data/kestrel-scratch/w5-foliage/review9` and `review9-motion`):**
   - Capture `grassland_low,forest_floor,mountain_pines,desert_close,forest,grassland` at `1280x800` High into `/data/kestrel-scratch/w5-foliage/review9`.
   - Capture 6-frame motion (`NOCTURNE_TERRAIN_MOTION_FRAMES=6`) for `grassland_low,forest_floor` into `/data/kestrel-scratch/w5-foliage/review9-motion`.
   - Confirm 0 wgpu validation errors.
3. **A3 (Bench @ 1920×1200 High DRS-off, 4s pipelined):**
   - Run 4 s pipelined terrain bench (`--scene terrain --bench --pipelined --size 1920x1200 --preset high --drs off --seconds 4`).
   - Report `avg_fps`, `p99_ms`, `grass` ms, `impostors` ms, `peak_upload_ms`. Target `avg_fps >= 65.0`.
