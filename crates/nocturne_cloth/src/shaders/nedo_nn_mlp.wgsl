// Fused NeDO LearnedOptimizer (width=96, depth=1) WGSL compute passes.
// 7 compute passes per optimizer iteration:
//   cs_reduce          per-garment masked gradient + RMS
//   cs_encode_norm1    input_encoder (9->96 SiLU->96) + norm1
//   cs_mean_proj_norm2 neighbor mean + projection residual + norm2
//   cs_mlp_outnorm     MLP (96->384 GELU->96) residual + output_norm
//   cs_dir             direction_head (96->96 SiLU->3 tanh)
//   cs_pool_scale      per-garment pooled scale_head
//   cs_update          scale/update + history + optional position application
//
// GEMM passes use block-vertex tiles (lane x over vertices, lane y over
// output groups) so weight loads broadcast and activation loads coalesce.
//
// Bindings:
//   0 W: flat weights (24 tensors in export order, 113574 f32)
//   1 Params uniform
//   2 int_data: neighbors | row_ptr | pinned | seg_off | vertex_garment (u32)
//   3 grad_data: grad_in | raw_grad | hist_lg | hist_lu | dir  (each 3*N f32)
//   4 act_data: A | B | C  (each 96*N f32, channel-major)
//   5 small: stats[G] | pooled[96*G] | log_scale[3*G]
//   6 state: pos_cur | pos_prev | inertial | velocity | prev_vel | pin_targets (3*N each)

struct Params {
    n: u32,
    g: u32,
    m: u32,
    mask_update: u32,
    apply_positions: u32,
    max_log_scale: f32,
    pad0: u32,
    pad1: u32,
};

@group(0) @binding(0) var<storage, read> W: array<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read> int_data: array<u32>;
@group(0) @binding(3) var<storage, read_write> grad_data: array<f32>;
@group(0) @binding(4) var<storage, read_write> act_data: array<f32>;
@group(0) @binding(5) var<storage, read_write> small: array<f32>;
@group(0) @binding(6) var<storage, read_write> state: array<f32>;

const WIDTH: u32 = 96u;
const MIN_LOG_SCALE: f32 = -20.0;
const LN_EPS: f32 = 1e-5;
const TINY: f32 = 1.1754944e-38;

const OFF_ENC0_W: u32 = 0u;
const OFF_ENC0_B: u32 = 864u;
const OFF_ENC2_W: u32 = 960u;
const OFF_ENC2_B: u32 = 10176u;
const OFF_NORM1_W: u32 = 10272u;
const OFF_NORM1_B: u32 = 10368u;
const OFF_PROJ_W: u32 = 10464u;
const OFF_PROJ_B: u32 = 19680u;
const OFF_NORM2_W: u32 = 19776u;
const OFF_NORM2_B: u32 = 19872u;
const OFF_MLP0_W: u32 = 19968u;
const OFF_MLP0_B: u32 = 56832u;
const OFF_MLP2_W: u32 = 57216u;
const OFF_MLP2_B: u32 = 94080u;
const OFF_OUTNORM_W: u32 = 94176u;
const OFF_OUTNORM_B: u32 = 94272u;
const OFF_DIR0_W: u32 = 94368u;
const OFF_DIR0_B: u32 = 103584u;
const OFF_DIR2_W: u32 = 103680u;
const OFF_DIR2_B: u32 = 103968u;
const OFF_SC0_W: u32 = 103971u;
const OFF_SC0_B: u32 = 113187u;
const OFF_SC2_W: u32 = 113283u;
const OFF_SC2_B: u32 = 113571u;

fn off_raw() -> u32 { return 3u * params.n; }
fn off_lg() -> u32 { return 6u * params.n; }
fn off_lu() -> u32 { return 9u * params.n; }
fn off_dir() -> u32 { return 12u * params.n; }
fn off_a() -> u32 { return 0u; }
fn off_b() -> u32 { return 96u * params.n; }
fn off_c() -> u32 { return 192u * params.n; }

fn off_stats() -> u32 { return 0u; }
fn off_ls() -> u32 { return 97u * params.g; }

fn off_raw_pos() -> u32 { return 0u; }
fn off_pin_t() -> u32 { return 15u * params.n; }

fn off_neighbors() -> u32 { return 0u; }
fn off_rowptr() -> u32 { return params.m; }
fn off_pinned() -> u32 { return params.m + params.n + 1u; }
fn off_seg() -> u32 { return params.m + 2u * params.n + 1u; }
fn off_vgar() -> u32 { return params.m + 2u * params.n + 1u + params.g + 1u; }

fn silu(x: f32) -> f32 { return x / (1.0 + exp(-x)); }

fn erf_approx(x: f32) -> f32 {
    let s = select(-1.0, 1.0, x >= 0.0);
    let ax = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    return s * (1.0 - poly * exp(-ax * ax));
}

fn gelu(x: f32) -> f32 {
    return 0.5 * x * (1.0 + erf_approx(x * 0.7071067811865476));
}

fn soft_clip(x: f32) -> f32 {
    return 10.0 * tanh(x / 10.0);
}

