// shadow_sampling.wgsl: key-light (sun / moon) visibility. OWNER: lighting. Resources: passes/shadows.rs.
// Requires lighting_bindings.wgsl and cloud_shadow.wgsl.
//
// Layers: near cascades 0..count-1 (stable, sphere-fitted) and one whole-level "world" layer that catches
// everything beyond them. Depth is reverse-Z orthographic; the comparison sampler is GreaterEqual, so a lookup
// returns 1 where (reference >= stored), i.e. the receiver is at least as close to the light as the nearest caster.
//
// Filtering: the optimised bilinear-tap PCF kernels described by Castano ("Shadow Mapping Summary"): a 5x5 texel
// footprint from 9 comparison taps on near cascades, 3x3 from 4 taps on far layers.
#include "cloud_shadow.wgsl"

// World -> (uv, reverse-Z depth) in a layer's map. `slot` indexes shadow.view_proj (4 = world layer).
fn shadow_coords(slot: u32, p: vec3f) -> vec3f {
    let c = shadow.view_proj[slot] * vec4f(p, 1.0);
    return vec3f(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5, c.z);
}

fn shadow_tap(uv: vec2f, tex_layer: u32, ref_depth: f32) -> f32 {
    return textureSampleCompareLevel(shadow_map, shadow_samp, uv, tex_layer, ref_depth);
}

// 3x3 footprint, 4 taps.
fn pcf3(uv: vec2f, tex_layer: u32, ref_depth: f32) -> f32 {
    let inv = shadow.params.y;
    let t = uv / inv;
    var base = floor(t + 0.5);
    let s = t.x + 0.5 - base.x;
    let q = t.y + 0.5 - base.y;
    base = (base - 0.5) * inv;
    let uw = vec2f(3.0 - 2.0 * s, 1.0 + 2.0 * s);
    let vw = vec2f(3.0 - 2.0 * q, 1.0 + 2.0 * q);
    let u = vec2f((2.0 - s) / uw.x - 1.0, s / uw.y + 1.0) * inv;
    let v = vec2f((2.0 - q) / vw.x - 1.0, q / vw.y + 1.0) * inv;
    var sum = uw.x * vw.x * shadow_tap(base + vec2f(u.x, v.x), tex_layer, ref_depth);
    sum += uw.y * vw.x * shadow_tap(base + vec2f(u.y, v.x), tex_layer, ref_depth);
    sum += uw.x * vw.y * shadow_tap(base + vec2f(u.x, v.y), tex_layer, ref_depth);
    sum += uw.y * vw.y * shadow_tap(base + vec2f(u.y, v.y), tex_layer, ref_depth);
    return sum / 16.0;
}

// 5x5 footprint, 9 taps.
fn pcf5(uv: vec2f, tex_layer: u32, ref_depth: f32) -> f32 {
    let inv = shadow.params.y;
    let t = uv / inv;
    var base = floor(t + 0.5);
    let s = t.x + 0.5 - base.x;
    let q = t.y + 0.5 - base.y;
    base = (base - 0.5) * inv;
    let uw = vec3f(4.0 - 3.0 * s, 7.0, 1.0 + 3.0 * s);
    let vw = vec3f(4.0 - 3.0 * q, 7.0, 1.0 + 3.0 * q);
    let u = vec3f((3.0 - 2.0 * s) / uw.x - 2.0, (3.0 + s) / uw.y, s / uw.z + 2.0) * inv;
    let v = vec3f((3.0 - 2.0 * q) / vw.x - 2.0, (3.0 + q) / vw.y, q / vw.z + 2.0) * inv;
    var sum = 0.0;
    for (var j = 0; j < 3; j = j + 1) {
        for (var i = 0; i < 3; i = i + 1) {
            sum += uw[i] * vw[j] * shadow_tap(base + vec2f(u[i], v[j]), tex_layer, ref_depth);
        }
    }
    return sum / 144.0;
}

// Receiver-side bias. At golden hour the ground sees the sun at a grazing angle, where a constant depth bias either
// leaves acne or detaches shadows from their casters. Instead the lookup point is pushed off the surface along its
// geometric normal by an amount tied to this layer's texel size (more as the surface turns away from the light), plus
// a small depth nudge toward the light in world units.
fn shadow_bias_point(p: vec3f, ng: vec3f, ndl: f32, texel: f32) -> vec3f {
    let grazing = 1.0 - clamp(ndl, 0.0, 1.0);
    return p + ng * texel * (1.2 + 2.6 * grazing);
}

