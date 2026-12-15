//! `--capture`: headless, deterministic PNG capture of named views.
//!
//! Guides: `deterministic-scene-capture--remorses-castle-valley` (one owner of the clock: manual ticks, a fixed warm-up,
//! then stills; no wall clock anywhere) and `named-camera-views--starknightt-ink-flight` (explicit lens per view, history
//! reset on every cut).
//!
//! Views: `spawn` / `player` (the player's own camera with the viewmodel), `weaponN` and `weaponN_ads` (N = 1..5: select
//! that weapon first), `inspectN` (the weapon as a world object, 3/4 view filling the frame, under the real lighting),
//! plus every named level view (see `--list-views`). `--script NAME[:TICKS]` runs a scripted input sequence before the
//! first view; views are then taken in order from the same simulation state.

use crate::cli::{apply_list, Cli};
use crate::game::Game;
use crate::script;
use glam::{Mat4, Quat, Vec3};
use glam::Vec2; // W4-W11
use kestrel_proto::{Buttons, PlayerInput, SandboxCmd, WeaponKind, WeaponPhase};
use nocturne_render::*;
use std::path::Path;

pub fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let file = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(rgba)).map_err(|e| format!("png encode: {e}"))
}

pub fn offscreen_settings(cli: &Cli) -> RenderSettings {
    let mut s = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        s.debug_view = d;
    }
    crate::cli::shell_defaults(&mut s);
    s.auto_exposure = false; // deterministic captures: exposure comes from the lighting model only
    apply_list(&cli.overrides, &mut s);
    s.dynamic_resolution = false; // captures are deterministic: no timing-driven scale
    s
}

/// One tick with scripted input, then age the effects by one tick (the presenter advances per frame in play; in a
/// capture the "frames" are the ticks).
pub fn step_tick(game: &mut Game, input: PlayerInput, cmds: Vec<SandboxCmd>) {
    game.cmds.extend(cmds);
    game.tick(input);
    let cam = game.player_camera(1.0, false).0;
    game.presenter.update(nocturne_core::SIM_DT, &cam, &game.snap);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ViewKind {
    Player,
    Weapon(WeaponKind, bool),
    Inspect(WeaponKind),
    Level,
}

fn weapon_from_digit(d: char) -> Option<WeaponKind> {
    WeaponKind::ALL.get((d.to_digit(10)? as usize).checked_sub(1)?).copied()
}

fn parse_view(name: &str, game: &Game) -> Option<ViewKind> {
    if name == "spawn" || name == "player" {
        return Some(ViewKind::Player);
    }
    if let Some(rest) = name.strip_prefix("weapon") {
        let mut c = rest.chars();
        let w = weapon_from_digit(c.next()?)?;
        return Some(ViewKind::Weapon(w, c.as_str() == "_ads"));
    }
    if let Some(rest) = name.strip_prefix("inspect") {
        return Some(ViewKind::Inspect(if rest.is_empty() { WeaponKind::PulseRifle } else { weapon_from_digit(rest.chars().next()?)? }));
    }
    if name == "cam" || game.scene.view(name).is_some() {
        return Some(ViewKind::Level);
    }
    None
}

fn level_camera(game: &Game, name: &str) -> Option<Camera> {
    // W4-W11: eye 1.7 m above ground, 9 m from a basin corner, looking across the water.
    if name == "reservoir" { // W4-W11
        let w = game.level.water.first()?; // W4-W11
        let c = Vec2::new(w.center.x, w.center.z); // W4-W11
        let outer = w.half_extent + Vec2::splat(0.4); // W4-W11
        let corner = c + outer; // W4-W11
        let out = (corner - c).normalize_or_zero(); // W4-W11
        let eye_xz = corner + out * 9.0; // W4-W11
        let ground = game.level.heightfield.height_at(eye_xz.x, eye_xz.y); // W4-W11
        let eye = Vec3::new(eye_xz.x, ground + 1.7, eye_xz.y); // W4-W11
        let target = Vec3::new(c.x, w.level, c.y); // W4-W11
        return Some(Camera::look_at(eye, target, 65f32.to_radians())); // W4-W11
    } // W4-W11
    if name == "cam" {
        if let Ok(v) = std::env::var("NOCTURNE_CAM") {
            let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if n.len() >= 6 {
                return Some(Camera::look_at(Vec3::new(n[0], n[1], n[2]), Vec3::new(n[3], n[4], n[5]), n.get(6).copied().unwrap_or(60.0).to_radians()));
            }
        }
    }
    game.scene.view(name).map(|v| Camera::look_at(v.eye, v.target, v.fov_deg.to_radians()))
}

/// Run ticks until the player holds `kind` in a settled pose (and, for `ads`, the sight is on the axis).
fn prepare_weapon(game: &mut Game, kind: WeaponKind, ads: bool) {
    for i in 0..260 {
        let mut inp = PlayerInput::default();
        if i == 0 {
            inp.select_weapon = Some(kind);
        }
        if ads {
            inp.held.set(Buttons::ALT_FIRE, true);
            if i == 0 {
                inp.pressed.set(Buttons::ALT_FIRE, true);
            }
        }
        step_tick(game, inp, vec![]);
        let w = &game.snap.player.weapon;
        let settled = w.kind == kind && matches!(w.phase, WeaponPhase::Idle) && game.vm.shown == kind && (!ads || game.vm.aim_blend() > 0.985);
        if settled && i > 20 {
            // a few more ticks so springs and the aim blend are fully at rest
            for _ in 0..30 {
                let mut inp = PlayerInput::default();
                if ads {
                    inp.held.set(Buttons::ALT_FIRE, true);
                }
                step_tick(game, inp, vec![]);
            }
            return;
        }
    }
    eprintln!("[kestrel] weapon {kind:?} did not settle in 260 ticks (is the sim real yet?)");
}

/// The weapon as an ordinary world object, seen 3/4 from its right side, scaled by distance to fill the frame.
fn inspect_setup(game: &mut Game, kind: WeaponKind, aspect: f32) -> Camera {
    let (base_cam, _) = game.player_camera(1.0, false);
    let fov = 38f32.to_radians();
    // Look away from the key light (sun or moon) so the side of the weapon we see is the lit one.
    let sun = Environment::at_time(game.time_of_day()).sun_dir;
    let away = Vec3::new(-sun.x, 0.0, -sun.z).normalize_or_zero();
    let yaw = if away == Vec3::ZERO { 0.0 } else { away.x.atan2(-away.z) };
    let asset = game.scene.viewmodels[kind as usize].clone();
    let len = asset.length.max(0.4);
    let d = (len / (0.86 * 2.0 * (fov * 0.5).tan() * aspect)).max(0.35);
    let cam = Camera::new(base_cam.pos, Quat::from_rotation_y(-yaw), fov);
    let center = Vec3::new(0.0, -0.05, asset.muzzle.z + len * 0.5);
    let orient = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2 + 0.30) * Quat::from_rotation_x(-0.10);
    let base = Mat4::from_rotation_translation(cam.rot, cam.pos) * Mat4::from_translation(Vec3::new(0.0, 0.0, -d)) * Mat4::from_quat(orient) * Mat4::from_translation(-center);
    let mut out = Vec::new();
    for p in &asset.parts {
        let mut inst = MeshInstance::new(p.mesh, p.material, base * p.local);
        inst.emissive = p.emissive;
        inst.flags = InstanceFlags::CAST_SHADOW;
        out.push(inst);
    }
    game.extra_instances = out;
    cam
}

