# W6-1d: `nocturne_cloth` — Hybrid Real-Time XPBD + Fused/Batched NVIDIA NeDO Cloth Engine

Workspace: `/data/nocturne` (standalone MIT engine repo).
Pre-staged assets & spike reference:
- `/data/nocturne/crates/nocturne_cloth/assets/nedo_weights_v1.bin` (`454 KB`, exported from `zhojyu/nedo` `2026-12-08.pt`, Apache-2.0)
- `/data/nocturne/crates/nocturne_cloth/assets/parity_ref.json` (golden PyTorch parity fixture)
- `/data/nocturne-scratch/w6-1a-nedo-spike/` (read-only spike reference with exact PyTorch-verified CPU/WGSL math, XPBD baseline, and 4-garment courtyard showcase)

## Goal

Build Nocturne's production, generic, data-driven cloth engine crate `crates/nocturne_cloth` combining **the best of NVIDIA NeDO's wrinkle-rich physical fidelity AND real-time 60+ FPS optimization**:
1. **`ClothBackend::XpbdFast` (default 60+ FPS real-time backend):**
   - High-speed sub-stepped XPBD upgraded with **true aerodynamic wind drag/lift**, **isometric dihedral bending constraints** (much richer folds than distance-only XPBD!), **per-material stretch/bend compliance**, and **exact SDF capsule/sphere/ground collision + Coulomb friction** — runs **4 garments in `< 2.5 ms/frame` total** (`60–90+ FPS` at 1920×1200 High!).
2. **`ClothBackend::NeDoHero` (fused/batched WGSL GPU + CPU reference backend):**
   - Runs the exact `113,574`-param pretrained NeDO learned graph optimizer (`nedo_weights_v1.bin` embedded via `include_bytes!`, plus optional external loader `NeDoWeights::from_bytes`) with **two critical optimizations over the W6-1a spike**:
     - **(a) Multi-garment batching:** pack all active `NeDoHero` garments into ONE contiguous GPU vertex/graph buffer with per-garment segment reductions (`free_rms`, pooled `scale_head`) so all hero garments share ONE dispatch chain instead of paying the Mesa Vulkan dispatch floor per garment!
     - **(b) Fused full-GPU solver passes (NO CPU readback between iterations!):** fuse the analytical energy gradient (inertia + gravity + aerodynamic wind + Neo-Hookean stretching + hinge bending + body SDF contact via vertex-incidence CSR or atomic-free gather) + fused network passes (`input_encoder + norm1`, `neighbor_mean + proj + norm2 + mlp + output_norm`, `direction + pool + scale + update + pin/strain clamp`) targeting **`<= 6–8` compute passes per iteration** and running all iterations in ONE command encoder submit per frame!
   - Also keep the clean CPU NeDO backend (`ClothBackend::NeDoCpu`) for deterministic headless tests and PyTorch parity CI (`< 1e-4` vs `parity_ref.json`).
   - Pair NeDO with the calibrated PBD strain-limiter safety pass (`[0.94, 1.04]`) + hard SDF body clearance projection (`0.000 mm` clipping!).
3. **Clean, generic engine API & material presets:**
   - `ClothWorld`: manages any number of cloth garments (`ClothHandle`), shared `WindField`, shared `BodyCollider` list (`Capsule`, `Sphere`, `GroundPlane`), per-garment `ClothBackend` (`XpbdFast`, `NeDoHero`, `NeDoCpu`), and `step(dt)`.
   - `ClothMaterial`: presets `Silk`, `Linen`, `Wool`, `HeavyCloak`, `BannerCanvas`, `FlagRipstop`, plus custom parameters (`density`, `stretch_stiffness`, `bend_stiffness`, `drag`, `lift`, `friction`).
   - Mesh helpers: `build_grid_cloth`, `build_cylinder_skirt`, `pack_double_sided_mesh` (for zero back-face culling holes when streaming to `nocturne_render::Renderer::update_mesh`).

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-3 and W6-4):**
- `crates/nocturne_cloth/**` (note: `Cargo.toml` already exists in root workspace — you may add `rayon` ONLY if already in `Cargo.lock` or keep zero extra third-party deps beyond workspace deps; check `Cargo.lock` first!)
- `THIRD_PARTY_NOTICES.md` (append `zhojyu/nedo` Apache-2.0 notice for `nedo_weights_v1.bin` & NeDO solver architecture)

**Do NOT touch** root `Cargo.toml`, `Cargo.lock` (unless adding no new crates), `crates/nocturne_render/**`, `crates/nocturne_vehicle/**`, `crates/nocturne_fracture/**`, `crates/nocturne_physics/**`, `tools/**`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command (GPU tests, demo captures/benches) with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Benchmarks run ≤ 4 seconds.
- Zero compiler warnings, zero `unsafe`, 0 wgpu validation errors.

## Acceptance Criteria

- **A1 (Unit + GPU tests):**
  `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_cloth` → 0 warnings, 0 failed:
  - PyTorch parity test (`< 1e-4` max abs diff on both `NeDoCpu` and fused/batched `NeDoHero` WGSL vs `assets/parity_ref.json`).
  - 180-frame stability tests across all 4 archetypes (cape, banner, flag, striding skirt) on BOTH `XpbdFast` and `NeDoHero`: 0 NaNs, edge stretch within `[0.88, 1.12]`, `0.000 mm` body penetration, and visibly higher fold angles on `XpbdFast` (dihedral bending + wind) than W6-1a's raw XPBD!
  - Multi-garment batched `NeDoHero` GPU test verifying 4 packed garments step together in 1 submit with zero CPU readback between iterations.
- **A2 (Performance benchmark — 4 garments live @ 1920×1200 High, DRS off):**
  Build `crates/nocturne_cloth/examples/cloth_showcase.rs` (4 garments: hero cape, castle banner, pole flag, striding tunic) and benchmark BOTH modes for 3 seconds:
  1. **Hybrid mode** (Hero Cape + Striding Tunic on batched/fused GPU `NeDoHero`, Banner + Flag on `XpbdFast`) — report sim ms/frame and full 1920×1200 FPS!
  2. **All-`XpbdFast` mode** (all 4 garments on `XpbdFast`) — target **`>= 60 FPS`** (on AC; or sim **`<= 3.0 ms/frame`** total!).
  3. **All-`NeDoHero` fused/batched GPU mode** (all 4 garments batched in one GPU dispatch chain) — report exact speedup vs W6-1a's `66.1 ms/frame`!
- **A3 (Visual proof captures & MP4):**
  Save to `/data/nocturne-scratch/w6-1d/`:
  - `hybrid_overview.png`, `hybrid_cape_tunic.png`, `xpbd_fast_overview.png` (`1280×800` High)
  - `cloth_hybrid_demo.mp4` (`960×600`, 90 frames @ 30 fps, H.264 `yuv420p` via `nice -n 10 ffmpeg`) showing the Hybrid mode live in motion!
- **A4 (Docs & arch gates):**
  Write a complete `crates/nocturne_cloth/README.md` with Modules & Entry points tables; verify `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` both exit 0.

Return a concise summary with files, test counts, fused/batched GPU speedup vs W6-1a, Hybrid / XpbdFast / NeDoHero ms & FPS, capture/video paths, and gate outputs.
