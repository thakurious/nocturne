# W5-9g — True Botanical Fountain-Fan Grass Tufts & Physically Grounded PBR Chlorophyll Color

**Wave:** 5 (Batch 3b — Grass Shape & Color Realism Fix)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Hard Architectural Rule:** 100% engine-native inside `engine/crates/nocturne_render/`, data-driven color palettes in `nocturne_foliage/src/presets.rs` & `nocturne_terrain/src/{biomes,blueprint}.rs`.

---

## 1. Exact Root Causes Diagnosed from Review 5

Review 5 solved ground coverage at **95.4 FPS (`0.93 ms` grass GPU)**, but the grass looked visibly "weird" in both **shape** and **color** for 3 exact, fixable reasons:
1. **Rectangular paintbrush blocks (`passes/grass.rs`):** `paint_base_fill` + `paint_tall_fill` painted ~80 parallel vertical stripes evenly across `x = 20..236` all stopping in a narrow top band — creating flat-topped rectangular bristle walls with zero airy blade separation and hard vertical card edges!
2. **Washed-out pastel yellow-cream color (`presets.rs` + `grass.wgsl`):** In linear PBR light, `tip_color = [0.25, 0.33, 0.10]` encodes to bright pastel yellow-cream (`sRGB ~[0.53, 0.60, 0.36]`), which looked 3–4× too bright and sickly yellow right next to our realistic deep-green `ProcThreeTree` ferns (`linear ~[0.03, 0.09, 0.015]`)!
3. **Flat pastel card shading (`grass.wgsl`):** Root AO (`0.42`) and internal blade contrast (`0.50..1.05`) were too flat, and `straw` tint pushed cards further toward pale beige/yellow.

---

## 2. Exact Engineering Fixes

### Fix 1 — True Botanical Fountain-Fan Grass Tuft Sprites (`engine/crates/nocturne_render/src/passes/grass.rs`)

Completely replace `paint_base_fill` / `paint_tall_fill` rectangular brush walls with **real botanical fountain-fan grass tufts**:
1. **Clustered-root organic dome/fountain silhouette (EVERY ONE of the 4 `256 × 256` layers):**
   - **REMOVE** uniform `x = 20..236` vertical strip fill!
   - Instead, **cluster all blade roots tightly in the lower center crown (`x ∈ [88, 168]` — tapered, NOT hitting the side walls!)** and fan **16–22 distinct, gracefully arching curved blades** outward in a **rounded natural fountain**:
     - **Outer blades (left & right wings):** spring from `x ≈ 92..118` / `138..164` and **curve DRAMATICALLY outward and downward** (`lean = -85..-110 px` left, `+85..+110 px` right, `p1` rising steeply to `y ≈ 115..165`, `p2` drooping outward/downward to `x ≈ 14..55` or `200..242`, `y ≈ 140..215`)! Because they arch outward over the soil, they **cover the ground completely in a natural dome** while keeping `x < 10` and `x > 246` completely transparent — **ZERO rectangular side edges!**
     - **Mid blades:** curve moderately outward (`lean = ±30..±75 px`), reaching wildly varied heights (`y = 45..145`) with **clear airy transparent sky/background gaps between individual curving blades in the upper 60% of the sprite!**
     - **Inner/tall accent blades (4–6 per layer):** slender graceful blades rising to `y = 12..65` with delicate curved tips (and on Layer 3, 2–3 fine feathery seed-head stalks).
     - **Low center root nest:** 8–10 short dark-shaded (`shade = 0.25..0.48`) splayed baby shoots radiating at `±45°..±75°` from the root crown (`y = 170..255`) so the clump base is thick, dark, and grounded while remaining **dome-shaped (zero flat horizontal top, zero rectangular corners!)**.
   - **Strong crisp per-blade contrast (`R` channel):**
     - Paint deeper back blades darker (`shade = 0.28..0.52`) and foreground arching blades brighter (`shade = 0.65..1.00`) with a subtle bright center rib and darker blade edges (`±15%`) so EVERY individual curving blade reads crisply against the tuft behind it!
   - **Blade thickness:** `width_base = 4.5..7.5 px` at root tapering cleanly (`taper_pow = 0.80`) to `0.8..1.2 px` razor-fine tips!
   - **4 distinct botanical layers:**
     - Layer 0: Classic arching meadow fescue fountain (18 crisp separated arching blades, deep root crown).
     - Layer 1: Wide low-splaying lush ground-cover tussock (22 sweeping low-arching blades + a few tiny dark clover leaves nestled low in the crown — seals soil organically in a dome!).
     - Layer 2: Woodland forest sedge (16 graceful arching broader-base woodland blades, deeper shadow contrast matching Western Sword Ferns!).
     - Layer 3: Wild meadow tuft with 3 slender curving grass seed-heads rising above an airy arching crown.
   - Keep 4-px RGB color bleed onto transparent pixels + 9-level coverage-preserving mip chain (`TUFT_ALPHA_CUTOFF = 0.42`).
   - Update the unit test in `passes/grass.rs`: verify non-empty coverage (`alpha > 0.42` between **18%** and **55%** — airy, NOT a solid 75% brush block!), clean transparent left/right edges (`< 1%` opaque on `u = 0` and `u = 255`), AND verify upper-top corners (`top 25% × outer 25%`) are `< 5%` opaque (proves rounded dome silhouette, NOT a square block!).
   - Expose a small public helper `pub fn debug_tuft_contact_sheet() -> nocturne_core::TextureData` (512×512 2×2 preview of the 4 RGBA layers so tests/lab can save `/data/kestrel-scratch/w5-foliage/review6/tufts_atlas.png` for visual inspection!).

