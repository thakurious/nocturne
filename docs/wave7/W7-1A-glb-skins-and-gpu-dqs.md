# W7-1A: GLB Skins & Clips Importer (`nocturne_asset`) + GPU Dual-Quaternion Skinning (`nocturne_render`)

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_asset/src/**`, `crates/nocturne_asset/tests/**`, `crates/nocturne_asset/README.md`
  - `crates/nocturne_render/src/**`, `crates/nocturne_render/tests/**`, `crates/nocturne_render/README.md`
- **DO NOT touch:** `Cargo.toml`, `Cargo.lock`, `crates/nocturne_core/**`, `crates/nocturne_rig/**`, `crates/nocturne_procgen/**`, `crates/nocturne_anim/**`, `docs/**`, `tools/**`, or `/data/kestrel-range/**`.
- **Rules:** `0` compiler warnings, `0` `unsafe`, `0` wgpu validation errors, **100% backwards-compatible** with `/data/kestrel-range` and all existing `nocturne_render` / `nocturne_asset` tests, `nice -n 10` on all commands, wrap EVERY GPU run with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.

---

## 1. Objective

Deliver production-grade glTF 2.0 skeletal skin/animation importing in `nocturne_asset` and **GPU Dual-Quaternion Skinning (DQS)** in `nocturne_render` with:
- **Zero candy-wrapper volume collapse** (shortest-path hemisphere-aligned dual-quaternion blending across up to 4 bone influences per vertex),
- **Exact per-vertex skinned motion vectors** (current + previous frame bone dual-quaternion palettes in prepass → **zero TAA ghosting** on fast spinning swords and leaping creatures!),
- **Real-time skinned shadows** in cascaded shadow maps (`shadow_depth`),
- **Additive/emissive sword & claw ribbon trail rendering** (`TrailVertex` / `TrailDraw` helper or clean additive ribbon path so combat blade arcs shine crisply with zero z-fighting!),
- **Zero performance regression** for static scenes and **`< 0.6 ms` GPU** overhead for 2×30K-tri hero characters + 10 skinned background enemies at 1920×1200 High.

---

## 2. Deliverables

### 2.1 `nocturne_asset` — glTF 2.0 Skins, Weights, Clips & Sockets
Additively extend `crates/nocturne_asset/src/glb.rs` (zero breaking changes to existing `ImportedModel` / `ImportedPart` callers!):
- `SkinVertexData`: `joints: Vec<[u16; 4]>`, `weights: Vec<[f32; 4]>` (parsed from glTF `JOINTS_0` `u8`/`u16` and `WEIGHTS_0` `f32`/`u8`/`u16` normalized so weights sum to `1.0`!).
- Add `pub skin_index: Option<usize>` and `pub skin_data: Option<SkinVertexData>` to `ImportedPart` (default `None` for static meshes).
- `ImportedJoint`: `name: String`, `node_index: usize`, `parent: Option<usize>`, `bind_local: Transform`, `inverse_bind: Mat4`.
- `ImportedSkin`: `name: String`, `joints: Vec<ImportedJoint>`, `sockets: Vec<ImportedSocket>` (parsed from glTF node `extras.nocturne_socket` or empty child nodes attached to joints!).
- `ImportedChannelTarget`: `Translation(Vec<[f32; 3]>)`, `Rotation(Vec<[f32; 4]>)`, `Scale(Vec<[f32; 3]>)`.
- `ImportedInterpolation`: `Step`, `Linear`, `CubicSpline`.
- `ImportedAnimChannel`: `joint_index: usize`, `times: Vec<f32>`, `interpolation: ImportedInterpolation`, `target: ImportedChannelTarget`.
- `ImportedClip`: `name: String`, `duration_s: f32`, `channels: Vec<ImportedAnimChannel>`.
- Add `pub skins: Vec<ImportedSkin>` and `pub clips: Vec<ImportedClip>` to `ImportedModel`.

### 2.2 `nocturne_render` — GPU Dual-Quaternion Skinning + Skinned Shadows + Exact Velocity
Keep `RenderFrame` **100% backwards-compatible** (zero breaking changes to `/data/kestrel-range`, `tools/lab`, or existing examples — either via additive `Renderer::set_skinned_instances(&[SkinnedInstance])` / `Renderer::set_trail_ribbons(&[TrailRibbon])` methods matching `set_weather`/`set_shelter_boxes`, OR default-empty optional hooks!). **Using `Renderer::set_skinned_instances` + `Renderer::upload_skinned_mesh` + `Renderer::set_trail_ribbons` keeps `RenderFrame` 100% untouched for Kestrel and every existing sample!**

- **Data types (`crates/nocturne_render/src/skinning.rs`):**
  - `DualQuatGpu`: `#[repr(C)] #[derive(Clone, Copy, Pod, Zeroable)]` with `real: [f32; 4]` (unit quat `xyzw`) and `dual: [f32; 4]` (32 bytes!). Include `DualQuatGpu::from_mat4(m: Mat4)` & `DualQuatGpu::from_trs(t: Vec3, r: Quat)` helpers (exact rigid dual quaternion: `qd = 0.5 * (t_quat * qr)`!).
  - `SkinnedMeshData`: `mesh: MeshData`, `joints: Vec<[u16; 4]>`, `weights: Vec<[f32; 4]>`.
  - `SkinnedMeshId(pub u32)`.
  - `SkinnedInstance`:
    - `mesh: SkinnedMeshId`, `material: MaterialId`, `transform: Mat4`, `prev_transform: Mat4`, `tint: [f32; 4]`, `flags: u32`, `emissive: f32`,
    - `bones: Vec<DualQuatGpu>` (current-frame skinning dual-quaternions = `world_or_model_joint * inverse_bind`),
    - `prev_bones: Vec<DualQuatGpu>` (previous-frame bone palette for exact skinned TAA velocity; falls back to `bones` if empty!).
  - `TrailRibbon`: `vertices: Vec<TrailVertex>` (`pos: [f32; 3]`, `color: [f32; 4]`, `uv: [f32; 2]`), `indices: Vec<u32>`, `additive: bool` — rendered cleanly into HDR scene buffer before post/bloom with depth-test (read-only depth, no depth write!) so glowing sword slash arcs bloom naturally without occluding or flickering!
- **WGSL Skinned Shaders (`shaders/skinned_common.wgsl` + `SKINNED` variants of `prepass.wgsl`, `shadow_depth.wgsl`, `forward.wgsl` + `shaders/trail.wgsl`):**
  - Vertex layout for skinned meshes: standard 40-byte vertex (`pos`, `normal`, `tangent`, `uv`, `color`) PLUS second vertex slot or interleaved 16-byte skin attributes (`@location(5) joints: vec4u` from `Uint16x4`, `@location(6) weights: vec4f` from `Float32x4` or `Unorm16x4`).
  - Dual-quaternion blending function `dq_blend(offset, joints, weights) -> DualQuat`:
    - Hemisphere sign alignment against `q0`: `if dot(q0.real, qi.real) < 0.0 { qi = -qi; }` (prevents 180° flip artifacts!).
    - Sum weighted `real` and `dual`, normalize by `inv_len = 1.0 / length(real)` (and orthogonalize `dual -= real * dot(real, dual)` for numerical exactness!).
    - Transform position, normal, and tangent identically in `prepass`, `shadow_depth`, and `forward` (`@invariant` clip position so depth-equal forward shading is bit-exact!).
  - In `prepass` (`SKINNED` variant): skin vertex with `curr_bones` for `clip_nj` AND skin vertex with `prev_bones` for `prev_clip_nj` → exact per-vertex motion vector!
  - In `shadow_depth` (`SKINNED` variant): skin vertex with `curr_bones` so animated swords, limbs, wings, and tails cast crisp dynamic sun shadows!
- **Renderer APIs:**
  - `Renderer::upload_skinned_mesh(&mut self, data: &SkinnedMeshData) -> SkinnedMeshId`
  - `Renderer::set_skinned_instances(&mut self, instances: &[SkinnedInstance])`
  - `Renderer::set_trail_ribbons(&mut self, ribbons: &[TrailRibbon])`
  - `Renderer::clear_skinned_instances(&mut self)` (or auto-snapshot per frame, documented clearly).
- **W6-8 Weather Ergonomics Helper (bonus 10-line quality-of-life):**
  - Ensure `WeatherState` has clean builder/update helpers (`WeatherState::from_params(...)`) documented clearly in `crates/nocturne_render/README.md`.

---

## 3. Acceptance Criteria

- **A1 (`nocturne_asset` tests):**
  - Construct a valid in-memory rigged + animated binary `.glb` (2-bone cylinder with `JOINTS_0`, `WEIGHTS_0`, `skins`, `inverseBindMatrices`, and `animations` with `LINEAR` rotation/translation) and verify `load_glb` parses all joints, inverse bind matrices, weights (summing to `1.0`), sockets, and animation channels accurately!
- **A2 (`nocturne_render` GPU tests — `tests/skinning_dqs.rs`, run under GPU flock):**
  1. `dqs_180_degree_twist_preserves_cylinder_volume`: bends/twists a skinned cylinder `180°` via `DualQuatGpu`; verifies rendered silhouette pixel coverage stays within `>= 90%` of straight cylinder (proving zero LBS candy-wrapper pinch collapse!) and `0` wgpu validation errors.
  2. `skinned_shadow_moves_with_animated_limb`: swings a skinned arm across sunlight and verifies shadow pixels on the floor move accurately (`> 500` changed floor pixels).
  3. `skinned_velocity_buffer_matches_bone_motion`: renders `DebugView::Velocity` on a moving skinned mesh with distinct `prev_bones` vs `bones`; verifies non-zero accurate velocity vectors on moving vertices and zero velocity on stationary root vertices.
  4. `blade_trail_ribbon_renders_hdr_emissive_arc`: renders an additive glowing `TrailRibbon` behind a skinned blade and verifies bright bloom-eligible arc pixels with `0` wgpu validation errors.
  5. `skinned_perf_budget_2_heroes_plus_10_enemies`: renders 2×`30,000`-tri (`64`-bone) heroes + 10×`4,000`-tri (`32`-bone) enemies at `1280×800` High; measures GPU skinning overhead **`< 0.8 ms`** (or `< 0.6 ms` target, logged honestly with battery/AC status).
- **A3 (Zero Regressions & Hygiene):**
  - `nice -n 10 cargo test --release -p nocturne_asset` passes, 0 warnings, 0 unsafe.
  - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render --test skinning_dqs` passes, 0 warnings, 0 unsafe, 0 wgpu validation errors.
  - `nice -n 10 cargo check --release --manifest-path /data/kestrel-range/Cargo.toml` passes with zero edits.
  - `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
