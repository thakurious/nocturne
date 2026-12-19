# Nocturne

**Nocturne** is a from-scratch, modular 3D game engine written in Rust on top of `wgpu`: deterministic
fixed-step simulation, physically based rendering, AAA character/creature animation and rigging, procedural
worlds, vehicles, audio and world streaming behind clean reusable APIs.

The workspace contains **24 engine, facade and tooling crates** under `crates/` and `tools/`, plus a runnable
`nocturne_samples` package (25 Cargo workspace members). Engine crates keep a strict engine/game boundary:
Kestrel Range is a showcase game built on the engine in a separate repository, never fused into it. The
rendering, physics, world, animation, rigging, asset, procedural, cloth, fracture and vehicle engine crates
contain zero `unsafe`; the only `unsafe` is the small lock-free SPSC ring and audio device callback boundary
in `nocturne_audio`. Simulation is deterministic and fixed-step at 60 Hz.

## Capabilities

- **Rendering (`nocturne_render`)**: GGX/multiscatter PBR with two-layer clearcoat lacquer, porous
  micro-grain/streak weathering, organic `subsurface` scattering and Charlie `sheen` cloth lobe; reverse-Z
  Hi-Z SSR with temporal denoise and clearcoat SSR; `ReflectionProbeDesc` /
  `Renderer::set_reflection_probe` cubemap fallback; 16-tile cached local shadow atlas (spot and point cube
  lights) with CSM sun/moon shadows; 3D volumetric froxel fog; two-cascade DDGI light probes; TAA; procedural
  sky, stationary/dynamic clouds, water, weather, rain/snow and ground tracks.
- **Animation & rigging (`nocturne_asset`, `nocturne_rig`, `nocturne_anim`, `nocturne_world`, `nocturne_physics`)**:
  glTF 2.0 `skins`/`animations` import, 128³ Geodesic Voxel Binding with rigid-plate locking and 12-pose
  deformation QA, GPU Dual-Quaternion Skinning with live shadows/skinned velocity/HDR trail ribbons,
  `AnimGraph` with masked/additive layers and quintic inertialization, motion matching with trajectory
  prediction, stride/orientation/slope pose warping and target-aligned motion warping, biped and quadruped
  gait full-body IK with strict foot locking, spring-bone chains, Rapier `ActiveRagdollChain` and
  `AngularPdMotor` articulated ragdoll control, and the `AnimPlayer` ECS component plus `AnimWorldBridge`.
- **Physics, destruction, cloth & vehicles (`nocturne_physics`, `nocturne_fracture`, `nocturne_cloth`, `nocturne_vehicle`)**:
  Rapier-backed rigid bodies, joints, character controller and exact swept combat queries; Voronoi structural
  fracture with support graphs, topple and convex-hull rubble; hybrid sub-stepped XPBD + GPU NeDO cloth; and
  raycast-suspension Pacejka vehicles with 9 calibrated archetypes, doors/occupancy articulation, lights and
  TPS/FPS/Hood camera modes.
- **World, cities & streaming (`nocturne_world`, `nocturne_procgen`, `nocturne_ai`, `nocturne_terrain`, `nocturne_foliage`)**:
  deterministic ECS `World` with validated JSON command bus, unified environment/weather controller,
  progressive three-ring `WorldStreamer`; universal `ArchitectureGrammar`, `CityBlueprint` and material graph;
  a 3 km × 3 km seven-district cyberpunk city with an internal drivable `RoadGraph` and playable `--play`
  driving showcase; multi-lane IDM `TrafficSim` with signals and obstacle yielding; multi-biome tiled terrain
  and GPU grass/impostor foliage.
- **Audio (`nocturne_audio`)**: real-time/offline mixer,
  procedural sound bank, FFT/analysis, FDN reverb, geometric occlusion/portal diffraction/room RT60 acoustics,
  adaptive music and an allocation-free WAV/neural `VehicleAudioBank` + `VehicleAudioPlayer` with Doppler
  pitch, RPM crossfade, cabin filtering, foley one-shots and procedural fallback.

## Crate architecture

