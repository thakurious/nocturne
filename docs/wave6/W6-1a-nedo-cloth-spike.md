# W6-1a: NVIDIA NeDO Fluid Cloth Spike (`zhojyu/nedo`, Apache-2.0)

Workspace (read-only engine crates): `/data/nocturne` (`crates/nocturne_core`, `crates/nocturne_render`, `crates/nocturne_procgen`).
Reference repo (Apache-2.0, read-only): `/data/nocturne-scratch/refs/nedo/` (contains `checkpoints/2026-12-08.pt`, 452 KB, 113,574 float32 parameters).
Isolated spike project: `/data/nocturne-scratch/w6-1a-nedo-spike/` (standalone Cargo package with its own `target/` dir).
Deliverable report: `/data/nocturne/docs/wave6/W6-1a-nedo-cloth-report.md`.

## Goal

Evaluate **NVIDIA NeDO (Neural Deformable Optimizer)** natively in pure Rust + `wgpu` WGSL compute (zero Python/CUDA at runtime!) on Nocturne's real Intel Arc 140V hardware across **4 real game cloth archetypes**:
1. **Hero Cape** draped over a moving/turning character torso + shoulders + arms (capsule colliders)
2. **Hanging Castle Banner** pinned along top crossbar in gusting wind
3. **Pole Flag** pinned along vertical hoist edge flapping with travelling waves
4. **Character Tunic / Skirt Garment** draped over an animated striding humanoid capsule rig (torso + pelvis + swinging legs)

If the spike delivers **fluid, wrinkle-rich, zero-clipping cloth at 60+ FPS (`<= 1.0–1.5 ms` per garment on Arc 140V or CPU)**, we will promote NeDO as **Nocturne's primary cloth engine (`crates/nocturne_cloth`)** in the next step!

## Hard Rules & File Ownership

**Owned files ONLY:**
- Everything inside `/data/nocturne-scratch/w6-1a-nedo-spike/**`
- `/data/nocturne/docs/wave6/W6-1a-nedo-cloth-report.md` (new report)

**Do NOT touch** any crate under `/data/nocturne/crates/**`, `/data/nocturne/tools/**`, `/data/nocturne/Cargo.toml`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command (wgpu compute tests, Nocturne Renderer captures/benches) with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Benchmarks run ≤ 4 seconds.

---

## Detailed Plan

