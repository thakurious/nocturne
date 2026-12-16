//! Half-resolution volumetric sun light shafts (crepuscular rays).
//!
//! Runs right after `clouds` and before `taa` on the Lit debug view, gated by
//! `RenderSettings::volumetric_fog_quality` (Off = skipped, Low = 12, Medium = 16, High = 24 steps).
//! Three small GPU stages share half-render-resolution `Rgba16Float` buffers:
//!   1. `cs_shafts` (compute 8x8): camera raymarch to 110 m / scene depth hit with 1-tap directional
//!      shadow visibility, cloud shadow, height haze and single-scattering transmittance.
//!   2. `cs_shafts_blur` (compute 8x8): 3x3 depth-aware bilateral blur hiding the IGN ray-start jitter.
//!   3. `fs_shafts_composite` (fullscreen): additive depth-aware 2x2 upsample of the blurred radiance
//!      into the HDR scene colour, applying pre-exposure (`G.exposure.x`).
//!
//! Bind groups are cached by scene-depth view identity, shadow-map view identity and buffer
//! generation, so steady-state frames allocate zero bind groups. Adapted from
//! gokayfem/shader-skills (MIT) `worlds/dive/source/src/shaders.js` (`W_RAYS`, `W_RBLUR`).

use super::*;
use crate::shader;
use crate::targets::HDR_FORMAT;
use glam::{Mat4, Vec4};

const MAX_STEPS: f32 = 24.0;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ShaftUniformGpu {
    inv_view_proj: Mat4,
    camera_pos: Vec4,  // xyz world camera, w = near plane
    camera_fwd: Vec4,  // xyz camera forward, w = tan(fov_y/2)
    sun_dir: Vec4,     // xyz towards the key sun
    sun_illum: Vec4,   // xyz sun illuminance (klx)
    sky_horizon: Vec4, // xyz radiance, w = fog density (1/m)
    sky_zenith: Vec4,  // xyz radiance, w = cloud coverage
    wind_time: Vec4,   // xy wind (m/s), z time (s)
    render_size: Vec4, // w, h, 1/w, 1/h
    params: Vec4,      // x steps, y frame index
}

struct Cache {
    depth_key: usize,
    shadow_key: usize,
    gen: u64,
    rays_bg: wgpu::BindGroup,
    blur_bg: wgpu::BindGroup,
    composite_bg: wgpu::BindGroup,
}

pub struct ShaftsPass {
    rays_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    composite_private_layout: wgpu::BindGroupLayout,
    rays_pipeline: wgpu::ComputePipeline,
    blur_pipeline: wgpu::ComputePipeline,
    composite_pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    shadow_samp: wgpu::Sampler,
    raw_tex: wgpu::Texture,
    raw_view: wgpu::TextureView,
    blur_tex: wgpu::Texture,
    blur_view: wgpu::TextureView,
    out_size: (u32, u32),
    gen: u64,
    cache: Option<Cache>,
}

fn compute_storage_write(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn compute_tex_depth(binding: u32, array: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: if array { wgpu::TextureViewDimension::D2Array } else { wgpu::TextureViewDimension::D2 },
            multisampled: false,
        },
        count: None,
    }
}

