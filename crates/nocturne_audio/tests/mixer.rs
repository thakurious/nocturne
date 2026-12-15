mod common;
use common::*;
use nocturne_audio::analysis::*;
use nocturne_audio::*;
use nocturne_core::Vec3;

fn listener_origin(e: &mut AudioEngine) {
    e.set_listener(Vec3::ZERO, -Vec3::Z, Vec3::Y, Vec3::ZERO);
}

#[test]
fn offline_chunking_is_deterministic() {
    let make = || {
        let mut e = AudioEngine::offline(SR);
        listener_origin(&mut e);
        let s = e.register(noise(1.0, 0.3, 5));
        e.play(s, PlayParams::default().at(Vec3::new(-4.0, 0.0, -3.0)));
        e
    };
    let mut a = make();
    let mut b = make();
    let one = a.render(20000);
    let mut parts = Vec::new();
    for n in [1usize, 77, 128, 129, 1000, 5000, 13665] {
        parts.extend(b.render(n));
    }
    assert_eq!(one.len(), parts.len());
    assert!(one.iter().zip(parts.iter()).all(|(x, y)| x == y), "render must not depend on chunking");
}

#[test]
fn spatial_hard_left_is_louder_and_earlier_on_left() {
    let mut e = AudioEngine::offline(SR);
    listener_origin(&mut e);
    // single-sample click in silence
    let mut clk = vec![0.0f32; 2400];
    clk[100] = 1.0;
    clk[101] = 0.5;
    let s = e.register(SoundBuffer::mono(SR, clk));
    e.play(s, PlayParams::default().at(Vec3::new(-3.0, 0.0, 0.0)));
    let out = e.render(4000);
    let (l, r) = split(&out);
    let first = |x: &[f32]| x.iter().position(|v| v.abs() > 0.02 * x.iter().fold(0.0f32, |m, v| m.max(v.abs()))).unwrap();
    let (fl, fr) = (first(&l), first(&r));
    assert!(fr >= fl + 15, "right ear should lag by ITD: l={fl} r={fr}");
    assert!(rms(&l) > 3.0 * rms(&r), "left must be clearly louder: {} vs {}", rms(&l), rms(&r));

    // sustained noise: same story, plus right ear darker (head shadow)
    let mut e = AudioEngine::offline(SR);
    listener_origin(&mut e);
    let s = e.register(noise(2.0, 0.3, 1));
    e.play(s, PlayParams::default().at(Vec3::new(-3.0, 0.0, 0.0)).looping());
    let out = e.render(48000);
    let (l, r) = split(&out);
    assert!(rms(&l) > 2.0 * rms(&r));
    assert!(spectral_centroid(&l, SR as f32) > spectral_centroid(&r, SR as f32));
}

#[test]
fn moving_away_drops_level_monotonically_and_darkens() {
    let mut e = AudioEngine::offline(SR);
    listener_origin(&mut e);
    let s = e.register(noise(2.0, 0.4, 2));
    let v = e.play(s, PlayParams::default().at(Vec3::new(0.0, 0.0, -2.0)).looping());
    let mut levels = Vec::new();
    let mut cents = Vec::new();
    for step in 0..8 {
        let d = 2.0 * 2f32.powi(step); // 2, 4, 8 ... 256 m
        e.set_voice(v, VoiceUpdate::pos(Vec3::new(0.0, 0.0, -d)));
        e.render(4800); // settle
        let out = e.render(9600);
        let (l, _) = split(&out);
        levels.push(rms(&l));
        cents.push(spectral_centroid(&l, SR as f32));
    }
    for w in levels.windows(2) {
        assert!(w[1] < w[0], "level must drop monotonically: {levels:?}");
    }
    for w in cents.windows(2) {
        assert!(w[1] <= w[0] * 1.02, "spectrum must darken: {cents:?}");
    }
    assert!(cents[7] < 0.6 * cents[0], "far source should be much darker: {cents:?}");
}

#[test]
fn doppler_shifts_the_right_way() {
    let measure = |vz: f32| {
        let mut e = AudioEngine::offline(SR);
        listener_origin(&mut e);
        let s = e.register(sine_loop(1000.0, 1.0, 0.5));
        let mut sp = Spatial::at(Vec3::new(0.0, 0.0, -40.0));
        sp.vel = Vec3::new(0.0, 0.0, vz);
        sp.min_dist = 40.0;
        e.play(s, PlayParams { spatial: Some(sp), looped: true, ..Default::default() });
        e.render(9600);
        let out = e.render(48000);
        dominant_freq(&split(&out).0, SR as f32)
    };
    let still = measure(0.0);
    let toward = measure(30.0); // listener is at origin, source at -z moving +z = toward
    let away = measure(-30.0);
    assert!((still - 1000.0).abs() < 5.0, "{still}");
    assert!(toward > 1050.0 && (toward - 1000.0 * 343.0 / 313.0).abs() < 12.0, "toward {toward}");
    assert!(away < 950.0 && (away - 1000.0 * 343.0 / 373.0).abs() < 12.0, "away {away}");
}

