//! Procedural PBR texture sets. OWNER: terrain + materials agent.
//!
//! Guide: RodZill4/material-maker. Its generator -> filter -> combiner graph vocabulary shaped `kit` (float
//! fields on the unit torus, tileable by construction); its shader-codegen machinery was not applicable.
//!
//! Texture-space conventions (document for UV authors): image row 0 is the TOP and +V is DOWN the image, which is
//! also the direction weathering runs (rust runs, water stains, drips all flow toward +V). Orient UVs so +V points
//! toward the ground on vertical surfaces. Normal maps are +Y up in image space (OpenGL), derived from the ORM
//! height field (alpha, 0.5 = mean surface); all features are defined in UV units so 256..2048 sizes differ only
//! in micro detail.
//!
//! Layout: `kit` = toolkit, `recipes` = one function per material, this file = public contract.

pub mod kit;
mod recipes;

use crate::types::MaterialDef;
use nocturne_core::{SurfaceKind, TextureData};

/// Every surface look in the game. Add variants freely; do not remove or reorder these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MaterialKind {
    // terrain layers
    Sand,
    Rock,
    PackedDirt,
    // architecture
    Concrete,
    ConcreteStained,
    Asphalt,
    CorrugatedSteel,
    PaintedMetalOlive,
    PaintedMetalOrange,
    PaintedMetalWhite,
    BareMetal,
    RustedMetal,
    GalvanizedSteel,
    HazardStripe,
    // props
    WoodCrate,
    WoodPlank,
    Rubber,
    PlasticRed,
    Canvas,
    // nature
    DesertRock,
    DryBark,
    DryFoliage,
    // machines + weapons
    DroneShell,
    WalkerShell,
    TurretShell,
    WeaponPolymer,
    WeaponMetal,
    DarkGlass,
    // emissive
    EmissivePanel,
    Plasma,
    TargetPaint,
}

const ALL: [MaterialKind; 31] = {
    use MaterialKind::*;
    [
        Sand, Rock, PackedDirt, Concrete, ConcreteStained, Asphalt, CorrugatedSteel, PaintedMetalOlive, PaintedMetalOrange, PaintedMetalWhite, BareMetal, RustedMetal,
        GalvanizedSteel, HazardStripe, WoodCrate, WoodPlank, Rubber, PlasticRed, Canvas, DesertRock, DryBark, DryFoliage, DroneShell, WalkerShell, TurretShell,
        WeaponPolymer, WeaponMetal, DarkGlass, EmissivePanel, Plasma, TargetPaint,
    ]
};

impl MaterialKind {
    /// Stable snake_case name, unique per variant.
    pub fn name(self) -> &'static str {
        use MaterialKind::*;
        match self {
            Sand => "sand",
            Rock => "rock",
            PackedDirt => "packed_dirt",
            Concrete => "concrete",
            ConcreteStained => "concrete_stained",
            Asphalt => "asphalt",
            CorrugatedSteel => "corrugated_steel",
            PaintedMetalOlive => "painted_metal_olive",
            PaintedMetalOrange => "painted_metal_orange",
            PaintedMetalWhite => "painted_metal_white",
            BareMetal => "bare_metal",
            RustedMetal => "rusted_metal",
            GalvanizedSteel => "galvanized_steel",
            HazardStripe => "hazard_stripe",
            WoodCrate => "wood_crate",
            WoodPlank => "wood_plank",
            Rubber => "rubber",
            PlasticRed => "plastic_red",
            Canvas => "canvas",
            DesertRock => "desert_rock",
            DryBark => "dry_bark",
            DryFoliage => "dry_foliage",
            DroneShell => "drone_shell",
            WalkerShell => "walker_shell",
            TurretShell => "turret_shell",
            WeaponPolymer => "weapon_polymer",
            WeaponMetal => "weapon_metal",
            DarkGlass => "dark_glass",
            EmissivePanel => "emissive_panel",
            Plasma => "plasma",
            TargetPaint => "target_paint",
        }
    }
    pub fn all() -> &'static [MaterialKind] {
        &ALL
    }
}

#[derive(Clone, Debug)]
pub struct TextureSet {
    pub albedo: TextureData,
    pub normal: TextureData,
    pub orm: TextureData,
}

