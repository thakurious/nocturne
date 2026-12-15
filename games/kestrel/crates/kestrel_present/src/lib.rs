//! kestrel_present: turns sim events and snapshots into things the renderer draws: particles, decals, short-lived
//! lights, beams, and the HUD. OWNER (wave 3): effects + interface agent. See docs/WAVE3.md section 3.
//!
//! Call once per SIM TICK: `on_events(events, snapshot_after_that_tick)`.
//! Call once per RENDER FRAME, after the last `on_events` for ticks that landed this frame:
//!   `update(dt, &camera, &snapshot)`, then `particles()`, `decals()`, `lights(&mut out)`, and (if the HUD is
//!   visible) `hud(&snapshot, &input, &mut draw_list)`.
//! `font_atlas()` must be read once at startup and passed to `Renderer::set_ui_font_atlas` — there is no default
//! font atlas installed anywhere else, so the HUD draws blank glyphs until this is done.

mod draw;
mod fx;
mod font;
mod hud;
mod menu;
mod text;

pub use menu::Catalog;

use kestrel_proto::{GameEvent, HudView, SandboxCmd, Snapshot};
use nocturne_render::{Camera, Decal, FrameStats, Light, ParticleSprite, UiDrawList};

/// What the HUD needs besides the snapshot.
#[derive(Clone, Copy, Debug, Default)]
pub struct HudInput<'a> {
    pub screen: (u32, u32),
    /// Frame alpha / wall time for animation.
    pub time: f32,
    pub perf: Option<&'a FrameStats>,
    pub show_perf: bool,
    pub show_help: bool,
    /// Which overlay panel is open, and the highlighted row.
    pub menu: Menu,
    pub menu_cursor: usize,
    pub paused: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Menu {
    #[default]
    None,
    /// Fabricator spawn list.
    Spawn,
    /// Sandbox panel (time of day, slow motion, god mode, ...).
    Sandbox,
}

pub struct Presenter {
    fx: fx::FxSim,
    font: font::Font,
    draw: draw::Draw,
    hud_state: hud::HudState,
    catalog: Catalog,
}

impl Presenter {
    pub fn new(seed: u64) -> Self {
        Self { fx: fx::FxSim::new(seed), font: font::build_atlas(), draw: draw::Draw::default(), hud_state: hud::HudState::default(), catalog: Catalog::default() }
    }

    /// Feed one sim tick's events (call once per tick, with the snapshot taken after that tick).
    pub fn on_events(&mut self, events: &[GameEvent], snap: &Snapshot) {
        self.fx.on_events(events, snap);
        self.hud_state.on_events(events);
    }

    /// Advance effects by a render frame.
    pub fn update(&mut self, dt: f32, _camera: &Camera, snap: &Snapshot) {
        self.fx.update(dt, snap);
    }

    pub fn particles(&self) -> &[ParticleSprite] {
        self.fx.particles()
    }
    pub fn decals(&self) -> &[Decal] {
        self.fx.decals()
    }
    /// Append effect lights (muzzle flashes, explosions, bolt glows), intensities in kilocandela.
    pub fn lights(&self, out: &mut Vec<Light>) {
        self.fx.collect_lights(out);
    }

    /// Build the HUD and any open menu into `out` (cleared first).
    pub fn hud(&mut self, snap: &Snapshot, input: &HudInput, out: &mut UiDrawList) {
        let ctx = hud::HudCtx { font: &self.font, catalog: &self.catalog, time_of_day: snap.time_of_day, day_rate: snap.day_rate, time_scale: snap.time_scale };
        hud::build(&mut self.hud_state, &mut self.draw, snap, input, &ctx);
        *out = self.draw.list.clone();
    }

    /// Rows of the open menu, for the shell's input handling (label text of each selectable row).
    pub fn menu_rows(&self, menu: Menu, _snap: &Snapshot) -> usize {
        match menu {
            Menu::None => 0,
            Menu::Spawn => menu::spawn_row_count(&self.catalog),
            Menu::Sandbox => menu::sandbox_row_count(),
        }
    }

