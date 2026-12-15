//! The level description contract: what `generate_level` hands to the game.

use nocturne_core::{Heightfield, MeshData, Obb, SurfaceKind, TextureData, Transform, Vec3};
use nocturne_core::Vec2; // W4-W11
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct LevelGenParams {
    pub seed: u64,
    /// Edge length of every material texture: 256, 512 or 1024.
    pub texture_size: u32,
    /// Heightfield samples per side (513 => 512 m at 1 m cells).
    pub terrain_samples: usize,
    pub erosion_droplets: u32,
}

impl Default for LevelGenParams {
    fn default() -> Self {
        Self { seed: 0x4B45_5354, texture_size: 1024, terrain_samples: 513, erosion_droplets: 120_000 }
    }
}

impl LevelGenParams {
    /// Small + fast settings for tests and quick captures.
    pub fn fast() -> Self {
        Self { texture_size: 256, erosion_droplets: 20_000, ..Self::default() }
    }
}

#[derive(Clone, Debug)]
pub struct NamedMesh {
    pub name: String,
    pub mesh: MeshData,
}

/// One PBR material: three same-sized textures plus scalar params.
#[derive(Clone, Debug)]
pub struct MaterialDef {
    pub name: String,
    pub albedo: TextureData,
    pub normal: TextureData,
    pub orm: TextureData,
    /// Multiplied with the albedo texture (linear).
    pub base_color: [f32; 4],
    /// Multipliers on the ORM texture's roughness / metallic channels.
    pub roughness: f32,
    pub metallic: f32,
    /// Linear emissive colour (multiplied by per-instance emissive strength at draw time).
    pub emissive: [f32; 3],
    /// Texture repeats per metre (triplanar) or per UV unit.
    pub uv_scale: f32,
    /// Sample by world-space triplanar projection instead of mesh UVs.
    pub triplanar: bool,
    pub surface: SurfaceKind,
}

/// A fixed piece of the world. Colliders are world-space boxes (terrain collides via the heightfield instead).
#[derive(Clone, Debug)]
pub struct StaticProp {
    pub mesh: usize,
    pub material: usize,
    pub transform: Transform,
    pub colliders: Vec<Obb>,
    pub surface: SurfaceKind,
    pub casts_shadow: bool,
    pub is_terrain: bool,
}

/// Many instances of one mesh + material, without per-instance colliders (rocks, shrubs, debris).
#[derive(Clone, Debug)]
pub struct ScatterBatch {
    pub mesh: usize,
    pub material: usize,
    pub transforms: Vec<Transform>,
    pub casts_shadow: bool,
    /// Vertex-colour alpha drives wind sway in the vertex shader.
    pub wind: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropKind {
    WoodCrate,
    MetalCrate,
    Barrel,
    ExplosiveBarrel,
    ConcreteBlock,
    Tire,
    Plank,
    Sphere,
    Cone,
    Pallet,
    GasCanister,
    TargetDummy,
}

impl PropKind {
    pub const ALL: [PropKind; 12] = [
        PropKind::WoodCrate,
        PropKind::MetalCrate,
        PropKind::Barrel,
        PropKind::ExplosiveBarrel,
        PropKind::ConcreteBlock,
        PropKind::Tire,
        PropKind::Plank,
        PropKind::Sphere,
        PropKind::Cone,
        PropKind::Pallet,
        PropKind::GasCanister,
        PropKind::TargetDummy,
    ];
}

/// Collision shape of a dynamic prop, in the prop's local space (capsule axis = local Y).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropShape {
    Box { half: Vec3 },
    Sphere { radius: f32 },
    Capsule { radius: f32, half_height: f32 },
}

