// lib/hash_noise.wgsl: verified, texture-free hashing and procedural noise for Nocturne shaders.
// Self-contained (no #include of common.wgsl): safe to include from compute kernels that do not bind
// the frame group. Every hash is integer-based (PCG / Jarzynski-Olano, JCGT 2020); never hash with
// fract(sin(...)). Noise ranges are documented per function.
// Adapted from gokayfem/shader-skills (MIT) glsl/hash.glsl and glsl/noise.glsl -- see THIRD_PARTY_NOTICES.md.

const STD_HASH_TAU: f32 = 6.28318530718;
const STD_FBM_MAX_OCTAVES: i32 = 12;

/// Integer PCG hash (1D). @exact (bit-exact across GPUs).
fn std_pcg_u32(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

/// Three decorrelated integer hashes (3D). Internal helper for integer hashes.
fn std_pcg3d(v_in: vec3u) -> vec3u {
    var v = v_in * 1664525u + 1013904223u;
    v.x = v.x + v.y * v.z;
    v.y = v.y + v.z * v.x;
    v.z = v.z + v.x * v.y;
    v = v ^ (v >> vec3u(16u));
    v.x = v.x + v.y * v.z;
    v.y = v.y + v.z * v.x;
    v.z = v.z + v.x * v.y;
    return v;
}

/// Map a uint to [0,1) using the top 24 bits so it can never round up to 1.0.
fn std_uint_to_unit_u32(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

fn std_uint_to_unit_vec3(h: vec3u) -> vec3f {
    return vec3f(f32(h.x >> 8u), f32(h.y >> 8u), f32(h.z >> 8u)) * (1.0 / 16777216.0);
}

fn std_floor_to_bit_u32(v: f32) -> u32 {
    return bitcast<u32>(i32(floor(v)));
}

fn std_floor_to_bit_u32x2(p: vec2f) -> vec2u {
    return vec2u(std_floor_to_bit_u32(p.x), std_floor_to_bit_u32(p.y));
}

fn std_floor_to_bit_u32x3(p: vec3f) -> vec3u {
    return vec3u(std_floor_to_bit_u32(p.x), std_floor_to_bit_u32(p.y), std_floor_to_bit_u32(p.z));
}

/// Random float in [0,1) for an integer-valued 1D input. Fractional parts are floored away.
/// @range [0,1)
fn std_hash11(p: f32) -> f32 {
    return std_uint_to_unit_u32(std_pcg_u32(std_floor_to_bit_u32(p)));
}

/// Random float in [0,1) for an integer-valued 2D input.
/// @range [0,1)
fn std_hash12(p: vec2f) -> f32 {
    let q = std_floor_to_bit_u32x2(p);
    return std_uint_to_unit_u32(std_pcg_u32(q.x + std_pcg_u32(q.y)));
}

/// Random float in [0,1) for an integer-valued 3D input.
/// @range [0,1)
fn std_hash13(p: vec3f) -> f32 {
    let q = std_floor_to_bit_u32x3(p);
    return std_uint_to_unit_u32(std_pcg_u32(q.x + std_pcg_u32(q.y + std_pcg_u32(q.z))));
}

/// Random vec2 in [0,1)^2 for an integer-valued 2D input.
/// @range [0,1)^2
fn std_hash22(p: vec2f) -> vec2f {
    let q = std_floor_to_bit_u32x2(p);
    let h = std_uint_to_unit_vec3(std_pcg3d(vec3u(q.x, q.y, 0x2545u)));
    return vec2f(h.x, h.y);
}

/// Random vec3 in [0,1)^3 for an integer-valued 2D input.
/// @range [0,1)^3
fn std_hash23(p: vec2f) -> vec3f {
    let q = std_floor_to_bit_u32x2(p);
    return std_uint_to_unit_vec3(std_pcg3d(vec3u(q.x, q.y, 0x9E37u)));
}

/// Random vec3 in [0,1)^3 for an integer-valued 3D input.
/// @range [0,1)^3
fn std_hash33(p: vec3f) -> vec3f {
    let q = std_floor_to_bit_u32x3(p);
    return std_uint_to_unit_vec3(std_pcg3d(q));
}

/// Interleaved gradient noise (Jimenez 2014): cheap per-pixel dither whose 3x3 neighbourhoods are
/// nearly stratified. `pixel` should be integer pixel coordinates; `frame` animates the pattern
/// (wrapped every 64 frames so TAA can average it without float drift).
/// @range [0,1)
fn std_ign(pixel: vec2f, frame: f32) -> f32 {
    let f = frame - floor(frame / 64.0) * 64.0;
    let p = pixel + vec2f(5.588238) * f;
    return fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715))));
}

