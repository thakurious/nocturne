//! The player: first-person kinematic capsule movement, crouch/slide, jump forgiveness, landing, health and shield.
//!
//! Guides used: Blueprint Bin "character-controller" (Rapier: skin gap, autostep, snap, push; implemented in
//! nocturne_physics::CharacterController which this file drives), "game-feel" (Celeste: independent support/press
//! timestamps, release clamp). Numbers come from docs/references/physics-movement.md section 4 (Source/Quake
//! friction and accelerate, apex hang, jump cut) and gameplay-ai-feel-level.md 4.3 (shield, fall damage).

use crate::core::Core;
use crate::util::*;
use glam::{Vec2, Vec3};
use kestrel_proto::*;
use nocturne_core::SurfaceKind;

pub const RADIUS: f32 = 0.35;
pub const HALF_STAND: f32 = 0.55;
pub const HALF_CROUCH: f32 = 0.20;
pub const EYE_STAND: f32 = 1.62;
pub const EYE_CROUCH: f32 = 0.95;

pub const RUN_SPEED: f32 = 6.0;
pub const SPRINT_SPEED: f32 = 7.6;
pub const CROUCH_SPEED: f32 = 2.3;
pub const GROUND_ACCEL: f32 = 8.0;
pub const GROUND_FRICTION: f32 = 5.0;
pub const STOP_SPEED: f32 = 1.9;
pub const AIR_ACCEL: f32 = 12.0;
pub const AIR_WISH_CAP: f32 = 1.6;
pub const AIR_SOFT_CAP: f32 = 11.0;
pub const GRAVITY_UP: f32 = 13.75;
pub const GRAVITY_DOWN: f32 = 19.25;
pub const JUMP_SPEED: f32 = 5.5;
pub const COYOTE: f32 = 0.10;
pub const JUMP_BUFFER: f32 = 0.12;
pub const SLIDE_MIN_SPEED: f32 = 5.5;
pub const SLIDE_BOOST: f32 = 1.5;
pub const SLIDE_MAX_SPEED: f32 = 9.0;
pub const SLIDE_FRICTION: f32 = 1.0;
pub const SLIDE_END_SPEED: f32 = 3.0;
pub const SLIDE_COOLDOWN: f32 = 0.4;
pub const MAX_HEALTH: f32 = 100.0;
pub const MAX_SHIELD: f32 = 50.0;
pub const SHIELD_DELAY: f32 = 4.0;
pub const SHIELD_RATE: f32 = 25.0;
pub const RESPAWN_DELAY: f32 = 1.5;

#[derive(Clone, Debug)]
pub struct Player {
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Recoil / impact punch added to the aim (pitch, yaw), radians, plus its velocity. Recovers on its own.
    pub punch: Vec2,
    pub punch_vel: Vec2,
    pub crouched: bool,
    /// 0 standing .. 1 crouched, eased (drives the eye only).
    pub crouch: f32,
    pub sliding: bool,
    pub slide_cd: f32,
    pub slide_air: f32,
    pub slide_buf: f32,
    pub sprinting: bool,
    pub coyote: f32,
    pub jump_buf: f32,
    pub jumped: bool,
    pub air_peak_y: f32,
    pub health: f32,
    pub shield: f32,
    pub since_damage: f32,
    pub recharging: bool,
    pub alive: bool,
    pub dead_time: f32,
    pub flashlight: bool,
    pub stride: f32,
    pub step_accum: f32,
    /// Smoothed feet height used for the eye (stair smoothing).
    pub eye_feet_y: f32,
    /// Landing dip of the eye (m) and its velocity.
    pub dip: f32,
    pub dip_vel: f32,
    pub prev_eye: Vec3,
    pub prev_yaw: f32,
    pub prev_pitch: f32,
    pub suppress_friction: bool,
}

