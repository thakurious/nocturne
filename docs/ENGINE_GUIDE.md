# Nocturne engine guide: how to build a game with Nocturne

Workspace root: `R = /data/nocturne`.
Nocturne is the `nocturne_*` engine crates; Kestrel Range (`kestrel*`) is the first game built on it. Every API name below
exists in the source; every executable example is copied from `samples/`, where it compiles and runs.
Run every cargo command from `R`, always with `--release` and `nice -n 10`; wrap GPU commands in the GPU lock
(see `AGENTS.md`). Engine-wide conventions are right-handed, +Y up, -Z forward, metres, seconds, kilograms, radians,
column vectors (`glam`), fixed 60 Hz simulation, deterministic `nocturne_core::Rng`. Water, fluid and the rifle's newer
part animation are in progress (`docs/WAVE4.md`) and are not documented here.

---

## nocturne_core

### What it does

Shared data contract for all engine and game crates: transforms, axis-aligned and oriented boxes, rays, regular-grid
heightfields, CPU meshes and textures, deterministic PCG32 random numbers, fixed-step time accumulation and a cheap
CPU profiler. Everything is plain data plus small pure helpers.

### What it does not do

No GPU, audio, OS or file IO; no ECS/scene graph; no serialization traits; no physics, AI, rendering or game rules.
It defines the types those crates exchange and the units/axes every other crate follows.

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `Transform` | `pub struct Transform { pub pos: Vec3, pub rot: Quat, pub scale: Vec3 }` | Object or spawn pose; `matrix()` builds T*R*S, `lerp()` interpolates between sim ticks. |
| `Aabb` | `pub struct Aabb { pub min: Vec3, pub max: Vec3 }` | Bounds for culling, broadphase, mesh measurement and model bounds. |
| `Obb` | `pub struct Obb { pub center: Vec3, pub half: Vec3, pub rot: Quat }` | Static colliders, nav obstacles and audio occlusion boxes. |
| `Ray` | `pub struct Ray { pub origin: Vec3, pub dir: Vec3 }` | World-space ray; `Ray::new(origin, dir)` normalises the direction. |
| `Heightfield` | `pub struct Heightfield { pub nx: usize, pub nz: usize, pub cell: f32, pub origin: Vec3, pub heights: Vec<f32> }` | Shared terrain grid for physics, navigation, procgen and rendering. |
| `Heightfield::height_at` | `pub fn height_at(&self, x: f32, z: f32) -> f32` | Bilinear ground height at world XZ (clamped to the edge). |
| `MeshData` | `pub struct MeshData { pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>, pub tangents: Vec<[f32; 4]>, pub uvs: Vec<[f32; 2]>, pub colors: Vec<[f32; 4]>, pub indices: Vec<u32> }` | CPU mesh uploaded to the renderer; CCW triangles, per-vertex attributes. |
| `TextureData` | `pub struct TextureData { pub width: u32, pub height: u32, pub kind: TextureKind, pub pixels: Vec<u8> }` | RGBA8 albedo (sRGB), normal (linear +Y) or ORM (linear, channels AO/roughness/metallic/height). |
| `Rng` | `pub struct Rng` | Deterministic PCG32 stream (`new(seed)`, `f32`, `range`, `fork`, `unit_sphere`); same seed gives same result. |
| `SurfaceKind` | `pub enum SurfaceKind` | Material class driving friction/restitution defaults, footsteps, impacts and decals. |
| `FixedStep` | `pub struct FixedStep` | Feed real frame deltas, get fixed 60 Hz tick count and render interpolation alpha. |
| `SIM_DT` | `pub const SIM_DT: f32 = 1.0 / SIM_HZ` | Timestep for every fixed simulation tick (60 Hz). |

### Minimal working example

```rust
    let n = 65usize;
    let hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-32.0, 0.0, -32.0));
    // Wall spans x = -6..6, z = -1..1, from the ground to y = 3.
    let wall = Obb::axis_aligned(Vec3::new(0.0, 1.5, 0.0), Vec3::new(6.0, 1.5, 1.0));
    let params = NavParams { cell_size: 0.5, ..NavParams::default() };
    let nav = NavGrid::build(&hf, &[wall], &params);
```
Source: samples/src/nav_path.rs

### Units and conventions

- Right-handed, +Y up, -Z forward, +X right; metres, seconds, kilograms, radians. `Transform::matrix()` is `T * R * S`.
- `Heightfield` sample `(ix, iz)` sits at world `(origin.x + ix*cell, origin.y + h, origin.z + iz*cell)`;
  `heights[iz * nx + ix]` (z rows). `height_at` is bilinear and clamped outside the grid.
- `MeshData` is indexed triangles with counter-clockwise front faces. `tangents.w` is the bitangent sign
  (`bitangent = cross(normal, tangent.xyz) * tangent.w`, glTF style, image-UP). Vertex colour alpha multiplies AO and is
  the wind weight for `WIND` instances.
- `TextureData`: albedo is sRGB (`TextureKind::Srgb`); normal and ORM are linear; ORM channels are r = AO,
  g = roughness, b = metallic, a = height (0.5 = mean surface).
- `Rng` is deterministic per seed; never use wall-clock time or `HashMap` iteration order for simulation randomness.

### Costs

- `FixedStep` holds time in integer nanoseconds: 60 Hz step, 100 ms delta clamp, at most 6 catch-up ticks per frame
  (`crates/nocturne_core/src/time.rs`).
- Profiler history is 240 frames × at most 64 named scopes per thread (`crates/nocturne_core/src/profiler.rs`).
- Tests: 14 passed in about 0.1 s (`nice -n 10 cargo test --release -p nocturne_core`).

### Mistakes that fail silently

- Building `MeshData` by hand without filling all attribute arrays: the renderer expects equal-length arrays; call
  `MeshData::fill_missing()` or `is_consistent()` (`crates/nocturne_core/src/mesh.rs`).
- Using the wrong `TextureKind`: albedo uploaded as `Linear` looks too dark, data maps uploaded as `Srgb` are decoded
  wrongly (`crates/nocturne_core/src/mesh.rs`).
- Forgetting that heightfield rows are indexed `[iz * nx + ix]` produces transposed terrain (`crates/nocturne_core/src/geom.rs`).
- Reading wall-clock time or iterating a `HashMap` in deterministic code breaks same-seed reproducibility
  (`crates/nocturne_core/src/rng.rs`, `docs/ARCHITECTURE.md` section 3).

---

## nocturne_render

### What it does

The wgpu renderer: takes a borrowed `RenderFrame` description (camera, environment, mesh instances, lights,
particles, decals, debug lines, UI draw list) and draws it through a fixed ordered pass list (shadows, prepass, GTAO,
clusters, forward PBR, sky/clouds, TAA, decals/particles, post, UI). Provides headless offscreen rendering to RGBA8
and readback (`render_to_rgba8`), GPU timing stats, quality presets and material texture compression/caching.

### What it does not do

It does not own the window, surface or swapchain (the game creates them and passes a `wgpu::TextureView` to
`render`). It does not author meshes, materials, particles, decals, HUD or game logic: callers supply `MeshData`,
`TextureData`, `MaterialDesc`, `RenderFrame` slices and `UiDrawList`. It does not render water details here (that
pass is in progress, `docs/WAVE4.md`).

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `create_device` | `pub fn create_device(compatible_surface: Option<&wgpu::Surface>) -> Result<Gpu, String>` | Headless device (pass `None`) or surface-compatible device creation. |
| `create_device_with` | `pub fn create_device_with(instance: wgpu::Instance, compatible_surface: Option<&wgpu::Surface>) -> Result<Gpu, String>` | Windowed path after `create_instance()` and surface creation. |
| `Renderer::new` | `pub fn new(gpu: &Gpu, output_format: wgpu::TextureFormat, width: u32, height: u32, settings: RenderSettings) -> Self` | Create the renderer for an output format and size. |
| `Renderer::upload_mesh` | `pub fn upload_mesh(&mut self, mesh: &MeshData) -> MeshId` | Upload a CPU mesh (`upload_mesh_lods` accepts up to 4 LODs). |
| `Renderer::create_material` | `pub fn create_material(&mut self, desc: &MaterialDesc) -> MaterialId` | Create a material from albedo/normal/ORM textures and factors. |
| `Renderer::render_to_rgba8` | `pub fn render_to_rgba8(&mut self, frame: &RenderFrame) -> Vec<u8>` | Headless offscreen render + readback (sRGB RGBA8 bytes at output size). |
| `Renderer::render_to_rgba8_with_stats` | `pub fn render_to_rgba8_with_stats(&mut self, frame: &RenderFrame) -> (Vec<u8>, FrameStats)` | Same with per-frame CPU/GPU/triangle/draw statistics. |
| `Renderer::render` | `pub fn render(&mut self, frame: &RenderFrame, target: &wgpu::TextureView) -> FrameStats` | Present into a caller-provided target view (windowed play). |
| `RenderSettings` | `pub struct RenderSettings` | Quality knobs: render scale, shadows, GTAO, TAA, bloom, fog, SSR, LOD bias, material knobs, post, DRS. |
| `RenderSettings::preset` | `pub fn preset(p: QualityPreset) -> Self` | Start from `Low`, `Medium`, `High` or `Ultra` defaults. |
| `Camera` | `pub struct Camera` | View pose and lens; `Camera::look_at(eye, target, fov_y)` and `Camera::new(pos, rot, fov_y)`. |
| `MaterialDesc::standard` | `pub fn standard(albedo: &'a nocturne_core::TextureData, normal: &'a nocturne_core::TextureData, orm: &'a nocturne_core::TextureData) -> Self` | Standard opaque PBR material descriptor from three textures. |
| `DynamicMeshPool` | `pub struct DynamicMeshPool` | Per-bucket mesh slot pool for streaming tiles/chunks: reuse in place, recycle, release, no leaked GPU slots. |
| `DynamicMeshPool::acquire_or_update` | `pub fn acquire_or_update(&mut self, renderer: &mut Renderer, bucket: usize, existing: Option<(MeshId, usize)>, mesh: &MeshData) -> Result<MeshId, String>` | Update a same-bucket slot in place, take a free slot from the bucket, or upload a new mesh once. |
| `DynamicMeshPool::release` | `pub fn release(&mut self, bucket: usize, id: MeshId)` | Return an evicted slot to its bucket's free-list. |
| `DynamicMeshPool::stats` | `pub fn stats(&self) -> DynamicMeshPoolStats` | Read allocated, reused and released counters and currently free slots. |
| `GrassField` | `pub struct GrassField` | Camera-centred toroidal Bézier grass window: `radius_m`, `grid_n`, render-space `center_xz` and optional `Arc<GrassPatchData>`. |
| `GrassPatchData` | `pub struct GrassPatchData` | CPU-owned grass data map (`height_density`, `color_wind`, `tip_color`, `revision`) uploaded only when `revision` changes. |
| `Renderer::bake_impostor` | `pub fn bake_impostor(&mut self, parts: &[ImpostorBakePart], desc: &ImpostorDesc) -> Result<ImpostorId, String>` | Bake a `grid x grid` hemisphere octahedral atlas (albedo+alpha and normal+AO) from uploaded mesh/material parts. |
| `ImpostorDesc` | `pub struct ImpostorDesc` | Bake parameters: `grid` (`3..=13`), `tile_size` (`32..=512`), `yaw_rad` and `alpha_cutoff`. |
| `ImpostorBakePart` | `pub struct ImpostorBakePart` | One mesh + material + object-space `local` transform contributing to an impostor bake. |
| `ImpostorMeta` | `pub struct ImpostorMeta` | Baked atlas metadata: object-space centre/radius, grid, tile size, yaw, alpha cutoff and VRAM bytes. |
| `ImpostorInstance` | `pub struct ImpostorInstance` | Runtime billboard instance (`impostor`, `position`, `prev_position`, `scale`, `yaw`, `tint`, `fade`); `new`, `with_fade_in`, `with_fade_out`. |
| `ImpostorId` | `pub struct ImpostorId` | Handle to a baked impostor atlas returned by `Renderer::bake_impostor`. |

