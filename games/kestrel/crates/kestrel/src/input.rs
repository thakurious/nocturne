//! Raw winit input -> one `PlayerInput` per simulation tick.
//!
//! The generic accumulation (rebindable action bindings, sub-tick tap preservation, movement axis, mouse look and
//! wheel) lives in `nocturne_platform::input`; this file only declares Kestrel's action ids/bindings and converts
//! the platform `ActionFrame` into the game's frozen `PlayerInput` contract.
//!
//! * mouse motion is summed between ticks and converted to radians once (`sensitivity` applied here, not in the sim);
//! * a key or button that goes down AND up between two ticks (a tap shorter than 16.7 ms, common with fast clicks at
//!   144 Hz) still reports held for one tick and sets its `pressed` edge, so no click is ever lost;
//! * weapon keys 1 to 5 and the wheel are consumed once.

use glam::Vec2;
use kestrel_proto::{Buttons, PlayerInput, WeaponKind};
use nocturne_platform::input::{ActionId, ActionInput, InputMap, LookSettings};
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

// Kestrel's action ids. They fit the platform's 64-bit held/pressed masks with room to spare.
const ACT_JUMP: ActionId = ActionId(0);
const ACT_SPRINT: ActionId = ActionId(1);
const ACT_CROUCH: ActionId = ActionId(2);
const ACT_RELOAD: ActionId = ActionId(3);
const ACT_USE: ActionId = ActionId(4);
const ACT_FLASHLIGHT: ActionId = ActionId(5);
const ACT_FIRE: ActionId = ActionId(6);
const ACT_ALT_FIRE: ActionId = ActionId(7);

const BUTTON_ACTIONS: &[(ActionId, u32)] = &[
    (ACT_JUMP, Buttons::JUMP),
    (ACT_SPRINT, Buttons::SPRINT),
    (ACT_CROUCH, Buttons::CROUCH),
    (ACT_RELOAD, Buttons::RELOAD),
    (ACT_USE, Buttons::USE),
    (ACT_FLASHLIGHT, Buttons::FLASHLIGHT),
    (ACT_FIRE, Buttons::FIRE),
    (ACT_ALT_FIRE, Buttons::ALT_FIRE),
];

fn kestrel_map() -> InputMap {
    let mut map = InputMap::wasd_and_arrows();
    // Kestrel's sim expects the raw -1..1 per-axis movement vector (diagonals are (1, 1)); keep that contract.
    map.set_normalize_diagonal(false);
    map.bind_key(ACT_JUMP, KeyCode::Space)
        .bind_key(ACT_SPRINT, KeyCode::ShiftLeft)
        .bind_key(ACT_SPRINT, KeyCode::ShiftRight)
        .bind_key(ACT_CROUCH, KeyCode::ControlLeft)
        .bind_key(ACT_CROUCH, KeyCode::ControlRight)
        .bind_key(ACT_CROUCH, KeyCode::KeyC)
        .bind_key(ACT_RELOAD, KeyCode::KeyR)
        .bind_key(ACT_USE, KeyCode::KeyE)
        .bind_key(ACT_FLASHLIGHT, KeyCode::KeyF)
        .bind_mouse(ACT_FIRE, MouseButton::Left)
        .bind_mouse(ACT_ALT_FIRE, MouseButton::Right);
    map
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

#[derive(Clone, Debug)]
pub struct InputAccum {
    pub settings: InputSettings,
    core: ActionInput,
    select: Option<WeaponKind>,
    wheel: f32,
    /// Look handed to the latest tick (radians); see `interp::late_look`.
    pub last_tick_look: Vec2,
}

impl Default for InputAccum {
    fn default() -> Self {
        Self::new(InputSettings::default())
    }
}

impl InputAccum {
    pub fn new(settings: InputSettings) -> Self {
        let look = LookSettings {
            sensitivity: settings.sensitivity,
            invert_y: settings.invert_y,
            rad_per_count: RAD_PER_COUNT,
        };
        Self {
            settings,
            core: ActionInput::new(kestrel_map(), look),
            select: None,
            wheel: 0.0,
            last_tick_look: Vec2::ZERO,
        }
    }

    fn kestrel_look(&self) -> LookSettings {
        LookSettings {
            sensitivity: self.settings.sensitivity,
            invert_y: self.settings.invert_y,
            rad_per_count: RAD_PER_COUNT,
        }
    }

    fn sync_look(&mut self) {
        self.core.set_look(self.kestrel_look());
    }

    pub fn key(&mut self, k: KeyCode, down: bool) {
        self.core.on_key(k, down);
        if down {
            if let Some(w) = weapon_key(k) {
                self.select = Some(w);
            }
        }
    }

    pub fn mouse_button(&mut self, b: MouseButton, down: bool) {
        self.core.on_mouse_button(b, down);
    }

    pub fn mouse_motion(&mut self, dx: f64, dy: f64) {
        self.core.on_mouse_motion(dx, dy);
    }

    /// Wheel steps: positive = away from the user = previous weapon... we follow the usual convention that scrolling
    /// up selects the previous weapon, so the sim's `+1 = next` receives the negated value.
    pub fn wheel(&mut self, lines: f32) {
        self.core.on_wheel(lines);
    }

    /// Mouse motion collected since the last tick, as radians (x right, y up). Used by the late-look correction and
    /// by the viewmodel sway, which want the freshest motion.
    pub fn pending_look(&self) -> Vec2 {
        self.core.pending_look_with(self.kestrel_look())
    }

    /// Forget everything held (focus lost, menu opened): no stuck keys.
    pub fn release_all(&mut self) {
        self.core.clear_all();
        self.select = None;
        self.wheel = 0.0;
    }

    /// Drop motion and edges without reporting them (while a menu or the pause screen owns the input).
    pub fn discard_pending(&mut self) {
        self.core.discard_pending();
        self.select = None;
        self.wheel = 0.0;
    }

    pub fn held_buttons(&self) -> u32 {
        let mut bits = 0u32;
        for &(action, button) in BUTTON_ACTIONS {
            if self.core.is_action_held(action) {
                bits |= button;
            }
        }
        bits
    }

    /// Consume the mouse motion as radians (free camera).
    pub fn take_look(&mut self) -> Vec2 {
        self.sync_look();
        self.core.take_look()
    }

    /// Current movement keys as an axis (x right, y forward) without consuming taps.
    pub fn peek_move(&self) -> Vec2 {
        self.core.peek_move()
    }

    /// Produce the input for one tick and clear the per-tick accumulators. Call once per simulation tick.
    pub fn take_tick(&mut self) -> PlayerInput {
        self.sync_look();
        let frame = self.core.take_tick();
        let held = buttons_from_mask(frame.held_mask);
        let pressed = buttons_from_mask(frame.pressed_mask);
        let look = frame.look_delta;
        let input = PlayerInput {
            move_axis: frame.move_axis,
            look_delta: frame.look_delta,
            held: Buttons(held),
            pressed: Buttons(pressed),
            select_weapon: self.select.take(),
            weapon_scroll: {
                // Whole steps only; fractional trackpad scrolling accumulates until it makes one.
                self.wheel += frame.wheel;
                let steps = self.wheel.trunc();
                self.wheel -= steps;
                (-steps).clamp(-4.0, 4.0) as i8
            },
        };
        self.last_tick_look = look;
        input
    }
}

fn buttons_from_mask(mask: u64) -> u32 {
    let mut bits = 0u32;
    for &(action, button) in BUTTON_ACTIONS {
        if (action.0 as usize) < 64 && (mask >> action.0) & 1 != 0 {
            bits |= button;
        }
    }
    bits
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
