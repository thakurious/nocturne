// post.wgsl: the display pass. Scene (TAA output or raw HDR) -> sharpen (RCAS-style) -> bloom mix -> vignette -> display transform
// (AgX default / Khronos PBR Neutral / Hill ACES) -> restrained grade -> grain -> sRGB-aware dither -> target.
// OWNER: AO/temporal/post engineer. Also the gbuffer debug views (depth / velocity / AO). Groups 0 + 1 (shared) + 3 (pass-private).
//
// The input is ALREADY pre-exposed by every HDR-writing pass (docs/WAVE2.md section 4): nothing here applies exposure.
// OUTPUT_SRGB_ENCODE is defined when the target is NOT an *Srgb format; then this shader applies the sRGB OETF itself.
#include "common.wgsl"
#include "lighting_bindings.wgsl"

@group(3) @binding(0) var hdr_tex: texture_2d<f32>;
@group(3) @binding(1) var hdr_samp: sampler;
@group(3) @binding(2) var depth_tex: texture_depth_2d;
@group(3) @binding(3) var normal_tex: texture_2d<f32>;
@group(3) @binding(4) var vel_tex: texture_2d<f32>;
@group(3) @binding(5) var bloom_tex: texture_2d<f32>;
@group(3) @binding(7) var color_lut: texture_3d<f32>;

struct PostParams {
    grade: vec4f,        // x contrast, y saturation, z vignette, w grain
    bloomp: vec4f,       // x mix strength (0 = off), y 1 / sum of the decay series (energy normalisation), z/w unused
    misc: vec4f,         // x sharpness 0..1, y tonemapper (0 AgX, 1 Neutral, 2 ACES), z LUT strength, w halation
    tone_shadow: vec4f,  // rgb additive shadow split-tone offset (display-encoded), w unused
    tone_highlight: vec4f, // rgb additive highlight split-tone offset (display-encoded), w unused
}
@group(3) @binding(6) var<uniform> PP: PostParams;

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

// ---------------------------------------------------------------------------------------------- display transforms

// AgX (Rec.2020 inset, log2 encode over [-12.47, 4.03] stops, sigmoid, outset). Matrices as published for the three.js port; the
// sRGB <-> Rec.2020 pair was derived from the primaries and D65 and checked to invert each other.
const SRGB_TO_REC2020 = mat3x3f(vec3f(0.6274038959, 0.0690972894, 0.0163914389), vec3f(0.3292830384, 0.9195403951, 0.0880133079), vec3f(0.0433130657, 0.0113623156, 0.8955952532));
const REC2020_TO_SRGB = mat3x3f(vec3f(1.6604910021, -0.1245504745, -0.0181507634), vec3f(-0.5876411388, 1.1328998971, -0.1005788980), vec3f(-0.0728498633, -0.0083494226, 1.1187296614));
const AGX_INSET = mat3x3f(vec3f(0.856627153315983, 0.137318972929847, 0.11189821299995), vec3f(0.0951212405381588, 0.761241990602591, 0.0767994186031903), vec3f(0.0482516061458583, 0.101439036467562, 0.811302368396859));
const AGX_OUTSET = mat3x3f(vec3f(1.1271005818144368, -0.1413297634984383, -0.14132976349843826), vec3f(-0.11060664309660323, 1.157823702216272, -0.11060664309660294), vec3f(-0.016493938717834573, -0.016493938717834257, 1.2519364065950405));
const AGX_MIN_EV: f32 = -12.47393;
const AGX_MAX_EV: f32 = 4.026069;

fn agx_sigmoid(x: vec3f) -> vec3f {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232;
}

fn tonemap_agx(c: vec3f) -> vec3f {
    var v = SRGB_TO_REC2020 * c;
    v = AGX_INSET * v;
    v = max(v, vec3f(1e-10));
    v = clamp((log2(v) - AGX_MIN_EV) / (AGX_MAX_EV - AGX_MIN_EV), vec3f(0.0), vec3f(1.0));
    v = agx_sigmoid(v);
    v = AGX_OUTSET * v;
    v = pow(max(v, vec3f(0.0)), vec3f(2.2));
    return clamp(REC2020_TO_SRGB * v, vec3f(0.0), vec3f(1.0));
}

// Khronos PBR Neutral: base colours preserved up to ~0.8, smooth hue-preserving compression above.
fn tonemap_neutral(c_in: vec3f) -> vec3f {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.15;
    let x = min(c_in.r, min(c_in.g, c_in.b));
    var offset = 0.04;
    if (x < 0.08) {
        offset = x - 6.25 * x * x;
    }
    var c = c_in - vec3f(offset);
    let peak = max(c.r, max(c.g, c.b));
    if (peak < start_compression) {
        return c;
    }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    c = c * (new_peak / peak);
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(c, vec3f(new_peak), g);
}

