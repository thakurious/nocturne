//! 3D volumetric froxel fog. OWNER: lighting / atmosphere.
//!
//! Gated by `RenderSettings::volumetric_fog_quality`:
//!   Off    -> skipped (zero GPU work),
//!   Low    -> 96 x 54 x 32,
//!   Medium -> 128 x 72 x 48,
//!   High   -> 160 x 90 x 64,
//!   Ultra  -> 160 x 90 x 96.
//! Depth slices are exponential from 0.5 m to 110 m. Three GPU stages, timed together as
//! `pass_names::VOLUMETRIC_FOG`:
//!   1. `cs_froxel_inject` (compute): Halton-jittered world sample per froxel, animated wispy density,
//!      sun/moon in-scatter shadowed by the key-light cascades (HG g = 0.45), clustered local spot/point
//!      lights shadowed through the 16-tile local shadow atlas, subtle ambient scatter, and temporal
//!      reprojection against the previous frame volume (85% history / 15% current, reset on cuts).
//!   2. `cs_froxel_integrate` (compute): one thread per (x, y) column integrates front-to-back along Z
//!      with exact exponential slice thickness and Beer-Lambert transmittance into a 3D `Rgba16Float`
//!      volume holding pre-exposed in-scattered radiance (rgb) and transmittance (a).
//!   3. `fs_main` (fullscreen): trilinear lookup at `(uv, log_slice(view_depth))`; Src=One / Dst=SrcAlpha
//!      blending applies `scene = scene * T + in_scatter` before Hi-Z/SSR so wet puddles reflect the fog.
//!
//! Bind groups are cached by resource view identity and internal volume generation (zero per-frame
//! allocations in steady state).

use super::*;
use crate::shader;
use crate::settings::{DebugView, Level};
use crate::targets::HDR_FORMAT;
use glam::{Mat4, Vec4};

const VFOG_NEAR: f32 = 0.5;
const VFOG_FAR: f32 = 110.0;

/// Froxel grid dimensions per quality tier: (width, height, depth slices).
pub fn froxel_dims(quality: Level) -> Option<(u32, u32, u32)> {
    match quality {
        Level::Off => None,
        Level::Low => Some((96, 54, 32)),
        Level::Medium => Some((128, 72, 48)),
        Level::High => Some((160, 90, 64)),
        Level::Ultra => Some((160, 90, 96)),
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct VfogUniformGpu {
    prev_view_proj: Mat4,
    camera_pos: Vec4,
    camera_fwd: Vec4,
    camera_right: Vec4,
    camera_up: Vec4,
    sun_dir: Vec4,
    sun_illum: Vec4,
    sky_horizon: Vec4,
    sky_zenith: Vec4,
    ambient_fill: Vec4,
    wind_frame: Vec4,
    grid: Vec4,
    cfg: Vec4,
    weather: Vec4,
    fog_tuning: Vec4,
}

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
fn storage_read_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}
fn tex3d_entry(binding: u32, vis: wgpu::ShaderStages, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
        count: None,
    }
}
fn tex_depth_entry(binding: u32, vis: wgpu::ShaderStages, array: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: if array { wgpu::TextureViewDimension::D2Array } else { wgpu::TextureViewDimension::D2 },
            multisampled: false,
        },
        count: None,
    }
}
fn sampler_entry(binding: u32, vis: wgpu::ShaderStages, ty: wgpu::SamplerBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty: wgpu::BindingType::Sampler(ty), count: None }
}
fn storage_tex_write_3d(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension: wgpu::TextureViewDimension::D3,
        },
        count: None,
    }
}

fn make_volume(device: &wgpu::Device, label: &str, dims: (u32, u32, u32)) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: dims.0.max(1), height: dims.1.max(1), depth_or_array_layers: dims.2.max(1) },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D3),
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D3), ..Default::default() });
    (tex, view)
}

struct Cache {
    gen: u64,
    shadow_map_key: usize,
    atlas_key: usize,
    shadow_uniform_key: usize,
    light_buf_key: usize,
    cluster_buf_key: usize,
    inject_bg: [wgpu::BindGroup; 2],
    integrate_bg: [wgpu::BindGroup; 2],
    apply_bg: wgpu::BindGroup,
}

