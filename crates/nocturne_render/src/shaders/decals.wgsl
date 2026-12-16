// decals.wgsl: bullet holes, scorch marks, plasma burns projected onto the opaque scene by depth reconstruction.
// OWNER: particles/FX engineer. Drawn AFTER the TAA resolve, before particle sprites (README passes/particles.rs
// TODO: "decals first, they modify albedo of the opaque surfaces"). No G-buffer albedo exists at this stage, so a
// decal can only MODULATE the already-lit colour underneath (darken concrete, brighten a bare-metal rim) — that is
// exactly what we want: the same decal reads correctly lit by day and by night because it is riding on whatever
// radiance is already there, not painting an unlit colour over it.
//
// Mechanism: rasterise the decal's own unit-cube projector box (both faces, no depth test — we do not know its
// true footprint depth), reconstruct the REAL surface point under each covered pixel from the prepass depth
// (group 1 binding 10), transform it into the projector's local [-0.5,0.5]^3 space and discard outside the box,
// and reject by surface normal (group 3's normal/roughness target) so the pattern does not smear around corners.
#include "common.wgsl"
#include "lighting_bindings.wgsl"

@group(3) @binding(0) var normal_rough_tex: texture_2d<f32>;
struct FxParams {
    target_size: vec4f,
    depth_scale: vec4f, // xy = G.render_size.xy / target_size.xy
}
@group(3) @binding(1) var<uniform> FX: FxParams;

struct DecalGpu {
    transform: mat4x4f,     // local [-0.5,0.5]^3 -> world
    inv_transform: mat4x4f, // world -> local
    color: vec4f,
    kind_fade_seed_surf: vec4f, // x kind (0 hole,1 scorch,2 plasma), y fade 0..1, z seed, w surface (nocturne_core::SurfaceKind as u32)
}
@group(3) @binding(2) var<storage, read> decals_buf: array<DecalGpu>;
@group(3) @binding(3) var dn_tex: texture_2d<f32>;
@group(3) @binding(4) var dn_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) inv0: vec4f,
    @location(1) inv1: vec4f,
    @location(2) inv2: vec4f,
    @location(3) inv3: vec4f,
    @location(4) proj_dir: vec3f,
    @location(5) misc: vec4f, // kind, fade, seed, surface
    @location(6) color: vec4f,
}

const CUBE_POS = array<vec3f, 8>(
    vec3f(-0.5, -0.5, -0.5), vec3f(0.5, -0.5, -0.5), vec3f(0.5, 0.5, -0.5), vec3f(-0.5, 0.5, -0.5),
    vec3f(-0.5, -0.5, 0.5), vec3f(0.5, -0.5, 0.5), vec3f(0.5, 0.5, 0.5), vec3f(-0.5, 0.5, 0.5),
);
const CUBE_IDX = array<u32, 36>(
    0u, 1u, 2u, 2u, 3u, 0u,
    5u, 4u, 7u, 7u, 6u, 5u,
    4u, 0u, 3u, 3u, 7u, 4u,
    1u, 5u, 6u, 6u, 2u, 1u,
    3u, 2u, 6u, 6u, 7u, 3u,
    4u, 5u, 1u, 1u, 0u, 4u,
);

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> VsOut {
    let d = decals_buf[iid];
    let local = CUBE_POS[CUBE_IDX[vid % 36u]];
    let world = (d.transform * vec4f(local, 1.0)).xyz;
    var o: VsOut;
    o.pos = G.view_proj_nj * vec4f(world, 1.0);
    o.inv0 = d.inv_transform[0];
    o.inv1 = d.inv_transform[1];
    o.inv2 = d.inv_transform[2];
    o.inv3 = d.inv_transform[3];
    o.proj_dir = normalize(-d.transform[2].xyz);
    o.misc = d.kind_fade_seed_surf;
    o.color = d.color;
    return o;
}

