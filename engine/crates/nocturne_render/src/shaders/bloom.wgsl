// bloom.wgsl: physically-motivated bloom as a downsample / upsample pyramid (no threshold, energy preserving).
// OWNER: AO/temporal/post engineer. From docs/references/temporal-post-performance.md 3.4 (13-tap downsample, Karis-weighted first
// level, 3x3 tent upsample added into the next larger mip). Pre-exposed linear HDR in, same out.
//
//   fs_down_first : scene -> mip0 (half resolution), firefly-safe luma-weighted average
//   fs_down       : mip k-1 -> mip k, 13 bilinear taps
//   fs_up         : mip k+1 -> mip k, tent filter scaled by BLOOM_DECAY, ADDED onto the existing mip (blend state One/One)
// The composite (post.wgsl) divides by the sum of the decay series so the result is an average of the blurred copies
// (total energy = scene energy) and mixes it in with `strength`.
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

const BLOOM_DECAY: f32 = 0.7;
// Radiance fed into the pyramid is capped (pre-exposed units, mid grey ~0.18): a lamp or the sun still glows, but a source thousands of
// times brighter than its surroundings cannot turn the whole neighbourhood into veiling glare.
const BLOOM_INPUT_CAP: f32 = 80.0;   // weight of each coarser level relative to the one below it (keeps lamp halos from becoming haze)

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

fn fetch(uv: vec2f) -> vec3f {
    let c = textureSampleLevel(src, samp, uv, 0.0).rgb;
    return clamp(select(c, vec3f(0.0), c != c), vec3f(0.0), vec3f(60000.0));
}
fn fetch_capped(uv: vec2f) -> vec3f {
    let c = fetch(uv);
    let l = dot(c, vec3f(0.2126, 0.7152, 0.0722));
    return c * min(1.0, BLOOM_INPUT_CAP / max(l, 1e-6));   // scale (hue-preserving) rather than clamp per channel
}

fn luma(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn karis(c: vec3f) -> f32 {
    return 1.0 / (1.0 + luma(c));
}

@fragment
fn fs_down_first(in: VsOut) -> @location(0) vec4f {
    let t = 1.0 / vec2f(textureDimensions(src));
    let uv = in.uv;
    let a = fetch_capped(uv + t * vec2f(-2.0, -2.0));
    let b = fetch_capped(uv + t * vec2f(0.0, -2.0));
    let c = fetch_capped(uv + t * vec2f(2.0, -2.0));
    let d = fetch_capped(uv + t * vec2f(-2.0, 0.0));
    let e = fetch_capped(uv);
    let f = fetch_capped(uv + t * vec2f(2.0, 0.0));
    let g = fetch_capped(uv + t * vec2f(-2.0, 2.0));
    let h = fetch_capped(uv + t * vec2f(0.0, 2.0));
    let i = fetch_capped(uv + t * vec2f(2.0, 2.0));
    let j = fetch_capped(uv + t * vec2f(-1.0, -1.0));
    let k = fetch_capped(uv + t * vec2f(1.0, -1.0));
    let l = fetch_capped(uv + t * vec2f(-1.0, 1.0));
    let m = fetch_capped(uv + t * vec2f(1.0, 1.0));
    // five overlapping groups; each is weighted by 1 / (1 + luma) so a single hot texel cannot dominate the level
    let g0 = (a + b + d + e) * 0.25;
    let g1 = (b + c + e + f) * 0.25;
    let g2 = (d + e + g + h) * 0.25;
    let g3 = (e + f + h + i) * 0.25;
    let g4 = (j + k + l + m) * 0.25;
    let w0 = 0.125 * karis(g0);
    let w1 = 0.125 * karis(g1);
    let w2 = 0.125 * karis(g2);
    let w3 = 0.125 * karis(g3);
    let w4 = 0.5 * karis(g4);
    let r = (g0 * w0 + g1 * w1 + g2 * w2 + g3 * w3 + g4 * w4) / (w0 + w1 + w2 + w3 + w4);
    return vec4f(max(r, vec3f(0.0001)), 1.0);
}

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4f {
    let t = 1.0 / vec2f(textureDimensions(src));
    let uv = in.uv;
    let a = fetch(uv + t * vec2f(-2.0, -2.0));
    let b = fetch(uv + t * vec2f(0.0, -2.0));
    let c = fetch(uv + t * vec2f(2.0, -2.0));
    let d = fetch(uv + t * vec2f(-2.0, 0.0));
    let e = fetch(uv);
    let f = fetch(uv + t * vec2f(2.0, 0.0));
    let g = fetch(uv + t * vec2f(-2.0, 2.0));
    let h = fetch(uv + t * vec2f(0.0, 2.0));
    let i = fetch(uv + t * vec2f(2.0, 2.0));
    let j = fetch(uv + t * vec2f(-1.0, -1.0));
    let k = fetch(uv + t * vec2f(1.0, -1.0));
    let l = fetch(uv + t * vec2f(-1.0, 1.0));
    let m = fetch(uv + t * vec2f(1.0, 1.0));
    let r = e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;
    return vec4f(r, 1.0);
}

@fragment
fn fs_up(in: VsOut) -> @location(0) vec4f {
    let t = 1.0 / vec2f(textureDimensions(src));
    let uv = in.uv;
    let a = fetch(uv + t * vec2f(-1.0, -1.0));
    let b = fetch(uv + t * vec2f(0.0, -1.0));
    let c = fetch(uv + t * vec2f(1.0, -1.0));
    let d = fetch(uv + t * vec2f(-1.0, 0.0));
    let e = fetch(uv);
    let f = fetch(uv + t * vec2f(1.0, 0.0));
    let g = fetch(uv + t * vec2f(-1.0, 1.0));
    let h = fetch(uv + t * vec2f(0.0, 1.0));
    let i = fetch(uv + t * vec2f(1.0, 1.0));
    let r = (e * 4.0 + (b + d + f + h) * 2.0 + (a + c + g + i)) * (1.0 / 16.0);
    return vec4f(r * BLOOM_DECAY, 0.0);
}
