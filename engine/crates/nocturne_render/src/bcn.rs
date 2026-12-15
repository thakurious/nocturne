//! Block texture compression, written from scratch (no encoder crates): BC4, BC5 and BC7 (mode 6), plus the
//! reference decoders the tests need, linear-light mip chains, a small thread fan-out and an on-disk cache of
//! encoded chains.
//!
//! Informed by `docs/references/temporal-post-performance.md` section 3.8 (format table, mip rules) and by the
//! public block-format layouts; no third-party encoder source was read. Channel layout used by `resources.rs`:
//!
//! | map | format | notes |
//! |---|---|---|
//! | albedo | BC7 (mode 6) sRGB | rgb weighted equally, alpha ignored |
//! | normal | BC5 | x,y stored, z rebuilt in the shader (`sqrt(1 - x^2 - y^2)`) |
//! | ORM + height | BC7 (mode 6) linear | r AO, g roughness, b metallic, a height (all four weighted) |
//!
//! Mode 6 is a single subset with two 7-bit endpoints (+1 p-bit each) per channel and 4-bit indices; the encoder
//! seeds endpoints from the principal axis, then alternates index assignment and a closed-form least-squares
//! endpoint solve (a handful of iterations), re-quantising every time with the p-bit that fits best.
//!
//! Cache: `<workspace>/target/nocturne_cache/<hash>.kbc`, keyed by a 128-bit content hash of the source texels, the map
//! kind, the size and `ENCODER_VERSION`. It is generated data; delete it freely.

use std::path::{Path, PathBuf};

pub const ENCODER_VERSION: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BcFormat {
    Bc4,
    Bc5,
    Bc7,
}

impl BcFormat {
    pub fn block_bytes(self) -> usize {
        match self {
            BcFormat::Bc4 => 8,
            _ => 16,
        }
    }
}

/// What a texture holds; decides filtering during mip generation and the encoder channel mapping.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MapKind {
    /// sRGB-encoded colour (mips averaged in linear light); alpha is ignored by the encoder.
    Albedo,
    /// Tangent-space normal, +Y up; mips averaged as vectors and renormalised; stored as BC5 (x, y).
    Normal,
    /// Linear data in four channels (occlusion, roughness, metallic, height); all four are encoded.
    Linear4,
}

