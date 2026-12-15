// gtao.wgsl: ground-truth ambient occlusion (horizon-slice integral with bent normals), three compute entry points.
// OWNER: AO/temporal/post engineer.  Written from the research brief (docs/references/gi-ao-reflections.md 3.1) and the
// Blueprint Bin XeGTAO guide (mechanism only; no third-party code).
//
//   gtao_prefilter : depth (render res) -> view-space linear depth pyramid, mip0 at HALF resolution (R32Float x4 mips).
//                    mip0 is a point sample (rotating 2x2 phase per frame), mips 1..3 are depth-weighted (far-biased) averages.
//   gtao_main      : half-res horizon integration -> ao_raw (rgb = view-space bent normal * 0.5 + 0.5, a = visibility)
//   gtao_upsample  : depth/plane-aware 4x4 reconstruction to render resolution -> ao_tex (rgb = WORLD bent normal*0.5+0.5, a = AO)
//
// Does NOT include common.wgsl: compute shaders cannot see group 0 (vertex+fragment only), so everything needed from the
// globals arrives in `Params`. View space here is "x right, y up, z = forward distance (positive)" (engine view * (1,1,-1)).
// Variants: SLICES / STEPS (compile-time, quality tier), BENT (bent normals on/off).
#include "gtao_hooks.wgsl"

#ifndef SLICES
#define SLICES 2
#endif
#ifndef STEPS
#define STEPS 3
#endif

struct Params {
    view: mat4x4f,        // engine world -> view
    inv_view: mat4x4f,
    full_size: vec4f,     // render resolution: w, h, 1/w, 1/h
    half_size: vec4f,     // AO resolution
    proj: vec4f,          // tan_x, tan_y, near, 0
    jitter: vec4f,        // xy current NDC jitter (y up)
    cfg0: vec4f,          // effect radius (m, includes multiplier), falloff_mul, falloff_add, final power
    cfg1: vec4f,          // thin occluder compensation, mip bias, strength, 0
    cfg2: vec4u,          // x noise frame index, y/z half-res sample phase (0/1), w flags (bit0: bent normals)
}

@group(0) @binding(0) var<uniform> P: Params;

const PI: f32 = 3.14159265359;
const HALF_PI: f32 = 1.57079632679;
const FAR_Z: f32 = 30000.0;           // "no surface" sentinel (sky, viewmodel): never occludes
const VIEWMODEL_DEPTH: f32 = 0.9;     // reverse-Z depth at/above which a pixel is the first-person weapon

fn view_pos(uv: vec2f, z: f32) -> vec3f {
    // Pixel centres were rasterised with the jittered projection: remove the jitter to get the true position.
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0) - P.jitter.xy;
    return vec3f(ndc.x * P.proj.x * z, ndc.y * P.proj.y * z, z);
}

// ------------------------------------------------------------------------------------------------ prefilter

@group(0) @binding(1) var depth_in: texture_depth_2d;
@group(0) @binding(2) var vz0_out: texture_storage_2d<r32float, write>;
@group(0) @binding(3) var vz1_out: texture_storage_2d<r32float, write>;
@group(0) @binding(4) var vz2_out: texture_storage_2d<r32float, write>;
@group(0) @binding(5) var vz3_out: texture_storage_2d<r32float, write>;

var<workgroup> s0: array<f32, 64>;   // 8x8 mip0 tile
var<workgroup> s1: array<f32, 16>;   // 4x4 mip1
var<workgroup> s2: array<f32, 4>;    // 2x2 mip2

// Far-biased reduction of four view depths (thin foreground items must not dominate far samples).
fn mip_reduce(a: f32, b: f32, c: f32, d: f32) -> f32 {
    let m = max(max(a, b), max(c, d));
    if (m > FAR_Z * 0.5) {
        return m;
    }
    let r = 0.75 * P.cfg0.x;
    let inv = 1.0 / (0.6 * r);
    let wa = saturate((r - (m - a)) * inv);
    let wb = saturate((r - (m - b)) * inv);
    let wc = saturate((r - (m - c)) * inv);
    let wd = saturate((r - (m - d)) * inv);
    return (a * wa + b * wb + c * wc + d * wd) / max(wa + wb + wc + wd, 1e-4);
}

