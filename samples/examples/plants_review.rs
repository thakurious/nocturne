//! plants_review (GPU): headless review renders of the TreeGen plant exports in `assets/plants` plus the
//! scanned wild rooibos bush. Two 1600x1000 views per plant beside a 1.8 m tall, 0.5 m wide scale box,
//! the line-up at 13:00 / 17:30 / 23:00, the oak crown seen from underneath towards the sun, and the pine
//! with 8 m/s wind 0.5 s apart.
//!   flock R/target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example plants_review

use glam::{Mat4, Vec2, Vec3};
use nocturne_asset::{load_glb_file, model_bounds, triangle_count, ImportedModel};
use nocturne_core::{TextureData, TextureKind};
use nocturne_render::{
    create_device, Camera, Environment, ImportedMaterialDesc, InstanceFlags, MaterialDesc, MaterialId, MeshId,
    MeshInstance, QualityPreset, RenderFrame, RenderSettings, Renderer, UiDrawList, wgpu,
};
use std::path::{Path, PathBuf};

const WIDTH: u32 = 1600;
const HEIGHT: u32 = 1000;
const FOV_Y_DEG: f32 = 55.0;
const FRAMES: u32 = 3;
const SCALE_BOX_HEIGHT: f32 = 1.8;
const SCALE_BOX_WIDTH: f32 = 0.5;
const PLANT_GAP: f32 = 1.5;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn plant_files() -> Vec<(String, PathBuf)> {
    let dir = workspace_root().join("assets/plants");
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let slug = entry.file_name().to_string_lossy().to_string();
            if let Ok(files) = std::fs::read_dir(&path) {
                for file in files.flatten() {
                    let p = file.path();
                    if p.extension().and_then(|e| e.to_str()) == Some("glb") {
                        out.push((slug.clone(), p));
                    }
                }
            }
        }
    }
    let bush = workspace_root().join("assets/props/wild_rooibos_bush/wild_rooibos_bush.glb");
    if bush.is_file() {
        out.push(("wild_rooibos_bush".to_string(), bush));
    }
    out.sort();
    out
}

struct Loaded {
    slug: String,
    model: ImportedModel,
    size: Vec3,
    floor: f32,
    triangles: usize,
    material_count: usize,
}

struct DrawnPart {
    mesh: MeshId,
    material: MaterialId,
    local: Mat4,
    wind: bool,
}

struct Plant {
    slug: String,
    parts: Vec<DrawnPart>,
    size: Vec3,
    placement: Mat4,
    triangles: usize,
    material_count: usize,
}

fn flat_normal() -> TextureData {
    TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255])
}

struct Scene {
    renderer: Renderer,
    ground_mesh: MeshId,
    ground_material: MaterialId,
    box_mesh: MeshId,
    box_material: MaterialId,
}

impl Scene {
    fn new(gpu: &nocturne_render::Gpu, hero_materials: u32) -> Self {
        let mut settings = RenderSettings::preset(QualityPreset::High);
        settings.auto_exposure = false;
        settings.post.grain = 0.0;
        let mut renderer = Renderer::new(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, WIDTH, HEIGHT, settings);
        renderer.reserve_materials(2);
        renderer.reserve_hero_materials(hero_materials);
        renderer.set_ground_level(0.0, 80.0);

        let ground_mesh = renderer.upload_mesh(&nocturne_procgen::meshkit::bevel_box(Vec3::new(60.0, 0.05, 60.0), 0.02, 2));
        let ga = TextureData::solid(8, 8, TextureKind::Srgb, [198, 180, 150, 255]);
        let gn = flat_normal();
        let go = TextureData::solid(8, 8, TextureKind::Linear, [255, 210, 0, 128]);
        let mut ground = MaterialDesc::standard(&ga, &gn, &go);
        ground.uv_scale = 16.0;
        let ground_material = renderer.create_material(&ground);

        let box_mesh = renderer.upload_mesh(&nocturne_procgen::meshkit::bevel_box(
            Vec3::new(SCALE_BOX_WIDTH * 0.5, SCALE_BOX_HEIGHT * 0.5, SCALE_BOX_WIDTH * 0.5),
            0.012,
            2,
        ));
        let ba = TextureData::solid(8, 8, TextureKind::Srgb, [205, 205, 200, 255]);
        let bn = flat_normal();
        let bo = TextureData::solid(8, 8, TextureKind::Linear, [255, 150, 0, 128]);
        let box_material = renderer.create_material(&MaterialDesc::standard(&ba, &bn, &bo));

        Self { renderer, ground_mesh, ground_material, box_mesh, box_material }
    }

