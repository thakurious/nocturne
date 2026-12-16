//! Temporal anti-aliasing and temporal upscaling ("TAAU-lite"), one compute resolve (shaders/taa.wgsl).
//!
//! - `jitter`: Halton(2,3) sub-pixel offsets in NDC (sequence length 8 at native scale, ceil(8 / s^2) capped at 32 when the temporal
//!   upscaler accumulates at output resolution). Drives `Globals::jitter`; the unjittered matrices stay clean for velocity.
//! - `record`: resolves `targets.hdr[0]` (+ depth + velocity + history) into this pass's own ping-pong history textures, `Rgba16Float`,
//!   rgb = pre-exposed radiance, a = accumulated sample count. The history/output size is the DISPLAY size for `Upscaler::Temporal`
//!   (history independent of render scale, so dynamic resolution needs no reset) and the RENDER size for `Upscaler::Spatial`.
//!   `output_view()` is what post reads afterwards (the renderer passes it on); `record` returns true when it ran.
//! - History validity: a gap in frame indices (TAA was off), a size change or `reset()` (camera cut) restarts accumulation with alpha = 1.
//! - Pre-exposure: history is rescaled by `exposure.x / exposure.y` inside the shader (WAVE2.md section 4).
//! Guides: temporal-aa-upscaling--playdeadgames-temporal (variance clip, velocity dilation, luma weighting), docs/references/temporal-post-performance.md 3.1/3.2.

use super::*;
use crate::settings::{RenderSettings, Upscaler};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec2};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    sky_reproj: [f32; 16],
    render_size: [f32; 4],
    out_size: [f32; 4],
    jitter: [f32; 4],
    proj: [f32; 4],
    cfg0: [f32; 4],
    cfg1: [f32; 4],
    flags: [u32; 4],
    wk: [f32; 12],
}

struct History {
    size: (u32, u32),
    _tex: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
}

/// Tunables (shipped defaults; `NOCTURNE_TAA_*` environment variables override them for tuning sessions).
#[derive(Clone, Copy, Debug)]
pub struct TaaTuning {
    pub alpha_min: f32,
    pub gamma: f32,
    pub n_cap: f32,
    pub vm_alpha_min: f32,
    pub vm_gamma: f32,
    pub kernel: f32,
    pub motion_px: f32,
}

impl TaaTuning {
    pub fn load() -> Self {
        let e = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
        Self {
            alpha_min: e("NOCTURNE_TAA_ALPHA", 0.06),
            gamma: e("NOCTURNE_TAA_GAMMA", 1.0),
            n_cap: e("NOCTURNE_TAA_NCAP", 24.0),
            vm_alpha_min: e("NOCTURNE_TAA_VM_ALPHA", 0.15),
            vm_gamma: e("NOCTURNE_TAA_VM_GAMMA", 0.75),
            kernel: e("NOCTURNE_TAA_KERNEL", 1.0),
            motion_px: e("NOCTURNE_TAA_MOTION_PX", 12.0),
        }
    }
}

pub struct TaaPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    hist: Option<History>,
    /// Index of the texture holding the latest resolved frame.
    latest: usize,
    valid: bool,
    last_frame: u32,
    /// Display size seen by the last `record` (feeds the jitter sequence length of the next frame).
    out_hint: (u32, u32),
    ran: bool,
    pub tuning: TaaTuning,
}

