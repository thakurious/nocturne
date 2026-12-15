//! props_review: headless review pictures of the imported Poly Haven props.
//!
//! Loads every `assets/props/*/*.glb`, builds its detail levels, and renders, at 1600x1000 with the High
//! preset at midday: four sheets per prop (90 degrees apart, a 1.8 m scale box beside it), one picture of
//! all its detail levels side by side, and two pictures of every prop in one row. Each sheet is rendered a
//! second time without the prop so the share of pixels the prop covers can be measured.
//!
//! Output goes to `captures/w4-W6/`. The test rig has no screen: run it under the GPU lock.

use glam::{Mat4, Vec3};
use nocturne_asset::{build_lods, load_glb_file, ImportedModel, LodLevel, LodSettings};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::{
    create_device, Camera, Environment, ImportedMaterialDesc, MaterialDesc, MaterialId, MeshId, MeshInstance,
    QualityPreset, RenderFrame, RenderSettings, Renderer, UiDrawList, wgpu,
};
use std::path::PathBuf;
use std::time::Instant;

pub const WIDTH: u32 = 1600;
pub const HEIGHT: u32 = 1000;
/// Vertical field of view for every review picture.
const FOV_Y_DEG: f32 = 55.0;
/// Frames per picture: enough for temporal antialiasing to settle on a still camera.
const FRAMES: u32 = 3;
/// Height and width of the plain box that gives scale, metres.
const SCALE_BOX_HEIGHT: f32 = 1.8;
const SCALE_BOX_WIDTH: f32 = 0.5;
/// Camera height for the four sheet views, metres (spec: 1.6 m).
const SHEET_CAMERA_HEIGHT: f32 = 1.6;
/// Distance from the camera to the prop centre for the sheet views, in prop sizes.
const SHEET_DISTANCE_FACTOR: f32 = 2.5;
/// Peak channel difference (0..255) still counted as the same pixel when comparing two renders.
const DIFF_THRESHOLD: u8 = 4;
/// A difference this large cannot come from frame-to-frame noise (dither, temporal antialiasing):
/// it is the prop, or its shadow. The reported prop coverage and the mean colour use this threshold.
const DIFF_STRONG: u8 = 24;

pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn output_dir() -> PathBuf {
    workspace_root().join("captures/w4-W6")
}

fn prop_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let dir = workspace_root().join("assets/props");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Ok(files) = std::fs::read_dir(&path) {
            for file in files.flatten() {
                let p = file.path();
                if p.extension().and_then(|e| e.to_str()) == Some("glb") {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out
}

/// One prop. All parts are merged into a single mesh: the converter points every material
/// of a model at the same three maps, so one mesh and one material is the whole prop.
struct Prop {
    id: String,
    mesh: MeshData,
    lods: Vec<LodLevel>,
    lod_ms: f32,
    size: Vec3,
    floor_offset: f32,
    albedo: TextureData,
    normal: TextureData,
    orm: TextureData,
    texture_sizes: Vec<(String, u32, u32)>,
    missing: Vec<String>,
}

impl Prop {
    fn centre(&self) -> Vec3 {
        let b = self.mesh.aabb();
        (b.min + b.max) * 0.5
    }
    fn largest(&self) -> f32 {
        self.size.max_element().max(1e-3)
    }
    /// Transform that puts the prop on the floor, centred in x and z.
    fn placement(&self) -> Mat4 {
        let c = self.centre();
        Mat4::from_translation(Vec3::new(-c.x, -self.floor_offset, -c.z))
    }
}

fn merge_parts(model: &ImportedModel) -> MeshData {
    let mut out = MeshData::default();
    for part in &model.parts {
        out.append(&part.mesh, &part.local.matrix());
    }
    out
}

fn flat_normal() -> TextureData {
    TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255])
}

