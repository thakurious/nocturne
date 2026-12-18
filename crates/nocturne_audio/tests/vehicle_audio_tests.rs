//! Deterministic tests for the sample/neural multi-band vehicle audio engine.

use glam::Vec3;
use nocturne_audio::analysis;
use nocturne_audio::{
    compute_doppler_pitch, write_wav_f32, AudioClip, VehicleAudioBank, VehicleAudioFrame,
    VehicleAudioPlayer,
};

const SR: u32 = 48_000;

fn render_with_warmup(
    bank: &VehicleAudioBank,
    frame: &VehicleAudioFrame,
    seed: u64,
    warmup_frames: usize,
    frames: usize,
) -> Vec<f32> {
    let mut player = VehicleAudioPlayer::new(bank.clone(), SR, seed);
    let mut scratch = vec![0.0f32; 512 * 2];
    let mut warm = warmup_frames;
    while warm > 0 {
        let n = warm.min(512);
        player.render_block(frame, &mut scratch[..n * 2]);
        warm -= n;
    }
    let mut out = vec![0.0f32; frames * 2];
    let mut done = 0usize;
    while done < frames {
        let n = (frames - done).min(512);
        player.render_block(frame, &mut out[done * 2..(done + n) * 2]);
        done += n;
    }
    out
}

fn render(bank: &VehicleAudioBank, frame: &VehicleAudioFrame, seed: u64, frames: usize) -> Vec<f32> {
    render_with_warmup(bank, frame, seed, 0, frames)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / samples.len() as f64).sqrt() as f32
}

fn high_band_energy(mono: &[f32], lo_hz: f32) -> f64 {
    let n = 4096usize;
    let spec = analysis::average_spectrum(mono, n);
    let mut energy = 0.0f64;
    for (k, &m) in spec.iter().enumerate().skip(1) {
        let f = k as f32 * SR as f32 / n as f32;
        if f >= lo_hz {
            energy += (m as f64) * (m as f64);
        }
    }
    energy
}

#[test]
fn audio_clip_wav_roundtrip_and_safe_sampling() {
    let frames = 512usize;
    let mut samples = vec![0.0f32; frames * 2];
    for i in 0..frames {
        let t = i as f32 / SR as f32;
        samples[i * 2] = (2.0 * std::f32::consts::PI * 220.0 * t).sin() * 0.5;
        samples[i * 2 + 1] = (2.0 * std::f32::consts::PI * 330.0 * t).sin() * 0.35;
    }
    let path = std::env::temp_dir().join(format!("nocturne_vehicle_audio_roundtrip_{}.wav", std::process::id()));
    write_wav_f32(&path, SR, 2, &samples).expect("write wav");
    let clip = AudioClip::from_wav_file(&path).expect("read clip");
    let _ = std::fs::remove_file(&path);
    assert_eq!(clip.sample_rate, SR);
    assert_eq!(clip.channels, 2);
    assert_eq!(clip.frame_count(), frames);
    assert!((clip.duration_s() - frames as f32 / SR as f32).abs() < 1e-4);
    for (a, b) in clip.samples.iter().zip(samples.iter()) {
        assert!((a - b).abs() < 1e-6);
    }

    // Invalid bytes fail safely.
    assert!(AudioClip::from_wav_bytes(b"not a wav").is_err());
    assert!(AudioClip::from_wav_file("/definitely/missing/file.wav").is_err());

    // Fractional loop sampling wraps seamlessly and stays stereo.
    let (l0, r0) = clip.sample_loop(0.0);
    let (l1, r1) = clip.sample_loop(0.0);
    assert_eq!((l0, r0), (l1, r1));
    assert!(l0.abs() <= 0.6 && r0.abs() <= 0.6);
    let (lw, rw) = clip.sample_loop(-0.25);
    let (le, re) = clip.sample_loop(frames as f32 - 0.25);
    assert!((lw - le).abs() < 1e-4 && (rw - re).abs() < 1e-4, "loop wrap discontinuity");
    assert_eq!(clip.sample_loop(f32::NAN), (0.0, 0.0));
    assert_eq!(clip.sample_loop(f32::INFINITY), (0.0, 0.0));

    // One-shots are silent outside the clip and finite inside.
    assert_eq!(clip.sample_oneshot(-0.5), (0.0, 0.0));
    assert_eq!(clip.sample_oneshot(frames as f32 + 0.25), (0.0, 0.0));
    assert_eq!(clip.sample_oneshot(f32::NAN), (0.0, 0.0));
    let (s0, _) = clip.sample_oneshot(0.0);
    assert!((s0 - samples[0]).abs() < 1e-5);
    let mid = clip.sample_oneshot(frames as f32 * 0.5);
    assert!(mid.0.is_finite() && mid.1.is_finite());

    // Mono clip duplicates to both stereo channels.
    let mono = AudioClip::from_samples(vec![0.25, -0.25, 0.5, -0.5], 8_000);
    assert_eq!(mono.channels, 1);
    assert_eq!(mono.frame_count(), 4);
    let (ml, mr) = mono.sample_oneshot(1.0);
    assert!((ml - (-0.25)).abs() < 1e-4 && (ml - mr).abs() < 1e-6);
}

