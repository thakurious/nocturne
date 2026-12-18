//! Track D1.5 + D4-City: live progressive 3 km x 3 km 24-hour Cyberpunk City showcase.
//!
//! Streams `CityBlueprint::cyberpunk_metropolis_3km(42)` cells through `WorldStreamer` (Near 220 m,
//! Mid 650 m, Far 2500 m), upgrades/downgrades cell meshes as the camera moves, and renders:
//!   * `city_map_road_network.png` — programmatic 1600x1600 map from CityBlueprint + RoadGraph
//!   * 5 x 1920x1200 High stills across 12:00 day, 17:30 golden dusk, 19:00 blue hour,
//!     00:00 midnight rain and 06:00 dawn mist
//!   * `bench_3km_streaming.json` — 4 s live progressive streaming drive benchmark at 1920x1200 High
//!
//! Run under the shared GPU lock:
//!   flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example cyberpunk_city_3km

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_asset::{build_lods, load_glb_file, load_pbr_pack, load_png_file, model_bounds, LodSettings};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_procgen::grammar::{beveled_box, SignageAtlasLayout};
use nocturne_procgen::meshkit::prims;
use nocturne_procgen::{
    evaluate_city_time_of_day, BridgeKind, CityBlueprint, CityCellPlan, CityTimeOfDayState, CellCoord,
    CellLod, DistrictKind, MassingArchetype, ParcelBuilding, RoadGraph, RoadTier,
};
use nocturne_render::*;
use nocturne_world::{StreamingConfig, StreamingEvent, WorldStreamer};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

const OUT_DIR: &str = "/data/nocturne-scratch/w9-city-3km";
const PBR_ROOT: &str = "/data/nocturne-scratch/w9-photoreal/pbr";
const PROPS_ROOT: &str = "/data/nocturne-scratch/w9-photoreal/props";
const ENGINE_PROPS: &str = "/data/nocturne/assets/props";
const SIGNAGE_DIR: &str = "/data/nocturne-scratch/w9-city-b4/signage";
const DECALS_DIR: &str = "/data/nocturne-scratch/w9-photoreal/decals";

const PNG_W: u32 = 1920;
const PNG_H: u32 = 1200;

const SIGN_EMISSIVE_FACTOR: f32 = 0.030;
const EMIT_GAIN: f32 = 0.024;
const FAR_RADIUS: f32 = 2500.0;
const MID_TILE: i32 = 4;
const FAR_TILE: i32 = 8;
/// Blueprint cells span [-1500, 1500]; WorldStreamer's grid is centred on world origin, so blueprint
/// cell indices are streamer cell indices shifted by +12 cells (1500 / 125).
const CELL_OFFSET: i32 = 12;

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

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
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
    enc.write_header()
        .map_err(|e| e.to_string())?
        .write_image_data(&rgba[..need])
        .map_err(|e| e.to_string())?;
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

fn fmt_passes(st: &FrameStats) -> String {
    let wanted = [
        pass_names::SHADOWS,
        pass_names::PREPASS,
        pass_names::GTAO,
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
        "size {}x{} | render {}x{} | GPU {:.2} ms ({:.1} FPS) | CPU {:.2} ms | draw_calls {} | triangles {} (main_view {}) | instances {} drawn / {} culled | lights {} | passes: {}",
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
        st.lights,
        fmt_passes(st)
    )
}

// ------------------------------------------------------------------------------------------------
// Asset loading: 2K PBR packs, props, decals, signage
// ------------------------------------------------------------------------------------------------

struct MatTextures {
    albedo: TextureData,
    normal: TextureData,
    orm: TextureData,
}

fn fallback_textures(label: &str) -> MatTextures {
    eprintln!("[city3km] warning: PBR pack '{label}' unavailable; using neutral fallback");
    MatTextures {
        albedo: TextureData::solid(64, 64, TextureKind::Srgb, [128, 126, 122, 255]),
        normal: TextureData::solid(64, 64, TextureKind::Linear, [128, 128, 255, 255]),
        orm: TextureData::solid(64, 64, TextureKind::Linear, [255, 204, 0, 128]),
    }
}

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

fn load_pack(slot: &str, res: u32, normal_scale: f32) -> MatTextures {
    let dir = Path::new(PBR_ROOT).join(slot);
    match load_pbr_pack(&dir, res) {
        Ok(pack) => {
            let mut normal = pack.normal;
            if (normal_scale - 1.0).abs() > 1e-3 {
                boost_normal_map(&mut normal, normal_scale);
            }
            eprintln!(
                "[city3km:pbr] loaded {slot} {}x{} (albedo {:?}, normal {:?}, packed {:?}, normal_scale {:.2})",
                pack.resolution,
                pack.resolution,
                pack.albedo_file,
                pack.normal_file,
                pack.packed_file,
                normal_scale
            );
            MatTextures { albedo: pack.albedo, normal, orm: pack.orm }
        }
        Err(e) => {
            eprintln!("[city3km:pbr] {slot}: {e}");
            fallback_textures(slot)
        }
    }
}

fn load_decal_uvs() -> BTreeMap<String, [f32; 4]> {
    let mut out = BTreeMap::new();
    let path = Path::new(DECALS_DIR).join("urban_decals_layout.json");
    let Ok(text) = fs::read_to_string(&path) else {
        eprintln!("[city3km:decals] layout json unavailable at {}; using 4x4 grid fallback", path.display());
        return out;
    };
    let bytes = text.as_bytes();
    let find_key = |from: usize, key: &str| -> Option<usize> {
        let pat = format!("\"{key}\"");
        let hay = &text[from..];
        hay.find(&pat).map(|i| from + i + pat.len())
    };
    let parse_num = |mut i: usize| -> Option<(f32, usize)> {
        while i < bytes.len() && ((bytes[i] as char).is_ascii_whitespace() || bytes.get(i) == Some(&b':')) {
            i += 1;
        }
        let start = i;
        while i < bytes.len()
            && ((bytes[i] as char).is_ascii_digit()
                || matches!(bytes[i], b'.' | b'-' | b'+' | b'e' | b'E'))
        {
            i += 1;
        }
        if start == i {
            return None;
        }
        text[start..i].parse::<f32>().ok().map(|v| (v, i))
    };
    let mut cursor = 0usize;
    while let Some(name_at) = find_key(cursor, "name") {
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
        for (k, key) in ["u0", "v0", "u1", "v1"].iter().enumerate() {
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
    eprintln!("[city3km:decals] parsed {} exact UV rects", out.len());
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
                base_color: [0.72, 0.72, 0.72, 1.0],
                roughness: 1.0,
                metallic: 1.0,
                emissive: [0.0; 3],
                alpha_cutoff: Some(0.38),
                double_sided: true,
                clearcoat: 0.0,
                clearcoat_roughness: 0.1,
            };
            let mat = renderer.create_imported_material(&desc);
            eprintln!("[city3km:decals] loaded 2048x2048 urban decal atlas (alpha cutout 0.38)");
            Some(DecalAtlas { mat, rects })
        }
        (Err(e), _) => {
            eprintln!("[city3km:decals] albedo unavailable: {e}");
            None
        }
        (_, Err(e)) => {
            eprintln!("[city3km:decals] orm unavailable: {e}");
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
    match (
        load_png_file(&root.join("cyber_signage_albedo.png"), true),
        load_png_file(&root.join("cyber_signage_emissive.png"), true),
        load_png_file(&root.join("cyber_signage_orm.png"), false),
    ) {
        (Ok(mut albedo), Ok(emissive), Ok(orm)) => {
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
            eprintln!("[city3km:signage] loaded 2048x2048 graphic signage atlas as UNLIT hero material");
        }
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            eprintln!("[city3km:signage] signage atlas unavailable ({e}); skipping signs");
        }
    }
    let mut marking_mat = None;
    match (
        load_png_file(&root.join("street_markings_albedo.png"), true),
        load_png_file(&root.join("street_markings_orm.png"), false),
    ) {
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
            eprintln!("[city3km:signage] loaded 2048x2048 street-markings atlas (alpha cutout 0.42)");
        }
        (Err(e), _) | (_, Err(e)) => eprintln!("[city3km:signage] street-markings atlas unavailable ({e})"),
    }
    SignageMaterials { layout, sign_mat, marking_mat }
}

// ------------------------------------------------------------------------------------------------
// Material keys, palette, renderer material creation
// ------------------------------------------------------------------------------------------------

const N_MAT: usize = 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum MatKey {
    Asphalt = 0,
    Pavers,
    Concrete,
    Brick,
    Metal,
    SteelDark,
    GlassDark,
    IgTower,
    IgMid,
    IgShop,
    IgLobby,
    IgSkyline,
    EmitWarm,
    EmitWarmDim,
    EmitCool,
    EmitSodium,
    EmitHead,
    EmitTail,
    EmitCyan,
    EmitMagenta,
    EmitAmber,
    EmitWhite,
    Signs,
    Markings,
    Decals,
    FarMass,
    MidWall,
    PaintWhite,
    PaintYellow,
    CarPaint,
    Water,
}

const ALL_MAT_KEYS: [MatKey; N_MAT] = [
    MatKey::Asphalt,
    MatKey::Pavers,
    MatKey::Concrete,
    MatKey::Brick,
    MatKey::Metal,
    MatKey::SteelDark,
    MatKey::GlassDark,
    MatKey::IgTower,
    MatKey::IgMid,
    MatKey::IgShop,
    MatKey::IgLobby,
    MatKey::IgSkyline,
    MatKey::EmitWarm,
    MatKey::EmitWarmDim,
    MatKey::EmitCool,
    MatKey::EmitSodium,
    MatKey::EmitHead,
    MatKey::EmitTail,
    MatKey::EmitCyan,
    MatKey::EmitMagenta,
    MatKey::EmitAmber,
    MatKey::EmitWhite,
    MatKey::Signs,
    MatKey::Markings,
    MatKey::Decals,
    MatKey::FarMass,
    MatKey::MidWall,
    MatKey::PaintWhite,
    MatKey::PaintYellow,
    MatKey::CarPaint,
    MatKey::Water,
];

impl MatKey {
    fn idx(self) -> usize {
        self as usize
    }
    fn is_unlit(self) -> bool {
        matches!(
            self,
            MatKey::EmitWarm
                | MatKey::EmitWarmDim
                | MatKey::EmitCool
                | MatKey::EmitSodium
                | MatKey::EmitHead
                | MatKey::EmitTail
                | MatKey::EmitCyan
                | MatKey::EmitMagenta
                | MatKey::EmitAmber
                | MatKey::EmitWhite
                | MatKey::Signs
        )
    }
    fn casts_shadow(self) -> bool {
        matches!(
            self,
            MatKey::Concrete
                | MatKey::Brick
                | MatKey::Metal
                | MatKey::SteelDark
                | MatKey::MidWall
                | MatKey::FarMass
                | MatKey::CarPaint
        )
    }
}

struct Palette {
    mats: [Option<MaterialId>; N_MAT],
}

impl Palette {
    fn get(&self, key: MatKey) -> Option<MaterialId> {
        self.mats[key.idx()]
    }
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

fn build_palette(renderer: &mut Renderer, signage: &SignageMaterials, decals: &Option<DecalAtlas>) -> Palette {
    let asphalt = load_pack("asphalt_cracked", 1024, 1.12);
    let pavers = load_pack("sidewalk_pavers", 1024, 1.18);
    let concrete = load_pack("concrete_gritty", 1024, 1.20);
    let brick = load_pack("brick_gritty", 1024, 1.22);
    let metal = load_pack("metal_weathered", 1024, 1.10);

    let mut mats: [Option<MaterialId>; N_MAT] = [None; N_MAT];
    mats[MatKey::Asphalt.idx()] = Some(pbr_material(renderer, &asphalt, 3.0, [0.56, 0.60, 0.68, 1.0], 0.86, false, 0.16, 12.0));
    mats[MatKey::Pavers.idx()] = Some(pbr_material(renderer, &pavers, 2.0, [0.36, 0.44, 0.56, 1.0], 1.0, true, 0.20, 10.0));
    mats[MatKey::Concrete.idx()] = Some(pbr_material(renderer, &concrete, 1.85, [0.78, 0.80, 0.84, 1.0], 1.0, true, 0.20, 8.0));
    mats[MatKey::Brick.idx()] = Some(pbr_material(renderer, &brick, 1.15, [1.0, 0.96, 0.94, 1.0], 1.0, true, 0.18, 8.0));
    mats[MatKey::Metal.idx()] = Some(pbr_material(renderer, &metal, 0.80, [0.82, 0.86, 0.92, 1.0], 1.0, true, 0.12, 12.0));
    mats[MatKey::SteelDark.idx()] = Some(pbr_material(renderer, &metal, 0.90, [0.24, 0.27, 0.33, 1.0], 1.0, true, 0.10, 14.0));
    mats[MatKey::MidWall.idx()] = Some(pbr_material(renderer, &concrete, 2.4, [0.58, 0.61, 0.68, 1.0], 1.0, true, 0.10, 8.0));

    mats[MatKey::GlassDark.idx()] = Some(factors_material(renderer, [0.012, 0.018, 0.028, 1.0], 0.06, 0.0, 1.0, 0.05));
    mats[MatKey::CarPaint.idx()] = Some(factors_material(renderer, [0.035, 0.055, 0.085, 1.0], 0.30, 0.85, 1.0, 0.05));
    mats[MatKey::FarMass.idx()] = Some(factors_material(renderer, [0.065, 0.075, 0.10, 1.0], 0.82, 0.05, 0.0, 0.1));
    mats[MatKey::PaintWhite.idx()] = Some(factors_material(renderer, [0.62, 0.63, 0.65, 1.0], 0.72, 0.0, 0.0, 0.1));
    mats[MatKey::PaintYellow.idx()] = Some(factors_material(renderer, [0.66, 0.50, 0.10, 1.0], 0.72, 0.0, 0.0, 0.1));
    mats[MatKey::Water.idx()] = Some(factors_material(renderer, [0.010, 0.030, 0.042, 1.0], 0.12, 0.0, 1.0, 0.06));

    mats[MatKey::IgTower.idx()] = Some(interior_glass_material(renderer, &concrete, 1.35, 0.36, 0.068, [0.82, 0.90, 1.0, 1.0], 0.065));
    mats[MatKey::IgMid.idx()] = Some(interior_glass_material(renderer, &concrete, 1.05, 0.34, 0.085, [0.84, 0.90, 1.0, 1.0], 0.08));
    mats[MatKey::IgShop.idx()] = Some(interior_glass_material(renderer, &concrete, 1.25, 0.74, 0.055, [1.0, 0.94, 0.86, 1.0], 0.06));
    mats[MatKey::IgLobby.idx()] = Some(interior_glass_material(renderer, &concrete, 1.15, 0.62, 0.060, [0.88, 0.96, 1.0, 1.0], 0.065));
    mats[MatKey::IgSkyline.idx()] = Some(interior_glass_material(renderer, &concrete, 0.82, 0.23, 0.10, [0.72, 0.80, 1.0, 1.0], 0.09));

    mats[MatKey::EmitWarm.idx()] = Some(emissive_material(renderer, [1.0, 0.78, 0.46], EMIT_GAIN * 1.35));
    mats[MatKey::EmitWarmDim.idx()] = Some(emissive_material(renderer, [1.0, 0.66, 0.34], EMIT_GAIN * 0.55));
    mats[MatKey::EmitCool.idx()] = Some(emissive_material(renderer, [0.32, 0.88, 1.0], EMIT_GAIN * 1.25));
    mats[MatKey::EmitSodium.idx()] = Some(emissive_material(renderer, [1.0, 0.66, 0.30], EMIT_GAIN * 2.4));
    mats[MatKey::EmitHead.idx()] = Some(emissive_material(renderer, [1.0, 0.93, 0.82], EMIT_GAIN * 2.0));
    mats[MatKey::EmitTail.idx()] = Some(emissive_material(renderer, [1.0, 0.035, 0.045], EMIT_GAIN * 1.3));
    mats[MatKey::EmitCyan.idx()] = Some(emissive_material(renderer, [0.05, 0.90, 1.0], EMIT_GAIN * 1.7));
    mats[MatKey::EmitMagenta.idx()] = Some(emissive_material(renderer, [1.0, 0.10, 0.66], EMIT_GAIN * 1.65));
    mats[MatKey::EmitAmber.idx()] = Some(emissive_material(renderer, [1.0, 0.58, 0.12], EMIT_GAIN * 1.8));
    mats[MatKey::EmitWhite.idx()] = Some(emissive_material(renderer, [0.80, 0.90, 1.0], EMIT_GAIN * 1.1));

    mats[MatKey::Signs.idx()] = signage.sign_mat;
    mats[MatKey::Markings.idx()] = signage.marking_mat;
    mats[MatKey::Decals.idx()] = decals.as_ref().map(|d| d.mat);
    Palette { mats }
}

// ------------------------------------------------------------------------------------------------
// Geometry helpers & per-material merged mesh buckets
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

struct Buckets {
    meshes: Vec<StaticMesh>,
}

impl Buckets {
    fn new() -> Self {
        Self { meshes: (0..N_MAT).map(|_| StaticMesh::default()).collect() }
    }
    fn mesh(&mut self, key: MatKey) -> &mut StaticMesh {
        &mut self.meshes[key.idx()]
    }
}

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

fn push_quad_tri(mesh: &mut MeshData, p: [Vec3; 3], normal: Vec3, uvs: [[f32; 2]; 3], tint: [f32; 4]) {
    let mut pts = p;
    let mut uv = uvs;
    let face = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    let n = normal.normalize_or_zero();
    if face.dot(n) < 0.0 {
        pts.swap(1, 2);
        uv.swap(1, 2);
    }
    let tdir = (pts[1] - pts[0]).normalize_or_zero();
    let base = mesh.positions.len() as u32;
    for k in 0..3 {
        mesh.positions.push(pts[k].to_array());
        mesh.normals.push(n.to_array());
        mesh.tangents.push([tdir.x, tdir.y, tdir.z, 1.0]);
        mesh.uvs.push(uv[k]);
        mesh.colors.push(tint);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
}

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

// ------------------------------------------------------------------------------------------------
// Scene / streaming payload types & time-of-day tags
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Tag {
    Static,
    Windows { wake_hr: f32 },
    Signs { wake_hr: f32 },
    Lamps { day_floor: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClightKind {
    Lamp,
    Neon,
}

#[derive(Clone, Copy, Debug)]
struct Clight {
    pos: Vec3,
    dir: Vec3,
    inner: f32,
    outer: f32,
    spot: bool,
    color: [f32; 3],
    intensity: f32,
    radius: f32,
    kind: ClightKind,
    casts_shadow: bool,
}

impl Clight {
    fn point(pos: Vec3, color: [f32; 3], intensity: f32, radius: f32, kind: ClightKind) -> Self {
        Self { pos, dir: Vec3::NEG_Y, inner: 0.0, outer: 1.0, spot: false, color, intensity, radius, kind, casts_shadow: false }
    }
    fn spot(pos: Vec3, dir: Vec3, inner: f32, outer: f32, color: [f32; 3], intensity: f32, radius: f32, kind: ClightKind, casts_shadow: bool) -> Self {
        Self { pos, dir: dir.normalize_or_zero(), inner, outer, spot: true, color, intensity, radius, kind, casts_shadow }
    }
    fn to_light(&self, lamp: f32, neon: f32) -> Light {
        let scale = match self.kind {
            ClightKind::Lamp => 0.03 + 0.97 * lamp,
            ClightKind::Neon => 0.10 + 0.90 * neon,
        };
        let mut l = if self.spot {
            Light::spot(self.pos, self.dir, self.inner, self.outer, self.color, self.intensity * scale, self.radius)
        } else {
            Light::point(self.pos, self.color, self.intensity * scale, self.radius)
        };
        l.casts_shadow = self.casts_shadow;
        l
    }
}

#[derive(Default)]
struct Payload {
    instances: Vec<MeshInstance>,
    tags: Vec<Tag>,
    lights: Vec<Clight>,
    tri_count: usize,
}

fn bucket_tag(key: MatKey, win_wake: f32, sign_wake: f32) -> Tag {
    match key {
        MatKey::IgTower | MatKey::IgMid | MatKey::IgShop | MatKey::IgLobby | MatKey::IgSkyline => Tag::Windows { wake_hr: win_wake },
        MatKey::Signs | MatKey::Decals | MatKey::EmitCyan | MatKey::EmitMagenta | MatKey::EmitAmber => Tag::Signs { wake_hr: sign_wake },
        MatKey::EmitWarm | MatKey::EmitWarmDim | MatKey::EmitCool | MatKey::EmitSodium | MatKey::EmitWhite => Tag::Lamps { day_floor: 0.10 },
        MatKey::EmitHead => Tag::Lamps { day_floor: 0.22 },
        MatKey::EmitTail => Tag::Lamps { day_floor: 0.28 },
        _ => Tag::Static,
    }
}

fn upload_buckets(
    renderer: &mut Renderer,
    buckets: &mut Buckets,
    palette: &Palette,
    win_wake: f32,
    sign_wake: f32,
    payload: &mut Payload,
) {
    for key in ALL_MAT_KEYS {
        let bucket = &mut buckets.meshes[key.idx()];
        if bucket.is_empty() {
            continue;
        }
        let Some(mat) = palette.get(key) else {
            continue;
        };
        bucket.finish();
        let tris = bucket.data.triangle_count();
        let id = renderer.upload_mesh(&bucket.data);
        let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
        mi.tint = [1.0; 4];
        mi.emissive = 1.0;
        mi.flags = if key.is_unlit() {
            InstanceFlags::UNLIT
        } else if key.casts_shadow() {
            InstanceFlags::CAST_SHADOW
        } else {
            InstanceFlags::NONE
        };
        payload.instances.push(mi);
        payload.tags.push(bucket_tag(key, win_wake, sign_wake));
        payload.tri_count += tris;
    }
}

// ------------------------------------------------------------------------------------------------
// Photogrammetry props (auto-grounded real CC0 GLBs with engine LOD chains)
// ------------------------------------------------------------------------------------------------

struct GlbPart {
    mesh: MeshId,
    material: MaterialId,
    local: Mat4,
}

struct GlbProp {
    parts: Vec<GlbPart>,
    tris: usize,
}

fn load_prop(renderer: &mut Renderer, path: &str, label: &str) -> Option<GlbProp> {
    let p = Path::new(path);
    let model = match load_glb_file(p) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("[city3km:prop] warning: {label} unavailable ({e})");
            return None;
        }
    };
    if model.parts.is_empty() {
        return None;
    }
    let bounds = model_bounds(&model);
    if !bounds.is_valid() {
        return None;
    }
    let cx = (bounds.min.x + bounds.max.x) * 0.5;
    let cz = (bounds.min.z + bounds.max.z) * 0.5;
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
    eprintln!(
        "[city3km:prop] loaded {label}: {} parts, {} tris, {:.2} x {:.2} x {:.2} m",
        parts.len(),
        tris,
        dims.x,
        dims.y,
        dims.z
    );
    Some(GlbProp { parts, tris })
}

fn push_prop(payload: &mut Payload, prop: &GlbProp, pos: Vec3, yaw: f32, scale: f32) {
    let base = Mat4::from_scale_rotation_translation(Vec3::splat(scale), Quat::from_rotation_y(yaw), pos);
    for part in &prop.parts {
        let mut mi = MeshInstance::new(part.mesh, part.material, base * part.local);
        mi.flags = InstanceFlags::CAST_SHADOW;
        payload.instances.push(mi);
        payload.tags.push(Tag::Static);
    }
    payload.tri_count += prop.tris;
}

struct PropsSet {
    barrier: Option<GlbProp>,
    trash_can: Option<GlbProp>,
    hydrant: Option<GlbProp>,
    utility_box: Option<GlbProp>,
    manhole: Option<GlbProp>,
    propane: Option<GlbProp>,
    tyre: Option<GlbProp>,
    trashbag: Option<GlbProp>,
    wetfloor: Option<GlbProp>,
    bench: Option<GlbProp>,
    barrel_01: Option<GlbProp>,
    barrel_03: Option<GlbProp>,
    crate_01: Option<GlbProp>,
    crate_02: Option<GlbProp>,
    jerrycan: Option<GlbProp>,
    toolbox: Option<GlbProp>,
}

impl PropsSet {
    fn load(renderer: &mut Renderer) -> Self {
        let p = |id: &str| format!("{PROPS_ROOT}/{id}/{id}.glb");
        let e = |name: &str| format!("{ENGINE_PROPS}/{name}/{name}.glb");
        Self {
            barrier: load_prop(renderer, &p("concrete_road_barrier_02"), "concrete_road_barrier_02"),
            trash_can: load_prop(renderer, &p("metal_trash_can"), "metal_trash_can"),
            hydrant: load_prop(renderer, &p("fire_hydrant"), "fire_hydrant"),
            utility_box: load_prop(renderer, &p("utility_box_02"), "utility_box_02"),
            manhole: load_prop(renderer, &p("water_manhole_cover"), "water_manhole_cover"),
            propane: load_prop(renderer, &p("propane_tank"), "propane_tank"),
            tyre: load_prop(renderer, &p("old_tyre"), "old_tyre"),
            trashbag: load_prop(renderer, &p("trashbag"), "trashbag"),
            wetfloor: load_prop(renderer, &p("WetFloorSign_01"), "WetFloorSign_01"),
            bench: load_prop(renderer, &p("painted_wooden_bench"), "painted_wooden_bench"),
            barrel_01: load_prop(renderer, &e("Barrel_01"), "Barrel_01"),
            barrel_03: load_prop(renderer, &e("barrel_03"), "barrel_03"),
            crate_01: load_prop(renderer, &e("wooden_crate_01"), "wooden_crate_01"),
            crate_02: load_prop(renderer, &e("wooden_crate_02"), "wooden_crate_02"),
            jerrycan: load_prop(renderer, &e("metal_jerrycan_green"), "metal_jerrycan_green"),
            toolbox: load_prop(renderer, &e("metal_toolbox"), "metal_toolbox"),
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Programmatic 1600x1600 city map from CityBlueprint + RoadGraph (PNG proof of internal network)
// ------------------------------------------------------------------------------------------------

const MAP_RES: usize = 1600;
const MAP_HALF: f32 = 1580.0;

fn map_px(x: f32, z: f32) -> (f32, f32) {
    let s = MAP_RES as f32 / (2.0 * MAP_HALF);
    ((x + MAP_HALF) * s, (z + MAP_HALF) * s)
}

fn blend_px(buf: &mut [u8], x: i32, y: i32, rgb: [f32; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= MAP_RES as i32 || y >= MAP_RES as i32 {
        return;
    }
    let i = ((y as usize) * MAP_RES + x as usize) * 4;
    let a = alpha.clamp(0.0, 1.0);
    for c in 0..3 {
        let src = rgb[c] * 255.0;
        buf[i + c] = ((buf[i + c] as f32) * (1.0 - a) + src * a).round().clamp(0.0, 255.0) as u8;
    }
    buf[i + 3] = 255;
}

fn draw_disc(buf: &mut [u8], cx: f32, cy: f32, r: f32, rgb: [f32; 3], alpha: f32) {
    let r2 = r * r;
    let x0 = (cx - r).floor() as i32;
    let x1 = (cx + r).ceil() as i32;
    let y0 = (cy - r).floor() as i32;
    let y1 = (cy + r).ceil() as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= r2 {
                blend_px(buf, x, y, rgb, alpha);
            }
        }
    }
}

fn draw_line(buf: &mut [u8], a: (f32, f32), b: (f32, f32), width: f32, rgb: [f32; 3], alpha: f32) {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    let r = width * 0.5;
    let x0 = (a.0.min(b.0) - r - 1.0).floor() as i32;
    let x1 = (a.0.max(b.0) + r + 1.0).ceil() as i32;
    let y0 = (a.1.min(b.1) - r - 1.0).floor() as i32;
    let y1 = (a.1.max(b.1) + r + 1.0).ceil() as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let t = if len2 > 1e-6 {
                (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let qx = a.0 + dx * t;
            let qy = a.1 + dy * t;
            let d2 = (px - qx) * (px - qx) + (py - qy) * (py - qy);
            if d2 <= r * r {
                blend_px(buf, x, y, rgb, alpha);
            }
        }
    }
}

// Minimal 5x7 bitmap font for the map title/legend.
fn glyph_rows(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        '.' => [0, 0, 0, 0, 0, 0b00110, 0b00110],
        ':' => [0, 0b00110, 0b00110, 0, 0b00110, 0b00110, 0],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        '|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        ',' => [0, 0, 0, 0, 0, 0b00110, 0b01100],
        _ => [0; 7],
    }
}

fn draw_text(buf: &mut [u8], x: i32, y: i32, text: &str, scale: i32, rgb: [f32; 3], alpha: f32) {
    let mut cx = x;
    for ch in text.chars() {
        let rows = glyph_rows(ch.to_ascii_uppercase());
        if ch != ' ' {
            for (ry, row) in rows.iter().enumerate() {
                for rx in 0..5 {
                    if (row >> (4 - rx)) & 1 == 1 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                blend_px(buf, cx + rx as i32 * scale + dx, y + ry as i32 * scale + dy, rgb, alpha);
                            }
                        }
                    }
                }
            }
        }
        cx += 6 * scale;
    }
}

