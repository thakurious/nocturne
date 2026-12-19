//! GPU resource tables: the mesh pool (one shared vertex + index buffer), the material table (storage buffer),
//! and the three shared 2D-array material textures (albedo sRGB, normal, ORM) with CPU-generated mip chains.
//!
//! Guide: `multi-draw-batching--mrdoob-three-js` (pack unique meshes into shared buffers with per-mesh
//! first-index/base-vertex records and cached bounds; draw order and instance->material lookup are separate).
//!
//! Vertex layout (40 bytes): position f32x3 | normal snorm16x4 (w unused) | tangent snorm16x4 (w = bitangent sign) |
//! uv f32x2 | colour unorm8x4 (rgb tint / terrain weights, a = AO or wind weight).

use crate::renderer::Renderer;
use crate::types::{MaterialDesc, MaterialId, MaterialKind, MeshId};
use glam::Vec3;
use nocturne_core::{Aabb, MeshData, TextureData};
use std::sync::{Arc, Mutex};

pub const VERTEX_STRIDE: u64 = 40;
/// Capacity of the material storage buffer (entries).
pub const MAX_MATERIALS: usize = 256;

/// CPU-side material properties the cull/batch step needs to pick a pipeline variant.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialStyle {
    pub alpha_cutoff: Option<f32>,
    pub double_sided: bool,
}

// `Renderer::new` constructs the mesh pool and the material table as separate objects (renderer.rs is shared
// with other owners), so the pool hands its shared style vector to the table created right after it on the same
// thread. The table fills it as materials are created and culling reads it through the pool.
thread_local! {
    static PENDING_POOL_STYLES: std::cell::RefCell<Option<Arc<Mutex<Vec<MaterialStyle>>>>> = const { std::cell::RefCell::new(None) };
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [i16; 4],
    pub tangent: [i16; 4],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

fn snorm16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}
fn unorm8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Snorm16x4, 2 => Snorm16x4, 3 => Float32x2, 4 => Unorm8x4
    ];
    wgpu::VertexBufferLayout { array_stride: VERTEX_STRIDE, step_mode: wgpu::VertexStepMode::Vertex, attributes: &ATTRS }
}

pub const MAX_LODS: usize = 4;

/// One level of detail inside the shared pool.
#[derive(Clone, Copy, Debug, Default)]
pub struct LodRange {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    /// Vertex slots allocated for this level at upload; `update_in_place` may not exceed it.
    pub vertex_cap: u32,
    /// Index slots allocated for this level at upload; `update_in_place` may not exceed it.
    pub index_cap: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct MeshRecord {
    /// LOD 0 is the full-detail mesh.
    pub lods: [LodRange; MAX_LODS],
    pub lod_count: u32,
    /// Object-space surface error of each level against LOD 0 (`lod::lod_errors`); `[0] == 0`, non-decreasing.
    pub lod_error: [f32; MAX_LODS],
    pub bounds: Aabb,
    /// Bounding sphere in mesh space (centre of the AABB, exact max distance).
    pub center: Vec3,
    pub radius: f32,
}

pub struct MeshPool {
    pub vbuf: wgpu::Buffer,
    pub ibuf: wgpu::Buffer,
    vcap: u64,
    icap: u64,
    vcount: u64,
    icount: u64,
    pub meshes: Vec<MeshRecord>,
    /// Shared with the material table (see `PENDING_POOL_STYLES`), indexed by material id.
    pub styles: Arc<Mutex<Vec<MaterialStyle>>>,
}

impl MeshPool {
    pub fn new(device: &wgpu::Device) -> Self {
        let vcap = 1 << 18;
        let icap = 1 << 20;
        let styles = Arc::new(Mutex::new(Vec::new()));
        PENDING_POOL_STYLES.with(|p| *p.borrow_mut() = Some(styles.clone()));
        Self { vbuf: Self::vb(device, vcap), ibuf: Self::ib(device, icap), vcap, icap, vcount: 0, icount: 0, meshes: Vec::new(), styles }
    }

    /// Style of a material id; unknown ids use the opaque one-sided default.
    pub fn material_style(&self, material: u32) -> MaterialStyle {
        self.styles.lock().unwrap_or_else(|e| e.into_inner()).get(material as usize).copied().unwrap_or_default()
    }
    fn vb(device: &wgpu::Device, verts: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh pool vertices"),
            size: verts * VERTEX_STRIDE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }
    fn ib(device: &wgpu::Device, idx: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh pool indices"),
            size: idx * 4,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    pub fn get(&self, id: MeshId) -> Option<&MeshRecord> {
        self.meshes.get(id.0 as usize)
    }

    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshData) -> MeshId {
        self.upload_lods(device, queue, &[mesh])
    }

    /// Upload up to `MAX_LODS` levels (LOD 0 first). Bounds come from LOD 0. Extra levels are ignored.
    pub fn upload_lods(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lods: &[&MeshData]) -> MeshId {
        let mut rec = MeshRecord { lods: [LodRange::default(); MAX_LODS], lod_count: 0, lod_error: [0.0; MAX_LODS], bounds: Aabb::new(Vec3::ZERO, Vec3::ZERO), center: Vec3::ZERO, radius: 0.0 };
        for (k, mesh) in lods.iter().take(MAX_LODS).enumerate() {
            let (range, bounds, center, radius) = self.upload_level(device, queue, mesh);
            rec.lods[k] = range;
            if k == 0 {
                rec.bounds = bounds;
                rec.center = center;
                rec.radius = radius;
            }
            rec.lod_count += 1;
        }
        if rec.lod_count == 0 {
            rec.lod_count = 1;
        }
        if lods.len() > 1 {
            for (k, e) in crate::lod::lod_errors(&lods[..lods.len().min(MAX_LODS)]).into_iter().enumerate() {
                rec.lod_error[k] = e;
            }
        }
        self.meshes.push(rec);
        MeshId(self.meshes.len() as u32 - 1)
    }

    fn upload_level(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshData) -> (LodRange, Aabb, Vec3, f32) {
        let (verts, indices, bounds, center, radius) = pack_mesh(mesh);
        let n = verts.len();
        self.ensure_capacity(device, queue, n as u64, indices.len() as u64);
        queue.write_buffer(&self.vbuf, self.vcount * VERTEX_STRIDE, bytemuck::cast_slice(&verts));
        queue.write_buffer(&self.ibuf, self.icount * 4, bytemuck::cast_slice(&indices));
        let range = LodRange {
            first_index: self.icount as u32,
            index_count: indices.len() as u32,
            base_vertex: self.vcount as i32,
            vertex_cap: n as u32,
            index_cap: indices.len() as u32,
        };
        self.vcount += n as u64;
        self.icount += indices.len() as u64;
        (range, bounds, center, radius)
    }

    /// Overwrite an existing mesh's LOD 0 slots in place without growing the buffers or changing its `MeshId`.
    /// Returns `Err` (leaving the mesh untouched) when the new mesh needs more vertices or indices than its
    /// upload-time slot, so neighbouring meshes in the shared buffers are never overwritten.
    pub fn update_in_place(&mut self, queue: &wgpu::Queue, id: MeshId, mesh: &MeshData) -> Result<(), String> {
        let rec = self.meshes.get_mut(id.0 as usize).ok_or_else(|| format!("update_mesh: invalid MeshId({})", id.0))?;
        let (verts, indices, bounds, center, radius) = pack_mesh(mesh);
        let (nv, ni) = (verts.len() as u32, indices.len() as u32);
        let range = &mut rec.lods[0];
        if nv > range.vertex_cap || ni > range.index_cap {
            return Err(format!(
                "update_mesh: mesh needs {nv} vertices / {ni} indices, slot MeshId({}) holds {} / {}",
                id.0, range.vertex_cap, range.index_cap
            ));
        }
        if range.base_vertex < 0 {
            return Err(format!("update_mesh: MeshId({}) has a negative base vertex", id.0));
        }
        if !verts.is_empty() {
            queue.write_buffer(&self.vbuf, range.base_vertex as u64 * VERTEX_STRIDE, bytemuck::cast_slice(&verts));
        }
        if !indices.is_empty() {
            queue.write_buffer(&self.ibuf, range.first_index as u64 * 4, bytemuck::cast_slice(&indices));
        }
        range.index_count = ni;
        rec.bounds = bounds;
        rec.center = center;
        rec.radius = radius;
        Ok(())
    }

    fn ensure_capacity(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, add_v: u64, add_i: u64) {
        let (mut nv, mut ni) = (self.vcap, self.icap);
        while self.vcount + add_v > nv {
            nv *= 2;
        }
        while self.icount + add_i > ni {
            ni *= 2;
        }
        if nv == self.vcap && ni == self.icap {
            return;
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("mesh pool grow") });
        if nv != self.vcap {
            let b = Self::vb(device, nv);
            enc.copy_buffer_to_buffer(&self.vbuf, 0, &b, 0, self.vcount * VERTEX_STRIDE);
            self.vbuf = b;
            self.vcap = nv;
        }
        if ni != self.icap {
            let b = Self::ib(device, ni);
            enc.copy_buffer_to_buffer(&self.ibuf, 0, &b, 0, self.icount * 4);
            self.ibuf = b;
            self.icap = ni;
        }
        queue.submit([enc.finish()]);
    }
}

/// Counters for a [`DynamicMeshPool`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DynamicMeshPoolStats {
    /// Slots created with `Renderer::upload_mesh`.
    pub allocated: u64,
    /// Successful in-place updates of an existing slot (`Renderer::update_mesh`).
    pub reused: u64,
    /// Slots returned to a free-list by `release` or a bucket/capacity fallback.
    pub released: u64,
    /// Slots currently waiting in every bucket's free-list.
    pub free_slots: usize,
}

