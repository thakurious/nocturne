//! Track C3: hyper-dense photorealistic wet-night urban street & rain-soaked back-alley calibration block.
//!
//! One concentrated 80 m x 40 m urban block (boulevard along -Z, 4.8 m side service alley branching right,
//! brutualist metro viaduct at z = -46 m and a stepped distant skyline) built strictly on Nocturne's generic
//! engine APIs:
//!   * Track C2 high-relief 2K CC0 PBR packs (asphalt, sidewalk pavers, gritty concrete, dark brick, weathered metal)
//!   * Real CC0 photogrammetry 3D urban props (auto-grounded from their vertex min_y, zero primitive prop stand-ins)
//!   * Track C1 two-layer PBR clearcoat (hero parked sports coupe), procedural weathering, local contact shadows,
//!     volumetric ambient scale and filmic-toe CyberpunkNoir grade.
//!   * Track B4 2048^2 signage & street-marking atlases + Track C2 2048^2 eye-level decal atlas.
//!
//! Run under the shared GPU lock:
//!   flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example photoreal_urban_block
//!
//! Renders 4 x 1920x1200 High stills (20-frame warmup each) and writes bench_report.json to
//! /data/nocturne-scratch/w9-photoreal/c3_block/.

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_asset::{build_lods, load_glb_file, load_pbr_pack, load_png_file, model_bounds, LodSettings};
use nocturne_core::{Aabb, MeshData, TextureData, TextureKind};
use nocturne_procgen::grammar::{
    beveled_box, beveled_cornice, beveled_pillar, beveled_viaduct_deck, chamfered_window_frame, SignageAtlasLayout,
};
use nocturne_procgen::meshkit::{prims, MeshExt};
use nocturne_render::*;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

const OUT_DIR: &str = "/data/nocturne-scratch/w9-photoreal/c3_block";
const PBR_ROOT: &str = "/data/nocturne-scratch/w9-photoreal/pbr";
const PROPS_ROOT: &str = "/data/nocturne-scratch/w9-photoreal/props";
const ENGINE_PROPS: &str = "/data/nocturne/assets/props";
const SIGNAGE_DIR: &str = "/data/nocturne-scratch/w9-city-b4/signage";
const DECALS_DIR: &str = "/data/nocturne-scratch/w9-photoreal/decals";

const PNG_W: u32 = 1920;
const PNG_H: u32 = 1200;

// Road & sidewalk dimensions (metres).
const ROAD_HALF_W: f32 = 5.0;
const SIDEWALK_OUTER_X: f32 = 8.8;
const SIDEWALK_Y: f32 = 0.16;
const Z_NORTH: f32 = 12.0;
const Z_SOUTH: f32 = -74.0;
const ALLEY_Z_NORTH: f32 = -18.0;
const ALLEY_Z_SOUTH: f32 = -22.8;
const ALLEY_X_END: f32 = 28.0;
const VIADUCT_Z: f32 = -46.0;

// Signage emissive gain (folded into folded albedo, multiplied by instance emissive and exposure).
const SIGN_EMISSIVE_FACTOR: f32 = 0.030;
// Emissive geometry gain: pre-exposure radiance multiplier for unlit fixtures/spill bars.
const EMIT_GAIN: f32 = 0.024;

// ------------------------------------------------------------------------------------------------
// Small utilities
// ------------------------------------------------------------------------------------------------

fn hash01(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00ff_ffff) as f32 / 16_777_215.0
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn save_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let need = (width * height * 4) as usize;
    if rgba.len() < need {
        return Err(format!("pixel buffer too short for {width}x{height}: {}", rgba.len()));
    }
    let file = File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().map_err(|e| e.to_string())?.write_image_data(&rgba[..need]).map_err(|e| e.to_string())?;
    Ok(())
}

fn image_stats(rgba: &[u8]) -> (f32, f32, f32) {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    let mut dark = 0usize;
    let mut bright = 0usize;
    for p in rgba.chunks_exact(4) {
        let l = 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
        sum += l as f64;
        if l < 12.0 {
            dark += 1;
        }
        if l > 235.0 {
            bright += 1;
        }
        n += 1;
    }
    let mean = (sum / n.max(1) as f64) as f32;
    (mean, dark as f32 / n.max(1) as f32, bright as f32 / n.max(1) as f32)
}

fn median_f32(mut v: Vec<f32>) -> f32 {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() {
        0.0
    } else {
        v[v.len() / 2]
    }
}

fn fmt_passes(st: &FrameStats) -> String {
    let wanted = [
        pass_names::SHADOWS,
        pass_names::PREPASS,
        pass_names::GTAO,
        pass_names::CLUSTERS,
        pass_names::FORWARD,
        pass_names::SKY,
        pass_names::CLOUDS,
        pass_names::VOLUMETRIC_FOG,
        pass_names::HIZ,
        pass_names::SSR,
        pass_names::TRANSPARENT,
        pass_names::WEATHER,
        pass_names::TAA,
        pass_names::BLOOM,
        pass_names::POST,
    ];
    let mut parts = Vec::new();
    for name in wanted {
        if let Some(p) = st.passes.iter().find(|p| p.name == name) {
            if let Some(ms) = p.gpu_ms {
                parts.push(format!("{name} {ms:.2}ms"));
            }
        }
    }
    parts.join(" | ")
}

fn fmt_stats(st: &FrameStats) -> String {
    let fps = if st.gpu_ms > 1e-4 { 1000.0 / st.gpu_ms } else { 0.0 };
    format!(
        "size {}x{} | render {}x{} | GPU {:.2} ms ({:.1} FPS) | CPU {:.2} ms | draw_calls {} | triangles {} (main_view {}) | instances {} drawn / {} culled | batches {} | lights {} | timing={} | passes: {}",
        st.output_size.0,
        st.output_size.1,
        st.render_size.0,
        st.render_size.1,
        st.gpu_ms,
        fps,
        st.cpu_ms,
        st.draw_calls,
        st.triangles,
        st.triangles_main_view,
        st.instances_drawn,
        st.instances_culled,
        st.batches,
        st.lights,
        st.gpu_timing_available,
        fmt_passes(st)
    )
}

// ------------------------------------------------------------------------------------------------
// Asset loading: high-relief PBR packs, decal UV layout, signage atlas, photogrammetry props
// ------------------------------------------------------------------------------------------------

struct MatTextures {
    albedo: TextureData,
    normal: TextureData,
    orm: TextureData,
}

fn fallback_textures(label: &str) -> MatTextures {
    eprintln!("[c3] warning: PBR pack '{label}' unavailable; using neutral fallback");
    MatTextures {
        albedo: TextureData::solid(64, 64, TextureKind::Srgb, [128, 126, 122, 255]),
        normal: TextureData::solid(64, 64, TextureKind::Linear, [128, 128, 255, 255]),
        orm: TextureData::solid(64, 64, TextureKind::Linear, [255, 204, 0, 128]),
    }
}

/// Load one 2K CC0 PBR pack at `res` and strengthen its tangent-space normal relief by `normal_scale`.
fn load_pack(slot: &str, res: u32, normal_scale: f32) -> MatTextures {
    let dir = Path::new(PBR_ROOT).join(slot);
    match load_pbr_pack(&dir, res) {
        Ok(pack) => {
            let mut normal = pack.normal;
            if (normal_scale - 1.0).abs() > 1e-3 {
                boost_normal_map(&mut normal, normal_scale);
            }
            eprintln!(
                "[c3:pbr] loaded {slot} {}x{} (albedo {:?}, normal {:?}, packed {:?}, normal_scale {:.2})",
                pack.resolution, pack.resolution, pack.albedo_file, pack.normal_file, pack.packed_file, normal_scale
            );
            MatTextures { albedo: pack.albedo, normal, orm: pack.orm }
        }
        Err(e) => {
            eprintln!("[c3:pbr] {slot}: {e}");
            fallback_textures(slot)
        }
    }
}

