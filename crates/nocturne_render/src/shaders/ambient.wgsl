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
//
// DDGI thin-wall leak guard: evaluate the 2x2x2 cell of enclosing probes and read both irradiance (rgb) and the
// packed per-face clearance (a, metres; 0 = invalid probe inside solid). Each corner is weighted by trilinear
// weight, smooth backface orientation and a visibility term that crushes probes whose clearance toward `p` is
// much smaller than the distance to `p` -- so a sunlit exterior probe cannot shine through a 35 cm cottage wall
// onto the room behind it.
fn gi_grid(p: vec3f, n: vec3f, c: u32) -> vec4f {
    let o = G.gi_origin[c];
    if (o.w <= 0.0) { return vec4f(0.0); }
    let dims = vec3f(64.0, 8.0, 64.0);
    // Bias gently off the surface along the normal, then clamp to the grid and fade near its boundary.
    let pb = p + n * (0.25 * o.w);
    let g = (pb - o.xyz) / o.w;
    let edge = min(min(g.x, dims.x - 1.0 - g.x), min(min(g.y, dims.y - 1.0 - g.y), min(g.z, dims.z - 1.0 - g.z)));
    let w = clamp(edge * 0.5, 0.0, 1.0);
    if (w <= 0.0) { return vec4f(0.0); }
    let gc = clamp(g, vec3f(0.0), dims - 1.0);
    let base = vec3i(floor(gc));
    let hi = vec3i(dims) - vec3i(1);
    let f = gc - vec3f(base);
    let n2 = n * n;
    let fx = select(0, 1, n.x < 0.0);
    let fy = select(2, 3, n.y < 0.0);
    let fz = select(4, 5, n.z < 0.0);
    let ybase = i32(c) * 8;
    var rgb = vec3f(0.0);
    var w_sum = 0.0;
    for (var k = 0u; k < 8u; k = k + 1u) {
        let dx = i32(k & 1u);
        let dy = i32((k >> 1u) & 1u);
        let dz = i32((k >> 2u) & 1u);
        let ix = clamp(base.x + dx, 0, hi.x);
        let iy = clamp(base.y + dy, 0, hi.y);
        let iz = clamp(base.z + dz, 0, hi.z);
        let tx = select(1.0 - f.x, f.x, dx == 1);
        let ty = select(1.0 - f.y, f.y, dy == 1);
        let tz = select(1.0 - f.z, f.z, dz == 1);
        let tri_w = tx * ty * tz;
        if (tri_w <= 0.0) { continue; }

        let probe_world = o.xyz + vec3f(f32(ix), f32(iy), f32(iz)) * o.w;
        let to_probe = probe_world - p;
        let dist = length(to_probe);
        let dnorm = to_probe / max(dist, 1e-4);
        let back_w = pow(clamp((dot(dnorm, n) + 1.0) * 0.5, 0.0, 1.0), 1.35) + 0.05;

        let t0 = textureLoad(gi_probes, vec3i(fx * 64 + ix, ybase + iy, iz), 0);
        let t1 = textureLoad(gi_probes, vec3i(fy * 64 + ix, ybase + iy, iz), 0);
        let t2 = textureLoad(gi_probes, vec3i(fz * 64 + ix, ybase + iy, iz), 0);
        let e = n2.x * t0.rgb + n2.y * t1.rgb + n2.z * t2.rgb;

        // Clearance along the probe's faces pointing toward p (probe -> p = -dnorm), blended smoothly over
        // the three axes so dominant-axis switches never crease flat walls diagonally.
        let toward = -dnorm;
        let fx_t = select(0, 1, toward.x < 0.0);
        let fy_t = select(2, 3, toward.y < 0.0);
        let fz_t = select(4, 5, toward.z < 0.0);
        var cl_x: f32;
        if (fx_t == fx) {
            cl_x = t0.a;
        } else {
            cl_x = textureLoad(gi_probes, vec3i(fx_t * 64 + ix, ybase + iy, iz), 0).a;
        }
        var cl_y: f32;
        if (fy_t == fy) {
            cl_y = t1.a;
        } else {
            cl_y = textureLoad(gi_probes, vec3i(fy_t * 64 + ix, ybase + iy, iz), 0).a;
        }
        var cl_z: f32;
        if (fz_t == fz) {
            cl_z = t2.a;
        } else {
            cl_z = textureLoad(gi_probes, vec3i(fz_t * 64 + ix, ybase + iy, iz), 0).a;
        }
        // Convert each axis clearance into the distance along the probe -> p ray (box exit distance) and
        // take the nearest: continuous across dominant-axis switches, so flat walls never crease diagonally,
        // while a solid wall in any direction still crushes the probe.
        let ax = abs(toward.x);
        let ay = abs(toward.y);
        let az = abs(toward.z);
        let rdx = cl_x / max(ax, 1e-4);
        let rdy = cl_y / max(ay, 1e-4);
        let rdz = cl_z / max(az, 1e-4);
        let probe_clear = min(rdx, min(rdy, rdz));
        let min_clearance = min(t0.a, min(t1.a, t2.a));
        var vis_w: f32;
        if (min_clearance <= 0.001) {
            vis_w = 0.0;
        } else {
            let crush = smoothstep(probe_clear * 0.85, probe_clear * 1.45 + 0.35, dist);
            vis_w = back_w * (1.0 - 0.86 * crush);
        }
        let corner_w = tri_w * vis_w;
        rgb += e * corner_w;
        w_sum += corner_w;
    }
    if (w_sum < 1e-4) {
        // Degenerate edge cell (all corners invalid or edge-on): fall back to one bilinear lookup so the
        // transition never pops to black.
        let t = gc + 0.5;
        let v = (f32(c) * 8.0 + t.y) / 16.0;
        let wz = t.z / 64.0;
        let e_b = n2.x * textureSampleLevel(gi_probes, lin_samp, vec3f((f32(fx) * 64.0 + t.x) / 384.0, v, wz), 0.0).rgb
                + n2.y * textureSampleLevel(gi_probes, lin_samp, vec3f((f32(fy) * 64.0 + t.x) / 384.0, v, wz), 0.0).rgb
                + n2.z * textureSampleLevel(gi_probes, lin_samp, vec3f((f32(fz) * 64.0 + t.x) / 384.0, v, wz), 0.0).rgb;
        return vec4f(e_b, w);
    }
    return vec4f(rgb / w_sum, w);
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
// horizon, the lit ground below it. Rougher surfaces see a wider, softer horizon. Glossy reflections additionally
// resolve a tighter horizon crease, a grounded (darkened) below-horizon bounce and a subtle bounded azimuthal
// skyline/light-strip modulation; matte and rough surfaces take the exact unmodified branch.
fn ambient_radiance(d: vec3f, roughness: f32) -> vec3f {
    let sharp = 1.0 - smoothstep(0.06, 0.18, roughness);
    let up = clamp(d.y, 0.0, 1.0);
    let sky_base = mix(G.sky_horizon.xyz, G.sky_zenith.xyz, pow(up, 0.45));
    // Low-elevation horizon band only: generic analytic silhouette/emitter pattern (pure bounded trig, no hash).
    let az = select(0.0, atan2(d.z, d.x), abs(d.x) + abs(d.z) > 1e-5);
    let band = smoothstep(0.0, 0.045, d.y) * (1.0 - smoothstep(0.40, 0.56, d.y));
    let towers = 0.5 + 0.5 * sin(az * 13.0 + 0.7) * cos(az * 5.0 - 0.4);
    let towers_fine = 0.5 + 0.5 * sin(az * 23.0 + 2.1) * sin(az * 7.0 + 1.3);
    let silhouette = mix(towers, towers_fine, 0.40);
    let light_strips = smoothstep(0.72, 0.96, 0.5 + 0.5 * sin(d.y * 42.0 + az * 9.0));
    let pattern = 0.55 + 0.34 * (silhouette - 0.5) + 0.20 * light_strips;
    let horizon_mod = clamp(1.0 + sharp * band * (pattern - 0.55), 0.45, 1.65);
    let sky = sky_base * horizon_mod;
    let width = mix(0.03 + 0.5 * roughness, 0.010 + 0.09 * roughness, sharp);
    let t = smoothstep(-width, width, d.y);
    // Downward-facing glossy curves see the dim ground bounce instead of full-brightness daylight ambient.
    // In bright sunlit ground conditions even 20% bounce reads as beige glare on clearcoat, so the horizon
    // crease ramps quickly into a deeply attenuated bounce for sharp lobes.
    let below = 1.0 - smoothstep(-0.22, 0.02, d.y);
    let ground_dark = G.ground_ambient.xyz * mix(1.0, 0.07, sharp * below);
    return mix(ground_dark, sky, t);
}

// Optional parallax box-projection correction for the reflection probe. Returns the
// probe-space lookup direction normalized; when box projection is off or no world
// position is available the raw reflection direction is returned unchanged.
fn reflection_probe_dir(r: vec3f, _roughness: f32) -> vec3f {
    let rlen = length(r);
    let d = select(vec3f(0.0, 0.0, 1.0), r / max(rlen, 1e-5), rlen > 1e-5);
    if (probe_data.params.w <= 0.5 || LIGHT_WORLD.w <= 0.5) { return d; }
    let ext = probe_data.extents.xyz;
    if (any(ext <= vec3f(1e-4))) { return d; }
    let p = LIGHT_WORLD.xyz - probe_data.center.xyz;
    let sgn = vec3f(select(-1.0, 1.0, d.x >= 0.0), select(-1.0, 1.0, d.y >= 0.0), select(-1.0, 1.0, d.z >= 0.0));
    let rinv = sgn / max(abs(d), vec3f(1e-4));
    let delta = sgn * ext - p;
    let t = max(min(min(delta.x * rinv.x, delta.y * rinv.y), delta.z * rinv.z), 0.0);
    let hit = p + d * t;
    let len2 = dot(hit, hit);
    return select(d, hit / max(sqrt(len2), 1e-5), len2 > 1e-8);
}

fn sample_reflection_probe(r: vec3f, roughness: f32) -> vec3f {
    if (probe_data.params.x <= 0.0) { return vec3f(0.0); }
    let dir = reflection_probe_dir(r, roughness);
    let max_mip = max(probe_data.params.y, 0.0);
    let lod = clamp(roughness, 0.0, 1.0) * max_mip;
    let col = textureSampleLevel(reflection_probe_tex, lin_samp, dir, lod).rgb;
    return max(col, vec3f(0.0)) * max(probe_data.params.z, 0.0);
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
    let probe_w = clamp(probe_data.params.x, 0.0, 1.0);
    var spec_env = mix(ambient_radiance(spec_dir, s.roughness), ambient_cube_irradiance(spec_dir) / PI, clamp(rough2 * 1.5, 0.0, 1.0)) * sky_seen;
    if (probe_w > 0.0) {
        spec_env = mix(spec_env, sample_reflection_probe(r, s.roughness), probe_w);
    }
    // Specular occlusion from AO (Lagarde) and from the geometric horizon (reflections cannot come from below the surface).
    let spec_occ = clamp(pow(n_dot_v + ao, exp2(-16.0 * s.roughness - 1.0)) - 1.0 + ao, 0.0, 1.0);
    let h = clamp(1.0 + dot(r, s.ng), 0.0, 1.0);
    let specular = spec_env * ebrdf * s.energy_comp * spec_occ * h * h;
    var base_amb = diffuse + specular;
    if (s.sheen > 0.0) {
        // Grazing cloth/velvet sheen picks up the surrounding environment at the silhouette.
        let grazing = pow(1.0 - n_dot_v, 3.0);
        let sheen_env = mix(ambient_radiance(spec_dir, s.sheen_roughness), ambient_cube_irradiance(spec_dir) / PI, clamp(s.sheen_roughness * s.sheen_roughness * 1.5, 0.0, 1.0)) * sky_seen;
        let sheen_amt = s.sheen * max(1.0 - s.metallic, 0.0) * grazing * (0.55 + 0.45 * ao);
        base_amb = base_amb + s.sheen_color * sheen_env * sheen_amt;
    }

    if (s.clearcoat <= 0.0) { return base_amb; }
    // Environment reflection of the top clearcoat layer: split-sum dielectric DFG at F0 = 0.04 along its own
    // sharper reflection direction, attenuating the base layers by the coat's reflected energy.
    let cc = s.clearcoat;
    let rc = s.clearcoat_roughness;
    let rc2 = rc * rc;
    let coat_dfg = dfg_approx(rc, n_dot_v);
    let coat_f = clamp(vec3f(0.04) * coat_dfg.x + vec3f(coat_dfg.y), vec3f(0.0), vec3f(1.0));
    let coat_dir = normalize(mix(r, n, rc2));
    var coat_env = mix(ambient_radiance(coat_dir, rc), ambient_cube_irradiance(coat_dir) / PI, clamp(rc2 * 1.5, 0.0, 1.0)) * sky_seen;
    if (probe_w > 0.0) {
        coat_env = mix(coat_env, sample_reflection_probe(r, rc), probe_w);
    }
    let coat_occ = clamp(pow(n_dot_v + ao, exp2(-16.0 * rc - 1.0)) - 1.0 + ao, 0.0, 1.0);
    let coat_h = clamp(1.0 + dot(r, s.ng), 0.0, 1.0);
    let coat_spec = coat_env * coat_f * coat_occ * coat_h * coat_h * cc;
    let transmitted = vec3f(1.0) - coat_f * cc;
    return base_amb * transmitted + coat_spec;
}