impl Player {
    pub fn new(yaw: f32) -> Self {
        Self {
            vel: Vec3::ZERO,
            yaw,
            pitch: 0.0,
            punch: Vec2::ZERO,
            punch_vel: Vec2::ZERO,
            crouched: false,
            crouch: 0.0,
            sliding: false,
            slide_cd: 0.0,
            slide_air: 0.0,
            slide_buf: 0.0,
            sprinting: false,
            coyote: 0.0,
            jump_buf: 0.0,
            jumped: false,
            air_peak_y: 0.0,
            health: MAX_HEALTH,
            shield: MAX_SHIELD,
            since_damage: 99.0,
            recharging: false,
            alive: true,
            dead_time: 0.0,
            flashlight: false,
            stride: 0.0,
            step_accum: 0.0,
            eye_feet_y: 0.0,
            dip: 0.0,
            dip_vel: 0.0,
            prev_eye: Vec3::ZERO,
            prev_yaw: yaw,
            prev_pitch: 0.0,
            suppress_friction: false,
        }
    }
    /// View angles including recoil punch.
    pub fn view_yaw(&self) -> f32 {
        self.yaw + self.punch.y
    }
    pub fn view_pitch(&self) -> f32 {
        (self.pitch + self.punch.x).clamp(-1.5533, 1.5533)
    }
}

fn accelerate(vel: &mut Vec3, wishdir: Vec3, wishspeed: f32, accel: f32, dt: f32) {
    let cur = vel.dot(wishdir);
    let add = wishspeed - cur;
    if add <= 0.0 {
        return;
    }
    let a = (accel * dt * wishspeed).min(add);
    *vel += wishdir * a;
}

fn fall_damage(drop_m: f32) -> f32 {
    // 0 below 3 m, 20 at 5 m, 100 at 15 m, linear between (gameplay-ai-feel-level.md 4.3)
    if drop_m <= 3.0 {
        0.0
    } else if drop_m <= 5.0 {
        (drop_m - 3.0) * 10.0
    } else {
        (20.0 + (drop_m - 5.0) * 8.0).min(100.0)
    }
}

impl Core {
    pub fn feet_pos(&self) -> Vec3 {
        let hh = if self.player.crouched { HALF_CROUCH } else { HALF_STAND };
        self.cs.pos - Vec3::Y * (hh + RADIUS)
    }
    pub fn capsule_half(&self) -> f32 {
        self.ctrl.half_height
    }
    pub fn eye_height(&self) -> f32 {
        EYE_STAND + (EYE_CROUCH - EYE_STAND) * self.player.crouch
    }
    pub fn eye_pos(&self) -> Vec3 {
        let p = &self.player;
        Vec3::new(self.cs.pos.x, p.eye_feet_y + self.eye_height() + p.dip, self.cs.pos.z)
    }
    pub fn view_dir(&self) -> Vec3 {
        dir_from_angles(self.player.view_yaw(), self.player.view_pitch())
    }
    pub fn player_speed_h(&self) -> f32 {
        Vec2::new(self.player.vel.x, self.player.vel.z).length()
    }

    pub fn place_player(&mut self, feet: Vec3, yaw: f32) {
        self.player.crouched = false;
        self.player.crouch = 0.0;
        self.ctrl.half_height = HALF_STAND;
        self.cs = nocturne_physics::CharacterState::new(feet + Vec3::Y * (HALF_STAND + RADIUS + 0.02));
        self.player.vel = Vec3::ZERO;
        self.player.yaw = yaw;
        self.player.pitch = 0.0;
        self.player.punch = Vec2::ZERO;
        self.player.punch_vel = Vec2::ZERO;
        self.player.sliding = false;
        self.player.jumped = false;
        self.player.coyote = 0.0;
        // settle onto the ground so the first tick starts grounded
        let mut cs = self.cs;
        self.ctrl.move_and_slide(&mut self.phys, &mut cs, Vec3::new(0.0, -0.6, 0.0), 1.0 / 60.0);
        self.cs = cs;
        let f = self.feet_pos();
        self.player.eye_feet_y = f.y;
        self.player.air_peak_y = f.y;
        self.player.dip = 0.0;
        self.player.dip_vel = 0.0;
        self.player.prev_eye = self.eye_pos();
        self.player.prev_yaw = yaw;
        self.player.prev_pitch = 0.0;
    }

