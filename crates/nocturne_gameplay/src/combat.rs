//! Engine-generic action-combat timeline: data-driven attack/dodge/parry definitions, a fixed-horizon input
//! buffer that keeps recording during hitstop, a combatant state machine with cancel windows, stamina and poise,
//! and a strict-priority incoming-hit resolver (i-frames, parry, guard/guard-break, hit/stance-break).
//!
//! The module is pure data and deterministic fixed-step state: no game types, no rendering, no randomness, no
//! panics on degenerate input. All durations are seconds at the simulation step (`nocturne_core::SIM_DT`, 1/60 s).

use crate::interp::wrap_pi;
use glam::{Vec2, Vec3};

/// Default input-buffer horizon in seconds (200 ms at 60 Hz captures four late/recovery presses and survives a
/// heavy 130-170 ms hitstop).
pub const INPUT_BUFFER_HORIZON_S: f32 = 0.20;

/// Calibrated light-attack hitstop (55 ms).
pub const LIGHT_HITSTOP_S: f32 = 0.055;
/// Calibrated heavy-attack hitstop (95 ms).
pub const HEAVY_HITSTOP_S: f32 = 0.095;
/// Calibrated parry / deflect hitstop (130 ms).
pub const PARRY_HITSTOP_S: f32 = 0.130;
/// Calibrated stance-break hitstop (130 ms); light hits that break poise still read as heavy.
pub const STANCE_BREAK_HITSTOP_S: f32 = 0.130;
/// Poise damage a successful parry inflicts on the attacker.
pub const PARRY_POISE_DAMAGE: f32 = 80.0;
/// Short interrupt stagger applied to a parried attacker whose poise survives the parry.
pub const PARRY_INTERRUPT_STAGGER_S: f32 = 0.45;
/// Defenders receive a shorter hitstop than the attacker, so the blow feels like it belongs to the attacker.
pub const DEFENDER_HITSTOP_SCALE: f32 = 0.65;
/// Guarding reduces hitstop further than a clean hit.
pub const BLOCK_HITSTOP_SCALE: f32 = 0.45;

const EPS: f32 = 1e-4;
const MAX_BUFFER_ENTRIES: usize = 64;

fn fin(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn fin_nonneg(v: f32) -> f32 {
    fin(v, 0.0).max(0.0)
}

fn finite_vec3(v: Vec3) -> Vec3 {
    if v.is_finite() {
        v
    } else {
        Vec3::ZERO
    }
}

fn horizontal_dir(v: Vec3) -> Vec3 {
    let h = Vec3::new(fin(v.x, 0.0), 0.0, fin(v.z, 0.0));
    let len = h.length();
    if len.is_finite() && len > 1e-6 {
        h / len
    } else {
        Vec3::ZERO
    }
}

/// Stable identifier for a [`CombatActionDef`]. The low ids are conventional so idle inputs resolve without an
/// extra binding table; game-specific combos/skills use explicit ids referenced by [`CancelKind::ComboChain`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CombatActionId(pub u32);

impl CombatActionId {
    /// Id of the primary light-attack action (`CombatInput::LightAttack`).
    pub const LIGHT_ATTACK: Self = Self(1);
    /// Id of the primary heavy-attack action (`CombatInput::HeavyAttack`).
    pub const HEAVY_ATTACK: Self = Self(2);
    /// Id of the dodge/roll action (`CombatInput::Dodge`).
    pub const DODGE: Self = Self(3);
    /// Id of the parry/deflect action (`CombatInput::Parry`).
    pub const PARRY: Self = Self(4);
    /// First id used by `CombatInput::Skill(index)` (`skill(0) == 100`).
    pub const SKILL_BASE: u32 = 100;

    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    /// Action id resolved from `CombatInput::Skill(index)`.
    pub const fn skill(index: u32) -> Self {
        Self(Self::SKILL_BASE.saturating_add(index))
    }
}

/// Discrete player/creature input event. `Dodge::dir_local` is a local-space 2D direction (x = right, y = forward
/// or any convention the game chooses; the combat state stores it verbatim after sanitising non-finite values).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CombatInput {
    LightAttack,
    HeavyAttack,
    Dodge { dir_local: Vec2 },
    GuardHold,
    Parry,
    Skill(u32),
}

impl CombatInput {
    /// Conventional action id used when starting from an idle state. `GuardHold` is a held guard state rather than
    /// an action, so it returns `None`.
    pub fn action_id(&self) -> Option<CombatActionId> {
        match self {
            CombatInput::LightAttack => Some(CombatActionId::LIGHT_ATTACK),
            CombatInput::HeavyAttack => Some(CombatActionId::HEAVY_ATTACK),
            CombatInput::Dodge { .. } => Some(CombatActionId::DODGE),
            CombatInput::Parry => Some(CombatActionId::PARRY),
            CombatInput::GuardHold => None,
            CombatInput::Skill(index) => Some(CombatActionId::skill(*index)),
        }
    }

    /// True for offensive inputs that can chain through a [`CancelKind::ComboChain`] window.
    pub fn is_attack(&self) -> bool {
        matches!(self, CombatInput::LightAttack | CombatInput::HeavyAttack | CombatInput::Skill(_))
    }

    fn sanitized(self) -> Self {
        match self {
            CombatInput::Dodge { dir_local } => CombatInput::Dodge {
                dir_local: Vec2::new(fin(dir_local.x, 0.0), fin(dir_local.y, 0.0)),
            },
            other => other,
        }
    }
}

/// One timestamped entry in [`InputBuffer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BufferedInput {
    pub input: CombatInput,
    pub timestamp_s: f32,
}

/// Fixed-horizon FIFO input buffer. Inputs are stamped on the buffer's own clock, which keeps advancing during
/// hitstop (so the buffer ages in real time even when the combatant's action clock is frozen). Matching pops the
/// oldest unexpired entry; expired entries are pruned automatically on push, advance and consume.
#[derive(Clone, Debug, PartialEq)]
pub struct InputBuffer {
    pub horizon_s: f32,
    clock_s: f32,
    entries: Vec<BufferedInput>,
}

impl Default for InputBuffer {
    fn default() -> Self {
        Self::new(INPUT_BUFFER_HORIZON_S)
    }
}

impl InputBuffer {
    pub fn new(horizon_s: f32) -> Self {
        Self { horizon_s: fin_nonneg(horizon_s), clock_s: 0.0, entries: Vec::new() }
    }

    /// Current timestamp of the buffer clock in seconds.
    pub fn clock_s(&self) -> f32 {
        self.clock_s
    }

    /// Number of unexpired entries currently stored.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Copyable view of the unexpired entries, oldest first.
    pub fn entries(&self) -> &[BufferedInput] {
        &self.entries
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Record `input` at the current buffer timestamp. Inputs are pruned to the fixed horizon and the queue is
    /// bounded so hostile input spam cannot grow memory without limit.
    pub fn push(&mut self, input: CombatInput) {
        self.prune();
        if self.entries.len() >= MAX_BUFFER_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push(BufferedInput { input: input.sanitized(), timestamp_s: self.clock_s });
    }

    /// Advance the buffer clock and prune entries older than `horizon_s`. Non-finite/negative `dt` is ignored.
    pub fn advance(&mut self, dt: f32) {
        let dt = fin_nonneg(dt);
        if dt > 0.0 {
            self.clock_s = (self.clock_s + dt).min(f32::MAX);
        }
        self.prune();
    }

    /// Remove entries whose age exceeds the buffer horizon.
    pub fn prune(&mut self) {
        let horizon = fin_nonneg(self.horizon_s);
        let clock = self.clock_s;
        self.entries.retain(|e| clock - e.timestamp_s <= horizon + 1e-6);
    }

    /// Pop the oldest unexpired input matching `predicate`, after pruning expired entries.
    pub fn consume_matching<F>(&mut self, mut predicate: F) -> Option<CombatInput>
    where
        F: FnMut(&CombatInput) -> bool,
    {
        self.prune();
        let index = self.entries.iter().position(|e| predicate(&e.input))?;
        Some(self.entries.remove(index).input)
    }

    /// Inspect the oldest unexpired input matching `predicate` without consuming it.
    pub fn peek_matching<F>(&mut self, mut predicate: F) -> Option<CombatInput>
    where
        F: FnMut(&CombatInput) -> bool,
    {
        self.prune();
        self.entries.iter().find(|e| predicate(&e.input)).map(|e| e.input)
    }
}

/// Phase of an action timeline at a given clip/action time. `Finished` is also reported when idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActionPhase {
    Windup,
    Active,
    Recovery,
    #[default]
    Finished,
}

/// What a [`CancelWindow`] permits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelKind {
    /// Buffered `Dodge` may start the conventional dodge action.
    Dodge,
    /// Buffered attack input may chain into this specific action id.
    ComboChain(CombatActionId),
    /// Buffered `Parry` may start the conventional parry action.
    Parry,
    /// Movement cancelling is legal during this window (reported as `move_cancel_allowed`; no action starts).
    Move,
}

/// A timing window within an action where another action (or movement) may interrupt the recovery/tail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CancelWindow {
    pub kind: CancelKind,
    pub start_s: f32,
    pub end_s: f32,
}

impl CancelWindow {
    pub fn new(kind: CancelKind, start_s: f32, end_s: f32) -> Self {
        Self { kind, start_s, end_s }
    }

    /// Inclusive check against both endpoints, tolerant of reversed or non-finite bounds.
    pub fn is_open(&self, time_s: f32) -> bool {
        let t = fin(time_s, 0.0);
        let a = fin(self.start_s, 0.0);
        let b = fin(self.end_s, 0.0);
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        t >= lo && t <= hi
    }
}

fn window_open(start_s: f32, end_s: f32, time_s: f32) -> bool {
    let t = fin(time_s, 0.0);
    let a = fin(start_s, 0.0);
    let b = fin(end_s, 0.0);
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    hi > lo && t >= lo && t < hi
}

