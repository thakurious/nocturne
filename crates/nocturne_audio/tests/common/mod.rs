#![allow(dead_code)]
use nocturne_audio::*;

pub const SR: u32 = 48000;

pub fn sine_loop(freq: f32, secs: f32, amp: f32) -> SoundBuffer {
    // integer number of cycles so the loop is exact
    let cycles = (freq * secs).round();
    let n = (cycles / freq * SR as f32).round() as usize;
    let f = cycles * SR as f32 / n as f32;
    SoundBuffer::mono(SR, (0..n).map(|i| amp * (std::f32::consts::TAU * f * i as f32 / SR as f32).sin()).collect())
}

pub fn noise(secs: f32, amp: f32, seed: u64) -> SoundBuffer {
    let mut w = nocturne_audio::synth::noise::White::new(seed);
    SoundBuffer::mono(SR, (0..(secs * SR as f32) as usize).map(|_| amp * w.tick()).collect())
}

pub fn rms(x: &[f32]) -> f32 {
    nocturne_audio::synth::loudness::rms(x)
}

pub fn split(stereo: &[f32]) -> (Vec<f32>, Vec<f32>) {
    (stereo.chunks_exact(2).map(|f| f[0]).collect(), stereo.chunks_exact(2).map(|f| f[1]).collect())
}

/// CPU seconds consumed by the calling thread (utime+stime from /proc; 10 ms resolution). Unlike wall
/// time this is not inflated when other processes compete for the cores.
pub fn thread_cpu_seconds() -> f64 {
    let s = std::fs::read_to_string("/proc/thread-self/stat").unwrap_or_default();
    let after = s.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    let (u, k) = (f.get(11).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0), f.get(12).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0));
    (u + k) / 100.0
}
