// lib/color_fog.wgsl: verified color-space, scattering and analytic fog utilities for Nocturne shaders.
// Self-contained (no #include of common.wgsl). Light, shade and mix in LINEAR color; decode picked sRGB
// colors with std_srgb_to_linear and encode display output once with std_linear_to_srgb.
// Adapted from gokayfem/shader-skills (MIT) glsl/color.glsl, glsl/atmosphere.glsl and glsl/volume.glsl
// -- see THIRD_PARTY_NOTICES.md.

const STD_FOG_PI: f32 = 3.14159265359;
const STD_FOG_TAU: f32 = 6.28318530718;

/// Exact sRGB decode (EOTF): encoded [0,1] -> linear. @exact (piecewise transfer curve).
fn std_srgb_to_linear(c: vec3f) -> vec3f {
    let x = max(c, vec3f(0.0));
    let low = x / 12.92;
    let high = pow((x + vec3f(0.055)) / 1.055, vec3f(2.4));
    return select(high, low, x <= vec3f(0.04045));
}

/// Exact sRGB encode (OETF): linear -> display [0,1]. Apply once after tonemapping. @exact
fn std_linear_to_srgb(c: vec3f) -> vec3f {
    let x = max(c, vec3f(0.0));
    let low = x * 12.92;
    let high = 1.055 * pow(x, vec3f(1.0 / 2.4)) - vec3f(0.055);
    return select(high, low, x <= vec3f(0.0031308));
}

/// Relative luminance of linear Rec.709 / sRGB color. @exact
fn std_luminance(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

/// Linear sRGB -> Oklab (perceptual lightness / chroma). Matrices from Bjorn Ottosson. @exact (math).
fn std_linear_to_oklab(c: vec3f) -> vec3f {
    // Columns of the row-major RGB -> LMS / LMS' -> Oklab matrices.
    let m1 = mat3x3f(
        vec3f(0.4122214708, 0.2119034982, 0.0883024619),
        vec3f(0.5363325363, 0.6806995451, 0.2817188376),
        vec3f(0.0514459929, 0.1073969566, 0.6299787005),
    );
    var lms = m1 * c;
    lms = sign(lms) * pow(abs(lms), vec3f(1.0 / 3.0));
    let m2 = mat3x3f(
        vec3f(0.2104542553, 1.9779984951, 0.0259040371),
        vec3f(0.7936177850, -2.4285922050, 0.7827717662),
        vec3f(-0.0040720468, 0.4505937099, -0.8086757660),
    );
    return m2 * lms;
}

/// Oklab -> linear sRGB. Result may fall outside [0,1] for saturated colors. @exact (math).
fn std_oklab_to_linear(lab: vec3f) -> vec3f {
    let m1 = mat3x3f(
        vec3f(1.0, 1.0, 1.0),
        vec3f(0.3963377774, -0.1055613458, -0.0894841775),
        vec3f(0.2158037573, -0.0638541728, -1.2914855480),
    );
    var lms = m1 * lab;
    lms = lms * lms * lms;
    let m2 = mat3x3f(
        vec3f(4.0767416621, -1.2684380046, -0.0041960863),
        vec3f(-3.3077115913, 2.6097574011, -0.7034186147),
        vec3f(0.2309699292, -0.3413193965, 1.7076147010),
    );
    return m2 * lms;
}

/// Cosine palette: a + b * cos(2 pi (c t + d)). Output is display-like; decode for albedo. @exact
fn std_cosine_palette(t: f32, a: vec3f, b: vec3f, c: vec3f, d: vec3f) -> vec3f {
    return a + b * cos(STD_FOG_TAU * (c * t + d));
}

fn std_color_ign(pixel: vec2f, frame: f32) -> f32 {
    let f = frame - floor(frame / 64.0) * 64.0;
    let p = pixel + vec2f(5.588238) * f;
    return fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715))));
}

/// Triangular-PDF dither in [-1, 1) (sum of two independent IGN samples minus 1). @bound
fn std_dither_tpdf(pixel: vec2f, frame: f32) -> f32 {
    let n1 = std_color_ign(pixel, frame);
    let n2 = std_color_ign(pixel + vec2f(37.0, 59.0), frame + 17.0);
    return (n1 + n2) - 1.0;
}

/// Henyey-Greenstein phase function. g in (-1,1): > 0 forward, < 0 backward. @exact (math)
fn std_hg_phase(g: f32, cos_theta: f32) -> f32 {
    let gg = clamp(g, -0.999999, 0.999999);
    let g2 = gg * gg;
    let denom = max(1.0 + g2 - 2.0 * gg * cos_theta, 1e-4);
    return (1.0 - g2) / (4.0 * STD_FOG_PI * pow(denom, 1.5));
}

/// Two-lobe Henyey-Greenstein: forward lobe g_fwd and backward lobe g_back, mixed toward the
/// backward lobe by back_weight (0.65 forward / 0.35 back matches clouds). @exact (math)
fn std_dual_lobe_phase(cos_theta: f32, g_fwd: f32, g_back: f32, back_weight: f32) -> f32 {
    return mix(std_hg_phase(g_fwd, cos_theta), std_hg_phase(g_back, cos_theta), back_weight);
}

/// Cloud powder (Beer-Powder) term: darkens edges facing the light. `cos_theta` is the view/sun
/// cosine, so forward scattering keeps the powder term subtle. @bound
fn std_powder(od: f32, cos_theta: f32) -> f32 {
    let p = (1.0 - exp(-2.0 * od)) * exp(-od);
    return mix(1.0, p, clamp(1.0 - cos_theta * 0.5 - 0.5, 0.0, 1.0));
}

/// Analytic height-fog optical depth along a ray segment of length `dist` starting at height
/// `ray_y0` with vertical direction `ray_dy`, for density `base_density * exp(-falloff * y)`.
/// Uses the Taylor limit of (1 - exp(-x)) / x for small |ray_dy * falloff| so the result is finite
/// and non-negative at horizontal rays. @exact (analytic integral)
fn std_height_fog_optical_depth(ray_y0: f32, ray_dy: f32, dist: f32, base_density: f32, falloff: f32) -> f32 {
    if (dist <= 0.0 || base_density <= 0.0) {
        return 0.0;
    }
    let b = max(falloff, 0.0);
    let k = b * ray_dy;
    let x = clamp(k * dist, -60.0, 60.0);
    var mean = 1.0;
    if (abs(k) < 1e-4 || abs(x) < 1e-3) {
        mean = 1.0 - x * (0.5 - x / 6.0);
    } else {
        mean = (1.0 - exp(-x)) / x;
    }
    let e0 = exp(clamp(-b * ray_y0, -60.0, 60.0));
    return max(base_density * e0 * dist * mean, 0.0);
}
