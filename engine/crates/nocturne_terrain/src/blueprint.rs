//! Data-driven terrain blueprints.
//!
//! The engine part of the terrain system evaluates any [`TerrainBlueprint`]: a world size, a list of biome
//! regions with elevation/noise profiles, flat pads, organic lakes, rivers and roads. The 5 x 5 km test
//! ground is only a data preset ([`TerrainBlueprint::test_ground`]); games supply their own blueprint.

use nocturne_core::SurfaceKind;
use nocturne_procgen::noise::noise2;

use crate::biomes::{
    BiomeKind, COMPOUND_CENTER, COMPOUND_RADIUS, LAKE_CENTER, LAKE_RADIUS, LAKE_SURFACE_Y, OASIS_CENTER,
    OASIS_POND_RADIUS, OASIS_SURFACE_Y, PROVING_GROUND_HEIGHT,
};
use crate::field::TerrainConfig;

/// Elevation and material profile for one biome kind.
#[derive(Clone, Debug, PartialEq)]
pub struct BiomeProfile {
    pub kind: BiomeKind,
    /// Base elevation in metres before noise terms are added.
    pub base_height: f32,
    /// Broad tectonic massif uplift amplitude in metres.
    pub massif_amp: f32,
    /// Broad massif wavelength in metres.
    pub massif_scale: f32,
    /// Medium ridgeline amplitude in metres.
    pub ridge_amp: f32,
    /// Ridgeline wavelength in metres.
    pub ridge_scale: f32,
    /// Small detail / ripple amplitude in metres.
    pub detail_amp: f32,
    /// Sweeping dune amplitude in metres (`0.0` disables dunes).
    pub dune_amp: f32,
    /// Optional snow-line elevation in metres (snow starts here and is full ~35 m higher).
    pub snowline_y: Option<f32>,
    /// Linear ground albedo tint.
    pub tint: [f32; 3],
    /// Physics/audio surface when no road or snow overrides it.
    pub surface: SurfaceKind,
    /// Relative erosion strength in `0..=1` (0 disables erosion for this biome).
    pub erosion_weight: f32,
}

/// Spatial shape where a [`BiomeRegion`] applies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RegionShape {
    /// Fills gaps where no other region contributes (normalised biome weights stay valid everywhere).
    GlobalBase,
    /// Region on the positive side of a plane: `x * normal[0] + z * normal[1] > offset`, soft over `blend` metres.
    HalfPlane { normal: [f64; 2], offset: f64, blend: f64 },
    /// Axis-aligned rectangle with a smooth outward falloff over `blend` metres.
    Box { center: [f64; 2], half_extent: [f64; 2], blend: f64 },
    /// Circle with a smooth outward falloff of `blend` metres past `radius`.
    Circle { center: [f64; 2], radius: f64, blend: f64 },
}

impl RegionShape {
    /// Smooth spatial weight in `0..=1` at a world point (`GlobalBase` returns 0 outside gap filling).
    pub fn weight(&self, x: f64, z: f64) -> f64 {
        match *self {
            RegionShape::GlobalBase => 0.0,
            RegionShape::HalfPlane { normal, offset, blend } => {
                let d = x * normal[0] + z * normal[1];
                let b = blend.max(1e-6);
                if d <= offset {
                    0.0
                } else if d >= offset + b {
                    1.0
                } else {
                    let t = (d - offset) / b;
                    t * t * (3.0 - 2.0 * t)
                }
            }
            RegionShape::Box { center, half_extent, blend } => {
                let dx = ((x - center[0]).abs() - half_extent[0]).max(0.0);
                let dz = ((z - center[1]).abs() - half_extent[1]).max(0.0);
                let d = (dx * dx + dz * dz).sqrt();
                let b = blend.max(0.0);
                if d <= 0.0 {
                    1.0
                } else if b <= 1e-9 || d >= b {
                    0.0
                } else {
                    let t = 1.0 - d / b;
                    t * t * (3.0 - 2.0 * t)
                }
            }
            RegionShape::Circle { center, radius, blend } => {
                let dx = x - center[0];
                let dz = z - center[1];
                let d = (dx * dx + dz * dz).sqrt();
                let r = radius.max(0.0);
                let b = blend.max(0.0);
                if d <= r {
                    1.0
                } else if b <= 1e-9 || d >= r + b {
                    0.0
                } else {
                    let t = 1.0 - (d - r) / b;
                    t * t * (3.0 - 2.0 * t)
                }
            }
        }
    }
}

