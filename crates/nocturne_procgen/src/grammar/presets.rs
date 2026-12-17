//! Flagship pure-data blueprint recipes: two 500 m × 500 m cities and one 100 m ruined arena.
//!
//! No geometry code lives here. Every preset is composed solely of `SiteBlueprint` data and a
//! custom `MaterialBlueprint` palette.

use super::blueprint::*;
use crate::texgen::graph::{LaneStripe, MaterialBlueprint, PatternLayer, WearLayer};

fn tier(
    sx: f32,
    sz: f32,
    height_m: f32,
    stories: u32,
    shape: FootprintShape,
) -> MassingTier {
    MassingTier {
        footprint_scale: [sx, sz],
        height_m,
        stories,
        taper: 0.0,
        cantilever_m: 0.0,
        shape,
    }
}

fn jettied_tier(
    sx: f32,
    sz: f32,
    height_m: f32,
    stories: u32,
    cantilever_m: f32,
) -> MassingTier {
    MassingTier {
        footprint_scale: [sx, sz],
        height_m,
        stories,
        taper: 0.0,
        cantilever_m,
        shape: FootprintShape::Rect,
    }
}

#[allow(clippy::too_many_arguments)]
fn facade(
    bay_width_m: f32,
    story_height_m: f32,
    aperture: ApertureKind,
    wall_mat: u16,
    trim_mat: u16,
    window_mat: u16,
    accent_mat: u16,
) -> FacadeRule {
    FacadeRule {
        bay_width_m,
        story_height_m,
        pier_width_m: 0.42,
        pier_depth_m: 0.14,
        aperture,
        window_recess_m: 0.24,
        mullion_cols: 2,
        mullion_rows: 2,
        cornice_height_m: 0.5,
        cornice_outset_m: 0.34,
        balcony_every_n_floors: 0,
        buttress_depth_m: 0.0,
        pipe_conduit_density: 0.0,
        timber_framing: false,
        neon_trim_color: None,
        fin_depth_m: 0.0,
        spandrel_depth_m: 0.0,
        sky_lobby_every_n_floors: 0,
        x_bracing: false,
        recessed_balcony_depth_m: 0.0,
        ac_unit_density: 0.0,
        fire_escape: false,
        external_elevator: false,
        lit_window_mat: None,
        bevel_m: 0.035,
        wall_mat: MatSlot(wall_mat),
        trim_mat: MatSlot(trim_mat),
        window_mat: MatSlot(window_mat),
        accent_mat: MatSlot(accent_mat),
    }
}

/// Custom sci-fi rain-slicked metropolis material palette (slot indices match the preset).
pub fn cyberpunk_materials() -> Vec<MaterialBlueprint> {
    vec![
        MaterialBlueprint {
            name: "cyber_concrete_dark".into(),
            base_color: [0.50, 0.54, 0.62],
            // Calibrated with palette_tuning(d.roughness = 1.34): wet runoff streaks read 0.26,
            // porous dry concrete reads 0.86 in the final ORM roughness channel.
            roughness: 0.35,
            metallic: 0.08,
            emissive_strength: 0.0,
            pattern: PatternLayer::WeatheredConcrete {
                panel_cols: 4,
                panel_rows: 3,
                joint_depth: 0.90,
                grime: 0.92,
                bolts: true,
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.06 }],
            seed: 0xC0DE_0001,
        },
        MaterialBlueprint {
            name: "cyber_brushed_steel".into(),
            base_color: [0.48, 0.52, 0.60],
            roughness: 0.44,
            metallic: 0.92,
            emissive_strength: 0.0,
            pattern: PatternLayer::IndustrialSteel {
                ribs: 0,
                panel_cols: 4,
                panel_rows: 2,
                riveted: true,
            },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.35, exposed_metallic: true },
                WearLayer::CavityGrime { strength: 0.45, color: [0.06, 0.07, 0.09] },
                WearLayer::VerticalStreaks { density: 0.18, color: [0.14, 0.10, 0.07] },
            ],
            seed: 0xC0DE_0002,
        },
        MaterialBlueprint {
            name: "cyber_curtain_glass".into(),
            base_color: [0.36, 0.44, 0.56],
            roughness: 0.06,
            metallic: 0.35,
            emissive_strength: 0.85,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 6,
                rows: 4,
                mullion_w: 0.09,
                lit_ratio: 0.19,
                warm_color: [1.0, 0.76, 0.46],
                cool_color: [0.34, 0.74, 1.0],
                neon_accent: [0.22, 0.88, 1.0],
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.04 }],
            seed: 0xC0DE_0003,
        },
        MaterialBlueprint {
            name: "cyber_neon_magenta".into(),
            base_color: [1.0, 1.0, 1.0],
            roughness: 0.55,
            metallic: 0.35,
            emissive_strength: 3.2,
            pattern: PatternLayer::NeonSignage {
                bars: 3,
                glyphs: 8,
                primary_rgb: [1.0, 0.08, 0.60],
                secondary_rgb: [0.04, 0.88, 1.0],
                frame_metal: true,
            },
            wear: vec![],
            seed: 0xC0DE_0004,
        },
        MaterialBlueprint {
            name: "cyber_wet_asphalt".into(),
            base_color: [0.52, 0.55, 0.62],
            roughness: 0.46,
            metallic: 0.06,
            emissive_strength: 0.0,
            pattern: PatternLayer::AsphaltTarmac {
                aggregate_scale: 48.0,
                crack_density: 0.22,
                lane_stripe: Some(LaneStripe { width: 0.075, dash_len: 0.25, color: [0.86, 0.74, 0.30] }),
                wet_puddle_bias: 0.82,
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.08 }],
            seed: 0xC0DE_0005,
        },
        MaterialBlueprint {
            name: "cyber_sidewalk_concrete".into(),
            base_color: [0.55, 0.58, 0.65],
            roughness: 0.35,
            metallic: 0.05,
            emissive_strength: 0.0,
            pattern: PatternLayer::WeatheredConcrete {
                panel_cols: 4,
                panel_rows: 4,
                joint_depth: 0.82,
                grime: 0.58,
                bolts: false,
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.06 }],
            seed: 0xC0DE_0006,
        },
        MaterialBlueprint {
            name: "cyber_plaza_plates".into(),
            base_color: [0.28, 0.33, 0.41],
            roughness: 0.42,
            metallic: 0.30,
            emissive_strength: 0.0,
            pattern: PatternLayer::PanelGrid { cols: 5, rows: 5, bevel: 0.08, seam_depth: 0.38, jitter: 0.16 },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.8, exposed_metallic: true },
                WearLayer::CavityGrime { strength: 0.5, color: [0.04, 0.05, 0.07] },
            ],
            seed: 0xC0DE_0007,
        },
        MaterialBlueprint {
            name: "cyber_roof_dark".into(),
            base_color: [0.22, 0.25, 0.30],
            roughness: 0.64,
            metallic: 0.42,
            emissive_strength: 0.0,
            pattern: PatternLayer::PanelGrid { cols: 8, rows: 6, bevel: 0.05, seam_depth: 0.28, jitter: 0.10 },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.7, exposed_metallic: true },
                WearLayer::VerticalStreaks { density: 0.4, color: [0.08, 0.09, 0.11] },
            ],
            seed: 0xC0DE_0008,
        },
        MaterialBlueprint {
            name: "cyber_neon_cyan".into(),
            base_color: [1.0, 1.0, 1.0],
            roughness: 0.55,
            metallic: 0.35,
            emissive_strength: 3.2,
            pattern: PatternLayer::NeonSignage {
                bars: 5,
                glyphs: 7,
                primary_rgb: [0.04, 0.94, 1.0],
                secondary_rgb: [1.0, 0.68, 0.14],
                frame_metal: true,
            },
            wear: vec![],
            seed: 0xC0DE_0009,
        },
        MaterialBlueprint {
            name: "cyber_hazard_metal".into(),
            base_color: [0.70, 0.58, 0.22],
            roughness: 0.46,
            metallic: 0.68,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 6.0, scale_y: 2.0, warp: 0.22 },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.8, exposed_metallic: true },
                WearLayer::CavityGrime { strength: 0.55, color: [0.10, 0.08, 0.06] },
            ],
            seed: 0xC0DE_000A,
        },
        MaterialBlueprint {
            name: "cyber_office_glass".into(),
            base_color: [0.38, 0.44, 0.54],
            roughness: 0.06,
            metallic: 0.35,
            emissive_strength: 0.85,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 5,
                rows: 4,
                mullion_w: 0.10,
                lit_ratio: 0.20,
                warm_color: [1.0, 0.80, 0.52],
                cool_color: [0.30, 0.76, 1.0],
                neon_accent: [0.28, 0.88, 1.0],
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.04 }],
            seed: 0xC0DE_000B,
        },
        MaterialBlueprint {
            name: "cyber_concrete_light".into(),
            base_color: [0.68, 0.71, 0.78],
            // Final ORM roughness spans 0.26 (wet runoff) .. 0.86 (dry porous concrete).
            roughness: 0.35,
            metallic: 0.05,
            emissive_strength: 0.0,
            pattern: PatternLayer::WeatheredConcrete {
                panel_cols: 3,
                panel_rows: 2,
                joint_depth: 0.86,
                grime: 0.82,
                bolts: true,
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.06 }],
            seed: 0xC0DE_000C,
        },
        MaterialBlueprint {
            name: "cyber_dark_metal".into(),
            base_color: [0.30, 0.33, 0.40],
            roughness: 0.46,
            metallic: 0.90,
            emissive_strength: 0.0,
            pattern: PatternLayer::IndustrialSteel {
                ribs: 20,
                panel_cols: 4,
                panel_rows: 3,
                riveted: true,
            },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.45, exposed_metallic: true },
                WearLayer::CavityGrime { strength: 0.45, color: [0.05, 0.06, 0.08] },
                WearLayer::VerticalStreaks { density: 0.28, color: [0.17, 0.11, 0.07] },
                WearLayer::MicroRoughness { amplitude: 0.08 },
            ],
            seed: 0xC0DE_000D,
        },
        MaterialBlueprint {
            name: "cyber_road_paint".into(),
            base_color: [0.95, 0.78, 0.26],
            roughness: 0.60,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::AsphaltTarmac {
                aggregate_scale: 64.0,
                crack_density: 0.12,
                lane_stripe: None,
                wet_puddle_bias: 0.12,
            },
            wear: vec![WearLayer::CavityGrime { strength: 0.5, color: [0.10, 0.10, 0.11] }],
            seed: 0xC0DE_000E,
        },
        MaterialBlueprint {
            name: "cyber_banner_fabric".into(),
            base_color: [0.36, 0.12, 0.30],
            roughness: 0.88,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 18.0, scale_y: 18.0, warp: 0.35 },
            wear: vec![WearLayer::VerticalStreaks { density: 0.35, color: [0.10, 0.07, 0.10] }],
            seed: 0xC0DE_0000,
        },
        MaterialBlueprint {
            name: "cyber_neon_amber".into(),
            base_color: [1.0, 1.0, 1.0],
            roughness: 0.55,
            metallic: 0.30,
            emissive_strength: 3.2,
            pattern: PatternLayer::NeonSignage {
                bars: 4,
                glyphs: 7,
                primary_rgb: [1.0, 0.54, 0.06],
                secondary_rgb: [1.0, 0.10, 0.16],
                frame_metal: true,
            },
            wear: vec![],
            seed: 0xC0DE_000F,
        },
        MaterialBlueprint {
            name: "cyber_neon_vermilion".into(),
            base_color: [1.0, 1.0, 1.0],
            roughness: 0.55,
            metallic: 0.30,
            emissive_strength: 3.2,
            pattern: PatternLayer::NeonSignage {
                bars: 3,
                glyphs: 8,
                primary_rgb: [1.0, 0.12, 0.16],
                secondary_rgb: [1.0, 0.72, 0.16],
                frame_metal: true,
            },
            wear: vec![],
            seed: 0xC0DE_0010,
        },
        MaterialBlueprint {
            name: "cyber_storefront_glass".into(),
            base_color: [0.94, 0.88, 0.78],
            roughness: 0.12,
            metallic: 0.28,
            emissive_strength: 1.35,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 4,
                rows: 2,
                mullion_w: 0.09,
                lit_ratio: 0.74,
                warm_color: [1.0, 0.72, 0.38],
                cool_color: [0.46, 0.78, 0.96],
                neon_accent: [1.0, 0.42, 0.20],
            },
            wear: vec![],
            seed: 0xC0DE_0011,
        },
        MaterialBlueprint {
            name: "cyber_lane_paint".into(),
            base_color: [0.92, 0.94, 0.96],
            roughness: 0.55,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::AsphaltTarmac {
                aggregate_scale: 64.0,
                crack_density: 0.10,
                lane_stripe: None,
                wet_puddle_bias: 0.12,
            },
            wear: vec![WearLayer::CavityGrime { strength: 0.45, color: [0.12, 0.12, 0.13] }],
            seed: 0xC0DE_0012,
        },
        MaterialBlueprint {
            name: "cyber_apartment_glass".into(),
            base_color: [0.36, 0.40, 0.48],
            roughness: 0.06,
            metallic: 0.35,
            emissive_strength: 0.85,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 4,
                rows: 4,
                mullion_w: 0.11,
                lit_ratio: 0.21,
                warm_color: [1.0, 0.70, 0.38],
                cool_color: [0.40, 0.72, 0.96],
                neon_accent: [1.0, 0.34, 0.56],
            },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.04 }],
            seed: 0xC0DE_0013,
        },
    ]
}

