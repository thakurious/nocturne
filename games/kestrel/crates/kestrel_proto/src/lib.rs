//! kestrel_proto: the frozen contract between the simulation (`kestrel_sim`), the machines (`kestrel_enemies`),
//! presentation (`kestrel_present`), sound (`kestrel_sound`) and the game shell (`kestrel`). Wave 3.
//!
//! OWNER: orchestrator. Everybody reads this file; nobody else edits it. If you need a field or a variant, ask for
//! it in your report (or, when it is purely additive and blocks you, add it at the END of the struct/enum, give it a
//! `Default`, run `cargo check --release --workspace`, and list it in your report).
//!
//! Data flows one way per tick:
//!   shell gathers `PlayerInput` + `SandboxCmd`s  ->  `World::tick` (sim, 60 Hz)  ->  `GameEvent`s + `Snapshot`
//!   -> presentation turns events into particles/decals/lights and the snapshot into mesh instances + HUD
//!   -> sound turns events into voices and the snapshot into listener/loops/music.
//! The sim never reads wall-clock time and never touches the GPU or the audio device.
//!
//! Units and axes: metres, seconds, radians, +Y up, -Z forward (docs/ARCHITECTURE.md section 3).

pub use glam::{Quat, Vec2, Vec3};
pub use nocturne_core::SurfaceKind;

// ------------------------------------------------------------------------------------------------ identities