### Fix 2 — Physically Grounded Linear PBR Chlorophyll Colors (`presets.rs`, `biomes.rs`, `blueprint.rs`, `grass.wgsl`)

Match real linear-light chlorophyll reflectance (just like our realistic `ProcThreeTree` ferns & oak leaves — NO MORE pastel yellow-cream!):
1. In `engine/crates/nocturne_foliage/src/presets.rs`:
   - **Grassland (`3`):**
     - `density: 0.98`, `min_height_m: 0.24`, `max_height_m: 0.52`, `blade_width_m: 0.018`
     - `base_color: [0.018, 0.052, 0.009]` (deep rich living meadow root green!)
     - `tip_color: [0.068, 0.145, 0.022]` (vibrant natural sunlit meadow green — matches real photography & our oak/fern PBR values!)
   - **Forest (`1`):**
     - `density: 0.92`, `min_height_m: 0.18`, `max_height_m: 0.36`, `blade_width_m: 0.017`
     - `base_color: [0.011, 0.036, 0.007]` (deep mossy woodland floor!)
     - `tip_color: [0.038, 0.098, 0.015]` (blends seamlessly with the Western Sword Ferns right beside it!)
   - **Mountains (`0`):**
     - `density: 0.45`, `min_height_m: 0.10`, `max_height_m: 0.24`, `blade_width_m: 0.014`
     - `base_color: [0.022, 0.042, 0.012]` (deep natural alpine heather/sedge — no bright mint patches!)
     - `tip_color: [0.058, 0.088, 0.026]`
   - **Desert (`2`):**
     - `density: 0.16`, `min_height_m: 0.14`, `max_height_m: 0.34`, `blade_width_m: 0.014`
     - `base_color: [0.065, 0.054, 0.024]` (natural dusty dry desert bunchgrass, NOT pale glowing white!)
     - `tip_color: [0.145, 0.122, 0.058]`
   - **RiverBed (`5`) & Oasis (`7`):**
     - `base_color: [0.014, 0.045, 0.008]`, `tip_color: [0.052, 0.125, 0.020]`
2. In `engine/crates/nocturne_terrain/src/biomes.rs` & `blueprint.rs`:
   - Harmonize `BiomeKind::Grassland` tint → **`[0.058, 0.108, 0.022]`** and `BiomeKind::Forest` tint → **`[0.036, 0.064, 0.018]`** so the terrain beneath and beyond the grass matches the rich natural green chlorophyll tone instead of looking pale washed-out sage!
