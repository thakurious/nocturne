//! foliage_world: a small end-to-end example of the wave 5 foliage stack.
//!
//! It builds a tiny custom terrain island, scatters a data-driven foliage blueprint into a tile cache, fills a
//! camera-centered grass data map for the GPU toroidal grass pass, bakes a synthetic tree into a hemisphere
//! octahedral impostor atlas, and renders one frame with 3D foliage, impostor instances and grass.
//! Run it through the module's unit test or call [`run`] from your own program.

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{SurfaceKind, TextureData, TextureKind};
use nocturne_foliage::{
    FoliageBlueprint, FoliageCache, FoliageClass, GrassBiomeRule, SpeciesId, SpeciesRule,
};
use nocturne_procgen::meshkit::{cylinder, uv_sphere};
use nocturne_render::{
    create_device, Camera, Environment, FrameStats, GrassField, GrassPatchData, ImpostorBakePart, ImpostorDesc,
    ImpostorInstance, MaterialDesc, MeshInstance, QualityPreset, RenderFrame, RenderSettings, Renderer, UiDrawList,
    wgpu,
};
use nocturne_terrain::blueprint::{BiomeProfile, BiomeRegion, RegionShape, TerrainBlueprint};
use nocturne_terrain::{BiomeKind, TerrainConfig, TileCoord, WorldTerrain};
use std::sync::Arc;

pub struct FoliageWorldResult {
    pub cached_tiles: usize,
    pub tile_instances: usize,
    pub grass_blades: u32,
    pub grass_max_density: f32,
    pub impostor_id: u32,
    pub impostor_vram_bytes: u64,
    pub mesh_instances: usize,
    pub impostor_instances: usize,
    pub draw_calls: u32,
    pub mean_luma: f32,
    pub gpu_errors: u32,
    pub adapter: String,
}