/// Zero-leak per-bucket GPU mesh slot pool for streaming content (terrain LODs, impostors, chunks).
///
/// Each bucket keeps its own free-list (for example one per LOD level): a replacement for the same bucket is
/// written in place, a tile that changes bucket returns its old slot to the old bucket's list, and a new slot
/// is allocated only when the bucket has none free. Generic over the caller's index: the pool does not know
/// what a bucket means.
pub struct DynamicMeshPool {
    free_slots: Vec<Vec<MeshId>>,
    allocated: u64,
    reused: u64,
    released: u64,
}

trait MeshSlotStore {
    fn update_slot(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), String>;
    fn upload_slot(&mut self, mesh: &MeshData) -> MeshId;
}

impl MeshSlotStore for Renderer {
    fn update_slot(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), String> {
        self.update_mesh(id, mesh)
    }
    fn upload_slot(&mut self, mesh: &MeshData) -> MeshId {
        self.upload_mesh(mesh)
    }
}

impl DynamicMeshPool {
    /// Create a pool with `bucket_count` independent free-lists (at least one).
    pub fn new(bucket_count: usize) -> Self {
        Self { free_slots: vec![Vec::new(); bucket_count.max(1)], allocated: 0, reused: 0, released: 0 }
    }

    fn bucket_index(&self, bucket: usize) -> usize {
        bucket.min(self.free_slots.len().saturating_sub(1))
    }

    fn return_slot(&mut self, bucket: usize, id: MeshId) {
        let b = self.bucket_index(bucket);
        self.free_slots[b].push(id);
        self.released += 1;
    }

    /// Update `existing` in place when it belongs to `bucket`, otherwise recycle its slot and take one from
    /// `bucket`'s free-list (updating it in place), or upload a new mesh when the free-list is empty.
    pub fn acquire_or_update(&mut self, renderer: &mut Renderer, bucket: usize, existing: Option<(MeshId, usize)>, mesh: &MeshData) -> Result<MeshId, String> {
        self.acquire_or_update_with(renderer, bucket, existing, mesh)
    }

    fn acquire_or_update_with<S: MeshSlotStore>(&mut self, store: &mut S, bucket: usize, existing: Option<(MeshId, usize)>, mesh: &MeshData) -> Result<MeshId, String> {
        let b = self.bucket_index(bucket);
        if let Some((id, old_bucket)) = existing {
            if old_bucket == bucket {
                match store.update_slot(id, mesh) {
                    Ok(()) => {
                        self.reused += 1;
                        return Ok(id);
                    }
                    Err(_) => {
                        // The new mesh outgrew the slot: keep the slot in its free-list for a smaller mesh.
                        self.return_slot(old_bucket, id);
                    }
                }
            } else {
                // Bucket/LOD change: hand the old slot back to its own free-list before taking a new one.
                self.return_slot(old_bucket, id);
            }
        }
        while let Some(id) = self.free_slots[b].pop() {
            match store.update_slot(id, mesh) {
                Ok(()) => {
                    self.reused += 1;
                    return Ok(id);
                }
                Err(_) => {
                    // Keep the slot reusable for a later, smaller mesh than this bucket.
                    self.free_slots[b].push(id);
                    break;
                }
            }
        }
        self.allocated += 1;
        Ok(store.upload_slot(mesh))
    }

    /// Return a slot to `bucket`'s free-list (evicted tile, unloaded page).
    pub fn release(&mut self, bucket: usize, id: MeshId) {
        self.return_slot(bucket, id);
    }

    /// Pool counters: allocated, reused and released slot totals plus currently free slots.
    pub fn stats(&self) -> DynamicMeshPoolStats {
        DynamicMeshPoolStats {
            allocated: self.allocated,
            reused: self.reused,
            released: self.released,
            free_slots: self.free_slots.iter().map(Vec::len).sum(),
        }
    }
}

/// Convert a CPU `MeshData` into GPU vertices and cleaned triangle indices, with cached bounds and sphere.
pub(crate) fn pack_mesh(mesh: &MeshData) -> (Vec<Vertex>, Vec<u32>, Aabb, Vec3, f32) {
    let n = mesh.positions.len();
    // Defensive: drop triangles that reference missing vertices rather than crash the GPU.
    let mut indices: Vec<u32> = Vec::with_capacity(mesh.indices.len());
    for tri in mesh.indices.chunks_exact(3) {
        if tri.iter().all(|&i| (i as usize) < n) {
            indices.extend_from_slice(tri);
        }
    }
    if indices.len() != mesh.indices.len() {
        eprintln!("[nocturne_render] upload_mesh: dropped {} out-of-range indices", mesh.indices.len() - indices.len());
    }
    // Borrow the attribute arrays directly (missing entries use the same defaults as `MeshData::fill_missing`)
    // instead of cloning the whole mesh on every streaming upload.
    let mut verts = Vec::with_capacity(n);
    let mut bounds = Aabb::EMPTY;
    for i in 0..n {
        let p = mesh.positions[i];
        bounds.grow(Vec3::from_array(p));
        let nr = mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
        let t = mesh.tangents.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
        let uv = mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
        let c = mesh.colors.get(i).copied().unwrap_or([1.0, 1.0, 1.0, 1.0]);
        verts.push(Vertex {
            pos: p,
            normal: [snorm16(nr[0]), snorm16(nr[1]), snorm16(nr[2]), 0],
            tangent: [snorm16(t[0]), snorm16(t[1]), snorm16(t[2]), if t[3] < 0.0 { -32767 } else { 32767 }],
            uv,
            color: [unorm8(c[0]), unorm8(c[1]), unorm8(c[2]), unorm8(c[3])],
        });
    }
    if n == 0 {
        bounds = Aabb::new(Vec3::ZERO, Vec3::ZERO);
    }
    let center = bounds.center();
    let radius = mesh.positions.iter().map(|p| (Vec3::from_array(*p) - center).length()).fold(0.0f32, f32::max);
    (verts, indices, bounds, center, radius)
}

// ---------------------------------------------------------------------------------------------------------------
// Materials

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MaterialGpu {
    pub base_color: [f32; 4],
    /// rgb = emissive colour, w = clearcoat lobe weight 0..1 (packed into the unused alpha slot so the
    /// 96-byte GPU struct stays unchanged).
    pub emissive: [f32; 4],
    /// x roughness factor, y metallic factor, z uv_scale, w hero flag
    pub params: [f32; 4],
    /// x texture layer, y kind (0 standard, 1 terrain, 2 interior glass), z triplanar, w detail layer
    pub ids: [u32; 4],
    /// Terrain layer material ids (kind == 1) or packed f32 bits for InteriorGlass (kind == 2):
    /// x = room_depth, y = lit_ratio, z = mullion_width, w = clearcoat_roughness f32 bits.
    pub terrain: [u32; 4],
    /// x detail_scale, y detail_strength, z parallax height scale, w alpha cutoff
    pub detail: [f32; 4],
    /// x subsurface 0..1, y sheen 0..1, z sheen_roughness 0.08..1, w unused
    pub organic: [f32; 4],
    /// rgb subsurface transmission tint (linear), a unused
    pub organic_subsurface_color: [f32; 4],
    /// rgb sheen tint (linear), a unused
    pub organic_sheen_color: [f32; 4],
}

/// Material quality knobs as the shader reads them (`MatKnobs` in material_textures.wgsl), 64 bytes.
/// a = (detail 0|1, hex tiling, macro variation, dust), b = (skirt, ablate bits, 0, 0), c = (floor y, compound radius, skirt height, 0); d reserved.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MatKnobsGpu {
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 4],
    pub d: [f32; 4],
}

