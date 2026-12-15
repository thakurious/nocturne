# W5-9f — Procedural Multi-Blade Fine Grass Tuft Cards (Zero Corn Leaves, Zero Naked Ground)

**Wave:** 5 (Batch 3b — Final Grass Realism Fix)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Hard Architectural Rule:** 100% engine-native inside `engine/crates/nocturne_render/` (zero external texture files, zero game/map assumptions); `GrassField` / `GrassPatchData` public API remains completely unchanged!

---

## 1. Exact Problem Solved

Pure single-blade geometric ribbons hit a fundamental screen-space tradeoff:
- Wide ribbons (`10–12 cm`) cover the ground but look like corn leaves (Review 3).
- Slender ribbons (`1.7 cm`) look thin, but `11` blades per tussock leaves ~75% naked bare ground showing through (Review 4).

**The AAA Solution (Witcher 3 / Horizon / RDR2 / Ghost of Tsushima hybrid):**
Generate a **procedural 4-layer `256 × 256` multi-blade fine grass tuft texture array** once inside `GrassPass::new` (with **mip alpha-coverage preservation** so tufts never thin out or shimmer at distance!), where **each single curved Bézier card renders 18–22 razor-fine `5–8 mm` overlapping arched grass blades** with rich internal depth, dark crevices, and delicate tips. Draw **4 intersecting curved cards per tussock** (3 star-crossed upright curved cards + 1 angled ground-hugging fill card) — yielding **4+ MILLION individual fine grass blades**, **100% full ground coverage (zero naked dirt!)**, **zero corn leaves**, and **64% FEWER triangles per tussock** (`12 tris` vs `33 tris`)!

---

## 2. Detailed Technical Specification

### 2.1 Procedural 4-Layer Fine Grass Tuft Texture Array (`engine/crates/nocturne_render/src/passes/grass.rs`)

Inside `GrassPass::new`:
1. Generate 4 distinct `256 × 256` RGBA8 (`Rgba8Unorm`) tuft layers deterministically on CPU (< 15 ms once at startup):
   - **Layer 0 — Lush Meadow Grass Clump:** 22 slender curved blades (`3–6 px` wide at base = `~5–9 mm` in world space, tapering to `1 px` crisp tips), fanning organically from `v = 1.0` (bottom root) up to `v = 0.05..0.55` (varied arching heights across the card), with generous dense fill across the lower 60% of the card so zero bare ground peeks through!
   - **Layer 1 — Dense Splaying Ground-Cover Tuft:** 26 shorter, thickly-interwoven arching blades + small broad clover/sedge shoots densely filling the bottom 70% (`u ∈ [0.06, 0.94]`), designed specifically to seal the soil completely from overhead and grazing angles!
   - **Layer 2 — Woodland Sedge & Forest-Bed Clump:** 20 varied woodland grass/sedge fronds (slightly wider dark-shaded base leaves + fine arching tips) for lush forest floors!
   - **Layer 3 — Wild Meadow with Fine Seed Stalks:** 20 fine curved grass blades + 3–4 delicate tall grass seed-head stalks rising gracefully near the top (`v = 0.03..0.20`), adding unmistakable real-meadow silhouette texture!
2. **Channel Packing (every layer `256 × 256` `Rgba8Unorm`):**
   - `R`: per-blade shading/albedo modulation (`0.55..1.15` encoded `0..255` as `val / 1.25` or `0.5..1.0` range — e.g. `140..255` mapped to `0.55..1.0` in shader): darker in overlapping clump interior/roots, bright along sunlit blade center ribs and outer curves, so individual fine blades pop visually against each other!
   - `G`: normalized height along blade `0..255` (`0` at root → `255` at tip), driving the smooth `base_rgb → tip_rgb` gradient and root AO!
   - `B`: warm golden-straw / seed-head accent `0..255` (`0` for fresh green blades, `140..255` for occasional dried straw blades & seed-heads!).
   - `A`: anti-aliased multi-blade coverage alpha (`0..255`; smooth 1.5 px AA edge around each fine blade; keep bottom edge `v > 0.92` densely filled across blade bases and left/right edges `u < 0.03 || u > 0.97` cleanly transparent so cards NEVER show a rectangular quad border!).
3. **Color-Bleed Dilation + Coverage-Preserving Mip Chain:**
   - Before generating mips, run a small 4-pixel neighbor RGB dilation onto `A == 0` pixels so bilinear filtering NEVER pulls dark black halos around fine blades!
   - Generate the full mip chain (`9` levels: `256 → 128 → ... → 1`) using **`crate::resources::build_mip_chain_alpha_coverage`** (or identical coverage-preserving alpha scaling at reference cutoff `0.42`, keeping R/G/B premultiplied/weighted by alpha during downsample!) so distant grass tufts at `25–54 m` preserve exact visual fullness without vanishing or strobing!
