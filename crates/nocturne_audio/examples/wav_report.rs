//! W4-W5: print one JSON line of measurements per WAV file.
//! Usage: cargo run --release -p nocturne_audio --example wav_report -- <file.wav>...

use nocturne_audio::analysis::{band_energy_fraction, mono_of, spectral_centroid};
use nocturne_audio::synth::bank::loop_seam_ok;
use nocturne_audio::synth::loudness;
use nocturne_audio::wav::read_wav;

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn finite(x: f32) -> f64 {
    if x.is_finite() {
        x as f64
    } else {
        0.0
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: wav_report <file.wav>...");
        std::process::exit(2);
    }
    let mut failed = false;
    for path in args {
        match read_wav(&path) {
            Ok(w) => {
                let ch = w.channels as usize;
                let sr = w.sample_rate as f32;
                let mono = mono_of(&w.samples, ch);
                let seconds = if w.sample_rate > 0 { mono.len() as f64 / w.sample_rate as f64 } else { 0.0 };
                let peak = w.samples.iter().filter(|x| x.is_finite()).fold(0.0f32, |m, &x| m.max(x.abs()));
                let rms = loudness::rms(&w.samples);
                let rms_db = if rms <= 1e-12 { -120.0 } else { 20.0 * rms.log10() };
                let centroid = spectral_centroid(&mono, sr);
                let below = band_energy_fraction(&mono, sr, 0.0, 200.0);
                let mid = band_energy_fraction(&mono, sr, 200.0, 2000.0);
                let above = band_energy_fraction(&mono, sr, 2000.0, 1.0e9);
                let clipped = w.samples.iter().filter(|x| x.abs() >= 0.9999).count();
                let loops = loop_seam_ok(&mono, w.sample_rate);
                println!(
                    "{{\"file\":\"{}\",\"sample_rate\":{},\"channels\":{},\"seconds\":{:.4},\"peak\":{:.6},\"rms_db\":{:.2},\"spectral_centroid_hz\":{:.1},\"energy_below_200\":{:.4},\"energy_200_to_2000\":{:.4},\"energy_above_2000\":{:.4},\"clipped\":{},\"loop_joins\":{}}}",
                    json_escape(&path),
                    w.sample_rate,
                    w.channels,
                    seconds,
                    finite(peak),
                    finite(rms_db),
                    finite(centroid),
                    finite(below),
                    finite(mid),
                    finite(above),
                    clipped,
                    if loops { "true" } else { "false" }
                );
            }
            Err(e) => {
                failed = true;
                println!("{{\"file\":\"{}\",\"error\":\"{}\"}}", json_escape(&path), json_escape(&e.to_string()));
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
