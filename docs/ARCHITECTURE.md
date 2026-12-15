# KESTREL RANGE on the Kiln engine: architecture contract

This file is the contract every contributor builds against. If code and this file disagree, fix the code
or raise it with the orchestrator; do not silently diverge.

## 1. What we are building

**Kestrel Range** is a sandbox first-person shooter. The player is alone on an abandoned automated
weapons proving ground on a high-desert mesa at golden hour. The range's machines still run: hover
drones patrol, walkers hunt, turrets scan. There is no win state. The fun is the toybox: shoot, throw,
blow up, stack, spawn, change the time of day, and fight whatever you spawn.

**Kiln** is the engine underneath, written from scratch in Rust for this game.

Experiment goals (in priority order):
1. The best graphics this machine can hold at **45 to 60 FPS at 1920x1200** (Intel Arc 140V integrated GPU,
   Vulkan 1.4 via Mesa, 8 cores, shared memory). Dynamic resolution and quality tiers are allowed and expected.
2. Real physics, game feel, AI, and audio, all implemented here (no middleware).
3. Measure how much the Blueprint Bin guides at `/data/blueprintbin/library` actually help. See section 9.

### From-scratch rule
- Third-party crates allowed: `wgpu` (GPU API), `winit` (window/input), `cpal` (audio device), `glam` (vector math),
  `bytemuck`, `pollster`, `png`. Nothing else without the orchestrator's approval. No physics, audio-engine, noise,
  ECS, UI, font, image or asset crates.
- No asset files. Every mesh, texture, font glyph and sound is generated in code at startup.
- Do not read or copy from `/data/stealth-game`, `/data/stealth-game-characters`, `/data/jungle-test`,
  `/data/gamedev`, or any other existing project. The only reference material is the guide library.
- Guides describe mechanisms; they contain no code. Write original code. Do not fetch upstream repos to copy code.

### Visual fidelity bar (from the user, non-negotiable)
The end goal is a **high-detail, high-fidelity, scalable** game. **Nothing cartoonish, nothing cardboard.**
The look is grounded, photoreal-leaning hard-surface realism: real-world dimensions, muted physically plausible
colours, weathering that follows physical logic (edges chip, cavities collect dust, water streaks run downward).
- No bare boxes or flat untextured faces anywhere the player can see. Every hard edge is bevelled so it catches light.
  Detail is modelled, not implied: panel seams, bolts, ribs, vents, hinges, handles, weld beads, cable runs, brackets.
- No toy proportions, no chunky oversized features, no saturated primary colours, no uniform clean surfaces.
- Materials carry detail at three scales (macro variation across metres, meso features, micro grain) and a usable
  height channel (ORM alpha) for parallax. Textures default to 1024 and must hold up at 2048 for hero surfaces.
- Lighting must ground objects: contact shadows / AO where things meet, no floating or flat-lit props.
- Scalable means two things: (1) quality scales across hardware through presets, dynamic resolution and mesh LODs
  (kit functions take a detail level; the renderer selects LODs by screen size), and (2) content scales: more
  level, more entities and more materials can be added without re-architecting.
- If a piece cannot reach this bar procedurally, say so plainly in your report rather than shipping a placeholder as final.

## 2. Workspace

```
crates/kiln_core      shared contract types (math re-export, Transform, Aabb, Obb, Ray, Heightfield, MeshData,
                      TextureData, Rng, SurfaceKind) + time/profiler/jobs utilities
crates/kiln_physics   rigid bodies, collision, solver, queries, character controller   (pure CPU, no GPU)
crates/kiln_audio     mixer, synthesis, spatialisation, adaptive music                 (cpal only at the device edge)
crates/kiln_procgen   noise, terrain + erosion, mesh kit, procedural textures, scatter, level layout (pure CPU)
crates/kiln_ai        nav grid + pathfinding, perception, behaviour trees, steering     (pure CPU, engine-agnostic)
crates/kiln_render    wgpu renderer: takes a RenderFrame description, draws it
crates/kestrel        the game binary: window, input, world glue, player, weapons, enemies, sandbox, HUD, test modes
```