#[test]
fn rpm_crossfade_spectral_shift_doppler_and_no_clipping() {
    let bank = VehicleAudioBank::synthetic_fallback(42);
    let low_frame = VehicleAudioFrame {
        rpm_norm: 0.05,
        throttle_load: 0.15,
        speed_mps: 8.0,
        wetness: 0.2,
        ..Default::default()
    };
    let high_frame = VehicleAudioFrame {
        rpm_norm: 0.95,
        throttle_load: 1.0,
        speed_mps: 8.0,
        wetness: 0.2,
        ..Default::default()
    };
    let frames = 48_000usize;
    let low = render(&bank, &low_frame, 7, frames);
    let high = render(&bank, &high_frame, 7, frames);
    let low_mono = analysis::mono_of(&low, 2);
    let high_mono = analysis::mono_of(&high, 2);
    assert!(rms(&low_mono) > 0.01, "low engine render near silent");
    assert!(rms(&high_mono) > 0.01, "high engine render near silent");
    let low_centroid = analysis::spectral_centroid(&low_mono, SR as f32);
    let high_centroid = analysis::spectral_centroid(&high_mono, SR as f32);
    eprintln!("[vehicle_audio] low rpm centroid {low_centroid:.1} Hz -> high {high_centroid:.1} Hz");
    assert!(
        high_centroid > low_centroid * 1.25,
        "RPM pitch/crossfade did not brighten spectrum: {low_centroid} -> {high_centroid} Hz"
    );
    let low_high_frac = analysis::band_energy_fraction(&low_mono, SR as f32, 1_200.0, 20_000.0);
    let high_high_frac = analysis::band_energy_fraction(&high_mono, SR as f32, 1_200.0, 20_000.0);
    assert!(
        high_high_frac > low_high_frac,
        "high-freq fraction did not rise with RPM: {low_high_frac} -> {high_high_frac}"
    );

    // Doppler shifts the rendered engine pitch upward/downward.
    let fast_frame = VehicleAudioFrame { doppler_pitch: 1.5, ..high_frame };
    let slow_frame = VehicleAudioFrame { doppler_pitch: 0.65, ..high_frame };
    let fast = render(&bank, &fast_frame, 7, frames);
    let slow = render(&bank, &slow_frame, 7, frames);
    let fast_c = analysis::spectral_centroid(&analysis::mono_of(&fast, 2), SR as f32);
    let slow_c = analysis::spectral_centroid(&analysis::mono_of(&slow, 2), SR as f32);
    eprintln!("[vehicle_audio] doppler 0.65 centroid {slow_c:.1} -> 1.5 {fast_c:.1} Hz");
    assert!(fast_c > slow_c * 1.1, "Doppler pitch did not shift spectrum: {slow_c} -> {fast_c}");

    for buf in [&low, &high, &fast, &slow] {
        for &s in buf {
            assert!(s.is_finite(), "non-finite output sample");
            assert!(s.abs() <= 0.95, "soft clip exceeded: {s}");
        }
    }
}

