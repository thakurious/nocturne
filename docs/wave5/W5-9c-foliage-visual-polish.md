# W5-9c — Organic Arching Tussock Grass, Natural Clumped Scatter & Visual Polish

**Wave:** 5 (Batch 3b — Direct Response to Owner Visual Critique + Review 1 Audit)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Hard Architectural Rule:** 100% generic, data-driven engine capabilities in `nocturne_foliage`, `nocturne_terrain`, and `nocturne_render`; test-ground ecology stays strictly in data presets (`presets.rs`) and `tools/lab/src/terrainscene.rs`.

---

## 1. Owner Critique & Core Problems to Solve

The owner reviewed the Review 1 screenshots and gave direct, spot-on feedback:
> *"The grass is awful, just bunch of straight blades placed evenly, that’s not how grass works. Also everything is so pattern like and placed at equal distances it looks very artificial."*
> *"Also grass fields and forest beds should be dense and filled, not objects placed at places."*

Plus our Review 1 visual audit caught 4 additional defects (crushed-black 3D crowns, blocky 4×4 Bayer checkerboard dots, oasis palm grove offset 180 m from the oasis pond, and circular 420 m forest cutoff).

This task fixes **EVERY ONE** of these at the root cause while preserving **60+ FPS @ 1920×1200** (High preset, DRS off) and zero motion flickering.

---

## 2. Detailed Engineering Specification

### Fix 1 — Dense, Carpeted, Organic Arching Grass Fields & Forest Beds (`engine/crates/nocturne_render/src/passes/grass.rs`, `shaders/grass.wgsl`, `tools/lab/src/terrainscene.rs`)

Replace the sparse uniform grid of stiff vertical sticks with a **dense, continuously filled, organically clumped carpet of gracefully arching multi-blade Bézier grass & woodland sedge** (Ghost of Tsushima / Witcher 3 / RDR2 quality — zero bare dirt peeking through meadows or forest floors!):

