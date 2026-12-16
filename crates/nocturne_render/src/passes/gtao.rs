//! Ground-truth ambient occlusion (horizon-slice GTAO with bent normals), half resolution, three compute passes:
//!   1. prefilter  depth -> view-depth pyramid (R32Float, mip0 at HALF resolution, 4 mips, far-biased reduction)
//!   2. main       half-res horizon integration, spatio-temporal noise -> `ao_raw` (view-space bent normal + visibility)
//!   3. upsample   depth/plane-aware 4x4 reconstruction -> `ao` (render resolution, Rgba8Unorm)
//!
//! OUTPUT (group 1 binding 5, read by forward.wgsl and available to the atmosphere owner):
//!   `Rgba8Unorm`, rgb = WORLD-space bent normal * 0.5 + 0.5 (zero vector = "no data": AO off, sky, first-person weapon),
//!   a = ambient occlusion (1 = open). See shaders/gtao_hooks.wgsl for decode and multi-bounce helpers.
//!
//! The first-person viewmodel (depth in [0.9, 1]) is excluded both ways: its pixels read as "open" and its depth
//! is replaced by the "far" sentinel in the pyramid, so it neither receives nor casts AO.
//! Quality tiers (`RenderSettings::gtao_quality`): Off = stub texture, Low/Medium/High = 1x3 / 2x3 / 3x4 slices x steps.
//! Guides: ambient-occlusion--gametechdev-xegtao (mechanism, constants), docs/references/gi-ao-reflections.md 3.1.

use super::*;
use crate::settings::Level;
use crate::shader;
use bytemuck::{Pod, Zeroable};

const NO_SURFACE_AO: [u8; 4] = [128, 128, 128, 255];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    view: [f32; 16],
    inv_view: [f32; 16],
    full_size: [f32; 4],
    half_size: [f32; 4],
    proj: [f32; 4],
    jitter: [f32; 4],
    cfg0: [f32; 4],
    cfg1: [f32; 4],
    cfg2: [u32; 4],
}

struct Res {
    size: (u32, u32),
    half: (u32, u32),
    /// Pyramid texture: kept alive by the views.
    _vz: wgpu::Texture,
    vz_all: wgpu::TextureView,
    vz_mips: [wgpu::TextureView; 4],
    _raw: wgpu::Texture,
    raw: wgpu::TextureView,
    _ao: wgpu::Texture,
    ao: wgpu::TextureView,
}

/// Per-frame bind groups are reused while the bound target/resource views are unchanged (targets only
/// change on resize / render-scale change). Keeps zero bind-group churn in the steady state.
struct BoundGroups {
    depth_key: usize,
    normal_key: usize,
    res_key: usize,
    pre: wgpu::BindGroup,
    main: wgpu::BindGroup,
    up: wgpu::BindGroup,
}

/// Tunables. Defaults are the shipped look; the NOCTURNE_AO_* environment variables override them for tuning sessions.
#[derive(Clone, Copy, Debug)]
pub struct GtaoTuning {
    /// World radius in metres before the XeGTAO-style multiplier.
    pub radius: f32,
    pub radius_mult: f32,
    pub falloff: f32,
    pub final_power: f32,
    pub thin_comp: f32,
    pub mip_bias: f32,
    /// 0..1: lerp toward unoccluded (1 = physical).
    pub strength: f32,
}

impl GtaoTuning {
    pub fn load() -> Self {
        let e = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
        Self {
            radius: e("NOCTURNE_AO_RADIUS", 0.75),
            radius_mult: 1.457,
            falloff: e("NOCTURNE_AO_FALLOFF", 0.615),
            final_power: e("NOCTURNE_AO_POWER", 2.2),
            thin_comp: e("NOCTURNE_AO_THIN", 0.3),
            mip_bias: e("NOCTURNE_AO_MIPBIAS", 3.3),
            strength: e("NOCTURNE_AO_STRENGTH", 1.0),
        }
    }
}

pub struct GtaoPass {
    layout_pre: wgpu::BindGroupLayout,
    layout_main: wgpu::BindGroupLayout,
    layout_up: wgpu::BindGroupLayout,
    pipe_pre: wgpu::ComputePipeline,
    /// Index 0..3 = tiers Low, Medium, High.
    pipe_main: Vec<wgpu::ComputePipeline>,
    pipe_up: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    _stub: wgpu::Texture,
    stub_view: wgpu::TextureView,
    res: Option<Res>,
    size: (u32, u32),
    tuning: GtaoTuning,
    binds: Option<BoundGroups>,
}

const C: wgpu::ShaderStages = wgpu::ShaderStages::COMPUTE;