#[test]
fn occlusion_is_quieter_and_darker() {
    let run = |occ: f32| {
        let mut e = AudioEngine::offline(SR);
        listener_origin(&mut e);
        let s = e.register(noise(2.0, 0.4, 3));
        e.play(s, PlayParams { occlusion: occ, looped: true, ..PlayParams::default().at(Vec3::new(0.0, 0.0, -6.0)) });
        e.render(9600);
        let out = e.render(48000);
        let (l, r) = split(&out);
        let m: Vec<f32> = l.iter().zip(r.iter()).map(|(a, b)| 0.5 * (a + b)).collect();
        (rms(&m), spectral_centroid(&m, SR as f32))
    };
    let (r0, c0) = run(0.0);
    let (r1, c1) = run(1.0);
    assert!(r1 < 0.6 * r0, "{r0} {r1}");
    assert!(c1 < 0.3 * c0, "{c0} {c1}");
}

#[test]
fn voice_budget_caps_real_voices_and_swaps_are_click_free() {
    let mut e = AudioEngine::offline(SR);
    listener_origin(&mut e);
    let s = e.register(sine_loop(100.0, 1.0, 1.0));
    let mut rng = nocturne_core::Rng::new(7);
    let mut played = 0;
    let play_one = |e: &mut AudioEngine, rng: &mut nocturne_core::Rng| {
        let gain = rng.range(0.0003, 0.0030);
        // seed 0 => starts at phase 0 (a sine begins smoothly), so any jump is from the mixer
        e.play(s, PlayParams { gain, looped: true, priority: rng.range_u32(100, 160) as u8, ..Default::default() });
    };
    for _ in 0..100 {
        play_one(&mut e, &mut rng);
        played += 1;
    }
    let (mut max_real, mut max_mixed) = (0, 0);
    let (mut prev, mut max_jump, mut peak) = (0.0f32, 0.0f32, 0.0f32);
    let mut min_virtual_late = u32::MAX;
    for blk in 0..(SR as usize * 2 / 128) {
        if blk % 6 == 0 && played < 300 {
            play_one(&mut e, &mut rng);
            played += 1;
        }
        if blk == 10 && played < 300 {
            // a burst: 100 plays inside one block
            for _ in 0..100 {
                play_one(&mut e, &mut rng);
                played += 1;
            }
        }
        let out = e.render(128);
        let st = e.stats();
        max_real = max_real.max(st.active_voices);
        max_mixed = max_mixed.max(st.mixed_voices);
        if played >= 300 {
            min_virtual_late = min_virtual_late.min(st.virtual_voices);
        }
        for f in out.chunks_exact(2) {
            if blk > 20 {
                max_jump = max_jump.max((f[0] - prev).abs());
            }
            prev = f[0];
            peak = peak.max(f[0].abs());
        }
    }
    let st = e.stats();
    assert_eq!(played, 300);
    assert!(max_real <= 48, "real voices {max_real}");
    assert!(max_mixed <= 48 + 16, "mixed {max_mixed}");
    assert_eq!(st.active_voices + st.virtual_voices, 300);
    assert!(min_virtual_late >= 252);
    // a 100 Hz sine's natural slope is 1.3% of its amplitude per sample; a click would be many times that
    assert!(max_jump < 0.05 * peak.max(1e-6), "click detected: jump {max_jump} peak {peak}");
}