/// Stable id of one simulated object. 0 is "none". The sim allocates ids below `ENEMY_ID_BASE`;
/// `kestrel_enemies` allocates ids at or above it (one id per machine, shared by all of its parts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct EntityId(pub u32);
pub const ENEMY_ID_BASE: u32 = 0x8000_0000;
impl EntityId {
    pub const NONE: EntityId = EntityId(0);
    pub fn is_enemy(self) -> bool {
        self.0 >= ENEMY_ID_BASE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum WeaponKind {
    #[default]
    PulseRifle = 0,
    Scattergun = 1,
    Launcher = 2,
    GravGauntlet = 3,
    Fabricator = 4,
}
impl WeaponKind {
    pub const ALL: [WeaponKind; 5] = [WeaponKind::PulseRifle, WeaponKind::Scattergun, WeaponKind::Launcher, WeaponKind::GravGauntlet, WeaponKind::Fabricator];
}

/// Wasp = hover drone, Tick = hexapod walker, Sentry = fixed turret (procgen calls them Drone / Walker / Turret).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum EnemyKind {
    Wasp = 0,
    Tick = 1,
    Sentry = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ProjectileKind {
    Grenade = 0,
    PlasmaBolt = 1,
}

/// What to draw for one rigid piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    /// Index into `LevelDesc::prop_defs`.
    Prop(u16),
    /// `LevelDesc::parts.assemblies[assembly][part]`. Assembly names: "drone", "walker", "turret", "grenade",
    /// "plasma_bolt", and the debris assemblies. The part's own rest pose (`PartDef::local`) is NOT applied by the
    /// presenter: `EntityView::pos/rot` is the final world pose of that part's mesh.
    Part { assembly: &'static str, part: u16 },
}

// ------------------------------------------------------------------------------------------------ input

/// Held-button bit set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Buttons(pub u32);
impl Buttons {
    pub const JUMP: u32 = 1;
    pub const SPRINT: u32 = 1 << 1;
    pub const CROUCH: u32 = 1 << 2;
    pub const FIRE: u32 = 1 << 3;
    pub const ALT_FIRE: u32 = 1 << 4;
    pub const RELOAD: u32 = 1 << 5;
    pub const USE: u32 = 1 << 6;
    pub const FLASHLIGHT: u32 = 1 << 7;
    pub fn has(self, b: u32) -> bool {
        self.0 & b != 0
    }
    pub fn set(&mut self, b: u32, on: bool) {
        if on {
            self.0 |= b
        } else {
            self.0 &= !b
        }
    }
}

/// One sim tick of player intent. The shell accumulates raw input between ticks and hands one of these per tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerInput {
    /// x = strafe right, y = forward, each in [-1, 1] (the sim normalises diagonals).
    pub move_axis: Vec2,
    /// Radians accumulated since the last tick, sensitivity already applied. x > 0 turns right, y > 0 looks up.
    pub look_delta: Vec2,
    /// Buttons held during this tick.
    pub held: Buttons,
    /// Buttons that went down since the previous tick (edge), even if already released again.
    pub pressed: Buttons,
    pub select_weapon: Option<WeaponKind>,
    /// Mouse wheel steps: +1 next weapon, -1 previous.
    pub weapon_scroll: i8,
}

/// Sandbox / debug commands (Fabricator menu, sandbox panel, console, tests). Applied at the start of the tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SandboxCmd {
    /// `kind` = index into `LevelDesc::prop_defs`. `at: None` = where the player is aiming.
    SpawnProp { kind: u16, at: Option<Vec3> },
    SpawnEnemy { kind: EnemyKind, at: Option<Vec3> },
    /// What the Fabricator places on primary fire (the menu selects, fire places).
    SelectFabItem(FabItem),
    DeleteAimed,
    FreezeAimed,
    ClearProps,
    ClearEnemies,
    ResetWorld,
    /// Hours, 0..24. The sim owns the clock; the shell reads it back from `Snapshot::time_of_day`.
    SetTimeOfDay(f32),
    /// Hours of game time per real second (0 = frozen clock).
    SetDayRate(f32),
    /// Slow motion: 1 = normal, 0.25 = quarter speed. Scales the sim's dt, not the tick rate.
    SetTimeScale(f32),
    SetGodMode(bool),
    SetInfiniteAmmo(bool),
    /// Machines stop perceiving the player (for inspecting them, and for captures).
    SetEnemiesPassive(bool),
    Respawn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FabItem {
    Prop(u16),
    Enemy(EnemyKind),
}

// ------------------------------------------------------------------------------------------------ events

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TracerKind {
    Pulse = 0,
    Pellet = 1,
    Plasma = 2,
    SentryRound = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ImpactKind {
    Bullet = 0,
    Pellet = 1,
    Plasma = 2,
    /// A fast rigid body hit something hard (thrown crate into a wall).
    Blunt = 3,
}

/// Things that happened during one tick, for presentation and sound. Positions are world space.
/// Events carry everything needed to present them: consumers must not need to query the sim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GameEvent {
    // --- weapons (player)
    /// One trigger pull that produced a shot (one per scattergun blast, not per pellet).
    WeaponFired { weapon: WeaponKind, muzzle: Vec3, dir: Vec3 },
    /// One visible hitscan trail. `hit` = false when it ended in the sky.
    Tracer { kind: TracerKind, from: Vec3, to: Vec3, hit: bool },
    Impact { kind: ImpactKind, pos: Vec3, normal: Vec3, surface: SurfaceKind, target: EntityId, strength: f32 },
    DryFire { weapon: WeaponKind },
    ReloadStart { weapon: WeaponKind, duration: f32 },
    ReloadEnd { weapon: WeaponKind },
    WeaponSwitch { from: WeaponKind, to: WeaponKind },
    GravGrab { target: EntityId, pos: Vec3 },
    GravRelease { target: EntityId, pos: Vec3, thrown: bool },
    GravShockwave { pos: Vec3, dir: Vec3 },
    /// The player's shot damaged a machine (hit marker / kill confirm).
    HitConfirm { killed: bool, weak_spot: bool },
    // --- projectiles and explosions
    ProjectileFired { kind: ProjectileKind, id: EntityId, pos: Vec3, vel: Vec3 },
    ProjectileBounce { kind: ProjectileKind, pos: Vec3, normal: Vec3, surface: SurfaceKind, speed: f32 },
    /// `radius` = damage radius in metres; `strength` 1.0 = one grenade.
    Explosion { pos: Vec3, radius: f32, strength: f32, surface: SurfaceKind },
    // --- rigid bodies
    /// A notable prop collision (already thresholded and rate limited by the sim).
    Collision { pos: Vec3, normal: Vec3, surface_a: SurfaceKind, surface_b: SurfaceKind, impulse: f32, rel_speed: f32 },
    PropBroken { kind: u16, pos: Vec3, surface: SurfaceKind },
    Spawned { pos: Vec3 },
    Deleted { pos: Vec3 },
    // --- player body
    Footstep { pos: Vec3, surface: SurfaceKind, speed: f32, crouched: bool },
    Jump { pos: Vec3 },
    Land { pos: Vec3, surface: SurfaceKind, speed: f32 },
    SlideStart { pos: Vec3, surface: SurfaceKind },
    SlideEnd,
    /// `from` = world position the damage came from (for the direction indicator).
    PlayerHurt { amount: f32, from: Vec3, shield_broke: bool },
    ShieldRechargeStart,
    PlayerDied,
    PlayerRespawned { pos: Vec3 },
    // --- machines
    EnemySpawned { kind: EnemyKind, id: EntityId, pos: Vec3 },
    /// The machine has noticed the player (once per engagement).
    EnemyAlert { kind: EnemyKind, id: EntityId, pos: Vec3 },
    EnemyLostTarget { kind: EnemyKind, id: EntityId, pos: Vec3 },
    /// A machine fired. Hitscan shots are followed by `Tracer` + `Impact`; bolts by `ProjectileFired`.
    EnemyShot { kind: EnemyKind, id: EntityId, muzzle: Vec3, dir: Vec3 },
    EnemyStep { kind: EnemyKind, pos: Vec3, surface: SurfaceKind },
    /// Telegraph before a strong attack (Tick pounce wind-up, Sentry lock-on), `lead` seconds ahead.
    EnemyWindup { kind: EnemyKind, id: EntityId, pos: Vec3, lead: f32 },
    EnemyHurt { kind: EnemyKind, id: EntityId, pos: Vec3, amount: f32 },
    EnemyDied { kind: EnemyKind, id: EntityId, pos: Vec3 },
    // --- interface feedback raised by the sim
    UiDeny,
}

// ------------------------------------------------------------------------------------------------ snapshot

pub mod view_flags {
    pub const FROZEN: u32 = 1;
    /// Held by the Grav Gauntlet.
    pub const HELD: u32 = 1 << 1;
    /// The piece the player is aiming at with the Fabricator / Gauntlet (draw a highlight).
    pub const AIMED: u32 = 1 << 2;
    /// Do not cast a shadow (tiny debris, bolts).
    pub const NO_SHADOW: u32 = 1 << 3;
}

/// One rigid piece to draw. `prev_*` is the pose one tick earlier; the shell interpolates with the frame alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntityView {
    pub id: EntityId,
    pub model: Model,
    pub pos: Vec3,
    pub rot: Quat,
    pub prev_pos: Vec3,
    pub prev_rot: Quat,
    pub scale: f32,
    /// Emissive multiplier in kilonits for parts whose material glows (eyes, bolts, charge coils). 0 = off.
    pub emissive: f32,
    /// Linear tint multiplied into the albedo ([1,1,1,1] = none). Used for heat / damage darkening.
    pub tint: [f32; 4],
    pub flags: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum WeaponPhase {
    #[default]
    Idle,
    /// 0..1 progress.
    Reloading(f32),
    /// 0..1 progress through lower-then-raise.
    Switching(f32),
    /// Launcher / gauntlet charge, 0..1.
    Charging(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WeaponView {
    pub kind: WeaponKind,
    pub ammo: u32,
    pub mag_size: u32,
    pub reserve: u32,
    pub phase: WeaponPhase,
    /// Counts every shot since the world started. The viewmodel kicks once per increment.
    pub shots_fired: u32,
    /// Current spread cone half-angle in radians (drives the crosshair gap).
    pub spread: f32,
    /// 0..1, pulse rifle barrel heat (glow, slower cooling when hot).
    pub heat: f32,
    pub aiming: bool,
    /// What the Gauntlet is holding.
    pub held: EntityId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerView {
    /// Eye position and its value one tick earlier. View kick from recoil / landing is already in yaw/pitch.
    pub eye: Vec3,
    pub prev_eye: Vec3,
    /// Yaw about +Y (0 = looking down -Z, positive = turned right), pitch (positive = up), radians.
    pub yaw: f32,
    pub pitch: f32,
    pub prev_yaw: f32,
    pub prev_pitch: f32,
    pub vel: Vec3,
    pub grounded: bool,
    pub ground_surface: SurfaceKind,
    /// 0 = standing, 1 = fully crouched.
    pub crouch: f32,
    pub sliding: bool,
    pub sprinting: bool,
    pub alive: bool,
    pub health: f32,
    pub max_health: f32,
    pub shield: f32,
    pub max_shield: f32,
    pub flashlight: bool,
    pub weapon: WeaponView,
    /// Metres walked on the ground since spawn (drives view bob and weapon sway phase).
    pub stride: f32,
}

/// A gameplay light for this tick (flashlight, machine eyes, bolt glow). Intensity in kilocandela.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightView {
    pub pos: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
    /// Direction, inner half-angle, outer half-angle (radians).
    pub spot: Option<(Vec3, f32, f32)>,
    pub casts_shadow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BeamKind {
    SentryLaser = 0,
    GravTether = 1,
    FabricatorRay = 2,
}

/// A continuous beam that exists for as long as it is in the snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamView {
    pub kind: BeamKind,
    pub from: Vec3,
    pub to: Vec3,
    /// 0..1 (a Sentry laser brightens as it locks on).
    pub intensity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudView {
    pub fab_item: FabItem,
    pub god_mode: bool,
    pub infinite_ammo: bool,
    pub enemies_passive: bool,
    pub kills: u32,
    pub enemies_alive: u32,
    pub props_alive: u32,
    /// Health fraction of the machine under the crosshair, if any.
    pub target_health: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct SimStats {
    pub tick_ms: f32,
    pub physics_ms: f32,
    pub enemies_ms: f32,
    pub bodies: u32,
    pub awake_bodies: u32,
    pub contacts: u32,
}

/// The whole drawable / audible state of the world after a tick. Reused between ticks (clear + refill).
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub tick: u64,
    /// Sim seconds since the world started (scaled by time scale).
    pub time: f32,
    pub time_of_day: f32,
    pub time_scale: f32,
    pub player: PlayerView,
    pub entities: Vec<EntityView>,
    pub lights: Vec<LightView>,
    pub beams: Vec<BeamView>,
    pub hud: HudView,
    pub stats: SimStats,
    /// Hours of game time per real second (0 = frozen clock).
    pub day_rate: f32,
    /// World-space wind velocity on the XZ plane, m/s (x = world X, y = world Z). The shell copies it into the
    /// renderer's `Environment::wind` so foliage, smoke and dust agree.
    pub wind: Vec2,
}

impl Default for PlayerView {
    fn default() -> Self {
        Self {
            eye: Vec3::ZERO,
            prev_eye: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            prev_yaw: 0.0,
            prev_pitch: 0.0,
            vel: Vec3::ZERO,
            grounded: true,
            ground_surface: SurfaceKind::default(),
            crouch: 0.0,
            sliding: false,
            sprinting: false,
            alive: true,
            health: 100.0,
            max_health: 100.0,
            shield: 50.0,
            max_shield: 50.0,
            flashlight: false,
            weapon: WeaponView::default(),
            stride: 0.0,
        }
    }
}
impl Default for HudView {
    fn default() -> Self {
        Self { fab_item: FabItem::Prop(0), god_mode: false, infinite_ammo: false, enemies_passive: false, kills: 0, enemies_alive: 0, props_alive: 0, target_health: None }
    }
}
impl Default for Snapshot {
    fn default() -> Self {
        Self { tick: 0, time: 0.0, time_of_day: 17.5, time_scale: 1.0, player: PlayerView::default(), entities: Vec::new(), lights: Vec::new(), beams: Vec::new(), hud: HudView::default(), stats: SimStats::default(), day_rate: 0.0, wind: Vec2::new(3.0, 1.0) }
    }
}
impl PlayerView {
    /// Unit view direction from yaw/pitch.
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, -cy * cp)
    }
    /// View rotation (camera looks down its local -Z).
    pub fn view_rot(&self) -> Quat {
        Quat::from_rotation_y(-self.yaw) * Quat::from_rotation_x(self.pitch)
    }
}

// ------------------------------------------------------------------------------------------------ machines <-> sim

/// What a machine can know about the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerTarget {
    /// Capsule centre and eye.
    pub pos: Vec3,
    pub eye: Vec3,
    pub vel: Vec3,
    pub alive: bool,
    pub crouched: bool,
    /// 0..1 how easy the player is to see: 1 in daylight or in a lamp pool or with the flashlight on, low in
    /// darkness. Machines scale their sight range by it.
    pub visibility: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostHit {
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub surface: SurfaceKind,
    /// The prop hit, or NONE for terrain / static geometry.
    pub entity: EntityId,
    pub is_player: bool,
}

/// A sound a machine could hear (gunshot, explosion, footstep, impact). `age` in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noise {
    pub pos: Vec3,
    /// Audible radius in metres.
    pub loudness: f32,
    pub age: f32,
    /// True when the player made it (a machine's own shots are not suspicious).
    pub by_player: bool,
}

/// How the machines see and act on the world. Implemented by `kestrel_sim`, consumed by `kestrel_enemies`
/// (and by a mock in its tests). The machines never touch physics directly.
pub trait EnemyHost {
    fn player(&self) -> PlayerTarget;
    /// Ray against terrain, static geometry, props and (when `hit_player`) the player capsule.
    fn raycast(&self, from: Vec3, dir: Vec3, max_t: f32, hit_player: bool) -> Option<HostHit>;
    /// True when nothing solid (terrain, statics, props) lies between the two points.
    fn line_clear(&self, from: Vec3, to: Vec3) -> bool;
    fn ground_height(&self, x: f32, z: f32) -> f32;
    fn ground_normal(&self, x: f32, z: f32) -> Vec3;
    fn ground_surface(&self, x: f32, z: f32) -> SurfaceKind;
    /// Nav grid queries (the sim owns the `nocturne_ai::nav::NavGrid` and keeps it current as props move).
    fn find_path(&self, from: Vec3, to: Vec3, out: &mut Vec<Vec3>) -> bool;
    fn nearest_walkable(&self, p: Vec3, max_radius: f32) -> Option<Vec3>;
    fn walkable_line(&self, from: Vec3, to: Vec3) -> bool;
    fn patrol_points(&self) -> &[Vec3];
    fn noises(&self) -> &[Noise];
    /// Sim seconds, and 0..1 day factor (1 = day) for perception.
    fn time(&self) -> f32;
    fn day_factor(&self) -> f32;
    // --- actions
    /// Hitscan shot: the sim resolves the hit, applies damage and impulse to whatever it strikes (player, prop,
    /// another machine is ignored) and raises the `Tracer` and `Impact` events. Returns the hit point.
    fn fire_hitscan(&mut self, owner: EntityId, kind: TracerKind, from: Vec3, dir: Vec3, damage: f32) -> Vec3;
    /// Physical projectile owned by a machine (the sim simulates it and resolves its hit).
    fn fire_projectile(&mut self, owner: EntityId, kind: ProjectileKind, pos: Vec3, vel: Vec3, damage: f32);
    /// Direct damage (melee pounce, self-destruct blast is `explode`).
    fn damage_player(&mut self, amount: f32, from: Vec3);
    fn explode(&mut self, owner: EntityId, pos: Vec3, radius: f32, strength: f32);
    /// Turn a dead machine's part into a free rigid body with the given velocity. The sim owns it from then on.
    fn spawn_debris(&mut self, model: Model, pos: Vec3, rot: Quat, linvel: Vec3, angvel: Vec3, half_extents: Vec3, mass: f32);
    fn emit(&mut self, ev: GameEvent);
}

/// A machine's hit volume, for the sim's own queries (thrown props, explosions, the Gauntlet shockwave).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnemyVolume {
    pub id: EntityId,
    pub kind: EnemyKind,
    pub center: Vec3,
    pub radius: f32,
    pub vel: Vec3,
}

/// Result of a ray against the machines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnemyRayHit {
    pub id: EntityId,
    pub kind: EnemyKind,
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
    /// The ray struck a weak spot (sensor eye, power cell): the sim multiplies damage.
    pub weak_spot: bool,
}