impl MatKnobsGpu {
    pub fn from_settings(m: &crate::settings::MaterialSettings) -> Self {
        let weathering = if m.weathering.is_finite() { m.weathering.clamp(0.0, 1.0) } else { 0.0 };
        Self { a: [m.detail as u32 as f32, m.hex_tiling, m.macro_variation, m.dust], b: [m.skirt, m.ablate as f32, 0.0, 0.0], c: [m.ground_y, m.ground_radius, m.skirt_height, 0.0], d: [crate::types::foliage_transmission_scale(), weathering, 0.0, 0.0] }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MipKind {
    Srgb,
    Normal,
    Linear,
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Bilinear resample of an RGBA8 image to `size` x `size` (clamp-to-edge). Used when a material's textures differ
/// from the shared array size.
pub fn resample_square(src: &TextureData, size: u32) -> Vec<u8> {
    if src.width == size && src.height == size {
        return src.pixels.clone();
    }
    let mut out = vec![0u8; (size * size * 4) as usize];
    let (sw, sh) = (src.width.max(1), src.height.max(1));
    for y in 0..size {
        let fy = ((y as f32 + 0.5) / size as f32 * sh as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = fy.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = fy - y0 as f32;
        for x in 0..size {
            let fx = ((x as f32 + 0.5) / size as f32 * sw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = fx.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = fx - x0 as f32;
            let (a, b, c, d) = (src.get(x0, y0), src.get(x1, y0), src.get(x0, y1), src.get(x1, y1));
            let o = ((y * size + x) * 4) as usize;
            for k in 0..4 {
                let top = a[k] as f32 * (1.0 - tx) + b[k] as f32 * tx;
                let bot = c[k] as f32 * (1.0 - tx) + d[k] as f32 * tx;
                out[o + k] = (top * (1.0 - ty) + bot * ty).round() as u8;
            }
        }
    }
    out
}

/// 2x2 box downsample. sRGB data is averaged in linear space; normal maps are averaged as vectors and renormalised.
pub fn downsample(src: &[u8], w: u32, h: u32, kind: MipKind) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    let lut: Vec<f32> = if kind == MipKind::Srgb { (0..256).map(|i| srgb_to_linear(i as f32 / 255.0)).collect() } else { Vec::new() };
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0.0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sx = (x * 2 + dx).min(w - 1);
                let sy = (y * 2 + dy).min(h - 1);
                let i = ((sy * w + sx) * 4) as usize;
                for k in 0..4 {
                    acc[k] += match kind {
                        MipKind::Srgb if k < 3 => lut[src[i + k] as usize],
                        MipKind::Normal if k < 3 => src[i + k] as f32 / 255.0 * 2.0 - 1.0,
                        _ => src[i + k] as f32 / 255.0,
                    };
                }
            }
            for a in &mut acc {
                *a *= 0.25;
            }
            let o = ((y * nw + x) * 4) as usize;
            match kind {
                MipKind::Srgb => {
                    for k in 0..3 {
                        out[o + k] = (linear_to_srgb(acc[k]) * 255.0).round() as u8;
                    }
                    out[o + 3] = (acc[3] * 255.0).round() as u8;
                }
                MipKind::Normal => {
                    let v = Vec3::new(acc[0], acc[1], acc[2]);
                    let v = if v.length_squared() > 1e-8 { v.normalize() } else { Vec3::Z };
                    for k in 0..3 {
                        out[o + k] = ((v[k] * 0.5 + 0.5) * 255.0).round() as u8;
                    }
                    out[o + 3] = (acc[3] * 255.0).round() as u8;
                }
                MipKind::Linear => {
                    for k in 0..4 {
                        out[o + k] = (acc[k] * 255.0).round() as u8;
                    }
                }
            }
        }
    }
    (out, nw, nh)
}

/// Full mip chain (level 0 = `base`, last = 1x1).
pub fn build_mips(base: Vec<u8>, size: u32, kind: MipKind) -> Vec<Vec<u8>> {
    let mut levels = vec![base];
    let (mut w, mut h) = (size, size);
    while w > 1 || h > 1 {
        let (d, nw, nh) = downsample(levels.last().unwrap(), w, h, kind);
        levels.push(d);
        w = nw;
        h = nh;
    }
    levels
}

/// Fraction of texels whose alpha passes `cutoff` (`alpha / 255 >= cutoff`).
fn passing_coverage(mip: &[u8], cutoff: f32) -> f32 {
    let n = mip.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let cutoff = cutoff.clamp(0.0, 1.0);
    let passing = mip.chunks_exact(4).filter(|p| p[3] as f32 / 255.0 >= cutoff).count();
    passing as f32 / n as f32
}

/// Scale the alpha channel of one mip level so its alpha-test coverage stays close to `target_coverage`.
///
/// Box-downsampling a cut-out mask averages opaque and transparent texels, pushing thin leaves below the
/// alpha cutoff at distance and making crowns thin out and strobe between mips. Ten binary-search steps
/// pick one scalar in `[0.5, 4.0]` (hardware alpha-to-coverage style boost) that best restores the base
/// level's passing fraction at `cutoff`. RGB is untouched.
pub fn preserve_alpha_coverage(mip: &mut [u8], target_coverage: f32, cutoff: f32) {
    let n = mip.len() / 4;
    if n == 0 {
        return;
    }
    let target = target_coverage.clamp(0.0, 1.0);
    let cutoff = cutoff.clamp(0.0, 1.0);
    let coverage_at = |scale: f32| -> f32 {
        let passing = mip
            .chunks_exact(4)
            .filter(|p| ((p[3] as f32 * scale).round().clamp(0.0, 255.0)) / 255.0 >= cutoff)
            .count();
        passing as f32 / n as f32
    };
    let (mut lo, mut hi) = (0.5f32, 4.0f32);
    let mut best_scale = 1.0f32;
    let mut best_err = f32::INFINITY;
    for _ in 0..10 {
        let mid = 0.5 * (lo + hi);
        let cov = coverage_at(mid);
        let err = (cov - target).abs();
        if err < best_err {
            best_err = err;
            best_scale = mid;
        }
        if cov < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    for p in mip.chunks_exact_mut(4) {
        let a = (p[3] as f32 * best_scale).round().clamp(0.0, 255.0);
        p[3] = a as u8;
    }
}

/// Mip chain for alpha-tested (cut-out) textures: every generated mip keeps the base level's fraction of
/// texels above `alpha_cutoff`, using [`preserve_alpha_coverage`]. Level 0 is returned untouched.
/// Opaque textures keep using [`build_mips`].
pub fn build_mips_cutout(base: Vec<u8>, size: u32, kind: MipKind, alpha_cutoff: f32) -> Vec<Vec<u8>> {
    let target = passing_coverage(&base, alpha_cutoff);
    let mut levels = build_mips(base, size, kind);
    for mip in levels.iter_mut().skip(1) {
        preserve_alpha_coverage(mip, target, alpha_cutoff);
    }
    levels
}

/// Texture formats of the three material arrays. Compressed: BC7 sRGB albedo, BC5 normal (x, y; z is rebuilt in
/// the shader), BC7 linear ORM + height. Plain (adapter without BC support): RGBA8 for all three; the shader
/// still rebuilds the normal's z from x, y so both layouts share one shader.
#[derive(Clone, Copy, Debug)]
pub struct MapFormats {
    pub albedo: wgpu::TextureFormat,
    pub normal: wgpu::TextureFormat,
    pub orm: wgpu::TextureFormat,
}

impl MapFormats {
    pub fn compressed() -> Self {
        Self { albedo: wgpu::TextureFormat::Bc7RgbaUnormSrgb, normal: wgpu::TextureFormat::Bc5RgUnorm, orm: wgpu::TextureFormat::Bc7RgbaUnorm }
    }
    pub fn plain() -> Self {
        Self { albedo: wgpu::TextureFormat::Rgba8UnormSrgb, normal: wgpu::TextureFormat::Rgba8Unorm, orm: wgpu::TextureFormat::Rgba8Unorm }
    }
}

/// Bytes of one mip level of `fmt` (block-padded).
fn level_bytes_of(fmt: wgpu::TextureFormat, w: u32, h: u32) -> u64 {
    let (bw, bh) = fmt.block_dimensions();
    let bs = fmt.block_copy_size(None).unwrap_or(4) as u64;
    (w.div_ceil(bw) as u64) * (h.div_ceil(bh) as u64) * bs
}

/// Bytes of a full mip chain for `layers` array layers.
fn chain_bytes_of(fmt: wgpu::TextureFormat, size: u32, layers: u32) -> u64 {
    (0..size.ilog2() + 1).map(|l| level_bytes_of(fmt, (size >> l).max(1), (size >> l).max(1))).sum::<u64>() * layers as u64
}

/// What the material textures cost and how they were produced (reported by the lab).
#[derive(Clone, Copy, Debug, Default)]
pub struct TextureStats {
    /// Bytes allocated for the three arrays (all layers, all mips).
    pub vram_bytes: u64,
    /// Bytes the same layers would take as RGBA8 with mips (3 maps), for the compression ratio.
    pub rgba8_equivalent_bytes: u64,
    pub layers_used: u32,
    pub layers_allocated: u32,
    pub cache: crate::bcn::CacheStats,
    /// Wall time spent in `create_material` texture work (mips + encode/cache + upload), seconds.
    pub create_secs: f32,
    /// Second (hero) array set for imported textures: bytes allocated, edge length, layers in use.
    pub hero_vram_bytes: u64,
    pub hero_size: u32,
    pub hero_layers: u32,
}

struct ArrayTextures {
    size: u32,
    cap: u32,
    albedo: wgpu::Texture,
    normal: wgpu::Texture,
    orm: wgpu::Texture,
}

/// A material made from imported assets (OWNER: game shell, wave 3). Textures may have ANY size (square or not) and any
/// subset may be missing. Parts with at least one texture are "hero" materials: their textures live in a second set of
/// arrays (`hero_*`, bindings 6 to 8 of group 2) whose edge length follows the first hero texture set (up to 2048),
/// so a 2048 px weapon texture is not resampled down to the 512 px tiling arrays (a first-person weapon fills a
/// large part of the screen). Materials with no texture at all are factor-only: they share one flat layer of the
/// normal arrays and are shaded from the factors alone.
/// Factors multiply the textures like glTF: pass roughness = metallic = 1 when an ORM texture carries the real values.
pub struct ImportedMaterialDesc<'a> {
    pub albedo: Option<&'a TextureData>,
    pub normal: Option<&'a TextureData>,
    pub orm: Option<&'a TextureData>,
    /// Linear RGBA factor on the albedo.
    pub base_color: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: [f32; 3],
    /// Alpha-test cutoff: `Some(c)` draws cut-out; `None` keeps the opaque path.
    pub alpha_cutoff: Option<f32>,
    /// Draw both faces.
    pub double_sided: bool,
    /// Secondary top dielectric clearcoat lobe weight `0.0..=1.0` (`0.0` = off).
    pub clearcoat: f32,
    /// Perceptual roughness of the clearcoat lobe, clamped `0.04..=1.0` (default 0.08).
    pub clearcoat_roughness: f32,
}

impl<'a> ImportedMaterialDesc<'a> {
    pub fn factors(base_color: [f32; 4], roughness: f32, metallic: f32) -> Self {
        Self {
            albedo: None,
            normal: None,
            orm: None,
            base_color,
            roughness,
            metallic,
            emissive: [0.0; 3],
            alpha_cutoff: None,
            double_sided: false,
            clearcoat: 0.0,
            clearcoat_roughness: 0.08,
        }
    }
}

fn array_texture(device: &wgpu::Device, label: &str, size: u32, mips: u32, layers: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: layers },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    })
}

