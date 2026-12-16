//! High-level bridge that keeps tracked audio voices and the reverb room aligned with an
//! `AcousticScene`. Runs on the control/simulation thread; every frame it evaluates the listener
//! room probe and all tracked sources, smooths the results, and pushes compact commands over the
//! lock-free ring to the mixer.

use crate::engine::AudioEngine;
use crate::occluder::AcousticScene;
use crate::propagation::{smooth_direct, smooth_room, AcousticSolver, DirectPropagation, PropagationConfig, RoomAcoustics};
use crate::types::{Bus, SoundId, VoiceHandle};
use nocturne_core::Vec3;
use std::time::Instant;

struct TrackedVoice {
    handle: VoiceHandle,
    pos: Vec3,
    radius: f32,
    smoothed: DirectPropagation,
    initialized: bool,
}

/// Tracks spatial voices against an acoustic scene and updates them + the reverb room each frame.
pub struct AcousticMixerBridge {
    pub solver: AcousticSolver,
    tracked: Vec<TrackedVoice>,
    room: RoomAcoustics,
    room_init: bool,
    pub tau_s: f32,
    pub last_room: RoomAcoustics,
    /// Wall-clock duration of the most recent `update` call, in milliseconds.
    pub last_update_ms: f32,
}

impl Default for AcousticMixerBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl AcousticMixerBridge {
    pub fn new() -> Self {
        Self::with_config(PropagationConfig::default())
    }

    pub fn with_config(config: PropagationConfig) -> Self {
        Self {
            solver: AcousticSolver::new(config),
            tracked: Vec::new(),
            room: RoomAcoustics::default(),
            room_init: false,
            tau_s: 0.07,
            last_room: RoomAcoustics::default(),
            last_update_ms: 0.0,
        }
    }

    /// Start tracking an already-playing voice at its source position.
    pub fn track_voice(&mut self, handle: VoiceHandle, source_pos: Vec3, source_radius: f32) {
        if let Some(t) = self.tracked.iter_mut().find(|t| t.handle == handle) {
            t.pos = source_pos;
            t.radius = source_radius;
            return;
        }
        self.tracked.push(TrackedVoice {
            handle,
            pos: source_pos,
            radius: source_radius,
            smoothed: DirectPropagation::default(),
            initialized: false,
        });
    }

    pub fn update_voice_position(&mut self, handle: VoiceHandle, pos: Vec3) {
        if let Some(t) = self.tracked.iter_mut().find(|t| t.handle == handle) {
            t.pos = pos;
        }
    }

    pub fn untrack_voice(&mut self, handle: VoiceHandle) {
        self.tracked.retain(|t| t.handle != handle);
    }

    pub fn clear(&mut self) {
        self.tracked.clear();
        self.room_init = false;
    }

    pub fn tracked_count(&self) -> usize {
        self.tracked.len()
    }

    pub fn room_acoustics(&self) -> RoomAcoustics {
        self.last_room
    }

    /// Evaluate the listener room + all tracked voices against `scene` and push the smoothed results
    /// to `engine`. Uses the listener pose last set with `AudioEngine::set_listener`.
    pub fn update(&mut self, engine: &mut AudioEngine, scene: &AcousticScene, dt: f32) -> RoomAcoustics {
        let t0 = Instant::now();
        let listener = engine.listener();
        let target_room = self.solver.evaluate_listener_room(scene, listener.pos);
        let room = if !self.room_init {
            self.room = target_room;
            self.room_init = true;
            self.room
        } else {
            self.room = smooth_room(&self.room, &target_room, dt, self.tau_s);
            self.room
        };
        engine.set_room_acoustics(&room);
        let tau = self.tau_s;
        for tv in self.tracked.iter_mut() {
            let target = self.solver.evaluate_source(scene, listener.pos, tv.pos, tv.radius);
            if !tv.initialized {
                tv.smoothed = target;
                tv.initialized = true;
            } else {
                tv.smoothed = smooth_direct(&tv.smoothed, &target, dt, tau);
            }
            engine.set_voice_propagation(tv.handle, &tv.smoothed);
        }
        self.last_room = room;
        self.last_update_ms = t0.elapsed().as_secs_f32() * 1000.0;
        room
    }

    /// Convenience helper for gameplay code: play a spatial sound and start tracking it at once.
    pub fn play_tracked(
        &mut self,
        engine: &mut AudioEngine,
        sound: SoundId,
        params: crate::types::PlayParams,
        bus: Bus,
        source_radius: f32,
    ) -> VoiceHandle {
        let pos = params.spatial.map(|s| s.pos).unwrap_or(Vec3::ZERO);
        let mut p = params;
        p.bus = bus;
        let h = engine.play(sound, p);
        self.track_voice(h, pos, source_radius);
        h
    }
}
