//! Mesh helpers the game shell uses on top of a loaded model: bounds, merging parts
//! that share a material, welding vertices, and a triangle-count report.
//!
//! Also the small sidecar parsers for the weapon marker maps (`materials.json`) and
//! the part-motion map (`vx9_parts.json`), both plain JSON read by the crate's own
//! parser, and `attach_texture_set`, which stamps an external albedo/normal/ORM set
//! onto materials that arrived with factors only.

use std::collections::BTreeMap;

use glam::Vec3;
use nocturne_core::{Aabb, MeshData, TextureData, Transform};

use crate::error::AssetError;
use crate::glb::{ImportedModel, ImportedPart};
use crate::image::load_png_file;
use crate::json::{self, Value};

/// World-space bounds of every part, with its node transform applied.
pub fn model_bounds(model: &ImportedModel) -> Aabb {
    let mut b = Aabb::EMPTY;
    for part in &model.parts {
        let m = part.local.matrix();
        for p in &part.mesh.positions {
            b.grow(m.transform_point3(Vec3::from_array(*p)));
        }
    }
    b
}

/// Total triangles across every part.
pub fn triangle_count(model: &ImportedModel) -> usize {
    model.parts.iter().map(|p| p.mesh.triangle_count()).sum()
}

/// Triangles per part name, in first-seen order.
pub fn triangle_report(model: &ImportedModel) -> Vec<(String, usize)> {
    let mut order = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for part in &model.parts {
        counts.entry(part.name.clone()).or_insert_with(|| {
            order.push(part.name.clone());
            0
        });
        *counts.get_mut(&part.name).unwrap() += part.mesh.triangle_count();
    }
    order.into_iter().map(|n| (n.clone(), counts[&n])).collect()
}

/// Bake each part's transform into its vertices and merge every part that shares a
/// material into one mesh. Cuts the draw-call count from "one per primitive" to
/// "one per material". Part names are joined, since a merged mesh no longer belongs
/// to a single node.
pub fn merge_parts_by_material(model: &ImportedModel) -> ImportedModel {
    let mut groups: Vec<(usize, MeshData, Vec<String>)> = Vec::new();
    for part in &model.parts {
        let baked = bake(&part.mesh, &part.local);
        if let Some((_, mesh, names)) = groups.iter_mut().find(|(mat, _, _)| *mat == part.material) {
            mesh.append(&baked, &glam::Mat4::IDENTITY);
            if !names.contains(&part.name) {
                names.push(part.name.clone());
            }
        } else {
            groups.push((part.material, baked, vec![part.name.clone()]));
        }
    }
    ImportedModel {
        name: model.name.clone(),
        parts: groups
            .into_iter()
            .map(|(material, mesh, names)| ImportedPart {
                name: names.join("+"),
                mesh,
                material,
                local: Transform::IDENTITY,
                has_wind: false, // W4-W8
                skin_index: None,
                skin_data: None,
            })
            .collect(),
        materials: model.materials.clone(),
        warnings: model.warnings.clone(),
        skins: model.skins.clone(),
        clips: model.clips.clone(),
    }
}

fn bake(mesh: &MeshData, local: &Transform) -> MeshData {
    let mut out = MeshData::default();
    out.append(mesh, &local.matrix());
    out
}

