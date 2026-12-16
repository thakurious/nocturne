//! Clean glTF 2.0 binary `.glb` exporter for rigged multi-part meshes,
//! skeletons, sockets and embedded PNG PBR textures. Pure Rust; no encoder
//! dependencies (PNG uses stored DEFLATE blocks).

use std::fmt::Write as _;

use nocturne_core::{MeshData, Quat, TextureData, Transform, Vec3};

use crate::gvb::SkinWeights;
use crate::skeleton::Skeleton;

/// PBR material description embedded into the `.glb`.
#[derive(Clone, Debug)]
pub struct GlbPbrMaterial {
    pub name: String,
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    /// sRGB albedo texture (RGBA8).
    pub albedo: Option<TextureData>,
    /// Linear tangent-space normal map.
    pub normal: Option<TextureData>,
    /// Linear ORM (R = occlusion, G = roughness, B = metallic, A = height).
    pub orm: Option<TextureData>,
    pub double_sided: bool,
}

impl Default for GlbPbrMaterial {
    fn default() -> Self {
        Self {
            name: "default".into(),
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 0.8,
            emissive: [0.0, 0.0, 0.0],
            albedo: None,
            normal: None,
            orm: None,
            double_sided: false,
        }
    }
}

/// One skinned mesh part to export.
#[derive(Clone, Debug, Default)]
pub struct RiggedGlbPart {
    pub name: String,
    pub mesh: MeshData,
    pub weights: SkinWeights,
    pub material: GlbPbrMaterial,
}

impl RiggedGlbPart {
    pub fn new(name: &str, mesh: MeshData, weights: SkinWeights) -> Self {
        Self { name: name.to_string(), mesh, weights, material: GlbPbrMaterial::default() }
    }
}

const GLB_MAGIC: u32 = 0x4654_6C67;
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;
const TARGET_ARRAY_BUFFER: u32 = 34962;
const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;

struct ViewMeta {
    offset: usize,
    length: usize,
    target: Option<u32>,
}

struct AccessorMeta {
    view: u32,
    component_type: u32,
    count: usize,
    type_name: &'static str,
    min_max: Option<([f32; 3], [f32; 3])>,
}

fn push_view(bin: &mut Vec<u8>, views: &mut Vec<ViewMeta>, data: &[u8], target: Option<u32>) -> u32 {
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let offset = bin.len();
    bin.extend_from_slice(data);
    let idx = views.len() as u32;
    views.push(ViewMeta { offset, length: data.len(), target });
    idx
}

fn add_accessor(
    views: &mut Vec<ViewMeta>,
    accessors: &mut Vec<AccessorMeta>,
    bin: &mut Vec<u8>,
    data: &[u8],
    target: Option<u32>,
    component_type: u32,
    count: usize,
    type_name: &'static str,
    min_max: Option<([f32; 3], [f32; 3])>,
) -> u32 {
    let view = push_view(bin, views, data, target);
    let idx = accessors.len() as u32;
    accessors.push(AccessorMeta { view, component_type, count, type_name, min_max });
    idx
}

struct PrimMeta {
    pos: u32,
    normal: u32,
    tangent: u32,
    uv: u32,
    joints: u32,
    weights: u32,
    indices: u32,
}

struct PartMeta {
    name: String,
    prim: PrimMeta,
    material: usize,
}

struct MatMeta {
    name: String,
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    emissive: [f32; 3],
    albedo_tex: Option<u32>,
    normal_tex: Option<u32>,
    orm_tex: Option<u32>,
    double_sided: bool,
}