/// Scale tangent-space normal xy components while keeping unit length (deeper relief under grazing light).
fn boost_normal_map(tex: &mut TextureData, scale: f32) {
    for px in tex.pixels.chunks_exact_mut(4) {
        let mut x = px[0] as f32 / 127.5 - 1.0;
        let mut y = px[1] as f32 / 127.5 - 1.0;
        let z = px[2] as f32 / 127.5 - 1.0;
        let len = (x * x + y * y + z * z).sqrt().max(1e-4);
        x = (x / len) * scale;
        y = (y / len) * scale;
        let z2 = (1.0 - x * x - y * y).max(0.0).sqrt();
        px[0] = ((x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        px[1] = ((y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        px[2] = ((z2 * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

/// Hand-rolled minimal reader for `urban_decals_layout.json`: returns `[u0, v0, u1, v1]` per decal name
/// (glTF top-left V-down UVs, matching engine UV space). Falls back to the 4x4 grid cell if absent.
fn load_decal_uvs() -> BTreeMap<String, [f32; 4]> {
    let mut out = BTreeMap::new();
    let path = Path::new(DECALS_DIR).join("urban_decals_layout.json");
    let Ok(text) = fs::read_to_string(&path) else {
        eprintln!("[c3:decals] layout json unavailable at {}; using 4x4 grid fallback", path.display());
        return out;
    };
    let bytes = text.as_bytes();
    let find_key = |from: usize, key: &str| -> Option<usize> {
        let pat = format!("\"{key}\"");
        let hay = &text[from..];
        hay.find(&pat).map(|i| from + i + pat.len())
    };
    let parse_num = |mut i: usize| -> Option<(f32, usize)> {
        while i < bytes.len() && (bytes[i] as char).is_ascii_whitespace() || bytes.get(i) == Some(&b':') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && ((bytes[i] as char).is_ascii_digit() || matches!(bytes[i], b'.' | b'-' | b'+' | b'e' | b'E')) {
            i += 1;
        }
        if start == i {
            return None;
        }
        text[start..i].parse::<f32>().ok().map(|v| (v, i))
    };
    let mut cursor = 0usize;
    while let Some(name_at) = find_key(cursor, "name") {
        // Read the string literal following `"name":`.
        let mut i = name_at;
        while i < bytes.len() && bytes[i] != b'"' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let s0 = i + 1;
        let Some(rel_end) = text[s0..].find('"') else { break };
        let name = text[s0..s0 + rel_end].to_string();
        cursor = s0 + rel_end + 1;
        let Some(rect_key) = find_key(cursor, "uv_gltf_top_left") else { break };
        let mut j = rect_key;
        let mut vals = [0f32; 4];
        let mut ok = true;
        let keys = ["u0", "v0", "u1", "v1"];
        for (k, key) in keys.iter().enumerate() {
            let Some(pos) = find_key(j, key) else {
                ok = false;
                break;
            };
            j = pos;
            match parse_num(j) {
                Some((v, ni)) => {
                    vals[k] = v;
                    j = ni;
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && vals[2] > vals[0] && vals[3] > vals[1] {
            out.insert(name, vals);
        }
        cursor = j;
    }
    if out.is_empty() {
        eprintln!("[c3:decals] parsed 0 decal rects; using 4x4 grid fallback");
    } else {
        eprintln!("[c3:decals] parsed {} exact UV rects from urban_decals_layout.json", out.len());
    }
    out
}

struct DecalAtlas {
    mat: MaterialId,
    rects: BTreeMap<String, [f32; 4]>,
}

fn decal_rect(rects: &BTreeMap<String, [f32; 4]>, name: &str, grid_index: usize) -> [f32; 4] {
    rects.get(name).copied().unwrap_or_else(|| {
        let col = (grid_index % 4) as f32;
        let row = (grid_index / 4) as f32;
        [col * 0.25, row * 0.25, (col + 1.0) * 0.25, (row + 1.0) * 0.25]
    })
}

fn load_decal_atlas(renderer: &mut Renderer) -> Option<DecalAtlas> {
    let rects = load_decal_uvs();
    let albedo = load_png_file(&Path::new(DECALS_DIR).join("urban_decals_albedo.png"), true);
    let orm = load_png_file(&Path::new(DECALS_DIR).join("urban_decals_orm.png"), false);
    match (albedo, orm) {
        (Ok(albedo), Ok(orm)) => {
            let desc = ImportedMaterialDesc {
                albedo: Some(&albedo),
                normal: None,
                orm: Some(&orm),
                base_color: [0.74, 0.74, 0.74, 1.0],
                roughness: 1.0,
                metallic: 1.0,
                emissive: [0.0; 3],
                alpha_cutoff: Some(0.38),
                double_sided: true,
                clearcoat: 0.0,
                clearcoat_roughness: 0.1,
            };
            let mat = renderer.create_imported_material(&desc);
            eprintln!("[c3:decals] loaded 2048x2048 urban decal atlas (alpha cutout 0.38) as hero material");
            Some(DecalAtlas { mat, rects })
        }
        (Err(e), _) => {
            eprintln!("[c3:decals] albedo unavailable: {e}");
            None
        }
        (_, Err(e)) => {
            eprintln!("[c3:decals] orm unavailable: {e}");
            None
        }
    }
}

struct SignageMaterials {
    layout: SignageAtlasLayout,
    sign_mat: Option<MaterialId>,
    marking_mat: Option<MaterialId>,
}

fn load_signage_materials(renderer: &mut Renderer) -> SignageMaterials {
    let layout = SignageAtlasLayout::grid(4, 4, [1.0, 1.0, 1.0]);
    let root = Path::new(SIGNAGE_DIR);
    let mut sign_mat = None;
    match (load_png_file(&root.join("cyber_signage_albedo.png"), true), load_png_file(&root.join("cyber_signage_emissive.png"), true), load_png_file(&root.join("cyber_signage_orm.png"), false)) {
        (Ok(mut albedo), Ok(emissive), Ok(orm)) => {
            // Fold the emissive tubes into the albedo used by the UNLIT path; keep dark painted housing detail.
            let n = albedo.pixels.len().min(emissive.pixels.len());
            for i in (0..n).step_by(4) {
                for c in 0..3 {
                    let a = albedo.pixels[i + c] as f32;
                    let e = emissive.pixels[i + c] as f32;
                    albedo.pixels[i + c] = (e.max(a * 0.24)).round().clamp(0.0, 255.0) as u8;
                }
                albedo.pixels[i + 3] = 255;
            }
            albedo.kind = TextureKind::Srgb;
            let desc = ImportedMaterialDesc {
                albedo: Some(&albedo),
                normal: None,
                orm: Some(&orm),
                base_color: [1.0, 1.0, 1.0, 1.0],
                roughness: 1.0,
                metallic: 0.0,
                emissive: [SIGN_EMISSIVE_FACTOR; 3],
                alpha_cutoff: None,
                double_sided: false,
                clearcoat: 0.0,
                clearcoat_roughness: 0.1,
            };
            sign_mat = Some(renderer.create_imported_material(&desc));
            eprintln!("[c3:signage] loaded 2048x2048 graphic signage atlas as UNLIT hero material");
        }
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            eprintln!("[c3:signage] signage atlas unavailable ({e}); skipping signs");
        }
    }
    let mut marking_mat = None;
    match (load_png_file(&root.join("street_markings_albedo.png"), true), load_png_file(&root.join("street_markings_orm.png"), false)) {
        (Ok(albedo), Ok(orm)) => {
            let desc = ImportedMaterialDesc {
                albedo: Some(&albedo),
                normal: None,
                orm: Some(&orm),
                base_color: [0.92, 0.92, 0.90, 1.0],
                roughness: 1.0,
                metallic: 0.0,
                emissive: [0.0; 3],
                alpha_cutoff: Some(0.42),
                double_sided: false,
                clearcoat: 0.0,
                clearcoat_roughness: 0.1,
            };
            marking_mat = Some(renderer.create_imported_material(&desc));
            eprintln!("[c3:signage] loaded 2048x2048 street-markings atlas (alpha cutout 0.42)");
        }
        (Err(e), _) | (_, Err(e)) => eprintln!("[c3:signage] street-markings atlas unavailable ({e})"),
    }
    SignageMaterials { layout, sign_mat, marking_mat }
}

// ------------------------------------------------------------------------------------------------
// Renderer material palette
// ------------------------------------------------------------------------------------------------

struct Palette {
    asphalt: MaterialId,
    pavers: MaterialId,
    concrete: MaterialId,
    brick: MaterialId,
    metal: MaterialId,
    steel_dark: MaterialId,
    glass_dark: MaterialId,
    car_paint: MaterialId,
    car_paint_b: MaterialId,
    car_paint_c: MaterialId,
    car_glass: MaterialId,
    rubber: MaterialId,
    alloy: MaterialId,
    rotor: MaterialId,
    lamp_housing: MaterialId,
    wood: MaterialId,
    ig_window: MaterialId,
    ig_shop_lit: MaterialId,
    ig_shop_cool: MaterialId,
    ig_shop_dark: MaterialId,
    ig_skyline: MaterialId,
    emit_warm: MaterialId,
    emit_warm_dim: MaterialId,
    emit_cool: MaterialId,
    emit_sodium: MaterialId,
    emit_head: MaterialId,
    emit_tail: MaterialId,
    emit_red_spill: MaterialId,
    emit_white_cool: MaterialId,
}

fn factors_material(
    renderer: &mut Renderer,
    base: [f32; 4],
    roughness: f32,
    metallic: f32,
    clearcoat: f32,
    clearcoat_roughness: f32,
) -> MaterialId {
    let mut d = ImportedMaterialDesc::factors(base, roughness, metallic);
    d.clearcoat = clearcoat;
    d.clearcoat_roughness = clearcoat_roughness;
    renderer.create_imported_material(&d)
}

fn emissive_material(renderer: &mut Renderer, linear_rgb: [f32; 3], gain: f32) -> MaterialId {
    let mut d = ImportedMaterialDesc::factors([1.0, 1.0, 1.0, 1.0], 1.0, 0.0);
    d.emissive = [linear_rgb[0] * gain, linear_rgb[1] * gain, linear_rgb[2] * gain];
    renderer.create_imported_material(&d)
}

fn pbr_material(
    renderer: &mut Renderer,
    tex: &MatTextures,
    tile_m: f32,
    tint: [f32; 4],
    roughness_scale: f32,
    triplanar: bool,
    detail_strength: f32,
    detail_scale: f32,
) -> MaterialId {
    let mut d = MaterialDesc::standard(&tex.albedo, &tex.normal, &tex.orm);
    d.base_color = tint;
    d.uv_scale = 1.0 / tile_m.max(0.05);
    d.triplanar = triplanar;
    d.detail_scale = detail_scale;
    d.detail_strength = detail_strength;
    d.height_scale = 0.0;
    d.roughness = roughness_scale;
    d.metallic = 1.0;
    d.emissive = [0.0; 3];
    renderer.create_material(&d)
}

fn interior_glass_material(
    renderer: &mut Renderer,
    tex: &MatTextures,
    room_depth: f32,
    lit_ratio: f32,
    mullion_width: f32,
    base: [f32; 4],
    roughness: f32,
) -> MaterialId {
    let mut d = MaterialDesc::standard(&tex.albedo, &tex.normal, &tex.orm);
    d.base_color = base;
    d.uv_scale = 1.0;
    d.triplanar = false;
    d.detail_scale = 4.0;
    d.detail_strength = 0.02;
    d.height_scale = 0.0;
    d.roughness = roughness;
    d.metallic = 0.1;
    d.emissive = [0.0; 3];
    d.kind = MaterialKind::InteriorGlass { room_depth, lit_ratio, mullion_width };
    renderer.create_material(&d)
}

fn build_palette(renderer: &mut Renderer) -> Palette {
    // 1024 px full-detail PBR packs (normal relief boosted 1.12..1.22 for grazing streetlamp relief).
    let asphalt = load_pack("asphalt_cracked", 1024, 1.12);
    let pavers = load_pack("sidewalk_pavers", 1024, 1.18);
    let concrete = load_pack("concrete_gritty", 1024, 1.20);
    let brick = load_pack("brick_gritty", 1024, 1.22);
    let metal = load_pack("metal_weathered", 1024, 1.10);

    // Slightly damper, glossier asphalt for sharper wet-puddle SSR: planar world-UV mapping (the ground quads
    // supply metric UVs) so the wet-puddle pass treats it as a flat road surface instead of a terrain-like
    // triplanar surface, giving genuine mirror puddle pools in the gutters and alley. Cool dark damp pavers.
    let asphalt_id = pbr_material(renderer, &asphalt, 3.0, [0.58, 0.62, 0.70, 1.0], 0.86, false, 0.16, 12.0);
    let pavers_id = pbr_material(renderer, &pavers, 2.0, [0.30, 0.41, 0.58, 1.0], 1.0, true, 0.20, 10.0);
    let concrete_id = pbr_material(renderer, &concrete, 1.85, [0.68, 0.71, 0.77, 1.0], 1.0, true, 0.20, 8.0);
    let brick_id = pbr_material(renderer, &brick, 1.15, [0.90, 0.88, 0.90, 1.0], 1.0, true, 0.18, 8.0);
    let metal_id = pbr_material(renderer, &metal, 0.80, [0.74, 0.78, 0.86, 1.0], 1.0, true, 0.12, 12.0);
    let steel_dark = pbr_material(renderer, &metal, 0.90, [0.24, 0.27, 0.33, 1.0], 1.0, true, 0.10, 14.0);

    let glass_dark = factors_material(renderer, [0.012, 0.018, 0.026, 1.0], 0.06, 0.0, 1.0, 0.05);
    let car_paint = factors_material(renderer, [0.06, 0.09, 0.14, 1.0], 0.32, 0.85, 1.0, 0.05);
    let car_paint_b = factors_material(renderer, [0.030, 0.034, 0.042, 1.0], 0.34, 0.82, 1.0, 0.055);
    let car_paint_c = factors_material(renderer, [0.075, 0.016, 0.020, 1.0], 0.30, 0.85, 1.0, 0.05);
    let car_glass = factors_material(renderer, [0.02, 0.03, 0.04, 1.0], 0.06, 0.0, 1.0, 0.04);
    let rubber = factors_material(renderer, [0.04, 0.04, 0.045, 1.0], 0.80, 0.0, 0.0, 0.08);
    let alloy = factors_material(renderer, [0.62, 0.64, 0.68, 1.0], 0.24, 0.92, 0.0, 0.08);
    let rotor = factors_material(renderer, [0.22, 0.23, 0.25, 1.0], 0.42, 0.85, 0.0, 0.08);
    let lamp_housing = factors_material(renderer, [0.045, 0.050, 0.058, 1.0], 0.28, 0.35, 0.5, 0.06);
    let wood = factors_material(renderer, [0.14, 0.078, 0.042, 1.0], 0.55, 0.0, 0.15, 0.12);

    let ig_window = interior_glass_material(renderer, &concrete, 1.02, 0.31, 0.072, [0.88, 0.94, 1.0, 1.0], 0.075);
    let ig_shop_lit = interior_glass_material(renderer, &concrete, 1.12, 0.72, 0.058, [1.0, 0.94, 0.86, 1.0], 0.065);
    let ig_shop_cool = interior_glass_material(renderer, &concrete, 1.08, 0.70, 0.062, [0.86, 0.98, 1.0, 1.0], 0.065);
    let ig_shop_dark = interior_glass_material(renderer, &concrete, 1.10, 0.20, 0.065, [0.86, 0.92, 1.0, 1.0], 0.07);
    let ig_skyline = interior_glass_material(renderer, &concrete, 0.82, 0.23, 0.10, [0.72, 0.80, 1.0, 1.0], 0.09);

    let emit_warm = emissive_material(renderer, [1.0, 0.78, 0.46], EMIT_GAIN * 1.15);
    let emit_warm_dim = emissive_material(renderer, [1.0, 0.66, 0.34], EMIT_GAIN * 0.45);
    let emit_cool = emissive_material(renderer, [0.32, 0.88, 1.0], EMIT_GAIN * 1.05);
    let emit_sodium = emissive_material(renderer, [1.0, 0.66, 0.30], EMIT_GAIN * 2.2);
    let emit_head = emissive_material(renderer, [1.0, 0.93, 0.82], EMIT_GAIN * 1.9);
    let emit_tail = emissive_material(renderer, [1.0, 0.035, 0.045], EMIT_GAIN * 1.15);
    let emit_red_spill = emissive_material(renderer, [1.0, 0.08, 0.09], EMIT_GAIN * 0.6);
    let emit_white_cool = emissive_material(renderer, [0.80, 0.90, 1.0], EMIT_GAIN * 1.0);

    Palette {
        asphalt: asphalt_id,
        pavers: pavers_id,
        concrete: concrete_id,
        brick: brick_id,
        metal: metal_id,
        steel_dark,
        glass_dark,
        car_paint,
        car_paint_b,
        car_paint_c,
        car_glass,
        rubber,
        alloy,
        rotor,
        lamp_housing,
        wood,
        ig_window,
        ig_shop_lit,
        ig_shop_cool,
        ig_shop_dark,
        ig_skyline,
        emit_warm,
        emit_warm_dim,
        emit_cool,
        emit_sodium,
        emit_head,
        emit_tail,
        emit_red_spill,
        emit_white_cool,
    }
}

// ------------------------------------------------------------------------------------------------
// Static mesh buckets (one merged mesh per material -> few draw calls)
// ------------------------------------------------------------------------------------------------

#[derive(Default)]
struct StaticMesh {
    data: MeshData,
}

impl StaticMesh {
    fn box_(&mut self, center: Vec3, half: Vec3, tint: [f32; 4]) {
        let p = prims::box_(half);
        self.append_tinted(&p, &Mat4::from_translation(center), tint);
    }
    fn box_xf(&mut self, center: Vec3, half: Vec3, rot: Quat, tint: [f32; 4]) {
        let p = prims::box_(half);
        self.append_tinted(&p, &Mat4::from_rotation_translation(rot, center), tint);
    }
    fn bevel(&mut self, center: Vec3, half: Vec3, bevel: f32, tint: [f32; 4]) {
        let p = beveled_box(half, bevel);
        self.append_tinted(&p, &Mat4::from_translation(center), tint);
    }
    fn bevel_xf(&mut self, center: Vec3, half: Vec3, bevel: f32, rot: Quat, tint: [f32; 4]) {
        let p = beveled_box(half, bevel);
        self.append_tinted(&p, &Mat4::from_rotation_translation(rot, center), tint);
    }
    fn append_tinted(&mut self, src: &MeshData, xf: &Mat4, tint: [f32; 4]) {
        let start = self.data.positions.len();
        self.data.append(src, xf);
        for c in &mut self.data.colors[start..] {
            c[0] *= tint[0];
            c[1] *= tint[1];
            c[2] *= tint[2];
            c[3] *= tint[3];
        }
    }
    fn cylinder(&mut self, center: Vec3, radius: f32, height: f32, segs: usize, rot: Quat, tint: [f32; 4]) {
        let p = prims::cylinder(radius, height, segs, 0.02);
        self.append_tinted(&p, &Mat4::from_rotation_translation(rot, center), tint);
    }
    fn is_empty(&self) -> bool {
        self.data.positions.is_empty()
    }
    fn finish(&mut self) {
        self.data.fill_missing();
    }
}

/// Push a quad with explicit outward normal; winding auto-oriented to match `normal`.
fn push_quad(mesh: &mut MeshData, p: [Vec3; 4], normal: Vec3, uvs: [[f32; 2]; 4], tint: [f32; 4]) {
    let mut pts = p;
    let mut uv = uvs;
    let face = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    let n = normal.normalize_or_zero();
    if face.dot(n) < 0.0 {
        pts.swap(1, 3);
        uv.swap(1, 3);
    }
    let tdir = (pts[1] - pts[0]).normalize_or_zero();
    let base = mesh.positions.len() as u32;
    for k in 0..4 {
        mesh.positions.push(pts[k].to_array());
        mesh.normals.push(n.to_array());
        mesh.tangents.push([tdir.x, tdir.y, tdir.z, 1.0]);
        mesh.uvs.push(uv[k]);
        mesh.colors.push(tint);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Horizontal ground quad facing +Y covering [x0..x1] x [z0..z1] (any order). Metric world-space UVs are
/// written so planar (non-triplanar) road materials tile correctly; triplanar materials simply ignore them.
fn add_ground_quad(mesh: &mut MeshData, x0: f32, x1: f32, z0: f32, z1: f32, y: f32, tint: [f32; 4]) {
    let (xa, xb) = (x0.min(x1), x0.max(x1));
    let (za, zb) = (z0.min(z1), z0.max(z1));
    push_quad(
        mesh,
        [Vec3::new(xa, y, za), Vec3::new(xa, y, zb), Vec3::new(xb, y, zb), Vec3::new(xb, y, za)],
        Vec3::Y,
        [[za, xa], [zb, xa], [zb, xb], [za, xb]],
        tint,
    );
}

/// Vertical wall quad facing `nx` (+1 / -1 along X), centred at (x, cy, cz), width along Z, height along Y.
/// `v_up = false` uses top-down UVs (decals/posters); `v_up = true` maps v upward (InteriorGlass cells).
fn add_wall_quad_x(
    mesh: &mut MeshData,
    x: f32,
    nx_sign: f32,
    cy: f32,
    cz: f32,
    width: f32,
    height: f32,
    uv: [f32; 4],
    v_up: bool,
    tint: [f32; 4],
) {
    let hw = width * 0.5;
    let hh = height * 0.5;
    let n = Vec3::new(nx_sign, 0.0, 0.0);
    let [u0, v0, u1, v1] = uv;
    if nx_sign > 0.0 {
        // Viewer at +X looking -X: screen right is -Z.
        if v_up {
            push_quad(
                mesh,
                [
                    Vec3::new(x, cy - hh, cz + hw),
                    Vec3::new(x, cy - hh, cz - hw),
                    Vec3::new(x, cy + hh, cz - hw),
                    Vec3::new(x, cy + hh, cz + hw),
                ],
                n,
                [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                tint,
            );
        } else {
            push_quad(
                mesh,
                [
                    Vec3::new(x, cy + hh, cz + hw),
                    Vec3::new(x, cy + hh, cz - hw),
                    Vec3::new(x, cy - hh, cz - hw),
                    Vec3::new(x, cy - hh, cz + hw),
                ],
                n,
                [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                tint,
            );
        }
    } else if v_up {
        push_quad(
            mesh,
            [
                Vec3::new(x, cy - hh, cz - hw),
                Vec3::new(x, cy - hh, cz + hw),
                Vec3::new(x, cy + hh, cz + hw),
                Vec3::new(x, cy + hh, cz - hw),
            ],
            n,
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            tint,
        );
    } else {
        push_quad(
            mesh,
            [
                Vec3::new(x, cy + hh, cz - hw),
                Vec3::new(x, cy + hh, cz + hw),
                Vec3::new(x, cy - hh, cz + hw),
                Vec3::new(x, cy - hh, cz - hw),
            ],
            n,
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            tint,
        );
    }
}

/// Vertical wall quad facing `nz_sign` (+1 / -1 along Z), centred at (cx, cy, z), width along X.
fn add_wall_quad_z(
    mesh: &mut MeshData,
    z: f32,
    nz_sign: f32,
    cx: f32,
    cy: f32,
    width: f32,
    height: f32,
    uv: [f32; 4],
    v_up: bool,
    tint: [f32; 4],
) {
    let hw = width * 0.5;
    let hh = height * 0.5;
    let n = Vec3::new(0.0, 0.0, nz_sign);
    let [u0, v0, u1, v1] = uv;
    if nz_sign > 0.0 {
        // Viewer at +Z looking -Z: screen right is +X.
        if v_up {
            push_quad(
                mesh,
                [
                    Vec3::new(cx - hw, cy - hh, z),
                    Vec3::new(cx + hw, cy - hh, z),
                    Vec3::new(cx + hw, cy + hh, z),
                    Vec3::new(cx - hw, cy + hh, z),
                ],
                n,
                [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                tint,
            );
        } else {
            push_quad(
                mesh,
                [
                    Vec3::new(cx - hw, cy + hh, z),
                    Vec3::new(cx + hw, cy + hh, z),
                    Vec3::new(cx + hw, cy - hh, z),
                    Vec3::new(cx - hw, cy - hh, z),
                ],
                n,
                [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                tint,
            );
        }
    } else if v_up {
        push_quad(
            mesh,
            [
                Vec3::new(cx + hw, cy - hh, z),
                Vec3::new(cx - hw, cy - hh, z),
                Vec3::new(cx - hw, cy + hh, z),
                Vec3::new(cx + hw, cy + hh, z),
            ],
            n,
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            tint,
        );
    } else {
        push_quad(
            mesh,
            [
                Vec3::new(cx + hw, cy + hh, z),
                Vec3::new(cx - hw, cy + hh, z),
                Vec3::new(cx - hw, cy - hh, z),
                Vec3::new(cx + hw, cy - hh, z),
            ],
            n,
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            tint,
        );
    }
}

// ------------------------------------------------------------------------------------------------
// Scene container
// ------------------------------------------------------------------------------------------------

struct Scene {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    shelter_boxes: Vec<Aabb>,
    tri_count: usize,
}

impl Scene {
    fn new() -> Self {
        Self { instances: Vec::new(), lights: Vec::new(), shelter_boxes: Vec::new(), tri_count: 0 }
    }

    fn push_static(&mut self, renderer: &mut Renderer, bucket: &mut StaticMesh, mat: MaterialId, flags: InstanceFlags, emissive: f32, tint: [f32; 4], label: &str) {
        if bucket.is_empty() {
            return;
        }
        bucket.finish();
        let tris = bucket.data.triangle_count();
        let id = renderer.upload_mesh(&bucket.data);
        let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
        mi.tint = tint;
        mi.emissive = emissive;
        mi.flags = flags;
        self.instances.push(mi);
        self.tri_count += tris;
        eprintln!("[c3:mesh] {label}: {tris} tris");
    }

    fn add_shelter(&mut self, min: Vec3, max: Vec3) {
        if self.shelter_boxes.len() >= 16 {
            return;
        }
        let b = Aabb::new(min.min(max), min.max(max));
        if b.is_valid() {
            self.shelter_boxes.push(b);
        }
    }

    fn add_light(&mut self, l: Light) {
        self.lights.push(l);
    }
}

// ================================================================================================
// Asset loading for photogrammetry props
// ================================================================================================

struct GlbPart {
    mesh: MeshId,
    material: MaterialId,
    local: Mat4,
}

struct GlbProp {
    parts: Vec<GlbPart>,
    tris: usize,
    dims: Vec3,
    /// Local bounds after auto-grounding (min.y = 0), used for rotated grounding.
    bounds_min: Vec3,
    bounds_max: Vec3,
}

fn load_prop(renderer: &mut Renderer, path: &str, label: &str) -> Option<GlbProp> {
    let p = Path::new(path);
    let model = match load_glb_file(p) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("[c3:prop] warning: {label} unavailable ({e})");
            return None;
        }
    };
    if model.parts.is_empty() {
        eprintln!("[c3:prop] warning: {label} has no parts");
        return None;
    }
    let bounds = model_bounds(&model);
    if !bounds.is_valid() {
        eprintln!("[c3:prop] warning: {label} has invalid bounds");
        return None;
    }
    let cx = (bounds.min.x + bounds.max.x) * 0.5;
    let cz = (bounds.min.z + bounds.max.z) * 0.5;
    // Auto-ground: lift every vertex by -min_y and recentre XZ so the prop rests flush on its support.
    let placement = Mat4::from_translation(Vec3::new(-cx, -bounds.min.y, -cz));
    let mut mats = Vec::new();
    for m in &model.materials {
        let albedo = m.albedo.clone().unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Srgb, [150, 150, 150, 255]));
        let normal = m.normal.clone().unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]));
        let orm = m.orm.clone().unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Linear, [255, 200, 0, 255]));
        let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
        d.base_color = m.base_color;
        d.roughness = if m.roughness.is_finite() { m.roughness.clamp(0.08, 1.0) } else { 1.0 };
        d.metallic = if m.metallic.is_finite() { m.metallic.clamp(0.0, 1.0) } else { 1.0 };
        d.emissive = m.emissive;
        d.uv_scale = 1.0;
        d.triplanar = false;
        d.detail_strength = 0.06;
        d.detail_scale = 12.0;
        d.height_scale = 0.0;
        d.alpha_cutoff = m.alpha_cutoff;
        d.double_sided = m.double_sided;
        mats.push(renderer.create_material(&d));
    }
    let lod_settings = LodSettings { ratios: vec![1.0, 0.45, 0.16], max_error: 0.04, lock_border: false };
    let mut parts = Vec::new();
    let mut tris = 0usize;
    for part in &model.parts {
        let levels = build_lods(&part.mesh, &lod_settings);
        tris += levels.first().map(|l| l.triangles).unwrap_or(0);
        let refs: Vec<&MeshData> = levels.iter().map(|l| &l.mesh).collect();
        let mesh = renderer.upload_mesh_lods(&refs);
        let Some(material) = mats.get(part.material).copied().or_else(|| mats.first().copied()) else {
            continue;
        };
        parts.push(GlbPart { mesh, material, local: placement * part.local.matrix() });
    }
    let dims = bounds.max - bounds.min;
    let bounds_min = Vec3::new(bounds.min.x - cx, 0.0, bounds.min.z - cz);
    let bounds_max = Vec3::new(bounds.max.x - cx, dims.y, bounds.max.z - cz);
    eprintln!(
        "[c3:prop] loaded {label}: {} parts, {} tris, {:.2} x {:.2} x {:.2} m, authored min_y {:.4} -> grounded at y = 0",
        parts.len(),
        tris,
        dims.x,
        dims.y,
        dims.z,
        bounds.min.y
    );
    Some(GlbProp { parts, tris, dims, bounds_min, bounds_max })
}

/// Place a prop rotated by `rot`, then auto-grounded so its lowest rotated corner/face rests at `ground.y`.
fn place_prop_rot_grounded(scene: &mut Scene, prop: &GlbProp, ground: Vec3, rot: Quat, scale: f32) {
    let mut min_y = f32::INFINITY;
    for ix in 0..2 {
        for iy in 0..2 {
            for iz in 0..2 {
                let c = Vec3::new(
                    if ix == 0 { prop.bounds_min.x } else { prop.bounds_max.x },
                    if iy == 0 { prop.bounds_min.y } else { prop.bounds_max.y },
                    if iz == 0 { prop.bounds_min.z } else { prop.bounds_max.z },
                );
                let y = (rot * (c * scale)).y;
                min_y = min_y.min(y);
            }
        }
    }
    let base = Mat4::from_translation(Vec3::new(ground.x, ground.y - min_y, ground.z))
        * Mat4::from_rotation_translation(rot, Vec3::ZERO)
        * Mat4::from_scale(Vec3::splat(scale));
    place_prop_xf(scene, prop, base);
}

/// Place a loaded prop with its local grounded origin at `pos` (pos.y = support surface height).
fn place_prop(scene: &mut Scene, prop: &GlbProp, pos: Vec3, yaw: f32, scale: f32) {
    let base = Mat4::from_scale_rotation_translation(Vec3::splat(scale), Quat::from_rotation_y(yaw), pos);
    for part in &prop.parts {
        let mut mi = MeshInstance::new(part.mesh, part.material, base * part.local);
        mi.flags = InstanceFlags::CAST_SHADOW;
        scene.instances.push(mi);
    }
    scene.tri_count += prop.tris;
}

fn place_prop_xf(scene: &mut Scene, prop: &GlbProp, base: Mat4) {
    for part in &prop.parts {
        let mut mi = MeshInstance::new(part.mesh, part.material, base * part.local);
        mi.flags = InstanceFlags::CAST_SHADOW;
        scene.instances.push(mi);
    }
    scene.tri_count += prop.tris;
}

// ================================================================================================
// Main scene build
// ================================================================================================

fn main() {
    if let Err(e) = run() {
        eprintln!("[photoreal_urban_block] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    fs::create_dir_all(OUT_DIR).map_err(|e| format!("create out dir '{OUT_DIR}': {e}"))?;
    let args: Vec<String> = std::env::args().collect();
    let mut preview = false;
    let mut only_shot: Option<usize> = None;
    let mut skip_bench = false;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--preview" => preview = true,
            "--only-shot" => {
                if i + 1 < args.len() {
                    only_shot = args[i + 1].parse::<usize>().ok();
                    i += 1;
                }
            }
            "--skip-bench" => skip_bench = true,
            "--help" | "-h" => {
                eprintln!("usage: photoreal_urban_block [--preview] [--only-shot N] [--skip-bench]");
                return Ok(());
            }
            _ => {}
        }
        i += 1;
    }
    let (out_w, out_h) = if preview { (960u32, 600u32) } else { (PNG_W, PNG_H) };

    let t0 = Instant::now();
    let gpu = create_device(None).map_err(|e| format!("GPU create: {e}"))?;
    let settings = photo_settings();
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, out_w, out_h, settings);
    renderer.set_sync_timings(true);
    renderer.set_color_lut_preset(ColorLutPreset::CyberpunkNoir);
    renderer.reserve_materials(48);
    renderer.reserve_hero_materials(5);

    let mut palette = build_palette(&mut renderer);
    let signage = load_signage_materials(&mut renderer);
    let decals = load_decal_atlas(&mut renderer);

    let mut scene = Scene::new();
    let mut meshes = StaticMeshSet::default();
    build_world(&mut renderer, &mut scene, &mut meshes, &mut palette, &signage, &decals);

    let env = photo_env();
    let weather = photo_weather();
    renderer.set_weather(&weather);
    renderer.set_shelter_boxes(&scene.shelter_boxes);
    eprintln!(
        "[c3] scene ready in {:.1} s: {} instances, {} lights, {} shelter boxes, {} source triangles",
        t0.elapsed().as_secs_f64(),
        scene.instances.len(),
        scene.lights.len(),
        scene.shelter_boxes.len(),
        scene.tri_count
    );
    let shadow_lights = scene.lights.iter().filter(|l| l.casts_shadow).count();
    eprintln!("[c3] local lights casting shadows: {shadow_lights} (atlas capacity 16 tiles)");
    if shadow_lights > 14 {
        return Err(format!("too many shadowed local lights: {shadow_lights} > 14"));
    }

    let shots = build_shots();
    let ingestion = Instant::now();
    let warmup = if preview { 8 } else { 20 };
    let mut wanted_shot: Option<usize> = only_shot;
    for (idx, shot) in shots.iter().enumerate() {
        if let Some(k) = only_shot {
            if idx + 1 != k {
                continue;
            }
        }
        let cam = Camera::look_at(shot.eye, shot.target, shot.fov_deg.to_radians());
        renderer.reset_history();
        let mut px = Vec::new();
        let mut stats = FrameStats::default();
        let base_time = 40.0 + idx as f32 * 1.37;
        for w in 0..warmup {
            let time = base_time + w as f32 / 60.0;
            let (p, s) = render_once(&mut renderer, &scene, cam, env, time);
            px = p;
            stats = s;
        }
        let path = format!("{OUT_DIR}/{}.png", shot.name);
        save_png(&path, out_w, out_h, &px)?;
        let (lum, dark, bright) = image_stats(&px);
        eprintln!("[capture:{}] wrote {path} | luma mean {lum:.1} dark<12 {:.1}% blown>235 {:.1}%", shot.name, dark * 100.0, bright * 100.0);
        eprintln!("[telemetry:{}] {}", shot.name, fmt_stats(&stats));
    }
    let _ = ingestion;

    let mut bench_json = String::from("null");
    if !skip_bench && wanted_shot.is_none() {
        // Steady-state benchmark renders directly to an offscreen target without the CPU RGBA8 readback
        // used for still captures (matching a real present path); timestamps still sync per frame.
        let bench_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("c3 benchmark target"),
            size: wgpu::Extent3d { width: out_w, height: out_h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let bench_view = bench_tex.create_view(&wgpu::TextureViewDescriptor::default());
        bench_json = run_benchmark(&mut renderer, &scene, &shots[0], env, weather, &bench_view)?;
    }

    let wgpu_errors = gpu.errors();
    eprintln!("[c3] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    if wanted_shot.is_none() && !preview && !skip_bench {
        write_bench_report(wgpu_errors, &bench_json)?;
    }
    let _ = &mut wanted_shot;
    eprintln!("[c3] done in {:.1} s", t0.elapsed().as_secs_f64());
    Ok(())
}

struct Shot {
    name: &'static str,
    eye: Vec3,
    target: Vec3,
    fov_deg: f32,
}

fn build_shots() -> Vec<Shot> {
    vec![
        Shot {
            name: "shot1_boulevard_hero",
            eye: Vec3::new(1.25, 1.55, 4.2),
            target: Vec3::new(0.35, 3.75, -30.0),
            fov_deg: 48.0,
        },
        Shot {
            name: "shot2_closeup_grounding_and_clearcoat",
            eye: Vec3::new(-2.2, 1.05, -5.6),
            target: Vec3::new(5.7, 0.78, -12.4),
            fov_deg: 44.0,
        },
        Shot {
            name: "shot3_rain_alley_grime",
            eye: Vec3::new(9.25, 1.50, -20.35),
            target: Vec3::new(27.6, 2.05, -20.55),
            fov_deg: 50.0,
        },
        Shot {
            name: "shot4_storefront_and_decals",
            eye: Vec3::new(-5.95, 1.60, -2.45),
            target: Vec3::new(-8.35, 1.35, -9.85),
            fov_deg: 46.0,
        },
    ]
}

// ------------------------------------------------------------------------------------------------
// Environment, weather, render settings and frame loop
// ------------------------------------------------------------------------------------------------

fn photo_env() -> Environment {
    let mut env = Environment::at_time(0.0);
    // Stormy overcast night: sun far below the horizon (elevation -0.35 rad), no key/moon light.
    let sun_dir = Vec3::new(0.0, -0.35f32.sin(), -0.35f32.cos()).normalize();
    env.sun_dir = sun_dir;
    env.celestial_sun_dir = sun_dir;
    env.moon_dir = Vec3::new(0.0, -0.5, 0.86).normalize();
    env.sun_illuminance = Vec3::ZERO;
    env.moon_illuminance = Vec3::ZERO;
    env.sun_outer_illuminance = 0.0;
    env.day = 0.0;
    env.time_of_day_hours = 1.0;

    env.sky_zenith = Vec3::new(0.0009, 0.0014, 0.0028);
    env.sky_horizon = Vec3::new(0.0024, 0.0038, 0.0066);
    env.ground_ambient = Vec3::new(0.0008, 0.0012, 0.0020);
    env.ambient_fill = Vec3::new(0.0022, 0.0027, 0.0038);
    env.ambient_cube = [
        Vec3::new(0.0029, 0.0036, 0.0054),
        Vec3::new(0.0029, 0.0036, 0.0054),
        Vec3::new(0.0035, 0.0044, 0.0064),
        Vec3::new(0.0016, 0.0019, 0.0027),
        Vec3::new(0.0026, 0.0033, 0.0049),
        Vec3::new(0.0026, 0.0033, 0.0049),
    ];
    env.cloud_coverage = 0.97;
    env.fog_density = 0.00085;
    env.wind = Vec2::new(0.22, 0.09);
    env.exposure_bias = -0.95;
    env.horizon_glow_color = Vec3::new(0.10, 0.15, 0.24);
    env.horizon_glow_intensity = 0.22;
    env.horizon_glow_falloff = 4.2;
    env.volumetric_ambient_scale = 0.12;
    env
}

fn photo_weather() -> WeatherState {
    // Steady rain: wetness 0.90 and stronger standing puddles (~0.68) for crisp Hi-Z SSR mirror pools.
    let mut w = WeatherState::from_params(0.26, 0.0, 0.90, 0.72, 0.0);
    w.wind_boost = Vec2::new(0.22, 0.10);
    w.fog_boost = 0.00022;
    w.cloud_coverage_override = Some(0.97);
    w
}

fn photo_settings() -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.auto_exposure = false;
    s.taa = true;
    s.upscaler = Upscaler::Temporal;
    s.ssr = true;
    s.ssr_quality = Level::High;
    // Keep the High preset's 60+ FPS defaults for AO / contact shadows / volumetric+fog quality while
    // preserving the art-directed material and post settings below.
    s.gtao_quality = Level::Medium;
    s.contact_shadows = Level::Low;
    s.volumetric_fog_quality = Level::Medium;
    s.clouds_quality = Level::Low;
    s.fog_quality = Level::Medium;
    s.max_lights = 64;
    s.dynamic_resolution = false;
    s.material.detail = true;
    s.material.weathering = 0.85;
    s.material.ground_y = 0.0;
    s.material.ground_radius = 0.0;
    s.material.macro_variation = 0.22;
    s.material.dust = 0.0;
    s.material.skirt = 0.0;
    s.post.tonemapper = Tonemapper::AgX;
    s.post.bloom_strength = 0.055;
    s.post.vignette = 0.16;
    s.post.grain = 0.010;
    s.post.contrast = 1.12;
    s.post.saturation = 1.08;
    s.post.color_grade = ColorGrade {
        lut_strength: 0.88,
        split_tone_shadow: [0.0, 0.004, 0.010],
        split_tone_highlight: [0.005, 0.002, -0.002],
        halation: 0.10,
    };
    s
}

fn render_once(renderer: &mut Renderer, scene: &Scene, cam: Camera, env: Environment, time: f32) -> (Vec<u8>, FrameStats) {
    let ui = UiDrawList::default();
    let mut frame = RenderFrame::new(cam, env);
    frame.time = time;
    frame.dt = 1.0 / 60.0;
    frame.instances = &scene.instances;
    frame.lights = &scene.lights;
    frame.ui = &ui;
    renderer.render_to_rgba8_with_stats(&frame)
}

fn run_benchmark(renderer: &mut Renderer, scene: &Scene, shot: &Shot, env: Environment, weather: WeatherState, target: &wgpu::TextureView) -> Result<String, String> {
    renderer.set_weather(&weather);
    renderer.set_shelter_boxes(&scene.shelter_boxes);
    let cam = Camera::look_at(shot.eye, shot.target, shot.fov_deg.to_radians());
    renderer.reset_history();
    let ui = UiDrawList::default();
    let mut frame = RenderFrame::new(cam, env);
    frame.dt = 1.0 / 60.0;
    frame.instances = &scene.instances;
    frame.lights = &scene.lights;
    frame.ui = &ui;
    // Warm up pipelines, cached local shadow tiles, TAA and SSR history.
    for i in 0..14 {
        frame.time = 60.0 + i as f32 / 60.0;
        let _ = renderer.render(&frame, target);
    }
    let mut gpu_ms = Vec::new();
    let mut cpu_ms = Vec::new();
    let mut frame_ms = Vec::new();
    let mut pass_sums: BTreeMap<String, (u32, f64)> = BTreeMap::new();
    let mut last = FrameStats::default();
    let bench_start = Instant::now();
    let mut frame_idx = 0usize;
    while bench_start.elapsed().as_secs_f32() < 4.0 {
        frame.time = 80.0 + frame_idx as f32 / 60.0;
        let t = Instant::now();
        let st = renderer.render(&frame, target);
        let wall_ms = t.elapsed().as_secs_f32() * 1000.0;
        gpu_ms.push(st.gpu_ms);
        cpu_ms.push(st.cpu_ms);
        frame_ms.push(wall_ms.max(st.gpu_ms));
        for p in &st.passes {
            if let Some(ms) = p.gpu_ms {
                let e = pass_sums.entry(p.name.to_string()).or_insert((0, 0.0));
                e.0 += 1;
                e.1 += ms as f64;
            }
        }
        last = st;
        frame_idx += 1;
        if frame_idx > 2000 {
            break;
        }
    }
    // Let the last GPU timestamp ring drain.
    renderer.wait_idle();
    let gpu_avg = gpu_ms.iter().sum::<f32>() / gpu_ms.len().max(1) as f32;
    let cpu_avg = cpu_ms.iter().sum::<f32>() / cpu_ms.len().max(1) as f32;
    let frame_avg = frame_ms.iter().sum::<f32>() / frame_ms.len().max(1) as f32;
    let gpu_med = median_f32(gpu_ms.clone());
    let mut sorted_gpu = gpu_ms.clone();
    sorted_gpu.sort_by(|a, b| a.total_cmp(b));
    let p95 = sorted_gpu.get((sorted_gpu.len() * 95 / 100).min(sorted_gpu.len().saturating_sub(1))).copied().unwrap_or(0.0);
    let fps = 1000.0 / frame_avg.max(1e-4);
    let mut pass_str = String::new();
    for (i, (name, (n, sum))) in pass_sums.iter().enumerate() {
        if i > 0 {
            pass_str.push_str(", ");
        }
        pass_str.push_str(&format!("\"{}\": {:.3}", name, sum / (*n).max(1) as f64));
    }
    eprintln!(
        "[bench] {} frames in {:.2} s | FPS {:.1} | frame {:.2} ms avg | GPU {:.2} ms avg ({:.2} med, {:.2} p95) | CPU {:.2} ms | draw_calls {} | triangles {} (main_view {}) | lights {} | passes: {}",
        frame_idx,
        bench_start.elapsed().as_secs_f32(),
        fps,
        frame_avg,
        gpu_avg,
        gpu_med,
        p95,
        cpu_avg,
        last.draw_calls,
        last.triangles,
        last.triangles_main_view,
        last.lights,
        fmt_passes(&last)
    );
    let json = format!(
        "{{\n  \"resolution\": \"{}x{}\",\n  \"preset\": \"high\",\n  \"render_size\": \"{}x{}\",\n  \"view\": \"{}\",\n  \"duration_s\": 4.0,\n  \"frames\": {},\n  \"fps\": {:.2},\n  \"frame_ms_avg\": {:.3},\n  \"gpu_ms_avg\": {:.3},\n  \"gpu_ms_median\": {:.3},\n  \"gpu_ms_p95\": {:.3},\n  \"cpu_ms_avg\": {:.3},\n  \"draw_calls\": {},\n  \"triangles\": {},\n  \"triangles_main_view\": {},\n  \"instances_drawn\": {},\n  \"batches\": {},\n  \"lights\": {},\n  \"gpu_errors\": {},\n  \"passes_gpu_ms\": {{ {} }},\n  \"last_frame_passes\": \"{}\"\n}}",
        last.output_size.0,
        last.output_size.1,
        last.render_size.0,
        last.render_size.1,
        shot.name,
        frame_idx,
        fps,
        frame_avg,
        gpu_avg,
        gpu_med,
        p95,
        cpu_avg,
        last.draw_calls,
        last.triangles,
        last.triangles_main_view,
        last.instances_drawn,
        last.batches,
        last.lights,
        0,
        pass_str,
        fmt_passes(&last).replace('"', "'")
    );
    Ok(json)
}

fn write_bench_report(wgpu_errors: u32, bench_json: &str) -> Result<(), String> {
    let fixed = bench_json.replace("\"gpu_errors\": 0,", &format!("\"gpu_errors\": {wgpu_errors},"));
    let path = format!("{OUT_DIR}/bench_report.json");
    fs::write(&path, fixed).map_err(|e| format!("write {path}: {e}"))?;
    eprintln!("[bench] wrote {path}");
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Static mesh buckets
// ------------------------------------------------------------------------------------------------

#[derive(Default)]
struct StaticMeshSet {
    asphalt: StaticMesh,
    pavers: StaticMesh,
    concrete: StaticMesh,
    brick: StaticMesh,
    metal: StaticMesh,
    steel_dark: StaticMesh,
    wood: StaticMesh,
    glass_dark: StaticMesh,
    lamp_housing: StaticMesh,
    alloy: StaticMesh,
    ig_window: StaticMesh,
    ig_shop_lit: StaticMesh,
    ig_shop_cool: StaticMesh,
    ig_shop_dark: StaticMesh,
    ig_skyline: StaticMesh,
    emit_warm: StaticMesh,
    emit_warm_dim: StaticMesh,
    emit_cool: StaticMesh,
    emit_sodium: StaticMesh,
    emit_head: StaticMesh,
    emit_tail: StaticMesh,
    emit_red_spill: StaticMesh,
    emit_white_cool: StaticMesh,
    signs: StaticMesh,
    markings: StaticMesh,
    decals: StaticMesh,
}

fn upload_buckets(
    meshes: &mut StaticMeshSet,
    renderer: &mut Renderer,
    scene: &mut Scene,
    p: &Palette,
    signage: &SignageMaterials,
    decals: &Option<DecalAtlas>,
) {
    let cast = InstanceFlags::CAST_SHADOW;
    let none = InstanceFlags::NONE;
    let unlit = InstanceFlags::UNLIT;
    let w = [1.0f32, 1.0, 1.0, 1.0];
    scene.push_static(renderer, &mut meshes.asphalt, p.asphalt, none, 0.0, w, "asphalt");
    scene.push_static(renderer, &mut meshes.pavers, p.pavers, none, 0.0, w, "sidewalk_pavers");
    scene.push_static(renderer, &mut meshes.concrete, p.concrete, cast, 0.0, w, "concrete");
    scene.push_static(renderer, &mut meshes.brick, p.brick, cast, 0.0, w, "brick");
    scene.push_static(renderer, &mut meshes.metal, p.metal, cast, 0.0, w, "metal_weathered");
    scene.push_static(renderer, &mut meshes.steel_dark, p.steel_dark, cast, 0.0, w, "steel_dark");
    scene.push_static(renderer, &mut meshes.wood, p.wood, cast, 0.0, w, "wood");
    scene.push_static(renderer, &mut meshes.glass_dark, p.glass_dark, none, 0.0, w, "glass_clearcoat");
    scene.push_static(renderer, &mut meshes.lamp_housing, p.lamp_housing, cast, 0.0, w, "lamp_housing");
    scene.push_static(renderer, &mut meshes.alloy, p.alloy, cast, 0.0, w, "alloy");
    scene.push_static(renderer, &mut meshes.ig_window, p.ig_window, none, 1.0, w, "interior_glass_windows");
    scene.push_static(renderer, &mut meshes.ig_shop_lit, p.ig_shop_lit, none, 1.0, w, "interior_glass_shops_lit");
    scene.push_static(renderer, &mut meshes.ig_shop_cool, p.ig_shop_cool, none, 1.0, w, "interior_glass_shops_cool");
    scene.push_static(renderer, &mut meshes.ig_shop_dark, p.ig_shop_dark, none, 0.7, w, "interior_glass_shops_dark");
    scene.push_static(renderer, &mut meshes.ig_skyline, p.ig_skyline, none, 1.0, w, "interior_glass_skyline");
    scene.push_static(renderer, &mut meshes.emit_warm, p.emit_warm, unlit, 1.0, w, "emissive_warm");
    scene.push_static(renderer, &mut meshes.emit_warm_dim, p.emit_warm_dim, unlit, 1.0, w, "emissive_warm_dim");
    scene.push_static(renderer, &mut meshes.emit_cool, p.emit_cool, unlit, 1.0, w, "emissive_cool");
    scene.push_static(renderer, &mut meshes.emit_sodium, p.emit_sodium, unlit, 1.0, w, "emissive_sodium");
    scene.push_static(renderer, &mut meshes.emit_head, p.emit_head, unlit, 1.0, w, "emissive_headlights");
    scene.push_static(renderer, &mut meshes.emit_tail, p.emit_tail, unlit, 1.0, w, "emissive_taillights");
    scene.push_static(renderer, &mut meshes.emit_red_spill, p.emit_red_spill, unlit, 1.0, w, "emissive_red_spill");
    scene.push_static(renderer, &mut meshes.emit_white_cool, p.emit_white_cool, unlit, 1.0, w, "emissive_white_cool");
    if let Some(sm) = signage.sign_mat {
        scene.push_static(renderer, &mut meshes.signs, sm, unlit, 1.0, w, "signage_atlas");
    }
    if let Some(mm) = signage.marking_mat {
        scene.push_static(renderer, &mut meshes.markings, mm, none, 0.0, w, "street_markings");
    }
    if let Some(d) = decals {
        scene.push_static(renderer, &mut meshes.decals, d.mat, none, 0.0, w, "urban_decals");
    }
}

fn quat_from_y_to(dir: Vec3) -> Quat {
    let d = dir.normalize_or_zero();
    if d == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    let up = Vec3::Y;
    let dot = up.dot(d).clamp(-1.0, 1.0);
    if dot > 0.9999 {
        return Quat::IDENTITY;
    }
    if dot < -0.9999 {
        return Quat::from_rotation_x(std::f32::consts::PI);
    }
    let axis = up.cross(d).normalize();
    Quat::from_axis_angle(axis, dot.acos())
}

/// Add a thin round bar/tube between two world points using a 4-sided box approximation (cables, rods).
fn add_rod(mesh: &mut StaticMesh, a: Vec3, b: Vec3, half_thick: f32, tint: [f32; 4]) {
    let d = b - a;
    let len = d.length();
    if len < 1e-4 {
        return;
    }
    let mid = (a + b) * 0.5;
    let rot = quat_from_y_to(d / len);
    mesh.box_xf(mid, Vec3::new(half_thick, len * 0.5 + half_thick, half_thick), rot, tint);
}

fn add_cylinder_between(mesh: &mut StaticMesh, a: Vec3, b: Vec3, radius: f32, segs: usize, tint: [f32; 4]) {
    let d = b - a;
    let len = d.length();
    if len < 1e-4 {
        return;
    }
    let mid = (a + b) * 0.5;
    let rot = quat_from_y_to(d / len);
    mesh.cylinder(mid, radius, len, segs, rot, tint);
}

/// Sagging catenary cable made of short boxes.
fn add_cable(mesh: &mut StaticMesh, a: Vec3, b: Vec3, sag: f32, thick: f32, segs: usize, tint: [f32; 4]) {
    let n = segs.max(3);
    let mut prev = a;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let mut p = a.lerp(b, t);
        p.y -= sag * 4.0 * t * (1.0 - t);
        add_rod(mesh, prev, p, thick, tint);
        prev = p;
    }
}

// ------------------------------------------------------------------------------------------------
// Sign helpers
// ------------------------------------------------------------------------------------------------

/// Mounts a square signage panel (atlas cell `slot`) inside a dark beveled steel housing.
/// `face_center` is the centre of the emissive face; `normal` is the outward unit axis-aligned normal.
fn add_sign_square(meshes: &mut StaticMeshSet, layout: &SignageAtlasLayout, face_center: Vec3, normal: Vec3, size: f32, slot: usize) {
    let uv = layout.uv_for_slot(slot);
    let housing_depth = 0.075;
    let housing_center = face_center - normal * (housing_depth + 0.005);
    if normal.x.abs() > 0.5 {
        meshes.steel_dark.bevel(housing_center, Vec3::new(housing_depth, size * 0.5 + 0.10, size * 0.5 + 0.10), 0.018, [0.72, 0.76, 0.84, 1.0]);
        add_wall_quad_x(&mut meshes.signs.data, face_center.x, normal.x, face_center.y, face_center.z, size, size, uv, false, [1.0; 4]);
    } else {
        meshes.steel_dark.bevel(housing_center, Vec3::new(size * 0.5 + 0.10, size * 0.5 + 0.10, housing_depth), 0.018, [0.72, 0.76, 0.84, 1.0]);
        add_wall_quad_z(&mut meshes.signs.data, face_center.z, normal.z, face_center.x, face_center.y, size, size, uv, false, [1.0; 4]);
    }
}

/// Double-sided projecting blade sign perpendicular to the boulevard facades, hung on a steel bracket arm.
fn add_blade_sign(meshes: &mut StaticMeshSet, layout: &SignageAtlasLayout, side: f32, x_off: f32, y: f32, z: f32, size: f32, slot: usize, slot_b: Option<usize>) {
    let cx = side * x_off;
    let half = size * 0.5 + 0.10;
    meshes.steel_dark.bevel(Vec3::new(cx, y, z), Vec3::new(half, half, 0.075), 0.020, [0.66, 0.70, 0.78, 1.0]);
    let uv_a = layout.uv_for_slot(slot);
    add_wall_quad_z(&mut meshes.signs.data, z + 0.080, 1.0, cx, y, size, size, uv_a, false, [1.0; 4]);
    let uv_b = layout.uv_for_slot(slot_b.unwrap_or(slot));
    add_wall_quad_z(&mut meshes.signs.data, z - 0.080, -1.0, cx, y, size, size, uv_b, false, [1.0; 4]);
    // Bracket arms from the facade wall (x = side * 8.8) to the housing.
    let wall_x = side * 8.8;
    let arm_y = y + half - 0.12;
    add_rod(&mut meshes.steel_dark, Vec3::new(wall_x, arm_y, z), Vec3::new(cx, arm_y, z), 0.035, [0.62, 0.66, 0.74, 1.0]);
    add_rod(&mut meshes.steel_dark, Vec3::new(wall_x, arm_y - 0.75, z), Vec3::new(cx + side * 0.12, arm_y, z), 0.028, [0.62, 0.66, 0.74, 1.0]);
    // Conduit feeding the sign housing.
    add_cylinder_between(&mut meshes.steel_dark, Vec3::new(wall_x - side * 0.05, arm_y, z + 0.06), Vec3::new(wall_x - side * 0.05, arm_y + 2.2, z + 0.06), 0.026, 8, [0.58, 0.62, 0.70, 1.0]);
}

// ------------------------------------------------------------------------------------------------
// Ground: wet cracked asphalt boulevard, alley asphalt, raised paver sidewalks, beveled curbs
// ------------------------------------------------------------------------------------------------

fn build_ground(meshes: &mut StaticMeshSet) {
    let w = [1.0; 4];
    // Boulevard asphalt (plus a short continuation beyond the viaduct toward the skyline).
    add_ground_quad(&mut meshes.asphalt.data, -ROAD_HALF_W - 0.10, ROAD_HALF_W + 0.10, Z_SOUTH - 6.0, Z_NORTH, 0.0, w);
    // Side service alley asphalt (y = 0, flush with the boulevard through the curb cut).
    add_ground_quad(&mut meshes.asphalt.data, ROAD_HALF_W, ALLEY_X_END + 0.6, ALLEY_Z_SOUTH, ALLEY_Z_NORTH, 0.0, w);

    // Raised sidewalk slabs (top surface only, edges closed by beveled curb stones).
    add_ground_quad(&mut meshes.pavers.data, -SIDEWALK_OUTER_X, -ROAD_HALF_W, Z_SOUTH, Z_NORTH, SIDEWALK_Y, w);
    add_ground_quad(&mut meshes.pavers.data, ROAD_HALF_W, SIDEWALK_OUTER_X, ALLEY_Z_NORTH, Z_NORTH, SIDEWALK_Y, w);
    add_ground_quad(&mut meshes.pavers.data, ROAD_HALF_W, SIDEWALK_OUTER_X, Z_SOUTH, ALLEY_Z_SOUTH, SIDEWALK_Y, w);

    // Curb stones: beveled concrete segmented blocks along both road edges (with alley curb-cut gap on the right).
    let curb_tint = [0.78, 0.80, 0.86, 1.0];
    let seg_len = 2.86f32;
    let seg_gap = 0.05f32;
    for side in [-1.0f32, 1.0] {
        let cx = side * (ROAD_HALF_W + 0.015);
        let mut z = Z_NORTH - 0.15;
        while z > Z_SOUTH + seg_len * 0.5 {
            let zc = z - seg_len * 0.5;
            let in_alley_gap = side > 0.0 && zc < ALLEY_Z_NORTH + seg_len * 0.5 && zc > ALLEY_Z_SOUTH - seg_len * 0.5;
            let skip = side > 0.0 && (zc - seg_len * 0.5) < ALLEY_Z_NORTH && (zc + seg_len * 0.5) > ALLEY_Z_SOUTH;
            if !skip && !in_alley_gap {
                meshes.concrete.bevel(Vec3::new(cx, SIDEWALK_Y * 0.5 + 0.004, zc), Vec3::new(0.135, SIDEWALK_Y * 0.5 + 0.004, seg_len * 0.5 - seg_gap * 0.5), 0.024, curb_tint);
            }
            z -= seg_len;
        }
    }
    // Curb returns framing the alley mouth across the sidewalk band.
    for z in [ALLEY_Z_NORTH + 0.14, ALLEY_Z_SOUTH - 0.14] {
        meshes.concrete.bevel(Vec3::new((ROAD_HALF_W + SIDEWALK_OUTER_X) * 0.5, SIDEWALK_Y * 0.5 + 0.004, z), Vec3::new((SIDEWALK_OUTER_X - ROAD_HALF_W) * 0.5, SIDEWALK_Y * 0.5 + 0.004, 0.14), 0.024, curb_tint);
    }
}

// ------------------------------------------------------------------------------------------------
// Hero sculpted clearcoat sports coupe
// ------------------------------------------------------------------------------------------------

fn key_interp(z: f32, keys: &[(f32, f32)]) -> f32 {
    if keys.is_empty() {
        return 0.0;
    }
    if z <= keys[0].0 {
        return keys[0].1;
    }
    for w in keys.windows(2) {
        let (z0, v0) = w[0];
        let (z1, v1) = w[1];
        if z <= z1 {
            let t = ((z - z0) / (z1 - z0).max(1e-6)).clamp(0.0, 1.0);
            let s = t * t * (3.0 - 2.0 * t);
            return v0 + (v1 - v0) * s;
        }
    }
    keys[keys.len() - 1].1
}

fn car_section(z: f32) -> (f32, f32, f32) {
    let w = key_interp(
        z,
        &[
            (-2.31, 0.72),
            (-2.22, 0.80),
            (-2.05, 0.855),
            (-1.80, 0.892),
            (-1.45, 0.938),
            (-1.05, 0.916),
            (-0.55, 0.888),
            (0.0, 0.882),
            (0.55, 0.892),
            (1.05, 0.922),
            (1.45, 0.940),
            (1.80, 0.916),
            (2.05, 0.868),
            (2.22, 0.812),
            (2.31, 0.765),
        ],
    );
    let top = key_interp(
        z,
        &[
            (-2.31, 0.610),
            (-2.12, 0.665),
            (-1.82, 0.750),
            (-1.45, 0.852),
            (-1.05, 0.878),
            (-0.80, 0.895),
            (-0.30, 0.905),
            (0.35, 0.905),
            (0.98, 0.902),
            (1.45, 0.898),
            (1.86, 0.860),
            (2.14, 0.790),
            (2.31, 0.740),
        ],
    );
    let mut yb = 0.25 + 0.055 * smoothstep(1.86, 2.31, z.abs());
    for axle in [-1.45f32, 1.45] {
        let dz = (z - axle).abs();
        if dz < 0.405 {
            let arch = 0.345 + (0.405 * 0.405 - dz * dz).max(0.0).sqrt();
            yb = yb.max(arch);
        }
    }
    (w, yb.clamp(0.235, top - 0.02), top)
}

/// Half-width of the sculpted lower body at height `y` and station `z` (superellipse n = 4.6).
fn car_side_x(z: f32, y: f32) -> f32 {
    let (w, yb, yt) = car_section(z);
    let yc = (yb + yt) * 0.5;
    let hy = ((yt - yb) * 0.5).max(1e-4);
    let t = ((y - yc) / hy).abs().min(0.999);
    w * (1.0 - t.powf(4.6)).max(0.0).powf(1.0 / 4.6)
}

fn car_ring(z: f32, n: usize) -> Vec<Vec3> {
    let (w, yb, yt) = car_section(z);
    let yc = (yb + yt) * 0.5;
    let hy = ((yt - yb) * 0.5).max(0.004);
    let e = 2.0 / 4.6;
    let mut ring = Vec::with_capacity(n);
    for k in 0..n {
        let a = std::f32::consts::TAU * k as f32 / n as f32;
        let (s, c) = a.sin_cos();
        let sx = c.signum() * c.abs().powf(e);
        let sy = s.signum() * s.abs().powf(e);
        ring.push(Vec3::new(w * sx, yc + hy * sy, z));
    }
    ring
}

fn gh_keys() -> (Vec<(f32, f32)>, Vec<(f32, f32)>, Vec<(f32, f32)>) {
    (
        vec![
            (-0.88, 0.895),
            (-0.62, 1.045),
            (-0.28, 1.250),
            (-0.05, 1.298),
            (0.28, 1.305),
            (0.62, 1.265),
            (0.98, 1.150),
            (1.35, 1.015),
            (1.62, 0.925),
            (1.76, 0.895),
        ],
        vec![
            (-0.88, 0.690),
            (-0.50, 0.780),
            (-0.10, 0.795),
            (0.30, 0.790),
            (0.70, 0.775),
            (1.10, 0.745),
            (1.45, 0.715),
            (1.76, 0.665),
        ],
        vec![(-0.88, 0.58), (0.0, 0.58)],
    )
}

/// Greenhouse cross-section: wide at the beltline (y = 0.58, mostly buried in the lower body) with real
/// tumblehome up to a narrower flat-ish coupe roof, superellipse n = 4.2.
fn gh_point(z: f32, theta: f32, keys: &(Vec<(f32, f32)>, Vec<(f32, f32)>, Vec<(f32, f32)>)) -> Vec3 {
    let yt = key_interp(z, &keys.0);
    let hw = key_interp(z, &keys.1);
    let yb = 0.58f32;
    let yc = (yb + yt) * 0.5;
    let hy = ((yt - yb) * 0.5).max(0.01);
    let (s, c) = theta.sin_cos();
    let e = 2.0 / 4.2;
    let sx = c.signum() * c.abs().powf(e);
    let sy = s.signum() * s.abs().powf(e);
    Vec3::new(hw * sx, yc + hy * sy, z)
}

fn gh_normal(z: f32, theta: f32, keys: &(Vec<(f32, f32)>, Vec<(f32, f32)>, Vec<(f32, f32)>)) -> Vec3 {
    let dz = 0.012;
    let dt = 0.025;
    let p = gh_point(z, theta, keys);
    let pz = gh_point(z + dz, theta, keys);
    let pt = gh_point(z, theta + dt, keys);
    let mut n = (pt - p).cross(pz - p).normalize_or_zero();
    let center = Vec3::new(0.0, 0.86, z);
    if n.dot(p - center) < 0.0 {
        n = -n;
    }
    if n == Vec3::ZERO {
        Vec3::Y
    } else {
        n
    }
}

/// Push a quad with per-corner smooth normals, winding auto-oriented to face the average normal.
fn push_smooth_quad(
    mesh: &mut MeshData,
    mut p: [Vec3; 4],
    mut nrms: [Vec3; 4],
    mut uvs: [[f32; 2]; 4],
    tint: [f32; 4],
) {
    let avg = (nrms[0] + nrms[1] + nrms[2] + nrms[3]).normalize_or_zero();
    let face = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
    if face.dot(avg) < 0.0 {
        p.swap(1, 3);
        nrms.swap(1, 3);
        uvs.swap(1, 3);
    }
    let tdir = (p[1] - p[0]).normalize_or_zero();
    let base = mesh.positions.len() as u32;
    for k in 0..4 {
        mesh.positions.push(p[k].to_array());
        mesh.normals.push(nrms[k].normalize_or_zero().to_array());
        mesh.tangents.push([tdir.x, tdir.y, tdir.z, 1.0]);
        mesh.uvs.push(uvs[k]);
        mesh.colors.push(tint);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Parametric greenhouse patch over (z, theta) offset along the shell normal by `offset`.
fn add_gh_patch(
    mesh: &mut MeshData,
    keys: &(Vec<(f32, f32)>, Vec<(f32, f32)>, Vec<(f32, f32)>),
    z0: f32,
    z1: f32,
    th0: f32,
    th1: f32,
    nu: usize,
    nv: usize,
    offset: f32,
    tint: [f32; 4],
) {
    let mut gp = Vec::with_capacity((nu + 1) * (nv + 1));
    let mut gn = Vec::with_capacity((nu + 1) * (nv + 1));
    for iz in 0..=nu {
        let z = z0 + (z1 - z0) * iz as f32 / nu as f32;
        for it in 0..=nv {
            let th = th0 + (th1 - th0) * it as f32 / nv as f32;
            let n = gh_normal(z, th, keys);
            gp.push(gh_point(z, th, keys) + n * offset);
            gn.push(n);
        }
    }
    let idx = |iz: usize, it: usize| iz * (nv + 1) + it;
    for iz in 0..nu {
        for it in 0..nv {
            let i00 = idx(iz, it);
            let i01 = idx(iz, it + 1);
            let i10 = idx(iz + 1, it);
            let i11 = idx(iz + 1, it + 1);
            let uv = |i: usize| [gp[i].x, gp[i].y];
            push_smooth_quad(
                mesh,
                [gp[i00], gp[i01], gp[i11], gp[i10]],
                [gn[i00], gn[i01], gn[i11], gn[i10]],
                [uv(i00), uv(i01), uv(i11), uv(i10)],
                tint,
            );
        }
    }
}

/// Revolving profile around the X axis (tire / rim barrel). `profile` is (radius, axial outboard offset).
fn lathe_x_mesh(profile: &[(f32, f32)], segs: usize, center: Vec3, side: f32, tint: [f32; 4]) -> MeshData {
    let mut mesh = MeshData::default();
    let n = profile.len();
    let mut pn = vec![[0.0f32; 2]; n];
    for i in 0..n - 1 {
        let dr = profile[i + 1].0 - profile[i].0;
        let dx = profile[i + 1].1 - profile[i].1;
        let len = (dr * dr + dx * dx).sqrt().max(1e-6);
        let nr = dx / len;
        let nx = -dr / len;
        pn[i][0] += nr;
        pn[i][1] += nx;
        pn[i + 1][0] += nr;
        pn[i + 1][1] += nx;
    }
    for p in pn.iter_mut() {
        let l = (p[0] * p[0] + p[1] * p[1]).sqrt().max(1e-6);
        p[0] /= l;
        p[1] /= l;
    }
    let pt = |i: usize, j: usize| -> (Vec3, Vec3) {
        let a = std::f32::consts::TAU * j as f32 / segs as f32;
        let (s, c) = a.sin_cos();
        let (r, xoff) = profile[i];
        let pos = center + Vec3::new(side * xoff, r * c, r * s);
        let nrm = Vec3::new(side * pn[i][1], pn[i][0] * c, pn[i][0] * s).normalize_or_zero();
        (pos, nrm)
    };
    for i in 0..n - 1 {
        for j in 0..segs {
            let j2 = (j + 1) % segs;
            let (p00, n00) = pt(i, j);
            let (p01, n01) = pt(i, j2);
            let (p11, n11) = pt(i + 1, j2);
            let (p10, n10) = pt(i + 1, j);
            let uvs = [
                [i as f32, 0.0],
                [i as f32, 1.0],
                [(i + 1) as f32, 1.0],
                [(i + 1) as f32, 0.0],
            ];
            push_smooth_quad(&mut mesh, [p00, p01, p11, p10], [n00, n01, n11, n10], uvs, tint);
        }
    }
    mesh.fill_missing();
    mesh
}

/// Dark curved inner wheel-arch liner hugging the top of the tire (replaces the old hanging mudflap plates).
fn add_wheel_arch_mesh(mesh: &mut MeshData, center: Vec3, tint: [f32; 4]) {
    let segs = 14usize;
    let r = 0.386f32;
    let half_x = 0.142f32;
    let xsteps = 2usize;
    let a_start = 0.10f32;
    let a_end = std::f32::consts::PI - 0.10;
    let pt = |xo: f32, a: f32| center + Vec3::new(xo, r * a.sin(), r * a.cos());
    let nrm = |a: f32| Vec3::new(0.0, -a.sin(), -a.cos()).normalize_or_zero();
    for i in 0..segs {
        let a0 = a_start + (a_end - a_start) * i as f32 / segs as f32;
        let a1 = a_start + (a_end - a_start) * (i + 1) as f32 / segs as f32;
        for j in 0..xsteps {
            let x0 = -half_x + 2.0 * half_x * j as f32 / xsteps as f32;
            let x1 = -half_x + 2.0 * half_x * (j + 1) as f32 / xsteps as f32;
            push_smooth_quad(
                mesh,
                [pt(x0, a0), pt(x1, a0), pt(x1, a1), pt(x0, a1)],
                [nrm(a0), nrm(a0), nrm(a1), nrm(a1)],
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                tint,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_spoke(
    sm: &mut StaticMesh,
    center: Vec3,
    side: f32,
    ang: f32,
    r0: f32,
    r1: f32,
    tan0: f32,
    tan1: f32,
    width: f32,
    axial: f32,
    thick: f32,
    bevel: f32,
    tint: [f32; 4],
) {
    let u = Vec3::new(0.0, ang.cos(), ang.sin());
    let t = Vec3::new(0.0, -ang.sin(), ang.cos());
    let base = center + Vec3::new(side * axial, 0.0, 0.0);
    let p0 = base + u * r0 + t * tan0;
    let p1 = base + u * r1 + t * tan1;
    let d = p1 - p0;
    let len = d.length();
    if len < 1e-4 {
        return;
    }
    let rot = quat_from_y_to(d / len);
    let prim = beveled_box(Vec3::new(thick * 0.5, len * 0.5 + 0.004, width * 0.5), bevel);
    sm.append_tinted(&prim, &Mat4::from_rotation_translation(rot, (p0 + p1) * 0.5), tint);
}

fn build_car_meshes() -> (MeshData, MeshData, MeshData, MeshData, MeshData, MeshData, MeshData, MeshData) {
    // 1) Sculpted lower body shell: flat-ish hood/deck plane, crisp shoulders, haunches over the wheels.
    let mut body = MeshData::default();
    let ring_n = 24usize;
    let zs: Vec<f32> = (0..=60).map(|i| -2.31 + 4.62 * i as f32 / 60.0).collect();
    let rings: Vec<Vec<Vec3>> = zs.iter().map(|&z| car_ring(z, ring_n)).collect();
    for si in 0..zs.len() - 1 {
        let r0 = &rings[si];
        let r1 = &rings[si + 1];
        for k in 0..ring_n {
            let kn = (k + 1) % ring_n;
            let base = body.positions.len() as u32;
            let quad = [
                (r0[k], [0.0, 0.0]),
                (r0[kn], [1.0, 0.0]),
                (r1[kn], [1.0, 1.0]),
                (r1[k], [0.0, 1.0]),
            ];
            for (p, uv) in quad {
                body.positions.push(p.to_array());
                body.normals.push([0.0, 1.0, 0.0]);
                body.tangents.push([1.0, 0.0, 0.0, 1.0]);
                body.uvs.push(uv);
                body.colors.push([1.0; 4]);
            }
            body.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    // Flat nose and tail caps (centred on the section midline).
    let (_, nyb, nyt) = car_section(-2.31);
    let c_nose = Vec3::new(0.0, (nyb + nyt) * 0.5, -2.31);
    let r_nose = &rings[0];
    let base = body.positions.len() as u32;
    body.positions.push(c_nose.to_array());
    body.normals.push([0.0, 0.0, -1.0]);
    body.tangents.push([1.0, 0.0, 0.0, 1.0]);
    body.uvs.push([0.5, 0.5]);
    body.colors.push([1.0; 4]);
    for k in 0..ring_n {
        let p = r_nose[k];
        body.positions.push(p.to_array());
        body.normals.push([0.0, 0.0, -1.0]);
        body.tangents.push([1.0, 0.0, 0.0, 1.0]);
        body.uvs.push([0.0, 0.0]);
        body.colors.push([1.0; 4]);
        body.indices.extend_from_slice(&[base, base + 1 + ((k + 1) % ring_n) as u32, base + 1 + k as u32]);
    }
    let (_, tyb, tyt) = car_section(2.31);
    let c_tail = Vec3::new(0.0, (tyb + tyt) * 0.5, 2.31);
    let r_tail = rings.last().cloned().unwrap_or_default();
    let base = body.positions.len() as u32;
    body.positions.push(c_tail.to_array());
    body.normals.push([0.0, 0.0, 1.0]);
    body.tangents.push([1.0, 0.0, 0.0, 1.0]);
    body.uvs.push([0.5, 0.5]);
    body.colors.push([1.0; 4]);
    for k in 0..ring_n {
        let p = r_tail[k];
        body.positions.push(p.to_array());
        body.normals.push([0.0, 0.0, 1.0]);
        body.tangents.push([1.0, 0.0, 0.0, 1.0]);
        body.uvs.push([0.0, 0.0]);
        body.colors.push([1.0; 4]);
        body.indices.extend_from_slice(&[base, base + 1 + k as u32, base + 1 + ((k + 1) % ring_n) as u32]);
    }
    body.fill_missing();
    body.shade_smooth();

    // Painted crisp fender/shoulder character creases following the body surface + door mirrors.
    {
        let mut trim = StaticMesh::default();
        let segs = 20usize;
        for side in [-1.0f32, 1.0] {
            for k in 0..segs {
                let z0 = -1.80 + 3.66 * k as f32 / segs as f32;
                let z1 = -1.80 + 3.66 * (k + 1) as f32 / segs as f32;
                let zm = (z0 + z1) * 0.5;
                let (_, yb, yt) = car_section(zm);
                let yc = (yt - 0.070).clamp(yb + 0.025, yt - 0.025);
                let x = car_side_x(zm, yc);
                trim.bevel(
                    Vec3::new(side * (x + 0.002), yc, zm),
                    Vec3::new(0.010, 0.014, (z1 - z0) * 0.5 + 0.006),
                    0.006,
                    [1.0; 4],
                );
            }
            // Door mirror housing + stalk (painted body colour).
            let mz = -0.56f32;
            let my = 0.930f32;
            let mount_x = car_side_x(mz, 0.860);
            trim.bevel(Vec3::new(side * (mount_x + 0.088), my, mz), Vec3::new(0.074, 0.032, 0.055), 0.018, [1.0; 4]);
            trim.bevel(Vec3::new(side * (mount_x + 0.028), my - 0.020, mz + 0.010), Vec3::new(0.036, 0.016, 0.030), 0.008, [1.0; 4]);
        }
        trim.finish();
        body.append(&trim.data, &Mat4::IDENTITY);
    }

    // 2) Greenhouse paint shell (tumblehome coupe cabin) + crisp recessed-look smoked window patches + gaskets.
    let keys = gh_keys();
    let mut gh_paint = MeshData::default();
    let z_steps = 48usize;
    let theta_n = 48usize;
    for i in 0..z_steps {
        let z0 = -0.88 + 2.64 * i as f32 / z_steps as f32;
        let z1 = -0.88 + 2.64 * (i + 1) as f32 / z_steps as f32;
        for k in 0..theta_n {
            let t0 = std::f32::consts::TAU * k as f32 / theta_n as f32;
            let t1 = std::f32::consts::TAU * (k + 1) as f32 / theta_n as f32;
            let p00 = gh_point(z0, t0, &keys);
            let p01 = gh_point(z0, t1, &keys);
            let p11 = gh_point(z1, t1, &keys);
            let p10 = gh_point(z1, t0, &keys);
            let n00 = gh_normal(z0, t0, &keys);
            let n01 = gh_normal(z0, t1, &keys);
            let n11 = gh_normal(z1, t1, &keys);
            let n10 = gh_normal(z1, t0, &keys);
            let uvs = [
                [p00.x, p00.y],
                [p01.x, p01.y],
                [p11.x, p11.y],
                [p10.x, p10.y],
            ];
            push_smooth_quad(&mut gh_paint, [p00, p01, p11, p10], [n00, n01, n11, n10], uvs, [1.0; 4]);
        }
    }
    gh_paint.fill_missing();
    gh_paint.shade_smooth();
    body.append(&gh_paint, &Mat4::IDENTITY);

    let mut gh_glass = MeshData::default();
    let mut gasket_mesh = MeshData::default();
    {
        let pi = std::f32::consts::PI;
        let windows: [(f32, f32, f32, f32); 6] = [
            (-0.80, -0.24, 0.66, pi - 0.66),           // windshield
            (0.62, 1.36, 0.66, pi - 0.66),             // fastback rear glass
            (-0.68, -0.08, -0.05, 0.58),               // right front door
            (-0.01, 0.92, -0.05, 0.58),                // right rear quarter
            (-0.68, -0.08, pi - 0.58, pi + 0.05),      // left front door
            (-0.01, 0.92, pi - 0.58, pi + 0.05),       // left rear quarter
        ];
        let dz = 0.012f32;
        let dth = 0.020f32;
        for (z0, z1, th0, th1) in windows {
            // Dark smoked glass sits 3 mm proud of the paint shell but inside the 10 mm proud gasket frame,
            // reading as genuinely recessed glazing framed by crisp painted pillars.
            add_gh_patch(&mut gh_glass, &keys, z0, z1, th0, th1, 10, 10, 0.003, [1.0; 4]);
            let gasket_tint = [1.0, 1.0, 1.0, 1.0];
            add_gh_patch(&mut gasket_mesh, &keys, z0 - dz, z1 + dz, th0 - dth, th0 + dth, 10, 2, 0.010, gasket_tint);
            add_gh_patch(&mut gasket_mesh, &keys, z0 - dz, z1 + dz, th1 - dth, th1 + dth, 10, 2, 0.010, gasket_tint);
            add_gh_patch(&mut gasket_mesh, &keys, z0 - dz, z0 + dz, th0 + dth, th1 - dth, 2, 8, 0.010, gasket_tint);
            add_gh_patch(&mut gasket_mesh, &keys, z1 - dz, z1 + dz, th0 + dth, th1 - dth, 2, 8, 0.010, gasket_tint);
        }
        // Side mirror glass faces (same dark clearcoat glass material, facing rearward +Z).
        let mut gb = StaticMesh::default();
        for side in [-1.0f32, 1.0] {
            let mz = -0.56f32;
            let my = 0.930f32;
            let mount_x = car_side_x(mz, 0.860);
            gb.box_(Vec3::new(side * (mount_x + 0.090), my, mz + 0.052), Vec3::new(0.058, 0.021, 0.004), [1.0; 4]);
        }
        gb.finish();
        gh_glass.append(&gb.data, &Mat4::IDENTITY);
    }

    // 3) Wheels: rounded-shoulder tire, deep dark barrel, recessed gunmetal 5-Y-spoke rim, brake rotor & red caliper.
    let mut rubber_sm = StaticMesh::default();
    let mut alloy_sm = StaticMesh::default();
    let mut rotor_sm = StaticMesh::default();
    let mut housing_sm = StaticMesh::default();
    let tire_profile: [(f32, f32); 13] = [
        (0.238, -0.095),
        (0.255, -0.118),
        (0.292, -0.125),
        (0.324, -0.118),
        (0.340, -0.098),
        (0.346, -0.055),
        (0.346, 0.0),
        (0.346, 0.055),
        (0.340, 0.098),
        (0.324, 0.118),
        (0.292, 0.125),
        (0.255, 0.118),
        (0.238, 0.095),
    ];
    let axle_z = [-1.45f32, 1.45];
    for &zw in &axle_z {
        for side in [-1.0f32, 1.0] {
            let center = Vec3::new(side * 0.80, 0.345, zw);
            // Matte dark rubber tire with rounded shoulders.
            let tire = lathe_x_mesh(&tire_profile, 40, center, side, [1.0; 4]);
            rubber_sm.data.append(&tire, &Mat4::IDENTITY);
            // Deep dark inner rim barrel + backing disc deep behind the spokes.
            let barrel = prims::tube(0.242, 0.214, 0.175, 36, 0.004);
            housing_sm.append_tinted(
                &barrel,
                &Mat4::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), center + Vec3::new(side * 0.004, 0.0, 0.0)),
                [0.72, 0.75, 0.82, 1.0],
            );
            let back_disc = prims::cylinder(0.214, 0.018, 32, 0.0);
            housing_sm.append_tinted(
                &back_disc,
                &Mat4::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), center - Vec3::new(side * 0.078, 0.0, 0.0)),
                [0.40, 0.42, 0.46, 1.0],
            );
            // Brake rotor + red caliper tucked behind the spokes.
            let disc = prims::cylinder(0.186, 0.024, 36, 0.003);
            rotor_sm.append_tinted(
                &disc,
                &Mat4::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), center + Vec3::new(side * 0.018, 0.0, 0.0)),
                [0.88, 0.90, 0.95, 1.0],
            );
            let cal_a = 2.10f32;
            let cal_off = Vec3::new(side * 0.032, cal_a.cos() * 0.148, cal_a.sin() * 0.148);
            let cal_prim = beveled_box(Vec3::new(0.028, 0.055, 0.045), 0.010);
            rotor_sm.append_tinted(
                &cal_prim,
                &Mat4::from_rotation_translation(Quat::from_rotation_x(cal_a), center + cal_off),
                [1.85, 0.16, 0.10, 1.0],
            );
            // Recessed brushed gunmetal rim lip ring.
            let lip = prims::tube(0.252, 0.224, 0.028, 40, 0.006);
            let lip_tint = if side > 0.0 { [1.0, 1.0, 1.0, 1.0] } else { [1.0, 1.0, 1.0, 1.0] };
            alloy_sm.append_tinted(
                &lip,
                &Mat4::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), center + Vec3::new(side * 0.100, 0.0, 0.0)),
                lip_tint,
            );
            // 5 Y-spoke star recessed ~14 mm inside the rim lip.
            for k in 0..5 {
                let base_a = k as f32 * std::f32::consts::TAU / 5.0 + 0.31;
                add_spoke(&mut alloy_sm, center, side, base_a, 0.058, 0.145, 0.0, 0.0, 0.036, 0.086, 0.028, 0.008, [1.0; 4]);
                for branch in [-1.0f32, 1.0] {
                    add_spoke(
                        &mut alloy_sm,
                        center,
                        side,
                        base_a,
                        0.122,
                        0.226,
                        0.0,
                        branch * 0.038,
                        0.024,
                        0.086,
                        0.026,
                        0.007,
                        [1.0; 4],
                    );
                }
            }
            // Hub, centre cap and five lug nuts.
            let hub = prims::cylinder(0.064, 0.034, 20, 0.008);
            alloy_sm.append_tinted(
                &hub,
                &Mat4::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), center + Vec3::new(side * 0.088, 0.0, 0.0)),
                [0.95, 0.96, 1.0, 1.0],
            );
            let cap = prims::cylinder(0.030, 0.012, 16, 0.004);
            alloy_sm.append_tinted(
                &cap,
                &Mat4::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), center + Vec3::new(side * 0.108, 0.0, 0.0)),
                [0.45, 0.47, 0.52, 1.0],
            );
            let lug = prims::cylinder(0.010, 0.014, 8, 0.003);
            for k in 0..5 {
                let a = k as f32 * std::f32::consts::TAU / 5.0 + 0.31 + 0.4;
                let lp = center + Vec3::new(side * 0.108, a.cos() * 0.040, a.sin() * 0.040);
                alloy_sm.append_tinted(
                    &lug,
                    &Mat4::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), lp),
                    [0.55, 0.57, 0.60, 1.0],
                );
            }
            // Dark curved inner wheel-arch liner above the tire (no plates hanging below the body).
            add_wheel_arch_mesh(&mut housing_sm.data, center, [0.60, 0.63, 0.70, 1.0]);
        }
    }

    // 4) Dark trim: underbody tray, crisp lower rocker skirts, front fascia intakes/splitter, rear diffuser,
    //    recessed tail-light housing + bezel, license plate recess, exhaust bores, wheel-arch liners & gaskets.
    housing_sm.bevel(Vec3::new(0.0, 0.220, 0.0), Vec3::new(0.78, 0.015, 1.10), 0.010, [0.85, 0.88, 0.95, 1.0]);
    for side in [-1.0f32, 1.0] {
        // Crisp lower rocker skirt between the wheel arches.
        housing_sm.bevel(
            Vec3::new(side * 0.842, 0.300, 0.0),
            Vec3::new(0.030, 0.046, 0.94),
            0.012,
            [0.84, 0.87, 0.94, 1.0],
        );
        // Front corner intakes and lower splitter.
        housing_sm.bevel(Vec3::new(side * 0.590, 0.405, -2.292), Vec3::new(0.085, 0.050, 0.030), 0.014, [0.80, 0.83, 0.90, 1.0]);
        // Headlamp recessed smoked housings.
        housing_sm.bevel(Vec3::new(side * 0.520, 0.548, -2.292), Vec3::new(0.158, 0.040, 0.030), 0.012, [0.72, 0.75, 0.82, 1.0]);
        // Exhaust inner bores.
        let bore = prims::cylinder(0.034, 0.012, 16, 0.0);
        housing_sm.append_tinted(
            &bore,
            &Mat4::from_rotation_translation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), Vec3::new(side * 0.420, 0.295, 2.362)),
            [0.20, 0.21, 0.24, 1.0],
        );
    }
    housing_sm.bevel(Vec3::new(0.0, 0.368, -2.298), Vec3::new(0.380, 0.040, 0.018), 0.012, [0.72, 0.75, 0.82, 1.0]);
    // Full-width registered front grille slot.
    housing_sm.box_(Vec3::new(0.0, 0.368, -2.312), Vec3::new(0.330, 0.024, 0.006), [0.25, 0.26, 0.30, 1.0]);
    housing_sm.bevel(Vec3::new(0.0, 0.252, -2.220), Vec3::new(0.735, 0.022, 0.125), 0.012, [0.82, 0.85, 0.92, 1.0]);
    // Rear diffuser panel + vertical fins.
    housing_sm.bevel(Vec3::new(0.0, 0.292, 2.270), Vec3::new(0.560, 0.044, 0.095), 0.015, [0.80, 0.83, 0.90, 1.0]);
    for fx in [-0.34f32, -0.17, 0.0, 0.17, 0.34] {
        housing_sm.bevel(Vec3::new(fx, 0.282, 2.330), Vec3::new(0.011, 0.036, 0.045), 0.004, [0.62, 0.65, 0.72, 1.0]);
    }
    // Flush-recessed tail-light bar: dark smoked backing panel, protruding bezel rails, LED bar recessed inside.
    housing_sm.bevel(Vec3::new(0.0, 0.655, 2.3115), Vec3::new(0.690, 0.050, 0.0025), 0.004, [0.35, 0.37, 0.41, 1.0]);
    housing_sm.bevel(Vec3::new(0.0, 0.707, 2.318), Vec3::new(0.704, 0.008, 0.006), 0.003, [0.85, 0.88, 0.94, 1.0]);
    housing_sm.bevel(Vec3::new(0.0, 0.603, 2.318), Vec3::new(0.704, 0.009, 0.006), 0.003, [0.85, 0.88, 0.94, 1.0]);
    for side in [-1.0f32, 1.0] {
        housing_sm.bevel(Vec3::new(side * 0.697, 0.655, 2.318), Vec3::new(0.008, 0.054, 0.006), 0.003, [0.85, 0.88, 0.94, 1.0]);
    }
    // Recessed rear license plate frame.
    housing_sm.bevel(Vec3::new(0.0, 0.460, 2.314), Vec3::new(0.232, 0.076, 0.006), 0.008, [0.80, 0.83, 0.90, 1.0]);
    housing_sm.bevel(Vec3::new(0.0, 0.460, 2.310), Vec3::new(0.196, 0.056, 0.004), 0.006, [0.62, 0.65, 0.72, 1.0]);
    housing_sm.data.append(&gasket_mesh, &Mat4::IDENTITY);
    housing_sm.finish();

    // 5) Alloy mesh: wheels/rivets + exhaust tips + brushed aluminium license plate.
    for side in [-1.0f32, 1.0] {
        let tip = prims::cylinder(0.048, 0.130, 20, 0.008);
        alloy_sm.append_tinted(
            &tip,
            &Mat4::from_rotation_translation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), Vec3::new(side * 0.420, 0.295, 2.298)),
            [0.42, 0.44, 0.48, 1.0],
        );
    }
    alloy_sm.bevel(Vec3::new(0.0, 0.460, 2.318), Vec3::new(0.190, 0.050, 0.0025), 0.002, [0.52, 0.54, 0.58, 1.0]);
    alloy_sm.finish();

    rubber_sm.finish();
    rotor_sm.finish();

    // 6) Emissive LED bars (unlit paths): slim headlight DRL blades + recessed full-width crimson tail bar.
    let head_led = {
        let mut sm = StaticMesh::default();
        for side in [-1.0f32, 1.0] {
            sm.bevel(Vec3::new(side * 0.520, 0.548, -2.322), Vec3::new(0.126, 0.010, 0.004), 0.003, [1.0; 4]);
            sm.bevel(Vec3::new(side * 0.585, 0.526, -2.318), Vec3::new(0.050, 0.006, 0.004), 0.002, [1.0; 4]);
        }
        sm.finish();
        sm.data
    };
    let tail_led = {
        let mut sm = StaticMesh::default();
        // Recessed continuous light blade + slightly taller corner fins (7 mm behind the bezel front plane).
        sm.bevel(Vec3::new(0.0, 0.655, 2.315), Vec3::new(0.630, 0.010, 0.0016), 0.001, [1.0; 4]);
        for side in [-1.0f32, 1.0] {
            sm.bevel(Vec3::new(side * 0.622, 0.655, 2.315), Vec3::new(0.018, 0.022, 0.0016), 0.001, [1.0; 4]);
        }
        sm.finish();
        sm.data
    };

    (
        body,
        gh_glass,
        rubber_sm.data,
        alloy_sm.data,
        rotor_sm.data,
        housing_sm.data,
        head_led,
        tail_led,
    )
}