fn cyber_facade(
    bay: f32,
    story: f32,
    aperture: ApertureKind,
    upper: bool,
    neon: Option<[f32; 3]>,
    window_mat: u16,
) -> FacadeRule {
    let mut f = facade(bay, story, aperture, 0, 12, window_mat, 3);
    f.pier_width_m = if upper { 0.42 } else { 0.58 };
    f.pier_depth_m = if upper { 0.36 } else { 0.44 };
    f.window_recess_m = if matches!(aperture, ApertureKind::CurtainGlassBay) { 0.40 } else { 0.46 };
    f.mullion_cols = if matches!(aperture, ApertureKind::CurtainGlassBay) { 3 } else { 2 };
    f.mullion_rows = 1;
    f.cornice_height_m = if upper { 0.48 } else { 0.78 };
    f.cornice_outset_m = if upper { 0.42 } else { 0.52 };
    f.balcony_every_n_floors = 0;
    f.pipe_conduit_density = if upper { 0.45 } else { 0.62 };
    f.ac_unit_density = if upper { 0.34 } else { 0.45 };
    f.timber_framing = false;
    f.neon_trim_color = neon;
    // True 3D recessed architectural depth: protruding fins + protruding floor spandrels + selective lit rooms.
    f.fin_depth_m = if upper { 0.44 } else { 0.52 };
    f.spandrel_depth_m = if upper { 0.32 } else { 0.38 };
    f.lit_window_mat = Some(MatSlot(17));
    f
}