fn sample_layer(slot: u32, tex_layer: u32, p: vec3f, ng: vec3f, ndl: f32, texel: f32, depth_scale: f32, wide: bool) -> f32 {
    let c = shadow_coords(slot, shadow_bias_point(p, ng, ndl, texel));
    let ref_depth = c.z + (texel * 1.0 + 0.012) * depth_scale;
    if (wide) {
        return pcf5(c.xy, tex_layer, ref_depth);
    }
    return pcf3(c.xy, tex_layer, ref_depth);
}

// Distance (in uv) from the nearest edge of the layer; negative when outside. `c` from shadow_coords.
fn layer_edge_distance(c: vec3f) -> f32 {
    let e = min(c.xy, vec2f(1.0) - c.xy);
    let d = min(e.x, e.y);
    return select(-1.0, d, c.z > 0.0 && c.z < 1.0);
}

// Key-light visibility in [0,1] (1 = fully lit) for a surface point.
//   world_pos    : world-space position
//   world_normal : geometric (unperturbed) world normal, unit
//   view_depth   : distance along the camera forward axis in metres
fn sun_shadow(world_pos: vec3f, world_normal: vec3f, view_depth: f32) -> f32 {
    let clouds = cloud_shadow(world_pos);
    let count = u32(shadow.params.x);
    if (count == 0u) {
        return clouds;
    }
    let ndl = dot(world_normal, G.sun_dir.xyz);
    // Surfaces facing away from the light are dark by the BRDF already; skip the lookups.
    if (ndl <= -0.05) {
        return 0.0;
    }
    // Margin so the widest kernel never reads across a layer edge.
    let margin = 3.5 * shadow.params.y;
    let band = 0.06;

    // Pick the first (sharpest) cascade whose map contains the point.
    var vis = 1.0;
    var found = false;
    for (var i = 0u; i < count; i = i + 1u) {
        let texel = shadow.texel[i];
        let c = shadow_coords(i, shadow_bias_point(world_pos, world_normal, ndl, texel));
        let edge = layer_edge_distance(c) - margin;
        if (edge <= 0.0) {
            continue;
        }
        vis = sample_layer(i, i, world_pos, world_normal, ndl, texel, shadow.depth_scale[i], i < 2u);
        // Cross-fade into the next layer near this one's border so the resolution change is not a visible line.
        if (edge < band) {
            var next = 1.0;
            if (i + 1u < count) {
                next = sample_layer(i + 1u, i + 1u, world_pos, world_normal, ndl, shadow.texel[i + 1u], shadow.depth_scale[i + 1u], false);
            } else if (shadow.params.w > 0.5) {
                next = sample_layer(4u, count, world_pos, world_normal, ndl, shadow.world.x, shadow.world.y, false);
            }
            vis = mix(next, vis, smoothstep(0.0, band, edge));
        }
        found = true;
        break;
    }
    if (!found && shadow.params.w > 0.5) {
        // Beyond the near cascades: the whole-level layer.
        let c = shadow_coords(4u, shadow_bias_point(world_pos, world_normal, ndl, shadow.world.x));
        if (layer_edge_distance(c) - margin > 0.0) {
            vis = sample_layer(4u, count, world_pos, world_normal, ndl, shadow.world.x, shadow.world.y, false);
        }
    }
    return vis * clouds;
}

// Debug: colour of the shadow layer that serves a point (cascade 0 red, 1 green, 2 blue, 3 yellow, world layer magenta, none white).
fn shadow_layer_tint(world_pos: vec3f, world_normal: vec3f) -> vec3f {
    let count = u32(shadow.params.x);
    let margin = 3.5 * shadow.params.y;
    let ndl = dot(world_normal, G.sun_dir.xyz);
    for (var i = 0u; i < count; i = i + 1u) {
        let c = shadow_coords(i, shadow_bias_point(world_pos, world_normal, ndl, shadow.texel[i]));
        if (layer_edge_distance(c) - margin > 0.0) {
            if (i == 0u) { return vec3f(1.0, 0.35, 0.35); }
            if (i == 1u) { return vec3f(0.35, 1.0, 0.35); }
            if (i == 2u) { return vec3f(0.4, 0.5, 1.0); }
            return vec3f(1.0, 1.0, 0.3);
        }
    }
    if (count > 0u && shadow.params.w > 0.5) { return vec3f(1.0, 0.35, 1.0); }
    return vec3f(1.0);
}

