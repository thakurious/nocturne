// water_bands.wgsl: bakes one band's periodic wave tile into two 256 x 256 Rgba16Float targets.
// Target 0 = displacement (Dx, Dy, Dz, dDx/dz); target 1 = derivatives (dDy/dx, dDy/dz, dDx/dx, dDz/dz).
// OWNER: wave 4 water task. Must match water/wave.rs's displacement and derivative sums exactly.

struct BandParams {
    time_chop: vec4f, // x time, y chop
    tiles: vec4f,     // tile side L per band
    offsets: vec4u,   // first wave index per band
    counts: vec4u,    // wave count per band
    info: vec4u,      // x band index
};
struct WaveGpu {
    a: vec4f, // kx, kz, amplitude, omega
    b: vec4f, // phase, k_hat.x, k_hat.z, amplitude / |k|
};

@group(0) @binding(0) var<uniform> params: BandParams;
@group(0) @binding(1) var<storage, read> waves: array<WaveGpu>;

struct VsOut {
    @builtin(position) pos: vec4f,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    // One fullscreen triangle covering the whole 256 x 256 tile.
    var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    var o: VsOut;
    o.pos = vec4f(p[vi], 0.0, 1.0);
    return o;
}

struct FsIn {
    @builtin(position) pos: vec4f,
};
struct FsOut {
    @location(0) disp: vec4f,
    @location(1) deriv: vec4f,
};

@fragment
fn fs_main(in: FsIn) -> FsOut {
    let band = params.info.x;
    let tile = params.tiles[band];
    let xz = (in.pos.xy / 256.0) * tile;
    let offset = params.offsets[band];
    let count = params.counts[band];
    let t = params.time_chop.x;
    let chop = params.time_chop.y;

    var disp = vec3f(0.0);
    var d_dy_dx = 0.0;
    var d_dy_dz = 0.0;
    var d_dx_dx = 0.0;
    var d_dz_dz = 0.0;
    var d_dx_dz = 0.0;
    for (var i = 0u; i < count; i = i + 1u) {
        let w = waves[offset + i];
        let k = w.a.xy;
        let amp = w.a.z;
        let omega = w.a.w;
        let theta = dot(k, xz) - omega * t + w.b.x;
        let s = sin(theta);
        let c = cos(theta);
        let kh = w.b.yz;
        let amp_invk = w.b.w;
        disp.x += -chop * amp * kh.x * s;
        disp.y += amp * c;
        disp.z += -chop * amp * kh.y * s;
        d_dy_dx += -amp * k.x * s;
        d_dy_dz += -amp * k.y * s;
        let ch = -chop * amp_invk * c;
        d_dx_dx += ch * k.x * k.x;
        d_dz_dz += ch * k.y * k.y;
        d_dx_dz += ch * k.x * k.y;
    }

    var o: FsOut;
    o.disp = vec4f(disp, d_dx_dz);
    o.deriv = vec4f(d_dy_dx, d_dy_dz, d_dx_dx, d_dz_dz);
    return o;
}
