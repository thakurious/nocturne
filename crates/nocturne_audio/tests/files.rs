//! W4-W5: WAV format coverage, malformed input, band-limited resampling and file overrides.

use nocturne_audio::analysis::dominant_freq;
use nocturne_audio::resample::resample;
use nocturne_audio::synth::bank::{kind_file_stem, loop_seam_ok};
use nocturne_audio::synth::loudness;
use nocturne_audio::wav::parse_wav;
use nocturne_audio::*;
use nocturne_core::SurfaceKind;
use std::f32::consts::TAU;
use std::path::Path;

fn test_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("nocturne_audio_tests")
}

fn build_header(tag: u16, channels: u16, sr: u32, bits: u16, data_len: u32) -> Vec<u8> {
    let bytes_per = if tag == 3 { 4u16 } else { (bits / 8).max(1) };
    let block_align = channels * bytes_per;
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36u32 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&tag.to_le_bytes());
    v.extend_from_slice(&channels.to_le_bytes());
    v.extend_from_slice(&sr.to_le_bytes());
    v.extend_from_slice(&(sr * block_align as u32).to_le_bytes());
    v.extend_from_slice(&block_align.to_le_bytes());
    v.extend_from_slice(&bits.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    v
}

fn build_wav(tag: u16, channels: u16, sr: u32, bits: u16, data: &[u8]) -> Vec<u8> {
    let mut v = build_header(tag, channels, sr, bits, data.len() as u32);
    v.extend_from_slice(data);
    v
}

fn encode_pcm(samples: &[f32], bits: u16) -> Vec<u8> {
    let mut out = Vec::new();
    match bits {
        8 => {
            for &s in samples {
                let q = (s * 128.0).round() as i32 + 128;
                out.push(q.clamp(0, 255) as u8);
            }
        }
        16 => {
            for &s in samples {
                let q = (s * 32768.0).round() as i64;
                out.extend_from_slice(&(q.clamp(-32768, 32767) as i16).to_le_bytes());
            }
        }
        24 => {
            for &s in samples {
                let q = (s as f64 * 8_388_608.0).round() as i64;
                let q = q.clamp(-8_388_608, 8_388_607) as i32;
                out.extend_from_slice(&q.to_le_bytes()[..3]);
            }
        }
        32 => {
            for &s in samples {
                let q = (s as f64 * 2_147_483_648.0).round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
                out.extend_from_slice(&q.to_le_bytes());
            }
        }
        _ => unreachable!(),
    }
    out
}

fn base_samples() -> Vec<f32> {
    vec![-0.75, -0.25, 0.0, 0.25, 0.5, 0.75, -0.5, 0.125]
}

#[test]
fn wav_round_trip_all_five_formats() {
    // PCM 8 mono at the low rate end, 16 stereo, 24 stereo, 32 mono, float32 stereo at 192 kHz.
    let s = base_samples();
    let cases: Vec<(u16, u16, u32, u16)> = vec![
        (1, 1, 8000, 8),
        (1, 2, 44100, 16),
        (1, 2, 48000, 24),
        (1, 1, 96000, 32),
        (3, 2, 192000, 32),
    ];
    for (tag, ch, sr, bits) in cases {
        let interleaved: Vec<f32> = if ch == 2 {
            let mut v = Vec::new();
            for &x in s.iter() {
                v.push(x);
                v.push(-x * 0.5);
            }
            v
        } else {
            s.clone()
        };
        let data = if tag == 3 {
            let mut d = Vec::new();
            for &x in &interleaved {
                d.extend_from_slice(&x.to_le_bytes());
            }
            d
        } else {
            encode_pcm(&interleaved, bits)
        };
        let bytes = build_wav(tag, ch, sr, bits, &data);
        let w = parse_wav(&bytes).unwrap_or_else(|e| panic!("tag {tag} ch {ch} sr {sr} bits {bits}: {e}"));
        assert_eq!(w.sample_rate, sr);
        assert_eq!(w.channels, ch);
        assert_eq!(w.samples.len(), interleaved.len());
        let step = match (tag, bits) {
            (1, 8) => 1.0 / 128.0,
            (1, 16) => 1.0 / 32768.0,
            (1, 24) => 1.0 / 8_388_608.0,
            (1, 32) => 1.0 / 2_147_483_648.0,
            (3, 32) => 0.0,
            _ => unreachable!(),
        };
        for (i, (&got, &want)) in w.samples.iter().zip(&interleaved).enumerate() {
            assert!((got - want).abs() <= step + 1e-7, "tag {tag} bits {bits} sample {i}: got {got} want {want}");
        }
    }
}

