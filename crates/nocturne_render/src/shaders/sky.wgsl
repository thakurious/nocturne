// sky.wgsl: the visible sky (fs_sky, depth == 0) and the fog/aerial-perspective composite over geometry
// (fs_fog, depth > 0). OWNER: atmosphere engineer. Two fullscreen triangles over the HDR target.
// Group 3 (private): binding 0 = scene depth, binding 1 = cirrus noise (Rgba8Unorm, repeat), binding 2 = its
// own repeat sampler (group 1's `lin_samp` is clamp and cannot tile, README 3.3.2).
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "sky_model.wgsl"

@group(3) @binding(0) var scene_depth: texture_depth_2d;
@group(3) @binding(1) var cirrus_tex: texture_2d<f32>;
@group(3) @binding(2) var cirrus_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4f,
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    var o: VsOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return o;
}

fn world_from_depth(frag: vec2f, d: f32) -> vec3f {
    let ndc = vec2f(frag.x * G.render_size.z * 2.0 - 1.0, 1.0 - frag.y * G.render_size.w * 2.0);
    let w = G.inv_view_proj * vec4f(ndc, d, 1.0);
    return w.xyz / w.w;
}

// ---------------------------------------------------------------- night sky: procedural stars, no textures

fn oct_encode_yup(n: vec3f) -> vec2f {
    let l1 = abs(n.x) + abs(n.y) + abs(n.z);
    var p = vec2f(n.x, n.z) / max(l1, 1e-6);
    if (n.y < 0.0) {
        let signs = vec2f(select(-1.0, 1.0, p.x >= 0.0), select(-1.0, 1.0, p.y >= 0.0));
        p = (vec2f(1.0) - abs(p.yx)) * signs;
    }
    return p;
}

// Inverse of oct_encode_yup: map coordinates back to a unit direction.
fn oct_decode_yup(p: vec2f) -> vec3f {
    let y = 1.0 - abs(p.x) - abs(p.y);
    var xz = p;
    if (y < 0.0) {
        let signs = vec2f(select(-1.0, 1.0, p.x >= 0.0), select(-1.0, 1.0, p.y >= 0.0));
        xz = (vec2f(1.0) - abs(p.yx)) * signs;
    }
    return normalize(vec3f(xz.x, y, xz.y));
}

fn star_hash(cx: i32, cy: i32, salt: u32) -> u32 {
    return hash_u32(bitcast<u32>(cx) * 0x8da6b343u ^ bitcast<u32>(cy) * 0xd8163841u ^ salt);
}