// Local shadow atlas (passes/shadows.rs): 4x4 grid of 512x512 tiles in one 2048x2048 depth texture.
const LOCAL_ATLAS_GRID: u32 = 4u;
const LOCAL_TILE_RES: f32 = 512.0;

// One comparison tap inside a local atlas tile. uv01 is tile-local [0,1]^2 (y down).
fn local_shadow_tap(tile: u32, uv01: vec2f, ref_depth: f32, tile_scale: f32) -> f32 {
    let ox = f32(tile % LOCAL_ATLAS_GRID) * tile_scale;
    let oy = f32(tile / LOCAL_ATLAS_GRID) * tile_scale;
    let uv_atlas = vec2f(ox, oy) + clamp(uv01, vec2f(0.0), vec2f(1.0)) * tile_scale;
    return textureSampleCompareLevel(local_shadow_atlas, shadow_samp, uv_atlas, ref_depth);
}

// Clean 4-tap rotated PCF in tile space: the four comparison taps sample a hardware-bilinear depth
// footprint around the receiver, rotated per world cell so hard shadow edges never band.
fn local_pcf(tile: u32, uv01: vec2f, ref_depth: f32, tile_scale: f32, seed: vec2f) -> f32 {
    let h = fract(52.9829189 * fract(dot(floor(seed), vec2f(0.06711056, 0.00583715))));
    let ang = h * 1.5707963;
    let cs = cos(ang);
    let sn = sin(ang);
    let r = 0.85 / LOCAL_TILE_RES;
    let ox = vec2f(cs, sn) * r;
    let oy = vec2f(-sn, cs) * r;
    var sum = local_shadow_tap(tile, uv01 - ox - oy, ref_depth, tile_scale);
    sum += local_shadow_tap(tile, uv01 + ox - oy, ref_depth, tile_scale);
    sum += local_shadow_tap(tile, uv01 - ox + oy, ref_depth, tile_scale);
    sum += local_shadow_tap(tile, uv01 + ox + oy, ref_depth, tile_scale);
    return sum * 0.25;
}

// Convert a local tile clip position to a tile-local UV and check that it remains inside the tile margin.
// Returns vec3(uv01.x, uv01.y, valid) in the tile-local frame.
fn local_tile_uv(c: vec4f, margin: f32) -> vec3f {
    if (c.w <= 0.0) {
        return vec3f(0.0);
    }
    let ndc = c.xyz / c.w;
    let uv01 = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let ok = all(uv01 >= vec2f(margin)) && all(uv01 <= vec2f(1.0 - margin)) && ndc.z > 0.0 && ndc.z < 1.0;
    return vec3f(uv01, select(0.0, 1.0, ok));
}

// Visibility of a shadow-casting spot light at a surface point. `slot` = GpuLight.spot_params.y (base tile).
//   ng: geometric normal, ldir: unit vector from the surface to the lamp.
fn spot_shadow(slot: u32, world_pos: vec3f, ng: vec3f, ldir: vec3f) -> f32 {
    let sp = shadow.spot_params[slot];
    if (sp.x < 0.0) {
        return 1.0;
    }
    // Distance-proportional normal offset: a lamp's texels grow with distance from it.
    let c0 = shadow.spot_view_proj[slot] * vec4f(world_pos, 1.0);
    let dist = max(c0.w, 0.05);
    let texel = sp.z * dist;
    let grazing = 1.0 - clamp(dot(ng, ldir), 0.0, 1.0);
    let c = shadow.spot_view_proj[slot] * vec4f(world_pos + ng * texel * (1.0 + 2.2 * grazing), 1.0);
    if (c.w <= 0.0) {
        return 1.0;
    }
    let tile_uv = local_tile_uv(c, 2.0 / LOCAL_TILE_RES);
    if (tile_uv.z < 0.5) {
        return 1.0;
    }
    // World-space depth bias converted through the perspective depth slope k / z^2.
    let ref_depth = c.z / c.w + (texel * 1.2 + 0.01) * sp.w / (c.w * c.w);
    return local_pcf(u32(sp.x), tile_uv.xy, ref_depth, sp.y, world_pos.xz * 9.0);
}