@compute @workgroup_size(8, 8, 1)
fn gtao_prefilter(@builtin(global_invocation_id) gid: vec3u, @builtin(local_invocation_id) lid: vec3u) {
    let full = vec2i(P.full_size.xy);
    let hs = vec2u(P.half_size.xy);
    let off = vec2i(i32(P.cfg2.y), i32(P.cfg2.z));
    let f = min(vec2i(gid.xy) * 2 + off, full - vec2i(1));
    var z = FAR_Z;
    if (gid.x < hs.x && gid.y < hs.y) {
        let d = textureLoad(depth_in, f, 0);
        if (d > 1e-7 && d < VIEWMODEL_DEPTH) {
            z = P.proj.z / d;
        }
        textureStore(vz0_out, vec2i(gid.xy), vec4f(z, 0.0, 0.0, 0.0));
    }
    let li = lid.y * 8u + lid.x;
    s0[li] = z;
    workgroupBarrier();
    if ((lid.x & 1u) == 0u && (lid.y & 1u) == 0u) {
        let b = lid.y * 8u + lid.x;
        let m = mip_reduce(s0[b], s0[b + 1u], s0[b + 8u], s0[b + 9u]);
        let g1 = gid.xy / 2u;
        let h1 = (hs + 1u) / 2u;
        if (g1.x < h1.x && g1.y < h1.y) {
            textureStore(vz1_out, vec2i(g1), vec4f(m, 0.0, 0.0, 0.0));
        }
        s1[(lid.y / 2u) * 4u + lid.x / 2u] = m;
    }
    workgroupBarrier();
    if ((lid.x & 3u) == 0u && (lid.y & 3u) == 0u) {
        let b = (lid.y / 2u) * 4u + lid.x / 2u;
        let m = mip_reduce(s1[b], s1[b + 1u], s1[b + 4u], s1[b + 5u]);
        let g2 = gid.xy / 4u;
        let h2 = (hs + 3u) / 4u;
        if (g2.x < h2.x && g2.y < h2.y) {
            textureStore(vz2_out, vec2i(g2), vec4f(m, 0.0, 0.0, 0.0));
        }
        s2[(lid.y / 4u) * 2u + lid.x / 4u] = m;
    }
    workgroupBarrier();
    if (lid.x == 0u && lid.y == 0u) {
        let m = mip_reduce(s2[0], s2[1], s2[2], s2[3]);
        let g3 = gid.xy / 8u;
        let h3 = (hs + 7u) / 8u;
        if (g3.x < h3.x && g3.y < h3.y) {
            textureStore(vz3_out, vec2i(g3), vec4f(m, 0.0, 0.0, 0.0));
        }
    }
}

// ------------------------------------------------------------------------------------------------ main pass

@group(0) @binding(1) var vz_all: texture_2d<f32>;                 // 4 mips
@group(0) @binding(2) var normal_in: texture_2d<f32>;              // world geometric normal (xyz), roughness (w)
@group(0) @binding(3) var ao_raw_out: texture_storage_2d<rgba8unorm, write>;

fn hilbert_index(px: u32, py: u32) -> u32 {
    var index = 0u;
    var x = px;
    var y = py;
    for (var level = 32u; level > 0u; level = level / 2u) {
        let rx = u32((x & level) > 0u);
        let ry = u32((y & level) > 0u);
        index += level * level * ((3u * rx) ^ ry);
        if (ry == 0u) {
            if (rx == 1u) {
                x = 63u - x;
                y = 63u - y;
            }
            let t = x;
            x = y;
            y = t;
        }
    }
    return index;
}

// Spatio-temporal noise: 64x64 Hilbert tile + 288 per frame, mapped through the R2 sequence.
fn gtao_noise(pix: vec2u, frame: u32) -> vec2f {
    let idx = hilbert_index(pix.x & 63u, pix.y & 63u) + 288u * (frame & 63u);
    return fract(0.5 + f32(idx) * vec2f(0.75487766625, 0.56984029100));
}

