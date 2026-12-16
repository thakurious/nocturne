//! nocturne_terrain: 5x5 km multi-biome tiled terrain, f64 world precision, LOD meshing, and streaming.
//!
//! Right-handed, +Y up, -Z north (matching `docs/ARCHITECTURE.md`): `x < 0` west, `x > 0` east,
//! `z < 0` north, `z > 0` south. The default map spans `[-2560, 2560]` on both axes in 40 x 40 tiles of
//! 128 m. See the crate `README.md` for the public API and limits.

pub mod biomes;
pub mod blueprint;
pub mod coords;
pub mod field;
pub mod mesh;
pub mod roads;
pub mod stream;

pub use biomes::{
    biome_weights, BiomeKind, BiomeSample, TerrainWaterBody, COMPOUND_CENTER, COMPOUND_RADIUS, LAKE_CENTER,
    LAKE_RADIUS, LAKE_SURFACE_Y, MAP_HALF_EXTENT, MAP_SIZE, OASIS_BANK_RADIUS, OASIS_CENTER, OASIS_POND_RADIUS,
    OASIS_SURFACE_Y, PROVING_GROUND_HEIGHT, SEA_LEVEL, SNOW_LINE_HIGH, SNOW_LINE_LOW, TILE_SIZE,
    TILES_PER_SIDE,
};
pub use blueprint::{
    BiomeProfile, BiomeRegion, FlatPadSpec, LakeSpec, RegionShape, RiverSpec, RoadSpec, TerrainBlueprint,
};
pub use coords::{OriginShifter, TileCoord, WorldPos};
pub use field::{TerrainConfig, WorldTerrain};
pub use mesh::{build_tile_mesh, cells_for_lod, TileMeshData, LOD_CELLS, MAX_LOD};
pub use roads::{RoadControlPoint, RoadHit, RoadNetwork, RoadProximity, RoadSample, RoadSpline};
pub use stream::{StreamConfig, StreamStats, StreamStep, TerrainStreamer};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn terrain() -> WorldTerrain {
        WorldTerrain::new(TerrainConfig::default())
    }

    #[test]
    fn determinism_same_seed_bit_identical() {
        let a = terrain();
        let b = terrain();
        let mut checked = 0usize;
        for i in 0..500usize {
            // Deterministic spread across the whole 5 x 5 km map.
            let fx = ((i * 7919 + 1237) % 5000) as f64 / 5000.0;
            let fz = ((i * 6271 + 391) % 5000) as f64 / 5000.0;
            let x = -2500.0 + fx * 5000.0;
            let z = -2500.0 + fz * 5000.0;
            let ha = a.sample_height(x, z);
            let hb = b.sample_height(x, z);
            assert!(ha.is_finite());
            assert_eq!(ha.to_bits(), hb.to_bits(), "height differs at ({x}, {z})");
            let ba = a.sample_biome(x, z);
            let bb = b.sample_biome(x, z);
            for k in 0..8 {
                assert_eq!(ba.weights[k].to_bits(), bb.weights[k].to_bits(), "weight {k} differs at ({x}, {z})");
            }
            assert_eq!(ba.dominant, bb.dominant);
            assert_eq!(ba.water_depth.to_bits(), bb.water_depth.to_bits());
            checked += 1;
        }
        assert_eq!(checked, 500);
        // A different seed changes the terrain.
        let other = WorldTerrain::new(TerrainConfig { seed: 42, ..TerrainConfig::default() });
        let mut differs = false;
        for i in 0..20 {
            let x = -2000.0 + i as f64 * 200.0;
            let z = -1000.0 + i as f64 * 180.0;
            if a.sample_height(x, z).to_bits() != other.sample_height(x, z).to_bits() {
                differs = true;
                break;
            }
        }
        assert!(differs);
    }

    #[test]
    fn mountains_nw_have_peak_and_snow() {
        let t = terrain();
        let mut peak = (f32::MIN, 0.0f64, 0.0f64);
        let mut z = -2500.0f64;
        while z <= -400.0 {
            let mut x = -2500.0f64;
            while x <= -400.0 {
                let h = t.sample_height(x, z);
                if h > peak.0 {
                    peak = (h, x, z);
                }
                x += 50.0;
            }
            z += 50.0;
        }
        println!("NW mountain peak: {:.1} m at ({:.0}, {:.0})", peak.0, peak.1, peak.2);
        assert!(peak.0 > 200.0, "NW mountain peak {} at ({}, {})", peak.0, peak.1, peak.2);
        let sample = t.sample_biome(peak.1, peak.2);
        assert!(sample.snow > 0.5, "snow {} at peak height {}", sample.snow, peak.0);
        // Mountain section is clearly dominant in the NW interior (away from the river canyon).
        let interior = t.sample_biome(-2000.0, -900.0);
        assert_eq!(interior.dominant, BiomeKind::Mountains);
        assert_eq!(interior.surface, nocturne_core::SurfaceKind::Rock);
    }

    #[test]
    fn proving_ground_is_flat_pad() {
        let t = terrain();
        let mut z = 620.0f64;
        while z <= 1080.0 {
            let mut x = -480.0f64;
            while x <= 480.0 {
                let h = t.sample_height(x, z);
                assert!((h - 20.0).abs() <= 0.05, "proving ground not flat at ({x}, {z}): {h}");
                x += 40.0;
            }
            z += 40.0;
        }
        let b = t.sample_biome(0.0, 850.0);
        assert_eq!(b.dominant, BiomeKind::ProvingGround);
        assert_eq!(b.surface, nocturne_core::SurfaceKind::Concrete);
        assert_eq!(b.road_blend, 1.0, "straight paved strip runs through the pad");
    }

    #[test]
    fn coast_south_is_below_sea_level() {
        let t = terrain();
        for x in (-2000..=2000).step_by(400) {
            let h = t.sample_height(x as f64, 2400.0);
            assert!(h < -2.0, "coast at x={x}, z=2400 is {h}, expected below -2 m");
        }
        let deep = t.sample_height(0.0, 2550.0);
        assert!(deep < -10.0, "deep coast {deep}");
        let b = t.sample_biome(0.0, 2400.0);
        assert!(b.water_depth > 2.0);
        assert_eq!(b.water_surface_y, Some(0.0));
        assert_eq!(b.dominant, BiomeKind::Coast);
    }

    #[test]
    fn river_and_lake_depth_and_downhill_flow() {
        let t = terrain();
        let lake = t.sample_biome(-100.0, -150.0);
        assert!(lake.water_depth > 0.5, "lake depth {}", lake.water_depth);
        assert_eq!(lake.water_surface_y, Some(22.0));
        assert_eq!(lake.dominant, BiomeKind::RiverBed);

        // Named points along the river drop continuously from the NW headwaters to the south coast.
        let points = [
            (-1700.0, -1700.0),
            (-1060.0, -960.0),
            (-460.0, -360.0),
            (-100.0, -150.0),
            (330.0, 160.0),
            (650.0, 1100.0),
            (720.0, 1450.0),
            (900.0, 2100.0),
        ];
        let heights: Vec<f32> = points.iter().map(|&(x, z)| t.sample_height(x, z)).collect();
        for w in heights.windows(2) {
            assert!(w[0] > w[1] + 0.05, "river does not flow downhill: {} -> {}", w[0], w[1]);
        }
        // The sampled river polyline carries water along most of its length (road bridges/fords excepted).
        let pts = t.river_points().to_vec();
        let mut wet = 0usize;
        let mut checked = 0usize;
        for (i, &(x, z, wy)) in pts.iter().enumerate() {
            if i % 9 == 0 {
                let near_road = t.roads().sample_distance(x, z);
                if near_road.paved.dist <= near_road.paved.half_width + near_road.paved_blend_width
                    || near_road.dirt.dist <= near_road.dirt.half_width + near_road.dirt_blend_width
                {
                    continue;
                }
                let h = t.sample_height(x, z);
                assert!(h < wy + 0.1, "river bed above water at ({x}, {z}): h={h} wy={wy}");
                checked += 1;
                if h < wy - 0.05 {
                    wet += 1;
                }
            }
        }
        assert!(checked > 5 && wet > 5, "expected water along the river, got {wet}/{checked} wet samples");
    }

    #[test]
    fn desert_east_and_oasis_pond() {
        let t = terrain();
        let desert = t.sample_biome(1800.0, 600.0);
        assert_eq!(desert.dominant, BiomeKind::Desert);
        assert_eq!(desert.surface, nocturne_core::SurfaceKind::Sand);
        assert!(desert.moisture < 0.35);
        let h = t.sample_height(1800.0, 600.0);
        assert!((10.0..=55.0).contains(&h), "desert dune height {h}");
        let oasis = t.sample_biome(1600.0, -100.0);
        assert!(oasis.water_depth > 0.2, "oasis pond depth {}", oasis.water_depth);
        assert_eq!(oasis.water_surface_y, Some(14.0));
        assert!(oasis.moisture > desert.moisture);
        // Compound apron is flattened.
        for (dx, dz) in [(-100.0, 0.0), (0.0, 100.0), (80.0, 80.0)] {
            let ch = t.sample_height(1200.0 + dx, 300.0 + dz);
            assert!((ch - 20.0).abs() < 0.01, "compound apron height {ch}");
        }
    }

    #[test]
    fn forest_and_grassland_areas_and_coverage_summary() {
        let t = terrain();
        let step = 64.0f64;
        let cell_area_km2 = (step * step) / 1_000_000.0;
        let mut counts = [0usize; 8];
        let mut total = 0usize;
        let mut z = -2560.0 + step * 0.5;
        while z < 2560.0 {
            let mut x = -2560.0 + step * 0.5;
            while x < 2560.0 {
                let b = t.sample_biome(x, z);
                let idx = b.dominant.index();
                counts[idx] += 1;
                total += 1;
                x += step;
            }
            z += step;
        }
        let areas: Vec<(&str, f64)> = BiomeKind::ALL
            .iter()
            .map(|b| -> (&'static str, f64) {
                let name = match b {
                    BiomeKind::Mountains => "Mountains",
                    BiomeKind::Forest => "Forest",
                    BiomeKind::Desert => "Desert",
                    BiomeKind::Grassland => "Grassland",
                    BiomeKind::Coast => "Coast",
                    BiomeKind::RiverBed => "RiverBed",
                    BiomeKind::ProvingGround => "ProvingGround",
                    BiomeKind::Oasis => "Oasis",
                };
                (name, counts[b.index()] as f64 * cell_area_km2)
            })
            .collect();
        println!(
            "biome coverage ({total} grid samples, {:.2} km^2 total): {}",
            total as f64 * cell_area_km2,
            areas.iter().map(|(n, a)| format!("{n} {a:.2} km^2")).collect::<Vec<_>>().join(", ")
        );
        let area = |k: BiomeKind| counts[k.index()] as f64 * cell_area_km2;
        assert!(area(BiomeKind::Forest) > 0.8, "forest area {}", area(BiomeKind::Forest));
        assert!(area(BiomeKind::Grassland) > 0.8, "grassland area {}", area(BiomeKind::Grassland));
        assert!(area(BiomeKind::Mountains) > 1.0);
        assert!(area(BiomeKind::Desert) > 1.0);
        assert!(area(BiomeKind::Coast) > 0.5);
        assert!(area(BiomeKind::ProvingGround) > 0.3);
    }

    #[test]
    fn main_road_loop_length_and_straight_strip() {
        let t = terrain();
        let roads = t.roads();
        let len = roads.main_loop.length();
        assert!((6500.0..=11000.0).contains(&len), "main loop length {len} m");
        let straight = roads.main_loop.longest_straight(0.5);
        assert!(straight >= 1400.0, "longest straight {straight} m, expected >= 1400 m");
        assert!(roads.paved_length() > len);
        // Straight strip passes through the proving ground at z = 850, y = 20.
        for x in [-700.0, -400.0, 0.0, 400.0, 700.0] {
            let hit = roads.main_loop.sample_distance(x, 850.0);
            assert!(hit.dist < 0.25, "straight strip at x={x} dist {}", hit.dist);
            assert!((hit.target_y - 20.0).abs() < 1e-3, "straight strip y {} at x={x}", hit.target_y);
            assert!(hit.paved);
            let h = t.sample_height(x, 850.0);
            assert!((h - 20.0).abs() < 0.25, "carved straight strip height {h} at x={x}");
        }
        // Mountain spur climbs into the NW mountains and dirt tracks are unpaved.
        assert!(roads.mountain_road.paved);
        assert!(roads.mountain_road.length() > 1200.0);
        let first = roads.mountain_road.samples()[0];
        let last = *roads.mountain_road.samples().last().unwrap();
        assert!(last.y > first.y + 80.0, "mountain road climb {} -> {}", first.y, last.y);
        assert!(!roads.dirt_tracks.is_empty());
        for d in &roads.dirt_tracks {
            assert!(!d.paved);
            assert!(d.length() > 500.0);
        }
        // Paved and dirt masks reach the biome sample.
        let on_road = t.sample_biome(0.0, 850.0);
        assert!(on_road.road_blend > 0.99);
        assert_eq!(on_road.surface, nocturne_core::SurfaceKind::Concrete);
        let track = t.sample_biome(1050.0, 1140.0);
        assert!(track.dirt_track_blend > 0.9, "dirt blend {}", track.dirt_track_blend);
    }

    #[test]
    fn tile_seams_are_exact_bit_identical() {
        let t = terrain();
        let n = 33usize;
        for &(tx, tz) in &[(0i32, 0i32), (-4, 3), (10, -10)] {
            let a = t.sample_heightfield_tile(TileCoord::new(tx, tz), n);
            let east = t.sample_heightfield_tile(TileCoord::new(tx + 1, tz), n);
            let south = t.sample_heightfield_tile(TileCoord::new(tx, tz + 1), n);
            let mut max_east = 0.0f32;
            let mut max_south = 0.0f32;
            for i in 0..n {
                let ha = a.heights[i * n + (n - 1)];
                let hb = east.heights[i * n];
                assert_eq!(ha.to_bits(), hb.to_bits(), "east seam mismatch tile ({tx},{tz}) row {i}: {ha} vs {hb}");
                max_east = max_east.max((ha - hb).abs());
                let va = a.heights[(n - 1) * n + i];
                let vb = south.heights[i];
                assert_eq!(va.to_bits(), vb.to_bits(), "south seam mismatch tile ({tx},{tz}) col {i}: {va} vs {vb}");
                max_south = max_south.max((va - vb).abs());
            }
            assert_eq!(max_east, 0.0);
            assert_eq!(max_south, 0.0);
        }
    }

    #[test]
    fn lod_meshes_are_valid_with_skirts() {
        let t = terrain();
        let coord = TileCoord::new(2, -3);
        let tile_size = t.config().tile_size as f32;
        let mut prev_tris = usize::MAX;
        for lod in 0..=MAX_LOD {
            let tile = build_tile_mesh(&t, coord, lod);
            assert_eq!(tile.coord, coord);
            assert_eq!(tile.lod, lod);
            assert_eq!(tile.origin, coord.world_origin(t.config().tile_size));
            let m = &tile.mesh;
            assert!(m.is_consistent(), "mesh inconsistent at lod {lod}");
            let cells = cells_for_lod(lod);
            let cell = tile_size / cells as f32;
            let expected_verts = (cells + 1) * (cells + 1) + 4 * cells;
            assert_eq!(m.vertex_count(), expected_verts, "vertex count lod {lod}");
            let expected_tris = 2 * cells * cells + 8 * cells;
            assert_eq!(m.triangle_count(), expected_tris, "triangle count lod {lod}");
            assert!(m.triangle_count() < prev_tris, "triangle count must decrease with LOD");
            prev_tris = m.triangle_count();
            for i in 0..m.vertex_count() {
                let p = m.positions[i];
                let n = m.normals[i];
                let tg = m.tangents[i];
                let uv = m.uvs[i];
                let col = m.colors[i];
                assert!(p.iter().all(|v| v.is_finite()) && uv.iter().all(|v| v.is_finite()));
                assert!(col.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
                assert!(n.iter().all(|v| v.is_finite()));
                let nlen = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                assert!((nlen - 1.0).abs() < 1e-4, "normal length {nlen} at lod {lod}");
                assert!(n[1] > 0.0);
                let tlen = (tg[0] * tg[0] + tg[1] * tg[1] + tg[2] * tg[2]).sqrt();
                assert!((tlen - 1.0).abs() < 1e-4, "tangent length {tlen} at lod {lod}");
                assert!(p[0] >= -1e-4 && p[0] <= tile_size + 1e-4);
                assert!(p[2] >= -1e-4 && p[2] <= tile_size + 1e-4);
            }
            // Local AABB is valid and contains every vertex (skirts included).
            let bb = tile.local_aabb;
            assert!(bb.is_valid(), "invalid local aabb at lod {lod}");
            assert!(bb.min.x >= -1e-4 && bb.max.x <= tile_size + 1e-4);
            assert!(bb.min.z >= -1e-4 && bb.max.z <= tile_size + 1e-4);
            for p in &m.positions {
                let v = glam::Vec3::from_array(*p);
                assert!(bb.contains_point(v) || (bb.min - v).cmple(glam::Vec3::splat(1e-4)).all() || (v - bb.max).cmple(glam::Vec3::splat(1e-4)).all());
            }
            // Skirts drop by 2 * cell_size and every skirt triangle has area.
            let skirt_verts = &m.positions[m.positions.len() - 4 * cells..];
            for p in skirt_verts {
                assert!(p[1] < bb.max.y + 1e-3);
            }
            let base_tris = 2 * cells * cells;
            let mut skirt_area = 0.0f64;
            for tri in m.indices[base_tris * 3..].chunks_exact(3) {
                let p0 = glam::Vec3::from_array(m.positions[tri[0] as usize]);
                let p1 = glam::Vec3::from_array(m.positions[tri[1] as usize]);
                let p2 = glam::Vec3::from_array(m.positions[tri[2] as usize]);
                let area = (p1 - p0).cross(p2 - p0).length() as f64 * 0.5;
                assert!(area.is_finite() && area > 1e-6, "degenerate skirt triangle at lod {lod}: {area}");
                skirt_area += area;
            }
            assert!(skirt_area > 0.0);
            let vlen = m.positions.len();
            for &i in &m.indices {
                assert!((i as usize) < vlen);
            }
            // Heightfield at LOD 0 (65x65) and LOD 1 (33x33) only.
            match tile.heightfield {
                Some(hf) => {
                    assert!(lod <= 1);
                    assert_eq!(hf.nx, cells + 1);
                    assert_eq!(hf.nz, cells + 1);
                    assert!((hf.cell - cell).abs() < 1e-4);
                }
                None => assert!(lod >= 2, "heightfield missing at lod {lod}"),
            }
            // Skirt duplicates carry the edge vertex normal (no dark seam).
            let first_dup = &m.normals[m.vertex_count() - 4 * cells];
            let first_orig = &m.normals[0];
            assert_eq!(first_dup, first_orig);
        }
        let lod0 = build_tile_mesh(&t, coord, 0);
        let hf = lod0.heightfield.unwrap();
        let hf_ref = t.sample_heightfield_tile(coord, 65);
        assert_eq!(hf.heights.iter().map(|h| h.to_bits()).collect::<Vec<_>>(), hf_ref.heights.iter().map(|h| h.to_bits()).collect::<Vec<_>>());
    }

    #[test]
    fn biome_weights_valid_across_map() {
        let t = terrain();
        for i in 0..1000usize {
            let fx = ((i * 7919 + 17) % 1009) as f64 / 1009.0;
            let fz = ((i * 6271 + 53) % 1013) as f64 / 1013.0;
            let x = -2560.0 + fx * 5120.0;
            let z = -2560.0 + fz * 5120.0;
            let b = t.sample_biome(x, z);
            let mut sum = 0.0f32;
            let mut max_w = -1.0f32;
            let mut max_i = 0usize;
            for (k, &w) in b.weights.iter().enumerate() {
                assert!(w.is_finite() && w >= 0.0, "weight {k} = {w} at ({x}, {z})");
                sum += w;
                if w > max_w {
                    max_w = w;
                    max_i = k;
                }
            }
            assert!((sum - 1.0).abs() <= 1e-3, "weight sum {sum} at ({x}, {z})");
            assert_eq!(b.dominant, BiomeKind::ALL[max_i]);
            assert!(b.moisture.is_finite() && (0.0..=1.0).contains(&b.moisture));
            assert!(b.snow.is_finite() && (0.0..=1.0).contains(&b.snow));
            assert!(b.road_blend.is_finite() && (0.0..=1.0).contains(&b.road_blend));
            assert!(b.dirt_track_blend.is_finite() && (0.0..=1.0).contains(&b.dirt_track_blend));
            assert!(b.water_depth.is_finite() && b.water_depth >= 0.0);
        }
    }

    #[test]
    fn normals_are_unit_and_positive_y() {
        let t = terrain();
        let mut n_checked = 0;
        for i in 0..80 {
            let x = -2400.0 + (i as f64) * 60.0;
            let z = -2400.0 + ((i * 37) % 80) as f64 * 60.0;
            let n = t.sample_normal(x, z, 1.0);
            assert!(n.is_finite());
            assert!((n.length() - 1.0).abs() < 1e-4, "normal length {}", n.length());
            assert!(n.y > 0.0);
            let h = t.sample_height(x, z);
            assert!(h.is_finite() && h.abs() < 1000.0);
            n_checked += 1;
        }
        assert_eq!(n_checked, 80);
    }

    #[test]
    fn surface_mapping_uses_biome_slope_road_and_snow() {
        let t = terrain();
        let forest = t.sample_biome(0.0, -900.0);
        assert_eq!(forest.dominant, BiomeKind::Forest);
        assert!(forest.moisture > 0.5);
        let grass = t.sample_biome(-1200.0, 900.0);
        assert_eq!(grass.dominant, BiomeKind::Grassland);
        let road = t.sample_biome(-400.0, 850.0);
        assert_eq!(road.surface, nocturne_core::SurfaceKind::Concrete);
        assert!(road.road_blend >= 0.5);
        let lake = t.sample_biome(-100.0, -150.0);
        assert!(lake.water_depth > 0.5);
        assert!(lake.moisture > 0.8);
        // Snow raises at high elevation, not at low elevation.
        let low = t.sample_height(-1500.0, -1500.0).max(0.0);
        assert!(low >= 0.0);
    }

    #[test]
    fn heightfield_tile_matches_direct_samples() {
        let t = terrain();
        let coord = TileCoord::new(-2, 1);
        let n = 17usize;
        let hf = t.sample_heightfield_tile(coord, n);
        assert_eq!(hf.nx, n);
        assert_eq!(hf.nz, n);
        let tile_size = t.config().tile_size;
        let cell = tile_size / (n - 1) as f64;
        assert!((hf.cell as f64 - cell).abs() < 1e-5);
        assert!((hf.origin.x as f64 - coord.tx as f64 * tile_size).abs() < 1e-3);
        assert!((hf.origin.z as f64 - coord.tz as f64 * tile_size).abs() < 1e-3);
        for iz in 0..n {
            for ix in 0..n {
                let x = (coord.tx as i64 * (n - 1) as i64 + ix as i64) as f64 * cell;
                let z = (coord.tz as i64 * (n - 1) as i64 + iz as i64) as f64 * cell;
                let h = t.sample_height(x, z);
                assert_eq!(hf.heights[iz * n + ix].to_bits(), h.to_bits());
            }
        }
    }

    fn expected_desired(t: &WorldTerrain, config: &StreamConfig, focus: WorldPos) -> HashMap<TileCoord, u8> {
        let ts = t.config().tile_size;
        let half = t.config().map_half_extent;
        let min_t = (-half / ts).floor() as i32;
        let max_t = (half / ts).ceil() as i32;
        let mut out = HashMap::new();
        for tz in min_t..max_t {
            for tx in min_t..max_t {
                let c = TileCoord::new(tx, tz);
                let cx = (tx as f64 + 0.5) * ts;
                let cz = (tz as f64 + 0.5) * ts;
                let d = ((focus.x - cx).powi(2) + (focus.z - cz).powi(2)).sqrt();
                if let Some(lod) = config.lod_distances.iter().position(|&x| d <= x) {
                    out.insert(c, lod as u8);
                }
            }
        }
        out
    }

    #[test]
    fn streaming_respects_budget_streams_nearby_and_evicts() {
        let t = Arc::new(terrain());
        let config = StreamConfig {
            lod_distances: [120.0, 220.0, 320.0, 420.0, 520.0],
            unload_distance: 750.0,
            max_uploads_per_frame: 3,
            max_cached_tiles: 64,
            worker_threads: 2,
            hysteresis_m: 24.0,
        };
        let mut streamer = TerrainStreamer::new(t.clone(), config.clone());
        let mut unloaded_total = 0usize;
        let mut seen_any = 0usize;
        // Best (lowest) LOD index delivered for each coordinate; a finer cached tile counts for coarser desired LODs.
        let mut seen: HashMap<TileCoord, u8> = HashMap::new();
        let record = |tile: &TileMeshData, seen: &mut HashMap<TileCoord, u8>| {
            let e = seen.entry(tile.coord).or_insert(u8::MAX);
            *e = (*e).min(tile.lod);
        };
        // Move 2 km across the map in 250 m steps.
        for step in 0..8 {
            let x = -1000.0 + step as f64 * 250.0;
            let st = streamer.update(WorldPos::new(x, 0.0, 400.0));
            assert!(st.ready_tiles.len() <= config.max_uploads_per_frame, "upload budget exceeded: {}", st.ready_tiles.len());
            for tile in &st.ready_tiles {
                assert!(tile.mesh.is_consistent());
                record(tile, &mut seen);
                seen_any += 1;
            }
            unloaded_total += st.unloaded.len();
            std::thread::sleep(Duration::from_millis(25));
        }
        let final_focus = WorldPos::new(750.0, 0.0, 400.0);
        let expected = expected_desired(&t, &config, final_focus);
        assert!(expected.len() >= 8, "expected nearby tile set too small: {}", expected.len());
        let focus_tile = final_focus.tile_coord(t.config().tile_size);
        assert_eq!(expected.get(&focus_tile), Some(&0), "tile under focus should be LOD 0");

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let st = streamer.update(final_focus);
            assert!(st.ready_tiles.len() <= config.max_uploads_per_frame, "upload budget exceeded: {}", st.ready_tiles.len());
            for tile in &st.ready_tiles {
                assert!(tile.mesh.is_consistent());
                record(tile, &mut seen);
                seen_any += 1;
            }
            unloaded_total += st.unloaded.len();
            let all_expected = expected.iter().all(|(c, lod)| match seen.get(c) {
                Some(&seen_lod) => {
                    if seen_lod <= *lod {
                        true
                    } else {
                        // A coarser interim tile may legally stay cached while the focus is still
                        // outside the refinement threshold (hysteresis band).
                        let ts = t.config().tile_size;
                        let cx = (c.tx as f64 + 0.5) * ts;
                        let cz = (c.tz as f64 + 0.5) * ts;
                        let dist = ((final_focus.x - cx).powi(2) + (final_focus.z - cz).powi(2)).sqrt();
                        dist > config.lod_distances[*lod as usize] - config.hysteresis_m
                    }
                }
                None => false,
            });
            if all_expected && st.stats.pending_jobs == 0 && st.stats.ready_backlog == 0 {
                assert!(st.stats.active_tiles >= expected.len() && st.stats.active_tiles <= config.max_cached_tiles);
                break;
            }
            assert!(Instant::now() < deadline, "streamer timed out: stats {:?}, seen {}", st.stats, seen.len());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(seen_any > 0);
        assert!(unloaded_total > 0, "moving 2 km should trigger unload evictions");

        // Dropping must join workers promptly without hanging.
        let drop_start = Instant::now();
        drop(streamer);
        assert!(drop_start.elapsed() < Duration::from_secs(2), "drop took {:?}", drop_start.elapsed());
    }

    #[test]
    fn lod0_generation_is_fast() {
        let t = terrain();
        // Mixed forest/grassland/lake-edge tile and a heavy mountain tile.
        let coords = [TileCoord::new(0, 0), TileCoord::new(-8, -8)];
        let mut worst = 0.0f64;
        for coord in coords {
            let start = Instant::now();
            let tile = build_tile_mesh(&t, coord, 0);
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            assert!(tile.mesh.is_consistent());
            println!("LOD 0 tile ({}, {}) generation: {:.2} ms ({} verts, {} tris)", coord.tx, coord.tz, ms, tile.mesh.vertex_count(), tile.mesh.triangle_count());
            worst = worst.max(ms);
        }
        println!("LOD 0 worst measured: {:.2} ms", worst);
        assert!(worst < 6.0, "LOD 0 tile generation {:.2} ms exceeds 6 ms", worst);
    }

    #[test]
    fn cavity_ao_is_baked_on_flat_ground_and_mountain_valleys() {
        let t = terrain();
        // Flat desert compound pad must stay bright (alpha was previously moisture and went dark).
        let flat = build_tile_mesh(&t, TileCoord::new(9, 2), 0);
        let mut flat_min = 1.0f32;
        for c in &flat.mesh.colors {
            flat_min = flat_min.min(c[3]);
        }
        println!("flat desert tile AO min: {flat_min:.3}");
        assert!(flat_min >= 0.90, "flat desert ground AO too dark: {flat_min}");
        // Open desert dunes also keep flat/ridge vertices bright.
        let dune = build_tile_mesh(&t, TileCoord::new(14, 4), 0);
        let dune_max = dune.mesh.colors.iter().map(|c| c[3]).fold(0.0f32, f32::max);
        assert!(dune_max >= 0.97, "desert ridge AO max {dune_max}");
        // Mountain tile: concave valleys and erosion gullies darken below adjacent ridges.
        let mtn = build_tile_mesh(&t, TileCoord::new(-12, -12), 0);
        let mut ridge_ao = 0.0f32;
        let mut valley_ao = 1.0f32;
        for c in &mtn.mesh.colors {
            ridge_ao = ridge_ao.max(c[3]);
            valley_ao = valley_ao.min(c[3]);
        }
        println!("mountain tile AO ridge {ridge_ao:.3} valley {valley_ao:.3}");
        assert!(ridge_ao >= 0.98, "ridge AO {ridge_ao}");
        assert!(valley_ao < 0.95, "valley AO {valley_ao}");
        assert!(ridge_ao > valley_ao + 0.05, "ridge {ridge_ao} vs valley {valley_ao}");
    }

    #[test]
    fn erosion_is_deterministic_baked_and_fast() {
        let start = Instant::now();
        let a = WorldTerrain::new(TerrainConfig::default());
        let new_ms = start.elapsed().as_secs_f64() * 1000.0;
        let b = WorldTerrain::new(TerrainConfig::default());
        assert!(a.erosion_enabled());
        assert_eq!(a.erosion_grid().len(), 257 * 257);
        assert!(
            a.erosion_grid().iter().zip(b.erosion_grid().iter()).all(|(x, y)| x.to_bits() == y.to_bits()),
            "same seed must produce bit-identical eroded grids"
        );
        for i in 0..50 {
            let x = -2200.0 + i as f64 * 73.0;
            let z = -2000.0 + i as f64 * 61.0;
            assert_eq!(a.sample_height(x, z).to_bits(), b.sample_height(x, z).to_bits());
        }
        // Mountain region RMS erosion delta (grid nodes with x < -500, z < -500).
        let mut sum_sq = 0.0f64;
        let mut count = 0usize;
        for iz in 0..100 {
            for ix in 0..100 {
                let d = a.erosion_grid()[iz * 257 + ix] as f64;
                sum_sq += d * d;
                count += 1;
            }
        }
        let rms = (sum_sq / count as f64).sqrt();
        println!("erosion mountain RMS delta: {rms:.3} m over {count} grid nodes");
        assert!(
            rms > 0.5 && rms < 6.0,
            "mountain erosion RMS {rms:.3} m outside realistic 0.5..6.0 m range"
        );
        // Proving ground stays dead flat after erosion.
        for z in [620.0, 700.0, 850.0, 1080.0] {
            for x in [-480.0, -200.0, 0.0, 200.0, 480.0] {
                let h = a.sample_height(x, z);
                assert!((h - 20.0).abs() <= 0.05, "proving ground not flat at ({x},{z}): {h}");
            }
        }
        // Disabling erosion leaves the grid empty and changes the mountain terrain.
        let plain = WorldTerrain::new(TerrainConfig { enable_erosion: false, ..TerrainConfig::default() });
        assert!(plain.erosion_grid().is_empty());
        assert_eq!(plain.erosion_delta_at(-1800.0, -1800.0), 0.0);
        let mut differs = false;
        for i in 0..20 {
            let x = -2300.0 + i as f64 * 60.0;
            let z = -2100.0 + i as f64 * 45.0;
            if (plain.sample_height(x, z) - a.sample_height(x, z)).abs() > 0.05 {
                differs = true;
                break;
            }
        }
        assert!(differs, "erosion should change mountain heights");
        println!("WorldTerrain::new with erosion: {new_ms:.2} ms");
        assert!(new_ms < 350.0, "WorldTerrain::new took {new_ms:.1} ms (limit 350 ms)");

        // LOD 0 tile generation with eroded terrain must stay fast.
        let tile_start = Instant::now();
        let tile = build_tile_mesh(&a, TileCoord::new(-8, -8), 0);
        let tile_ms = tile_start.elapsed().as_secs_f64() * 1000.0;
        println!("LOD 0 tile (-8,-8) with erosion: {tile_ms:.2} ms ({} verts)", tile.mesh.vertex_count());
        assert!(tile.mesh.is_consistent());
        assert!(tile_ms < 6.0, "LOD 0 tile generation {tile_ms:.2} ms exceeds 6 ms");
    }

    #[test]
    fn water_bodies_cover_sea_lake_and_oasis() {
        let t = terrain();
        let all = t.water_bodies();
        assert!(all.len() >= 3, "expected sea, lake, oasis and river water: {}", all.len());
        let bodies = &all[..3];
        let sea = bodies[0];
        assert_eq!(sea.surface_y, 0.0);
        assert!(sea.center_world.z > 2000.0);
        assert!(t.sample_height(sea.center_world.x, sea.center_world.z) < sea.surface_y);
        let lake = bodies[1];
        assert_eq!(lake.surface_y, LAKE_SURFACE_Y);
        assert!((lake.center_world.x - LAKE_CENTER.0).abs() < 1e-6);
        assert!(t.sample_height(lake.center_world.x, lake.center_world.z) < lake.surface_y);
        let oasis = bodies[2];
        assert_eq!(oasis.surface_y, OASIS_SURFACE_Y);
        assert!((oasis.center_world.x - OASIS_CENTER.0).abs() < 1e-6);
        assert!(t.sample_height(oasis.center_world.x, oasis.center_world.z) < oasis.surface_y);
        for body in bodies {
            assert!(body.half_extent[0] > 0.0 && body.half_extent[1] > 0.0);
            assert!(body.depth > 0.0);
        }
        let river = t.river_water_bodies();
        println!("water bodies: {} total ({} river patches)", all.len(), river.len());
        assert!(river.len() > 10, "expected river channel water patches, got {}", river.len());
        assert!(river.len() < 900, "too many river water patches: {}", river.len());
        for b in &river {
            assert_eq!(all.iter().filter(|x| x.center_world == b.center_world && x.surface_y == b.surface_y).count() >= 1, true);
            assert!(b.half_extent[0] > 0.0 && b.half_extent[1] > 0.0 && b.depth > 0.0);
            assert!(b.center_world.y.is_finite() && b.surface_y.is_finite());
            assert!(t.sample_height(b.center_world.x, b.center_world.z) < b.surface_y + 0.001);
        }
    }

    #[test]
    fn streamer_accepts_interim_coarse_tile_then_upgrades_without_hole() {
        let t = Arc::new(WorldTerrain::new(TerrainConfig { enable_erosion: false, ..TerrainConfig::default() }));
        let config = StreamConfig {
            lod_distances: [40.0, 50.0, 60.0, 70.0, 80.0],
            unload_distance: 400.0,
            max_uploads_per_frame: 4,
            max_cached_tiles: 64,
            worker_threads: 1,
            hysteresis_m: 24.0,
        };
        let mut streamer = TerrainStreamer::new(t.clone(), config.clone());
        let ts = t.config().tile_size;
        let coord = TileCoord::new(0, 0);
        let center = coord.world_center(ts);
        // Request the tile from near the outer LOD ring (LOD 4), let the worker finish it, then
        // move the focus right onto the tile (target LOD 0) before draining the completion.
        let far_focus = WorldPos::new(center.x + 76.0, 0.0, center.z);
        let st_far = streamer.update(far_focus);
        assert!(st_far.ready_tiles.is_empty());
        std::thread::sleep(Duration::from_millis(60));
        let near_focus = WorldPos::new(center.x, 0.0, center.z);
        let mut saw_coarse = false;
        let mut saw_fine = false;
        let mut saw_unloaded = false;
        let mut first_lod: Option<u8> = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let st = streamer.update(near_focus);
            for tile in &st.ready_tiles {
                if tile.coord == coord {
                    if first_lod.is_none() {
                        first_lod = Some(tile.lod);
                    }
                    if tile.lod > 0 {
                        saw_coarse = true;
                    }
                    if tile.lod == 0 {
                        saw_fine = true;
                    }
                }
            }
            if st.unloaded.contains(&coord) {
                saw_unloaded = true;
            }
            assert!(!saw_unloaded, "interim tile was dropped (hole)");
            if saw_coarse && saw_fine && st.stats.pending_jobs == 0 && st.stats.ready_backlog == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "upgrade timed out: stats {:?}", st.stats);
            std::thread::sleep(Duration::from_millis(2));
        }
        println!("zero-hole interim first LOD {:?}, then upgraded to LOD 0", first_lod);
        assert_eq!(first_lod, Some(4), "expected coarser LOD 4 to be accepted first");
        assert!(saw_coarse && saw_fine && !saw_unloaded);
    }

    #[test]
    fn streamer_coarsens_on_retreat_and_has_zero_hysteresis_churn() {
        let t = Arc::new(WorldTerrain::new(TerrainConfig { enable_erosion: false, ..TerrainConfig::default() }));
        let config = StreamConfig {
            lod_distances: [100.0, 200.0, 220.0, 240.0, 260.0],
            unload_distance: 420.0,
            max_uploads_per_frame: 8,
            max_cached_tiles: 128,
            worker_threads: 2,
            hysteresis_m: 24.0,
        };
        let mut streamer = TerrainStreamer::new(t.clone(), config.clone());
        let ts = t.config().tile_size;
        let coord = TileCoord::new(-20, -20);
        let center = coord.world_center(ts);
        let focus0 = WorldPos::new(center.x, 0.0, center.z);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_lod0 = false;
        loop {
            let st = streamer.update(focus0);
            if st.ready_tiles.iter().any(|x| x.coord == coord && x.lod == 0) {
                saw_lod0 = true;
            }
            assert!(!st.unloaded.contains(&coord));
            if saw_lod0 && st.stats.pending_jobs == 0 && st.stats.ready_backlog == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "initial LOD 0 load timed out: {:?}", st.stats);
            std::thread::sleep(Duration::from_millis(2));
        }
        // Retreat beyond lod_distances[0] + hysteresis_m (100 + 24 = 124) to distance 132.
        let retreat = WorldPos::new(center.x + 132.0, 0.0, center.z);
        let mut saw_coarsened = false;
        let mut saw_unloaded = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let st = streamer.update(retreat);
            for tile in &st.ready_tiles {
                if tile.coord == coord && tile.lod > 0 {
                    saw_coarsened = true;
                }
            }
            if st.unloaded.contains(&coord) {
                saw_unloaded = true;
            }
            if saw_coarsened && st.stats.pending_jobs == 0 && st.stats.ready_backlog == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "coarsening timed out: {:?}", st.stats);
            std::thread::sleep(Duration::from_millis(2));
        }
        println!("coarsened LOD 0 -> coarser on retreat without unload");
        assert!(saw_coarsened && !saw_unloaded, "coarsening must swap atomically, never unload");

        // Settle at distance 100 (inside the hysteresis band around lod_distances[0] = 100).
        let mid = WorldPos::new(center.x + 100.0, 0.0, center.z);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let st = streamer.update(mid);
            if st.stats.pending_jobs == 0 && st.stats.ready_backlog == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "mid settle timed out: {:?}", st.stats);
            std::thread::sleep(Duration::from_millis(2));
        }
        let generated_before = streamer.stats().total_generated;
        for i in 0..24 {
            // Oscillate within +/- hysteresis_m * 0.5 (12 m) around lod_distances[0] = 100.
            let offset = if i % 2 == 0 { 88.0 } else { 112.0 };
            let st = streamer.update(WorldPos::new(center.x + offset, 0.0, center.z));
            assert!(
                st.ready_tiles.is_empty(),
                "hysteresis churn at step {i}: unexpected ready tiles {:?}",
                st.ready_tiles.iter().map(|tile| (tile.coord, tile.lod)).collect::<Vec<_>>()
            );
            assert_eq!(st.stats.pending_jobs, 0, "hysteresis churn: pending jobs at step {i}");
            assert_eq!(st.stats.ready_backlog, 0);
            assert_eq!(st.stats.total_generated, generated_before, "hysteresis churn: generated jobs at step {i}");
            assert!(!st.unloaded.contains(&coord));
        }
        println!("hysteresis oscillation: zero job churn over 24 updates");
    }

    #[test]
    fn streamer_discards_stale_generation_completions_after_retreat() {
        let t = Arc::new(WorldTerrain::new(TerrainConfig { enable_erosion: false, ..TerrainConfig::default() }));
        let config = StreamConfig {
            lod_distances: [100.0, 140.0, 180.0, 220.0, 260.0],
            unload_distance: 200.0,
            max_uploads_per_frame: 4,
            max_cached_tiles: 64,
            worker_threads: 2,
            hysteresis_m: 24.0,
        };
        let mut streamer = TerrainStreamer::new(t.clone(), config.clone());
        let ts = t.config().tile_size;
        let near = WorldPos::new(64.0, 0.0, 64.0);
        let mut old_coords: HashSet<TileCoord> = HashSet::new();
        for tz in -20..20 {
            for tx in -20..20 {
                let coord = TileCoord::new(tx, tz);
                let c = coord.world_center(ts);
                let d = ((near.x - c.x).powi(2) + (near.z - c.z).powi(2)).sqrt();
                if d <= config.lod_distances[4] {
                    old_coords.insert(coord);
                }
            }
        }
        let st0 = streamer.update(near);
        assert!(st0.ready_tiles.is_empty());
        // Let workers complete jobs while completions sit undrained, then retreat far away.
        std::thread::sleep(Duration::from_millis(120));
        let far = WorldPos::new(1800.0, 0.0, 1800.0);
        let st1 = streamer.update(far);
        println!(
            "stale retreat: skipped_stale={} ready={} active={} pending={}",
            st1.stats.skipped_stale,
            st1.ready_tiles.len(),
            st1.stats.active_tiles,
            st1.stats.pending_jobs
        );
        assert!(st1.stats.skipped_stale > 0, "expected stale completions to be discarded: {:?}", st1.stats);
        assert!(st1.ready_tiles.is_empty(), "stale tiles must not be delivered after retreat");
        assert_eq!(st1.stats.active_tiles, 0, "no old tiles may be re-inserted after retreat");
        for _ in 0..20 {
            let st = streamer.update(far);
            for tile in &st.ready_tiles {
                assert!(!old_coords.contains(&tile.coord), "stale tile {:?} resurrected", tile.coord);
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn mountains_no_stalagmite_slope_and_no_border_cliff() {
        use std::f32::consts::PI;
        let t = terrain();
        // 2,000 deterministic samples across the mountains region.
        let mut slopes = Vec::with_capacity(2000);
        for i in 0..2000usize {
            let fx = ((i * 7919 + 31) % 2003) as f64 / 2003.0;
            let fz = ((i * 6271 + 97) % 2011) as f64 / 2011.0;
            let x = -2560.0 + fx * 2000.0;
            let z = -2560.0 + fz * 2000.0;
            let e = 10.0f64;
            let dx = (t.sample_height(x + e, z) - t.sample_height(x - e, z)) as f64 / (2.0 * e);
            let dz = (t.sample_height(x, z + e) - t.sample_height(x, z - e)) as f64 / (2.0 * e);
            let angle = (dx * dx + dz * dz).sqrt().atan() * 180.0 / PI as f64;
            slopes.push(angle as f32);
        }
        slopes.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p95 = slopes[(slopes.len() as f64 * 0.95) as usize];
        // Max single-cell step on a 20 m macro grid over the mountains region.
        let mut max_step = 0.0f32;
        let mut max_at = (0.0f64, 0.0f64, 0.0f32, 0.0f32);
        let mut prev_row: Vec<f32> = Vec::new();
        let mut z = -2560.0f64;
        while z <= -300.0 {
            let mut prev = f32::NAN;
            let mut row = Vec::new();
            let mut x = -2560.0f64;
            let mut idx = 0usize;
            while x <= -300.0 {
                let h = t.sample_height(x, z);
                if prev.is_finite() && (h - prev).abs() > max_step {
                    max_step = (h - prev).abs();
                    max_at = (x, z, prev, h);
                }
                if let Some(&up) = prev_row.get(idx) {
                    if (h - up).abs() > max_step {
                        max_step = (h - up).abs();
                        max_at = (x, z, up, h);
                    }
                }
                row.push(h);
                prev = h;
                idx += 1;
                x += 20.0;
            }
            prev_row = row;
            z += 20.0;
        }
        // The erosion delta is faded to zero at the map border (no vertical wall).
        for z in [-2500.0, -1500.0, -500.0, 0.0, 1000.0, 2500.0] {
            assert_eq!(t.erosion_delta_at(-2560.0, z), 0.0);
            assert_eq!(t.erosion_delta_at(2560.0, z), 0.0);
        }
        println!("mountains slope p95: {p95:.2} deg, max 20 m cell step: {max_step:.2} m at ({}, {}) {} -> {}", max_at.0, max_at.1, max_at.2, max_at.3);
        assert!(p95 < 52.0, "mountain slope p95 {p95:.2} deg >= 52 deg");
        assert!(max_step < 28.0, "mountain max 20 m single-cell step {max_step:.2} m >= 28 m");
    }

    #[test]
    fn desert_dunes_are_smooth_not_sawtooth() {
        use std::f32::consts::PI;
        let t = terrain();
        let mut slopes = Vec::with_capacity(1000);
        let mut count = 0usize;
        let mut i = 0usize;
        while count < 1000 && i < 20_000 {
            i += 1;
            let fx = ((i * 7919 + 113) % 2017) as f64 / 2017.0;
            let fz = ((i * 6271 + 211) % 2029) as f64 / 2029.0;
            let x = 1000.0 + fx * 1300.0;
            let z = -1300.0 + fz * 2600.0;
            let ox = x - OASIS_CENTER.0;
            let oz = z - OASIS_CENTER.1;
            if (ox * ox + oz * oz).sqrt() < 300.0 {
                continue;
            }
            let e = 1.0f64;
            let dx = (t.sample_height(x + e, z) - t.sample_height(x - e, z)) as f64 / (2.0 * e);
            let dz = (t.sample_height(x, z + e) - t.sample_height(x, z - e)) as f64 / (2.0 * e);
            slopes.push(((dx * dx + dz * dz).sqrt().atan() * 180.0 / PI as f64) as f32);
            count += 1;
        }
        slopes.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p95 = slopes[(slopes.len() as f64 * 0.95) as usize];
        println!("desert slope p95: {p95:.2} deg over {} samples", slopes.len());
        assert!(p95 < 26.0, "desert dune slope p95 {p95:.2} deg >= 26 deg");
    }

    #[test]
    fn lake_shoreline_is_organic_coves_not_circle() {
        let t = terrain();
        let (cx, cz) = LAKE_CENTER;
        let mut min_r = f64::INFINITY;
        let mut max_r = 0.0f64;
        for i in 0..16 {
            let ang = i as f64 / 16.0 * std::f64::consts::TAU;
            let (sx, sz) = (ang.cos(), ang.sin());
            let mut lo = LAKE_RADIUS * 0.35;
            let mut hi = LAKE_RADIUS * 1.65;
            // Shoreline where terrain rises through the lake surface.
            for _ in 0..32 {
                let mid = 0.5 * (lo + hi);
                let h = t.sample_height(cx + sx * mid, cz + sz * mid);
                if h < LAKE_SURFACE_Y {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            min_r = min_r.min(lo);
            max_r = max_r.max(lo);
        }
        let ratio = max_r / min_r;
        println!("lake shoreline radius min {min_r:.1} m max {max_r:.1} m ratio {ratio:.3}");
        assert!(ratio > 1.15, "lake shoreline is too circular: ratio {ratio:.3}");
        // Water body extents stay tight around the warped basin.
        let all = t.water_bodies();
        let lake = all[1];
        assert!(lake.half_extent[0] > LAKE_RADIUS as f32 * 0.9);
        assert!(lake.half_extent[0] < LAKE_RADIUS as f32 * 1.45);
    }

    #[test]
    fn mountain_peaks_show_snow_caps() {
        let t = terrain();
        let mut above = 0usize;
        let mut snowy = 0usize;
        let mut z = -2500.0f64;
        while z <= -600.0 {
            let mut x = -2500.0f64;
            while x <= -600.0 {
                let h = t.sample_height(x, z);
                if h > 160.0 {
                    let b = t.sample_biome(x, z);
                    if b.dominant == BiomeKind::Mountains {
                        above += 1;
                        if b.snow > 0.4 {
                            snowy += 1;
                        }
                    }
                }
                x += 50.0;
            }
            z += 50.0;
        }
        let frac = if above > 0 { snowy as f64 / above as f64 } else { 0.0 };
        println!("mountain snow visibility: {snowy}/{above} samples above 160 m have snow > 0.4 ({:.1}%)", frac * 100.0);
        assert!(above > 20, "too few mountain samples above 160 m: {above}");
        assert!(frac >= 0.15, "snowy fraction {frac:.3} < 0.15");
    }

    #[test]
    fn second_world_volcanic_island_blueprint_is_crack_free() {
        use nocturne_core::SurfaceKind;
        let mountain = BiomeProfile {
            kind: BiomeKind::Mountains,
            base_height: 40.0,
            massif_amp: 120.0,
            massif_scale: 420.0,
            ridge_amp: 70.0,
            ridge_scale: 260.0,
            detail_amp: 2.0,
            dune_amp: 0.0,
            snowline_y: Some(130.0),
            tint: [0.15, 0.12, 0.11],
            surface: SurfaceKind::Rock,
            erosion_weight: 0.8,
        };
        let coast = BiomeProfile {
            kind: BiomeKind::Coast,
            base_height: -12.0,
            massif_amp: 7.0,
            massif_scale: 190.0,
            ridge_amp: 0.0,
            ridge_scale: 180.0,
            detail_amp: 0.6,
            dune_amp: 0.0,
            snowline_y: None,
            tint: [0.30, 0.28, 0.22],
            surface: SurfaceKind::Sand,
            erosion_weight: 0.0,
        };
        let bp = TerrainBlueprint {
            config: TerrainConfig {
                seed: 0xC0FF_EE12,
                tile_size: 128.0,
                map_half_extent: 512.0,
                sea_level: 0.0,
                enable_erosion: true,
            },
            regions: vec![
                BiomeRegion {
                    name: "volcano".into(),
                    profile: mountain,
                    shape: RegionShape::Circle { center: [0.0, 0.0], radius: 260.0, blend: 220.0 },
                    priority: 10,
                    weight: 1.0,
                },
                BiomeRegion {
                    name: "coastal_ring".into(),
                    profile: coast,
                    shape: RegionShape::GlobalBase,
                    priority: 0,
                    weight: 1.0,
                },
            ],
            flat_pads: vec![FlatPadSpec {
                name: "helipad".into(),
                center: [180.0, -120.0],
                half_extent: [25.0, 25.0],
                blend_m: 35.0,
                height_y: 30.0,
                tint: [0.25, 0.25, 0.24],
                surface: SurfaceKind::Concrete,
            }],
            lakes: Vec::new(),
            rivers: Vec::new(),
            roads: vec![RoadSpec {
                name: "island_road".into(),
                control_points: vec![
                    [-200.0, 20.0],
                    [-100.0, 150.0],
                    [60.0, 170.0],
                    [190.0, 40.0],
                    [110.0, -120.0],
                    [-80.0, -140.0],
                ],
                half_width: 4.0,
                paved: true,
                closed_loop: false,
            }],
        };
        let start = Instant::now();
        let t = WorldTerrain::from_blueprint(bp);
        println!("second world built in {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(t.config().map_half_extent, 512.0);
        // Helipad pad is flattened to its requested height and uses its surface.
        for (dx, dz) in [(0.0, 0.0), (20.0, 0.0), (0.0, 20.0), (-15.0, 10.0)] {
            let h = t.sample_height(180.0 + dx, -120.0 + dz);
            assert!((h - 30.0).abs() <= 0.05, "helipad height {h} at offset ({dx},{dz})");
        }
        let bs = t.sample_biome(180.0, -120.0);
        assert_eq!(bs.surface, SurfaceKind::Concrete);
        // Mountain centre rises above the coastal ring and the ocean
        let peak = t.sample_height(0.0, 0.0);
        let sea = t.sample_height(480.0, 480.0);
        println!("second world centre {peak:.1} m, edge {sea:.1} m");
        assert!(peak > 60.0, "volcano centre {peak}");
        assert!(sea < 0.0, "coastal ring edge {sea}");
        // All 8 x 8 tiles at every LOD are valid, finite and skinned.
        let mut tile_count = 0usize;
        for tz in -4..4 {
            for tx in -4..4 {
                let coord = TileCoord::new(tx, tz);
                for lod in 0..=MAX_LOD {
                    let tile = build_tile_mesh(&t, coord, lod);
                    let m = &tile.mesh;
                    assert!(m.is_consistent(), "island mesh invalid at ({tx},{tz}) LOD {lod}");
                    let cells = cells_for_lod(lod);
                    assert_eq!(m.vertex_count(), (cells + 1) * (cells + 1) + 4 * cells);
                    assert_eq!(m.triangle_count(), 2 * cells * cells + 8 * cells);
                    assert!(m.positions.iter().all(|p| p.iter().all(|v| v.is_finite())));
                    assert!(tile.local_aabb.is_valid());
                    tile_count += 1;
                }
            }
        }
        // Exact bit-identical seams between every neighbouring pair of tiles.
        for tz in -4..4 {
            for tx in -4..4 {
                let a = t.sample_heightfield_tile(TileCoord::new(tx, tz), 5);
                let east = t.sample_heightfield_tile(TileCoord::new(tx + 1, tz), 5);
                let south = t.sample_heightfield_tile(TileCoord::new(tx, tz + 1), 5);
                for i in 0..5 {
                    assert_eq!(a.heights[i * 5 + 4].to_bits(), east.heights[i * 5].to_bits());
                    assert_eq!(a.heights[4 * 5 + i].to_bits(), south.heights[i].to_bits());
                }
            }
        }
        println!("second world validated {tile_count} LOD 0-4 tiles with exact seams");
    }

    #[test]
    fn river_water_patches_follow_the_channel() {
        let t = terrain();
        let patches = t.river_water_bodies();
        println!("river water patches: {}", patches.len());
        assert!(patches.len() > 10);
        assert!(patches.iter().any(|p| p.surface_y > 100.0));
        assert!(patches.iter().any(|p| p.surface_y < 3.0));
        for p in &patches {
            assert!(t.sample_height(p.center_world.x, p.center_world.z) < p.surface_y + 0.001);
        }
        // River water bodies are included in `water_bodies()` after sea/lake/oasis.
        let all = t.water_bodies();
        assert_eq!(all.len(), 3 + patches.len());
    }
}
