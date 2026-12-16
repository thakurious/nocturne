//! Band-limited sample-rate conversion for loading external sound files into the engine rate.
//! Uses a Kaiser-windowed sinc kernel with its cutoff at 0.45 of the lower of the two rates.

use std::f64::consts::PI;

const HALF_TAPS_OUT: usize = 32;
const TABLE_OS: usize = 512;
const KAISER_BETA: f64 = 8.6;

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0f64;
    let mut term = 1.0f64;
    let half_x = 0.5 * x;
    for k in 1..64 {
        let f = half_x / k as f64;
        term *= f * f;
        sum += term;
        if term < 1e-14 * sum {
            break;
        }
    }
    sum
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        let px = PI * x;
        px.sin() / px
    }
}

/// Resample interleaved `input` from `from_hz` to `to_hz`. Same rate returns a copy unchanged.
pub fn resample(input: &[f32], channels: usize, from_hz: u32, to_hz: u32) -> Vec<f32> {
    if from_hz == to_hz {
        return input.to_vec();
    }
    if channels == 0 || from_hz == 0 || to_hz == 0 || input.is_empty() {
        return Vec::new();
    }
    let frames = input.len() / channels;
    if frames == 0 {
        return Vec::new();
    }
    let out_frames = (frames as f64 * to_hz as f64 / from_hz as f64).round() as usize;
    if out_frames == 0 {
        return Vec::new();
    }
    // Keep at least 32 taps per side in the lower-rate domain so downsampling does not alias.
    let half = ((HALF_TAPS_OUT as f64 * (from_hz as f64 / to_hz as f64).max(1.0)).ceil() as usize).max(16);
    let cutoff_hz = 0.45 * from_hz.min(to_hz) as f64;
    let c = cutoff_hz / from_hz as f64; // cycles per source sample
    let i0_beta = bessel_i0(KAISER_BETA);
    let table_len = half * TABLE_OS + 2;
    let mut table = vec![0.0f64; table_len];
    for i in 0..=half * TABLE_OS {
        let d = i as f64 / TABLE_OS as f64;
        let win = if d >= half as f64 {
            0.0
        } else {
            let u = d / half as f64;
            bessel_i0(KAISER_BETA * (1.0 - u * u).max(0.0).sqrt()) / i0_beta
        };
        table[i] = 2.0 * c * sinc(2.0 * c * d) * win;
    }
    let half_f = half as f64;
    let ratio = from_hz as f64 / to_hz as f64;
    let mut out = vec![0.0f32; out_frames * channels];
    let mut weights = vec![0.0f64; 2 * half];
    for oi in 0..out_frames {
        let pos = oi as f64 * ratio;
        let base = pos.floor() as isize;
        let k0 = base - half as isize + 1;
        let mut wsum = 0.0f64;
        for (j, w_slot) in weights.iter_mut().enumerate() {
            let k = k0 + j as isize;
            let d = (pos - k as f64).abs();
            let w = if d >= half_f {
                0.0
            } else {
                let x = d * TABLE_OS as f64;
                let ti = x as usize;
                let frac = x - ti as f64;
                table[ti] + (table[ti + 1] - table[ti]) * frac
            };
            *w_slot = w;
            wsum += w;
        }
        let inv = if wsum.abs() > 1e-12 { 1.0 / wsum } else { 0.0 };
        let start_frame = k0.max(0) as usize;
        let end_frame = (k0 + (2 * half) as isize - 1).min(frames as isize - 1);
        if start_frame as isize > end_frame {
            continue;
        }
        let end_frame = end_frame as usize;
        for ch in 0..channels {
            let mut acc = 0.0f64;
            for k in start_frame..=end_frame {
                let j = (k as isize - k0) as usize;
                acc += weights[j] * input[k * channels + ch] as f64;
            }
            out[oi * channels + ch] = (acc * inv) as f32;
        }
    }
    out
}