/// 500 m × 500 m night sci-fi metropolis blueprint with wall-to-wall blocks and grounded verticality.
pub fn cyberpunk_metropolis_500m(seed: u64) -> SiteBlueprint {
    let magenta = [1.0, 0.16, 0.60];
    let cyan = [0.10, 0.84, 1.0];
    let amber = [1.0, 0.56, 0.12];
    let archetypes = vec![
        // 0: ARCHETYPE 1 (Hero) — Corporate Glass Spire Megatower (Arasaka / Militech style).
        ArchitectureBlueprint {
            name: "Neon Corporate Megatower".into(),
            tiers: vec![
                tier(1.30, 2.14, 26.0, 6, FootprintShape::ChamferedOctagon),
                tier(1.06, 1.78, 30.0, 6, FootprintShape::ChamferedOctagon),
                tier(0.82, 1.40, 28.0, 6, FootprintShape::ChamferedOctagon),
                tier(0.56, 0.98, 22.0, 5, FootprintShape::Rect),
            ],
            ground_facade: {
                let mut f = cyber_facade(4.6, 4.4, ApertureKind::CurtainGlassBay, false, Some(cyan), 2);
                f.trim_mat = MatSlot(1); // brushed titanium fins
                f.fin_depth_m = 0.58;
                f.spandrel_depth_m = 0.38;
                f.sky_lobby_every_n_floors = 5;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(4.2, 4.2, ApertureKind::CurtainGlassBay, true, Some(cyan), 2);
                f.trim_mat = MatSlot(1); // vertical titanium fins
                f.fin_depth_m = 0.52;
                f.spandrel_depth_m = 0.34;
                f.window_recess_m = 0.45;
                f.sky_lobby_every_n_floors = 5;
                f
            },
            roof: RoofRule::AngledCrown { slant_height_m: 11.5, twin_spires: true, helipad: true },
            enterable_ground_floor: false,
            door_width_m: 2.4,
            door_height_m: 3.4,
            seed: seed ^ 0x1001,
        },
        // 1: Corporate lobby / arcade hero enterable.
        ArchitectureBlueprint {
            name: "Skyline Corporate Lobby".into(),
            tiers: vec![
                tier(1.34, 1.53, 13.4, 3, FootprintShape::Rect),
                tier(1.02, 1.19, 12.0, 3, FootprintShape::ChamferedOctagon),
            ],
            ground_facade: cyber_facade(3.8, 4.3, ApertureKind::ArcadeColonnade, false, Some(cyan), 17),
            upper_facade: {
                let mut f = cyber_facade(3.8, 3.8, ApertureKind::CurtainGlassBay, true, None, 2);
                f.trim_mat = MatSlot(1);
                f
            },
            roof: RoofRule::AngledCrown { slant_height_m: 4.5, twin_spires: false, helipad: true },
            enterable_ground_floor: true,
            door_width_m: 2.2,
            door_height_m: 3.0,
            seed: seed ^ 0x1002,
        },
        // 2: Neon arcade block hero enterable (Streetfront Mid-Rise).
        ArchitectureBlueprint {
            name: "Neon Arcade Block".into(),
            tiers: vec![
                tier(1.24, 1.40, 16.8, 4, FootprintShape::Rect),
                tier(0.96, 1.14, 12.6, 3, FootprintShape::Rect),
            ],
            ground_facade: {
                let mut f = cyber_facade(3.6, 4.2, ApertureKind::NeonSignBay, false, Some(magenta), 19);
                f.ac_unit_density = 0.75;
                f.pipe_conduit_density = 0.75;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(3.6, 3.6, ApertureKind::NeonSignBay, true, Some(magenta), 19);
                f.ac_unit_density = 0.85;
                f.fire_escape = true;
                f
            },
            roof: RoofRule::RooftopMechanical { antennas: 2, cooling_towers: 1, helipad: false },
            enterable_ground_floor: true,
            door_width_m: 2.0,
            door_height_m: 2.9,
            seed: seed ^ 0x1003,
        },
        // 3: Vendor / market hall hero enterable.
        ArchitectureBlueprint {
            name: "Vendor Market Hall".into(),
            tiers: vec![tier(1.20, 1.32, 12.6, 3, FootprintShape::Rect)],
            ground_facade: {
                let mut f = cyber_facade(3.4, 4.2, ApertureKind::NeonSignBay, false, Some(amber), 19);
                f.ac_unit_density = 0.80;
                f.pipe_conduit_density = 0.80;
                f
            },
            upper_facade: cyber_facade(3.4, 3.6, ApertureKind::RecessedRectWindow, true, None, 19),
            roof: RoofRule::FlatParapet,
            enterable_ground_floor: true,
            door_width_m: 2.1,
            door_height_m: 2.8,
            seed: seed ^ 0x1004,
        },
        // 4: ARCHETYPE 1 — Corporate Glass Spire (Arasaka / Militech chamfered curtain-wall spire).
        ArchitectureBlueprint {
            name: "Commercial Canyon Tower".into(),
            tiers: vec![
                tier(1.04, 1.77, 22.0, 5, FootprintShape::ChamferedOctagon),
                tier(0.86, 1.48, 20.0, 5, FootprintShape::ChamferedOctagon),
                tier(0.64, 1.10, 16.0, 4, FootprintShape::ChamferedOctagon),
            ],
            ground_facade: {
                let mut f = cyber_facade(4.0, 4.3, ApertureKind::NeonSignBay, false, Some(cyan), 2);
                f.trim_mat = MatSlot(1);
                f.fin_depth_m = 0.50;
                f.spandrel_depth_m = 0.34;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(3.8, 3.8, ApertureKind::CurtainGlassBay, true, Some(cyan), 2);
                f.trim_mat = MatSlot(1);
                f.fin_depth_m = 0.48;
                f.spandrel_depth_m = 0.32;
                f.window_recess_m = 0.44;
                f.sky_lobby_every_n_floors = 5;
                f
            },
            roof: RoofRule::AngledCrown { slant_height_m: 7.5, twin_spires: true, helipad: false },
            enterable_ground_floor: false,
            door_width_m: 2.0,
            door_height_m: 2.9,
            seed: seed ^ 0x1005,
        },
        // 5: ARCHETYPE 1b — Slender Corporate Office Spire with sky-lobby & helipad crown.
        ArchitectureBlueprint {
            name: "Slender Office Tower".into(),
            tiers: vec![
                tier(0.88, 1.53, 20.0, 5, FootprintShape::Rect),
                tier(0.74, 1.29, 18.0, 5, FootprintShape::ChamferedOctagon),
                tier(0.56, 0.98, 16.0, 4, FootprintShape::ChamferedOctagon),
                tier(0.40, 0.72, 11.0, 3, FootprintShape::Rect),
            ],
            ground_facade: {
                let mut f = cyber_facade(3.8, 4.2, ApertureKind::NeonSignBay, false, Some(amber), 10);
                f.trim_mat = MatSlot(1);
                f.fin_depth_m = 0.46;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(3.6, 3.8, ApertureKind::CurtainGlassBay, true, None, 10);
                f.trim_mat = MatSlot(1);
                f.fin_depth_m = 0.44;
                f.spandrel_depth_m = 0.30;
                f.sky_lobby_every_n_floors = 5;
                f
            },
            roof: RoofRule::AngledCrown { slant_height_m: 6.0, twin_spires: false, helipad: true },
            enterable_ground_floor: false,
            door_width_m: 1.9,
            door_height_m: 2.8,
            seed: seed ^ 0x1006,
        },
        // 6: ARCHETYPE 2b — Brutalist Residential Apartment Stack (deep 0.75m recessed balconies).
        ArchitectureBlueprint {
            name: "Residential Stack".into(),
            tiers: vec![
                tier(0.96, 1.69, 16.0, 4, FootprintShape::Rect),
                tier(0.80, 1.44, 14.0, 4, FootprintShape::Rect),
            ],
            ground_facade: {
                let mut f = cyber_facade(3.6, 4.0, ApertureKind::NeonSignBay, false, Some(amber), 19);
                f.wall_mat = MatSlot(11); // concrete
                f.recessed_balcony_depth_m = 0.75;
                f.spandrel_depth_m = 0.36;
                f.fin_depth_m = 0.48;
                f.ac_unit_density = 0.55;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(3.6, 3.4, ApertureKind::RecessedRectWindow, true, None, 19);
                f.wall_mat = MatSlot(11);
                f.recessed_balcony_depth_m = 0.75;
                f.spandrel_depth_m = 0.36;
                f.fin_depth_m = 0.48;
                f
            },
            roof: RoofRule::RooftopMechanical { antennas: 1, cooling_towers: 2, helipad: false },
            enterable_ground_floor: false,
            door_width_m: 1.8,
            door_height_m: 2.7,
            seed: seed ^ 0x1007,
        },
        // 7: ARCHETYPE 3 — Dense Night-City Streetfront Mid-Rise (awnings, AC units, fire escape, conduits, neon blades).
        ArchitectureBlueprint {
            name: "Alley Tenement".into(),
            tiers: vec![
                tier(0.86, 1.52, 13.5, 4, FootprintShape::Rect),
                tier(0.74, 1.32, 9.5, 3, FootprintShape::Rect),
            ],
            ground_facade: {
                let mut f = cyber_facade(3.4, 3.9, ApertureKind::NeonSignBay, false, Some(magenta), 19);
                f.ac_unit_density = 0.90;
                f.pipe_conduit_density = 0.90;
                f.fire_escape = true;
                f.fin_depth_m = 0.38;
                f.spandrel_depth_m = 0.32;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(3.4, 3.2, ApertureKind::NeonSignBay, true, Some(amber), 19);
                f.ac_unit_density = 0.92;
                f.pipe_conduit_density = 0.85;
                f.fire_escape = true;
                f.fin_depth_m = 0.36;
                f.spandrel_depth_m = 0.30;
                f
            },
            roof: RoofRule::RooftopMechanical { antennas: 2, cooling_towers: 1, helipad: false },
            enterable_ground_floor: false,
            door_width_m: 1.7,
            door_height_m: 2.6,
            seed: seed ^ 0x1008,
        },
        // 8: ARCHETYPE 2 — Brutalist Concrete Megablock (battered pylons, X-bracing exoskeleton, 0.78m balconies, cooling towers).
        ArchitectureBlueprint {
            name: "Brutalist Megablock".into(),
            tiers: vec![
                MassingTier {
                    footprint_scale: [1.10, 1.85],
                    height_m: 22.0,
                    stories: 5,
                    taper: 0.45,
                    cantilever_m: 0.0,
                    shape: FootprintShape::Rect,
                },
                MassingTier {
                    footprint_scale: [0.92, 1.56],
                    height_m: 18.0,
                    stories: 5,
                    taper: 0.30,
                    cantilever_m: 0.0,
                    shape: FootprintShape::Rect,
                },
            ],
            ground_facade: {
                let mut f = cyber_facade(4.2, 4.2, ApertureKind::RecessedRectWindow, false, Some(amber), 19);
                f.wall_mat = MatSlot(11); // raw brutalist concrete
                f.trim_mat = MatSlot(12); // heavy dark steel exoskeleton
                f.pier_width_m = 0.76;
                f.fin_depth_m = 0.62;
                f.spandrel_depth_m = 0.42;
                f.recessed_balcony_depth_m = 0.78;
                f.x_bracing = true;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(4.2, 3.6, ApertureKind::RecessedRectWindow, true, None, 19);
                f.wall_mat = MatSlot(11);
                f.trim_mat = MatSlot(12);
                f.pier_width_m = 0.68;
                f.fin_depth_m = 0.58;
                f.spandrel_depth_m = 0.40;
                f.recessed_balcony_depth_m = 0.78;
                f.x_bracing = true;
                f
            },
            roof: RoofRule::RooftopMechanical { antennas: 2, cooling_towers: 3, helipad: false },
            enterable_ground_floor: false,
            door_width_m: 1.9,
            door_height_m: 2.8,
            seed: seed ^ 0x1009,
        },
        // 9: ARCHETYPE 4 — Industrial Cyber-Tech Hub (ribbed dark steel, external glass elevator, exhaust ducts, holo truss).
        ArchitectureBlueprint {
            name: "Perimeter Foundry".into(),
            tiers: vec![
                tier(1.24, 1.95, 14.0, 3, FootprintShape::Rect),
                tier(0.98, 1.56, 12.0, 3, FootprintShape::Rect),
            ],
            ground_facade: {
                let mut f = cyber_facade(3.8, 4.2, ApertureKind::IndustrialVent, false, Some(cyan), 10);
                f.wall_mat = MatSlot(12); // ribbed dark steel cladding
                f.trim_mat = MatSlot(1);  // brushed steel frames
                f.fin_depth_m = 0.46;
                f.spandrel_depth_m = 0.36;
                f.pipe_conduit_density = 0.95;
                f.external_elevator = true;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(3.8, 3.8, ApertureKind::IndustrialVent, true, None, 10);
                f.wall_mat = MatSlot(12);
                f.trim_mat = MatSlot(1);
                f.fin_depth_m = 0.44;
                f.spandrel_depth_m = 0.34;
                f.pipe_conduit_density = 0.90;
                f.external_elevator = true;
                f
            },
            roof: RoofRule::RooftopMechanical { antennas: 3, cooling_towers: 2, helipad: false },
            enterable_ground_floor: false,
            door_width_m: 1.9,
            door_height_m: 2.8,
            seed: seed ^ 0x100A,
        },
        // 10: Industrial depot shed (Cyber-Tech substation).
        ArchitectureBlueprint {
            name: "Perimeter Depot".into(),
            tiers: vec![tier(1.16, 1.82, 9.5, 2, FootprintShape::Rect)],
            ground_facade: {
                let mut f = cyber_facade(3.8, 4.2, ApertureKind::IndustrialVent, false, Some(amber), 10);
                f.wall_mat = MatSlot(12);
                f.trim_mat = MatSlot(1);
                f.pipe_conduit_density = 0.90;
                f.ac_unit_density = 0.65;
                f
            },
            upper_facade: cyber_facade(3.8, 3.4, ApertureKind::IndustrialVent, true, None, 10),
            roof: RoofRule::RooftopMechanical { antennas: 3, cooling_towers: 1, helipad: false },
            enterable_ground_floor: false,
            door_width_m: 1.9,
            door_height_m: 2.7,
            seed: seed ^ 0x100B,
        },
        // 11: ARCHETYPE 4b — Cyber-Tech Core Tower (ribbed steel, external glass elevator shaft, sky-lobby, holo roof truss).
        ArchitectureBlueprint {
            name: "Telecom Highrise".into(),
            tiers: vec![
                tier(0.86, 1.48, 20.0, 5, FootprintShape::Rect),
                tier(0.72, 1.22, 18.0, 5, FootprintShape::Rect),
                tier(0.54, 0.92, 14.0, 4, FootprintShape::ChamferedOctagon),
            ],
            ground_facade: {
                let mut f = cyber_facade(3.8, 4.2, ApertureKind::NeonSignBay, false, Some(cyan), 10);
                f.wall_mat = MatSlot(12);
                f.trim_mat = MatSlot(1);
                f.external_elevator = true;
                f.pipe_conduit_density = 0.85;
                f
            },
            upper_facade: {
                let mut f = cyber_facade(3.8, 3.6, ApertureKind::IndustrialVent, true, Some(cyan), 10);
                f.wall_mat = MatSlot(12);
                f.trim_mat = MatSlot(1);
                f.fin_depth_m = 0.48;
                f.spandrel_depth_m = 0.34;
                f.sky_lobby_every_n_floors = 5;
                f.external_elevator = true;
                f.pipe_conduit_density = 0.85;
                f
            },
            roof: RoofRule::RooftopMechanical { antennas: 3, cooling_towers: 2, helipad: false },
            enterable_ground_floor: false,
            door_width_m: 1.8,
            door_height_m: 2.8,
            seed: seed ^ 0x100C,
        },
    ];

    SiteBlueprint {
        name: "cyberpunk_metropolis_500m".into(),
        extent_m: 500.0,
        seed,
        topology: StreetTopology::MultiLevelBoulevard,
        arterial_width_m: 14.0,
        secondary_width_m: 8.0,
        alley_width_m: 4.0,
        curb_height_m: 0.22,
        sidewalk_width_m: 3.2,
        road_mat: MatSlot(4),
        sidewalk_mat: MatSlot(5),
        plaza_mat: MatSlot(6),
        lane_mark_mat: MatSlot(18),
        center_mark_mat: MatSlot(13),
        districts: vec![
            DistrictRule {
                name: "Central Corporate Megatower Spire".into(),
                radial_range: [0.0, 0.34],
                density: 0.96,
                height_scale: [1.30, 1.72],
                building_archetypes: vec![4, 5, 11, 8, 6],
                elevated_walkway_chance: 0.75,
                street_prop_density: 1.1,
                light_color: cyan,
                light_intensity: 1.4,
                light_spacing_m: 26.0,
            },
            DistrictRule {
                name: "Neon Commercial Canyon Boulevards".into(),
                radial_range: [0.34, 0.56],
                density: 0.97,
                height_scale: [0.98, 1.46],
                building_archetypes: vec![4, 5, 11, 8, 7, 6],
                elevated_walkway_chance: 0.50,
                street_prop_density: 1.15,
                light_color: magenta,
                light_intensity: 1.2,
                light_spacing_m: 24.0,
            },
            DistrictRule {
                name: "Dense Mid-Rise Residential Alleyways".into(),
                radial_range: [0.56, 0.82],
                density: 0.97,
                height_scale: [0.74, 1.12],
                building_archetypes: vec![6, 7, 8, 6, 5, 10, 9],
                elevated_walkway_chance: 0.24,
                street_prop_density: 0.95,
                light_color: amber,
                light_intensity: 1.0,
                light_spacing_m: 28.0,
            },
            DistrictRule {
                name: "Industrial Perimeter Megawall Ward".into(),
                radial_range: [0.82, 1.08],
                density: 0.95,
                height_scale: [0.66, 0.94],
                building_archetypes: vec![9, 10, 7, 8, 6, 10],
                elevated_walkway_chance: 0.10,
                street_prop_density: 0.70,
                light_color: [1.0, 0.48, 0.14],
                light_intensity: 0.9,
                light_spacing_m: 30.0,
            },
        ],
        archetypes,
        perimeter_wall: Some(PerimeterWallRule {
            style: PerimeterStyle::IndustrialBarrier,
            height_m: 12.5,
            thickness_m: 2.6,
            bastion_spacing_m: 56.0,
            bastion_radius_m: 3.2,
            bastion_height_m: 18.0,
            gate_width_m: 18.0,
            gate_height_m: 8.0,
            crenellated: false,
            material: MatSlot(0),
            trim_material: MatSlot(12),
        }),
        hero_landmark: LandmarkRule {
            style: LandmarkStyle::CorporateCitadel,
            name: "Central Corporate Megatower Spire".into(),
            archetype_index: 0,
            footprint_m: [24.0, 24.0],
            height_m: 150.0,
            podium_radius_m: 30.0,
            grand_steps: 7,
            step_width_m: 9.0,
            flying_buttresses: false,
            beacon_spire_m: 12.0,
            beacon_color: cyan,
            light_intensity: 4.0,
            material: MatSlot(0),
            trim_material: MatSlot(12),
        },
        elevated_bridges: Some(ElevatedBridgeRule {
            kind: BridgeKind::Skybridge,
            heights_m: vec![16.0, 28.0],
            span_m: 17.0,
            width_m: 4.2,
            deck_thickness_m: 0.55,
            arch_radius_m: 4.0,
            density: 0.65,
            material: MatSlot(1),
            trim_material: MatSlot(12),
            accent_material: MatSlot(3),
            light_spacing_m: 12.0,
            light_color: cyan,
            light_intensity: 1.4,
        }),
        highway_viaducts: Some(ElevatedBridgeRule {
            kind: BridgeKind::HighwayViaduct,
            heights_m: vec![10.0],
            span_m: 24.0,
            width_m: 5.4,
            deck_thickness_m: 0.9,
            arch_radius_m: 4.0,
            density: 1.0,
            material: MatSlot(0),
            trim_material: MatSlot(12),
            accent_material: MatSlot(3),
            light_spacing_m: 24.0,
            light_color: cyan,
            light_intensity: 1.2,
        }),
        plazas: vec![
            PlazaRule { center: [-77.7, -77.7], radius_m: 15.5, market: false },
            PlazaRule { center: [77.7, 130.3], radius_m: 15.5, market: true },
        ],
        street_furniture: StreetFurnitureRule {
            bollards: true,
            grates: true,
            benches: true,
            market_stalls: true,
            kiosks: true,
            lanterns: false,
            neon_pylons: true,
            braziers: false,
            banners: true,
            overhead_cables: true,
            stone_arches: false,
            fountains: true,
            green_strips: false,
            cyber_vehicles: true,
            vending_machines: true,
            neon_signs: true,
            holo_billboards: true,
            market_carts: false,
            density: 1.0,
            metal_mat: MatSlot(12),
            wood_mat: MatSlot(11),
            fabric_mat: MatSlot(14),
            fabric_accent_mat: MatSlot(14),
            fabric_alt_mat: MatSlot(14),
            glass_mat: MatSlot(10),
            emissive_mat: MatSlot(3),
            stone_mat: MatSlot(5),
            water_mat: MatSlot(10),
        },
        arena: None,
        material_palette: cyberpunk_materials(),
    }
}