    fn ground_instances(&self) -> Vec<MeshInstance> {
        vec![MeshInstance::new(
            self.ground_mesh,
            self.ground_material,
            Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)),
        )]
    }

    fn scale_box_at(&self, at: Vec3) -> MeshInstance {
        MeshInstance::new(
            self.box_mesh,
            self.box_material,
            Mat4::from_translation(Vec3::new(at.x, SCALE_BOX_HEIGHT * 0.5, at.z)),
        )
    }

    fn part_instance(&self, part: &DrawnPart, transform: Mat4) -> MeshInstance {
        let mut inst = MeshInstance::new(part.mesh, part.material, transform);
        if part.wind {
            inst.flags = InstanceFlags::CAST_SHADOW | InstanceFlags::WIND;
        }
        inst
    }

    fn plant_instances(&self, plant: &Plant, offset: Mat4) -> Vec<MeshInstance> {
        let mut out = self.ground_instances();
        for part in &plant.parts {
            out.push(self.part_instance(part, offset * plant.placement * part.local));
        }
        out
    }

    fn picture(&mut self, camera: Camera, env: Environment, start_time: f32, instances: &[MeshInstance]) -> (Vec<u8>, u32) {
        self.renderer.reset_history();
        let ui = UiDrawList::default();
        let mut pixels = Vec::new();
        let mut draws = 0u32;
        for i in 0..FRAMES {
            let frame = RenderFrame {
                camera,
                time: start_time + i as f32 / 60.0,
                dt: 1.0 / 60.0,
                env,
                instances,
                lights: &[],
                particles: &[],
                decals: &[],
                lines: &[],
                ui: &ui,
                water: &[],
                grass: None,
                impostors: &[],
            };
            let (px, stats) = self.renderer.render_to_rgba8_with_stats(&frame);
            pixels = px;
            draws = stats.draw_calls;
        }
        (pixels, draws)
    }
}

fn fit_camera(target: Vec3, azimuth: f32, elevation: f32, half_width: f32, half_height: f32) -> Camera {
    let vfov = FOV_Y_DEG.to_radians();
    let tan_v = (vfov * 0.5).tan();
    let tan_h = tan_v * WIDTH as f32 / HEIGHT as f32;
    let distance = (half_height / tan_v).max(half_width / tan_h) * 1.18;
    let dir = Vec3::new(
        azimuth.sin() * elevation.cos(),
        elevation.sin(),
        azimuth.cos() * elevation.cos(),
    );
    Camera::look_at(target + dir * distance, target, vfov)
}

fn load_plants() -> Result<(Vec<Loaded>, u32), String> {
    let files = plant_files();
    if files.is_empty() {
        return Err(format!("no plant .glb files under {}", workspace_root().join("assets/plants").display()));
    }
    let mut loaded = Vec::new();
    let mut materials = 0u32;
    for (slug, path) in files {
        let model = load_glb_file(&path).map_err(|e| format!("load {}: {e}", path.display()))?;
        if model.parts.is_empty() {
            return Err(format!("{slug}: no parts"));
        }
        let bounds = model_bounds(&model);
        let size = bounds.max - bounds.min;
        if !(size.is_finite() && size.y > 1e-4) {
            return Err(format!("{slug}: implausible bounds {bounds:?}"));
        }
        let triangles = triangle_count(&model);
        if triangles == 0 {
            return Err(format!("{slug}: no triangles"));
        }
        materials += model.materials.len().max(1) as u32;
        loaded.push(Loaded {
            slug,
            material_count: model.materials.len().max(1),
            model,
            size,
            floor: bounds.min.y,
            triangles,
        });
    }
    Ok((loaded, materials))
}

struct Prepared {
    scene: Scene,
    plants: Vec<Plant>,
}

fn prepare(gpu: &nocturne_render::Gpu) -> Result<Prepared, String> {
    let (loaded, total_materials) = load_plants()?;
    let mut scene = Scene::new(gpu, total_materials);
    let mut plants = Vec::new();
    for item in loaded {
        let mut mats = Vec::new();
        for mat in &item.model.materials {
            let desc = ImportedMaterialDesc {
                albedo: mat.albedo.as_ref(),
                normal: mat.normal.as_ref(),
                orm: mat.orm.as_ref(),
                base_color: mat.base_color,
                roughness: mat.roughness,
                metallic: mat.metallic,
                emissive: mat.emissive,
                alpha_cutoff: mat.alpha_cutoff,
                double_sided: mat.double_sided,
                clearcoat: 0.0,
                clearcoat_roughness: 0.08,
            };
            mats.push(scene.renderer.create_imported_material(&desc));
        }
        let mut parts = Vec::new();
        for part in &item.model.parts {
            let mesh = scene.renderer.upload_mesh(&part.mesh);
            let material = mats.get(part.material).copied().or_else(|| mats.first().copied());
            let Some(material) = material else {
                return Err(format!("{}: part {} has no material", item.slug, part.name));
            };
            parts.push(DrawnPart { mesh, material, local: part.local.matrix(), wind: part.has_wind });
        }
        // Centre the plant on the origin in x/z and rest its lowest vertex on the ground.
        let bounds = model_bounds(&item.model);
        let cx = (bounds.min.x + bounds.max.x) * 0.5;
        let cz = (bounds.min.z + bounds.max.z) * 0.5;
        let placement = Mat4::from_translation(Vec3::new(-cx, -item.floor, -cz));
        plants.push(Plant {
            slug: item.slug,
            parts,
            size: item.size,
            placement,
            triangles: item.triangles,
            material_count: item.material_count,
        });
    }
    Ok(Prepared { scene, plants })
}

