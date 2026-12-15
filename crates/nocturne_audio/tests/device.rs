//! Device smoke test: open the default output with the callback running but SILENCE written to the
//! hardware, wait ~0.5 s, check the callback ran, close. Never plays audible sound.
//! Ignored by default because CI-like sandboxes may have no sound server; run with `-- --ignored`.

use nocturne_audio::*;

#[test]
#[ignore]
fn start_with_silence_runs_the_callback_and_drops_cleanly() {
    let mut e = AudioEngine::start_with(StartOptions { mute: true, ..Default::default() });
    println!("backend {:?} device {:?} rate {}", e.backend(), e.device_name(), e.sample_rate());
    e.music().set_intensity(0.5);
    std::thread::sleep(std::time::Duration::from_millis(500));
    let st = e.stats();
    println!("callbacks in ~0.5 s: {}, frames rendered {}", st.callbacks, st.frames_rendered);
    assert!(st.callbacks >= 3, "callback should have run several times");
    assert!(st.frames_rendered as f32 > 0.2 * e.sample_rate() as f32);
    drop(e);
}

#[test]
fn null_device_fallback_never_panics_and_keeps_working() {
    let mut e = AudioEngine::start_with(StartOptions { force_null: true, ..Default::default() });
    assert_eq!(e.backend(), Backend::Null);
    let id = e.register(SoundBuffer::mono(e.sample_rate(), vec![0.1; 4800]));
    e.play(id, PlayParams::default());
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(e.stats().callbacks >= 3);
    drop(e);
}