fn array_view(t: &wgpu::Texture) -> wgpu::TextureView {
    t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() })
}

/// Upload one mip level (already encoded in `fmt`) of one array layer. Compressed small mips are padded to a
/// whole block, which is what wgpu requires for the copy extent.
fn write_level(queue: &wgpu::Queue, tex: &wgpu::Texture, fmt: wgpu::TextureFormat, level: u32, layer: u32, w: u32, h: u32, data: &[u8]) {
    let (bw, bh) = fmt.block_dimensions();
    let bs = fmt.block_copy_size(None).unwrap_or(4);
    let (pw, ph) = (w.div_ceil(bw) * bw, h.div_ceil(bh) * bh);
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: level, origin: wgpu::Origin3d { x: 0, y: 0, z: layer }, aspect: wgpu::TextureAspect::All },
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pw / bw * bs), rows_per_image: Some(ph / bh) },
        wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 },
    );
}

fn make_sampler(device: &wgpu::Device, anisotropy: u16, mip_skip: u32) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("material sampler (trilinear, anisotropic)"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        lod_min_clamp: mip_skip as f32,
        anisotropy_clamp: anisotropy.clamp(1, 16),
        ..Default::default()
    })
}


/// Tileable fine-grain detail: returns (normal RGBA8, orm RGBA8) where orm.g = roughness offset (0.5 neutral).
pub fn make_detail(size: u32) -> (Vec<u8>, Vec<u8>) {
    let gen = size.min(1024);
    let n = gen as usize;
    let hash = |x: i32, y: i32, o: u32| -> f32 {
        let mut h = (x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841) ^ o.wrapping_mul(0xcb1ab31f);
        h ^= h >> 13;
        h = h.wrapping_mul(0x85ebca6b);
        h ^= h >> 16;
        (h & 0xffffff) as f32 / 16777216.0
    };
    let noise = |u: f32, v: f32, period: i32, o: u32| -> f32 {
        let (x, y) = (u * period as f32, v * period as f32);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
        let at = |dx: i32, dy: i32| hash((x0 as i32 + dx).rem_euclid(period), (y0 as i32 + dy).rem_euclid(period), o);
        let a = at(0, 0) * (1.0 - sx) + at(1, 0) * sx;
        let b = at(0, 1) * (1.0 - sx) + at(1, 1) * sx;
        a * (1.0 - sy) + b * sy
    };
    let mut h = vec![0.0f32; n * n];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            // Fine grain: octaves from period 32 up to 256 cells.
            let mut s = 0.0;
            let mut amp = 0.5;
            let mut norm = 0.0;
            for o in 0..4 {
                s += amp * noise(u, v, 32 << o, 11 + o as u32);
                norm += amp;
                amp *= 0.55;
            }
            h[y * n + x] = s / norm;
        }
    }
    let at = |x: i32, y: i32| h[(y.rem_euclid(n as i32) as usize) * n + x.rem_euclid(n as i32) as usize];
    let mut normal = vec![0u8; n * n * 4];
    let mut orm = vec![0u8; n * n * 4];
    let enc = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for y in 0..n as i32 {
        for x in 0..n as i32 {
            let dx = at(x + 1, y) - at(x - 1, y);
            let dy_up = at(x, y - 1) - at(x, y + 1);
            let nv = Vec3::new(-dx * 6.0, -dy_up * 6.0, 1.0).normalize();
            let i = ((y as usize) * n + x as usize) * 4;
            normal[i..i + 4].copy_from_slice(&[enc(nv.x * 0.5 + 0.5), enc(nv.y * 0.5 + 0.5), enc(nv.z * 0.5 + 0.5), 255]);
            orm[i..i + 4].copy_from_slice(&[255, enc(at(x, y)), 0, 128]);
        }
    }
    if gen != size {
        let wrap = |d: Vec<u8>| resample_square(&TextureData { width: gen, height: gen, kind: nocturne_core::TextureKind::Linear, pixels: d }, size);
        return (wrap(normal), wrap(orm));
    }
    (normal, orm)
}


/// Tileable RGBA8 noise atlas for the world-space overlays: R = 4 cells per tile (coarse clouds), G = 8, B = 24 (speckle),
/// A = 12; each channel is 2 to 3 octaves of tileable value noise, centred on 0.5 with a spread that survives bilinear
/// filtering. Deterministic (hash of lattice coordinates), `size` x `size`.
pub fn make_grunge(size: u32) -> Vec<u8> {
    let n = size as usize;
    let hash = |x: i32, y: i32, c: u32| -> f32 {
        let mut h = (x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841) ^ c.wrapping_mul(0xcb1ab31f) ^ 0x9e3779b9;
        h ^= h >> 15;
        h = h.wrapping_mul(0x2c1b3c6d);
        h ^= h >> 12;
        h = h.wrapping_mul(0x297a2d39);
        h ^= h >> 15;
        (h & 0xffffff) as f32 / 16777216.0
    };
    let noise = |u: f32, v: f32, period: i32, c: u32| -> f32 {
        let (x, y) = (u * period as f32, v * period as f32);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
        let at = |dx: i32, dy: i32| hash((x0 as i32 + dx).rem_euclid(period), (y0 as i32 + dy).rem_euclid(period), c);
        let a = at(0, 0) * (1.0 - sx) + at(1, 0) * sx;
        let b = at(0, 1) * (1.0 - sx) + at(1, 1) * sx;
        a * (1.0 - sy) + b * sy
    };
    let bases = [4i32, 8, 24, 12];
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            for (c, &base) in bases.iter().enumerate() {
                let (mut s, mut amp, mut norm) = (0.0, 0.55, 0.0);
                for o in 0..3 {
                    s += amp * noise(u, v, base << o, c as u32 * 7 + o as u32);
                    norm += amp;
                    amp *= 0.5;
                }
                // fbm of value noise clusters around 0.5 with sigma ~0.12: stretch so the tone field uses its range.
                let val = 0.5 + (s / norm - 0.5) * 1.8;
                out[(y * n + x) * 4 + c] = (val.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
    out
}

fn alloc_arrays_with(device: &wgpu::Device, formats: &MapFormats, size: u32, cap: u32, prefix: &str) -> ArrayTextures {
    let mips = size.ilog2() + 1;
    ArrayTextures {
        size,
        cap,
        albedo: array_texture(device, &format!("{prefix} albedo array"), size, mips, cap, formats.albedo),
        normal: array_texture(device, &format!("{prefix} normal array"), size, mips, cap, formats.normal),
        orm: array_texture(device, &format!("{prefix} orm array"), size, mips, cap, formats.orm),
    }
}

/// Copy the first `used` layers (every mip) of one array set into a larger one, on the GPU (compressed blocks copy as is).
fn copy_layers(enc: &mut wgpu::CommandEncoder, old: &ArrayTextures, new: &ArrayTextures, used: u32, formats: &MapFormats) {
    for (src, dst, fmt) in [(&old.albedo, &new.albedo, formats.albedo), (&old.normal, &new.normal, formats.normal), (&old.orm, &new.orm, formats.orm)] {
        let (bw, bh) = fmt.block_dimensions();
        for lvl in 0..old.size.ilog2() + 1 {
            let s = (old.size >> lvl).max(1);
            let (pw, ph) = (s.div_ceil(bw) * bw, s.div_ceil(bh) * bh);
            fn info(t: &wgpu::Texture, lvl: u32) -> wgpu::TexelCopyTextureInfo<'_> {
                wgpu::TexelCopyTextureInfo { texture: t, mip_level: lvl, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }
            }
            enc.copy_texture_to_texture(info(src, lvl), info(dst, lvl), wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: used });
        }
    }
}

pub struct MaterialTable {
    pub buffer: wgpu::Buffer,
    pub count: u32,
    cpu: Vec<MaterialGpu>,
    /// Shared with the mesh pool; pushed in material-id order.
    styles: Arc<Mutex<Vec<MaterialStyle>>>,
    tex: Option<ArrayTextures>,
    _dummy: [wgpu::Texture; 3],
    sampler: wgpu::Sampler,
    knobs: wgpu::Buffer,
    grunge: wgpu::Texture,
    /// 1x1 zero fallback for the toroidal ground-track map (R=depth, G=rim) until a tracks pass binds its view.
    _tracks_dummy: wgpu::Texture,
    tracks_view: wgpu::TextureView,
    pub bind_group: wgpu::BindGroup,
    warned_full: bool,
    formats: MapFormats,
    compressed: bool,
    threads: usize,
    /// Layers to allocate on first use (see `reserve`).
    reserved: u32,
    max_layers: u32,
    pub stats: TextureStats,
    /// Next free layer of the normal arrays (layer 0 is the detail layer).
    next_layer: u32,
    /// Shared flat layer for factor-only imported materials (white, flat normal, ORM 1/1/1).
    flat_layer: Option<u32>,
    /// Second set of arrays for imported textures (see `ImportedMaterialDesc`).
    hero: Option<ArrayTextures>,
    hero_used: u32,
    hero_reserved: u32,
}

/// Array layer 0 of every material array is the shared detail layer; material `k` lives in layer `k + 1`.
const DETAIL_LAYER: u32 = 0;
const LAYER_GRANULARITY: u32 = 8;

