// gtao_hooks.wgsl: helpers for CONSUMERS of the AO texture (group 1 binding 5, Rgba8Unorm at render resolution).
// OWNER: AO/temporal/post engineer. Pure functions, no bindings: include from any shader that samples `ao_tex`.
//
// Texel layout:  rgb = world-space bent normal * 0.5 + 0.5  (zero vector when there is no data: AO off, sky, first-person weapon)
//                a   = ambient occlusion, 1 = open.
// Typical use (forward / ambient):
//     let t = textureSampleLevel(ao_tex, lin_samp, uv, 0.0);
//     let ao = t.a;                                        // plain visibility
//     let bent = ao_bent_normal(t, geometric_normal);      // falls back to the geometric normal when there is no data
//     let ao_ms = ao_multibounce(ao, albedo);              // colour-aware interreflection, DIFFUSE INDIRECT only

fn ao_bent_normal(t: vec4f, fallback: vec3f) -> vec3f {
    let b = t.rgb * 2.0 - 1.0;
    let l = dot(b, b);
    if (l < 0.25) {      // |b| < 0.5: no data (stub texture / sky / viewmodel)
        return fallback;
    }
    return b * inverseSqrt(l);
}

// Multi-bounce approximation (Jimenez et al.): a polynomial fit that puts back the light lost to near-field
// interreflection, dependent on albedo rho. Apply per colour channel to diffuse indirect only, never to direct light.
fn ao_multibounce(vis: f32, albedo: vec3f) -> vec3f {
    let a = 2.0404 * albedo - vec3f(0.3324);
    let b = -4.7951 * albedo + vec3f(0.6417);
    let c = 2.7552 * albedo + vec3f(0.6903);
    return max(vec3f(vis), ((vis * a + b) * vis + c) * vis);
}

fn hash_u32_g(v: vec3u) -> u32 {
    var h = (v.x * 0x8da6b343u) ^ (v.y * 0xd8163841u) ^ (v.z * 0xcb1ab31fu);
    h = h ^ (h >> 16u); h = h * 0x7feb352du;
    h = h ^ (h >> 15u); h = h * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return h;
}
