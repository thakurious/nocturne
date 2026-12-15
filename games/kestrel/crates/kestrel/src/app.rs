//! Windowed play: winit 0.30 `ApplicationHandler` loop, surface management, mouse grab, focus handling, hotkeys.
//!
//! Controls (docs/ARCHITECTURE.md 5.6): WASD move, mouse look, Space jump, Shift sprint, Ctrl/C crouch-slide, LMB fire,
//! RMB aim/alt-fire, R reload, 1-5 or wheel weapons, E use/grab, F flashlight, Q spawn menu, T sandbox panel, F1 help,
//! F2 free camera, F3 perf overlay, F4 cycle quality preset, F5/F9 quick save/load, F6 debug view, F7 vsync, F11 fullscreen, Esc pause,
//! -/= mouse sensitivity, [ ] field of view.
//! In a menu: Up/Down/W/S/wheel move, Enter activates, Left/Right/A/D adjust, Esc/Q/T close.
//!
//! Guides: `bounded-frame-loop--xikhar-papertrails` (clamped delta so a stall or a lost focus cannot teleport the sim;
//! "decide whether to reset held inputs on visibility change": we do), `fixed-timestep-loop--bevyengine-bevy`
//! (`nocturne_core::time::FixedStep`), `free-camera-override--amirmushichge-worm-rider` (F2).

use crate::cli::Cli;
use crate::freecam::FlyInput;
use crate::game::Game;
use kestrel_present::Menu;
use kestrel_sound::SoundDirector;
use nocturne_audio::AudioEngine;
use nocturne_render::*;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

