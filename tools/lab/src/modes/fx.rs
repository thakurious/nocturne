//! `--fx SCENARIO`: the effects + HUD "verify by looking" demo (docs/WAVE3.md). Scripts real `GameEvent`s and a
//! synthetic `Snapshot` into a real `kestrel_present::Presenter`, renders through the real transparents pipeline
//! (`nocturne_render`), and writes PNGs. Deterministic: fixed seeds, fixed sim dt, no wall clock.

use crate::cli::Cli;
use crate::fxscene::FxScene;
use crate::modes::capture::write_png;
use glam::Vec3;
use kestrel_present::{HudInput, Menu, Presenter};
use kestrel_proto::*;
use nocturne_core::SurfaceKind;
use nocturne_render::*;
use std::path::Path;

/// Required capture times (docs/WAVE3.md "Capture at 17.5 h, 12 h and 23 h"). `--time-of-day` overrides with a
/// single run (fast iteration); without it every lighting-sensitive scenario captures all three.
const REQUIRED_TIMES: [f32; 3] = [17.5, 12.0, 23.0];
const SIM_DT: f32 = 1.0 / 60.0;

fn settings(cli: &Cli) -> RenderSettings {
    let mut s = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    s.auto_exposure = false; // deterministic captures
    s.dynamic_resolution = false;
    cli.apply_overrides(&mut s);
    s
}

fn base_snapshot(time: f32, time_of_day: f32) -> Snapshot {
    let mut s = Snapshot::default();
    s.time = time;
    s.time_of_day = time_of_day;
    s.time_scale = 1.0;
    s.player.health = 72.0;
    s.player.max_health = 100.0;
    s.player.shield = 30.0;
    s.player.max_shield = 50.0;
    s.player.weapon.kind = WeaponKind::PulseRifle;
    s.player.weapon.ammo = 18;
    s.player.weapon.mag_size = 30;
    s.player.weapon.reserve = 120;
    s.player.weapon.spread = 0.02;
    s.hud.kills = 3;
    s.hud.enemies_alive = 2;
    s.hud.props_alive = 9;
    s
}

pub fn run(cli: &Cli, scenario: &str, out: &Path, warmup: u32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1280, 800));
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings(cli));
    let mut scene = FxScene::new(&mut renderer);
    let times: Vec<f32> = cli.time_of_day.map(|t| vec![t]).unwrap_or_else(|| REQUIRED_TIMES.to_vec());

    match scenario {
        "fontatlas" => {
            let p = new_presenter(&mut renderer, 1);
            let (fw, fh, bytes) = p.font_atlas();
            let mut rgba = Vec::with_capacity(bytes.len() * 4);
            for &b in bytes {
                rgba.extend_from_slice(&[b, b, b, 255]);
            }
            write_png(&out.join("fontatlas.png"), fw, fh, &rgba)?;
            return Ok(());
        }
        "firefight" => run_firefight(&mut renderer, &mut scene, out, w, h, &times, warmup)?,
        "explosion" => run_explosion(&mut renderer, &mut scene, out, w, h, warmup)?,
        "sparks" => run_sparks(&mut renderer, &mut scene, out, w, h, warmup)?,
        "sand" => run_sand(&mut renderer, &mut scene, out, w, h, warmup)?,
        "hud" => run_hud(&mut renderer, &mut scene, out, w, h, &times, warmup)?,
        "menu-spawn" => run_menu(&mut renderer, &mut scene, out, w, h, Menu::Spawn, warmup)?,
        "menu-sandbox" => run_menu(&mut renderer, &mut scene, out, w, h, Menu::Sandbox, warmup)?,
        "help" => run_overlay(&mut renderer, &mut scene, out, w, h, true, false, false, warmup)?,
        "pause" => run_overlay(&mut renderer, &mut scene, out, w, h, false, false, true, warmup)?,
        "perf" => run_overlay(&mut renderer, &mut scene, out, w, h, false, true, false, warmup)?,
        "stress" => run_stress(&mut renderer, &mut scene, out, w, h, warmup)?,
        _ => return Err(format!("unknown --fx scenario '{scenario}' (firefight|explosion|sparks|sand|hud|menu-spawn|menu-sandbox|help|pause|perf)")),
    }
    let errs = gpu.errors();
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during --fx {scenario}"));
    }
    Ok(())
}