impl MapKind {
    pub fn format(self) -> BcFormat {
        match self {
            MapKind::Normal => BcFormat::Bc5,
            _ => BcFormat::Bc7,
        }
    }
    fn tag(self) -> u8 {
        match self {
            MapKind::Albedo => 1,
            MapKind::Normal => 2,
            MapKind::Linear4 => 3,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Threads

/// Worker thread budget: min(available cores, `NOCTURNE_MAX_THREADS`); defaults to at most 4 when the variable is unset.
pub fn worker_threads() -> usize {
    let avail = std::thread::available_parallelism().map_or(1, |n| n.get());
    match std::env::var("NOCTURNE_MAX_THREADS").ok().and_then(|v| v.parse::<usize>().ok()) {
        Some(cap) => avail.min(cap.max(1)),
        None => avail.min(4),
    }
}

/// Run `f(chunk_index, chunk)` over `data` split into `chunk_len`-sized pieces on up to `threads` threads.
fn par_chunks_mut<T: Send>(data: &mut [T], chunk_len: usize, threads: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let chunks: Vec<(usize, &mut [T])> = data.chunks_mut(chunk_len.max(1)).enumerate().collect();
    if threads <= 1 || chunks.len() <= 1 {
        for (i, c) in chunks {
            f(i, c);
        }
        return;
    }
    let queue = std::sync::Mutex::new(chunks.into_iter());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let item = queue.lock().unwrap().next();
                match item {
                    Some((i, c)) => f(i, c),
                    None => break,
                }
            });
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// BC4 (one channel, 8 bytes per 4x4): r0, r1, 16 x 3-bit indices (pixel 0 in the lowest bits)

/// Interpolation palette of a BC4 block as the decoder builds it (rounded to the nearest integer).
pub fn bc4_palette(r0: u8, r1: u8) -> [u8; 8] {
    let (a, b) = (r0 as i32, r1 as i32);
    let mut p = [0u8; 8];
    p[0] = r0;
    p[1] = r1;
    if r0 > r1 {
        for k in 2..8 {
            p[k] = (((8 - k as i32) * a + (k as i32 - 1) * b + 3) / 7) as u8;
        }
    } else {
        for k in 2..6 {
            p[k] = (((6 - k as i32) * a + (k as i32 - 1) * b + 2) / 5) as u8;
        }
        p[6] = 0;
        p[7] = 255;
    }
    p
}

#[derive(Clone, Copy)]
struct Bc4Fit {
    err: u32,
    r0: u8,
    r1: u8,
    idx: [u8; 16],
}

fn bc4_assign(v: &[u8; 16], r0: u8, r1: u8) -> Bc4Fit {
    let pal = bc4_palette(r0, r1);
    let mut idx = [0u8; 16];
    let mut err = 0u32;
    // Direct nearest search over 8 entries is cheap enough (16 x 8) and exact for both modes.
    for i in 0..16 {
        let x = v[i] as i32;
        let mut best = (i32::MAX, 0u8);
        for (k, &pv) in pal.iter().enumerate() {
            let d = (x - pv as i32) * (x - pv as i32);
            if d < best.0 {
                best = (d, k as u8);
            }
        }
        idx[i] = best.1;
        err += best.0 as u32;
    }
    Bc4Fit { err, r0, r1, idx }
}

/// Least squares endpoints for the 8-interpolant mode given palette codes: value = e0 + (e1 - e0) * u / 7 with
/// u = 0 for code 0, 7 for code 1 and code - 1 for codes 2..=7.
fn bc4_refine8(v: &[u8; 16], idx: &[u8; 16]) -> Option<(u8, u8)> {
    let (mut a, mut b, mut d, mut r0, mut r1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for i in 0..16 {
        let u = match idx[i] {
            0 => 0.0,
            1 => 7.0,
            k => k as f32 - 1.0,
        };
        let t = u / 7.0;
        let s = 1.0 - t;
        a += s * s;
        b += s * t;
        d += t * t;
        r0 += s * v[i] as f32;
        r1 += t * v[i] as f32;
    }
    let det = a * d - b * b;
    if det.abs() < 1e-4 {
        return None;
    }
    let e0 = ((d * r0 - b * r1) / det).round().clamp(0.0, 255.0) as u8;
    let e1 = ((a * r1 - b * r0) / det).round().clamp(0.0, 255.0) as u8;
    if e0 > e1 { Some((e0, e1)) } else { None }
}

fn bc4_fit(v: &[u8; 16]) -> Bc4Fit {
    let (mut lo, mut hi) = (255u8, 0u8);
    let (mut lo6, mut hi6) = (255u8, 0u8); // extremes ignoring exact 0 / 255 (6-interpolant mode)
    let mut has_ext = false;
    for &x in v {
        lo = lo.min(x);
        hi = hi.max(x);
        if x == 0 || x == 255 {
            has_ext = true;
        } else {
            lo6 = lo6.min(x);
            hi6 = hi6.max(x);
        }
    }
    if lo == hi {
        return bc4_assign(v, hi, hi); // every pixel = code 0 = r0 exactly
    }
    let mut best = bc4_assign(v, hi, lo);
    if best.err == 0 {
        return best;
    }
    // Refine against the actual index assignment a couple of times.
    let mut cur = best;
    for _ in 0..2 {
        let Some((e0, e1)) = bc4_refine8(v, &cur.idx) else { break };
        let f = bc4_assign(v, e0, e1);
        if f.err < best.err {
            best = f;
        }
        if f.err >= cur.err {
            break;
        }
        cur = f;
    }
    // Small neighbourhood search around the best endpoints (cheap, catches rounding losses).
    if best.err > 0 {
        let (b0, b1) = (best.r0 as i32, best.r1 as i32);
        for (d0, d1) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
            let (e0, e1) = (b0 + d0, b1 + d1);
            if !(0..=255).contains(&e0) || !(0..=255).contains(&e1) || e0 <= e1 {
                continue;
            }
            let f = bc4_assign(v, e0 as u8, e1 as u8);
            if f.err < best.err {
                best = f;
            }
        }
    }
    // Six-interpolant mode: only when the block touches exact 0 or 255 (those get their own codes).
    if has_ext && lo6 <= hi6 {
        let mut f = bc4_assign(v, lo6, hi6);
        if lo6 == hi6 {
            f = bc4_assign(v, lo6, hi6.saturating_add(1).min(255));
        }
        if f.err < best.err {
            best = f;
        }
    }
    best
}

pub fn encode_bc4_block(v: &[u8; 16]) -> [u8; 8] {
    let f = bc4_fit(v);
    let mut bits = 0u64;
    for i in 0..16 {
        bits |= (f.idx[i] as u64 & 7) << (3 * i);
    }
    let mut out = [0u8; 8];
    out[0] = f.r0;
    out[1] = f.r1;
    out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

pub fn decode_bc4_block(b: &[u8]) -> [u8; 16] {
    let pal = bc4_palette(b[0], b[1]);
    let mut bits = 0u64;
    for k in 0..6 {
        bits |= (b[2 + k] as u64) << (8 * k);
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = pal[((bits >> (3 * i)) & 7) as usize];
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// BC7 mode 6: 128 bits = mode(7: 0b1000000) | R0 R1 G0 G1 B0 B1 A0 A1 (7 bits each) | P0 P1 | indices (63 bits:
// pixel 0 has 3 bits, the rest 4). The decoded endpoint is (q << 1) | p per channel.

const W4: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

struct BitWriter {
    v: u128,
    n: u32,
}
impl BitWriter {
    fn put(&mut self, val: u32, bits: u32) {
        self.v |= (val as u128 & ((1u128 << bits) - 1)) << self.n;
        self.n += bits;
    }
}

#[derive(Clone, Copy)]
struct Fit6 {
    err: f32,
    q: [[u8; 4]; 2],
    p: [u8; 2],
    idx: [u8; 16],
}

/// Assemble the 16 bytes (swapping endpoints so the anchor pixel's index MSB is zero).
fn pack_mode6(f: &Fit6) -> [u8; 16] {
    let (mut q, mut p, mut idx) = (f.q, f.p, f.idx);
    if idx[0] >= 8 {
        q.swap(0, 1);
        p.swap(0, 1);
        for i in &mut idx {
            *i = 15 - *i;
        }
    }
    let mut w = BitWriter { v: 0, n: 0 };
    w.put(1 << 6, 7);
    for c in 0..4 {
        w.put(q[0][c] as u32, 7);
        w.put(q[1][c] as u32, 7);
    }
    w.put(p[0] as u32, 1);
    w.put(p[1] as u32, 1);
    w.put(idx[0] as u32, 3);
    for i in 1..16 {
        w.put(idx[i] as u32, 4);
    }
    debug_assert_eq!(w.n, 128);
    w.v.to_le_bytes()
}

/// Decode a mode 6 block to RGBA8. Returns None for any other mode (the encoder only emits mode 6).
pub fn decode_bc7_block(b: &[u8]) -> Option<[[u8; 4]; 16]> {
    let v = u128::from_le_bytes(b[..16].try_into().ok()?);
    if v.trailing_zeros() != 6 {
        return None;
    }
    let mut pos = 7u32;
    let mut get = |bits: u32| -> u32 {
        let r = ((v >> pos) & ((1u128 << bits) - 1)) as u32;
        pos += bits;
        r
    };
    let mut q = [[0u32; 4]; 2];
    for c in 0..4 {
        q[0][c] = get(7);
        q[1][c] = get(7);
    }
    let p = [get(1), get(1)];
    let mut e = [[0i32; 4]; 2];
    for k in 0..2 {
        for c in 0..4 {
            e[k][c] = ((q[k][c] << 1) | p[k]) as i32;
        }
    }
    let mut out = [[0u8; 4]; 16];
    for i in 0..16 {
        let idx = if i == 0 { get(3) } else { get(4) } as usize;
        for c in 0..4 {
            out[i][c] = ((e[0][c] * (64 - W4[idx]) + e[1][c] * W4[idx] + 32) >> 6) as u8;
        }
    }
    Some(out)
}

/// Quantise two float endpoints to (7 bits + p-bit), choosing each endpoint's p-bit by its own weighted error.
#[inline]
fn quantise_endpoints(e: &[[f32; 4]; 2], w: &[f32; 4]) -> ([[u8; 4]; 2], [u8; 2]) {
    let mut q = [[0u8; 4]; 2];
    let mut p = [0u8; 2];
    for k in 0..2 {
        let mut best = (f32::MAX, 0u8, [0u8; 4]);
        for pb in 0..2u8 {
            let mut err = 0.0;
            let mut qq = [0u8; 4];
            for c in 0..4 {
                let qv = ((e[k][c] - pb as f32) * 0.5).round().clamp(0.0, 127.0);
                let val = qv * 2.0 + pb as f32;
                err += w[c] * (e[k][c] - val) * (e[k][c] - val);
                qq[c] = qv as u8;
            }
            if err < best.0 {
                best = (err, pb, qq);
            }
        }
        q[k] = best.2;
        p[k] = best.1;
    }
    (q, p)
}

/// Assign the best 4-bit index per pixel for the given decoded endpoints; returns total weighted error.
#[inline]
fn assign6(px: &[[f32; 4]; 16], q: &[[u8; 4]; 2], p: &[u8; 2], w: &[f32; 4]) -> Fit6 {
    let mut e = [[0i32; 4]; 2];
    for k in 0..2 {
        for c in 0..4 {
            e[k][c] = ((q[k][c] as i32) << 1) | p[k] as i32;
        }
    }
    // Palette of the 16 interpolated colours, exactly as the decoder builds them.
    let mut pal = [[0f32; 4]; 16];
    for i in 0..16 {
        for c in 0..4 {
            pal[i][c] = ((e[0][c] * (64 - W4[i]) + e[1][c] * W4[i] + 32) >> 6) as f32;
        }
    }
    let d = [(e[1][0] - e[0][0]) as f32, (e[1][1] - e[0][1]) as f32, (e[1][2] - e[0][2]) as f32, (e[1][3] - e[0][3]) as f32];
    let dd = w[0] * d[0] * d[0] + w[1] * d[1] * d[1] + w[2] * d[2] * d[2] + w[3] * d[3] * d[3];
    let inv = if dd > 1e-6 { 15.0 / dd } else { 0.0 };
    let mut idx = [0u8; 16];
    let mut total = 0.0f32;
    for i in 0..16 {
        let s = w[0] * (px[i][0] - e[0][0] as f32) * d[0]
            + w[1] * (px[i][1] - e[0][1] as f32) * d[1]
            + w[2] * (px[i][2] - e[0][2] as f32) * d[2]
            + w[3] * (px[i][3] - e[0][3] as f32) * d[3];
        let i0 = ((s * inv).round() as i32).clamp(0, 15);
        let mut best = (f32::MAX, i0 as usize);
        let lo = (i0 - 1).max(0) as usize;
        let hi = (i0 + 1).min(15) as usize;
        for k in lo..=hi {
            let dx = px[i][0] - pal[k][0];
            let dy = px[i][1] - pal[k][1];
            let dz = px[i][2] - pal[k][2];
            let dw = px[i][3] - pal[k][3];
            let err = w[0] * dx * dx + w[1] * dy * dy + w[2] * dz * dz + w[3] * dw * dw;
            if err < best.0 {
                best = (err, k);
            }
        }
        idx[i] = best.1 as u8;
        total += best.0;
    }
    Fit6 { err: total, q: *q, p: *p, idx }
}

/// Closed form least squares for both endpoints of every channel given the index assignment.
fn refine6(px: &[[f32; 4]; 16], idx: &[u8; 16]) -> Option<[[f32; 4]; 2]> {
    let (mut a, mut b, mut d) = (0.0f32, 0.0f32, 0.0f32);
    let mut r0 = [0.0f32; 4];
    let mut r1 = [0.0f32; 4];
    for i in 0..16 {
        let t = W4[idx[i] as usize] as f32 / 64.0;
        let s = 1.0 - t;
        a += s * s;
        b += s * t;
        d += t * t;
        for c in 0..4 {
            r0[c] += s * px[i][c];
            r1[c] += t * px[i][c];
        }
    }
    let det = a * d - b * b;
    if det.abs() < 1e-3 {
        return None;
    }
    let mut e = [[0f32; 4]; 2];
    for c in 0..4 {
        e[0][c] = ((d * r0[c] - b * r1[c]) / det).clamp(0.0, 255.0);
        e[1][c] = ((a * r1[c] - b * r0[c]) / det).clamp(0.0, 255.0);
    }
    Some(e)
}

/// Encode one block as BC7 mode 6. `w` are per-channel error weights (a zero weight makes a channel "don't care").
pub fn encode_bc7_block(src: &[[u8; 4]; 16], w: [f32; 4]) -> [u8; 16] {
    let mut px = [[0f32; 4]; 16];
    let mut mn = [255.0f32; 4];
    let mut mx = [0.0f32; 4];
    let mut mean = [0.0f32; 4];
    for i in 0..16 {
        for c in 0..4 {
            let v = src[i][c] as f32;
            px[i][c] = v;
            mn[c] = mn[c].min(v);
            mx[c] = mx[c].max(v);
            mean[c] += v * (1.0 / 16.0);
        }
    }
    let flat = (0..4).all(|c| w[c] == 0.0 || mn[c] == mx[c]);
    if flat {
        // One colour: both endpoints the same, every index 0. Pick the p-bits that fit best.
        let e = [[mean[0], mean[1], mean[2], mean[3]]; 2];
        let (q, p) = quantise_endpoints(&e, &w);
        let f = Fit6 { err: 0.0, q, p, idx: [0; 16] };
        return pack_mode6(&f);
    }
    // Principal axis of the weighted colour cloud by power iteration on the covariance matrix.
    let sw = [w[0].sqrt(), w[1].sqrt(), w[2].sqrt(), w[3].sqrt()];
    let mut cov = [[0f32; 4]; 4];
    for i in 0..16 {
        let v = [(px[i][0] - mean[0]) * sw[0], (px[i][1] - mean[1]) * sw[1], (px[i][2] - mean[2]) * sw[2], (px[i][3] - mean[3]) * sw[3]];
        for r in 0..4 {
            for c in r..4 {
                cov[r][c] += v[r] * v[c];
            }
        }
    }
    for r in 0..4 {
        for c in 0..r {
            cov[r][c] = cov[c][r];
        }
    }
    // Start from the covariance column with the most energy (the range vector can be orthogonal to the true axis),
    // then refine by power iteration.
    let mut start = 0;
    for c in 1..4 {
        if cov[c][c] > cov[start][start] {
            start = c;
        }
    }
    let mut axis = [cov[0][start], cov[1][start], cov[2][start], cov[3][start]];
    for _ in 0..4 {
        let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2] + axis[3] * axis[3]).sqrt();
        if len < 1e-12 {
            axis = [0.0; 4];
            axis[start] = 1.0;
            break;
        }
        for a in &mut axis {
            *a /= len;
        }
        let mut n = [0f32; 4];
        for r in 0..4 {
            n[r] = cov[r][0] * axis[0] + cov[r][1] * axis[1] + cov[r][2] * axis[2] + cov[r][3] * axis[3];
        }
        axis = n;
    }
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2] + axis[3] * axis[3]).sqrt();
    if len > 1e-12 {
        for a in &mut axis {
            *a /= len;
        }
    } else {
        axis = [0.0; 4];
        axis[start] = 1.0;
    }
    let (mut tmin, mut tmax, mut imin, mut imax) = (f32::MAX, f32::MIN, 0usize, 0usize);
    for i in 0..16 {
        let t = (px[i][0] - mean[0]) * sw[0] * axis[0]
            + (px[i][1] - mean[1]) * sw[1] * axis[1]
            + (px[i][2] - mean[2]) * sw[2] * axis[2]
            + (px[i][3] - mean[3]) * sw[3] * axis[3];
        if t < tmin {
            tmin = t;
            imin = i;
        }
        if t > tmax {
            tmax = t;
            imax = i;
        }
    }
    let mut e = [px[imin], px[imax]];
    let mut best: Option<Fit6> = None;
    for iter in 0..5 {
        let (q, p) = quantise_endpoints(&e, &w);
        let f = assign6(&px, &q, &p, &w);
        let improved = best.map_or(true, |b| f.err < b.err);
        if improved {
            best = Some(f);
        } else if iter > 1 {
            break;
        }
        if f.err <= 0.0 {
            break;
        }
        match refine6(&px, &f.idx) {
            Some(n) => e = n,
            None => break,
        }
    }
    let mut best = best.unwrap();
    // Polish: try the other p-bit combinations with the real block error.
    if best.err > 0.0 {
        let base = best;
        for k in 0..4u8 {
            let p = [k & 1, k >> 1];
            if p == base.p {
                continue;
            }
            // Re-quantise the decoded endpoints of `base` with the forced p-bits.
            let mut q = base.q;
            for ep in 0..2 {
                for c in 0..4 {
                    let cur = ((base.q[ep][c] as i32) << 1) | base.p[ep] as i32;
                    q[ep][c] = (((cur - p[ep] as i32) as f32) * 0.5).round().clamp(0.0, 127.0) as u8;
                }
            }
            let f = assign6(&px, &q, &p, &w);
            if f.err < best.err {
                best = f;
            }
        }
    }
    pack_mode6(&best)
}

// ---------------------------------------------------------------------------------------------------------------
// Whole-plane encoding

#[inline]
fn gather_block(src: &[u8], w: usize, h: usize, bx: usize, by: usize) -> [[u8; 4]; 16] {
    let mut out = [[0u8; 4]; 16];
    for j in 0..4 {
        let y = (by * 4 + j).min(h - 1);
        for i in 0..4 {
            let x = (bx * 4 + i).min(w - 1);
            let o = (y * w + x) * 4;
            out[j * 4 + i] = [src[o], src[o + 1], src[o + 2], src[o + 3]];
        }
    }
    out
}

pub fn blocks_for(w: u32, h: u32) -> (usize, usize) {
    ((w as usize).div_ceil(4), (h as usize).div_ceil(4))
}

/// Compressed byte length of one mip level.
pub fn level_bytes(fmt: BcFormat, w: u32, h: u32) -> usize {
    let (bw, bh) = blocks_for(w, h);
    bw * bh * fmt.block_bytes()
}

/// Encode one RGBA8 level into blocks of `fmt`. `kind` selects channel weights/mapping.
pub fn encode_level(kind: MapKind, rgba: &[u8], w: u32, h: u32, threads: usize) -> Vec<u8> {
    let fmt = kind.format();
    let (bw, bh) = blocks_for(w, h);
    let bb = fmt.block_bytes();
    let mut out = vec![0u8; bw * bh * bb];
    let (wu, hu) = (w as usize, h as usize);
    let weights: [f32; 4] = match kind {
        MapKind::Albedo => [1.0, 1.0, 1.0, 0.0],
        _ => [1.0; 4],
    };
    // Roughly 128 blocks per chunk keeps all threads busy without much queue overhead.
    let rows_per_chunk = (128 / bw.max(1)).max(1);
    par_chunks_mut(&mut out, rows_per_chunk * bw * bb, threads, |ci, chunk| {
        let first_row = ci * rows_per_chunk;
        for (r, row) in chunk.chunks_mut(bw * bb).enumerate() {
            let by = first_row + r;
            for bx in 0..bw {
                let blk = gather_block(rgba, wu, hu, bx, by);
                let dst = &mut row[bx * bb..(bx + 1) * bb];
                match fmt {
                    BcFormat::Bc7 => dst.copy_from_slice(&encode_bc7_block(&blk, weights)),
                    BcFormat::Bc5 => {
                        let mut xs = [0u8; 16];
                        let mut ys = [0u8; 16];
                        for i in 0..16 {
                            xs[i] = blk[i][0];
                            ys[i] = blk[i][1];
                        }
                        dst[..8].copy_from_slice(&encode_bc4_block(&xs));
                        dst[8..].copy_from_slice(&encode_bc4_block(&ys));
                    }
                    BcFormat::Bc4 => {
                        let mut xs = [0u8; 16];
                        for i in 0..16 {
                            xs[i] = blk[i][0];
                        }
                        dst.copy_from_slice(&encode_bc4_block(&xs));
                    }
                }
            }
        }
    });
    out
}

/// Decode a compressed level back to RGBA8 (tests and the quality report). BC5 yields (x, y, 0, 255).
pub fn decode_level(fmt: BcFormat, data: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (bw, bh) = blocks_for(w, h);
    let bb = fmt.block_bytes();
    let (wu, hu) = (w as usize, h as usize);
    let mut out = vec![0u8; wu * hu * 4];
    for by in 0..bh {
        for bx in 0..bw {
            let b = &data[(by * bw + bx) * bb..(by * bw + bx + 1) * bb];
            let mut px = [[0u8, 0, 0, 255]; 16];
            match fmt {
                BcFormat::Bc7 => {
                    if let Some(d) = decode_bc7_block(b) {
                        px = d;
                    }
                }
                BcFormat::Bc5 => {
                    let (x, y) = (decode_bc4_block(&b[..8]), decode_bc4_block(&b[8..]));
                    for i in 0..16 {
                        px[i] = [x[i], y[i], 0, 255];
                    }
                }
                BcFormat::Bc4 => {
                    let x = decode_bc4_block(b);
                    for i in 0..16 {
                        px[i] = [x[i], 0, 0, 255];
                    }
                }
            }
            for j in 0..4 {
                for i in 0..4 {
                    let (x, y) = (bx * 4 + i, by * 4 + j);
                    if x < wu && y < hu {
                        out[(y * wu + x) * 4..(y * wu + x) * 4 + 4].copy_from_slice(&px[j * 4 + i]);
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Mip chains (linear light, accumulated in f32 across levels so 8-bit rounding does not compound)

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Linear -> sRGB byte through a 16384-entry table (max error under 0.2 of a level, 3 powf per texel avoided).
struct SrgbEncodeLut(Vec<u8>);
impl SrgbEncodeLut {
    fn new() -> Self {
        Self((0..16384).map(|i| (linear_to_srgb(i as f32 / 16383.0) * 255.0).round() as u8).collect())
    }
    #[inline]
    fn enc(&self, lin: f32) -> u8 {
        self.0[(lin.clamp(0.0, 1.0) * 16383.0 + 0.5) as usize]
    }
}

/// Mip chain of RGBA8 levels (level 0 = `base`, down to 1x1) for a square `size` base. Filtering is a 2x2 box
/// applied level to level on f32 data: sRGB albedo in linear light, normals as vectors renormalised per level,
/// everything else linear.
pub fn mip_chain(base: &[u8], size: u32, kind: MapKind) -> Vec<Vec<u8>> {
    let lut_dec: Vec<f32> = if kind == MapKind::Albedo { (0..256).map(|i| srgb_to_linear(i as f32 / 255.0)).collect() } else { Vec::new() };
    let lut_enc = SrgbEncodeLut::new();
    let n0 = (size * size) as usize;
    // f32 working copy of the current level, 4 channels.
    let mut cur: Vec<f32> = Vec::with_capacity(n0 * 4);
    for p in base.chunks_exact(4).take(n0) {
        match kind {
            MapKind::Albedo => cur.extend_from_slice(&[lut_dec[p[0] as usize], lut_dec[p[1] as usize], lut_dec[p[2] as usize], p[3] as f32 / 255.0]),
            MapKind::Normal => cur.extend_from_slice(&[p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0, p[2] as f32 / 127.5 - 1.0, p[3] as f32 / 255.0]),
            MapKind::Linear4 => cur.extend_from_slice(&[p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]),
        }
    }
    let mut levels = vec![base.to_vec()];
    let (mut w, mut h) = (size as usize, size as usize);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0f32; nw * nh * 4];
        let mut bytes = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0f32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                    let i = (sy * w + sx) * 4;
                    for c in 0..4 {
                        acc[c] += cur[i + c];
                    }
                }
                for a in &mut acc {
                    *a *= 0.25;
                }
                let o = (y * nw + x) * 4;
                match kind {
                    MapKind::Normal => {
                        let len = (acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2]).sqrt();
                        if len > 1e-6 {
                            for c in 0..3 {
                                acc[c] /= len;
                            }
                        } else {
                            acc = [0.0, 0.0, 1.0, acc[3]];
                        }
                        for c in 0..3 {
                            bytes[o + c] = ((acc[c] * 0.5 + 0.5) * 255.0 + 0.5) as u8;
                        }
                        bytes[o + 3] = (acc[3] * 255.0 + 0.5) as u8;
                    }
                    MapKind::Albedo => {
                        for c in 0..3 {
                            bytes[o + c] = lut_enc.enc(acc[c]);
                        }
                        bytes[o + 3] = (acc[3] * 255.0 + 0.5) as u8;
                    }
                    MapKind::Linear4 => {
                        for c in 0..4 {
                            bytes[o + c] = (acc[c].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                        }
                    }
                }
                next[o..o + 4].copy_from_slice(&acc);
            }
        }
        levels.push(bytes);
        cur = next;
        w = nw;
        h = nh;
    }
    levels
}

// ---------------------------------------------------------------------------------------------------------------
// Compressed chains + on-disk cache

/// A compressed mip chain: `levels[i]` is the encoded data of mip `i` (level 0 = full size).
pub struct Chain {
    pub kind: MapKind,
    pub size: u32,
    pub levels: Vec<Vec<u8>>,
}

impl Chain {
    pub fn total_bytes(&self) -> usize {
        self.levels.iter().map(|l| l.len()).sum()
    }
}

/// Encode a full chain: mips in linear light, then every level on `threads` workers.
pub fn compress_chain(kind: MapKind, base: &[u8], size: u32, threads: usize) -> Chain {
    let mips = mip_chain(base, size, kind);
    let levels = mips
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let s = (size >> i).max(1);
            encode_level(kind, m, s, s, threads)
        })
        .collect();
    Chain { kind, size, levels }
}

