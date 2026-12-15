//! The game core: ties the simulation, presentation, sound, the viewmodel and the camera feel together, and builds the
//! `RenderFrame` each frame. It owns no window and no device (the renderer is passed in where needed), so the windowed
//! app, `--capture` and `--bench` all drive the same code.
//!
//! Loop (docs/ARCHITECTURE.md section 3, guides `fixed-timestep-loop--bevyengine-bevy` + `bounded-frame-loop--xikhar-papertrails`):
//!   frame:  `advance(real_dt)` -> N fixed ticks -> `frame(alpha, dt)` -> render
//!   tick:   input -> `World::tick` -> `World::snapshot` -> camera fx + viewmodel springs -> events to presentation + sound
//! Render interpolation: entity poses, eye position and view angles are lerped between the previous and the current
//! snapshot with the frame alpha (angles the short way round). Mouse look is made immediate by the "late look" correction
//! in `interp.rs`.

use crate::camera_fx::{CameraFx, FxSettings};
use crate::freecam::FreeCam;
use crate::input::{InputAccum, InputSettings};
use crate::interp::{self, lerp_pose, pose_matrix};
use crate::menu::{self, SandboxState};
use crate::probe::StaticProbe;
use crate::scene::{GpuScene, VmAsset};
use crate::viewmodel::{hip_pose, viewmodel_point_to_world_camera_space, HipPose, Viewmodel, VmSettings};
use glam::{Mat4, Vec3};
use kestrel_present::{HudInput, Menu, Presenter};
use kestrel_proto::{GameEvent, PlayerInput, SandboxCmd, Snapshot, TracerKind, WeaponKind};
use kestrel_sim::World;
use kestrel_sound::SoundDirector;
use nocturne_core::time::FixedStep;
use kestrel_content::LevelDesc;
use nocturne_render::*;
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct GameSettings {
    pub input: InputSettings,
    pub fx: FxSettings,
    pub vm: VmSettings,
}
impl Default for GameSettings {
    fn default() -> Self {
        Self { input: InputSettings::default(), fx: FxSettings::default(), vm: VmSettings::default() }
    }
}

/// Counters the modes report.
#[derive(Clone, Debug, Default)]
pub struct GameStats {
    pub ticks: u64,
    pub sim_ms_sum: f64,
    pub sim_ms_max: f32,
    /// Distance between the sim's muzzle and the viewmodel-derived muzzle, per shot.
    pub muzzle_offset_sum: f64,
    pub muzzle_offset_max: f32,
    pub muzzle_samples: u32,
    /// Same comparison on screen: distance between where the sim's muzzle would be drawn and where the viewmodel's barrel tip is, in pixels at 1920 wide.
    pub muzzle_px_sum: f64,
    pub muzzle_px_max: f32,
    /// Sim-reported tick time (the sim's own profiler), for comparison.
    pub sim_reported_ms_sum: f64,
}

pub struct Game {
    pub level: LevelDesc,
    pub water: Vec<WaterBody>, // W4-W11
    pub scene: GpuScene,
    pub world: World,
    pub snap: Snapshot,
    pub events: Vec<GameEvent>,
    pub presenter: Presenter,
    pub sound: Option<SoundDirector>,
    pub vm: Viewmodel,
    probe: StaticProbe,
    pub vm_hips: [HipPose; 5],
    pub fx: CameraFx,
    pub settings: GameSettings,
    pub input: InputAccum,
    pub cmds: Vec<SandboxCmd>,
    pub step: FixedStep,
    pub alpha: f32,
    pub paused: bool,
    pub free_cam: Option<FreeCam>,
    pub show_perf: bool,
    pub show_help: bool,
    pub menu: Menu,
    pub menu_cursor: usize,
    pub sandbox: SandboxState,
    pub stats: GameStats,
    /// Time of day requested on the command line; used if the sim does not report it back (stub sim).
    pub tod_override: Option<f32>,
    /// Late look is only valid while the player really holds the mouse.
    pub live_look: bool,
    pub hide_viewmodel: bool,
    /// Draw the weapon even with an overridden camera (the bench route).
    pub force_viewmodel: bool,
    /// Extra instances appended every frame (the weapon inspection captures).
    pub extra_instances: Vec<MeshInstance>,
    pub last_vm_fov: f32,
    pub aspect: f32,
    pub last_perf: Option<FrameStats>,
    ui: UiDrawList,
    all_lights: Vec<Light>,
    prev_cam: Option<Mat4>,
    prev_root: Option<Mat4>,
    last_alpha_for_vel: f32,
    tod_warned: bool,
    pub time: f32,
}

