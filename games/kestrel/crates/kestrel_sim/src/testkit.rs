//! Synthetic level and input harness for tests and tools: a flat proving ground with a ramp, a low beam, a step, a
//! ledge and a wall, plus the toybox prop definitions. No procedural generation, so worlds build in milliseconds.

use crate::World;
use glam::{Quat, Vec2, Vec3};
use kestrel_proto::*;
use nocturne_core::{Heightfield, MeshData, Obb, SurfaceKind, Transform};
use nocturne_procgen::types::*;

fn box_mesh(h: Vec3) -> MeshData {
    let mut m = MeshData::default();
    for sx in [-1.0f32, 1.0] {
        for sy in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                m.positions.push([sx * h.x, sy * h.y, sz * h.z]);
            }
        }
    }
    m
}

pub fn flat_level() -> LevelDesc {
    let n = 161usize;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-80.0, 0.0, -80.0));
    for iz in 0..n {
        for ix in 0..n {
            let x = -80.0 + ix as f32;
            if x >= 30.0 {
                hf.heights[iz * n + ix] = ((x - 30.0) * 0.364).min(4.0);
            }
        }
    }
    let solid = |c: Vec3, h: Vec3| StaticProp { mesh: 0, material: 0, transform: Transform::from_pos(c), colliders: vec![Obb::axis_aligned(c, h)], surface: SurfaceKind::Concrete, casts_shadow: true, is_terrain: false };
    let statics = vec![
        solid(Vec3::new(-10.0, 1.7, 0.0), Vec3::new(2.0, 0.5, 4.0)), // low beam, underside at 1.2 m
        solid(Vec3::new(0.0, 0.15, -10.0), Vec3::new(3.0, 0.15, 3.0)), // 0.3 m step
        solid(Vec3::new(10.0, 0.5, -10.0), Vec3::new(3.0, 0.5, 3.0)), // 1 m ledge
        solid(Vec3::new(0.0, 2.0, -30.0), Vec3::new(10.0, 2.0, 0.5)), // wall
    ];
    let v = |x, y, z| Vec3::new(x, y, z);
    let def = |kind, shape, density, surface, health, explosive| PropDef { kind, mesh: 0, material: 0, shape, density, surface, health, explosive };
    let prop_defs = vec![
        def(PropKind::WoodCrate, PropShape::Box { half: v(0.5, 0.5, 0.5) }, 500.0, SurfaceKind::Wood, 60.0, false),
        def(PropKind::MetalCrate, PropShape::Box { half: v(0.4, 0.4, 0.4) }, 400.0, SurfaceKind::Metal, 160.0, false),
        def(PropKind::Barrel, PropShape::Box { half: v(0.29, 0.44, 0.29) }, 250.0, SurfaceKind::Metal, 90.0, false),
        def(PropKind::ExplosiveBarrel, PropShape::Box { half: v(0.29, 0.44, 0.29) }, 280.0, SurfaceKind::Metal, 30.0, true),
        def(PropKind::ConcreteBlock, PropShape::Box { half: v(0.3, 0.15, 0.15) }, 2300.0, SurfaceKind::Concrete, 500.0, false),
        def(PropKind::Tire, PropShape::Box { half: v(0.31, 0.11, 0.31) }, 450.0, SurfaceKind::Rubber, 200.0, false),
        def(PropKind::Plank, PropShape::Box { half: v(1.2, 0.025, 0.125) }, 500.0, SurfaceKind::Wood, 40.0, false),
        def(PropKind::Sphere, PropShape::Sphere { radius: 0.5 }, 150.0, SurfaceKind::Rubber, 120.0, false),
        def(PropKind::Cone, PropShape::Box { half: v(0.18, 0.35, 0.18) }, 200.0, SurfaceKind::Rubber, 60.0, false),
        def(PropKind::Pallet, PropShape::Box { half: v(0.6, 0.072, 0.4) }, 450.0, SurfaceKind::Wood, 50.0, false),
        def(PropKind::GasCanister, PropShape::Capsule { radius: 0.1, half_height: 0.35 }, 350.0, SurfaceKind::Metal, 35.0, true),
        def(PropKind::TargetDummy, PropShape::Box { half: v(0.3, 0.86, 0.15) }, 300.0, SurfaceKind::Wood, 140.0, false),
    ];
    let mut parts = PartLibrary::default();
    let mut meshes = vec![NamedMesh { name: "unit".into(), mesh: box_mesh(Vec3::splat(0.5)) }];
    for (i, name) in ["plank_piece0", "plank_piece1", "debris0", "debris1"].iter().enumerate() {
        meshes.push(NamedMesh { name: name.to_string(), mesh: box_mesh(Vec3::new(0.3, 0.02, 0.06)) });
        parts.assemblies.insert(name.to_string(), vec![PartDef { name: "mesh".into(), mesh: i + 1, material: 0, local: Transform::IDENTITY, emissive: 0.0 }]);
    }
    LevelDesc {
        seed: 7,
        heightfield: hf,
        meshes,
        materials: vec![],
        statics,
        scatter: vec![],
        prop_defs,
        dynamics: vec![],
        lights: vec![LightDef { pos: Vec3::new(0.0, 3.0, 0.0), color: [1.0, 0.9, 0.7], intensity: 20.0, radius: 20.0, spot: None, flicker: 0.0 }],
        player_spawn: Transform::from_pos_rot(Vec3::new(0.0, 0.0, 0.0), Quat::IDENTITY),
        enemy_spawns: vec![],
        patrol_points: vec![Vec3::new(10.0, 0.0, 10.0), Vec3::new(-10.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 20.0)],
        points_of_interest: vec![("spawn".into(), Vec3::ZERO)],
        parts,
        water: vec![], // W4-W11
    }
}