/// Merge vertices that share position, normal, uv and tangent handedness within
/// `position_epsilon` metres. Rebuilds the index buffer. Cuts vertex count where a
/// modeller exported hard seams as duplicated vertices that are not actually seams.
pub fn weld_vertices(mesh: &MeshData, position_epsilon: f32) -> MeshData {
    let n = mesh.positions.len();
    let mut new_index = vec![0u32; n];
    let mut out = MeshData::default();
    for (i, slot) in new_index.iter_mut().enumerate() {
        let p = Vec3::from_array(mesh.positions[i]);
        let normal = mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
        let uv = mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
        let tangent = mesh.tangents.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
        let found = out.positions.iter().position(|q| {
            (Vec3::from_array(*q) - p).length() <= position_epsilon
                && out.normals.len() > out.positions.iter().position(|r| r == q).unwrap_or(0)
        });
        let slot_found = found.and_then(|k| {
            let same = (Vec3::from_array(out.normals[k]) - Vec3::from_array(normal)).length() < 1e-3
                && (Vec3::new(out.uvs[k][0], out.uvs[k][1], 0.0) - Vec3::new(uv[0], uv[1], 0.0)).length() < 1e-4
                && (out.tangents[k][3] - tangent[3]).abs() < 0.5;
            same.then_some(k)
        });
        if let Some(k) = slot_found {
            *slot = k as u32;
        } else {
            *slot = out.positions.len() as u32;
            out.positions.push(mesh.positions[i]);
            out.normals.push(normal);
            out.uvs.push(uv);
            out.tangents.push(tangent);
            out.colors.push(mesh.colors.get(i).copied().unwrap_or([1.0; 4]));
        }
    }
    out.indices = mesh.indices.iter().map(|&i| new_index.get(i as usize).copied().unwrap_or(0)).collect();
    out
}

/// Stamp one external texture set onto materials. `which` is `None` for every
/// material, or `Some(name)` for the materials whose name contains that string.
/// Textures the model already has are left alone, so this only fills gaps.
pub fn attach_texture_set(
    model: &mut ImportedModel,
    which: Option<&str>,
    albedo: Option<TextureData>,
    normal: Option<TextureData>,
    orm: Option<TextureData>,
) {
    for mat in &mut model.materials {
        if let Some(name) = which {
            if !mat.name.contains(name) {
                continue;
            }
        }
        if mat.albedo.is_none() {
            mat.albedo = albedo.clone();
        }
        if mat.normal.is_none() {
            mat.normal = normal.clone();
        }
        if mat.orm.is_none() {
            mat.orm = orm.clone();
        }
    }
}

/// Load the three PNGs of a weapon texture set and attach them to every material
/// that does not already carry textures. `dir` holds `albedo`, `normal` and `orm`
/// files named `{stem}_albedo.png` and so on.
pub fn attach_png_set(model: &mut ImportedModel, dir: &std::path::Path, stem: &str) -> Result<(), AssetError> {
    let albedo = load_png_file(&dir.join(format!("{stem}_albedo.png")), true)?;
    let normal = load_png_file(&dir.join(format!("{stem}_normal.png")), false)?;
    let orm = load_png_file(&dir.join(format!("{stem}_orm.png")), false)?;
    attach_texture_set(model, None, Some(albedo), Some(normal), Some(orm));
    Ok(())
}

/// Named point from a marker map, in the model's own space (metres).
#[derive(Clone, Debug)]
pub struct Marker {
    pub name: String,
    pub pos: Vec3,
}

/// One entry of a weapon material map: the source material name and the library
/// material it should be drawn with.
#[derive(Clone, Debug)]
pub struct MaterialMapping {
    pub source: String,
    pub library: String,
}

/// What `materials.json` says about a weapon: where the markers are, how its
/// material names translate, and the pickup bounds.
#[derive(Clone, Debug, Default)]
pub struct WeaponMeta {
    pub markers: Vec<Marker>,
    pub materials: Vec<MaterialMapping>,
    pub emission_boost: f32,
    pub lod_distances: Vec<f32>,
    pub pickup_center: Option<Vec3>,
    pub pickup_size: Option<Vec3>,
}