struct CarMeshIds {
    body: MeshId,
    glass: MeshId,
    rubber: MeshId,
    alloy: MeshId,
    rotor: MeshId,
    housing: MeshId,
    head_led: MeshId,
    tail_led: MeshId,
    tris: usize,
}

fn upload_car_meshes(renderer: &mut Renderer) -> CarMeshIds {
    let (body, glass, rubber, alloy, rotor, housing, head_led, tail_led) = build_car_meshes();
    let tris = body.triangle_count() + glass.triangle_count() + rubber.triangle_count() + alloy.triangle_count() + rotor.triangle_count() + housing.triangle_count() + head_led.triangle_count() + tail_led.triangle_count();
    let ids = CarMeshIds {
        body: renderer.upload_mesh(&body),
        glass: renderer.upload_mesh(&glass),
        rubber: renderer.upload_mesh(&rubber),
        alloy: renderer.upload_mesh(&alloy),
        rotor: renderer.upload_mesh(&rotor),
        housing: renderer.upload_mesh(&housing),
        head_led: renderer.upload_mesh(&head_led),
        tail_led: renderer.upload_mesh(&tail_led),
        tris,
    };
    eprintln!("[c3:car] sculpted coupe mesh: {} tris (body {} + glass {} + wheels/trim {})", tris, body.triangle_count(), glass.triangle_count(), tris - body.triangle_count() - glass.triangle_count());
    ids
}

