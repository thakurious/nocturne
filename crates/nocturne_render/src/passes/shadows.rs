//! Key-light (sun or moon) shadows. OWNER: lighting.
//!
//! Two kinds of layer in one depth array:
//! - **Near cascades** (`settings.shadows.cascades`, 2 to 4): stable, sphere-fitted, texel-snapped orthographic maps
//!   that follow the camera out to `settings.shadows.distance`. They carry everything, including dynamic props.
//! - **One world layer** (always the last): a single map over the whole level. It gives every distant cliff and
//!   building a shadow at any range, so there is no visible "shadow distance" line, and it costs almost nothing
//!   because it is only redrawn when the light moves or every `WORLD_REFRESH_FRAMES`.
//!
//! Cost control: far cascades are refreshed every 2nd / 3rd frame (their matrices stay frozen in between, which
//! is invisible because cascades are world-stable); a cascade is forced to refresh when the camera jumps. The
//! light direction used for shadow maps is re-latched only when the true direction drifts by `DIR_LATCH_RAD`, so a
//! slowly moving sun does not invalidate every layer every frame.
//!
//! **Lamp shadows.** Up to `SPOT_SLOTS` spot lights nearest the camera (those with `casts_shadow`) get their own
//! perspective shadow map in further layers of the same array (drawn into a `SPOT_RES` corner of the layer). One
//! lamp is refreshed per frame in rotation; a newly selected lamp is drawn immediately.
//!
//! Depth convention: reverse-Z orthographic (1 at the light-side plane, 0 at the far plane), cleared to 0, compared
//! with `GreaterEqual`. Sampling is in shaders/shadow_sampling.wgsl.
//!
//! Sources: docs/references/lighting-shadows-pbr.md sections 3.1 and 3.2 (stable cascades, bounding-sphere fit, texel
//! snapping, optimised PCF); Blueprint Bin guides `shadow-maps--google-filament` (stabilisation by snapping to an even
//! texel grid, sphere fit) and `shadow-maps--therealmjp-shadows`.

use super::*;
use crate::culling::{batches_for_variant, CullView, DrawBatch, Frustum, MaterialVariant};
use crate::skinning::skinned_vertex_buffers;
use crate::types::InstanceFlags;
use glam::{Mat4, Vec3, Vec4};

pub const MAX_CASCADES: usize = 4;
/// Spot lights that can cast shadows at once.
pub const SPOT_SLOTS: usize = 4;
/// Resolution of one lamp's shadow map (it is drawn into the top-left corner of a full-size layer).
const SPOT_RES: u32 = 1024;
const SPOT_NEAR: f32 = 0.15;
/// Array index of the world layer in the uniform's matrix array (the texture layer is `cascade_count`).
pub const WORLD_SLOT: usize = MAX_CASCADES;
/// Metres of extra depth range toward the light, so tall casters outside a cascade's sphere still land in it.
const CASTER_REACH: f32 = 280.0;
/// Blend between log and uniform split placement (1 = logarithmic).
const SPLIT_LAMBDA: f32 = 0.8;
const WORLD_REFRESH_FRAMES: u32 = 30;
/// Re-latch the shadow light direction after this much angular drift (about 0.12 degrees).
const DIR_LATCH_RAD: f32 = 0.0021;
/// Refresh period per cascade index.
const CASCADE_PERIOD: [u32; MAX_CASCADES] = [1, 1, 2, 3];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ShadowUniform {
    /// World -> shadow clip for cascades 0..3 and the world layer (index 4).
    pub view_proj: [Mat4; 5],
    /// View-depth at which each cascade's slice ends (metres).
    pub splits: Vec4,
    /// x near-cascade count (0 = shadows off), y 1 / map size, z shadow distance (m), w world layer present (1/0)
    pub params: Vec4,
    /// World-space size of one texel per cascade (m).
    pub texel: Vec4,
    /// 1 / depth range per cascade (1/m): converts a world-space bias into depth units.
    pub depth_scale: Vec4,
    /// x world-layer texel size (m), y world-layer 1 / depth range, z world layer texture index, w unused
    pub world: Vec4,
    /// World -> lamp clip (reverse-Z perspective) per lamp slot.
    pub spot_view_proj: [Mat4; SPOT_SLOTS],
    /// Per lamp slot: x texture layer (-1 = slot empty), y uv scale (map size / layer size),
    /// z texel size at 1 m from the lamp (m), w depth derivative factor near*far/(far-near).
    pub spot_params: [Vec4; SPOT_SLOTS],
}

/// Reverse-Z perspective for a lamp: depth 1 at `near`, 0 at `far`, square, looking down -Z.
pub fn spot_projection(half_angle: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / half_angle.clamp(0.05, 1.45).tan();
    let (a, b) = (near / (far - near), near * far / (far - near));
    Mat4::from_cols(Vec4::new(f, 0.0, 0.0, 0.0), Vec4::new(0.0, f, 0.0, 0.0), Vec4::new(0.0, 0.0, a, -1.0), Vec4::new(0.0, 0.0, b, 0.0))
}