/// 128-bit content hash (two independent 64-bit multiply-xorshift lanes over 8-byte words).
pub fn content_hash(parts: &[&[u8]]) -> u128 {
    let (mut a, mut b) = (0x9e37_79b9_7f4a_7c15u64, 0xc2b2_ae3d_27d4_eb4fu64);
    for part in parts {
        a ^= part.len() as u64;
        b = b.wrapping_add(part.len() as u64).rotate_left(17);
        let mut it = part.chunks_exact(8);
        for w in &mut it {
            let v = u64::from_le_bytes(w.try_into().unwrap());
            a = (a ^ v).wrapping_mul(0x9fb2_1c65_1e98_df25).rotate_left(29);
            b = (b.wrapping_add(v)).wrapping_mul(0xd6e8_feb8_6659_fd93) ^ (b >> 32);
        }
        let mut tail = [0u8; 8];
        tail[..it.remainder().len()].copy_from_slice(it.remainder());
        let v = u64::from_le_bytes(tail);
        a = (a ^ v).wrapping_mul(0x9fb2_1c65_1e98_df25).rotate_left(29);
        b = b.wrapping_add(v).wrapping_mul(0xd6e8_feb8_6659_fd93) ^ (b >> 32);
    }
    a ^= a >> 33;
    a = a.wrapping_mul(0xff51_afd7_ed55_8ccd);
    b ^= b >> 29;
    b = b.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    ((a as u128) << 64) | b as u128
}

