// ssr.wgsl: W8-4A real-time screen-space reflections for wet puddles, wet asphalt, wet flagstones and glossy
// surfaces. Two kernels compiled as separate modules (only one kernel's bindings live at a time):
//   KERNEL_SSR_RAYMARCH  half-resolution compute: 28 jittered linear steps + 4 binary refinement steps
//                        along reflect(-V, N) against reverse-Z scene depth, premultiplied into Rgba16Float.
//   KERNEL_SSR_COMPOSITE fullscreen additive composite of the half-res reflection buffer onto scene_color.
// Inputs are pre-exposed HDR scene colour (ssr_src is a copy taken before this pass writes scene_color).

struct SsrUniform {
    inv_view_proj: mat4x4f,
    view_proj: mat4x4f,
    camera_pos: vec4f,
    render_size: vec4f, // w, h, 1/w, 1/h (render resolution)
    ssr_size: vec4f,    // w, h, 1/w, 1/h (half-resolution SSR buffer)
    cfg: vec4f,         // x frame index, y max march distance (m), z reflected HDR clamp, w strength
}

#ifdef KERNEL_SSR_RAYMARCH
@group(0) @binding(0) var<uniform> su: SsrUniform;
@group(0) @binding(1) var source_tex: texture_2d<f32>;
@group(0) @binding(2) var scene_depth: texture_depth_2d;
@group(0) @binding(3) var normal_rough_tex: texture_2d<f32>;
@group(0) @binding(4) var source_samp: sampler;
@group(0) @binding(5) var ssr_out: texture_storage_2d<rgba16float, write>;

fn ssr_ign(p: vec2f, frame: f32) -> f32 {
    let f = frame - floor(frame / 64.0) * 64.0;
    let q = p + vec2f(5.588238, 5.588238) * f;
    return fract(52.9829189 * fract(dot(q, vec2f(0.06711056, 0.00583715))));
}

fn ssr_project(p: vec3f) -> vec4f {
    // Returns (uv.x, uv.y, reverse-Z depth, clip.w).
    let c = su.view_proj * vec4f(p, 1.0);
    let inv_w = 1.0 / max(c.w, 1e-5);
    let ndc = c.xy * inv_w;
    return vec4f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, c.z * inv_w, c.w);
}

