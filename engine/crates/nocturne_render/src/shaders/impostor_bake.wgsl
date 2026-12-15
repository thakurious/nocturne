// impostor_bake.wgsl: orthographic lighting-independent capture of an impostor atlas plus cell-safe edge dilation.
// OWNER: wave 5 W5-9a.
//
// Two entry-point pairs live in this file:
//   vs_main / fs_main     render each ImpostorBakePart into a grid x grid atlas tile (albedo+alpha sRGB, normal+AO).
//                         Output is LIGHTING-INDEPENDENT: albedo*base_color*vertex_color and object-space normal + AO.
//   vs_dilate / fs_dilate fullscreen pass that copies the transient bake into the persistent atlas and bleeds opaque
//                         RGB + normal/AO into adjacent transparent texels strictly inside each tile's own bounds.
//
// Group 0 = frame (material table), group 2 = material textures, group 3 = bake/dilation resources.
#include "common.wgsl"

@group(2) @binding(0) var tex_albedo_bake: texture_2d_array<f32>;
@group(2) @binding(2) var tex_orm_bake: texture_2d_array<f32>;
@group(2) @binding(3) var mat_samp_bake: sampler;
@group(2) @binding(6) var tex_hero_albedo_bake: texture_2d_array<f32>;
@group(2) @binding(8) var tex_hero_orm_bake: texture_2d_array<f32>;

struct BakePartGpu {
    rows: array<vec4f, 3>,
    material: u32,
    cell: u32,
    flags: u32,
    alpha_cutoff: f32,
};
struct BakeCellGpu {
    view_proj: mat4x4f,
};
struct DilationParams {
    grid: u32,
    tile_size: u32,
    atlas_dim: u32,
    _pad: u32,
};

@group(3) @binding(0) var<storage, read> bake_parts: array<BakePartGpu>;
@group(3) @binding(1) var<storage, read> bake_cells: array<BakeCellGpu>;
@group(3) @binding(2) var dilate_albedo: texture_2d<f32>;
@group(3) @binding(3) var dilate_normal: texture_2d<f32>;
@group(3) @binding(4) var<uniform> dilate_params: DilationParams;
@group(3) @binding(5) var dilate_samp: sampler;

// ---------------------------------------------------------------------------------------------------------------
// Bake pass

struct BakeVsIn {
    @builtin(instance_index) part_idx: u32,
    @location(0) pos: vec3f,
    @location(1) normal: vec4f,
    @location(2) tangent: vec4f,
    @location(3) uv: vec2f,
    @location(4) color: vec4f,
};
struct BakeVsOut {
    @builtin(position) @invariant pos: vec4f,
    @location(0) obj_normal: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) obj_pos: vec3f,
    @location(4) @interpolate(flat) material: u32,
    @location(5) @interpolate(flat) cutoff: f32,
};

// Inverse-transpose of the part's 3x3 rows (cofactor form, same as common.wgsl inst_normal).
fn bake_normal(rows: array<vec4f, 3>, n: vec3f) -> vec3f {
    let c0 = vec3f(rows[0].x, rows[1].x, rows[2].x);
    let c1 = vec3f(rows[0].y, rows[1].y, rows[2].y);
    let c2 = vec3f(rows[0].z, rows[1].z, rows[2].z);
    let det = dot(c0, cross(c1, c2));
    let s = select(-1.0, 1.0, det >= 0.0);
    let v = (cross(c1, c2) * n.x + cross(c2, c0) * n.y + cross(c0, c1) * n.z) * s;
    let l = length(v);
    return select(vec3f(0.0, 1.0, 0.0), v / max(l, 1e-6), l > 1e-8);
}

@vertex
fn vs_main(in: BakeVsIn) -> BakeVsOut {
    let part = bake_parts[in.part_idx];
    let cell = bake_cells[part.cell];
    let h = vec4f(in.pos, 1.0);
    let obj_pos = vec3f(dot(part.rows[0], h), dot(part.rows[1], h), dot(part.rows[2], h));
    var o: BakeVsOut;
    o.pos = cell.view_proj * vec4f(obj_pos, 1.0);
    o.obj_normal = bake_normal(part.rows, in.normal.xyz);
    o.uv = in.uv;
    o.color = in.color;
    o.obj_pos = obj_pos;
    o.material = part.material;
    o.cutoff = part.alpha_cutoff;
    return o;
}

