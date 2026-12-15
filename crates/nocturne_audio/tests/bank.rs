mod common;
use common::*;
use nocturne_audio::analysis::*;
use nocturne_audio::synth::bank::{generate_all, SoundKind};
use nocturne_audio::synth::loudness;
use nocturne_audio::*;
use nocturne_core::{SurfaceKind, Vec3};
use std::collections::HashMap;
use std::sync::OnceLock;

fn bank() -> &'static HashMap<(SoundKind, u32), SoundBuffer> {
    static B: OnceLock<HashMap<(SoundKind, u32), SoundBuffer>> = OnceLock::new();
    B.get_or_init(|| generate_all(SR, 2024).into_iter().map(|(k, v, b)| ((k, v), b)).collect())
}
fn snd(k: SoundKind) -> &'static [f32] {
    &bank()[&(k, 0)].samples
}
fn cent(k: SoundKind) -> f32 {
    spectral_centroid(snd(k), SR as f32)
}

#[test]
fn every_sound_is_finite_bounded_and_nonsilent() {
    let b = bank();
    let mut n = 0;
    for k in SoundKind::all() {
        assert!(k.variants() >= 1);
        for v in 0..k.variants() {
            let buf = &b[&(k, v)];
            n += 1;
            assert_eq!(buf.sample_rate, SR);
            assert!(buf.samples.len() > SR as usize / 100, "{k:?} too short");
            assert!(buf.samples.iter().all(|x| x.is_finite()), "{k:?}/{v} has NaN/inf");
            let pk = loudness::peak(&buf.samples);
            assert!(pk <= 1.0 && pk > 0.05, "{k:?}/{v} peak {pk}");
            assert!(loudness::rms(&buf.samples) > 1e-3, "{k:?}/{v} silent");
        }
    }
    assert!(n > 200, "{n} buffers");
    // 35 plain kinds (the explosion is split into close and far) + 4 surface-parameterised kinds x 8 surfaces.
    assert_eq!(SoundKind::all().len(), 35 + 4 * 8);
}

#[test]
fn loudness_is_consistent_across_the_bank() {
    let b = bank();
    let sr = SR as f32;
    let mut worst = 0.0f32;
    for k in SoundKind::all() {
        for v in 0..k.variants() {
            let l = loudness::loudness_db(&b[&(k, v)].samples, sr);
            let d = (l - k.target_db()).abs();
            worst = worst.max(d);
            assert!(d < 2.5, "{k:?}/{v}: loudness {l:.1} dB vs target {:.1}", k.target_db());
        }
    }
    println!("worst loudness deviation {worst:.2} dB");
    // the bank spans a deliberate hierarchy: explosions louder than rifle louder than footsteps louder than ambience
    let l = |k| loudness::loudness_db(snd(k), sr);
    assert!(l(SoundKind::ExplosionClose) > l(SoundKind::RifleShot) - 1.0);
    assert!(l(SoundKind::RifleShot) > l(SoundKind::Footstep(SurfaceKind::Sand)) + 6.0);
    assert!(l(SoundKind::Footstep(SurfaceKind::Sand)) > l(SoundKind::WindLoop) + 2.0);
}

#[test]
fn spectral_sanity_orderings() {
    let sr = SR as f32;
    assert!(cent(SoundKind::ExplosionClose) < cent(SoundKind::RifleShot), "{} {}", cent(SoundKind::ExplosionClose), cent(SoundKind::RifleShot));
    assert!(
        cent(SoundKind::Footstep(SurfaceKind::Sand)) < cent(SoundKind::Footstep(SurfaceKind::Metal)),
        "sand {} metal {}",
        cent(SoundKind::Footstep(SurfaceKind::Sand)),
        cent(SoundKind::Footstep(SurfaceKind::Metal))
    );
    assert!(cent(SoundKind::Impact(SurfaceKind::Metal)) > cent(SoundKind::Impact(SurfaceKind::Concrete)));
    assert!(cent(SoundKind::Impact(SurfaceKind::Energy)) > cent(SoundKind::Impact(SurfaceKind::Wood)));
    assert!(cent(SoundKind::Impact(SurfaceKind::Rubber)) < cent(SoundKind::Impact(SurfaceKind::Rock)));
    assert!(cent(SoundKind::BulletWhiz) > cent(SoundKind::LauncherThump));
    assert!(cent(SoundKind::WindLoop) < 1500.0);
    // explosion: dominated by energy under 200 Hz, with a decaying tail
    let ex = snd(SoundKind::ExplosionClose);
    assert!(band_energy_fraction(ex, sr, 0.0, 200.0) > 0.5, "sub energy {}", band_energy_fraction(ex, sr, 0.0, 200.0));
    let r = |a: f32, b: f32| loudness::rms(&ex[(a * sr) as usize..(b * sr) as usize]);
    assert!(r(0.0, 0.5) > 2.5 * r(1.5, 2.0), "tail must decay: {} vs {}", r(0.0, 0.5), r(1.5, 2.0));
    assert!(r(1.5, 2.0) > 2.0 * r(3.5, 4.0));
    // rifle: broadband crack (real energy above 2 kHz early) with a fast decay
    let rf = snd(SoundKind::RifleShot);
    let early = &rf[..(0.03 * sr) as usize];
    assert!(band_energy_fraction(early, sr, 2000.0, 20000.0) > 0.2);
    assert!(band_energy_fraction(early, sr, 100.0, 2000.0) > 0.1);
    assert!(loudness::rms(&rf[(0.25 * sr) as usize..(0.35 * sr) as usize]) < 0.15 * loudness::rms(&rf[..(0.05 * sr) as usize]));
    // footstep sand: two grains (heel, toe) => energy envelope has two humps separated by a dip
    let fs = snd(SoundKind::Footstep(SurfaceKind::Sand));
    let win = (0.012 * sr) as usize;
    let env: Vec<f32> = fs.chunks(win).map(loudness::rms).collect();
    let peak = env.iter().cloned().fold(0.0, f32::max);
    let mut humps = 0;
    for i in 1..env.len() - 1 {
        if env[i] > env[i - 1] && env[i] >= env[i + 1] && env[i] > 0.25 * peak {
            humps += 1;
        }
    }
    assert!(humps >= 2, "sand footstep should show heel and toe: {env:?}");
}

