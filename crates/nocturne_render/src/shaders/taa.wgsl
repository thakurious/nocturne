// taa.wgsl: temporal anti-aliasing / temporal upscaling resolve, one compute thread per OUTPUT pixel.
// OWNER: AO/temporal/post engineer. Written from docs/references/temporal-post-performance.md 3.1 / 3.2 (mechanisms only) and the
// Blueprint Bin Playdead temporal-AA guide (variance clip, velocity dilation, luma weighting).
//
// Inputs (render resolution): scene colour (pre-exposed linear HDR), depth (reverse-Z), velocity (uv_cur - uv_prev, unjittered,
// background = 0). History + output live at OUTPUT size of this pass: the display size for the temporal upscaler, the render size
// otherwise (then the spatial upscaler runs in post). Native TAA is the special case output size == render size.
//
// History texel: rgb = radiance in the pre-exposure units of the frame that wrote it, a = accumulated sample count N.
// Filtering, rectification and blending happen in a luma-weighted YCoCg space (t = c / (1 + luma(c))) so a single hot pixel cannot
// dominate; storage stays raw linear (fp16), the weighting only exists in fp32 registers.
//
// Does not include common.wgsl (compute cannot see group 0): everything it needs comes in `Params`.

struct Params {
    sky_reproj: mat4x4f,   // prev_view_proj_nj * rotation(inv_view): view-space direction (x right, y up, z -1 forward) -> previous clip
    render_size: vec4f,    // w, h, 1/w, 1/h
    out_size: vec4f,       // history / output resolution
    jitter: vec4f,         // xy: this frame's NDC jitter, zw: previous
    proj: vec4f,           // tan_x, tan_y, near, frame index
    cfg0: vec4f,           // x exposure ratio (now / history frame), y alpha_min, z variance gamma, w sample-count cap
    cfg1: vec4f,           // x viewmodel alpha_min, y viewmodel gamma, z reconstruction kernel sharpness, w velocity (px) where alpha_min is fully raised
    flags: vec4u,          // x history valid (0 = cut / resize: take the current frame), y 1 = native (output == render size), z unused
    wk: array<vec4f, 3>,   // native mode: the nine 3x3 reconstruction weights (row-major, w[0..8]); identical for every pixel
}

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var vel_tex: texture_2d<f32>;
@group(0) @binding(4) var hist_tex: texture_2d<f32>;
@group(0) @binding(5) var hist_samp: sampler;
@group(0) @binding(6) var out_tex: texture_storage_2d<rgba16float, write>;

const VIEWMODEL_DEPTH: f32 = 0.9;
const LUMA = vec3f(0.2126, 0.7152, 0.0722);

fn luma(c: vec3f) -> f32 {
    return dot(c, LUMA);
}

// radiance -> weighted YCoCg and back
fn to_t(c_in: vec3f) -> vec3f {
    var c = c_in;
    if (any(c != c)) {
        c = vec3f(0.0);
    }
    c = clamp(c, vec3f(0.0), vec3f(60000.0));
    let t = c / (1.0 + luma(c));
    return vec3f(0.25 * t.r + 0.5 * t.g + 0.25 * t.b, 0.5 * t.r - 0.5 * t.b, -0.25 * t.r + 0.5 * t.g - 0.25 * t.b);
}
fn from_t(y: vec3f) -> vec3f {
    let t = vec3f(y.x + y.y - y.z, y.x + y.z, y.x - y.y - y.z);
    let l = clamp(luma(t), 0.0, 0.9999);
    return max(t, vec3f(0.0)) / (1.0 - l);
}

// Variance/AABB clip: pull `h` along the line to the box centre until it is inside [bmin, bmax] (clipping, not per-channel
// clamping, so the colour keeps its hue line).
fn clip_to_box(bmin: vec3f, bmax: vec3f, h: vec3f) -> vec3f {
    let centre = (bmax + bmin) * 0.5;
    let e = (bmax - bmin) * 0.5 + vec3f(1e-5);
    let v = h - centre;
    let a = abs(v / e);
    let m = max(a.x, max(a.y, a.z));
    return select(h, centre + v / m, m > 1.0);
}

