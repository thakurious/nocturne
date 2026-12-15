//! Quick save / load of the dynamic world state into one byte buffer (our own compact little-endian format).
//!
//! Guides used: Blueprint Bin "save-load-serialization" (Fyrox): magic + version header, decode the whole buffer
//! into a staging structure and only then replace the live world, reject trailing bytes and implausible counts,
//! refer to entities by stable ids; "seeded-scenario-replay" (HollowCore): serialise logical state by stable id,
//! never render handles or wall-clock. The Fyrox node/field visitor tree is not needed for a handful of plain
//! structs. The sim keeps no RNG state across ticks (the RNG is re-derived from seed + tick every tick), which is
//! what makes a save this small and a load exact.
//! Machines are saved by kind and position only (the EnemySystem has no serialisation API yet).

use crate::ents::*;
use crate::util::*;
use crate::weapons::{Phase, Slot};
use crate::world::World;
use glam::{Quat, Vec2, Vec3};
use kestrel_proto::*;

const MAGIC: u32 = 0x4D49_534B; // "KSIM"
const VERSION: u32 = 1;

struct SavedEnt {
    id: u32,
    kind: u8,
    def: u16,
    asm: String,
    part: u16,
    fuse_g: f32,
    by_player: bool,
    pos: Vec3,
    rot: Quat,
    lin: Vec3,
    ang: Vec3,
    health: f32,
    frozen: bool,
    fuse: Option<f32>,
    fuse_by_player: bool,
    thrown: f32,
    age: f32,
}

fn enemy_kind_u8(k: EnemyKind) -> u8 {
    k as u8
}
fn enemy_kind_from(v: u8) -> EnemyKind {
    match v {
        0 => EnemyKind::Wasp,
        1 => EnemyKind::Tick,
        _ => EnemyKind::Sentry,
    }
}

impl World {
    pub fn save(&self) -> Vec<u8> {
        let c = &self.core;
        let mut w = ByteWriter::default();
        w.u32(MAGIC);
        w.u32(VERSION);
        w.u64(c.seed);
        w.u64(c.tick);
        w.f32(c.time);
        w.f32(c.tod);
        w.f32(c.day_rate);
        w.f32(c.time_scale);
        w.bool(c.god);
        w.bool(c.inf_ammo);
        w.bool(c.passive);
        w.u32(c.next_id);
        w.u32(c.stats.kills);
        w.u32(c.stats.deaths);
        w.f32(c.stats.damage_taken);
        w.u32(c.stats.props_broken);
        w.u32(c.stats.explosions);
        // player
        let p = &c.player;
        w.v3(c.cs.pos);
        w.bool(p.crouched);
        w.v3(p.vel);
        w.f32(p.yaw);
        w.f32(p.pitch);
        w.f32(p.health);
        w.f32(p.shield);
        w.f32(p.since_damage);
        w.bool(p.alive);
        w.f32(p.dead_time);
        w.bool(p.flashlight);
        w.f32(p.stride);
        // weapons
        let wp = &c.weapons;
        w.u8(wp.kind as u8);
        for s in &wp.slots {
            w.u32(s.ammo);
            w.u32(s.reserve);
        }
        w.u32(wp.shots_fired);
        w.f32(wp.heat);
        match c.fab.item {
            FabItem::Prop(d) => {
                w.u8(0);
                w.u32(d as u32);
            }
            FabItem::Enemy(k) => {
                w.u8(1);
                w.u32(enemy_kind_u8(k) as u32);
            }
        }
        // entities (slab order is deterministic)
        let list: Vec<&Ent> = c.ents.iter().map(|(_, e)| e).collect();
        w.u32(list.len() as u32);
        for e in list {
            let Some(b) = c.phys.body(e.body) else {
                // keep the count honest: write an inert record the loader skips
                w.u32(0);
                w.u8(255);
                continue;
            };
            w.u32(e.id);
            match e.kind {
                EntKind::Prop { def } => {
                    w.u8(0);
                    w.u32(def as u32);
                }
                EntKind::Debris { model } => {
                    w.u8(1);
                    if let Model::Part { assembly, part } = model {
                        w.u32(assembly.len() as u32);
                        w.buf.extend_from_slice(assembly.as_bytes());
                        w.u32(part as u32);
                    } else {
                        w.u32(0);
                        w.u32(0);
                    }
                }
                EntKind::Grenade { fuse, by_player } => {
                    w.u8(2);
                    w.f32(fuse);
                    w.bool(by_player);
                }
            }
            w.v3(b.pos);
            w.q(b.rot);
            w.v3(b.linvel);
            w.v3(b.angvel);
            w.f32(e.health);
            w.bool(e.frozen);
            match e.fuse {
                Some(f) => {
                    w.bool(true);
                    w.f32(f);
                }
                None => {
                    w.bool(false);
                    w.f32(0.0);
                }
            }
            w.bool(e.fuse_by_player);
            w.f32(e.thrown);
            w.f32(e.age);
        }
        // machines: kind + centre only
        let mut vols = Vec::new();
        self.enemies.volumes(&mut vols);
        w.u32(vols.len() as u32);
        for v in &vols {
            w.u8(enemy_kind_u8(v.kind));
            w.v3(v.center);
        }
        w.buf
    }

