//! kestrel_sim: the whole game simulation (player, weapons, props, projectiles, damage, sandbox), no GPU, no audio.
//! Contract types live in `kestrel_proto`; see docs/WAVE3.md section 3.
//!
//! Layout: `core` (all state except machines, implements `EnemyHost` in `host`), `world` (facade: tick, snapshot,
//! sandbox commands), `player`, `weapons`, `tools` (Gauntlet, Fabricator), `props`, `explosion`, `ents`, `save`,
//! `bot` + `headless` (scripted player and invariant checks).

pub mod bot;
pub mod core;
pub mod ents;
pub mod explosion;
pub mod headless;
pub mod host;
pub mod player;
pub mod props;
pub mod testkit;
pub mod save;
pub mod tools;
pub mod util;
pub mod weapons;
pub mod world;

pub use world::World;

/// Result of `kestrel --headless-sim`.
#[derive(Clone, Debug, Default)]
pub struct HeadlessReport {
    pub ticks: u64,
    pub json: String,
    /// Invariant failures (NaN, tunnelling, bodies below the world...). Non-empty => exit code 1.
    pub failures: Vec<String>,
}

pub use headless::{check_invariants, event_name, run_headless, run_headless_seeded};