#[test]
fn variants_differ_and_generation_is_deterministic() {
    let b = bank();
    for k in [SoundKind::RifleShot, SoundKind::Footstep(SurfaceKind::Rock), SoundKind::ExplosionClose, SoundKind::Impact(SurfaceKind::Wood)] {
        let (a, c) = (&b[&(k, 0)].samples, &b[&(k, 1)].samples);
        let n = a.len().min(c.len());
        let dot: f32 = a[..n].iter().zip(&c[..n]).map(|(x, y)| x * y).sum();
        let corr = dot / (loudness::rms(&a[..n]) * loudness::rms(&c[..n]) * n as f32).max(1e-9);
        assert!(corr.abs() < 0.9, "{k:?} variants nearly identical (corr {corr})");
    }
    let again = nocturne_audio::synth::sounds::render(SoundKind::RifleShot, 2, 2024, SR);
    assert_eq!(again.samples, b[&(SoundKind::RifleShot, 2)].samples);
    let other = nocturne_audio::synth::sounds::render(SoundKind::RifleShot, 2, 2025, SR);
    assert_ne!(other.samples, again.samples);
}

/// Render a loop through the real looping voice path, 3+ periods, and inspect the wrap points.
#[test]
fn loops_are_seamless_through_the_voice_path() {
    for k in SoundKind::all().into_iter().filter(|k| k.is_loop()) {
        for v in 0..k.variants() {
            let buf = bank()[&(k, v)].clone();
            let len = buf.frames();
            let mut e = AudioEngine::offline(SR);
            let id = e.register(buf);
            e.play(id, PlayParams { bus: Bus::Ambience, looped: true, ..Default::default() });
            let out = e.render(len * 3 + 2000);
            let x: Vec<f32> = out.chunks_exact(2).map(|f| f[0]).collect();
            let la = nocturne_audio::limiter::LA;
            let d1: Vec<f32> = x.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
            let d2: Vec<f32> = x.windows(3).map(|w| ((w[2] - w[1]) - (w[1] - w[0])).abs()).collect();
            let mut s1 = d1[la + 2000..].to_vec();
            s1.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mut s2 = d2[la + 2000..].to_vec();
            s2.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let p99 = |s: &Vec<f32>| s[(s.len() as f32 * 0.995) as usize];
            let (t1, t2) = (p99(&s1), p99(&s2));
            // Largest step / slope break the signal makes on its own, away from both wrap points. A waveform with sharp
            // edges of its own (the drone's saw partial) can put one of those edges next to the wrap point; that is
            // not a seam, so the seam only fails when it is worse than anything the body of the loop does.
            let near_wrap = |i: usize| (1..=2).any(|w| i.abs_diff(la + w * len) < 16);
            let body_max = |d: &Vec<f32>| d.iter().enumerate().skip(la + 2000).filter(|(i, _)| !near_wrap(*i)).map(|(_, x)| *x).fold(0.0, f32::max);
            let (m1, m2) = (body_max(&d1), body_max(&d2));
            for wrap in 1..=2 {
                let c = la + wrap * len;
                let j1 = d1[c - 3..c + 3].iter().cloned().fold(0.0, f32::max);
                let j2 = d2[c - 3..c + 3].iter().cloned().fold(0.0, f32::max);
                assert!(j1 <= (1.5 * t1).max(m1) + 1e-4, "{k:?}/{v}: step at loop point {j1} vs typical p99.5 {t1}, body max {m1}");
                assert!(j2 <= (2.0 * t2).max(m2) + 1e-4, "{k:?}/{v}: slope break at loop point {j2} vs typical {t2}, body max {m2}");
            }
        }
    }
}

#[test]
fn a_bank_registers_and_plays_through_the_engine() {
    let mut e = AudioEngine::offline(SR);
    let bank = SoundBank::generate(&mut e, 7);
    println!("bank: {:.3}s, {} threads, {} buffers, {:.1} MB", bank.stats.seconds, bank.stats.threads, bank.stats.buffers, bank.stats.memory_mb);
    e.set_listener(Vec3::ZERO, -Vec3::Z, Vec3::Y, Vec3::ZERO);
    for k in [SoundKind::RifleShot, SoundKind::ExplosionClose, SoundKind::Footstep(SurfaceKind::Metal)] {
        e.play(bank.id(k, 5), bank.params(k));
    }
    let out = e.render(48000);
    assert!(out.iter().any(|x| x.abs() > 0.01));
    assert!(bank.variant_count(SoundKind::RifleShot) >= 3);
}
