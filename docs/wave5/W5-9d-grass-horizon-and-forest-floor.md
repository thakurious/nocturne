# W5-9d — Seamless 58 m Grass Horizon Fade & Forest-Floor Grove Framing

**Wave:** 5 (Batch 3b, Quick Final Polish)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Goal:** Eliminate the visible semicircular 30 m grass cutoff line seen in Review 2 (`grassland_low.png`, `forest_floor.png`, `mountain_pines.png`) using our ~7 ms of spare GPU headroom (`103 FPS` → keep `>= 65 FPS` @ 1920×1200 High DRS off), and frame `forest_floor` inside a lush sunlit oak/fern grove in the heart of the Forest biome.

---

## 1. Owned Files (Strict Scope — Only 2 Files!)

- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `tools/lab/src/terrainscene.rs`

Do NOT edit any other crate, `Cargo.toml`, or run `git commit` / `git reset` / `git checkout` / `git stash`.

---

## 2. Exact Changes

### 1. Seamless Noise-Warped 58 m Grass Horizon (`grass.wgsl` + `terrainscene.rs`)
- In `tools/lab/src/terrainscene.rs`:
  - Raise `GRASS_RADIUS_M` from `30.0` → **`56.0`** (covers `112 × 112 m` around the camera so grass carpets the entire midground!).
  - Raise `GRASS_GRID_N` from `176` → **`240`** (keeps near-field tussock density lush: `112 / 240 = 0.46 m` center spacing with `±0.75 cell` warp + 7 overlapping arching blades reaching `±0.38 m` from each root → continuous dense foreground carpet, zero bare gaps!).
  - Raise `GRASS_SPAN_M` from `96.0` → **`152.0`** (`±76 m` around patch center → `20 m` margin beyond `56 m` grass radius), `GRASS_REBUILD_DIST_M = 16.0`.
  - Tune `GRASS_GRID_N` (e.g. `224..256`) if needed so the 1920×1200 High DRS-off live bench stays **comfortably `>= 70 FPS`** (hard floor `>= 60 FPS`)!
- In `engine/crates/nocturne_render/src/shaders/grass.wgsl`:
  - Replace the hardcoded `225.0` (15 m²) / `484.0` (22 m²) LOD thresholds with **radius-relative** thresholds:
    - `d_mid = 0.36 * radius` (~20 m): `cam_d2 <= d_mid * d_mid` → **all 7 blades**, `width_lod = 1.0`
    - `d_far = 0.62 * radius` (~35 m): `cam_d2 <= d_far * d_far` → **4 blades**, `width_lod = 1.55`
    - beyond `d_far`: **2 blades**, `width_lod = 2.25` (plus slightly larger per-blade local scatter `radius * 1.15` so near-field coverage stays 100% solid and seamless across the 20 m and 35 m LOD bands!).
  - **Destroy the circular cutoff seam with world-space organic noise warp on `edge_dist`:**
    ```wgsl
    let edge_dist = length(wrapped - center);
    let edge_noise = (wave_macro - 0.5) * (0.28 * radius) + (wave_mid - 0.5) * (0.10 * radius);
    let dist_fade = 1.0 - smoothstep(0.45 * radius, 0.96 * radius, edge_dist + edge_noise);
    ```
    Notice `wave_macro` and `wave_mid` are pure functions of world `wrapped` — so the organic irregular grass horizon stays **100% world-locked in motion** (zero crawling/shimmering!).
  - Keep blade width fading gently with `sqrt(dist_fade)` (instead of linear `dist_fade`) while height fades with `dist_fade`, so distant fading blades smoothly shorten into low-profile turf rather than turning into thin vertical hairs!
  - Pass a `far_blend = smoothstep(0.50 * radius, 0.94 * radius, edge_dist)` (or compute it from `length(in.world.xz - U.center_radius.xy)` in `fs_main` so `VsOut` stays unchanged!) and gently pull distant blade color 35% toward `in.base_rgb * 1.25` (ground-matched tone) so the outer meadow dissolves seamlessly into the terrain!

### 2. Lush Sunlit Interior `forest_floor` View (`terrainscene.rs`)
- Move `forest_floor` out of the pale grey mountain-border clearing `(-420, -1340)` into the **heart of a lush oak & fern grove** inside `forest_centre` (around `x ∈ [-200..250], z ∈ [-850..-450]`, where `BiomeKind::Forest` weight is `> 0.85`):
  - Pick an exact `(eye_xz, target_xz)` with `eye_dy: 2.2` where the camera stands on a lush green woodland carpet with **oak trunks & dappled overhead shadows 8–22 m away** (no trunk blocking the center 2 m of the lens!), dense overlapping sword fern beds, and clustered granite boulders visible in the foreground/midground.
  - Keep all 12 view names and existing unit tests green (including the close-up biome/population tests!).

---

## 3. Acceptance Criteria

- **A1 — Tests:**
  - `nice -n 10 cargo test --release -p nocturne_lab` — 0 failures.
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 0 failures.
  - `nice -n 10 python3 -I tools/check_docs.py` — exits 0.
- **A2 — Fresh Captures (Review 3):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture grassland_low,forest_floor,mountain_pines,desert_close,forest,grassland --out /data/kestrel-scratch/w5-foliage/review3 --size 1280x800 --time-of-day 10.5`
  - 0 wgpu errors, all 6 non-black PNGs written to `/data/kestrel-scratch/w5-foliage/review3/`.
- **A3 — 1920×1200 Live Streaming Benchmark (High, DRS off, Pipelined):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --size 1920x1200 --preset high --pipelined --drs off --seconds 4`
  - 0 wgpu errors, `avg_fps >= 65.0` (hard floor `>= 60.0`), report full JSON including `pass_gpu_ms.grass`.