Dependency direction: `kestrel` -> everything; every `kiln_*` -> `kiln_core` only. `kiln_*` crates never depend on
each other (shared types live in `kiln_core`).

Build: **always `--release`** (one profile, shared `target/`). Several agents may build at once; cargo will print
"Blocking waiting for file lock", which is normal, just wait. If a build fails in a file you do not own, another agent is
mid-edit: wait 60 to 90 s and retry (up to ~5 times) before reporting it; never "fix" files you do not own.

## 3. Conventions

- Right-handed, **+Y up, -Z forward**, +X right. Metres, seconds, kilograms, radians. Gravity (0, -9.81, 0) (game may use -14 for snappier jumps on the player only).
- Quaternions are `glam::Quat`; transforms are `kiln_core::Transform` (T*R*S).
- Colours: linear floats in engine; `TextureData` albedo is sRGB-encoded bytes.
- Simulation is fixed-step at `kiln_core::SIM_HZ` = 60 Hz. Rendering runs free and interpolates previous/current
  transforms. Nothing in sim code may read wall-clock time.
- Determinism: all randomness flows from `kiln_core::Rng` seeds. Same seed + same inputs => same world.
- Projection: **reverse-Z, infinite far plane**, depth format `Depth32Float`, depth compare `Greater`, clear depth 0.0.
  NDC z in [0,1] (wgpu). Near plane 0.05 m.
- Scene colour is linear HDR `Rgba16Float`; only the final pass writes the display format.
- No `unsafe` except bytemuck casts and FFI-free perf code with a comment explaining why.
- Errors: engine init failures return `Result` with readable messages; per-frame code does not panic on bad input
  (clamp, skip, log once).
- Code style: small modules, doc comment at the top of each file saying what it is and which guide(s) informed it.

## 4. Shared types (kiln_core, frozen)

`Transform`, `Aabb`, `Obb`, `Ray`, `Heightfield` (regular grid, `height_at`, `normal_at`), `MeshData`
(positions/normals/tangents/uvs/colors/indices, CCW), `TextureData` (RGBA8; albedo sRGB, normal linear +Y, ORM =
occlusion/roughness/metallic/height), `Rng` (PCG32), `SurfaceKind`, `SIM_HZ`, `SIM_DT`. Read
`crates/kiln_core/src/*.rs`; they are short.

## 5. Crate contracts

Names below are the required public API. You may add to it; do not rename or change signatures without telling the
orchestrator in your final report.

### 5.1 kiln_physics

