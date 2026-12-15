//! audio_offline: render 2 seconds of a looping tone through the offline audio engine, write a WAV, report peak/RMS.

use nocturne_audio::analysis::report;
use nocturne_audio::synth::osc::{Osc, Wave};
use nocturne_audio::{write_wav, AudioEngine, Bus, PlayParams, SoundBuffer};

pub const DEFAULT_WAV: &str = "/data/kestrel-scratch/w4-W4/audio_offline.wav";

pub struct AudioOfflineResult {
    pub path: String,
    pub sample_rate: u32,
    pub frames: u64,
    pub seconds: f32,
    pub peak: f32,
    pub rms: f32,
    pub clipped: usize,
    pub wav_bytes: u64,
}

/// Synthesise a 440 Hz mono loop, play it at gain 0.5 for 2 s offline, and dump the stereo result to a WAV.
pub fn run(path: &str) -> Result<AudioOfflineResult, String> {
    let sample_rate = 48_000u32;
    let mut engine = AudioEngine::offline(sample_rate);

    // 0.25 s of a 440 Hz sine is exactly 110 cycles, so looping it has no discontinuity.
    let mut osc = Osc::new(Wave::Sine, sample_rate as f32);
    let tone: Vec<f32> = (0..(sample_rate / 4)).map(|_| osc.tick(440.0) * 0.8).collect();
    let id = engine.register(SoundBuffer::mono(sample_rate, tone));
    engine.play(id, PlayParams::on(Bus::Sfx).with_gain(0.5).looping());

    let frames = sample_rate as usize * 2;
    let samples = engine.render(frames);
    if samples.len() != frames * 2 {
        return Err(format!("render returned {} samples, expected {}", samples.len(), frames * 2));
    }

    write_wav(path, sample_rate, 2, &samples).map_err(|e| format!("write {path}: {e}"))?;
    let r = report(&samples, 2, sample_rate as f32);
    if !r.peak.is_finite() || r.peak <= 0.0 {
        return Err(format!("silent or non-finite output, peak {}", r.peak));
    }
    if r.nan_count > 0 {
        return Err(format!("{} non-finite samples in output", r.nan_count));
    }
    let wav_bytes = std::fs::metadata(path).map_err(|e| format!("stat {path}: {e}"))?.len();
    Ok(AudioOfflineResult {
        path: path.to_string(),
        sample_rate,
        frames: frames as u64,
        seconds: frames as f32 / sample_rate as f32,
        peak: r.peak,
        rms: r.rms,
        clipped: r.clipped,
        wav_bytes,
    })
}

impl AudioOfflineResult {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"sample\":\"audio_offline\",\"path\":\"{}\",\"sample_rate\":{},\"frames\":{},\"seconds\":{:.3},\"peak\":{:.4},\"rms\":{:.4},\"clipped\":{},\"wav_bytes\":{}}}",
            crate::json_escape(&self.path),
            self.sample_rate,
            self.frames,
            self.seconds,
            self.peak,
            self.rms,
            self.clipped,
            self.wav_bytes
        )
    }
}
