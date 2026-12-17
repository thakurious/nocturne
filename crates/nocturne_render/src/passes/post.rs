//! Post chain: bloom pyramid, exposure metering, optional spatial upscale, and the fused display pass.
//! OWNER: AO/temporal/post engineer.
//!
//! Frame use (renderer.rs): `record_bloom` (down chain, meter, up chain) then `record` (upscale if needed, then sharpen + bloom mix +
//! vignette + display transform + grade + grain + dither -> target), then `after_submit` once the command buffer is submitted so the
//! metering readback can be mapped. `measured_log2_luminance()` is what the exposure controller consumes (a few frames late, never
//! blocking).
//!
//! Inputs are pre-exposed linear HDR (docs/WAVE2.md section 4): nothing here applies exposure.
//! Guides: docs/references/temporal-post-performance.md 3.4 / 3.5, Blueprint Bin spatial-image-upscaling--blinue-magpie (upscale + sharpen).

use super::*;
use crate::layouts::{depth_tex, filtering_sampler, float_tex};
use crate::settings::{RenderSettings, Tonemapper, COLOR_LUT_BYTES, COLOR_LUT_SIZE};
use crate::shader;
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

const BLOOM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Must match `BLOOM_DECAY` in bloom.wgsl.
const BLOOM_DECAY: f32 = 0.7;
const MAX_BLOOM_LEVELS: u32 = 6;
const METER_RING: usize = 3;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostParams {
    grade: [f32; 4],
    bloomp: [f32; 4],
    misc: [f32; 4],
    tone_shadow: [f32; 4],
    tone_highlight: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeterParams {
    src_size: [f32; 4],
    depth_size: [f32; 4],
    cfg: [f32; 4],
}

struct BloomRes {
    base: (u32, u32),
    levels: u32,
    _tex: wgpu::Texture,
    views: Vec<wgpu::TextureView>,
}

struct UpRes {
    size: (u32, u32),
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
}

struct Slot {
    buf: wgpu::Buffer,
    state: Arc<AtomicU8>, // 0 free, 1 mapping requested, 2 mapped and ready
}

pub struct PostPass {
    private_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Debug views bypass the spatial upscaler and read the render-resolution buffer with nearest
    /// sampling, so per-pixel diagnostics (screen-door dither, normals, IDs) stay texel-exact.
    nearest_sampler: wgpu::Sampler,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    params: wgpu::Buffer,
    // spatial upscale
    up_layout: wgpu::BindGroupLayout,
    up_pipe: wgpu::RenderPipeline,
    up_uniform: wgpu::Buffer,
    upscaled: Option<UpRes>,
    // bloom
    bloom_layout: wgpu::BindGroupLayout,
    pipe_first: wgpu::RenderPipeline,
    pipe_down: wgpu::RenderPipeline,
    pipe_up: wgpu::RenderPipeline,
    bloom: Option<BloomRes>,
    bloom_ready: bool,
    black: wgpu::Texture,
    black_view: wgpu::TextureView,
    /// Hardware-sampled 16^3 Rgba8Unorm colour-grading LUT (initially exact identity).
    _lut_tex: wgpu::Texture,
    lut_view: wgpu::TextureView,
    // metering
    meter_layout: wgpu::BindGroupLayout,
    meter_pipe: wgpu::ComputePipeline,
    meter_params: wgpu::Buffer,
    meter_out: wgpu::Buffer,
    ring: Vec<Slot>,
    pending: Option<usize>,
    latest: Option<f32>,
    metered_frames: u32,
}

fn fullscreen_pipeline(device: &wgpu::Device, label: &str, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, fs: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>) -> wgpu::RenderPipeline {
    let targets = [color_target(format, blend)];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(fragment_state(module, fs, &targets)),
        multiview_mask: None,
        cache: None,
    })
}

fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }
}

/// Number of bloom levels for a source of `size` (each level at least 4 px on its short side).
pub fn bloom_levels(size: (u32, u32)) -> u32 {
    let base = ((size.0 + 1) / 2, (size.1 + 1) / 2);
    let mut l = MAX_BLOOM_LEVELS;
    while l > 1 && (base.0.min(base.1) >> (l - 1)) < 4 {
        l -= 1;
    }
    l
}

/// 1 / sum of the decay series: makes the pyramid sum an average of the blurred copies.
pub fn bloom_norm(levels: u32) -> f32 {
    let s: f32 = (0..levels).map(|j| BLOOM_DECAY.powi(j as i32)).sum();
    1.0 / s
}

