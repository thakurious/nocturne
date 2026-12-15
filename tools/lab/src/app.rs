//! Windowed app: winit 0.30 `ApplicationHandler` loop, surface management, resize, input routing.
//! Guides: `fixed-timestep-loop--bevyengine-bevy` + `bounded-frame-loop--xikhar-papertrails` via
//! `nocturne_core::time::FixedStep` (real delta in, ticks + interpolation alpha out; big stalls are clamped).
//! The windowed bench (`--bench --windowed`) reuses this loop with a scripted route and simulated time.

use crate::camera::FlyCamera;
use crate::cli::Cli;
use crate::input::Input;
use crate::modes::bench::{self, Recorder};
use crate::scene::Scene;
use crate::terrainscene::TerrainScene;
use nocturne_core::time::FixedStep;
use nocturne_render::*;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

pub fn run(cli: &Cli, bench_seconds: Option<f32>) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("cannot create event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App { cli: cli.clone(), bench_seconds, state: None, error: None };
    event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"))?;
    match app.error.take() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct App {
    cli: Cli,
    bench_seconds: Option<f32>,
    state: Option<State>,
    error: Option<String>,
}

/// Scene wrapper so the windowed loop can drive either the generated level/test scene or the live
/// GPU-streamed terrain scene (`--scene terrain`).
enum LabScene {
    General(Scene),
    Terrain(TerrainScene),
}

impl LabScene {
    fn new(renderer: &mut Renderer, cli: &Cli) -> Self {
        if crate::terrainscene::is_terrain_scene(cli) {
            LabScene::Terrain(TerrainScene::new(renderer, cli.time_of_day.unwrap_or(10.0)))
        } else {
            LabScene::General(Scene::new(renderer, cli))
        }
    }
    fn set_time_of_day(&mut self, t: f32) {
        match self {
            LabScene::General(s) => s.set_time_of_day(t),
            LabScene::Terrain(s) => s.set_time_of_day(t),
        }
    }
    fn time_of_day(&self) -> f32 {
        match self {
            LabScene::General(s) => s.time_of_day(),
            LabScene::Terrain(s) => s.time_of_day(),
        }
    }
    fn tick(&mut self) {
        match self {
            LabScene::General(s) => s.tick(),
            LabScene::Terrain(s) => s.tick(),
        }
    }
    fn frame<'a>(&'a mut self, renderer: &mut Renderer, camera: Camera, alpha: f32, time: f32, dt: f32) -> RenderFrame<'a> {
        match self {
            LabScene::General(s) => {
                let _ = renderer;
                s.frame(camera, alpha, time, dt)
            }
            LabScene::Terrain(s) => s.frame(renderer, camera, alpha, time, dt),
        }
    }
    fn start_camera(&self) -> Camera {
        match self {
            LabScene::General(s) => s.start_camera(),
            LabScene::Terrain(s) => s.start_camera(),
        }
    }
    fn route_camera_at(&self, sim_t: f32, secs: f32) -> Camera {
        match self {
            LabScene::General(s) => s.route_camera(sim_t / secs),
            LabScene::Terrain(s) => s.bench_camera(sim_t),
        }
    }
}

struct State {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: Renderer,
    scene: LabScene,
    input: Input,
    cam: FlyCamera,
    step: FixedStep,
    last: Instant,
    frames: u32,
    preset: QualityPreset,
    title_t: Instant,
    title_frames: u32,
    exit_after: Option<u32>,
    bench: Option<(Recorder, f32)>,
    bench_frame: usize,
    exit: bool,
}

