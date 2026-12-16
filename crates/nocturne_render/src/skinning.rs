//! W7-1A: GPU dual-quaternion skinning (DQS) data types + GPU resources.
//!
//! Public CPU types: [`DualQuatGpu`], [`SkinnedMeshData`], [`SkinnedMeshId`], [`SkinnedInstance`],
//! [`TrailVertex`], [`TrailRibbon`]. The renderer owns a [`SkinnedGpu`] that uploads skinned mesh buffers and
//! per-frame bone palettes (current + previous frame) into storage buffers. See `shaders/skinned_common.wgsl`
//! for the matching GPU math (hemisphere-aligned 4-influence blend, exact normalization + dual orthogonalization).
//!
//! Skinned vertex layout: slot 0 is the standard 40-byte `resources::Vertex`; slot 1 is 16 bytes
//! (`joints: Uint16x4` @location(5), `weights: Unorm16x4` @location(6)).
//! Storage buffers: one `SkinInstanceData` (144 B) per skinned instance, one `DualQuatGpu` (32 B) per bone
//! in the current and previous palettes. All skinned draws share a single palette buffer per frame, addressed
//! by `bone_base` + joint index.

use crate::culling::MaterialVariant;
use crate::resources::{pack_mesh, MeshPool, VERTEX_STRIDE};
use crate::types::MaterialId;
use glam::{Mat4, Quat, Vec3};
use nocturne_core::{Aabb, MeshData};

/// Stride of the second (skin) vertex buffer: `[u16; 4]` joints + `[u16; 4]` normalized weights.
pub const SKIN_VERTEX_STRIDE: u64 = 16;

/// GPU-friendly rigid dual quaternion (32 bytes): unit quaternion `real` (xyzw) + `dual` (xyzw).
///
/// Convention: `dual = 0.5 * (t_quat * real)` where `t_quat = (t.x, t.y, t.z, 0)` (Hamilton product),
/// matching `skinned_common.wgsl` (`dq_translation(d) = 2 * d.dual * conj(d.real)`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DualQuatGpu {
    pub real: [f32; 4],
    pub dual: [f32; 4],
}

impl Default for DualQuatGpu {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl DualQuatGpu {
    pub const IDENTITY: Self = Self { real: [0.0, 0.0, 0.0, 1.0], dual: [0.0, 0.0, 0.0, 0.0] };

    #[inline]
    fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        let (ax, ay, az, aw) = (a[0], a[1], a[2], a[3]);
        let (bx, by, bz, bw) = (b[0], b[1], b[2], b[3]);
        [
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ]
    }

    #[inline]
    fn quat_conj(q: [f32; 4]) -> [f32; 4] {
        [-q[0], -q[1], -q[2], q[3]]
    }

    #[inline]
    fn quat_rotate(q: [f32; 4], v: Vec3) -> Vec3 {
        let qv = [v.x, v.y, v.z, 0.0];
        let r = Self::quat_mul(Self::quat_mul(q, qv), Self::quat_conj(q));
        Vec3::new(r[0], r[1], r[2])
    }

    /// Exact rigid dual quaternion from translation + rotation (rotation is normalized first).
    pub fn from_trs(t: Vec3, r: Quat) -> Self {
        let r = if r.length_squared() > 1e-12 { r.normalize() } else { Quat::IDENTITY };
        let real = [r.x, r.y, r.z, r.w];
        let tq = [t.x, t.y, t.z, 0.0];
        let d = Self::quat_mul(tq, real);
        Self { real, dual: [0.5 * d[0], 0.5 * d[1], 0.5 * d[2], 0.5 * d[3]] }
    }

    /// Decompose a rigid transform matrix into a dual quaternion (translation + normalized rotation).
    pub fn from_mat4(m: Mat4) -> Self {
        let (_, r, t) = m.to_scale_rotation_translation();
        Self::from_trs(t, r)
    }

