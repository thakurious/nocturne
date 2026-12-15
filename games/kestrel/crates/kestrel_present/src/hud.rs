//! HUD, overlays, spawn/sandbox menus and the pause screen. Quiet-by-design (docs/WAVE3.md section 4): thin type,
//! low-contrast panels, no thick outlines, no saturated colours, no arcade bars (health/shield/ammo read as thin
//! tick gauges and numbers, not filled bricks). Built from `draw::Draw` + `font::Font` + `text` + `menu`.
#![allow(dead_code)] // weapon_name: full-length label kept alongside weapon_short for a future tooltip/options screen.

use crate::draw::{clip_rect, rgba, Draw, Rgba, NO_CLIP};
use crate::font::Font;
use crate::menu::{self, Catalog};
use crate::text::{align_x, HAlign};
use glam::Vec3;
use kestrel_proto::{view_flags, FabItem, GameEvent, HudView, PlayerView, Snapshot, WeaponKind, WeaponPhase};
use nocturne_render::FrameStats;

// ---- palette (muted, low-contrast; alpha keeps panels quiet over both a bright desert and a dark night scene)
const TEXT: Rgba = rgba(225, 232, 236, 215);
const TEXT_DIM: Rgba = rgba(190, 198, 202, 150);
const ACCENT: Rgba = rgba(150, 205, 215, 225);
const WARN: Rgba = rgba(225, 160, 80, 230);
const DANGER: Rgba = rgba(220, 90, 85, 235);
const GOOD: Rgba = rgba(150, 210, 150, 210);
const PANEL_BG: Rgba = rgba(8, 12, 16, 140);
const PANEL_LINE: Rgba = rgba(160, 190, 200, 60);
const HILITE: Rgba = rgba(150, 205, 215, 55);

const SIZE_S: f32 = 12.0;
const SIZE_M: f32 = 16.0;
const SIZE_L: f32 = 28.0;

/// Transient, event-driven HUD state (hit markers, damage flashes, weapon-switch strip, "denied" flash). Decayed
/// by elapsed wall/frame time between `build` calls (there is no `dt` in the `Presenter::hud` signature, so this
/// derives one from the `HudInput::time` delta, clamped so a paused/stalled frame cannot create a huge jump).
#[derive(Default)]
pub struct HudState {
    last_time: Option<f32>,
    hit_marker_t: f32,
    hit_marker_kill: bool,
    hit_marker_weak: bool,
    damage_flashes: Vec<(Vec3, f32)>,
    vignette: f32,
    deny_t: f32,
    weapon_strip_t: f32,
    last_weapon: Option<WeaponKind>,
    frame_ms_history: std::collections::VecDeque<f32>,
}

impl HudState {
    pub fn on_events(&mut self, events: &[GameEvent]) {
        for ev in events {
            match *ev {
                GameEvent::HitConfirm { killed, weak_spot } => {
                    self.hit_marker_t = if killed { 0.5 } else { 0.18 };
                    self.hit_marker_kill = killed;
                    self.hit_marker_weak = weak_spot;
                }
                GameEvent::PlayerHurt { amount, from, .. } => {
                    self.damage_flashes.push((from, 2.2));
                    self.vignette = (self.vignette + (amount / 40.0).clamp(0.08, 0.4)).min(1.0);
                }
                GameEvent::WeaponSwitch { to, .. } => {
                    self.last_weapon = Some(to);
                    self.weapon_strip_t = 1.4;
                }
                GameEvent::UiDeny => self.deny_t = 0.35,
                _ => {}
            }
        }
    }

    fn tick(&mut self, now: f32) -> f32 {
        let dt = self.last_time.map(|t| (now - t).clamp(0.0, 0.1)).unwrap_or(0.0);
        self.last_time = Some(now);
        self.hit_marker_t = (self.hit_marker_t - dt).max(0.0);
        self.deny_t = (self.deny_t - dt).max(0.0);
        self.weapon_strip_t = (self.weapon_strip_t - dt).max(0.0);
        self.vignette = (self.vignette - dt * 0.35).max(0.0);
        for f in &mut self.damage_flashes {
            f.1 -= dt;
        }
        self.damage_flashes.retain(|f| f.1 > 0.0);
        dt
    }

    fn push_frame_ms(&mut self, ms: f32) {
        self.frame_ms_history.push_back(ms);
        while self.frame_ms_history.len() > 120 {
            self.frame_ms_history.pop_front();
        }
    }
}