fn compute_tex_float(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn compute_uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn make_targets(device: &wgpu::Device, size: (u32, u32)) -> (wgpu::Texture, wgpu::TextureView, wgpu::Texture, wgpu::TextureView) {
    let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING;
    let raw_tex = simple_2d_texture(device, "shafts raw", size, HDR_FORMAT, usage);
    let raw_view = raw_tex.create_view(&Default::default());
    let blur_tex = simple_2d_texture(device, "shafts blur", size, HDR_FORMAT, usage);
    let blur_view = blur_tex.create_view(&Default::default());
    (raw_tex, raw_view, blur_tex, blur_view)
}

impl ShaftsPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let rays_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shafts rays cs bgl"),
            entries: &[
                compute_storage_write(0),
                compute_tex_depth(1, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                compute_tex_depth(3, false),
                compute_uniform(4),
                compute_uniform(5),
            ],
        });
        let rays_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("shafts rays cs layout"), bind_group_layouts: &[Some(&rays_layout)], immediate_size: 0 });
        let rays_module = shader::module(device, "shafts.wgsl", shader::KERNEL_SHAFTS_RAYS);
        let rays_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("shafts rays cs"),
            layout: Some(&rays_pl),
            module: &rays_module,
            entry_point: Some("cs_shafts"),
            compilation_options: Default::default(),
            cache: None,
        });

        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shafts blur cs bgl"),
            entries: &[compute_tex_float(0), compute_storage_write(1)],
        });
        let blur_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("shafts blur cs layout"), bind_group_layouts: &[Some(&blur_layout)], immediate_size: 0 });
        let blur_module = shader::module(device, "shafts.wgsl", shader::KERNEL_SHAFTS_BLUR);
        let blur_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("shafts blur cs"),
            layout: Some(&blur_pl),
            module: &blur_module,
            entry_point: Some("cs_shafts_blur"),
            compilation_options: Default::default(),
            cache: None,
        });

        let composite_private_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shafts composite private (group 3)"),
            entries: &[crate::layouts::float_tex(0, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2)],
        });
        let composite_layout = layouts.pipeline_layout(device, "shafts composite layout", true, true, false, Some(&composite_private_layout));
        let composite_module = shader::module(device, "shafts.wgsl", shader::KERNEL_SHAFTS_COMPOSITE);
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let targets = [color_target(HDR_FORMAT, Some(blend))];
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shafts composite"),
            layout: Some(&composite_layout),
            vertex: wgpu::VertexState { module: &composite_module, entry_point: Some("vs_shafts_composite"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&composite_module, "fs_shafts_composite", &targets)),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shafts uniform"),
            size: std::mem::size_of::<ShaftUniformGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Nearest comparison sampler: 1 hardware depth tap per raymarch sample (no PCF; the
        // bilateral blur and TAA hide the jitter, and the volume march does not need soft edges).
        let shadow_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shafts shadow nearest comparison"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..Default::default()
        });
        let (raw_tex, raw_view, blur_tex, blur_view) = make_targets(device, (1, 1));
        Self {
            rays_layout,
            blur_layout,
            composite_private_layout,
            rays_pipeline,
            blur_pipeline,
            composite_pipeline,
            uniform_buf,
            shadow_samp,
            raw_tex,
            raw_view,
            blur_tex,
            blur_view,
            out_size: (1, 1),
            gen: 0,
            cache: None,
        }
    }

    /// Allocate half-render-resolution buffers only when `render_size` changes.
    pub fn ensure_size(&mut self, device: &wgpu::Device, render_size: (u32, u32)) {
        let half = ((render_size.0.div_ceil(2)).max(1), (render_size.1.div_ceil(2)).max(1));
        if half == self.out_size && self.gen > 0 {
            return;
        }
        let (raw_tex, raw_view, blur_tex, blur_view) = make_targets(device, half);
        self.raw_tex = raw_tex;
        self.raw_view = raw_view;
        self.blur_tex = blur_tex;
        self.blur_view = blur_view;
        self.out_size = half;
        self.gen = self.gen.wrapping_add(1);
        self.cache = None;
    }

    /// Called from `Renderer::new` and `Renderer::rebuild_targets`.
    pub fn resize(&mut self, device: &wgpu::Device, render_size: (u32, u32)) {
        self.ensure_size(device, render_size);
    }

    fn rebuild_cache(&mut self, ctx: &PassCtx, shadow_map: &wgpu::TextureView, shadow_uniform: &wgpu::Buffer) -> bool {
        let depth_key = &ctx.targets.depth.view as *const wgpu::TextureView as usize;
        let shadow_key = shadow_map as *const wgpu::TextureView as usize;
        let stale = self.cache.as_ref().map_or(true, |c| c.depth_key != depth_key || c.shadow_key != shadow_key || c.gen != self.gen);
        if !stale {
            return false;
        }
        let rays_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shafts rays cs bg"),
            layout: &self.rays_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&self.raw_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(shadow_map) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.shadow_samp) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&ctx.targets.depth.view) },
                wgpu::BindGroupEntry { binding: 4, resource: self.uniform_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: shadow_uniform.as_entire_binding() },
            ],
        });
        let blur_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shafts blur cs bg"),
            layout: &self.blur_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&self.raw_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.blur_view) },
            ],
        });
        let composite_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shafts composite private"),
            layout: &self.composite_private_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&self.blur_view) }],
        });
        self.cache = Some(Cache { depth_key, shadow_key, gen: self.gen, rays_bg, blur_bg, composite_bg });
        true
    }

    /// Step 8b: after clouds composite, before TAA. Returns true when GPU work was recorded.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, shadow_map: &wgpu::TextureView, shadow_uniform: &wgpu::Buffer) -> bool {
        let quality = ctx.settings.volumetric_fog_quality;
        if quality == crate::settings::Level::Off {
            return false;
        }
        let g = ctx.globals;
        // Night / sun below horizon / shadows disabled: skip cleanly (zero GPU work).
        if g.exposure.w <= 0.02 || g.celestial_sun.y <= 0.01 || g.params[3] == 0 {
            return false;
        }
        self.ensure_size(ctx.device, ctx.targets.render_size);

        let steps = match quality {
            crate::settings::Level::Low => 12.0,
            crate::settings::Level::Medium => 16.0,
            _ => MAX_STEPS,
        };
        let env = &ctx.frame.env;
        let u = ShaftUniformGpu {
            inv_view_proj: g.inv_view_proj,
            camera_pos: ctx.frame.camera.pos.extend(g.camera_pos.w),
            camera_fwd: g.camera_fwd,
            sun_dir: g.sun_dir,
            sun_illum: g.sun_illum,
            sky_horizon: g.sky_horizon,
            sky_zenith: g.sky_zenith,
            wind_time: Vec4::new(env.wind.x, env.wind.y, ctx.frame.time, 0.0),
            render_size: g.render_size,
            params: Vec4::new(steps, g.params[0] as f32, 0.0, 0.0),
        };
        ctx.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&u));
        self.rebuild_cache(ctx, shadow_map, shadow_uniform);

        let cache = self.cache.as_ref().expect("cache built above");
        let wg_x = self.out_size.0.div_ceil(8);
        let wg_y = self.out_size.1.div_ceil(8);
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("shafts rays"), timestamp_writes: None });
            pass.set_pipeline(&self.rays_pipeline);
            pass.set_bind_group(0, &cache.rays_bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("shafts blur"), timestamp_writes: None });
            pass.set_pipeline(&self.blur_pipeline);
            pass.set_bind_group(0, &cache.blur_bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        {
            let t = ctx.targets;
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shafts composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.scene_color().view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(1, ctx.lighting_bg, &[]);
            pass.set_bind_group(3, &cache.composite_bg, &[]);
            pass.set_pipeline(&self.composite_pipeline);
            pass.draw(0..3, 0..1);
            ctx.counters.draw_calls += 1;
        }
        true
    }
}
