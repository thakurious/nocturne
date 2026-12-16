//! Data contract for data-driven foliage palettes and per-biome grass rules.
//!
//! This module is deliberately game-agnostic: a game or tool supplies a [`FoliageBlueprint`]
//! (species rules, grass rules and a seed) and the scatter/stream modules do the rest. No map
//! layout, biome placement or asset name is hardcoded here; the test-ground preset lives in
//! `presets.rs` as pure data.

use nocturne_core::SurfaceKind;
use nocturne_terrain::biomes::{BiomeKind, BiomeSample};
use nocturne_terrain::WorldTerrain;

/// Stable numeric identifier for a species inside a [`FoliageBlueprint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpeciesId(pub u16);

/// Coarse botanical/asset class used by renderers and tools to pick shading/LOD policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FoliageClass {
    Tree,
    Shrub,
    Cactus,
    Fern,
    Rock,
    Reed,
}

/// Placement and rendering rules for one species.
///
/// All numeric ranges are inclusive. `biome_affinity` is indexed by `BiomeKind::index()`
/// (0 Mountains, 1 Forest, 2 Desert, 3 Grassland, 4 Coast, 5 RiverBed, 6 ProvingGround,
/// 7 Oasis) and holds the per-biome spawn probability weight in `0..=1`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesRule {
    pub id: SpeciesId,
    pub name: String,
    pub asset_rel_path: String,
    pub class: FoliageClass,
    pub biome_affinity: [f32; 8],
    pub min_elevation: f32,
    pub max_elevation: f32,
    pub max_slope_deg: f32,
    pub min_moisture: f32,
    pub max_moisture: f32,
    /// Signed water-depth acceptance window. Dry land uses `0.0..=0.0`; shoreline reeds use
    /// negative-to-positive bounds such as `-0.05..=0.35` so they sit just above or in shallow water.
    pub min_water_depth: f32,
    pub max_water_depth: f32,
    /// Reject when paved or dirt road blend exceeds this value.
    pub road_clearance_blend: f32,
    /// Minimum centre-to-centre Poisson disk radius in metres.
    pub spacing_m: f32,
    pub scale_range: (f32, f32),
    /// Metres the instance base is buried below the sampled surface so roots/rocks never float.
    pub sink_m: f32,
    /// How strongly the instance tilts toward the terrain normal (`0` upright, `1` flush).
    pub align_to_normal: f32,
    pub wind_scale: f32,
    pub casts_shadow: bool,
    pub max_draw_distance_m: f32,
    /// Distance at which the renderer should switch to the species impostor, if any.
    pub impostor_start_m: Option<f32>,
}

impl SpeciesRule {
    /// Weighted biome affinity for a set of biome weights (normally `BiomeSample::weights`).
    pub fn affinity(&self, biome_weights: &[f32; 8]) -> f32 {
        let mut sum = 0.0f32;
        for i in 0..8 {
            let w = biome_weights[i].max(0.0);
            let a = self.biome_affinity[i].clamp(0.0, 1.0);
            sum += w * a;
        }
        sum
    }

    pub fn elevation_ok(&self, height: f32) -> bool {
        height.is_finite() && height >= self.min_elevation && height <= self.max_elevation
    }

    pub fn slope_ok(&self, normal_y: f32) -> bool {
        if !normal_y.is_finite() {
            return false;
        }
        let slope_deg = normal_y.clamp(-1.0, 1.0).acos().to_degrees();
        slope_deg <= self.max_slope_deg
    }

    pub fn moisture_ok(&self, moisture: f32) -> bool {
        moisture.is_finite() && moisture >= self.min_moisture && moisture <= self.max_moisture
    }

    pub fn water_ok(&self, water_depth: f32) -> bool {
        water_depth.is_finite() && water_depth >= self.min_water_depth && water_depth <= self.max_water_depth
    }

    pub fn road_ok(&self, sample: &BiomeSample) -> bool {
        sample.road_blend <= self.road_clearance_blend
            && sample.dirt_track_blend <= self.road_clearance_blend
    }

