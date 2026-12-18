// ssr.wgsl: reverse-Z Hi-Z screen-space reflections with roughness gating, temporal reprojection and an
// energy-conserving environment fallback.
// Three kernels compiled as separate modules (only one kernel's bindings live at a time):
//   KERNEL_SSR_TRACE     full-resolution compute: traces reflect(-V, N) hierarchically through the Hi-Z
//                        pyramid (mip 0 fine -> coarse skip -> descend on intersection), applies an exact
//                        reverse-Z thickness test + backface rejection, samples pre-exposed HDR scene colour
//                        on hits, and writes premultiplied (reflection - clamped ambient specular) delta + weight.
//                        Misses leave forward's ambient specular untouched (zero delta, never a chrome boost).
//   KERNEL_SSR_TEMPORAL  compute: velocity-buffer reprojection + 5-tap neighbourhood clamping of the reflection
//                        delta into a ping-pong Rgba16Float history.
//   KERNEL_SSR_COMPOSITE fullscreen replace composite of `scene_src + delta` (clamped >= 0) with a
//                        roughness-adaptive bilateral filter: 0 blur on mirror puddles (roughness < 0.08),
//                        narrow normal/depth-aware blur scaling with roughness on damp surfaces, hard cutoff
//                        above 0.32.

struct SsrUniform {
    inv_view_proj: mat4x4f,
    view_proj: mat4x4f,
    camera_pos: vec4f, // xyz world camera, w near plane
    render_size: vec4f, // w, h, 1/w, 1/h (render resolution)
    sky_zenith: vec4f, // pre-exposed radiance xyz
    sky_horizon: vec4f, // pre-exposed radiance xyz
    ground_ambient: vec4f, // pre-exposed radiance xyz
    ambient_fill: vec4f, // pre-exposed irradiance xyz
    cfg: vec4f, // x max trace iterations, y max distance (m), z reflection HDR clamp, w strength
    cfg2: vec4f, // x frame index, y exposure ratio current/prev, z history valid, w roughness cutoff
    cfg3: vec4f, // x max Hi-Z mip level, y/z/w unused
    ambient_cube: array<vec4f, 6>, // pre-exposed irradiance (klx) for +X,-X,+Y,-Y,+Z,-Z
}

const SSR_PI: f32 = 3.14159265359;

#ifdef KERNEL_SSR_TRACE
@group(0) @binding(0) var<uniform> su: SsrUniform;
@group(0) @binding(1) var source_tex: texture_2d<f32>;
@group(0) @binding(2) var scene_depth: texture_depth_2d;
@group(0) @binding(3) var normal_rough_tex: texture_2d<f32>;
@group(0) @binding(4) var hiz_tex: texture_2d<f32>;
@group(0) @binding(5) var source_samp: sampler;
@group(0) @binding(6) var raw_out: texture_storage_2d<rgba16float, write>;

// Sky/ground gradient matching ambient.wgsl's analytic environment radiance (pre-exposed units).
// sqrt(up) * (1 - 0.08*up) closely tracks pow(up, 0.45) without a transcendental pow per pixel.
fn env_radiance_base(d: vec3f, rough: f32) -> vec3f {
    let up = clamp(d.y, 0.0, 1.0);
    let up45 = sqrt(up) * (1.0 - 0.08 * up);
    let sky = mix(su.sky_horizon.xyz, su.sky_zenith.xyz, up45);
    let width = 0.03 + 0.5 * rough;
    let t = smoothstep(-width, width, d.y);
    return mix(su.ground_ambient.xyz, sky, t);
}

