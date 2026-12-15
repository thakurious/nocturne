// particles.wgsl: procedural particle sprites. OWNER: particles/FX engineer. Drawn AFTER the TAA resolve, in
// pre-exposed HDR (docs/WAVE3.md section 7, docs/WAVE2.md section 4: every HDR write multiplies by G.exposure.x).
//
// Families (CPU side: passes/particles.rs):
//  * SOFT LAYER, `fs_volume`: kind Smoke, shape 0. Smoke, dust and the fire body. Each sprite is a noise-eroded
//    sphere IMPOSTOR, not a disc: a 3D noise volume (RGBA8: R = billowy Perlin-Worley, GBA = its gradient, built on the
//    CPU at start-up, see `build_noise`) is sampled on the sphere's surface at three scales, which gives (a) a ragged,
//    cauliflower silhouette that thins out with the particle's age, (b) a real bump normal from the stored gradient,
//    (c) a self-shadow tap towards the sun. Lighting = wrap-lambert key light + HG forward scatter through thin
//    edges + ambient cube + the cluster point lights (explosion glow lights the smoke) + sun shadow tap for large
//    puffs; hot puffs add blackbody emission (white-yellow core, orange, deep red, then black soot). The layer is
//    rendered at HALF resolution into its own premultiplied target and composited with a depth-aware upsample
//    (`fs_composite`): the puffs are low frequency and overlap heavily, so this is where the fill-rate goes.
//  * FULL RESOLUTION, `fs_main`: stretched streaks (sparks, tracers, beams), additive glows / flashes / rings, and
//    solid debris chips (kind Smoke, shape 2, premultiplied alpha).
//
// Sprites are positioned with the UNJITTERED matrix (we draw into the resolved TAA image) and depth-tested against the
// jittered prepass depth with a SOFT comparison in linear view distance: the sphere impostor knows its chord, so a
// puff that sinks into the ground fades over the chord length instead of cutting a hard line.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "shadow_sampling.wgsl"

struct FxParams {
    target_size: vec4f,      // w, h, 1/w, 1/h of the surface being drawn into (post-TAA)
    depth_scale: vec4f,      // xy = G.render_size.xy / target_size.xy
    soft_size: vec4f,        // w, h, 1/w, 1/h of the half-resolution soft layer
    soft_depth_scale: vec4f, // xy = G.render_size.xy / soft_size.xy, w = number of fx lights
    lights: array<vec4f, 16>, // 8 x (xyz position, w radius), (rgb colour * intensity)
}
@group(3) @binding(0) var<uniform> FX: FxParams;

struct ParticleGpu {
    pos_size: vec4f,         // xyz world pos, w world-space diameter
    color: vec4f,            // linear rgba (albedo for lit sprites, emissive radiance in knits for unlit ones)
    axis_len: vec4f,         // xyz stretch axis (world, unit), w stretch length (m) / chip aspect
    rot_soft_kind_shape: vec4f, // x rotation (rad), y softness (m, 0 = hard), z kind (0 smoke,1 additive,2 stretched), w shape|lit (bit7)
    seed_misc: vec4f,        // x seed (24 bit), y life fraction, z heat 0..1, w density scale
}
@group(3) @binding(1) var<storage, read> particles_buf: array<ParticleGpu>;
@group(3) @binding(2) var noise3: texture_3d<f32>;
@group(3) @binding(3) var noise_samp: sampler;
@group(3) @binding(4) var soft_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) local: vec2f,
    @location(1) color: vec4f,
    @location(2) world: vec3f,
    @location(3) misc: vec4f, // x kind, y shape|lit, z softness, w seed
    @location(4) view_dist: f32,
    @location(5) size: f32,
    @location(6) life: vec4f, // x age fraction, y heat, z density, w rotation
    @location(7) sun_vis: f32,  // per-sprite key-light shadow tap (large puffs), evaluated once per vertex
}