/// Pure data definition of one combat action, reusable for both player weapons and boss creatures.
#[derive(Clone, Debug, PartialEq)]
pub struct CombatActionDef {
    pub id: CombatActionId,
    pub name: String,
    pub clip_name: String,
    /// Total timeline length in seconds (also the end of recovery).
    pub duration_s: f32,
    /// Start of the active/hitbox window (also the end of windup).
    pub active_start_s: f32,
    /// End of the active/hitbox window.
    pub active_end_s: f32,
    /// Heading rotation is allowed only before this time; at and after it the swing heading is strictly locked.
    pub tracking_lock_s: f32,
    /// Invulnerability window for dodge rolls/dashes.
    pub iframe_start_s: f32,
    pub iframe_end_s: f32,
    /// Timed deflect/parry window.
    pub parry_start_s: f32,
    pub parry_end_s: f32,
    pub stamina_cost: f32,
    pub damage: f32,
    pub poise_damage: f32,
    /// Hitstop passed to the combat resolver (light ~0.055, heavy ~0.095).
    pub hitstop_s: f32,
    /// Camera trauma cue for presentation.
    pub camera_trauma: f32,
    /// Melee reach in metres.
    pub attack_reach_m: f32,
    /// Motion-warp translation window (feeds directly into `nocturne_anim::MotionWarpTarget`).
    pub warp_start_s: f32,
    pub warp_end_s: f32,
    pub cancel_windows: Vec<CancelWindow>,
    /// Maximum heading turn rate (rad/s) during windup before `tracking_lock_s`.
    pub max_turn_rate_rad_s: f32,
}

impl Default for CombatActionDef {
    fn default() -> Self {
        Self {
            id: CombatActionId(0),
            name: String::new(),
            clip_name: String::new(),
            duration_s: 0.60,
            active_start_s: 0.25,
            active_end_s: 0.40,
            tracking_lock_s: 0.25,
            iframe_start_s: 0.0,
            iframe_end_s: 0.0,
            parry_start_s: 0.0,
            parry_end_s: 0.0,
            stamina_cost: 15.0,
            damage: 20.0,
            poise_damage: 15.0,
            hitstop_s: LIGHT_HITSTOP_S,
            camera_trauma: 0.2,
            attack_reach_m: 2.0,
            warp_start_s: 0.15,
            warp_end_s: 0.35,
            cancel_windows: Vec::new(),
            max_turn_rate_rad_s: 4.0,
        }
    }
}

impl CombatActionDef {
    /// Explicit windup length (alias of `active_start_s`).
    pub fn windup_s(&self) -> f32 {
        fin_nonneg(self.active_start_s)
    }

    /// Explicit recovery end (alias of `duration_s`).
    pub fn recovery_end_s(&self) -> f32 {
        fin_nonneg(self.duration_s)
    }

    /// Motion-warp clip-time window `[start, end]`.
    pub fn motion_warp_window(&self) -> [f32; 2] {
        let a = fin_nonneg(self.warp_start_s);
        let b = fin_nonneg(self.warp_end_s);
        if a <= b {
            [a, b]
        } else {
            [b, a]
        }
    }

    /// Phase at `time_s`; safe for reversed/negative/non-finite timings.
    pub fn phase_at(&self, time_s: f32) -> ActionPhase {
        let t = fin_nonneg(time_s);
        let dur = fin_nonneg(self.duration_s);
        if dur <= 0.0 || t >= dur {
            return ActionPhase::Finished;
        }
        let a0 = fin_nonneg(self.active_start_s).min(dur);
        let a1 = fin_nonneg(self.active_end_s).max(a0).min(dur);
        if t < a0 {
            ActionPhase::Windup
        } else if t < a1 {
            ActionPhase::Active
        } else {
            ActionPhase::Recovery
        }
    }

    /// True when the active hitbox window covers `time_s` (start inclusive, end exclusive).
    pub fn active_window(&self, time_s: f32) -> bool {
        window_open(self.active_start_s, self.active_end_s, time_s)
    }

    /// True when i-frames cover `time_s`.
    pub fn iframe_active(&self, time_s: f32) -> bool {
        window_open(self.iframe_start_s, self.iframe_end_s, time_s)
    }

    /// True when the parry window covers `time_s`.
    pub fn parry_window(&self, time_s: f32) -> bool {
        window_open(self.parry_start_s, self.parry_end_s, time_s)
    }

    /// True when motion warping is active at `time_s`.
    pub fn warp_window(&self, time_s: f32) -> bool {
        let [a, b] = self.motion_warp_window();
        window_open(a, b, time_s)
    }

    /// Normalised progress `0..1` through the warp window (0 when inactive or degenerate).
    pub fn warp_progress(&self, time_s: f32) -> f32 {
        let [a, b] = self.motion_warp_window();
        if b <= a {
            return 0.0;
        }
        ((fin(time_s, 0.0) - a) / (b - a)).clamp(0.0, 1.0)
    }

    /// Strict heading lock: true at and after `tracking_lock_s`.
    pub fn heading_locked(&self, time_s: f32) -> bool {
        fin_nonneg(time_s) >= fin_nonneg(self.tracking_lock_s)
    }

    fn valid_for_start(&self) -> bool {
        fin_nonneg(self.duration_s) > 0.0
    }
}

/// Live playback state of the active action. `already_hit_targets` prevents one swing from hitting the same
/// target twice.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveAction {
    pub action_id: CombatActionId,
    pub time_s: f32,
    pub already_hit_targets: Vec<u32>,
}

impl ActiveAction {
    pub fn new(action_id: CombatActionId) -> Self {
        Self { action_id, time_s: 0.0, already_hit_targets: Vec::new() }
    }

    pub fn has_hit_target(&self, target_id: u32) -> bool {
        self.already_hit_targets.contains(&target_id)
    }
}

/// Tuning blueprint for a combatant; `CombatantState::new` copies these into live state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatantStats {
    pub max_hp: f32,
    pub max_stamina: f32,
    pub stamina_regen_per_s: f32,
    pub stamina_regen_delay_s: f32,
    pub max_poise: f32,
    pub poise_regen_per_s: f32,
    pub poise_regen_delay_s: f32,
    /// Half-angle of the frontal guard cone in radians (default 60 degrees).
    pub guard_cone_half_angle_rad: f32,
    /// Fraction of incoming damage that leaks through a successful block.
    pub guard_chip_ratio: f32,
    pub stagger_duration_s: f32,
    pub riposte_window_duration_s: f32,
    pub evade_cue_duration_s: f32,
}

impl Default for CombatantStats {
    fn default() -> Self {
        Self {
            max_hp: 320.0,
            max_stamina: 100.0,
            stamina_regen_per_s: 30.0,
            stamina_regen_delay_s: 0.60,
            max_poise: 100.0,
            poise_regen_per_s: 16.0,
            poise_regen_delay_s: 2.20,
            guard_cone_half_angle_rad: std::f32::consts::FRAC_PI_3,
            guard_chip_ratio: 0.12,
            stagger_duration_s: 0.90,
            riposte_window_duration_s: 1.80,
            evade_cue_duration_s: 0.25,
        }
    }
}

/// Incoming blow resolved by [`CombatantState::resolve_incoming_hit`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IncomingHit {
    pub attacker_id: u32,
    pub damage: f32,
    pub poise_damage: f32,
    /// Stamina drained by a block (0 = no block drain beyond normal).
    pub stamina_damage: f32,
    /// Base hitstop; the attacker receives this amount and the defender a scaled/asymmetric share.
    pub hitstop_s: f32,
    pub camera_trauma: f32,
    /// Horizontal world-space direction the blow travels, from attacker toward defender. Used for guard-cone
    /// facing checks and the returned flinch vector.
    pub attack_dir: Vec3,
}

impl Default for IncomingHit {
    fn default() -> Self {
        Self {
            attacker_id: 0,
            damage: 0.0,
            poise_damage: 0.0,
            stamina_damage: 0.0,
            hitstop_s: 0.0,
            camera_trauma: 0.0,
            attack_dir: Vec3::NEG_Z,
        }
    }
}

impl IncomingHit {
    /// Basic hit with `stamina_damage` defaulting to `poise_damage`.
    pub fn new(damage: f32, poise_damage: f32, hitstop_s: f32, attack_dir: Vec3) -> Self {
        Self {
            attacker_id: 0,
            damage,
            poise_damage,
            stamina_damage: poise_damage,
            hitstop_s,
            camera_trauma: 0.0,
            attack_dir,
        }
    }

    pub fn with_attacker(mut self, attacker_id: u32) -> Self {
        self.attacker_id = attacker_id;
        self
    }

    pub fn with_stamina_damage(mut self, stamina_damage: f32) -> Self {
        self.stamina_damage = stamina_damage;
        self
    }

    pub fn with_camera_trauma(mut self, camera_trauma: f32) -> Self {
        self.camera_trauma = camera_trauma;
        self
    }
}

/// Result of resolving an incoming hit, in strict priority order:
/// `Evaded` > `Parried` > `Blocked`/`GuardBroken` > `Hit`/`StanceBroken`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HitResolution {
    /// Active i-frames: zero damage, evade cue armed, no hitstop.
    Evaded,
    /// Active parry window: zero damage to defender, heavy hitstop on both, big poise damage and riposte
    /// opportunity on the attacker.
    Parried,
    /// Active guard in the facing cone with stamina left: chip damage and stamina drain.
    Blocked { chip_damage: f32, stamina_drained: f32 },
    /// Guard drained to zero (or attempted with no stamina): guard drops, stagger and riposte window open.
    GuardBroken { chip_damage: f32, stamina_drained: f32 },
    /// Clean hit: HP and poise damage, directional flinch, asymmetric hitstop.
    Hit { damage: f32, poise_damage: f32, flinch_dir: Vec3, hitstop_s: f32 },
    /// Clean hit that also emptied poise: stagger, riposte window, action interrupted, >=130 ms hitstop.
    StanceBroken { damage: f32, flinch_dir: Vec3, hitstop_s: f32 },
}

impl HitResolution {
    pub fn is_evaded(&self) -> bool {
        matches!(self, HitResolution::Evaded)
    }

