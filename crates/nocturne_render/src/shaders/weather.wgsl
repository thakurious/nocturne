// weather.wgsl: GPU precipitation pass (wave 6 W6-4 + W6-4b AAA realism inspired by bevy_atmos MIT/Apache-2.0).
//
// 100% GPU-driven: no per-particle CPU work and no vertex buffers. Multi-layer precipitation:
//   rain draw : near toroidal streak shell (14x10x14 m half extents) + far shell (34x16x34 m excluding near) +
//               32 distant drifting rain-curtain haze sheets (28..110 m) + storm wind gust / mist wisps
//   snow draw : near crisp small flakes (0.4-1.0 cm) + far deeper flakes (0.8-1.8 cm, 34x16x34 m excluding near)
// Rain uses distance-compensated width `max(0.0024, dist * 0.00075)` with `fade *= 0.0024 / width` and the
// `0.35 + 0.65 * pow(r, 3)` brightness variation from bevy_atmos rain.wgsl so streaks stay gossamer-fine at every
// range. Particles are discarded inside shelter AABBs, depth-occluded against the prepass depth, lit by
// sky/moon/sun + nearby local lanterns + lightning flashes, and written pre-exposed into the HDR target.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "lib/hash_noise.wgsl"

struct WeatherFx {
    target_size: vec4f, // w, h, 1/w, 1/h of the target being written
    depth_scale: vec4f, // xy = render_size / target_size (maps target px -> prepass depth px)
    rain_counts: vec4u, // x near, y far, z curtains, w wisps
    snow_counts: vec4u, // x near, y far
}
@group(3) @binding(0) var<uniform> FX: WeatherFx;

struct WeatherOut {
    @builtin(position) pos: vec4f,
    @location(0) world: vec3f,
    @location(1) local: vec2f, // quad uv: across / along (or -1..1 snow corners)
    @location(2) misc: vec4f,  // x fade, y view_dist, z seed, w layer (0 near, 1 far)
    @location(3) @interpolate(flat) kind: f32, // 0 rain streak, 1 snow flake, 2 curtain, 3 gust wisp
}

// Bevy_atmos-style concentric shell half extents.
const RAIN_NEAR: vec3f = vec3f(14.0, 10.0, 14.0);
const RAIN_FAR: vec3f = vec3f(34.0, 16.0, 34.0);
const SNOW_NEAR: vec3f = vec3f(12.0, 8.0, 12.0);
const SNOW_FAR: vec3f = vec3f(34.0, 16.0, 34.0);

// Roof/attic-aware exclusion for precipitation: a shelter box keeps rain/snow out of its interior and the
// roof volume above it, while precipitation above the roofline still falls visibly onto the roof.
fn precip_sheltered(p: vec3f) -> bool {
    let n = min(G.shelter_count.x, 16u);
    for (var i = 0u; i < n; i = i + 1u) {
        let mn = G.shelter_box[i * 2u];
        let mx = G.shelter_box[i * 2u + 1u];
        if (all(p.xz >= mn.xz) && all(p.xz <= mx.xz) && p.y >= mn.y && p.y <= mx.y + 2.6) {
            return true;
        }
    }
    return false;
}

fn collapsed_out() -> WeatherOut {
    var o: WeatherOut;
    o.pos = vec4f(2.0, 2.0, 2.0, 1.0);
    o.world = G.camera_pos.xyz;
    o.local = vec2f(0.0);
    o.misc = vec4f(0.0);
    o.kind = 0.0;
    return o;
}

fn quad_uv(vi: u32) -> vec2f {
    let u = select(-1.0, 1.0, vi == 1u || vi == 2u || vi == 4u);
    let v = select(0.0, 1.0, vi == 2u || vi == 4u || vi == 5u);
    return vec2f(u, v);
}

fn quad_sign(vi: u32) -> vec2f {
    let u = select(-1.0, 1.0, vi == 1u || vi == 2u || vi == 4u);
    let v = select(-1.0, 1.0, vi == 2u || vi == 4u || vi == 5u);
    return vec2f(u, v);
}

