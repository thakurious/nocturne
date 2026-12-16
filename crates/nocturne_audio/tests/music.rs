mod common;
use common::*;
use nocturne_audio::*;

fn tick_len(bpm: f32) -> f64 {
    SR as f64 * 60.0 / (bpm as f64 * 4.0)
}
fn bar_frame(bar: u64, bpm: f32) -> u64 {
    (bar as f64 * 16.0 * tick_len(bpm)).round() as u64
}

#[test]
fn tempo_clock_is_sample_accurate_over_five_minutes() {
    let mut e = AudioEngine::offline(SR);
    e.music().set_enabled(true);
    e.music().set_intensity(0.5);
    let total = SR as usize * 300;
    let mut done = 0;
    let mut buf = vec![0.0f32; 4800 * 2];
    let mut last_bar_seen = 0;
    while done < total {
        e.render_into(&mut buf);
        done += 4800;
        let m = e.stats().music;
        if m.bar != last_bar_seen {
            // every bar start lands on the exact (rounded) frame of the ideal grid: zero accumulated drift
            assert_eq!(m.last_bar_frame, bar_frame(m.bar, m.tempo_bpm), "bar {} drifted", m.bar);
            last_bar_seen = m.bar;
        }
    }
    let m = e.stats().music;
    assert!(m.bar >= 125, "300 s at >=100 BPM is at least 125 bars, got {}", m.bar);
    assert!((100.0..=110.0).contains(&m.tempo_bpm));
}

#[test]
fn layers_change_only_on_bar_boundaries_and_do_not_flap() {
    let mut e = AudioEngine::offline(SR);
    e.music().set_enabled(true);
    let mut buf = vec![0.0f32; 256 * 2];
    let mut seen: Vec<(u64, u32)> = Vec::new();
    let mut last = (0u64, 1u32);
    let mut run = |e: &mut AudioEngine, secs: f32, seen: &mut Vec<(u64, u32)>, last: &mut (u64, u32)| {
        for _ in 0..(secs * SR as f32 / 256.0) as usize {
            e.render_into(&mut buf);
            let m = e.stats().music;
            if m.layer_switch_frame != last.0 || m.layer_mask != last.1 {
                *last = (m.layer_switch_frame, m.layer_mask);
                seen.push(*last);
            }
        }
    };
    run(&mut e, 1.37, &mut seen, &mut last); // mid-bar start
    e.music().set_intensity(1.0);
    run(&mut e, 20.0, &mut seen, &mut last);
    let m = e.stats().music;
    assert_eq!(m.layer_mask, 0b1111, "full intensity should enable all layers, got {:04b}", m.layer_mask);
    e.music().set_intensity(0.0);
    run(&mut e, 30.0, &mut seen, &mut last);
    assert_eq!(e.stats().music.layer_mask, 0b0001, "silence ramps back to the pad only");
    assert!(seen.len() >= 6, "{seen:?}");
    let bpm = e.stats().music.tempo_bpm;
    for (frame, _) in &seen {
        let bar = (*frame as f64 / (16.0 * tick_len(bpm))).round() as u64;
        assert_eq!(*frame, bar_frame(bar, bpm), "layer change at frame {frame} is not a bar boundary");
    }
    // layers arrive in order of threshold on the way up
    let ups: Vec<u32> = seen.iter().map(|s| s.1).take(3).collect();
    assert_eq!(ups, vec![0b0011, 0b0111, 0b1111]);

    // hysteresis: wobbling around the bass threshold (0.30) must not flap the layer
    let mut e = AudioEngine::offline(SR);
    e.music().set_enabled(true);
    let (mut seen, mut last) = (Vec::new(), (0u64, 1u32));
    for i in 0..40 {
        let x = 0.30 + if i % 2 == 0 { 0.025 } else { -0.025 };
        e.music().set_intensity(x);
        run(&mut e, 1.0, &mut seen, &mut last);
    }
    assert!(seen.len() <= 2, "flapping: {seen:?}");
}

