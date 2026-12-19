// material_textures.wgsl: group 2 (shared material texture arrays) + material evaluation:
// planar / triplanar / terrain blend, parallax (offset + steep POM), and the distance-faded detail layer.
// OWNER: render foundation. Requires common.wgsl.
//
// All sampling uses textureSampleGrad with derivatives computed by the caller in uniform control flow, so
// per-material branching (triplanar / terrain / skipped layers / parallax loops) is legal WGSL.
// ORM.a is a HEIGHT map (0.5 = mean surface). Detail layer = array layer `Material.ids.w` (normal.xy + orm.g roughness offset, 0.5 neutral).

@group(2) @binding(0) var tex_albedo: texture_2d_array<f32>; // Rgba8UnormSrgb
@group(2) @binding(1) var tex_normal: texture_2d_array<f32>; // BC5 or Rgba8Unorm: tangent space, +Y up, only x and y are stored
@group(2) @binding(2) var tex_orm: texture_2d_array<f32>;    // Rgba8Unorm: r AO, g roughness, b metallic, a height
@group(2) @binding(3) var mat_samp: sampler;                 // trilinear, anisotropic (settings), repeat
@group(2) @binding(5) var tex_grunge: texture_2d<f32>;       // RGBA8 tileable noise for the world overlays (resources.rs make_grunge)
// Hero arrays (imported assets with their own unique textures of up to 2048 px; resources.rs ImportedMaterialDesc). Material.params.w = 1
// selects them and Material.ids.x is then the layer in THESE arrays. Same formats as the arrays above; UV-mapped only, no parallax, no detail layer.
@group(2) @binding(6) var tex_hero_albedo: texture_2d_array<f32>;
@group(2) @binding(7) var tex_hero_normal: texture_2d_array<f32>;
@group(2) @binding(8) var tex_hero_orm: texture_2d_array<f32>;
// Toroidal ground-track map (R = depression depth m, G = displaced rim height m; 512x512 covering 64x64 m).
@group(2) @binding(9) var tex_tracks: texture_2d<f32>;

#include "lib/hash_noise.wgsl"

// Material quality knobs (RenderSettings::material). a = (detail 0|1, hex tiling, macro variation, dust), b = (skirt, ablate bits, 0, 0),
// c = (floor height y, compound radius m, skirt height m, 0), d = (foliage transmission scale, weathering 0..1, 0, 0).
struct MatKnobs { a: vec4f, b: vec4f, c: vec4f, d: vec4f }
@group(2) @binding(4) var<uniform> MK: MatKnobs;

const POM_MIN_STEPS: f32 = 4.0;
const POM_MAX_STEPS: f32 = 12.0;
const POM_TEXELS_PER_STEP: f32 = 3.0;
const PARALLAX_FADE_NEAR: f32 = 12.0;
const PARALLAX_FADE_FAR: f32 = 28.0;
const DETAIL_FADE_NEAR: f32 = 6.0;
const DETAIL_FADE_FAR: f32 = 28.0;

struct MatOut {
    albedo: vec3f,
    normal: vec3f,   // world-space shading normal
    roughness: f32,
    metallic: f32,
    ao: f32,
    clearcoat: f32,
    clearcoat_roughness: f32,
    subsurface: f32,
    subsurface_color: vec3f,
    sheen: f32,
    sheen_roughness: f32,
    sheen_color: vec3f,
}

struct Layer {
    albedo: vec3f,
    normal: vec3f,
    orm: vec4f,
}

fn tri_weights(n: vec3f) -> vec3f {
    let w = pow(abs(n), vec3f(4.0));
    return w / (w.x + w.y + w.z);
}

