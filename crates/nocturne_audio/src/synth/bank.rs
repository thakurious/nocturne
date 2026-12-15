//! `SoundKind`, per-kind metadata (variants, bus, loudness target) and `SoundBank`, which synthesises
//! every sound at startup (multi-threaded, capped) and registers it with an engine.

use super::sounds;
use crate::engine::AudioEngine;
use crate::types::*;
use nocturne_core::SurfaceKind;
use std::collections::HashMap;
// W4-W5
use crate::resample::resample;
use crate::wav::read_wav;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SoundKind {
    RifleShot,
    ShotgunShot,
    LauncherThump,
    /// A blast at the listener: crack, body and rumble.
    ExplosionClose,
    /// The same blast past about 150 m: the crack is gone and what remains is a low, slow rumble.
    ExplosionFar,
    GravGrab,
    GravThrow,
    GravHumLoop,
    DryFire,
    Reload,
    Impact(SurfaceKind),
    BulletWhiz,
    Footstep(SurfaceKind),
    Jump,
    Land(SurfaceKind),
    Slide,
    DroneHumLoop,
    DroneAlert,
    DroneShot,
    DroneDeath,
    WalkerStep,
    WalkerServo,
    WalkerAlert,
    TurretScanLoop,
    TurretShot,
    PropCollide(SurfaceKind),
    CrateBreak,
    UiClick,
    UiOpen,
    UiDeny,
    Spawn,
    Pickup,
    Hurt,
    ShieldBreak,
    ShieldRecharge,
    WindLoop,
    RangeHumLoop,
    Hitmarker,
    Kill,
}

impl SoundKind {
    /// Every kind, with every SurfaceKind expanded.
    pub fn all() -> Vec<SoundKind> {
        use SoundKind::*;
        let mut v = vec![RifleShot, ShotgunShot, LauncherThump, ExplosionClose, ExplosionFar, GravGrab, GravThrow, GravHumLoop, DryFire, Reload];
        v.extend(SurfaceKind::ALL.iter().map(|&s| Impact(s)));
        v.extend([BulletWhiz]);
        v.extend(SurfaceKind::ALL.iter().map(|&s| Footstep(s)));
        v.extend([Jump]);
        v.extend(SurfaceKind::ALL.iter().map(|&s| Land(s)));
        v.extend([
            Slide, DroneHumLoop, DroneAlert, DroneShot, DroneDeath, WalkerStep, WalkerServo, WalkerAlert, TurretScanLoop, TurretShot,
        ]);
        v.extend(SurfaceKind::ALL.iter().map(|&s| PropCollide(s)));
        v.extend([CrateBreak, UiClick, UiOpen, UiDeny, Spawn, Pickup, Hurt, ShieldBreak, ShieldRecharge, WindLoop, RangeHumLoop, Hitmarker, Kill]);
        v
    }

    pub fn is_loop(self) -> bool {
        matches!(self, SoundKind::GravHumLoop | SoundKind::DroneHumLoop | SoundKind::TurretScanLoop | SoundKind::WindLoop | SoundKind::RangeHumLoop)
    }

    /// Number of seeded variants generated for this kind.
    pub fn variants(self) -> u32 {
        use SoundKind::*;
        match self {
            WindLoop => 2,
            RangeHumLoop | GravHumLoop | TurretScanLoop => 1,
            DroneHumLoop => 2,
            Footstep(_) | Impact(_) => 4,
            UiClick | UiOpen | UiDeny | Pickup | Spawn | ShieldRecharge | Reload | Slide => 2,
            ExplosionClose | ExplosionFar | RifleShot | ShotgunShot | Hitmarker | WalkerStep | Land(_) | PropCollide(_) | DroneShot | TurretShot => 4,
            _ => 3,
        }
    }

    pub fn default_bus(self) -> Bus {
        use SoundKind::*;
        match self {
            RifleShot | ShotgunShot | LauncherThump | ExplosionClose | ExplosionFar | DroneShot | TurretShot | GravThrow | GravGrab | DryFire | Reload => Bus::Weapons,
            WindLoop | RangeHumLoop | DroneHumLoop | TurretScanLoop | GravHumLoop => Bus::Ambience,
            UiClick | UiOpen | UiDeny | Pickup | Hitmarker | Kill | Hurt | ShieldBreak | ShieldRecharge => Bus::Ui,
            _ => Bus::Sfx,
        }
    }

    /// Intended perceived loudness of the sound (see `synth::loudness::loudness_db`), in dBFS-ish.
    /// This is the normalisation target; per-kind trims live here, so the whole bank sits in a known band.
    pub fn target_db(self) -> f32 {
        use SoundKind::*;
        match self {
            ExplosionClose => -13.0,
            ExplosionFar => -16.0,
            ShotgunShot => -14.0,
            RifleShot | LauncherThump => -16.0,
            TurretShot | DroneShot => -19.0,
            PropCollide(_) | CrateBreak | DroneDeath | ShieldBreak => -20.0,
            Impact(_) | GravThrow | GravGrab | Reload | Hurt => -22.0,
            Footstep(_) | WalkerStep | Jump => -27.0,
            Land(_) | Slide => -24.0,
            BulletWhiz | DryFire | WalkerServo | WalkerAlert | DroneAlert | Spawn => -24.0,
            Hitmarker | Kill | Pickup | UiClick | UiOpen | UiDeny | ShieldRecharge => -25.0,
            WindLoop => -32.0,
            RangeHumLoop => -34.0,
            DroneHumLoop | TurretScanLoop => -29.0,
            GravHumLoop => -30.0,
        }
    }

