//! The renderer: owns every pass, the resource tables and the per-frame orchestration.
//!
//! FRAME ORDER (docs/ARCHITECTURE.md 5.5). Each `// [n]` marker below is where that step is called; to add a
//! pass: create passes/<name>.rs, add a field, construct it in `Renderer::new`, and add three lines in
//! `render_impl`:   `let s = self.timer.begin(&mut enc, pass_names::X); self.x.record(&mut ctx, &mut enc); self.timer.end(&mut enc, s);`
//!
//! Guide: `frame-graph--google-filament`. We deliberately do NOT build a dependency-graph compiler: the pass list is
//! fixed and ordered, transient targets are owned by `Targets`. What we kept from Filament: the declared, ordered
//! pass list, per-pass resource ownership, and "culled passes cost nothing" (settings-gated passes return early).

use crate::culling::{CullContext, CullView, DrawBatch};
use crate::globals::{GlobalsGpu, GlobalsInput, HistoryMatrices};
use crate::gpu::Gpu;
use crate::layouts::BindLayouts;
use crate::passes::{self, clouds::CloudsPass, clusters::ClusterPass, decals::DecalsPass, forward::ForwardPass, grass::GrassPass, gtao::GtaoPass, impostor::ImpostorPass, particles::ParticlesPass, post::PostPass, prepass::PrepassPass, shafts::ShaftsPass, shadows::ShadowPass, sky::SkyPass, ssr::SsrPass, taa::TaaPass, tracks::TracksPass, trails::TrailPass, ui::UiPass, volumetric_fog::VolumetricFogPass, water::WaterPass, weather::WeatherPass, Counters, PassCtx, PrepareCtx};
use crate::weather::{GroundTrackStamp, WeatherState, MAX_SHELTER_BOXES};
use crate::resources::{MaterialTable, MeshPool};
use crate::skinning::{SkinnedGpu, SkinnedInstance, SkinnedMeshData, SkinnedMeshId, TrailRibbon};
use crate::settings::{DebugView, RenderSettings};
use crate::targets::{render_size_for, Targets};
use crate::timing::{pass_names, PassStat, PassTimer};
use crate::types::*;
use glam::Vec2;
use nocturne_core::{MeshData, profiler};
use std::time::Instant;

/// Statistics for one rendered frame. GPU numbers arrive a few frames late unless `set_sync_timings(true)`.
#[derive(Clone, Debug, Default)]
pub struct FrameStats {
    /// CPU time spent inside `render` (recording + submit), milliseconds.
    pub cpu_ms: f32,
    /// GPU time span from the first to the last timed pass of the latest completed frame. 0 when unavailable.
    pub gpu_ms: f32,
    pub gpu_timing_available: bool,
    /// Per pass CPU (this frame) and GPU (latest completed frame) times, stable names in `timing::pass_names`.
    pub passes: Vec<PassStat>,
    /// Draw calls and triangles summed over every pass that drew (prepass and forward both count).
    pub draw_calls: u32,
    pub triangles: u64,
    /// Triangles of the main camera view alone (each triangle once, viewmodel included): what one geometry pass of the
    /// camera draws. `triangles - 2 * triangles_main_view` is roughly what the shadow passes drew.
    pub triangles_main_view: u64,
    /// Main-view instances that changed LOD level since the previous frame (popping candidates).
    pub lod_switches: u32,
    /// Main-camera instances that survived culling (viewmodels included) / were rejected.
    pub instances_drawn: u32,
    pub instances_culled: u32,
    pub batches: u32,
    pub lights: u32,
    pub render_size: (u32, u32),
    pub output_size: (u32, u32),
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    output_format: wgpu::TextureFormat,
    output_size: (u32, u32),
    settings: RenderSettings,
    pending: Option<RenderSettings>,
    /// Floor height / compound radius reported by the content loader (dirt skirt), used when the settings leave `ground_radius` 0.
    content_ground: Option<(f32, f32)>,
    layouts: BindLayouts,
    pool: MeshPool,
    materials: MaterialTable,
    targets: Targets,
    globals_buf: wgpu::Buffer,
    instance_buf: wgpu::Buffer,
    instance_cap: u64,
    frame_bg: wgpu::BindGroup,
    lin_sampler: wgpu::Sampler,
    cull: CullContext,
    main_batches: Vec<DrawBatch>,
    vm_batches: Vec<DrawBatch>,
    // passes ([n] = position in the frame order)
    shadows: ShadowPass,   // [2]
    prepass: PrepassPass,  // [3]
    gtao: GtaoPass,        // [4]
    clusters: ClusterPass, // [5]
    sky: SkyPass,          // [6] LUTs, [8] sky + fog
    forward: ForwardPass,  // [7]
    grass: GrassPass,      // [7a] wave 5: GPU toroidal Bézier grass after opaque, before water/sky
    impostor: ImpostorPass, // [7a2] wave 5: hemisphere octahedral impostors after grass, before water/sky
    water: WaterPass,      // [7b] wave 4: after the opaque scene, before sky + fog
    gi: crate::gi::GiVolume, // probe bounce light (updated on the CPU each frame, read by ambient.wgsl)
    /// Optional render-space point that GI probes centre on instead of `frame.camera.pos` (top-down/isometric
    /// games centre them on their ground play focus while the camera eye sits far above the ground).
    lighting_focus: Option<glam::Vec3>,
    clouds: CloudsPass,    // [8]
    shafts: ShaftsPass,    // [8b] wave 6: half-res volumetric sun light shafts after clouds, before TAA
    volumetric_fog: VolumetricFogPass, // [8b2] 3D volumetric froxel fog after clouds/shafts, before Hi-Z/SSR
    taa: TaaPass,          // [9] moved up: resolve now runs BEFORE transparents (docs/WAVE3.md section 7)
    decals: DecalsPass,    // [10a]
    particles: ParticlesPass, // [10b]
    weather_pass: WeatherPass, // [10c] wave 6 W6-4: GPU precipitation (rain/snow)
    tracks: TracksPass,    // [7a-] wave 6 W6-4: GPU toroidal ground deformation tracks (before opaque)
    trails: TrailPass,     // [8c] wave 7 W7-1A: additive/alpha blade ribbon trails before TAA/bloom
    ssr: SsrPass,          // [8d] W8-4A: screen-space reflections for wet puddles / glossy surfaces, before TAA
    reflection_probe: crate::reflection_probe::ReflectionProbeResources, // group 1 binding 13 fallback
    reflection_probe_buf: wgpu::Buffer, // group 1 binding 14: params/center/extents
    skinning: SkinnedGpu,  // wave 7 W7-1A: GPU dual-quaternion skinning resources
    skinned_instances: Vec<SkinnedInstance>,
    trail_ribbons: Vec<TrailRibbon>,
    weather: WeatherState,
    season_tint: [f32; 3],
    shelter_boxes: Vec<nocturne_core::Aabb>,
    post: PostPass,        // [11]
    ui: UiPass,            // [12]
    timer: PassTimer,
    sync_timings: bool,
    frame_index: u32,
    history: Option<HistoryMatrices>,
    exposure: crate::exposure::ExposureController,
    drs: crate::drs::Drs,
    offscreen: Option<(wgpu::Texture, wgpu::TextureView, (u32, u32))>,
    timestamps: bool,
}

const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

impl Renderer {
    pub fn new(gpu: &Gpu, output_format: wgpu::TextureFormat, width: u32, height: u32, settings: RenderSettings) -> Self {
        let device = gpu.device.clone();
        let queue = gpu.queue.clone();
        let layouts = BindLayouts::new(&device);
        let pool = MeshPool::new(&device);
        let mut materials = MaterialTable::new(&device, &queue, &layouts.material, gpu.bc_textures);
        materials.set_sampling(&device, &layouts.material, settings.anisotropy, settings.texture_mip_skip());
        let output_size = (width.max(1), height.max(1));
        let targets = Targets::new(&device, output_size, settings.render_scale);
        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<GlobalsGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instance_cap = 4096;
        let instance_buf = Self::make_instance_buf(&device, instance_cap);
        let frame_bg = Self::make_frame_bg(&device, &layouts, &globals_buf, &instance_buf, &materials.buffer);
        let lin_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let skinning = SkinnedGpu::new(&device);
        let shadows = ShadowPass::new(&device, &queue, &layouts);
        let prepass = PrepassPass::new(&device, &layouts, &skinning.skin_layout);
        let gtao = GtaoPass::new(&device, &queue);
        let clusters = ClusterPass::new(&device, &queue);
        let sky = SkyPass::new(&device, &queue, &layouts);
        let forward = ForwardPass::new(&device, &layouts, &skinning.skin_layout);
        let grass = GrassPass::new(&device, &layouts);
        let impostor = ImpostorPass::new(&device, &layouts);
        let water = WaterPass::new(&device, &queue, &layouts);
        let gi = crate::gi::GiVolume::new(&device);
        let mut clouds = CloudsPass::new(&device, &queue, &layouts);
        clouds.resize(&device, targets.render_size); // match the real initial size (not just a later rescale)
        let mut shafts = ShaftsPass::new(&device, &layouts);
        shafts.resize(&device, targets.render_size);
        let volumetric_fog = VolumetricFogPass::new(&device, &layouts);
        let decals = DecalsPass::new(&device, &layouts);
        let particles = ParticlesPass::new(&device, &layouts);
        let weather_pass = WeatherPass::new(&device, &layouts);
        let tracks = TracksPass::new(&device);
        let trails = TrailPass::new(&device, &layouts);
        let ssr = SsrPass::new(&device);
        let reflection_probe = crate::reflection_probe::ReflectionProbeResources::fallback(&device, &queue);
        let reflection_probe_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("reflection probe uniforms"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&reflection_probe_buf, 0, &[0u8; 48]);
        materials.set_tracks_view(&device, &layouts.material, tracks.track_view().clone());
        let taa = TaaPass::new(&device);
        let post = PostPass::new(&device, &queue, &layouts);
        let ui = UiPass::new(&device, &queue);
        let timer = PassTimer::new(&device, gpu.timestamps, gpu.timestamp_period_ns);
        Self {
            device,
            queue,
            output_format,
            output_size,
            settings,
            pending: None,
            content_ground: None,
            layouts,
            pool,
            materials,
            targets,
            globals_buf,
            instance_buf,
            instance_cap,
            frame_bg,
            lin_sampler,
            cull: CullContext::default(),
            main_batches: Vec::new(),
            vm_batches: Vec::new(),
            shadows,
            prepass,
            gtao,
            clusters,
            sky,
            forward,
            grass,
            impostor,
            water,
            gi,
            lighting_focus: None,
            clouds,
            shafts,
            volumetric_fog,
            decals,
            particles,
            weather_pass,
            tracks,
            trails,
            ssr,
            reflection_probe,
            reflection_probe_buf,
            skinning,
            skinned_instances: Vec::new(),
            trail_ribbons: Vec::new(),
            weather: WeatherState::default(),
            season_tint: [1.0, 1.0, 1.0],
            shelter_boxes: Vec::new(),
            taa,
            post,
            ui,
            timer,
            sync_timings: false,
            frame_index: 0,
            history: None,
            exposure: Default::default(),
            drs: crate::drs::Drs::new(Self::drs_config(&settings)),
            offscreen: None,
            timestamps: gpu.timestamps,
        }
    }