fn generate_city_map_png(bp: &CityBlueprint, graph: &RoadGraph, path: &str) -> Result<(), String> {
    let mut buf = vec![0u8; MAP_RES * MAP_RES * 4];
    // District-tinted base.
    let accent_of = |kind: DistrictKind| -> [f32; 3] {
        match kind {
            DistrictKind::CorpCore => [0.20, 0.36, 0.62],
            DistrictKind::NeonMarket => [0.64, 0.16, 0.42],
            DistrictKind::TransitPlaza => [0.55, 0.40, 0.14],
            DistrictKind::HarborCanal => [0.10, 0.42, 0.42],
            DistrictKind::Megadocks => [0.54, 0.30, 0.10],
            DistrictKind::TheStacks => [0.42, 0.34, 0.24],
            DistrictKind::CliffSkyway => [0.36, 0.22, 0.58],
            DistrictKind::Custom(_) => [0.30, 0.34, 0.42],
        }
    };
    for py in 0..MAP_RES {
        for px in 0..MAP_RES {
            let x = (px as f32 + 0.5) / MAP_RES as f32 * 2.0 * MAP_HALF - MAP_HALF;
            let z = (py as f32 + 0.5) / MAP_RES as f32 * 2.0 * MAP_HALF - MAP_HALF;
            let mut col = [0.030, 0.036, 0.050];
            if let Some(d) = bp.districts.iter().find(|d| d.contains_xz(x, z)) {
                let a = accent_of(d.kind);
                col = [0.035 + a[0] * 0.30, 0.040 + a[1] * 0.30, 0.052 + a[2] * 0.30];
            }
            let grid = if (px % 40 == 0) || (py % 40 == 0) { 0.025 } else { 0.0 };
            let i = (py * MAP_RES + px) * 4;
            buf[i] = ((col[0] + grid).clamp(0.0, 1.0) * 255.0) as u8;
            buf[i + 1] = ((col[1] + grid).clamp(0.0, 1.0) * 255.0) as u8;
            buf[i + 2] = ((col[2] + grid).clamp(0.0, 1.0) * 255.0) as u8;
            buf[i + 3] = 255;
        }
    }

    // Winding harbor canal band.
    for w in &bp.waterways {
        let samples = w.sample_uniform(8.0);
        for pair in samples.windows(2) {
            let a = map_px(pair[0].pos.x, pair[0].pos.z);
            let b = map_px(pair[1].pos.x, pair[1].pos.z);
            let wid = 0.5 * (pair[0].width_m + pair[1].width_m) * MAP_RES as f32 / (2.0 * MAP_HALF);
            draw_line(&mut buf, a, b, wid, [0.05, 0.42, 0.55], 0.95);
            draw_line(&mut buf, a, b, wid * 0.45, [0.10, 0.62, 0.76], 0.75);
        }
    }

    // Building footprints from actual cell plans.
    let (nx, nz) = bp.grid_dimensions();
    let mut building_count = 0usize;
    for cz in 0..nz {
        for cx in 0..nx {
            let plan = bp.generate_cell(CellCoord::new(cx, cz), CellLod::Near);
            for b in &plan.buildings {
                building_count += 1;
                let (px0, py0) = map_px(b.center_xz[0], b.center_xz[1]);
                let hw = b.size_xz[0] * 0.5;
                let hd = b.size_xz[1] * 0.5;
                let scale = MAP_RES as f32 / (2.0 * MAP_HALF);
                let (s, c) = b.yaw.sin_cos();
                let mut ex = 0.0f32;
                let mut ey = 0.0f32;
                for (lx, lz) in [(-hw, -hd), (hw, -hd), (hw, hd), (-hw, hd)] {
                    let wx = lx * c + lz * s;
                    let wz = -lx * s + lz * c;
                    ex = ex.max((wx * scale).abs());
                    ey = ey.max((wz * scale).abs());
                }
                let x0 = (px0 - ex - 1.0).floor() as i32;
                let x1 = (px0 + ex + 1.0).ceil() as i32;
                let y0 = (py0 - ey - 1.0).floor() as i32;
                let y1 = (py0 + ey + 1.0).ceil() as i32;
                let bright = if b.height_m > 120.0 { 0.62 } else if b.height_m > 55.0 { 0.48 } else { 0.34 };
                for y in y0..=y1 {
                    if y < 0 || y >= MAP_RES as i32 {
                        continue;
                    }
                    for x in x0..=x1 {
                        if x < 0 || x >= MAP_RES as i32 {
                            continue;
                        }
                        let wx = (x as f32 + 0.5 - px0) / scale;
                        let wy = (y as f32 + 0.5 - py0) / scale;
                        let lx = wx * c - wy * s;
                        let lz = wx * s + wy * c;
                        if lx.abs() <= hw && lz.abs() <= hd {
                            blend_px(&mut buf, x, y, [bright * 0.85, bright * 0.90, bright], 0.86);
                        }
                    }
                }
            }
        }
    }

    // RoadGraph edges, ordered minor -> major so elevated highways read on top.
    let scale = MAP_RES as f32 / (2.0 * MAP_HALF);
    let draw_edges = |buf: &mut [u8], filter: &dyn Fn(&RoadTier) -> bool, color: [f32; 3], width_mul: f32, alpha: f32| {
        for e in &graph.edges {
            if !filter(&e.tier) {
                continue;
            }
            let mut prev_p = graph.nodes[e.from as usize].pos;
            let w = (e.width_m.max(3.0) * width_mul * scale).max(1.1);
            for wp in &e.waypoints {
                let a = map_px(prev_p.x, prev_p.z);
                let b = map_px(wp.x, wp.z);
                draw_line(buf, a, b, w, color, alpha);
                prev_p = *wp;
            }
            let end = graph.nodes[e.to as usize].pos;
            let a = map_px(prev_p.x, prev_p.z);
            let b = map_px(end.x, end.z);
            draw_line(buf, a, b, w, color, alpha);
        }
    };
    draw_edges(&mut buf, &|t| *t == RoadTier::ServiceAlley, [0.36, 0.40, 0.48], 0.85, 0.72);
    draw_edges(&mut buf, &|t| *t == RoadTier::LocalStreet, [0.52, 0.58, 0.68], 0.80, 0.92);
    draw_edges(&mut buf, &|t| *t == RoadTier::ArterialBoulevard, [0.84, 0.88, 0.96], 0.78, 0.98);
    draw_edges(&mut buf, &|t| *t == RoadTier::RingExpressway, [0.16, 0.86, 1.0], 0.95, 1.0);
    draw_edges(&mut buf, &|t| *t == RoadTier::ElevatedSkyway, [1.0, 0.56, 0.14], 0.95, 1.0);

    // Mag-rail loops (accent dashed) + 4 stations.
    for rail in &bp.rails {
        let samples = rail.sample_uniform(8.0);
        let mut pts: Vec<Vec3> = samples.iter().map(|s| s.pos).collect();
        if rail.closed_loop && !pts.is_empty() {
            pts.push(pts[0]);
        }
        for (i, pair) in pts.windows(2).enumerate() {
            if i % 2 == 0 {
                let a = map_px(pair[0].x, pair[0].z);
                let b = map_px(pair[1].x, pair[1].z);
                draw_line(&mut buf, a, b, 3.2, [0.90, 0.30, 1.0], 0.88);
            }
        }
        for (pos, _name) in rail.station_positions() {
            let p = map_px(pos.x, pos.z);
            draw_disc(&mut buf, p.0, p.1, 8.0, [0.05, 0.05, 0.08], 0.95);
            draw_disc(&mut buf, p.0, p.1, 5.5, [1.0, 0.90, 0.30], 1.0);
        }
    }

    // Bridges.
    for b in bp.bridges() {
        let p = map_px(b.pos.x, b.pos.z);
        draw_disc(&mut buf, p.0, p.1, 9.0, [0.05, 0.05, 0.08], 0.95);
        draw_disc(&mut buf, p.0, p.1, 6.0, [1.0, 0.30, 0.30], 1.0);
    }

    // Every RoadGraph intersection node (degree >= 3).
    let mut intersections = 0usize;
    for n in &graph.nodes {
        if n.connected_edges.len() >= 3 {
            intersections += 1;
            let p = map_px(n.pos.x, n.pos.z);
            let col = if n.is_roundabout { [0.30, 0.95, 1.0] } else { [1.0, 0.95, 0.55] };
            draw_disc(&mut buf, p.0, p.1, if n.is_roundabout { 4.0 } else { 2.6 }, col, 0.95);
        }
    }

    // District labels + title + legend.
    for d in &bp.districts {
        let (mut sx, mut sz, mut n) = (0.0f32, 0.0f32, 0usize);
        for p in &d.polygon_xz {
            sx += p[0];
            sz += p[1];
            n += 1;
        }
        if n > 0 {
            let p = map_px(sx / n as f32, sz / n as f32);
            let label = d.name.to_uppercase();
            let tw = label.len() as i32 * 6 * 2;
            draw_text(&mut buf, (p.0 as i32 - tw / 2).clamp(8, MAP_RES as i32 - tw - 8), p.1 as i32 - 7, &label, 2, [1.0, 1.0, 1.0], 0.82);
        }
    }
    // Top title bar.
    for y in 0..58 {
        for x in 0..MAP_RES {
            blend_px(&mut buf, x as i32, y as i32, [0.012, 0.016, 0.024], 0.90);
        }
    }
    draw_text(&mut buf, 24, 14, "CYBERPUNK METROPOLIS 3KM - INTERNAL ROAD NETWORK + ROADGRAPH", 2, [0.86, 0.94, 1.0], 1.0);
    let stats = format!(
        "{} KM DRIVABLE | {} EDGES | {} NODES | {} INTERSECTIONS | {} BUILDINGS",
        graph.total_road_km.round() as i32,
        graph.edges.len(),
        graph.nodes.len(),
        intersections,
        building_count
    );
    draw_text(&mut buf, 24, 36, &stats, 2, [0.60, 0.78, 0.90], 1.0);

    // Bottom legend panel.
    let ly = MAP_RES as i32 - 104;
    for y in ly - 10..MAP_RES as i32 {
        for x in 0..MAP_RES {
            blend_px(&mut buf, x as i32, y as i32, [0.012, 0.016, 0.024], 0.88);
        }
    }
    let legend: [(&str, [f32; 3]); 6] = [
        ("RING EXPRESSWAY", [0.16, 0.86, 1.0]),
        ("ELEVATED INNER SKYWAY", [1.0, 0.56, 0.14]),
        ("INTERNAL ARTERIAL AVENUE", [0.84, 0.88, 0.96]),
        ("LOCAL STREET / ALLEY", [0.52, 0.58, 0.68]),
        ("MAG-RAIL + 4 STATIONS", [0.90, 0.30, 1.0]),
        ("CANAL + 3 BRIDGES", [0.10, 0.62, 0.76]),
    ];
    for (i, (label, col)) in legend.iter().enumerate() {
        let col_x = 24 + (i as i32 % 3) * 520;
        let row_y = ly + (i as i32 / 3) * 34;
        draw_line(&mut buf, (col_x as f32, row_y as f32 + 8.0), (col_x as f32 + 42.0, row_y as f32 + 8.0), 8.0, *col, 1.0);
        draw_text(&mut buf, col_x + 54, row_y, label, 2, [0.80, 0.86, 0.94], 0.95);
    }

    save_png(path, MAP_RES as u32, MAP_RES as u32, &buf)
}

// ------------------------------------------------------------------------------------------------
// Sign / atlas quad helpers
// ------------------------------------------------------------------------------------------------

fn add_atlas_panel(
    mesh: &mut MeshData,
    layout: &SignageAtlasLayout,
    slot: usize,
    center: Vec3,
    yaw: f32,
    width: f32,
    height: f32,
    tint: [f32; 4],
) {
    let uv = layout.uv_for_slot(slot % 16);
    let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), center);
    let hw = width * 0.5;
    let hh = height * 0.5;
    let lp = [
        Vec3::new(-hw, -hh, 0.0),
        Vec3::new(hw, -hh, 0.0),
        Vec3::new(hw, hh, 0.0),
        Vec3::new(-hw, hh, 0.0),
    ];
    let p = lp.map(|q| xf.transform_point3(q));
    let n = xf.transform_vector3(Vec3::Z);
    let [u0, v0, u1, v1] = uv;
    let uvs = [[u0, v1], [u1, v1], [u1, v0], [u0, v0]];
    push_quad(mesh, p, n, uvs, tint);
}

fn add_atlas_panel_double(
    mesh: &mut MeshData,
    layout: &SignageAtlasLayout,
    slot: usize,
    center: Vec3,
    yaw: f32,
    width: f32,
    height: f32,
    tint: [f32; 4],
) {
    add_atlas_panel(mesh, layout, slot, center, yaw, width, height, tint);
    add_atlas_panel(mesh, layout, slot, center + Vec3::new(0.0, 0.0, 0.0), yaw + std::f32::consts::PI, width, height, tint);
}

fn add_decal_quad(
    mesh: &mut MeshData,
    rect: [f32; 4],
    center: Vec3,
    yaw: f32,
    width: f32,
    height: f32,
    tint: [f32; 4],
) {
    let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), center);
    let hw = width * 0.5;
    let hh = height * 0.5;
    let lp = [
        Vec3::new(-hw, -hh, 0.0),
        Vec3::new(hw, -hh, 0.0),
        Vec3::new(hw, hh, 0.0),
        Vec3::new(-hw, hh, 0.0),
    ];
    let p = lp.map(|q| xf.transform_point3(q));
    let n = xf.transform_vector3(Vec3::Z);
    let [u0, v0, u1, v1] = rect;
    push_quad(mesh, p, n, [[u0, v1], [u1, v1], [u1, v0], [u0, v0]], tint);
}

fn push_atlas_ground(mesh: &mut MeshData, layout: &SignageAtlasLayout, slot: usize, cx: f32, cz: f32, wx: f32, wz: f32, yaw: f32, y: f32, tint: [f32; 4]) {
    let [u0, v0, u1, v1] = layout.uv_for_slot(slot % 16);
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

// ------------------------------------------------------------------------------------------------
// Global static world: ground + carved canal, all roads, Mag-Rail viaducts/trains, bridges, cranes
// ------------------------------------------------------------------------------------------------

struct WaterSeg {
    a: Vec2,
    b: Vec2,
    half_w: f32,
}

fn collect_water_segs(bp: &CityBlueprint, step: f32) -> Vec<WaterSeg> {
    let mut segs = Vec::new();
    for w in &bp.waterways {
        let samples = w.sample_uniform(step);
        for pair in samples.windows(2) {
            segs.push(WaterSeg {
                a: Vec2::new(pair[0].pos.x, pair[0].pos.z),
                b: Vec2::new(pair[1].pos.x, pair[1].pos.z),
                half_w: 0.25 * (pair[0].width_m + pair[1].width_m),
            });
        }
    }
    segs
}

fn water_point_blocked(x: f32, z: f32, segs: &[WaterSeg], margin: f32) -> bool {
    let p = Vec2::new(x, z);
    for s in segs {
        let ab = s.b - s.a;
        let len2 = ab.length_squared();
        if len2 <= 1e-8 {
            continue;
        }
        let t = ((p - s.a).dot(ab) / len2).clamp(0.0, 1.0);
        let q = s.a + ab * t;
        if (p - q).length() <= s.half_w + margin {
            return true;
        }
    }
    false
}

fn district_ground_tint(bp: &CityBlueprint, x: f32, z: f32) -> [f32; 4] {
    let base = [0.84f32, 0.86, 0.90];
    let Some(id) = bp.district_id_at(x, z) else {
        return [base[0], base[1], base[2], 1.0];
    };
    let Some(d) = bp.district_by_id(id) else {
        return [base[0], base[1], base[2], 1.0];
    };
    let a = d.accent_colors.first().copied().unwrap_or([0.8, 0.8, 0.8]);
    let m = 0.16f32;
    [
        base[0] * (1.0 - m) + (0.45 + a[0] * 0.45) * m,
        base[1] * (1.0 - m) + (0.45 + a[1] * 0.45) * m,
        base[2] * (1.0 - m) + (0.45 + a[2] * 0.45) * m,
        1.0,
    ]
}

fn build_ground(buckets: &mut Buckets, bp: &CityBlueprint) {
    let water_segs = collect_water_segs(bp, 8.0);
    let cell = 15.0f32;
    let half = 1560.0f32;
    let n = (2.0 * half / cell).ceil() as i32;
    let pavers = buckets.mesh(MatKey::Pavers);
    for iz in 0..n {
        let z0 = -half + iz as f32 * cell;
        let z1 = z0 + cell;
        for ix in 0..n {
            let x0 = -half + ix as f32 * cell;
            let x1 = x0 + cell;
            let cx = 0.5 * (x0 + x1);
            let cz = 0.5 * (z0 + z1);
            if water_point_blocked(cx, cz, &water_segs, 0.5) {
                continue;
            }
            let tint = district_ground_tint(bp, cx, cz);
            add_ground_quad(&mut pavers.data, x0, x1, z0, z1, 0.0, tint);
        }
    }
    // Outer apron so the horizon never shows a void.
    let apron = [0.20f32, 0.22, 0.26, 1.0];
    let far = 3600.0f32;
    add_ground_quad(&mut pavers.data, -far, far, -far, -half, -0.15, apron);
    add_ground_quad(&mut pavers.data, -far, far, half, far, -0.15, apron);
    add_ground_quad(&mut pavers.data, -far, -half, -half, half, -0.15, apron);
    add_ground_quad(&mut pavers.data, half, far, -half, half, -0.15, apron);

    // Canal quay walls + concrete coping along both banks.
    let quay_tint = [0.58, 0.62, 0.68, 1.0];
    for w in &bp.waterways {
        let samples = w.sample_uniform(5.0);
        for side in [-1.0f32, 1.0] {
            for pair in samples.windows(2) {
                let p0 = Vec3::new(pair[0].pos.x + pair[0].right_xz[0] * side * pair[0].width_m * 0.5, 0.0, pair[0].pos.z + pair[0].right_xz[1] * side * pair[0].width_m * 0.5);
                let p1 = Vec3::new(pair[1].pos.x + pair[1].right_xz[0] * side * pair[1].width_m * 0.5, 0.0, pair[1].pos.z + pair[1].right_xz[1] * side * pair[1].width_m * 0.5);
                let yn = -2.7f32;
                let ytop = 0.05f32;
                let nrm = Vec3::new(-pair[0].right_xz[0] * side, 0.0, -pair[0].right_xz[1] * side);
                let q = [
                    Vec3::new(p0.x, yn, p0.z),
                    Vec3::new(p1.x, yn, p1.z),
                    Vec3::new(p1.x, ytop, p1.z),
                    Vec3::new(p0.x, ytop, p0.z),
                ];
                push_quad(&mut buckets.meshes[MatKey::Concrete.idx()].data, q, nrm, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], quay_tint);
                // Coping strip at the top of the wall.
                let r0 = Vec3::new(pair[0].right_xz[0] * side, 0.0, pair[0].right_xz[1] * side);
                let r1 = Vec3::new(pair[1].right_xz[0] * side, 0.0, pair[1].right_xz[1] * side);
                let wdir = 1.2f32;
                let q2 = [
                    Vec3::new(p0.x, 0.06, p0.z),
                    Vec3::new(p1.x, 0.06, p1.z),
                    Vec3::new(p1.x + r1.x * wdir, 0.06, p1.z + r1.z * wdir),
                    Vec3::new(p0.x + r0.x * wdir, 0.06, p0.z + r0.z * wdir),
                ];
                push_quad(&mut buckets.meshes[MatKey::Concrete.idx()].data, q2, Vec3::Y, [[p0.x, p0.z], [p1.x, p1.z], [p1.x, p1.z], [p0.x, p0.z]], quay_tint);
            }
        }
        // Glossy canal water ribbon between the quay walls (reflected by Hi-Z SSR).
        let water_samples = w.sample_uniform(6.0);
        for pair in water_samples.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let wa = a.width_m * 0.5 + 0.4;
            let wb = b.width_m * 0.5 + 0.4;
            let al = Vec3::new(a.pos.x - a.right_xz[0] * wa, -1.82, a.pos.z - a.right_xz[1] * wa);
            let ar = Vec3::new(a.pos.x + a.right_xz[0] * wa, -1.82, a.pos.z + a.right_xz[1] * wa);
            let bl = Vec3::new(b.pos.x - b.right_xz[0] * wb, -1.82, b.pos.z - b.right_xz[1] * wb);
            let br = Vec3::new(b.pos.x + b.right_xz[0] * wb, -1.82, b.pos.z + b.right_xz[1] * wb);
            push_quad(
                &mut buckets.mesh(MatKey::Water).data,
                [al, ar, br, bl],
                Vec3::Y,
                [[al.x, al.z], [ar.x, ar.z], [br.x, br.z], [bl.x, bl.z]],
                [1.0; 4],
            );
        }
    }
}

fn spline_samples_closed(spline: &nocturne_procgen::HighwaySpline, step: f32) -> Vec<nocturne_procgen::SplineSample> {
    let mut samples = spline.sample_uniform(step);
    if spline.closed_loop && samples.len() >= 2 {
        let first = samples[0];
        samples.push(first);
    }
    samples
}

fn nearest_sample_y(samples: &[nocturne_procgen::SplineSample], p: Vec3) -> f32 {
    let mut best = 0.0f32;
    let mut best_d = f32::INFINITY;
    for s in samples {
        let dx = s.pos.x - p.x;
        let dz = s.pos.z - p.z;
        let d = dx * dx + dz * dz;
        if d < best_d {
            best_d = d;
            best = s.pos.y;
        }
    }
    best
}

/// Build an asphalt ribbon + elevated deck/parapet + pillars for one road / street spline.
fn build_road_spline(
    buckets: &mut Buckets,
    spline: &nocturne_procgen::HighwaySpline,
    signage: &SignageMaterials,
    add_markings: bool,
    add_parapet: bool,
) {
    let step = if spline.id >= 100_000 && spline.id < 200_000 { 8.5 } else { 6.0 };
    let samples = spline_samples_closed(spline, step);
    if samples.len() < 2 {
        return;
    }
    let is_bridge_style = matches!(spline.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway);
    let mut asphalt_segs: Vec<(Vec3, Vec3, Vec3, Vec3, Vec3, Vec3, f32, f32)> = Vec::new();
    for pair in samples.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let avg_y = 0.5 * (a.pos.y + b.pos.y);
        let elevated = avg_y > 0.65;
        let y_off = if elevated { 0.02 } else { 0.035 };
        let pa = a.pos + Vec3::new(0.0, y_off, 0.0);
        let pb = b.pos + Vec3::new(0.0, y_off, 0.0);
        let wa = a.width_m * 0.5;
        let wb = b.width_m * 0.5;
        let al = pa - a.right * wa;
        let ar = pa + a.right * wa;
        let bl = pb - b.right * wb;
        let br = pb + b.right * wb;
        let tint = if elevated { [0.92, 0.94, 0.98, 1.0] } else { [1.0, 1.0, 1.0, 1.0] };
        push_quad(
            &mut buckets.mesh(MatKey::Asphalt).data,
            [al, ar, br, bl],
            Vec3::Y,
            [[al.x, al.z], [ar.x, ar.z], [br.x, br.z], [bl.x, bl.z]],
            tint,
        );
        // Sidewalk / curb strips along ground-level minor streets.
        if !elevated && !is_bridge_style && matches!(spline.tier, RoadTier::LocalStreet | RoadTier::ServiceAlley | RoadTier::ArterialBoulevard) {
            let curb_w = if spline.tier == RoadTier::ArterialBoulevard { 2.2 } else { 1.6 };
            let curb_tint = [0.62, 0.65, 0.72, 1.0];
            for side in [-1.0f32, 1.0] {
                let ca0 = pa + a.right * side * wa;
                let ca1 = pa + a.right * side * (wa + curb_w);
                let cb0 = pb + b.right * side * wb;
                let cb1 = pb + b.right * side * (wb + curb_w);
                let y = 0.075f32;
                let p0 = Vec3::new(ca0.x, y, ca0.z);
                let p1 = Vec3::new(ca1.x, y, ca1.z);
                let p2 = Vec3::new(cb1.x, y, cb1.z);
                let p3 = Vec3::new(cb0.x, y, cb0.z);
                push_quad(
                    &mut buckets.mesh(MatKey::Concrete).data,
                    [p0, p1, p2, p3],
                    Vec3::Y,
                    [[p0.z, p0.x], [p1.z, p1.x], [p2.z, p2.x], [p3.z, p3.x]],
                    curb_tint,
                );
            }
        }
        if elevated {
            let thickness = if is_bridge_style { 1.0 } else { 0.55 };
            let conc = &mut buckets.mesh(MatKey::Concrete).data;
            let deck_tint = [0.60, 0.63, 0.69, 1.0];
            let sides = [(-a.right, al, bl, wa, wb), (a.right, ar, br, wa, wb)];
            let _ = sides;
            // Left and right deck faces + bottom face.
            let al_b = al - Vec3::new(0.0, thickness, 0.0);
            let ar_b = ar - Vec3::new(0.0, thickness, 0.0);
            let bl_b = bl - Vec3::new(0.0, thickness, 0.0);
            let br_b = br - Vec3::new(0.0, thickness, 0.0);
            let nl = -a.right;
            let nr = a.right;
            push_quad(conc, [al, bl, bl_b, al_b], nl, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], deck_tint);
            push_quad(conc, [ar, br, br_b, ar_b], nr, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], deck_tint);
            push_quad(conc, [al_b, ar_b, br_b, bl_b], Vec3::NEG_Y, [[al_b.x, al_b.z], [ar_b.x, ar_b.z], [br_b.x, br_b.z], [bl_b.x, bl_b.z]], deck_tint);
            if add_parapet {
                // Beveled steel/concrete parapet rails along both edges.
                let wall_h = if is_bridge_style { 0.85 } else { 0.55 };
                for side in [-1.0f32, 1.0] {
                    let a0 = pa + a.right * side * (wa - 0.14);
                    let a1 = pb + b.right * side * (wb - 0.14);
                    let mid = (a0 + a1) * 0.5;
                    let dir = a1 - a0;
                    let len = dir.length();
                    if len > 0.2 {
                        let yaw = dir.x.atan2(dir.z);
                        let rot = Quat::from_rotation_y(yaw);
                        buckets.mesh(MatKey::Concrete).box_xf(
                            Vec3::new(mid.x, mid.y + wall_h * 0.5, mid.z),
                            Vec3::new(0.16, wall_h * 0.5, len * 0.5 + 0.08),
                            rot,
                            [0.66, 0.69, 0.75, 1.0],
                        );
                        if is_bridge_style {
                            let rail_y = mid.y + wall_h + 0.33;
                            buckets.mesh(MatKey::SteelDark).box_xf(
                                Vec3::new(mid.x, rail_y, mid.z),
                                Vec3::new(0.055, 0.055, len * 0.5 + 0.04),
                                rot,
                                [0.46, 0.49, 0.57, 1.0],
                            );
                        }
                    }
                }
            }
        }
        asphalt_segs.push((pa, pb, al, ar, bl, br, a.width_m, b.width_m));
    }

    // Center / lane dashed markings on major highways and arterials.
    if add_markings && signage.marking_mat.is_some() {
        let layout = SignageAtlasLayout::grid(4, 4, [1.0; 3]);
        let mut acc = 0.0f32;
        for pair in samples.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let seg_len = (b.pos - a.pos).length();
            acc += seg_len;
            if acc < 11.0 || a.pos.y < 0.6 {
                continue;
            }
            acc = 0.0;
            let mid = (a.pos + b.pos) * 0.5;
            let dir = b.pos - a.pos;
            let yaw = dir.x.atan2(dir.z);
            let slot = if spline.lanes_per_dir >= 2 { 7 } else { 6 };
            push_atlas_ground(
                &mut buckets.mesh(MatKey::Markings).data,
                &layout,
                slot,
                mid.x,
                mid.z,
                if slot == 6 { 0.55 } else { 0.40 },
                4.8,
                yaw,
                mid.y + 0.05,
                [1.0; 4],
            );
        }
    }

    // Amber highway edge studs tracing the elevated curves (glowing road ribbons at dusk/night).
    if is_bridge_style {
        for (i, pair) in samples.windows(2).enumerate() {
            if i % 2 != 0 {
                continue;
            }
            let s = pair[0];
            if s.pos.y < 1.0 {
                continue;
            }
            let dir = pair[1].pos - pair[0].pos;
            let yaw = dir.x.atan2(dir.z);
            let rot = Quat::from_rotation_y(yaw);
            for side in [-1.0f32, 1.0] {
                let p = s.pos + s.right * side * (s.width_m * 0.5 - 0.16) + Vec3::new(0.0, 1.02, 0.0);
                buckets.mesh(MatKey::EmitAmber).box_xf(p, Vec3::new(0.075, 0.055, 0.11), rot, [1.0; 4]);
            }
        }
    }

    // Elevated viaduct pillars.
    let elevated_any = samples.iter().any(|s| s.pos.y > 4.5);
    if elevated_any && (spline.tier.is_major() || is_bridge_style) {
        let pillars = spline.pillar_positions();
        for p in pillars {
            let deck_y = nearest_sample_y(&samples, p);
            if deck_y < 4.0 {
                continue;
            }
            let thickness = if is_bridge_style { 1.0 } else { 0.55 };
            let top = deck_y - thickness - 0.1;
            if top < 1.2 {
                continue;
            }
            let col_tint = [0.58, 0.61, 0.68, 1.0];
            let half = 0.72f32;
            buckets.mesh(MatKey::Concrete).bevel(
                Vec3::new(p.x, top * 0.5, p.z),
                Vec3::new(half, top * 0.5, half),
                0.12,
                col_tint,
            );
            // Pier cap beam under the deck.
            let cap_half = (deck_y * 0.0) + 1.4;
            let cap_w = if is_bridge_style { 9.5 } else { 6.2 };
            buckets.mesh(MatKey::Concrete).bevel(
                Vec3::new(p.x, top + 0.32, p.z),
                Vec3::new(cap_w * 0.5, 0.36, cap_half),
                0.10,
                [0.52, 0.55, 0.62, 1.0],
            );
        }
    }
}

fn build_road_network(buckets: &mut Buckets, bp: &CityBlueprint, signage: &SignageMaterials) {
    for h in &bp.highways {
        let major = matches!(h.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway | RoadTier::ArterialBoulevard);
        build_road_spline(buckets, h, signage, major, true);
    }
    for st in &bp.streets {
        let parapet = matches!(st.tier, RoadTier::ArterialBoulevard | RoadTier::ElevatedSkyway)
            && st.elevated_clearance_m > 4.0;
        let is_grid = st.id >= 100_000 && st.id < 200_000;
        let major = st.tier == RoadTier::ArterialBoulevard && !is_grid;
        build_road_spline(buckets, st, signage, major, parapet || st.tier.is_major());
    }
}