// Normal maps are BC5 (x, y only) or RGBA8; either way z is rebuilt from x, y.
fn unpack_normal(t: vec2f) -> vec3f {
    let xy = t * 2.0 - 1.0;
    return vec3f(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}

// Height at an explicit mip level (the whole parallax march uses ONE level computed up front from the base uv
// derivatives, so every tap is a plain `textureSampleLevel`: no gradient fetch, cheaper than `textureSampleGrad`).
fn height_at(li: u32, uv: vec2f, lod: f32) -> f32 {
    return textureSampleLevel(tex_orm, mat_samp, uv, li, lod).a;
}

// Mip level of a uv footprint (geometric mean of the two axes, so grazing views are not over-blurred) + bias.
fn footprint_lod(dx: vec2f, dy: vec2f, bias: f32) -> f32 {
    let size = f32(textureDimensions(tex_orm).x);
    let lx = max(dot(dx, dx) * size * size, 1e-8);
    let ly = max(dot(dy, dy) * size * size, 1e-8);
    return max(0.25 * (log2(lx) + log2(ly)) + bias, 0.0);
}

// Parallax. `v` = tangent-space unit vector towards the eye (z toward the viewer), `scale` in uv units.
// quality 1: single offset-limited shift; quality 2: steep parallax occlusion mapping with refinement.
// Height 0.5 stays fixed in place so tiling/UV layout does not shift when parallax is toggled.
// Cost control: the march length in texels decides the step count (4..12), the displacement fades with distance
// (`fade`, also scales `dir` so far pixels need fewer steps), height taps use one explicit mip level, and the final
// hit is refined by one bisection step plus a secant interpolation instead of more linear steps.
fn parallax_uv(li: u32, uv: vec2f, dx: vec2f, dy: vec2f, v: vec3f, scale: f32, quality: u32, fade: f32) -> vec2f {
    if (quality == 0u || scale <= 0.0 || fade <= 0.0) { return uv; }
    let dir = v.xy / max(v.z, 0.2) * scale * fade;
    let lod = footprint_lod(dx, dy, 0.5);
    if (quality == 1u) {
        return uv + dir * (height_at(li, uv, lod) - 0.5);
    }
    let size = f32(textureDimensions(tex_orm).x);
    let texels = length(dir) * size;
    let steps_f = clamp(ceil(texels / POM_TEXELS_PER_STEP), POM_MIN_STEPS, POM_MAX_STEPS);
    let steps = u32(steps_f);
    let inv = 1.0 / steps_f;
    let step_uv = dir * inv;
    var cur = uv + dir * 0.5;      // entry point at the top of the height volume
    var depth = 0.0;
    var h = height_at(li, cur, lod);
    var prev_cur = cur;
    var prev_depth = 0.0;
    var prev_gap = (1.0 - h) - depth;
    var hit = false;
    for (var i = 0u; i < steps; i = i + 1u) {
        if (depth >= 1.0 - h) { hit = true; break; }
        prev_cur = cur;
        prev_depth = depth;
        prev_gap = (1.0 - h) - depth;
        cur = cur - step_uv;
        depth = depth + inv;
        h = height_at(li, cur, lod);
    }
    if (!hit && depth < 1.0 - h) { return cur; }   // never went below the surface: keep the exit point
    // Refinement: one bisection step inside the last interval, then a secant between the bracketing samples.
    var lo_cur = prev_cur; var lo_gap = prev_gap;
    var hi_cur = cur;      var hi_gap = (1.0 - h) - depth;
    let mid_cur = 0.5 * (lo_cur + hi_cur);
    let mid_depth = 0.5 * (prev_depth + depth);
    let mid_gap = (1.0 - height_at(li, mid_cur, lod)) - mid_depth;
    if (mid_gap > 0.0) { lo_cur = mid_cur; lo_gap = mid_gap; } else { hi_cur = mid_cur; hi_gap = mid_gap; }
    let t = clamp(lo_gap / max(lo_gap - hi_gap, 1e-4), 0.0, 1.0);
    return mix(lo_cur, hi_cur, t);
}

// Triplanar sample of one layer at world position p. Planes with negligible weight are skipped.
fn sample_layer_tri(mid: u32, p: vec3f, n: vec3f, ddx: vec3f, ddy: vec3f, want_color: bool, vdir: vec3f, pfade: f32) -> Layer {
    let m = materials[mid];
    let li = m.ids.x;
    let sc = m.params.z;
    let hs = m.detail.z;
    let q = G.quality.x;
    let w = tri_weights(n);
    let s = select(vec3f(-1.0), vec3f(1.0), n >= vec3f(0.0));
    var out: Layer;
    out.albedo = vec3f(0.0);
    out.orm = vec4f(0.0);
    var tx = vec3f(0.0); var ty = vec3f(0.0); var tz = vec3f(0.0);
    var wsum = 0.0;
    if (w.x > 0.03) {
        var uv = p.zy * sc; let dx = ddx.zy * sc; let dy = ddy.zy * sc;
        uv = parallax_uv(li, uv, dx, dy, vec3f(vdir.z, vdir.y, abs(vdir.x)), hs, q, pfade);
        out.orm += textureSampleGrad(tex_orm, mat_samp, uv, li, dx, dy) * w.x;
        if (want_color) {
            out.albedo += textureSampleGrad(tex_albedo, mat_samp, uv, li, dx, dy).rgb * w.x;
            tx = unpack_normal(textureSampleGrad(tex_normal, mat_samp, uv, li, dx, dy).xy);
        }
        wsum += w.x;
    }
    if (w.y > 0.03) {
        var uv = p.xz * sc; let dx = ddx.xz * sc; let dy = ddy.xz * sc;
        uv = parallax_uv(li, uv, dx, dy, vec3f(vdir.x, vdir.z, abs(vdir.y)), hs, q, pfade);
        out.orm += textureSampleGrad(tex_orm, mat_samp, uv, li, dx, dy) * w.y;
        if (want_color) {
            out.albedo += textureSampleGrad(tex_albedo, mat_samp, uv, li, dx, dy).rgb * w.y;
            ty = unpack_normal(textureSampleGrad(tex_normal, mat_samp, uv, li, dx, dy).xy);
        }
        wsum += w.y;
    }
    if (w.z > 0.03) {
        var uv = p.xy * sc; let dx = ddx.xy * sc; let dy = ddy.xy * sc;
        uv = parallax_uv(li, uv, dx, dy, vec3f(vdir.x, vdir.y, abs(vdir.z)), hs, q, pfade);
        out.orm += textureSampleGrad(tex_orm, mat_samp, uv, li, dx, dy) * w.z;
        if (want_color) {
            out.albedo += textureSampleGrad(tex_albedo, mat_samp, uv, li, dx, dy).rgb * w.z;
            tz = unpack_normal(textureSampleGrad(tex_normal, mat_samp, uv, li, dx, dy).xy);
        }
        wsum += w.z;
    }
    let inv = 1.0 / max(wsum, 1e-4);
    out.orm = out.orm * inv;
    out.albedo = out.albedo * inv;
    // Whiteout blend of the three tangent-space normals into world space (Golus).
    var wn = n;
    if (want_color) {
        tx.x *= s.x; ty.x *= s.y; tz.x *= -s.z;
        let nx = vec3f(tx.xy + n.zy, abs(tx.z) * n.x);
        let ny = vec3f(ty.xy + n.xz, abs(ty.z) * n.y);
        let nz = vec3f(tz.xy + n.xy, abs(tz.z) * n.z);
        let ww = select(vec3f(0.0), w, w > vec3f(0.03));
        wn = normalize(nx.zyx * ww.x + ny.xzy * ww.y + nz.xyz * ww.z + n * 1e-4);
    }
    out.normal = wn;
    return out;
}

fn sample_layer_planar(mid: u32, uv_in: vec2f, duvdx: vec2f, duvdy: vec2f, n: vec3f, t: vec4f, vdir: vec3f, pfade: f32) -> Layer {
    let m = materials[mid];
    let li = m.ids.x;
    let sc = m.params.z;
    var uv = uv_in * sc; let dx = duvdx * sc; let dy = duvdy * sc;
    let b = cross(n, t.xyz) * t.w;
    if (G.quality.x > 0u && m.detail.z > 0.0) {
        uv = parallax_uv(li, uv, dx, dy, vec3f(dot(vdir, t.xyz), dot(vdir, b), dot(vdir, n)), m.detail.z, G.quality.x, pfade);
    }
    var out: Layer;
    out.albedo = textureSampleGrad(tex_albedo, mat_samp, uv, li, dx, dy).rgb;
    out.orm = textureSampleGrad(tex_orm, mat_samp, uv, li, dx, dy);
    let tn = unpack_normal(textureSampleGrad(tex_normal, mat_samp, uv, li, dx, dy).xy);
    out.normal = normalize(t.xyz * tn.x + b * tn.y + n * tn.z);
    return out;
}

// Hero (imported, uniquely unwrapped) material: plain UV sampling with the caller's derivatives, tangent-space normal.
fn sample_layer_hero(mid: u32, uv: vec2f, duvdx: vec2f, duvdy: vec2f, n: vec3f, t: vec4f) -> Layer {
    let m = materials[mid];
    let li = m.ids.x;
    let b = cross(n, t.xyz) * t.w;
    var out: Layer;
    out.albedo = textureSampleGrad(tex_hero_albedo, mat_samp, uv, li, duvdx, duvdy).rgb;
    out.orm = textureSampleGrad(tex_hero_orm, mat_samp, uv, li, duvdx, duvdy);
    let tn = unpack_normal(textureSampleGrad(tex_hero_normal, mat_samp, uv, li, duvdx, duvdy).xy);
    out.normal = normalize(t.xyz * tn.x + b * tn.y + n * tn.z);
    return out;
}

// Second, high-frequency tiling normal + roughness layer, faded with distance. Keeps surfaces from reading flat up close.
fn apply_detail(m: Material, o_in: MatOut, p: vec3f, ng: vec3f, t: vec4f, uv: vec2f, duvdx: vec2f, duvdy: vec2f,
                ddx_p: vec3f, ddy_p: vec3f, use_tri: bool, dist: f32) -> MatOut {
    var o = o_in;
    if (MK.a.x < 0.5) { return o; }
    let fade = (1.0 - smoothstep(DETAIL_FADE_NEAR, DETAIL_FADE_FAR, dist)) * m.detail.y;
    if (fade <= 0.001 || m.detail.x <= 0.0) { return o; }
    let li = m.ids.w;
    let sc = m.detail.x;
    var off = vec3f(0.0);
    var rough = 0.0;
    if (use_tri) {
        let w = tri_weights(ng);
        let sx = textureSampleGrad(tex_normal, mat_samp, p.zy * sc, li, ddx_p.zy * sc, ddy_p.zy * sc).xy * 2.0 - 1.0;
        let sy = textureSampleGrad(tex_normal, mat_samp, p.xz * sc, li, ddx_p.xz * sc, ddy_p.xz * sc).xy * 2.0 - 1.0;
        let sz = textureSampleGrad(tex_normal, mat_samp, p.xy * sc, li, ddx_p.xy * sc, ddy_p.xy * sc).xy * 2.0 - 1.0;
        off = vec3f(0.0, sx.y, sx.x) * w.x + vec3f(sy.x, 0.0, sy.y) * w.y + vec3f(sz.x, sz.y, 0.0) * w.z;
        let rx = textureSampleGrad(tex_orm, mat_samp, p.zy * sc, li, ddx_p.zy * sc, ddy_p.zy * sc).g;
        let ry = textureSampleGrad(tex_orm, mat_samp, p.xz * sc, li, ddx_p.xz * sc, ddy_p.xz * sc).g;
        let rz = textureSampleGrad(tex_orm, mat_samp, p.xy * sc, li, ddx_p.xy * sc, ddy_p.xy * sc).g;
        rough = rx * w.x + ry * w.y + rz * w.z;
    } else {
        let d = textureSampleGrad(tex_normal, mat_samp, uv * sc, li, duvdx * sc, duvdy * sc).xy * 2.0 - 1.0;
        let b = cross(ng, t.xyz) * t.w;
        off = t.xyz * d.x + b * d.y;
        rough = textureSampleGrad(tex_orm, mat_samp, uv * sc, li, duvdx * sc, duvdy * sc).g;
    }
    o.normal = normalize(o.normal + off * fade);
    o.roughness = clamp(o.roughness + (rough - 0.5) * 2.0 * fade * 0.5, 0.0, 1.0);
    return o;
}

// Derive scale factor for material texture derivatives. Under temporal upscaling (render_scale < 1) the render
// resolution footprint is smaller than the output, so applying a clean negative mip bias of log2(scale) - 0.25
// (i.e. scaling the UV derivatives by scale * 2^-0.25) keeps photogrammetry cracks, pavers and brick mortar
// razor sharp at grazing angles instead of blurring into smooth mud.
fn taa_derivative_scale() -> f32 {
    let rs = clamp(G.render_size.x / max(G.output_size.x, 1.0), 0.25, 1.0);
    return select(1.0, 0.84089641525 * rs, rs < 0.999);
}

// Evaluate a material at a fragment (texture sampling + parallax + detail), see `eval_material` for the overlays.
//   n: interpolated geometric world normal (unit)   t: world tangent (xyz unit, w = bitangent sign)
//   vcol: vertex colour. Standard: rgb = albedo tint. Terrain: rgb = layer weights. Alpha multiplies AO (all kinds).
fn eval_material_core(mid: u32, p: vec3f, n: vec3f, t: vec4f, uv: vec2f, raw_ddx_p: vec3f, raw_ddy_p: vec3f,
                      raw_duvdx: vec2f, raw_duvdy: vec2f, vcol: vec4f, tint: vec3f) -> MatOut {
    let dscale = taa_derivative_scale();
    let ddx_p = raw_ddx_p * dscale;
    let ddy_p = raw_ddy_p * dscale;
    let duvdx = raw_duvdx * dscale;
    let duvdy = raw_duvdy * dscale;
    let m = materials[mid];
    let cc_raw = bitcast<f32>(m.terrain.w);
    let clearcoat = clamp(m.emissive.w, 0.0, 1.0);
    let clearcoat_roughness = select(0.08, clamp(cc_raw, 0.04, 1.0), cc_raw == cc_raw);
    let subsurface = clamp(m.organic.x, 0.0, 1.0);
    let sheen = clamp(m.organic.y, 0.0, 1.0);
    let sheen_roughness = select(0.5, clamp(m.organic.z, 0.08, 1.0), m.organic.z == m.organic.z);
    let subsurface_color = max(m.organic_subsurface_color.rgb, vec3f(0.0));
    let sheen_color = max(m.organic_sheen_color.rgb, vec3f(0.0));
    var o: MatOut;
    if ((u32(MK.b.y) & 8u) != 0u) {   // profiling floor: no texture fetches at all
        o.albedo = vec3f(0.3); o.normal = n; o.roughness = 0.6; o.metallic = 0.0; o.ao = 1.0;
        o.clearcoat = clearcoat; o.clearcoat_roughness = clearcoat_roughness;
        o.subsurface = subsurface; o.subsurface_color = subsurface_color;
        o.sheen = sheen; o.sheen_roughness = sheen_roughness; o.sheen_color = sheen_color;
        return o;
    }
    let to_eye = G.camera_pos.xyz - p;
    let dist = length(to_eye);
    let vdir = to_eye / max(dist, 1e-4);
    let pfade = 1.0 - smoothstep(PARALLAX_FADE_NEAR, PARALLAX_FADE_FAR, dist);
    if (m.ids.y == 1u) {
        // ---- Terrain: three triplanar layers blended by vertex colour weights, height-sharpened ----
        var w = max(vcol.rgb, vec3f(0.0));
        let ws = w.x + w.y + w.z;
        w = select(vec3f(1.0, 0.0, 0.0), w / ws, ws > 1e-4);
        var hb = vec3f(0.0);
        let ablate = u32(MK.b.y);
        for (var i = 0u; i < 3u; i = i + 1u) {
            if (w[i] > 0.01 && (ablate & 2u) == 0u) {
                // Blend heights come from the undisplaced surface (no parallax here: it runs once, in the colour pass below).
                let l = sample_layer_tri(m.terrain[i], p, n, ddx_p, ddy_p, false, vdir, 0.0);
                // Height-based blend: weight + height (ORM.a), so sand settles in rock crevices.
                hb[i] = w[i] + l.orm.a;
            } else {
                hb[i] = -1.0;
            }
        }
        let ma = max(hb.x, max(hb.y, hb.z)) - 0.25;
        var w2 = max(hb - vec3f(ma), vec3f(0.0));
        w2 = w2 / max(w2.x + w2.y + w2.z, 1e-4);
        if ((ablate & 2u) != 0u) { w2 = vec3f(1.0, 0.0, 0.0); }
        var albedo = vec3f(0.0);
        var nrm = vec3f(0.0);
        var o_orm = vec4f(0.0);
        var rough_f = 0.0; var metal_f = 0.0;
        for (var i = 0u; i < 3u; i = i + 1u) {
            if (w2[i] > 0.01) {
                let lm = materials[m.terrain[i]];
                // Layers that barely contribute skip the parallax march.
                let l = sample_layer_tri(m.terrain[i], p, n, ddx_p, ddy_p, true, vdir, pfade * smoothstep(0.1, 0.4, w2[i]));
                albedo += l.albedo * lm.base_color.rgb * w2[i];
                nrm += l.normal * w2[i];
                o_orm += l.orm * w2[i];
                rough_f += lm.params.x * w2[i];
                metal_f += lm.params.y * w2[i];
            }
        }
        o.albedo = albedo * m.base_color.rgb * tint;
        o.normal = normalize(nrm + n * 1e-4);
        o.roughness = o_orm.g * rough_f * m.params.x;
        o.metallic = o_orm.b * metal_f * m.params.y;
        o.ao = o_orm.r * vcol.a;
        o.clearcoat = clearcoat;
        o.clearcoat_roughness = clearcoat_roughness;
        o.subsurface = subsurface; o.subsurface_color = subsurface_color;
        o.sheen = sheen; o.sheen_roughness = sheen_roughness; o.sheen_color = sheen_color;
        return apply_detail(m, o, p, n, t, uv, duvdx, duvdy, ddx_p, ddy_p, true, dist);
    }
    var l: Layer;
    var tri = false;
    if (m.ids.z == 1u) {
        tri = true;
        l = sample_layer_tri(mid, p, n, ddx_p, ddy_p, true, vdir, pfade);
    } else if (m.params.w > 0.5) {
        l = sample_layer_hero(mid, uv, duvdx, duvdy, n, t);
    } else {
        l = sample_layer_planar(mid, uv, duvdx, duvdy, n, t, vdir, pfade);
    }
    o.albedo = l.albedo * m.base_color.rgb * vcol.rgb * tint;
    o.normal = l.normal;
    o.roughness = l.orm.g * m.params.x;
    o.metallic = l.orm.b * m.params.y;
    o.ao = l.orm.r * vcol.a;
    o.clearcoat = clearcoat;
    o.clearcoat_roughness = clearcoat_roughness;
    o.subsurface = subsurface; o.subsurface_color = subsurface_color;
    o.sheen = sheen; o.sheen_roughness = sheen_roughness; o.sheen_color = sheen_color;
    return apply_detail(m, o, p, n, t, uv, duvdx, duvdy, ddx_p, ddy_p, tri, dist);
}

// ---------------------------------------------------------------------------------------------------------------
// World-space overlays (RenderSettings::material): macro tone variation, dust on upward faces, dirt skirt at the
// base of objects. Pure ALU (analytic value noise), no texture fetches. They apply to world-mapped (triplanar and
// terrain) materials only: those are static, so the noise cannot swim across a moving prop. The skirt applies to every
// vertical face near the floor (it is a contact effect, so a crate resting on the ground gets it too).
// Brief: materials-terrain-modelling.md 5.4 (variation stack) and 6.5 / 6.8 (terrain macro colour, rock skirts).

// World grunge atlas (resources.rs `make_grunge`): tileable noise, R coarse clouds (4 cells per tile), G mid clouds (8),
// B fine speckle (24), A mid streaky clouds (12). Two fetches feed every overlay: a very large tile (180 m) for the
// tone field and a small one (3.3 m) for breakup of dust / skirt masks. Hardware mips remove shimmer at distance.
const GRUNGE_MACRO_SCALE: f32 = 0.0055;
const GRUNGE_MICRO_SCALE: f32 = 0.30;

fn grunge_uv(p: vec3f, ng: vec3f) -> vec2f {
    // Up-facing surfaces map by xz; walls by (x + z, y). Not seamless across the switch, which is fine for noise.
    return select(vec2f(p.x + p.z, p.y), p.xz, abs(ng.y) > 0.6);
}
fn grunge_dx(d: vec3f, ng: vec3f) -> vec2f {
    return select(vec2f(d.x + d.z, d.y), d.xz, abs(ng.y) > 0.6);
}

fn world_overlays(o_in: MatOut, p: vec3f, ng: vec3f, ddx_p: vec3f, ddy_p: vec3f, is_terrain: bool, is_static: bool, dist: f32) -> MatOut {
    var o = o_in;
    let k_macro = MK.a.z; let k_dust = MK.a.w; let k_skirt = MK.b.x;
    let uv = grunge_uv(p, ng);
    let dx = grunge_dx(ddx_p, ng);
    let dy = grunge_dx(ddy_p, ng);
    let g1 = textureSampleGrad(tex_grunge, mat_samp, uv * GRUNGE_MACRO_SCALE, dx * GRUNGE_MACRO_SCALE, dy * GRUNGE_MACRO_SCALE);
    // Blend in a rotated, incommensurate-scale copy so the 182 m macro tile cannot read as a grid at altitude.
    let rot = mat2x2<f32>(0.8, -0.6, 0.6, 0.8);
    let uv2 = (rot * uv) * (GRUNGE_MACRO_SCALE * 0.37) + vec2f(0.37, 0.71);
    let dx2 = (rot * dx) * (GRUNGE_MACRO_SCALE * 0.37);
    let dy2 = (rot * dy) * (GRUNGE_MACRO_SCALE * 0.37);
    let g1b = textureSampleGrad(tex_grunge, mat_samp, uv2, dx2, dy2);
    let g1m = 0.55 * g1 + 0.45 * g1b;
    let tone = 0.5 * g1m.r + 0.33 * g1m.g + 0.17 * g1m.b;
    if (is_static && k_macro > 0.0) {
        // Multiplicative tone drift (+-18 % at strength 1; terrain a little more) with a slight warm/cool shift.
        let amp = select(0.36, 0.5, is_terrain) * k_macro;
        let drift = 1.0 + (tone - 0.5) * amp;
        o.albedo = o.albedo * drift * vec3f(1.0 + (tone - 0.5) * 0.10 * k_macro, 1.0, 1.0 - (tone - 0.5) * 0.12 * k_macro);
        o.roughness = clamp(o.roughness + (tone - 0.5) * 0.18 * k_macro, 0.0, 1.0);
    }
    let need_micro = (is_static && !is_terrain && k_dust > 0.0) || k_skirt > 0.0;
    if (need_micro) {
        let g2 = textureSampleGrad(tex_grunge, mat_samp, uv * GRUNGE_MICRO_SCALE, dx * GRUNGE_MICRO_SCALE, dy * GRUNGE_MICRO_SCALE);
        let breakup = 0.6 * g2.r + 0.4 * g2.b;
        if (is_static && !is_terrain && k_dust > 0.0) {
            // Dust settles on upward faces, thicker in open (unoccluded) areas, broken up by noise.
            let gate = smoothstep(0.30, 0.70, 0.55 * breakup + 0.45 * tone);
            let up = smoothstep(0.55, 0.92, ng.y);
            let dust = up * gate * k_dust * smoothstep(0.25, 0.9, o.ao) * (1.0 - 0.6 * o.metallic);
            let dust_col = vec3f(0.34, 0.25, 0.15) * (0.85 + 0.3 * tone);
            o.albedo = mix(o.albedo, dust_col, dust * 0.65);
            o.roughness = mix(o.roughness, 0.93, dust);
            o.metallic = o.metallic * (1.0 - dust);
            o.normal = normalize(mix(o.normal, ng, dust * 0.5));
        }
        if (k_skirt > 0.0 && !is_terrain) {
            // Dirt skirt: vertical faces within MK.c.z metres of the floor (MK.c.x = floor height, MK.c.y = radius of the flat compound).
            let h = p.y - MK.c.x;
            let in_compound = 1.0 - smoothstep(MK.c.y * 0.85, MK.c.y, length(p.xz));
            let vertical = 1.0 - smoothstep(0.65, 0.95, ng.y);
            let band = 1.0 - smoothstep(0.0, MK.c.z, h);
            let skirt = band * vertical * in_compound * k_skirt * (0.55 + 0.45 * breakup);
            let ground = vec3f(0.30, 0.21, 0.12);
            o.albedo = mix(o.albedo, o.albedo * 0.55 + ground * 0.45, skirt);
            o.roughness = mix(o.roughness, max(o.roughness, 0.88), skirt * 0.7);
            o.ao = o.ao * (1.0 - 0.25 * skirt);
        }
    }
    return o;
}

// ---------------------------------------------------------------------------------------------------------------
// Generic procedural weathering & micro-relief (RenderSettings::material.weathering or weather-driven wetness).
// Skipped entirely (zero texture fetches) when the opt-in knob is zero and the weather is dry. Everything is
// world-space so static geometry never swims, and highly metallic/glossy surfaces stay clean.
//   - high-frequency porous roughness breakup (+-0.05..0.09 at 5-15 cm) and subtle micro-relief normal tilt
//   - vertical rain-runoff streaks on steep walls: stain darkening + roughness drop only along trickle channels
//   - bottom-up damp contact grime in the lowest 0.75 m above the floor line (MK.c.x = ground_y)

fn weathering_strength() -> f32 {
    let opt = clamp(MK.d.y, 0.0, 1.0);
    let wet = clamp(G.weather.z, 0.0, 1.0);
    let rain = clamp(G.weather.x, 0.0, 1.0);
    let driven = select(0.0, clamp(0.55 + 0.45 * max(wet, rain), 0.0, 1.0), wet > 0.05 || rain > 0.05);
    return max(opt, driven);
}

const GRAIN_SCALE: f32 = 1.35;

fn eval_surface_weathering(o_in: MatOut, p: vec3f, ng: vec3f, ddx_p: vec3f, ddy_p: vec3f) -> MatOut {
    var o = o_in;
    let strength = weathering_strength();
    if (strength <= 0.001) { return o; }
    let wet = clamp(G.weather.z, 0.0, 1.0);
    let rain = clamp(G.weather.x, 0.0, 1.0);
    // Impervious clearcoat lacquer (automotive paint, glazed ceramic, coated metal) does not absorb porous grime.
    let lacquer = smoothstep(0.20, 0.55, o.clearcoat);
    let porous_scale = 1.0 - lacquer;
    let porosity = (1.0 - clamp(o.metallic, 0.0, 1.0)) * smoothstep(0.22, 0.72, o.roughness) * porous_scale;
    let steep = 1.0 - smoothstep(0.32, 0.55, abs(ng.y));
    if (porosity <= 0.015) { return o; }

    // One world-space grunge fetch drives the micro-grain, micro-relief tilt and grime breakup masks.
    let uv = grunge_uv(p, ng);
    let dx = grunge_dx(ddx_p, ng);
    let dy = grunge_dx(ddy_p, ng);
    let grain_tex = textureSampleGrad(tex_grunge, mat_samp, uv * GRAIN_SCALE, dx * GRAIN_SCALE, dy * GRAIN_SCALE);
    let grain = grain_tex.g * 0.62 + grain_tex.b * 0.38; // 8 + 24 cells per tile: ~5-15 cm breakup
    let rough_var = (grain - 0.5) * 2.0 * 0.085 * porosity * strength;
    o.roughness = clamp(o.roughness + rough_var, 0.045, 1.0);

    // Micro-relief normal tilt from the two independent grunge channels (no extra fetch / hash noise).
    // Projected into the local tangent plane: ~10 cm surface grain breaks up flat specular highlights.
    let h_tan = normalize(vec3f(-ng.z, 0.0, ng.x) + vec3f(1e-4, 0.0, 0.0));
    var e1 = vec3f(1.0, 0.0, 0.0);
    var e2 = vec3f(0.0, 0.0, 1.0);
    if (abs(ng.y) <= 0.6) {
        e1 = h_tan;
        e2 = vec3f(0.0, 1.0, 0.0);
    }
    let sl = vec2f(grain_tex.g - 0.5, grain_tex.b - 0.5) * 2.0;
    let raw_tilt = e1 * sl.x + e2 * sl.y;
    let wet_film = 1.0 - 0.55 * clamp(max(wet, rain), 0.0, 1.0);
    let tilt = (raw_tilt - ng * dot(raw_tilt, ng)) * (0.06 * porosity * strength * wet_film);
    o.normal = normalize(o.normal - tilt);

    // Steep walls: vertical rain-runoff streaks. One anisotropically stretched multi-frequency grunge fetch
    // (A = 12 cells, G = 8, B = 24) creates narrow wet trickle channels over matte stained pores.
    if (steep > 0.01) {
        let use_z = abs(ng.x) > abs(ng.z);
        let wall_u = select(p.x, p.z, use_z);
        let du_dx = select(ddx_p.x, ddx_p.z, use_z);
        let du_dy = select(ddy_p.x, ddy_p.z, use_z);
        let uv1 = vec2f(wall_u * 0.45, p.y * 0.038 + 0.11);
        let d1x = vec2f(du_dx * 0.45, ddx_p.y * 0.038);
        let d1y = vec2f(du_dy * 0.45, ddy_p.y * 0.038);
        let s1 = textureSampleGrad(tex_grunge, mat_samp, uv1, d1x, d1y);
        let streak = s1.a * 0.55 + s1.g * 0.30 + s1.b * 0.15;
        let stain = smoothstep(0.36, 0.72, streak);
        let trickle = smoothstep(0.56, 0.74, streak);
        let wall_k = steep * strength * porosity;
        o.albedo *= mix(1.0, 0.72, stain * wall_k);
        let wet_drive = clamp(max(max(wet, rain), clamp(MK.d.y, 0.0, 1.0)), 0.0, 1.0);
        let channel_k = trickle * wall_k * (0.35 + 0.65 * wet_drive);
        o.roughness = mix(o.roughness, min(o.roughness, 0.14), channel_k);
    }

    // Bottom-up damp contact grime: organic dirt anchored on the lowest 0.75 m above the floor line.
    let h = p.y - MK.c.x;
    if (h > -0.05 && h < 0.78) {
        let band = (1.0 - smoothstep(0.0, 0.75, max(h, 0.0))) * smoothstep(-0.04, 0.025, h);
        let vertical = 1.0 - smoothstep(0.72, 0.94, abs(ng.y));
        let splash = clamp(max(smoothstep(0.10, 0.40, wet), clamp(MK.d.y, 0.0, 1.0)), 0.0, 1.0);
        let breakup = 0.55 + 0.45 * (0.55 * grain + 0.45 * grain_tex.r);
        let grime = band * vertical * strength * splash * breakup * porous_scale;
        if (grime > 0.001) {
            let dirt = vec3f(0.030, 0.024, 0.016);
            o.albedo = mix(o.albedo, o.albedo * 0.58 + dirt, grime * 0.72);
            o.roughness = mix(o.roughness, min(o.roughness, 0.45), grime * 0.40);
            o.ao = o.ao * (1.0 - 0.14 * grime);
        }
    }
    return o;
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 6 W6-4 dynamic weather: porous surface wetness, mirror-like rain-rippled puddles, organic upward-facing
// snow cover and toroidal ground-deformation track shading (carved ruts + displaced rims + mud/water sheen).
// Driven entirely by G.weather / G.weather2 / G.track_params. When everything is zero and no tracks are active,
// eval_weather_tracks returns immediately with zero texture fetches (bit-identical Clear visuals).
// Any point inside a shelter AABB has outdoor_exposure() == 0 and stays 100% warm, dry, puddle-free and snow-free.

struct TrackSample {
    depth: f32,
    rim: f32,
    grad: vec2f,   // world-space d(height)/d(xz) of (rim - depth)
    mask: f32,
}

const TRACK_TEX_N: f32 = 512.0;

fn sample_track_map(p_xz: vec2f) -> TrackSample {
    var s = TrackSample(0.0, 0.0, vec2f(0.0), 0.0);
    let size = max(G.track_params.x, 1e-3);
    let inv = G.track_params.y;
    let uv_raw = (p_xz - G.weather2.zw) * inv + vec2f(0.5);
    if (any(uv_raw < vec2f(0.0)) || any(uv_raw > vec2f(1.0))) { return s; }
    let edge = min(min(uv_raw.x, 1.0 - uv_raw.x), min(uv_raw.y, 1.0 - uv_raw.y));
    let mask = smoothstep(0.0, 0.04, edge) * clamp(G.track_params.z, 0.0, 1.0);
    if (mask <= 0.001) { return s; }
    let off = 1.0 / TRACK_TEX_N;
    let c = textureSampleLevel(tex_tracks, mat_samp, uv_raw, 0.0).rg;
    let cx = textureSampleLevel(tex_tracks, mat_samp, uv_raw + vec2f(off, 0.0), 0.0).rg;
    let cx2 = textureSampleLevel(tex_tracks, mat_samp, uv_raw - vec2f(off, 0.0), 0.0).rg;
    let cy = textureSampleLevel(tex_tracks, mat_samp, uv_raw + vec2f(0.0, off), 0.0).rg;
    let cy2 = textureSampleLevel(tex_tracks, mat_samp, uv_raw - vec2f(0.0, off), 0.0).rg;
    let inv_two_texel_m = 1.0 / (2.0 * off * size);
    let hx = ((cx.g - cx.r) - (cx2.g - cx2.r)) * inv_two_texel_m;
    let hz = ((cy.g - cy.r) - (cy2.g - cy2.r)) * inv_two_texel_m;
    s.depth = c.r * mask;
    s.rim = c.g * mask;
    s.grad = vec2f(hx, hz) * mask;
    s.mask = mask;
    return s;
}

// Organic puddle shapes ported from bevy_atmos wet.wgsl (MIT/Apache-2.0): gradient noise (no grid-aligned
// edges, unlike value noise), its domain warped by a larger one, four octaves. 0..1, ~0.5 on average.
fn puddle_grad(c: vec2f) -> vec2f {
    var p3 = fract(vec3f(c.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    let a = fract((p3.x + p3.y) * p3.z) * 6.2831853;
    return vec2f(cos(a), sin(a));
}
fn puddle_gnoise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = dot(puddle_grad(i), f);
    let b = dot(puddle_grad(i + vec2f(1.0, 0.0)), f - vec2f(1.0, 0.0));
    let c = dot(puddle_grad(i + vec2f(0.0, 1.0)), f - vec2f(0.0, 1.0));
    let d = dot(puddle_grad(i + vec2f(1.0, 1.0)), f - vec2f(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
fn puddle_field(p: vec2f) -> f32 {
    // Low-frequency warped basins shape wide organic shorelines; a medium-frequency octave breaks the
    // rim into curved lobes and narrow bays while the fine octaves add shallow micro-indentation.
    let warp = vec2f(puddle_gnoise(p * 0.17 + vec2f(3.1, 1.7)), puddle_gnoise(p * 0.17 + vec2f(7.7, 4.2))) * 2.7;
    let q = p + warp;
    let low = puddle_gnoise(q * 0.24);
    let med = puddle_gnoise(q * 0.71 + vec2f(11.3, 5.7));
    let fine = puddle_gnoise(q * 2.15 + vec2f(4.1, 9.2));
    let n = low * 0.56 + med * 0.30 + fine * 0.12 + puddle_gnoise(q * 5.7) * 0.04;
    return clamp(0.5 + n * 1.02, 0.0, 1.0);
}

// Concentric expanding raindrop ripple rings in tiled jittered cells + gentle wind capillary undulation.
fn puddle_ripple_gradient(p: vec2f, t: f32, rain: f32) -> vec2f {
    var g = vec2f(0.0);
    for (var layer = 0u; layer < 2u; layer = layer + 1u) {
        let cs = 0.42 + 0.25 * f32(layer);
        let q = p / cs + vec2f(f32(layer) * 13.7, f32(layer) * 7.3);
        let c = floor(q);
        let f = fract(q);
        let h = std_hash22(c + vec2f(f32(layer) * 17.0, 31.0));
        let h2 = std_hash22(c + vec2f(57.0, 13.0 + f32(layer) * 5.0));
        let center = vec2f(0.28) + 0.44 * h;
        let cycle = 0.85 + 0.65 * h2.x;
        let phase = fract(t / cycle + h2.y * 3.17);
        let dv = f - center;
        let r = length(dv);
        let radius = phase * 0.33;
        let u = r - radius;
        let sigma = 0.020 + 0.026 * phase;
        let env = smoothstep(0.0, 0.08, phase) * (1.0 - smoothstep(0.70, 1.0, phase));
        let e = exp(-(u * u) / (sigma * sigma));
        let k = 118.0;
        let wave = e * sin(u * k) * env;
        let dwave = env * e * (cos(u * k) * k - (2.0 * u / (sigma * sigma)) * sin(u * k));
        g += select(vec2f(0.0), (dv / max(r, 1e-4)) * dwave, r > 1e-4);
    }
    let wd = std_value_noise2_d(p * 6.5 + vec2f(t * 0.55, -t * 0.37));
    g += wd.yz * 0.22;
    return g * rain;
}

fn eval_weather_tracks(o_in: MatOut, p: vec3f, ng: vec3f, ddx_p: vec3f, ddy_p: vec3f, dist: f32, is_ground: bool) -> MatOut {
    var o = o_in;
    let rain = clamp(G.weather.x, 0.0, 1.0);
    let snow_fall = clamp(G.weather.y, 0.0, 1.0);
    let wet = clamp(G.weather.z, 0.0, 1.0);
    let puddle_lvl = clamp(G.weather.w, 0.0, 1.0);
    let snow_cover = clamp(G.weather2.x, 0.0, 1.0);
    let tracks_on = G.track_params.w > 0.5 && G.track_params.z > 0.001 && ng.y > 0.55;
    if (wet + puddle_lvl + snow_cover + rain + snow_fall <= 1e-4 && !tracks_on) {
        return o;
    }
    // Shelter / indoor exclusion: sheltered interiors see zero weather or track effects.
    if (outdoor_exposure(p) <= 0.001) {
        return o;
    }
    // Impervious clearcoat lacquer (automotive paint, glazed ceramic, coated metal) never absorbs porous
    // wetness, never turns muddy under contact grime and never grows flat standing puddles.
    let lacquer = smoothstep(0.20, 0.55, o.clearcoat);
    let porous_scale = 1.0 - lacquer;
    // Wet lacquer itself just slicken the coat layer slightly.
    if (wet > 0.05 && lacquer > 0.05) {
        o.clearcoat_roughness = mix(o.clearcoat_roughness, min(o.clearcoat_roughness, 0.018), wet * lacquer * 0.65);
    }

    // Shared grunge noise (coarse basins + micro breakup) only fetched when weather actually needs it.
    var g_macro = 0.5;
    var g_break = 0.5;
    if (wet + puddle_lvl + snow_cover > 0.001) {
        let uv = grunge_uv(p, ng);
        let dx = grunge_dx(ddx_p, ng);
        let dy = grunge_dx(ddy_p, ng);
        g_macro = textureSampleGrad(tex_grunge, mat_samp, uv * GRUNGE_MACRO_SCALE, dx * GRUNGE_MACRO_SCALE, dy * GRUNGE_MACRO_SCALE).r;
        let micro = textureSampleGrad(tex_grunge, mat_samp, uv * GRUNGE_MICRO_SCALE, dx * GRUNGE_MICRO_SCALE, dy * GRUNGE_MICRO_SCALE);
        g_break = 0.60 * micro.g + 0.40 * micro.b;
    }

    // Pre-wet relative greenness mask (linear dark meadow turf has low absolute G ~0.12 but high (G - max(R,B))/G ~0.40).
    let max_rb = max(o.albedo.r, o.albedo.b);
    let green_ratio = (o.albedo.g - max_rb) / max(o.albedo.g, 0.02);
    let pre_wet_veg = smoothstep(0.08, 0.30, green_ratio);

    // Toroidal ground tracks (zero fetches unless active).
    var tr = TrackSample(0.0, 0.0, vec2f(0.0), 0.0);
    if (tracks_on) {
        tr = sample_track_map(p.xz);
    }
    let tr_amt = clamp((tr.depth + tr.rim) * 12.0, 0.0, 1.0);
    let trough = clamp(tr.depth / 0.10, 0.0, 1.0);

    // ---- porous wetness: darkens porous albedo and settles into damp granular roughness, never plastic ----
    // Outside standing puddles, wet asphalt/stone keeps its granular micro-normal and lands in the
    // 0.28..0.44 roughness band (varied by macro/micro grunge) so only a soft specular catch appears.
    let up = clamp(ng.y, 0.0, 1.0);
    if (wet > 0.001) {
        let porosity = (1.0 - o.metallic) * clamp(o.roughness, 0.2, 1.0);
        // Steep walls stay mostly matte between the vertical runoff trickle channels (handled by the weathering
        // pass above): only the channel itself turns glossy wet, so dry wall patches never look uniformly dammed.
        let steep = 1.0 - smoothstep(0.45, 0.70, abs(ng.y));
        let runoff_steep = steep * select(0.0, 1.0, wet > 0.05 || clamp(MK.d.y, 0.0, 1.0) > 0.0);
        let wet_eff = wet * mix(1.0, 0.22, runoff_steep) * porous_scale;
        o.albedo *= mix(vec3f(1.0), vec3f(0.48), porosity * wet_eff);
        let damp_base = select(0.25 + 0.06 * g_break, 0.29 + 0.06 * g_break, is_ground);
        let damp_rough = clamp(damp_base + (g_macro - 0.5) * 0.05, 0.24, 0.38);
        o.roughness = mix(o.roughness, min(o.roughness, damp_rough), wet_eff * (0.60 + 0.38 * up));
    }

    // ---- organic domain-warped puddles on flat upward faces, gated OFF green vegetated ground ----
    // Standing puddles have crisp curved shorelines (low+medium frequency warped noise with a narrow
    // anti-aliased edge). Inside: near-mirror roughness 0.03..0.07, flattened water-plane normal and
    // subtle concentric raindrop ripples while raining. Outside: damp granular surface untouched.
    if (puddle_lvl > 0.001 && wet > 0.02) {
        let flat = select(smoothstep(0.86, 0.96, ng.y), smoothstep(0.97, 0.996, ng.y), is_ground);
        let n = puddle_field(p.xz) + (puddle_lvl - 0.6) * 0.55 + (wet - 0.6) * 0.25;
        let soft = max(0.010, fwidth(n) * 0.85);
        let p_thresh = select(0.64, 0.84, is_ground);
        let field = smoothstep(p_thresh - soft, p_thresh + soft, n);
        let not_veg = 1.0 - 0.98 * pre_wet_veg;
        let terrain_cap = select(1.0, 0.55, is_ground);
        let shore_base = flat * smoothstep(0.02, 0.35, puddle_lvl) * not_veg * terrain_cap * porous_scale;
        let puddle = field * shore_base;
        // Tracks that sit inside puddles slightly deepen the pooled water look (still suppressed on meadow grass).
        let trough_w = trough * tr.mask * puddle_lvl * 0.85 * flat * not_veg * porous_scale;
        let pd = max(puddle, trough_w);
        // Normal flattening uses a wider anti-aliased shoreline feather than the surface mask: the puddle
        // interior stays a razor-sharp mirror while the mirror plane eases across the damp rim, removing the
        // 1-px bright normal discontinuity right at the water edge.
        let soft_n = max(0.022, fwidth(n) * 2.2);
        let field_n = smoothstep(p_thresh - soft_n, p_thresh + soft_n, n);
        let pd_n = max(field_n * shore_base, trough_w);
        if (pd_n > 0.001) {
            o.normal = normalize(mix(o.normal, normalize(ng), pd_n * 0.97));
        }
        if (pd > 0.001) {
            if (rain > 0.001) {
                let rg = puddle_ripple_gradient(p.xz, G.time.x, rain);
                let rg_c = clamp(rg, vec2f(-1.5), vec2f(1.5));
                o.normal = normalize(o.normal + vec3f(rg_c.x, 0.0, rg_c.y) * (0.0032 * pd));
            }
            let puddle_rough = mix(0.032, 0.068, smoothstep(0.15, 0.85, g_break));
            o.roughness = mix(o.roughness, puddle_rough, pd);
            o.metallic = mix(o.metallic, 0.0, pd);
            o.albedo = mix(o.albedo, o.albedo * 0.68 + vec3f(0.004, 0.005, 0.007), pd * 0.88);
            o.ao = mix(o.ao, 1.0, pd * 0.35);
        }
    }

    // ---- ground deformation tracks: carved normals, dark muddy troughs, wet rut sheen ----
    let tr_porous = tr.mask * porous_scale;
    if (tr_porous > 0.001) {
        let slope_k = 0.9 * porous_scale;
        o.normal = normalize(vec3f(o.normal.x - tr.grad.x * slope_k, o.normal.y, o.normal.z - tr.grad.y * slope_k));
        let mud = vec3f(0.085, 0.062, 0.040);
        o.albedo = mix(o.albedo, mud, trough * 0.62 * tr_porous);
        o.roughness = mix(o.roughness, 0.82, trough * 0.40 * tr_porous);
        if (wet > 0.4 && tr.depth > 0.004) {
            let sheen = smoothstep(0.4, 0.85, wet) * smoothstep(0.015, 0.075, tr.depth) * tr_porous;
            o.roughness = mix(o.roughness, 0.06, sheen);
            o.albedo = mix(o.albedo, vec3f(0.032, 0.038, 0.045), sheen * 0.48);
        }
    }

    // ---- upward-facing snow accumulation, broken up organically and cut by compressed tracks ----
    if (snow_cover > 0.001) {
        let slope = smoothstep(0.45, 0.82, ng.y);
        let organic = clamp(0.5 + 0.9 * (g_macro * 0.55 + g_break * 0.45 - 0.5), 0.0, 1.0);
        let arg = snow_cover * 1.25 - (1.0 - organic) * 0.45 - tr_amt * 0.95;
        let snow_mask = smoothstep(0.22, 0.68, arg) * slope * (1.0 - tr_amt * 0.55);
        if (snow_mask > 0.001) {
            let sparkle = clamp(std_value_noise2(p.xz * 7.0) * 0.6 + 0.4 * g_break, 0.0, 1.0);
            let snow_col = vec3f(0.78, 0.83, 0.89) * 0.88;
            o.albedo = mix(o.albedo, snow_col, snow_mask);
            o.roughness = mix(o.roughness, mix(0.38, 0.55, sparkle), snow_mask);
            o.metallic = mix(o.metallic, 0.0, snow_mask);
            o.normal = normalize(mix(o.normal, ng, snow_mask * 0.55));
            o.ao = mix(o.ao, max(o.ao, 0.82), snow_mask);
        }
        if (tr.mask > 0.001) {
            // Compressed snow tracks expose dark earth / mud along the rut floor.
            let compress = clamp(tr_amt * (0.45 + 0.55 * smoothstep(0.02, 0.32, snow_cover)), 0.0, 1.0);
            o.albedo = mix(o.albedo, vec3f(0.115, 0.085, 0.055), compress * 0.62);
            o.roughness = mix(o.roughness, 0.72, compress * 0.5);
            o.normal = normalize(mix(o.normal, vec3f(0.0, 1.0, 0.0), compress * 0.25));
        }
    }
    return o;
}

// Evaluate a material at a fragment: sampling core + world overlays when any overlay knob is on.
fn eval_material(mid: u32, p: vec3f, n: vec3f, t: vec4f, uv: vec2f, ddx_p: vec3f, ddy_p: vec3f,
                 duvdx: vec2f, duvdy: vec2f, vcol: vec4f, tint: vec3f) -> MatOut {
    var o = eval_material_core(mid, p, n, t, uv, ddx_p, ddy_p, duvdx, duvdy, vcol, tint);
    let dist = length(G.camera_pos.xyz - p);
    let m = materials[mid];
    let is_terrain = m.ids.y == 1u;
    let is_ground = is_terrain || m.ids.z == 1u;
    let dscale = taa_derivative_scale();
    let s_ddx = ddx_p * dscale;
    let s_ddy = ddy_p * dscale;
    if (MK.a.z + MK.a.w + MK.b.x > 0.0) {
        o = world_overlays(o, p, n, s_ddx, s_ddy, is_terrain, is_ground, dist);
    }
    if (is_ground) {
        // Apply seasonal foliage tint to vegetated (green) terrain turf so autumn/winter meadow borders
        // match the 3D grass blades and forest canopies (exact no-op when foliage_season_tint == 1,1,1).
        let max_rb = max(o.albedo.r, o.albedo.b);
        let green_ratio = (o.albedo.g - max_rb) / max(o.albedo.g, 0.02);
        let veg_mask = smoothstep(0.08, 0.30, green_ratio);
        let tinted = season_foliage_tint(o.albedo, G.foliage_season_tint.rgb);
        o.albedo = mix(o.albedo, tinted, veg_mask * 0.88);
    }
    if (weathering_strength() > 0.001) {
        o = eval_surface_weathering(o, p, n, s_ddx, s_ddy);
    }
    o = eval_weather_tracks(o, p, n, s_ddx, s_ddy, dist, is_ground);
    return o;
}