```rust
pub struct PhysicsWorld;                       // owns bodies, static colliders, heightfield, broadphase, solver
pub struct BodyHandle(u32 index, u32 generation);
pub enum Shape { Box { half: Vec3 }, Sphere { radius: f32 }, Capsule { radius: f32, half_height: f32 } } // capsule axis = local Y
pub struct BodyDesc { shape, pos: Vec3, rot: Quat, linvel, angvel, density: f32 (kg/m3) or mass override,
                      friction, restitution, surface: SurfaceKind, user: u64, can_sleep: bool,
                      gravity_scale: f32, linear_damping, angular_damping, ccd: bool, layer/mask: u32 }
pub struct Body { pos, rot, linvel, angvel, mass, inv_mass, shape, surface, user, sleeping, ... , prev_pos, prev_rot }

impl PhysicsWorld {
    pub fn new(gravity: Vec3) -> Self;
    pub fn set_heightfield(&mut self, hf: Heightfield, surface: SurfaceKind);
    pub fn add_static(&mut self, obb: Obb, surface: SurfaceKind, user: u64) -> StaticHandle;
    pub fn remove_static(&mut self, h: StaticHandle);
    pub fn add_body(&mut self, desc: BodyDesc) -> BodyHandle;
    pub fn remove_body(&mut self, h: BodyHandle);
    pub fn body(&self, h: BodyHandle) -> Option<&Body>;
    pub fn body_mut(&mut self, h: BodyHandle) -> Option<&mut Body>;   // waking is the caller's job via wake()
    pub fn bodies(&self) -> impl Iterator<Item = (BodyHandle, &Body)>;
    pub fn wake(&mut self, h: BodyHandle);
    pub fn apply_impulse(&mut self, h: BodyHandle, impulse: Vec3, world_point: Option<Vec3>);
    pub fn apply_radial_impulse(&mut self, center: Vec3, radius: f32, strength: f32) -> Vec<(BodyHandle, f32 /*falloff 0..1*/)>;
    pub fn step(&mut self, dt: f32);                                   // called once per sim tick with SIM_DT
    pub fn raycast(&self, ray: Ray, max_t: f32, filter: QueryFilter) -> Option<RayHit>;
    pub fn sphere_cast(&self, origin: Vec3, radius: f32, dir: Vec3, max_t: f32, filter: QueryFilter) -> Option<RayHit>;
    pub fn capsule_cast(&self, ...) -> Option<RayHit>;
    pub fn overlap_sphere(&self, center: Vec3, radius: f32, filter: QueryFilter, out: &mut Vec<ColliderRef>);
    pub fn drain_contact_events(&mut self, out: &mut Vec<ContactEvent>); // new/strong impacts this step, for audio + FX
    pub fn stats(&self) -> PhysicsStats;                                // body count, awake, contacts, islands, step ms
}
pub enum ColliderRef { Terrain, Static(StaticHandle), Body(BodyHandle) }
pub struct RayHit { t: f32, point: Vec3, normal: Vec3, collider: ColliderRef, surface: SurfaceKind, user: u64 }
pub struct ContactEvent { a: ColliderRef, b: ColliderRef, point, normal, impulse: f32, rel_speed: f32, surface_a, surface_b }
pub struct QueryFilter { mask: u32, exclude_body: Option<BodyHandle>, include_statics: bool, include_bodies: bool }

// Kinematic first-person capsule. Not a rigid body; it pushes bodies by impulses.
pub struct CharacterController { radius, half_height, step_height, max_slope_deg, skin, snap_to_ground, ... }
pub struct CharacterState { pos: Vec3 /* capsule centre */, grounded: bool, ground_normal: Vec3, ground_surface: SurfaceKind,
                            ground_body: Option<BodyHandle>, hit_ceiling: bool, hit_wall: Option<Vec3> }
impl CharacterController {
    pub fn move_and_slide(&self, world: &mut PhysicsWorld, state: &mut CharacterState, desired_delta: Vec3, dt: f32);
    pub fn can_stand(&self, world: &PhysicsWorld, pos: Vec3, half_height: f32) -> bool; // for un-crouch
}
```
Optional, later: joints (distance, ball, hinge), convex pieces for fracture.

### 5.2 kiln_audio