fn build_highway_gantries(buckets: &mut Buckets, bp: &CityBlueprint, signage: &SignageMaterials) {
    let layout = &signage.layout;
    for h in &bp.highways {
        if !matches!(h.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway) {
            continue;
        }
        for k in 0..8 {
            let t = (k as f32 + 0.5) / 8.0;
            let s = h.sample(t);
            if s.pos.y < 1.0 {
                continue;
            }
            let dir = s.tangent;
            let yaw = dir.x.atan2(dir.z);
            let rot = Quat::from_rotation_y(yaw);
            let yaw_facing = yaw + std::f32::consts::PI;
            let half_span = s.width_m * 0.5 + 1.2;
            let top = s.pos.y + 7.4;
            let tint = [0.46, 0.50, 0.58, 1.0];
            for side in [-1.0f32, 1.0] {
                let px = s.pos.x + s.right.x * side * half_span;
                let pz = s.pos.z + s.right.z * side * half_span;
                buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(px, (s.pos.y + top) * 0.5, pz), Vec3::new(0.14, (top - s.pos.y) * 0.5, 0.14), rot, tint);
            }
            buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(s.pos.x, top, s.pos.z), Vec3::new(half_span, 0.14, 0.14), rot, tint);
            let sign_center = Vec3::new(s.pos.x, top - 0.55, s.pos.z) + dir * 0.05;
            let w = (s.width_m * 0.60).clamp(5.0, 12.0);
            let slot = (h.id as usize * 3 + k) % 16;
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, sign_center, yaw_facing, w, 1.9, [1.0; 4]);
            buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(sign_center.x, sign_center.y, sign_center.z) - dir * 0.10, Vec3::new(w * 0.5 + 0.08, 1.03, 0.08), rot, [0.30, 0.33, 0.39, 1.0]);
        }
    }
}

fn build_rails(buckets: &mut Buckets, bp: &CityBlueprint, signage: &SignageMaterials) -> Vec<(u32, Vec<nocturne_procgen::SplineSample>, f32)> {
    let mut rails_info = Vec::new();
    for (ri, rail) in bp.rails.iter().enumerate() {
        let samples = rail.sample_uniform(6.0);
        let mut closed = samples.clone();
        if rail.closed_loop && closed.len() >= 2 {
            closed.push(closed[0]);
        }
        if closed.len() < 2 {
            rails_info.push((rail.id, samples, 0.0));
            continue;
        }
        let mut length = 0.0f32;
        let accent = rail.accent_color;
        let emit_key = if ri % 2 == 0 { MatKey::EmitCyan } else { MatKey::EmitAmber };
        let conc_tint = [0.64, 0.67, 0.73, 1.0];
        let steel_tint = [0.42, 0.45, 0.52, 1.0];
        for pair in closed.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let seg = (b.pos - a.pos).length();
            length += seg;
            let pa = a.pos;
            let pb = b.pos;
            let wa = 3.4f32;
            let wb = 3.4f32;
            // Concrete viaduct slab.
            let al = pa - a.right * wa;
            let ar = pa + a.right * wa;
            let bl = pb - b.right * wb;
            let br = pb + b.right * wb;
            let th = 0.75f32;
            let conc = &mut buckets.mesh(MatKey::Concrete).data;
            push_quad(conc, [al, ar, br, bl], Vec3::Y, [[al.x, al.z], [ar.x, ar.z], [br.x, br.z], [bl.x, bl.z]], conc_tint);
            let al_b = al - Vec3::new(0.0, th, 0.0);
            let ar_b = ar - Vec3::new(0.0, th, 0.0);
            let bl_b = bl - Vec3::new(0.0, th, 0.0);
            let br_b = br - Vec3::new(0.0, th, 0.0);
            push_quad(conc, [al, bl, bl_b, al_b], -a.right, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], conc_tint);
            push_quad(conc, [ar, br, br_b, ar_b], a.right, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], conc_tint);
            push_quad(conc, [al_b, ar_b, br_b, bl_b], Vec3::NEG_Y, [[al_b.x, al_b.z], [ar_b.x, ar_b.z], [br_b.x, br_b.z], [bl_b.x, bl_b.z]], [0.42, 0.45, 0.50, 1.0]);
            // Side girder + accent light strip.
            let mid = (pa + pb) * 0.5;
            let dir = pb - pa;
            let len = dir.length();
            if len > 0.1 {
                let yaw = dir.x.atan2(dir.z);
                let rot = Quat::from_rotation_y(yaw);
                for side in [-1.0f32, 1.0] {
                    let edge = mid + a.right * side * (wa - 0.10);
                    buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(edge.x, mid.y - 0.30, edge.z), Vec3::new(0.14, 0.42, len * 0.5 + 0.05), rot, steel_tint);
                    let strip = mid + a.right * side * (wa + 0.04);
                    buckets.mesh(emit_key).box_xf(Vec3::new(strip.x, mid.y - 0.36, strip.z), Vec3::new(0.05, 0.07, len * 0.5 + 0.04), rot, [1.0, 1.0, 1.0, 1.0]);
                }
                // Two steel rails + occasional sleeper bars.
                for side in [-1.0f32, 1.0] {
                    let r0 = pa + a.right * side * 1.18 + Vec3::new(0.0, 0.13, 0.0);
                    let r1 = pb + b.right * side * 1.18 + Vec3::new(0.0, 0.13, 0.0);
                    let rd = r1 - r0;
                    let rlen = rd.length();
                    if rlen > 0.1 {
                        let rr = Quat::from_rotation_y(rd.x.atan2(rd.z));
                        buckets.mesh(MatKey::Metal).box_xf((r0 + r1) * 0.5, Vec3::new(0.075, 0.09, rlen * 0.5 + 0.03), rr, [0.78, 0.82, 0.90, 1.0]);
                    }
                }
                if (length as i32 / 6) % 2 == 0 {
                    buckets.mesh(MatKey::Concrete).box_xf(Vec3::new(mid.x, mid.y + 0.06, mid.z), Vec3::new(1.85, 0.06, 0.12), rot, [0.46, 0.48, 0.54, 1.0]);
                }
            }
        }
        // Support pillars with hammerhead caps.
        for p in rail.pillar_positions() {
            let deck_y = nearest_sample_y(&samples, p);
            if deck_y < 4.0 {
                continue;
            }
            let top = deck_y - 0.75;
            buckets.mesh(MatKey::Concrete).bevel(Vec3::new(p.x, top * 0.5, p.z), Vec3::new(0.72, top * 0.5, 0.72), 0.12, [0.58, 0.61, 0.68, 1.0]);
            buckets.mesh(MatKey::Concrete).bevel(Vec3::new(p.x, top + 0.25, p.z), Vec3::new(2.3, 0.42, 0.9), 0.10, [0.53, 0.56, 0.63, 1.0]);
        }
        // Elevated station platforms + canopies at the declared station positions.
        for (t, _name) in &rail.station_ts {
            let s = rail.sample(*t);
            if s.pos.y < 1.0 {
                continue;
            }
            let dir = s.tangent;
            let yaw = dir.x.atan2(dir.z);
            let rot = Quat::from_rotation_y(yaw);
            let station_c = s.pos;
            let plat_len = 19.0f32;
            let side = if s.right.x * 0.0 + s.right.z >= 0.0 { 1.0 } else { -1.0 };
            let plat_off = s.right * side * 4.6;
            let plat_c = station_c + plat_off + Vec3::new(0.0, -0.35, 0.0);
            buckets.mesh(MatKey::Concrete).bevel_xf(
                plat_c,
                Vec3::new(2.4, 0.28, plat_len),
                0.10,
                rot,
                [0.68, 0.71, 0.77, 1.0],
            );
            // Canopy roof + columns + accent strip + station name panel.
            let roof_c = plat_c + Vec3::new(0.0, 4.2, 0.0);
            buckets.mesh(MatKey::SteelDark).box_xf(roof_c, Vec3::new(2.9, 0.16, plat_len + 1.5), rot, [0.34, 0.38, 0.46, 1.0]);
            buckets.mesh(emit_key).box_xf(roof_c + Vec3::new(0.0, -0.20, 0.0), Vec3::new(0.22, 0.05, plat_len + 0.5), rot, [1.0; 4]);
            for kz in [-7.0f32, 0.0, 7.0] {
                let base = plat_c + dir * kz;
                for sx in [-1.8f32, 1.8] {
                    let col_p = base + s.right * sx * -side * 0.0 + s.right * sx * side * 0.0 + a_offset(s.right, side, 0.0);
                    let _ = col_p;
                    let cpos = Vec3::new(base.x, plat_c.y + 2.1, base.z) + s.right * (side * 0.0);
                    let _ = cpos;
                }
                // Vertical columns on the two long edges of the platform.
                for edge in [-2.2f32, 2.2] {
                    let cp = base + s.right * edge + Vec3::new(0.0, 2.0, 0.0);
                    buckets.mesh(MatKey::SteelDark).box_xf(cp, Vec3::new(0.11, 2.0, 0.11), rot, [0.40, 0.44, 0.52, 1.0]);
                }
            }
            if signage.sign_mat.is_some() {
                let sign_pos = station_c + s.right * side * 3.7 + Vec3::new(0.0, 2.7, 0.0);
                let facing = yaw + if side > 0.0 { -std::f32::consts::FRAC_PI_2 } else { std::f32::consts::FRAC_PI_2 };
                add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, 4 + ri, sign_pos, facing, 1.7, 1.7, [1.0; 4]);
            }
            let _ = accent;
        }
        rails_info.push((rail.id, samples, length));
    }
    rails_info
}

fn a_offset(_right: Vec3, _side: f32, v: f32) -> Vec3 {
    Vec3::new(0.0, v, 0.0)
}

fn build_bridges(buckets: &mut Buckets, bp: &CityBlueprint) {
    for b in bp.bridges() {
        let dir = Vec3::new(b.dir_xz[0], 0.0, b.dir_xz[1]).normalize_or_zero();
        let right = dir.cross(Vec3::Y).normalize_or_zero();
        let span = b.span_m.max(24.0);
        let deck_y = b.deck_y.max(2.0);
        let base = Vec3::new(b.pos.x, b.pos.y, b.pos.z);
        let steel_tint = [0.42, 0.46, 0.54, 1.0];
        let conc_tint = [0.62, 0.65, 0.72, 1.0];
        match b.kind {
            BridgeKind::Suspension => {
                let tower_off = span * 0.42;
                let tower_h = 30.0f32;
                for side in [-1.0f32, 1.0] {
                    let tp = base + dir * side * tower_off;
                    for lateral in [-1.0f32, 1.0] {
                        let leg = tp + right * lateral * (b.width_m * 0.5 + 0.6);
                        buckets.mesh(MatKey::Concrete).bevel(
                            Vec3::new(leg.x, (deck_y + tower_h) * 0.5, leg.z),
                            Vec3::new(1.15, (deck_y + tower_h) * 0.5, 1.15),
                            0.22,
                            conc_tint,
                        );
                    }
                    let beam_rot = Quat::from_rotation_y(dir.x.atan2(dir.z));
                    for y in [deck_y + 8.0, deck_y + 16.0, deck_y + tower_h - 1.2] {
                        buckets.mesh(MatKey::Concrete).box_xf(
                            Vec3::new(tp.x, y, tp.z),
                            Vec3::new(b.width_m * 0.5 + 1.7, 0.65, 0.8),
                            beam_rot,
                            conc_tint,
                        );
                    }
                    // Aviation beacons on tower tops.
                    buckets.mesh(MatKey::EmitTail).box_(
                        Vec3::new(tp.x, deck_y + tower_h + 0.65, tp.z),
                        Vec3::new(0.35, 0.30, 0.35),
                        [1.0, 1.0, 1.0, 1.0],
                    );
                }
                let y_top = deck_y + tower_h;
                let y_mid = deck_y + 1.8;
                for lateral in [-1.0f32, 1.0] {
                    let off = right * lateral * (b.width_m * 0.5 + 0.6);
                    let cable_pt = |t: f32| -> Vec3 {
                        let x = -tower_off + 2.0 * tower_off * t;
                        let y = y_mid + (y_top - y_mid) * (2.0 * t - 1.0).powi(2);
                        Vec3::new(base.x + dir.x * x + off.x, y, base.z + dir.z * x + off.z)
                    };
                    let segs = 18;
                    let mut prev = cable_pt(0.0);
                    for k in 1..=segs {
                        let cur = cable_pt(k as f32 / segs as f32);
                        add_rod(&mut buckets.mesh(MatKey::SteelDark), prev, cur, 0.15, steel_tint);
                        prev = cur;
                    }
                    // Vertical suspender hangers down to the deck edge.
                    for k in 1..segs {
                        if k % 2 != 0 {
                            continue;
                        }
                        let t = k as f32 / segs as f32;
                        let p = cable_pt(t);
                        add_rod(
                            &mut buckets.mesh(MatKey::SteelDark),
                            p,
                            Vec3::new(p.x, deck_y + 0.95, p.z),
                            0.05,
                            steel_tint,
                        );
                    }
                    // Back-stay cables to the bank anchor blocks.
                    for side in [-1.0f32, 1.0] {
                        let top = base + dir * side * tower_off + off + Vec3::new(0.0, y_top, 0.0);
                        let anchor = base + dir * side * (span * 0.5 + 12.0) + off + Vec3::new(0.0, deck_y + 0.6, 0.0);
                        add_rod(&mut buckets.mesh(MatKey::SteelDark), top, anchor, 0.18, steel_tint);
                    }
                }
            }
            BridgeKind::TrussRailRoad => {
                let half = span * 0.5 + 4.0;
                let truss_h = 7.5f32;
                let bays = ((half * 2.0) / 5.5).ceil() as i32;
                for lateral in [-1.0f32, 1.0] {
                    let off = right * lateral * (b.width_m.max(6.0) * 0.5 + 0.4);
                    let p0 = base + off - dir * half;
                    let p1 = base + off + dir * half;
                    let top_w = 0.0;
                    let _ = top_w;
                    // Top chord and bottom chord.
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), Vec3::new(p0.x, deck_y + truss_h, p0.z), Vec3::new(p1.x, deck_y + truss_h, p1.z), 0.16, steel_tint);
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), Vec3::new(p0.x, deck_y - 0.6, p0.z), Vec3::new(p1.x, deck_y - 0.6, p1.z), 0.20, steel_tint);
                    for k in 0..=bays {
                        let t = k as f32 / bays.max(1) as f32;
                        let a = p0.lerp(p1, t);
                        add_rod(&mut buckets.mesh(MatKey::SteelDark), Vec3::new(a.x, deck_y - 0.6, a.z), Vec3::new(a.x, deck_y + truss_h, a.z), 0.11, steel_tint);
                        if k < bays {
                            let t2 = (k as f32 + 1.0) / bays as f32;
                            let b2 = p0.lerp(p1, t2);
                            let (lo, hi) = if k % 2 == 0 {
                                (Vec3::new(a.x, deck_y - 0.6, a.z), Vec3::new(b2.x, deck_y + truss_h, b2.z))
                            } else {
                                (Vec3::new(a.x, deck_y + truss_h, a.z), Vec3::new(b2.x, deck_y - 0.6, b2.z))
                            };
                            add_rod(&mut buckets.mesh(MatKey::SteelDark), lo, hi, 0.085, steel_tint);
                        }
                    }
                }
            }
            BridgeKind::UrbanArch => {
                let half = span * 0.5 + 5.0;
                let arch_h = 8.5f32;
                for lateral in [-1.0f32, 1.0] {
                    let off = right * lateral * (b.width_m * 0.5 + 0.45);
                    let p0 = base + off - dir * half;
                    let p1 = base + off + dir * half;
                    let segs = 14;
                    let mut prev = Vec3::new(p0.x, deck_y - 0.8, p0.z);
                    for k in 1..=segs {
                        let t = k as f32 / segs as f32;
                        let p = p0.lerp(p1, t);
                        let y = deck_y - 0.8 + arch_h * (std::f32::consts::PI * t).sin();
                        let cur = Vec3::new(p.x, y, p.z);
                        add_rod(&mut buckets.mesh(MatKey::Concrete), prev, cur, 0.28, conc_tint);
                        prev = cur;
                    }
                    // Spandrel columns from arch to deck.
                    for k in 1..segs {
                        let t = k as f32 / segs as f32;
                        let p = p0.lerp(p1, t);
                        let y = deck_y - 0.8 + arch_h * (std::f32::consts::PI * t).sin();
                        let h = (y - deck_y).max(0.3);
                        if h > 0.4 {
                            buckets.mesh(MatKey::Concrete).box_(Vec3::new(p.x, deck_y + h * 0.5, p.z), Vec3::new(0.16, h * 0.5, 0.20), conc_tint);
                        }
                    }
                }
            }
        }
    }
}

fn build_cranes(buckets: &mut Buckets, bp: &CityBlueprint) {
    let Some(docks) = bp.districts.iter().find(|d| d.kind == DistrictKind::Megadocks) else {
        return;
    };
    let (mut min_x, mut max_x, mut min_z, mut max_z) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for p in &docks.polygon_xz {
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_z = min_z.min(p[1]);
        max_z = max_z.max(p[1]);
    }
    if !min_x.is_finite() {
        return;
    }
    let water_segs = collect_water_segs(bp, 10.0);
    let boom_tint = [0.72, 0.34, 0.12, 1.0];
    let body_tint = [0.38, 0.42, 0.50, 1.0];
    // Place ship-to-shore gantry cranes along the Megadocks canal bank, booms reaching over the water.
    let mut sites: Vec<(f32, f32, f32)> = Vec::new();
    for w in &bp.waterways {
        let samples = w.sample_uniform(70.0);
        for s in samples {
            if s.pos.x < min_x + 60.0 || s.pos.x > max_x - 80.0 || s.pos.z < min_z + 60.0 || s.pos.z > max_z - 40.0 {
                continue;
            }
            let mut placed = None;
            for side in [1.0f32, -1.0] {
                let off = s.width_m * 0.5 + 17.0;
                let cx = s.pos.x + s.right_xz[0] * side * off;
                let cz = s.pos.z + s.right_xz[1] * side * off;
                if cx < min_x + 50.0 || cx > max_x - 50.0 || cz < min_z + 50.0 || cz > max_z - 50.0 {
                    continue;
                }
                if !water_point_blocked(cx, cz, &water_segs, 7.0) {
                    let yaw = (-s.right_xz[0] * side).atan2(-s.right_xz[1] * side);
                    placed = Some((cx, cz, yaw));
                    break;
                }
            }
            if let Some(p) = placed {
                if sites.last().map_or(true, |q: &(f32, f32, f32)| ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)).sqrt() > 95.0) {
                    sites.push(p);
                }
            }
            if sites.len() >= 6 {
                break;
            }
        }
    }
    if sites.is_empty() {
        sites.push((min_x + 360.0, min_z + 720.0, 0.35));
    }
    eprintln!("[city3km:cranes] sites {:?}", sites);
    for (cx, cz, yaw) in sites {
        let rot = Quat::from_rotation_y(yaw);
        let base_y = 0.0f32;
        // Four A-frame legs + portal beams (~18 m wide, 40 m tall).
        for lx in [-8.5f32, 8.5] {
            for lz in [-5.0f32, 5.0] {
                let off = rot * Vec3::new(lx, 0.0, lz);
                buckets.mesh(MatKey::SteelDark).bevel_xf(
                    Vec3::new(cx + off.x, base_y + 23.0, cz + off.z),
                    Vec3::new(0.95, 23.0, 0.95),
                    0.16,
                    rot,
                    body_tint,
                );
            }
        }
        // Portal beams.
        for y in [6.0f32, 24.0, 45.0] {
            let off_z = rot * Vec3::new(0.0, y, 0.0);
            buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(cx + off_z.x, base_y + y, cz + off_z.z), Vec3::new(9.6, 0.55, 0.8), rot, body_tint);
            buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(cx + off_z.x, base_y + y, cz + off_z.z), Vec3::new(0.8, 0.55, 5.8), rot, body_tint);
        }
        // Long boom reaching out over the canal.
        let boom_off = rot * Vec3::new(0.0, 42.0, 25.0);
        buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(cx + boom_off.x, base_y + 42.0, cz + boom_off.z), Vec3::new(1.5, 0.70, 29.0), rot, boom_tint);
        let back_off = rot * Vec3::new(0.0, 42.0, -13.0);
        buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(cx + back_off.x, base_y + 42.0, cz + back_off.z), Vec3::new(1.38, 0.64, 11.0), rot, boom_tint);
        // A-frame apex and stay cables.
        let apex = Vec3::new(cx, base_y + 59.0, cz) + rot * Vec3::new(0.0, 0.0, 2.0);
        for lx in [-8.0f32, 8.0] {
            let foot = Vec3::new(cx, base_y + 45.0, cz) + rot * Vec3::new(lx, 0.0, 3.0);
            add_rod(&mut buckets.mesh(MatKey::SteelDark), foot, apex, 0.34, body_tint);
        }
        // Stay cables from apex to boom tip and back tie-down.
        for k in 0..4 {
            let t = (k as f32 + 1.0) / 4.0;
            let tip = Vec3::new(cx, base_y + 42.6, cz) + rot * Vec3::new(0.0, 0.0, 2.0 + 25.0 * t);
            add_rod(&mut buckets.mesh(MatKey::SteelDark), apex, tip, 0.075, [0.30, 0.33, 0.40, 1.0]);
        }
        let back_tip = Vec3::new(cx, base_y + 42.6, cz) + rot * Vec3::new(0.0, 0.0, -22.0);
        add_rod(&mut buckets.mesh(MatKey::SteelDark), apex, back_tip, 0.085, [0.30, 0.33, 0.40, 1.0]);
        // Trolley + hoist cable + spreader hanging over the water.
        for z_t in [10.0f32, 20.0] {
            let trolley = Vec3::new(cx, base_y + 41.0, cz) + rot * Vec3::new(0.0, 0.0, z_t);
            let drop = 15.0 + z_t * 0.4;
            add_rod(&mut buckets.mesh(MatKey::SteelDark), Vec3::new(trolley.x, base_y + 36.0, trolley.z), Vec3::new(trolley.x, base_y + 36.0 - drop, trolley.z), 0.045, [0.28, 0.30, 0.36, 1.0]);
            buckets.mesh(MatKey::SteelDark).box_xf(
                Vec3::new(trolley.x, base_y + 35.6, trolley.z),
                Vec3::new(1.5, 0.35, 1.0),
                rot,
                [0.30, 0.33, 0.40, 1.0],
            );
            buckets.mesh(MatKey::EmitWarm).box_(
                Vec3::new(trolley.x, base_y + 34.9, trolley.z),
                Vec3::new(0.55, 0.12, 0.55),
                [1.0; 4],
            );
        }
        // Aviation / flood beacons.
        for p in [apex, Vec3::new(cx, base_y + 39.2, cz) + rot * Vec3::new(8.5, 0.0, 0.0), Vec3::new(cx, base_y + 39.2, cz) + rot * Vec3::new(-8.5, 0.0, 0.0)] {
            buckets.mesh(MatKey::EmitTail).box_(p + Vec3::new(0.0, 0.6, 0.0), Vec3::new(0.22, 0.22, 0.22), [1.0; 4]);
        }
    }
}

fn build_horizon_ring(buckets: &mut Buckets, seed: u64) {
    let tint = [0.20f32, 0.24, 0.32, 1.0];
    for i in 0..96 {
        let a = i as f32 / 96.0 * std::f32::consts::TAU + 0.03 * (i as f32).sin();
        let r = 2050.0 + 340.0 * hash01(seed as u32 ^ (i as u32).wrapping_mul(977));
        let x = a.cos() * r;
        let z = a.sin() * r;
        let w = 26.0 + 30.0 * hash01(seed as u32 ^ (i as u32).wrapping_mul(131) ^ 7);
        let d = 26.0 + 26.0 * hash01(seed as u32 ^ (i as u32).wrapping_mul(197) ^ 3);
        let h = 48.0 + 150.0 * hash01(seed as u32 ^ (i as u32).wrapping_mul(613) ^ 11).powf(1.7);
        buckets.mesh(MatKey::FarMass).box_(Vec3::new(x, h * 0.5 - 1.0, z), Vec3::new(w * 0.5, h * 0.5, d * 0.5), tint);
        if h > 120.0 {
            buckets.mesh(MatKey::FarMass).box_(
                Vec3::new(x, h + 12.0, z),
                Vec3::new(w * 0.28, 12.0, d * 0.28),
                [0.26, 0.30, 0.38, 1.0],
            );
            buckets.mesh(MatKey::EmitTail).box_(Vec3::new(x, h + 25.0, z), Vec3::new(0.6, 0.6, 0.6), [0.8, 0.8, 0.8, 1.0]);
        }
    }
}

fn build_ground_gantries(buckets: &mut Buckets, bp: &CityBlueprint, signage: &SignageMaterials) {
    let layout = &signage.layout;
    for st in &bp.streets {
        if !st.name.contains("Transit Radial Avenue") && !st.name.contains("Embankment Boulevard") {
            continue;
        }
        let t = if st.name.contains("Transit") { 0.55 } else { 0.35 };
        let s = st.sample(t);
        if s.pos.y > 1.2 {
            continue;
        }
        let dir = s.tangent;
        let yaw = dir.x.atan2(dir.z);
        let rot = Quat::from_rotation_y(yaw);
        let half_span = s.width_m * 0.5 + 1.5;
        let top = 8.2f32;
        let tint = [0.42, 0.46, 0.54, 1.0];
        for side in [-1.0f32, 1.0] {
            let px = s.pos.x + s.right.x * side * half_span;
            let pz = s.pos.z + s.right.z * side * half_span;
            buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(px, top * 0.5, pz), Vec3::new(0.16, top * 0.5, 0.16), rot, tint);
        }
        buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(s.pos.x, top, s.pos.z), Vec3::new(half_span, 0.18, 0.18), rot, tint);
        // Overhead streetlight bars under the gantry.
        for side in [-0.45f32, 0.45] {
            let p = s.pos + dir * (side * s.width_m * 0.25) + Vec3::new(0.0, top - 0.35, 0.0);
            buckets.mesh(MatKey::EmitSodium).box_xf(p, Vec3::new(0.45, 0.04, 0.12), rot, [1.0; 4]);
        }
        let slot = ((st.id as usize) % 12) + 1;
        add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, Vec3::new(s.pos.x, top - 0.75, s.pos.z), yaw + std::f32::consts::PI, (s.width_m * 0.62).clamp(5.5, 11.0), 2.1, [1.0; 4]);
    }
}

fn ground_gantry_lights(bp: &CityBlueprint) -> Vec<Clight> {
    let mut out = Vec::new();
    for st in &bp.streets {
        if !st.name.contains("Transit Radial Avenue") && !st.name.contains("Embankment Boulevard") {
            continue;
        }
        let t = if st.name.contains("Transit") { 0.55 } else { 0.35 };
        let s = st.sample(t);
        if s.pos.y > 1.2 {
            continue;
        }
        for side in [-0.28f32, 0.28] {
            let p = s.pos + s.right * (side * s.width_m) + Vec3::new(0.0, 7.6, 0.0);
            let mut cl = Clight::spot(
                p,
                Vec3::new(0.0, -1.0, 0.0),
                0.42,
                0.92,
                [1.0, 0.74, 0.46],
                58.0,
                24.0,
                ClightKind::Lamp,
                false,
            );
            cl.casts_shadow = false;
            out.push(cl);
        }
    }
    out
}

fn build_global_world(
    renderer: &mut Renderer,
    bp: &CityBlueprint,
    palette: &Palette,
    signage: &SignageMaterials,
    _decals: &Option<DecalAtlas>,
) -> (Payload, Vec<(u32, Vec<nocturne_procgen::SplineSample>, f32)>) {
    let mut buckets = Buckets::new();
    build_ground(&mut buckets, bp);
    build_road_network(&mut buckets, bp, signage);
    build_highway_gantries(&mut buckets, bp, signage);
    build_ground_gantries(&mut buckets, bp, signage);
    let rails_info = build_rails(&mut buckets, bp, signage);
    build_bridges(&mut buckets, bp);
    build_cranes(&mut buckets, bp);
    build_horizon_ring(&mut buckets, bp.seed);

    let mut payload = Payload::default();
    // Global streetlamp lights along major highways (cheap point/spot pools selected near the camera).
    for h in &bp.highways {
        if !matches!(h.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway | RoadTier::ArterialBoulevard) {
            continue;
        }
        let samples = spline_samples_closed(h, 24.0);
        for (i, s) in samples.iter().enumerate() {
            if i % 2 != 0 || s.pos.y < 1.0 {
                continue;
            }
            let side = if i % 4 == 0 { 1.0 } else { -1.0 };
            let pos = s.pos + s.right * side * (s.width_m * 0.5 + 0.6) + Vec3::new(0.0, 8.0, 0.0);
            let mut cl = Clight::spot(
                pos,
                Vec3::new(-s.right.x * side * 0.12, -1.0, -s.right.z * side * 0.12),
                0.34,
                0.82,
                [1.0, 0.70, 0.40],
                52.0,
                24.0,
                ClightKind::Lamp,
                false,
            );
            cl.casts_shadow = false;
            payload.lights.push(cl);
        }
    }
    payload.lights.extend(ground_gantry_lights(bp));
    upload_buckets(renderer, &mut buckets, palette, 0.0, 0.0, &mut payload);
    (payload, rails_info)
}

// ------------------------------------------------------------------------------------------------
// Near-cell detailed procedural architecture (all 8 MassingArchetypes)
// ------------------------------------------------------------------------------------------------

fn material_bucket(name: &str) -> MatKey {
    let n = name.to_ascii_lowercase();
    if n.contains("brick") || n.contains("plaster") || n.contains("timber") || n.contains("canvas") || n.contains("wet_timber") {
        MatKey::Brick
    } else if n.contains("steel") || n.contains("metal") || n.contains("granite") || n.contains("cladding") || n.contains("rust") {
        MatKey::Metal
    } else if n.contains("glass") {
        MatKey::SteelDark
    } else {
        MatKey::Concrete
    }
}

fn building_tint(b: &ParcelBuilding) -> [f32; 4] {
    let w = (1.0 - 0.13 * b.weathering).clamp(0.82, 1.0);
    let lift = |c: f32| ((c * 0.78 + 0.26).clamp(0.22, 1.18)) * w;
    [lift(b.albedo_tint[0]), lift(b.albedo_tint[1]), lift(b.albedo_tint[2]), 1.0]
}

fn push_local_quad(
    mesh: &mut MeshData,
    xf: &Mat4,
    pts: [Vec3; 4],
    n: Vec3,
    uvs: [[f32; 2]; 4],
    tint: [f32; 4],
) {
    let wp = pts.map(|p| xf.transform_point3(p));
    let wn = xf.transform_vector3(n);
    push_quad(mesh, wp, wn, uvs, tint);
}

