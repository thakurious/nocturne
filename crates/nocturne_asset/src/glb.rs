//! Binary glTF 2.0 loader.
//!
//! Written from the glTF 2.0 specification, not from another importer. Supported:
//!
//! * the GLB container (JSON chunk + optional BIN chunk), every offset and length bounds-checked;
//! * accessors of every component type (i8, u8, i16, u16, u32, f32), normalised integers,
//!   explicit byte stride, a missing buffer view (reads as zero) and sparse accessors;
//! * triangle primitives: mode 4 (list), 5 (strip) and 6 (fan). Points and lines are
//!   rejected per primitive with `Unsupported` semantics — the primitive is skipped and
//!   loading continues;
//! * POSITION, NORMAL (smooth normals are computed when absent), TANGENT (per-vertex
//!   tangents are computed from UVs when absent), TEXCOORD_0 (zeros when absent),
//!   COLOR_0, indices of any width (generated when absent);
//! * the node hierarchy, both TRS and matrix form, composed into one root-relative
//!   `Transform` per primitive;
//! * `pbrMetallicRoughness` factors and textures, `occlusionTexture`, `normalTexture`
//!   with its scale, the emissive factor times `KHR_materials_emissive_strength`, and
//!   `KHR_materials_transmission` plus `alphaMode: BLEND` flagging a material translucent;
//! * PNG images, embedded in a buffer view or reached by a relative URI or a `data:` URI.
//!   JPEG images come back as `Unsupported` for that one texture, and the material field
//!   stays `None`.
//!
//! Conventions, checked against `nocturne_core::mesh` and the renderer:
//!
//! * Both glTF and the engine are right-handed, +Y up, with counter-clockwise front
//!   faces, so positions, winding and node transforms are copied unchanged.
//! * glTF texture coordinates have their origin at the top-left, and so does
//!   `TextureData` ("row-major, top-left origin"), so UVs are copied unchanged too.
//! * Tangents follow glTF: `bitangent = cross(normal, tangent.xyz) * tangent.w`, which is
//!   exactly what `MeshData` documents and what `material_textures.wgsl` computes
//!   (`let b = cross(n, t.xyz) * t.w`). Computed tangents use the same convention, with
//!   MikkTSpace-style accumulation and Gram-Schmidt orthonormalisation.

use std::collections::BTreeMap;

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind, Transform};

use crate::error::AssetError;
use crate::image::decode_png;
use crate::json::{self, Value};

/// Per-vertex skinning attributes parsed from glTF `JOINTS_0` and `WEIGHTS_0`.
#[derive(Clone, Debug, Default)]
pub struct SkinVertexData {
    /// Up to four joint indices per vertex (index into `ImportedSkin::joints`).
    pub joints: Vec<[u16; 4]>,
    /// Matching normalized weights (each vertex sums to 1.0).
    pub weights: Vec<[f32; 4]>,
}

/// A named socket attached to a joint (`extras.nocturne_socket` or an empty child node).
#[derive(Clone, Debug)]
pub struct ImportedSocket {
    pub name: String,
    /// Index into `ImportedSkin::joints` of the owning joint.
    pub joint_index: usize,
    /// Transform relative to the owning joint.
    pub local: Transform,
}

/// One joint of an imported glTF skin.
#[derive(Clone, Debug)]
pub struct ImportedJoint {
    pub name: String,
    /// Index in the glTF document's `nodes` array.
    pub node_index: usize,
    /// Parent joint index within `ImportedSkin::joints`, or `None` for a root joint.
    pub parent: Option<usize>,
    /// Bind-pose local transform of the joint node.
    pub bind_local: Transform,
    /// Inverse bind matrix from `skin.inverseBindMatrices` (identity when absent).
    pub inverse_bind: Mat4,
}

/// An imported glTF skin: ordered joint list plus attached sockets.
#[derive(Clone, Debug, Default)]
pub struct ImportedSkin {
    pub name: String,
    pub joints: Vec<ImportedJoint>,
    pub sockets: Vec<ImportedSocket>,
}

/// Output values of one animation channel (`CUBICSPLINE` keeps its in/value/out triples).
#[derive(Clone, Debug)]
pub enum ImportedChannelTarget {
    Translation(Vec<[f32; 3]>),
    Rotation(Vec<[f32; 4]>),
    Scale(Vec<[f32; 3]>),
}

/// Keyframe interpolation mode of an animation sampler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportedInterpolation {
    Step,
    Linear,
    CubicSpline,
}

/// One animated joint channel.
#[derive(Clone, Debug)]
pub struct ImportedAnimChannel {
    /// Index into `ImportedSkin::joints` of the animated joint.
    pub joint_index: usize,
    pub times: Vec<f32>,
    pub interpolation: ImportedInterpolation,
    pub target: ImportedChannelTarget,
}

/// One named glTF animation clip.
#[derive(Clone, Debug, Default)]
pub struct ImportedClip {
    pub name: String,
    pub duration_s: f32,
    pub channels: Vec<ImportedAnimChannel>,
}

/// One drawable piece: a mesh in its node's local space with one material.
#[derive(Clone, Debug)]
pub struct ImportedPart {
    /// Node name (e.g. "Slide", "bolt_carrier_group"); primitives of one node share it.
    pub name: String,
    pub mesh: MeshData,
    pub material: usize,
    /// Node transform relative to the model root (parents already applied).
    pub local: Transform,
    /// True when the primitive carried the `_WIND` vertex attribute (leaf/grass parts).
    pub has_wind: bool,
    /// Skin index from the node's `skin` property (`None` for static meshes).
    pub skin_index: Option<usize>,
    /// Per-vertex joint indices and normalized weights (`None` for static meshes).
    pub skin_data: Option<SkinVertexData>,
}