@compute @workgroup_size(8, 8, 1)
fn cs_ssr(@builtin(global_invocation_id) gid: vec3u) {
    let out_dims = vec2u(textureDimensions(ssr_out));
    if (gid.x >= out_dims.x || gid.y >= out_dims.y) { return; }
    let zero = vec4f(0.0, 0.0, 0.0, 0.0);
    let rs = su.render_size.xy;
    let rs_i = vec2i(rs);
    let uv = (vec2f(gid.xy) + vec2f(0.5)) * su.ssr_size.zw;
    let px = clamp(vec2i(uv * rs), vec2i(0), rs_i - vec2i(1));

    let depth = textureLoad(scene_depth, px, 0);
    if (depth <= 0.0) { textureStore(ssr_out, vec2i(gid.xy), zero); return; }

    let nr = textureLoad(normal_rough_tex, px, 0);
    let rough = nr.a;
    if (rough > 0.36) { textureStore(ssr_out, vec2i(gid.xy), zero); return; }
    var n = nr.rgb * 2.0 - 1.0;
    let nlen = length(n);
    if (nlen < 0.25) { textureStore(ssr_out, vec2i(gid.xy), zero); return; }
    n = n / nlen;
    // On wet puddles and rain-slicked horizontal surfaces, damp high-frequency micro-ripple normal
    // tilt slightly toward planar +Y so reflections stretch smoothly like liquid mirrors instead of
    // shattering into high-frequency confetti sparkles.
    let planar_mask = smoothstep(0.72, 0.94, n.y);
    let puddle_gloss = 1.0 - smoothstep(0.03, 0.24, rough);
    n = normalize(mix(n, vec3f(0.0, 1.0, 0.0), planar_mask * mix(0.42, 0.62, puddle_gloss)));

    // Reconstruct the shaded world position and view vector.
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let wp_h = su.inv_view_proj * vec4f(ndc, depth, 1.0);
    let wp = wp_h.xyz / wp_h.w;
    let to_cam = su.camera_pos.xyz - wp;
    let view_dist = length(to_cam);
    let V = to_cam / max(view_dist, 1e-4);
    let ndotv = clamp(dot(n, V), 0.0, 1.0);
    if (ndotv < 0.02) { textureStore(ssr_out, vec2i(gid.xy), zero); return; }
    let R = reflect(-V, n);
    if (dot(R, n) <= 0.0) { textureStore(ssr_out, vec2i(gid.xy), zero); return; }

    // Nudge the ray origin off the surface along the geometric normal to avoid immediate self-intersection.
    let origin = wp + n * (0.02 + 0.002 * view_dist);
    let max_dist = su.cfg.y;
    let step_len = max_dist / 28.0;
    let jitter = ssr_ign(vec2f(gid.xy), su.cfg.x);
    var t = step_len * (0.25 + 0.75 * jitter);
    var prev_t = 0.0;
    var prev_ray_d = 2.0;
    var prev_scene_d = -1.0;
    var prev_valid = false;
    var hit = false;
    var hit_uv = vec2f(0.0);

    for (var i = 0u; i < 28u; i = i + 1u) {
        let p = origin + R * t;
        let c = su.view_proj * vec4f(p, 1.0);
        if (c.w <= 0.0) { break; }
        let inv_w = 1.0 / c.w;
        let ndc_r = c.xy * inv_w;
        let uv_r = vec2f(ndc_r.x * 0.5 + 0.5, 0.5 - ndc_r.y * 0.5);
        if (any(uv_r < vec2f(0.0)) || any(uv_r > vec2f(1.0))) { break; }
        let ray_d = c.z * inv_w;
        let px_r = clamp(vec2i(uv_r * rs), vec2i(0), rs_i - vec2i(1));
        let scene_d = textureLoad(scene_depth, px_r, 0);
        // Reverse-Z: larger depth is nearer. A crossing happens when the ray goes from in front of
        // the scene surface (ray_d > scene_d) to behind/at it (ray_d <= scene_d) within a finite
        // surface thickness so rays passing behind thin poles/signs do not spark against sky/walls.
        let thick = max(scene_d * 0.16, 0.0008);
        if (prev_valid && scene_d > 0.0 && ray_d <= scene_d && (scene_d - ray_d) < thick && prev_ray_d > prev_scene_d) {
            var lo = prev_t;
            var hi = t;
            for (var k = 0u; k < 4u; k = k + 1u) {
                let mid = 0.5 * (lo + hi);
                let pm = origin + R * mid;
                let cm = su.view_proj * vec4f(pm, 1.0);
                if (cm.w > 0.0) {
                    let im = 1.0 / cm.w;
                    let nm = cm.xy * im;
                    let uvm = vec2f(nm.x * 0.5 + 0.5, 0.5 - nm.y * 0.5);
                    if (all(uvm >= vec2f(0.0)) && all(uvm <= vec2f(1.0))) {
                        let pmm = clamp(vec2i(uvm * rs), vec2i(0), rs_i - vec2i(1));
                        let d_s = textureLoad(scene_depth, pmm, 0);
                        let d_r = cm.z * im;
                        if (d_s > 0.0 && d_r <= d_s) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    } else {
                        lo = mid;
                    }
                }
            }
            let th = 0.5 * (lo + hi);
            let ph = origin + R * th;
            let ch = su.view_proj * vec4f(ph, 1.0);
            if (ch.w > 0.0) {
                let ih = 1.0 / ch.w;
                let nh = ch.xy * ih;
                let uvh = vec2f(nh.x * 0.5 + 0.5, 0.5 - nh.y * 0.5);
                if (all(uvh >= vec2f(0.0)) && all(uvh <= vec2f(1.0))) {
                    let pxh = clamp(vec2i(uvh * rs), vec2i(0), rs_i - vec2i(1));
                    if (textureLoad(scene_depth, pxh, 0) > 0.0) {
                        hit = true;
                        hit_uv = uvh;
                    }
                }
            }
            break;
        }
        prev_valid = true;
        prev_t = t;
        prev_ray_d = ray_d;
        prev_scene_d = scene_d;
        t += step_len;
    }
    if (!hit) { textureStore(ssr_out, vec2i(gid.xy), zero); return; }

    // Reflected HDR radiance with gentle soft-knee rolloff so bright neon signs stay richly
    // saturated (magenta/cyan/amber) in wet reflections without clipping to white speckles.
    let refl_raw = max(textureSampleLevel(source_tex, source_samp, hit_uv, 0.0).rgb, vec3f(0.0));
    let refl_luma = dot(refl_raw, vec3f(0.2126, 0.7152, 0.0722));
    let refl_soft = refl_raw / (1.0 + refl_luma * 0.16);
    let refl = clamp(refl_soft, vec3f(0.0), vec3f(min(su.cfg.z, 3.2)));

    // Schlick Fresnel, boosted smoothly on glossy wet surfaces; grazing/screen-edge fades and roughness falloff.
    let glossy = 1.0 - smoothstep(0.03, 0.28, rough);
    let f0 = mix(0.04, 0.26, glossy);
    let fresnel = f0 + (1.0 - f0) * pow(1.0 - ndotv, 5.0);
    let rough_w = 1.0 - smoothstep(0.03, 0.38, rough);
    let edge_dist = min(min(hit_uv.x, 1.0 - hit_uv.x), min(hit_uv.y, 1.0 - hit_uv.y));
    let edge_fade = smoothstep(0.0, 0.07, edge_dist);
    let grazing = smoothstep(0.02, 0.18, ndotv);
    let planar_w = mix(0.24, 1.0, smoothstep(0.68, 0.92, n.y));
    let weight = clamp(fresnel * edge_fade * grazing * rough_w * planar_w * su.cfg.w, 0.0, 0.88);
    textureStore(ssr_out, vec2i(gid.xy), vec4f(refl * weight, weight));
}
#endif // KERNEL_SSR_RAYMARCH

