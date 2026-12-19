//! Physically based sky (Hillaire 2020 / EGSR, desert-tuned): atmosphere LUTs + the visible sky / fog composite.
//! OWNER: atmosphere engineer. docs/references/atmosphere-clouds-desert.md section 3.1-3.2, 3.4.
//!
//! LUT pipeline (`update_luts`, frame step 6), entirely private (own compute bind groups, never the frozen
//! frame/lighting/material groups -- those have FRAGMENT-only visibility so a compute pipeline cannot bind them):
//!   transmittance (256x64) and multi-scattering (32x32) are built ONCE, lazily, on the first frame (the desert
//!   atmosphere coefficients are constants baked into `sky_luts.wgsl`, so they never need rebuilding at runtime).
//!   sky-view (192x108, one for the sun -> `lut_a`, one for the moon -> `lut_b`, skipped when the moon
//!   contributes nothing) and the aerial-perspective volume (32x32x32) rebuild every frame (camera/sun
//!   direction dependent, but cheap: no re-march of the expensive LUTs, matching the brief's whole point).
//! `lut_a`, `lut_b`, `aerial` are the only textures exposed through group 1 bindings 7/8/9 (renderer.rs).
//!
//! `record` (frame step 8) draws the visible sky where depth == 0 (sky-view LUTs + sun/moon disc + stars +
//! cirrus) and composites aerial perspective + a near-field dust/height-fog layer over opaque geometry.
use super::*;
use crate::layouts::depth_tex;
use crate::shader;
use crate::targets::HDR_FORMAT;
use glam::{Mat4, Vec4};
use wgpu::util::DeviceExt;

const TRANSMITTANCE_SIZE: (u32, u32) = (256, 64);
const MULTISCATTER_SIZE: (u32, u32) = (32, 32);
/// MUST match `SKYVIEW_W`/`SKYVIEW_H` in shaders/sky_model.wgsl and shaders/sky_luts.wgsl.
const SKYVIEW_SIZE: (u32, u32) = (192, 108);
const AERIAL_SIZE: u32 = 32;
const AERIAL_DMAX_KM: f32 = 32.0;
const CIRRUS_SIZE: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyViewUniformGpu {
    light_dir: Vec4, // xyz towards the body, w = camera r_km
    params: Vec4,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct AerialUniformGpu {
    inv_view_proj: Mat4,
    camera_pos_r: Vec4,
    light_dir_e: Vec4,
    params: Vec4, // x Dmax_km, y slice_count
}

fn storage_tex_write(binding: u32, format: wgpu::TextureFormat, dim: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format, view_dimension: dim },
        count: None,
    }
}
fn compute_tex(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}
fn compute_samp(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
}
fn compute_uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }
}

fn storage_rw_texture(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat) -> (wgpu::Texture, wgpu::TextureView) {
    let t = simple_2d_texture(device, label, size, format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING);
    let v = t.create_view(&Default::default());
    (t, v)
}

pub struct SkyPass {
    /// Array view of both sky-view LUTs: layer 0 = sun, layer 1 = moon (group 1 binding 7).
    pub sky_lut_view: wgpu::TextureView,
    _lut_layer_views: [wgpu::TextureView; 2],
    pub aerial: wgpu::TextureView,
    _keep: [wgpu::Texture; 2],

    // Kept alive for clarity even though the bind groups below hold their own references internally.
    _transmittance_view: wgpu::TextureView,
    _multiscatter_view: wgpu::TextureView,
    _keep_private: [wgpu::Texture; 2],
    _lut_samp: wgpu::Sampler,
    static_built: bool,

    transmittance_pipeline: wgpu::ComputePipeline,
    transmittance_bg: wgpu::BindGroup,
    multiscatter_pipeline: wgpu::ComputePipeline,
    multiscatter_bg: wgpu::BindGroup,

    skyview_pipeline: wgpu::ComputePipeline,
    skyview_sun_bg: wgpu::BindGroup,
    skyview_moon_bg: wgpu::BindGroup,
    skyview_sun_buf: wgpu::Buffer,
    skyview_moon_buf: wgpu::Buffer,
    /// Cached (direction bits, r_km bits) of the last baked sky-view LUT: the celestial LUT only depends
    /// on light direction and camera altitude, so static night scenes reuse it instead of recomputing.
    skyview_sun_key: Option<([u32; 3], u32)>,
    skyview_moon_key: Option<([u32; 3], u32)>,

    aerial_pipeline: wgpu::ComputePipeline,
    aerial_bg: wgpu::BindGroup,
    aerial_buf: wgpu::Buffer,

    private_layout: wgpu::BindGroupLayout,
    sky_pipeline: wgpu::RenderPipeline,
    fog_pipeline: wgpu::RenderPipeline,
    _cirrus_tex: wgpu::Texture,
    cirrus_view: wgpu::TextureView,
    repeat_samp: wgpu::Sampler,
}

