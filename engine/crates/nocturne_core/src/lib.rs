//! nocturne_core: the shared contract between every Nocturne crate.
//!
//! Everything here is plain data + small pure helpers. No GPU, no audio, no OS.
//! See docs/ARCHITECTURE.md for conventions (right-handed, +Y up, -Z forward, metres, seconds, kg).
//!
//! Ownership: `geom`, `mesh`, `rng` are FROZEN contract types (additive changes only).
//! `time`, `profiler`, `jobs` are owned by the engine-foundation work.

pub use glam;
pub use glam::{Mat3, Mat4, Quat, Vec2, Vec3, Vec4};

pub mod geom;
pub mod mesh;
pub mod rng;
pub mod profiler;
pub mod time;

pub use geom::{Aabb, Heightfield, Obb, Ray, Transform};
pub use mesh::{MeshData, TextureData, TextureKind};
pub use rng::Rng;

/// What a surface is made of. Shared by physics (friction/restitution defaults), audio (footsteps,
/// impacts), and FX (impact particles, decals).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum SurfaceKind {
    #[default]
    Sand = 0,
    Rock = 1,
    Concrete = 2,
    Metal = 3,
    Wood = 4,
    Rubber = 5,
    /// Machine bodies (drones, walkers, turrets).
    Machine = 6,
    /// Energy shields / plasma.
    Energy = 7,
}

impl SurfaceKind {
    pub const COUNT: usize = 8;
    pub const ALL: [SurfaceKind; 8] = [
        SurfaceKind::Sand,
        SurfaceKind::Rock,
        SurfaceKind::Concrete,
        SurfaceKind::Metal,
        SurfaceKind::Wood,
        SurfaceKind::Rubber,
        SurfaceKind::Machine,
        SurfaceKind::Energy,
    ];
    /// (friction, restitution) defaults.
    pub fn physical(self) -> (f32, f32) {
        match self {
            SurfaceKind::Sand => (0.9, 0.02),
            SurfaceKind::Rock => (0.8, 0.15),
            SurfaceKind::Concrete => (0.75, 0.1),
            SurfaceKind::Metal => (0.45, 0.25),
            SurfaceKind::Wood => (0.6, 0.2),
            SurfaceKind::Rubber => (1.0, 0.6),
            SurfaceKind::Machine => (0.5, 0.2),
            SurfaceKind::Energy => (0.0, 0.0),
        }
    }
}

/// Fixed simulation rate. Gameplay, physics and AI all tick at this rate; rendering interpolates.
pub const SIM_HZ: f32 = 60.0;
pub const SIM_DT: f32 = 1.0 / SIM_HZ;

/// World up.
pub const UP: Vec3 = Vec3::Y;