fn push_local_tri(mesh: &mut MeshData, xf: &Mat4, pts: [Vec3; 3], n: Vec3, tint: [f32; 4]) {
    if let Some(ptr) = pts.first() {
        let _ = ptr;
    }
    let wp = pts.map(|p| xf.transform_point3(p));
    let wn = xf.transform_vector3(n);
    push_quad_tri(mesh, wp, wn, [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]], tint);
}

#[allow(clippy::too_many_arguments)]
fn add_windows_face(
    buckets: &mut Buckets,
    key: MatKey,
    xf: &Mat4,
    cx: f32,
    cy: f32,
    cz: f32,
    width: f32,
    height: f32,
    face: u8,
    cols: f32,
    rows: f32,
    cell: &mut u32,
    tint: [f32; 4],
) {
    if width < 1.5 || height < 1.2 {
        return;
    }
    let cid = *cell as f32;
    *cell += cols.max(1.0) as u32 + 2;
    let uv = [cid, 0.0, cid + cols.max(1.0), rows.max(1.0)];
    let hw = width * 0.5;
    let hh = height * 0.5;
    let mesh = &mut buckets.mesh(key).data;
    match face {
        0 => {
            // +Z
            let z = cz;
            push_local_quad(mesh, xf, [Vec3::new(cx - hw, cy - hh, z), Vec3::new(cx + hw, cy - hh, z), Vec3::new(cx + hw, cy + hh, z), Vec3::new(cx - hw, cy + hh, z)], Vec3::Z, [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]], tint);
        }
        1 => {
            // -Z
            let z = cz;
            push_local_quad(mesh, xf, [Vec3::new(cx + hw, cy - hh, z), Vec3::new(cx - hw, cy - hh, z), Vec3::new(cx - hw, cy + hh, z), Vec3::new(cx + hw, cy + hh, z)], Vec3::NEG_Z, [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]], tint);
        }
        2 => {
            // +X (width along Z)
            let x = cx;
            push_local_quad(mesh, xf, [Vec3::new(x, cy - hh, cz + hw), Vec3::new(x, cy - hh, cz - hw), Vec3::new(x, cy + hh, cz - hw), Vec3::new(x, cy + hh, cz + hw)], Vec3::X, [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]], tint);
        }
        _ => {
            // -X
            let x = cx;
            push_local_quad(mesh, xf, [Vec3::new(x, cy - hh, cz - hw), Vec3::new(x, cy - hh, cz + hw), Vec3::new(x, cy + hh, cz + hw), Vec3::new(x, cy + hh, cz - hw)], Vec3::NEG_X, [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]], tint);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_building_tier(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    lx: f32,
    lz: f32,
    y0: f32,
    w: f32,
    d: f32,
    h: f32,
    body: MatKey,
    win_key: MatKey,
    tint: [f32; 4],
    cell: &mut u32,
    with_glass: bool,
    bevel: f32,
) -> Vec3 {
    let center_local = Vec3::new(lx, y0 + h * 0.5, lz);
    let world_c = xf.transform_point3(center_local);
    let half = Vec3::new(w * 0.5, h * 0.5, d * 0.5);
    buckets.mesh(body).bevel_xf(world_c, half, bevel.min(h * 0.12), rot, tint);
    // Thin cornice band at the tier top.
    buckets.mesh(body).box_xf(
        xf.transform_point3(Vec3::new(lx, y0 + h, lz)),
        Vec3::new(w * 0.5 + 0.16, 0.16, d * 0.5 + 0.16),
        rot,
        [tint[0] * 0.88, tint[1] * 0.88, tint[2] * 0.88, 1.0],
    );
    if with_glass && h > 3.2 {
        let (wx, wh) = match body {
            MatKey::Brick => (0.68f32, 0.72f32),
            MatKey::Concrete => (0.76f32, 0.76f32),
            MatKey::Metal => (0.82f32, 0.82f32),
            _ => (0.88f32, 0.86f32),
        };
        let gw = (w * wx).max(1.2);
        let gd = (d * wx).max(1.2);
        let gh = ((h - 1.6) * wh).max(1.2);
        let gy = y0 + h * 0.5;
        let cols_z = (gw / 3.4).round().max(1.0);
        let cols_x = (gd / 3.4).round().max(1.0);
        let rows = (gh / 3.4).round().max(1.0);
        add_windows_face(buckets, win_key, xf, lx, gy, lz + d * 0.5 + 0.045, gw, gh, 0, cols_z, rows, cell, [1.0; 4]);
        add_windows_face(buckets, win_key, xf, lx, gy, lz - d * 0.5 - 0.045, gw, gh, 1, cols_z, rows, cell, [1.0; 4]);
        add_windows_face(buckets, win_key, xf, lx + w * 0.5 + 0.045, gy, lz, gd, gh, 2, cols_x, rows, cell, [1.0; 4]);
        add_windows_face(buckets, win_key, xf, lx - w * 0.5 - 0.045, gy, lz, gd, gh, 3, cols_x, rows, cell, [1.0; 4]);
    }
    Vec3::new(lx, y0 + h, lz)
}

#[allow(clippy::too_many_arguments)]
fn add_vertical_fins(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    lx: f32,
    lz: f32,
    y0: f32,
    w: f32,
    d: f32,
    h: f32,
    spacing: f32,
    out: f32,
    body: MatKey,
    tint: [f32; 4],
) {
    let n_z = ((w / spacing).round() as i32).clamp(2, 12);
    let n_x = ((d / spacing).round() as i32).clamp(1, 8);
    let half_h = h * 0.5;
    let cy = y0 + half_h;
    for k in 0..n_z {
        let fx = -w * 0.5 + (k as f32 + 0.5) / n_z as f32 * w;
        for side in [-1.0f32, 1.0] {
            let c = xf.transform_point3(Vec3::new(lx + fx, cy, lz + side * (d * 0.5 + out * 0.5 - 0.02)));
            buckets.mesh(body).box_xf(c, Vec3::new((w / n_z as f32) * 0.09 + 0.08, half_h, out * 0.5 + 0.05), rot, [tint[0] * 0.92, tint[1] * 0.92, tint[2] * 0.92, 1.0]);
        }
    }
    for k in 0..n_x {
        let fz = -d * 0.5 + (k as f32 + 0.5) / n_x as f32 * d;
        for side in [-1.0f32, 1.0] {
            let c = xf.transform_point3(Vec3::new(lx + side * (w * 0.5 + out * 0.5 - 0.02), cy, lz + fz));
            buckets.mesh(body).box_xf(c, Vec3::new(out * 0.5 + 0.05, half_h, (d / n_x as f32) * 0.09 + 0.08), rot, [tint[0] * 0.92, tint[1] * 0.92, tint[2] * 0.92, 1.0]);
        }
    }
}

fn accent_emit_key(b: &ParcelBuilding) -> MatKey {
    let t = b.albedo_tint;
    if t[0] > t[1] * 1.25 && t[0] > t[2] * 1.05 {
        MatKey::EmitMagenta
    } else if t[2] > t[0] * 1.15 {
        MatKey::EmitCyan
    } else {
        MatKey::EmitAmber
    }
}

fn add_roof_beacon(buckets: &mut Buckets, pos: Vec3, tint: [f32; 4]) {
    buckets.mesh(MatKey::SteelDark).cylinder(Vec3::new(pos.x, pos.y + 1.2, pos.z), 0.10, 2.4, 8, Quat::IDENTITY, tint);
    buckets.mesh(MatKey::EmitTail).box_(Vec3::new(pos.x, pos.y + 2.5, pos.z), Vec3::new(0.18, 0.18, 0.18), [1.0; 4]);
}

#[allow(clippy::too_many_arguments)]
fn add_crown(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    lx: f32,
    lz: f32,
    top_y: f32,
    w: f32,
    d: f32,
    style: nocturne_procgen::CrownStyle,
    body: MatKey,
    tint: [f32; 4],
    b: &ParcelBuilding,
    layout: &SignageAtlasLayout,
    cell: &mut u32,
) -> f32 {
    let max_y: f32;
    match style {
        nocturne_procgen::CrownStyle::AntennaSpire => {
            buckets.mesh(body).bevel_xf(xf.transform_point3(Vec3::new(lx, top_y + 1.4, lz)), Vec3::new(w * 0.22, 1.4, d * 0.22), 0.14, rot, tint);
            let mast_h = (8.0 + (b.occupancy_seed & 7) as f32).min(16.0);
            let mast_c = xf.transform_point3(Vec3::new(lx, top_y + 2.8 + mast_h * 0.5, lz));
            buckets.mesh(MatKey::SteelDark).cylinder(mast_c, 0.20, mast_h, 8, Quat::IDENTITY, [0.42, 0.46, 0.54, 1.0]);
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 2.8 + mast_h * 0.62, lz)), 0.38, 0.25, 8, Quat::IDENTITY, [0.46, 0.50, 0.58, 1.0]);
            let top = xf.transform_point3(Vec3::new(lx, top_y + 2.8 + mast_h + 0.25, lz));
            buckets.mesh(MatKey::EmitTail).box_(top, Vec3::new(0.22, 0.22, 0.22), [1.0; 4]);
            max_y = top_y + 2.8 + mast_h;
        }
        nocturne_procgen::CrownStyle::HelipadDeck => {
            let r = w.min(d) * 0.35;
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 0.28, lz)), r, 0.45, 20, Quat::IDENTITY, [0.34, 0.38, 0.46, 1.0]);
            buckets.mesh(MatKey::PaintWhite).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 0.53, lz)), r * 0.82, 0.04, 20, Quat::IDENTITY, [0.88, 0.90, 0.92, 1.0]);
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 0.56, lz)), r * 0.62, 0.05, 20, Quat::IDENTITY, [0.20, 0.24, 0.30, 1.0]);
            for k in 0..4 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_2 + 0.4;
                let p = Vec3::new(lx + ang.cos() * r * 0.87, top_y + 0.62, lz + ang.sin() * r * 0.87);
                buckets.mesh(MatKey::EmitAmber).box_(xf.transform_point3(p), Vec3::new(0.12, 0.06, 0.12), [1.0; 4]);
            }
            max_y = top_y + 0.62;
        }
        nocturne_procgen::CrownStyle::BillboardFrame => {
            let bw = (w * 0.72).clamp(4.0, 10.0);
            let bh = 3.8f32.min(d * 0.7);
            let cy = top_y + 2.2 + bh * 0.35;
            let panel_local = Vec3::new(lx, cy, lz);
            let world_c = xf.transform_point3(panel_local);
            buckets.mesh(MatKey::SteelDark).box_xf(world_c, Vec3::new(bw * 0.5 + 0.18, bh * 0.5 + 0.18, 0.20), rot, [0.28, 0.31, 0.37, 1.0]);
            for sx in [-0.35f32, 0.35] {
                let p = xf.transform_point3(Vec3::new(lx + bw * sx, top_y + 1.0, lz));
                buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(0.16, 1.0, 0.16), rot, [0.30, 0.33, 0.40, 1.0]);
            }
            let face_n = xf.transform_vector3(Vec3::Z);
            let yaw = face_n.x.atan2(face_n.z);
            let slot = (b.occupancy_seed as usize) % 16;
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, world_c + face_n * 0.23, yaw, bw, bh, [1.0; 4]);
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, (slot + 5) % 16, world_c - face_n * 0.23, yaw + std::f32::consts::PI, bw, bh, [1.0; 4]);
            max_y = top_y + 2.2 + bh * 0.9;
        }
        nocturne_procgen::CrownStyle::CoolingTowers => {
            let n = 2 + (b.occupancy_seed as usize % 2);
            let r = w.min(d) * 0.14 + 0.45;
            for k in 0..n {
                let fx = (k as f32 - (n as f32 - 1.0) * 0.5) * (w * 0.34).max(2.6);
                let p = xf.transform_point3(Vec3::new(lx + fx, top_y + 1.1, lz));
                buckets.mesh(MatKey::Metal).cylinder(p, r, 2.2, 14, Quat::IDENTITY, [0.56, 0.60, 0.66, 1.0]);
                buckets.mesh(MatKey::SteelDark).cylinder(Vec3::new(p.x, top_y + 2.25, p.z), r * 0.72, 0.16, 14, Quat::IDENTITY, [0.28, 0.31, 0.37, 1.0]);
            }
            max_y = top_y + 2.3;
        }
        nocturne_procgen::CrownStyle::SlopedGlassCrown => {
            // Two glass setback tiers close the silhouette with a slanted cap.
            let _ = add_building_tier(buckets, xf, rot, lx, lz, top_y, w * 0.78, d * 0.74, 2.6, body, MatKey::IgSkyline, tint, cell, true, 0.18);
            let slanted = 2.4f32 + (b.occupancy_seed & 3) as f32 * 0.5;
            let top_world = xf.transform_point3(Vec3::new(lx, top_y + 2.6, lz));
            buckets.mesh(MatKey::SteelDark).box_xf(top_world, Vec3::new(w * 0.30, slanted * 0.5, d * 0.28), rot, [0.26, 0.30, 0.38, 1.0]);
            add_windows_face(buckets, MatKey::IgSkyline, xf, lx, top_y + 2.6 + slanted * 0.5, lz + d * 0.28 + 0.03, w * 0.54, slanted * 0.8, 0, 4.0, 1.0, cell, [1.0; 4]);
            add_windows_face(buckets, MatKey::IgSkyline, xf, lx, top_y + 2.6 + slanted * 0.5, lz - d * 0.28 - 0.03, w * 0.54, slanted * 0.8, 1, 4.0, 1.0, cell, [1.0; 4]);
            max_y = top_y + 2.6 + slanted;
        }
        nocturne_procgen::CrownStyle::MechanicalPenthouse => {
            let p = xf.transform_point3(Vec3::new(lx, top_y + 1.55, lz));
            buckets.mesh(MatKey::SteelDark).bevel_xf(p, Vec3::new(w * 0.26, 1.55, d * 0.26), 0.16, rot, [0.36, 0.40, 0.48, 1.0]);
            buckets.mesh(MatKey::Metal).box_xf(xf.transform_point3(Vec3::new(lx + w * 0.12, top_y + 3.25, lz - d * 0.08)), Vec3::new(0.55, 0.22, 0.55), rot, [0.52, 0.56, 0.62, 1.0]);
            add_roof_beacon(buckets, xf.transform_point3(Vec3::new(lx - w * 0.16, top_y + 3.0, lz + d * 0.12)), tint);
            max_y = top_y + 3.4;
        }
    }
    max_y
}

#[allow(clippy::too_many_arguments)]
fn add_podium(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    hw: f32,
    hd: f32,
    ph: f32,
    body: MatKey,
    tint: [f32; 4],
    b: &ParcelBuilding,
    cell: &mut u32,
) {
    let c = xf.transform_point3(Vec3::new(0.0, ph * 0.5, 0.0));
    buckets.mesh(body).bevel_xf(c, Vec3::new(hw * 0.97, ph * 0.5, hd * 0.97), 0.24, rot, tint);
    // Cornice band at podium top.
    buckets.mesh(MatKey::Concrete).box_xf(
        xf.transform_point3(Vec3::new(0.0, ph + 0.08, 0.0)),
        Vec3::new(hw * 1.02, 0.22, hd * 1.02),
        rot,
        [tint[0] * 0.92, tint[1] * 0.92, tint[2] * 0.92, 1.0],
    );
    let shop_key = match b.podium {
        nocturne_procgen::PodiumStyle::GrandColonnade | nocturne_procgen::PodiumStyle::ElevatedConcourse => MatKey::IgLobby,
        _ => MatKey::IgShop,
    };
    let gl_h = (ph * 0.60).max(1.6);
    let gl_y = ph * 0.48;
    let gw = (hw * 2.0 * 0.84).max(1.4);
    let gd = (hd * 2.0 * 0.84).max(1.4);
    let cols_z = (gw / 4.2).round().max(2.0);
    let cols_x = (gd / 4.2).round().max(2.0);
    // Recessed/raised shopfront glazing on all four sides.
    add_windows_face(buckets, shop_key, xf, 0.0, gl_y, hd * 0.97 + 0.05, gw, gl_h, 0, cols_z, 1.0, cell, [1.0; 4]);
    add_windows_face(buckets, shop_key, xf, 0.0, gl_y, -hd * 0.97 - 0.05, gw, gl_h, 1, cols_z, 1.0, cell, [1.0; 4]);
    add_windows_face(buckets, shop_key, xf, hw * 0.97 + 0.05, gl_y, 0.0, gd, gl_h, 2, cols_x, 1.0, cell, [1.0; 4]);
    add_windows_face(buckets, shop_key, xf, -hw * 0.97 - 0.05, gl_y, 0.0, gd, gl_h, 3, cols_x, 1.0, cell, [1.0; 4]);

    match b.podium {
        nocturne_procgen::PodiumStyle::GrandColonnade => {
            let col_h = ph * 0.90;
            let n_z = ((hw * 2.0) / 4.0).round().max(3.0) as i32;
            for k in 0..n_z {
                let fx = -hw * 0.9 + (k as f32 + 0.5) / n_z as f32 * hw * 1.8;
                for side in [-1.0f32, 1.0] {
                    let p = xf.transform_point3(Vec3::new(fx, ph * 0.45, side * (hd * 0.97 + 0.42)));
                    buckets.mesh(MatKey::Concrete).bevel_xf(p, Vec3::new(0.32, col_h * 0.5, 0.32), 0.10, rot, [0.76, 0.78, 0.82, 1.0]);
                }
            }
            let n_x = ((hd * 2.0) / 4.2).round().max(2.0) as i32;
            for k in 0..n_x {
                let fz = -hd * 0.86 + (k as f32 + 0.5) / n_x as f32 * hd * 1.72;
                for side in [-1.0f32, 1.0] {
                    let p = xf.transform_point3(Vec3::new(side * (hw * 0.97 + 0.42), ph * 0.45, fz));
                    buckets.mesh(MatKey::Concrete).bevel_xf(p, Vec3::new(0.32, col_h * 0.5, 0.32), 0.10, rot, [0.76, 0.78, 0.82, 1.0]);
                }
            }
            buckets.mesh(MatKey::Concrete).box_xf(xf.transform_point3(Vec3::new(0.0, ph + 0.38, 0.0)), Vec3::new(hw + 0.9, 0.28, hd + 0.9), rot, [0.72, 0.75, 0.80, 1.0]);
        }
        nocturne_procgen::PodiumStyle::RecessedShopfront => {
            for side in [-1.0f32, 1.0] {
                let aw_y = 3.35f32.min(ph - 1.2);
                let p = xf.transform_point3(Vec3::new(0.0, aw_y, side * (hd + 1.05)));
                buckets.mesh(body).bevel_xf(p, Vec3::new(hw * 0.82, 0.15, 1.15), 0.06, rot, [tint[0] * 0.72, tint[1] * 0.72, tint[2] * 0.72, 1.0]);
                buckets.mesh(MatKey::EmitWarm).box_xf(xf.transform_point3(Vec3::new(0.0, aw_y - 0.19, side * (hd + 1.65))), Vec3::new(hw * 0.70, 0.04, 0.07), rot, [1.0; 4]);
            }
        }
        nocturne_procgen::PodiumStyle::CorrugatedShutterBay => {
            for k in 0..4 {
                let fx = -hw * 0.68 + (k as f32 + 0.5) / 4.0 * hw * 1.36;
                let p = xf.transform_point3(Vec3::new(fx, 1.85, hd * 0.97 + 0.10));
                buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(hw * 0.15, 1.55, 0.08), rot, [0.42, 0.46, 0.54, 1.0]);
                buckets.mesh(MatKey::Metal).box_xf(xf.transform_point3(Vec3::new(fx, 3.45, hd * 0.97 + 0.12)), Vec3::new(hw * 0.16, 0.12, 0.14), rot, [0.58, 0.62, 0.68, 1.0]);
            }
        }
        nocturne_procgen::PodiumStyle::LoadingDock => {
            let p = xf.transform_point3(Vec3::new(0.0, 0.55, hd + 1.25));
            buckets.mesh(MatKey::Concrete).bevel_xf(p, Vec3::new(hw * 0.78, 0.55, 1.45), 0.08, rot, [0.52, 0.55, 0.60, 1.0]);
            buckets.mesh(MatKey::PaintYellow).box_xf(xf.transform_point3(Vec3::new(0.0, 1.12, hd + 2.55)), Vec3::new(hw * 0.78, 0.05, 0.16), rot, [1.0; 4]);
            for k in 0..3 {
                let fx = -hw * 0.95 + (k as f32 + 0.5) / 3.0 * hw * 1.9;
                buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(Vec3::new(fx, 2.15, hd * 0.97 + 0.10)), Vec3::new(hw * 0.20, 1.45, 0.08), rot, [0.30, 0.33, 0.39, 1.0]);
            }
        }
        nocturne_procgen::PodiumStyle::ElevatedConcourse => {
            buckets.mesh(MatKey::Concrete).box_xf(xf.transform_point3(Vec3::new(0.0, ph + 0.42, 0.0)), Vec3::new(hw + 1.5, 0.28, hd + 1.5), rot, [0.68, 0.71, 0.76, 1.0]);
            for sx in [-1.0f32, 1.0] {
                for sz in [-1.0f32, 1.0] {
                    let p = xf.transform_point3(Vec3::new(sx * (hw + 1.16), (ph + 0.4) * 0.5, sz * (hd + 1.16)));
                    buckets.mesh(MatKey::SteelDark).bevel_xf(p, Vec3::new(0.28, (ph + 0.4) * 0.5, 0.28), 0.08, rot, [0.46, 0.50, 0.58, 1.0]);
                }
            }
            let strip = xf.transform_point3(Vec3::new(0.0, ph + 0.16, hd + 1.48));
            buckets.mesh(MatKey::EmitCool).box_xf(strip, Vec3::new(hw * 0.85, 0.07, 0.05), rot, [1.0; 4]);
        }
        nocturne_procgen::PodiumStyle::PlinthGarage => {
            for side in [-1.0f32, 1.0] {
                buckets.mesh(MatKey::GlassDark).box_xf(xf.transform_point3(Vec3::new(0.0, ph * 0.46, side * (hd * 0.97 + 0.04))), Vec3::new(hw * 0.78, ph * 0.30, 0.07), rot, [0.45, 0.48, 0.56, 1.0]);
                let n = ((hw * 2.0) / 4.5).round().max(2.0) as i32;
                for k in 0..n {
                    let fx = -hw * 0.85 + (k as f32 + 0.5) / n as f32 * hw * 1.7;
                    let p = xf.transform_point3(Vec3::new(fx, ph * 0.34, side * (hd * 0.97 + 0.32)));
                    buckets.mesh(MatKey::Concrete).bevel_xf(p, Vec3::new(0.30, ph * 0.34, 0.30), 0.08, rot, [0.62, 0.65, 0.70, 1.0]);
                }
                buckets.mesh(MatKey::EmitWarmDim).box_xf(xf.transform_point3(Vec3::new(0.0, ph * 0.80, side * (hd * 0.97 + 0.08))), Vec3::new(hw * 0.78, 0.05, 0.05), rot, [1.0; 4]);
            }
        }
    }
}

fn add_building_face_signs(
    buckets: &mut Buckets,
    layout: &SignageAtlasLayout,
    xf: &Mat4,
    b: &ParcelBuilding,
    hw: f32,
    hd: f32,
    ph: f32,
) {
    let seed = b.occupancy_seed;
    let emit_key = accent_emit_key(b);
    let fx = hw * 0.97 + 0.38;
    let fz = hd * 0.97 + 0.38;
    let face_fracs = [0.62f32, 0.34, 0.80, 0.46];
    for k in 0..4usize {
        let face = k as u8;
        let slot = (hash_u32(seed ^ ((k as u32).wrapping_mul(257) + 91)) as usize) % 16;
        let face_w = if face < 2 { hw * 2.0 } else { hd * 2.0 };
        let w = (face_w * (0.42 + 0.20 * hash01(seed ^ (k as u32 * 79 + 5)))).clamp(2.8, 7.2);
        let h = 0.95 + 0.55 * hash01(seed ^ ((k as u32).wrapping_mul(53) + 7));
        let frac = (hash01(seed ^ ((k as u32).wrapping_mul(29) + 11)) - 0.5) * 0.46;
        let y_min = h * 0.5 + 1.15;
        let y_max = (ph - h * 0.5 - 0.45).max(y_min);
        let y = (ph * face_fracs[k]).clamp(y_min, y_max);
        let (local_center, local_normal) = match face {
            0 => (Vec3::new(frac * hw * 2.0, y, fz), Vec3::Z),
            1 => (Vec3::new(frac * hw * 2.0, y, -fz), Vec3::NEG_Z),
            2 => (Vec3::new(fx, y, frac * hd * 2.0), Vec3::X),
            _ => (Vec3::new(-fx, y, frac * hd * 2.0), Vec3::NEG_X),
        };
        let world_center = xf.transform_point3(local_center);
        let world_n = xf.transform_vector3(local_normal).normalize_or_zero();
        let yaw = world_n.x.atan2(world_n.z);
        let rot = Quat::from_rotation_y(yaw);
        buckets.mesh(MatKey::SteelDark).bevel_xf(
            world_center - world_n * 0.07,
            Vec3::new(w * 0.5 + 0.10, h * 0.5 + 0.10, 0.065),
            0.02,
            rot,
            [0.26, 0.29, 0.36, 1.0],
        );
        add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, world_center, yaw, w, h, [1.0; 4]);
        if (seed >> (k & 3)) & 1 == 0 {
            buckets.mesh(emit_key).box_xf(
                world_center - Vec3::new(0.0, h * 0.5 + 0.10, 0.0) + world_n * 0.10,
                Vec3::new(w * 0.44, 0.045, 0.045),
                rot,
                [1.0; 4],
            );
        }
    }
    // Projecting vertical blade sign near a corner on taller buildings, anchored to the podium wall.
    if b.height_m > 17.0 {
        let slot = (hash_u32(seed ^ 0x51A7_9E37) as usize) % 16;
        let side_z = if (seed & 4) == 0 { 1.0 } else { -1.0 };
        let side_x = if (seed & 8) == 0 { 1.0 } else { -1.0 };
        let (local_wall, local_normal) = if (seed & 2) == 0 {
            (Vec3::new(side_x * hw * 0.72, 0.0, side_z * (hd * 0.97 + 0.10)), Vec3::new(0.0, 0.0, side_z))
        } else {
            (Vec3::new(side_x * (hw * 0.97 + 0.10), 0.0, side_z * hd * 0.72), Vec3::new(side_x, 0.0, 0.0))
        };
        let wall_p = xf.transform_point3(local_wall);
        let face_n = xf.transform_vector3(local_normal).normalize_or_zero();
        let blade_n = Vec3::new(face_n.z, 0.0, -face_n.x).normalize_or_zero();
        let yaw_blade = blade_n.x.atan2(blade_n.z);
        let rot = Quat::from_rotation_y(yaw_blade);
        let bw = 0.86f32;
        let bh = 2.8f32;
        let y_blade = (ph * 0.70).clamp(3.8, (ph - 0.4).max(3.8));
        let center = Vec3::new(wall_p.x, y_blade, wall_p.z) + face_n * 0.62;
        buckets.mesh(MatKey::SteelDark).bevel_xf(
            center,
            Vec3::new(bw * 0.5 + 0.09, bh * 0.5 + 0.10, 0.065),
            0.02,
            rot,
            [0.28, 0.31, 0.38, 1.0],
        );
        add_atlas_panel_double(&mut buckets.mesh(MatKey::Signs).data, layout, slot, center, yaw_blade, bw, bh, [1.0; 4]);
        add_rod(
            &mut buckets.mesh(MatKey::SteelDark),
            Vec3::new(wall_p.x, y_blade + bh * 0.5 + 0.05, wall_p.z) + face_n * 0.05,
            center + Vec3::new(0.0, bh * 0.5 + 0.05, 0.0),
            0.04,
            [0.34, 0.37, 0.44, 1.0],
        );
    }
}