// Visibility of a shadow-casting point light (six atlas tiles starting at `base_slot`). Selects the cube face
// whose axis dominates the direction from the light to the receiver, then runs the same 4-tap rotated PCF.
fn point_shadow(base_slot: u32, light_pos: vec3f, world_pos: vec3f, ng: vec3f, ldir: vec3f) -> f32 {
    let to_p = world_pos - light_pos;
    let dist = max(length(to_p), 0.05);
    let d = to_p / dist;
    let ad = abs(d);
    var face = 0u;
    if (ad.x >= ad.y && ad.x >= ad.z) {
        face = select(1u, 0u, d.x >= 0.0);
    } else if (ad.y >= ad.z) {
        face = select(3u, 2u, d.y >= 0.0);
    } else {
        face = select(5u, 4u, d.z >= 0.0);
    }
    let slot = base_slot + face;
    if (slot >= 16u) {
        return 1.0;
    }
    let sp = shadow.spot_params[slot];
    if (sp.x < 0.0) {
        return 1.0;
    }
    let texel = sp.z * dist;
    let grazing = 1.0 - clamp(dot(ng, ldir), 0.0, 1.0);
    let c = shadow.spot_view_proj[slot] * vec4f(world_pos + ng * texel * (1.0 + 2.2 * grazing), 1.0);
    let tile_uv = local_tile_uv(c, 2.0 / LOCAL_TILE_RES);
    if (tile_uv.z < 0.5) {
        return 1.0;
    }
    let ref_depth = c.z / c.w + (texel * 1.2 + 0.01) * sp.w / (c.w * c.w);
    return local_pcf(u32(sp.x), tile_uv.xy, ref_depth, sp.y, world_pos.xz * 9.0 + vec2f(f32(face) * 1.37, 0.0));
}

// ---------------------------------------------------------------------------------------------------------------
// Contact shadows: a short screen-space ray towards the key light against the prepass depth. It catches what the
// shadow maps are too coarse for (the dark line where a crate, a rock or a wheel meets the ground, small overhangs,
// bolts and ribs) so objects sit on the ground instead of floating above it.
// Quality (G.quality.y): 0 off, 1 = 6 steps, 2 = 8 steps, 3 = 12 steps. The caller has set LIGHT_FRAG.
// Not for viewmodel pixels (their depth is compressed) and not for anything that is not in the depth buffer.
fn contact_noise(p: vec2f) -> f32 {
    // Interleaved gradient noise, shifted every frame so TAA averages the dither away.
    let f = f32(G.params.x % 64u);
    let q = p + vec2f(5.588238, 5.588238) * f;
    return fract(52.9829189 * fract(0.06711056 * q.x + 0.00583715 * q.y));
}

