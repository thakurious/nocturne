// trail.wgsl: additive/alpha sword and claw ribbon trails. Drawn into HDR scene colour before TAA/bloom
// with depth test (read-only depth, no depth write) so glowing blade arcs bloom without z-fighting.
#include "common.wgsl"

struct VsIn {
    @location(0) pos: vec3f,
    @location(1) color: vec4f,
    @location(2) uv: vec2f,
}

struct VsOut {
    @builtin(position) @invariant pos: vec4f,
    @location(0) color: vec4f,
    @location(1) uv: vec2f,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var o: VsOut;
    o.pos = G.view_proj * vec4f(in.pos, 1.0);
    o.color = in.color;
    o.uv = in.uv;
    return o;
}

@fragment
fn fs_additive(in: VsOut) -> @location(0) vec4f {
    // Premultiplied additive: rgb * a added straight into the HDR scene buffer.
    let c = max(in.color.rgb, vec3f(0.0));
    let a = clamp(in.color.a, 0.0, 4.0);
    return vec4f(c * a, a);
}

@fragment
fn fs_alpha(in: VsOut) -> @location(0) vec4f {
    return vec4f(max(in.color.rgb, vec3f(0.0)), clamp(in.color.a, 0.0, 1.0));
}
