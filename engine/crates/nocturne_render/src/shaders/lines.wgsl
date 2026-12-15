// lines.wgsl: debug lines, drawn into the post-TAA HDR target (group 0 only; dev-overlay semantics: always on
// top, no depth test). OWNER: particles/FX engineer (lives in passes/particles.rs together with sprites; decals
// are passes/decals.rs). Positioned with the UNJITTERED `view_proj_nj`: the buffer they draw into is the
// resolved, unjittered image, and the jittered matrix would shimmer the line endpoints by the jitter each frame.
#include "common.wgsl"

struct VsIn {
    @location(0) pos: vec3f,
    @location(1) color: vec4f,
}
struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) color: vec4f,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var o: VsOut;
    o.pos = G.view_proj_nj * vec4f(in.pos, 1.0);
    o.color = in.color;
    return o;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    return vec4f(in.color.rgb, 1.0);
}
