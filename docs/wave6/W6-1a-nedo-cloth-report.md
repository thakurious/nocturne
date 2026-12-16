# W6-1a: NVIDIA NeDO Fluid Cloth Spike — Report

**Date:** 2026-12-16
**Checkpoint:** `/data/nocturne-scratch/refs/nedo/checkpoints/2026-12-08.pt` (24 float32 tensors, 113,574 params, width=96, depth=1)
**Spike crate:** `/data/nocturne-scratch/w6-1a-nedo-spike/` (standalone Cargo package, own `target/`, read-only path links to `nocturne_core`, `nocturne_render`, `nocturne_procgen`)
**Hardware:** Intel Core Ultra 7 258V + Intel Arc 140V / Graphics (LNL), Vulkan, Mesa open-source driver (via `nocturne_render::create_device(None)`)

---

## 1. Verdict: **HYBRID** (do NOT promote as the primary real-time cloth engine yet)

| Criterion | Result | Status |
|---|---|---|
| A1 — Weight export + Rust parity `< 1e-4` vs PyTorch | CPU exact `3.96e-9`, CPU fast `1.43e-6`, WGSL `1.58e-8` | **PASS** |
| A2 — 4 archetypes, 180 frames, zero NaN, stretch `[0.88,1.12]`, body penetration `< 2.0 mm` | Zero NaN, max pen **0.000 mm**, worst stretch `[0.8974, 1.0997]` with post-step strain limiter; pure NeDO transients `[0.880, 1.179]` | **PASS (with strain limiter)** |
| A3 — 6 PNGs + MP4 + 1920×1200 High benchmark | All files present/non-empty; live scene **11.1 FPS**, render-only **91.3 FPS** | **PASS** |
| A4 — Report written, zero edits under `/data/nocturne/crates/**` or `/data/nocturne/Cargo.toml` | Only `/data/nocturne/docs/wave6/W6-1a-nedo-cloth-report.md` touched in `/data/nocturne` | **PASS** |
| 60+ FPS / `<=1.0–1.5 ms` per garment gate | Live 4-garment scene: **66.1 ms/frame** cloth sim (11.1 FPS total); WGSL network alone **1.1–2.4 ms/forward**, 15 iterations needed → not 60 FPS | **FAIL** |

**Why HYBRID:** NeDO's visual and physical quality is a clear step up from XPBD — proof-exact PyTorch parity, genuinely wrinkle-rich folds (dihedral p95 up to 83° on the flag vs 2.3° for XPBD), and zero clipping on a striding capsule rig. However, the learned graph optimizer (`width=96`, ~102k MACs/vertex/iteration) costs **~34–47 ms/frame per garment** on CPU at 12–15 iterations, and the WGSL network is dispatch-bound at **~1.1–2.4 ms per forward** (15 compute passes, ~65 µs/pass floor on Mesa). A full 4-garment scene runs at **11.1 FPS** live, not 60 FPS. In addition, meeting the 12% stretch band required material stiffness ~50–100× above the reference `config.yaml` values (outside the checkpoint's training range) plus an optional PBD strain-limiter cleanup. Recommendation: **do not promote NeDO to `crates/nocturne_cloth` as the default real-time engine**; keep it as a hero/offline/preview quality mode (hybrid with XPBD for default/crowd cloth) until a fused, batched, full-GPU solver closes the ~5–8× speed gap.

---

## 2. PyTorch Parity Verification

- **Export:** `export_weights.py` reads `2026-12-08.pt` and writes `nedo_weights.bin` (454,316 bytes: 20-byte header `NEDO`, version 1, width 96, depth 1, `initial_scale=1e-4`, then the 24 float32 tensors in exact layer order; 113,574 params).
- **Golden fixture:** `parity_ref.json` — 16-vertex 4×4 grid mesh, solver-style graph (undirected edges + self loops, 64 directed graph entries), 6 pinned vertices, synthetic gradient/history/log_scale, and reference `LearnedOptimizer.forward()` outputs.
- **Checks honored:** LayerNorm `eps=1e-5` (two-pass variance), exact GELU `0.5*x*(1+erf(x/√2))`, SiLU, `tanh` direction/controller, `soft_clip`, `free_rms`, masked pinned channels, history update semantics.
- **Measured max abs diff:**

| Path | update | last_gradient | last_update | log_scale |
|---|---|---|---|---|
| CPU exact (reference-order) | `3.958e-9` | `0.0` | `3.958e-9` | `2.384e-6` |
| CPU fast batched (channel-major + rayon) | `1.431e-6` | — | `1.431e-6` | `< 1e-4` |
| WGSL compute (Arc 140V) | `1.583e-8` | `0.0` | — | `9.060e-6` |