const CORNERS = array<vec2f, 4>(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0), vec2f(1.0, 1.0));
const QUAD_IDX = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u);

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> VsOut {
    let p = particles_buf[iid];
    let kind = u32(p.rot_soft_kind_shape.z + 0.5);
    let shape = u32(p.rot_soft_kind_shape.w + 0.5) & 0x7Fu;
    let c = CORNERS[QUAD_IDX[vid % 6u]];
    let pos = p.pos_size.xyz;
    let size = p.pos_size.w;
    let right = normalize(G.inv_view[0].xyz);
    let up = normalize(G.inv_view[1].xyz);
    var world: vec3f;
    var thin = 1.0;
    if (kind == 2u) {
        // Stretched: a ribbon along the world-space axis, camera-facing width.
        let axis = normalize(p.axis_len.xyz);
        let to_cam = G.camera_pos.xyz - pos;
        var side = cross(axis, to_cam);
        let sl = dot(side, side);
        side = select(right, normalize(side), sl > 1e-8);
        let half_len = max(p.axis_len.w, size) * 0.5;
        // Thin-line anti-aliasing: a ribbon narrower than a few pixels would break into dashes (a 15 mm laser beam
        // seen at 40 m is a fraction of a pixel wide). Never draw it narrower than MIN_PX pixels at this vertex's
        // distance; dim it by the same factor instead, so the beam keeps its energy and stays continuous.
        let centre = pos + axis * (c.y * half_len);
        let dist = max(dot(centre - G.camera_pos.xyz, G.camera_fwd.xyz), 0.05);
        let px_world = 2.0 * dist / (G.proj[1][1] * G.render_size.y);
        let width = max(size, 2.0 * px_world);
        thin = size / width;
        world = centre + side * (c.x * width * 0.5);
    } else {
        let rot = p.rot_soft_kind_shape.x;
        let cr = cos(rot);
        let sr = sin(rot);
        var cc = c;
        var aspect = 1.0;
        if (shape == 2u && p.axis_len.w > 1.0) {
            aspect = p.axis_len.w;
        }
        let rc = vec2f(cc.x * aspect * cr - cc.y * sr, cc.x * aspect * sr + cc.y * cr);
        var half = size * 0.5;
        if (kind == 1u) {
            // Flashes and glows never cover more than ~34% of the screen height (fill-rate and photosensitivity).
            let dc = max(dot(pos - G.camera_pos.xyz, G.camera_fwd.xyz), 0.1);
            half = min(half, 0.34 * dc * G.camera_fwd.w * 2.0);
        }
        if (shape != 0u) {
            // Tiny sprites (chips, glints) never fall below ~1.2 px; dim by the lost area instead.
            let dist = max(dot(pos - G.camera_pos.xyz, G.camera_fwd.xyz), 0.05);
            let px_world = 2.0 * dist / (G.proj[1][1] * G.render_size.y);
            let minh = 1.2 * px_world;
            if (half < minh) {
                thin = (half * half) / (minh * minh);
                half = minh;
            }
        }
        world = pos + (right * rc.x + up * rc.y) * half;
    }
    var o: VsOut;
    o.pos = G.view_proj_nj * vec4f(world, 1.0);
    o.local = c;
    // Sub-pixel sprites keep their energy: additive ones dim, solid (premultiplied) ones turn translucent.
    o.color = select(vec4f(p.color.rgb * thin, p.color.a), vec4f(p.color.rgb, p.color.a * thin), kind == 0u);
    o.world = world;
    o.misc = vec4f(f32(kind), p.rot_soft_kind_shape.w, p.rot_soft_kind_shape.y, p.seed_misc.x);
    o.view_dist = dot(pos - G.camera_pos.xyz, G.camera_fwd.xyz);
    o.size = size;
    o.life = vec4f(p.seed_misc.y, p.seed_misc.z, p.seed_misc.w, p.rot_soft_kind_shape.x);
    o.sun_vis = 1.0;
    return o;
}

// ------------------------------------------------------------------------------------------------ helpers

// Cheap key-light visibility for soft puffs: ONE hardware-PCF tap in the first cascade that contains the point (no
// receiver normal bias, a generous depth bias: a puff is a volume, not a surface) times the cloud shadow. The full
// `sun_shadow` (9-tap PCF, cascade cross-fades) was the single most expensive thing in the soft layer.
fn fx_sun_shadow(world: vec3f) -> f32 {
    let count = u32(shadow.params.x);
    var vis = 1.0;
    for (var i = 0u; i < count; i = i + 1u) {
        let c = shadow_coords(i, world);
        if (layer_edge_distance(c) - 3.5 * shadow.params.y <= 0.0) {
            continue;
        }
        // 0.45 m depth bias: a puff is a volume sitting on the ground; a tight bias makes it speckle against the
        // ground's own shadow-map texels (blocks of shadow acne across dust close to the floor).
        vis = shadow_tap(c.xy, i, c.z + (shadow.texel[i] + 0.45) * shadow.depth_scale[i]);
        break;
    }
    return vis * cloud_shadow(world);
}

