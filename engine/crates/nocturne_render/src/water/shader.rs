//! Water shader loading. `shader.rs`'s FILES table is owned by the render foundation and is not in the water
//! task's shared-file list, so the water shaders are embedded here and preprocessed through the public
//! `shader::preprocess_with` with a lookup that falls back to the render foundation's table. When `shader.rs`
//! gains the water entries this can be deleted.

use crate::shader;

pub const WATER_FILES: &[(&str, &str)] = &[
    ("water_bands.wgsl", include_str!("../shaders/water_bands.wgsl")),
    ("water_history.wgsl", include_str!("../shaders/water_history.wgsl")),
    ("water.wgsl", include_str!("../shaders/water.wgsl")),
];

pub fn preprocess(entry: &str, defines: &[(&str, &str)]) -> Result<shader::Preprocessed, String> {
    let lookup = |name: &str| -> Option<(&'static str, &'static str)> {
        if let Some((f, s)) = WATER_FILES.iter().find(|(f, _)| *f == name) {
            return Some((*f, *s));
        }
        shader::FILES.iter().find(|(f, _)| *f == name).map(|(f, s)| (*f, *s))
    };
    shader::preprocess_with(&lookup, entry, defines)
}

/// Preprocess, naga-validate and create a shader module for a water shader. Panics with a readable message on a
/// shader error (programmer error, surfaces at start-up), same contract as `shader::module`.
pub fn module(device: &wgpu::Device, entry: &str, defines: &[(&str, &str)]) -> wgpu::ShaderModule {
    let label = if defines.is_empty() { entry.to_string() } else { format!("{entry} {defines:?}") };
    let pre = preprocess(entry, defines).unwrap_or_else(|e| panic!("shader preprocess failed: {e}"));
    if let Err(e) = shader::validate(&pre, &label) {
        panic!("{e}");
    }
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(&label), source: wgpu::ShaderSource::Wgsl(pre.source.into()) })
}
