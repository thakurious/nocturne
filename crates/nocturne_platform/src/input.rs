//! Generic, rebindable action input accumulator shared by any 3D game.
//!
//! Raw window events arrive at frame rate (or faster); simulation runs on a fixed tick. This module turns the raw
//! stream into one [`ActionFrame`] per tick:
//! - bindings map keys/mouse buttons to [`ActionId`]s (up to 64 actions fit in a `u64` bit mask);
//! - movement is a configurable 4-way axis (`forward`, `backward`, `left`, `right`), defaulting to WASD + arrows,
//!   and is normalised on diagonals unless disabled;
//! - a key/button pressed AND released between two ticks (a sub-tick tap) still reports held + pressed for that
//!   tick, so fast clicks are never lost;
//! - mouse motion accumulates in counts and converts to radians once per tick using [`LookSettings`].

use glam::Vec2;
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

/// Stable identifier for one action. Ids 0..64 can be tracked in the `u64` masks on [`ActionFrame`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActionId(pub u16);

/// One physical input source that can be bound to an action or a movement direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputBinding {
    Key(KeyCode),
    Mouse(MouseButton),
}

const FWD: u8 = 1;
const BACK: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

/// Action bindings plus the configurable 4-way movement axis.
#[derive(Clone, Debug)]
pub struct InputMap {
    /// Binding -> action pairs. Each physical binding maps to at most one action; one action may have several bindings.
    bindings: Vec<(InputBinding, ActionId)>,
    pub forward: Vec<InputBinding>,
    pub backward: Vec<InputBinding>,
    pub left: Vec<InputBinding>,
    pub right: Vec<InputBinding>,
    /// When true (the default), diagonal movement axes are normalised to unit length.
    normalize_diagonal: bool,
}

impl Default for InputMap {
    fn default() -> Self {
        Self::wasd_and_arrows()
    }
}

impl InputMap {
    /// Default movement bindings: W/S/A/D plus the arrow keys, no action bindings yet.
    pub fn wasd_and_arrows() -> Self {
        use InputBinding::Key;
        Self {
            bindings: Vec::new(),
            forward: vec![Key(KeyCode::KeyW), Key(KeyCode::ArrowUp)],
            backward: vec![Key(KeyCode::KeyS), Key(KeyCode::ArrowDown)],
            left: vec![Key(KeyCode::KeyA), Key(KeyCode::ArrowLeft)],
            right: vec![Key(KeyCode::KeyD), Key(KeyCode::ArrowRight)],
            normalize_diagonal: true,
        }
    }

    /// Add a binding, replacing whatever action that physical binding previously triggered.
    pub fn bind(&mut self, binding: InputBinding, action: ActionId) -> &mut Self {
        if let Some(entry) = self.bindings.iter_mut().find(|(b, _)| *b == binding) {
            entry.1 = action;
        } else {
            self.bindings.push((binding, action));
        }
        self
    }

    /// Add a key binding for an action (keeps any other bindings the action already has).
    pub fn bind_key(&mut self, action: ActionId, key: KeyCode) -> &mut Self {
        self.bind(InputBinding::Key(key), action)
    }

    /// Add a mouse-button binding for an action (keeps any other bindings the action already has).
    pub fn bind_mouse(&mut self, action: ActionId, button: MouseButton) -> &mut Self {
        self.bind(InputBinding::Mouse(button), action)
    }

    /// Replace every existing binding of `action` with the single `binding` (standard rebinding).
    pub fn rebind(&mut self, action: ActionId, binding: InputBinding) -> &mut Self {
        self.bindings.retain(|(_, a)| *a != action);
        self.bind(binding, action)
    }

    /// Remove every binding of an action.
    pub fn unbind_action(&mut self, action: ActionId) -> &mut Self {
        self.bindings.retain(|(_, a)| *a != action);
        self
    }

    /// Remove the binding attached to one physical input.
    pub fn unbind_binding(&mut self, binding: InputBinding) -> &mut Self {
        self.bindings.retain(|(b, _)| *b != binding);
        self
    }

