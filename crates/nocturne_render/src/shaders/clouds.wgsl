// clouds.wgsl: volumetric cumulus, Medium/High only (Low/Off stay cirrus-only, see sky.wgsl).
// OWNER: atmosphere engineer. docs/references/atmosphere-clouds-desert.md 3.3.
// cs_clouds: one compute dispatch per frame at a quality-scaled buffer (Medium = 1/3 render size, High =
// 1/2; reduced cost; temporal stability comes from the engine's existing TAA resolve, which runs AFTER this
// composites into scene_color (frame order step 8 clouds -> step 10 TAA) -- a per-frame IGN jitter on the
// march start plus TAA's own history accumulation stands in for a dedicated low-res history/EMA buffer (a
// deliberate scope cut from the brief's own temporal-reprojection scheme; see the final report).
// fs_clouds_composite: fullscreen triangle, bilinear-upsamples the low-res buffer onto scene_color, masked by
// full-resolution depth (clouds are always behind terrain) and the viewmodel's compressed depth range.
#ifdef KERNEL_CLOUDS_COMPUTE
#include "sky_common.wgsl"
#include "lib/hash_noise.wgsl"
#include "lib/color_fog.wgsl"

struct CloudUniform {
    inv_view_proj: mat4x4f,
    camera_pos_r: vec4f,     // xyz world camera (m), w = r_km
    sun_dir: vec4f,          // xyz towards the sun, w unused
    moon_dir: vec4f,
    sun_cloud_color: vec4f,  // E_sun at cloud altitude (klx), CPU-precomputed via atmosphere::sun_transmittance
    moon_cloud_color: vec4f,
    ambient_top: vec4f,
    ambient_bottom: vec4f,
    wind_time: vec4f,        // xy wind (m/s), z time (s), w coverage 0..1
    params: vec4f,           // x steps, y light_steps, z out_w, w out_h
    params2: vec4f,          // x night factor (1 night .. 0 day), y precipitation, zw unused
    horizon_glow: vec4f,     // xyz physical horizon-glow radiance, w elevation falloff (1/radians)
}

@group(0) @binding(0) var cloud_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(1) var shape_tex: texture_3d<f32>;
@group(0) @binding(2) var detail_tex: texture_3d<f32>;
@group(0) @binding(3) var weather_tex: texture_2d<f32>;
@group(0) @binding(4) var cloud_samp: sampler; // repeat, linear
@group(0) @binding(5) var<uniform> cu: CloudUniform;
@group(0) @binding(6) var cloud_depth: texture_depth_2d;

const H0_KM: f32 = 2.5;
const H1_KM: f32 = 4.2;
const SHAPE_TILE_KM: f32 = 6.0;
const DETAIL_TILE_KM: f32 = 0.6;
const SIGMA_T_PER_M: f32 = 0.07;

fn vertical_profile(h: f32) -> f32 {
    let bottom = smoothstep(0.0, 0.24, h);
    let top = smoothstep(0.0, 0.45, 1.0 - h);
    return bottom * top;
}

fn weather_sample(xz_km: vec2f) -> vec2f {
    let uv = xz_km / 40.0 + cu.wind_time.xy * cu.wind_time.z * 0.00002;
    return textureSampleLevel(weather_tex, cloud_samp, uv, 0.0).rg;
}