/// A biome profile placed on the map with a priority and relative weight.
#[derive(Clone, Debug, PartialEq)]
pub struct BiomeRegion {
    pub name: String,
    pub profile: BiomeProfile,
    pub shape: RegionShape,
    /// Higher priority profiles define a kind's material/elevation when regions overlap.
    pub priority: i32,
    /// Relative blend weight of this region before normalisation.
    pub weight: f32,
}

/// Flattened rectangular pad (proving ground, compound, helipad, landing zone).
#[derive(Clone, Debug, PartialEq)]
pub struct FlatPadSpec {
    pub name: String,
    pub center: [f64; 2],
    pub half_extent: [f64; 2],
    pub blend_m: f64,
    pub height_y: f32,
    pub tint: [f32; 3],
    pub surface: SurfaceKind,
}

/// Lake or wildlife pond with a domain-warped organic shoreline.
#[derive(Clone, Debug, PartialEq)]
pub struct LakeSpec {
    pub name: String,
    pub center: [f64; 2],
    pub radius: f64,
    /// Shoreline warp fraction of `radius` (about `0.28` gives natural coves and peninsulas).
    pub warp_fraction: f32,
    pub surface_y: f32,
    pub max_depth: f32,
    /// Soft bank transition width in metres outside the shoreline.
    pub bank_width: f64,
    /// Boosts moisture/greenness in a ring around the basin (oasis ponds).
    pub oasis_green_ring: bool,
}

/// River centre-line with water surface heights in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct RiverSpec {
    pub name: String,
    /// `[x, z, water_surface_y]` control points, normally descending downstream.
    pub control_points: Vec<[f64; 3]>,
    pub half_width: f32,
    pub channel_depth: f32,
}

/// Road centre-line spline; target heights are sampled from the terrain at build time.
#[derive(Clone, Debug, PartialEq)]
pub struct RoadSpec {
    pub name: String,
    /// `[x, z]` control points.
    pub control_points: Vec<[f64; 2]>,
    pub half_width: f32,
    pub paved: bool,
    pub closed_loop: bool,
}

/// Complete data description of a multi-biome terrain world.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainBlueprint {
    pub config: TerrainConfig,
    pub regions: Vec<BiomeRegion>,
    pub flat_pads: Vec<FlatPadSpec>,
    pub lakes: Vec<LakeSpec>,
    pub rivers: Vec<RiverSpec>,
    pub roads: Vec<RoadSpec>,
}

impl TerrainBlueprint {
    /// Replace the generation config (seed, tile size, map extent, sea level, erosion switch).
    pub fn with_config(mut self, config: TerrainConfig) -> Self {
        self.config = config;
        self
    }