#[derive(Clone, Debug, Default)]
pub struct ImportedMaterial {
    pub name: String,
    /// Linear RGBA factor.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Linear RGB, already multiplied by any emissive strength.
    pub emissive: [f32; 3],
    /// Engine-convention textures (albedo sRGB RGBA8; normal linear +Y; ORM = occlusion, roughness, metallic, height).
    pub albedo: Option<TextureData>,
    pub normal: Option<TextureData>,
    pub orm: Option<TextureData>,
    /// Transmissive or alpha-blended in the source (lenses, windows). The engine has no glass yet: callers decide.
    pub translucent: bool,
    /// Alpha-test threshold when the surface is cut-out (`MASK`, or `BLEND` with an alpha-bearing albedo).
    pub alpha_cutoff: Option<f32>,
    /// Source material asks for both faces to be drawn.
    pub double_sided: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ImportedModel {
    pub name: String,
    pub parts: Vec<ImportedPart>,
    pub materials: Vec<ImportedMaterial>,
    /// Non-fatal problems found while loading or cleaning the mesh: degenerate
    /// triangles dropped, non-unit normals renormalised, UVs far outside 0..1.
    pub warnings: Vec<String>,
    /// Skins parsed from glTF `skins` (empty for static meshes).
    pub skins: Vec<ImportedSkin>,
    /// Animation clips parsed from glTF `animations` (empty when none).
    pub clips: Vec<ImportedClip>,
}

/// Parse a binary glTF (.glb) held in memory. `name` is what the model is called when
/// the document itself has no scene or node name.
pub fn load_glb(name: &str, bytes: &[u8]) -> Result<ImportedModel, AssetError> {
    let (json, bin) = read_glb(bytes)?;
    let doc = json::parse(&json).map_err(|e| AssetError::Format(e.0))?;
    let mut model = build_model(name, &doc, bin)?;
    clean_model(&mut model);
    Ok(model)
}

/// Read and parse a .glb file. Image URIs are resolved relative to the file's directory.
pub fn load_glb_file(path: &std::path::Path) -> Result<ImportedModel, AssetError> {
    let bytes = std::fs::read(path).map_err(|e| AssetError::Io(format!("{}: {e}", path.display())))?;
    let (json, bin) = read_glb(&bytes)?;
    let doc = json::parse(&json).map_err(|e| AssetError::Format(e.0))?;
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("model");
    let base = path.parent().unwrap_or(std::path::Path::new("."));
    let mut model = build_model_with_base(name, &doc, bin, Some(base))?;
    clean_model(&mut model);
    Ok(model)
}

// --- GLB container -------------------------------------------------------------------------------

const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF", little endian
const JSON_CHUNK: u32 = 0x4E4F_534A;
const BIN_CHUNK: u32 = 0x004E_4942;

fn read_glb(bytes: &[u8]) -> Result<(String, &[u8]), AssetError> {
    if bytes.len() < 12 {
        return Err(AssetError::Format(format!("glb header truncated ({} bytes)", bytes.len())));
    }
    let magic = u32_at(bytes, 0)?;
    if magic != GLB_MAGIC {
        return Err(AssetError::Format(format!("not a glb file (magic 0x{magic:08X})")));
    }
    let version = u32_at(bytes, 4)?;
    if version != 2 {
        return Err(AssetError::Format(format!("unsupported glb version {version}")));
    }
    let length = u32_at(bytes, 8)? as usize;
    if length > bytes.len() {
        return Err(AssetError::Format(format!("glb length {length} exceeds buffer {}", bytes.len())));
    }
    if length < 20 {
        return Err(AssetError::Format("glb declares no chunk".into()));
    }
    let mut offset = 12usize;
    let mut json: Option<String> = None;
    let mut bin: &[u8] = &[];
    while offset + 8 <= length {
        let chunk_len = u32_at(bytes, offset)? as usize;
        let chunk_type = u32_at(bytes, offset + 4)?;
        let start = offset + 8;
        let end = start.checked_add(chunk_len).ok_or_else(|| AssetError::Format("chunk length overflow".into()))?;
        if end > length {
            return Err(AssetError::Format(format!(
                "chunk at {offset} length {chunk_len} runs past declared glb length {length}"
            )));
        }
        match chunk_type {
            JSON_CHUNK => {
                let raw = &bytes[start..end];
                // The spec pads JSON with trailing spaces.
                let text = std::str::from_utf8(raw).map_err(|_| AssetError::Format("json chunk is not utf-8".into()))?;
                json = Some(text.trim_end_matches([' ', '\0']).to_string());
            }
            BIN_CHUNK => bin = &bytes[start..end],
            _ => {} // unknown chunks are skipped, as the spec requires
        }
        offset = end;
    }
    if offset != length {
        return Err(AssetError::Format(format!("chunk layout ends at {offset}, glb length is {length}")));
    }
    let json = json.ok_or_else(|| AssetError::Format("glb has no json chunk".into()))?;
    Ok((json, bin))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, AssetError> {
    let s = bytes.get(at..at + 4).ok_or_else(|| AssetError::Format(format!("read past end at {at}")))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

// --- document ------------------------------------------------------------------------------------

struct Gltf<'a> {
    doc: &'a Value,
    bin: &'a [u8],
    base_dir: Option<&'a std::path::Path>,
}

fn build_model(name: &str, doc: &Value, bin: &[u8]) -> Result<ImportedModel, AssetError> {
    build_model_with_base(name, doc, bin, None)
}

fn build_model_with_base(
    name: &str,
    doc: &Value,
    bin: &[u8],
    base_dir: Option<&std::path::Path>,
) -> Result<ImportedModel, AssetError> {
    let g = Gltf { doc, bin, base_dir };
    let materials = g.materials()?;
    let nodes = g.nodes()?;
    let skins = g.skins(&nodes)?;
    let clips = g.animations(&nodes, &skins)?;
    let mut model = ImportedModel {
        name: name.to_string(),
        parts: Vec::new(),
        materials,
        warnings: Vec::new(),
        skins,
        clips,
    };
    let scene = g.scene_roots()?;
    let mut world = vec![Mat4::IDENTITY; nodes.len()];
    let mut seen = vec![false; nodes.len()];
    let mut warned_attrs = std::collections::BTreeSet::new();
    for root in &scene {
        walk(*root, Mat4::IDENTITY, &nodes, &mut world, &mut seen, &g, &mut model, &mut warned_attrs)?;
    }
    Ok(model)
}

struct NodeInfo {
    name: String,
    mesh: Option<usize>,
    skin: Option<usize>,
    children: Vec<usize>,
    parent: Option<usize>,
    local: Mat4,
    /// True when the node carries a truthy `extras.nocturne_socket`.
    socket_extra: bool,
    /// Optional socket name from a string `extras.nocturne_socket`.
    socket_name: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn walk(
    index: usize,
    parent: Mat4,
    nodes: &[NodeInfo],
    world: &mut [Mat4],
    seen: &mut [bool],
    g: &Gltf<'_>,
    model: &mut ImportedModel,
    warned_attrs: &mut std::collections::BTreeSet<String>,
) -> Result<(), AssetError> {
    if index >= nodes.len() {
        return Err(AssetError::Format(format!("node index {index} out of range")));
    }
    if seen[index] {
        return Err(AssetError::Format(format!("node {index} appears twice (cycle or shared child)")));
    }
    seen[index] = true;
    let here = parent * nodes[index].local;
    world[index] = here;
    if let Some(mesh) = nodes[index].mesh {
        for (prim, mesh, has_wind, skin_data) in g.mesh_primitives(mesh, &mut model.warnings, warned_attrs)? {
            model.parts.push(ImportedPart {
                name: nodes[index].name.clone(),
                mesh,
                material: prim.min(model.materials.len().saturating_sub(1)),
                local: transform_from_matrix(here),
                has_wind,
                skin_index: nodes[index].skin,
                skin_data,
            });
        }
    }
    for &child in &nodes[index].children {
        walk(child, here, nodes, world, seen, g, model, warned_attrs)?;
    }
    Ok(())
}

impl<'a> Gltf<'a> {
    fn arr(&self, key: &str) -> Result<&'a [Value], AssetError> {
        match self.doc.get_some(key) {
            Some(v) => v.as_array().ok_or_else(|| AssetError::Format(format!("{key} is not an array"))),
            None => Ok(&[]),
        }
    }

    fn nodes(&self) -> Result<Vec<NodeInfo>, AssetError> {
        let mut out = Vec::new();
        for (i, n) in self.arr("nodes")?.iter().enumerate() {
            let children = match n.array_field("children") {
                Some(c) => c.iter().map(|v| v.usize()).collect::<Result<Vec<_>, _>>().map_err(|e| AssetError::Format(e.0))?,
                None => Vec::new(),
            };
            let extras = n.get("extras");
            let socket_val = extras.and_then(|e| e.get_some("nocturne_socket"));
            let socket_extra = match socket_val {
                Some(Value::Bool(b)) => *b,
                Some(Value::String(s)) => !s.is_empty(),
                Some(Value::Object(_)) | Some(Value::Number(_)) => true,
                _ => false,
            };
            let socket_name = socket_val.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            out.push(NodeInfo {
                name: n.str_field("name").unwrap_or(&format!("node{i}")).to_string(),
                mesh: n.u32_field("mesh").map_err(|e| AssetError::Format(e.0))?.map(|m| m as usize),
                skin: n.u32_field("skin").map_err(|e| AssetError::Format(e.0))?.map(|s| s as usize),
                children,
                parent: None,
                local: node_matrix(n)?,
                socket_extra,
                socket_name,
            });
        }
        // Record each node's parent now that every index is known.
        let mut parents = vec![None; out.len()];
        for (i, n) in out.iter().enumerate() {
            for &c in &n.children {
                if let Some(slot) = parents.get_mut(c) {
                    *slot = Some(i);
                }
            }
        }
        for (i, p) in parents.into_iter().enumerate() {
            out[i].parent = p;
        }
        Ok(out)
    }

    fn scene_roots(&self) -> Result<Vec<usize>, AssetError> {
        let scenes = self.arr("scenes")?;
        if scenes.is_empty() {
            // No scene: take every node that nobody lists as a child.
            let nodes = self.arr("nodes")?;
            let mut child = vec![false; nodes.len()];
            for n in nodes {
                if let Some(cs) = n.array_field("children") {
                    for c in cs {
                        let i = c.usize().map_err(|e| AssetError::Format(e.0))?;
                        if let Some(slot) = child.get_mut(i) {
                            *slot = true;
                        }
                    }
                }
            }
            return Ok(child.iter().enumerate().filter(|(_, c)| !**c).map(|(i, _)| i).collect());
        }
        let idx = self.doc.u32_field("scene").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
        let scene = scenes.get(idx).ok_or_else(|| AssetError::Format(format!("scene {idx} missing")))?;
        match scene.array_field("nodes") {
            Some(ns) => ns.iter().map(|v| v.usize().map_err(|e| AssetError::Format(e.0))).collect(),
            None => Ok(Vec::new()),
        }
    }

    /// Primitives of one mesh: (material index, mesh, has_wind, skin_data). Non-triangle primitives are skipped.
    fn mesh_primitives(
        &self,
        mesh: usize,
        warnings: &mut Vec<String>,
        warned_attrs: &mut std::collections::BTreeSet<String>,
    ) -> Result<Vec<(usize, MeshData, bool, Option<SkinVertexData>)>, AssetError> {
        let meshes = self.arr("meshes")?;
        let m = meshes.get(mesh).ok_or_else(|| AssetError::Format(format!("mesh {mesh} missing")))?;
        let prims = m.array_field("primitives").unwrap_or(&[]);
        let mut out = Vec::new();
        for prim in prims {
            let mode = prim.u32_field("mode").map_err(|e| AssetError::Format(e.0))?.unwrap_or(4);
            if !(4..=6).contains(&mode) {
                // Points (0) and lines (1, 2, 3) are not drawable here. Skip the primitive.
                continue;
            }
            let attrs = prim.get("attributes").and_then(Value::as_object).ok_or_else(|| {
                AssetError::Format("primitive has no attributes".into())
            })?;
            // Custom attributes (glTF reserves names starting with '_') we do not read are reported once per name.
            for name in attrs.keys() {
                if name.starts_with('_') && name != "_WIND" && warned_attrs.insert(name.clone()) {
                    warnings.push(format!("custom vertex attribute {name} is skipped"));
                }
            }
            let position_acc = accessor_index(attrs, "POSITION")?.ok_or_else(|| {
                AssetError::Format("primitive has no POSITION".into())
            })?;
            let positions = self.accessor_vec3(position_acc)?;
            let count = positions.len();
            if count == 0 {
                continue;
            }

            let normals = match accessor_index(attrs, "NORMAL")? {
                Some(a) => self.accessor_vec3(a)?,
                None => compute_normals(&positions, &self.indices_of(prim, count)?),
            };
            let mut uvs = match accessor_index(attrs, "TEXCOORD_0")? {
                Some(a) => self.accessor_vec2(a)?,
                None => vec![[0.0, 0.0]; count],
            };
            if uvs.len() != count {
                uvs.resize(count, [0.0, 0.0]);
            }
            let mut colors = match accessor_index(attrs, "COLOR_0")? {
                Some(a) => self.accessor_color(a, count)?,
                None => vec![[1.0, 1.0, 1.0, 1.0]; count],
            };
            let wind = match accessor_index(attrs, "_WIND")? {
                Some(a) => Some(self.accessor_vec4(a)?),
                None => None,
            };
            let has_wind = wind.is_some();
            if let Some(wind) = &wind {
                // _WIND = (base-to-tip weight, phase, flexibility, span). The renderer only has one wind
                // weight channel (vertex colour alpha), so store weight * flexibility there.
                for (i, color) in colors.iter_mut().enumerate() {
                    if let Some(v) = wind.get(i) {
                        color[3] = (v[0] * v[2]).clamp(0.0, 1.0);
                    }
                }
            }
            let indices = self.indices_of(prim, count)?;
            let triangles = triangulate(mode, &indices);

            let tangents = match accessor_index(attrs, "TANGENT")? {
                Some(a) => self.accessor_vec4(a)?,
                None => compute_tangents(&positions, &normals, &uvs, &triangles),
            };

            let joints_acc = accessor_index(attrs, "JOINTS_0")?;
            let weights_acc = accessor_index(attrs, "WEIGHTS_0")?;
            let skin_data = if joints_acc.is_some() || weights_acc.is_some() {
                let joints = match joints_acc {
                    Some(a) => self.accessor_joints(a)?,
                    None => vec![[0u16; 4]; count],
                };
                let weights = match weights_acc {
                    Some(a) => self.accessor_vec4(a)?,
                    None => vec![[1.0, 0.0, 0.0, 0.0]; count],
                };
                let mut sd = SkinVertexData { joints, weights };
                normalize_skin_weights(&mut sd, count);
                Some(sd)
            } else {
                None
            };

            let mut mesh = MeshData { positions, normals, tangents, uvs, colors, indices: triangles };
            mesh.fill_missing();
            let material = prim.u32_field("material").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
            out.push((material, mesh, has_wind, skin_data));
        }
        Ok(out)
    }

    fn accessor_joints(&self, index: usize) -> Result<Vec<[u16; 4]>, AssetError> {
        let a = self.accessor_raw(index)?;
        if a.comps < 4 {
            return Err(AssetError::Format(format!("JOINTS_0 accessor {index} has {} components, need 4", a.comps)));
        }
        Ok(a.values.chunks(a.comps).map(|c| {
            [
                c[0].round().clamp(0.0, 65535.0) as u16,
                c[1].round().clamp(0.0, 65535.0) as u16,
                c[2].round().clamp(0.0, 65535.0) as u16,
                c[3].round().clamp(0.0, 65535.0) as u16,
            ]
        }).collect())
    }

    fn accessor_mat4(&self, index: usize) -> Result<Vec<Mat4>, AssetError> {
        let a = self.accessor_raw(index)?;
        if a.comps < 16 {
            return Err(AssetError::Format(format!("accessor {index} has {} components, need 16 for MAT4", a.comps)));
        }
        Ok(a.values.chunks(a.comps).map(|c| {
            Mat4::from_cols_array(&[
                c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15],
            ])
        }).collect())
    }

    fn skins(&self, nodes: &[NodeInfo]) -> Result<Vec<ImportedSkin>, AssetError> {
        let list = self.arr("skins")?;
        let mut out = Vec::with_capacity(list.len());
        for (si, s) in list.iter().enumerate() {
            let name = s.str_field("name").unwrap_or(&format!("skin{si}")).to_string();
            let joint_nodes: Vec<usize> = match s.array_field("joints") {
                Some(a) => a.iter().map(|v| v.usize().map_err(|e| AssetError::Format(e.0))).collect::<Result<Vec<_>, _>>()?,
                None => Vec::new(),
            };
            let ibms = match s.u32_field("inverseBindMatrices").map_err(|e| AssetError::Format(e.0))? {
                Some(a) => self.accessor_mat4(a as usize)?,
                None => Vec::new(),
            };
            let mut joints = Vec::with_capacity(joint_nodes.len());
            let mut joint_of_node = BTreeMap::new();
            for &n in &joint_nodes {
                if n >= nodes.len() {
                    return Err(AssetError::Format(format!("skin {si} joint node {n} out of range")));
                }
                if joint_of_node.insert(n, joints.len()).is_none() {
                    joints.push(ImportedJoint {
                        name: nodes[n].name.clone(),
                        node_index: n,
                        parent: None,
                        bind_local: transform_from_matrix(nodes[n].local),
                        inverse_bind: Mat4::IDENTITY,
                    });
                }
            }
            // Resolve parent joint indices and inverse bind matrices.
            for (ji, joint) in joints.iter_mut().enumerate() {
                let mut cur = nodes[joint.node_index].parent;
                while let Some(p) = cur {
                    if let Some(&pj) = joint_of_node.get(&p) {
                        joint.parent = Some(pj);
                        break;
                    }
                    cur = nodes.get(p).and_then(|n| n.parent);
                }
                joint.inverse_bind = ibms.get(ji).copied().unwrap_or(Mat4::IDENTITY);
            }
            // Sockets: empty leaf children of joints, or any non-joint node carrying `extras.nocturne_socket`.
            let mut sockets = Vec::new();
            let mut socket_nodes = std::collections::BTreeSet::new();
            for (ji, joint) in joints.iter().enumerate() {
                let n = &nodes[joint.node_index];
                for &c in &n.children {
                    let child = &nodes[c];
                    let empty_leaf = child.mesh.is_none() && child.children.is_empty();
                    if !joint_of_node.contains_key(&c) && (empty_leaf || child.socket_extra) {
                        if socket_nodes.insert(c) {
                            sockets.push(ImportedSocket {
                                name: child.socket_name.clone().unwrap_or_else(|| child.name.clone()),
                                joint_index: ji,
                                local: transform_from_matrix(child.local),
                            });
                        }
                    }
                }
            }
            for (ni, node) in nodes.iter().enumerate() {
                if !node.socket_extra || joint_of_node.contains_key(&ni) || node.mesh.is_some() || socket_nodes.contains(&ni) {
                    continue;
                }
                // Attach an extras-marked socket to its nearest joint ancestor.
                let mut cur = node.parent;
                let mut owner = None;
                while let Some(p) = cur {
                    if let Some(&pj) = joint_of_node.get(&p) {
                        owner = Some(pj);
                        break;
                    }
                    cur = nodes.get(p).and_then(|n| n.parent);
                }
                if let Some(ji) = owner {
                    socket_nodes.insert(ni);
                    sockets.push(ImportedSocket {
                        name: node.socket_name.clone().unwrap_or_else(|| node.name.clone()),
                        joint_index: ji,
                        local: transform_from_matrix(node.local),
                    });
                }
            }
            out.push(ImportedSkin { name, joints, sockets });
        }
        Ok(out)
    }

    fn animations(&self, nodes: &[NodeInfo], skins: &[ImportedSkin]) -> Result<Vec<ImportedClip>, AssetError> {
        let list = self.arr("animations")?;
        let mut out = Vec::with_capacity(list.len());
        for (ai, a) in list.iter().enumerate() {
            let name = a.str_field("name").unwrap_or(&format!("anim{ai}")).to_string();
            let samplers = a.array_field("samplers").unwrap_or(&[]);
            let mut channels = Vec::new();
            let mut duration = 0.0f32;
            for ch in a.array_field("channels").unwrap_or(&[]) {
                let Some(sampler_idx) = ch.u32_field("sampler").map_err(|e| AssetError::Format(e.0))? else { continue };
                let Some(sampler) = samplers.get(sampler_idx as usize) else { continue };
                let Some(target) = ch.get("target") else { continue };
                let Some(node) = target.u32_field("node").map_err(|e| AssetError::Format(e.0))? else { continue };
                let path = target.str_field("path").unwrap_or("");
                let node_index = node as usize;
                if node_index >= nodes.len() {
                    continue;
                }
                // Map the target node to (skin, joint index); prefer the first skin that contains it.
                let mut joint_index = None;
                for skin in skins {
                    if let Some(pos) = skin.joints.iter().position(|j| j.node_index == node_index) {
                        joint_index = Some(pos);
                        break;
                    }
                }
                let Some(joint_index) = joint_index else { continue };
                let Some(input) = sampler.u32_field("input").map_err(|e| AssetError::Format(e.0))? else { continue };
                let Some(output) = sampler.u32_field("output").map_err(|e| AssetError::Format(e.0))? else { continue };
                let input_data = self.accessor_raw(input as usize)?;
                let times: Vec<f32> = input_data.values.chunks(input_data.comps).map(|c| c[0]).collect();
                let interp = match sampler.str_field("interpolation").unwrap_or("LINEAR") {
                    "STEP" => ImportedInterpolation::Step,
                    "CUBICSPLINE" => ImportedInterpolation::CubicSpline,
                    _ => ImportedInterpolation::Linear,
                };
                let target_values = match path {
                    "translation" => ImportedChannelTarget::Translation(self.accessor_vec3(output as usize)?),
                    "rotation" => ImportedChannelTarget::Rotation(self.accessor_vec4(output as usize)?),
                    "scale" => ImportedChannelTarget::Scale(self.accessor_vec3(output as usize)?),
                    _ => continue,
                };
                if let Some(&t) = times.last() {
                    if t.is_finite() {
                        duration = duration.max(t);
                    }
                }
                channels.push(ImportedAnimChannel { joint_index, times, interpolation: interp, target: target_values });
            }
            out.push(ImportedClip { name, duration_s: duration, channels });
        }
        Ok(out)
    }

    fn indices_of(&self, prim: &Value, vertex_count: usize) -> Result<Vec<u32>, AssetError> {
        match prim.u32_field("indices").map_err(|e| AssetError::Format(e.0))? {
            Some(a) => self.accessor_indices(a as usize),
            None => Ok((0..vertex_count as u32).collect()),
        }
    }

    fn materials(&self) -> Result<Vec<ImportedMaterial>, AssetError> {
        let list = self.arr("materials")?;
        if list.is_empty() {
            return Ok(vec![ImportedMaterial {
                name: "default".into(),
                base_color: [1.0, 1.0, 1.0, 1.0],
                metallic: 1.0,
                roughness: 1.0,
                ..ImportedMaterial::default()
            }]);
        }
        let mut out = Vec::with_capacity(list.len());
        for (i, m) in list.iter().enumerate() {
            out.push(self.material(i, m)?);
        }
        Ok(out)
    }

    fn material(&self, index: usize, m: &Value) -> Result<ImportedMaterial, AssetError> {
        let pbr = m.get("pbrMetallicRoughness");
        let base_color = match pbr.and_then(|p| p.array_field("baseColorFactor")) {
            Some(a) => read_f32s(a, 4, 1.0)?,
            None => vec![1.0, 1.0, 1.0, 1.0],
        };
        let metallic = pbr.and_then(|p| p.get("metallicFactor")).map(|v| v.f64().map(|n| n as f32)).transpose()
            .map_err(|e| AssetError::Format(e.0))?.unwrap_or(1.0);
        let roughness = pbr.and_then(|p| p.get("roughnessFactor")).map(|v| v.f64().map(|n| n as f32)).transpose()
            .map_err(|e| AssetError::Format(e.0))?.unwrap_or(1.0);

        let mut strength = 1.0f32;
        if let Some(ext) = m.get("extensions").and_then(|e| e.get("KHR_materials_emissive_strength")) {
            if let Some(s) = ext.get("emissiveStrength") {
                strength = s.f64().map_err(|e| AssetError::Format(e.0))? as f32;
            }
        }
        let emissive = match m.array_field("emissiveFactor") {
            Some(a) => {
                let e = read_f32s(a, 3, 0.0)?;
                [e[0] * strength, e[1] * strength, e[2] * strength]
            }
            None => [0.0, 0.0, 0.0],
        };

        let alpha = m.str_field("alphaMode").unwrap_or("OPAQUE");
        let transmissive = m.get("extensions").and_then(|e| e.get("KHR_materials_transmission")).is_some();
        let translucent = alpha == "BLEND" || transmissive;

        let albedo = self.texture_of(pbr.and_then(|p| p.get("baseColorTexture")), true)?;
        let double_sided = m.get("doubleSided").map(|v| v.bool()).transpose().map_err(|e| AssetError::Format(e.0))?.unwrap_or(false);
        let albedo_has_alpha = self.texture_has_alpha(pbr.and_then(|p| p.get("baseColorTexture")))?
            || albedo.as_ref().is_some_and(|t| t.pixels.chunks_exact(4).any(|p| p[3] < 255));
        let alpha_cutoff = match alpha {
            "MASK" => Some(m.f32_field("alphaCutoff", 0.5).map_err(|e| AssetError::Format(e.0))?),
            // No mesh blending in the engine: an alpha-blended material with real alpha is drawn as a cut-out.
            "BLEND" if albedo_has_alpha => Some(0.5),
            _ => None,
        };
        let normal_info = m.get("normalTexture");
        let normal_scale = normal_info.and_then(|n| n.get("scale")).map(|v| v.f64().map(|n| n as f32)).transpose()
            .map_err(|e| AssetError::Format(e.0))?.unwrap_or(1.0);
        let mut normal = self.texture_of(normal_info, false)?;
        if (normal_scale - 1.0).abs() > 1e-4 {
            if let Some(tex) = normal.as_mut() {
                apply_normal_scale(tex, normal_scale);
            }
        }
        let orm = self.orm_texture(
            pbr.and_then(|p| p.get("metallicRoughnessTexture")),
            m.get("occlusionTexture"),
        )?;

        Ok(ImportedMaterial {
            name: m.str_field("name").unwrap_or(&format!("material{index}")).to_string(),
            base_color: [base_color[0], base_color[1], base_color[2], base_color[3]],
            metallic,
            roughness,
            emissive,
            albedo,
            normal,
            orm,
            translucent,
            alpha_cutoff,
            double_sided,
        })
    }

    /// glTF metallicRoughnessTexture: G = roughness, B = metallic. occlusionTexture: R = occlusion.
    /// Packed into the engine layout (R occlusion, G roughness, B metallic, A height = 128).
    fn orm_texture(&self, mr: Option<&Value>, occlusion: Option<&Value>) -> Result<Option<TextureData>, AssetError> {
        let mr_tex = self.texture_of(mr, false)?;
        let occ_tex = self.texture_of(occlusion, false)?;
        match (mr_tex, occ_tex) {
            (None, None) => Ok(None),
            (Some(mr), None) => Ok(Some(repack_orm(&mr, None))),
            (None, Some(occ)) => Ok(Some(repack_orm_occlusion_only(&occ))),
            (Some(mr), Some(occ)) => Ok(Some(repack_orm(&mr, Some(&occ)))),
        }
    }

    fn texture_of(&self, info: Option<&Value>, srgb: bool) -> Result<Option<TextureData>, AssetError> {
        let Some(info) = info else { return Ok(None) };
        // The index names an entry of `textures`, which points at an `images` entry.
        let texture_index = match info.u32_field("index").map_err(|e| AssetError::Format(e.0))? {
            Some(i) => i as usize,
            None => return Ok(None),
        };
        let textures = self.arr("textures")?;
        let texture = match textures.get(texture_index) {
            Some(t) => t,
            None => return Ok(None),
        };
        let image_index = match texture.u32_field("source").map_err(|e| AssetError::Format(e.0))? {
            Some(i) => i as usize,
            None => return Ok(None),
        };
        match self.image(image_index) {
            Ok(mut tex) => {
                tex.kind = if srgb { TextureKind::Srgb } else { TextureKind::Linear };
                Ok(Some(tex))
            }
            Err(AssetError::Unsupported(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// True when the PNG behind a texture carries an alpha channel or transparency chunk.
    fn texture_has_alpha(&self, info: Option<&Value>) -> Result<bool, AssetError> {
        let Some(info) = info else { return Ok(false) };
        let Some(texture_index) = info.u32_field("index").map_err(|e| AssetError::Format(e.0))? else { return Ok(false) };
        let textures = self.arr("textures")?;
        let Some(texture) = textures.get(texture_index as usize) else { return Ok(false) };
        let Some(image_index) = texture.u32_field("source").map_err(|e| AssetError::Format(e.0))? else { return Ok(false) };
        let images = self.arr("images")?;
        let Some(image) = images.get(image_index as usize) else { return Ok(false) };
        let bytes = if let Some(uri) = image.str_field("uri") {
            uri_bytes(uri, self.base_dir)?
        } else if let Some(view) = image.u32_field("bufferView").map_err(|e| AssetError::Format(e.0))? {
            self.buffer_view_bytes(view as usize)?.to_vec()
        } else {
            return Ok(false);
        };
        if bytes.len() < 26 || bytes[..8] != [137, 80, 78, 71, 13, 10, 26, 10] || &bytes[12..16] != b"IHDR" {
            return Ok(false);
        }
        let color_type = bytes[25];
        if color_type == 4 || color_type == 6 {
            return Ok(true);
        }
        // Palette / truecolour / grayscale images can still carry a tRNS chunk.
        let mut off = 8usize;
        while off + 12 <= bytes.len() {
            let len = u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as usize;
            let kind = &bytes[off + 4..off + 8];
            if kind == b"tRNS" {
                return Ok(true);
            }
            if kind == b"IEND" {
                break;
            }
            off = match off.checked_add(12).and_then(|v| v.checked_add(len)) {
                Some(v) => v,
                None => break,
            };
        }
        Ok(false)
    }

    fn image(&self, index: usize) -> Result<TextureData, AssetError> {
        let images = self.arr("images")?;
        let image = images.get(index).ok_or_else(|| AssetError::Format(format!("image {index} missing")))?;
        let bytes = if let Some(uri) = image.str_field("uri") {
            uri_bytes(uri, self.base_dir)?
        } else if let Some(view) = image.u32_field("bufferView").map_err(|e| AssetError::Format(e.0))? {
            self.buffer_view_bytes(view as usize)?.to_vec()
        } else {
            return Err(AssetError::Format(format!("image {index} has neither uri nor bufferView")));
        };
        let mime = image.str_field("mimeType").unwrap_or("");
        if mime.contains("jpeg") || mime.contains("jpg") || bytes.starts_with(&[0xFF, 0xD8]) {
            return Err(AssetError::Unsupported(format!("image {index} is JPEG; only PNG is decoded")));
        }
        decode_png(&bytes).map_err(|e| AssetError::Format(format!("image {index}: {e}")))
    }

    fn buffer_view_bytes(&self, index: usize) -> Result<&'a [u8], AssetError> {
        let views = self.arr("bufferViews")?;
        let view = views.get(index).ok_or_else(|| AssetError::Format(format!("bufferView {index} missing")))?;
        let buffer = view.u32_field("buffer").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0);
        if buffer != 0 {
            return Err(AssetError::Unsupported(format!("buffer {buffer} is not the glb binary chunk")));
        }
        let offset = view.u32_field("byteOffset").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
        let length = view.u32_field("byteLength").map_err(|e| AssetError::Format(e.0))?
            .ok_or_else(|| AssetError::Format(format!("bufferView {index} has no byteLength")))? as usize;
        self.slice_buffer(offset, length, &format!("bufferView {index}"))
    }

    fn slice_buffer(&self, offset: usize, length: usize, what: &str) -> Result<&'a [u8], AssetError> {
        let end = offset.checked_add(length).ok_or_else(|| AssetError::Format(format!("{what}: length overflow")))?;
        self.bin.get(offset..end).ok_or_else(|| {
            AssetError::Format(format!("{what} spans {offset}..{end}, buffer is {}", self.bin.len()))
        })
    }

    fn accessor_raw(&self, index: usize) -> Result<AccessorData, AssetError> {
        let accessors = self.arr("accessors")?;
        let acc = accessors.get(index).ok_or_else(|| AssetError::Format(format!("accessor {index} missing")))?;
        let count = acc.u32_field("count").map_err(|e| AssetError::Format(e.0))?
            .ok_or_else(|| AssetError::Format(format!("accessor {index} has no count")))? as usize;
        let comp_type = acc.u32_field("componentType").map_err(|e| AssetError::Format(e.0))?
            .ok_or_else(|| AssetError::Format(format!("accessor {index} has no componentType")))?;
        let type_name = acc.str_field("type").unwrap_or("SCALAR");
        let comps = components_per_type(type_name)?;
        let comp_size = component_size(comp_type)?;
        let normalized = acc.get("normalized").map(|v| v.bool()).transpose().map_err(|e| AssetError::Format(e.0))?.unwrap_or(false);

        let dense = match acc.u32_field("bufferView").map_err(|e| AssetError::Format(e.0))? {
            Some(view_index) => {
                let view = view_index as usize;
                let views = self.arr("bufferViews")?;
                let v = views.get(view).ok_or_else(|| AssetError::Format(format!("bufferView {view} missing")))?;
                let stride = v.u32_field("byteStride").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
                let view_off = v.u32_field("byteOffset").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
                let view_len = v.u32_field("byteLength").map_err(|e| AssetError::Format(e.0))?
                    .ok_or_else(|| AssetError::Format("bufferView has no byteLength".into()))? as usize;
                let acc_off = acc.u32_field("byteOffset").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
                let tightly = comp_size * comps;
                let stride = if stride == 0 { tightly } else { stride };
                if stride < tightly {
                    return Err(AssetError::Format(format!("accessor {index} stride {stride} < element {tightly}")));
                }
                // The accessor's own byteOffset is relative to the buffer view, and the view's
                // declared byteLength must cover it (glTF 2.0, section 3.6.2.4).
                if acc_off > view_len {
                    return Err(AssetError::Format(format!("accessor {index} byteOffset {acc_off} past its buffer view")));
                }
                let bytes = self.slice_buffer(view_off, view_len, &format!("bufferView {view}"))?;
                read_elements(&bytes[acc_off..], 0, count, ElementLayout { comps, comp_size, stride, comp_type, normalized }).map_err(|e| {
                    AssetError::Format(format!("accessor {index}: {e}"))
                })?
            }
            None => vec![0.0; count * comps],
        };

        let mut data = dense;
        if let Some(sparse) = acc.get_some("sparse") {
            apply_sparse(&mut data, sparse, count, comps, self)?;
        }
        Ok(AccessorData { comps, values: data })
    }

    fn accessor_vec3(&self, index: usize) -> Result<Vec<[f32; 3]>, AssetError> {
        let a = self.accessor_raw(index)?;
        if a.comps < 3 {
            return Err(AssetError::Format(format!("accessor {index} has {} components, need 3", a.comps)));
        }
        Ok(a.values.chunks(a.comps).map(|c| [c[0], c[1], c[2]]).collect())
    }

    fn accessor_vec2(&self, index: usize) -> Result<Vec<[f32; 2]>, AssetError> {
        let a = self.accessor_raw(index)?;
        if a.comps < 2 {
            return Err(AssetError::Format(format!("accessor {index} has {} components, need 2", a.comps)));
        }
        Ok(a.values.chunks(a.comps).map(|c| [c[0], c[1]]).collect())
    }

    fn accessor_vec4(&self, index: usize) -> Result<Vec<[f32; 4]>, AssetError> {
        let a = self.accessor_raw(index)?;
        if a.comps < 4 {
            return Err(AssetError::Format(format!("accessor {index} has {} components, need 4", a.comps)));
        }
        Ok(a.values.chunks(a.comps).map(|c| [c[0], c[1], c[2], c[3]]).collect())
    }

    fn accessor_indices(&self, index: usize) -> Result<Vec<u32>, AssetError> {
        let a = self.accessor_raw(index)?;
        Ok(a.values.chunks(a.comps).map(|c| c[0].round().max(0.0) as u32).collect())
    }

    fn accessor_color(&self, index: usize, count: usize) -> Result<Vec<[f32; 4]>, AssetError> {
        let a = self.accessor_raw(index)?;
        let mut out = Vec::with_capacity(count);
        for c in a.values.chunks(a.comps) {
            out.push(match a.comps {
                3 => [c[0], c[1], c[2], 1.0],
                4 => [c[0], c[1], c[2], c[3]],
                n => return Err(AssetError::Format(format!("COLOR_0 has {n} components"))),
            });
        }
        out.resize(count, [1.0, 1.0, 1.0, 1.0]);
        Ok(out)
    }
}

struct AccessorData {
    comps: usize,
    values: Vec<f32>,
}

/// Pad skin attribute arrays to the vertex count and normalise each vertex's four weights to sum to 1.
pub fn normalize_skin_weights(skin: &mut SkinVertexData, vertex_count: usize) {
    if skin.joints.len() != vertex_count {
        skin.joints.resize(vertex_count, [0u16; 4]);
    }
    if skin.weights.len() != vertex_count {
        skin.weights.resize(vertex_count, [1.0, 0.0, 0.0, 0.0]);
    }
    for w in &mut skin.weights {
        let mut sum = 0.0f32;
        for v in w.iter_mut() {
            if !v.is_finite() || *v < 0.0 {
                *v = 0.0;
            }
            sum += *v;
        }
        if sum > 1e-8 {
            let inv = 1.0 / sum;
            for v in w.iter_mut() {
                *v *= inv;
            }
        } else {
            *w = [1.0, 0.0, 0.0, 0.0];
        }
    }
}

fn components_per_type(t: &str) -> Result<usize, AssetError> {
    match t {
        "SCALAR" => Ok(1),
        "VEC2" => Ok(2),
        "VEC3" => Ok(3),
        "VEC4" => Ok(4),
        "MAT2" => Ok(4),
        "MAT3" => Ok(9),
        "MAT4" => Ok(16),
        _ => Err(AssetError::Format(format!("unknown accessor type {t}"))),
    }
}

fn component_size(component_type: u32) -> Result<usize, AssetError> {
    match component_type {
        5120 | 5121 => Ok(1),
        5122 | 5123 => Ok(2),
        5125 | 5126 => Ok(4),
        _ => Err(AssetError::Format(format!("unknown componentType {component_type}"))),
    }
}

struct ElementLayout {
    comps: usize,
    comp_size: usize,
    stride: usize,
    comp_type: u32,
    normalized: bool,
}

fn read_elements(bytes: &[u8], offset: usize, count: usize, layout: ElementLayout) -> Result<Vec<f32>, String> {
    let ElementLayout { comps, comp_size, stride, comp_type, normalized } = layout;
    let need = if count == 0 {
        offset
    } else {
        offset.saturating_add((count - 1).saturating_mul(stride)).saturating_add(comp_size * comps)
    };
    if need > bytes.len() {
        return Err(format!("needs {need} bytes, buffer view has {}", bytes.len()));
    }
    let mut out = Vec::with_capacity(count * comps);
    for i in 0..count {
        let base = offset + i * stride;
        for c in 0..comps {
            let at = base + c * comp_size;
            out.push(read_component(bytes, at, comp_type, normalized)?);
        }
    }
    Ok(out)
}

fn read_component(bytes: &[u8], at: usize, comp_type: u32, normalized: bool) -> Result<f32, String> {
    let s = bytes.get(at..).ok_or_else(|| format!("component at {at} past end"))?;
    let v = match comp_type {
        5120 => {
            let n = *s.first().ok_or("truncated i8")? as i8;
            if normalized { (n as f32 / 127.0).max(-1.0) } else { n as f32 }
        }
        5121 => {
            let n = *s.first().ok_or("truncated u8")?;
            if normalized { n as f32 / 255.0 } else { n as f32 }
        }
        5122 => {
            let n = i16::from_le_bytes(two(s)?);
            if normalized { (n as f32 / 32767.0).max(-1.0) } else { n as f32 }
        }
        5123 => {
            let n = u16::from_le_bytes(two(s)?);
            if normalized { n as f32 / 65535.0 } else { n as f32 }
        }
        5125 => u32::from_le_bytes(four(s)?) as f32,
        5126 => f32::from_le_bytes(four(s)?),
        _ => return Err(format!("bad component type {comp_type}")),
    };
    Ok(v)
}

fn two(s: &[u8]) -> Result<[u8; 2], String> {
    Ok([*s.first().ok_or("truncated")?, *s.get(1).ok_or("truncated")?])
}
fn four(s: &[u8]) -> Result<[u8; 4], String> {
    Ok([*s.first().ok_or("truncated")?, *s.get(1).ok_or("truncated")?, *s.get(2).ok_or("truncated")?, *s.get(3).ok_or("truncated")?])
}

fn apply_sparse(data: &mut [f32], sparse: &Value, count: usize, comps: usize, g: &Gltf<'_>) -> Result<(), AssetError> {
    let n = sparse.u32_field("count").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
    let indices = sparse.get("indices").ok_or_else(|| AssetError::Format("sparse accessor has no indices".into()))?;
    let values = sparse.get("values").ok_or_else(|| AssetError::Format("sparse accessor has no values".into()))?;
    let idx_view = indices.u32_field("bufferView").map_err(|e| AssetError::Format(e.0))?
        .ok_or_else(|| AssetError::Format("sparse indices have no bufferView".into()))? as usize;
    let idx_off = indices.u32_field("byteOffset").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
    let idx_type = indices.u32_field("componentType").map_err(|e| AssetError::Format(e.0))?.unwrap_or(5125);
    let idx_size = component_size(idx_type)?;
    let idx_bytes = g.buffer_view_bytes(idx_view)?;
    let val_view = values.u32_field("bufferView").map_err(|e| AssetError::Format(e.0))?
        .ok_or_else(|| AssetError::Format("sparse values have no bufferView".into()))? as usize;
    let val_off = values.u32_field("byteOffset").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0) as usize;
    let val_bytes = g.buffer_view_bytes(val_view)?;
    let elem = comps * 4;
    for i in 0..n {
        let at = idx_off + i * idx_size;
        let index = read_component(idx_bytes, at, idx_type, false).map_err(AssetError::Format)? as usize;
        if index >= count {
            return Err(AssetError::Format(format!("sparse index {index} >= count {count}")));
        }
        let src = val_off + i * elem;
        for c in 0..comps {
            let b = val_bytes.get(src + c * 4..src + c * 4 + 4).ok_or_else(|| {
                AssetError::Format("sparse values run past their buffer view".into())
            })?;
            data[index * comps + c] = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        }
    }
    Ok(())
}

fn accessor_index(attrs: &BTreeMap<String, Value>, name: &str) -> Result<Option<usize>, AssetError> {
    match attrs.get(name) {
        Some(v) => Ok(Some(v.usize().map_err(|e| AssetError::Format(e.0))?)),
        None => Ok(None),
    }
}

// --- geometry ------------------------------------------------------------------------------------

/// Strip and fan primitives become plain triangle lists. glTF winding is
/// counter-clockwise, matching the engine, so the order is kept.
fn triangulate(mode: u32, indices: &[u32]) -> Vec<u32> {
    match mode {
        4 => indices.to_vec(),
        5 => {
            let mut out = Vec::new();
            for i in 0..indices.len().saturating_sub(2) {
                if indices[i] == indices[i + 1] || indices[i + 1] == indices[i + 2] || indices[i] == indices[i + 2] {
                    continue; // degenerate stitch
                }
                if i % 2 == 0 {
                    out.extend_from_slice(&[indices[i], indices[i + 1], indices[i + 2]]);
                } else {
                    out.extend_from_slice(&[indices[i + 1], indices[i], indices[i + 2]]);
                }
            }
            out
        }
        6 => {
            let mut out = Vec::new();
            if indices.len() >= 3 {
                for i in 1..indices.len() - 1 {
                    out.extend_from_slice(&[indices[0], indices[i], indices[i + 1]]);
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

fn compute_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![Vec3::ZERO; positions.len()];
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        let pa = Vec3::from_array(positions[a]);
        let n = (Vec3::from_array(positions[b]) - pa).cross(Vec3::from_array(positions[c]) - pa);
        acc[a] += n;
        acc[b] += n;
        acc[c] += n;
    }
    acc.into_iter().map(|n| n.normalize_or(Vec3::Y).to_array()).collect()
}

/// Per-vertex tangents from texture coordinates. The accumulation is the
/// Lengyel/Mikkelsen one: each triangle contributes a tangent proportional to its
/// UV edge, and the result is Gram-Schmidt orthogonalised against the normal.
/// `w` is the bitangent handedness, so `bitangent = cross(normal, tangent) * w`.
fn compute_tangents(positions: &[[f32; 3]], normals: &[[f32; 3]], uvs: &[[f32; 2]], indices: &[u32]) -> Vec<[f32; 4]> {
    let mut acc = vec![Vec3::ZERO; positions.len()];
    let mut acc_b = vec![Vec3::ZERO; positions.len()];
    for tri in indices.chunks_exact(3) {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids.iter().any(|&i| i >= positions.len() || i >= uvs.len()) {
            continue;
        }
        let p0 = Vec3::from_array(positions[ids[0]]);
        let p1 = Vec3::from_array(positions[ids[1]]);
        let p2 = Vec3::from_array(positions[ids[2]]);
        let uv0 = uvs[ids[0]];
        let uv1 = uvs[ids[1]];
        let uv2 = uvs[ids[2]];
        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let duv1 = [uv1[0] - uv0[0], uv1[1] - uv0[1]];
        let duv2 = [uv2[0] - uv0[0], uv2[1] - uv0[1]];
        let det = duv1[0] * duv2[1] - duv1[1] * duv2[0];
        if det.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / det;
        let t = (e1 * duv2[1] - e2 * duv1[1]) * r;
        let b = (e2 * duv1[0] - e1 * duv2[0]) * r;
        for id in ids {
            acc[id] += t;
            acc_b[id] += b;
        }
    }
    let mut out = Vec::with_capacity(positions.len());
    for i in 0..positions.len() {
        let n = normals.get(i).map(|n| Vec3::from_array(*n)).unwrap_or(Vec3::Y).normalize_or(Vec3::Y);
        let mut t = acc[i];
        t -= n * n.dot(t);
        if t.length_squared() < 1e-12 {
            t = orthogonal(n);
        }
        t = t.normalize();
        let w = if n.cross(t).dot(acc_b[i]) < 0.0 { -1.0 } else { 1.0 };
        out.push([t.x, t.y, t.z, w]);
    }
    out
}

fn orthogonal(n: Vec3) -> Vec3 {
    if n.x.abs() < 0.9 { Vec3::X.cross(n) } else { Vec3::Y.cross(n) }
}

fn node_matrix(n: &Value) -> Result<Mat4, AssetError> {
    if let Some(m) = n.array_field("matrix") {
        let v = read_f32s(m, 16, 0.0)?;
        return Ok(Mat4::from_cols_array(&[
            v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12], v[13], v[14], v[15],
        ]));
    }
    let t = match n.array_field("translation") {
        Some(a) => read_f32s(a, 3, 0.0)?,
        None => vec![0.0; 3],
    };
    let r = match n.array_field("rotation") {
        Some(a) => read_f32s(a, 4, 0.0)?,
        None => vec![0.0, 0.0, 0.0, 1.0],
    };
    let s = match n.array_field("scale") {
        Some(a) => read_f32s(a, 3, 1.0)?,
        None => vec![1.0; 3],
    };
    let rot = Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize();
    Ok(Mat4::from_scale_rotation_translation(Vec3::new(s[0], s[1], s[2]), rot, Vec3::new(t[0], t[1], t[2])))
}

/// Decompose a glTF node matrix back into T*R*S. glTF forbids skew, so the polar
/// decomposition is just normalising the column vectors; a negative determinant flips
/// the X scale, which is how mirrored meshes survive the round trip.
fn transform_from_matrix(m: Mat4) -> Transform {
    let t = m.w_axis.truncate();
    let c0 = m.x_axis.truncate();
    let c1 = m.y_axis.truncate();
    let c2 = m.z_axis.truncate();
    let mut sx = c0.length();
    let sy = c1.length();
    let sz = c2.length();
    if m.determinant() < 0.0 {
        sx = -sx;
    }
    let rot = if sx.abs() < 1e-8 || sy < 1e-8 || sz < 1e-8 {
        Quat::IDENTITY
    } else {
        let rm = glam::Mat3::from_cols(c0 / sx, c1 / sy, c2 / sz);
        Quat::from_mat3(&rm).normalize()
    };
    Transform { pos: t, rot, scale: Vec3::new(sx, sy, sz) }
}

fn read_f32s(a: &[Value], n: usize, fill: f32) -> Result<Vec<f32>, AssetError> {
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(match a.get(i) {
            Some(v) => v.f64().map_err(|e| AssetError::Format(e.0))? as f32,
            None => fill,
        });
    }
    Ok(out)
}

fn uri_bytes(uri: &str, base_dir: Option<&std::path::Path>) -> Result<Vec<u8>, AssetError> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_meta, data) = rest.split_once(',').ok_or_else(|| AssetError::Format("data uri has no comma".into()))?;
        return decode_base64(data).map_err(|e| AssetError::Format(format!("bad base64: {e}")));
    }
    if uri.contains("://") {
        return Err(AssetError::Unsupported(format!("external uri {uri} is not a local path")));
    }
    let dir = base_dir.ok_or_else(|| AssetError::Format(format!("relative uri {uri} but no base directory")))?;
    let decoded = percent_decode(uri);
    let path = dir.join(&decoded);
    std::fs::read(&path).map_err(|e| AssetError::Io(format!("{}: {e}", path.display())))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_base64(data: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("bad base64 byte {}", b as char)),
        }
    }
    let clean: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut i = 0;
    while i + 4 <= clean.len() {
        let (a, b, c, d) = (clean[i], clean[i + 1], clean[i + 2], clean[i + 3]);
        let av = val(a)?;
        let bv = val(b)?;
        out.push((av << 2) | (bv >> 4));
        if c != b'=' {
            let cv = val(c)?;
            out.push((bv << 4) | (cv >> 2));
            if d != b'=' {
                let dv = val(d)?;
                out.push((cv << 6) | dv);
            }
        }
        i += 4;
    }
    if i != clean.len() {
        return Err("base64 length is not a multiple of 4".into());
    }
    Ok(out)
}