fn weapon_name(w: WeaponKind) -> &'static str {
    match w {
        WeaponKind::PulseRifle => "PULSE RIFLE",
        WeaponKind::Scattergun => "SCATTERGUN",
        WeaponKind::Launcher => "LAUNCHER",
        WeaponKind::GravGauntlet => "GRAV GAUNTLET",
        WeaponKind::Fabricator => "FABRICATOR",
    }
}
fn weapon_short(w: WeaponKind) -> &'static str {
    match w {
        WeaponKind::PulseRifle => "RIFLE",
        WeaponKind::Scattergun => "SCATTER",
        WeaponKind::Launcher => "LAUNCH",
        WeaponKind::GravGauntlet => "GRAV",
        WeaponKind::Fabricator => "FAB",
    }
}

/// What `Presenter::hud` needs besides the snapshot and `HudInput` (kept out of the frozen contract).
pub struct HudCtx<'a> {
    pub font: &'a Font,
    pub catalog: &'a Catalog,
    pub time_of_day: f32,
    pub day_rate: f32,
    pub time_scale: f32,
}

pub fn build(state: &mut HudState, d: &mut Draw, snap: &Snapshot, input: &crate::HudInput, ctx: &HudCtx) {
    d.clear();
    let dt = state.tick(input.time);
    if let Some(p) = input.perf {
        state.push_frame_ms(p.gpu_ms.max(p.cpu_ms));
    }
    let _ = dt;
    let (w, h) = (input.screen.0 as f32, input.screen.1 as f32);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let clip_full = NO_CLIP;

    if input.paused {
        pause_screen(d, ctx.font, w, h);
        return;
    }

    crosshair(d, &snap.player, cx, cy, state);
    hit_marker(d, state, cx, cy);
    damage_indicator(d, state, &snap.player, cx, cy);
    vignette(d, state, w, h);
    health_shield(d, ctx.font, &snap.player, w, h);
    ammo(d, ctx.font, &snap.player, w, h);
    weapon_strip(d, ctx.font, state, &snap.player);
    fabricator_state(d, ctx.font, &snap.hud, &snap.player, cx, h);
    target_health(d, &snap.hud, cx, cy);
    interaction_prompt(d, ctx.font, snap, cx, cy);
    top_bar(d, ctx.font, snap, ctx.time_of_day, w);
    if state.deny_t > 0.0 {
        deny_flash(d, ctx.font, cx, cy, state.deny_t);
    }
    if input.show_perf {
        perf_overlay(d, ctx.font, state, input.perf, snap, 16.0, 16.0);
    }
    if input.show_help {
        help_overlay(d, ctx.font, w, h);
    }
    match input.menu {
        crate::Menu::None => {}
        crate::Menu::Spawn => spawn_menu(d, ctx.font, ctx.catalog, input.menu_cursor, w, h),
        crate::Menu::Sandbox => sandbox_panel(d, ctx.font, &snap.hud, ctx, input.menu_cursor, w, h),
    }
    let _ = clip_full;
}

// ------------------------------------------------------------------------------------------------ crosshair

fn crosshair(d: &mut Draw, player: &PlayerView, cx: f32, cy: f32, state: &HudState) {
    let spread_px = (6.0 + player.weapon.spread * 420.0).clamp(5.0, 46.0);
    let len = 7.0;
    let thick = 1.4;
    let mut color = if player.weapon.aiming { ACCENT } else { TEXT };
    if state.hit_marker_t > 0.0 {
        color = if state.hit_marker_kill { DANGER } else { ACCENT };
    }
    // Aiming the rifle puts the eye behind its sight, whose own reticle marks the point of aim: a second, drawn
    // crosshair on top of it would be wrong (and was, until wave 4 gave the rifle a sight to look through).
    let through_sight = player.weapon.aiming && player.weapon.kind == WeaponKind::PulseRifle;
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        if through_sight {
            break;
        }
        let x0 = cx + dx * spread_px;
        let y0 = cy + dy * spread_px;
        let x1 = cx + dx * (spread_px + len);
        let y1 = cy + dy * (spread_px + len);
        d.line((x0, y0), (x1, y1), thick, color, NO_CLIP);
    }
    // Weapon heat (pulse rifle barrel glow) shown as a small warm tick under the crosshair.
    if player.weapon.kind == WeaponKind::PulseRifle && player.weapon.heat > 0.05 {
        let t = player.weapon.heat.clamp(0.0, 1.0);
        let c = rgba(TEXT[0], (TEXT[1] as f32 * (1.0 - t) + 60.0) as u8, (TEXT[2] as f32 * (1.0 - t)) as u8, 200);
        d.line((cx - 5.0, cy + spread_px + len + 6.0), (cx - 5.0 + 10.0 * t, cy + spread_px + len + 6.0), 2.0, c, NO_CLIP);
    }
}