    pub fn respawn_player(&mut self) {
        let (spawn, yaw) = (self.lv.spawn, self.lv.spawn_yaw);
        let was_flash = self.player.flashlight;
        self.player = Player::new(yaw);
        self.player.flashlight = was_flash;
        self.place_player(spawn, yaw);
        self.weapons_refill();
        self.ev.push(GameEvent::PlayerRespawned { pos: spawn });
    }

    pub fn hurt_player(&mut self, amount: f32, from: Vec3, bypass_shield: bool) {
        if self.god || !self.player.alive || !(amount > 0.0) {
            return;
        }
        let p = &mut self.player;
        p.since_damage = 0.0;
        p.recharging = false;
        let mut take = 0.0;
        let mut broke = false;
        if !bypass_shield && p.shield > 0.0 {
            take = p.shield.min(amount);
            p.shield -= take;
            broke = p.shield <= 0.0;
        }
        p.health -= amount - take;
        self.stats.damage_taken += amount;
        self.ev.push(GameEvent::PlayerHurt { amount, from, shield_broke: broke });
        // flinch: punch the view away from the attacker (no control loss)
        let eye = self.eye_pos();
        let to = from - eye;
        let flat = Vec2::new(to.x, to.z);
        let k = (amount * 0.0022).clamp(0.015, 0.10);
        let yaw_dir = if flat.length() > 0.1 {
            // attacker on the right => the view is shoved left (negative yaw), and vice versa
            let yaw = self.player.view_yaw();
            let right = Vec2::new(yaw.cos(), yaw.sin());
            -flat.normalize().dot(right)
        } else {
            0.0
        };
        self.player.punch_vel += Vec2::new(k * 4.0, yaw_dir * k * 6.0);
        if self.player.health <= 0.0 {
            self.player.health = 0.0;
            self.kill_player();
        }
    }

    fn kill_player(&mut self) {
        if !self.player.alive {
            return;
        }
        self.player.alive = false;
        self.player.dead_time = 0.0;
        self.player.sliding = false;
        self.stats.deaths += 1;
        self.release_held(false);
        self.ev.push(GameEvent::PlayerDied);
        if self.player.crouched {
            // stay crouched capsule; fine
        }
    }

    pub(crate) fn step_player_dead(&mut self, dt: f32) {
        self.player.dead_time += dt;
        // slump: the eye sinks, horizontal momentum bleeds off
        self.player.crouch = (self.player.crouch + dt * 3.0).min(1.0);
        self.player.vel.x *= (1.0 - 4.0 * dt).max(0.0);
        self.player.vel.z *= (1.0 - 4.0 * dt).max(0.0);
        self.player.vel.y -= GRAVITY_DOWN * dt;
        let mut cs = self.cs;
        let d = self.player.vel * dt;
        self.ctrl.move_and_slide(&mut self.phys, &mut cs, d, dt);
        self.cs = cs;
        if cs.grounded && self.player.vel.y < 0.0 {
            self.player.vel.y = 0.0;
        }
        self.player.eye_feet_y = self.feet_pos().y;
        self.player.prev_eye = self.eye_pos();
        spring_cd(&mut self.player.punch.x, &mut self.player.punch_vel.x, 0.0, 0.2, dt);
        spring_cd(&mut self.player.punch.y, &mut self.player.punch_vel.y, 0.0, 0.2, dt);
        if self.player.dead_time >= RESPAWN_DELAY {
            self.respawn_player();
        }
    }