struct BakeSample {
    albedo: vec4f,
    orm: vec4f,
};

fn bake_albedo_sample(m: Material, layer: u32, uv: vec2f, dx: vec2f, dy: vec2f) -> vec4f {
    if (m.params.w > 0.5) {
        return textureSampleGrad(tex_hero_albedo_bake, mat_samp_bake, uv, layer, dx, dy);
    }
    return textureSampleGrad(tex_albedo_bake, mat_samp_bake, uv, layer, dx, dy);
}
fn bake_orm_sample(m: Material, layer: u32, uv: vec2f, dx: vec2f, dy: vec2f) -> vec4f {
    if (m.params.w > 0.5) {
        return textureSampleGrad(tex_hero_orm_bake, mat_samp_bake, uv, layer, dx, dy);
    }
    return textureSampleGrad(tex_orm_bake, mat_samp_bake, uv, layer, dx, dy);
}

fn bake_sample_tri(m: Material, p: vec3f, n: vec3f, dpx: vec3f, dpy: vec3f) -> BakeSample {
    var o: BakeSample;
    let layer = m.ids.x;
    let sc = m.params.z;
    let w = pow(abs(n), vec3f(4.0));
    let sw = w / max(w.x + w.y + w.z, 1e-5);
    let ux = p.zy * sc;
    let dx_x = dpx.zy * sc;
    let dy_x = dpy.zy * sc;
    let uy = p.xz * sc;
    let dx_y = dpx.xz * sc;
    let dy_y = dpy.xz * sc;
    let uz = p.xy * sc;
    let dx_z = dpx.xy * sc;
    let dy_z = dpy.xy * sc;
    let ax = bake_albedo_sample(m, layer, ux, dx_x, dy_x);
    let ay = bake_albedo_sample(m, layer, uy, dx_y, dy_y);
    let az = bake_albedo_sample(m, layer, uz, dx_z, dy_z);
    let ox = bake_orm_sample(m, layer, ux, dx_x, dy_x);
    let oy = bake_orm_sample(m, layer, uy, dx_y, dy_y);
    let oz = bake_orm_sample(m, layer, uz, dx_z, dy_z);
    o.albedo = ax * sw.x + ay * sw.y + az * sw.z;
    o.orm = ox * sw.x + oy * sw.y + oz * sw.z;
    return o;
}

fn bake_sample(m: Material, uv_in: vec2f, duvdx: vec2f, duvdy: vec2f, p: vec3f, n: vec3f, dpx: vec3f, dpy: vec3f, vcol: vec4f) -> BakeSample {
    var o: BakeSample;
    if (m.ids.y == 1u) {
        var w = max(vcol.rgb, vec3f(0.0));
        let ws = w.x + w.y + w.z;
        w = select(vec3f(1.0, 0.0, 0.0), w / max(ws, 1e-4), ws > 1e-4);
        o.albedo = vec4f(0.0);
        o.orm = vec4f(0.0);
        for (var i = 0u; i < 3u; i = i + 1u) {
            let lm = materials[m.terrain[i]];
            let s = bake_sample_tri(lm, p, n, dpx, dpy);
            o.albedo += vec4f(s.albedo.rgb * lm.base_color.rgb, s.albedo.a) * w[i];
            o.orm += s.orm * w[i];
        }
        return o;
    }
    if (m.ids.z == 1u) {
        return bake_sample_tri(m, p, n, dpx, dpy);
    }
    let sc = m.params.z;
    var uv = uv_in * sc;
    var dx = duvdx * sc;
    var dy = duvdy * sc;
    if (m.params.w > 0.5) {
        uv = uv_in;
        dx = duvdx;
        dy = duvdy;
    }
    o.albedo = bake_albedo_sample(m, m.ids.x, uv, dx, dy);
    o.orm = bake_orm_sample(m, m.ids.x, uv, dx, dy);
    return o;
}

struct BakeFsIn {
    @builtin(position) pos: vec4f,
    @location(0) obj_normal: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) obj_pos: vec3f,
    @location(4) @interpolate(flat) material: u32,
    @location(5) @interpolate(flat) cutoff: f32,
};
struct BakeFsOut {
    @location(0) albedo_a: vec4f,
    @location(1) normal_ao: vec4f,
};

