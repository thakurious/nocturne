//! Non-interactive modes and the shared boot code (level generation, imported rifle, game construction).

pub mod bench;
pub mod capture;
pub mod headless;
pub mod selftest;

use crate::assets;
use crate::cli::Cli;
use crate::game::{Game, GameSettings};
use kestrel_sound::SoundDirector;
use nocturne_procgen::{LevelDesc, LevelGenParams};
use nocturne_render::Renderer;

pub const DEFAULT_SEED: u64 = 0x4B45_5354;

pub fn generate_level(texture_size: u32, seed: Option<u64>) -> LevelDesc {
    let t0 = std::time::Instant::now();
    let mut params = LevelGenParams { texture_size, ..LevelGenParams::default() };
    if let Some(s) = seed {
        params.seed = s;
    }
    let level = nocturne_procgen::generate_level(&params);
    eprintln!("[kestrel] generate_level: {:.2} s (seed {:#x}, textures {texture_size})", t0.elapsed().as_secs_f32(), level.seed);
    level
}

pub fn game_settings(cli: &Cli) -> GameSettings {
    let mut s = GameSettings::default();
    if let Some(x) = cli.sensitivity {
        s.input.sensitivity = x.clamp(0.05, 10.0);
    }
    if let Some(f) = cli.fov {
        s.fx.base_fov_deg = f.clamp(50.0, 110.0);
    }
    s
}

/// Build the whole game on an existing renderer: level, GPU scene, imported rifle (falls back to the code-built one and
/// says so once), simulation, presentation. `sound` is None for headless modes.
pub fn make_game(r: &mut Renderer, cli: &Cli, sound: Option<SoundDirector>) -> Game {
    let level = generate_level(cli.texture_size, cli.seed);
    let seed = cli.seed.unwrap_or(level.seed);
    let t1 = std::time::Instant::now();
    // Level materials first (the tiling arrays take their size from the first one), then the hero rifle.
    let mut game = Game::new(r, level, seed, game_settings(cli), sound, None);
    let t_scene = t1.elapsed().as_secs_f32();
    let rifle = match assets::assets_root() {
        Some(root) => match assets::load_vx9(&root).and_then(|m| assets::build_imported_rifle(r, &m)) {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("[kestrel] imported rifle unavailable ({e}); using the code-built rifle");
                None
            }
        },
        None => {
            eprintln!("[kestrel] assets/ not found (set KESTREL_ASSETS); using the code-built rifle");
            None
        }
    };
    if let Some(a) = rifle {
        game.install_rifle(a);
    }
    // W4-W10: draw the scanned props in place of the code-built barrels and rocks (visual only); a missing folder or
    // a prop that does not fit is logged and the code-built mesh stays. Called AFTER the rifle (orchestrator, 15 Dec):
    // the renderer has one hero texture array whose size the first user sets, and the rifle, always in view, must
    // keep its 2048 px set. The props' 1024 px maps are stored at 2048 until the renderer gets a second size class.
    game.scene.install_prop_models(r, &game.level, cli.props_enabled(), assets::assets_root().as_deref()); // W4-W10
    let ts = r.texture_stats();
    eprintln!(
        "[kestrel] scene {:.2} s: {} instances, {} lights, {} meshes; textures {} {} px, {}/{} layers, {:.1} MB; hero {} px x{} = {:.1} MB",
        t_scene,
        game.scene.static_count,
        game.scene.lights.len(),
        game.scene.mesh_count(),
        if r.textures_compressed() { "BC7/BC5" } else { "RGBA8" },
        r.texture_size_px(),
        ts.layers_used,
        ts.layers_allocated,
        ts.vram_bytes as f64 / 1e6,
        ts.hero_size,
        ts.hero_layers,
        ts.hero_vram_bytes as f64 / 1e6
    );
    game
}