fn hit_marker(d: &mut Draw, state: &HudState, cx: f32, cy: f32) {
    if state.hit_marker_t <= 0.0 {
        return;
    }
    let t = (state.hit_marker_t / if state.hit_marker_kill { 0.5 } else { 0.18 }).clamp(0.0, 1.0);
    let a = (t * 235.0) as u8;
    let color = if state.hit_marker_kill { rgba(DANGER[0], DANGER[1], DANGER[2], a) } else if state.hit_marker_weak { rgba(WARN[0], WARN[1], WARN[2], a) } else { rgba(TEXT[0], TEXT[1], TEXT[2], a) };
    let r0 = 9.0;
    let r1 = if state.hit_marker_kill { 16.0 } else { 13.0 };
    for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
        d.line((cx + sx * r0, cy + sy * r0), (cx + sx * r1, cy + sy * r1), 1.8, color, NO_CLIP);
    }
}

fn deny_flash(d: &mut Draw, font: &Font, cx: f32, cy: f32, t: f32) {
    let a = ((t / 0.35).clamp(0.0, 1.0) * 220.0) as u8;
    let text = "DENIED";
    let x = cx - font.measure(text, SIZE_S) * 0.5;
    d.text(font, text, (x, cy + 44.0), SIZE_S, rgba(DANGER[0], DANGER[1], DANGER[2], a), NO_CLIP);
}

// ------------------------------------------------------------------------------------------------ damage feedback

fn damage_indicator(d: &mut Draw, state: &HudState, player: &PlayerView, cx: f32, cy: f32) {
    let r = 70.0;
    for (from, remaining) in &state.damage_flashes {
        let rel = *from - player.eye;
        if rel.length_squared() < 1e-4 {
            continue;
        }
        // Project onto the player's local XZ plane relative to yaw: forward = -Z rotated by yaw.
        let (sy, cy_) = player.yaw.sin_cos();
        let local_x = rel.x * cy_ - rel.z * sy;
        let local_z = rel.x * sy + rel.z * cy_;
        let ang = local_x.atan2(-local_z); // 0 = straight ahead, +pi/2 = right
        let a = (remaining / 2.2).clamp(0.0, 1.0) * 210.0;
        let px = cx + ang.sin() * r;
        let py = cy - ang.cos() * r;
        let color = rgba(DANGER[0], DANGER[1], DANGER[2], a as u8);
        d.arc_pie(px, py, 7.0, ang - 0.45, ang + 0.45, color, NO_CLIP);
    }
}

fn vignette(d: &mut Draw, state: &HudState, w: f32, h: f32) {
    if state.vignette <= 0.01 {
        return;
    }
    // Restrained: a smooth dark-red falloff towards the screen corners, never a full-screen tint and never a shape
    // with an edge (the first version drew four flat corner triangles, which read as a pale octagonal mask by day).
    let a = (state.vignette * 150.0) as u8;
    d.vignette(w, h, rgba(60, 6, 4, a), 0.80, NO_CLIP);
}

// ------------------------------------------------------------------------------------------------ status

fn tick_gauge(d: &mut Draw, x: f32, y: f32, w: f32, frac: f32, n: u32, color: Rgba, dim: Rgba) {
    let frac = frac.clamp(0.0, 1.0);
    let gap = 2.0;
    let tw = (w - gap * (n as f32 - 1.0)) / n as f32;
    for i in 0..n {
        let on = (i as f32 + 0.5) / n as f32 <= frac;
        let c = if on { color } else { dim };
        d.rect(x + i as f32 * (tw + gap), y, tw, 4.0, c, NO_CLIP);
    }
}