    pub fn is_parried(&self) -> bool {
        matches!(self, HitResolution::Parried)
    }

    pub fn is_blocked(&self) -> bool {
        matches!(self, HitResolution::Blocked { .. })
    }

    pub fn is_guard_broken(&self) -> bool {
        matches!(self, HitResolution::GuardBroken { .. })
    }

    pub fn is_stance_broken(&self) -> bool {
        matches!(self, HitResolution::StanceBroken { .. })
    }

    /// HP/chip damage actually dealt by this resolution.
    pub fn damage_taken(&self) -> f32 {
        match *self {
            HitResolution::Evaded | HitResolution::Parried => 0.0,
            HitResolution::Blocked { chip_damage, .. } => chip_damage,
            HitResolution::GuardBroken { chip_damage, .. } => chip_damage,
            HitResolution::Hit { damage, .. } => damage,
            HitResolution::StanceBroken { damage, .. } => damage,
        }
    }

    /// Hitstop applied to the defender (attacker receives the unscaled incoming value).
    pub fn defender_hitstop_s(&self) -> f32 {
        match *self {
            HitResolution::Evaded | HitResolution::Parried => 0.0,
            HitResolution::Blocked { .. } | HitResolution::GuardBroken { .. } => 0.0,
            HitResolution::Hit { hitstop_s, .. } => hitstop_s,
            HitResolution::StanceBroken { hitstop_s, .. } => hitstop_s,
        }
    }

    /// Directional flinch caused by the hit, or zero for evaded/parried/blocked hits.
    pub fn flinch_dir(&self) -> Vec3 {
        match *self {
            HitResolution::Hit { flinch_dir, .. } | HitResolution::StanceBroken { flinch_dir, .. } => flinch_dir,
            _ => Vec3::ZERO,
        }
    }
}

/// Per-tick snapshot returned by [`CombatantState::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatStepReport {
    pub phase: ActionPhase,
    pub action_id: Option<CombatActionId>,
    pub action_time_s: f32,
    pub in_hitstop: bool,
    pub invulnerable: bool,
    pub parry_active: bool,
    pub hitbox_active: bool,
    pub warp_active: bool,
    pub warp_progress: f32,
    pub allowed_turn_rate_rad_s: f32,
    pub stamina_regen_paused: bool,
    pub poise_regen_paused: bool,
    pub guarding: bool,
    pub staggered: bool,
    pub riposte_window_open: bool,
    pub move_cancel_allowed: bool,
    pub started_action: Option<CombatActionId>,
    pub fired_input: Option<CombatInput>,
    pub cancel_kind: Option<CancelKind>,
    pub evade_cue_active: bool,
}

impl Default for CombatStepReport {
    fn default() -> Self {
        Self {
            phase: ActionPhase::Finished,
            action_id: None,
            action_time_s: 0.0,
            in_hitstop: false,
            invulnerable: false,
            parry_active: false,
            hitbox_active: false,
            warp_active: false,
            warp_progress: 0.0,
            allowed_turn_rate_rad_s: 0.0,
            stamina_regen_paused: false,
            poise_regen_paused: false,
            guarding: false,
            staggered: false,
            riposte_window_open: false,
            move_cancel_allowed: false,
            started_action: None,
            fired_input: None,
            cancel_kind: None,
            evade_cue_active: false,
        }
    }
}

/// Live combatant state: resources, poise/stance, hitstop, active action timeline and cached defensive windows
/// used by `resolve_incoming_hit`.
#[derive(Clone, Debug, PartialEq)]
pub struct CombatantState {
    pub hp: f32,
    pub max_hp: f32,
    pub stamina: f32,
    pub max_stamina: f32,
    pub stamina_regen_per_s: f32,
    pub stamina_regen_delay_s: f32,
    pub poise: f32,
    pub max_poise: f32,
    pub poise_regen_per_s: f32,
    pub poise_regen_delay_s: f32,
    pub stagger_timer_s: f32,
    pub riposte_window_s: f32,
    pub guarding: bool,
    pub hitstop_remaining_s: f32,
    pub active_action: Option<ActiveAction>,
    /// World heading in radians; yaw 0 faces -Z, positive turns toward +X (same convention as `camera_rot`).
    pub facing_yaw_rad: f32,
    /// Decaying cue timer armed by [`HitResolution::Evaded`].
    pub evade_cue_s: f32,
    pub guard_cone_half_angle_rad: f32,
    pub guard_chip_ratio: f32,
    pub stagger_duration_s: f32,
    pub riposte_window_duration_s: f32,
    pub evade_cue_duration_s: f32,
    /// Heading turn rate allowed while idle/guarding (0 during hitstop or stagger).
    pub idle_turn_rate_rad_s: f32,
    /// Cached active i-frame / parry / hitbox flags refreshed by `step`.
    pub invulnerable: bool,
    pub parry_active: bool,
    pub hitbox_active: bool,
    /// Last accepted dodge local direction (sanitised), handy for root-motion/velocity code.
    pub last_dodge_dir_local: Vec2,
    pub stamina_regen_delay_remaining_s: f32,
    pub poise_regen_delay_remaining_s: f32,
}

impl Default for CombatantState {
    fn default() -> Self {
        Self::new(CombatantStats::default())
    }
}

impl CombatantState {
    pub fn new(stats: CombatantStats) -> Self {
        let max_hp = fin_nonneg(stats.max_hp);
        let max_stamina = fin_nonneg(stats.max_stamina);
        let max_poise = fin_nonneg(stats.max_poise);
        Self {
            hp: max_hp,
            max_hp,
            stamina: max_stamina,
            max_stamina,
            stamina_regen_per_s: fin_nonneg(stats.stamina_regen_per_s),
            stamina_regen_delay_s: fin_nonneg(stats.stamina_regen_delay_s),
            poise: max_poise,
            max_poise,
            poise_regen_per_s: fin_nonneg(stats.poise_regen_per_s),
            poise_regen_delay_s: fin_nonneg(stats.poise_regen_delay_s),
            stagger_timer_s: 0.0,
            riposte_window_s: 0.0,
            guarding: false,
            hitstop_remaining_s: 0.0,
            active_action: None,
            facing_yaw_rad: 0.0,
            evade_cue_s: 0.0,
            guard_cone_half_angle_rad: fin(stats.guard_cone_half_angle_rad, std::f32::consts::FRAC_PI_3)
                .clamp(0.0, std::f32::consts::PI),
            guard_chip_ratio: fin(stats.guard_chip_ratio, 0.12).clamp(0.0, 1.0),
            stagger_duration_s: fin_nonneg(stats.stagger_duration_s),
            riposte_window_duration_s: fin_nonneg(stats.riposte_window_duration_s),
            evade_cue_duration_s: fin_nonneg(stats.evade_cue_duration_s),
            idle_turn_rate_rad_s: 12.0,
            invulnerable: false,
            parry_active: false,
            hitbox_active: false,
            last_dodge_dir_local: Vec2::ZERO,
            stamina_regen_delay_remaining_s: 0.0,
            poise_regen_delay_remaining_s: 0.0,
        }
    }

    /// World-space horizontal facing direction for `facing_yaw_rad` (yaw 0 = -Z).
    pub fn facing_dir(&self) -> Vec3 {
        let yaw = fin(self.facing_yaw_rad, 0.0);
        Vec3::new(yaw.sin(), 0.0, -yaw.cos())
    }

    pub fn is_alive(&self) -> bool {
        self.hp > 0.0
    }

    pub fn is_staggered(&self) -> bool {
        self.stagger_timer_s > 0.0
    }

    /// Add or raise a hitstop freeze (seconds); non-finite/negative values are ignored.
    pub fn apply_hitstop(&mut self, seconds: f32) {
        let s = fin_nonneg(seconds);
        self.hitstop_remaining_s = self.hitstop_remaining_s.max(s);
    }

    /// Direct held-guard control for games that poll the guard button every frame instead of buffering
    /// `GuardHold`.
    pub fn set_guard(&mut self, held: bool) {
        self.guarding = held && self.stagger_timer_s <= 0.0;
    }

    /// Turn the heading toward `target_yaw_rad`, clamped to `allowed_turn_rate_rad_s * dt`. Calling with the
    /// report's `allowed_turn_rate_rad_s` makes the tracking lock strictly zero after `tracking_lock_s`.
    pub fn turn_toward(&mut self, target_yaw_rad: f32, dt: f32, allowed_turn_rate_rad_s: f32) {
        let dt = fin_nonneg(dt);
        let rate = fin_nonneg(allowed_turn_rate_rad_s);
        let target = fin(target_yaw_rad, self.facing_yaw_rad);
        if dt <= 0.0 || rate <= 0.0 {
            return;
        }
        let delta = wrap_pi(target - fin(self.facing_yaw_rad, 0.0));
        let max_step = rate * dt;
        let step = if max_step.is_finite() { delta.clamp(-max_step, max_step) } else { delta };
        self.facing_yaw_rad = wrap_pi(fin(self.facing_yaw_rad, 0.0) + step);
    }

    /// Register a hit against `target_id` during the active hitbox window. Returns `true` on the first hit of this
    /// swing and `false` for duplicates or outside the active window, so one swing can never double-hit a target.
    pub fn register_hit_target(&mut self, target_id: u32) -> bool {
        if !self.hitbox_active {
            return false;
        }
        let Some(action) = self.active_action.as_mut() else {
            return false;
        };
        if action.already_hit_targets.contains(&target_id) {
            return false;
        }
        action.already_hit_targets.push(target_id);
        true
    }

    pub fn has_hit_target(&self, target_id: u32) -> bool {
        self.active_action.as_ref().is_some_and(|a| a.has_hit_target(target_id))
    }