    /// The action currently triggered by `binding`, if any.
    pub fn action_for(&self, binding: InputBinding) -> Option<ActionId> {
        self.bindings.iter().find(|(b, _)| *b == binding).map(|(_, a)| *a)
    }

    /// All physical bindings currently attached to `action`.
    pub fn bindings_for(&self, action: ActionId) -> Vec<InputBinding> {
        self.bindings.iter().filter(|(_, a)| *a == action).map(|(b, _)| *b).collect()
    }

    /// Enable/disable diagonal normalization (default enabled).
    pub fn set_normalize_diagonal(&mut self, normalize: bool) -> &mut Self {
        self.normalize_diagonal = normalize;
        self
    }

    pub fn normalize_diagonal(&self) -> bool {
        self.normalize_diagonal
    }

    fn movement_dirs(&self, binding: InputBinding) -> u8 {
        let mut dirs = 0;
        if self.forward.contains(&binding) {
            dirs |= FWD;
        }
        if self.backward.contains(&binding) {
            dirs |= BACK;
        }
        if self.left.contains(&binding) {
            dirs |= LEFT;
        }
        if self.right.contains(&binding) {
            dirs |= RIGHT;
        }
        dirs
    }
}

/// Mouse-look conversion settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookSettings {
    /// Multiplier applied to `rad_per_count`.
    pub sensitivity: f32,
    /// Flip vertical look (positive mouse-y becomes look-up instead of look-down).
    pub invert_y: bool,
    /// Radians of turn per mouse count at sensitivity 1.0.
    pub rad_per_count: f32,
}

impl Default for LookSettings {
    fn default() -> Self {
        Self { sensitivity: 1.0, invert_y: false, rad_per_count: 0.0022 }
    }
}

impl LookSettings {
    /// Convert accumulated mouse counts into `(dyaw, dpitch)` radians.
    pub fn to_radians(&self, dx: f64, dy: f64) -> Vec2 {
        let k = self.rad_per_count * self.sensitivity;
        Vec2::new(dx as f32 * k, -(dy as f32) * k * if self.invert_y { -1.0 } else { 1.0 })
    }
}

/// Output of one [`ActionInput::take_tick`] call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActionFrame {
    /// Movement axis (x right, y forward), normalised when its length exceeds 1.0 by default.
    pub move_axis: Vec2,
    /// Mouse look in radians as `(dyaw, dpitch)`.
    pub look_delta: Vec2,
    /// Wheel delta accumulated since the previous tick (raw lines/pixels as supplied).
    pub wheel: f32,
    /// Actions held for this tick, including sub-tick taps.
    pub held_mask: u64,
    /// Actions that went down since the previous tick.
    pub pressed_mask: u64,
}

impl ActionFrame {
    /// Whether the action is held for this tick (includes sub-tick taps).
    pub fn is_held(&self, action: ActionId) -> bool {
        action_bit(action) & self.held_mask != 0
    }

    /// Whether the action had a down edge since the previous tick.
    pub fn was_pressed(&self, action: ActionId) -> bool {
        action_bit(action) & self.pressed_mask != 0
    }
}

fn action_bit(action: ActionId) -> u64 {
    if (action.0 as usize) < 64 { 1u64 << (action.0 as u32) } else { 0 }
}

/// Accumulates raw input events between ticks and produces an [`ActionFrame`] per tick.
#[derive(Clone, Debug)]
pub struct ActionInput {
    map: InputMap,
    look: LookSettings,
    /// Physical bindings currently held down.
    down: Vec<InputBinding>,
    /// Action edges since the last tick, including taps released before the tick.
    pressed_mask: u64,
    /// Movement directions pressed since the last tick, including sub-tick taps.
    move_tap: u8,
    /// Raw mouse counts since the last tick.
    mouse: (f64, f64),
    /// Raw wheel delta since the last tick.
    wheel: f32,
    last_tick_look: Vec2,
}

impl Default for ActionInput {
    fn default() -> Self {
        Self::new(InputMap::default(), LookSettings::default())
    }
}