// Clip segment p0..p1 to the viewport rect [lo, hi]. Returns (s0, s1, valid, unused).
fn clip_segment_screen(p0: vec2f, p1: vec2f, lo: vec2f, hi: vec2f) -> vec4f {
    let d = p1 - p0;
    var t0 = 0.0;
    var t1 = 1.0;
    if (abs(d.x) < 1e-7) {
        if (p0.x < lo.x || p0.x > hi.x) { return vec4f(0.0); }
    } else {
        let a = (lo.x - p0.x) / d.x;
        let b = (hi.x - p0.x) / d.x;
        t0 = max(t0, min(a, b));
        t1 = min(t1, max(a, b));
    }
    if (abs(d.y) < 1e-7) {
        if (p0.y < lo.y || p0.y > hi.y) { return vec4f(0.0); }
    } else {
        let a = (lo.y - p0.y) / d.y;
        let b = (hi.y - p0.y) / d.y;
        t0 = max(t0, min(a, b));
        t1 = min(t1, max(a, b));
    }
    if (t1 - t0 <= 1e-4) { return vec4f(0.0); }
    return vec4f(t0, t1, 1.0, 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_ssr_trace(@builtin(global_invocation_id) gid: vec3u) {
    let out_dims = vec2i(textureDimensions(raw_out));
    if (gid.x >= u32(out_dims.x) || gid.y >= u32(out_dims.y)) { return; }
    let px = vec2i(gid.xy);
    let zero = vec4f(0.0, 0.0, 0.0, 0.0);

    let depth = textureLoad(scene_depth, px, 0);
    if (depth <= 0.0) { textureStore(raw_out, px, zero); return; }
    let nr = textureLoad(normal_rough_tex, px, 0);
    let rough = nr.a;
    let rough_cut = su.cfg2.w;
    if (rough > rough_cut) { textureStore(raw_out, px, zero); return; }

    var n = nr.rgb * 2.0 - 1.0;
    let nlen = length(n);
    if (nlen < 0.25) { textureStore(raw_out, px, zero); return; }
    n = n / nlen;

    let uv_px = (vec2f(px) + vec2f(0.5)) * su.render_size.zw;
    let ndc = vec2f(uv_px.x * 2.0 - 1.0, 1.0 - uv_px.y * 2.0);
    let wp_h = su.inv_view_proj * vec4f(ndc, depth, 1.0);
    let wp = wp_h.xyz / select(1.0, wp_h.w, abs(wp_h.w) > 1e-8);
    let to_cam = su.camera_pos.xyz - wp;
    let view_dist = length(to_cam);
    if (view_dist < 1e-3) { textureStore(raw_out, px, zero); return; }
    let V = to_cam / view_dist;
    let ndotv = clamp(dot(n, V), 0.0, 1.0);
    if (ndotv < 0.02) { textureStore(raw_out, px, zero); return; }
    let R = reflect(-V, n);
    if (dot(R, n) <= 0.0) { textureStore(raw_out, px, zero); return; }

    // Reflection importance: Schlick Fresnel * roughness gate * screen edge * grazing/planar masks.
    // Water is a dielectric (F0 0.02..0.05, not chrome metal); grazing Schlick naturally rises toward 1.0.
    // The smooth roughness ramp reaches zero well before rough_cut so damp shoreline pixels fade out cleanly.
    let gloss = 1.0 - smoothstep(0.06, 0.24, rough);
    // Ultra-smooth mirror lobes (clearcoat paint, automotive glass, chrome) keep strong planar weight even
    // on curved vertical/sloped panels; rougher damp walls/roads keep the restrained architectural mask.
    let mirror_gloss = 1.0 - smoothstep(0.045, 0.105, rough);
    let f0 = mix(mix(0.02, 0.05, gloss), 0.08, mirror_gloss);
    let oma = 1.0 - ndotv;
    let oma2 = oma * oma;
    let fresnel = f0 + (1.0 - f0) * (oma2 * oma2 * oma);
    let edge_uv = min(min(uv_px.x, 1.0 - uv_px.x), min(uv_px.y, 1.0 - uv_px.y));
    let edge_fade = smoothstep(0.0, 0.06, edge_uv);
    let grazing = smoothstep(0.02, 0.18, ndotv);
    var planar_w = mix(0.22, 1.0, smoothstep(0.68, 0.92, n.y));
    planar_w = mix(planar_w, 0.92, mirror_gloss);
    let weight = clamp(fresnel * edge_fade * grazing * gloss * planar_w * su.cfg.w, 0.0, 0.88);
    let replace_w = clamp(gloss * edge_fade * grazing * planar_w * su.cfg.w, 0.0, 1.0);
    if (weight <= 0.01) { textureStore(raw_out, px, zero); return; }

    // Nudge the ray origin off the surface along the normal to avoid immediate self-intersection.
    let origin = wp + n * (0.02 + 0.002 * view_dist);
    let max_dist = max(su.cfg.y, 0.5);
    let near_eps = max(su.camera_pos.w * 1.5, 1e-3);
    let clip_o = su.view_proj * vec4f(origin, 1.0);
    let clip_end = su.view_proj * vec4f(origin + R * max_dist, 1.0);
    if (clip_o.w <= near_eps) {
        textureStore(raw_out, px, zero);
        return;
    }
    // Clip the ray end before the near plane when it points behind the camera.
    var t_end = max_dist;
    if (clip_end.w <= near_eps) {
        let w0 = clip_o.w;
        let w1 = clip_end.w;
        let denom = w0 - w1;
        if (denom <= 1e-5) { textureStore(raw_out, px, zero); return; }
        t_end = max_dist * clamp((w0 - near_eps) / denom, 0.0, 1.0) * 0.999;
        if (t_end <= 1e-3) { textureStore(raw_out, px, zero); return; }
    }
    let end_point = origin + R * t_end;
    let c0 = su.view_proj * vec4f(origin, 1.0);
    let c1 = su.view_proj * vec4f(end_point, 1.0);
    if (c0.w <= 1e-5 || c1.w <= 1e-5) { textureStore(raw_out, px, zero); return; }

    let uv0 = vec2f(c0.x / c0.w * 0.5 + 0.5, 0.5 - (c0.y / c0.w) * 0.5);
    let uv1 = vec2f(c1.x / c1.w * 0.5 + 0.5, 0.5 - (c1.y / c1.w) * 0.5);
    let rs = su.render_size.xy;
    let rs_i = vec2i(rs);
    let pix0 = uv0 * rs;
    let pix1 = uv1 * rs;
    let clipped = clip_segment_screen(pix0, pix1, vec2f(0.0), rs);
    if (clipped.z < 0.5) { textureStore(raw_out, px, zero); return; }
    let d0 = clamp(c0.z / c0.w, 1e-5, 1.0);
    let d1 = clamp(c1.z / c1.w, 1e-5, 1.0);
    // Reverse-Z infinite perspective depth d = near / view_distance; along a projected 3D line,
    // 1/view_distance (and therefore d) is affine in screen space. Interpolate depth directly.
    let d_clip0 = mix(d0, d1, clipped.x);
    let d_clip1 = mix(d0, d1, clipped.y);
    let line0 = pix0 + (pix1 - pix0) * clipped.x;
    let line1 = pix0 + (pix1 - pix0) * clipped.y;
    let ray_vec = line1 - line0;
    let ray_len = length(ray_vec);
    let line_denom = dot(ray_vec, ray_vec);
    if (ray_len < 0.5 || line_denom < 1e-6) { textureStore(raw_out, px, zero); return; }

    // Screen-space hierarchical Hi-Z traversal. Reverse-Z depth is affine in screen space along the
    // projected 3D ray; every point on the clipped screen line maps exactly to the corresponding depth
    // sample of the reflection ray.
    // Full ladder on mirror-gloss surfaces; matte-ish damp pixels (gloss -> 0) get a short budget for the
    // subtle soft catch instead of paying the full puddle trace cost across the whole asphalt street.
    let max_iters = u32(clamp(su.cfg.x * mix(0.25, 1.0, gloss), 4.0, 64.0));
    let max_level = i32(clamp(su.cfg3.x, 0.0, 7.0));
    let inv_rx = select(0.0, 1.0 / ray_vec.x, abs(ray_vec.x) > 1e-6);
    let inv_ry = select(0.0, 1.0 / ray_vec.y, abs(ray_vec.y) > 1e-6);
    let d_slope = d_clip1 - d_clip0;
    let eps_s = 0.01 / max(ray_len, 1.0);
    var level: i32 = 0;
    var pos = line0;
    var s = 0.0;
    var hit = false;
    var hit_px = vec2i(0);
    let start_px = clamp(vec2i(floor(line0)), vec2i(0), rs_i - vec2i(1));

    for (var iter = 0u; iter < max_iters; iter = iter + 1u) {
        if (any(pos < vec2f(0.0)) || any(pos >= rs)) { break; }
        let pix_i = clamp(vec2i(floor(pos)), vec2i(0), rs_i - vec2i(1));
        let d_ray = d_clip0 + d_slope * s;

        let shift = u32(level);
        let cs_u = 1u << shift;
        let cs_f = f32(cs_u);
        let cell = vec2i(pix_i.x >> shift, pix_i.y >> shift);
        let cell_max = textureLoad(hiz_tex, cell, level).r;

        // Conservative empty test over the whole cell span: the ray is empty only if it stays in front of
        // the nearest occluder at both the cell entry and exit (reverse-Z grows toward the camera).
        var s_exit = 2.0;
        if (inv_rx != 0.0) {
            let bx = f32(select(cell.x, cell.x + 1, ray_vec.x > 0.0)) * cs_f;
            s_exit = min(s_exit, (bx - line0.x) * inv_rx);
        }
        if (inv_ry != 0.0) {
            let by = f32(select(cell.y, cell.y + 1, ray_vec.y > 0.0)) * cs_f;
            s_exit = min(s_exit, (by - line0.y) * inv_ry);
        }
        let s_exit_c = clamp(s_exit, 0.0, 1.0);
        let d_exit = d_clip0 + d_slope * s_exit_c;
        let potential = cell_max > 0.0 && (d_ray <= cell_max + 1e-6 || d_exit <= cell_max + 1e-6);

        if (potential) {
            if (level > 0) {
                level = level - 1;
                continue; // descend into the child cell without advancing
            }
            let scene_d = textureLoad(scene_depth, pix_i, 0);
            // At full-res cell size the crossing may occur between the cell entry and exit samples
            // (thin/silhouette surfaces): test the deeper of the two so potential hits resolve here
            // instead of re-triggering on every pixel along a grazing silhouette.
            let d_test = min(d_ray, d_exit);
            if (scene_d > 0.0 && d_test <= scene_d + 1e-6) {
                // Exact reverse-Z thickness in linear camera distance (metres behind the surface).
                let near = max(su.camera_pos.w, 1e-4);
                let lin_r = near / max(d_test, 1e-5);
                let lin_s = near / max(scene_d, 1e-5);
                let behind = lin_r - lin_s;
                let thick = 0.10 + 0.012 * lin_r;
                if (behind > thick) { break; } // ray passed well behind foreground occluder -> miss
                if (length(pos - line0) < 0.5 && all(pix_i == start_px)) { break; } // self-hit guard
                // Reject back-faced hits: a visible front face must face the incoming reflection ray.
                let nrh = textureLoad(normal_rough_tex, pix_i, 0);
                var nh = nrh.rgb * 2.0 - 1.0;
                let nhl = length(nh);
                var back = 0.0;
                if (nhl > 0.1) { back = dot(R, nh / nhl); }
                if (back > 0.05) { break; }
                hit = true;
                hit_px = pix_i;
                break;
            }
            // Level-0 false positive (nearest surface elsewhere in a coarse cell): advance and continue.
        }

        // Empty cell: step to the exit boundary of this cell along the screen-space ray, then ascend past
        // every parent boundary crossed by the step (avoids testing cells already behind the ray).
        // Always nudge past the cell boundary so floor(new_pos) moves into the next cell immediately
        // (landing exactly on the boundary would make the next iteration re-test the same cell).
        let s_next = max(s_exit, s) + eps_s;
        if (s_next >= 1.0) { break; }
        let new_pos = line0 + ray_vec * s_next;
        let new_pix = vec2i(floor(new_pos));
        while (level < max_level) {
            let pshift = u32(level + 1);
            if ((pix_i.x >> pshift) != (new_pix.x >> pshift) || (pix_i.y >> pshift) != (new_pix.y >> pshift)) {
                level = level + 1;
            } else {
                break;
            }
        }
        pos = new_pos;
        s = s_next;
    }

    // Misses add nothing: forward already shaded the pixel with the true analytic ambient specular, so a
    // synthetic fallback here would only turn screen-border misses into over-bright chrome.
    if (!hit) {
        textureStore(raw_out, px, zero);
        return;
    }
    let hit_uv = (vec2f(hit_px) + vec2f(0.5)) * su.render_size.zw;
    let hit_edge = min(min(hit_uv.x, 1.0 - hit_uv.x), min(hit_uv.y, 1.0 - hit_uv.y));
    let hit_fade = smoothstep(0.0, 0.05, hit_edge);
    if (hit_fade <= 1e-4) {
        textureStore(raw_out, px, zero);
        return;
    }
    let refl_raw = max(textureLoad(source_tex, hit_px, 0).rgb, vec3f(0.0));
    let refl_luma = dot(refl_raw, vec3f(0.2126, 0.7152, 0.0722));
    let refl_soft = refl_raw / (1.0 + refl_luma * 0.04);
    let hit_col = clamp(refl_soft, vec3f(0.0), vec3f(su.cfg.z));

    // Energy-conserving replacement: forward already added analytic ambient specular, so subtract a
    // conservative split-sum specular estimate once where SSR replaces the specular lobe, then add the
    // screen-space hit at the water Fresnel weight. Clamp the subtraction to a fraction of the pixel's own
    // scene radiance so dark reflections only dim the specular lobe and never crush the diffuse road to black.
    let ambient_est = env_radiance_base(R, rough);
    let scene_px = max(textureLoad(source_tex, px, 0).rgb, vec3f(0.0));
    let ambient_spec = min(ambient_est * fresnel * replace_w, scene_px * 0.45);
    let delta = (hit_col * weight - ambient_spec) * hit_fade;
    if (any(delta != delta)) { textureStore(raw_out, px, zero); return; }
    textureStore(raw_out, px, vec4f(delta, weight * hit_fade));
}
#endif // KERNEL_SSR_TRACE

#ifdef KERNEL_SSR_TEMPORAL
@group(0) @binding(0) var<uniform> su: SsrUniform;
@group(0) @binding(1) var raw_tex: texture_2d<f32>;
@group(0) @binding(2) var hist_tex: texture_2d<f32>;
@group(0) @binding(3) var vel_tex: texture_2d<f32>;
@group(0) @binding(4) var hist_samp: sampler;
@group(0) @binding(5) var hist_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_ssr_temporal(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec2i(textureDimensions(hist_out));
    if (gid.x >= u32(dims.x) || gid.y >= u32(dims.y)) { return; }
    let px = vec2i(gid.xy);
    let raw_c = textureLoad(raw_tex, px, 0);
    // Non-reflective surfaces clear history immediately (prevents stale reflection ghosts when wetness drops
    // or the camera uncovers a dry/matte surface).
    if (raw_c.a <= 1e-5) {
        textureStore(hist_out, px, vec4f(0.0));
        return;
    }
    var out_v = raw_c;
    if (su.cfg2.z > 0.5) {
        let vel = textureLoad(vel_tex, px, 0).xy;
        let uv = (vec2f(px) + vec2f(0.5)) * su.render_size.zw;
        let prev_uv = uv - vel;
        if (all(prev_uv > vec2f(0.0)) && all(prev_uv < vec2f(1.0))) {
            // 5-tap cross neighbourhood colour box from the current trace for variance-style history clamping.
            var bmin = raw_c.rgb;
            var bmax = raw_c.rgb;
            var amin = raw_c.a;
            var amax = raw_c.a;
            let offs = array<vec2i, 4>(vec2i(1, 0), vec2i(-1, 0), vec2i(0, 1), vec2i(0, -1));
            for (var k = 0u; k < 4u; k = k + 1u) {
                let q = clamp(px + offs[k], vec2i(0), dims - vec2i(1));
                let t = textureLoad(raw_tex, q, 0);
                bmin = min(bmin, t.rgb);
                bmax = max(bmax, t.rgb);
                amin = min(amin, t.a);
                amax = max(amax, t.a);
            }
            let pad = max((bmax - bmin) * 0.18, vec3f(1e-4));
            bmin = bmin - pad;
            bmax = bmax + pad;
            let pad_a = max((amax - amin) * 0.18, 1e-4);
            amin = max(amin - pad_a, 0.0);
            amax = min(amax + pad_a, 1.0);
            let hraw = textureSampleLevel(hist_tex, hist_samp, prev_uv, 0.0);
            let h_rgb = clamp(hraw.rgb * su.cfg2.y, bmin, bmax);
            let h_a = clamp(hraw.a, amin, amax);
            let vel_px = length(vel * su.render_size.xy);
            let alpha = mix(0.12, 0.38, smoothstep(1.0, 12.0, vel_px));
            out_v = vec4f(mix(h_rgb, raw_c.rgb, alpha), mix(h_a, raw_c.a, alpha));
        }
    }
    if (any(out_v != out_v)) { out_v = vec4f(0.0); }
    textureStore(hist_out, px, out_v);
}
#endif // KERNEL_SSR_TEMPORAL

#ifdef KERNEL_SSR_COMPOSITE
@group(0) @binding(0) var<uniform> su: SsrUniform;
@group(0) @binding(1) var hist_tex: texture_2d<f32>;
@group(0) @binding(2) var normal_rough_tex: texture_2d<f32>;
@group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(0) @binding(4) var scene_src: texture_2d<f32>;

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let dims = vec2i(su.render_size.xy);
    let px = clamp(vec2i(in.pos.xy), vec2i(0), dims - vec2i(1));
    let scene = textureLoad(scene_src, px, 0);
    let c = textureLoad(hist_tex, px, 0);
    if (c.a <= 1e-5) { return scene; }
    let nr = textureLoad(normal_rough_tex, px, 0);
    let rough = nr.a;
    // Hard roughness cutoff: matte asphalt is never smeared by screen-space reflection blur.
    if (rough > su.cfg2.w) { return scene; }
    var delta = c.rgb;

    // 0 blur on mirror puddles (roughness < 0.08). On damp surfaces (0.08..0.32) a narrow 3x3
    // normal/depth-aware bilateral kernel grows gently with roughness to soften sub-pixel ripple noise.
    let radius = clamp((rough - 0.08) * 4.0, 0.0, 1.25);
    if (radius > 0.01 && c.a > 0.01) {
        let near = max(su.camera_pos.w, 1e-4);
        let depth_c = textureLoad(scene_depth, px, 0);
        let lin_c = near / max(depth_c, 1e-5);
        let nraw_c = nr.rgb * 2.0 - 1.0;
        let nl_c = length(nraw_c);
        let n_c = select(vec3f(0.0, 1.0, 0.0), nraw_c / max(nl_c, 1e-4), nl_c > 0.1);
        let sigma2 = max(radius * radius, 0.05);
        var sum = delta;
        var wsum = 1.0;
        for (var dy = -1; dy <= 1; dy = dy + 1) {
            for (var dx = -1; dx <= 1; dx = dx + 1) {
                if (dx == 0 && dy == 0) { continue; }
                let q = clamp(px + vec2i(dx, dy), vec2i(0), dims - vec2i(1));
                let nq = textureLoad(normal_rough_tex, q, 0);
                if (nq.a > su.cfg2.w) { continue; }
                let nraw_q = nq.rgb * 2.0 - 1.0;
                let nl_q = length(nraw_q);
                let n_q = select(vec3f(0.0, 1.0, 0.0), nraw_q / max(nl_q, 1e-4), nl_q > 0.1);
                let nw = pow(clamp(dot(n_c, n_q), 0.0, 1.0), 8.0);
                let dq = textureLoad(scene_depth, q, 0);
                let lin_q = near / max(dq, 1e-5);
                let dw = exp(-abs(lin_q - lin_c) * 1.5);
                let rw = 1.0 - smoothstep(0.0, 0.12, abs(nq.a - rough));
                let dist2 = f32(dx * dx + dy * dy);
                let gw = exp(-dist2 / (2.0 * sigma2));
                let w = gw * nw * dw * rw;
                let t = textureLoad(hist_tex, q, 0);
                sum += t.rgb * w;
                wsum += w;
            }
        }
        delta = sum / max(wsum, 1e-5);
    }
    if (any(delta != delta)) { return scene; }
    return vec4f(max(scene.rgb + delta, vec3f(0.0)), scene.a);
}
#endif // KERNEL_SSR_COMPOSITE