pub struct VolumetricFogPass {
    inject_layout: wgpu::BindGroupLayout,
    integrate_layout: wgpu::BindGroupLayout,
    apply_private_layout: wgpu::BindGroupLayout,
    inject_pipeline: wgpu::ComputePipeline,
    integrate_pipeline: wgpu::ComputePipeline,
    apply_pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    sampler: wgpu::Sampler,
    _raw_tex: [wgpu::Texture; 2],
    raw_views: [wgpu::TextureView; 2],
    _integrated_tex: wgpu::Texture,
    integrated_view: wgpu::TextureView,
    dims: (u32, u32, u32),
    gen: u64,
    latest: usize,
    history_valid: bool,
    last_frame: u32,
    cache: Option<Cache>,
}

impl VolumetricFogPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let inject_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volumetric fog inject (group 0)"),
            entries: &[
                uniform_entry(0, CS),
                storage_tex_write_3d(1, CS),
                tex3d_entry(2, CS, true),
                sampler_entry(3, CS, wgpu::SamplerBindingType::Filtering),
                tex_depth_entry(4, CS, true),
                tex_depth_entry(5, CS, false),
                sampler_entry(6, CS, wgpu::SamplerBindingType::Comparison),
                uniform_entry(7, CS),
                storage_read_entry(8, CS),
                storage_read_entry(9, CS),
            ],
        });
        let integrate_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volumetric fog integrate (group 0)"),
            entries: &[
                uniform_entry(0, CS),
                tex3d_entry(1, CS, false),
                storage_tex_write_3d(2, CS),
            ],
        });
        let apply_private_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volumetric fog apply private (group 3)"),
            entries: &[
                tex3d_entry(0, FS, true),
                sampler_entry(1, FS, wgpu::SamplerBindingType::Filtering),
            ],
        });

        let inject_module = shader::module(device, "volumetric_fog.wgsl", shader::KERNEL_VFOG_INJECT);
        let inject_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("volumetric fog inject layout"),
            bind_group_layouts: &[Some(&inject_layout)],
            immediate_size: 0,
        });
        let inject_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("volumetric fog inject"),
            layout: Some(&inject_pl),
            module: &inject_module,
            entry_point: Some("cs_froxel_inject"),
            compilation_options: Default::default(),
            cache: None,
        });

        let integrate_module = shader::module(device, "volumetric_fog.wgsl", shader::KERNEL_VFOG_INTEGRATE);
        let integrate_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("volumetric fog integrate layout"),
            bind_group_layouts: &[Some(&integrate_layout)],
            immediate_size: 0,
        });
        let integrate_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("volumetric fog integrate"),
            layout: Some(&integrate_pl),
            module: &integrate_module,
            entry_point: Some("cs_froxel_integrate"),
            compilation_options: Default::default(),
            cache: None,
        });

        let apply_module = shader::module(device, "volumetric_fog.wgsl", shader::KERNEL_VFOG_APPLY);
        let apply_pl = layouts.pipeline_layout(device, "volumetric fog apply layout", true, true, false, Some(&apply_private_layout));
        let blend = wgpu::BlendState {
            // Src.rgb * One + Dst.rgb * SrcAlpha => in_scatter + scene * transmittance.
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let targets = [color_target(HDR_FORMAT, Some(blend))];
        let apply_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("volumetric fog apply"),
            layout: Some(&apply_pl),
            vertex: wgpu::VertexState { module: &apply_module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&apply_module, "fs_main", &targets)),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("volumetric fog uniform"),
            size: std::mem::size_of::<VfogUniformGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("volumetric fog linear clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let dims = (1, 1, 1);
        let (raw0, raw0_view) = make_volume(device, "volumetric fog raw 0", dims);
        let (raw1, raw1_view) = make_volume(device, "volumetric fog raw 1", dims);
        let (integrated_tex, integrated_view) = make_volume(device, "volumetric fog integrated", dims);
        Self {
            inject_layout,
            integrate_layout,
            apply_private_layout,
            inject_pipeline,
            integrate_pipeline,
            apply_pipeline,
            uniform_buf,
            sampler,
            _raw_tex: [raw0, raw1],
            raw_views: [raw0_view, raw1_view],
            _integrated_tex: integrated_tex,
            integrated_view,
            dims,
            gen: 0,
            latest: 1,
            history_valid: false,
            last_frame: 0,
            cache: None,
        }
    }

    /// Camera cut / history reset: next frame starts from the current inject only.
    pub fn reset(&mut self) {
        self.history_valid = false;
    }

    fn ensure_dims(&mut self, device: &wgpu::Device, dims: (u32, u32, u32)) {
        if dims == self.dims && self.gen > 0 {
            return;
        }
        let (raw0, raw0_view) = make_volume(device, "volumetric fog raw 0", dims);
        let (raw1, raw1_view) = make_volume(device, "volumetric fog raw 1", dims);
        let (integrated_tex, integrated_view) = make_volume(device, "volumetric fog integrated", dims);
        self._raw_tex = [raw0, raw1];
        self.raw_views = [raw0_view, raw1_view];
        self._integrated_tex = integrated_tex;
        self.integrated_view = integrated_view;
        self.dims = dims;
        self.gen = self.gen.wrapping_add(1);
        self.latest = 1;
        self.history_valid = false;
        self.cache = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_cache(
        &mut self,
        ctx: &PassCtx,
        shadow_map: &wgpu::TextureView,
        local_atlas: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
        shadow_uniform: &wgpu::Buffer,
        light_buf: &wgpu::Buffer,
        cluster_buf: &wgpu::Buffer,
    ) -> bool {
        let shadow_map_key = shadow_map as *const wgpu::TextureView as usize;
        let atlas_key = local_atlas as *const wgpu::TextureView as usize;
        let shadow_uniform_key = shadow_uniform as *const wgpu::Buffer as usize;
        let light_buf_key = light_buf as *const wgpu::Buffer as usize;
        let cluster_buf_key = cluster_buf as *const wgpu::Buffer as usize;
        let stale = self.cache.as_ref().map_or(true, |c| {
            c.gen != self.gen
                || c.shadow_map_key != shadow_map_key
                || c.atlas_key != atlas_key
                || c.shadow_uniform_key != shadow_uniform_key
                || c.light_buf_key != light_buf_key
                || c.cluster_buf_key != cluster_buf_key
        });
        if !stale {
            return false;
        }
        let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        use wgpu::BindingResource as R;
        let mut inject_bg: [Option<wgpu::BindGroup>; 2] = std::array::from_fn(|_| None);
        let mut integrate_bg: [Option<wgpu::BindGroup>; 2] = std::array::from_fn(|_| None);
        for write in 0..2usize {
            let read = 1 - write;
            inject_bg[write] = Some(ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("volumetric fog inject bg"),
                layout: &self.inject_layout,
                entries: &[
                    e(0, self.uniform_buf.as_entire_binding()),
                    e(1, R::TextureView(&self.raw_views[write])),
                    e(2, R::TextureView(&self.raw_views[read])),
                    e(3, R::Sampler(&self.sampler)),
                    e(4, R::TextureView(shadow_map)),
                    e(5, R::TextureView(local_atlas)),
                    e(6, R::Sampler(shadow_sampler)),
                    e(7, shadow_uniform.as_entire_binding()),
                    e(8, light_buf.as_entire_binding()),
                    e(9, cluster_buf.as_entire_binding()),
                ],
            }));
            integrate_bg[write] = Some(ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("volumetric fog integrate bg"),
                layout: &self.integrate_layout,
                entries: &[
                    e(0, self.uniform_buf.as_entire_binding()),
                    e(1, R::TextureView(&self.raw_views[write])),
                    e(2, R::TextureView(&self.integrated_view)),
                ],
            }));
        }
        let apply_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("volumetric fog apply bg"),
            layout: &self.apply_private_layout,
            entries: &[
                e(0, R::TextureView(&self.integrated_view)),
                e(1, R::Sampler(&self.sampler)),
            ],
        });
        self.cache = Some(Cache {
            gen: self.gen,
            shadow_map_key,
            atlas_key,
            shadow_uniform_key,
            light_buf_key,
            cluster_buf_key,
            inject_bg: [inject_bg[0].take().unwrap(), inject_bg[1].take().unwrap()],
            integrate_bg: [integrate_bg[0].take().unwrap(), integrate_bg[1].take().unwrap()],
            apply_bg,
        });
        true
    }

    /// Record inject + integrate compute passes and the fullscreen apply composite into HDR scene colour.
    /// Runs right after clouds/shafts and before Hi-Z/SSR when `volumetric_fog_quality != Off`.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        ctx: &mut PassCtx,
        enc: &mut wgpu::CommandEncoder,
        shadow_map: &wgpu::TextureView,
        local_atlas: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
        shadow_uniform: &wgpu::Buffer,
        light_buf: &wgpu::Buffer,
        cluster_buf: &wgpu::Buffer,
    ) {
        if ctx.settings.debug_view != DebugView::Lit {
            return;
        }
        let Some(dims) = froxel_dims(ctx.settings.volumetric_fog_quality) else { return };
        self.ensure_dims(ctx.device, dims);
        let g = ctx.globals;
        let frame_idx = g.params[0];
        let history_ok = self.history_valid && frame_idx == self.last_frame.wrapping_add(1);
        let exposure = if g.exposure.x.is_finite() { g.exposure.x.max(0.0) } else { 1.0 };
        let rs = ctx.targets.render_size;
        let aspect = rs.0.max(1) as f32 / rs.1.max(1) as f32;
        let env = &ctx.frame.env;
        let u = VfogUniformGpu {
            prev_view_proj: g.prev_view_proj_nj,
            camera_pos: g.camera_pos,
            camera_fwd: g.camera_fwd,
            camera_right: ctx.frame.camera.right().extend(0.0),
            camera_up: ctx.frame.camera.up().extend(0.0),
            sun_dir: g.sun_dir,
            sun_illum: Vec4::new(g.sun_illum.x, g.sun_illum.y, g.sun_illum.z, g.exposure.w),
            sky_horizon: g.sky_horizon,
            sky_zenith: g.sky_zenith,
            ambient_fill: g.ambient_fill,
            wind_frame: Vec4::new(env.wind.x, env.wind.y, ctx.frame.time, frame_idx as f32),
            grid: Vec4::new(dims.0 as f32, dims.1 as f32, dims.2 as f32, aspect),
            cfg: Vec4::new(VFOG_NEAR, VFOG_FAR, exposure, if history_ok { 1.0 } else { 0.0 }),
            weather: Vec4::new(g.weather.x, g.weather.y, g.weather.z, g.weather2.y),
            fog_tuning: Vec4::new(
                if env.volumetric_ambient_scale.is_finite() { env.volumetric_ambient_scale.clamp(0.0, 4.0) } else { 1.0 },
                0.0,
                0.0,
                0.0,
            ),
        };
        ctx.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&u));
        self.rebuild_cache(ctx, shadow_map, local_atlas, shadow_sampler, shadow_uniform, light_buf, cluster_buf);

        let write_idx = 1 - self.latest;
        {
            let cache = self.cache.as_ref().expect("cache built above");
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("volumetric fog inject"), timestamp_writes: None });
            pass.set_pipeline(&self.inject_pipeline);
            pass.set_bind_group(0, &cache.inject_bg[write_idx], &[]);
            pass.dispatch_workgroups(dims.0.div_ceil(8), dims.1.div_ceil(8), dims.2);
        }
        {
            let cache = self.cache.as_ref().expect("cache built above");
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("volumetric fog integrate"), timestamp_writes: None });
            pass.set_pipeline(&self.integrate_pipeline);
            pass.set_bind_group(0, &cache.integrate_bg[write_idx], &[]);
            pass.dispatch_workgroups(dims.0.div_ceil(8), dims.1.div_ceil(8), 1);
        }
        {
            let cache = self.cache.as_ref().expect("cache built above");
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("volumetric fog apply"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.scene_color().view,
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
            pass.set_bind_group(3, &cache.apply_bg, &[]);
            pass.set_pipeline(&self.apply_pipeline);
            pass.draw(0..3, 0..1);
            ctx.counters.draw_calls += 1;
        }
        self.latest = write_idx;
        self.history_valid = true;
        self.last_frame = frame_idx;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn froxel_grids_match_quality_table() {
        assert_eq!(froxel_dims(Level::Off), None);
        assert_eq!(froxel_dims(Level::Low), Some((96, 54, 32)));
        assert_eq!(froxel_dims(Level::Medium), Some((128, 72, 48)));
        assert_eq!(froxel_dims(Level::High), Some((160, 90, 64)));
        assert_eq!(froxel_dims(Level::Ultra), Some((160, 90, 96)));
        assert!(VFOG_NEAR > 0.0 && VFOG_NEAR < VFOG_FAR);
    }
}