// Density model (3.3.3), simplified: coverage-remap, then erode the shape with the detail octaves.
fn cloud_density(p_km: vec3f, h: f32, dist_km: f32, cheap: bool) -> f32 {
    // sqrt-boosted coverage: both the weather field and the shape noise are themselves already sparse
    // composites (atmo_noise), so remapping against the raw `coverage` scalar directly left almost nothing
    // above the two thresholds at once (see the final report); softening the threshold keeps `coverage`
    // meaningful (0 => no clouds, 1 => overcast) while actually producing visible fair-weather puffs at the
    // scene's default 0.35.
    let coverage = clamp(sqrt(cu.wind_time.w) * 1.18, 0.0, 0.92);
    let w = weather_sample(p_km.xz);
    let cov_raw = w.x;
    // Overcast/storm boosts coverage so the cloud deck fills into thick billowing masses instead of staying
    // sparse fair-weather puffs; default fair-weather coverage (<= 0.62) is completely unchanged.
    let storm_boost = 1.0 + 1.55 * smoothstep(0.62, 0.88, cu.wind_time.w);
    let cov = clamp((cov_raw - (1.0 - coverage)) / max(coverage, 0.05) * storm_boost, 0.0, 1.0);
    let profile = vertical_profile(h);
    let dist_fade = 1.0 - smoothstep(18.0, 36.0, dist_km);
    let dim = profile * cov * dist_fade;
    if (dim <= 0.001) { return 0.0; }

    // Rotate the horizontal sampling axes off the wind/weather grid, then add a slow weather-driven domain
    // warp (~ +/-2.6 km at the 6 km shape tile) so the tile repetition never lines up into grazing-angle stripes.
    // The same warp is used by the cheap light-march density evaluations so shadowing stays consistent.
    let rot_xz = vec2f(p_km.x * 0.94 - p_km.z * 0.34, p_km.x * 0.34 + p_km.z * 0.94);
    let wind_skew = cu.wind_time.xy * 0.001 * h; // height-dependent wind shear (3.3.3)
    let wx = w.x - 0.5;
    let wy = w.y - 0.5;
    let warp = vec3f(wx * 1.05 + wy * 0.35, wy * 0.65 + wx * 0.25, -wy * 1.05 + wx * 0.35) * (0.55 + 0.65 * h);
    let shape_p = vec3f(rot_xz.x, p_km.y, rot_xz.y) / SHAPE_TILE_KM + vec3f(wind_skew.x, 0.0, wind_skew.y) + warp;
    let shape = textureSampleLevel(shape_tex, cloud_samp, shape_p, 0.0);
    // Multi-octave billowing: shape.r is the baked Perlin-Worley composite while shape.gba are the 4/8/16-cell
    // Worley bulb layers already present in the same fetch. Modulating the shape by a centred bulb field adds
    // lumpy cauliflower relief without a second fetch (the old single shape.r read looked like a flat stippled
    // ceiling at night/overcast).
    let bulb = clamp(shape.g * 0.58 + shape.b * 0.28 + shape.a * 0.14, 0.0, 1.0);
    let shape_r = clamp(shape.r * mix(0.70, 1.32, bulb), 0.0, 1.0);
    let d0_raw = clamp((shape_r - (1.0 - dim)) / max(dim, 0.1), 0.0, 1.0);
    // Night overcast: soften the density edge so thick storm puffs melt into the canopy instead of reading as hard polygons.
    let edge_soft = clamp(cu.params2.x, 0.0, 1.0) * smoothstep(0.65, 0.90, cu.wind_time.w);
    let d0 = mix(d0_raw, d0_raw * d0_raw * (3.0 - 2.0 * d0_raw), edge_soft);
    let detail_fade = 1.0 - smoothstep(5.0, 15.0, dist_km);
    if (d0 <= 0.0 || cheap || detail_fade <= 0.01) { return d0; }

    // Rotate + warp the detail tile too: the old axis-aligned 0.6 km lattice read as a repeating stippled
    // ceiling at mid distance. Erosion combines the Worley fBm with a billow term so pockets are rounded.
    let rot_d = vec2f(p_km.x * 0.82 - p_km.z * 0.57, p_km.x * 0.57 + p_km.z * 0.82);
    let detail_warp = vec3f(wx * 2.6, wy * 1.4, -wy * 2.6);
    let detail_p = vec3f(rot_d.x, p_km.y * 1.13, rot_d.y) / DETAIL_TILE_KM + vec3f(wind_skew.x, 0.0, wind_skew.y) * 2.0 + detail_warp;
    let detail = textureSampleLevel(detail_tex, cloud_samp, detail_p, 0.0);
    let detail_fbm = detail.r * 0.625 + detail.g * 0.25 + detail.b * 0.125;
    let billow = 1.0 - abs(detail.g * 2.0 - 1.0);
    let erosion = (detail_fbm * 0.74 + billow * 0.26) * (1.0 - h) * 0.20 * detail_fade * mix(1.0, 0.6, edge_soft);
    let d1 = clamp((d0 - erosion) / max(1.0 - erosion, 0.05), 0.0, 1.0);
    return d1;
}

// Light march toward the sun/moon: exponentially-growing steps (2 at Medium, 3 at High), cheap density only
// (shape, no detail).
fn light_transmittance(p_km: vec3f, dir: vec3f) -> f32 {
    var od = 0.0;
    let dists_km = array<f32, 3>(0.03, 0.12, 0.35);
    let n_steps = clamp(u32(cu.params.y), 1u, 3u);
    var prev = 0.0;
    for (var i = 0u; i < n_steps; i = i + 1u) {
        let t = dists_km[i];
        let seg = t - prev;
        prev = t;
        let pp = p_km + dir * t;
        let r = length(pp - vec3f(0.0, -R_GROUND_KM, 0.0));
        let h = clamp((r - R_GROUND_KM - H0_KM) / (H1_KM - H0_KM), 0.0, 1.0);
        od += cloud_density(pp, h, 0.0, true) * SIGMA_T_PER_M * 1000.0 * seg;
    }
    return exp(-od);
}

