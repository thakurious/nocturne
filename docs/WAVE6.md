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

### Batch 3 — Hybrid Cloth, Structural Destruction, Realistic Vehicles & AAA Weather/Seasons
| ID | Task | Spec | Status |
|---|---|---|---|
| W6-1d | **Hybrid `nocturne_cloth` (`XpbdFast` + Fused/Batched GPU `NeDoHero`):** dihedral bending + aerodynamic wind + SDF collisions; 1-submit fused/batched multi-garment WGSL NeDO (`1.96×` faster than spike, 0 mid-iter readbacks); embedded `nedo_weights_v1.bin` + Apache-2.0 notice | `docs/wave6/W6-1d-nocturne-cloth-hybrid.md` | **done** (18 tests, 0 warnings, 0 unsafe, 0 wgpu errors; All-XpbdFast 69.1 FPS / 2.33 ms for 4 garments) |
| W6-2 / W6-2b | **AAA Structural Destruction (`nocturne_fracture`):** 3D Voronoi clipper (`0.88 ms` / 28 shards, `0.0000%` vol error), `FractureStructure` contact/bond support graph with ground anchoring, localized impact cones, intact `Shape::Compound` topple + secondary ground-impact `Shape::ConvexHull` shatter, jagged relief, `HollowShell` thin planks, arbitrary concave plane slicing | `docs/wave6/W6-2-mesh-fracture.md` / `docs/wave6/W6-2b-aaa-structural-destruction.md` | **done** (9 tests, 0 warnings, 0 unsafe, 0 wgpu errors; 4 PNGs + 5 s MP4 audited at ~9/10 AAA) |
| W6-3 / W6-3b | **AAA Vehicles (`nocturne_vehicle`):** sphere-cast + 3-ray longitudinal wheel-arc suspension, asymmetric damping + progressive bump stop + anti-roll, load-sensitive Pacejka tires + friction ellipse + weather grip scaling, 6-speed auto/R/N drivetrain, `AssistConfig` (ABS, TCS, ESC, counter-steer, steering smoothing), `VehicleCameraRig`, live 4-wheel `stamp_ground_track` tire ruts | `docs/wave6/W6-3-realistic-vehicles.md` / `docs/wave6/W6-3b-aaa-vehicle-feel-and-visuals.md` | **done** (11 tests, 0 warnings, 0 unsafe, 0 wgpu errors; `0.017 ms/tick`, 3 PNGs + 15 s 450-frame MP4 audited) |
| W6-4 / W6-4b | **Unified Environment & Weather Framework + AAA Weather Realism:** 4-layer `EnvironmentController` (`Season`, `ClimateProfile`, `WeatherPreset`, `WorldEnvironmentSnapshot` in `nocturne_world`), fixed Wave 2 `atmo_noise.rs` period-tiling cloud stripes, `bevy_atmos`-inspired distance-compensated rain/snow + distant rain curtains, domain-warped cobble puddles (suppressed on meadow turf/forest floor), shelter AABB indoor exclusion, seasonal foliage/turf tint, canopy snow dusting, toroidal tracks | `docs/wave6/W6-4-weather-puddles-and-tracks.md` / `docs/wave6/W6-4b-environment-framework-and-aaa-weather.md` | **done** (168 render tests + 33 world tests, 0 warnings, 0 wgpu errors; storm `weather` `0.562 ms`, `tracks` `0.103 ms`; 4 PNGs + 3 s MP4 audited at ~9/10 AAA) |

### Batch 4 — Settlements, Spatial Audio Propagation, Armor & Fresh-Agent Game Proof
| ID | Task | Spec | Status |
|---|---|---|---|
| W6-5 | **Procedural Settlements, 3D WFC & Rich Enterable Interiors (`nocturne_procgen`):** deterministic AC-3 3D WFC (`4.74 ms` / `8×6×8`), multi-story enterable buildings with walkable staircases + stairwell cutouts + Rapier-ready hinged `DoorSpec` + furnished interiors + auto `shelter_boxes`/`acoustic_portals`, terrain-conforming settlements (`30.8 ms`) | `docs/wave6/W6-5-procedural-settlements-wfc-and-interiors.md` | **done** (50 tests, 0 warnings, 0 unsafe, 0 wgpu errors; 4 PNGs + 5 s walkthrough MP4 audited & polished) |
| W6-6 | **Spatial Audio Occlusion, Portal Diffraction & Acoustic Propagation (`nocturne_audio`):** BVH `AcousticScene`, 11 acoustic materials, multi-ray volumetric occlusion, 2-hop doorway portal diffraction with apparent-source bending, raycast room-size RT60 probe, live `AudioEngine` / `mixer::Core` integration | `docs/wave6/W6-6-spatial-audio-occlusion-and-propagation.md` | **done** (47 tests, 0 warnings, 0 new unsafe; `0.114 ms/frame` for 32 sources + room probe; heatmap + spectrogram + 6 s WAV audited) |
| W6-7 | **Physical Presence & Per-Part Armor Penetration (`nocturne_gameplay`):** `WeaponObstructionSolver` wall-pullback/cant, `LeanController` wall-clamped peek, `BodyPresenceRig`, dual-ray `FootIkSolver`, `HitboxRig` compound zones (`armored_knight`, `tactical_operator`, `armored_vehicle_hull`), obliquity `t/cos(θ)`, glancing ricochets, ceramic/steel degradation (`0.238 µs/impact`) | `docs/wave6/W6-7-physical-presence-and-armor-penetration.md` | **done** (31 tests, 0 warnings, 0 unsafe, 0 wgpu errors; 3 PNGs + 4 s slow-mo MP4 audited & polished) |
| W6-8 | **Fresh-Agent Outside Game Acceptance Test:** brand-new game built outside `/data/nocturne` reading ONLY `docs/ENGINE_GUIDE.md` & `docs/SHADER_SKILL.md` (depends only on `nocturne` facade) | `docs/wave6/W6-8-fresh-agent-outside-game.md` | **in progress** |