1. **7-Blade Overlapping Wild Tussock per Anchor with Distance-Adaptive LOD (`grass.rs` + `grass.wgsl`):**
   - Keep `GrassField` / `GrassPatchData` API and toroidal zero-upload architecture unchanged.
   - Upgrade each anchor instance to a **7-blade irregular overlapping tussock**, where each blade is a **7-vertex, 5-triangle smooth quadratic Bézier arc** (`49` vertices, `105` indices per instance: `blade_idx = vi / 7u`, `local_vi = vi % 7u`, stations `t ∈ {0.0, 0.33, 0.67, 1.0}`: base-L, base-R, low-L, low-R, high-L, high-R, tip):
     - Local indices per blade `b` (`base = b * 7`): `[0,1,3, 0,3,2, 2,3,5, 2,5,4, 4,5,6]`.
   - **Fast Frustum Cull + Distance-Adaptive Blade Count in Vertex Shader (keeps GPU < 1.0 ms!):**
     - Immediately collapse any tussock behind the camera (`dot(tussock_xz - G.camera_pos.xz, cam_fwd_xz) < -2.5`) or outside horizontal clip bounds (`abs(clip_center.x) > clip_center.w * 1.25`).
     - Distance-adaptive blades per tussock:
       - `cam_dist <= 15.0 m`: draw **all 7 blades** (`blade_idx < 7u`) — ~100+ overlapping arching blades/m² completely carpeting the foreground!
       - `15.0 < cam_dist <= 22.0 m`: draw **4 blades** (`blade_idx < 4u`) widened by `1.45×` so visual coverage stays 100% solid and carpeted!
       - `cam_dist > 22.0 m`: draw **2 blades** (`blade_idx < 2u`) widened by `2.0×` fading smoothly into the terrain albedo over `0.62 * radius .. 0.96 * radius`!
   - **Break the Uniform Grid Completely (Zero Rows, Zero Even Spacing — Dense Filled Carpet!):**
     - After toroidal wrapping `anchor` around `center` into `wrapped`:
       - Apply a **continuous world-space position warp** (`±0.75 * cell_spacing` from 2-octave `grass_value_noise(wrapped * 0.38)` and `grass_value_noise(wrapped * 0.91)`) so tussocks NEVER line up in rows or equal spacing — they bunch naturally into irregular overlapping mats!
       - Evaluate **world-space multi-scale height & lushness waves** (`wave_macro = grass_value_noise(wrapped * 0.05)`, `wave_mid = grass_value_noise(wrapped * 0.18)`, `wave_micro = grass_value_noise(wrapped * 0.55)`):
         - **CRITICAL:** In dense meadows and forest beds (`density >= 0.70`), **DO NOT punch bare bald dirt holes**! Keep full continuous ground coverage while modulating **tussock height** dramatically (`0.42×` dense short under-carpet up to `1.55×` tall sweeping meadow drifts and tussock crests!) and **lean/direction** coherently with rolling wind drifts!
         - Only thin out into scattered tufts where the biome's own `density` is naturally low (`density < 0.45`, e.g. desert sand, coastal dunes, snowy edges), using `smoothstep(0.05, 0.55, density * (0.4 + 1.1 * wave_mid))`.
   - **Wild Organic Arching & Drooping Blades (NOT Straight Sticks!):**
     - Deterministic hash per `(wrapped, blade_idx)`:
       - Irregular local XZ scatter inside the tussock (`radius 0.03..0.28 m`, random angle — overlapping neighboring tussocks so the whole field weaves into a continuous living bed!).
       - Wide per-blade height variation (`0.42×` low ground-hugging shoots to `1.45×` tall arching main blades).
       - **True quadratic Bézier arch & graceful droop:**
         - `P0 = vec3f(blade_xz.x, ground_y - 0.04, blade_xz.y)` (embedded 4 cm below ground so blades NEVER float on slopes!).
         - Full 360° irregular arch direction `lean_dir` (blended gently with a slow world-space meadow swirl so patches lean organically together like real wind-swept grass!) and wide `arch_amount` in `0.45 .. 1.20` (inner blades arch gracefully, outer blades splay low and droop dramatically!).
         - `P1 = P0 + vec3f(lean_dir * (H * arch * 0.38) + wind_now * (H * 0.35), H * 0.72, ...)`
         - `P2 = P0 + vec3f(lean_dir * (H * arch * 1.15) + wind_now * (H * 1.05), H * clamp(1.0 - 0.44 * arch, 0.38, 0.94), ...)`
         - Evaluate `P(t) = (1-t)^2 P0 + 2(1-t)t P1 + t^2 P2` and exact tangent `T(t)` → smooth curved normal perpendicular to the arching leaf!
         - Fuller, lush blade width: `base_width = width_m * (1.55 + 0.65 * rnd_w)` (further scaled by distance LOD factor above) tapering smoothly along `pow(1.0 - t, 0.62)` to a crisp tip — reads as real lush blades of grass/sedge instead of thin wire spikes!
   - **Rich Natural Color Drifts & Grounded Depth:**
     - Macro dry/lush drift (`dry = smoothstep(0.32, 0.78, grass_value_noise(wrapped * 0.042 + vec2f(17.3, -9.1)))`): weaves warm sun-kissed golden-straw patches through lush olive-emerald meadow and dark woodland floor!
     - Per-blade brightness/warmth variation (`±15%`) so overlapping blades separate cleanly with rich micro-texture!
     - Deep soil-crevice root AO (`ao = mix(0.26, 1.0, pow(t, 0.65))`) so the grass bed sits richly anchored in the ground with bright sunlit translucent tips.
     - Exact TAA velocity (`cur - prev` from `P_prev(t)` with `wind_prev`).