// Rotate `x` by the rotation taking unit vector `a` onto unit vector `b` (Moller-Hughes).
fn rot_from_to(a: vec3f, b: vec3f, x: vec3f) -> vec3f {
    let v = cross(a, b);
    let c = dot(a, b);
    let h = 1.0 / (1.0 + c);
    return c * x + cross(v, x) + (h * dot(v, x)) * v;
}

fn mip_texel_pos(c: vec2i, mip: u32, off: vec2i) -> vec2f {
    // Full-resolution pixel-centre position (in pixels) represented by texel `c` of mip `mip`.
    if (mip == 0u) {
        return vec2f(c * 2 + off) + 0.5;
    }
    let s = f32(1u << (mip + 1u));
    return vec2f(c >> vec2u(mip)) * s + 0.5 * s;
}

@compute @workgroup_size(8, 8, 1)
fn gtao_main(@builtin(global_invocation_id) gid: vec3u) {
    let hs = vec2i(P.half_size.xy);
    if (gid.x >= u32(hs.x) || gid.y >= u32(hs.y)) {
        return;
    }
    let hp = vec2i(gid.xy);
    let off = vec2i(i32(P.cfg2.y), i32(P.cfg2.z));
    let fpix = min(hp * 2 + off, vec2i(P.full_size.xy) - vec2i(1));
    let z0 = textureLoad(vz_all, hp, 0).r;
    if (z0 > FAR_Z * 0.5) {
        textureStore(ao_raw_out, hp, vec4f(0.5, 0.5, 0.5, 1.0));
        return;
    }
    let uv0 = (vec2f(fpix) + 0.5) * P.full_size.zw;
    let pos = view_pos(uv0, z0 * 0.99999);
    let nw = textureLoad(normal_in, fpix, 0).xyz;
    let ne = (P.view * vec4f(nw, 0.0)).xyz;
    let nrm = normalize(vec3f(ne.x, ne.y, -ne.z));
    let vv = normalize(-pos);

    let radius = P.cfg0.x;
    let fmul = P.cfg0.y;
    let fadd = P.cfg0.z;
    let thin = P.cfg1.x;
    let mip_bias = P.cfg1.y;
    // World radius -> half-resolution pixels at this depth.
    let r_px = min(radius * P.half_size.x / (2.0 * z0 * P.proj.x), 96.0);
    if (r_px < 1.3) {
        textureStore(ao_raw_out, hp, vec4f(nrm * 0.5 + 0.5, 1.0));
        return;
    }
    let noise = gtao_noise(gid.xy, P.cfg2.x);
    let min_s = 1.3 / r_px;
    var vis_sum = 0.0;
    var bent = vec3f(0.0);
    let want_bent = (P.cfg2.w & 1u) != 0u;

    for (var slice = 0; slice < SLICES; slice++) {
        let phi = PI * (f32(slice) + noise.x) / f32(SLICES);
        let cs = cos(phi);
        let sn = sin(phi);
        let omega = vec2f(cs, -sn) * r_px;
        let dir_v = vec3f(cs, sn, 0.0);
        let ortho = dir_v - dot(dir_v, vv) * vv;
        let axis = normalize(cross(ortho, vv));
        let pn = nrm - axis * dot(nrm, axis);
        let pn_len = length(pn);
        let sign_n = sign(dot(ortho, pn));
        let cos_n = saturate(dot(pn, vv) / max(pn_len, 1e-5));
        let ang_n = sign_n * acos(cos_n);
        let low0 = cos(ang_n + HALF_PI);
        let low1 = cos(ang_n - HALF_PI);
        var hc0 = low0;
        var hc1 = low1;
        for (var st = 0; st < STEPS; st++) {
            let step_noise = fract(noise.y + f32(slice + st * SLICES) * 0.6180339887);
            var s = (f32(st) + step_noise) / f32(STEPS);
            s = s * s + min_s;                               // sample distribution power 2
            let so = s * omega;
            let mip = u32(clamp(log2(max(length(so), 1.0)) - mip_bias, 0.0, 3.0));
            let ro = vec2i(round(so));
            let sz = vec2i(textureDimensions(vz_all, i32(mip)));
            // +offset
            let ca = hp + ro;
            let za = textureLoad(vz_all, clamp(ca >> vec2u(mip), vec2i(0), sz - vec2i(1)), i32(mip)).r;
            let pa = view_pos(mip_texel_pos(ca, mip, off) * P.full_size.zw, za);
            var da = pa - pos;
            let la = length(da);
            let wa = saturate(length(vec3f(da.xy, da.z * (1.0 + thin))) * fmul + fadd);
            if (la > 1e-5 && za < FAR_Z * 0.5) {
                hc0 = max(hc0, mix(low0, dot(da / la, vv), wa));
            }
            // -offset
            let cb = hp - ro;
            let zb = textureLoad(vz_all, clamp(cb >> vec2u(mip), vec2i(0), sz - vec2i(1)), i32(mip)).r;
            let pb = view_pos(mip_texel_pos(cb, mip, off) * P.full_size.zw, zb);
            var db = pb - pos;
            let lb = length(db);
            let wb = saturate(length(vec3f(db.xy, db.z * (1.0 + thin))) * fmul + fadd);
            if (lb > 1e-5 && zb < FAR_Z * 0.5) {
                hc1 = max(hc1, mix(low1, dot(db / lb, vv), wb));
            }
        }
        let len2 = mix(pn_len, 1.0, 0.05);
        let h0 = -acos(clamp(hc1, -1.0, 1.0));
        let h1 = acos(clamp(hc0, -1.0, 1.0));
        let sin_n = sin(ang_n);
        let iarc0 = (cos_n + 2.0 * h0 * sin_n - cos(2.0 * h0 - ang_n)) * 0.25;
        let iarc1 = (cos_n + 2.0 * h1 * sin_n - cos(2.0 * h1 - ang_n)) * 0.25;
        vis_sum += len2 * (iarc0 + iarc1);
        if (want_bent) {
            let t0 = (6.0 * sin(h0 - ang_n) - sin(3.0 * h0 - ang_n) + 6.0 * sin(h1 - ang_n) - sin(3.0 * h1 - ang_n)
                    + 16.0 * sin_n - 3.0 * (sin(h0 + ang_n) + sin(h1 + ang_n))) / 12.0;
            let t1 = (-cos(3.0 * h0 - ang_n) - cos(3.0 * h1 - ang_n) + 8.0 * cos(ang_n)
                    - 3.0 * (cos(h0 + ang_n) + cos(h1 + ang_n))) / 12.0;
            let local = vec3f(dir_v.x * t0, dir_v.y * t0, -t1);
            bent += rot_from_to(vec3f(0.0, 0.0, -1.0), vv, local) * len2;
        }
    }
    vis_sum += 0.5 * saturate((10.0 - r_px) / 100.0);       // fade AO out where the screen radius is tiny
    var vis = pow(saturate(vis_sum / f32(SLICES)), P.cfg0.w);
    vis = max(vis, 0.03);
    // Strength: lerp toward 1 (artistic control, 1 = physical).
    vis = mix(1.0, vis, P.cfg1.z);
    var bn = nrm;
    if (want_bent && dot(bent, bent) > 1e-8) {
        bn = normalize(bent);
        // Never let the bent normal leave the geometric hemisphere.
        if (dot(bn, nrm) < 0.05) {
            bn = normalize(bn + nrm * (0.05 - dot(bn, nrm)));
        }
    }
    textureStore(ao_raw_out, hp, vec4f(bn * 0.5 + 0.5, vis));
}

