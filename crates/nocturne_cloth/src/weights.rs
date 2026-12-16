//! Pretrained NeDO learned optimizer weights, graph representation and exact CPU forward.

use std::path::Path;

pub const WIDTH: usize = 96;
pub const DEPTH: usize = 1;
pub const INITIAL_SCALE: f32 = 1e-4;
pub const MIN_LOG_SCALE: f32 = -20.0;
pub const LN_EPS: f32 = 1e-5;
pub const TOTAL_PARAMS: usize = 113_574;

/// Embedded weights from `zhojyu/nedo` checkpoint `2026-12-08.pt` (Apache-2.0).
pub const EMBEDDED_WEIGHTS: &[u8] = include_bytes!("../assets/nedo_weights_v1.bin");

#[derive(Clone, Debug)]
pub struct NeDoWeights {
    pub width: usize,
    pub depth: usize,
    pub initial_scale: f32,
    /// 24 tensors in exact export order.
    pub tensors: [Vec<f32>; 24],
    /// Flat contiguous copy in export order (for WGSL upload).
    pub flat: Vec<f32>,
}

impl NeDoWeights {
    /// Load the weights embedded at compile time (`assets/nedo_weights_v1.bin`).
    pub fn embedded() -> Result<Self, String> {
        Self::from_bytes(EMBEDDED_WEIGHTS)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 20 || &bytes[0..4] != b"NEDO" {
            return Err("bad NEDO magic".into());
        }
        let u32_at = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let version = u32_at(4);
        let width = u32_at(8) as usize;
        let depth = u32_at(12) as usize;
        let initial_scale = f32::from_le_bytes(bytes[16..20].try_into().unwrap());
        if version != 1 || width != WIDTH || depth != DEPTH {
            return Err(format!("unsupported NEDO header v{version} w{width} d{depth}"));
        }
        if (initial_scale - INITIAL_SCALE).abs() > 1e-9 {
            return Err(format!("unexpected initial_scale {initial_scale}"));
        }
        let n_floats = (bytes.len() - 20) / 4;
        if bytes.len() != 20 + n_floats * 4 || n_floats != TOTAL_PARAMS {
            return Err(format!("unexpected weight byte length {} (floats {n_floats})", bytes.len()));
        }
        let flat: Vec<f32> = bytes[20..]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let shapes: [usize; 24] = [
            96 * 9, 96,
            96 * 96, 96,
            96, 96,
            96 * 96, 96,
            96, 96,
            384 * 96, 384,
            96 * 384, 96,
            96, 96,
            96 * 96, 96,
            3 * 96, 3,
            96 * 96, 96,
            3 * 96, 3,
        ];
        let mut tensors: Vec<Vec<f32>> = Vec::with_capacity(24);
        let mut off = 0;
        for s in shapes {
            tensors.push(flat[off..off + s].to_vec());
            off += s;
        }
        let tensors: [Vec<f32>; 24] = tensors.try_into().map_err(|_| "tensor count".to_string())?;
        Ok(Self { width, depth, initial_scale, tensors, flat })
    }
}

/// 1-ring mesh graph exactly like the reference `MeshGraph.build`.
#[derive(Clone, Debug, Default)]
pub struct MeshGraph {
    pub neighbors: Vec<u32>,
    pub row_ptr: Vec<u32>,
}

impl MeshGraph {
    pub fn build(edges: &[(u32, u32)], vertices: usize) -> Self {
        let mut counts = vec![0u32; vertices + 1];
        for &(_, d) in edges {
            if (d as usize) < vertices {
                counts[d as usize + 1] += 1;
            }
        }
        for i in 0..vertices {
            counts[i + 1] += counts[i];
        }
        let row_ptr = counts;
        let mut cursor = row_ptr.clone();
        let m = row_ptr[vertices] as usize;
        let mut neighbors = vec![0u32; m];
        for &(s, d) in edges {
            if (d as usize) < vertices && (s as usize) < vertices {
                let idx = cursor[d as usize] as usize;
                neighbors[idx] = s;
                cursor[d as usize] += 1;
            }
        }
        Self { neighbors, row_ptr }
    }

