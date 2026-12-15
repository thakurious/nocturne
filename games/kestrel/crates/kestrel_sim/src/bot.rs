//! Scripted bot player for headless soaks. It walks the nav grid between patrol points and points of interest,
//! looks around, jumps, slides and crouches, and in turn exercises every weapon, the Gauntlet, the Fabricator,
//! spawns machines and fights them, and flips sandbox options. It reads the world directly (it lives in the
//! sim crate) and produces ordinary `PlayerInput` + `SandboxCmd`, so everything goes through the real tick.

use crate::core::*;
use crate::world::World;
use glam::{Vec2, Vec3};
use kestrel_proto::*;
use nocturne_core::Rng;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Wander { sprint: bool },
    Rifle,
    Scatter,
    Launcher,
    Gauntlet,
    Fab,
    Sandbox,
    Machines,
}

const SCRIPT: [(Act, u32); 10] = [
    (Act::Wander { sprint: false }, 300),
    (Act::Rifle, 240),
    (Act::Scatter, 180),
    (Act::Wander { sprint: true }, 240),
    (Act::Launcher, 300),
    (Act::Gauntlet, 330),
    (Act::Fab, 300),
    (Act::Sandbox, 240),
    (Act::Machines, 600),
    (Act::Wander { sprint: true }, 240),
];

pub struct Bot {
    rng: Rng,
    t: u64,
    act_i: usize,
    act_t: u32,
    held_prev: u32,
    goal: Option<Vec3>,
    path: Vec<Vec3>,
    path_i: usize,
    stuck_ref: Vec3,
    stuck_t: u32,
    pub cycles: u32,
}

impl Bot {
    pub fn new(seed: u64) -> Self {
        Self { rng: Rng::new(seed ^ 0xB07), t: 0, act_i: 0, act_t: 0, held_prev: 0, goal: None, path: Vec::new(), path_i: 0, stuck_ref: Vec3::ZERO, stuck_t: 0, cycles: 0 }
    }

    fn pick_goal(&mut self, w: &World) {
        let lv = &w.core.lv;
        let n = lv.patrol.len() + lv.pois.len();
        if n == 0 {
            self.goal = None;
            return;
        }
        let i = self.rng.index(n);
        let g = if i < lv.patrol.len() { lv.patrol[i] } else { lv.pois[i - lv.patrol.len()].1 };
        let feet = w.core.feet_pos();
        self.path.clear();
        self.path_i = 0;
        if w.core.nav.find_path(feet, g, &mut self.path) && self.path.len() >= 2 {
            self.goal = Some(g);
        } else {
            self.goal = None;
        }
    }

    /// (yaw delta, pitch delta) to look at `p`, rate-limited per tick.
    fn look_at(w: &World, p: Vec3, rate: f32) -> Vec2 {
        let eye = w.core.eye_pos();
        let d = (p - eye).normalize_or_zero();
        if d == Vec3::ZERO {
            return Vec2::ZERO;
        }
        let ty = d.x.atan2(-d.z);
        let tp = d.y.clamp(-1.0, 1.0).asin();
        let mut dy = ty - w.core.player.yaw;
        while dy > std::f32::consts::PI {
            dy -= std::f32::consts::TAU;
        }
        while dy < -std::f32::consts::PI {
            dy += std::f32::consts::TAU;
        }
        let dp = tp - w.core.player.pitch;
        Vec2::new(dy.clamp(-rate, rate), dp.clamp(-rate, rate))
    }

