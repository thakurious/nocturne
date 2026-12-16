//! Control-side API: `AudioEngine` (device or offline) and `MusicDirector`.
//!
//! The game thread talks to the mixer only through lock-free SPSC rings. Two constructors share the
//! same `Core`: `start()` moves it into the cpal callback (or a null-device pacing thread when no
//! device is available) and `offline()` keeps it here and runs it from `render()`.

use crate::mixer::{AudioConfig, Cmd, Core, Shared, MAX_SOUNDS};
use crate::music::MusicCmd;
use crate::propagation::{DirectPropagation, RoomAcoustics};
use crate::ring::{self, Consumer, Producer};
use crate::types::*;
use crate::voice::{Listener, SPEED_OF_SOUND};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use nocturne_core::Vec3;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Options for `AudioEngine::start_with`.
#[derive(Clone, Copy, Debug, Default)]
pub struct StartOptions {
    /// Run the device callback but write silence to the hardware (smoke tests).
    pub mute: bool,
    /// Skip the hardware and use the null device.
    pub force_null: bool,
    pub config: Option<AudioConfig>,
}

enum Runner {
    None,
    Stream(#[allow(dead_code)] Box<dyn std::any::Any>),
    Null { stop: Arc<AtomicBool>, handle: Option<std::thread::JoinHandle<()>> },
}

/// Handle to the adaptive score; obtained with `AudioEngine::music()`.
pub struct MusicDirector {
    prod: Producer<MusicCmd>,
    shared: Arc<Shared>,
    last_intensity: f32,
    enabled: bool,
}

impl MusicDirector {
    fn send(&mut self, c: MusicCmd) {
        let _ = self.prod.push(c);
    }
    /// The score is silent until `set_enabled(true)`.
    /// 0 = sparse desert drone, ~0.3 pulse bass, ~0.55 percussion, ~0.8 driving arpeggio/lead.
    /// Smoothed on the audio thread; layers change only on bar boundaries.
    pub fn set_intensity(&mut self, x: f32) {
        let x = x.clamp(0.0, 1.0);
        if (x - self.last_intensity).abs() > 0.002 || x == 0.0 || x == 1.0 {
            self.last_intensity = x;
            self.send(MusicCmd::SetIntensity(x));
        }
    }
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        self.send(MusicCmd::SetEnabled(on));
    }
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
    /// Queue a stinger; it fires on the next beat.
    pub fn stinger(&mut self, kind: StingerKind) {
        self.send(MusicCmd::Stinger(kind));
    }
    /// Regenerate the score from a new seed (takes effect at the next phrase boundary).
    pub fn reseed(&mut self, seed: u64) {
        self.send(MusicCmd::Reseed(seed));
    }
    pub fn set_tempo(&mut self, bpm: f32) {
        self.send(MusicCmd::SetTempo(bpm));
    }
    pub fn stats(&self) -> MusicStats {
        music_stats(&self.shared)
    }
}

fn music_stats(sh: &Shared) -> MusicStats {
    MusicStats {
        bar: sh.m_bar.load(Ordering::Relaxed),
        beat: sh.m_beat.load(Ordering::Relaxed),
        phrase: sh.m_phrase.load(Ordering::Relaxed),
        tempo_bpm: f32::from_bits(sh.m_tempo_bits.load(Ordering::Relaxed)),
        layer_mask: sh.m_mask.load(Ordering::Relaxed),
        layer_switch_frame: sh.m_switch_frame.load(Ordering::Relaxed),
        last_bar_frame: sh.m_bar_frame.load(Ordering::Relaxed),
        smoothed_intensity: f32::from_bits(sh.m_intensity_bits.load(Ordering::Relaxed)),
        last_stinger_frame: sh.m_sting_frame.load(Ordering::Relaxed),
    }
}

pub struct AudioEngine {
    prod: Producer<Cmd>,
    garbage: Consumer<Arc<SoundBuffer>>,
    sounds: Vec<Arc<SoundBuffer>>,
    next_vid: u32,
    listener: Listener,
    sample_rate: u32,
    shared: Arc<Shared>,
    backend: Backend,
    device_name: String,
    core: Option<Box<Core>>,
    runner: Runner,
    music: MusicDirector,
    cfg: AudioConfig,
}

