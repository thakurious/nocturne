// local_lights.wgsl: point/spot lights through the froxel clusters built in passes/clusters.rs. OWNER: lighting.
// Requires lighting_bindings.wgsl, surface.wgsl, pbr.wgsl.

// Smooth finite-range window (Karis, "Real Shading in Unreal"): 1 at the light, exactly 0 at `radius`.
fn light_window(dist: f32, radius: f32) -> f32 {
    let x = clamp(dist / radius, 0.0, 1.0);
    let w = 1.0 - x * x * x * x;
    return w * w;
}

fn eval_one_light(l: GpuLight, world_pos: vec3f, n: vec3f, v: vec3f, s: Surface) -> vec3f {
    let to_light = l.pos_radius.xyz - world_pos;
    let d2 = dot(to_light, to_light);
    let r = l.pos_radius.w;
    if (d2 >= r * r) { return vec3f(0.0); }
    let dist = sqrt(d2);
    let ldir = to_light / max(dist, 1e-4);
    var atten = light_window(dist, r) / max(d2, 0.01); // inverse square, softened inside 10 cm
    if (l.color_kind.w > 0.5) {
        let cos_a = dot(-ldir, l.dir_cos.xyz);
        let t = clamp((cos_a - l.dir_cos.w) * l.spot_params.x, 0.0, 1.0);
        atten = atten * t * t * (3.0 - 2.0 * t);
    }
    if (atten <= 0.0) { return vec3f(0.0); }
    let base_atten = atten;
    var shadow_vis = 1.0;
    if (l.spot_params.y >= 0.0) {
        if (l.color_kind.w > 0.5) {
            shadow_vis = spot_shadow(u32(l.spot_params.y), world_pos, s.ng, ldir);
        } else {
            shadow_vis = point_shadow(u32(l.spot_params.y), l.pos_radius.xyz, world_pos, s.ng, ldir);
        }
        if (shadow_vis * base_atten <= 0.0 && s.subsurface <= 0.0) { return vec3f(0.0); }
    }
    let lit = brdf_cos(n, v, ldir, s) * l.color_kind.xyz * (base_atten * shadow_vis);
    if (s.subsurface <= 0.0 || shadow_vis >= 0.999) { return lit; }
    // Thin-wing / leaf backlit glow keeps a soft shadow floor even when the light is occluded.
    let floor_vis = max(shadow_vis, 0.22);
    return lit + subsurface_transmission(ldir, n, v, s) * l.color_kind.xyz * (base_atten * (floor_vis - shadow_vis));
}

// Must match passes/clusters.rs (CL_Z_NEAR, CL_Z_FAR).
const CL_Z_NEAR: f32 = 0.25;
const CL_Z_FAR: f32 = 320.0;
// Lights evaluated per pixel at most; binning keeps real counts far below this.
const CL_MAX_PER_PIXEL: u32 = 48u;

// Index of the froxel containing the current pixel (LIGHT_FRAG) at this view depth.
fn cluster_index(view_depth: f32) -> u32 {
    let d = clusters.dims;
    let tx = min(u32(max(LIGHT_FRAG.x, 0.0) * G.render_size.z * f32(d.x)), d.x - 1u);
    let ty = min(u32(max(LIGHT_FRAG.y, 0.0) * G.render_size.w * f32(d.y)), d.y - 1u);
    let scale = f32(d.z) / log2(CL_Z_FAR / CL_Z_NEAR);
    let zs = min(u32(max(log2(max(view_depth, CL_Z_NEAR) / CL_Z_NEAR) * scale, 0.0)), d.z - 1u);
    return (zs * d.y + ty) * d.x + tx;
}

// Number of lights in the current pixel's cluster (debug views).
fn cluster_light_count(world_pos: vec3f) -> u32 {
    let c = cluster_index(dot(world_pos - G.camera_pos.xyz, G.camera_fwd.xyz));
    return clusters.data[c * 2u + 1u];
}

// Radiance from all local lights reaching the viewer from `world_pos`.
//   n: shading normal (unit), v: unit vector towards the camera. The caller has set LIGHT_FRAG.
fn eval_local_lights(world_pos: vec3f, n: vec3f, v: vec3f, s: Surface) -> vec3f {
    let c = cluster_index(dot(world_pos - G.camera_pos.xyz, G.camera_fwd.xyz));
    let offset = clusters.data[c * 2u];
    let count = min(clusters.data[c * 2u + 1u], CL_MAX_PER_PIXEL);
    var sum = vec3f(0.0);
    var best = vec3f(0.0);
    var best_ldir = vec3f(0.0, 1.0, 0.0);
    var best_score = 0.0;
    for (var i = 0u; i < count; i = i + 1u) {
        let li = clusters.data[offset + i];
        let l = light_buf.lights[li];
        let contrib = eval_one_light(l, world_pos, n, v, s);
        sum = sum + contrib;
        let score = max(contrib.r, max(contrib.g, contrib.b));
        if (score > best_score) {
            best_score = score;
            best = contrib;
            let to_l = l.pos_radius.xyz - world_pos;
            best_ldir = to_l / max(length(to_l), 1e-4);
        }
    }
    // Local-light screen-space contact shadow on the brightest local light (night streetlamps, storefronts):
    // a short 6-step ray (~0.35 m reach) grounds objects with crisp seams the 512px shadow tiles miss.
    if (best_score > 1e-6 && G.quality.y != 0u) {
        let view_depth = dot(world_pos - G.camera_pos.xyz, G.camera_fwd.xyz);
        let vis = local_contact_shadow(world_pos, s.ng, best_ldir, view_depth);
        if (vis < 0.999) {
            sum = max(sum - best * (1.0 - vis), vec3f(0.0));
        }
    }
    return sum;
}
