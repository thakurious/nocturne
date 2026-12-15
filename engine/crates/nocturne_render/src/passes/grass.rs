//! GPU toroidal Bézier grass pass (wave 5 W5-8).
//!
//! Follows the Blueprint Bin guide `grass-rendering--brunosimon-folio-2025` and the Ghost of Tsushima curved
//! blade technique: a persistent static instance buffer of `grid_n * grid_n` jittered XZ anchors is generated
//! once (rebuilt only when `grid_n` or `radius_m` changes), and the vertex shader wraps every anchor around the
//! camera XZ centre with a floor-based toroidal period `S = 2 * radius_m`. Camera movement therefore costs one
//! small uniform write and never uploads or reallocates vertices.
//!
//! Each blade is a 5-vertex, 3-triangle curved tapered ribbon (base-L, base-R, mid-L, mid-R, tip) drawn with
//! `draw_indexed(0..9, 0, 0..blade_count)`. It reads ground height / density / blade size and linear base / tip
//! colour / wind bend from the small `GrassPatchData` textures (re-uploaded only when `revision` or the patch
//! identity changes), lights with the same globals and shadow map as `forward.wgsl`, and writes exact TAA
//! velocity into the velocity target alongside the HDR colour and reverse-Z depth.

use super::*;
use crate::shader;
use crate::targets::{DEPTH_FORMAT, HDR_FORMAT, VELOCITY_FORMAT};
use crate::types::GrassPatchData;
use bytemuck::{Pod, Zeroable};
use nocturne_core::Rng;

/// Persistent anchor stride: `[anchor_x, anchor_z, rand_h, rand_yaw]`.
const ANCHOR_STRIDE: u64 = 16;
const ANCHOR_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x4];

/// Blade triangles over local vertices 0=base-L, 1=base-R, 2=mid-L, 3=mid-R, 4=tip.
const BLADE_INDICES: [u16; 9] = [0, 1, 3, 0, 3, 2, 2, 3, 4];

/// The exact toroidal wrap used by `grass.wgsl`: floor-based modulo so negative coordinates wrap correctly.
/// Anchors are stored in `[-S/2, S/2)` around the origin; moving `center` keeps them world-locked until the
/// moving half-open window boundary crosses one, when it jumps by `S`.
pub fn wrap_toroidal(anchor: [f32; 2], center: [f32; 2], side: f32) -> [f32; 2] {
    if !side.is_finite() || side <= 0.0 {
        return anchor;
    }
    let rel = [anchor[0] - center[0] + 0.5 * side, anchor[1] - center[1] + 0.5 * side];
    [
        center[0] + (rel[0] - (rel[0] / side).floor() * side) - 0.5 * side,
        center[1] + (rel[1] - (rel[1] / side).floor() * side) - 0.5 * side,
    ]
}