fn halton(mut i: u32, base: u32) -> f32 {
    let mut f = 1.0;
    let mut r = 0.0;
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

/// Length of the jitter sequence for a given render/display ratio (per axis).
pub fn jitter_len(render_over_output: f32, upscaling: bool) -> u32 {
    if !upscaling || render_over_output >= 0.999 {
        8
    } else {
        ((8.0 / (render_over_output * render_over_output)).ceil() as u32).clamp(8, 32)
    }
}

/// Jitter offset in IMAGE pixels (x right, y down) in [-0.5, 0.5) for frame `index`.
pub fn jitter_pixels(index: u32, len: u32) -> Vec2 {
    let i = index % len.max(1) + 1;
    Vec2::new(halton(i, 2) - 0.5, halton(i, 3) - 0.5)
}

const C: wgpu::ShaderStages = wgpu::ShaderStages::COMPUTE;

fn tex_entry(binding: u32, filterable: bool, depth: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: C,
        ty: wgpu::BindingType::Texture {
            sample_type: if depth { wgpu::TextureSampleType::Depth } else { wgpu::TextureSampleType::Float { filterable } },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

impl TaaPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("taa"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: C, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                tex_entry(1, false, false),
                tex_entry(2, false, true),
                tex_entry(3, false, false),
                tex_entry(4, true, false),
                wgpu::BindGroupLayoutEntry { binding: 5, visibility: C, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: C,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba16Float, view_dimension: wgpu::TextureViewDimension::D2 },
                    count: None,
                },
            ],
        });
        let module = crate::shader::module(device, "taa.wgsl", crate::shader::NO_DEFINES);
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("taa"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("taa resolve"), layout: Some(&pl), module: &module, entry_point: Some("taa_resolve"), compilation_options: Default::default(), cache: None });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("taa history"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("taa params"), size: std::mem::size_of::<Params>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Self { layout, pipeline, sampler, params, hist: None, latest: 0, valid: false, last_frame: 0, out_hint: (0, 0), ran: false, tuning: TaaTuning::load() }
    }

    /// NDC-space jitter for this frame. Called once per frame before globals are built.
    pub fn jitter(&self, frame_index: u32, render_size: (u32, u32), settings: &RenderSettings) -> Vec2 {
        let upscaling = settings.upscaler == Upscaler::Temporal && self.out_hint.0 > render_size.0;
        let ratio = if self.out_hint.0 > 0 { render_size.0 as f32 / self.out_hint.0 as f32 } else { 1.0 };
        let px = jitter_pixels(frame_index, jitter_len(ratio, upscaling));
        // NDC: x right, y UP; image pixels: y down.
        Vec2::new(2.0 * px.x / render_size.0.max(1) as f32, -2.0 * px.y / render_size.1.max(1) as f32)
    }

    /// Camera cut: the next resolve starts from the current frame only.
    pub fn reset(&mut self) {
        self.valid = false;
    }

    /// Size of the texture `output_view` returns (display size for the temporal upscaler, else render size).
    pub fn output_size(&self) -> Option<(u32, u32)> {
        if self.ran { self.hist.as_ref().map(|h| h.size) } else { None }
    }

    /// The latest resolved image (valid after `record` returned true this frame).
    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        if !self.ran {
            return None;
        }
        self.hist.as_ref().map(|h| &h.views[self.latest])
    }

    /// Mark the pass as not run this frame (TAA disabled).
    pub fn skipped(&mut self) {
        self.ran = false;
    }

    /// Step 10. Returns true if a resolved image is available through `output_view`.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) -> bool {
        let t = ctx.targets;
        let out = match ctx.settings.upscaler {
            Upscaler::Temporal => t.output_size,
            Upscaler::Spatial => t.render_size,
        };
        self.out_hint = t.output_size;
        let frame = ctx.globals.params[0];
        if self.hist.as_ref().map_or(true, |h| h.size != out) {
            let mk = || {
                ctx.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("taa history"),
                    size: wgpu::Extent3d { width: out.0, height: out.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    // RENDER_ATTACHMENT added (wave 3, particles engineer): transparents (decals/particles/lines)
                    // now draw into this buffer after the resolve (docs/WAVE3.md section 7); everything else about
                    // this texture is unchanged. Smallest additive edit outside my owned files (ARCHITECTURE.md
                    // section 8); flagged in the wave3-effects-hud report.
                    usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            };
            let a = mk();
            let b = mk();
            let views = [a.create_view(&Default::default()), b.create_view(&Default::default())];
            self.hist = Some(History { size: out, _tex: [a, b], views });
            self.valid = false;
        }
        if frame != self.last_frame.wrapping_add(1) {
            self.valid = false; // TAA was skipped for at least one frame: the history is stale
        }
        self.last_frame = frame;
        let hist = self.hist.as_ref().unwrap();
        let read = self.latest;
        let write = 1 - self.latest;

        let g = ctx.globals;
        let tan_y = g.camera_fwd.w;
        let tan_x = tan_y * t.render_size.0 as f32 / t.render_size.1.max(1) as f32;
        let sky_reproj = g.prev_view_proj_nj * Mat4::from_mat3(Mat3::from_mat4(g.inv_view));
        let ratio = if g.exposure.y > 1e-12 { g.exposure.x / g.exposure.y } else { 1.0 };
        let upscaling = out.0 > t.render_size.0;
        let tn = &self.tuning;
        // Native mode: the offset between a pixel and its jittered samples is the same everywhere, so the nine Gaussian weights are too.
        let jpx = Vec2::new(g.jitter.x * 0.5 * t.render_size.0 as f32, -g.jitter.y * 0.5 * t.render_size.1 as f32);
        let mut wk = [0.0f32; 12];
        for j in -1i32..=1 {
            for i in -1i32..=1 {
                let d = Vec2::new(i as f32, j as f32) - jpx; // qr - rho with rho = q0 + jpx and q0 = pixel
                wk[((j + 1) * 3 + i + 1) as usize] = (-2.29 * d.dot(d) * tn.kernel).exp();
            }
        }
        let rs = [t.render_size.0 as f32, t.render_size.1 as f32];
        let params = Params {
            sky_reproj: sky_reproj.to_cols_array(),
            render_size: [rs[0], rs[1], 1.0 / rs[0], 1.0 / rs[1]],
            out_size: [out.0 as f32, out.1 as f32, 1.0 / out.0 as f32, 1.0 / out.1 as f32],
            jitter: [g.jitter.x, g.jitter.y, g.jitter.z, g.jitter.w],
            proj: [tan_x, tan_y, g.camera_pos.w, frame as f32],
            cfg0: [ratio, if upscaling { tn.alpha_min * 0.85 } else { tn.alpha_min }, if upscaling { tn.gamma * 1.25 } else { tn.gamma }, if upscaling { tn.n_cap * 1.5 } else { tn.n_cap }],
            cfg1: [tn.vm_alpha_min, tn.vm_gamma, tn.kernel, tn.motion_px],
            flags: [self.valid as u32, (out == t.render_size) as u32, 0, 0],
            wk: wk,
        };
        ctx.queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        use wgpu::BindingResource as R;
        let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("taa"),
            layout: &self.layout,
            entries: &[
                e(0, self.params.as_entire_binding()),
                e(1, R::TextureView(&t.hdr[0].view)),
                e(2, R::TextureView(&t.depth.view)),
                e(3, R::TextureView(&t.velocity.view)),
                e(4, R::TextureView(&hist.views[read])),
                e(5, R::Sampler(&self.sampler)),
                e(6, R::TextureView(&hist.views[write])),
            ],
        });
        {
            let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("taa resolve"), timestamp_writes: None });
            p.set_pipeline(&self.pipeline);
            p.set_bind_group(0, &bg, &[]);
            p.dispatch_workgroups((out.0 + 7) / 8, (out.1 + 7) / 8, 1);
        }
        self.latest = write;
        self.valid = true;
        self.ran = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halton_is_low_discrepancy_and_in_range() {
        let mut seen = std::collections::HashSet::new();
        for i in 0..8 {
            let p = jitter_pixels(i, 8);
            assert!(p.x >= -0.5 && p.x < 0.5 && p.y >= -0.5 && p.y < 0.5);
            seen.insert(((p.x * 64.0) as i32, (p.y * 64.0) as i32));
        }
        assert_eq!(seen.len(), 8, "eight distinct sub-pixel positions");
        // the sequence repeats with its length
        assert_eq!(jitter_pixels(3, 8), jitter_pixels(11, 8));
    }

    #[test]
    fn sequence_length_follows_scale() {
        assert_eq!(jitter_len(1.0, true), 8);
        assert_eq!(jitter_len(0.7, false), 8);
        assert_eq!(jitter_len(0.7, true), 17); // ceil(8 / 0.49)
        assert_eq!(jitter_len(0.5, true), 32);
        assert_eq!(jitter_len(0.25, true), 32); // capped
    }

    #[test]
    fn upscale_jitter_sequence_is_extended() {
        assert_eq!(jitter_len(0.80, true), 13);
        assert!(jitter_len(0.80, true) >= 12);
        assert_eq!(jitter_len(1.0, true), 8);
    }
}