4. Upload into a single `wgpu::Texture` (`256 × 256 × 4`, `D2Array`, `mip_level_count: 9`, `Rgba8Unorm`), with a linear + mipmap-linear + `ClampToEdge` sampler (anisotropy `4` if supported or `1`), bound in Group 3 (`@binding(4)` `tuft_tex: texture_2d_array<f32>`, `@binding(5)` `tuft_samp: sampler`).

### 2.2 4-Card Intersecting Curved Tussock Geometry (`passes/grass.rs`, `shaders/grass.wgsl`)

1. **Index Buffer (`passes/grass.rs`):**
   - `CARDS_PER_TUSSOCK = 4`: each card is a **5-vertex, 3-triangle curved quad** (2 vertical segments so the whole tuft bends gracefully in rolling wind waves!):
     - Local vertices per card (`local_vi = vi % 5u`? Actually **6 vertices, 4 triangles** is a clean 2-segment curved quad: `0=bot-L, 1=bot-R, 2=mid-L, 3=mid-R, 4=top-L, 5=top-R`, indices `[0,1,3, 0,3,2, 2,3,5, 2,5,4]` = `12` indices × `4` cards = **`48` indices / `16` triangles per tussock**, STILL half of W5-9e's `33` triangles!!).
     - Using 6-vertex curved quads (`v = 1.0` bottom, `v = 0.5` mid, `v = 0.0` top) lets the alpha texture span full `u ∈ [0, 1]` all the way to the top tips cleanly without pinching the top of the sprite!
   - Layout of the 4 intersecting cards per tussock (`card_idx = vi / 6u`, `local_vi = vi % 6u`):
     - **Cards 0, 1, 2:** Star-crossed curved tuft cards at `yaw + 0°`, `yaw + 60° + jitter`, `yaw + 120° + jitter` (`u` spans `±half_w`, `v` spans `0..1`), with subtle horizontal root jitter (`±0.08 m`) and varied layer selection (`0, 1, 2, 3`)!
     - **Card 3:** Ground-sealing angled lush tuft card tilted ~32° off-vertical (layer `1`, wide `1.18×` footprint) so looking steeply downward at your feet sees **100% solid overlapping fine blades** and NEVER thin vertical slits or bare soil!
2. **Vertex Shader (`grass.wgsl`):**
   - Keep the exact toroidal wrap, world-space ±0.75 cell position warp (zero grid rows!), fast frustum culling, and exact TAA motion vectors (`world_now` with `wind_now` vs `world_prev` with `wind_prev`)!
   - **Card Size (Full Overlapping Carpet!):**
     - `card_w = clamp(hd.w * 28.0, 0.32, 0.72) * (0.85 + 0.35 * rnd_w) * width_lod` (for `hd.w = 0.017`, `card_w ≈ 0.48–0.65 m` wide — overlapping neighboring `0.40 m` tussocks by 50%, completely carpeting the ground while every painted blade inside the card is only **~6 mm wide**!!).
     - `card_h = max(hd.z, 0.0) * height_mul * (0.78 + 0.38 * rnd_h) * dist_fade` (`~0.20–0.46 m` in Grassland, `~0.16–0.32 m` in Forest!).
     - Embed card base `ground_y - 0.05` so cards NEVER float on hills!
     - Smooth quadratic Bézier wind + natural sway bend along `h_frac ∈ {0.0, 0.5, 1.0}` (`h_frac = 1.0 - uv.y`): base stays rooted, mid bends `0.35×`, top bends `1.0×` with subtle vertical droop!
   - **Distance-Adaptive LOD (keeps GPU `< 2.0 ms`, `75+ FPS` @ 1920×1200!):**
     - `cam_d <= 0.34 * radius` (~18 m): all **4** cards (`width_lod = 1.0`)
     - `0.34 * radius < cam_d <= 0.62 * radius` (~18..33 m): **3** cards (`width_lod = 1.15`)
     - `cam_d > 0.62 * radius` (~33..52 m): **2** cards (`width_lod = 1.32`)
   - **Dense Biome Guarantee + Noise-Warped Horizon Fade:**
     - Keep `edge_noise` world-space warp on `edge_dist` (`0.45 * radius .. 0.96 * radius`) so there is ZERO circular cutoff line!
     - Keep dense biomes (`density >= 0.65`: Grassland, Forest, RiverBed, Oasis) **100% filled** (no bare holes punched!); only thin sparse biomes (Desert, Coast, high alpine rock).
3. **Fragment Shader (`grass.wgsl`):**
   - Compute `let duvdx = dpdx(in.uv); let duvdy = dpdy(in.uv);` FIRST in uniform control flow!
   - Sample `let tex = textureSampleGrad(tuft_tex, tuft_samp, in.uv, in.layer, duvdx, duvdy);`
   - Coverage-preserving alpha test (matching `forward.wgsl`):
     ```wgsl
     let sz = f32(textureDimensions(tuft_tex).x);
     let mip = max(log2(max(max(length(duvdx), length(duvdy)) * sz, 1e-8)), 0.0);
     if (tex.a * (1.0 + mip * 0.25) < 0.42) { discard; }
     ```
   - Rich natural fine-blade shading:
     - `let t = tex.g;` (exact per-pixel blade height `0` root → `1` tip from the tuft sprite!)
     - `let blade_shade = 0.50 + 0.55 * tex.r;` (crisp separation between overlapping fine blades!)
     - `var albedo = mix(in.base_rgb, in.tip_rgb, pow(t, 0.85)) * blade_shade;`
     - Blend subtle golden-straw / seed-head highlights using `tex.b` (`mix(albedo, in.tip_rgb * vec3f(1.35, 1.18, 0.72), tex.b * 0.65)`).
     - Far-edge terrain color harmony blend (`far_blend = smoothstep(0.48 * radius, 0.95 * radius, edge_dist)`).
     - Soft terrain-blended normal (`75% +Y`, `25%` card tilt) + gentle sunlit specular sheen on upper blades + warm backlit translucency + grounded root AO `mix(0.42, 1.0, pow(t, 0.65))`!
     - Output `@location(0)` = HDR exposed radiance, `@location(1)` = exact TAA `in.velocity`, plus reverse-Z depth write!

### 2.3 Tune Terrain Ground Micro-Detail & Density (`tools/lab/src/terrainscene.rs`, `nocturne_foliage/src/presets.rs`)

- In `tools/lab/src/terrainscene.rs`:
  - `GRASS_RADIUS_M = 52.0`, `GRASS_GRID_N = 240` (`57,600` overlapping 4-card tussocks → **~4.1 MILLION fine blades** covering `104 × 104 m` at `0.43 m` spacing with `0.55–0.70 m` overlapping lush multi-blade cards!), `GRASS_SPAN_M = 144.0`, `GRASS_REBUILD_DIST_M = 14.0`.
  - Report `grass_blades = GRASS_GRID_N * GRASS_GRID_N * 4 * 20` (or `GRASS_GRID_N * GRASS_GRID_N * 4` cards) cleanly in bench JSON.
  - Slightly darken `terrain_pbr_texture` grit albedo range from `0.91..1.00` to `0.82..0.98` with richer fine micro-contrast so any tiny glimpse of soil beneath the 4 million blades reads as rich dark natural earth/turf rather than smooth pale plastic!
- In `nocturne_foliage/src/presets.rs`:
  - Slightly bump **Forest** grass height from `0.11..0.28` → `0.16..0.34 m` and `density: 0.96` so the forest floor is a lush, thick, carpeted woodland bed interwoven with the ferns and fallen logs!
  - Keep **Grassland** `density: 1.0`, `min_height_m: 0.22`, `max_height_m: 0.46 m` (lush, natural knee-high meadow — NEVER corn height, NEVER thin!).

---

## 3. Owned Files (Strict Scope)

Edit ONLY these files:
- `engine/crates/nocturne_render/src/passes/grass.rs`
- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `engine/crates/nocturne_foliage/src/presets.rs` (only Forest/Grassland grass height & density tune)
- `tools/lab/src/terrainscene.rs`

Do NOT edit `Cargo.toml`, `kestrel*`, or run `git commit`, `git reset`, `git checkout`, or `git stash`.

---

## 4. Acceptance Criteria (All Must Pass)

- **A1 — Unit & GPU Tests:**
  - Add a unit test in `passes/grass.rs` verifying all 4 procedural tuft layers have non-empty fine blade coverage (`alpha > 0.42` between `25%` and `75%` of pixels), clean transparent left/right edges (`< 2%` opaque on `u = 0` and `u = 255` so zero hard quad borders!), and coverage-preserving mip 4 stays within `±0.12` of mip 0 coverage!
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 0 failures.
  - `nice -n 10 cargo test --release -p nocturne_foliage -p nocturne_lab` — 0 failures.
  - `nice -n 10 python3 -I tools/check_docs.py` — exits 0.
- **A2 — Fresh Review 5 Captures + Motion Sequence:**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture grassland_low,forest_floor,mountain_pines,desert_close,forest,grassland --out /data/kestrel-scratch/w5-foliage/review5 --size 1280x800 --time-of-day 10.5`
  - `NOCTURNE_TERRAIN_MOTION_FRAMES=6 flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture grassland_low,forest_floor --out /data/kestrel-scratch/w5-foliage/review5-motion --size 1280x800 --time-of-day 10.5`
  - 0 wgpu errors, all PNGs non-black.
- **A3 — 1920×1200 Live Streaming Benchmark (High, DRS off, Pipelined):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --size 1920x1200 --preset high --pipelined --drs off --seconds 4`
  - 0 wgpu errors, `avg_fps >= 65.0` (target `>= 75 FPS`, hard floor `>= 60 FPS`), report full JSON including `pass_gpu_ms.grass`.