fn push_car(scene: &mut Scene, ids: &CarMeshIds, paint: MaterialId, m: &Palette, base: Mat4, head_on: bool, tail_emissive: f32) {
    let mut push = |mesh: MeshId, mat: MaterialId, flags: InstanceFlags, emissive: f32| {
        let mut mi = MeshInstance::new(mesh, mat, base);
        mi.flags = flags;
        mi.emissive = emissive;
        scene.instances.push(mi);
    };
    push(ids.body, paint, InstanceFlags::CAST_SHADOW, 1.0);
    push(ids.glass, m.car_glass, InstanceFlags::NONE, 1.0);
    push(ids.rubber, m.rubber, InstanceFlags::CAST_SHADOW, 1.0);
    push(ids.alloy, m.alloy, InstanceFlags::CAST_SHADOW, 1.0);
    push(ids.rotor, m.rotor, InstanceFlags::CAST_SHADOW, 1.0);
    push(ids.housing, m.lamp_housing, InstanceFlags::CAST_SHADOW, 1.0);
    if head_on {
        push(ids.head_led, m.emit_head, InstanceFlags::UNLIT, 1.0);
    }
    push(ids.tail_led, m.emit_tail, InstanceFlags::UNLIT, tail_emissive);
    scene.tri_count += ids.tris;
}

// ------------------------------------------------------------------------------------------------
// Buildings: recessed shopfronts, real 3D interiors, shuttered bays, upper facades, roofs
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum WallKind {
    Brick,
    Concrete,
}

#[derive(Clone, Copy)]
enum ShopStyle {
    Ramen,
    Clinic,
    Electronics,
}

#[derive(Clone, Copy)]
enum GlassStyle {
    Lit,
    Cool,
    Dark,
}

#[derive(Clone, Copy)]
enum BayKind {
    OpenShop { style: ShopStyle, sign: Option<usize>, awning: bool },
    GlassShop { style: GlassStyle, sign: Option<usize>, awning: bool },
    Shutter { covered: f32, sign: Option<usize>, awning: bool, dim_interior: bool },
}

impl BayKind {
    fn sign_slot(&self) -> Option<usize> {
        match *self {
            BayKind::OpenShop { sign, .. } | BayKind::GlassShop { sign, .. } | BayKind::Shutter { sign, .. } => sign,
        }
    }
}

struct BayPlan {
    kind: BayKind,
    weight: f32,
}

fn open_shop(style: ShopStyle, sign: Option<usize>, awning: bool, weight: f32) -> BayPlan {
    BayPlan { kind: BayKind::OpenShop { style, sign, awning }, weight }
}
fn glass_shop(style: GlassStyle, sign: Option<usize>, awning: bool, weight: f32) -> BayPlan {
    BayPlan { kind: BayKind::GlassShop { style, sign, awning }, weight }
}
fn shutter(covered: f32, sign: Option<usize>, awning: bool, dim_interior: bool, weight: f32) -> BayPlan {
    BayPlan { kind: BayKind::Shutter { covered, sign, awning, dim_interior }, weight }
}

struct BldgSpec {
    tag: &'static str,
    side: f32,
    z0: f32,
    z1: f32,
    height: f32,
    wall: WallKind,
    floors: usize,
    fire_escape: bool,
    roof_unit: bool,
    bays: Vec<BayPlan>,
}

fn building_specs() -> Vec<BldgSpec> {
    vec![
        // ---------------- Left side (x = -8.8, facade faces +X) ----------------
        BldgSpec {
            tag: "L1",
            side: -1.0,
            z0: 12.0,
            z1: -2.0,
            height: 15.8,
            wall: WallKind::Brick,
            floors: 3,
            fire_escape: false,
            roof_unit: true,
            bays: vec![
                glass_shop(GlassStyle::Dark, Some(8), false, 1.05),
                shutter(0.52, None, false, false, 1.0),
                glass_shop(GlassStyle::Lit, Some(10), true, 1.0),
            ],
        },
        BldgSpec {
            tag: "L2",
            side: -1.0,
            z0: -2.0,
            z1: -16.0,
            height: 18.6,
            wall: WallKind::Concrete,
            floors: 4,
            fire_escape: true,
            roof_unit: true,
            bays: vec![
                open_shop(ShopStyle::Ramen, Some(1), true, 1.5),
                shutter(0.50, None, false, true, 1.0),
                glass_shop(GlassStyle::Dark, Some(14), true, 0.9),
            ],
        },
        BldgSpec {
            tag: "L3",
            side: -1.0,
            z0: -16.0,
            z1: -31.0,
            height: 13.6,
            wall: WallKind::Brick,
            floors: 3,
            fire_escape: true,
            roof_unit: false,
            bays: vec![
                open_shop(ShopStyle::Electronics, Some(5), true, 1.1),
                shutter(0.96, None, false, false, 1.0),
                glass_shop(GlassStyle::Cool, Some(13), false, 0.9),
            ],
        },
        BldgSpec {
            tag: "L4",
            side: -1.0,
            z0: -31.0,
            z1: -43.9,
            height: 20.0,
            wall: WallKind::Concrete,
            floors: 5,
            fire_escape: false,
            roof_unit: true,
            bays: vec![
                shutter(0.55, Some(11), true, true, 1.0),
                glass_shop(GlassStyle::Lit, Some(3), false, 1.0),
                glass_shop(GlassStyle::Dark, None, false, 1.0),
            ],
        },
        BldgSpec {
            tag: "L5",
            side: -1.0,
            z0: -48.1,
            z1: -60.0,
            height: 16.4,
            wall: WallKind::Brick,
            floors: 4,
            fire_escape: true,
            roof_unit: false,
            bays: vec![
                glass_shop(GlassStyle::Lit, Some(14), true, 1.0),
                shutter(0.98, None, false, false, 1.1),
                glass_shop(GlassStyle::Dark, None, false, 0.9),
            ],
        },
        BldgSpec {
            tag: "L6",
            side: -1.0,
            z0: -60.0,
            z1: -73.0,
            height: 21.8,
            wall: WallKind::Concrete,
            floors: 5,
            fire_escape: false,
            roof_unit: true,
            bays: vec![
                glass_shop(GlassStyle::Cool, Some(4), false, 1.0),
                shutter(0.45, None, false, true, 1.0),
                glass_shop(GlassStyle::Dark, Some(7), false, 1.0),
            ],
        },
        // ---------------- Right side (x = +8.8, facade faces -X) ----------------
        BldgSpec {
            tag: "R1",
            side: 1.0,
            z0: 12.0,
            z1: -3.0,
            height: 17.4,
            wall: WallKind::Brick,
            floors: 4,
            fire_escape: true,
            roof_unit: true,
            bays: vec![
                open_shop(ShopStyle::Clinic, Some(2), true, 1.1),
                glass_shop(GlassStyle::Dark, Some(12), true, 1.0),
                shutter(0.98, None, false, false, 0.9),
            ],
        },
        BldgSpec {
            tag: "R2",
            side: 1.0,
            z0: -3.0,
            z1: -18.0,
            height: 15.4,
            wall: WallKind::Concrete,
            floors: 4,
            fire_escape: false,
            roof_unit: true,
            bays: vec![
                glass_shop(GlassStyle::Dark, Some(7), true, 1.0),
                shutter(0.50, Some(11), true, true, 1.0),
                glass_shop(GlassStyle::Cool, None, false, 0.9),
            ],
        },
        BldgSpec {
            tag: "R4",
            side: 1.0,
            z0: -22.8,
            z1: -43.9,
            height: 17.8,
            wall: WallKind::Brick,
            floors: 4,
            fire_escape: true,
            roof_unit: false,
            bays: vec![
                glass_shop(GlassStyle::Lit, Some(0), false, 1.0),
                shutter(0.50, Some(6), false, true, 1.0),
                glass_shop(GlassStyle::Dark, None, false, 0.9),
                shutter(0.96, None, false, false, 0.9),
            ],
        },
        BldgSpec {
            tag: "R5",
            side: 1.0,
            z0: -48.1,
            z1: -60.5,
            height: 20.6,
            wall: WallKind::Concrete,
            floors: 5,
            fire_escape: true,
            roof_unit: true,
            bays: vec![
                open_shop(ShopStyle::Electronics, Some(3), true, 1.1),
                shutter(0.97, None, false, false, 1.0),
                glass_shop(GlassStyle::Lit, Some(5), false, 0.9),
            ],
        },
        BldgSpec {
            tag: "R6",
            side: 1.0,
            z0: -60.5,
            z1: -73.0,
            height: 14.6,
            wall: WallKind::Brick,
            floors: 3,
            fire_escape: true,
            roof_unit: false,
            bays: vec![
                shutter(0.48, Some(11), false, true, 1.0),
                glass_shop(GlassStyle::Dark, Some(14), false, 1.0),
                glass_shop(GlassStyle::Cool, None, false, 0.8),
            ],
        },
    ]
}

struct BayInfo {
    bldg: usize,
    side: f32,
    kind: BayKind,
    center: f32,
    pier_before: f32,
    pier_after: f32,
}

fn add_awning(scene: &mut Scene, meshes: &mut StaticMeshSet, side: f32, z_hi: f32, z_lo: f32, width: f32, add_shelter_box: bool) {
    let zc = (z_hi + z_lo) * 0.5;
    let depth = 1.42f32;
    let cx = side * (8.8 - depth * 0.5 + 0.04);
    let rot = Quat::from_rotation_z(side * 0.085);
    let tint = [0.64, 0.68, 0.76, 1.0];
    meshes.steel_dark.bevel_xf(Vec3::new(cx, 3.36, zc), Vec3::new(depth * 0.5, 0.045, width * 0.47), 0.025, rot, tint);
    let front_x = side * (8.8 - depth + 0.03);
    meshes.steel_dark.bevel(Vec3::new(front_x, 3.295, zc), Vec3::new(0.055, 0.085, width * 0.47), 0.018, [0.52, 0.56, 0.64, 1.0]);
    // Corrugation ribs along the canopy underside.
    let ribs = ((width * 0.9) / 0.38).round().max(2.0) as usize;
    for r in 0..ribs {
        let z = zc - width * 0.44 + width * 0.88 * (r as f32 + 0.5) / ribs as f32;
        meshes.steel_dark.box_(Vec3::new(side * (8.8 - depth * 0.5), 3.30, z), Vec3::new(depth * 0.44, 0.018, 0.022), [0.72, 0.76, 0.84, 1.0]);
    }
    for zoff in [-width * 0.36, width * 0.36] {
        let z = zc + zoff;
        let wall_anchor = Vec3::new(side * 8.78, 4.12, z);
        let front_tip = Vec3::new(side * (8.8 - depth + 0.12), 3.46, z);
        add_rod(&mut meshes.steel_dark, wall_anchor, front_tip, 0.022, [0.62, 0.66, 0.74, 1.0]);
        let low = Vec3::new(side * 8.78, 3.04, z);
        let mid = Vec3::new(side * (8.8 - depth * 0.55), 3.32, z);
        add_rod(&mut meshes.steel_dark, low, mid, 0.020, [0.58, 0.62, 0.70, 1.0]);
    }
    if add_shelter_box {
        // Keep only the recessed shop interior sheltered/dry so the adjacent sidewalk pavers stay uniformly wet
        // (extending the box past the facade plane left a dry bright square on the pavers).
        let (xa, xb) = ((side * 9.431).min(side * 13.85), (side * 9.431).max(side * 13.85));
        scene.add_shelter(Vec3::new(xa, 0.14, z_lo.min(z_hi) - 0.05), Vec3::new(xb, 3.72, z_lo.max(z_hi) + 0.05));
    }
}