const ACES_IN = mat3x3f(vec3f(0.59719, 0.07600, 0.02840), vec3f(0.35458, 0.90834, 0.13383), vec3f(0.04823, 0.01566, 0.83777));
const ACES_OUT = mat3x3f(vec3f(1.60475, -0.10208, -0.00327), vec3f(-0.53108, 1.10813, -0.07276), vec3f(-0.07367, -0.00605, 1.07602));
fn tonemap_aces(c: vec3f) -> vec3f {
    let v = ACES_IN * (c / 0.6);
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.4329510) + 0.238081;
    return clamp(ACES_OUT * (a / b), vec3f(0.0), vec3f(1.0));
}

fn display_transform(c: vec3f) -> vec3f {
    let id = u32(PP.misc.y + 0.5);
    if (id == 1u) {
        return clamp(tonemap_neutral(c), vec3f(0.0), vec3f(1.0));
    }
    if (id == 2u) {
        return tonemap_aces(c);
    }
    return tonemap_agx(c);
}

// ---------------------------------------------------------------------------------------------- sharpen

fn comp(c: vec3f) -> vec3f {
    let x = clamp(select(c, vec3f(0.0), c != c), vec3f(0.0), vec3f(60000.0));
    return x / (1.0 + luma(x));
}
fn decomp(t: vec3f) -> vec3f {
    let l = clamp(luma(t), 0.0, 0.9999);
    return max(t, vec3f(0.0)) / (1.0 - l);
}

fn load_scene(p: vec2i) -> vec3f {
    let sz = vec2i(textureDimensions(hdr_tex));
    return textureLoad(hdr_tex, clamp(p, vec2i(0), sz - vec2i(1)), 0).rgb;
}

// Contrast-adaptive sharpening on the five-tap cross (in the luma-compressed space): the neighbours' negative lobe is limited per
// channel by how much headroom the local range leaves, and damped on noisy pixels so it never amplifies grain or aliasing.
fn rcas(p: vec2i, sharp: f32) -> vec3f {
    let c0 = load_scene(p);
    if (sharp <= 0.001) {
        return c0;
    }
    let c = comp(c0);
    let n = comp(load_scene(p + vec2i(0, -1)));
    let s = comp(load_scene(p + vec2i(0, 1)));
    let w = comp(load_scene(p + vec2i(-1, 0)));
    let e = comp(load_scene(p + vec2i(1, 0)));
    let mn = min(min(n, s), min(w, e));
    let mx = max(max(n, s), max(w, e));
    let hit_min = max(-min(mn, c) / (4.0 * max(mx, vec3f(1e-4))), vec3f(-1.0));
    let hit_max = (vec3f(1.0) - max(mx, c)) / (4.0 * mn - vec3f(4.0));
    let lobe = max(hit_min, hit_max);
    var amt = clamp(max(lobe.r, max(lobe.g, lobe.b)), -0.1875, 0.0) * sharp;
    // noise damping from the luminance residual of the ring
    let lr = array<f32, 4>(luma(n), luma(s), luma(w), luma(e));
    let lc = luma(c);
    let lmean = (lr[0] + lr[1] + lr[2] + lr[3]) * 0.25;
    let lmax = max(max(lr[0], lr[1]), max(max(lr[2], lr[3]), lc));
    let lmin = min(min(lr[0], lr[1]), min(min(lr[2], lr[3]), lc));
    let damp = 1.0 - 0.5 * saturate(abs(lmean - lc) / max(lmax - lmin, 1e-4));
    amt = amt * damp;
    let r = (c + (n + s + w + e) * amt) / (1.0 + 4.0 * amt);
    return decomp(r);
}

// ---------------------------------------------------------------------------------------------- output

fn encode_output(lin: vec3f) -> vec3f {
#ifdef OUTPUT_SRGB_ENCODE
    return linear_to_srgb(lin);
#else
    return clamp(lin, vec3f(0.0), vec3f(1.0));
#endif
}

