//! Perception: sight, hearing, awareness meters and a stimulus log, bundled by `Perceiver`.
//!
//! Per tick the game calls `see(...)` for each candidate target and `hear(...)` for each noise event
//! near the agent, then `tick(dt)`. Everything world-dependent (line of sight, occlusion) is a closure.

mod awareness;
mod hearing;
mod sight;
mod stimulus;

pub use awareness::{Awareness, AwarenessConfig, AwarenessState, LastKnown, SightObs};
pub use hearing::{hear, Heard, HearingConfig, NoiseEvent, NoiseKind};
pub use sight::{evaluate_sight, Cone, Observer, SightConfig, SightSample, SightTarget};
pub use stimulus::{Stimulus, StimulusKind, StimulusLog};

use glam::Vec3;
use nocturne_core::Rng;

struct Tracked {
    id: u32,
    aw: Awareness,
    pending: Option<SightObs>,
}

/// One agent's whole perception state.
pub struct Perceiver {
    pub sight: SightConfig,
    pub hearing: HearingConfig,
    pub awareness_cfg: AwarenessConfig,
    pub log: StimulusLog,
    targets: Vec<Tracked>,
    /// Meter for noises with no identified source.
    general: Awareness,
    time: f32,
    rng: Rng,
}

impl Perceiver {
    pub fn new(sight: SightConfig, hearing: HearingConfig, awareness: AwarenessConfig, seed: u64) -> Self {
        Self {
            sight,
            hearing,
            general: Awareness::new(awareness.clone()),
            awareness_cfg: awareness,
            log: StimulusLog::new(12),
            targets: Vec::new(),
            time: 0.0,
            rng: Rng::new(seed),
        }
    }

    pub fn time(&self) -> f32 {
        self.time
    }

    fn slot(&mut self, id: u32) -> usize {
        if let Some(i) = self.targets.iter().position(|t| t.id == id) {
            return i;
        }
        self.targets.push(Tracked { id, aw: Awareness::new(self.awareness_cfg.clone()), pending: None });
        self.targets.len() - 1
    }

    /// Evaluate sight of target `id` this tick. Returns the sample (gain 0 if unseen).
    pub fn see(&mut self, id: u32, obs: &Observer, target: &SightTarget, los: &mut dyn FnMut(Vec3, Vec3) -> bool) -> SightSample {
        let s = evaluate_sight(&self.sight, obs, target, los);
        if s.seen {
            let i = self.slot(id);
            self.targets[i].pending = Some(SightObs { gain: s.gain, pos: target.pos, vel: target.velocity });
        }
        s
    }

    /// Process a noise event. `source` is the noise maker's id if known (the noise then raises that
    /// target's awareness), else the general meter. Returns what was heard.
    pub fn hear(
        &mut self,
        listener: Vec3,
        ev: &NoiseEvent,
        source: Option<u32>,
        occlusion: Option<&mut dyn FnMut(Vec3, Vec3) -> f32>,
    ) -> Option<Heard> {
        let h = hearing::hear(&self.hearing, listener, ev, occlusion, &mut self.rng)?;
        match source {
            Some(id) => {
                let i = self.slot(id);
                self.targets[i].aw.add_stimulus(h.awareness, h.pos, h.uncertainty);
            }
            None => self.general.add_stimulus(h.awareness, h.pos, h.uncertainty),
        }
        self.log.add(Stimulus {
            source: source.unwrap_or(0),
            kind: StimulusKind::Sound(ev.kind),
            pos: h.pos,
            vel: Vec3::ZERO,
            uncertainty: h.uncertainty,
            strength: h.intensity.max(0.05),
            time: self.time,
        });
        Some(h)
    }

    /// Register being hurt by `source` from `from` (strong, certain stimulus).
    pub fn damaged(&mut self, source: u32, from: Vec3) {
        let i = self.slot(source);
        self.targets[i].aw.add_stimulus(0.6, from, 1.0);
        self.log.add(Stimulus { source, kind: StimulusKind::Damage, pos: from, vel: Vec3::ZERO, uncertainty: 1.0, strength: 1.0, time: self.time });
    }

    /// Apply this tick's observations, decay unseen meters, update the stimulus log.
    pub fn tick(&mut self, dt: f32) {
        self.time += dt;
        for t in self.targets.iter_mut() {
            let p = t.pending.take();
            t.aw.tick(dt, p);
            if let Some(o) = p {
                self.log.add(Stimulus {
                    source: t.id,
                    kind: StimulusKind::Sight,
                    pos: o.pos,
                    vel: o.vel,
                    uncertainty: 0.0,
                    strength: o.gain.max(t.aw.level).clamp(0.05, 1.0),
                    time: self.time,
                });
            }
        }
        self.general.tick(dt, None);
        self.log.prune(self.time, 60.0);
    }

    pub fn awareness(&self, id: u32) -> Option<&Awareness> {
        self.targets.iter().find(|t| t.id == id).map(|t| &t.aw)
    }
    pub fn general(&self) -> &Awareness {
        &self.general
    }
    /// Highest awareness state over all targets and the general meter.
    pub fn state(&self) -> AwarenessState {
        self.targets.iter().map(|t| t.aw.state()).chain(std::iter::once(self.general.state())).max().unwrap()
    }
    /// The tracked target with the highest meter, if any is above Unaware.
    pub fn top_target(&self) -> Option<(u32, &Awareness)> {
        self.targets
            .iter()
            .filter(|t| t.aw.state() > AwarenessState::Unaware)
            .max_by(|a, b| a.aw.level.partial_cmp(&b.aw.level).unwrap().then(b.id.cmp(&a.id)))
            .map(|t| (t.id, &t.aw))
    }
    /// Best position to go and look at, from the most interesting stimulus.
    pub fn investigate_point(&self) -> Option<Vec3> {
        self.log.most_interesting(self.time, 0.02).map(|s| s.pos)
    }
}
