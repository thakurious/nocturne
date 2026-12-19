# nocturne_render handbook

The renderer takes a `RenderFrame` (borrowed description of one frame) and draws it. It does not own the window:
`kestrel` makes the surface and hands a target view per frame; headless modes call `render_to_rgba8`.
Read this file before touching anything. Six people extend this crate in parallel, each in their OWN files (table in section 9).

Conventions: right-handed, +Y up, -Z forward, metres, linear colour, **reverse-Z infinite projection** (depth 1 = near, 0 = infinity,
`Depth32Float`, clear 0.0, compare `Greater`). Scene colour is linear HDR `Rgba16Float`; only `post` writes the display format.

## 1. Public API (src/lib.rs re-exports)

```rust
pub fn create_device(compatible_surface: Option<&wgpu::Surface>) -> Result<Gpu, String>;      // headless: None
pub fn create_instance() -> wgpu::Instance;                                                    // windowed: instance first,
pub fn create_device_with(instance: wgpu::Instance, surface: Option<&wgpu::Surface>) -> Result<Gpu, String>; // then surface, then this
impl Renderer {
  pub fn new(gpu: &Gpu, output_format: wgpu::TextureFormat, width: u32, height: u32, settings: RenderSettings) -> Self;
  pub fn resize(&mut self, width: u32, height: u32);
  pub fn settings(&self) -> &RenderSettings;  pub fn set_settings(&mut self, s: RenderSettings);   // applied next frame
  pub fn upload_mesh(&mut self, mesh: &MeshData) -> MeshId;
  pub fn upload_mesh_lods(&mut self, lods: &[&MeshData]) -> MeshId;                              // LOD0 first, max 4
  pub fn update_mesh(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), String>;              // in-place slot reuse; Err if larger than upload
  // DynamicMeshPool: zero-leak per-bucket mesh slot reuse for streaming (see section 1b)
  pub fn new(bucket_count: usize) -> DynamicMeshPool;
  pub fn acquire_or_update(&mut self, r: &mut Renderer, bucket: usize, existing: Option<(MeshId, usize)>, mesh: &MeshData) -> Result<MeshId, String>;
  pub fn release(&mut self, bucket: usize, id: MeshId);
  pub fn stats(&self) -> DynamicMeshPoolStats;                                                   // allocated, reused, released, free_slots
  pub fn create_material(&mut self, desc: &MaterialDesc) -> MaterialId;
  pub fn render(&mut self, frame: &RenderFrame, target: &wgpu::TextureView) -> FrameStats;
  pub fn render_to_rgba8(&mut self, frame: &RenderFrame) -> Vec<u8>;                             // sRGB bytes, output size
  pub fn render_to_rgba8_with_stats(&mut self, frame: &RenderFrame) -> (Vec<u8>, FrameStats);
  pub fn reset_history(&mut self);            // camera cut: previous matrices := current (velocity 0)
  pub fn set_sync_timings(&mut self, on: bool); pub fn wait_idle(&self);                         // benchmarks
  // W6-4 dynamic weather & toroidal ground tracks (non-breaking additions; see W6-4 section)
  pub fn set_weather(&mut self, weather: &WeatherState);  pub fn weather(&self) -> &WeatherState;
  pub fn set_shelter_boxes(&mut self, boxes: &[nocturne_core::Aabb]);  pub fn shelter_boxes(&self) -> &[nocturne_core::Aabb];
  pub fn stamp_ground_track(&mut self, stamp: GroundTrackStamp);  pub fn clear_ground_tracks(&mut self);
  // W6-4b seasonal foliage/grass tint (non-breaking; default [1,1,1] is zero visual change)
  pub fn set_season_tint(&mut self, tint: [f32; 3]);  pub fn season_tint(&self) -> [f32; 3];
}
```
Deviations from ARCHITECTURE 5.5: `create_instance`/`create_device_with` exist because a surface must be created from the same
instance as the adapter; `upload_mesh_lods`, `update_mesh`, `reset_history`, sync-timing helpers added. `update_mesh` overwrites an
existing mesh's LOD 0 vertex/index slot via `queue.write_buffer` (bounded by the upload-time capacities in `LodRange`), refreshes its
bounds and rejects an oversized mesh with `Err` without touching neighbouring slots or changing `mesh_count()`. `Renderer::new` panics (with a file:line
shader message) if a shader fails to compile; wgpu validation errors panic via the uncaptured-error handler (set `NOCTURNE_WGPU_LENIENT=1`
to log instead; `Gpu::errors()` counts them).

### 1b. `DynamicMeshPool` (streaming mesh slots)

`DynamicMeshPool::new(bucket_count)` holds one free-list per caller-chosen bucket index (for example one per terrain LOD level).
`acquire_or_update(renderer, bucket, existing, mesh)` reuses `existing` in place when it belongs to `bucket`; otherwise it returns the
old slot to its own bucket's free-list and pops a slot from `bucket` (updating it in place with `renderer.update_mesh`), or calls
`renderer.upload_mesh` only when that free-list is empty. `release(bucket, id)` returns an evicted/unloaded slot; `stats()` reports
`DynamicMeshPoolStats { allocated, reused, released, free_slots }`. The pool is generic over bucket meaning and keeps zero leaked
GPU slots during streaming. The lab terrain scene (`tools/lab/src/terrainscene.rs`) drives it directly.

Frame types (all in `types.rs`): `Camera`, `MeshInstance {mesh, material, transform, prev_transform, tint, emissive, flags}`,
`InstanceFlags::{CAST_SHADOW, VIEWMODEL, NO_CULL_FRUSTUM, WIND, UNLIT}`, `Light {pos, radius, color, intensity, kind: Point|Spot{dir,inner,outer}, casts_shadow}`,
`ParticleSprite`, `Decal`, `DebugLine`, `UiDrawList {vertices: UiVertex, indices, commands: UiCmd}`, `Environment`, `RenderFrame`, `MaterialDesc`.
Only debug lines and the UI list are drawn today; particles/decals are delivered every frame and ignored (their pass owner implements them).

### Content conventions
- `MeshData`: CCW; **tangent.w sign is chosen so the bitangent `cross(n,t)*w` points toward image-UP (decreasing uv.y)** (glTF style, green-up normal maps).
- Vertex colour: Standard material rgb = albedo tint; Terrain material rgb = layer weights; **alpha multiplies AO for every material**
  (for `WIND` instances alpha is also the sway weight: 0 = rooted, 1 = free tip). Stored unorm8.
- Textures: albedo sRGB (hardware decode, mips averaged in linear light), normal linear +Y up (mips renormalised), ORM linear:
  r = AO, g = roughness, b = metallic, **a = height (0.5 = mean surface)**. `MaterialDesc.roughness/metallic` are FACTORS on ORM g/b.
- Material texture size = first material's size rounded up to a power of two (<= 2048); later materials are bilinear-resampled to it.
  Block compression (bcn.rs, from scratch): albedo BC7 sRGB, normal BC5 (x, y; z rebuilt in the shader), ORM + height BC7 linear; mips are made
  in linear light on the CPU and the encoded chains are cached in `target/nocturne_cache/` (key = content hash, `NOCTURNE_CACHE_DIR`, `NOCTURNE_NO_CACHE`,
  `NOCTURNE_CACHE_MAX_MB` default 1024, `NOCTURNE_MAX_THREADS`). Adapters without `TEXTURE_COMPRESSION_BC` (or `NOCTURNE_NO_BC=1`) get RGBA8 arrays and the same shader.
  Arrays are allocated at `reserve_materials(n) + 1` layers (granularity 8): 33 layers at 1024 = 168 MB compressed (671 MB plain). One layer is the shared detail texture.
- Imported assets (wave 3, owner: game shell): `Renderer::create_imported_material(&ImportedMaterialDesc)` takes textures of ANY size (any subset). A material with at
  least one texture is a **hero** material: its maps go into a second set of arrays (`hero_*`, group 2 bindings 6 to 8, same formats as the tiling arrays, edge length =
  first hero texture set rounded up to a power of two, up to 2048; `reserve_hero_materials(n)` allocates once). `Material.params.w = 1` selects them and `ids.x` is the
  hero layer; plain UV sampling, no parallax, no detail layer, factors multiply the textures like glTF (pass roughness = metallic = 1 when an ORM map carries them).
  A material with no texture is factor-only and shares one flat layer of the tiling arrays. Why a second array set and not resampling: a 2048 px weapon set resampled
  to the 512 px tiling layers visibly softens its decals and engraving (PSNR against the original: 32 / 29 / 27 dB for albedo / normal / ORM after a 512 round trip, 36 / 33 / 32 dB after 1024; see
  `/data/kestrel-range/crates/kestrel/examples/texture_loss.rs`), and a 2048 tiling array would cost about 550 MB for 33 layers. One hero set costs 16.8 MB (BC7/BC5, mips included).
- LODs: `upload_mesh_lods(&[lod0, lod1, ..])`. At upload `lod.rs` measures each level's object-space surface error against LOD 0. The cull step picks
  the coarsest level whose projected error `err * scale / distance * H_out / (2 tan(fov/2))` stays under `LOD_TAU_PX / lod_bias` pixels (1 px at High),
  with hysteresis (0.85 / 1.1) from a per-view table indexed by instance slot; H_out is the OUTPUT height so render scale never moves LODs.
  Instances whose bounding sphere projects below `RenderSettings::min_instance_px` are dropped. Batches are per (mesh, lod). Shadow views are given the
  camera's tolerance (never coarser): a caster simplified differently from the surface it shades self-shadows by the LOD error.
- `height_scale` (uv units, typ. 0.02-0.06) enables parallax for a material; `detail_scale`/`detail_strength` drive the
  distance-faded detail normal+roughness layer (array layer `Material.ids.w`, procedurally generated by the renderer, tileable).
- Material overlays (all in `material_textures.wgsl::world_overlays`, ALU + 2 grunge fetches, 0.3 ms at High): macro tone variation (terrain and every
  triplanar material), dust on upward faces, dirt skirt on vertical faces near the floor (`Renderer::set_ground_level(y, radius)` tells it where the floor is).
- Parallax: height scale is in tile units; physical relief = `height_scale / uv_scale` metres. The march uses ONE explicit mip level, 4..12 steps by march length in texels,
  one bisection step + secant for the hit. Materials with `height_scale == 0` skip it entirely.
- Units of `Environment`: a white Lambertian surface lit head-on by illuminance E has radiance E/pi; exposure = 2^exposure_bias.

## 2. Bind groups (frozen numbering; stay within default limits: 4 groups, 16 sampled textures/stage)

| group | contents | built |
|---|---|---|
| 0 frame | globals, instance buffer, material table | rebuilt only when the instance buffer grows |
| 1 lighting | shadows, lights, clusters, AO, sky LUT slots | **every frame** from the pass structs (so passes may reallocate freely) |
| 2 material | the three texture arrays + sampler | when materials/sampler change |
| 3 private | each pass defines its own (sky: depth; post: hdr/depth/normal/velocity; ui: texture) | by the pass |

Group 0 (`shaders/common.wgsl`, visible vertex+fragment):
```wgsl
@group(0) @binding(0) var<uniform> G: Globals;
@group(0) @binding(1) var<storage, read> instances: array<InstanceData>;   // 128 B each (culling.rs InstanceGpu)
@group(0) @binding(2) var<storage, read> materials: array<Material>;       // 144 B each (resources.rs MaterialGpu; organic PBR fields appended)
```
Group 1 (`shaders/lighting_bindings.wgsl`, fragment):
```wgsl
@group(1) @binding(0) var shadow_map: texture_depth_2d_array;     // passes/shadows.rs   (stub 1x1x1)
@group(1) @binding(1) var shadow_samp: sampler_comparison;        // GreaterEqual (reverse-Z)
@group(1) @binding(2) var<uniform> shadow: ShadowData;            // cascades/world maps + 16 local-atlas tile matrices/params
@group(1) @binding(3) var<storage, read> light_buf: LightBuffer;  // passes/clusters.rs: count + array<GpuLight> (cap 256 buffer, 64 used)
@group(1) @binding(4) var<storage, read> clusters: ClusterBuffer; // dims + data: array<u32>  (stub)
@group(1) @binding(5) var ao_tex: texture_2d<f32>;                // passes/gtao.rs R8Unorm, render res (stub 1x1 white)
@group(1) @binding(6) var lin_samp: sampler;                      // linear clamp
@group(1) @binding(7) var sky_lut_ab: texture_2d_array<f32>;      // passes/sky.rs: layer 0 sun, layer 1 moon
@group(1) @binding(9) var aerial_lut: texture_3d<f32>;
@group(1) @binding(10) var prepass_depth: texture_depth_2d;
@group(1) @binding(11) var gi_probes: texture_3d<f32>;
@group(1) @binding(12) var local_shadow_atlas: texture_depth_2d;  // W9-B2 2048x2048 4x4 tile local shadow atlas
@group(1) @binding(13) var reflection_probe_tex: texture_cube<f32>; // reflection probe / env fallback (Rgba16Float cube)
@group(1) @binding(14) var<uniform> probe_data: ReflectionProbeData; // params(weight,max_mip,intensity,box), center, extents
```
Grass's toroidal track map moved to the grass pass's private group 3 binding 4 so sampled textures per
fragment stage stay within the 16-texture limit. The two sky-view LUTs share one `texture_2d_array` binding
(layer 0 = sun, layer 1 = moon), freeing one sampled-texture slot for the reflection-probe cubemap while
keeping group 1 + group 2 at exactly 16 sampled textures per fragment stage.
Group 2 (`shaders/material_textures.wgsl`): `tex_albedo` (Bc7 sRGB or Rgba8UnormSrgb), `tex_normal` (Bc5 or Rgba8, xy only), `tex_orm` (Bc7 or Rgba8) as
`texture_2d_array<f32>` at bindings 0-2, `mat_samp` at 3 (trilinear, anisotropy and mip clamp from `RenderSettings::anisotropy` / `texture_detail`),
`MK: MatKnobs` uniform at 4 (`RenderSettings::material`: detail, macro variation, dust, skirt, ablation bits; 64 B written every frame),
`tex_grunge` at 5 (256x256 tileable noise atlas generated by `resources::make_grunge`, feeds the world overlays).
Bindings 6-8 are the hero arrays; binding 9 is the W6-4 toroidal ground-track map (R = depression depth m, G = rim height m, `Rg16Float` 512x512 covering 64x64 m; defaults to a 1x1 zero texture so there is zero cost when no tracks exist).

