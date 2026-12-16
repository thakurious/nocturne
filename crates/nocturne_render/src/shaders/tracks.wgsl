// tracks.wgsl: GPU toroidal ground deformation / track map (wave 6 W6-4).
//
// The map covers a 64 x 64 m window (512 x 512 texels, 12.5 cm/texel) anchored to the camera/focus:
//   R = depression depth (m, 0..0.35), G = displaced rim height (m, 0..0.15).
// Compute kernels ping-pong between two 16-bit float working textures (the R/G channels hold the exact
// Rg16Float layout; core wgpu only allows storage writes to storage-capable formats), and a tiny fullscreen
// blit copies the active working texture into the sampled Rg16Float map bound to the material pass.
//
// Kernels:
//   cs_track_scroll : shifts retained tracks by an integer texel delta when the window scrolls, zero-filling
//                     the exposed strip (never clears tracks still inside the window).
//   cs_track_stamp  : rasterizes queued GroundTrackStamp footprints (soft depression + raised displaced rim,
//                     optional directional elongation) with max blending.
//   cs_track_decay  : slow snow infill that settles both the rut and its rim back toward zero.
//   fs_track_blit   : copies R/G into the sampled Rg16Float map.

#ifdef KERNEL_TRACK_SCROLL
@group(0) @binding(0) var old_tex: texture_2d<f32>;
@group(0) @binding(1) var new_tex: texture_storage_2d<rgba16float, write>;
struct ScrollUniform {
    scroll: vec4f, // xy = texel delta (new origin - old origin) / texel
}
@group(0) @binding(2) var<uniform> SU: ScrollUniform;

@compute @workgroup_size(8, 8, 1)
fn cs_track_scroll(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec2i(textureDimensions(old_tex));
    if (i32(gid.x) >= dims.x || i32(gid.y) >= dims.y) { return; }
    let p = vec2i(i32(gid.x), i32(gid.y));
    let delta = vec2i(i32(round(SU.scroll.x)), i32(round(SU.scroll.y)));
    let old_p = p + delta;
    var v = vec2f(0.0);
    if (all(old_p >= vec2i(0)) && all(old_p < dims)) {
        let s = textureLoad(old_tex, old_p, 0);
        v = s.rg;
    }
    textureStore(new_tex, p, vec4f(v, 0.0, 1.0));
}
#endif

#ifdef KERNEL_TRACK_STAMP
@group(0) @binding(0) var old_tex: texture_2d<f32>;
@group(0) @binding(1) var new_tex: texture_storage_2d<rgba16float, write>;
struct StampGpu {
    pos_depth: vec4f, // xy = centre XZ (render space), z = radius m, w = depth m
    rim_dir: vec4f,   // x = rim height m, yz = optional travel direction XZ
}
struct StampUniform {
    origin: vec4f, // xy = window centre XZ, z = window size m, w = 1 / size
    params: vec4f, // x = texel size m, yzw unused
    count: vec4u,  // x = queued stamp count
}
@group(0) @binding(2) var<uniform> U: StampUniform;
@group(0) @binding(3) var<storage, read> stamps: array<StampGpu>;

@compute @workgroup_size(8, 8, 1)
fn cs_track_stamp(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec2i(textureDimensions(old_tex));
    if (i32(gid.x) >= dims.x || i32(gid.y) >= dims.y) { return; }
    let p = vec2i(i32(gid.x), i32(gid.y));
    let old = textureLoad(old_tex, p, 0).rg;
    let n = U.count.x;
    let uv_c = (vec2f(p) + vec2f(0.5)) / vec2f(dims) - vec2f(0.5);
    let world = U.origin.xy + uv_c * U.origin.z;
    var r = old.x;
    var g = old.y;
    for (var i = 0u; i < n; i = i + 1u) {
        let st = stamps[i];
        let radius = max(st.pos_depth.z, 1e-4);
        let rel = world - st.pos_depth.xy;
        let dir = st.rim_dir.yz;
        let has_dir = dot(dir, dir) > 1e-4;
        var d = length(rel);
        if (has_dir) {
            let dl = normalize(dir);
            let perp = vec2f(-dl.y, dl.x);
            let al = dot(rel, dl) / 1.16;
            let ac = dot(rel, perp);
            d = sqrt(al * al + ac * ac);
        }
        let t = d / radius;
        if (t < 1.0) {
            // Smooth compressed trough with a broad flat floor, tapering to zero at the footprint rim.
            let sink = st.pos_depth.w * (1.0 - smoothstep(0.62, 1.0, t));
            // Displaced shoulder ring just inside the outer edge (matches compressed snow/mud rims).
            let bell = exp(-pow((t - 0.82) / 0.14, 2.0));
            let rim = st.rim_dir.x * bell * (1.0 - smoothstep(0.92, 1.0, t)) * smoothstep(0.0, 0.35, t);
            // Directional tread modulation: shallow lug ripple across a vehicle rut.
            var groove = 1.0;
            if (has_dir && st.pos_depth.w > 0.04) {
                groove = 1.0 + 0.055 * sin(dot(rel, dir) * 34.0);
            }
            r = max(r, sink * groove);
            g = max(g, rim);
        }
    }
    textureStore(new_tex, p, vec4f(clamp(r, 0.0, 0.35), clamp(g, 0.0, 0.15), 0.0, 1.0));
}
#endif

#ifdef KERNEL_TRACK_DECAY
@group(0) @binding(0) var old_tex: texture_2d<f32>;
@group(0) @binding(1) var new_tex: texture_storage_2d<rgba16float, write>;
struct DecayUniform {
    factor: vec4f, // x = per-frame retention factor (1 = no decay)
}
@group(0) @binding(2) var<uniform> DU: DecayUniform;

@compute @workgroup_size(8, 8, 1)
fn cs_track_decay(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec2i(textureDimensions(old_tex));
    if (i32(gid.x) >= dims.x || i32(gid.y) >= dims.y) { return; }
    let p = vec2i(i32(gid.x), i32(gid.y));
    let old = textureLoad(old_tex, p, 0).rg;
    let f = clamp(DU.factor.x, 0.0, 1.0);
    var r = old.x * f;
    var g = old.y * f;
    if (r < 1e-4) { r = 0.0; }
    if (g < 1e-4) { g = 0.0; }
    textureStore(new_tex, p, vec4f(r, g, 0.0, 1.0));
}
#endif

#ifdef KERNEL_TRACK_BLIT
@group(0) @binding(0) var blit_src: texture_2d<f32>;
struct BlitOut {
    @builtin(position) pos: vec4f,
}
@vertex
fn vs_track_blit(@builtin(vertex_index) i: u32) -> BlitOut {
    var o: BlitOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return o;
}
@fragment
fn fs_track_blit(in: BlitOut) -> @location(0) vec4f {
    let dims = vec2i(textureDimensions(blit_src));
    let p = clamp(vec2i(in.pos.xy), vec2i(0), dims - vec2i(1));
    let v = textureLoad(blit_src, p, 0);
    return vec4f(clamp(v.r, 0.0, 0.35), clamp(v.g, 0.0, 0.15), 0.0, 1.0);
}
#endif