    /// Move the player one tick. `dt` is the scaled sim step.
    pub(crate) fn step_player(&mut self, inp: &PlayerInput, dt: f32) {
        {
            let eye = self.eye_pos();
            let p = &mut self.player;
            p.prev_eye = eye;
        }
        self.player.prev_yaw = self.player.view_yaw();
        self.player.prev_pitch = self.player.view_pitch();

        // ---- look and flashlight
        self.player.yaw += inp.look_delta.x;
        self.player.pitch = (self.player.pitch + inp.look_delta.y).clamp(-1.5359, 1.5359);
        if inp.pressed.has(Buttons::FLASHLIGHT) {
            self.player.flashlight = !self.player.flashlight;
        }
        // punch recovery: slower while the trigger is held so a burst climbs, then it snaps back
        let hl = self.punch_halflife(inp);
        {
            let p = &mut self.player;
            spring_cd(&mut p.punch.x, &mut p.punch_vel.x, 0.0, hl, dt);
            spring_cd(&mut p.punch.y, &mut p.punch_vel.y, 0.0, hl, dt);
            spring_cd(&mut p.dip, &mut p.dip_vel, 0.0, 0.09, dt);
        }

        let grounded0 = self.cs.grounded;
        let yaw = self.player.yaw;
        let fwd = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
        let right = Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let mut axis = inp.move_axis;
        if axis.length() > 1.0 {
            axis = axis.normalize();
        }
        let wish3 = fwd * axis.y + right * axis.x;
        let wish_mag = wish3.length().min(1.0);
        let wishdir = if wish_mag > 1e-4 { wish3 / wish_mag } else { Vec3::ZERO };

        // ---- timers
        {
            let p = &mut self.player;
            if inp.pressed.has(Buttons::JUMP) {
                p.jump_buf = JUMP_BUFFER;
            } else {
                p.jump_buf = (p.jump_buf - dt).max(0.0);
            }
            if inp.pressed.has(Buttons::CROUCH) {
                p.slide_buf = 0.3;
            } else {
                p.slide_buf = (p.slide_buf - dt).max(0.0);
            }
            p.slide_cd = (p.slide_cd - dt).max(0.0);
            if grounded0 {
                p.coyote = 0.0;
            } else {
                p.coyote += dt;
            }
        }

        // ---- stance: crouch / slide
        let hspeed = self.player_speed_h();
        let aiming = self.weapons.aim > 0.5;
        let fire_held = inp.held.has(Buttons::FIRE);
        let sprint_wanted = inp.held.has(Buttons::SPRINT) && axis.y > 0.1 && !fire_held && !aiming && !self.player.crouched && !self.player.sliding;
        self.player.sprinting = sprint_wanted;

        let want_slide_start = !self.player.sliding
            && grounded0
            && self.player.slide_cd <= 0.0
            && inp.held.has(Buttons::CROUCH)
            && self.player.slide_buf > 0.0
            && hspeed >= SLIDE_MIN_SPEED
            && self.player.jump_buf <= 0.0;
        if want_slide_start {
            let dir = Vec3::new(self.player.vel.x, 0.0, self.player.vel.z).normalize_or_zero();
            let sp = (hspeed + SLIDE_BOOST).min(SLIDE_MAX_SPEED);
            self.player.vel.x = dir.x * sp;
            self.player.vel.z = dir.z * sp;
            self.player.sliding = true;
            self.player.slide_air = 0.0;
            self.player.slide_buf = 0.0;
            let surf = self.cs.ground_surface;
            let pos = self.feet_pos();
            self.ev.push(GameEvent::SlideStart { pos, surface: surf });
            self.noise(pos, 9.0, true);
        }
        let want_crouch = inp.held.has(Buttons::CROUCH) || self.player.sliding;
        self.apply_stance(want_crouch);

        // ---- horizontal velocity
        let mut vel = self.player.vel;
        let mut vh = Vec3::new(vel.x, 0.0, vel.z);
        let jump_ready = self.player.jump_buf > 0.0 && ((grounded0) || (self.player.coyote < COYOTE && !self.player.jumped));
        if self.player.sliding {
            let speed = vh.length();
            // friction (exponential drag) and slope influence along the ground plane
            let drop = speed * SLIDE_FRICTION * dt;
            if speed > 1e-4 {
                vh *= ((speed - drop).max(0.0)) / speed;
            }
            if grounded0 {
                let n = self.cs.ground_normal;
                let g = Vec3::new(0.0, -9.81, 0.0);
                let along = g - n * n.dot(g);
                vh.x += along.x * dt * 1.3;
                vh.z += along.z * dt * 1.3;
                // weak steering: rotate the velocity at most 15 deg/s towards the wish direction
                if wish_mag > 0.1 {
                    let cur = vh.normalize_or_zero();
                    if cur != Vec3::ZERO {
                        let cross_y = cur.x * wishdir.z - cur.z * wishdir.x;
                        let dot = cur.dot(wishdir).clamp(-1.0, 1.0);
                        let ang = cross_y.atan2(dot);
                        let max = 15f32.to_radians() * dt;
                        let rot = ang.clamp(-max, max);
                        let (s, c) = rot.sin_cos();
                        vh = Vec3::new(vh.x * c + vh.z * s, 0.0, -vh.x * s + vh.z * c);
                    }
                }
                self.player.slide_air = 0.0;
            } else {
                self.player.slide_air += dt;
            }
            let sp = vh.length();
            let end = sp < SLIDE_END_SPEED
                || jump_ready
                || self.player.slide_air > 0.25
                || (!inp.held.has(Buttons::CROUCH));
            if end {
                self.player.sliding = false;
                self.player.slide_cd = SLIDE_COOLDOWN;
                self.ev.push(GameEvent::SlideEnd);
            }
        } else if grounded0 {
            // friction first (skipped on a landing-jump tick: one-frame bunny-hop window)
            let speed = vh.length();
            if speed > 0.02 && !(jump_ready && self.player.suppress_friction) {
                let control = speed.max(STOP_SPEED);
                let drop = control * GROUND_FRICTION * dt;
                vh *= ((speed - drop).max(0.0)) / speed;
            } else if speed <= 0.02 {
                vh = Vec3::ZERO;
            }
            let mut top = if self.player.crouched {
                CROUCH_SPEED
            } else if self.player.sprinting {
                SPRINT_SPEED
            } else {
                RUN_SPEED
            };
            top *= self.weapons.move_factor();
            if wish_mag > 1e-4 {
                accelerate(&mut vh, wishdir, top * wish_mag, GROUND_ACCEL, dt);
            }
        } else {
            // air: Source-style capped accelerate, then a soft horizontal speed cap
            if wish_mag > 1e-4 {
                let cap = (RUN_SPEED * wish_mag).min(AIR_WISH_CAP);
                let cur = vh.dot(wishdir);
                let add = cap - cur;
                if add > 0.0 {
                    let a = (AIR_ACCEL * dt * RUN_SPEED * wish_mag).min(add);
                    vh += wishdir * a;
                }
            }
            let sp = vh.length();
            if sp > AIR_SOFT_CAP {
                vh *= (AIR_SOFT_CAP + (sp - AIR_SOFT_CAP) * (-1.2 * dt).exp()) / sp;
            }
        }
        vel.x = vh.x;
        vel.z = vh.z;

        // ---- jump and gravity (half-step gravity: apex height independent of the tick length)
        self.player.suppress_friction = false;
        let mut jumped_now = false;
        if jump_ready && !(self.player.crouched && !self.player.sliding && !self.can_stand_here()) {
            if self.player.crouched && !inp.held.has(Buttons::CROUCH) {
                // fallthrough: uncrouch happens via apply_stance next tick
            }
            vel.y = JUMP_SPEED;
            if let Some(gb) = self.cs.ground_body {
                if let Some(b) = self.phys.body(gb) {
                    let bv = b.linvel;
                    vel.x += bv.x * 0.8;
                    vel.z += bv.z * 0.8;
                    vel.y += bv.y.max(0.0);
                }
            }
            self.player.jump_buf = 0.0;
            self.player.jumped = true;
            self.cs.grounded = false;
            self.cs.ground_body = None;
            jumped_now = true;
            let pos = self.feet_pos();
            self.ev.push(GameEvent::Jump { pos });
            self.noise(pos, 8.0, true);
        }
        let grounded = self.cs.grounded && !jumped_now;
        let g = if vel.y > 0.0 {
            if !inp.held.has(Buttons::JUMP) {
                GRAVITY_UP * 2.5
            } else if vel.y < 1.0 {
                GRAVITY_UP * 0.5
            } else {
                GRAVITY_UP
            }
        } else {
            GRAVITY_DOWN
        };
        if grounded {
            vel.y = vel.y.min(0.0).max(-0.5);
        } else {
            vel.y -= g * dt * 0.5;
        }

        // ---- move
        let before = self.cs.pos;
        let desired = vel * dt;
        let mut cs = self.cs;
        let was_air = !grounded0;
        self.ctrl.move_and_slide(&mut self.phys, &mut cs, desired, dt);
        self.cs = cs;
        // invisible wall at the edge of the world
        {
            let (mn, mx) = (self.lv.bounds_min + glam::Vec2::splat(0.6), self.lv.bounds_max - glam::Vec2::splat(0.6));
            let c = &mut self.cs;
            if c.pos.x < mn.x || c.pos.x > mx.x {
                c.pos.x = c.pos.x.clamp(mn.x, mx.x);
                vel.x = 0.0;
            }
            if c.pos.z < mn.y || c.pos.z > mx.y {
                c.pos.z = c.pos.z.clamp(mn.y, mx.y);
                vel.z = 0.0;
            }
        }
        let cs = self.cs;
        let moved = cs.pos - before;
        // feed collisions back into the velocity
        let want_h = Vec2::new(desired.x, desired.z).length();
        let got_h = Vec2::new(moved.x, moved.z).length();
        if want_h > 1e-5 && got_h < want_h * 0.985 && !cs.grounded {
            let k = got_h / want_h;
            vel.x *= k.max(0.0);
            vel.z *= k.max(0.0);
        } else if want_h > 1e-5 && got_h < want_h * 0.7 {
            let k = (got_h / want_h).max(0.0);
            vel.x *= k;
            vel.z *= k;
        }
        if cs.hit_ceiling && vel.y > 0.0 {
            vel.y = 0.0;
        }
        if !cs.grounded && !grounded {
            vel.y -= g * dt * 0.5;
        }

        // ---- landing
        let feet = self.feet_pos();
        if cs.grounded && !grounded0 && !jumped_now {
            let impact = (-vel.y).max(0.0);
            let drop = (self.player.air_peak_y - feet.y).max(0.0);
            if impact > 2.5 || drop > 0.6 {
                self.on_land(impact, drop, feet);
            }
            if self.player.jump_buf > 0.0 {
                self.player.suppress_friction = true;
            }
        }
        if cs.grounded {
            if vel.y < 0.0 {
                vel.y = 0.0;
            }
            self.player.jumped = false;
            self.player.air_peak_y = feet.y;
        } else {
            self.player.air_peak_y = self.player.air_peak_y.max(feet.y);
        }
        let _ = was_air;
        self.player.vel = vel;

        // ---- eye smoothing over steps, crouch ease
        {
            let p = &mut self.player;
            let target = if p.crouched { 1.0 } else { 0.0 };
            p.crouch += (target - p.crouch) * (1.0 - (-dt * 16.0).exp());
            if cs.grounded && !p.jumped {
                let lag = (feet.y - p.eye_feet_y).clamp(-0.35, 0.35);
                let new = move_toward(p.eye_feet_y, feet.y - lag + lag, 3.0 * dt * 1.0);
                p.eye_feet_y = if (feet.y - new).abs() > 0.35 { feet.y - (feet.y - new).signum() * 0.35 } else { new };
            } else {
                p.eye_feet_y = feet.y;
            }
        }

        // ---- stride, footsteps
        if cs.grounded && !self.player.sliding {
            let d = Vec2::new(moved.x, moved.z).length();
            self.player.stride += d;
            self.player.step_accum += d;
            let len = if self.player.crouched {
                1.2
            } else if self.player.sprinting {
                2.3
            } else {
                1.85
            };
            if self.player.step_accum >= len && d > 1e-4 {
                self.player.step_accum -= len;
                let speed = self.player_speed_h();
                let crouched = self.player.crouched;
                self.ev.push(GameEvent::Footstep { pos: feet, surface: cs.ground_surface, speed, crouched });
                let loud = if crouched { 2.5 } else if self.player.sprinting { 12.0 } else { 7.0 };
                self.noise(feet, loud, true);
            }
        } else {
            self.player.step_accum = 0.0;
        }

        // ---- health timers
        self.tick_shield(dt);
    }