fn light_from_view(l: &kestrel_proto::LightView) -> Light {
    Light {
        pos: l.pos,
        radius: l.radius,
        color: l.color,
        intensity: l.intensity,
        kind: match l.spot {
            Some((dir, inner, outer)) => LightKind::Spot { dir: dir.normalize_or_zero(), inner, outer },
            None => LightKind::Point,
        },
        casts_shadow: l.casts_shadow,
    }
}

/// Everything bounce light needs from the level: static geometry, average surface colours and the steady lamps.
/// (The lab has the same function; both move into the engine when the level format does, see docs/ROADMAP.md 14.)
fn gi_source(level: &LevelDesc) -> nocturne_render::GiSource {
    use nocturne_render::nocturne_trace::probes::ProbeLamp;
    let albedo = level.materials.iter().map(|m| nocturne_render::mean_albedo(&m.albedo, m.base_color)).collect();
    let statics = level.statics.iter().map(|s| (s.mesh, s.transform.matrix(), s.material));
    let scatter = level.scatter.iter().flat_map(|b| b.transforms.iter().map(move |t| (b.mesh, t.matrix(), b.material)));
    let lamps = level
        .lights
        .iter()
        .map(|l| ProbeLamp {
            pos: l.pos,
            intensity: glam::Vec3::from(l.color) * (l.intensity * crate::scene::LIGHT_KCD_PER_UNIT),
            radius: l.radius,
            spot: l.spot.map(|(d, inner, outer)| (d.normalize_or_zero(), inner.cos(), outer.cos())),
        })
        .collect();
    nocturne_render::GiSource::build(level.meshes.iter().map(|m| (m.mesh.positions.as_slice(), m.mesh.indices.as_slice())), statics.chain(scatter), albedo, lamps)
}

