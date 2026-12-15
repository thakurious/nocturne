//! Loop voices that follow entities: machines, the held-object grav hum, the slide, wind and the
//! compound's range hum. Each is started once, moved every frame, and faded out when its owner goes.
//!
//! Caps keep a crowd from eating the 48-voice budget: only the nearest few of each machine kind hum,
//! and the rest are silent until one of the humming ones dies or walks out of range.

use kestrel_proto::{EnemyKind, EntityId, Model, Snapshot};
use nocturne_audio::{Bus, SoundKind, VoiceHandle};
use nocturne_core::Vec3;

use crate::map::{Category, Prio, preset};

const MAX_PER_KIND: usize = 4;
const HEAR_DIST: f32 = 95.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Wasp,
    Tick,
    Sentry,
    Grav,
    Slide,
    Wind,
    Range,
}

struct LoopVoice {
    role: Role,
    id: EntityId,
    handle: VoiceHandle,
    /// Smoothed pitch, so a drone's hum does not step with its speed.
    pitch: f32,
    missing: u32,
}

pub struct LoopTracker {
    voices: Vec<LoopVoice>,
}

impl LoopTracker {
    pub fn new() -> Self {
        Self { voices: Vec::new() }
    }

    pub fn clear(&mut self) -> Vec<VoiceHandle> {
        self.voices.drain(..).map(|v| v.handle).collect()
    }

    pub fn count(&self) -> usize {
        self.voices.len()
    }

    pub fn has(&self, role_id: (Role, EntityId)) -> bool {
        self.voices.iter().any(|v| v.role == role_id.0 && v.id == role_id.1)
    }

    /// Reconcile loop voices with the snapshot. Returns handles to stop and voices to start.
    pub fn sync(&mut self, snap: &Snapshot, grav_held: bool, sliding: bool) -> Sync {
        let mut want: Vec<Want> = Vec::new();
        collect_machines(snap, &mut want);
        if grav_held {
            want.push(Want { role: Role::Grav, id: EntityId::NONE, pos: snap.player.eye, vel: snap.player.vel, pitch: 1.0, gain: 0.8 });
        }
        if sliding {
            let spd = snap.player.vel.length().clamp(1.0, 12.0);
            want.push(Want {
                role: Role::Slide,
                id: EntityId::NONE,
                pos: snap.player.eye,
                vel: snap.player.vel,
                pitch: 0.85 + 0.04 * spd,
                gain: (0.35 + 0.08 * spd).min(1.1),
            });
        }
        cap_nearest(&mut want, snap.player.eye);

        let mut stop = Vec::new();
        self.voices.retain(|v| {
            let keep = want.iter().any(|w| w.role == v.role && w.id == v.id);
            if !keep {
                stop.push(v.handle);
            }
            keep
        });

        let mut start = Vec::new();
        let mut update = Vec::new();
        for w in &want {
            if let Some(v) = self.voices.iter_mut().find(|v| v.role == w.role && v.id == w.id) {
                v.pitch += 0.25 * (w.pitch - v.pitch);
                v.missing = 0;
                update.push(Upd { handle: v.handle, pos: w.pos, vel: w.vel, pitch: v.pitch, gain: w.gain });
            } else {
                start.push(*w);
            }
        }
        // Anything we have not seen for several syncs (a machine that teleported out) is stopped above.
        let _ = self.voices.iter_mut().map(|v| v.missing += 1).collect::<Vec<_>>();
        Sync { stop, start, update }
    }

    pub fn note_started(&mut self, role_key: (Role, EntityId), handle: VoiceHandle, pitch: f32) {
        self.voices.push(LoopVoice { role: role_key.0, id: role_key.1, handle, pitch, missing: 0 });
    }
}

#[derive(Clone, Copy)]
pub struct Want {
    pub role: Role,
    pub id: EntityId,
    pub pos: Vec3,
    pub vel: Vec3,
    pub pitch: f32,
    pub gain: f32,
}

pub struct Upd {
    pub handle: VoiceHandle,
    pub pos: Vec3,
    pub vel: Vec3,
    pub pitch: f32,
    pub gain: f32,
}

pub struct Sync {
    pub stop: Vec<VoiceHandle>,
    pub start: Vec<Want>,
    pub update: Vec<Upd>,
}

impl Want {
    pub fn key(self) -> (Role, EntityId) {
        (self.role, self.id)
    }
    pub fn sound(self) -> SoundKind {
        match self.role {
            Role::Wasp => SoundKind::DroneHumLoop,
            Role::Tick => SoundKind::WalkerServo,
            Role::Sentry => SoundKind::TurretScanLoop,
            Role::Grav => SoundKind::GravHumLoop,
            Role::Slide => SoundKind::Slide,
            Role::Wind => SoundKind::WindLoop,
            Role::Range => SoundKind::RangeHumLoop,
        }
    }
    pub fn bus(self) -> Bus {
        match self.role {
            Role::Slide | Role::Tick => Bus::Sfx,
            _ => Bus::Ambience,
        }
    }
    pub fn priority(self) -> u8 {
        match self.role {
            Role::Slide => Prio::FOOT,
            Role::Grav => Prio::WEAPON,
            Role::Wasp | Role::Sentry | Role::Tick => Prio::LOOP,
            _ => Prio::AMBIENCE,
        }
    }
    pub fn category(self) -> Category {
        match self.role {
            Role::Wasp => Category::Machine(EnemyKind::Wasp),
            Role::Tick => Category::Machine(EnemyKind::Tick),
            Role::Sentry => Category::Machine(EnemyKind::Sentry),
            _ => Category::Ambience,
        }
    }
    pub fn spatial_range(self) -> (f32, f32, f32) {
        let (a, b, c, _) = preset(self.category());
        match self.role {
            Role::Slide | Role::Grav => (0.4, 6.0, 1.0),
            _ => (a, b, c),
        }
    }
    /// Beds (wind, range hum) are non-spatial; everything that belongs to a body is placed.
    pub fn spatial(self) -> bool {
        !matches!(self.role, Role::Wind | Role::Range)
    }
}