fn repack_orm(mr: &TextureData, occlusion: Option<&TextureData>) -> TextureData {
    let mut out = TextureData::new(mr.width, mr.height, TextureKind::Linear);
    for y in 0..mr.height {
        for x in 0..mr.width {
            let p = mr.get(x, y);
            let occ = occlusion
                .filter(|o| o.width == mr.width && o.height == mr.height)
                .map(|o| o.get(x, y)[0])
                .unwrap_or(255);
            // glTF: G roughness, B metallic. Engine: R occlusion, G roughness, B metallic, A height.
            out.put(x, y, [occ, p[1], p[2], 128]);
        }
    }
    out
}

fn repack_orm_occlusion_only(occ: &TextureData) -> TextureData {
    let mut out = TextureData::new(occ.width, occ.height, TextureKind::Linear);
    for y in 0..occ.height {
        for x in 0..occ.width {
            out.put(x, y, [occ.get(x, y)[0], 255, 0, 128]);
        }
    }
    out
}

/// glTF normal scale multiplies the XY deviation from flat. Applied once at import.
fn apply_normal_scale(tex: &mut TextureData, scale: f32) {
    for px in tex.pixels.chunks_exact_mut(4) {
        let x = (px[0] as f32 / 255.0) * 2.0 - 1.0;
        let y = (px[1] as f32 / 255.0) * 2.0 - 1.0;
        let z = (px[2] as f32 / 255.0) * 2.0 - 1.0;
        let n = Vec3::new(x * scale, y * scale, z).normalize_or(Vec3::Z);
        px[0] = ((n.x * 0.5 + 0.5) * 255.0).round() as u8;
        px[1] = ((n.y * 0.5 + 0.5) * 255.0).round() as u8;
        px[2] = ((n.z * 0.5 + 0.5) * 255.0).round() as u8;
    }
}