fn fx_h1(n: f32) -> f32 {
    return f32(hash_u32(u32(n))) * (1.0 / 4294967296.0);
}
fn fx_h2(seed: f32, k: f32) -> f32 {
    return f32(hash_u32(u32(seed) * 747796405u + u32(k) * 2891336453u + 1013904223u)) * (1.0 / 4294967296.0);
}
fn fx_hash(p: vec2f) -> f32 {
    return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453123);
}
fn fx_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let a = fx_hash(i);
    let b = fx_hash(i + vec2f(1.0, 0.0));
    let c = fx_hash(i + vec2f(0.0, 1.0));
    let d = fx_hash(i + vec2f(1.0, 1.0));
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Noise volume: R = billowy noise 0..1, GBA = gradient per texel packed as 0.5 + d * GRAD_K.
const GRAD_K: f32 = 3.0;
const NOISE_N: f32 = 64.0;
fn nzg(p: vec3f) -> vec4f {
    let t = textureSampleLevel(noise3, noise_samp, p, 0.0);
    return vec4f(t.x, (t.yzw - 0.5) * (NOISE_N / GRAD_K));
}

// Blackbody-ish colour of a hot body, linear RGB, chromaticity only (max component 1). Tanner Helland's fit of the
// Planckian locus, 1000 K to 6500 K; the sRGB curve of the fit is undone so the result is linear.
fn blackbody(T: f32) -> vec3f {
    let t = clamp(T, 1000.0, 6500.0) / 100.0;
    let g = clamp((99.4708 * log(t) - 161.1196) / 255.0, 0.0, 1.0);
    let b = select(clamp((138.5177 * log(t - 10.0) - 305.0448) / 255.0, 0.0, 1.0), 0.0, t <= 19.0);
    return pow(vec3f(1.0, g, b), vec3f(2.2));
}

// Fire emission by temperature parameter h (0 cold/soot .. 1 white-yellow core): radiance in knits.
//   h 1.0 -> 3300 K, h 0.6 -> 2000 K (orange), h 0.3 -> 1250 K (deep red), below ~0.12 -> nothing (black soot).
// Intensity follows (T / 1800)^4 (Stefan-Boltzmann), so the core is far brighter than the red fringe.
fn fire_emission(h: f32) -> vec3f {
    let hh = clamp(h, 0.0, 1.3);
    let T = mix(650.0, 3300.0, clamp(hh, 0.0, 1.0)) + max(hh - 1.0, 0.0) * 1500.0;
    let lum = 28.0 * pow(T / 1800.0, 4.0) * smoothstep(0.10, 0.34, hh);
    return blackbody(T) * lum;
}

fn fx_ambient(n: vec3f) -> vec3f {
    let s = n * n;
    var amb = s.x * select(G.ambient_cube[1].xyz, G.ambient_cube[0].xyz, n.x > 0.0);
    amb += s.y * select(G.ambient_cube[3].xyz, G.ambient_cube[2].xyz, n.y > 0.0);
    amb += s.z * select(G.ambient_cube[5].xyz, G.ambient_cube[4].xyz, n.z > 0.0);
    return amb;
}