#[test]
fn stingers_are_quantised_to_the_beat() {
    let mut e = AudioEngine::offline(SR);
    e.music().set_enabled(true);
    e.music().set_intensity(0.2);
    e.render(SR as usize);
    e.render(5137); // arbitrary point inside a beat
    e.music().stinger(StingerKind::EnemySpotted);
    e.render(SR as usize * 2);
    let m = e.stats().music;
    let bpm = m.tempo_bpm;
    let beat = 4.0 * tick_len(bpm);
    let n = (m.last_stinger_frame as f64 / beat).round();
    assert_eq!(m.last_stinger_frame, (n * beat).round() as u64 / 1 * 1, "stinger must start exactly on a beat");
    assert!(m.last_stinger_frame as usize > SR as usize + 5137, "must wait for the NEXT beat");
    assert!((m.last_stinger_frame as f64) < (SR as f64 + 5137.0 + beat + 2.0));
}

#[test]
fn score_is_audible_varied_and_layers_crossfade_without_clicks() {
    let mut e = AudioEngine::offline(SR);
    e.music().set_enabled(true);
    e.music().set_intensity(1.0);
    let bpm = 100.0f32; // bounds only; actual tempo is seeded
    let _ = bpm;
    let mut all = Vec::new();
    // 5 phrases at full intensity
    let bar_frames = 16.0 * tick_len(e.stats().music.tempo_bpm.max(100.0));
    let secs = 8.0 * 5.0 * bar_frames / SR as f64;
    let mut buf = vec![0.0f32; 4800 * 2];
    let n_chunks = (secs * SR as f64 / 4800.0) as usize + 40;
    for _ in 0..n_chunks {
        e.render_into(&mut buf);
        all.extend_from_slice(&buf);
    }
    let l: Vec<f32> = all.chunks_exact(2).map(|f| f[0]).collect();
    assert!(l.iter().all(|x| x.is_finite()));
    let peak = l.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak > 0.1 && peak < 0.95, "music level {peak}");
    // clicks: largest sample-to-sample step, compared to the loudness of the material
    let max_jump = l.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
    assert!(max_jump < 0.6 * peak, "click-like jump {max_jump} (peak {peak})");
    // no 2-bar loop: compare consecutive 8-bar phrases (after the layers are all in) by waveform correlation
    let bf = bar_frames.round() as usize;
    let p = |k: usize| &l[(k * 8 + 2) * bf..(k * 8 + 6) * bf]; // 4 bars from the middle of phrase k
    let corr = |a: &[f32], b: &[f32]| {
        let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        dot / (rms(a) * rms(b) * a.len() as f32)
    };
    assert!(corr(p(1), p(2)).abs() < 0.4, "phrases 1 and 2 too similar: {}", corr(p(1), p(2)));
    assert!(corr(p(2), p(3)).abs() < 0.4, "phrases 2 and 3 too similar: {}", corr(p(2), p(3)));
    // within a phrase, bars 0-1 differ from 2-3 (progression moves)
    let a = &l[(8 + 0) * bf..(8 + 2) * bf];
    let b = &l[(8 + 2) * bf..(8 + 4) * bf];
    assert!(corr(a, b).abs() < 0.5);
    println!("music: peak {peak:.3}, rms {:.4}, max step {max_jump:.3}", rms(&l[bf * 16..]));
}

#[test]
fn crossfade_at_layer_entry_has_no_discontinuity() {
    // a layer entering must ramp: look at the output for the bar in which bass enters vs the bar before
    let mut e = AudioEngine::offline(SR);
    e.music().set_enabled(true);
    e.music().set_intensity(0.45); // bass on, no percussion: only pad + bass (+ drone)
    let mut buf = vec![0.0f32; 4800 * 2];
    let mut l = Vec::new();
    for _ in 0..40 {
        e.render_into(&mut buf);
        l.extend(buf.chunks_exact(2).map(|f| f[0]));
    }
    let peak = l.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let max_jump = l.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
    // pad+bass are smooth waveforms: the biggest step must be a small fraction of the peak
    assert!(max_jump < 0.25 * peak, "jump {max_jump} peak {peak}");
}

#[test]
fn disabling_music_fades_to_silence_and_reenables() {
    let mut e = AudioEngine::offline(SR);
    e.music().set_enabled(true);
    e.music().set_intensity(0.6);
    e.render(SR as usize * 2);
    e.music().set_enabled(false);
    e.render(SR as usize * 6); // fade-out + reverb tail
    let out = e.render(SR as usize / 2);
    assert!(rms(&out) < 1e-4, "{}", rms(&out));
    e.music().set_enabled(true);
    e.render(SR as usize);
    assert!(rms(&e.render(SR as usize / 2)) > 1e-3);
}