impl PostPass {
    pub fn new(device: &wgpu::Device, _queue: &wgpu::Queue, _layouts: &BindLayouts) -> Self {
        let f = wgpu::ShaderStages::FRAGMENT;
        let d2 = wgpu::TextureViewDimension::D2;
        let private_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post private (group 3)"),
            entries: &[
                float_tex(0, f, d2),
                filtering_sampler(1, f),
                depth_tex(2, f, d2),
                // Rgba16Float / Rg16Float are filterable but we only textureLoad them.
                float_tex(3, f, d2),
                float_tex(4, f, d2),
                float_tex(5, f, d2),
                uniform_entry(6, f),
                float_tex(7, f, wgpu::TextureViewDimension::D3),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post nearest"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("post params"), size: std::mem::size_of::<PostParams>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });

        // spatial upscale
        let up_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("upscale"),
            entries: &[float_tex(0, f, d2), uniform_entry(1, f)],
        });
        let up_module = shader::module(device, "upscale.wgsl", shader::NO_DEFINES);
        let up_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("upscale"), bind_group_layouts: &[Some(&up_layout)], immediate_size: 0 });
        let up_pipe = fullscreen_pipeline(device, "upscale", &up_module, &up_pl, "fs_main", BLOOM_FORMAT, None);
        let up_uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("upscale size"), size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });

        // bloom
        let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("bloom"), entries: &[float_tex(0, f, d2), filtering_sampler(1, f)] });
        let bloom_module = shader::module(device, "bloom.wgsl", shader::NO_DEFINES);
        let bloom_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("bloom"), bind_group_layouts: &[Some(&bloom_layout)], immediate_size: 0 });
        let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let pipe_first = fullscreen_pipeline(device, "bloom down first", &bloom_module, &bloom_pl, "fs_down_first", BLOOM_FORMAT, None);
        let pipe_down = fullscreen_pipeline(device, "bloom down", &bloom_module, &bloom_pl, "fs_down", BLOOM_FORMAT, None);
        let pipe_up = fullscreen_pipeline(device, "bloom up", &bloom_module, &bloom_pl, "fs_up", BLOOM_FORMAT, Some(wgpu::BlendState { color: add, alpha: add }));
        let black = simple_2d_texture(device, "bloom off (black)", (1, 1), BLOOM_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING);
        let black_view = black.create_view(&Default::default());
        let identity_lut = crate::settings::color_lut_preset_bytes(crate::settings::ColorLutPreset::Neutral);
        let lut_desc = wgpu::TextureDescriptor {
            label: Some("color grade LUT (16^3)"),
            size: wgpu::Extent3d { width: COLOR_LUT_SIZE, height: COLOR_LUT_SIZE, depth_or_array_layers: COLOR_LUT_SIZE },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D3),
        };
        let lut_tex = device.create_texture_with_data(_queue, &lut_desc, wgpu::util::TextureDataOrder::LayerMajor, &identity_lut);
        let lut_view = lut_tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D3), ..Default::default() });

        // metering
        let c = wgpu::ShaderStages::COMPUTE;
        let meter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meter"),
            entries: &[
                uniform_entry(0, c),
                float_tex_nf(1, c),
                depth_tex(2, c, d2),
                wgpu::BindGroupLayoutEntry { binding: 3, visibility: c, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None }, count: None },
            ],
        });
        let meter_module = shader::module(device, "meter.wgsl", shader::NO_DEFINES);
        let meter_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("meter"), bind_group_layouts: &[Some(&meter_layout)], immediate_size: 0 });
        let meter_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("meter"), layout: Some(&meter_pl), module: &meter_module, entry_point: Some("meter"), compilation_options: Default::default(), cache: None });
        let meter_params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("meter params"), size: std::mem::size_of::<MeterParams>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let meter_out = device.create_buffer(&wgpu::BufferDescriptor { label: Some("meter out"), size: 16, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let ring = (0..METER_RING)
            .map(|_| Slot { buf: device.create_buffer(&wgpu::BufferDescriptor { label: Some("meter readback"), size: 16, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }), state: Arc::new(AtomicU8::new(0)) })
            .collect();
        Self {
            private_layout,
            sampler,
            nearest_sampler,
            pipelines: HashMap::new(),
            params,
            up_layout,
            up_pipe,
            up_uniform,
            upscaled: None,
            bloom_layout,
            pipe_first,
            pipe_down,
            pipe_up,
            bloom: None,
            bloom_ready: false,
            black,
            black_view,
            _lut_tex: lut_tex,
            lut_view,
            meter_layout,
            meter_pipe,
            meter_params,
            meter_out,
            ring,
            pending: None,
            latest: None,
            metered_frames: 0,
        }
    }

    /// Replace the 16^3 colour-grading LUT (Rgba8Unorm, x = red, y = green, z = blue, x fastest). The pass owns a
    /// single LUT texture so the bind group view identity never changes and no per-frame bind group rebuild is needed.
    pub fn set_color_lut(&self, queue: &wgpu::Queue, data: &[u8; COLOR_LUT_BYTES]) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self._lut_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(COLOR_LUT_SIZE * 4), rows_per_image: Some(COLOR_LUT_SIZE) },
            wgpu::Extent3d { width: COLOR_LUT_SIZE, height: COLOR_LUT_SIZE, depth_or_array_layers: COLOR_LUT_SIZE },
        );
    }

    fn pipeline(&mut self, device: &wgpu::Device, layouts: &BindLayouts, format: wgpu::TextureFormat) -> &wgpu::RenderPipeline {
        let private = &self.private_layout;
        self.pipelines.entry(format).or_insert_with(|| {
            let defines = if format.remove_srgb_suffix() != format { shader::NO_DEFINES } else { shader::POST_SRGB_ENCODE };
            let module = shader::module(device, "post.wgsl", defines);
            let layout = layouts.pipeline_layout(device, "post layout", true, true, false, Some(private));
            fullscreen_pipeline_g(device, "post", &module, &layout, "fs_main", format)
        })
    }

    /// Average log2 luminance of a recent pre-exposed frame, if a reading has arrived (a few frames old; never blocks).
    pub fn measured_log2_luminance(&mut self) -> Option<f32> {
        self.collect();
        // The first readings after a start / cut come from frames rendered with a different exposure: ignore the very first.
        if self.metered_frames < 2 {
            return None;
        }
        if std::env::var_os("NOCTURNE_POST_DEBUG").is_some() {
            eprintln!("[post] measured log2 luminance {:?} (key {:.2})", self.latest, crate::exposure::KEY_VALUE.log2());
        }
        self.latest
    }

    /// Forget measurements (camera cut / settings change).
    pub fn reset_metering(&mut self) {
        self.latest = None;
        self.metered_frames = 0;
    }

    fn collect(&mut self) {
        for s in &self.ring {
            if s.state.load(Ordering::Acquire) != 2 {
                continue;
            }
            let (v, w) = {
                let data = s.buf.slice(..).get_mapped_range().unwrap();
                let f: &[f32] = bytemuck::cast_slice(&data);
                (f[0], f[1])
            };
            s.buf.unmap();
            s.state.store(0, Ordering::Release);
            if v.is_finite() && w > 0.0 {
                self.latest = Some(v);
                self.metered_frames = self.metered_frames.saturating_add(1);
            }
        }
    }

    /// Call after `queue.submit`: requests the async map of this frame's metering copy (polled by the renderer's timer poll).
    pub fn after_submit(&mut self) {
        if let Some(i) = self.pending.take() {
            let state = self.ring[i].state.clone();
            state.store(1, Ordering::Release);
            let st2 = state.clone();
            self.ring[i].buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                st2.store(if r.is_ok() { 2 } else { 0 }, Ordering::Release);
            });
        }
    }

    fn ensure_bloom(&mut self, device: &wgpu::Device, scene: (u32, u32)) -> u32 {
        let levels = bloom_levels(scene);
        let base = ((scene.0 + 1) / 2, (scene.1 + 1) / 2);
        if self.bloom.as_ref().map_or(true, |b| b.base != base || b.levels != levels) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bloom pyramid"),
                size: wgpu::Extent3d { width: base.0, height: base.1, depth_or_array_layers: 1 },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: BLOOM_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let views = (0..levels).map(|m| tex.create_view(&wgpu::TextureViewDescriptor { label: Some("bloom mip"), base_mip_level: m, mip_level_count: Some(1), ..Default::default() })).collect();
            self.bloom = Some(BloomRes { base, levels, _tex: tex, views });
        }
        levels
    }

    fn fs_pass(&self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, pipe: &wgpu::RenderPipeline, src: &wgpu::TextureView, dst: &wgpu::TextureView, load: bool, label: &str) {
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.bloom_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) }],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: if load { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(wgpu::Color::BLACK) }, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Step 11a: bloom downsample chain, exposure metering, bloom upsample chain. `scene` is the TAA output when TAA ran.
    pub fn record_bloom(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, scene: Option<(&wgpu::TextureView, (u32, u32))>) {
        self.bloom_ready = false;
        let s = ctx.settings;
        let want_bloom = s.bloom && s.post.bloom_strength > 0.0 && s.debug_view == crate::settings::DebugView::Lit;
        let want_meter = s.auto_exposure && s.debug_view == crate::settings::DebugView::Lit;
        if !want_bloom && !want_meter {
            return;
        }
        let (scene_view_default, scene_size_default) = scene.unwrap_or((&ctx.targets.hdr[0].view, ctx.targets.render_size));
        // Bloom is low-frequency: when the temporal upscaler feeds an output-resolution image (High at
        // 0.80 scale), run the pyramid at render resolution instead of paying full display-resolution
        // pixels for both the bloom chain and the exposure meter (hdr[0] still holds the current scene).
        let use_render_res = ctx.settings.upscaler == crate::settings::Upscaler::Temporal
            && scene_size_default != ctx.targets.render_size
            && ctx.settings.debug_view == crate::settings::DebugView::Lit;
        let (scene_view, scene_size) = if use_render_res {
            (&ctx.targets.hdr[0].view, ctx.targets.render_size)
        } else {
            (scene_view_default, scene_size_default)
        };
        let levels = self.ensure_bloom(ctx.device, scene_size);
        let (views, base) = {
            let b = self.bloom.as_ref().unwrap();
            (b.views.clone(), b.base)
        };
        // Down chain.
        self.fs_pass(ctx.device, enc, &self.pipe_first, scene_view, &views[0], false, "bloom down 0");
        for k in 1..levels as usize {
            self.fs_pass(ctx.device, enc, &self.pipe_down, &views[k - 1], &views[k], false, "bloom down");
        }
        // Meter (on the pristine down chain, before the up chain adds into it).
        if want_meter {
            let m = 3.min(levels as usize - 1);
            let msize = ((base.0 >> m).max(1), (base.1 >> m).max(1));
            let mp = MeterParams {
                src_size: [msize.0 as f32, msize.1 as f32, 1.0 / msize.0 as f32, 1.0 / msize.1 as f32],
                depth_size: [ctx.targets.render_size.0 as f32, ctx.targets.render_size.1 as f32, 0.0, 0.0],
                cfg: [0.35, 3.0, -14.0, 0.0],
            };
            ctx.queue.write_buffer(&self.meter_params, 0, bytemuck::bytes_of(&mp));
            let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("meter"),
                layout: &self.meter_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.meter_params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[m]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&ctx.targets.depth.view) },
                    wgpu::BindGroupEntry { binding: 3, resource: self.meter_out.as_entire_binding() },
                ],
            });
            {
                let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("meter"), timestamp_writes: None });
                p.set_pipeline(&self.meter_pipe);
                p.set_bind_group(0, &bg, &[]);
                p.dispatch_workgroups(1, 1, 1);
            }
            self.collect();
            if let Some(i) = (0..self.ring.len()).find(|&i| self.ring[i].state.load(Ordering::Acquire) == 0) {
                enc.copy_buffer_to_buffer(&self.meter_out, 0, &self.ring[i].buf, 0, 16);
                self.pending = Some(i);
            }
        }
        // Up chain (additive).
        if want_bloom {
            for k in (0..levels as usize - 1).rev() {
                self.fs_pass(ctx.device, enc, &self.pipe_up, &views[k + 1], &views[k], true, "bloom up");
            }
            self.bloom_ready = true;
        }
    }

    /// Step 11b. Reads the scene (TAA output when it ran, else `hdr[resolved]`), writes `target` (output resolution, `format`).
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, format: wgpu::TextureFormat, resolved: usize, taa_out: Option<(&wgpu::TextureView, (u32, u32))>) {
        let t = ctx.targets;
        let (mut scene_view, scene_size) = taa_out.unwrap_or((&t.hdr[resolved].view, t.render_size));

        // Spatial upscale when the scene is smaller than the output (Upscaler::Spatial, or TAA off below render_scale 1).
        // Debug views skip it and read the render-resolution buffer with nearest sampling (pixel-exact diagnostics).
        let is_lit = ctx.settings.debug_view == crate::settings::DebugView::Lit;
        if scene_size != t.output_size && is_lit {
            if self.upscaled.as_ref().map_or(true, |u| u.size != t.output_size) {
                let tex = simple_2d_texture(ctx.device, "upscaled scene", t.output_size, BLOOM_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
                let view = tex.create_view(&Default::default());
                self.upscaled = Some(UpRes { size: t.output_size, _tex: tex, view });
            }
            let up = self.upscaled.as_ref().unwrap();
            let o = t.output_size;
            ctx.queue.write_buffer(&self.up_uniform, 0, bytemuck::cast_slice(&[o.0 as f32, o.1 as f32, 1.0 / o.0 as f32, 1.0 / o.1 as f32]));
            let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("upscale"),
                layout: &self.up_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(scene_view) }, wgpu::BindGroupEntry { binding: 1, resource: self.up_uniform.as_entire_binding() }],
            });
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("upscale"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &up.view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.up_pipe);
                pass.set_bind_group(0, &bg, &[]);
                pass.draw(0..3, 0..1);
            }
            ctx.counters.draw_calls += 1;
            scene_view = &self.upscaled.as_ref().unwrap().view;
        }

        let st = &ctx.settings.post;
        let cg = &st.color_grade;
        let bloom_on = self.bloom_ready;
        let levels = self.bloom.as_ref().map_or(1, |b| b.levels);
        let pp = PostParams {
            grade: [st.contrast, st.saturation, st.vignette, st.grain],
            bloomp: [if bloom_on { st.bloom_strength } else { 0.0 }, bloom_norm(levels), 0.0, 0.0],
            misc: [ctx.settings.sharpen, tonemapper_id(st.tonemapper), cg.lut_strength.clamp(0.0, 1.0), cg.halation.max(0.0)],
            tone_shadow: [cg.split_tone_shadow[0], cg.split_tone_shadow[1], cg.split_tone_shadow[2], 0.0],
            tone_highlight: [cg.split_tone_highlight[0], cg.split_tone_highlight[1], cg.split_tone_highlight[2], 0.0],
        };
        ctx.queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&pp));
        let bloom_view = if bloom_on { &self.bloom.as_ref().unwrap().views[0] } else { &self.black_view };
        let hdr_sampler = if is_lit { &self.sampler } else { &self.nearest_sampler };
        let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post private"),
            layout: &self.private_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(scene_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(hdr_sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&t.depth.view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&t.normal_rough.view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&t.velocity.view) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(bloom_view) },
                wgpu::BindGroupEntry { binding: 6, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&self.lut_view) },
            ],
        });
        let pipeline = self.pipeline(ctx.device, ctx.layouts, format).clone();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("post"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(1, ctx.lighting_bg, &[]);
        pass.set_bind_group(3, &bg, &[]);
        pass.draw(0..3, 0..1);
        ctx.counters.draw_calls += 1;
        let _ = &self.black;
    }
}