// The strongest nearby point lights (FX.lights), wrap diffuse, no shadows. Same windowing as local_lights.wgsl. These
// are given to the shader directly: through the cluster grid (60 px tiles, shared index lists) bright smoke showed
// tile-sized blocks.
fn fx_local_lights(world: vec3f, n: vec3f) -> vec3f {
    var sum = vec3f(0.0);
    let count = min(u32(FX.soft_depth_scale.w + 0.5), 8u);
    for (var i = 0u; i < count; i = i + 1u) {
        let pr = FX.lights[2u * i];
        let to_light = pr.xyz - world;
        let d2 = dot(to_light, to_light);
        let r = pr.w;
        if (d2 >= r * r) { continue; }
        let dist = sqrt(d2);
        let ldir = to_light / max(dist, 1e-4);
        let x = clamp(dist / r, 0.0, 1.0);
        let w = 1.0 - x * x * x * x;
        // Softened inverse square: a puff is a VOLUME, so a light inside or next to it must not blow up.
        let atten = w * w / max(d2, 0.6);
        let wrap = clamp((dot(n, ldir) + 0.55) / 1.55, 0.0, 1.0);
        sum += FX.lights[2u * i + 1u].xyz * atten * wrap;
    }
    return sum;
}

fn hg_rel(c: f32, g: f32) -> f32 {
    // Henyey-Greenstein relative to isotropic (isotropic = 1).
    return (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * c, 1.5);
}

// Linear view distance of the scene at a target pixel; the NEAREST of the 2x2 block of prepass texels covered by
// the pixel when the target is coarser than the depth buffer (half-res layer), so a puff never paints over a
// foreground silhouette.
fn scene_dist_block(target_px: vec2f, scale: vec2f) -> f32 {
    let base = vec2i(floor(target_px * scale));
    let hi = vec2i(i32(G.render_size.x) - 1, i32(G.render_size.y) - 1);
    let step = max(i32(ceil(scale.x)) - 1, 1); // corners of the block this texel covers (1 for half res, 3 for quarter)
    var best = 1.0e9;
    for (var j = 0; j < 2; j++) {
        for (var i = 0; i < 2; i++) {
            let dd = textureLoad(prepass_depth, clamp(base + vec2i(i, j) * step, vec2i(0), hi), 0);
            best = min(best, linearize_depth(dd));
        }
    }
    return best;
}

// ------------------------------------------------------------------------------------------------ soft layer

struct Field {
    d: f32,       // signed density: > 0 inside the eroded puff
    g: vec2f,     // d(d)/d(q) screen-plane gradient
    detail: f32,  // 0..1 turbulence value (drives flame flicker)
}

// The puff's density field at the point of its unit sphere that lies over `q` (puff-frame screen coordinates).
fn puff_field(q: vec2f, off: vec3f, boil: f32, erosion: f32, px_across: f32) -> Field {
    let r2 = dot(q, q);
    let z = sqrt(max(1.0 - r2, 0.0));
    let P = vec3f(q.x * 0.5, q.y * 0.5 - boil, z * 0.5) + off;
    let a = nzg(P);
    // Octave weights from the size (in soft-layer pixels) of that octave's noise features: one noise texel of the base
    // octave is `px_across / 64 / 2` pixels, features are ~4 texels; an octave whose features are narrower than ~4 px
    // aliases at this resolution, so it fades out (smoothly) instead of turning into blocky pixel noise.
    let f1 = 0.0625 * px_across;
    let ob = smoothstep(3.0, 6.5, f1 / 2.07);
    let oc = smoothstep(3.0, 6.5, f1 / 4.31);
    var b = vec4f(0.45, 0.0, 0.0, 0.0);
    var c = vec4f(0.45, 0.0, 0.0, 0.0);
    if (ob > 0.01) {
        b = nzg(P * 2.07 + vec3f(3.7, 1.3, 8.1));
    }
    if (oc > 0.01) {
        c = nzg(P * 4.31 + vec3f(9.1, 5.5, 2.2));
    }
    // Silhouette warp: the gradient of the coarse noise is a smooth vector field; pushing the radius with it makes
    // the outline lopsided and lumpy instead of a circle.
    let warp = a.yz * 0.085 + b.yz * 0.035 * ob;
    // Octave weights fade the finest detail out when the puff is only a few pixels across (no shimmer).
    let wb = 0.22 * ob;
    let wc = 0.09 * oc;
    let wa = 0.54;
    let wsum = wa + wb + wc;
    let detail = (a.x * wa + b.x * wb + c.x * wc) / wsum;
    let gdet = (a.yz * wa + b.yz * 2.07 * wb + c.yz * 4.31 * wc) * 0.5 / wsum;
    let r = length(q + warp);
    let fall = 1.0 - r;
    var f: Field;
    f.d = fall * 1.25 + (detail - 0.5) * 1.25 - erosion;
    f.g = -q / max(r, 0.02) * 1.25 + gdet * 1.25;
    f.detail = detail;
    return f;
}