## 3. Globals (`globals.rs` `GlobalsGpu` == WGSL `Globals`, 1760 B)
All matrices column-major. `proj/view_proj/inv_*` are JITTERED (what the rasteriser uses); `*_nj` are unjittered and are what velocity uses.

| field | meaning |
|---|---|
| view, inv_view | world->view (view looks down -Z) and inverse |
| proj, inv_proj | reverse-Z infinite perspective incl. jitter (jitter = NDC translation `T(jx,jy)*proj`) |
| view_proj, inv_view_proj | jittered |
| view_proj_nj, prev_view_proj_nj | unjittered current / previous frame |
| vm_view_proj, vm_view_proj_nj, prev_vm_view_proj_nj | same with the viewmodel FOV (`viewmodel_fov_deg`); VIEWMODEL instances also compress clip depth into [0.9,1] |
| camera_pos | xyz world position, w = near plane |
| camera_fwd | xyz forward, w = tan(fov_y/2) |
| sun_dir | xyz unit vector TOWARDS the sun |
| sun_illum | xyz linear illuminance, w = exposure scale 2^bias |
| sky_zenith / sky_horizon / ground_ambient | xyz radiance; w = cloud coverage / fog density (1/m) / time of day (h) |
| wind | xy world XZ wind velocity m/s |
| render_size / output_size | (w, h, 1/w, 1/h) |
| jitter | xy current NDC jitter, zw previous (written by `taa.rs::jitter`, zero today) |
| time | x seconds, y dt, z render_scale |
| params (u32x4) | frame index, debug view, local light count, shadow cascade count |
| quality (u32x4) | parallax_quality, contact_shadows, gi_quality, ssr_quality |
| weather (vec4f) | x rain intensity, y snow intensity, z wetness, w puddle level (W6-4) |
| weather2 (vec4f) | x snow cover, y lightning flash, z track window origin X, w track window origin Z |
| track_params (vec4f) | x track window size m, y 1 / size, z track strength, w active (1 = tracks present) |
| shelter_count (vec4u) | x = number of valid shelter AABBs (0..16) |
| shelter_box (array<vec4f, 32>) | up to 16 interleaved min/max shelter AABB pairs (W6-4) |
| foliage_season_tint | xyz seasonal foliage/grass tint (default 1,1,1), w storm wind gust strength 0..1 (W6-4b) |
| horizon_glow | xyz horizon glow color * intensity (display-referred target, divided by exposure in shaders), w elevation falloff (1/rad) (W9-B3) |

## 4. Render targets (`targets.rs`, render resolution = output * render_scale; rebuilt on resize/scale change)
| target | format | contents |
|---|---|---|
| depth | Depth32Float | reverse-Z |
| normal_rough | Rgba16Float | xyz world GEOMETRIC normal, w material roughness factor (prepass) |
| velocity | Rg16Float | `uv_current - uv_previous`, unjittered, static background 0 (reproject sky from depth/camera yourself) |
| hdr[0] | Rgba16Float | scene colour (forward writes, sky/fog/lines composite into it) |
| hdr[1] | Rgba16Float | TAA output/history. `TaaPass::record` returns `true` when its result is in hdr[1]; post then reads it |
| ssr_normal_rough | Rgba8Unorm | W8-4A forward MRT attachment for SSR: rgb = world normal * 0.5 + 0.5, a = final roughness after wetness/puddle lowering (cleared to roughness 1) |
| ssr_src | Rgba16Float | W8-4A copy of `hdr[0]` taken right before SSR so reflection rays sample the pre-reflection scene colour |
Output: whatever format the caller passes (offscreen = `Rgba8UnormSrgb`). Post/UI pipelines are cached per format and add the sRGB OETF when the format is not `*Srgb`.

## 5. Frame order and where each pass is called (`renderer.rs::render_impl`, markers `// [n]`)
1. cull + batch (main camera, viewmodel) + globals + instance upload (`culling.rs`); `clusters.prepare` runs first (its light count feeds globals)
2. `shadows.prepare` (CPU: cascade fit + per-cascade cull appended to the shared arena) then `shadows.record`
3. `prepass.record`   4. `gtao.record`   5. `clusters.record` (GPU part)   6. `sky.update_luts`
7. `forward.record` (depth-EQUAL against the prepass; depth is bit-identical because both use `instance_position` + `@invariant`)
8. `sky.record` (sky where depth==0, fog over geometry) then `clouds.record` (depth early-out) then `shafts.record` (volumetric sun shafts, additive HDR) then `volumetric_fog.record` (W9-B2 3D froxel fog inject + integrate + fullscreen apply into `hdr[0]`, timed as `volumetric_fog`; after clouds/shafts and before Hi-Z/SSR)   8c. `trails.record` (W7-1A ribbons)   8d. `ssr.record_hiz` (W9-B1 reverse-Z Hi-Z depth pyramid, timed as `hiz`) then `ssr.record` (full-res Hi-Z trace + temporal reprojection + clamped replace composite into `hdr[0]`, timed as `ssr`; before TAA; skipped at `ssr_quality == Off` or non-Lit debug views)
9. transparents after TAA: decals, particles (lines + sprites), weather precipitation (skipped when dry)   10. `taa.record` runs immediately before transparents (the resolve reads `hdr[0]` including SSR)   11. `post.record` -> target   12. `ui.record` on the target at output resolution
Sky/clouds/shafts/particles are skipped for non-Lit debug views. Shafts are also skipped when `volumetric_fog_quality == Off`, at night (`G.exposure.w <= 0.02`), when the sun is below the horizon (`G.celestial_sun.y <= 0.01`) or when shadows are disabled. Every pass is wrapped by `timer.begin/end` (CPU encode time + GPU timestamp pair), stable names in `timing::pass_names`.

**New pass in <10 lines:** (1) `passes/foo.rs` with `pub struct FooPass; new(); record(&mut self, ctx:&mut PassCtx, enc:&mut CommandEncoder)`;
(2) `pub mod foo;` in `passes/mod.rs`; (3) `foo: FooPass` field + `FooPass::new(..)` in `Renderer::new`;
(4) in `render_impl`: `let s = self.timer.begin(&mut enc, pass_names::FOO); self.foo.record(&mut ctx, &mut enc); self.timer.end(&mut enc, s);`
(5) add `pub const FOO: &str` to `pass_names`; (6) shader: `shaders/foo.wgsl`, add to `shader::FILES` and a `Variant` in `shader::VARIANTS`
(the unit test then validates it with naga, no GPU) and `shader::module(device, "foo.wgsl", shader::NO_DEFINES)`. Use `layouts.pipeline_layout(device, label, g0, g1, g2, private)`.

## 6. Hook functions (WGSL) the forward shader calls
```wgsl
fn sun_shadow(world_pos: vec3f, world_normal: vec3f, view_depth: f32) -> f32;                 // shadow_sampling.wgsl  (stub: 1.0)
fn eval_local_lights(world_pos: vec3f, n: vec3f, v: vec3f, s: Surface) -> vec3f;               // local_lights.wgsl     (brute force <= 64)
fn ambient_light(n: vec3f, v: vec3f, s: Surface, ao: f32) -> vec3f;                            // ambient.wgsl          (hemisphere + spec)
fn sky_radiance(dir: vec3f) -> vec3f;  fn sun_disc(dir: vec3f) -> vec3f;                       // sky_model.wgsl        (placeholder)
```
`Surface` (surface.wgsl): albedo, roughness (>=0.045), metallic, ao, f0, diffuse, ng (geometric normal), energy_comp (multiscatter), dfg (split-sum). Add new fields at the END only.
AO from the AO texture is sampled in forward.wgsl by screen UV and multiplied with material AO * vertex alpha before `make_surface`.

Shading: GGX + height-correlated Smith + Schlick, Lambert diffuse weighted by (1-F), Fdez-Aguera multiscatter compensation on specular, Karis split-sum
env BRDF, Lagarde specular occlusion from AO, Jimenez horizon occlusion from the geometric normal. Nothing is clamped before tonemap (only `max(0)`).
Tonemap (post.wgsl): Hill ACES fit per channel blended 45% with a hue-preserving peak-channel variant, 6% pre-desaturation, TPDF dither, sRGB encode.
TODO(post engineer): AgX/tuned display transform; the current curve is neutral-ish but not final.

## 7. RenderSettings (settings.rs) and what each preset does
`render_scale, shadows{size,cascades,distance}, gtao_quality, taa, bloom, clouds_quality, fog_quality, ssr, sharpen, max_lights, grass_density, vsync,
viewmodel_fov_deg, debug_view, lod_bias, parallax_quality(0/1/2), anisotropy, texture_detail, contact_shadows, gi_quality, volumetric_fog_quality, ssr_quality`.
Consumed today: render_scale, max_lights, viewmodel_fov_deg, debug_view, lod_bias, parallax_quality, anisotropy, texture_detail, taa (jitter gate), fog_quality (fog on/off), volumetric_fog_quality (half-res sun shafts + 3D froxel fog: Off / Low 96x54x32 / Medium 128x72x48 / High 160x90x64 / Ultra 160x90x96),
vsync (by the app). Present but unused (their passes come later): shadows.*, gtao_quality, bloom, clouds_quality, ssr*, sharpen, grass_density, contact_shadows, gi_quality.

| | Low | Medium | High | Ultra |
|---|---|---|---|---|
| render_scale / upscaler | 1.0 (native) / temporal | 0.80 / temporal | 0.80 / temporal | 1.0 (native) / temporal |
| sharpen / drs_min_scale | 0.5 / 0.60 | 0.38 / 0.60 | 0.36 / 0.65 | 0.20 / 0.85 |
| lod_bias / parallax / aniso / texture_detail | 0.6 / off / 4x / -1 mip | 0.85 / offset / 8x / full | 1.0 / POM / 16x / full | 1.4 / POM / 16x / full |
| shadows | 1024 x2 @80 m | 2048 x3 @110 | 2048 x4 @150 | 4096 x4 @220 |
| gtao, contact, gi, vol fog, ssr | off | low, off, off, low, off | medium, low, low, high, low | high, high, medium, ultra, high |

Debug views (keys 0-8 in the game): lit, albedo, normals (shading), roughness, metallic, depth, velocity, ao, batch id.

## 8. Tools and tests
- `cargo test --release -p nocturne_render`: naga validation of every shader variant (no GPU), culling/frustum/radix/LOD, mip generation, GPU integration
  tests (every preset x debug view, UI, 20k instance cull timing; skip if no adapter; serialised because Mesa crashes with concurrent devices).
- Culling stats: 20,000 instances (16 meshes) = ~1 ms cull+sort+upload on this machine. GPU pass timing: timestamp queries, 4-slot readback ring.
- Preprocessor: `#include "x.wgsl"` (once), `#define NAME [value]`, `#undef`, `#ifdef/#ifndef/#else/#endif`. Errors report original file:line.

## 9. File -> owner feature (edit only your row)
| file | owner |
|---|---|
| passes/shadows.rs, shaders/shadow_sampling.wgsl (+ new shadow_depth.wgsl) | shadows |
| passes/clusters.rs, shaders/local_lights.wgsl | clustered lights |
| passes/sky.rs, shaders/sky.wgsl, sky_model.wgsl, ambient.wgsl | atmosphere / sky / aerial perspective / fog |
| passes/clouds.rs (+ shaders/clouds.wgsl) | clouds |
| passes/gtao.rs (+ shaders/gtao.wgsl) | GTAO |
| passes/taa.rs (+ shaders/taa.wgsl) | TAA (jitter lives here) |
| passes/post.rs, shaders/post.wgsl | bloom, exposure, grade, sharpen, tonemap |
| passes/particles.rs (+ particles.wgsl, decals.wgsl) | particles, decals, tracers, debug lines |
| passes/ui.rs, shaders/ui.wgsl | UI / font atlas |
| everything else (renderer.rs, culling.rs, resources.rs, globals.rs, layouts.rs, targets.rs, timing.rs, shader.rs, types.rs, settings.rs, common/material/pbr/surface/forward/prepass wgsl) | render foundation: ask before editing; additive edits to `settings.rs`/`types.rs`/`shader::FILES|VARIANTS`/`pass_names`/`renderer.rs` glue lines are expected |