/// Custom ancient fantasy / gothic kingdom material palette.
pub fn fantasy_materials() -> Vec<MaterialBlueprint> {
    vec![
        MaterialBlueprint {
            name: "fantasy_ashlar_stone".into(),
            base_color: [0.80, 0.76, 0.67],
            roughness: 0.82,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::MasonryBond { courses: 8, bricks_per_course: 5, mortar_width: 0.032, running_offset: 0.5, relief: 0.52 },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.26, exposed_metallic: false },
                WearLayer::CavityGrime { strength: 0.16, color: [0.46, 0.42, 0.35] },
                WearLayer::VerticalStreaks { density: 0.24, color: [0.36, 0.35, 0.28] },
                WearLayer::MicroRoughness { amplitude: 0.10 },
            ],
            seed: 0xFA17_0001,
        },
        MaterialBlueprint {
            name: "fantasy_carved_stone".into(),
            base_color: [0.84, 0.80, 0.71],
            roughness: 0.78,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::OrnateStoneRelief { arch_motifs: 4, fluting: 14, relief_depth: 0.82 },
            wear: vec![
                WearLayer::CavityGrime { strength: 0.42, color: [0.235, 0.21, 0.16] },
                WearLayer::VerticalStreaks { density: 0.26, color: [0.23, 0.24, 0.17] },
            ],
            seed: 0xFA17_0002,
        },
        MaterialBlueprint {
            name: "fantasy_stained_glass".into(),
            base_color: [0.90, 0.84, 0.74],
            roughness: 0.24,
            metallic: 0.12,
            emissive_strength: 1.5,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 4,
                rows: 6,
                mullion_w: 0.15,
                lit_ratio: 0.46,
                warm_color: [1.0, 0.64, 0.22],
                cool_color: [0.36, 0.46, 0.88],
                neon_accent: [0.85, 0.22, 0.16],
            },
            wear: vec![],
            seed: 0xFA17_0003,
        },
        MaterialBlueprint {
            name: "fantasy_slate_roof".into(),
            base_color: [0.34, 0.39, 0.47],
            roughness: 0.74,
            metallic: 0.08,
            emissive_strength: 0.0,
            pattern: PatternLayer::VoronoiCells { cells: 7, mortar_width: 0.07, edge_bevel: 0.20 },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.4, exposed_metallic: false },
                WearLayer::CavityGrime { strength: 0.6, color: [0.06, 0.08, 0.06] },
            ],
            seed: 0xFA17_0004,
        },
        MaterialBlueprint {
            name: "fantasy_flagstone_road".into(),
            base_color: [0.62, 0.60, 0.54],
            roughness: 0.80,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::VoronoiCells { cells: 9, mortar_width: 0.10, edge_bevel: 0.16 },
            wear: vec![
                WearLayer::CavityGrime { strength: 0.45, color: [0.24, 0.205, 0.15] },
                WearLayer::VerticalStreaks { density: 0.22, color: [0.22, 0.20, 0.15] },
            ],
            seed: 0xFA17_0005,
        },
        MaterialBlueprint {
            name: "fantasy_cobble_sidewalk".into(),
            base_color: [0.68, 0.64, 0.56],
            roughness: 0.78,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::VoronoiCells { cells: 12, mortar_width: 0.12, edge_bevel: 0.22 },
            wear: vec![WearLayer::CavityGrime { strength: 0.42, color: [0.25, 0.21, 0.155] }],
            seed: 0xFA17_0006,
        },
        MaterialBlueprint {
            name: "fantasy_plaza_stone".into(),
            base_color: [0.80, 0.74, 0.61],
            roughness: 0.72,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::VoronoiCells { cells: 6, mortar_width: 0.06, edge_bevel: 0.18 },
            wear: vec![
                WearLayer::CavityGrime { strength: 0.24, color: [0.42, 0.37, 0.28] },
                WearLayer::EdgeWear { strength: 0.28, exposed_metallic: false },
            ],
            seed: 0xFA17_0007,
        },
        MaterialBlueprint {
            name: "fantasy_oak_timber".into(),
            base_color: [0.56, 0.39, 0.23],
            roughness: 0.74,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 2.0, scale_y: 10.0, warp: 0.16 },
            wear: vec![WearLayer::CavityGrime { strength: 0.28, color: [0.22, 0.14, 0.08] }],
            seed: 0xFA17_0008,
        },
        MaterialBlueprint {
            name: "fantasy_wrought_iron".into(),
            base_color: [0.26, 0.28, 0.32],
            roughness: 0.44,
            metallic: 0.86,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 4.0, scale_y: 18.0, warp: 0.16 },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.65, exposed_metallic: true },
                WearLayer::CavityGrime { strength: 0.55, color: [0.10, 0.08, 0.06] },
            ],
            seed: 0xFA17_0009,
        },
        MaterialBlueprint {
            name: "fantasy_banner_cloth".into(),
            base_color: [0.50, 0.10, 0.08],
            roughness: 0.88,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 16.0, scale_y: 16.0, warp: 0.30 },
            wear: vec![WearLayer::VerticalStreaks { density: 0.30, color: [0.11, 0.06, 0.05] }],
            seed: 0xFA17_000A,
        },
        MaterialBlueprint {
            name: "fantasy_moss_stone".into(),
            base_color: [0.58, 0.62, 0.50],
            roughness: 0.88,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::OrnateStoneRelief { arch_motifs: 2, fluting: 8, relief_depth: 0.68 },
            wear: vec![
                WearLayer::CavityGrime { strength: 0.95, color: [0.12, 0.20, 0.09] },
                WearLayer::VerticalStreaks { density: 0.55, color: [0.14, 0.22, 0.11] },
            ],
            seed: 0xFA17_000B,
        },
        MaterialBlueprint {
            name: "fantasy_ember_glow".into(),
            base_color: [1.0, 0.72, 0.44],
            roughness: 0.35,
            metallic: 0.0,
            emissive_strength: 3.4,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 2,
                rows: 2,
                mullion_w: 0.04,
                lit_ratio: 1.0,
                warm_color: [1.0, 0.42, 0.08],
                cool_color: [1.0, 0.72, 0.24],
                neon_accent: [1.0, 0.86, 0.40],
            },
            wear: vec![],
            seed: 0xFA17_000C,
        },
        MaterialBlueprint {
            name: "fantasy_water".into(),
            base_color: [0.24, 0.36, 0.42],
            roughness: 0.16,
            metallic: 0.30,
            emissive_strength: 0.0,
            pattern: PatternLayer::PanelGrid { cols: 3, rows: 3, bevel: 0.25, seam_depth: 0.18, jitter: 0.25 },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.22 }],
            seed: 0xFA17_000D,
        },
        MaterialBlueprint {
            name: "fantasy_gold_tile".into(),
            base_color: [0.72, 0.52, 0.16],
            roughness: 0.52,
            metallic: 0.34,
            emissive_strength: 0.0,
            pattern: PatternLayer::VoronoiCells { cells: 8, mortar_width: 0.07, edge_bevel: 0.2 },
            wear: vec![
                WearLayer::EdgeWear { strength: 0.3, exposed_metallic: true },
                WearLayer::CavityGrime { strength: 0.55, color: [0.14, 0.12, 0.07] },
            ],
            seed: 0xFA17_000E,
        },
        MaterialBlueprint {
            name: "fantasy_plaster".into(),
            base_color: [0.80, 0.69, 0.50],
            roughness: 0.90,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::MasonryBond { courses: 6, bricks_per_course: 2, mortar_width: 0.018, running_offset: 0.0, relief: 0.22 },
            wear: vec![
                WearLayer::CavityGrime { strength: 0.55, color: [0.24, 0.20, 0.13] },
                WearLayer::VerticalStreaks { density: 0.30, color: [0.30, 0.26, 0.18] },
            ],
            seed: 0xFA17_000F,
        },
        MaterialBlueprint {
            name: "fantasy_warm_windows".into(),
            base_color: [0.86, 0.76, 0.62],
            roughness: 0.28,
            metallic: 0.10,
            emissive_strength: 1.6,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 4,
                rows: 4,
                mullion_w: 0.17,
                lit_ratio: 0.46,
                warm_color: [1.0, 0.70, 0.32],
                cool_color: [0.44, 0.56, 0.84],
                neon_accent: [0.98, 0.78, 0.42],
            },
            wear: vec![],
            seed: 0xFA17_0010,
        },
        MaterialBlueprint {
            name: "fantasy_cloth_gold".into(),
            base_color: [0.58, 0.42, 0.10],
            roughness: 0.88,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 16.0, scale_y: 16.0, warp: 0.30 },
            wear: vec![WearLayer::VerticalStreaks { density: 0.22, color: [0.22, 0.16, 0.05] }],
            seed: 0xFA17_0011,
        },
        MaterialBlueprint {
            name: "fantasy_cloth_indigo".into(),
            base_color: [0.12, 0.16, 0.40],
            roughness: 0.90,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 16.0, scale_y: 16.0, warp: 0.30 },
            wear: vec![WearLayer::VerticalStreaks { density: 0.22, color: [0.05, 0.06, 0.15] }],
            seed: 0xFA17_0012,
        },
    ]
}