    fn punch_halflife(&self, inp: &PlayerInput) -> f32 {
        let firing = inp.held.has(Buttons::FIRE) && self.weapons.fires_automatic_or_recent();
        let (fast, slow) = self.weapons.punch_halflives();
        if firing {
            slow
        } else {
            fast
        }
    }

    fn can_stand_here(&self) -> bool {
        if !self.player.crouched {
            return true;
        }
        let up = Vec3::new(self.cs.pos.x, self.cs.pos.y + (HALF_STAND - HALF_CROUCH), self.cs.pos.z);
        self.ctrl.can_stand(&self.phys, up, HALF_STAND)
    }

    fn apply_stance(&mut self, want_crouch: bool) {
        if want_crouch && !self.player.crouched {
            self.player.crouched = true;
            self.ctrl.half_height = HALF_CROUCH;
            self.cs.pos.y -= HALF_STAND - HALF_CROUCH;
        } else if !want_crouch && self.player.crouched && self.can_stand_here() {
            self.player.crouched = false;
            self.ctrl.half_height = HALF_STAND;
            self.cs.pos.y += HALF_STAND - HALF_CROUCH;
        }
    }

    fn on_land(&mut self, impact: f32, drop: f32, feet: Vec3) {
        let surface = self.cs.ground_surface;
        self.ev.push(GameEvent::Land { pos: feet, surface, speed: impact });
        if impact > 5.0 {
            self.noise(feet, 10.0 + impact, true);
        }
        // view kick: the eye dips and the view pitches down a touch, both scaled by impact speed
        let dip = -(impact * 0.012).clamp(0.0, 0.10);
        self.player.dip += dip;
        self.player.dip_vel += dip * -6.0;
        let pitch_kick = (impact * 0.0035).clamp(0.0, 0.035);
        self.player.punch.x -= pitch_kick * 0.4;
        self.player.punch_vel.x -= pitch_kick * 4.0;
        let dmg = fall_damage(drop);
        if dmg > 0.0 {
            self.hurt_player(dmg, feet, true);
        }
        // heavy landings also shove light props near the feet? no: the capsule is kinematic.
        let _ = SurfaceKind::Sand;
    }

    fn tick_shield(&mut self, dt: f32) {
        let p = &mut self.player;
        p.since_damage += dt;
        if p.since_damage >= SHIELD_DELAY && p.shield < MAX_SHIELD {
            if !p.recharging {
                p.recharging = true;
                self.ev.push(GameEvent::ShieldRechargeStart);
            }
            p.shield = (p.shield + SHIELD_RATE * dt).min(MAX_SHIELD);
            if p.shield >= MAX_SHIELD {
                p.recharging = false;
            }
        }
    }
}
