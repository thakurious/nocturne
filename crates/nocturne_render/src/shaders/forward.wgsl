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
#include "interior_glass.wgsl"
#ifdef SKINNED
#include "skinned_common.wgsl"
#endif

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
#ifdef SKINNED
    @location(5) joints: vec4u,
    @location(6) weights: vec4f,
#endif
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
#ifdef SKINNED
    let si = skin_instances[in.inst];
    let cur_dq = skin_curr(si, in.joints, in.weights);
    let cur_local = dq_transform_point(cur_dq, in.pos);
    let p = skin_instance_position(si, cur_local, cur_local);
    let n = skin_inst_normal(si, normalize(dq_rotate(cur_dq.real, in.normal.xyz)));
    let t = normalize(skin_inst_dir(si, dq_rotate(cur_dq.real, in.tangent.xyz)));
    var o: VsOut;
    o.pos = p.clip;
    o.world = p.world;
    o.normal = n;
    o.tangent = vec4f(t, in.tangent.w);
#else
    let inst = instances[in.inst];
    // Zero wind must stop the wind sway completely (wind_offset still has a base amplitude at speed 0).
    let p = instance_position(inst, in.pos, select(0.0, in.color.a, length(G.wind.xy) > 1e-3));
    var o: VsOut;
    o.pos = p.clip;
    o.world = p.world;
    o.normal = inst_normal(inst, in.normal.xyz);
    o.tangent = vec4f(normalize(inst_dir(inst, in.tangent.xyz)), in.tangent.w);
#endif
    o.uv = in.uv;
    o.color = in.color;
    o.inst = in.inst;
    return o;
}

#ifdef FOLIAGE_CUTOUT
#define FOLIAGE_SEASON_WEATHER 1
#endif
#ifndef FOLIAGE_SEASON_WEATHER
#ifdef FOLIAGE_TWO_SIDED
#define FOLIAGE_SEASON_WEATHER 1
#endif
#endif
struct FsOut {
    @location(0) color: vec4f,
    // MRT attachment for SSR (Rgba8Unorm): rgb = world normal * 0.5 + 0.5, a = final roughness (after wetness/puddles).
    @location(1) normal_rough: vec4f,
}

fn make_fs_out(color: vec4f, n: vec3f, rough: f32) -> FsOut {
    var o: FsOut;
    o.color = color;
    let nl = length(n);
    let sn = select(vec3f(0.0, 1.0, 0.0), n / nl, nl > 1e-4);
    o.normal_rough = vec4f(sn * 0.5 + 0.5, clamp(rough, 0.0, 1.0));
    return o;
}