pub fn run(cli: &Cli) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("cannot create event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App { cli: cli.clone(), state: None, error: None };
    event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"))?;
    match app.error.take() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct App {
    cli: Cli,
    state: Option<State>,
    error: Option<String>,
}

struct State {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: Renderer,
    game: Game,
    last: Instant,
    frames: u32,
    preset: QualityPreset,
    title_t: Instant,
    title_frames: u32,
    exit_after: Option<u32>,
    grabbed: bool,
    shift_ctrl: bool,
    drs: bool,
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

impl State {
    fn new(event_loop: &ActiveEventLoop, cli: &Cli) -> Result<Self, String> {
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
        let mut config = surface.get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1)).ok_or("surface not supported by the adapter")?;
        config.format = pick_format(&caps);
        config.present_mode = pick_present_mode(&caps, !cli.no_vsync);
        config.desired_maximum_frame_latency = 2;
        surface.configure(&gpu.device, &config);
        eprintln!("[kestrel] surface {:?} {:?} {}x{}", config.format, config.present_mode, config.width, config.height);

        let preset = cli.preset.unwrap_or(QualityPreset::High);
        let mut settings = RenderSettings::preset(preset);
        settings.vsync = !cli.no_vsync;
        crate::cli::shell_defaults(&mut settings);
        let drs = cli.drs.unwrap_or(true);
        settings.dynamic_resolution = drs; // on by default in play: holds the frame time (nocturne_render/drs.rs)
        if let Some(d) = cli.debug_view {
            settings.debug_view = d;
        }
        crate::cli::apply_list(&cli.overrides, &mut settings);
        let mut renderer = Renderer::new(&gpu, config.format, config.width, config.height, settings);

        // Audio: the live device in play (unless --mute). The director synthesises its whole bank here, once.
        let sound = if cli.mute {
            None
        } else {
            let t = Instant::now();
            let mut d = SoundDirector::new(AudioEngine::start(), cli.seed.unwrap_or(crate::modes::DEFAULT_SEED));
            d.engine().music().set_enabled(true);
            eprintln!("[kestrel] sound bank ready in {:.2} s", t.elapsed().as_secs_f32());
            Some(d)
        };
        let mut game = crate::modes::make_game(&mut renderer, cli, sound);
        if let Some(t) = cli.time_of_day {
            game.request_time_of_day(t);
        }
        // Never grab the mouse in automated runs (--exit-after).
        let grabbed = cli.exit_after.is_none() && set_grab(&window, true);
        game.live_look = grabbed;
        Ok(Self {
            window,
            surface,
            config,
            gpu,
            renderer,
            game,
            last: Instant::now(),
            frames: 0,
            preset,
            title_t: Instant::now(),
            title_frames: 0,
            exit_after: cli.exit_after,
            grabbed,
            shift_ctrl: false,
            drs,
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

    fn grab(&mut self, on: bool) {
        self.grabbed = set_grab(&self.window, on) && on;
        self.game.input.release_all();
    }

    fn pause(&mut self, on: bool) {
        self.game.set_paused(on);
        self.grab(!on && self.exit_after.is_none());
    }

    fn cycle_preset(&mut self) {
        self.preset = self.preset.next();
        let mut s = RenderSettings::preset(self.preset);
        let cur = *self.renderer.settings();
        s.vsync = cur.vsync;
        s.debug_view = cur.debug_view;
        s.dynamic_resolution = self.drs;
        self.renderer.set_settings(s);
        eprintln!("[kestrel] quality preset: {}", self.preset.name());
    }

    fn quick_save(&mut self) {
        let bytes = self.game.world.save();
        let path = save_path();
        match std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new("."))).and_then(|_| std::fs::write(&path, &bytes)) {
            Ok(()) => eprintln!("[kestrel] quick save: {} bytes -> {}", bytes.len(), path.display()),
            Err(e) => eprintln!("[kestrel] quick save failed: {e}"),
        }
    }

    fn quick_load(&mut self) {
        let path = save_path();
        match std::fs::read(&path) {
            Ok(bytes) => match self.game.world.load(&bytes) {
                Ok(()) => {
                    self.game.world.snapshot(&mut self.game.snap);
                    self.game.fx.reset();
                    self.renderer.reset_history();
                    eprintln!("[kestrel] quick load: {} bytes <- {}", bytes.len(), path.display());
                }
                Err(e) => eprintln!("[kestrel] quick load failed: {e}"),
            },
            Err(e) => eprintln!("[kestrel] no quick save at {}: {e}", path.display()),
        }
    }

    fn key(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        match code {
            KeyCode::ControlLeft | KeyCode::ControlRight => self.shift_ctrl = pressed,
            _ => {}
        }
        if pressed && !repeat {
            let in_menu = self.game.menu != Menu::None;
            match code {
                KeyCode::Escape => {
                    if in_menu {
                        self.game.menu = Menu::None;
                        self.game.input.release_all();
                    } else {
                        let p = !self.game.paused;
                        self.pause(p);
                    }
                    return;
                }
                KeyCode::F1 => self.game.show_help = !self.game.show_help,
                KeyCode::F2 => self.game.toggle_free_cam(),
                KeyCode::F3 => self.game.show_perf = !self.game.show_perf,
                KeyCode::F4 => self.cycle_preset(),
                KeyCode::F5 => self.quick_save(),
                KeyCode::F9 => self.quick_load(),
                KeyCode::F6 => {
                    let mut s = *self.renderer.settings();
                    let i = DebugView::ALL.iter().position(|d| *d == s.debug_view).unwrap_or(0);
                    s.debug_view = DebugView::ALL[(i + 1) % DebugView::ALL.len()];
                    self.renderer.set_settings(s);
                    eprintln!("[kestrel] debug view: {}", s.debug_view.name());
                }
                KeyCode::Minus | KeyCode::Equal => {
                    let k = if code == KeyCode::Minus { 0.9 } else { 1.1 };
                    let s = (self.game.input.settings.sensitivity * k).clamp(0.05, 10.0);
                    self.game.input.settings.sensitivity = s;
                    self.game.settings.input.sensitivity = s;
                    eprintln!("[kestrel] mouse sensitivity {s:.2}");
                }
                KeyCode::BracketLeft | KeyCode::BracketRight => {
                    let d = if code == KeyCode::BracketLeft { -5.0 } else { 5.0 };
                    let f = (self.game.settings.fx.base_fov_deg + d).clamp(50.0, 110.0);
                    self.game.settings.fx.base_fov_deg = f;
                    eprintln!("[kestrel] field of view {f:.0}");
                }
                KeyCode::F7 => {
                    // vsync on/off: re-pick the present mode and reconfigure the surface.
                    let mut s = *self.renderer.settings();
                    s.vsync = !s.vsync;
                    let caps = self.surface.get_capabilities(&self.gpu.adapter);
                    self.config.present_mode = pick_present_mode(&caps, s.vsync);
                    self.surface.configure(&self.gpu.device, &self.config);
                    self.renderer.set_settings(s);
                    eprintln!("[kestrel] vsync {} ({:?})", if s.vsync { "on" } else { "off" }, self.config.present_mode);
                }
                KeyCode::F11 => {
                    let fs = if self.window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) };
                    self.window.set_fullscreen(fs);
                }
                KeyCode::KeyQ if !self.game.paused => {
                    self.game.toggle_menu(Menu::Spawn);
                    return;
                }
                KeyCode::KeyT if !self.game.paused => {
                    self.game.toggle_menu(Menu::Sandbox);
                    return;
                }
                _ => {}
            }
            if in_menu {
                match code {
                    KeyCode::ArrowUp | KeyCode::KeyW => self.game.menu_move(-1),
                    KeyCode::ArrowDown | KeyCode::KeyS => self.game.menu_move(1),
                    KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => self.game.menu_activate(0),
                    KeyCode::ArrowLeft | KeyCode::KeyA => self.game.menu_activate(-1),
                    KeyCode::ArrowRight | KeyCode::KeyD => self.game.menu_activate(1),
                    _ => {}
                }
                return;
            }
        }
        if self.grabbed && !self.game.paused && self.game.menu == Menu::None {
            self.game.input.key(code, pressed);
        } else if !pressed {
            self.game.input.key(code, false); // key-ups always register so nothing sticks
        }
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let real_dt = (now - self.last).as_secs_f64();
        self.last = now;
        let dt = real_dt.min(0.1) as f32;

        self.game.live_look = self.grabbed && !self.game.paused && self.game.menu == Menu::None && self.game.free_cam.is_none();
        if self.game.free_cam.is_some() && self.grabbed {
            let i = &mut self.game.input;
            let look = i.take_look();
            let held = i.held_buttons();
            let m = i.peek_move();
            let axis = glam::Vec3::new(m.x, ((held & kestrel_proto::Buttons::JUMP) != 0) as i32 as f32 - ((held & kestrel_proto::Buttons::CROUCH) != 0) as i32 as f32, m.y);
            let fast = held & kestrel_proto::Buttons::SPRINT != 0;
            if let Some(f) = self.game.free_cam.as_mut() {
                f.update(FlyInput { axis, fast, look }, dt);
            }
        }
        let alpha = self.game.advance(real_dt);
        if let Some(s) = self.game.sound.as_mut() {
            if !self.game.paused {
                s.update(&self.game.snap, dt);
            }
        }

        let tex = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                return;
            }
            _ => return, // timeout / occluded: skip this frame
        };
        let view = tex.texture.create_view(&Default::default());
        let screen = (self.config.width, self.config.height);
        let anim_dt = if self.game.paused { 0.0 } else { dt };
        let stats = {
            let frame = self.game.frame(&self.renderer, alpha, dt, anim_dt, None, screen);
            self.renderer.render(&frame, &view)
        };
        self.window.pre_present_notify();
        self.gpu.queue.present(tex);
        self.game.last_perf = Some(stats.clone());
        self.frames += 1;
        self.title_frames += 1;
        if self.title_t.elapsed().as_secs_f32() >= 0.5 {
            let fps = self.title_frames as f32 / self.title_t.elapsed().as_secs_f32();
            let rs = stats.render_size;
            self.window.set_title(&format!(
                "Kestrel Range | {} | {:.0} fps | gpu {:.1} ms cpu {:.1} ms sim {:.2} ms | {}x{} | {} draws {}k tris",
                self.preset.name(),
                fps,
                stats.gpu_ms,
                stats.cpu_ms,
                self.game.mean_sim_ms(),
                rs.0,
                rs.1,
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

fn save_path() -> std::path::PathBuf {
    let base = std::env::var_os("KESTREL_SAVE_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("saves"));
    base.join("quick.sav")
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match State::new(event_loop, &self.cli) {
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
                // Lose focus: pause, release the mouse, forget held keys (no stuck movement when coming back).
                if st.exit_after.is_none() {
                    st.pause(true);
                }
                st.game.input.release_all();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    st.key(code, event.state == ElementState::Pressed, event.repeat);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                if down && button == MouseButton::Left && !st.grabbed && st.exit_after.is_none() && st.game.menu == Menu::None {
                    // Click to resume: grab the mouse again (and leave pause).
                    st.pause(false);
                } else if st.grabbed && !st.game.paused && st.game.menu == Menu::None {
                    st.game.input.mouse_button(button, down);
                } else if !down {
                    st.game.input.mouse_button(button, false);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                if st.game.menu != Menu::None {
                    if lines.abs() > 0.0 {
                        st.game.menu_move(if lines > 0.0 { -1 } else { 1 });
                    }
                } else if st.grabbed && !st.game.paused {
                    st.game.input.wheel(lines);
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
            if st.grabbed {
                st.game.input.mouse_motion(delta.0, delta.1);
            }
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(st) = &self.state {
            st.window.request_redraw();
        }
    }
}
