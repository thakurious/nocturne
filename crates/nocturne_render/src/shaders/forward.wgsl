// forward.wgsl: opaque PBR forward pass. Depth-EQUAL against the prepass. Calls the lighting hooks.
// OWNER: render foundation. Feature owners edit their hook files, not this one.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "surface.wgsl"
#include "pbr.wgsl"
#include "sky_model.wgsl"
#include "shadow_sampling.wgsl"
#include "local_lights.wgsl"
#include "ambient.wgsl"
#include "material_textures.wgsl"

#ifdef FOLIAGE_CUTOUT
// Coverage-preserving alpha test: scale the sampled alpha with the mip level so thin leaves do not vanish at range.
fn foliage_cutout_discard(m: Material, uv: vec2f, duvdx: vec2f, duvdy: vec2f) -> bool {
    var a = 0.0;
    var sz = 1.0;
    if (m.params.w > 0.5) {
        sz = f32(textureDimensions(tex_hero_albedo).x);
        a = textureSampleGrad(tex_hero_albedo, mat_samp, uv, m.ids.x, duvdx, duvdy).a;
    } else {
        sz = f32(textureDimensions(tex_albedo).x);
        a = textureSampleGrad(tex_albedo, mat_samp, uv, m.ids.x, duvdx, duvdy).a;
    }
    let lx = length(duvdx) * sz;
    let ly = length(duvdy) * sz;
    let mip = max(log2(max(max(lx, ly), 1e-8)), 0.0);
    return a * (1.0 + mip * 0.25) < m.detail.w;
}
#endif

struct VsIn {
    @builtin(instance_index) inst: u32,
    @location(0) pos: vec3f,
    @location(1) normal: vec4f,
    @location(2) tangent: vec4f,
    @location(3) uv: vec2f,
    @location(4) color: vec4f,
}
struct VsOut {
    @builtin(position) @invariant pos: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) tangent: vec4f,
    @location(3) uv: vec2f,
    @location(4) color: vec4f,
    @location(5) @interpolate(flat) inst: u32,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let inst = instances[in.inst];
    // Zero wind must stop the wind sway completely (wind_offset still has a base amplitude at speed 0).
    let p = instance_position(inst, in.pos, select(0.0, in.color.a, length(G.wind.xy) > 1e-3));
    var o: VsOut;
    o.pos = p.clip;
    o.world = p.world;
    o.normal = inst_normal(inst, in.normal.xyz);
    o.tangent = vec4f(normalize(inst_dir(inst, in.tangent.xyz)), in.tangent.w);
    o.uv = in.uv;
    o.color = in.color;
    o.inst = in.inst;
    return o;
}

#ifdef FOLIAGE_TWO_SIDED
@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
#else
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
#endif
    // Derivatives in uniform control flow (used by every textureSampleGrad below).
    let ddx_p = dpdx(in.world);
    let ddy_p = dpdy(in.world);
    let duvdx = dpdx(in.uv);
    let duvdy = dpdy(in.uv);

    let inst = instances[in.inst];
    // Screen-door fade-out: same pixel decision as prepass.wgsl so the depth-EQUAL test stays consistent.
    if (dither_discard(inst.tint.a, in.pos.xy)) { discard; }
    let m = materials[inst.material];
    let emissive = m.emissive.rgb * inst.emissive;

#ifdef FOLIAGE_CUTOUT
    if (foliage_cutout_discard(m, in.uv, duvdx, duvdy)) { discard; }
#endif

#ifdef FOLIAGE_TWO_SIDED
    var ng = normalize(in.normal);
    if (!front_facing) { ng = -ng; }
#else
    let ng = normalize(in.normal);