fn load_props() -> Result<Vec<Prop>, String> {
    let files = prop_files();
    if files.is_empty() {
        return Err(format!("no .glb files under {}", workspace_root().join("assets/props").display()));
    }
    let mut props = Vec::new();
    for path in files {
        let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or("prop").to_string();
        let mut model = load_glb_file(&path).map_err(|e| format!("load {}: {e}", path.display()))?;
        if model.parts.is_empty() {
            return Err(format!("{id}: no parts"));
        }
        let mesh = merge_parts(&model);
        if !mesh.is_consistent() || mesh.triangle_count() == 0 {
            return Err(format!("{id}: merged mesh is not drawable"));
        }
        let mut texture_sizes = Vec::new();
        let mut missing = Vec::new();
        for (i, mat) in model.materials.iter().enumerate() {
            for (what, tex) in [("albedo", &mat.albedo), ("normal", &mat.normal), ("orm", &mat.orm)] {
                match tex {
                    Some(t) => texture_sizes.push((format!("{i}:{what}"), t.width, t.height)),
                    None => missing.push(format!("material {i} {what}")),
                }
            }
        }
        // Take the first textured material's maps out of the model; the rest are identical and
        // the engine cannot tell them apart anyway.
        let mut picked = None;
        for mat in model.materials.iter_mut() {
            if mat.albedo.is_some() && picked.is_none() {
                let albedo = mat.albedo.take().unwrap();
                let normal = mat.normal.take().unwrap_or_else(flat_normal);
                let orm = mat
                    .orm
                    .take()
                    .unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Linear, [255, 255, 255, 128]));
                picked = Some((albedo, normal, orm));
            }
        }
        let (albedo, normal, orm) = picked.ok_or_else(|| format!("{id}: no material with an albedo map"))?;

        let t0 = Instant::now();
        let lods = build_lods(&mesh, &LodSettings::default());
        let lod_ms = t0.elapsed().as_secs_f32() * 1000.0;
        let b = mesh.aabb();
        props.push(Prop {
            id,
            size: b.max - b.min,
            floor_offset: b.min.y,
            mesh,
            lods,
            lod_ms,
            albedo,
            normal,
            orm,
            texture_sizes,
            missing,
        });
    }
    Ok(props)
}

// --- scene -----------------------------------------------------------------------------------------

struct Scene {
    renderer: Renderer,
    env: Environment,
    ground_mesh: MeshId,
    ground_material: MaterialId,
    box_mesh: MeshId,
    box_material: MaterialId,
}

fn solid_maps(color: [u8; 4], orm: [u8; 4]) -> (TextureData, TextureData, TextureData) {
    (
        TextureData::solid(8, 8, TextureKind::Srgb, color),
        flat_normal(),
        TextureData::solid(8, 8, TextureKind::Linear, orm),
    )
}

impl Scene {
    fn new(gpu: &nocturne_render::Gpu, hero_materials: u32) -> Self {
        let mut settings = RenderSettings::preset(QualityPreset::High);
        // Captures hold exposure fixed: the with-prop and without-prop halves of a sheet must
        // differ because of the prop, not because the meter reacted to it.
        settings.auto_exposure = false;
        settings.post.grain = 0.0;
        let mut renderer = Renderer::new(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, WIDTH, HEIGHT, settings);
        renderer.reserve_materials(2);
        renderer.reserve_hero_materials(hero_materials);
        // Tell the material overlays where the floor is, so props get the dust/dirt treatment.
        renderer.set_ground_level(0.0, 40.0);

        let ground_mesh = renderer.upload_mesh(&nocturne_procgen::meshkit::bevel_box(Vec3::new(40.0, 0.05, 40.0), 0.02, 2));
        let (ga, gn, go) = solid_maps([198, 180, 150, 255], [255, 210, 0, 128]);
        let mut ground = MaterialDesc::standard(&ga, &gn, &go);
        ground.uv_scale = 10.0;
        let ground_material = renderer.create_material(&ground);

        let box_mesh = renderer.upload_mesh(&nocturne_procgen::meshkit::bevel_box(
            Vec3::new(SCALE_BOX_WIDTH * 0.5, SCALE_BOX_HEIGHT * 0.5, SCALE_BOX_WIDTH * 0.5),
            0.012,
            2,
        ));
        let (ba, bn, bo) = solid_maps([205, 205, 200, 255], [255, 150, 0, 128]);
        let box_material = renderer.create_material(&MaterialDesc::standard(&ba, &bn, &bo));

        Self { renderer, env: Environment::at_time(12.0), ground_mesh, ground_material, box_mesh, box_material }
    }