## 10. Known limitations (be aware)
- No shadows, AO, clouds, TAA, bloom, particles, decals yet (stubs with valid default resources). Lighting without shadows is flat in places.
- Opaque only: instance tint alpha and material alpha are ignored; no alpha test.
- Triplanar projection is world-space (slides on moving objects; use UV mapping for dynamic props).
- POM does not write depth (silhouettes are not displaced); parallax fades out between 12 and 28 m; detail layer fades 6 to 28 m.
- LOD: error-based with hysteresis, no dithered cross-fade. The error measure ignores shading changes: merged Jersey-barrier groups change their shadow terminator between LOD0 and LOD1.
- Terrain chunk LOD error is dominated by real micro-relief (0.03 to 0.3 m at stride 2), so chunks switch to LOD1 only beyond about 100 to 250 m.
- Texture compression is mode-6-only BC7 (no partitions): PSNR 48 to 58 dB on albedo, 31 to 56 dB per ORM channel, mean normal error 0.36 degrees; cold encode 6.7 s for 31 materials at 1024 on 3 threads.
- `FrameStats` GPU numbers are 2-4 frames latent unless `set_sync_timings(true)`.
- Mesa: creating several wgpu devices concurrently in one process can SIGSEGV (tests serialise).

## Particles and decals (S4b, wave 3) — current state

(The older lines above that say particles/decals are ignored predate wave 3.)

- `ParticleSprite` (additive fields `age`, `heat`, `density`): `kind` Smoke + `shape` 0 = volumetric puff (smoke, dust, fire
  body: noise-eroded sphere impostor lit by key light + ambient cube + the 8 strongest point lights, blackbody emission by
  `heat`), Smoke + shape 2 = solid debris chip (`length` = aspect), Additive shape 1 glow / 3 irregular flash / 4 ring,
  Stretched = thin streak (`length` along `axis`, `size` = width; the vertex shader never draws it narrower than 3 px and
  dims it by the same factor). Colour for lit sprites is albedo; for unlit ones it is radiance in kilonits (a spark is
  hundreds, daylight sand is ~15).
- Pass layout (`passes/particles.rs`): soft layer (puffs) -> RGBA16F target at 1/2, 1/3 or 1/4 resolution (picked per frame
  from the projected pixel count against `SOFT_FILL_BUDGET`; culls the least opaque puffs when even 1/4 is too much) ->
  depth-aware composite; then chips (premultiplied), then additive family. `NOCTURNE_FX_LOG=1` prints the layer's fill and
  divisor each frame. Noise volume: `build_noise` (64^3 RGBA8, deterministic, 100 ms).
- Decals (`passes/decals.rs`): back faces of the projector box only; patterns per `SurfaceKind` from a baked 256^2 noise
  texture; the CPU seed is reduced to 16 bits (a full 32-bit seed makes every noise constant). Keep projector boxes thin.
- Cost (1920x1200 High, shared machine): ~1 ns per soft-layer pixel; one explosion at 8 m 0.3 to 0.8 ms, firefight ~0.2 ms.

## W6-4: dynamic weather, wet puddles & GPU toroidal ground tracks

- **State (`weather.rs`)**: `WeatherPreset::{Clear, Overcast, LightRain, HeavyRain, Thunderstorm, LightSnow, Blizzard, DustStorm}`, `WeatherState` (rain/snow intensity, wetness, puddle level, snow cover, wind boost, fog boost, cloud coverage override, lightning flash) and its smooth deterministic `WeatherState::advance(target, dt, seed)` integrator (~15 s wetting, ~45 s drying, puddle drain, ~30 s snow accumulation / ~60 s melt, deterministic double-stroke lightning pulses). `GroundTrackStamp { pos_xz, radius, depth, rim_height, dir_xz }` describes a soft depression with a raised displaced rim, optionally elongated along a travel direction.
- **Surface response (`material_textures.wgsl`)**: porous wetness darkens albedo by `mix(1, 0.48, porosity * wetness)` and drops roughness toward 0.18; flat low basins on upward faces (`ng.y > 0.82`) fill with puddles (roughness 0.045, flattened normal, concentric hash-jittered raindrop ripples when it rains); upward faces gather organically broken snow (cool white albedo, sparkle rough 0.38-0.55); toroidal ground tracks carve terrain shading normals via finite differences, darken muddy ruts, reveal earth through compressed snow and collect wet sheen in rain-filled ruts. Points inside any of up to 16 `Aabb` shelter volumes get `outdoor_exposure = 0` (100% dry interiors), while grass (`grass.wgsl`) frosts/wets tips and crushes blades inside ruts.
- **Precipitation pass (`passes/weather.rs`, `shaders/weather.wgsl`)**: runs after TAA in the transparents stage, reads prepass depth, writes pre-exposed HDR premultiplied alpha; skipped entirely (no timer scope, 0 ms) when rain and snow are zero. Vertex-pulled instanced quads (ceil(rain*4096) streaks, ceil(snow*3072) flakes) wrap toroidally in a 24x16x24 m volume around the camera with wind slant, snow turbulence/tumble, sky/sun/moon + nearby lantern lighting, lightning flash, scene-depth occlusion and shelter AABB discard.
- **Toroidal tracks pass (`passes/tracks.rs`, `shaders/tracks.wgsl`)**: 512x512 map covering 64x64 m centred/snapped on the camera/focus; compute kernels `cs_track_scroll` (integer-texel shift copy preserving retained tracks), `cs_track_stamp` (max-blended soft trough + displaced rim with optional directional elongation), `cs_track_decay` (slow snow infill) and `fs_track_blit` into the sampled `Rg16Float` map (R = depression m, G = rim m). Pixel work is skipped when no tracks are active.
- **Renderer API (non-breaking)**: `Renderer::set_weather`, `Renderer::weather`, `Renderer::set_shelter_boxes`, `Renderer::shelter_boxes`, `Renderer::stamp_ground_track`, `Renderer::clear_ground_tracks`. Weather boosts are applied to a private copy of `Environment` for the frame (wind, fog density, cloud override dimming the sun/sky for overcast weather) so `RenderFrame`/`Environment`/`RenderSettings`/`MaterialDesc` need no changes.
- **Lab (`tools/lab`)**: `--weather clear|rain|storm|snow|blizzard`, `--video N` animated sequence, new views `rain_village_day`, `storm_village_night`, `storm_cottage_interior`, `snow_village_day`, `tracks_closeup`; stamps cart ruts along the lane and hillside plus footprints crossing the meadow and supplies the 3 cottage interior shelter boxes.

### Tests (W6-4)

`crates/nocturne_render/tests/weather_tracks.rs` adds 5 GPU integration tests (Clear baseline + zero weather pass,
wetness albedo/roughness contrast, shelter dryness + precipitation exclusion, deterministic toroidal tracks surviving
camera scroll, rain/blizzard precipitation with 0 wgpu errors) plus 5 CPU unit tests in `src/weather.rs`; the full
`cargo test --release -p nocturne_render` run is 114 unit + 7 foliage + 5 headless + 4 shader_stdlib + 31 water +
5 weather_tracks passed, 1 doc-test ignored.

### Entry points

| Name | Signature | When to use |
|---|---|---|
| `WeatherPreset` | `pub enum WeatherPreset { Clear, Overcast, LightRain, HeavyRain, Thunderstorm, LightSnow, Blizzard, DustStorm }` | Pick a preset target state. |
| `WeatherState` | `pub struct WeatherState` | Current dynamic weather state; call `advance` to transition toward a target. |
| `WeatherState::preset` | `pub fn preset(preset: WeatherPreset) -> Self` | Steady-state target values for a preset. |
| `WeatherState::advance` | `pub fn advance(&mut self, target: &WeatherState, dt: f32, seed: u32)` | Smooth wetting/drying/puddle/snow/lightning transition. |
| `WeatherState::from_params` | `pub fn from_params(rain_intensity: f32, snow_intensity: f32, wetness: f32, puddle_level: f32, snow_cover: f32) -> Self` | W6-8/W7-1A ergonomic builder: clamps the five 0..1 weather parameters with storm fields off; chain `with_storm(wind_boost, fog_boost, cloud_coverage_override)`. |
| `WeatherState::with_storm` | `pub fn with_storm(self, wind_boost: Vec2, fog_boost: f32, cloud_coverage_override: Option<f32>) -> Self` | Builder for storm wind/fog/cloud override values. |
| `GroundTrackStamp` | `pub struct GroundTrackStamp` | Queue a wheel rut / footprint via `Renderer::stamp_ground_track`. |
| `Renderer::set_weather` | `pub fn set_weather(&mut self, weather: &WeatherState)` | Install the frame's weather state. |
| `Renderer::weather` | `pub fn weather(&self) -> &WeatherState` | Read the installed weather state. |
| `Renderer::set_shelter_boxes` | `pub fn set_shelter_boxes(&mut self, boxes: &[nocturne_core::Aabb])` | Keep up to 16 indoor/roof volumes 100% dry and precipitation-free. |
| `Renderer::stamp_ground_track` | `pub fn stamp_ground_track(&mut self, stamp: GroundTrackStamp)` | Queue one toroidal ground deformation stamp. |
| `Renderer::clear_ground_tracks` | `pub fn clear_ground_tracks(&mut self)` | Clear all ground tracks. |

## W4 appendix: nocturne_render modules, entry points and checks

Modules (`crates/nocturne_render/src/`):

- `lib.rs`: public re-exports (including `wgpu`); `gpu.rs` device/instance bootstrap; `renderer.rs` `Renderer` and `FrameStats`.
- `types.rs`: frame description types (`RenderFrame`, `Camera`, `MeshInstance`, `InstanceFlags`, `Light`, `ParticleSprite`, `Decal`, `DebugLine`, `UiDrawList`, `Environment`, `MaterialDesc`, `WaterBody`).
- `settings.rs`: `RenderSettings`, `QualityPreset`, `DebugView`, `PostSettings`, `MaterialSettings`, `ShadowSettings`, `Tonemapper`, `Upscaler`.
- `resources.rs`: mesh pool, `DynamicMeshPool` streaming slot reuse, material table, texture arrays, BC7/BC5 path, imported hero materials, `ImportedMaterialDesc`.
- `passes/`: shadows, prepass, gtao, clusters, sky, forward, water (in progress, `docs/WAVE4.md`), clouds, taa, decals, particles, post, ui.
- `shaders/`: WGSL shader sources loaded through the `#include` preprocessor in `shader.rs`.
- `culling.rs` (frustum/LOD batching), `lod.rs`, `timing.rs` (pass timers), `targets.rs`, `globals.rs`, `layouts.rs`, `math.rs`.
- `weather.rs` (W6-4 weather state/presets/stamps), `passes/weather.rs`, `passes/tracks.rs`, `shaders/weather.wgsl`, `shaders/tracks.wgsl`.
- `bcn.rs` (BC4/BC5/BC7 encoders and cache), `atmosphere.rs`, `lighting.rs`, `exposure.rs`, `drs.rs` (dynamic resolution), `atmo_noise.rs`.

### Entry points

| Name | Signature | When to use |
|---|---|---|
| `create_device` | `pub fn create_device(compatible_surface: Option<&wgpu::Surface>) -> Result<Gpu, String>` | Headless or surface-less GPU bootstrap; pass `None` for offscreen/headless. |
| `create_device_with` | `pub fn create_device_with(instance: wgpu::Instance, compatible_surface: Option<&wgpu::Surface>) -> Result<Gpu, String>` | Windowed bootstrap after creating the instance and surface. |
| `create_instance` | `pub fn create_instance() -> wgpu::Instance` | Create the Vulkan instance before a window surface. |
| `Renderer::new` | `pub fn new(gpu: &Gpu, output_format: wgpu::TextureFormat, width: u32, height: u32, settings: RenderSettings) -> Self` | Create the renderer for an output format and size. |
| `Renderer::upload_mesh` | `pub fn upload_mesh(&mut self, mesh: &MeshData) -> MeshId` | Upload a CPU mesh; `upload_mesh_lods` accepts up to 4 LODs. |
| `DynamicMeshPool` | `pub struct DynamicMeshPool` | Per-bucket GPU mesh slot pool for streaming content: acquire/reuse/release without leaking slots. |
| `DynamicMeshPool::new` | `pub fn new(bucket_count: usize) -> Self` | Create a pool with independent free-lists (e.g. one per LOD). |
| `DynamicMeshPool::acquire_or_update` | `pub fn acquire_or_update(&mut self, renderer: &mut Renderer, bucket: usize, existing: Option<(MeshId, usize)>, mesh: &MeshData) -> Result<MeshId, String>` | Reuse a same-bucket slot in place, recycle/swap a slot from the bucket free-list, or upload once when empty. |
| `DynamicMeshPool::release` | `pub fn release(&mut self, bucket: usize, id: MeshId)` | Return an evicted/unloaded slot to its bucket's free-list. |
| `DynamicMeshPool::stats` | `pub fn stats(&self) -> DynamicMeshPoolStats` | Counters: allocated, reused, released, free_slots. |
| `DynamicMeshPoolStats` | `pub struct DynamicMeshPoolStats { pub allocated: u64, pub reused: u64, pub released: u64, pub free_slots: usize }` | Snapshot of `DynamicMeshPool` counters. |
| `Renderer::create_material` | `pub fn create_material(&mut self, desc: &MaterialDesc) -> MaterialId` | Create a material from albedo/normal/ORM textures and factors. |
| `Renderer::render_to_rgba8_with_stats` | `pub fn render_to_rgba8_with_stats(&mut self, frame: &RenderFrame) -> (Vec<u8>, FrameStats)` | Headless render + readback to sRGB RGBA8 plus stats (captures, tests). |
| `Renderer::render` | `pub fn render(&mut self, frame: &RenderFrame, target: &wgpu::TextureView) -> FrameStats` | Windowed/presented render into a caller-provided target view. |
| `RenderSettings` | `pub struct RenderSettings` | Quality knobs: scale, shadows, GTAO, TAA, bloom, fog, LOD bias, materials, post, DRS. |
| `RenderSettings::preset` | `pub fn preset(p: QualityPreset) -> Self` | Start from Low/Medium/High/Ultra defaults. |
| `Camera` | `pub struct Camera` | View pose and lens; `Camera::look_at(eye, target, fov_y)` builds one. |
| `MaterialDesc::standard` | `pub fn standard(albedo: &'a nocturne_core::TextureData, normal: &'a nocturne_core::TextureData, orm: &'a nocturne_core::TextureData) -> Self` | Standard opaque PBR material descriptor from three same-purpose textures. |