#[allow(clippy::too_many_arguments)]
fn capture_views(game: &mut Game, renderer: &mut Renderer, cli: &Cli, view_names: &[String], out: &Path, w: u32, h: u32, suffix: &str) -> Result<(), String> {
    for name in view_names {
        let kind = parse_view(name, game).ok_or_else(|| format!("unknown view '{name}' (see --list-views)"))?;
        game.extra_instances.clear();
        game.hide_viewmodel = cli.no_viewmodel || matches!(kind, ViewKind::Level | ViewKind::Inspect(_));
        let cam: Option<Camera> = match kind {
            ViewKind::Player => None,
            ViewKind::Weapon(k, ads) => {
                prepare_weapon(game, k, ads);
                None
            }
            ViewKind::Inspect(k) => Some(inspect_setup(game, k, w as f32 / h as f32)),
            ViewKind::Level => level_camera(game, name),
        };
        renderer.reset_history();
        // Bounce light is computed on a worker thread for this camera position: render until it has settled so a
        // capture never shows a half-finished state (gives up after 60 s).
        let t_gi = std::time::Instant::now();
        while renderer.gi_pending() && t_gi.elapsed().as_secs_f32() < 60.0 {
            let f = game.frame(renderer, 1.0, nocturne_core::SIM_DT, 0.0, cam, (w, h));
            let _ = renderer.render_to_rgba8(&f);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut transp_sum = 0.0f32;
        let mut transp_n = 0u32;
        let converge = cli.converge.max(1);
        for i in 0..converge {
            let f = game.frame(renderer, 1.0, nocturne_core::SIM_DT, 0.0, cam, (w, h));
            let (_, st) = renderer.render_to_rgba8_with_stats(&f);
            if i >= 2 {
                if let Some(ms) = st.passes.iter().find(|p| p.name == nocturne_render::pass_names::TRANSPARENT).and_then(|p| p.gpu_ms) {
                    transp_sum += ms;
                    transp_n += 1;
                }
            }
        }
        let (px, st) = {
            let f = game.frame(renderer, 1.0, nocturne_core::SIM_DT, 0.0, cam, (w, h));
            renderer.render_to_rgba8_with_stats(&f)
        };
        let transp = st.passes.iter().find(|p| p.name == nocturne_render::pass_names::TRANSPARENT).and_then(|p| p.gpu_ms);
        println!(
            "  geometry {name}{suffix}: main view {:.3} M tris, all passes {:.2} M, {} draw calls, {} instances drawn / {} culled; particles {} decals {}; transparent {} ms gpu (last frame), {} ms mean of {} frames",
            st.triangles_main_view as f64 / 1e6,
            st.triangles as f64 / 1e6,
            st.draw_calls,
            st.instances_drawn,
            st.instances_culled,
            game.presenter.live_particle_count(),
            game.presenter.live_decal_count(),
            transp.map(|v| format!("{v:.3}")).unwrap_or_else(|| "n/a".into()),
            if transp_n > 0 { format!("{:.3}", transp_sum / transp_n as f32) } else { "n/a".into() },
            transp_n
        );
        let path = out.join(format!("{name}{suffix}.png"));
        write_png(&path, w, h, &px)?;
        println!("captured {name}{suffix} ({w}x{h}) -> {}", path.display());
    }
    Ok(())
}

pub fn run(cli: &Cli, view_names: &[String], out: &Path, warmup: u32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1280, 800));
    let settings = offscreen_settings(cli);
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    renderer.set_sync_timings(true); // measured GPU ms per pass in the capture log
    let mut game = crate::modes::make_game(&mut renderer, cli, None);
    game.set_manual_stepping();
    game.hide_viewmodel = cli.no_viewmodel;
    if let Some(t) = cli.time_of_day {
        game.request_time_of_day(t);
    }

    // ---- warm the simulation (idle), then the optional script. `--script NAME:T1,T2,T3` runs the script and
    // captures the views after each of those tick counts (an effect at several ages in ONE run, files get `_tT`).
    for _ in 0..warmup {
        step_tick(&mut game, PlayerInput::default(), vec![]);
    }
    if let Some(spec) = &cli.script {
        let (name, list) = match spec.split_once(':') {
            Some((n, t)) if t.contains(',') => (n, Some(t)),
            _ => (spec.as_str(), None),
        };
        if let Some(list) = list {
            let stops: Vec<u64> = list.split(',').map(|x| x.trim().parse::<u64>().map_err(|_| format!("bad tick list in --script '{spec}'"))).collect::<Result<_, _>>()?;
            let mut s = script::parse(&format!("{name}:{}", stops.iter().max().copied().unwrap_or(1)))?;
            eprintln!("[kestrel] script '{spec}': captures at ticks {stops:?}");
            for &stop in &stops {
                while s.tick() < stop && !s.finished() {
                    let (inp, cmds) = s.step(&game.snap, &game.level, None);
                    let evs = s.inject(&game.snap, &game.level);
                    game.presenter.on_events(&evs, &game.snap);
                    step_tick(&mut game, inp, cmds);
                    s.observe(&game.events);
                }
                capture_views(&mut game, &mut renderer, cli, view_names, out, w, h, &format!("_t{stop:03}"))?;
            }
        } else {
            let mut s = script::parse(spec)?;
            eprintln!("[kestrel] script '{spec}': up to {} ticks", s.ticks);
            while !s.finished() {
                let (inp, cmds) = s.step(&game.snap, &game.level, None);
                let evs = s.inject(&game.snap, &game.level);
                game.presenter.on_events(&evs, &game.snap);
                step_tick(&mut game, inp, cmds);
                s.observe(&game.events);
            }
            eprintln!("[kestrel] script ran {} ticks (sim tick {}), {} machines alive, {} props", s.tick(), game.snap.tick, game.snap.hud.enemies_alive, game.snap.hud.props_alive);
            capture_views(&mut game, &mut renderer, cli, view_names, out, w, h, "")?;
        }
    } else {
        capture_views(&mut game, &mut renderer, cli, view_names, out, w, h, "")?;
    }
    let st = &game.stats;
    if st.muzzle_samples > 0 {
        println!(
            "muzzle alignment: sim muzzle vs viewmodel muzzle: mean {:.3} m (max {:.3} m) in the world, mean {:.1} px (max {:.1} px at 1920 wide) on screen, over {} shots",
            st.muzzle_offset_sum / st.muzzle_samples as f64,
            st.muzzle_offset_max,
            st.muzzle_px_sum / st.muzzle_samples as f64,
            st.muzzle_px_max,
            st.muzzle_samples
        );
    }
    let errs = gpu.errors();
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during capture"));
    }
    Ok(())
}

/// `--list-views`: the level's views come from the generated points of interest (no GPU needed, so no scene build).
pub fn list_views(cli: &Cli) -> Result<(), String> {
    for n in ["spawn", "weapon1", "weapon2", "weapon3", "weapon4", "weapon5", "weapon1_ads", "weapon2_ads", "inspect1", "inspect2", "inspect3", "inspect4", "inspect5"] {
        println!("{n}");
    }
    let level = crate::modes::generate_level(256, cli.seed);
    for (name, _) in &level.points_of_interest {
        if name != "spawn" {
            println!("{name}");
        }
    }
    println!("aerial");
    println!("closeup");
    Ok(())
}