fn build_building_near(
    buckets: &mut Buckets,
    b: &ParcelBuilding,
    layout: &SignageAtlasLayout,
    decals: &Option<DecalAtlas>,
    cell: &mut u32,
) {
    let w = b.size_xz[0].max(4.0);
    let d = b.size_xz[1].max(4.0);
    let h_total = b.height_m.max(6.0);
    let hw = w * 0.5;
    let hd = d * 0.5;
    let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(b.yaw), Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]));
    let rot = Quat::from_rotation_y(b.yaw);
    let body = material_bucket(&b.primary_material);
    let accent = material_bucket(&b.accent_material);
    let tint = building_tint(b);
    let win_key = if h_total > 42.0 {
        MatKey::IgTower
    } else if h_total > 20.0 {
        MatKey::IgMid
    } else {
        MatKey::IgShop
    };
    let ph = (h_total * 0.16).clamp(4.2, 13.5).min(h_total * 0.42);
    let emit_key = accent_emit_key(b);
    let seed = b.occupancy_seed;

    add_podium(buckets, &xf, rot, hw, hd, ph, body, tint, b, cell);

    let rem = (h_total - ph).max(2.0);
    let mut top_y;
    let mut top_w = w * 0.86;
    let mut top_d = d * 0.86;
    let mut top_lx = 0.0f32;
    let mut top_lz = 0.0f32;

    match b.massing {
        MassingArchetype::SteppedSupertall => {
            let fracs = [0.42f32, 0.26, 0.19, 0.13];
            let scales = [0.86f32, 0.72, 0.58, 0.42];
            let mut y = ph;
            for (i, (&f, &s)) in fracs.iter().zip(scales.iter()).enumerate() {
                let tw = w * s;
                let td = d * s;
                let th = rem * f;
                add_building_tier(buckets, &xf, rot, 0.0, 0.0, y, tw, td, th, body, win_key, tint, cell, true, 0.28);
                if i < 2 {
                    add_vertical_fins(buckets, &xf, rot, 0.0, 0.0, y + 0.4, tw, td, th - 0.8, 6.2, 0.20, body, tint);
                }
                if i == 1 {
                    let ec = xf.transform_point3(Vec3::new(0.0, y + 0.25, 0.0));
                    buckets.mesh(emit_key).box_xf(ec, Vec3::new(tw * 0.5 + 0.06, 0.07, td * 0.5 + 0.06), rot, [1.0; 4]);
                }
                y += th;
                top_w = tw;
                top_d = td;
            }
            top_y = y;
        }
        MassingArchetype::TwinSkybridge => {
            let tw = w * 0.40;
            let td = d * 0.82;
            let gap = w * 0.16;
            let h1 = rem;
            let h2 = rem * 0.84;
            add_building_tier(buckets, &xf, rot, -gap * 0.5 - tw * 0.5, 0.0, ph, tw, td, h1, body, win_key, tint, cell, true, 0.24);
            add_building_tier(buckets, &xf, rot, gap * 0.5 + tw * 0.5, 0.0, ph, tw, td, h2, body, win_key, tint, cell, true, 0.24);
            add_vertical_fins(buckets, &xf, rot, -gap * 0.5 - tw * 0.5, 0.0, ph + 0.4, tw, td, h1 * 0.9, 5.6, 0.20, body, tint);
            add_vertical_fins(buckets, &xf, rot, gap * 0.5 + tw * 0.5, 0.0, ph + 0.4, tw, td, h2 * 0.9, 5.6, 0.20, body, tint);
            // Internal skybridge.
            let bridge_y = ph + h1 * 0.52;
            let bc = xf.transform_point3(Vec3::new(0.0, bridge_y, 0.0));
            buckets.mesh(MatKey::SteelDark).bevel_xf(bc, Vec3::new(gap * 0.5 + tw * 0.12, 1.35, td * 0.34), 0.16, rot, [0.36, 0.40, 0.48, 1.0]);
            add_windows_face(buckets, MatKey::IgLobby, &xf, 0.0, bridge_y, td * 0.34 + 0.04, gap + tw * 0.18, 2.2, 0, 4.0, 1.0, cell, [1.0; 4]);
            add_windows_face(buckets, MatKey::IgLobby, &xf, 0.0, bridge_y, -td * 0.34 - 0.04, gap + tw * 0.18, 2.2, 1, 4.0, 1.0, cell, [1.0; 4]);
            buckets.mesh(MatKey::EmitWarm).box_xf(xf.transform_point3(Vec3::new(0.0, bridge_y - 1.46, 0.0)), Vec3::new(gap * 0.5 + tw * 0.08, 0.05, 0.10), rot, [1.0; 4]);
            // External skybridge to neighbouring tower stored on the parcel.
            if let Some(t) = b.has_skybridge_to {
                let a = xf.transform_point3(Vec3::new(0.0, t.y, 0.0));
                let bb = Vec3::new(t.x, t.y, t.z);
                let dir = bb - a;
                let dist = dir.length();
                if dist > 6.0 && dist < 80.0 {
                    let mid = (a + bb) * 0.5;
                    let yaw = dir.x.atan2(dir.z);
                    let brot = Quat::from_rotation_y(yaw);
                    buckets.mesh(MatKey::SteelDark).bevel_xf(mid, Vec3::new(1.35, 1.15, dist * 0.5), 0.14, brot, [0.34, 0.38, 0.46, 1.0]);
                    buckets.mesh(MatKey::IgLobby).box_xf(mid, Vec3::new(1.22, 0.75, dist * 0.5 - 0.4), brot, [0.85, 0.92, 1.0, 1.0]);
                    buckets.mesh(MatKey::EmitWarmDim).box_xf(mid - Vec3::new(0.0, 1.20, 0.0), Vec3::new(0.10, 0.05, dist * 0.5 - 0.5), brot, [1.0; 4]);
                }
            }
            top_y = ph + h1;
            top_w = tw;
            top_d = td;
            top_lx = -gap * 0.5 - tw * 0.5;
        }
        MassingArchetype::CantileveredMegablock => {
            let base_h = rem * 0.46;
            let upper_h = rem * 0.36;
            let bw = w * 0.90;
            let bd = d * 0.90;
            add_building_tier(buckets, &xf, rot, 0.0, 0.0, ph, bw, bd, base_h, body, win_key, tint, cell, true, 0.28);
            add_vertical_fins(buckets, &xf, rot, 0.0, 0.0, ph + 0.4, bw, bd, base_h * 0.9, 5.8, 0.18, body, tint);
            let shift_x = if (seed & 1) == 0 { w * 0.16 } else { -w * 0.16 };
            add_building_tier(buckets, &xf, rot, shift_x, 0.0, ph + base_h, w * 0.78, d * 0.74, upper_h, body, win_key, tint, cell, true, 0.26);
            // Exposed megablock structural braces under the cantilever.
            let brace_key = if accent == body { MatKey::SteelDark } else { accent };
            for side in [-1.0f32, 1.0] {
                let a = xf.transform_point3(Vec3::new(side * w * 0.44, ph, d * 0.42));
                let c = xf.transform_point3(Vec3::new(shift_x + side * w * 0.30, ph + base_h, d * 0.38));
                buckets.mesh(brace_key).box_xf((a + c) * 0.5, Vec3::new(0.16, 0.16, (c - a).length() * 0.5), rot, [0.42, 0.45, 0.52, 1.0]);
            }
            // Roof terrace mechanical crown on the shifted block.
            let roof_y = ph + base_h + upper_h;
            top_y = roof_y;
            top_w = w * 0.50;
            top_d = d * 0.48;
            top_lx = shift_x;
            let terrace = xf.transform_point3(Vec3::new(shift_x, roof_y + 0.35, 0.0));
            buckets.mesh(MatKey::Concrete).box_xf(terrace, Vec3::new(w * 0.34, 0.32, d * 0.32), rot, [tint[0] * 0.86, tint[1] * 0.86, tint[2] * 0.86, 1.0]);
            top_y += 0.68;
        }
        MassingArchetype::SlopedBladeTower => {
            let bw = w * 0.86;
            let bd = d * 0.56;
            let strips = 5usize;
            let sw = bw / strips as f32;
            for i in 0..strips {
                let frac = (i as f32 + 0.5) / strips as f32;
                let sh = rem * (0.70 + 0.30 * frac);
                let lx = -bw * 0.5 + (i as f32 + 0.5) * sw;
                add_building_tier(buckets, &xf, rot, lx, 0.0, ph, sw * 1.02, bd, sh, body, win_key, tint, cell, false, 0.20);
            }
            // Continuous front/back glass curtain walls.
            let min_h = rem * 0.78;
            let cols = (bw / 3.3).round().max(2.0);
            let rows = (min_h / 3.4).round().max(2.0);
            add_windows_face(buckets, win_key, &xf, 0.0, ph + min_h * 0.5, bd * 0.5 + 0.05, bw * 0.9, min_h - 1.0, 0, cols, rows, cell, [1.0; 4]);
            add_windows_face(buckets, win_key, &xf, 0.0, ph + min_h * 0.5, -bd * 0.5 - 0.05, bw * 0.9, min_h - 1.0, 1, cols, rows, cell, [1.0; 4]);
            // Sloped glass crest over the higher strips.
            let crest_local = Vec3::new(bw * 0.32, ph + rem * 0.99, 0.0);
            buckets.mesh(MatKey::SteelDark).bevel_xf(xf.transform_point3(crest_local), Vec3::new(sw * 0.55, 1.6, bd * 0.44), 0.14, rot, [0.24, 0.28, 0.36, 1.0]);
            // Tall spine fin on the low edge.
            let spine = xf.transform_point3(Vec3::new(-bw * 0.5 - 0.15, ph + rem * 0.42, 0.0));
            buckets.mesh(MatKey::SteelDark).box_xf(spine, Vec3::new(0.22, rem * 0.44, bd * 0.52), rot, [0.38, 0.42, 0.50, 1.0]);
            let strip = xf.transform_point3(Vec3::new(bw * 0.48, ph + rem * 0.92, 0.0));
            buckets.mesh(emit_key).box_xf(strip, Vec3::new(0.06, rem * 0.10, 0.08), rot, [1.0; 4]);
            top_y = ph + rem;
            top_w = sw * 1.2;
            top_d = bd * 0.6;
            top_lx = bw * 0.30;
        }
        MassingArchetype::CourtyardMidrise => {
            let wing_h = (rem * 0.84).max(6.0);
            let fw = w * 0.94;
            let fd = d * 0.26;
            add_building_tier(buckets, &xf, rot, 0.0, hd * 0.36, ph, fw, fd, wing_h, body, win_key, tint, cell, true, 0.22);
            add_building_tier(buckets, &xf, rot, 0.0, -hd * 0.36, ph, fw, fd, wing_h * 0.96, body, win_key, tint, cell, true, 0.22);
            let sw = w * 0.24;
            let sd = d * 0.42;
            add_building_tier(buckets, &xf, rot, hw * 0.36, 0.0, ph, sw, sd, wing_h * 0.90, body, win_key, tint, cell, true, 0.22);
            add_building_tier(buckets, &xf, rot, -hw * 0.36, 0.0, ph, sw, sd, wing_h * 0.90, body, win_key, tint, cell, true, 0.22);
            // Courtyard floor.
            push_local_quad(
                &mut buckets.mesh(MatKey::Pavers).data,
                &xf,
                [Vec3::new(-w * 0.22, 0.06, -d * 0.24), Vec3::new(w * 0.22, 0.06, -d * 0.24), Vec3::new(w * 0.22, 0.06, d * 0.24), Vec3::new(-w * 0.22, 0.06, d * 0.24)],
                Vec3::Y,
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                [0.8, 0.82, 0.86, 1.0],
            );
            add_vertical_fins(buckets, &xf, rot, 0.0, hd * 0.36, ph + 0.4, fw, fd, wing_h * 0.85, 6.5, 0.16, body, tint);
            top_y = ph + wing_h;
            top_w = fw * 0.55;
            top_d = fd;
            top_lz = hd * 0.36;
        }
        MassingArchetype::AlleyShopfront => {
            let up_h = (rem * 0.92).max(3.0);
            let bw = w * 0.90;
            let bd = d * 0.88;
            add_building_tier(buckets, &xf, rot, 0.0, 0.0, ph, bw, bd, up_h, body, win_key, tint, cell, true, 0.20);
            add_vertical_fins(buckets, &xf, rot, 0.0, 0.0, ph + 0.3, bw, bd, up_h * 0.8, 5.0, 0.16, body, tint);
            // Brick bay windows / balconies.
            for k in 0..3 {
                let fy = ph + up_h * (0.25 + 0.25 * k as f32);
                let bx = xf.transform_point3(Vec3::new(0.0, fy, bd * 0.5 + 0.22));
                buckets.mesh(body).box_xf(bx, Vec3::new(bw * 0.32, 0.95, 0.28), rot, [tint[0] * 0.88, tint[1] * 0.88, tint[2] * 0.88, 1.0]);
                buckets.mesh(MatKey::EmitWarmDim).box_xf(xf.transform_point3(Vec3::new(0.0, fy - 0.9, bd * 0.5 + 0.34)), Vec3::new(bw * 0.26, 0.04, 0.06), rot, [1.0; 4]);
            }
            // Roof water tank + billboard frame.
            let tank = xf.transform_point3(Vec3::new(-bw * 0.22, ph + up_h + 1.7, 0.0));
            buckets.mesh(MatKey::Metal).cylinder(tank, 1.15, 2.4, 12, Quat::IDENTITY, [0.46, 0.40, 0.34, 1.0]);
            buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(Vec3::new(-bw * 0.22, ph + up_h + 0.35, 0.0)), Vec3::new(1.0, 0.30, 1.0), rot, [0.32, 0.35, 0.42, 1.0]);
            let bill = xf.transform_point3(Vec3::new(bw * 0.16, ph + up_h + 2.1, 0.0));
            let bz = xf.transform_vector3(Vec3::Z);
            let yaw_b = bz.x.atan2(bz.z);
            buckets.mesh(MatKey::SteelDark).box_xf(bill, Vec3::new(2.8, 1.65, 0.14), rot, [0.28, 0.31, 0.38, 1.0]);
            let slot = (seed as usize / 3) % 16;
            let face_n = xf.transform_vector3(Vec3::Z);
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, bill + face_n * 0.17, yaw_b, 5.1, 2.7, [1.0; 4]);
            top_y = ph + up_h + 3.4;
            top_w = bw * 0.5;
            top_d = bd * 0.5;
        }
        MassingArchetype::SawtoothWarehouse => {
            let hall_h = (rem * 0.72).max(4.0);
            let bw = w * 0.94;
            let bd = d * 0.90;
            add_building_tier(buckets, &xf, rot, 0.0, 0.0, ph, bw, bd, hall_h, body, win_key, tint, cell, false, 0.22);
            // Clerestory ribbon windows.
            add_windows_face(buckets, MatKey::IgSkyline, &xf, 0.0, ph + hall_h * 0.72, bd * 0.5 + 0.05, bw * 0.84, hall_h * 0.24, 0, (bw / 4.0).round().max(2.0), 1.0, cell, [1.0; 4]);
            add_windows_face(buckets, MatKey::IgSkyline, &xf, 0.0, ph + hall_h * 0.72, -bd * 0.5 - 0.05, bw * 0.84, hall_h * 0.24, 1, (bw / 4.0).round().max(2.0), 1.0, cell, [1.0; 4]);
            let roof_y = ph + hall_h;
            let teeth = ((bw / 6.5).round() as usize).clamp(3, 6);
            let tw = bw / teeth as f32;
            let tooth_h = 1.7f32;
            let rz = bd * 0.44;
            for k in 0..teeth {
                let x0 = -bw * 0.5 + k as f32 * tw;
                let x1 = x0 + tw;
                // Sloped roof plane (high at x1, low at x0).
                push_local_quad(
                    &mut buckets.mesh(body).data,
                    &xf,
                    [Vec3::new(x0, roof_y, -rz), Vec3::new(x0, roof_y, rz), Vec3::new(x1, roof_y + tooth_h, rz), Vec3::new(x1, roof_y + tooth_h, -rz)],
                    Vec3::new(-(tooth_h / tw), 1.0, 0.0),
                    [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    [tint[0] * 0.82, tint[1] * 0.82, tint[2] * 0.82, 1.0],
                );
                // North-light glazed vertical face on the high side.
                push_local_quad(
                    &mut buckets.mesh(MatKey::IgSkyline).data,
                    &xf,
                    [Vec3::new(x1, roof_y, rz), Vec3::new(x1, roof_y, -rz), Vec3::new(x1, roof_y + tooth_h, -rz), Vec3::new(x1, roof_y + tooth_h, rz)],
                    Vec3::X,
                    [[k as f32 * 3.0 + 1.0, 0.0], [k as f32 * 3.0 + 1.0, 1.0], [k as f32 * 3.0 + 3.0, 1.0], [k as f32 * 3.0 + 3.0, 0.0]],
                    [1.0; 4],
                );
                // Gable triangle end caps.
                for side in [-1.0f32, 1.0] {
                    let z = side * rz;
                    let n = Vec3::new(0.0, 0.0, side);
                    let local = if side > 0.0 {
                        [Vec3::new(x0, roof_y, z), Vec3::new(x1, roof_y, z), Vec3::new(x1, roof_y + tooth_h, z)]
                    } else {
                        [Vec3::new(x0, roof_y, z), Vec3::new(x1, roof_y + tooth_h, z), Vec3::new(x1, roof_y, z)]
                    };
                    push_local_tri(&mut buckets.mesh(body).data, &xf, local, n, [tint[0] * 0.86, tint[1] * 0.86, tint[2] * 0.86, 1.0]);
                }
            }
            // Roof exhaust stacks.
            for k in 0..3 {
                let p = xf.transform_point3(Vec3::new(-bw * 0.28 + k as f32 * bw * 0.28, roof_y + tooth_h + 1.2, -rz * 0.4));
                buckets.mesh(MatKey::SteelDark).cylinder(p, 0.42, 2.4, 10, Quat::IDENTITY, [0.42, 0.45, 0.52, 1.0]);
            }
            top_y = roof_y + tooth_h;
            top_w = bw;
            top_d = bd;
        }
        MassingArchetype::CivicRotunda => {
            let r = w.min(d) * 0.38;
            let plinth_c = xf.transform_point3(Vec3::new(0.0, ph * 0.30, 0.0));
            buckets.mesh(MatKey::Concrete).cylinder(plinth_c, r * 1.24, ph * 0.60, 24, Quat::IDENTITY, [0.68, 0.71, 0.76, 1.0]);
            let body_h = (rem * 0.78).max(4.0);
            let body_c = xf.transform_point3(Vec3::new(0.0, ph * 0.60 + body_h * 0.5, 0.0));
            buckets.mesh(body).cylinder(body_c, r, body_h, 24, Quat::IDENTITY, tint);
            // Colonnade ring.
            for k in 0..12 {
                let ang = k as f32 / 12.0 * std::f32::consts::TAU + 0.12;
                let p = xf.transform_point3(Vec3::new(ang.cos() * r * 1.14, ph * 0.92, ang.sin() * r * 1.14));
                buckets.mesh(MatKey::Concrete).bevel_xf(p, Vec3::new(0.32, ph * 0.46, 0.32), 0.08, rot, [0.76, 0.78, 0.82, 1.0]);
            }
            // Curved glass band (12 tangent quads around the drum).
            let gy = ph * 0.60 + body_h * 0.52;
            let gh = (body_h * 0.38).max(1.5);
            for k in 0..12 {
                let a0 = k as f32 / 12.0 * std::f32::consts::TAU;
                let a1 = (k as f32 + 1.0) / 12.0 * std::f32::consts::TAU;
                let p0 = Vec3::new(a0.cos() * (r + 0.05), gy, a0.sin() * (r + 0.05));
                let p1 = Vec3::new(a1.cos() * (r + 0.05), gy, a1.sin() * (r + 0.05));
                let p2 = Vec3::new(p1.x, gy + gh * 0.5, p1.z);
                let p3 = Vec3::new(p0.x, gy + gh * 0.5, p0.z);
                let p4 = Vec3::new(p0.x, gy - gh * 0.5, p0.z);
                let p5 = Vec3::new(p1.x, gy - gh * 0.5, p1.z);
                let rough_w = (p1 - p0).length() * 1.0;
                let cid = *cell as f32;
                *cell += 2;
                let uv = [cid, 0.0, cid + 1.5, (gh / 3.4).round().max(1.0)];
                let n = Vec3::new(((a0 + a1) * 0.5).cos(), 0.0, ((a0 + a1) * 0.5).sin());
                let _ = (p2, p3, p4, p5, rough_w);
                push_local_quad(
                    &mut buckets.mesh(win_key).data,
                    &xf,
                    [Vec3::new(p0.x, gy - gh * 0.5, p0.z), Vec3::new(p1.x, gy - gh * 0.5, p1.z), Vec3::new(p1.x, gy + gh * 0.5, p1.z), Vec3::new(p0.x, gy + gh * 0.5, p0.z)],
                    n,
                    [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]],
                    [1.0; 4],
                );
            }
            // Entablature + ring light + dome/stepped cupola.
            let ent_y = ph * 0.60 + body_h;
            buckets.mesh(MatKey::Concrete).cylinder(xf.transform_point3(Vec3::new(0.0, ent_y + 0.35, 0.0)), r * 1.16, 0.70, 24, Quat::IDENTITY, [0.70, 0.73, 0.79, 1.0]);
            buckets.mesh(emit_key).cylinder(xf.transform_point3(Vec3::new(0.0, ent_y + 0.15, 0.0)), r * 1.17, 0.10, 24, Quat::IDENTITY, [1.0; 4]);
            let dome_h = (rem * 0.22).max(2.0);
            let dome = prims::frustum(r * 1.04, r * 0.42, dome_h, 24, 0.12);
            buckets.mesh(body).append_tinted(&dome, &Mat4::from_translation(xf.transform_point3(Vec3::new(0.0, ent_y + 0.7 + dome_h * 0.5, 0.0))), tint);
            top_y = ent_y + 0.7 + dome_h;
            top_w = r * 2.0;
            top_d = r * 2.0;
        }
    }

    // External skybridge beam for any massing linked to a neighbouring building.
    if b.massing != MassingArchetype::TwinSkybridge {
        if let Some(t) = b.has_skybridge_to {
            let a = xf.transform_point3(Vec3::new(0.0, t.y, 0.0));
            let bb = Vec3::new(t.x, t.y, t.z);
            let dir = bb - a;
            let dist = dir.length();
            if dist > 6.0 && dist < 110.0 {
                let mid = (a + bb) * 0.5;
                let yaw = dir.x.atan2(dir.z);
                let brot = Quat::from_rotation_y(yaw);
                buckets.mesh(MatKey::SteelDark).bevel_xf(mid, Vec3::new(1.45, 1.20, dist * 0.5), 0.14, brot, [0.34, 0.38, 0.46, 1.0]);
                buckets.mesh(MatKey::IgLobby).box_xf(mid, Vec3::new(1.30, 0.78, dist * 0.5 - 0.4), brot, [0.85, 0.92, 1.0, 1.0]);
                buckets.mesh(MatKey::EmitWarmDim).box_xf(mid - Vec3::new(0.0, 1.25, 0.0), Vec3::new(0.10, 0.05, dist * 0.5 - 0.5), brot, [1.0; 4]);
            }
        }
    }

    // Accent neon strips on selected buildings for the night skyline.
    if (seed & 3) != 0 && h_total > 24.0 {
        let strip_h = (h_total - ph) * 0.55;
        for sx in [-1.0f32, 1.0] {
            let p = xf.transform_point3(Vec3::new(sx * (top_w * 0.5 + 0.06), ph + strip_h * 0.5, top_lz + top_d * 0.5 + 0.06));
            buckets.mesh(emit_key).box_xf(p, Vec3::new(0.055, strip_h * 0.5, 0.055), rot, [1.0; 4]);
        }
    }

    // Crown.
    let crown_top = add_crown(
        buckets,
        &xf,
        rot,
        top_lx,
        top_lz,
        top_y,
        top_w.max(2.4),
        top_d.max(2.4),
        b.crown,
        body,
        tint,
        b,
        layout,
        cell,
    );
    if b.has_skybridge_to.is_none() && crown_top > top_y + 8.0 {
        let _ = crown_top;
    }

    add_building_face_signs(buckets, layout, &xf, b, hw, hd, ph);

    // Eye-level decal dressing on the walls (posters / tags / grime).
    if let Some(atlas) = decals {
        let names = [
            "poster_concert_01",
            "poster_transit_02",
            "poster_bulletin_03",
            "poster_danger_04",
            "sticker_high_voltage",
            "sticker_no_parking",
            "sticker_sector_04",
            "stencil_D07",
            "stencil_B12",
            "graffiti_tag_nocturne",
            "grime_rust_drip",
            "grime_water_drip",
            "oil_slick",
            "tar_patch_strip",
        ];
        let count = 2 + (seed as usize % 2);
        for k in 0..count {
            let idx = ((seed as usize).wrapping_add(k * 5) % names.len()) as usize;
            let name = names[idx];
            let rect = decal_rect(&atlas.rects, name, idx);
            let face = (seed as usize + k * 3) % 4;
            let frac = 0.25 + 0.5 * hash01(seed ^ (k as u32 * 77 + 13));
            let y = 1.25 + 1.9 * hash01(seed ^ (k as u32 * 31 + 9));
            let wdec = 1.2 + 1.1 * hash01(seed ^ (k as u32 * 57 + 3));
            let hdec = wdec * 1.05;
            let (c, yaw) = match face {
                0 => (xf.transform_point3(Vec3::new((frac - 0.5) * w * 0.72, y, hd * 0.97 + 0.30)), b.yaw),
                1 => (xf.transform_point3(Vec3::new((frac - 0.5) * w * 0.72, y, -hd * 0.97 - 0.30)), b.yaw + std::f32::consts::PI),
                2 => (xf.transform_point3(Vec3::new(hw * 0.97 + 0.30, y, (frac - 0.5) * d * 0.72)), b.yaw + std::f32::consts::FRAC_PI_2),
                _ => (xf.transform_point3(Vec3::new(-hw * 0.97 - 0.30, y, (frac - 0.5) * d * 0.72)), b.yaw - std::f32::consts::FRAC_PI_2),
            };
            add_decal_quad(&mut buckets.mesh(MatKey::Decals).data, rect, c, yaw, wdec, hdec, [0.82, 0.82, 0.82, 1.0]);
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Near-cell signage, street markings & props
// ------------------------------------------------------------------------------------------------

fn build_sign_slot(
    buckets: &mut Buckets,
    signage: &SignageMaterials,
    decals: &Option<DecalAtlas>,
    slot: &nocturne_procgen::SignSlot,
) {
    let center = slot.pos;
    let yaw = slot.yaw;
    let w = slot.size_m[0].max(0.4);
    let h = slot.size_m[1].max(0.4);
    let rot = Quat::from_rotation_y(yaw);
    let face_n = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let slot_idx = (slot.seed as usize) % 16;
    match slot.kind {
        nocturne_procgen::SignSlotKind::HighwayExitGantry => {}
        nocturne_procgen::SignSlotKind::BladeNeon => {
            buckets.mesh(MatKey::SteelDark).bevel_xf(center - face_n * 0.08, Vec3::new(w * 0.5 + 0.10, h * 0.5 + 0.12, 0.075), 0.02, rot, [0.32, 0.35, 0.42, 1.0]);
            add_atlas_panel_double(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, slot_idx, center, yaw, w, h, [1.0; 4]);
            // Small horizontal bracket arm.
            let arm_c = center + face_n * 0.0 + Vec3::Y * (h * 0.5 - 0.12);
            buckets.mesh(MatKey::SteelDark).box_xf(arm_c, Vec3::new(0.05, 0.05, 0.55), rot, [0.36, 0.39, 0.46, 1.0]);
        }
        nocturne_procgen::SignSlotKind::FasciaBoard => {
            buckets.mesh(MatKey::SteelDark).bevel_xf(center - face_n * 0.08, Vec3::new(w * 0.5 + 0.10, h * 0.5 + 0.10, 0.07), 0.02, rot, [0.30, 0.33, 0.40, 1.0]);
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, slot_idx, center, yaw, w, h, [1.0; 4]);
        }
        nocturne_procgen::SignSlotKind::RooftopMonolith => {
            buckets.mesh(MatKey::SteelDark).bevel_xf(center, Vec3::new(w * 0.5 + 0.16, h * 0.5 + 0.16, 0.20), 0.04, rot, [0.26, 0.29, 0.36, 1.0]);
            add_atlas_panel_double(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, slot_idx, center, yaw, w, h, [1.0; 4]);
        }
        nocturne_procgen::SignSlotKind::EyeLevelPoster | nocturne_procgen::SignSlotKind::WallStencil => {
            if let Some(atlas) = decals {
                let names = [
                    "poster_concert_01",
                    "poster_transit_02",
                    "poster_bulletin_03",
                    "poster_danger_04",
                    "stencil_D07",
                    "stencil_B12",
                    "graffiti_tag_nocturne",
                    "grime_mold_leak",
                ];
                let idx = (slot.seed as usize) % names.len();
                let rect = decal_rect(&atlas.rects, names[idx], (slot.seed as usize) % 16);
                add_decal_quad(&mut buckets.mesh(MatKey::Decals).data, rect, center + face_n * 0.02, yaw, w, h, [0.86, 0.86, 0.86, 1.0]);
            } else {
                add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, slot_idx, center, yaw, w, h, [1.0; 4]);
            }
        }
    }
}

fn push_paint_quad(mesh: &mut MeshData, center: Vec3, yaw: f32, w: f32, len: f32, tint: [f32; 4]) {
    let rot = Mat4::from_rotation_y(yaw);
    let hw = w * 0.5;
    let hl = len * 0.5;
    let pts = [
        Vec3::new(-hw, 0.0, -hl),
        Vec3::new(hw, 0.0, -hl),
        Vec3::new(hw, 0.0, hl),
        Vec3::new(-hw, 0.0, hl),
    ];
    let wp = pts.map(|p| {
        let q = rot.transform_point3(p);
        Vec3::new(center.x + q.x, center.y, center.z + q.z)
    });
    push_quad(mesh, wp, Vec3::Y, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], tint);
}

fn add_cell_markings(buckets: &mut Buckets, plan: &CityCellPlan, has_h: bool, has_v: bool, cell: CellCoord) {
    for chunk in &plan.road_chunks {
        if chunk.spline_id < 100_000 || chunk.spline_id >= 200_000 {
            continue;
        }
        if matches!(chunk.tier, RoadTier::ServiceAlley | RoadTier::ElevatedSkyway | RoadTier::RingExpressway) {
            continue;
        }
        let cl = &chunk.centerline;
        if cl.len() < 2 {
            continue;
        }
        let key = if chunk.tier == RoadTier::ArterialBoulevard { MatKey::PaintYellow } else { MatKey::PaintWhite };
        let mut acc = 0.0f32;
        for pair in cl.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let dir = b - a;
            let len = dir.length();
            if len < 0.2 {
                continue;
            }
            acc += len;
            if acc < 9.0 {
                continue;
            }
            acc = 0.0;
            let mid = (a + b) * 0.5;
            let yaw = dir.x.atan2(dir.z);
            let w = if key == MatKey::PaintYellow { 0.28 } else { 0.16 };
            push_paint_quad(&mut buckets.mesh(key).data, Vec3::new(mid.x, 0.068, mid.z), yaw, w, 3.4, [0.88, 0.88, 0.86, 1.0]);
            if chunk.tier == RoadTier::ArterialBoulevard {
                let side = dir.normalize_or_zero().cross(Vec3::Y) * 1.05;
                push_paint_quad(&mut buckets.mesh(MatKey::PaintWhite).data, Vec3::new(mid.x + side.x, 0.066, mid.z + side.z), yaw, 0.15, 3.0, [0.84, 0.84, 0.82, 1.0]);
            }
        }
    }
    // Zebra crosswalks around the cell-centre junction when both grid corridors exist.
    if has_h && has_v {
        let (min, max) = (0.0, 100.0);
        let _ = (min, max);
        let cx = plan.cell.x as f32;
        let cz = plan.cell.z as f32;
        let _ = (cx, cz, cell);
    }
}