// Bilinear history fetch (one hardware-filtered tap, returning raw RGBA so the alpha sample count comes
// for free). History is already at output resolution so the reprojection offset is small; doing the
// weighted-YCoCg conversion once after filtering is much cheaper than five Catmull converts per pixel.
fn sample_history(uv: vec2f) -> vec4f {
    return textureSampleLevel(hist_tex, hist_samp, uv, 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn taa_resolve(@builtin(global_invocation_id) gid: vec3u) {
    let osz = vec2i(P.out_size.xy);
    if (gid.x >= u32(osz.x) || gid.y >= u32(osz.y)) {
        return;
    }
    let o = vec2i(gid.xy);
    let rsz = vec2i(P.render_size.xy);
    let uv_o = (vec2f(o) + 0.5) * P.out_size.zw;

    // Where do the jittered render-resolution samples sit relative to this output pixel? (see globals.rs: unjittered position of
    // the sample shaded at render pixel q is q + 0.5 - jitter_px, jitter_px = (jx * w / 2, -jy * h / 2)).
    let jpx = vec2f(P.jitter.x * 0.5 * P.render_size.x, -P.jitter.y * 0.5 * P.render_size.y);
    let rho = uv_o * P.render_size.xy + jpx - 0.5;
    let q0 = vec2i(floor(rho + 0.5));

    // 3x3 current neighbourhood: Gaussian-weighted reconstruction + statistics for rectification, and the nearest-depth tap.
    var wsum = 0.0;
    var cur = vec3f(0.0);
    var m1 = vec3f(0.0);
    var m2 = vec3f(0.0);
    var bmin = vec3f(1e9);
    var bmax = vec3f(-1e9);
    let beta = P.cfg1.z;
    let native = P.flags.y != 0u;
    // Separable Gaussian reconstruction weights for upscaling (3 x-weights + 3 y-weights instead of
    // nine 2D exp2 calls per output pixel). Native mode uses the precomputed uniform table.
    var wxs = array<f32, 3>(0.0, 0.0, 0.0);
    var wys = array<f32, 3>(0.0, 0.0, 0.0);
    if (!native) {
        let frac = rho - vec2f(q0);
        for (var a = -1; a <= 1; a++) {
            let df = f32(a) - frac;
            let e = exp2(-2.29 * 1.4427 * df * df * beta);
            wxs[a + 1] = e.x;
            wys[a + 1] = e.y;
        }
    }
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let qr = q0 + vec2i(i, j);
            let q = clamp(qr, vec2i(0), rsz - vec2i(1));
            let t = to_t(textureLoad(scene_tex, q, 0).rgb);
            let k = u32((j + 1) * 3 + (i + 1));
            var w = P.wk[k / 4u][k % 4u];
            if (!native) {
                w = wxs[i + 1] * wys[j + 1];
            }
            cur += t * w;
            wsum += w;
            m1 += t * w;
            m2 += t * t * w;
            bmin = min(bmin, t);
            bmax = max(bmax, t);
        }
    }
    // Nearest-depth tap for velocity dilation: centre + 4 neighbours (cross). Also track the far end of the
    // same cross so high-contrast silhouettes (dark tree against bright sky) can shorten temporal history
    // instead of ringing / halo-ing across the edge.
    var near_d = -1.0;
    var near_min_d = 2.0;
    var near_q = q0;
    for (var n = 0; n < 5; n++) {
        let off = select(select(vec2i(1, 0), vec2i(-1, 0), n == 1), select(vec2i(0, 1), vec2i(0, -1), n == 3), n >= 2);
        let q = clamp(q0 + select(off, vec2i(0), n == 4), vec2i(0), rsz - vec2i(1));
        let d = textureLoad(depth_tex, q, 0);
        near_min_d = min(near_min_d, d);
        if (d > near_d) {
            near_d = d;
            near_q = q;
        }
    }
    cur = cur / max(wsum, 1e-4);
    // Weighted moments: in upscaling mode the reconstruction kernel is centred on the output pixel's
    // footprint, so the variance box hugs the actual shaded samples instead of being widened by the far
    // ring of the 3x3 neighbourhood (which caused bright-sky bleeding around thin dark silhouettes).
    let mu = m1 / max(wsum, 1e-4);
    let sigma = sqrt(max(m2 / max(wsum, 1e-4) - mu * mu, vec3f(0.0)));

    // Velocity of the nearest surface (dilation). Sky (depth 0) has none in the buffer: reproject from camera rotation.
    var vel = textureLoad(vel_tex, near_q, 0).xy;
    let is_sky = near_d <= 1e-7;
    let is_vm = near_d >= VIEWMODEL_DEPTH;
    if (is_sky) {
        let ndc = vec2f(uv_o.x * 2.0 - 1.0, 1.0 - uv_o.y * 2.0);
        let dir = vec4f(ndc.x * P.proj.x, ndc.y * P.proj.y, -1.0, 0.0);
        let pc = P.sky_reproj * dir;
        if (pc.w > 1e-6) {
            let prev_uv = vec2f(pc.x / pc.w * 0.5 + 0.5, 0.5 - pc.y / pc.w * 0.5);
            vel = uv_o - prev_uv;
        } else {
            vel = vec2f(0.0);
        }
    }
    let uv_h = uv_o - vel;
    let vel_px = length(vel * P.out_size.xy);
    let in_screen = all(uv_h > vec2f(0.0)) && all(uv_h < vec2f(1.0));

    var out_rgb = from_t(cur);
    var out_n = 1.0;
    if (P.flags.x != 0u && in_screen) {
        let hraw = sample_history(uv_h);
        // History is stored in the pre-exposure units of the frame that wrote it: rescale to this frame's
        // before converting to the weighted-YCoCg clipping space (single conversion, no round trip).
        var h = to_t(hraw.rgb * P.cfg0.x);
        let gamma = select(P.cfg0.z, P.cfg1.y, is_vm);
        var bmin2 = max(mu - sigma * gamma, bmin);
        var bmax2 = min(mu + sigma * gamma, bmax);
        // In upscaling mode the current samples undersample the pixel footprint; keep the box from collapsing.
        let pad = 0.01 + 0.02 * saturate(1.0 - P.render_size.x * P.out_size.z);
        bmin2 -= vec3f(pad, pad, pad);
        bmax2 += vec3f(pad, pad, pad);
        let hc = clip_to_box(bmin2, bmax2, h);

        // The history alpha carries the sample count plus 0.5 when the pixel belonged to the first-person weapon layer: history that
        // crosses layers (weapon over world) is rejected even when the colours are similar and the colour clip cannot tell.
        let h_was_vm = fract(hraw.a) > 0.25;
        var n = clamp(floor(hraw.a), 1.0, P.cfg0.w);
        if (h_was_vm != is_vm) {
            n = 0.0;
        }
        // Depth discontinuity in the current neighbourhood (e.g. tree silhouette over sky): do not let
        // bright/dark history bleed across the edge, which reads as a halo around hard outlines.
        let depth_edge = near_d > 1e-7 && (near_d - near_min_d) > 0.2 * near_d;
        if (depth_edge) {
            n = min(n, 2.0);
        }
        // History that had to be clipped far (shading change, disocclusion): shorten the accumulation, softly.
        let moved = abs(h.x - hc.x) / (max(h.x, hc.x) + 0.02);
        if (moved > 0.5) {
            n = min(n, 4.0);
        }
        // Anti-flicker (luminance feedback, after the Playdead guide): the more the clipped history differs from the current colour the more
        // weight the current sample gets, so a thin feature that drops in and out of the neighbourhood is damped instead of toggled.
        let dl = abs(cur.x - hc.x) / max(max(cur.x, hc.x), 0.2);
        let fb = 0.88 + 0.09 * (1.0 - dl) * (1.0 - dl);
        let amin_base = select(1.0 - fb, P.cfg1.x, is_vm);
        // Resampling a moving history blurs it: accumulate more slowly the faster the pixel moves.
        let amin = mix(amin_base, max(amin_base, 0.4), smoothstep(0.5, P.cfg1.w, vel_px));
        let alpha = clamp(max(1.0 / (n + 1.0), amin), 0.0, 1.0);
        out_rgb = from_t(mix(hc, cur, alpha));
        out_n = min(n + 1.0, P.cfg0.w);
    }
    textureStore(out_tex, o, vec4f(min(out_rgb, vec3f(60000.0)), out_n + select(0.0, 0.5, is_vm)));
}