fn uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: C, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }
}
fn sampled(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: C,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}
fn depth(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: C,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}
fn storage(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: C,
        ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format, view_dimension: wgpu::TextureViewDimension::D2 },
        count: None,
    }
}

impl GtaoPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let stub = simple_2d_texture(device, "ao (stub, no data)", (1, 1), wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        queue.write_texture(
            stub.as_image_copy(),
            &NO_SURFACE_AO,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let stub_view = stub.create_view(&Default::default());

        let r32 = wgpu::TextureFormat::R32Float;
        let rgba8 = wgpu::TextureFormat::Rgba8Unorm;
        let layout_pre = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gtao prefilter"),
            entries: &[uniform(0), depth(1), storage(2, r32), storage(3, r32), storage(4, r32), storage(5, r32)],
        });
        let layout_main = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gtao main"),
            entries: &[uniform(0), sampled(1), sampled(2), storage(3, rgba8)],
        });
        let layout_up = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gtao upsample"),
            entries: &[uniform(0), depth(1), sampled(2), sampled(3), sampled(4), storage(5, rgba8)],
        });
        let make = |layout: &wgpu::BindGroupLayout, module: &wgpu::ShaderModule, entry: &str, label: &str| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(label), layout: Some(&pl), module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
        };
        let mut pipe_main = Vec::new();
        let mut pipe_pre = None;
        let mut pipe_up = None;
        for (i, defs) in shader::GTAO_VARIANTS.iter().enumerate() {
            let module = shader::module(device, "gtao.wgsl", defs);
            if i == 0 {
                pipe_pre = Some(make(&layout_pre, &module, "gtao_prefilter", "gtao prefilter"));
                pipe_up = Some(make(&layout_up, &module, "gtao_upsample", "gtao upsample"));
            }
            pipe_main.push(make(&layout_main, &module, "gtao_main", "gtao main"));
        }
        let params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("gtao params"), size: std::mem::size_of::<Params>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Self { layout_pre, layout_main, layout_up, pipe_pre: pipe_pre.unwrap(), pipe_main, pipe_up: pipe_up.unwrap(), params, _stub: stub, stub_view, res: None, size: (0, 0), tuning: GtaoTuning::load(), binds: None }
    }

    /// The texture the forward shader samples: the real AO when it exists for the current size, else the 1x1 "no data" stub.
    pub fn ao_view(&self) -> &wgpu::TextureView {
        match &self.res {
            Some(r) if r.size == self.size => &r.ao,
            _ => &self.stub_view,
        }
    }

    /// Called when render resolution changes.
    pub fn resize(&mut self, _device: &wgpu::Device, render_size: (u32, u32)) {
        self.size = render_size;
        if self.res.as_ref().map_or(false, |r| r.size != render_size) {
            self.res = None; // re-created by `prepare`
        }
    }

    /// Call once per frame BEFORE the lighting bind group is built (so the view returned by `ao_view` is current).
    /// Allocates / frees the resources for the requested tier.
    pub fn prepare(&mut self, device: &wgpu::Device, render_size: (u32, u32), quality: Level) {
        self.size = render_size;
        if quality == Level::Off {
            self.res = None;
            return;
        }
        if self.res.as_ref().map_or(false, |r| r.size == render_size) {
            return;
        }
        let half = ((render_size.0 + 1) / 2, (render_size.1 + 1) / 2);
        let st = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        let vz = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gtao view-depth pyramid"),
            size: wgpu::Extent3d { width: half.0, height: half.1, depth_or_array_layers: 1 },
            mip_level_count: 4,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: st,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let vz_all = vz.create_view(&Default::default());
        let vz_mips = std::array::from_fn(|m| {
            vz.create_view(&wgpu::TextureViewDescriptor { label: Some("gtao vz mip"), base_mip_level: m as u32, mip_level_count: Some(1), ..Default::default() })
        });
        let raw = simple_2d_texture(device, "gtao raw (half res)", half, wgpu::TextureFormat::Rgba8Unorm, st);
        let ao = simple_2d_texture(device, "gtao ao (render res)", render_size, wgpu::TextureFormat::Rgba8Unorm, st);
        self.res = Some(Res {
            size: render_size,
            half,
            vz_all,
            vz_mips,
            _vz: vz,
            raw: raw.create_view(&Default::default()),
            _raw: raw,
            ao: ao.create_view(&Default::default()),
            _ao: ao,
        });
        self.binds = None; // views changed: rebuild bind groups on the next record
    }

    /// Step 4 of the frame order.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        let tier = ctx.settings.gtao_quality as usize;
        if tier == 0 {
            return;
        }
        // `prepare` normally ran already; make a late call harmless (the frame then reads the stub once).
        let rs = ctx.targets.render_size;
        if self.res.as_ref().map_or(true, |r| r.size != rs) {
            self.prepare(ctx.device, rs, ctx.settings.gtao_quality);
        }
        let Some(res) = &self.res else { return };
        let g = ctx.globals;
        let t = &self.tuning;
        let radius = t.radius * t.radius_mult * if tier >= 3 { 1.15 } else { 1.0 };
        let frame = g.params[0];
        let (noise_frame, off) = if ctx.settings.taa { (frame, [(0u32, 0u32), (1, 1), (1, 0), (0, 1)][(frame & 3) as usize]) } else { (0, (0, 0)) };
        let tan_y = g.camera_fwd.w;
        let tan_x = tan_y * rs.0 as f32 / rs.1 as f32;
        let params = Params {
            view: g.view.to_cols_array(),
            inv_view: g.inv_view.to_cols_array(),
            full_size: [rs.0 as f32, rs.1 as f32, 1.0 / rs.0 as f32, 1.0 / rs.1 as f32],
            half_size: [res.half.0 as f32, res.half.1 as f32, 1.0 / res.half.0 as f32, 1.0 / res.half.1 as f32],
            proj: [tan_x, tan_y, g.camera_pos.w, 0.0],
            jitter: [g.jitter.x, g.jitter.y, 0.0, 0.0],
            cfg0: [radius, -1.0 / (t.falloff * radius), 1.0 / t.falloff, t.final_power],
            cfg1: [t.thin_comp, t.mip_bias, t.strength, 0.0],
            cfg2: [noise_frame, off.0, off.1, (tier >= 2) as u32],
        };
        ctx.queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));

        let tx = &ctx.targets;
        let depth_key = &tx.depth.view as *const wgpu::TextureView as usize;
        let normal_key = &tx.normal_rough.view as *const wgpu::TextureView as usize;
        let res_key = &res.vz_mips[0] as *const wgpu::TextureView as usize;
        let stale = self.binds.as_ref().map_or(true, |b| b.depth_key != depth_key || b.normal_key != normal_key || b.res_key != res_key);
        if stale {
            let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
            use wgpu::BindingResource as R;
            let bg_pre = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gtao prefilter"),
                layout: &self.layout_pre,
                entries: &[
                    e(0, self.params.as_entire_binding()),
                    e(1, R::TextureView(&tx.depth.view)),
                    e(2, R::TextureView(&res.vz_mips[0])),
                    e(3, R::TextureView(&res.vz_mips[1])),
                    e(4, R::TextureView(&res.vz_mips[2])),
                    e(5, R::TextureView(&res.vz_mips[3])),
                ],
            });
            let bg_main = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gtao main"),
                layout: &self.layout_main,
                entries: &[e(0, self.params.as_entire_binding()), e(1, R::TextureView(&res.vz_all)), e(2, R::TextureView(&tx.normal_rough.view)), e(3, R::TextureView(&res.raw))],
            });
            let bg_up = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gtao upsample"),
                layout: &self.layout_up,
                entries: &[
                    e(0, self.params.as_entire_binding()),
                    e(1, R::TextureView(&tx.depth.view)),
                    e(2, R::TextureView(&tx.normal_rough.view)),
                    e(3, R::TextureView(&res.vz_mips[0])),
                    e(4, R::TextureView(&res.raw)),
                    e(5, R::TextureView(&res.ao)),
                ],
            });
            self.binds = Some(BoundGroups { depth_key, normal_key, res_key, pre: bg_pre, main: bg_main, up: bg_up });
        }
        let binds = self.binds.as_ref().unwrap();
        let groups = |w: u32, h: u32| ((w + 7) / 8, (h + 7) / 8);
        let (hx, hy) = groups(res.half.0, res.half.1);
        let (fx, fy) = groups(rs.0, rs.1);
        {
            let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("gtao prefilter"), timestamp_writes: None });
            p.set_pipeline(&self.pipe_pre);
            p.set_bind_group(0, &binds.pre, &[]);
            p.dispatch_workgroups(hx, hy, 1);
        }
        {
            let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("gtao main"), timestamp_writes: None });
            p.set_pipeline(&self.pipe_main[(tier - 1).min(self.pipe_main.len() - 1)]);
            p.set_bind_group(0, &binds.main, &[]);
            p.dispatch_workgroups(hx, hy, 1);
        }
        {
            let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("gtao upsample"), timestamp_writes: None });
            p.set_pipeline(&self.pipe_up);
            p.set_bind_group(0, &binds.up, &[]);
            p.dispatch_workgroups(fx, fy, 1);
        }
    }
}