fn dc_hash1(n: f32) -> f32 {
    return f32(hash_u32(u32(abs(n) * 1000.0) + 7u)) * (1.0 / 4294967296.0);
}
// Value noise from the baked tileable texture (32 cells per tile; see passes/decals.rs `build_decal_noise`).
fn dc_noise(p: vec2f) -> f32 {
    return textureSampleLevel(dn_tex, dn_samp, p * (1.0 / 32.0), 0.0).g;
}
fn dc_fbm(p: vec2f, oct: i32) -> f32 {
    var v = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < oct; i++) {
        v += amp * dc_noise(q);
        q = q * 2.05 + vec2f(3.1, 7.4);
        amp *= 0.55;
    }
    return v;
}
// Smoothstep that is well defined for either edge order (WGSL's is undefined when edge0 >= edge1).
fn ss(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}
// Periodic noise on the angle (no seam at +-pi): value noise sampled around a circle.
fn dc_ang(a: f32, freq: f32, r: f32, seed: f32) -> f32 {
    return dc_noise(vec2f(cos(a), sin(a)) * freq + vec2f(seed * 7.3 + r, seed * 3.1 - r));
}
// Hairline cracks: n rays from the centre with random angle and length; 1 on a crack, 0 elsewhere.
fn dc_cracks(p: vec2f, seed: f32, n: i32, width: f32) -> f32 {
    let r = length(p);
    var c = 0.0;
    for (var i = 0; i < n; i++) {
        let a = dc_hash1(seed * 13.0 + f32(i) * 5.7) * 6.2831853;
        let len = 0.55 + 0.45 * dc_hash1(seed * 7.0 + f32(i) * 3.3);
        let dir = vec2f(cos(a), sin(a));
        let along = dot(p, dir);
        // wobble the ray a little so it is not a ruler line
        let wob = (dc_noise(vec2f(along * 9.0 + f32(i) * 4.0, seed)) - 0.5) * 0.06;
        let d = abs(dot(p, vec2f(-dir.y, dir.x)) + wob);
        let w = width * (1.0 - 0.7 * clamp(along / len, 0.0, 1.0));
        c = max(c, ss(w, w * 0.25, d) * ss(len, len * 0.55, along) * ss(0.0, 0.1, along));
    }
    return c;
}

