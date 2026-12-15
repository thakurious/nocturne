# Wave 5: Nocturne Engine Shape & 5 × 5 km World (opened 15 Dec 2026)

Following the owner's decisions in `docs/ENGINE_REVIEW.md` (15 Dec 2026):
- **Engine name:** **Nocturne** (`nocturne_*` crates, `NOCTURNE_*` env vars).
- **Game name:** **Kestrel Range** (`kestrel*` crates), kept strictly as a showcase/demo for the engine.
- **Target:** any 3D genre (RPG, open world, FPS, driving, etc.), high-detail grounded realism, agent-drivable and checkable without a screen, optimised for integrated and handheld GPUs (High preset upscaled from ~80%, Ultra native), Linux + Windows + macOS (`wgpu::Backends::PRIMARY` with capability checks and fallbacks).
- **Deferred (out of scope for Wave 5):** sound recordings/new synthesis system (later), multiplayer/co-op (5.8 deferred), 2D toolkit (later).

`R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.
Backup bare repo: `/data/nocturne.git`. Tar snapshot before wave 5: `/data/kestrel-scratch/backups/pre-wave5-2026-12-15.tar`.

## 1. Completed opening steps (orchestrator, 15 Dec 2026)

- **Step 1 (git + pipelined bench):**
  - `git init -b main` with git-lfs (`assets/**`), initial commit `d6ed592`, pushed to `/data/nocturne.git`.
  - Added `--pipelined` to `kestrel --bench` (`bbe58c1`, 2 frames in flight matching the windowed game).
  - Baseline on Intel Arc 140V (battery, `balanced` profile, 1920×1200 High, DRS off, 3 runs each):
    - Serialised (`wait_idle`): avg 25.54–26.60 ms (37.6–39.1 FPS), GPU avg 20.18–21.72 ms, CPU ~2.6–2.9 ms.
    - Pipelined (2 in flight): avg 24.39–25.84 ms (38.7–41.0 FPS), p50 23.13–23.64 ms, GPU avg 24.12–25.69 ms.
    - Finding: pipelining saves ~1.5–2.0 ms of CPU overlap, but steady GPU load hits the laptop's thermal/power envelope on battery faster; native 1920×1200 still leaves no budget for Wave 5–7 features, confirming the upscaled High preset + pass budget (ENGINE_REVIEW §6).
- **Step 2 (rename):** `kiln` → `nocturne` across 258 files, crate dirs, env vars, docs, desktop entry (`9eff5df`). Build + 168 tests + headless sim + `check_docs.py` pass.
- **Step 3 (folder layout):** `crates/` split into `engine/crates/`, `engine/samples/`, `games/kestrel/crates/`, `tools/lab/` (`930b865`), `tools/check_docs.py` updated. Build + 168 tests + headless sim + `check_docs.py` pass.

## 2. Rules for Wave 5 tasks

- **Hard two-part separation (owner rule, 15 Dec 2026):** every capability built from now on MUST have two separate parts: (1) a generic, data-driven **engine part** (`engine/crates/*`) reusable for any future game/world condition (never hardcoding a specific map, biome layout, or game rule), documented in `docs/ENGINE_GUIDE.md` + `engine/samples/`; and (2) a **game/demo part** (`games/kestrel/*` or `games/testbed/*`) constructed strictly *from* those engine capabilities.
- Subagents run ONLY on `opencode` / `opencode-go/deepseek-v4.1-flash` ("DeepSeek V4.1 Flash 1214") in isolated git worktrees (`isolation: "worktree"`).
- At most 3 agents running concurrently on this laptop. Every cargo command uses `nice -n 10`.
- Every GPU command uses `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 ...`.
- Do NOT edit files outside your task spec. Commit your finished work to your worktree branch (never push or reset) and report the exact commit hash, files touched, and measured test/check outputs.
- Lighting and visual review remain the orchestrator's own work.

## 3. Work batches & status board

### Batch 1 (Engine extraction + 5×5 km dynamic terrain — in progress)
| ID | Task | Spec | Status |
|---|---|---|---|
| W5-1 | `nocturne_ui` crate (extracted from `kestrel_present` + generic UI layout/widgets) | `docs/wave5/W5-1-ui-crate.md` | done (`de5ac46`, 24+23 tests) |
| W5-2 | `nocturne_gameplay` crate (springs, interp, FreeCam, StaticProbe + SpringArm/Orbit/Shake) | `docs/wave5/W5-2-gameplay-crate.md` | done (`d5b2123`, 25+85 tests) |
| W5-3 | `nocturne_terrain` crate (5×5 km multi-biome heightfield, f64 WorldPos, quadtree LOD meshing, worker streaming) | `docs/wave5/W5-3-tiled-terrain.md` | done (`e62640d`, 21 tests, LOD0 2.5–3.1 ms) |
| W5-3b | `nocturne_terrain` Blueprint Bin guide hardening (cavity AO fix, SebLague macro erosion, zero-hole/hysteresis/coarsening/gen-token streaming, guide notes) | `docs/wave5/W5-3b-terrain-hardening.md` | done (`d41c67b`, 27 tests, 70 ms init, 2.0 ms LOD0) |
| W5-3c | Live dynamic GPU streaming terrain (`Renderer::update_mesh` slot reuse + `nocturne_lab --scene terrain` captures & 180 m/s streaming bench) | `docs/wave5/W5-3c-terrain-gpu-streaming.md` | done (`15d9e95`, 132 render tests, 92.7 FPS @ 1920×1200) |
| W5-3d | Data-driven `TerrainBlueprint` (two-part separation) + fix stalagmite mountains/erosion units, spiky dunes, circular lake/oasis, river water | `docs/wave5/W5-3d-terrain-blueprint-and-sculpt.md` | done (`e1208d0`, 35 tests, p95 slope 30.25°, 3.2 m erosion RMS, 2nd world verified) |
| W5-3e | Fix `shadows.rs` stale `WORLD_SLOT` shadows, full-horizon LOD4, ocean foam dots, crisp PBR material, engine `DynamicMeshPool`, `ENGINE_GUIDE` + sample | `docs/wave5/W5-3e-terrain-shadows-horizon-and-docs.md` | done (`ec5cfaf`, 134 render + 6 sample tests, full horizon, 96.6 FPS) |
| W5-3f | Eliminate macro/micro terrain tiling patterns & domain-warp biome borders | `docs/wave5/W5-3f-terrain-tiling-and-borders.md` | done (86.14 FPS @ 1920×1200, p99 16.58 ms, all 8 captures verified) |

### Batch 2 (Engine extraction — running in parallel, strictly disjoint files)
| ID | Task | Spec | Status |
|---|---|---|---|
| W5-4 | `nocturne_platform` crate (surface, rebindable action input, paths) + `wgpu::Backends::PRIMARY` / `GpuCapabilities` (Linux/Windows/macOS) | `docs/wave5/W5-4-platform-and-backends.md` | running |
| W5-5 | `nocturne_app` crate (fixed-step loop, deterministic PNG capture, unified `BenchRecorder`/`PacingController`, common CLI parsers; rewire `nocturne_lab`) | `docs/wave5/W5-5-app-crate.md` | running |
| W5-6 | Separate `kestrel_content` out of `nocturne_procgen` (move `level/`, `texgen/recipes.rs`, `meshkit/kit/` to `games/kestrel/crates/kestrel_content/`) | `docs/wave5/W5-6-kestrel-content-split.md` | running |
| Research | Foliage & rocks deep survey (Blueprint Bin vegetation guides, ProcThreeTree 1,444-species audit, SeedRock, Poly Haven, GPU Bézier grass, octahedral impostors) | `docs/wave5/RESEARCH-foliage-and-rocks.md` | ready for owner review |

### Batch 3 (Planned — 5×5 km testbed world, culling, nav, world & facade)
| ID | Task | Notes |
|---|---|---|
| W5-7 | `nocturne_world` (entity storage spike + unified scene description) + `nocturne` facade crate | Games link only `nocturne` |
| W5-8 | GPU-driven culling / Hi-Z occlusion + octahedral impostors (ROADMAP 5.3) | Compute frustum + depth pyramid culling; Metal fallback path |
| W5-9 | Tiled navmesh (`navmesh-rs` adoption, ROADMAP 5.5) + 5×5 km `games/testbed` program (ROADMAP §11) | Multi-biome streaming world with roads, scatter, free camera |
| W5-10 | `nocturne` CLI (`tools/cli/`, JSON envelope + acceptance gate, ROADMAP 5.9) + Effekseer-class effects comparison (D13) | Agent interface + measured effects bar |
