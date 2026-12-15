// upscale.wgsl: edge-adaptive spatial upscale (gradient-steered 12-tap reconstruction with a signed kernel and a local-range clamp),
// used when the image reaching post is smaller than the output (Upscaler::Spatial, or TAA off at render_scale < 1).
// OWNER: AO/temporal/post engineer. From the Blueprint Bin "spatial-image-upscaling--blinue-magpie" mechanism description
// (EASU: 12 taps, luma-gradient steering, kernel rotation, inner-tap clamp). Written from the description, no third-party source.
// Works in the luma-compressed space t = c / (1 + luma(c)) so HDR highlights do not ring; output is linear radiance again.
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> U: vec4f;   // output size w, h, 1/w, 1/h

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    var o: VsOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2f(x, y);
    return o;
}

fn luma(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}
fn comp(c_in: vec3f) -> vec3f {
    let c = clamp(select(c_in, vec3f(0.0), c_in != c_in), vec3f(0.0), vec3f(60000.0));
    return c / (1.0 + luma(c));
}
fn decomp(t: vec3f) -> vec3f {
    let l = clamp(luma(t), 0.0, 0.9999);
    return max(t, vec3f(0.0)) / (1.0 - l);
}
fn lproxy(t: vec3f) -> f32 {
    return t.g + (t.r + t.b) * 0.5;
}

fn tap(p: vec2i, size: vec2i) -> vec3f {
    return comp(textureLoad(src, clamp(p, vec2i(0), size - vec2i(1)), 0).rgb);
}

// Accumulate one inner corner's steering terms. `w` is its bilinear weight.
fn corner(lc: f32, lxm: f32, lxp: f32, lym: f32, lyp: f32, w: f32, dir: ptr<function, vec2f>, len: ptr<function, f32>) {
    // x axis
    let ax = lc - lxm;
    let bx = lxp - lc;
    let sx = ax + bx;
    (*dir).x += sx * w;
    let rx = saturate(abs(sx) / max(max(abs(ax), abs(bx)), 1e-6));
    (*len) += rx * rx * w;
    // y axis
    let ay = lc - lym;
    let by = lyp - lc;
    let sy = ay + by;
    (*dir).y += sy * w;
    let ry = saturate(abs(sy) / max(max(abs(ay), abs(by)), 1e-6));
    (*len) += ry * ry * w;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let ssz = vec2i(textureDimensions(src));
    let p = in.uv * vec2f(ssz) - 0.5;
    let fp = floor(p);
    let f = p - fp;
    let a = vec2i(fp);
    //      b c
    //    e f g h
    //    i j k l
    //      n o
    let cb = tap(a + vec2i(0, -1), ssz);
    let cc = tap(a + vec2i(1, -1), ssz);
    let ce = tap(a + vec2i(-1, 0), ssz);
    let cf = tap(a + vec2i(0, 0), ssz);
    let cg = tap(a + vec2i(1, 0), ssz);
    let ch = tap(a + vec2i(2, 0), ssz);
    let ci = tap(a + vec2i(-1, 1), ssz);
    let cj = tap(a + vec2i(0, 1), ssz);
    let ck = tap(a + vec2i(1, 1), ssz);
    let cl = tap(a + vec2i(2, 1), ssz);
    let cn = tap(a + vec2i(0, 2), ssz);
    let co = tap(a + vec2i(1, 2), ssz);
    let lb = lproxy(cb); let lc = lproxy(cc); let le = lproxy(ce); let lf = lproxy(cf);
    let lg = lproxy(cg); let lh = lproxy(ch); let li = lproxy(ci); let lj = lproxy(cj);
    let lk = lproxy(ck); let ll = lproxy(cl); let ln = lproxy(cn); let lo = lproxy(co);

    var dir = vec2f(0.0);
    var len = 0.0;
    corner(lf, le, lg, lb, lj, (1.0 - f.x) * (1.0 - f.y), &dir, &len);
    corner(lg, lf, lh, lc, lk, f.x * (1.0 - f.y), &dir, &len);
    corner(lj, li, lk, lf, ln, (1.0 - f.x) * f.y, &dir, &len);
    corner(lk, lj, ll, lg, lo, f.x * f.y, &dir, &len);

    let dir2 = dot(dir, dir);
    var d = dir;
    if (dir2 < 1.0 / 32768.0) {
        d = vec2f(1.0, 0.0);
    } else {
        d = dir * inverseSqrt(dir2);
    }
    let t = (len * 0.5) * (len * 0.5);
    let stretch = dot(d, d) / max(abs(d.x), abs(d.y));
    let sx = 1.0 + (stretch - 1.0) * t;
    let sy = 1.0 - 0.5 * t;
    let lobe = 0.5 - 0.29 * t;
    let clp = 1.0 / lobe;

    var acc = vec3f(0.0);
    var wsum = 0.0;
    var pos = array<vec2f, 12>(
        vec2f(0.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 0.0), vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(2.0, 0.0),
        vec2f(-1.0, 1.0), vec2f(0.0, 1.0), vec2f(1.0, 1.0), vec2f(2.0, 1.0), vec2f(0.0, 2.0), vec2f(1.0, 2.0));
    var col = array<vec3f, 12>(cb, cc, ce, cf, cg, ch, ci, cj, ck, cl, cn, co);
    for (var k = 0; k < 12; k++) {
        let o = pos[k] - f;
        let vx = dot(o, d) * sx;
        let vy = dot(o, vec2f(-d.y, d.x)) * sy;
        let q = min(vx * vx + vy * vy, clp);
        let w0 = 0.4 * q - 1.0;
        let w1 = lobe * q - 1.0;
        let w = (1.5625 * w0 * w0 - 0.5625) * w1 * w1;
        acc += col[k] * w;
        wsum += w;
    }
    let lo_c = min(min(cf, cg), min(cj, ck));
    let hi_c = max(max(cf, cg), max(cj, ck));
    var r = acc / select(1.0, wsum, abs(wsum) > 1e-6);
    if (abs(wsum) < 1e-6 || any(r != r)) {
        r = mix(mix(cf, cg, f.x), mix(cj, ck, f.x), f.y);   // bilinear fallback
    }
    r = clamp(r, lo_c, hi_c);
    return vec4f(decomp(r), 1.0);
}