fn health_shield(d: &mut Draw, font: &Font, player: &PlayerView, _w: f32, h: f32) {
    let x = 24.0;
    let y = h - 58.0;
    let hp_frac = (player.health / player.max_health.max(1.0)).clamp(0.0, 1.0);
    let sh_frac = (player.shield / player.max_shield.max(1.0)).clamp(0.0, 1.0);
    let hp_color = if hp_frac < 0.3 { DANGER } else if hp_frac < 0.6 { WARN } else { GOOD };
    d.text(font, &format!("{:3.0}", player.health.max(0.0)), (x, y), SIZE_L, hp_color, NO_CLIP);
    tick_gauge(d, x + 54.0, y - 16.0, 150.0, hp_frac, 20, hp_color, rgba(60, 60, 60, 90));
    d.text(font, &format!("{:3.0}", player.shield.max(0.0)), (x, y + 24.0), SIZE_M, ACCENT, NO_CLIP);
    tick_gauge(d, x + 44.0, y + 12.0, 150.0, sh_frac, 20, ACCENT, rgba(60, 60, 60, 90));
}

fn ammo(d: &mut Draw, font: &Font, player: &PlayerView, w: f32, h: f32) {
    let x = w - 180.0;
    let y = h - 58.0;
    let wv = &player.weapon;
    let txt = format!("{:>2}/{:<2}", wv.ammo, wv.mag_size);
    d.text(font, &txt, (x, y), SIZE_L, TEXT, NO_CLIP);
    let rx = align_x(font, &format!("{}", wv.reserve), SIZE_M, x, 150.0, HAlign::Right);
    d.text(font, &format!("{}", wv.reserve), (rx, y + 22.0), SIZE_M, TEXT_DIM, NO_CLIP);
    if let WeaponPhase::Reloading(t) = wv.phase {
        d.arc_stroke(w - 26.0, h - 70.0, 12.0, -std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2 + t.clamp(0.0, 1.0) * std::f32::consts::TAU, 2.5, ACCENT, NO_CLIP);
    }
    if let WeaponPhase::Charging(t) = wv.phase {
        tick_gauge(d, w - 160.0, h - 78.0, 130.0, t, 14, WARN, rgba(60, 60, 60, 90));
    }
}

fn weapon_strip(d: &mut Draw, font: &Font, state: &HudState, player: &PlayerView) {
    if state.weapon_strip_t <= 0.0 {
        return;
    }
    let a = (state.weapon_strip_t.min(1.0) * 220.0) as u8;
    let names = [WeaponKind::PulseRifle, WeaponKind::Scattergun, WeaponKind::Launcher, WeaponKind::GravGauntlet, WeaponKind::Fabricator];
    let total_w: f32 = names.iter().map(|n| font.measure(weapon_short(*n), SIZE_M) + 24.0).sum();
    let mut x = 640.0 - total_w * 0.5;
    let y = 640.0;
    for n in names {
        let label = weapon_short(n);
        let lw = font.measure(label, SIZE_M);
        let active = n == player.weapon.kind;
        let color = if active { rgba(ACCENT[0], ACCENT[1], ACCENT[2], a) } else { rgba(TEXT_DIM[0], TEXT_DIM[1], TEXT_DIM[2], a / 2) };
        if active {
            d.rect(x - 6.0, y - 14.0, lw + 12.0, 20.0, rgba(HILITE[0], HILITE[1], HILITE[2], (a as f32 * 0.4) as u8), NO_CLIP);
        }
        d.text(font, label, (x, y), SIZE_M, color, NO_CLIP);
        x += lw + 24.0;
    }
}

fn fabricator_state(d: &mut Draw, font: &Font, hud: &HudView, player: &PlayerView, cx: f32, h: f32) {
    if player.weapon.kind == WeaponKind::Fabricator {
        let label = match hud.fab_item {
            FabItem::Prop(i) => format!("FAB: PROP {i:02}"),
            FabItem::Enemy(k) => format!("FAB: {}", match k {
                kestrel_proto::EnemyKind::Wasp => "WASP",
                kestrel_proto::EnemyKind::Tick => "TICK",
                kestrel_proto::EnemyKind::Sentry => "SENTRY",
            }),
        };
        let x = align_x(font, &label, SIZE_M, cx - 150.0, 300.0, HAlign::Center);
        d.text(font, &label, (x, h - 90.0), SIZE_M, ACCENT, NO_CLIP);
    }
    if player.weapon.kind == WeaponKind::GravGauntlet && player.weapon.held != kestrel_proto::EntityId::NONE {
        let label = "HOLDING";
        let x = align_x(font, label, SIZE_M, cx - 150.0, 300.0, HAlign::Center);
        d.text(font, label, (x, h - 90.0), SIZE_M, ACCENT, NO_CLIP);
    }
}

fn target_health(d: &mut Draw, hud: &HudView, cx: f32, cy: f32) {
    if let Some(f) = hud.target_health {
        let w = 120.0;
        let x = cx - w * 0.5;
        let y = cy - 54.0;
        tick_gauge(d, x, y, w, f, 24, WARN, rgba(60, 60, 60, 110));
    }
}