    /// Solver-style graph: every edge both directions plus self loops.
    pub fn from_edges(edges: &[(u32, u32)], vertices: usize) -> Self {
        let mut all = Vec::with_capacity(edges.len() * 2 + vertices);
        for &(a, b) in edges {
            all.push((a, b));
            all.push((b, a));
        }
        for i in 0..vertices as u32 {
            all.push((i, i));
        }
        Self::build(&all, vertices)
    }

    pub fn neighbor_count(&self, v: usize) -> usize {
        (self.row_ptr[v + 1] - self.row_ptr[v]) as usize
    }
}

#[derive(Clone, Debug, Default)]
pub struct History {
    pub last_gradient: Vec<[f32; 3]>,
    pub last_update: Vec<[f32; 3]>,
    pub log_scale: [f32; 3],
}

impl History {
    pub fn zeros(n: usize, initial_scale: f32) -> Self {
        let ls = initial_scale.ln();
        Self {
            last_gradient: vec![[0.0; 3]; n],
            last_update: vec![[0.0; 3]; n],
            log_scale: [ls; 3],
        }
    }
}

/// Reusable scratch buffers for the CPU LearnedOptimizer.
#[derive(Clone, Debug)]
pub struct OptScratch {
    pub raw_gradient: Vec<[f32; 3]>,
    pub hidden: Vec<f32>, // vertex-major [N * WIDTH]
    pub tmp: Vec<f32>,    // [N * WIDTH]
    pub direction: Vec<[f32; 3]>,
    pub update: Vec<[f32; 3]>,
    pub log_scale: [f32; 3],
    // Channel-major fast-path buffers [channels * N]
    fx: Vec<f32>,
    fy: Vec<f32>,
    fz: Vec<f32>,
    fmean: Vec<f32>,
    fln_mean: Vec<f32>,
    fln_inv: Vec<f32>,
    fmlp: Vec<f32>,
    fdir: Vec<f32>,
    fpooled: Vec<f32>,
    n_cached: usize,
}

impl Default for OptScratch {
    fn default() -> Self {
        Self {
            raw_gradient: Vec::new(),
            hidden: Vec::new(),
            tmp: Vec::new(),
            direction: Vec::new(),
            update: Vec::new(),
            log_scale: [0.0; 3],
            fx: Vec::new(),
            fy: Vec::new(),
            fz: Vec::new(),
            fmean: Vec::new(),
            fln_mean: Vec::new(),
            fln_inv: Vec::new(),
            fmlp: Vec::new(),
            fdir: Vec::new(),
            fpooled: Vec::new(),
            n_cached: 0,
        }
    }
}

impl OptScratch {
    pub fn ensure(&mut self, n: usize) {
        self.raw_gradient.resize(n, [0.0; 3]);
        self.hidden.resize(n * WIDTH, 0.0);
        self.tmp.resize(n * WIDTH, 0.0);
        self.direction.resize(n, [0.0; 3]);
        self.update.resize(n, [0.0; 3]);
    }
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    10.0 * (x / 10.0).tanh()
}

#[inline]
pub fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

/// Abramowitz & Stegun 7.1.26 error-function approximation (same as WGSL).
#[inline]
pub fn erf_approx_f32(x: f32) -> f32 {
    let s = if x >= 0.0 { 1.0f32 } else { -1.0f32 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
        + 0.254829592)
        * t;
    s * (1.0 - poly * (-ax * ax).exp())
}

#[inline]
pub fn gelu(x: f32) -> f32 {
    0.5 * x * (1.0 + erf_approx_f32(x * 0.7071067811865476))
}

