// surface.wgsl: the material parameters struct handed to every lighting hook.
// OWNER: render foundation. Hook authors read these fields; add new fields at the END only.

struct Surface {
    albedo: vec3f,      // linear base colour
    roughness: f32,     // perceptual roughness, clamped >= 0.045
    metallic: f32,
    ao: f32,            // texture AO * vertex alpha * screen-space AO (diffuse + specular occlusion input)
    f0: vec3f,          // specular reflectance at normal incidence
    diffuse: vec3f,     // albedo * (1 - metallic)
    ng: vec3f,          // geometric (unperturbed) world normal, for horizon occlusion
    energy_comp: vec3f, // multiple-scattering energy compensation factor (>= 1) applied to specular
    dfg: vec2f,         // split-sum environment BRDF scale/bias for this (roughness, NdotV)
    // Two-layer clearcoat (appended at the end per the Surface contract):
    clearcoat: f32,           // 0..1 coat weight (0 = off, skip the lobe cleanly)
    clearcoat_roughness: f32, // perceptual coat roughness, clamped >= 0.04
}

// Karis' analytic split-sum approximation (no LUT): returns (scale, bias) so that F_env = f0 * scale + bias.
fn dfg_approx(roughness: f32, n_dot_v: f32) -> vec2f {
    let c0 = vec4f(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4f(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
    return vec2f(-1.04, 1.04) * a004 + r.zw;
}

fn make_surface_coated(albedo: vec3f, roughness: f32, metallic: f32, ao: f32, ng: vec3f, n_dot_v: f32, clearcoat: f32, clearcoat_roughness: f32) -> Surface {
    var s: Surface;
    s.albedo = albedo;
    s.roughness = clamp(roughness, 0.045, 1.0);
    s.metallic = metallic;
    s.ao = ao;
    s.f0 = mix(vec3f(0.04), albedo, metallic);
    s.diffuse = albedo * (1.0 - metallic);
    s.ng = ng;
    s.dfg = dfg_approx(s.roughness, clamp(n_dot_v, 1e-3, 1.0));
    // Fdez-Aguera 2019: add back the energy lost by ignoring multiple scattering between microfacets.
    let e = s.dfg.x + s.dfg.y;
    s.energy_comp = vec3f(1.0) + s.f0 * (1.0 / max(e, 1e-3) - 1.0);
    s.clearcoat = clamp(clearcoat, 0.0, 1.0);
    s.clearcoat_roughness = clamp(clearcoat_roughness, 0.04, 1.0);
    return s;
}

fn make_surface(albedo: vec3f, roughness: f32, metallic: f32, ao: f32, ng: vec3f, n_dot_v: f32) -> Surface {
    return make_surface_coated(albedo, roughness, metallic, ao, ng, n_dot_v, 0.0, 0.08);
}