    pub fn index(self) -> usize {
        Self::all().iter().position(|k| *k == self).unwrap_or(0)
    }

    pub fn name(self) -> String {
        format!("{self:?}").replace('(', "_").replace(')', "")
    }
}

/// Timing and size of the last bank generation.
#[derive(Clone, Copy, Debug, Default)]
pub struct BankStats {
    pub seconds: f32,
    pub threads: usize,
    pub buffers: usize,
    pub audio_seconds: f32,
    pub memory_mb: f32,
}

pub struct SoundBank {
    ids: HashMap<SoundKind, Vec<SoundId>>,
    pub stats: BankStats,
}

/// Worker count: min(available cores, NOCTURNE_MAX_THREADS (default cap 4 when unset)).
pub fn worker_threads() -> usize {
    let avail = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let cap = std::env::var("NOCTURNE_MAX_THREADS").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(4).max(1);
    avail.min(cap)
}

/// Synthesise every (kind, variant) buffer, in parallel. Deterministic: independent of thread count.
pub fn generate_all(sample_rate: u32, seed: u64) -> Vec<(SoundKind, u32, SoundBuffer)> {
    let mut tasks: Vec<(SoundKind, u32)> = Vec::new();
    for k in SoundKind::all() {
        for v in 0..k.variants() {
            tasks.push((k, v));
        }
    }
    // longest jobs first for balance
    let cost = |k: SoundKind| match k {
        SoundKind::WindLoop => 10,
        SoundKind::ExplosionClose | SoundKind::ExplosionFar => 8,
        SoundKind::RangeHumLoop | SoundKind::DroneHumLoop => 5,
        _ => 1,
    };
    let mut order: Vec<usize> = (0..tasks.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(cost(tasks[i].0)));
    let threads = worker_threads();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<(usize, SoundBuffer)>> = std::sync::Mutex::new(Vec::with_capacity(tasks.len()));
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if j >= order.len() {
                    break;
                }
                let i = order[j];
                let (k, v) = tasks[i];
                let buf = sounds::render(k, v, seed, sample_rate);
                results.lock().unwrap().push((i, buf));
            });
        }
    });
    let mut res = results.into_inner().unwrap();
    res.sort_by_key(|r| r.0);
    res.into_iter().map(|(i, b)| (tasks[i].0, tasks[i].1, b)).collect()
}

impl SoundBank {
    /// Build and register the whole bank (call once at startup).
    pub fn generate(engine: &mut AudioEngine, seed: u64) -> Self {
        let t0 = std::time::Instant::now();
        let all = generate_all(engine.sample_rate(), seed);
        let mut ids: HashMap<SoundKind, Vec<SoundId>> = HashMap::new();
        let (mut audio_s, mut mem) = (0.0, 0.0);
        let n = all.len();
        for (k, _v, buf) in all {
            audio_s += buf.duration_s();
            mem += buf.samples.len() as f32 * 4.0;
            ids.entry(k).or_default().push(engine.register(buf));
        }
        let stats = BankStats {
            seconds: t0.elapsed().as_secs_f32(),
            threads: worker_threads(),
            buffers: n,
            audio_seconds: audio_s,
            memory_mb: mem / 1e6,
        };
        Self { ids, stats }
    }

    /// Sound for `kind`; `variant` wraps around the available variants.
    pub fn id(&self, kind: SoundKind, variant: u32) -> SoundId {
        let v = &self.ids[&kind];
        v[variant as usize % v.len()]
    }

    pub fn variant_count(&self, kind: SoundKind) -> u32 {
        self.ids.get(&kind).map_or(0, |v| v.len() as u32)
    }

    /// Convenience: PlayParams with the kind's default bus and loop flag.
    pub fn params(&self, kind: SoundKind) -> PlayParams {
        PlayParams { bus: kind.default_bus(), looped: kind.is_loop(), ..Default::default() }
    }
}