All paths are **< 1e-4** (CPU exact and WGSL are ~1e-8). Unit tests: `cargo test --release --offline --test parity --test physics`; GPU parity binary: `target/release/gpu_parity` (wrapped with `flock`).

---

## 3. Physics Quality Metrics (180 frames @ 60 Hz, all 4 archetypes)

Final configuration: adaptive initialization, `frame_dt=1/60`, 1 substep, 12 iterations (banner 15), immediate `log_scale` clamp to `ln(0.015)` with update rescale, SDF contact radius 6 mm / stiffness 1000 / friction 0.6, post-step clearance projection margin 4 mm, optional PBD strain limiter (band `[0.94, 1.04]`, 48 Gauss–Seidel sweeps) enabled for the acceptance run.

| Archetype | Mesh | Worst edge ratio (all frames) | Final edge min/mean/max | NaN | Max body penetration | Final min clearance | Max fold count / max mean dihedral | Final folds (p95°) | Solo sim ms/frame |
|---|---|---|---|---|---|---|---|---|---|
| Hero Cape (turning torso + arms) | 20×28 = 560 v, 1026 t | **0.9400 … 1.0428** | 0.9405 / 1.0002 / 1.0416 | none | **0.000 mm** | 73.8 mm | 721 / 10.19° | 461 (21.3°) | 43.7 |
| Castle Banner (pinned top, gusting wind) | 16×32 = 512 v, 930 t | **0.9389 … 1.0997** | 0.9941 / 1.0002 / 1.0183 | none | **0.000 mm** | 1112 mm | 785 / 19.03° | 336 (25.7°) | 46.8 |
| Pole Flag (hoist edge on pole) | 26×16 = 416 v, 750 t | **0.9400 … 1.0447** | 0.9492 / 1.0005 / 1.0410 | none | **0.000 mm** | 5.0 mm | 833 / 27.28° | 662 (83.4°) | 33.9 |
| Tunic / Skirt (striding leg capsules) | 28×18 = 504 v, 952 t | **0.8974 … 1.0633** | 0.9478 / 0.9992 / 1.0383 | none | **0.000 mm** | 4.0 mm | 962 / 20.45° | 820 (55.7°) | 40.6 |

- **Zero-NaN stability:** all 4 solvers finite on all 180 frames (and >300 frames in live benchmark runs).
- **Zero body clipping:** post-step SDF clearance projection guarantees ≥4 mm clearance; measured max penetration = **0.000 mm** for all garments. Closest contacts: flag hoist vs pole 5.0 mm, tunic hem vs striding legs 4.0 mm, cape never closer than 73.8 mm (root/body follow exact capsule colliders).
- **Honest caveat — pure NeDO vs strain limiter:** with the limiter disabled (`NEDO_NO_STRAIN=1`, same meshes/wind/materials), 180-frame worst edge ratios were: Cape `[0.923, 1.140]`, Banner `[0.924, 1.179]`, Flag `[0.933, 1.108]`, Tunic `[0.880, 1.061]` — Cape/Banner transiently exceed 12% during gust peaks even at stiffness 2200–2400/4400–4800 and 15 iterations. The limiter only clamps edge lengths post-step; fold counts remain high (final folds 461–820, dihedral p95 21–83°). Pure NeDO fold richness was slightly higher still (Cape 693, Banner 836, Flag 865, Tunic 916 folds).
- **Material note:** reference `config.yaml` defaults (`density 0.2`, `tri_ke 10`, `tri_ka 20`, `edge_ke 0.001..0.004`) produce rubbery 15–20% static sag on metre-scale garments (2D tensile modulus ~30–38 N/m), and up to 1.7–4.3× dynamic stretch under wind. Acceptance runs use stiff game-cloth presets calibrated for <5% static sag: density 0.20–0.35, `tri_ke` 2000–2400, `tri_ka` 4000–4800, `edge_ke` 0.005–0.012 (stretching stiffness is ~50–100× the checkpoint training range; the learned optimizer still converged thanks to gradient/update normalization, but this is extrapolation and a promotion risk).
- **Timestep/substep comparison** (Castle Banner 512 v, 15-frame settling, `bench_physics dt`):

| Config | Evals/frame | ms/frame | Worst edge | Max folds / avg folds | Final p95° |
|---|---|---|---|---|---|
| 1×1/60 s, 15 iters | 15 | **31.9** | 0.990–1.023 | 65 / 45 | 6.2 |
| 1×1/60 s, 30 iters | 30 | 56.5 | 0.993–1.020 | 36 / 22 | 4.5 |
| 2×1/120 s, 12 iters | 24 | 49.1 | 0.993–1.019 | 37 / 27 | 4.9 |
| 3×1/180 s, 8 iters | 24 | 49.6 | 0.993–1.017 | 22 / 14 | 5.0 |

