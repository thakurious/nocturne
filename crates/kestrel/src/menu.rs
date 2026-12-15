//! Menu rows and what activating them does. The presenter (`kestrel_present`) draws the open menu; the shell owns the
//! cursor and turns the selected row into `SandboxCmd`s. ROW ORDER IS THE CONTRACT with the presenter (also posted on the
//! WAVE3.md status board):
//!
//! * `Menu::Spawn`: one row per entry of `LevelDesc::prop_defs` (in order), then Wasp, Tick, Sentry.
//! * `Menu::Sandbox`: time of day, day rate, time scale, god mode, infinite ammo, machines passive, clear props,
//!   clear machines, reset world, respawn (see `SandboxRow`).
//!
//! Enter on a spawn row spawns where the player aims AND selects it as the Fabricator item; Left/Right on sandbox sliders
//! adjust them.

use kestrel_proto::{EnemyKind, FabItem, SandboxCmd, Snapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxRow {
    TimeOfDay,
    DayRate,
    TimeScale,
    GodMode,
    InfiniteAmmo,
    Passive,
    ClearProps,
    ClearMachines,
    ResetWorld,
    Respawn,
}

pub const SANDBOX_ROWS: [SandboxRow; 10] = [
    SandboxRow::TimeOfDay,
    SandboxRow::DayRate,
    SandboxRow::TimeScale,
    SandboxRow::GodMode,
    SandboxRow::InfiniteAmmo,
    SandboxRow::Passive,
    SandboxRow::ClearProps,
    SandboxRow::ClearMachines,
    SandboxRow::ResetWorld,
    SandboxRow::Respawn,
];

/// Values the shell remembers for sliders (the sim owns the real ones; these are what the next command will set).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SandboxState {
    pub day_rate: f32,
    pub time_scale: f32,
}
impl Default for SandboxState {
    fn default() -> Self {
        Self { day_rate: 0.0, time_scale: 1.0 }
    }
}

pub const DAY_RATES: [f32; 5] = [0.0, 0.05, 0.25, 1.0, 4.0];
pub const TIME_SCALES: [f32; 5] = [0.1, 0.25, 0.5, 1.0, 2.0];

pub fn spawn_row_count(prop_defs: usize) -> usize {
    prop_defs + 3
}

fn step_in<T: Copy + PartialEq>(list: &[T], cur: T, dir: i32) -> T {
    let i = list.iter().position(|v| *v == cur).unwrap_or(list.len() / 2) as i32;
    list[(i + dir).clamp(0, list.len() as i32 - 1) as usize]
}

/// Enter on a spawn row.
pub fn activate_spawn(row: usize, prop_defs: usize) -> Vec<SandboxCmd> {
    if row < prop_defs {
        vec![SandboxCmd::SelectFabItem(FabItem::Prop(row as u16)), SandboxCmd::SpawnProp { kind: row as u16, at: None }]
    } else {
        let kind = [EnemyKind::Wasp, EnemyKind::Tick, EnemyKind::Sentry].get(row - prop_defs).copied();
        match kind {
            Some(k) => vec![SandboxCmd::SelectFabItem(FabItem::Enemy(k)), SandboxCmd::SpawnEnemy { kind: k, at: None }],
            None => vec![],
        }
    }
}