impl ActionInput {
    pub fn new(map: InputMap, look: LookSettings) -> Self {
        Self {
            map,
            look,
            down: Vec::new(),
            pressed_mask: 0,
            move_tap: 0,
            mouse: (0.0, 0.0),
            wheel: 0.0,
            last_tick_look: Vec2::ZERO,
        }
    }

    pub fn map(&self) -> &InputMap {
        &self.map
    }

    pub fn map_mut(&mut self) -> &mut InputMap {
        &mut self.map
    }

    pub fn set_map(&mut self, map: InputMap) {
        self.map = map;
    }

    pub fn look(&self) -> &LookSettings {
        &self.look
    }

    pub fn look_mut(&mut self) -> &mut LookSettings {
        &mut self.look
    }

    pub fn set_look(&mut self, look: LookSettings) {
        self.look = look;
    }

    /// Feed a key event. Repeated down events while the key is held do not create new edges.
    pub fn on_key(&mut self, key: KeyCode, down: bool) {
        self.on_binding(InputBinding::Key(key), down);
    }

    /// Feed a mouse button event.
    pub fn on_mouse_button(&mut self, button: MouseButton, down: bool) {
        self.on_binding(InputBinding::Mouse(button), down);
    }

    fn on_binding(&mut self, binding: InputBinding, down: bool) {
        if down {
            if self.down.contains(&binding) {
                return;
            }
            self.down.push(binding);
            if let Some(action) = self.map.action_for(binding) {
                let bit = action_bit(action);
                if bit != 0 {
                    let other_held = self.down.iter().any(|b| {
                        *b != binding && self.map.action_for(*b) == Some(action)
                    });
                    if !other_held {
                        self.pressed_mask |= bit;
                    }
                }
            }
            let dirs = self.map.movement_dirs(binding);
            if dirs != 0 {
                self.move_tap |= dirs;
            }
        } else if let Some(pos) = self.down.iter().position(|b| *b == binding) {
            self.down.remove(pos);
        }
    }

    /// Feed raw mouse motion in counts. Accumulated until the next tick.
    pub fn on_mouse_motion(&mut self, dx: f64, dy: f64) {
        self.mouse.0 += dx;
        self.mouse.1 += dy;
    }

    /// Feed a wheel delta. Accumulated until the next tick.
    pub fn on_wheel(&mut self, delta: f32) {
        self.wheel += delta;
    }

    /// Forget all held bindings and pending edges/motion (for focus loss or menu capture).
    pub fn clear_all(&mut self) {
        self.down.clear();
        self.pressed_mask = 0;
        self.move_tap = 0;
        self.mouse = (0.0, 0.0);
        self.wheel = 0.0;
    }

    /// Drop unread motion/edges/wheel without releasing held bindings (while a menu owns input).
    pub fn discard_pending(&mut self) {
        self.pressed_mask = 0;
        self.move_tap = 0;
        self.mouse = (0.0, 0.0);
        self.wheel = 0.0;
    }

    /// Whether `action` is physically held right now (not including a tap already released).
    pub fn is_action_held(&self, action: ActionId) -> bool {
        let bit = action_bit(action);
        bit != 0 && self.physical_held_mask() & bit != 0
    }

    /// Current physical movement axis without pending taps and without normalisation.
    pub fn peek_move(&self) -> Vec2 {
        let m = self.physical_move_dirs();
        Vec2::new(axis_bits(m, RIGHT, LEFT), axis_bits(m, FWD, BACK))
    }

    fn physical_held_mask(&self) -> u64 {
        let mut mask = 0u64;
        for binding in &self.down {
            if let Some(action) = self.map.action_for(*binding) {
                mask |= action_bit(action);
            }
        }
        mask
    }

    fn physical_move_dirs(&self) -> u8 {
        let mut dirs = 0u8;
        for binding in &self.down {
            dirs |= self.map.movement_dirs(*binding);
        }
        dirs
    }

    /// Mouse motion collected since the last tick, in radians (does not clear it).
    pub fn pending_look(&self) -> Vec2 {
        self.pending_look_with(self.look)
    }

    /// Like [`pending_look`](Self::pending_look) using caller-supplied settings (for games whose sensitivity is
    /// stored in their own settings struct).
    pub fn pending_look_with(&self, look: LookSettings) -> Vec2 {
        look.to_radians(self.mouse.0, self.mouse.1)
    }

