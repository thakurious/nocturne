// water_history.wgsl: per-frame crest-foam persistence texture (256 x 256, tiled over 61 m of rest space).
// New foam is generated where the band-1 Jacobian compresses (8 to 30 m breaking waves), and previous foam
// decays with a 1.5 s time constant so it trails behind the crest that made it. Band 1's tile side is 61 m,
// so the 61 m history tile wraps in step with the wave field and never repeats a mismatch. OWNER: wave 4 water task.
// Group 0 bindings: 0 uniform, 1 band derivatives array, 2 band displacement array, 3 sampler, 4 prev history.

struct HistoryParams {
    params: vec4f, // x time, y dt, z decay tau, w reset flag
};
@group(0) @binding(0) var<uniform> hp: HistoryParams;
@group(0) @binding(1) var band_deriv: texture_2d_array<f32>;
@group(0) @binding(2) var band_disp: texture_2d_array<f32>;
@group(0) @binding(3) var hist_samp: sampler;
@group(0) @binding(4) var prev_history: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4f,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    var o: VsOut;
    o.pos = vec4f(p[vi], 0.0, 1.0);
    return o;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let uv = in.pos.xy / 256.0;
    let rest = uv * 61.0;
    let d = textureSampleLevel(band_deriv, hist_samp, rest / 61.0, 1, 0.0);
    let s = textureSampleLevel(band_disp, hist_samp, rest / 61.0, 1, 0.0);
    let jac = (1.0 + d.z) * (1.0 + d.w) - s.w * s.w;
    let src = clamp((0.960 - jac) / 0.020, 0.0, 1.0);
    let oldv = textureSampleLevel(prev_history, hist_samp, uv, 0.0).r;
    let decay = exp(-clamp(hp.params.y, 0.0, 0.25) / max(hp.params.z, 0.05));
    var keep = oldv * decay;
    if (hp.params.w > 0.5) {
        keep = 0.0;
    }
    let outv = max(src, keep);
    return vec4f(outv, 0.0, 0.0, 1.0);
}