@compute @workgroup_size(8, 8, 1)
fn cs_clouds(@builtin(global_invocation_id) gid: vec3u) {
    let out_w = u32(cu.params.z);
    let out_h = u32(cu.params.w);
    if (gid.x >= out_w || gid.y >= out_h) { return; }
    let uv = (vec2f(gid.xy) + 0.5) / vec2f(cu.params.zw);
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let far_h = cu.inv_view_proj * vec4f(ndc, 1.0, 1.0);
    let far_pt = far_h.xyz / far_h.w;
    let cam = cu.camera_pos_r.xyz;
    let dir = normalize(far_pt - cam);
    // Horizon early-out before any boundary math or 3D noise fetches: rays at/below the horizon can never
    // hit the cloud slab, so most of the lower screen costs only this branch.
    if (dir.y <= 0.005) {
        textureStore(cloud_out, vec2i(gid.xy), vec4f(0.0, 0.0, 0.0, 1.0));
        return;
    }

    // Depth-occluded early-out: map this reduced-res texel to its full-res cloud_depth footprint,
    // expanded by one full-res pixel on each side so the bilinear upsample in fs_clouds_composite
    // never reads an uncomputed texel at a mountain/tree/roof silhouette. Reverse-Z: sky == 0.0,
    // opaque geometry > 0.0, so every tap > 0 means the whole bilinear support is occluded.
    let depth_dims = vec2i(textureDimensions(cloud_depth));
    let depth_max = depth_dims - vec2i(1, 1);
    let render_dims = vec2f(textureDimensions(cloud_depth));
    let out_dims = cu.params.zw;
    let scale = render_dims / max(out_dims, vec2f(1.0));
    let base = vec2f(gid.xy) * scale;
    let lo = vec2i(floor(base)) - vec2i(1, 1);
    let hi = vec2i(ceil(base + scale)) + vec2i(1, 1);
    let mid = vec2i((lo.x + hi.x) / 2, (lo.y + hi.y) / 2);
    var min_depth = 1.0;
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(lo, vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(hi, vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(vec2i(lo.x, hi.y), vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(vec2i(hi.x, lo.y), vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(mid, vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(vec2i(lo.x, mid.y), vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(vec2i(hi.x, mid.y), vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(vec2i(mid.x, lo.y), vec2i(0, 0), depth_max), 0));
    min_depth = min(min_depth, textureLoad(cloud_depth, clamp(vec2i(mid.x, hi.y), vec2i(0, 0), depth_max), 0));
    if (min_depth > 0.0) {
        textureStore(cloud_out, vec2i(gid.xy), vec4f(0.0, 0.0, 0.0, 1.0));
        return;
    }

    let r_planet = cu.camera_pos_r.w;
    let center = vec3f(0.0, -R_GROUND_KM, 0.0);
    let p_rel = cam * 0.001 - center; // km, planet-local
    let mu = dir.y;
    let t0_km = distance_to_boundary(r_planet, mu, R_GROUND_KM + H0_KM);
    let t1_km = distance_to_boundary(r_planet, mu, R_GROUND_KM + H1_KM);
    let near_km = min(t0_km, t1_km);
    let far_km = max(t0_km, t1_km);
    if (far_km - near_km < 0.001) {
        textureStore(cloud_out, vec2i(gid.xy), vec4f(0.0, 0.0, 0.0, 1.0));
        return;
    }

    let far_clamped_km = min(far_km, near_km + 14.0);
    let steps = u32(cu.params.x);
    let seg_km = (far_clamped_km - near_km) / f32(steps);
    let jitter = std_hash12(vec2f(gid.xy) + vec2f(cu.wind_time.z * 17.3, cu.wind_time.z * 31.7));
    var t_km = near_km + jitter * seg_km;
    // Soften extinction slightly in dense overcast so light integrates across several steps instead of
    // slamming into an opaque wall on step 0.
    let night_soft = clamp(cu.params2.x, 0.0, 1.0) * smoothstep(0.65, 0.90, cu.wind_time.w);
    let overcast_sigma = mix(1.0, 0.35, smoothstep(0.55, 0.90, cu.wind_time.w)) * mix(1.0, 0.55, night_soft);

    var throughput = 1.0;
    var l = vec3f(0.0);
    let cos_vs = dot(dir, cu.sun_dir.xyz);
    let phase = std_dual_lobe_phase(cos_vs, 0.75, -0.25, 0.35);

    for (var i = 0u; i < steps; i = i + 1u) {
        if (throughput < 0.01) { break; }
        let p_km = cam * 0.001 + dir * t_km - center;
        let r = length(p_km);
        let h = clamp((r - R_GROUND_KM - H0_KM) / (H1_KM - H0_KM), 0.0, 1.0);
        let density = cloud_density(p_km, h, t_km, false);
        t_km += seg_km;
        if (density <= 0.0) { continue; }
        let sigma_t = density * SIGMA_T_PER_M * 1000.0 * overcast_sigma; // per km
        let od = sigma_t * seg_km;
        let ext = exp(-od);
        let t_sun = light_transmittance(p_km, cu.sun_dir.xyz);
        let t_moon = light_transmittance(p_km, cu.moon_dir.xyz);
        let pow_d = std_powder(sigma_t * 0.3, cos_vs);
        // Night cloud diffuse damping: once the sun is below the horizon the cloud slab is lit almost
        // entirely by moon + sky ambient, which at night-exposure levels reads as chalk-white daylight
        // cumulus. Keep only an eerie moon/ambient rim and let the urban horizon glow carry the cloud
        // under-lighting; daytime (sun_up ~ 1) is untouched.
        let sun_up = smoothstep(0.02, 0.10, cu.sun_dir.y);
        let night_damp = mix(0.42, 1.0, sun_up);
        let sun_term = cu.sun_cloud_color.xyz * t_sun * phase * pow_d * sun_up;
        let moon_term = cu.moon_cloud_color.xyz * t_moon * std_hg_phase(0.6, dot(dir, cu.moon_dir.xyz)) * 0.5 * night_damp;
        // Horizon-glow under-lighting: city light pollution scatters upward into the cloud slab and decays with
        // height, so low overcast bottoms glow from underneath while the cloud tops stay dark (Blade Runner look).
        let under = exp(-h * max(cu.horizon_glow.w * 0.55, 0.60));
        let glow_under = cu.horizon_glow.xyz * ((under * 0.92 + 0.08) * 2.8);
        let ambient = mix(cu.ambient_bottom.xyz, cu.ambient_top.xyz, h) * 0.6 * night_damp + glow_under;
        // Source term S must carry a sigma_s (~= sigma_t, cloud albedo ~= 1) factor, same as the atmosphere
        // LUT's `phase` variable does (sky_luts.wgsl folds ray_s/mie_s into it) -- `sun_term`/`moon_term`/
        // `ambient` above are pure phase-function-weighted radiances (sr^-1, not yet a per-length source), so
        // dividing by sigma_t in the analytic integral without this factor silently crushed bright, dense
        // cloud cores toward black (see the final report: it turned clouds sooty instead of white).
        let s = (sun_term + moon_term + ambient) * sigma_t;
        // Analytic per-step integral (3.3.5): brightness independent of step count.
        let s_int = select(s * seg_km, (s - s * ext) / max(sigma_t, 1e-6), sigma_t > 1e-6);
        l += throughput * s_int;
        throughput *= ext;
    }
    textureStore(cloud_out, vec2i(gid.xy), vec4f(max(l, vec3f(0.0)), clamp(throughput, 0.0, 1.0)));
}

#endif // KERNEL_CLOUDS_COMPUTE

#ifdef KERNEL_CLOUDS_COMPOSITE
#include "common.wgsl"

// Fullscreen composite: bilinear-upsample the reduced-resolution cloud buffer onto scene_color, masked by
// full-resolution depth (clouds sit behind all terrain) and the viewmodel's compressed depth range [0.9, 1]).
// Group 3 (private): depth, the low-res cloud buffer, its own linear-clamp sampler.
@group(3) @binding(0) var composite_depth: texture_depth_2d;
@group(3) @binding(1) var composite_cloud: texture_2d<f32>;
@group(3) @binding(2) var composite_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4f,
}

@vertex
fn vs_clouds_composite(@builtin(vertex_index) i: u32) -> VsOut {
    var o: VsOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return o;
}

@fragment
fn fs_clouds_composite(in: VsOut) -> @location(0) vec4f {
    let d = textureLoad(composite_depth, vec2i(in.pos.xy), 0);
    if (d > 0.0) { discard; } // terrain or any opaque geometry occludes clouds entirely
    let uv = in.pos.xy * G.render_size.zw;
    let c = textureSampleLevel(composite_cloud, composite_samp, uv, 0.0);
    // Storm lightning flash: volumetric clouds glow internally and silhouette against the lit sky.
    let flash = clamp(G.weather2.y, 0.0, 1.0);
    let cloud_amt = 1.0 - clamp(c.a, 0.0, 1.0);
    let flash_rad = 0.36 / max(G.exposure.x, 1e-4);
    var base_rgb = max(c.rgb, vec3f(0.0));
    // Brooding overcast storm deck (coverage > 0.65): mute stark white storm puffs into heavy slate-grey
    // stratus so rain/storm/blizzard skies read moody and dramatic. Clear's 0.35 default is untouched.
    let glow_present = select(0.0, 1.0, max(G.horizon_glow.r, max(G.horizon_glow.g, G.horizon_glow.b)) > 1e-6);
    let storm = smoothstep(0.62, 0.86, clamp(G.sky_zenith.w, 0.0, 1.0));
    if (storm > 0.001) {
        let lum = dot(base_rgb, vec3f(0.2126, 0.7152, 0.0722));
        let slate = vec3f(lum) * vec3f(0.72, 0.79, 0.94) * 0.62;
        // Authored horizon glow must not disable the storm-deck compression: keep most of it even when
        // city glow is present so overcast never reads as white daytime cumulus.
        base_rgb = mix(base_rgb, slate, storm * 0.72 * mix(1.0, 0.78, glow_present));
    }
    // Night storm overcast: compress cloud luminance into the dark smoky slate-charcoal canopy (same
    // target colours as sky.wgsl) so dense night clouds blend organically into the dome with zero bright
    // white-grey cutouts, keeping only a faint teal-amber urban under-glow along the lower cloud deck.
    let night = clamp(1.0 - G.exposure.w, 0.0, 1.0);
    let cov_c = clamp(G.sky_zenith.w, 0.0, 1.0);
    let precip_c = clamp(max(G.weather.x, G.weather.y), 0.0, 1.0);
    let night_storm = night * max(smoothstep(0.55, 0.82, cov_c), smoothstep(0.15, 0.50, precip_c));
    if (night_storm > 0.001) {
        let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
        let far_h = G.inv_view_proj * vec4f(ndc, 1.0, 1.0);
        let dir = normalize(far_h.xyz / max(far_h.w, 1e-6) - G.camera_pos.xyz);
        let canopy_zenith = vec3f(0.0090, 0.0120, 0.0160);
        let canopy_horizon = vec3f(0.0180, 0.0235, 0.0295);
        let grad = smoothstep(0.0, 0.72, clamp(dir.y, 0.0, 1.0));
        let inv_exp = 1.0 / max(G.exposure.x, 1e-4);
        let canopy = mix(canopy_horizon, canopy_zenith, grad) * inv_exp;
        let lvec = vec3f(0.2126, 0.7152, 0.0722);
        let canopy_l = max(dot(canopy, lvec), 1e-6);
        let cloud_l = dot(base_rgb, lvec);
        // Preserve the raymarch's billowing luminance structure (relative to the canopy target) instead
        // of clamping it flat: log-ratio keeps broad lit/shadowed lobes legible in the compressed canopy.
        let logr = log2(max(cloud_l, 1e-8) / max(canopy_l, 1e-8));
        let lobe = clamp(1.0 + 0.18 * (logr - 4.2), 0.55, 1.75);
        let density = clamp(1.0 - c.a, 0.0, 1.0);
        let billow = lobe * mix(1.10, 0.72, density * 0.75);
        let under = smoothstep(0.60, 0.0, clamp(dir.y, 0.0, 1.0));
        let under_glow = G.horizon_glow.xyz * inv_exp * (0.18 + 0.46 * under) * glow_present;
        let toned = canopy * billow * vec3f(0.94, 0.98, 1.04) + under_glow * (1.0 - 0.40 * density);
        // Replace (not a weak lerp over huge physical cloud radiance) so dense night overcast lands on
        // the smoky canopy instead of leaking white daytime cumulus through the residual.
        base_rgb = mix(base_rgb, toned, clamp(night_storm * 1.45, 0.0, 1.0));
    }
    let rgb = base_rgb * (1.0 + 1.9 * flash)
        + vec3f(0.55, 0.68, 0.95) * flash * flash_rad * cloud_amt;
    // Pre-exposure (docs/WAVE2.md section 4): this pass WRITES the HDR target.
    return vec4f(rgb * G.exposure.x, clamp(c.a, 0.0, 1.0));
}

#endif // KERNEL_CLOUDS_COMPOSITE