#[test]
fn wav_skips_unknown_chunks_and_uses_write_wav() {
    // Unknown chunk before fmt and between fmt and data.
    let s = base_samples();
    let encoded = encode_pcm(&s, 16);
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    let total = 4 + 8 + 8 + (8 + 16) + 8 + encoded.len();
    v.extend_from_slice(&(total as u32).to_le_bytes());
    v.extend_from_slice(b"WAVE");
    v.extend_from_slice(b"JUNK");
    v.extend_from_slice(&5u32.to_le_bytes());
    v.extend_from_slice(&[1, 2, 3, 4, 5, 0]); // odd length plus pad byte
    let hdr = build_header(1, 1, 48000, 16, encoded.len() as u32);
    v.extend_from_slice(&hdr[12..]);
    v.extend_from_slice(&encoded);
    // LIST chunk after data
    v.extend_from_slice(b"LIST");
    v.extend_from_slice(&4u32.to_le_bytes());
    v.extend_from_slice(b"INFO");
    let w = parse_wav(&v).unwrap();
    assert_eq!(w.sample_rate, 48000);
    assert_eq!(w.channels, 1);
    assert_eq!(w.samples.len(), s.len());
    for (a, b) in w.samples.iter().zip(&s) {
        assert!((a - b).abs() <= 1.0 / 32768.0 + 1e-7);
    }
    // write_wav still works through the reader.
    let dir = test_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("wav_roundtrip_{}.wav", std::process::id()));
    write_wav(&path, 48000, 1, &s).unwrap();
    let w = read_wav(&path).unwrap();
    assert_eq!(w.samples.len(), s.len());
}

#[test]
fn wav_rejects_six_malformed_inputs() {
    let valid = build_wav(1, 1, 48000, 16, &encode_pcm(&base_samples(), 16));
    // 1. empty
    assert!(parse_wav(&[]).is_err());
    // 2. wrong magic
    let mut wrong = valid.clone();
    wrong[0..4].copy_from_slice(b"XXXX");
    assert!(parse_wav(&wrong).is_err());
    // 3. truncated header
    assert!(parse_wav(&valid[..20]).is_err());
    // 4. truncated data
    let mut trunc = valid.clone();
    trunc.truncate(valid.len() - 3);
    assert!(parse_wav(&trunc).is_err());
    // 5. zero channels
    let mut zero_ch = valid.clone();
    zero_ch[22] = 0;
    zero_ch[23] = 0;
    assert!(parse_wav(&zero_ch).is_err());
    // 6. data chunk longer than the file
    let mut long_data = valid.clone();
    let claimed = (valid.len() - 44 + 100) as u32;
    long_data[40..44].copy_from_slice(&claimed.to_le_bytes());
    assert!(parse_wav(&long_data).is_err());
}

fn sine(freq: f32, sr: u32, secs: f32, amp: f32) -> Vec<f32> {
    let n = (sr as f32 * secs).round() as usize;
    (0..n).map(|i| amp * (TAU * freq * i as f32 / sr as f32).sin()).collect()
}

fn db_rms(x: &[f32]) -> f32 {
    20.0 * loudness::rms(x).max(1e-12).log10()
}

#[test]
fn resample_preserves_a_midband_sine() {
    let sr_in = 44100u32;
    let sr_out = 48000u32;
    let x = sine(1000.0, sr_in, 1.0, 0.5);
    let y = resample(&x, 1, sr_in, sr_out);
    let expect = (x.len() as f64 * sr_out as f64 / sr_in as f64).round() as isize;
    assert!(((y.len() as isize) - expect).abs() <= 1, "len {} expect {}", y.len(), expect);
    let peak = dominant_freq(&y, sr_out as f32);
    assert!((peak - 1000.0).abs() <= 2.0, "dominant {peak} Hz");
    let diff = db_rms(&y) - db_rms(&x);
    assert!(diff.abs() <= 0.1, "rms changed {diff:.3} dB");
    // Same-rate call returns input unchanged.
    assert_eq!(resample(&x, 1, sr_in, sr_in), x);
}