### Tests (measured by W4)

- `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render`
  — 91 unit tests + 7 foliage + 5 headless + 31 water integration tests passed, 1 doc-test ignored; about 20 s wall time under the lock.
- Sample `render_scene` measured 4 instances / 9 draw calls / 6000 triangles / 0.555 ms CPU / 3.706 ms GPU at 640x400 High on the Intel integrated GPU.
- Limitations are listed in section 10 above; water/fluid passes are in progress (`docs/WAVE4.md`).

## W5-8: anti-flicker mip alpha coverage + GPU toroidal Bézier grass

### Cut-out mip alpha-coverage preservation (`resources.rs`)

- `pub fn preserve_alpha_coverage(mip: &mut [u8], target_coverage: f32, cutoff: f32)` — scales one mip level's
  alpha channel by a scalar in `[0.5, 4.0]` chosen with ten binary-search iterations so the fraction of texels
  with `alpha / 255 >= cutoff` matches `target_coverage` as closely as possible. RGB is untouched.
- `pub fn build_mips_cutout(base: Vec<u8>, size: u32, kind: MipKind, alpha_cutoff: f32) -> Vec<Vec<u8>>` — builds
  the full mip chain with `build_mips` and applies `preserve_alpha_coverage` to levels `1..` using mip 0's
  passing fraction as the target. Opaque textures still use `build_mips` unchanged.
- `MaterialTable::create_imported` (via `ImportedMaterialDesc::alpha_cutoff: Some(cutoff)`) and the tiling cut-out
  path encode albedo mips with `build_mips_cutout`, for both BC7 and uncompressed RGBA8 uploads. Distant crowns keep
  their base coverage instead of thinning/strobing with mip transitions.

### GPU toroidal Bézier grass (`passes/grass.rs`, `shaders/grass.wgsl`)

- `GrassPatchData { map_size, origin_xz, span_m, height_density, color_wind, tip_color, revision }` (in `types.rs`):
  a camera-centred square 2D data map covering `[origin_xz .. origin_xz + span_m]`. `height_density` is
  `[ground_y, density 0..1, blade_height_m, blade_width_m]` per texel (`Rgba32Float`); `color_wind` is
  `[base_r, base_g, base_b, wind_bend_u8]` and `tip_color` is `[tip_r, tip_g, tip_b, 255]`, both LINEAR unorm8
  (matching vertex colour, not sRGB) uploaded as `Rgba8Unorm`. The CPU bumps `revision` when texels change; the
  GPU re-uploads the three small textures only when `revision` (or the map identity/size) changes.
- `GrassField { radius_m, grid_n, center_xz, patch: Option<Arc<GrassPatchData>> }` (default `radius_m = 55.0`,
  `grid_n = 224` -> 50,176 blades, `grid_n` clamped to `32..=320`). Pass it as
  `RenderFrame::grass: Option<&GrassField>` (`None` by default; `RenderFrame::new(camera, env)` / `Default` exist).
- One persistent static anchor buffer (`grid_n * grid_n` jittered `[ax, az, rand_h, rand_yaw]` instances) is
  rebuilt only when `grid_n` or `radius_m` changes. Moving `center_xz` (camera motion) writes only the small
  uniform when values change: zero vertex uploads, zero texture uploads, zero buffer reallocation.
- Shader: per-blade floor-based toroidal wrap `rel = anchor - center + S/2; wrapped = center + (rel - floor(rel/S)*S) - S/2`
  with `S = 2 * radius_m`; bilinear patch sampling collapses out-of-map / density `< 0.04` blades to degenerate
  zero-area clip-out vertices; smooth outer fade `1 - smoothstep(0.68 * radius, 0.96 * radius, dist)`; 5-vertex,
  3-triangle curved tapered ribbon (`9` indices, instanced `draw_indexed(0..9, 0, 0..blade_count)`); camera-facing
  twist; quadratic Bézier bend with clump variation and dual-wave wind gusts evaluated at current and previous
  time (`G.time.x`, `G.time.x - G.time.y`) for exact TAA velocity. Lighting matches `forward.wgsl` units: sun
  `G.sun_illum` with `sun_shadow` PCF, warm translucent backlight, `G.ambient_cube` sky ambient,
  `albedo/PI`, root AO `mix(0.45, 1.0, h_frac)`, pre-exposed by `G.exposure.x`. (Aerial perspective/fog is applied
  by the existing `sky_fog` composite over the depth this pass writes.)
- Renderer integration: `GrassPass` is drawn as pass `"grass"` after forward and before water/sky, with LOAD on
  `hdr[0]`, `velocity` (Rg16Float, exact motion vectors) and reverse-Z `depth` (compare `Greater`, depth write on);
  it refreshes `depth_copy` and uses a group-1 lighting bind group that samples `depth_copy` so live depth is
  never bound as both attachment and sampled texture. Pass timing is reported under `"grass"` in `FrameStats`.

### Tests (W5-8)

- Unit: `resources::tests::cutout_mips_preserve_alpha_coverage_where_naive_mips_drift_down` (64x64 synthetic
  leaf mask ~42% coverage at cutoff 0.43; cutout mips stay within ±0.05 while naive mips drift to 0 at mip 4),
  `passes::grass::tests::toroidal_wrap_matches_blueprint_bin_fixture` (S=40, centre (-2,3), anchor (19,-19) ->
  (-21,21); +20/-20 -> -20; -21 -> +19), `passes::grass::tests::anchor_grid_is_deterministic_and_inside_the_torus`.
- GPU headless: `renderer::tests::gpu_grass_renders_toroidal_field_and_center_motion_does_not_reallocate`
  (384x256, flat ground + 128 x 128 grass patch, radius 40, zero-density road stripe; 2 frames, checks green
  pixels, `"grass"` pass timing, and that moving `center_xz` by 10 m keeps anchor rebuilds = 1 and patch
  uploads = 1 with 0 GPU errors).

## W5-9a: hemisphere octahedral impostors + screen-door dither fade

### Screen-door dither fade (`inst.tint[3]`)

- `MeshInstance::tint[3]` is the screen-door fade alpha in `[0, 1]`. `1.0` is the opaque fast path (zero change for
  existing callers); `(0, 1)` discards a deterministic 4x4 Bayer pattern (`bayer4x4` / `dither_discard` in
  `shaders/common.wgsl`) in both `prepass.wgsl` and `forward.wgsl` using the same `@builtin(position) @invariant`
  pixel coordinate, so the depth-EQUAL forward test stays consistent; `<= 0.001` is skipped by `culling.rs`
  (treated as culled, zero draw calls). The complementary helper `dither_discard_complementary(t, p)` is the exact
  boolean complement of `dither_discard(1 - t, p)` for gap-free 3D-to-impostor cross-fades. Dither discards run
  after derivative computation in `forward.wgsl` so `dpdx`/`dpdy` stay in uniform control flow.
- `ImpostorInstance::with_fade_out(alpha)` sets standard fade-out; `with_fade_in(alpha)` sets negative fade for the
  complementary fade-in (`fade = 0.0` is culled, `fade = 1.0` opaque).

### Hemisphere octahedral impostors (`impostor.rs`, `passes/impostor.rs`, `shaders/impostor_bake.wgsl`, `shaders/impostor.wgsl`)

- `ImpostorDesc { grid, tile_size, yaw_rad, alpha_cutoff }` defaults to `5` x `128 px` tiles (a `640 x 640` atlas),
  `yaw_rad = 0`, `alpha_cutoff = 0.45`; `grid` is clamped to `3..=13` and `tile_size` to `32..=512`.
  `ImpostorBakePart { mesh, material, local }` supplies any uploaded mesh/material pairs in impostor object space.
- `Renderer::bake_impostor(&parts, &desc) -> Result<ImpostorId, String>` computes the combined transformed AABB
  (`center`, padded `radius = half_diagonal * 1.04`), renders every hemisphere view direction
  `hemisphere_capture_dir(i, j, grid, yaw_rad)` (`x = (i+j)/(g-1) - 1`, `z = (i-j)/(g-1)`, `y = max(0, 1-|x|-|z|)`,
  normalised and yawed around `+Y`) from an orthographic camera at `center + dir * 2 * radius` into an
  `Rgba8UnormSrgb` lighting-independent albedo+alpha atlas (hardware sRGB encodes linear albedo; alpha is 1 for
  covered texels, 0 transparent) and an `Rgba8Unorm` object-space normal+AO atlas, then runs a 5x5 cell-clamped
  edge-bleed pass (transparent texels copy the nearest opaque neighbour's RGB/normal/AO inside their own tile while
  keeping alpha 0, preventing dark halos and cross-cell bleed). `Renderer::impostor_meta(id)` returns
  `ImpostorMeta { center, radius, grid, tile_size, yaw_rad, alpha_cutoff, vram_bytes }`, with
  `vram_bytes = 2 * (grid * tile_size)^2 * 4` (e.g. 294,912 for 3x64, 3,276,800 for 5x128). The bake submits its
  own encoder and never mutates frame targets, history, globals, the shared instance buffer or pass state.
- `RenderFrame::impostors: &[ImpostorInstance]` (default `&[]`) draws through pass `[7a2]` right after `grass` and
  before `water`/`sky_fog`/`taa`, timed as `pass_names::IMPOSTORS` (`"impostors"`). It reuses a group-1 lighting
  bind group built over `targets.depth_copy` while writing `targets.depth.view` (same hazard-free pattern as
  `GrassPass`), loads `hdr[0]` + `velocity`, writes reverse-Z depth and exact unjittered TAA velocity, and is
  skipped (0 draws) when `frame.impostors` is empty or `debug_view != Lit`.
- CPU preparation frustum-culls each instance (sphere at `position + rot_yaw(meta.center, yaw) * scale` with radius
  `meta.radius * scale`), skips `|fade| <= 0.001` and invalid ids, groups survivors by `ImpostorId` in stable order,
  uploads one growable vertex buffer and issues **one instanced draw call per active `ImpostorId`** (2 triangles
  per impostor). The vertex shader builds the billboard basis from `to_cam` with the same `capture_basis` rule
  (signed `+Z` up reference for near-vertical views) and maps `+right -> +u`, `+up -> -v`. The fragment shader
  folds the object-space view direction onto the octahedral grid, blends the 2x2 neighbouring tiles weighted by
  alpha (albedo/normal/AO weighted by `w * a`, normalised by `a`), discards below `alpha_cutoff`, applies the
  screen-door fade, rotates the baked object normal by instance yaw, and shades with the forward lighting helpers
  (`make_surface` roughness 0.82, `sun_shadow`, `brdf_cos`, `0.22/PI` foliage translucency, `ambient_light`,
  `G.exposure.x`). Fog is applied by the existing `sky_fog` composite over the written depth.
- Tests: CPU `impostor::tests` cover the grid-3 worked blueprint case (centre straight up, corners on the horizon,
  degree round-trip across grids 3/5/7 and yaws 0/0.73/-1.9, orthonormal `capture_basis`, Bayer 0..15 coverage and
  exact complementary partition); GPU `renderer::tests::gpu_dither_fade_partial_and_zero_alpha_cull` measures the
  0.5 dither coverage (~50%) and zero-alpha cull (0 draws); GPU
  `renderer::tests::gpu_impostor_bake_orientation_lighting_silhouette_and_batching` verifies grid 3/64 and grid 5/128
  metadata/VRAM, upright green-above-brown orientation, ±25% silhouette match at azimuths 0/90/210 and elevation 35,
  noon vs dusk luminance change, byte-stable renderer state across baking, and 50 instances in 1 draw call.