// One-tap version of the field (coarsest octave only): the self-shadow lookup towards the sun.
fn puff_field_lo(q: vec2f, off: vec3f, boil: f32, erosion: f32) -> f32 {
    let r2 = dot(q, q);
    let z = sqrt(max(1.0 - r2, 0.0));
    let a = textureSampleLevel(noise3, noise_samp, vec3f(q.x * 0.5, q.y * 0.5 - boil, z * 0.5) + off, 0.0).x;
    return (1.0 - sqrt(r2)) * 1.25 + (a - 0.5) * 1.25 - erosion;
}

@fragment
fn fs_volume(in: VsOut) -> @location(0) vec4f {
    let seed = in.misc.w;
    let age = in.life.x;
    let heat = in.life.y;
    let dens = in.life.z;
    let rot = in.life.w;
    let q = in.local;
    let r2 = dot(q, q);
    if (r2 >= 1.0) {
        discard;
    }
    let R_w = in.size * 0.5;
    let target_px = floor(in.pos.xy);

    // ---- density field: eroded, animated noise sphere
    let off = vec3f(fx_h2(seed, 1.0), fx_h2(seed, 2.0), fx_h2(seed, 3.0)) * 4.0;
    let boil = age * 0.9;
    let erosion = age * age * 0.30 + age * 0.10;
    // Pixels across the puff decides how many octaves survive.
    let dist_c = max(in.view_dist, 0.1);
    let px_across = in.size / (2.0 * dist_c / (G.proj[1][1] * G.render_size.y)) * (FX.soft_size.x * FX.target_size.z); // soft layer pixels across
    let f = puff_field(q, off, boil, erosion, px_across);
    // Window: the sprite quad ends at r = 1, so everything is forced to zero before it.
    let win = smoothstep(1.0, 0.78, sqrt(r2));
    let cov = smoothstep(-0.12, 0.78, f.d) * win;
    if (cov <= 0.004) {
        discard;
    }

    // ---- soft depth along the sphere's chord
    let z = sqrt(max(1.0 - r2, 0.0));
    let front = in.view_dist - z * R_w;
    let chord = max(2.0 * z * R_w, 0.02);
    let scene_d = scene_dist_block(target_px, FX.soft_depth_scale.xy);
    let vis = clamp((scene_d - front) / chord, 0.0, 1.0);
    if (vis <= 0.003) {
        discard;
    }
    let depth_fade = vis * vis * (3.0 - 2.0 * vis);
    // Near-camera fade: flying through a puff never hard-clips, and a puff right at the lens thins out.
    let near_fade = clamp((front - G.camera_pos.w * 2.0 - 0.05) / max(0.3, 0.5 * R_w), 0.0, 1.0);

    // ---- vectors in the camera frame (the quad is rotated by `rot`, local coords are in the puff frame)
    let cr = cos(rot);
    let sr = sin(rot);
    let cam_right = normalize(G.inv_view[0].xyz);
    let cam_up = normalize(G.inv_view[1].xyz);
    let right = cam_right * cr + cam_up * sr;
    let up = -cam_right * sr + cam_up * cr;
    let to_cam = normalize(G.camera_pos.xyz - in.world);
    let sun = G.sun_dir.xyz;

    // ---- normal: the sphere, bent by the noise gradient (a surface that leans away from denser parts)
    let sph = vec3f(q.x, q.y, z);
    var nn = normalize(sph + vec3f(-f.g * 0.24, 0.0));
    nn = normalize(vec3f(nn.xy, max(nn.z, 0.05)));
    // Flatten the sphere a little towards the camera: a fully spherical normal gives translucent puffs a dark outline
    // and a bright centre (a bubble); smoke should look thick in the middle and thin at the edge.
    let n = normalize(mix(to_cam, right * nn.x + up * nn.y + to_cam * nn.z, 0.7));

    // ---- key light, with a self-shadow tap: is there denser puff between this point and the sun?
    let lc = vec2f(dot(sun, right), dot(sun, up));
    let q2 = q + lc * 0.34;
    let d2 = puff_field_lo(q2, off, boil, erosion);
    let self_sh = clamp(1.0 - (d2 - f.d) * 1.6, 0.32, 1.0);
    var sun_vis = 1.0;
    if (in.size > 0.9) {
        sun_vis = fx_sun_shadow(in.world);
    }
    let ndl = dot(n, sun);
    let wrap = 0.5;
    let diff = clamp((ndl + wrap) / (1.0 + wrap), 0.0, 1.0);
    let thin = 1.0 - clamp(f.d / 0.7, 0.0, 1.0);
    let cosv = dot(-to_cam, sun);
    let phase = hg_rel(cosv, 0.55);
    let albedo = in.color.rgb;
    let sun_rad = G.sun_illum.xyz * (1.0 / PI);
    var direct = sun_rad * (diff * self_sh + 0.16 * phase * thin * thin) * sun_vis;

    // ---- ambient with a darker core (cheap multiple-scattering stand-in) and local lights (flash, fireball)
    let core_occ = mix(1.0, 0.55, clamp(f.d, 0.0, 1.0));
    let amb = fx_ambient(n) * (1.0 / PI) * core_occ;
    let loc = fx_local_lights(in.world, n) * (1.0 / PI);
    var rgb = albedo * (direct + amb + loc);

    // ---- fire: emission by temperature, hotter where the puff is dense, flickering with the turbulence
    if (heat > 0.001) {
        // Hot only where the puff is dense and the turbulence peaks; elsewhere it is already black soot.
        let core = clamp(f.d * 0.9 + (f.detail - 0.45) * 1.5 + 0.12, 0.0, 1.0);
        let hl = heat * (0.18 + 0.95 * smoothstep(0.12, 0.85, core));
        rgb += fire_emission(hl);
    }

    var alpha = clamp(cov * in.color.a * dens, 0.0, 1.0) * depth_fade * near_fade;
    // Emission is not occluded by the soot in front of it as strongly: keep a floor on opacity where it glows.
    rgb = max(rgb, vec3f(0.0)) * G.exposure.x;
    return vec4f(rgb * alpha, alpha);
}