    /// Translation component of the rigid transform represented by this unit dual quaternion.
    pub fn translation(&self) -> Vec3 {
        let d = Self::quat_mul(self.dual, Self::quat_conj(self.real));
        Vec3::new(2.0 * d[0], 2.0 * d[1], 2.0 * d[2])
    }

    /// Rotate + translate a point (CPU mirror of `dq_transform_point` in WGSL).
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        Self::quat_rotate(self.real, p) + self.translation()
    }

    /// Rotate a direction (CPU mirror of `dq_transform_dir` in WGSL).
    pub fn transform_dir(&self, d: Vec3) -> Vec3 {
        Self::quat_rotate(self.real, d)
    }
}

/// One skinned mesh upload: geometry plus per-vertex joint indices and normalized weights.
#[derive(Clone, Debug)]
pub struct SkinnedMeshData {
    pub mesh: MeshData,
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
}

/// Handle returned by `Renderer::upload_skinned_mesh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SkinnedMeshId(pub u32);

/// One skinned draw for a frame. `bones` are model-space joint * inverse_bind dual quaternions; the instance
/// `transform` is applied after skinning. `prev_bones` drives exact per-vertex TAA velocity in the prepass and
/// falls back to `bones` when empty.
#[derive(Clone, Debug)]
pub struct SkinnedInstance {
    pub mesh: SkinnedMeshId,
    pub material: MaterialId,
    pub transform: Mat4,
    pub prev_transform: Mat4,
    pub tint: [f32; 4],
    pub flags: u32,
    pub emissive: f32,
    pub bones: Vec<DualQuatGpu>,
    pub prev_bones: Vec<DualQuatGpu>,
}

impl SkinnedInstance {
    /// Common defaults: no tint, `CAST_SHADOW` flag (1), emissive multiplier 1, no bones yet.
    pub fn new(mesh: SkinnedMeshId, material: MaterialId, transform: Mat4) -> Self {
        Self {
            mesh,
            material,
            transform,
            prev_transform: transform,
            tint: [1.0; 4],
            flags: 1,
            emissive: 1.0,
            bones: Vec::new(),
            prev_bones: Vec::new(),
        }
    }
}

/// One ribbon vertex in world space (36 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TrailVertex {
    pub pos: [f32; 3],
    /// Linear RGBA; rgb may be HDR (bloom-eligible) and a is the additive scale / alpha.
    pub color: [f32; 4],
    pub uv: [f32; 2],
}

/// An additive or alpha-blended world-space ribbon (sword slash arc / claw trail).
#[derive(Clone, Debug, Default)]
pub struct TrailRibbon {
    pub vertices: Vec<TrailVertex>,
    pub indices: Vec<u32>,
    /// True = additive HDR glow (blooms naturally); false = standard alpha blend.
    pub additive: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkinVertex {
    joints: [u16; 4],
    weights: [u16; 4],
}

/// Second vertex buffer (slot 1): 16-byte skin attributes at locations 5 (joints) and 6 (weights).
pub fn skin_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![5 => Uint16x4, 6 => Unorm16x4];
    wgpu::VertexBufferLayout { array_stride: SKIN_VERTEX_STRIDE, step_mode: wgpu::VertexStepMode::Vertex, attributes: &ATTRS }
}

/// Both vertex buffers for a skinned mesh pipeline: slot 0 standard 40-byte vertex, slot 1 skin attributes.
pub fn skinned_vertex_buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    [Some(crate::resources::vertex_layout()), Some(skin_vertex_layout())]
}

/// Per-instance GPU data read by the SKINNED shaders (144 bytes, mirrors `SkinInstanceData` in WGSL).
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkinInstanceGpu {
    pub r0: [f32; 4],
    pub r1: [f32; 4],
    pub r2: [f32; 4],
    pub p0: [f32; 4],
    pub p1: [f32; 4],
    pub p2: [f32; 4],
    pub tint: [f32; 4],
    pub material: u32,
    pub flags: u32,
    pub emissive: f32,
    pub batch_id: u32,
    pub bone_base: u32,
    pub bone_count: u32,
    pub pad0: u32,
    pub pad1: u32,
}