### 1. Offline Weight Export & PyTorch Parity Verification
Write `/data/nocturne-scratch/w6-1a-nedo-spike/export_weights.py` to read `/data/nocturne-scratch/refs/nedo/checkpoints/2026-12-08.pt` (24 float32 tensors, `113,574` params, `width=96, depth=1`) and export:
- `nedo_weights.bin`: clean little-endian binary format (`magic "NEDO"`, version `u32`, `width u32 = 96`, `depth u32 = 1`, `initial_scale f32 = 1e-4`, followed by the 24 tensors in exact layer order:
  1. `input_encoder.0.weight` `(96, 9)` & `.bias` `(96,)`
  2. `input_encoder.2.weight` `(96, 96)` & `.bias` `(96,)`
  3. `blocks.0.norm1.weight` `(96,)` & `.bias` `(96,)`
  4. `blocks.0.projection.weight` `(96, 96)` & `.bias` `(96,)`
  5. `blocks.0.norm2.weight` `(96,)` & `.bias` `(96,)`
  6. `blocks.0.mlp.0.weight` `(384, 96)` & `.bias` `(384,)`
  7. `blocks.0.mlp.2.weight` `(96, 384)` & `.bias` `(96,)`
  8. `output_norm.weight` `(96,)` & `.bias` `(96,)`
  9. `direction_head.0.weight` `(96, 96)` & `.bias` `(96,)`
  10. `direction_head.2.weight` `(3, 96)` & `.bias` `(3,)`
  11. `scale_head.0.weight` `(96, 96)` & `.bias` `(96,)`
  12. `scale_head.2.weight` `(3, 96)` & `.bias` `(3,)`
- Also export a tiny golden reference file `parity_ref.json` (a 16-vertex test mesh graph + synthetic gradient + history → PyTorch `LearnedOptimizer.forward()` output `update` and `next_log_scale`).
- Verify in a Rust unit test that our pure-Rust `LearnedOptimizer` matches PyTorch's `parity_ref.json` to **max abs error `< 1e-4`**! (Check PyTorch `LayerNorm` eps = `1e-5` and exact `GELU` = `0.5 * x * (1 + erf(x / sqrt(2)))` and `SiLU` = `x / (1 + exp(-x))`!)

### 2. Exact NeDO Physical Incremental Potential + Wind + Body Collision
Port exact math from `/data/nocturne-scratch/refs/nedo/nedo/{model.py,energy/kernels.py,energy/physical.py,solver/solver.py}`:
- **Rest model (`ClothModel`):**
  - `dm_inverse` (`[f32; 4]` per triangle in 2D tangent basis), `face_area`, `vertex_mass = vertex_area * density`, `bending_indices [i, j, k, l]` (opposite vertices `i,j`, shared edge `k,l`), `bending_weight = edge_ke * hinge_length`, 1-ring `MeshGraph` (CSR `row_ptr`, `neighbors` including self-loops, exactly like `solver.py:85-88`).
  - Default NeDO material parameters from `config.yaml`: `density = 0.2`, `tri_ke = 10.0`, `tri_ka = 20.0`, `edge_ke = 0.001..0.004`, `friction = 0.6`, `dt` (test both `1/60s` with 15–30 NeDO iters and sub-stepped `2× 1/120s` or `3× 1/180s` with 10–15 iters — report which gives the best fluidity vs speed!).
- **Analytical energy gradients:**
  - Inertia: `m * (x - inertial) / dt^2`
  - Gravity: `m * (0, +9.81, 0)` (note: gradient of `m * g * y`, so negative gradient pulls downward along `-Y`!)
  - Neo-Hookean triangle stretching (`kernels.py:21-44`) with C¹ extension below `det < 1e-20`.
  - Dihedral hinge bending (`kernels.py:53-76`).
  - **Aerodynamic wind force (added cleanly to potential gradient):** per-triangle air velocity `v_rel = wind(p, t) - v_tri`, normal drag + tangential shear distributed equally to the 3 triangle vertices (`-f_aero` added to gradient so cloth billows, ripples, and snaps naturally in gusting wind!).
  - **Body SDF collider potential + friction + safety projection:** capsules (`a, b, r`), spheres (`c, r`), and ground plane (`y = y0`). Smooth quadratic contact penalty (`contact_potential` with `body_contact_radius = 0.006 m`, `body_contact_stiffness = 1000.0`) + smooth Coulomb friction (`friction_work`) inside the energy gradient, PLUS a conservative step clamp (`max_log_scale = ln(0.015)`) and final post-step SDF clearance projection (`margin = 0.004 m`) so zero cloth vertex ever clips into a character body or floor!
- **Per-frame NeDO loop:**
  1. Update animated pin targets (moving character shoulders, waist, pole, crossbar) and moving body capsules.
  2. Predict `inertial = x + dt * damping * v`, initialize `candidate` cleanly (adaptive gravity init).
  3. Run `N` iterations (`N = 10, 15, 20, 30` benchmarked):
     - Compute total analytical gradient `g(candidate)`.
     - Zero `g` on pinned vertices; run `LearnedOptimizer` (`features -> input_encoder -> MeanGraphBlock -> output_norm -> direction_head + pooled scale_head -> update`).
     - Clamp `log_scale <= max_log_scale`, update `candidate = constrain_pins(candidate + update)`, update `history`.
  4. Post-step hard body/floor SDF clearance projection, compute `v = (candidate - x) / dt`, recompute smooth vertex normals for rendering!

### 3. Benchmark BOTH CPU Pure-Rust AND `wgpu` WGSL Compute on Intel Arc 140V
- Implement the full `LearnedOptimizer` forward pass on **CPU (pure Rust)** AND as a **`wgpu` WGSL compute pipeline** (evaluating the `width=96, depth=1` network in WGSL on Intel Arc 140V!) — or full GPU solver if feasible, measuring exact step latency for:
  - 256 vertices (~450 tris — game flag/banner)
  - 625 vertices (~1,152 tris — hero cape)
  - 1,024 vertices (~1,922 tris — detailed cloak/dress)
  - 2,025 vertices (~3,842 tris — high-res hero garment)
- Also compare against a **classic XPBD cloth baseline** (same meshes, same wind, same colliders) so we see objectively whether NeDO produces visibly richer, smoother, less rubbery folds than XPBD and at what cost!

### 4. Live Visual Test Scene in Nocturne `Renderer` (All 4 Archetypes!)
Build a headless showcase binary in `/data/nocturne-scratch/w6-1a-nedo-spike/` linking `/data/nocturne/crates/{nocturne_core,nocturne_render,nocturne_procgen}` (using `Renderer::update_mesh` to stream deformed cloth meshes every frame + `nocturne_procgen::texgen::materials::woven_cloth` in rich distinct colors: crimson cape, royal-blue/gold castle banner, forest-green flag, warm linen/burgundy character tunic + `dry_stone_wall` / `cobblestones` ground & stone courtyard backdrop!):
- **All 4 cloth garments simulating LIVE simultaneously in one courtyard scene:**
  1. **Hero Cape** (`~20×28 = 560` verts) on a turning/walking armored-capsule mannequin (`torso + shoulders + head + swinging arms`).
  2. **Castle Banner** (`~16×32 = 512` verts) hanging from a stone/timber arch crossbar in gusting wind.
  3. **Pole Flag** (`~26×16 = 416` verts) flying from a tall wooden flagpole.
  4. **Character Skirt / Tunic** (`~28×18 = 504` verts, stitched cylinder/cone flared skirt around a walking capsule rig with alternating striding leg capsules!).
- **IMPORTANT — Double-sided rendering check!** Cloth is thin and seen from both sides! Either duplicate faces with flipped winding + flipped normals when packing the `MeshData` for `Renderer::update_mesh` (offset slightly or shared verts with flipped-winding back layer) so neither front nor back faces ever back-face-cull into holes!
- **Simulate 180 frames (3.0 seconds @ 60 Hz)** with realistic gusting wind + mannequin motion:
  - Capture **keyframe PNGs** at `1280×800` High into `/data/nocturne-scratch/w6-1a-nedo-spike/captures/`:
    - `overview_t05.png`, `overview_t15.png`, `overview_t25.png` (wide shot showing all 4 cloth objects moving over time)
    - `cape_closeup.png` (tight shot of hero cape draping over shoulders/back)
    - `tunic_stride.png` (tight shot of skirt/tunic draping over striding leg capsules — proves zero body clipping!)
    - `banner_flag_closeup.png` (tight shot of banner folds + flapping flag waves)
  - Also render a **90-frame (`3.0 s` @ 30 fps) animated preview video** at `960×600` piped to `ffmpeg -c:v libx264 -pix_fmt yuv420p` → `/data/nocturne-scratch/w6-1a-nedo-spike/captures/nedo_cloth_demo.mp4` so the user can watch the cloth motion live!
  - Run a **3-second perf benchmark** at `1920×1200` High (DRS off) with all 4 cloth garments updating via `update_mesh` every frame, measuring total FPS, cloth sim ms/frame (CPU & GPU), and renderer GPU ms!

---

## Deliverable (`/data/nocturne/docs/wave6/W6-1a-nedo-cloth-report.md`)

Write an honest, concrete engineering report covering:
1. **Verdict (PROMOTE TO `nocturne_cloth` / HYBRID / REJECT)** with clear reasoning.
2. **PyTorch Parity Verification** (exact max abs diff vs `2026-12-08.pt` checkpoint).
3. **Physics Quality Metrics** across all 4 archetypes (edge stretch ratio min/mean/max, zero-NaN stability over 180+ frames, max body penetration mm, visual fold quality vs XPBD).
4. **Performance Benchmarks** (CPU pure-Rust vs WGSL compute ms/step across 256 / 625 / 1024 / 2025 verts, plus full 4-garment courtyard FPS @ 1920×1200 High on Arc 140V).
5. **Visual Captures & Video Paths** (exact paths to all PNGs and `nedo_cloth_demo.mp4`).
6. **Proposed `crates/nocturne_cloth` Architecture** (if GO: generic engine crate API, GPU/CPU backend choice, material presets: silk, linen, wool, leather, banner canvas, integration with `nocturne_render` double-sided/update_mesh).

## Acceptance Criteria

- **A1:** Weight export + Rust `LearnedOptimizer` parity test passes with `< 1e-4` max abs diff vs PyTorch `2026-12-08.pt`.
- **A2:** All 4 cloth archetypes simulate 180 frames with zero NaNs, edge stretch ratios within `[0.88, 1.12]`, and max body penetration `< 2.0 mm`.
- **A3:** All 6 keyframe PNGs + `nedo_cloth_demo.mp4` exist and are non-empty; 1920×1200 High 4-garment scene benchmarked with real numbers.
- **A4:** `/data/nocturne/docs/wave6/W6-1a-nedo-cloth-report.md` written cleanly with zero edits to `/data/nocturne/crates/**` or `/data/nocturne/Cargo.toml`.

Return a concise summary with parity error, stretch/penetration metrics, CPU/GPU ms/frame, full-scene FPS, capture/video paths, and verdict.
