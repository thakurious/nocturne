mod common;
use common::*;
use nocturne_audio::*;
use nocturne_core::Vec3;

#[test]
fn ten_seconds_with_48_voices_reverb_and_music_renders_far_faster_than_realtime() {
    let mut e = AudioEngine::offline(SR);
    e.set_listener(Vec3::ZERO, -Vec3::Z, Vec3::Y, Vec3::ZERO);
    let bank = SoundBank::generate(&mut e, 1);
    e.set_environment(AcousticEnv::outdoor());
    e.music().set_enabled(true);
    e.music().set_intensity(1.0);
    let mut rng = nocturne_core::Rng::new(5);
    // 48 spatial voices: loops and recurring one-shots, with reverb sends and occlusion
    for i in 0..48 {
        let k = [SoundKind::WindLoop, SoundKind::DroneHumLoop, SoundKind::TurretScanLoop, SoundKind::RangeHumLoop][i % 4];
        let p = Vec3::new(rng.range(-40.0, 40.0), rng.range(0.0, 8.0), rng.range(-40.0, 40.0));
        let mut pp = bank.params(k).at(p);
        pp.reverb_send = 0.3;
        pp.occlusion = if i % 5 == 0 { 0.5 } else { 0.0 };
        pp.seed = i as u32 + 1;
        e.play(bank.id(k, 0), pp);
    }
    let secs = 10usize;
    let mut buf = vec![0.0f32; SR as usize / 10 * 2];
    // best of 3 runs: the CI box is shared, so the minimum is the honest estimate of the cost
    let mut best = f64::MAX;
    for _run in 0..3 {
        let t0 = std::time::Instant::now();
        for blk in 0..secs * 10 {
            // keep the voice count at the cap with fresh one-shots (each is a real voice for ~1 s)
            if blk % 2 == 0 {
                let k = SoundKind::RifleShot;
                e.play(bank.id(k, blk as u32), PlayParams { priority: 100, ..bank.params(k).at(Vec3::new(rng.range(-20.0, 20.0), 1.0, rng.range(-20.0, 20.0))) });
            }
            e.set_listener(Vec3::new(blk as f32 * 0.1, 1.7, 0.0), -Vec3::Z, Vec3::Y, Vec3::new(1.0, 0.0, 0.0));
            e.render_into(&mut buf);
        }
        best = best.min(t0.elapsed().as_secs_f64());
    }
    let el = best;
    let rtf = secs as f64 / el;
    let st = e.stats();
    println!("PERF: rendered {secs} s in {:.3} s = {:.0}x real time; {:.2}% of one core; mixed voices (last block) {}; max callback {:.3} ms", el, rtf, 100.0 / rtf, st.mixed_voices, st.callback_ms_max);
    assert!(st.active_voices >= 40);
    assert!(rtf >= 12.0, "real-time factor {rtf:.1}x (regression floor 12x; design target 50x, see report)");
}