impl Game {
    pub fn new(r: &mut Renderer, level: LevelDesc, seed: u64, settings: GameSettings, sound: Option<SoundDirector>, imported_rifle: Option<VmAsset>) -> Self {
        let mut scene = GpuScene::build(r, &level);
        if let Some(a) = imported_rifle {
            scene.viewmodels[WeaponKind::PulseRifle as usize] = a;
        }
        let vm_hips = [
            hip_pose(WeaponKind::PulseRifle, &scene.viewmodels[0]),
            hip_pose(WeaponKind::Scattergun, &scene.viewmodels[1]),
            hip_pose(WeaponKind::Launcher, &scene.viewmodels[2]),
            hip_pose(WeaponKind::GravGauntlet, &scene.viewmodels[3]),
            hip_pose(WeaponKind::Fabricator, &scene.viewmodels[4]),
        ];
        let mut world = World::new(&level, seed);
        let probe = StaticProbe::new(&level);
        let mut snap = Snapshot::default();
        world.snapshot(&mut snap);
        let input = InputAccum::new(settings.input);
        // The HUD's glyph atlas has to be handed to the renderer once, or every character draws as a solid block.
        let mut presenter = Presenter::new(seed);
        // Spawn-menu rows are named after the level's props ("WoodCrate" -> "Wood crate").
        presenter.set_prop_catalog(
            level
                .prop_defs
                .iter()
                .map(|d| {
                    let raw = format!("{:?}", d.kind);
                    let mut name = String::new();
                    for (i, c) in raw.chars().enumerate() {
                        if i > 0 && c.is_uppercase() {
                            name.push(' ');
                            name.extend(c.to_lowercase());
                        } else {
                            name.push(c);
                        }
                    }
                    name
                })
                .collect(),
        );
        {
            let (fw, fh, coverage) = presenter.font_atlas();
            r.set_ui_font_atlas(fw, fh, coverage);
        }
        // Bounce light: the renderer traces probes against the static level on a worker thread.
        r.set_gi_source(Some(gi_source(&level)));
        // W4-W11: turn the level's water volumes into water bodies for the renderer.
        let water: Vec<WaterBody> = level.water.iter().map(|w| { // W4-W11
            let mut b = WaterBody::pond(w.level, glam::Vec2::new(w.center.x, w.center.z), w.half_extent, w.depth); // W4-W11
            b.wave_scale = 0.06; // W4-W11
            b // W4-W11
        }).collect(); // W4-W11
        let mut g = Self {
            presenter,
            level,
            water, // W4-W11
            scene,
            world,
            snap,
            events: Vec::new(),
            sound,
            vm: Viewmodel::new(),
            probe,
            vm_hips,
            fx: CameraFx::new(),
            settings,
            input,
            cmds: Vec::new(),
            step: FixedStep::new(),
            alpha: 1.0,
            paused: false,
            free_cam: None,
            show_perf: false,
            show_help: false,
            menu: Menu::None,
            menu_cursor: 0,
            sandbox: SandboxState::default(),
            stats: GameStats::default(),
            tod_override: None,
            live_look: false,
            hide_viewmodel: false,
            force_viewmodel: false,
            extra_instances: Vec::new(),
            last_vm_fov: 60.0,
            aspect: 1.6,
            last_perf: None,
            ui: UiDrawList::default(),
            all_lights: Vec::new(),
            prev_cam: None,
            prev_root: None,
            last_alpha_for_vel: 1.0,
            tod_warned: false,
            time: 0.0,
        };
        // Prime the feel state from the initial snapshot so the first frame is not a pop.
        g.fx.tick(&g.snap.player, 0.0, &g.settings.fx);
        g.vm.tick(&g.snap, glam::Vec2::ZERO, 0.0, &g.settings.vm);
        g
    }

    /// Replace the first-person model of the rifle (the imported one) after the scene exists.
    pub fn install_rifle(&mut self, asset: VmAsset) {
        self.scene.viewmodels[WeaponKind::PulseRifle as usize] = asset;
        self.vm_hips[WeaponKind::PulseRifle as usize] = hip_pose(WeaponKind::PulseRifle, &self.scene.viewmodels[0]);
    }

    /// Manual (deterministic) stepping for captures and benches.
    pub fn set_manual_stepping(&mut self) {
        self.step = FixedStep::manual(1);
    }

    pub fn request_time_of_day(&mut self, h: f32) {
        self.tod_override = Some(h);
        self.cmds.push(SandboxCmd::SetTimeOfDay(h));
    }

    /// Time of day the renderer should use: the sim's, unless it ignored a request (stub sim).
    pub fn time_of_day(&mut self) -> f32 {
        if let Some(want) = self.tod_override {
            if self.snap.tick > 2 && (self.snap.time_of_day - want).abs() > 0.05 && self.sandbox.day_rate == 0.0 {
                if !self.tod_warned {
                    eprintln!("[kestrel] the simulation did not apply SetTimeOfDay({want}); using the requested value for rendering");
                    self.tod_warned = true;
                }
                return want;
            }
        }
        self.snap.time_of_day
    }

    // ---------------------------------------------------------------------------------------------------- ticks