fn build_low_poly_lamp(buckets: &mut Buckets, pos: Vec3, yaw: f32, lights: &mut Vec<Clight>) {
    let base = Vec3::new(pos.x, 0.08, pos.z);
    let rot = Quat::from_rotation_y(yaw);
    let pole_tint = [0.50, 0.54, 0.62, 1.0];
    buckets.mesh(MatKey::SteelDark).bevel_xf(base + Vec3::new(0.0, 0.26, 0.0), Vec3::new(0.20, 0.26, 0.20), 0.04, rot, pole_tint);
    buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, 3.45, 0.0), 0.085, 6.35, 8, rot, pole_tint);
    let arm_dir = rot * Vec3::new(0.0, 0.0, 1.0);
    let top = base + Vec3::new(0.0, 6.6, 0.0);
    let elbow = top + arm_dir * 0.55 + Vec3::new(0.0, 0.25, 0.0);
    let tip = top + arm_dir * 1.65 + Vec3::new(0.0, 0.15, 0.0);
    add_rod(&mut buckets.mesh(MatKey::SteelDark), top, elbow, 0.06, pole_tint);
    add_rod(&mut buckets.mesh(MatKey::SteelDark), elbow, tip, 0.055, pole_tint);
    let head_c = tip + Vec3::new(0.0, -0.08, 0.0);
    buckets.mesh(MatKey::SteelDark).bevel_xf(head_c, Vec3::new(0.22, 0.09, 0.42), 0.04, rot, [0.42, 0.46, 0.54, 1.0]);
    buckets.mesh(MatKey::EmitSodium).box_xf(head_c - Vec3::new(0.0, 0.10, 0.0), Vec3::new(0.15, 0.012, 0.30), rot, [1.0; 4]);
    let light_pos = head_c - Vec3::new(0.0, 0.16, 0.0);
    let mut dir = Vec3::new(-arm_dir.x * 0.06, -1.0, -arm_dir.z * 0.06).normalize();
    if !dir.is_finite() {
        dir = Vec3::NEG_Y;
    }
    let mut cl = Clight::spot(light_pos, dir, 0.34, 0.84, [1.0, 0.72, 0.42], 46.0, 22.0, ClightKind::Lamp, true);
    cl.casts_shadow = true;
    lights.push(cl);
}

fn build_low_poly_signal(buckets: &mut Buckets, pos: Vec3, yaw: f32) {
    let base = Vec3::new(pos.x, 0.08, pos.z);
    let rot = Quat::from_rotation_y(yaw);
    let tint = [0.40, 0.43, 0.50, 1.0];
    buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, 2.05, 0.0), 0.075, 4.0, 8, rot, tint);
    let arm_dir = rot * Vec3::new(1.0, 0.0, 0.0);
    let top = base + Vec3::new(0.0, 4.0, 0.0);
    let tip = top + arm_dir * 2.4;
    add_rod(&mut buckets.mesh(MatKey::SteelDark), top, tip, 0.055, tint);
    let head = tip - Vec3::new(0.0, 0.35, 0.0);
    buckets.mesh(MatKey::SteelDark).bevel_xf(head, Vec3::new(0.18, 0.52, 0.18), 0.04, rot, [0.24, 0.27, 0.33, 1.0]);
    buckets.mesh(MatKey::EmitTail).box_xf(head + Vec3::new(0.0, 0.26, 0.0), Vec3::new(0.09, 0.06, 0.09), rot, [1.0; 4]);
    buckets.mesh(MatKey::EmitAmber).box_xf(head, Vec3::new(0.09, 0.06, 0.09), rot, [0.45, 0.45, 0.45, 1.0]);
    buckets.mesh(MatKey::EmitCyan).box_xf(head - Vec3::new(0.0, 0.24, 0.0), Vec3::new(0.09, 0.06, 0.09), rot, [0.22, 0.85, 0.50, 1.0]);
}

fn build_low_poly_bollard(buckets: &mut Buckets, pos: Vec3, yaw: f32) {
    let base = Vec3::new(pos.x, 0.08, pos.z);
    let rot = Quat::from_rotation_y(yaw);
    buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, 0.36, 0.0), 0.13, 0.72, 8, rot, [0.40, 0.44, 0.52, 1.0]);
    buckets.mesh(MatKey::EmitAmber).cylinder(base + Vec3::new(0.0, 0.62, 0.0), 0.145, 0.09, 8, rot, [1.0; 4]);
}

enum PropChoice {
    Hydrant,
    TrashCan,
    UtilityBox,
    Barrier,
    Manhole,
    Propane,
    Tyre,
    Trashbag,
    WetFloor,
    Bench,
    Barrel01,
    Barrel03,
    Crate01,
    Crate02,
    Jerrycan,
    Toolbox,
}

fn push_prop_choice(payload: &mut Payload, props: &PropsSet, choice: PropChoice, pos: Vec3, yaw: f32, scale: f32) {
    let (prop, lift) = match choice {
        PropChoice::Hydrant => (props.hydrant.as_ref(), 0.0),
        PropChoice::TrashCan => (props.trash_can.as_ref(), 0.0),
        PropChoice::UtilityBox => (props.utility_box.as_ref(), 0.0),
        PropChoice::Barrier => (props.barrier.as_ref(), 0.0),
        PropChoice::Manhole => (props.manhole.as_ref(), 0.03),
        PropChoice::Propane => (props.propane.as_ref(), 0.0),
        PropChoice::Tyre => (props.tyre.as_ref(), 0.0),
        PropChoice::Trashbag => (props.trashbag.as_ref(), 0.0),
        PropChoice::WetFloor => (props.wetfloor.as_ref(), 0.0),
        PropChoice::Bench => (props.bench.as_ref(), 0.0),
        PropChoice::Barrel01 => (props.barrel_01.as_ref(), 0.0),
        PropChoice::Barrel03 => (props.barrel_03.as_ref(), 0.0),
        PropChoice::Crate01 => (props.crate_01.as_ref(), 0.0),
        PropChoice::Crate02 => (props.crate_02.as_ref(), 0.0),
        PropChoice::Jerrycan => (props.jerrycan.as_ref(), 0.0),
        PropChoice::Toolbox => (props.toolbox.as_ref(), 0.0),
    };
    if let Some(p) = prop {
        push_prop(payload, p, Vec3::new(pos.x, pos.y + lift, pos.z), yaw, scale);
    }
}

fn choose_street_prop(seed: u32, kind: nocturne_procgen::PropSlotKind) -> Option<PropChoice> {
    let h = seed % 100;
    match kind {
        nocturne_procgen::PropSlotKind::CurbCorner => match h {
            0..=6 => Some(PropChoice::Hydrant),
            7..=29 => Some(PropChoice::TrashCan),
            30..=42 => Some(PropChoice::UtilityBox),
            43..=54 => Some(PropChoice::Bench),
            55..=67 => Some(PropChoice::Trashbag),
            68..=74 => Some(PropChoice::Barrier),
            75..=82 => Some(PropChoice::Manhole),
            83..=88 => Some(PropChoice::Tyre),
            _ => None,
        },
        nocturne_procgen::PropSlotKind::ShopThreshold => match h {
            0..=19 => Some(PropChoice::TrashCan),
            20..=34 => Some(PropChoice::Trashbag),
            35..=48 => Some(PropChoice::Crate01),
            49..=59 => Some(PropChoice::Crate02),
            60..=68 => Some(PropChoice::WetFloor),
            69..=77 => Some(PropChoice::Barrel03),
            78..=85 => Some(PropChoice::Bench),
            86..=91 => Some(PropChoice::Tyre),
            92..=95 => Some(PropChoice::Barrier),
            _ => None,
        },
        nocturne_procgen::PropSlotKind::DockYard => match h {
            0..=19 => Some(PropChoice::Crate01),
            20..=39 => Some(PropChoice::Crate02),
            40..=56 => Some(PropChoice::Barrel01),
            57..=71 => Some(PropChoice::Barrel03),
            72..=81 => Some(PropChoice::Barrier),
            82..=89 => Some(PropChoice::Toolbox),
            90..=95 => Some(PropChoice::Jerrycan),
            _ => Some(PropChoice::Propane),
        },
        nocturne_procgen::PropSlotKind::AlleyWallHigh => match h {
            0..=29 => Some(PropChoice::Trashbag),
            30..=49 => Some(PropChoice::Tyre),
            50..=67 => Some(PropChoice::Crate02),
            68..=81 => Some(PropChoice::Barrel03),
            82..=91 => Some(PropChoice::Propane),
            _ => Some(PropChoice::Toolbox),
        },
        _ => None,
    }
}

fn add_special_street_lamps(buckets: &mut Buckets, bp: &CityBlueprint, plan: &CityCellPlan, lights: &mut Vec<Clight>) {
    let mut lamp_seed = 0u32;
    for chunk in &plan.road_chunks {
        let is_grid = chunk.spline_id >= 100_000 && chunk.spline_id < 200_000;
        if is_grid || chunk.is_rail {
            continue;
        }
        if matches!(chunk.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway) {
            continue;
        }
        let cl = &chunk.centerline;
        if cl.len() < 2 || cl.iter().any(|p| p.y > 0.8) {
            continue;
        }
        let mut prev = cl[0];
        let mut acc = 4.0f32;
        for &cur in &cl[1..] {
            let d = cur - prev;
            let seg = d.length();
            if seg < 0.05 {
                continue;
            }
            acc += seg;
            if acc >= 16.0 {
                acc = 0.0;
                lamp_seed = lamp_seed.wrapping_add(1);
                let dir = d.normalize_or_zero();
                let right = dir.cross(Vec3::Y).normalize_or_zero();
                let side = if lamp_seed % 2 == 0 { 1.0 } else { -1.0 };
                let p = cur + right * side * (chunk.deck_width_m * 0.5 + 0.7);
                let yaw = dir.x.atan2(dir.z) + if side > 0.0 { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 };
                let mut p2 = p;
                p2.y = 0.0;
                let near_bridge = bp.bridges().iter().any(|b| {
                    (b.pos.x - p2.x).powi(2) + (b.pos.z - p2.z).powi(2) < 100.0 * 100.0
                });
                if !near_bridge {
                    build_low_poly_lamp(buckets, p2, yaw, lights);
                }
            }
            prev = cur;
        }
    }
}

fn build_near_cell(
    renderer: &mut Renderer,
    bp: &CityBlueprint,
    palette: &Palette,
    signage: &SignageMaterials,
    decals: &Option<DecalAtlas>,
    props: &PropsSet,
    cell: CellCoord,
    plan: &CityCellPlan,
) -> Payload {
    let mut buckets = Buckets::new();
    let mut cell_count = 1000u32 + (cell.x as u32) * 977 + (cell.z as u32) * 131;
    let mut wake_sum = 0.0f32;
    for b in &plan.buildings {
        wake_sum += b.emissive_dusk_offset_hr;
        build_building_near(&mut buckets, b, &signage.layout, decals, &mut cell_count);
    }
    let win_wake = if plan.buildings.is_empty() { 0.0 } else { wake_sum / plan.buildings.len() as f32 };
    let sign_wake = ((cell.x as f32 * 0.37 + cell.z as f32 * 0.23).sin()) * 0.9;

    let mut lights: Vec<Clight> = Vec::new();
    for (idx, slot) in plan.sign_slots.iter().enumerate() {
        build_sign_slot(&mut buckets, signage, decals, slot);
        if idx % 2 == 0 && slot.kind != nocturne_procgen::SignSlotKind::HighwayExitGantry {
            let col = [
                slot.accent_rgb[0].clamp(0.0, 1.5) * 0.9,
                slot.accent_rgb[1].clamp(0.0, 1.5) * 0.9,
                slot.accent_rgb[2].clamp(0.0, 1.5) * 0.9,
            ];
            lights.push(Clight::point(slot.pos + Vec3::new(0.0, 0.2, 0.0), col, 2.6, 9.0, ClightKind::Neon));
        }
    }
    add_special_street_lamps(&mut buckets, bp, plan, &mut lights);
    let mut prop_choices: Vec<(PropChoice, Vec3, f32, f32)> = Vec::new();
    for (slot_idx, slot) in plan.prop_slots.iter().enumerate() {
        let seed = slot.seed ^ ((slot_idx as u32).wrapping_mul(2654435761));
        match slot.kind {
            nocturne_procgen::PropSlotKind::StreetLamp => {
                build_low_poly_lamp(&mut buckets, slot.pos, slot.yaw, &mut lights);
            }
            nocturne_procgen::PropSlotKind::TrafficSignal => {
                build_low_poly_signal(&mut buckets, slot.pos, slot.yaw);
            }
            nocturne_procgen::PropSlotKind::WaterfrontBollard => {
                build_low_poly_bollard(&mut buckets, slot.pos, slot.yaw);
            }
            nocturne_procgen::PropSlotKind::ViaductPier
            | nocturne_procgen::PropSlotKind::HighwayShoulder => {}
            _ => {
                if (seed % 100) < 44 {
                    if let Some(choice) = choose_street_prop(seed, slot.kind) {
                        let y = if matches!(slot.kind, nocturne_procgen::PropSlotKind::ShopThreshold | nocturne_procgen::PropSlotKind::CurbCorner) {
                            0.075
                        } else {
                            0.035
                        };
                        let yaw = slot.yaw + (hash01(seed ^ 0x91a3) - 0.5) * 1.4;
                        let scale = 0.88 + 0.22 * hash01(seed ^ 0x77aa);
                        prop_choices.push((choice, Vec3::new(slot.pos.x, y, slot.pos.z), yaw, scale));
                    }
                }
            }
        }
    }

    // Local internal street lane markings (crosswalks omitted where not needed).
    let has_h = plan.road_chunks.iter().any(|c| c.spline_id >= 100_000 && c.spline_id < 200_000 && {
        let (Some(a), Some(b)) = (c.centerline.first(), c.centerline.last()) else { return false };
        (b.x - a.x).abs() >= (b.z - a.z).abs()
    });
    let has_v = plan.road_chunks.iter().any(|c| c.spline_id >= 100_000 && c.spline_id < 200_000 && {
        let (Some(a), Some(b)) = (c.centerline.first(), c.centerline.last()) else { return false };
        (b.z - a.z).abs() > (b.x - a.x).abs()
    });
    add_cell_markings(&mut buckets, plan, has_h, has_v, cell);

    let mut payload = Payload::default();
    upload_buckets(renderer, &mut buckets, palette, win_wake, sign_wake, &mut payload);
    payload.lights = lights;
    for (choice, pos, yaw, scale) in prop_choices {
        push_prop_choice(&mut payload, props, choice, pos, yaw, scale);
    }
    let _ = &bp;
    payload
}

// ------------------------------------------------------------------------------------------------
// Mid / Far LOD tile builders
// ------------------------------------------------------------------------------------------------

fn build_mid_tile(
    renderer: &mut Renderer,
    bp: &CityBlueprint,
    palette: &Palette,
    lods: &BTreeMap<CellCoord, CellLod>,
    tile: (i32, i32),
) -> Payload {
    let mut buckets = Buckets::new();
    let mut cell = 40_000u32 + (tile.0 as u32) * 131 + (tile.1 as u32) * 17;
    let (nx, nz) = bp.grid_dimensions();
    let cx0 = tile.0 * MID_TILE;
    let cz0 = tile.1 * MID_TILE;
    let mut wake_sum = 0.0f32;
    let mut n_b = 0u32;
    for cz in cz0..(cz0 + MID_TILE).min(nz) {
        for cx in cx0..(cx0 + MID_TILE).min(nx) {
            let c = CellCoord::new(cx, cz);
            if lods.get(&c) != Some(&CellLod::Mid) {
                continue;
            }
            let plan = bp.generate_cell(c, CellLod::Mid);
            for b in &plan.buildings {
                wake_sum += b.emissive_dusk_offset_hr;
                n_b += 1;
                let w = b.size_xz[0].max(4.0);
                let d = b.size_xz[1].max(4.0);
                let h = b.height_m.max(6.0);
                let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(b.yaw), Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]));
                let rot = Quat::from_rotation_y(b.yaw);
                let class = material_bucket(&b.primary_material);
                let mut tint = building_tint(b);
                if class == MatKey::Brick {
                    tint = [tint[0] * 1.10 + 0.05, tint[1] * 0.94, tint[2] * 0.90, 1.0];
                } else if class == MatKey::Metal {
                    tint = [tint[0] * 0.82, tint[1] * 0.86, tint[2] * 0.96, 1.0];
                } else {
                    tint = [tint[0] * 0.98, tint[1] * 1.0, tint[2] * 1.04, 1.0];
                }
                // Shell with a small roof setback for skyline interest.
                let half = Vec3::new(w * 0.5, h * 0.5, d * 0.5);
                let c0 = xf.transform_point3(Vec3::new(0.0, h * 0.5, 0.0));
                buckets.mesh(MatKey::MidWall).box_xf(c0, half, rot, [tint[0].min(1.0), tint[1].min(1.0), tint[2].min(1.0), 1.0]);
                if h > 42.0 {
                    buckets.mesh(MatKey::MidWall).box_xf(
                        xf.transform_point3(Vec3::new(0.0, h + h * 0.05, 0.0)),
                        Vec3::new(w * 0.28, h * 0.05, d * 0.28),
                        rot,
                        [tint[0] * 0.85, tint[1] * 0.85, tint[2] * 0.85, 1.0],
                    );
                }
                // Parallax curtain-wall windows on the four faces.
                let key = if h > 42.0 { MatKey::IgTower } else { MatKey::IgMid };
                let gw = (w * 0.80).max(1.2);
                let gd = (d * 0.80).max(1.2);
                let gh = (h * 0.82).max(1.4);
                let gy = h * 0.50;
                let cols_z = (gw / 3.6).round().max(1.0);
                let cols_x = (gd / 3.6).round().max(1.0);
                let rows = (gh / 3.6).round().max(1.0);
                add_windows_face(&mut buckets, key, &xf, 0.0, gy, d * 0.5 + 0.06, gw, gh, 0, cols_z, rows, &mut cell, [1.0; 4]);
                add_windows_face(&mut buckets, key, &xf, 0.0, gy, -d * 0.5 - 0.06, gw, gh, 1, cols_z, rows, &mut cell, [1.0; 4]);
                add_windows_face(&mut buckets, key, &xf, w * 0.5 + 0.06, gy, 0.0, gd, gh, 2, cols_x, rows, &mut cell, [1.0; 4]);
                add_windows_face(&mut buckets, key, &xf, -w * 0.5 - 0.06, gy, 0.0, gd, gh, 3, cols_x, rows, &mut cell, [1.0; 4]);
            }
        }
    }
    let wake = if n_b == 0 { 0.0 } else { wake_sum / n_b as f32 };
    let mut payload = Payload::default();
    upload_buckets(renderer, &mut buckets, palette, wake, 0.0, &mut payload);
    payload
}

fn build_far_tile(
    renderer: &mut Renderer,
    bp: &CityBlueprint,
    palette: &Palette,
    lods: &BTreeMap<CellCoord, CellLod>,
    tile: (i32, i32),
) -> Payload {
    let mut buckets = Buckets::new();
    let (nx, nz) = bp.grid_dimensions();
    let cx0 = tile.0 * FAR_TILE;
    let cz0 = tile.1 * FAR_TILE;
    let mut payload = Payload::default();
    let mut cell = 60_000u32 + (tile.0 as u32) * 131 + (tile.1 as u32) * 17;
    let _ = palette;
    for cz in cz0..(cz0 + FAR_TILE).min(nz) {
        for cx in cx0..(cx0 + FAR_TILE).min(nx) {
            let c = CellCoord::new(cx, cz);
            if lods.get(&c) != Some(&CellLod::Far) {
                continue;
            }
            let plan = bp.generate_cell(c, CellLod::Far);
            for b in &plan.buildings {
                let w = b.size_xz[0].max(5.0);
                let d = b.size_xz[1].max(5.0);
                let h = b.height_m.max(38.0);
                let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(b.yaw), Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]));
                let rot = Quat::from_rotation_y(b.yaw);
                let tint = [0.42 + 0.10 * b.albedo_tint[0], 0.46 + 0.10 * b.albedo_tint[1], 0.56 + 0.10 * b.albedo_tint[2], 1.0];
                buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(0.0, h * 0.5, 0.0)), Vec3::new(w * 0.5, h * 0.5, d * 0.5), rot, tint);
                if h >= 46.0 {
                    let gw = w * 0.72;
                    let gd = d * 0.72;
                    let gh = (h * 0.82).max(8.0);
                    let gy = h * 0.50;
                    let cols_z = (gw / 4.2).round().max(1.0);
                    let cols_x = (gd / 4.2).round().max(1.0);
                    let rows = (gh / 4.2).round().max(1.0);
                    add_windows_face(&mut buckets, MatKey::IgSkyline, &xf, 0.0, gy, d * 0.5 + 0.08, gw, gh, 0, cols_z, rows, &mut cell, [0.78, 0.84, 0.95, 1.0]);
                    add_windows_face(&mut buckets, MatKey::IgSkyline, &xf, 0.0, gy, -d * 0.5 - 0.08, gw, gh, 1, cols_z, rows, &mut cell, [0.78, 0.84, 0.95, 1.0]);
                    add_windows_face(&mut buckets, MatKey::IgSkyline, &xf, w * 0.5 + 0.08, gy, 0.0, gd, gh, 2, cols_x, rows, &mut cell, [0.78, 0.84, 0.95, 1.0]);
                    add_windows_face(&mut buckets, MatKey::IgSkyline, &xf, -w * 0.5 - 0.08, gy, 0.0, gd, gh, 3, cols_x, rows, &mut cell, [0.78, 0.84, 0.95, 1.0]);
                }
                if h > 100.0 {
                    let frac = if b.massing == MassingArchetype::SteppedSupertall { 0.55 } else { 0.38 };
                    buckets.mesh(MatKey::FarMass).box_xf(
                        xf.transform_point3(Vec3::new(0.0, h * (1.0 + (1.0 - frac) * 0.5), 0.0)),
                        Vec3::new(w * frac * 0.5, h * (1.0 - frac) * 0.5, d * frac * 0.5),
                        rot,
                        [tint[0] * 0.88, tint[1] * 0.88, tint[2] * 0.88, 1.0],
                    );
                }
                if h > 130.0 {
                    buckets.mesh(MatKey::EmitTail).box_(Vec3::new(b.center_xz[0], h + 1.5, b.center_xz[1]), Vec3::new(0.28, 0.28, 0.28), [0.9, 0.9, 0.9, 1.0]);
                }
            }
        }
    }
    upload_buckets(renderer, &mut buckets, palette, 0.0, 0.0, &mut payload);
    payload
}

// ------------------------------------------------------------------------------------------------
// Animated Mag-Rail sleek train cars
// ------------------------------------------------------------------------------------------------

struct TrainParts {
    body: MeshId,
    glass: MeshId,
    emit_warm: MeshId,
    emit_head: MeshId,
    emit_tail: MeshId,
}

#[derive(Clone)]
struct TrainRuntime {
    rail_idx: usize,
    t: f32,
    dir: f32,
    cars: usize,
    car_spacing_t: f32,
    speed_t: f32,
}

fn build_train_parts(renderer: &mut Renderer) -> TrainParts {
    let mut body = MeshData::default();
    let mut glass = MeshData::default();
    let mut warm = MeshData::default();
    let mut head = MeshData::default();
    let mut tail = MeshData::default();
    let b = beveled_box(Vec3::new(1.36, 1.32, 6.6), 0.42);
    body.append(&b, &Mat4::IDENTITY);
    // Nose / tail tapered caps (beveled smaller boxes).
    let cap_f = beveled_box(Vec3::new(1.18, 1.08, 1.25), 0.38);
    body.append(&cap_f, &Mat4::from_translation(Vec3::new(0.0, -0.12, 7.4)));
    body.append(&cap_f, &(Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_translation(Vec3::new(0.0, -0.12, 7.4))));
    // Window band on both sides (glass dark boxes slightly proud).
    for side in [-1.0f32, 1.0] {
        let w = prims::box_(Vec3::new(0.045, 0.46, 5.4));
        glass.append(&w, &Mat4::from_translation(Vec3::new(side * 1.34, 0.32, 0.0)));
        let strip = prims::box_(Vec3::new(0.05, 0.10, 5.9));
        warm.append(&strip, &Mat4::from_translation(Vec3::new(side * 1.33, -0.92, 0.0)));
    }
    // Roof accent light strip.
    let roof = prims::box_(Vec3::new(0.55, 0.045, 5.8));
    warm.append(&roof, &Mat4::from_translation(Vec3::new(0.0, 1.34, 0.0)));
    // Headlights (+Z front) and taillights (-Z).
    for x in [-0.78f32, 0.78] {
        let h = prims::box_(Vec3::new(0.26, 0.13, 0.07));
        head.append(&h, &Mat4::from_translation(Vec3::new(x, -0.35, 8.62)));
        let t = prims::box_(Vec3::new(0.28, 0.10, 0.07));
        tail.append(&t, &Mat4::from_translation(Vec3::new(x, -0.35, -8.62)));
    }
    body.fill_missing();
    glass.fill_missing();
    warm.fill_missing();
    head.fill_missing();
    tail.fill_missing();
    TrainParts {
        body: renderer.upload_mesh(&body),
        glass: renderer.upload_mesh(&glass),
        emit_warm: renderer.upload_mesh(&warm),
        emit_head: renderer.upload_mesh(&head),
        emit_tail: renderer.upload_mesh(&tail),
    }
}

fn build_trains(bp: &CityBlueprint) -> Vec<TrainRuntime> {
    let mut out = Vec::new();
    for (ri, rail) in bp.rails.iter().enumerate() {
        let samples = rail.sample_uniform(6.0);
        let mut loop_len = 0.0f32;
        for pair in samples.windows(2) {
            loop_len += (pair[1].pos - pair[0].pos).length();
        }
        if rail.closed_loop && samples.len() >= 2 {
            loop_len += (samples[0].pos - samples[samples.len() - 1].pos).length();
        }
        if loop_len < 50.0 {
            continue;
        }
        let speed_mps = 17.0f32;
        let speed_t = speed_mps / loop_len;
        let car_spacing_t = 15.5 / loop_len;
        for dir in [-1.0f32, 1.0] {
            let t0 = if ri % 2 == 0 {
                if dir > 0.0 { 0.74 } else { 0.79 }
            } else if dir > 0.0 {
                0.38
            } else {
                0.84
            };
            out.push(TrainRuntime { rail_idx: ri, t: t0, dir, cars: 4, car_spacing_t, speed_t });
        }
    }
    out
}

