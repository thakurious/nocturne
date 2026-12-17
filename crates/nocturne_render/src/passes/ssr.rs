//! W8-4A: real-time screen-space reflections for wet puddles, wet asphalt, wet flagstones and glossy surfaces.
//! Half-resolution compute raymarch + full-resolution smooth additive composite.
//!
//! Flow (renderer.rs, immediately before TAA so reflections are temporally resolved):
//!   1. `copy_texture_to_texture` scene_color (`targets.hdr[0]`) -> `targets.ssr_src`.
//!   2. `shaders/ssr.wgsl` raymarch kernel reads `ssr_src`, reverse-Z `depth`, and the forward MRT
//!      `ssr_normal_rough` (world normal + final post-wetness roughness); early-outs on sky or roughness > 0.48,
//!      marches 28 jittered linear steps + 4 binary refinement steps along reflect(-V, N), writes premultiplied
//!      clamped reflection radiance at half resolution.
//!   3. Composite kernel upsamples and adds the reflection into `scene_color` (LoadOp::Load, additive blend).

use super::*;
use crate::settings::{DebugView, Level};
use crate::shader;
use crate::targets::HDR_FORMAT;
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SsrUniformGpu {
    inv_view_proj: Mat4,
    view_proj: Mat4,
    camera_pos: [f32; 4],
    render_size: [f32; 4],
    ssr_size: [f32; 4],
    cfg: [f32; 4],
}

/// Maximum reflection march distance in metres (matches the 28 linear step span in the shader).
const SSR_MAX_DIST_M: f32 = 28.0;
/// Firefly clamp on reflected pre-exposed HDR radiance.
const SSR_HDR_CLAMP: f32 = 4.5;
const SSR_STRENGTH: f32 = 1.0;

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
fn filterable_tex(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}
fn depth_tex(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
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

pub struct SsrPass {
    compute_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    compute_pipeline: wgpu::ComputePipeline,
    composite_pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    sampler: wgpu::Sampler,
    out_size: (u32, u32),
    _out_tex: wgpu::Texture,
    out_view: wgpu::TextureView,
}

impl SsrPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let compute_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssr raymarch (group 0)"),
            entries: &[
                uniform_entry(0, CS),
                filterable_tex(1, CS), // ssr_src (Rgba16Float scene copy)
                depth_tex(2, CS),      // reverse-Z scene depth
                filterable_tex(3, CS), // forward normal + roughness MRT
                filtering_sampler(4, CS),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: CS,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba16Float, view_dimension: wgpu::TextureViewDimension::D2 },
                    count: None,
                },
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssr composite (group 0)"),
            entries: &[uniform_entry(0, FS), filterable_tex(1, FS), filtering_sampler(2, FS)],
        });

        let raymarch_module = shader::module(device, "ssr.wgsl", shader::KERNEL_SSR_RAYMARCH);
        let compute_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("ssr raymarch layout"), bind_group_layouts: &[Some(&compute_layout)], immediate_size: 0 });
        let compute_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("ssr raymarch"),
            layout: Some(&compute_pl),
            module: &raymarch_module,
            entry_point: Some("cs_ssr"),
            compilation_options: Default::default(),
            cache: None,
        });

        let composite_module = shader::module(device, "ssr.wgsl", shader::KERNEL_SSR_COMPOSITE);
        let composite_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("ssr composite layout"), bind_group_layouts: &[Some(&composite_layout)], immediate_size: 0 });
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let targets = [color_target(HDR_FORMAT, Some(blend))];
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
        let out_size = (1u32, 1u32);
        let (out_tex, out_view) = Self::make_target(device, out_size);
        Self { compute_layout, composite_layout, compute_pipeline, composite_pipeline, params, sampler, out_size, _out_tex: out_tex, out_view }
    }

    fn make_target(device: &wgpu::Device, size: (u32, u32)) -> (wgpu::Texture, wgpu::TextureView) {
        let t = simple_2d_texture(device, "ssr half-res reflections", size, HDR_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING);
        let v = t.create_view(&Default::default());
        (t, v)
    }

    fn ensure_size(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if size == self.out_size {
            return;
        }
        self.out_size = size;
        let (tex, view) = Self::make_target(device, size);
        self._out_tex = tex;
        self.out_view = view;
    }

    /// Run the full SSR pipeline: copy scene colour, half-res raymarch compute, fullscreen additive composite.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        if ctx.settings.ssr_quality == Level::Off || ctx.settings.debug_view != DebugView::Lit {
            return;
        }
        let rs = ctx.targets.render_size;
        let half = (((rs.0 + 1) / 2).max(1), ((rs.1 + 1) / 2).max(1));
        self.ensure_size(ctx.device, half);

        let extent = wgpu::Extent3d { width: rs.0, height: rs.1, depth_or_array_layers: 1 };
        enc.copy_texture_to_texture(ctx.targets.hdr[0].texture.as_image_copy(), ctx.targets.ssr_src.texture.as_image_copy(), extent);

        let g = ctx.globals;
        let params = SsrUniformGpu {
            inv_view_proj: g.inv_view_proj,
            view_proj: g.view_proj,
            camera_pos: [g.camera_pos.x, g.camera_pos.y, g.camera_pos.z, 0.0],
            render_size: [rs.0 as f32, rs.1 as f32, 1.0 / rs.0.max(1) as f32, 1.0 / rs.1.max(1) as f32],
            ssr_size: [half.0 as f32, half.1 as f32, 1.0 / half.0 as f32, 1.0 / half.1 as f32],
            cfg: [g.params[0] as f32, SSR_MAX_DIST_M, SSR_HDR_CLAMP, SSR_STRENGTH],
        };
        ctx.queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));

        let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        use wgpu::BindingResource as R;
        let compute_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssr raymarch bg"),
            layout: &self.compute_layout,
            entries: &[
                e(0, self.params.as_entire_binding()),
                e(1, R::TextureView(&ctx.targets.ssr_src.view)),
                e(2, R::TextureView(&ctx.targets.depth.view)),
                e(3, R::TextureView(&ctx.targets.ssr_normal_rough.view)),
                e(4, R::Sampler(&self.sampler)),
                e(5, R::TextureView(&self.out_view)),
            ],
        });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ssr raymarch"), timestamp_writes: None });
            pass.set_pipeline(&self.compute_pipeline);
            pass.set_bind_group(0, &compute_bg, &[]);
            pass.dispatch_workgroups((half.0 + 7) / 8, (half.1 + 7) / 8, 1);
        }

        let composite_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssr composite bg"),
            layout: &self.composite_layout,
            entries: &[e(0, self.params.as_entire_binding()), e(1, R::TextureView(&self.out_view)), e(2, R::Sampler(&self.sampler))],
        });
        {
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
            pass.set_bind_group(0, &composite_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        ctx.counters.draw_calls += 1;
    }
}