#[inline]
fn linear_slice(x: &[f32], w: &[f32], b: &[f32], out: &mut [f32]) {
    let n_in = x.len();
    for (o, y) in out.iter_mut().enumerate() {
        let row = &w[o * n_in..(o + 1) * n_in];
        let mut s = b[o];
        let mut acc = [0.0f32; 4];
        let chunks = n_in / 4;
        for c in 0..chunks {
            let i = c * 4;
            acc[0] += row[i] * x[i];
            acc[1] += row[i + 1] * x[i + 1];
            acc[2] += row[i + 2] * x[i + 2];
            acc[3] += row[i + 3] * x[i + 3];
        }
        s += (acc[0] + acc[1]) + (acc[2] + acc[3]);
        for i in chunks * 4..n_in {
            s += row[i] * x[i];
        }
        *y = s;
    }
}

#[inline]
fn layernorm(x: &[f32], w: &[f32], b: &[f32], out: &mut [f32]) {
    let n = x.len() as f32;
    let mean = x.iter().sum::<f32>() / n;
    let mut var = 0.0f32;
    for &v in x {
        let d = v - mean;
        var += d * d;
    }
    var /= n;
    let inv = 1.0 / (var + LN_EPS).sqrt();
    for i in 0..x.len() {
        out[i] = (x[i] - mean) * inv * w[i] + b[i];
    }
}