    /// Consume the pending mouse motion as radians without updating `last_tick_look`.
    pub fn take_look(&mut self) -> Vec2 {
        let look = self.pending_look();
        self.mouse = (0.0, 0.0);
        look
    }

    /// Look reported by the most recent [`take_tick`](Self::take_tick) call.
    pub fn last_tick_look(&self) -> Vec2 {
        self.last_tick_look
    }

    /// Produce the frame for one simulation tick and clear per-tick accumulators.
    pub fn take_tick(&mut self) -> ActionFrame {
        let physical = self.physical_held_mask();
        let pressed_mask = self.pressed_mask;
        let held_mask = physical | pressed_mask;

        let move_bits = self.physical_move_dirs() | self.move_tap;
        let mut axis = Vec2::new(axis_bits(move_bits, RIGHT, LEFT), axis_bits(move_bits, FWD, BACK));
        if self.map.normalize_diagonal && axis.length_squared() > 1.0 {
            axis = axis.normalize();
        }

        let look = self.pending_look();
        let wheel = self.wheel;

        self.mouse = (0.0, 0.0);
        self.wheel = 0.0;
        self.pressed_mask = 0;
        self.move_tap = 0;
        self.last_tick_look = look;

        ActionFrame { move_axis: axis, look_delta: look, wheel, held_mask, pressed_mask }
    }
}

