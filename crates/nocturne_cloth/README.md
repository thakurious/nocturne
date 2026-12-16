# nocturne_cloth

Hybrid real-time cloth simulation engine for Nocturne, combining a fast
sub-stepped XPBD solver (`ClothBackend::XpbdFast`) with a fused/batched WGSL
implementation of NVIDIA NeDO's learned optimizer (`ClothBackend::NeDoHero`)
and a deterministic CPU reference backend (`ClothBackend::NeDoCpu`).

The pretrained `113,574`-parameter NeDO weights (`crates/nocturne_cloth/assets/nedo_weights_v1.bin`)
are embedded at compile time and are Apache-2.0 licensed from
[`zhojyu/nedo`](https://github.com/zhojyu/nedo); see the root
`THIRD_PARTY_NOTICES.md` for the full attribution.

## Architecture

- **`ClothWorld`** owns any number of `ClothHandle` garments, a shared
  `WindField`, a shared `BodyCollider` list (capsules, spheres and ground
  planes), optional per-garment collider overrides, and a per-garment
  `ClothBackend`. `ClothWorld::step(dt)` submits all `NeDoHero` garments as one
  packed GPU batch, then overlaps that GPU work with the CPU garments
  (`XpbdFast` / `NeDoCpu`) stepped in parallel through rayon, and finally
  performs a single end-of-frame readback.
- **`XpbdFast`** runs 20 frame-substeps × 2 XPBD constraint iterations by default
  with isometric dihedral bending (2 soft bending passes/frame), aerodynamic
  drag/lift from cached per-frame forces, per-material stretch compliance,
  exact SDF capsule/sphere/plane contacts with Coulomb friction, a final
  parallel edge strain-limiter pass and hard clearance projection.
- **`NeDoHero`** packs every active garment into one contiguous vertex/graph
  buffer and executes `predict` + `8 fused compute passes per iteration` +
  hard clearance + strain limiter + `finish` in **one command encoder submit
  per frame** (zero CPU readback between iterations). Seven of the eight
  per-iteration passes are fused tiled WGSL kernels:
  1. energy gradient (inertia, gravity, wind, Neo-Hookean stretch, dihedral
     bending, SDF contact + friction)
  2. per-garment gradient RMS reduction
  3. input encoder + `norm1`
  4. neighbor mean + projection + residual + `norm2`
  5. MLP `96→384 GELU→96` + residual + `output_norm`
  6. direction head
  7. per-garment pooled `scale_head` + log-scale update
  8. scale/update + history commit + position application
- **`NeDoCpu`** runs the exact same math single-threaded on CPU for deterministic
  headless tests and PyTorch parity CI (`< 1e-4` max abs diff against
  `crates/nocturne_cloth/assets/parity_ref.json`).

## Module layout

| Module | Purpose |
|---|---|
| `crates/nocturne_cloth/src/lib.rs` | Crate re-exports and version. |
| `crates/nocturne_cloth/src/world.rs` | `ClothWorld`, handles, backends and parallel frame step. |
| `crates/nocturne_cloth/src/model.rs` | Exact NeDO energy gradient, dihedral/stretching gradients, metrics. |
| `crates/nocturne_cloth/src/xpbd.rs` | Fast sub-stepped XPBD solver with bending and SDF contacts. |
| `crates/nocturne_cloth/src/nedo.rs` | Deterministic CPU NeDO solver. |
| `crates/nocturne_cloth/src/gpu_nedo.rs` | Fused/batched GPU batch manager, buffers and parity fixture. |
| `crates/nocturne_cloth/src/weights.rs` | Embedded NeDO weight loader and exact CPU forward. |
| `crates/nocturne_cloth/src/material.rs` | `ClothMaterial` parameters and presets. |
| `crates/nocturne_cloth/src/wind.rs` | Shared time-varying `WindField`. |
| `crates/nocturne_cloth/src/body.rs` | Analytic SDF `BodyCollider` and clearance projection. |
| `crates/nocturne_cloth/src/mesh.rs` | Grid/skirt builders and double-sided render-mesh packing. |
| `crates/nocturne_cloth/src/archetypes.rs` | Four showcase/test garment rigs (cape, banner, flag, tunic). |
| `crates/nocturne_cloth/src/shaders/nedo_energy.wgsl` | Fused energy/predict/clearance/strain/finish passes. |
| `crates/nocturne_cloth/src/shaders/nedo_nn_reduce.wgsl` | Gradient reduction, pool/scale head, update. |
| `crates/nocturne_cloth/src/shaders/nedo_nn_block.wgsl` | Encoder/norm1, neighbor projection/norm2, direction head. |
| `crates/nocturne_cloth/src/shaders/nedo_nn_mlp.wgsl` | Fused 96→384 GELU→96 MLP + output norm. |
| `crates/nocturne_cloth/assets/nedo_weights_v1.bin` | Embedded 113,574-parameter NeDO weights (Apache-2.0). |
| `crates/nocturne_cloth/assets/parity_ref.json` | PyTorch golden parity fixture. |
| `crates/nocturne_cloth/examples/cloth_showcase.rs` | Benchmarks, captures and preview video showcase. |
| `crates/nocturne_cloth/tests/parity.rs` | CPU + fused WGSL PyTorch parity tests. |
| `crates/nocturne_cloth/tests/stability.rs` | 180-frame stability, fold-angle and batching tests. |

## Entry points

| Entry point | Description |
|---|---|
| `ClothWorld` | Owns garments, wind, colliders and backend dispatch. |
| `new` | Create a CPU-only world with a `WindField`. |
| `with_gpu` | Create a world with a `wgpu::Device`/`Queue` for `NeDoHero`. |
| `attach_gpu` | Attach or replace the GPU device/queue later. |
| `add_cloth` | Add a garment from a `ClothDesc`, returning a `ClothHandle`. |
| `add_garment` | Convenience add from raw rest/faces/pinned/material/backend. |
| `add_mesh` | Convenience add from a `ClothMesh`. |
| `remove_cloth` | Remove a garment by handle. |
| `set_colliders` | Replace the shared `BodyCollider` list. |
| `set_garment_colliders` | Set or clear a per-garment collider override. |
| `set_pin_targets` | Update a garment's pinned-vertex world targets. |
| `set_backend` | Switch a garment backend (resets its solver state). |
| `step` | Advance the whole world by `dt` seconds. |
| `positions` | Borrow current garment vertex positions. |
| `velocity` | Borrow current garment vertex velocities. |
| `model` | Borrow a garment's `ClothModel`. |
| `backend` | Return a garment's active `ClothBackend`. |
| `config_mut` | Mutate a garment's `ClothConfig` (marks GPU batch dirty). |
| `batch_stats` | Return the last `BatchStepStats` for the GPU batch. |
| `build_grid_cloth` | Build a rectangular XY grid cloth mesh. |
| `build_cylinder_skirt` | Build a closed conical/cylindrical skirt mesh. |
| `pack_double_sided_mesh` | Pack front+flipped back layers for `Renderer::update_mesh`. |
| `update_double_sided_mesh` | Refresh positions/normals of a packed double-sided mesh. |
| `compute_smooth_normals` | Recompute area-weighted vertex normals. |
| `measure_cloth` | Measure edge stretch and dihedral fold-angle metrics. |
| `project_clearance` | Hard SDF clearance projection against colliders. |
| `compute_gradient` | Exact CPU NeDO incremental potential gradient. |
| `stretching_grad` | Exact Neo-Hookean triangle stretch gradient. |
| `bending_grad` | Exact dihedral hinge bending gradient. |
| `dihedral_angle_grad` | Dihedral angle and its gradient (reference). |
| `dihedral_angle_grad_fast` | Optimized dihedral angle/gradient pair used by XPBD. |
| `build` | Construct one of the four `ArchetypeGarment` rigs. |
| `control_at` | Sample animated pin targets and body colliders at time `t`. |
| `add_to_world` | Add an archetype rig to a `ClothWorld` with backend-specific config. |
| `apply_control` | Apply an archetype's controls to a world at time `t`. |
| `config_for` | Per-backend default `ClothConfig` for an archetype. |
| `new_batch` | Build a fused/batched `NeDoHeroGpu` solver for garments. |
| `new_optimizer_fixture` | Build a single-segment optimizer fixture for parity. |
| `begin_frame` | Upload controls and submit the fused frame in one command buffer. |
| `end_frame` | Wait once and read back all garment positions/velocities. |
| `step_frame` | `begin_frame` + `end_frame` convenience. |
| `optimizer_forward` | Run one raw WGSL optimizer forward for PyTorch parity. |
| `embedded` | Load the compile-time embedded NeDO weights. |
| `load` | Load NeDO weights from a file path. |
| `from_bytes` | Parse NeDO weights from NEDO bytes. |
| `forward` | Exact CPU LearnedOptimizer forward. |
| `forward_fast` | Channel-major CPU LearnedOptimizer forward. |
| `forward_owned` | Return `(update, next_history)` like PyTorch forward. |
| `silk` | `ClothMaterial::Silk` preset constructor. |
| `linen` | `ClothMaterial::Linen` preset constructor. |
| `wool` | `ClothMaterial::Wool` preset constructor. |
| `heavy_cloak` | `ClothMaterial::HeavyCloak` preset constructor. |
| `banner_canvas` | `ClothMaterial::BannerCanvas` preset constructor. |
| `flag_ripstop` | `ClothMaterial::FlagRipstop` preset constructor. |
| `capsule` | Construct a capsule `BodyCollider`. |
| `sphere` | Construct a sphere `BodyCollider`. |
| `ground_plane` | Construct a ground-plane `BodyCollider`. |
| `contact_info` | Signed distance, normal and body displacement at a point. |
| `sdf_and_normal` | Signed distance and outward normal at a point. |

## Types and functions

| Type / function | Description |
|---|---|
| `ClothWorld` | Multi-garment cloth world with shared wind/colliders. |
| `ClothHandle` | Handle into a `ClothWorld`. |
| `ClothDesc` | Garment creation description (mesh, material, backend, config). |
| `ClothBackend` | `XpbdFast`, `NeDoHero`, or `NeDoCpu`. |
| `ClothConfig` | Substep/iteration/compliance/clearance/strain-limiter config. |
| `ClothMaterial` | Density, stretch/bend stiffness, drag, lift, friction + presets. |
| `SILK` | Light silk preset constant. |
| `LINEN` | Linen preset constant. |
| `WOOL` | Wool/tunic preset constant. |
| `HEAVY_CLOAK` | Heavy hero-cloak preset constant. |
| `BANNER_CANVAS` | Embroidered banner canvas preset constant. |
| `FLAG_RIPSTOP` | Ripstop flag preset constant. |
| `Silk` | PascalCase alias for `SILK`. |
| `Linen` | PascalCase alias for `LINEN`. |
| `Wool` | PascalCase alias for `WOOL`. |
| `HeavyCloak` | PascalCase alias for `HEAVY_CLOAK`. |
| `BannerCanvas` | PascalCase alias for `BANNER_CANVAS`. |
| `FlagRipstop` | PascalCase alias for `FLAG_RIPSTOP`. |
| `WindField` | Time/space-varying wind with `new`, `steady`, `sample`. |
| `BodyCollider` | `Capsule`, `Sphere`, `GroundPlane` analytic collider enum. |
| `ClothMesh` | Rest positions, faces, pinning, UVs, colors and dimensions. |
| `ClothModel` | Precomputed cloth topology, CSR tables and rest quantities. |
| `Control` | Pin targets + colliders at one frame boundary. |
| `InitMode` | NeDO inertial target initialization mode. |
| `PhysicsParams` | Gravity, damping, contact stiffness/friction, air density. |
| `ClothMetrics` | Edge stretch and dihedral fold-angle metrics. |
| `XpbdSolver` | Per-garment `XpbdFast` sub-stepped solver. |
| `NeDoSolver` | Per-garment deterministic CPU NeDO solver. |
| `NeDoHeroGpu` | Fused/batched multi-garment WGSL NeDO solver. |
| `BatchStepStats` | GPU submits/passes/iterations/readbacks telemetry. |
| `GpuGarmentInit` | Per-garment initializer for `NeDoHeroGpu::new_batch`. |
| `GpuFrameGarment` | Per-garment per-frame controls for `begin_frame`. |
| `GarmentFrameOut` | Per-garment GPU step output (positions/velocities). |
| `OptimizerFrameOut` | Raw optimizer forward output for parity. |
| `NeDoWeights` | Loaded/embedded NeDO weight tensors and flat buffer. |
| `History` | Optimizer gradient/update/log-scale history. |
| `MeshGraph` | CSR neighbor graph for the 1-ring mesh stencil. |
| `OptScratch` | Reusable scratch buffers for CPU NeDO forward. |
| `ArchetypeGarment` | One of the four showcase cloth archetype rigs. |
| `GarmentKind` | `Cape`, `Banner`, `Flag`, or `Tunic`. |

## Quick start

```rust
use glam::Vec3;
use nocturne_cloth::archetypes::{ArchetypeGarment, GarmentKind};
use nocturne_cloth::world::{ClothBackend, ClothWorld};
use nocturne_cloth::wind::WindField;

let wind = WindField::new(Vec3::new(-2.5, 0.12, -2.0), 0.45, 1.25, 1.0, 0.3);
let mut world = ClothWorld::new(wind);
let rig = ArchetypeGarment::build(GarmentKind::Banner)?;
let handle = rig.add_to_world(&mut world, ClothBackend::XpbdFast)?;
rig.apply_control(&mut world, handle, 1.0 / 60.0)?;
world.step(1.0 / 60.0)?;
assert!(world.positions(handle).is_some());
```

For `ClothBackend::NeDoHero`, create the world with
`ClothWorld::with_gpu(wind, &gpu.device, &gpu.queue)` (or call
`attach_gpu`). All `NeDoHero` garments then share one packed GPU batch per
frame; `ClothWorld::step` still submits exactly once and reads back once after
all iterations.

## Verification

```bash
cargo test --release -p nocturne_cloth
cargo run --release -p nocturne_cloth --example cloth_showcase -- bench
cargo run --release -p nocturne_cloth --example cloth_showcase -- captures
```

- PyTorch parity: `NeDoCpu` and fused WGSL `NeDoHero` both match
  `crates/nocturne_cloth/assets/parity_ref.json` within `1e-4` (observed max abs diff ~`1e-8`
  update / ~`9e-6` log scale).
- 180-frame stability across all four archetypes: no NaNs, no body
  penetration (`0.000 mm`), worst edge stretch inside `[0.88, 1.12]` on both
  `XpbdFast` and `NeDoHero`, and `XpbdFast` fold angles visibly above the
  W6-1a raw XPBD baseline.
- Batched GPU batch telemetry: `submits = 1`, `passes_per_iteration = 8`,
  `readbacks_between_iterations = 0`, `readbacks = 1` per frame.

## Showcase results (1920×1200 High, DRS off, 3 s benchmarks)

Captures and preview video are written to `/data/nocturne-scratch/w6-1d/`
(override with `NOCTURNE_CLOTH_OUT`):

- `hybrid_overview.png`, `hybrid_cape_tunic.png`, `xpbd_fast_overview.png`
  (1280×800 High) and `cloth_hybrid_demo.mp4` (960×600, 90 frames @ 30 fps,
  H.264 `yuv420p`).
- Hybrid mode (cape + tunic batched `NeDoHero`, banner + flag `XpbdFast`):
  ~22 ms/frame simulation, ~29 FPS full 1920×1200 frame.
- All-`XpbdFast` mode: ~2.3 ms/frame simulation, ~69 FPS full frame
  (≥ 60 FPS target; sim ≤ 3.0 ms target).
- All-`NeDoHero` fused/batched mode: ~34 ms/frame simulation for all four
  garments vs W6-1a's 66.1 ms/frame (≈ 1.96× speedup).

## License

Original Nocturne engine code is MIT. Embedded NeDO weights and adapted
learned-optimizer architecture from `zhojyu/nedo` are Apache-2.0; see
`THIRD_PARTY_NOTICES.md`.