impl NeDoWeights {
    /// Reference per-vertex LearnedOptimizer forward (parity path, batch = 1).
    /// Masks gradient/history features at pinned vertices, writes update into
    /// `scratch.update`, raw masked gradient into `scratch.raw_gradient` and the new
    /// log_scale into `scratch.log_scale`.
    pub fn forward(
        &self,
        gradient: &[[f32; 3]],
        history: &History,
        pinned: &[bool],
        graph: &MeshGraph,
        scratch: &mut OptScratch,
    ) {
        let n = gradient.len();
        debug_assert_eq!(pinned.len(), n);
        debug_assert_eq!(history.last_gradient.len(), n);
        debug_assert_eq!(history.last_update.len(), n);
        scratch.ensure(n);

        let tiny = f32::MIN_POSITIVE;
        let mut peak = 0.0f32;
        for v in 0..n {
            if pinned[v] {
                scratch.raw_gradient[v] = [0.0; 3];
            } else {
                let g = gradient[v];
                scratch.raw_gradient[v] = g;
                peak = peak.max(g[0].abs()).max(g[1].abs()).max(g[2].abs());
            }
        }
        let free_count = pinned.iter().filter(|&&p| !p).count().max(1);
        let count = (free_count * 3).max(1) as f32;
        let denom = if peak > 0.0 { peak } else { 1.0 };
        let mut sum_sq = 0.0f32;
        for v in 0..n {
            if !pinned[v] {
                let r = scratch.raw_gradient[v];
                sum_sq += (r[0] / denom) * (r[0] / denom)
                    + (r[1] / denom) * (r[1] / denom)
                    + (r[2] / denom) * (r[2] / denom);
            }
        }
        let mean_sq = sum_sq / count;
        let gradient_rms = (peak * mean_sq.max(tiny).sqrt()).max(tiny);
        let update_scale = [
            history.log_scale[0].exp().max(tiny),
            history.log_scale[1].exp().max(tiny),
            history.log_scale[2].exp().max(tiny),
        ];

        let t = &self.tensors;
        let mut feat = [0.0f32; 9];
        let mut enc1 = [0.0f32; WIDTH];
        for v in 0..n {
            let r = scratch.raw_gradient[v];
            let lg = if pinned[v] { [0.0f32; 3] } else { history.last_gradient[v] };
            let lu = if pinned[v] { [0.0f32; 3] } else { history.last_update[v] };
            for c in 0..3 {
                feat[c] = soft_clip(r[c] / gradient_rms);
                feat[3 + c] = soft_clip(lg[c] / gradient_rms);
                feat[6 + c] = soft_clip(lu[c] / update_scale[c]);
            }
            linear_slice(&feat, &t[0], &t[1], &mut enc1);
            for x in enc1.iter_mut() {
                *x = silu(*x);
            }
            let dst = &mut scratch.hidden[v * WIDTH..(v + 1) * WIDTH];
            linear_slice(&enc1, &t[2], &t[3], dst);
        }

        // blocks[0]: norm1, neighbor mean + projection residual
        for v in 0..n {
            let h = &scratch.hidden[v * WIDTH..(v + 1) * WIDTH];
            let tmp = &mut scratch.tmp[v * WIDTH..(v + 1) * WIDTH];
            layernorm(h, &t[4], &t[5], tmp);
        }
        let mut mean = [0.0f32; WIDTH];
        let mut proj = [0.0f32; WIDTH];
        for v in 0..n {
            mean.fill(0.0);
            let start = graph.row_ptr[v] as usize;
            let end = graph.row_ptr[v + 1] as usize;
            let cnt = (end - start).max(1) as f32;
            for &u in &graph.neighbors[start..end] {
                let src = &scratch.tmp[u as usize * WIDTH..(u as usize + 1) * WIDTH];
                for i in 0..WIDTH {
                    mean[i] += src[i];
                }
            }
            for x in mean.iter_mut() {
                *x /= cnt;
            }
            linear_slice(&mean, &t[6], &t[7], &mut proj);
            let h = &mut scratch.hidden[v * WIDTH..(v + 1) * WIDTH];
            for i in 0..WIDTH {
                h[i] += proj[i];
            }
        }
        // norm2 + MLP residual
        let mut mlp_mid = [0.0f32; 384];
        let mut mlp_out = [0.0f32; WIDTH];
        for v in 0..n {
            let h = &scratch.hidden[v * WIDTH..(v + 1) * WIDTH];
            let tmp = &mut scratch.tmp[v * WIDTH..(v + 1) * WIDTH];
            layernorm(h, &t[8], &t[9], tmp);
            linear_slice(tmp, &t[10], &t[11], &mut mlp_mid);
            for x in mlp_mid.iter_mut() {
                *x = gelu(*x);
            }
            linear_slice(&mlp_mid, &t[12], &t[13], &mut mlp_out);
            let h = &mut scratch.hidden[v * WIDTH..(v + 1) * WIDTH];
            for i in 0..WIDTH {
                h[i] += mlp_out[i];
            }
        }
        for v in 0..n {
            let h = &scratch.hidden[v * WIDTH..(v + 1) * WIDTH];
            let tmp = &mut scratch.tmp[v * WIDTH..(v + 1) * WIDTH];
            layernorm(h, &t[14], &t[15], tmp);
        }
        // direction head
        let mut dir_h = [0.0f32; WIDTH];
        for v in 0..n {
            let tmp = &scratch.tmp[v * WIDTH..(v + 1) * WIDTH];
            linear_slice(tmp, &t[16], &t[17], &mut dir_h);
            for x in dir_h.iter_mut() {
                *x = silu(*x);
            }
            let mut d3 = [0.0f32; 3];
            linear_slice(&dir_h, &t[18], &t[19], &mut d3);
            scratch.direction[v] = [d3[0].tanh(), d3[1].tanh(), d3[2].tanh()];
        }
        // pooled scale head
        let mut pooled = [0.0f32; WIDTH];
        for v in 0..n {
            let tmp = &scratch.tmp[v * WIDTH..(v + 1) * WIDTH];
            for i in 0..WIDTH {
                pooled[i] += tmp[i];
            }
        }
        let inv_n = 1.0 / n as f32;
        for i in 0..WIDTH {
            pooled[i] *= inv_n;
        }
        let mut sc_h = [0.0f32; WIDTH];
        linear_slice(&pooled, &t[20], &t[21], &mut sc_h);
        for x in sc_h.iter_mut() {
            *x = silu(*x);
        }
        let mut c3 = [0.0f32; 3];
        linear_slice(&sc_h, &t[22], &t[23], &mut c3);
        for c in 0..3 {
            let ctrl = 2.0 * (c3[c] / 2.0).tanh() - 1.0;
            scratch.log_scale[c] = (history.log_scale[c] + ctrl).max(MIN_LOG_SCALE);
        }
        let scales = [
            scratch.log_scale[0].exp(),
            scratch.log_scale[1].exp(),
            scratch.log_scale[2].exp(),
        ];
        for v in 0..n {
            let d = scratch.direction[v];
            scratch.update[v] = [scales[0] * d[0], scales[1] * d[1], scales[2] * d[2]];
        }
    }