fn fantasy_facade(
    bay: f32,
    story: f32,
    aperture: ApertureKind,
    upper: bool,
    wall_mat: u16,
    trim_mat: u16,
    window_mat: u16,
    accent_mat: u16,
    timber: bool,
    buttress: f32,
) -> FacadeRule {
    let mut f = facade(bay, story, aperture, wall_mat, trim_mat, window_mat, accent_mat);
    f.pier_width_m = if upper { 0.36 } else { 0.56 };
    f.pier_depth_m = if upper { 0.14 } else { 0.24 };
    f.window_recess_m = if matches!(aperture, ApertureKind::PointedGothicArch) { 0.40 } else { 0.26 };
    f.mullion_cols = 2;
    f.mullion_rows = 3;
    f.cornice_height_m = if upper { 0.42 } else { 0.62 };
    f.cornice_outset_m = if upper { 0.34 } else { 0.42 };
    f.balcony_every_n_floors = 0;
    f.buttress_depth_m = buttress;
    f.pipe_conduit_density = 0.0;
    f.timber_framing = timber;
    f.neon_trim_color = None;
    f
}

/// 500 m × 500 m ancient fantasy royal terraced kingdom blueprint.
pub fn fantasy_kingdom_500m(seed: u64) -> SiteBlueprint {
    let warm = [1.0, 0.68, 0.32];
    let amber = [1.0, 0.56, 0.20];
    let stone_trim = 1u16;
    let oaky = 7u16; // oak timber
    let plaster = 14u16; // plaster infill
    let warm_win = 15u16; // warm mullioned windows
    let slate = 3u16;
    let gold = 13u16;
    let archetypes = vec![
        // 0: Gothic cathedral blueprint (true cruciform geometry built by LandmarkStyle).
        ArchitectureBlueprint {
            name: "Grand Gothic Cathedral".into(),
            tiers: vec![
                tier(1.72, 1.82, 18.0, 4, FootprintShape::Cross),
                tier(1.28, 1.38, 12.0, 3, FootprintShape::Rect),
                tier(0.86, 0.94, 9.0, 2, FootprintShape::ChamferedOctagon),
            ],
            ground_facade: {
                let mut f = fantasy_facade(4.2, 4.2, ApertureKind::PointedGothicArch, false, 0, 1, 2, slate, false, 1.2);
                f.pier_width_m = 0.78;
                f
            },
            upper_facade: fantasy_facade(4.4, 4.6, ApertureKind::RoseWindow, true, 0, 1, 2, slate, false, 1.0),
            roof: RoofRule::GothicSpire { spire_height_m: 38.0, pinnacles: true },
            enterable_ground_floor: false,
            door_width_m: 3.4,
            door_height_m: 5.2,
            seed: seed ^ 0x2001,
        },
        // 1: Guild hall hero enterable (timber-framed upper jetty, stone ground floor).
        ArchitectureBlueprint {
            name: "Noble Guild Hall".into(),
            tiers: vec![
                tier(1.30, 1.04, 9.0, 2, FootprintShape::Rect),
                jettied_tier(1.20, 0.96, 5.4, 2, 0.42),
            ],
            ground_facade: fantasy_facade(3.6, 4.2, ApertureKind::PointedGothicArch, false, 0, stone_trim, warm_win, slate, false, 0.16),
            upper_facade: fantasy_facade(3.4, 2.7, ApertureKind::RecessedRectWindow, true, plaster, oaky, warm_win, gold, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 2.9 },
            enterable_ground_floor: true,
            door_width_m: 2.0,
            door_height_m: 3.0,
            seed: seed ^ 0x2002,
        },
        // 2: Market hall hero enterable.
        ArchitectureBlueprint {
            name: "Fountain Plaza Market Hall".into(),
            tiers: vec![tier(1.26, 1.04, 9.2, 2, FootprintShape::Rect)],
            ground_facade: fantasy_facade(3.4, 4.2, ApertureKind::ArcadeColonnade, false, 0, stone_trim, warm_win, gold, false, 0.18),
            upper_facade: fantasy_facade(3.2, 3.0, ApertureKind::RecessedRectWindow, true, plaster, oaky, warm_win, slate, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 2.5 },
            enterable_ground_floor: true,
            door_width_m: 2.2,
            door_height_m: 2.9,
            seed: seed ^ 0x2003,
        },
        // 3: Rose-window chapel hero enterable.
        ArchitectureBlueprint {
            name: "Chapel of the Rose".into(),
            tiers: vec![tier(1.10, 1.22, 10.6, 2, FootprintShape::Rect)],
            ground_facade: fantasy_facade(3.4, 4.2, ApertureKind::PointedGothicArch, false, 0, stone_trim, 2, slate, false, 0.32),
            upper_facade: fantasy_facade(3.6, 4.2, ApertureKind::RoseWindow, true, 0, stone_trim, 2, slate, false, 0.28),
            roof: RoofRule::GothicSpire { spire_height_m: 17.0, pinnacles: true },
            enterable_ground_floor: true,
            door_width_m: 2.0,
            door_height_m: 3.1,
            seed: seed ^ 0x2004,
        },
        // 4: Ornate gabled 4-story jettied townhouse.
        ArchitectureBlueprint {
            name: "Ornate Gabled Townhouse".into(),
            tiers: vec![
                tier(0.86, 1.04, 6.8, 2, FootprintShape::Rect),
                jettied_tier(0.98, 1.10, 5.8, 2, 0.42),
            ],
            ground_facade: fantasy_facade(2.9, 3.4, ApertureKind::PointedGothicArch, false, 0, stone_trim, warm_win, slate, false, 0.12),
            upper_facade: fantasy_facade(3.0, 2.9, ApertureKind::RecessedRectWindow, true, plaster, oaky, warm_win, slate, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 2.7 },
            enterable_ground_floor: false,
            door_width_m: 1.6,
            door_height_m: 2.5,
            seed: seed ^ 0x2005,
        },
        // 5: Timber-and-ashlar house with gold tile roof.
        ArchitectureBlueprint {
            name: "Timber Ashlar House".into(),
            tiers: vec![
                tier(0.82, 0.99, 6.2, 2, FootprintShape::Rect),
                jettied_tier(0.93, 1.07, 4.6, 1, 0.36),
            ],
            ground_facade: fantasy_facade(2.8, 3.1, ApertureKind::PointedGothicArch, false, 0, stone_trim, warm_win, gold, false, 0.10),
            upper_facade: fantasy_facade(2.9, 2.8, ApertureKind::RecessedRectWindow, true, plaster, oaky, warm_win, gold, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 2.4 },
            enterable_ground_floor: false,
            door_width_m: 1.5,
            door_height_m: 2.4,
            seed: seed ^ 0x2006,
        },
        // 6: Steep-roof merchant house.
        ArchitectureBlueprint {
            name: "Steep-Roof Merchant House".into(),
            tiers: vec![
                tier(0.90, 1.08, 7.4, 2, FootprintShape::Rect),
                jettied_tier(1.00, 1.16, 5.0, 2, 0.46),
            ],
            ground_facade: fantasy_facade(3.0, 3.7, ApertureKind::PointedGothicArch, false, 0, stone_trim, warm_win, gold, false, 0.14),
            upper_facade: fantasy_facade(3.1, 3.0, ApertureKind::RecessedRectWindow, true, plaster, oaky, warm_win, gold, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 3.1 },
            enterable_ground_floor: false,
            door_width_m: 1.6,
            door_height_m: 2.5,
            seed: seed ^ 0x2007,
        },
        // 7: Artisan wardhouse (2 story).
        ArchitectureBlueprint {
            name: "Artisan Wardhouse".into(),
            tiers: vec![
                tier(0.80, 0.96, 6.0, 2, FootprintShape::Rect),
                jettied_tier(0.90, 1.04, 3.8, 1, 0.32),
            ],
            ground_facade: fantasy_facade(2.8, 3.0, ApertureKind::RecessedRectWindow, false, 0, stone_trim, warm_win, slate, false, 0.08),
            upper_facade: fantasy_facade(2.9, 2.7, ApertureKind::RecessedRectWindow, true, plaster, oaky, warm_win, slate, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 2.2 },
            enterable_ground_floor: false,
            door_width_m: 1.5,
            door_height_m: 2.4,
            seed: seed ^ 0x2008,
        },
        // 8: Noble 4-story townhouse.
        ArchitectureBlueprint {
            name: "Noble Townhouse".into(),
            tiers: vec![
                tier(0.94, 1.12, 8.6, 2, FootprintShape::Rect),
                jettied_tier(1.06, 1.24, 6.2, 2, 0.46),
            ],
            ground_facade: fantasy_facade(3.1, 4.3, ApertureKind::PointedGothicArch, false, 0, stone_trim, warm_win, slate, false, 0.18),
            upper_facade: fantasy_facade(3.2, 3.1, ApertureKind::RecessedRectWindow, true, plaster, oaky, warm_win, slate, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 2.9 },
            enterable_ground_floor: false,
            door_width_m: 1.7,
            door_height_m: 2.6,
            seed: seed ^ 0x2009,
        },
        // 9: Stone cloister house.
        ArchitectureBlueprint {
            name: "Cloistered Stone House".into(),
            tiers: vec![
                tier(0.88, 1.06, 8.2, 2, FootprintShape::Rect),
                jettied_tier(0.98, 1.15, 5.4, 2, 0.30),
            ],
            ground_facade: fantasy_facade(3.0, 4.1, ApertureKind::ArcadeColonnade, false, 0, stone_trim, warm_win, slate, false, 0.22),
            upper_facade: fantasy_facade(3.1, 2.7, ApertureKind::PointedGothicArch, true, plaster, oaky, warm_win, slate, true, 0.0),
            roof: RoofRule::PitchedGable { pitch_m: 2.5 },
            enterable_ground_floor: false,
            door_width_m: 1.6,
            door_height_m: 2.5,
            seed: seed ^ 0x200A,
        },
        // 10: Citadel bastion tower.
        ArchitectureBlueprint {
            name: "Citadel Bastion Tower".into(),
            tiers: vec![
                tier(0.78, 0.88, 11.5, 4, FootprintShape::ChamferedOctagon),
                tier(0.62, 0.70, 8.0, 3, FootprintShape::ChamferedOctagon),
                tier(0.44, 0.50, 4.5, 2, FootprintShape::Rect),
            ],
            ground_facade: fantasy_facade(3.0, 3.0, ApertureKind::PointedGothicArch, false, 0, stone_trim, warm_win, slate, false, 0.34),
            upper_facade: fantasy_facade(3.0, 2.8, ApertureKind::PointedGothicArch, true, 0, stone_trim, warm_win, slate, false, 0.30),
            roof: RoofRule::CrenellatedBattlement,
            enterable_ground_floor: false,
            door_width_m: 1.6,
            door_height_m: 2.6,
            seed: seed ^ 0x200B,
        },
        // 11: Domed rotunda shrine.
        ArchitectureBlueprint {
            name: "Domed Rotunda Shrine".into(),
            tiers: vec![tier(0.76, 0.86, 8.8, 2, FootprintShape::ChamferedOctagon)],
            ground_facade: fantasy_facade(3.2, 4.2, ApertureKind::ArcadeColonnade, false, 0, stone_trim, 2, slate, false, 0.26),
            upper_facade: fantasy_facade(3.3, 3.4, ApertureKind::RoseWindow, true, 0, stone_trim, 2, slate, false, 0.22),
            roof: RoofRule::Dome { height_m: 6.0 },
            enterable_ground_floor: false,
            door_width_m: 1.8,
            door_height_m: 2.8,
            seed: seed ^ 0x200C,
        },
    ];

    SiteBlueprint {
        name: "fantasy_kingdom_500m".into(),
        extent_m: 500.0,
        seed,
        topology: StreetTopology::ConcentricTerracedCitadel,
        arterial_width_m: 12.0,
        secondary_width_m: 8.0,
        alley_width_m: 4.2,
        curb_height_m: 0.18,
        sidewalk_width_m: 3.0,
        road_mat: MatSlot(4),
        sidewalk_mat: MatSlot(5),
        plaza_mat: MatSlot(6),
        lane_mark_mat: MatSlot(6),
        center_mark_mat: MatSlot(4),
        districts: vec![
            DistrictRule {
                name: "Upper Royal Acropolis & Grand Cathedral".into(),
                radial_range: [0.0, 0.34],
                density: 0.94,
                height_scale: [0.96, 1.16],
                building_archetypes: vec![8, 9, 6, 4, 11],
                elevated_walkway_chance: 0.0,
                street_prop_density: 0.9,
                light_color: warm,
                light_intensity: 1.4,
                light_spacing_m: 24.0,
            },
            DistrictRule {
                name: "Middle Noble Terrace & Royal Market".into(),
                radial_range: [0.34, 0.66],
                density: 0.97,
                height_scale: [0.96, 1.18],
                building_archetypes: vec![4, 6, 8, 5, 9, 11, 7],
                elevated_walkway_chance: 0.0,
                street_prop_density: 1.1,
                light_color: warm,
                light_intensity: 1.2,
                light_spacing_m: 24.0,
            },
            DistrictRule {
                name: "Lower Artisan Ward".into(),
                radial_range: [0.66, 0.86],
                density: 0.97,
                height_scale: [0.86, 1.06],
                building_archetypes: vec![7, 5, 4, 10, 9, 6],
                elevated_walkway_chance: 0.0,
                street_prop_density: 0.92,
                light_color: amber,
                light_intensity: 1.1,
                light_spacing_m: 26.0,
            },
            DistrictRule {
                name: "Outer Gatehouse Ward".into(),
                radial_range: [0.86, 1.08],
                density: 0.96,
                height_scale: [0.80, 0.98],
                building_archetypes: vec![7, 5, 4, 10, 7],
                elevated_walkway_chance: 0.0,
                street_prop_density: 0.78,
                light_color: amber,
                light_intensity: 1.0,
                light_spacing_m: 28.0,
            },
        ],
        archetypes,
        perimeter_wall: Some(PerimeterWallRule {
            style: PerimeterStyle::StoneCurtainWall,
            height_m: 11.0,
            thickness_m: 2.4,
            bastion_spacing_m: 46.0,
            bastion_radius_m: 5.2,
            bastion_height_m: 17.0,
            gate_width_m: 29.0,
            gate_height_m: 10.5,
            crenellated: true,
            material: MatSlot(1),
            trim_material: MatSlot(0),
        }),
        hero_landmark: LandmarkRule {
            style: LandmarkStyle::CruciformCathedral,
            name: "Upper Royal Acropolis Grand Gothic Cathedral".into(),
            archetype_index: 0,
            footprint_m: [36.0, 48.0],
            height_m: 72.0,
            podium_radius_m: 32.0,
            grand_steps: 8,
            step_width_m: 14.0,
            flying_buttresses: true,
            beacon_spire_m: 5.0,
            beacon_color: warm,
            light_intensity: 2.4,
            material: MatSlot(0),
            trim_material: MatSlot(1),
        },
        elevated_bridges: None,
        highway_viaducts: None,
        plazas: vec![
            PlazaRule { center: [109.8, 73.2], radius_m: 12.0, market: true },
        ],
        street_furniture: StreetFurnitureRule {
            bollards: true,
            grates: false,
            benches: true,
            market_stalls: true,
            kiosks: false,
            lanterns: true,
            neon_pylons: false,
            braziers: true,
            banners: true,
            overhead_cables: false,
            stone_arches: true,
            fountains: true,
            green_strips: true,
            cyber_vehicles: false,
            vending_machines: false,
            neon_signs: false,
            holo_billboards: false,
            market_carts: true,
            density: 1.0,
            metal_mat: MatSlot(8),
            wood_mat: MatSlot(7),
            fabric_mat: MatSlot(9),
            fabric_accent_mat: MatSlot(16),
            fabric_alt_mat: MatSlot(17),
            glass_mat: MatSlot(2),
            emissive_mat: MatSlot(11),
            stone_mat: MatSlot(1),
            water_mat: MatSlot(12),
        },
        arena: None,
        material_palette: fantasy_materials(),
    }
}