impl MaterialTable {
    /// `compressed`: use BC7/BC5 arrays (the adapter must have `TEXTURE_COMPRESSION_BC` and the device must have
    /// been created with it); otherwise plain RGBA8 arrays.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout, compressed: bool) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("materials"),
            size: (MAX_MATERIALS * std::mem::size_of::<MaterialGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // 1x1 single-layer fallbacks: white albedo, flat normal, ORM = (ao 1, rough 1, metal 0, height 0.5).
        let mk = |label: &str, fmt, px: [u8; 4]| {
            let t = array_texture(device, label, 1, 1, 1, fmt);
            queue.write_texture(
                t.as_image_copy(),
                &px,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
            t
        };
        let dummy = [
            mk("dummy albedo", wgpu::TextureFormat::Rgba8UnormSrgb, [255, 255, 255, 255]),
            mk("dummy normal", wgpu::TextureFormat::Rgba8Unorm, [128, 128, 255, 255]),
            mk("dummy orm", wgpu::TextureFormat::Rgba8Unorm, [255, 255, 0, 128]),
        ];
        let sampler = make_sampler(device, 16, 0);
        let knobs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("material knobs"),
            size: std::mem::size_of::<MatKnobsGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&knobs, 0, bytemuck::bytes_of(&MatKnobsGpu::from_settings(&Default::default())));
        let grunge_view_tex = Self::make_grunge_texture(device, queue);
        let tracks_dummy = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tracks fallback (1x1 zero)"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let tracks_view = tracks_dummy.create_view(&Default::default());
        let (d0, d1, d2) = (array_view(&dummy[0]), array_view(&dummy[1]), array_view(&dummy[2]));
        let bind_group = Self::make_group(device, layout, &d0, &d1, &d2, &sampler, &knobs, &grunge_view_tex, [&d0, &d1, &d2], &tracks_view);
        let styles = PENDING_POOL_STYLES.with(|p| p.borrow_mut().take()).unwrap_or_else(|| Arc::new(Mutex::new(Vec::new())));
        Self {
            buffer,
            count: 0,
            cpu: Vec::new(),
            styles,
            tex: None,
            _dummy: dummy,
            sampler,
            knobs,
            grunge: grunge_view_tex,
            _tracks_dummy: tracks_dummy,
            tracks_view,
            bind_group,
            warned_full: false,
            formats: if compressed { MapFormats::compressed() } else { MapFormats::plain() },
            compressed,
            threads: crate::bcn::worker_threads(),
            reserved: 0,
            max_layers: device.limits().max_texture_array_layers.min(MAX_MATERIALS as u32 + 1),
            stats: TextureStats::default(),
            next_layer: 1,
            flat_layer: None,
            hero: None,
            hero_used: 0,
            hero_reserved: 0,
        }
    }

