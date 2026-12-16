//! Offline audio dump: one WAV + spectrogram PNG per SoundKind (variant 0, plus loop x3 renders for
//! loops), a 40 s scenario mix, and a text report. Output: R/captures/audio/ (or first CLI arg).
//! Never touches the audio device.
//!
//!   cargo run --release -p nocturne_audio --example audio_dump [-- OUT_DIR] [--quick]

use nocturne_audio::analysis::*;
use nocturne_audio::synth::bank::{worker_threads, SoundKind};
use nocturne_audio::*;
use nocturne_core::{Rng, SurfaceKind, Vec3};
use std::fmt::Write as _;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

fn write_png(path: &Path, w: usize, h: usize, rgb: &[u8]) {
    let f = BufWriter::new(std::fs::File::create(path).unwrap());
    let mut enc = png::Encoder::new(f, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgb).unwrap();
}

fn dump_one(dir: &Path, name: &str, samples: &[f32], channels: usize, sr: u32, report: &mut String) {
    write_wav(dir.join(format!("{name}.wav")), sr, channels as u16, samples).unwrap();
    let mono = mono_of(samples, channels);
    let (w, h) = (900usize, 300usize);
    write_png(&dir.join(format!("{name}.png")), w, h, &spectrogram_rgb(&mono, sr as f32, w, h));
    let r = report_of(samples, channels, sr as f32);
    let _ = writeln!(
        report,
        "{:<26} {:>6.2}s  peak {:>5.3}  rms {:>6.1}dB  loud {:>6.1}dB  crest {:>5.1}dB  centroid {:>6.0}Hz  clipped {}",
        name, r.duration_s, r.peak, 20.0 * r.rms.max(1e-9).log10(), r.loudness_db, r.crest_db, r.centroid_hz, r.clipped
    );
}

fn report_of(s: &[f32], ch: usize, sr: f32) -> Report {
    report(s, ch, sr)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quick = args.iter().any(|a| a == "--quick");
    let dir: PathBuf = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from).unwrap_or_else(|| {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.pop();
        p.pop();
        p.join("captures/audio")
    });
    std::fs::create_dir_all(&dir).unwrap();
    let sr = 48000u32;
    let mut engine = AudioEngine::offline(sr);
    let bank = SoundBank::generate(&mut engine, 2024);
    let st = bank.stats;
    let mut report = String::new();
    let _ = writeln!(
        report,
        "SoundBank::generate: {:.3} s on {} thread(s); {} buffers, {:.1} s of audio, {:.1} MB\n",
        st.seconds, st.threads, st.buffers, st.audio_seconds, st.memory_mb
    );
    println!("{}", report.trim_end());
    let _ = worker_threads();

    // per-kind dumps (variant 0)
    for kind in SoundKind::all() {
        let id = bank.id(kind, 0);
        let buf = engine.sound(id).unwrap().clone();
        dump_one(&dir, &kind.name(), &buf.samples, 1, sr, &mut report);
        if kind.is_loop() {
            let mut t = Vec::new();
            for _ in 0..3 {
                t.extend_from_slice(&buf.samples);
            }
            dump_one(&dir, &format!("{}_x3", kind.name()), &t, 1, sr, &mut report);
        }
        if quick {
            continue;
        }
    }

    // scenario
    let scen = scenario(&mut engine, &bank, sr);
    dump_one(&dir, "scenario_40s", &scen, 2, sr, &mut report);
    let st = engine.stats();
    let _ = writeln!(report, "\nscenario stats: limited_samples {}  clipped {}  peak_voices_mixed(last) {}", st.limited_samples, st.clipped, st.mixed_voices);
    std::fs::write(dir.join("report.txt"), &report).unwrap();
    println!("{report}");
    println!("wrote {}", dir.display());
}