/// Custom arena palette (mossy flagstone combat floor + weathered gothic masonry).
pub fn gothic_arena_materials() -> Vec<MaterialBlueprint> {
    vec![
        MaterialBlueprint {
            name: "arena_mossy_flagstone".into(),
            base_color: [0.68, 0.72, 0.60],
            roughness: 0.84,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::VoronoiCells { cells: 8, mortar_width: 0.12, edge_bevel: 0.18 },
            wear: vec![
                WearLayer::CavityGrime { strength: 0.95, color: [0.13, 0.20, 0.10] },
                WearLayer::VerticalStreaks { density: 0.35, color: [0.16, 0.24, 0.12] },
                WearLayer::MicroRoughness { amplitude: 0.14 },
            ],
            seed: 0xA2E0_0001,
        },
        MaterialBlueprint {
            name: "arena_weathered_masonry".into(),
            base_color: [0.78, 0.76, 0.68],
            roughness: 0.86,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::MasonryBond { courses: 7, bricks_per_course: 4, mortar_width: 0.065, running_offset: 0.5, relief: 0.9 },
            wear: vec![
                WearLayer::CavityGrime { strength: 0.9, color: [0.14, 0.18, 0.12] },
                WearLayer::VerticalStreaks { density: 0.55, color: [0.16, 0.22, 0.13] },
            ],
            seed: 0xA2E0_0002,
        },
        MaterialBlueprint {
            name: "arena_carved_relief".into(),
            base_color: [0.84, 0.82, 0.74],
            roughness: 0.78,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::OrnateStoneRelief { arch_motifs: 4, fluting: 12, relief_depth: 0.9 },
            wear: vec![WearLayer::CavityGrime { strength: 0.85, color: [0.13, 0.16, 0.11] }],
            seed: 0xA2E0_0003,
        },
        MaterialBlueprint {
            name: "arena_brazier_ember".into(),
            base_color: [1.0, 0.66, 0.34],
            roughness: 0.30,
            metallic: 0.0,
            emissive_strength: 3.4,
            pattern: PatternLayer::EmissiveWindowGrid {
                cols: 2,
                rows: 2,
                mullion_w: 0.04,
                lit_ratio: 1.0,
                warm_color: [1.0, 0.38, 0.06],
                cool_color: [1.0, 0.70, 0.22],
                neon_accent: [1.0, 0.84, 0.36],
            },
            wear: vec![],
            seed: 0xA2E0_0004,
        },
        MaterialBlueprint {
            name: "arena_banner_cloth".into(),
            base_color: [0.50, 0.12, 0.10],
            roughness: 0.90,
            metallic: 0.0,
            emissive_strength: 0.0,
            pattern: PatternLayer::FibrousGrain { scale_x: 16.0, scale_y: 16.0, warp: 0.30 },
            wear: vec![WearLayer::VerticalStreaks { density: 0.4, color: [0.12, 0.08, 0.07] }],
            seed: 0xA2E0_0005,
        },
        MaterialBlueprint {
            name: "arena_dark_moss_water".into(),
            base_color: [0.26, 0.36, 0.32],
            roughness: 0.22,
            metallic: 0.15,
            emissive_strength: 0.0,
            pattern: PatternLayer::PanelGrid { cols: 3, rows: 3, bevel: 0.25, seam_depth: 0.2, jitter: 0.3 },
            wear: vec![WearLayer::MicroRoughness { amplitude: 0.20 }],
            seed: 0xA2E0_0006,
        },
    ]
}