fn new_presenter(renderer: &mut Renderer, seed: u64) -> Presenter {
    let p = Presenter::new(seed);
    let (fw, fh, bytes) = p.font_atlas();
    renderer.set_ui_font_atlas(fw, fh, bytes);
    p
}

/// Warm TAA history with `n` still frames, then render+capture the real still.
fn converge_and_capture(renderer: &mut Renderer, scene: &FxScene, cam: Camera, particles: &[ParticleSprite], decals: &[Decal], lights: &[Light], ui: &UiDrawList, t: f32, n: u32, path: &Path, w: u32, h: u32) -> Result<(), String> {
    renderer.reset_history();
    renderer.set_sync_timings(true); // measured GPU ms per pass (docs/WAVE3.md "report measured GPU ms")
    for _ in 0..n.max(1) {
        let f = scene.frame(cam, t, SIM_DT, particles, decals, lights, ui);
        let _ = renderer.render_to_rgba8(&f);
    }
    let f = scene.frame(cam, t, SIM_DT, particles, decals, lights, ui);
    let (px, st) = renderer.render_to_rgba8_with_stats(&f);
    let transp = st.passes.iter().find(|p| p.name == nocturne_render::pass_names::TRANSPARENT).and_then(|p| p.gpu_ms);
    let ui_ms = st.passes.iter().find(|p| p.name == nocturne_render::pass_names::UI).and_then(|p| p.gpu_ms);
    println!(
        "  {}: {} particles-equivalent draws, {} draw calls, {:.2} ms cpu, transparent {} ms gpu, ui {} ms gpu",
        path.display(),
        particles.len() + decals.len(),
        st.draw_calls,
        st.cpu_ms,
        transp.map(|v| format!("{v:.3}")).unwrap_or_else(|| "n/a".into()),
        ui_ms.map(|v| format!("{v:.3}")).unwrap_or_else(|| "n/a".into())
    );
    write_png(path, w, h, &px)
}

// ------------------------------------------------------------------------------------------------ firefight