    fn ground_instances(&self) -> Vec<MeshInstance> {
        vec![MeshInstance::new(
            self.ground_mesh,
            self.ground_material,
            Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)),
        )]
    }

    fn scale_box(&self, x: f32) -> MeshInstance {
        self.scale_box_at(Vec3::new(x, 0.0, 0.0))
    }

    fn scale_box_at(&self, at: Vec3) -> MeshInstance {
        MeshInstance::new(
            self.box_mesh,
            self.box_material,
            Mat4::from_translation(Vec3::new(at.x, SCALE_BOX_HEIGHT * 0.5, at.z)),
        )
    }

    fn picture(&mut self, camera: Camera, instances: &[MeshInstance]) -> (Vec<u8>, u32) {
        self.renderer.reset_history();
        let ui = UiDrawList::default();
        let mut pixels = Vec::new();
        let mut draws = 0u32;
        for i in 0..FRAMES {
            let frame = RenderFrame {
                camera,
                time: i as f32 / 60.0,
                dt: 1.0 / 60.0,
                env: self.env,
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

// --- measurements ---------------------------------------------------------------------------------

struct Diff {
    share: f32,
    share_strong: f32,
    mean: [f32; 3],
    /// Pixel rectangle the strongly differing pixels cover, [x0, y0, x1, y1]; empty when none do.
    bbox: [u32; 4],
}

/// Pixels that differ by more than `DIFF_THRESHOLD` in any channel, and their mean colour.
fn diff_pixels(with: &[u8], without: &[u8]) -> Diff {
    let n = (with.len() / 4).min(without.len() / 4);
    let mut count = 0usize;
    let mut strong = 0usize;
    let mut sum = [0.0f64; 3];
    let mut bbox = [u32::MAX, u32::MAX, 0, 0];
    for i in 0..n {
        let a = &with[i * 4..i * 4 + 3];
        let b = &without[i * 4..i * 4 + 3];
        let peak = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
        if peak > DIFF_THRESHOLD {
            count += 1;
        }
        if peak > DIFF_STRONG {
            strong += 1;
            for (c, s) in sum.iter_mut().enumerate() {
                *s += a[c] as f64;
            }
            let (x, y) = ((i as u32) % WIDTH, (i as u32) / WIDTH);
            bbox = [bbox[0].min(x), bbox[1].min(y), bbox[2].max(x), bbox[3].max(y)];
        }
    }
    let share_of = |c: usize| if n == 0 { 0.0 } else { c as f32 / n as f32 };
    let mean = if strong == 0 {
        [0.0; 3]
    } else {
        [(sum[0] / strong as f64) as f32, (sum[1] / strong as f64) as f32, (sum[2] / strong as f64) as f32]
    };
    if strong == 0 {
        bbox = [0, 0, 0, 0];
    }
    Diff { share: share_of(count), share_strong: share_of(strong), mean, bbox }
}

fn orbit_eye(target: Vec3, azimuth: f32, distance: f32, height_above: f32) -> Vec3 {
    target + Vec3::new(azimuth.sin(), 0.0, azimuth.cos()) * distance + Vec3::Y * height_above
}

fn hfov_tan() -> f32 {
    (FOV_Y_DEG.to_radians() * 0.5).tan() * WIDTH as f32 / HEIGHT as f32
}

fn json_vec3(v: Vec3) -> String {
    format!("[{:.3},{:.3},{:.3}]", v.x, v.y, v.z)
}

// --- run ------------------------------------------------------------------------------------------

fn prop_material(renderer: &mut Renderer, prop: &Prop) -> MaterialId {
    let mut desc = ImportedMaterialDesc::factors([1.0, 1.0, 1.0, 1.0], 1.0, 1.0);
    desc.albedo = Some(&prop.albedo);
    desc.normal = Some(&prop.normal);
    desc.orm = Some(&prop.orm);
    renderer.create_imported_material(&desc)
}

/// Render every picture and return the JSON lines to print: one per prop, then one summary.
pub fn run() -> Result<Vec<String>, String> {
    let props = load_props()?;
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("create {}: {e}", out_dir.display()))?;

    let gpu = create_device(None).map_err(|e| format!("GPU device: {e}"))?;
    let mut scene = Scene::new(&gpu, props.len() as u32);
    let array_limit = gpu.device.limits().max_texture_array_layers;

    let mut prop_materials = Vec::with_capacity(props.len());
    let mut meshes = Vec::with_capacity(props.len());
    for prop in &props {
        let mut lods: Vec<&MeshData> = prop.lods.iter().map(|l| &l.mesh).collect();
        lods.truncate(4); // the renderer stores at most four levels
        meshes.push(scene.renderer.upload_mesh_lods(&lods));
        prop_materials.push(prop_material(&mut scene.renderer, prop));
    }

    let mut lines = Vec::new();
    let mut renders = 0u32;
    let mut png_bytes_total = 0usize;
    let mut sheet_rows: Vec<String> = Vec::new();

    for (p, prop) in props.iter().enumerate() {
        let material = prop_materials[p];
        let mesh = meshes[p];
        let place = prop.placement();
        let target = Vec3::new(0.0, prop.size.y * 0.5, 0.0);
        let largest = prop.largest();
        let distance = SHEET_DISTANCE_FACTOR * largest;
        let dy = SHEET_CAMERA_HEIGHT - target.y;
        // The spec asks for a camera 2.5 sizes from the prop centre at a height of 1.6 m. A prop less than
        // about a metre tall cannot satisfy both: the height is kept and the horizontal distance stays at
        // 2.5 sizes, so such a prop is viewed from above instead of from almost straight above.
        let horizontal = if distance > dy.abs() + 0.05 { (distance * distance - dy * dy).sqrt() } else { distance };
        // The box stands beside the prop as seen from each camera, not at a fixed world spot:
        // at 90 degrees the fixed +X spot would put the box in front of the prop.
        let radius = 0.5 * prop.size.x.max(prop.size.z);

        let mut shares = Vec::new();
        let mut means = Vec::new();
        let mut boxes: Vec<[u32; 4]> = Vec::new();
        for dir in 0..4 {
            let azimuth = dir as f32 * std::f32::consts::FRAC_PI_2;
            let eye = Vec3::new(
                target.x + azimuth.sin() * horizontal,
                SHEET_CAMERA_HEIGHT,
                target.z + azimuth.cos() * horizontal,
            );
            let camera = Camera::look_at(eye, target, FOV_Y_DEG.to_radians());
            let right = Vec3::new(azimuth.cos(), 0.0, -azimuth.sin());
            let box_at = right * (radius + 0.45 + SCALE_BOX_WIDTH * 0.5);

            let mut with = scene.ground_instances();
            with.push(scene.scale_box_at(box_at));
            with.push(MeshInstance::new(mesh, material, place));
            let (with_px, draws) = scene.picture(camera, &with);

            let mut without = scene.ground_instances();
            without.push(scene.scale_box_at(box_at));
            let (without_px, _) = scene.picture(camera, &without);

            let diff = diff_pixels(&with_px, &without_px);
            let bbox = diff.bbox;
            if diff.share_strong < 0.005 {
                return Err(format!(
                    "{}: sheet {dir} differs strongly on only {:.2}% of its pixels, the prop is not drawn",
                    prop.id,
                    diff.share_strong * 100.0
                ));
            }
            shares.push((diff.share_strong * 10000.0).round() / 10000.0);
            means.push(diff.mean);
            boxes.push(diff.bbox);
            let path = out_dir.join(format!("sheet_{}_{dir}.png", prop.id));
            png_bytes_total += crate::write_png(&path.display().to_string(), WIDTH, HEIGHT, &with_px)?;
            renders += 2;
            sheet_rows.push(format!(
                "{{\"picture\":\"sheet_{}_{dir}\",\"diff_share\":{:.4},\"diff_share_strong\":{:.4},\"diff_mean_rgb\":[{:.0},{:.0},{:.0}],\"diff_bbox\":[{},{},{},{}],\"draw_calls\":{draws}}}",
                prop.id, diff.share, diff.share_strong, diff.mean[0], diff.mean[1], diff.mean[2], bbox[0], bbox[1], bbox[2], bbox[3]
            ));
        }

        // All detail levels side by side under one camera, so the difference between them reads.
        let levels = prop.lods.len().min(4);
        let spacing = largest * 1.15;
        let row_half = spacing * (levels as f32 - 1.0) * 0.5 + largest * 0.6;
        let row_distance = (row_half / hfov_tan()).max(distance) * 1.05;
        let row_target = Vec3::new(0.0, prop.size.y * 0.5, 0.0);
        let row_eye = orbit_eye(row_target, 0.35, row_distance, row_distance * 0.28);
        let mut row: Vec<MeshInstance> = scene.ground_instances();
        row.push(scene.scale_box(-(row_half + 0.8)));
        for level in 0..levels {
            let x = (level as f32 - (levels as f32 - 1.0) * 0.5) * spacing;
            row.push(MeshInstance::new(mesh, material, Mat4::from_translation(Vec3::new(x, 0.0, 0.0)) * place));
        }
        let (row_px, row_draws) = scene.picture(Camera::look_at(row_eye, row_target, FOV_Y_DEG.to_radians()), &row);
        let path = out_dir.join(format!("lods_{}.png", prop.id));
        png_bytes_total += crate::write_png(&path.display().to_string(), WIDTH, HEIGHT, &row_px)?;
        renders += 1;

        let triangle_list: Vec<String> = prop.lods.iter().map(|l| l.triangles.to_string()).collect();
        let error_list: Vec<String> = prop.lods.iter().map(|l| format!("{:.5}", l.error)).collect();
        let texture_list: Vec<String> = prop
            .texture_sizes
            .iter()
            .map(|(name, w, h)| format!("[\"{}\",{w},{h}]", crate::json_escape(name)))
            .collect();
        let missing_list: Vec<String> = prop.missing.iter().map(|s| format!("\"{}\"", crate::json_escape(s))).collect();
        let mean_list: Vec<String> =
            means.iter().map(|m| format!("[{:.0},{:.0},{:.0}]", m[0], m[1], m[2])).collect();
        lines.push(format!(
            "{{\"kind\":\"prop\",\"id\":\"{}\",\"triangles\":[{}],\"error\":[{}],\"levels\":{},\"source_triangles\":{},\"size_m\":{},\"textures\":[{}],\"texture_missing\":{},\"textures_missing\":[{}],\"lod_ms\":{:.1},\"sheet_diff_share\":[{}],\"sheet_diff_mean_rgb\":[{}],\"sheet_diff_bbox\":[{}],\"lods_draw_calls\":{row_draws}}}",
            crate::json_escape(&prop.id),
            triangle_list.join(","),
            error_list.join(","),
            prop.lods.len(),
            prop.mesh.triangle_count(),
            json_vec3(prop.size),
            texture_list.join(","),
            !prop.missing.is_empty(),
            missing_list.join(","),
            prop.lod_ms,
            shares.iter().map(|s| format!("{s:.4}")).collect::<Vec<_>>().join(","),
            mean_list.join(","),
            boxes
                .iter()
                .map(|b| format!("[{},{},{},{}]", b[0], b[1], b[2], b[3]))
                .collect::<Vec<_>>()
                .join(","),
        ));
    }

    // Every prop in one row, 1.5 m apart, with the scale box at the left end.
    let mut x = 0.0f32;
    let mut slots = Vec::new();
    for prop in &props {
        let half = prop.size.x * 0.5;
        x += half;
        slots.push(x);
        x += half + 1.5;
    }
    let row_len = x - 1.5;
    let row_centre = Vec3::new(row_len * 0.5, 0.9, 0.0);
    let lineup_distance = ((row_len * 0.5 + 1.2) / hfov_tan()) * 1.05;
    for (shot, azimuth) in [(0usize, 0.0f32), (1, 0.61)] {
        let eye = orbit_eye(row_centre, azimuth, lineup_distance, lineup_distance * 0.22);
        let mut instances = scene.ground_instances();
        instances.push(scene.scale_box(-1.0));
        for (p, prop) in props.iter().enumerate() {
            let place = prop.placement() * Mat4::from_translation(Vec3::new(slots[p], 0.0, 0.0));
            instances.push(MeshInstance::new(meshes[p], prop_materials[p], place));
        }
        let (px, _) = scene.picture(Camera::look_at(eye, row_centre, FOV_Y_DEG.to_radians()), &instances);
        let path = out_dir.join(format!("lineup_{shot}.png"));
        png_bytes_total += crate::write_png(&path.display().to_string(), WIDTH, HEIGHT, &px)?;
        renders += 1;
    }

    let gpu_errors = gpu.errors();
    let stats = scene.renderer.texture_stats();
    let summary = format!(
        "{{\"kind\":\"summary\",\"props\":{},\"renders\":{},\"png_bytes\":{},\"out_dir\":\"{}\",\"adapter\":\"{}\",\"preset\":\"High\",\"time_of_day\":12.0,\"size\":[{WIDTH},{HEIGHT}],\"gpu_errors\":{gpu_errors},\"textures_compressed\":{},\"hero_layers\":{},\"hero_size\":{},\"hero_vram_bytes\":{},\"array_layer_limit\":{},\"material_slot_limit\":256,\"sheet_rows\":[{}]}}",
        props.len(),
        renders,
        png_bytes_total,
        crate::json_escape(&out_dir.display().to_string()),
        crate::json_escape(&gpu.info.name),
        scene.renderer.textures_compressed(),
        stats.hero_layers,
        stats.hero_size,
        stats.hero_vram_bytes,
        array_limit,
        sheet_rows.join(","),
    );
    if gpu_errors > 0 {
        return Err(format!("{gpu_errors} wgpu validation error(s): {summary}"));
    }
    lines.push(summary);
    Ok(lines)
}