/// 100 m × 100 m ruined cliffside ring-arena blueprint.
pub fn gothic_sanctuary_arena_100m(seed: u64) -> SiteBlueprint {
    let warm = [1.0, 0.62, 0.28];
    SiteBlueprint {
        name: "gothic_sanctuary_arena_100m".into(),
        extent_m: 100.0,
        seed,
        topology: StreetTopology::OrganicRadial,
        arterial_width_m: 8.0,
        secondary_width_m: 5.0,
        alley_width_m: 3.0,
        curb_height_m: 0.12,
        sidewalk_width_m: 2.0,
        road_mat: MatSlot(0),
        sidewalk_mat: MatSlot(0),
        plaza_mat: MatSlot(0),
        lane_mark_mat: MatSlot(0),
        center_mark_mat: MatSlot(0),
        districts: Vec::new(),
        archetypes: Vec::new(),
        perimeter_wall: None,
        hero_landmark: LandmarkRule {
            style: LandmarkStyle::Generic,
            name: "Ruined Sanctuary Spire".into(),
            archetype_index: 0,
            footprint_m: [10.0, 10.0],
            height_m: 20.0,
            podium_radius_m: 6.0,
            grand_steps: 2,
            step_width_m: 4.0,
            flying_buttresses: false,
            beacon_spire_m: 4.0,
            beacon_color: warm,
            light_intensity: 2.0,
            material: MatSlot(1),
            trim_material: MatSlot(2),
        },
        elevated_bridges: None,
        highway_viaducts: None,
        plazas: Vec::new(),
        street_furniture: StreetFurnitureRule {
            bollards: false,
            grates: false,
            benches: false,
            market_stalls: false,
            kiosks: false,
            lanterns: false,
            neon_pylons: false,
            braziers: true,
            banners: true,
            overhead_cables: false,
            stone_arches: false,
            fountains: false,
            green_strips: false,
            cyber_vehicles: false,
            vending_machines: false,
            neon_signs: false,
            holo_billboards: false,
            market_carts: false,
            density: 1.0,
            metal_mat: MatSlot(2),
            wood_mat: MatSlot(4),
            fabric_mat: MatSlot(4),
            fabric_accent_mat: MatSlot(4),
            fabric_alt_mat: MatSlot(4),
            glass_mat: MatSlot(5),
            emissive_mat: MatSlot(3),
            stone_mat: MatSlot(1),
            water_mat: MatSlot(5),
        },
        arena: Some(ArenaRule {
            floor_radius_m: 20.5,
            arch_radius_m: 24.5,
            perimeter_radius_m: 41.5,
            brazier_count: 8,
            broken_arches: 10,
            banner_count: 8,
            watchtower_offset_m: [32.0, -29.0],
            watchtower_height_m: 19.0,
            floor_mat: MatSlot(0),
            wall_mat: MatSlot(1),
            trim_mat: MatSlot(2),
            emissive_mat: MatSlot(3),
        }),
        material_palette: gothic_arena_materials(),
    }
}