/// Generate the persistent jittered anchor buffer for a `grid_n x grid_n` toroidal grid of side `2 * radius`.
/// Cell origin is `(-S/2 + i * d0, -S/2 + j * d0)` with independent jitter in `[0, d0)` per axis, plus
/// independent height and yaw randoms. Deterministic: same grid / radius gives the same anchors every run.
pub fn build_anchors(grid_n: u32, radius_m: f32) -> Vec<[f32; 4]> {
    let n = grid_n.clamp(32, 320);
    let side = 2.0 * radius_m;
    let d0 = side / n as f32;
    let mut rng = Rng::new(0x9E37_79B9_51A7_2025);
    let mut anchors = Vec::with_capacity((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            let ax = -0.5 * side + i as f32 * d0 + rng.f32() * d0;
            let az = -0.5 * side + j as f32 * d0 + rng.f32() * d0;
            let rand_h = rng.f32();
            let rand_yaw = rng.f32();
            anchors.push([ax, az, rand_h, rand_yaw]);
        }
    }
    anchors
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct GrassUniforms {
    center_radius: [f32; 4], // xy centre XZ, z radius, w side S = 2 * radius
    map: [f32; 4],           // xy patch origin XZ, z span_m, w 1 / span_m
    params: [f32; 4],        // x grid_n, y blade count
}

struct PatchTextures {
    map_size: u32,
    height_density: wgpu::Texture,
    height_view: wgpu::TextureView,
    color_wind: wgpu::Texture,
    color_view: wgpu::TextureView,
    tip_color: wgpu::Texture,
    tip_view: wgpu::TextureView,
}

pub struct GrassPass {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    anchors: Option<wgpu::Buffer>,
    anchor_grid_n: u32,
    anchor_radius: f32,
    patch: Option<PatchTextures>,
    patch_bg: Option<wgpu::BindGroup>,
    patch_key: Option<(u32, u64, usize)>,
    last_uniform: Option<GrassUniforms>,
    /// Diagnostics (used by tests): times the static anchor buffer was rebuilt / patch textures uploaded / draws recorded.
    pub anchor_rebuilds: u64,
    pub patch_uploads: u64,
    pub draws: u64,
}

fn patch_texture(device: &wgpu::Device, label: &str, size: u32, format: wgpu::TextureFormat) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

/// Upload `size` x `size` RGBA texels, padding rows to the 256-byte staging alignment `write_texture` requires.
fn upload_patch_rows(queue: &wgpu::Queue, tex: &wgpu::Texture, size: u32, bytes_per_texel: usize, data: &[u8]) {
    let row = size as usize * bytes_per_texel;
    let aligned = row.next_multiple_of(256);
    let layout = |bpr: usize| wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr as u32), rows_per_image: Some(size) };
    let extent = wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 };
    if aligned == row {
        queue.write_texture(tex.as_image_copy(), data, layout(row), extent);
    } else {
        let mut padded = vec![0u8; aligned * size as usize];
        for y in 0..size as usize {
            padded[y * aligned..y * aligned + row].copy_from_slice(&data[y * row..(y + 1) * row]);
        }
        queue.write_texture(tex.as_image_copy(), &padded, layout(aligned), extent);
    }
}

fn make_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let vf = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
    let tex = |binding, filterable| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vf,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bgl grass patch (group 3)"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: vf,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            // Rgba32Float is sampled with manual textureLoad bilinear filtering, so it is unfilterable.
            tex(1, false),
            tex(2, true),
            tex(3, true),
        ],
    })
}

