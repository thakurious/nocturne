// pbr.wgsl: Cook-Torrance BRDF building blocks (GGX NDF, height-correlated Smith visibility, Schlick Fresnel)
// with an energy-conserving Lambert diffuse and multiple-scattering specular compensation. Radiometry: radiance = brdf * E * NdotL.
// OWNER: render foundation. Requires surface.wgsl.

fn d_ggx(n_dot_h: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}
// V = G / (4 NdotL NdotV), height-correlated.
fn v_smith_ggx(n_dot_v: f32, n_dot_l: f32, a: f32) -> f32 {
    let a2 = a * a;
    let gv = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2);
    let gl = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-5);
}
fn f_schlick(f0: vec3f, v_dot_h: f32) -> vec3f {
    let f = pow(1.0 - clamp(v_dot_h, 0.0, 1.0), 5.0);
    return f0 + (vec3f(1.0) - f0) * f;
}

// View-dependent backlit transmission for organic materials (wings, ears, leaves, wax).
fn subsurface_transmission(l: vec3f, n: vec3f, v: vec3f, s: Surface) -> vec3f {
    if (s.subsurface <= 0.0) { return vec3f(0.0); }
    let back = clamp(dot(v, -l - n * 0.35), 0.0, 1.0);
    return s.subsurface * s.subsurface_color * s.diffuse * (pow(back, 3.0) / PI);
}

// Estevez-Kulla Charlie NDF for cloth/velvet sheen.
fn d_charlie(roughness: f32, n_dot_h: f32) -> f32 {
    let a = max(roughness * roughness, 0.001);
    let inv_a = 1.0 / a;
    let cos2h = n_dot_h * n_dot_h;
    let sin2h = max(1.0 - cos2h, 0.0078125);
    return (2.0 + inv_a) * pow(sin2h, inv_a * 0.5) / (2.0 * PI);
}

fn v_neubelt(n_dot_v: f32, n_dot_l: f32) -> f32 {
    return 1.0 / max(4.0 * (n_dot_v + n_dot_l - n_dot_v * n_dot_l), 1e-5);
}

// Reflected BRDF * NdotL for one light direction L (unit, towards the light). Multiply by the light's irradiance E.
fn brdf_cos(n: vec3f, v: vec3f, l: vec3f, s: Surface) -> vec3f {
    // Exact legacy path when no organic lobe is enabled: bit-identical and zero extra work.
    if (s.subsurface <= 0.0 && s.sheen <= 0.0) {
        let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
        if (n_dot_l <= 0.0) { return vec3f(0.0); }
        let h = normalize(v + l);
        let n_dot_v = max(dot(n, v), 1e-4);
        let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
        let v_dot_h = clamp(dot(v, h), 0.0, 1.0);
        let a = s.roughness * s.roughness;
        let f = f_schlick(s.f0, v_dot_h);
        let spec = d_ggx(n_dot_h, a) * v_smith_ggx(n_dot_v, n_dot_l, a) * f * s.energy_comp;
        // Energy conservation: light that was specularly reflected is not also diffusely reflected.
        let kd = (vec3f(1.0) - f) * s.diffuse;
        let base = kd / PI + spec;
        // Matte / uncoated surfaces skip the clearcoat lobe entirely (zero cost, bit-identical to single-layer PBR).
        if (s.clearcoat <= 0.0) { return base * n_dot_l; }
        // Top dielectric clearcoat: GGX D, height-correlated Smith V, dielectric F0 = 0.04. The coat transmits
        // (1 - clearcoat * F_coat) of the light into the base layer so energy is conserved across both layers.
        let ac = s.clearcoat_roughness * s.clearcoat_roughness;
        let fc = f_schlick(vec3f(0.04), v_dot_h);
        let coat = d_ggx(n_dot_h, ac) * v_smith_ggx(n_dot_v, n_dot_l, ac) * fc * s.clearcoat;
        let transmitted = vec3f(1.0) - fc * s.clearcoat;
        return (base * transmitted + coat) * n_dot_l;
    }
    let raw_nl = dot(n, l);
    let n_dot_l = clamp(raw_nl, 0.0, 1.0);
    let wrap_nl = clamp((raw_nl + s.subsurface) / (1.0 + s.subsurface), 0.0, 1.0);
    let trans = subsurface_transmission(l, n, v, s);
    if (n_dot_l <= 0.0) {
        // Backlit shadow side: only wrap diffuse (if any) and transmission remain.
        let kd = s.diffuse;
        return kd * (wrap_nl / PI) + trans;
    }
    let h = normalize(v + l);
    let n_dot_v = max(dot(n, v), 1e-4);
    let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
    let v_dot_h = clamp(dot(v, h), 0.0, 1.0);
    let a = s.roughness * s.roughness;
    let f = f_schlick(s.f0, v_dot_h);
    let spec = d_ggx(n_dot_h, a) * v_smith_ggx(n_dot_v, n_dot_l, a) * f * s.energy_comp;
    let kd = (vec3f(1.0) - f) * s.diffuse;
    var base = kd * (wrap_nl / PI) + spec * n_dot_l;
    if (s.sheen > 0.0) {
        let sheen_weight = s.sheen * (1.0 - clamp(s.metallic, 0.0, 1.0));
        let charlie = d_charlie(s.sheen_roughness, n_dot_h) * v_neubelt(n_dot_v, n_dot_l);
        base += s.sheen_color * (charlie * sheen_weight * n_dot_l);
    }
    if (s.clearcoat > 0.0) {
        let ac = s.clearcoat_roughness * s.clearcoat_roughness;
        let fc = f_schlick(vec3f(0.04), v_dot_h);
        let coat = d_ggx(n_dot_h, ac) * v_smith_ggx(n_dot_v, n_dot_l, ac) * fc * s.clearcoat;
        let transmitted = vec3f(1.0) - fc * s.clearcoat;
        base = base * transmitted + coat * n_dot_l;
    }
    return base + trans;
}

// Environment BRDF (uses the split-sum terms cached in Surface).
fn env_brdf(s: Surface) -> vec3f {
    return s.f0 * s.dfg.x + vec3f(s.dfg.y);
}