## W6-0a: verified WGSL stdlib, cloud depth early-out & volumetric sun light shafts

### Verified WGSL stdlib (`shaders/lib/*.wgsl`, registered in `shader.rs`)

- `crates/nocturne_render/src/shaders/lib/hash_noise.wgsl`: integer PCG hashes
  (`std_pcg_u32`, `std_hash11/12/13/22/23/33`), `std_ign`, `std_r2_dither`, quintic fade helpers,
  value/gradient noise with analytic derivatives (`std_value_noise2_d`, `std_value_noise3`,
  `std_grad_noise2_d`, `std_grad_noise3`), `std_fbm2/3`, `std_ridged_fbm2`, `std_billow_fbm2`,
  `std_warped_fbm2`, `std_voronoi2`, `std_voronoi_border2`, `std_curl_noise2`. No `sin()` hashes.
- `crates/nocturne_render/src/shaders/lib/sdf.wgsl`: tagged `@exact` / `@bound` 2D and 3D SDF
  primitives (`sd_circle`, `sd_box2`, `sd_round_box2`, `sd_segment2`, `sd_sphere`, `sd_box`,
  `sd_round_box`, `sd_plane`, `sd_capsule`, `sd_cylinder`, `sd_torus`, `sd_capped_cone`,
  `sd_octahedron`, `sd_ellipsoid`) and operators (`op_smooth_union`, `op_smooth_union_cubic`,
  `op_smooth_intersection`, `op_smooth_subtraction`, `op_round`, `op_onion`, `op_repeat_limited3`).
  Zero-length vectors and `k <= 1e-6` degrade cleanly.
- `crates/nocturne_render/src/shaders/lib/color_fog.wgsl`: sRGB decode/encode, luminance, Oklab
  round-trip, cosine palette, triangular-PDF dither, Henyey-Greenstein / dual-lobe phase,
  `std_powder`, and singularity-safe `std_height_fog_optical_depth`.
- All three files are self-contained, registered in `shader::FILES`, validated standalone in
  `shader::VARIANTS` (naga, no GPU) and may be included from compute kernels or shaders.
- Docs: `docs/SHADER_SKILL.md` (authoring conventions, function index, hygiene, profiling/QA
  protocol) and `THIRD_PARTY_NOTICES.md` (MIT attribution for `gokayfem/shader-skills` and
  `gokayfem/glsl-studies`).

### Cloud depth-occluded early-out (`passes/clouds.rs`, `shaders/clouds.wgsl`)

`cs_clouds` now binds scene depth at group 0 binding 6 (`cloud_depth`). After the horizon
early-out, each reduced-res texel maps to its full-res depth footprint (`scale = render_dims /
out_dims`) expanded by 1 full-res pixel and samples 9 taps (corners, edge midpoints, centre).
When every tap is `> 0.0` (opaque terrain/building/foliage in reverse-Z), the texel writes
`vec4f(0,0,0,1)` and returns immediately; the 1-pixel expansion guarantees the composite bilinear
upsample never reads an uncomputed texel at a silhouette. The compute bind group is cached by
scene-depth view identity + cloud buffer generation (zero per-frame allocations). Duplicate local
`ign`/`hg_phase`/`dual_lobe_phase`/`powder` were replaced by the verified stdlib helpers with
identical constants (`g = 0.75 / -0.25`, back weight `0.35`, `powder(sigma_t * 0.3, cos_vs)`).

### Half-resolution volumetric sun light shafts (`passes/shafts.rs`, `shaders/shafts.wgsl`)

- Runs after clouds and before TAA on the Lit debug view, timed as `pass_names::SHAFTS`
  (`"shafts"`), gated by `RenderSettings::volumetric_fog_quality`: Off skips, Low = 12,
  Medium = 16, High = 24 raymarch steps. Also skips at night (`G.exposure.w <= 0.02`), sun below
  horizon (`G.celestial_sun.y <= 0.01`) or no shadows.
- Two half-render-resolution `Rgba16Float` buffers (`raw_tex`, `blur_tex`) reallocated only when
  render size changes (`ShaftsPass::resize` from `Renderer::new` and `rebuild_targets`). Raw RGB
  is un-pre-exposed kilonit radiance; alpha is linear scene distance (capped at 500 m).
- `cs_shafts` (8x8 compute): reconstructs the world ray from `G.inv_view_proj`, reads full-res
  scene depth at `min(gid * 2, depth_dims - 1)`, marches `[0.5, max_dist]` (110 m cap or scene hit)
  with IGN jitter; every second march sample uses one hardware shadow comparison tap (nearest
  sampler, no PCF) in the cascade slice containing it / the world layer (`bias + 0.0005`) and
  carries visibility to its neighbour (the bilateral blur + TAA hide the one-step offset), multiplied
  by cloud shadow attenuation (evaluated once at the ray midpoint), exponential height haze
  `exp(-max(p.y - cam.y + 8.0, 0.0) * 0.018)`, scattering sigma from `sky_horizon.w` clamped
  `[0.00025, 0.0025]` with low-sun boost `mix(0.28, 1.0, 1 - smoothstep(0.12, 0.55, sun_dir.y))`,
  sun colour `G.sun_illum.xyz / PI`, and single-scattering transmittance; output clamped to 2.5
  kilonits.
- `cs_shafts_blur` (8x8 compute): depth-aware 3x3 bilateral blur with
  `w = 1 / (0.04 + |r.a - c.a| / max(c.a, 0.5))`.
- `fs_shafts_composite`: additive fullscreen pass into `scene_color()` (`Src=One, Dst=One`) with
  a depth-aware 2x2 bilinear upsample against full-res linear scene depth, multiplied by
  `G.exposure.x` and guarded against NaN/Inf.
- Bind groups (`rays`, `blur`, `composite` private) are cached by scene-depth view identity,
  shadow-map view identity and buffer generation, so steady-state frames allocate zero bind groups.

### Tests (W6-0a)

- Unit naga validation (`shader::tests`): all embedded files, including standalone stdlib modules
  and the three shafts kernels, validate without a GPU.
- GPU QA suite `crates/nocturne_render/tests/shader_stdlib.rs` (skips gracefully without an adapter):
  `stdlib_sdf_exactness_and_eikonal`, `stdlib_hash_noise_and_derivatives`,
  `stdlib_color_and_fog_invariants`, `shafts_pass_levels_and_stability`.

## W5-10: High preset temporal upscaling & pass-budget shrink

- **High preset (`settings.rs`)**: renders at `render_scale = 0.80` (1536x960 -> 64% pixel shading cost at
  1920x1200) and reconstructs to display resolution through `Upscaler::Temporal` (TAAU-lite) with
  `sharpen = 0.36`, `drs_min_scale = 0.65`. **Ultra** stays native (`render_scale = 1.0`, `sharpen = 0.20`,
  `drs_min_scale = 0.85`). Medium also upsamples temporally (`0.80`, sharpen `0.38`, `drs_min = 0.60`);
  Low stays native (`1.0`) because its heavy passes are off. The temporal jitter sequence scales with the
  render/display ratio (`jitter_len(0.80, true) == 13`, native `8`).
- **TAAU-lite (`passes/taa.rs`, `shaders/taa.wgsl`)**: history lives at output size; the resolve samples
  `hdr[0]` at render size with the jittered 3x3 kernel centred on output pixel footprints, uses weighted
  moments for variance clipping, and shortens history across depth discontinuities so thin grass tips and
  dark tree silhouettes against bright sky stay crisp instead of shimmering or halo-ing.
- **Clouds quality scaling (`passes/clouds.rs`, `shaders/clouds.wgsl`)**: `CloudsPass` tracks
  `(render_size, quality)` and picks the cloud buffer resolution per tier: `Medium` (used by High) raymarches
  at `render_size / 3` with 14 primary + 2 light steps; `High`/Ultra uses `render_size / 2` with 28 + 3
  steps. Rays below the horizon (`ray_dir.y <= 0.005`) early-out before any noise fetch, and the composite
  bind group + compute bind group are cached (rebuilt only when target/cloud views change), with zero
  per-frame allocations.
- **GTAO (`passes/gtao.rs`)**: compute bind groups are cached keyed on target/resource view identity
  (rebuilt only on resize/render-scale change); the dead `stub` field warning is fixed and the pass runs at
  the 0.80 render size (768x480 half-res at 1920x1200).
- **Post (`passes/post.rs`)**: bloom pyramid and exposure metering work at `render_scale = 0.80`
  (validated for 1536x960 and 1920x1200). When temporal upscaling feeds an output-resolution image, the
  low-frequency bloom/meter chain runs at render resolution (`hdr[0]`) to save pixels; debug views bypass
  the spatial upscaler and sample the render-resolution buffer with a nearest sampler so per-pixel
  diagnostics (screen-door dither, normals, IDs) stay texel-exact.


## W6-4b: Unified Environment & Weather Framework + AAA weather realism

- **Foundation environment controller** (`crates/nocturne_world/src/environment.rs`): pure-CPU deterministic
  `EnvironmentController` (`Season`, `ClimateProfile`, `WeatherPreset`, `WorldEnvironmentSnapshot`) modelling
  time/calendar, seasonal daylight/temperature/snowline/foliage tint, climate weather probabilities + wind/fog
  baselines, smooth rain/snow intensity and wetness/puddle/snow accumulation lags, sweeping storm gust envelope,
  deterministic double-stroke lightning/thunder triggers, vehicle grip scaling (`1.0` dry → `0.78` wet rain →
  `0.58` blizzard snow/ice) and audio rain/wind/thunder outputs. `nocturne_world` keeps zero dependency on
  `nocturne_render`.
- **Organic puddles gated off vegetation** (`crates/nocturne_render/src/shaders/material_textures.wgsl`):
  domain-warped 4-octave gradient-noise `puddle_field` with `fwidth` anti-aliased shorelines (ported from
  bevy_atmos `wet.wgsl`, MIT/Apache-2.0), concentric raindrop ripple normals, and a greenness/vegetation
  suppression factor `veg = clamp((albedo.g - max(albedo.r, albedo.b)) * 4.5, 0, 1)` so puddles pool on cobbles,
  stone, dirt, asphalt and rocky hollows while green meadows only get damp soil — zero chrome sheets under grass.
- **Multi-layer precipitation** (`crates/nocturne_render/src/shaders/weather.wgsl`,
  `crates/nocturne_render/src/passes/weather.rs`): near `14x10x14 m` + far `34x16x34 m` toroidal rain shells
  (excluding the near box) with distance-compensated streak width `max(0.0024, dist * 0.00075)`,
  `fade *= 0.0024 / width` and `0.35 + 0.65 * pow(r, 3)` brightness variation; 32 distant wind-drifted
  translucent rain-curtain sheets at 28..110 m; storm gust/mist wisps; crisp near (0.4–1.0 cm) + deeper far
  (0.8–1.8 cm) tumbling snowflake shells with soft lamp halos; all depth-occluded and shelter-AABB excluded.
- **Brooding storm sky & damp horizon** (`sky.wgsl`, `clouds.wgsl`): at `cloud_coverage > 0.65` a multi-octave
  slate-grey stratus overcast deck replaces blue gaps behind the volumetric storm puffs (keeping the fixed
  `atmo_noise.rs` period math), storm puffs are muted to heavy slate grey, and distant geometry/horizon trees
  are softly veiled in cool storm mist.
- **Seasonal foliage, snow-laden canopies, grass flattening & storm sway** (`common.wgsl`, `forward.wgsl`,
  `impostor.wgsl`, `grass.wgsl`): `season_foliage_tint` re-hues leaf/impostor/grass albedo toward the season
  (neutral `[1,1,1]` identity default); upward-facing snow dusting on `FOLIAGE_CUTOUT`/`FOLIAGE_TWO_SIDED`
  canopies and impostors when `snow_cover > 0.1`; grass blades flatten and lay out inside toroidal track ruts
  plus stronger gust wave speed/bend when storm gust strength is high.
- **Proof captures/tools** (`tools/lab/src/cli.rs`, `tools/lab/src/terrainscene.rs`): `--season spring|summer|autumn|winter`
  parsed and wired through `EnvironmentController`, `blizzard_village_day` / `autumn_golden_hour` views added,
  and cobble lane strip lowered `0.032 m` so its edge sits flush in the hillside dirt/snow.

## W7-1A: GLB skins + GPU dual-quaternion skinning, exact skinned velocity, skinned shadows & blade trails

- **On-disk glTF data (`nocturne_asset::load_glb`, additive fields):** `ImportedModel::{skins, clips}`, `ImportedPart::{skin_index, skin_data}`, `SkinVertexData`, `ImportedSkin`, `ImportedJoint`, `ImportedSocket`, `ImportedClip`, `ImportedAnimChannel`, `ImportedChannelTarget`, `ImportedInterpolation`. `RenderFrame` and all existing public APIs are untouched; skinned rendering is installed through renderer-side snapshot setters.
- **CPU data types (`crates/nocturne_render/src/skinning.rs`):**
  - `DualQuatGpu` (32 B, `real` + `dual` xyzw; `from_mat4`, `from_trs` with exact rigid `qd = 0.5 * t_quat * qr`, `transform_point`, `transform_dir`).
  - `SkinnedMeshData { mesh, joints, weights }`, `SkinnedMeshId(pub u32)`.
  - `SkinnedInstance { mesh, material, transform, prev_transform, tint, flags, emissive, bones, prev_bones }` (flags use `InstanceFlags` bit values; `prev_bones` empty falls back to `bones`).
  - `TrailVertex { pos, color, uv }`, `TrailRibbon { vertices, indices, additive }`.