impl GrassPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let module = shader::module(device, "grass.wgsl", shader::NO_DEFINES);
        let bgl = make_bgl(device);
        let pipeline_layout = layouts.pipeline_layout(device, "grass", true, true, false, Some(&bgl));
        let vertex_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: ANCHOR_STRIDE,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ANCHOR_ATTRS,
        })];
        let targets = [color_target(HDR_FORMAT, None), color_target(VELOCITY_FORMAT, None)];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grass"),
            layout: Some(&pipeline_layout),
            vertex: mesh_vertex_state(&module, &vertex_buffers),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                // Thin two-sided blades: no back-face culling so twisting / edge-on blades stay visible.
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_state(DEPTH_FORMAT, true, wgpu::CompareFunction::Greater)),
            multisample: Default::default(),
            fragment: Some(fragment_state(&module, "fs_main", &targets)),
            multiview_mask: None,
            cache: None,
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("grass uniforms"),
            size: std::mem::size_of::<GrassUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        use wgpu::util::DeviceExt;
        let index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grass blade indices"),
            contents: bytemuck::cast_slice(&BLADE_INDICES),
            usage: wgpu::BufferUsages::INDEX,
        });
        Self {
            pipeline,
            bgl,
            uniform_buf,
            index_buf,
            anchors: None,
            anchor_grid_n: 0,
            anchor_radius: 0.0,
            patch: None,
            patch_bg: None,
            patch_key: None,
            last_uniform: None,
            anchor_rebuilds: 0,
            patch_uploads: 0,
            draws: 0,
        }
    }

    fn ensure_anchors(&mut self, device: &wgpu::Device, grid_n: u32, radius_m: f32) {
        let rebuild = self.anchors.is_none() || self.anchor_grid_n != grid_n || (self.anchor_radius - radius_m).abs() > 1e-5;
        if !rebuild {
            return;
        }
        let anchors = build_anchors(grid_n, radius_m);
        use wgpu::util::DeviceExt;
        self.anchors = Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grass anchors"),
            contents: bytemuck::cast_slice(&anchors),
            usage: wgpu::BufferUsages::VERTEX,
        }));
        self.anchor_grid_n = grid_n;
        self.anchor_radius = radius_m;
        self.anchor_rebuilds += 1;
    }

    /// Upload the three grass data textures only when the patch identity / size / revision changed.
    fn ensure_patch(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, patch: &GrassPatchData, ptr_key: usize) -> bool {
        let size = patch.map_size;
        if size == 0 || !size.is_power_of_two() || size > 2048 || !patch.span_m.is_finite() || patch.span_m <= 0.0 {
            return false;
        }
        let n = (size as usize).saturating_mul(size as usize);
        if patch.height_density.len() < n || patch.color_wind.len() < n || patch.tip_color.len() < n {
            return false;
        }
        let key = (size, patch.revision, ptr_key);
        if self.patch_key == Some(key) && self.patch_bg.is_some() {
            return true;
        }
        let need_alloc = self.patch.as_ref().map_or(true, |p| p.map_size != size);
        if need_alloc {
            let (hd_t, hd_v) = patch_texture(device, "grass height_density", size, wgpu::TextureFormat::Rgba32Float);
            let (cw_t, cw_v) = patch_texture(device, "grass color_wind", size, wgpu::TextureFormat::Rgba8Unorm);
            let (tip_t, tip_v) = patch_texture(device, "grass tip_color", size, wgpu::TextureFormat::Rgba8Unorm);
            self.patch = Some(PatchTextures {
                map_size: size,
                height_density: hd_t,
                height_view: hd_v,
                color_wind: cw_t,
                color_view: cw_v,
                tip_color: tip_t,
                tip_view: tip_v,
            });
        }
        let p = self.patch.as_ref().expect("patch textures allocated above");
        upload_patch_rows(queue, &p.height_density, size, 16, bytemuck::cast_slice(&patch.height_density[..n]));
        upload_patch_rows(queue, &p.color_wind, size, 4, bytemuck::cast_slice(&patch.color_wind[..n]));
        upload_patch_rows(queue, &p.tip_color, size, 4, bytemuck::cast_slice(&patch.tip_color[..n]));
        if need_alloc || self.patch_bg.is_none() {
            self.patch_bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("grass patch (group 3)"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.uniform_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&p.height_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&p.color_view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&p.tip_view) },
                ],
            }));
        }
        self.patch_key = Some(key);
        self.patch_uploads += 1;
        true
    }

    /// Draw the grass field into the current HDR colour + reverse-Z depth + velocity targets.
    /// `grass_lighting_bg` is group 1 with binding 10 (`prepass_depth`) pointing at `targets.depth_copy`, so the
    /// live depth attachment written by this pass is never sampled in the same render pass.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, grass_lighting_bg: &wgpu::BindGroup) {
        let Some(grass) = ctx.frame.grass else { return };
        if !grass.radius_m.is_finite() || grass.radius_m <= 0.0 {
            return;
        }
        let Some(patch) = grass.patch.as_deref() else { return };
        let radius_m = grass.radius_m;
        let grid_n = grass.grid_n.clamp(32, 320);
        self.ensure_anchors(ctx.device, grid_n, radius_m);
        let ptr_key = std::sync::Arc::as_ptr(grass.patch.as_ref().expect("patch present")) as usize;
        if !self.ensure_patch(ctx.device, ctx.queue, patch, ptr_key) {
            return;
        }
        let center = if grass.center_xz[0].is_finite() && grass.center_xz[1].is_finite() { grass.center_xz } else { [0.0, 0.0] };
        let uniforms = GrassUniforms {
            center_radius: [center[0], center[1], radius_m, 2.0 * radius_m],
            map: [patch.origin_xz[0], patch.origin_xz[1], patch.span_m, 1.0 / patch.span_m],
            params: [grid_n as f32, (grid_n * grid_n) as f32, 0.0, 0.0],
        };
        // Zero GPU uploads on frames where the centre and patch window did not change.
        if self.last_uniform != Some(uniforms) {
            ctx.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
            self.last_uniform = Some(uniforms);
        }

        // Refresh depth_copy so group 1's prepass_depth binding is legal while this pass writes live depth.
        let rs = ctx.targets.render_size;
        let extent = wgpu::Extent3d { width: rs.0, height: rs.1, depth_or_array_layers: 1 };
        enc.copy_texture_to_texture(ctx.targets.depth.texture.as_image_copy(), ctx.targets.depth_copy.texture.as_image_copy(), extent);

        let bg = self.patch_bg.as_ref().expect("patch bind group built above");
        let anchors = self.anchors.as_ref().expect("anchors built above");
        let blade_count = grid_n * grid_n;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("grass"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.hdr[0].view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                }),
                Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.velocity.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                }),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &ctx.targets.depth.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(1, grass_lighting_bg, &[]);
        pass.set_bind_group(3, bg, &[]);
        pass.set_vertex_buffer(0, anchors.slice(..));
        pass.set_index_buffer(self.index_buf.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(0..BLADE_INDICES.len() as u32, 0, 0..blade_count);
        drop(pass);
        ctx.counters.draw_calls += 1;
        ctx.counters.triangles += 3 * blade_count as u64;
        ctx.counters.instances += blade_count as u64;
        self.draws += 1;
    }
}

