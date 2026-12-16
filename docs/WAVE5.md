# Wave 5: Nocturne Engine Shape & 5 × 5 km World (opened 15 Dec 2026)

Following the owner's decisions in `docs/ENGINE_REVIEW.md` (15 Dec 2026):
- **Engine name:** **Nocturne** (`nocturne_*` crates, `NOCTURNE_*` env vars).
- **Game name:** **Kestrel Range** (`kestrel*` crates), kept strictly as a showcase/demo for the engine.
- **Target:** any 3D genre (RPG, open world, FPS, driving, etc.), high-detail grounded realism, agent-drivable and checkable without a screen, optimised for integrated and handheld GPUs (High preset upscaled from ~80%, Ultra native), Linux + Windows + macOS (`wgpu::Backends::PRIMARY` with capability checks and fallbacks).
- **Deferred (out of scope for Wave 5):** sound recordings/new synthesis system (later), multiplayer/co-op (5.8 deferred), 2D toolkit (later).

`R` = `/data/nocturne` (standalone 100% Kestrel-free engine repo; Kestrel Range showcase lives separately in `/data/kestrel-range`).
Backup bare repos: `/data/nocturne.git` (engine) and `/data/kestrel-range.git` (showcase game). Tar snapshot before wave 5: `/data/kestrel-scratch/backups/pre-wave5-2026-12-15.tar`.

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

### Batch 2 (Engine extraction — complete!)
| ID | Task | Spec | Status |
|---|---|---|---|
| W5-4 | `nocturne_platform` crate (surface, rebindable action input, paths) + `wgpu::Backends::PRIMARY` / `GpuCapabilities` (Linux/Windows/macOS) | `docs/wave5/W5-4-platform-and-backends.md` | done (`d8b4f3c`, 21+136+85 tests) |
| W5-5 | `nocturne_app` crate (fixed-step loop, deterministic PNG capture, unified `BenchRecorder`/`PacingController`, common CLI parsers; rewire `nocturne_lab`) | `docs/wave5/W5-5-app-crate.md` | done (`ac29609`, 30+16 tests) |
| W5-6 | Separate `kestrel_content` out of `nocturne_procgen` (move `level/`, `texgen/recipes.rs`, `meshkit/kit/` to `games/kestrel/crates/kestrel_content/`) | `docs/wave5/W5-6-kestrel-content-split.md` | done (`4754b9a`, 33+27 tests, engine 100% Kestrel-free) |
| Research | Foliage & rocks deep survey (Blueprint Bin vegetation guides, ProcThreeTree 1,444-species audit, SeedRock, Poly Haven, GPU Bézier grass, octahedral impostors) | `docs/wave5/RESEARCH-foliage-and-rocks.md` | **approved by owner (15 Dec 2026)** — hybrid ProcThreeTree + Blueprint Bin guides |

### Batch 3 (Multi-Biome Foliage, Grass, Impostors & Rocks — complete!)
Strict anti-flicker & optimization gates: mip alpha-coverage preservation (no distant crown thinning/strobing), stable world-locked instance IDs + IGN complementary dithered LOD/impostor cross-fade, TAA wind motion vectors (`_WIND` -> `InstanceFlags::WIND`), dense 7-blade arching toroidal GPU Bézier grass with noise-warped 56 m horizon fade, natural fractal wilderness groves/clearings, and 60+ FPS @ 1920×1200 on Arc 140V.
| ID | Task | Spec | Status |
|---|---|---|---|
| W5-7 | `nocturne_foliage` (data-driven `FoliageBlueprint`, seeded per-tile Poisson scatter per `hungryproton-scatter`, road/water/pad/slope exclusion) + 6 new multi-biome `ProcThreeTree` exports | `docs/wave5/W5-7-foliage-scatter-and-assets.md` | done (`49bc4b9`, 22 tests, 1.9 ms/tile) |
| W5-8 | Anti-flicker mip alpha-coverage preservation + GPU Toroidal Bézier Grass pass in `nocturne_render` (`brunosimon/folio-2025` + *Ghost of Tsushima*, sun/shadow/wind/TAA velocities) | `docs/wave5/W5-8-gpu-grass-and-mip-coverage.md` | done (`de49fe4`, 140 render tests) |
| W5-9a | Hemisphere Octahedral Impostor baker & renderer (`tree-impostor-capture--samg-coder-procthreetree`) + complementary screen-door dither in `nocturne_render` | `docs/wave5/W5-9a-impostors-and-dither.md` | done (`849a746`, 147 render tests, 0.98–1.00 silhouette match) |
| W5-9b | Wire live multi-biome foliage, toroidal grass & impostors into `--scene terrain` + Kestrel-free `foliage_world` sample & `ENGINE_GUIDE` docs | `docs/wave5/W5-9b-live-foliage-terrain-integration.md` | done (`70a7ff8`, 69.4 FPS @ 1920×1200, 12 views + motion) |
| W5-9c | Dense 7-blade arching carpet grass & forest beds + natural fractal grove/clearing scatter (eliminate orchard grid) + vibrant 3D foliage lighting + IGN dither + oasis pond alignment | `docs/wave5/W5-9c-foliage-visual-polish.md` | done (`3a70246`, 103.0 FPS @ 1920×1200, 230 tests) |
| W5-9d | Seamless 56 m noise-warped grass horizon fade (403k blades) + interior lush `forest_floor` oak/fern grove framing | `docs/wave5/W5-9d-grass-horizon-and-forest-floor.md` | done (`ad6cfa9`, 91.8 FPS @ 1920×1200, p99 14.1 ms, `grass` 1.83 ms, 0 wgpu errors) |
| W5-9e | Foliage realism overhaul: fine meadow grass + 6 new offline `ProcThreeTree` species (European Beech, Paper Birch, Douglas Fir, Mossy Fallen Timber, Oxeye Daisy, Blue Agave) + craggy Poly Haven boulders + 9 baked impostor species | `docs/wave5/W5-9e-foliage-realism-overhaul.md` | done (`8c0fbb9`, 84.6 FPS @ 1920×1200, 232 tests) |
| W5-9f/9g | Procedural 4-layer botanical fountain-fan fine grass tuft cards (mip alpha-coverage preserved, ~4.6M fine blades) + physically grounded linear PBR chlorophyll colors harmonized with ferns & terrain | `docs/wave5/W5-9g-botanical-grass-tufts-and-pbr-color.md` | done (`e875b0c`, 90.3 FPS @ 1920×1200, superseded by W5-9h–9j) |
| W5-9h–9j | *Ghost of Tsushima*–style pure smooth 7-vertex quadratic Bézier grass: dual-ring frustum-biased toroidal rings (Ring 0 ~336 blades/m² 2-tier under-carpet + crest, Ring 1 60.7 m reach, full-height stochastic handoff, seamless terrain horizon melt), sign-aligned ribbons + AA width floor, alpine snow-onset fade, and disabling Kestrel's desert-dust overlay on multi-biome terrain | `docs/wave5/W5-9j-seamless-ring-handoff-and-horizon-melt.md` | done (232 tests, 0 wgpu errors; AC 73.95 FPS / battery 15 W 46.2 FPS @ 1920×1200 High DRS-off) |