/// Parse a weapon `materials.json`. Unknown keys are ignored so the file can grow
/// without breaking the loader.
pub fn parse_materials_json(text: &str) -> Result<WeaponMeta, AssetError> {
    let v = json::parse(text).map_err(|e| AssetError::Format(e.0))?;
    let mut meta = WeaponMeta { emission_boost: v.f32_field("emission_boost", 1.0).map_err(|e| AssetError::Format(e.0))?, ..WeaponMeta::default() };
    if let Some(ds) = v.array_field("lod_distances") {
        for d in ds {
            meta.lod_distances.push(d.f64().map_err(|e| AssetError::Format(e.0))? as f32);
        }
    }
    if let Some(map) = v.get("map").and_then(Value::as_object) {
        for (source, library) in map {
            if let Some(name) = library.as_str() {
                meta.materials.push(MaterialMapping { source: source.clone(), library: name.to_string() });
            }
        }
    }
    if let Some(markers) = v.get("markers").and_then(Value::as_object) {
        for (name, pos) in markers {
            let arr = pos.as_array().ok_or_else(|| AssetError::Format(format!("marker {name} is not an array")))?;
            let c = pos_of(arr)?;
            meta.markers.push(Marker { name: name.clone(), pos: Vec3::new(c[0], c[1], c[2]) });
        }
    }
    if let Some(box_) = v.get("pickup_box") {
        if let Some(c) = box_.array_field("center") {
            let p = pos_of(c)?;
            meta.pickup_center = Some(Vec3::new(p[0], p[1], p[2]));
        }
        if let Some(s) = box_.array_field("size") {
            let p = pos_of(s)?;
            meta.pickup_size = Some(Vec3::new(p[0], p[1], p[2]));
        }
    }
    Ok(meta)
}

fn pos_of(a: &[Value]) -> Result<[f32; 3], AssetError> {
    if a.len() < 3 {
        return Err(AssetError::Format("expected a 3-vector".into()));
    }
    Ok([
        a[0].f64().map_err(|e| AssetError::Format(e.0))? as f32,
        a[1].f64().map_err(|e| AssetError::Format(e.0))? as f32,
        a[2].f64().map_err(|e| AssetError::Format(e.0))? as f32,
    ])
}

/// How one named part of a weapon moves, from a `*_parts.json` file.
#[derive(Clone, Debug)]
pub struct PartMotion {
    pub name: String,
    pub parent: Option<String>,
    pub pivot: Vec3,
    /// "static", "slide", "hinge", "rotate", or whatever the file says.
    pub motion: String,
    pub travel: String,
    pub triangles_low: u32,
    pub triangles_high: u32,
}

/// The parts file as a whole, plus the named sockets (muzzle, hands, optic mount).
#[derive(Clone, Debug, Default)]
pub struct PartsMap {
    pub gun: String,
    pub frame: String,
    pub parts: Vec<PartMotion>,
    pub sockets: Vec<Marker>,
}

pub fn parse_parts_json(text: &str) -> Result<PartsMap, AssetError> {
    let v = json::parse(text).map_err(|e| AssetError::Format(e.0))?;
    let mut map = PartsMap {
        gun: v.str_field("gun").unwrap_or("").to_string(),
        frame: v.str_field("frame").unwrap_or("").to_string(),
        ..PartsMap::default()
    };
    if let Some(parts) = v.get("parts").and_then(Value::as_object) {
        for (name, p) in parts {
            let pivot = match p.array_field("pivot_gun_local_m") {
                Some(a) => {
                    let c = pos_of(a)?;
                    Vec3::new(c[0], c[1], c[2])
                }
                None => Vec3::ZERO,
            };
            map.parts.push(PartMotion {
                name: name.clone(),
                parent: p.str_field("parent").map(|s| s.to_string()),
                pivot,
                motion: p.str_field("motion").unwrap_or("static").to_string(),
                travel: p.str_field("travel").unwrap_or("").to_string(),
                triangles_low: p.u32_field("triangles_low").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0),
                triangles_high: p.u32_field("triangles_high").map_err(|e| AssetError::Format(e.0))?.unwrap_or(0),
            });
        }
    }
    if let Some(sockets) = v.get("sockets").and_then(Value::as_object) {
        for (name, s) in sockets {
            if let Some(a) = s.array_field("gun_local_m") {
                let c = pos_of(a)?;
                map.sockets.push(Marker { name: name.clone(), pos: Vec3::new(c[0], c[1], c[2]) });
            }
        }
    }
    Ok(map)
}