fn add_shop_interior(scene: &mut Scene, meshes: &mut StaticMeshSet, side: f32, z_hi: f32, z_lo: f32, style: ShopStyle, hero: bool) {
    let zc = (z_hi + z_lo) * 0.5;
    let width = z_hi - z_lo;
    let x_recess = side * 9.43;
    let x_back = side * 13.72;
    let floor_y = SIDEWALK_Y;
    let ceil_y = 3.20;
    // Dark moody tiled/metal interior palette (never blows out to a bright beige cave).
    let warm_wall = [0.085, 0.080, 0.075, 1.0];
    let cool_wall = [0.085, 0.100, 0.115, 1.0];
    let floor_tint = [0.070, 0.066, 0.062, 1.0];
    let ceil_tint = if matches!(style, ShopStyle::Clinic) { [0.045, 0.052, 0.060, 1.0] } else { [0.040, 0.036, 0.032, 1.0] };
    let tile_base = if matches!(style, ShopStyle::Clinic) { [0.15, 0.18, 0.21, 1.0] } else { [0.14, 0.125, 0.105, 1.0] };

    // Floor, ceiling, back and side walls.
    add_ground_quad(&mut meshes.concrete.data, x_recess, x_back, z_lo + 0.02, z_hi - 0.02, floor_y, floor_tint);
    push_quad(
        &mut meshes.concrete.data,
        [Vec3::new(x_recess, ceil_y, z_lo), Vec3::new(x_recess, ceil_y, z_hi), Vec3::new(x_back, ceil_y, z_hi), Vec3::new(x_back, ceil_y, z_lo)],
        Vec3::NEG_Y,
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        ceil_tint,
    );
    let wall_tint = if matches!(style, ShopStyle::Clinic) { cool_wall } else { warm_wall };
    let hh = (ceil_y - floor_y) * 0.5;
    meshes.concrete.box_(Vec3::new(side * 13.78, floor_y + hh, zc), Vec3::new(0.08, hh, width * 0.5), wall_tint);
    meshes.concrete.box_(Vec3::new(side * (9.43 + 13.78) * 0.5, floor_y + hh, z_hi - 0.06), Vec3::new(2.15, hh, 0.06), wall_tint);
    meshes.concrete.box_(Vec3::new(side * (9.43 + 13.78) * 0.5, floor_y + hh, z_lo + 0.06), Vec3::new(2.15, hh, 0.06), wall_tint);
    // Interior back wall: dark metal wainscot + grid of moody ceramic/metal tiles above it.
    {
        let x_inner = 13.70f32;
        meshes.steel_dark.bevel(
            Vec3::new(side * (x_inner - 0.022), floor_y + 0.52, zc),
            Vec3::new(0.018, 0.50, width * 0.44),
            0.012,
            [0.48, 0.51, 0.57, 1.0],
        );
        let cols = 7usize;
        let rows = 3usize;
        let tile_zone_y0 = floor_y + 1.06;
        let tile_zone_y1 = ceil_y - 0.14;
        let tile_w = (width * 0.88) / cols as f32;
        let tile_h = (tile_zone_y1 - tile_zone_y0) / rows as f32;
        for r in 0..rows {
            for c in 0..cols {
                let tz = zc - width * 0.44 + tile_w * (c as f32 + 0.5);
                let ty = tile_zone_y0 + tile_h * (r as f32 + 0.5);
                let v = 0.84 + 0.26 * hash01((r as u32 * 53 + c as u32 * 19 + (zc.abs() * 100.0) as u32) ^ 0x7b1d);
                meshes.concrete.bevel(
                    Vec3::new(side * (x_inner - 0.012), ty, tz),
                    Vec3::new(0.012, tile_h * 0.455, tile_w * 0.455),
                    0.006,
                    [tile_base[0] * v, tile_base[1] * v, tile_base[2] * v, 1.0],
                );
            }
        }
        // Both flank walls: dark metal wainscot + tile grid so oblique views into the shop never expose
        // a giant bright beige slab.
        let side_zone_y0 = floor_y + 1.06;
        let side_zone_y1 = ceil_y - 0.14;
        let s_cols = 4usize;
        let s_rows = 2usize;
        let sx0 = 9.56f32;
        let sx1 = 13.62f32;
        let sw = (sx1 - sx0) / s_cols as f32;
        let sh = (side_zone_y1 - side_zone_y0) / s_rows as f32;
        for zf in [z_hi - 0.132, z_lo + 0.132] {
            let into = if zf > zc { -1.0f32 } else { 1.0f32 };
            meshes.steel_dark.bevel(
                Vec3::new(side * (sx0 + sx1) * 0.5, floor_y + 0.52, zf),
                Vec3::new((sx1 - sx0) * 0.5, 0.50, 0.012),
                0.010,
                [0.46, 0.49, 0.55, 1.0],
            );
            for r in 0..s_rows {
                for c in 0..s_cols {
                    let xc = side * (sx0 + sw * (c as f32 + 0.5));
                    let ty = side_zone_y0 + sh * (r as f32 + 0.5);
                    let v = 0.82 + 0.28 * hash01((r as u32 * 37 + c as u32 * 29 + (zf.abs() * 100.0) as u32) ^ 0x3c4b);
                    meshes.concrete.bevel(
                        Vec3::new(xc, ty, zf),
                        Vec3::new(sw * 0.455, sh * 0.455, 0.010),
                        0.006,
                        [tile_base[0] * v, tile_base[1] * v, tile_base[2] * v, 1.0],
                    );
                }
            }
            // Small framed glowing menu panel on each flank wall (visible inside the open ramen shop in shot 4).
            let mx = side * 10.85f32;
            let my = 1.92f32;
            let fz = zf + into * 0.040;
            let pz = zf + into * 0.078;
            meshes.steel_dark.bevel(Vec3::new(mx, my, fz), Vec3::new(0.40, 0.22, 0.032), 0.012, [0.50, 0.53, 0.59, 1.0]);
            meshes.lamp_housing.box_(Vec3::new(mx, my, pz - into * 0.004), Vec3::new(0.36, 0.18, 0.010), [1.0; 4]);
            if matches!(style, ShopStyle::Clinic) {
                meshes.emit_cool.box_(Vec3::new(mx, my, pz), Vec3::new(0.34, 0.16, 0.004), [0.50, 0.78, 0.78, 1.0]);
                for r in 0..3 {
                    let ly = my + 0.085 - r as f32 * 0.080;
                    let hx = 0.26 - 0.05 * r as f32;
                    meshes.emit_cool.box_(Vec3::new(mx, ly, pz + into * 0.004), Vec3::new(hx, 0.015, 0.003), [0.68, 1.0, 0.90, 1.0]);
                }
            } else {
                meshes.emit_warm_dim.box_(Vec3::new(mx, my, pz), Vec3::new(0.34, 0.16, 0.004), [0.88, 0.76, 0.56, 1.0]);
                for r in 0..3 {
                    let ly = my + 0.085 - r as f32 * 0.080;
                    let hx = 0.26 - 0.05 * r as f32;
                    meshes.emit_warm.box_(Vec3::new(mx, ly, pz + into * 0.004), Vec3::new(hx, 0.015, 0.003), [1.0, 0.84, 0.58, 1.0]);
                }
            }
        }
    }
    // Header beam over the opening + steel jambs.
    meshes.steel_dark.box_(Vec3::new(side * 9.46, 3.275, zc), Vec3::new(0.09, 0.075, width * 0.5), [0.62, 0.66, 0.74, 1.0]);
    for zj in [z_hi - 0.05, z_lo + 0.05] {
        meshes.steel_dark.box_(Vec3::new(side * 9.45, 1.72, zj), Vec3::new(0.045, 1.50, 0.035), [0.62, 0.66, 0.74, 1.0]);
    }
    // Physical clearcoat glass flanking the wide open shop opening.
    for zc_glass in [z_hi - 0.35, z_lo + 0.35] {
        add_wall_quad_x(&mut meshes.glass_dark.data, side * 9.425, -side, 1.72, zc_glass, 0.56, 2.96, [0.0, 0.0, 1.0, 1.0], false, [1.0; 4]);
        meshes.steel_dark.box_(Vec3::new(side * 9.42, floor_y + 0.06, zc_glass), Vec3::new(0.045, 0.05, 0.32), [0.60, 0.64, 0.72, 1.0]);
        meshes.steel_dark.box_(Vec3::new(side * 9.42, 3.20, zc_glass), Vec3::new(0.045, 0.045, 0.32), [0.60, 0.64, 0.72, 1.0]);
    }

    // Counter (dark wood base + beveled top).
    let counter_w = width * 0.56;
    if !matches!(style, ShopStyle::Electronics) {
        meshes.wood.box_(Vec3::new(side * 10.42, floor_y + 0.48, zc), Vec3::new(0.30, 0.48, counter_w * 0.5), [0.9, 0.88, 0.86, 1.0]);
        meshes.wood.bevel(Vec3::new(side * 10.42, floor_y + 0.985, zc), Vec3::new(0.38, 0.035, counter_w * 0.5 + 0.06), 0.02, [1.18, 1.12, 1.04, 1.0]);
        // Front toe-kick panel.
        meshes.steel_dark.box_(Vec3::new(side * 10.12, floor_y + 0.09, zc), Vec3::new(0.03, 0.07, counter_w * 0.48), [0.5, 0.52, 0.58, 1.0]);
    } else {
        // Electronics shop: display benches + monitor risers.
        meshes.wood.box_(Vec3::new(side * 10.55, floor_y + 0.42, zc), Vec3::new(0.42, 0.028, width * 0.34), [1.05, 1.0, 0.92, 1.0]);
        meshes.steel_dark.box_(Vec3::new(side * 10.55, floor_y + 0.20, zc), Vec3::new(0.36, 0.20, width * 0.30), [0.5, 0.52, 0.58, 1.0]);
        for k in 0..4 {
            let z = zc - width * 0.24 + width * 0.16 * k as f32;
            meshes.lamp_housing.bevel(Vec3::new(side * 10.72, floor_y + 0.78, z), Vec3::new(0.03, 0.18, 0.24), 0.015, [1.0; 4]);
            meshes.emit_cool.box_(Vec3::new(side * 10.68, floor_y + 0.78, z), Vec3::new(0.008, 0.145, 0.205), [0.72, 0.95, 1.0, 1.0]);
        }
    }

    // Bar stools in front of the counter.
    if !matches!(style, ShopStyle::Electronics) {
        let n_stools = 4usize;
        for k in 0..n_stools {
            let z = zc - counter_w * 0.36 + counter_w * 0.72 * k as f32 / (n_stools - 1) as f32;
            let sx = side * 9.93;
            meshes.alloy.cylinder(Vec3::new(sx, floor_y + 0.70, z), 0.16, 0.055, 18, Quat::IDENTITY, [0.92, 0.94, 0.98, 1.0]);
            meshes.steel_dark.cylinder(Vec3::new(sx, floor_y + 0.36, z), 0.027, 0.66, 10, Quat::IDENTITY, [0.9, 0.92, 0.96, 1.0]);
            meshes.steel_dark.cylinder(Vec3::new(sx, floor_y + 0.02, z), 0.15, 0.03, 18, Quat::IDENTITY, [0.8, 0.82, 0.88, 1.0]);
        }
        // Counter dressing: stacked lacquer bowls, bottles, small jars under the pendant light pools.
        let top_y = floor_y + 1.02;
        let n_bowl = 4usize;
        for k in 0..n_bowl {
            let z = zc - counter_w * 0.34 + counter_w * 0.68 * ((k as f32 + 0.35) / n_bowl as f32);
            meshes.wood.cylinder(Vec3::new(side * 10.18, top_y + 0.032, z), 0.065, 0.055, 14, Quat::IDENTITY, [0.85, 0.42, 0.25, 1.0]);
            meshes.wood.cylinder(Vec3::new(side * 10.18, top_y + 0.062, z), 0.050, 0.008, 14, Quat::IDENTITY, [0.42, 0.20, 0.11, 1.0]);
        }
        for k in 0..5usize {
            let z = zc - counter_w * 0.30 + counter_w * 0.60 * ((k as f32 + 0.5) / 5.0);
            meshes.glass_dark.cylinder(Vec3::new(side * 10.68, top_y + 0.105, z), 0.026, 0.21, 10, Quat::IDENTITY, [0.55, 0.82, 0.66, 1.0]);
        }
    }

    // Back wall shelves and product silhouettes.
    for (si, sy) in [1.28f32, 1.88, 2.48].iter().enumerate() {
        meshes.wood.box_(Vec3::new(side * 13.56, *sy, zc), Vec3::new(0.17, 0.025, width * 0.37), [0.95, 0.88, 0.80, 1.0]);
        let n_items = (width * 1.8) as usize;
        for k in 0..n_items {
            let t = (k as f32 + 0.5) / n_items as f32;
            let z = zc - width * 0.34 + width * 0.68 * t;
            let h = 0.10 + 0.18 * hash01((si as u32 * 97 + k as u32 * 13 + (zc.abs() * 100.0) as u32) ^ 0x51a7);
            let witem = 0.055 + 0.035 * hash01((k as u32 + si as u32 * 31) ^ 0x9e37);
            let col = 0.55 + 0.35 * hash01((k as u32 * 7 + si as u32 * 53) ^ 0x7f4a);
            if matches!(style, ShopStyle::Electronics) && (k + si) % 3 == 0 {
                meshes.lamp_housing.box_(Vec3::new(side * 13.48, *sy + 0.13, z), Vec3::new(0.04, 0.11, witem * 2.2), [1.0; 4]);
                let target = if (k + si) % 2 == 0 { &mut meshes.emit_cool } else { &mut meshes.emit_warm_dim };
                target.box_(Vec3::new(side * 13.44, *sy + 0.13, z), Vec3::new(0.006, 0.085, witem * 1.9), [col, col, col, 1.0]);
            } else {
                meshes.wood.box_(Vec3::new(side * 13.53, *sy + 0.025 + h * 0.5, z), Vec3::new(0.055, h * 0.5, witem), [col, col * 0.92, col * 0.84, 1.0]);
            }
        }
    }

    // Ceiling light bars + pendant fixtures (emissive unlit, warm tungsten / clinic green-cool).
    let (late, light_mat, pendants) = match style {
        ShopStyle::Ramen => (false, 0u8, true),
        ShopStyle::Clinic => (true, 1u8, false),
        ShopStyle::Electronics => (false, 0u8, false),
    };
    let _ = late;
    for (bi, bx) in [10.2f32, 11.8].iter().enumerate() {
        let bar = Vec3::new(side * *bx, ceil_y - 0.055, zc);
        match light_mat {
            1 => meshes.emit_cool.box_(bar, Vec3::new(0.055, 0.022, width * (if bi == 0 { 0.28 } else { 0.24 })), [0.72, 1.0, 0.86, 1.0]),
            _ => meshes.emit_warm.box_(bar, Vec3::new(0.055, 0.022, width * (if bi == 0 { 0.28 } else { 0.24 })), [1.0, 0.92, 0.80, 1.0]),
        }
    }
    if pendants {
        for k in 0..4 {
            let z = zc - width * 0.24 + width * 0.16 * k as f32;
            meshes.steel_dark.cylinder(Vec3::new(side * 10.05, 2.85, z), 0.012, 0.52, 6, Quat::IDENTITY, [0.5, 0.52, 0.56, 1.0]);
            meshes.steel_dark.cylinder(Vec3::new(side * 10.05, 2.66, z), 0.11, 0.10, 14, Quat::IDENTITY, [0.35, 0.36, 0.40, 1.0]);
            meshes.emit_warm.box_(Vec3::new(side * 10.05, 2.585, z), Vec3::new(0.05, 0.02, 0.05), [1.0, 0.86, 0.66, 1.0]);
        }
    }
    // Framed glowing menu board hanging over the counter on slim steel chains.
    if !matches!(style, ShopStyle::Electronics) {
        let frame_hz = (width * 0.22).clamp(0.55, 0.95);
        let board_y = 2.68f32;
        meshes.steel_dark.bevel(Vec3::new(side * 10.56, board_y, zc), Vec3::new(0.040, 0.235, frame_hz), 0.015, [0.78, 0.82, 0.90, 1.0]);
        meshes.lamp_housing.box_(Vec3::new(side * 10.522, board_y, zc), Vec3::new(0.010, 0.195, frame_hz - 0.035), [1.0; 4]);
        for zj in [zc - frame_hz * 0.78, zc + frame_hz * 0.78] {
            add_cylinder_between(&mut meshes.steel_dark, Vec3::new(side * 10.56, ceil_y, zj), Vec3::new(side * 10.56, board_y + 0.225, zj), 0.010, 6, [0.55, 0.58, 0.65, 1.0]);
        }
        if matches!(style, ShopStyle::Clinic) {
            meshes.emit_cool.box_(Vec3::new(side * 10.510, board_y, zc), Vec3::new(0.005, 0.175, frame_hz - 0.06), [0.55, 0.88, 0.82, 1.0]);
            for r in 0..4 {
                let ly = board_y + 0.115 - r as f32 * 0.075;
                let hz = frame_hz * (0.62 - 0.08 * r as f32);
                meshes.emit_cool.box_(Vec3::new(side * 10.503, ly, zc), Vec3::new(0.004, 0.014, hz), [0.7, 1.0, 0.90, 1.0]);
            }
        } else {
            meshes.emit_warm_dim.box_(Vec3::new(side * 10.510, board_y, zc), Vec3::new(0.005, 0.175, frame_hz - 0.06), [0.90, 0.78, 0.58, 1.0]);
            for r in 0..4 {
                let ly = board_y + 0.115 - r as f32 * 0.075;
                let hz = frame_hz * (0.62 - 0.07 * r as f32);
                meshes.emit_warm.box_(Vec3::new(side * 10.503, ly, zc), Vec3::new(0.004, 0.014, hz), [1.0, 0.84, 0.58, 1.0]);
            }
        }
    }
    // Style-specific set dressing.
    match style {
        ShopStyle::Ramen => {
            for (k, zoff) in [-0.55f32, 0.0, 0.55].iter().enumerate() {
                let z = zc + zoff * (counter_w / 2.0).max(0.8) * 0.8;
                meshes.alloy.cylinder(Vec3::new(side * 10.40, floor_y + 1.18, z), 0.16, 0.30, 18, Quat::IDENTITY, [0.7, 0.72, 0.76, 1.0]);
                if k == 1 {
                    meshes.emit_warm_dim.cylinder(Vec3::new(side * 10.40, floor_y + 1.35, z), 0.145, 0.02, 16, Quat::IDENTITY, [1.0, 0.8, 0.55, 1.0]);
                }
            }
            // Noren curtain strips across the upper opening edge (dark indigo-dyed cloth).
            for k in 0..7 {
                let z = zc - width * 0.38 + width * 0.76 * (k as f32 + 0.5) / 7.0;
                meshes.wood.box_(Vec3::new(side * 9.50, 2.86, z), Vec3::new(0.02, 0.34, width * 0.046), [0.16, 0.075, 0.085, 1.0]);
            }
        }
        ShopStyle::Clinic => {
            // Glowing green pharmacy cross on the back wall.
            meshes.emit_cool.box_(Vec3::new(side * 13.68, 2.45, zc), Vec3::new(0.02, 0.30, 0.085), [0.35, 1.0, 0.62, 1.0]);
            meshes.emit_cool.box_(Vec3::new(side * 13.68, 2.45, zc), Vec3::new(0.02, 0.085, 0.30), [0.35, 1.0, 0.62, 1.0]);
            // Waiting chairs / bench silhouettes inside.
            for k in 0..3 {
                let z = zc - width * 0.28 + width * 0.28 * k as f32;
                meshes.steel_dark.box_(Vec3::new(side * 12.7, floor_y + 0.24, z), Vec3::new(0.20, 0.03, 0.22), [0.7, 0.85, 0.82, 1.0]);
                meshes.steel_dark.box_(Vec3::new(side * 12.88, floor_y + 0.44, z), Vec3::new(0.03, 0.22, 0.22), [0.7, 0.85, 0.82, 1.0]);
            }
        }
        ShopStyle::Electronics => {
            // Wall TV / glowing panel above shelves.
            meshes.lamp_housing.bevel(Vec3::new(side * 13.62, 2.95, zc), Vec3::new(0.03, 0.20, width * 0.18), 0.012, [1.0; 4]);
            meshes.emit_cool.box_(Vec3::new(side * 13.58, 2.95, zc), Vec3::new(0.008, 0.16, width * 0.16), [0.55, 0.9, 1.0, 1.0]);
        }
    }

    // Low moody interior fill + pooled warm/cool pendant lights over the counter.
    let (col, inten) = match style {
        ShopStyle::Clinic => ([0.58, 1.0, 0.84], if hero { 0.38 } else { 0.26 }),
        _ => ([1.0, 0.74, 0.42], if hero { 0.30 } else { 0.22 }),
    };
    scene.add_light(Light::point(Vec3::new(side * 11.8, 2.55, zc), col, inten, if hero { 8.8 } else { 7.8 }));
    if pendants {
        for zoff in [-0.10f32, 0.10] {
            let pz = zc + width * zoff;
            scene.add_light(Light::point(Vec3::new(side * 10.05, 2.40, pz), [1.0, 0.70, 0.40], if hero { 0.55 } else { 0.42 }, 4.2));
        }
    }
}

fn add_shallow_interior(meshes: &mut StaticMeshSet, z_hi: f32, z_lo: f32, side: f32, warm: bool) {
    let zc = (z_hi + z_lo) * 0.5;
    let width = z_hi - z_lo;
    let floor_y = SIDEWALK_Y;
    let ceil_y = 3.20;
    let x_back = 12.5f32;
    // Dark moody concrete/tile/metal bay shell (never a bright beige cave behind half-open shutters).
    let wall_tint = if warm { [0.035, 0.033, 0.030, 1.0] } else { [0.032, 0.037, 0.044, 1.0] };
    let tile_base = if warm { [0.055, 0.049, 0.041, 1.0] } else { [0.046, 0.055, 0.067, 1.0] };
    add_ground_quad(&mut meshes.concrete.data, side * 9.43, side * x_back, z_lo + 0.02, z_hi - 0.02, floor_y, [0.040, 0.038, 0.036, 1.0]);
    meshes.concrete.box_(Vec3::new(side * 12.56, floor_y + 1.52, zc), Vec3::new(0.08, 1.52, width * 0.5), wall_tint);
    let mut sm = StaticMesh::default();
    sm.box_(Vec3::new(side * 10.98, floor_y + 1.52, z_hi - 0.06), Vec3::new(1.52, 1.52, 0.06), wall_tint);
    sm.box_(Vec3::new(side * 10.98, floor_y + 1.52, z_lo + 0.06), Vec3::new(1.52, 1.52, 0.06), wall_tint);
    sm.finish();
    meshes.concrete.data.append(&sm.data, &Mat4::IDENTITY);
    push_quad(
        &mut meshes.concrete.data,
        [Vec3::new(side * 9.43, ceil_y, z_lo), Vec3::new(side * 9.43, ceil_y, z_hi), Vec3::new(side * x_back, ceil_y, z_hi), Vec3::new(side * x_back, ceil_y, z_lo)],
        Vec3::NEG_Y,
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        [0.028, 0.030, 0.034, 1.0],
    );
    // Interior back wall dressing: dark metal wainscot, moody tile panel grid, ceiling rafters.
    {
        let x_inner = 12.48f32;
        meshes.steel_dark.bevel(
            Vec3::new(side * (x_inner - 0.022), floor_y + 0.50, zc),
            Vec3::new(0.018, 0.48, width * 0.45),
            0.012,
            [0.48, 0.51, 0.57, 1.0],
        );
        let cols = 5usize;
        let rows = 2usize;
        let y0 = floor_y + 1.02;
        let y1 = ceil_y - 0.18;
        let tile_w = (width * 0.86) / cols as f32;
        let tile_h = (y1 - y0) / rows as f32;
        for r in 0..rows {
            for c in 0..cols {
                let tz = zc - width * 0.43 + tile_w * (c as f32 + 0.5);
                let ty = y0 + tile_h * (r as f32 + 0.5);
                let v = 0.84 + 0.26 * hash01((r as u32 * 41 + c as u32 * 23 + (zc.abs() * 100.0) as u32) ^ 0x5d2f);
                meshes.concrete.bevel(
                    Vec3::new(side * (x_inner - 0.012), ty, tz),
                    Vec3::new(0.012, tile_h * 0.455, tile_w * 0.455),
                    0.006,
                    [tile_base[0] * v, tile_base[1] * v, tile_base[2] * v, 1.0],
                );
            }
        }
        // Flank walls: dark metal wainscot + tile panels (these oblique faces are prominent through shutters).
        let sx0 = 9.56f32;
        let sx1 = 12.28f32;
        let s_cols = 4usize;
        let s_rows = 2usize;
        let sw = (sx1 - sx0) / s_cols as f32;
        let sh = (y1 - y0) / s_rows as f32;
        for zf in [z_hi - 0.132, z_lo + 0.132] {
            meshes.steel_dark.bevel(
                Vec3::new(side * (sx0 + sx1) * 0.5, floor_y + 0.50, zf),
                Vec3::new((sx1 - sx0) * 0.5, 0.48, 0.012),
                0.010,
                [0.46, 0.49, 0.55, 1.0],
            );
            for r in 0..s_rows {
                for c in 0..s_cols {
                    let xc = side * (sx0 + sw * (c as f32 + 0.5));
                    let ty = y0 + sh * (r as f32 + 0.5);
                    let v = 0.82 + 0.28 * hash01((r as u32 * 31 + c as u32 * 17 + (zf.abs() * 100.0) as u32) ^ 0x2a6d);
                    meshes.concrete.bevel(
                        Vec3::new(xc, ty, zf),
                        Vec3::new(sw * 0.455, sh * 0.455, 0.010),
                        0.006,
                        [tile_base[0] * v, tile_base[1] * v, tile_base[2] * v, 1.0],
                    );
                }
            }
        }
        for bx in [10.0f32, 10.9, 11.8] {
            meshes.steel_dark.box_(Vec3::new(side * bx, ceil_y - 0.07, zc), Vec3::new(0.045, 0.065, width * 0.46), [0.62, 0.65, 0.72, 1.0]);
        }
        // Framed glowing interior menu/service sign on the back wall.
        let pz = zc + width * 0.18;
        let py = 2.30f32;
        let panel_hz = (width * 0.24).clamp(0.42, 0.72);
        meshes.steel_dark.bevel(Vec3::new(side * (x_inner - 0.045), py, pz), Vec3::new(0.028, 0.22, panel_hz + 0.035), 0.012, [0.88, 0.90, 0.96, 1.0]);
        if warm {
            meshes.emit_warm_dim.box_(Vec3::new(side * (x_inner - 0.080), py, pz), Vec3::new(0.005, 0.17, panel_hz), [0.90, 0.78, 0.58, 1.0]);
            for r in 0..3 {
                let ly = py + 0.09 - r as f32 * 0.085;
                let hz = panel_hz * (0.66 - 0.10 * r as f32);
                meshes.emit_warm.box_(Vec3::new(side * (x_inner - 0.088), ly, pz), Vec3::new(0.004, 0.013, hz), [1.0, 0.84, 0.58, 1.0]);
            }
        } else {
            meshes.emit_cool.box_(Vec3::new(side * (x_inner - 0.080), py, pz), Vec3::new(0.005, 0.17, panel_hz), [0.52, 0.78, 0.82, 1.0]);
            for r in 0..3 {
                let ly = py + 0.09 - r as f32 * 0.085;
                let hz = panel_hz * (0.66 - 0.10 * r as f32);
                meshes.emit_cool.box_(Vec3::new(side * (x_inner - 0.088), ly, pz), Vec3::new(0.004, 0.013, hz), [0.68, 1.0, 0.90, 1.0]);
            }
        }
    }
    // Cold ceiling strip + a caged work-light on the rear wall (dim).
    if warm {
        meshes.emit_warm_dim.box_(Vec3::new(side * 11.2, ceil_y - 0.14, zc - width * 0.16), Vec3::new(0.05, 0.022, width * 0.14), [0.95, 0.80, 0.58, 1.0]);
    } else {
        meshes.emit_cool.box_(Vec3::new(side * 11.2, ceil_y - 0.14, zc - width * 0.16), Vec3::new(0.05, 0.022, width * 0.14), [0.70, 0.88, 0.92, 1.0]);
    }
}

fn add_shutter(meshes: &mut StaticMeshSet, side: f32, z_hi: f32, z_lo: f32, width: f32, covered: f32) -> f32 {
    let zc = (z_hi + z_lo) * 0.5;
    let top_y = 3.28f32;
    let bottom_y = if covered >= 0.90 { 0.18 } else { 3.28 - covered * (3.28 - 0.34) };
    let span = (top_y - bottom_y).max(0.12);
    let slat_n = (span / 0.115).ceil().max(1.0) as usize;
    let pitch = span / slat_n as f32;
    // Tightly overlapping corrugated slats: no gap rows / pinholes revealing bright interior walls.
    let slat_h = pitch * 1.10;
    let half_w = (width * 0.5 - 0.06).max(0.2);
    for k in 0..slat_n {
        let y = bottom_y + pitch * (k as f32 + 0.5);
        let offset = if k % 2 == 0 { -0.012 } else { 0.006 };
        let cx = side * (9.43 + offset);
        let tint = if k % 2 == 0 { [0.42, 0.50, 0.62, 1.0] } else { [0.35, 0.43, 0.55, 1.0] };
        meshes.metal.bevel(Vec3::new(cx, y, zc), Vec3::new(0.026, slat_h * 0.5, half_w), 0.009, tint);
    }
    // Dark backing curtain just behind the slats so no bright interior can ever peek through seams.
    meshes.steel_dark.box_(Vec3::new(side * 9.465, bottom_y + span * 0.5, zc), Vec3::new(0.012, span * 0.5 + 0.01, half_w + 0.02), [0.35, 0.38, 0.44, 1.0]);
    // Side guide rails + top roll-up drum housing.
    for zj in [z_hi - 0.04, z_lo + 0.04] {
        meshes.steel_dark.box_(Vec3::new(side * 9.43, 1.73, zj), Vec3::new(0.055, 1.55, 0.04), [0.50, 0.53, 0.60, 1.0]);
    }
    meshes.steel_dark.bevel(Vec3::new(side * 9.43, 3.23, zc), Vec3::new(0.15, 0.13, width * 0.5), 0.022, [0.50, 0.53, 0.60, 1.0]);
    side * 9.391
}

fn add_glass_shop(meshes: &mut StaticMeshSet, side: f32, z_hi: f32, z_lo: f32, width: f32, style: GlassStyle, cell: &mut u32) {
    let zc = (z_hi + z_lo) * 0.5;
    // Stall riser plinth below the glazing.
    meshes.concrete.bevel(Vec3::new(side * 9.45, 0.34, zc), Vec3::new(0.10, 0.17, width * 0.5 - 0.05), 0.022, [0.62, 0.63, 0.68, 1.0]);
    let split = width > 3.65;
    let pane_count = if split { 2 } else { 1 };
    let inner_w = width - 0.14;
    let mull_w = 0.075;
    let pane_w = (inner_w - mull_w * (pane_count as f32 - 1.0)) / pane_count as f32;
    let glass_y0 = 0.50f32;
    let glass_y1 = 3.28f32;
    let gh = glass_y1 - glass_y0;
    let gcy = (glass_y0 + glass_y1) * 0.5;
    for p in 0..pane_count {
        let z0 = z_hi - 0.07 - pane_w * (p as f32 + 1.0) - mull_w * p as f32;
        let cz = z0 + pane_w * 0.5;
        let cid = *cell as f32;
        *cell += 1;
        let uv = [cid, 0.0, cid + 1.0, 1.0];
        let bucket = match style {
            GlassStyle::Lit => &mut meshes.ig_shop_lit,
            GlassStyle::Cool => &mut meshes.ig_shop_cool,
            GlassStyle::Dark => &mut meshes.ig_shop_dark,
        };
        add_wall_quad_x(&mut bucket.data, side * 9.43, -side, gcy, cz, pane_w, gh, uv, true, [1.0; 4]);
    }
    // Steel mullions: perimeter, center split, transom, and a recessed door pull.
    let frame_tint = [0.58, 0.62, 0.70, 1.0];
    for zj in [z_hi - 0.06, z_lo + 0.06] {
        meshes.steel_dark.box_(Vec3::new(side * 9.41, 1.72, zj), Vec3::new(0.05, 1.55, 0.04), frame_tint);
    }
    if split {
        meshes.steel_dark.box_(Vec3::new(side * 9.41, 1.72, zc), Vec3::new(0.05, 1.55, 0.045), frame_tint);
    }
    meshes.steel_dark.box_(Vec3::new(side * 9.41, 2.58, zc), Vec3::new(0.045, 0.032, width * 0.5 - 0.07), frame_tint);
    meshes.steel_dark.box_(Vec3::new(side * 9.41, glass_y1 + 0.02, zc), Vec3::new(0.055, 0.045, width * 0.5 - 0.05), frame_tint);
    let door_z = z_lo + 0.36;
    meshes.steel_dark.box_(Vec3::new(side * 9.37, 1.42, door_z), Vec3::new(0.025, 0.18, 0.022), [0.85, 0.87, 0.92, 1.0]);
}

fn build_ground_floor(
    scene: &mut Scene,
    meshes: &mut StaticMeshSet,
    spec: &BldgSpec,
    bldg_idx: usize,
    bay_infos: &mut Vec<BayInfo>,
    cell: &mut u32,
    sig: &SignageMaterials,
) {
    let side = spec.side;
    let z0 = spec.z0;
    let z1 = spec.z1;
    let len = (z0 - z1).abs();
    let zc_b = (z0 + z1) * 0.5;
    let wall_tint = match spec.wall {
        WallKind::Brick => [0.94, 0.92, 0.94, 1.0],
        WallKind::Concrete => [0.86, 0.88, 0.92, 1.0],
    };
    let add_wall_box = |b: &mut StaticMesh, center: Vec3, half: Vec3, bevel: f32, tint: [f32; 4]| {
        if bevel > 0.0 {
            b.bevel(center, half, bevel, tint);
        } else {
            b.box_(center, half, tint);
        }
    };
    // Lintel/fascia band over the ground floor bays.
    {
        let wall_bucket = match spec.wall {
            WallKind::Brick => &mut meshes.brick,
            WallKind::Concrete => &mut meshes.concrete,
        };
        add_wall_box(wall_bucket, Vec3::new(side * 8.96, 3.875, zc_b), Vec3::new(0.16, 0.525, len * 0.5), 0.0, wall_tint);
    }
    // Precast concrete stringcourse above the ground floor.
    {
        let c = beveled_cornice(Vec3::new(len * 0.5, 0.075, 0.13), 0.028);
        let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(-side * std::f32::consts::FRAC_PI_2), Vec3::new(side * 8.80, 4.36, zc_b));
        meshes.concrete.append_tinted(&c, &xf, [0.80, 0.83, 0.88, 1.0]);
    }
    // Building ground-floor side/back volume behind the bays (ensures solid mass and alley walls).
    let depth_x0 = 9.43f32;
    let depth_x1 = 19.8f32;
    let cx_mid = side * (depth_x0 + depth_x1) * 0.5;
    let half_x = (depth_x1 - depth_x0) * 0.5;
    // Only add the solid mass above the ground-floor room interiors, not across the shop bay openings.
    {
        let wall_bucket = match spec.wall {
            WallKind::Brick => &mut meshes.brick,
            WallKind::Concrete => &mut meshes.concrete,
        };
        // Rear volume behind the shop rooms (from x = 13.9 to 19.8).
        add_wall_box(wall_bucket, Vec3::new(side * (13.92 + depth_x1) * 0.5, 2.28, zc_b), Vec3::new((depth_x1 - 13.92) * 0.5, 2.12, len * 0.5), 0.0, wall_tint);
        // Solid side party walls in the z gaps between bays and at building ends.
        let _ = (cx_mid, half_x);
    }

    let pier_w = 0.72f32;
    let n = spec.bays.len();
    let usable = (len - pier_w * (n as f32 + 1.0)).max(1.0);
    let wsum: f32 = spec.bays.iter().map(|b| b.weight.max(0.1)).sum();
    let mut z_cur = z0;
    let mut pier_centers = Vec::with_capacity(n + 1);
    let mut bay_ranges: Vec<(f32, f32, f32)> = Vec::with_capacity(n);
    for bi in 0..=n {
        let zp = z_cur - pier_w * 0.5;
        pier_centers.push(zp);
        {
            let pier = beveled_pillar(Vec3::new(0.36, 2.12, pier_w * 0.5 - 0.025), 0.055);
            let xf = Mat4::from_translation(Vec3::new(side * 9.06, 2.28, zp));
            let wall_bucket = match spec.wall {
                WallKind::Brick => &mut meshes.brick,
                WallKind::Concrete => &mut meshes.concrete,
            };
            wall_bucket.append_tinted(&pier, &xf, wall_tint);
            // Solid wall strip behind the pier between recess plane and facade plane.
            add_wall_box(wall_bucket, Vec3::new(side * (8.8 + 9.43) * 0.5, 2.28, zp), Vec3::new(0.315, 2.12, pier_w * 0.5 - 0.03), 0.0, wall_tint);
        }
        z_cur -= pier_w;
        if bi < n {
            let bw = usable * spec.bays[bi].weight.max(0.1) / wsum;
            let z_hi = z_cur;
            let z_lo = z_cur - bw;
            let zc = (z_hi + z_lo) * 0.5;
            bay_ranges.push((z_hi, z_lo, zc));
            z_cur = z_lo;
            // Flush dark weathered concrete/steel door threshold closing the facade-to-recess gap at sidewalk
            // height so no sky/background strip can show between the pavers (x = 8.8) and recessed shopfront
            // floor (x = 9.43).
            add_ground_quad(&mut meshes.concrete.data, side * 8.80, side * 9.43, z_lo, z_hi, SIDEWALK_Y, [0.10, 0.11, 0.13, 1.0]);
            // Steel wear strip / door sill inset just behind the threshold edge for a crisp entrance line.
            meshes.steel_dark.box_(Vec3::new(side * 9.405, SIDEWALK_Y + 0.002, zc), Vec3::new(0.019, 0.002, bw * 0.5 - 0.03), [0.30, 0.32, 0.36, 1.0]);
            match spec.bays[bi].kind {
                BayKind::OpenShop { style, sign, awning } => {
                    if awning {
                        add_awning(scene, meshes, side, z_hi, z_lo, bw, true);
                    }
                    let hero = spec.tag == "L2" && bi == 0;
                    add_shop_interior(scene, meshes, side, z_hi, z_lo, style, hero);
                    // Dark glass side panes over the recessed flank, with slim steel frames.
                    let _ = sign;
                }
                BayKind::GlassShop { style, sign, awning } => {
                    if awning {
                        add_awning(scene, meshes, side, z_hi, z_lo, bw, true);
                    }
                    let _ = sign;
                    add_glass_shop(meshes, side, z_hi, z_lo, bw, style, cell);
                    // Warm/cool light spill from lit glazing onto the wet sidewalk (near/mid hero corridor only).
                    if !matches!(style, GlassStyle::Dark) && (bldg_idx + bi) % 2 == 0 && zc > -36.0 {
                        let (col, inten) = match style {
                            GlassStyle::Cool => ([0.52, 0.92, 1.0], 2.2),
                            _ => ([1.0, 0.74, 0.42], 2.6),
                        };
                        scene.add_light(Light::point(Vec3::new(side * 9.85, 2.25, zc), col, inten, 7.0));
                    }
                }
                BayKind::Shutter { covered, sign, awning, dim_interior } => {
                    if awning {
                        add_awning(scene, meshes, side, z_hi, z_lo, bw, true);
                    }
                    let _ = sign;
                    let _slat_x = add_shutter(meshes, side, z_hi, z_lo, bw, covered);
                    if covered < 0.88 {
                        add_shallow_interior(meshes, z_hi, z_lo, side, dim_interior);
                        if dim_interior {
                            // Low warm work-light at the bay mouth so the front faces of the crates read clearly
                            // while the inverse-square falloff leaves the deep tiled back wall dark.
                            scene.add_light(Light::point(Vec3::new(side * 9.80, 1.35, zc - 0.55), [1.0, 0.72, 0.46], 0.085, 3.2));
                        }
                    }
                }
            }
            // Signage above the bay inside a physical beveled steel housing.
            if let Some(slot) = spec.bays[bi].kind.sign_slot() {
                if sig.sign_mat.is_some() {
                    let size = if spec.tag == "L2" && bi == 0 { 1.08 } else { 0.98 };
                    let face = Vec3::new(side * 8.65, 3.88, zc);
                    add_sign_square(meshes, &sig.layout, face, Vec3::new(-side, 0.0, 0.0), size, slot);
                    // Vertical conduit from the sign housing up the facade.
                    let cz = zc + size * 0.5 + 0.17;
                    add_cylinder_between(&mut meshes.steel_dark, Vec3::new(side * 8.74, 4.42, cz), Vec3::new(side * 8.74, 5.75, cz), 0.025, 8, [0.58, 0.62, 0.70, 1.0]);
                    meshes.steel_dark.box_(Vec3::new(side * 8.73, 4.60, cz), Vec3::new(0.055, 0.085, 0.07), [0.55, 0.58, 0.66, 1.0]);
                }
            }
        }
    }
    // Solid ground-floor mass under the shop rooms' rear section already covers x 13.92..19.8; the
    // wall above the recessed opening is the lintel band. Add side return walls at building ends.
    let wall_bucket = match spec.wall {
        WallKind::Brick => &mut meshes.brick,
        WallKind::Concrete => &mut meshes.concrete,
    };
    let _ = wall_bucket;
    // Record bay infos with pier centres.
    for (bi, &(_, _, zc)) in bay_ranges.iter().enumerate() {
        bay_infos.push(BayInfo {
            bldg: bldg_idx,
            side,
            kind: spec.bays[bi].kind,
            center: zc,
            pier_before: pier_centers[bi],
            pier_after: pier_centers[bi + 1],
        });
    }
}

