//! Real-time safety: the callback path (Core::fill_stereo through AudioEngine::render_into) must not
//! allocate or free memory. A counting global allocator with a thread-local arm flag asserts it.

mod common;
use common::*;
use nocturne_audio::*;
use nocturne_core::Vec3;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if ARMED.with(|a| a.get()) {
            ALLOCS.fetch_add(1, Ordering::SeqCst);
        }
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if ARMED.with(|a| a.get()) {
            ALLOCS.fetch_add(1, Ordering::SeqCst);
        }
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if ARMED.with(|a| a.get()) {
            ALLOCS.fetch_add(1, Ordering::SeqCst);
        }
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static A: Counting = Counting;
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn callback_path_never_allocates() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut e = AudioEngine::offline(SR);
    e.set_listener(Vec3::new(1.0, 2.0, 3.0), -Vec3::Z, Vec3::Y, Vec3::new(2.0, 0.0, 1.0));
    let snd = e.register(noise(1.5, 0.3, 1));
    let tone = e.register(sine_loop(220.0, 1.0, 0.3));
    e.set_environment(AcousticEnv::bunker());
    e.music().set_enabled(true);
    e.music().set_intensity(1.0);
    e.music().stinger(StingerKind::PlayerDeath);
    let mut hs = Vec::new();
    for i in 0..400 {
        let p = PlayParams::default().at(Vec3::new((i % 20) as f32 - 10.0, 0.0, -(i as f32) * 0.2));
        hs.push(e.play(if i % 3 == 0 { tone } else { snd }, PlayParams { looped: i % 3 == 0, reverb_send: 0.2, occlusion: (i % 5) as f32 * 0.2, ..p }));
    }
    for (i, h) in hs.iter().enumerate().take(100) {
        e.set_voice(*h, VoiceUpdate::pos_vel(Vec3::new(i as f32, 0.0, -5.0), Vec3::new(5.0, 0.0, 0.0)));
        if i % 7 == 0 {
            e.stop(*h, 0.05);
        }
    }
    e.set_time_scale(0.6);
    e.set_bus_gain(Bus::Sfx, 0.5, 0.2);
    e.render(1000); // warm-up (first touch of lazily-initialised statics, if any)
    // queue more work that executes INSIDE the guarded region
    for i in 0..50 {
        e.play(snd, PlayParams::default().at(Vec3::new(i as f32, 0.0, -3.0)));
    }
    e.set_time_scale(1.0);
    e.music().stinger(StingerKind::KillStreak);
    let mut out = vec![0.0f32; 96000 * 2];
    ARMED.with(|a| a.set(true));
    ALLOCS.store(0, Ordering::SeqCst);
    e.render_into(&mut out);
    ARMED.with(|a| a.set(false));
    let n = ALLOCS.load(Ordering::SeqCst);
    assert_eq!(n, 0, "{n} allocator calls on the audio path");
    assert!(out.iter().any(|x| x.abs() > 0.01));
    let st = e.stats();
    assert!(st.active_voices <= 48);
}

#[test]
fn allocation_guard_detects_allocations() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // positive control: the guard must see an allocation made while armed
    ARMED.with(|a| a.set(true));
    ALLOCS.store(0, Ordering::SeqCst);
    let v = std::hint::black_box(vec![1u8; 64]);
    ARMED.with(|a| a.set(false));
    assert!(ALLOCS.load(Ordering::SeqCst) >= 1);
    drop(v);
}