@fragment
fn fs_main(in: BakeFsIn, @builtin(front_facing) front_facing: bool) -> BakeFsOut {
    // Derivatives in uniform control flow, before any discard.
    let duvdx = dpdx(in.uv);
    let duvdy = dpdy(in.uv);
    let dpx = dpdx(in.obj_pos);
    let dpy = dpdy(in.obj_pos);
    let ng = normalize(select(in.obj_normal, -in.obj_normal, !front_facing));
    let m = materials[in.material];
    let s = bake_sample(m, in.uv, duvdx, duvdy, in.obj_pos, ng, dpx, dpy, in.color);
    if (s.albedo.a < in.cutoff) {
        discard;
    }
    var albedo = s.albedo.rgb * m.base_color.rgb;
    if (m.ids.y != 1u) {
        albedo = albedo * in.color.rgb;
    }
    let ao = clamp(s.orm.r * in.color.a, 0.0, 1.0);
    var o: BakeFsOut;
    o.albedo_a = vec4f(albedo, 1.0);
    o.normal_ao = vec4f(ng * 0.5 + 0.5, ao);
    return o;
}

// ---------------------------------------------------------------------------------------------------------------
// Cell-safe edge dilation pass

struct DilateVsOut {
    @builtin(position) pos: vec4f,
};
struct DilateOut {
    @location(0) albedo_a: vec4f,
    @location(1) normal_ao: vec4f,
};

@vertex
fn vs_dilate(@builtin(vertex_index) vi: u32) -> DilateVsOut {
    var p = vec2f(-1.0, -1.0);
    if (vi == 1u) {
        p = vec2f(3.0, -1.0);
    } else if (vi == 2u) {
        p = vec2f(-1.0, 3.0);
    }
    var o: DilateVsOut;
    o.pos = vec4f(p, 0.0, 1.0);
    return o;
}

fn dilate_texel_uv(q: vec2i) -> vec2f {
    let dims = f32(max(dilate_params.atlas_dim, 1u));
    return (vec2f(q) + vec2f(0.5)) / dims;
}

@fragment
fn fs_dilate(in: DilateVsOut) -> DilateOut {
    let atlas = i32(max(dilate_params.atlas_dim, 1u));
    let ts = i32(max(dilate_params.tile_size, 1u));
    let pix = clamp(vec2i(floor(in.pos.xy)), vec2i(0), vec2i(atlas - 1));
    let center_a = textureSampleLevel(dilate_albedo, dilate_samp, dilate_texel_uv(pix), 0.0);
    let center_n = textureSampleLevel(dilate_normal, dilate_samp, dilate_texel_uv(pix), 0.0);
    var out_a = center_a;
    var out_n = center_n;
    if (center_a.a <= 0.0) {
        let cx0 = (pix.x / ts) * ts;
        let cy0 = (pix.y / ts) * ts;
        let lo = vec2i(cx0, cy0);
        let hi = vec2i(min(cx0 + ts - 1, atlas - 1), min(cy0 + ts - 1, atlas - 1));
        var found = false;
        var best_d = 1e9;
        var best_a = center_a;
        var best_n = center_n;
        for (var dy = -2; dy <= 2; dy = dy + 1) {
            for (var dx = -2; dx <= 2; dx = dx + 1) {
                let q = clamp(pix + vec2i(dx, dy), lo, hi);
                let qa = textureSampleLevel(dilate_albedo, dilate_samp, dilate_texel_uv(q), 0.0);
                if (qa.a > 0.0) {
                    let d2 = f32(dx * dx + dy * dy);
                    if (d2 < best_d) {
                        best_d = d2;
                        best_a = qa;
                        best_n = textureSampleLevel(dilate_normal, dilate_samp, dilate_texel_uv(q), 0.0);
                        found = true;
                    }
                }
            }
        }
        if (found) {
            out_a = vec4f(best_a.rgb, 0.0);
            out_n = best_n;
        } else {
            out_a = vec4f(center_a.rgb, 0.0);
            out_n = center_n;
        }
    }
    var o: DilateOut;
    o.albedo_a = out_a;
    o.normal_ao = out_n;
    return o;
}