- **Renderer API (non-breaking, `RenderFrame` untouched):** `Renderer::upload_skinned_mesh`, `Renderer::set_skinned_instances`, `Renderer::clear_skinned_instances` (clears skinned instances and trail ribbons), `Renderer::set_trail_ribbons`, `Renderer::clear_trail_ribbons`, `Renderer::skinned_mesh_count`. Skinned meshes upload to their own vertex/index/skin-attribute buffers (slot 0 = 40-byte standard vertex; slot 1 = 16-byte `Uint16x4` joints @location(5) + `Unorm16x4` weights @location(6)). Each frame the bone palettes are packed into one current + one previous `DualQuatGpu` storage buffer with per-instance `SkinInstanceData` (144 B, group 3 private bindings 0-2; skinned shadow layers use group 3 bindings 0=shadow matrix, 1-3=skin data).
- **WGSL DQS (`shaders/skinned_common.wgsl` + `SKINNED` variants of `prepass.wgsl`, `shadow_depth.wgsl`, `forward.wgsl`):** 4-influence hemisphere-aligned blend (`dot(q0.real, qi.real) < 0` flips sign), normalization by `1/length(real)` and dual orthogonalization (`dual -= real * dot(real, dual)`); position, normal and tangent are skinned identically in every pass (`@invariant` clip position keeps forward depth-EQUAL bit-exact). Prepass skins current (`clip_nj`) and previous (`prev_clip_nj`) with the two palettes for exact per-vertex motion vectors; `shadow_depth` skins with the current palette so animated limbs/swords/wings cast dynamic shadows; `forward` reuses the existing PBR/weather/shadow hooks.
- **Skinned shadow refresh:** when any shadow-casting skinned instance exists, shadow cascades/world/lamp layers are refreshed every frame (static scenes keep the existing caching and draw calls; zero regression).
- **Ribbon trails (`passes/trails.rs`, `shaders/trail.wgsl`):** pass `"trails"` (`pass_names::TRAILS`) records into `hdr[0]` after sky/clouds/shafts and before TAA/bloom, depth-tested `GreaterEqual` with `depth_write_enabled = false`, additive HDR premultiplied or alpha blend; skipped with zero cost when no ribbons exist or outside the `Lit` debug view.
- **Perf measured (W7-1A test, 1280x800 High default, Intel LNL iGPU, AC power):** 2 x 30,000-tri/64-bone heroes + 10 x 4,000-tri/32-bone enemies add ~0.1-0.5 ms GPU across shadows+prepass+forward (test budget < 0.8 ms, target < 0.6 ms; 1920x1200 High optional run via `NOCTURNE_SKINNED_PERF_SIZE=1920x1200` measured ~0.40 ms), 0 wgpu validation errors.
- **Tests (W7-1A):** `crates/nocturne_render/tests/skinning_dqs.rs` — `dqs_180_degree_twist_preserves_cylinder_volume`, `skinned_shadow_moves_with_animated_limb`, `skinned_velocity_buffer_matches_bone_motion`, `blade_trail_ribbon_renders_hdr_emissive_arc`, `skinned_perf_budget_2_heroes_plus_10_enemies`; unit `skinning::tests` cover dual-quaternion round-trip and hemisphere-blended half twist.

## W8-1A: Reflective Architectural Glass + 3D Ray-Box Interior Parallax Mapping

- **Material API (`crates/nocturne_render/src/types.rs`, `crates/nocturne_render/src/resources.rs`):**
  - Additive `MaterialKind::InteriorGlass { room_depth, lit_ratio, mullion_width }` variant (`room_depth` relative to one UV bay, typical `0.65..1.25`; `lit_ratio` in `0.0..1.0`, typical `0.24..0.32`; `mullion_width` fraction of one UV bay, typical `0.05..0.11`).
  - Packed losslessly into the existing 96-byte `MaterialGpu` struct (`ids.y = 2u`, `terrain = [room_depth.to_bits(), lit_ratio.to_bits(), mullion_width.to_bits(), 0]`), keeping `RenderFrame` untouched and `Standard`/`Terrain` materials bit-identical with zero extra cost.
- **Shader (`crates/nocturne_render/src/shaders/interior_glass.wgsl`, included from `crates/nocturne_render/src/shaders/forward.wgsl` and registered in `crates/nocturne_render/src/shader.rs`):**
  - Tiled UV `uv_scaled = in.uv * m.params.z` maps `1.0` UV unit to one architectural room bay; supports both bottom-up architectural UVs and top-down glTF UVs with orthonormal `(T, B_up, N)` tangent frames.
  - **Structural mullions & spandrels:** outer vertical mullions (`mullion_width`), wider horizontal floor spandrels (`mullion_width * 1.4`), and a subtle upper transom bar shaded with full PBR brushed dark anodized aluminum/concrete (`direct` + `local` + `ambient` + bevel catchlights).
  - **Analytical 3D ray-box interior mapping:** intersects the camera view ray entering the recessed glass pane against `[0, 1] x [0, 1] x [0, room_depth]` to hit back wall, ceiling, floor, or side walls with corner AO, recessed ceiling LED troffers, clean procedural furniture/bookshelf/desk/monitor/partition silhouettes, and partially lowered horizontal Venetian blinds on ~35% of panes.
  - **Per-room deterministic hash & reflections:** PCG3D hash from `(cell_id, instance anchor + face)` selects varied interior light temperatures (warm tungsten, cool fluorescent, warm amber, cyber-cyan studio) vs deep cool slate-indigo dark rooms; blends Schlick Fresnel (`F0 = 0.05`) reflections over per-pane subtly pillowed glass normals using `sky_radiance`, `ambient_radiance`, urban horizon bounce, direct sun/moon GGX specular, local light specular, and rain streaks.
- **Tests (`crates/nocturne_render/tests/interior_parallax.rs`):**
  - `interior_glass_parallax_shifts_with_camera_angle` (verifies 3D interior parallax shift between `x = -2.5` and `x = +2.5` while mullions remain locked on the facade plane, 0 wgpu errors).
  - `interior_glass_fresnel_increases_at_grazing_angle` (verifies grazing sky reflection strongly exceeds head-on reflection, 0 wgpu errors).
  - `interior_glass_night_rain_tower_proof_capture` (renders a `1280x720` side-by-side 3D night-rain glass tower corner proof capture).




## W8-4A: Clean overcast night sky + real-time screen-space reflections (SSR)

- **Night sky/cloud fixes (`src/shaders/sky.wgsl`, `src/shaders/clouds.wgsl`, `src/passes/clouds.rs`):**
  procedural stars (`star_layer` + Milky Way) are attenuated by
  `(1 - smoothstep(0.25, 0.65, cloud_cov)) * (1 - smoothstep(0.05, 0.30, precip))`, so heavy rain/overcast
  nights show zero white star speckles. Night + overcast/rainy skies (`cloud_cov > 0.40` or `precip > 0.15`)
  smoothly lift the zenith into a smoky indigo-charcoal storm canopy grading to a misty urban-scatter horizon
  (zero pitch-black void). `CloudsPass` passes a night/precipitation `params2` uniform; `clouds.wgsl` softens
  night storm edge density/extinction and tonally compresses night cloud luminance into the same canopy so
  dense storm puffs never read as harsh white-grey polygon cutouts. Clear starry nights and day/golden-hour
  skies are unchanged.
- **SSR (`src/passes/ssr.rs`, `src/shaders/ssr.wgsl`, `src/targets.rs`, `src/passes/forward.rs`):**
  the forward pass writes a second `Rgba8Unorm` MRT attachment `ssr_normal_rough` (world normal * 0.5 + 0.5,
  final roughness after material wetness/puddle lowering; cleared to roughness 1). Before TAA, `SsrPass` copies
  `hdr[0]` -> `ssr_src`, dispatches a half-resolution compute kernel (early-out on sky depth or roughness > 0.48;
  28 jittered linear steps + 4 binary refinement steps along `reflect(-V, N)` against reverse-Z depth), and adds
  the premultiplied reflection (Schlick Fresnel boosted on glossy/wet surfaces, screen-edge and grazing fades,
  roughness attenuation `1 - smoothstep(0.04, 0.48, roughness)`, HDR firefly clamp 4.5) with a fullscreen smooth
  additive composite. Pass timing is reported as `ssr` (`pass_names::SSR`).
- **Tests (`tests/ssr_and_night_sky.rs`):**
  `overcast_night_rain_sky_has_no_star_speckles_or_white_cutouts` (HeavyRain midnight sky: zero isolated star
  speckles, zero bright cutouts, smooth low-contrast canopy; clear starry night still peaks with visible stars)
  and `wet_puddle_mirrors_overhead_neon_emitter_via_ssr` (wet rain-slicked asphalt floor reflects overhead
  magenta/cyan neon signs with >2.5x chroma boost vs dry matte floor, `ssr` pass recorded, 0 wgpu errors).
- **Measured GPU cost:** `ssr` pass = 0.52 ms average at 1920x1200 High (1536x960 render resolution) on the
  Intel LNL integrated GPU (budget < 0.8 ms), 0 wgpu validation errors.

## W9-B1: Reverse-Z Hi-Z depth pyramid + crisp roughness-gated Hi-Z SSR + environment fallback

- **Shared Hi-Z pyramid (`src/passes/hiz.rs`, `src/shaders/hiz.wgsl`, registered in `shader.rs`):**
  `passes::hiz::HiZPyramid` builds an `R32Float` mip chain (mip 0 full-res copy of reverse-Z scene depth,
  then conservative 2x2 MAX reductions; 6–8 mips down to at most 16x16) each frame when SSR is enabled.
  Hardware floor mip dimensions are matched (`mip_sizes_for`), and odd-dimension extra border texels are
  folded into the last coarse cell so no near occluder is dropped. Exposed through `HiZPyramid::{record,
  view, texture, mip_sizes, mip_count, generation}` and `Renderer::hiz()` for future occlusion / volumetric
  fog / contact-shadow reuse. Timed as `hiz` (`pass_names::HIZ`).
- **Hi-Z SSR (`src/passes/ssr.rs`, `src/shaders/ssr.wgsl`):**
  `cs_ssr_trace` runs at full render resolution: rays start at mip 0 and step up on clear cells / descend on
  intersections with affine reverse-Z screen depth, exact reverse-Z thickness in linear camera metres,
  backface and self-hit rejection, HDR soft-knee clamp, and iteration caps of 20/28/40/56 (High uses 40 at
  its 0.80 temporal-upscale render scale; native-scale Ultra uses 56). Roughness is hard-cut above 0.32 and
  low-gloss damp pixels get a short budget. Hits replace forward ambient specular using the analytic DFG
  estimate (no double counting); misses write zero delta (W9-B2 polish: forward's true ambient specular is
  left untouched — see the W9-B2 correction below). `cs_ssr_temporal` reprojects via the velocity buffer with 5-tap
  neighbourhood clamping into a ping-pong `Rgba16Float` history (exposure-ratio rescaled, reset on camera
  cuts/resizes). The composite pass replaces `hdr[0]` from the pre-SSR `ssr_src` copy with a clamped
  `scene + delta` result and a roughness-adaptive 3x3 normal/depth-aware bilateral filter: 0 blur for mirror
  puddles (`roughness < 0.08`), narrow blur scaling with roughness on damp surfaces (`c.a > 0.01`), and
  strict cutoff above 0.32. Bind groups are cached by target view identity / generation.
- **Sharp puddle vs damp asphalt (`src/shaders/material_textures.wgsl` `eval_weather_tracks`):** puddle mask
  uses low+medium frequency warped gradient fBm with a narrow anti-aliased shoreline; inside puddles
  roughness is 0.032–0.068 with flattened water-plane normal and subtle concentric rain ripples; outside,
  damp porous albedo keeps granular normals and settles to ~0.28–0.44 roughness (never plastic mirror).
- **Tests (`tests/hiz_ssr.rs`):** odd-resolution Hi-Z chain verified texel-exact against the CPU maximum
  reduction (321x201); night wet-street calibration capture + puddle/damp split capture written to
  `/data/nocturne-scratch/w9-city-b1/ssr_calibration_night.png` and `ssr_calibration_split.png` asserting 0
  wgpu errors, chroma/edge contrast and no confetti/dark voids; measured High preset (1536x960 render)
  `hiz` ~0.21 ms + `ssr` ~1.2 ms = ~1.4 ms total (budget <= 1.8 ms) on Intel LNL.

## W9-B2: SSR visual polish + 16-tile local shadow atlas + 3D volumetric froxel fog

### Part A — Hi-Z SSR calibration fixes (`src/shaders/ssr.wgsl`, `tests/hiz_ssr.rs`)