1×1/60 s with 12–15 iterations gives the best fluidity/cost ratio; substepping and doubling iterations smooth transients slightly but cost ~1.5–2× with fewer visible folds at this horizon. Substeps are not needed once stiff materials + strain limiter are used.

- **XPBD baseline** (same meshes, wind, colliders; 60 constraint iterations, 180 frames, `bench_physics xpbd`):

| Archetype | XPBD ms/frame | Worst edge | Final edge | Max/avg folds | Final p95° |
|---|---|---|---|---|---|
| Hero Cape | 3.64 | 0.915–1.516 | 0.965–1.231 | 200 / 145 | 13.9 |
| Castle Banner | 1.42 | 0.957–1.132 | 0.968–1.113 | 612 / 109 | 19.7 |
| Pole Flag | 1.27 | 0.962–1.079 | 0.986–1.044 | 733 / 184 | **2.3** |
| Tunic / Skirt | 3.28 | 0.902–1.101 | 0.954–1.072 | 680 / 574 | 23.2 |

XPBD is **~10–30× cheaper** than NeDO (1.3–3.6 ms vs 34–47 ms per garment solo) but visibly smoother/rubbery: much lower fold angles (flag p95 2.3° vs 83.4°), fewer average folds on the banner, and a 1.52× stretch excursion on the cape. NeDO's fold richness is clearly superior; XPBD wins decisively on latency.

---

## 4. Performance Benchmarks

### 4.1 CPU pure-Rust vs WGSL LearnedOptimizer (per forward; 15 iterations/frame projection)

Measured on Arc 140V (Vulkan, Mesa) and Core Ultra 7 258V (8 logical threads; `rayon` parallel fast path). `bench_nn` results (`results_bench_nn.md`):

| Verts | Tris | CPU seq nn ms | CPU par nn ms | WGSL compute ms | WGSL sync ms | CPU grad ms | CPU par iter ms | WGSL hybrid iter ms | CPU 15-it frame ms | WGSL hybrid 15-it frame ms |
|---|---|---|---|---|---|---|---|---|---|---|
| 256 | 450 | 2.713 | 1.313 | 1.109 | 1.097 | 0.045 | 1.358 | 1.142 | 20.4 | 17.1 |
| 625 | 1152 | 6.832 | 2.394 | 1.100 | 1.613 | 0.194 | 2.588 | 1.807 | 38.8 | 27.1 |
| 1024 | 1922 | 10.839 | 3.339 | 1.215 | 2.139 | 0.285 | 3.625 | 2.424 | 54.4 | 36.4 |
| 2025 | 3872 | 21.036 | 6.873 | 2.378 | 2.730 | 0.321 | 7.193 | 3.051 | 107.9 | 45.8 |

- WGSL implementation: 15 compute passes per forward (gradient-RMS reduction with workgroup tree reduction, input encoder, mean-graph aggregate, LayerNorm/MLP/residual, direction head, 96-channel pooling, scale head, history update), channel-major buffers with warp-coalesced 4-output GEMM, one 454 KB weight storage buffer. WGSL parity vs PyTorch: `1.58e-8` update / `9.06e-6` log_scale.
- GPU network compute is **~2–3× faster than CPU parallel** and **~6–9× faster than CPU scalar** per forward, but is pinned at a **~1.0 ms dispatch floor** (15 passes × ~65 µs on Mesa). "WGSL hybrid iter/frame" includes a CPU submit+readback per iteration and CPU analytical gradient; a full-GPU solver would remove the readback but still pays the 15-pass dispatch floor per iteration.
- Gradient computation is cheap (0.04–0.32 ms); the learned optimizer dominates by 10–30×.

### 4.2 Full 4-garment courtyard scene @ 1920×1200 High (DRS off)

- **Live scene** (all 4 garments simulated live + `update_mesh` every frame + render, 3.0 s, `results_bench_live.json`): **11.10 FPS**, 34 frames / 3.064 s, cloth sim **66.12 ms/frame** (4 garments in parallel rayon tasks), `update_mesh` **0.20 ms/frame**, renderer CPU 3.67 ms, renderer GPU **18.26 ms** (1.15 M tris across passes; 15,100 tris main view). Total benchmark program wall time 3.78 s.
- **Render-only streaming** (precomputed 180-frame playback + `update_mesh` every frame, same camera/resolution, 3.0 s, `results_bench_render.json`): **91.26 FPS**, 274 frames, `update_mesh` **0.20 ms/frame**, renderer CPU 1.11 ms, renderer GPU **8.95 ms**. The Nocturne renderer is easily fast enough; **cloth simulation is the sole bottleneck**.
- The 4-garment scene uses double-sided packed Meshes (front layer + flipped-winding/negated-normal back layer) streamed through `Renderer::update_mesh`; no back-face holes are visible from either side (see overview_t15/t25).