#[derive(Clone, Copy, Default)]
struct SpotSlot {
    /// Quantised lamp position: identifies the lamp across frames.
    key: Option<[i32; 3]>,
    light_index: usize,
    view_proj: Mat4,
    params: Vec4,
    drawn: bool,
}

fn light_key(l: &crate::types::Light) -> [i32; 3] {
    [(l.pos.x * 8.0).round() as i32, (l.pos.y * 8.0).round() as i32, (l.pos.z * 8.0).round() as i32]
}

/// True when `Renderer::reset_history()` was called before this frame: the globals builder copies the
/// current camera matrix into the previous one on a cut, while the camera itself moved since we last
/// prepared. A static camera also has previous == current, so it must not invalidate shadows every frame.
fn history_was_reset(prev_view_proj_nj: &Mat4, view_proj_nj: &Mat4, last_seen: Option<Mat4>) -> bool {
    last_seen.is_some_and(|last| last != *view_proj_nj) && prev_view_proj_nj == view_proj_nj
}

/// Decide whether the world shadow layer is due: periodic refresh, first draw, a caster bounding-box jump,
/// or an explicit history/camera-cut reset (which clears `valid` before this check).
fn world_layer_due(valid: bool, last_frame: u32, frame_no: u32, layer_center: Vec3, layer_radius: f32, center: Vec3, radius: f32) -> bool {
    let jumped = (center - layer_center).length() > 0.035 * radius.max(1.0) || (radius - layer_radius).abs() > 1e-2;
    !valid || jumped || frame_no.wrapping_sub(last_frame) >= WORLD_REFRESH_FRAMES
}

#[derive(Clone, Copy)]
struct Layer {
    view_proj: Mat4,
    center: Vec3,
    radius: f32,
    texel: f32,
    depth_scale: f32,
    valid: bool,
    last_frame: u32,
}

impl Default for Layer {
    fn default() -> Self {
        Self { view_proj: Mat4::IDENTITY, center: Vec3::ZERO, radius: 1.0, texel: 1.0, depth_scale: 1.0, valid: false, last_frame: 0 }
    }
}

/// Bounding sphere of the camera frustum slice `[n, f]`: returns (distance of the centre along the view axis, radius).
/// Depends only on the slice and the lens, never on camera orientation, which is what keeps cascades stable.
pub fn slice_sphere(n: f32, f: f32, tan_half_y: f32, aspect: f32) -> (f32, f32) {
    let k2 = tan_half_y * tan_half_y * (1.0 + aspect * aspect);
    let c = (0.5 * (f + n) * (1.0 + k2)).min(f);
    let r = ((f - c) * (f - c) + f * f * k2).sqrt();
    (c, r)
}

/// Far distance of each of `count` cascades covering `[near, far]`.
pub fn cascade_splits(count: usize, near: f32, far: f32) -> [f32; MAX_CASCADES] {
    let mut s = [far; MAX_CASCADES];
    for (i, v) in s.iter_mut().enumerate().take(count) {
        let t = (i + 1) as f32 / count as f32;
        let log = near * (far / near).powf(t);
        let uni = near + (far - near) * t;
        *v = SPLIT_LAMBDA * log + (1.0 - SPLIT_LAMBDA) * uni;
    }
    s
}

/// Orthonormal basis for a light: (right, up, towards-light).
fn light_basis(to_light: Vec3) -> (Vec3, Vec3, Vec3) {
    let l = to_light.normalize_or_zero();
    let l = if l == Vec3::ZERO { Vec3::Y } else { l };
    let ref_up = if l.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let right = ref_up.cross(l).normalize();
    let up = l.cross(right);
    (right, up, l)
}

/// Stable orthographic shadow matrix for a sphere: the centre is snapped to whole texels in light space.
/// Returns (view_proj, snapped centre, texel size, 1 / depth range).
pub fn fit_layer(to_light: Vec3, center: Vec3, radius: f32, size: u32) -> (Mat4, Vec3, f32, f32) {
    let (right, up, l) = light_basis(to_light);
    let texel = 2.0 * radius / size as f32;
    let snap = |v: f32| (v / texel).floor() * texel;
    let c = right * snap(center.dot(right)) + up * snap(center.dot(up)) + l * center.dot(l);
    let range = CASTER_REACH + 2.0 * radius;
    let eye = c + l * (CASTER_REACH + radius);
    let view = crate::math::look_at_rh(eye, c, up);
    // Reverse-Z: pass (far, near) so the light-side plane maps to depth 1.
    let proj = crate::math::orthographic_rh(-radius, radius, -radius, radius, range, 0.0);
    (proj * view, c, texel, 1.0 / range)
}