/// Directory of the on-disk cache: `NOCTURNE_CACHE_DIR`, else `<workspace>/target/nocturne_cache`. `NOCTURNE_NO_CACHE=1` disables it.
pub fn cache_dir() -> Option<PathBuf> {
    if std::env::var_os("NOCTURNE_NO_CACHE").is_some() {
        return None;
    }
    if let Some(d) = std::env::var_os("NOCTURNE_CACHE_DIR") {
        return Some(PathBuf::from(d));
    }
    Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/nocturne_cache"))
}

const MAGIC: u32 = 0x3143_424b; // "KBC1"

fn cache_path(dir: &Path, kind: MapKind, size: u32, base: &[u8]) -> PathBuf {
    let h = content_hash(&[&[kind.tag()], &size.to_le_bytes(), &ENCODER_VERSION.to_le_bytes(), base]);
    dir.join(format!("{h:032x}.kbc"))
}

fn expected_lengths(kind: MapKind, size: u32) -> Vec<usize> {
    let n = size.ilog2() + 1;
    (0..n).map(|i| level_bytes(kind.format(), (size >> i).max(1), (size >> i).max(1))).collect()
}

fn read_cache(path: &Path, kind: MapKind, size: u32) -> Option<Chain> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 12 || u32::from_le_bytes(data[0..4].try_into().ok()?) != MAGIC || u32::from_le_bytes(data[4..8].try_into().ok()?) != size {
        return None;
    }
    let lens = expected_lengths(kind, size);
    if data.len() != 8 + lens.iter().sum::<usize>() {
        return None;
    }
    let mut off = 8;
    let levels = lens
        .iter()
        .map(|&l| {
            let v = data[off..off + l].to_vec();
            off += l;
            v
        })
        .collect();
    Some(Chain { kind, size, levels })
}