/// Longest axis of the model's bounds, in metres. A quick sanity figure for "is
/// this gun roughly the right size".
pub fn longest_extent(model: &ImportedModel) -> f32 {
    let b = model_bounds(model);
    if !b.is_valid() {
        return 0.0;
    }
    let e = b.max - b.min;
    e.x.max(e.y).max(e.z)
}

/// Direction the geometry faces, as the average of its triangle normals weighted by
/// area, in model space. Useful for telling which way a gun's barrel points when the
/// file carries no marker.
pub fn dominant_facing(model: &ImportedModel) -> Vec3 {
    let mut acc = Vec3::ZERO;
    for part in &model.parts {
        let m = part.local.matrix();
        let nm = glam::Mat3::from_mat4(m).inverse().transpose();
        let idx = &part.mesh.indices;
        for tri in idx.chunks_exact(3) {
            let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            if ids.iter().any(|&i| i >= part.mesh.positions.len()) {
                continue;
            }
            let p = |i: usize| m.transform_point3(Vec3::from_array(part.mesh.positions[i]));
            let n = (p(ids[1]) - p(ids[0])).cross(p(ids[2]) - p(ids[0]));
            let _ = nm;
            acc += n;
        }
    }
    acc.normalize_or_zero()
}

// W4-W3: full part-motion map (`vx9_parts.json` extended form) and animation event clips (`events.json`).
// These are new helpers only; `parse_parts_json` above stays as it was for existing callers.

/// One named part with its extreme pose (translation in metres and XYZ Euler rotation in degrees
/// relative to the rest pose, about the pivot) and its rest bounding box in gun-local space. // W4-W3
#[derive(Clone, Debug, Default)] // W4-W3
pub struct PartPoseSpec { // W4-W3
    pub name: String, // W4-W3
    pub parent: Option<String>, // W4-W3
    pub pivot: Vec3, // W4-W3
    pub motion: String, // W4-W3
    pub extreme_translate: Vec3, // W4-W3
    pub extreme_rotate_deg: Vec3, // W4-W3
    pub bbox_min: Vec3, // W4-W3
    pub bbox_max: Vec3, // W4-W3
} // W4-W3

/// The parts file as a whole: every part's extreme pose, the named sockets and the ejection direction. // W4-W3
#[derive(Clone, Debug, Default)] // W4-W3
pub struct PartsPoseMap { // W4-W3
    pub gun: String, // W4-W3
    pub parts: Vec<PartPoseSpec>, // W4-W3
    pub sockets: Vec<Marker>, // W4-W3
    pub ejection_direction: Vec3, // W4-W3
} // W4-W3

impl PartsPoseMap { // W4-W3
    /// Named socket in gun-local space. // W4-W3
    pub fn socket(&self, name: &str) -> Option<Vec3> { // W4-W3
        self.sockets.iter().find(|s| s.name == name).map(|s| s.pos) // W4-W3
    } // W4-W3
    /// Spec of one part by name. // W4-W3
    pub fn part(&self, name: &str) -> Option<&PartPoseSpec> { // W4-W3
        self.parts.iter().find(|p| p.name == name) // W4-W3
    } // W4-W3
} // W4-W3