fn build_upper_facade(meshes: &mut StaticMeshSet, spec: &BldgSpec, bldg_idx: usize, cell: &mut u32) {
    let side = spec.side;
    let z0 = spec.z0;
    let z1 = spec.z1;
    let len = (z0 - z1).abs();
    let y_base = 4.4f32;
    let wall_top = spec.height - 0.45;
    let n_floors = spec.floors.max(1);
    let floor_h = (wall_top - y_base) / n_floors as f32;
    let wall_tint = match spec.wall {
        WallKind::Brick => [0.92, 0.90, 0.92, 1.0],
        WallKind::Concrete => [0.84, 0.86, 0.90, 1.0],
    };
    let thickness = 0.32f32;
    let x_front_abs = 8.8f32;
    let x_center_abs = x_front_abs + thickness * 0.5;
    let margin = 0.55f32;
    let usable_len = (len - 2.0 * margin).max(1.5);
    let n_cols = ((usable_len / 2.85).round() as usize).max(1);
    let col_w = usable_len / n_cols as f32;
    let win_w = (col_w * 0.56).clamp(0.85, 1.85);
    let win_h = floor_h * 0.56;
    let sill_band = floor_h * 0.24;
    let head_band = floor_h - sill_band - win_h;

    // Precompute window column centres (z decreases from z0 to z1).
    let mut col_centers = Vec::with_capacity(n_cols);
    for k in 0..n_cols {
        let zc = z0 - margin - col_w * (k as f32 + 0.5);
        col_centers.push(zc);
    }

    for row in 0..n_floors {
        let row_base = y_base + floor_h * row as f32;
        let row_top = row_base + floor_h;
        let sill_top = row_base + sill_band;
        let win_top = sill_top + win_h;
        let _ = head_band;
        // Spandrel band below windows.
        {
            let bucket = wall_bucket_mut(meshes, spec.wall);
            bucket.box_(Vec3::new(side * x_center_abs, (row_base + sill_top) * 0.5, (z0 + z1) * 0.5), Vec3::new(thickness * 0.5, (sill_top - row_base) * 0.5, len * 0.5), wall_tint);
            bucket.box_(Vec3::new(side * x_center_abs, (win_top + row_top) * 0.5, (z0 + z1) * 0.5), Vec3::new(thickness * 0.5, (row_top - win_top) * 0.5, len * 0.5), wall_tint);
        }
        // Window-strip wall piers.
        let mut z_cursor = z0;
        for k in 0..n_cols {
            let zc = col_centers[k];
            let w_hi = zc + win_w * 0.5;
            let w_lo = zc - win_w * 0.5;
            if z_cursor - w_hi > 0.02 {
                let zmid = (z_cursor + w_hi) * 0.5;
                let half_z = (z_cursor - w_hi) * 0.5;
                let bucket = wall_bucket_mut(meshes, spec.wall);
                bucket.box_(Vec3::new(side * x_center_abs, (sill_top + win_top) * 0.5, zmid), Vec3::new(thickness * 0.5, win_h * 0.5, half_z), wall_tint);
            }
            z_cursor = w_lo;
            // Window glass (InteriorGlass 3D parallax room cell, unique UV cell per window).
            let cid = *cell;
            *cell += 1;
            let uv = [cid as f32, 0.0, cid as f32 + 1.0, 1.0];
            let gcy = (sill_top + win_top) * 0.5;
            add_wall_quad_x(&mut meshes.ig_window.data, side * (8.8 + 0.30), -side, gcy, zc, win_w, win_h, uv, true, [1.0; 4]);
            // Chamfered window frame, rotated to the facade normal.
            let frame = chamfered_window_frame(win_w + 0.20, win_h + 0.20, 0.085, 0.24, 0.020);
            let fx = Mat4::from_rotation_translation(Quat::from_rotation_y(-side * std::f32::consts::FRAC_PI_2), Vec3::new(side * 8.89, gcy, zc));
            meshes.steel_dark.append_tinted(&frame, &fx, [0.62, 0.66, 0.74, 1.0]);
            // Projecting beveled sill.
            meshes.concrete.bevel(Vec3::new(side * 8.70, sill_top - 0.035, zc), Vec3::new(0.105, 0.038, win_w * 0.5 + 0.14), 0.018, [0.78, 0.81, 0.86, 1.0]);
            if matches!(spec.wall, WallKind::Concrete) {
                meshes.concrete.bevel(Vec3::new(side * 8.75, win_top + 0.035, zc), Vec3::new(0.06, 0.030, win_w * 0.5 + 0.12), 0.015, [0.76, 0.79, 0.84, 1.0]);
            }
            // Occasional dark AC vent louver below a window.
            if ((row * 13 + k * 7 + bldg_idx * 5) % 11) == 0 {
                meshes.steel_dark.bevel(Vec3::new(side * 8.75, sill_top - 0.36, zc), Vec3::new(0.07, 0.16, 0.28), 0.018, [0.55, 0.58, 0.64, 1.0]);
            }
        }
        if z_cursor - z1 > 0.02 {
            let zmid = (z_cursor + z1) * 0.5;
            let half_z = (z_cursor - z1) * 0.5;
            let bucket = wall_bucket_mut(meshes, spec.wall);
            bucket.box_(Vec3::new(side * x_center_abs, (sill_top + win_top) * 0.5, zmid), Vec3::new(thickness * 0.5, win_h * 0.5, half_z), wall_tint);
        }
        // Horizontal string course / floor band relief.
        let band_y = row_base + 0.015;
        meshes.concrete.bevel(Vec3::new(side * 8.735, band_y, (z0 + z1) * 0.5), Vec3::new(0.075, 0.050, len * 0.5), 0.020, [0.80, 0.83, 0.88, 1.0]);
    }

    // Roof deck, parapet and beveled coping.
    {
        let bucket = wall_bucket_mut(meshes, spec.wall);
        bucket.box_(Vec3::new(side * (8.8 + 19.8) * 0.5, wall_top + 0.12, (z0 + z1) * 0.5), Vec3::new((19.8 - 8.8) * 0.5, 0.14, len * 0.5), [0.52, 0.55, 0.60, 1.0]);
        // Facade parapet.
        bucket.box_(Vec3::new(side * 8.92, (wall_top + spec.height) * 0.5, (z0 + z1) * 0.5), Vec3::new(0.14, (spec.height - wall_top) * 0.5, len * 0.5), wall_tint);
        // Side parapets.
        bucket.box_(Vec3::new(side * (8.8 + 19.5) * 0.5, wall_top + 0.28, z0 - 0.10), Vec3::new((19.5 - 8.8) * 0.5, 0.20, 0.10), wall_tint);
        bucket.box_(Vec3::new(side * (8.8 + 19.5) * 0.5, wall_top + 0.28, z1 + 0.10), Vec3::new((19.5 - 8.8) * 0.5, 0.20, 0.10), wall_tint);
    }
    {
        let cop = beveled_cornice(Vec3::new(len * 0.5, 0.085, 0.19), 0.032);
        let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(-side * std::f32::consts::FRAC_PI_2), Vec3::new(side * 8.78, spec.height - 0.02, (z0 + z1) * 0.5));
        meshes.concrete.append_tinted(&cop, &xf, [0.74, 0.77, 0.84, 1.0]);
    }

    // Vertical galvanized drainpipes at building seams + clamps.
    for zp in [z0 - 0.22, z1 + 0.22] {
        let px = side * 8.60;
        let y_mid = (spec.height + 0.2) * 0.5;
        meshes.metal.cylinder(Vec3::new(px, y_mid, zp), 0.058, spec.height - 0.1, 12, Quat::IDENTITY, [0.66, 0.70, 0.78, 1.0]);
        for fy in [0.75f32, 4.0, 8.0, 12.0] {
            if fy < spec.height - 0.5 {
                meshes.steel_dark.box_(Vec3::new(side * 8.71, fy, zp), Vec3::new(0.085, 0.04, 0.095), [0.58, 0.62, 0.70, 1.0]);
            }
        }
        // Bottom shoe elbow.
        meshes.metal.cylinder(Vec3::new(side * 8.64, 0.36, zp), 0.062, 0.44, 12, Quat::from_rotation_z(side * 0.35), [0.62, 0.66, 0.74, 1.0]);
    }

    // Fire escape balconies + slanted steel stairs on selected buildings.
    if spec.fire_escape {
        let floors_ok: Vec<f32> = (1..n_floors).map(|f| y_base + floor_h * f as f32).filter(|&y| y < spec.height - 1.4).collect();
        if floors_ok.len() >= 2 {
            let fe_z = (z0 + z1) * 0.5 + if bldg_idx % 2 == 0 { -1.4 } else { 1.2 };
            let x_in = side * 8.78;
            let x_out = side * (8.8 - 1.06);
            let x_mid = (x_in + x_out) * 0.5;
            let half_depth = 0.53f32;
            for (fi, &fy) in floors_ok.iter().enumerate() {
                let py = fy + 0.10;
                meshes.steel_dark.box_(Vec3::new(x_mid, py, fe_z), Vec3::new(half_depth, 0.028, 1.55), [0.58, 0.62, 0.70, 1.0]);
                // Railing posts, top/mid rails.
                for k in 0..7 {
                    let z = fe_z - 1.42 + 2.84 * k as f32 / 6.0;
                    meshes.steel_dark.box_(Vec3::new(x_out, py + 0.52, z), Vec3::new(0.022, 0.52, 0.022), [0.60, 0.64, 0.72, 1.0]);
                }
                meshes.steel_dark.box_(Vec3::new(x_out, py + 1.03, fe_z), Vec3::new(0.028, 0.028, 1.48), [0.64, 0.68, 0.76, 1.0]);
                meshes.steel_dark.box_(Vec3::new(x_out, py + 0.55, fe_z), Vec3::new(0.020, 0.020, 1.48), [0.60, 0.64, 0.72, 1.0]);
                for zj in [fe_z - 1.48, fe_z + 1.48] {
                    meshes.steel_dark.box_(Vec3::new(x_mid, py + 1.03, zj), Vec3::new(half_depth, 0.024, 0.024), [0.60, 0.64, 0.72, 1.0]);
                    meshes.steel_dark.box_(Vec3::new(x_out, py + 0.52, zj), Vec3::new(0.022, 0.52, 0.022), [0.60, 0.64, 0.72, 1.0]);
                }
                // Diagonal support brackets.
                for zb in [fe_z - 1.1, fe_z + 1.1] {
                    add_rod(&mut meshes.steel_dark, Vec3::new(side * 8.78, py - 0.72, zb), Vec3::new(x_out, py - 0.04, zb), 0.025, [0.55, 0.58, 0.66, 1.0]);
                }
                // Intersection stairs up to the next platform.
                if fi + 1 < floors_ok.len() {
                    let ny = floors_ok[fi + 1] + 0.10;
                    let a = Vec3::new(side * (8.8 - 0.74), py, fe_z + 1.25);
                    let b = Vec3::new(side * (8.8 - 0.74), ny, fe_z - 0.35);
                    let d = b - a;
                    let ln = d.length();
                    let rot = quat_from_y_to(d / ln.max(1e-4));
                    meshes.steel_dark.box_xf((a + b) * 0.5, Vec3::new(0.24, ln * 0.5, 0.035), rot, [0.56, 0.60, 0.68, 1.0]);
                    // Handrail beside the stair.
                    let ha = a + Vec3::new(-side * 0.24, 0.92, 0.0);
                    let hb = b + Vec3::new(-side * 0.24, 0.92, 0.0);
                    let hd = hb - ha;
                    let hln = hd.length();
                    let hrot = quat_from_y_to(hd / hln.max(1e-4));
                    meshes.steel_dark.box_xf((ha + hb) * 0.5, Vec3::new(0.022, hln * 0.5, 0.022), hrot, [0.60, 0.64, 0.72, 1.0]);
                }
            }
        }
    }

    // Rooftop HVAC / water tank silhouettes.
    if spec.roof_unit {
        let back_x = side * 14.2;
        let y_roof = wall_top + 0.26;
        let zc = (z0 + z1) * 0.5;
        if bldg_idx % 2 == 0 {
            // Cylindrical timber/metal rooftop water tank on steel legs.
            meshes.steel_dark.box_(Vec3::new(back_x, y_roof + 0.45, zc), Vec3::new(1.0, 0.45, 1.1), [0.36, 0.38, 0.42, 1.0]);
            meshes.metal.cylinder(Vec3::new(back_x, y_roof + 1.65, zc), 1.05, 1.85, 20, Quat::IDENTITY, [0.58, 0.50, 0.42, 1.0]);
            let roof_cone = prims::cone(1.12, 0.55, 20);
            meshes.metal.append_tinted(&roof_cone, &Mat4::from_translation(Vec3::new(back_x, y_roof + 2.85, zc)), [0.46, 0.44, 0.42, 1.0]);
        } else {
            // Box HVAC units + fan stacks.
            for (k, zoff) in [-1.6f32, 0.6].iter().enumerate() {
                let z = zc + zoff;
                meshes.steel_dark.bevel(Vec3::new(back_x, y_roof + 0.62, z), Vec3::new(0.85, 0.62, 1.05), 0.04, [0.52, 0.55, 0.62, 1.0]);
                meshes.steel_dark.cylinder(Vec3::new(back_x, y_roof + 1.30, z), 0.42, 0.14, 16, Quat::IDENTITY, [0.42, 0.45, 0.5, 1.0]);
                if k == 0 {
                    meshes.emit_white_cool.box_(Vec3::new(back_x - side * 0.30, y_roof + 0.72, z + 0.35), Vec3::new(0.02, 0.045, 0.045), [1.0; 4]);
                }
            }
        }
    }
}

fn wall_bucket_mut(meshes: &mut StaticMeshSet, kind: WallKind) -> &mut StaticMesh {
    match kind {
        WallKind::Brick => &mut meshes.brick,
        WallKind::Concrete => &mut meshes.concrete,
    }
}

// ------------------------------------------------------------------------------------------------
// Rain-soaked side service alley (walls, relief, doors, windows, cyan overhead fixture)
// ------------------------------------------------------------------------------------------------

fn build_alley_shell(scene: &mut Scene, meshes: &mut StaticMeshSet, cell: &mut u32) {
    let x0 = 8.8f32;
    let x_mid = 19.8f32;
    let x1 = ALLEY_X_END;
    let z_n = ALLEY_Z_NORTH;
    let z_s = ALLEY_Z_SOUTH;
    let n_tint_brick = [0.92, 0.90, 0.92, 1.0];
    let s_tint_brick = [0.86, 0.84, 0.87, 1.0];
    let conc_tint = [0.66, 0.69, 0.75, 1.0];

    // North wall: concrete (R2 flank) then brick (rear service building). The wall body must extend on the
    // building side (+Z of z_n) so its alley-facing face sits at z_n (with a 6 mm proud skin so it never
    // z-fights the R2 side volume); previously it was shifted -Z into the alley and buried every north-wall
    // decal, pipe, AC unit and window.
    meshes.concrete.box_(Vec3::new((x0 + x_mid) * 0.5, 7.7, z_n + 0.25 - 0.006), Vec3::new((x_mid - x0) * 0.5, 7.7, 0.25), conc_tint);
    meshes.brick.box_(Vec3::new((x_mid + x1) * 0.5 + 0.2, 6.4, z_n + 0.25 - 0.006), Vec3::new((x1 - x_mid) * 0.5 + 0.2, 6.4, 0.25), n_tint_brick);
    // South wall: brick (R4 flank) then concrete (rear building).
    meshes.brick.box_(Vec3::new((x0 + x_mid) * 0.5, 8.9, z_s - 0.25), Vec3::new((x_mid - x0) * 0.5, 8.9, 0.25), s_tint_brick);
    meshes.concrete.box_(Vec3::new((x_mid + x1) * 0.5 + 0.2, 5.9, z_s - 0.25), Vec3::new((x1 - x_mid) * 0.5 + 0.2, 5.9, 0.25), conc_tint);
    // End wall closing the alley at x = 28 (brick slab, concrete plinth).
    meshes.brick.box_(Vec3::new(x1 + 0.25, 7.2, (z_n + z_s) * 0.5 - 0.2), Vec3::new(0.25, 7.2, (z_n - z_s) * 0.5 + 0.3), [0.86, 0.84, 0.86, 1.0]);
    meshes.concrete.box_(Vec3::new(x1 - 0.02, 0.55, (z_n + z_s) * 0.5), Vec3::new(0.06, 0.55, (z_n - z_s) * 0.5), [0.72, 0.75, 0.80, 1.0]);
    // Wall-top copings at the actual wall heights (north near 15.4 / far 12.8; south near 17.8 / far 11.8).
    let wall_caps = [
        ((x0 + x_mid) * 0.5, z_n + 0.25 - 0.006, 15.48, (x_mid - x0) * 0.5 + 0.08),
        ((x_mid + x1) * 0.5 + 0.2, z_n + 0.25 - 0.006, 12.88, (x1 - x_mid) * 0.5 + 0.28),
        ((x0 + x_mid) * 0.5, z_s - 0.25, 17.88, (x_mid - x0) * 0.5 + 0.08),
        ((x_mid + x1) * 0.5 + 0.2, z_s - 0.25, 11.88, (x1 - x_mid) * 0.5 + 0.28),
    ];
    for (cx, cz, top_y, hx) in wall_caps {
        meshes.concrete.bevel(Vec3::new(cx, top_y, cz), Vec3::new(hx, 0.12, 0.34), 0.03, [0.68, 0.71, 0.78, 1.0]);
    }
    meshes.concrete.bevel(Vec3::new(x1 + 0.25, 14.52, (z_n + z_s) * 0.5 - 0.2), Vec3::new(0.38, 0.12, (z_n - z_s) * 0.5 + 0.42), 0.03, [0.68, 0.71, 0.78, 1.0]);
    // Alley wall pilasters + floor/upper string courses (proud of the wall surfaces).
    let mut x = x0 + 1.6;
    let mut pi = 0usize;
    while x < x1 - 0.6 {
        let north_h = if x < x_mid { 15.4 } else { 12.8 };
        let south_h = if x < x_mid { 17.8 } else { 11.8 };
        // North pilaster facing -Z.
        if x < x_mid {
            // Flat wall pilaster protruding 0.13 m from the north wall (height 4.4 m above ground floor).
            meshes.concrete.bevel(Vec3::new(x, 2.28, z_n - 0.09), Vec3::new(0.38, 2.12, 0.14), 0.045, conc_tint);
            meshes.concrete.bevel(Vec3::new(x, 6.8, z_n - 0.07), Vec3::new(0.35, 2.5, 0.10), 0.035, conc_tint);
        } else {
            meshes.brick.bevel(Vec3::new(x, 3.2, z_n - 0.07), Vec3::new(0.34, 3.2, 0.08), 0.035, n_tint_brick);
        }
        // South pilaster facing +Z.
        if x < x_mid {
            meshes.brick.bevel(Vec3::new(x, 4.3, z_s + 0.07), Vec3::new(0.34, 4.3, 0.08), 0.035, s_tint_brick);
        } else {
            meshes.concrete.box_(Vec3::new(x, 2.9, z_s + 0.09), Vec3::new(0.34, 2.9, 0.10), conc_tint);
        }
        // String course bands at 4.4 m.
        let _ = (north_h, south_h);
        let band_n = if x < x_mid { &mut meshes.concrete } else { &mut meshes.brick };
        band_n.bevel(Vec3::new(x, 4.44, z_n - 0.08), Vec3::new(0.85, 0.08, 0.09), 0.022, [0.78, 0.81, 0.86, 1.0]);
        let band_s = if x < x_mid { &mut meshes.concrete } else { &mut meshes.concrete };
        band_s.bevel(Vec3::new(x, 4.44, z_s + 0.08), Vec3::new(0.85, 0.08, 0.09), 0.022, [0.76, 0.79, 0.84, 1.0]);
        x += 3.2;
        pi += 1;
    }
    let _ = pi;

    // Small upper alley windows (InteriorGlass cells + steel frame boxes).
    for (i, wx) in [11.6f32, 15.2, 18.6, 22.4, 25.6].iter().enumerate() {
        let (wy, wall_z, nz) = (6.2f32, z_n, -1.0f32);
        let cid = *cell;
        *cell += 1;
        let uv = [cid as f32, 0.0, cid as f32 + 1.0, 1.0];
        add_wall_quad_z(&mut meshes.ig_window.data, wall_z - 0.012, nz, *wx, wy, 1.05, 1.55, uv, true, [1.0; 4]);
        meshes.steel_dark.bevel(Vec3::new(*wx, wy, wall_z - 0.045), Vec3::new(0.60, 0.84, 0.035), 0.012, [0.58, 0.62, 0.70, 1.0]);
        let _ = i;
    }
    for wx in [12.4f32, 16.8, 21.2, 24.4] {
        let wy = 5.6f32;
        let wall_z = z_s;
        let nz = 1.0f32;
        let cid = *cell;
        *cell += 1;
        let uv = [cid as f32, 0.0, cid as f32 + 1.0, 1.0];
        add_wall_quad_z(&mut meshes.ig_window.data, wall_z + 0.012, nz, wx, wy, 1.05, 1.40, uv, true, [1.0; 4]);
        meshes.steel_dark.bevel(Vec3::new(wx, wy, wall_z + 0.045), Vec3::new(0.60, 0.77, 0.035), 0.012, [0.58, 0.62, 0.70, 1.0]);
    }

    // Concrete drain gutter strip along the south wall.
    add_ground_quad(&mut meshes.concrete.data, x0, x1, z_s, z_s + 0.28, 0.014, [0.52, 0.54, 0.58, 1.0]);

    // Horizontal service pipes + vertical downpipes along the alley walls.
    for (px, y) in [(11.0f32, 3.62f32), (16.2, 3.70), (21.5, 3.55), (25.0, 3.48)] {
        add_cylinder_between(&mut meshes.metal, Vec3::new(px, y, z_n - 0.09), Vec3::new(px + 2.4, y, z_n - 0.09), 0.045, 10, [0.60, 0.64, 0.72, 1.0]);
    }
    for (sx, wall_z, sign) in [(9.4f32, z_n, -1.0f32), (13.42, z_n, -1.0), (18.6, z_n, -1.0), (24.0, z_n, -1.0), (10.9, z_s, 1.0), (15.9, z_s, 1.0), (20.4, z_s, 1.0), (26.5, z_s, 1.0)] {
        let top = 11.0f32;
        add_cylinder_between(&mut meshes.metal, Vec3::new(sx, 0.25, wall_z + sign * 0.10), Vec3::new(sx, top, wall_z + sign * 0.10), 0.055, 10, [0.62, 0.66, 0.74, 1.0]);
        for cy in [1.2f32, 4.6, 8.2] {
            meshes.steel_dark.box_(Vec3::new(sx, cy, wall_z + sign * 0.14), Vec3::new(0.085, 0.045, 0.09), [0.55, 0.58, 0.66, 1.0]);
        }
    }

    // Steel utility door on the end wall (framed, rusted metal plate + rivets).
    let door_z = -18.85f32;
    meshes.steel_dark.bevel(Vec3::new(x1 - 0.04, 1.25, door_z), Vec3::new(0.05, 1.12, 0.60), 0.025, [0.55, 0.58, 0.66, 1.0]);
    meshes.metal.bevel(Vec3::new(x1 - 0.075, 1.20, door_z), Vec3::new(0.035, 1.02, 0.50), 0.018, [0.62, 0.64, 0.72, 1.0]);
    meshes.steel_dark.box_(Vec3::new(x1 - 0.115, 1.14, door_z + 0.36), Vec3::new(0.035, 0.10, 0.035), [0.82, 0.84, 0.9, 1.0]);
    // Warm amber bulkhead light above a second door on the south wall.
    let door2_x = 25.1f32;
    meshes.steel_dark.bevel(Vec3::new(door2_x, 1.24, z_s + 0.04), Vec3::new(0.58, 1.10, 0.045), 0.02, [0.55, 0.58, 0.66, 1.0]);
    meshes.metal.bevel(Vec3::new(door2_x, 1.20, z_s + 0.075), Vec3::new(0.50, 1.02, 0.032), 0.015, [0.64, 0.64, 0.70, 1.0]);
    meshes.steel_dark.box_(Vec3::new(door2_x - 0.38, 1.14, z_s + 0.115), Vec3::new(0.035, 0.10, 0.03), [0.82, 0.84, 0.9, 1.0]);
    meshes.steel_dark.bevel(Vec3::new(door2_x, 2.62, z_s + 0.10), Vec3::new(0.17, 0.09, 0.10), 0.02, [0.5, 0.52, 0.58, 1.0]);
    meshes.emit_warm.box_(Vec3::new(door2_x, 2.52, z_s + 0.16), Vec3::new(0.13, 0.035, 0.07), [1.0, 0.85, 0.64, 1.0]);
    scene.add_light(Light::point(Vec3::new(door2_x, 2.42, z_s + 0.48), [1.0, 0.62, 0.32], 2.8, 7.0));

    // Overhead industrial cyan alley fixture on a spanning steel beam.
    let fx = 19.5f32;
    let fz = (z_n + z_s) * 0.5 - 0.1;
    add_rod(&mut meshes.steel_dark, Vec3::new(fx, 4.86, z_n - 0.06), Vec3::new(fx, 4.86, z_s + 0.06), 0.055, [0.52, 0.55, 0.62, 1.0]);
    for zj in [z_n - 0.15, z_s + 0.15] {
        meshes.steel_dark.box_(Vec3::new(fx, 4.86, zj), Vec3::new(0.16, 0.16, 0.09), [0.50, 0.53, 0.60, 1.0]);
    }
    add_rod(&mut meshes.steel_dark, Vec3::new(fx, 4.84, fz), Vec3::new(fx, 4.60, fz), 0.03, [0.55, 0.58, 0.65, 1.0]);
    meshes.steel_dark.bevel(Vec3::new(fx, 4.50, fz), Vec3::new(0.36, 0.085, 0.21), 0.025, [0.55, 0.60, 0.68, 1.0]);
    meshes.emit_cool.box_(Vec3::new(fx, 4.405, fz), Vec3::new(0.30, 0.020, 0.16), [0.90, 1.0, 1.0, 1.0]);
    // Wire guard cage bars below the lens.
    for zb in [-0.13f32, 0.0, 0.13] {
        meshes.steel_dark.box_(Vec3::new(fx, 4.34, fz + zb), Vec3::new(0.33, 0.018, 0.012), [0.45, 0.48, 0.54, 1.0]);
    }
    let mut cyan = Light::spot(Vec3::new(fx, 4.34, fz), Vec3::new(0.05, -1.0, -0.02).normalize(), 0.36, 0.86, [0.30, 0.88, 1.0], 40.0, 17.0);
    cyan.casts_shadow = true;
    scene.add_light(cyan);
    // Emissive fill to shape the visible volumetric cone.
    scene.add_light(Light::point(Vec3::new(fx, 3.7, fz), [0.30, 0.88, 1.0], 1.1, 5.0));

    // Soft cool fill near the alley mouth so the entrance brick/graffiti read without lifting the shadows.
    scene.add_light(Light::point(Vec3::new(9.9, 2.8, -20.4), [0.64, 0.80, 1.0], 3.6, 9.5));
    // Caged amber bulkhead lamp on the south wall near the alley entrance.
    meshes.steel_dark.bevel(Vec3::new(11.55, 2.98, z_s + 0.09), Vec3::new(0.13, 0.085, 0.10), 0.02, [0.52, 0.55, 0.62, 1.0]);
    meshes.emit_warm.box_(Vec3::new(11.55, 2.90, z_s + 0.15), Vec3::new(0.10, 0.032, 0.07), [1.0, 0.82, 0.6, 1.0]);
    scene.add_light(Light::point(Vec3::new(11.55, 2.82, z_s + 0.55), [1.0, 0.64, 0.34], 2.6, 6.8));
    // Heritage cast-iron street lamp in the alley corner (real GLB prop, added in props pass) + warm accent.
    // Wall conduit bundles near the fixture.
    for k in 0..3 {
        let zc = z_n - 0.10 - 0.05 * k as f32;
        add_cylinder_between(&mut meshes.steel_dark, Vec3::new(17.8, 4.86, zc), Vec3::new(17.8, 10.2, zc), 0.022, 6, [0.56, 0.60, 0.68, 1.0]);
    }
}