---

## 5. Visual Captures & Video

All under `/data/nocturne-scratch/w6-1a-nedo-spike/captures/`:

- `overview_t05.png` — 1280×800 High, all 4 garments at t=0.5 s
- `overview_t15.png` — 1280×800, t=1.5 s (banner billowing/back-face visible, flag wave, cape sway)
- `overview_t25.png` — 1280×800, t=2.5 s
- `cape_closeup.png` — 1280×800, hero cape on turning/torso/shoulder/arm capsule mannequin
- `tunic_stride.png` — 1280×800, linen/burgundy skirt over striding leg capsules (zero clipping)
- `banner_flag_closeup.png` — 1280×800, royal-blue/gold banner folds + green flag waves
- `nedo_cloth_demo.mp4` — 960×600, 90 frames, 3.0 s @ 30 fps, H.264 yuv420p (piped to `nice ffmpeg -c:v libx264 -pix_fmt yuv420p`), 283 KB

Scene uses `nocturne_procgen::texgen::materials::{woven_cloth (crimson cape, royal-blue/gold banner, forest-green flag, warm-linen + burgundy sash tunic), cobblestones, dry_stone_wall, timber_planks, forged_iron}`.

---

## 6. Proposed `crates/nocturne_cloth` Architecture (only if promoted later)

Given the HYBRID verdict, the crate should start with dual backends behind one engine interface:

```rust
pub enum ClothBackend { Xpbd /* default realtime */, NeDoCpu, NeDoGpu /* hero/offline */ }
pub struct ClothInstance {
    pub model: ClothModel,          // rest, faces, dm_inverse, area, mass, hinges, 1-ring CSR graph
    pub material: ClothMaterial,    // preset: Silk, Linen, Wool, Leather, BannerCanvas (density + tensile/bending)
    pub pins: PinSet,               // vertex indices -> animated targets
    pub colliders: Vec<BodyShape>,  // capsules, spheres, ground plane (shared with nocturne_physics capsules)
    pub wind: WindField,            // base + gusting/turbulent field sampled in world space
    pub state: ClothState,          // positions, velocities, NeDO History, GPU buffer handles
}
pub trait ClothSolver {
    fn step_frame(&mut self, dt: f32, control: &ClothControl, out: &mut [Vec3]);
    fn backend_latency_ms(&self) -> f32;
}
```

- **Backend choice:** XPBD (fast distance constraints + clearance projection) as default; NeDO as explicit hero/close-up preset (`backend = NeDoGpu`). Keep CPU NeDO for deterministic parity tests and low-end fallback.
- **Required NeDO promotion work (to close 5–8× gap):** full-GPU solver (gradient/contact in WGSL using vertex-incidence CSR to avoid atomics, history/positions resident on GPU, no CPU readback per iteration); batch all garments into one network dispatch chain with per-garment pooling/stats to amortize the 15-pass dispatch floor; fuse passes (e.g. norm+MLP, pooling+scale, direction+update) to target ≤6–8 passes; reduce iterations with warm-started history/substepping; evaluate f16 weights where parity allows.
- **Material presets:** expose Silk/Linen/Wool/Leather/BannerCanvas as calibrated density/tri_ke/tri_ka/edge_ke/friction sets; include a documented note that NeDO's checkpoint was trained on soft tensors (`tri_ke 5–25`, `tri_ka 10–50`) and that stiff game presets require either retraining or the PBD strain-limiter cleanup (band ~`[0.94,1.04]`, ~48 sweeps) to hold the 12% stretch band.
- **Renderer integration:** keep double-sided packing helper (`pack_double_sided` / `update_double_sided`) and stream every frame via `Renderer::update_mesh` in place; instance transform identity in world space (or local mesh space); shared `nocturne_render` material `woven_cloth` presets; `InstanceFlags::CAST_SHADOW`, no `WIND` flag (vertex deformation is baked). Double-sided packing avoids reliance on `MaterialDesc::double_sided` z-fighting and works with all renderer passes.
- **Tests/CI:** keep PyTorch golden parity fixture (`parity_ref.json`) gated on `<1e-4` for CPU+WGSL; 180-frame archetype soak test asserting no NaN, stretch band, zero penetration, and fold-richness thresholds vs XPBD baseline.
