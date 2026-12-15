// ambient.wgsl: indirect light from the sky dome and the lit ground. OWNER: lighting (taken over from the atmosphere
// owner on 14 Dec: the LUT-sampling version cost about 5 ms per frame and was missing a 1/pi; see docs/WAVE2.md section 7).
//
// Everything expensive happens once per frame on the CPU (lighting.rs): the sky dome plus the sun-lit ground are
// integrated into an "ambient cube", six irradiance colours for the six axis directions, and three radiances
// (zenith, horizon, ground) for reflections. Per pixel this is one AO texture read and a little arithmetic.
// Requires common.wgsl, lighting_bindings.wgsl, surface.wgsl, pbr.wgsl.
#include "gtao_hooks.wgsl"

// Probe light for one grid: rgb = irradiance (klx) on a surface at `p` facing `n`, a = how far inside the grid
// the point is (0 at the edge and outside, 1 two probes in).
fn gi_grid(p: vec3f, n: vec3f, c: u32) -> vec4f {
    let o = G.gi_origin[c];
    if (o.w <= 0.0) { return vec4f(0.0); }
    let dims = vec3f(64.0, 8.0, 64.0);
    // Look a little way off the surface: probes are never inside walls, the surface itself often is between two.
    let g = (p + n * (0.3 * o.w) - o.xyz) / o.w;
    let edge = min(min(g.x, dims.x - 1.0 - g.x), min(min(g.y, dims.y - 1.0 - g.y), min(g.z, dims.z - 1.0 - g.z)));
    let w = clamp(edge * 0.5, 0.0, 1.0);
    if (w <= 0.0) { return vec4f(0.0); }
    let t = clamp(g, vec3f(0.0), dims - 1.0) + 0.5;
    let n2 = n * n;
    let fx = select(0.0, 1.0, n.x < 0.0);
    let fy = select(2.0, 3.0, n.y < 0.0);
    let fz = select(4.0, 5.0, n.z < 0.0);
    let v = (f32(c) * 8.0 + t.y) / 16.0;
    let wz = t.z / 64.0;
    let e = n2.x * textureSampleLevel(gi_probes, lin_samp, vec3f((fx * 64.0 + t.x) / 384.0, v, wz), 0.0).rgb
          + n2.y * textureSampleLevel(gi_probes, lin_samp, vec3f((fy * 64.0 + t.x) / 384.0, v, wz), 0.0).rgb
          + n2.z * textureSampleLevel(gi_probes, lin_samp, vec3f((fz * 64.0 + t.x) / 384.0, v, wz), 0.0).rgb;
    return vec4f(e, w);
}

// Irradiance from the world-wide ambient cube: what a surface with a clear view of the whole sky receives.
fn ambient_cube_irradiance(n: vec3f) -> vec3f {
    let n2 = n * n;
    let ix = select(0u, 1u, n.x < 0.0);
    let iy = select(2u, 3u, n.y < 0.0);
    let iz = select(4u, 5u, n.z < 0.0);
    return n2.x * G.ambient_cube[ix].xyz + n2.y * G.ambient_cube[iy].xyz + n2.z * G.ambient_cube[iz].xyz;
}

// Irradiance (klx) on a surface with unit normal `n`. Where probe light covers the shaded point (the caller set
// LIGHT_WORLD) it replaces the world-wide ambient: fine grid inside it, coarse grid beyond, global ambient past both.
fn ambient_irradiance(n: vec3f) -> vec3f {
    let open = ambient_cube_irradiance(n);
    if (G.gi_params.x <= 0.0 || LIGHT_WORLD.w <= 0.0) { return open; }
    let near = gi_grid(LIGHT_WORLD.xyz, n, 0u);
    var e = open;
    if (near.a < 1.0) {
        let far = gi_grid(LIGHT_WORLD.xyz, n, 1u);
        e = mix(open, far.rgb + G.ambient_fill.xyz, far.a);
    }
    e = mix(e, near.rgb + G.ambient_fill.xyz, near.a);
    return mix(open, e, G.gi_params.x);
}

// Radiance (kilonits) of the environment in direction `d`, blurred by `roughness`: a sky gradient above a soft
// horizon, the lit ground below it. Rougher surfaces see a wider, softer horizon.
fn ambient_radiance(d: vec3f, roughness: f32) -> vec3f {
    let up = clamp(d.y, 0.0, 1.0);
    let sky = mix(G.sky_horizon.xyz, G.sky_zenith.xyz, pow(up, 0.45));
    let width = 0.03 + 0.5 * roughness;
    let t = smoothstep(-width, width, d.y);
    return mix(G.ground_ambient.xyz, sky, t);
}

//   n: shading normal, v: unit vector towards the camera, ao: 0..1 occlusion (AO texture * material AO).
// The caller has set LIGHT_FRAG.
fn ambient_light(n: vec3f, v: vec3f, s: Surface, ao: f32) -> vec3f {
    // Bent normal from the AO pass (the direction most open to the sky) when it has data; it stops ambient light
    // leaking into corners from directions the surface cannot actually see.
    let uv = LIGHT_FRAG.xy * G.render_size.zw;
    let ao_texel = textureSampleLevel(ao_tex, lin_samp, uv, 0.0);
    let nd = normalize(mix(n, ao_bent_normal(ao_texel, n), 0.6));

    let n_dot_v = clamp(dot(n, v), 1e-3, 1.0);
    let ebrdf = env_brdf(s);

    // Diffuse: Lambert, radiance = albedo / pi * irradiance.
    let irradiance = ambient_irradiance(nd);
    let diffuse = s.diffuse * (vec3f(1.0) - ebrdf) * (irradiance / PI) * ao_multibounce(ao, s.albedo);

    // Specular: environment radiance along the reflection vector, pulled toward the normal as roughness grows.
    let r = reflect(-v, n);
    let rough2 = s.roughness * s.roughness;
    let spec_dir = normalize(mix(r, n, rough2));
    // The sky reflection is only as visible as the sky is from here: inside a room the probes report far less
    // light than the open sky gives, and the reflection dims by the same ratio. The ratio comes from the diffuse
    // lookup above (no second probe lookup: those texture reads were 1.7 ms of the frame when done twice).
    let open_n = ambient_cube_irradiance(nd);
    let lum_w = vec3f(0.2126, 0.7152, 0.0722);
    let sky_seen = clamp(dot(irradiance, lum_w) / max(dot(open_n, lum_w), 1e-6), 0.0, 1.0);
    let spec_env = mix(ambient_radiance(spec_dir, s.roughness), ambient_cube_irradiance(spec_dir) / PI, clamp(rough2 * 1.5, 0.0, 1.0)) * sky_seen;
    // Specular occlusion from AO (Lagarde) and from the geometric horizon (reflections cannot come from below the surface).
    let spec_occ = clamp(pow(n_dot_v + ao, exp2(-16.0 * s.roughness - 1.0)) - 1.0 + ao, 0.0, 1.0);
    let h = clamp(1.0 + dot(r, s.ng), 0.0, 1.0);
    let specular = spec_env * ebrdf * s.energy_comp * spec_occ * h * h;

    return diffuse + specular;
}
