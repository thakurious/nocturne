// cloud_shadow.wgsl: sunlight attenuation by clouds at a world position. OWNER: atmosphere.
// Called by the lighting owner inside `sun_shadow` (shadow_sampling.wgsl), which is compiled into
// forward.wgsl's pipeline (groups 0/1/2 only): this file must stay self-contained on group 0 (`G`), no
// textures. It therefore approximates the actual cumulus density field (passes/clouds.rs's 3D noise,
// unreachable here) with an independent 2D hash-noise fbm using the same world-space frequency and wind
// drift, rather than sampling the real cloud buffer -- the shadow tracks wind/sun-angle/coverage correctly
// but is not texel-identical to what's visually overhead. See the final report.
//
// Q = P + sun_dir*(h_mid - P.y)/sun_dir.y projects the ground point onto the cloud-layer mid-plane along the
// light direction (docs/references/atmosphere-clouds-desert.md 3.3.8): at low sun elevation Q lands many km
// sunward of the camera, which is why the shadow pattern is centred on the sun's azimuth, not overhead.
fn ch_hash(p: vec2f) -> f32 {
    let h = dot(p, vec2f(127.1, 311.7));
    return fract(sin(h) * 43758.5453123);
}
fn ch_value_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let a = ch_hash(i);
    let b = ch_hash(i + vec2f(1.0, 0.0));
    let c = ch_hash(i + vec2f(0.0, 1.0));
    let d = ch_hash(i + vec2f(1.0, 1.0));
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
fn ch_fbm(p: vec2f) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < 4; i = i + 1) {
        sum += ch_value_noise(q) * amp;
        amp *= 0.5;
        q = q * 2.07 + vec2f(37.0, 11.0);
    }
    return sum;
}

fn cloud_shadow(world_pos: vec3f) -> f32 {
    let coverage = clamp(G.sky_zenith.w, 0.0, 1.0);
    if (coverage <= 0.001) { return 1.0; }
    let light_dir = G.sun_dir.xyz;
    if (abs(light_dir.y) < 0.03) { return 1.0; } // near-horizon light: the slab projection degenerates
    let h_mid = 3350.0;
    let t = (h_mid - world_pos.y) / light_dir.y;
    if (t <= 0.0) { return 1.0; }
    let q = world_pos.xz + light_dir.xz * t;
    let wind = G.wind.xy * G.time.x;
    let base = ch_fbm((q + wind * 40.0) * 0.00018);
    let dens = clamp((base - (1.0 - coverage)) / max(coverage, 0.05), 0.0, 1.0);
    // Optically thick cumulus blocks most, but not all, direct light (multiple scattering keeps a floor).
    return mix(1.0, 0.18, clamp(dens * 1.3, 0.0, 1.0));
}