fn enemy_kind_of(model: Model) -> Option<EnemyKind> {
    match model {
        Model::Part { assembly, .. } => match assembly {
            "drone" => Some(EnemyKind::Wasp),
            "walker" => Some(EnemyKind::Tick),
            "turret" => Some(EnemyKind::Sentry),
            _ => None,
        },
        _ => None,
    }
}

/// One representative position per machine id: the part closest to the listener is a poor choice
/// (a foot), so take the average of the parts that share the id.
fn collect_machines(snap: &Snapshot, out: &mut Vec<Want>) {
    let mut seen: Vec<(EntityId, EnemyKind, Vec3, u32)> = Vec::new();
    for e in &snap.entities {
        if !e.id.is_enemy() {
            continue;
        }
        let Some(kind) = enemy_kind_of(e.model) else { continue };
        if let Some(s) = seen.iter_mut().find(|s| s.0 == e.id) {
            s.2 += e.pos;
            s.3 += 1;
        } else {
            seen.push((e.id, kind, e.pos, 1));
        }
    }
    let eye = snap.player.eye;
    for (id, kind, sum, n) in seen {
        let pos = sum / n as f32;
        if (pos - eye).length() > HEAR_DIST {
            continue;
        }
        let vel = machine_vel(snap, id);
        let speed = vel.length();
        let (role, pitch, gain) = match kind {
            EnemyKind::Wasp => {
                // Pitch follows speed: a hover is near 1.0, a dash lifts it.
                let p = 0.94 + (speed / 16.0).clamp(0.0, 1.0) * 0.28;
                (Role::Wasp, p, 0.9)
            }
            EnemyKind::Tick => {
                let p = 0.9 + (speed / 6.0).clamp(0.0, 1.0) * 0.35;
                (Role::Tick, p, 0.55 + 0.35 * (speed / 4.0).clamp(0.0, 1.0))
            }
            EnemyKind::Sentry => (Role::Sentry, 1.0, 0.75),
        };
        out.push(Want { role, id, pos, vel, pitch, gain });
    }
}

fn machine_vel(snap: &Snapshot, id: EntityId) -> Vec3 {
    let mut v = Vec3::ZERO;
    let mut n = 0u32;
    for e in snap.entities.iter().filter(|e| e.id == id) {
        v += e.pos - e.prev_pos;
        n += 1;
    }
    if n == 0 { Vec3::ZERO } else { v / n as f32 / kestrel_proto_dt() }
}

fn kestrel_proto_dt() -> f32 {
    nocturne_core::SIM_DT
}

/// Keep at most `MAX_PER_KIND` of each machine role, the ones nearest the listener.
fn cap_nearest(want: &mut Vec<Want>, eye: Vec3) {
    for role in [Role::Wasp, Role::Tick, Role::Sentry] {
        let mut idx: Vec<usize> = want.iter().enumerate().filter(|(_, w)| w.role == role).map(|(i, _)| i).collect();
        if idx.len() <= MAX_PER_KIND {
            continue;
        }
        idx.sort_by(|&a, &b| {
            let da = (want[a].pos - eye).length_squared();
            let db = (want[b].pos - eye).length_squared();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        });
        let drop: Vec<usize> = idx.into_iter().skip(MAX_PER_KIND).collect();
        // Remove from the back so indices stay valid.
        let mut drop = drop;
        drop.sort_unstable_by(|a, b| b.cmp(a));
        for i in drop {
            want.remove(i);
        }
    }
}

/// World beds: wind and the compound hum. These are not tied to an entity, so they live here too.
pub struct Beds {
    pub wind: Option<VoiceHandle>,
    pub range: Option<VoiceHandle>,
    wind_gain: f32,
    range_gain: f32,
}

impl Beds {
    pub fn new() -> Self {
        Self { wind: None, range: None, wind_gain: 0.0, range_gain: 0.0 }
    }

    /// Target gains from time of day (wind eases at night), player speed (a run adds air noise) and
    /// distance to the compound origin (the range hum belongs to the buildings, not the open mesa).
    pub fn targets(&self, snap: &Snapshot) -> (f32, f32) {
        let h = snap.time_of_day.rem_euclid(24.0);
        // Day factor: 1 at noon, about 0.35 through the night.
        let day = 0.35 + 0.65 * (1.0 - ((h - 12.0).abs() / 12.0).clamp(0.0, 1.0));
        let speed = snap.player.vel.length();
        let wind = (0.55 + 0.45 * day + (speed / 9.0).clamp(0.0, 0.45)).clamp(0.3, 1.3);
        let d = snap.player.eye.length();
        let range = (1.15 - d / 140.0).clamp(0.05, 1.0) * (0.7 + 0.3 * day);
        (wind, range)
    }

    pub fn smoothed(&mut self, wind_t: f32, range_t: f32, dt: f32) -> (f32, f32) {
        let k = 1.0 - (-dt / 0.6).exp();
        self.wind_gain += k * (wind_t - self.wind_gain);
        self.range_gain += k * (range_t - self.range_gain);
        (self.wind_gain, self.range_gain)
    }
}

