// prepass.wgsl: depth + world normal/roughness + screen-space velocity. Group 0 only (no textures).
// OWNER: render foundation.
//
// Targets: 0 = Rgba16Float (xyz world GEOMETRIC normal, w roughness factor of the material);
//          1 = Rg16Float   (current uv - previous uv, both unjittered; static background = 0).
// The CUTOUT variant also binds group 2 (material textures) and discards fragments below the alpha cutoff.
#include "common.wgsl"
#ifdef SKINNED
#include "skinned_common.wgsl"
#endif

#ifdef CUTOUT
@group(2) @binding(0) var tex_albedo: texture_2d_array<f32>;
@group(2) @binding(3) var mat_samp: sampler;
@group(2) @binding(6) var tex_hero_albedo: texture_2d_array<f32>;

// Coverage-preserving alpha test: scale the sampled alpha with the mip level so thin leaves do not vanish at range.
fn cutout_discard(m: Material, uv: vec2f, duvdx: vec2f, duvdy: vec2f) -> bool {
    var a = 0.0;
    var sz = 1.0;
    if (m.params.w > 0.5) {
        sz = f32(textureDimensions(tex_hero_albedo).x);
        a = textureSampleGrad(tex_hero_albedo, mat_samp, uv, m.ids.x, duvdx, duvdy).a;
    } else {
        sz = f32(textureDimensions(tex_albedo).x);
        a = textureSampleGrad(tex_albedo, mat_samp, uv, m.ids.x, duvdx, duvdy).a;
    }
    let lx = length(duvdx) * sz;
    let ly = length(duvdy) * sz;
    let mip = max(log2(max(max(lx, ly), 1e-8)), 0.0);
    return a * (1.0 + mip * 0.25) < m.detail.w;
}
#endif

struct VsIn {
    @builtin(instance_index) inst: u32,
    @location(0) pos: vec3f,
    @location(1) normal: vec4f,
    @location(2) tangent: vec4f,
    @location(3) uv: vec2f,
    @location(4) color: vec4f,
#ifdef SKINNED
    @location(5) joints: vec4u,
    @location(6) weights: vec4f,
#endif
}
struct VsOut {
    @builtin(position) @invariant pos: vec4f,
    @location(0) normal: vec3f,
    @location(1) clip_nj: vec4f,
    @location(2) prev_clip_nj: vec4f,
    @location(3) @interpolate(flat) inst: u32,
#ifdef CUTOUT
    @location(4) uv: vec2f,
#endif
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
#ifdef SKINNED
    let si = skin_instances[in.inst];
    let cur_dq = skin_curr(si, in.joints, in.weights);
    let prev_dq = skin_prev(si, in.joints, in.weights);
    let cur_local = dq_transform_point(cur_dq, in.pos);
    let prev_local = dq_transform_point(prev_dq, in.pos);
    let p = skin_instance_position(si, cur_local, prev_local);
    let n = skin_inst_normal(si, normalize(dq_rotate(cur_dq.real, in.normal.xyz)));
#else
    let inst = instances[in.inst];
    // Zero wind must stop the wind sway completely (wind_offset still has a base amplitude at speed 0).
    let p = instance_position(inst, in.pos, select(0.0, in.color.a, length(G.wind.xy) > 1e-3));
    let n = inst_normal(inst, in.normal.xyz);
#endif
    var o: VsOut;
    o.pos = p.clip;
    o.normal = n;
    o.clip_nj = p.clip_nj;
    o.prev_clip_nj = p.prev_clip_nj;
    o.inst = in.inst;
#ifdef CUTOUT
    o.uv = in.uv;
#endif
    return o;
}

struct FsOut {
    @location(0) normal_rough: vec4f,
    @location(1) velocity: vec2f,
}

@fragment
fn fs_main(in: VsOut) -> FsOut {
#ifdef SKINNED
    let si = skin_instances[in.inst];
    let m = materials[si.material];
    let tint_alpha = si.tint.a;
#else
    let inst = instances[in.inst];
    let m = materials[inst.material];
    let tint_alpha = inst.tint.a;
#endif
#ifdef CUTOUT
    let duvdx = dpdx(in.uv);
    let duvdy = dpdy(in.uv);
#endif
    // Screen-door fade-out: exact same pixel decision as forward.wgsl (same @invariant position).
    if (dither_discard(tint_alpha, in.pos.xy)) { discard; }
#ifdef CUTOUT
    if (cutout_discard(m, in.uv, duvdx, duvdy)) { discard; }
#endif
    var o: FsOut;
    o.normal_rough = vec4f(normalize(in.normal), clamp(m.params.x, 0.0, 1.0));
    let cur = in.clip_nj.xy / in.clip_nj.w;
    let prv = in.prev_clip_nj.xy / in.prev_clip_nj.w;
    o.velocity = (cur - prv) * vec2f(0.5, -0.5);
    return o;
}