/// R2 low-discrepancy dither mask (plastic-constant sequence), folded by a triangle wave.
/// @range [0,1)
fn std_r2_dither(pixel: vec2f) -> f32 {
    let v = fract(dot(pixel, vec2f(0.7548776662, 0.5698402910)));
    return select(2.0 - 2.0 * v, 2.0 * v, v < 0.5);
}

/// Quintic fade 6t^5 - 15t^4 + 10t^3 (C2-continuous interpolation weights).
fn std_quintic_fade2(f: vec2f) -> vec2f {
    return f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
}
fn std_quintic_fade3(f: vec3f) -> vec3f {
    return f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
}

/// Derivative of the quintic fade: 30 t^2 (t - 1)^2.
fn std_quintic_fade_deriv2(f: vec2f) -> vec2f {
    return 30.0 * f * f * (f * (f - 2.0) + 1.0);
}
fn std_quintic_fade_deriv3(f: vec3f) -> vec3f {
    return 30.0 * f * f * (f * (f - 2.0) + 1.0);
}

/// 2D value noise with analytic derivatives: returns vec3(value, d/dx, d/dy).
/// @range value in [0,1]
fn std_value_noise2_d(p: vec2f) -> vec3f {
    let i = floor(p);
    let f = p - i;
    let u = std_quintic_fade2(f);
    let du = std_quintic_fade_deriv2(f);
    let a = std_hash12(i);
    let b = std_hash12(i + vec2f(1.0, 0.0));
    let c = std_hash12(i + vec2f(0.0, 1.0));
    let d = std_hash12(i + vec2f(1.0, 1.0));
    let k1 = b - a;
    let k2 = c - a;
    let k3 = a - b - c + d;
    let value = a + k1 * u.x + k2 * u.y + k3 * u.x * u.y;
    let dx = du.x * (k1 + k3 * u.y);
    let dy = du.y * (k2 + k3 * u.x);
    return vec3f(value, dx, dy);
}

/// 2D value noise.
/// @range [0,1]
fn std_value_noise2(p: vec2f) -> f32 {
    return std_value_noise2_d(p).x;
}