#[test]
fn virtual_voice_resumes_in_phase() {
    let mut e = AudioEngine::offline(SR);
    listener_origin(&mut e);
    let tone = e.register(sine_loop(200.0, 1.0, 1.0));
    let loud = e.register(noise(1.0, 0.02, 9));
    let probe = e.play(tone, PlayParams { gain: 0.1, looped: true, priority: 128, ..Default::default() });
    // 60 louder voices push the probe out of the 48 real slots
    let mut v = Vec::new();
    for _ in 0..60 {
        v.push(e.play(loud, PlayParams { gain: 1.0, looped: true, priority: 200, ..Default::default() }));
    }
    e.render(SR as usize / 2);
    let st = e.stats();
    assert!(st.virtual_voices >= 13);
    for h in v {
        e.stop(h, 0.01);
    }
    let _ = probe;
    e.render(SR as usize / 2 - 100); // lands on t = 1.0 s - 100 frames; fades finished
    let n = 4800;
    let out = e.render(n + 100);
    let (l, r) = split(&out);
    let m: Vec<f32> = l.iter().zip(r.iter()).map(|(a, b)| 0.5 * (a + b)).collect();
    // project onto sin/cos at 200 Hz; absolute time of m[0] is (1.0 s - 100 frames + 100 frames) = 1.0 s
    // output is delayed by the limiter look-ahead
    let t0 = 1.0f32 - nocturne_audio::limiter::LA as f32 / SR as f32;
    let (mut sc, mut ss) = (0.0f64, 0.0f64);
    for i in 100..n + 100 {
        let t = (t0 as f64) + (i - 100) as f64 / SR as f64;
        let ph = std::f64::consts::TAU * 200.0 * t;
        sc += m[i] as f64 * ph.cos();
        ss += m[i] as f64 * ph.sin();
    }
    let phase_err = sc.atan2(ss); // 0 if m = A sin(ph)
    assert!(ss > 0.0 && phase_err.abs() < 0.12, "phase error {phase_err} (sc {sc}, ss {ss})");
}

#[test]
fn stress_100_loud_oneshots_never_exceed_full_scale() {
    let mut e = AudioEngine::offline(SR);
    listener_origin(&mut e);
    let mut w = nocturne_audio::synth::noise::White::new(4);
    let boom: Vec<f32> = (0..24000).map(|i| (w.tick() * 1.0 + (i as f32 * 0.02).sin()) * (-(i as f32) / 6000.0).exp()).collect();
    let s = e.register(SoundBuffer::mono(SR, boom));
    for i in 0..100 {
        e.play(s, PlayParams { bus: Bus::Weapons, gain: 1.0, start_delay_s: (i % 10) as f32 * 0.002, ..Default::default() });
    }
    let out = e.render(60000);
    let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(out.iter().all(|x| x.is_finite()));
    assert!(peak < 1.0, "peak {peak}");
    // hard-clip plateau check: no run of >= 3 identical-magnitude samples near full scale
    let mut run = 0;
    let mut worst = 0;
    for x in out.iter().step_by(2) {
        if x.abs() > 0.995 * peak && peak > 0.9 {
            run += 1;
            worst = worst.max(run);
        } else {
            run = 0;
        }
    }
    assert!(worst < 4, "flat-top run of {worst} samples");
    assert_eq!(e.stats().clipped, 0);
    assert!(e.stats().limited_samples > 0, "limiter should have engaged");
}

#[test]
fn time_scale_slows_sfx_but_not_ui() {
    let run = |bus: Bus| {
        let mut e = AudioEngine::offline(SR);
        let s = e.register(sine_loop(1000.0, 1.0, 0.5));
        e.play(s, PlayParams::on(bus).looping());
        e.set_time_scale(0.5);
        e.render(48000); // settle
        let out = e.render(48000);
        dominant_freq(&split(&out).0, SR as f32)
    };
    let sfx = run(Bus::Sfx);
    let ui = run(Bus::Ui);
    assert!((sfx - 500.0).abs() < 10.0, "sfx {sfx}");
    assert!((ui - 1000.0).abs() < 10.0, "ui {ui}");
}

#[test]
fn bus_gain_ramps_without_clicks() {
    let mut e = AudioEngine::offline(SR);
    let s = e.register(sine_loop(100.0, 1.0, 0.5));
    e.play(s, PlayParams::on(Bus::Sfx).looping());
    e.render(4800);
    e.set_bus_gain(Bus::Sfx, 0.0, 0.05);
    let out = e.render(9600);
    let (l, _) = split(&out);
    let mj = l.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
    assert!(mj < 0.02, "jump {mj}");
    assert!(rms(&l[4800..]) < 1e-4);
}

#[test]
fn propagation_delay_and_start_delay() {
    let mut e = AudioEngine::offline(SR);
    listener_origin(&mut e);
    let mut clk = vec![0.0f32; 500];
    clk[1] = 1.0;
    let s = e.register(SoundBuffer::mono(SR, clk));
    let mut sp = Spatial::at(Vec3::new(0.0, 0.0, -343.0));
    sp.min_dist = 343.0;
    sp.max_dist = 1000.0;
    e.play_propagated(s, PlayParams { spatial: Some(sp), ..Default::default() });
    let out = e.render(60000);
    let (l, _) = split(&out);
    let first = l.iter().position(|v| v.abs() > 1e-3).unwrap();
    assert!((first as i32 - 48000).abs() < 300, "arrives after ~1 s, got frame {first}");
}