    fn nearest_target(&self, w: &World) -> Option<Vec3> {
        let eye = w.core.eye_pos();
        let mut best: Option<(f32, Vec3)> = None;
        let mut vols = Vec::new();
        w.enemies.volumes(&mut vols);
        for v in &vols {
            let d = (v.center - eye).length();
            if best.map_or(true, |(bd, _)| d < bd) {
                best = Some((d, v.center));
            }
        }
        if best.is_none() {
            for (_, e) in w.core.ents.iter() {
                if let crate::ents::EntKind::Prop { .. } = e.kind {
                    if let Some(b) = w.core.phys.body(e.body) {
                        let d = (b.pos - eye).length();
                        if d > 3.0 && d < 40.0 && best.map_or(true, |(bd, _)| d < bd) {
                            best = Some((d, b.pos));
                        }
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    }

    pub fn step(&mut self, w: &World) -> (PlayerInput, Vec<SandboxCmd>) {
        self.t += 1;
        let (act, dur) = SCRIPT[self.act_i];
        if self.act_t >= dur {
            self.act_i = (self.act_i + 1) % SCRIPT.len();
            if self.act_i == 0 {
                self.cycles += 1;
            }
            self.act_t = 0;
        }
        let (act, _dur) = if self.act_t == 0 { SCRIPT[self.act_i] } else { (act, dur) };
        let first = self.act_t == 0;
        let t = self.act_t;
        self.act_t += 1;

        let c = &w.core;
        let eye = c.eye_pos();
        let fwd_flat = Vec3::new(c.player.yaw.sin(), 0.0, -c.player.yaw.cos());
        let mut held = 0u32;
        let mut mv = Vec2::ZERO;
        let mut look = Vec2::ZERO;
        let mut cmds: Vec<SandboxCmd> = Vec::new();
        let mut select: Option<WeaponKind> = None;
        let feet = c.feet_pos();
        let ground_ahead = |d: f32| {
            let p = feet + fwd_flat * d;
            Vec3::new(p.x, c.ground_h(p.x, p.z) + 0.3, p.z)
        };

        if !c.player.alive {
            return (self.finish(held, mv, look, None), cmds);
        }
        if first && matches!(act, Act::Rifle | Act::Scatter | Act::Machines) {
            // a target to shoot at ten metres ahead
            let at = ground_ahead(9.0) + Vec3::Y * 0.4;
            cmds.push(SandboxCmd::SpawnProp { kind: (self.rng.index(c.lv.props.len().max(1))) as u16, at: Some(at) });
        }

        match act {
            Act::Wander { sprint } => {
                let (m, l, h) = self.walk(w, sprint);
                mv = m;
                look = l;
                held |= h;
                // look up and around now and then
                if (t / 40) % 4 == 3 {
                    look.y += ((t as f32) * 0.2).sin() * 0.01;
                }
            }
            Act::Rifle => {
                if first {
                    select = Some(WeaponKind::PulseRifle);
                }
                if let Some(p) = self.nearest_target(w) {
                    look = Self::look_at(w, p, 0.05);
                }
                if t > 40 && (t / 30) % 2 == 0 {
                    held |= Buttons::FIRE;
                }
                if (t / 60) % 2 == 1 {
                    held |= Buttons::ALT_FIRE;
                }
                if t == 150 {
                    held |= Buttons::RELOAD;
                }
                mv = Vec2::new(((t / 45) % 3) as f32 - 1.0, 0.0) * 0.6;
            }
            Act::Scatter => {
                if first {
                    select = Some(WeaponKind::Scattergun);
                }
                if let Some(p) = self.nearest_target(w) {
                    look = Self::look_at(w, p, 0.05);
                }
                if t > 40 && t % 55 == 0 {
                    held |= Buttons::FIRE;
                }
            }
            Act::Launcher => {
                if first {
                    select = Some(WeaponKind::Launcher);
                }
                look = Self::look_at(w, ground_ahead(14.0), 0.04);
                if t == 50 || t == 130 {
                    held |= Buttons::FIRE;
                }
                if t == 190 {
                    held |= Buttons::ALT_FIRE;
                }
            }
            Act::Gauntlet => {
                if first {
                    select = Some(WeaponKind::GravGauntlet);
                }
                let spot = eye + Vec3::new(c.player.yaw.sin(), 0.0, -c.player.yaw.cos()) * 3.5 - Vec3::Y * 0.4;
                if t == 5 {
                    cmds.push(SandboxCmd::SpawnProp { kind: 0, at: Some(spot) });
                }
                if t < 60 {
                    look = Self::look_at(w, spot, 0.05);
                }
                if t == 60 {
                    held |= Buttons::FIRE; // grab
                }
                if (62..200).contains(&t) {
                    look = Vec2::new(((t as f32) * 0.07).sin() * 0.012, ((t as f32) * 0.05).cos() * 0.004);
                    mv = Vec2::new(0.0, ((t as f32) * 0.03).sin() * 0.5);
                }
                if t == 200 {
                    held |= Buttons::FIRE; // throw
                }
                if t == 260 {
                    held |= Buttons::ALT_FIRE; // shockwave
                }
            }
            Act::Fab => {
                if first {
                    select = Some(WeaponKind::Fabricator);
                }
                if t == 5 {
                    let k = self.rng.index(c.lv.props.len().max(1)) as u16;
                    cmds.push(SandboxCmd::SelectFabItem(FabItem::Prop(k)));
                }
                look = Self::look_at(w, ground_ahead(7.0), 0.05);
                if t == 30 || t == 60 || t == 90 {
                    held |= Buttons::FIRE;
                }
                if t == 120 {
                    held |= Buttons::USE; // freeze whatever is aimed at
                }
                if t == 160 {
                    held |= Buttons::ALT_FIRE; // delete it
                }
                if t == 200 {
                    cmds.push(SandboxCmd::SelectFabItem(FabItem::Enemy(EnemyKind::Wasp)));
                }
                if t == 215 {
                    held |= Buttons::FIRE;
                }
                if t == 260 {
                    cmds.push(SandboxCmd::ClearEnemies);
                }
            }
            Act::Sandbox => {
                match t {
                    1 => cmds.push(SandboxCmd::SetTimeOfDay(self.rng.range(0.0, 24.0))),
                    20 => cmds.push(SandboxCmd::SetDayRate(2.0)),
                    60 => cmds.push(SandboxCmd::SetTimeScale(0.4)),
                    120 => cmds.push(SandboxCmd::SetTimeScale(1.0)),
                    130 => cmds.push(SandboxCmd::SetDayRate(0.0)),
                    140 => cmds.push(SandboxCmd::SetInfiniteAmmo(true)),
                    150 => cmds.push(SandboxCmd::SetEnemiesPassive(true)),
                    170 => cmds.push(SandboxCmd::SetEnemiesPassive(false)),
                    180 => cmds.push(SandboxCmd::SetInfiniteAmmo(false)),
                    200 => cmds.push(SandboxCmd::SetTimeOfDay(17.5)),
                    210 => cmds.push(SandboxCmd::SpawnProp { kind: 3, at: None }),
                    215 => cmds.push(SandboxCmd::SpawnProp { kind: 2, at: None }),
                    235 => cmds.push(SandboxCmd::FreezeAimed),
                    _ => {}
                }
                if t == 100 {
                    held |= Buttons::FLASHLIGHT;
                }
                let (m, l, h) = self.walk(w, false);
                mv = m;
                look = l;
                held |= h;
            }
            Act::Machines => {
                if first {
                    select = Some(WeaponKind::PulseRifle);
                }
                if t == 5 || t == 25 || t == 45 {
                    let kind = [EnemyKind::Wasp, EnemyKind::Tick, EnemyKind::Sentry][((t / 20) % 3) as usize];
                    let ang = self.rng.range(-0.8, 0.8);
                    let d = Vec3::new((c.player.yaw + ang).sin(), 0.0, -(c.player.yaw + ang).cos()) * 14.0;
                    let at = feet + d + Vec3::Y * if kind == EnemyKind::Wasp { 4.0 } else { 0.5 };
                    cmds.push(SandboxCmd::SpawnEnemy { kind, at: Some(at) });
                }
                if let Some(p) = self.nearest_target(w) {
                    look = Self::look_at(w, p, 0.06);
                }
                if t > 70 && (t / 25) % 3 != 2 {
                    held |= Buttons::FIRE;
                }
                if t > 70 && t % 140 == 0 {
                    select = Some(WeaponKind::Launcher);
                }
                if t > 70 && t % 140 == 20 {
                    select = Some(WeaponKind::PulseRifle);
                }
                mv = Vec2::new((((t / 35) % 2) as f32 * 2.0 - 1.0) * 0.8, if (t / 90) % 2 == 0 { -0.4 } else { 0.4 });
                if t % 100 == 50 {
                    held |= Buttons::JUMP;
                }
                if t == 560 {
                    cmds.push(SandboxCmd::ClearEnemies);
                }
                if t == 20 {
                    cmds.push(SandboxCmd::SetEnemiesPassive(false));
                }
            }
        }
        (self.finish(held, mv, look, select), cmds)
    }

    fn finish(&mut self, held: u32, mv: Vec2, look: Vec2, select: Option<WeaponKind>) -> PlayerInput {
        let pressed = held & !self.held_prev;
        self.held_prev = held;
        PlayerInput { move_axis: mv, look_delta: look, held: Buttons(held), pressed: Buttons(pressed), select_weapon: select, weapon_scroll: 0 }
    }

    /// Follow the current nav path; returns (move axis, look delta, extra buttons).
    fn walk(&mut self, w: &World, sprint: bool) -> (Vec2, Vec2, u32) {
        let c = &w.core;
        let feet = c.feet_pos();
        let mut held = 0u32;
        if self.goal.is_none() || self.path_i >= self.path.len() {
            self.pick_goal(w);
        }
        // stuck detection every 1.5 s
        self.stuck_t += 1;
        if self.stuck_t >= 90 {
            if (feet - self.stuck_ref).length() < 0.5 {
                held |= Buttons::JUMP;
                self.goal = None;
            }
            self.stuck_ref = feet;
            self.stuck_t = 0;
        }
        let Some(_) = self.goal else {
            // no path: turn on the spot and try again later
            return (Vec2::ZERO, Vec2::new(0.03, 0.0), held);
        };
        while self.path_i < self.path.len() && (Vec3::new(self.path[self.path_i].x, 0.0, self.path[self.path_i].z) - Vec3::new(feet.x, 0.0, feet.z)).length() < 1.4 {
            self.path_i += 1;
        }
        if self.path_i >= self.path.len() {
            self.goal = None;
            return (Vec2::ZERO, Vec2::ZERO, held);
        }
        let wp = self.path[self.path_i];
        let look = Self::look_at(w, Vec3::new(wp.x, c.eye_pos().y, wp.z), 0.07);
        let yaw_err = look.x.abs();
        let mv = if yaw_err > 0.5 { Vec2::new(0.0, 0.2) } else { Vec2::new(0.0, 1.0) };
        if sprint && yaw_err < 0.2 {
            held |= Buttons::SPRINT;
        }
        // jumps and slides at intervals
        let k = self.t % 220;
        if k == 100 {
            held |= Buttons::JUMP;
        }
        if sprint && (130..175).contains(&k) {
            held |= Buttons::CROUCH;
        }
        (mv, Vec2::new(look.x, look.y * 0.0 + ((self.t as f32) * 0.05).sin() * 0.002), held)
    }
}

#[allow(dead_code)]
fn _u(_: &Core) {}