#[test]
fn resample_rejects_aliasing_on_downsample() {
    let sr_in = 48000u32;
    let sr_out = 22050u32;
    let x = sine(20000.0, sr_in, 0.5, 0.5);
    let y = resample(&x, 1, sr_in, sr_out);
    let expect = (x.len() as f64 * sr_out as f64 / sr_in as f64).round() as isize;
    assert!(((y.len() as isize) - expect).abs() <= 1, "len {} expect {}", y.len(), expect);
    let atten = db_rms(&y) - db_rms(&x);
    assert!(atten <= -50.0, "20 kHz attenuation only {atten:.2} dB");
}

#[test]
fn resample_handles_stereo_channel_independence() {
    let sr = 48000u32;
    let n = 4800usize;
    let mut x = Vec::with_capacity(n * 2);
    for i in 0..n {
        let s = (TAU * 880.0 * i as f32 / sr as f32).sin() * 0.4;
        x.push(s);
        x.push(0.0);
    }
    let y = resample(&x, 2, sr, 24000);
    assert!(y.len() % 2 == 0);
    let left: Vec<f32> = y.chunks_exact(2).map(|f| f[0]).collect();
    let right: Vec<f32> = y.chunks_exact(2).map(|f| f[1]).collect();
    assert!(left.iter().any(|v| v.abs() > 0.1));
    assert!(right.iter().all(|v| v.abs() < 1e-6));
}

#[test]
fn kind_file_stem_maps_every_kind() {
    use SoundKind::*;
    let expected_surface = |prefix: &str, s: SurfaceKind| match s {
        SurfaceKind::Sand => format!("{prefix}_sand"),
        SurfaceKind::Rock => format!("{prefix}_rock"),
        SurfaceKind::Concrete => format!("{prefix}_concrete"),
        SurfaceKind::Metal => format!("{prefix}_metal"),
        SurfaceKind::Wood => format!("{prefix}_wood"),
        SurfaceKind::Rubber => format!("{prefix}_rubber"),
        SurfaceKind::Machine => format!("{prefix}_machine"),
        SurfaceKind::Energy => format!("{prefix}_energy"),
    };
    let mut seen = std::collections::HashSet::new();
    for k in SoundKind::all() {
        let expected: String = match k {
            RifleShot => "rifle_shot".into(),
            ShotgunShot => "shotgun_shot".into(),
            LauncherThump => "launcher_thump".into(),
            ExplosionClose => "explosion_close".into(),
            ExplosionFar => "explosion_far".into(),
            GravGrab => "grav_grab".into(),
            GravThrow => "grav_throw".into(),
            GravHumLoop => "grav_hum_loop".into(),
            DryFire => "dry_fire".into(),
            Reload => "reload".into(),
            Impact(s) => expected_surface("impact", s),
            BulletWhiz => "bullet_whiz".into(),
            Footstep(s) => expected_surface("footstep", s),
            Jump => "jump".into(),
            Land(s) => expected_surface("land", s),
            Slide => "slide".into(),
            DroneHumLoop => "drone_hum_loop".into(),
            DroneAlert => "drone_alert".into(),
            DroneShot => "drone_shot".into(),
            DroneDeath => "drone_death".into(),
            WalkerStep => "walker_step".into(),
            WalkerServo => "walker_servo".into(),
            WalkerAlert => "walker_alert".into(),
            TurretScanLoop => "turret_scan_loop".into(),
            TurretShot => "turret_shot".into(),
            PropCollide(s) => expected_surface("prop_collide", s),
            CrateBreak => "crate_break".into(),
            UiClick => "ui_click".into(),
            UiOpen => "ui_open".into(),
            UiDeny => "ui_deny".into(),
            Spawn => "spawn".into(),
            Pickup => "pickup".into(),
            Hurt => "hurt".into(),
            ShieldBreak => "shield_break".into(),
            ShieldRecharge => "shield_recharge".into(),
            WindLoop => "wind_loop".into(),
            RangeHumLoop => "range_hum_loop".into(),
            Hitmarker => "hitmarker".into(),
            Kill => "kill".into(),
        };
        let got = kind_file_stem(k);
        assert_eq!(got, expected, "{k:?}");
        assert!(got.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "{got}");
        assert!(seen.insert(got), "{k:?} produced duplicate stem");
    }
}