fn interaction_prompt(d: &mut Draw, font: &Font, snap: &Snapshot, cx: f32, cy: f32) {
    let aimed = snap.entities.iter().any(|e| e.flags & view_flags::AIMED != 0);
    if !aimed {
        return;
    }
    let label = match snap.player.weapon.kind {
        WeaponKind::GravGauntlet => "[LMB] GRAB",
        WeaponKind::Fabricator => "[LMB] PLACE  [RMB] DELETE",
        _ => "[E] USE",
    };
    let x = align_x(font, label, SIZE_S, cx - 120.0, 240.0, HAlign::Center);
    d.text(font, label, (x, cy + 70.0), SIZE_S, TEXT, NO_CLIP);
}

fn top_bar(d: &mut Draw, font: &Font, snap: &Snapshot, time_of_day: f32, w: f32) {
    let txt = format!("{:02.0}:{:02.0}   KILLS {}   MACHINES {}   PROPS {}", time_of_day.floor(), (time_of_day.fract() * 60.0).floor(), snap.hud.kills, snap.hud.enemies_alive, snap.hud.props_alive);
    let x = align_x(font, &txt, SIZE_S, w - 420.0, 400.0, HAlign::Right);
    d.text(font, &txt, (x, 22.0), SIZE_S, TEXT_DIM, NO_CLIP);
}

// ------------------------------------------------------------------------------------------------ overlays

fn panel(d: &mut Draw, x: f32, y: f32, w: f32, h: f32) {
    d.rect(x, y, w, h, PANEL_BG, NO_CLIP);
    d.rounded_rect_outline(x, y, w, h, 4.0, 1.0, PANEL_LINE, NO_CLIP);
}

fn perf_overlay(d: &mut Draw, font: &Font, state: &HudState, perf: Option<&FrameStats>, snap: &Snapshot, x: f32, y: f32) {
    let w = 340.0;
    let rows = perf.map(|p| p.passes.len()).unwrap_or(0) as f32;
    let h = 150.0 + rows * 14.0;
    panel(d, x, y, w, h);
    d.text(font, "PERFORMANCE (F3)", (x + 10.0, y + 18.0), SIZE_S, ACCENT, NO_CLIP);
    // Frame-ms graph.
    let gx = x + 10.0;
    let gy = y + 28.0;
    let gw = w - 20.0;
    let gh = 40.0;
    d.rect(gx, gy, gw, gh, rgba(255, 255, 255, 12), NO_CLIP);
    let hist = &state.frame_ms_history;
    if hist.len() > 1 {
        let max_ms = hist.iter().cloned().fold(1.0f32, f32::max).max(16.6);
        let pts: Vec<(f32, f32)> = hist.iter().enumerate().map(|(i, ms)| (gx + gw * i as f32 / (hist.len() - 1) as f32, gy + gh - (ms / max_ms).min(1.0) * gh)).collect();
        d.polyline(&pts, 1.2, ACCENT, NO_CLIP);
        d.line((gx, gy + gh - (16.6 / max_ms) * gh), (gx + gw, gy + gh - (16.6 / max_ms) * gh), 1.0, rgba(TEXT_DIM[0], TEXT_DIM[1], TEXT_DIM[2], 90), NO_CLIP);
    }
    let mut row_y = gy + gh + 16.0;
    if let Some(p) = perf {
        d.text(font, &format!("cpu {:5.2} ms   gpu {:5.2} ms", p.cpu_ms, p.gpu_ms), (gx, row_y), SIZE_S, TEXT, NO_CLIP);
        row_y += 15.0;
        for pass in &p.passes {
            d.text(font, &format!("{:<14} {:5.2} ms", pass.name, pass.gpu_ms.unwrap_or(pass.cpu_ms)), (gx, row_y), SIZE_S, TEXT_DIM, NO_CLIP);
            row_y += 14.0;
        }
        d.text(font, &format!("draws {:4}  tris {:5.1}k  lights {:2}", p.draw_calls, p.triangles as f32 / 1000.0, p.lights), (gx, row_y), SIZE_S, TEXT_DIM, NO_CLIP);
        row_y += 15.0;
    }
    let s = &snap.stats;
    d.text(font, &format!("sim {:4.2} ms  phys {:4.2} ms  ai {:4.2} ms  bodies {} ({} awake)", s.tick_ms, s.physics_ms, s.enemies_ms, s.bodies, s.awake_bodies), (gx, row_y), SIZE_S, TEXT_DIM, NO_CLIP);
}