// ------------------------------------------------------------------------------------------------
// Photogrammetry props + wall-mounted AC units + hero car placement
// ------------------------------------------------------------------------------------------------

const AC_FRONT_IS_PLUS_Z: bool = true;
/// The rusted AC GLB has a thin dangling drain stub at its bbox origin; its visible mounting frame/body bottom
/// sits ~0.32 m above the grounded origin. Brackets must reach this body base, not the dangling bbox min_y.
const AC_BODY_BOTTOM_OFFSET: f32 = 0.32;

#[allow(clippy::too_many_arguments)]
fn mount_ac_z(
    renderer: &mut Renderer,
    scene: &mut Scene,
    meshes: &mut StaticMeshSet,
    prop: &Option<GlbProp>,
    x: f32,
    y_mount: f32,
    z_wall: f32,
    facing: f32,
    yaw_jitter: f32,
) {
    if let Some(p) = prop {
        let yaw = if AC_FRONT_IS_PLUS_Z {
            if facing > 0.0 { 0.0 } else { std::f32::consts::PI }
        } else if facing > 0.0 {
            std::f32::consts::PI
        } else {
            0.0
        };
        let base = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw + yaw_jitter), Vec3::new(x, y_mount, z_wall + facing * (0.187 + 0.006)));
        place_prop_xf(scene, p, base);
    }
    // Steel L-brackets physically supporting the AC body bottom (top bar flush at ac_bottom ± 0.005 m).
    let ac_bottom = y_mount + AC_BODY_BOTTOM_OFFSET;
    let zc = z_wall + facing * 0.19;
    let arm_half_y = 0.028f32;
    let arm_y = ac_bottom + 0.004 - arm_half_y;
    for sx in [-0.31f32, 0.31] {
        // Horizontal support arm touching the underside of the unit frame.
        meshes.steel_dark.box_(Vec3::new(x + sx, arm_y, zc), Vec3::new(0.035, arm_half_y, 0.20), [0.52, 0.55, 0.62, 1.0]);
        // Vertical wall strap dropping below the support arm.
        meshes.steel_dark.box_(Vec3::new(x + sx, ac_bottom - 0.20, z_wall + facing * 0.035), Vec3::new(0.035, 0.22, 0.025), [0.52, 0.55, 0.62, 1.0]);
        // Diagonal brace from wall strap up to the front underside of the arm.
        add_rod(&mut meshes.steel_dark, Vec3::new(x + sx, ac_bottom - 0.38, z_wall + facing * 0.04), Vec3::new(x + sx, ac_bottom - 0.03, z_wall + facing * 0.34), 0.022, [0.52, 0.55, 0.62, 1.0]);
    }
    // Vertical conduit pipe running down the wall from the unit.
    let cx = x + 0.52;
    add_cylinder_between(&mut meshes.metal, Vec3::new(cx, 0.35, z_wall + facing * 0.055), Vec3::new(cx, ac_bottom + 1.15, z_wall + facing * 0.055), 0.026, 8, [0.62, 0.66, 0.74, 1.0]);
    meshes.steel_dark.box_(Vec3::new(cx, 1.35, z_wall + facing * 0.07), Vec3::new(0.09, 0.13, 0.05), [0.55, 0.58, 0.66, 1.0]);
    meshes.steel_dark.box_(Vec3::new(cx, ac_bottom + 0.42, z_wall + facing * 0.07), Vec3::new(0.075, 0.04, 0.045), [0.55, 0.58, 0.66, 1.0]);
    let _ = renderer;
}

fn mount_ac_x(
    scene: &mut Scene,
    meshes: &mut StaticMeshSet,
    prop: &Option<GlbProp>,
    x_wall: f32,
    y_mount: f32,
    z: f32,
    facing: f32, // normal x sign into alley (-1 for end wall at x=28)
) {
    if let Some(p) = prop {
        let yaw = if AC_FRONT_IS_PLUS_Z {
            if facing > 0.0 { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 }
        } else if facing > 0.0 {
            -std::f32::consts::FRAC_PI_2
        } else {
            std::f32::consts::FRAC_PI_2
        };
        let base = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(x_wall + facing * 0.193, y_mount, z));
        place_prop_xf(scene, p, base);
    }
    let ac_bottom = y_mount + AC_BODY_BOTTOM_OFFSET;
    let xc = x_wall + facing * 0.19;
    let arm_half_y = 0.028f32;
    let arm_y = ac_bottom + 0.004 - arm_half_y;
    for sz in [-0.31f32, 0.31] {
        meshes.steel_dark.box_(Vec3::new(xc, arm_y, z + sz), Vec3::new(0.20, arm_half_y, 0.035), [0.52, 0.55, 0.62, 1.0]);
        meshes.steel_dark.box_(Vec3::new(x_wall + facing * 0.035, ac_bottom - 0.20, z + sz), Vec3::new(0.025, 0.22, 0.035), [0.52, 0.55, 0.62, 1.0]);
        add_rod(&mut meshes.steel_dark, Vec3::new(x_wall + facing * 0.04, ac_bottom - 0.38, z + sz), Vec3::new(x_wall + facing * 0.34, ac_bottom - 0.03, z + sz), 0.022, [0.52, 0.55, 0.62, 1.0]);
    }
    let cz = z + 0.52;
    add_cylinder_between(&mut meshes.metal, Vec3::new(x_wall + facing * 0.055, 0.35, cz), Vec3::new(x_wall + facing * 0.055, ac_bottom + 1.15, cz), 0.026, 8, [0.62, 0.66, 0.74, 1.0]);
    meshes.steel_dark.box_(Vec3::new(x_wall + facing * 0.07, 1.35, cz), Vec3::new(0.05, 0.13, 0.09), [0.55, 0.58, 0.66, 1.0]);
}

fn build_props(renderer: &mut Renderer, scene: &mut Scene, meshes: &mut StaticMeshSet, decals: &Option<DecalAtlas>) {
    let p = |id: &str| format!("{PROPS_ROOT}/{id}/{id}.glb");
    let e = |name: &str| format!("{ENGINE_PROPS}/{name}/{name}.glb");
    let barrier = load_prop(renderer, &p("concrete_road_barrier_02"), "concrete_road_barrier_02");
    let trash_can = load_prop(renderer, &p("metal_trash_can"), "metal_trash_can");
    let hydrant = load_prop(renderer, &p("fire_hydrant"), "fire_hydrant");
    let utility_box = load_prop(renderer, &p("utility_box_02"), "utility_box_02");
    let aircon = load_prop(renderer, &p("exterior_aircon_unit_rusted"), "exterior_aircon_unit_rusted");
    let manhole = load_prop(renderer, &p("water_manhole_cover"), "water_manhole_cover");
    let propane = load_prop(renderer, &p("propane_tank"), "propane_tank");
    let tyre = load_prop(renderer, &p("old_tyre"), "old_tyre");
    let trashbag = load_prop(renderer, &p("trashbag"), "trashbag");
    let wetfloor = load_prop(renderer, &p("WetFloorSign_01"), "WetFloorSign_01");
    let bench = load_prop(renderer, &p("painted_wooden_bench"), "painted_wooden_bench");
    let street_lamp = load_prop(renderer, &p("street_lamp_01"), "street_lamp_01");
    let barrel_01 = load_prop(renderer, &e("Barrel_01"), "Barrel_01");
    let barrel_03 = load_prop(renderer, &e("barrel_03"), "barrel_03");
    let crate_01 = load_prop(renderer, &e("wooden_crate_01"), "wooden_crate_01");
    let crate_02 = load_prop(renderer, &e("wooden_crate_02"), "wooden_crate_02");
    let jerrycan = load_prop(renderer, &e("metal_jerrycan_green"), "metal_jerrycan_green");
    let toolbox = load_prop(renderer, &e("metal_toolbox"), "metal_toolbox");

    // --- Flush manhole covers (top rim ~1.5 cm proud of wet asphalt). ---
    if let Some(m) = &manhole {
        let y = 0.015 - m.dims.y;
        place_prop(scene, m, Vec3::new(1.15, y, -7.25), 0.4, 1.0);
        place_prop(scene, m, Vec3::new(-1.85, y, -25.6), 1.1, 1.0);
    }

    // --- Street-level hero props (right sidewalk by the parked coupe). ---
    if let Some(h) = &hydrant {
        place_prop(scene, h, Vec3::new(6.02, SIDEWALK_Y, -7.15), 0.35, 1.0);
    }
    if let Some(tc) = &trash_can {
        place_prop(scene, tc, Vec3::new(8.18, SIDEWALK_Y, -9.15), -0.35, 1.0);
    }
    if let Some(tb) = &trashbag {
        place_prop(scene, tb, Vec3::new(8.08, SIDEWALK_Y, -8.42), 0.8, 1.0);
        place_prop(scene, tb, Vec3::new(8.38, SIDEWALK_Y, -8.78), 2.1, 0.86);
    }
    if let Some(ub) = &utility_box {
        let ux = 8.55f32;
        let uz = -13.55f32;
        place_prop(scene, ub, Vec3::new(ux, SIDEWALK_Y, uz), -std::f32::consts::FRAC_PI_2, 1.0);
        // Flat stickers on the cabinet's street-facing doors (6 mm proud of the bbox front).
        if let Some(atlas) = decals {
            let front_x = ux - 0.216 - 0.007;
            let r_hv = decal_rect(&atlas.rects, "sticker_high_voltage", 4);
            add_wall_quad_x(&mut meshes.decals.data, front_x, -1.0, SIDEWALK_Y + 0.82, uz + 0.14, 0.36, 0.28, r_hv, false, [1.0; 4]);
            let r_np = decal_rect(&atlas.rects, "sticker_no_parking", 5);
            add_wall_quad_x(&mut meshes.decals.data, front_x, -1.0, SIDEWALK_Y + 0.46, uz + 0.18, 0.28, 0.28, r_np, false, [1.0; 4]);
            let r_s4 = decal_rect(&atlas.rects, "sticker_sector_04", 6);
            add_wall_quad_x(&mut meshes.decals.data, front_x, -1.0, SIDEWALK_Y + 0.80, uz - 0.14, 0.34, 0.25, r_s4, false, [1.0; 4]);
        }
    }
    // --- Left sidewalk hero storefront props (shot 4). ---
    if let Some(wf) = &wetfloor {
        // Pulled ~1.3 m deeper into the left storefront framing so the full sign + contact shadow sit inside shot 4.
        place_prop(scene, wf, Vec3::new(-6.50, SIDEWALK_Y, -5.95), 0.55, 1.0);
    }
    if let Some(bn) = &bench {
        place_prop(scene, bn, Vec3::new(-8.32, SIDEWALK_Y, -3.15), std::f32::consts::FRAC_PI_2, 1.0);
    }
    if let Some(tc) = &trash_can {
        place_prop(scene, tc, Vec3::new(-8.18, SIDEWALK_Y, -13.9), 0.5, 0.95);
    }

    // --- Alley prop clusters (hugging walls, keeping the centre corridor readable). ---
    if let Some(pb) = &barrier {
        place_prop(scene, pb, Vec3::new(26.35, 0.0, -20.15), 1.42, 1.0);
    }
    if let Some(tc) = &trash_can {
        place_prop(scene, tc, Vec3::new(10.25, 0.0, -22.25), 0.25, 1.0);
        place_prop(scene, tc, Vec3::new(18.35, 0.0, -22.30), -0.40, 1.0);
    }
    if let Some(tb) = &trashbag {
        place_prop(scene, tb, Vec3::new(10.98, 0.0, -22.24), 0.2, 1.0);
        place_prop(scene, tb, Vec3::new(11.26, 0.0, -21.86), 1.2, 0.84);
        place_prop(scene, tb, Vec3::new(18.96, 0.0, -22.18), 2.1, 0.95);
        place_prop(scene, tb, Vec3::new(19.38, 0.0, -18.56), 0.8, 0.80);
    }
    if let Some(b1) = &barrel_01 {
        place_prop(scene, b1, Vec3::new(14.10, 0.0, -22.16), 0.2, 1.0);
        place_prop(scene, b1, Vec3::new(21.60, 0.0, -18.56), 1.0, 1.0);
    }
    if let Some(b3) = &barrel_03 {
        place_prop(scene, b3, Vec3::new(14.96, 0.0, -22.24), 0.7, 1.0);
        place_prop(scene, b3, Vec3::new(22.42, 0.0, -18.62), -0.3, 1.0);
    }
    if let Some(c2) = &crate_02 {
        place_prop(scene, c2, Vec3::new(23.55, 0.0, -22.36), std::f32::consts::FRAC_PI_2, 1.0);
    }
    if let Some(c1) = &crate_01 {
        place_prop(scene, c1, Vec3::new(22.48, 0.0, -22.32), 0.05, 1.0);
        place_prop(scene, c1, Vec3::new(24.52, 0.0, -22.30), 0.15, 1.0);
    }
    if let Some(tb) = &toolbox {
        place_prop(scene, tb, Vec3::new(24.05, 0.0, -21.80), 0.25, 1.0);
    }
    if let Some(jc) = &jerrycan {
        place_prop(scene, jc, Vec3::new(24.82, 0.0, -21.92), 0.4, 1.0);
    }
    if let Some(pr) = &propane {
        place_prop(scene, pr, Vec3::new(25.35, 0.0, -22.34), 0.3, 1.0);
        place_prop(scene, pr, Vec3::new(16.12, 0.0, -18.55), 1.1, 1.0);
    }
    if let Some(ty) = &tyre {
        place_prop(scene, ty, Vec3::new(17.42, 0.0, -22.28), 0.25, 1.0);
        // Foreground north-wall tyre lies flat on the wet asphalt (90 deg pitch, auto-grounded to min_y = 0)
        // instead of slicing vertically out of the frame edge.
        let flat_rot = Quat::from_rotation_y(0.55) * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        place_prop_rot_grounded(scene, ty, Vec3::new(12.95, 0.0, -18.86), flat_rot, 1.0);
    }
    // Real loaded delivery / repair clutter dressing the sheltered garage bays and ramen shop interior
    // (replaces the old flat primitive clutter boxes behind the shutters).
    {
        // R2 garage bay behind the half-open shutter in shot 2 (floor y = SIDEWALK_Y): stacked real crates
        // plus toolbox/jerrycan placed in the clear bay gap between the coupe bumper and the street trash can.
        if let Some(c1) = &crate_01 {
            // Top crate of the stack (rotated 90 deg to sit cleanly on crate_02).
            place_prop(scene, c1, Vec3::new(10.55, SIDEWALK_Y + 0.46, -11.02), 1.65, 0.92);
            place_prop(scene, c1, Vec3::new(-10.42, SIDEWALK_Y, -10.25), -0.20, 1.0);
        }
        if let Some(c2) = &crate_02 {
            place_prop(scene, c2, Vec3::new(10.55, SIDEWALK_Y, -11.02), 0.16, 1.0);
            place_prop(scene, c2, Vec3::new(-10.02, SIDEWALK_Y, -9.42), 0.15, 1.0);
        }
        if let Some(tb) = &toolbox {
            place_prop(scene, tb, Vec3::new(10.18, SIDEWALK_Y, -10.58), 0.42, 1.0);
            place_prop(scene, tb, Vec3::new(-10.10, SIDEWALK_Y, -10.72), 0.42, 1.0);
        }
        if let Some(jc) = &jerrycan {
            place_prop(scene, jc, Vec3::new(10.92, SIDEWALK_Y, -11.22), -0.18, 1.0);
            place_prop(scene, jc, Vec3::new(-10.68, SIDEWALK_Y, -9.12), 0.20, 1.0);
        }
        // Ramen shop delivery crates by the rear wall.
        if let Some(c1) = &crate_01 {
            place_prop(scene, c1, Vec3::new(-10.28, SIDEWALK_Y, -7.18), 0.28, 0.95);
        }
        if let Some(c2) = &crate_02 {
            place_prop(scene, c2, Vec3::new(-11.02, SIDEWALK_Y, -7.15), -0.12, 0.90);
        }
    }
    if let Some(sl) = &street_lamp {
        let lx = 24.95f32;
        let lz = -18.48f32;
        place_prop(scene, sl, Vec3::new(lx, 0.0, lz), -0.3, 1.0);
        // Warm bulb glow inside the heritage lantern.
        meshes.emit_warm.box_(Vec3::new(lx, 3.55, lz), Vec3::new(0.075, 0.10, 0.075), [1.0, 0.86, 0.66, 1.0]);
        scene.add_light(Light::point(Vec3::new(lx, 3.48, lz), [1.0, 0.66, 0.36], 2.4, 7.0));
    }

    // --- Wall-mounted rusted AC condenser units along the alley walls (y = 2.55..3.25, brackets + conduits). ---
    for (x, y) in [(11.35f32, 2.62f32), (15.55, 3.02), (22.55, 2.72)] {
        mount_ac_z(renderer, scene, meshes, &aircon, x, y, ALLEY_Z_NORTH, -1.0, 0.0);
    }
    for (x, y) in [(13.35f32, 2.84f32), (17.95, 2.58), (23.75, 3.12)] {
        mount_ac_z(renderer, scene, meshes, &aircon, x, y, ALLEY_Z_SOUTH, 1.0, 0.0);
    }
    mount_ac_x(scene, meshes, &aircon, ALLEY_X_END, 2.95, -21.35, -1.0);
    // One rusted AC unit on the right street facade above the utility box.
    {
        if let Some(p) = &aircon {
            let yaw = if AC_FRONT_IS_PLUS_Z { -std::f32::consts::FRAC_PI_2 } else { std::f32::consts::FRAC_PI_2 };
            let base = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(8.8 - 0.193, 4.95, -14.35));
            place_prop_xf(scene, p, base);
            let ac_bottom = 4.95 + AC_BODY_BOTTOM_OFFSET;
            for sz in [-0.31f32, 0.31] {
                meshes.steel_dark.box_(Vec3::new(8.8 - 0.19, ac_bottom + 0.004 - 0.028, -14.35 + sz), Vec3::new(0.20, 0.028, 0.035), [0.52, 0.55, 0.62, 1.0]);
                meshes.steel_dark.box_(Vec3::new(8.8 - 0.035, ac_bottom - 0.20, -14.35 + sz), Vec3::new(0.025, 0.22, 0.035), [0.52, 0.55, 0.62, 1.0]);
                add_rod(&mut meshes.steel_dark, Vec3::new(8.76, ac_bottom - 0.38, -14.35 + sz), Vec3::new(8.44, ac_bottom - 0.03, -14.35 + sz), 0.022, [0.52, 0.55, 0.62, 1.0]);
            }
            add_cylinder_between(&mut meshes.metal, Vec3::new(8.75, 5.9, -13.83), Vec3::new(8.75, 6.4, -13.83), 0.026, 8, [0.62, 0.66, 0.74, 1.0]);
        }
    }
    // A second wall AC on the left hero facade above the ramen shop.
    {
        if let Some(p) = &aircon {
            let yaw = if AC_FRONT_IS_PLUS_Z { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 };
            let base = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(-(8.8 - 0.193), 6.35, -10.35));
            place_prop_xf(scene, p, base);
            let ac_bottom = 6.35 + AC_BODY_BOTTOM_OFFSET;
            for sz in [-0.31f32, 0.31] {
                meshes.steel_dark.box_(Vec3::new(-(8.8 - 0.19), ac_bottom + 0.004 - 0.028, -10.35 + sz), Vec3::new(0.20, 0.028, 0.035), [0.52, 0.55, 0.62, 1.0]);
                meshes.steel_dark.box_(Vec3::new(-(8.8 - 0.035), ac_bottom - 0.20, -10.35 + sz), Vec3::new(0.025, 0.22, 0.035), [0.52, 0.55, 0.62, 1.0]);
                add_rod(&mut meshes.steel_dark, Vec3::new(-8.76, ac_bottom - 0.38, -10.35 + sz), Vec3::new(-8.44, ac_bottom - 0.03, -10.35 + sz), 0.022, [0.52, 0.55, 0.62, 1.0]);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Cobra-head boulevard streetlamps + catenary cables
// ------------------------------------------------------------------------------------------------

fn build_street_lamp(scene: &mut Scene, meshes: &mut StaticMeshSet, side: f32, z: f32) {
    let pole_x = side * 5.72;
    let base_y = SIDEWALK_Y;
    let tint = [0.62, 0.66, 0.74, 1.0];
    // Base plinth + fluted pole.
    meshes.steel_dark.bevel(Vec3::new(pole_x, base_y + 0.26, z), Vec3::new(0.23, 0.26, 0.23), 0.045, tint);
    meshes.steel_dark.cylinder(Vec3::new(pole_x, base_y + 0.86, z), 0.135, 0.70, 14, Quat::IDENTITY, tint);
    meshes.steel_dark.cylinder(Vec3::new(pole_x, base_y + 4.05, z), 0.092, 5.70, 14, Quat::IDENTITY, tint);
    // Gooseneck arm curving over the road.
    let arm_pts = [
        Vec3::new(pole_x, base_y + 6.86, z),
        Vec3::new(pole_x - side * 0.48, base_y + 7.16, z),
        Vec3::new(pole_x - side * 1.02, base_y + 7.28, z),
        Vec3::new(pole_x - side * 1.55, base_y + 7.24, z),
        Vec3::new(pole_x - side * 1.93, base_y + 7.10, z),
    ];
    for w in arm_pts.windows(2) {
        add_cylinder_between(&mut meshes.steel_dark, w[0], w[1], 0.058, 10, tint);
    }
    // Sleek dark cobra-head housing + emissive sodium lens.
    let head_x = pole_x - side * 1.98;
    let head_y = base_y + 7.08;
    meshes.steel_dark.bevel_xf(Vec3::new(head_x, head_y, z), Vec3::new(0.44, 0.085, 0.195), 0.045, Quat::from_rotation_z(side * -0.06), [0.52, 0.56, 0.64, 1.0]);
    meshes.steel_dark.bevel(Vec3::new(head_x - side * 0.08, head_y + 0.01, z), Vec3::new(0.22, 0.11, 0.15), 0.035, [0.50, 0.54, 0.62, 1.0]);
    meshes.emit_sodium.box_(Vec3::new(head_x, head_y - 0.088, z), Vec3::new(0.28, 0.012, 0.13), [1.0, 0.94, 0.84, 1.0]);
    let dir = Vec3::new(-side * 0.06, -1.0, 0.0).normalize();
    let mut l = Light::spot(Vec3::new(head_x, head_y - 0.12, z), dir, 0.36, 0.86, [1.0, 0.72, 0.42], 62.0, 26.0);
    l.casts_shadow = true;
    scene.add_light(l);
}

fn build_cables(meshes: &mut StaticMeshSet) {
    let tint = [0.20, 0.21, 0.24, 1.0];
    // Spanning boulevard overhead power/fiber catenaries (sagging between opposite facades).
    let spans: [(f32, f32, f32, f32, f32); 6] = [
        (-7.5, -4.0, 7.6, 8.0, 0.7),
        (-19.5, -22.5, 8.4, 7.3, 0.9),
        (-33.0, -31.0, 9.2, 8.8, 0.75),
        (-52.5, -53.5, 8.0, 8.6, 0.85),
        (-61.0, -64.0, 9.8, 9.0, 0.8),
        (-66.5, -69.0, 8.2, 8.8, 0.65),
    ];
    for (z_a, z_b, y_a, y_b, sag) in spans {
        add_cable(&mut meshes.steel_dark, Vec3::new(-8.76, y_a, z_a), Vec3::new(8.76, y_b, z_b), sag, 0.022, 16, tint);
    }
    // Secondary thinner lines near the hero shop / alley mouth.
    add_cable(&mut meshes.steel_dark, Vec3::new(-8.76, 6.6, -8.8), Vec3::new(8.76, 7.2, -10.2), 0.55, 0.016, 14, tint);
    add_cable(&mut meshes.steel_dark, Vec3::new(-8.76, 7.1, -6.4), Vec3::new(8.4, 5.9, -16.4), 0.85, 0.014, 16, tint);
    // Alley cables between the two walls.
    let alley_tint = [0.17, 0.18, 0.20, 1.0];
    for (x, y, sag) in [(12.2f32, 4.4f32, 0.35f32), (14.8, 5.6, 0.45), (21.8, 4.9, 0.40), (24.6, 5.2, 0.35)] {
        add_cable(&mut meshes.steel_dark, Vec3::new(x, y, ALLEY_Z_NORTH - 0.04), Vec3::new(x + 0.5, y + 0.35, ALLEY_Z_SOUTH + 0.04), sag, 0.018, 10, alley_tint);
    }
    // Long low drooping cable along the alley from the entrance toward the end wall.
    add_cable(&mut meshes.steel_dark, Vec3::new(8.84, 4.55, ALLEY_Z_NORTH - 0.12), Vec3::new(27.96, 4.1, ALLEY_Z_SOUTH + 0.12), 0.55, 0.020, 18, alley_tint);
}

// ------------------------------------------------------------------------------------------------
// Metro viaduct + distant stepped skyline
// ------------------------------------------------------------------------------------------------

fn build_viaduct(scene: &mut Scene, meshes: &mut StaticMeshSet, sig: &SignageMaterials) {
    let z = VIADUCT_Z;
    let deck_half_x = 13.5f32;
    let steel_tint = [0.52, 0.56, 0.64, 1.0];
    let conc_tint = [0.70, 0.73, 0.79, 1.0];
    // Beveled concrete deck slab (top at 7.72, underside 7.12).
    let deck = beveled_viaduct_deck(Vec3::new(deck_half_x, 0.30, 2.05), 0.12);
    meshes.concrete.append_tinted(&deck, &Mat4::from_translation(Vec3::new(0.0, 7.42, z)), conc_tint);
    // Riveted steel plate girders below the deck (bottom flange at 6.22 m clearance).
    for zg in [-1.28f32, -0.44, 0.44, 1.28] {
        meshes.steel_dark.box_(Vec3::new(0.0, 6.67, z + zg), Vec3::new(deck_half_x, 0.40, 0.12), steel_tint);
        meshes.steel_dark.box_(Vec3::new(0.0, 6.27, z + zg), Vec3::new(deck_half_x, 0.055, 0.22), [0.48, 0.52, 0.60, 1.0]);
        meshes.steel_dark.box_(Vec3::new(0.0, 7.07, z + zg), Vec3::new(deck_half_x, 0.050, 0.22), [0.48, 0.52, 0.60, 1.0]);
        let mut rx = -deck_half_x + 0.7;
        while rx < deck_half_x - 0.4 {
            meshes.steel_dark.box_(Vec3::new(rx, 6.67, z + zg), Vec3::new(0.035, 0.38, 0.20), [0.46, 0.50, 0.58, 1.0]);
            rx += 1.45;
        }
    }
    // Chamfered piers + caps on sidewalk edges and in the cross corridor.
    for px in [-6.85f32, 6.85, -11.4, 11.4] {
        let pillar = beveled_pillar(Vec3::new(0.62, 2.90, 0.78), 0.09);
        meshes.concrete.append_tinted(&pillar, &Mat4::from_translation(Vec3::new(px, 2.90, z)), [0.64, 0.67, 0.74, 1.0]);
        meshes.concrete.bevel(Vec3::new(px, 6.01, z), Vec3::new(0.84, 0.21, 1.18), 0.055, [0.60, 0.63, 0.70, 1.0]);
        meshes.concrete.box_(Vec3::new(px, 0.42, z), Vec3::new(0.72, 0.26, 0.88), [0.56, 0.59, 0.66, 1.0]);
    }
    // Concrete parapets + steel safety railing + catenary masts on top.
    for zp in [z - 1.92, z + 1.92] {
        meshes.concrete.box_(Vec3::new(0.0, 8.13, zp), Vec3::new(deck_half_x, 0.41, 0.11), conc_tint);
        meshes.concrete.bevel(Vec3::new(0.0, 8.58, zp), Vec3::new(deck_half_x + 0.04, 0.07, 0.16), 0.025, [0.68, 0.71, 0.78, 1.0]);
        let mut px = -deck_half_x + 1.0;
        while px <= deck_half_x - 1.0 {
            meshes.steel_dark.box_(Vec3::new(px, 9.02, zp), Vec3::new(0.035, 0.44, 0.035), [0.50, 0.54, 0.62, 1.0]);
            px += 2.2;
        }
        meshes.steel_dark.box_(Vec3::new(0.0, 9.45, zp), Vec3::new(deck_half_x - 0.6, 0.032, 0.032), [0.50, 0.54, 0.62, 1.0]);
        meshes.steel_dark.box_(Vec3::new(0.0, 9.10, zp), Vec3::new(deck_half_x - 0.6, 0.024, 0.024), [0.50, 0.54, 0.62, 1.0]);
    }
    for px in [-6.0f32, 6.0] {
        meshes.steel_dark.box_(Vec3::new(px, 9.6, z - 1.4), Vec3::new(0.09, 1.1, 0.09), [0.45, 0.48, 0.56, 1.0]);
        meshes.steel_dark.box_(Vec3::new(px, 10.55, z - 1.4), Vec3::new(0.75, 0.045, 0.045), [0.45, 0.48, 0.56, 1.0]);
    }
    // Underside maintenance fixtures (unlit cool-white strips) + wash lights.
    for lx in [-3.2f32, 0.0, 3.2] {
        meshes.steel_dark.box_(Vec3::new(lx, 7.06, z), Vec3::new(0.52, 0.06, 0.12), [0.42, 0.45, 0.52, 1.0]);
        meshes.emit_white_cool.box_(Vec3::new(lx, 7.005, z), Vec3::new(0.44, 0.012, 0.085), [0.92, 0.96, 1.0, 1.0]);
    }
    for lx in [-2.6f32, 2.6] {
        // Trimmed far under-viaduct fill so the archway stays moody/dark instead of milky haze.
        scene.add_light(Light::point(Vec3::new(lx, 6.15, z), [0.76, 0.86, 1.0], 3.1, 9.8));
    }
    // TRANSIT sign mounted on the viaduct fascia facing the boulevard camera (+Z).
    if sig.sign_mat.is_some() {
        add_sign_square(meshes, &sig.layout, Vec3::new(0.0, 7.42, z + 2.05 + 0.09), Vec3::new(0.0, 0.0, 1.0), 1.85, 4);
        meshes.steel_dark.box_(Vec3::new(0.0, 6.45, z + 2.10), Vec3::new(1.05, 0.06, 0.06), [0.52, 0.55, 0.62, 1.0]);
    }
}

fn add_tower(
    meshes: &mut StaticMeshSet,
    cell: &mut u32,
    x: f32,
    z: f32,
    w: f32,
    d: f32,
    h: f32,
    tiers: usize,
    brick_style: bool,
    seed: u32,
) {
    let mut base_y = 0.0f32;
    let mut cur_w = w;
    let mut cur_d = d;
    let mut cur_x = x;
    let tiers = tiers.max(2);
    let fracs = [0.50f32, 0.24, 0.16, 0.10];
    for t in 0..tiers {
        let th = h * fracs[t.min(fracs.len() - 1)];
        let zc = z;
        let tint = if brick_style {
            [0.34 + 0.05 * hash01(seed + t as u32), 0.32, 0.35, 1.0]
        } else {
            [0.30 + 0.05 * hash01(seed + t as u32 * 3), 0.34, 0.42, 1.0]
        };
        if brick_style {
            meshes.brick.box_(Vec3::new(cur_x, base_y + th * 0.5, zc), Vec3::new(cur_w * 0.5, th * 0.5, cur_d * 0.5), tint);
        } else {
            meshes.concrete.box_(Vec3::new(cur_x, base_y + th * 0.5, zc), Vec3::new(cur_w * 0.5, th * 0.5, cur_d * 0.5), tint);
        }
        // Window grid via InteriorGlass cells on the +Z face (camera-facing) and +X/-X flanks.
        let cols_f = (cur_w / 3.3).round().max(2.0);
        let rows_f = (th / 3.4).round().max(2.0);
        let cid = *cell as f32;
        *cell += cols_f as u32 + 2;
        let uv_f = [cid, 0.0, cid + cols_f, rows_f];
        add_wall_quad_z(&mut meshes.ig_skyline.data, zc + cur_d * 0.5 + 0.03, 1.0, cur_x, base_y + th * 0.5, cur_w - 0.9, th - 0.9, uv_f, true, [1.0; 4]);
        if (x - cur_x).abs() < 12.0 || t == 0 {
            let cols_s = (cur_d / 3.3).round().max(2.0);
            let cid2 = *cell as f32;
            *cell += cols_s as u32 + 2;
            let uv_s = [cid2, 0.0, cid2 + cols_s, rows_f];
            add_wall_quad_x(&mut meshes.ig_skyline.data, cur_x + cur_w * 0.5 + 0.03, 1.0, base_y + th * 0.5, zc, cur_d - 0.9, th - 0.9, uv_s, true, [1.0; 4]);
            let cid3 = *cell as f32;
            *cell += cols_s as u32 + 2;
            let uv_s3 = [cid3, 0.0, cid3 + cols_s, rows_f];
            add_wall_quad_x(&mut meshes.ig_skyline.data, cur_x - cur_w * 0.5 - 0.03, -1.0, base_y + th * 0.5, zc, cur_d - 0.9, th - 0.9, uv_s3, true, [1.0; 4]);
        }
        base_y += th;
        cur_x += (hash01(seed + t as u32 * 7) - 0.5) * cur_w * 0.10;
        cur_w *= 0.80;
        cur_d *= 0.80;
    }
    // Stepped crown mast + red aviation beacon.
    let mast_h = 5.0 + 4.0 * hash01(seed ^ 0x33aa);
    meshes.steel_dark.cylinder(Vec3::new(cur_x, base_y + mast_h * 0.5, z), 0.22, mast_h, 8, Quat::IDENTITY, [0.30, 0.32, 0.38, 1.0]);
    meshes.emit_tail.box_(Vec3::new(cur_x, base_y + mast_h + 0.2, z), Vec3::new(0.14, 0.14, 0.14), [0.55, 0.55, 0.55, 1.0]);
}

fn build_midblocks_and_skyline(meshes: &mut StaticMeshSet, cell: &mut u32) {
    // Low mid-distance urban filler blocks between the street canyon and the skyline.
    let mids: [(f32, f32, f32, f32, f32, u32); 8] = [
        (-26.0, -84.0, 16.0, 12.0, 24.0, 3),
        (24.0, -83.0, 15.0, 12.0, 22.0, 4),
        (-10.0, -88.0, 14.0, 12.0, 30.0, 5),
        (11.0, -90.0, 13.0, 12.0, 27.0, 6),
        (-42.0, -82.0, 18.0, 14.0, 20.0, 7),
        (43.0, -80.0, 16.0, 14.0, 26.0, 8),
        (-20.0, -100.0, 20.0, 18.0, 38.0, 9),
        (22.0, -102.0, 18.0, 16.0, 34.0, 10),
    ];
    for (i, (x, z, w, d, h, seed)) in mids.iter().enumerate() {
        add_tower(meshes, cell, *x, *z, *w, *d, *h, if i < 4 { 2 } else { 3 }, i % 2 == 0, *seed);
    }
    // Distant skyline towers: 10 varied tall, set-back, stepped-crown silhouettes.
    let towers: [(f32, f32, f32, f32, f32, usize, bool, u32); 10] = [
        (-16.0, -112.0, 18.0, 16.0, 64.0, 2, false, 21),
        (10.0, -120.0, 20.0, 18.0, 78.0, 3, true, 22),
        (-34.0, -134.0, 26.0, 22.0, 96.0, 3, false, 23),
        (28.0, -132.0, 22.0, 20.0, 84.0, 2, true, 24),
        (-4.0, -150.0, 24.0, 24.0, 112.0, 4, false, 25),
        (48.0, -106.0, 18.0, 18.0, 62.0, 2, false, 26),
        (-54.0, -104.0, 20.0, 18.0, 68.0, 2, true, 27),
        (56.0, -150.0, 24.0, 22.0, 98.0, 3, false, 28),
        (-42.0, -168.0, 28.0, 24.0, 116.0, 3, true, 29),
        (20.0, -180.0, 30.0, 26.0, 122.0, 4, false, 30),
    ];
    for (x, z, w, d, h, tiers, brick, seed) in towers {
        add_tower(meshes, cell, x, z, w, d, h, tiers, brick, seed);
    }
}

// ------------------------------------------------------------------------------------------------
// Street markings & alpha-cutout decals
// ------------------------------------------------------------------------------------------------

fn push_atlas_ground(mesh: &mut MeshData, layout: &SignageAtlasLayout, slot: usize, cx: f32, cz: f32, wx: f32, wz: f32, yaw: f32, y: f32, tint: [f32; 4]) {
    let [u0, v0, u1, v1] = layout.uv_for_slot(slot);
    let rot = Mat4::from_rotation_y(yaw);
    let base = mesh.positions.len() as u32;
    for (iz, fz) in [0.0f32, 1.0].iter().enumerate() {
        for (ix, fx) in [0.0f32, 1.0].iter().enumerate() {
            let lx = (*fx - 0.5) * wx;
            let lz = (*fz - 0.5) * wz;
            let w = rot.transform_point3(Vec3::new(lx, 0.0, lz));
            mesh.positions.push([cx + w.x, y, cz + w.z]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
            mesh.uvs.push([u0 + fx * (u1 - u0), v0 + fz * (v1 - v0)]);
            mesh.colors.push(tint);
            let _ = (ix, iz);
        }
    }
    // Vertices: 0=(fx0,fz0), 1=(fx1,fz0), 2=(fx0,fz1), 3=(fx1,fz1). CCW from +Y.
    mesh.indices.extend_from_slice(&[base, base + 2, base + 3, base, base + 3, base + 1]);
}

fn push_decal_ground_rect(mesh: &mut MeshData, rect: [f32; 4], cx: f32, cz: f32, wx: f32, wz: f32, yaw: f32, y: f32, tint: [f32; 4]) {
    let [u0, v0, u1, v1] = rect;
    let rot = Mat4::from_rotation_y(yaw);
    let base = mesh.positions.len() as u32;
    for (fz, fx) in [(0.0f32, 0.0f32), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
        let lx = (fx - 0.5) * wx;
        let lz = (fz - 0.5) * wz;
        let w = rot.transform_point3(Vec3::new(lx, 0.0, lz));
        mesh.positions.push([cx + w.x, y, cz + w.z]);
        mesh.normals.push([0.0, 1.0, 0.0]);
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push([u0 + fx * (u1 - u0), v0 + fz * (v1 - v0)]);
        mesh.colors.push(tint);
    }
    mesh.indices.extend_from_slice(&[base, base + 2, base + 3, base, base + 3, base + 1]);
}

fn build_markings(meshes: &mut StaticMeshSet, sig: &SignageMaterials) {
    if sig.marking_mat.is_none() {
        return;
    }
    let layout = SignageAtlasLayout::grid(4, 4, [1.0; 3]);
    let y = 0.005f32;
    let tint = [1.0f32; 4];
    let m = &mut meshes.markings.data;
    // Double-yellow centerline down the boulevard (broken around the crosswalk + viaduct).
    for zc in [9.0f32, 3.4, -2.2, -7.8, -13.4, -19.0, -24.6, -30.2, -35.8, -51.2, -57.0, -62.8, -68.6, -73.0] {
        push_atlas_ground(m, &layout, 6, 0.0, zc, 0.62, 5.5, 0.0, y, tint);
    }
    // Dashed white lane lines (outer of the travel lanes, avoiding the parked coupe zone).
    for lx in [-3.55f32, 3.55] {
        for zc in [-26.5f32, -33.5, -52.0, -59.0, -66.0, -72.5] {
            push_atlas_ground(m, &layout, 7, lx, zc, 0.44, 5.6, 0.0, y, tint);
        }
    }
    // Zebra crosswalk across the boulevard ahead of the viaduct.
    push_atlas_ground(m, &layout, 0, 0.0, -39.8, 9.4, 3.05, 0.0, y, tint);
    // Stop bars for both travel directions (right lane heads -Z, left lane heads +Z).
    push_atlas_ground(m, &layout, 8, 1.9, -37.6, 3.55, 0.52, 0.0, y, tint);
    push_atlas_ground(m, &layout, 8, -1.9, -42.4, 3.55, 0.52, 0.0, y, tint);
    // Lane arrows: right lane straight/straight-left toward -Z, left lane mirrored toward +Z.
    push_atlas_ground(m, &layout, 1, 1.75, -33.0, 0.95, 2.9, 0.0, y, tint);
    push_atlas_ground(m, &layout, 4, -1.75, -51.5, 0.95, 2.9, std::f32::consts::PI, y, tint);
    push_atlas_ground(m, &layout, 1, 1.75, -56.0, 0.95, 2.9, 0.0, y, tint);
    push_atlas_ground(m, &layout, 2, -1.75, -62.0, 0.95, 2.9, std::f32::consts::PI, y, tint);
    // Parking P / bike lane hint near the curb further down the street.
    push_atlas_ground(m, &layout, 12, 4.35, -31.0, 0.85, 1.25, 0.0, y, tint);
    push_atlas_ground(m, &layout, 13, -4.32, -46.0, 0.80, 2.2, 0.0, y, tint);
}

/// Organic, nearly flush asphalt repair patch (follows surface at y + 1.5 mm, irregular outline, subtle tint)
/// so resurfaced tar strips never read as floating sharp-edged black rectangles.
fn add_flush_asphalt_patch(mesh: &mut MeshData, cx: f32, cz: f32, wx: f32, wz: f32, yaw: f32, seed: u32, tint: [f32; 4]) {
    let y = 0.0016f32;
    let segs = 22usize;
    let rot = Quat::from_rotation_y(yaw);
    let n_ring = segs;
    let base = mesh.positions.len() as u32;
    // Center vertex.
    mesh.positions.push([cx, y, cz]);
    mesh.normals.push([0.0, 1.0, 0.0]);
    mesh.tangents.push([0.0, 0.0, 1.0, 1.0]);
    mesh.uvs.push([cz, cx]);
    mesh.colors.push(tint);
    let mut ring = Vec::with_capacity(segs);
    for k in 0..segs {
        let a = std::f32::consts::TAU * k as f32 / segs as f32;
        let jitter = 0.82 + 0.30 * hash01(seed.wrapping_mul(131).wrapping_add(k as u32 * 17)) + 0.06 * (a * 3.0).sin();
        let lx = a.cos() * wx * 0.5 * jitter;
        let lz = a.sin() * wz * 0.5 * jitter;
        let w = rot * Vec3::new(lx, 0.0, lz);
        let p = Vec3::new(cx + w.x, y, cz + w.z);
        mesh.positions.push(p.to_array());
        mesh.normals.push([0.0, 1.0, 0.0]);
        mesh.tangents.push([0.0, 0.0, 1.0, 1.0]);
        mesh.uvs.push([p.z, p.x]);
        mesh.colors.push(tint);
        ring.push(p);
    }
    let _ = n_ring;
    for k in 0..segs {
        let a = ring[k];
        let b = ring[(k + 1) % segs];
        // Fan triangle oriented so its geometric normal faces +Y.
        let cross = (a - Vec3::new(cx, y, cz)).cross(b - Vec3::new(cx, y, cz));
        let i1 = base + 1 + k as u32;
        let i2 = base + 1 + ((k + 1) % segs) as u32;
        if cross.y >= 0.0 {
            mesh.indices.extend_from_slice(&[base, i1, i2]);
        } else {
            mesh.indices.extend_from_slice(&[base, i2, i1]);
        }
    }
}

fn build_decals(meshes: &mut StaticMeshSet, decals: &Option<DecalAtlas>, bay_infos: &[BayInfo]) {
    let Some(atlas) = decals else { return };
    let r = |name: &str, idx: usize| decal_rect(&atlas.rects, name, idx);
    let tint = [1.0f32; 4];

    // --- Pier-mounted posters & stickers on the building facades (6 mm proud of the beveled piers). ---
    for info in bay_infos {
        let side = info.side;
        let pier_x = side * 8.70 - side * 0.006;
        let nx = -side;
        let b = info.bldg;
        // Explicit hero placements (L2 ramen shop / L2 shutter bay / R2 near the parked coupe).
        if b == 1 {
            if info.center < -3.0 && info.center > -7.4 {
                // Hero concrete pier between the ramen shop and the shutter bay (shot 4): stacked torn
                // MIDNIGHT CIRCUIT gig poster + METROLINE 9 transit poster with fleet/bilingual stickers.
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 2.08, info.pier_after, 0.58, 0.58, r("poster_concert_01", 0), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.46, info.pier_after, 0.50, 0.50, r("poster_transit_02", 1), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.06, info.pier_after, 0.26, 0.26, r("sticker_no_parking", 5), false, tint);
            }
            if info.center < -9.0 && info.center > -11.0 {
                // Next pier down the block: high-voltage + sector stickers in the second warm grazing pool.
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.92, info.pier_after, 0.30, 0.30, r("sticker_high_voltage", 4), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.46, info.pier_after, 0.34, 0.30, r("sticker_sector_04", 6), false, tint);
            }
            if matches!(info.kind, BayKind::Shutter { .. }) {
                // Torn DANGER HIGH VOLTAGE poster + stencil on the half-closed shutter slats (clear of the
                // pier occlusion line from the shot 4 camera).
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.50, info.center - 0.38, 0.62, 0.62, r("poster_danger_04", 3), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.10, info.center - 1.02, 0.50, 0.50, r("stencil_D07", 7), false, tint);
            }
            if matches!(info.kind, BayKind::GlassShop { .. }) && info.center < -12.5 {
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.82, info.pier_after, 0.56, 0.56, r("stencil_B12", 8), false, tint);
            }
        } else if b == 0 {
            if matches!(info.kind, BayKind::Shutter { .. }) {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.48, info.center, 0.60, 0.60, r("poster_transit_02", 1), false, tint);
            }
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.38, info.pier_after, 0.30, 0.30, r("sticker_no_parking", 5), false, tint);
        } else if b == 2 {
            if matches!(info.kind, BayKind::Shutter { .. }) {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 1.92, info.center, 0.62, 0.62, r("poster_bulletin_03", 2), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 1.20, info.center, 0.40, 0.31, r("sticker_high_voltage", 4), false, tint);
            }
        } else if b == 3 {
            if matches!(info.kind, BayKind::Shutter { .. }) {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.50, info.center, 0.58, 0.58, r("poster_danger_04", 3), false, tint);
            }
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.35, info.pier_after, 0.40, 0.29, r("sticker_sector_04", 6), false, tint);
        } else if b == 6 {
            // Right side R1.
            if matches!(info.kind, BayKind::Shutter { .. }) {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.48, info.center, 0.58, 0.58, r("poster_concert_01", 0), false, tint);
            }
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.86, info.pier_after, 0.58, 0.58, r("poster_bulletin_03", 2), false, tint);
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.24, info.pier_before, 0.34, 0.34, r("sticker_no_parking", 5), false, tint);
        } else if b == 7 {
            // Right side R2 (hero car / utility box bay).
            if matches!(info.kind, BayKind::Shutter { .. }) {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.55, info.center - 0.62, 0.64, 0.64, r("poster_transit_02", 1), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.48, info.center + 0.55, 0.54, 0.54, r("stencil_B12", 8), false, tint);
            }
            if matches!(info.kind, BayKind::GlassShop { .. }) && info.center > -8.5 {
                // Sticker on the dark reflective glass storefront near the car.
                add_wall_quad_x(&mut meshes.decals.data, side * 9.43 - side * 0.006, nx, 1.62, info.center + 0.85, 0.34, 0.34, r("sticker_no_parking", 5), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.88, info.pier_after, 0.60, 0.60, r("poster_danger_04", 3), false, tint);
                add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.28, info.pier_after, 0.38, 0.30, r("sticker_high_voltage", 4), false, tint);
            }
        } else if b == 8 {
            // Right side R4.
            if matches!(info.kind, BayKind::Shutter { covered, .. } if covered < 0.8) {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.52, info.center, 0.60, 0.60, r("poster_concert_01", 0), false, tint);
            }
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.85, info.pier_after, 0.58, 0.58, r("poster_bulletin_03", 2), false, tint);
        } else if b == 9 {
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.84, info.pier_after, 0.58, 0.58, r("poster_transit_02", 1), false, tint);
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.26, info.pier_after, 0.38, 0.29, r("sticker_sector_04", 6), false, tint);
        } else if b == 10 {
            if matches!(info.kind, BayKind::Shutter { .. }) {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 2.52, info.center, 0.56, 0.56, r("poster_danger_04", 3), false, tint);
            }
        } else if b == 4 || b == 5 {
            if matches!(info.kind, BayKind::Shutter { .. }) && info.center > -58.0 {
                add_wall_quad_x(&mut meshes.decals.data, side * 9.391, nx, 1.95, info.center, 0.58, 0.58, r("poster_bulletin_03", 2), false, tint);
            }
            add_wall_quad_x(&mut meshes.decals.data, pier_x, nx, 1.30, info.pier_after, 0.38, 0.30, r("sticker_high_voltage", 4), false, tint);
        }
    }

    // --- Alley wall decals (north wall z = -18 facing -Z; south wall z = -22.8 facing +Z). ---
    let zn = ALLEY_Z_NORTH - 0.012;
    let zs = ALLEY_Z_SOUTH + 0.006;
    let d = &mut meshes.decals.data;
    // North wall: near concrete flank (visible right side of shot 3) then far brick flank. All posters sit
    // in the clear viewing intervals between protruding pilasters.
    add_wall_quad_z(d, zn, -1.0, 12.92, 1.90, 0.52, 0.72, r("poster_concert_01", 0), false, tint);
    add_wall_quad_z(d, zn, -1.0, 12.92, 1.16, 0.36, 0.30, r("sticker_sector_04", 6), false, tint);
    add_wall_quad_z(d, zn, -1.0, 15.45, 1.95, 0.72, 0.72, r("poster_bulletin_03", 2), false, tint);
    add_wall_quad_z(d, zn, -1.0, 18.30, 1.66, 0.60, 0.60, r("stencil_D07", 7), false, tint);
    add_wall_quad_z(d, zn, -1.0, 21.90, 1.95, 0.85, 0.85, r("poster_transit_02", 1), false, tint);
    add_wall_quad_z(d, zn, -1.0, 21.85, 1.20, 0.36, 0.29, r("sticker_high_voltage", 4), false, tint);
    // South wall: foreground brick (SECTOR 04 graffiti + DANGER HIGH VOLTAGE poster + B12 stencil) then far flank.
    add_wall_quad_z(d, zs, 1.0, 12.95, 1.55, 0.92, 0.92, r("graffiti_tag_nocturne", 15), false, tint);
    add_wall_quad_z(d, zs, 1.0, 15.45, 2.02, 0.58, 0.62, r("poster_danger_04", 3), false, tint);
    add_wall_quad_z(d, zs, 1.0, 15.00, 1.35, 0.56, 0.56, r("stencil_B12", 8), false, tint);
    add_wall_quad_z(d, zs, 1.0, 18.25, 1.88, 0.66, 0.66, r("poster_bulletin_03", 2), false, tint);
    add_wall_quad_z(d, zs, 1.0, 21.65, 1.98, 0.82, 0.82, r("poster_transit_02", 1), false, tint);
    // End wall x = 28 facing -X (camera-facing brick wall in shot 3): crisp readable print cluster.
    let xe = ALLEY_X_END - 0.006;
    add_wall_quad_x(d, xe, -1.0, 1.95, -20.65, 0.72, 0.72, r("poster_transit_02", 1), false, tint);
    add_wall_quad_x(d, xe, -1.0, 2.36, -21.85, 0.76, 0.76, r("poster_danger_04", 3), false, tint);
    add_wall_quad_x(d, xe, -1.0, 1.42, -21.72, 0.54, 0.54, r("stencil_D07", 7), false, tint);
    add_wall_quad_x(d, xe, -1.0, 2.42, -19.85, 0.38, 0.30, r("sticker_high_voltage", 4), false, tint);
    add_wall_quad_x(d, xe, -1.0, 1.42, -19.55, 0.36, 0.30, r("sticker_sector_04", 6), false, tint);

    // --- Ground decals: storm grates in the gutters + tar patch strips. ---
    let r_grate = r("storm_grate", 14);
    for (gx, gz) in [(-4.52f32, -3.5f32), (4.52, -8.6), (-4.52, -21.5), (4.52, -28.8), (-4.52, -36.8), (4.52, -51.0), (-4.52, -58.0), (4.52, -66.0)] {
        push_decal_ground_rect(&mut meshes.decals.data, r_grate, gx, gz, 0.64, 0.64, 0.0, 0.006, tint);
    }
    push_decal_ground_rect(&mut meshes.decals.data, r_grate, 15.5, -22.45, 0.62, 0.62, 0.0, 0.012, tint);
    push_decal_ground_rect(&mut meshes.decals.data, r_grate, 23.0, -22.45, 0.62, 0.62, 0.0, 0.012, tint);
    // Subtle flush asphalt resurfacing patches replace the old floating dark tar_patch_strip decals.
    let patch_tint = [0.86, 0.88, 0.92, 1.0];
    for (tx, tz, w, d, yaw, seed) in [
        (-1.35f32, -12.2f32, 2.30f32, 0.78f32, 0.35f32, 11u32),
        (1.25, -24.2, 1.90, 0.70, -0.25, 17),
        (0.4, -53.2, 2.20, 0.75, 0.15, 23),
        (-1.4, -64.5, 1.85, 0.68, -0.30, 29),
        (14.75, -20.82, 1.95, 0.72, 0.55, 37),
        (22.45, -21.15, 1.70, 0.66, -0.42, 41),
    ] {
        add_flush_asphalt_patch(&mut meshes.asphalt.data, tx, tz, w, d, yaw, seed, patch_tint);
    }
}