#[test]
fn cabin_attenuates_high_frequencies_with_warmth_and_rain() {
    let bank = VehicleAudioBank::synthetic_fallback(123);
    let ext_frame = VehicleAudioFrame {
        rpm_norm: 0.72,
        throttle_load: 0.8,
        speed_mps: 28.0,
        skid_intensity: 0.55,
        wetness: 0.65,
        in_cabin: false,
        ..Default::default()
    };
    let cab_frame = VehicleAudioFrame { in_cabin: true, ..ext_frame };
    let warmup = 9_600usize; // 0.2 s to settle cabin blend/filter states
    let frames = 38_400usize; // 0.8 s analysis window
    let ext = render_with_warmup(&bank, &ext_frame, 55, warmup, frames);
    let cab = render_with_warmup(&bank, &cab_frame, 55, warmup, frames);
    let ext_mono = analysis::mono_of(&ext, 2);
    let cab_mono = analysis::mono_of(&cab, 2);
    let ext_hi = high_band_energy(&ext_mono, 2_200.0);
    let cab_hi = high_band_energy(&cab_mono, 2_200.0);
    let attenuation_db = 10.0 * ((ext_hi + 1e-18) / (cab_hi + 1e-18)).log10() as f32;
    eprintln!(
        "[vehicle_audio] cabin high-band (>2.2 kHz) attenuation {:.2} dB (ext rms {:.4}, cab rms {:.4})",
        attenuation_db,
        rms(&ext_mono),
        rms(&cab_mono)
    );
    assert!(
        attenuation_db > 8.0,
        "cabin low-pass did not attenuate highs enough: {:.2} dB",
        attenuation_db
    );
    assert!(rms(&cab_mono) > 0.005, "cabin output collapsed to silence");
    // Cabin output remains finite and bounded.
    for &s in &cab {
        assert!(s.is_finite() && s.abs() <= 0.95);
    }
}

#[test]
fn foley_one_shots_and_thump_trigger_audibly() {
    let bank = VehicleAudioBank::synthetic_fallback(9);
    let base_frame = VehicleAudioFrame {
        rpm_norm: 0.25,
        throttle_load: 0.25,
        speed_mps: 10.0,
        wetness: 0.1,
        ..Default::default()
    };
    let frames = 24_000usize;
    let baseline = render(&bank, &base_frame, 3, frames);
    let mut rendered = Vec::new();
    for (name, flag_setter) in [
        ("door_open", 0u8),
        ("door_close", 1u8),
        ("air_brake", 2u8),
        ("suspension", 3u8),
    ] {
        let mut player = VehicleAudioPlayer::new(bank.clone(), SR, 3);
        let mut out = vec![0.0f32; frames * 2];
        let mut done = 0usize;
        while done < frames {
            let n = (frames - done).min(512);
            let mut frame = base_frame;
            if done == 0 {
                match flag_setter {
                    0 => frame.trigger_door_open = true,
                    1 => frame.trigger_door_close = true,
                    2 => frame.trigger_air_brake = true,
                    _ => frame.suspension_impact = 7.5,
                }
            }
            player.render_block(&frame, &mut out[done * 2..(done + n) * 2]);
            done += n;
        }
        let mut diff_energy = 0.0f64;
        for (a, b) in out.iter().zip(baseline.iter()) {
            assert!(a.is_finite());
            let d = (*a - *b) as f64;
            diff_energy += d * d;
        }
        let diff_rms = (diff_energy / out.len() as f64).sqrt() as f32;
        eprintln!("[vehicle_audio] {name} transient diff rms {diff_rms:.4}");
        assert!(diff_rms > 0.002, "{name} trigger produced no audible change ({diff_rms})");
        rendered.push(out);
    }
    assert_eq!(rendered.len(), 4);
}

#[test]
fn doppler_math_clamps_and_nan_safe() {
    // Source approaching the listener raises pitch; receding lowers it.
    let l = Vec3::ZERO;
    let s = Vec3::new(0.0, 0.0, -100.0);
    let approach = compute_doppler_pitch(l, Vec3::ZERO, s, Vec3::new(0.0, 0.0, 25.0), 343.0);
    let recede = compute_doppler_pitch(l, Vec3::ZERO, s, Vec3::new(0.0, 0.0, -25.0), 343.0);
    assert!(approach > 1.05, "approach pitch {approach}");
    assert!(recede < 0.95, "recede pitch {recede}");
    // Listener moving toward source also raises pitch.
    let listener_advance = compute_doppler_pitch(l, Vec3::new(0.0, 0.0, -20.0), s, Vec3::ZERO, 343.0);
    assert!(listener_advance > 1.04, "listener advance pitch {listener_advance}");
    // Extreme velocities stay in the documented clamp range.
    let extreme = compute_doppler_pitch(l, Vec3::ZERO, s, Vec3::new(0.0, 0.0, 100_000.0), 343.0);
    assert!(extreme <= 1.65 + 1e-5 && extreme >= 0.55 - 1e-5);
    let extreme2 = compute_doppler_pitch(l, Vec3::new(0.0, 0.0, -100_000.0), s, Vec3::ZERO, 343.0);
    assert!(extreme2 >= 0.55 - 1e-5 && extreme2 <= 1.65 + 1e-5);
    // Degenerate / NaN inputs are safe.
    assert_eq!(compute_doppler_pitch(l, Vec3::ZERO, l, Vec3::ZERO, 343.0), 1.0);
    assert_eq!(
        compute_doppler_pitch(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::ZERO, s, Vec3::ZERO, 343.0),
        1.0
    );
    assert_eq!(
        compute_doppler_pitch(l, Vec3::new(f32::INFINITY, 0.0, 0.0), s, Vec3::ZERO, f32::NAN),
        1.0
    );
}