### Minimal working example

```rust
    let gpu = create_device(None).map_err(|e| format!("GPU device: {e}"))?;
    let (width, height) = (640u32, 400u32);
    let mut renderer = Renderer::new(
        &gpu,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        width,
        height,
        RenderSettings::preset(QualityPreset::High),
    );

    // One mesh (a 1 m bevel box centred on the origin) reused for the floor and the three objects.
    let mesh: MeshData = nocturne_procgen::meshkit::bevel_box(Vec3::splat(0.5), 0.04, 2);
    if !mesh.is_consistent() {
        return Err("bevel_box mesh is not consistent".into());
    }
    let mesh_id = renderer.upload_mesh(&mesh);

    let albedo = TextureData::solid(16, 16, TextureKind::Srgb, [190, 168, 132, 255]);
    let normal = TextureData::solid(16, 16, TextureKind::Linear, [128, 128, 255, 255]);
    // ORM: r = AO, g = roughness, b = metallic, a = height (0.5 = mean surface).
    let orm = TextureData::solid(16, 16, TextureKind::Linear, [255, 170, 20, 128]);
    let material_id = renderer.create_material(&MaterialDesc::standard(&albedo, &normal, &orm));
```
Source: samples/src/render_scene.rs

```rust
    let camera = Camera::look_at(Vec3::new(0.0, 2.1, 5.2), Vec3::new(0.0, 0.55, 0.0), 55f32.to_radians());
    let env = Environment::at_time(17.5);
    let lights = [Light::point(Vec3::new(-2.0, 3.0, 2.5), [1.0, 0.85, 0.7], 4.0, 8.0)];
    let ui = UiDrawList::default();

    let mut pixels = Vec::new();
    let mut last_stats = FrameStats::default();
    let frames = 4u32;
    for i in 0..frames {
        let frame = RenderFrame {
            camera,
            time: i as f32 / 60.0,
            dt: 1.0 / 60.0,
            env,
            instances: &instances,
            lights: &lights,
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        let (px, stats) = renderer.render_to_rgba8_with_stats(&frame);
        pixels = px;
        last_stats = stats;
    }
```
Source: samples/src/render_scene.rs

### Units and conventions

- Reverse-Z infinite projection: near = 0.05 m, depth 1 = near, depth 0 = infinity/sky, `Depth32Float`, compare
  `Greater`. Scene colour is linear HDR `Rgba16Float`; only the post pass writes the display format and applies sRGB.
- Light units (docs/WAVE3.md section 3, crates/nocturne_render/README.md section 1): illuminance in kilolux, luminance in
  kilonits, `Light::intensity` in kilocandela, `EntityView::emissive` in kilonits. `Environment::at_time(hours)` gives
  the analytic day cycle; override fields after building it. Exposure scale is `2^exposure_bias`.
- Material texture rules: albedo sRGB, normal linear +Y with mips renormalised, ORM linear with r=AO, g=roughness,
  b=metallic, a=height. `MaterialDesc.roughness/metallic` multiply ORM g/b; factor-only materials use a flat layer.
- `MeshInstance` flags: `CAST_SHADOW`, `VIEWMODEL` (own FOV and compressed depth), `NO_CULL_FRUSTUM`, `WIND`
  (vertex alpha sway), `UNLIT`. `prev_transform` is last frame's transform for velocity; pass `transform` again if unknown.
- Triplanar is world-space (slides on moving objects); POM does not write displaced depth; LOD error uses output
  resolution height; `reset_history()` on camera cuts.

### Costs

- culling 20,000 instances (16 meshes): about 1 ms cull+sort+upload on this machine (`crates/nocturne_render/README.md`
  section 8; GPU test `cull_sort_upload_20k_instances_cpu_time`).
- Texture compression: 31 materials at 1024 px cold encode 6.7 s on 3 threads, warm cache 0.11 s; VRAM 167.8 MB
  compressed vs 671 MB plain at 1024, 41.9 MB at 512 (`docs/guide-notes/wave2-perf-materials.md` sections 0 and 3).
- Particles/decals: ~1 ns per soft-layer pixel; one explosion at 8 m 0.3 to 0.8 ms, firefight ~0.2 ms; stress of 40
  simultaneous explosions 1.6 to 2.5 ms, over the 0.7 ms transparent budget
  (`crates/nocturne_render/README.md` last section, `docs/guide-notes/wave3-effects-hud.md`).
- Measured by `render_scene` (640x400 High, headless): 4 instances, 9 draw calls, 6000 triangles, 0.555 ms CPU,
  3.706 ms GPU on the Intel integrated adapter (`samples/src/render_scene.rs` output).
- `nocturne_render` tests: 91 unit + 7 foliage + 5 headless + 31 water integration tests pass, 1 doc-test ignored, about 20 s under the GPU lock (measured).

### Mistakes that fail silently

- Running two GPU programs at once: Mesa can SIGSEGV or corrupt timings; always use the GPU lock
  (`crates/nocturne_render/README.md` section 10, `docs/WAVE4.md` section 2).
- Wrong winding/tangent conventions: faces are culled or normal maps shade inverted; keep CCW and
  `bitangent = cross(normal, tangent.xyz) * tangent.w` (`crates/nocturne_render/README.md` section 1).
- Albedo must be `TextureKind::Srgb` while normal/ORM must be `Linear`; mixing them silently changes brightness/normals
  (`crates/nocturne_core/src/mesh.rs`, `crates/nocturne_render/README.md` section 1).
- Not calling `Renderer::reset_history()` after a camera cut leaves TAA/velocity ghosts
  (`crates/nocturne_render/README.md`, `docs/guide-notes/wave3-shell.md`).
- Forgetting `Renderer::set_ui_font_atlas` leaves HUD text as blank glyphs; source docs say it must be called once at
  startup (`docs/WAVE3.md` section 8, `/data/kestrel-range/crates/kestrel_present/src/lib.rs`).
- GPU timings are 2 to 4 frames latent unless `set_sync_timings(true)` (`crates/nocturne_render/README.md` section 10).
- `Renderer::new` panics on shader compile failure and wgpu validation errors panic via the uncaptured-error handler
  unless `NOCTURNE_WGPU_LENIENT=1` (`crates/nocturne_render/README.md` section 1).

---

## nocturne_physics

### What it does

Pure-CPU 3D rigid-body physics: dynamic boxes, spheres and capsules; static OBBs and heightfield terrain; persistent
contact manifolds; soft-step solver with warm starting; broadphase dynamic AABB tree; sleeping islands; ray, sphere-cast,
capsule-cast and overlap queries; contact events; and a kinematic capsule `CharacterController` with sliding,
autostep, ground snapping and body pushing.

### What it does not do

No joints, vehicles, soft bodies, cloth or fracture; no convex hulls or general triangle-mesh colliders; no
multi-threading; the character controller is not a rigid body and cannot be pushed by bodies. It does not know about
rendering, audio or game rules; contact events only report geometry/surface/impulse data.

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `PhysicsWorld::new` | `pub fn new(gravity: Vec3) -> Self` | Create an empty world, normally with `Vec3::new(0.0, -9.81, 0.0)`. |
| `PhysicsWorld::add_static` | `pub fn add_static(&mut self, obb: Obb, surface: SurfaceKind, user: u64) -> StaticHandle` | Add fixed box colliders (floors, walls, static props). |
| `PhysicsWorld::set_heightfield` | `pub fn set_heightfield(&mut self, hf: Heightfield, surface: SurfaceKind)` | Install terrain collision from a `Heightfield`. |
| `PhysicsWorld::add_body` | `pub fn add_body(&mut self, mut desc: BodyDesc) -> BodyHandle` | Spawn a dynamic rigid body; keep the generational handle. |
| `PhysicsWorld::step` | `pub fn step(&mut self, dt: f32)` | Advance one fixed tick with `nocturne_core::SIM_DT`. |
| `PhysicsWorld::body` | `pub fn body(&self, h: BodyHandle) -> Option<&Body>` | Read pose/velocity/mass/sleep state; `body_mut` exists for writes. |
| `PhysicsWorld::apply_impulse` | `pub fn apply_impulse(&mut self, h: BodyHandle, impulse: Vec3, world_point: Option<Vec3>)` | Push/hit a body; wakes it and applies torque when a world point is given. |
| `PhysicsWorld::raycast` | `pub fn raycast(&self, ray: Ray, max_t: f32, filter: QueryFilter) -> Option<RayHit>` | Hitscan, line-of-sight, ground probes; filter controls statics/bodies and exclusions. |
| `BodyDesc` | `pub struct BodyDesc` | Body setup: shape, pose, velocities, density/mass, friction, restitution, surface, user, CCD, layers, fixed. |
| `BodyDesc::with_surface` | `pub fn with_surface(mut self, s: SurfaceKind) -> Self` | Copy friction/restitution defaults from a `SurfaceKind`. |
| `Shape` | `pub enum Shape` | Collision primitive: `Box { half: Vec3 }`, `Sphere { radius: f32 }`, `Capsule { radius: f32, half_height: f32 }`. |
| `CharacterController::move_and_slide` | `pub fn move_and_slide(&self, world: &mut PhysicsWorld, state: &mut CharacterState, desired_delta: Vec3, dt: f32)` | Move a kinematic player capsule with collision response and ground state. |

### Minimal working example

```rust
pub fn run() -> Result<PhysicsDropResult, String> {
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    // Top surface at y = 0 so a box with half-extent 0.25 rests with its centre at y = 0.25.
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0)),
        SurfaceKind::Concrete,
        0,
    );

    let mut handles = Vec::new();
    for row in 0..4 {
        for col in 0..5 {
            let i = row * 5 + col;
            let x = (col as f32 - 2.0) * 0.8;
            let z = (row as f32 - 1.5) * 0.8;
            let y = 0.5 + 0.15 * i as f32;
            let desc = BodyDesc::new(Shape::Box { half: Vec3::splat(0.25) }, Vec3::new(x, y, z))
                .with_surface(SurfaceKind::Wood);
            handles.push(world.add_body(desc));
        }
    }

    let ticks = 300u32;
    for _ in 0..ticks {
        world.step(SIM_DT);
    }

    let mut heights = Vec::with_capacity(handles.len());
    for h in &handles {
        let b = world.body(*h).ok_or_else(|| format!("body {h:?} disappeared"))?;
        if !b.pos.is_finite() {
            return Err(format!("non-finite position on body {h:?}: {:?}", b.pos));
        }
        heights.push(b.pos.y);
    }
    let stats = world.stats();
    Ok(PhysicsDropResult { heights, ticks, bodies: stats.bodies as u32, awake: stats.awake as u32 })
}
```
Source: samples/src/physics_drop.rs

### Units and conventions

- +Y up, metres, kilograms, seconds, right-handed. Gravity is normally `(0, -9.81, 0)`; the game may scale gravity
  for the player capsule only (`docs/ARCHITECTURE.md` section 3).
- `Shape::Box { half }` uses half-extents. `Shape::Capsule { radius, half_height }` has a local-Y axis and
  `half_height` is the half-length of the internal segment between hemisphere centres (total height =
  `2 * (half_height + radius)`).
- `BodyDesc::density` is kg/m³ used unless `mass: Some(kg)` overrides it. `fixed: true` gives infinite mass and
  zero velocity (moved via `body_mut`); `can_sleep` controls island sleeping.