fn hash_f32(idx: u32, salt: u32) -> f32 {
    return std_uint_to_unit_u32(std_pcg_u32(idx ^ salt));
}

fn weather_rand3(idx: u32, salt: u32) -> vec3f {
    return vec3f(hash_f32(idx, salt), hash_f32(idx, salt ^ 0x9e3779b9u), hash_f32(idx, salt ^ 0xa511e9b3u));
}

fn wind_speed() -> f32 {
    return length(G.wind.xy);
}

fn rain_streak_vertex(vi: u32, ii: u32, is_far: bool) -> WeatherOut {
    var o = collapsed_out();
    let salt = select(0x12345678u, 0x7f4a7c15u, is_far);
    let idx = ii + 1u;
    let h = weather_rand3(idx, salt);
    let t = G.time.x;
    let cam = G.camera_pos.xyz;
    let half = select(RAIN_NEAR, RAIN_FAR, is_far);
    let size = half * 2.0;
    let lo = cam - half;
    let wind = G.wind.xy;
    let speed = 13.2 + 2.6 * h.y;
    let vel = vec3f(wind.x * 1.05, -speed, wind.y * 1.05);
    let base = h * size;
    let p = lo + fract((base + vel * t - lo) / size) * size;
    let off = p - cam;
    if (is_far && all(abs(off) < RAIN_NEAR)) { return o; }
    if (precip_sheltered(p)) { return o; }

    let dir = normalize(vel);
    let to_cam = cam - p;
    let dist = length(to_cam);
    if (dist < 1e-3) { return o; }
    var side = cross(dir, to_cam / dist);
    let sl = length(side);
    side = select(vec3f(1.06, 0.0, 0.0), side / max(sl, 1e-4), sl > 1e-3);
    let sky_lum = dot(G.sky_zenith.xyz + G.sky_horizon.xyz, vec3f(0.2126, 0.7152, 0.0722));
    let day_f = smoothstep(0.002, 0.08, sky_lum);
    let rain = clamp(G.weather.x, 0.0, 1.0);
    let streak_len = mix(0.20 + 0.22 * rain, 0.34 + 0.36 * rain, day_f) * select(1.0, 1.55, is_far);
    // Night rain stays gossamer-fine and translucent (no harsh white/cyan needles); daylight storm streaks
    // keep visible sky contrast without aliasing.
    let width = max(mix(0.0014, 0.0024, day_f), dist * mix(0.00045, 0.00075, day_f));
    let px_w = dist * max(G.camera_fwd.w, 0.05) * 2.0 / max(G.render_size.y, 1.0);
    let draw_w = max(width, px_w * mix(0.74, 1.15, day_f));
    let uv = quad_uv(vi);
    let head = p;
    let tail = p - dir * streak_len;
    let world = mix(head, tail, uv.y) + side * (uv.x * draw_w);
    let edge = min(min(half.x - abs(off.x), half.y - abs(off.y)), half.z - abs(off.z));
    let bright = mix(0.14 + 0.86 * pow(hash_f32(idx, salt ^ 0x3c6ef372u), 4.0), 0.35 + 0.65 * pow(hash_f32(idx, salt ^ 0x3c6ef372u), 3.0), day_f);
    let cov = mix(clamp(0.0016 / max(draw_w, 1e-4), 0.05, 1.0), 0.0024 / width, day_f);
    let fade = smoothstep(mix(2.0, 1.4, day_f), mix(4.8, 4.0, day_f), dist) * smoothstep(0.0, 2.2, edge) * cov * bright;
    if (fade <= 0.0005) { return o; }
    let view_dist = dot(world - cam, G.camera_fwd.xyz);
    o.pos = G.view_proj_nj * vec4f(world, 1.0);
    o.world = world;
    o.local = uv;
    o.misc = vec4f(fade, view_dist, h.x, select(0.0, 1.0, is_far));
    o.kind = 0.0;
    return o;
}

