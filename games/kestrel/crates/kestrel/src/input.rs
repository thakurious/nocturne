//! Raw winit input -> one `PlayerInput` per simulation tick.
//!
//! The window delivers events at frame rate (or faster, for mouse motion); the sim wants one tidy struct per 60 Hz tick:
//! * mouse motion is summed between ticks and converted to radians once (`sensitivity` applied here, not in the sim);
//! * a key or button that goes down AND up between two ticks (a tap shorter than 16.7 ms, common with fast clicks at
//!   144 Hz) still reports held for one tick and sets its `pressed` edge, so no click is ever lost;
//! * weapon keys 1 to 5 and the wheel are consumed once.
//!
//! Guides: `fixed-timestep-loop--bevyengine-bevy` (sample inputs once per tick, outside the frame) and
//! `bounded-frame-loop--xikhar-papertrails` ("compute input edges once before the update"). Neither says anything about
//! sub-tick taps; that rule is ours.

use glam::Vec2;
use kestrel_proto::{Buttons, PlayerInput, WeaponKind};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

/// Radians of turn per mouse count at sensitivity 1.0 (about 0.126 degrees, a mid-range FPS default).
pub const RAD_PER_COUNT: f32 = 0.0022;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputSettings {
    /// Multiplier on `RAD_PER_COUNT`.
    pub sensitivity: f32,
    pub invert_y: bool,
}
impl Default for InputSettings {
    fn default() -> Self {
        Self { sensitivity: 1.0, invert_y: false }
    }
}

/// Movement keys as a small bit set so sub-tick taps can be remembered.
const FWD: u8 = 1;
const BACK: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

fn move_bit(k: KeyCode) -> Option<u8> {
    match k {
        KeyCode::KeyW | KeyCode::ArrowUp => Some(FWD),
        KeyCode::KeyS | KeyCode::ArrowDown => Some(BACK),
        KeyCode::KeyA | KeyCode::ArrowLeft => Some(LEFT),
        KeyCode::KeyD | KeyCode::ArrowRight => Some(RIGHT),
        _ => None,
    }
}

fn button_bit(k: KeyCode) -> Option<u32> {
    Some(match k {
        KeyCode::Space => Buttons::JUMP,
        KeyCode::ShiftLeft | KeyCode::ShiftRight => Buttons::SPRINT,
        KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::KeyC => Buttons::CROUCH,
        KeyCode::KeyR => Buttons::RELOAD,
        KeyCode::KeyE => Buttons::USE,
        KeyCode::KeyF => Buttons::FLASHLIGHT,
        _ => return None,
    })
}

fn weapon_key(k: KeyCode) -> Option<WeaponKind> {
    Some(match k {
        KeyCode::Digit1 => WeaponKind::PulseRifle,
        KeyCode::Digit2 => WeaponKind::Scattergun,
        KeyCode::Digit3 => WeaponKind::Launcher,
        KeyCode::Digit4 => WeaponKind::GravGauntlet,
        KeyCode::Digit5 => WeaponKind::Fabricator,
        _ => return None,
    })
}

#[derive(Clone, Debug, Default)]
pub struct InputAccum {
    pub settings: InputSettings,
    move_down: u8,
    move_tap: u8,
    held: u32,
    /// Buttons that went down since the last tick (edge), kept even when released again before the tick.
    pressed: u32,
    /// Raw counts since the last tick.
    mouse: (f64, f64),
    select: Option<WeaponKind>,
    wheel: f32,
    /// Look handed to the latest tick (radians); see `interp::late_look`.
    pub last_tick_look: Vec2,
}

impl InputAccum {
    pub fn new(settings: InputSettings) -> Self {
        Self { settings, ..Default::default() }
    }

    pub fn key(&mut self, k: KeyCode, down: bool) {
        if let Some(b) = move_bit(k) {
            if down {
                self.move_down |= b;
                self.move_tap |= b;
            } else {
                self.move_down &= !b;
            }
        }
        if let Some(b) = button_bit(k) {
            self.set_button(b, down);
        }
        if down {
            if let Some(w) = weapon_key(k) {
                self.select = Some(w);
            }
        }
    }