fn sample_terrain() -> WorldTerrain {
    let forest = BiomeProfile {
        kind: BiomeKind::Forest,
        base_height: 26.0,
        massif_amp: 6.0,
        massif_scale: 90.0,
        ridge_amp: 0.0,
        ridge_scale: 60.0,
        detail_amp: 0.8,
        dune_amp: 0.0,
        snowline_y: None,
        tint: BiomeKind::Forest.tint(),
        surface: SurfaceKind::Sand,
        erosion_weight: 0.0,
    };
    let coast = BiomeProfile {
        kind: BiomeKind::Coast,
        base_height: -12.0,
        ..forest.clone()
    };
    let blueprint = TerrainBlueprint {
        config: TerrainConfig {
            seed: 0x0F01_1A6E,
            tile_size: 128.0,
            map_half_extent: 512.0,
            sea_level: 0.0,
            enable_erosion: false,
        },
        regions: vec![
            BiomeRegion {
                name: "sample_forest".into(),
                profile: forest,
                shape: RegionShape::Circle { center: [0.0, 0.0], radius: 320.0, blend: 140.0 },
                priority: 10,
                weight: 1.0,
            },
            BiomeRegion {
                name: "sample_coast".into(),
                profile: coast,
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
    WorldTerrain::from_blueprint(blueprint)
}

fn sample_blueprint() -> FoliageBlueprint {
    let meadow_grass = GrassBiomeRule {
        density: 0.85,
        min_height_m: 0.25,
        max_height_m: 0.6,
        blade_width_m: 0.04,
        base_color: [0.055, 0.13, 0.035],
        tip_color: [0.26, 0.39, 0.13],
        wind_bend: 0.5,
        max_slope_deg: 35.0,
    };
    let mut grass = [GrassBiomeRule { density: 0.0, ..meadow_grass }; 8];
    grass[BiomeKind::Forest.index()] = meadow_grass;
    let mut affinity = [0.0f32; 8];
    affinity[BiomeKind::Forest.index()] = 1.0;
    let oak = SpeciesRule {
        id: SpeciesId(1),
        name: "Sample Oak".into(),
        asset_rel_path: "assets/plants/sample-oak/sample-oak.glb".into(),
        class: FoliageClass::Tree,
        biome_affinity: affinity,
        min_elevation: -10.0,
        max_elevation: 100.0,
        max_slope_deg: 35.0,
        min_moisture: 0.0,
        max_moisture: 1.0,
        min_water_depth: 0.0,
        max_water_depth: 0.0,
        road_clearance_blend: 0.05,
        spacing_m: 8.0,
        scale_range: (0.8, 1.2),
        sink_m: 0.1,
        align_to_normal: 0.05,
        wind_scale: 1.0,
        casts_shadow: true,
        max_draw_distance_m: 180.0,
        impostor_start_m: Some(80.0),
    };
    FoliageBlueprint { seed: 7, species: vec![oak], grass }
}

fn fill_grass_patch(terrain: &WorldTerrain, blueprint: &FoliageBlueprint, center_x: f64, center_z: f64) -> GrassPatchData {
    let size = 128u32;
    let span = 160.0f32;
    let half = 0.5 * span as f64;
    let origin = [(center_x - half) as f32, (center_z - half) as f32];
    let texel_m = span as f64 / size as f64;
    let mut patch = GrassPatchData::new(size, origin, span);
    let enc = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for iz in 0..size {
        for ix in 0..size {
            let wx = origin[0] as f64 + (ix as f64 + 0.5) * texel_m;
            let wz = origin[1] as f64 + (iz as f64 + 0.5) * texel_m;
            let g = blueprint.sample_grass_at(terrain, wx, wz);
            let i = (iz * size + ix) as usize;
            patch.height_density[i] = [g.height_y, g.density, g.blade_height, g.blade_width];
            patch.color_wind[i] = [enc(g.base_rgb[0]), enc(g.base_rgb[1]), enc(g.base_rgb[2]), enc(g.wind_bend)];
            patch.tip_color[i] = [enc(g.tip_rgb[0]), enc(g.tip_rgb[1]), enc(g.tip_rgb[2]), 255];
        }
    }
    patch.revision = 1;
    patch
}

/// Build the sample world, bake the synthetic tree impostor, render one frame and return its measured summary.
pub fn run() -> Result<FoliageWorldResult, String> {
    let terrain = sample_terrain();
    let blueprint = sample_blueprint();

    // Deterministic per-tile scatter cached by coordinate.
    let mut cache = FoliageCache::new();
    let coord = TileCoord::new(0, 0);
    let tile = cache.get_or_generate(coord, &terrain, &blueprint).clone();
    let tile_instances = tile.instances.len();
    if tile_instances == 0 {
        return Err(format!("sample tile {coord:?} produced no foliage instances"));
    }

    let center = tile.coord.world_center(128.0);
    let ground_y = terrain.sample_height(center.x, center.z);
    let camera_pos = Vec3::new(center.x as f32 + 22.0, ground_y + 2.6, center.z as f32 + 26.0);
    let camera = Camera::look_at(camera_pos, Vec3::new(center.x as f32, ground_y + 1.8, center.z as f32), 62f32.to_radians());

    // Camera-centered grass data map + GPU toroidal field.
    let mut patch = fill_grass_patch(&terrain, &blueprint, camera_pos.x as f64, camera_pos.z as f64);
    let grass_max_density = patch.height_density.iter().map(|t| t[1]).fold(0.0f32, f32::max);
    patch.revision = 1;
    let grass = GrassField {
        radius_m: 45.0,
        grid_n: 96,
        center_xz: [camera_pos.x, camera_pos.z],
        patch: Some(Arc::new(patch)),
    };

    let gpu = create_device(None).map_err(|e| format!("GPU device: {e}"))?;
    let (width, height) = (640u32, 400u32);
    let mut settings = RenderSettings::preset(QualityPreset::High);
    settings.material.dust = 0.0;
    settings.material.skirt = 0.0;
    settings.auto_exposure = false;
    settings.dynamic_resolution = false;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, width, height, settings);

    // Ground plane and synthetic two-part tree (trunk + canopy).
    let ground_mesh = renderer.upload_mesh(&nocturne_procgen::meshkit::bevel_box(Vec3::new(160.0, 0.5, 160.0), 0.02, 1));
    let ground_albedo = TextureData::solid(16, 16, TextureKind::Srgb, [92, 118, 58, 255]);
    let ground_normal = TextureData::solid(16, 16, TextureKind::Linear, [128, 128, 255, 255]);
    let ground_orm = TextureData::solid(16, 16, TextureKind::Linear, [255, 220, 0, 128]);
    let ground_mat = renderer.create_material(&MaterialDesc::standard(&ground_albedo, &ground_normal, &ground_orm));

    let trunk_mesh = renderer.upload_mesh(&cylinder(0.22, 1.6, 12, 0.02));
    let canopy_mesh = renderer.upload_mesh(&uv_sphere(1.0, 16, 10));
    let bark_albedo = TextureData::solid(16, 16, TextureKind::Srgb, [104, 70, 38, 255]);
    let leaf_albedo = TextureData::solid(16, 16, TextureKind::Srgb, [52, 142, 54, 255]);
    let normal = TextureData::solid(16, 16, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(16, 16, TextureKind::Linear, [255, 230, 0, 128]);
    let mut bark_desc = MaterialDesc::standard(&bark_albedo, &normal, &orm);
    bark_desc.alpha_cutoff = Some(0.45);
    let mut leaf_desc = MaterialDesc::standard(&leaf_albedo, &normal, &orm);
    leaf_desc.alpha_cutoff = Some(0.45);
    let bark_mat = renderer.create_material(&bark_desc);
    let leaf_mat = renderer.create_material(&leaf_desc);
    let trunk_local = Mat4::from_translation(Vec3::new(0.0, 0.8, 0.0));
    let canopy_local = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 1.15, 1.0), Quat::IDENTITY, Vec3::new(0.0, 2.3, 0.0));

    // Bake the synthetic tree into a hemisphere octahedral impostor atlas.
    let bake_parts = [
        ImpostorBakePart { mesh: trunk_mesh, material: bark_mat, local: trunk_local },
        ImpostorBakePart { mesh: canopy_mesh, material: leaf_mat, local: canopy_local },
    ];
    let desc = ImpostorDesc { grid: 5, tile_size: 128, yaw_rad: 0.0, alpha_cutoff: 0.45 };
    let impostor_id = renderer.bake_impostor(&bake_parts, &desc)?;
    let meta = renderer.impostor_meta(impostor_id).ok_or("baked impostor has no metadata")?;

    let mut instances = vec![MeshInstance::new(
        ground_mesh,
        ground_mat,
        Mat4::from_translation(Vec3::new(center.x as f32, ground_y - 0.5, center.z as f32)),
    )];
    let mut impostors = Vec::new();
    let mut placed = tile.instances.clone();
    placed.sort_by(|a, b| {
        let da = (a.world_pos.x - center.x).powi(2) + (a.world_pos.z - center.z).powi(2);
        let db = (b.world_pos.x - center.x).powi(2) + (b.world_pos.z - center.z).powi(2);
        da.total_cmp(&db)
    });
    for (i, inst) in placed.iter().enumerate() {
        let pos = Vec3::new(inst.world_pos.x as f32, inst.world_pos.y as f32, inst.world_pos.z as f32);
        if i < 3 {
            let tree = Mat4::from_translation(pos)
                * Mat4::from_rotation_y(inst.yaw)
                * Mat4::from_scale(Vec3::splat(inst.scale));
            instances.push(MeshInstance::new(trunk_mesh, bark_mat, tree * trunk_local));
            instances.push(MeshInstance::new(canopy_mesh, leaf_mat, tree * canopy_local));
        } else if i < 18 {
            impostors.push(ImpostorInstance::new(impostor_id, pos, inst.scale, inst.yaw));
        }
    }

    let env = Environment::at_time(12.5);
    let ui = UiDrawList::default();
    let mut stats = FrameStats::default();
    let mut pixels = Vec::new();
    for frame_i in 0..2 {
        let frame = RenderFrame {
            camera,
            time: frame_i as f32 / 60.0,
            dt: 1.0 / 60.0,
            env,
            instances: &instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: Some(&grass),
            impostors: &impostors,
        };
        let (px, st) = renderer.render_to_rgba8_with_stats(&frame);
        pixels = px;
        stats = st;
    }
    let mean_luma = crate::mean_luma(&pixels);
    let gpu_errors = gpu.errors();
    if gpu_errors > 0 {
        return Err(format!("{gpu_errors} wgpu validation error(s) during foliage_world render"));
    }
    if mean_luma < 1.0 {
        return Err(format!("foliage_world render is black (mean luminance {mean_luma:.3})"));
    }

    Ok(FoliageWorldResult {
        cached_tiles: cache.active_tiles(),
        tile_instances,
        grass_blades: grass.grid_n * grass.grid_n,
        grass_max_density,
        impostor_id: impostor_id.0,
        impostor_vram_bytes: meta.vram_bytes,
        mesh_instances: instances.len(),
        impostor_instances: impostors.len(),
        draw_calls: stats.draw_calls,
        mean_luma,
        gpu_errors,
        adapter: gpu.info.name.clone(),
    })
}

impl FoliageWorldResult {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"sample\":\"foliage_world\",\"cached_tiles\":{},\"tile_instances\":{},\"grass_blades\":{},\"grass_max_density\":{:.3},\"impostor_id\":{},\"impostor_vram_bytes\":{},\"mesh_instances\":{},\"impostor_instances\":{},\"draw_calls\":{},\"mean_luma\":{:.2},\"gpu_errors\":{},\"adapter\":\"{}\"}}",
            self.cached_tiles,
            self.tile_instances,
            self.grass_blades,
            self.grass_max_density,
            self.impostor_id,
            self.impostor_vram_bytes,
            self.mesh_instances,
            self.impostor_instances,
            self.draw_calls,
            self.mean_luma,
            self.gpu_errors,
            crate::json_escape(&self.adapter)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foliage_world_builds_scatter_grass_bakes_impostor_and_renders() {
        let result = match run() {
            Ok(r) => r,
            Err(e) if e.contains("GPU device") || e.contains("no GPU") => {
                eprintln!("SKIP foliage_world GPU render: {e}");
                return;
            }
            Err(e) => panic!("foliage_world run failed: {e}"),
        };
        assert_eq!(result.cached_tiles, 1);
        assert!(result.tile_instances > 0, "sample tile is empty");
        assert_eq!(result.grass_blades, 96 * 96);
        assert!(result.grass_max_density > 0.2, "grass density {}", result.grass_max_density);
        assert_eq!(result.impostor_vram_bytes, 2 * (5 * 128u64).pow(2) * 4);
        assert!(result.mesh_instances >= 2, "expected ground + 3D tree instances");
        assert!(result.impostor_instances > 0, "expected impostor instances");
        assert!(result.draw_calls > 0, "render recorded no draw calls");
        assert!(result.mean_luma > 1.0, "render too black: {}", result.mean_luma);
        assert_eq!(result.gpu_errors, 0);
        let json = result.to_json();
        assert!(json.starts_with('{') && json.ends_with('}'));
        assert!(json.contains("\"sample\":\"foliage_world\""));
    }
}