// ------------------------------------------------------------------------------------------------ full-res shapes

// Streak (tracer / arcing spark): gaussian width falloff, bright head (local.y = +1), tapering tail.
fn streak_shape(local: vec2f, seed: f32) -> f32 {
    let w = exp(-local.x * local.x * 3.2);
    let along = smoothstep(-1.0, 0.85, local.y);
    let head = 1.0 + 1.6 * smoothstep(0.55, 1.0, local.y);
    let cap = smoothstep(1.0, 0.8, abs(local.y));
    return w * mix(0.12, 1.0, along * along) * head * cap;
}

// Hot dot / glow: tight bright core and a soft windowed halo.
fn glow_shape(local: vec2f) -> f32 {
    let r = length(local);
    let core = exp(-r * r * 9.0);
    let halo = (1.0 - smoothstep(0.5, 1.0, r)) * 0.18 / (1.0 + r * r * 14.0);
    return core + halo;
}

// Irregular flash: a handful of random lobes, a hot core, ragged edge. Never a symmetric star sprite.
fn flash_shape(local: vec2f, seed_in: f32) -> f32 {
    let seed = seed_in;
    let sn = seed_in - 1024.0 * floor(seed_in / 1024.0);
    let r = length(local);
    if (r >= 1.0) { return 0.0; }
    let a = atan2(local.y, local.x);
    var lobes = 0.0;
    for (var i = 0u; i < 7u; i = i + 1u) {
        let ang = fx_h2(seed, f32(i) + 10.0) * 6.2831853;
        let w = 0.3 + 0.7 * fx_h2(seed, f32(i) + 40.0);
        let sharp = 10.0 + 40.0 * fx_h2(seed, f32(i) + 70.0);
        lobes += w * pow(max(cos(a - ang), 0.0), sharp);
    }
    let rag = 0.82 + 0.36 * fx_noise(vec2f(a * 3.0 + sn, r * 5.0 + sn));
    let edge = (0.16 + 0.84 * clamp(lobes, 0.0, 1.0)) * rag;
    let body = 1.0 - smoothstep(edge * 0.55, edge, r);
    let core = exp(-r * r * 26.0);
    return clamp(body * (1.0 - 0.45 * r) + core, 0.0, 1.5);
}