3. In `engine/crates/nocturne_render/src/shaders/grass.wgsl`:
   - **Richer root-to-tip depth & internal blade contrast:**
     - `let blade_shade = 0.28 + 0.82 * tex.r;` (deep shadows inside clump interior, crisp lit outer arching blades!).
     - Root AO: `let ao = mix(0.24, 1.0, pow(t, 0.72));` (anchors tufts richly into the earth with genuine depth!).
     - **Subtle natural meadow color drifts (keep it green/olive, NOT sickly pale yellow!):**
       - Modulate between lush deep emerald (`* vec3f(0.88, 1.05, 0.92)`) and warm sunlit olive-gold (`* vec3f(1.18, 1.04, 0.78)`) using macro noise, plus subtle golden seed-head accent on `tex.b` (`mix(albedo, in.tip_rgb * vec3f(1.30, 1.15, 0.65), tex.b * 0.45)`).
     - Slightly stronger card tilt/variation: vary card sizes organically (`0.72..1.35×`), stagger the 3 vertical cards with slight `±12°` outward lean so you NEVER see rigid vertical intersecting planes, and keep card 3 angled ~38° low-lying to carpet steep downward gazes!
     - Keep `GRASS_RADIUS_M = 52.0`, `GRASS_GRID_N = 240`, noise-warped distance fade, and exact TAA motion vectors.
     - In `terrainscene.rs`, if env `NOCTURNE_DUMP_GRASS_TUFTS=<path>` is set (or during `run_capture` into `out`), save `tufts_atlas.png` cleanly so the orchestrator can visually inspect the procedural tuft texture directly!

---

## 3. Owned Files (Strict Scope)

Edit ONLY these files:
- `engine/crates/nocturne_render/src/passes/grass.rs`
- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `engine/crates/nocturne_foliage/src/presets.rs`
- `engine/crates/nocturne_terrain/src/biomes.rs` (only Grassland & Forest tint)
- `engine/crates/nocturne_terrain/src/blueprint.rs` (only matching Grassland & Forest tint)
- `tools/lab/src/terrainscene.rs` (only optional `tufts_atlas.png` dump if desired + keep bench/captures green)

Do NOT edit `Cargo.toml`, `kestrel*`, or run `git commit` / `git reset` / `git checkout` / `git stash`.

---

## 4. Acceptance Criteria (All Must Pass)

- **A1 — Unit & GPU Tests:**
  - `passes/grass.rs` tuft test verifies dome shape (upper-outer corners `< 5%` opaque), clean side margins (`< 1%`), airy natural coverage (`18%..55%`), 9 mip levels, and mip-4 coverage preservation within `±0.12`.
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 0 failures.
  - `nice -n 10 cargo test --release -p nocturne_terrain -p nocturne_foliage -p nocturne_lab` — 0 failures.
  - `nice -n 10 python3 -I tools/check_docs.py` — exits 0.
- **A2 — Fresh Review 6 Captures + Tuft Atlas Sheet:**
  - `NOCTURNE_DUMP_GRASS_TUFTS=/data/kestrel-scratch/w5-foliage/review6/tufts_atlas.png flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture grassland_low,forest_floor,mountain_pines,desert_close,forest,grassland --out /data/kestrel-scratch/w5-foliage/review6 --size 1280x800 --time-of-day 10.5`
  - 0 wgpu errors, all 6 PNGs + `tufts_atlas.png` written to `/data/kestrel-scratch/w5-foliage/review6/`.
- **A3 — 1920×1200 Live Streaming Benchmark (High, DRS off, Pipelined):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --size 1920x1200 --preset high --pipelined --drs off --seconds 4`
  - 0 wgpu errors, `avg_fps >= 75.0` (hard floor `>= 65.0`), report full JSON including `pass_gpu_ms.grass`.