fn run_firefight(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, times: &[f32], warmup: u32) -> Result<(), String> {
    let cam = FxScene::view("firefight");
    for &tod in times {
        scene.time_of_day = tod;
        let mut presenter = new_presenter(renderer, 100);
        let targets = [
            (crate::fxscene::METAL_FACE, crate::fxscene::METAL_NORMAL, SurfaceKind::Metal, ImpactKind::Bullet, TracerKind::Pulse),
            (crate::fxscene::WOOD_FACE, crate::fxscene::WOOD_NORMAL, SurfaceKind::Wood, ImpactKind::Pellet, TracerKind::Pellet),
            (Vec3::new(0.6, 0.0, 0.4), Vec3::Y, SurfaceKind::Concrete, ImpactKind::Bullet, TracerKind::Pulse),
        ];
        let muzzle = Vec3::new(1.7, 1.1, 1.1);
        let mut t = 0.0f32;
        for tick in 0..90u32 {
            t += SIM_DT;
            let mut events = Vec::new();
            if tick % 6 == 0 {
                let (pos, normal, surface, kind, tk) = targets[(tick as usize / 6) % targets.len()];
                let dir = (pos - muzzle).normalize();
                events.push(GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, muzzle, dir });
                events.push(GameEvent::Tracer { kind: tk, from: muzzle, to: pos, hit: true });
                events.push(GameEvent::Impact { kind, pos, normal, surface, target: EntityId::NONE, strength: 1.0 });
            }
            let snap = base_snapshot(t, tod);
            presenter.on_events(&events, &snap);
            presenter.update(SIM_DT, &cam, &snap);
        }
        let mut lights = Vec::new();
        presenter.lights(&mut lights);
        let ui = UiDrawList::default();
        let path = out.join(format!("firefight_{tod:>04.1}.png"));
        converge_and_capture(renderer, scene, cam, presenter.particles(), presenter.decals(), &lights, &ui, t, warmup.max(8), &path, w, h)?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------ explosion sequence

fn run_explosion(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, warmup: u32) -> Result<(), String> {
    scene.time_of_day = 17.5;
    let cam = FxScene::view("explosion");
    let mut presenter = new_presenter(renderer, 200);
    let pos = Vec3::new(-1.0, 0.0, -1.0); // open ground, in clear view of the "explosion" camera
    presenter.on_events(&[GameEvent::Explosion { pos, radius: 5.0, strength: 1.0, surface: SurfaceKind::Concrete }], &base_snapshot(0.0, 17.5));
    // Capture a sequence of ages to judge motion (flash -> fireball -> ground ring -> lingering smoke).
    let ages = [0.03, 0.12, 0.3, 0.6, 1.2, 2.5];
    let mut t = 0.0f32;
    let mut last = 0.0f32;
    for &age in &ages {
        let dt_total = age - last;
        let ticks = (dt_total / SIM_DT).round().max(1.0) as u32;
        for _ in 0..ticks {
            t += SIM_DT;
            let snap = base_snapshot(t, 17.5);
            presenter.update(SIM_DT, &cam, &snap);
        }
        last = age;
        let mut lights = Vec::new();
        presenter.lights(&mut lights);
        let ui = UiDrawList::default();
        let path = out.join(format!("explosion_t{age:>05.2}.png"));
        converge_and_capture(renderer, scene, cam, presenter.particles(), presenter.decals(), &lights, &ui, t, warmup.max(4), &path, w, h)?;
    }
    Ok(())
}

/// Not a required scenario: a worst-case load check (many simultaneous explosions, pushing the particle pool
/// toward its cap) so the transparents GPU ms measured on the small demo scenarios above can be sanity-checked
/// against something closer to `fx::MAX_PARTICLES`.
fn run_stress(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, warmup: u32) -> Result<(), String> {
    scene.time_of_day = 17.5;
    let cam = FxScene::view("explosion");
    let mut presenter = new_presenter(renderer, 900);
    let snap = base_snapshot(0.0, 17.5);
    let mut rng = nocturne_core::Rng::new(1);
    let mut events = Vec::new();
    for _ in 0..40 {
        let pos = Vec3::new(rng.range(-6.0, 6.0), 0.0, rng.range(-8.0, 2.0));
        events.push(GameEvent::Explosion { pos, radius: 5.0, strength: 1.0, surface: SurfaceKind::Concrete });
    }
    presenter.on_events(&events, &snap);
    presenter.update(0.15, &cam, &snap); // let the fireball/debris spawn in, before anything decays
    let mut lights = Vec::new();
    presenter.lights(&mut lights);
    let ui = UiDrawList::default();
    println!("  stress: {} live particles, {} live decals (particle cap is 4000)", presenter.live_particle_count(), presenter.live_decal_count());
    let path = out.join("stress.png");
    converge_and_capture(renderer, scene, cam, presenter.particles(), presenter.decals(), &lights, &ui, 0.15, warmup.max(4), &path, w, h)
}

// ------------------------------------------------------------------------------------------------ sparks at night

fn run_sparks(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, warmup: u32) -> Result<(), String> {
    scene.time_of_day = 23.0;
    let cam = FxScene::view("sparks");
    let mut presenter = new_presenter(renderer, 300);
    let pos = crate::fxscene::METAL_FACE;
    let normal = crate::fxscene::METAL_NORMAL;
    let mut t = 0.0f32;
    for tick in 0..40u32 {
        t += SIM_DT;
        let mut events = Vec::new();
        if tick % 4 == 0 {
            events.push(GameEvent::Impact { kind: ImpactKind::Bullet, pos, normal, surface: SurfaceKind::Metal, target: EntityId::NONE, strength: 1.3 });
        }
        let snap = base_snapshot(t, 23.0);
        presenter.on_events(&events, &snap);
        presenter.update(SIM_DT, &cam, &snap);
    }
    let mut lights = Vec::new();
    presenter.lights(&mut lights);
    let ui = UiDrawList::default();
    let path = out.join("sparks_night.png");
    converge_and_capture(renderer, scene, cam, presenter.particles(), presenter.decals(), &lights, &ui, t, warmup.max(8), &path, w, h)
}

// ------------------------------------------------------------------------------------------------ sand impacts

fn run_sand(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, warmup: u32) -> Result<(), String> {
    scene.time_of_day = 12.0;
    let cam = FxScene::view("sand");
    let mut presenter = new_presenter(renderer, 400);
    let mut t = 0.0f32;
    for tick in 0..30u32 {
        t += SIM_DT;
        let mut events = Vec::new();
        if tick % 5 == 0 {
            let x = crate::fxscene::SAND_CENTER.x + (tick as f32 * 0.37).sin() * 1.5;
            events.push(GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::new(x, 0.0, crate::fxscene::SAND_CENTER.z - 0.5), normal: Vec3::Y, surface: SurfaceKind::Sand, target: EntityId::NONE, strength: 1.4 });
        }
        if tick == 15 {
            let p = crate::fxscene::SAND_CENTER + Vec3::new(0.0, 0.0, 1.0);
            events.push(GameEvent::Footstep { pos: p, surface: SurfaceKind::Sand, speed: 4.0, crouched: false });
            events.push(GameEvent::Land { pos: p + Vec3::new(0.5, 0.0, 0.0), surface: SurfaceKind::Sand, speed: 5.0 });
        }
        let snap = base_snapshot(t, 12.0);
        presenter.on_events(&events, &snap);
        presenter.update(SIM_DT, &cam, &snap);
    }
    let mut lights = Vec::new();
    presenter.lights(&mut lights);
    let ui = UiDrawList::default();
    let path = out.join("sand_impacts.png");
    converge_and_capture(renderer, scene, cam, presenter.particles(), presenter.decals(), &lights, &ui, t, warmup.max(8), &path, w, h)
}