impl SkyPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &BindLayouts) -> Self {
        let lut_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sky-view LUT array (sun, moon)"),
            size: wgpu::Extent3d { width: SKYVIEW_SIZE.0, height: SKYVIEW_SIZE.1, depth_or_array_layers: 2 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let sky_lut_view = lut_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let layer_view = |layer: u32| {
            lut_tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        let lut_a = layer_view(0);
        let lut_b = layer_view(1);
        let t3 = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("aerial perspective volume"),
            size: wgpu::Extent3d { width: AERIAL_SIZE, height: AERIAL_SIZE, depth_or_array_layers: AERIAL_SIZE },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let aerial = t3.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D3), ..Default::default() });

        let (transmittance_tex, transmittance_view) = storage_rw_texture(device, "transmittance LUT", TRANSMITTANCE_SIZE, wgpu::TextureFormat::Rgba16Float);
        let (multiscatter_tex, multiscatter_view) = storage_rw_texture(device, "multi-scatter LUT", MULTISCATTER_SIZE, wgpu::TextureFormat::Rgba16Float);
        let lut_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sky LUT clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // ---- transmittance compute
        let transmittance_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transmittance cs bgl"),
            entries: &[storage_tex_write(0, wgpu::TextureFormat::Rgba16Float, wgpu::TextureViewDimension::D2)],
        });
        let transmittance_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("transmittance cs bg"),
            layout: &transmittance_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&transmittance_view) }],
        });
        let transmittance_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("transmittance cs layout"), bind_group_layouts: &[Some(&transmittance_layout)], immediate_size: 0 });
        let transmittance_module = shader::module(device, "sky_luts.wgsl", shader::KERNEL_TRANSMITTANCE);
        let transmittance_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("transmittance cs"),
            layout: Some(&transmittance_pl),
            module: &transmittance_module,
            entry_point: Some("cs_transmittance"),
            compilation_options: Default::default(),
            cache: None,
        });

        // ---- multi-scatter compute
        let multiscatter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("multiscatter cs bgl"),
            entries: &[storage_tex_write(0, wgpu::TextureFormat::Rgba16Float, wgpu::TextureViewDimension::D2), compute_tex(1), compute_samp(2)],
        });
        let multiscatter_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("multiscatter cs bg"),
            layout: &multiscatter_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&multiscatter_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&transmittance_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&lut_samp) },
            ],
        });
        let multiscatter_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("multiscatter cs layout"), bind_group_layouts: &[Some(&multiscatter_layout)], immediate_size: 0 });
        let multiscatter_module = shader::module(device, "sky_luts.wgsl", shader::KERNEL_MULTISCATTER);
        let multiscatter_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("multiscatter cs"),
            layout: Some(&multiscatter_pl),
            module: &multiscatter_module,
            entry_point: Some("cs_multiscatter"),
            compilation_options: Default::default(),
            cache: None,
        });

        // ---- sky-view compute (one pipeline, two bind groups: sun -> lut_a, moon -> lut_b)
        let skyview_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skyview cs bgl"),
            entries: &[storage_tex_write(0, wgpu::TextureFormat::Rgba16Float, wgpu::TextureViewDimension::D2), compute_tex(1), compute_tex(2), compute_samp(3), compute_uniform(4)],
        });
        let mk_skyview_buf = |label: &str| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytemuck::bytes_of(&SkyViewUniformGpu { light_dir: Vec4::new(0.0, 1.0, 0.0, 6360.002), params: Vec4::ZERO }), usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST })
        };
        let skyview_sun_buf = mk_skyview_buf("sky-view sun uniform");
        let skyview_moon_buf = mk_skyview_buf("sky-view moon uniform");
        let mk_skyview_bg = |label: &str, out: &wgpu::TextureView, uni: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &skyview_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(out) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&transmittance_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&multiscatter_view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&lut_samp) },
                    wgpu::BindGroupEntry { binding: 4, resource: uni.as_entire_binding() },
                ],
            })
        };
        let skyview_sun_bg = mk_skyview_bg("sky-view sun bg", &lut_a, &skyview_sun_buf);
        let skyview_moon_bg = mk_skyview_bg("sky-view moon bg", &lut_b, &skyview_moon_buf);
        let skyview_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("skyview cs layout"), bind_group_layouts: &[Some(&skyview_layout)], immediate_size: 0 });
        let skyview_module = shader::module(device, "sky_luts.wgsl", shader::KERNEL_SKYVIEW);
        let skyview_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("skyview cs"),
            layout: Some(&skyview_pl),
            module: &skyview_module,
            entry_point: Some("cs_skyview"),
            compilation_options: Default::default(),
            cache: None,
        });

        // ---- aerial perspective compute
        let aerial_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aerial cs bgl"),
            entries: &[storage_tex_write(0, wgpu::TextureFormat::Rgba16Float, wgpu::TextureViewDimension::D3), compute_tex(1), compute_tex(2), compute_samp(3), compute_uniform(4)],
        });
        let aerial_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aerial uniform"),
            contents: bytemuck::bytes_of(&AerialUniformGpu { inv_view_proj: Mat4::IDENTITY, camera_pos_r: Vec4::ZERO, light_dir_e: Vec4::new(0.0, 1.0, 0.0, 0.0), params: Vec4::new(AERIAL_DMAX_KM, AERIAL_SIZE as f32, 0.0, 0.0) }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let aerial_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aerial cs bg"),
            layout: &aerial_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&aerial) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&transmittance_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&multiscatter_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&lut_samp) },
                wgpu::BindGroupEntry { binding: 4, resource: aerial_buf.as_entire_binding() },
            ],
        });
        let aerial_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("aerial cs layout"), bind_group_layouts: &[Some(&aerial_layout)], immediate_size: 0 });
        let aerial_module = shader::module(device, "sky_luts.wgsl", shader::KERNEL_AERIAL);
        let aerial_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("aerial cs"),
            layout: Some(&aerial_pl),
            module: &aerial_module,
            entry_point: Some("cs_aerial"),
            compilation_options: Default::default(),
            cache: None,
        });

        // ---- fragment composite (sky + fog), private group 3: depth, cirrus noise + its own repeat sampler
        // Full mip chain (wrap-aware box filter): the cirrus shell is kilometres away, so one screen pixel covers
        // several texels of it; sampling mip 0 there aliased into rows of dots in the night sky.
        let mut cirrus_data = crate::atmo_noise::build_cirrus_rgba8(CIRRUS_SIZE, 0xC12255u64);
        let cirrus_mips = CIRRUS_SIZE.trailing_zeros() + 1;
        {
            let mut prev = cirrus_data.clone();
            let mut size = CIRRUS_SIZE as usize;
            while size > 1 {
                let half = size / 2;
                let mut next = vec![0u8; half * half * 4];
                for y in 0..half {
                    for x in 0..half {
                        for c in 0..4 {
                            let at = |xx: usize, yy: usize| prev[((yy % size) * size + (xx % size)) * 4 + c] as u32;
                            next[(y * half + x) * 4 + c] = ((at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1) + 2) / 4) as u8;
                        }
                    }
                }
                cirrus_data.extend_from_slice(&next);
                prev = next;
                size = half;
            }
        }
        let cirrus_desc = wgpu::TextureDescriptor {
            label: Some("cirrus noise"),
            size: wgpu::Extent3d { width: CIRRUS_SIZE, height: CIRRUS_SIZE, depth_or_array_layers: 1 },
            mip_level_count: cirrus_mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let cirrus_tex = device.create_texture_with_data(queue, &cirrus_desc, wgpu::util::TextureDataOrder::LayerMajor, &cirrus_data);
        let cirrus_view = cirrus_tex.create_view(&Default::default());
        let repeat_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cirrus repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let private_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky private (group 3)"),
            entries: &[depth_tex(0, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2), crate::layouts::float_tex(1, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2), crate::layouts::filtering_sampler(2, wgpu::ShaderStages::FRAGMENT)],
        });
        let module = shader::module(device, "sky.wgsl", shader::NO_DEFINES);
        let layout = layouts.pipeline_layout(device, "sky layout", true, true, false, Some(&private_layout));
        let mk = |label: &str, entry: &str, blend: Option<wgpu::BlendState>| {
            let targets = [color_target(HDR_FORMAT, blend)];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(fragment_state(&module, entry, &targets)),
                multiview_mask: None,
                cache: None,
            })
        };
        let fog_blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let sky_pipeline = mk("sky", "fs_sky", None);
        let fog_pipeline = mk("fog", "fs_fog", Some(fog_blend));

        Self {
            sky_lut_view,
            _lut_layer_views: [lut_a, lut_b],
            aerial,
            _keep: [lut_tex, t3],
            _transmittance_view: transmittance_view,
            _multiscatter_view: multiscatter_view,
            _keep_private: [transmittance_tex, multiscatter_tex],
            _lut_samp: lut_samp,
            static_built: false,
            transmittance_pipeline,
            transmittance_bg,
            multiscatter_pipeline,
            multiscatter_bg,
            skyview_pipeline,
            skyview_sun_bg,
            skyview_moon_bg,
            skyview_sun_buf,
            skyview_moon_buf,
            skyview_sun_key: None,
            skyview_moon_key: None,
            aerial_pipeline,
            aerial_bg,
            aerial_buf,
            private_layout,
            sky_pipeline,
            fog_pipeline,
            _cirrus_tex: cirrus_tex,
            cirrus_view,
            repeat_samp,
        }
    }

    /// Step 6: atmosphere LUT upkeep.
    pub fn update_luts(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        if !self.static_built {
            self.static_built = true;
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("transmittance LUT (once)"), timestamp_writes: None });
                pass.set_pipeline(&self.transmittance_pipeline);
                pass.set_bind_group(0, &self.transmittance_bg, &[]);
                pass.dispatch_workgroups(TRANSMITTANCE_SIZE.0.div_ceil(8), TRANSMITTANCE_SIZE.1.div_ceil(8), 1);
            }
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("multi-scatter LUT (once)"), timestamp_writes: None });
                pass.set_pipeline(&self.multiscatter_pipeline);
                pass.set_bind_group(0, &self.multiscatter_bg, &[]);
                pass.dispatch_workgroups(MULTISCATTER_SIZE.0, MULTISCATTER_SIZE.1, 1);
            }
        }

        let env = &ctx.frame.env;
        let r_km = 6360.0 + (ctx.frame.camera.pos.y.max(0.0)) / 1000.0;

        let r_bits = r_km.to_bits();
        let sun_dir = env.celestial_sun_dir.normalize_or_zero();
        let sun_key = ([sun_dir.x.to_bits(), sun_dir.y.to_bits(), sun_dir.z.to_bits()], r_bits);
        if self.skyview_sun_key != Some(sun_key) {
            let sun_u = SkyViewUniformGpu { light_dir: sun_dir.extend(r_km), params: Vec4::ZERO };
            ctx.queue.write_buffer(&self.skyview_sun_buf, 0, bytemuck::bytes_of(&sun_u));
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky-view (sun)"), timestamp_writes: None });
            pass.set_pipeline(&self.skyview_pipeline);
            pass.set_bind_group(0, &self.skyview_sun_bg, &[]);
            pass.dispatch_workgroups(SKYVIEW_SIZE.0.div_ceil(8), SKYVIEW_SIZE.1.div_ceil(8), 1);
            self.skyview_sun_key = Some(sun_key);
        }

        let moon_bright = env.moon_illuminance.max_element();
        if moon_bright > 1e-6 {
            let moon_dir = env.moon_dir.normalize_or_zero();
            let moon_key = ([moon_dir.x.to_bits(), moon_dir.y.to_bits(), moon_dir.z.to_bits()], r_bits);
            if self.skyview_moon_key != Some(moon_key) {
                let moon_u = SkyViewUniformGpu { light_dir: moon_dir.extend(r_km), params: Vec4::ZERO };
                ctx.queue.write_buffer(&self.skyview_moon_buf, 0, bytemuck::bytes_of(&moon_u));
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky-view (moon)"), timestamp_writes: None });
                pass.set_pipeline(&self.skyview_pipeline);
                pass.set_bind_group(0, &self.skyview_moon_bg, &[]);
                pass.dispatch_workgroups(SKYVIEW_SIZE.0.div_ceil(8), SKYVIEW_SIZE.1.div_ceil(8), 1);
                self.skyview_moon_key = Some(moon_key);
            }
        }

        let aerial_u = AerialUniformGpu {
            inv_view_proj: ctx.globals.inv_view_proj,
            camera_pos_r: ctx.frame.camera.pos.extend(r_km),
            light_dir_e: env.celestial_sun_dir.normalize_or_zero().extend(env.sun_outer_illuminance),
            params: Vec4::new(AERIAL_DMAX_KM, AERIAL_SIZE as f32, 0.0, 0.0),
        };
        ctx.queue.write_buffer(&self.aerial_buf, 0, bytemuck::bytes_of(&aerial_u));
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("aerial perspective"), timestamp_writes: None });
            pass.set_pipeline(&self.aerial_pipeline);
            pass.set_bind_group(0, &self.aerial_bg, &[]);
            pass.dispatch_workgroups(AERIAL_SIZE.div_ceil(8), AERIAL_SIZE.div_ceil(8), 1);
        }
    }

    /// Step 8: sky where depth == 0, fog over geometry.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        let t = ctx.targets;
        let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky private"),
            layout: &self.private_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t.depth.view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.cirrus_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.repeat_samp) },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sky+fog"),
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
        pass.set_bind_group(3, &bg, &[]);
        pass.set_pipeline(&self.sky_pipeline);
        pass.draw(0..3, 0..1);
        ctx.counters.draw_calls += 1;
        if ctx.settings.fog_quality != crate::settings::Level::Off {
            pass.set_pipeline(&self.fog_pipeline);
            pass.draw(0..3, 0..1);
            ctx.counters.draw_calls += 1;
        }
    }
}
