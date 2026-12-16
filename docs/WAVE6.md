# Wave 6: Shader & Material Craft, NeDO Cloth & Physics Spikes, Living World (opened 16 Dec 2026)

Workspace root: `/data/nocturne` (standalone MIT engine repo; backup `/data/nocturne.git`).
Showcase game: `/data/kestrel-range` (separate repo linking `/data/nocturne/crates/*`; must stay 100% API-compatible).

## Rules
- **Hard two-part separation:** every capability built splits cleanly into (1) generic, data-driven engine crates (`crates/nocturne_*`, zero game-specific hardcoding) and (2) demo/test scenes (`tools/lab/`, `samples/`).
- **AAA Visual Bar & Perf Gate:** High preset (`0.80` temporal upscale → `1920×1200`) must stay **>= 60 FPS** on Intel Arc 140V with **0 wgpu validation errors** and **0 compiler warnings**.
- **Delegation:** all code implementation runs on `opencode` / `opencode-go/deepseek-v4.1-flash` with written specs, disjoint owned files, `nice -n 10`, and `flock /data/nocturne/target/gpu.lock` on all GPU commands. Visual & lighting review stays with the orchestrator.

## Batch Plan & Status

### Batch 1 — Step 1: Soak `gokayfem/shader-skills` & `gokayfem/glsl-studies` (MIT)
| ID | Task | Spec | Status |
|---|---|---|---|
| W6-0a | Verified WGSL Shader Stdlib (`shaders/lib/{hash_noise,sdf,color_fog}.wgsl`) + automated GPU shader-math QA tests + `docs/SHADER_SKILL.md` + `THIRD_PARTY_NOTICES.md` + cloud depth ridge early-out & half-res volumetric light shafts | `docs/wave6/W6-0a-wgsl-stdlib-and-shader-skill.md` | **done** (156 render tests pass, 0 warnings, clouds 0.34 ms, shafts 0.77 ms) |
| W6-0b | Initial 8 studio-grade procedural PBR materials in `nocturne_procgen::texgen::materials` + village architecture visual upgrade | `docs/wave6/W6-0b-glsl-studies-pbr-materials.md` | **done** (visually audited noon/night village, 31–80 ms @ 512²) |
| W6-0c | Expand `texgen::materials` from 8 → 24 core game-world PBR presets + timber/stone polish + curated `glsl-studies` catalog index in `docs/SHADER_SKILL.md` | `docs/wave6/W6-0c-pbr-material-expansion-and-catalog.md` | **done** (42 procgen tests, 53.3 ms avg / 79.3 ms worst @ 512², 6×4 contact sheet audited) |

### Batch 2 — Step 2: NVIDIA NeDO Fluid Cloth Spike + Physics (`rapier3d`) Migration
| ID | Task | Spec | Status |
|---|---|---|---|
| W6-1a | **NeDO (`zhojyu/nedo`, Apache-2.0) fluid cloth spike:** `113,574`-param pretrained weights exported, `<1e-4` CPU & WGSL parity, 4 archetypes (cape, banner, flag, striding tunic) + MP4 + XPBD comparison | `docs/wave6/W6-1a-nedo-cloth-spike.md` / `docs/wave6/W6-1a-nedo-cloth-report.md` | **done — HYBRID** (fluid folds & 0.000 mm pen, but 15-pass Mesa dispatch floor gives 11.1 FPS live vs 91.3 FPS render-only; recommend hybrid `nocturne_cloth` = XPBD default + batched/fused GPU NeDO hero mode) |
| W6-1b | **Physics decision spike (Own `nocturne_physics` vs `rapier3d 0.36.1`):** 5-workload benchmark, determinism & capability audit | `docs/wave6/W6-1b-physics-rapier-spike.md` / `docs/wave6/W6-1b-physics-decision-report.md` | **done — ADOPT RAPIER** (Option B approved by owner) |
| W6-1c | **Adopt `rapier3d 0.36.1` behind `nocturne_physics`:** private backend, `enhanced-determinism` default, `ConvexHull`/`TriMesh`/`Compound` + `Spherical`/`Revolute`/`Prismatic`/`Spring` joints, tuned S2 sleep, zero-edit Kestrel compatibility | `docs/wave6/W6-1c-rapier-physics-backend.md` | **done** (35 physics tests, 7 samples tests, Kestrel zero-edit check pass, 0 warnings) |

### Batch 3 — Destruction, Vehicles, Weather & Ground Deformation
| ID | Task | Notes |
|---|---|---|
| W6-2 | 3D Mesh Fracture & Destruction | `openfracture` guide + pure-Rust Voronoi check (`meshless_voro` / `voronoid`) |
| W6-3 | Vehicles, Suspension, Tires & 3rd-Person Camera | `joltphysics` guide + Pacejka curve (`ten-tenths` ref) on 5×5 km proving ground & off-road track |
| W6-4 | Weather (rain, snow, dust storms, wet puddles) & GPU Toroidal Ground Deformation (mud/snow/sand tracks) | `weather-effects` + `ground-deformation` + `glsl-studies` + `bevy_atmos` |

### Batch 4 — Settlements, Spatial Audio Propagation, Armor & Fresh-Agent Game Proof
| ID | Task | Notes |
|---|---|---|
| W6-5 | Procedural Settlements, 3D WFC & Rich Interiors | `debroglie` / `ghx_proc_gen` + offline Blender Geometry Nodes modular `.glb` kits |
| W6-6 | Spatial Audio Occlusion & Acoustic Propagation | `omg-audio` / `audionimbus` (Steam Audio) / `atrium-acoustics` spike behind `nocturne_audio` |
| W6-7 | Physical Presence & Per-Part Armor Penetration | `plate-armor-penetration` guide |
| W6-8 | Fresh-Agent Outside Game Acceptance Test | Built strictly from `ENGINE_GUIDE.md` + `SHADER_SKILL.md` |