pub struct SkinnedMeshRecord {
    pub vbuf: wgpu::Buffer,
    pub skin_vbuf: wgpu::Buffer,
    pub ibuf: wgpu::Buffer,
    pub index_count: u32,
    pub bounds: Aabb,
    pub center: Vec3,
    pub radius: f32,
}

/// One skinned draw in the frame, grouped by pipeline variant.
#[derive(Clone, Copy, Debug)]
pub struct SkinnedDraw {
    pub mesh: SkinnedMeshId,
    pub instance_index: u32,
    pub material: u32,
    pub flags: u32,
    pub tint_alpha: f32,
    pub variant: MaterialVariant,
}

/// GPU resources for skinned meshes + per-frame bone palettes and instance storage.
pub struct SkinnedGpu {
    /// Group 3 private layout for prepass/forward (0 = instances, 1 = curr bones, 2 = prev bones).
    pub skin_layout: wgpu::BindGroupLayout,
    meshes: Vec<SkinnedMeshRecord>,
    inst_buf: wgpu::Buffer,
    inst_cap: u64,
    bone_curr_buf: wgpu::Buffer,
    bone_prev_buf: wgpu::Buffer,
    bone_cap: u64,
    /// Bind group 3 for the current frame's skinned prepass/forward draws (`None` when no instances).
    pub skin_bg: Option<wgpu::BindGroup>,
    pub draws: Vec<SkinnedDraw>,
    pub active: bool,
    pub cast_shadow_any: bool,
    /// World-space origins of active shadow-casting skinned instances (for the shadow world layer bounds).
    pub cast_origins: Vec<Vec3>,
}