/// Parse a parts map that carries `extreme_pose_gun_local` and bounding boxes. Missing fields default to zero / rest. // W4-W3
pub fn parse_parts_pose_json(text: &str) -> Result<PartsPoseMap, AssetError> { // W4-W3
    let v = json::parse(text).map_err(|e| AssetError::Format(e.0))?; // W4-W3
    let mut map = PartsPoseMap { gun: v.str_field("gun").unwrap_or("").to_string(), ..PartsPoseMap::default() }; // W4-W3
    let vec_field = |obj: &Value, key: &str| -> Result<Option<Vec3>, AssetError> { // W4-W3
        match obj.array_field(key) { // W4-W3
            Some(a) => { // W4-W3
                let c = pos_of(a)?; // W4-W3
                Ok(Some(Vec3::new(c[0], c[1], c[2]))) // W4-W3
            } // W4-W3
            None => Ok(None), // W4-W3
        } // W4-W3
    }; // W4-W3
    if let Some(parts) = v.get("parts").and_then(Value::as_object) { // W4-W3
        for (name, p) in parts { // W4-W3
            let extreme = p.get("extreme_pose_gun_local"); // W4-W3
            let extreme_translate = match extreme { // W4-W3
                Some(e) => vec_field(e, "translate_m")?.unwrap_or(Vec3::ZERO), // W4-W3
                None => Vec3::ZERO, // W4-W3
            }; // W4-W3
            let extreme_rotate_deg = match extreme { // W4-W3
                Some(e) => vec_field(e, "rotate_deg_xyz")?.unwrap_or(Vec3::ZERO), // W4-W3
                None => Vec3::ZERO, // W4-W3
            }; // W4-W3
            map.parts.push(PartPoseSpec { // W4-W3
                name: name.clone(), // W4-W3
                parent: p.str_field("parent").map(|s| s.to_string()), // W4-W3
                pivot: vec_field(p, "pivot_gun_local_m")?.unwrap_or(Vec3::ZERO), // W4-W3
                motion: p.str_field("motion").unwrap_or("static").to_string(), // W4-W3
                extreme_translate, // W4-W3
                extreme_rotate_deg, // W4-W3
                bbox_min: vec_field(p, "bbox_min_gun_local_m")?.unwrap_or(Vec3::ZERO), // W4-W3
                bbox_max: vec_field(p, "bbox_max_gun_local_m")?.unwrap_or(Vec3::ZERO), // W4-W3
            }); // W4-W3
        } // W4-W3
    } // W4-W3
    if let Some(sockets) = v.get("sockets").and_then(Value::as_object) { // W4-W3
        for (name, s) in sockets { // W4-W3
            if let Some(a) = s.array_field("gun_local_m") { // W4-W3
                let c = pos_of(a)?; // W4-W3
                map.sockets.push(Marker { name: name.clone(), pos: Vec3::new(c[0], c[1], c[2]) }); // W4-W3
            } // W4-W3
        } // W4-W3
    } // W4-W3
    if let Some(dir) = v.array_field("ejection_direction_gun_local") { // W4-W3
        let c = pos_of(dir)?; // W4-W3
        map.ejection_direction = Vec3::new(c[0], c[1], c[2]); // W4-W3
    } // W4-W3
    Ok(map) // W4-W3
} // W4-W3

/// A named instant inside an animation clip (seconds from the clip's start). // W4-W3
#[derive(Clone, Debug, Default)] // W4-W3
pub struct ClipMoment { // W4-W3
    pub name: String, // W4-W3
    pub t: f32, // W4-W3
} // W4-W3

/// One animation clip: its name and its named moments in time order as written. // W4-W3
#[derive(Clone, Debug, Default)] // W4-W3
pub struct EventClip { // W4-W3
    pub name: String, // W4-W3
    pub moments: Vec<ClipMoment>, // W4-W3
} // W4-W3

/// The clips of an `events.json` file. // W4-W3
#[derive(Clone, Debug, Default)] // W4-W3
pub struct EventClips { // W4-W3
    pub clips: Vec<EventClip>, // W4-W3
} // W4-W3

impl EventClips { // W4-W3
    pub fn clip(&self, name: &str) -> Option<&EventClip> { // W4-W3
        self.clips.iter().find(|c| c.name == name) // W4-W3
    } // W4-W3
    /// Seconds of the named moment in the named clip, if both exist. If a moment appears twice, the first is returned. // W4-W3
    pub fn moment(&self, clip: &str, moment: &str) -> Option<f32> { // W4-W3
        self.clip(clip)?.moments.iter().find(|m| m.name == moment).map(|m| m.t) // W4-W3
    } // W4-W3
} // W4-W3