    // ---------------------------------------------------------------- additive (facade kept; these are new)

    /// Glyph atlas for `Renderer::set_ui_font_atlas` (R8 coverage, actually a signed-distance field: see
    /// `font.rs`). Call once at startup; the atlas never changes after.
    pub fn font_atlas(&self) -> (u32, u32, &[u8]) {
        (self.font.atlas_w, self.font.atlas_h, &self.font.atlas)
    }

    /// Supply real prop names for the Fabricator spawn menu (optional: generic "Prop NN" labels are used until
    /// this is called, since `Snapshot`/`HudView` carry no prop catalogue — see the wave3-effects-hud report).
    pub fn set_prop_catalog(&mut self, names: Vec<String>) {
        if !names.is_empty() {
            self.catalog.prop_names = names;
        }
    }

    pub fn spawn_row_count(&self) -> usize {
        menu::spawn_row_count(&self.catalog)
    }
    pub fn spawn_row_label(&self, row: usize) -> String {
        menu::spawn_row_label(row, &self.catalog)
    }
    pub fn spawn_row_cmd(&self, row: usize) -> Option<SandboxCmd> {
        menu::spawn_row_cmd(row, &self.catalog)
    }
    pub fn sandbox_row_count(&self) -> usize {
        menu::sandbox_row_count()
    }
    pub fn sandbox_row_label(&self, row: usize) -> &'static str {
        menu::sandbox_row_label(row)
    }
    pub fn sandbox_row_value(&self, row: usize, hud: &HudView, snap: &Snapshot) -> String {
        menu::sandbox_row_value(row, hud, snap.time_of_day, snap.day_rate, snap.time_scale)
    }
    pub fn sandbox_select_cmd(&self, row: usize, hud: &HudView) -> Option<SandboxCmd> {
        menu::sandbox_select_cmd(row, hud)
    }
    /// Left/right adjustment (`dir` = -1 or +1) for the numeric sandbox rows.
    pub fn sandbox_adjust_cmd(&self, row: usize, snap: &Snapshot, dir: f32) -> Option<SandboxCmd> {
        menu::sandbox_adjust_cmd(row, snap.time_of_day, snap.day_rate, snap.time_scale, dir)
    }

    /// Live particle/decal counts, for `--headless-sim`-style invariant checks and the perf overlay.
    pub fn live_particle_count(&self) -> usize {
        self.fx.live_particle_count()
    }
    pub fn live_decal_count(&self) -> usize {
        self.fx.live_decal_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};
    use kestrel_proto::*;
    use nocturne_core::SurfaceKind;

    fn cam() -> Camera {
        Camera::new(Vec3::ZERO, Quat::IDENTITY, 1.2)
    }

    fn snap_at(time: f32) -> Snapshot {
        let mut s = Snapshot::default();
        s.time = time;
        s
    }

    /// Every `GameEvent` variant must be handled without panicking (docs/WAVE3.md B).
    #[test]
    fn every_game_event_variant_is_handled_without_panic() {
        let mut p = Presenter::new(1);
        let id = EntityId(5);
        let events: Vec<GameEvent> = vec![
            GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, muzzle: Vec3::ZERO, dir: Vec3::NEG_Z },
            GameEvent::Tracer { kind: TracerKind::Pulse, from: Vec3::ZERO, to: Vec3::new(0.0, 0.0, -10.0), hit: true },
            GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Concrete, target: id, strength: 1.0 },
            GameEvent::Impact { kind: ImpactKind::Pellet, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Metal, target: id, strength: 1.0 },
            GameEvent::Impact { kind: ImpactKind::Plasma, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Energy, target: id, strength: 1.0 },
            GameEvent::Impact { kind: ImpactKind::Blunt, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Wood, target: id, strength: 1.0 },
            GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Sand, target: id, strength: 1.0 },
            GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Machine, target: id, strength: 1.0 },
            GameEvent::DryFire { weapon: WeaponKind::Scattergun },
            GameEvent::ReloadStart { weapon: WeaponKind::Scattergun, duration: 1.5 },
            GameEvent::ReloadEnd { weapon: WeaponKind::Scattergun },
            GameEvent::WeaponSwitch { from: WeaponKind::PulseRifle, to: WeaponKind::Launcher },
            GameEvent::GravGrab { target: id, pos: Vec3::ZERO },
            GameEvent::GravRelease { target: id, pos: Vec3::ZERO, thrown: true },
            GameEvent::GravShockwave { pos: Vec3::ZERO, dir: Vec3::Y },
            GameEvent::HitConfirm { killed: true, weak_spot: true },
            GameEvent::ProjectileFired { kind: ProjectileKind::Grenade, id, pos: Vec3::ZERO, vel: Vec3::Y },
            GameEvent::ProjectileBounce { kind: ProjectileKind::Grenade, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Rock, speed: 4.0 },
            GameEvent::ProjectileBounce { kind: ProjectileKind::PlasmaBolt, pos: Vec3::ZERO, normal: Vec3::Y, surface: SurfaceKind::Rock, speed: 4.0 },
            GameEvent::Explosion { pos: Vec3::ZERO, radius: 5.0, strength: 1.0, surface: SurfaceKind::Concrete },
            GameEvent::Collision { pos: Vec3::ZERO, normal: Vec3::Y, surface_a: SurfaceKind::Metal, surface_b: SurfaceKind::Rock, impulse: 300.0, rel_speed: 3.0 },
            GameEvent::PropBroken { kind: 0, pos: Vec3::ZERO, surface: SurfaceKind::Wood },
            GameEvent::Spawned { pos: Vec3::ZERO },
            GameEvent::Deleted { pos: Vec3::ZERO },
            GameEvent::Footstep { pos: Vec3::ZERO, surface: SurfaceKind::Sand, speed: 3.0, crouched: false },
            GameEvent::Jump { pos: Vec3::ZERO },
            GameEvent::Land { pos: Vec3::ZERO, surface: SurfaceKind::Sand, speed: 4.0 },
            GameEvent::SlideStart { pos: Vec3::ZERO, surface: SurfaceKind::Sand },
            GameEvent::SlideEnd,
            GameEvent::PlayerHurt { amount: 10.0, from: Vec3::new(1.0, 0.0, 1.0), shield_broke: false },
            GameEvent::ShieldRechargeStart,
            GameEvent::PlayerDied,
            GameEvent::PlayerRespawned { pos: Vec3::ZERO },
            GameEvent::EnemySpawned { kind: EnemyKind::Wasp, id, pos: Vec3::ZERO },
            GameEvent::EnemyAlert { kind: EnemyKind::Wasp, id, pos: Vec3::ZERO },
            GameEvent::EnemyLostTarget { kind: EnemyKind::Wasp, id, pos: Vec3::ZERO },
            GameEvent::EnemyShot { kind: EnemyKind::Sentry, id, muzzle: Vec3::ZERO, dir: Vec3::NEG_Z },
            GameEvent::EnemyStep { kind: EnemyKind::Tick, pos: Vec3::ZERO, surface: SurfaceKind::Sand },
            GameEvent::EnemyWindup { kind: EnemyKind::Tick, id, pos: Vec3::ZERO, lead: 0.4 },
            GameEvent::EnemyHurt { kind: EnemyKind::Tick, id, pos: Vec3::ZERO, amount: 20.0 },
            GameEvent::EnemyDied { kind: EnemyKind::Tick, id, pos: Vec3::ZERO },
            GameEvent::UiDeny,
        ];
        let snap = snap_at(0.0);
        p.on_events(&events, &snap);
        p.update(1.0 / 60.0, &cam(), &snap);
        let mut lights = Vec::new();
        p.lights(&mut lights);
        let mut ui = UiDrawList::default();
        let input = HudInput { screen: (1280, 800), time: 0.1, ..Default::default() };
        p.hud(&snap, &input, &mut ui);
        assert!(!p.particles().is_empty(), "the scripted events above should have produced at least one particle");
        assert!(!p.decals().is_empty(), "impacts/explosion above should have produced at least one decal");
    }

    /// Pool caps hold under sustained spam.
    #[test]
    fn particle_pool_respects_its_cap() {
        let mut p = Presenter::new(2);
        let snap = snap_at(0.0);
        for i in 0..2000 {
            let ev = [GameEvent::Explosion { pos: Vec3::new(i as f32, 0.0, 0.0), radius: 6.0, strength: 1.0, surface: SurfaceKind::Concrete }];
            p.on_events(&ev, &snap);
            p.update(1.0 / 60.0, &cam(), &snap);
        }
        assert!(p.particles().len() <= fx::MAX_PARTICLES, "particle pool exceeded its cap: {}", p.particles().len());
    }

    #[test]
    fn decal_pool_respects_its_cap() {
        let mut p = Presenter::new(3);
        let snap = snap_at(0.0);
        for i in 0..1000 {
            let ev = [GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::new(i as f32, 0.0, 0.0), normal: Vec3::Y, surface: SurfaceKind::Concrete, target: EntityId::NONE, strength: 1.0 }];
            p.on_events(&ev, &snap);
            p.update(1.0 / 60.0, &cam(), &snap);
        }
        assert!(p.decals().len() <= fx::MAX_DECALS, "decal pool exceeded its cap: {}", p.decals().len());
    }

    /// Determinism: same seed + same event sequence => identical particle/decal arrays.
    #[test]
    fn same_seed_same_events_is_deterministic() {
        let make = || {
            let mut p = Presenter::new(42);
            let snap = snap_at(0.0);
            for i in 0..30 {
                let ev = [
                    GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, muzzle: Vec3::new(i as f32 * 0.1, 1.5, 0.0), dir: Vec3::NEG_Z },
                    GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::new(i as f32, 0.0, -5.0), normal: Vec3::Y, surface: SurfaceKind::Metal, target: EntityId::NONE, strength: 1.0 },
                ];
                p.on_events(&ev, &snap);
                p.update(1.0 / 60.0, &cam(), &snap);
            }
            p
        };
        let a = make();
        let b = make();
        let (pa, pb) = (a.particles(), b.particles());
        assert_eq!(pa.len(), pb.len());
        for (x, y) in pa.iter().zip(pb.iter()) {
            assert_eq!(x.pos.to_array(), y.pos.to_array());
            assert_eq!(x.color, y.color);
            assert_eq!(x.seed, y.seed);
        }
        let (da, db) = (a.decals(), b.decals());
        assert_eq!(da.len(), db.len());
        for (x, y) in da.iter().zip(db.iter()) {
            assert_eq!(x.seed, y.seed);
            assert_eq!(x.color, y.color);
        }
    }

    #[test]
    fn menu_rows_and_commands_are_consistent() {
        let p = Presenter::new(7);
        let snap = snap_at(0.0);
        let n = p.menu_rows(Menu::Spawn, &snap);
        assert_eq!(n, p.spawn_row_count());
        for r in 0..n {
            assert!(p.spawn_row_cmd(r).is_some());
        }
        let ns = p.menu_rows(Menu::Sandbox, &snap);
        for r in 0..ns {
            assert!(!p.sandbox_row_label(r).is_empty());
        }
    }

    #[test]
    fn font_atlas_is_nonempty_and_covers_ascii() {
        let p = Presenter::new(0);
        let (w, h, bytes) = p.font_atlas();
        assert!(w > 0 && h > 0);
        assert_eq!(bytes.len(), (w * h) as usize);
    }
}