/// 3D value noise.
/// @range [0,1]
fn std_value_noise3(p: vec3f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = std_quintic_fade3(f);
    let n000 = std_hash13(i + vec3f(0.0, 0.0, 0.0));
    let n100 = std_hash13(i + vec3f(1.0, 0.0, 0.0));
    let n010 = std_hash13(i + vec3f(0.0, 1.0, 0.0));
    let n110 = std_hash13(i + vec3f(1.0, 1.0, 0.0));
    let n001 = std_hash13(i + vec3f(0.0, 0.0, 1.0));
    let n101 = std_hash13(i + vec3f(1.0, 0.0, 1.0));
    let n011 = std_hash13(i + vec3f(0.0, 1.0, 1.0));
    let n111 = std_hash13(i + vec3f(1.0, 1.0, 1.0));
    let x00 = mix(n000, n100, u.x);
    let x10 = mix(n010, n110, u.x);
    let x01 = mix(n001, n101, u.x);
    let x11 = mix(n011, n111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

/// Unit gradient for a 2D lattice point.
fn std_lattice_gradient2(cell: vec2f) -> vec2f {
    let a = STD_HASH_TAU * std_hash12(cell);
    return vec2f(cos(a), sin(a));
}

/// 2D gradient (Perlin-style) noise with analytic derivatives: returns vec3(value, d/dx, d/dy).
/// @range value about [-0.7, 0.7]
fn std_grad_noise2_d(p: vec2f) -> vec3f {
    let i = floor(p);
    let f = p - i;
    let u = std_quintic_fade2(f);
    let du = std_quintic_fade_deriv2(f);
    let ga = std_lattice_gradient2(i);
    let gb = std_lattice_gradient2(i + vec2f(1.0, 0.0));
    let gc = std_lattice_gradient2(i + vec2f(0.0, 1.0));
    let gd = std_lattice_gradient2(i + vec2f(1.0, 1.0));
    let va = dot(ga, f);
    let vb = dot(gb, f - vec2f(1.0, 0.0));
    let vc = dot(gc, f - vec2f(0.0, 1.0));
    let vd = dot(gd, f - vec2f(1.0, 1.0));
    let k = va - vb - vc + vd;
    let value = va + u.x * (vb - va) + u.y * (vc - va) + u.x * u.y * k;
    let deriv = ga + u.x * (gb - ga) + u.y * (gc - ga) + u.x * u.y * (ga - gb - gc + gd)
        + du * vec2f(vb - va + u.y * k, vc - va + u.x * k);
    return vec3f(value, deriv);
}

/// 2D gradient noise.
/// @range about [-0.7, 0.7]
fn std_grad_noise2(p: vec2f) -> f32 {
    return std_grad_noise2_d(p).x;
}

fn std_lattice_grad_dot3(cell: vec3f, corner: vec3f, f: vec3f) -> f32 {
    let g = std_hash33(cell + corner) * 2.0 - 1.0;
    return dot(g, f - corner);
}

/// 3D gradient noise.
/// @range about [-1, 1]
fn std_grad_noise3(p: vec3f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = std_quintic_fade3(f);
    let n000 = std_lattice_grad_dot3(i, vec3f(0.0, 0.0, 0.0), f);
    let n100 = std_lattice_grad_dot3(i, vec3f(1.0, 0.0, 0.0), f);
    let n010 = std_lattice_grad_dot3(i, vec3f(0.0, 1.0, 0.0), f);
    let n110 = std_lattice_grad_dot3(i, vec3f(1.0, 1.0, 0.0), f);
    let n001 = std_lattice_grad_dot3(i, vec3f(0.0, 0.0, 1.0), f);
    let n101 = std_lattice_grad_dot3(i, vec3f(1.0, 0.0, 1.0), f);
    let n011 = std_lattice_grad_dot3(i, vec3f(0.0, 1.0, 1.0), f);
    let n111 = std_lattice_grad_dot3(i, vec3f(1.0, 1.0, 1.0), f);
    let x00 = mix(n000, n100, u.x);
    let x10 = mix(n010, n110, u.x);
    let x01 = mix(n001, n101, u.x);
    let x11 = mix(n011, n111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

/// 2D fBm over gradient noise; each octave is rotated to hide lattice alignment.
/// @range about [-1, 1]
fn std_fbm2(p_in: vec2f, octaves: i32, lacunarity: f32, gain: f32) -> f32 {
    let rot = mat2x2f(0.8, 0.6, -0.6, 0.8);
    var p = p_in;
    var sum = 0.0;
    var amp = 1.0;
    var norm = 0.0;
    let n = clamp(octaves, 0, STD_FBM_MAX_OCTAVES);
    for (var i = 0; i < STD_FBM_MAX_OCTAVES; i = i + 1) {
        if (i >= n) { break; }
        sum = sum + amp * std_grad_noise2(p);
        norm = norm + amp;
        amp = amp * gain;
        p = lacunarity * (rot * p) + vec2f(17.13, -3.71);
    }
    return 1.4 * sum / max(norm, 1e-8);
}

/// 3D fBm over gradient noise.
/// @range about [-1, 1]
fn std_fbm3(p_in: vec3f, octaves: i32, lacunarity: f32, gain: f32) -> f32 {
    let rot = mat3x3f(vec3f(0.00, 0.80, 0.60), vec3f(-0.80, 0.36, -0.48), vec3f(-0.60, -0.48, 0.64));
    var p = p_in;
    var sum = 0.0;
    var amp = 1.0;
    var norm = 0.0;
    let n = clamp(octaves, 0, STD_FBM_MAX_OCTAVES);
    for (var i = 0; i < STD_FBM_MAX_OCTAVES; i = i + 1) {
        if (i >= n) { break; }
        sum = sum + amp * std_grad_noise3(p);
        norm = norm + amp;
        amp = amp * gain;
        p = lacunarity * (rot * p) + vec3f(17.13, -3.71, 5.29);
    }
    return sum / max(norm, 1e-8);
}

/// Ridged multifractal: inverted |noise| creates sharp crests; each octave is weighted by the previous.
/// @range about [0, 1]
fn std_ridged_fbm2(p_in: vec2f, octaves: i32) -> f32 {
    let rot = mat2x2f(0.8, 0.6, -0.6, 0.8);
    var p = p_in;
    var sum = 0.0;
    var amp = 0.5;
    var weight = 1.0;
    var norm = 0.0;
    let n = clamp(octaves, 0, STD_FBM_MAX_OCTAVES);
    for (var i = 0; i < STD_FBM_MAX_OCTAVES; i = i + 1) {
        if (i >= n) { break; }
        var v = 1.0 - abs(std_grad_noise2(p) * 1.4);
        v = v * v;
        sum = sum + amp * v * weight;
        norm = norm + amp;
        weight = clamp(v * 2.0, 0.0, 1.0);
        amp = amp * 0.5;
        p = 2.01 * (rot * p) + vec2f(17.13, -3.71);
    }
    return sum / max(norm, 1e-8);
}

/// Billowy multifractal: |noise| per octave makes puffy rounded lobes split by sharp creases.
/// @range [0, 1]
fn std_billow_fbm2(p_in: vec2f, octaves: i32) -> f32 {
    let rot = mat2x2f(0.8, 0.6, -0.6, 0.8);
    var p = p_in;
    var sum = 0.0;
    var amp = 0.5;
    var weight = 1.0;
    var norm = 0.0;
    let n = clamp(octaves, 0, STD_FBM_MAX_OCTAVES);
    for (var i = 0; i < STD_FBM_MAX_OCTAVES; i = i + 1) {
        if (i >= n) { break; }
        var v = abs(std_grad_noise2(p) * 1.4);
        v = v * (2.0 - v);
        sum = sum + amp * v * weight;
        norm = norm + amp;
        weight = clamp(v * 1.5, 0.0, 1.0);
        amp = amp * 0.5;
        p = 2.01 * (rot * p) + vec2f(17.13, -3.71);
    }
    return sum / max(norm, 1e-8);
}

/// Two-level domain-warped fBm: f(p + s*r), r = fbm(p + s*q), q = fbm(p).
/// @range about [-1, 1]
fn std_warped_fbm2(p: vec2f, strength: f32, octaves: i32) -> f32 {
    let q = vec2f(
        std_fbm2(p, octaves, 2.01, 0.5),
        std_fbm2(p + vec2f(3.1, 7.4), octaves, 2.01, 0.5),
    );
    let r = vec2f(
        std_fbm2(p + strength * q + vec2f(9.7, 2.6), octaves, 2.01, 0.5),
        std_fbm2(p + strength * q + vec2f(6.3, 1.9), octaves, 2.01, 0.5),
    );
    return std_fbm2(p + strength * r, octaves, 2.01, 0.5);
}

/// Cellular Voronoi noise: returns vec4(f1_dist, f2_dist, nearest_cell_x, nearest_cell_y).
/// `jitter` in [0,1] (0 = regular grid). Searches the 3x3 neighbourhood.
/// @range f1_dist in [0, ~1.2]
fn std_voronoi2(p: vec2f, jitter: f32) -> vec4f {
    let ip = floor(p);
    let fp = p - ip;
    var f1 = 8.0;
    var f2 = 8.0;
    var nearest = vec2f(0.0);
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let g = vec2f(f32(i), f32(j));
            let r = g + jitter * std_hash22(ip + g) - fp;
            let d = dot(r, r);
            if (d < f1) {
                f2 = f1;
                f1 = d;
                nearest = ip + g;
            } else if (d < f2) {
                f2 = d;
            }
        }
    }
    return vec4f(sqrt(f1), sqrt(f2), nearest.x, nearest.y);
}

/// Exact distance to Voronoi cell borders plus the nearest cell: returns
/// vec3(edge_distance, nearest_cell_x, nearest_cell_y). True border distance, constant line width.
/// @range edge_distance in [0, ~1]
fn std_voronoi_border2(p: vec2f, jitter: f32) -> vec3f {
    let ip = floor(p);
    let fp = p - ip;
    var md = 8.0;
    var mg = vec2f(0.0);
    var mr = vec2f(0.0);
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let g = vec2f(f32(i), f32(j));
            let r = g + jitter * std_hash22(ip + g) - fp;
            let d = dot(r, r);
            if (d < md) {
                md = d;
                mr = r;
                mg = g;
            }
        }
    }
    md = 8.0;
    for (var j = -2; j <= 2; j = j + 1) {
        for (var i = -2; i <= 2; i = i + 1) {
            let g = mg + vec2f(f32(i), f32(j));
            let r = g + jitter * std_hash22(ip + g) - fp;
            let diff = mr - r;
            if (dot(diff, diff) > 1e-5) {
                let dr = r - mr;
                let len = length(dr);
                if (len > 1e-6) {
                    md = min(md, dot(0.5 * (mr + r), dr / len));
                }
            }
        }
    }
    let cell = ip + mg;
    return vec3f(md, cell.x, cell.y);
}

/// Divergence-free 2D flow field: the curl of scalar gradient noise.
/// @range about [-1, 1]^2
fn std_curl_noise2(p: vec2f) -> vec2f {
    let n = std_grad_noise2_d(p);
    return vec2f(n.z, -n.y);
}