// ------------------------------------------------------------------------------------------------ HUD

fn run_hud(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, times: &[f32], warmup: u32) -> Result<(), String> {
    let cam = FxScene::view("hud");
    for &tod in times {
        scene.time_of_day = tod;
        let mut presenter = new_presenter(renderer, 500);
        let snap = base_snapshot(1.0, tod);
        presenter.on_events(&[GameEvent::HitConfirm { killed: false, weak_spot: true }, GameEvent::WeaponSwitch { from: WeaponKind::Scattergun, to: WeaponKind::PulseRifle }], &snap);
        presenter.update(SIM_DT, &cam, &snap);
        let mut ui = UiDrawList::default();
        let input = HudInput { screen: (w, h), time: 0.1, perf: None, show_perf: false, show_help: false, menu: Menu::None, menu_cursor: 0, paused: false };
        presenter.hud(&snap, &input, &mut ui);
        let path = out.join(format!("hud_{tod:>04.1}.png"));
        converge_and_capture(renderer, scene, cam, presenter.particles(), presenter.decals(), &[], &ui, 1.0, warmup.max(4), &path, w, h)?;
    }
    Ok(())
}

fn run_menu(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, menu: Menu, warmup: u32) -> Result<(), String> {
    scene.time_of_day = 17.5;
    let cam = FxScene::view("hud");
    let mut presenter = new_presenter(renderer, 600);
    let snap = base_snapshot(1.0, 17.5);
    let mut ui = UiDrawList::default();
    let n = presenter.menu_rows(menu, &snap);
    let input = HudInput { screen: (w, h), time: 0.1, perf: None, show_perf: false, show_help: false, menu, menu_cursor: n / 2, paused: false };
    presenter.hud(&snap, &input, &mut ui);
    let name = if menu == Menu::Spawn { "menu_spawn" } else { "menu_sandbox" };
    let path = out.join(format!("{name}.png"));
    converge_and_capture(renderer, scene, cam, &[], &[], &[], &ui, 1.0, warmup.max(4), &path, w, h)
}

fn run_overlay(renderer: &mut Renderer, scene: &mut FxScene, out: &Path, w: u32, h: u32, help: bool, perf: bool, paused: bool, warmup: u32) -> Result<(), String> {
    scene.time_of_day = 17.5;
    let cam = FxScene::view("hud");
    let mut presenter = new_presenter(renderer, 700);
    let snap = base_snapshot(1.0, 17.5);
    let mut ui = UiDrawList::default();
    let stats = FrameStats::default();
    let input = HudInput { screen: (w, h), time: 0.1, perf: if perf { Some(&stats) } else { None }, show_perf: perf, show_help: help, menu: Menu::None, menu_cursor: 0, paused };
    presenter.hud(&snap, &input, &mut ui);
    let name = if help { "help" } else if perf { "perf" } else { "pause" };
    let path = out.join(format!("{name}.png"));
    converge_and_capture(renderer, scene, cam, &[], &[], &[], &ui, 1.0, warmup.max(4), &path, w, h)
}