// Shared short screen-space contact-shadow marcher towards a light direction `l` (unit, surface -> light).
// `reach` is the world-space ray length, `steps` the number of taps. The caller has set LIGHT_FRAG.
// Stepping in screen space between the projected endpoints avoids a per-step clip-space divide; the depth
// overlap test is evaluated in inverse-depth space (both reverse-Z depth and 1/view-z are linear along the
// projected segment), so six taps cost only two divides total.
fn contact_shadow_march(world_pos: vec3f, world_normal: vec3f, view_depth: f32, l: vec3f, reach: f32, steps: u32, lift_base: f32) -> f32 {
    let ndl = dot(world_normal, l);
    if (ndl <= 0.02 || view_depth > 48.0) {
        return 1.0;
    }
    // Start just off the surface (more at grazing light, where the surface itself would otherwise occlude).
    let lift = (lift_base + 0.0025 * view_depth) * (1.0 + 2.0 * (1.0 - ndl));
    let p0 = world_pos + world_normal * lift;
    let c0 = G.view_proj * vec4f(p0, 1.0);
    let c1 = G.view_proj * vec4f(p0 + l * reach, 1.0);
    let near = max(G.camera_pos.w, 1e-4);
    if (c0.w <= near || c1.w <= near) {
        return 1.0; // degenerate or the ray leaves through the near plane
    }
    let dims = G.render_size.xy;
    let inv_near = 1.0 / near;
    let s0 = vec2f(c0.x / c0.w * 0.5 + 0.5, 0.5 - c0.y / c0.w * 0.5) * dims;
    let s1 = vec2f(c1.x / c1.w * 0.5 + 0.5, 0.5 - c1.y / c1.w * 0.5) * dims;
    let inv_z0 = 1.0 / c0.w;
    let inv_z1 = 1.0 / c1.w;
    let jitter = contact_noise(LIGHT_FRAG.xy);
    var occ = 0.0;
    for (var i = 0u; i < steps; i = i + 1u) {
        let t = (f32(i) + jitter) / f32(steps);
        let px = mix(s0, s1, t);
        if (px.x < 0.0 || px.y < 0.0 || px.x >= dims.x || px.y >= dims.y) {
            break;
        }
        let scene_d = textureLoad(prepass_depth, vec2i(px), 0);
        let scene_inv_z = scene_d * inv_near; // 1 / scene view depth (reverse-Z depth = near / z)
        let ray_inv_z = mix(inv_z0, inv_z1, t); // 1 / ray view depth, linear in screen space
        let gap = scene_inv_z - ray_inv_z; // positive when the ray is behind the visible surface
        let ray_z = mix(c0.w, c1.w, t);
        // Occluded when the ray is behind the visible surface, but not so far behind that the surface is clearly a
        // different, nearer object with unknown thickness (the weapon, a post in front of a far wall).
        let thickness = 0.05 + reach * 0.6 + 0.01 * ray_z;
        let tolerance = 0.002 + 0.0012 * ray_z;
        let scale = scene_inv_z * ray_inv_z;
        if (gap > tolerance * scale && gap < thickness * scale) {
            // Hits near the start are the firmest; fade only the very last of the short reach to hide the hard
            // end of the ray without weakening the 3 cm contact seam.
            occ = 1.0 - smoothstep(0.88, 1.0, t);
            break;
        }
    }
    // Fade with distance and at grazing light, where the result is noise rather than information.
    let fade = (1.0 - smoothstep(28.8, 48.0, view_depth)) * smoothstep(0.02, 0.2, ndl);
    return 1.0 - occ * fade;
}

fn contact_shadow(world_pos: vec3f, world_normal: vec3f, view_depth: f32) -> f32 {
    let q = G.quality.y;
    let far = 48.0;
    if (q == 0u || view_depth > far) {
        return 1.0;
    }
    var steps = 6u;
    if (q == 2u) { steps = 8u; }
    if (q >= 3u) { steps = 12u; }
    // World-space reach: grows with distance so the ray always covers a useful number of pixels.
    let reach = clamp(view_depth * 0.035, 0.06, 0.75);
    return contact_shadow_march(world_pos, world_normal, view_depth, G.sun_dir.xyz, reach, steps, 0.004);
}

// Local-light contact shadow: a short 6-step screen-space ray (~0.35 m reach) towards the brightest local light,
// catching sub-texel contact seams (curbs, tires, crate bases) that the 512px local shadow tiles cannot resolve.
// Same quality gate as the sun contact shadow (G.quality.y == 0 = off). Caller has set LIGHT_FRAG.
fn local_contact_shadow(world_pos: vec3f, world_normal: vec3f, ldir: vec3f, view_depth: f32) -> f32 {
    if (G.quality.y == 0u || view_depth > 48.0) {
        return 1.0;
    }
    // When GTAO has data, pixels the AO pass sees as fully open cannot have a screen-space occluder within the
    // 0.35 m contact ray (AO radius is larger), so skip the 6-tap march there. With GTAO off the stub is 1x1 and
    // the march always runs, so contact shadows never depend on GTAO being enabled.
    let ao_dims = textureDimensions(ao_tex);
    if (ao_dims.x > 1u) {
        let ao_val = textureSampleLevel(ao_tex, lin_samp, LIGHT_FRAG.xy * G.render_size.zw, 0.0).a;
        if (ao_val > 0.97) { return 1.0; }
    }
    let reach = 0.35;
    return contact_shadow_march(world_pos, world_normal, view_depth, ldir, reach, 6u, 0.003);
}