    /// The 256x256 world grunge atlas with a full mip chain (plain RGBA8, 350 KB).
    fn make_grunge_texture(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Texture {
        let size = 256u32;
        let mips = size.ilog2() + 1;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("world grunge atlas"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for (lvl, px) in crate::bcn::mip_chain(&make_grunge(size), size, crate::bcn::MapKind::Linear4).iter().enumerate() {
            let s = (size >> lvl).max(1);
            write_level(queue, &tex, wgpu::TextureFormat::Rgba8Unorm, lvl as u32, 0, s, s, px);
        }
        tex
    }

    #[allow(clippy::too_many_arguments)]
    fn make_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, a: &wgpu::TextureView, n: &wgpu::TextureView, o: &wgpu::TextureView, s: &wgpu::Sampler, k: &wgpu::Buffer, g: &wgpu::Texture, hero: [&wgpu::TextureView; 3], tracks: &wgpu::TextureView) -> wgpu::BindGroup {
        let gv = g.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material textures (group 2)"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(n) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(o) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(s) },
                wgpu::BindGroupEntry { binding: 4, resource: k.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&gv) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(hero[0]) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(hero[1]) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(hero[2]) },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(tracks) },
            ],
        })
    }

    /// Usable material slots in the currently allocated arrays (one layer is the shared detail texture).
    pub fn capacity(&self) -> u32 {
        self.tex.as_ref().map_or(0, |t| t.cap - 1)
    }

    /// True when the arrays are block compressed.
    pub fn is_compressed(&self) -> bool {
        self.compressed
    }

    /// Announce how many materials will be created so the arrays are allocated once at the right size instead of
    /// growing (a grow copies every layer on the GPU). Optional; growth works without it.
    pub fn reserve(&mut self, materials: u32) {
        self.reserved = self.reserved.max(materials);
    }

    /// Upload the material quality knobs (call once per frame; 64 bytes).
    pub fn set_knobs(&self, queue: &wgpu::Queue, m: &crate::settings::MaterialSettings) {
        queue.write_buffer(&self.knobs, 0, bytemuck::bytes_of(&MatKnobsGpu::from_settings(m)));
    }

    /// Re-create the sampler (anisotropy, mip clamp for `texture_detail`) and the group-2 bind group.
    pub fn set_sampling(&mut self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout, anisotropy: u16, mip_skip: u32) {
        self.sampler = make_sampler(device, anisotropy, mip_skip);
        self.rebuild_group(device, layout);
    }

    fn rebuild_group(&mut self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout) {
        let dummy = [array_view(&self._dummy[0]), array_view(&self._dummy[1]), array_view(&self._dummy[2])];
        let main = self.tex.as_ref().map(|t| [array_view(&t.albedo), array_view(&t.normal), array_view(&t.orm)]);
        let hero = self.hero.as_ref().map(|t| [array_view(&t.albedo), array_view(&t.normal), array_view(&t.orm)]);
        let m = main.as_ref().unwrap_or(&dummy);
        let h = hero.as_ref().unwrap_or(&dummy);
        self.bind_group = Self::make_group(device, layout, &m[0], &m[1], &m[2], &self.sampler, &self.knobs, &self.grunge, [&h[0], &h[1], &h[2]], &self.tracks_view);
    }

    /// Install the toroidal ground-track map view (R=depth, G=rim) sampled by terrain/world materials.
    pub fn set_tracks_view(&mut self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout, view: wgpu::TextureView) {
        self.tracks_view = view;
        self.rebuild_group(device, layout);
    }

    pub fn texture_size(&self) -> u32 {
        self.tex.as_ref().map_or(0, |t| t.size)
    }

    fn alloc_arrays(&self, device: &wgpu::Device, size: u32, cap: u32) -> ArrayTextures {
        alloc_arrays_with(device, &self.formats, size, cap, "material")
    }

    fn update_vram_stats(&mut self) {
        if let Some(t) = &self.tex {
            let f = &self.formats;
            self.stats.vram_bytes = chain_bytes_of(f.albedo, t.size, t.cap) + chain_bytes_of(f.normal, t.size, t.cap) + chain_bytes_of(f.orm, t.size, t.cap);
            let plain = chain_bytes_of(wgpu::TextureFormat::Rgba8Unorm, t.size, 1) * 3;
            // What the old allocation scheme reserved: 24 / 48 / 64 layers by size.
            let old_cap: u64 = if t.size >= 2048 { 24 } else if t.size >= 1024 { 48 } else { 64 };
            self.stats.rgba8_equivalent_bytes = plain * old_cap;
            self.stats.layers_allocated = t.cap;
        }
        self.stats.layers_used = self.next_layer;
        if let Some(h) = &self.hero {
            let f = &self.formats;
            self.stats.hero_vram_bytes = chain_bytes_of(f.albedo, h.size, h.cap) + chain_bytes_of(f.normal, h.size, h.cap) + chain_bytes_of(f.orm, h.size, h.cap);
            self.stats.hero_size = h.size;
            self.stats.hero_layers = self.hero_used;
        }
    }

    /// Reallocate the arrays with more layers, copying every used layer on the GPU (compressed blocks copy as is).
    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout, new_cap: u32) {
        let Some(old) = self.tex.take() else { return };
        let new = self.alloc_arrays(device, old.size, new_cap);
        let used = self.next_layer.min(old.cap);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("material array grow") });
        copy_layers(&mut enc, &old, &new, used, &self.formats);
        queue.submit([enc.finish()]);
        self.tex = Some(new);
        self.rebuild_group(device, layout);
        self.update_vram_stats();
    }

    /// Allocate the arrays on first use and fill the detail layer.
    fn init_arrays(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout, size: u32) {
        let want = (self.reserved + 1).max(LAYER_GRANULARITY * 2).next_multiple_of(LAYER_GRANULARITY).min(self.max_layers);
        let t = self.alloc_arrays(device, size, want);
        // Layer 0 = shared detail layer (normal.xy + orm.g roughness offset); the albedo array's layer 0 is unused.
        let (dn, dorm) = make_detail(size);
        let mut st = self.stats.cache;
        for (tex, fmt, data, kind) in [(&t.normal, self.formats.normal, dn, crate::bcn::MapKind::Normal), (&t.orm, self.formats.orm, dorm, crate::bcn::MapKind::Linear4)] {
            for (lvl, px) in self.encode_chain(&data, size, kind, &mut st).iter().enumerate() {
                let s = (size >> lvl).max(1);
                write_level(queue, tex, fmt, lvl as u32, DETAIL_LAYER, s, s, px);
            }
        }
        self.stats.cache = st;
        self.tex = Some(t);
        self.rebuild_group(device, layout);
        self.update_vram_stats();
    }

    /// Mip chain of one map as upload-ready bytes: block-compressed (cache-backed) or plain RGBA8 levels.
    fn encode_chain(&self, base: &[u8], size: u32, kind: crate::bcn::MapKind, st: &mut crate::bcn::CacheStats) -> Vec<Vec<u8>> {
        if self.compressed {
            crate::bcn::compress_cached(kind, base, size, self.threads, st).levels
        } else {
            crate::bcn::mip_chain(base, size, kind)
        }
    }

    /// Albedo mip chain that keeps the alpha channel: the shared BC7 albedo encoder ignores alpha
    /// (`MapKind::Albedo` weights alpha 0), which would destroy cut-out masks. Mips preserve the base
    /// level's alpha-test coverage (`build_mips_cutout`) so distant leaves do not thin out; BC7 mode 6
    /// encodes all four channels. Both compressed and plain paths use the same coverage-preserved chain.
    /// Only cut-out materials take this path, so opaque albedo encoding stays bit-identical.
    fn encode_albedo_chain_alpha(&self, base: &[u8], size: u32, cutoff: f32, st: &mut crate::bcn::CacheStats, st_time: std::time::Instant) -> Vec<Vec<u8>> {
        let mips = build_mips_cutout(base.to_vec(), size, MipKind::Srgb, cutoff);
        if !self.compressed {
            return mips;
        }
        let mut levels = Vec::with_capacity(mips.len());
        for (i, m) in mips.iter().enumerate() {
            let s = ((size >> i).max(1)) as usize;
            let (bw, bh) = crate::bcn::blocks_for(s as u32, s as u32);
            let mut out = vec![0u8; bw * bh * 16];
            for by in 0..bh {
                for bx in 0..bw {
                    let mut blk = [[0u8; 4]; 16];
                    for j in 0..4 {
                        let y = (by * 4 + j).min(s - 1);
                        for k in 0..4 {
                            let x = (bx * 4 + k).min(s - 1);
                            let o = (y * s + x) * 4;
                            blk[j * 4 + k] = [m[o], m[o + 1], m[o + 2], m[o + 3]];
                        }
                    }
                    let dst = &mut out[(by * bw + bx) * 16..(by * bw + bx + 1) * 16];
                    dst.copy_from_slice(&crate::bcn::encode_bc7_block(&blk, [1.0; 4]));
                }
            }
            levels.push(out);
        }
        st.misses += 1;
        st.encode_secs += st_time.elapsed().as_secs_f32();
        levels
    }

    pub fn create(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout, desc: &MaterialDesc) -> MaterialId {
        let t0 = std::time::Instant::now();
        if self.tex.is_none() {
            let size = desc.albedo.width.max(desc.albedo.height).next_power_of_two().clamp(4, 2048);
            self.init_arrays(device, queue, layout, size);
        }
        // Layer 0 is the detail layer; materials take layers in creation order (factor-only imports take none).
        let need_layers = self.next_layer + 1;
        if need_layers > self.max_layers {
            if !self.warned_full {
                eprintln!("[nocturne_render] material capacity ({}) exhausted; further create_material calls return the last material", self.max_layers - 1);
                self.warned_full = true;
            }
            return MaterialId(self.count.saturating_sub(1));
        }
        if need_layers > self.tex.as_ref().unwrap().cap {
            let cap = need_layers.next_multiple_of(LAYER_GRANULARITY).min(self.max_layers);
            self.grow(device, queue, layout, cap);
        }
        let layer = self.next_layer;
        self.next_layer += 1;
        let size = self.tex.as_ref().unwrap().size;
        let mut st = self.stats.cache;
        for (fmt_kind, data, kind) in [
            (self.formats.albedo, desc.albedo, crate::bcn::MapKind::Albedo),
            (self.formats.normal, desc.normal, crate::bcn::MapKind::Normal),
            (self.formats.orm, desc.orm, crate::bcn::MapKind::Linear4),
        ] {
            let base = resample_square(data, size);
            let chain = if kind == crate::bcn::MapKind::Albedo && desc.alpha_cutoff.is_some() {
                let cutoff = desc.alpha_cutoff.unwrap_or(0.5);
                self.encode_albedo_chain_alpha(&base, size, cutoff, &mut st, std::time::Instant::now())
            } else {
                self.encode_chain(&base, size, kind, &mut st)
            };
            let t = self.tex.as_ref().unwrap();
            let tex = match kind {
                crate::bcn::MapKind::Albedo => &t.albedo,
                crate::bcn::MapKind::Normal => &t.normal,
                crate::bcn::MapKind::Linear4 => &t.orm,
            };
            for (lvl, px) in chain.iter().enumerate() {
                let s = (size >> lvl).max(1);
                write_level(queue, tex, fmt_kind, lvl as u32, layer, s, s, px);
            }
        }
        self.stats.cache = st;
        let clearcoat = if desc.clearcoat.is_finite() { desc.clearcoat.clamp(0.0, 1.0) } else { 0.0 };
        let clearcoat_roughness = if desc.clearcoat_roughness.is_finite() { desc.clearcoat_roughness.clamp(0.04, 1.0) } else { 0.08 };
        let (kind, mut terrain) = match desc.kind {
            MaterialKind::Standard => (0, [0u32; 4]),
            MaterialKind::Terrain { layers } => {
                let c = |m: MaterialId| if m.0 < self.count { m.0 } else { 0 };
                (1, [c(layers[0]), c(layers[1]), c(layers[2]), 0])
            }
            MaterialKind::InteriorGlass { room_depth, lit_ratio, mullion_width } => (
                2,
                [
                    room_depth.clamp(0.15, 4.0).to_bits(),
                    lit_ratio.clamp(0.0, 1.0).to_bits(),
                    mullion_width.clamp(0.0, 0.35).to_bits(),
                    0,
                ],
            ),
        };
        terrain[3] = clearcoat_roughness.to_bits();
        let subsurface = if desc.subsurface.is_finite() { desc.subsurface.clamp(0.0, 1.0) } else { 0.0 };
        let sheen = if desc.sheen.is_finite() { desc.sheen.clamp(0.0, 1.0) } else { 0.0 };
        let sheen_roughness = if desc.sheen_roughness.is_finite() { desc.sheen_roughness.clamp(0.08, 1.0) } else { 0.5 };
        let sanitize_rgb = |c: [f32; 3], fb: [f32; 3]| -> [f32; 4] {
            [
                if c[0].is_finite() { c[0].max(0.0) } else { fb[0] },
                if c[1].is_finite() { c[1].max(0.0) } else { fb[1] },
                if c[2].is_finite() { c[2].max(0.0) } else { fb[2] },
                0.0,
            ]
        };
        let g = MaterialGpu {
            base_color: desc.base_color,
            emissive: [desc.emissive[0], desc.emissive[1], desc.emissive[2], clearcoat],
            params: [desc.roughness, desc.metallic, desc.uv_scale, 0.0],
            ids: [layer, kind, (desc.triplanar || kind == 1) as u32, DETAIL_LAYER],
            terrain,
            detail: [desc.detail_scale, desc.detail_strength.clamp(0.0, 1.0), desc.height_scale.max(0.0), desc.alpha_cutoff.unwrap_or(0.0)],
            organic: [subsurface, sheen, sheen_roughness, 0.0],
            organic_subsurface_color: sanitize_rgb(desc.subsurface_color, [1.0, 0.35, 0.20]),
            organic_sheen_color: sanitize_rgb(desc.sheen_color, [1.0, 1.0, 1.0]),
        };
        let id = self.count;
        queue.write_buffer(&self.buffer, id as u64 * std::mem::size_of::<MaterialGpu>() as u64, bytemuck::bytes_of(&g));
        self.cpu.push(g);
        self.count += 1;
        self.styles.lock().unwrap_or_else(|e| e.into_inner()).push(MaterialStyle { alpha_cutoff: desc.alpha_cutoff, double_sided: desc.double_sided });
        self.update_vram_stats();
        self.stats.create_secs += t0.elapsed().as_secs_f32();
        MaterialId(id)
    }
}

/// Solid RGBA8 image of `size` x `size` (for the flat layer and for missing maps of a hero material).
fn solid(size: u32, px: [u8; 4]) -> Vec<u8> {
    px.iter().copied().cycle().take((size * size * 4) as usize).collect()
}

impl MaterialTable {
    /// Announce how many hero (imported-texture) materials will be created, so the hero arrays are allocated once.
    pub fn reserve_hero(&mut self, materials: u32) {
        self.hero_reserved = self.hero_reserved.max(materials);
    }