#ifdef KERNEL_SSR_COMPOSITE
@group(0) @binding(0) var<uniform> su: SsrUniform;
@group(0) @binding(1) var ssr_tex: texture_2d<f32>;
@group(0) @binding(2) var ssr_samp: sampler;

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
    let uv = in.pos.xy * su.render_size.zw;
    // 9-tap anisotropic Gaussian blur on the half-res premultiplied reflection buffer (slightly
    // stretched vertically like real rain-slicked asphalt reflections) to eliminate raymarch speckle.
    let dx = su.ssr_size.z * 1.45;
    let dy = su.ssr_size.w * 2.55;
    var acc = textureSampleLevel(ssr_tex, ssr_samp, uv, 0.0).rgb * 0.22;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f( dx, 0.0), 0.0).rgb * 0.12;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f(-dx, 0.0), 0.0).rgb * 0.12;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f(0.0,  dy), 0.0).rgb * 0.13;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f(0.0, -dy), 0.0).rgb * 0.13;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f( dx,  dy), 0.0).rgb * 0.07;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f(-dx,  dy), 0.0).rgb * 0.07;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f( dx, -dy), 0.0).rgb * 0.07;
    acc += textureSampleLevel(ssr_tex, ssr_samp, uv + vec2f(-dx, -dy), 0.0).rgb * 0.07;
    return vec4f(max(acc, vec3f(0.0)), 0.0);
}
#endif // KERNEL_SSR_COMPOSITE