// Cheap 3D value noise in [0,1] for the Milky Way (no textures).
fn sky_hash3(c: vec3i) -> f32 {
    let h = hash_u32(bitcast<u32>(c.x) * 0x8da6b343u ^ bitcast<u32>(c.y) * 0xd8163841u ^ bitcast<u32>(c.z) * 0xcb1ab31fu);
    return f32(h & 0xffffu) / 65535.0;
}
fn sky_vnoise(p: vec3f) -> f32 {
    let i = vec3i(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(mix(sky_hash3(i), sky_hash3(i + vec3i(1, 0, 0)), u.x), mix(sky_hash3(i + vec3i(0, 1, 0)), sky_hash3(i + vec3i(1, 1, 0)), u.x), u.y);
    let b = mix(mix(sky_hash3(i + vec3i(0, 0, 1)), sky_hash3(i + vec3i(1, 0, 1)), u.x), mix(sky_hash3(i + vec3i(0, 1, 1)), sky_hash3(i + vec3i(1, 1, 1)), u.x), u.y);
    return mix(a, b, u.z);
}

// The night sky turns with the simulated clock (one turn per sidereal day), about an axis tilted like the celestial
// pole at this latitude, so stars rise and set instead of spinning around the zenith.
fn star_frame(dir: vec3f) -> vec3f {
    let ang = G.ground_ambient.w * (2.0 * PI / 23.934);
    let axis = normalize(vec3f(0.0, 0.574, -0.819)); // celestial pole: 35 degrees above the northern (-Z) horizon
    let c = cos(ang);
    let s = sin(ang);
    return dir * c + cross(axis, dir) * s + axis * dot(axis, dir) * (1.0 - c);
}

// How strongly the Milky Way band passes through a star-frame direction (0..1), with dust lanes cut into it.
fn milky_way_band(r: vec3f) -> f32 {
    let pole = normalize(vec3f(0.48, 0.32, 0.82));
    let lat = dot(r, pole);
    let band = exp(-lat * lat / 0.055);
    let cloud = sky_vnoise(r * 5.0) * 0.6 + sky_vnoise(r * 13.0) * 0.4;
    let lanes = smoothstep(0.42, 0.62, sky_vnoise(r * 8.0 + vec3f(3.1, 7.7, 1.3)));
    return band * (0.35 + 0.9 * cloud) * (1.0 - 0.65 * lanes * band);
}

// One layer of the star field. `r`: star-frame direction of the pixel, `p`: its octahedral map coordinates;
// `cells`: grid cells per map unit; `presence`: chance that a cell holds a star; `px_angle`: angular size of one
// screen pixel. Each star's distance is measured as a true ANGLE from the pixel (the map itself is badly stretched
// near its folds, which would smear stars into streaks), so every star is a round point about a pixel wide whatever
// the resolution or lens, and does not flicker under TAA.
fn star_layer(r: vec3f, p: vec2f, px_angle: f32, cells: f32, presence: f32, salt: u32, flux_lo: f32, flux_hi: f32, power: f32, scint: f32) -> vec3f {
    let fp = p * cells;
    let base = vec2i(floor(fp - vec2f(0.5)));
    var col = vec3f(0.0);
    for (var j = 0; j < 2; j = j + 1) {
        for (var i = 0; i < 2; i = i + 1) {
            let c = base + vec2i(i, j);
            let h = star_hash(c.x, c.y, salt);
            if (f32(h & 1023u) / 1023.0 > presence) { continue; }
            let jit = vec2f(f32((h >> 10u) & 255u), f32((h >> 18u) & 255u)) / 255.0;
            let sp = (vec2f(c) + vec2f(0.15) + jit * 0.7) / cells;
            let d = length(r - oct_decode_yup(sp)) / max(px_angle, 1e-7);
            let u = f32((h >> 26u) & 63u) / 63.0;
            let flux = mix(flux_lo, flux_hi, pow(u, power));
            // Bright stars bleed slightly wider than faint ones, as they do through any real lens.
            let rad = 0.62 + 0.25 * clamp(flux, 0.0, 2.0);
            let h2 = hash_u32(h);
            let temp = f32(h2 & 255u) / 255.0;
            // Mostly white; a minority lean blue-white or pale orange.
            let tint = mix(mix(vec3f(0.80, 0.88, 1.0), vec3f(1.0, 0.98, 0.95), smoothstep(0.0, 0.45, temp)), vec3f(1.0, 0.82, 0.62), smoothstep(0.82, 1.0, temp));
            let twinkle = 1.0 + scint * sin(G.time.x * (5.0 + 9.0 * f32((h2 >> 8u) & 255u) / 255.0) + f32(h2 >> 16u));
            col += tint * (flux * twinkle * exp(-(d * d) / (rad * rad)));
        }
    }
    return col;
}

// Procedural night sky: a few hundred bright stars, thousands of faint ones (denser along the Milky Way), the
// Milky Way's own diffuse glow, all dimmed and reddened toward the horizon by the atmosphere. Kilonits.
fn stars(dir: vec3f, visibility: f32, px_angle: f32) -> vec3f {
    if (visibility <= 0.002 || dir.y <= 0.0) { return vec3f(0.0); }
    let r = star_frame(dir);
    let mw = milky_way_band(r);
    let p = oct_encode_yup(r);
    // Atmospheric extinction: stars fade out within about ten degrees of the horizon and twinkle more there.
    let low = 1.0 - smoothstep(0.0, 0.35, dir.y);
    let extinction = smoothstep(0.015, 0.20, dir.y);
    let scint = 0.06 + 0.30 * low;
    var col = star_layer(r, p, px_angle, 34.0, 0.16, 0x51515151u, 0.35, 3.2, 4.0, scint);
    col += star_layer(r, p, px_angle, 110.0, 0.14, 0x2f6b9a13u, 0.05, 0.42, 2.5, scint);
    col += star_layer(r, p, px_angle, 300.0, 0.05 + 0.30 * mw, 0x9e3779b9u, 0.012, 0.075, 2.0, scint * 0.5);
    // Unresolved Milky Way starlight: a soft, slightly warm glow.
    col += vec3f(1.0, 0.96, 0.90) * mw * 0.018;
    let redden = mix(vec3f(1.0), vec3f(1.0, 0.82, 0.62), low * low);
    return col * redden * extinction * visibility * 0.011;
}

// Airglow: the faint natural glow of the upper atmosphere, brightest just above the horizon. Keeps the cliff
// silhouettes readable against the sky on a moonless stretch of horizon.
fn airglow(dir: vec3f, night: f32) -> vec3f {
    let band = exp(-abs(dir.y) * 7.0);
    return vec3f(0.10, 0.17, 0.15) * band * night * 0.00045;
}

// `px_angle`: angular size of one screen pixel (radians), used to pick a mip so distant cirrus does not alias.
fn cirrus_layer(dir: vec3f, px_angle: f32) -> vec4f {
    if (dir.y < 0.015) { return vec4f(0.0); }
    let h_cirrus_km = 9.0;
    let r_km = SKY_R_GROUND_KM + max(G.camera_pos.y, 0.0) / 1000.0;
    // Shell intersection: planar approximation is inaccurate for very low elevation, but cirrus is capped
    // visually by distance anyway (far-plane haze takes over); guard against near-grazing rays.
    let dist_km = (h_cirrus_km - (r_km - SKY_R_GROUND_KM)) / max(dir.y, 0.015);
    let dist_m = dist_km * 1000.0;
    let world_xz = G.camera_pos.xz + dir.xz * dist_m;
    let wind = G.wind.xy * G.time.x;
    let uv = (world_xz + wind * 40.0) * 0.00018;

    // Footprint of one pixel on the cirrus shell, in texels of the base texture at uv scale 1: the shell is
    // `dist_m` away and seen at a grazing angle, which stretches the footprint by 1 / dir.y.
    let texels = dist_m * px_angle / max(dir.y, 0.05) * 0.00018 * 256.0;
    let lod = log2(max(texels, 1.0));
    let streaky = textureSampleLevel(cirrus_tex, cirrus_samp, uv * vec2f(1.0, 0.35), lod).r;
    let wispy = textureSampleLevel(cirrus_tex, cirrus_samp, uv * 1.6 + vec2f(13.0, 7.0), lod + 0.68).g;
    let round_n = textureSampleLevel(cirrus_tex, cirrus_samp, uv * 0.8 + vec2f(31.0, 5.0), max(lod - 0.32, 0.0)).b;

    let cloud_type = 0.8; // fair-weather skew (3.3.4 default); no spatial Environment field for this yet
    let base = mix(mix(streaky, wispy, clamp(cloud_type * 2.0, 0.0, 1.0)), round_n, clamp(cloud_type * 2.0 - 1.0, 0.0, 1.0));
    let coverage = clamp(G.sky_zenith.w, 0.0, 1.0) * 0.6; // cirrus is thinner than the cumulus coverage budget
    var density = clamp((base - (1.0 - coverage)) / max(coverage, 0.05), 0.0, 1.0);
    density = pow(density, mix(2.2, 0.8, coverage));
    if (density <= 0.001) { return vec4f(0.0); }

    let edge_bright = 1.0 - exp(-density * 3.0);
    let alpha = clamp(density * 0.65, 0.0, 0.85);

    // Light at cirrus altitude: far less atmosphere above it than at the ground, so it stays sunlit well past
    // ground dusk (3.3.9). Approximate by raising the ground-level closed-form transmittance to a fractional
    // power (Rayleigh/ozone scale height ~8 km, so ~exp(-9/8) of the ground optical depth remains overhead).
    let sun_elev = asin(clamp(G.celestial_sun.y, -1.0, 1.0));
    let t_sun = pow(max(disc_transmittance(sun_elev), vec3f(0.02)), vec3f(0.33));
    let moon_elev = asin(clamp(G.celestial_moon.y, -1.0, 1.0));
    let t_moon = pow(max(disc_transmittance(moon_elev), vec3f(0.02)), vec3f(0.33));
    // Direct sun must not light cirrus once it is below the horizon (the clamped transmittance floor only
    // approximates twilight high-altitude scattering; without this cutoff dense night overcast turns white).
    let sun_above = smoothstep(-0.12, 0.02, G.celestial_sun.y);
    let sun_lit = G.celestial_sun.w * t_sun * max(dot(G.celestial_sun.xyz, vec3f(0.0, 1.0, 0.0)), 0.05) * sun_above;
    let moon_lit = G.moon_color.xyz * 0.32 * t_moon * max(dot(G.celestial_moon.xyz, vec3f(0.0, 1.0, 0.0)), 0.0);
    let ambient = sky_radiance(vec3f(0.0, 1.0, 0.0)) * 0.6;
    let lit = (sun_lit + moon_lit) * (0.35 + 0.65 * edge_bright) + ambient;
    return vec4f(lit * alpha, alpha);
}

// Generic horizon glow / light-pollution scatter shape: x = angular band (1 at the horizon, decaying with
// elevation), y = slow smoky multi-octave variation so the glow never reads as a flat coloured band.
fn horizon_glow_shape(dir: vec3f, falloff: f32, time_s: f32) -> vec2f {
    let elev = max(dir.y, 0.0);
    let band = exp(-elev * falloff);
    let inv_y = 1.0 / (elev + 0.32);
    let flow = dir.xz * inv_y * 0.34 + G.wind.xy * (0.0022 * time_s);
    // The cirrus noise texture (already bound to this pass and tileable) packs streaky/wispy/round octaves
    // in its RGBA channels: one fetch gives slow smoky break-up at a tiny fraction of a 3D value-noise stack's ALU.
    let smoke_t = textureSampleLevel(cirrus_tex, cirrus_samp, flow + vec2f(0.31, 0.57), 0.0);
    let smoke = 0.58 + 0.42 * (smoke_t.g * 0.55 + smoke_t.b * 0.45);
    return vec2f(band, smoke);
}

@fragment
fn fs_sky(in: VsOut) -> @location(0) vec4f {
    let d = textureLoad(scene_depth, vec2i(in.pos.xy), 0);
    if (d > 0.0) { discard; }
    let near_pt = world_from_depth(in.pos.xy, 1.0);
    let dir = normalize(near_pt - G.camera_pos.xyz);

    let night = clamp(1.0 - G.exposure.w, 0.0, 1.0); // exposure.w: day factor 1 day .. 0 night (lighting.rs)
    let cloud_cov = clamp(G.sky_zenith.w, 0.0, 1.0);
    let precip = clamp(max(G.weather.x, G.weather.y), 0.0, 1.0);
    // Atmospheric extinction of stars by cloud cover and falling precipitation: a heavy-rain/overcast night
    // must never show white pinprick procedural stars punching through the storm deck.
    let star_atten = (1.0 - smoothstep(0.25, 0.65, cloud_cov)) * (1.0 - smoothstep(0.05, 0.30, precip));
    let sun_elev_deg = degrees(asin(clamp(G.celestial_sun.y, -1.0, 1.0)));
    let star_vis = clamp((-4.0 - sun_elev_deg) / 10.0, 0.0, 1.0);
    // Angular size of this pixel (radians), for resolution-independent star points.
    let px_angle = max(length(dpdx(dir)), length(dpdy(dir)));

    var col = sky_radiance(dir);
    // A moonlit sky is the same blue as the day sky physically, but the eye (and a camera exposed for the ground)
    // sees it dark and nearly grey. Desaturate and dim it at night so it reads as night, not as a dim day.
    let lum = dot(col, vec3f(0.2126, 0.7152, 0.0722));
    col = mix(col, mix(vec3f(lum), col, 0.55) * 0.42, night);
    col += airglow(dir, night);
    // Moonlight scattered in the air hides the faintest stars near the moon.
    let moon_up = smoothstep(0.0, 0.15, G.celestial_moon.y) * night;
    let to_moon = max(dot(dir, G.celestial_moon.xyz), 0.0);
    col += stars(dir, star_vis, px_angle) * (1.0 - 0.55 * moon_up * pow(to_moon, 6.0)) * star_atten;
    let cirrus = cirrus_layer(dir, px_angle);
    col = col * (1.0 - cirrus.a) + cirrus.rgb;
    col += sun_disc(dir) * (1.0 - cirrus.a);
    col += moon_disc(dir) * (1.0 - cirrus.a);
    // Aureole: the soft glow of moonlight scattered by dust and thin cloud around the disc.
    let glow = pow(to_moon, 2200.0) * 0.55 + pow(to_moon, 180.0) * 0.045 + pow(to_moon, 18.0) * 0.004;
    col += G.moon_color.xyz * glow * moon_up;
    // Overcast veil: high cloud coverage greys and mutes the sky dome (Clear's default 0.35 leaves it untouched).
    let cov = cloud_cov;
    let veil = smoothstep(0.45, 0.95, cov);
    if (veil > 0.001) {
        let lum0 = dot(col, vec3f(0.2126, 0.7152, 0.0722));
        col = mix(col, vec3f(lum0) * 0.72, veil * 0.72);
    }
    // Brooding storm stratus blanket: rain/storm/blizzard (coverage > 0.65) lay a soft multi-octave slate-grey
    // overcast deck behind the volumetric storm puffs, closing dark-blue gaps and dampening the horizon in mist.
    let storm = smoothstep(0.65, 0.88, cov);
    if (storm > 0.001) {
        let t = G.time.x;
        let inv_y = 1.0 / (max(dir.y, 0.0) + 0.32);
        let flow = dir.xz * inv_y * 1.15 + G.wind.xy * (0.011 * t);
        let n1 = sky_vnoise(vec3f(flow * 1.35, t * 0.012));
        let n2 = sky_vnoise(vec3f(flow * 2.9 + vec2f(3.7, 1.9), t * 0.026));
        let n3 = sky_vnoise(vec3f(flow * 6.3 + vec2f(-1.3, 5.1), t * 0.049));
        let oct = n1 * 0.55 + n2 * 0.30 + n3 * 0.15;
        // Smooth broad sky radiance base (NOT per-pixel col, which contains bright cirrus patch spikes).
        let lvec = vec3f(0.2126, 0.7152, 0.0722);
        let zenith_l = dot(G.sky_zenith.xyz, lvec);
        let horizon_l = dot(G.sky_horizon.xyz, lvec);
        let base_l = mix(horizon_l, zenith_l, smoothstep(0.0, 0.65, dir.y)) * 0.86;
        let slate = vec3f(base_l * (0.68 + 0.42 * oct)) * vec3f(0.80, 0.87, 1.02);
        let deck = storm * (0.72 + 0.24 * oct);
        col = mix(col, slate, deck);
        // Damp mist along the horizon line where the distant tree line dissolves into the storm.
        let horizon_mist = exp(-max(dir.y, 0.0) * 5.5);
        col = mix(col, vec3f(base_l) * vec3f(0.86, 0.90, 0.98) * 1.06, storm * horizon_mist * 0.55);
    }
    // Moody stormy night overcast canopy: under overcast/rainy nights lift the pitch-black zenith into a smoky
    // indigo-charcoal dome grading to a misty urban-scatter horizon (zero black void behind storm clouds).
    // The colours are linear display targets (#0b111b zenith -> #162230 horizon); dividing by exposure converts
    // them back to scene-linear unexposed radiance so the HDR write lands on the intended canopy after exposure.
    let overcast = max(smoothstep(0.40, 0.78, cloud_cov), smoothstep(0.15, 0.55, precip));
    let night_overcast = night * overcast;
    if (night_overcast > 0.001) {
        // Brooding nocturnal slate-charcoal canopy targets, grading up gently toward the urban horizon.
        let canopy_zenith = vec3f(0.0060, 0.0076, 0.0098);
        let canopy_horizon = vec3f(0.0115, 0.0145, 0.0180);
        let grad = smoothstep(0.0, 0.72, clamp(dir.y, 0.0, 1.0));
        let base = mix(canopy_horizon, canopy_zenith, grad);
        let inv_y = 1.0 / (max(dir.y, 0.0) + 0.35);
        let flow = dir.xz * inv_y * 0.9 + G.wind.xy * (0.005 * G.time.x);
        let smoke = sky_vnoise(vec3f(flow * 1.15, G.time.x * 0.008)) * 0.65
                  + sky_vnoise(vec3f(flow * 2.45 + vec2f(2.1, 4.3), G.time.x * 0.017)) * 0.35;
        let canopy = base * (0.84 + 0.32 * smoke);
        let lift = canopy / max(G.exposure.x, 1e-4);
        col = mix(col, lift, night_overcast);
    }
    // Data-driven urban / atmospheric horizon glow: lifts the lower sky dome out of any black void with a smoky
    // tint that decays smoothly toward the zenith (default 0 lets existing daylight/wilderness scenes stay untouched).
    // G.horizon_glow.xyz is a display-referred target colour * intensity; dividing by exposure converts it to the
    // physical scene-linear radiance this pass writes (pre-exposed once at the end of fs_sky).
    let glow_amt = max(G.horizon_glow.r, max(G.horizon_glow.g, G.horizon_glow.b));
    if (glow_amt > 1e-6) {
        let falloff = max(G.horizon_glow.w, 0.25);
        let elev = max(dir.y, 0.0);
        if (elev * falloff < 8.0) {
            let gs = horizon_glow_shape(dir, falloff, G.time.x);
            let core = gs.x * gs.x * gs.x;
            let shape = (0.70 * gs.x + 0.30 * core) * gs.y;
            col += G.horizon_glow.xyz * shape / max(G.exposure.x, 1e-4);
        }
    }
    // Storm lightning flash: illuminate the whole sky dome, strongest near the horizon, in cool blue-white.
    let flash = clamp(G.weather2.y, 0.0, 1.0);
    if (flash > 0.001) {
        let horizon_f = exp(-max(dir.y, 0.0) * 3.0);
        let flash_rad = 0.34 / max(G.exposure.x, 1e-4);
        col = col * (1.0 + 1.4 * flash) + vec3f(0.62, 0.76, 1.0) * flash * flash_rad * (0.26 + 0.74 * horizon_f);
    }
    return vec4f(max(col, vec3f(0.0)) * G.exposure.x, 1.0);
}

// ---------------------------------------------------------------- fog / aerial perspective composite

@fragment
fn fs_fog(in: VsOut) -> @location(0) vec4f {
    let d = textureLoad(scene_depth, vec2i(in.pos.xy), 0);
    if (d <= 0.0) { discard; }
    // The first-person viewmodel compresses clip depth into [0.9, 1] (reverse-Z: larger = nearer); never fog it.
    if (d >= 0.9) { discard; }
    let p = world_from_depth(in.pos.xy, d);
    let off = p - G.camera_pos.xyz;
    let dist = length(off);
    let dir = off / max(dist, 1e-3);

    // ---- aerial perspective (distance haze + sun in-scatter, 3.2.2), unit-sun LUT scaled at lookup.
    // Soft-capped: looking straight at a low sun through a short, forward-Mie-peaked segment can otherwise
    // spike far brighter than the directly sunlit ground (see the final report), which read as a flat white
    // wash rather than a glow.
    let dist_km = dist / 1000.0;
    let ap_w = sqrt(clamp(dist_km / 32.0, 0.0, 1.0));
    let uv_screen = in.pos.xy * G.render_size.zw;
    let ap = textureSampleLevel(aerial_lut, lin_samp, vec3f(uv_screen, ap_w), 0.0);
    let ap_rgb = soft_cap(ap.rgb * G.celestial_sun.w, 11.0);
    var col = ap_rgb; // in-scatter added
    var trans = 1.0 - clamp(ap.a, 0.0, 1.0);

    // ---- near-field dust/height fog (3.2.3 analytic layer): exponential-height extinction, exact integral.
    // The sun-forward glow itself is already carried by the aerial-perspective term above (same Mie lobe);
    // this layer's own job is the EXTRA near-ground haze/extinction the base atmosphere can't produce over a
    // 500 m basin (3.1.6), so its own directional glow is kept deliberately small to avoid double-counting.
    if (G.sky_horizon.w > 1e-7) {
        let sigma0 = G.sky_horizon.w;
        let k = 1.0 / 280.0; // H_dust ~ 280 m (3.2.3: 150-400 m)
        let y0 = G.camera_pos.y;
        let y1 = p.y;
        var tau: f32;
        if (abs(y1 - y0) < 0.5) {
            tau = sigma0 * dist * exp(-k * max(y0, 0.0));
        } else {
            tau = sigma0 * dist * (exp(-k * max(y0, 0.0)) - exp(-k * max(y1, 0.0))) / (k * (y1 - y0));
        }
        tau = max(tau, 0.0);
        let t_dust = exp(-tau);
        let cos_vs = dot(dir, G.sun_dir.xyz);
        let g = 0.5;
        let hg = (1.0 - g * g) / (4.0 * PI * pow(max(1.0 + g * g - 2.0 * g * cos_vs, 1e-4), 1.5));
        let sun_term = G.sun_illum.xyz * hg * 0.12;
        let horizon_dir = normalize(vec3f(dir.x, max(dir.y, 0.0) * 0.15, dir.z));
        let sky_term = sky_radiance(horizon_dir) * 0.35;
        let dust_albedo = 0.9;
        let dust_rgb = (1.0 - t_dust) * dust_albedo * (sun_term + sky_term + G.ambient_fill.xyz);
        col = col * t_dust + dust_rgb;
        trans *= t_dust;
    }

    // Damp storm mist: when overcast storm coverage is high, softly veil distant geometry and the horizon tree
    // line in cool grey rain haze (zero effect on Clear's 0.35 default).
    let storm_cov = smoothstep(0.65, 0.88, clamp(G.sky_zenith.w, 0.0, 1.0));
    if (storm_cov > 0.001) {
        let mist = storm_cov * smoothstep(35.0, 520.0, dist) * 0.42;
        let mist_dir = normalize(vec3f(dir.x, max(dir.y, 0.0) * 0.22 + 0.015, dir.z));
        let mist_src = sky_radiance(mist_dir) * 0.62 + G.ambient_fill.xyz * 0.08;
        col = mix(col, max(mist_src, vec3f(0.0)), mist);
    }

    // Generic horizon haze: distant skyline/terrain dissolves organically into the same smoky horizon glow as the
    // sky dome, so silhouettes never cut hard against the sky. Gated off by default when horizon glow intensity == 0.
    let glow_amt = max(G.horizon_glow.r, max(G.horizon_glow.g, G.horizon_glow.b));
    let dist_w = smoothstep(25.0, 420.0, dist);
    if (glow_amt > 1e-6 && dist_w > 0.001) {
        let falloff = max(G.horizon_glow.w, 0.25);
        let gs = horizon_glow_shape(dir, falloff, G.time.x);
        let band = gs.x;
        let smoke = gs.y;
        let haze_amt = clamp(dist_w * (0.14 + 0.86 * band) * (0.55 + 0.45 * smoke) * 0.78, 0.0, 0.95);
        let glow_rad = G.horizon_glow.xyz * (0.55 + 0.45 * band) * smoke / max(G.exposure.x, 1e-4);
        col = col * (1.0 - haze_amt) + glow_rad * haze_amt;
        trans *= (1.0 - haze_amt);
    }

    return vec4f(max(col, vec3f(0.0)) * G.exposure.x, clamp(trans, 0.0, 1.0));
}
