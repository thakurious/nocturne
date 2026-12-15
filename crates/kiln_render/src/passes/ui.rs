//! UI overlay at OUTPUT resolution, drawn straight onto the final target after post. Immediate-mode draw list
//! (`UiDrawList`): vertices in output pixels, per-command scissor, Solid or FontAtlas texture.
//! OWNER: UI engineer. This file already renders the draw list; the UI engineer adds the font atlas upload
//! (`set_font_atlas`) and the builder API on the game side. Alpha blending is straight (non-premultiplied).

use super::*;
use crate::layouts::filtering_sampler;
use crate::shader;
use crate::types::{UiTexture, UiVertex};
use std::collections::HashMap;

pub struct UiPass {
    private_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    atlas: wgpu::TextureView,
    _tex: Vec<wgpu::Texture>,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    vcap: u64,
    icap: u64,
}

fn rgba_tex(device: &wgpu::Device, queue: &wgpu::Queue, w: u32, h: u32, data: &[u8]) -> wgpu::Texture {
    let t = simple_2d_texture(device, "ui texture", (w, h), wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
    queue.write_texture(
        t.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    t
}

/// 2x2 box filter, byte-space (the atlas holds a coverage/SDF value, not gamma-encoded colour, so a plain
/// average is correct — no sRGB conversion needed, unlike real albedo textures).
fn downsample_rgba(src: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(w - 1);
                    let sy = (y * 2 + dy).min(h - 1);
                    let idx = ((sy * w + sx) * 4) as usize;
                    for k in 0..4 {
                        acc[k] += src[idx + k] as u32;
                    }
                }
            }
            let o = ((y * nw + x) * 4) as usize;
            for k in 0..4 {
                out[o + k] = (acc[k] / 4) as u8;
            }
        }
    }
    (out, nw, nh)
}

/// Texture with a full mip chain (level 0 = `data`, halving to 1x1), so minified text (the font atlas drawn at a
/// fraction of its source resolution — most HUD sizes) does not alias thin strokes away: without mips, bilinear
/// point-sampling a high-res SDF atlas at a small screen size can lose a glyph's thinner strokes entirely (found
/// by rendering "F4" in the HUD at 12 px and seeing it read as "F1" — the atlas glyph itself was correct; the
/// '4' diagonal/crossbar just were not represented at the sampled mip = none). `textureSample` in ui.wgsl then
/// picks its LOD from the quad's screen-space derivatives automatically; no shader change needed.
fn rgba_tex_mipped(device: &wgpu::Device, queue: &wgpu::Queue, w: u32, h: u32, data: &[u8]) -> wgpu::Texture {
    let mut levels = vec![data.to_vec()];
    let (mut lw, mut lh) = (w, h);
    while lw > 1 || lh > 1 {
        let (d, nw, nh) = downsample_rgba(levels.last().unwrap(), lw, lh);
        levels.push(d);
        lw = nw;
        lh = nh;
    }
    let mip_count = levels.len() as u32;
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ui texture (mipped)"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: mip_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let (mut mw, mut mh) = (w, h);
    for (level, bytes) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(mw * 4), rows_per_image: Some(mh) },
            wgpu::Extent3d { width: mw, height: mh, depth_or_array_layers: 1 },
        );
        mw = (mw / 2).max(1);
        mh = (mh / 2).max(1);
    }
    t
}

