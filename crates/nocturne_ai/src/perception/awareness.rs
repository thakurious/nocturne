//! Awareness meter per (observer, target): rises with visibility, decays when unseen, thresholds give
//! Unaware -> Suspicious -> Alert -> Combat with hysteresis; remembers last known position/velocity.
//! (Hauberk guide: alertness as a decaying accumulator that sight and hearing feed; we add explicit
//! states with hysteresis and last-known tracking for search behaviour.)

use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AwarenessState {
    Unaware = 0,
    Suspicious = 1,
    Alert = 2,
    Combat = 3,
}

#[derive(Clone, Debug)]
pub struct AwarenessConfig {
    /// Seconds from empty to full meter at visibility gain 1.0.
    pub seconds_to_full: f32,
    /// Meter level at which each state is entered.
    pub suspicious_at: f32,
    pub alert_at: f32,
    pub combat_at: f32,
    /// A state is only left once the level falls this far BELOW its entry threshold.
    pub hysteresis: f32,
    /// Meter decay per second once the grace period has passed.
    pub decay_per_s: f32,
    /// Seconds without any stimulus before decay starts (grace), for Unaware/Suspicious, and for Alert/Combat.
    pub grace_low: f32,
    pub grace_high: f32,
    /// How long last-known info is retained after losing the target.
    pub memory_time: f32,
}

impl Default for AwarenessConfig {
    fn default() -> Self {
        Self {
            seconds_to_full: 1.2,
            suspicious_at: 0.25,
            alert_at: 0.55,
            combat_at: 0.9,
            hysteresis: 0.1,
            decay_per_s: 0.12,
            grace_low: 0.5,
            grace_high: 3.0,
            memory_time: 25.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LastKnown {
    pub pos: Vec3,
    pub vel: Vec3,
    /// Seconds since this was observed (kept current by `Awareness::tick`).
    pub age: f32,
    /// Positional uncertainty radius (0 for direct sight, grows with distance for sounds).
    pub uncertainty: f32,
    pub from_sight: bool,
}

impl LastKnown {
    /// Where the target probably is now: last position advanced along its last velocity, with the lead
    /// capped (people stop and turn). Good "search here first" point.
    pub fn predicted(&self, max_lead: f32) -> Vec3 {
        self.pos + self.vel * self.age.min(max_lead)
    }
}

/// What the sight system saw this tick.
#[derive(Clone, Copy, Debug)]
pub struct SightObs {
    pub gain: f32,
    pub pos: Vec3,
    pub vel: Vec3,
}

#[derive(Clone, Debug)]
pub struct Awareness {
    pub cfg: AwarenessConfig,
    pub level: f32,
    state: AwarenessState,
    last_known: Option<LastKnown>,
    since_stimulus: f32,
    since_seen: f32,
    stimulated: bool,
}

impl Awareness {
    pub fn new(cfg: AwarenessConfig) -> Self {
        Self { cfg, level: 0.0, state: AwarenessState::Unaware, last_known: None, since_stimulus: 1e9, since_seen: 1e9, stimulated: false }
    }

    pub fn state(&self) -> AwarenessState {
        self.state
    }
    pub fn last_known(&self) -> Option<&LastKnown> {
        self.last_known.as_ref()
    }
    /// Seconds since the target was directly seen (large if never).
    pub fn time_since_seen(&self) -> f32 {
        self.since_seen
    }
    pub fn forget(&mut self) {
        self.last_known = None;
    }

    /// Feed a non-visual stimulus (a heard noise): bumps the meter and records an uncertain position.
    pub fn add_stimulus(&mut self, amount: f32, pos: Vec3, uncertainty: f32) {
        self.level = (self.level + amount).clamp(0.0, 1.0);
        self.stimulated = true;
        self.since_stimulus = 0.0;
        // never overwrite a fresher, more certain sighting with a sound
        let fresher_sight = self.last_known.map_or(false, |k| k.from_sight && k.age < 1.5);
        if !fresher_sight {
            self.last_known = Some(LastKnown { pos, vel: Vec3::ZERO, age: 0.0, uncertainty, from_sight: false });
        }
        self.refresh_state();
    }

    /// Advance one tick. `sight` is `Some` if the target was visible this tick (possibly with tiny gain).
    pub fn tick(&mut self, dt: f32, sight: Option<SightObs>) {
        if let Some(lk) = self.last_known.as_mut() {
            lk.age += dt;
        }
        self.since_stimulus += dt;
        self.since_seen += dt;
        if let Some(s) = sight {
            self.since_seen = 0.0;
            self.last_known = Some(LastKnown { pos: s.pos, vel: s.vel, age: 0.0, uncertainty: 0.0, from_sight: true });
            if s.gain > 0.0 {
                self.level = (self.level + s.gain * dt / self.cfg.seconds_to_full.max(1e-3)).min(1.0);
                self.stimulated = true;
                self.since_stimulus = 0.0;
            }
        }
        if !self.stimulated {
            let grace = if self.state >= AwarenessState::Alert { self.cfg.grace_high } else { self.cfg.grace_low };
            if self.since_stimulus > grace {
                self.level = (self.level - self.cfg.decay_per_s * dt).max(0.0);
            }
        }
        self.stimulated = false;
        if self.since_seen > self.cfg.memory_time && self.last_known.map_or(false, |k| k.from_sight) {
            self.last_known = None;
        }
        self.refresh_state();
    }

    /// Recompute the state from `level` with hysteresis (rises through thresholds, falls only below
    /// `threshold - hysteresis`).
    pub fn refresh_state(&mut self) {
        let c = &self.cfg;
        let up = [c.suspicious_at, c.alert_at, c.combat_at];
        let mut s = self.state as usize;
        while s < 3 && self.level >= up[s] {
            s += 1;
        }
        while s > 0 && self.level < up[s - 1] - c.hysteresis {
            s -= 1;
        }
        self.state = match s {
            0 => AwarenessState::Unaware,
            1 => AwarenessState::Suspicious,
            2 => AwarenessState::Alert,
            _ => AwarenessState::Combat,
        };
    }
}