fn run_callback(core: &mut Core, shared: &Shared, out: &mut [f32]) {
    let t0 = Instant::now();
    core.fill_stereo(out);
    let ns = t0.elapsed().as_nanos() as u64;
    shared.cb_ns_last.store(ns, Ordering::Relaxed);
    shared.cb_ns_max.fetch_max(ns, Ordering::Relaxed);
    shared.callbacks.fetch_add(1, Ordering::Relaxed);
}

fn build_stream<T>(dev: &cpal::Device, config: cpal::StreamConfig, mut core: Box<Core>, shared: Arc<Shared>, mute: bool) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut scratch = vec![0.0f32; 4096 * 2];
    dev.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            // `scratch` is preallocated; the callback itself never allocates.
            let frames = data.len() / channels.max(1);
            let mut done = 0;
            while done < frames {
                let n = (frames - done).min(4096);
                let buf = &mut scratch[..n * 2];
                run_callback(&mut core, &shared, buf);
                for i in 0..n {
                    let (l, r) = if mute { (0.0, 0.0) } else { (buf[i * 2], buf[i * 2 + 1]) };
                    let o = (done + i) * channels;
                    if channels == 1 {
                        data[o] = T::from_sample(0.5 * (l + r));
                    } else {
                        data[o] = T::from_sample(l);
                        data[o + 1] = T::from_sample(r);
                        for c in 2..channels {
                            data[o + c] = T::from_sample(0.0f32);
                        }
                    }
                }
                done += n;
            }
        },
        |e| eprintln!("[nocturne_audio] stream error: {e}"),
        None,
    )
}

impl AudioEngine {
    fn build(sample_rate: u32, cfg: AudioConfig, backend: Backend) -> (Self, Box<Core>) {
        let (prod, cons) = ring::channel::<Cmd>(cfg.command_capacity);
        let (mprod, mcons) = ring::channel::<MusicCmd>(1024);
        let (gprod, gcons) = ring::channel::<Arc<SoundBuffer>>(1024);
        let shared = Arc::new(Shared::default());
        let core = Core::new(sample_rate, cfg, cons, mcons, gprod, shared.clone());
        let eng = AudioEngine {
            prod,
            garbage: gcons,
            sounds: Vec::new(),
            next_vid: 1,
            listener: Listener::default(),
            sample_rate,
            shared: shared.clone(),
            backend,
            device_name: String::new(),
            core: None,
            runner: Runner::None,
            music: MusicDirector { prod: mprod, shared, last_intensity: -1.0, enabled: false },
            cfg,
        };
        (eng, core)
    }

    /// Offline engine: no device; pull audio with `render`. Runs the identical mixing code.
    pub fn offline(sample_rate: u32) -> Self {
        Self::offline_with(sample_rate, AudioConfig::default())
    }

    pub fn offline_with(sample_rate: u32, cfg: AudioConfig) -> Self {
        let (mut e, core) = Self::build(sample_rate, cfg, Backend::Offline);
        e.core = Some(core);
        e
    }

    /// Open the default output device; never panics. Falls back to a silent null device.
    pub fn start() -> Self {
        Self::start_with(StartOptions::default())
    }

    pub fn start_with(opts: StartOptions) -> Self {
        let cfg = opts.config.unwrap_or_default();
        if !opts.force_null {
            match Self::try_device(opts, cfg) {
                Ok(e) => return e,
                Err(msg) => eprintln!("[nocturne_audio] no audio device ({msg}); using null device"),
            }
        }
        let (mut e, core) = Self::build(48000, cfg, Backend::Null);
        e.device_name = "null".into();
        e.spawn_null(core);
        e
    }