fn san(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn san3(a: [f32; 3]) -> [f32; 3] {
    [san(a[0]), san(a[1]), san(a[2])]
}

fn san4(a: [f32; 4]) -> [f32; 4] {
    [san(a[0]), san(a[1]), san(a[2]), san(a[3])]
}

fn normalize_or(v: Vec3, fallback: Vec3) -> Vec3 {
    if v.is_finite() && v.length_squared() > 1e-12 {
        v.normalize()
    } else {
        fallback
    }
}

fn push_f32_bytes(buf: &mut Vec<u8>, values: &[f32]) {
    for &v in values {
        buf.extend_from_slice(&san(v).to_le_bytes());
    }
}

/// Export a rigged asset as a spec-compliant binary glTF 2.0 `.glb`.
pub fn export_rigged_glb(name: &str, parts: &[RiggedGlbPart], skeleton: &Skeleton) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views: Vec<ViewMeta> = Vec::new();
    let mut accessors: Vec<AccessorMeta> = Vec::new();
    let mut part_metas: Vec<PartMeta> = Vec::with_capacity(parts.len());

    for (pi, part) in parts.iter().enumerate() {
        let n = part.mesh.positions.len();
        // Positions + bounds.
        let mut pos_vals: Vec<f32> = Vec::with_capacity(n * 3);
        let mut pmin = [f32::INFINITY; 3];
        let mut pmax = [f32::NEG_INFINITY; 3];
        for i in 0..n {
            let p = part.mesh.positions.get(i).copied().unwrap_or([0.0; 3]);
            let p = san3(p);
            pos_vals.extend_from_slice(&p);
            for k in 0..3 {
                pmin[k] = pmin[k].min(p[k]);
                pmax[k] = pmax[k].max(p[k]);
            }
        }
        if n == 0 {
            pmin = [0.0; 3];
            pmax = [0.0; 3];
        }
        let mut bytes = Vec::with_capacity(n * 12);
        push_f32_bytes(&mut bytes, &pos_vals);
        let pos = add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &bytes,
            Some(TARGET_ARRAY_BUFFER),
            5126,
            n,
            "VEC3",
            Some((pmin, pmax)),
        );

        // Normals (sanitized + unit length).
        let mut nrm_vals: Vec<f32> = Vec::with_capacity(n * 3);
        let mut normals_unit: Vec<Vec3> = Vec::with_capacity(n);
        for i in 0..n {
            let raw = part.mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            let nv = normalize_or(Vec3::from_array(san3(raw)), Vec3::Y);
            normals_unit.push(nv);
            nrm_vals.extend_from_slice(&nv.to_array());
        }
        let mut bytes = Vec::with_capacity(n * 12);
        push_f32_bytes(&mut bytes, &nrm_vals);
        let normal = add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &bytes,
            Some(TARGET_ARRAY_BUFFER),
            5126,
            n,
            "VEC3",
            None,
        );

        // Tangents (unit, orthogonal to normal, handedness w).
        let mut tan_vals: Vec<f32> = Vec::with_capacity(n * 4);
        for i in 0..n {
            let nv = normals_unit[i];
            let raw = part.mesh.tangents.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
            let raw = san4(raw);
            let t_in = Vec3::new(raw[0], raw[1], raw[2]);
            let mut t = t_in - nv * nv.dot(t_in);
            if !t.is_finite() || t.length_squared() < 1e-10 {
                t = if nv.x.abs() < 0.9 { Vec3::X.cross(nv) } else { Vec3::Y.cross(nv) };
            }
            let t = normalize_or(t, Vec3::X);
            let w = if raw[3] < 0.0 { -1.0 } else { 1.0 };
            tan_vals.extend_from_slice(&[t.x, t.y, t.z, w]);
        }
        let mut bytes = Vec::with_capacity(n * 16);
        push_f32_bytes(&mut bytes, &tan_vals);
        let tangent = add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &bytes,
            Some(TARGET_ARRAY_BUFFER),
            5126,
            n,
            "VEC4",
            None,
        );

        // UV0.
        let mut uv_vals: Vec<f32> = Vec::with_capacity(n * 2);
        for i in 0..n {
            let uv = part.mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            uv_vals.push(san(uv[0]));
            uv_vals.push(san(uv[1]));
        }
        let mut bytes = Vec::with_capacity(n * 8);
        push_f32_bytes(&mut bytes, &uv_vals);
        let uv = add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &bytes,
            Some(TARGET_ARRAY_BUFFER),
            5126,
            n,
            "VEC2",
            None,
        );

        // JOINTS_0 u16x4.
        let mut joint_bytes: Vec<u8> = Vec::with_capacity(n * 8);
        let max_joint = skeleton.joints.len().saturating_sub(1) as u16;
        for i in 0..n {
            let js = part.weights.joints.get(i).copied().unwrap_or([0, 0, 0, 0]);
            for &j in js.iter() {
                let jj = if skeleton.joints.is_empty() { 0 } else { j.min(max_joint) };
                joint_bytes.extend_from_slice(&jj.to_le_bytes());
            }
        }
        let joints = add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &joint_bytes,
            Some(TARGET_ARRAY_BUFFER),
            5123,
            n,
            "VEC4",
            None,
        );

        // WEIGHTS_0 f32x4 (normalized).
        let mut weight_vals: Vec<f32> = Vec::with_capacity(n * 4);
        for i in 0..n {
            let mut w = part.weights.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
            for x in &mut w {
                *x = if x.is_finite() && *x > 0.0 { *x } else { 0.0 };
            }
            let sum: f32 = w.iter().sum();
            if sum > 0.0 && sum.is_finite() {
                for x in &mut w {
                    *x /= sum;
                }
            } else {
                w = [1.0, 0.0, 0.0, 0.0];
            }
            weight_vals.extend_from_slice(&w);
        }
        let mut bytes = Vec::with_capacity(n * 16);
        push_f32_bytes(&mut bytes, &weight_vals);
        let weights = add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &bytes,
            Some(TARGET_ARRAY_BUFFER),
            5126,
            n,
            "VEC4",
            None,
        );

        // Indices u32 (valid triangles only).
        let mut idx_vals: Vec<u32> = Vec::new();
        for tri in part.mesh.indices.chunks_exact(3) {
            let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if a < n && b < n && c < n {
                idx_vals.push(a as u32);
                idx_vals.push(b as u32);
                idx_vals.push(c as u32);
            }
        }
        let mut idx_bytes: Vec<u8> = Vec::with_capacity(idx_vals.len() * 4);
        for &x in &idx_vals {
            idx_bytes.extend_from_slice(&x.to_le_bytes());
        }
        let idx_acc = add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &idx_bytes,
            Some(TARGET_ELEMENT_ARRAY_BUFFER),
            5125,
            idx_vals.len(),
            "SCALAR",
            None,
        );

        part_metas.push(PartMeta {
            name: part.name.clone(),
            prim: PrimMeta {
                pos,
                normal,
                tangent,
                uv,
                joints,
                weights,
                indices: idx_acc,
            },
            material: pi,
        });
    }

    // Inverse bind matrices.
    let joint_count = skeleton.joints.len();
    let ibm_accessor = if joint_count > 0 {
        let mut bytes: Vec<u8> = Vec::with_capacity(joint_count * 64);
        for j in &skeleton.joints {
            let cols = j.inverse_bind.to_cols_array();
            push_f32_bytes(&mut bytes, &cols);
        }
        Some(add_accessor(
            &mut views,
            &mut accessors,
            &mut bin,
            &bytes,
            None,
            5126,
            joint_count,
            "MAT4",
            None,
        ))
    } else {
        None
    };

    // Materials + embedded PNG textures.
    let mut images: Vec<u32> = Vec::new();
    let mut textures: Vec<u32> = Vec::new();
    let mut mat_metas: Vec<MatMeta> = Vec::with_capacity(parts.len());
    for part in parts {
        let tex_ref = |tex: &Option<TextureData>,
                       bin: &mut Vec<u8>,
                       views: &mut Vec<ViewMeta>,
                       images: &mut Vec<u32>,
                       textures: &mut Vec<u32>|
         -> Option<u32> {
            let tex = tex.as_ref()?;
            let png = encode_png(tex);
            let view = push_view(bin, views, &png, None);
            let image_idx = images.len() as u32;
            images.push(view);
            let tex_idx = textures.len() as u32;
            textures.push(image_idx);
            Some(tex_idx)
        };
        let albedo_tex = tex_ref(&part.material.albedo, &mut bin, &mut views, &mut images, &mut textures);
        let normal_tex = tex_ref(&part.material.normal, &mut bin, &mut views, &mut images, &mut textures);
        let orm_tex = tex_ref(&part.material.orm, &mut bin, &mut views, &mut images, &mut textures);
        mat_metas.push(MatMeta {
            name: part.material.name.clone(),
            base_color: san4(part.material.base_color),
            metallic: san(part.material.metallic),
            roughness: san(part.material.roughness),
            emissive: san3(part.material.emissive),
            albedo_tex,
            normal_tex,
            orm_tex,
            double_sided: part.material.double_sided,
        });
    }

    // --- JSON -----------------------------------------------------------------
    let mut j = String::with_capacity(8192);
    j.push('{');
    let _ = write!(j, "\"asset\":{{\"version\":\"2.0\",\"generator\":\"nocturne_rig\"}},");
    j.push_str("\"scene\":0,\"scenes\":[{\"name\":");
    write_json_str(&mut j, name);
    j.push_str(",\"nodes\":[");
    let mut first = true;
    for (i, joint) in skeleton.joints.iter().enumerate() {
        if joint.parent.is_none() {
            if !first {
                j.push(',');
            }
            first = false;
            let _ = write!(j, "{i}");
        }
    }
    let mesh_node_base = joint_count + skeleton.sockets.len();
    for p in 0..parts.len() {
        if !first {
            j.push(',');
        }
        first = false;
        let _ = write!(j, "{}", mesh_node_base + p);
    }
    j.push_str("]}],");

    // Nodes: joints, sockets, mesh nodes.
    j.push_str("\"nodes\":[");
    let mut node_first = true;
    for (i, joint) in skeleton.joints.iter().enumerate() {
        if !node_first {
            j.push(',');
        }
        node_first = false;
        j.push_str("{\"name\":");
        write_json_str(&mut j, &joint.name);
        write_trs(&mut j, &joint.bind_local);
        let mut kids: Vec<usize> = Vec::new();
        for (ci, child) in skeleton.joints.iter().enumerate() {
            if child.parent == Some(i) {
                kids.push(ci);
            }
        }
        for (si, s) in skeleton.sockets.iter().enumerate() {
            if s.parent_joint == i {
                kids.push(joint_count + si);
            }
        }
        if !kids.is_empty() {
            j.push_str(",\"children\":[");
            for (k, id) in kids.iter().enumerate() {
                if k > 0 {
                    j.push(',');
                }
                let _ = write!(j, "{id}");
            }
            j.push(']');
        }
        j.push('}');
    }
    for s in &skeleton.sockets {
        if !node_first {
            j.push(',');
        }
        node_first = false;
        j.push_str("{\"name\":");
        write_json_str(&mut j, &s.name);
        write_trs(&mut j, &s.local);
        j.push_str(",\"extras\":{\"nocturne_socket\":true}}");
    }
    for (p, pm) in part_metas.iter().enumerate() {
        if !node_first {
            j.push(',');
        }
        node_first = false;
        j.push_str("{\"name\":");
        write_json_str(&mut j, &pm.name);
        let _ = write!(j, ",\"mesh\":{p}");
        if joint_count > 0 {
            j.push_str(",\"skin\":0");
        }
        j.push('}');
    }
    j.push_str("],");

    // Meshes.
    j.push_str("\"meshes\":[");
    for (p, pm) in part_metas.iter().enumerate() {
        if p > 0 {
            j.push(',');
        }
        j.push_str("{\"name\":");
        write_json_str(&mut j, &pm.name);
        let _ = write!(
            j,
            ",\"primitives\":[{{\"attributes\":{{\"POSITION\":{},\"NORMAL\":{},\"TANGENT\":{},\"TEXCOORD_0\":{},\"JOINTS_0\":{},\"WEIGHTS_0\":{}}},\"indices\":{},\"material\":{},\"mode\":4}}]}}",
            pm.prim.pos,
            pm.prim.normal,
            pm.prim.tangent,
            pm.prim.uv,
            pm.prim.joints,
            pm.prim.weights,
            pm.prim.indices,
            pm.material
        );
    }
    j.push_str("],");

    // Skins.
    if joint_count > 0 {
        j.push_str("\"skins\":[{\"name\":");
        let skin_name = format!("{name}_skin");
        write_json_str(&mut j, &skin_name);
        j.push_str(",\"joints\":[");
        for i in 0..joint_count {
            if i > 0 {
                j.push(',');
            }
            let _ = write!(j, "{i}");
        }
        j.push(']');
        if let Some(root) = skeleton.joints.iter().position(|x| x.parent.is_none()) {
            let _ = write!(j, ",\"skeleton\":{root}");
        }
        if let Some(acc) = ibm_accessor {
            let _ = write!(j, ",\"inverseBindMatrices\":{acc}");
        }
        j.push_str("}],");
    } else {
        j.push_str("\"skins\":[],");
    }

    // Materials.
    j.push_str("\"materials\":[");
    for (i, m) in mat_metas.iter().enumerate() {
        if i > 0 {
            j.push(',');
        }
        j.push_str("{\"name\":");
        write_json_str(&mut j, &m.name);
        j.push_str(",\"pbrMetallicRoughness\":{");
        j.push_str("\"baseColorFactor\":");
        write_f32_array(&mut j, &[m.base_color[0], m.base_color[1], m.base_color[2], m.base_color[3]]);
        let _ = write!(
            j,
            ",\"metallicFactor\":{},\"roughnessFactor\":{}",
            fmt_f32(m.metallic),
            fmt_f32(m.roughness)
        );
        if let Some(t) = m.albedo_tex {
            let _ = write!(j, ",\"baseColorTexture\":{{\"index\":{t}}}");
        }
        if let Some(t) = m.orm_tex {
            let _ = write!(j, ",\"metallicRoughnessTexture\":{{\"index\":{t}}}");
        }
        j.push('}');
        if let Some(t) = m.normal_tex {
            let _ = write!(j, ",\"normalTexture\":{{\"index\":{t}}}");
        }
        if let Some(t) = m.orm_tex {
            let _ = write!(j, ",\"occlusionTexture\":{{\"index\":{t}}}");
        }
        j.push_str(",\"emissiveFactor\":");
        write_f32_array(&mut j, &m.emissive);
        let _ = write!(j, ",\"doubleSided\":{}}}", if m.double_sided { "true" } else { "false" });
    }
    j.push_str("],");

    if !textures.is_empty() {
        j.push_str("\"textures\":[");
        for (i, &source) in textures.iter().enumerate() {
            if i > 0 {
                j.push(',');
            }
            let _ = write!(j, "{{\"source\":{source}}}");
        }
        j.push_str("],");
    }
    if !images.is_empty() {
        j.push_str("\"images\":[");
        for (i, &view) in images.iter().enumerate() {
            if i > 0 {
                j.push(',');
            }
            let _ = write!(j, "{{\"bufferView\":{view},\"mimeType\":\"image/png\"}}");
        }
        j.push_str("],");
    }

    // Accessors.
    j.push_str("\"accessors\":[");
    for (i, a) in accessors.iter().enumerate() {
        if i > 0 {
            j.push(',');
        }
        let _ = write!(
            j,
            "{{\"bufferView\":{},\"componentType\":{},\"count\":{},\"type\":\"{}\"",
            a.view, a.component_type, a.count, a.type_name
        );
        if let Some((mn, mx)) = a.min_max {
            j.push_str(",\"min\":");
            write_f32_array(&mut j, &mn);
            j.push_str(",\"max\":");
            write_f32_array(&mut j, &mx);
        }
        j.push('}');
    }
    j.push_str("],");

    // Buffer views.
    j.push_str("\"bufferViews\":[");
    for (i, v) in views.iter().enumerate() {
        if i > 0 {
            j.push(',');
        }
        let _ = write!(
            j,
            "{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{}",
            v.offset, v.length
        );
        if let Some(t) = v.target {
            let _ = write!(j, ",\"target\":{t}");
        }
        j.push('}');
    }
    j.push_str("],");

    let _ = write!(
        j,
        "\"buffers\":[{{\"byteLength\":{}}}]}}",
        bin.len()
    );

    // --- GLB container --------------------------------------------------------
    let mut json_bytes = j.into_bytes();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