    /// Fast channel-major LearnedOptimizer forward (same math as [`Self::forward`]).
    pub fn forward_fast(
        &self,
        gradient: &[[f32; 3]],
        history: &History,
        pinned: &[bool],
        graph: &MeshGraph,
        scratch: &mut OptScratch,
    ) {
        let n = gradient.len();
        debug_assert_eq!(pinned.len(), n);
        if scratch.n_cached != n {
            scratch.n_cached = n;
            scratch.raw_gradient.resize(n, [0.0; 3]);
            scratch.update.resize(n, [0.0; 3]);
            scratch.fx.resize(WIDTH * n, 0.0);
            scratch.fy.resize(WIDTH * n, 0.0);
            scratch.fz.resize(WIDTH * n, 0.0);
            scratch.fmean.resize(WIDTH * n, 0.0);
            scratch.fln_mean.resize(n, 0.0);
            scratch.fln_inv.resize(n, 0.0);
            scratch.fmlp.resize(384 * n, 0.0);
            scratch.fdir.resize(3 * n, 0.0);
            scratch.fpooled.resize(WIDTH, 0.0);
        }
        let t = &self.tensors;
        let tiny = f32::MIN_POSITIVE;
        let mut peak = 0.0f32;
        for v in 0..n {
            if pinned[v] {
                scratch.raw_gradient[v] = [0.0; 3];
            } else {
                let g = gradient[v];
                scratch.raw_gradient[v] = g;
                peak = peak.max(g[0].abs()).max(g[1].abs()).max(g[2].abs());
            }
        }
        let free_count = pinned.iter().filter(|&&p| !p).count().max(1);
        let count = (free_count * 3).max(1) as f32;
        let denom = if peak > 0.0 { peak } else { 1.0 };
        let mut sum_sq = 0.0f32;
        for v in 0..n {
            if !pinned[v] {
                let r = scratch.raw_gradient[v];
                sum_sq += (r[0] / denom) * (r[0] / denom)
                    + (r[1] / denom) * (r[1] / denom)
                    + (r[2] / denom) * (r[2] / denom);
            }
        }
        let gradient_rms = (peak * (sum_sq / count).max(tiny).sqrt()).max(tiny);
        let update_scale = [
            history.log_scale[0].exp().max(tiny),
            history.log_scale[1].exp().max(tiny),
            history.log_scale[2].exp().max(tiny),
        ];
        for v in 0..n {
            let r = scratch.raw_gradient[v];
            let lg = if pinned[v] { [0.0f32; 3] } else { history.last_gradient[v] };
            let lu = if pinned[v] { [0.0f32; 3] } else { history.last_update[v] };
            for c in 0..3 {
                scratch.fx[c * n + v] = soft_clip(r[c] / gradient_rms);
                scratch.fx[(3 + c) * n + v] = soft_clip(lg[c] / gradient_rms);
                scratch.fx[(6 + c) * n + v] = soft_clip(lu[c] / update_scale[c]);
            }
        }

        fn mm(
            x: &[f32],
            n_in: usize,
            w: &[f32],
            b: &[f32],
            n: usize,
            out: &mut [f32],
            act: u8,
        ) {
            for (o, row) in out.chunks_mut(n).enumerate() {
                let bo = b[o];
                for v in 0..n {
                    row[v] = bo;
                }
                let wr = &w[o * n_in..(o + 1) * n_in];
                for i in 0..n_in {
                    let wi = wr[i];
                    let xi = &x[i * n..(i + 1) * n];
                    for v in 0..n {
                        row[v] += wi * xi[v];
                    }
                }
                match act {
                    1 => {
                        for v in 0..n {
                            row[v] = silu(row[v]);
                        }
                    }
                    2 => {
                        for v in 0..n {
                            row[v] = gelu(row[v]);
                        }
                    }
                    _ => {}
                }
            }
        }
        fn ln_batch(
            x: &[f32],
            w: &[f32],
            b: &[f32],
            n: usize,
            mean: &mut [f32],
            inv: &mut [f32],
            out: &mut [f32],
        ) {
            let inv_n = 1.0 / WIDTH as f32;
            for v in 0..n {
                mean[v] = 0.0;
            }
            for i in 0..WIDTH {
                let xi = &x[i * n..(i + 1) * n];
                for v in 0..n {
                    mean[v] += xi[v];
                }
            }
            for v in 0..n {
                mean[v] *= inv_n;
            }
            for v in 0..n {
                inv[v] = 0.0;
            }
            for i in 0..WIDTH {
                let xi = &x[i * n..(i + 1) * n];
                for v in 0..n {
                    let d = xi[v] - mean[v];
                    inv[v] += d * d;
                }
            }
            for v in 0..n {
                inv[v] = 1.0 / ((inv[v] * inv_n) + LN_EPS).sqrt();
            }
            for i in 0..WIDTH {
                let xi = &x[i * n..(i + 1) * n];
                let oi = &mut out[i * n..(i + 1) * n];
                let wi = w[i];
                let bi = b[i];
                for v in 0..n {
                    oi[v] = (xi[v] - mean[v]) * inv[v] * wi + bi;
                }
            }
        }
        fn col_add(dst: &mut [f32], src: &[f32], n: usize) {
            for (d, s) in dst.chunks_mut(n).zip(src.chunks(n)) {
                for v in 0..n {
                    d[v] += s[v];
                }
            }
        }

        mm(&scratch.fx, 9, &t[0], &t[1], n, &mut scratch.fy, 1);
        mm(&scratch.fy, WIDTH, &t[2], &t[3], n, &mut scratch.fz, 0);
        ln_batch(
            &scratch.fz,
            &t[4],
            &t[5],
            n,
            &mut scratch.fln_mean,
            &mut scratch.fln_inv,
            &mut scratch.fy,
        );
        {
            let fy = &scratch.fy;
            let fmean = &mut scratch.fmean;
            for (dst, src) in fmean.chunks_mut(n).zip(fy.chunks(n)) {
                for v in 0..n {
                    let start = graph.row_ptr[v] as usize;
                    let end = graph.row_ptr[v + 1] as usize;
                    let mut s = 0.0f32;
                    for &u in &graph.neighbors[start..end] {
                        s += src[u as usize];
                    }
                    dst[v] = s / (end - start).max(1) as f32;
                }
            }
        }
        mm(&scratch.fmean, WIDTH, &t[6], &t[7], n, &mut scratch.fx, 0);
        col_add(&mut scratch.fz, &scratch.fx, n);
        ln_batch(
            &scratch.fz,
            &t[8],
            &t[9],
            n,
            &mut scratch.fln_mean,
            &mut scratch.fln_inv,
            &mut scratch.fy,
        );
        mm(&scratch.fy, WIDTH, &t[10], &t[11], n, &mut scratch.fmlp, 2);
        mm(&scratch.fmlp, 384, &t[12], &t[13], n, &mut scratch.fx, 0);
        col_add(&mut scratch.fz, &scratch.fx, n);
        ln_batch(
            &scratch.fz,
            &t[14],
            &t[15],
            n,
            &mut scratch.fln_mean,
            &mut scratch.fln_inv,
            &mut scratch.fy,
        );
        mm(&scratch.fy, WIDTH, &t[16], &t[17], n, &mut scratch.fx, 1);
        mm(&scratch.fx, WIDTH, &t[18], &t[19], n, &mut scratch.fdir, 0);
        {
            let fy = &scratch.fy;
            let pooled = &mut scratch.fpooled;
            let inv_n = 1.0 / n as f32;
            for i in 0..WIDTH {
                let row = &fy[i * n..(i + 1) * n];
                let mut s = 0.0f32;
                for &x in row {
                    s += x;
                }
                pooled[i] = s * inv_n;
            }
        }
        let mut sc_h = [0.0f32; WIDTH];
        for o in 0..WIDTH {
            let row = &t[20][o * WIDTH..(o + 1) * WIDTH];
            let mut s = t[21][o];
            for i in 0..WIDTH {
                s += row[i] * scratch.fpooled[i];
            }
            sc_h[o] = silu(s);
        }
        let mut c3 = [0.0f32; 3];
        for o in 0..3 {
            let row = &t[22][o * WIDTH..(o + 1) * WIDTH];
            let mut s = t[23][o];
            for i in 0..WIDTH {
                s += row[i] * sc_h[i];
            }
            c3[o] = s;
        }
        for c in 0..3 {
            let ctrl = 2.0 * (c3[c] / 2.0).tanh() - 1.0;
            scratch.log_scale[c] = (history.log_scale[c] + ctrl).max(MIN_LOG_SCALE);
        }
        let scales = [
            scratch.log_scale[0].exp(),
            scratch.log_scale[1].exp(),
            scratch.log_scale[2].exp(),
        ];
        for v in 0..n {
            for c in 0..3 {
                let d = scratch.fdir[c * n + v].tanh();
                scratch.update[v][c] = scales[c] * d;
            }
        }
    }

