//! Dispatch from `SoundKind` to its design, plus finishing (declick, DC removal, loudness normalise).

use super::bank::SoundKind;
use super::design::*;
use super::filter::DcBlock;
use super::loudness;
use crate::types::SoundBuffer;
use nocturne_core::rng::splitmix64;
use nocturne_core::SurfaceKind;

/// Render one variant of one sound. Deterministic in `(kind, variant, seed, sample_rate)`.
pub fn render(kind: SoundKind, variant: u32, seed: u64, sample_rate: u32) -> SoundBuffer {
    let sr = sample_rate as f32;
    let s = splitmix64(seed ^ splitmix64(kind.index() as u64 * 7919 + variant as u64 * 104729 + 17));
    let c = Ctx::new(sr, s, variant);
    use SoundKind::*;
    let mut v = match kind {
        RifleShot => weapons::rifle(&c),
        ShotgunShot => weapons::shotgun(&c),
        LauncherThump => weapons::launcher(&c),
        ExplosionClose => weapons::explosion(&c),
        ExplosionFar => weapons::explosion_far(&c),
        GravGrab => weapons::grav_grab(&c),
        GravThrow => weapons::grav_throw(&c),
        GravHumLoop => ambience::grav_hum(&c),
        DryFire => weapons::dry_fire(&c),
        Reload => weapons::reload(&c),
        Impact(s) => impacts::impact(&c, s, false),
        BulletWhiz => weapons::bullet_whiz(&c),
        Footstep(s) => impacts::footstep(&c, s, false),
        Jump => impacts::jump(&c),
        Land(s) => impacts::footstep(&c, s, true),
        Slide => impacts::slide(&c),
        DroneHumLoop => enemies::drone_hum(&c),
        DroneAlert => enemies::drone_alert(&c),
        DroneShot => enemies::drone_shot(&c),
        DroneDeath => enemies::drone_death(&c),
        WalkerStep => enemies::walker_step(&c),
        WalkerServo => enemies::walker_servo(&c),
        WalkerAlert => enemies::walker_alert(&c),
        TurretScanLoop => enemies::turret_scan(&c),
        TurretShot => enemies::turret_shot(&c),
        PropCollide(s) => impacts::impact(&c, s, true),
        CrateBreak => impacts::crate_break(&c),
        UiClick => ui::ui_click(&c),
        UiOpen => ui::ui_open(&c),
        UiDeny => ui::ui_deny(&c),
        Spawn => ui::spawn(&c),
        Pickup => ui::pickup(&c),
        Hurt => ui::hurt(&c),
        ShieldBreak => ui::shield_break(&c),
        ShieldRecharge => ui::shield_recharge(&c),
        WindLoop => ambience::wind(&c),
        RangeHumLoop => ambience::range_hum(&c),
        Hitmarker => ui::hitmarker(&c),
        Kill => ui::kill(&c),
    };
    finish(&mut v, sr, kind);
    SoundBuffer::mono(sample_rate, v)
}

fn finish(v: &mut Vec<f32>, sr: f32, kind: SoundKind) {
    let looped = kind.is_loop();
    if !looped {
        // remove DC / sub-sonic drift, then declick the edges
        let mut dc = DcBlock::default();
        for x in v.iter_mut() {
            *x = dc.tick(*x);
        }
        crate::synth::design::fade_edges(v, sr, 0.0004, 0.004);
    }
    loudness::normalize_to(v, sr, kind.target_db(), 0.95);
    let _ = SurfaceKind::Sand;
}