    /// Real-time stepping: feed the frame delta, run the due ticks with live input. Returns the frame alpha.
    pub fn advance(&mut self, real_dt: f64) -> f32 {
        if self.paused {
            self.step.reset_accumulator();
            self.input.discard_pending();
            return self.alpha;
        }
        let r = self.step.advance(real_dt);
        for _ in 0..r.ticks {
            let input = if self.free_cam.is_some() || self.menu != Menu::None {
                self.input.discard_pending();
                self.input.last_tick_look = glam::Vec2::ZERO;
                PlayerInput::default()
            } else {
                self.input.take_tick()
            };
            self.tick(input);
        }
        self.alpha = r.alpha;
        r.alpha
    }

    /// One simulation tick with the given input (plus any queued sandbox commands).
    pub fn tick(&mut self, input: PlayerInput) {
        let t0 = Instant::now();
        let cmds = std::mem::take(&mut self.cmds);
        self.events.clear();
        self.world.tick(&input, &cmds, &mut self.events);
        self.world.snapshot(&mut self.snap);
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.stats.ticks += 1;
        self.stats.sim_ms_sum += ms as f64;
        self.stats.sim_ms_max = self.stats.sim_ms_max.max(ms);
        self.stats.sim_reported_ms_sum += self.snap.stats.tick_ms as f64;

        let dt = nocturne_core::SIM_DT * self.snap.time_scale.max(0.0);
        let eye = self.snap.player.eye;
        for ev in &self.events {
            self.fx.on_event(ev, eye);
            self.vm.on_event(ev);
            if matches!(ev, GameEvent::PlayerRespawned { .. } | GameEvent::PlayerDied) {
                if matches!(ev, GameEvent::PlayerRespawned { .. }) {
                    self.fx.reset();
                }
            }
        }
        self.fx.tick(&self.snap.player, dt, &self.settings.fx);
        {
            let pv = &self.snap.player;
            let reach = (self.scene.viewmodels[self.vm.shown as usize].length * 0.75).clamp(0.6, 1.0);
            self.vm.wall_target = if pv.alive { self.probe.penetration(pv.eye, pv.forward(), reach) } else { 0.0 };
        }
        self.vm.set_trigger_held(input.held.has(kestrel_proto::Buttons::FIRE)); // W4-W3
        self.vm.tick(&self.snap, input.look_delta, dt, &self.settings.vm);
        self.align_effects();
        self.presenter.on_events(&self.events, &self.snap);
        if let Some(s) = self.sound.as_mut() {
            s.on_events(&self.events, &self.snap);
        }
    }

    /// World camera of the latest tick (alpha 1, no late look): what the effects born this tick should line up with.
    fn tick_camera(&self) -> Camera {
        self.player_camera(1.0, false).0
    }

    /// The sim places muzzle effects at its own muzzle; the viewmodel is drawn with a narrower FOV, so the barrel tip is
    /// somewhere else on screen. Move the player's muzzle flash and tracer starts to where the viewmodel's muzzle appears
    /// on screen (same screen position, same depth) and record how far that is from the sim's point.
    fn align_effects(&mut self) {
        if self.hide_viewmodel || self.free_cam.is_some() || !self.snap.player.alive {
            return;
        }
        let fired = self.events.iter().find_map(|e| if let GameEvent::WeaponFired { weapon, muzzle, .. } = e { Some((*weapon, *muzzle)) } else { None });
        let Some((weapon, sim_muzzle)) = fired else { return };
        let cam = self.tick_camera();
        let kind = self.vm.shown;
        let asset = &self.scene.viewmodels[kind as usize];
        let hip = &self.vm_hips[kind as usize];
        let pose = self.vm.pose(1.0);
        let m_view = self.vm.muzzle_view_space(asset, hip, &pose);
        let vm_fov = self.last_vm_fov;
        let m_cam = viewmodel_point_to_world_camera_space(m_view, vm_fov, cam.fov_y.to_degrees());
        let world = Mat4::from_rotation_translation(cam.rot, cam.pos).transform_point3(m_cam);
        let off = world.distance(sim_muzzle);
        {
            // On screen: both points in NDC (the sim's through the world camera, the viewmodel's through its own projection).
            let tw = (cam.fov_y * 0.5).tan();
            let tv = (vm_fov.to_radians() * 0.5).tan();
            let pc = Mat4::from_rotation_translation(cam.rot, cam.pos).inverse().transform_point3(sim_muzzle);
            let a = self.aspect;
            let ndc_sim = glam::Vec2::new(pc.x / (-pc.z * tw * a), pc.y / (-pc.z * tw));
            let ndc_vm = glam::Vec2::new(m_view.x / (-m_view.z * tv * a), m_view.y / (-m_view.z * tv));
            let px = (ndc_sim - ndc_vm).length() * 960.0;
            self.stats.muzzle_px_sum += px as f64;
            self.stats.muzzle_px_max = self.stats.muzzle_px_max.max(px);
        }
        self.stats.muzzle_offset_sum += off as f64;
        self.stats.muzzle_offset_max = self.stats.muzzle_offset_max.max(off);
        self.stats.muzzle_samples += 1;
        if kind != weapon {
            return; // switching: leave the sim's point alone
        }
        for e in &mut self.events {
            match e {
                GameEvent::WeaponFired { muzzle, .. } => *muzzle = world,
                // Tracer starts move to the barrel tip, but never past the point they hit (standing against a wall).
                GameEvent::Tracer { kind: TracerKind::Pulse | TracerKind::Pellet, from, to, .. } => {
                    if (*to - world).dot(*to - cam.pos) > 0.25 {
                        *from = world;
                    }
                }
                _ => {}
            }
        }
    }

