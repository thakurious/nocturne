//! Keyboard / mouse state. Fed by winit events in app.rs; read by the camera and the debug hotkeys.

use std::collections::HashSet;
use winit::keyboard::KeyCode;

#[derive(Default)]
pub struct Input {
    down: HashSet<KeyCode>,
    pressed: HashSet<KeyCode>,
    /// Raw mouse motion accumulated since the last `end_frame` (device units, not pixels).
    pub mouse_delta: (f64, f64),
    pub mouse_grabbed: bool,
}

impl Input {
    pub fn key_event(&mut self, key: KeyCode, down: bool, repeat: bool) {
        if down {
            if !repeat && self.down.insert(key) {
                self.pressed.insert(key);
            }
        } else {
            self.down.remove(&key);
        }
    }
    pub fn is_down(&self, k: KeyCode) -> bool {
        self.down.contains(&k)
    }
    /// True once on the frame the key went down.
    pub fn just_pressed(&self, k: KeyCode) -> bool {
        self.pressed.contains(&k)
    }
    pub fn mouse_motion(&mut self, dx: f64, dy: f64) {
        self.mouse_delta.0 += dx;
        self.mouse_delta.1 += dy;
    }
    /// Clear per-frame edges. Call once per frame after reading input.
    pub fn end_frame(&mut self) {
        self.pressed.clear();
        self.mouse_delta = (0.0, 0.0);
    }
    pub fn release_all(&mut self) {
        self.down.clear();
    }
}