/// Serialise GPU tests in the crate's unit-test binary (Mesa crashes with concurrent devices).
#[cfg(test)]
pub(crate) static GPU_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    }

    #[test]
    fn toroidal_wrap_matches_blueprint_bin_fixture() {
        // brunosimon/folio-2025 fixture: S = 40, centre (-2, 3), anchor (19, -19) -> (-21, 21).
        assert!(close(wrap_toroidal([19.0, -19.0], [-2.0, 3.0], 40.0), [-21.0, 21.0]), "{:?}", wrap_toroidal([19.0, -19.0], [-2.0, 3.0], 40.0));
        // Centre zero: +20 and -20 both map to -20 (half-open [-S/2, S/2)).
        assert!(close(wrap_toroidal([20.0, 20.0], [0.0, 0.0], 40.0), [-20.0, -20.0]));
        assert!(close(wrap_toroidal([-20.0, -20.0], [0.0, 0.0], 40.0), [-20.0, -20.0]));
        // -21 wraps across negative coordinates to +19 (floor-based modulo, not signed remainder).
        assert!(close(wrap_toroidal([-21.0, -21.0], [0.0, 0.0], 40.0), [19.0, 19.0]));
        // Interior anchors are unchanged at centre zero.
        assert!(close(wrap_toroidal([5.0, -7.0], [0.0, 0.0], 40.0), [5.0, -7.0]));
    }

    #[test]
    fn anchor_grid_is_deterministic_and_inside_the_torus() {
        let a = build_anchors(64, 20.0);
        assert_eq!(a.len(), 64 * 64);
        assert_eq!(a, build_anchors(64, 20.0));
        for p in &a {
            assert!(p[0] >= -20.0 && p[0] < 20.0 && p[1] >= -20.0 && p[1] < 20.0, "{p:?}");
            assert!(p[2] >= 0.0 && p[2] <= 1.0 && p[3] >= 0.0 && p[3] <= 1.0);
        }
    }
}