    /// Restore a buffer written by `save`. The buffer is validated completely before the live world is touched.
    pub fn load(&mut self, bytes: &[u8]) -> Result<(), String> {
        let mut r = ByteReader::new(bytes);
        if r.u32()? != MAGIC {
            return Err("not a Kestrel save".into());
        }
        let ver = r.u32()?;
        if ver != VERSION {
            return Err(format!("unsupported save version {ver}"));
        }
        let seed = r.u64()?;
        let tick = r.u64()?;
        let (time, tod, day_rate, time_scale) = (r.f32()?, r.f32()?, r.f32()?, r.f32()?);
        let (god, inf, passive) = (r.bool()?, r.bool()?, r.bool()?);
        let next_id = r.u32()?;
        let (kills, deaths, dmg_taken, broken, expl) = (r.u32()?, r.u32()?, r.f32()?, r.u32()?, r.u32()?);
        let cs_pos = r.v3()?;
        let crouched = r.bool()?;
        let vel = r.v3()?;
        let (yaw, pitch) = (r.f32()?, r.f32()?);
        let (health, shield, since_damage) = (r.f32()?, r.f32()?, r.f32()?);
        let alive = r.bool()?;
        let dead_time = r.f32()?;
        let flashlight = r.bool()?;
        let stride = r.f32()?;
        let kind = r.u8()?;
        let wkind = *WeaponKind::ALL.get(kind as usize).ok_or("bad weapon")?;
        let mut slots = [Slot::default(); 5];
        for s in slots.iter_mut() {
            s.ammo = r.u32()?;
            s.reserve = r.u32()?;
        }
        let shots_fired = r.u32()?;
        let heat = r.f32()?;
        let fab = match r.u8()? {
            0 => FabItem::Prop(r.u32()? as u16),
            _ => FabItem::Enemy(enemy_kind_from(r.u32()? as u8)),
        };
        let n = r.u32()? as usize;
        if n > 100_000 {
            return Err("implausible entity count".into());
        }
        let mut ents = Vec::with_capacity(n);
        for _ in 0..n {
            let id = r.u32()?;
            let k = r.u8()?;
            if k == 255 {
                continue;
            }
            let mut e = SavedEnt { id, kind: k, def: 0, asm: String::new(), part: 0, fuse_g: 0.0, by_player: false, pos: Vec3::ZERO, rot: Quat::IDENTITY, lin: Vec3::ZERO, ang: Vec3::ZERO, health: 1.0, frozen: false, fuse: None, fuse_by_player: false, thrown: 0.0, age: 0.0 };
            match k {
                0 => e.def = r.u32()? as u16,
                1 => {
                    let l = r.u32()? as usize;
                    if l > 64 {
                        return Err("bad debris name".into());
                    }
                    let mut s = Vec::with_capacity(l);
                    for _ in 0..l {
                        s.push(r.u8()?);
                    }
                    e.asm = String::from_utf8(s).map_err(|_| "bad utf8".to_string())?;
                    e.part = r.u32()? as u16;
                }
                2 => {
                    e.fuse_g = r.f32()?;
                    e.by_player = r.bool()?;
                }
                _ => return Err("bad entity kind".into()),
            }
            e.pos = r.v3()?;
            e.rot = r.q()?;
            e.lin = r.v3()?;
            e.ang = r.v3()?;
            e.health = r.f32()?;
            e.frozen = r.bool()?;
            let has = r.bool()?;
            let f = r.f32()?;
            e.fuse = has.then_some(f);
            e.fuse_by_player = r.bool()?;
            e.thrown = r.f32()?;
            e.age = r.f32()?;
            if !finite3(e.pos) || !finite3(e.lin) || !finite3(e.ang) || !e.rot.is_finite() {
                return Err("non-finite entity state".into());
            }
            ents.push(e);
        }
        let ne = r.u32()? as usize;
        if ne > 1000 {
            return Err("implausible machine count".into());
        }
        let mut machines = Vec::with_capacity(ne);
        for _ in 0..ne {
            machines.push((enemy_kind_from(r.u8()?), r.v3()?));
        }
        if r.i != bytes.len() {
            return Err("trailing bytes after the save payload".into());
        }
        if !finite3(cs_pos) || !finite3(vel) {
            return Err("non-finite player state".into());
        }

        // ---- apply
        let World { core: c, enemies } = self;
        c.release_held(false);
        let idxs: Vec<usize> = c.ents.iter().map(|(i, _)| i).collect();
        for i in idxs {
            c.remove_ent(i);
        }
        c.bolts.clear();
        c.explosions.clear();
        c.noises.clear();
        enemies.clear();
        c.seed = seed;
        c.tick = tick;
        c.time = time;
        c.tod = tod;
        c.day_rate = day_rate;
        c.time_scale = time_scale;
        c.god = god;
        c.inf_ammo = inf;
        c.passive = passive;
        enemies.set_passive(passive);
        c.stats.kills = kills;
        c.stats.deaths = deaths;
        c.stats.damage_taken = dmg_taken;
        c.stats.props_broken = broken;
        c.stats.explosions = expl;
        // player: place at the saved capsule centre (feet derived from the saved stance)
        let hh = if crouched { crate::player::HALF_CROUCH } else { crate::player::HALF_STAND };
        let feet = cs_pos - Vec3::Y * (hh + crate::player::RADIUS);
        c.place_player(feet, yaw);
        if crouched {
            c.player.crouched = true;
            c.player.crouch = 1.0;
            c.ctrl.half_height = crate::player::HALF_CROUCH;
            c.cs.pos = cs_pos;
        } else {
            c.cs.pos = cs_pos;
        }
        c.player.vel = vel;
        c.player.pitch = pitch;
        c.player.health = health;
        c.player.shield = shield;
        c.player.since_damage = since_damage;
        c.player.alive = alive;
        c.player.dead_time = dead_time;
        c.player.flashlight = flashlight;
        c.player.stride = stride;
        c.player.eye_feet_y = c.feet_pos().y;
        c.player.prev_eye = c.eye_pos();
        c.player.prev_yaw = yaw;
        c.player.prev_pitch = pitch;
        c.weapons.kind = wkind;
        c.weapons.slots = slots;
        c.weapons.phase = Phase::Ready;
        c.weapons.shots_fired = shots_fired;
        c.weapons.heat = heat;
        c.weapons.aim = 0.0;
        c.fab.item = fab;
        for e in ents {
            c.force_id = Some(e.id);
            let id = match e.kind {
                0 => c.spawn_prop(e.def, e.pos, e.rot, e.lin),
                1 => {
                    let found = c.lv.wood_debris.iter().chain(c.lv.metal_debris.iter()).find(|d| matches!(d.model, Model::Part { assembly, part } if assembly == e.asm && part == e.part)).cloned();
                    match found {
                        Some(d) => c.spawn_debris_ent(d.model, e.pos, e.rot, e.lin, e.ang, d.half, d.mass, d.surface),
                        None => None,
                    }
                }
                _ => c.spawn_grenade(e.pos, e.lin, e.by_player),
            };
            c.force_id = None;
            let Some(id) = id else { continue };
            let Some(idx) = c.ents.idx_of_id(id) else { continue };
            let handle = c.ents.get(idx).unwrap().body;
            if let Some(b) = c.phys.body_mut(handle) {
                b.linvel = e.lin;
                b.angvel = e.ang;
            }
            {
                let en = c.ents.get_mut(idx).unwrap();
                en.health = e.health;
                en.fuse = e.fuse;
                en.fuse_by_player = e.fuse_by_player;
                en.thrown = e.thrown;
                en.age = e.age;
                if let EntKind::Grenade { fuse, .. } = &mut en.kind {
                    *fuse = e.fuse_g;
                }
            }
            if e.frozen {
                c.set_frozen(idx, true);
            }
        }
        c.next_id = next_id.max(1);
        for (k, p) in machines {
            enemies.spawn(c, k, p);
        }
        let _ = Vec2::ZERO;
        Ok(())
    }
}