// --- hygiene -------------------------------------------------------------------------------------

/// Drop triangles that are degenerate, contain an out-of-range index or a NaN
/// vertex; renormalise normals and tangents that are not unit length. Everything
/// found is recorded on `warnings` rather than failing the load.
pub fn clean_model(model: &mut ImportedModel) {
    for part in &mut model.parts {
        let n = part.mesh.positions.len();
        if let Some(skin) = part.skin_data.as_mut() {
            normalize_skin_weights(skin, n);
        }
        let mut keep = Vec::with_capacity(part.mesh.indices.len());
        let mut dropped_range = 0u32;
        let mut dropped_degen = 0u32;
        let mut dropped_nan = 0u32;
        for tri in part.mesh.indices.chunks_exact(3) {
            let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            if ids.iter().any(|&i| i >= n) {
                dropped_range += 1;
                continue;
            }
            if ids.iter().any(|&i| part.mesh.positions[i].iter().any(|c| !c.is_finite())) {
                dropped_nan += 1;
                continue;
            }
            let area = {
                let a = Vec3::from_array(part.mesh.positions[ids[0]]);
                let b = Vec3::from_array(part.mesh.positions[ids[1]]);
                let c = Vec3::from_array(part.mesh.positions[ids[2]]);
                (b - a).cross(c - a).length()
            };
            if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] || area < 1e-12 {
                dropped_degen += 1;
                continue;
            }
            keep.extend_from_slice(tri);
        }
        if dropped_range + dropped_degen + dropped_nan > 0 {
            model.warnings.push(format!(
                "{}: dropped {} triangles ({} out of range, {} degenerate, {} NaN)",
                part.name, dropped_range + dropped_degen + dropped_nan, dropped_range, dropped_degen, dropped_nan
            ));
        }
        part.mesh.indices = keep;

        let mut bad_normals = 0u32;
        for normal in &mut part.mesh.normals {
            let v = Vec3::from_array(*normal);
            if !v.is_finite() {
                *normal = [0.0, 1.0, 0.0];
                bad_normals += 1;
            } else if (v.length() - 1.0).abs() > 1e-3 {
                *normal = v.normalize_or(Vec3::Y).to_array();
                bad_normals += 1;
            }
        }
        if bad_normals > 0 {
            model.warnings.push(format!("{}: renormalised {bad_normals} normals", part.name));
        }
        let mut bad_tangents = 0u32;
        for (i, tangent) in part.mesh.tangents.iter_mut().enumerate() {
            let v = Vec3::new(tangent[0], tangent[1], tangent[2]);
            let w = if tangent[3].is_finite() && tangent[3] < 0.0 { -1.0 } else { 1.0 };
            let normal = part.mesh.normals.get(i).map(|n| Vec3::from_array(*n)).unwrap_or(Vec3::Y);
            // glTF tangents are not required to be orthogonal to the normal; the renderer
            // rebuilds the bitangent from the cross product, so the tangent it consumes must be.
            let mut v = if v.is_finite() { v - normal * normal.dot(v) } else { Vec3::ZERO };
            if v.length_squared() < 1e-8 {
                v = orthogonal(normal);
                bad_tangents += 1;
            } else if (v.length() - 1.0).abs() > 1e-3 || normal.dot(Vec3::new(tangent[0], tangent[1], tangent[2])).abs() > 1e-3
            {
                bad_tangents += 1;
            }
            v = v.normalize();
            *tangent = [v.x, v.y, v.z, w];
        }
        if bad_tangents > 0 {
            model.warnings.push(format!("{}: re-orthogonalised {bad_tangents} tangents", part.name));
        }
        let mut far_uv = 0u32;
        for uv in &part.mesh.uvs {
            if !uv[0].is_finite() || !uv[1].is_finite() || uv[0].abs() > 8.0 || uv[1].abs() > 8.0 {
                far_uv += 1;
            }
        }
        if far_uv > 0 {
            model.warnings.push(format!("{}: {far_uv} uvs far outside 0..1 or non-finite", part.name));
        }
    }
}

