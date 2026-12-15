//! Adaptive procedural score: dark minor-key synth music generated live on the audio thread.
//!
//! Design choice (live synthesis vs pre-rendered stems): voices are synthesised per sample from a
//! small fixed set of oscillators. That makes layer entries exactly sample-accurate on bar boundaries,
//! needs no stem memory (stems for 8-bar phrases x layers x variants would be ~80 MB), and gives
//! effectively endless variation: every 8-bar phrase is planned from the seed and the phrase index
//! (chord progression, bass/drum/arp patterns, lead motif, fills), so it never repeats as a 2-bar loop.
//! Cost is roughly 1% of a core. Everything is preallocated; no allocation in `render`.
//!
//! Clock and scheduling follow the kira guide: a tempo clock that counts musical ticks on the audio
//! thread (here 16th notes); the fractional carry is avoided by computing each tick's frame as
//! `base + round(n * tick_len)` in f64 (no drift over hours), and cues quantised to a boundary (stingers
//! to the next beat, layer changes to the next bar) are held until the clock reaches it.

use crate::synth::filter::Svf;
use crate::synth::noise::{Pink, White};
use crate::synth::osc::{fast_sin, Osc, Wave};
use crate::types::*;
use nocturne_core::Rng;
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug)]
pub enum MusicCmd {
    SetIntensity(f32),
    SetEnabled(bool),
    Stinger(StingerKind),
    Reseed(u64),
    SetTempo(f32),
}

const STEPS: u64 = 16;
const BARS_PER_PHRASE: u64 = 8;
const LAYER_THR: [f32; 4] = [0.0, 0.30, 0.55, 0.80];
const HYST: f32 = 0.07;

fn midi_hz(m: f32) -> f32 {
    440.0 * 2f32.powf((m - 69.0) / 12.0)
}

#[derive(Clone, Copy, Default)]
struct Chord {
    root: i32,
    minor: bool,
}

#[derive(Clone, Copy)]
struct Plan {
    chords: [Chord; 8],
    bass_pat: [u8; 8],
    drum_pat: u8,
    arp_pat: [u8; 8],
    lead: [[i8; 4]; 8], // scale degree per quarter, -100 = rest
    fill_bar: u8,       // bar in phrase carrying a fill
    drop_bar0: bool,    // first bar drops kick for tension
}

const PROG: [[i32; 8]; 6] = [
    [0, 0, 8, 8, 5, 5, 10, 7],
    [0, 0, 0, 0, 8, 8, 10, 10],
    [0, 3, 8, 10, 0, 3, 5, 7],
    [0, 0, 1, 1, 0, 0, 10, 8],
    [0, 8, 3, 10, 0, 8, 5, 7],
    [0, 0, 5, 5, 8, 8, 7, 7],
];

fn offset_is_minor(o: i32) -> bool {
    matches!(o, 0 | 5 | 7)
}

const BASS: [[u8; 16]; 5] = [
    [1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 2, 1],
    [1, 0, 0, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 1, 0, 3],
    [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 3, 0],
    [1, 1, 0, 1, 0, 1, 0, 0, 1, 1, 0, 1, 0, 2, 0, 0],
    [1, 0, 1, 1, 0, 1, 0, 1, 1, 0, 1, 1, 0, 1, 5, 0],
];
// drums: kick, snare, hat velocities per 16th
const KICK: [[u8; 16]; 3] = [
    [3, 0, 0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0],
    [3, 0, 0, 2, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 2, 0],
    [3, 0, 0, 0, 3, 0, 0, 0, 3, 0, 0, 0, 3, 0, 0, 0],
];
const SNARE: [[u8; 16]; 3] = [
    [0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 1],
    [0, 0, 0, 0, 3, 0, 0, 1, 0, 0, 0, 0, 3, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0],
];
const HAT: [[u8; 16]; 3] = [
    [2, 0, 1, 0, 2, 0, 1, 0, 2, 0, 1, 0, 2, 0, 1, 1],
    [2, 1, 1, 1, 2, 1, 1, 1, 2, 1, 1, 1, 2, 1, 2, 1],
    [0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 3, 0],
];
// arp ladders: indices into an 8-note chord ladder, 255 = rest
const ARP: [[u8; 16]; 4] = [
    [0, 2, 4, 2, 5, 4, 2, 4, 0, 2, 4, 2, 6, 5, 4, 2],
    [0, 255, 3, 255, 4, 255, 3, 255, 0, 255, 3, 255, 5, 4, 3, 2],
    [7, 4, 2, 4, 6, 4, 2, 4, 5, 3, 1, 3, 4, 2, 1, 0],
    [0, 1, 2, 3, 4, 3, 2, 1, 0, 2, 4, 6, 4, 2, 1, 0],
];
const PENT: [i32; 6] = [0, 3, 5, 7, 10, 12];