/// Parse an `events.json` (`{"clips": {"name": [{"name": "...", "t": 0.5}, ...]}}`). // W4-W3
pub fn parse_events_json(text: &str) -> Result<EventClips, AssetError> { // W4-W3
    let v = json::parse(text).map_err(|e| AssetError::Format(e.0))?; // W4-W3
    let mut out = EventClips::default(); // W4-W3
    if let Some(clips) = v.get("clips").and_then(Value::as_object) { // W4-W3
        for (name, list) in clips { // W4-W3
            let arr = list.as_array().ok_or_else(|| AssetError::Format(format!("clip {name} is not an array")))?; // W4-W3
            let mut moments = Vec::with_capacity(arr.len()); // W4-W3
            for m in arr { // W4-W3
                let mname = m.str_field("name").ok_or_else(|| AssetError::Format(format!("clip {name}: moment without a name")))?; // W4-W3
                let t = m.f32_field("t", 0.0).map_err(|e| AssetError::Format(e.0))?; // W4-W3
                moments.push(ClipMoment { name: mname.to_string(), t }); // W4-W3
            } // W4-W3
            out.clips.push(EventClip { name: name.clone(), moments }); // W4-W3
        } // W4-W3
    } // W4-W3
    Ok(out) // W4-W3
} // W4-W3

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glb::{ImportedMaterial, ImportedPart};
    use nocturne_core::TextureKind;

    fn tri(name: &str, material: usize, shift: f32) -> ImportedPart {
        ImportedPart {
            name: name.into(),
            mesh: MeshData {
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: vec![[0.0, 0.0, 1.0]; 3],
                tangents: vec![[1.0, 0.0, 0.0, 1.0]; 3],
                uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                colors: vec![[1.0; 4]; 3],
                indices: vec![0, 1, 2],
            },
            material,
            local: Transform::from_pos(Vec3::new(shift, 0.0, 0.0)),
            has_wind: false, // W4-W8
            skin_index: None,
            skin_data: None,
        }
    }

    fn model() -> ImportedModel {
        ImportedModel {
            name: "m".into(),
            parts: vec![tri("a", 0, 0.0), tri("b", 0, 5.0), tri("c", 1, 0.0)],
            materials: vec![
                ImportedMaterial { name: "steel".into(), base_color: [1.0; 4], ..ImportedMaterial::default() },
                ImportedMaterial { name: "polymer".into(), ..ImportedMaterial::default() },
            ],
            warnings: vec![],
            skins: vec![],
            clips: vec![],
        }
    }

    #[test]
    fn bounds_include_transforms() {
        let b = model_bounds(&model());
        assert!(b.min.x < 0.01 && b.max.x > 5.9, "{:?}", (b.min, b.max));
        assert!(longest_extent(&model()) > 5.0);
    }

    #[test]
    fn merge_collapses_shared_materials() {
        let merged = merge_parts_by_material(&model());
        assert_eq!(merged.parts.len(), 2);
        let steel = merged.parts.iter().find(|p| p.material == 0).unwrap();
        assert_eq!(steel.mesh.triangle_count(), 2);
        assert!(steel.mesh.is_consistent());
        // The transform was baked, so the second triangle moved.
        assert!(steel.mesh.positions.iter().any(|p| p[0] > 4.0));
        assert_eq!(triangle_count(&merged), 3);
    }

    #[test]
    fn weld_removes_duplicates() {
        let mut mesh = tri("a", 0, 0.0).mesh;
        // A second triangle reusing the same three vertices, duplicated in the buffer.
        mesh.positions.extend_from_slice(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        mesh.normals.extend_from_slice(&[[0.0, 0.0, 1.0]; 3]);
        mesh.tangents.extend_from_slice(&[[1.0, 0.0, 0.0, 1.0]; 3]);
        mesh.uvs.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        mesh.colors.extend_from_slice(&[[1.0; 4]; 3]);
        mesh.indices.extend_from_slice(&[3, 4, 5]);
        let welded = weld_vertices(&mesh, 1e-5);
        assert_eq!(welded.positions.len(), 3);
        assert_eq!(welded.triangle_count(), 2);
        assert!(welded.is_consistent());
    }

    #[test]
    fn materials_json_round_trip_fields() {
        let text = r#"{
            "emission_boost": 1.5,
            "lod_distances": [7.0, 30.0],
            "map": {"steel_black": "cerakote_black", "rubber": "rubber_black"},
            "markers": {"Muzzle": [0.74, 0.0, 0.0], "Grip": [-0.07, 0.0, -0.1]},
            "pickup_box": {"center": [0.1, 0.0, 0.0], "size": [1.0, 0.1, 0.4]}
        }"#;
        let meta = parse_materials_json(text).unwrap();
        assert!((meta.emission_boost - 1.5).abs() < 1e-6);
        assert_eq!(meta.lod_distances, vec![7.0, 30.0]);
        assert_eq!(meta.materials.len(), 2);
        assert_eq!(meta.markers.len(), 2);
        let muzzle = meta.markers.iter().find(|m| m.name == "Muzzle").unwrap();
        assert!((muzzle.pos.x - 0.74).abs() < 1e-6);
        assert!(meta.pickup_size.unwrap().x > 0.9);
    }

    #[test]
    fn parts_json_parents_and_sockets() {
        let text = r#"{
            "gun": "VX-9",
            "frame": "gun-local: +X right, +Y up, -Z muzzle",
            "parts": {
                "lower_receiver": {"parent": null, "pivot_gun_local_m": [0, 0, 0], "motion": "static", "travel": "0mm", "triangles_low": 10, "triangles_high": 20},
                "trigger": {"parent": "lower_receiver", "pivot_gun_local_m": [0, -0.04, 0], "motion": "rotate", "travel": "12deg", "triangles_low": 3, "triangles_high": 9}
            },
            "sockets": {"Muzzle": {"gun_local_m": [0, 0, -0.5]}}
        }"#;
        let map = parse_parts_json(text).unwrap();
        assert_eq!(map.gun, "VX-9");
        assert!(map.frame.contains("-Z muzzle"));
        let trigger = map.parts.iter().find(|p| p.name == "trigger").unwrap();
        assert_eq!(trigger.parent.as_deref(), Some("lower_receiver"));
        assert_eq!(trigger.motion, "rotate");
        assert_eq!(trigger.triangles_high, 9);
        assert!((map.sockets[0].pos.z + 0.5).abs() < 1e-6);
    }

    #[test]
    fn attach_respects_existing_textures() {
        let mut m = model();
        let existing = TextureData::solid(1, 1, TextureKind::Srgb, [9, 9, 9, 255]);
        m.materials[0].albedo = Some(existing);
        let alb = TextureData::solid(2, 2, TextureKind::Srgb, [1, 2, 3, 255]);
        attach_texture_set(&mut m, None, Some(alb), None, None);
        // Material 0 kept its own albedo.
        assert_eq!(m.materials[0].albedo.as_ref().unwrap().get(0, 0)[0], 9);
        // Material 1 got the new one.
        assert_eq!(m.materials[1].albedo.as_ref().unwrap().width, 2);
        // Filtering by name skips the other material.
        let mut m = model();
        attach_texture_set(&mut m, Some("poly"), Some(TextureData::solid(1, 1, TextureKind::Srgb, [4, 4, 4, 255])), None, None);
        assert!(m.materials[0].albedo.is_none());
        assert!(m.materials[1].albedo.is_some());
    }
}