    // ---------------------------------------------------------------------------------------------------- camera

    /// The player's camera at frame alpha: interpolated eye and angles, late look, camera effects (shake, roll, FOV, dip).
    pub fn player_camera(&self, alpha: f32, with_late_look: bool) -> (Camera, f32) {
        let pv = &self.snap.player;
        let off = self.fx.offsets(alpha);
        let late = if with_late_look && self.live_look { interp::late_look(self.input.last_tick_look, self.input.pending_look(), alpha) } else { glam::Vec2::ZERO };
        let (yaw, pitch) = interp::view_angles_late(pv, alpha, late);
        let rot = interp::camera_rot(interp::wrap_pi(yaw + off.yaw), (pitch + off.pitch).clamp(-interp::PITCH_LIMIT, interp::PITCH_LIMIT), off.roll);
        let eye = interp::eye(pv, alpha) + Vec3::Y * off.y;
        let fov = self.settings.fx.base_fov_deg + off.fov_deg;
        (Camera::new(eye, rot, fov.to_radians()), fov)
    }

    // ---------------------------------------------------------------------------------------------------- frame

    /// Build the frame. `camera` overrides the player's view (named views, the bench route, the free camera); the
    /// viewmodel is only drawn for the player's own camera unless `force_viewmodel`.
    pub fn frame(&mut self, r: &Renderer, alpha: f32, dt: f32, anim_dt: f32, camera: Option<Camera>, screen: (u32, u32)) -> RenderFrame<'_> {
        let own_view = camera.is_none() && self.free_cam.is_none();
        let (camera, _fov) = match (camera, &self.free_cam) {
            (Some(c), _) => (c, c.fov_y.to_degrees()),
            (None, Some(f)) => (f.camera(), f.fov_deg),
            (None, None) => self.player_camera(alpha, true),
        };
        let time = self.snap.time + alpha * nocturne_core::SIM_DT;
        self.time = time;
        self.aspect = screen.0 as f32 / screen.1.max(1) as f32;
        self.scene.begin_frame();