fn write_picture(path: &Path, pixels: &[u8]) -> Result<(usize, f32), String> {
    let luma = nocturne_samples::mean_luma(pixels);
    if luma < 1.0 {
        return Err(format!("{} is black (mean luminance {luma:.3})", path.display()));
    }
    let bytes = nocturne_samples::write_png(&path.display().to_string(), WIDTH, HEIGHT, pixels)?;
    Ok((bytes, luma))
}

fn main() {
    if let Err(e) = run() {
        eprintln!("plants_review failed: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let out_dir = workspace_root().join("captures/w4-W8");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("create {}: {e}", out_dir.display()))?;
    let gpu = create_device(None).map_err(|e| format!("GPU device: {e}"))?;
    let Prepared { mut scene, plants } = prepare(&gpu)?;
    let midday = Environment::at_time(12.0);

    let mut png_bytes_total = 0usize;
    let mut renders = 0u32;

    // Each plant from two directions at midday, beside the scale box.
    for plant in &plants {
        let radius = 0.5 * plant.size.x.max(plant.size.z);
        let height = plant.size.y.max(SCALE_BOX_HEIGHT);
        let target_y = height * 0.5;
        let half_h = height * 0.5;
        for (shot, azimuth) in [(0usize, 0.0f32), (1, std::f32::consts::FRAC_PI_2)] {
            let right = Vec3::new(azimuth.cos(), 0.0, -azimuth.sin());
            let box_offset = radius + 0.45 + SCALE_BOX_WIDTH * 0.5;
            let box_at = right * box_offset;
            let max_x = box_offset + SCALE_BOX_WIDTH * 0.5;
            let centre_x = (max_x - radius) * 0.5;
            let centre = right * centre_x;
            let half_w = radius + centre_x;
            let target = Vec3::new(centre.x, target_y, centre.z);
            let camera = fit_camera(target, azimuth, 0.14, half_w, half_h);
            let mut instances = scene.plant_instances(plant, Mat4::IDENTITY);
            instances.push(scene.scale_box_at(box_at));
            let (px, draws) = scene.picture(camera, midday, 0.0, &instances);
            let path = out_dir.join(format!("{}_{shot}.png", plant.slug));
            let (bytes, l) = write_picture(&path, &px)?;
            png_bytes_total += bytes;
            renders += 1;
            println!(
                "{{\"kind\":\"plant\",\"name\":\"{}\",\"shot\":{shot},\"path\":\"{}\",\"bytes\":{bytes},\"mean_luma\":{l:.2},\"triangles\":{},\"parts\":{},\"materials\":{},\"size_m\":[{:.2},{:.2},{:.2}],\"draw_calls\":{draws}}}",
                nocturne_samples::json_escape(&plant.slug),
                nocturne_samples::json_escape(&path.display().to_string()),
                plant.triangles,
                plant.parts.len(),
                plant.material_count,
                plant.size.x,
                plant.size.y,
                plant.size.z,
            );
        }
    }

    // All plants (and the scanned bush) in one row, left to right on the ground, scale box at the left end.
    let mut x = 2.0f32;
    let mut slots = Vec::new();
    for plant in &plants {
        let half = 0.5 * plant.size.x.max(plant.size.z);
        x += half;
        slots.push(x);
        x += half + PLANT_GAP;
    }
    let row_right = x - PLANT_GAP - 0.5 * plants.last().map(|p| p.size.x.max(p.size.z)).unwrap_or(0.0);
    let row_left = 0.25f32;
    let max_height = plants.iter().map(|p| p.size.y).fold(SCALE_BOX_HEIGHT, f32::max);
    let row_centre = Vec3::new((row_left + row_right) * 0.5, max_height * 0.45, 0.0);
    let half_w = (row_right - row_left) * 0.5;
    let half_h = max_height * 0.5;
    let lineup_camera = fit_camera(row_centre, 0.18, 0.14, half_w, half_h);
    let mut lineup_instances = scene.ground_instances();
    lineup_instances.push(scene.scale_box_at(Vec3::new(0.5, 0.0, 0.0)));
    for (p, plant) in plants.iter().enumerate() {
        let offset = Mat4::from_translation(Vec3::new(slots[p], 0.0, 0.0));
        for part in &plant.parts {
            lineup_instances.push(scene.part_instance(part, offset * plant.placement * part.local));
        }
    }
    for (label, hours) in [("13", 13.0f32), ("17_30", 17.5), ("23", 23.0)] {
        let env = Environment::at_time(hours);
        let (px, draws) = scene.picture(lineup_camera, env, 0.0, &lineup_instances);
        let path = out_dir.join(format!("lineup_{label}.png"));
        let (bytes, l) = write_picture(&path, &px)?;
        png_bytes_total += bytes;
        renders += 1;
        println!(
            "{{\"kind\":\"lineup\",\"time_of_day\":{hours},\"path\":\"{}\",\"bytes\":{bytes},\"mean_luma\":{l:.2},\"plants\":{},\"draw_calls\":{draws}}}",
            nocturne_samples::json_escape(&path.display().to_string()),
            plants.len(),
        );
    }

    // Close view of the oak crown from underneath, looking along the midday sun direction (transmitted light).
    if let Some(oak) = plants.iter().find(|p| p.slug == "english-oak") {
        let crown = Vec3::new(0.0, oak.size.y * 0.62, 0.0);
        let sun = midday.sun_dir.normalize_or_zero();
        let max_dist = ((crown.y - 0.9) / sun.y.max(0.2)).max(0.6);
        let dist = (oak.size.y * 0.35).min(max_dist);
        let eye = crown - sun * dist;
        let camera = Camera::look_at(eye, crown, FOV_Y_DEG.to_radians());
        let instances = scene.plant_instances(oak, Mat4::IDENTITY);
        let (px, draws) = scene.picture(camera, midday, 0.0, &instances);
        let path = out_dir.join("oak_crown_under.png");
        let (bytes, l) = write_picture(&path, &px)?;
        png_bytes_total += bytes;
        renders += 1;
        println!(
            "{{\"kind\":\"oak_crown_under\",\"path\":\"{}\",\"bytes\":{bytes},\"mean_luma\":{l:.2},\"draw_calls\":{draws}}}",
            nocturne_samples::json_escape(&path.display().to_string()),
        );
    }

    // Pine at two times 0.5 s apart in an 8 m/s wind.
    if let Some(pine) = plants.iter().find(|p| p.slug == "scots-pine") {
        let radius = 0.5 * pine.size.x.max(pine.size.z);
        let height = pine.size.y.max(SCALE_BOX_HEIGHT);
        let half_h = height * 0.5;
        let box_offset = radius + 0.45 + SCALE_BOX_WIDTH * 0.5;
        let max_x = box_offset + SCALE_BOX_WIDTH * 0.5;
        let centre_x = (max_x - radius) * 0.5;
        let half_w = radius + centre_x;
        let target = Vec3::new(centre_x, height * 0.5, 0.0);
        let camera = fit_camera(target, 0.0, 0.14, half_w, half_h);
        let mut instances = scene.plant_instances(pine, Mat4::IDENTITY);
        instances.push(scene.scale_box_at(Vec3::new(box_offset, 0.0, 0.0)));
        let mut env = midday;
        env.wind = Vec2::new(8.0, 0.0);
        for (label, t) in [("a", 0.0f32), ("b", 0.5)] {
            let (px, draws) = scene.picture(camera, env, t, &instances);
            let path = out_dir.join(format!("pine_wind_{label}.png"));
            let (bytes, l) = write_picture(&path, &px)?;
            png_bytes_total += bytes;
            renders += 1;
            println!(
                "{{\"kind\":\"pine_wind\",\"label\":\"{label}\",\"time\":{t},\"path\":\"{}\",\"bytes\":{bytes},\"mean_luma\":{l:.2},\"wind_mps\":8.0,\"draw_calls\":{draws}}}",
                nocturne_samples::json_escape(&path.display().to_string()),
            );
        }
    }

    let gpu_errors = gpu.errors();
    println!(
        "{{\"kind\":\"summary\",\"plants\":{},\"renders\":{},\"png_bytes\":{png_bytes_total},\"out_dir\":\"{}\",\"adapter\":\"{}\",\"preset\":\"High\",\"size\":[{WIDTH},{HEIGHT}],\"gpu_errors\":{gpu_errors}}}",
        plants.len(),
        renders,
        nocturne_samples::json_escape(&out_dir.display().to_string()),
        nocturne_samples::json_escape(&gpu.info.name),
    );
    if gpu_errors > 0 {
        return Err(format!("{gpu_errors} wgpu validation error(s)"));
    }
    Ok(())
}
