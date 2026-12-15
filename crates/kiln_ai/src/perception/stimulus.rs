//! A small per-agent log of things worth reacting to, so behaviour can ask "what is the most
//! interesting thing I know about right now?".

use super::hearing::NoiseKind;
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StimulusKind {
    Sight,
    Sound(NoiseKind),
    Damage,
    Custom(u16),
}

impl StimulusKind {
    fn weight(self) -> f32 {
        match self {
            StimulusKind::Damage => 1.6,
            StimulusKind::Sight => 1.2,
            StimulusKind::Sound(k) => 0.5 + 0.5 * k.alert_weight(),
            StimulusKind::Custom(_) => 0.8,
        }
    }
    fn class(self) -> u8 {
        match self {
            StimulusKind::Sight => 0,
            StimulusKind::Sound(_) => 1,
            StimulusKind::Damage => 2,
            StimulusKind::Custom(_) => 3,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Stimulus {
    /// Source entity id (0 = anonymous). Stimuli from the same source and class update one entry.
    pub source: u32,
    pub kind: StimulusKind,
    pub pos: Vec3,
    pub vel: Vec3,
    pub uncertainty: f32,
    /// 0..1 intensity at the time it was received.
    pub strength: f32,
    pub time: f32,
}

#[derive(Clone, Debug)]
pub struct StimulusLog {
    entries: Vec<Stimulus>,
    cap: usize,
    /// Interest halves every this many seconds.
    pub half_life: f32,
}

impl StimulusLog {
    pub fn new(cap: usize) -> Self {
        Self { entries: Vec::with_capacity(cap), cap: cap.max(1), half_life: 6.0 }
    }

    pub fn interest(&self, s: &Stimulus, now: f32) -> f32 {
        let age = (now - s.time).max(0.0);
        s.strength * s.kind.weight() * 0.5f32.powf(age / self.half_life) / (1.0 + 0.05 * s.uncertainty)
    }

    pub fn add(&mut self, s: Stimulus) {
        if s.source != 0 {
            if let Some(e) = self.entries.iter_mut().find(|e| e.source == s.source && e.kind.class() == s.kind.class()) {
                *e = s;
                return;
            }
        }
        if self.entries.len() < self.cap {
            self.entries.push(s);
            return;
        }
        // replace the least interesting entry if the new one beats it
        let now = s.time;
        let (mut wi, mut wv) = (0, f32::INFINITY);
        for (i, e) in self.entries.iter().enumerate() {
            let v = self.interest(e, now);
            if v < wv {
                wi = i;
                wv = v;
            }
        }
        if self.interest(&s, now) >= wv {
            self.entries[wi] = s;
        }
    }

    /// The most interesting stimulus at time `now` (ties: earliest inserted), if its interest >= `min`.
    pub fn most_interesting(&self, now: f32, min_interest: f32) -> Option<&Stimulus> {
        let mut best: Option<(&Stimulus, f32)> = None;
        for e in &self.entries {
            let v = self.interest(e, now);
            if v >= min_interest && best.map_or(true, |(_, bv)| v > bv) {
                best = Some((e, v));
            }
        }
        best.map(|(e, _)| e)
    }

    /// Drop entries older than `max_age` seconds.
    pub fn prune(&mut self, now: f32, max_age: f32) {
        self.entries.retain(|e| now - e.time <= max_age);
    }
    pub fn iter(&self) -> impl Iterator<Item = &Stimulus> {
        self.entries.iter()
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
