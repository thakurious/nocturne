//! Spawn menu and sandbox panel: row definitions and the `SandboxCmd` each row drives. The shell navigates with
//! `menu_cursor` (`HudInput`) and calls `Presenter::menu_rows` to know how many rows exist, then one of the
//! `*_cmd` functions below when the player selects or adjusts a row.
//!
//! Gap found while building this (see the wave3-effects-hud report): `kestrel_proto::Snapshot` carries
//! `FabItem::Prop(u16)` by index only, with no catalog of prop names/count, so the Presenter cannot know what the
//! real level's spawnable props are. `Catalog` below is an optional, additively-set substitute (generic
//! placeholder labels "Prop 00".. until the shell supplies real names via `Presenter::set_prop_catalog`); the
//! existing `Presenter::new(seed)` signature is unchanged so a shell already coding against the stub keeps working.

use kestrel_proto::{EnemyKind, FabItem, HudView, SandboxCmd};

pub const DEFAULT_PROP_SLOTS: usize = 10;

#[derive(Clone, Debug)]
pub struct Catalog {
    pub prop_names: Vec<String>,
}
impl Default for Catalog {
    fn default() -> Self {
        Self { prop_names: (0..DEFAULT_PROP_SLOTS).map(|i| format!("Prop {i:02}")).collect() }
    }
}

const ENEMY_KINDS: [EnemyKind; 3] = [EnemyKind::Wasp, EnemyKind::Tick, EnemyKind::Sentry];
fn enemy_label(k: EnemyKind) -> &'static str {
    match k {
        EnemyKind::Wasp => "Wasp (hover drone)",
        EnemyKind::Tick => "Tick (walker)",
        EnemyKind::Sentry => "Sentry (turret)",
    }
}

/// Spawn menu row count: props from the catalog, then the three machine kinds.
pub fn spawn_row_count(catalog: &Catalog) -> usize {
    catalog.prop_names.len() + ENEMY_KINDS.len()
}
pub fn spawn_row_label(row: usize, catalog: &Catalog) -> String {
    if row < catalog.prop_names.len() {
        catalog.prop_names[row].clone()
    } else {
        enemy_label(ENEMY_KINDS[(row - catalog.prop_names.len()).min(ENEMY_KINDS.len() - 1)]).to_string()
    }
}
/// What selecting (primary action, e.g. Enter) a spawn-menu row does: picks the Fabricator's active item
/// (ARCHITECTURE.md 5.6: "the menu selects, fire places").
pub fn spawn_row_cmd(row: usize, catalog: &Catalog) -> Option<SandboxCmd> {
    if row < catalog.prop_names.len() {
        Some(SandboxCmd::SelectFabItem(FabItem::Prop(row as u16)))
    } else {
        let i = row - catalog.prop_names.len();
        ENEMY_KINDS.get(i).map(|k| SandboxCmd::SelectFabItem(FabItem::Enemy(*k)))
    }
}

/// Sandbox panel rows, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxRow {
    TimeOfDay,
    DayRate,
    TimeScale,
    GodMode,
    InfiniteAmmo,
    EnemiesPassive,
    ClearProps,
    ClearEnemies,
    ResetWorld,
    Respawn,
}
pub const SANDBOX_ROWS: [SandboxRow; 10] =
    [SandboxRow::TimeOfDay, SandboxRow::DayRate, SandboxRow::TimeScale, SandboxRow::GodMode, SandboxRow::InfiniteAmmo, SandboxRow::EnemiesPassive, SandboxRow::ClearProps, SandboxRow::ClearEnemies, SandboxRow::ResetWorld, SandboxRow::Respawn];
