//! Volumetric cumulus (Medium/High only; Low/Off stay cirrus-only, drawn in `sky.rs`/`sky.wgsl`).
//! OWNER: atmosphere engineer. docs/references/atmosphere-clouds-desert.md section 3.3.
//! Step 8 of the frame order (after `sky`, before transparents): a compute pass raymarches the cumulus slab
//! into a fixed half-render-resolution buffer, then a fullscreen composite upsamples it onto
//! `ctx.targets.scene_color()`, masked by the full-resolution depth (clouds are always behind terrain).

use super::*;
use crate::layouts::depth_tex;
use crate::shader;
use crate::targets::HDR_FORMAT;
use glam::{Mat4, Vec3, Vec4};
use wgpu::util::DeviceExt;

const SHAPE_SIZE: u32 = 64;
const DETAIL_SIZE: u32 = 24;
const WEATHER_SIZE: u32 = 128;
/// Cloud-layer altitude band above ground, metres (3.3.1).
const CLOUD_H0_M: f32 = 2500.0;
const CLOUD_H1_M: f32 = 4200.0;

fn storage_tex_write(binding: u32, dim: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba16Float, view_dimension: dim }, count: None }
}
fn compute_tex3d(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false }, count: None }
}
fn compute_tex2d(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None }
}
fn compute_samp(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
}
fn compute_uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }
}
fn compute_depth_tex(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CloudUniformGpu {
    inv_view_proj: Mat4,
    camera_pos_r: Vec4,
    sun_dir: Vec4,
    moon_dir: Vec4,
    sun_cloud_color: Vec4,
    moon_cloud_color: Vec4,
    ambient_top: Vec4,
    ambient_bottom: Vec4,
    wind_time: Vec4, // xy wind, z time, w coverage
    params: Vec4,    // x steps, y light_steps, z out_w, w out_h
    params2: Vec4,   // x night factor (1 night..0 day), y precipitation, zw unused
    horizon_glow: Vec4, // xyz physical horizon-glow radiance, w elevation falloff (1/radians)
}

/// Cache entry for the fullscreen composite bind group (group 3). Rebuilt only when the depth target
/// changes (renderer target rebuild) or the cloud buffer is reallocated (resize / quality change).
struct CompositeCache {
    depth_key: usize,
    cloud_gen: u64,
    bg: wgpu::BindGroup,
}

/// Cache entry for the raymarch compute bind group (group 0). Rebuilt only when the scene depth
/// target changes or the cloud buffer is reallocated (never per frame).
struct ComputeCache {
    depth_key: usize,
    cloud_gen: u64,
    bg: wgpu::BindGroup,
}

pub struct CloudsPass {
    render_size: (u32, u32),
    quality: crate::settings::Level,
    out_size: (u32, u32),
    cloud_gen: u64,
    cloud_tex: wgpu::Texture,
    cloud_view: wgpu::TextureView,
    repeat_samp: wgpu::Sampler,
    clamp_samp: wgpu::Sampler,
    _shape_tex: wgpu::Texture,
    _detail_tex: wgpu::Texture,
    _weather_tex: wgpu::Texture,
    shape_view: wgpu::TextureView,
    detail_view: wgpu::TextureView,
    weather_view: wgpu::TextureView,
    compute_layout: wgpu::BindGroupLayout,
    compute_bg: Option<ComputeCache>,
    compute_pipeline: wgpu::ComputePipeline,
    uniform_buf: wgpu::Buffer,

    composite_private_layout: wgpu::BindGroupLayout,
    composite_pipeline: wgpu::RenderPipeline,
    composite_bg: Option<CompositeCache>,
}

impl CloudsPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &BindLayouts) -> Self {
        let shape_data = crate::atmo_noise::build_shape_rgba8(SHAPE_SIZE, 0xC105_ADE5u64);
        let shape_desc = wgpu::TextureDescriptor {
            label: Some("cloud shape noise"),
            size: wgpu::Extent3d { width: SHAPE_SIZE, height: SHAPE_SIZE, depth_or_array_layers: SHAPE_SIZE },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let shape_tex = device.create_texture_with_data(queue, &shape_desc, wgpu::util::TextureDataOrder::LayerMajor, &shape_data);
        let shape_view = shape_tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D3), ..Default::default() });

        let detail_data = crate::atmo_noise::build_detail_rgba8(DETAIL_SIZE, 0x0DE7_A11Du64);
        let detail_desc = wgpu::TextureDescriptor {
            label: Some("cloud detail noise"),
            size: wgpu::Extent3d { width: DETAIL_SIZE, height: DETAIL_SIZE, depth_or_array_layers: DETAIL_SIZE },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let detail_tex = device.create_texture_with_data(queue, &detail_desc, wgpu::util::TextureDataOrder::LayerMajor, &detail_data);
        let detail_view = detail_tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D3), ..Default::default() });

        let weather_data = crate::atmo_noise::build_weather_rgba8(WEATHER_SIZE, 0x5EA7_EEDEu64);
        let weather_desc = wgpu::TextureDescriptor {
            label: Some("cloud weather noise"),
            size: wgpu::Extent3d { width: WEATHER_SIZE, height: WEATHER_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let weather_tex = device.create_texture_with_data(queue, &weather_desc, wgpu::util::TextureDataOrder::LayerMajor, &weather_data);
        let weather_view = weather_tex.create_view(&Default::default());

        let repeat_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud noise repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let clamp_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud buffer clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let out_size = (1u32, 1u32);
        let (cloud_tex, cloud_view) = Self::make_cloud_target(device, out_size);

        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cloud uniform"),
            contents: bytemuck::bytes_of(&CloudUniformGpu {
                inv_view_proj: Mat4::IDENTITY,
                camera_pos_r: Vec4::ZERO,
                sun_dir: Vec4::new(0.0, 1.0, 0.0, 0.0),
                moon_dir: Vec4::new(0.0, 1.0, 0.0, 0.0),
                sun_cloud_color: Vec4::ZERO,
                moon_cloud_color: Vec4::ZERO,
                ambient_top: Vec4::ZERO,
                ambient_bottom: Vec4::ZERO,
                wind_time: Vec4::ZERO,
                params: Vec4::new(20.0, 3.0, 1.0, 1.0),
                params2: Vec4::ZERO,
                horizon_glow: Vec4::new(0.0, 0.0, 0.0, 4.0),
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let compute_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds cs bgl"),
            entries: &[storage_tex_write(0, wgpu::TextureViewDimension::D2), compute_tex3d(1), compute_tex3d(2), compute_tex2d(3), compute_samp(4), compute_uniform(5), compute_depth_tex(6)],
        });
        let compute_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("clouds cs layout"), bind_group_layouts: &[Some(&compute_layout)], immediate_size: 0 });
        let compute_module = shader::module(device, "clouds.wgsl", shader::KERNEL_CLOUDS_COMPUTE);
        let compute_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("clouds cs"),
            layout: Some(&compute_pl),
            module: &compute_module,
            entry_point: Some("cs_clouds"),
            compilation_options: Default::default(),
            cache: None,
        });

        let composite_private_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds composite private (group 3)"),
            entries: &[depth_tex(0, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2), crate::layouts::float_tex(1, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2), crate::layouts::filtering_sampler(2, wgpu::ShaderStages::FRAGMENT)],
        });
        let composite_module = shader::module(device, "clouds.wgsl", shader::KERNEL_CLOUDS_COMPOSITE);
        let composite_layout = layouts.pipeline_layout(device, "clouds composite layout", true, false, false, Some(&composite_private_layout));
        let fog_blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let targets = [color_target(HDR_FORMAT, Some(fog_blend))];
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("clouds composite"),
            layout: Some(&composite_layout),
            vertex: wgpu::VertexState { module: &composite_module, entry_point: Some("vs_clouds_composite"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&composite_module, "fs_clouds_composite", &targets)),
            multiview_mask: None,
            cache: None,
        });

        Self {
            render_size: (0, 0),
            quality: crate::settings::Level::Medium,
            out_size,
            cloud_gen: 0,
            cloud_tex,
            cloud_view,
            repeat_samp,
            clamp_samp,
            _shape_tex: shape_tex,
            _detail_tex: detail_tex,
            _weather_tex: weather_tex,
            shape_view,
            detail_view,
            weather_view,
            compute_layout,
            compute_bg: None,
            compute_pipeline,
            uniform_buf,
            composite_private_layout,
            composite_pipeline,
            composite_bg: None,
        }
    }

    fn make_cloud_target(device: &wgpu::Device, size: (u32, u32)) -> (wgpu::Texture, wgpu::TextureView) {
        let t = simple_2d_texture(device, "cloud buffer (low-res)", size, HDR_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING);
        let v = t.create_view(&Default::default());
        (t, v)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_compute_bg(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, out: &wgpu::TextureView, shape: &wgpu::TextureView, detail: &wgpu::TextureView, weather: &wgpu::TextureView, samp: &wgpu::Sampler, uniform: &wgpu::Buffer, depth: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds cs bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(out) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(shape) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(detail) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(weather) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(samp) },
                wgpu::BindGroupEntry { binding: 5, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(depth) },
            ],
        })
    }

    /// Cloud-buffer resolution for a render size and quality tier: Medium raymarches at 1/3 (crisp
    /// silhouettes with ~2.25x fewer pixels than half-res), High/Ultra at 1/2 render resolution.
    fn target_out_for(render_size: (u32, u32), quality: crate::settings::Level) -> (u32, u32) {
        let div = if quality == crate::settings::Level::High { 2 } else { 3 };
        ((render_size.0 / div).max(1), (render_size.1 / div).max(1))
    }

    /// Recompute the cloud-buffer size for `(render_size, quality)` and reallocate only when the dimensions
    /// actually change. Keeps all static noise views alive so no per-resize views are created.
    fn ensure_target(&mut self, device: &wgpu::Device, render_size: (u32, u32), quality: crate::settings::Level) {
        self.render_size = render_size;
        self.quality = quality;
        if quality == crate::settings::Level::Off || quality == crate::settings::Level::Low {
            return; // cirrus-only: no volumetric buffer needed at this tier
        }
        let out = Self::target_out_for(render_size, quality);
        if out != self.out_size {
            self.out_size = out;
            let (tex, view) = Self::make_cloud_target(device, out);
            self.cloud_tex = tex;
            self.cloud_view = view;
            self.cloud_gen = self.cloud_gen.wrapping_add(1);
            self.compute_bg = None;
            self.composite_bg = None;
        }
    }

    /// Called when render resolution changes (`renderer.rs::rebuild_targets`, additive glue line).
    pub fn resize(&mut self, device: &wgpu::Device, render_size: (u32, u32)) {
        if render_size == self.render_size {
            return;
        }
        self.ensure_target(device, render_size, self.quality);
    }

    /// Step 8 (after `sky`, before transparents).
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        let quality = ctx.settings.clouds_quality;
        if quality == crate::settings::Level::Off || quality == crate::settings::Level::Low {
            self.quality = quality;
            return; // cirrus-only at this tier (drawn in sky.wgsl); no volumetric raymarch
        }
        self.ensure_target(ctx.device, ctx.targets.render_size, quality);
        let (steps, light_steps) = match quality {
            crate::settings::Level::High | crate::settings::Level::Ultra => (28.0, 3.0),
            _ => (14.0, 2.0), // Medium: quarter-ish resolution + 14 primary / 2 light steps
        };

        let env = &ctx.frame.env;
        let alt_mid = (CLOUD_H0_M + CLOUD_H1_M) * 0.5;
        let sun_t = crate::atmosphere::body_transmittance(env.celestial_sun_dir, alt_mid);
        let sun_cloud_color = sun_t * env.sun_outer_illuminance;
        let moon_cloud_color = env.moon_illuminance * 2.2;
        let amb = crate::atmosphere::sky_irradiance_sh(env.celestial_sun_dir, alt_mid);
        let ambient_top = (amb.zenith * env.sun_outer_illuminance + moon_cloud_color * 0.3) * 0.5;
        let ambient_bottom = (amb.horizon * env.sun_outer_illuminance * 0.6 + env.ambient_fill) * 0.5;

        let r_km = 6360.0 + (ctx.frame.camera.pos.y.max(0.0)) / 1000.0;
        // Horizon glow is authored as a display-referred target (globals store color * intensity); convert it to
        // scene-linear radiance by dividing by the frame pre-exposure so the cloud composite lands on that target.
        let glow_intensity = if env.horizon_glow_intensity.is_finite() { env.horizon_glow_intensity.max(0.0) } else { 0.0 };
        let glow_color = if env.horizon_glow_color.is_finite() { env.horizon_glow_color.max(Vec3::ZERO) } else { Vec3::ZERO };
        let glow_phys = glow_color * glow_intensity / ctx.globals.exposure.x.max(1e-4);
        let glow_falloff = if env.horizon_glow_falloff.is_finite() { env.horizon_glow_falloff.clamp(0.25, 16.0) } else { 4.0 };
        let u = CloudUniformGpu {
            inv_view_proj: ctx.globals.inv_view_proj,
            camera_pos_r: ctx.frame.camera.pos.extend(r_km),
            sun_dir: env.celestial_sun_dir.normalize_or_zero().extend(0.0),
            moon_dir: env.moon_dir.normalize_or_zero().extend(0.0),
            sun_cloud_color: sun_cloud_color.extend(0.0),
            moon_cloud_color: moon_cloud_color.extend(0.0),
            ambient_top: ambient_top.extend(0.0),
            ambient_bottom: ambient_bottom.extend(0.0),
            wind_time: Vec4::new(env.wind.x, env.wind.y, ctx.frame.time, env.cloud_coverage),
            params: Vec4::new(steps, light_steps, self.out_size.0 as f32, self.out_size.1 as f32),
            params2: Vec4::new((1.0 - env.day).clamp(0.0, 1.0), ctx.globals.weather.x.max(ctx.globals.weather.y).clamp(0.0, 1.0), 0.0, 0.0),
            horizon_glow: glow_phys.extend(glow_falloff),
        };
        ctx.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&u));

        let t = ctx.targets;
        let depth_key = &t.depth.view as *const wgpu::TextureView as usize;
        let compute_stale = self.compute_bg.as_ref().map_or(true, |c| c.depth_key != depth_key || c.cloud_gen != self.cloud_gen);
        if compute_stale {
            let bg = Self::make_compute_bg(ctx.device, &self.compute_layout, &self.cloud_view, &self.shape_view, &self.detail_view, &self.weather_view, &self.repeat_samp, &self.uniform_buf, &t.depth.view);
            self.compute_bg = Some(ComputeCache { depth_key, cloud_gen: self.cloud_gen, bg });
        }
        {
            let bg = &self.compute_bg.as_ref().unwrap().bg;
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("clouds raymarch"), timestamp_writes: None });
            pass.set_pipeline(&self.compute_pipeline);
            pass.set_bind_group(0, bg, &[]);
            pass.dispatch_workgroups(self.out_size.0.div_ceil(8), self.out_size.1.div_ceil(8), 1);
        }

        let stale = self.composite_bg.as_ref().map_or(true, |c| c.depth_key != depth_key || c.cloud_gen != self.cloud_gen);
        if stale {
            let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds composite private"),
                layout: &self.composite_private_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t.depth.view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.cloud_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.clamp_samp) },
                ],
            });
            self.composite_bg = Some(CompositeCache { depth_key, cloud_gen: self.cloud_gen, bg });
        }
        let bg = &self.composite_bg.as_ref().unwrap().bg;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clouds composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &t.scene_color().view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(3, bg, &[]);
        pass.set_pipeline(&self.composite_pipeline);
        pass.draw(0..3, 0..1);
        ctx.counters.draw_calls += 1;
    }
}
