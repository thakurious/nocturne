// lighting_bindings.wgsl: group 1, the lighting resources shared by every pass that shades or composites scene colour.
// OWNER: render foundation (binding numbers are frozen; feature owners change what is IN the resources, not the slots).
// Rust side: passes/mod.rs `LightingLayout`, bind group built per frame from the pass structs' `resources()`.

// Key-light shadow layers (passes/shadows.rs). Slots 0..3 = near cascades, slot 4 = the whole-level world layer
// (stored in texture layer `count`).
struct ShadowData {
    view_proj: array<mat4x4f, 5>, // world -> shadow clip (reverse-Z orthographic)
    splits: vec4f,                // view depth where each cascade's slice ends (m)
    params: vec4f,                // x near-cascade count (0 = shadows off), y 1 / map size, z shadow distance (m), w world layer valid (1/0)
    texel: vec4f,                 // world size of one texel per cascade (m)
    depth_scale: vec4f,           // 1 / depth range per cascade (1/m)
    world: vec4f,                 // x world-layer texel (m), y world-layer 1 / depth range, z world layer texture index
    spot_view_proj: array<mat4x4f, 16>, // world -> local-atlas tile clip (reverse-Z perspective) per tile slot
    spot_params: array<vec4f, 16>,      // x tile index (-1 = empty), y tile uv scale, z texel size at 1 m, w near*far/(far-near)
}

struct GpuLight {
    pos_radius: vec4f,    // xyz world position, w influence radius
    color_kind: vec4f,    // rgb colour * intensity, w kind (0 point, 1 spot)
    dir_cos: vec4f,       // xyz spot direction (unit, direction the light points), w cos(outer)
    spot_params: vec4f,   // x 1 / max(cos(inner) - cos(outer), 1e-4), y shadow slot (-1 none), zw reserved
}

struct LightBuffer {
    count: u32,
    _pad0: u32, _pad1: u32, _pad2: u32,
    lights: array<GpuLight>,
}

// Clustered-shading data (passes/clusters.rs). dims = (tiles x, tiles y, depth slices, 0). `data` holds, per cluster,
// two u32 (absolute offset into `data`, light count), followed by the packed light-index lists.
struct ClusterBuffer {
    dims: vec4u,
    data: array<u32>,
}

// Fragment position of the pixel being shaded (xy = render-target pixel coordinates). The fragment entry point of every
// pass that calls the lighting hooks sets this first: the hooks need screen position for cluster lookup and dithering,
// and world position cannot give it for viewmodel pixels (they use a different projection).
var<private> LIGHT_FRAG: vec4f;
// World position being shaded, and whether the caller set it. Passes that leave it unset get the global ambient.
var<private> LIGHT_WORLD: vec4f;

@group(1) @binding(0) var shadow_map: texture_depth_2d_array;
@group(1) @binding(1) var shadow_samp: sampler_comparison;
@group(1) @binding(2) var<uniform> shadow: ShadowData;
@group(1) @binding(3) var<storage, read> light_buf: LightBuffer;
@group(1) @binding(4) var<storage, read> clusters: ClusterBuffer;
@group(1) @binding(5) var ao_tex: texture_2d<f32>;          // R8Unorm, render resolution (1.0 = unoccluded)
@group(1) @binding(6) var lin_samp: sampler;                // linear clamp
@group(1) @binding(7) var sky_lut_ab: texture_2d_array<f32>; // sky-view LUTs: layer 0 sun, layer 1 moon
@group(1) @binding(9) var aerial_lut: texture_3d<f32>;      // aerial perspective froxels; stub 1x1x1
@group(1) @binding(10) var prepass_depth: texture_depth_2d;   // prepass depth (reverse-Z, jittered), render resolution
// Probe irradiance (gi.rs): 6 faces side by side along x (64 probes each), near grid in y 0..8 and far grid in
// y 8..16, 64 slices in z. Rgba16Float, klx.
@group(1) @binding(11) var gi_probes: texture_3d<f32>;
// Local shadow atlas (passes/shadows.rs): 4x4 grid of 512px tiles in one 2048x2048 depth texture.
// (Grass's toroidal track map moved to the grass pass's private group 3 to stay within 16 sampled textures.)
@group(1) @binding(12) var local_shadow_atlas: texture_depth_2d;
// Reflection probe / environment cubemap fallback (reflection_probe.rs): Rgba16Float cube with
// GGX-prefiltered roughness mips. Default 1x1 fallback with probe_weight = 0 (bit-identical ambient).
@group(1) @binding(13) var reflection_probe_tex: texture_cube<f32>;
// probe_data: params = (weight 0..1, max mip, intensity, box-project 0/1); center xyz; extents xyz.
struct ReflectionProbeData {
    params: vec4f,
    center: vec4f,
    extents: vec4f,
}
@group(1) @binding(14) var<uniform> probe_data: ReflectionProbeData;