// ------------------------------------------------------------------------------------------------
// World orchestration
// ------------------------------------------------------------------------------------------------

fn build_world(
    renderer: &mut Renderer,
    scene: &mut Scene,
    meshes: &mut StaticMeshSet,
    palette: &mut Palette,
    signage: &SignageMaterials,
    decals: &Option<DecalAtlas>,
) {
    let mut cell = 900u32;

    build_ground(meshes);
    // Dark ground continuation beyond the block toward the skyline.
    add_ground_quad(&mut meshes.asphalt.data, -90.0, 90.0, -195.0, Z_SOUTH - 5.5, -0.015, [0.50, 0.50, 0.55, 1.0]);

    // Buildings: ground floors, shops, awnings, upper facades.
    let specs = building_specs();
    let mut bay_infos = Vec::new();
    for (bi, spec) in specs.iter().enumerate() {
        build_ground_floor(scene, meshes, spec, bi, &mut bay_infos, &mut cell, signage);
        build_upper_facade(meshes, spec, bi, &mut cell);
    }

    // Projecting double-sided blade signs down the canyon.
    if signage.sign_mat.is_some() {
        add_blade_sign(meshes, &signage.layout, 1.0, 7.85, 5.25, -17.15, 1.12, 6, Some(6));
        add_blade_sign(meshes, &signage.layout, -1.0, 7.85, 6.35, -15.70, 1.20, 8, Some(8));
        add_blade_sign(meshes, &signage.layout, 1.0, 7.85, 5.65, -29.20, 1.02, 14, Some(14));
        add_blade_sign(meshes, &signage.layout, -1.0, 7.85, 6.85, -34.20, 1.12, 12, Some(12));
    }

    build_alley_shell(scene, meshes, &mut cell);
    build_viaduct(scene, meshes, signage);
    build_midblocks_and_skyline(meshes, &mut cell);

    // Cobra-head streetlamps alternating sides every ~18 m (modern gunmetal fixtures).
    let lamp_positions = [(-1.0f32, 8.0f32), (1.0, -11.5), (-1.0, -30.0), (1.0, -56.0), (-1.0, -69.0), (1.0, -84.0)];
    for (side, z) in lamp_positions {
        build_street_lamp(scene, meshes, side, z);
    }
    build_cables(meshes);

    // Hero storefront warm key spot under the ramen shop awning (shadowed, spills onto the wet pavers).
    {
        let mut spot = Light::spot(Vec3::new(-7.55, 3.25, -5.2), Vec3::new(0.38, -1.0, -0.05).normalize(), 0.45, 0.95, [1.0, 0.78, 0.48], 6.5, 10.0);
        spot.casts_shadow = true;
        scene.add_light(spot);
    }
    // Warm grazing wall-wash pools over the hero pier posters / stickers and the half-open shutter decals.
    {
        let aim1 = (Vec3::new(-8.76, 1.72, -7.98) - Vec3::new(-6.85, 3.05, -7.15)).normalize();
        scene.add_light(Light::spot(Vec3::new(-6.85, 3.05, -7.15), aim1, 0.66, 0.92, [1.0, 0.83, 0.58], 1.7, 8.0));
        let aim2 = (Vec3::new(-8.78, 1.90, -11.97) - Vec3::new(-6.95, 3.10, -10.90)).normalize();
        scene.add_light(Light::spot(Vec3::new(-6.95, 3.10, -10.90), aim2, 0.62, 0.92, [1.0, 0.80, 0.54], 1.15, 8.0));
        let aim3 = (Vec3::new(-9.37, 2.32, -10.36) - Vec3::new(-6.90, 3.05, -8.85)).normalize();
        scene.add_light(Light::spot(Vec3::new(-6.90, 3.05, -8.85), aim3, 0.60, 0.92, [1.0, 0.82, 0.56], 1.5, 7.5));
    }
    // Gentle cool/warm grazing light pools across the alley walls so posters & SECTOR 04 graffiti read sharp.
    {
        let aim_s = (Vec3::new(12.95, 1.55, -22.78) - Vec3::new(11.3, 2.55, -20.55)).normalize();
        scene.add_light(Light::spot(Vec3::new(11.3, 2.55, -20.55), aim_s, 0.72, 0.96, [0.72, 0.87, 1.0], 2.4, 9.5));
        let aim_n = (Vec3::new(12.92, 1.72, -18.01) - Vec3::new(11.3, 2.65, -20.65)).normalize();
        scene.add_light(Light::spot(Vec3::new(11.3, 2.65, -20.65), aim_n, 0.72, 0.96, [0.76, 0.88, 1.0], 2.2, 9.0));
        scene.add_light(Light::point(Vec3::new(16.0, 2.55, -20.4), [0.74, 0.86, 1.0], 1.3, 6.8));
    }

    // Street markings + decals.
    build_markings(meshes, signage);
    build_decals(meshes, decals, &bay_infos);

    // Photogrammetry props (auto-grounded, zero primitive stand-ins).
    build_props(renderer, scene, meshes, decals);

    // Hero parked multi-material clearcoat coupe (curbside right lane, angled -6 deg into the curb).
    let car_meshes = upload_car_meshes(renderer);
    let hero_xf = Mat4::from_rotation_translation(Quat::from_rotation_y(-6f32.to_radians()), Vec3::new(2.85, 0.0, -10.5));
    push_car(scene, &car_meshes, palette.car_paint, palette, hero_xf, true, 0.78);
    // Twin shadowed warm-white headlight spots skimming the wet asphalt ahead of the hero car.
    let car_fwd = (hero_xf.to_scale_rotation_translation().1 * Vec3::NEG_Z).normalize();
    for side_x in [-0.62f32, 0.62] {
        let local = Vec3::new(side_x, 0.61, -2.24);
        let pos = hero_xf.transform_point3(local);
        let dir = (car_fwd + Vec3::new(0.0, -0.085, 0.0)).normalize();
        let mut l = Light::spot(pos, dir, 0.28, 0.72, [1.0, 0.93, 0.82], 25.0, 22.0);
        l.casts_shadow = true;
        scene.add_light(l);
    }
    // Tight crimson taillight spill on the wet puddle behind the coupe.
    let tail_pos = hero_xf.transform_point3(Vec3::new(0.0, 0.40, 3.35));
    scene.add_light(Light::point(tail_pos, [1.0, 0.055, 0.06], 1.35, 6.0));
    // Two additional dark metallic clearcoat cars further down the boulevard for scale/depth.
    let car_b_xf = Mat4::from_rotation_translation(Quat::from_rotation_y(2f32.to_radians()), Vec3::new(-2.65, 0.0, -27.5));
    push_car(scene, &car_meshes, palette.car_paint_b, palette, car_b_xf, false, 0.45);
    let car_c_xf = Mat4::from_rotation_translation(Quat::from_rotation_y(178f32.to_radians()), Vec3::new(-2.55, 0.0, -53.0));
    push_car(scene, &car_meshes, palette.car_paint_c, palette, car_c_xf, false, 0.35);

    // Upload every static bucket as a small number of merged draw calls.
    upload_buckets(meshes, renderer, scene, palette, signage, decals);
}