```rust
pub struct AudioEngine;      // control side (game thread). Real-time side runs in the cpal callback, no allocation or locks there.
impl AudioEngine {
    pub fn start() -> Self;                         // opens the default device; falls back to a silent null device, never panics
    pub fn offline(sample_rate: u32) -> Self;       // no device; pull samples with render()
    pub fn render(&mut self, frames: usize) -> Vec<f32>;   // interleaved stereo, offline only (tests, WAV dumps)
    pub fn sample_rate(&self) -> u32;
    pub fn register(&mut self, buf: SoundBuffer) -> SoundId;
    pub fn play(&mut self, sound: SoundId, p: PlayParams) -> VoiceHandle;
    pub fn stop(&mut self, v: VoiceHandle, fade_s: f32);
    pub fn set_voice(&mut self, v: VoiceHandle, update: VoiceUpdate);   // gain, pitch, position, velocity, occlusion
    pub fn set_listener(&mut self, pos: Vec3, forward: Vec3, up: Vec3, vel: Vec3);
    pub fn set_bus_gain(&mut self, bus: Bus, gain: f32, fade_s: f32);
    pub fn set_environment(&mut self, env: AcousticEnv);  // reverb send/time, outdoor vs enclosed
    pub fn set_time_scale(&mut self, scale: f32);         // slow-mo pitches SFX down
    pub fn music(&mut self) -> &mut MusicDirector;        // set_intensity(0..1), set_enabled, stinger(kind)
    pub fn stats(&self) -> AudioStats;                    // active voices, virtual voices, peak, clipped, callback ms
}
pub enum Bus { Master, Sfx, Weapons, Ambience, Music, Ui }
pub struct PlayParams { bus, gain, pitch, looped, spatial: Option<Spatial { pos, vel, min_dist, max_dist, rolloff }>,
                        priority: u8, occlusion: f32, reverb_send: f32, start_delay_s: f32, seed: u32 }
pub struct SoundBuffer { sample_rate: u32, channels: u8, samples: Vec<f32> }

pub mod synth { /* every sound in the game, as functions (seed, params) -> SoundBuffer, plus the DSP building blocks */ }
pub enum SoundKind { RifleShot, ShotgunShot, LauncherThump, Explosion, GravGrab, GravThrow, GravHumLoop, DryFire, Reload,
                     Impact(SurfaceKind), BulletWhiz, Footstep(SurfaceKind), Jump, Land(SurfaceKind), Slide,
                     DroneHumLoop, DroneAlert, DroneShot, DroneDeath, WalkerStep, WalkerServo, WalkerAlert, TurretScanLoop, TurretShot,
                     PropCollide(SurfaceKind), CrateBreak, UiClick, UiOpen, UiDeny, Spawn, Pickup, Hurt, ShieldBreak, ShieldRecharge,
                     WindLoop, RangeHumLoop, Hitmarker, Kill }
pub struct SoundBank; impl SoundBank { pub fn generate(engine: &mut AudioEngine, seed: u64) -> Self; pub fn id(&self, kind: SoundKind, variant: u32) -> SoundId; }
pub fn write_wav(path, sample_rate, channels, samples: &[f32]) -> io::Result<()>;
```

### 5.3 kiln_procgen