    /// The 5 x 5 km Nocturne test ground as pure data (no engine code special-cases these values).
    pub fn test_ground(seed: u64) -> Self {
        let config = TerrainConfig { seed, ..TerrainConfig::default() };
        let mountains = BiomeProfile {
            kind: BiomeKind::Mountains,
            base_height: 87.0,
            massif_amp: 140.0,
            massif_scale: 1100.0,
            ridge_amp: 34.0,
            ridge_scale: 680.0,
            detail_amp: 2.5,
            dune_amp: 0.0,
            snowline_y: Some(150.0),
            tint: [0.18, 0.17, 0.16],
            surface: SurfaceKind::Rock,
            erosion_weight: 1.0,
        };
        let forest = BiomeProfile {
            kind: BiomeKind::Forest,
            base_height: 43.0,
            massif_amp: 17.0,
            massif_scale: 700.0,
            ridge_amp: 12.0,
            ridge_scale: 420.0,
            detail_amp: 5.0,
            dune_amp: 0.0,
            snowline_y: None,
            tint: [0.068, 0.100, 0.042],
            surface: SurfaceKind::Sand,
            erosion_weight: 1.0,
        };
        let desert = BiomeProfile {
            kind: BiomeKind::Desert,
            base_height: 21.0,
            massif_amp: 0.0,
            massif_scale: 900.0,
            ridge_amp: 0.0,
            ridge_scale: 420.0,
            detail_amp: 0.25,
            dune_amp: 9.0,
            snowline_y: None,
            tint: [0.42, 0.31, 0.18],
            surface: SurfaceKind::Sand,
            erosion_weight: 0.12,
        };
        let oasis = BiomeProfile {
            kind: BiomeKind::Oasis,
            ..desert.clone()
        };
        let grassland = BiomeProfile {
            kind: BiomeKind::Grassland,
            base_height: 21.0,
            massif_amp: 8.0,
            massif_scale: 600.0,
            ridge_amp: 3.0,
            ridge_scale: 300.0,
            detail_amp: 3.0,
            dune_amp: 0.0,
            snowline_y: None,
            tint: [0.115, 0.175, 0.062],
            surface: SurfaceKind::Sand,
            erosion_weight: 0.40,
        };
        let coast = BiomeProfile {
            kind: BiomeKind::Coast,
            base_height: -19.0,
            massif_amp: 6.0,
            massif_scale: 500.0,
            ridge_amp: 0.0,
            ridge_scale: 380.0,
            detail_amp: 0.8,
            dune_amp: 0.0,
            snowline_y: None,
            tint: [0.36, 0.31, 0.21],
            surface: SurfaceKind::Sand,
            erosion_weight: 0.0,
        };

        let regions = vec![
            BiomeRegion {
                name: "mountains_nw".into(),
                profile: mountains,
                shape: RegionShape::Box {
                    center: [-1555.0, -1555.0],
                    half_extent: [1005.0, 1005.0],
                    blend: 320.0,
                },
                priority: 10,
                weight: 1.0,
            },
            BiomeRegion {
                name: "forest_centre".into(),
                profile: forest.clone(),
                shape: RegionShape::Box {
                    center: [25.0, -950.0],
                    half_extent: [625.0, 1100.0],
                    blend: 250.0,
                },
                priority: 8,
                weight: 1.0,
            },
            BiomeRegion {
                name: "desert_east".into(),
                profile: desert,
                shape: RegionShape::Box {
                    center: [1755.0, 0.0],
                    half_extent: [805.0, 1400.0],
                    blend: 250.0,
                },
                priority: 8,
                weight: 1.0,
            },
            BiomeRegion {
                name: "grassland_sw".into(),
                profile: grassland,
                shape: RegionShape::Box {
                    center: [-1630.0, 1075.0],
                    half_extent: [930.0, 825.0],
                    blend: 300.0,
                },
                priority: 8,
                weight: 1.0,
            },
            BiomeRegion {
                name: "coast_south".into(),
                profile: coast,
                shape: RegionShape::HalfPlane { normal: [0.0, 1.0], offset: 1900.0, blend: 500.0 },
                priority: 9,
                weight: 1.0,
            },
            BiomeRegion {
                name: "proving_ground".into(),
                profile: BiomeProfile {
                    kind: BiomeKind::ProvingGround,
                    base_height: PROVING_GROUND_HEIGHT,
                    massif_amp: 0.0,
                    massif_scale: 600.0,
                    ridge_amp: 0.0,
                    ridge_scale: 300.0,
                    detail_amp: 0.0,
                    dune_amp: 0.0,
                    snowline_y: None,
                    tint: [0.22, 0.22, 0.21],
                    surface: SurfaceKind::Concrete,
                    erosion_weight: 0.0,
                },
                shape: RegionShape::Box {
                    center: [0.0, 850.0],
                    half_extent: [500.0, 250.0],
                    blend: 200.0,
                },
                priority: 11,
                weight: 1.0,
            },
            BiomeRegion {
                name: "oasis_basin".into(),
                profile: oasis,
                shape: RegionShape::Circle {
                    center: [OASIS_CENTER.0, OASIS_CENTER.1],
                    radius: 120.0,
                    blend: 160.0,
                },
                priority: 11,
                weight: 1.4,
            },
            BiomeRegion {
                name: "forest_backdrop".into(),
                profile: forest,
                shape: RegionShape::GlobalBase,
                priority: 0,
                weight: 1.0,
            },
        ];

        let flat_pads = vec![
            FlatPadSpec {
                name: "proving_ground_pad".into(),
                center: [0.0, 850.0],
                half_extent: [500.0, 250.0],
                blend_m: 160.0,
                height_y: PROVING_GROUND_HEIGHT,
                tint: [0.22, 0.22, 0.21],
                surface: SurfaceKind::Concrete,
            },
            FlatPadSpec {
                name: "proving_ground_strip".into(),
                center: [0.0, 850.0],
                half_extent: [1050.0, 6.0],
                blend_m: 20.0,
                height_y: PROVING_GROUND_HEIGHT,
                tint: [0.06, 0.06, 0.065],
                surface: SurfaceKind::Concrete,
            },
            FlatPadSpec {
                name: "desert_compound".into(),
                center: [COMPOUND_CENTER.0, COMPOUND_CENTER.1],
                half_extent: [COMPOUND_RADIUS, COMPOUND_RADIUS],
                blend_m: 90.0,
                height_y: 20.0,
                tint: [0.22, 0.22, 0.21],
                surface: SurfaceKind::Concrete,
            },
        ];

        let lakes = vec![
            LakeSpec {
                name: "mountain_lake".into(),
                center: [LAKE_CENTER.0, LAKE_CENTER.1],
                radius: LAKE_RADIUS,
                warp_fraction: 0.28,
                surface_y: LAKE_SURFACE_Y,
                max_depth: 3.6,
                bank_width: 90.0,
                oasis_green_ring: false,
            },
            LakeSpec {
                name: "desert_oasis".into(),
                center: [OASIS_CENTER.0, OASIS_CENTER.1],
                radius: OASIS_POND_RADIUS,
                warp_fraction: 0.28,
                surface_y: OASIS_SURFACE_Y,
                max_depth: 2.4,
                bank_width: 110.0,
                oasis_green_ring: true,
            },
        ];

        let rivers = vec![RiverSpec {
            name: "main_river".into(),
            control_points: vec![
                [-1700.0, -1700.0, 140.0],
                [-1380.0, -1320.0, 102.0],
                [-1060.0, -960.0, 74.0],
                [-760.0, -640.0, 52.0],
                [-460.0, -360.0, 34.0],
                [-240.0, -230.0, 25.5],
                [-100.0, -150.0, LAKE_SURFACE_Y as f64],
                [120.0, -40.0, 21.0],
                [330.0, 160.0, 19.5],
                [530.0, 430.0, 18.0],
                [660.0, 780.0, 16.0],
                [650.0, 1100.0, 13.0],
                [720.0, 1450.0, 8.0],
                [830.0, 1800.0, 3.0],
                [900.0, 2100.0, 0.0],
            ],
            half_width: 11.0,
            channel_depth: 2.4,
        }];

        let roads = vec![
            RoadSpec {
                name: "main_loop".into(),
                control_points: vec![
                    [-1050.0, 850.0],
                    [-750.0, 850.0],
                    [-250.0, 850.0],
                    [250.0, 850.0],
                    [750.0, 850.0],
                    [1050.0, 850.0],
                    [1130.0, 620.0],
                    [1060.0, 430.0],
                    [1040.0, 150.0],
                    [1010.0, -160.0],
                    [950.0, -520.0],
                    [780.0, -850.0],
                    [480.0, -1080.0],
                    [120.0, -1180.0],
                    [-180.0, -1020.0],
                    [-280.0, -720.0],
                    [-280.0, -420.0],
                    [-380.0, -120.0],
                    [-430.0, 110.0],
                    [-650.0, 330.0],
                    [-880.0, 560.0],
                    [-820.0, 700.0],
                ],
                half_width: 6.0,
                paved: true,
                closed_loop: true,
            },
            RoadSpec {
                name: "mountain_road".into(),
                control_points: vec![
                    [-280.0, -720.0],
                    [-360.0, -800.0],
                    [-450.0, -840.0],
                    [-540.0, -860.0],
                    [-610.0, -900.0],
                    [-650.0, -980.0],
                    [-590.0, -1050.0],
                    [-510.0, -1060.0],
                    [-490.0, -1130.0],
                    [-560.0, -1195.0],
                    [-660.0, -1210.0],
                    [-740.0, -1180.0],
                    [-800.0, -1250.0],
                    [-780.0, -1350.0],
                    [-860.0, -1430.0],
                    [-960.0, -1470.0],
                    [-1040.0, -1560.0],
                    [-1100.0, -1650.0],
                ],
                half_width: 4.5,
                paved: true,
                closed_loop: false,
            },
            RoadSpec {
                name: "dune_track".into(),
                control_points: vec![
                    [1060.0, 430.0],
                    [1240.0, 500.0],
                    [1430.0, 620.0],
                    [1550.0, 800.0],
                    [1480.0, 1000.0],
                    [1270.0, 1090.0],
                    [1050.0, 1140.0],
                    [850.0, 1150.0],
                    [710.0, 1120.0],
                    [640.0, 1105.0],
                    [560.0, 1140.0],
                ],
                half_width: 4.0,
                paved: false,
                closed_loop: false,
            },
            RoadSpec {
                name: "oasis_track".into(),
                control_points: vec![
                    [1010.0, -160.0],
                    [1170.0, -400.0],
                    [1360.0, -380.0],
                    [1470.0, -180.0],
                    [1420.0, 30.0],
                    [1240.0, 90.0],
                    [1040.0, 150.0],
                ],
                half_width: 4.0,
                paved: false,
                closed_loop: false,
            },
        ];

        Self { config, regions, flat_pads, lakes, rivers, roads }
    }
}