        // ---- dynamic entities, interpolated; the previous-frame pose (for velocity) is extrapolated back by the frame fraction
        let back = (anim_dt / nocturne_core::SIM_DT).clamp(0.0, 2.0);
        for e in &self.snap.entities {
            let Some((mesh, material, _)) = self.scene.resolve(&e.model) else { continue };
            let (p, q) = lerp_pose(e.prev_pos, e.pos, e.prev_rot, e.rot, alpha);
            let teleported = e.prev_pos.distance_squared(e.pos) > 25.0;
            let (pp, pq) = if teleported { (p, q) } else { lerp_pose(e.prev_pos, e.pos, e.prev_rot, e.rot, alpha - back) };
            let mut inst = MeshInstance::new(mesh, material, pose_matrix(p, q, e.scale));
            inst.prev_transform = pose_matrix(pp, pq, e.scale);
            inst.tint = e.tint;
            inst.emissive = e.emissive;
            inst.flags = if e.flags & kestrel_proto::view_flags::NO_SHADOW != 0 { InstanceFlags::NONE } else { InstanceFlags::CAST_SHADOW };
            if e.flags & kestrel_proto::view_flags::AIMED != 0 {
                inst.tint = [inst.tint[0] * 1.5, inst.tint[1] * 1.5, inst.tint[2] * 1.7, inst.tint[3]];
            }
            if e.flags & kestrel_proto::view_flags::FROZEN != 0 {
                inst.tint = [inst.tint[0] * 0.75, inst.tint[1] * 0.9, inst.tint[2] * 1.15, inst.tint[3]];
            }
            self.scene.instances.push(inst);
        }

        self.scene.instances.extend_from_slice(&self.extra_instances);
        self.push_fab_ghost();

        // ---- viewmodel
        let cam_mat = Mat4::from_rotation_translation(camera.rot, camera.pos);
        let vm_fov = r.settings().viewmodel_fov_deg;
        self.last_vm_fov = vm_fov;
        if (own_view || self.force_viewmodel) && !self.hide_viewmodel && self.snap.player.alive {
            let kind = self.vm.shown;
            let pose = self.vm.pose(alpha);
            let hip = self.vm_hips[kind as usize];
            let prev_cam = self.prev_cam.unwrap_or(cam_mat);
            let root_now = self.vm.root(&hip, &pose);
            let prev_root = self.prev_root.unwrap_or(root_now);
            let asset = &self.scene.viewmodels[kind as usize];
            let mut parts = Vec::with_capacity(asset.parts.len());
            self.vm.instances(asset, &hip, &pose, cam_mat, screen, prev_cam, prev_root, InstanceFlags::VIEWMODEL, &mut parts); // W4-W3c
            // Flashlight lens glows only while the flashlight is on (imported rifle).
            if self.snap.player.flashlight {
                for (inst, part) in parts.iter_mut().zip(asset.parts.iter()) {
                    if part.name.contains("light_lens") {
                        inst.emissive = 10.0;
                    }
                }
            }
            self.scene.instances.extend(parts);
            self.prev_root = Some(root_now);
        } else {
            self.prev_root = None;
        }
        self.prev_cam = Some(cam_mat);
        self.last_alpha_for_vel = alpha;

        // ---- lights: level lamps, gameplay lights from the sim, effect lights from the presenter
        self.scene.animate_level_lights(time);
        self.all_lights.clear();
        self.all_lights.extend_from_slice(&self.scene.lights);
        self.all_lights.extend(self.snap.lights.iter().map(light_from_view));
        self.presenter.lights(&mut self.all_lights);

        // Night: the first-person weapon would otherwise be a black silhouette (moonlight is 0.016 klx). A faint, short-range
        // cool fill at the eye lights the weapon and the ground at the player's feet only (radius 1.5 m), never the level.
        let tod = self.time_of_day();
        let mut env = Environment::at_time(tod);
        env.wind = self.snap.wind; // one wind for foliage, smoke and dust (the sim owns it)
        let day = env.day;
        if (own_view || self.force_viewmodel) && !self.hide_viewmodel && day < 0.95 {
            let f = camera.forward();
            self.all_lights.push(Light::point(camera.pos + f * 0.15 + Vec3::Y * 0.12, [0.78, 0.86, 1.0], 0.0065 * (1.0 - day), 1.5));
        }