- **Dielectric water Fresnel:** `f0 = mix(0.02, 0.05, gloss)` replaces the old `mix(0.04, 0.30, gloss)` chrome
  metal reflectance; Schlick grazing still rises naturally to 1.0 on shallow puddles without silver overhead rims.
- **No miss fallback:** the boosted `ambient_est * 1.10 + cube_r * 0.30 + glow` silver fallback is removed. SSR
  misses (`!hit`) write `vec3f(0.0)` delta, leaving `forward.wgsl`'s true ambient specular untouched at screen borders.
- **No shoreline white rim:** the smooth roughness weight ramp reaches 0 well before `rough_cut` (`1 - smoothstep(0.06, 0.24, rough)`),
  so damp-to-puddle borders fade cleanly without a 1 px bright outline.
- **Conservative ambient-specular subtraction:** hit pixels replace at most
  `min(ambient_est * fresnel * replace_w, scene_px * 0.45) * hit_fade`, so dark reflections dim only the specular
  lobe and never crush the diffuse asphalt beneath to black. Calibration PNG:
  `/data/nocturne-scratch/w9-city-b1/ssr_calibration_night.png` (zero silver edges, zero white outlines, zero black blocks).

### Part B — 16-tile local shadow atlas (`src/passes/shadows.rs`, `shaders/shadow_sampling.wgsl`, `shaders/shadow_clear.wgsl`)

- **Layout:** one `2048x2048` `Depth32Float` atlas partitioned into a `4x4` grid of `512x512` tiles, reverse-Z
  (clear `0.0`, compare `GreaterEqual`). Spot lights with `casts_shadow` allocate 1 tile; point lights allocate
  six contiguous cube-face tiles (`+X,-X,+Y,-Y,+Z,-Z`) for braziers/streetlights. Up to 16 spot or mixed
  spot/point shadow casters coexist (e.g. 6 spots + 1 point brazier = 12 tiles).
- **Selection & budget:** lights are ranked by intensity/proximity to the camera focus with conservative
  camera-frustum sphere rejection. Newly selected/changed tiles refresh immediately; steady-state tiles refresh
  round-robin at `LOCAL_REFRESH_BUDGET = 4` tiles/frame with `LOCAL_REFRESH_PERIOD = 8` (skinned casters force refresh).
  Each refreshed tile is cleared in place with the depth-only `shadow_clear.wgsl` fullscreen pipeline writing
  reverse-Z `0.0` inside its viewport/scissor rect, then draws its frustum-culled shadow batches.
- **Sampling:** `shadow_sampling.wgsl` maps tile-local UVs through origin `(tile % 4, tile / 4) * tile_scale`
  and runs a clean 4-tap rotated comparison PCF with distance-proportional normal bias and perspective depth-slope
  bias. `spot_shadow` and `point_shadow` share the same `local_pcf`; `local_lights.wgsl` dispatches by light kind.
  The atlas is exposed on lighting group 1 binding 12 as `texture_depth_2d` (grass track map moved to grass's
  private group 3 binding 4 to stay within 16 sampled textures per stage). `SPOT_SLOTS` remains exported and all
  existing shadow tests/callers stay compatible.
- **Measured:** `shadows` pass 0.144 ms median at 1920x1200 High (1536x960 render) on Intel LNL (budget <= 0.6 ms),
  and `volumetric_shadows` proves zero light bleed through a solid wall (signed mean channel delta < 0.001/255).

### Part C — 3D volumetric froxel fog (`src/passes/volumetric_fog.rs`, `shaders/volumetric_fog.wgsl`)

- **Quality grid:** driven by `RenderSettings::volumetric_fog_quality` (`Level::{Off, Low, Medium, High, Ultra}`);
  frustum-aligned 3D `Rgba16Float` froxels at `96x54x32`, `128x72x48`, `160x90x64`, `160x90x96`, exponentially
  spaced `0.5 m .. 110 m`. `QualityPreset::High` now selects `Level::High` and `Ultra` selects `Level::Ultra`.
- **Pass 1 `cs_froxel_inject`:** per froxel, Halton(2,3,5) temporal-jittered world sample; density from
  `Environment::fog_density` + weather mist/rain boost, exponential height falloff `exp(-y/38)` and gentle
  drifting 3D value-noise wisps; in-scatter from the key sun/moon (HG phase `g = 0.45`, CSM cascade + world shadow
  map), clustered local spot/point lights (cluster buffer + 16-tile local atlas shadow lookup so lamps carve true
  3D cones and pillars/walls cut dark shadow wedges in air), and subtle ambient sky/urban fill (day-scaled).
  Temporal reprojection with `prev_view_proj` blends 85% history / 15% current and resets out-of-frustum, on
  camera cuts / `reset_history()` and on grid changes.
- **Pass 2 `cs_froxel_integrate`:** one thread per `(x, y)` column integrates front-to-back over depth slices
  with exact exponential slice thickness and Beer-Lambert transmittance, storing pre-exposed in-scattered
  radiance (rgb) and transmittance (a) into a 3D volume.
- **Pass 3 `fs_main` apply:** fullscreen trilinear lookup at `(uv, log_slice(view_depth))`, thresholded by scene
  depth (sky uses far depth), blending `scene * T + in_scatter` with `Src = One, Dst = SrcAlpha` directly into
  `hdr[0]` right after clouds/shafts and **before Hi-Z/SSR**, so wet puddles reflect the glowing fog cones too.
  Timed under `pass_names::VOLUMETRIC_FOG = "volumetric_fog"`; Off skips with zero GPU work. Bind groups are cached
  by resource view identity + internal volume generation; zero `unsafe`.
- **Measured:** `volumetric_fog` 1.055 ms median at 1920x1200 High (1536x960 render) on Intel LNL (budget <= 1.4 ms).

### Part D — Automated GPU calibration (`tests/volumetric_shadows.rs`)

- Night rainy alley calibration scene: wet puddle road, concrete alley walls, 3 opaque shadow-blocking pillars,
  6 shadowed overhead cyan/amber/magenta spot streetlamps, 1 shadowed point brazier, and rain mist. Captures
  `/data/nocturne-scratch/w9-city-b2/volumetric_cones_and_shadows.png` and `shadow_leak_check.png`.
- Assertions: 0 wgpu validation errors; cone brightness under a lamp axis is measurably above fog-off and dark
  ambient air outside cones; LocalOnly pillar-shadow ground luminance is `< 0.15` of the lit side (measured 0.0);
  solid-wall leak frame has signed mean channel delta `< 0.08 / 255` (measured < 0.001) and max channel diff <= 8
  (dither noise only); 1920x1200 High timing scopes exist for `shadows`, `volumetric_fog`, `hiz`, `ssr` with median
  budgets enforced. Verified full suite: 119 unit + 7 foliage + 5 headless + 3 hiz_ssr + 3 interior + 4 shader_stdlib
  + 5 skinning + 2 ssr_and_night_sky + 3 volumetric_shadows + 31 water + 7 weather_tracks = 189 passed, 1 ignored
  doc-test, 0 warnings, 0 unsafe.

## W9-B3: data-driven horizon skyglow, billowing under-lit clouds, filmic 3D LUT grade & puddle-shore polish

- **Data-driven horizon skyglow (`src/types.rs`, `src/globals.rs`, `shaders/common.wgsl`, `shaders/sky.wgsl`):**
  additive `Environment` fields `horizon_glow_color: Vec3` (linear tint, default `Vec3::ZERO`),
  `horizon_glow_intensity: f32` (default `0.0` = off) and `horizon_glow_falloff: f32` (angular elevation decay in
  1/radians, default `4.0`). Packed into one appended `Globals.horizon_glow: vec4f` (`xyz = color * intensity`,
  `w = falloff`; `GlobalsGpu` is now 1760 B). `fs_sky` blends a smoky multi-octave horizon band (one tileable fetch
  of the existing cirrus noise texture, cheap ALU) that decays smoothly from horizon to zenith; `fs_fog` dissolves
  distant skyline/terrain into the same horizontal haze with distance-weighted transition so city edges never cut
  against a black void. The glow is authored as a display-referred target divided by frame exposure in the shader,
  keeping the look consistent across night/dusk; default zero skips the branch entirely (existing scenes unchanged).
- **Billowing under-lit storm clouds (`shaders/clouds.wgsl`, `src/passes/clouds.rs`):**
  `CloudUniform.horizon_glow` carries the glow radiance + falloff. `cloud_density` now rotates the horizontal
  shape/detail projection off the wind grid, domain-warps both by the weather detail channel (breaking 6 km / 0.6 km
  tile repetition at grazing angles), folds the already-fetched 4/8/16-cell Worley bulb channels (`shape.gba`) into
  a multiplicative multi-octave billow field, and adds a billow term to detail erosion; high overcast/storm coverage
  boosts coverage into thick lumpy masses while fair-weather coverage (`<= 0.62`) is unchanged. The raymarch source
  adds a height-decaying `horizon_glow` underside illumination (strongest at cloud base, glowing from below like
  city light pollution on smog), and `fs_clouds_composite` preserves that coloured under-lighting on night storm
  decks instead of flattening it into the slate canopy (zero glow keeps the old slate/canopy mix).
- **Filmic 3D color-grading LUT + split tone / halation (`src/settings.rs`, `src/passes/post.rs`, `shaders/post.wgsl`):**
  - `ColorGrade { lut_strength, split_tone_shadow, split_tone_highlight, halation }` on `PostSettings::color_grade`;
    `Default` is pure identity (`lut_strength = 0`, zero split tones, halation 0).
  - `COLOR_LUT_SIZE = 16`, `COLOR_LUT_BYTES = 16384`, `ColorLutPreset::{Neutral, CyberpunkNoir, GoldenKingdom,
    SoulsAshen}` and `settings::color_lut_preset_bytes(preset)` build procedural `Rgba8Unorm` 16^3 LUTs (x = red,
    y = green, z = blue, x fastest; display-referred sRGB-encoded domain). `Renderer::set_color_lut(&[u8; 16384])`
    uploads a custom LUT (one persistent texture, no bind-group rebuild), `Renderer::set_color_lut_preset(preset)`
    uploads a built-in preset. Post samples the LUT trilinearly with `(15/16)*c + 0.5/16` texel-centre mapping
    after AgX/Neutral/ACES tonemapping and the existing contrast/saturation grade; `Neutral` lattice values are
    exact `i * 17` bytes. Optional additive display-space split tone (weighted shadows/highlights) and warm
    red-orange bloom-pyre halation (`ColorGrade::halation`, requires bloom) follow the LUT.
- **Puddle shoreline softening (`shaders/material_textures.wgsl`):** puddle normal flattening now uses a wider
  anti-aliased shoreline feather (`soft_n = max(0.022, fwidth(n) * 2.2)`) than the surface/roughness puddle mask,
  keeping the interior mirror razor-sharp while easing the damp rim so SSR/forward specular has no 1 px bright
  edge stairstep (albedo/roughness/ripple behavior inside the puddle is unchanged).
- **Tests (`tests/atmosphere_and_lut.rs`) + calibration captures:**
  - `neutral_lut_is_identity_within_half_lsb_mae`: two renderers stepped frame-identical, LUT disabled vs
    `ColorLutPreset::Neutral`; measured MAE 0.0165 LSB (0.000065 normalized), max diff 1 LSB, channels > 1 LSB = 0.
  - `night_skyglow_horizon_lifts_smoothly_and_lut_presets_grade`: night sky horizon luma 61.49 (glow off) ->
    89.29 (glow on), bands horizon->zenith `[89.29, 58.83, 44.72, 39.22]`, max row step 0.75 LSB; writes
    `/data/nocturne-scratch/w9-city-b3/night_skyglow_and_clouds.png` (wet puddle city, storm clouds, volumetric
    light cones, CyberpunkNoir LUT) and `/data/nocturne-scratch/w9-city-b3/lut_presets_strip.png` (4-panel
    Neutral / CyberpunkNoir / GoldenKingdom / SoulsAshen; MAE vs Neutral 3.74 / 4.07 / 5.71 LSB, CyberpunkNoir
    shadow B-R +0.082 vs Neutral +0.030, GoldenKingdom highlight R-B +0.033 vs +0.010, SoulsAshen chroma 8.22 vs
    13.71).
  - `lut_and_skyglow_gpu_cost_under_budget_1920x1200_high`: paired 1920x1200 High (1536x960 render) timing frames
    measure `post` ~1.886 -> 1.901 ms (+0.015) and `sky_fog` ~1.004 -> 1.032 ms (+0.028), total added
    +0.034..+0.101 ms across runs (budget < 0.15 ms).
  - Verified full suite: 119 unit + 3 atmosphere_and_lut + 7 foliage + 5 headless + 3 hiz_ssr + 3 interior +
    4 shader_stdlib + 5 skinning + 2 ssr_and_night_sky + 3 volumetric_shadows + 31 water + 7 weather_tracks = 192
    passed, 1 ignored doc-test, 0 warnings, 0 wgpu validation errors, 0 unsafe.

## W9 Track C1: Engine photorealism pass (two-layer clearcoat, weathering, contact grounding & true blacks)