#[test]
fn loop_seam_detects_discontinuity() {
    let sr = 48000u32;
    let period = 4800usize;
    let smooth: Vec<f32> = (0..period).map(|i| (TAU * 10.0 * i as f32 / period as f32).sin() * 0.5).collect();
    assert!(loop_seam_ok(&smooth, sr));
    let bad: Vec<f32> = (0..period).map(|i| (TAU * 10.3 * i as f32 / period as f32).sin() * 0.5).collect();
    assert!(!loop_seam_ok(&bad, sr));
    assert!(!loop_seam_ok(&[], sr));
}

#[test]
fn override_from_dir_replaces_only_the_valid_variant() {
    let dir = test_dir().join(format!("override_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 1. valid file: stereo 44.1 kHz, non-loop kind, variants include 0.
    let n = 13230usize; // 0.3 s at 44100
    let mut stereo = Vec::with_capacity(n * 2);
    for i in 0..n {
        let s = (TAU * 440.0 * i as f32 / 44100.0).sin() * 0.35;
        stereo.push(s);
        stereo.push(s * 0.8);
    }
    write_wav(Path::new(&dir).join("rifle_shot_0.wav"), 44100, 2, &stereo).unwrap();
    // 2. loop kind with a bad wrap seam.
    let bad_loop: Vec<f32> = (0..9600).map(|i| (TAU * 441.0 * i as f32 / 48000.0).sin() * 0.5).collect();
    write_wav(Path::new(&dir).join("wind_loop_0.wav"), 48000, 1, &bad_loop).unwrap();
    // 3. unknown kind name.
    write_wav(Path::new(&dir).join("not_a_sound_0.wav"), 48000, 1, &bad_loop).unwrap();
    // 4. variant number too large for RifleShot (4 variants).
    write_wav(Path::new(&dir).join("rifle_shot_99.wav"), 48000, 1, &bad_loop).unwrap();

    let sr = 48000u32;
    let mut e_base = AudioEngine::offline(sr);
    let bank_base = SoundBank::generate(&mut e_base, 2024);
    let mut e_ov = AudioEngine::offline(sr);
    let mut bank_ov = SoundBank::generate(&mut e_ov, 2024);
    let rep = bank_ov.override_from_dir(&mut e_ov, Path::new(&dir));
    assert_eq!(rep.replaced, vec!["rifle_shot_0.wav".to_string()], "{rep:?}");
    assert_eq!(rep.rejected.len(), 1, "{rep:?}");
    assert_eq!(rep.rejected[0].0, "wind_loop_0.wav");
    assert!(rep.rejected[0].1.contains("seam"), "{rep:?}");
    assert_eq!(rep.ignored.len(), 2, "{rep:?}");
    assert!(rep.ignored.contains(&"not_a_sound_0.wav".to_string()));
    assert!(rep.ignored.contains(&"rifle_shot_99.wav".to_string()));

    let id = bank_ov.id(SoundKind::RifleShot, 0);
    let buf = e_ov.sound(id).unwrap();
    assert_eq!(buf.sample_rate, sr);
    assert_eq!(buf.channels, 1);
    assert!(buf.samples.len() > 14000 && buf.samples.len() < 15000, "len {}", buf.samples.len());
    let l = loudness::loudness_db(&buf.samples, sr as f32);
    assert!((l - SoundKind::RifleShot.target_db()).abs() <= 0.2, "loudness {l} target {}", SoundKind::RifleShot.target_db());
    let old = &e_base.sound(bank_base.id(SoundKind::RifleShot, 0)).unwrap().samples;
    assert_ne!(&buf.samples, old);

    let mut compared = 0usize;
    for k in SoundKind::all() {
        for v in 0..k.variants() {
            if k == SoundKind::RifleShot && v == 0 {
                continue;
            }
            let a = &e_base.sound(bank_base.id(k, v)).unwrap().samples;
            let b = &e_ov.sound(bank_ov.id(k, v)).unwrap().samples;
            assert_eq!(a, b, "{k:?}/{v} changed");
            compared += 1;
        }
    }
    assert_eq!(compared, 224);

    let missing = test_dir().join("no_such_dir_for_override");
    let rep2 = bank_ov.override_from_dir(&mut e_ov, &missing);
    assert!(rep2.replaced.is_empty(), "{rep2:?}");
    assert!(rep2.rejected.is_empty(), "{rep2:?}");
    assert!(rep2.ignored.is_empty(), "{rep2:?}");
}
