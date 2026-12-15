//! Mix moves the director makes on top of the voices: bus trims, ducking, the low-health tilt, the
//! acoustic environment, and the music intensity with hysteresis.
//!
//! Ducking follows the HDR-audio idea from the research brief (a loud event briefly owns the mix,
//! then the bed returns): gunfire and explosions pull music and ambience down, and a nearby blast
//! also dips the whole bus and asks for a darker environment for a fraction of a second. Amounts
//! ease back exponentially, so a steady fight holds the duck and a single shot only nudges it.

use kestrel_proto::Snapshot;
use nocturne_audio::{AcousticEnv, Bus};

/// How enclosed the listener is. 0 = open mesa, 1 = inside a container or bunker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Enclosure {
    pub amount: f32,
}

impl Enclosure {
    pub fn open() -> Self {
        Self { amount: 0.0 }
    }
    pub fn inside() -> Self {
        Self { amount: 1.0 }
    }
}

/// Combat intensity the music reads. Hysteresis lives here, not in the music engine, because the
/// engine already smooths; what flaps is the *target* if we recompute it from a noisy signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombatState {
    Calm,
    Alert,
    Fight,
}

pub struct Mix {
    pub duck_music: f32,
    pub duck_ambience: f32,
    pub shock: f32,
    pub low_health: f32,
    combat: CombatState,
    /// Seconds since the last thing that counts as combat.
    since_combat: f32,
    pub target_intensity: f32,
    enclosure: f32,
    shock_env: f32,
}

impl Mix {
    pub fn new() -> Self {
        Self {
            duck_music: 0.0,
            duck_ambience: 0.0,
            shock: 0.0,
            low_health: 0.0,
            combat: CombatState::Calm,
            since_combat: 100.0,
            target_intensity: 0.12,
            enclosure: 0.0,
            shock_env: 0.0,
        }
    }

    pub fn combat(&self) -> CombatState {
        self.combat
    }
    pub fn intensity(&self) -> f32 {
        self.target_intensity
    }
    pub fn enclosure(&self) -> f32 {
        self.enclosure
    }

    /// A shot, an alert, damage. `weight` is 0..1 for how hard it should push the fight.
    pub fn poke_combat(&mut self, weight: f32) {
        self.since_combat = 0.0;
        let w = weight.clamp(0.0, 1.0);
        if w > 0.55 && self.combat != CombatState::Fight {
            self.combat = CombatState::Fight;
        } else if w > 0.2 && self.combat == CombatState::Calm {
            self.combat = CombatState::Alert;
        }
    }

    pub fn gunshot(&mut self) {
        self.duck_music = (self.duck_music + 0.22).min(0.62);
        self.duck_ambience = (self.duck_ambience + 0.12).min(0.4);
        self.poke_combat(0.7);
    }

    pub fn explosion(&mut self, dist: f32, strength: f32) {
        let near = (1.0 - dist / 60.0).clamp(0.0, 1.0) * strength.clamp(0.3, 2.0);
        self.duck_music = (self.duck_music + 0.35 + 0.3 * near).min(0.85);
        self.duck_ambience = (self.duck_ambience + 0.2 + 0.25 * near).min(0.7);
        self.shock = (self.shock + 0.85 * near).min(1.0);
        self.poke_combat(0.9);
    }

    pub fn hurt(&mut self, frac_left: f32) {
        self.poke_combat(0.8);
        if frac_left < 0.35 {
            self.low_health = (self.low_health + 0.4).min(1.0);
        }
    }

    /// Step the envelopes. `dt` is render-frame time, not scaled sim time: a duck should release in
    /// real time even while the world is slowed.
    pub fn update(&mut self, snap: &Snapshot, dt: f32, enclosure: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.since_combat += dt;
        self.duck_music *= (-dt / 0.55).exp();
        self.duck_ambience *= (-dt / 0.7).exp();
        self.shock *= (-dt / 0.35).exp();
        if self.duck_music < 0.01 {
            self.duck_music = 0.0;
        }
        if self.duck_ambience < 0.01 {
            self.duck_ambience = 0.0;
        }
        if self.shock < 0.01 {
            self.shock = 0.0;
        }

        let hp = if snap.player.max_health > 0.0 { snap.player.health / snap.player.max_health } else { 1.0 };
        let want_low = if !snap.player.alive {
            0.0
        } else if hp < 0.3 {
            ((0.3 - hp) / 0.3).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let k = 1.0 - (-dt / 0.4).exp();
        self.low_health += k * (want_low - self.low_health);

        self.step_combat();
        self.enclosure += (1.0 - (-dt / 0.5).exp()) * (enclosure.clamp(0.0, 1.0) - self.enclosure);
        self.shock_env = (self.shock * 0.45).min(self.enclosure + 0.45);
    }

    /// Hysteresis: leaving a state takes longer, and a higher bar, than entering it.
    fn step_combat(&mut self) {
        match self.combat {
            CombatState::Fight => {
                if self.since_combat > 6.0 {
                    self.combat = CombatState::Alert;
                }
            }
            CombatState::Alert => {
                if self.since_combat > 12.0 {
                    self.combat = CombatState::Calm;
                }
            }
            CombatState::Calm => {}
        }
        let target = match self.combat {
            CombatState::Calm => 0.12,
            CombatState::Alert => 0.42,
            CombatState::Fight => 0.86,
        };
        // Only move the published target when it would actually change a layer, so the director
        // does not stream tiny intensity edits every frame.
        if (target - self.target_intensity).abs() > 0.02 {
            self.target_intensity = target;
        }
    }

    pub fn music_gain(&self) -> f32 {
        (1.0 - self.duck_music) * (1.0 - 0.35 * self.low_health)
    }
    pub fn ambience_gain(&self) -> f32 {
        (1.0 - self.duck_ambience) * (1.0 - 0.25 * self.shock)
    }
    pub fn weapons_gain(&self) -> f32 {
        1.0 - 0.18 * self.shock
    }

    /// Open desert: long, quiet, dark tail. Inside: shorter, louder, brighter. A nearby blast briefly
    /// shoves the listener toward the enclosed network (the "muffled" moment) without a real room.
    pub fn environment(&self) -> AcousticEnv {
        let e = (self.enclosure + self.shock_env * 0.5).clamp(0.0, 1.0);
        AcousticEnv {
            enclosed: e,
            reverb_time_s: 2.4 - 1.5 * self.enclosure + 0.4 * self.shock,
            reverb_level: 0.85 + 0.5 * self.enclosure,
        }
    }

    pub fn bus_gains(&self) -> [(Bus, f32); 4] {
        [
            (Bus::Music, self.music_gain()),
            (Bus::Ambience, self.ambience_gain()),
            (Bus::Weapons, self.weapons_gain()),
            (Bus::Sfx, 1.0 - 0.12 * self.low_health),
        ]
    }
}

/// Rough enclosure from the snapshot alone, used when the shell has not called `set_enclosure`.
/// Beams and nearby metal entities are a weak proxy: a grav tether or fabricator ray means the player
/// is working at a machine, and a crowd of props at short range means they are between containers.
pub fn estimate_enclosure(snap: &Snapshot) -> f32 {
    let eye = snap.player.eye;
    let mut near = 0u32;
    for e in &snap.entities {
        if (e.pos - eye).length() < 4.5 {
            near += 1;
        }
    }
    let prop_term = ((near as f32) / 14.0).clamp(0.0, 0.55);
    let beam_term = if snap.beams.is_empty() { 0.0 } else { 0.1 };
    (prop_term + beam_term).clamp(0.0, 0.7)
}