fn ring_shape(local: vec2f) -> f32 {
    let r = length(local);
    let w = 0.12;
    let x = (r - 0.86) / w;
    return exp(-x * x) * (1.0 - smoothstep(0.95, 1.0, r));
}

// Debris chip: an irregular, slightly spiky fragment (7 sectors with random radii), never a regular polygon.
fn chip_cover(local: vec2f, seed: f32) -> f32 {
    let r = length(local);
    let a = atan2(local.y, local.x) + 3.14159265;
    let f = a * (7.0 / 6.2831853);
    let i0 = floor(f);
    let t = f - i0;
    let r0 = 0.42 + 0.58 * fx_h2(seed, i0 + 3.0);
    let r1 = 0.42 + 0.58 * fx_h2(seed, select(i0 + 4.0, 3.0, i0 > 5.5));
    let rad = mix(r0, r1, t * t * (3.0 - 2.0 * t)) * (0.78 + 0.2 * fx_noise(vec2f(a * 2.0, seed * 0.01)));
    return 1.0 - smoothstep(rad - 0.12, rad + 0.04, r);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let kind = u32(in.misc.x + 0.5);
    let shape_lit = u32(in.misc.y + 0.5);
    let shape = shape_lit & 0x7Fu;
    let lit = (shape_lit & 0x80u) != 0u;
    let softness = in.misc.z;
    let seed = in.misc.w;

    var coverage = 1.0;
    if (kind == 2u) {
        coverage = streak_shape(in.local, seed);
    } else if (shape == 1u || (kind == 1u && shape == 0u)) {
        coverage = glow_shape(in.local);
    } else if (shape == 3u) {
        coverage = flash_shape(in.local, seed);
    } else if (shape == 4u) {
        coverage = ring_shape(in.local);
    } else {
        coverage = chip_cover(in.local, seed);
    }
    if (coverage <= 0.002) {
        discard;
    }

    let target_px = in.pos.xy;
    let depth_px = clamp(vec2i(target_px * FX.depth_scale.xy), vec2i(0), vec2i(i32(G.render_size.x) - 1, i32(G.render_size.y) - 1));
    let scene_dist = linearize_depth(textureLoad(prepass_depth, depth_px, 0));
    let soft = max(softness, 0.04);
    let occl = clamp((scene_dist - in.view_dist) / soft + 0.5, 0.0, 1.0);
    if (occl <= 0.002) {
        discard;
    }
    let near_fade = clamp((in.view_dist - G.camera_pos.w * 2.0) / 0.35, 0.0, 1.0);

    var rgb = in.color.rgb;
    if (lit) {
        // Solid chip: a faceted normal from the seed, tumbling with the sprite rotation.
        let cr = cos(in.life.w);
        let sr = sin(in.life.w);
        let cam_right = normalize(G.inv_view[0].xyz);
        let cam_up = normalize(G.inv_view[1].xyz);
        let to_cam = normalize(G.camera_pos.xyz - in.world);
        let nl = normalize(vec3f(fx_h2(seed, 5.0) - 0.5, fx_h2(seed, 6.0) - 0.5, 0.35 + 0.65 * fx_h2(seed, 7.0)) * vec3f(1.6, 1.6, 1.0));
        let nx = nl.x * cr - nl.y * sr;
        let ny = nl.x * sr + nl.y * cr;
        let n = normalize(cam_right * nx + cam_up * ny + to_cam * nl.z);
        let sun = G.sun_dir.xyz;
        let diff = clamp((dot(n, sun) + 0.25) / 1.25, 0.0, 1.0);
        let loc = fx_local_lights(in.world, n) * (1.0 / PI);
        let direct = G.sun_illum.xyz * (1.0 / PI) * diff;
        let amb = fx_ambient(n) * (1.0 / PI);
        let facet = 0.78 + 0.34 * fx_h2(seed, 9.0);
        rgb = in.color.rgb * facet * (direct + amb + loc);
        if (in.life.y > 0.001) {
            rgb += fire_emission(in.life.y);
        }
    }
    rgb = max(rgb, vec3f(0.0)) * G.exposure.x; // pre-exposure (docs/WAVE2.md section 4)
    var alpha = coverage * occl * near_fade;
    if (shape == 3u && kind == 1u) {
        // Flashes are white-yellow only in the hot core and orange at the ragged edge (a flat white card reads as paper).
        rgb *= mix(vec3f(1.0, 0.42, 0.14), vec3f(1.0, 0.93, 0.8), smoothstep(0.15, 0.85, coverage));
    }
    if (kind == 0u) {
        // Premultiplied alpha (solid chips): colour * alpha, alpha = the sprite's own opacity as well.
        alpha = clamp(alpha * in.color.a, 0.0, 1.0);
        return vec4f(rgb * alpha, alpha);
    }
    // Additive family: the sprite's colour is energy; coverage and fades scale it (a hard colour with soft alpha
    // is what made earlier sparks read as solid rectangles).
    return vec4f(rgb * alpha * in.color.a, 0.0);
}