impl SkinnedGpu {
    pub fn new(device: &wgpu::Device) -> Self {
        let storage = wgpu::ShaderStages::VERTEX;
        let storage_both = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let entry = |binding, vis| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vis,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let skin_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinned group 3 (instances + bone palettes)"),
            entries: &[entry(0, storage_both), entry(1, storage), entry(2, storage)],
        });
        let mk = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let inst_cap = 256;
        let bone_cap = 256;
        Self {
            skin_layout,
            meshes: Vec::new(),
            inst_buf: mk("skinned instances", inst_cap),
            inst_cap,
            bone_curr_buf: mk("skinned bones current", bone_cap),
            bone_prev_buf: mk("skinned bones previous", bone_cap),
            bone_cap,
            skin_bg: None,
            draws: Vec::new(),
            active: false,
            cast_shadow_any: false,
            cast_origins: Vec::new(),
        }
    }

    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    pub fn mesh(&self, id: SkinnedMeshId) -> Option<&SkinnedMeshRecord> {
        self.meshes.get(id.0 as usize)
    }

    pub fn has_variant(&self, variant: MaterialVariant) -> bool {
        self.draws.iter().any(|d| d.variant == variant)
    }

    pub fn instance_buffer(&self) -> &wgpu::Buffer {
        &self.inst_buf
    }
    pub fn bone_curr_buffer(&self) -> &wgpu::Buffer {
        &self.bone_curr_buf
    }
    pub fn bone_prev_buffer(&self) -> &wgpu::Buffer {
        &self.bone_prev_buf
    }

    /// Upload a skinned mesh once; geometry gets its own vertex/skin/index buffers.
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &SkinnedMeshData) -> SkinnedMeshId {
        let (verts, indices, bounds, center, radius) = pack_mesh(&data.mesh);
        let n = verts.len();
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skinned mesh vertices"),
            size: (n.max(1) as u64) * VERTEX_STRIDE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ibuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skinned mesh indices"),
            size: (indices.len().max(1) as u64) * 4,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut skin_verts = Vec::with_capacity(n);
        for i in 0..n {
            let joints = data.joints.get(i).copied().unwrap_or([0; 4]);
            let mut w = data.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
            for x in &mut w {
                if !x.is_finite() || *x < 0.0 {
                    *x = 0.0;
                }
            }
            let sum: f32 = w.iter().sum();
            if sum > 1e-8 {
                for x in &mut w {
                    *x /= sum;
                }
            } else {
                w = [1.0, 0.0, 0.0, 0.0];
            }
            let uq = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
            skin_verts.push(SkinVertex { joints, weights: [uq(w[0]), uq(w[1]), uq(w[2]), uq(w[3])] });
        }
        let skin_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skinned mesh skin attributes"),
            size: (skin_verts.len().max(1) as u64) * SKIN_VERTEX_STRIDE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !verts.is_empty() {
            queue.write_buffer(&vbuf, 0, bytemuck::cast_slice(&verts));
            queue.write_buffer(&skin_vbuf, 0, bytemuck::cast_slice(&skin_verts));
        }
        if !indices.is_empty() {
            queue.write_buffer(&ibuf, 0, bytemuck::cast_slice(&indices));
        }
        self.meshes.push(SkinnedMeshRecord { vbuf, skin_vbuf, ibuf, index_count: indices.len() as u32, bounds, center, radius });
        SkinnedMeshId(self.meshes.len() as u32 - 1)
    }

    fn grow_storage(device: &wgpu::Device, cap: &mut u64, need: u64, label: &str) -> wgpu::Buffer {
        let mut next = (*cap).max(256);
        while next < need {
            next *= 2;
        }
        *cap = next;
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: next,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Upload this frame's skinned instances and bone palettes. Call once per frame before recording passes.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, instances: &[SkinnedInstance], pool: &MeshPool) {
        self.draws.clear();
        self.cast_origins.clear();
        self.cast_shadow_any = false;
        self.active = false;
        self.skin_bg = None;
        if instances.is_empty() {
            return;
        }
        let mut inst_gpu: Vec<SkinInstanceGpu> = Vec::with_capacity(instances.len());
        let mut bones: Vec<DualQuatGpu> = Vec::new();
        let mut prev_bones: Vec<DualQuatGpu> = Vec::new();
        for (idx, inst) in instances.iter().enumerate() {
            let base = bones.len() as u32;
            let cur_src: &[DualQuatGpu] = if inst.bones.is_empty() { std::slice::from_ref(&DualQuatGpu::IDENTITY) } else { &inst.bones };
            let prev_src: &[DualQuatGpu] = if inst.prev_bones.is_empty() { cur_src } else { &inst.prev_bones };
            let count = cur_src.len().max(prev_src.len()).max(1);
            for k in 0..count {
                bones.push(cur_src.get(k).copied().unwrap_or(DualQuatGpu::IDENTITY));
                prev_bones.push(prev_src.get(k).copied().unwrap_or(inst.bones.get(k).copied().unwrap_or(DualQuatGpu::IDENTITY)));
            }
            let rows = |m: &Mat4| [m.row(0).to_array(), m.row(1).to_array(), m.row(2).to_array()];
            let r = rows(&inst.transform);
            let p = rows(&inst.prev_transform);
            inst_gpu.push(SkinInstanceGpu {
                r0: r[0],
                r1: r[1],
                r2: r[2],
                p0: p[0],
                p1: p[1],
                p2: p[2],
                tint: inst.tint,
                material: inst.material.0,
                flags: inst.flags,
                emissive: inst.emissive,
                batch_id: idx as u32,
                bone_base: base,
                bone_count: count as u32,
                pad0: 0,
                pad1: 0,
            });
            let variant = MaterialVariant::from_style(pool.material_style(inst.material.0));
            self.draws.push(SkinnedDraw { mesh: inst.mesh, instance_index: idx as u32, material: inst.material.0, flags: inst.flags, tint_alpha: inst.tint[3], variant });
            if inst.flags & 1 != 0 && inst.flags & 2 == 0 {
                self.cast_shadow_any = true;
                self.cast_origins.push(inst.transform.w_axis.truncate());
            }
        }
        let inst_need = (inst_gpu.len().max(1) as u64) * std::mem::size_of::<SkinInstanceGpu>() as u64;
        if inst_need > self.inst_cap {
            self.inst_buf = Self::grow_storage(device, &mut self.inst_cap, inst_need, "skinned instances");
        }
        let bone_need = (bones.len().max(1) as u64) * std::mem::size_of::<DualQuatGpu>() as u64;
        if bone_need > self.bone_cap {
            let new_curr = Self::grow_storage(device, &mut self.bone_cap, bone_need, "skinned bones current");
            self.bone_curr_buf = new_curr;
            let mut cap = self.bone_cap;
            self.bone_prev_buf = Self::grow_storage(device, &mut cap, bone_need, "skinned bones previous");
            // Keep both buffers the same capacity for future frames.
            self.bone_cap = cap;
        }
        queue.write_buffer(&self.inst_buf, 0, bytemuck::cast_slice(&inst_gpu));
        queue.write_buffer(&self.bone_curr_buf, 0, bytemuck::cast_slice(&bones));
        queue.write_buffer(&self.bone_prev_buf, 0, bytemuck::cast_slice(&prev_bones));
        self.skin_bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skinned group 3"),
            layout: &self.skin_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.inst_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.bone_curr_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.bone_prev_buf.as_entire_binding() },
            ],
        }));
        self.active = !self.draws.is_empty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;

    #[test]
    fn dual_quat_roundtrips_trs_and_rigid_transform() {
        let t = Vec3::new(1.5, -2.0, 3.25);
        let r = Quat::from_rotation_y(0.7);
        let dq = DualQuatGpu::from_trs(t, r);
        assert_eq!(std::mem::size_of::<DualQuatGpu>(), 32);
        assert!((dq.translation() - t).length() < 1e-5, "translation {:?} vs {t:?}", dq.translation());
        let p = Vec3::new(0.3, 0.4, -0.5);
        let expect = r * p + t;
        assert!((dq.transform_point(p) - expect).length() < 1e-5);
        let m = Mat4::from_rotation_translation(r, t);
        let dq2 = DualQuatGpu::from_mat4(m);
        assert!((dq2.transform_point(p) - expect).length() < 1e-4);
        // Direction rotates without translation.
        assert!((dq.transform_dir(Vec3::X) - r * Vec3::X).length() < 1e-5);
        // Unit norm and orthogonal dual component.
        let rl: f32 = dq.real.iter().map(|v| v * v).sum();
        assert!((rl - 1.0).abs() < 1e-6);
        let dot: f32 = (0..4).map(|i| dq.real[i] * dq.dual[i]).sum();
        assert!(dot.abs() < 1e-6, "real·dual must vanish: {dot}");
        let _ = Vec4::ZERO;
    }

    #[test]
    fn half_twist_blend_keeps_radius_where_lbs_would_collapse() {
        // CPU mirror of dq_blend4: identity and 180-degree Y rotation blended 50/50 should give a 90-degree rotation,
        // preserving the length of an off-axis vector (LBS would collapse it to zero).
        let q0 = DualQuatGpu::from_trs(Vec3::ZERO, Quat::IDENTITY);
        let q1 = DualQuatGpu::from_trs(Vec3::ZERO, Quat::from_rotation_y(std::f32::consts::PI));
        let mut re = Vec4::ZERO;
        let mut du = Vec4::ZERO;
        for (q, w) in [(q0, 0.5f32), (q1, 0.5f32)] {
            let mut real = Vec4::from_array(q.real);
            let mut dual = Vec4::from_array(q.dual);
            if real.dot(Vec4::from_array(q0.real)) < 0.0 {
                real = -real;
                dual = -dual;
            }
            re += real * w;
            du += dual * w;
        }
        let len = re.length();
        re /= len;
        du /= len;
        du -= re * re.dot(du);
        let dq = DualQuatGpu { real: re.to_array(), dual: du.to_array() };
        let p = Vec3::new(1.0, 0.0, 0.0);
        let out = dq.transform_point(p);
        assert!((out.length() - 1.0).abs() < 1e-5, "radius squeezed to {}", out.length());
    }
}
