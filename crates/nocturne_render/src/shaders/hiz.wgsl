// hiz.wgsl: reverse-Z Hi-Z depth pyramid builder (R32Float mip chain).
// Two kernels compiled as separate modules:
//   KERNEL_HIZ_DEPTH  level 0 full-resolution copy of scene depth (reverse-Z: 1 near, 0 far).
//   KERNEL_HIZ_DOWN   conservative 2x2 MAX reduction per mip level. Because reverse-Z grows toward the
//                     camera, the MAX of a 2x2 cell is the nearest occluder; odd-dimension border texels
//                     are clamped so odd/non-power-of-two sizes never drop an occluder.

#ifdef KERNEL_HIZ_DEPTH
@group(0) @binding(0) var scene_depth: texture_depth_2d;
@group(0) @binding(1) var dst_tex: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_hiz_depth(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec2i(textureDimensions(dst_tex));
    if (gid.x >= u32(dims.x) || gid.y >= u32(dims.y)) { return; }
    let d = textureLoad(scene_depth, vec2i(gid.xy), 0);
    textureStore(dst_tex, vec2i(gid.xy), vec4f(d, 0.0, 0.0, 0.0));
}
#endif // KERNEL_HIZ_DEPTH

#ifdef KERNEL_HIZ_DOWN
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_hiz_down(@builtin(global_invocation_id) gid: vec3u) {
    let dst_dims = vec2i(textureDimensions(dst_tex));
    if (gid.x >= u32(dst_dims.x) || gid.y >= u32(dst_dims.y)) { return; }
    // Clamp the 2x2 footprint into the source mip. Hardware mip dimensions use floor halving, so an
    // odd-dimension source has one extra border row/column that no regular 2x2 footprint covers; fold
    // those border texels into the last coarse cell so coarser mips never drop a near occluder.
    let src_dims = vec2i(textureDimensions(src_tex));
    let src_max = src_dims - vec2i(1);
    let base = vec2i(gid.xy) * 2;
    let p00 = clamp(base, vec2i(0), src_max);
    let p10 = clamp(base + vec2i(1, 0), vec2i(0), src_max);
    let p01 = clamp(base + vec2i(0, 1), vec2i(0), src_max);
    let p11 = clamp(base + vec2i(1, 1), vec2i(0), src_max);
    var m = max(
        max(textureLoad(src_tex, p00, 0).r, textureLoad(src_tex, p10, 0).r),
        max(textureLoad(src_tex, p01, 0).r, textureLoad(src_tex, p11, 0).r),
    );
    let odd_x = (src_dims.x & 1) != 0 && i32(gid.x) == dst_dims.x - 1;
    let odd_y = (src_dims.y & 1) != 0 && i32(gid.y) == dst_dims.y - 1;
    if (odd_x) {
        let bx = src_dims.x - 1;
        m = max(m, textureLoad(src_tex, vec2i(bx, p00.y), 0).r);
        m = max(m, textureLoad(src_tex, vec2i(bx, p01.y), 0).r);
    }
    if (odd_y) {
        let by = src_dims.y - 1;
        m = max(m, textureLoad(src_tex, vec2i(p00.x, by), 0).r);
        m = max(m, textureLoad(src_tex, vec2i(p10.x, by), 0).r);
        if (odd_x) {
            m = max(m, textureLoad(src_tex, vec2i(src_dims.x - 1, by), 0).r);
        }
    }
    textureStore(dst_tex, vec2i(gid.xy), vec4f(m, 0.0, 0.0, 0.0));
}
#endif // KERNEL_HIZ_DOWN