2. **Dense Meadow & Forest-Bed Coverage in `tools/lab/src/terrainscene.rs` & `presets.rs`:**
   - In `terrainscene.rs`:
     - `GRASS_RADIUS_M = 30.0` (`60 × 60 m` carpeted window around camera)
     - `GRASS_GRID_N = 208` (`43,264` overlapping irregular tussocks, ~28 cm average center spacing × 7 overlapping blades spanning 56 cm wide = **302,848 max blades**, **~100+ blades/m²** near camera — completely dense and filled!)
     - `GRASS_SPAN_M = 96.0` (`32 × 32` coarse samples = `3.0 m` cell spacing, tighter ground conformity!), `GRASS_REBUILD_DIST_M = 12.0`.
     - Report `grass_blades = (GRASS_GRID_N * GRASS_GRID_N * 7)` in bench JSON.
   - In `presets.rs` (`grass` rules):
     - **Forest (`1`):** dense lush woodland floor carpet! `density: 0.92`, `min_height_m: 0.26`, `max_height_m: 0.66`, `blade_width_m: 0.062`, deep moss-woodland base `[0.032, 0.070, 0.022]`, sunlit woodland-green tips `[0.16, 0.27, 0.072]`.
     - **Grassland (`3`):** thick sweeping meadow! `density: 0.98`, `min_height_m: 0.42`, `max_height_m: 0.92`, `blade_width_m: 0.060`, rich olive base `[0.045, 0.115, 0.026]`, warm sunlit golden-green tips `[0.38, 0.44, 0.13]`.
     - **RiverBed / banks (`5`) & Oasis (`7`):** dense `0.90` lush bank sedge/reeds!
     - **Western Sword Fern (`id 3`) in Forest:** dense overlapping fern beds (`spacing_m: 1.5`, `scale_range: (0.70, 1.85)`) clustered organically under the tree canopy so the forest floor looks richly layered with ferns + dense woodland sedge + boulders, NOT isolated ferns dotted on bare dirt!

### Fix 2 — Natural Wild Groves, Clearings & Clustering (Destroy the Orchard Grid!) (`engine/crates/nocturne_foliage/src/{scatter,presets,lib}.rs`)

Why did trees, cacti, and boulders look like evenly spaced plantations? Because pure Bridson Poisson with `affinity = 1.0` + relaxation packs the entire biome into an even hexagonal grid!