pub struct ShadowPass {
    pub map: wgpu::Texture,
    /// D2Array view over every layer, for sampling (group 1).
    pub map_view: wgpu::TextureView,
    layer_views: Vec<wgpu::TextureView>,
    pub sampler: wgpu::Sampler,
    pub uniform: wgpu::Buffer,
    /// Indexed by `MaterialVariant`: opaque, cut-out, two-sided, cut-out two-sided.
    pipelines: [wgpu::RenderPipeline; 4],
    /// W7-1A: group 3 private layout for skinned shadow layers (0 = layer uniform, 1-3 = skin data).
    skin_layout: wgpu::BindGroupLayout,
    /// W7-1A: SKINNED pipeline variants.
    skinned_pipelines: [wgpu::RenderPipeline; 4],
    /// W7-1A: layers redrawn this frame (so skinned casters draw into exactly those).
    refreshed: [bool; MAX_CASCADES + 1 + SPOT_SLOTS],
    layer_buf: wgpu::Buffer,
    layer_bgs: Vec<wgpu::BindGroup>,
    /// Draw batches per texture layer for THIS frame; empty = the layer keeps last frame's contents.
    pub cascade_batches: Vec<Vec<DrawBatch>>,
    layers: [Layer; MAX_CASCADES + 1],
    size: u32,
    count: usize,
    latched_dir: Vec3,
    /// Layers drawn this frame (stats).
    pub layers_drawn: u32,
    spots: [SpotSlot; SPOT_SLOTS],
    /// (index into `frame.lights`, lamp slot) for the lamps that cast shadows this frame. Filled by `select_spots`.
    pub spot_assign: Vec<(usize, u32)>,
    spot_scratch: Vec<(f32, usize)>,
    spot_cursor: u32,
    /// Last unjittered camera view-projection seen in `prepare`, used to detect `reset_history()` camera cuts.
    last_view_proj_nj: Option<Mat4>,
}

const LAYER_STRIDE: u64 = 256;