// --- tests ---------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn f32s(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// One triangle, no indices, no normals, no uvs: the smallest document that
    /// exercises generation of everything the mesh needs.
    fn minimal_glb() -> Vec<u8> {
        let bin = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let json = r#"{
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"name": "tri", "mesh": 0, "translation": [1, 2, 3], "scale": [2, 2, 2]}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}],
            "buffers": [{"byteLength": 36}]
        }"#;
        pack_glb(json, &bin)
    }

    fn pack_glb(json: &str, bin: &[u8]) -> Vec<u8> {
        let json_pad = (json.len() + 3) & !3;
        let bin_pad = (bin.len() + 3) & !3;
        let total = 12 + 8 + json_pad + if bin.is_empty() { 0 } else { 8 + bin_pad };
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(json_pad as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(json.as_bytes());
        out.resize(12 + 8 + json_pad, b' ');
        if !bin.is_empty() {
            out.extend_from_slice(&(bin_pad as u32).to_le_bytes());
            out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            out.extend_from_slice(bin);
            out.resize(out.len() + bin_pad - bin.len(), 0);
        }
        out
    }

    #[test]
    fn loads_minimal_triangle() {
        let m = load_glb("tiny", &minimal_glb()).unwrap();
        assert_eq!(m.parts.len(), 1);
        assert_eq!(m.parts[0].name, "tri");
        assert_eq!(m.parts[0].mesh.triangle_count(), 1);
        assert!(m.parts[0].mesh.is_consistent());
        // Translation and scale both applied.
        assert!((m.parts[0].local.pos - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-5);
        assert!((m.parts[0].local.scale - Vec3::splat(2.0)).length() < 1e-5);
        // Generated normal points +Z for this triangle in the XY plane.
        let n = Vec3::from_array(m.parts[0].mesh.normals[0]);
        assert!(n.z > 0.9, "normal {n:?}");
        for t in &m.parts[0].mesh.tangents {
            let v = Vec3::new(t[0], t[1], t[2]);
            assert!((v.length() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn component_types_and_normalised() {
        // u16 normalised, i8, u8, i16, u32, f32 all read back through one accessor path.
        let cases: &[(u32, &[u8], f32, bool)] = &[
            (5121, &[255], 1.0, true),
            (5121, &[0], 0.0, true),
            (5120, &[127], 1.0, true),
            (5120, &[0x81], -1.0, true), // -127
            (5123, &65535u16.to_le_bytes(), 1.0, true),
            (5122, &32767i16.to_le_bytes(), 1.0, true),
            (5125, &7u32.to_le_bytes(), 7.0, false),
            (5126, &1.5f32.to_le_bytes(), 1.5, false),
        ];
        for (ctype, bytes, expect, norm) in cases {
            let got = read_component(bytes, 0, *ctype, *norm).unwrap();
            assert!((got - expect).abs() < 1e-4, "type {ctype}: {got} != {expect}");
        }
    }

    #[test]
    fn byte_stride_and_sparse() {
        // Two VEC3<f32> interleaved with 4 bytes of padding, then a sparse replacement.
        let mut bin = Vec::new();
        for (i, p) in [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].iter().enumerate() {
            bin.extend(f32s(p));
            bin.extend_from_slice(&[i as u8, 0, 0, 0]);
        }
        // Sparse: index 1 (u16), replacement value (9, 9, 9).
        let sparse_index_at = bin.len();
        bin.extend_from_slice(&1u16.to_le_bytes());
        bin.extend_from_slice(&[0, 0]); // align the value view
        let sparse_value_at = bin.len();
        bin.extend(f32s(&[9.0, 9.0, 9.0]));

        let json = format!(
            r#"{{
            "asset": {{"version": "2.0"}},
            "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}, "mode": 4}}]}}],
            "nodes": [{{"mesh": 0}}],
            "accessors": [{{
                "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                "sparse": {{"count": 1,
                    "indices": {{"bufferView": 1, "componentType": 5123}},
                    "values": {{"bufferView": 2}} }} }}],
            "bufferViews": [
                {{"buffer": 0, "byteOffset": 0, "byteLength": {stride_end}, "byteStride": 16}},
                {{"buffer": 0, "byteOffset": {sparse_index_at}, "byteLength": 2}},
                {{"buffer": 0, "byteOffset": {sparse_value_at}, "byteLength": 12}}
            ],
            "buffers": [{{"byteLength": {total}}}]
        }}"#,
            stride_end = 48,
            total = bin.len()
        );
        let m = load_glb("sparse", &pack_glb(&json, &bin)).unwrap();
        let p = &m.parts[0].mesh.positions;
        assert_eq!(p[0], [1.0, 0.0, 0.0]);
        assert_eq!(p[1], [9.0, 9.0, 9.0], "sparse replacement");
        assert_eq!(p[2], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn strips_fans_and_rejected_modes() {
        assert_eq!(triangulate(5, &[0, 1, 2, 3]), vec![0, 1, 2, 2, 1, 3]);
        assert_eq!(triangulate(6, &[0, 1, 2, 3]), vec![0, 1, 2, 0, 2, 3]);
        // A line primitive (mode 1) is skipped; the triangle primitive beside it survives.
        let bin = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        let json = r#"{
            "asset": {"version": "2.0"},
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [
                {"attributes": {"POSITION": 0}, "mode": 1},
                {"attributes": {"POSITION": 1}, "mode": 4}
            ]}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 2, "type": "VEC3"},
                {"bufferView": 0, "byteOffset": 12, "componentType": 5126, "count": 3, "type": "VEC3"}
            ],
            "bufferViews": [{"buffer": 0, "byteLength": 48}],
            "buffers": [{"byteLength": 48}]
        }"#;
        let m = load_glb("mixed", &pack_glb(json, &bin)).unwrap();
        assert_eq!(m.parts.len(), 1, "the line primitive must be skipped");
        assert_eq!(m.parts[0].mesh.triangle_count(), 1);
    }

    #[test]
    fn hierarchy_and_matrix_nodes() {
        let bin = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let json = r#"{
            "asset": {"version": "2.0"},
            "scenes": [{"nodes": [0]}],
            "nodes": [
                {"name": "root", "translation": [0, 5, 0], "children": [1]},
                {"name": "child", "mesh": 0, "matrix": [1,0,0,0, 0,1,0,0, 0,0,1,0, 3,0,0,1]}
            ],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}],
            "buffers": [{"byteLength": 36}]
        }"#;
        let m = load_glb("hier", &pack_glb(json, &bin)).unwrap();
        let p = &m.parts[0];
        assert_eq!(p.name, "child");
        assert!((p.local.pos - Vec3::new(3.0, 5.0, 0.0)).length() < 1e-4, "{:?}", p.local.pos);
    }

    #[test]
    fn material_factors_extensions_and_alpha() {
        let bin = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let json = r#"{
            "asset": {"version": "2.0"},
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "material": 0}]}],
            "materials": [{
                "name": "glass",
                "alphaMode": "BLEND",
                "emissiveFactor": [0.2, 0.0, 0.0],
                "extensions": {
                    "KHR_materials_emissive_strength": {"emissiveStrength": 4.0},
                    "KHR_materials_transmission": {"transmissionFactor": 1.0}
                },
                "pbrMetallicRoughness": {"baseColorFactor": [0.5, 0.25, 0.0, 0.5], "metallicFactor": 0.0, "roughnessFactor": 0.1}
            }],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}],
            "buffers": [{"byteLength": 36}]
        }"#;
        let m = load_glb("mat", &pack_glb(json, &bin)).unwrap();
        let mat = &m.materials[0];
        assert_eq!(mat.name, "glass");
        assert!(mat.translucent);
        assert!((mat.metallic).abs() < 1e-6);
        assert!((mat.roughness - 0.1).abs() < 1e-6);
        assert!((mat.base_color[3] - 0.5).abs() < 1e-6);
        // Strength multiplies the factor.
        assert!((mat.emissive[0] - 0.8).abs() < 1e-5, "{:?}", mat.emissive);
    }

    #[test]
    fn base64_and_percent_decoding() {
        assert_eq!(decode_base64("AQID").unwrap(), vec![1, 2, 3]);
        assert_eq!(decode_base64("AQI=").unwrap(), vec![1, 2]);
        assert_eq!(decode_base64("YQ==").unwrap(), b"a");
        assert!(decode_base64("!!!!").is_err());
        assert_eq!(percent_decode("a%2Fb%20c"), "a/b c");
    }

    #[test]
    fn tangent_frame_is_right_handed() {
        // A square in the XY plane, UV growing with +X and +Y: tangent +X, bitangent +Y, w = +1.
        let positions = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let indices = [0u32, 1, 2, 0, 2, 3];
        let normals = compute_normals(&positions, &indices);
        let tangents = compute_tangents(&positions, &normals, &uvs, &indices);
        for t in &tangents {
            let tv = Vec3::new(t[0], t[1], t[2]);
            let n = Vec3::Z;
            assert!(tv.x > 0.9, "tangent should point +X, got {tv:?}");
            assert!((tv.length() - 1.0).abs() < 1e-4);
            let b = n.cross(tv) * t[3];
            assert!(b.y > 0.9, "bitangent should point +Y, got {b:?}");
        }
    }

    #[test]
    fn hygiene_drops_bad_triangles() {
        let mut m = ImportedModel {
            name: "bad".into(),
            parts: vec![ImportedPart {
                name: "p".into(),
                mesh: MeshData {
                    positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [f32::NAN, 0.0, 0.0]],
                    normals: vec![[0.0, 0.0, 2.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
                    tangents: vec![[1.0, 0.0, 0.0, 1.0]; 4],
                    uvs: vec![[0.0, 0.0], [100.0, 0.0], [0.0, 0.0], [0.0, 0.0]],
                    colors: vec![[1.0; 4]; 4],
                    indices: vec![0, 1, 2, 0, 0, 1, 0, 1, 99, 0, 1, 3],
                },
                material: 0,
                local: Transform::IDENTITY,
                has_wind: false,
                skin_index: None,
                skin_data: None,
            }],
            materials: vec![],
            warnings: vec![],
            skins: vec![],
            clips: vec![],
        };
        clean_model(&mut m);
        // Only the first triangle survives.
        assert_eq!(m.parts[0].mesh.indices, vec![0, 1, 2]);
        assert!((Vec3::from_array(m.parts[0].mesh.normals[0]).length() - 1.0).abs() < 1e-4);
        assert!(m.warnings.len() >= 2, "{:?}", m.warnings);
    }

    #[test]
    fn container_rejects_garbage() {
        assert!(matches!(load_glb("x", b"short"), Err(AssetError::Format(_))));
        let mut bad = minimal_glb();
        bad[0] = 0;
        assert!(matches!(load_glb("x", &bad), Err(AssetError::Format(_))));
        // Chunk length claims more than the file holds.
        let mut over = minimal_glb();
        let len = over.len() as u32;
        over[12..16].copy_from_slice(&(len + 100).to_le_bytes());
        assert!(matches!(load_glb("x", &over), Err(AssetError::Format(_))));
        // Accessor range past the buffer.
        let bin = f32s(&[0.0, 0.0, 0.0]);
        let json = r#"{
            "asset": {"version": "2.0"}, "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 1000, "type": "VEC3"}],
            "bufferViews": [{"buffer": 0, "byteLength": 12}],
            "buffers": [{"byteLength": 12}]
        }"#;
        assert!(matches!(load_glb("x", &pack_glb(json, &bin)), Err(AssetError::Format(_))));
    }

    #[test]
    fn missing_buffer_view_reads_zero() {
        let json = r#"{
            "asset": {"version": "2.0"}, "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "accessors": [{"componentType": 5126, "count": 3, "type": "VEC3"}]
        }"#;
        let m = load_glb("zero", &pack_glb(json, &[])).unwrap();
        // All zeros: every triangle is degenerate and hygiene drops it.
        assert!(m.parts[0].mesh.indices.is_empty());
        assert!(m.warnings.iter().any(|w| w.contains("degenerate")));
    }

    #[test]
    fn fuzz_byte_flips_do_not_panic() {
        let valid = minimal_glb();
        let mut rng = nocturne_core::Rng::new(0xA55E7);
        for _ in 0..2000 {
            let mut bytes = valid.clone();
            let n = 1 + rng.range_u32(0, 4) as usize;
            for _ in 0..n {
                let at = rng.index(bytes.len());
                bytes[at] ^= 1 << rng.range_u32(0, 8);
            }
            // The only requirement: this returns, it does not panic or loop.
            let _ = load_glb("fuzz", &bytes);
        }
    }

    #[test]
    fn deeply_nested_json_errors() {
        let deep = "[".repeat(80) + &"]".repeat(80);
        let json = format!(r#"{{"asset": {{"version": "2.0"}}, "extras": {deep}}}"#);
        let err = load_glb("deep", &pack_glb(&json, &[])).unwrap_err();
        assert!(matches!(err, AssetError::Format(_)), "{err}");
    }
    /// W7-1A A1: a valid in-memory rigged + animated binary .glb (2-bone cylinder with JOINTS_0,
    /// normalized u8 WEIGHTS_0, skins + inverseBindMatrices, sockets and LINEAR rotation/translation clips).
    #[test]
    fn parses_glb_skins_weights_sockets_and_animation_clips() {
        let mut bin: Vec<u8> = Vec::new();
        let mut views: Vec<String> = Vec::new();
        let mut accessors: Vec<String> = Vec::new();
        let mut add_view = |bin: &mut Vec<u8>, bytes: &[u8]| -> usize {
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let off = bin.len();
            bin.extend_from_slice(bytes);
            views.push(format!("{{\"buffer\":0,\"byteOffset\":{off},\"byteLength\":{}}}", bytes.len()));
            views.len() - 1
        };
        let add_acc = |accessors: &mut Vec<String>, view: usize, ctype: u32, count: usize, ty: &str, normalized: bool| -> usize {
            let norm = if normalized { ",\"normalized\":true" } else { "" };
            accessors.push(format!("{{\"bufferView\":{view},\"componentType\":{ctype},\"count\":{count},\"type\":\"{ty}\"{norm}}}"));
            accessors.len() - 1
        };
        // Two-ring cylinder (6 segments): lower ring y=0 weighted to joint 0, upper ring y=1 weighted to joint 1.
        let mut pos = Vec::new();
        let mut nrm = Vec::new();
        let mut tan = Vec::new();
        let mut uv = Vec::new();
        let mut joints = Vec::new();
        let mut weights = Vec::new();
        for ring in 0..2 {
            for i in 0..6 {
                let a = i as f32 / 6.0 * std::f32::consts::TAU;
                let (s, c) = a.sin_cos();
                pos.extend(f32s(&[0.5 * c, ring as f32, 0.5 * s]));
                nrm.extend(f32s(&[c, 0.0, s]));
                tan.extend(f32s(&[-s, 0.0, c, 1.0]));
                uv.extend(f32s(&[i as f32 / 6.0, ring as f32]));
                joints.extend_from_slice(&(if ring == 0 { [0u16, 0, 0, 0] } else { [1u16, 0, 0, 0] }).map(|j| j.to_le_bytes()).concat());
                let w: [u8; 4] = if ring == 0 { [255, 0, 0, 0] } else { [0, 200, 55, 0] };
                weights.extend_from_slice(&w);
            }
        }
        let mut idx = Vec::new();
        for i in 0..6u32 {
            let n = (i + 1) % 6;
            let (l0, l1, u0, u1) = (i, n, 6 + i, 6 + n);
            idx.extend_from_slice(&[l0, u0, l1, l1, u0, u1].map(|x| x.to_le_bytes()).concat());
        }
        let v_pos = add_view(&mut bin, &pos);
        let v_nrm = add_view(&mut bin, &nrm);
        let v_tan = add_view(&mut bin, &tan);
        let v_uv = add_view(&mut bin, &uv);
        let v_joints = add_view(&mut bin, &joints);
        let v_weights = add_view(&mut bin, &weights);
        let v_idx = add_view(&mut bin, &idx);
        let mut ibm = Vec::new();
        ibm.extend(f32s(&[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]));
        ibm.extend(f32s(&[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0]));
        let v_ibm = add_view(&mut bin, &ibm);
        let times = f32s(&[0.0, 1.0]);
        let v_times = add_view(&mut bin, &times);
        let rot = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2]);
        let v_rot = add_view(&mut bin, &rot);
        let trans = f32s(&[0.0, 1.0, 0.0, 0.0, 2.0, 0.0]);
        let v_trans = add_view(&mut bin, &trans);

        let a_pos = add_acc(&mut accessors, v_pos, 5126, 12, "VEC3", false);
        let a_nrm = add_acc(&mut accessors, v_nrm, 5126, 12, "VEC3", false);
        let a_tan = add_acc(&mut accessors, v_tan, 5126, 12, "VEC4", false);
        let a_uv = add_acc(&mut accessors, v_uv, 5126, 12, "VEC2", false);
        let a_joints = add_acc(&mut accessors, v_joints, 5123, 12, "VEC4", false);
        let a_weights = add_acc(&mut accessors, v_weights, 5121, 12, "VEC4", true);
        let a_idx = add_acc(&mut accessors, v_idx, 5125, 36, "SCALAR", false);
        let a_ibm = add_acc(&mut accessors, v_ibm, 5126, 2, "MAT4", false);
        let a_times = add_acc(&mut accessors, v_times, 5126, 2, "SCALAR", false);
        let a_rot = add_acc(&mut accessors, v_rot, 5126, 2, "VEC4", false);
        let a_trans = add_acc(&mut accessors, v_trans, 5126, 2, "VEC3", false);

        let json = format!(
            r#"{{
            "asset": {{"version":"2.0"}},
            "scene": 0,
            "scenes": [{{"nodes":[0]}}],
            "nodes": [
                {{"name":"root","children":[1,5]}},
                {{"name":"lower","children":[2,3]}},
                {{"name":"upper","translation":[0,1,0],"children":[4]}},
                {{"name":"grip_socket","translation":[0,0.25,0.5],"extras":{{"nocturne_socket":true}}}},
                {{"name":"blade_tip","translation":[0,0.5,0],"extras":{{"nocturne_socket":"blade_tip"}}}},
                {{"name":"body","mesh":0,"skin":0}}
            ],
            "skins": [{{"name":"rig","joints":[1,2],"inverseBindMatrices":{a_ibm}}}],
            "meshes": [{{"name":"cylinder","primitives":[{{
                "attributes":{{"POSITION":{a_pos},"NORMAL":{a_nrm},"TANGENT":{a_tan},"TEXCOORD_0":{a_uv},"JOINTS_0":{a_joints},"WEIGHTS_0":{a_weights}}},
                "indices":{a_idx}
            }}]}}],
            "animations": [{{
                "name":"bend",
                "samplers":[
                    {{"input":{a_times},"output":{a_rot},"interpolation":"LINEAR"}},
                    {{"input":{a_times},"output":{a_trans},"interpolation":"LINEAR"}}
                ],
                "channels":[
                    {{"sampler":0,"target":{{"node":2,"path":"rotation"}}}},
                    {{"sampler":1,"target":{{"node":2,"path":"translation"}}}}
                ]
            }}],
            "accessors": [{}],
            "bufferViews": [{}],
            "buffers": [{{"byteLength":{}}}]
        }}"#,
            accessors.join(","),
            views.join(","),
            bin.len()
        );
        let m = load_glb("rigged", &pack_glb(&json, &bin)).unwrap();
        assert_eq!(m.parts.len(), 1);
        let part = &m.parts[0];
        assert_eq!(part.skin_index, Some(0));
        let sd = part.skin_data.as_ref().expect("skin data parsed");
        assert_eq!(sd.joints.len(), 12);
        assert_eq!(sd.weights.len(), 12);
        assert_eq!(sd.joints[0], [0, 0, 0, 0]);
        assert_eq!(sd.joints[6], [1, 0, 0, 0]);
        for w in &sd.weights {
            let sum: f32 = w.iter().sum();
            assert!((sum - 1.0).abs() < 1e-5, "weights must normalize to 1, got {w:?}");
        }
        assert!((sd.weights[6][1] - 200.0 / 255.0).abs() < 1e-4, "u8 normalized weight: {:?}", sd.weights[6]);

        assert_eq!(m.skins.len(), 1);
        let skin = &m.skins[0];
        assert_eq!(skin.name, "rig");
        assert_eq!(skin.joints.len(), 2);
        assert_eq!(skin.joints[0].name, "lower");
        assert_eq!(skin.joints[0].node_index, 1);
        assert_eq!(skin.joints[0].parent, None);
        assert_eq!(skin.joints[1].name, "upper");
        assert_eq!(skin.joints[1].node_index, 2);
        assert_eq!(skin.joints[1].parent, Some(0));
        assert!((skin.joints[1].bind_local.pos - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5);
        assert_eq!(skin.joints[0].inverse_bind, Mat4::IDENTITY);
        let ib = skin.joints[1].inverse_bind.transform_point3(Vec3::new(0.0, 1.0, 0.0));
        assert!((ib - Vec3::ZERO).length() < 1e-5, "inverse bind maps joint to origin: {ib:?}");

        assert_eq!(skin.sockets.len(), 2);
        let grip = skin.sockets.iter().find(|s| s.name == "grip_socket").expect("grip socket");
        assert_eq!(grip.joint_index, 0);
        assert!((grip.local.pos - Vec3::new(0.0, 0.25, 0.5)).length() < 1e-5);
        let tip = skin.sockets.iter().find(|s| s.name == "blade_tip").expect("named socket extras");
        assert_eq!(tip.joint_index, 1);
        assert!((tip.local.pos - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-5);

        assert_eq!(m.clips.len(), 1);
        let clip = &m.clips[0];
        assert_eq!(clip.name, "bend");
        assert!((clip.duration_s - 1.0).abs() < 1e-5);
        assert_eq!(clip.channels.len(), 2);
        let rot_ch = clip.channels.iter().find(|c| matches!(c.target, ImportedChannelTarget::Rotation(_))).unwrap();
        assert_eq!(rot_ch.joint_index, 1);
        assert_eq!(rot_ch.interpolation, ImportedInterpolation::Linear);
        assert_eq!(rot_ch.times, vec![0.0, 1.0]);
        match &rot_ch.target {
            ImportedChannelTarget::Rotation(v) => {
                assert_eq!(v.len(), 2);
                assert!((v[1][1] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
            }
            _ => unreachable!(),
        }
        let tr_ch = clip.channels.iter().find(|c| matches!(c.target, ImportedChannelTarget::Translation(_))).unwrap();
        assert_eq!(tr_ch.joint_index, 1);
        match &tr_ch.target {
            ImportedChannelTarget::Translation(v) => assert_eq!(v[1], [0.0, 2.0, 0.0]),
            _ => unreachable!(),
        }
    }

}