/// Generate the tileable albedo / normal / ORM set for a material at `size` x `size`.
/// Normal maps are tangent-space with +Y up (OpenGL), image row 0 at the top. ORM: r = AO, g = roughness,
/// b = metallic, a = height.
pub fn generate(kind: MaterialKind, size: u32, seed: u64) -> TextureSet {
    let n = size.max(8) as usize;
    let s = (seed as u32 ^ (seed >> 32) as u32).wrapping_add((kind as u32).wrapping_mul(0x9E37_79B1)) & 0x00FF_FFFF;
    recipes::build(kind, n, s).finish()
}

/// Texture set plus sensible scalar params (base colour, roughness/metallic multipliers, emissive, uv scale, triplanar, surface).
pub fn material_def(kind: MaterialKind, size: u32, seed: u64) -> MaterialDef {
    use MaterialKind::*;
    let t = generate(kind, size, seed);
    // (uv_scale, triplanar, surface, emissive)
    let (uv_scale, triplanar, surface, emissive): (f32, bool, SurfaceKind, [f32; 3]) = match kind {
        Sand => (0.25, true, SurfaceKind::Sand, [0.0; 3]),
        Rock => (0.2, true, SurfaceKind::Rock, [0.0; 3]),
        PackedDirt => (0.3, true, SurfaceKind::Sand, [0.0; 3]),
        Concrete | ConcreteStained => (0.35, true, SurfaceKind::Concrete, [0.0; 3]),
        Asphalt => (0.3, true, SurfaceKind::Concrete, [0.0; 3]),
        CorrugatedSteel => (1.0, false, SurfaceKind::Metal, [0.0; 3]),
        PaintedMetalOlive | PaintedMetalOrange | PaintedMetalWhite => (1.0, false, SurfaceKind::Metal, [0.0; 3]),
        BareMetal | RustedMetal => (0.5, true, SurfaceKind::Metal, [0.0; 3]),
        GalvanizedSteel => (0.6, true, SurfaceKind::Metal, [0.0; 3]),
        HazardStripe => (1.0, false, SurfaceKind::Metal, [0.0; 3]),
        WoodCrate => (1.0, false, SurfaceKind::Wood, [0.0; 3]),
        WoodPlank => (1.0, false, SurfaceKind::Wood, [0.0; 3]),
        Rubber => (1.0, false, SurfaceKind::Rubber, [0.0; 3]),
        PlasticRed => (1.0, false, SurfaceKind::Rubber, [0.0; 3]),
        Canvas => (1.0, false, SurfaceKind::Rubber, [0.0; 3]),
        DesertRock => (0.4, true, SurfaceKind::Rock, [0.0; 3]),
        DryBark => (1.0, false, SurfaceKind::Wood, [0.0; 3]),
        DryFoliage => (1.0, false, SurfaceKind::Sand, [0.0; 3]),
        DroneShell | WalkerShell | TurretShell => (1.0, false, SurfaceKind::Machine, [0.0; 3]),
        WeaponPolymer => (1.0, false, SurfaceKind::Machine, [0.0; 3]),
        WeaponMetal => (1.0, false, SurfaceKind::Metal, [0.0; 3]),
        DarkGlass => (1.0, false, SurfaceKind::Machine, [0.0; 3]),
        EmissivePanel => (1.0, false, SurfaceKind::Machine, [1.0, 0.82, 0.5]),
        Plasma => (1.0, false, SurfaceKind::Energy, [0.35, 0.8, 1.0]),
        TargetPaint => (1.0, false, SurfaceKind::Metal, [0.0; 3]),
    };
    MaterialDef {
        name: kind.name().to_string(),
        albedo: t.albedo,
        normal: t.normal,
        orm: t.orm,
        base_color: [1.0, 1.0, 1.0, 1.0],
        roughness: 1.0,
        metallic: 1.0,
        emissive,
        uv_scale,
        triplanar,
        surface,
    }
}

/// Generate many materials in parallel (std::thread::scope). Order of the result matches `kinds`.
/// Each material is generated independently from (kind, size, seed), so the output does not depend on scheduling.
pub fn material_defs(kinds: &[MaterialKind], size: u32, seed: u64) -> Vec<MaterialDef> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<MaterialDef>>> = Mutex::new((0..kinds.len()).map(|_| None).collect());
    // heavy materials first would balance better, but dynamic pulling from a shared counter is already close
    let threads = crate::noise::worker_threads().min(kinds.len().max(1));
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= kinds.len() {
                    break;
                }
                let d = material_def(kinds[i], size, seed);
                out.lock().unwrap()[i] = Some(d);
            });
        }
    });
    out.into_inner().unwrap().into_iter().map(|d| d.unwrap()).collect()
}

#[cfg(test)]
mod tests;