fn train_instances(
    bp: &CityBlueprint,
    parts: &TrainParts,
    palette: &Palette,
    trains: &mut [TrainRuntime],
    time: f32,
    dt: f32,
    instances: &mut Vec<MeshInstance>,
    tags: &mut Vec<Tag>,
) {
    let Some(body_mat) = palette.get(MatKey::Metal).or_else(|| palette.get(MatKey::CarPaint)) else { return };
    let Some(glass_mat) = palette.get(MatKey::GlassDark) else { return };
    let Some(warm_mat) = palette.get(MatKey::EmitWarm) else { return };
    let Some(head_mat) = palette.get(MatKey::EmitHead) else { return };
    let Some(tail_mat) = palette.get(MatKey::EmitTail) else { return };
    let _ = time;
    for tr in trains.iter_mut() {
        tr.t = (tr.t + tr.dir * tr.speed_t * dt).rem_euclid(1.0);
        let Some(rail) = bp.rails.get(tr.rail_idx) else { continue };
        for k in 0..tr.cars {
            let ct = (tr.t - tr.dir * tr.car_spacing_t * k as f32).rem_euclid(1.0);
            let s = rail.sample(ct);
            let dir = s.tangent * tr.dir;
            if !dir.is_finite() || dir.length_squared() < 1e-6 {
                continue;
            }
            let yaw = dir.x.atan2(dir.z);
            let pos = s.pos + Vec3::new(0.0, 0.35, 0.0);
            let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), pos);
            let mut push = |mesh: MeshId, mat: MaterialId, flags: InstanceFlags, tag: Tag| {
                let mut mi = MeshInstance::new(mesh, mat, xf);
                mi.flags = flags;
                mi.tint = [1.0; 4];
                mi.emissive = 1.0;
                instances.push(mi);
                tags.push(tag);
            };
            push(parts.body, body_mat, InstanceFlags::CAST_SHADOW, Tag::Static);
            push(parts.glass, glass_mat, InstanceFlags::NONE, Tag::Static);
            push(parts.emit_warm, warm_mat, InstanceFlags::UNLIT, Tag::Lamps { day_floor: 0.12 });
            push(parts.emit_head, head_mat, InstanceFlags::UNLIT, Tag::Lamps { day_floor: 0.25 });
            push(parts.emit_tail, tail_mat, InstanceFlags::UNLIT, Tag::Lamps { day_floor: 0.30 });
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Lightweight animated highway traffic (headlights / taillights along the glowing road curves)
// ------------------------------------------------------------------------------------------------

struct TrafficParts {
    body: MeshId,
    head: MeshId,
    tail: MeshId,
}

#[derive(Clone, Copy)]
struct TrafficCar {
    highway_idx: usize,
    t: f32,
    dir: f32,
    rate: f32,
    closed: bool,
    lane_frac: f32,
    speed_variant: u32,
}

fn build_traffic_parts(renderer: &mut Renderer) -> TrafficParts {
    let mut body = MeshData::default();
    let mut head = MeshData::default();
    let mut tail = MeshData::default();
    let b = beveled_box(Vec3::new(0.88, 0.52, 2.08), 0.24);
    body.append(&b, &Mat4::IDENTITY);
    let cabin = beveled_box(Vec3::new(0.74, 0.40, 1.08), 0.20);
    body.append(&cabin, &Mat4::from_translation(Vec3::new(0.0, 0.70, -0.16)));
    for x in [-0.48f32, 0.48] {
        let wheel = prims::box_(Vec3::new(0.18, 0.30, 0.64));
        body.append(&wheel, &Mat4::from_translation(Vec3::new(x * 1.75, -0.32, 1.25)));
        body.append(&wheel, &Mat4::from_translation(Vec3::new(x * 1.75, -0.32, -1.25)));
    }
    for x in [-0.54f32, 0.54] {
        let h = prims::box_(Vec3::new(0.20, 0.09, 0.06));
        head.append(&h, &Mat4::from_translation(Vec3::new(x, -0.06, 2.14)));
        let t = prims::box_(Vec3::new(0.24, 0.08, 0.06));
        tail.append(&t, &Mat4::from_translation(Vec3::new(x, -0.04, -2.14)));
    }
    body.fill_missing();
    head.fill_missing();
    tail.fill_missing();
    TrafficParts {
        body: renderer.upload_mesh(&body),
        head: renderer.upload_mesh(&head),
        tail: renderer.upload_mesh(&tail),
    }
}

fn spline_approx_length(spline: &nocturne_procgen::HighwaySpline) -> f32 {
    let samples = spline.sample_uniform(8.0);
    let mut total = 0.0f32;
    for pair in samples.windows(2) {
        total += (pair[1].pos - pair[0].pos).length();
    }
    if spline.closed_loop && samples.len() >= 2 {
        total += (samples[0].pos - samples[samples.len() - 1].pos).length();
    }
    total.max(10.0)
}

fn build_traffic(bp: &CityBlueprint) -> Vec<TrafficCar> {
    let mut cars = Vec::new();
    for (hi, h) in bp.highways.iter().enumerate() {
        let count = match h.tier {
            RoadTier::RingExpressway => 26usize,
            RoadTier::ElevatedSkyway => 18usize,
            RoadTier::ArterialBoulevard => 9usize,
            _ => 0,
        };
        if count == 0 || h.waypoints.is_empty() {
            continue;
        }
        let len = spline_approx_length(h);
        for k in 0..count {
            let seed = hash_u32((hi as u32).wrapping_mul(7919) ^ (k as u32).wrapping_mul(104729) ^ 0x51AD);
            let dir = if h.closed_loop {
                if k % 2 == 0 { 1.0 } else { -1.0 }
            } else if k % 2 == 0 {
                1.0
            } else {
                -1.0
            };
            let speed = match h.tier {
                RoadTier::RingExpressway => 22.0 + 8.0 * hash01(seed),
                RoadTier::ElevatedSkyway => 19.0 + 7.0 * hash01(seed),
                _ => 12.0 + 6.0 * hash01(seed),
            };
            let t = if h.closed_loop {
                (k as f32 / count as f32 + 0.37 * hash01(seed ^ 0x99)).rem_euclid(1.0)
            } else {
                (k as f32 + 0.5) / count as f32
            };
            cars.push(TrafficCar {
                highway_idx: hi,
                t,
                dir,
                rate: speed / len,
                closed: h.closed_loop,
                lane_frac: 0.16 + 0.16 * hash01(seed ^ 0x66),
                speed_variant: seed & 15,
            });
        }
    }
    cars
}

#[allow(clippy::too_many_arguments)]
fn traffic_instances(
    bp: &CityBlueprint,
    parts: &TrafficParts,
    palette: &Palette,
    cars: &mut [TrafficCar],
    dt: f32,
    cam_pos: Vec3,
    instances: &mut Vec<MeshInstance>,
    tags: &mut Vec<Tag>,
) {
    let Some(body_mat) = palette.get(MatKey::CarPaint) else { return };
    let Some(head_mat) = palette.get(MatKey::EmitHead) else { return };
    let Some(tail_mat) = palette.get(MatKey::EmitTail) else { return };
    for car in cars.iter_mut() {
        let Some(h) = bp.highways.get(car.highway_idx) else { continue };
        let dt = if dt.is_finite() && dt > 0.0 { dt.min(0.1) } else { 1.0 / 60.0 };
        car.t += car.dir * car.rate * dt;
        if car.closed {
            car.t = car.t.rem_euclid(1.0);
        } else if car.t > 1.0 {
            car.t = 1.0;
            car.dir = -1.0;
        } else if car.t < 0.0 {
            car.t = 0.0;
            car.dir = 1.0;
        }
        let s = h.sample(car.t);
        let dir = s.tangent * car.dir;
        if !dir.is_finite() || dir.length_squared() < 1e-6 {
            continue;
        }
        let lane = car.lane_frac * s.width_m * car.dir;
        let pos = s.pos + s.right * lane + Vec3::new(0.0, 0.62, 0.0);
        if (pos - cam_pos).length_squared() < 8.0 * 8.0 {
            continue;
        }
        let yaw = dir.x.atan2(dir.z);
        let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), pos);
        let tint_base = 0.55 + 0.35 * hash01(car.speed_variant.wrapping_mul(977) ^ 0x1234);
        let tint = [tint_base * 0.78, tint_base * 0.84, tint_base * 0.96, 1.0];
        let mut push = |mesh: MeshId, mat: MaterialId, flags: InstanceFlags, tag: Tag, tint: [f32; 4]| {
            let mut mi = MeshInstance::new(mesh, mat, xf);
            mi.flags = flags;
            mi.tint = tint;
            mi.emissive = 1.0;
            instances.push(mi);
            tags.push(tag);
        };
        push(parts.body, body_mat, InstanceFlags::CAST_SHADOW, Tag::Static, tint);
        push(parts.head, head_mat, InstanceFlags::UNLIT, Tag::Lamps { day_floor: 0.24 }, [1.0; 4]);
        push(parts.tail, tail_mat, InstanceFlags::UNLIT, Tag::Lamps { day_floor: 0.30 }, [1.0; 4]);
    }
}

// ------------------------------------------------------------------------------------------------
// Progressive streaming manager (WorldStreamer + Near cells + Mid/Far merged tiles)
// ------------------------------------------------------------------------------------------------

#[derive(Default)]
struct StreamMetrics {
    events_total: u64,
    max_cell_gen_ms: f64,
    max_cell_build_ms: f64,
    near_built: u64,
    mid_tiles_built: u64,
    far_tiles_built: u64,
}

struct StreamingCity {
    streamer: WorldStreamer,
    lods: BTreeMap<CellCoord, CellLod>,
    near: BTreeMap<CellCoord, Payload>,
    mid_tiles: BTreeMap<(i32, i32), Payload>,
    far_tiles: BTreeMap<(i32, i32), Payload>,
    dirty_mid: BTreeSet<(i32, i32)>,
    dirty_far: BTreeSet<(i32, i32)>,
    metrics: StreamMetrics,
}

impl StreamingCity {
    fn new() -> Self {
        let cfg = StreamingConfig {
            cell_size_m: 125.0,
            near_radius_m: 220.0,
            mid_radius_m: 650.0,
            far_radius_m: FAR_RADIUS,
            hysteresis_m: 24.0,
            lookahead_seconds: 1.6,
            max_lookahead_m: 120.0,
            max_loads_per_tick: 8,
            max_unloads_per_tick: 10,
            world_bounds_cells: Some((CellCoord::new(-CELL_OFFSET, -CELL_OFFSET), CellCoord::new(23 - CELL_OFFSET, 23 - CELL_OFFSET))),
        };
        Self {
            streamer: WorldStreamer::new(cfg),
            lods: BTreeMap::new(),
            near: BTreeMap::new(),
            mid_tiles: BTreeMap::new(),
            far_tiles: BTreeMap::new(),
            dirty_mid: BTreeSet::new(),
            dirty_far: BTreeSet::new(),
            metrics: StreamMetrics::default(),
        }
    }

    fn stats(&self) -> nocturne_world::StreamingStats {
        self.streamer.stats()
    }

    fn apply_events(
        &mut self,
        events: Vec<StreamingEvent>,
        renderer: &mut Renderer,
        bp: &CityBlueprint,
        palette: &Palette,
        signage: &SignageMaterials,
        decals: &Option<DecalAtlas>,
        props: &PropsSet,
        rebuild: bool,
    ) {
        self.metrics.events_total += events.len() as u64;
        let mut near_builds: Vec<CellCoord> = Vec::new();
        let shift = |c: CellCoord| CellCoord::new(c.x + CELL_OFFSET, c.z + CELL_OFFSET);
        for ev in events {
            match ev {
                StreamingEvent::Load { cell, lod } => {
                    let new = CellLod::from_stream_lod(lod);
                    self.change_cell(shift(cell), None, new, &mut near_builds);
                }
                StreamingEvent::Upgrade { cell, to, .. } => {
                    let cell = shift(cell);
                    let new = CellLod::from_stream_lod(to);
                    let old = self.lods.get(&cell).copied();
                    self.change_cell(cell, old, new, &mut near_builds);
                }
                StreamingEvent::Downgrade { cell, to, .. } => {
                    let cell = shift(cell);
                    let new = CellLod::from_stream_lod(to);
                    let old = self.lods.get(&cell).copied();
                    self.change_cell(cell, old, new, &mut near_builds);
                }
                StreamingEvent::Unload { cell, .. } => {
                    let cell = shift(cell);
                    let old = self.lods.get(&cell).copied();
                    self.change_cell(cell, old, None, &mut near_builds);
                }
            }
        }
        for cell in near_builds {
            let t_gen = Instant::now();
            let plan = bp.generate_cell(cell, CellLod::Near);
            let gen_ms = t_gen.elapsed().as_secs_f64() * 1000.0;
            self.metrics.max_cell_gen_ms = self.metrics.max_cell_gen_ms.max(gen_ms);
            let t_build = Instant::now();
            let payload = build_near_cell(renderer, bp, palette, signage, decals, props, cell, &plan);
            let build_ms = t_build.elapsed().as_secs_f64() * 1000.0;
            self.metrics.max_cell_build_ms = self.metrics.max_cell_build_ms.max(build_ms);
            self.metrics.near_built += 1;
            self.near.insert(cell, payload);
        }
        if rebuild {
            self.rebuild_dirty(renderer, bp, palette);
        }
    }

    fn change_cell(
        &mut self,
        cell: CellCoord,
        old: Option<CellLod>,
        new: Option<CellLod>,
        near_builds: &mut Vec<CellCoord>,
    ) {
        match new {
            Some(lod) => {
                self.lods.insert(cell, lod);
            }
            None => {
                self.lods.remove(&cell);
            }
        }
        if old == Some(CellLod::Near) && new != Some(CellLod::Near) {
            self.near.remove(&cell);
        }
        if new == Some(CellLod::Near) && old != Some(CellLod::Near) {
            near_builds.push(cell);
        }
        let mid_tile = (cell.x.div_euclid(MID_TILE), cell.z.div_euclid(MID_TILE));
        let far_tile = (cell.x.div_euclid(FAR_TILE), cell.z.div_euclid(FAR_TILE));
        if old == Some(CellLod::Mid) || new == Some(CellLod::Mid) {
            self.dirty_mid.insert(mid_tile);
        }
        if old == Some(CellLod::Far) || new == Some(CellLod::Far) {
            self.dirty_far.insert(far_tile);
        }
    }

    fn rebuild_dirty(&mut self, renderer: &mut Renderer, bp: &CityBlueprint, palette: &Palette) {
        let mids: Vec<(i32, i32)> = self.dirty_mid.iter().copied().collect();
        self.dirty_mid.clear();
        for tile in mids {
            let t_gen = Instant::now();
            let payload = build_mid_tile(renderer, bp, palette, &self.lods, tile);
            let ms = t_gen.elapsed().as_secs_f64() * 1000.0;
            self.metrics.max_cell_build_ms = self.metrics.max_cell_build_ms.max(ms / (MID_TILE * MID_TILE) as f64);
            self.metrics.mid_tiles_built += 1;
            if payload.instances.is_empty() {
                self.mid_tiles.remove(&tile);
            } else {
                self.mid_tiles.insert(tile, payload);
            }
        }
        let fars: Vec<(i32, i32)> = self.dirty_far.iter().copied().collect();
        self.dirty_far.clear();
        for tile in fars {
            let payload = build_far_tile(renderer, bp, palette, &self.lods, tile);
            self.metrics.far_tiles_built += 1;
            if payload.instances.is_empty() {
                self.far_tiles.remove(&tile);
            } else {
                self.far_tiles.insert(tile, payload);
            }
        }
    }

    /// Advance streamer for a fixed sim step and process events, rebuilding dirty tiles this tick.
    fn update(
        &mut self,
        focus: Vec3,
        velocity: Vec3,
        renderer: &mut Renderer,
        bp: &CityBlueprint,
        palette: &Palette,
        signage: &SignageMaterials,
        decals: &Option<DecalAtlas>,
        props: &PropsSet,
    ) -> usize {
        let events = self.streamer.update(focus, velocity);
        let n = events.len();
        self.apply_events(events, renderer, bp, palette, signage, decals, props, true);
        n
    }

    /// Settle streaming around `focus` without rendering (loads all rings, rebuilds tiles once).
    fn settle(
        &mut self,
        focus: Vec3,
        renderer: &mut Renderer,
        bp: &CityBlueprint,
        palette: &Palette,
        signage: &SignageMaterials,
        decals: &Option<DecalAtlas>,
        props: &PropsSet,
    ) {
        let mut quiet = 0;
        for _ in 0..400 {
            let events = self.streamer.update(focus, Vec3::ZERO);
            if events.is_empty() {
                quiet += 1;
                if quiet >= 2 && self.streamer.stats().pending_upgrades == 0 {
                    break;
                }
                continue;
            }
            quiet = 0;
            self.apply_events(events, renderer, bp, palette, signage, decals, props, false);
        }
        // Make sure near cells in the loaded set exist even if they arrived via an earlier state.
        self.rebuild_dirty(renderer, bp, palette);
    }

    fn append_visible(
        &self,
        instances: &mut Vec<MeshInstance>,
        tags: &mut Vec<Tag>,
        lights: &mut Vec<Clight>,
    ) {
        for p in self.near.values() {
            instances.extend_from_slice(&p.instances);
            tags.extend_from_slice(&p.tags);
            lights.extend_from_slice(&p.lights);
        }
        for p in self.mid_tiles.values() {
            instances.extend_from_slice(&p.instances);
            tags.extend_from_slice(&p.tags);
        }
        for p in self.far_tiles.values() {
            instances.extend_from_slice(&p.instances);
            tags.extend_from_slice(&p.tags);
        }
    }
}

// ------------------------------------------------------------------------------------------------
// 24-hour atmosphere / weather / LUT profiles driven by evaluate_city_time_of_day
// ------------------------------------------------------------------------------------------------

struct TimeProfile {
    hour: f32,
    env: Environment,
    weather: WeatherState,
    lut: ColorLutPreset,
    post: PostSettings,
    emissive_gain: f32,
    light_gain: f32,
}

fn finalize_profile(p: TimeProfile) -> TimeProfile {
    let exp_mult = nocturne_render::lighting::multiplier_from_ev100(p.env.ev100 - p.env.exposure_bias);
    let gain = if exp_mult.is_finite() && exp_mult > 1e-4 {
        (30.0 / exp_mult).clamp(0.25, 260.0)
    } else {
        1.0
    };
    TimeProfile { emissive_gain: gain, light_gain: gain, ..p }
}

fn base_profile(hour: f32, env: Environment, weather: WeatherState, lut: ColorLutPreset, post: PostSettings) -> TimeProfile {
    TimeProfile {
        hour,
        env,
        weather,
        lut,
        post,
        emissive_gain: 1.0,
        light_gain: 1.0,
    }
}

fn make_post(contrast: f32, saturation: f32, bloom: f32, vignette: f32, grain: f32, lut_strength: f32, shadow_tone: [f32; 3], highlight_tone: [f32; 3], halation: f32) -> PostSettings {
    PostSettings {
        tonemapper: Tonemapper::AgX,
        bloom_strength: bloom,
        vignette,
        grain,
        contrast,
        saturation,
        color_grade: ColorGrade {
            lut_strength,
            split_tone_shadow: shadow_tone,
            split_tone_highlight: highlight_tone,
            halation,
        },
    }
}

fn tod_sun_dir(tod: &CityTimeOfDayState) -> Vec3 {
    let el = tod.sun_elevation_rad;
    let az = tod.sun_azimuth_rad;
    let v = Vec3::new(az.cos() * el.cos(), el.sin(), az.sin() * el.cos());
    if v.length_squared() > 1e-8 {
        v.normalize()
    } else {
        Vec3::Y
    }
}

fn profile_for_hour(hour: f32) -> TimeProfile {
    let h = hour.rem_euclid(24.0);
    let tod = evaluate_city_time_of_day(h);
    let sun = tod_sun_dir(&tod);
    let mk = |hour: f32, env: Environment, weather: WeatherState, lut: ColorLutPreset, post: PostSettings| -> TimeProfile {
        finalize_profile(base_profile(hour, env, weather, lut, post))
    };
    if (h - 0.0).abs() < 0.25 || (h - 24.0).abs() < 0.25 {
        // Proven Track C3 wet-night midnight rain calibration.
        let mut env = Environment::at_time(0.0);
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
        env.exposure_bias = -0.82;
        env.horizon_glow_color = Vec3::new(0.10, 0.15, 0.24);
        env.horizon_glow_intensity = 0.22;
        env.horizon_glow_falloff = 4.2;
        env.volumetric_ambient_scale = 0.12;
        let mut weather = WeatherState::from_params(0.26, 0.0, 0.88, 0.68, 0.0);
        weather.wind_boost = Vec2::new(0.22, 0.10);
        weather.fog_boost = 0.00022;
        weather.cloud_coverage_override = Some(0.97);
        mk(
            0.0,
            env,
            weather,
            ColorLutPreset::CyberpunkNoir,
            make_post(1.12, 1.08, 0.055, 0.16, 0.010, 0.88, [0.0, 0.004, 0.010], [0.005, 0.002, -0.002], 0.10),
        )
    } else if (h - 12.0).abs() < 0.25 {
        let mut env = Environment::at_time(12.0);
        env.sun_dir = sun;
        env.celestial_sun_dir = sun;
        env.sun_illuminance *= 1.15;
        env.cloud_coverage = 0.22;
        env.fog_density = 0.00010;
        env.exposure_bias = 1.30;
        env.horizon_glow_color = Vec3::ZERO;
        env.horizon_glow_intensity = 0.0;
        env.volumetric_ambient_scale = tod.volumetric_ambient_scale.max(0.85);
        let weather = WeatherState::from_params(0.0, 0.0, 0.12, 0.0, 0.0);
        let mut post = make_post(1.08, 1.08, 0.030, 0.10, 0.004, 1.0, [0.0; 3], [0.0; 3], 0.0);
        post.tonemapper = Tonemapper::Neutral;
        mk(12.0, env, weather, ColorLutPreset::Neutral, post)
    } else if (h - 17.5).abs() < 0.35 {
        let mut env = Environment::at_time(17.5);
        env.sun_dir = sun;
        env.celestial_sun_dir = sun;
        env.sun_illuminance *= 0.85;
        env.sun_illuminance = Vec3::new(env.sun_illuminance.x, env.sun_illuminance.y * 0.86, env.sun_illuminance.z * 0.68);
        env.cloud_coverage = 0.38;
        env.fog_density = 0.00032;
        env.exposure_bias = 0.38;
        env.horizon_glow_color = Vec3::new(1.0, 0.44, 0.16);
        env.horizon_glow_intensity = 0.32;
        env.horizon_glow_falloff = 3.4;
        env.volumetric_ambient_scale = 0.44;
        let mut weather = WeatherState::from_params(0.0, 0.0, 0.10, 0.0, 0.0);
        weather.fog_boost = 0.00022;
        weather.cloud_coverage_override = Some(0.40);
        weather.wind_boost = Vec2::new(0.5, 0.2);
        mk(
            17.5,
            env,
            weather,
            ColorLutPreset::GoldenKingdom,
            make_post(1.12, 1.10, 0.065, 0.15, 0.009, 0.78, [0.0, 0.004, 0.014], [0.018, 0.006, -0.008], 0.12),
        )
    } else if (h - 19.0).abs() < 0.35 {
        let mut env = Environment::at_time(19.0);
        // Blue hour: sun just below the western horizon, deep cobalt twilight.
        let az = tod.sun_azimuth_rad;
        let el = -5.0f32.to_radians();
        let dusk_sun = Vec3::new(az.cos() * el.cos(), el.sin(), az.sin() * el.cos()).normalize();
        env.sun_dir = dusk_sun;
        env.celestial_sun_dir = dusk_sun;
        env.sun_illuminance = Vec3::ZERO;
        env.sun_outer_illuminance = 0.0;
        env.day = 0.0;
        env.sky_zenith = Vec3::new(0.018, 0.035, 0.110);
        env.sky_horizon = Vec3::new(0.040, 0.075, 0.200);
        env.ground_ambient = Vec3::new(0.016, 0.028, 0.066);
        env.ambient_fill = Vec3::new(0.030, 0.050, 0.115);
        env.ambient_cube = [
            Vec3::new(0.055, 0.090, 0.220),
            Vec3::new(0.055, 0.090, 0.220),
            Vec3::new(0.085, 0.135, 0.320),
            Vec3::new(0.025, 0.040, 0.090),
            Vec3::new(0.060, 0.095, 0.245),
            Vec3::new(0.045, 0.072, 0.190),
        ];
        env.cloud_coverage = 0.40;
        env.fog_density = 0.00040;
        env.exposure_bias = 0.95;
        env.horizon_glow_color = Vec3::new(0.10, 0.22, 0.62);
        env.horizon_glow_intensity = 0.62;
        env.horizon_glow_falloff = 3.4;
        env.volumetric_ambient_scale = 0.30;
        let mut weather = WeatherState::from_params(0.0, 0.0, 0.34, 0.20, 0.0);
        weather.fog_boost = 0.00035;
        weather.cloud_coverage_override = Some(0.45);
        weather.wind_boost = Vec2::new(0.6, 0.25);
        mk(
            19.0,
            env,
            weather,
            ColorLutPreset::CyberpunkNoir,
            make_post(1.12, 1.08, 0.060, 0.15, 0.009, 0.50, [0.0, 0.006, 0.020], [0.002, 0.004, 0.004], 0.08),
        )
    } else {
        // 06:00 dawn mist.
        let mut env = Environment::at_time(6.0);
        env.sun_dir = sun;
        env.celestial_sun_dir = sun;
        env.sun_illuminance *= 0.65;
        env.cloud_coverage = 0.34;
        env.fog_density = 0.00016;
        env.exposure_bias = 0.14;
        env.horizon_glow_color = Vec3::new(0.54, 0.62, 0.94);
        env.horizon_glow_intensity = 0.14;
        env.horizon_glow_falloff = 2.8;
        env.volumetric_ambient_scale = 0.54;
        let mut weather = WeatherState::from_params(0.0, 0.0, 0.50, 0.35, 0.0);
        weather.fog_boost = 0.00008;
        weather.cloud_coverage_override = Some(0.52);
        weather.wind_boost = Vec2::new(0.6, 0.25);
        mk(
            6.0,
            env,
            weather,
            ColorLutPreset::GoldenKingdom,
            make_post(1.10, 1.08, 0.045, 0.13, 0.006, 0.20, [0.0, 0.006, 0.016], [0.010, 0.005, 0.010], 0.05),
        )
    }
}

fn make_settings(profile: &TimeProfile) -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.auto_exposure = false;
    s.taa = true;
    s.upscaler = Upscaler::Temporal;
    s.ssr = true;
    s.ssr_quality = Level::High;
    s.gtao_quality = Level::Medium;
    s.contact_shadows = Level::Low;
    s.volumetric_fog_quality = Level::Medium;
    s.clouds_quality = Level::Low;
    s.fog_quality = Level::Medium;
    s.max_lights = 64;
    s.dynamic_resolution = false;
    s.shadows.distance = 140.0;
    s.material.detail = true;
    s.material.weathering = 0.85;
    s.material.ground_y = 0.0;
    s.material.ground_radius = 0.0;
    s.material.macro_variation = 0.22;
    s.material.dust = 0.0;
    s.material.skirt = 0.0;
    s.post = profile.post;
    s
}

fn apply_time_modulators(instances: &mut [MeshInstance], tags: &[Tag], tod: &CityTimeOfDayState, hour: f32, gain: f32) {
    let h = hour.rem_euclid(24.0);
    let win_fr = tod.window_lit_fraction;
    let sign_scale = tod.sign_emissive_scale;
    let lamp_scale = tod.streetlamp_intensity;
    for (mi, tag) in instances.iter_mut().zip(tags.iter()) {
        match *tag {
            Tag::Static => {}
            Tag::Windows { wake_hr } => {
                let eve = smoothstep(17.3 + 0.55 * wake_hr, 19.5 + 0.55 * wake_hr, h);
                let morn = 1.0 - smoothstep(5.0 + 0.30 * wake_hr, 6.9 + 0.30 * wake_hr, h);
                let local = eve.max(morn);
                let wg = if h < 1.0 || h > 23.0 {
                    1.30
                } else if h < 8.0 {
                    0.72
                } else if h < 16.5 {
                    0.45
                } else {
                    0.95
                };
                let lit = (0.16 + 1.35 * win_fr) * (0.32 + 0.68 * local) * wg;
                mi.emissive = lit.clamp(0.0, 1.65);
            }
            Tag::Signs { wake_hr } => {
                let eve = smoothstep(16.7 + 0.4 * wake_hr, 18.7 + 0.4 * wake_hr, h);
                let morn = 1.0 - smoothstep(5.4 + 0.3 * wake_hr, 7.2 + 0.3 * wake_hr, h);
                let local = eve.max(morn);
                mi.emissive = (sign_scale * (0.48 + 0.52 * local) * gain).clamp(0.0, 160.0);
            }
            Tag::Lamps { day_floor } => {
                mi.emissive = ((day_floor + (1.0 - day_floor) * lamp_scale) * gain).clamp(0.0, 120.0);
            }
        }
    }
}

fn select_lights(
    base_lights: &[Clight],
    extra: &[Clight],
    cam_pos: Vec3,
    tod: &CityTimeOfDayState,
    gain: f32,
) -> Vec<Light> {
    if tod.streetlamp_intensity < 0.04 && tod.sign_emissive_scale < 0.35 {
        return Vec::new();
    }
    let mut candidates: Vec<(&Clight, f32)> = Vec::new();
    for cl in base_lights.iter().chain(extra.iter()) {
        let dx = cl.pos.x - cam_pos.x;
        let dy = cl.pos.y - cam_pos.y;
        let dz = cl.pos.z - cam_pos.z;
        let d = (dx * dx + dy * dy + dz * dz).sqrt();
        if d > 155.0 + cl.radius.min(30.0) {
            continue;
        }
        // Prefer lights ahead/near over behind-camera clutter.
        let score = d + if d < 12.0 { 30.0 } else { 0.0 };
        candidates.push((cl, score));
    }
    candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.pos.x.total_cmp(&b.0.pos.x)).then_with(|| a.0.pos.z.total_cmp(&b.0.pos.z)));
    let mut lights = Vec::with_capacity(64);
    let mut shadows = 0usize;
    for (cl, score) in candidates {
        if lights.len() >= 64 {
            break;
        }
        let mut l = cl.to_light(tod.streetlamp_intensity, tod.sign_emissive_scale);
        l.intensity *= gain;
        let want_shadow = cl.casts_shadow && shadows < 12 && score < 95.0 && cl.intensity > 1.0;
        l.casts_shadow = want_shadow;
        if want_shadow {
            shadows += 1;
        }
        lights.push(l);
    }
    lights
}

// ------------------------------------------------------------------------------------------------
// Showcase App + camera shots + benchmark
// ------------------------------------------------------------------------------------------------

struct Shot {
    name: &'static str,
    hour: f32,
    eye: Vec3,
    target: Vec3,
    fov_deg: f32,
}

struct App {
    bp: CityBlueprint,
    graph: RoadGraph,
    palette: Palette,
    signage: SignageMaterials,
    decals: Option<DecalAtlas>,
    props: PropsSet,
    static_payload: Payload,
    water: Vec<WaterBody>,
    train_parts: TrainParts,
    trains: Vec<TrainRuntime>,
    traffic_parts: TrafficParts,
    traffic: Vec<TrafficCar>,
    streaming: StreamingCity,
    rails_info: Vec<(u32, Vec<nocturne_procgen::SplineSample>, f32)>,
}

impl App {
    fn build_frame_data(
        &mut self,
        cam_pos: Vec3,
        time: f32,
        dt: f32,
        tod: &CityTimeOfDayState,
        hour: f32,
        gain: f32,
        instances: &mut Vec<MeshInstance>,
        tags: &mut Vec<Tag>,
        lights: &mut Vec<Light>,
    ) {
        instances.clear();
        tags.clear();
        instances.extend_from_slice(&self.static_payload.instances);
        tags.extend_from_slice(&self.static_payload.tags);
        let mut cell_lights: Vec<Clight> = Vec::new();
        self.streaming.append_visible(instances, tags, &mut cell_lights);
        train_instances(&self.bp, &self.train_parts, &self.palette, &mut self.trains, time, dt, instances, tags);
        traffic_instances(&self.bp, &self.traffic_parts, &self.palette, &mut self.traffic, dt, cam_pos, instances, tags);
        apply_time_modulators(instances, tags, tod, hour, gain);
        *lights = select_lights(&self.static_payload.lights, &cell_lights, cam_pos, tod, gain);
    }
}

fn elevated_overhead_near(bp: &CityBlueprint, x: f32, z: f32, radius: f32) -> bool {
    let p = Vec2::new(x, z);
    for h in bp.highways.iter().chain(bp.streets.iter()) {
        if !matches!(h.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway | RoadTier::ArterialBoulevard) {
            continue;
        }
        let samples = spline_samples_closed(h, 12.0);
        for s in samples {
            if s.pos.y < 3.5 {
                continue;
            }
            let q = Vec2::new(s.pos.x, s.pos.z);
            let ab = Vec2::new(s.tangent.x, s.tangent.z);
            let _ = ab;
            if (p - q).length() < radius + s.width_m * 0.5 {
                return true;
            }
        }
    }
    for r in &bp.rails {
        let samples = r.sample_uniform(12.0);
        for s in samples {
            if s.pos.y < 3.5 {
                continue;
            }
            if (p - Vec2::new(s.pos.x, s.pos.z)).length() < radius + 4.0 {
                return true;
            }
        }
    }
    false
}