// W4-W5: exact filename stem for a kind, e.g. RifleShot -> "rifle_shot", Impact(Sand) -> "impact_sand".
pub fn kind_file_stem(kind: SoundKind) -> String {
    let raw = kind.name();
    let mut out = String::with_capacity(raw.len() + 4);
    for ch in raw.chars() {
        if ch.is_ascii_uppercase() {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

/// Outcome of `SoundBank::override_from_dir`: file names in each bucket.
#[derive(Clone, Debug, Default)]
pub struct OverrideReport {
    pub replaced: Vec<String>,
    pub rejected: Vec<(String, String)>,
    pub ignored: Vec<String>,
}

/// Does the end of `mono` join its start smoothly? Uses the same p99.5 / body-max criterion as
/// tests/bank.rs: the step and slope break at the wrap must not exceed what the loop body itself does.
pub fn loop_seam_ok(mono: &[f32], sample_rate: u32) -> bool {
    let n = mono.len();
    let min_len = (((sample_rate as f64) * 0.005).ceil() as usize).max(16);
    if n < min_len || n < 32 || !mono.iter().all(|x| x.is_finite()) {
        return false;
    }
    let guard = 16usize.min(n / 4).max(1);
    let mut d1 = Vec::with_capacity(n);
    let mut d2 = Vec::with_capacity(n);
    for i in 0..n {
        let prev = if i == 0 { mono[n - 1] } else { mono[i - 1] };
        let cur = mono[i];
        let next = if i + 1 < n { mono[i + 1] } else { mono[0] };
        d1.push((next - cur).abs());
        d2.push(((next - cur) - (cur - prev)).abs());
    }
    let mut body1: Vec<f32> = d1[guard..n - guard].to_vec();
    let mut body2: Vec<f32> = d2[guard..n - guard].to_vec();
    if body1.is_empty() || body2.is_empty() {
        return false;
    }
    body1.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    body2.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p995 = |s: &[f32]| s[((s.len() as f32 * 0.995) as usize).min(s.len() - 1)];
    let m1 = body1[body1.len() - 1];
    let m2 = body2[body2.len() - 1];
    let (t1, t2) = (p995(&body1), p995(&body2));
    // Window around the wrap matching tests/bank.rs: the last three and first three samples' differences.
    let wrap1 = d1[n - 3..n].iter().chain(&d1[0..2]).cloned().fold(0.0f32, f32::max);
    let wrap2 = d2[n - 3..n].iter().chain(&d2[0..3]).cloned().fold(0.0f32, f32::max);
    wrap1 <= (1.5 * t1).max(m1) + 1e-4 && wrap2 <= (2.0 * t2).max(m2) + 1e-4
}

impl SoundBank {
    // W4-W5: replace synthesised variants with WAV files named <kind_file_stem>_<variant>.wav.
    pub fn override_from_dir(&mut self, engine: &mut AudioEngine, dir: &Path) -> OverrideReport {
        let mut report = OverrideReport::default();
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return report,
            Err(e) => {
                report.rejected.push((dir.display().to_string(), format!("could not read directory: {e}")));
                return report;
            }
        };
        let mut names: Vec<String> = Vec::new();
        for ent in entries.flatten() {
            let ft = ent.file_type();
            if let Ok(ft) = ft {
                if !ft.is_file() {
                    continue;
                }
            }
            names.push(ent.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        let mut valid: HashMap<String, (SoundKind, u32)> = HashMap::new();
        for k in SoundKind::all() {
            let stem = kind_file_stem(k);
            for v in 0..k.variants() {
                valid.insert(format!("{stem}_{v}"), (k, v));
            }
        }
        let engine_sr = engine.sample_rate();
        let sr_f = engine_sr as f32;
        for name in names {
            let path = dir.join(&name);
            let is_wav = Path::new(&name)
                .extension()
                .and_then(|s| s.to_str())
                .map(|e| e.eq_ignore_ascii_case("wav"))
                .unwrap_or(false);
            if !is_wav {
                report.ignored.push(name);
                continue;
            }
            let stem = match Path::new(&name).file_stem().and_then(|s| s.to_str()) {
                Some(s) => s.to_owned(),
                None => {
                    report.ignored.push(name);
                    continue;
                }
            };
            let (kind, variant) = match valid.get(&stem) {
                Some(&kv) => kv,
                None => {
                    report.ignored.push(name);
                    continue;
                }
            };
            let wav = match read_wav(&path) {
                Ok(w) => w,
                Err(e) => {
                    report.rejected.push((name, format!("could not read WAV: {e}")));
                    continue;
                }
            };
            let ch = wav.channels as usize;
            if ch == 0 {
                report.rejected.push((name, "WAV has zero channels".into()));
                continue;
            }
            let mono: Vec<f32> = wav.samples.chunks_exact(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
            if kind.is_loop() && !loop_seam_ok(&mono, wav.sample_rate) {
                report.rejected.push((name, "loop seam does not join smoothly".into()));
                continue;
            }
            let mut samples = resample(&mono, 1, wav.sample_rate, engine_sr);
            if samples.is_empty() {
                report.rejected.push((name, "file contains no samples".into()));
                continue;
            }
            if !samples.iter().all(|x| x.is_finite()) {
                report.rejected.push((name, "file contains non-finite samples".into()));
                continue;
            }
            let l = super::loudness::loudness_db(&samples, sr_f);
            if l <= -100.0 {
                report.rejected.push((name, "file is silent".into()));
                continue;
            }
            let gain = 10f32.powf((kind.target_db() - l) / 20.0);
            for s in samples.iter_mut() {
                *s *= gain;
            }
            let id = engine.register(SoundBuffer::mono(engine_sr, samples));
            match self.ids.get_mut(&kind) {
                Some(v) if (variant as usize) < v.len() => {
                    v[variant as usize] = id;
                    report.replaced.push(name);
                }
                _ => report.ignored.push(name),
            }
        }
        report
    }
} // W4-W5
