//! load_model: load the mk4_pistol GLB with nocturne_asset, print parts, triangle counts and materials.

use nocturne_asset::{load_glb_file, model_bounds, triangle_count};
use std::path::PathBuf;

pub const MODEL_REL: &str = "assets/weapons/mk4_pistol/mk4_pistol.glb";

pub struct PartInfo {
    pub name: String,
    pub triangles: usize,
    pub vertices: usize,
    pub material: usize,
}

pub struct MaterialInfo {
    pub name: String,
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub translucent: bool,
    pub albedo: bool,
    pub normal: bool,
    pub orm: bool,
}

pub struct LoadModelResult {
    pub path: String,
    pub model_name: String,
    pub parts: Vec<PartInfo>,
    pub materials: Vec<MaterialInfo>,
    pub triangles: usize,
    pub bounds_size: [f32; 3],
    pub warnings: usize,
}

/// Resolve the asset relative to the workspace root (this crate lives at crates/nocturne_samples).
pub fn model_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(MODEL_REL)
}

/// Load the model and collect a JSON-friendly summary.
pub fn run() -> Result<LoadModelResult, String> {
    let path = model_path();
    if !path.exists() {
        return Err(format!("model not found at {}", path.display()));
    }
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let model = load_glb_file(&path).map_err(|e| format!("load {}: {e}", path.display()))?;
    if model.parts.is_empty() {
        return Err("model has no parts".into());
    }
    let parts = model
        .parts
        .iter()
        .map(|p| PartInfo {
            name: p.name.clone(),
            triangles: p.mesh.triangle_count(),
            vertices: p.mesh.vertex_count(),
            material: p.material,
        })
        .collect();
    let materials = model
        .materials
        .iter()
        .map(|m| MaterialInfo {
            name: m.name.clone(),
            base_color: m.base_color,
            metallic: m.metallic,
            roughness: m.roughness,
            translucent: m.translucent,
            albedo: m.albedo.is_some(),
            normal: m.normal.is_some(),
            orm: m.orm.is_some(),
        })
        .collect();
    let bounds = model_bounds(&model);
    let size = bounds.max - bounds.min;
    let triangles = triangle_count(&model);
    if triangles == 0 {
        return Err("model has zero triangles".into());
    }
    Ok(LoadModelResult {
        path: path.display().to_string(),
        model_name: model.name.clone(),
        parts,
        materials,
        triangles,
        bounds_size: [size.x, size.y, size.z],
        warnings: model.warnings.len(),
    })
}

impl LoadModelResult {
    pub fn to_json(&self) -> String {
        let parts: Vec<String> = self
            .parts
            .iter()
            .map(|p| {
                format!(
                    "{{\"name\":\"{}\",\"triangles\":{},\"vertices\":{},\"material\":{}}}",
                    crate::json_escape(&p.name),
                    p.triangles,
                    p.vertices,
                    p.material
                )
            })
            .collect();
        let mats: Vec<String> = self
            .materials
            .iter()
            .map(|m| {
                format!(
                    "{{\"name\":\"{}\",\"base_color\":[{:.3},{:.3},{:.3},{:.3}],\"metallic\":{:.3},\"roughness\":{:.3},\"translucent\":{},\"albedo\":{},\"normal\":{},\"orm\":{}}}",
                    crate::json_escape(&m.name),
                    m.base_color[0],
                    m.base_color[1],
                    m.base_color[2],
                    m.base_color[3],
                    m.metallic,
                    m.roughness,
                    m.translucent,
                    m.albedo,
                    m.normal,
                    m.orm
                )
            })
            .collect();
        format!(
            "{{\"sample\":\"load_model\",\"path\":\"{}\",\"model\":\"{}\",\"parts\":[{}],\"materials\":[{}],\"part_count\":{},\"material_count\":{},\"triangles\":{},\"bounds_size\":[{:.3},{:.3},{:.3}],\"warnings\":{}}}",
            crate::json_escape(&self.path),
            crate::json_escape(&self.model_name),
            parts.join(","),
            mats.join(","),
            self.parts.len(),
            self.materials.len(),
            self.triangles,
            self.bounds_size[0],
            self.bounds_size[1],
            self.bounds_size[2],
            self.warnings
        )
    }
}
