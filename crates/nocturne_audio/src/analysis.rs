//! Offline analysis helpers: radix-2 FFT, spectrum, spectral centroid, spectrogram image data and a
//! stats report (peak / RMS / crest / centroid / clipped count). Used by tests and the dump example.

use std::f32::consts::PI;

/// In-place iterative radix-2 complex FFT. `re.len()` must be a power of two.
pub fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos() as f32, ang.sin() as f32);
        let mut i = 0;
        while i < n {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// Magnitude spectrum (n/2 bins) of a Hann-windowed frame of length `n` (zero-padded if short).
pub fn magnitude_spectrum(frame: &[f32], n: usize) -> Vec<f32> {
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    for i in 0..n.min(frame.len()) {
        let w = 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos();
        re[i] = frame[i] * w;
    }
    fft(&mut re, &mut im);
    (0..n / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt() / n as f32 * 4.0).collect()
}

/// Average magnitude spectrum over the whole signal (Welch-style, 50% overlap, 4096 FFT).
pub fn average_spectrum(buf: &[f32], n: usize) -> Vec<f32> {
    let mut acc = vec![0.0f32; n / 2];
    let mut count = 0;
    let mut i = 0;
    while i + n <= buf.len().max(n) {
        let end = (i + n).min(buf.len());
        let m = magnitude_spectrum(&buf[i.min(buf.len())..end], n);
        for (a, b) in acc.iter_mut().zip(m.iter()) {
            *a += b * b;
        }
        count += 1;
        i += n / 2;
        if end == buf.len() {
            break;
        }
    }
    acc.iter().map(|a| (a / count.max(1) as f32).sqrt()).collect()
}

/// Power-weighted spectral centroid in Hz of a mono signal.
pub fn spectral_centroid(buf: &[f32], sr: f32) -> f32 {
    let n = 4096;
    let s = average_spectrum(buf, n);
    let (mut num, mut den) = (0.0f64, 0.0f64);
    for (k, &m) in s.iter().enumerate().skip(1) {
        let p = (m * m) as f64;
        num += p * k as f64 * sr as f64 / n as f64;
        den += p;
    }
    if den > 0.0 {
        (num / den) as f32
    } else {
        0.0
    }
}

/// Energy (linear power) within [lo, hi) Hz, as a fraction of total, of a mono signal.
pub fn band_energy_fraction(buf: &[f32], sr: f32, lo: f32, hi: f32) -> f32 {
    let n = 4096;
    let s = average_spectrum(buf, n);
    let (mut band, mut tot) = (0.0f64, 0.0f64);
    for (k, &m) in s.iter().enumerate().skip(1) {
        let f = k as f32 * sr / n as f32;
        let p = (m * m) as f64;
        tot += p;
        if f >= lo && f < hi {
            band += p;
        }
    }
    if tot > 0.0 {
        (band / tot) as f32
    } else {
        0.0
    }
}

/// Dominant frequency (peak bin of the average spectrum, parabolic interpolation).
pub fn dominant_freq(buf: &[f32], sr: f32) -> f32 {
    let n = 16384;
    let s = average_spectrum(buf, n);
    let (mut bi, mut bm) = (1, 0.0);
    for (k, &m) in s.iter().enumerate().skip(2) {
        if m > bm {
            bm = m;
            bi = k;
        }
    }
    let (a, b, c) = (s[bi - 1].max(1e-12).ln(), s[bi].max(1e-12).ln(), s[(bi + 1).min(s.len() - 1)].max(1e-12).ln());
    let denom = a - 2.0 * b + c;
    let off = if denom.abs() > 1e-9 { 0.5 * (a - c) / denom } else { 0.0 };
    (bi as f32 + off) * sr / n as f32
}

/// Mono mixdown of interleaved audio.
pub fn mono_of(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    samples.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32).collect()
}

#[derive(Clone, Debug)]
pub struct Report {
    pub duration_s: f32,
    pub peak: f32,
    pub rms: f32,
    pub crest_db: f32,
    pub centroid_hz: f32,
    pub clipped: usize,
    pub nan_count: usize,
    pub loudness_db: f32,
}