fn axis_bits(bits: u8, pos: u8, neg: u8) -> f32 {
    (bits & pos != 0) as i32 as f32 - (bits & neg != 0) as i32 as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRE: ActionId = ActionId(0);
    const JUMP: ActionId = ActionId(1);
    const USE: ActionId = ActionId(2);

    fn fps_map() -> InputMap {
        let mut map = InputMap::wasd_and_arrows();
        map.bind_mouse(FIRE, MouseButton::Left)
            .bind_key(JUMP, KeyCode::Space)
            .bind_key(USE, KeyCode::KeyE);
        map
    }

    #[test]
    fn subtick_tap_preserves_held_and_pressed_once() {
        let mut input = ActionInput::new(fps_map(), LookSettings::default());
        input.on_key(KeyCode::Space, true);
        input.on_key(KeyCode::Space, false);
        let t = input.take_tick();
        assert!(t.is_held(JUMP), "held for one tick even though released before the tick");
        assert!(t.was_pressed(JUMP), "tap edge recorded");
        let t2 = input.take_tick();
        assert!(!t2.is_held(JUMP) && !t2.was_pressed(JUMP), "reported once, then clear");
    }

    #[test]
    fn held_action_reports_edge_only_once_and_repeats_do_not_retrigger() {
        let mut input = ActionInput::new(fps_map(), LookSettings::default());
        input.on_mouse_button(MouseButton::Left, true);
        let a = input.take_tick();
        input.on_mouse_button(MouseButton::Left, true); // repeat while held
        let b = input.take_tick();
        assert!(a.is_held(FIRE) && a.was_pressed(FIRE));
        assert!(b.is_held(FIRE) && !b.was_pressed(FIRE));
    }

    #[test]
    fn diagonal_movement_is_normalised() {
        let mut input = ActionInput::new(InputMap::default(), LookSettings::default());
        input.on_key(KeyCode::KeyW, true);
        input.on_key(KeyCode::KeyD, true);
        let t = input.take_tick();
        assert!(t.move_axis.length() <= 1.0001, "length {}", t.move_axis.length());
        assert!((t.move_axis.x - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        assert!((t.move_axis.y - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
    }

    #[test]
    fn movement_cancels_opposites_and_taps_count_for_one_tick() {
        let mut input = ActionInput::new(InputMap::default(), LookSettings::default());
        input.on_key(KeyCode::KeyA, true);
        input.on_key(KeyCode::KeyD, true);
        assert_eq!(input.take_tick().move_axis.x, 0.0);
        input.on_key(KeyCode::KeyA, false);
        input.on_key(KeyCode::KeyD, false);

        input.on_key(KeyCode::KeyW, true);
        input.on_key(KeyCode::KeyD, true);
        let t = input.take_tick();
        assert!(t.move_axis.x > 0.0 && t.move_axis.y > 0.0);

        input.on_key(KeyCode::KeyW, false);
        input.on_key(KeyCode::KeyD, false);
        input.on_key(KeyCode::KeyS, true);
        input.on_key(KeyCode::KeyS, false); // sub-tick movement tap
        let t2 = input.take_tick();
        assert_eq!(t2.move_axis, Vec2::new(0.0, -1.0));
        assert_eq!(input.take_tick().move_axis, Vec2::ZERO);
    }

    #[test]
    fn multiple_bindings_keep_action_held_until_all_released() {
        let mut map = InputMap::wasd_and_arrows();
        map.bind_key(FIRE, KeyCode::KeyF).bind_mouse(FIRE, MouseButton::Left);
        let mut input = ActionInput::new(map, LookSettings::default());
        input.on_key(KeyCode::KeyF, true);
        input.on_mouse_button(MouseButton::Left, true);
        input.on_key(KeyCode::KeyF, false);
        let t = input.take_tick();
        assert!(t.is_held(FIRE));
        assert!(t.was_pressed(FIRE), "edge comes from the first binding down");
        assert!(input.is_action_held(FIRE));
        input.on_mouse_button(MouseButton::Left, false);
        let t2 = input.take_tick();
        assert!(!t2.is_held(FIRE));
    }

    #[test]
    fn rebinding_action_to_key_and_mouse() {
        let mut map = fps_map();
        map.rebind(JUMP, InputBinding::Key(KeyCode::KeyK));
        let mut input = ActionInput::new(map.clone(), LookSettings::default());
        input.on_key(KeyCode::Space, true);
        assert!(!input.take_tick().is_held(JUMP), "old binding must be removed");
        input.on_key(KeyCode::KeyK, true);
        assert!(input.take_tick().was_pressed(JUMP));

        // Rebind to a mouse button as well.
        map.rebind(JUMP, InputBinding::Mouse(MouseButton::Right));
        let mut input = ActionInput::new(map, LookSettings::default());
        input.on_key(KeyCode::KeyK, true);
        assert!(!input.take_tick().was_pressed(JUMP));
        input.on_mouse_button(MouseButton::Right, true);
        assert!(input.take_tick().was_pressed(JUMP));
    }

    #[test]
    fn binding_lookup_and_unbind() {
        let mut map = fps_map();
        assert_eq!(map.action_for(InputBinding::Key(KeyCode::KeyE)), Some(USE));
        assert_eq!(map.bindings_for(JUMP), vec![InputBinding::Key(KeyCode::Space)]);
        map.unbind_action(USE);
        assert_eq!(map.action_for(InputBinding::Key(KeyCode::KeyE)), None);
        map.bind_key(JUMP, KeyCode::KeyW);
        assert_eq!(map.action_for(InputBinding::Key(KeyCode::Space)), Some(JUMP));
        map.unbind_binding(InputBinding::Key(KeyCode::Space));
        assert_eq!(map.action_for(InputBinding::Key(KeyCode::Space)), None);
        assert_eq!(map.action_for(InputBinding::Key(KeyCode::KeyW)), Some(JUMP));
    }

    #[test]
    fn look_settings_sensitivity_and_invert_y() {
        let base = LookSettings::default();
        let mut input = ActionInput::new(fps_map(), base);
        input.on_mouse_motion(10.0, -4.0);
        let t = input.take_tick();
        assert!((t.look_delta.x - 10.0 * base.rad_per_count).abs() < 1e-6);
        assert!((t.look_delta.y - 4.0 * base.rad_per_count).abs() < 1e-6, "mouse up looks up");

        input.set_look(LookSettings { sensitivity: 2.0, ..base });
        input.on_mouse_motion(100.0, 0.0);
        assert!((input.take_tick().look_delta.x - 200.0 * base.rad_per_count).abs() < 1e-6);

        input.set_look(LookSettings { sensitivity: 1.0, invert_y: true, ..base });
        input.on_mouse_motion(0.0, -4.0);
        assert!((input.take_tick().look_delta.y + 4.0 * base.rad_per_count).abs() < 1e-6, "invert_y flips pitch");
    }

    #[test]
    fn pending_look_last_tick_look_and_take_look() {
        let mut input = ActionInput::default();
        input.on_mouse_motion(7.0, 3.0);
        let pending = input.pending_look();
        let t = input.take_tick();
        assert_eq!(pending, t.look_delta);
        assert_eq!(input.last_tick_look(), t.look_delta);
        assert_eq!(input.pending_look(), Vec2::ZERO);
        assert_eq!(input.last_tick_look().y, t.look_delta.y, "last_tick_look persists until next tick");

        input.on_mouse_motion(5.0, 0.0);
        let taken = input.take_look();
        assert_eq!(taken.x, 5.0 * LookSettings::default().rad_per_count);
        assert_eq!(input.pending_look(), Vec2::ZERO);
        assert_eq!(input.take_tick().look_delta, Vec2::ZERO);
    }

    #[test]
    fn clear_all_drops_held_taps_motion_and_wheel() {
        let mut input = ActionInput::new(fps_map(), LookSettings::default());
        input.on_key(KeyCode::KeyW, true);
        input.on_mouse_button(MouseButton::Left, true);
        input.on_mouse_motion(20.0, 5.0);
        input.on_wheel(3.0);
        input.clear_all();
        let t = input.take_tick();
        assert_eq!(t.move_axis, Vec2::ZERO);
        assert!(!t.is_held(FIRE) && !t.was_pressed(FIRE));
        assert_eq!(t.look_delta, Vec2::ZERO);
        assert_eq!(t.wheel, 0.0);
        assert!(!input.is_action_held(FIRE));
    }

    #[test]
    fn wheel_accumulates_and_is_consumed_once() {
        let mut input = ActionInput::default();
        input.on_wheel(1.0);
        input.on_wheel(0.25);
        assert_eq!(input.take_tick().wheel, 1.25);
        assert_eq!(input.take_tick().wheel, 0.0);
    }

    #[test]
    fn discard_pending_keeps_held_but_drops_edges() {
        let mut input = ActionInput::new(fps_map(), LookSettings::default());
        input.on_key(KeyCode::Space, true);
        input.on_mouse_motion(5.0, 0.0);
        input.discard_pending();
        let t = input.take_tick();
        assert!(t.is_held(JUMP), "held state kept");
        assert!(!t.was_pressed(JUMP), "edge dropped");
        assert_eq!(t.look_delta, Vec2::ZERO);
    }

    #[test]
    fn action_ids_beyond_mask_cap_do_not_panic() {
        let mut map = InputMap::default();
        map.bind_key(ActionId(70), KeyCode::KeyQ);
        let mut input = ActionInput::new(map, LookSettings::default());
        input.on_key(KeyCode::KeyQ, true);
        let t = input.take_tick();
        assert!(!t.is_held(ActionId(70)) && !t.was_pressed(ActionId(70)));
    }

    #[test]
    fn peek_move_is_physical_and_unnormalised() {
        let mut input = ActionInput::default();
        input.on_key(KeyCode::KeyW, true);
        input.on_key(KeyCode::KeyD, true);
        assert_eq!(input.peek_move(), Vec2::new(1.0, 1.0));
        input.on_key(KeyCode::KeyW, false);
        assert_eq!(input.peek_move(), Vec2::new(1.0, 0.0));
        input.on_key(KeyCode::KeyS, true);
        input.on_key(KeyCode::KeyS, false);
        assert_eq!(input.peek_move(), Vec2::new(1.0, 0.0), "taps not visible in peek_move");
    }

    #[test]
    fn diagonal_normalization_can_be_disabled() {
        let mut map = InputMap::default();
        map.set_normalize_diagonal(false);
        let mut input = ActionInput::new(map, LookSettings::default());
        input.on_key(KeyCode::KeyW, true);
        input.on_key(KeyCode::KeyD, true);
        assert_eq!(input.take_tick().move_axis, Vec2::new(1.0, 1.0));
    }
}