// MLP module: wg_c[768] + wg_mid[3072] + wg_sums[128] = 15.5 KB shared.
var<workgroup> wg_c: array<f32, 768>;
var<workgroup> wg_mid: array<f32, 3072>;
var<workgroup> wg_sums: array<f32, 128>;

// Fused MLP (96->384 GELU->96 + residual + output_norm), V=8 block tile, Y=16.
@compute @workgroup_size(8, 16)
fn cs_mlp_outnorm(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let x = lid.x;
    let y = lid.y;
    let v = wid.x * 8u + x;
    let valid = v < params.n;
    let n = params.n;
    // Load normalized C channels (6 per thread) into wg_c[o*8 + x].
    for (var k: u32 = 0u; k < 6u; k = k + 1u) {
        let o = y + k * 16u;
        var val = 0.0;
        if valid {
            val = act_data[off_c() + o * n + v];
        }
        wg_c[o * 8u + x] = val;
    }
    workgroupBarrier();
    // mlp0: 96 -> 384 GELU, 24 outputs per thread in 3 chunks of 8.
    for (var k: u32 = 0u; k < 3u; k = k + 1u) {
        let o_base = k * 128u + y * 8u;
        var a0 = W[OFF_MLP0_B + o_base];
        var a1 = W[OFF_MLP0_B + o_base + 1u];
        var a2 = W[OFF_MLP0_B + o_base + 2u];
        var a3 = W[OFF_MLP0_B + o_base + 3u];
        var a4 = W[OFF_MLP0_B + o_base + 4u];
        var a5 = W[OFF_MLP0_B + o_base + 5u];
        var a6 = W[OFF_MLP0_B + o_base + 6u];
        var a7 = W[OFF_MLP0_B + o_base + 7u];
        let w0 = OFF_MLP0_W + o_base * 96u;
        for (var i: u32 = 0u; i < 96u; i = i + 1u) {
            let xv = wg_c[i * 8u + x];
            a0 = a0 + W[w0 + i] * xv;
            a1 = a1 + W[w0 + 96u + i] * xv;
            a2 = a2 + W[w0 + 192u + i] * xv;
            a3 = a3 + W[w0 + 288u + i] * xv;
            a4 = a4 + W[w0 + 384u + i] * xv;
            a5 = a5 + W[w0 + 480u + i] * xv;
            a6 = a6 + W[w0 + 576u + i] * xv;
            a7 = a7 + W[w0 + 672u + i] * xv;
        }
        wg_mid[(o_base + 0u) * 8u + x] = gelu(a0);
        wg_mid[(o_base + 1u) * 8u + x] = gelu(a1);
        wg_mid[(o_base + 2u) * 8u + x] = gelu(a2);
        wg_mid[(o_base + 3u) * 8u + x] = gelu(a3);
        wg_mid[(o_base + 4u) * 8u + x] = gelu(a4);
        wg_mid[(o_base + 5u) * 8u + x] = gelu(a5);
        wg_mid[(o_base + 6u) * 8u + x] = gelu(a6);
        wg_mid[(o_base + 7u) * 8u + x] = gelu(a7);
    }
    workgroupBarrier();
    // mlp2: 384 -> 96 + residual, 6 outputs per thread; reuse wg_c for hidden h.
    for (var j: u32 = 0u; j < 6u; j = j + 1u) {
        let o = y * 6u + j;
        var acc = W[OFF_MLP2_B + o];
        let wr = OFF_MLP2_W + o * 384u;
        for (var i: u32 = 0u; i < 384u; i = i + 1u) {
            acc = acc + W[wr + i] * wg_mid[i * 8u + x];
        }
        var hnew = 0.0;
        if valid {
            hnew = act_data[off_b() + o * n + v] + acc;
            act_data[off_b() + o * n + v] = hnew;
        }
        wg_c[o * 8u + x] = hnew;
    }
    workgroupBarrier();
    var lsum = 0.0;
    for (var j: u32 = 0u; j < 6u; j = j + 1u) {
        lsum = lsum + wg_c[(y * 6u + j) * 8u + x];
    }
    wg_sums[x * 16u + y] = lsum;
    workgroupBarrier();
    var total = 0.0;
    for (var j: u32 = 0u; j < 16u; j = j + 1u) {
        total = total + wg_sums[x * 16u + j];
    }
    let mean = total / 96.0;
    workgroupBarrier();
    var lvar = 0.0;
    for (var j: u32 = 0u; j < 6u; j = j + 1u) {
        let d = wg_c[(y * 6u + j) * 8u + x] - mean;
        lvar = lvar + d * d;
    }
    wg_sums[x * 16u + y] = lvar;
    workgroupBarrier();
    var tvar = 0.0;
    for (var j: u32 = 0u; j < 16u; j = j + 1u) {
        tvar = tvar + wg_sums[x * 16u + j];
    }
    let inv = 1.0 / sqrt(tvar / 96.0 + LN_EPS);
    if valid {
        for (var j: u32 = 0u; j < 6u; j = j + 1u) {
            let o = y * 6u + j;
            act_data[off_c() + o * n + v] =
                (wg_c[o * 8u + x] - mean) * inv * W[OFF_OUTNORM_W + o] + W[OFF_OUTNORM_B + o];
        }
    }
}