#ifdef FOLIAGE_TWO_SIDED
@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front_facing: bool) -> FsOut {
#else
@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front_facing: bool) -> FsOut {
#endif
    // Derivatives in uniform control flow (used by every textureSampleGrad below).
    let ddx_p = dpdx(in.world);
    let ddy_p = dpdy(in.world);
    let duvdx = dpdx(in.uv);
    let duvdy = dpdy(in.uv);

#ifdef SKINNED
    let si = skin_instances[in.inst];
    let inst_material = si.material;
    let inst_tint = si.tint;
    let inst_emissive = si.emissive;
    let inst_flags = si.flags;
    let inst_batch = si.batch_id;
    let inst_origin = vec3f(si.r0.w, si.r1.w, si.r2.w);
#else
    let inst = instances[in.inst];
    let inst_material = inst.material;
    let inst_tint = inst.tint;
    let inst_emissive = inst.emissive;
    let inst_flags = inst.flags;
    let inst_batch = inst.batch_id;
    let inst_origin = vec3f(inst.r0.w, inst.r1.w, inst.r2.w);
#endif
    // Screen-door fade-out: same pixel decision as prepass.wgsl so the depth-EQUAL test stays consistent.
    if (dither_discard(inst_tint.a, in.pos.xy)) { discard; }
    let m = materials[inst_material];
    let emissive = m.emissive.rgb * inst_emissive;

#ifdef FOLIAGE_CUTOUT
    if (foliage_cutout_discard(m, in.uv, duvdx, duvdy)) { discard; }
#endif

#ifdef FOLIAGE_TWO_SIDED
    var ng = normalize(in.normal);
    if (!front_facing) { ng = -ng; }
#else
    var ng = normalize(in.normal);
    if (!front_facing) { ng = -ng; }
#endif
    if (m.ids.y == 2u) {
        let glass = eval_interior_glass(
            m, in.world, ng, in.tangent, in.uv,
            ddx_p, ddy_p, duvdx, duvdy,
            in.pos, inst_tint.rgb, inst_emissive, inst_flags, inst_batch, inst_origin,
        );
        return make_fs_out(glass, ng, 0.06);
    }
    var mo = eval_material(inst_material, in.world, ng, in.tangent, in.uv, ddx_p, ddy_p, duvdx, duvdy, in.color, inst_tint.rgb);
#ifdef FOLIAGE_SEASON_WEATHER
    // Seasonal foliage tint (default [1,1,1] = neutral) + upward-facing snow dusting on boughs/leaves so
    // blizzard/winter forests read snow-laden instead of summer dark-green.
    mo.albedo = season_foliage_tint(mo.albedo, G.foliage_season_tint.rgb);
    let foliage_snow = clamp(G.weather2.x, 0.0, 1.0);
    if (foliage_snow > 0.1) {
        let snow_mask = foliage_snow * (0.26 + 0.74 * smoothstep(0.25, 0.80, ng.y));
        let snow_col = vec3f(0.78, 0.83, 0.89) * 0.88;
        mo.albedo = mix(mo.albedo, snow_col, snow_mask * 0.90);
        mo.roughness = mix(mo.roughness, 0.55, snow_mask * 0.8);
        mo.normal = normalize(mix(mo.normal, ng, snow_mask * 0.35));
    }
#endif

    let dbg = G.params.y;
    if (dbg == DEBUG_ALBEDO) { return make_fs_out(vec4f(mo.albedo, 1.0), mo.normal, mo.roughness); }
    if (dbg == DEBUG_NORMALS) { return make_fs_out(vec4f(mo.normal * 0.5 + 0.5, 1.0), mo.normal, mo.roughness); }
    if (dbg == DEBUG_ROUGHNESS) { return make_fs_out(vec4f(vec3f(mo.roughness), 1.0), mo.normal, mo.roughness); }
    if (dbg == DEBUG_METALLIC) { return make_fs_out(vec4f(vec3f(mo.metallic), 1.0), mo.normal, mo.roughness); }
    if (dbg == DEBUG_BATCH) { return make_fs_out(vec4f(hash_color(inst_batch), 1.0), mo.normal, mo.roughness); }

    if ((inst_flags & FLAG_UNLIT) != 0u) {
        return make_fs_out(vec4f(max(mo.albedo * emissive, vec3f(0.0)) * G.exposure.x, 1.0), mo.normal, mo.roughness);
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

    let s = make_surface_organic(
        mo.albedo, mo.roughness, mo.metallic, ao, ng, max(dot(n, v), 1e-3),
        mo.clearcoat, mo.clearcoat_roughness,
        mo.subsurface, mo.subsurface_color,
        mo.sheen, mo.sheen_roughness, mo.sheen_color,
    );

    // Key light (sun or moon), local lights, ambient: kept separate so the lighting debug views can isolate them.
    let sun_l = G.sun_dir.xyz;
    var sun_vis = sun_shadow(in.world, ng, view_depth);
    // Skip the contact-shadow march entirely when the key light contributes nothing (moonless/indoor night):
    // local lights still get their own contact shadow inside eval_local_lights.
    if (sun_vis > 0.01 && dot(G.sun_illum.xyz, vec3f(1.0)) > 1e-8 && (inst_flags & FLAG_VIEWMODEL) == 0u) {
        sun_vis *= contact_shadow(in.world, ng, view_depth);
    }
    var direct = brdf_cos(n, v, sun_l, s) * G.sun_illum.xyz * sun_vis;
    if (s.subsurface > 0.0) {
        // Soft shadow floor so thin organic wings/ears/membranes glow when backlit.
        let floor_vis = max(sun_vis, 0.22);
        if (floor_vis > sun_vis) {
            direct += subsurface_transmission(sun_l, n, v, s) * G.sun_illum.xyz * (floor_vis - sun_vis);
        }
    }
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
        if (dbg == DEBUG_SUN_SHADOW) { return make_fs_out(vec4f(vec3f(sun_vis) * mix(vec3f(1.0), shadow_layer_tint(in.world, ng), 0.35), 1.0), mo.normal, mo.roughness); }
        if (dbg == DEBUG_LIGHT_COUNT) {
            let c = f32(cluster_light_count(in.world));
            return make_fs_out(vec4f(clamp(c / 12.0, 0.0, 1.0), clamp(1.0 - abs(c - 4.0) / 6.0, 0.0, 1.0), clamp(1.0 - c / 4.0, 0.0, 1.0), 1.0), mo.normal, mo.roughness);
        }
        if (dbg == DEBUG_DIRECT_ONLY) { return make_fs_out(vec4f(max(direct, vec3f(0.0)) * G.exposure.x, 1.0), mo.normal, mo.roughness); }
        if (dbg == DEBUG_AMBIENT_ONLY) { return make_fs_out(vec4f(max(ambient, vec3f(0.0)) * G.exposure.x, 1.0), mo.normal, mo.roughness); }
        if (dbg == DEBUG_LOCAL_ONLY) { return make_fs_out(vec4f(max(local, vec3f(0.0)) * G.exposure.x, 1.0), mo.normal, mo.roughness); }
    }
    // Storm lightning flash: brief cool-white key light (diffuse + PBR specular glints on wet puddles).
    var flash_light = vec3f(0.0);
    let flash = clamp(G.weather2.y, 0.0, 1.0);
    if (flash > 0.001) {
        let flash_dir = normalize(vec3f(-0.30, 0.82, 0.35));
        // Scale the brief lightning illuminance so the flash stays readable at night and day alike.
        let flash_illum = vec3f(0.62, 0.76, 1.0) * (0.68 / max(G.exposure.x, 1e-4));
        flash_light = brdf_cos(n, v, flash_dir, s) * flash_illum * flash + ambient * (0.9 * flash);
    }
    var lo = direct + local + ambient + emissive + flash_light;
#ifdef FOLIAGE_CUTOUT
#ifdef FOLIAGE_TWO_SIDED
    // Transmitted sunlight through thin two-sided cut-out leaves; n is the shading normal facing the viewer.
    // Keep a partial-self-shadow floor so backlit canopies stay glowing instead of turning black.
    lo += mo.albedo * G.sun_illum.xyz * max(sun_vis, 0.22) * max(dot(-n, sun_l), 0.0) * MK.d.x / PI;
#endif
#endif
    // Pre-exposure (docs/WAVE2.md section 4): the HDR target holds exposed radiance.
    // SSR traces the visually effective glossy lobe: a clearcoat layer over a rougher base coat reflects
    // with the coat's own sharp roughness, not the base roughness underneath it.
    let ssr_rough = mix(mo.roughness, min(mo.roughness, mo.clearcoat_roughness), clamp(mo.clearcoat, 0.0, 1.0));
    return make_fs_out(vec4f(max(lo, vec3f(0.0)) * G.exposure.x, 1.0), mo.normal, ssr_rough);
}