- Friction/restitution come from `SurfaceKind::physical()` unless overridden; default collision layer is
  `LAYER_DEFAULT` (bit 0), mask `u32::MAX`. `ContactEventConfig` thresholds notable collisions (defaults
  `min_begin_speed` 0.4, `min_impact_speed` 1.5, `cooldown_s` 0.12, `max_queued` 512) in `crates/nocturne_physics/src/world.rs`.
- Bodies store `prev_pos`/`prev_rot` for render interpolation. `QueryFilter::{all, statics_only, bodies_only, excluding}`.

### Costs

- `nice -n 10 cargo run --release -p nocturne_physics --example physics_bench` measured on this machine:
  300-body pile active phase avg 0.6137 ms (p50 0.6517, p95 0.9825, worst 1.1768 ms); resting phase avg 0.0005 ms;
  all 839 steps avg 0.2993 ms, worst 1.1768 ms; final awake 0; max penetration 0.0047 m.
  1000 sleeping boxes + 50 awake spheres over 180 steps: avg 0.1284 ms (p95 0.2904, worst 0.3567).
- Tests: 30 passed across 7 test files, about 0.6 s wall time (measured).

### Mistakes that fail silently

- Mutating a body through `body_mut` does not wake it; call `wake(h)` or use `apply_impulse` (documented in
  `docs/ARCHITECTURE.md` section 5.1 and `crates/nocturne_physics/src/world.rs`).
- Treating `half_height` as the full height of a capsule gives a capsule almost twice as tall
  (`crates/nocturne_physics/src/shape.rs`).
- Expecting determinism across a different body creation/removal order: only same-machine, same-binary, same-order
  runs are bit-identical (`crates/nocturne_physics/src/world.rs` header, `docs/guide-notes/physics.md`).
- Relying on bodies to push the kinematic character: `CharacterController` pushes bodies, bodies only block it
  (`crates/nocturne_physics/src/character.rs` header).
- Skipping `ccd: true` on fast small bodies lets them tunnel through static walls/terrain; the default is `false`
  (`crates/nocturne_physics/src/body.rs`).
- Using stale `BodyHandle`s after removal: generational handles return `None`, so handle that instead of unwrapping
  (`crates/nocturne_physics/src/world.rs` `body`).

---

## nocturne_audio

### What it does

Real-time-capable audio engine with one mixer core shared by the device callback and offline rendering: buses, voice
ranking with virtual voices, spatial panning/attenuation/propagation delay, FDN reverb, look-ahead limiter, procedural
synthesis of every sound (`SoundBank`), adaptive music director, WAV read/write and numeric analysis. Same seed and
timeline produce the same offline audio.

### What it does not do

No sound-file synthesis pipeline or external sample library; no convolution reverb/HRTF; no gameplay event mapping
(that is `kestrel_sound`); no window/UI; agents must not open real audio devices—use `AudioEngine::offline` and WAV
analysis. Voice cap is fixed at construction (`AudioConfig::max_real_voices`, default 48).

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `AudioEngine::offline` | `pub fn offline(sample_rate: u32) -> Self` | Headless/test engine; pull stereo samples with `render`. |
| `AudioEngine::start` | `pub fn start() -> Self` | Open the default audio device for play; falls back to a null device. |
| `AudioEngine::register` | `pub fn register(&mut self, buf: SoundBuffer) -> SoundId` | Register synthesised or loaded PCM data. |
| `AudioEngine::play` | `pub fn play(&mut self, sound: SoundId, p: PlayParams) -> VoiceHandle` | Start a voice with bus/gain/pitch/spatial/loop/priority settings. |
| `AudioEngine::render` | `pub fn render(&mut self, frames: usize) -> Vec<f32>` | Pull interleaved stereo samples from an offline engine. |
| `AudioEngine::set_listener` | `pub fn set_listener(&mut self, pos: Vec3, forward: Vec3, up: Vec3, vel: Vec3)` | Set listener pose/velocity for spatial voices. |
| `SoundBank::generate` | `pub fn generate(engine: &mut AudioEngine, seed: u64) -> Self` | Synthesise and register every game sound variant; call once at startup. |
| `SoundBank::id` | `pub fn id(&self, kind: SoundKind, variant: u32) -> SoundId` | Get a seeded variant handle for a `SoundKind`. |
| `PlayParams` | `pub struct PlayParams` | Voice options; start from `PlayParams::on(bus)` and chain `at`, `with_gain`, `with_pitch`, `looping`. |
| `SoundKind` | `pub enum SoundKind` | The full sound catalogue (weapons, impacts, footsteps, machines, ambience, UI). |
| `SoundBuffer` | `pub struct SoundBuffer { pub sample_rate: u32, pub channels: u8, pub samples: Vec<f32> }` | Mono/stereo PCM buffer; helpers `mono`, `stereo`, `frames`, `duration_s`. |
| `write_wav` | `pub fn write_wav<P: AsRef<Path>>(path: P, sample_rate: u32, channels: u16, samples: &[f32]) -> io::Result<()>` | Dump interleaved samples as 16-bit PCM WAV for offline checks. |

### Minimal working example

```rust
pub fn run(path: &str) -> Result<AudioOfflineResult, String> {
    let sample_rate = 48_000u32;
    let mut engine = AudioEngine::offline(sample_rate);

    // 0.25 s of a 440 Hz sine is exactly 110 cycles, so looping it has no discontinuity.
    let mut osc = Osc::new(Wave::Sine, sample_rate as f32);
    let tone: Vec<f32> = (0..(sample_rate / 4)).map(|_| osc.tick(440.0) * 0.8).collect();
    let id = engine.register(SoundBuffer::mono(sample_rate, tone));
    engine.play(id, PlayParams::on(Bus::Sfx).with_gain(0.5).looping());

    let frames = sample_rate as usize * 2;
    let samples = engine.render(frames);
    if samples.len() != frames * 2 {
        return Err(format!("render returned {} samples, expected {}", samples.len(), frames * 2));
    }

    write_wav(path, sample_rate, 2, &samples).map_err(|e| format!("write {path}: {e}"))?;
    let r = report(&samples, 2, sample_rate as f32);
    if !r.peak.is_finite() || r.peak <= 0.0 {
        return Err(format!("silent or non-finite output, peak {}", r.peak));
    }
    if r.nan_count > 0 {
        return Err(format!("{} non-finite samples in output", r.nan_count));
    }
```
Source: samples/src/audio_offline.rs

### Units and conventions

- Samples are `f32` in [-1, 1], interleaved stereo on the engine output; `SoundBuffer` can be mono or stereo with its
  own `sample_rate`. Mixer buses: `Master`, `Sfx`, `Weapons`, `Ambience`, `Music`, `Ui` (`Bus::ALL`).
- `PlayParams`: `priority` 0..255 (128 neutral), `occlusion` 0..1, `reverb_send` 0..1, `start_delay_s` seconds;
  `Spatial::{pos, vel, min_dist, max_dist, rolloff}` uses inverse-distance rolloff with fade to silence by 1.5x max_dist.
- `AcousticEnv::outdoor()` and `AcousticEnv::bunker()` select reverb FDN parameters. Music starts disabled:
  `engine.music().set_enabled(true)`; `set_intensity(0..1)` is smoothed and changes layers on bar boundaries.
- Propagation delay uses `SPEED_OF_SOUND` 343 m/s in `kestrel_sound`; engine `play_propagated` computes delay from
  listener distance. Offline rendering is chunking-independent/deterministic (tests).

### Costs

- `SoundBank::generate` measured by `nice -n 10 cargo run --release -p nocturne_audio --example audio_dump -- /data/kestrel-scratch/w4-W4/audio --quick`:
  0.377 s on 3 threads, 225 buffers, 226.4 s of audio, 43.5 MB.
- `audio_offline` sample: renders 96,000 stereo frames (2.0 s at 48 kHz) to a 384,044-byte WAV; measured peak 0.2828,
  RMS 0.1999, clipped 0.
- Default voice cap 48 (`AudioConfig::max_real_voices`, `crates/nocturne_audio/src/mixer.rs`); `kestrel_sound` tests take
  about 8.9 s because each scenario builds the bank; `nocturne_audio` tests: 32 passed, 1 ignored, about 6.7 s.

### Mistakes that fail silently

- A mono buffer panned to the centre loses 3 dB per channel (equal-power pan: 0.8 amplitude × 0.5 gain / sqrt(2) =
  0.2828 peak in the sample), not 0.4; account for it when setting expected levels (`samples/src/audio_offline.rs`).
- Forgetting `set_listener` leaves spatial voices evaluated relative to the origin, so distance/panning are wrong
  (`crates/nocturne_audio/src/engine.rs`, `crates/nocturne_audio/src/voice.rs`).
- Music is silent until `set_enabled(true)` (engine doc comment; `docs/WAVE3.md` section 8).
- Trying to "fix" propagation delay in whole mixer blocks made distant blasts arrive ~80 ms early; the engine keeps
  fractional delay for the voice (`docs/guide-notes/wave3-sound.md`, "What no guide covered").
- Using a real device in agent tasks breaks the machine-courtesy rule; use `AudioEngine::offline` (`docs/WAVE4.md`
  section 2).
- 16-bit `write_wav` clamps samples to [-1, 1]; use `write_wav_f32` if you need unclamped floats (`crates/nocturne_audio/src/wav.rs`).

---

## nocturne_procgen

### What it does