    /// Whether a terrain sample is a flat pad / proving-ground style exclusion zone.
    pub fn pad_excluded(sample: &BiomeSample) -> bool {
        let pg = BiomeKind::ProvingGround.index();
        sample.dominant == BiomeKind::ProvingGround
            || sample.weights[pg] > 0.35
            || sample.surface == SurfaceKind::Concrete
    }
}

/// Per-biome grass appearance/placement parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrassBiomeRule {
    /// Coverage in `0..=1`; blended smoothly across biome weights.
    pub density: f32,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub blade_width_m: f32,
    /// Linear RGB colour at the blade base.
    pub base_color: [f32; 3],
    /// Linear RGB colour at the blade tip.
    pub tip_color: [f32; 3],
    pub wind_bend: f32,
    pub max_slope_deg: f32,
}

impl Default for GrassBiomeRule {
    fn default() -> Self {
        Self {
            density: 0.0,
            min_height_m: 0.18,
            max_height_m: 0.42,
            blade_width_m: 0.035,
            base_color: [0.06, 0.11, 0.035],
            tip_color: [0.24, 0.32, 0.12],
            wind_bend: 0.45,
            max_slope_deg: 32.0,
        }
    }
}

/// Sampled grass description at one world point, ready to feed a GPU grass map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrassSample {
    pub height_y: f32,
    pub density: f32,
    pub blade_height: f32,
    pub blade_width: f32,
    pub base_rgb: [f32; 3],
    pub tip_rgb: [f32; 3],
    pub wind_bend: f32,
}