pub fn sandbox_row_count() -> usize {
    SANDBOX_ROWS.len()
}
pub fn sandbox_row_label(row: usize) -> &'static str {
    match SANDBOX_ROWS.get(row) {
        Some(SandboxRow::TimeOfDay) => "Time of day",
        Some(SandboxRow::DayRate) => "Day rate",
        Some(SandboxRow::TimeScale) => "Time scale",
        Some(SandboxRow::GodMode) => "God mode",
        Some(SandboxRow::InfiniteAmmo) => "Infinite ammo",
        Some(SandboxRow::EnemiesPassive) => "Machines passive",
        Some(SandboxRow::ClearProps) => "Clear props",
        Some(SandboxRow::ClearEnemies) => "Clear machines",
        Some(SandboxRow::ResetWorld) => "Reset world",
        Some(SandboxRow::Respawn) => "Respawn",
        None => "",
    }
}
/// Current value text for a row that displays one (time of day, rates, toggle state); empty for action rows.
pub fn sandbox_row_value(row: usize, hud: &HudView, time_of_day: f32, day_rate: f32, time_scale: f32) -> String {
    match SANDBOX_ROWS.get(row) {
        Some(SandboxRow::TimeOfDay) => format!("{:02.0}:{:02.0}", time_of_day.floor(), (time_of_day.fract() * 60.0).floor()),
        Some(SandboxRow::DayRate) => format!("{day_rate:.1} h/s"),
        Some(SandboxRow::TimeScale) => format!("{time_scale:.2}x"),
        Some(SandboxRow::GodMode) => on_off(hud.god_mode).to_string(),
        Some(SandboxRow::InfiniteAmmo) => on_off(hud.infinite_ammo).to_string(),
        Some(SandboxRow::EnemiesPassive) => on_off(hud.enemies_passive).to_string(),
        _ => String::new(),
    }
}
fn on_off(b: bool) -> &'static str {
    if b { "ON" } else { "OFF" }
}

/// Primary action (Enter / fire) for a sandbox row: toggles flip, actions trigger, adjustable rows do nothing
/// here (use `sandbox_adjust_cmd` with left/right).
pub fn sandbox_select_cmd(row: usize, hud: &HudView) -> Option<SandboxCmd> {
    match SANDBOX_ROWS.get(row)? {
        SandboxRow::GodMode => Some(SandboxCmd::SetGodMode(!hud.god_mode)),
        SandboxRow::InfiniteAmmo => Some(SandboxCmd::SetInfiniteAmmo(!hud.infinite_ammo)),
        SandboxRow::EnemiesPassive => Some(SandboxCmd::SetEnemiesPassive(!hud.enemies_passive)),
        SandboxRow::ClearProps => Some(SandboxCmd::ClearProps),
        SandboxRow::ClearEnemies => Some(SandboxCmd::ClearEnemies),
        SandboxRow::ResetWorld => Some(SandboxCmd::ResetWorld),
        SandboxRow::Respawn => Some(SandboxCmd::Respawn),
        SandboxRow::TimeOfDay | SandboxRow::DayRate | SandboxRow::TimeScale => None,
    }
}
/// Left/right adjustment (`dir` = -1 or +1) for the numeric rows.
pub fn sandbox_adjust_cmd(row: usize, time_of_day: f32, day_rate: f32, time_scale: f32, dir: f32) -> Option<SandboxCmd> {
    match SANDBOX_ROWS.get(row)? {
        SandboxRow::TimeOfDay => Some(SandboxCmd::SetTimeOfDay((time_of_day + dir * 0.5).rem_euclid(24.0))),
        SandboxRow::DayRate => Some(SandboxCmd::SetDayRate((day_rate + dir * 0.25).max(0.0))),
        SandboxRow::TimeScale => Some(SandboxCmd::SetTimeScale((time_scale + dir * 0.1).clamp(0.05, 2.0))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_rows_cover_props_and_enemies() {
        let cat = Catalog::default();
        let n = spawn_row_count(&cat);
        assert_eq!(n, DEFAULT_PROP_SLOTS + 3);
        for r in 0..n {
            assert!(spawn_row_cmd(r, &cat).is_some());
            assert!(!spawn_row_label(r, &cat).is_empty());
        }
    }

    #[test]
    fn sandbox_toggle_flips_current_state() {
        let mut hud = HudView::default();
        hud.god_mode = false;
        let cmd = sandbox_select_cmd(3, &hud).unwrap();
        assert_eq!(cmd, SandboxCmd::SetGodMode(true));
    }

    #[test]
    fn every_sandbox_row_has_a_label() {
        for r in 0..sandbox_row_count() {
            assert!(!sandbox_row_label(r).is_empty());
        }
    }
}