// ------------------------------------------------------------------------------------------------ upsample

@group(0) @binding(1) var depth_full: texture_depth_2d;
@group(0) @binding(2) var normal_full: texture_2d<f32>;
@group(0) @binding(3) var vz0_in: texture_2d<f32>;
@group(0) @binding(4) var ao_raw_in: texture_2d<f32>;
@group(0) @binding(5) var ao_out: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8, 1)
fn gtao_upsample(@builtin(global_invocation_id) gid: vec3u) {
    let fsz = vec2i(P.full_size.xy);
    if (gid.x >= u32(fsz.x) || gid.y >= u32(fsz.y)) {
        return;
    }
    let fp = vec2i(gid.xy);
    let d = textureLoad(depth_full, fp, 0);
    if (d <= 1e-7 || d >= VIEWMODEL_DEPTH) {
        // Sky and the first-person weapon neither receive nor cast screen-space AO (zero bent normal = "no data").
        textureStore(ao_out, fp, vec4f(0.5, 0.5, 0.5, 1.0));
        return;
    }
    let z = P.proj.z / d;
    let uv = (vec2f(fp) + 0.5) * P.full_size.zw;
    let pos = view_pos(uv, z);
    let nw = textureLoad(normal_full, fp, 0).xyz;
    let ne = (P.view * vec4f(nw, 0.0)).xyz;
    let nrm = normalize(vec3f(ne.x, ne.y, -ne.z));
    let off = vec2i(i32(P.cfg2.y), i32(P.cfg2.z));
    let hs = vec2i(P.half_size.xy);
    let rel = fp - off;
    let base = rel >> vec2u(1u);
    let sub = rel - base * 2;                      // 0 or 1: where the pixel sits between half-res texels
    let start = base - vec2i(1) + sub;             // 3x3 window; nearest texels on both sides for either phase

    // Plane-distance weighting without per-tap divides of vectors: the ray through a texel is ((ndc * tan) , 1),
    // so n . ray is two FMAs on top of n.z, and the tap's expected view depth on the centre pixel's tangent plane is
    // dot(n, pos) / (n . ray).
    let np = dot(nrm, pos);
    let tx = P.proj.x;
    let ty = P.proj.y;
    var wsum = 0.0;
    var vis = 0.0;
    var bent = vec3f(0.0);
    var best_d2 = 1e9;
    var best_vis = 1.0;
    var best_bent = nrm;
    for (var j = 0; j < 3; j++) {
        for (var i = 0; i < 3; i++) {
            let h = start + vec2i(i, j);
            let hc = clamp(h, vec2i(0), hs - vec2i(1));
            let zl = textureLoad(vz0_in, hc, 0).r;
            if (zl > FAR_Z * 0.5) {
                continue;
            }
            let dp = vec2f(h * 2 + off - fp);               // texel centre minus pixel centre, in full-res pixels
            let d2 = dot(dp, dp);
            let lp = vec2f(h * 2 + off) + 0.5;
            let ndc = vec2f(lp.x * P.full_size.z * 2.0 - 1.0, 1.0 - lp.y * P.full_size.w * 2.0) - P.jitter.xy;
            let den = nrm.z + nrm.x * tx * ndc.x + nrm.y * ty * ndc.y;
            var zp = z;
            if (abs(den) > 0.02) {
                zp = clamp(np / den, z * 0.5, z * 2.0);
            }
            let dz = (zl - zp) / z;
            let w = exp2(-(d2 * 0.22 + dz * dz * 3000.0) * 1.4426950);
            let t = textureLoad(ao_raw_in, hc, 0);
            if (d2 < best_d2) {
                best_d2 = d2;
                best_vis = t.a;
                best_bent = t.rgb * 2.0 - 1.0;
            }
            wsum += w;
            vis += w * t.a;
            bent += w * (t.rgb * 2.0 - 1.0);
        }
    }
    var ao = best_vis;
    var bn = best_bent;
    if (wsum > 1e-3) {
        ao = vis / wsum;
        bn = bent / wsum;
    }
    // 8-bit output: dither the stored AO by half an LSB so smooth gradients do not band.
    let hsh = hash_u32_g(vec3u(gid.xy, P.cfg2.x));
    ao = saturate(ao + (f32(hsh & 0xffffu) / 65536.0 - 0.5) / 255.0);
    let bl = length(bn);
    if (bl > 1e-4) {
        bn = bn / bl;
    } else {
        bn = nrm;
    }
    let bw = (P.inv_view * vec4f(bn.x, bn.y, -bn.z, 0.0)).xyz;
    textureStore(ao_out, fp, vec4f(normalize(bw) * 0.5 + 0.5, ao));
}