    fn try_device(opts: StartOptions, cfg: AudioConfig) -> Result<Self, String> {
        let host = cpal::default_host();
        let dev = host.default_output_device().ok_or("no default output device")?;
        let sup = dev.default_output_config().map_err(|e| e.to_string())?;
        let fmt = sup.sample_format();
        let config: cpal::StreamConfig = sup.into();
        let sr = config.sample_rate;
        let (mut e, core) = Self::build(sr, cfg, Backend::Device);
        let shared = e.shared.clone();
        let mute = opts.mute;
        let stream = match fmt {
            cpal::SampleFormat::F32 => build_stream::<f32>(&dev, config, core, shared, mute),
            cpal::SampleFormat::I16 => build_stream::<i16>(&dev, config, core, shared, mute),
            cpal::SampleFormat::U16 => build_stream::<u16>(&dev, config, core, shared, mute),
            cpal::SampleFormat::I32 => build_stream::<i32>(&dev, config, core, shared, mute),
            cpal::SampleFormat::F64 => build_stream::<f64>(&dev, config, core, shared, mute),
            other => return Err(format!("unsupported sample format {other}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        e.device_name = dev.id().map(|i| i.to_string()).unwrap_or_else(|_| "device".into());
        e.runner = Runner::Stream(Box::new(stream));
        Ok(e)
    }

    fn spawn_null(&mut self, mut core: Box<Core>) {
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let shared = self.shared.clone();
        let sr = self.sample_rate as f64;
        let handle = std::thread::Builder::new()
            .name("nocturne-audio-null".into())
            .spawn(move || {
                let t0 = Instant::now();
                let mut produced: u64 = 0;
                let mut buf = vec![0.0f32; 2048 * 2];
                while !st.load(Ordering::Relaxed) {
                    let due = (t0.elapsed().as_secs_f64() * sr) as u64;
                    while produced + 512 <= due {
                        run_callback(&mut core, &shared, &mut buf[..512 * 2]);
                        produced += 512;
                    }
                    std::thread::sleep(Duration::from_millis(4));
                }
            })
            .ok();
        self.runner = Runner::Null { stop, handle };
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn backend(&self) -> Backend {
        self.backend
    }
    pub fn device_name(&self) -> &str {
        &self.device_name
    }
    pub fn config(&self) -> AudioConfig {
        self.cfg
    }

    fn drain_garbage(&mut self) {
        while self.garbage.pop().is_some() {}
    }

    fn push(&mut self, mut c: Cmd, spins: u32) {
        let mut tries = 0;
        loop {
            match self.prod.push(c) {
                Ok(()) => return,
                Err(back) => {
                    c = back;
                    if let Some(core) = self.core.as_mut() {
                        core.pump_commands();
                        self.drain_garbage();
                        continue;
                    }
                    tries += 1;
                    if tries > spins {
                        self.shared.dropped_commands.fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                    std::thread::yield_now();
                }
            }
        }
    }

    /// Offline only: pull `frames` stereo frames (interleaved) from the mixer.
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; frames * 2];
        self.render_into(&mut out);
        out
    }

    /// Offline only and allocation-free: fill an interleaved stereo slice.
    pub fn render_into(&mut self, out: &mut [f32]) {
        if let Some(core) = self.core.as_mut() {
            for chunk in out.chunks_mut(4096 * 2) {
                core.fill_stereo(chunk);
                while self.garbage.pop().is_some() {}
            }
        }
    }

    pub fn register(&mut self, buf: SoundBuffer) -> SoundId {
        let id = self.sounds.len() as u32;
        if id as usize >= MAX_SOUNDS {
            return SoundId(u32::MAX);
        }
        let a = Arc::new(buf);
        self.sounds.push(a.clone());
        self.push(Cmd::AddSound { id, data: a }, 100_000);
        SoundId(id)
    }

    pub fn sound(&self, id: SoundId) -> Option<&Arc<SoundBuffer>> {
        self.sounds.get(id.0 as usize)
    }

    pub fn play(&mut self, sound: SoundId, p: PlayParams) -> VoiceHandle {
        let vid = self.next_vid;
        self.next_vid = self.next_vid.wrapping_add(1).max(1);
        self.push(Cmd::Play { vid, sound: sound.0, p }, 50);
        self.drain_garbage();
        VoiceHandle(vid)
    }

    /// Like `play`, but delays the start by distance / speed of sound (distant explosions arrive late).
    pub fn play_propagated(&mut self, sound: SoundId, mut p: PlayParams) -> VoiceHandle {
        if let Some(s) = p.spatial {
            p.start_delay_s += (s.pos - self.listener.pos).length() / SPEED_OF_SOUND;
        }
        self.play(sound, p)
    }

    pub fn stop(&mut self, v: VoiceHandle, fade_s: f32) {
        self.push(Cmd::Stop { vid: v.0, fade_s }, 50);
    }

    pub fn stop_all(&mut self, bus: Option<Bus>, fade_s: f32) {
        self.push(Cmd::StopAll { bus, fade_s }, 50);
    }

    pub fn set_voice(&mut self, v: VoiceHandle, update: VoiceUpdate) {
        self.push(Cmd::Update { vid: v.0, u: update }, 0);
    }

    pub fn set_listener(&mut self, pos: Vec3, forward: Vec3, up: Vec3, vel: Vec3) {
        self.listener = Listener::new(pos, forward, up, vel);
        let l = self.listener;
        self.push(Cmd::Listener(l), 0);
    }

    pub fn set_bus_gain(&mut self, bus: Bus, gain: f32, fade_s: f32) {
        self.push(Cmd::BusGain { bus, gain, fade_s }, 50);
    }

    pub fn set_environment(&mut self, env: AcousticEnv) {
        self.push(Cmd::Env(env), 50);
    }

    /// Current listener pose last passed to `set_listener`.
    pub fn listener(&self) -> Listener {
        self.listener
    }

    /// Push a geometric-propagation result for one spatial voice (occlusion, low-pass cutoff,
    /// apparent doorway position). Runs entirely through the lock-free command ring.
    pub fn set_voice_propagation(&mut self, v: VoiceHandle, p: &DirectPropagation) {
        self.push(
            Cmd::VoicePropagation {
                vid: v.0,
                occlusion: p.occlusion_factor,
                lowpass_hz: Some(p.lowpass_hz),
                apparent_pos: Some(p.apparent_pos),
                reverb_send: None,
            },
            0,
        );
    }

    /// Push a listener room-acoustics probe result: dynamically adapts reverb decay, damping and
    /// wet level (and the open/room crossfade via `enclosure`).
    pub fn set_room_acoustics(&mut self, room: &RoomAcoustics) {
        self.push(
            Cmd::ReverbRoom { decay_s: room.rt60_s, damping: room.damping(), wet_scale: room.reverb_send_scale },
            50,
        );
        self.push(
            Cmd::Env(AcousticEnv {
                enclosed: room.enclosure.clamp(0.0, 1.0),
                reverb_time_s: room.rt60_s.clamp(0.2, 8.0),
                reverb_level: 1.0,
            }),
            50,
        );
    }

    pub fn set_time_scale(&mut self, scale: f32) {
        self.push(Cmd::TimeScale(scale), 50);
    }

    pub fn music(&mut self) -> &mut MusicDirector {
        &mut self.music
    }

    pub fn stats(&self) -> AudioStats {
        let s = &self.shared;
        let peak = f32::from_bits(s.peak_bits.swap(0, Ordering::Relaxed));
        AudioStats {
            active_voices: s.active.load(Ordering::Relaxed),
            virtual_voices: s.virtual_.load(Ordering::Relaxed),
            mixed_voices: s.mixed.load(Ordering::Relaxed),
            max_real_voices: self.cfg.max_real_voices as u32,
            peak,
            clipped: s.clipped.load(Ordering::Relaxed),
            limited_samples: s.limited.load(Ordering::Relaxed),
            callback_ms: s.cb_ns_last.load(Ordering::Relaxed) as f32 / 1e6,
            callback_ms_max: s.cb_ns_max.load(Ordering::Relaxed) as f32 / 1e6,
            callbacks: s.callbacks.load(Ordering::Relaxed),
            frames_rendered: s.frames.load(Ordering::Relaxed),
            dropped_commands: s.dropped_commands.load(Ordering::Relaxed),
            sample_rate: self.sample_rate,
            backend: self.backend,
            music: music_stats(s),
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        if let Runner::Null { stop, handle } = &mut self.runner {
            stop.store(true, Ordering::Relaxed);
            if let Some(h) = handle.take() {
                let _ = h.join();
            }
        }
        // Stream (if any) is dropped with `self.runner`, stopping the callback.
    }
}
