//! `--capture`: headless, deterministic PNG capture of named views.
//! Guides: `deterministic-scene-capture--remorses-castle-valley` (manual clock: every tick comes from one owner, warm
//! temporal history for a fixed number of ticks, then a still; no wall clock anywhere) and
//! `named-camera-views--starknightt-ink-flight` (explicit lens per view, history reset on a cut).

use crate::cli::Cli;
use crate::scene::Scene;
use nocturne_core::time::FixedStep;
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

pub fn run(cli: &Cli, view_names: &[String], out: &Path, warmup: u32) -> Result<(), String> {
    if crate::waterscene::is_water_scene(cli) { return crate::waterscene::run_capture(cli, view_names, out, warmup); } // W4-W1
    if crate::terrainscene::is_terrain_scene(cli) { return crate::terrainscene::run_capture(cli, view_names, out, warmup); } // W5-3c
    let (w, h) = cli.size.unwrap_or((1280, 800));
    let mut settings = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    settings.auto_exposure = false; // deterministic captures: exposure comes from the lighting model only
    cli.apply_overrides(&mut settings);
    settings.dynamic_resolution = false; // captures are deterministic: no timing-driven scale
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let mut scene = Scene::new(&mut renderer, cli);
    let mut step = FixedStep::manual(1);
    // `NOCTURNE_ROUTE_SEQ="u0,du,n"`: after the named views, render n consecutive frames along the bench route from route
    // parameter u0 in steps of du (history kept, like play), writing route_NNN.png and printing the LOD switches per frame.
    // Used to look for LOD popping: compare two runs frame by frame.
    if let Ok(spec) = std::env::var("NOCTURNE_ROUTE_SEQ") {
        let n: Vec<f32> = spec.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if n.len() == 3 {
            for _ in 0..cli.converge.max(1) + 30 {
                step.advance(0.0);
                scene.tick();
            }
            renderer.reset_history();
            scene.reset_history();
            for k in 0..n[2] as usize {
                step.advance(0.0);
                scene.tick();
                let cam = scene.route_camera(n[0] + k as f32 * n[1]);
                let f = scene.frame(cam, 1.0, step.sim_time() as f32, step.dt());
                let (px, st) = renderer.render_to_rgba8_with_stats(&f);
                write_png(&out.join(format!("route_{k:03}.png")), w, h, &px)?;
                println!("route {k:03}: u {:.4} main {:.3} M tris, {} lod switches", n[0] + k as f32 * n[1], st.triangles_main_view as f64 / 1e6, st.lod_switches);
            }
            return Ok(());
        }
    }
    for name in view_names {
        let cam = scene.view(name).ok_or_else(|| format!("unknown view '{name}' (see --list-views)"))?;
        // Warm the simulation, then cut: temporal history is reset so nothing carries over from the previous view.
        for _ in 0..warmup {
            step.advance(0.0);
            scene.tick();
        }
        renderer.reset_history();
        scene.reset_history();
        let t = step.sim_time() as f32;
        let dt = step.dt();
        // Bounce light is computed on a worker thread for this camera position: render (cheaply) until it has
        // settled, so a capture never shows a half-finished state. Gives up after 60 s.
        let t_gi = std::time::Instant::now();
        while renderer.gi_pending() && t_gi.elapsed().as_secs_f32() < 60.0 {
            let f = scene.frame(cam, 1.0, t, dt);
            let _ = renderer.render_to_rgba8(&f);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // Prime: frames with the camera held still so history matrices exist and temporal passes (TAA) converge
        // (`--converge N`, default 8; 1 = the old single priming frame), then the real still (same tick, same camera).
        for _ in 0..cli.converge.max(1) {
            let f = scene.frame(cam, 1.0, t, dt);
            let _ = renderer.render_to_rgba8(&f);
        }
        let (px, st) = {
            let f = scene.frame(cam, 1.0, t, dt);
            renderer.render_to_rgba8_with_stats(&f)
        };
        println!(
            "  geometry {}: main view {:.3} M tris, all passes {:.2} M, {} draw calls, {} instances drawn / {} culled",
            name,
            st.triangles_main_view as f64 / 1e6,
            st.triangles as f64 / 1e6,
            st.draw_calls,
            st.instances_drawn,
            st.instances_culled
        );
        let path = out.join(format!("{name}.png"));
        write_png(&path, w, h, &px)?;
        println!("captured {} ({}x{}) -> {}", name, w, h, path.display());
        // Motion sequence for temporal checks: consecutive frames, camera yawing `seq_yaw` degrees per frame.
        for k in 1..=cli.seq_frames {
            let mut c = cam;
            c.rot = glam::Quat::from_rotation_y((-cli.seq_yaw * k as f32).to_radians()) * cam.rot;
            let f = scene.frame(c, 1.0, t, dt);
            let px = renderer.render_to_rgba8(&f);
            write_png(&out.join(format!("{name}_seq{k}.png")), w, h, &px)?;
        }
    }
    let errs = gpu.errors();
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during capture"));
    }
    Ok(())
}

/// `--list-views`: needs the scene (level views come from the generated points of interest).
pub fn list_views(cli: &Cli) -> Result<(), String> {
    if crate::waterscene::is_water_scene(cli) { return crate::waterscene::list_views(); } // W4-W1
    if crate::terrainscene::is_terrain_scene(cli) { return crate::terrainscene::list_views(); } // W5-3c
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, 64, 64, RenderSettings::preset(QualityPreset::Low));
    let mut c = cli.clone();
    c.texture_size = 256;
    let scene = Scene::new(&mut renderer, &c);
    for n in scene.view_names() {
        println!("{n}");
    }
    Ok(())
}