fn pick_format(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat {
    caps.formats.iter().copied().find(|f| f.remove_srgb_suffix() != *f).unwrap_or(caps.formats[0])
}

fn pick_present_mode(caps: &wgpu::SurfaceCapabilities, vsync: bool) -> wgpu::PresentMode {
    use wgpu::PresentMode::*;
    let has = |m| caps.present_modes.contains(&m);
    if vsync {
        Fifo
    } else if has(Immediate) {
        Immediate
    } else if has(Mailbox) {
        Mailbox
    } else {
        Fifo
    }
}

impl State {
    fn new(event_loop: &ActiveEventLoop, cli: &Cli, bench_seconds: Option<f32>) -> Result<Self, String> {
        let (w, h) = cli.size.unwrap_or((1280, 800));
        let window = event_loop
            .create_window(Window::default_attributes().with_title("Kestrel Range").with_inner_size(PhysicalSize::new(w, h)).with_resizable(true))
            .map_err(|e| format!("cannot create window: {e}"))?;
        let window = Arc::new(window);
        let instance = create_instance();
        let surface = instance.create_surface(window.clone()).map_err(|e| format!("cannot create surface: {e}"))?;
        let gpu = create_device_with(instance, Some(&surface))?;
        let caps = surface.get_capabilities(&gpu.adapter);
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or("surface not supported by the adapter")?;
        config.format = pick_format(&caps);
        config.present_mode = pick_present_mode(&caps, !cli.no_vsync);
        config.desired_maximum_frame_latency = 2;
        surface.configure(&gpu.device, &config);
        eprintln!("[kestrel] surface {:?} {:?} {}x{}", config.format, config.present_mode, config.width, config.height);

        let preset = cli.preset.unwrap_or(QualityPreset::High);
        let mut settings = if crate::terrainscene::is_terrain_scene(cli) {
            crate::terrainscene::terrain_render_settings(preset)
        } else {
            RenderSettings::preset(preset)
        };
        settings.vsync = !cli.no_vsync;
        if let Some(d) = cli.debug_view {
            settings.debug_view = d;
        }
        cli.apply_overrides(&mut settings);
        let mut renderer = Renderer::new(&gpu, config.format, config.width, config.height, settings);
        let scene = LabScene::new(&mut renderer, cli);
        let start = scene.start_camera();
        let cam = FlyCamera::from_camera(&start);
        let bench = bench_seconds.map(|s| (Recorder::default(), s));
        if bench.is_some() {
            renderer.set_sync_timings(true);
        }
        let step = if bench.is_some() { FixedStep::manual(1) } else { FixedStep::new() };
        // Never grab the mouse in automated runs (--exit-after) or benchmarks.
        let grab = cli.exit_after.is_none() && bench.is_none();
        let mut input = Input::default();
        if grab {
            input.mouse_grabbed = set_grab(&window, true);
        }
        Ok(Self {
            window,
            surface,
            config,
            gpu,
            renderer,
            scene,
            input,
            cam,
            step,
            last: Instant::now(),
            frames: 0,
            preset,
            title_t: Instant::now(),
            title_frames: 0,
            exit_after: cli.exit_after,
            bench,
            bench_frame: 0,
            exit: false,
        })
    }

    fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.gpu.device, &self.config);
        self.renderer.resize(w, h);
    }

    fn handle_hotkeys(&mut self) {
        let i = &self.input;
        if i.just_pressed(KeyCode::F4) {
            self.preset = self.preset.next();
            let mut s = match &self.scene {
                LabScene::Terrain(_) => crate::terrainscene::terrain_render_settings(self.preset),
                LabScene::General(_) => RenderSettings::preset(self.preset),
            };
            let cur = self.renderer.settings();
            s.vsync = cur.vsync;
            s.debug_view = cur.debug_view;
            self.renderer.set_settings(s);
            eprintln!("[kestrel] quality preset: {}", self.preset.name());
        }
        let digits = [KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8];
        for (k, key) in digits.iter().enumerate() {
            if i.just_pressed(*key) {
                let mut s = *self.renderer.settings();
                s.debug_view = DebugView::ALL[k];
                self.renderer.set_settings(s);
                eprintln!("[kestrel] debug view: {}", s.debug_view.name());
            }
        }
        if i.just_pressed(KeyCode::KeyT) {
            let t = (self.scene.time_of_day() + 1.0) % 24.0;
            self.scene.set_time_of_day(t);
        }
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let real_dt = (now - self.last).as_secs_f64();
        self.last = now;
        // Esc: release the mouse; Esc again quits.
        if self.input.just_pressed(KeyCode::Escape) {
            if self.input.mouse_grabbed {
                set_grab(&self.window, false);
                self.input.mouse_grabbed = false;
            } else {
                self.exit = true;
            }
        }
        self.handle_hotkeys();

        let r = self.step.advance(real_dt);
        for _ in 0..r.ticks {
            self.scene.tick();
        }
        let (camera, alpha, dt) = if let Some((_, secs)) = &self.bench {
            let t = self.step.sim_time() as f32;
            (self.scene.route_camera_at(t, *secs), 1.0, self.step.dt())
        } else {
            let dt = real_dt.min(0.1) as f32;
            self.cam.update(&self.input, dt);
            (self.cam.camera(), r.alpha, dt)
        };
        self.input.end_frame();
        let time = self.step.sim_time() as f32 + r.alpha * self.step.dt();

        let tex = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                return;
            }
            _ => return, // timeout / occluded: skip this frame
        };
        let view = tex.texture.create_view(&Default::default());
        let t0 = Instant::now();
        let frame = self.scene.frame(&mut self.renderer, camera, alpha, time, dt);
        let stats = self.renderer.render(&frame, &view);
        self.window.pre_present_notify();
        self.gpu.queue.present(tex);
        if let Some((rec, secs)) = &mut self.bench {
            self.renderer.wait_idle();
            rec.push(t0.elapsed().as_secs_f32() * 1000.0, &stats);
            self.bench_frame += 1;
            if self.bench_frame >= (*secs * 60.0) as usize + bench::WARMUP_FRAMES {
                println!("{}", rec.json(&self.gpu.info.name, self.renderer.settings(), (self.config.width, self.config.height), stats.render_size, *secs, true));
                self.exit = true;
            }
        }
        self.frames += 1;
        self.title_frames += 1;
        if self.title_t.elapsed().as_secs_f32() >= 0.5 {
            let fps = self.title_frames as f32 / self.title_t.elapsed().as_secs_f32();
            self.window.set_title(&format!(
                "Kestrel Range | {} | {} | {:.0} fps ({:.2} ms cpu, {:.2} ms gpu) | {} draws {}k tris",
                self.preset.name(),
                self.renderer.settings().debug_view.name(),
                fps,
                stats.cpu_ms,
                stats.gpu_ms,
                stats.draw_calls,
                stats.triangles / 1000
            ));
            self.title_t = Instant::now();
            self.title_frames = 0;
        }
        if let Some(n) = self.exit_after {
            if self.frames >= n {
                eprintln!("[kestrel] --exit-after {n} frames reached; wgpu errors: {}", self.gpu.errors());
                self.exit = true;
            }
        }
    }
}

fn set_grab(window: &Window, grab: bool) -> bool {
    if grab {
        let ok = window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined)).is_ok();
        window.set_cursor_visible(!ok);
        ok
    } else {
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
        false
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match State::new(event_loop, &self.cli, self.bench_seconds) {
            Ok(s) => self.state = Some(s),
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(st) = self.state.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => st.resize(size.width, size.height),
            WindowEvent::Focused(false) => {
                st.input.release_all();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    st.input.key_event(code, event.state == ElementState::Pressed, event.repeat);
                }
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                if !st.input.mouse_grabbed && st.exit_after.is_none() && st.bench.is_none() {
                    st.input.mouse_grabbed = set_grab(&st.window, true);
                }
            }
            WindowEvent::RedrawRequested => {
                st.frame();
                if st.exit {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let (Some(st), DeviceEvent::MouseMotion { delta }) = (self.state.as_mut(), event) {
            st.input.mouse_motion(delta.0, delta.1);
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(st) = &self.state {
            st.window.request_redraw();
        }
    }
}