impl UiPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let private_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui private (group 3)"),
            entries: &[crate::layouts::float_tex(0, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2), filtering_sampler(1, wgpu::ShaderStages::FRAGMENT)],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { label: Some("ui sampler"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::MipmapFilterMode::Linear, ..Default::default() });
        let white = rgba_tex(device, queue, 1, 1, &[255, 255, 255, 255]);
        let atlas = rgba_tex(device, queue, 1, 1, &[255, 255, 255, 255]);
        let wv = white.create_view(&Default::default());
        let av = atlas.create_view(&Default::default());
        let mk = |size: u64, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui geometry"), size, usage, mapped_at_creation: false });
        let (vcap, icap) = (4096u64, 8192u64);
        Self {
            private_layout,
            sampler,
            white: wv,
            atlas: av,
            _tex: vec![white, atlas],
            pipelines: HashMap::new(),
            vbuf: mk(vcap * 20, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST),
            ibuf: mk(icap * 4, wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST),
            vcap,
            icap,
        }
    }

    /// Install the glyph atlas from an 8-bit coverage image (white with alpha = coverage). Builds a full mip
    /// chain (see `rgba_tex_mipped`) so small HUD text does not alias thin strokes away.
    pub fn set_font_atlas(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, w: u32, h: u32, coverage: &[u8]) {
        let mut rgba = Vec::with_capacity(coverage.len() * 4);
        for &c in coverage {
            rgba.extend_from_slice(&[255, 255, 255, c]);
        }
        let t = rgba_tex_mipped(device, queue, w, h, &rgba);
        self.atlas = t.create_view(&Default::default());
        self._tex.push(t);
    }

    fn pipeline(&mut self, device: &wgpu::Device, layouts: &BindLayouts, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let private = &self.private_layout;
        self.pipelines
            .entry(format)
            .or_insert_with(|| {
                let defines = if format.remove_srgb_suffix() != format { shader::NO_DEFINES } else { shader::UI_SRGB_ENCODE };
                let module = shader::module(device, "ui.wgsl", defines);
                let layout = layouts.pipeline_layout(device, "ui layout", true, false, false, Some(private));
                let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4];
                let bufs = [Some(wgpu::VertexBufferLayout { array_stride: 20, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })];
                let blend = wgpu::BlendState::ALPHA_BLENDING;
                let targets = [color_target(format, Some(blend))];
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("ui"),
                    layout: Some(&layout),
                    vertex: mesh_vertex_state(&module, &bufs),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(fragment_state(&module, "fs_main", &targets)),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .clone()
    }

    /// Step 12.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, format: wgpu::TextureFormat) {
        let ui = ctx.frame.ui;
        if ui.is_empty() || ui.vertices.is_empty() {
            return;
        }
        debug_assert_eq!(std::mem::size_of::<UiVertex>(), 20);
        let (nv, ni) = (ui.vertices.len() as u64, ui.indices.len() as u64);
        let mk = |size: u64, usage| ctx.device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui geometry"), size, usage, mapped_at_creation: false });
        if nv > self.vcap {
            while self.vcap < nv {
                self.vcap *= 2;
            }
            self.vbuf = mk(self.vcap * 20, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST);
        }
        if ni > self.icap {
            while self.icap < ni {
                self.icap *= 2;
            }
            self.ibuf = mk(self.icap * 4, wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST);
        }
        let verts: Vec<u8> = ui.vertices.iter().flat_map(|v| {
            let mut b = [0u8; 20];
            b[0..4].copy_from_slice(&v.pos[0].to_le_bytes());
            b[4..8].copy_from_slice(&v.pos[1].to_le_bytes());
            b[8..12].copy_from_slice(&v.uv[0].to_le_bytes());
            b[12..16].copy_from_slice(&v.uv[1].to_le_bytes());
            b[16..20].copy_from_slice(&v.color);
            b
        }).collect();
        ctx.queue.write_buffer(&self.vbuf, 0, &verts);
        ctx.queue.write_buffer(&self.ibuf, 0, bytemuck::cast_slice(&ui.indices));
        let pipeline = self.pipeline(ctx.device, ctx.layouts, format);
        let mk_bg = |view: &wgpu::TextureView| {
            ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ui private"),
                layout: &self.private_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            })
        };
        let bg_solid = mk_bg(&self.white);
        let bg_font = mk_bg(&self.atlas);
        let (ow, oh) = ctx.targets.output_size;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..nv * 20));
        pass.set_index_buffer(self.ibuf.slice(..ni * 4), wgpu::IndexFormat::Uint32);
        for c in &ui.commands {
            let x = c.clip[0].min(ow);
            let y = c.clip[1].min(oh);
            let w = c.clip[2].min(ow - x);
            let h = c.clip[3].min(oh - y);
            if w == 0 || h == 0 || c.index_start as u64 + c.index_count as u64 > ni {
                continue;
            }
            pass.set_scissor_rect(x, y, w, h);
            pass.set_bind_group(3, if c.texture == UiTexture::Solid { &bg_solid } else { &bg_font }, &[]);
            pass.draw_indexed(c.index_start..c.index_start + c.index_count, 0, 0..1);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += (c.index_count / 3) as u64;
        }
    }
}