    pub fn mouse_button(&mut self, b: MouseButton, down: bool) {
        match b {
            MouseButton::Left => self.set_button(Buttons::FIRE, down),
            MouseButton::Right => self.set_button(Buttons::ALT_FIRE, down),
            _ => {}
        }
    }

    fn set_button(&mut self, bit: u32, down: bool) {
        if down {
            if self.held & bit == 0 {
                self.pressed |= bit;
            }
            self.held |= bit;
        } else {
            self.held &= !bit;
        }
    }

    pub fn mouse_motion(&mut self, dx: f64, dy: f64) {
        self.mouse.0 += dx;
        self.mouse.1 += dy;
    }

    /// Wheel steps: positive = away from the user = previous weapon... we follow the usual convention that scrolling
    /// up selects the previous weapon, so the sim's `+1 = next` receives the negated value.
    pub fn wheel(&mut self, lines: f32) {
        self.wheel += lines;
    }

    /// Mouse motion collected since the last tick, as radians (x right, y up). Used by the late-look correction and
    /// by the viewmodel sway, which want the freshest motion.
    pub fn pending_look(&self) -> Vec2 {
        self.to_radians(self.mouse)
    }

    fn to_radians(&self, m: (f64, f64)) -> Vec2 {
        let k = RAD_PER_COUNT * self.settings.sensitivity;
        Vec2::new(m.0 as f32 * k, -(m.1 as f32) * k * if self.settings.invert_y { -1.0 } else { 1.0 })
    }

    /// Forget everything held (focus lost, menu opened): no stuck keys.
    pub fn release_all(&mut self) {
        self.move_down = 0;
        self.move_tap = 0;
        self.held = 0;
        self.pressed = 0;
        self.select = None;
        self.wheel = 0.0;
    }

    /// Drop motion and edges without reporting them (while a menu or the pause screen owns the input).
    pub fn discard_pending(&mut self) {
        self.mouse = (0.0, 0.0);
        self.pressed = 0;
        self.move_tap = 0;
        self.select = None;
        self.wheel = 0.0;
    }

    pub fn held_buttons(&self) -> u32 {
        self.held
    }

    /// Consume the mouse motion as radians (free camera).
    pub fn take_look(&mut self) -> Vec2 {
        let l = self.to_radians(self.mouse);
        self.mouse = (0.0, 0.0);
        l
    }

    /// Current movement keys as an axis (x right, y forward) without consuming taps.
    pub fn peek_move(&self) -> Vec2 {
        let m = self.move_down;
        Vec2::new((m & RIGHT != 0) as i32 as f32 - (m & LEFT != 0) as i32 as f32, (m & FWD != 0) as i32 as f32 - (m & BACK != 0) as i32 as f32)
    }