```rust
pub mod noise;      // own implementations: value/gradient/simplex, fbm, ridged, worley, domain warp
pub mod terrain;    // heightfield generation + hydraulic erosion + terrain mesh chunks
pub mod meshkit;    // primitives (box, bevelled box, cylinder, cone, sphere, capsule, torus, lathe, extrude), mesh ops, the prop kit
pub mod texgen;     // procedural PBR texture sets (albedo/normal/orm)
pub mod scatter;    // Poisson-disc placement with density masks
pub mod level;      // the Kestrel Range layout

pub struct LevelGenParams { pub seed: u64, pub texture_size: u32 /*256|512|1024*/, pub terrain_samples: usize /*513*/, pub erosion_droplets: u32 }
pub fn generate_level(p: &LevelGenParams) -> LevelDesc;

pub struct LevelDesc {
    pub seed: u64,
    pub heightfield: Heightfield,
    pub meshes: Vec<NamedMesh>,                  // library; other fields index into it
    pub materials: Vec<MaterialDef>,             // library; other fields index into it
    pub statics: Vec<StaticProp>,                // terrain chunks, buildings, fixed props
    pub scatter: Vec<ScatterBatch>,              // many instances of one mesh+material (rocks, shrubs, debris), no per-instance collider
    pub prop_defs: Vec<PropDef>,                 // one per PropKind: the dynamic toybox objects
    pub dynamics: Vec<DynamicSpawn>,             // initial placements of dynamic props
    pub lights: Vec<LightDef>,
    pub player_spawn: Transform,
    pub enemy_spawns: Vec<EnemySpawn>,           // kind + position
    pub patrol_points: Vec<Vec3>,
    pub points_of_interest: Vec<(String, Vec3)>, // named places, also used for named camera views
    pub parts: PartLibrary,                      // meshes for enemies, weapons viewmodels, projectiles, debris (by name)
}
pub struct NamedMesh { pub name: String, pub mesh: MeshData }
pub struct MaterialDef { pub name: String, pub albedo: TextureData, pub normal: TextureData, pub orm: TextureData,
                         pub base_color: [f32; 4], pub roughness: f32, pub metallic: f32, pub emissive: [f32; 3],
                         pub uv_scale: f32, pub triplanar: bool, pub surface: SurfaceKind }
pub struct StaticProp { pub mesh: usize, pub material: usize, pub transform: Transform, pub colliders: Vec<Obb> /*world space*/,
                        pub surface: SurfaceKind, pub casts_shadow: bool, pub is_terrain: bool }
pub struct ScatterBatch { pub mesh: usize, pub material: usize, pub transforms: Vec<Transform>, pub casts_shadow: bool, pub wind: bool }
pub enum PropKind { WoodCrate, MetalCrate, Barrel, ExplosiveBarrel, ConcreteBlock, Tire, Plank, Sphere, Cone, Pallet, GasCanister, TargetDummy }
pub enum PropShape { Box { half: Vec3 }, Sphere { radius: f32 }, Capsule { radius: f32, half_height: f32 } }
pub struct PropDef { pub kind: PropKind, pub mesh: usize, pub material: usize, pub shape: PropShape, pub density: f32,
                     pub surface: SurfaceKind, pub health: f32, pub explosive: bool }
pub struct DynamicSpawn { pub kind: PropKind, pub transform: Transform }
pub struct LightDef { pub pos: Vec3, pub color: [f32; 3], pub intensity: f32, pub radius: f32,
                      pub spot: Option<(Vec3 /*dir*/, f32 /*inner rad*/, f32 /*outer rad*/)>, pub flicker: f32 }
pub enum EnemyKind { Drone, Walker, Turret }
pub struct EnemySpawn { pub kind: EnemyKind, pub pos: Vec3 }
```
World size: heightfield 513x513 samples at 1 m (512 m square, centred on the origin). The playable compound is the
central ~250 m; beyond it the mesa rises into cliffs that fence the player in and give the skyline shape.

### 5.4 kiln_ai

Engine-agnostic: no physics dependency. World queries come in as closures / trait objects.

```rust
pub mod nav;        // NavGrid built from Heightfield + &[Obb]; A* (+ any-angle smoothing); path corridor following
pub mod perception; // sight (range, fov, line-of-sight callback, light/visibility factor), hearing (noise events), awareness meter
pub mod bt;         // behaviour tree runtime: Sequence, Selector, Parallel, decorators, Running/Success/Failure, blackboard
pub mod steering;   // seek/arrive/flee/wander/separation/obstacle avoidance in 2D (walkers) and 3D (drones)
pub mod utility;    // small utility-score helper for picking actions/targets (optional)

pub struct NavGrid; impl NavGrid {
    pub fn build(hf: &Heightfield, obstacles: &[Obb], params: &NavParams) -> Self;   // cell 0.5 to 1 m, slope limit, agent radius/height
    pub fn find_path(&self, from: Vec3, to: Vec3, out: &mut Vec<Vec3>) -> bool;
    pub fn nearest_walkable(&self, p: Vec3, max_radius: f32) -> Option<Vec3>;
    pub fn is_walkable(&self, p: Vec3) -> bool;
    pub fn raycast_walkable(&self, from: Vec3, to: Vec3) -> bool;                    // straight-line walkability
    pub fn stamp_obstacle(&mut self, obb: &Obb, blocked: bool);                       // dynamic updates
}
pub struct NoiseEvent { pub pos: Vec3, pub loudness: f32 /* audible radius in metres */, pub kind: NoiseKind, pub time: f32 }
```

### 5.5 kiln_render

The renderer does not own the window. `kestrel` creates the surface and hands a target view per frame; headless
modes hand an offscreen texture.