// rgb = multiplier on the scene colour already there (1 = unchanged), a = coverage. `surface` is nocturne_core::SurfaceKind.
// `uv` is the decal's LOCAL xy (the projector box, [-0.5,0.5] per axis); p = uv * 2 is [-1,1] and every pattern
// reaches zero coverage by |p| = 0.95. Everything MODULATES the lit surface (no G-buffer albedo exists at this stage),
// so a decal reads right at noon, at golden hour and in moonlight alike.
fn decal_pattern(kind: u32, surface: u32, uv: vec2f, seed_raw: f32) -> vec4f {
    // The CPU seed is a full 32-bit hash: far too large to use as a noise offset (float spacing there is thousands,
    // so fract() is always 0 and every noise degenerates to a constant). Reduce it to a small random offset.
    let seed = dc_hash1(seed_raw * 0.000123) * 20.0;
    let p = uv * 2.0;
    let r = length(p);
    if (r >= 0.97) {
        return vec4f(1.0, 1.0, 1.0, 0.0);
    }
    let ang = atan2(p.y, p.x);
    let ragged = dc_ang(ang, 2.2, 0.0, seed);          // 0..1 around the circle
    let fine = dc_noise(p * 26.0 + seed * 11.0);       // speckle
    if (kind == 0u) {
        if (surface == 3u) {
            // Metal: a small dark puncture, a narrow burr of bare metal, a faint heat tint around it.
            let hole = ss(0.17 + 0.05 * ragged, 0.07, r);
            let rimr = 0.27 + 0.07 * ragged;
            let rim = ss(0.10, rimr - 0.04, r) * ss(rimr + 0.08, rimr, r);
            let heat = ss(0.65, 0.14, r) * (0.65 + 0.35 * dc_fbm(p * 5.0 + seed, 3));
            let scratch = dc_cracks(p, seed, 3, 0.03) * ss(0.7, 0.2, r);
            var m = vec3f(1.0);
            m = mix(m, vec3f(0.80, 0.72, 0.66), heat * 0.6);            // blued / brown temper stain
            m = mix(m, m * vec3f(1.22, 1.20, 1.17), rim * 0.8);         // the bare-metal burr, only slightly lighter
            m = mix(m, m * 1.1, scratch * 0.5);
            m = mix(m, vec3f(0.04), hole);                               // the hole itself
            let cov = max(max(hole, rim * 0.8), heat * 0.6);
            return vec4f(m, clamp(cov + scratch * 0.25, 0.0, 1.0));
        } else if (surface == 4u) {
            // Wood: a dark hole with pale torn fibres streaking out along the grain (local Y).
            let hole = ss(0.2, 0.07, r);
            let grain = dc_noise(vec2f(p.x * 22.0 + seed * 9.0, p.y * 3.0));
            let torn = ss(0.45, 0.8, grain) * ss(0.95, 0.15, abs(p.x) * 2.2 + abs(p.y) * 0.6);
            var m = mix(vec3f(1.0), vec3f(1.35, 1.18, 0.9), torn * 0.8);
            m = mix(m, vec3f(0.12, 0.09, 0.07), hole);
            return vec4f(m, clamp(max(hole, torn * 0.8) * ss(0.95, 0.5, r), 0.0, 1.0));
        } else if (surface == 0u) {
            // Sand: a soft shallow pit with a darker, damper floor and a faint raised lip.
            let pit = ss(0.55 + 0.1 * ragged, 0.1, r);
            let lip = ss(0.4, 0.62, r) * ss(0.85, 0.62, r);
            var m = vec3f(1.0);
            m = mix(m, vec3f(0.62, 0.57, 0.5), pit * 0.85);
            m = mix(m, vec3f(1.08), lip * 0.4);
            return vec4f(m, clamp(max(pit * 0.8, lip * 0.4), 0.0, 1.0));
        } else {
            // Concrete / rock: a shallow, pale, chipped crater with a dark centre and fine radial cracks.
            let edge = 0.50 + 0.22 * ragged + 0.06 * (fine - 0.5);
            let chip = ss(edge, edge * 0.5, r);                 // the spalled area
            let bright = chip * (0.65 + 0.35 * dc_fbm(p * 7.0 + seed, 3));
            let core = ss(0.20 + 0.04 * ragged, 0.05, r);       // the dark centre
            let cracks = dc_cracks(p, seed, 6, 0.045);
            let dust = ss(0.9, 0.35, r) * (0.5 + 0.5 * fine) * 0.2;    // fine pale dust speckle around it
            var m = vec3f(1.0);
            m = mix(m, vec3f(1.20, 1.17, 1.12), clamp(bright + dust, 0.0, 1.0) * 0.55);
            m = mix(m, vec3f(0.50, 0.48, 0.46), cracks * 0.7);
            m = mix(m, vec3f(0.14, 0.13, 0.12), core);
            let cov = max(max(chip * 0.9, core), max(cracks * 0.85, dust));
            return vec4f(m, clamp(cov, 0.0, 1.0));
        }
    } else if (kind == 2u) {
        // Plasma burn: a dark vitrified centre, a hot rim that has just started to cool, charred halo.
        let core = ss(0.3 + 0.05 * ragged, 0.08, r);
        let rim = ss(0.15, 0.32, r) * ss(0.6, 0.34, r);
        let halo = ss(0.9, 0.3, r) * (0.6 + 0.4 * dc_fbm(p * 4.0 + seed, 3));
        var m = vec3f(1.0);
        m = mix(m, vec3f(0.35, 0.33, 0.32), halo * 0.7);
        m = mix(m, vec3f(1.3, 1.5, 1.5), rim * 0.4);
        m = mix(m, vec3f(0.05, 0.06, 0.07), core);
        return vec4f(m, clamp(max(halo * 0.75, core), 0.0, 1.0));
    }
    // Scorch: an irregular soot stain, darkest in the middle, with streaks radiating outwards. Persistent.
    let n1 = dc_ang(ang, 1.4, 0.0, seed);
    let n2 = dc_ang(ang, 3.6, r * 1.5, seed + 2.0);
    let R0 = 0.54 + 0.26 * n1 + 0.10 * (n2 - 0.5);                      // ragged edge of the dense stain
    let streak = pow(dc_ang(ang, 9.0, r * 2.5, seed + 5.0), 2.2);       // radial tongues of soot
    let reach = R0 + 0.34 * streak * ss(0.95, 0.4, r);                  // streaks push the stain outwards
    let mott = 0.65 + 0.35 * dc_fbm(p * 5.0 + vec2f(seed * 3.0, -seed), 4);
    let dens = ss(reach, 0.0, r) * mott;
    let core = ss(R0 * 0.8, 0.0, r);
    // soot is nearly black at the centre, brown-black on the thin fringe, with sparse bare-concrete flecks
    var m = mix(vec3f(1.0), vec3f(0.30, 0.26, 0.23), clamp(dens * 1.2, 0.0, 1.0));
    m = mix(m, vec3f(0.065, 0.06, 0.057), core * mott);
    let fleck = ss(0.78, 0.9, dc_noise(p * 21.0 + seed * 5.0));
    m = mix(m, vec3f(1.0), fleck * 0.35 * (1.0 - core));
    // a faint wide halo of scorched concrete around the dense stain
    let halo = ss(0.95, 0.30, r) * 0.30 * mott;
    m = mix(m, vec3f(0.5, 0.45, 0.41), halo * (1.0 - clamp(dens, 0.0, 1.0)));
    let cov = clamp(max(dens * 1.15, halo), 0.0, 1.0) * ss(0.97, 0.78, r);
    return vec4f(m, cov);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let target_px = vec2i(i32(in.pos.x), i32(in.pos.y));
    let depth_px = clamp(vec2i(vec2f(target_px) * FX.depth_scale.xy), vec2i(0), vec2i(i32(G.render_size.x) - 1, i32(G.render_size.y) - 1));
    let d = textureLoad(prepass_depth, depth_px, 0);
    let linear_z = linearize_depth(d);
    let tan_y = G.camera_fwd.w;
    let tan_x = tan_y * G.render_size.x / max(G.render_size.y, 1.0);
    let ndc = vec2f((f32(target_px.x) + 0.5) * FX.target_size.z * 2.0 - 1.0, 1.0 - (f32(target_px.y) + 0.5) * FX.target_size.w * 2.0);
    let view_pos = vec3f(ndc.x * tan_x, ndc.y * tan_y, -1.0) * linear_z;
    let world = G.camera_pos.xyz + (G.inv_view * vec4f(view_pos, 0.0)).xyz;

    let inv = mat4x4f(in.inv0, in.inv1, in.inv2, in.inv3);
    let local = (inv * vec4f(world, 1.0)).xyz;
    if (any(abs(local) > vec3f(0.5))) {
        discard;
    }
    let n = textureLoad(normal_rough_tex, depth_px, 0).xyz;
    let align = dot(n, -in.proj_dir);
    if (align < 0.12) {
        discard;
    }
    let normal_fade = smoothstep(0.12, 0.35, align);

    let kind = u32(in.misc.x + 0.5);
    let fade = in.misc.y;
    let seed = in.misc.z;
    let surface = u32(in.misc.w + 0.5);
    let p = decal_pattern(kind, surface, local.xy, seed);
    let alpha = p.a * fade * normal_fade * in.color.a;
    if (alpha <= 0.003) {
        discard;
    }
    // Multiplicative blend (pipeline: color = Dst * src + Dst * OneMinusSrcAlpha), so the decal genuinely
    // modulates whatever radiance is already there instead of alpha-blending a flat grey/white value over it —
    // the earlier straight-alpha version read as a bright white speck even on an unlit night surface, because
    // blending a ~1.0-ish multiplier value AS A COLOUR over a near-black destination is still visibly bright.
    // Premultiplying alpha into rgb here is what makes `result = dst*(p.rgb*alpha) + dst*(1-alpha)` work out to
    // `dst*(1 + alpha*(p.rgb-1))`, i.e. a lerp between "unchanged" and "multiplied by the pattern".
    return vec4f(p.rgb * in.color.rgb * alpha, alpha);
}