#[derive(Clone, Debug)]
pub struct PropDef {
    pub kind: PropKind,
    pub mesh: usize,
    pub material: usize,
    pub shape: PropShape,
    /// kg / m^3
    pub density: f32,
    pub surface: SurfaceKind,
    pub health: f32,
    pub explosive: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct DynamicSpawn {
    pub kind: PropKind,
    pub transform: Transform,
}

#[derive(Clone, Copy, Debug)]
pub struct LightDef {
    pub pos: Vec3,
    /// Linear RGB.
    pub color: [f32; 3],
    /// Luminous intensity scale (engine units; ~1..50 for lamps).
    pub intensity: f32,
    /// Hard cutoff radius in metres.
    pub radius: f32,
    /// (direction, inner cone half-angle rad, outer cone half-angle rad)
    pub spot: Option<(Vec3, f32, f32)>,
    /// 0 = steady, 1 = heavy flicker.
    pub flicker: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EnemyKind {
    Drone,
    Walker,
    Turret,
}

#[derive(Clone, Copy, Debug)]
pub struct EnemySpawn {
    pub kind: EnemyKind,
    pub pos: Vec3,
}

/// A multi-part object (enemy, weapon viewmodel, projectile): named parts, each a mesh + material + local transform.
#[derive(Clone, Debug)]
pub struct PartDef {
    pub name: String,
    pub mesh: usize,
    pub material: usize,
    /// Rest pose relative to the object's root.
    pub local: Transform,
    /// Emissive strength for glowing parts (0 = none).
    pub emissive: f32,
}

/// Assemblies by name: "drone", "walker", "turret", "vm_rifle", "vm_scattergun", "vm_launcher", "vm_gauntlet",
/// "vm_fabricator", "grenade", "plasma_bolt", plus loose debris meshes.
#[derive(Clone, Debug, Default)]
pub struct PartLibrary {
    pub assemblies: HashMap<String, Vec<PartDef>>,
    /// Named attachment points per assembly, relative to the assembly root.
    /// e.g. sockets["vm_rifle"] = [("muzzle", ..), ("grip", ..)], sockets["walker"] = [("hip0", ..), ...],
    /// sockets["turret"] = [("yaw_pivot", ..), ("pitch_pivot", ..), ("muzzle", ..)].
    pub sockets: HashMap<String, Vec<(String, Transform)>>,
    /// Numeric metadata the game needs to animate parts, e.g. "walker.leg_upper_len" = 0.55.
    pub scalars: HashMap<String, f32>,
}

impl PartLibrary {
    pub fn socket(&self, assembly: &str, name: &str) -> Option<Transform> {
        self.sockets.get(assembly)?.iter().find(|(n, _)| n == name).map(|(_, t)| *t)
    }
    pub fn scalar(&self, key: &str) -> Option<f32> {
        self.scalars.get(key).copied()
    }
}

#[derive(Clone, Debug)]
pub struct LevelDesc {
    pub seed: u64,
    pub heightfield: Heightfield,
    pub meshes: Vec<NamedMesh>,
    pub materials: Vec<MaterialDef>,
    pub statics: Vec<StaticProp>,
    pub scatter: Vec<ScatterBatch>,
    pub prop_defs: Vec<PropDef>,
    pub dynamics: Vec<DynamicSpawn>,
    pub lights: Vec<LightDef>,
    pub player_spawn: Transform,
    pub enemy_spawns: Vec<EnemySpawn>,
    pub patrol_points: Vec<Vec3>,
    pub points_of_interest: Vec<(String, Vec3)>,
    pub parts: PartLibrary,
    pub water: Vec<WaterVolume>, // W4-W11
}

/// One still body of water placed by the level generator. // W4-W11
#[derive(Clone, Copy, Debug, PartialEq)] // W4-W11
pub struct WaterVolume { // W4-W11
    /// World XZ centre (y is unused; see `level`). // W4-W11
    pub center: Vec3, // W4-W11
    /// Half-size on the XZ plane, metres. // W4-W11
    pub half_extent: Vec2, // W4-W11
    /// World height of the still water surface, metres. // W4-W11
    pub level: f32, // W4-W11
    /// Water depth below the surface, metres. // W4-W11
    pub depth: f32, // W4-W11
} // W4-W11

impl LevelDesc {
    pub fn mesh_index(&self, name: &str) -> Option<usize> {
        self.meshes.iter().position(|m| m.name == name)
    }
    pub fn material_index(&self, name: &str) -> Option<usize> {
        self.materials.iter().position(|m| m.name == name)
    }
    pub fn prop_def(&self, kind: PropKind) -> Option<&PropDef> {
        self.prop_defs.iter().find(|p| p.kind == kind)
    }
}
