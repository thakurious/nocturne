//! Decals: bullet holes, scorch marks, plasma burns, projected onto the opaque scene by depth reconstruction +
//! normal rejection (see `shaders/decals.wgsl` for the mechanism and why it needs no hardware depth test).
//! OWNER: particles/FX engineer. Drawn first in the transparent stage (before particle sprites), after TAA.

use super::*;
use crate::shader;
use crate::targets::HDR_FORMAT;
use crate::types::Decal;
use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalGpu {
    transform: [[f32; 4]; 4],
    inv_transform: [[f32; 4]; 4],
    color: [f32; 4],
    kind_fade_seed_surf: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FxParams {
    target_size: [f32; 4],
    depth_scale: [f32; 4],
}

pub struct DecalsPass {
    noise_tex: wgpu::Texture,
    noise_view: wgpu::TextureView,
    noise_sampler: wgpu::Sampler,
    noise_uploaded: bool,
    private_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    fx_params: wgpu::Buffer,
    decal_buf: wgpu::Buffer,
    decal_cap: u64,
    upload: Vec<DecalGpu>,
}

fn storage_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None }, count: None }
}
fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }
}

impl DecalsPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let private_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("decals private (group 3)"),
            entries: &[
                crate::layouts::float_tex(0, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2),
                uniform_entry(1, wgpu::ShaderStages::FRAGMENT),
                storage_entry(2, wgpu::ShaderStages::VERTEX_FRAGMENT),
                crate::layouts::float_tex(3, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2),
                wgpu::BindGroupLayoutEntry { binding: 4, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let module = shader::module(device, "decals.wgsl", shader::NO_DEFINES);
        let pl = layouts.pipeline_layout(device, "decals layout", true, true, false, Some(&private_layout));
        // Multiplicative, not straight alpha: `color = Dst*src.rgb + Dst*(1-src.a)` (see decals.wgsl's fs_main
        // doc comment) so a decal modulates the scene colour already there instead of blending a flat grey/white
        // value over it — the latter stayed bright even over an unlit, near-black night surface.
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Dst, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let targets = [color_target(HDR_FORMAT, Some(blend))];
        let vertex = wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("decals"),
            layout: Some(&pl),
            vertex,
            // Back faces only (cull the front ones): every pixel of the projector's silhouette is shaded once, not twice.
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: Some(wgpu::Face::Front), ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&module, "fs_main", &targets)),
            multiview_mask: None,
            cache: None,
        });
        let fx_params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("decals fx params"), size: std::mem::size_of::<FxParams>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let decal_cap = 512u64;
        let decal_buf = Self::make_buf(device, decal_cap);
        let noise_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("decal noise"),
            size: wgpu::Extent3d { width: NOISE_N, height: NOISE_N, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let noise_view = noise_tex.create_view(&Default::default());
        let noise_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("decal noise sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { noise_tex, noise_view, noise_sampler, noise_uploaded: false, private_layout, pipeline, fx_params, decal_buf, decal_cap, upload: Vec::new() }
    }

    fn make_buf(device: &wgpu::Device, n: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("decal instances"), size: n * std::mem::size_of::<DecalGpu>() as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }

    fn to_gpu(d: &Decal) -> DecalGpu {
        let inv = d.transform.inverse();
        DecalGpu {
            transform: d.transform.to_cols_array_2d(),
            inv_transform: inv.to_cols_array_2d(),
            color: d.color,
            kind_fade_seed_surf: [d.kind as u8 as f32, d.fade.clamp(0.0, 1.0), (d.seed & 0xFFFF) as f32, d.surface as u8 as f32],
        }
    }

    /// Step 9 (before sprites). `target`/`target_size` is the post-TAA buffer particles.rs also draws into.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, target_size: (u32, u32)) {
        if ctx.frame.decals.is_empty() {
            return;
        }
        let render_size = ctx.targets.render_size;
        let fx = FxParams {
            target_size: [target_size.0 as f32, target_size.1 as f32, 1.0 / target_size.0.max(1) as f32, 1.0 / target_size.1.max(1) as f32],
            depth_scale: [render_size.0 as f32 / target_size.0.max(1) as f32, render_size.1 as f32 / target_size.1.max(1) as f32, 0.0, 0.0],
        };
        ctx.queue.write_buffer(&self.fx_params, 0, bytemuck::bytes_of(&fx));

        if !self.noise_uploaded {
            ctx.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &self.noise_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &build_decal_noise(),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(NOISE_N * 4), rows_per_image: Some(NOISE_N) },
                wgpu::Extent3d { width: NOISE_N, height: NOISE_N, depth_or_array_layers: 1 },
            );
            self.noise_uploaded = true;
        }
        self.upload.clear();
        self.upload.extend(ctx.frame.decals.iter().map(Self::to_gpu));
        let need = self.upload.len() as u64;
        if need > self.decal_cap {
            while self.decal_cap < need {
                self.decal_cap *= 2;
            }
            self.decal_buf = Self::make_buf(ctx.device, self.decal_cap);
        }
        ctx.queue.write_buffer(&self.decal_buf, 0, bytemuck::cast_slice(&self.upload));

        let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("decals private"),
            layout: &self.private_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&ctx.targets.normal_rough.view) },
                wgpu::BindGroupEntry { binding: 1, resource: self.fx_params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.decal_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.noise_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.noise_sampler) },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("decals"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(1, ctx.lighting_bg, &[]);
        pass.set_bind_group(3, &bg, &[]);
        pass.draw(0..36, 0..need as u32);
        ctx.counters.draw_calls += 1;
        ctx.counters.triangles += need * 12;
    }
}

const NOISE_N: u32 = 256;

/// 256x256 RGBA8 tileable value-noise texture for the decal patterns (the sin-hash noise it replaces cost about 5 ms for
/// forty overlapping scorch marks). G = value noise with 32 cells per tile (so `dc_noise(p)` = G at `p / 32`), R = a second
/// decorrelated field, B / A = two further seeds. Smoothstep-interpolated lattice, wrapping.
fn build_decal_noise() -> Vec<u8> {
    let n = NOISE_N as usize;
    let cells = 32usize;
    let lattice = |seed: u32| -> Vec<f32> {
        let mut v = vec![0f32; cells * cells];
        let mut s = seed.wrapping_mul(0x9e37_79b9) | 1;
        for x in v.iter_mut() {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            *x = (s >> 8) as f32 / 16_777_216.0;
        }
        v
    };
    let chans = [lattice(11), lattice(23), lattice(37), lattice(51)];
    let sample = |lat: &Vec<f32>, x: f32, y: f32| -> f32 {
        let (fx, fy) = (x.floor(), y.floor());
        let (tx, ty) = (x - fx, y - fy);
        let (u, v) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
        let at = |i: i32, j: i32| lat[(j.rem_euclid(cells as i32) as usize) * cells + i.rem_euclid(cells as i32) as usize];
        let (ix, iy) = (fx as i32, fy as i32);
        let a = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * u;
        let b = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * u;
        a + (b - a) * v
    };
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (px, py) = (x as f32 * cells as f32 / n as f32, y as f32 * cells as f32 / n as f32);
            for (c, lat) in chans.iter().enumerate() {
                out[(y * n + x) * 4 + c] = (sample(lat, px, py) * 255.0 + 0.5) as u8;
            }
        }
    }
    out
}