/// Domain-warped radial distance to a lake shoreline (metres; inside when `< radius`).
///
/// The warp is bounded to `~0.38 * radius` and skipped outside the basin influence so most map samples stay
/// cheap. The result is smooth and deterministic for a given `seed`.
pub(crate) fn warped_lake_distance(lake: &LakeSpec, seed: u32, x: f64, z: f64) -> f64 {
    let dx = x - lake.center[0];
    let dz = z - lake.center[1];
    let euclid = (dx * dx + dz * dz).sqrt();
    let r = lake.radius.max(1e-3);
    let influence = r * 1.5 + lake.bank_width.max(80.0) + 48.0;
    if euclid > influence {
        return euclid;
    }
    let amp = (lake.warp_fraction.max(0.0) as f64).min(0.4);
    let freq1 = 1.0 / (1.1 * r);
    let n1 = noise2((x * freq1) as f32, (z * freq1) as f32, seed) as f64;
    let n2 = noise2((x * freq1 * 2.0 + 41.7) as f32, (z * freq1 * 2.0 - 17.3) as f32, seed ^ 0x5A5A_A5A5) as f64;
    let offset = r * (amp * n1 + amp * 0.36 * n2);
    let max_offset = r * amp * 1.2;
    let offset = offset.clamp(-max_offset, max_offset);
    euclid - offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_shapes_have_expected_falloff() {
        let box_shape = RegionShape::Box { center: [0.0, 0.0], half_extent: [10.0, 5.0], blend: 10.0 };
        assert_eq!(box_shape.weight(0.0, 0.0), 1.0);
        assert_eq!(box_shape.weight(10.0, 5.0), 1.0);
        assert_eq!(box_shape.weight(20.0, 0.0), 0.0);
        assert!(box_shape.weight(15.0, 0.0) > 0.4 && box_shape.weight(15.0, 0.0) < 0.6);
        let half = RegionShape::HalfPlane { normal: [0.0, 1.0], offset: 5.0, blend: 4.0 };
        assert_eq!(half.weight(0.0, 4.0), 0.0);
        assert!(half.weight(0.0, 7.0) > 0.4 && half.weight(0.0, 7.0) < 0.6);
        assert_eq!(half.weight(0.0, 9.0), 1.0);
        let circle = RegionShape::Circle { center: [1.0, 2.0], radius: 4.0, blend: 4.0 };
        assert_eq!(circle.weight(1.0, 2.0), 1.0);
        assert_eq!(circle.weight(9.0, 2.0), 0.0);
        assert_eq!(RegionShape::GlobalBase.weight(0.0, 0.0), 0.0);
    }

    #[test]
    fn lake_warp_is_organic_and_tight_like() {
        let bp = TerrainBlueprint::test_ground(7);
        let lake = &bp.lakes[0];
        let mut min_r = f64::INFINITY;
        let mut max_r = 0.0f64;
        for i in 0..32 {
            let ang = i as f64 / 32.0 * std::f64::consts::TAU;
            let dir = (ang.cos(), ang.sin());
            // Bisect the warped shoreline `warped_d == radius`.
            let mut lo = 0.2 * lake.radius;
            let mut hi = 2.2 * lake.radius;
            for _ in 0..30 {
                let mid = 0.5 * (lo + hi);
                let d = warped_lake_distance(lake, 0x1234, lake.center[0] + dir.0 * mid, lake.center[1] + dir.1 * mid);
                if d < lake.radius {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            min_r = min_r.min(lo);
            max_r = max_r.max(lo);
        }
        assert!(max_r / min_r > 1.15, "lake warp ratio {} (min {min_r}, max {max_r})", max_r / min_r);
    }
}