fn fmt_f32(v: f32) -> String {
    let x = if v.is_finite() { v } else { 0.0 };
    if x == 0.0 {
        "0".to_string()
    } else {
        format!("{x}")
    }
}

fn write_f32_array(out: &mut String, vals: &[f32]) {
    out.push('[');
    for (i, &v) in vals.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&fmt_f32(v));
    }
    out.push(']');
}

fn write_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_trs(out: &mut String, t: &Transform) {
    let pos = san3(t.pos.to_array());
    let scale = san3([t.scale.x, t.scale.y, t.scale.z]);
    let rot = if t.rot.length_squared() < 1e-12 {
        Quat::IDENTITY
    } else {
        let q = t.rot.normalize();
        Quat::from_xyzw(san(q.x), san(q.y), san(q.z), san(q.w))
    };
    out.push_str(",\"translation\":");
    write_f32_array(out, &pos);
    out.push_str(",\"rotation\":");
    write_f32_array(out, &[rot.x, rot.y, rot.z, rot.w]);
    out.push_str(",\"scale\":");
    write_f32_array(out, &scale);
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn push_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Minimal RGBA8 PNG encoder using stored (uncompressed) DEFLATE blocks.
fn encode_png(tex: &TextureData) -> Vec<u8> {
    let w = tex.width.max(1);
    let h = tex.height.max(1);
    let mut raw = Vec::with_capacity((h * (1 + w * 4)) as usize);
    for y in 0..h {
        raw.push(0u8);
        for x in 0..w {
            let off = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                raw.push(tex.pixels.get(off + c).copied().unwrap_or(0));
            }
        }
    }
    let mut zlib = Vec::with_capacity(raw.len() + 16);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(chunk) = chunks.next() {
        let last = chunks.peek().is_none();
        zlib.push(if last { 0x01 } else { 0x00 });
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(raw.len() + 128);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // RGBA8, no interlace
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &zlib);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}