fn tonemapper_id(t: Tonemapper) -> f32 {
    t as u32 as f32
}

fn float_tex_nf(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

fn fullscreen_pipeline_g(device: &wgpu::Device, label: &str, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, fs: &str, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    fullscreen_pipeline(device, label, module, layout, fs, format, None)
}

#[allow(dead_code)]
fn _unused(_: &RenderSettings) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bloom_levels_shrink_for_small_targets() {
        assert_eq!(bloom_levels((1920, 1200)), 6);
        assert_eq!(bloom_levels((1280, 800)), 6);
        assert!(bloom_levels((64, 64)) < 6);
        assert_eq!(bloom_levels((8, 8)), 1);
    }

    #[test]
    fn bloom_levels_support_temporal_upscale_output_and_render_sizes() {
        // High (0.80 render scale -> 1536x960) temporally upscales to 1920x1200; bloom and metering
        // consume the TAA output at display resolution, and both sizes keep the full 6-level pyramid.
        assert_eq!(bloom_levels((1920, 1200)), 6);
        assert_eq!(bloom_levels((1536, 960)), 6);
    }

    #[test]
    fn bloom_norm_makes_the_series_an_average() {
        for levels in 1..=6 {
            let s: f32 = (0..levels).map(|j| BLOOM_DECAY.powi(j as i32)).sum();
            assert!((s * bloom_norm(levels) - 1.0).abs() < 1e-5);
        }
    }
}