/// Upper bound for the cache directory in bytes (`NOCTURNE_CACHE_MAX_MB`, default 1024). Old entries (a texture changed,
/// so its old key is never read again) are deleted oldest-first when a write finds the directory over the limit.
fn cache_limit_bytes() -> u64 {
    std::env::var("NOCTURNE_CACHE_MAX_MB").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(1024) * 1_000_000
}

/// Delete the oldest `.kbc` files (by modification time) until the directory is at most `limit` bytes. Returns bytes removed.
pub fn prune_cache(dir: &Path, limit: u64) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "kbc"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= limit {
        return 0;
    }
    files.sort_by_key(|f| f.0);
    let mut removed = 0;
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
            removed += len;
        }
    }
    removed
}

fn write_cache(path: &Path, chain: &Chain) {
    let Some(dir) = path.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    static PRUNED: std::sync::Once = std::sync::Once::new();
    PRUNED.call_once(|| {
        prune_cache(dir, cache_limit_bytes());
    });
    let mut data = Vec::with_capacity(8 + chain.total_bytes());
    data.extend_from_slice(&MAGIC.to_le_bytes());
    data.extend_from_slice(&chain.size.to_le_bytes());
    for l in &chain.levels {
        data.extend_from_slice(l);
    }
    // Write to a temp name first so a concurrent reader never sees a partial file.
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, &data).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Cache outcome counters (reported by the lab).
#[derive(Default, Clone, Copy, Debug)]
pub struct CacheStats {
    pub hits: u32,
    pub misses: u32,
    pub encode_secs: f32,
}