        // ---- effects and HUD
        self.presenter.update(anim_dt, &camera, &self.snap);
        let hud_in = HudInput {
            screen,
            time,
            perf: self.last_perf.as_ref(),
            show_perf: self.show_perf,
            show_help: self.show_help,
            menu: self.menu,
            menu_cursor: self.menu_cursor,
            paused: self.paused,
        };
        self.presenter.hud(&self.snap, &hud_in, &mut self.ui);

        RenderFrame {
            camera,
            time,
            dt,
            env,
            instances: &self.scene.instances,
            lights: &self.all_lights,
            particles: self.presenter.particles(),
            decals: self.presenter.decals(),
            lines: &[],
            ui: &self.ui,
            water: &self.water, // W4-W11
            grass: None,
            impostors: &[],
        }
    }

    /// Fabricator placement ghost: the item the primary fire would place, tinted green (valid) or red (blocked), no shadow.
    fn push_fab_ghost(&mut self) {
        if self.snap.player.weapon.kind != WeaponKind::Fabricator || !self.snap.player.alive || self.free_cam.is_some() {
            return;
        }
        let Some(p) = self.world.fab_preview() else { return };
        let tint = if p.valid { [0.55, 1.35, 0.75, 1.0] } else { [1.6, 0.45, 0.40, 1.0] };
        let mut out: Vec<MeshInstance> = Vec::new();
        let mut push = |mesh, material, m: Mat4, e: f32| {
            let mut i = MeshInstance::new(mesh, material, m);
            i.tint = tint;
            i.emissive = e;
            i.flags = InstanceFlags::NONE;
            out.push(i);
        };
        match p.item {
            kestrel_proto::FabItem::Prop(def) => {
                if let Some((mesh, mat, _)) = self.scene.resolve(&kestrel_proto::Model::Prop(def)) {
                    push(mesh, mat, pose_matrix(p.pos, p.rot, 1.0), 1.0);
                }
            }
            kestrel_proto::FabItem::Enemy(kind) => {
                let name: &'static str = match kind {
                    kestrel_proto::EnemyKind::Wasp => "drone",
                    kestrel_proto::EnemyKind::Tick => "walker",
                    kestrel_proto::EnemyKind::Sentry => "turret",
                };
                let lift = if kind == kestrel_proto::EnemyKind::Tick { self.level.parts.scalar("walker.body_height").unwrap_or(0.86) } else { 0.0 };
                let root = Mat4::from_rotation_translation(p.rot, p.pos + Vec3::Y * lift);
                let n = self.level.parts.assemblies.get(name).map_or(0, |v| v.len());
                for i in 0..n {
                    let def = &self.level.parts.assemblies[name][i];
                    if matches!(def.name.as_str(), "leg_upper" | "leg_lower" | "foot") {
                        continue;
                    }
                    let local = def.local.matrix();
                    if let Some((mesh, mat, _)) = self.scene.resolve(&kestrel_proto::Model::Part { assembly: name, part: i as u16 }) {
                        push(mesh, mat, root * local, 0.0);
                    }
                }
            }
        }
        self.scene.instances.extend(out);
    }

    // ---------------------------------------------------------------------------------------------------- UI / hotkeys

    pub fn menu_rows(&self) -> usize {
        match self.menu {
            Menu::None => 0,
            Menu::Spawn => menu::spawn_row_count(self.level.prop_defs.len()),
            Menu::Sandbox => menu::SANDBOX_ROWS.len(),
        }
    }

    pub fn toggle_menu(&mut self, m: Menu) {
        self.menu = if self.menu == m { Menu::None } else { m };
        self.menu_cursor = 0;
        self.input.release_all();
    }

    pub fn menu_move(&mut self, delta: i32) {
        self.menu_cursor = menu::move_cursor(self.menu_cursor, delta, self.menu_rows());
    }

    /// Enter / Left / Right in the open menu.
    pub fn menu_activate(&mut self, dir: i32) {
        let cmds = match self.menu {
            Menu::None => return,
            Menu::Spawn => {
                if dir != 0 {
                    return;
                }
                menu::activate_spawn(self.menu_cursor, self.level.prop_defs.len())
            }
            Menu::Sandbox => menu::activate_sandbox(self.menu_cursor, dir, &self.snap, &mut self.sandbox),
        };
        self.cmds.extend(cmds);
    }

    pub fn set_paused(&mut self, p: bool) {
        self.paused = p;
        if let Some(s) = self.sound.as_mut() {
            s.set_paused(p);
        }
        self.input.release_all();
    }

    pub fn toggle_free_cam(&mut self) {
        if self.free_cam.is_some() {
            self.free_cam = None;
        } else {
            let (c, _) = self.player_camera(self.alpha, false);
            self.free_cam = Some(FreeCam::from_camera(&c));
        }
        self.input.release_all();
    }

    pub fn mean_sim_ms(&self) -> f32 {
        (self.stats.sim_ms_sum / self.stats.ticks.max(1) as f64) as f32
    }
}