impl Plan {
    fn generate(seed: u64, phrase: u64, prev_prog: &mut usize, tonic: i32) -> Plan {
        let mut r = Rng::new(seed ^ phrase.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xBADC0FFEE);
        let prog = if phrase == 0 {
            0
        } else {
            let mut p = r.index(PROG.len());
            if p == *prev_prog {
                p = (p + 1 + r.index(PROG.len() - 1)) % PROG.len();
            }
            p
        };
        *prev_prog = prog;
        let mut chords = [Chord::default(); 8];
        for b in 0..8 {
            let o = PROG[prog][b];
            chords[b] = Chord { root: tonic + o, minor: offset_is_minor(o) };
        }
        let base_bass = r.index(BASS.len()) as u8;
        let mut bass_pat = [0u8; 8];
        let mut arp_pat = [0u8; 8];
        let arp_a = r.index(ARP.len()) as u8;
        let arp_b = (arp_a + 1 + r.index(ARP.len() - 1) as u8) % ARP.len() as u8;
        for b in 0..8 {
            bass_pat[b] = if r.chance(0.25) { r.index(BASS.len()) as u8 } else { base_bass };
            arp_pat[b] = if b % 4 < 2 { arp_a } else if r.chance(0.8) { arp_b } else { arp_a };
        }
        let mut lead = [[-100i8; 4]; 8];
        let mut deg: i32 = 2 + r.index(3) as i32;
        for b in 4..8 {
            for q in 0..4 {
                if r.chance(0.28) {
                    continue;
                }
                let step = r.range_u32(0, 3) as i32 - 1;
                deg = (deg + step).clamp(0, 5);
                lead[b][q] = deg as i8;
            }
        }
        // resolve phrase: last quarter holds the root-ish note
        lead[7][3] = 0;
        Plan {
            chords,
            bass_pat,
            drum_pat: r.index(3) as u8,
            arp_pat,
            lead,
            fill_bar: 7,
            drop_bar0: r.chance(0.35),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct StingNote {
    active: bool,
    start: u64,
    freq: f32,
    f_end: f32,
    dur: f32,
    amp: f32,
    ph: f32,
    kind: u8, // 0 saw, 1 sine-bell, 2 noise
    t: f32,
}

struct Pad {
    osc: [[Osc; 8]; 2],
    freq: [[f32; 4]; 2],
    amp: [f32; 2],
    amp_t: [f32; 2],
    filt: [[Svf; 2]; 2],
    active: usize,
}

pub struct MusicEngine {
    sr: f32,
    seed: u64,
    seed_pending: Option<u64>,
    tonic: i32,
    bpm: f32,
    bpm_pending: Option<f32>,
    tick_len: f64,
    base_frame: u64,
    base_tick: u64,
    tick: u64,
    next_tick_frame: u64,
    started: bool,
    plan: Plan,
    prev_prog: usize,
    // control
    enabled: bool,
    master: f32,
    intensity_t: f32,
    intensity: f32,
    mask: u32,
    lg: [f32; 4],
    stinger_q: [Option<StingerKind>; 4],
    death_duck: f32,
    // voices
    pad: Pad,
    sub_ph: f32,
    sub_f: f32,
    breath: Pink,
    breath_f: Svf,
    lfo_t: f32,
    lfo_c: [f32; 4],
    bass: BassV,
    kick: KickV,
    snare: SnareV,
    hat: HatV,
    clank: ClankV,
    arp: ArpV,
    lead: LeadV,
    echo: Echo,
    sting: [StingNote; 12],
    noise: White,
    stats: MusicStats,
    frames_total: u64,
}

struct BassV {
    saw: Osc,
    sq: Osc,
    sub: f32,
    freq: f32,
    env: f32,
    fenv: f32,
    f: Svf,
}
struct KickV {
    ph: f32,
    t: f32,
    amp: f32,
    on: bool,
}
struct SnareV {
    env: f32,
    tone: f32,
    ph: f32,
    f: Svf,
    clap: f32,
}
struct HatV {
    env: f32,
    decay: f32,
    z: f32,
    pan: f32,
}
struct ClankV {
    env: f32,
    p1: f32,
    p2: f32,
}
struct ArpV {
    saw: Osc,
    pulse: Osc,
    freq: f32,
    env: f32,
    fenv: f32,
    f: Svf,
    vel: f32,
}
struct LeadV {
    saw: Osc,
    sq: Osc,
    freq_t: f32,
    freq: f32,
    gate: bool,
    env: f32,
    f: Svf,
    vib_t: f32,
}
struct Echo {
    l: Vec<f32>,
    r: Vec<f32>,
    w: usize,
    mask: usize,
    delay: f32,
    lp_l: f32,
    lp_r: f32,
}

impl MusicEngine {
    pub fn new(sr: f32, seed: u64) -> Self {
        let mut e = Self::blank(sr, seed);
        e.init_seed(seed);
        e
    }

    fn blank(sr: f32, seed: u64) -> Self {
        let mk_osc = || Osc::new(Wave::Saw, sr);
        let pad = Pad {
            osc: [
                [mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc()],
                [mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc(), mk_osc()],
            ],
            freq: [[110.0; 4]; 2],
            amp: [0.0; 2],
            amp_t: [0.0; 2],
            filt: [[Svf::new(sr), Svf::new(sr)], [Svf::new(sr), Svf::new(sr)]],
            active: 0,
        };
        let cap = ((sr * 1.6) as usize).next_power_of_two();
        MusicEngine {
            sr,
            seed,
            seed_pending: None,
            tonic: 38,
            bpm: 104.0,
            bpm_pending: None,
            tick_len: 0.0,
            base_frame: 0,
            base_tick: 0,
            tick: 0,
            next_tick_frame: 0,
            started: false,
            plan: Plan {
                chords: [Chord::default(); 8],
                bass_pat: [0; 8],
                drum_pat: 0,
                arp_pat: [0; 8],
                lead: [[-100; 4]; 8],
                fill_bar: 7,
                drop_bar0: false,
            },
            prev_prog: 99,
            enabled: false, // the game turns the score on with set_enabled(true)
            master: 0.0,
            intensity_t: 0.0,
            intensity: 0.0,
            mask: 1,
            lg: [1.0, 0.0, 0.0, 0.0],
            stinger_q: [None; 4],
            death_duck: 1.0,
            pad,
            sub_ph: 0.0,
            sub_f: 36.0,
            breath: Pink::new(7),
            breath_f: Svf::new(sr),
            lfo_t: 0.0,
            lfo_c: [0.0; 4],
            bass: BassV { saw: Osc::new(Wave::Saw, sr), sq: Osc::new(Wave::Square, sr), sub: 0.0, freq: 55.0, env: 0.0, fenv: 0.0, f: Svf::new(sr) },
            kick: KickV { ph: 0.0, t: 1.0, amp: 0.0, on: false },
            snare: SnareV { env: 0.0, tone: 0.0, ph: 0.0, f: { let mut f = Svf::new(sr); f.set(1900.0, 0.9); f }, clap: 0.0 },
            hat: HatV { env: 0.0, decay: 0.99, z: 0.0, pan: 0.0 },
            clank: ClankV { env: 0.0, p1: 0.0, p2: 0.0 },
            arp: ArpV { saw: Osc::new(Wave::Saw, sr), pulse: Osc::new(Wave::Square, sr), freq: 220.0, env: 0.0, fenv: 0.0, f: Svf::new(sr), vel: 1.0 },
            lead: LeadV { saw: Osc::new(Wave::Saw, sr), sq: Osc::new(Wave::Square, sr), freq_t: 220.0, freq: 220.0, gate: false, env: 0.0, f: Svf::new(sr), vib_t: 0.0 },
            echo: Echo { l: vec![0.0; cap], r: vec![0.0; cap], w: 0, mask: cap - 1, delay: 0.0, lp_l: 0.0, lp_r: 0.0 },
            sting: [StingNote::default(); 12],
            noise: White::new(seed ^ 0x5151),
            stats: MusicStats::default(),
            frames_total: 0,
        }
    }

    fn init_seed(&mut self, seed: u64) {
        let mut r = Rng::new(seed ^ 0x6D75_7369_63);
        self.seed = seed;
        self.tonic = 36 + r.range_u32(0, 5) as i32; // C2..E2
        self.bpm = 100.0 + r.range_u32(0, 11) as f32; // 100..110
        self.tick_len = self.sr as f64 * 60.0 / (self.bpm as f64 * 4.0);
        self.prev_prog = 99;
        self.plan = Plan::generate(seed, 0, &mut self.prev_prog, self.tonic);
        self.noise = White::new(seed ^ 0x5151);
        self.stats.tempo_bpm = self.bpm;
        self.update_echo_delay();
    }

    fn update_echo_delay(&mut self) {
        self.echo.delay = (self.tick_len * 3.0) as f32; // dotted eighth
    }

    pub fn apply(&mut self, c: MusicCmd) {
        match c {
            MusicCmd::SetIntensity(x) => self.intensity_t = x.clamp(0.0, 1.0),
            MusicCmd::SetEnabled(b) => self.enabled = b,
            MusicCmd::Stinger(k) => {
                for s in self.stinger_q.iter_mut() {
                    if s.is_none() {
                        *s = Some(k);
                        break;
                    }
                }
            }
            MusicCmd::Reseed(s) => self.seed_pending = Some(s),
            MusicCmd::SetTempo(b) => self.bpm_pending = Some(b.clamp(60.0, 160.0)),
        }
    }

    pub fn stats(&self) -> MusicStats {
        self.stats
    }

    fn tick_frame(&self, n: u64) -> u64 {
        self.base_frame + ((n - self.base_tick) as f64 * self.tick_len).round() as u64
    }

    fn chord_notes(&self, c: Chord) -> [i32; 4] {
        let third = if c.minor { 3 } else { 4 };
        [c.root + 12, c.root + 12 + third, c.root + 19, c.root + 22]
    }

    fn chord_ladder(&self, c: Chord) -> [i32; 8] {
        let third = if c.minor { 3 } else { 4 };
        let b = c.root + 24;
        [b, b + third, b + 7, b + 10, b + 12, b + 12 + third, b + 19, b + 22]
    }

    fn on_bar_start(&mut self, bar: u64, frame: u64) {
        let bip = (bar % BARS_PER_PHRASE) as usize;
        if bip == 0 {
            if let Some(s) = self.seed_pending.take() {
                self.init_seed(s);
                // keep the running clock; only the plan/key change
            }
            let phrase = bar / BARS_PER_PHRASE;
            self.plan = Plan::generate(self.seed, phrase, &mut self.prev_prog, self.tonic);
        }
        if let Some(b) = self.bpm_pending.take() {
            self.bpm = b;
            self.base_frame = frame;
            self.base_tick = self.tick;
            self.tick_len = self.sr as f64 * 60.0 / (b as f64 * 4.0);
            self.update_echo_delay();
            self.stats.tempo_bpm = b;
        }
        // layers: evaluated only on bar boundaries, with hysteresis; at most ONE layer enters or leaves
        // per bar so the arrangement builds and recedes one step at a time.
        let mut mask = self.mask;
        let mut changed = false;
        for l in 1..4 {
            let on = self.mask & (1 << l) != 0;
            if !on && self.intensity > LAYER_THR[l] && (self.mask & ((1 << l) - 1)) == (1 << l) - 1 {
                mask |= 1 << l;
                changed = true;
                break;
            }
        }
        if !changed {
            for l in (1..4).rev() {
                let on = self.mask & (1 << l) != 0;
                if on && self.intensity < LAYER_THR[l] - HYST {
                    mask &= !(1 << l);
                    break;
                }
            }
        }
        if mask != self.mask {
            self.mask = mask;
            self.stats.layer_switch_frame = frame;
        }
        self.stats.layer_mask = self.mask;
        self.stats.last_bar_frame = frame;
        self.stats.bar = bar;
        self.stats.phrase = (bar / BARS_PER_PHRASE) as u32;
        // pad chord change: crossfade between banks
        let chord = self.plan.chords[bip];
        let notes = self.chord_notes(chord);
        let old = self.pad.active;
        let new = 1 - old;
        let same = bip > 0 && {
            let p = self.plan.chords[bip - 1];
            p.root == chord.root && p.minor == chord.minor
        };
        if !same {
            for i in 0..4 {
                self.pad.freq[new][i] = midi_hz(notes[i] as f32);
            }
            self.pad.amp_t[new] = 1.0;
            self.pad.amp_t[old] = 0.0;
            self.pad.active = new;
        }
        self.sub_f = midi_hz((chord.root - 12) as f32);
    }

    fn on_tick(&mut self, tick: u64, frame: u64) {
        let step = (tick % STEPS) as usize;
        let bar = tick / STEPS;
        let bip = (bar % BARS_PER_PHRASE) as usize;
        if step == 0 {
            self.on_bar_start(bar, frame);
        }
        self.stats.beat = (step / 4) as u32;
        let chord = self.plan.chords[bip];
        // stingers quantised to the next beat
        if step % 4 == 0 {
            for i in 0..4 {
                if let Some(k) = self.stinger_q[i].take() {
                    self.fire_stinger(k, frame, chord);
                }
            }
        }
        // bass
        if self.lg[1] > 0.01 {
            let code = BASS[self.plan.bass_pat[bip] as usize][step];
            if code > 0 {
                let off = match code {
                    1 => 0,
                    2 => 12,
                    3 => 7,
                    _ => 10,
                };
                let root = chord.root + off;
                self.bass.freq = midi_hz(root as f32);
                self.bass.env = 1.0;
                self.bass.fenv = 1.0;
            }
        }
        // percussion
        if self.lg[2] > 0.01 {
            let dp = self.plan.drum_pat as usize;
            let fill = bip == self.plan.fill_bar as usize;
            let drop = bip == 0 && self.plan.drop_bar0;
            let mut k = KICK[dp][step];
            if drop && step < 8 {
                k = 0;
            }
            if fill && step >= 12 {
                k = 0;
            }
            if k > 0 {
                self.kick.on = true;
                self.kick.t = 0.0;
                self.kick.ph = 0.0;
                self.kick.amp = 0.5 + 0.17 * k as f32;
            }
            let mut s = SNARE[dp][step];
            if fill && step >= 8 {
                s = if step % 2 == 0 { 1 + ((step - 8) / 3) as u8 } else { 0 };
                s = s.min(3);
            }
            if s > 0 {
                self.snare.env = 0.35 + 0.22 * s as f32;
                self.snare.tone = 0.35 + 0.2 * s as f32;
                self.snare.ph = 0.0;
                self.snare.clap = if s >= 3 { 1.0 } else { 0.0 };
            }
            let h = HAT[dp][step];
            if h > 0 {
                self.hat.env = 0.12 + 0.12 * h as f32;
                let open = dp == 2 && h == 3;
                self.hat.decay = (-1.0 / (self.sr * if open { 0.11 } else { 0.022 })).exp();
                self.hat.pan = if step % 4 == 2 { 0.3 } else { -0.3 };
            }
            if dp == 2 && step == 7 {
                self.clank.env = 0.5;
            }
        }
        // arp
        if self.lg[3] > 0.01 {
            let idx = ARP[self.plan.arp_pat[bip] as usize][step];
            if idx != 255 {
                let ladder = self.chord_ladder(chord);
                self.arp.freq = midi_hz(ladder[idx as usize % 8] as f32);
                self.arp.env = 1.0;
                self.arp.fenv = 1.0;
                self.arp.vel = if step % 4 == 0 { 1.0 } else { 0.7 };
            }
            // lead: quarter-note slots in the second half of the phrase
            if step % 4 == 0 {
                let d = self.plan.lead[bip][step / 4];
                if d > -50 {
                    let st = PENT[d as usize % 6];
                    self.lead.freq_t = midi_hz((chord.root + 36 + st) as f32);
                    if !self.lead.gate {
                        self.lead.freq = self.lead.freq_t;
                    }
                    self.lead.gate = true;
                    self.lead.vib_t = 0.0;
                } else {
                    self.lead.gate = false;
                }
            }
        } else {
            self.lead.gate = false;
        }
    }

    fn fire_stinger(&mut self, k: StingerKind, frame: u64, chord: Chord) {
        self.stats.last_stinger_frame = frame;
        let root = midi_hz((self.tonic + 24) as f32);
        let _ = chord;
        let tl = self.tick_len;
        let mut notes: [(f32, f32, f32, f32, f32, u8); 6] = [(0.0, 0.0, 0.0, 0.0, 0.0, 0); 6];
        let mut n = 0;
        let mut push = |t_ticks: f32, f0: f32, f1: f32, dur: f32, amp: f32, kind: u8| {
            if n < 6 {
                notes[n] = (t_ticks, f0, f1, dur, amp, kind);
                n += 1;
            }
        };
        match k {
            StingerKind::EnemySpotted => {
                // tense minor-second pair, brassy, plus a noise riser
                push(0.0, root * 2.0, root * 2.0, 0.7, 0.5, 0);
                push(0.0, root * 2.0 * 1.0595, root * 2.0 * 1.0595, 0.7, 0.4, 0);
                push(2.0, root * 4.0, root * 4.0, 0.5, 0.4, 0);
                push(0.0, 300.0, 2600.0, 0.6, 0.25, 2);
            }
            StingerKind::KillStreak => {
                for (i, s) in [0, 3, 7, 12, 15].iter().enumerate() {
                    if i < 5 {
                        let f = root * 4.0 * 2f32.powf(*s as f32 / 12.0);
                        push(i as f32 * 1.0, f, f, 0.5, 0.35, 1);
                    }
                }
            }
            StingerKind::PlayerDeath => {
                push(0.0, root * 2.0, root * 0.5, 2.2, 0.6, 0);
                push(0.0, root * 2.0 * 1.4142, root * 0.5 * 1.4142, 2.2, 0.4, 0);
                push(0.0, 90.0, 28.0, 1.6, 0.9, 1);
                self.death_duck = 0.12;
            }
        }
        for i in 0..n {
            let (t, f0, f1, dur, amp, kind) = notes[i];
            let slot = self.sting.iter().position(|s| !s.active).unwrap_or(0);
            self.sting[slot] = StingNote { active: true, start: frame + (t as f64 * tl).round() as u64, freq: f0, f_end: f1, dur, amp, ph: 0.0, kind, t: 0.0 };
        }
    }

    /// Render `n` frames starting at absolute frame `frame0`; adds into the bus buffers.
    pub fn render(&mut self, frame0: u64, n: usize, l: &mut [f32], r: &mut [f32], wet: &mut [f32]) {
        let sr = self.sr;
        let inv = 1.0 / sr;
        if !self.started {
            self.started = true;
            self.base_frame = frame0;
            self.base_tick = 0;
            self.tick = 0;
            self.next_tick_frame = frame0;
        }
        let int_k = 1.0 - (-inv / 1.2).exp();
        let lay_in = inv / 0.55;
        let lay_out = inv / 1.1;
        let tri = |x: f32| x;
        let _ = tri;
        for k in 0..n {
            let frame = frame0 + k as u64;
            let ctl = frame & 15 == 0; // control-rate filter coefficient updates (tan() is costly)
            while frame >= self.next_tick_frame {
                let t = self.tick;
                let f = self.next_tick_frame;
                self.on_tick(t, f);
                self.tick += 1;
                self.next_tick_frame = self.tick_frame(self.tick);
            }
            self.intensity += int_k * (self.intensity_t - self.intensity);
            // layer gains ramp toward their (bar-quantised) targets
            for i in 1..4 {
                let target = if self.mask & (1 << i) != 0 { 1.0 } else { 0.0 };
                if self.lg[i] < target {
                    self.lg[i] = (self.lg[i] + lay_in).min(target);
                } else if self.lg[i] > target {
                    self.lg[i] = (self.lg[i] - lay_out).max(target);
                }
            }
            self.death_duck += (1.0 - self.death_duck) * (inv / 3.5);
            let duck = self.death_duck;
            let m_target = if self.enabled { 1.0 } else { 0.0 };
            self.master += (m_target - self.master) * (inv / 0.35);
            self.lfo_t += inv;
            if ctl {
                self.lfo_c = [(TAU * 0.06 * self.lfo_t).sin(), (TAU * 0.037 * self.lfo_t).sin(), (TAU * 0.021 * self.lfo_t + 1.0).sin(), (TAU * 5.6 * self.lfo_t).sin()];
            }
            let lfo_slow = self.lfo_c[0];
            let ints = self.intensity;

            // ---- pad (layer 0) ----
            let mut pl = 0.0f32;
            let mut pr = 0.0f32;
            for b in 0..2 {
                let rate = if self.pad.amp[b] < self.pad.amp_t[b] { inv / 1.1 } else { inv / 1.6 };
                if self.pad.amp[b] < self.pad.amp_t[b] {
                    self.pad.amp[b] = (self.pad.amp[b] + rate).min(self.pad.amp_t[b]);
                } else {
                    self.pad.amp[b] = (self.pad.amp[b] - rate).max(self.pad.amp_t[b]);
                }
                if self.pad.amp[b] <= 1e-4 {
                    continue;
                }
                let (mut sl, mut sr_) = (0.0, 0.0);
                for i in 0..4 {
                    let f = self.pad.freq[b][i];
                    let a = self.pad.osc[b][i * 2].tick(f * 0.9965);
                    let c = self.pad.osc[b][i * 2 + 1].tick(f * 1.0035);
                    sl += 0.75 * a + 0.25 * c;
                    sr_ += 0.25 * a + 0.75 * c;
                }
                let cut = 420.0 + 800.0 * ints + 260.0 * lfo_slow;
                if ctl {
                    self.pad.filt[b][0].set(cut, 0.9);
                    self.pad.filt[b][1].set(cut * 1.03, 0.9);
                }
                pl += self.pad.filt[b][0].tick(sl).low * self.pad.amp[b];
                pr += self.pad.filt[b][1].tick(sr_).low * self.pad.amp[b];
            }
            pl *= 0.05;
            pr *= 0.05;
            // sub drone
            self.sub_ph += self.sub_f * inv;
            self.sub_ph -= self.sub_ph.floor();
            let sub = fast_sin(self.sub_ph) * (0.17 + 0.05 * ints);
            // desert breath: slowly moving band of pink noise
            if ctl {
                self.breath_f.set(700.0 + 500.0 * self.lfo_c[1], 2.0);
            }
            let br = self.breath_f.tick(self.breath.tick()).band * (0.06 + 0.04 * self.lfo_c[2]);
            let mut ol = pl + sub + br;
            let mut or = pr + sub + br;
            let mut send = 0.5 * (pl + pr) + br;

            // ---- bass (layer 1) ----
            let lg1 = self.lg[1] * duck;
            if self.bass.env > 0.0005 {
                let b = &mut self.bass;
                let f = b.freq;
                b.sub += f * inv;
                b.sub -= b.sub.floor();
                let osc = b.saw.tick(f) * 0.55 + b.sq.tick_pw(f * 0.998, 0.35) * 0.45;
                if ctl {
                    b.f.set(160.0 + (350.0 + 900.0 * ints) * b.fenv, 1.6);
                }
                let y = b.f.tick(osc).low + fast_sin(b.sub) * 0.7;
                let s = y * b.env * 0.22 * lg1;
                ol += s;
                or += s;
                b.env *= (-inv / 0.16).exp();
                b.fenv *= (-inv / 0.07).exp();
            }

            // ---- percussion (layer 2) ----
            let lg2 = self.lg[2] * duck;
            if self.kick.on {
                let kv = &mut self.kick;
                let f = 46.0 + 110.0 * (-kv.t / 0.035).exp();
                kv.ph += f * inv;
                kv.ph -= kv.ph.floor();
                let a = (-kv.t / 0.2).exp();
                let click = (-kv.t / 0.002).exp() * 0.4;
                let s = (fast_sin(kv.ph) * a + click) * kv.amp * 0.45 * lg2;
                ol += s;
                or += s;
                kv.t += inv;
                if kv.t > 0.7 {
                    kv.on = false;
                }
            }
            if self.snare.env > 0.001 || self.snare.tone > 0.001 {
                let sn = &mut self.snare;
                let nz = self.noise.tick();
                let band = sn.f.tick(nz).band;
                sn.ph += 188.0 * inv;
                sn.ph -= sn.ph.floor();
                let tone = fast_sin(sn.ph) * sn.tone;
                let s = (band * sn.env * 1.3 + tone * 0.5) * 0.30 * lg2;
                ol += s * 0.95;
                or += s * 1.05;
                send += s * 0.5;
                sn.env *= (-inv / 0.09).exp();
                sn.tone *= (-inv / 0.045).exp();
            }
            if self.hat.env > 0.001 {
                let nz = self.noise.tick();
                let h = &mut self.hat;
                let hp = nz - h.z;
                h.z += 0.62 * (nz - h.z); // crude one-pole high-pass (differencing)
                let s = hp * h.env * 0.11 * lg2;
                ol += s * (1.0 - h.pan);
                or += s * (1.0 + h.pan);
                h.env *= h.decay;
            }
            if self.clank.env > 0.001 {
                let c = &mut self.clank;
                c.p1 += 341.0 * inv;
                c.p2 += 563.0 * inv;
                c.p1 -= c.p1.floor();
                c.p2 -= c.p2.floor();
                let s = ((c.p1 * TAU).sin() + 0.6 * (c.p2 * TAU).sin()) * c.env * 0.12 * lg2;
                ol += s;
                or += s * 0.8;
                send += s;
                c.env *= (-inv / 0.25).exp();
            }

            // ---- arp + lead (layer 3) ----
            let lg3 = self.lg[3] * duck;
            let mut arp_out = 0.0;
            if self.arp.env > 0.0005 {
                let a = &mut self.arp;
                let f = a.freq;
                let o = a.saw.tick(f) * 0.6 + a.pulse.tick_pw(f * 1.004, 0.3) * 0.4;
                if ctl {
                    a.f.set(500.0 + (2400.0 + 1800.0 * ints) * a.fenv, 2.2);
                }
                arp_out = a.f.tick(o).low * a.env * a.vel * 0.13 * lg3;
                a.env *= (-inv / 0.14).exp();
                a.fenv *= (-inv / 0.09).exp();
            }
            let mut lead_out = 0.0;
            {
                let ld = &mut self.lead;
                let tgt = if ld.gate { 1.0 } else { 0.0 };
                let rate = if tgt > ld.env { inv / 0.03 } else { inv / 0.25 };
                if ld.env < tgt {
                    ld.env = (ld.env + rate).min(tgt);
                } else {
                    ld.env = (ld.env - rate).max(tgt);
                }
                if ld.env > 0.0005 {
                    ld.freq += (ld.freq_t - ld.freq) * (inv / 0.045).min(1.0);
                    ld.vib_t += inv;
                    let vib = 1.0 + 0.004 * self.lfo_c[3] * (ld.vib_t / 0.4).min(1.0);
                    let f = ld.freq * vib;
                    let o = ld.saw.tick(f) * 0.5 + ld.sq.tick_pw(f * 1.006, 0.45) * 0.35;
                    if ctl {
                        ld.f.set(1300.0 + 1400.0 * ints, 1.2);
                    }
                    lead_out = ld.f.tick(o).low * ld.env * 0.12 * lg3;
                }
            }
            ol += arp_out * 0.7 + lead_out;
            or += arp_out * 0.7 + lead_out;
            // ping-pong echo (dotted eighth) on arp and lead
            {
                let e = &mut self.echo;
                let d = e.delay;
                let rd = |buf: &Vec<f32>, w: usize, d: f32| {
                    let i = d as usize;
                    let f = d - i as f32;
                    let a = buf[w.wrapping_sub(i) & e_mask(buf)];
                    let b = buf[w.wrapping_sub(i + 1) & e_mask(buf)];
                    a + (b - a) * f
                };
                let tl = rd(&e.l, e.w, d);
                let tr = rd(&e.r, e.w, d);
                e.lp_l += 0.35 * (tl - e.lp_l);
                e.lp_r += 0.35 * (tr - e.lp_r);
                let input = arp_out + lead_out * 0.6;
                e.w = (e.w + 1) & e.mask;
                e.l[e.w] = input + e.lp_r * 0.42;
                e.r[e.w] = e.lp_l * 0.42;
                ol += e.lp_l * 0.8;
                or += e.lp_r * 0.8;
                send += (e.lp_l + e.lp_r) * 0.3 + (arp_out + lead_out) * 0.4;
            }

            // ---- stingers ----
            for s in self.sting.iter_mut() {
                if !s.active || frame < s.start {
                    continue;
                }
                let t = s.t;
                s.t += inv;
                if t > s.dur {
                    s.active = false;
                    continue;
                }
                let u = t / s.dur;
                let env = (t / 0.01).min(1.0) * (1.0 - u).powf(1.6);
                let f = s.freq + (s.f_end - s.freq) * u;
                let y = match s.kind {
                    0 => {
                        s.ph += f * inv;
                        s.ph -= s.ph.floor();
                        (2.0 * s.ph - 1.0) * 0.6 + (s.ph * TAU).sin() * 0.4
                    }
                    1 => {
                        s.ph += f * inv;
                        s.ph -= s.ph.floor();
                        ((s.ph * TAU).sin() + 0.5 * (s.ph * 2.0 * TAU + 2.0 * (1.0 - u) * (s.ph * TAU).sin()).sin()) * (-t / (s.dur * 0.4)).exp()
                    }
                    _ => self.noise.tick() * u * 0.6,
                };
                let o = y * env * s.amp * 0.22;
                ol += o;
                or += o;
                send += o * 0.4;
            }

            let m = self.master * 0.42;
            l[k] += ol * m;
            r[k] += or * m;
            wet[k] += send * m * 0.5;
        }
        self.frames_total += n as u64;
        self.stats.smoothed_intensity = self.intensity;
        self.stats.layer_mask = self.mask;
    }
}

#[inline]
fn e_mask(b: &Vec<f32>) -> usize {
    b.len() - 1
}