    /// The shared flat layer of the normal arrays (factor-only imported materials), created on first use.
    fn ensure_flat_layer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout) -> u32 {
        if let Some(l) = self.flat_layer {
            return l;
        }
        if self.tex.is_none() {
            self.init_arrays(device, queue, layout, 512);
        }
        let need = self.next_layer + 1;
        if need > self.tex.as_ref().unwrap().cap {
            let cap = need.next_multiple_of(LAYER_GRANULARITY).min(self.max_layers);
            self.grow(device, queue, layout, cap);
        }
        let layer = self.next_layer;
        self.next_layer += 1;
        let size = self.tex.as_ref().unwrap().size;
        let mut st = self.stats.cache;
        for (fmt, px, kind) in [
            (self.formats.albedo, [255, 255, 255, 255], crate::bcn::MapKind::Albedo),
            (self.formats.normal, [128, 128, 255, 255], crate::bcn::MapKind::Normal),
            (self.formats.orm, [255, 255, 255, 128], crate::bcn::MapKind::Linear4),
        ] {
            let chain = self.encode_chain(&solid(size, px), size, kind, &mut st);
            let t = self.tex.as_ref().unwrap();
            let tex = match kind {
                crate::bcn::MapKind::Albedo => &t.albedo,
                crate::bcn::MapKind::Normal => &t.normal,
                crate::bcn::MapKind::Linear4 => &t.orm,
            };
            for (lvl, data) in chain.iter().enumerate() {
                let s = (size >> lvl).max(1);
                write_level(queue, tex, fmt, lvl as u32, layer, s, s, data);
            }
        }
        self.stats.cache = st;
        self.flat_layer = Some(layer);
        self.update_vram_stats();
        layer
    }

    /// Put one texture set into the next hero layer (allocating or growing the hero arrays) and return that layer.
    fn add_hero_layer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout, d: &ImportedMaterialDesc) -> Option<u32> {
        if self.hero.is_none() {
            let size = [d.albedo, d.normal, d.orm].iter().flatten().map(|t| t.width.max(t.height)).max()?.next_power_of_two().clamp(16, 2048);
            let cap = self.hero_reserved.max(1).min(self.max_layers);
            self.hero = Some(alloc_arrays_with(device, &self.formats, size, cap, "hero"));
            self.rebuild_group(device, layout);
        }
        let layer = self.hero_used;
        if layer + 1 > self.hero.as_ref().unwrap().cap {
            if layer + 1 > self.max_layers {
                return None;
            }
            let old = self.hero.take().unwrap();
            let new = alloc_arrays_with(device, &self.formats, old.size, (layer + 1).next_multiple_of(2).min(self.max_layers), "hero");
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("hero array grow") });
            copy_layers(&mut enc, &old, &new, layer, &self.formats);
            queue.submit([enc.finish()]);
            self.hero = Some(new);
            self.rebuild_group(device, layout);
        }
        let size = self.hero.as_ref().unwrap().size;
        let mut st = self.stats.cache;
        let maps: [(Option<&TextureData>, [u8; 4], crate::bcn::MapKind, wgpu::TextureFormat); 3] = [
            (d.albedo, [255, 255, 255, 255], crate::bcn::MapKind::Albedo, self.formats.albedo),
            (d.normal, [128, 128, 255, 255], crate::bcn::MapKind::Normal, self.formats.normal),
            // Missing ORM: occlusion 1, roughness 1, metallic 1 (the factors decide), height 0.5.
            (d.orm, [255, 255, 255, 128], crate::bcn::MapKind::Linear4, self.formats.orm),
        ];
        for (tex_data, fallback, kind, fmt) in maps {
            let base = match tex_data {
                Some(t) => resample_square(t, size),
                None => solid(size, fallback),
            };
            let chain = if kind == crate::bcn::MapKind::Albedo && d.alpha_cutoff.is_some() {
                let cutoff = d.alpha_cutoff.unwrap_or(0.5);
                self.encode_albedo_chain_alpha(&base, size, cutoff, &mut st, std::time::Instant::now())
            } else {
                self.encode_chain(&base, size, kind, &mut st)
            };
            let h = self.hero.as_ref().unwrap();
            let tex = match kind {
                crate::bcn::MapKind::Albedo => &h.albedo,
                crate::bcn::MapKind::Normal => &h.normal,
                crate::bcn::MapKind::Linear4 => &h.orm,
            };
            for (lvl, data) in chain.iter().enumerate() {
                let s = (size >> lvl).max(1);
                write_level(queue, tex, fmt, lvl as u32, layer, s, s, data);
            }
        }
        self.stats.cache = st;
        self.hero_used += 1;
        self.update_vram_stats();
        Some(layer)
    }

    /// Create a material from imported assets: hero textures (any size) or factors only. See `ImportedMaterialDesc`.
    pub fn create_imported(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout, d: &ImportedMaterialDesc) -> MaterialId {
        let t0 = std::time::Instant::now();
        if self.count as usize >= MAX_MATERIALS {
            if !self.warned_full {
                eprintln!("[nocturne_render] material table full ({MAX_MATERIALS}); further create_imported_material calls return the last material");
                self.warned_full = true;
            }
            return MaterialId(self.count.saturating_sub(1));
        }
        let has_tex = d.albedo.is_some() || d.normal.is_some() || d.orm.is_some();
        let hero_layer = if has_tex { self.add_hero_layer(device, queue, layout, d) } else { None };
        let (layer, hero) = match hero_layer {
            Some(l) => (l, 1.0),
            None => (self.ensure_flat_layer(device, queue, layout), 0.0),
        };
        let clearcoat = if d.clearcoat.is_finite() { d.clearcoat.clamp(0.0, 1.0) } else { 0.0 };
        let clearcoat_roughness = if d.clearcoat_roughness.is_finite() { d.clearcoat_roughness.clamp(0.04, 1.0) } else { 0.08 };
        let g = MaterialGpu {
            base_color: d.base_color,
            emissive: [d.emissive[0], d.emissive[1], d.emissive[2], clearcoat],
            params: [d.roughness, d.metallic, 1.0, hero],
            ids: [layer, 0, 0, DETAIL_LAYER],
            terrain: [0, 0, 0, clearcoat_roughness.to_bits()],
            detail: [0.0, 0.0, 0.0, d.alpha_cutoff.unwrap_or(0.0)],
            organic: [0.0, 0.0, 0.5, 0.0],
            organic_subsurface_color: [1.0, 0.35, 0.20, 0.0],
            organic_sheen_color: [1.0, 1.0, 1.0, 0.0],
        };
        let id = self.count;
        queue.write_buffer(&self.buffer, id as u64 * std::mem::size_of::<MaterialGpu>() as u64, bytemuck::bytes_of(&g));
        self.cpu.push(g);
        self.count += 1;
        self.styles.lock().unwrap_or_else(|e| e.into_inner()).push(MaterialStyle { alpha_cutoff: d.alpha_cutoff, double_sided: d.double_sided });
        self.update_vram_stats();
        self.stats.create_secs += t0.elapsed().as_secs_f32();
        MaterialId(id)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_core::TextureKind;

    #[test]
    fn detail_layer_is_tileable_and_centred() {
        let (n, o) = make_detail(64);
        assert_eq!(n.len(), 64 * 64 * 4);
        let mean: f32 = o.chunks_exact(4).map(|p| p[1] as f32).sum::<f32>() / (64.0 * 64.0);
        assert!((mean - 127.0).abs() < 20.0, "{mean}");
    }

    #[test]
    fn grunge_atlas_is_deterministic_tileable_and_uses_its_range() {
        let a = make_grunge(64);
        assert_eq!(a.len(), 64 * 64 * 4);
        assert_eq!(a, make_grunge(64), "deterministic");
        for c in 0..4 {
            let vals: Vec<f32> = a.chunks_exact(4).map(|p| p[c] as f32).collect();
            let mean = vals.iter().sum::<f32>() / vals.len() as f32;
            let sd = (vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vals.len() as f32).sqrt();
            assert!((mean - 127.0).abs() < 25.0, "channel {c} mean {mean}");
            assert!(sd > 15.0 && sd < 75.0, "channel {c} spread {sd}");
        }
        // Tileable: the step across the wrap seam is no bigger than the typical neighbouring-texel step.
        let px = |x: usize, y: usize, c: usize| a[(y * 64 + x) * 4 + c] as f32;
        for c in 0..4 {
            let (mut inner, mut seam) = (0.0, 0.0);
            for y in 0..64 {
                for x in 0..63 {
                    inner += (px(x + 1, y, c) - px(x, y, c)).abs();
                }
                seam += (px(0, y, c) - px(63, y, c)).abs();
            }
            assert!(seam / 64.0 < 2.0 * inner / (64.0 * 63.0) + 2.0, "channel {c} seam {} vs inner {}", seam / 64.0, inner / (64.0 * 63.0));
        }
    }

    #[test]
    fn vertex_is_40_bytes() {
        assert_eq!(std::mem::size_of::<Vertex>(), 40);
        assert_eq!(std::mem::size_of::<MaterialGpu>(), 144);
    }

    #[test]
    fn mip_chain_lengths_and_constants() {
        let base = vec![200u8; 16 * 16 * 4];
        let m = build_mips(base, 16, MipKind::Srgb);
        assert_eq!(m.len(), 5);
        assert_eq!(m.last().unwrap().len(), 4);
        for lvl in &m {
            assert!(lvl.iter().all(|&v| (v as i32 - 200).abs() <= 1));
        }
    }

    #[test]
    fn cutout_mips_preserve_alpha_coverage_where_naive_mips_drift_down() {
        // Synthetic 64x64 leaf-alpha mask: fractal value-noise thresholded to ~42% coverage, with passing
        // texels just above the 0.43 cutoff so box filtering pulls edges below the cutoff on naive mips.
        fn hash2(x: i32, y: i32, c: u32) -> f32 {
            let mut h = (x as u32).wrapping_mul(0x8da6_3343) ^ (y as u32).wrapping_mul(0x8516_3841) ^ c.wrapping_mul(0xcb1a_b31f) ^ 0x9e37_79b9;
            h ^= h >> 15;
            h = h.wrapping_mul(0x2c1b_3c6d);
            h ^= h >> 12;
            h = h.wrapping_mul(0x297a_2d39);
            h ^= h >> 15;
            (h & 0xffffff) as f32 / 16_777_216.0
        }
        fn value_noise(x: i32, y: i32, period: i32, c: u32) -> f32 {
            let (fx, fy) = (x as f32 / 64.0 * period as f32, y as f32 / 64.0 * period as f32);
            let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
            let at = |dx: i32, dy: i32| hash2((x0 + dx).rem_euclid(period), (y0 + dy).rem_euclid(period), c);
            let a = at(0, 0) * (1.0 - sx) + at(1, 0) * sx;
            let b = at(0, 1) * (1.0 - sx) + at(1, 1) * sx;
            a * (1.0 - sy) + b * sy
        }
        let mut vals = Vec::with_capacity(64 * 64);
        for y in 0..64i32 {
            for x in 0..64i32 {
                vals.push(0.55 * value_noise(x, y, 4, 1) + 0.30 * value_noise(x, y, 8, 2) + 0.15 * value_noise(x, y, 16, 3));
            }
        }
        let mut sorted = vals.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let threshold = sorted[(vals.len() as f32 * 0.58) as usize];
        let mut base = vec![0u8; 64 * 64 * 4];
        for (i, &v) in vals.iter().enumerate() {
            let passing = v >= threshold;
            base[i * 4..i * 4 + 4].copy_from_slice(&[90, if passing { 160 } else { 60 }, 40, if passing { 120 } else { 0 }]);
        }
        let coverage = |mip: &[u8]| -> f32 { mip.chunks_exact(4).filter(|p| p[3] as f32 / 255.0 >= 0.43).count() as f32 / (mip.len() / 4) as f32 };
        let cutout = build_mips_cutout(base.clone(), 64, MipKind::Srgb, 0.43);
        let naive = build_mips(base, 64, MipKind::Srgb);
        let target = coverage(&cutout[0]);
        assert!((0.36..=0.45).contains(&target), "synthetic base coverage {target} should be ~42%");
        let mut reported = Vec::new();
        for level in 1..=4 {
            let c = coverage(&cutout[level]);
            let n = coverage(&naive[level]);
            reported.push(format!("mip{level}: cutout {c:.3} / naive {n:.3}"));
            assert!((c - target).abs() <= 0.05, "mip {level} coverage {c:.3} drifted from base {target:.3} (naive {n:.3})");
        }
        assert!(coverage(&naive[4]) < target - 0.10, "naive mips should drift down: naive mip4 {:.3} vs base {target:.3}", coverage(&naive[4]));
        eprintln!("mip alpha coverage (target {target:.3}): {}", reported.join(", "));
    }

    #[test]
    fn srgb_mips_average_in_linear_space() {
        // black + white checker averages to linear 0.5 = sRGB ~188, not 128.
        let mut px = vec![0u8; 2 * 2 * 4];
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            let v = if i == 0 || i == 3 { 255 } else { 0 };
            p.copy_from_slice(&[v, v, v, 255]);
        }
        let (d, w, h) = downsample(&px, 2, 2, MipKind::Srgb);
        assert_eq!((w, h), (1, 1));
        assert!((d[0] as i32 - 188).abs() <= 2, "{}", d[0]);
    }

    #[test]
    fn normal_mips_stay_unit_length() {
        let mut px = vec![0u8; 2 * 2 * 4];
        let ns = [[1.0f32, 0.0, 1.0], [-1.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, -1.0, 1.0]];
        for (p, n) in px.chunks_exact_mut(4).zip(ns) {
            let v = Vec3::from_array(n).normalize();
            p.copy_from_slice(&[((v.x * 0.5 + 0.5) * 255.0) as u8, ((v.y * 0.5 + 0.5) * 255.0) as u8, ((v.z * 0.5 + 0.5) * 255.0) as u8, 255]);
        }
        let (d, _, _) = downsample(&px, 2, 2, MipKind::Normal);
        let v = Vec3::new(d[0] as f32 / 127.5 - 1.0, d[1] as f32 / 127.5 - 1.0, d[2] as f32 / 127.5 - 1.0);
        assert!((v.length() - 1.0).abs() < 0.03 && v.z > 0.99);
    }

    #[test]
    fn resample_identity_and_size() {
        let t = TextureData::solid(4, 4, TextureKind::Linear, [10, 20, 30, 40]);
        assert_eq!(resample_square(&t, 4), t.pixels);
        let r = resample_square(&t, 8);
        assert_eq!(r.len(), 8 * 8 * 4);
        assert_eq!(&r[0..4], &[10, 20, 30, 40]);
    }

    struct FakeStore {
        next_id: u32,
        uploads: u32,
        updates: Vec<MeshId>,
        fail_updates: bool,
        sizes: Vec<[f32; 3]>,
    }

    impl FakeStore {
        fn new() -> Self {
            Self { next_id: 0, uploads: 0, updates: Vec::new(), fail_updates: false, sizes: Vec::new() }
        }
    }

    impl MeshSlotStore for FakeStore {
        fn update_slot(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), String> {
            if self.fail_updates {
                return Err("slot too small".into());
            }
            self.updates.push(id);
            self.sizes[id.0 as usize] = mesh.positions.first().copied().unwrap_or([0.0; 3]);
            Ok(())
        }
        fn upload_slot(&mut self, mesh: &MeshData) -> MeshId {
            let id = MeshId(self.next_id);
            self.next_id += 1;
            self.uploads += 1;
            self.sizes.push(mesh.positions.first().copied().unwrap_or([0.0; 3]));
            id
        }
    }

    fn sample_mesh(x: f32) -> MeshData {
        let mut m = MeshData::default();
        m.positions = vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]];
        m.indices = vec![0, 1, 2];
        m.fill_missing();
        m
    }

    #[test]
    fn dynamic_mesh_pool_reuses_recycles_and_releases_slots() {
        let mut pool = DynamicMeshPool::new(2);
        let mut store = FakeStore::new();
        let m0 = sample_mesh(0.0);
        let m1 = sample_mesh(1.0);

        // Empty bucket: one upload per new slot.
        let a = pool.acquire_or_update_with(&mut store, 0, None, &m0).expect("upload a");
        assert_eq!(a, MeshId(0));
        let b = pool.acquire_or_update_with(&mut store, 1, None, &m0).expect("upload b");
        assert_eq!(b, MeshId(1));
        assert_eq!(pool.stats(), DynamicMeshPoolStats { allocated: 2, reused: 0, released: 0, free_slots: 0 });

        // Same bucket: in-place update, no new mesh id or allocation.
        let a2 = pool.acquire_or_update_with(&mut store, 0, Some((a, 0)), &m1).expect("update a");
        assert_eq!(a2, a);
        assert_eq!(store.sizes[0], [1.0, 0.0, 0.0]);
        assert_eq!(store.uploads, 2);
        assert_eq!(pool.stats(), DynamicMeshPoolStats { allocated: 2, reused: 1, released: 0, free_slots: 0 });

        // Bucket change: old slot goes to bucket 0's free-list, new bucket has none so one upload happens.
        let c = pool.acquire_or_update_with(&mut store, 1, Some((a, 0)), &m1).expect("bucket swap");
        assert_eq!(c, MeshId(2));
        assert_eq!(pool.stats(), DynamicMeshPoolStats { allocated: 3, reused: 1, released: 1, free_slots: 1 });

        // Next bucket-0 request pops the recycled slot and updates it in place (no allocation).
        let d = pool.acquire_or_update_with(&mut store, 0, None, &m0).expect("reuse a");
        assert_eq!(d, a);
        assert_eq!(store.uploads, 3);
        assert_eq!(pool.stats(), DynamicMeshPoolStats { allocated: 3, reused: 2, released: 1, free_slots: 0 });

        // Explicit release makes a slot available again.
        pool.release(1, b);
        assert_eq!(pool.stats().free_slots, 1);
        assert_eq!(pool.stats().released, 2);
        let e = pool.acquire_or_update_with(&mut store, 1, None, &m1).expect("reuse b");
        assert_eq!(e, b);
        assert_eq!(store.uploads, 3);
        assert_eq!(pool.stats(), DynamicMeshPoolStats { allocated: 3, reused: 3, released: 2, free_slots: 0 });

        // Oversized update failure returns the old slot to the free-list and uploads a replacement.
        store.fail_updates = true;
        let f = pool.acquire_or_update_with(&mut store, 1, Some((b, 1)), &m1).expect("fallback upload");
        assert_ne!(f, b);
        assert_eq!(store.uploads, 4);
        assert_eq!(pool.stats(), DynamicMeshPoolStats { allocated: 4, reused: 3, released: 3, free_slots: 1 });
        // Zero bucket count still works (clamps to a single bucket) and out-of-range buckets are clamped.
        let mut one = DynamicMeshPool::new(0);
        let _ = one.acquire_or_update_with(&mut store, 7, None, &m0).expect("clamped bucket");
        assert_eq!(one.stats().allocated, 1);
    }

    #[test]
    fn pack_mesh_fills_missing_and_drops_bad_indices() {
        let mut m = MeshData::default();
        m.positions = vec![[1.0, 2.0, 3.0], [-1.0, 0.0, 5.0]];
        m.indices = vec![0, 1, 2, 0, 1, 0];
        let (verts, indices, bounds, center, radius) = pack_mesh(&m);
        assert_eq!(verts.len(), 2);
        assert_eq!(verts[0].normal[1], 32767, "missing normals filled with +Y");
        assert_eq!(indices, vec![0, 1, 0], "triangle referencing vertex 2 dropped");
        assert_eq!(bounds.min, Vec3::new(-1.0, 0.0, 3.0));
        assert_eq!(bounds.max, Vec3::new(1.0, 2.0, 5.0));
        assert_eq!(center, Vec3::new(0.0, 1.0, 4.0));
        assert!((radius - 3.0f32.sqrt()).abs() < 1e-5);
    }
}