fn curtain_vertex(vi: u32, li: u32) -> WeatherOut {
    var o = collapsed_out();
    let idx = li + 1u;
    let h = weather_rand3(idx, 0x51ed270bu);
    let t = G.time.x;
    let cam = G.camera_pos.xyz;
    let eye = cam;
    let span = 230.0;
    let lo = cam.xz - vec2f(span * 0.5);
    // World-anchored square wrapped around the camera; drifts smoothly downwind with the wind.
    let cbase = vec2f(h.x, h.y) * 4096.0 + G.wind.xy * 0.18 * t;
    let cxz = lo + fract((cbase - lo) / span) * span;
    let r = length(cxz - cam.xz);
    let fade = smoothstep(24.0, 42.0, r) * (1.0 - smoothstep(88.0, 112.0, r));
    if (fade <= 0.001) { return o; }
    let at = vec3f(cxz.x, cam.y, cxz.y);
    if (precip_sheltered(at)) { return o; }
    let to_eye = eye - at;
    var side = cross(vec3f(0.0, 1.0, 0.0), to_eye);
    let sl = length(side);
    side = select(vec3f(1.0, 0.0, 0.0), side / max(sl, 1e-4), sl > 1e-3);
    let w = 10.0 + 17.0 * h.z;
    let hgt = 30.0;
    let base_y = cam.y - 13.0;
    let uv = quad_uv(vi);
    let world = vec3f(at.x, base_y, at.z) + side * (uv.x * w) + vec3f(0.0, uv.y * hgt, 0.0);
    let view_dist = dot(world - cam, G.camera_fwd.xyz);
    o.pos = G.view_proj_nj * vec4f(world, 1.0);
    o.world = world;
    o.local = uv;
    o.misc = vec4f(fade, view_dist, h.z, 0.0);
    o.kind = 2.0;
    return o;
}

fn wisp_vertex(vi: u32, li: u32) -> WeatherOut {
    var o = collapsed_out();
    let idx = li + 1u;
    let h = weather_rand3(idx, 0x2f6b9a13u);
    let t = G.time.x;
    let cam = G.camera_pos.xyz;
    let wind = G.wind.xy;
    let ws = max(length(wind), 0.5);
    let wdir = wind / ws;
    // Toroidal 36 x 9 x 36 m box around the camera sweeping along the wind.
    let half = vec3f(18.0, 4.5, 18.0);
    let size = half * 2.0;
    let lo = cam - half;
    let speed = 5.5 + 4.0 * h.z;
    let vel = vec3f(wind.x * 1.8, -0.4 - 0.5 * h.y, wind.y * 1.8);
    let base = h * size;
    let p = lo + fract((base + vel * t - lo) / size) * size;
    let off = p - cam;
    if (precip_sheltered(p)) { return o; }
    let to_cam = cam - p;
    let dist = length(to_cam);
    if (dist < 1.5) { return o; }
    let dir = normalize(vec3f(wind.x, -0.35, wind.y));
    var side = cross(dir, to_cam / dist);
    let sl = length(side);
    side = select(vec3f(0.0, 1.0, 0.0), side / max(sl, 1e-4), sl > 1e-3);
    let len = 1.1 + 2.0 * h.y;
    let width = max(0.028 + 0.052 * h.x, dist * 0.0032);
    let uv = quad_uv(vi);
    let world = p + dir * ((uv.y - 0.5) * len) + side * (uv.x * width * 0.5);
    let edge = min(min(half.x - abs(off.x), half.y - abs(off.y)), half.z - abs(off.z));
    let fade = smoothstep(2.0, 5.0, dist) * (1.0 - smoothstep(22.0, 32.0, dist)) * smoothstep(0.0, 1.5, edge) * (0.05 + 0.15 * h.z);
    if (fade <= 0.001) { return o; }
    let view_dist = dot(world - cam, G.camera_fwd.xyz);
    o.pos = G.view_proj_nj * vec4f(world, 1.0);
    o.world = world;
    o.local = uv;
    o.misc = vec4f(fade, view_dist, h.x, 0.0);
    o.kind = 3.0;
    return o;
}