| Package | Path | Kind | Responsibility |
|---|---|---|---|
| `nocturne_core` | `crates/nocturne_core` | engine | Shared math/data contracts, `Transform`/`Aabb`/`Obb`/`Ray`/`Heightfield`/`MeshData`/`TextureData`, fixed-step time, RNG, profiler. |
| `nocturne_physics` | `crates/nocturne_physics` | engine | Rapier-backed rigid bodies, colliders, joints, queries, character controller, active ragdoll chains and PD motors. |
| `nocturne_audio` | `crates/nocturne_audio` | engine | Mixer, synthesis, spatialisation, reverb, acoustics, WAV I/O/analysis and vehicle audio bank/player. |
| `nocturne_procgen` | `crates/nocturne_procgen` | engine | Noise, terrain erosion, mesh kit, procedural PBR textures/material graph, architecture grammar and city plans. |
| `nocturne_ai` | `crates/nocturne_ai` | engine | Nav grid/A*, tiled navigation, perception, behaviour trees, steering/ORCA, utility scoring and multi-lane traffic. |
| `nocturne_asset` | `crates/nocturne_asset` | engine | From-scratch glTF 2.0/GLB loader (skins/clips), PNG helpers, PBR pack loader, LOD/mesh helpers. |
| `nocturne_render` | `crates/nocturne_render` | engine | `wgpu` renderer: PBR/clearcoat/subsurface/sheen, SSR, probes, shadows, froxel fog, DDGI, TAA, skinning and headless readback. |
| `nocturne_fluid` | `crates/nocturne_fluid` | engine | CPU reference MLS-MPM liquid solver (experimental; see `docs/WAVE4.md`). |
| `nocturne_trace` | `crates/nocturne_trace` | engine | CPU BVH ray tracing and DDGI light-probe baking/relighting. |
| `nocturne_ui` | `crates/nocturne_ui` | engine | Immediate-mode 2D UI, SDF font atlas and widgets. |
| `nocturne_gameplay` | `crates/nocturne_gameplay` | engine | Feel primitives, spring/orbit cameras, probes and physical-presence helpers. |
| `nocturne_terrain` | `crates/nocturne_terrain` | engine | Data-driven tiled multi-biome terrain, baked erosion, quadtree-style LOD meshes and streaming. |
| `nocturne_platform` | `crates/nocturne_platform` | engine | Surface/input/window platform helpers. |
| `nocturne_app` | `crates/nocturne_app` | engine | App loop, fixed-step driver, capture and benchmark helpers. |
| `nocturne_foliage` | `crates/nocturne_foliage` | engine | Foliage blueprint, seeded scatter, grass and impostor metadata. |
| `nocturne_world` | `crates/nocturne_world` | engine | Deterministic ECS `World`, `AnimPlayer`, scene descriptions, JSON `CommandBus`, environment controller, `WorldStreamer`. |
| `nocturne_cloth` | `crates/nocturne_cloth` | engine | Hybrid XPBD + GPU NeDO cloth simulation. |
| `nocturne_vehicle` | `crates/nocturne_vehicle` | engine | Raycast suspension, Pacejka tires, drivetrain/assists, 9 vehicle archetypes, doors and chase/FPS cameras. |
| `nocturne_fracture` | `crates/nocturne_fracture` | engine | 3D Voronoi structural fracture, support graphs, topple and rubble. |
| `nocturne_rig` | `crates/nocturne_rig` | engine | Any-topology skeleton, Geodesic Voxel Binding, dual-quaternion math, deformation QA and rigged GLB export. |
| `nocturne_anim` | `crates/nocturne_anim` | engine | Clips/notifies, `AnimGraph`, motion matching, warping, FBIK/quadruped gait, spring chains and skill compiler. |
| `nocturne` | `crates/nocturne` | engine | Single public facade crate, `Game` trait, `prelude`, and `AnimWorldBridge`. |
| `nocturne_lab` | `tools/lab` | tool | Render/effects laboratory binary for captures, benches and diagnostics. |
| `nocturne_cli` | `tools/cli` | tool | Agent-first deterministic JSON CLI (`commands`, `probe-image`, `world-run`, `accept`). |
| `nocturne_samples` | `samples` | samples | Small runnable CPU/GPU samples proving the engine documentation. |

## Quickstart

Requirements: a current stable Rust toolchain and a Vulkan/Metal/DX12-capable GPU for the GPU samples and
captures. `assets/` is tracked with Git LFS; fetch it first on a fresh clone:

```sh
git lfs install
git lfs pull
nice -n 10 cargo test --release --workspace
```

Serialise GPU work on one machine with the repository GPU lock (the GPU tests use Mesa safely when run
serially); CPU-only work needs no lock:

```sh
flock target/gpu.lock nice -n 10 cargo test --release -p nocturne_render
```

Run the samples (captures default to `captures/samples/`, which is gitignored):

```sh
nice -n 10 cargo test --release -p nocturne_samples
nice -n 10 cargo run --release -p nocturne_samples --example audio_offline
nice -n 10 cargo run --release -p nocturne_samples --example physics_drop
nice -n 10 cargo run --release -p nocturne_samples --example nav_path
nice -n 10 cargo run --release -p nocturne_samples --example gen_level
flock target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example render_scene
flock target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example mini_game
```

Use the deterministic CLI to discover commands, probe a rendered PNG or run scripted world commands:

```sh
nice -n 10 cargo run --release -p nocturne_cli -- commands
nice -n 10 cargo run --release -p nocturne_cli -- probe-image captures/samples/render_scene.png --pixels 320,200
nice -n 10 cargo run --release -p nocturne_cli -- world-run --inline '[{"cmd":"spawn","name":"crate","pos":[0,0,0]},{"cmd":"step","ticks":60,"dt":0.016666668}]'
nice -n 10 cargo run --release -p nocturne_cli -- accept --skip-gpu
```

Launch the playable 3 km × 3 km cyberpunk driving showcase (desktop window, ~75 AI traffic cars, 24-hour
atmosphere, four weather states and live vehicle audio; use `--help` for controls):

```sh
flock target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example cyberpunk_city_3km -- --play
```

Optional photogrammetry and vehicle asset packs placed under `captures/city-3km/assets/` are loaded
automatically when present; otherwise the showcase falls back to procedural materials, a procedural hero
sedan, a procedural traffic fleet and synthetic audio, so the command works on a fresh clone. The default
output directory is `captures/city-3km/` (gitignored).

For a headless CI smoke test of the same session state machine without opening a window or GPU device:

```sh
nice -n 10 cargo run --release -p nocturne_procgen --example cyberpunk_city_3km -- --play-smoke-ticks 240
```

## Documentation

- [Engine Guide](docs/ENGINE_GUIDE.md) — how to build a game with each Nocturne subsystem and runnable examples.
- [Architecture](docs/ARCHITECTURE.md) — workspace conventions, determinism, layering and the engine contract.
- [Capability Matrix](docs/CAPABILITY_MATRIX.md) — honest status of every subsystem with executable proof paths.
- [Wave 7](docs/WAVE7.md) — delivered rendering, animation/rigging and procedural city milestones and measurements.
- [Third-Party Notices](THIRD_PARTY_NOTICES.md) — adapted MIT-licensed references and notices.
- [License](LICENSE) — MIT.

## License

Nocturne is released under the [MIT License](LICENSE). Copyright (c) 2026 Nocturne Contributors.
