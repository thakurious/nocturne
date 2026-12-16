// ui.wgsl: immediate-mode UI triangles in OUTPUT pixels. Group 0 (globals) + group 3 (texture + sampler).
// OWNER: UI engineer.
// Colours arrive as sRGB-encoded bytes (unorm8x4). If the output format is an *Srgb format the hardware
// encodes, so we decode to linear first; otherwise (OUTPUT_SRGB_ENCODE) they pass through unchanged.
#include "common.wgsl"

@group(3) @binding(0) var ui_tex: texture_2d<f32>;
@group(3) @binding(1) var ui_samp: sampler;

struct VsIn {
    @location(0) pos: vec2f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
}
struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var o: VsOut;
    let ndc = vec2f(in.pos.x * G.output_size.z * 2.0 - 1.0, 1.0 - in.pos.y * G.output_size.w * 2.0);
    o.pos = vec4f(ndc, 0.0, 1.0);
    o.uv = in.uv;
    o.color = in.color;
    return o;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let t = textureSample(ui_tex, ui_samp, in.uv);
    var c = in.color;
#ifndef OUTPUT_SRGB_ENCODE
    c = vec4f(srgb_to_linear(c.rgb), c.a);
#endif
    // The glyph atlas stores a signed-distance field (0.5 = the stroke edge, kestrel_present::font); reconstruct
    // a crisp, resolution-independent edge with a screen-space-derivative-sized antialiasing band. Flat-coloured
    // geometry (the Solid 1x1 white texture, or any future plain-alpha texture) samples a constant 1.0 here, so
    // `smoothstep(0.5 - aa, 0.5 + aa, 1.0) == 1.0` regardless of `aa`: this threshold is transparent to it.
    let aa = max(fwidth(t.a), 1e-4);
    let edge = smoothstep(0.5 - aa, 0.5 + aa, t.a);
    return vec4f(c.rgb * t.rgb, c.a * edge);
}