```rust
pub fn create_device(compatible_surface: Option<&wgpu::Surface>) -> Result<Gpu, String>;   // Gpu { instance?, adapter, device, queue, info }
pub struct Renderer;
impl Renderer {
    pub fn new(gpu: &Gpu, output_format: wgpu::TextureFormat, width: u32, height: u32, settings: RenderSettings) -> Self;
    pub fn resize(&mut self, width: u32, height: u32);
    pub fn settings(&self) -> &RenderSettings;  pub fn set_settings(&mut self, s: RenderSettings); // applied at next frame start
    pub fn upload_mesh(&mut self, mesh: &MeshData) -> MeshId;
    pub fn create_material(&mut self, desc: &MaterialDesc) -> MaterialId;      // textures go into shared 2D array textures
    pub fn render(&mut self, frame: &RenderFrame, target: &wgpu::TextureView) -> FrameStats;
    pub fn render_to_rgba8(&mut self, frame: &RenderFrame) -> Vec<u8>;         // offscreen + readback (captures, tests)
}
pub struct RenderFrame<'a> {
    pub camera: Camera,                // pos, rot, fov_y (rad), near; previous-frame camera is tracked internally
    pub time: f32, pub dt: f32,        // render time (seconds), frame delta
    pub env: Environment,              // sun direction (towards sun), sun illuminance, cloud coverage, wind, fog density, exposure bias
    pub instances: &'a [MeshInstance], // mesh, material, transform: Mat4, prev_transform: Mat4, tint: [f32;4], emissive: f32, flags
    pub lights: &'a [Light],           // point / spot, colour, intensity, radius
    pub particles: &'a [ParticleSprite],
    pub decals: &'a [Decal],
    pub lines: &'a [DebugLine],
    pub ui: &'a UiDrawList,
}
// flags: CAST_SHADOW, VIEWMODEL (drawn with its own FOV + compressed depth so the weapon never clips into walls),
//        NO_CULL_FRUSTUM, WIND (vertex sway by vertex colour alpha), UNLIT
pub struct RenderSettings { render_scale, shadows: {size, cascades, distance}, gtao_quality, taa, bloom, clouds_quality,
                            fog_quality, ssr, sharpen, max_lights, grass_density, vsync, debug_view, ... }
pub enum QualityPreset { Low, Medium, High, Ultra }   // RenderSettings::preset(p)
pub struct FrameStats { cpu_ms, gpu_ms, per-pass cpu+gpu timings, draw_calls, triangles, instances_drawn/culled, lights }
```

Frame order (the frame "graph" is an ordered list of pass objects, each owning its pipelines and targets):
1. upload globals + cull + batch instances (per view: main camera, each shadow cascade)
2. shadow cascades -> depth array
3. depth + normal/roughness + velocity prepass (render resolution)
4. GTAO (from prepass) -> AO texture
5. light clustering (CPU froxels) -> buffers
6. atmosphere LUT upkeep
7. opaque forward PBR (HDR), depth-equal against the prepass
8. sky + clouds + aerial perspective / fog composite
9. transparents: decals, particles, tracers, debug lines
10. TAA resolve (history at render resolution)
11. bloom, auto exposure, upscale to output (when render_scale < 1), tonemap + grade, to target
12. UI overlay at output resolution

Shaders are WGSL files under `crates/kiln_render/src/shaders/`, loaded through a tiny preprocessor
(`#include "file.wgsl"`, `#define`, `#ifdef`). The forward shader calls hook functions that live in their own include
files (`sun_shadow(...)`, `eval_local_lights(...)`, `ambient_light(...)`), so each feature owner edits only their file.
`crates/kiln_render/README.md` documents bind groups, the globals struct, target formats and who owns which file.

### 5.6 kestrel (the game)

CLI modes, all must keep working (they are how the build is verified without a human):
- `kestrel` : play (window, vsync, mouse grab).
- `kestrel --capture <view>[,<view>...] [--out DIR] [--size WxH] [--warmup N] [--preset P] [--time-of-day H]`:
  headless offscreen. Build the world from the fixed seed, run N fixed sim ticks, render each named view to
  `DIR/<view>.png`, exit 0. Deterministic: same args => visually identical output.