    /// Produce the input for one tick and clear the per-tick accumulators. Call once per simulation tick.
    pub fn take_tick(&mut self) -> PlayerInput {
        let m = self.move_down | self.move_tap;
        let axis = |pos: u8, neg: u8| (m & pos != 0) as i32 as f32 - (m & neg != 0) as i32 as f32;
        let look = self.to_radians(self.mouse);
        let held = Buttons(self.held | self.pressed);
        let input = PlayerInput {
            move_axis: Vec2::new(axis(RIGHT, LEFT), axis(FWD, BACK)),
            look_delta: look,
            held,
            pressed: Buttons(self.pressed),
            select_weapon: self.select.take(),
            weapon_scroll: {
                // Whole steps only; fractional trackpad scrolling accumulates until it makes one.
                let steps = self.wheel.trunc();
                self.wheel -= steps;
                (-steps).clamp(-4.0, 4.0) as i8
            },
        };
        self.mouse = (0.0, 0.0);
        self.pressed = 0;
        self.move_tap = 0;
        self.last_tick_look = look;
        input
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_accumulates_between_ticks_and_resets() {
        let mut i = InputAccum::default();
        i.mouse_motion(10.0, -4.0);
        i.mouse_motion(5.0, 1.0);
        let t = i.take_tick();
        assert!((t.look_delta.x - 15.0 * RAD_PER_COUNT).abs() < 1e-6);
        assert!((t.look_delta.y - 3.0 * RAD_PER_COUNT).abs() < 1e-6, "moving the mouse up (negative dy) looks up");
        let t2 = i.take_tick();
        assert_eq!(t2.look_delta, Vec2::ZERO);
        assert!((i.last_tick_look - Vec2::ZERO).length() < 1e-9);
    }

    #[test]
    fn sensitivity_scales_linearly() {
        let mut a = InputAccum::new(InputSettings { sensitivity: 2.0, invert_y: false });
        a.mouse_motion(100.0, 0.0);
        assert!((a.take_tick().look_delta.x - 200.0 * RAD_PER_COUNT).abs() < 1e-6);
    }

    #[test]
    fn tap_shorter_than_a_tick_still_fires_once() {
        let mut i = InputAccum::default();
        i.mouse_button(MouseButton::Left, true);
        i.mouse_button(MouseButton::Left, false);
        let t = i.take_tick();
        assert!(t.held.has(Buttons::FIRE), "held for the tick");
        assert!(t.pressed.has(Buttons::FIRE), "edge recorded");
        let t2 = i.take_tick();
        assert!(!t2.held.has(Buttons::FIRE) && !t2.pressed.has(Buttons::FIRE));
    }

    #[test]
    fn held_button_reports_edge_only_once() {
        let mut i = InputAccum::default();
        i.mouse_button(MouseButton::Left, true);
        let a = i.take_tick();
        let b = i.take_tick();
        assert!(a.pressed.has(Buttons::FIRE) && a.held.has(Buttons::FIRE));
        assert!(!b.pressed.has(Buttons::FIRE) && b.held.has(Buttons::FIRE));
    }

    #[test]
    fn repeated_down_events_do_not_create_new_edges() {
        let mut i = InputAccum::default();
        i.key(KeyCode::Space, true);
        let _ = i.take_tick();
        i.key(KeyCode::Space, true); // key repeat
        assert!(!i.take_tick().pressed.has(Buttons::JUMP));
    }

    #[test]
    fn movement_axes_and_tap() {
        let mut i = InputAccum::default();
        i.key(KeyCode::KeyW, true);
        i.key(KeyCode::KeyD, true);
        let t = i.take_tick();
        assert_eq!(t.move_axis, Vec2::new(1.0, 1.0));
        i.key(KeyCode::KeyW, false);
        i.key(KeyCode::KeyA, true);
        i.key(KeyCode::KeyA, false); // tap
        let t = i.take_tick();
        // W released, D still held, A tapped within the tick: right and left cancel, nothing forward.
        assert_eq!(t.move_axis, Vec2::ZERO, "{:?}", t.move_axis);
    }

    #[test]
    fn opposite_keys_cancel() {
        let mut i = InputAccum::default();
        i.key(KeyCode::KeyA, true);
        i.key(KeyCode::KeyD, true);
        assert_eq!(i.take_tick().move_axis.x, 0.0);
    }

    #[test]
    fn weapon_select_and_wheel_consumed_once() {
        let mut i = InputAccum::default();
        i.key(KeyCode::Digit3, true);
        assert_eq!(i.take_tick().select_weapon, Some(WeaponKind::Launcher));
        assert_eq!(i.take_tick().select_weapon, None);
        i.wheel(1.0);
        assert_eq!(i.take_tick().weapon_scroll, -1, "scroll up = previous");
        i.wheel(-2.0);
        assert_eq!(i.take_tick().weapon_scroll, 2);
        i.wheel(0.4);
        assert_eq!(i.take_tick().weapon_scroll, 0);
        i.wheel(0.4);
        assert_eq!(i.take_tick().weapon_scroll, 0, "0.8 total, still no step"); // 0.8 left
        i.wheel(0.4);
        assert_eq!(i.take_tick().weapon_scroll, -1, "1.2 total makes a step");
    }

    #[test]
    fn release_all_clears_stuck_keys() {
        let mut i = InputAccum::default();
        i.key(KeyCode::KeyW, true);
        i.mouse_button(MouseButton::Left, true);
        i.release_all();
        let t = i.take_tick();
        assert_eq!(t.move_axis, Vec2::ZERO);
        assert!(!t.held.has(Buttons::FIRE));
    }

    #[test]
    fn pending_look_matches_next_tick() {
        let mut i = InputAccum::default();
        i.mouse_motion(7.0, 3.0);
        let p = i.pending_look();
        assert_eq!(p, i.take_tick().look_delta);
    }
}