    /// Convenience wrapper returning `(update, next_history)` like PyTorch forward.
    pub fn forward_owned(
        &self,
        gradient: &[[f32; 3]],
        history: &History,
        pinned: &[bool],
        graph: &MeshGraph,
    ) -> (Vec<[f32; 3]>, History) {
        let mut scratch = OptScratch::default();
        self.forward(gradient, history, pinned, graph, &mut scratch);
        let next = History {
            last_gradient: scratch.raw_gradient.clone(),
            last_update: scratch.update.clone(),
            log_scale: scratch.log_scale,
        };
        (scratch.update, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_weights_meta() {
        let w = NeDoWeights::embedded().unwrap();
        assert_eq!(w.width, WIDTH);
        assert_eq!(w.depth, 1);
        assert!((w.initial_scale - INITIAL_SCALE).abs() < 1e-9);
        assert_eq!(w.flat.len(), TOTAL_PARAMS);
        assert_eq!(w.tensors.len(), 24);
        assert!(w.tensors.iter().all(|t| t.iter().all(|x| x.is_finite())));
    }

    #[test]
    fn forwards_agree_with_each_other() {
        let w = NeDoWeights::embedded().unwrap();
        let mut edges = Vec::new();
        for r in 0..4u32 {
            for c in 0..4u32 {
                let v = r * 4 + c;
                if c + 1 < 4 {
                    edges.push((v, v + 1));
                }
                if r + 1 < 4 {
                    edges.push((v, v + 4));
                }
            }
        }
        let graph = MeshGraph::from_edges(&edges, 16);
        let pinned: Vec<bool> = (0..16).map(|i| i < 4).collect();
        let gradient: Vec<[f32; 3]> = (0..16)
            .map(|i| [(i as f32 * 0.13).sin(), (i as f32 * 0.7).cos(), 0.2])
            .collect();
        let hist = History::zeros(16, INITIAL_SCALE);
        let mut s1 = OptScratch::default();
        let mut s2 = OptScratch::default();
        w.forward(&gradient, &hist, &pinned, &graph, &mut s1);
        w.forward_fast(&gradient, &hist, &pinned, &graph, &mut s2);
        let mut max_d = 0.0f32;
        for i in 0..16 {
            for c in 0..3 {
                max_d = max_d.max((s1.update[i][c] - s2.update[i][c]).abs());
            }
        }
        assert!(max_d < 1e-6, "forward vs fast diff {max_d}");
    }
}
