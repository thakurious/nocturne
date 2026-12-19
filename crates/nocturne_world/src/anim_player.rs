//! Data-driven animation player component.
//!
//! Stores only plain animation state (graph/clip keys, time, parameters and the
//! last frame's root motion / notifies). The facade crate bridges the component
//! to `nocturne_anim` so this crate stays foundation-clean (no render/app deps).

use glam::Vec3;

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

/// Per-entity animation playback state consumed by an animation bridge.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimPlayer {
    /// Registered animation graph / skeleton key.
    pub graph_id: String,
    /// Clip key inside the graph (`""` = graph default).
    pub clip_id: String,
    /// Current clip time in seconds.
    pub time: f32,
    /// Playback speed multiplier (default `1.0`).
    pub speed: f32,
    /// When true the player does not advance.
    pub paused: bool,
    /// Whether the active clip loops (default `true`).
    pub looping: bool,
    /// Output blend weight in `0..=1` (default `1.0`).
    pub blend_weight: f32,
    /// When true evaluated root motion is integrated into the entity `Transform`.
    pub root_motion: bool,
    /// Named float parameters (layer weights, blend coordinates, ...).
    pub float_params: Vec<(String, f32)>,
    /// Named boolean parameters.
    pub bool_params: Vec<(String, bool)>,
    /// Last evaluated root-motion delta in character-local space.
    pub last_root_delta: Vec3,
    /// Last evaluated yaw delta in radians.
    pub last_yaw_delta: f32,
    /// Names of animation notify events fired during the last step.
    pub active_notifies: Vec<String>,
}

impl AnimPlayer {
    /// Create a player for `graph_id` with neutral defaults (speed 1, looping,
    /// full weight, root motion enabled).
    pub fn new(graph_id: impl Into<String>) -> Self {
        Self {
            graph_id: graph_id.into(),
            clip_id: String::new(),
            time: 0.0,
            speed: 1.0,
            paused: false,
            looping: true,
            blend_weight: 1.0,
            root_motion: true,
            float_params: Vec::new(),
            bool_params: Vec::new(),
            last_root_delta: Vec3::ZERO,
            last_yaw_delta: 0.0,
            active_notifies: Vec::new(),
        }
    }

    /// Builder shorthand: select the initial clip key.
    pub fn with_clip(mut self, clip_id: impl Into<String>) -> Self {
        self.clip_id = clip_id.into();
        self
    }

    /// Set (or insert) a named float parameter. Non-finite values store `0.0`.
    pub fn set_float(&mut self, name: impl Into<String>, value: f32) {
        let name = name.into();
        let value = finite_or(value, 0.0);
        if let Some(entry) = self.float_params.iter_mut().find(|(k, _)| *k == name) {
            entry.1 = value;
        } else {
            self.float_params.push((name, value));
        }
    }

    /// Read a named float parameter (`0.0` when absent; non-finite values sanitize).
    pub fn get_float(&self, name: &str) -> f32 {
        self.float_params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| finite_or(*v, 0.0))
            .unwrap_or(0.0)
    }

    /// Set (or insert) a named boolean parameter.
    pub fn set_bool(&mut self, name: impl Into<String>, value: bool) {
        let name = name.into();
        if let Some(entry) = self.bool_params.iter_mut().find(|(k, _)| *k == name) {
            entry.1 = value;
        } else {
            self.bool_params.push((name, value));
        }
    }

    /// Read a named boolean parameter (`false` when absent).
    pub fn get_bool(&self, name: &str) -> bool {
        self.bool_params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| *v)
            .unwrap_or(false)
    }

    /// Sanitize any externally mutated fields without panicking.
    pub fn sanitize(&mut self) {
        self.time = finite_or(self.time, 0.0).max(0.0);
        self.speed = if self.speed.is_finite() { self.speed.clamp(-10.0, 10.0) } else { 1.0 };
        self.blend_weight = finite_or(self.blend_weight, 1.0).clamp(0.0, 1.0);
        self.last_root_delta = if self.last_root_delta.is_finite() {
            self.last_root_delta
        } else {
            Vec3::ZERO
        };
        self.last_yaw_delta = finite_or(self.last_yaw_delta, 0.0);
        for (_, v) in &mut self.float_params {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
    }
}

impl Default for AnimPlayer {
    fn default() -> Self {
        Self::new("")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anim_player_defaults_and_param_clamping() {
        let mut p = AnimPlayer::new("hero_graph").with_clip("walk");
        assert_eq!(p.graph_id, "hero_graph");
        assert_eq!(p.clip_id, "walk");
        assert_eq!(p.time, 0.0);
        assert_eq!(p.speed, 1.0);
        assert!(!p.paused);
        assert!(p.looping);
        assert_eq!(p.blend_weight, 1.0);
        assert!(p.root_motion);
        assert_eq!(p.get_float("missing"), 0.0);
        assert!(!p.get_bool("missing"));

        p.set_float("speed_scale", f32::NAN);
        assert_eq!(p.get_float("speed_scale"), 0.0);
        p.set_float("speed_scale", 1.75);
        assert_eq!(p.get_float("speed_scale"), 1.75);
        assert_eq!(p.float_params.len(), 1);
        p.set_bool("two_handed_grip", true);
        p.set_bool("two_handed_grip", false);
        assert!(!p.get_bool("two_handed_grip"));
        assert_eq!(p.bool_params.len(), 1);

        p.time = f32::INFINITY;
        p.speed = f32::NAN;
        p.blend_weight = f32::NAN;
        p.last_root_delta = Vec3::new(f32::NAN, 1.0, 2.0);
        p.last_yaw_delta = f32::INFINITY;
        p.set_float("bad", f32::NEG_INFINITY);
        p.sanitize();
        assert_eq!(p.time, 0.0);
        assert_eq!(p.speed, 1.0);
        assert_eq!(p.blend_weight, 1.0);
        assert_eq!(p.last_root_delta, Vec3::ZERO);
        assert_eq!(p.last_yaw_delta, 0.0);
        assert_eq!(p.get_float("bad"), 0.0);
    }
}