    /// Look up the data definition of the current action.
    pub fn active_action_def<'a>(&self, actions: &'a [CombatActionDef]) -> Option<&'a CombatActionDef> {
        let id = self.active_action.as_ref()?.action_id;
        find_action(actions, id)
    }

    fn sanitize_live(&mut self) {
        self.max_hp = fin_nonneg(self.max_hp);
        self.hp = fin(self.hp, 0.0).clamp(0.0, self.max_hp);
        self.max_stamina = fin_nonneg(self.max_stamina);
        self.stamina = fin(self.stamina, 0.0).clamp(0.0, self.max_stamina);
        self.stamina_regen_per_s = fin_nonneg(self.stamina_regen_per_s);
        self.stamina_regen_delay_s = fin_nonneg(self.stamina_regen_delay_s);
        self.max_poise = fin_nonneg(self.max_poise);
        self.poise = fin(self.poise, 0.0).clamp(0.0, self.max_poise);
        self.poise_regen_per_s = fin_nonneg(self.poise_regen_per_s);
        self.poise_regen_delay_s = fin_nonneg(self.poise_regen_delay_s);
        self.stagger_timer_s = fin_nonneg(self.stagger_timer_s);
        self.riposte_window_s = fin_nonneg(self.riposte_window_s);
        self.hitstop_remaining_s = fin_nonneg(self.hitstop_remaining_s);
        self.facing_yaw_rad = wrap_pi(fin(self.facing_yaw_rad, 0.0));
        self.evade_cue_s = fin_nonneg(self.evade_cue_s);
        self.guard_cone_half_angle_rad = fin(self.guard_cone_half_angle_rad, std::f32::consts::FRAC_PI_3)
            .clamp(0.0, std::f32::consts::PI);
        self.guard_chip_ratio = fin(self.guard_chip_ratio, 0.12).clamp(0.0, 1.0);
        self.stagger_duration_s = fin_nonneg(self.stagger_duration_s);
        self.riposte_window_duration_s = fin_nonneg(self.riposte_window_duration_s);
        self.evade_cue_duration_s = fin_nonneg(self.evade_cue_duration_s);
        self.idle_turn_rate_rad_s = fin_nonneg(self.idle_turn_rate_rad_s);
        self.stamina_regen_delay_remaining_s = fin_nonneg(self.stamina_regen_delay_remaining_s);
        self.poise_regen_delay_remaining_s = fin_nonneg(self.poise_regen_delay_remaining_s);
        if !self.last_dodge_dir_local.is_finite() {
            self.last_dodge_dir_local = Vec2::ZERO;
        }
    }

    fn start_action(&mut self, def: &CombatActionDef, input: CombatInput) {
        let cost = fin_nonneg(def.stamina_cost).min(self.stamina);
        self.stamina = (self.stamina - cost).max(0.0);
        self.stamina_regen_delay_remaining_s = fin_nonneg(self.stamina_regen_delay_s);
        self.guarding = false;
        if let CombatInput::Dodge { dir_local } = input {
            self.last_dodge_dir_local = Vec2::new(fin(dir_local.x, 0.0), fin(dir_local.y, 0.0));
        }
        self.active_action = Some(ActiveAction::new(def.id));
    }

    fn clear_action_caches(&mut self) {
        self.invulnerable = false;
        self.parry_active = false;
        self.hitbox_active = false;
    }

    /// Advance the combatant by `dt` seconds, evaluating hitstop, the action timeline, cancel windows, buffered
    /// input firing, stamina/poise regen and heading turn allowance.
    ///
    /// Hitstop is advanced first: while `hitstop_remaining_s > 0` the action clock is frozen (`in_hitstop`), but
    /// the input buffer still ages and records presses. Buffered inputs fire on the exact tick a legal cancel
    /// window or idle state opens.
    pub fn step(&mut self, dt: f32, actions: &[CombatActionDef], input_buffer: &mut InputBuffer) -> CombatStepReport {
        let dt = fin(dt, 0.0).max(0.0);
        self.sanitize_live();

        // 1. Hitstop counts down first; the action clock stays frozen while it remains positive.
        let hitstop_after = (fin_nonneg(self.hitstop_remaining_s) - dt).max(0.0);
        self.hitstop_remaining_s = hitstop_after;
        let in_hitstop = hitstop_after > 0.0;

        // 2. Independent timers advance in real time.
        self.evade_cue_s = (fin_nonneg(self.evade_cue_s) - dt).max(0.0);
        self.riposte_window_s = (fin_nonneg(self.riposte_window_s) - dt).max(0.0);
        self.stagger_timer_s = (fin_nonneg(self.stagger_timer_s) - dt).max(0.0);
        if self.stagger_timer_s <= 0.0 {
            self.stagger_timer_s = 0.0;
            // Guarding stays legal once the stagger ends only if the holder still holds guard; the state simply
            // remains false until a fresh GuardHold or set_guard(true).
        } else {
            self.guarding = false;
        }
        self.stamina_regen_delay_remaining_s = (fin_nonneg(self.stamina_regen_delay_remaining_s) - dt).max(0.0);
        self.poise_regen_delay_remaining_s = (fin_nonneg(self.poise_regen_delay_remaining_s) - dt).max(0.0);

        // 3. Action timeline advance (frozen during hitstop).
        let mut finished_time_s: Option<f32> = None;
        if !in_hitstop {
            if let Some(mut action) = self.active_action.take() {
                if let Some(def) = find_action(actions, action.action_id) {
                    let dur = fin_nonneg(def.duration_s);
                    let t = fin_nonneg(action.time_s) + dt;
                    action.time_s = t;
                    if dur > 0.0 && t < dur {
                        self.active_action = Some(action);
                    } else {
                        finished_time_s = Some(dur);
                    }
                } else {
                    finished_time_s = Some(0.0);
                }
            }
        }

        // 4. Fire buffered inputs the tick a legal cancel window or idle state is open.
        let mut started_action: Option<CombatActionId> = None;
        let mut fired_input: Option<CombatInput> = None;
        let mut cancel_kind: Option<CancelKind> = None;
        let staggered = self.stagger_timer_s > 0.0;

        if !in_hitstop && !staggered {
            if let Some(active) = self.active_action.clone() {
                if let Some(def) = find_action(actions, active.action_id) {
                    let t = active.time_s;
                    let mut dodge_open = false;
                    let mut parry_open = false;
                    let mut combo_targets: Vec<CombatActionId> = Vec::new();
                    for window in &def.cancel_windows {
                        if !window.is_open(t) {
                            continue;
                        }
                        match window.kind {
                            CancelKind::Dodge => dodge_open = true,
                            CancelKind::Parry => parry_open = true,
                            CancelKind::ComboChain(id) => {
                                if !combo_targets.contains(&id) {
                                    combo_targets.push(id);
                                }
                            }
                            CancelKind::Move => {}
                        }
                    }

                    let stamina = self.stamina;
                    let resolve = |input: &CombatInput| -> Option<(CombatActionId, CancelKind)> {
                        match *input {
                            CombatInput::Dodge { .. } if dodge_open => {
                                let id = CombatActionId::DODGE;
                                startable(actions, id, stamina).then_some((id, CancelKind::Dodge))
                            }
                            CombatInput::Parry if parry_open => {
                                let id = CombatActionId::PARRY;
                                startable(actions, id, stamina).then_some((id, CancelKind::Parry))
                            }
                            CombatInput::LightAttack | CombatInput::HeavyAttack => {
                                for id in &combo_targets {
                                    if startable(actions, *id, stamina) {
                                        return Some((*id, CancelKind::ComboChain(*id)));
                                    }
                                }
                                None
                            }
                            CombatInput::Skill(index) => {
                                let id = CombatActionId::skill(index);
                                (combo_targets.contains(&id) && startable(actions, id, stamina))
                                    .then_some((id, CancelKind::ComboChain(id)))
                            }
                            _ => None,
                        }
                    };

                    if let Some(input) = input_buffer.consume_matching(|inp| resolve(inp).is_some()) {
                        if let Some((target_id, kind)) = resolve(&input) {
                            if let Some(target_def) = find_action(actions, target_id) {
                                self.start_action(target_def, input);
                                started_action = Some(target_id);
                                fired_input = Some(input);
                                cancel_kind = Some(kind);
                            }
                        }
                    }
                }
            } else {
                let stamina = self.stamina;
                let idle_resolve = |input: &CombatInput| -> Option<Option<CombatActionId>> {
                    match *input {
                        CombatInput::GuardHold => Some(None),
                        other => {
                            let id = other.action_id()?;
                            startable(actions, id, stamina).then_some(Some(id))
                        }
                    }
                };
                if let Some(input) = input_buffer.consume_matching(|inp| idle_resolve(inp).is_some()) {
                    match input {
                        CombatInput::GuardHold => {
                            self.guarding = true;
                            fired_input = Some(input);
                        }
                        other => {
                            if let Some(id) = other.action_id() {
                                if let Some(def) = find_action(actions, id) {
                                    self.start_action(def, input);
                                    started_action = Some(id);
                                    fired_input = Some(other);
                                }
                            }
                        }
                    }
                }
            }
        }

        // 5. Evaluate phase, active windows and heading turn allowance.
        let mut report = CombatStepReport {
            in_hitstop,
            action_time_s: finished_time_s.unwrap_or(0.0),
            started_action,
            fired_input,
            cancel_kind,
            ..CombatStepReport::default()
        };
        let mut invulnerable = false;
        let mut parry_active = false;
        let mut hitbox_active = false;
        let mut allowed_turn_rate = 0.0;

        if let Some(active) = &self.active_action {
            let t = active.time_s;
            report.action_id = Some(active.action_id);
            report.action_time_s = t;
            if let Some(def) = find_action(actions, active.action_id) {
                report.phase = def.phase_at(t);
                invulnerable = def.iframe_active(t);
                parry_active = def.parry_window(t);
                hitbox_active = def.active_window(t);
                report.warp_active = def.warp_window(t);
                report.warp_progress = if report.warp_active { def.warp_progress(t) } else { 0.0 };
                let locked = def.heading_locked(t);
                allowed_turn_rate = if in_hitstop || locked {
                    0.0
                } else {
                    fin_nonneg(def.max_turn_rate_rad_s)
                };
                report.move_cancel_allowed = def
                    .cancel_windows
                    .iter()
                    .any(|w| matches!(w.kind, CancelKind::Move) && w.is_open(t));
            }
        } else {
            report.phase = ActionPhase::Finished;
            allowed_turn_rate = if in_hitstop || staggered { 0.0 } else { fin_nonneg(self.idle_turn_rate_rad_s) };
        }

        self.invulnerable = invulnerable;
        self.parry_active = parry_active;
        self.hitbox_active = hitbox_active;
        report.invulnerable = invulnerable;
        report.parry_active = parry_active;
        report.hitbox_active = hitbox_active;
        report.allowed_turn_rate_rad_s = allowed_turn_rate;

        // 6. Resource regeneration (paused by actions, guard, stagger, delays and hitstop).
        let busy = self.active_action.is_some() || self.guarding;
        let stamina_paused = busy
            || self.stagger_timer_s > 0.0
            || self.stamina_regen_delay_remaining_s > 0.0
            || in_hitstop;
        if !stamina_paused && dt > 0.0 && self.stamina < self.max_stamina {
            let rate = fin_nonneg(self.stamina_regen_per_s);
            self.stamina = (self.stamina + rate * dt).min(self.max_stamina);
        }
        let poise_paused =
            busy || self.stagger_timer_s > 0.0 || self.poise_regen_delay_remaining_s > 0.0 || in_hitstop;
        if !poise_paused && dt > 0.0 && self.poise < self.max_poise {
            let rate = fin_nonneg(self.poise_regen_per_s);
            self.poise = (self.poise + rate * dt).min(self.max_poise);
        }

        report.stamina_regen_paused = stamina_paused;
        report.poise_regen_paused = poise_paused;
        report.guarding = self.guarding;
        report.staggered = self.stagger_timer_s > 0.0;
        report.riposte_window_open = self.riposte_window_s > 0.0;
        report.evade_cue_active = self.evade_cue_s > 0.0;

        // Input timestamps age in real time, including inside hitstop.
        input_buffer.advance(dt);
        report
    }

    /// Resolve an incoming blow against the combatant in strict priority order:
    /// i-frames → parry → guard/guard-break → hit/stance-break.
    pub fn resolve_incoming_hit(
        &mut self,
        incoming: &IncomingHit,
        mut attacker_state: Option<&mut CombatantState>,
    ) -> HitResolution {
        self.sanitize_live();
        let damage = fin_nonneg(incoming.damage);
        let poise_damage = fin_nonneg(incoming.poise_damage);
        let stamina_damage = fin_nonneg(incoming.stamina_damage);
        let hitstop = fin_nonneg(incoming.hitstop_s);
        let attack_dir = horizontal_dir(finite_vec3(incoming.attack_dir));

        // 1. Active i-frames: invulnerable, zero damage, evade cue armed.
        if self.invulnerable {
            self.evade_cue_s = self.evade_cue_s.max(self.evade_cue_duration_s);
            return HitResolution::Evaded;
        }

        // 2. Active parry window: zero damage to parrier, heavy hitstop, big poise damage + riposte on attacker.
        if self.parry_active {
            self.hitstop_remaining_s = self.hitstop_remaining_s.max(PARRY_HITSTOP_S);
            if let Some(attacker) = attacker_state.as_deref_mut() {
                attacker.sanitize_live();
                attacker.apply_hitstop(PARRY_HITSTOP_S);
                let parry_poise = PARRY_POISE_DAMAGE.max(poise_damage);
                attacker.poise = (attacker.poise - parry_poise).max(0.0);
                attacker.poise_regen_delay_remaining_s = attacker.poise_regen_delay_s;
                attacker.guarding = false;
                attacker.active_action = None;
                attacker.clear_action_caches();
                attacker.riposte_window_s = attacker.riposte_window_s.max(attacker.riposte_window_duration_s);
                let stagger = if attacker.poise <= 0.0 {
                    attacker.stagger_duration_s
                } else {
                    PARRY_INTERRUPT_STAGGER_S
                };
                attacker.stagger_timer_s = attacker.stagger_timer_s.max(stagger);
                attacker.apply_hitstop(PARRY_HITSTOP_S);
            }
            return HitResolution::Parried;
        }

        // 3. Active guard, checked against the facing cone.
        if self.guarding && self.stagger_timer_s <= 0.0 {
            let facing_ok = attack_dir == Vec3::ZERO || {
                let to_attacker = -attack_dir;
                let cone = fin(self.guard_cone_half_angle_rad, std::f32::consts::FRAC_PI_3)
                    .clamp(0.0, std::f32::consts::PI);
                self.facing_dir().dot(to_attacker) >= cone.cos() - 1e-5
            };
            if facing_ok {
                let chip = damage * fin(self.guard_chip_ratio, 0.12).clamp(0.0, 1.0);
                let before_stamina = self.stamina;
                let after_stamina = (before_stamina - stamina_damage).max(0.0);
                let drained = (before_stamina - after_stamina).max(0.0);
                self.hp = (self.hp - chip).max(0.0);
                self.stamina = after_stamina;
                self.stamina_regen_delay_remaining_s = self.stamina_regen_delay_s;
                let guard_broken = before_stamina <= 0.0 || after_stamina <= 0.0;

                self.hitstop_remaining_s =
                    self.hitstop_remaining_s.max(hitstop * BLOCK_HITSTOP_SCALE);
                if let Some(attacker) = attacker_state.as_deref_mut() {
                    attacker.sanitize_live();
                    attacker.apply_hitstop(hitstop);
                }

                if guard_broken {
                    self.stamina = 0.0;
                    self.guarding = false;
                    self.stagger_timer_s = self.stagger_timer_s.max(self.stagger_duration_s);
                    self.riposte_window_s = self.riposte_window_s.max(self.riposte_window_duration_s);
                    self.active_action = None;
                    self.clear_action_caches();
                    return HitResolution::GuardBroken { chip_damage: chip, stamina_drained: drained };
                }
                return HitResolution::Blocked { chip_damage: chip, stamina_drained: drained };
            }
        }

        // 4. Clean hit / stance break.
        let flinch_dir = attack_dir;
        self.hp = (self.hp - damage).max(0.0);
        self.poise = (self.poise - poise_damage).max(0.0);
        self.poise_regen_delay_remaining_s = self.poise_regen_delay_s;
        let defender_stop = hitstop * DEFENDER_HITSTOP_SCALE;
        self.hitstop_remaining_s = self.hitstop_remaining_s.max(defender_stop);
        if let Some(attacker) = attacker_state.as_deref_mut() {
            attacker.sanitize_live();
            attacker.apply_hitstop(hitstop);
        }

        if self.poise <= 0.0 {
            let stance_def = defender_stop.max(STANCE_BREAK_HITSTOP_S);
            let stance_att = hitstop.max(STANCE_BREAK_HITSTOP_S);
            self.hitstop_remaining_s = self.hitstop_remaining_s.max(stance_def);
            self.stagger_timer_s = self.stagger_timer_s.max(self.stagger_duration_s);
            self.riposte_window_s = self.riposte_window_s.max(self.riposte_window_duration_s);
            self.guarding = false;
            self.active_action = None;
            self.clear_action_caches();
            if let Some(attacker) = attacker_state.as_deref_mut() {
                attacker.apply_hitstop(stance_att);
            }
            HitResolution::StanceBroken { damage, flinch_dir, hitstop_s: stance_def }
        } else {
            HitResolution::Hit { damage, poise_damage, flinch_dir, hitstop_s: defender_stop }
        }
    }
}