/// Complete data-driven foliage preset: species rules, per-biome grass rules and a scatter seed.
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageBlueprint {
    pub seed: u64,
    pub species: Vec<SpeciesRule>,
    /// Indexed by `BiomeKind::index()`.
    pub grass: [GrassBiomeRule; 8],
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl FoliageBlueprint {
    /// Return the species rule with `id`, if present.
    pub fn species(&self, id: SpeciesId) -> Option<&SpeciesRule> {
        self.species.iter().find(|s| s.id == id)
    }

    /// Sample blended grass parameters at a world point.
    ///
    /// Biome grass rules are blended by `BiomeSample::weights` so borders transition smoothly.
    /// Density is forced to `0.0` on paved/dirt roads, Proving Ground / concrete flat pads,
    /// underwater points, snow cover above `0.28`, and slopes steeper than the blended
    /// `max_slope_deg`. The returned height/width/colour values always stay finite.
    pub fn sample_grass_at(&self, terrain: &WorldTerrain, x: f64, z: f64) -> GrassSample {
        let sample = terrain.sample_biome(x, z);
        let height_y = terrain.sample_height(x, z);

        let mut density = 0.0f32;
        let mut min_h = 0.0f32;
        let mut max_h = 0.0f32;
        let mut blade_width = 0.0f32;
        let mut base_rgb = [0.0f32; 3];
        let mut tip_rgb = [0.0f32; 3];
        let mut wind_bend = 0.0f32;
        let mut max_slope_deg = 0.0f32;
        let mut weight_sum = 0.0f32;
        for (i, rule) in self.grass.iter().enumerate() {
            let w = sample.weights[i].max(0.0);
            if w <= 1e-6 {
                continue;
            }
            weight_sum += w;
            density += w * rule.density.clamp(0.0, 1.0);
            min_h += w * rule.min_height_m.max(0.0);
            max_h += w * rule.max_height_m.max(rule.min_height_m);
            blade_width += w * rule.blade_width_m.max(1e-4);
            wind_bend += w * rule.wind_bend.max(0.0);
            max_slope_deg += w * rule.max_slope_deg;
            for c in 0..3 {
                base_rgb[c] += w * rule.base_color[c].max(0.0);
                tip_rgb[c] += w * rule.tip_color[c].max(0.0);
            }
        }
        if weight_sum > 1e-6 {
            let inv = 1.0 / weight_sum;
            density *= inv;
            min_h *= inv;
            max_h *= inv;
            blade_width *= inv;
            wind_bend *= inv;
            max_slope_deg *= inv;
            for c in 0..3 {
                base_rgb[c] *= inv;
                tip_rgb[c] *= inv;
            }
        } else {
            let fallback = GrassBiomeRule::default();
            density = 0.0;
            min_h = fallback.min_height_m;
            max_h = fallback.max_height_m;
            blade_width = fallback.blade_width_m;
            wind_bend = fallback.wind_bend;
            max_slope_deg = fallback.max_slope_deg;
            base_rgb = fallback.base_color;
            tip_rgb = fallback.tip_color;
        }
        if max_h < min_h {
            std::mem::swap(&mut min_h, &mut max_h);
        }

        // Hard exclusions mandated by the runtime contract.
        if sample.road_blend > 0.0 || sample.dirt_track_blend > 0.0 {
            density = 0.0;
        }
        if SpeciesRule::pad_excluded(&sample) {
            density = 0.0;
        }
        if sample.water_depth > 0.0 {
            density = 0.0;
        }
        // Snow fades smoothly from the onset of cover and hard-stops before bright snowbanks.
        density *= 1.0 - smoothstep(0.08, 0.26, sample.snow);
        if sample.snow > 0.28 {
            density = 0.0;
        }
        // Proving-ground flat pads fade out softly around their blend edge.
        let pg = BiomeKind::ProvingGround.index();
        density *= 1.0 - smoothstep(0.15, 0.35, sample.weights[pg]);
        // Slight drying near roads without a hard pop (already zero on the road itself).
        let road = sample.road_blend.max(sample.dirt_track_blend);
        density *= 1.0 - smoothstep(0.02, 0.25, road);

        let normal = terrain.sample_normal(x, z, 1.0);
        let slope_deg = normal.y.clamp(-1.0, 1.0).acos().to_degrees();
        if slope_deg > max_slope_deg || normal.y <= 0.05 {
            density = 0.0;
        }
        density = if density.is_finite() { density.clamp(0.0, 1.0) } else { 0.0 };

        // Deterministic per-point height variation keeps blades varied without a global RNG.
        let cell_x = (x * 64.0).floor() as i64 as u32;
        let cell_z = (z * 64.0).floor() as i64 as u32;
        let rnd = nocturne_core::rng::hash01(cell_x, cell_z, self.seed as u32);
        if !min_h.is_finite() || !max_h.is_finite() || !rnd.is_finite() {
            min_h = 0.0;
            max_h = 0.0;
        }
        let blade_height = lerp(min_h, max_h, rnd.clamp(0.0, 1.0)).max(0.0);
        let blade_width = if blade_width.is_finite() { blade_width.max(1e-4) } else { 0.035 };
        let wind_bend = if wind_bend.is_finite() { wind_bend.max(0.0) } else { 0.0 };
        for c in 0..3 {
            if !base_rgb[c].is_finite() {
                base_rgb[c] = 0.0;
            }
            if !tip_rgb[c].is_finite() {
                tip_rgb[c] = 0.0;
            }
        }

        GrassSample {
            height_y: if height_y.is_finite() { height_y } else { 0.0 },
            density,
            blade_height,
            blade_width,
            base_rgb,
            tip_rgb,
            wind_bend,
        }
    }
}

/// Default empty blueprint (no species, zero-density grass everywhere) for tooling/tests.
impl Default for FoliageBlueprint {
    fn default() -> Self {
        Self {
            seed: 0,
            species: Vec::new(),
            grass: [GrassBiomeRule::default(); 8],
        }
    }
}

/// Convenience: a blueprint with a zero-density grass array for a configured terrain.
pub fn empty_blueprint(seed: u64) -> FoliageBlueprint {
    FoliageBlueprint { seed, species: Vec::new(), grass: [GrassBiomeRule { density: 0.0, ..GrassBiomeRule::default() }; 8] }
}