/// Index of a prop kind in `flat_level()` (same order as the toybox).
pub const WOOD_CRATE: u16 = 0;
pub const METAL_CRATE: u16 = 1;
pub const BARREL: u16 = 2;
pub const EXPLOSIVE_BARREL: u16 = 3;
pub const CONCRETE_BLOCK: u16 = 4;
pub const GAS_CANISTER: u16 = 10;

/// Drives a `World` with edge-correct input.
pub struct Harness {
    pub w: World,
    pub events: Vec<GameEvent>,
    pub log: Vec<GameEvent>,
    pub held: Buttons,
    pub snap: Snapshot,
}

impl Harness {
    pub fn new() -> Self {
        Self::with_level(&flat_level())
    }
    pub fn with_level(level: &LevelDesc) -> Self {
        let w = World::new(level, level.seed);
        Self { w, events: Vec::new(), log: Vec::new(), held: Buttons(0), snap: Snapshot::default() }
    }
    pub fn input(&self, mv: Vec2, held: u32) -> PlayerInput {
        PlayerInput { move_axis: mv, held: Buttons(held), pressed: Buttons(held & !self.held.0), ..Default::default() }
    }
    pub fn tick_input(&mut self, mut inp: PlayerInput, cmds: &[SandboxCmd]) {
        inp.pressed = Buttons(inp.pressed.0 | (inp.held.0 & !self.held.0));
        self.held = inp.held;
        self.events.clear();
        self.w.tick(&inp, cmds, &mut self.events);
        self.log.extend(self.events.iter().copied());
        self.w.snapshot(&mut self.snap);
    }
    pub fn tick(&mut self, mv: Vec2, held: u32) {
        let inp = PlayerInput { move_axis: mv, held: Buttons(held), ..Default::default() };
        self.tick_input(inp, &[]);
    }
    pub fn run(&mut self, n: usize, mv: Vec2, held: u32) {
        for _ in 0..n {
            self.tick(mv, held);
        }
    }
    pub fn idle(&mut self, n: usize) {
        self.run(n, Vec2::ZERO, 0);
    }
    pub fn cmd(&mut self, c: SandboxCmd) {
        self.tick_input(PlayerInput { held: self.held, ..Default::default() }, &[c]);
    }
    pub fn select(&mut self, k: WeaponKind) {
        let inp = PlayerInput { select_weapon: Some(k), held: self.held, ..Default::default() };
        self.tick_input(inp, &[]);
        self.idle(32);
    }
    pub fn count(&self, f: impl Fn(&GameEvent) -> bool) -> usize {
        self.log.iter().filter(|e| f(e)).count()
    }
    pub fn feet(&self) -> Vec3 {
        self.w.core.feet_pos()
    }
    pub fn set_look(&mut self, yaw: f32, pitch: f32) {
        self.w.core.player.yaw = yaw;
        self.w.core.player.pitch = pitch;
    }
    pub fn teleport(&mut self, feet: Vec3) {
        let yaw = self.w.core.player.yaw;
        self.w.core.place_player(feet, yaw);
    }
}

impl Default for Harness {
    fn default() -> Self {
        Self::new()
    }
}