// W4-W11: navigation acceptance for the reservoir (B3).
#[cfg(test)]
mod reservoir_nav_tests {
    use glam::Vec3;
    use nocturne_ai::nav::{NavGrid, NavParams};
    use nocturne_core::Obb;
    use kestrel_content::{generate_level, LevelGenParams};

    #[test]
    fn reservoir_nav_paths_and_blocked_basin() {
        let level = generate_level(&LevelGenParams::fast());
        assert_eq!(level.water.len(), 1, "default seed should place the reservoir");
        let w = level.water[0];
        let obstacles: Vec<Obb> = level.statics.iter().flat_map(|s| s.colliders.iter().copied()).collect();
        let nav = NavGrid::build(&level.heightfield, &obstacles, &NavParams { extra_component_radii: vec![0.7], ..NavParams::default() });
        let spawn = level.player_spawn.pos;
        let c = glam::Vec2::new(w.center.x, w.center.z);
        // Long sides are perpendicular to the short water axis.
        let (p1, p2) = if w.half_extent.x >= w.half_extent.y {
            let z = w.half_extent.y + 0.4 + 2.0;
            (glam::Vec2::new(c.x, c.y - z), glam::Vec2::new(c.x, c.y + z))
        } else {
            let x = w.half_extent.x + 0.4 + 2.0;
            (glam::Vec2::new(c.x - x, c.y), glam::Vec2::new(c.x + x, c.y))
        };
        let mut path = Vec::new();
        for q in [p1, p2] {
            let p = Vec3::new(q.x, level.heightfield.height_at(q.x, q.y), q.y);
            let ok = nav.find_path(spawn, p, &mut path);
            assert!(ok && path.len() >= 2, "no nav path from spawn to 2 m outside a long side at {q:?}");
        }
        // No walkable navigation cell centre lies inside the basin (inside the inner faces).
        let hx = w.half_extent.x - 0.5;
        let hz = w.half_extent.y - 0.5;
        let (ix0, iz0) = nav.cell_floor_pub(Vec3::new(c.x - hx, 0.0, c.y - hz));
        let (ix1, iz1) = nav.cell_floor_pub(Vec3::new(c.x + hx, 0.0, c.y + hz));
        let (nx, nz) = nav.dims();
        let mut checked = 0;
        for iz in iz0.max(0) as usize..=(iz1.min(nz as i32 - 1) as usize) {
            for ix in ix0.max(0) as usize..=(ix1.min(nx as i32 - 1) as usize) {
                let p = nav.cell_pos(ix, iz);
                if (p.x - c.x).abs() < w.half_extent.x && (p.z - c.y).abs() < w.half_extent.y {
                    checked += 1;
                    assert!(!nav.is_walkable(p), "walkable nav cell {ix},{iz} at {p:?} inside the basin");
                    assert!(nav.is_blocked(p), "nav cell {ix},{iz} at {p:?} inside the basin should be blocked");
                }
            }
        }
        assert!(checked > 100, "only {checked} cells inside the basin were checked");
    }
}