#[test]
fn player_is_deterministic_nan_safe_and_bounded() {
    let bank = VehicleAudioBank::synthetic_fallback(777);
    let frame_a = VehicleAudioFrame {
        rpm_norm: 0.45,
        throttle_load: 0.6,
        gear: 3,
        speed_mps: 18.0,
        skid_intensity: 0.15,
        wetness: 0.5,
        suspension_impact: 1.2,
        in_cabin: false,
        doppler_pitch: 1.05,
        trigger_door_open: true,
        trigger_door_close: false,
        trigger_air_brake: false,
    };
    let frame_b = VehicleAudioFrame {
        rpm_norm: 0.75,
        throttle_load: 0.9,
        gear: 4,
        speed_mps: 30.0,
        skid_intensity: 0.4,
        wetness: 0.8,
        suspension_impact: 0.0,
        in_cabin: true,
        doppler_pitch: 0.92,
        trigger_door_open: false,
        trigger_door_close: true,
        trigger_air_brake: true,
    };
    let run = |seed: u64| -> Vec<f32> {
        let mut player = VehicleAudioPlayer::new(bank.clone(), SR, seed);
        let mut out = Vec::with_capacity(120 * 256 * 2);
        for block in 0..120 {
            let frame = if block < 60 { &frame_a } else { &frame_b };
            let mut chunk = vec![0.0f32; 256 * 2];
            player.render_block(frame, &mut chunk);
            out.extend_from_slice(&chunk);
        }
        out
    };
    let a = run(1234);
    let b = run(1234);
    assert_eq!(a.len(), b.len());
    for i in 0..a.len() {
        assert_eq!(a[i].to_bits(), b[i].to_bits(), "non-deterministic sample at {i}");
        assert!(a[i].is_finite());
        assert!(a[i].abs() <= 0.95);
    }
    assert!(rms(&a) > 0.01);

    // Hostile frame values and odd buffer lengths must never yield NaN/Inf or clipping.
    let mut player = VehicleAudioPlayer::new(bank, SR, 99);
    let bad_frames = [
        VehicleAudioFrame {
            rpm_norm: f32::NAN,
            throttle_load: f32::INFINITY,
            gear: -1,
            speed_mps: f32::NAN,
            skid_intensity: -50.0,
            wetness: f32::NAN,
            suspension_impact: f32::INFINITY,
            in_cabin: true,
            doppler_pitch: f32::NAN,
            trigger_door_open: true,
            trigger_door_close: true,
            trigger_air_brake: true,
        },
        VehicleAudioFrame {
            rpm_norm: 999.0,
            throttle_load: 999.0,
            gear: 6,
            speed_mps: 9999.0,
            skid_intensity: 999.0,
            wetness: 999.0,
            suspension_impact: -999.0,
            in_cabin: false,
            doppler_pitch: 999.0,
            trigger_door_open: false,
            trigger_door_close: false,
            trigger_air_brake: false,
        },
    ];
    for frame in &bad_frames {
        let mut odd = vec![1.0f32; 1025];
        player.render_block(frame, &mut odd);
        for &s in &odd {
            assert!(s.is_finite(), "non-finite on odd buffer");
            assert!(s.abs() <= 0.95, "unbounded odd buffer sample {s}");
        }
        let mut empty: [f32; 0] = [];
        player.render_block(frame, &mut empty);
        let mut one = [f32::NAN; 1];
        player.render_block(frame, &mut one);
        assert_eq!(one[0], 0.0);
    }
}