fn make_map(device: &wgpu::Device, size: u32, layers: u32) -> (wgpu::Texture, wgpu::TextureView, Vec<wgpu::TextureView>) {
    let map = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow map array"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: layers },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    });
    let view = map.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
    let layer_views = (0..layers)
        .map(|i| {
            map.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (map, view, layer_views)
}

impl ShadowPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &BindLayouts) -> Self {
        let (map, map_view, layer_views) = make_map(device, 1, 1);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow comparison sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::GreaterEqual), // reverse-Z
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow uniform"),
            size: std::mem::size_of::<ShadowUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform, 0, bytemuck::bytes_of(&Self::off_uniform()));

        // Per-layer matrix for the depth pass (group 3). The lighting group cannot be bound while its own shadow
        // map is the render target, so the depth shader gets its matrix from here instead.
        let layer_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow layer layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(64) },
                count: None,
            }],
        });
        let layer_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow layer matrices"),
            size: LAYER_STRIDE * (MAX_CASCADES + 1 + SPOT_SLOTS) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layer_bgs = (0..(MAX_CASCADES + 1 + SPOT_SLOTS) as u64)
            .map(|i| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow layer"),
                    layout: &layer_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &layer_buf, offset: i * LAYER_STRIDE, size: wgpu::BufferSize::new(64) }),
                    }],
                })
            })
            .collect();
        let storage = wgpu::ShaderStages::VERTEX;
        let skin_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinned shadow layer layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: storage,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(64) },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: storage,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: storage,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let opaque = crate::shader::module(device, "shadow_depth.wgsl", crate::shader::NO_DEFINES);
        let cutout = crate::shader::module(device, "shadow_depth.wgsl", &[("CUTOUT", "1")]);
        let bufs = mesh_vertex_buffers();
        let make = |label: &str, module: &wgpu::ShaderModule, cutout: bool, cull_back: bool| {
            let layout = layouts.pipeline_layout(device, label, true, false, cutout, Some(&layer_layout));
            let mut primitive = scene_primitive();
            if !cull_back {
                primitive.cull_mode = None;
            }
            let targets: [Option<wgpu::ColorTargetState>; 0] = [];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: mesh_vertex_state(module, &bufs),
                primitive,
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    // Reverse-Z: a negative slope bias pushes casters away from the light on steep faces.
                    bias: wgpu::DepthBiasState { constant: 0, slope_scale: -1.6, clamp: 0.0 },
                }),
                multisample: Default::default(),
                fragment: cutout.then(|| fragment_state(module, "fs_main", &targets)),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipelines = [
            make("shadow depth", &opaque, false, true),
            make("shadow depth cutout", &cutout, true, true),
            make("shadow depth two-sided", &opaque, false, false),
            make("shadow depth cutout two-sided", &cutout, true, false),
        ];
        let sk_opaque = crate::shader::module(device, "shadow_depth.wgsl", &[("SKINNED", "1"), ("SKINNED_SHADOW", "1")]);
        let sk_cutout = crate::shader::module(device, "shadow_depth.wgsl", &[("SKINNED", "1"), ("SKINNED_SHADOW", "1"), ("CUTOUT", "1")]);
        let sk_bufs = skinned_vertex_buffers();
        let make_skinned = |label: &str, module: &wgpu::ShaderModule, cutout: bool, cull_back: bool| {
            let layout = layouts.pipeline_layout(device, label, true, false, cutout, Some(&skin_layout));
            let mut primitive = scene_primitive();
            if !cull_back {
                primitive.cull_mode = None;
            }
            let targets: [Option<wgpu::ColorTargetState>; 0] = [];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: mesh_vertex_state(module, &sk_bufs),
                primitive,
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState { constant: 0, slope_scale: -1.6, clamp: 0.0 },
                }),
                multisample: Default::default(),
                fragment: cutout.then(|| fragment_state(module, "fs_main", &targets)),
                multiview_mask: None,
                cache: None,
            })
        };
        let skinned_pipelines = [
            make_skinned("shadow depth skinned", &sk_opaque, false, true),
            make_skinned("shadow depth skinned cutout", &sk_cutout, true, true),
            make_skinned("shadow depth skinned two-sided", &sk_opaque, false, false),
            make_skinned("shadow depth skinned cutout two-sided", &sk_cutout, true, false),
        ];
        Self {
            map,
            map_view,
            layer_views,
            sampler,
            uniform,
            pipelines,
            skin_layout,
            skinned_pipelines,
            refreshed: [false; MAX_CASCADES + 1 + SPOT_SLOTS],
            layer_buf,
            layer_bgs,
            cascade_batches: Vec::new(),
            layers: [Layer::default(); MAX_CASCADES + 1],
            size: 1,
            count: 0,
            latched_dir: Vec3::ZERO,
            layers_drawn: 0,
            spots: [SpotSlot::default(); SPOT_SLOTS],
            spot_assign: Vec::new(),
            spot_scratch: Vec::new(),
            spot_cursor: 0,
            last_view_proj_nj: None,
        }
    }

    /// Choose which lamps cast shadows this frame (call before the lights are packed for the GPU). Lamps already
    /// holding a slot keep it while they stay among the nearest, so shadows do not hop between lamps.
    pub fn select_spots(&mut self, frame: &crate::types::RenderFrame, settings: &crate::settings::RenderSettings) {
        self.spot_assign.clear();
        if settings.shadows.cascades == 0 {
            for s in &mut self.spots {
                s.key = None;
            }
            return;
        }
        let cam = frame.camera.pos;
        self.spot_scratch.clear();
        for (i, l) in frame.lights.iter().enumerate() {
            let is_spot = matches!(l.kind, crate::types::LightKind::Spot { .. });
            if l.casts_shadow && is_spot && l.intensity > 0.0 && l.radius > 0.5 {
                // Rank by how much this lamp lights the space just ahead of the camera: bright, close lamps first.
                let focus = cam + frame.camera.forward() * 8.0;
                let d2 = (l.pos - focus).length_squared().max(4.0);
                let reach = if (l.pos - cam).length() < l.radius * 1.6 { 1.0 } else { 0.15 };
                self.spot_scratch.push((-(l.intensity * reach / d2), i));
            }
        }
        self.spot_scratch.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.spot_scratch.truncate(SPOT_SLOTS);
        // Free slots whose lamp is no longer selected; keep the rest where they are.
        let mut taken = [false; SPOT_SLOTS];
        let mut placed = [false; SPOT_SLOTS];
        for (si, slot) in self.spots.iter_mut().enumerate() {
            let hit = slot.key.and_then(|k| self.spot_scratch.iter().position(|&(_, li)| light_key(&frame.lights[li]) == k));
            match hit {
                Some(n) => {
                    slot.light_index = self.spot_scratch[n].1;
                    taken[si] = true;
                    placed[n] = true;
                }
                None => slot.key = None,
            }
        }
        for (n, &(_, li)) in self.spot_scratch.iter().enumerate() {
            if placed[n] {
                continue;
            }
            if let Some(si) = taken.iter().position(|t| !t) {
                taken[si] = true;
                self.spots[si] = SpotSlot { key: Some(light_key(&frame.lights[li])), light_index: li, drawn: false, ..Default::default() };
            }
        }
        for (si, slot) in self.spots.iter().enumerate() {
            if slot.key.is_some() {
                self.spot_assign.push((slot.light_index, si as u32));
            }
        }
    }

    fn off_uniform() -> ShadowUniform {
        ShadowUniform {
            view_proj: [Mat4::IDENTITY; 5],
            splits: Vec4::splat(1.0e9),
            params: Vec4::new(0.0, 1.0, 0.0, 0.0),
            texel: Vec4::ONE,
            depth_scale: Vec4::ONE,
            world: Vec4::new(1.0, 1.0, 0.0, 0.0),
            spot_view_proj: [Mat4::IDENTITY; SPOT_SLOTS],
            spot_params: [Vec4::new(-1.0, 1.0, 1.0, 1.0); SPOT_SLOTS],
        }
    }

    /// Frame step 2 (CPU): latch the light direction, fit the layers that are due, cull casters for each.
    pub fn prepare(&mut self, ctx: &mut PrepareCtx) {
        let st = ctx.settings.shadows;
        let count = (st.cascades as usize).min(MAX_CASCADES);
        let key = ctx.frame.env.sun_dir.normalize_or_zero();
        let lit = ctx.frame.env.sun_illuminance.max_element() > 1e-7 && key.y > -0.02;
        for b in &mut self.cascade_batches {
            b.clear();
        }
        for r in &mut self.refreshed {
            *r = false;
        }
        self.layers_drawn = 0;
        let skin_force = ctx.skinning.active && ctx.skinning.cast_shadow_any;
        // A camera cut / teleport sets `reset_history` (previous matrix := current), so every layer, including the
        // world layer, must be redrawn immediately instead of keeping stale square shadows from the old view.
        let cut = history_was_reset(&ctx.globals.prev_view_proj_nj, &ctx.globals.view_proj_nj, self.last_view_proj_nj);
        self.last_view_proj_nj = Some(ctx.globals.view_proj_nj);
        if cut {
            for l in &mut self.layers {
                l.valid = false;
            }
            for s in &mut self.spots {
                s.drawn = false;
            }
        }
        if count == 0 {
            ctx.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&Self::off_uniform()));
            for l in &mut self.layers {
                l.valid = false;
            }
            return;
        }
        let key_on = lit && key != Vec3::ZERO;
        let size = st.size.clamp(256, 4096);
        if size != self.size || count != self.count {
            let (m, v, lv) = make_map(ctx.device, size, (count + 1 + SPOT_SLOTS) as u32);
            self.map = m;
            self.map_view = v;
            self.layer_views = lv;
            self.size = size;
            self.count = count;
            for l in &mut self.layers {
                l.valid = false;
            }
            for s in &mut self.spots {
                s.drawn = false;
            }
        }
        self.cascade_batches.resize_with(count + 1 + SPOT_SLOTS, Vec::new);
        if !key_on {
            for l in &mut self.layers {
                l.valid = false;
            }
        }

        // Latch the light direction: only follow the true direction after a visible amount of drift.
        if key_on && (self.latched_dir == Vec3::ZERO || self.latched_dir.dot(key) < DIR_LATCH_RAD.cos()) {
            self.latched_dir = key;
            for l in &mut self.layers {
                l.valid = false;
            }
        }
        let dir = self.latched_dir;
        let frame_no = ctx.globals.params[0];
        let cam = &ctx.frame.camera;
        let (fwd, tan_y) = (cam.forward(), (cam.fov_y * 0.5).tan());
        let aspect = ctx.globals.render_size.x / ctx.globals.render_size.y.max(1.0);
        let splits = cascade_splits(count, 1.0, st.distance.max(8.0));
        let caster_view = |frustum: Frustum, bias: f32| CullView {
            frustum: Some(frustum),
            // LOD and sort distance are measured from the CAMERA, so shadows use the same or coarser LOD the eye sees.
            eye: cam.pos,
            forward: fwd,
            require: InstanceFlags::CAST_SHADOW,
            exclude: InstanceFlags::VIEWMODEL,
            lod_bias: ctx.settings.lod_bias * bias,
            tan_half_fov: tan_y,
        };

        // ---- near cascades
        for i in 0..if key_on { count } else { 0 } {
            let n = if i == 0 { 0.05 } else { splits[i - 1] };
            let (c_dist, r) = slice_sphere(n, splits[i], tan_y, aspect);
            // Round the radius up so float noise in the lens parameters cannot change the texel size.
            let radius = ((r * 1.03) * 4.0).ceil() / 4.0;
            let center = cam.pos + fwd * c_dist;
            let l = &self.layers[i];
            let due = frame_no.wrapping_add(i as u32) % CASCADE_PERIOD[i] == 0;
            let jumped = (center - l.center).length() > 0.035 * radius || (radius - l.radius).abs() > 1e-3;
            if l.valid && !due && !jumped && !skin_force {
                continue;
            }
            let (vp, snapped, texel, depth_scale) = fit_layer(dir, center, radius, size);
            self.layers[i] = Layer { view_proj: vp, center: snapped, radius, texel, depth_scale, valid: true, last_frame: frame_no };
            ctx.cull.cull_sort_batch(ctx.frame.instances, ctx.pool, &caster_view(Frustum::from_view_proj(&vp), 0.7), &mut self.cascade_batches[i]);
            self.refreshed[i] = true;
            self.layers_drawn += 1;
        }

        // ---- world layer: one map over every shadow caster in the scene
        if key_on {
            let mut b = nocturne_core::Aabb::EMPTY;
            for inst in ctx.frame.instances {
                if inst.flags.contains(InstanceFlags::CAST_SHADOW) && !inst.flags.contains(InstanceFlags::VIEWMODEL) {
                    b.grow(inst.transform.w_axis.truncate());
                }
            }
            if skin_force {
                for &o in &ctx.skinning.cast_origins {
                    b.grow(o);
                }
            }
            if b.is_valid() {
                // Instance origins plus a margin for the meshes' own extents; keep the size stable across
                // refreshes by rounding, so the world layer does not shimmer when a prop moves.
                let radius = ((b.half_extents().length() + 40.0) / 16.0).ceil() * 16.0;
                let snap = |v: f32| (v / 16.0).round() * 16.0;
                let center = Vec3::new(snap(b.center().x), snap(b.center().y), snap(b.center().z));
                let l = &self.layers[WORLD_SLOT];
                // Near cascades refresh every frame for animated skinned casters; the coarse far-world layer keeps its
                // periodic refresh cadence (its shadow detail is sub-texel for limb motion and it is not a cascade).
                if world_layer_due(l.valid, l.last_frame, frame_no, l.center, l.radius, center, radius) {
                    let (vp, snapped, texel, depth_scale) = fit_layer(dir, center, radius, size);
                    self.layers[WORLD_SLOT] = Layer { view_proj: vp, center: snapped, radius, texel, depth_scale, valid: true, last_frame: frame_no };
                    ctx.cull.cull_sort_batch(ctx.frame.instances, ctx.pool, &caster_view(Frustum::from_view_proj(&vp), 0.35), &mut self.cascade_batches[count]);
                    self.refreshed[count] = true;
                    self.layers_drawn += 1;
                }
            }
        }

        // ---- lamp shadows: refresh one slot per frame in rotation, plus any slot that has never been drawn
        let layer_scale = SPOT_RES.min(size) as f32 / size as f32;
        self.spot_cursor = (self.spot_cursor + 1) % SPOT_SLOTS as u32;
        for si in 0..SPOT_SLOTS {
            let slot = self.spots[si];
            let Some(_) = slot.key else { continue };
            let Some(l) = ctx.frame.lights.get(slot.light_index) else { continue };
            let crate::types::LightKind::Spot { dir, outer, .. } = l.kind else { continue };
            if slot.drawn && self.spot_cursor as usize != si && !skin_force {
                continue;
            }
            let d = dir.normalize_or_zero();
            let up = if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
            let half = (outer + 0.04).clamp(0.1, 1.4);
            let far = l.radius.max(SPOT_NEAR * 4.0);
            let vp = spot_projection(half, SPOT_NEAR, far) * crate::math::look_at_rh(l.pos, l.pos + d, up);
            let tex_layer = (count + 1 + si) as f32;
            let texel_at_1m = 2.0 * half.tan() / SPOT_RES.min(size) as f32;
            self.spots[si].view_proj = vp;
            self.spots[si].params = Vec4::new(tex_layer, layer_scale, texel_at_1m, SPOT_NEAR * far / (far - SPOT_NEAR));
            self.spots[si].drawn = true;
            ctx.cull.cull_sort_batch(ctx.frame.instances, ctx.pool, &caster_view(Frustum::from_view_proj(&vp), 0.6), &mut self.cascade_batches[count + 1 + si]);
            ctx.queue.write_buffer(&self.layer_buf, (count + 1 + si) as u64 * LAYER_STRIDE, bytemuck::bytes_of(&vp));
            self.refreshed[count + 1 + si] = true;
            self.layers_drawn += 1;
        }

        let mut u = Self::off_uniform();
        for si in 0..SPOT_SLOTS {
            if self.spots[si].key.is_some() && self.spots[si].drawn {
                u.spot_view_proj[si] = self.spots[si].view_proj;
                u.spot_params[si] = self.spots[si].params;
            }
        }
        if !key_on {
            // No key light (deep twilight): lamps still cast shadows.
            u.params = Vec4::new(0.0, 1.0 / size as f32, st.distance, 0.0);
            ctx.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
            return;
        }
        for i in 0..count {
            u.view_proj[i] = self.layers[i].view_proj;
            u.texel[i] = self.layers[i].texel;
            u.depth_scale[i] = self.layers[i].depth_scale;
            u.splits[i] = splits[i];
        }
        let w = &self.layers[WORLD_SLOT];
        u.view_proj[WORLD_SLOT] = w.view_proj;
        u.world = Vec4::new(w.texel, w.depth_scale, count as f32, 0.0);
        u.params = Vec4::new(count as f32, 1.0 / size as f32, st.distance, w.valid as u32 as f32);
        ctx.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
        for i in 0..count {
            ctx.queue.write_buffer(&self.layer_buf, i as u64 * LAYER_STRIDE, bytemuck::bytes_of(&self.layers[i].view_proj));
        }
        ctx.queue.write_buffer(&self.layer_buf, count as u64 * LAYER_STRIDE, bytemuck::bytes_of(&w.view_proj));
    }

    /// Frame step 2 (GPU): redraw the layers that were refreshed this frame (including skinned casters).
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        for i in 0..self.cascade_batches.len() {
            let batches = &self.cascade_batches[i];
            let has_regular = !batches.is_empty();
            let has_skin = ctx.skinning.active
                && ctx.skinning.cast_shadow_any
                && self.refreshed.get(i).copied().unwrap_or(false);
            if (!has_regular && !has_skin) || i >= self.layer_views.len() {
                continue;
            }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow layer"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.layer_views[i],
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if i > self.count {
                // Lamp layer: only the top-left SPOT_RES square is used.
                let r = SPOT_RES.min(self.size) as f32;
                pass.set_viewport(0.0, 0.0, r, r, 0.0, 1.0);
            }
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(3, &self.layer_bgs[i], &[]);
            if has_regular {
                for variant in MaterialVariant::ALL {
                    let slice = batches_for_variant(batches, variant);
                    if slice.is_empty() {
                        continue;
                    }
                    pass.set_pipeline(&self.pipelines[variant as usize]);
                    if variant.is_cutout() {
                        pass.set_bind_group(2, ctx.material_bg, &[]);
                    }
                    draw_batches(&mut pass, ctx.pool, slice, &mut ctx.counters);
                }
            }
            if has_skin {
                let skin_bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow skinned layer"),
                    layout: &self.skin_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &self.layer_buf,
                                offset: i as u64 * LAYER_STRIDE,
                                size: wgpu::BufferSize::new(64),
                            }),
                        },
                        wgpu::BindGroupEntry { binding: 1, resource: ctx.skinning.instance_buffer().as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: ctx.skinning.bone_curr_buffer().as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: ctx.skinning.bone_prev_buffer().as_entire_binding() },
                    ],
                });
                pass.set_bind_group(3, &skin_bg, &[]);
                for variant in MaterialVariant::ALL {
                    if !ctx.skinning.has_variant(variant) {
                        continue;
                    }
                    pass.set_pipeline(&self.skinned_pipelines[variant as usize]);
                    if variant.is_cutout() {
                        pass.set_bind_group(2, ctx.material_bg, &[]);
                    }
                    draw_skinned(&mut pass, ctx.skinning, variant, true, &mut ctx.counters);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_sphere_contains_all_corners_and_ignores_orientation() {
        for &(n, f, ty, a) in &[(0.05f32, 9.7f32, 0.767f32, 1.6f32), (9.7, 28.0, 0.767, 1.6), (28.0, 90.0, 0.4, 1.78), (1.0, 4.0, 0.2, 1.0)] {
            let (c, r) = slice_sphere(n, f, ty, a);
            for &z in &[n, f] {
                let corner = Vec3::new(z * ty * a, z * ty, -z);
                let d = (corner - Vec3::new(0.0, 0.0, -c)).length();
                assert!(d <= r * 1.0001, "corner outside sphere: {d} > {r} (n {n} f {f})");
            }
            assert!(c <= f && c >= 0.0);
        }
    }

    #[test]
    fn spot_projection_is_reverse_z() {
        let p = spot_projection(0.9, 0.15, 24.0);
        let depth = |z: f32| {
            let c = p * Vec4::new(0.0, 0.0, -z, 1.0);
            c.z / c.w
        };
        assert!((depth(0.15) - 1.0).abs() < 1e-5);
        assert!(depth(24.0).abs() < 1e-5);
        assert!(depth(1.0) > depth(5.0) && depth(5.0) > depth(20.0));
        // A point on the cone edge lands on the edge of clip space.
        let edge = p * Vec4::new(0.9f32.tan() * 10.0, 0.0, -10.0, 1.0);
        assert!((edge.x / edge.w - 1.0).abs() < 1e-4);
        // The analytic depth slope used for biasing: d(depth)/dz = near*far/(far-near) / z^2.
        let k = 0.15 * 24.0 / (24.0 - 0.15);
        let numeric = (depth(5.0) - depth(5.01)) / 0.01;
        assert!((numeric - k / 25.0).abs() < 0.01 * numeric.abs(), "{numeric} vs {}", k / 25.0);
    }

    #[test]
    fn splits_are_increasing_and_end_at_far() {
        for count in 2..=4 {
            let s = cascade_splits(count, 1.0, 120.0);
            for i in 1..count {
                assert!(s[i] > s[i - 1]);
            }
            assert!((s[count - 1] - 120.0).abs() < 1e-3);
            assert!(s[0] > 3.0 && s[0] < 40.0);
        }
    }

    #[test]
    fn layer_matrix_is_reverse_z_and_contains_the_sphere() {
        let to_light = Vec3::new(-0.93, 0.30, -0.21).normalize();
        let center = Vec3::new(12.3, 6.0, -40.7);
        let (vp, c, texel, depth_scale) = fit_layer(to_light, center, 20.0, 2048);
        assert!((texel - 40.0 / 2048.0).abs() < 1e-6);
        assert!((depth_scale - 1.0 / (CASTER_REACH + 40.0)).abs() < 1e-9);
        // Sphere extremes stay inside clip xy; depth grows toward the light.
        for d in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z] {
            let p = vp.project_point3(c + d * 19.9);
            assert!(p.x.abs() <= 1.0 && p.y.abs() <= 1.0, "{p:?}");
            assert!(p.z > 0.0 && p.z < 1.0, "{p:?}");
        }
        let near_light = vp.project_point3(c + to_light * 10.0).z;
        let far_light = vp.project_point3(c - to_light * 10.0).z;
        assert!(near_light > far_light, "reverse-Z: closer to the light must have larger depth");
        // A caster far toward the light is still inside the depth range.
        assert!(vp.project_point3(c + to_light * (CASTER_REACH - 1.0)).z < 1.0);
    }

    #[test]
    fn world_layer_invalidates_on_reset_history_and_caster_jump() {
        // reset_history copies the current matrix into the previous one; a static camera must not look like a cut.
        let cur = Mat4::from_translation(Vec3::new(100.0, 20.0, -50.0));
        let other = Mat4::from_translation(Vec3::new(0.0, 20.0, -50.0));
        assert!(history_was_reset(&cur, &cur, Some(other)), "camera cut with reset_history must invalidate");
        assert!(!history_was_reset(&other, &cur, Some(other)), "normal camera motion is not a reset");
        assert!(!history_was_reset(&cur, &cur, Some(cur)), "static camera with matching history is not a reset");
        assert!(!history_was_reset(&cur, &cur, None), "first frame has nothing to invalidate");

        // The world layer is due on a caster bounding-box jump, a radius change, or after a reset cleared valid.
        let center = Vec3::new(64.0, 0.0, -128.0);
        let radius = 320.0f32;
        assert!(!world_layer_due(true, 100, 110, center, radius, center, radius), "stable layer stays cached");
        assert!(world_layer_due(true, 100, 130, center, radius, center, radius), "periodic refresh");
        let jumped = center + Vec3::new(0.04 * radius, 0.0, 0.0);
        assert!(world_layer_due(true, 100, 101, center, radius, jumped, radius), "caster centre jump invalidates WORLD_SLOT");
        assert!(world_layer_due(true, 100, 101, center, radius, center, radius + 1.0), "caster radius jump invalidates WORLD_SLOT");
        // A reset_history cut marks every layer invalid, including WORLD_SLOT.
        let mut layers = [Layer::default(); MAX_CASCADES + 1];
        for l in &mut layers {
            l.valid = true;
            l.last_frame = 100;
        }
        if history_was_reset(&cur, &cur, Some(other)) {
            for l in &mut layers {
                l.valid = false;
            }
        }
        let w = &layers[WORLD_SLOT];
        assert!(world_layer_due(w.valid, w.last_frame, 101, w.center, w.radius, w.center, w.radius), "reset must refresh world shadows");
    }

    #[test]
    fn snapping_makes_sub_texel_camera_motion_invisible() {
        let to_light = Vec3::new(0.4, 0.5, 0.3).normalize();
        let (right, up, _) = light_basis(to_light);
        let base = Vec3::new(3.0, 1.0, -7.0);
        let (vp0, c0, texel, _) = fit_layer(to_light, base, 16.0, 1024);
        // Moving the centre along the light direction, or by less than a texel sideways within the same grid
        // cell, must not move the map in light-space xy.
        let (vp1, c1, _, _) = fit_layer(to_light, base + to_light * 0.37, 16.0, 1024);
        assert!(((c1 - c0).dot(right)).abs() < 1e-4 && ((c1 - c0).dot(up)).abs() < 1e-4);
        let world = Vec3::new(5.0, 0.0, -9.0);
        let (a, b) = (vp0.project_point3(world), vp1.project_point3(world));
        assert!((a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5);
        // A whole-texel sideways move shifts the map by exactly one texel.
        let (_, c2, _, _) = fit_layer(to_light, base + right * texel * 3.0, 16.0, 1024);
        let shift = (c2 - c0).dot(right) / texel;
        assert!((shift - shift.round()).abs() < 1e-3 && (shift.round() - 3.0).abs() <= 1.0, "shift {shift}");
    }
}