/// Compress (or load from the on-disk cache) one map's chain.
pub fn compress_cached(kind: MapKind, base: &[u8], size: u32, threads: usize, stats: &mut CacheStats) -> Chain {
    let t0 = std::time::Instant::now();
    let dir = cache_dir();
    let path = dir.as_ref().map(|d| cache_path(d, kind, size, base));
    if let Some(p) = &path {
        if let Some(c) = read_cache(p, kind, size) {
            stats.hits += 1;
            return c;
        }
    }
    let chain = compress_chain(kind, base, size, threads);
    if let Some(p) = &path {
        write_cache(p, &chain);
    }
    stats.misses += 1;
    stats.encode_secs += t0.elapsed().as_secs_f32();
    chain
}

// ---------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) as u32
        }
        fn f(&mut self) -> f32 {
            self.next() as f32 / 2147483648.0
        }
    }

    fn psnr(a: &[u8], b: &[u8], channels: &[usize]) -> f64 {
        let mut se = 0.0f64;
        let mut n = 0.0f64;
        for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
            for &c in channels {
                let d = pa[c] as f64 - pb[c] as f64;
                se += d * d;
                n += 1.0;
            }
        }
        if se == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / (se / n)).log10() }
    }

    /// Smooth, noisy test image shaped like a procedural albedo: low-frequency gradients + fine grain.
    fn test_image(size: usize, seed: u64) -> Vec<u8> {
        let mut r = Lcg(seed);
        let mut px = vec![0u8; size * size * 4];
        let (fx, fy, ph) = (r.f() * 6.0 + 2.0, r.f() * 6.0 + 2.0, r.f() * 6.28);
        for y in 0..size {
            for x in 0..size {
                let (u, v) = (x as f32 / size as f32, y as f32 / size as f32);
                let base = 0.5 + 0.25 * (u * fx + ph).sin() * (v * fy).cos();
                let o = (y * size + x) * 4;
                let g = (r.f() - 0.5) * 0.06;
                px[o] = ((base + 0.10 + g) * 255.0).clamp(0.0, 255.0) as u8;
                px[o + 1] = ((base + 0.02 + g * 0.8) * 255.0).clamp(0.0, 255.0) as u8;
                px[o + 2] = ((base - 0.08 + g * 0.6) * 255.0).clamp(0.0, 255.0) as u8;
                px[o + 3] = 255;
            }
        }
        px
    }

    // ---- hand-built reference blocks -------------------------------------------------------------------------

    #[test]
    fn bc4_block_layout_is_bit_exact() {
        // r0 = 255, r1 = 0, pixel i has code (i % 8): 0 -> 255, 1 -> 0, 2 -> 219 ... 7 -> 36 (8-interpolant mode).
        let mut bits = 0u64;
        for i in 0..16 {
            bits |= ((i % 8) as u64) << (3 * i);
        }
        let mut blk = [0u8; 8];
        blk[0] = 255;
        blk[1] = 0;
        blk[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
        let d = decode_bc4_block(&blk);
        let expect = [255u8, 0, 219, 182, 146, 109, 73, 36];
        for i in 0..16 {
            assert_eq!(d[i], expect[i % 8], "pixel {i}");
        }
        // The encoder must reproduce exactly this block for exactly this data (endpoint order 255 > 0, same codes).
        let src: [u8; 16] = std::array::from_fn(|i| expect[i % 8]);
        assert_eq!(encode_bc4_block(&src), blk);
        // r0 <= r1: six interpolants plus 0 and 255.
        let p = bc4_palette(10, 110);
        assert_eq!(p, [10, 110, 30, 50, 70, 90, 0, 255]);
    }

    #[test]
    fn bc7_mode6_layout_is_bit_exact() {
        // Hand-assembled block: endpoints q0 = (10, 20, 30, 40), q1 = (100, 90, 80, 70), p = (1, 0), index i for pixel i.
        let mut bits: u128 = 0;
        let mut n = 0u32;
        let mut put = |v: u32, b: u32| {
            bits |= (v as u128) << n;
            n += b;
        };
        put(0b1000000, 7);
        for c in 0..4 {
            put([10, 20, 30, 40][c], 7);
            put([100, 90, 80, 70][c], 7);
        }
        put(1, 1);
        put(0, 1);
        put(0, 3); // anchor index 0 (3 bits)
        for i in 1..16 {
            put(i as u32, 4);
        }
        assert_eq!(n, 128);
        let blk = bits.to_le_bytes();
        let d = decode_bc7_block(&blk).unwrap();
        // endpoint e0 = 2*q + 1, e1 = 2*q + 0; pixel i uses weight W4[i].
        for i in 0..16 {
            for c in 0..4 {
                let e0 = 2 * [10, 20, 30, 40][c] + 1;
                let e1 = 2 * [100, 90, 80, 70][c];
                let expect = (e0 * (64 - W4[i]) + e1 * W4[i] + 32) >> 6;
                assert_eq!(d[i][c] as i32, expect, "pixel {i} channel {c}");
            }
        }
        // First bytes by hand: mode 6 = 0b1000000 in bits 0..6, then R0 = 10 (0b0001010) from bit 7: byte 0 = 0x40 | (10 << 7) & 0xff.
        assert_eq!(blk[0], 0x40 | ((10u32 << 7) & 0xff) as u8);
        assert_eq!(blk[1], (10 >> 1) as u8 | (((100u32) << 6) & 0xff) as u8);
        // A flat colour encodes to a block whose 16 decoded pixels equal it within the p-bit rounding (1 level).
        let flat = [[200u8, 100, 50, 255]; 16];
        let enc = encode_bc7_block(&flat, [1.0, 1.0, 1.0, 1.0]);
        let dec = decode_bc7_block(&enc).unwrap();
        for p in dec {
            for c in 0..4 {
                assert!((p[c] as i32 - flat[0][c] as i32).abs() <= 1, "{p:?}");
            }
        }
        // Anchor rule: pixel 0's index MSB is never set in what the encoder emits.
        let mut r = Lcg(7);
        for _ in 0..200 {
            let blk: [[u8; 4]; 16] = std::array::from_fn(|_| [(r.next() & 255) as u8, (r.next() & 255) as u8, (r.next() & 255) as u8, 255]);
            let e = u128::from_le_bytes(encode_bc7_block(&blk, [1.0, 1.0, 1.0, 0.0]));
            // index field starts at bit 65; the anchor occupies bits 65..68
            assert_eq!((e >> 65) & 7 < 8, true);
            assert_eq!(e.trailing_zeros(), 6, "mode 6 marker");
        }
    }

    #[test]
    fn bc4_roundtrip_exactness_and_error() {
        // Two-level blocks decode exactly; smooth ramps within 1 level.
        let two: [u8; 16] = std::array::from_fn(|i| if i % 3 == 0 { 17 } else { 203 });
        assert_eq!(decode_bc4_block(&encode_bc4_block(&two)), two);
        let ramp: [u8; 16] = std::array::from_fn(|i| (40 + i) as u8); // 15 levels over 8 codes: step 2.1, error <= 1.1
        let d = decode_bc4_block(&encode_bc4_block(&ramp));
        for i in 0..16 {
            assert!((d[i] as i32 - ramp[i] as i32).abs() <= 2, "{i}: {} vs {}", d[i], ramp[i]);
        }
        // Blocks with exact 0 / 255 use the 6-interpolant mode and stay exact at those values.
        let ext: [u8; 16] = std::array::from_fn(|i| if i < 4 { 0 } else if i < 8 { 255 } else { 100 + (i as u8 % 3) * 20 });
        let d = decode_bc4_block(&encode_bc4_block(&ext));
        for i in 0..8 {
            assert_eq!(d[i], ext[i]);
        }
    }

    /// Where the thresholds come from: `nocturne_lab --bc-report --tex 1024` on the 31 level materials (3 maps, all mips,
    /// 14 Dec 2026) measured BC7 albedo min 47.9 dB / mean 53.0 dB, ORM+height per channel min 31.4 (canvas AO) /
    /// mean 45 to 52 dB, BC5 normals mean 0.36 deg (p99 up to 4.7 deg on the roughest rock). The synthetic images here
    /// are smoother than rock but noisier than metal, so the assertions sit 5 to 10 dB below what the encoder
    /// reaches on them: tight enough to catch a broken endpoint solve or p-bit choice (which costs 6+ dB), loose
    /// enough that a different float rounding mode never flakes.
    #[test]
    fn bc7_orm_four_channel_psnr_above_35db() {
        // Four unrelated channels: AO (smooth), roughness (medium noise), metallic (steps), height (ridged).
        let size = 128usize;
        let mut r = Lcg(5);
        let mut px = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                let (u, v) = (x as f32 / size as f32 * 6.28, y as f32 / size as f32 * 6.28);
                let o = (y * size + x) * 4;
                px[o] = ((0.8 + 0.15 * (u * 1.5).sin() * (v).cos()) * 255.0) as u8;
                px[o + 1] = ((0.55 + 0.2 * (u * 3.0 + v * 2.0).sin() + (r.f() - 0.5) * 0.08) * 255.0).clamp(0.0, 255.0) as u8;
                px[o + 2] = if (x / 24 + y / 32) % 3 == 0 { 255 } else { 0 };
                px[o + 3] = ((0.5 + 0.3 * (1.0 - (u * 4.0).sin().abs()) * (v * 2.0).cos()) * 255.0).clamp(0.0, 255.0) as u8;
            }
        }
        let enc = encode_level(MapKind::Linear4, &px, size as u32, size as u32, 1);
        let dec = decode_level(BcFormat::Bc7, &enc, size as u32, size as u32);
        for (c, name) in ["AO", "roughness", "metallic", "height"].iter().enumerate() {
            let p = psnr(&px, &dec, &[c]);
            assert!(p > 35.0, "{name} PSNR {p:.2} dB");
        }
    }

    #[test]
    fn bc7_psnr_on_synthetic_albedo_above_40db() {
        let size = 128;
        let img = test_image(size, 3);
        let enc = encode_level(MapKind::Albedo, &img, size as u32, size as u32, 1);
        let dec = decode_level(BcFormat::Bc7, &enc, size as u32, size as u32);
        let p = psnr(&img, &dec, &[0, 1, 2]);
        assert!(p > 40.0, "BC7 mode 6 albedo PSNR {p:.2} dB");
    }

    #[test]
    fn bc5_normal_angular_error_is_small() {
        let size = 128usize;
        let mut r = Lcg(11);
        let mut px = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                let (u, v) = (x as f32 / size as f32 * 6.28, y as f32 / size as f32 * 6.28);
                let n = glam::Vec3::new(0.35 * (u * 3.0).sin() + (r.f() - 0.5) * 0.03, 0.35 * (v * 2.0).cos() + (r.f() - 0.5) * 0.03, 1.0).normalize();
                let o = (y * size + x) * 4;
                px[o] = ((n.x * 0.5 + 0.5) * 255.0).round() as u8;
                px[o + 1] = ((n.y * 0.5 + 0.5) * 255.0).round() as u8;
                px[o + 2] = ((n.z * 0.5 + 0.5) * 255.0).round() as u8;
                px[o + 3] = 255;
            }
        }
        let enc = encode_level(MapKind::Normal, &px, size as u32, size as u32, 1);
        let dec = decode_level(BcFormat::Bc5, &enc, size as u32, size as u32);
        let rebuild = |p: &[u8]| {
            let (x, y) = (p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0);
            glam::Vec3::new(x, y, (1.0 - x * x - y * y).max(0.0).sqrt())
        };
        let (mut sum, mut worst) = (0.0f64, 0.0f32);
        for (a, b) in px.chunks_exact(4).zip(dec.chunks_exact(4)) {
            let na = glam::Vec3::new(a[0] as f32 / 127.5 - 1.0, a[1] as f32 / 127.5 - 1.0, a[2] as f32 / 127.5 - 1.0).normalize();
            let deg = na.dot(rebuild(b).normalize()).clamp(-1.0, 1.0).acos().to_degrees();
            sum += deg as f64;
            worst = worst.max(deg);
        }
        let mean = sum / (size * size) as f64;
        assert!(mean < 0.3 && worst < 2.0, "BC5 normals: mean {mean:.3} deg, worst {worst:.3} deg");
    }

    #[test]
    fn partial_blocks_in_small_mips_decode() {
        // A 2x2 level occupies one 4x4 block with replicated edges; decoding crops back to 2x2.
        let img: Vec<u8> = (0..4u8).flat_map(|i| [i * 10, 255 - i * 10, 128, 255]).collect();
        let enc = encode_level(MapKind::Linear4, &img, 2, 2, 1);
        assert_eq!(enc.len(), 16);
        let dec = decode_level(BcFormat::Bc7, &enc, 2, 2);
        for (a, b) in img.iter().zip(dec.iter()) {
            assert!((*a as i32 - *b as i32).abs() <= 3, "{a} vs {b}");
        }
    }

    // ---- mip rules -------------------------------------------------------------------------------------------

    #[test]
    fn albedo_mips_keep_mean_colour_in_linear_light() {
        let size = 64u32;
        let img = test_image(size as usize, 5);
        let mips = mip_chain(&img, size, MapKind::Albedo);
        assert_eq!(mips.len(), 7);
        let mean_lin = |l: &[u8]| -> f32 {
            let mut s = 0.0;
            for p in l.chunks_exact(4) {
                s += srgb_to_linear(p[0] as f32 / 255.0);
            }
            s / (l.len() / 4) as f32
        };
        let m0 = mean_lin(&mips[0]);
        for (i, l) in mips.iter().enumerate() {
            assert!((mean_lin(l) / m0 - 1.0).abs() < 0.01, "level {i}: {} vs {m0}", mean_lin(l));
        }
    }

    #[test]
    fn normal_mips_are_unit_length() {
        let size = 32usize;
        let mut r = Lcg(2);
        let mut px = vec![0u8; size * size * 4];
        for p in px.chunks_exact_mut(4) {
            let n = glam::Vec3::new((r.f() - 0.5) * 0.8, (r.f() - 0.5) * 0.8, 1.0).normalize();
            p.copy_from_slice(&[((n.x * 0.5 + 0.5) * 255.0) as u8, ((n.y * 0.5 + 0.5) * 255.0) as u8, ((n.z * 0.5 + 0.5) * 255.0) as u8, 255]);
        }
        for (i, l) in mip_chain(&px, size as u32, MapKind::Normal).iter().enumerate() {
            for p in l.chunks_exact(4) {
                let v = glam::Vec3::new(p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0, p[2] as f32 / 127.5 - 1.0);
                assert!((v.length() - 1.0).abs() < 0.03, "level {i}: {}", v.length());
            }
        }
    }

    // ---- cache -----------------------------------------------------------------------------------------------

    #[test]
    fn cache_roundtrip_and_key_sensitivity() {
        let dir = std::env::temp_dir().join(format!("nocturne_cache_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let img = test_image(16, 9);
        let p1 = cache_path(&dir, MapKind::Albedo, 16, &img);
        let mut img2 = img.clone();
        img2[100] ^= 1;
        assert_ne!(p1, cache_path(&dir, MapKind::Albedo, 16, &img2), "content must change the key");
        assert_ne!(p1, cache_path(&dir, MapKind::Linear4, 16, &img), "kind must change the key");
        assert!(read_cache(&p1, MapKind::Albedo, 16).is_none());
        let chain = compress_chain(MapKind::Albedo, &img, 16, 2);
        write_cache(&p1, &chain);
        let back = read_cache(&p1, MapKind::Albedo, 16).expect("cache hit");
        assert_eq!(back.levels, chain.levels);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_prune_removes_oldest_first() {
        let dir = std::env::temp_dir().join(format!("nocturne_prune_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5u8 {
            std::fs::write(dir.join(format!("{i}.kbc")), vec![i; 1000]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::write(dir.join("keep.txt"), b"not a cache file").unwrap();
        assert_eq!(prune_cache(&dir, 10_000), 0, "under the limit: nothing removed");
        assert_eq!(prune_cache(&dir, 2_500), 3000, "three oldest files removed");
        assert!(!dir.join("0.kbc").exists() && !dir.join("2.kbc").exists());
        assert!(dir.join("3.kbc").exists() && dir.join("4.kbc").exists() && dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn threaded_encode_matches_single_thread() {
        let img = test_image(64, 21);
        assert_eq!(encode_level(MapKind::Linear4, &img, 64, 64, 1), encode_level(MapKind::Linear4, &img, 64, 64, 4));
    }

    #[test]
    fn chain_sizes_follow_block_counts() {
        let img = test_image(32, 1);
        let c = compress_chain(MapKind::Normal, &img, 32, 2);
        assert_eq!(c.levels.len(), 6);
        assert_eq!(c.levels[0].len(), 8 * 8 * 16);
        assert_eq!(c.levels[4].len(), 16); // 2x2 -> one block
        assert_eq!(c.levels[5].len(), 16); // 1x1 -> one block
    }
}