pub fn report(samples: &[f32], channels: usize, sr: f32) -> Report {
    let mono = mono_of(samples, channels);
    let peak = samples.iter().filter(|x| x.is_finite()).fold(0.0f32, |m, &x| m.max(x.abs()));
    let rms = super::synth::loudness::rms(samples);
    Report {
        duration_s: mono.len() as f32 / sr,
        peak,
        rms,
        crest_db: 20.0 * (peak.max(1e-9) / rms.max(1e-9)).log10(),
        centroid_hz: spectral_centroid(&mono, sr),
        clipped: samples.iter().filter(|x| x.abs() >= 0.9999).count(),
        nan_count: samples.iter().filter(|x| !x.is_finite()).count(),
        loudness_db: super::synth::loudness::loudness_db(&mono, sr),
    }
}

/// Spectrogram as an RGB image (width = time columns, height = `height` frequency rows, low
/// frequencies at the bottom, log-frequency axis 30 Hz .. Nyquist, 80 dB range, inferno-like colours).
pub fn spectrogram_rgb(mono: &[f32], sr: f32, width: usize, height: usize) -> Vec<u8> {
    let n = 2048;
    let hop = (mono.len().saturating_sub(n) as f32 / width.max(1) as f32).max(1.0);
    let mut cols: Vec<Vec<f32>> = Vec::with_capacity(width);
    let mut gmax = -200.0f32;
    for x in 0..width {
        let start = (x as f32 * hop) as usize;
        let end = (start + n).min(mono.len());
        let frame = if start < mono.len() { &mono[start..end] } else { &[][..] };
        let m = magnitude_spectrum(frame, n);
        let mut col = vec![-200.0f32; height];
        let (fmin, fmax) = (30.0f32, sr * 0.5);
        for (y, c) in col.iter_mut().enumerate() {
            let t0 = y as f32 / height as f32;
            let t1 = (y + 1) as f32 / height as f32;
            let f0 = fmin * (fmax / fmin).powf(t0);
            let f1 = fmin * (fmax / fmin).powf(t1);
            let k0 = (f0 / (sr / n as f32)) as usize;
            let k1 = ((f1 / (sr / n as f32)).ceil() as usize).max(k0 + 1).min(m.len());
            let mut mx = 0.0f32;
            for &v in &m[k0.min(m.len() - 1)..k1] {
                mx = mx.max(v);
            }
            *c = 20.0 * mx.max(1e-10).log10();
            gmax = gmax.max(*c);
        }
        cols.push(col);
    }
    let top = gmax.max(-60.0);
    let mut img = vec![0u8; width * height * 3];
    for x in 0..width {
        for y in 0..height {
            let v = ((cols[x][y] - (top - 80.0)) / 80.0).clamp(0.0, 1.0);
            let (r, g, b) = inferno(v);
            let row = height - 1 - y;
            let o = (row * width + x) * 3;
            img[o] = r;
            img[o + 1] = g;
            img[o + 2] = b;
        }
    }
    img
}

fn inferno(t: f32) -> (u8, u8, u8) {
    // compact piecewise approximation of the inferno colour map
    let stops: [(f32, [f32; 3]); 6] = [
        (0.0, [0.0, 0.0, 0.02]),
        (0.2, [0.25, 0.04, 0.42]),
        (0.45, [0.67, 0.14, 0.38]),
        (0.7, [0.95, 0.42, 0.12]),
        (0.9, [0.98, 0.78, 0.15]),
        (1.0, [0.99, 1.0, 0.75]),
    ];
    for w in stops.windows(2) {
        if t <= w[1].0 {
            let u = (t - w[0].0) / (w[1].0 - w[0].0);
            let c: Vec<u8> = (0..3).map(|i| ((w[0].1[i] + (w[1].1[i] - w[0].1[i]) * u) * 255.0) as u8).collect();
            return (c[0], c[1], c[2]);
        }
    }
    (255, 255, 190)
}