Deterministic generic procedural content for any 3D game: noise/fractals, heightfield terrain with hydraulic erosion and
chunk/LOD meshes, a mesh kit (box/bevel/cylinder/sphere/capsule/torus/lathe/extrude/pipe/beams/stairs plus
`Part`/`Piece`/`Assembly` builders generic over a game's material key), a tileable PBR texture-synthesis toolkit
(`texgen::kit`, `Pbr`, `TextureSet`), Poisson-disc scatter and the generic `LevelDesc` level contract. Same seed produces
the same geometry, scatter and textures.

### What it does not do

It does not render or upload anything (that is `nocturne_render`) and has no skeletal animation, skinning, UV unwrap,
booleans or dynamic simulation. It contains no game-specific content: Kestrel Range's site plan, 31 material recipes and
themed mesh kit live in `/data/kestrel-range/crates/kestrel_content` and are built strictly on top of these tools. Another game
authors its own level builder, material vocabulary and props using the lower-level generators here.

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `fbm2` | `pub fn fbm2(x: f32, y: f32, seed: u32, octaves: u32, lacunarity: f32, gain: f32) -> f32` | Fractal Brownian motion for terrain/scatter/texture fields. |
| `generate_terrain` | `pub fn generate_terrain(p: &TerrainParams) -> TerrainData` | Terrain heightfield generation/erosion without any level layout. |
| `build_chunks` | `pub fn build_chunks(t: &TerrainData, chunk_cells: usize, pads: &[FlatPad]) -> Vec<TerrainChunk>` | Split terrain data into mesh chunks (see `build_chunks_lod` for LOD). |
| `poisson_disc` | `pub fn poisson_disc(rng: &mut Rng, min: Vec2, max: Vec2, radius_at: &dyn Fn(Vec2) -> Option<f32>, max_points: usize) -> Vec<Vec2>` | Evenly spaced scatter points with variable radius. |
| `bevel_box` | `pub fn bevel_box(half: Vec3, r: f32, segs: usize) -> Mesh` | Rounded/chamfered box primitive for props, floors and samples. |
| `Part` | `pub struct Part` | Assembly builder that merges primitives with detail-dependent segment counts. |
| `Detail` | `pub enum Detail` | Level-of-detail setting (`Low`, `Medium`, `High`) for kit and part generation. |
| `Piece` | `pub struct Piece<M>` | Static kit piece (named meshes with a material key, colliders and surface) generic over the material type. |
| `Assembly` | `pub struct Assembly<M>` | Multi-part object with named parts, sockets and scalars, generic over the material type. |
| `Pbr` | `pub struct Pbr` | Material-under-construction in `texgen::kit` (albedo, roughness, metallic, height, AO) that packs normal/ORM. |
| `Pbr::finish` | `pub fn finish(self) -> TextureSet` | Pack an `Pbr` into the engine's tileable albedo/normal/ORM texture conventions. |
| `TextureSet` | `pub struct TextureSet` | Packed tileable albedo/normal/ORM texture data. |
| `LevelGenParams` | `pub struct LevelGenParams` | Generic level contract params: seed, texture size (256/512/1024), terrain samples, erosion droplets. |
| `LevelDesc` | `pub struct LevelDesc` | Generic level contract: heightfield, mesh/material libraries, statics, scatter, prop defs, dynamics, lights, spawns, parts, water. |
| `NamedMesh` | `pub struct NamedMesh` | Named mesh entry in `LevelDesc::meshes`. |
| `MaterialDef` | `pub struct MaterialDef` | One PBR material: three same-sized textures plus scalar params. |
| `PartLibrary` | `pub struct PartLibrary` | Named multi-part assemblies with sockets and numeric scalars. |

### Minimal working example

```rust
pub fn run() -> Result<GenLevelResult, String> {
    let a = build(2026);
    let b = build(2026);
    let first = LevelCounts::from_generated(2026, &a);
    let second = LevelCounts::from_generated(2026, &b);
    let identical = first.terrain_chunks == second.terrain_chunks
        && first.terrain_triangles == second.terrain_triangles
        && first.structure_triangles == second.structure_triangles
        && first.scatter_instances == second.scatter_instances
        && first.material_hash == second.material_hash
        && first.hash == second.hash;
    if first.triangles == 0 || first.scatter_instances == 0 {
        return Err("procedural generation produced no geometry or scatter".into());
    }
    Ok(GenLevelResult { first, second, identical })
}
```
Source: samples/src/gen_level.rs

### Units and conventions

- Metres, +Y up, -Z north. Terrain defaults: 513x513 heightfield samples at 1 m cells (512 m square, origin centred),
  floor base height `FLOOR_HEIGHT` 6.0.
- All randomness is seeded (`Rng`, `seed: u64`); the same seed gives identical terrain, mesh, scatter and texture output
  (hash-checked in the sample). Material textures: albedo sRGB, normal linear +Y up, ORM linear; row 0 is the top and +V
  points DOWN the image, also the direction weathering runs (`crates/nocturne_procgen/src/texgen/mod.rs`).
- `LevelDesc` fields index into `meshes`/`materials`; `prop_defs` has one entry per `PropKind` (12); LOD meshes are named
  `<name>#lod1`, `<name>#lod2`. `LevelDesc::mesh_index`, `material_index`, `prop_def` do name lookups. `Piece` and
  `Assembly` are generic over the material key, so a game chooses its own material vocabulary (Kestrel uses `MaterialKind`).

### Costs

- `gen_level` sample uses a 129x129 terrain at 4 m cells, 6,000 erosion droplets, 3 meshkit primitives, up to 220
  scatter points and a 128x128 PBR texture set, run twice; `nice -n 10 cargo run --release -p nocturne_samples --example gen_level`
  finishes in about a second on this laptop.
- `nocturne_procgen` tests: generic noise, terrain, scatter, meshkit primitive and texgen kit tests only; the moved
  level/kit/material tests live in `kestrel_content` (`nice -n 10 cargo test --release -p kestrel_content`).

### Mistakes that fail silently

- Setting UVs with +V pointing up on vertical surfaces makes weathering/rust streaks run upward; +V is down
  (`crates/nocturne_procgen/src/texgen/mod.rs` header).
- `triplanar: true` projects in world space and slides on moving objects; use UV-mapped materials for dynamic props
  (`crates/nocturne_render/README.md` section 10).
- Treating `PropDef::shape` as render-mesh bounds: shapes must match the mesh within tolerance (checked by
  `/data/kestrel-range/crates/kestrel_content/tests/level.rs`).
- Forgetting `PropKind::ALL`/`prop_defs` correspondence breaks prop spawning by `u16` index in the sim.
- Putting game-specific names, layouts or recipes into `nocturne_procgen` violates the engine/game separation; build them
  in a game crate like `/data/kestrel-range/crates/kestrel_content`.

---

## nocturne_terrain

### What it does

Streaming 5 x 5 km multi-biome terrain for any 3D game world: camera-relative `f64` world coordinates
(`WorldPos` + floating render `OriginShifter`), a deterministic seeded `WorldTerrain` height/biome evaluator with
baked macro erosion and cavity AO, top-down `BiomeKind` weights and `TerrainWaterBody` descriptors, LOD `0..=4`
tile meshes (`TileMeshData`) with adaptive crack-free skirts, and a budgeted background `TerrainStreamer` with
generation tokens, zero-hole interim acceptance, hysteresis and LRU eviction. CPU only; the renderer uploads the
returned `MeshData` through `Renderer::upload_mesh` / `DynamicMeshPool`.

### What it does not do

No GPU upload, rendering or material creation (that is `nocturne_render`); no physics colliders beyond optional
per-tile heightfields; no runtime sculpting/editing of a live `WorldTerrain`; no world entity or scatter placement
(`nocturne_procgen` handles scatter, `kestrel_content` the Kestrel level layout). `TerrainStreamer` caches tile metadata and returns generated
meshes to the caller; mesh slot lifetime belongs to `nocturne_render::DynamicMeshPool`.

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `WorldTerrain` | `pub struct WorldTerrain` | Immutable deterministic terrain evaluator (`new(TerrainConfig)`), shared across workers via `Arc`. |
| `WorldTerrain::sample_height` | `pub fn sample_height(&self, x: f64, z: f64) -> f32` | Ground height in metres at a world XZ point (same seed gives bit-identical results). |
| `WorldTerrain::sample_biome` | `pub fn sample_biome(&self, x: f64, z: f64) -> BiomeSample` | Biome weights, surface kind, water depth/surface, moisture, snow and road blend at a point. |
| `WorldTerrain::water_bodies` | `pub fn water_bodies(&self) -> Vec<TerrainWaterBody>` | Authoritative sea/lake/oasis/river water plane descriptors for placing matching `WaterBody` quads. |
| `WorldTerrain::build_tile_mesh` | `pub fn build_tile_mesh(&self, coord: TileCoord, lod: u8) -> TileMeshData` | Build one tile mesh synchronously at a LOD level (`build_tile_mesh` is the free function form). |
| `TerrainConfig` | `pub struct TerrainConfig` | Seed, tile size, map half extent, sea level and `enable_erosion`; use `..Default::default()`. |
| `TerrainStreamer` | `pub struct TerrainStreamer` | Worker-pool streamer: `new(Arc<WorldTerrain>, StreamConfig)` and `update(focus) -> StreamStep`. |
| `StreamConfig` | `pub struct StreamConfig` | LOD ring distances, unload radius, upload budget, cache cap, worker count and hysteresis; use `..Default::default()`. |
| `StreamStats` | `pub struct StreamStats` | Active/pending/backlog tiles and total generated/evicted/stale counters. |
| `StreamStep` | `pub struct StreamStep` | `ready_tiles`, `unloaded` tile coords and `stats` returned from one `update`. |
| `TileMeshData` | `pub struct TileMeshData` | Renderer-ready tile-local mesh, coord, LOD, origin, local AABB and optional physics heightfield. |
| `TileCoord` | `pub struct TileCoord` | Integer tile index (`tx`, `tz`) with `world_origin`/`world_center`. |
| `WorldPos` | `pub struct WorldPos` | Absolute `f64` world position; `relative_to(origin)` gives camera-relative `f32` `Vec3`. |
| `OriginShifter` | `pub struct OriginShifter` | Snaps the floating render origin when the camera leaves its radius; callers reset history on a snap. |
| `TerrainWaterBody` | `pub struct TerrainWaterBody` | Water plane descriptor: world centre, XZ half extents, surface height and depth. |
| `BiomeSample` | `pub struct BiomeSample` | Dominant biome, surface kind, 8 weights, road/dirt/water/moisture/snow fields. |
| `MAX_LOD` | `pub const MAX_LOD: u8 = 4` | Coarsest LOD index (32 m tiles at LOD 4). |
| `build_tile_mesh` | `pub fn build_tile_mesh(terrain: &WorldTerrain, coord: TileCoord, lod: u8) -> TileMeshData` | Free-function tile mesh builder (same as `WorldTerrain::build_tile_mesh`). |

### Minimal working example

```rust
    // Small custom streamer budget so the sample converges quickly and deterministically.
    let config = StreamConfig {
        lod_distances: [90.0, 150.0, 230.0, 320.0, 440.0],
        unload_distance: 512.0,
        max_uploads_per_frame: 8,
        max_cached_tiles: 96,
        worker_threads: 2,
        hysteresis_m: 16.0,
    };
    let start = WorldPos::new(PATH[0].0, 0.0, PATH[0].1);
    let mut shifter = OriginShifter::from_camera(start, 256.0, 512.0);
    let mut streamer = TerrainStreamer::new(terrain.clone(), config);
    let mut origin_shifts = 0u32;
    let (mut tile_meshes, mut vertices, mut triangles) = (0usize, 0usize, 0usize);
    let mut lods_seen = 0u32;
    let mut all_meshes_consistent = true;
    let mut final_stats = StreamStats::default();
    let deadline = Instant::now() + Duration::from_secs(15);

    for &(x, z) in PATH {
        let focus = WorldPos::new(x, 0.0, z);
        if shifter.update(focus) {
            origin_shifts += 1;
        }
        loop {
            let step = streamer.update(focus);
            for tile in &step.ready_tiles {
                tile_meshes += 1;
                vertices += tile.mesh.vertex_count();
                triangles += tile.mesh.triangle_count();
                all_meshes_consistent &= tile.mesh.is_consistent();
                lods_seen |= 1u32 << tile.lod.min(MAX_LOD);
            }
```
Source: samples/src/terrain_stream.rs

### Units and conventions

- Metres, +Y up, -Z north, right-handed; `x < 0` west, `x > 0` east, `z < 0` north, `z > 0` south. Default map spans
  `[-2560, 2560]` on both axes in 40 x 40 tiles of 128 m (`TerrainConfig::default()`).
- Tile meshes are tile-local: positions are `x, z in [0, tile_size]`, `y` is world height. Translate instances by
  `tile.origin.relative_to(render_origin)` each frame and set `InstanceFlags::CAST_SHADOW` on every active tile so
  LOD rings never show an artificial shadow boundary.
- `OriginShifter::from_camera(camera, snap_step, threshold)` snaps XZ to multiples of `snap_step` when the camera
  drifts beyond `threshold`; reset renderer/TAA history (`Renderer::reset_history()`) on a snap frame.
- `StreamConfig` defaults use 3 workers (`NOCTURNE_MAX_THREADS` caps it); use `..Default::default()` so new
  hardening fields keep their defaults. Waiting for `stats.pending_jobs == 0 && stats.ready_backlog == 0` after an
  `update` means the desired ring has converged (captures); live frames stream with the per-frame upload budget.
- Terrain material: vertex colour rgb carries biome tint/road/snow weights, alpha is baked cavity AO; water comes
  from `WorldTerrain::water_bodies()` so lake/oasis/river planes never hang outside their basins.

### Costs

- `WorldTerrain::new` with default erosion: about 70 ms initialization (`crates/nocturne_terrain/README.md`);
  LOD 0 tile build about 2.0 ms on one core, LOD 4 is 32 triangles per tile.
- `terrain_stream` sample (`nice -n 10 cargo run --release -p nocturne_samples --example terrain_stream`): measured
  178 tile meshes, 112,384 triangles, 5 LOD levels, 1 origin snap, all meshes consistent.
- `nocturne_terrain` tests: 27 passed in `nice -n 10 cargo test --release -p nocturne_terrain`.

### Mistakes that fail silently

- Uploading tile meshes with raw `WorldPos` f64 cast to f32 at large coordinates loses precision; keep world
  positions in `WorldPos` and render `relative_to(origin)` (`crates/nocturne_terrain/src/coords.rs`).
- Forgetting to reset history on an `OriginShifter` snap or capture view switch leaves stale TAA velocity and stale
  `WORLD_SLOT` shadow maps (`crates/nocturne_render/src/passes/shadows.rs`).
- Hardcoding water centre/radius constants instead of reading `WorldTerrain::water_bodies()` lets pond water planes
  hang outside carved basins when the layout changes (`crates/nocturne_terrain/src/field.rs`).
- Treating `StreamConfig::max_uploads_per_frame` as the total tile budget instead of per-frame cap: streaming needs
  `unload_distance > lod_distances[4]` and a cache cap large enough for the desired ring, or tiles churn every frame
  (`crates/nocturne_terrain/src/stream.rs`).

---

## nocturne_foliage

### What it does

Data-driven multi-biome vegetation for any streaming world: a `FoliageBlueprint` owns `SpeciesRule` placement windows
(biome affinity, elevation, slope, moisture, water depth, road clearance, spacing, scale, wind, shadow and draw
distance), per-biome `GrassBiomeRule` grass appearance/density and a seed. `scatter_tile(coord, terrain, blueprint)`
runs a seeded Bridson Poisson-disk scatter per tile with snapshot relaxation (`relax_positions_cpu`), deterministic
`stable_instance_id` transforms and rule-constraint evaluation against `WorldTerrain`; `FoliageCache` keys those
`TileFoliage` results by `TileCoord` so streaming drivers regenerate identical instances after eviction.
`FoliageBlueprint::sample_grass_at(terrain, x, z)` blends the eight biome grass rules into a `GrassSample` (ground
height, density, blade height/width, linear base/tip RGB and wind bend) already clamped to zero on roads, pads,
water, snow and steep slopes, ready to fill a `nocturne_render::GrassPatchData` for the GPU toroidal grass pass.
The crate is pure CPU and depends only on `glam`, `nocturne_core` and `nocturne_terrain`; the test-ground preset
lives in `presets` as plain data, not engine logic.

### What it does not do

It does not load GLB/GLTF assets or create GPU meshes/materials (use `nocturne_asset` + `nocturne_render`), does not
bake or draw impostors (that is `nocturne_render::Renderer::bake_impostor` and `ImpostorInstance`), and does not
create or upload the grass GPU map/textures itself (`GrassPatchData` + `GrassField` are renderer types). It does not
simulate tree growth, wind, physics colliders or persistence: scatter is deterministic from `(seed, tile coord)` and
recomputed on demand rather than stored on disk.

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `FoliageBlueprint` | `pub struct FoliageBlueprint` | Complete data contract: `seed`, `species: Vec<SpeciesRule>` and `grass: [GrassBiomeRule; 8]` indexed by `BiomeKind::index()`. |
| `SpeciesRule` | `pub struct SpeciesRule` | Per-species placement/render rules (`biome_affinity`, elevation/slope/moisture/water windows, `spacing_m`, `scale_range`, `sink_m`, `wind_scale`, `casts_shadow`, `max_draw_distance_m`, optional `impostor_start_m`). |
| `SpeciesId` | `pub struct SpeciesId` | Stable numeric species identifier used by `FoliageInstance::species`. |
| `FoliageClass` | `pub enum FoliageClass` | Coarse class hint (`Tree`, `Shrub`, `Cactus`, `Fern`, `Rock`, `Reed`) for renderer/LOD policy. |
| `GrassBiomeRule` | `pub struct GrassBiomeRule` | Per-biome grass density, height/width range, linear base/tip colours, wind bend and maximum slope. |
| `GrassSample` | `pub struct GrassSample` | Blended grass result: `height_y`, `density`, `blade_height`, `blade_width`, `base_rgb`, `tip_rgb`, `wind_bend`. |
| `FoliageInstance` | `pub struct FoliageInstance` | One scattered instance: `stable_id`, `species`, `WorldPos`, `yaw`, `tilt_x`/`tilt_z`, `scale`, `tint_shift`. |
| `TileFoliage` | `pub struct TileFoliage` | All instances of one tile (`coord`, deterministic `instances` order). |
| `scatter_tile` | `pub fn scatter_tile(coord: TileCoord, terrain: &WorldTerrain, blueprint: &FoliageBlueprint) -> TileFoliage` | Deterministically scatter one terrain tile (uses `terrain.config().tile_size` for the tile grid). |
| `relax_positions_cpu` | `pub fn relax_positions_cpu(pts: &mut [Vec2], iterations: usize, initial_step: f32, decay: f32)` | Snapshot nearest-neighbour relaxation used by scatter; also available standalone. |
| `stable_instance_id` | `pub fn stable_instance_id(seed: u64, coord: TileCoord, species: SpeciesId, local_idx: u32) -> u64` | Identity hash independent of camera/order for stable streaming state. |
| `FoliageCache` | `pub struct FoliageCache` | Per-tile cache of `TileFoliage` results keyed by `TileCoord`. |
| `FoliageCache::get_or_generate` | `pub fn get_or_generate(&mut self, coord: TileCoord, terrain: &WorldTerrain, blueprint: &FoliageBlueprint) -> &TileFoliage` | Return the cached tile, generating it once from `coord` when absent. |
| `FoliageCache::retain_coords` | `pub fn retain_coords(&mut self, keep: &[TileCoord]) -> usize` | Evict cached tiles outside the desired radial set. |
| `FoliageBlueprint::species` | `pub fn species(&self, id: SpeciesId) -> Option<&SpeciesRule>` | Look up the rule for an instance's species id. |
| `FoliageBlueprint::sample_grass_at` | `pub fn sample_grass_at(&self, terrain: &WorldTerrain, x: f64, z: f64) -> GrassSample` | Blend biome grass rules at a world point for a GPU grass data map; density is 0 on road/pad/water/snow/steep slope. |
| `test_ground_foliage` | `pub fn test_ground_foliage(seed: u64) -> FoliageBlueprint` | Reference multi-biome preset (14 species, 8 grass rules) for demos and tests. |
| `empty_blueprint` | `pub fn empty_blueprint(seed: u64) -> FoliageBlueprint` | Blueprint with no species and zero grass density, convenient as a starting point. |

### Minimal working example

```rust
    let terrain = sample_terrain();
    let blueprint = sample_blueprint();

    // Deterministic per-tile scatter cached by coordinate.
    let mut cache = FoliageCache::new();
    let coord = TileCoord::new(0, 0);
    let tile = cache.get_or_generate(coord, &terrain, &blueprint).clone();
    let tile_instances = tile.instances.len();
    if tile_instances == 0 {
        return Err(format!("sample tile {coord:?} produced no foliage instances"));
    }

    let center = tile.coord.world_center(128.0);
    let ground_y = terrain.sample_height(center.x, center.z);
    let camera_pos = Vec3::new(center.x as f32 + 22.0, ground_y + 2.6, center.z as f32 + 26.0);
    let camera = Camera::look_at(camera_pos, Vec3::new(center.x as f32, ground_y + 1.8, center.z as f32), 62f32.to_radians());

    // Camera-centered grass data map + GPU toroidal field.
    let mut patch = fill_grass_patch(&terrain, &blueprint, camera_pos.x as f64, camera_pos.z as f64);
    let grass_max_density = patch.height_density.iter().map(|t| t[1]).fold(0.0f32, f32::max);
    patch.revision = 1;
    let grass = GrassField {
        radius_m: 45.0,
        grid_n: 96,
        center_xz: [camera_pos.x, camera_pos.z],
        patch: Some(Arc::new(patch)),
    };
```
Source: samples/src/foliage_world.rs

Bake an impostor atlas from uploaded parts and reference it from runtime instances:

```rust
    // Bake the synthetic tree into a hemisphere octahedral impostor atlas.
    let bake_parts = [
        ImpostorBakePart { mesh: trunk_mesh, material: bark_mat, local: trunk_local },
        ImpostorBakePart { mesh: canopy_mesh, material: leaf_mat, local: canopy_local },
    ];
    let desc = ImpostorDesc { grid: 5, tile_size: 128, yaw_rad: 0.0, alpha_cutoff: 0.45 };
    let impostor_id = renderer.bake_impostor(&bake_parts, &desc)?;
    let meta = renderer.impostor_meta(impostor_id).ok_or("baked impostor has no metadata")?;
```
Source: samples/src/foliage_world.rs

Render one frame with both 3D foliage and `GrassField` + `ImpostorInstance` lists:

```rust
    let env = Environment::at_time(12.5);
    let ui = UiDrawList::default();
    let mut stats = FrameStats::default();
    let mut pixels = Vec::new();
    for frame_i in 0..2 {
        let frame = RenderFrame {
            camera,
            time: frame_i as f32 / 60.0,
            dt: 1.0 / 60.0,
            env,
            instances: &instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: Some(&grass),
            impostors: &impostors,
        };
        let (px, st) = renderer.render_to_rgba8_with_stats(&frame);
        pixels = px;
        stats = st;
    }
```
Source: samples/src/foliage_world.rs

### Units and conventions

- Metres, +Y up, right-handed; `WorldTerrain` uses `f64` `WorldPos` and `TileCoord` tiles of `terrain.config().tile_size`
  (128 m by default). Pass the same `TileCoord` convention to `scatter_tile`, `FoliageCache` and your tile streamer.
- `biome_affinity` and `grass` are indexed by `BiomeKind::index()` in order Mountains, Forest, Desert, Grassland,
  Coast, RiverBed, ProvingGround, Oasis; windows (`min_*`/`max_*`) are inclusive.
- `spacing_m` is a minimum centre-to-centre Poisson radius, not mesh radius. `sink_m` buries the instance base below
  the surface; `align_to_normal` tilts toward the terrain normal (`0` upright, `1` flush).
- `GrassSample` colours are linear RGB; encode to `GrassPatchData` unorm8 with `(c.clamp(0.0,1.0)*255.0+0.5) as u8`.
  `revision` must be bumped whenever the patch data changes so the renderer re-uploads the three small textures.
- `GrassField::center_xz` and `GrassPatchData::origin_xz` are render-space relative to the floating render origin;
  keep `origin_xz` synced when the origin snaps so world-locked blades do not slide.

### Costs

- A dense forest 128 m tile scatters in about 1.8 to 2.0 ms release (measured on the reference test-ground forest tile);
  empty or Proving Ground tiles are near zero. Scatter is deterministic and can be generated on a worker thread.
- `sample_grass_at` evaluates the full biome + height + normal stack (about 6 to 10 us per point release); a
  128 x 128 grass map is 16,384 samples, so fill a coarse grid in parallel and upsample, or budget the fill across
  frames (the `foliage_world` sample fills 128 x 128 directly for clarity).
- `foliage_world` GPU unit test (`nocturne_samples`) renders 640 x 400 with 96 x 96 grass blades, 15 impostor
  instances and a 5 x 5 x 128 baked atlas in about 0.6 s, including terrain setup; `gpu_errors == 0`.
- `nocturne_foliage` tests run CPU-only and complete in well under a second in release mode.

### Mistakes that fail silently

- Using a different tile size for `TileCoord` than `terrain.config().tile_size` scatters foliage into shifted tiles
  (empty close-ups, trees in the wrong biome); read the tile size from the terrain config.
- Forgetting `FoliageCache::retain_coords` lets the tile map grow without bound while streaming; forgetting to
  generate nearest-first tiles on the main thread causes visible tree pop-in after teleports.
- Mirroring `WorldPos` into `f32` before subtracting the render origin loses precision far from the map centre;
  always emit camera-relative transforms via `WorldPos::relative_to(render_origin)`.
- Treating `GrassSample` density as final blade opacity: the shader already fades the outer radius; keep density 0
  on roads/water/snow (the helper does this) or grass blades float on water and paved roads.
- Not bumping `GrassPatchData::revision` when texel data changes leaves the GPU texture stale (old biome/road mask);
  changing only `origin_xz` needs no revision bump and is applied through the grass uniforms.
- Rendering a tree impostor with `with_fade_out` while its 3D mesh still uses `tint[3] = 1.0` doubles foliage
  coverage; use complementary `mesh_alpha` with `with_fade_in(1.0 - mesh_alpha)` for a gap-free cross-fade.

---

## nocturne_ai

### What it does

Engine-agnostic AI toolkit: a walkability/clearance navigation grid with A* and any-angle smoothing over a
`Heightfield` with OBB obstacles, perception (sight cone/LOS closure, hearing with distance falloff and occlusion,
awareness meters, stimulus log), a reactive behaviour tree runtime with typed blackboard, steering behaviours and
avoidance (seek/arrive/flee/pursue/evade/wander, predictive avoidance, whiskers, ORCA, `Vehicle`), path following and
time-sliced path queues, flight altitude field, cover/flank queries and utility scoring.

### What it does not do

It does not touch physics, rendering or audio directly: world queries are closures or host methods. It is not a full
navmesh (grid only, 2D walkability), has no character animation, no global planner/goap beyond simple utility, and the
behaviour tree requires a `'static` context type.

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `NavGrid::build` | `pub fn build(hf: &Heightfield, obstacles: &[Obb], params: &NavParams) -> Self` | Build a walkability/clearance grid from terrain and static OBBs. |
| `NavGrid::find_path` | `pub fn find_path(&self, from: Vec3, to: Vec3, out: &mut Vec<Vec3>) -> bool` | Find a smoothed any-angle path between two points; false when unreachable. |
| `NavGrid::nearest_walkable` | `pub fn nearest_walkable(&self, p: Vec3, max_radius: f32) -> Option<Vec3>` | Snap a position to the closest walkable cell within a radius. |
| `NavGrid::stamp_obstacle` | `pub fn stamp_obstacle(&mut self, obb: &Obb, blocked: bool)` | Add/remove a dynamic obstacle (then refresh components when needed). |
| `NavParams` | `pub struct NavParams` | Cell size, slope limit, step height, agent height/radius, snap radius, comfort clearance, heuristic weight. |
| `path_length_xz` | `pub fn path_length_xz(p: &[Vec3]) -> f32` | Measure the horizontal length of a path polyline. |
| `Perceiver::see` | `pub fn see(&mut self, id: u32, obs: &Observer, target: &SightTarget, los: &mut dyn FnMut(Vec3, Vec3) -> bool) -> SightSample` | Feed one sight evaluation using a caller line-of-sight closure. |
| `Perceiver::hear` | `pub fn hear(&mut self, listener: Vec3, ev: &NoiseEvent, source: Option<u32>, occlusion: Option<&mut dyn FnMut(Vec3, Vec3) -> f32>) -> Option<Heard>` | Feed a noise event; awareness rises with distance falloff/occlusion. |
| `BehaviorTree` | `pub struct BehaviorTree<C>` | Reactive behaviour tree over a user context with a typed `Blackboard`. |
| `action` | `pub fn action<C: 'static>(name: &str, f: impl FnMut(&mut Tick<C>) -> Status + 'static) -> N<C>` | Leaf action node returning `Success`/`Failure`/`Running`. |
| `seek` | `pub fn seek<V: Vector>(pos: V, target: V, max_speed: f32) -> V` | Desired velocity toward a target (works for `Vec2` and `Vec3`). |
| `Vehicle` | `pub struct Vehicle<V: Vector>` | Acceleration/turn-rate-limited point mass; `step(desired, dt)` integrates it. |

### Minimal working example

```rust
pub fn run() -> Result<NavPathResult, String> {
    let n = 65usize;
    let hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-32.0, 0.0, -32.0));
    // Wall spans x = -6..6, z = -1..1, from the ground to y = 3.
    let wall = Obb::axis_aligned(Vec3::new(0.0, 1.5, 0.0), Vec3::new(6.0, 1.5, 1.0));
    let params = NavParams { cell_size: 0.5, ..NavParams::default() };
    let nav = NavGrid::build(&hf, &[wall], &params);
    if !nav.is_walkable(Vec3::new(-16.0, 0.0, -12.0)) || !nav.is_walkable(Vec3::new(16.0, 0.0, 12.0)) {
        return Err("start or goal cell is not walkable".into());
    }
    let start = Vec3::new(-16.0, 0.0, -12.0);
    let goal = Vec3::new(16.0, 0.0, 12.0);
    let mut path = Vec::new();
    let found = nav.find_path(start, goal, &mut path);
    if !found || path.len() < 2 {
        return Err(format!("no path found (found={found}, waypoints={})", path.len()));
    }
    for p in &path {
        if !p.is_finite() {
            return Err(format!("non-finite waypoint {p:?}"));
        }
    }
    let length_m = path_length_xz(&path);
    let straight_m = (goal - start).length();
```
Source: samples/src/nav_path.rs

### Units and conventions

- Grid spacing `cell_size` metres (0.5 to 1.0 typical). Heights come from the `Heightfield`; cells steeper than
  `max_slope_deg` (default 40) or whose adjacent height difference exceeds `max_step` (0.6 m) are blocked. Obstacles
  block cells when their vertical span overlaps `[ground + max_step, ground + agent_height]`.
- Clearance is stored in 1/16 m units, capped at 8 m; a cell is walkable for radius `r` iff `clear >= r`. Default
  agent radius 0.4 m, agent height 1.8 m, snap radius 8 m.
- Paths are smoothed XZ polylines at ground height; `path_length_xz` sums XZ distance. Component labels make
  unreachable checks O(1) (`ComponentState::{Exact, MaybeSplit, Stale}`); blocking edits may leave labels valid for
  reachability until `refresh_components()`.
- Perception formulas use distance/light/occlusion closures; hearing falloff is squared normalised distance, with
  awareness stored per target and a general meter. All randomness uses `nocturne_core::Rng`.

### Costs

- `nocturne_ai` `nav_perf` test measured: 1025x1025 = 1,050,625 cells build 102 ms, 11.6 MB, 15 components; typical
  ~100 m paths mean 0.033 ms, worst 0.266 ms; worst across map 0.771 ms; unreachable 0.0001 ms; stamp 10x10 m box
  0.11 ms; component refresh (512x512) 3.49 ms.
- Tests: 54 passed, 2 ignored, about 0.43 s wall time (measured).
- A full grid build on the 512 m world is ~100 ms and ~12 MB, so build once at level load and update dynamically with
  `stamp_obstacle`/`refresh_components`.

### Mistakes that fail silently

- An unreachable goal without component labelling floods the 1M-cell grid for 40 to 100 ms; this was measured and
  fixed with components/`PathQueue` (`docs/guide-notes/wave3-simulation.md` line ~199, `docs/guide-notes/ai.md`).
- Blocking/unblocking obstacles via `stamp_obstacle` without refreshing components can leave `MaybeSplit`/`Stale`
  labels; trust only the documented guarantees (`crates/nocturne_ai/src/nav/mod.rs`, `docs/guide-notes/ai.md`).
- Using `nocturne_ai::bt` with a context that borrows per-tick state fails because leaf closures require `'static`;
  `kestrel_enemies` chose explicit state machines for this reason (`/data/kestrel-range/crates/kestrel_enemies/src/lib.rs` header).
- Assuming `find_path` fails hard when start/goal are blocked: it snaps within `snap_radius`; check `nearest_walkable`
  or `is_walkable` explicitly (`crates/nocturne_ai/src/nav/mod.rs`).
- `PathFollower` outputs a target/status and never moves the agent; steering/motion is the caller's job
  (`docs/guide-notes/ai.md`).

---

## nocturne_asset

### What it does

Imports binary glTF 2.0 (`.glb`) models made outside the engine: bounds-checked container/JSON parsing, accessors
(all component types, normalised, byte stride, sparse, missing buffer views), triangle primitives (list/strip/fan),
node hierarchy transforms, smooth normals/tangents computed when absent, PBR metallic-roughness factors and textures,
PNG image decoding, and mesh hygiene (drop degenerate triangles, renormalise). Also provides mesh/texture helpers and
parsers for bundled weapon metadata JSON files.

### What it does not do

No `.gltf` + external `.bin` loading, no JPEG textures, no animation/skinning/morph targets, no `doubleSided` import,
no streaming/async loading and no level/material database. `translucent` is only a flag; rendering glass is not done
here. It does not upload to the GPU (`nocturne_render` does) and does not attach weapon textures automatically unless you
call `attach_png_set`/`attach_texture_set`.

### Types and functions

| Name | Signature | When to use |
|---|---|---|
| `load_glb_file` | `pub fn load_glb_file(path: &std::path::Path) -> Result<ImportedModel, AssetError>` | Load a `.glb` from disk, resolving relative image URIs next to the file. |
| `load_glb` | `pub fn load_glb(name: &str, bytes: &[u8]) -> Result<ImportedModel, AssetError>` | Load a `.glb` already in memory. |
| `ImportedModel` | `pub struct ImportedModel` | Loaded model: `name`, `parts`, `materials`, `warnings`. |
| `ImportedPart` | `pub struct ImportedPart` | One drawable primitive: `name`, `mesh: MeshData`, `material` index, `local` transform. |
| `ImportedMaterial` | `pub struct ImportedMaterial` | PBR factors, optional albedo/normal/ORM textures, `translucent` flag. |
| `triangle_count` | `pub fn triangle_count(model: &ImportedModel) -> usize` | Total triangles over all parts. |
| `triangle_report` | `pub fn triangle_report(model: &ImportedModel) -> Vec<(String, usize)>` | Per-part triangle counts for inspection/validation. |
| `model_bounds` | `pub fn model_bounds(model: &ImportedModel) -> Aabb` | Bounding box in the model's local space. |
| `attach_png_set` | `pub fn attach_png_set(model: &mut ImportedModel, dir: &std::path::Path, stem: &str) -> Result<(), AssetError>` | Attach `<stem>_albedo.png`, `<stem>_normal.png`, `<stem>_orm.png` to every material. |
| `parse_parts_json` | `pub fn parse_parts_json(text: &str) -> Result<PartsMap, AssetError>` | Parse weapon moving-part metadata (pivots, travel, sockets). |
| `parse_materials_json` | `pub fn parse_materials_json(text: &str) -> Result<WeaponMeta, AssetError>` | Parse weapon material marker JSON. |
| `load_png_file` | `pub fn load_png_file(path: &std::path::Path, srgb: bool) -> Result<TextureData, AssetError>` | Decode a standalone PNG as sRGB (albedo) or linear `TextureData`. |

### Minimal working example

```rust
pub fn run() -> Result<LoadModelResult, String> {
    let path = model_path();
    if !path.exists() {
        return Err(format!("model not found at {}", path.display()));
    }
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let model = load_glb_file(&path).map_err(|e| format!("load {}: {e}", path.display()))?;
    if model.parts.is_empty() {
        return Err("model has no parts".into());
    }
    let parts = model
        .parts
        .iter()
        .map(|p| PartInfo {
            name: p.name.clone(),
            triangles: p.mesh.triangle_count(),
            vertices: p.mesh.vertex_count(),
            material: p.material,
        })
        .collect();
```
Source: samples/src/load_model.rs

### Units and conventions

- glTF and the engine are both right-handed, +Y up, counter-clockwise front faces, so positions/winding/node transforms
  are copied unchanged. UVs have top-left origin in both; tangents follow
  `bitangent = cross(normal, tangent.xyz) * tangent.w` (glTF style, image-UP) (`crates/nocturne_asset/src/glb.rs` header).
- Texture conversion: albedo sRGB RGBA8; normal linear +Y; ORM = occlusion in r, roughness g, metallic b, height a
  (flat 0.5 when the source has no height map). glTF metallic-roughness channel order is translated by the importer.
- Measured model conventions (docs/WAVE3.md section 8): `vx9.glb` faces +X (~1.17 m along barrel axis),
  `vx9_low.glb` faces -Z with 32 named moving parts, `mk4_pistol.glb` faces -Z (~0.38 m). Files are metres, +Y up,
  translations only; `materials.json` markers are in that model frame.
- `AssetError::{Io, Format, Unsupported}` distinguishes failure kinds; non-fatal problems go into `model.warnings`.
  `clean_model` drops degenerate triangles and renormalises non-unit normals.

### Costs

- `nocturne_asset` tests: 36 passed, about 11.3 s wall time; the five weapon integration tests take 11.27 s of that
  (loading/validating glb files on this machine).
- `load_model` sample measured on `assets/props/wooden_crate_01/wooden_crate_01.glb`: 13 parts, 11 materials, 8568 triangles,
  bounds size 0.035 x 0.156 x 0.383 m, 1 warning (`nice -n 10 cargo run --release -p nocturne_samples --example load_model`).
- `vx9.glb` holds 40,790 triangles; 5 degenerate are dropped -> 40,785 (`crates/nocturne_asset/tests/props.rs`).
- The bundled weapon files load synchronously; there is no background loader (guide notes `docs/guide-notes/wave3-asset-import.md`).

### Mistakes that fail silently

- Expecting embedded albedo in the bundled weapon GLBs: `mk4_pistol.glb` has no albedo textures at all (all
  `albedo: false` in the sample output); textures are attached separately with `attach_png_set`/`attach_texture_set`
  (`crates/nocturne_asset/src/ops.rs`, `docs/WAVE3.md` section 8).
- JPEG images are skipped per texture with the material field left `None`; check `albedo/normal/orm.is_some()` and
  `model.warnings` rather than assuming textures exist (`crates/nocturne_asset/src/glb.rs`).
- Ignoring `model.warnings` hides dropped degenerate triangles and out-of-range UVs (`crates/nocturne_asset/src/glb.rs`).
- Assuming `doubleSided` is honoured: it is not imported (`docs/WAVE3.md` section 8).
- Treating `translucent` as complete glass: the renderer has no transmission pass; callers decide how to draw lenses
  (`crates/nocturne_asset/src/glb.rs` `ImportedMaterial`).
- Loading a relative path without resolving textures relative to the file's directory makes URI images fail
  (`load_glb_file` uses the file's parent; `load_glb` has no base directory).

---

## How Kestrel puts them together

### What it does

The Kestrel Range game composes every engine crate through one fixed-step, one-way data flow (docs/WAVE3.md section 3):

1. **Input**: the shell (`/data/kestrel-range/crates/kestrel/src/input.rs`, `/data/kestrel-range/crates/kestrel/src/game.rs`) accumulates keyboard/mouse state
   into `PlayerInput` (held/pressed edge buttons, look delta, move axis) and `SandboxCmd` list.
2. **Simulation tick**: `nocturne_core::FixedStep` issues 60 Hz ticks. Each tick calls
   `kestrel_sim::World::tick(&PlayerInput, &[SandboxCmd], &mut Vec<GameEvent>)`. Inside the tick, `kestrel_sim` owns
   the physics world, player, weapons, props and a `nocturne_ai::nav::NavGrid`, and ticks `kestrel_enemies::EnemySystem`
   through the `EnemyHost` trait (`/data/kestrel-range/crates/kestrel_proto/src/lib.rs`, implemented in `/data/kestrel-range/crates/kestrel_sim/src/host.rs`).
3. **Snapshot**: `World::snapshot(&mut Snapshot)` produces the full drawable/audible state (`PlayerView`,
   `EntityView` list with current and previous poses, `LightView`, `BeamView`, `HudView`, `SimStats`, wind, time).
   Events carry everything needed to present them; presentation and sound never query the sim.
4. **Presentation**: `kestrel_present::Presenter::on_events(events, &snapshot)` once per tick, then once per render
   frame `update(dt, &camera, &snapshot)`, then `particles()`, `decals()`, `lights(&mut out)` and `hud(...)` into a
   `UiDrawList`. The shell maps snapshot entities and the first-person viewmodel to `MeshInstance`s, interpolating
   `prev_pos/prev_rot` by the fixed-step alpha, and calls `nocturne_render::Renderer::render` (or `render_to_rgba8` in
   headless modes) with the `RenderFrame`.
5. **Sound**: `kestrel_sound::SoundDirector::on_events(events, &snapshot)` once per tick and `update(&snapshot, dt)`
   once per frame with REAL frame time; it drives `nocturne_audio::AudioEngine` (voices, loops, listener, music).
   `SoundDirector::new` builds the whole `SoundBank` once at startup; music starts disabled until enabled.

### What it does not do

The engine crates do not contain this loop; it lives in the `kestrel*` crates and must be reproduced by another game.
The order above is not optional: events/snapshot have ownership rules (ids below `ENEMY_ID_BASE` belong to the sim,
machine ids at or above it; poses are final world poses with `prev_*` one tick earlier), and presentation/sound must
not query simulation state. Game-specific data such as collision layers, light unit scaling and muzzle alignment live
in the game shell.

### Seam types and call order

| Name | Signature | When to use |
|---|---|---|
| `World::tick` | `pub fn tick(&mut self, input: &PlayerInput, cmds: &[SandboxCmd], events: &mut Vec<GameEvent>)` | Run one simulation tick and collect events. |
| `World::snapshot` | `pub fn snapshot(&self, out: &mut Snapshot)` | Produce the drawable/audible state after a tick. |
| `Presenter::on_events` | `pub fn on_events(&mut self, events: &[GameEvent], snap: &Snapshot)` | Feed one tick's events to presentation. |
| `Presenter::update` | `pub fn update(&mut self, dt: f32, _camera: &Camera, snap: &Snapshot)` | Advance effects once per render frame. |
| `SoundDirector::on_events` | `pub fn on_events(&mut self, events: &[GameEvent], snap: &Snapshot)` | Feed one tick's events to sound. |
| `SoundDirector::update` | `pub fn update(&mut self, snap: &Snapshot, dt: f32)` | Advance listener/loops/mix per render frame (real dt). |
| `EnemySystem::tick` | `pub fn tick(&mut self, host: &mut dyn EnemyHost, dt: f32)` | Advance machines inside the sim tick. |
| `FixedStep` | `pub struct FixedStep` | Convert frame deltas into fixed 60 Hz ticks + interpolation alpha. |
| `Snapshot` | `pub struct Snapshot` | Contract between sim and presentation/sound. |
| `GameEvent` | `pub enum GameEvent` | Contract for one-tick events carrying all presentation/sound data. |
| `EnemyHost` | `pub trait EnemyHost` | World access trait machines use; implement it in your sim. |
| `PlayerInput` | `pub struct PlayerInput` | Per-tick player intent handed from the shell to `World::tick`. |

### Minimal working example

```rust
    for tick in 1..=TICKS {
        // Scripted input: walk straight, turn left for 1 s, turn right for 1 s.
        let speed = if tick <= 120 { 3.0 } else { 2.5 };
        let forward = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
        let desired_xz = forward * (speed * SIM_DT);
        vy -= 9.81 * SIM_DT;
        let desired = desired_xz + Vec3::Y * (vy * SIM_DT);
        controller.move_and_slide(&mut world, &mut player, desired, SIM_DT);
        if player.grounded && vy < 0.0 {
            vy = 0.0;
        }
        if (61..=120).contains(&tick) {
            yaw += 0.8 * SIM_DT;
        } else if tick > 120 {
            yaw -= 1.6 * SIM_DT;
        }
        world.step(SIM_DT);
```
Source: samples/src/mini_game.rs

```rust
            let frame = RenderFrame {
                camera,
                time: tick as f32 * SIM_DT,
                dt: SIM_DT,
                env,
                instances: &instances,
                lights: &lights,
                particles: &[],
                decals: &[],
                lines: &[],
                ui: &ui,
                water: &[],
                grass: None,
                impostors: &[],
            };
            let (px, stats) = renderer.render_to_rgba8_with_stats(&frame);
```
Source: samples/src/mini_game.rs

### Units and conventions

- Simulation runs at fixed 60 Hz (`nocturne_core::SIM_HZ` = 60, `SIM_DT` = 1/60 s); rendering runs free and interpolates
  previous/current transforms by `FixedStep` alpha. Nothing in sim code reads wall-clock time.
- Sim ids are below `ENEMY_ID_BASE`; machine ids are at or above it (one id per machine shared by its parts).
  `EntityView::pos/rot` is the final world pose of that mesh; `prev_*` is one tick earlier (teleport/spawn sets prev = current).
- Light units: `LightView::intensity` and `Presenter::lights` are kilocandela (yard floodlight ~3.4 kcd, strong
  flashlight 5 to 12 kcd, muzzle flash 20 to 60 kcd for 1 to 2 frames, grenade 300+ kcd decaying over 0.2 s);
  `EntityView::emissive` is kilonits (lamp lens 5 to 20) (`docs/WAVE3.md` section 3).
- Determinism: sim and machines use only `nocturne_core::Rng` seeded from the world seed, never wall-clock time, never
  `HashMap` iteration order. Same seed + same inputs => identical snapshots (there is a test).
- Time of day and time scale are owned by the sim and read from the snapshot by the shell; default day rate is frozen
  at 17.5 h unless changed via sandbox commands (`docs/WAVE3.md` section 7).

### Costs

- `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` measured: `avg_tick_ms` 0.1310,
  `p99_tick_ms` 0.5962, `worst_tick_ms` 2.5089, `avg_physics_ms` 0.0272, `avg_enemies_ms` 0.0900, bodies 114,
  awake_final 2, kills 3, damage_taken 54.0, `failures: []` (exit 0).
- Kestrel bench at 1280x800 High, tex 256 (`--bench --seconds 4`): 240 frames, avg frame 15.11 ms, avg fps 66.18,
  GPU avg 12.38 ms, p95 14.41 ms, render CPU avg 1.53 ms, sim avg 0.36 ms, 569 draw calls, 1.91 M triangles.
- `kestrel_sim` tests: 63 passed, 3 ignored, about 11.1 s; `kestrel` tests: 58 passed, about 3.3 s; `kestrel_enemies`
  tests: 20 passed, about 4.5 s; `kestrel_present`: 23 passed, about 2.6 s; `kestrel_sound`: 14 passed, about 8.9 s.
- Sim tick budget is 4 ms (`docs/ARCHITECTURE.md` section 6); measured tick average is well below it on this machine.

### Mistakes that fail silently

- `PlayerInput.pressed` must carry real rising edges; sim code relies on it for jumps/fire (`docs/WAVE3.md` section 8,
  `/data/kestrel-range/crates/kestrel/src/input.rs`).
- Not uploading `Presenter::font_atlas()` with `Renderer::set_ui_font_atlas` once at startup makes HUD text draw blank
  (`docs/WAVE3.md` section 8, `/data/kestrel-range/crates/kestrel_present/src/lib.rs`).
- Music is silent until `director.music().set_enabled(true)` is called (`docs/WAVE3.md` section 8).
- Passing scaled sim time to `SoundDirector::update` instead of REAL frame time breaks music/loops during slow motion
  (`docs/WAVE3.md` section 8).
- Forgetting to copy `snap.wind` into `Environment::wind` desynchronises foliage, smoke and dust
  (`docs/WAVE3.md` sections 8 and 11).
- `SoundDirector::new` is slow (builds the bank); call once at startup, not per frame or respawn
  (`docs/WAVE3.md` section 8).
- Using the sim's raw muzzle position for effects in the game shell leaves the muzzle off-screen; the shell rewrites
  `WeaponFired.muzzle` and player tracers to the on-screen viewmodel barrel tip (`docs/WAVE3.md` section 8).
- Calling `Presenter::set_prop_catalog` never leaves the Fabricator menu with placeholder labels/wrong row count past
  10 rows (`docs/WAVE3.md` section 8).

---

## Gaps

What an agent building a different game (a driving game, a top-down game, a new FPS) would find missing or would have
to copy out of the `kestrel_*` crates because it is not in the engine yet:

1. **No engine game loop / window shell.** The real-time loop, fixed-step accumulator wiring, input accumulation,
   render interpolation and winit window bootstrap live only in `/data/kestrel-range/crates/kestrel/src/game.rs`,
   `/data/kestrel-range/crates/kestrel/src/app.rs`, `/data/kestrel-range/crates/kestrel/src/input.rs` and `/data/kestrel-range/crates/kestrel/src/interp.rs`; `nocturne_lab` has a
   second copy in `tools/lab/src/app.rs`. A new game must copy and adapt these (~500 lines) or build its own
   loop around `nocturne_core::FixedStep` and `nocturne_render::Renderer`.
2. **No engine scene/entity/asset manager.** Mapping a `LevelDesc` or arbitrary content to GPU meshes, materials and
   per-frame `MeshInstance` lists is game code in `/data/kestrel-range/crates/kestrel/src/scene.rs` and `/data/kestrel-range/crates/kestrel/src/assets.rs`;
   `nocturne_core` has no entity registry or scene graph, and asset path resolution (`KESTREL_ASSETS`) is in
   `/data/kestrel-range/crates/kestrel/src/assets.rs`. A driving game would duplicate this upload/instance bookkeeping.
3. **No generic save/load or serialization utilities.** Save/load is a hand-written byte format in
   `/data/kestrel-range/crates/kestrel_sim/src/save.rs` tied to `kestrel_sim` state; `nocturne_core` types have no versioned serialization
   helpers. Any other game reimplements snapshot/save plumbing.
4. **No joints, vehicles or wheel constraints in physics.** `crates/nocturne_physics/src/world.rs` and
   `crates/nocturne_physics/src/shape.rs` provide only boxes, spheres, capsules, static OBBs and a heightfield; there are
   no hinge/distance/ball joints, springs, motorized wheels or raycast-vehicle helpers. A driving game cannot hinge a
   door or build a wheeled chassis from public APIs.
5. **No character body controller beyond a kinematic capsule.** `crates/nocturne_physics/src/character.rs` gives
   `move_and_slide`/`can_stand` only; stance, crouch, step logic and FPS movement tuning live in
   `/data/kestrel-range/crates/kestrel_sim/src/player.rs`. A third-person or driving game must write its own motion integration.
6. **No UI/HUD framework in the engine.** Immediate-mode drawing, the SDF font atlas, HUD layout and menu widgets are
   in `/data/kestrel-range/crates/kestrel_present/src/draw.rs`, `/data/kestrel-range/crates/kestrel_present/src/font.rs`, `/data/kestrel-range/crates/kestrel_present/src/hud.rs`
   and `/data/kestrel-range/crates/kestrel_present/src/menu.rs`; `nocturne_render` only consumes a `UiDrawList`. A new game either depends on
   the game crate or copies the UI toolkit.
7. **No generic sound-event director.** Event-to-sound mapping, loop tracking, combat ducking and enclosure estimation
   live in `/data/kestrel-range/crates/kestrel_sound/src/director.rs`, `/data/kestrel-range/crates/kestrel_sound/src/map.rs` and
   `/data/kestrel-range/crates/kestrel_sound/src/mix.rs` and are keyed to `GameEvent`/`Snapshot`. `nocturne_audio` is only the mixer/synth; a
   new game must write its own director or copy this one.
8. **No engine AI agent component.** `kestrel_proto::EnemyHost` and the three machine state machines in
   `/data/kestrel-range/crates/kestrel_enemies/src/lib.rs` (and `src/wasp.rs`, `src/tick.rs`, `src/sentry.rs`) are game-specific;
   `nocturne_ai` provides only utilities. There is no reusable "enemy with health/perception/behaviour/animation" piece or
   a working behaviour-tree example tied to physics/nav; machine state saving is also absent (`docs/WAVE3.md`).
9. **No model animation, skinning or rig pipeline.** `crates/nocturne_asset/src/glb.rs` ignores glTF animations, skins
   and morph targets; `crates/nocturne_procgen/src/meshkit/part.rs` builds static assemblies only. All weapon/enemy
   procedural animation is hand-written in `/data/kestrel-range/crates/kestrel/src/viewmodel.rs` and `/data/kestrel-range/crates/kestrel_enemies/src/tick.rs`;
   a character or vehicle game has nothing to drive a rig.
10. **No window/surface abstraction in the renderer.** `crates/nocturne_render/src/gpu.rs` creates instances/devices and
    `crates/nocturne_render/src/renderer.rs` renders into a view, but surface creation, swapchain configuration, resize and
    focus handling are duplicated in `/data/kestrel-range/crates/kestrel/src/app.rs` and `tools/lab/src/app.rs`.
11. **No engine-level physics/nav/level integration.** Wiring a `LevelDesc` heightfield into `nocturne_physics` statics,
    building `nocturne_ai::nav::NavGrid`, refreshing it as props move, and implementing `EnemyHost` all live in
    `/data/kestrel-range/crates/kestrel_sim/src/core.rs`, `/data/kestrel-range/crates/kestrel_sim/src/host.rs` and `/data/kestrel-range/crates/kestrel_sim/src/testkit.rs`. A
    different map needs this glue copied; there is no `EngineWorld` helper.
12. **Game content is Kestrel-specific, engine tools are generic.** `nocturne_procgen` provides only generic noise,
    terrain, scatter, mesh primitives/assembly builder, texture-synthesis kit and the `LevelDesc` contract; the Kestrel
    proving-ground layout (`/data/kestrel-range/crates/kestrel_content/src/level/world.rs`), 31 material recipes
    (`/data/kestrel-range/crates/kestrel_content/src/materials/recipes.rs`) and themed mesh kit
    (`/data/kestrel-range/crates/kestrel_content/src/kit/`) live in the game crate. A different game reuses the engine tools
    and authors its own level builder, props and materials.
13. **No reusable camera controllers.** `/data/kestrel-range/crates/kestrel/src/camera_fx.rs`, `/data/kestrel-range/crates/kestrel/src/freecam.rs` and
    `tools/lab/src/camera.rs` contain first-person/spring/fly camera code; the engine has no camera component or
    third-person/top-down/vehicle camera. Every new game copies and rewrites camera behavior.
14. **No engine input crate and no shared input mapping.** Key/mouse handling is winit-specific and duplicated between
    `/data/kestrel-range/crates/kestrel/src/input.rs` and `tools/lab/src/input.rs`; a top-down game or gamepad-driven driving game
    has no engine input abstraction to build on.
15. **No automatic LOD generation or async asset pipeline.** LODs are prebuilt during level generation in
    `/data/kestrel-range/crates/kestrel_content/src/level/builder.rs` and selected by `crates/nocturne_render/src/lod.rs`; imported models are
    loaded synchronously in `crates/nocturne_asset/src/glb.rs` with no LOD builder or background loading. A driving game
    with car models must generate LODs offline or extend the importer.

---

## Wave 5 & Wave 6 Engine Additions (Public API Quick Reference)

Many gaps listed in the Wave 3 baseline above have since been filled by Wave 5 and Wave 6 crates. New games
should depend on the single facade crate **`nocturne`** (`path = "/data/nocturne/crates/nocturne"`), which
re-exports every subsystem (`nocturne::{core, world, physics, audio, procgen, ai, render, asset, ui, gameplay, terrain, foliage, platform, app, cloth, fracture, vehicle}`) plus `nocturne::prelude::*`.

| Subsystem | Key Public Entry Points | Documentation |
|---|---|---|
| Facade & Game Loop | `nocturne::Game`, `nocturne::prelude::*`, `nocturne_app::App`, `nocturne_platform` | `crates/nocturne/README.md`, `crates/nocturne_app/README.md` |
| World & Seasons/Weather | `nocturne_world::{World, CommandBus, environment::{EnvironmentController, Season, ClimateProfile, WeatherPreset, WorldEnvironmentSnapshot}}` | `crates/nocturne_world/README.md` |
| Renderer Weather & Tracks | `Renderer::{set_weather, set_season_tint, set_shelter_boxes, stamp_ground_track}`, `WeatherState`, `WeatherPreset`, `GroundTrackStamp`, verified WGSL stdlib in `shaders/lib/` | `crates/nocturne_render/README.md`, `docs/SHADER_SKILL.md` |
| Physics (Rapier Backend) | `PhysicsWorld::{add_static_shape, add_joint}`, `Shape::{convex_hull, trimesh, compound}`, `JointDesc::{Spherical, Revolute, Prismatic, Spring}` | `crates/nocturne_physics/README.md` |
| Procedural PBR, WFC & Settlements | `nocturne_procgen::texgen::materials` (24 tileable PBR presets + `apply_weathering`), `wfc3d::WfcSolver3D`, `building::{generate_building, BuildingSpec, DoorSpec}`, `interior::populate_room`, `settlement::{generate_settlement, SettlementSpec}` | `crates/nocturne_procgen/README.md` |
| Hybrid Cloth | `nocturne_cloth::{ClothWorld, ClothBackend::{XpbdFast, NeDoHero}, ClothMaterial, BodySdf, WindField}` | `crates/nocturne_cloth/README.md` |
| Structural Destruction | `nocturne_fracture::{FractureStructure, fracture_mesh, fracture_hollow_box, fracture_concave_mesh, FractureOptions, FractureMode}` | `crates/nocturne_fracture/README.md` |
| Realistic Vehicles | `nocturne_vehicle::{Vehicle, VehicleDesc::{offroad_truck, rally_coupe, buggy}, AssistConfig, VehicleCameraRig, VehicleInput}` | `crates/nocturne_vehicle/README.md` |
| Spatial Acoustics | `nocturne_audio::{AcousticScene, AcousticSolver, AcousticMaterial, AcousticPortal, AcousticMixerBridge}`, `AudioEngine::{set_voice_propagation, set_room_acoustics}` | `crates/nocturne_audio/README.md` |
| Physical Presence & Armor | `nocturne_gameplay::{WeaponObstructionSolver, LeanController, BodyPresenceRig, FootIkSolver, HitboxRig, ProjectileSpec, ArmorMaterial, ImpactOutcome}` | `crates/nocturne_gameplay/README.md` |
| Terrain, Foliage & Tiled Nav | `nocturne_terrain::WorldTerrain`, `nocturne_foliage::FoliageBlueprint`, `nocturne_ai::nav::TiledNavGrid` | `crates/nocturne_terrain/README.md`, `crates/nocturne_foliage/README.md`, `crates/nocturne_ai/README.md` |