// Triangular-PDF noise in [-1, 1) LSB, hashed per pixel and frame.
fn tpdf(frag: vec2f) -> f32 {
    let p = vec2u(frag);
    let h1 = hash_u32(p.x + hash_u32(p.y + hash_u32(G.params.x)));
    let h2 = hash_u32(h1 + 0x9e3779b9u);
    return (f32(h1 & 0xffffu) + f32(h2 & 0xffffu)) / 65536.0 - 1.0;
}
fn white(frag: vec2f) -> f32 {
    let p = vec2u(frag);
    let h = hash_u32(p.x * 73856093u ^ p.y * 19349663u ^ hash_u32(G.params.x + 0x51ed270bu));
    return f32(h & 0xffffu) / 32768.0 - 1.0;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let dbg = G.params.y;
    let rpix = vec2i(in.uv * G.render_size.xy);
    let rpix_c = clamp(rpix, vec2i(0), vec2i(G.render_size.xy) - vec2i(1));
    if (dbg == DEBUG_DEPTH) {
        let d = textureLoad(depth_tex, rpix_c, 0);
        let z = select(1000.0, linearize_depth(d), d > 0.0);
        let v = 1.0 - clamp(log2(z + 1.0) / 8.0, 0.0, 1.0);
        return vec4f(encode_output(vec3f(v * v)), 1.0);
    }
    if (dbg == DEBUG_VELOCITY) {
        let vel = textureLoad(vel_tex, rpix_c, 0).xy;
        let px = vel * G.render_size.xy; // pixels of motion
        let c = vec3f(0.5 + px * 0.1, 0.5 - 0.5 * min(length(px) * 0.1, 1.0)) ;
        return vec4f(encode_output(vec3f(c.xy, c.z)), 1.0);
    }
    if (dbg == DEBUG_AO) {
        // Shown as the raw 0..1 value (AO 0.5 = mid grey in the PNG), not run through the sRGB curve, so strength is judgeable.
        let ao = textureSampleLevel(ao_tex, lin_samp, in.uv, 0.0).a;
        return vec4f(encode_output(vec3f(pow(ao, 2.2))), 1.0);
    }
    var hdr = textureSampleLevel(hdr_tex, hdr_samp, in.uv, 0.0).rgb;
    if (dbg != DEBUG_LIT) {
        // Other debug views are already display-referred colours written by the forward pass.
        return vec4f(encode_output(hdr), 1.0);
    }
    let sz = vec2f(textureDimensions(hdr_tex));
    let ipx = vec2i(in.uv * sz);
    var col = max(rcas(ipx, PP.misc.x), vec3f(0.0));
    // Bloom: an energy-preserving mix of the (decay-normalised) pyramid into the scene, before the display transform.
    var bloom_sample = vec3f(0.0);
    if (PP.bloomp.x > 0.0) {
        let b = max(textureSampleLevel(bloom_tex, hdr_samp, in.uv, 0.0).rgb * PP.bloomp.y, vec3f(0.0));
        bloom_sample = b;
        col = mix(col, b, PP.bloomp.x);
    }
    // Vignette in linear light, in stops.
    let r = (in.uv - 0.5) * 2.0;
    let r2 = dot(r, r) * 0.5;
    col = col * exp2(-PP.grade.z * 1.2 * smoothstep(0.3, 1.0, r2));

    var e = linear_to_srgb(display_transform(col));
    // Grade in display-referred space: contrast about mid grey, saturation.
    e = clamp((e - vec3f(0.5)) * PP.grade.x + vec3f(0.5), vec3f(0.0), vec3f(1.0));
    let l = luma(e);
    e = clamp(vec3f(l) + (e - vec3f(l)) * PP.grade.y, vec3f(0.0), vec3f(1.0));
    // 3D colour-grading LUT: trilinear hardware sample in display-referred sRGB-encoded space. Mapping texel
    // centres i/15 to (i + 0.5)/16 keeps an identity lattice bit-exact (no edge half-texel shift).
    let lut_strength = clamp(PP.misc.z, 0.0, 1.0);
    if (lut_strength > 0.0) {
        let uvw = clamp(e, vec3f(0.0), vec3f(1.0)) * (15.0 / 16.0) + vec3f(0.5 / 16.0);
        let graded = textureSampleLevel(color_lut, hdr_samp, uvw, 0.0).rgb;
        e = clamp(mix(e, graded, lut_strength), vec3f(0.0), vec3f(1.0));
    }
    // Split tone (display-referred additive offsets, gated to zero by default): shadow and highlight RGB tints.
    let lt = clamp(luma(e), 0.0, 1.0);
    let shadow_w = 1.0 - smoothstep(0.0, 0.55, lt);
    let high_w = smoothstep(0.45, 1.0, lt);
    e = clamp(e + PP.tone_shadow.rgb * shadow_w + PP.tone_highlight.rgb * high_w, vec3f(0.0), vec3f(1.0));
    // Warm red-orange highlight halation sampled from the bloom pyramid (off when halation == 0).
    if (PP.misc.w > 0.0 && PP.bloomp.x > 0.0) {
        let halo_e = linear_to_srgb(display_transform(bloom_sample * 1.35));
        let halo_l = luma(halo_e);
        e = clamp(e + vec3f(1.0, 0.42, 0.18) * halo_l * PP.misc.w, vec3f(0.0), vec3f(1.0));
    }
    // Film grain (monochrome, strongest in the mid-tones, animated), then 8-bit dither, both on the encoded value.
    let shape = 0.35 + 0.65 * 4.0 * l * (1.0 - l);
    e = e + vec3f(white(in.pos.xy) * PP.grade.w * shape);
    e = e + vec3f(tpdf(in.pos.xy) / 255.0);
#ifdef OUTPUT_SRGB_ENCODE
    return vec4f(clamp(e, vec3f(0.0), vec3f(1.0)), 1.0);
#else
    // sRGB-format target: the hardware applies the OETF, so hand it linear (the round trip is exact within float precision).
    return vec4f(srgb_to_linear(clamp(e, vec3f(0.0), vec3f(1.0))), 1.0);
#endif
}
