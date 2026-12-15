// meter.wgsl: exposure metering. One 256-thread workgroup walks a small mip of the pre-exposed HDR image (the bloom downsample chain,
// around 240x150 at 1080p-class sizes) and writes the centre-weighted average of log2 luminance into `out[0]`.
// Viewmodel pixels (reverse-Z depth >= 0.9) are excluded (a dark weapon in the corner must not raise exposure); each sample's log
// luminance is clamped so a small bright source (sun disc, lamp) cannot drag the average down.
// The CPU reads the value back asynchronously (post.rs): a few frames of latency, never a stall.
struct Params {
    src_size: vec4f,     // mip size: w, h, 1/w, 1/h
    depth_size: vec4f,   // render resolution
    cfg: vec4f,          // x centre sigma (fraction of the screen), y max log2 luminance, z min log2 luminance, w unused
}
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var<storage, read_write> out: array<f32, 4>;

var<workgroup> sh_sum: array<f32, 256>;
var<workgroup> sh_w: array<f32, 256>;

@compute @workgroup_size(256, 1, 1)
fn meter(@builtin(local_invocation_index) li: u32) {
    let w = u32(P.src_size.x);
    let h = u32(P.src_size.y);
    let total = w * h;
    var acc = 0.0;
    var wacc = 0.0;
    for (var idx = li; idx < total; idx += 256u) {
        let p = vec2u(idx % w, idx / w);
        let uv = (vec2f(p) + 0.5) * P.src_size.zw;
        let c = textureLoad(src, vec2i(p), 0).rgb;
        let lum = dot(clamp(c, vec3f(0.0), vec3f(60000.0)), vec3f(0.2126, 0.7152, 0.0722));
        let r = (uv - 0.5) * vec2f(P.src_size.x / P.src_size.y, 1.0);
        var wt = 0.3 + exp(-dot(r, r) / (2.0 * P.cfg.x * P.cfg.x));
        let d = textureLoad(depth_tex, clamp(vec2i(uv * P.depth_size.xy), vec2i(0), vec2i(P.depth_size.xy) - vec2i(1)), 0);
        if (d >= 0.9) {
            wt = 0.0;
        }
        let lg = clamp(log2(max(lum, 1e-6)), P.cfg.z, P.cfg.y);
        acc += lg * wt;
        wacc += wt;
    }
    sh_sum[li] = acc;
    sh_w[li] = wacc;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s = s >> 1u) {
        if (li < s) {
            sh_sum[li] += sh_sum[li + s];
            sh_w[li] += sh_w[li + s];
        }
        workgroupBarrier();
    }
    if (li == 0u) {
        out[0] = sh_sum[0] / max(sh_w[0], 1e-4);
        out[1] = sh_w[0];
    }
}
