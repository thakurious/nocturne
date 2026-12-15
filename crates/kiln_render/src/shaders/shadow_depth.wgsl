// shadow_depth.wgsl: depth-only pass for one shadow layer. OWNER: lighting (passes/shadows.rs).
// Group 0 = frame globals + instances; group 3 = this layer's world -> shadow clip matrix.
// The CUTOUT variant also binds group 2 (material textures) and discards fragments below the alpha cutoff.
#include "common.wgsl"

#ifdef CUTOUT
@group(2) @binding(0) var tex_albedo: texture_2d_array<f32>;
@group(2) @binding(3) var mat_samp: sampler;
@group(2) @binding(6) var tex_hero_albedo: texture_2d_array<f32>;
#endif

struct ShadowLayer {
    view_proj: mat4x4f,
}
@group(3) @binding(0) var<uniform> layer: ShadowLayer;

struct VsIn {
    @builtin(instance_index) inst: u32,
    @location(0) pos: vec3f,
#ifdef CUTOUT
    @location(3) uv: vec2f,
#endif
    @location(4) color: vec4f,
}

#ifdef CUTOUT
struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) inst: u32,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let inst = instances[in.inst];
    var world = inst_pos(inst, in.pos);
    if ((inst.flags & FLAG_WIND) != 0u) {
        world = world + wind_offset(world, select(0.0, in.color.a, length(G.wind.xy) > 1e-3), G.time.x);
    }
    var o: VsOut;
    o.pos = layer.view_proj * vec4f(world, 1.0);
    o.uv = in.uv;
    o.inst = in.inst;
    return o;
}

@fragment
fn fs_main(in: VsOut) {
    let m = materials[instances[in.inst].material];
    let duvdx = dpdx(in.uv);
    let duvdy = dpdy(in.uv);
    var a = 0.0;
    var sz = 1.0;
    if (m.params.w > 0.5) {
        sz = f32(textureDimensions(tex_hero_albedo).x);
        a = textureSampleGrad(tex_hero_albedo, mat_samp, in.uv, m.ids.x, duvdx, duvdy).a;
    } else {
        sz = f32(textureDimensions(tex_albedo).x);
        a = textureSampleGrad(tex_albedo, mat_samp, in.uv, m.ids.x, duvdx, duvdy).a;
    }
    let lx = length(duvdx) * sz;
    let ly = length(duvdy) * sz;
    let mip = max(log2(max(max(lx, ly), 1e-8)), 0.0);
    if (a * (1.0 + mip * 0.25) < m.detail.w) { discard; }
}
#else
@vertex
fn vs_main(in: VsIn) -> @builtin(position) vec4f {
    let inst = instances[in.inst];
    var world = inst_pos(inst, in.pos);
    if ((inst.flags & FLAG_WIND) != 0u) {
        world = world + wind_offset(world, select(0.0, in.color.a, length(G.wind.xy) > 1e-3), G.time.x);
    }
    return layer.view_proj * vec4f(world, 1.0);
}
#endif