### Batch 4 (Complete! — Upscaling, 24h Dynamic World/Interior Lighting, World, Facade, Nav & CLI)
| ID | Task | Notes |
|---|---|---|
| W5-10 | Temporal upscaling (High preset `0.80` → 1920×1200, Ultra native `1.0`) + pass-budget shrink (`clouds` 1/3 res Medium, cached `gtao`/`clouds` bind groups, bloom/debug fixes) | **done** (`0873918`, 0 warnings, PSNR 33.35 dB / MAE 1.91 vs native 1.0, `clouds` -75% to 0.32 ms, `gtao` -36%, +19.2% FPS on battery) |
| W5-10b/c | Dynamic 24-hour World, Forest & Interior Lighting (zero per-house baking) + LotR-inspired Hillside Village Proof (`nocturne_procgen::arch`, terrain-following 3-bounce GI, DDGI `.a` thin-wall clearance leak guard, `set_lighting_focus` for top-down/isometric, grass & impostor GI + local lights, calibrated moody amber hearth/downward lanterns, flat wall normals) | **done** (209+ tests, 0 warnings, 0 wgpu errors, **83.50 FPS** @ 1920×1200 High DRS-off; calibrated 16-shot 24h sweep `06:30/12:00/17:30/23:00` visually audited) |
| W5-11a | `nocturne_world` (generational ECS + `SceneDesc` + `project-forge` typed JSON `CommandBus`) + `nocturne` facade crate (`use nocturne::prelude::*;`, `Game` trait) + `nocturne` CLI (`commands`, `probe-image`, `world-run`, `accept`) + `tools/check_arch.py` + `docs/CAPABILITY_MATRIX.md` | **done** (45 tests, 0 warnings, `check_arch.py` + `check_docs.py` + `nocturne accept --skip-gpu` all exit 0) |
| W5-11b | Tiled 5×5 km Navigation Mesh in `nocturne_ai::nav::tiled` (chunk streaming/eviction, border portals, hierarchical portal A* + corridor string pulling, dynamic tile invalidation) | **done** (61 tests, 0 warnings; `32×32` tile bake `0.031 ms`, `500 m` cross-tile query `1.00 ms`, unreachable early-out `0.004 ms`) |

## 4. Future Exploration & External Reference Repos

Recorded per owner request (15 Dec 2026) for deeper exploration:

1. **SpawnForge / Project Forge (`https://github.com/Tristan578/project-forge`) — Wave 5 Batch 4 + deeper follow-up:**
   - **Adopted in Wave 5 (W5-11):** single unified JSON command/event bus shared by CLI, tools, scripts, and AI agents; strict command-boundary input validation returning structured `{ success, error }` payloads; machine-enforced architecture boundary checks; honest end-to-end capability matrix banning mocked proofs; registry-generated docs/schemas.
   - **Explore further later:** MCP relay architecture (keeping Nocturne's command surface compact and 100% verified, avoiding 383-command bloat), visual editor shell decoupled strictly over the command bus, and drag-and-drop/data-driven game behaviors.
2. **C++ 3D Styles (`https://github.com/petergpt/cpp-3d-styles`, MIT — 630 styles + 15 short films) — Post-Wave-5 cinematics, look-dev & procedural reference:**
   - **In-engine Look Recipes & Cutscene Sequencer:** adopt the searchable Look Recipe pattern (data-driven `Environment` + `RenderSettings` post/grade + lens/weather presets) and deterministic code-driven shot sequencer (`frame(t)` camera rails, lighting/animation beats, `ffmpeg` MP4 video capture, and "prove the hardest beat in motion" verification) running directly on Nocturne's 60+ FPS GPU renderer.
   - **MIT technique & math reference:** study and port self-contained procedural geometry (lathed/swept shapes into `nocturne_procgen`), shaders (wet puddles/enamel ripples, volumetric light shafts, rain/weather), and pure-code procedural score/sound synthesis (when revisiting `nocturne_audio`).
   - **Offline stylized cinematics:** optional external workflow for pre-rendered stylized intro movies or trailers where appropriate.