// ------------------------------------------------------------------------------------------------ composite

struct FsOut {
    @builtin(position) pos: vec4f,
}
@vertex
fn vs_full(@builtin(vertex_index) vid: u32) -> FsOut {
    var o: FsOut;
    let uv = vec2f(f32((vid << 1u) & 2u), f32(vid & 2u));
    o.pos = vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

// Depth-aware upsample of the half-resolution soft layer: each of the four nearest soft texels is weighted by how
// well the depth it was rendered against matches the depth of THIS full-resolution pixel.
@fragment
fn fs_composite(in: FsOut) -> @location(0) vec4f {
    let p = in.pos.xy;
    // Scene depth of THIS pixel and its screen-space gradient (taken before any discard: derivatives need uniform
    // control flow). The gradient tells a receding ground plane (smooth, no weighting needed) from a real silhouette.
    let depth_px = clamp(vec2i(p * FX.depth_scale.xy), vec2i(0), vec2i(i32(G.render_size.x) - 1, i32(G.render_size.y) - 1));
    let dz = linearize_depth(textureLoad(prepass_depth, depth_px, 0));
    let grad = abs(dpdx(dz)) + abs(dpdy(dz));
    let hc = p * (FX.soft_size.xy * FX.target_size.zw) - 0.5;
    let base = vec2i(floor(hc));
    let fr = hc - floor(hc);
    let hi = vec2i(i32(FX.soft_size.x) - 1, i32(FX.soft_size.y) - 1);
    var tx: array<vec4f, 4>;
    var any_cov = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2i(k & 1, k >> 1);
        tx[k] = textureLoad(soft_tex, clamp(base + o, vec2i(0), hi), 0);
        any_cov += tx[k].a;
    }
    if (any_cov <= 0.0005) {
        discard;
    }
    // Depth tolerance: a block of soft-layer pixels spans `scale` pixels, over which a sloping surface changes depth
    // by about grad * scale; only steps beyond that (capped at 10 percent) count as a silhouette.
    let scale = max(FX.soft_depth_scale.x, 1.0);
    let tol = min(grad * scale * 1.6, 0.10 * dz) + 0.02 * dz;
    var acc = vec4f(0.0);
    var wsum = 0.0;
    var plain = vec4f(0.0);
    for (var k = 0; k < 4; k++) {
        let o = vec2i(k & 1, k >> 1);
        let bil = select(1.0 - fr.x, fr.x, o.x == 1) * select(1.0 - fr.y, fr.y, o.y == 1);
        plain += tx[k] * bil;
        let tp = vec2f(clamp(base + o, vec2i(0), hi));
        let zi = scene_dist_block(tp, FX.soft_depth_scale.xy);
        // Asymmetric: a texel whose block saw geometry FARTHER than this pixel's surface would leak smoke over a
        // foreground edge (penalised hard); one that saw NEARER geometry merely under-fills a little (mild).
        let over = max(zi - dz - tol, 0.0) / max(dz, 0.25);
        let under = max(dz - zi - tol, 0.0) / max(dz, 0.25);
        let w = bil / ((0.1 + over * 18.0) * (1.0 + under * 1.5));
        acc += tx[k] * w;
        wsum += w;
    }
    let r = acc / max(wsum, 1e-6);
    return select(r, plain, wsum <= 1e-6);
}