/// Enter (dir = 0) or Left/Right (dir = -1 / +1) on a sandbox row.
pub fn activate_sandbox(row: usize, dir: i32, snap: &Snapshot, st: &mut SandboxState) -> Vec<SandboxCmd> {
    let Some(r) = SANDBOX_ROWS.get(row) else { return vec![] };
    let hud = &snap.hud;
    match r {
        SandboxRow::TimeOfDay => {
            let step = if dir == 0 { 1.0 } else { dir as f32 };
            vec![SandboxCmd::SetTimeOfDay((snap.time_of_day + step).rem_euclid(24.0))]
        }
        SandboxRow::DayRate => {
            st.day_rate = step_in(&DAY_RATES, st.day_rate, if dir == 0 { 1 } else { dir });
            if dir == 0 && st.day_rate >= *DAY_RATES.last().unwrap() {
                st.day_rate = 0.0;
            }
            vec![SandboxCmd::SetDayRate(st.day_rate)]
        }
        SandboxRow::TimeScale => {
            st.time_scale = step_in(&TIME_SCALES, st.time_scale, if dir == 0 { 1 } else { dir });
            if dir == 0 && st.time_scale >= *TIME_SCALES.last().unwrap() {
                st.time_scale = TIME_SCALES[0];
            }
            vec![SandboxCmd::SetTimeScale(st.time_scale)]
        }
        SandboxRow::GodMode => vec![SandboxCmd::SetGodMode(!hud.god_mode)],
        SandboxRow::InfiniteAmmo => vec![SandboxCmd::SetInfiniteAmmo(!hud.infinite_ammo)],
        SandboxRow::Passive => vec![SandboxCmd::SetEnemiesPassive(!hud.enemies_passive)],
        SandboxRow::ClearProps => vec![SandboxCmd::ClearProps],
        SandboxRow::ClearMachines => vec![SandboxCmd::ClearEnemies],
        SandboxRow::ResetWorld => vec![SandboxCmd::ResetWorld],
        SandboxRow::Respawn => vec![SandboxCmd::Respawn],
    }
}

/// Move a cursor by `delta` rows, wrapping.
pub fn move_cursor(cursor: usize, delta: i32, rows: usize) -> usize {
    if rows == 0 {
        return 0;
    }
    (cursor as i32 + delta).rem_euclid(rows as i32) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_rows_map_to_props_then_machines() {
        assert_eq!(spawn_row_count(12), 15);
        assert_eq!(activate_spawn(2, 12), vec![SandboxCmd::SelectFabItem(FabItem::Prop(2)), SandboxCmd::SpawnProp { kind: 2, at: None }]);
        assert_eq!(activate_spawn(12, 12), vec![SandboxCmd::SelectFabItem(FabItem::Enemy(EnemyKind::Wasp)), SandboxCmd::SpawnEnemy { kind: EnemyKind::Wasp, at: None }]);
        assert_eq!(activate_spawn(14, 12)[1], SandboxCmd::SpawnEnemy { kind: EnemyKind::Sentry, at: None });
        assert!(activate_spawn(15, 12).is_empty());
    }

    #[test]
    fn sandbox_rows_issue_the_expected_commands() {
        let mut snap = Snapshot::default();
        snap.time_of_day = 23.5;
        let mut st = SandboxState::default();
        assert_eq!(activate_sandbox(0, 1, &snap, &mut st), vec![SandboxCmd::SetTimeOfDay(0.5)]);
        assert_eq!(activate_sandbox(0, -1, &snap, &mut st), vec![SandboxCmd::SetTimeOfDay(22.5)]);
        assert_eq!(activate_sandbox(1, 1, &snap, &mut st), vec![SandboxCmd::SetDayRate(0.05)]);
        assert_eq!(activate_sandbox(2, -1, &snap, &mut st), vec![SandboxCmd::SetTimeScale(0.5)]);
        snap.hud.god_mode = true;
        assert_eq!(activate_sandbox(3, 0, &snap, &mut st), vec![SandboxCmd::SetGodMode(false)]);
        assert_eq!(activate_sandbox(8, 0, &snap, &mut st), vec![SandboxCmd::ResetWorld]);
        assert!(activate_sandbox(99, 0, &snap, &mut st).is_empty());
    }

    #[test]
    fn cursor_wraps() {
        assert_eq!(move_cursor(0, -1, 5), 4);
        assert_eq!(move_cursor(4, 1, 5), 0);
        assert_eq!(move_cursor(0, 1, 0), 0);
    }
}
