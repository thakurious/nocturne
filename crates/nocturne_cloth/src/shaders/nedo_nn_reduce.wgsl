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

// Reduce / pool-scale / update module: tiny workgroup storage (~2.3 KB).
var<workgroup> wg_red_peak: array<f32, 128>;
var<workgroup> wg_red_sq: array<f32, 128>;
var<workgroup> wg_red_fc: array<f32, 128>;
var<workgroup> wg_pool: array<f32, 96>;
var<workgroup> wg_sc: array<f32, 96>;

@compute @workgroup_size(128)
fn cs_reduce(@builtin(global_invocation_id) gid: vec3<u32>) {
    let g = gid.y;
    if g >= params.g {
        return;
    }
    let tid = gid.x;
    let start = int_data[off_seg() + g];
    let end = int_data[off_seg() + g + 1u];
    let ng = end - start;
    var peak = 0.0;
    var sq = 0.0;
    var fc = 0.0;
    var k = tid;
    loop {
        if k >= ng {
            break;
        }
        let v = start + k;
        let pin = int_data[off_pinned() + v];
        let base = v * 3u;
        if pin == 0u {
            for (var c: u32 = 0u; c < 3u; c = c + 1u) {
                let gv = grad_data[base + c];
                grad_data[off_raw() + base + c] = gv;
                peak = max(peak, abs(gv));
                sq = sq + gv * gv;
            }
            fc = fc + 1.0;
        } else {
            grad_data[off_raw() + base] = 0.0;
            grad_data[off_raw() + base + 1u] = 0.0;
            grad_data[off_raw() + base + 2u] = 0.0;
        }
        k = k + 128u;
    }
    wg_red_peak[tid] = peak;
    wg_red_sq[tid] = sq;
    wg_red_fc[tid] = fc;
    workgroupBarrier();
    var stride: u32 = 64u;
    loop {
        if stride == 0u {
            break;
        }
        if tid < stride {
            wg_red_peak[tid] = max(wg_red_peak[tid], wg_red_peak[tid + stride]);
            wg_red_sq[tid] = wg_red_sq[tid] + wg_red_sq[tid + stride];
            wg_red_fc[tid] = wg_red_fc[tid] + wg_red_fc[tid + stride];
        }
        workgroupBarrier();
        stride = stride >> 1u;
    }
    if tid == 0u {
        let peak_t = wg_red_peak[0];
        let denom = select(1.0, peak_t, peak_t > 0.0);
        let count = max(wg_red_fc[0] * 3.0, 1.0);
        let mean_sq = wg_red_sq[0] / (denom * denom * count);
        let rms = max(peak_t * sqrt(max(mean_sq, TINY)), TINY);
        small[off_stats() + g] = rms;
    }
}

// V = 8 vertices per workgroup, Y = 16 threads per vertex (lids x=vertex, y=channel group).

@compute @workgroup_size(96)
fn cs_pool_scale(@builtin(global_invocation_id) gid: vec3<u32>) {
    let g = gid.y;
    if g >= params.g {
        return;
    }
    let c = gid.x;
    let n = params.n;
    let start = int_data[off_seg() + g];
    let end = int_data[off_seg() + g + 1u];
    let ng = max(end - start, 1u);
    var s = 0.0;
    for (var v: u32 = start; v < end; v = v + 1u) {
        s = s + act_data[off_c() + c * n + v];
    }
    wg_pool[c] = s / f32(ng);
    workgroupBarrier();
    let o = c;
    var acc = W[OFF_SC0_B + o];
    let wr = OFF_SC0_W + o * 96u;
    for (var i: u32 = 0u; i < 96u; i = i + 1u) {
        acc = acc + W[wr + i] * wg_pool[i];
    }
    wg_sc[o] = silu(acc);
    workgroupBarrier();
    if c < 3u {
        let oo = c;
        var acc2 = W[OFF_SC2_B + oo];
        let wr2 = OFF_SC2_W + oo * 96u;
        for (var i: u32 = 0u; i < 96u; i = i + 1u) {
            acc2 = acc2 + W[wr2 + i] * wg_sc[i];
        }
        let ctrl = 2.0 * tanh(acc2 / 2.0) - 1.0;
        let old = small[off_ls() + g * 3u + oo];
        var new_ls = max(old + ctrl, MIN_LOG_SCALE);
        new_ls = min(new_ls, params.max_log_scale);
        small[off_ls() + g * 3u + oo] = new_ls;
    }
}

@compute @workgroup_size(64)
fn cs_update(@builtin(global_invocation_id) gid: vec3<u32>) {
    let v = gid.x;
    if v >= params.n {
        return;
    }
    let pin = int_data[off_pinned() + v];
    let vg = int_data[off_vgar() + v];
    let ls_base = off_ls() + vg * 3u;
    let s0 = exp(small[ls_base]);
    let s1 = exp(small[ls_base + 1u]);
    let s2 = exp(small[ls_base + 2u]);
    let raw_base = off_raw() + v * 3u;
    let lg_base = off_lg() + v * 3u;
    let lu_base = off_lu() + v * 3u;
    let dir_base = off_dir() + v * 3u;
    let pos_base = off_raw_pos() + v * 3u;
    if params.apply_positions != 0u {
        if pin != 0u {
            let pt_base = off_pin_t() + v * 3u;
            for (var c: u32 = 0u; c < 3u; c = c + 1u) {
                state[pos_base + c] = state[pt_base + c];
                grad_data[lg_base + c] = grad_data[raw_base + c];
                grad_data[lu_base + c] = 0.0;
            }
        } else {
            for (var c: u32 = 0u; c < 3u; c = c + 1u) {
                let sc = select(select(s2, s1, c == 1u), s0, c == 0u);
                let d = grad_data[dir_base + c];
                let upd = d * sc;
                state[pos_base + c] = state[pos_base + c] + upd;
                grad_data[lg_base + c] = grad_data[raw_base + c];
                grad_data[lu_base + c] = upd;
            }
        }
    } else {
        for (var c: u32 = 0u; c < 3u; c = c + 1u) {
            let sc = select(select(s2, s1, c == 1u), s0, c == 0u);
            var upd = grad_data[dir_base + c] * sc;
            if pin != 0u && params.mask_update != 0u {
                upd = 0.0;
            }
            grad_data[lg_base + c] = grad_data[raw_base + c];
            grad_data[lu_base + c] = upd;
        }
    }
}