fn find_action(actions: &[CombatActionDef], id: CombatActionId) -> Option<&CombatActionDef> {
    actions.iter().find(|a| a.id == id)
}

fn startable(actions: &[CombatActionDef], id: CombatActionId, stamina: f32) -> bool {
    match find_action(actions, id) {
        Some(def) => {
            def.valid_for_start() && fin_nonneg(def.stamina_cost) <= fin_nonneg(stamina) + EPS
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light_action() -> CombatActionDef {
        CombatActionDef {
            id: CombatActionId::LIGHT_ATTACK,
            name: "light_1".into(),
            clip_name: "combo_1".into(),
            duration_s: 0.60,
            active_start_s: 0.15,
            active_end_s: 0.28,
            tracking_lock_s: 0.15,
            stamina_cost: 15.0,
            damage: 20.0,
            poise_damage: 20.0,
            hitstop_s: LIGHT_HITSTOP_S,
            attack_reach_m: 2.2,
            warp_start_s: 0.10,
            warp_end_s: 0.18,
            cancel_windows: vec![
                CancelWindow::new(CancelKind::Dodge, 0.30, 0.52),
                CancelWindow::new(CancelKind::ComboChain(CombatActionId::LIGHT_ATTACK), 0.30, 0.55),
                CancelWindow::new(CancelKind::Parry, 0.34, 0.46),
                CancelWindow::new(CancelKind::Move, 0.40, 0.55),
            ],
            max_turn_rate_rad_s: 6.0,
            ..CombatActionDef::default()
        }
    }

    fn heavy_action() -> CombatActionDef {
        CombatActionDef {
            id: CombatActionId::HEAVY_ATTACK,
            name: "heavy".into(),
            clip_name: "heavy_slam".into(),
            duration_s: 0.95,
            active_start_s: 0.42,
            active_end_s: 0.56,
            tracking_lock_s: 0.38,
            stamina_cost: 28.0,
            damage: 55.0,
            poise_damage: 55.0,
            hitstop_s: HEAVY_HITSTOP_S,
            attack_reach_m: 2.8,
            cancel_windows: vec![CancelWindow::new(CancelKind::Dodge, 0.56, 0.85)],
            max_turn_rate_rad_s: 3.0,
            ..CombatActionDef::default()
        }
    }

    fn dodge_action() -> CombatActionDef {
        CombatActionDef {
            id: CombatActionId::DODGE,
            name: "dodge".into(),
            clip_name: "dodge_roll".into(),
            duration_s: 0.65,
            active_start_s: 0.0,
            active_end_s: 0.0,
            tracking_lock_s: 0.0,
            iframe_start_s: 0.05,
            iframe_end_s: 0.38,
            stamina_cost: 22.0,
            damage: 0.0,
            poise_damage: 0.0,
            hitstop_s: 0.0,
            cancel_windows: Vec::new(),
            max_turn_rate_rad_s: 9.0,
            ..CombatActionDef::default()
        }
    }

    fn parry_action() -> CombatActionDef {
        CombatActionDef {
            id: CombatActionId::PARRY,
            name: "parry".into(),
            clip_name: "parry_deflect".into(),
            duration_s: 0.55,
            active_start_s: 0.12,
            active_end_s: 0.18,
            tracking_lock_s: 0.12,
            parry_start_s: 0.05,
            parry_end_s: 0.25,
            stamina_cost: 18.0,
            damage: 0.0,
            poise_damage: 0.0,
            hitstop_s: 0.0,
            cancel_windows: vec![
                CancelWindow::new(CancelKind::Dodge, 0.25, 0.50),
                CancelWindow::new(CancelKind::Parry, 0.25, 0.50),
            ],
            max_turn_rate_rad_s: 8.0,
            ..CombatActionDef::default()
        }
    }

    fn action_set() -> Vec<CombatActionDef> {
        vec![light_action(), heavy_action(), dodge_action(), parry_action()]
    }

    fn step_n(
        state: &mut CombatantState,
        actions: &[CombatActionDef],
        buffer: &mut InputBuffer,
        n: usize,
    ) -> CombatStepReport {
        let mut last = CombatStepReport::default();
        for _ in 0..n {
            last = state.step(1.0 / 60.0, actions, buffer);
        }
        last
    }

    #[test]
    fn input_buffer_is_fifo_timestamped_and_prunes() {
        let mut buffer = InputBuffer::default();
        assert_eq!(buffer.horizon_s, INPUT_BUFFER_HORIZON_S);
        buffer.push(CombatInput::LightAttack);
        buffer.push(CombatInput::Parry);
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.entries()[0].timestamp_s, 0.0);
        assert_eq!(buffer.entries()[1].timestamp_s, 0.0);

        // Consumes the oldest matching entry, leaving the other.
        assert_eq!(buffer.consume_matching(|i| matches!(i, CombatInput::Parry)), Some(CombatInput::Parry));
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.consume_matching(|i| matches!(i, CombatInput::LightAttack)), Some(CombatInput::LightAttack));
        assert!(buffer.is_empty());

        // Inside horizon survives, outside expires automatically.
        buffer.push(CombatInput::Dodge { dir_local: Vec2::new(1.0, 0.0) });
        buffer.advance(0.19);
        assert_eq!(buffer.len(), 1);
        assert_eq!(
            buffer.consume_matching(|i| matches!(i, CombatInput::Dodge { .. })),
            Some(CombatInput::Dodge { dir_local: Vec2::new(1.0, 0.0) })
        );
        buffer.push(CombatInput::LightAttack);
        buffer.advance(0.21);
        assert!(buffer.is_empty(), "expired input must be pruned");
        assert!(buffer.consume_matching(|_| true).is_none());

        // Hostile inputs never panic or poison the buffer.
        buffer.push(CombatInput::Dodge { dir_local: Vec2::new(f32::NAN, f32::INFINITY) });
        assert_eq!(buffer.entries()[0].input, CombatInput::Dodge { dir_local: Vec2::ZERO });
        buffer.advance(f32::NAN);
        assert_eq!(buffer.len(), 1, "NaN dt is ignored and the fresh entry survives");
        buffer.clear();
        buffer.horizon_s = f32::NAN;
        buffer.push(CombatInput::GuardHold);
        assert_eq!(buffer.len(), 1);
    }

    #[test]
    fn hitstop_freezes_action_clock_but_buffers_inputs() {
        let actions = action_set();
        let mut state = CombatantState::default();
        let mut buffer = InputBuffer::default();

        // Start the light attack on the first tick.
        buffer.push(CombatInput::LightAttack);
        let r = state.step(1.0 / 60.0, &actions, &mut buffer);
        assert_eq!(r.started_action, Some(CombatActionId::LIGHT_ATTACK));
        assert_eq!(state.active_action.as_ref().unwrap().time_s, 0.0);

        // Advance into the late active frames (just before the 0.30 s cancel window), then inject a heavy hitstop.
        step_n(&mut state, &actions, &mut buffer, 15);
        let frozen_time = state.active_action.as_ref().unwrap().time_s;
        state.apply_hitstop(HEAVY_HITSTOP_S);
        // Press light attack during hitstop; it must be captured.
        buffer.push(CombatInput::LightAttack);
        let mut frozen_ticks = 0;
        for _ in 0..6 {
            let r = state.step(1.0 / 60.0, &actions, &mut buffer);
            if r.in_hitstop {
                frozen_ticks += 1;
                assert_eq!(
                    state.active_action.as_ref().unwrap().time_s,
                    frozen_time,
                    "action time must stay frozen during hitstop"
                );
                // No new action may start while frozen.
                assert_eq!(r.started_action, None);
                assert_eq!(r.allowed_turn_rate_rad_s, 0.0, "no turning during hitstop");
            }
        }
        assert!(frozen_ticks >= 4, "heavy hitstop should freeze multiple 60 Hz ticks");
        // The press is still buffered once hitstop ends.
        assert!(!buffer.is_empty(), "buffered input must survive hitstop");

        // Keep stepping until the cancel window opens; it must fire on the exact tick action_time crosses 0.30.
        let dt = 1.0 / 60.0;
        let mut fired_on_first_window_tick = false;
        let mut prev_time = state.active_action.as_ref().unwrap().time_s;
        for _ in 0..80 {
            let r = state.step(dt, &actions, &mut buffer);
            if let Some(id) = r.started_action {
                assert_eq!(id, CombatActionId::LIGHT_ATTACK);
                assert_eq!(r.cancel_kind, Some(CancelKind::ComboChain(CombatActionId::LIGHT_ATTACK)));
                assert_eq!(r.fired_input, Some(CombatInput::LightAttack));
                // Window opens at 0.30 s. The previous tick was below it and this tick crossed it.
                assert!(prev_time < 0.30 - 1e-4, "fired too early: previous time {prev_time}");
                assert!(
                    prev_time + dt >= 0.30 - 1e-4,
                    "should fire on the first legal tick, prev {prev_time} -> {}",
                    prev_time + dt
                );
                fired_on_first_window_tick = true;
                break;
            }
            prev_time = state.active_action.as_ref().map_or(prev_time, |a| a.time_s);
        }
        assert!(fired_on_first_window_tick, "buffered attack never fired in its cancel window");
    }

    #[test]
    fn combo_chain_r1_r1_r1_fires_on_first_legal_frame_each_time() {
        let actions = action_set();
        let mut state = CombatantState::default();
        let mut buffer = InputBuffer::default();
        let dt = 1.0 / 60.0;

        buffer.push(CombatInput::LightAttack);
        let mut report = state.step(dt, &actions, &mut buffer);
        assert_eq!(report.started_action, Some(CombatActionId::LIGHT_ATTACK));
        assert_eq!(report.phase, ActionPhase::Windup);

        let mut total_starts = 1;
        // Feed another attack just before each cancel window opens and verify all three swings chain.
        for _ in 0..240 {
            let action_time = state.active_action.as_ref().map_or(0.0, |a| a.time_s);
            if total_starts < 3 && action_time > 0.22 && buffer.is_empty() {
                buffer.push(CombatInput::LightAttack);
            }
            report = state.step(dt, &actions, &mut buffer);
            if let Some(id) = report.started_action {
                assert_eq!(id, CombatActionId::LIGHT_ATTACK);
                assert!(matches!(report.cancel_kind, Some(CancelKind::ComboChain(CombatActionId::LIGHT_ATTACK))));
                total_starts += 1;
                if total_starts >= 3 {
                    break;
                }
            }
            // Active hitbox and strict heading lock align with the timeline.
            if report.action_id == Some(CombatActionId::LIGHT_ATTACK) && report.phase == ActionPhase::Active {
                assert!(report.hitbox_active);
                assert_eq!(report.allowed_turn_rate_rad_s, 0.0);
            }
        }
        assert_eq!(total_starts, 3, "three chained light attacks should execute");
        // Stamina was spent for every swing (and never went negative).
        assert!(state.stamina < state.max_stamina);
        assert!(state.stamina >= 0.0);
    }

    #[test]
    fn dodge_cancels_from_active_tail_on_first_legal_frame() {
        let actions = action_set();
        let mut state = CombatantState::default();
        let mut buffer = InputBuffer::default();
        let dt = 1.0 / 60.0;

        buffer.push(CombatInput::LightAttack);
        state.step(dt, &actions, &mut buffer);
        // Press dodge during active frames, before the dodge cancel window opens at 0.30 s.
        step_n(&mut state, &actions, &mut buffer, 10);
        buffer.push(CombatInput::Dodge { dir_local: Vec2::new(0.0, 1.0) });
        let mut prev_time = state.active_action.as_ref().unwrap().time_s;
        let mut cancelled = false;
        for _ in 0..60 {
            let r = state.step(dt, &actions, &mut buffer);
            if r.started_action == Some(CombatActionId::DODGE) {
                assert_eq!(r.cancel_kind, Some(CancelKind::Dodge));
                assert_eq!(r.fired_input, Some(CombatInput::Dodge { dir_local: Vec2::new(0.0, 1.0) }));
                assert!(prev_time < 0.30 - 1e-4 && prev_time + dt >= 0.30 - 1e-4, "prev {prev_time}");
                assert_eq!(state.last_dodge_dir_local, Vec2::new(0.0, 1.0));
                cancelled = true;
                break;
            }
            prev_time = state.active_action.as_ref().map_or(prev_time, |a| a.time_s);
        }
        assert!(cancelled, "buffered dodge should cancel the light attack");
        assert_eq!(state.active_action.as_ref().unwrap().action_id, CombatActionId::DODGE);
        // Roll into i-frames.
        let r = step_n(&mut state, &actions, &mut buffer, 4);
        assert!(r.invulnerable);
        assert!(r.phase == ActionPhase::Active || r.phase == ActionPhase::Recovery);
    }

    #[test]
    fn tracking_lock_strictly_zero_after_lock_time() {
        let actions = action_set();
        let mut state = CombatantState::default();
        let mut buffer = InputBuffer::default();
        let dt = 1.0 / 60.0;
        state.facing_yaw_rad = 0.0;

        buffer.push(CombatInput::LightAttack);
        let mut report = state.step(dt, &actions, &mut buffer);
        assert!(report.allowed_turn_rate_rad_s > 0.0);
        // Before lock: can rotate at up to the configured rate.
        let rate = report.allowed_turn_rate_rad_s;
        let before = state.facing_yaw_rad;
        state.turn_toward(std::f32::consts::PI, dt, rate);
        assert!(wrap_pi(state.facing_yaw_rad - before).abs() <= rate * dt + 1e-5);

        let mut locked = false;
        for _ in 0..20 {
            report = state.step(dt, &actions, &mut buffer);
            let t = report.action_time_s;
            if t >= light_action().tracking_lock_s - 1e-4 {
                assert_eq!(report.allowed_turn_rate_rad_s, 0.0, "turn rate at t={t}");
                locked = true;
                break;
            }
        }
        assert!(locked, "never reached tracking_lock_s");
        let before = state.facing_yaw_rad;
        state.turn_toward(2.5, dt, report.allowed_turn_rate_rad_s);
        assert_eq!(state.facing_yaw_rad, before, "heading must not change once locked");
    }

    #[test]
    fn hit_resolution_priority_matrix_and_no_double_hit() {
        let actions = action_set();

        // --- 1. Evaded: i-frames win with zero damage and arm the evade cue.
        let mut defender = CombatantState::default();
        let mut buffer = InputBuffer::default();
        buffer.push(CombatInput::Dodge { dir_local: Vec2::ZERO });
        defender.step(1.0 / 60.0, &actions, &mut buffer);
        let mut report = CombatStepReport::default();
        for _ in 0..6 {
            report = defender.step(1.0 / 60.0, &actions, &mut buffer);
            if report.invulnerable {
                break;
            }
        }
        assert!(report.invulnerable);
        let hp_before = defender.hp;
        let mut attacker = CombatantState::default();
        let res = defender.resolve_incoming_hit(
            &IncomingHit::new(40.0, 30.0, HEAVY_HITSTOP_S, Vec3::Z).with_attacker(9),
            Some(&mut attacker),
        );
        assert_eq!(res, HitResolution::Evaded);
        assert_eq!(defender.hp, hp_before);
        assert!(defender.evade_cue_s > 0.0);
        assert_eq!(attacker.hitstop_remaining_s, 0.0, "whiffed hit applies no hitstop");

        // Priority: an action with both i-frames and parry window resolves as Evaded.
        let mut overlap_actions = action_set();
        overlap_actions.push(CombatActionDef {
            id: CombatActionId::skill(1),
            duration_s: 0.5,
            iframe_start_s: 0.0,
            iframe_end_s: 0.3,
            parry_start_s: 0.0,
            parry_end_s: 0.3,
            ..CombatActionDef::default()
        });
        let mut overlap = CombatantState::default();
        let mut obuf = InputBuffer::default();
        obuf.push(CombatInput::Skill(1));
        overlap.step(1.0 / 60.0, &overlap_actions, &mut obuf);
        assert!(overlap.invulnerable && overlap.parry_active);
        assert_eq!(
            overlap.resolve_incoming_hit(&IncomingHit::new(20.0, 10.0, 0.05, Vec3::Z), None),
            HitResolution::Evaded
        );

        // --- 2. Parried: heavy hitstop ~0.13s, big poise damage, riposte opportunity on attacker.
        let mut parrier = CombatantState::default();
        let mut pbuf = InputBuffer::default();
        pbuf.push(CombatInput::Parry);
        parrier.step(1.0 / 60.0, &actions, &mut pbuf);
        let mut parry_report = CombatStepReport::default();
        for _ in 0..10 {
            parry_report = parrier.step(1.0 / 60.0, &actions, &mut pbuf);
            if parry_report.parry_active {
                break;
            }
        }
        assert!(parry_report.parry_active);
        let mut parry_attacker = CombatantState::default();
        let attacker_poise_before = parry_attacker.poise;
        let parry_hp_before = parrier.hp;
        let res = parrier.resolve_incoming_hit(
            &IncomingHit::new(60.0, 30.0, HEAVY_HITSTOP_S, Vec3::Z).with_attacker(4),
            Some(&mut parry_attacker),
        );
        assert_eq!(res, HitResolution::Parried);
        assert_eq!(parrier.hp, parry_hp_before, "parry negates all damage");
        assert!((parrier.hitstop_remaining_s - PARRY_HITSTOP_S).abs() < 1e-5);
        assert!((parry_attacker.hitstop_remaining_s - PARRY_HITSTOP_S).abs() < 1e-5);
        assert!(parry_attacker.poise <= attacker_poise_before - PARRY_POISE_DAMAGE + 1e-4);
        assert!(parry_attacker.riposte_window_s > 0.0, "parry must open riposte opportunity");
        assert!(parry_attacker.stagger_timer_s > 0.0, "parried attacker is staggered");

        // --- 3. Blocked: facing guard reduces damage to chip and drains stamina.
        let mut guard = CombatantState::default();
        guard.facing_yaw_rad = 0.0; // faces -Z
        guard.guarding = true;
        let mut attacker = CombatantState::default();
        let incoming = IncomingHit::new(40.0, 20.0, LIGHT_HITSTOP_S, Vec3::Z).with_stamina_damage(25.0);
        // attack_dir +Z means the blow travels toward +Z (attacker at -Z), which the defender faces.
        let res = guard.resolve_incoming_hit(&incoming, Some(&mut attacker));
        match res {
            HitResolution::Blocked { chip_damage, stamina_drained } => {
                assert!((chip_damage - 40.0 * 0.12).abs() < 1e-4);
                assert!((stamina_drained - 25.0).abs() < 1e-4);
            }
            other => panic!("expected Blocked, got {other:?}"),
        }
        assert_eq!(guard.hp, 320.0 - 40.0 * 0.12);
        assert_eq!(guard.stamina, 75.0);
        assert!(guard.guarding);
        assert!(attacker.hitstop_remaining_s > guard.hitstop_remaining_s, "asymmetric block hitstop");
        assert!((attacker.hitstop_remaining_s - LIGHT_HITSTOP_S).abs() < 1e-5);

        // Same hit from behind (defender facing +Z, attack_dir +Z) is a clean Hit, not a block.
        let mut back_stab = CombatantState::default();
        back_stab.facing_yaw_rad = std::f32::consts::PI;
        back_stab.guarding = true;
        let res = back_stab.resolve_incoming_hit(&incoming, None);
        assert!(matches!(res, HitResolution::Hit { .. }), "back hit bypasses guard: {res:?}");
        assert_eq!(back_stab.hp, 320.0 - 40.0);

        // --- 3b. GuardBroken: stamina drained to zero.
        let mut low = CombatantState::default();
        low.facing_yaw_rad = 0.0;
        low.guarding = true;
        low.stamina = 10.0;
        let res = low.resolve_incoming_hit(
            &IncomingHit::new(30.0, 20.0, HEAVY_HITSTOP_S, Vec3::Z).with_stamina_damage(25.0),
            None,
        );
        assert!(res.is_guard_broken(), "expected GuardBroken: {res:?}");
        assert_eq!(low.stamina, 0.0);
        assert!(!low.guarding);
        assert!(low.stagger_timer_s > 0.0 && low.riposte_window_s > 0.0);

        // --- 4. Hit and StanceBroken.
        let mut target = CombatantState::default();
        let mut attacker = CombatantState::default();
        let res = target.resolve_incoming_hit(
            &IncomingHit::new(35.0, 25.0, HEAVY_HITSTOP_S, Vec3::X).with_attacker(2),
            Some(&mut attacker),
        );
        match res {
            HitResolution::Hit { damage, poise_damage, flinch_dir, hitstop_s } => {
                assert_eq!(damage, 35.0);
                assert_eq!(poise_damage, 25.0);
                assert_eq!(flinch_dir, Vec3::X);
                assert!((hitstop_s - HEAVY_HITSTOP_S * DEFENDER_HITSTOP_SCALE).abs() < 1e-5);
            }
            other => panic!("expected Hit, got {other:?}"),
        }
        assert_eq!(target.hp, 320.0 - 35.0);
        assert_eq!(target.poise, 100.0 - 25.0);
        assert!(target.hitstop_remaining_s > 0.0);
        assert!((attacker.hitstop_remaining_s - HEAVY_HITSTOP_S).abs() < 1e-5);
        assert!(
            (attacker.hitstop_remaining_s - target.hitstop_remaining_s).abs() > 1e-3,
            "attacker/defender hitstop must be asymmetric"
        );

        let mut fragile = CombatantState::default();
        fragile.poise = 10.0;
        let mut buf = InputBuffer::default();
        buf.push(CombatInput::LightAttack);
        fragile.step(1.0 / 60.0, &actions, &mut buf);
        let mut attacker = CombatantState::default();
        let res = fragile.resolve_incoming_hit(
            &IncomingHit::new(20.0, 15.0, LIGHT_HITSTOP_S, Vec3::NEG_Z),
            Some(&mut attacker),
        );
        assert!(res.is_stance_broken(), "expected StanceBroken: {res:?}");
        assert_eq!(fragile.poise, 0.0);
        assert!(fragile.active_action.is_none(), "stance break interrupts the swing");
        assert!(!fragile.guarding);
        assert!(fragile.stagger_timer_s > 0.0);
        assert!(fragile.riposte_window_s > 0.0);
        assert!((fragile.hitstop_remaining_s - STANCE_BREAK_HITSTOP_S).abs() < 1e-5);
        assert!((attacker.hitstop_remaining_s - STANCE_BREAK_HITSTOP_S).abs() < 1e-5);

        // --- 5. No double hit within a single swing; a new action resets the hit list.
        let mut swinger = CombatantState::default();
        let mut sbuf = InputBuffer::default();
        sbuf.push(CombatInput::LightAttack);
        swinger.step(1.0 / 60.0, &actions, &mut sbuf);
        assert!(!swinger.register_hit_target(42), "cannot register before active hitbox");
        step_n(&mut swinger, &actions, &mut sbuf, 10);
        assert!(swinger.hitbox_active);
        assert!(swinger.register_hit_target(42));
        assert!(!swinger.register_hit_target(42), "same swing must never double-hit");
        assert!(swinger.register_hit_target(43));
        assert_eq!(swinger.active_action.as_ref().unwrap().already_hit_targets, vec![42, 43]);
        assert!(swinger.has_hit_target(42));
        // A cancellation starts a fresh action with a clean hit list.
        sbuf.push(CombatInput::Dodge { dir_local: Vec2::ZERO });
        let mut cancelled = false;
        for _ in 0..60 {
            let r = swinger.step(1.0 / 60.0, &actions, &mut sbuf);
            if r.started_action == Some(CombatActionId::DODGE) {
                cancelled = true;
                break;
            }
        }
        assert!(cancelled);
        assert!(swinger.active_action.as_ref().unwrap().already_hit_targets.is_empty());
    }

    #[test]
    fn regen_pauses_for_actions_guard_delay_and_resumes() {
        let actions = action_set();
        let mut state = CombatantState::default();
        let mut buffer = InputBuffer::default();
        let dt = 1.0 / 60.0;

        // Attack spends stamina and pauses regen while the action plays.
        buffer.push(CombatInput::HeavyAttack);
        state.step(dt, &actions, &mut buffer);
        assert_eq!(state.stamina, 100.0 - 28.0);
        let r = step_n(&mut state, &actions, &mut buffer, 20);
        assert!(r.stamina_regen_paused);
        assert_eq!(state.stamina, 72.0, "stamina must not regen during an attack");
        // Finish the heavy action and wait out the regen delay.
        step_n(&mut state, &actions, &mut buffer, 70);
        assert!(state.active_action.is_none());
        let r = step_n(&mut state, &actions, &mut buffer, 10);
        // Delay is 0.6 s; we have stepped past it by now.
        assert!(!r.stamina_regen_paused);
        assert!(state.stamina > 72.0);

        // Guard pauses regen and turns off when set_guard(false).
        state.stamina = 50.0;
        state.set_guard(true);
        let r = step_n(&mut state, &actions, &mut buffer, 10);
        assert!(r.stamina_regen_paused);
        assert_eq!(state.stamina, 50.0);
        state.set_guard(false);
        let r = step_n(&mut state, &actions, &mut buffer, 30);
        assert!(!r.stamina_regen_paused);
        assert!(state.stamina > 50.0);

        // Poise regen waits out its delay and pauses while staggered.
        state.poise = 40.0;
        state.poise_regen_delay_remaining_s = 0.5;
        let r = step_n(&mut state, &actions, &mut buffer, 10);
        assert!(r.poise_regen_paused);
        assert_eq!(state.poise, 40.0);
        step_n(&mut state, &actions, &mut buffer, 30);
        assert!(state.poise > 40.0);

        // Buffered GuardHold raises guard when idle.
        state.poise_regen_delay_remaining_s = 0.0;
        buffer.push(CombatInput::GuardHold);
        let r = state.step(dt, &actions, &mut buffer);
        assert!(r.guarding);
        assert_eq!(r.fired_input, Some(CombatInput::GuardHold));
        assert!(state.guarding);
    }

    #[test]
    fn hostile_and_degenerate_values_never_panic_or_nan() {
        let actions = action_set();
        let mut state = CombatantState::default();
        let mut buffer = InputBuffer::default();

        state.hp = f32::NAN;
        state.stamina = f32::INFINITY;
        state.poise = f32::NEG_INFINITY;
        state.facing_yaw_rad = f32::NAN;
        state.hitstop_remaining_s = f32::NAN;
        state.stamina_regen_per_s = f32::NAN;
        state.guard_cone_half_angle_rad = f32::INFINITY;
        buffer.push(CombatInput::Dodge { dir_local: Vec2::new(f32::NAN, f32::INFINITY) });

        let r = state.step(f32::NAN, &actions, &mut buffer);
        assert!(r.action_time_s.is_finite());
        assert!(state.hp.is_finite() && state.stamina.is_finite() && state.poise.is_finite());
        assert!(state.facing_yaw_rad.is_finite());

        // Missing action ids, zero-duration actions and empty action lists are safe.
        let mut empty = CombatantState::default();
        let mut buf = InputBuffer::default();
        buf.push(CombatInput::LightAttack);
        let r = empty.step(1.0 / 60.0, &[], &mut buf);
        assert_eq!(r.started_action, None);
        assert_eq!(r.phase, ActionPhase::Finished);
        let zero = vec![CombatActionDef { id: CombatActionId::LIGHT_ATTACK, duration_s: 0.0, ..CombatActionDef::default() }];
        buf.push(CombatInput::LightAttack);
        let r = empty.step(1.0 / 60.0, &zero, &mut buf);
        assert_eq!(r.started_action, None);

        // Hitting with non-finite incoming values is finite and safe.
        let res = empty.resolve_incoming_hit(
            &IncomingHit {
                attacker_id: 0,
                damage: f32::NAN,
                poise_damage: f32::INFINITY,
                stamina_damage: f32::NAN,
                hitstop_s: f32::NEG_INFINITY,
                camera_trauma: f32::NAN,
                attack_dir: Vec3::new(f32::NAN, 0.0, f32::INFINITY),
            },
            None,
        );
        assert!(res.damage_taken().is_finite());
        assert!(res.flinch_dir().is_finite());
        assert!(empty.hp.is_finite() && empty.poise.is_finite());
        assert!(empty.hitstop_remaining_s.is_finite());
    }

    #[test]
    fn combat_soak_60hz_is_deterministic_and_bounded() {
        let actions = action_set();
        let dt = 1.0 / 60.0;

        fn run_soak(actions: &[CombatActionDef], dt: f32) -> (CombatantState, CombatantState, usize, usize) {
            let mut a = CombatantState::default();
            let mut b = CombatantState::default();
            a.facing_yaw_rad = 0.0;
            b.facing_yaw_rad = std::f32::consts::PI;
            let mut buf_a = InputBuffer::default();
            let mut buf_b = InputBuffer::default();
            let mut hits = 0usize;
            let mut parries = 0usize;

            for tick in 0..3600u32 {
                // Deterministic scripted inputs (no RNG): alternating pressure, guard, dodge, parry.
                match tick % 97 {
                    0 | 23 | 31 => buf_a.push(CombatInput::LightAttack),
                    55 => buf_a.push(CombatInput::HeavyAttack),
                    70 => buf_a.push(CombatInput::Dodge { dir_local: Vec2::new(1.0, 0.0) }),
                    84 => buf_a.push(CombatInput::GuardHold),
                    _ => {}
                }
                match tick % 113 {
                    0 | 19 => buf_b.push(CombatInput::LightAttack),
                    41 => buf_b.push(CombatInput::Parry),
                    63 => buf_b.push(CombatInput::Dodge { dir_local: Vec2::new(0.0, 1.0) }),
                    _ => {}
                }

                let ra = a.step(dt, actions, &mut buf_a);
                let rb = b.step(dt, actions, &mut buf_b);

                // Attacker A lands a registered hit once per swing while its hitbox is active.
                if ra.hitbox_active {
                    let key = (a.active_action.as_ref().map_or(0, |x| x.action_id.0) + tick) % 2 + 1;
                    if a.register_hit_target(key) {
                        let def = a.active_action_def(actions).cloned();
                        if let Some(def) = def {
                            let incoming = IncomingHit::new(
                                def.damage,
                                def.poise_damage,
                                def.hitstop_s,
                                b.facing_dir(),
                            )
                            .with_attacker(1)
                            .with_stamina_damage(def.poise_damage);
                            let res = b.resolve_incoming_hit(&incoming, Some(&mut a));
                            if res.damage_taken() > 0.0 {
                                hits += 1;
                            }
                            if res.is_parried() {
                                parries += 1;
                            }
                        }
                    }
                }
                // Press some inputs even while hitstop is active to exercise buffering.
                if ra.in_hitstop && tick % 3 == 0 {
                    buf_a.push(CombatInput::LightAttack);
                }

                for (i, v) in [a.hp, a.stamina, a.poise, a.hitstop_remaining_s, b.hp, b.stamina, b.poise, b.hitstop_remaining_s]
                    .into_iter()
                    .enumerate()
                {
                    assert!(v.is_finite(), "non-finite combat value at tick {tick} index {i}: {v}");
                }
                assert!(a.hp >= 0.0 && a.hp <= a.max_hp);
                assert!(a.stamina >= 0.0 && a.stamina <= a.max_stamina);
                assert!(a.poise >= 0.0 && a.poise <= a.max_poise);
                assert!(b.hp >= 0.0 && b.hp <= b.max_hp);
                assert!(b.stamina >= 0.0 && b.stamina <= b.max_stamina);
                assert!(b.poise >= 0.0 && b.poise <= b.max_poise);
                assert!(ra.action_time_s.is_finite() && rb.action_time_s.is_finite());
            }
            (a, b, hits, parries)
        }

        let (a1, b1, hits1, parries1) = run_soak(&actions, dt);
        let (a2, b2, hits2, parries2) = run_soak(&actions, dt);
        assert_eq!(a1, a2, "same inputs must produce bit-identical combat state");
        assert_eq!(b1, b2);
        assert_eq!((hits1, parries1), (hits2, parries2));
        assert!(hits1 > 0, "soak should land hits");
        assert!(parries1 > 0, "soak should exercise the parry branch");
        assert_eq!(a1.last_dodge_dir_local, Vec2::new(1.0, 0.0));
    }
}