Fix this generically inside `nocturne_foliage`:
1. **Continuous World-Space Fractal Grove & Clumping Mask in `scatter.rs`:**
   - Add a pure deterministic world-space fractal clumping helper `natural_grove_density(wx: f64, wz: f64, seed: u64, class: FoliageClass) -> f32` using `nocturne_procgen::noise::fbm2` (check if `nocturne_foliage/Cargo.toml` already depends on `nocturne_procgen`, or implement a tiny 20-line pure value-noise `fbm2` right inside `scatter.rs` so we don't even touch `Cargo.toml`! Using a tiny self-contained deterministic 2D gradient/value `fbm2` in `scatter.rs` is zero-dep, ~15 lines, and 100% seamless across tile borders!).
   - Scale wavelengths naturally by `FoliageClass` (all seamless across world `(wx, wz)`!):
     - `Tree`: macro grove wavelength `85 m` + medium cluster `26 m` → creates dense hugging groves of 4–12 trees separated by **natural open grassy clearings and winding glades (`25–65 m` wide)** where grove density drops to `0.0`!
     - `Shrub` / `Fern`: patch wavelength `28 m` + micro clump `9 m` → ferns and creosote bushes grow in dense wild thickets and pockets rather than dotted evenly across lawns!
     - `Cactus`: family-cluster wavelength `42 m` + micro clump `13 m` → saguaros and barrel cacti cluster in natural desert washes and family groups separated by wide sweeping empty sand dunes!
     - `Rock`: outcrop cluster wavelength `52 m` + micro cluster `14 m` → boulders form natural rocky outcrops and talus piles instead of evenly spaced pebbles!
     - `Reed`: shoreline patch wavelength `18 m` → reeds form dense organic marsh clumps along parts of the shoreline with open sandy/muddy water-access gaps between them!
   - **How it works cleanly WITH Bridson Poisson:**
     - Keep Bridson Poisson's `r = rule.spacing_m` as the **true minimum physical non-overlap clearance** (e.g. tight enough that trees in a grove can hug within `7–9 m`, rocks within `4–6 m`, cacti within `7–10 m`), so **every minimum-spacing invariant still holds 100% and zero trunks/boulders overlap!**
     - In `accept_candidate`, evaluate `grove = natural_grove_density(wx, wz, blueprint.seed, rule.class)`:
       - Hard clearing cutoff where `grove < 0.22` (returns `None` → creates genuine open clearings/glades/sweeping dunes!).
       - Otherwise modulate acceptance probability smoothly (`effective_prob = affinity * smoothstep(0.20, 0.78, grove)`), with a gentle deterministic roll!
     - **Do NOT run `relax_positions_cpu` inside `scatter_species`** (relaxation pushes points into artificial equal-distance hexagonal lattices!). Keep `pub fn relax_positions_cpu` exported and tested in `scatter.rs` so callers who want regular spacing still have it and all Blueprint Bin `relax_*` unit tests stay green!
     - **Natural age/size variation correlated with grove core + organic lean:**
       - Bias `scale` toward larger mature specimens in grove cores (`grove` high) and younger/smaller saplings near grove edges (`grove` low), across much wider `scale_range`!
       - Add a small deterministic natural lean (`±0.05 rad` ~ `±3°` on `tilt_x`/`tilt_z` for trees/cacti) so trunks don't look like rigid vertical flagpoles!
2. **Update `presets.rs` spacings, wide scale ranges, ecology & horizon distances:**
   - **Forest:**
     - `English Oak` (id 1): Forest ONLY (`affinity(&[(1, 1.0)])`), `min_elevation: 6.0` (clean beach!), `spacing_m: 8.5` (allows tight organic oak groves while clearings stay open!), `scale_range: (0.62, 1.38)`, `max_draw_distance_m: 850.0`.
     - `Silver Birch` (id 2, dead snag): `min_elevation: 10.0`, `spacing_m: 26.0` (occasional dead snags in groves, not littered everywhere!), `scale_range: (0.65, 1.35)`, `max_draw_distance_m: 750.0`.
     - `Western Sword Fern` (id 3): `spacing_m: 1.6` (dense overlapping lush fern beds in forest shade!), `scale_range: (0.70, 1.85)`.
     - `Granite Boulder` (id 4 & 14): `spacing_m: 6.5` (rocky outcrops of 2–5 boulders instead of lone evenly spaced rocks!), `scale_range: (0.45, 1.85)`.
   - **Grassland:**
     - Add `Meadow Oak` (id 15, `"assets/plants/english-oak/english-oak-42.glb"`, `FoliageClass::Tree`): `affinity(&[(3, 1.0)])`, `min_elevation: 6.0`, `max_elevation: 130.0`, `spacing_m: 48.0`, `scale_range: (0.85, 1.45)`, `max_draw_distance_m: 850.0`, `impostor_start_m: Some(130.0)` → open sweeping rolling meadow punctuated by occasional stately solitary shade oaks and small 2–3 tree copses!
   - **Mountains:**
     - `Scots Pine` (id 5): `spacing_m: 7.5`, `scale_range: (0.58, 1.45)`, `max_draw_distance_m: 900.0`.
     - `Blue Spruce` (id 6): `spacing_m: 8.0`, `scale_range: (0.55, 1.45)`, `max_draw_distance_m: 900.0`.
   - **Desert:**
     - `Saguaro` (id 7): `spacing_m: 11.0` (clusters in washes with sweeping bare dunes between!), `scale_range: (0.55, 1.48)`, `max_draw_distance_m: 320.0`.
     - `Golden Barrel Cactus` (id 8): `spacing_m: 4.5` (tight natural barrel-cactus clusters!), `scale_range: (0.55, 1.55)`.
     - `Creosote Bush` (id 9): `spacing_m: 4.8` (desert scrub clumps!), `scale_range: (0.55, 1.45)`.
     - `Red Sandstone` (id 11) & `Namaqualand Boulder` (id 12): `spacing_m: 7.5` (natural desert rock outcrops!), `scale_range: (0.45, 1.80)`, `max_draw_distance_m: 300.0`.
   - **Oasis:**
     - `Canary Island Date Palm` (id 10): `spacing_m: 6.5`, `scale_range: (0.68, 1.35)`, `max_draw_distance_m: 850.0` (full lush palm ring around the oasis pond, never clipped in half!).
   - **Check `engine/crates/nocturne_foliage/src/lib.rs` tests:**
     - Make sure every test passes (update any hardcoded assertion on old `spacing_m` or single-tile counts if needed, while keeping all biome separation, Proving Ground emptiness, road clearance, determinism, and Poisson minimum-spacing invariant tests strict and green!).
     - Add a new unit test `natural_scatter_produces_groves_and_clearings` verifying that across a 4×4 block of Forest tiles, nearest-neighbor distances and local density have real organic variance (both tight clusters and open clearings, NOT a uniform lattice!).

### Fix 3 — Vibrant 3D Foliage Canopy Lighting Matching Impostors (`forward.wgsl`, `impostor.wgsl`)

- In `engine/crates/nocturne_render/src/shaders/forward.wgsl` under `#ifdef FOLIAGE_CUTOUT`:
  - Soften screen-space GTAO on thin cutout leaves (`let ao = mix(1.0, ao_ss, 0.35) * mo.ao;`) so overlapping leaf cards aren't crushed pitch black.
  - Lift ambient bounce on cutout leaves by evaluating `ambient_light` with an upward-blended normal (`normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.35))`), giving shadowed undersides rich deep canopy green instead of black holes.
  - Under `#ifdef FOLIAGE_TWO_SIDED`, soften backlit leaf transmission in partial self-shadow (`max(sun_vis, 0.22)` × `max(dot(-n, sun_l), 0.0) * MK.d.x / PI`), keeping `set_foliage_transmission_scale(0.0)` tests 100% green.
- In `engine/crates/nocturne_render/src/shaders/impostor.wgsl`:
  - Match the updated 3D foliage brightness closely so 3D crowns and impostors blend seamlessly in tone and luminance!

### Fix 4 — Smooth Interleaved Gradient Noise (IGN) Dither (`common.wgsl`, `impostor.rs`)

- Replace `bayer4x4` in `dither_discard` / `dither_discard_complementary` with **Interleaved Gradient Noise (IGN)**:
  ```wgsl
  fn ign_dither(frag_xy: vec2f) -> f32 {
      return fract(52.9829189 * fract(dot(floor(frag_xy), vec2f(0.06711056, 0.00583715))));
  }
  ```
- Keep exact complementary partition (`alpha <= ign_dither(frag_xy)` vs `(1.0 - alpha) > ign_dither(frag_xy)`), eliminating blocky 4×4 square dot-matrix patterns.
- Update CPU helper & unit test in `engine/crates/nocturne_render/src/impostor.rs` to verify IGN uniform coverage (±3% over 64×64) and exact complement partition.

### Fix 5 — Snap Oasis Palm Grove Directly onto the Blue Oasis Pond (`nocturne_terrain/src/field.rs`)

- In `engine/crates/nocturne_terrain/src/field.rs:315`:
  ```rust
  let warp_shape = !matches!(region.profile.kind, BiomeKind::ProvingGround | BiomeKind::Oasis);
  ```
  So `BiomeKind::Oasis` stays centered on `OASIS_CENTER` right around the blue oasis pond!

### Fix 6 — Tune Impostor Hand-off, Evergreen Pine Tint, Horizon Range & Unobstructed Meadow View (`tools/lab/src/terrainscene.rs`)

- Push 3D-to-impostor hand-off center from `40.0 m` to **`58.0 m`** (24 m IGN cross-fade band `46..70 m`), cap 3D tree `CAST_SHADOW` at **`75.0 m`**.
- Extend tree impostor draw distances to the updated `presets.rs` values (`750–900 m`, smooth 100 m fade-out at horizon) so `river_lake`, `desert_oasis`, `grassland`, `forest`, and `overview` show forests stretching across the world with no artificial 420 m circle!
- Apply subtle cool-evergreen tint modulation (`[0.78, 1.08, 0.84]`) to Scots Pine (id 5) so mountain timberlines read lush evergreen instead of rusty brown.
- Position `grassland_low` cleanly in an open rolling meadow clearing (eye `2.2 m` above ground looking across lush arching wild grass tussocks toward distant solitary meadow oaks and mountains — zero branch obstructing the lens!).
- Keep **1920×1200 High DRS-off pipelined live bench `>= 60.0 FPS`** (tune `GRASS_GRID_N` / hand-off slightly if needed to hold `>= 60 FPS` while keeping grass dense & lush!).

---

## 3. Owned Files (Strict Scope)

Edit ONLY these files:
- `engine/crates/nocturne_render/src/passes/grass.rs`
- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `engine/crates/nocturne_render/src/shaders/common.wgsl`
- `engine/crates/nocturne_render/src/shaders/forward.wgsl`
- `engine/crates/nocturne_render/src/shaders/impostor.wgsl`
- `engine/crates/nocturne_render/src/impostor.rs`
- `engine/crates/nocturne_terrain/src/field.rs` (only line 315)
- `engine/crates/nocturne_foliage/src/scatter.rs`
- `engine/crates/nocturne_foliage/src/presets.rs`
- `engine/crates/nocturne_foliage/src/lib.rs`
- `tools/lab/src/terrainscene.rs`

Do NOT edit `Cargo.toml`, `kestrel*`, or run `git commit`, `git reset`, `git checkout`, or `git stash`.

---

## 4. Acceptance Criteria (All Must Pass)

- **A1 — All Unit & GPU Tests Pass:**
  - `nice -n 10 cargo test --release -p nocturne_terrain -p nocturne_foliage -p nocturne_lab` — 0 failures (including `natural_scatter_produces_groves_and_clearings` and all existing biome/proving-ground/road/spacing invariants).
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 0 failures (including `tests/foliage.rs`, IGN dither, impostor, and 7-blade curved tuft grass tests).
  - `nice -n 10 python3 -I tools/check_docs.py` — exits 0.
- **A2 — Fresh 12-View Captures (Review 2):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture mountains,forest,river_lake,coast,desert_oasis,grassland,proving_ground,overview,forest_floor,grassland_low,desert_close,mountain_pines --out /data/kestrel-scratch/w5-foliage/review2 --size 1280x800 --time-of-day 10.5`
  - 0 wgpu errors, all 12 non-black PNGs written to `/data/kestrel-scratch/w5-foliage/review2/`.
- **A3 — Fresh Motion Sequence Captures (Review 2):**
  - `NOCTURNE_TERRAIN_MOTION_FRAMES=6 flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture forest_floor,grassland_low --out /data/kestrel-scratch/w5-foliage/review2-motion --size 1280x800 --time-of-day 10.5`
  - 0 wgpu errors.
- **A4 — 1920×1200 Live Streaming Benchmark (High, DRS off, Pipelined):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --size 1920x1200 --preset high --pipelined --drs off --seconds 4`
  - 0 wgpu errors, `avg_fps >= 60.0` (report full JSON including `pass_gpu_ms.grass`, `pass_gpu_ms.impostors`, `foliage`, and `terrain_streaming`).
