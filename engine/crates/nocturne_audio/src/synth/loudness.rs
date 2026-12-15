//! Level measurement and normalisation. The "loudness" here is a cheap K-weighted-style
//! measure: high-pass at ~80 Hz and a +4 dB high shelf at 2 kHz, then RMS over the *active* portion
//! of the sound (blocks within 30 dB of the loudest 100 ms block), so long quiet tails do not make
//! a short punchy sound look quiet.

use super::filter::{Biquad, BiquadCoef};

pub fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0f32, |m, &x| m.max(x.abs()))
}

pub fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|&x| x as f64 * x as f64).sum::<f64>() / buf.len() as f64).sqrt() as f32
}

pub fn to_db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

/// Weighted active-portion loudness in dBFS (RMS-like).
pub fn loudness_db(buf: &[f32], sr: f32) -> f32 {
    if buf.is_empty() {
        return -120.0;
    }
    let mut hp = Biquad::highpass(sr, 80.0, 0.7);
    let mut sh = Biquad::new(BiquadCoef::highshelf(sr, 2000.0, 4.0));
    let w: Vec<f32> = buf.iter().map(|&x| sh.tick(hp.tick(x))).collect();
    let block = ((sr * 0.1) as usize).max(16);
    let mut energies: Vec<f64> = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let end = (i + block).min(w.len());
        let e = w[i..end].iter().map(|&x| x as f64 * x as f64).sum::<f64>() / (end - i) as f64;
        energies.push(e);
        i += block / 2;
        if end == w.len() {
            break;
        }
    }
    let max_e = energies.iter().cloned().fold(0.0f64, f64::max);
    if max_e <= 1e-18 {
        return -120.0;
    }
    let gate = max_e * 1e-3; // -30 dB
    let (mut sum, mut n) = (0.0f64, 0usize);
    for &e in &energies {
        if e >= gate {
            sum += e;
            n += 1;
        }
    }
    (10.0 * (sum / n.max(1) as f64).log10()) as f32
}

/// Scale `buf` so its `loudness_db` equals `target_db`; if the result would exceed `ceiling` in
/// peak, soft-saturate the excess instead of just turning it down (keeps punch).
pub fn normalize_to(buf: &mut [f32], sr: f32, target_db: f32, ceiling: f32) {
    let l = loudness_db(buf, sr);
    if l <= -100.0 {
        return;
    }
    let g = 10f32.powf((target_db - l) / 20.0);
    for s in buf.iter_mut() {
        *s *= g;
    }
    limit_peaks(buf, ceiling);
}

/// Bound |x| < ceiling with a smooth knee that starts at 70% of the ceiling.
pub fn limit_peaks(buf: &mut [f32], ceiling: f32) {
    let knee = ceiling * 0.7;
    for s in buf.iter_mut() {
        let a = s.abs();
        if a > knee {
            let span = ceiling - knee;
            let over = (a - knee) / span;
            // x/(1+x) style knee: continuous slope, asymptote at the ceiling
            *s = s.signum() * (knee + span * (over / (1.0 + over)));
        }
    }
}