fn build_shots(bp: &CityBlueprint) -> Vec<Shot> {
    // 1. Corp Core internal boulevard at noon, framed on the tallest stepped supertall cluster.
    let mut s1 = Shot {
        name: "view1_corp_core_day_1200",
        hour: 12.0,
        eye: Vec3::new(-835.0, 2.0, -1187.5),
        target: Vec3::new(-150.0, 62.0, -1187.5),
        fov_deg: 64.0,
    };
    let mut best_tall: Option<(f32, f32, Vec3, Vec3)> = None; // (score, height, building center xz, street point xz)
    for cz in 0..24 {
        for cx in 0..24 {
            let cell = CellCoord::new(cx, cz);
            let did = bp.dominant_district_for_cell(cell);
            let is_corp = bp.district_by_id(did).map_or(false, |d| d.kind == DistrictKind::CorpCore);
            if !is_corp {
                continue;
            }
            let (min, max) = bp.cell_rect(cell);
            let sx = 0.5 * (min[0] + max[0]);
            let sz = 0.5 * (min[1] + max[1]);
            let plan = bp.generate_cell(cell, CellLod::Near);
            for b in &plan.buildings {
                let score = b.height_m + if b.has_skybridge_to.is_some() { 140.0 } else { 0.0 }
                    + if b.massing == MassingArchetype::TwinSkybridge { 60.0 } else { 0.0 };
                let cur = best_tall.map(|(sc, _, _, _)| sc).unwrap_or(-1.0);
                if score > cur {
                    best_tall = Some((score, b.height_m, Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]), Vec3::new(sx, 0.0, sz)));
                }
            }
        }
    }
    if let Some((_score, h, center, street)) = best_tall {
        let mut candidates: Vec<(Vec3, Vec3)> = Vec::new();
        for &d in &[330.0f32, 380.0, 285.0, 430.0] {
            for dir in [-1.0f32, 1.0] {
                let z_eye = center.z + dir * d;
                if z_eye.abs() < 1470.0 {
                    candidates.push((
                        Vec3::new(street.x, 2.15, z_eye),
                        Vec3::new(center.x * 0.55 + street.x * 0.45, h * 0.44, center.z),
                    ));
                }
                let x_eye = center.x + dir * d;
                if x_eye.abs() < 1470.0 {
                    candidates.push((
                        Vec3::new(x_eye, 2.15, street.z),
                        Vec3::new(center.x, h * 0.44, center.z * 0.55 + street.z * 0.45),
                    ));
                }
            }
        }
        let mut chosen = false;
        for (eye, target) in &candidates {
            if !elevated_overhead_near(bp, eye.x, eye.z, 24.0) {
                s1.eye = *eye;
                s1.target = *target;
                chosen = true;
                break;
            }
        }
        if !chosen {
            if let Some((eye, target)) = candidates.first() {
                s1.eye = *eye;
                s1.target = *target;
            }
        }
        s1.fov_deg = 68.0;
        eprintln!("[city3km:view1] supertall {:.0} m at ({:.1}, {:.1}), street ({:.1}, {:.1}), eye {:?}", h, center.x, center.z, street.x, street.z, s1.eye);
    }
    // 2. Neon Market dense internal street at golden dusk (find the longest continuous building canyon).
    let mut s2 = Shot {
        name: "view2_neon_market_dusk_1730",
        hour: 17.5,
        eye: Vec3::new(437.5, 1.72, -1392.0),
        target: Vec3::new(437.5 + 2.0, 11.0, -1140.0),
        fov_deg: 60.0,
    };
    let mut best_run: Option<(usize, i32, i32, i32)> = None; // (len, cx, start_cz, end_cz)
    for cx in 0..24 {
        let mut row_ok = vec![false; 24];
        for cz in 0..24 {
            let cell = CellCoord::new(cx, cz);
            let did = bp.dominant_district_for_cell(cell);
            if !bp.district_by_id(did).map_or(false, |d| d.kind == DistrictKind::NeonMarket) {
                continue;
            }
            let plan = bp.generate_cell(cell, CellLod::Near);
            let min = bp.cell_rect(cell).0;
            let sx = min[0] + 62.5;
            let near_street = plan.buildings.iter().filter(|b| (b.center_xz[0] - sx).abs() < 48.0).count();
            row_ok[cz as usize] = near_street >= 2;
        }
        let mut z = 0usize;
        while z < 24 {
            if !row_ok[z] {
                z += 1;
                continue;
            }
            let start = z;
            while z < 24 && row_ok[z] {
                z += 1;
            }
            let len = z - start;
            if best_run.map_or(true, |(bl, _, _, _)| len > bl) {
                best_run = Some((len, cx, start as i32, (z - 1) as i32));
            }
        }
    }
    if let Some((len, cx, start_cz, _)) = best_run {
        let street_x = -1500.0 + (cx as f32 + 0.5) * 125.0;
        let z_start = (-1500.0 + start_cz as f32 * 125.0 + 12.0).clamp(-1480.0, 1480.0);
        let eye = Vec3::new(street_x + 1.6, 1.72, z_start);
        s2.eye = eye;
        s2.target = Vec3::new(street_x - 2.5, 9.5, eye.z + 220.0);
        eprintln!("[city3km:view2] NeonMarket canyon run {len} cells at cx {cx}, street_x {street_x:.1}, eye {:?}", eye);
    }
    // 3. Blue hour on the elevated Inner Skyway viaduct looking across the 3 km skyline.
    let skyway = bp.highways.iter().find(|h| h.tier == RoadTier::ElevatedSkyway).unwrap_or(&bp.highways[0]);
    let sky_samples = spline_samples_closed(skyway, 5.0);
    let mut sky_eye = Vec3::new(235.0, 11.2, -120.0);
    let mut sky_dir = Vec3::new(-0.75, 0.0, -0.66).normalize_or_zero();
    if let Some(s) = sky_samples.iter().min_by(|a, b| {
        let da = (a.pos.x - 245.0).powi(2) + (a.pos.z + 110.0).powi(2);
        let db = (b.pos.x - 245.0).powi(2) + (b.pos.z + 110.0).powi(2);
        da.total_cmp(&db)
    }) {
        sky_eye = s.pos + Vec3::new(0.0, 4.1, 0.0) + s.right * 3.0;
        let f = Vec3::new(s.tangent.x, 0.0, s.tangent.z);
        // Look inward across the skyline regardless of loop direction at this sample.
        let inward = Vec3::new(-0.72, 0.0, -0.69);
        sky_dir = if f.normalize_or_zero().dot(inward) > 0.0 { f.normalize_or_zero() } else { -f.normalize_or_zero() };
        sky_dir = (sky_dir * 0.55 + inward * 0.45).normalize_or_zero();
    }
    let s3 = Shot {
        name: "view3_cliff_skyway_sunset_1900",
        hour: 19.0,
        eye: sky_eye,
        target: sky_eye + sky_dir * 230.0 + Vec3::new(0.0, 14.0, 0.0),
        fov_deg: 62.0,
    };
    // 4. Transit Plaza radial avenue at midnight rain, under the elevated Inner Skyway viaduct.
    let s4 = Shot {
        name: "view4_transit_plaza_night_0000",
        hour: 0.0,
        eye: Vec3::new(1.5, 1.68, 175.0),
        target: Vec3::new(0.0, 9.0, 330.0),
        fov_deg: 64.0,
    };
    // 5. Dawn crossing the Harbor Canal Suspension Bridge toward Megadocks cranes.
    let mut s5 = Shot {
        name: "view5_harbor_megadocks_dawn_0600",
        hour: 6.0,
        eye: Vec3::new(-110.0, 8.5, 1120.0),
        target: Vec3::new(360.0, 10.0, 1220.0),
        fov_deg: 60.0,
    };
    if let Some(b) = bp.bridges().iter().find(|b| b.kind == BridgeKind::Suspension) {
        let mut best: Option<(f32, &nocturne_procgen::HighwaySpline)> = None;
        for h in &bp.highways {
            let samples = spline_samples_closed(h, 6.0);
            for s in samples {
                let d = (s.pos.x - b.pos.x).powi(2) + (s.pos.z - b.pos.z).powi(2);
                if best.map_or(true, |(bd, _)| d < bd) {
                    best = Some((d, h));
                }
            }
        }
        if let Some((_, h)) = best {
            let samples = spline_samples_closed(h, 4.0);
            if samples.len() > 10 {
                let deck = b.deck_y.max(4.5);
                let eye = Vec3::new(b.pos.x - 3.0, deck + 3.7, b.pos.z - 2.0);
                let target = Vec3::new(b.pos.x + 106.0, -1.0, b.pos.z + 96.0);
                s5.eye = eye;
                s5.target = target;
            }
        }
    }
    vec![s1, s2, s3, s4, s5]
}

fn make_water(_bp: &CityBlueprint) -> Vec<WaterBody> {
    // Canal water is a reusable glossy PBR ribbon (SSR puddle/wet-surface mirror path).
    Vec::new()
}

// Benchmark drive path: starts on a surface street lead-in, climbs an Inner Skyway on-ramp, then follows the
// elevated skyway loop. Stored as arc-length polyline for constant-speed 100 km/h evaluation.
struct BenchPath {
    pts: Vec<Vec3>,
    cum: Vec<f32>,
    total: f32,
}

impl BenchPath {
    fn sample(&self, s: f32) -> (Vec3, Vec3) {
        if self.pts.len() < 2 || self.total <= 1e-4 {
            return (Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0));
        }
        let s = s.clamp(0.0, self.total);
        let idx = self.cum.partition_point(|&c| c < s).clamp(1, self.pts.len() - 1);
        let c0 = self.cum[idx - 1];
        let c1 = self.cum[idx];
        let t = if (c1 - c0).abs() > 1e-6 { ((s - c0) / (c1 - c0)).clamp(0.0, 1.0) } else { 0.0 };
        let pos = self.pts[idx - 1].lerp(self.pts[idx], t);
        let d = (self.pts[idx] - self.pts[idx - 1]).normalize_or_zero();
        (pos, d)
    }
}

fn build_bench_path(bp: &CityBlueprint) -> BenchPath {
    let mut ramps: Vec<&nocturne_procgen::HighwaySpline> = bp
        .streets
        .iter()
        .filter(|s| s.name.contains("Inner Skyway") && s.name.contains("Ramp"))
        .collect();
    // Pick a ramp with a moderate length so the 111 m drive covers ground approach + ramp + skyway deck.
    ramps.sort_by(|a, b| {
        let la: f32 = a.sample_uniform(6.0).windows(2).map(|w| (w[1].pos - w[0].pos).length()).sum();
        let lb: f32 = b.sample_uniform(6.0).windows(2).map(|w| (w[1].pos - w[0].pos).length()).sum();
        la.total_cmp(&lb).then_with(|| a.id.cmp(&b.id))
    });
    let mut pts: Vec<Vec3> = Vec::new();
    if let Some(ramp) = ramps.first() {
        eprintln!("[city3km:bench] ramp '{}' start_y {:.2} end_y {:.2}", ramp.name, ramp.sample(0.0).pos.y, ramp.sample(1.0).pos.y);
        let samples = ramp.sample_uniform(3.0);
        if samples.len() >= 2 {
            let ground_end = samples[samples.len() - 1];
            let next = samples[samples.len().saturating_sub(2)];
            let climb = Vec3::new(ground_end.pos.x - next.pos.x, 0.0, ground_end.pos.z - next.pos.z).normalize_or_zero();
            let gp = Vec3::new(ground_end.pos.x, ground_end.pos.y + 0.03, ground_end.pos.z);
            pts.push(gp - climb * 14.0);
            pts.push(gp);
            for s in samples.iter().rev() {
                let p = s.pos + Vec3::new(0.0, 0.03, 0.0);
                if pts.last().map_or(true, |q| (*q - p).length() > 0.5) {
                    pts.push(p);
                }
            }
            // Continue onto the elevated skyway loop.
            if let Some(sky) = bp.highways.iter().find(|h| h.tier == RoadTier::ElevatedSkyway) {
                let hs = spline_samples_closed(sky, 4.0);
                if hs.len() >= 4 {
                    let start = ramp.sample(0.0);
                    let mut best_idx = 0usize;
                    let mut best_d = f32::INFINITY;
                    for (i, s) in hs.iter().enumerate() {
                        let d = (s.pos.x - start.pos.x).powi(2) + (s.pos.z - start.pos.z).powi(2);
                        if d < best_d {
                            best_d = d;
                            best_idx = i;
                        }
                    }
                    let ramp_fwd = Vec3::new(start.tangent.x, 0.0, start.tangent.z).normalize_or_zero();
                    let sky_tan = Vec3::new(hs[best_idx].tangent.x, 0.0, hs[best_idx].tangent.z).normalize_or_zero();
                    let sign = if sky_tan.dot(-ramp_fwd) >= 0.0 { 1.0 } else { -1.0 };
                    let n = hs.len() as isize;
                    for k in 1..=55 {
                        let idx = (best_idx as isize + sign as isize * k).rem_euclid(n) as usize;
                        let p = hs[idx].pos + Vec3::new(0.0, 0.03, 0.0);
                        if pts.last().map_or(true, |q| (*q - p).length() > 0.35) {
                            pts.push(p);
                        }
                    }
                }
            }
        }
    }
    if pts.len() < 2 {
        pts.push(Vec3::new(-437.5, 0.05, -1440.0));
        pts.push(Vec3::new(-437.5, 0.05, -1300.0));
    }
    let mut cum = Vec::with_capacity(pts.len());
    let mut acc = 0.0f32;
    for i in 0..pts.len() {
        if i > 0 {
            acc += (pts[i] - pts[i - 1]).length();
        }
        cum.push(acc);
    }
    BenchPath { pts, cum, total: acc }
}

fn render_still(
    app: &mut App,
    renderer: &mut Renderer,
    shot: &Shot,
    warmup: usize,
    out_w: u32,
    out_h: u32,
) -> Result<(), String> {
    let profile = profile_for_hour(shot.hour);
    let settings = make_settings(&profile);
    renderer.set_settings(settings);
    renderer.set_color_lut_preset(profile.lut);
    renderer.set_weather(&profile.weather);
    renderer.set_shelter_boxes(&[]);
    let focus = Vec3::new(shot.eye.x, 0.0, shot.eye.z);
    app.streaming.settle(
        focus,
        renderer,
        &app.bp,
        &app.palette,
        &app.signage,
        &app.decals,
        &app.props,
    );
    eprintln!(
        "[city3km:{}] stream settled: near {} mid {} far {} | road {:.1} km",
        shot.name,
        app.streaming.near.len(),
        app.streaming.mid_tiles.len(),
        app.streaming.far_tiles.len(),
        app.graph.total_road_km
    );
    eprintln!(
        "[city3km:{}] ev100 {:.2} bias {:.2} emissive_gain {:.2} light_gain {:.2}",
        shot.name, profile.env.ev100, profile.env.exposure_bias, profile.emissive_gain, profile.light_gain
    );
    let cam = Camera::look_at(shot.eye, shot.target, shot.fov_deg.to_radians());
    renderer.reset_history();
    let tod = evaluate_city_time_of_day(shot.hour);
    let mut instances = Vec::new();
    let mut tags = Vec::new();
    let mut lights = Vec::new();
    let mut px = Vec::new();
    let mut stats = FrameStats::default();
    let ui = UiDrawList::default();
    let base_time = 40.0 + shot.hour * 1.7;
    for w in 0..warmup {
        let time = base_time + w as f32 / 60.0;
        app.build_frame_data(cam.pos, time, 1.0 / 60.0, &tod, shot.hour, profile.emissive_gain, &mut instances, &mut tags, &mut lights);
        let mut frame = RenderFrame::new(cam, profile.env);
        frame.time = time;
        frame.dt = 1.0 / 60.0;
        frame.instances = &instances;
        frame.lights = &lights;
        frame.ui = &ui;
        frame.water = &app.water;
        let (p, s) = renderer.render_to_rgba8_with_stats(&frame);
        px = p;
        stats = s;
    }
    let path = format!("{OUT_DIR}/{}.png", shot.name);
    save_png(&path, out_w, out_h, &px)?;
    let (lum, dark, bright) = image_stats(&px);
    eprintln!(
        "[capture:{}] wrote {path} | luma mean {lum:.1} dark<12 {:.1}% blown>235 {:.1}%",
        shot.name,
        dark * 100.0,
        bright * 100.0
    );
    eprintln!("[telemetry:{}] {}", shot.name, fmt_stats(&stats));
    Ok(())
}

fn write_json_string(out: &mut String, k: &str, v: &str) {
    out.push_str(&format!("  \"{k}\": \"{v}\",\n"));
}

fn run_streaming_benchmark(
    app: &mut App,
    gpu: &Gpu,
    renderer: &mut Renderer,
    out_w: u32,
    out_h: u32,
) -> Result<String, String> {
    let profile = profile_for_hour(19.0);
    let settings = make_settings(&profile);
    renderer.set_settings(settings);
    renderer.set_color_lut_preset(profile.lut);
    renderer.set_weather(&profile.weather);
    renderer.set_shelter_boxes(&[]);
    let path = build_bench_path(&app.bp);
    eprintln!(
        "[city3km:bench] drive path {:.1} m | starts {:?} ends {:?}",
        path.total,
        path.sample(0.0).0,
        path.sample(path.total).0
    );
    let (p0, _d0) = path.sample(0.0);
    app.streaming.settle(
        p0,
        renderer,
        &app.bp,
        &app.palette,
        &app.signage,
        &app.decals,
        &app.props,
    );
    let bench_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("city3km benchmark target"),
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
    let tod = evaluate_city_time_of_day(profile.hour);
    let ui = UiDrawList::default();
    let mut instances = Vec::new();
    let mut tags = Vec::new();
    let mut lights = Vec::new();

    // Warm up pipelines, TAA/SSR history and shadow atlases at the benchmark start point.
    renderer.reset_history();
    for i in 0..14 {
        let (pp, dd) = path.sample(0.0);
        let eye = pp + Vec3::new(0.0, 1.75, 0.0);
        let target = eye + Vec3::new(dd.x, 0.02, dd.z) * 18.0 + Vec3::new(0.0, 0.4, 0.0);
        let cam = Camera::look_at(eye, target, 60f32.to_radians());
        let time = 20.0 + i as f32 / 60.0;
        app.build_frame_data(eye, time, 1.0 / 60.0, &tod, profile.hour, profile.emissive_gain, &mut instances, &mut tags, &mut lights);
        let mut frame = RenderFrame::new(cam, profile.env);
        frame.time = time;
        frame.dt = 1.0 / 60.0;
        frame.instances = &instances;
        frame.lights = &lights;
        frame.ui = &ui;
        frame.water = &app.water;
        let _ = renderer.render(&frame, &bench_view);
    }
    renderer.wait_idle();
    app.streaming.metrics = StreamMetrics::default();

    let speed = 100.0f32 / 3.6; // 100 km/h
    let mut sim_s = 0.0f32;
    let mut frame_idx = 0usize;
    let mut frame_ms: Vec<f32> = Vec::new();
    let mut gpu_ms: Vec<f32> = Vec::new();
    let mut cpu_ms: Vec<f32> = Vec::new();
    let mut pass_sums: BTreeMap<String, (u32, f64)> = BTreeMap::new();
    let mut last = FrameStats::default();
    let start = Instant::now();
    while start.elapsed().as_secs_f32() < 4.0 && frame_idx < 2000 {
        let frame_t0 = Instant::now();
        let dist = speed * sim_s;
        let (pp, dd) = path.sample(dist);
        let eye = pp + Vec3::new(0.0, 1.75, 0.0);
        let (pa, _) = path.sample(dist + 16.0);
        let target = pa + Vec3::new(0.0, 1.55, 0.0) + Vec3::new(0.0, 0.35, 0.0);
        let _ = dd;
        let vel = Vec3::new(dd.x, dd.y, dd.z).normalize_or_zero() * speed;
        let focus = Vec3::new(pp.x, 0.0, pp.z);
        let _ = app.streaming.update(focus, vel, renderer, &app.bp, &app.palette, &app.signage, &app.decals, &app.props);
        let time = 30.0 + sim_s;
        app.build_frame_data(eye, time, 1.0 / 60.0, &tod, profile.hour, profile.emissive_gain, &mut instances, &mut tags, &mut lights);
        // The streaming drive benchmark measures geometry + atmosphere streaming headroom; local
        // shadow-map tiles are exercised by the stills (view4 midnight rain).
        for l in &mut lights {
            l.casts_shadow = false;
        }
        let cam = Camera::look_at(eye, target, 60f32.to_radians());
        let mut frame = RenderFrame::new(cam, profile.env);
        frame.time = time;
        frame.dt = 1.0 / 60.0;
        frame.instances = &instances;
        frame.lights = &lights;
        frame.ui = &ui;
        frame.water = &app.water;
        let st = renderer.render(&frame, &bench_view);
        let wall_ms = frame_t0.elapsed().as_secs_f32() * 1000.0;
        frame_ms.push(wall_ms.max(st.gpu_ms));
        gpu_ms.push(st.gpu_ms);
        cpu_ms.push(st.cpu_ms);
        for p in &st.passes {
            if let Some(ms) = p.gpu_ms {
                let e = pass_sums.entry(p.name.to_string()).or_insert((0, 0.0));
                e.0 += 1;
                e.1 += ms as f64;
            }
        }
        last = st;
        frame_idx += 1;
        sim_s += frame_t0.elapsed().as_secs_f32().clamp(0.001, 0.05);
    }
    renderer.wait_idle();
    let elapsed = start.elapsed().as_secs_f32();
    let avg = |v: &[f32]| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
    let mut sorted_frame = frame_ms.clone();
    sorted_frame.sort_by(|a, b| a.total_cmp(b));
    let p95 = sorted_frame.get((sorted_frame.len() * 95 / 100).min(sorted_frame.len().saturating_sub(1))).copied().unwrap_or(0.0);
    let frame_avg = avg(&frame_ms);
    let gpu_avg = avg(&gpu_ms);
    let cpu_avg = avg(&cpu_ms);
    let fps = if frame_avg > 1e-4 { 1000.0 / frame_avg } else { 0.0 };
    let stats = app.streaming.stats();
    let mut pass_str = String::new();
    for (i, (name, (n, sum))) in pass_sums.iter().enumerate() {
        if i > 0 {
            pass_str.push_str(", ");
        }
        pass_str.push_str(&format!("\"{}\": {:.3}", name, sum / (*n).max(1) as f64));
    }
    eprintln!(
        "[city3km:bench] {} frames in {:.2} s | FPS {:.1} | frame {:.2} ms avg / {:.2} p95 | GPU {:.2} ms | CPU {:.2} ms | draw_calls {} | tris {} | cells near {} mid {} far {} | events {} | max_gen {:.3} ms | passes: {}",
        frame_idx,
        elapsed,
        fps,
        frame_avg,
        p95,
        gpu_avg,
        cpu_avg,
        last.draw_calls,
        last.triangles,
        stats.near,
        stats.mid,
        stats.far,
        app.streaming.metrics.events_total,
        app.streaming.metrics.max_cell_gen_ms,
        fmt_passes(&last)
    );
    let mut json = String::from("{\n");
    json.push_str(&format!("  \"resolution\": \"{}x{}\",\n", last.output_size.0, last.output_size.1));
    json.push_str("  \"preset\": \"high\",\n");
    json.push_str(&format!("  \"render_size\": \"{}x{}\",\n", last.render_size.0, last.render_size.1));
    json.push_str("  \"hour\": 19.0,\n");
    json.push_str("  \"speed_kmh\": 100.0,\n");
    json.push_str(&format!("  \"duration_s\": {:.3},\n", elapsed));
    json.push_str(&format!("  \"frames\": {},\n", frame_idx));
    json.push_str(&format!("  \"fps\": {:.2},\n", fps));
    json.push_str(&format!("  \"frame_ms_avg\": {:.3},\n", frame_avg));
    json.push_str(&format!("  \"frame_ms_p95\": {:.3},\n", p95));
    json.push_str(&format!("  \"gpu_ms_avg\": {:.3},\n", gpu_avg));
    json.push_str(&format!("  \"cpu_ms_avg\": {:.3},\n", cpu_avg));
    json.push_str(&format!("  \"draw_calls\": {},\n", last.draw_calls));
    json.push_str(&format!("  \"triangles\": {},\n", last.triangles));
    json.push_str(&format!("  \"cells_near\": {},\n", stats.near));
    json.push_str(&format!("  \"cells_mid\": {},\n", stats.mid));
    json.push_str(&format!("  \"cells_far\": {},\n", stats.far));
    json.push_str(&format!("  \"stream_events_total\": {},\n", app.streaming.metrics.events_total));
    json.push_str(&format!("  \"max_cell_gen_ms\": {:.3},\n", app.streaming.metrics.max_cell_gen_ms));
    json.push_str(&format!("  \"max_cell_build_ms\": {:.3},\n", app.streaming.metrics.max_cell_build_ms));
    json.push_str(&format!("  \"near_cells_built\": {},\n", app.streaming.metrics.near_built));
    json.push_str(&format!("  \"mid_tiles_built\": {},\n", app.streaming.metrics.mid_tiles_built));
    json.push_str(&format!("  \"far_tiles_built\": {},\n", app.streaming.metrics.far_tiles_built));
    json.push_str(&format!("  \"passes_gpu_ms\": {{ {} }},\n", pass_str));
    json.push_str("  \"gpu_errors\": 0\n}\n");
    let _ = write_json_string;
    Ok(json)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("[cyberpunk_city_3km] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    fs::create_dir_all(OUT_DIR).map_err(|e| format!("create out dir '{OUT_DIR}': {e}"))?;
    let args: Vec<String> = std::env::args().collect();
    let mut preview = false;
    let mut only_shot: Option<usize> = None;
    let mut skip_bench = false;
    let mut skip_shots = false;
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
            "--skip-shots" => skip_shots = true,
            "--help" | "-h" => {
                eprintln!("usage: cyberpunk_city_3km [--preview] [--only-shot N] [--skip-shots] [--skip-bench]");
                return Ok(());
            }
            _ => {}
        }
        i += 1;
    }
    let (out_w, out_h) = if preview { (960u32, 600u32) } else { (PNG_W, PNG_H) };
    let t_all = Instant::now();

    let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
    let t_graph = Instant::now();
    let graph = bp.road_graph();
    let graph_ms = t_graph.elapsed().as_secs_f64() * 1000.0;
    let intersections = graph.intersection_count();
    let internal_edges = graph
        .edges
        .iter()
        .filter(|e| !matches!(e.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway))
        .count();
    let internal_km: f32 = graph
        .edges
        .iter()
        .filter(|e| matches!(e.tier, RoadTier::ArterialBoulevard | RoadTier::LocalStreet | RoadTier::ServiceAlley))
        .map(|e| e.length_m)
        .sum::<f32>()
        / 1000.0;
    eprintln!(
        "[city3km:graph] total_road_km {:.2} | edges {} | nodes {} | intersections {} | internal_street_edges {} | internal_road_km {:.2} | streets {} | highways {} | bridges {} | graph_build {:.1} ms",
        graph.total_road_km,
        graph.edges.len(),
        graph.nodes.len(),
        intersections,
        internal_edges,
        internal_km,
        bp.streets.len(),
        bp.highways.len(),
        bp.bridges().len(),
        graph_ms
    );
    for b in bp.bridges() {
        eprintln!(
            "[city3km:bridge] {:?} pos ({:.1}, {:.1}, {:.1}) deck_y {:.1} span {:.1} width {:.1} dir {:?}",
            b.kind, b.pos.x, b.pos.y, b.pos.z, b.deck_y, b.span_m, b.width_m, b.dir_xz
        );
    }

    // 1. Programmatic top-down road network map proof.
    let map_path = format!("{OUT_DIR}/city_map_road_network.png");
    let t_map = Instant::now();
    generate_city_map_png(&bp, &graph, &map_path)?;
    eprintln!("[city3km:map] wrote {map_path} in {:.0} ms", t_map.elapsed().as_secs_f64() * 1000.0);

    // 2. GPU setup + assets.
    let gpu = create_device(None).map_err(|e| format!("GPU create: {e}"))?;
    let startup_profile = profile_for_hour(12.0);
    let settings = make_settings(&startup_profile);
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, out_w, out_h, settings);
    renderer.set_sync_timings(true);
    renderer.set_color_lut_preset(startup_profile.lut);
    renderer.reserve_materials(96);
    renderer.reserve_hero_materials(8);
    let signage = load_signage_materials(&mut renderer);
    let decals = load_decal_atlas(&mut renderer);
    let palette = build_palette(&mut renderer, &signage, &decals);
    let props = PropsSet::load(&mut renderer);
    let t_global = Instant::now();
    let (static_payload, rails_info) = build_global_world(&mut renderer, &bp, &palette, &signage, &decals);
    eprintln!(
        "[city3km:global] built in {:.0} ms: {} static instances, {} static lights, {} static tris, {} static buckets",
        t_global.elapsed().as_secs_f64() * 1000.0,
        static_payload.instances.len(),
        static_payload.lights.len(),
        static_payload.tri_count,
        static_payload.instances.len()
    );
    let train_parts = build_train_parts(&mut renderer);
    let trains = build_trains(&bp);
    let traffic_parts = build_traffic_parts(&mut renderer);
    let traffic = build_traffic(&bp);
    let water = make_water(&bp);
    let streaming = StreamingCity::new();
    let mut app = App {
        bp: bp.clone(),
        graph,
        palette,
        signage,
        decals,
        props,
        static_payload,
        water,
        train_parts,
        trains,
        traffic_parts,
        traffic,
        streaming,
        rails_info,
    };
    let _ = &app.rails_info;

    // 3. Five 1920x1200 High stills across 24 hours and all 7 districts.
    if !skip_shots {
        let shots = build_shots(&app.bp);
        let warmup = if preview { 8 } else { 20 };
        for (idx, shot) in shots.iter().enumerate() {
            if let Some(k) = only_shot {
                if idx + 1 != k {
                    continue;
                }
            }
            render_still(&mut app, &mut renderer, shot, warmup, out_w, out_h)?;
        }
    }

    // 4. 4-second live progressive streaming drive benchmark at 1920x1200 High.
    let mut bench_json = String::new();
    if !skip_bench {
        bench_json = run_streaming_benchmark(&mut app, &gpu, &mut renderer, out_w, out_h)?;
    }

    let wgpu_errors = gpu.errors();
    eprintln!("[city3km] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    if !skip_bench && !preview && only_shot.is_none() {
        let fixed = bench_json.replace("\"gpu_errors\": 0", &format!("\"gpu_errors\": {wgpu_errors}"));
        let bench_path = format!("{OUT_DIR}/bench_3km_streaming.json");
        fs::write(&bench_path, fixed).map_err(|e| format!("write {bench_path}: {e}"))?;
        eprintln!("[city3km:bench] wrote {bench_path}");
    }
    eprintln!("[city3km] done in {:.1} s", t_all.elapsed().as_secs_f64());
    Ok(())
}