    fn make_instance_buf(device: &wgpu::Device, cap: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: cap * std::mem::size_of::<crate::culling::InstanceGpu>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn make_frame_bg(device: &wgpu::Device, l: &BindLayouts, globals: &wgpu::Buffer, inst: &wgpu::Buffer, mats: &wgpu::Buffer) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame (group 0)"),
            layout: &l.frame,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: inst.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: mats.as_entire_binding() },
            ],
        })
    }

    /// `depth` is what binding 10 (`prepass_depth`) samples. Normally the live depth target; the water pass WRITES
    /// that target, so it gets a second group that samples `targets.depth_copy` instead (a texture cannot be an
    /// attachment and a sampled binding in the same pass).
    fn make_lighting_bg(&self, depth: &wgpu::TextureView) -> wgpu::BindGroup {
        let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        use wgpu::BindingResource as R;
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lighting (group 1)"),
            layout: &self.layouts.lighting,
            entries: &[
                e(0, R::TextureView(&self.shadows.map_view)),
                e(1, R::Sampler(&self.shadows.sampler)),
                e(2, self.shadows.uniform.as_entire_binding()),
                e(3, self.clusters.light_buffer.as_entire_binding()),
                e(4, self.clusters.cluster_buffer.as_entire_binding()),
                e(5, R::TextureView(self.gtao.ao_view())),
                e(6, R::Sampler(&self.lin_sampler)),
                e(7, R::TextureView(&self.sky.sky_lut_view)),
                e(9, R::TextureView(&self.sky.aerial)),
                e(10, R::TextureView(depth)),
                e(11, R::TextureView(&self.gi.view)),
                e(12, R::TextureView(&self.shadows.local_atlas_view)),
                e(13, R::TextureView(&self.reflection_probe.view)),
                e(14, self.reflection_probe_buf.as_entire_binding()),
            ],
        })
    }

    // ---------------------------------------------------------------- public API

    pub fn resize(&mut self, width: u32, height: u32) {
        let size = (width.max(1), height.max(1));
        if size == self.output_size {
            return;
        }
        self.output_size = size;
        self.drs.reset();
        self.rebuild_targets();
    }

    pub fn settings(&self) -> &RenderSettings {
        self.pending.as_ref().unwrap_or(&self.settings)
    }

    /// Applied at the start of the next frame.
    pub fn set_settings(&mut self, s: RenderSettings) {
        self.pending = Some(s);
    }

    pub fn upload_mesh(&mut self, mesh: &MeshData) -> MeshId {
        self.pool.upload(&self.device, &self.queue, mesh)
    }

    /// Upload a mesh with up to 4 levels of detail (LOD 0 = full detail first). The cull step picks a level per
    /// instance from projected bounding-sphere size scaled by `RenderSettings::lod_bias`.
    pub fn upload_mesh_lods(&mut self, lods: &[&MeshData]) -> MeshId {
        self.pool.upload_lods(&self.device, &self.queue, lods)
    }

    /// Replace an existing mesh's geometry in place, reusing its fixed vertex/index slot via `queue.write_buffer`.
    /// Bounds, centre and radius are refreshed for culling. Fails without touching anything when the mesh is too
    /// large for the slot (`MeshId` is invalid, or it needs more vertices or indices than the original upload).
    pub fn update_mesh(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), String> {
        self.pool.update_in_place(&self.queue, id, mesh)
    }

    /// Announce how many materials are about to be created so the texture arrays are allocated once at the right
    /// size (otherwise they grow in steps of 8 layers with a GPU copy each time).
    pub fn reserve_materials(&mut self, count: u32) {
        self.materials.reserve(count);
    }

    /// VRAM, compression and cache figures for the material textures.
    pub fn texture_stats(&self) -> crate::resources::TextureStats {
        self.materials.stats
    }

    /// Edge length of the material texture arrays (0 before the first material).
    pub fn texture_size_px(&self) -> u32 {
        self.materials.texture_size()
    }

    /// Bake a hemisphere octahedral impostor atlas from uploaded mesh/material parts (wave 5 W5-9a). Submits its
    /// own GPU work and never mutates frame targets, history, globals or the shared instance buffer.
    pub fn bake_impostor(&mut self, parts: &[crate::impostor::ImpostorBakePart], desc: &crate::impostor::ImpostorDesc) -> Result<crate::impostor::ImpostorId, String> {
        self.impostor.bake(&self.device, &self.queue, &self.pool, &self.materials, &self.frame_bg, parts, desc)
    }

    /// Metadata of a baked impostor (`None` for an invalid id).
    pub fn impostor_meta(&self, id: crate::impostor::ImpostorId) -> Option<crate::impostor::ImpostorMeta> {
        self.impostor.meta(id)
    }

    /// Tell the renderer where the flat floor of the level is (world y) and how far from the origin it extends, so the
    /// dirt-skirt overlay knows which vertical faces touch the ground. Optional; the skirt is off without it.
    pub fn set_ground_level(&mut self, y: f32, radius: f32) {
        self.content_ground = Some((y, radius));
    }

    pub fn textures_compressed(&self) -> bool {
        self.materials.is_compressed()
    }

    /// Install (or clear with `None`) the reflection probe / environment fallback cubemap behind Hi-Z SSR.
    /// `None` binds a 1x1 fallback cube with `probe_weight = 0`, keeping ambient radiance bit-identical.
    pub fn set_reflection_probe(&mut self, probe: Option<&crate::reflection_probe::ReflectionProbeDesc>) {
        self.reflection_probe = match probe {
            Some(desc) => crate::reflection_probe::ReflectionProbeResources::upload(&self.device, &self.queue, desc),
            None => crate::reflection_probe::ReflectionProbeResources::fallback(&self.device, &self.queue),
        };
    }

    pub fn create_material(&mut self, desc: &MaterialDesc) -> MaterialId {
        self.materials.create(&self.device, &self.queue, &self.layouts.material, desc)
    }

    /// Material from imported assets: textures of any size in the hero arrays, or factors only (game shell, wave 3).
    pub fn create_imported_material(&mut self, desc: &crate::resources::ImportedMaterialDesc) -> MaterialId {
        self.materials.create_imported(&self.device, &self.queue, &self.layouts.material, desc)
    }

    /// Announce how many imported-texture materials are coming so the hero arrays are allocated once.
    pub fn reserve_hero_materials(&mut self, count: u32) {
        self.materials.reserve_hero(count);
    }

    /// W7-1A: upload a skinned mesh (geometry + JOINTS_0 / WEIGHTS_0) once. Returns its handle for
    /// [`Renderer::set_skinned_instances`].
    pub fn upload_skinned_mesh(&mut self, data: &SkinnedMeshData) -> SkinnedMeshId {
        self.skinning.upload(&self.device, &self.queue, data)
    }

    /// W7-1A: install this frame's skinned instances (cloned snapshot; call again to animate, or
    /// [`Renderer::clear_skinned_instances`] to stop drawing skinned geometry). `RenderFrame` is untouched.
    pub fn set_skinned_instances(&mut self, instances: &[SkinnedInstance]) {
        self.skinned_instances.clear();
        self.skinned_instances.extend_from_slice(instances);
    }

    /// W7-1A: remove every skinned instance and trail ribbon (back to the static-only fast path).
    pub fn clear_skinned_instances(&mut self) {
        self.skinned_instances.clear();
        self.trail_ribbons.clear();
    }

    /// W7-1A: install this frame's blade/claw ribbon trails (rendered additively into HDR before TAA/bloom).
    pub fn set_trail_ribbons(&mut self, ribbons: &[TrailRibbon]) {
        self.trail_ribbons.clear();
        self.trail_ribbons.extend_from_slice(ribbons);
    }

    /// W7-1A: remove all trail ribbons without touching the skinned instances.
    pub fn clear_trail_ribbons(&mut self) {
        self.trail_ribbons.clear();
    }

    /// Number of uploaded skinned meshes (W7-1A diagnostics).
    pub fn skinned_mesh_count(&self) -> usize {
        self.skinning.mesh_count()
    }

    /// Render to `target` (must be `output_format`, output size).
    pub fn render(&mut self, frame: &RenderFrame, target: &wgpu::TextureView) -> FrameStats {
        let fmt = self.output_format;
        self.render_impl(frame, target, fmt, None).0
    }

    /// Offscreen render + readback to tightly packed RGBA8 (sRGB-encoded) at output size.
    pub fn render_to_rgba8(&mut self, frame: &RenderFrame) -> Vec<u8> {
        self.render_to_rgba8_with_stats(frame).0
    }

    pub fn render_to_rgba8_with_stats(&mut self, frame: &RenderFrame) -> (Vec<u8>, FrameStats) {
        let size = self.output_size;
        if self.offscreen.as_ref().map(|o| o.2) != Some(size) {
            let t = passes::simple_2d_texture(&self.device, "offscreen output", size, OFFSCREEN_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let v = t.create_view(&Default::default());
            self.offscreen = Some((t, v, size));
        }
        let (tex, view, _) = self.offscreen.take().unwrap();
        let (stats, px) = self.render_impl(frame, &view, OFFSCREEN_FORMAT, Some(&tex));
        self.offscreen = Some((tex, view, size));
        (px.unwrap_or_default(), stats)
    }

    /// Forget the previous frame's matrices (camera cut): velocity becomes zero on the next frame.
    pub fn reset_history(&mut self) {
        self.exposure.reset();
        self.post.reset_metering();
        self.taa.reset();
        self.ssr.reset();
        self.volumetric_fog.reset();
        self.history = None;
    }

    /// When true, `render` waits for the GPU and reads this frame's GPU timings immediately (benchmarks).
    pub fn set_sync_timings(&mut self, on: bool) {
        self.sync_timings = on;
    }

    pub fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    pub fn gpu_timestamps_available(&self) -> bool {
        self.timestamps
    }
    pub fn output_size(&self) -> (u32, u32) {
        self.output_size
    }
    /// Shared reverse-Z Hi-Z depth pyramid (built each frame when SSR is enabled).
    pub fn hiz(&self) -> &crate::passes::hiz::HiZPyramid {
        self.ssr.hiz()
    }
    pub fn render_size(&self) -> (u32, u32) {
        self.targets.render_size
    }
    pub fn mesh_count(&self) -> usize {
        self.pool.meshes.len()
    }
    pub fn material_count(&self) -> u32 {
        self.materials.count
    }
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }
    /// Install the UI glyph atlas (8-bit coverage). Called by the UI layer once.
    /// Hand over the static scene that bounce light is computed from (`None` turns probe light off). Tracing
    /// starts on a worker thread; shading switches from the global ambient to probe light when results arrive.
    pub fn set_gi_source(&mut self, source: Option<crate::gi::GiSource>) {
        self.gi.set_source(source);
    }

    /// True while probe light is still being computed for the current camera and lighting. Capture tools render
    /// until this is false so pictures are repeatable.
    pub fn gi_pending(&self) -> bool {
        self.gi.pending()
    }

    /// Point (render space) that probe GI grids follow instead of the camera eye. `None` (default) uses
    /// `frame.camera.pos`, keeping existing behaviour for first-person and close third-person games.
    pub fn set_lighting_focus(&mut self, focus: Option<glam::Vec3>) {
        self.lighting_focus = focus.filter(|f| f.is_finite());
    }

    /// The current GI lighting focus override, if any.
    pub fn lighting_focus(&self) -> Option<glam::Vec3> {
        self.lighting_focus
    }

    /// Translate the GI probe grids when the game shifts its floating render origin (delta = old - new origin).
    pub fn shift_gi_origin(&mut self, delta: glam::Vec3) {
        self.gi.shift_origin(delta);
    }

    pub fn set_ui_font_atlas(&mut self, w: u32, h: u32, coverage: &[u8]) {
        self.ui.set_font_atlas(&self.device, &self.queue, w, h, coverage);
    }

    /// Install the current dynamic weather state (rain/snow intensity, wetness, puddles, snow cover, storm wind,
    /// fog boost, cloud coverage override, lightning flash). The renderer derives all shader parameters from it.
    pub fn set_weather(&mut self, weather: &WeatherState) {
        self.weather = *weather;
    }

    /// The currently installed weather state.
    pub fn weather(&self) -> &WeatherState {
        &self.weather
    }

    /// Upload a custom 16x16x16 `Rgba8Unorm` colour-grading LUT (x = red, y = green, z = blue, x fastest). Values
    /// are display-referred sRGB-encoded bytes applied after tonemapping when `PostSettings::color_grade.lut_strength`
    /// is greater than zero. The renderer keeps one LUT texture, so calling this replaces the previous table.
    pub fn set_color_lut(&mut self, data: &[u8; crate::settings::COLOR_LUT_BYTES]) {
        self.post.set_color_lut(&self.queue, data);
    }

    /// Upload one of the built-in procedural filmic colour-grading LUT presets (`Neutral`, `CyberpunkNoir`,
    /// `GoldenKingdom`, `SoulsAshen`). Pair with `PostSettings::color_grade.lut_strength` > 0 to opt in.
    pub fn set_color_lut_preset(&mut self, preset: crate::settings::ColorLutPreset) {
        let data = crate::settings::color_lut_preset_bytes(preset);
        self.post.set_color_lut(&self.queue, &data);
    }

    /// Install the multiplicative seasonal foliage/grass tint (linear RGB). Default is `[1.0, 1.0, 1.0]`
    /// (neutral, zero visual change); e.g. autumn golden-amber `[1.62, 0.70, 0.22]`, winter frost `[0.66, 0.72, 0.80]`.
    pub fn set_season_tint(&mut self, tint: [f32; 3]) {
        self.season_tint = [
            if tint[0].is_finite() { tint[0].clamp(0.0, 4.0) } else { 1.0 },
            if tint[1].is_finite() { tint[1].clamp(0.0, 4.0) } else { 1.0 },
            if tint[2].is_finite() { tint[2].clamp(0.0, 4.0) } else { 1.0 },
        ];
    }

    /// The currently installed seasonal foliage/grass tint.
    pub fn season_tint(&self) -> [f32; 3] {
        self.season_tint
    }

    /// Install up to 16 generic indoor/roof exclusion AABBs (render space). Points inside these boxes get zero
    /// outdoor exposure: interiors stay 100% dry, puddle-free, snow-free and rain/snow-particle-free.
    pub fn set_shelter_boxes(&mut self, boxes: &[nocturne_core::Aabb]) {
        self.shelter_boxes.clear();
        for b in boxes.iter().take(MAX_SHELTER_BOXES) {
            if b.is_valid() && b.min.is_finite() && b.max.is_finite() {
                self.shelter_boxes.push(*b);
            }
        }
    }

    /// The currently installed shelter exclusion boxes.
    pub fn shelter_boxes(&self) -> &[nocturne_core::Aabb] {
        &self.shelter_boxes
    }

    /// Queue one ground deformation stamp (wheel rut / footprint) for the next frame's toroidal tracks pass.
    pub fn stamp_ground_track(&mut self, stamp: GroundTrackStamp) {
        self.tracks.push_stamp(stamp);
    }

    /// Forget all ground deformation tracks (cleared on the next frame).
    pub fn clear_ground_tracks(&mut self) {
        self.tracks.clear();
    }

    // ---------------------------------------------------------------- internals

    /// Render scale in force: the configured one, or the dynamic-resolution controller's choice (bounded by `drs_min_scale` and `render_scale`).
    fn scale_for(&self, s: &RenderSettings) -> f32 {
        if s.dynamic_resolution {
            self.drs.scale().clamp(s.drs_min_scale.min(s.render_scale), s.render_scale)
        } else {
            s.render_scale
        }
    }

    fn drs_config(s: &RenderSettings) -> crate::drs::DrsConfig {
        crate::drs::DrsConfig { target_ms: s.drs_target_ms, min_scale: s.drs_min_scale, max_scale: s.render_scale, step: 0.05 }
    }

    /// Latest GPU timing for the dynamic-resolution controller: whole frame and the part that scales with render pixels.
    fn drs_sample(&self, s: &RenderSettings) -> Option<crate::drs::DrsSample> {
        let total = self.timer.last_gpu_total?;
        let mut pixel = 0.0;
        for (n, ms) in &self.timer.last_gpu {
            let scales = matches!(*n, pass_names::PREPASS | pass_names::GTAO | pass_names::FORWARD | pass_names::GRASS | pass_names::IMPOSTORS | pass_names::SKY | pass_names::CLOUDS | pass_names::HIZ | pass_names::SSR | pass_names::TRANSPARENT)
                || (*n == pass_names::TAA && s.upscaler == crate::settings::Upscaler::Spatial);
            if scales {
                pixel += *ms;
            }
        }
        Some(crate::drs::DrsSample { gpu_ms: total, pixel_ms: pixel })
    }

    fn rebuild_targets(&mut self) {
        self.targets = Targets::new(&self.device, self.output_size, self.scale_for(&self.settings));
        self.gtao.resize(&self.device, self.targets.render_size);
        self.clouds.resize(&self.device, self.targets.render_size);
        self.shafts.resize(&self.device, self.targets.render_size);
        self.ssr.reset_targets();
        self.history = None;
    }

    fn apply_pending(&mut self) {
        if let Some(s) = self.pending.take() {
            self.drs.set_config(Self::drs_config(&s));
            let rescale = render_size_for(self.output_size, self.scale_for(&s)) != self.targets.render_size;
            let resample = s.anisotropy != self.settings.anisotropy || s.texture_detail != self.settings.texture_detail;
            self.settings = s;
            if resample {
                self.materials.set_sampling(&self.device, &self.layouts.material, s.anisotropy, s.texture_mip_skip());
            }
            if rescale {
                self.rebuild_targets();
            }
        }
    }

    fn render_impl(&mut self, frame: &RenderFrame, target: &wgpu::TextureView, target_format: wgpu::TextureFormat, readback: Option<&wgpu::Texture>) -> (FrameStats, Option<Vec<u8>>) {
        let t_total = Instant::now();
        let _prof = profiler::scope("render");
        // Weather boosts (storm wind, mist/fog density and cloud coverage override) are applied to a local copy of
        // the frame environment so every pass (sky, clouds, shafts, foliage) sees them without changing RenderFrame.
        let mut patched_env = frame.env;
        patched_env.wind += self.weather.wind_boost;
        patched_env.fog_density = (patched_env.fog_density + self.weather.fog_boost).max(0.0);
        if let Some(c) = self.weather.cloud_coverage_override {
            let oc = c.clamp(0.0, 1.0);
            patched_env.cloud_coverage = oc;
            // An overcast storm sky blocks most direct sunlight and dims/desaturates sky+ambient light so rain and
            // blizzard captures read as moody storm weather without changing RenderFrame/Environment.
            let sun_dim = 1.0 - 0.68 * oc;
            let moon_dim = 1.0 - 0.42 * oc;
            patched_env.sun_illuminance *= sun_dim;
            patched_env.moon_illuminance *= moon_dim;
            patched_env.sun_outer_illuminance *= 1.0 - 0.70 * oc;
            patched_env.sky_zenith *= 1.0 - 0.32 * oc;
            patched_env.sky_horizon *= 1.0 - 0.26 * oc;
            for v in &mut patched_env.ambient_cube {
                *v *= 1.0 - 0.30 * oc;
            }
            patched_env.ambient_fill *= 1.0 - 0.18 * oc;
        }
        let patched_frame = RenderFrame {
            camera: frame.camera,
            time: frame.time,
            dt: frame.dt,
            env: patched_env,
            instances: frame.instances,
            lights: frame.lights,
            particles: frame.particles,
            decals: frame.decals,
            lines: frame.lines,
            ui: frame.ui,
            water: frame.water,
            grass: frame.grass,
            impostors: frame.impostors,
        };
        let frame = &patched_frame;
        self.apply_pending();
        if self.settings.dynamic_resolution && render_size_for(self.output_size, self.scale_for(&self.settings)) != self.targets.render_size {
            self.rebuild_targets(); // dynamic resolution moved the scale (quantised, spaced out by the controller)
        }
        self.frame_index = self.frame_index.wrapping_add(1);
        self.timer.begin_frame();
        let settings = self.settings;
        let render_size = self.targets.render_size;

        // ---- [1] lights, globals, cull + batch (main camera, viewmodel, shadow cascades), upload
        let t_cull = Instant::now();
        self.shadows.select_spots(frame, &settings); // lamps that cast shadows this frame (lighting)
        let light_count = self.clusters.prepare(&self.queue, frame, &settings, render_size, &self.shadows.spot_assign); // [5] CPU part runs early: its count feeds globals
        let jitter: Vec2 = if settings.taa { self.taa.jitter(self.frame_index, render_size, &settings) } else { Vec2::ZERO };
        // Exposure (lighting): target EV from the environment, optionally steered by the post pass's measurement.
        let exposure = self.exposure.update(frame.env.ev100, frame.env.exposure_bias, self.post.measured_log2_luminance(), settings.auto_exposure, frame.dt);
        let gi_focus = self.lighting_focus.unwrap_or(frame.camera.pos);
        self.tracks.prepare(Vec2::new(gi_focus.x, gi_focus.z), frame.dt, self.weather.snow_intensity);
        self.gi.update(&self.queue, gi_focus, &frame.env, settings.gi_quality != crate::settings::Level::Off && settings.debug_view == DebugView::Lit, frame.dt);
        let (globals, new_history) = GlobalsGpu::build(&GlobalsInput {
            camera: &frame.camera,
            env: &frame.env,
            settings: &settings,
            render_size,
            output_size: self.output_size,
            jitter,
            history: self.history,
            time: frame.time,
            dt: frame.dt,
            frame_index: self.frame_index,
            light_count,
            exposure,
            gi: self.gi.uniforms(),
            weather: self.weather,
            track_origin_xz: self.tracks.origin(),
            track_size_m: passes::tracks::TRACK_SPAN_M,
            track_strength: self.tracks.strength(),
            track_active: self.tracks.is_active(),
            shelter_boxes: &self.shelter_boxes,
            foliage_season_tint: self.season_tint,
            wind_gust_strength: (self.weather.wind_boost.length() / 4.0).clamp(0.0, 1.0),
        });
        self.queue.write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(&globals));
        let probe_uniform: [f32; 12] = [
            self.reflection_probe.params[0],
            self.reflection_probe.params[1],
            self.reflection_probe.params[2],
            self.reflection_probe.params[3],
            self.reflection_probe.center[0],
            self.reflection_probe.center[1],
            self.reflection_probe.center[2],
            0.0,
            self.reflection_probe.extents[0],
            self.reflection_probe.extents[1],
            self.reflection_probe.extents[2],
            0.0,
        ];
        self.queue.write_buffer(&self.reflection_probe_buf, 0, bytemuck::cast_slice(&probe_uniform));

        let mut mat = settings.material;
        if mat.ground_radius == 0.0 {
            if let Some((y, r)) = self.content_ground {
                mat.ground_y = y;
                mat.ground_radius = r;
            }
        }
        self.materials.set_knobs(&self.queue, &mat);
        self.cull.begin_frame();
        self.cull.view_px_height = self.output_size.1 as f32;
        self.cull.min_instance_px = settings.min_instance_px;
        self.cull.main_lod_bias = settings.lod_bias;
        self.main_batches.clear();
        self.vm_batches.clear();
        let main_view = CullView {
            frustum: Some(crate::culling::Frustum::from_view_proj(&globals.view_proj)),
            eye: frame.camera.pos,
            forward: frame.camera.forward(),
            require: InstanceFlags::NONE,
            exclude: InstanceFlags::VIEWMODEL,
            lod_bias: settings.lod_bias,
            tan_half_fov: (frame.camera.fov_y * 0.5).tan(),
        };
        let main_stats = self.cull.cull_sort_batch(frame.instances, &self.pool, &main_view, &mut self.main_batches);
        let vm_view = CullView { frustum: None, eye: frame.camera.pos, forward: frame.camera.forward(), require: InstanceFlags::VIEWMODEL, exclude: InstanceFlags::NONE, lod_bias: 0.0, tan_half_fov: 0.0 };
        let vm_stats = self.cull.cull_sort_batch(frame.instances, &self.pool, &vm_view, &mut self.vm_batches);
        let main_view_tris = crate::culling::batch_triangles(&self.pool, &self.main_batches) + crate::culling::batch_triangles(&self.pool, &self.vm_batches);
        if std::env::var_os("NOCTURNE_CULL_REPORT").is_some() {
            // Heaviest main-view batches: (triangles, mesh id, lod, instances).
            let mut rows: Vec<(u64, u32, u8, u32)> = self.main_batches.iter().filter_map(|b| {
                let rec = self.pool.get(b.mesh)?;
                let l = &rec.lods[(b.lod as usize).min(rec.lod_count.saturating_sub(1) as usize)];
                Some(((l.index_count / 3) as u64 * b.instance_count as u64, b.mesh.0, b.lod, b.instance_count))
            }).collect();
            rows.sort_by(|a, b| b.0.cmp(&a.0));
            for r in rows.iter().take(10) {
                eprintln!("[cull report] {:>8} tris  mesh {:<4} lod {} x{}", r.0, r.1, r.2, r.3);
            }
        }
        self.skinning.prepare(&self.device, &self.queue, &self.skinned_instances, &self.pool);
        self.trails.prepare(&self.device, &self.queue, &self.trail_ribbons);
        {
            let mut pctx = PrepareCtx { device: &self.device, queue: &self.queue, frame, settings: &settings, pool: &self.pool, globals: &globals, cull: &mut self.cull, skinning: &self.skinning };
            self.shadows.prepare(&mut pctx); // [2] CPU part: cascade fit + per-cascade cull
        }
        // One storage buffer for every view's instances.
        let need = self.cull.arena.len().max(1) as u64;
        if need > self.instance_cap {
            while self.instance_cap < need {
                self.instance_cap *= 2;
            }
            self.instance_buf = Self::make_instance_buf(&self.device, self.instance_cap);
            self.frame_bg = Self::make_frame_bg(&self.device, &self.layouts, &self.globals_buf, &self.instance_buf, &self.materials.buffer);
        }
        if !self.cull.arena.is_empty() {
            self.queue.write_buffer(&self.instance_buf, 0, bytemuck::cast_slice(&self.cull.arena));
        }
        self.timer.cpu_scope(pass_names::CULL, t_cull.elapsed().as_secs_f32() * 1000.0);

        self.gtao.prepare(&self.device, render_size, settings.gtao_quality); // AO resources must exist before the lighting bind group
        let lighting_bg = self.make_lighting_bg(&self.targets.depth.view);
        let water_lighting_bg = if frame.water.is_empty() { None } else { Some(self.make_lighting_bg(&self.targets.depth_copy.view)) };
        let grass_active = settings.debug_view == DebugView::Lit
            && frame.grass.and_then(|g| g.patch.as_ref()).is_some()
            && frame.grass.is_some_and(|g| g.radius_m.is_finite() && g.radius_m > 0.0);
        let grass_lighting_bg = if grass_active { Some(self.make_lighting_bg(&self.targets.depth_copy.view)) } else { None };
        let impostor_active = settings.debug_view == DebugView::Lit && !frame.impostors.is_empty();
        let impostor_lighting_bg = if impostor_active { Some(self.make_lighting_bg(&self.targets.depth_copy.view)) } else { None };
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        let debug_scene = settings.debug_view == DebugView::Lit;
        let mut resolved = 0usize;
        let counters;
        {
            let mut ctx = PassCtx {
                device: &self.device,
                queue: &self.queue,
                frame,
                settings: &settings,
                targets: &self.targets,
                layouts: &self.layouts,
                pool: &self.pool,
                frame_bg: &self.frame_bg,
                lighting_bg: &lighting_bg,
                material_bg: &self.materials.bind_group,
                main_batches: &self.main_batches,
                viewmodel_batches: &self.vm_batches,
                globals: &globals,
                skinning: &self.skinning,
                counters: Counters::default(),
            };
            // [1b] wave 6 W6-4: toroidal ground tracks update (scroll / stamp / snow decay / blit) before opaque shading.
            if self.tracks.wants_record() {
                let s = self.timer.begin(&mut enc, pass_names::TRACKS);
                self.tracks.record(&mut ctx, &mut enc);
                self.timer.end(&mut enc, s);
            }
            // [2] shadow cascades
            let s = self.timer.begin(&mut enc, pass_names::SHADOWS);
            self.shadows.record(&mut ctx, &mut enc);
            self.timer.end(&mut enc, s);
            // [3] depth + normal/roughness + velocity prepass
            let s = self.timer.begin(&mut enc, pass_names::PREPASS);
            self.prepass.record(&mut ctx, &mut enc);
            self.timer.end(&mut enc, s);
            // [4] GTAO
            let s = self.timer.begin(&mut enc, pass_names::GTAO);
            self.gtao.record(&mut ctx, &mut enc);
            self.timer.end(&mut enc, s);
            // [5] light clustering (GPU part)
            let s = self.timer.begin(&mut enc, pass_names::CLUSTERS);
            self.clusters.record(&mut ctx, &mut enc);
            self.timer.end(&mut enc, s);
            // [6] atmosphere LUT upkeep
            let s = self.timer.begin(&mut enc, pass_names::ATMOSPHERE);
            self.sky.update_luts(&mut ctx, &mut enc);
            self.timer.end(&mut enc, s);
            // [7] opaque forward PBR
            let s = self.timer.begin(&mut enc, pass_names::FORWARD);
            self.forward.record(&mut ctx, &mut enc);
            self.timer.end(&mut enc, s);
            // [7a] GPU toroidal Bézier grass (wave 5): after opaque forward, writes HDR + depth + velocity.
            if let Some(gbg) = grass_lighting_bg.as_ref() {
                let s = self.timer.begin(&mut enc, pass_names::GRASS);
                self.grass.record(&mut ctx, &mut enc, gbg, self.tracks.track_view());
                self.timer.end(&mut enc, s);
            }
            // [7a2] Hemisphere octahedral impostors (wave 5): after grass and before water/sky/TAA.
            if let Some(ibg) = impostor_lighting_bg.as_ref() {
                let s = self.timer.begin(&mut enc, pass_names::IMPOSTORS);
                self.impostor.record(&mut ctx, &mut enc, ibg);
                self.timer.end(&mut enc, s);
            }
            // [7b] water (wave 4). Copies the opaque colour + depth, then draws the surface with depth write, so
            // everything after it (fog, clouds, TAA, particles) treats water as ordinary geometry.
            if let (true, Some(wbg)) = (debug_scene, water_lighting_bg.as_ref()) {
                let s = self.timer.begin(&mut enc, pass_names::WATER);
                self.water.record(&mut ctx, &mut enc, wbg);
                self.timer.end(&mut enc, s);
            }
            // [8] sky + fog composite, clouds
            if debug_scene {
                let s = self.timer.begin(&mut enc, pass_names::SKY);
                self.sky.record(&mut ctx, &mut enc);
                self.timer.end(&mut enc, s);
                let s = self.timer.begin(&mut enc, pass_names::CLOUDS);
                self.clouds.record(&mut ctx, &mut enc);
                self.timer.end(&mut enc, s);
                if settings.volumetric_fog_quality != crate::settings::Level::Off {
                    let s = self.timer.begin(&mut enc, pass_names::SHAFTS);
                    self.shafts.record(&mut ctx, &mut enc, &self.shadows.map_view, &self.shadows.uniform);
                    self.timer.end(&mut enc, s);
                    // [8b2] 3D volumetric froxel fog (3D local light cones/shadows in rain/mist) before Hi-Z/SSR.
                    let s = self.timer.begin(&mut enc, pass_names::VOLUMETRIC_FOG);
                    self.volumetric_fog.record(
                        &mut ctx,
                        &mut enc,
                        &self.shadows.map_view,
                        &self.shadows.local_atlas_view,
                        &self.shadows.sampler,
                        &self.shadows.uniform,
                        &self.clusters.light_buffer,
                        &self.clusters.cluster_buffer,
                    );
                    self.timer.end(&mut enc, s);
                }
            }
            // [8c] wave 7 W7-1A: additive/emissive ribbon trails into HDR scene colour before TAA/bloom.
            if debug_scene && !self.trails.is_empty() {
                let s = self.timer.begin(&mut enc, pass_names::TRAILS);
                self.trails.record(&mut ctx, &mut enc);
                self.timer.end(&mut enc, s);
            }
            // [8d] W9-B1 reverse-Z Hi-Z screen-space reflections: build the shared depth pyramid, copy
            // scene_color, trace at full render resolution through Hi-Z, temporally reproject with the
            // velocity buffer, and additive-composite with a roughness-adaptive filter right before TAA.
            if debug_scene && settings.ssr_quality != crate::settings::Level::Off {
                let s = self.timer.begin(&mut enc, pass_names::HIZ);
                self.ssr.record_hiz(&mut ctx, &mut enc);
                self.timer.end(&mut enc, s);
                let s = self.timer.begin(&mut enc, pass_names::SSR);
                self.ssr.record(&mut ctx, &mut enc);
                self.timer.end(&mut enc, s);
            }
            // [9] TAA resolve
            let s = self.timer.begin(&mut enc, pass_names::TAA);
            if settings.taa && self.taa.record(&mut ctx, &mut enc) {
                resolved = 1;
            } else {
                self.taa.skipped();
            }
            self.timer.end(&mut enc, s);
            // [10] transparents: decals (first; they modify the look of the opaque surfaces underneath), then
            // particle sprites and debug lines. Moved AFTER the TAA resolve (docs/WAVE3.md section 7): drawn into
            // whatever buffer the frame is carrying forward from here (the TAA output when it ran, else `hdr[0]`
            // directly when TAA is off — in that case `G.jitter` is already zero, so `view_proj == view_proj_nj`
            // and the sizes already match, which is why the particles/decals shaders always use the UNJITTERED
            // matrix and a `FxParams.depth_scale` ratio rather than assuming any particular path was taken).
            // Skipped for non-Lit debug views, same as sky/clouds above.
            if debug_scene {
                let (transp_target, transp_size): (&wgpu::TextureView, (u32, u32)) =
                    if resolved == 1 { (self.taa.output_view().unwrap(), self.taa.output_size().unwrap()) } else { (&self.targets.hdr[0].view, self.targets.render_size) };
                let s = self.timer.begin(&mut enc, pass_names::TRANSPARENT);
                self.decals.record(&mut ctx, &mut enc, transp_target, transp_size);
                self.particles.record(&mut ctx, &mut enc, transp_target, transp_size, frame.camera.pos, frame.camera.forward());
                self.timer.end(&mut enc, s);
                // Wave 6 W6-4: GPU precipitation runs in the transparents stage, skipped entirely when dry/snow-free.
                if self.weather.has_precipitation() {
                    let s = self.timer.begin(&mut enc, pass_names::WEATHER);
                    self.weather_pass.record(&mut ctx, &mut enc, transp_target, transp_size);
                    self.timer.end(&mut enc, s);
                }
            }
            // [11] bloom + exposure metering, then upscale + tonemap -> target
            let s = self.timer.begin(&mut enc, pass_names::BLOOM);
            self.post.record_bloom(&mut ctx, &mut enc, self.taa.output_view().zip(self.taa.output_size()));
            self.timer.end(&mut enc, s);
            let s = self.timer.begin(&mut enc, pass_names::POST);
            self.post.record(&mut ctx, &mut enc, target, target_format, resolved, self.taa.output_view().zip(self.taa.output_size()));
            self.timer.end(&mut enc, s);
            // [12] UI overlay at output resolution
            let s = self.timer.begin(&mut enc, pass_names::UI);
            self.ui.record(&mut ctx, &mut enc, target, target_format);
            self.timer.end(&mut enc, s);
            counters = ctx.counters;
        }
        self.timer.finish(&mut enc);

        // Optional readback of the finished target.
        let mut staging = None;
        if let Some(tex) = readback {
            let (w, h) = self.output_size;
            let bpr = (w * 4 + 255) & !255;
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("readback"), size: (bpr * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            staging = Some((buf, bpr, w, h));
        }
        self.queue.submit([enc.finish()]);
        let cpu_ms = t_cull.elapsed().as_secs_f32() * 1000.0;
        self.post.after_submit();
        self.timer.after_submit(&self.device, self.sync_timings);
        if settings.dynamic_resolution {
            let sample = self.drs_sample(&settings);
            self.drs.update(sample);
        }
        self.history = Some(new_history);

        let pixels = staging.map(|(buf, bpr, w, h)| {
            buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("readback map"));
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            let data = buf.slice(..).get_mapped_range().expect("readback range");
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for row in 0..h as usize {
                out.extend_from_slice(&data[row * bpr as usize..row * bpr as usize + (w * 4) as usize]);
            }
            out
        });

        let passes = self.timer.stats();
        let stats = FrameStats {
            cpu_ms: cpu_ms.max(t_total.elapsed().as_secs_f32() * 1000.0 * 0.0),
            gpu_ms: self.timer.last_gpu_total.unwrap_or(0.0),
            gpu_timing_available: self.timer.last_gpu_total.is_some(),
            passes,
            draw_calls: counters.draw_calls,
            triangles: counters.triangles,
            triangles_main_view: main_view_tris,
            lod_switches: main_stats.lod_switches,
            instances_drawn: main_stats.drawn + vm_stats.drawn,
            instances_culled: main_stats.culled,
            batches: main_stats.batches + vm_stats.batches,
            lights: light_count,
            render_size,
            output_size: self.output_size,
        };
        (stats, pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Level, QualityPreset, Tonemapper};
    use glam::{Mat4, Quat, Vec3};
    use nocturne_core::{MeshData, TextureData, TextureKind};
    use std::sync::Arc;

    fn tri_mesh(offset: f32, scale: f32, n: usize) -> MeshData {
        let mut m = MeshData::default();
        for i in 0..n {
            let p = if i < 3 { Vec3::new(offset + (i == 1) as i32 as f32 * scale, 0.0, (i == 2) as i32 as f32 * scale) } else { Vec3::new(offset + scale, scale, 1.0) };
            m.positions.push(p.to_array());
            m.normals.push([0.0, 0.0, 1.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([0.0, 0.0]);
            m.colors.push([1.0; 4]);
        }
        m.indices = vec![0, 1, 2];
        m
    }

    fn ground_quad() -> MeshData {
        let mut m = MeshData::default();
        for (p, uv) in [([-0.5, -0.5, 0.0], [0.0, 1.0]), ([0.5, -0.5, 0.0], [1.0, 1.0]), ([0.5, 0.5, 0.0], [1.0, 0.0]), ([-0.5, 0.5, 0.0], [0.0, 0.0])] {
            m.positions.push(p);
            m.normals.push([0.0, 0.0, 1.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push(uv);
            m.colors.push([1.0; 4]);
        }
        m.indices = vec![0, 1, 2, 0, 2, 3];
        m
    }

    #[test]
    fn update_mesh_reuses_slot_and_rejects_oversized() {
        let _guard = crate::passes::grass::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = match crate::create_device(None) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("SKIP (no GPU): {e}");
                return;
            }
        };
        let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, 64, 64, RenderSettings::preset(QualityPreset::Low));
        let id = r.upload_mesh(&tri_mesh(0.0, 2.0, 3));
        let count = r.mesh_count();
        let before = *r.pool.get(id).expect("uploaded mesh record");
        assert_eq!(before.lods[0].vertex_cap, 3);
        assert_eq!(before.lods[0].index_cap, 3);
        assert_eq!(before.lods[0].base_vertex, 0);
        assert_eq!(before.lods[0].first_index, 0);

        // Same vertex/index count, moved and rescaled: writes into the same slot and refreshes bounds.
        r.update_mesh(id, &tri_mesh(10.0, 4.0, 3)).expect("in-place update");
        let after = *r.pool.get(id).expect("updated mesh record");
        assert_eq!(r.mesh_count(), count, "update_mesh must not add pool entries");
        assert_eq!(after.lods[0].base_vertex, before.lods[0].base_vertex);
        assert_eq!(after.lods[0].first_index, before.lods[0].first_index);
        assert_eq!(after.lods[0].index_count, 3);
        assert_eq!(after.lods[0].vertex_cap, 3);
        assert_eq!(after.lods[0].index_cap, 3);
        assert!((after.bounds.min.x - 10.0).abs() < 1e-5, "{:?}", after.bounds);
        assert!((after.bounds.max.x - 14.0).abs() < 1e-5, "{:?}", after.bounds);
        assert!((after.center - Vec3::new(12.0, 0.0, 2.0)).length() < 1e-5, "{:?}", after.center);
        assert!(after.radius > before.radius, "radius {} -> {}", before.radius, after.radius);

        // A smaller mesh reuses the slot and lowers index_count without shrinking caps.
        r.update_mesh(id, &tri_mesh(10.0, 4.0, 3)).expect("same-size update");
        let mut fewer = tri_mesh(1.0, 1.0, 3);
        fewer.indices.clear();
        r.update_mesh(id, &fewer).expect("empty-index update reuses slot");
        let empty = *r.pool.get(id).expect("record");
        assert_eq!(empty.lods[0].index_count, 0);
        assert_eq!(r.mesh_count(), count);

        // An oversized mesh is rejected cleanly and the existing record is left unchanged.
        let err = r.update_mesh(id, &tri_mesh(0.0, 1.0, 4)).expect_err("4 vertices exceed the 3-vertex slot");
        assert!(err.contains("slot"), "{err}");
        let still = *r.pool.get(id).expect("record");
        assert_eq!(still.lods[0].index_count, 0, "failed update must not touch the record");
        assert!((still.bounds.min.x - 1.0).abs() < 1e-5);
        assert_eq!(r.mesh_count(), count);
        assert!(r.update_mesh(MeshId(999), &tri_mesh(0.0, 1.0, 3)).is_err(), "invalid MeshId rejected");
        assert_eq!(gpu.errors(), 0);
    }

    #[test]
    fn gpu_grass_renders_toroidal_field_and_center_motion_does_not_reallocate() {
        let _guard = crate::passes::grass::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = match crate::create_device(None) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("SKIP (no GPU): {e}");
                return;
            }
        };
        let mut settings = RenderSettings::preset(QualityPreset::High);
        settings.taa = false;
        settings.auto_exposure = false;
        settings.bloom = false;
        settings.sharpen = 0.0;
        settings.post.grain = 0.0;
        settings.post.vignette = 0.0;
        settings.post.bloom_strength = 0.0;
        settings.post.contrast = 1.0;
        settings.post.saturation = 1.0;
        settings.post.tonemapper = Tonemapper::Neutral;
        settings.contact_shadows = Level::Off;
        settings.gtao_quality = Level::Off;
        let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, 384, 256, settings);

        let a = TextureData::solid(8, 8, TextureKind::Srgb, [86, 62, 40, 255]);
        let n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
        let o = TextureData::solid(8, 8, TextureKind::Linear, [255, 230, 0, 128]);
        let ground_mat = r.create_material(&MaterialDesc::standard(&a, &n, &o));
        let ground_mesh = r.upload_mesh(&ground_quad());
        let ground_xf = Mat4::from_scale_rotation_translation(Vec3::new(200.0, 1.0, 200.0), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), Vec3::ZERO);
        let instances = [MeshInstance::new(ground_mesh, ground_mat, ground_xf)];

        // 128 x 128 patch covering 96 m centred on the origin, with a zero-density road stripe down the middle.
        let size = 128u32;
        let origin = [-48.0f32, -48.0];
        let span = 96.0f32;
        let mut patch = GrassPatchData::new(size, origin, span);
        for y in 0..size {
            for x in 0..size {
                let wx = origin[0] + (x as f32 + 0.5) / size as f32 * span;
                let road = wx.abs() < 2.5;
                let i = (y * size + x) as usize;
                patch.height_density[i] = [0.0, if road { 0.0 } else { 0.92 }, 0.55, 0.06];
                patch.color_wind[i] = if road { [0, 0, 0, 0] } else { [38, 118, 28, 200] };
                patch.tip_color[i] = if road { [0, 0, 0, 0] } else { [132, 206, 74, 255] };
            }
        }
        patch.revision = 1;
        let mut field = GrassField { radius_m: 40.0, grid_n: 128, center_xz: [0.0, 0.0], patch: Some(Arc::new(patch)) };

        let mut env = Environment::at_time(12.0);
        env.cloud_coverage = 0.0;
        env.sun_illuminance = Vec3::splat(3.0);
        env.wind = Vec2::new(2.0, 0.6);
        let camera = Camera::look_at(Vec3::new(0.0, 1.8, 10.0), Vec3::new(0.0, 0.35, 0.0), 0.9);
        let ui = UiDrawList::default();
        let render_grass = |r: &mut Renderer, field: &GrassField| -> (Vec<u8>, FrameStats) {
            let mut px = Vec::new();
            let mut stats = FrameStats::default();
            for i in 0..2 {
                let frame = RenderFrame {
                    camera,
                    time: i as f32 / 60.0,
                    dt: 1.0 / 60.0,
                    env,
                    instances: &instances,
                    lights: &[],
                    particles: &[],
                    decals: &[],
                    lines: &[],
                    ui: &ui,
                    water: &[],
                    grass: Some(field),
                    impostors: &[],
                };
                let (p, s) = r.render_to_rgba8_with_stats(&frame);
                px = p;
                stats = s;
            }
            (px, stats)
        };
        let green_pixels = |px: &[u8]| -> u32 {
            px.chunks_exact(4).filter(|p| p[1] > 25 && p[1] as i32 > p[0] as i32 + 8 && p[1] as i32 > p[2] as i32 + 8).count() as u32
        };
        let non_black = |px: &[u8]| -> u32 { px.chunks_exact(4).filter(|p| p[0] > 8 || p[1] > 8 || p[2] > 8).count() as u32 };

        let (px, stats) = render_grass(&mut r, &field);
        let green = green_pixels(&px);
        let lit = non_black(&px);
        let has_grass_timing = stats.passes.iter().any(|p| p.name == "grass");
        eprintln!(
            "GPU grass: {} blades drawn over {} draws, anchor rebuilds {}, patch uploads {}, green px {green}, non-black px {lit}, grass pass timed {has_grass_timing}",
            128 * 128,
            r.grass.draws,
            r.grass.anchor_rebuilds,
            r.grass.patch_uploads
        );
        assert_eq!(gpu.errors(), 0);
        assert_eq!(r.grass.anchor_rebuilds, 1, "one persistent anchor buffer for the whole run");
        assert_eq!(r.grass.patch_uploads, 1, "one patch texture upload for revision 1");
        assert!(has_grass_timing, "grass pass must report a timing scope named 'grass'");
        assert!(lit > 20_000, "image is too black: {lit} non-black pixels");
        assert!(green > 1_000, "no visible green grass: {green} green pixels");

        // Move the toroidal centre by 10 m: anchors and patch textures must not be rebuilt or re-uploaded.
        let rebuilds = r.grass.anchor_rebuilds;
        let uploads = r.grass.patch_uploads;
        let draws = r.grass.draws;
        field.center_xz = [10.0, 2.0];
        let (px2, stats2) = render_grass(&mut r, &field);
        eprintln!(
            "GPU grass moved 10 m: anchor rebuilds {} -> {}, patch uploads {} -> {}, draws {} -> {}, green px {}",
            rebuilds,
            r.grass.anchor_rebuilds,
            uploads,
            r.grass.patch_uploads,
            draws,
            r.grass.draws,
            green_pixels(&px2)
        );
        assert_eq!(r.grass.anchor_rebuilds, rebuilds, "camera motion must not rebuild the anchor buffer");
        assert_eq!(r.grass.patch_uploads, uploads, "camera motion must not re-upload the patch textures");
        assert_eq!(r.grass.draws, draws + 2, "both moved frames drew grass");
        assert!(stats2.passes.iter().any(|p| p.name == "grass"));
        assert!(green_pixels(&px2) > 800, "moved grass field should stay visibly green");
        assert_eq!(gpu.errors(), 0);
    }

    fn headless_settings(debug_view: DebugView) -> RenderSettings {
        let mut settings = RenderSettings::preset(QualityPreset::High);
        settings.taa = false;
        settings.auto_exposure = false;
        settings.bloom = false;
        settings.sharpen = 0.0;
        settings.post.grain = 0.0;
        settings.post.vignette = 0.0;
        settings.post.bloom_strength = 0.0;
        settings.post.contrast = 1.0;
        settings.post.saturation = 1.0;
        settings.post.tonemapper = Tonemapper::Neutral;
        settings.contact_shadows = Level::Off;
        settings.gtao_quality = Level::Off;
        settings.volumetric_fog_quality = Level::Off;
        settings.shadows.cascades = 0;
        settings.debug_view = debug_view;
        settings
    }

    fn render_frame_pixels(
        r: &mut Renderer,
        camera: Camera,
        env: Environment,
        time: f32,
        instances: &[MeshInstance],
        impostors: &[crate::impostor::ImpostorInstance],
    ) -> (Vec<u8>, FrameStats) {
        let ui = UiDrawList::default();
        let frame = RenderFrame {
            camera,
            time,
            dt: 1.0 / 60.0,
            env,
            instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors,
        };
        r.render_to_rgba8_with_stats(&frame)
    }

    #[test]
    fn gpu_dither_fade_partial_and_zero_alpha_cull() {
        let _guard = crate::passes::grass::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = match crate::create_device(None) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("SKIP (no GPU): {e}");
                return;
            }
        };
        let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, 256, 256, headless_settings(DebugView::Albedo));
        let albedo = TextureData::solid(8, 8, TextureKind::Srgb, [220, 32, 32, 255]);
        let normal = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
        let orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 255, 0, 128]);
        let mat = r.create_material(&MaterialDesc::standard(&albedo, &normal, &orm));
        let mesh = r.upload_mesh(&ground_quad());
        let camera = Camera::look_at(Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO, 0.6);
        let mut env = Environment::at_time(12.0);
        env.cloud_coverage = 0.0;
        let lit = |px: &[u8]| -> u32 { px.chunks_exact(4).filter(|p| p[0] > 20 || p[1] > 20 || p[2] > 20).count() as u32 };

        // Baseline scene with no geometry: how many draw calls the fixed post/UI passes issue.
        let (_px0, stats_empty) = render_frame_pixels(&mut r, camera, env, 0.0, &[], &[]);

        let xf = Mat4::from_scale(Vec3::splat(2.0));
        let mut full = MeshInstance::new(mesh, mat, xf);
        full.tint[3] = 1.0;
        let (px_full, _) = render_frame_pixels(&mut r, camera, env, 0.0, &[full], &[]);
        let cov_full = lit(&px_full);
        let mut half_i = MeshInstance::new(mesh, mat, xf);
        half_i.tint[3] = 0.5;
        let (px_half, _) = render_frame_pixels(&mut r, camera, env, 0.0, &[half_i], &[]);
        let cov_half = lit(&px_half);
        let ratio = cov_half as f32 / cov_full.max(1) as f32;
        let mut zero_i = MeshInstance::new(mesh, mat, xf);
        zero_i.tint[3] = 0.0;
        let (px_zero, stats_zero) = render_frame_pixels(&mut r, camera, env, 0.0, &[zero_i], &[]);

        eprintln!(
            "A2 dither: opaque {} px, tint.a=0.5 {} px (ratio {:.3}), tint.a=0 {} px, zero instance draws {} (empty baseline {}), batches {}, culled {}",
            cov_full,
            cov_half,
            ratio,
            lit(&px_zero),
            stats_zero.draw_calls,
            stats_empty.draw_calls,
            stats_zero.batches,
            stats_zero.instances_culled
        );
        assert_eq!(gpu.errors(), 0);
        assert!(cov_full > 5_000, "opaque quad covers too few pixels: {cov_full}");
        assert!(ratio >= 0.35 && ratio <= 0.65, "dither ratio {ratio:.3} outside 35..65%");
        assert_eq!(lit(&px_zero), 0, "fully faded quad must draw no pixels");
        assert_eq!(stats_zero.draw_calls, stats_empty.draw_calls, "zero-alpha instance must add no draw calls");
        assert_eq!(stats_zero.batches, 0);
        assert_eq!(stats_zero.instances_drawn, 0);
        assert_eq!(stats_zero.instances_culled, 1);
        assert_eq!(gpu.errors(), 0);
    }

    fn orient_outward(m: &mut MeshData) {
        for tri in m.indices.chunks_exact_mut(3) {
            let p0 = Vec3::from_array(m.positions[tri[0] as usize]);
            let p1 = Vec3::from_array(m.positions[tri[1] as usize]);
            let p2 = Vec3::from_array(m.positions[tri[2] as usize]);
            let n = (p1 - p0).cross(p2 - p0);
            let centroid = (p0 + p1 + p2) / 3.0;
            if centroid.dot(n) < 0.0 {
                tri.swap(1, 2);
            }
        }
    }

    fn trunk_mesh(radius: f32, half_height: f32, sides: u32) -> MeshData {
        let mut m = MeshData::default();
        let h = half_height;
        for s in 0..sides {
            let a0 = std::f32::consts::TAU * s as f32 / sides as f32;
            let a1 = std::f32::consts::TAU * (s + 1) as f32 / sides as f32;
            let (x0, z0) = (a0.cos() * radius, a0.sin() * radius);
            let (x1, z1) = (a1.cos() * radius, a1.sin() * radius);
            let n0 = Vec3::new(a0.cos(), 0.0, a0.sin());
            let n1 = Vec3::new(a1.cos(), 0.0, a1.sin());
            let t0 = Vec3::new(-a0.sin(), 0.0, a0.cos());
            let t1 = Vec3::new(-a1.sin(), 0.0, a1.cos());
            let base = m.positions.len() as u32;
            for (p, n, t, uv) in [
                (Vec3::new(x0, -h, z0), n0, t0, [s as f32 / sides as f32, 0.0]),
                (Vec3::new(x1, -h, z1), n1, t1, [(s + 1) as f32 / sides as f32, 0.0]),
                (Vec3::new(x1, h, z1), n1, t1, [(s + 1) as f32 / sides as f32, 1.0]),
                (Vec3::new(x0, h, z0), n0, t0, [s as f32 / sides as f32, 1.0]),
            ] {
                m.positions.push(p.to_array());
                m.normals.push(n.to_array());
                m.tangents.push([t.x, t.y, t.z, 1.0]);
                m.uvs.push(uv);
                m.colors.push([1.0; 4]);
            }
            m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            // Caps.
            let cb = m.positions.len() as u32;
            for (p, n) in [
                (Vec3::new(0.0, -h, 0.0), Vec3::NEG_Y),
                (Vec3::new(x0, -h, z0), Vec3::NEG_Y),
                (Vec3::new(x1, -h, z1), Vec3::NEG_Y),
                (Vec3::new(0.0, h, 0.0), Vec3::Y),
                (Vec3::new(x0, h, z0), Vec3::Y),
                (Vec3::new(x1, h, z1), Vec3::Y),
            ] {
                m.positions.push(p.to_array());
                m.normals.push(n.to_array());
                m.tangents.push([1.0, 0.0, 0.0, 1.0]);
                m.uvs.push([0.5, 0.5]);
                m.colors.push([1.0; 4]);
            }
            m.indices.extend_from_slice(&[cb, cb + 1, cb + 2, cb + 3, cb + 4, cb + 5]);
        }
        orient_outward(&mut m);
        m
    }

    fn ellipsoid_mesh(rx: f32, ry: f32, rz: f32, rings: u32, segs: u32) -> MeshData {
        let mut m = MeshData::default();
        for i in 0..=rings {
            let phi = std::f32::consts::PI * i as f32 / rings as f32;
            let (sp, cp) = phi.sin_cos();
            for j in 0..=segs {
                let theta = std::f32::consts::TAU * j as f32 / segs as f32;
                let (st, ct) = theta.sin_cos();
                let p = Vec3::new(rx * sp * ct, ry * cp, rz * sp * st);
                let n = Vec3::new(p.x / (rx * rx), p.y / (ry * ry), p.z / (rz * rz)).normalize_or_zero();
                m.positions.push(p.to_array());
                m.normals.push(n.to_array());
                m.tangents.push([1.0, 0.0, 0.0, 1.0]);
                m.uvs.push([j as f32 / segs as f32, i as f32 / rings as f32]);
                m.colors.push([1.0; 4]);
            }
        }
        let stride = segs + 1;
        for i in 0..rings {
            for j in 0..segs {
                let a = i * stride + j;
                let b = a + 1;
                let c = (i + 1) * stride + j;
                let d = c + 1;
                m.indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        orient_outward(&mut m);
        m
    }

    fn srgb_to_lin(c: f32) -> f32 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn mask_against(px: &[u8], base: &[u8]) -> Vec<bool> {
        px.chunks_exact(4)
            .zip(base.chunks_exact(4))
            .map(|(a, b)| {
                let d = (0..3).map(|k| (a[k] as i32 - b[k] as i32).abs()).max().unwrap_or(0);
                d > 16
            })
            .collect()
    }

    fn is_green_pixel(px: &[u8], i: usize) -> bool {
        let p = &px[i * 4..i * 4 + 4];
        p[1] > 24 && p[1] as i32 > p[0] as i32 + 12 && p[1] as i32 > p[2] as i32 + 12
    }

    fn is_brown_pixel(px: &[u8], i: usize) -> bool {
        let p = &px[i * 4..i * 4 + 4];
        p[0] > 18 && p[0] as i32 >= p[1] as i32 + 6 && p[1] as i32 >= p[2] as i32 && !is_green_pixel(px, i)
    }

    fn mean_linear_luma(px: &[u8], mask: &[bool]) -> f32 {
        let mut sum = 0.0f32;
        let mut n = 0u32;
        for (i, &on) in mask.iter().enumerate() {
            if !on {
                continue;
            }
            let p = &px[i * 4..i * 4 + 4];
            let r = srgb_to_lin(p[0] as f32 / 255.0);
            let g = srgb_to_lin(p[1] as f32 / 255.0);
            let b = srgb_to_lin(p[2] as f32 / 255.0);
            sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            n += 1;
        }
        sum / n.max(1) as f32
    }

    #[test]
    fn gpu_impostor_bake_orientation_lighting_silhouette_and_batching() {
        use crate::impostor::{ImpostorBakePart, ImpostorDesc, ImpostorId, ImpostorInstance};
        let _guard = crate::passes::grass::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = match crate::create_device(None) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("SKIP (no GPU): {e}");
                return;
            }
        };
        let size = 384u32;
        let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, size, size, headless_settings(DebugView::Lit));

        let bark_alb = TextureData::solid(8, 8, TextureKind::Srgb, [112, 72, 36, 255]);
        let leaf_alb = TextureData::solid(8, 8, TextureKind::Srgb, [42, 158, 48, 255]);
        let nrm = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
        let orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 255, 0, 128]);
        let mut bark_desc = MaterialDesc::standard(&bark_alb, &nrm, &orm);
        bark_desc.roughness = 1.0;
        bark_desc.metallic = 0.0;
        bark_desc.alpha_cutoff = Some(0.45);
        bark_desc.double_sided = false;
        let bark = r.create_material(&bark_desc);
        let mut leaf_desc = MaterialDesc::standard(&leaf_alb, &nrm, &orm);
        leaf_desc.roughness = 1.0;
        leaf_desc.metallic = 0.0;
        leaf_desc.alpha_cutoff = Some(0.45);
        leaf_desc.double_sided = false;
        let leaf = r.create_material(&leaf_desc);

        let trunk_mesh = r.upload_mesh(&trunk_mesh(0.20, 0.80, 12));
        let leaf_mesh = r.upload_mesh(&ellipsoid_mesh(0.90, 0.85, 0.90, 7, 12));
        let trunk_local = Mat4::from_translation(Vec3::new(0.0, 0.80, 0.0));
        let leaf_local = Mat4::from_translation(Vec3::new(0.0, 2.15, 0.0));
        let parts = [
            ImpostorBakePart { mesh: trunk_mesh, material: bark, local: trunk_local },
            ImpostorBakePart { mesh: leaf_mesh, material: leaf, local: leaf_local },
        ];

        // Invalid input is rejected cleanly and invalid ids have no metadata.
        assert!(r.bake_impostor(&[], &ImpostorDesc::default()).is_err());
        assert!(r.bake_impostor(&[ImpostorBakePart { mesh: MeshId(999), material: bark, local: Mat4::IDENTITY }], &ImpostorDesc::default()).is_err());
        assert!(r.bake_impostor(&[ImpostorBakePart { mesh: trunk_mesh, material: MaterialId(999), local: Mat4::IDENTITY }], &ImpostorDesc::default()).is_err());
        assert!(r.impostor_meta(ImpostorId(999)).is_none());

        // Reference frame before baking (warm up first so lazily built atmosphere LUTs are settled).
        let tree_instances = [
            MeshInstance::new(trunk_mesh, bark, trunk_local),
            MeshInstance::new(leaf_mesh, leaf, leaf_local),
        ];
        let center_guess = Vec3::new(0.0, 1.5, 0.0);
        let ref_cam = Camera::look_at(Vec3::new(0.0, 1.5, 12.0), center_guess, 0.55);
        let mut env_noon = Environment::at_time(12.5);
        env_noon.cloud_coverage = 0.0;
        let ui = UiDrawList::default();
        let reference_frame = RenderFrame {
            camera: ref_cam,
            time: 0.0,
            dt: 1.0 / 60.0,
            env: env_noon,
            instances: &tree_instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        r.set_settings(headless_settings(DebugView::Albedo));
        let _ = r.render_to_rgba8(&reference_frame);
        let px_before_alb = r.render_to_rgba8(&reference_frame);
        r.set_settings(headless_settings(DebugView::Lit));
        let _ = r.render_to_rgba8(&reference_frame);
        let px_before_lit = r.render_to_rgba8(&reference_frame);

        // Bake grid 3 / tile 64.
        let desc3 = ImpostorDesc { grid: 3, tile_size: 64, yaw_rad: 0.0, alpha_cutoff: 0.45 };
        let id3 = r.bake_impostor(&parts, &desc3).expect("grid3 bake");
        let meta3 = r.impostor_meta(id3).expect("grid3 meta");
        eprintln!("A3 meta grid3: {meta3:?}");
        assert!(meta3.center.is_finite() && meta3.radius.is_finite() && meta3.radius > 0.0);
        assert_eq!(meta3.grid, 3);
        assert_eq!(meta3.tile_size, 64);
        assert_eq!(meta3.vram_bytes, 2 * (3u64 * 64).pow(2) * 4);
        assert!((meta3.center - center_guess).length() < 0.05, "unexpected centre {:?}", meta3.center);

        // Renderer state before vs after baking must be unaffected. DebugView::Albedo skips the post pass's
        // animated 8-bit dither, so it must be byte-identical; Lit may differ by at most the 1-LSB post dither.
        r.set_settings(headless_settings(DebugView::Albedo));
        let px_after_alb = r.render_to_rgba8(&reference_frame);
        r.set_settings(headless_settings(DebugView::Lit));
        let px_after_lit = r.render_to_rgba8(&reference_frame);
        assert_eq!(px_before_alb, px_after_alb, "baking must not mutate frame state");
        let lit_max_diff = px_before_lit
            .chunks_exact(4)
            .zip(px_after_lit.chunks_exact(4))
            .flat_map(|(a, b)| (0..3).map(move |k| (a[k] as i32 - b[k] as i32).abs()))
            .max()
            .unwrap_or(0);
        eprintln!("A3 state isolation: albedo exact, lit max channel diff {lit_max_diff} LSB (post 8-bit dither)");
        assert!(lit_max_diff <= 2, "baking changed the main Lit output by {lit_max_diff}/255");
        assert_eq!(gpu.errors(), 0);

        // Bake grid 5 / tile 128 (default).
        let desc5 = ImpostorDesc::default();
        let id5 = r.bake_impostor(&parts, &desc5).expect("grid5 bake");
        let meta5 = r.impostor_meta(id5).expect("grid5 meta");
        eprintln!("A3 meta grid5: {meta5:?}");
        assert!(meta5.center.is_finite() && meta5.radius > 0.0);
        assert_eq!(meta5.grid, 5);
        assert_eq!(meta5.tile_size, 128);
        assert_eq!(meta5.vram_bytes, 2 * (5u64 * 128).pow(2) * 4);
        assert_eq!(meta5.vram_bytes, 3_276_800);

        let center = meta3.center;
        let mut mask_stats = Vec::new();
        let mut worst_sil = 0.0f32;
        let views = [("az0", 0.0f32, 0.0f32), ("az90", 90.0, 0.0), ("az210", 210.0, 0.0), ("elev35", 0.0, 35.0)];
        for (label, az_deg, elev_deg) in views {
            let az = az_deg.to_radians();
            let elev = elev_deg.to_radians();
            let dir = Vec3::new(elev.cos() * az.sin(), elev.sin(), elev.cos() * az.cos());
            let eye = center + dir * 12.0;
            let cam = Camera::look_at(eye, center, 0.55);
            let (px_base, _) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &[]);
            let (px_tree, _) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &tree_instances, &[]);
            let inst = [ImpostorInstance::new(id3, Vec3::ZERO, 1.0, 0.0)];
            let (px_imp, stats_imp) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &inst);
            let m_tree = mask_against(&px_tree, &px_base);
            let m_imp = mask_against(&px_imp, &px_base);
            let c_tree = m_tree.iter().filter(|&&b| b).count() as f32;
            let c_imp = m_imp.iter().filter(|&&b| b).count() as f32;
            let ratio = c_imp / c_tree.max(1.0);
            let mut green = 0u32;
            let mut brown = 0u32;
            let mut gy = 0.0f64;
            let mut by = 0.0f64;
            for (i, &on) in m_imp.iter().enumerate() {
                if !on {
                    continue;
                }
                if is_green_pixel(&px_imp, i) {
                    green += 1;
                    gy += (i / size as usize) as f64;
                } else if is_brown_pixel(&px_imp, i) {
                    brown += 1;
                    by += (i / size as usize) as f64;
                }
            }
            let green_cy = (gy / green.max(1) as f64) as f32;
            let brown_cy = (by / brown.max(1) as f64) as f32;
            eprintln!(
                "A3 view {label}: tree silhouette {c_tree:.0} px, impostor {c_imp:.0} px (ratio {ratio:.3}), green {green} (cy {green_cy:.1}), brown {brown} (cy {brown_cy:.1}), impostor pass draws recorded (total {})",
                stats_imp.draw_calls,
            );
            assert_eq!(gpu.errors(), 0);
            assert!(green > 150, "{label}: too few lit green canopy pixels: {green}");
            assert!(brown > 40, "{label}: too few brown trunk pixels: {brown}");
            assert!(green_cy < brown_cy - 4.0, "{label}: canopy should be ABOVE trunk: green cy {green_cy:.1}, brown cy {brown_cy:.1}");
            assert!((ratio - 1.0).abs() <= 0.25, "{label}: silhouette ratio {ratio:.3} outside +-25%");
            worst_sil = worst_sil.max((ratio - 1.0).abs());
            mask_stats.push((label, c_tree, c_imp, ratio, green, brown));
        }

        // Verify the default-quality atlas also renders visible upright geometry.
        {
            let cam = Camera::look_at(center + Vec3::new(0.0, 0.0, 12.0), center, 0.55);
            let (px_base, _) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &[]);
            let inst = [ImpostorInstance::new(id5, Vec3::ZERO, 1.0, 0.0)];
            let (px_imp, _) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &inst);
            let m_imp = mask_against(&px_imp, &px_base);
            let c_imp = m_imp.iter().filter(|&&b| b).count();
            eprintln!("A3 grid5/tile128 render: {c_imp} silhouette pixels");
            assert!(c_imp > 1500, "grid5 impostor produced too few pixels: {c_imp}");
        }

        // Lighting independence: noon vs dusk must change the dynamically lit impostor luminance.
        let cam = Camera::look_at(center + Vec3::new(0.0, 0.0, 12.0), center, 0.55);
        let inst = [ImpostorInstance::new(id3, Vec3::ZERO, 1.0, 0.0)];
        let mut env_dusk = Environment::at_time(18.5);
        env_dusk.cloud_coverage = 0.0;
        let (base_noon, _) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &[]);
        let (px_noon, _) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &inst);
        let (base_dusk, _) = render_frame_pixels(&mut r, cam, env_dusk, 0.0, &[], &[]);
        let (px_dusk, _) = render_frame_pixels(&mut r, cam, env_dusk, 0.0, &[], &inst);
        let lum_noon = mean_linear_luma(&px_noon, &mask_against(&px_noon, &base_noon));
        let lum_dusk = mean_linear_luma(&px_dusk, &mask_against(&px_dusk, &base_dusk));
        let rel = (lum_noon - lum_dusk).abs() / lum_noon.max(lum_dusk).max(1e-6);
        eprintln!("A3 lighting: noon linear luma {lum_noon:.5}, dusk {lum_dusk:.5}, relative diff {:.3}", rel);
        assert!(rel > 0.03, "noon vs dusk impostor luminance barely changed: {lum_noon:.5} vs {lum_dusk:.5}");
        assert_eq!(gpu.errors(), 0);

        // Batching: 50 instances of the same ImpostorId add exactly one draw call.
        let (_base_px, stats0) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &[]);
        let mut many = Vec::new();
        for k in 0..50 {
            let x = (k % 10) as f32 * 0.35 - 1.575;
            let y = (k / 10) as f32 * 0.35 - 0.7;
            many.push(ImpostorInstance::new(id3, center + Vec3::new(x, y, 0.0), 0.22, 0.0));
        }
        let (_px_many, stats50) = render_frame_pixels(&mut r, cam, env_noon, 0.0, &[], &many);
        eprintln!(
            "A3 batching: 0 impostors {} draws / {} tris, 50 impostors {} draws / {} tris, pass draws {} last_instances {}",
            stats0.draw_calls,
            stats0.triangles,
            stats50.draw_calls,
            stats50.triangles,
            r.impostor.draws,
            r.impostor.last_instances
        );
        assert_eq!(stats50.draw_calls, stats0.draw_calls + 1, "50 instances must batch into one draw call");
        assert_eq!(stats50.triangles, stats0.triangles + 100, "2 triangles per impostor");
        assert!(stats50.passes.iter().any(|p| p.name == "impostors"), "impostor pass must be timed under 'impostors'");
        assert_eq!(gpu.errors(), 0);
    }
}