100% engine-generic, data-driven shading upgrades (no game/map assumptions) that eliminate the
"smooth plastic / floating props / milky lifted blacks" look for any 3D scene. All new behavior is
backward-compatible by default (clearcoat 0, weathering 0 + dry weather, volumetric ambient scale 1.0,
existing LUT presets untouched unless opted in).

- **Two-layer PBR clearcoat (`src/types.rs`, `src/resources.rs`, `shaders/surface.wgsl`, `shaders/pbr.wgsl`,
  `shaders/ambient.wgsl`, `shaders/forward.wgsl`):**
  - `MaterialDesc::{clearcoat: f32, clearcoat_roughness: f32}` and
    `ImportedMaterialDesc::{clearcoat: f32, clearcoat_roughness: f32}` (defaults `0.0` / `0.08`; roughness
    clamped `0.04..=1.0`). Packed into the then-96-byte `MaterialGpu` (now 144 bytes with the appended
    organic PBR fields below) without new buffers or layout changes to the existing fields:
    `Material.emissive.w = clearcoat`, `Material.terrain.w = clearcoat_roughness` f32 bits.
  - `Surface` appends `clearcoat` / `clearcoat_roughness` at the end (existing `make_surface` callers stay
    compatible; `make_surface_coated` is used by the forward pass). Direct lighting evaluates a physically
    energy-conserving top dielectric clearcoat layer (GGX D + height-correlated Smith V + Schlick Fresnel
    F0 = 0.04) and attenuates the base diffuse/specular by `(1 - clearcoat * F_coat)`. Ambient lighting
    evaluates the coat split-sum dielectric DFG/RDG reflection with its own sharper reflection direction and
    attenuates the base indirect layers by the coat reflectance. With `clearcoat <= 0.0` both paths early-out
    cleanly (exact single-layer PBR output, zero lobe cost).
- **Micro-grain breakup & procedural weathering (`src/settings.rs`, `src/resources.rs`,
  `shaders/material_textures.wgsl`):**
  - New `MaterialSettings::weathering: f32` (`0.0..=1.0`, default `0.0`; packed into `MatKnobs.d.y`).
    The pass also runs automatically on steep surfaces when weather wetness/rain exceeds `0.05`.
    Skipped with zero texture fetches when both are off.
  - High-frequency porous roughness breakup (`±0.05..0.09` at ~5-15 cm from the two 8/24-cell grunge
    channels) plus a subtle micro-relief normal tilt in the local tangent plane (damped by wet film).
  - Steep walls (`|ng.y| < 0.45` fading to `0.55`): single anisotropically stretched multi-frequency grunge
    fetch creates vertical rain-runoff streaks: porous albedo stain darkening `0.72..1.0` and roughness
    lowered to `<= 0.14` strictly along narrow wet trickle channels while dry patches stay matte. Weather
    wetness on steep walls is masked to 22% so walls do not turn uniformly damp/glossy.
  - Bottom-up damp contact grime anchors surfaces in the lowest `0.75 m` above `MK.c.x` (`ground_y`),
    with organic breakup, darkening, slight roughness conditioning and gentle AO contact darkening.
  - **TAA texture sharpness:** all material texture samples use `eval_material_core`'s derivative scale
    `scale * 2^-0.25` under temporal upscaling (`render_scale < 1.0`), i.e. a clean negative mip bias of
    `log2(scale) - 0.25`, keeping photogrammetry cracks, pavers and brick mortar sharp at grazing angles.
    High/Ultra presets ship 16x material anisotropy (Low 4x, Medium 8x).
- **Stronger grounding (`src/passes/gtao.rs`, `shaders/shadow_sampling.wgsl`, `shaders/local_lights.wgsl`):**
  - GTAO defaults retuned for crisp short-range crevice occlusion: world radius `0.56 m` x `1.457`
    (`0.816 m` Low/Medium, `0.938 m` High/Ultra with the 1.15 tier multiplier), falloff `0.60`,
    final power `2.3`, thin-occluder compensation `0.28`, strength `1.0` (env overrides
    `NOCTURNE_AO_RADIUS/FALLOFF/POWER/THIN/STRENGTH` still work). Multi-bounce ambient contrast is
    unchanged (`ao_multibounce`) so crevices deepen without wide dark halos.
  - Sun contact shadow now marches in screen space with inverse-depth overlap tests (two divides total
    instead of a clip-space divide per step), fades only its final 12% (`smoothstep(0.88, 1.0, t)`), and is
    skipped when the key light illuminance is zero.
  - `local_contact_shadow` extends `contact_shadows != Off` to the **brightest local light** in
    `eval_local_lights`: a short 6-step screen-space ray (`reach = 0.35 m`, `lift = 3 mm + 2.5 mm * depth`)
    that subtracts the occluded fraction from the dominant local contribution (night streetlamps,
    storefronts, lamps). When GTAO is active, pixels with `ao > 0.97` (fully open, no screen occluder within
    the larger AO radius) skip the march; with GTAO off the 1x1 stub causes the ray to always run, so local
    contact shadows never depend on GTAO.
- **True photographic blacks (`src/types.rs`, `src/passes/volumetric_fog.rs`,
  `shaders/volumetric_fog.wgsl`, `src/settings.rs`):**
  - New `Environment::volumetric_ambient_scale: f32` (default `1.0`, backward-compatible; non-finite falls
    back to `1.0`, clamped `0..=4`), passed in `VfogUniform.fog_tuning.x`. It scales only the ambient
    sky/urban-fill scatter floor inside the volumetric fog inject kernel; direct sun/moon and local
    spot/point light in-scatter are untouched. Tune to `0.15..0.35` at night so unlit alcoves stay
    velvety dark while lamp cones remain richly visible.
  - `ColorLutPreset::CyberpunkNoir` refined with `lut_filmic_toe` (smooth quadratic toe only below ~0.58
    luma: deep rich blacks with preserved midtone detail) plus slightly stronger teal shadow separation
    and localized chroma highlight preservation. It remains a 16^3 display-referred LUT preset; Neutral is
    still bit-exact identity.
- **Automated photorealism calibration (`crates/nocturne_render/tests/photoreal_materials.rs`):**
  - Night calibration scene: high-relief procedural asphalt/concrete floor + weathered concrete wall,
    resting matte-concrete, wooden and rusted-metal crates, matte-concrete / rusted-metal / dark metallic
    clearcoat car-paint spheres, night streetlamp spot + cool rim spot, wetness/rain weather, volumetric
    fog (`volumetric_ambient_scale = 0.22`) and CyberpunkNoir grade. Captures:
    - `/data/nocturne-scratch/w9-photoreal/c1_calibration/material_and_grounding_qa.png` (1280x720)
    - `/data/nocturne-scratch/w9-photoreal/c1_calibration/contact_shadow_comparison.png` (1920x540,
      contact shadows OFF left vs ON right under the same night local light)
  - Assertions/measurements: clearcoat=1.0 vs clearcoat=0.0 on the same dark metallic sphere raises the
    peak luma `10.77 -> 22.55` (2.09x) and top-1% peak mean `2.00 -> 2.15` (1.08x) in an unclipped
    exposure; local-light contact shadows darken the 3 cm contact seam under both resting blocks
    (concrete ratio `0.433`, wood `0.634`, average `0.533 < 0.65`); zero wgpu validation errors and all
    pass timings finite.
  - Cost test at 1920x1200 High (1536x960 render, adjacent alternating-order paired 18-iteration
    medians) measures the combined clearcoat + weathering + local-light contact-shadow added forward cost
    at `+0.258..+0.289 ms` median (`+0.294 ms` p90 on the clean final run; budget `< 0.5 ms`), with
    per-feature breakdown (last run: weather `+0.156 ms`, local contact shadow `+0.123 ms`, clearcoat
    `+0.026 ms`; timing noise included).
  - Full render suite includes the two new GPU tests: 194 passed, 1 ignored doc-test across unit and
    integration binaries, 0 warnings, 0 wgpu validation errors, 0 unsafe.

## Wave 7 Pillars 2–3: reflection probe fallback & organic PBR shading

- **Reflection probe / environment cubemap fallback (`src/reflection_probe.rs`, `src/layouts.rs`,
  `src/passes/sky.rs`, `shaders/ambient.wgsl`, `shaders/lighting_bindings.wgsl`):**
  - `ReflectionProbeDesc` (re-exported from `lib.rs`) holds a linear HDR 6-face cube (`+X,-X,+Y,-Y,+Z,-Z`,
    row-major `size x size`, `1..=256`), `intensity`, optional `center`/`extents` box bounds and `box_project`.
    Constructors: `from_faces(size, &[[f32; 3]])` (sanitizing/padding bad data),
    `solid_gradient(size, top, horizon, ground)` and `from_octahedral(size, &[[f32; 3]])`; builders
    `with_intensity`, `with_bounds`, `with_box_project`.
  - `Renderer::set_reflection_probe(&mut self, Option<&ReflectionProbeDesc>)` uploads an `Rgba16Float`
    `TextureViewDimension::Cube` with a deterministic GGX-prefiltered roughness mip chain (32-sample
    Hammersley GGX prefilter per mip). `None` binds a 1×1 black cube fallback with `probe_weight = 0` and
    leaves `ambient_light` bit-identical to the analytic sky/ground environment.
  - Group 1 binding 13 is the cube texture; binding 14 is a small uniform (`weight, max_mip, intensity,
    box_project`, `center`, `extents`). `GlobalsGpu` stays at 1760 B. The sun/moon sky-view LUTs were packed
    into binding 7 as one `texture_2d_array` so the fragment stage stays at exactly 16 sampled textures.
  - When a probe is active, `ambient_light` blends its roughness-filtered sample into both base specular
    and clearcoat reflection (with optional world-space box-projection parallax corrected lookup).
- **Organic PBR shading (`src/types.rs`, `src/resources.rs`, `shaders/{common,surface,pbr,material_textures,forward,local_lights,ambient}.wgsl`):**
  - `MaterialDesc` appends `subsurface: f32` (`0.0..=1.0`, default `0.0`), `subsurface_color: [f32; 3]`
    (default `[1.0, 0.35, 0.20]`), `sheen: f32` (`0.0..=1.0`, default `0.0`),
    `sheen_roughness: f32` (`0.08..=1.0`, default `0.5`) and `sheen_color: [f32; 3]` (default white).
    `MaterialGpu` grows from 96 to 144 bytes (three appended `vec4` fields, 16-byte aligned, layout matches
    WGSL `Material`); imported materials keep neutral organic defaults.
  - **Subsurface (`subsurface > 0`)**: energy-conserving wrap diffuse + view-dependent backlit transmission
    `pow(clamp(dot(v, -l - n * 0.35), 0.0, 1.0), 3.0) * subsurface * subsurface_color` (tinted by diffuse
    albedo / π) driven by the key sun/moon light (with a soft `0.22` shadow floor so thin wings/ears/leaves
    glow when backlit) and clustered local lights. `subsurface <= 0` takes the exact legacy PBR path.
  - **Sheen (`sheen > 0`)**: Estevez-Kulla Charlie NDF + Neubelt visibility grazing lobe in `brdf_cos` plus
    an ambient grazing environment sheen term in `ambient_light`, attenuated by `1 - metallic`.
    `subsurface <= 0 && sheen <= 0` early-outs with zero extra lobe work and bit-identical shading.
  - `photoreal_materials.rs` adds two GPU tests: `reflection_probe_fallback_illuminates_glossy_sphere_without_ssr`
    (SSR off, metallic+clearcoat sphere: base RGB `[0.12, 0.12, 0.12]` -> probe RGB
    `[191.6, 143.0, 242.0]`, clearing the probe restores the analytic baseline; 0 wgpu errors) and
    `organic_subsurface_backlit_and_cloth_sheen_lobe` (backlit skin sphere luma `73.11 -> 114.72`, R/B
    `2.27 -> 2.70`; dark cloth sphere grazing rim `7.49 -> 78.55` (10.5×) with center `11.36 -> 12.89`).

### Entry points (Wave 7)

| Name | Signature | When to use |
|---|---|---|
| `ReflectionProbeDesc` | `pub struct ReflectionProbeDesc` | Environment cubemap description (linear HDR faces, intensity, optional box bounds) for `Renderer::set_reflection_probe`. |
| `ReflectionProbeDesc::from_faces` | `pub fn from_faces(size: u32, faces_rgb_f32: &[[f32; 3]]) -> Self` | Six-face linear RGB cube (`+X,-X,+Y,-Y,+Z,-Z`), sanitized/padded safely. |
| `ReflectionProbeDesc::solid_gradient` | `pub fn solid_gradient(size: u32, top: [f32; 3], horizon: [f32; 3], ground: [f32; 3]) -> Self` | Baked procedural vertical sky/ground gradient probe. |
| `ReflectionProbeDesc::from_octahedral` | `pub fn from_octahedral(size: u32, octa_rgb_f32: &[[f32; 3]]) -> Self` | Convert a square octahedral linear RGB map into six cube faces. |
| `Renderer::set_reflection_probe` | `pub fn set_reflection_probe(&mut self, probe: Option<&crate::reflection_probe::ReflectionProbeDesc>)` | Install or clear (`None`) the roughness-prefiltered reflection probe fallback behind Hi-Z SSR. |