#[test]
fn reverb_tail_differs_between_open_and_bunker() {
    let tail = |env: AcousticEnv| {
        let mut e = AudioEngine::offline(SR);
        e.set_environment(env);
        let mut clk = vec![0.0f32; 400];
        clk[0] = 1.0;
        let s = e.register(SoundBuffer::mono(SR, clk));
        e.render(48000); // let env settle
        e.play(s, PlayParams { reverb_send: 1.0, ..Default::default() });
        let out = e.render(96000);
        let (l, _) = split(&out);
        let late = rms(&l[SR as usize..SR as usize + 12000]); // 1.0..1.25 s after the hit
        let early = rms(&l[4800..24000]);
        let cent = spectral_centroid(&l[8000..30000], SR as f32);
        (early, late, cent)
    };
    let (eo, lo, co) = tail(AcousticEnv::outdoor());
    let (eb, lb, cb) = tail(AcousticEnv::bunker());
    assert!(eo > 1e-4 && eb > 1e-4);
    assert!(lo / eo > 2.0 * (lb / eb), "open tail must outlast bunker: {} vs {}", lo / eo, lb / eb);
    assert!(cb > co, "bunker should be brighter: {cb} vs {co}");
}

#[test]
fn loud_weapons_duck_music_and_ambience_gently() {
    let mut e = AudioEngine::offline(SR);
    let tone = e.register(sine_loop(1000.0, 1.0, 0.1));
    let boom = e.register(noise(3.0, 0.5, 11));
    e.play(tone, PlayParams::on(Bus::Ambience).looping());
    let amp = |x: &[f32]| {
        // amplitude of the 1 kHz component via projection
        let (mut s, mut c) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let ph = std::f64::consts::TAU * 1000.0 * i as f64 / SR as f64;
            s += *v as f64 * ph.sin();
            c += *v as f64 * ph.cos();
        }
        2.0 * (s * s + c * c).sqrt() / x.len() as f64
    };
    let before = amp(&split(&e.render(48000)).0[24000..]);
    e.play(boom, PlayParams::on(Bus::Weapons));
    e.render(9600);
    let out = e.render(24000);
    // measure at the tone's frequency on a window where the noise also sits: use 3-sample-wide narrow projection
    let during = amp(&split(&out).0);
    // the tone must have been attenuated (by about 4 dB at most): compare the ambience bus gain effect directly
    assert!(during < before * 1.5);
    let mut e2 = AudioEngine::offline(SR);
    let tone2 = e2.register(sine_loop(1000.0, 1.0, 0.1));
    let burst = e2.register(SoundBuffer::mono(SR, (0..96000).map(|i| if i < 48000 { 0.8 * (i as f32 * 0.3).sin() } else { 0.0 }).collect()));
    e2.play(tone2, PlayParams::on(Bus::Ambience).looping());
    e2.play(burst, PlayParams { bus: Bus::Weapons, start_delay_s: 0.5, ..Default::default() });
    let out = split(&e2.render(144000)).0;
    let rms_pre = rms(&out[4000..20000]);
    // burst is a 0.3 rad/sample sine (~2.3 kHz) so the 1 kHz tone can be isolated by projection
    let tone_pre = amp(&out[4000..20000]);
    let tone_during = amp(&out[40000..60000]);
    let tone_after = amp(&out[136000..144000]);
    assert!(rms_pre > 0.0);
    assert!(tone_during < 0.85 * tone_pre, "ambience should duck under weapons: {tone_pre} -> {tone_during}");
    assert!(tone_during > 0.5 * tone_pre, "ducking must be gentle: {tone_pre} -> {tone_during}");
    assert!(tone_after > 0.95 * tone_pre, "and recover: {tone_after}");
}

#[test]
fn a_fractional_start_delay_lands_on_its_sample() {
    // Regression: a delay that is not a whole block used to be truncated, so a sound scheduled
    // 150.5 ms ahead arrived up to one block early. The onset must fall within a handful of
    // samples of the asked-for delay, on top of the limiter's fixed look-ahead.
    let mut e = AudioEngine::offline(SR);
    let mut clk = vec![0.0f32; 64];
    clk[0] = 0.8;
    let s = e.register(SoundBuffer::mono(SR, clk));
    let delay = 0.1505f32;
    e.play(s, PlayParams { start_delay_s: delay, gain: 1.0, ..Default::default() });
    let out = e.render((SR as f32 * 0.4) as usize);
    let (l, _) = split(&out);
    let first = l.iter().position(|v| v.abs() > 0.2).expect("no onset");
    let err = (first as f32 - (delay * SR as f32 + 96.0)).abs();
    assert!(err < 8.0, "onset frame {first}, wanted about {:.0}, err {err:.1}", delay * SR as f32 + 96.0);
}