- `kestrel --bench [--seconds S] [--size WxH] [--preset P] [--windowed]` : fly a fixed scripted camera route through
  the level with the sim running; print one JSON object: frames, avg/p50/p95/p99/max frame ms, avg fps, per-pass GPU ms,
  draw calls, triangles, settings. Offscreen by default (no window pops up); `--windowed` presents to a real window.
- `kestrel --headless-sim --ticks N [--bot]` : no GPU. Run the full game sim with a scripted bot player; print JSON stats
  (physics step ms, bodies, kills, damage taken, NaN checks). Exit non-zero on any invariant failure.
- `kestrel --list-views` prints the named camera views.

Controls: WASD move, mouse look, Space jump, Shift sprint, Ctrl crouch/slide, LMB fire, RMB alt-fire/aim, R reload,
1 to 5 or wheel weapons, E use/grab, Q spawn menu, F flashlight, T time-of-day/sandbox panel, F1 help, F2 free camera,
F3 perf overlay, F4 cycle quality preset, F5/F9 quick save/load, Esc pause.

Weapons: (1) Pulse Rifle, automatic hitscan; (2) Scattergun, 10 pellets; (3) Launcher, bouncing physics grenades;
(4) Grav Gauntlet, grab/hold/throw rigid bodies, alt-fire shockwave; (5) Fabricator, spawn/delete/freeze props and enemies.

Enemies: Wasp (hover drone, 3D steering, plasma bolts), Tick (procedural-IK walker on the nav grid, pounce/burst),
Sentry (turret, sweep + laser + burst). Killed machines break into rigid-body parts.

## 6. Performance budget (1920x1200, target 16.6 ms, hard floor 22 ms)

| stage | budget (GPU ms) |
|---|---|
| shadows (4 cascades) | 2.0 |
| prepass | 1.2 |
| GTAO | 1.5 |
| forward opaque | 4.5 |
| sky + clouds + fog | 2.0 |
| transparents | 0.7 |
| TAA | 1.0 |
| bloom + upscale + tonemap + UI | 1.6 |
| headroom | 2.1 |

CPU: sim tick <= 4 ms (physics <= 2 ms with 300 awake bodies), render submission <= 3 ms, audio callback < 20% of its period.
Dynamic resolution (render_scale 0.6 to 1.0) holds the frame rate when the budget is blown.

## 7. Verification

Nobody is watching a screen while this is built. Every feature must be checkable from the command line:
unit tests for pure crates (`cargo test --release -p <crate>`), PNG captures for rendering (look at them with the
Read tool; do not claim something looks right without opening the image), JSON from `--bench` for performance, WAV dumps
plus numeric analysis (RMS, peak, spectral centroid, clipping count) for audio, and `--headless-sim` for gameplay.

## 8. File ownership

Each task brief names the files/directories its agent owns. Stay inside them. If you need a change elsewhere, make the
smallest additive edit possible and list it in your final report; if it is not small, stop and report instead.

## 9. Guide notes (required from every agent)

The user wants to know how much the Blueprint Bin guides help. For every guide you open, record an honest entry in
`docs/guide-notes/<your-area>.md` (create it; one file per agent/area):

```
## <guide id> (path)
- Used for: <what you built from it, with file:line pointers into this repo>
- Adopted: <specific mechanisms / constants / data layouts / test cases you took from it>
- Not used / wrong / missing: <what you ignored and why; anything unclear, wrong for our stack, or absent>
- Helpfulness: <0-5> (0 = useless or misleading, 3 = decent orientation, 5 = I could not have done this as well without it)
- Counterfactual: <what you would have built from your own knowledge without the guide, and how it would differ>
```
Be candid. A guide that only confirmed what you already knew is a 1 or 2, and say so. Do not inflate. Also note anything you
needed that no guide covered.