#endif
    let mo = eval_material(inst.material, in.world, ng, in.tangent, in.uv, ddx_p, ddy_p, duvdx, duvdy, in.color, inst.tint.rgb);

    let dbg = G.params.y;
    if (dbg == DEBUG_ALBEDO) { return vec4f(mo.albedo, 1.0); }
    if (dbg == DEBUG_NORMALS) { return vec4f(mo.normal * 0.5 + 0.5, 1.0); }
    if (dbg == DEBUG_ROUGHNESS) { return vec4f(vec3f(mo.roughness), 1.0); }
    if (dbg == DEBUG_METALLIC) { return vec4f(vec3f(mo.metallic), 1.0); }
    if (dbg == DEBUG_BATCH) { return vec4f(hash_color(inst.batch_id), 1.0); }

    if ((inst.flags & FLAG_UNLIT) != 0u) {
        return vec4f(max(mo.albedo * emissive, vec3f(0.0)) * G.exposure.x, 1.0);
    }

    // Flip normals on back faces of double-sided-looking geometry is not needed (opaque, back-face culled).
    LIGHT_FRAG = in.pos; // lighting hooks need the pixel position (docs: lighting_bindings.wgsl)
    LIGHT_WORLD = vec4f(in.world, 1.0); // and the world position, for probe light
    let view_vec = G.camera_pos.xyz - in.world;
    let v = normalize(view_vec);
    let n = mo.normal;
    let view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz);

    // Screen-space AO (render resolution, 1.0 = open).
    let uv_screen = in.pos.xy * G.render_size.zw;
    let ao_ss = textureSampleLevel(ao_tex, lin_samp, uv_screen, 0.0).a;
#ifdef FOLIAGE_CUTOUT
    // Thin cutout leaf cards overlap densely: soften screen-space GTAO so crowns are never crushed black.
    let ao = mix(1.0, ao_ss, 0.35) * mo.ao;
#else
    let ao = ao_ss * mo.ao;
#endif

    let s = make_surface(mo.albedo, mo.roughness, mo.metallic, ao, ng, max(dot(n, v), 1e-3));

    // Key light (sun or moon), local lights, ambient: kept separate so the lighting debug views can isolate them.
    let sun_l = G.sun_dir.xyz;
    var sun_vis = sun_shadow(in.world, ng, view_depth);
    if (sun_vis > 0.01 && (inst.flags & FLAG_VIEWMODEL) == 0u) {
        sun_vis *= contact_shadow(in.world, ng, view_depth);
    }
    let direct = brdf_cos(n, v, sun_l, s) * G.sun_illum.xyz * sun_vis;
    let local = eval_local_lights(in.world, n, v, s);
#ifdef FOLIAGE_CUTOUT
    // Upward-blended ambient normal lifts shadowed leaf undersides to rich deep canopy green.
    let n_amb = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.35));
    let ambient = ambient_light(n_amb, v, s, ao);
#else
    let ambient = ambient_light(n, v, s, ao);
#endif
    if (dbg >= DEBUG_SUN_SHADOW) {
        // Lighting debug views (display-referred; LightCount: blue = 0, green = 4, red = 12 or more).
        if (dbg == DEBUG_SUN_SHADOW) { return vec4f(vec3f(sun_vis) * mix(vec3f(1.0), shadow_layer_tint(in.world, ng), 0.35), 1.0); }
        if (dbg == DEBUG_LIGHT_COUNT) {
            let c = f32(cluster_light_count(in.world));
            return vec4f(clamp(c / 12.0, 0.0, 1.0), clamp(1.0 - abs(c - 4.0) / 6.0, 0.0, 1.0), clamp(1.0 - c / 4.0, 0.0, 1.0), 1.0);
        }
        if (dbg == DEBUG_DIRECT_ONLY) { return vec4f(max(direct, vec3f(0.0)) * G.exposure.x, 1.0); }
        if (dbg == DEBUG_AMBIENT_ONLY) { return vec4f(max(ambient, vec3f(0.0)) * G.exposure.x, 1.0); }
        if (dbg == DEBUG_LOCAL_ONLY) { return vec4f(max(local, vec3f(0.0)) * G.exposure.x, 1.0); }
    }
    var lo = direct + local + ambient + emissive;
#ifdef FOLIAGE_CUTOUT
#ifdef FOLIAGE_TWO_SIDED
    // Transmitted sunlight through thin two-sided cut-out leaves; n is the shading normal facing the viewer.
    // Keep a partial-self-shadow floor so backlit canopies stay glowing instead of turning black.
    lo += mo.albedo * G.sun_illum.xyz * max(sun_vis, 0.22) * max(dot(-n, sun_l), 0.0) * MK.d.x / PI;
#endif
#endif
    // Pre-exposure (docs/WAVE2.md section 4): the HDR target holds exposed radiance.
    return vec4f(max(lo, vec3f(0.0)) * G.exposure.x, 1.0);
}
