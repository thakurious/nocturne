//! Reverse-Z Hi-Z screen-space reflections with temporal reprojection and environment fallback.
//!
//! Flow (renderer.rs, immediately before TAA so reflections are temporally resolved):
//!   1. `SsrPass::record_hiz` builds the shared `passes::hiz::HiZPyramid` from reverse-Z scene depth.
//!   2. `copy_texture_to_texture` scene_color (`targets.hdr[0]`) -> `targets.ssr_src`.
//!   3. `shaders/ssr.wgsl` `cs_ssr_trace` (full render resolution compute) traces `reflect(-V, N)`
//!      hierarchically through the Hi-Z pyramid, gated by `roughness <= 0.32`, samples the pre-SSR scene
//!      colour on hits and writes an energy-conserving `(reflection - ambient) * weight` delta. Misses get
//!      a boosted local ambient-cube + horizon glow environment fallback instead of black voids.
//!   4. `cs_ssr_temporal` reprojects the previous history with the velocity buffer, clamps it to the current
//!      5-tap neighbourhood and accumulates into a ping-pong Rgba16Float history.
//!   5. `fs_main` replace-composite reads the pre-SSR `ssr_src` copy, applies a roughness-adaptive bilateral
//!      filter (0 blur for mirror puddles below roughness 0.08; subtle normal/depth-aware narrow blur
//!      scaling with roughness on damp surfaces; strict cutoff above 0.32) and writes clamped `scene + delta`
//!      back into `scene_color`.
//!
//! Bind groups are cached by target view identity, internal texture generation and Hi-Z generation, so
//! steady-state frames allocate zero bind groups.

use super::hiz::HiZPyramid;
use super::*;
use crate::settings::{DebugView, Level};
use crate::shader;
use crate::targets::HDR_FORMAT;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec4};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SsrUniformGpu {
    inv_view_proj: Mat4,
    view_proj: Mat4,
    camera_pos: [f32; 4],
    render_size: [f32; 4],
    sky_zenith: [f32; 4],
    sky_horizon: [f32; 4],
    ground_ambient: [f32; 4],
    ambient_fill: [f32; 4],
    cfg: [f32; 4],
    cfg2: [f32; 4],
    cfg3: [f32; 4],
    ambient_cube: [[f32; 4]; 6],
}

/// Maximum reflection march distance in metres.
const SSR_MAX_DIST_M: f32 = 30.0;
/// Firefly clamp on reflected pre-exposed HDR radiance.
const SSR_HDR_CLAMP: f32 = 4.5;
const SSR_STRENGTH: f32 = 1.0;
/// Hard roughness cutoff: matte surfaces above this never trace or blur screen-space reflections.
const SSR_ROUGH_CUTOFF: f32 = 0.32;

const CS: wgpu::ShaderStages = wgpu::ShaderStages::COMPUTE;
const FS: wgpu::ShaderStages = wgpu::ShaderStages::FRAGMENT;

fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}
fn float_tex(binding: u32, vis: wgpu::ShaderStages, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
fn depth_tex(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
fn filtering_sampler(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}
fn storage_write(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

struct Cache {
    keys: (usize, usize, usize, usize),
    gen: (u64, u64),
    trace_bg: wgpu::BindGroup,
    temporal_bg: [wgpu::BindGroup; 2],
    composite_bg: [wgpu::BindGroup; 2],
}

pub struct SsrPass {
    trace_layout: wgpu::BindGroupLayout,
    temporal_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    trace_pipeline: wgpu::ComputePipeline,
    temporal_pipeline: wgpu::ComputePipeline,
    composite_pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    sampler: wgpu::Sampler,
    hiz: HiZPyramid,
    out_size: (u32, u32),
    gen: u64,
    latest: usize,
    history_valid: bool,
    last_frame: u32,
    cache: Option<Cache>,
    _raw_tex: wgpu::Texture,
    raw_view: wgpu::TextureView,
    _hist_tex: [wgpu::Texture; 2],
    hist_views: [wgpu::TextureView; 2],
}

impl SsrPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssr trace (group 0)"),
            entries: &[
                uniform_entry(0, CS),
                float_tex(1, CS, true),  // ssr_src pre-SSR HDR scene copy
                depth_tex(2, CS),        // reverse-Z scene depth
                float_tex(3, CS, true),  // forward normal + roughness MRT
                float_tex(4, CS, false), // Hi-Z R32Float mip chain
                filtering_sampler(5, CS),
                storage_write(6, CS),
            ],
        });
        let temporal_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssr temporal (group 0)"),
            entries: &[
                uniform_entry(0, CS),
                float_tex(1, CS, false), // current raw trace delta
                float_tex(2, CS, true),  // previous history
                float_tex(3, CS, false), // velocity buffer
                filtering_sampler(4, CS),
                storage_write(5, CS),
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssr composite (group 0)"),
            entries: &[
                uniform_entry(0, FS),
                float_tex(1, FS, false), // temporal history delta
                float_tex(2, FS, false), // normal + roughness for adaptive filter
                depth_tex(3, FS),        // depth for bilateral weights
                float_tex(4, FS, false), // pre-SSR scene colour copy (for clamped replace composite)
            ],
        });

        let trace_module = shader::module(device, "ssr.wgsl", shader::KERNEL_SSR_RAYMARCH);
        let trace_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssr trace layout"),
            bind_group_layouts: &[Some(&trace_layout)],
            immediate_size: 0,
        });
        let trace_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("ssr hi-z trace"),
            layout: Some(&trace_pl),
            module: &trace_module,
            entry_point: Some("cs_ssr_trace"),
            compilation_options: Default::default(),
            cache: None,
        });

        let temporal_module = shader::module(device, "ssr.wgsl", shader::KERNEL_SSR_TEMPORAL);
        let temporal_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssr temporal layout"),
            bind_group_layouts: &[Some(&temporal_layout)],
            immediate_size: 0,
        });
        let temporal_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("ssr temporal"),
            layout: Some(&temporal_pl),
            module: &temporal_module,
            entry_point: Some("cs_ssr_temporal"),
            compilation_options: Default::default(),
            cache: None,
        });

        let composite_module = shader::module(device, "ssr.wgsl", shader::KERNEL_SSR_COMPOSITE);
        let composite_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssr composite layout"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        // Replace (not additive): the composite reads the pre-SSR scene copy and clamps the final radiance
        // to >= 0, so replacing ambient specular with a dark reflection can never produce negative HDR pixels.
        let targets = [color_target(HDR_FORMAT, None)];
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ssr composite"),
            layout: Some(&composite_pl),
            vertex: wgpu::VertexState { module: &composite_module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&composite_module, "fs_main", &targets)),
            multiview_mask: None,
            cache: None,
        });

        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ssr params"),
            size: std::mem::size_of::<SsrUniformGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ssr linear clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let hiz = HiZPyramid::new(device);
        let size = (1u32, 1u32);
        let (raw_tex, raw_view, hist_tex, hist_views) = Self::make_targets(device, size);
        Self {
            trace_layout,
            temporal_layout,
            composite_layout,
            trace_pipeline,
            temporal_pipeline,
            composite_pipeline,
            params,
            sampler,
            hiz,
            out_size: size,
            gen: 0,
            latest: 0,
            history_valid: false,
            last_frame: 0,
            cache: None,
            _raw_tex: raw_tex,
            raw_view,
            _hist_tex: hist_tex,
            hist_views,
        }
    }

    fn make_targets(
        device: &wgpu::Device,
        size: (u32, u32),
    ) -> (wgpu::Texture, wgpu::TextureView, [wgpu::Texture; 2], [wgpu::TextureView; 2]) {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING;
        let mk = |label: &str| {
            let t = simple_2d_texture(device, label, size, HDR_FORMAT, usage);
            let v = t.create_view(&Default::default());
            (t, v)
        };
        let (raw_tex, raw_view) = mk("ssr raw trace delta");
        let (h0, v0) = mk("ssr history 0");
        let (h1, v1) = mk("ssr history 1");
        (raw_tex, raw_view, [h0, h1], [v0, v1])
    }

    fn ensure_size(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        if size == self.out_size {
            return;
        }
        self.out_size = size;
        let (raw_tex, raw_view, hist_tex, hist_views) = Self::make_targets(device, size);
        self._raw_tex = raw_tex;
        self.raw_view = raw_view;
        self._hist_tex = hist_tex;
        self.hist_views = hist_views;
        self.latest = 0;
        self.history_valid = false;
        self.cache = None;
        self.gen = self.gen.wrapping_add(1);
    }

    /// Access the shared Hi-Z pyramid (for diagnostics, tests and future passes).
    pub fn hiz(&self) -> &HiZPyramid {
        &self.hiz
    }

    /// Camera cut / history reset: next frame starts from the current trace only.
    pub fn reset(&mut self) {
        self.history_valid = false;
    }

    /// Render targets were rebuilt: drop cached target bind groups and reset history.
    pub fn reset_targets(&mut self) {
        self.history_valid = false;
        self.cache = None;
        self.hiz.invalidate_targets();
    }

    /// Build the reverse-Z Hi-Z pyramid from scene depth (timed as its own GPU pass).
    pub fn record_hiz(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        if ctx.settings.ssr_quality == Level::Off || ctx.settings.debug_view != DebugView::Lit {
            return;
        }
        self.hiz.record(ctx.device, enc, &ctx.targets.depth.view, ctx.targets.render_size);
    }

    fn ssr_max_iterations(ctx: &PassCtx) -> u32 {
        match ctx.settings.ssr_quality {
            Level::Off => 0,
            Level::Low => 20,
            Level::Medium => 28,
            // Ultra is the native-resolution tier; High's temporal-upscale render scale keeps the 40 cap.
            Level::High | Level::Ultra => if ctx.settings.render_scale >= 0.995 { 56 } else { 40 },
        }
    }

    fn rebuild_cache(&mut self, ctx: &PassCtx) {
        let keys = (
            &ctx.targets.ssr_src.view as *const wgpu::TextureView as usize,
            &ctx.targets.depth.view as *const wgpu::TextureView as usize,
            &ctx.targets.ssr_normal_rough.view as *const wgpu::TextureView as usize,
            &ctx.targets.velocity.view as *const wgpu::TextureView as usize,
        );
        let gen = (self.gen, self.hiz.generation());
        let stale = self.cache.as_ref().map_or(true, |c| c.keys != keys || c.gen != gen);
        if !stale {
            return;
        }
        let hiz_view = self.hiz.view().expect("Hi-Z pyramid must be built before SSR trace");
        let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        use wgpu::BindingResource as R;
        let trace_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssr trace bg"),
            layout: &self.trace_layout,
            entries: &[
                e(0, self.params.as_entire_binding()),
                e(1, R::TextureView(&ctx.targets.ssr_src.view)),
                e(2, R::TextureView(&ctx.targets.depth.view)),
                e(3, R::TextureView(&ctx.targets.ssr_normal_rough.view)),
                e(4, R::TextureView(hiz_view)),
                e(5, R::Sampler(&self.sampler)),
                e(6, R::TextureView(&self.raw_view)),
            ],
        });
        let mut temporal_bg: [Option<wgpu::BindGroup>; 2] = std::array::from_fn(|_| None);
        let mut composite_bg: [Option<wgpu::BindGroup>; 2] = std::array::from_fn(|_| None);
        for read in 0..2usize {
            let write = 1 - read;
            temporal_bg[read] = Some(ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ssr temporal bg"),
                layout: &self.temporal_layout,
                entries: &[
                    e(0, self.params.as_entire_binding()),
                    e(1, R::TextureView(&self.raw_view)),
                    e(2, R::TextureView(&self.hist_views[read])),
                    e(3, R::TextureView(&ctx.targets.velocity.view)),
                    e(4, R::Sampler(&self.sampler)),
                    e(5, R::TextureView(&self.hist_views[write])),
                ],
            }));
            composite_bg[read] = Some(ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ssr composite bg"),
                layout: &self.composite_layout,
                entries: &[
                    e(0, self.params.as_entire_binding()),
                    e(1, R::TextureView(&self.hist_views[read])),
                    e(2, R::TextureView(&ctx.targets.ssr_normal_rough.view)),
                    e(3, R::TextureView(&ctx.targets.depth.view)),
                    e(4, R::TextureView(&ctx.targets.ssr_src.view)),
                ],
            }));
        }
        self.cache = Some(Cache {
            keys,
            gen,
            trace_bg,
            temporal_bg: [temporal_bg[0].take().unwrap(), temporal_bg[1].take().unwrap()],
            composite_bg: [composite_bg[0].take().unwrap(), composite_bg[1].take().unwrap()],
        });
    }

    /// Run Hi-Z + trace + temporal accumulation + composite (Hi-Z is normally recorded separately).
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        if ctx.settings.ssr_quality == Level::Off || ctx.settings.debug_view != DebugView::Lit {
            return;
        }
        let rs = ctx.targets.render_size;
        self.ensure_size(ctx.device, rs);
        // Defensive: if record_hiz was skipped (direct caller), make sure the pyramid matches the target.
        if self.hiz.mip_sizes().first().copied() != Some(rs) {
            self.hiz.record(ctx.device, enc, &ctx.targets.depth.view, rs);
        }

        let extent = wgpu::Extent3d { width: rs.0, height: rs.1, depth_or_array_layers: 1 };
        enc.copy_texture_to_texture(ctx.targets.hdr[0].texture.as_image_copy(), ctx.targets.ssr_src.texture.as_image_copy(), extent);

        let frame_idx = ctx.globals.params[0];
        if frame_idx != self.last_frame.wrapping_add(1) {
            self.history_valid = false;
        }
        self.last_frame = frame_idx;
        let prev_history_valid = self.history_valid;

        let g = ctx.globals;
        let exposure = if g.exposure.x.is_finite() { g.exposure.x.max(0.0) } else { 1.0 };
        let scaled = |v: Vec4| [v.x * exposure, v.y * exposure, v.z * exposure, 0.0];
        let ratio = if g.exposure.y > 1e-12 && g.exposure.y.is_finite() { g.exposure.x / g.exposure.y } else { 1.0 };
        let max_iters = Self::ssr_max_iterations(ctx);
        let params = SsrUniformGpu {
            inv_view_proj: g.inv_view_proj,
            view_proj: g.view_proj,
            camera_pos: [g.camera_pos.x, g.camera_pos.y, g.camera_pos.z, g.camera_pos.w],
            render_size: [rs.0 as f32, rs.1 as f32, 1.0 / rs.0.max(1) as f32, 1.0 / rs.1.max(1) as f32],
            sky_zenith: scaled(g.sky_zenith),
            sky_horizon: scaled(g.sky_horizon),
            ground_ambient: scaled(g.ground_ambient),
            ambient_fill: scaled(g.ambient_fill),
            cfg: [max_iters as f32, SSR_MAX_DIST_M, SSR_HDR_CLAMP, SSR_STRENGTH],
            cfg2: [frame_idx as f32, ratio, if prev_history_valid { 1.0 } else { 0.0 }, SSR_ROUGH_CUTOFF],
            cfg3: [self.hiz.mip_count().saturating_sub(1) as f32, 0.0, 0.0, 0.0],
            ambient_cube: [0, 1, 2, 3, 4, 5].map(|i| scaled(g.ambient_cube[i])),
        };
        ctx.queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        self.rebuild_cache(ctx);

        let read = self.latest;
        let write = 1 - self.latest;
        {
            let cache = self.cache.as_ref().expect("cache built above");
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ssr trace"), timestamp_writes: None });
            pass.set_pipeline(&self.trace_pipeline);
            pass.set_bind_group(0, &cache.trace_bg, &[]);
            pass.dispatch_workgroups(rs.0.div_ceil(8), rs.1.div_ceil(8), 1);
        }
        {
            let cache = self.cache.as_ref().expect("cache built above");
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ssr temporal"), timestamp_writes: None });
            pass.set_pipeline(&self.temporal_pipeline);
            pass.set_bind_group(0, &cache.temporal_bg[read], &[]);
            pass.dispatch_workgroups(rs.0.div_ceil(8), rs.1.div_ceil(8), 1);
        }
        self.latest = write;
        self.history_valid = true;
        {
            let cache = self.cache.as_ref().expect("cache built above");
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ssr composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.hdr[0].view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.composite_pipeline);
            pass.set_bind_group(0, &cache.composite_bg[self.latest], &[]);
            pass.draw(0..3, 0..1);
        }
        ctx.counters.draw_calls += 1;
    }
}