const HELP_LINES: &[&str] = &[
    "WASD move    mouse look    Space jump    Shift sprint",
    "Ctrl crouch / slide        LMB fire      RMB alt-fire / aim",
    "R reload     1-5 / wheel weapons         E use / grab",
    "Q spawn menu F flashlight  T time-of-day / sandbox panel",
    "F1 help      F2 free camera              F3 perf overlay",
    "F4 quality preset          F5 / F9 quick save / load",
    "Esc pause",
];
fn help_overlay(d: &mut Draw, font: &Font, w: f32, h: f32) {
    let pw = 460.0;
    let ph = 30.0 + HELP_LINES.len() as f32 * 18.0;
    let x = (w - pw) * 0.5;
    let y = (h - ph) * 0.5;
    panel(d, x, y, pw, ph);
    d.text(font, "CONTROLS (F1)", (x + 14.0, y + 20.0), SIZE_M, ACCENT, NO_CLIP);
    for (i, line) in HELP_LINES.iter().enumerate() {
        d.text(font, line, (x + 14.0, y + 42.0 + i as f32 * 18.0), SIZE_S, TEXT, NO_CLIP);
    }
}

fn menu_list(d: &mut Draw, font: &Font, title: &str, rows: &[(String, String)], cursor: usize, w: f32, h: f32) {
    let pw = 380.0;
    let row_h = 22.0;
    let ph = 36.0 + rows.len() as f32 * row_h;
    let x = w - pw - 24.0;
    let y = (h - ph) * 0.5;
    panel(d, x, y, pw, ph);
    d.text(font, title, (x + 14.0, y + 22.0), SIZE_M, ACCENT, NO_CLIP);
    for (i, (label, value)) in rows.iter().enumerate() {
        let ry = y + 36.0 + i as f32 * row_h;
        if i == cursor {
            d.rect(x + 6.0, ry - 2.0, pw - 12.0, row_h - 2.0, HILITE, clip_rect(x, y, pw, ph));
            d.line((x + 6.0, ry + row_h * 0.5 - 2.0), (x + 12.0, ry + row_h * 0.5 - 2.0), 2.0, ACCENT, NO_CLIP);
        }
        let color = if i == cursor { TEXT } else { TEXT_DIM };
        d.text(font, label, (x + 20.0, ry + 14.0), SIZE_S, color, NO_CLIP);
        if !value.is_empty() {
            let vx = align_x(font, value, SIZE_S, x + 20.0, pw - 40.0, HAlign::Right);
            d.text(font, value, (vx, ry + 14.0), SIZE_S, color, NO_CLIP);
        }
    }
}

fn spawn_menu(d: &mut Draw, font: &Font, catalog: &Catalog, cursor: usize, w: f32, h: f32) {
    let n = menu::spawn_row_count(catalog);
    let rows: Vec<(String, String)> = (0..n).map(|r| (menu::spawn_row_label(r, catalog), String::new())).collect();
    menu_list(d, font, "FABRICATOR (Q)", &rows, cursor.min(n.saturating_sub(1)), w, h);
}

fn sandbox_panel(d: &mut Draw, font: &Font, hud: &HudView, ctx: &HudCtx, cursor: usize, w: f32, h: f32) {
    let n = menu::sandbox_row_count();
    let rows: Vec<(String, String)> = (0..n).map(|r| (menu::sandbox_row_label(r).to_string(), menu::sandbox_row_value(r, hud, ctx.time_of_day, ctx.day_rate, ctx.time_scale))).collect();
    menu_list(d, font, "SANDBOX (T)", &rows, cursor.min(n.saturating_sub(1)), w, h);
}

fn pause_screen(d: &mut Draw, font: &Font, w: f32, h: f32) {
    d.rect(0.0, 0.0, w, h, rgba(5, 7, 9, 150), NO_CLIP);
    let label = "PAUSED";
    let x = align_x(font, label, 32.0, 0.0, w, HAlign::Center);
    d.text(font, label, (x, h * 0.42), 32.0, TEXT, NO_CLIP);
    let hint = "Esc resume    F1 controls";
    let hx = align_x(font, hint, SIZE_S, 0.0, w, HAlign::Center);
    d.text(font, hint, (hx, h * 0.42 + 30.0), SIZE_S, TEXT_DIM, NO_CLIP);
}