@vertex
fn vs_rain(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> WeatherOut {
    let near_n = FX.rain_counts.x;
    let far_n = FX.rain_counts.y;
    let curtain_n = FX.rain_counts.z;
    if (ii < near_n) {
        return rain_streak_vertex(vi, ii, false);
    }
    let i1 = ii - near_n;
    if (i1 < far_n) {
        return rain_streak_vertex(vi, i1, true);
    }
    let i2 = i1 - far_n;
    if (i2 < curtain_n) {
        return curtain_vertex(vi, i2);
    }
    let i3 = i2 - curtain_n;
    if (i3 < FX.rain_counts.w) {
        return wisp_vertex(vi, i3);
    }
    return collapsed_out();
}

fn snow_flake_vertex(vi: u32, ii: u32, is_far: bool) -> WeatherOut {
    var o = collapsed_out();
    let salt = select(0x12345678u, 0x6c8e9cf5u, is_far);
    let idx = ii + 1u;
    let h = weather_rand3(idx, salt);
    let t = G.time.x;
    let cam = G.camera_pos.xyz;
    let half = select(SNOW_NEAR, SNOW_FAR, is_far);
    let size = half * 2.0;
    let center = vec3f(cam.x, cam.y + 1.5, cam.z);
    let lo = center - half;
    let wind = G.wind.xy;
    let speed = (0.8 + 0.4 * hash_f32(idx, salt ^ 0x517cc1b7u)) * select(1.0, 0.9, is_far);
    let ph = h.z * 2.0 * PI;
    let f = 0.55 + 0.75 * h.y;
    let flutter = vec3f(sin(t * f * 2.1 + ph), 0.0, cos(t * f * 1.7 + ph * 1.3)) * (0.18 / f);
    let fall = vec3f(0.0, -1.15 * speed, 0.0);
    let drift = vec3f(wind.x * 0.42, 0.0, wind.y * 0.42);
    let base = h * size;
    let p0 = lo + fract((base + (drift + fall) * t - lo) / size) * size;
    let p = p0 + flutter;
    let off = p0 - center;
    if (is_far && all(abs(off) < SNOW_NEAR)) { return o; }
    if (precip_sheltered(p)) { return o; }
    let to_eye = cam - p;
    let dist = length(to_eye);
    if (dist < 1e-3) { return o; }
    let fwd = to_eye / dist;
    var side = cross(vec3f(0.0, 1.0, 0.0), fwd);
    let sl = length(side);
    side = select(vec3f(1.0, 0.0, 0.0), side / max(sl, 1e-4), sl > 1e-3);
    let up = cross(fwd, side);
    // Near flakes 0.4-1.0 cm across, far flakes 0.8-1.8 cm across (radii 0.002-0.005 m / 0.004-0.009 m).
    let r = select(0.002 + 0.003 * hash_f32(idx, salt ^ 0xa5a5a5a5u), 0.004 + 0.005 * hash_f32(idx, salt ^ 0x5a5a5a5au), is_far);
    let width = max(r, dist * 0.0007);
    let px_w = dist * max(G.camera_fwd.w, 0.05) * 2.0 / max(G.render_size.y, 1.0);
    let draw_r = max(width, px_w * 1.25);
    let corner = quad_sign(vi);
    let world = p + (side * corner.x + up * corner.y) * draw_r;
    let edge = min(min(half.x - abs(off.x), half.y - abs(off.y)), half.z - abs(off.z));
    let ratio = r / width;
    let shrink = select(pow(ratio, 1.25), ratio, is_far);
    let close = select(1.0, mix(0.45, 1.0, smoothstep(1.5, 5.0, dist)), !is_far);
    let fade = smoothstep(0.4, 1.4, dist) * smoothstep(0.0, 2.0, edge) * shrink * close * (0.62 + 0.38 * hash_f32(idx, salt ^ 0x1b873593u));
    if (fade <= 0.001) { return o; }
    let view_dist = dot(world - cam, G.camera_fwd.xyz);
    o.pos = G.view_proj_nj * vec4f(world, 1.0);
    o.world = world;
    o.local = corner;
    o.misc = vec4f(fade, view_dist, h.y, select(0.0, 1.0, is_far));
    o.kind = 1.0;
    return o;
}

@vertex
fn vs_snow(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> WeatherOut {
    let near_n = FX.snow_counts.x;
    if (ii < near_n) {
        return snow_flake_vertex(vi, ii, false);
    }
    let i1 = ii - near_n;
    if (i1 < FX.snow_counts.y) {
        return snow_flake_vertex(vi, i1, true);
    }
    return collapsed_out();
}

fn weather_light_window(dist: f32, radius: f32) -> f32 {
    let x = clamp(dist / max(radius, 1e-4), 0.0, 1.0);
    let w = 1.0 - x * x * x * x;
    return w * w;
}

// Compact local-light evaluation for rain/snow particles: nearby lanterns/porches warm the streaks around them.
fn weather_local_lights(world: vec3f, n_in: vec3f, v: vec3f) -> vec3f {
    let count = min(light_buf.count, 8u);
    var sum = vec3f(0.0);
    for (var i = 0u; i < count; i = i + 1u) {
        let l = light_buf.lights[i];
        let r = l.pos_radius.w;
        let dvec = l.pos_radius.xyz - world;
        let d2 = dot(dvec, dvec);
        if (d2 >= r * r) { continue; }
        let d = sqrt(d2);
        let ld = dvec / max(d, 1e-4);
        var att = weather_light_window(d, r) / max(d2, 0.05);
        if (l.color_kind.w > 0.5) {
            let ca = dot(-ld, l.dir_cos.xyz);
            let tt = clamp((ca - l.dir_cos.w) * l.spot_params.x, 0.0, 1.0);
            att *= tt * tt * (3.0 - 2.0 * tt);
        }
        if (att <= 0.0) { continue; }
        let ndl = clamp((dot(n_in, ld) + 0.45) / 1.45, 0.0, 1.0);
        sum += l.color_kind.xyz * att * (0.3 + 0.7 * ndl);
    }
    return sum;
}

// Soft lamp halo: a wide, gentle glow around lanterns for flakes/streaks drifting through the light pool (no 1/d^2).
fn weather_lamp_halo(world: vec3f) -> vec3f {
    let count = min(light_buf.count, 12u);
    var glow = vec3f(0.0);
    for (var i = 0u; i < count; i = i + 1u) {
        let l = light_buf.lights[i];
        let r = l.pos_radius.w * 1.8;
        let d = distance(l.pos_radius.xyz, world);
        let x = 1.0 - clamp(d / max(r, 1e-4), 0.0, 1.0);
        glow += l.color_kind.xyz * (x * x * x * 0.12);
    }
    return glow;
}

fn weather_scene_depth(px: vec2f) -> f32 {
    let depth_px = clamp(
        vec2i(px * FX.depth_scale.xy),
        vec2i(0, 0),
        vec2i(i32(G.render_size.x) - 1, i32(G.render_size.y) - 1)
    );
    let d = textureLoad(prepass_depth, depth_px, 0);
    if (d <= 0.0) { return 1000.0; }
    return linearize_depth(d);
}

fn rain_air_light() -> vec3f {
    let sky_lum = dot(G.sky_zenith.xyz + G.sky_horizon.xyz, vec3f(0.2126, 0.7152, 0.0722));
    let day_f = smoothstep(0.0004, 0.04, sky_lum);
    var rgb = G.sky_zenith.xyz * 0.38 + G.sky_horizon.xyz * 0.24 + G.sun_illum.xyz * 0.035 + G.ambient_fill.xyz * 0.45;
    rgb += vec3f(0.0016, 0.0022, 0.0034) * (1.0 - 0.6 * day_f);
    return rgb * mix(0.80, 1.0, day_f);
}

fn add_lightning(rgb_in: vec3f, strength: f32) -> vec3f {
    var rgb = rgb_in;
    let flash = clamp(G.weather2.y, 0.0, 1.0);
    if (flash > 0.001) {
        let flash_rad = 0.55 / max(G.exposure.x, 1e-4);
        rgb += vec3f(0.62, 0.76, 1.0) * flash * flash_rad * strength;
    }
    return rgb;
}

@fragment
fn fs_rain(in: WeatherOut) -> @location(0) vec4f {
    if (precip_sheltered(in.world)) { discard; }
    let scene_dist = weather_scene_depth(in.pos.xy);
    let vis = clamp((scene_dist - in.misc.y) / 0.24 + 0.55, 0.0, 1.0);
    if (vis <= 0.001) { discard; }

    if (in.kind > 1.5 && in.kind < 2.5) {
        // Distant wind-swept rain curtain: large soft vertical noise sheet, densest low, soft all round.
        let t = G.time.x;
        let uv = in.local;
        let q = vec2f(in.world.x * 0.10 + in.world.z * 0.08, in.world.y * 0.05 + t * 0.85);
        let streak = std_value_noise2(q * vec2f(1.25, 0.52));
        let fine = 0.5 + 0.5 * sin(q.x * 7.3 + q.y * 2.1 + in.misc.z * 6.2831853);
        let streaks = streak * 0.72 + fine * 0.28;
        let edge = (1.0 - abs(uv.x)) * smoothstep(1.0, 0.55, uv.y) * smoothstep(0.0, 0.28, uv.y);
        let low = mix(1.0, 0.55, uv.y);
        let a = mix(0.45, 1.0, smoothstep(0.2, 0.9, streaks)) * edge * edge * low * in.misc.x;
        let alpha = a * 0.95;
        if (alpha <= 0.001) { discard; }
        let lit = rain_air_light() * 2.05 + G.ambient_fill.xyz * 0.5;
        let lum = dot(lit, vec3f(0.2126, 0.7152, 0.0722));
        var rgb = vec3f(lum) * vec3f(0.88, 0.92, 0.97);
        rgb = add_lightning(rgb, 0.35);
        return vec4f(rgb * alpha * G.exposure.x, alpha);
    }

    if (in.kind > 2.5) {
        // Storm gust streak / wind-borne mist wisp: elongated soft ribbon sweeping with the wind.
        let u = in.local.x;
        let v = in.local.y;
        let n = std_value_noise2(vec2f(u * 2.2 + in.misc.z * 17.0, v * 5.0 + G.time.x * 1.9));
        let prof_u = exp(-u * u * 5.5) * (1.0 - smoothstep(0.72, 1.0, abs(u)));
        let prof_v = smoothstep(0.0, 0.28, v) * (1.0 - smoothstep(0.72, 1.0, v));
        let alpha = prof_u * prof_v * mix(0.45, 1.0, n) * in.misc.x * vis * 0.55;
        if (alpha <= 0.001) { discard; }
        let lit = rain_air_light() * 1.25 + vec3f(0.004, 0.005, 0.006);
        let lum = dot(lit, vec3f(0.2126, 0.7152, 0.0722));
        var rgb = vec3f(lum) * vec3f(0.90, 0.94, 0.99);
        rgb = add_lightning(rgb, 0.30);
        return vec4f(rgb * alpha * G.exposure.x, alpha);
    }

    // Toroidal rain streak: delicate gossamer refractive raindrop aligned with wind-tilted fall velocity.
    let u = in.local.x;
    let v = in.local.y;
    let across = clamp(1.0 - abs(u), 0.0, 1.0);
    let sky_lum = dot(G.sky_zenith.xyz + G.sky_horizon.xyz, vec3f(0.2126, 0.7152, 0.0722));
    let day_f = smoothstep(0.002, 0.08, sky_lum);
    let prof = across * across * smoothstep(0.0, 0.24, v) * (1.0 - smoothstep(0.76, 1.0, v));
    let alpha = clamp(prof * mix(0.32, 1.15, day_f) * in.misc.x * vis, 0.0, mix(0.14, 0.95, day_f));
    if (alpha <= 0.0008) { discard; }

    var rgb = rain_air_light() * mix(0.50, 1.0, day_f);
    let cam = G.camera_pos.xyz;
    let to_cam = normalize(cam - in.world);
    let n = normalize(mix(vec3f(0.0, 1.0, 0.0), to_cam, 0.55));
    // Subtle neutral-warm lamp glint only near bright lights; never harsh cyan/white neon needles in darkness.
    let lcol = min(weather_local_lights(in.world, n, to_cam), vec3f(0.022));
    let llum = dot(lcol, vec3f(0.2126, 0.7152, 0.0722));
    rgb += mix(vec3f(llum), lcol, 0.45) * 0.55;
    rgb = add_lightning(rgb, 0.45);
    rgb = max(rgb, vec3f(0.0));
    return vec4f(rgb * alpha * G.exposure.x, alpha);
}

@fragment
fn fs_snow(in: WeatherOut) -> @location(0) vec4f {
    if (precip_sheltered(in.world)) { discard; }
    let scene_dist = weather_scene_depth(in.pos.xy);
    let vis = clamp((scene_dist - in.misc.y) / 0.30 + 0.55, 0.0, 1.0);
    if (vis <= 0.001) { discard; }
    // Soft round tumbling flake: elliptical aspect wobbles as the crystal rotates.
    let tumble = 0.62 + 0.38 * abs(cos(G.time.x * 1.4 + in.misc.z * 6.2831853));
    let uv = vec2f(in.local.x, in.local.y / tumble);
    let r2 = dot(uv, uv);
    if (r2 >= 1.0) { discard; }
    let shape = exp(-r2 * 3.1) * (1.0 - smoothstep(0.72, 1.0, sqrt(r2)));
    let alpha = clamp(shape * 2.8 * in.misc.x * vis, 0.0, 0.98);
    if (alpha <= 0.002) { discard; }

    let cam = G.camera_pos.xyz;
    let to_cam = normalize(cam - in.world);
    let n = normalize(mix(vec3f(0.0, 1.0, 0.0), to_cam, 0.4));
    let sky_lum = dot(G.sky_zenith.xyz + G.sky_horizon.xyz, vec3f(0.2126, 0.7152, 0.0722));
    let day_f = smoothstep(0.0004, 0.04, sky_lum);
    var rgb = G.sky_zenith.xyz * 0.68 + G.sky_horizon.xyz * 0.38 + G.sun_illum.xyz * 0.09 + G.ambient_fill.xyz * 0.85;
    rgb += vec3f(0.22, 0.26, 0.33) * (0.035 + 0.10 * day_f);
    let lit = weather_local_lights(in.world, n, to_cam);
    let halo = weather_lamp_halo(in.world);
    let air = dot(G.sky_zenith.xyz + G.sky_horizon.xyz, vec3f(0.2126, 0.7152, 0.0722)) * 0.5 + 0.02;
    rgb += lit * 1.45 + halo * (0.65 + air) * 1.9;
    // Flakes scatter light strongly; keep them brighter than the snow blanket against brooding overcast skies.
    rgb = rgb * 2.1 + vec3f(0.035, 0.040, 0.048) * day_f;
    rgb = add_lightning(rgb, 0.75);
    rgb = max(rgb, vec3f(0.0));
    return vec4f(rgb * alpha * G.exposure.x, alpha);
}
