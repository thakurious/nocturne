//! nocturne_foliage: data-driven multi-biome foliage palettes, seeded per-tile Poisson scatter,
//! snapshot relaxation and grass sampling rules.
//!
//! Engine crate only: depends on `glam`, `nocturne_core` and `nocturne_terrain`. Games supply a
//! [`palette::FoliageBlueprint`] (species rules, per-biome grass rules, seed); the test-ground
//! preset lives in [`presets`] as pure data. Scatter is deterministic from `(seed, tile coord)` so
//! tile streaming never needs to store instances on disk.

pub mod palette;
pub mod presets;
pub mod scatter;
pub mod stream;

pub use palette::{
    empty_blueprint, FoliageBlueprint, FoliageClass, GrassBiomeRule, GrassSample, SpeciesId, SpeciesRule,
};
pub use presets::test_ground_foliage;
pub use scatter::{
    relax_positions_cpu, scatter_tile, stable_instance_id, FoliageInstance, TileFoliage,
};
pub use stream::FoliageCache;

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2;
    use nocturne_core::SurfaceKind;
    use nocturne_terrain::blueprint::{
        BiomeProfile, BiomeRegion, FlatPadSpec, RegionShape, RoadSpec, TerrainBlueprint,
    };
    use nocturne_terrain::{BiomeKind, TerrainConfig, TileCoord, WorldTerrain};
    use std::sync::OnceLock;
    use std::time::Instant;

    fn terrain() -> &'static WorldTerrain {
        static TERRAIN: OnceLock<WorldTerrain> = OnceLock::new();
        TERRAIN.get_or_init(|| WorldTerrain::new(TerrainConfig::default()))
    }

    fn blueprint() -> FoliageBlueprint {
        test_ground_foliage(0xF0_1A6E)
    }

    fn species_name(bp: &FoliageBlueprint, id: SpeciesId) -> &str {
        bp.species(id).map(|s| s.name.as_str()).unwrap_or("")
    }

    fn species_for(bp: &FoliageBlueprint, id: SpeciesId) -> &SpeciesRule {
        bp.species(id).expect("species id present in blueprint")
    }

    fn scatter(coord: TileCoord, bp: &FoliageBlueprint) -> TileFoliage {
        scatter_tile(coord, terrain(), bp)
    }

    fn count_by_name(tile: &TileFoliage, bp: &FoliageBlueprint, name: &str) -> usize {
        tile.instances
            .iter()
            .filter(|i| species_name(bp, i.species) == name)
            .count()
    }

    fn assert_spacing_invariant(tile: &TileFoliage, bp: &FoliageBlueprint) {
        for i in 0..tile.instances.len() {
            let a = &tile.instances[i];
            let ra = species_for(bp, a.species);
            for j in (i + 1)..tile.instances.len() {
                let b = &tile.instances[j];
                if a.species != b.species {
                    continue;
                }
                let d = a.world_pos.distance_xz(b.world_pos);
                assert!(
                    d >= ra.spacing_m as f64 - 1e-4,
                    "{} pair {} {} closer than spacing {}: {:.4} m",
                    ra.name,
                    a.stable_id,
                    b.stable_id,
                    ra.spacing_m,
                    d
                );
            }
        }
    }

    fn assert_constraints(tile: &TileFoliage, bp: &FoliageBlueprint) {
        let t = terrain();
        for inst in &tile.instances {
            let rule = species_for(bp, inst.species);
            let s = t.sample_biome(inst.world_pos.x, inst.world_pos.z);
            assert!(rule.road_ok(&s), "{} instance on road: {:?}", rule.name, s.road_blend);
            assert!(!SpeciesRule::pad_excluded(&s), "{} instance on pad", rule.name);
            assert!(rule.moisture_ok(s.moisture), "{} moisture {} out of range", rule.name, s.moisture);
            assert!(rule.water_ok(s.water_depth), "{} water {} out of range", rule.name, s.water_depth);
            let h = t.sample_height(inst.world_pos.x, inst.world_pos.z);
            assert!(rule.elevation_ok(h), "{} height {} out of range", rule.name, h);
            let n = t.sample_normal(inst.world_pos.x, inst.world_pos.z, 1.0);
            assert!(rule.slope_ok(n.y), "{} slope out of range", rule.name);
            assert!(inst.world_pos.x.is_finite() && inst.world_pos.y.is_finite() && inst.world_pos.z.is_finite());
            assert!(inst.yaw.is_finite() && inst.tilt_x.is_finite() && inst.tilt_z.is_finite());
            assert!(inst.scale >= rule.scale_range.0.min(rule.scale_range.1) - 1e-5);
            assert!(inst.scale <= rule.scale_range.0.max(rule.scale_range.1) + 1e-5);
            assert!((-1.0..=1.0).contains(&inst.tint_shift));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_species(
        id: u16,
        name: &str,
        class: FoliageClass,
        biome_affinity: [f32; 8],
        min_elevation: f32,
        max_elevation: f32,
        max_slope_deg: f32,
        min_moisture: f32,
        max_moisture: f32,
        min_water_depth: f32,
        max_water_depth: f32,
        spacing_m: f32,
    ) -> SpeciesRule {
        SpeciesRule {
            id: SpeciesId(id),
            name: name.to_string(),
            asset_rel_path: format!("assets/plants/{name}/model.glb"),
            class,
            biome_affinity,
            min_elevation,
            max_elevation,
            max_slope_deg,
            min_moisture,
            max_moisture,
            min_water_depth,
            max_water_depth,
            road_clearance_blend: 0.05,
            spacing_m,
            scale_range: (0.8, 1.2),
            sink_m: 0.1,
            align_to_normal: 0.1,
            wind_scale: 1.0,
            casts_shadow: true,
            max_draw_distance_m: 200.0,
            impostor_start_m: None,
        }
    }

    fn affinity(entries: &[(usize, f32)]) -> [f32; 8] {
        let mut out = [0.0; 8];
        for &(i, w) in entries {
            out[i] = w;
        }
        out
    }

    // --- Green path & relaxation ---

    fn brute_relax(pts: &mut [Vec2], iterations: usize, initial_step: f32, decay: f32) {
        let n = pts.len();
        let mut snapshot = vec![Vec2::ZERO; n];
        let mut step = initial_step;
        for _ in 0..iterations {
            snapshot.copy_from_slice(pts);
            for i in 0..n {
                let pi = snapshot[i];
                let mut best_dist2 = f32::INFINITY;
                let mut best_j = i;
                for j in 0..n {
                    if j == i {
                        continue;
                    }
                    let d = pi - snapshot[j];
                    let d2 = d.x * d.x + d.y * d.y;
                    if d2 < best_dist2 {
                        best_dist2 = d2;
                        best_j = j;
                    }
                }
                if best_j == i || best_dist2 <= 0.0 {
                    continue;
                }
                let d = pi - snapshot[best_j];
                let len = d.length();
                if len > 1e-12 {
                    pts[i] = pi + d * (step / len);
                }
            }
            step *= decay;
        }
    }

    #[test]
    fn relax_grid_path_matches_brute_reference() {
        // 80 deterministic pseudo-random points exercise the spatial-grid nearest-neighbour path
        // (threshold 32) and must match the guide's brute snapshot reference exactly.
        let mut pts = Vec::new();
        let mut state = 0x1234_5678u32;
        for i in 0..80 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = ((state >> 8) as f32 / 16_777_216.0) * 100.0 + (i % 7) as f32 * 0.01;
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let y = ((state >> 8) as f32 / 16_777_216.0) * 100.0;
            pts.push(Vec2::new(x, y));
        }
        let mut reference = pts.clone();
        brute_relax(&mut reference, 3, 0.01, 0.5);
        relax_positions_cpu(&mut pts, 3, 0.01, 0.5);
        for (a, b) in pts.iter().zip(reference.iter()) {
            assert_eq!(a.x.to_bits(), b.x.to_bits(), "grid relax diverged: {a:?} vs {b:?}");
            assert_eq!(a.y.to_bits(), b.y.to_bits(), "grid relax diverged: {a:?} vs {b:?}");
        }
    }

    #[test]
    fn relax_matches_blueprint_bin_worked_case() {
        let mut pts = [Vec2::new(0.5, 0.5), Vec2::new(1.5, 0.5)];
        relax_positions_cpu(&mut pts, 3, 0.01, 0.5);
        assert!((pts[0].x - 0.4825).abs() < 1e-5, "p0={:?}", pts[0]);
        assert!((pts[0].y - 0.5).abs() < 1e-5);
        assert!((pts[1].x - 1.5175).abs() < 1e-5, "p1={:?}", pts[1]);
        assert!((pts[1].y - 0.5).abs() < 1e-5);
        let sep = (pts[1] - pts[0]).length();
        assert!((sep - 1.035).abs() < 1e-4, "separation {sep}");
    }

    #[test]
    fn relax_uses_snapshot_order_not_in_place() {
        let mut pts = [Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(4.0, 0.0)];
        relax_positions_cpu(&mut pts, 1, 0.25, 1.0);
        let expected = [-0.25, 2.25, 4.25];
        for (got, want) in pts.iter().zip(expected.iter()) {
            assert!((got.x - *want).abs() < 1e-5, "got {:?} expected x={}", pts, want);
            assert!(got.y.abs() < 1e-6);
        }
    }

    #[test]
    fn relax_handles_degenerate_inputs_and_keeps_containment() {
        let mut one = [Vec2::new(1.0, 2.0)];
        relax_positions_cpu(&mut one, 3, 0.01, 0.5);
        assert_eq!(one[0], Vec2::new(1.0, 2.0));
        let mut empty: [Vec2; 0] = [];
        relax_positions_cpu(&mut empty, 3, 0.01, 0.5);
        let mut coincident = [Vec2::new(3.0, 3.0), Vec2::new(3.0, 3.0)];
        relax_positions_cpu(&mut coincident, 3, 0.01, 0.5);
        assert_eq!(coincident[0], coincident[1]);
        assert!(coincident.iter().all(|p| p.is_finite()));
        let mut bad = [Vec2::new(f32::NAN, 0.0), Vec2::new(1.0, 0.0)];
        relax_positions_cpu(&mut bad, 3, 0.01, 0.5);
        assert!(bad[0].x.is_nan());
    }

    // --- Poisson scatter invariants ---

    #[test]
    fn poisson_minimum_spacing_invariant_forest_and_other_biomes() {
        let bp = blueprint();
        for coord in [TileCoord::new(0, -8), TileCoord::new(14, 4), TileCoord::new(12, -1)] {
            let tile = scatter(coord, &bp);
            assert!(!tile.instances.is_empty(), "tile {:?} produced no instances", coord);
            assert_spacing_invariant(&tile, &bp);
        }
        println!("spacing invariant ok on forest, desert and oasis tiles");
    }

    #[test]
    fn scatter_is_deterministic_bit_identical() {
        let bp = blueprint();
        let coord = TileCoord::new(0, -8);
        let a = scatter(coord, &bp);
        let b = scatter(coord, &bp);
        assert_eq!(a.instances.len(), b.instances.len());
        assert!(!a.instances.is_empty());
        for (ia, ib) in a.instances.iter().zip(b.instances.iter()) {
            assert_eq!(ia.stable_id, ib.stable_id);
            assert_eq!(ia.species, ib.species);
            assert_eq!(ia.world_pos.x.to_bits(), ib.world_pos.x.to_bits());
            assert_eq!(ia.world_pos.y.to_bits(), ib.world_pos.y.to_bits());
            assert_eq!(ia.world_pos.z.to_bits(), ib.world_pos.z.to_bits());
            assert_eq!(ia.yaw.to_bits(), ib.yaw.to_bits());
            assert_eq!(ia.tilt_x.to_bits(), ib.tilt_x.to_bits());
            assert_eq!(ia.tilt_z.to_bits(), ib.tilt_z.to_bits());
            assert_eq!(ia.scale.to_bits(), ib.scale.to_bits());
            assert_eq!(ia.tint_shift.to_bits(), ib.tint_shift.to_bits());
        }
        assert_eq!(a, b);
        // A different blueprint seed changes placements and ids.
        let other = scatter(coord, &test_ground_foliage(0x1234_5678));
        let same_count = a.instances.len() == other.instances.len();
        let differs = a
            .instances
            .iter()
            .zip(other.instances.iter())
            .any(|(ia, ib)| ia.stable_id != ib.stable_id || ia.world_pos.x.to_bits() != ib.world_pos.x.to_bits());
        assert!(!same_count || differs, "seed change did not alter scatter");
    }

    #[test]
    fn stable_ids_unique_and_match_identity_tuple() {
        let bp = blueprint();
        let coord = TileCoord::new(0, -8);
        let tile = scatter(coord, &bp);
        let mut ids = std::collections::HashSet::new();
        let mut local_counts = std::collections::HashMap::<SpeciesId, u32>::new();
        for inst in &tile.instances {
            assert!(ids.insert(inst.stable_id), "duplicate stable id {}", inst.stable_id);
            let idx = local_counts.entry(inst.species).or_insert(0);
            let expected = stable_instance_id(bp.seed, coord, inst.species, *idx);
            assert_eq!(inst.stable_id, expected, "stable id not derived from identity tuple");
            *idx += 1;
        }
        // Same tuple always gives the same id; changing any component changes it.
        let base = stable_instance_id(bp.seed, coord, SpeciesId(1), 7);
        assert_eq!(base, stable_instance_id(bp.seed, coord, SpeciesId(1), 7));
        assert_ne!(base, stable_instance_id(bp.seed + 1, coord, SpeciesId(1), 7));
        assert_ne!(base, stable_instance_id(bp.seed, TileCoord::new(1, -8), SpeciesId(1), 7));
        assert_ne!(base, stable_instance_id(bp.seed, coord, SpeciesId(2), 7));
        assert_ne!(base, stable_instance_id(bp.seed, coord, SpeciesId(1), 8));
    }

    #[test]
    fn instances_respect_rule_constraints() {
        let bp = blueprint();
        for coord in [
            TileCoord::new(0, -8),
            TileCoord::new(14, 4),
            TileCoord::new(-12, -12),
            TileCoord::new(12, -1),
        ] {
            let tile = scatter(coord, &bp);
            assert!(!tile.instances.is_empty(), "tile {coord:?} empty");
            assert_constraints(&tile, &bp);
        }
    }

    #[test]
    fn natural_scatter_produces_groves_and_clearings() {
        use crate::scatter::natural_grove_density;
        let bp = blueprint();
        let t = terrain();
        // 4x4 block of Forest tiles around the known dense forest tile (0,-8).
        let mut points: Vec<(f64, f64)> = Vec::new();
        let mut per_tile: Vec<Vec<(f64, f64)>> = Vec::new();
        for tz in -10..-6 {
            for tx in -1..3 {
                let coord = TileCoord::new(tx, tz);
                let tile = scatter(coord, &bp);
                let mut local_pts = Vec::new();
                for inst in &tile.instances {
                    if inst.species == SpeciesId(1) {
                        points.push((inst.world_pos.x, inst.world_pos.z));
                        local_pts.push((inst.world_pos.x, inst.world_pos.z));
                    }
                }
                per_tile.push(local_pts);
            }
        }
        assert!(points.len() > 40, "too few forest oaks across 4x4 tiles: {}", points.len());
        // 512x512 m block binned into 16x16 cells of 32 m: real scatter has both empty clearings and
        // dense groves instead of a uniform lattice.
        let x0 = -128.0f64;
        let z0 = -1280.0f64;
        let cell = 32.0f64;
        let mut counts = vec![0u32; 16 * 16];
        for &(x, z) in &points {
            let cx = ((x - x0) / cell).floor() as i64;
            let cz = ((z - z0) / cell).floor() as i64;
            if (0..16).contains(&cx) && (0..16).contains(&cz) {
                counts[(cz * 16 + cx) as usize] += 1;
            }
        }
        let max_cell = *counts.iter().max().unwrap();
        let zero_cells = counts.iter().filter(|&&c| c == 0).count();
        let occupied = 16 * 16 - zero_cells;
        let mean_occ = points.len() as f32 / occupied.max(1) as f32;
        // Nearest-neighbour distance distribution for oaks within each tile (Poisson clearance is enforced
        // per tile; cross-tile pairs are independent). Deterministic O(n^2), ~hundreds of points.
        let mut nn: Vec<f32> = Vec::with_capacity(points.len());
        for tile_pts in &per_tile {
            for i in 0..tile_pts.len() {
                let mut best = f64::INFINITY;
                for j in 0..tile_pts.len() {
                    if i == j {
                        continue;
                    }
                    let dx = tile_pts[i].0 - tile_pts[j].0;
                    let dz = tile_pts[i].1 - tile_pts[j].1;
                    let d2 = dx * dx + dz * dz;
                    if d2 < best {
                        best = d2;
                    }
                }
                if best.is_finite() {
                    nn.push(best.sqrt() as f32);
                }
            }
        }
        let nn_mean = nn.iter().sum::<f32>() / nn.len() as f32;
        let nn_var = nn.iter().map(|d| (d - nn_mean).powi(2)).sum::<f32>() / nn.len() as f32;
        let nn_cv = nn_var.sqrt() / nn_mean.max(1e-6);
        let nn_min = nn.iter().fold(f32::INFINITY, |a, &b| a.min(b));
        let nn_max = nn.iter().fold(0.0f32, |a, &b| a.max(b));
        // Directly verify the world-space grove mask has both clearings (0.0) and dense cores.
        let mut clear = 0usize;
        let mut core = 0usize;
        for iz in 0..64 {
            for ix in 0..64 {
                let wx = x0 + (ix as f64 + 0.5) * 8.0;
                let wz = z0 + (iz as f64 + 0.5) * 8.0;
                let g = natural_grove_density(wx, wz, bp.seed, FoliageClass::Tree);
                if g < 0.22 {
                    clear += 1;
                }
                if g > 0.78 {
                    core += 1;
                }
            }
        }
        println!(
            "natural groves: oaks {}, zero cells {zero_cells}/256, max cell {max_cell}, occupied mean {mean_occ:.2}, NN mean {nn_mean:.2}, min {nn_min:.2}, max {nn_max:.2}, CV {nn_cv:.3}, mask clear {clear}/4096, core {core}/4096",
            points.len()
        );
        let _ = &t;
        let overall_mean = points.len() as f32 / 256.0;
        assert!(zero_cells >= 32, "expected open clearings (zero cells {zero_cells}/256)");
        assert!(max_cell >= 5, "expected dense grove cells (max_cell {max_cell})");
        assert!(
            max_cell as f32 > 2.0 * overall_mean,
            "groves are not clustered: max {max_cell}, tile-block mean {overall_mean:.2}"
        );
        assert!(nn_cv > 0.15, "nearest-neighbour distance CV {nn_cv:.3} too uniform for natural groves");
        assert!(nn_max > 2.0 * nn_min, "NN distances too uniform: {nn_min:.2}..{nn_max:.2}");
        assert!(clear > 200 && core > 200, "grove mask lacks clearings/cores: {clear}/{core}");
        // The grove mask is continuous across tile seams: neighbouring world samples differ smoothly.
        let a = natural_grove_density(127.995, -940.0, bp.seed, FoliageClass::Tree);
        let b = natural_grove_density(128.005, -940.0, bp.seed, FoliageClass::Tree);
        assert!((a - b).abs() < 0.05, "grove mask discontinuity across tile seam: {a} vs {b}");
    }

    // --- Multi-biome differentiation ---

    #[test]
    fn forest_tile_spawns_oak_birch_fern_without_desert_species() {
        let bp = blueprint();
        let tile = scatter(TileCoord::new(0, -8), &bp);
        let oak = count_by_name(&tile, &bp, "English Oak");
        let birch = count_by_name(&tile, &bp, "Silver Birch");
        let fern = count_by_name(&tile, &bp, "Western Sword Fern");
        let rock = count_by_name(&tile, &bp, "Granite Boulder");
        let saguaro = count_by_name(&tile, &bp, "Saguaro");
        let barrel = count_by_name(&tile, &bp, "Golden Barrel Cactus");
        let palm = count_by_name(&tile, &bp, "Canary Island Date Palm");
        println!(
            "forest tile (0,-8): total {}, oak {oak}, birch {birch}, fern {fern}, rock {rock}",
            tile.instances.len()
        );
        assert!(oak > 0, "forest tile has no English Oak");
        assert!(birch > 0, "forest tile has no Silver Birch");
        assert!(fern > 0, "forest tile has no Western Sword Fern");
        assert_eq!(saguaro, 0, "forest tile spawned Saguaro");
        assert_eq!(barrel, 0, "forest tile spawned Golden Barrel Cactus");
        assert_eq!(palm, 0, "forest tile spawned Date Palm");
    }

    #[test]
    fn desert_tile_spawns_cactus_shrub_rocks_without_forest_species() {
        let bp = blueprint();
        let tile = scatter(TileCoord::new(14, 4), &bp);
        let saguaro = count_by_name(&tile, &bp, "Saguaro");
        let barrel = count_by_name(&tile, &bp, "Golden Barrel Cactus");
        let creosote = count_by_name(&tile, &bp, "Creosote Bush");
        let sandstone = count_by_name(&tile, &bp, "Red Sandstone");
        let namaqua = count_by_name(&tile, &bp, "Namaqualand Boulder");
        let oak = count_by_name(&tile, &bp, "English Oak");
        let spruce = count_by_name(&tile, &bp, "Blue Spruce");
        let pine = count_by_name(&tile, &bp, "Scots Pine");
        println!(
            "desert tile (14,4): total {}, saguaro {saguaro}, barrel {barrel}, creosote {creosote}, sandstone {sandstone}, namaqua {namaqua}",
            tile.instances.len()
        );
        assert!(saguaro > 0, "desert tile has no Saguaro");
        assert!(barrel > 0, "desert tile has no Golden Barrel Cactus");
        assert!(creosote > 0, "desert tile has no Creosote Bush");
        assert_eq!(oak, 0, "desert tile spawned English Oak");
        assert_eq!(spruce, 0, "desert tile spawned Blue Spruce");
        assert_eq!(pine, 0, "desert tile spawned Scots Pine");
    }

    #[test]
    fn mountain_tile_spawns_pine_spruce_boulder_without_palm_or_cactus() {
        let bp = blueprint();
        let coord = TileCoord::new(-12, -12);
        let tile = scatter(coord, &bp);
        let pine = count_by_name(&tile, &bp, "Scots Pine");
        let spruce = count_by_name(&tile, &bp, "Blue Spruce");
        let rock = count_by_name(&tile, &bp, "Granite Boulder");
        let palm = count_by_name(&tile, &bp, "Canary Island Date Palm");
        let saguaro = count_by_name(&tile, &bp, "Saguaro");
        let barrel = count_by_name(&tile, &bp, "Golden Barrel Cactus");
        println!(
            "mountain tile {coord:?}: total {}, pine {pine}, spruce {spruce}, rock {rock}",
            tile.instances.len()
        );
        assert!(pine > 0, "mountain tile has no Scots Pine");
        assert!(spruce > 0, "mountain tile has no Blue Spruce");
        assert!(rock > 0, "mountain tile has no Granite Boulder");
        assert_eq!(palm, 0, "mountain tile spawned Date Palm");
        assert_eq!(saguaro, 0, "mountain tile spawned Saguaro");
        assert_eq!(barrel, 0, "mountain tile spawned Golden Barrel Cactus");
    }

    #[test]
    fn oasis_tile_spawns_date_palms_and_shoreline_reeds() {
        let bp = blueprint();
        let coord = TileCoord::new(12, -1);
        let tile = scatter(coord, &bp);
        let palm = count_by_name(&tile, &bp, "Canary Island Date Palm");
        let cattail = count_by_name(&tile, &bp, "Broadleaf Cattail");
        let saguaro = count_by_name(&tile, &bp, "Saguaro");
        println!(
            "oasis tile {coord:?}: total {}, palm {palm}, cattail {cattail}",
            tile.instances.len()
        );
        assert!(palm > 0, "oasis tile has no Canary Island Date Palm");
        assert!(cattail > 0, "oasis tile has no Broadleaf Cattail");
        assert_eq!(saguaro, 0, "oasis tile spawned Saguaro");
    }

    #[test]
    fn proving_ground_tile_is_completely_empty() {
        let bp = blueprint();
        let coord = TileCoord::new(0, 6);
        let tile = scatter(coord, &bp);
        assert!(tile.instances.is_empty(), "proving ground tile has {} instances", tile.instances.len());
        for &(x, z) in &[(16.0, 800.0), (64.0, 850.0), (110.0, 880.0), (40.0, 780.0)] {
            let g = bp.sample_grass_at(terrain(), x, z);
            assert_eq!(g.density, 0.0, "proving ground grass density {} at ({x},{z})", g.density);
        }
        let g = bp.sample_grass_at(terrain(), 0.0, 850.0);
        assert_eq!(g.density, 0.0);
    }

    #[test]
    fn paved_road_samples_have_zero_grass_and_zero_instances_on_road() {
        let bp = blueprint();
        let t = terrain();
        // Straight paved strip through the proving ground and main loop samples elsewhere.
        for &(x, z) in &[(0.0, 850.0), (-400.0, 850.0), (700.0, 850.0)] {
            let s = t.sample_biome(x, z);
            assert!(s.road_blend > 0.5, "expected paved road sample at ({x},{z}), blend {}", s.road_blend);
            let g = bp.sample_grass_at(t, x, z);
            assert_eq!(g.density, 0.0, "grass on paved road at ({x},{z})");
        }
        // Scatter the proving ground road tile and a grassland tile crossed by the main loop.
        let tile = scatter(TileCoord::new(0, 6), &bp);
        assert!(tile.instances.is_empty());
        let mut checked_tiles = 0usize;
        for sample in t.roads().main_loop.samples().iter().step_by(17) {
            let coord = nocturne_terrain::WorldPos::new(sample.x, 0.0, sample.z).tile_coord(t.config().tile_size);
            let tl = scatter(coord, &bp);
            for inst in &tl.instances {
                let s = t.sample_biome(inst.world_pos.x, inst.world_pos.z);
                let rule = species_for(&bp, inst.species);
                assert!(
                    s.road_blend <= rule.road_clearance_blend
                        && s.dirt_track_blend <= rule.road_clearance_blend,
                    "{} instance on road at ({}, {}) blend {}",
                    rule.name,
                    inst.world_pos.x,
                    inst.world_pos.z,
                    s.road_blend
                );
            }
            checked_tiles += 1;
            if checked_tiles >= 2 {
                break;
            }
        }
    }

    // --- Grass rules ---

    #[test]
    fn grass_sample_finite_and_smooth_across_all_eight_biomes() {
        let bp = blueprint();
        let t = terrain();
        let mut found: [Option<(f64, f64)>; 8] = [None; 8];
        let mut z = -2400.0f64;
        'scan: while z <= 2400.0 {
            let mut x = -2400.0f64;
            while x <= 2400.0 {
                let s = t.sample_biome(x, z);
                let idx = s.dominant.index();
                if found[idx].is_none() && s.road_blend == 0.0 && s.dirt_track_blend == 0.0 {
                    found[idx] = Some((x, z));
                }
                let all_found = found.iter().all(|v| v.is_some());
                x += 32.0;
                if all_found {
                    break 'scan;
                }
            }
            z += 32.0;
        }
        for (idx, spot) in found.iter().enumerate() {
            let (x, z) = spot.unwrap_or_else(|| panic!("no sample found for biome index {idx}"));
            let g = bp.sample_grass_at(t, x, z);
            assert!(g.height_y.is_finite(), "height_y not finite for biome {idx}");
            assert!(g.density.is_finite() && (0.0..=1.0).contains(&g.density), "density {} for biome {idx}", g.density);
            assert!(g.blade_height.is_finite() && g.blade_height > 0.0, "height {} for biome {idx}", g.blade_height);
            assert!(g.blade_width.is_finite() && g.blade_width > 0.0);
            assert!(g.wind_bend.is_finite() && g.wind_bend >= 0.0);
            assert!(g.base_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(g.tip_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
        }
        // Smooth blend: two points 0.5 m apart inside the grassland section differ only slightly.
        let g0 = bp.sample_grass_at(t, -1600.0, 1100.0);
        let g1 = bp.sample_grass_at(t, -1600.5, 1100.0);
        let d: f32 = (0..3).map(|c| (g0.tip_rgb[c] - g1.tip_rgb[c]).abs()).fold(0.0, f32::max);
        assert!(d < 0.25, "grass colour jumped between nearby samples: {d}");
        assert!(g0.density > 0.5, "grassland grass density {}", g0.density);
    }

    #[test]
    fn grass_zero_underwater_on_snow_and_on_steep_cliffs() {
        let bp = blueprint();
        let t = terrain();
        let lake = bp.sample_grass_at(t, -100.0, -150.0);
        assert!(t.sample_biome(-100.0, -150.0).water_depth > 0.0);
        assert_eq!(lake.density, 0.0, "grass underwater");

        // Find a snowy mountain sample and a steep sample.
        let mut snow_spot = None;
        let mut steep_spot = None;
        for i in 0..4000usize {
            let fx = ((i * 7919 + 31) % 4001) as f64 / 4001.0;
            let fz = ((i * 6271 + 97) % 4003) as f64 / 4003.0;
            let x = -2560.0 + fx * 2400.0;
            let z = -2560.0 + fz * 2400.0;
            let s = t.sample_biome(x, z);
            if snow_spot.is_none() && s.snow > 0.36 {
                snow_spot = Some((x, z));
            }
            if steep_spot.is_none() {
                let n = t.sample_normal(x, z, 1.0);
                let deg = n.y.clamp(-1.0, 1.0).acos().to_degrees();
                if deg > 50.0 && s.water_depth == 0.0 && s.road_blend == 0.0 {
                    steep_spot = Some((x, z));
                }
            }
            if snow_spot.is_some() && steep_spot.is_some() {
                break;
            }
        }
        let (sx, sz) = snow_spot.expect("snow sample on the test ground");
        assert_eq!(bp.sample_grass_at(t, sx, sz).density, 0.0, "grass on snow");
        if let Some((cx, cz)) = steep_spot {
            let g = bp.sample_grass_at(t, cx, cz);
            assert_eq!(g.density, 0.0, "grass on steep slope at ({cx},{cz})");
        } else {
            // Guaranteed cliff test with a custom ultra-strict slope limit.
            let mut custom = bp.clone();
            custom.grass = std::array::from_fn(|_| GrassBiomeRule { max_slope_deg: 0.1, density: 1.0, ..GrassBiomeRule::default() });
            let mut steep_found = false;
            for i in 0..200usize {
                let x = -2400.0 + i as f64 * 7.0;
                let z = -2350.0;
                let n = t.sample_normal(x, z, 1.0);
                if n.y.clamp(-1.0, 1.0).acos().to_degrees() > 0.5 {
                    let g = custom.sample_grass_at(t, x, z);
                    if t.sample_biome(x, z).water_depth == 0.0 && !SpeciesRule::pad_excluded(&t.sample_biome(x, z)) {
                        assert_eq!(g.density, 0.0, "slope clamp failed");
                        steep_found = true;
                        break;
                    }
                }
            }
            assert!(steep_found, "could not find any sloped point");
        }
    }

    #[test]
    fn preset_contains_required_species_spacings_and_grass_densities() {
        let bp = blueprint();
        assert_eq!(bp.grass[BiomeKind::Forest.index()].density, 0.92);
        assert_eq!(bp.grass[BiomeKind::Mountains.index()].density, 0.45);
        assert_eq!(bp.grass[BiomeKind::Desert.index()].density, 0.16);
        assert_eq!(bp.grass[BiomeKind::Grassland.index()].density, 0.98);
        assert_eq!(bp.grass[BiomeKind::RiverBed.index()].density, 0.92);
        assert_eq!(bp.grass[BiomeKind::Oasis.index()].density, 0.92);
        assert_eq!(bp.grass[BiomeKind::ProvingGround.index()].density, 0.0);
        let find = |name: &str, spacing: f32| {
            bp.species.iter().any(|s| s.name == name && (s.spacing_m - spacing).abs() < 1e-4)
        };
        assert!(find("English Oak", 11.5));
        assert!(find("European Beech", 12.5));
        assert!(find("Paper Birch", 14.5));
        assert!(find("Silver Birch", 58.0));
        assert!(find("Western Sword Fern", 1.6));
        assert!(find("Granite Boulder", 6.5));
        assert!(find("Mossy Outcrop Rock", 8.0));
        assert!(find("Mossy Fallen Timber", 18.0));
        assert!(find("Scots Pine", 10.5));
        assert!(find("Blue Spruce", 10.5));
        assert!(find("Douglas Fir", 10.0));
        assert!(find("Saguaro", 11.0));
        assert!(find("Golden Barrel Cactus", 4.5));
        assert!(find("Creosote Bush", 4.8));
        assert!(find("Blue Agave", 9.5));
        assert!(find("Wild Rooibos Bush", 10.0));
        assert!(find("Canary Island Date Palm", 6.5));
        assert!(find("Red Sandstone", 7.5));
        assert!(find("Namaqualand Boulder", 7.5));
        assert!(find("Broadleaf Cattail", 3.5));
        assert!(find("Meadow Oak", 48.0));
        assert!(find("Oxeye Daisy", 4.5));
        // Fine slender meadow grass and sanctuaries / canopy hand-offs.
        assert_eq!(bp.grass[BiomeKind::Forest.index()].blade_width_m, 0.016);
        assert_eq!(bp.grass[BiomeKind::Grassland.index()].blade_width_m, 0.017);
        let oak = bp.species.iter().find(|s| s.name == "English Oak").unwrap();
        assert_eq!(oak.biome_affinity[BiomeKind::Forest.index()], 1.0);
        assert_eq!(oak.biome_affinity[BiomeKind::Grassland.index()], 0.0);
        assert!(oak.min_elevation >= 6.0);
        assert!(oak.max_draw_distance_m >= 850.0);
        assert_eq!(oak.scale_range, (0.65, 1.38));
        let meadow = bp.species.iter().find(|s| s.name == "Meadow Oak").unwrap();
        assert_eq!(meadow.class, FoliageClass::Tree);
        assert_eq!(meadow.biome_affinity[BiomeKind::Grassland.index()], 1.0);
        assert_eq!(meadow.min_elevation, 6.0);
        assert_eq!(meadow.max_elevation, 130.0);
        assert_eq!(meadow.scale_range, (0.85, 1.45));
        assert_eq!(meadow.max_draw_distance_m, 850.0);
        assert_eq!(meadow.impostor_start_m, Some(130.0));
        let pine = bp.species.iter().find(|s| s.name == "Scots Pine").unwrap();
        assert_eq!(pine.max_draw_distance_m, 900.0);
        let spruce = bp.species.iter().find(|s| s.name == "Blue Spruce").unwrap();
        assert_eq!(spruce.max_draw_distance_m, 900.0);
        let palm = bp.species.iter().find(|s| s.name == "Canary Island Date Palm").unwrap();
        assert_eq!(palm.max_draw_distance_m, 850.0);
        assert_eq!(palm.scale_range, (0.68, 1.35));
        // Oasis-only palm affinity.
        let palm = bp.species.iter().find(|s| s.name == "Canary Island Date Palm").unwrap();
        assert!(palm.biome_affinity[BiomeKind::Oasis.index()] > 0.0);
        assert!(palm.biome_affinity[BiomeKind::Forest.index()] == 0.0);
        // Cattail shoreline water-depth window includes shallow water and bank.
        let cattail = bp.species.iter().find(|s| s.name == "Broadleaf Cattail").unwrap();
        assert!(cattail.min_water_depth < 0.0 && cattail.max_water_depth > 0.0);
        // All species ids unique.
        let mut ids = std::collections::HashSet::new();
        for s in &bp.species {
            assert!(ids.insert(s.id), "duplicate species id {:?}", s.id);
        }
    }

    #[test]
    fn preset_asset_paths_exist_in_workspace() {
        use std::path::PathBuf;
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let bp = blueprint();
        for s in &bp.species {
            let p = root.join(&s.asset_rel_path);
            assert!(p.is_file(), "preset asset missing: {} -> {}", s.name, p.display());
        }
        // The multi-species Wave 5 exports and craggy Poly Haven boulders are all represented.
        for slug in [
            "blue-spruce",
            "western-sword-fern",
            "saguaro",
            "golden-barrel-cactus",
            "broadleaf-cattail",
            "namaqualand_boulder_05",
            "namaqualand_boulder_06",
            "european-beech",
            "paper-birch",
            "douglas-fir",
            "mossy-fallen-timber",
            "oxeye-daisy",
            "blue-agave",
        ] {
            assert!(
                bp.species.iter().any(|s| s.asset_rel_path.contains(slug)),
                "preset does not use exported species {slug}"
            );
        }
    }

    // --- Performance, cache and second world ---

    #[test]
    fn scatter_tile_dense_forest_performance() {
        let bp = blueprint();
        let coord = TileCoord::new(0, -8);
        // Warm up any lazily initialised terrain state.
        let _ = scatter(coord, &bp);
        let runs = 5usize;
        let mut best_ms = f64::INFINITY;
        let mut total_ms = 0.0f64;
        let mut last = TileFoliage { coord, instances: Vec::new() };
        for _ in 0..runs {
            let start = Instant::now();
            last = scatter(coord, &bp);
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            best_ms = best_ms.min(ms);
            total_ms += ms;
        }
        let avg_ms = total_ms / runs as f64;
        println!(
            "scatter_tile dense forest ({} instances): avg {:.3} ms, best {:.3} ms",
            last.instances.len(),
            avg_ms,
            best_ms
        );
        assert!(!last.instances.is_empty());
        if !cfg!(debug_assertions) {
            assert!(best_ms < 3.0, "scatter_tile best {best_ms:.3} ms exceeds 3 ms target");
            assert!(avg_ms < 5.0, "scatter_tile avg {avg_ms:.3} ms exceeds 5 ms test budget");
        }
    }

    #[test]
    fn foliage_cache_generates_caches_evicts_and_retains() {
        let bp = blueprint();
        let t = terrain();
        let mut cache = FoliageCache::new();
        let a = TileCoord::new(0, -8);
        let b = TileCoord::new(14, 4);
        let first = cache.get_or_generate(a, t, &bp).clone();
        assert_eq!(cache.active_tiles(), 1);
        assert_eq!(cache.total_instances(), first.instances.len());
        let second = cache.get_or_generate(a, t, &bp).clone();
        assert_eq!(first, second);
        assert_eq!(cache.active_tiles(), 1);
        let desert = cache.get_or_generate(b, t, &bp).clone();
        assert_eq!(cache.active_tiles(), 2);
        assert_eq!(cache.total_instances(), first.instances.len() + desert.instances.len());
        let evicted = cache.retain_coords(&[a]);
        assert_eq!(evicted, 1);
        assert!(cache.get(b).is_none());
        assert!(cache.get(a).is_some());
        assert!(cache.evict(a));
        assert!(!cache.evict(a));
        assert_eq!(cache.active_tiles(), 0);
        assert_eq!(cache.total_instances(), 0);
        let regenerated = cache.get_or_generate(a, t, &bp).clone();
        assert_eq!(first, regenerated, "evicting and regenerating must be identical");
        cache.clear();
        assert_eq!(cache.active_tiles(), 0);
    }

    fn custom_sphere_profile(kind: BiomeKind, base_height: f32) -> BiomeProfile {
        BiomeProfile {
            kind,
            base_height,
            massif_amp: 6.0,
            massif_scale: 90.0,
            ridge_amp: 0.0,
            ridge_scale: 60.0,
            detail_amp: 0.8,
            dune_amp: 0.0,
            snowline_y: None,
            tint: kind.tint(),
            surface: SurfaceKind::Sand,
            erosion_weight: 0.0,
        }
    }

    #[test]
    fn second_world_custom_island_blueprint_scatter_works_unchanged() {
        // A completely different world: no test-ground constants, small island of Forest in Coast ocean.
        let bp_terrain = TerrainBlueprint {
            config: TerrainConfig {
                seed: 0xC0FF_EE12,
                tile_size: 128.0,
                map_half_extent: 512.0,
                sea_level: 0.0,
                enable_erosion: false,
            },
            regions: vec![
                BiomeRegion {
                    name: "island".into(),
                    profile: custom_sphere_profile(BiomeKind::Forest, 26.0),
                    shape: RegionShape::Circle { center: [0.0, 0.0], radius: 260.0, blend: 160.0 },
                    priority: 10,
                    weight: 1.0,
                },
                BiomeRegion {
                    name: "ocean".into(),
                    profile: custom_sphere_profile(BiomeKind::Coast, -12.0),
                    shape: RegionShape::GlobalBase,
                    priority: 0,
                    weight: 1.0,
                },
            ],
            flat_pads: vec![FlatPadSpec {
                name: "helipad".into(),
                center: [150.0, -20.0],
                half_extent: [25.0, 25.0],
                blend_m: 35.0,
                height_y: 30.0,
                tint: [0.25, 0.25, 0.24],
                surface: SurfaceKind::Concrete,
            }],
            lakes: Vec::new(),
            rivers: Vec::new(),
            roads: vec![RoadSpec {
                name: "island_track".into(),
                control_points: vec![
                    [-180.0, 20.0],
                    [-80.0, 100.0],
                    [20.0, 80.0],
                    [80.0, -30.0],
                    [-20.0, -90.0],
                ],
                half_width: 3.0,
                paved: true,
                closed_loop: false,
            }],
        };
        let t = WorldTerrain::from_blueprint(bp_terrain);
        let custom_species = make_species(
            42,
            "Island Tree",
            FoliageClass::Tree,
            affinity(&[(BiomeKind::Forest.index(), 1.0)]),
            2.0,
            120.0,
            40.0,
            0.3,
            1.0,
            0.0,
            0.0,
            9.0,
        );
        let custom_grass = GrassBiomeRule {
            density: 0.7,
            min_height_m: 0.2,
            max_height_m: 0.5,
            blade_width_m: 0.03,
            base_color: [0.05, 0.12, 0.03],
            tip_color: [0.22, 0.36, 0.12],
            wind_bend: 0.4,
            max_slope_deg: 35.0,
        };
        let mut grass = [GrassBiomeRule { density: 0.0, ..custom_grass }; 8];
        grass[BiomeKind::Forest.index()] = custom_grass;
        let bp = FoliageBlueprint { seed: 77, species: vec![custom_species], grass };

        let island_tile = TileCoord::new(-1, -1);
        let tile = scatter_tile(island_tile, &t, &bp);
        println!("custom island tile has {} instances", tile.instances.len());
        assert!(!tile.instances.is_empty(), "custom island produced no foliage");
        assert_spacing_invariant(&tile, &bp);
        for inst in &tile.instances {
            let s = t.sample_biome(inst.world_pos.x, inst.world_pos.z);
            assert!(!SpeciesRule::pad_excluded(&s), "custom species spawned on helipad");
            assert!(s.road_blend <= 0.05, "custom species spawned on custom road");
        }
        // The custom helipad at (150,-20), half-extent 25 m, must contain no foliage and zero grass.
        let pad_tile = scatter_tile(TileCoord::new(1, -1), &t, &bp);
        for inst in &pad_tile.instances {
            let in_pad = (inst.world_pos.x - 150.0).abs() <= 25.0 && (inst.world_pos.z + 20.0).abs() <= 25.0;
            assert!(!in_pad, "custom species spawned on the helipad at ({}, {})", inst.world_pos.x, inst.world_pos.z);
        }
        let pad_grass = bp.sample_grass_at(&t, 150.0, -20.0);
        assert_eq!(pad_grass.density, 0.0, "grass on the custom helipad");
        // Grass sample on the island interior is valid and non-zero.
        let g = bp.sample_grass_at(&t, -30.0, -30.0);
        assert!(g.density > 0.2 && g.blade_height > 0.0 && g.height_y.is_finite());
        // Another world seed still scatters the same species rules with zero engine changes.
        let t2 = WorldTerrain::from_blueprint({
            let mut terrain_bp = TerrainBlueprint {
                config: TerrainConfig {
                    seed: 0xABCD_1234,
                    tile_size: 128.0,
                    map_half_extent: 512.0,
                    sea_level: 0.0,
                    enable_erosion: false,
                },
                regions: vec![
                    BiomeRegion {
                        name: "island".into(),
                        profile: custom_sphere_profile(BiomeKind::Forest, 26.0),
                        shape: RegionShape::Circle { center: [0.0, 0.0], radius: 260.0, blend: 160.0 },
                        priority: 10,
                        weight: 1.0,
                    },
                    BiomeRegion {
                        name: "ocean".into(),
                        profile: custom_sphere_profile(BiomeKind::Coast, -12.0),
                        shape: RegionShape::GlobalBase,
                        priority: 0,
                        weight: 1.0,
                    },
                ],
                flat_pads: Vec::new(),
                lakes: Vec::new(),
                rivers: Vec::new(),
                roads: Vec::new(),
            };
            terrain_bp.config.seed = 0xABCD_1234;
            terrain_bp
        });
        let tile2 = scatter_tile(island_tile, &t2, &bp);
        assert!(!tile2.instances.is_empty(), "second custom world produced no foliage");
    }

    #[test]
    fn multi_point_seed_search_finds_disconnected_valid_regions() {
        // Tile (0,0) covers [0,128]^2. A Forest global base is cut diagonally by a paved road
        // (half-width 3 m) from (0,128) to (128,0), so the tile centre (64,64) is on the road and
        // invalid while two large valid regions sit on either side. A single startup seed would
        // miss (or never start on) one side; the stratified multi-point seed search finds both.
        let terrain_bp = TerrainBlueprint {
            config: TerrainConfig {
                seed: 0x15_A1D5,
                tile_size: 128.0,
                map_half_extent: 256.0,
                sea_level: 0.0,
                enable_erosion: false,
            },
            regions: vec![BiomeRegion {
                name: "forest".into(),
                profile: custom_sphere_profile(BiomeKind::Forest, 12.0),
                shape: RegionShape::GlobalBase,
                priority: 0,
                weight: 1.0,
            }],
            flat_pads: Vec::new(),
            lakes: Vec::new(),
            rivers: Vec::new(),
            roads: vec![RoadSpec {
                name: "diagonal_road".into(),
                control_points: vec![[0.0, 128.0], [128.0, 0.0]],
                half_width: 3.0,
                paved: true,
                closed_loop: false,
            }],
        };
        let t = WorldTerrain::from_blueprint(terrain_bp);
        // Sanity: tile centre is on the road (discarded by road clearance).
        let centre = t.sample_biome(64.0, 64.0);
        assert!(centre.road_blend > 0.5, "tile centre should be on the road, blend {}", centre.road_blend);
        let camper = make_species(
            9,
            "Island Oak",
            FoliageClass::Tree,
            affinity(&[(BiomeKind::Forest.index(), 1.0)]),
            0.0,
            60.0,
            45.0,
            0.4,
            1.0,
            0.0,
            0.0,
            4.0,
        );
        let bp = FoliageBlueprint {
            seed: 5,
            species: vec![camper],
            grass: [GrassBiomeRule { density: 0.0, ..GrassBiomeRule::default() }; 8],
        };
        let tile = scatter_tile(TileCoord::new(0, 0), &t, &bp);
        assert_spacing_invariant(&tile, &bp);
        // Road centre line is x + z = 128; valid instances lie on both sides of the road strip.
        let side_a = tile
            .instances
            .iter()
            .filter(|i| i.world_pos.x + i.world_pos.z < 128.0 - 6.0)
            .count();
        let side_b = tile
            .instances
            .iter()
            .filter(|i| i.world_pos.x + i.world_pos.z > 128.0 + 6.0)
            .count();
        println!("multi-region seed search: side A {side_a}, side B {side_b}, total {}", tile.instances.len());
        assert!(side_a > 0, "missed valid region on side A");
        assert!(side_b > 0, "missed valid region on side B");
        for inst in &tile.instances {
            let s = t.sample_biome(inst.world_pos.x, inst.world_pos.z);
            assert!(s.road_blend <= 0.05, "instance placed on diagonal road");
        }
    }
}