fn scenario(e: &mut AudioEngine, bank: &SoundBank, sr: u32) -> Vec<f32> {
    let mut rng = Rng::new(99);
    let tick = (sr as f32 / 60.0) as usize; // 800 frames
    let total_ticks = 40 * 60;
    let mut out: Vec<f32> = Vec::with_capacity(total_ticks * tick * 2);
    e.set_environment(AcousticEnv::outdoor());
    e.music().set_enabled(true);
    e.music().set_intensity(0.0);
    let amb = |e: &mut AudioEngine, k: SoundKind, p: PlayParams| {
        let id = bank.id(k, 0);
        e.play(id, p)
    };
    amb(e, SoundKind::WindLoop, PlayParams { bus: Bus::Ambience, looped: true, gain: 1.0, seed: 3, priority: 250, ..Default::default() });
    amb(e, SoundKind::RangeHumLoop, PlayParams { bus: Bus::Ambience, looped: true, gain: 1.0, spatial: Some(Spatial { pos: Vec3::new(30.0, 2.0, -25.0), min_dist: 6.0, ..Default::default() }), seed: 5, ..Default::default() });
    let drone_hum = amb(e, SoundKind::DroneHumLoop, PlayParams { bus: Bus::Ambience, looped: true, gain: 1.0, spatial: Some(Spatial { pos: Vec3::new(20.0, 8.0, 0.0), min_dist: 5.0, ..Default::default() }), seed: 9, ..Default::default() });
    amb(e, SoundKind::TurretScanLoop, PlayParams { bus: Bus::Ambience, looped: true, gain: 1.0, spatial: Some(Spatial { pos: Vec3::new(-24.0, 1.5, -18.0), min_dist: 5.0, ..Default::default() }), seed: 11, ..Default::default() });
    let surfaces = SurfaceKind::ALL;
    let mut drone_pos = Vec3::ZERO;
    for t in 0..total_ticks {
        let time = t as f32 / 60.0;
        // listener: walks in a slow arc and turns
        let yaw = 0.35 * (time * 0.4).sin() + time * 0.05;
        let lpos = Vec3::new(time * 0.6, 1.7, -time * 0.3);
        let fwd = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
        e.set_listener(lpos, fwd, Vec3::Y, Vec3::new(0.6, 0.0, -0.3));
        // music intensity: ramp up 0..20 s, down 20..40 s
        let inten = if time < 20.0 { time / 20.0 } else { (40.0 - time) / 20.0 };
        if t % 6 == 0 {
            e.music().set_intensity(inten);
        }
        // circling drone
        let a = time * 0.7;
        let new_pos = lpos + Vec3::new(a.cos() * 22.0, 6.0 + 2.0 * (time * 1.3).sin(), a.sin() * 22.0);
        let vel = (new_pos - drone_pos) * 60.0;
        drone_pos = new_pos;
        e.set_voice(drone_hum, VoiceUpdate::pos_vel(new_pos, if time > 0.1 { vel } else { Vec3::ZERO }));
        if time == 34.0 {
            e.set_environment(AcousticEnv::bunker());
        }
        if time == 38.0 {
            e.set_environment(AcousticEnv::outdoor());
        }
        // firefight 8..32 s
        if (8.0..32.0).contains(&time) {
            // player rifle: bursts of 6 at 9 shots/s every 1.6 s
            let ph = (time - 8.0) % 1.6;
            if t % 7 == 0 && ph < 0.75 {
                e.play(bank.id(SoundKind::RifleShot, rng.next_u32()), PlayParams { bus: Bus::Weapons, gain: 0.9, pitch: rng.range(0.97, 1.03), ..Default::default() });
                if t % 14 == 0 {
                    e.play(bank.id(SoundKind::Hitmarker, rng.next_u32()), PlayParams { bus: Bus::Ui, ..Default::default() });
                }
            }
            // drone plasma shots from around the listener
            if t % 23 == 0 {
                let ang = rng.range(0.0, std::f32::consts::TAU);
                let p = lpos + Vec3::new(ang.cos() * 25.0, 4.0, ang.sin() * 25.0);
                e.play(bank.id(SoundKind::DroneShot, rng.next_u32()), PlayParams { bus: Bus::Weapons, gain: 0.8, ..PlayParams::default().at(p) });
            }
            // bullet impacts nearby
            if t % 9 == 0 {
                let ang = rng.range(0.0, std::f32::consts::TAU);
                let p = lpos + Vec3::new(ang.cos() * 14.0, 0.0, ang.sin() * 14.0);
                e.play(bank.id(SoundKind::Impact(surfaces[rng.index(8)]), rng.next_u32()), PlayParams::default().at(p));
            }
            if t % 50 == 0 {
                let ang = rng.range(0.0, std::f32::consts::TAU);
                let p = lpos + Vec3::new(ang.cos() * 12.0, 0.0, ang.sin() * 12.0);
                e.play(bank.id(SoundKind::WalkerStep, rng.next_u32()), PlayParams::default().at(p));
            }
            if t % 200 == 0 {
                let ang = rng.range(0.0, std::f32::consts::TAU);
                let p = lpos + Vec3::new(ang.cos() * 30.0, 3.0, ang.sin() * 30.0);
                e.play(bank.id(SoundKind::DroneAlert, 0), PlayParams::default().at(p));
            }
        }
        // footsteps (sand) on a 0.5 s cadence
        if t % 30 == 0 {
            e.play(bank.id(SoundKind::Footstep(SurfaceKind::Sand), rng.next_u32()), PlayParams::default());
        }
        // explosions: near 16 s (12 m), far 20 s (220 m), near 24 s (8 m), far 28 s (140 m)
        let boom = |e: &mut AudioEngine, rng: &mut Rng, dist: f32| {
            let ang = rng.range(0.0, std::f32::consts::TAU);
            let p = lpos + Vec3::new(ang.cos() * dist, 0.0, ang.sin() * dist);
            let mut sp = Spatial::at(p);
            sp.min_dist = 8.0;
            sp.max_dist = 400.0;
            e.play_propagated(bank.id(SoundKind::ExplosionClose, rng.next_u32()), PlayParams { bus: Bus::Weapons, gain: 1.0, spatial: Some(sp), reverb_send: 0.15, priority: 220, ..Default::default() });
        };
        if t == 16 * 60 {
            boom(e, &mut rng, 12.0);
        }
        if t == 20 * 60 {
            boom(e, &mut rng, 220.0);
        }
        if t == 24 * 60 {
            boom(e, &mut rng, 8.0);
            if t % 1 == 0 {
                e.music().stinger(StingerKind::KillStreak);
            }
        }
        if t == 28 * 60 {
            boom(e, &mut rng, 140.0);
        }
        if t == 10 * 60 {
            e.music().stinger(StingerKind::EnemySpotted);
        }
        if t == 39 * 60 {
            e.music().stinger(StingerKind::PlayerDeath);
        }
        out.extend(e.render(tick));
    }
    out
}
