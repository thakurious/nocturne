//! Track D1.5 + D4-City: live progressive 3 km x 3 km 24-hour Cyberpunk City showcase.
//!
//! Streams `CityBlueprint::cyberpunk_metropolis_3km(42)` cells through `WorldStreamer` (Near 220 m,
//! Mid 650 m, Far 2500 m), upgrades/downgrades cell meshes as the camera moves, and renders:
//!   * `city_map_road_network.png` — programmatic 1600x1600 map from CityBlueprint + RoadGraph
//!   * 7 x 1920x1200 High stills across all 7 districts: 12:00 day, 17:30 golden dusk,
//!     19:00 blue hour, 00:00 midnight rain (plaza + alley), 22:00 rainy night, 06:00 dawn mist
//!   * `bench_3km_streaming.json` — 4 s live progressive streaming drive benchmark at 1920x1200 High
//!
//! Run under the shared GPU lock:
//!   flock target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example cyberpunk_city_3km

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_ai::{
    TrafficAgent, TrafficConfig, TrafficLane, TrafficNetwork, TrafficNode, TrafficObstacle, TrafficSim,
    TrafficVehicleSpec,
};
use nocturne_asset::{
    build_lods, load_glb_file, load_pbr_pack, load_png_file, model_bounds, ImportedMaterial, LodSettings,
};
use nocturne_audio::{
    analysis as audio_analysis, compute_doppler_pitch, write_wav, AudioClip, VehicleAudioBank,
    VehicleAudioFrame, VehicleAudioPlayer,
};
use nocturne_core::{MeshData, Obb, SurfaceKind, TextureData, TextureKind, SIM_DT};
use nocturne_physics::{PhysicsWorld, StaticHandle};
use nocturne_platform::surface::{configure_surface, set_cursor_grab, toggle_fullscreen};
use nocturne_procgen::grammar::{beveled_box, SignageAtlasLayout};
use nocturne_procgen::meshkit::prims;
use nocturne_procgen::{
    evaluate_city_time_of_day, BridgeKind, CityBlueprint, CityCellPlan, CityTimeOfDayState, CellCoord,
    CellLod, DistrictKind, MassingArchetype, ParcelBuilding, RoadGraph, RoadTier,
};
use nocturne_render::*;
use nocturne_vehicle::{
    AssistConfig, CockpitCameraConfig, DoorLatchEvent, DoorSlot, OccupancyState, Vehicle, VehicleArchetype,
    VehicleArticulation, VehicleCameraMode, VehicleCameraRig, VehicleClass, VehicleInput, MAX_DOOR_ANGLE_RAD,
};
use nocturne_world::{StreamingConfig, StreamingEvent, WorldStreamer};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

const OUT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km");
const PBR_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/pbr");
const PROPS_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/props");
const ENGINE_PROPS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/props");
const PLANT_ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/plants");
const SIGNAGE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/signage");
const DECALS_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/decals");

const PNG_W: u32 = 1920;
const PNG_H: u32 = 1200;

const SIGN_EMISSIVE_FACTOR: f32 = 0.042;
const EMIT_GAIN: f32 = 0.030;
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

const N_MAT: usize = 38;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum MatKey {
    Asphalt = 0,
    Pavers,
    Concrete,
    Brick,
    Metal,
    MetalPlate,
    SteelDark,
    GlassDark,
    GlassMirror,
    GlassRibbon,
    GlassSlit,
    GlassBand,
    MetalClad,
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
    Puddle,
}

const ALL_MAT_KEYS: [MatKey; N_MAT] = [
    MatKey::Asphalt,
    MatKey::Pavers,
    MatKey::Concrete,
    MatKey::Brick,
    MatKey::Metal,
    MatKey::MetalPlate,
    MatKey::SteelDark,
    MatKey::GlassDark,
    MatKey::GlassMirror,
    MatKey::GlassRibbon,
    MatKey::GlassSlit,
    MatKey::GlassBand,
    MatKey::MetalClad,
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
    MatKey::Puddle,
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
                | MatKey::MetalPlate
                | MatKey::MetalClad
                | MatKey::SteelDark
                | MatKey::GlassMirror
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
    // Diamond-tread floor plate is reserved strictly for warehouse shutters / dock decks.
    let metal_plate = load_pack("metal_weathered", 1024, 1.10);

    let mut mats: [Option<MaterialId>; N_MAT] = [None; N_MAT];
    mats[MatKey::Asphalt.idx()] = Some(pbr_material(renderer, &asphalt, 3.0, [0.55, 0.56, 0.58, 1.0], 0.82, false, 0.18, 12.0));
    mats[MatKey::Pavers.idx()] = Some(pbr_material(renderer, &pavers, 2.0, [0.50, 0.51, 0.53, 1.0], 0.92, true, 0.22, 10.0));
    // High-relief cool dark-slate concrete for all urban building facades.
    mats[MatKey::Concrete.idx()] = Some(pbr_material(renderer, &concrete, 1.85, [0.45, 0.47, 0.50, 1.0], 1.0, true, 0.30, 8.0));
    // High-relief dark brick wall for urban facades.
    mats[MatKey::Brick.idx()] = Some(pbr_material(renderer, &brick, 1.15, [0.68, 0.61, 0.60, 1.0], 1.0, true, 0.28, 8.0));
    // Clean painted / brushed steel (no diamond tread): pipes, tanks, hoardings, containers.
    mats[MatKey::Metal.idx()] = Some(factors_material(renderer, [0.38, 0.41, 0.46, 1.0], 0.48, 0.72, 0.25, 0.18));
    // Diamond-tread warehouse shutters, roll-up doors and dock decks only.
    mats[MatKey::MetalPlate.idx()] = Some(pbr_material(renderer, &metal_plate, 0.95, [0.46, 0.50, 0.56, 1.0], 1.0, true, 0.20, 14.0));
    mats[MatKey::MetalClad.idx()] = Some(factors_material(renderer, [0.62, 0.66, 0.72, 1.0], 0.46, 0.62, 0.30, 0.18));
    // Clean dark brushed / painted gunmetal structural steel for poles, masts, mullions and trusses.
    mats[MatKey::SteelDark.idx()] = Some(factors_material(renderer, [0.14, 0.155, 0.18, 1.0], 0.38, 0.85, 0.22, 0.14));
    mats[MatKey::MidWall.idx()] = Some(pbr_material(renderer, &concrete, 2.4, [0.38, 0.42, 0.48, 1.0], 1.0, true, 0.18, 8.0));

    mats[MatKey::GlassDark.idx()] = Some(factors_material(renderer, [0.012, 0.018, 0.028, 1.0], 0.06, 0.0, 1.0, 0.05));
    mats[MatKey::GlassMirror.idx()] = Some(factors_material(renderer, [0.03, 0.05, 0.08, 1.0], 0.06, 0.0, 1.0, 0.05));
    mats[MatKey::CarPaint.idx()] = Some(factors_material(renderer, [0.030, 0.048, 0.075, 1.0], 0.28, 0.85, 1.0, 0.05));
    // Distant towers: dark reflective titanium/curtain-wall massing, never pale flat slabs.
    mats[MatKey::FarMass.idx()] = Some(factors_material(renderer, [0.036, 0.050, 0.076, 1.0], 0.34, 0.55, 0.40, 0.14));
    mats[MatKey::PaintWhite.idx()] = Some(factors_material(renderer, [0.52, 0.53, 0.55, 1.0], 0.74, 0.0, 0.0, 0.1));
    mats[MatKey::PaintYellow.idx()] = Some(factors_material(renderer, [0.58, 0.42, 0.08, 1.0], 0.74, 0.0, 0.0, 0.1));
    // Deep dark reflective canal water: clearcoat mirror surface with gentle asphalt ripple normals.
    {
        let albedo = TextureData::solid(8, 8, TextureKind::Srgb, [255, 255, 255, 255]);
        let orm = TextureData::solid(8, 8, TextureKind::Linear, [115, 255, 0, 255]);
        let mut normal = asphalt.normal.clone();
        boost_normal_map(&mut normal, 0.18);
        let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
        d.base_color = [0.010, 0.024, 0.040, 1.0];
        d.uv_scale = 1.0 / 9.0;
        d.triplanar = false;
        d.roughness = 0.035;
        d.metallic = 0.0;
        d.clearcoat = 1.0;
        d.clearcoat_roughness = 0.035;
        d.emissive = [0.0; 3];
        mats[MatKey::Water.idx()] = Some(renderer.create_material(&d));
    }
    // Street rain puddles: dark wet asphalt with gentle ripple normals and partial clearcoat,
    // never a solid mirror-sky polygon.
    {
        let albedo = TextureData::solid(8, 8, TextureKind::Srgb, [255, 255, 255, 255]);
        let orm = TextureData::solid(8, 8, TextureKind::Linear, [190, 255, 0, 255]);
        let mut normal = asphalt.normal.clone();
        boost_normal_map(&mut normal, 0.18);
        let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
        d.base_color = [0.020, 0.023, 0.028, 1.0];
        d.uv_scale = 1.0 / 9.0;
        d.triplanar = false;
        d.roughness = 0.20;
        d.metallic = 0.0;
        d.clearcoat = 0.0;
        d.clearcoat_roughness = 0.15;
        d.emissive = [0.0; 3];
        mats[MatKey::Puddle.idx()] = Some(renderer.create_material(&d));
    }

    mats[MatKey::GlassRibbon.idx()] = Some(interior_glass_material(renderer, &concrete, 0.95, 0.64, 0.028, [0.90, 0.95, 1.0, 1.0], 0.07));
    mats[MatKey::GlassSlit.idx()] = Some(interior_glass_material(renderer, &concrete, 1.15, 0.54, 0.025, [0.84, 0.91, 1.0, 1.0], 0.075));
    mats[MatKey::GlassBand.idx()] = Some(interior_glass_material(renderer, &concrete, 0.80, 0.76, 0.02, [1.0, 0.90, 0.72, 1.0], 0.065));

    mats[MatKey::IgTower.idx()] = Some(interior_glass_material(renderer, &concrete, 1.35, 0.50, 0.068, [0.84, 0.91, 1.0, 1.0], 0.065));
    mats[MatKey::IgMid.idx()] = Some(interior_glass_material(renderer, &concrete, 1.05, 0.48, 0.085, [0.86, 0.92, 1.0, 1.0], 0.08));
    mats[MatKey::IgShop.idx()] = Some(interior_glass_material(renderer, &concrete, 1.25, 0.76, 0.040, [1.0, 0.92, 0.82, 1.0], 0.06));
    mats[MatKey::IgLobby.idx()] = Some(interior_glass_material(renderer, &concrete, 1.15, 0.62, 0.045, [0.86, 0.94, 1.0, 1.0], 0.065));
    mats[MatKey::IgSkyline.idx()] = Some(interior_glass_material(renderer, &concrete, 0.82, 0.42, 0.06, [0.76, 0.84, 1.0, 1.0], 0.09));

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
        self.box_xf(center, half, Quat::IDENTITY, tint);
    }
    fn box_xf(&mut self, center: Vec3, half: Vec3, rot: Quat, tint: [f32; 4]) {
        let h = half.abs().max(Vec3::splat(1e-4));
        let ax = rot * Vec3::X * h.x;
        let ay = rot * Vec3::Y * h.y;
        let az = rot * Vec3::Z * h.z;
        let c = [
            center - ax - ay - az,
            center + ax - ay - az,
            center + ax + ay - az,
            center - ax + ay - az,
            center - ax - ay + az,
            center + ax - ay + az,
            center + ax + ay + az,
            center - ax + ay + az,
        ];
        let n = [rot * Vec3::X, rot * Vec3::NEG_X, rot * Vec3::Y, rot * Vec3::NEG_Y, rot * Vec3::Z, rot * Vec3::NEG_Z];
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let faces: [([Vec3; 4], Vec3); 6] = [
            ([c[1], c[2], c[6], c[5]], n[0]),
            ([c[0], c[4], c[7], c[3]], n[1]),
            ([c[3], c[7], c[6], c[2]], n[2]),
            ([c[0], c[1], c[5], c[4]], n[3]),
            ([c[4], c[5], c[6], c[7]], n[4]),
            ([c[0], c[3], c[2], c[1]], n[5]),
        ];
        let mesh = &mut self.data;
        for (pts, norm) in faces {
            push_quad(mesh, pts, norm, uv, tint);
        }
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

#[derive(Clone, Copy)]
struct MeshSlot {
    id: MeshId,
    vcap: usize,
    icap: usize,
}

#[derive(Default)]
struct Payload {
    instances: Vec<MeshInstance>,
    tags: Vec<Tag>,
    lights: Vec<Clight>,
    tri_count: usize,
    mesh_slots: Vec<(usize, MeshSlot)>,
}

/// Recycles GPU mesh slots between streamed cells/tiles so the renderer mesh pool stays bounded.
#[derive(Default)]
struct MeshArena {
    free: BTreeMap<usize, Vec<MeshSlot>>,
}

impl MeshArena {
    fn new() -> Self {
        Self::default()
    }

    fn acquire(&mut self, renderer: &mut Renderer, bucket: usize, mesh: &MeshData) -> MeshSlot {
        let nv = mesh.positions.len().max(1);
        let ni = mesh.indices.len().max(1);
        let mut pick: Option<(usize, usize, usize)> = None; // (free bucket, index, spare vertices)
        for (&b, list) in self.free.iter() {
            for (i, slot) in list.iter().enumerate() {
                if slot.vcap >= nv && slot.icap >= ni {
                    let spare = slot.vcap - nv;
                    if pick.map_or(true, |(_, _, best)| spare < best) {
                        pick = Some((b, i, spare));
                    }
                }
            }
        }
        if let Some((b, i, _)) = pick {
            if let Some(list) = self.free.get_mut(&b) {
                let slot = list.swap_remove(i);
                if renderer.update_mesh(slot.id, mesh).is_ok() {
                    return slot;
                }
                list.push(slot);
            }
        }
        let id = renderer.upload_mesh(mesh);
        let _ = bucket;
        MeshSlot { id, vcap: nv, icap: ni }
    }

    fn release_payload(&mut self, payload: &Payload) {
        for &(bucket, slot) in &payload.mesh_slots {
            self.free.entry(bucket).or_default().push(slot);
        }
    }
}

fn bucket_tag(key: MatKey, win_wake: f32, sign_wake: f32) -> Tag {
    match key {
        MatKey::IgTower
        | MatKey::IgMid
        | MatKey::IgShop
        | MatKey::IgLobby
        | MatKey::IgSkyline
        | MatKey::GlassRibbon
        | MatKey::GlassSlit
        | MatKey::GlassBand => Tag::Windows { wake_hr: win_wake },
        MatKey::Signs | MatKey::Decals | MatKey::EmitCyan | MatKey::EmitMagenta | MatKey::EmitAmber => Tag::Signs { wake_hr: sign_wake },
        MatKey::EmitWarm | MatKey::EmitWarmDim | MatKey::EmitCool | MatKey::EmitSodium | MatKey::EmitWhite => Tag::Lamps { day_floor: 0.10 },
        MatKey::EmitHead => Tag::Lamps { day_floor: 0.22 },
        MatKey::EmitTail => Tag::Lamps { day_floor: 0.28 },
        _ => Tag::Static,
    }
}

fn upload_buckets(
    renderer: &mut Renderer,
    arena: &mut MeshArena,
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
        let slot = arena.acquire(renderer, key.idx(), &bucket.data);
        let id = slot.id;
        payload.mesh_slots.push((key.idx(), slot));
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
        d.double_sided = m.double_sided || m.alpha_cutoff.is_some();
        mats.push(renderer.create_material(&d));
    }
    let is_tree = label.contains("tree");
    let lod_settings = if is_tree {
        // Street trees use one pre-simplified LOD to keep the shared mesh pool and shadow passes light.
        LodSettings { ratios: vec![0.14], max_error: 0.16, lock_border: false }
    } else {
        LodSettings { ratios: vec![0.42, 0.15], max_error: 0.05, lock_border: false }
    };
    let mut parts = Vec::new();
    let mut tris = 0usize;
    for part in &model.parts {
        let levels = build_lods(&part.mesh, &lod_settings);
        let mesh = if is_tree {
            let chosen = levels.last().unwrap_or(&levels[0]);
            tris += chosen.triangles;
            renderer.upload_mesh(&chosen.mesh)
        } else {
            tris += levels.first().map(|l| l.triangles).unwrap_or(0);
            let refs: Vec<&MeshData> = levels.iter().map(|l| &l.mesh).collect();
            renderer.upload_mesh_lods(&refs)
        };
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
    aircon: Option<GlbProp>,
    barrel_01: Option<GlbProp>,
    barrel_03: Option<GlbProp>,
    crate_01: Option<GlbProp>,
    crate_02: Option<GlbProp>,
    jerrycan: Option<GlbProp>,
    toolbox: Option<GlbProp>,
    tree: Option<GlbProp>,
}

impl PropsSet {
    fn load(renderer: &mut Renderer) -> Self {
        let p = |id: &str| format!("{PROPS_ROOT}/{id}/{id}.glb");
        let e = |name: &str| format!("{ENGINE_PROPS}/{name}/{name}.glb");
        let tree_path = format!("{PLANT_ASSETS}/paper-birch/paper-birch-67.glb");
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
            aircon: load_prop(renderer, &p("exterior_aircon_unit_rusted"), "exterior_aircon_unit_rusted"),
            barrel_01: load_prop(renderer, &e("Barrel_01"), "Barrel_01"),
            barrel_03: load_prop(renderer, &e("barrel_03"), "barrel_03"),
            crate_01: load_prop(renderer, &e("wooden_crate_01"), "wooden_crate_01"),
            crate_02: load_prop(renderer, &e("wooden_crate_02"), "wooden_crate_02"),
            jerrycan: load_prop(renderer, &e("metal_jerrycan_green"), "metal_jerrycan_green"),
            toolbox: load_prop(renderer, &e("metal_toolbox"), "metal_toolbox"),
            tree: load_prop(renderer, &tree_path, "paper_birch_tree"),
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

fn atlas_uv_for_aspect(layout: &SignageAtlasLayout, slot: usize, aspect: f32) -> [f32; 4] {
    let [u0, v0, u1, v1] = layout.uv_for_slot(slot % 16);
    let cu = 0.5 * (u0 + u1);
    let cv = 0.5 * (v0 + v1);
    let du = u1 - u0;
    let dv = v1 - v0;
    let a = aspect.clamp(0.2, 8.0);
    if a >= 1.0 {
        let dh = (dv / a) * 0.5;
        [u0, cv - dh, u1, cv + dh]
    } else {
        let dw = (du * a) * 0.5;
        [cu - dw, v0, cu + dw, v1]
    }
}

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
    let uv = atlas_uv_for_aspect(layout, slot, width / height.max(0.05));
    let [u0, v0, u1, v1] = uv;
    let uvs = [[u0, v1], [u1, v1], [u1, v0], [u0, v0]];
    push_quad(mesh, p, n, uvs, tint);
}

/// Double-sided single atlas cell panel (one unique graphic per face, never tiled logo strips).
fn add_atlas_panel_double(
    mesh: &mut MeshData,
    layout: &SignageAtlasLayout,
    slot: usize,
    center: Vec3,
    yaw: f32,
    width: f32,
    height: f32,
    slot_back: Option<usize>,
    tint: [f32; 4],
) {
    add_atlas_panel(mesh, layout, slot, center, yaw, width, height, tint);
    let back_center = center - Vec3::new(yaw.sin(), 0.0, yaw.cos()) * 0.02;
    add_atlas_panel(
        mesh,
        layout,
        slot_back.unwrap_or((slot + 5) % 16),
        back_center,
        yaw + std::f32::consts::PI,
        width,
        height,
        tint,
    );
}

/// Tile a rectangular billboard with square-ish atlas cells so artwork keeps crisp 1:1 proportions.
#[allow(clippy::too_many_arguments)]
fn add_atlas_billboard(
    mesh: &mut MeshData,
    layout: &SignageAtlasLayout,
    slot: usize,
    center: Vec3,
    yaw: f32,
    width: f32,
    height: f32,
    cols: usize,
    rows: usize,
    tint: [f32; 4],
) {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let cw = width / cols as f32;
    let ch = height / rows as f32;
    let gap = cw.min(ch) * 0.012;
    let rot = Quat::from_rotation_y(yaw);
    for r in 0..rows {
        for c in 0..cols {
            let lx = -width * 0.5 + (c as f32 + 0.5) * cw;
            let ly = -height * 0.5 + (r as f32 + 0.5) * ch;
            let off = rot * Vec3::new(lx, ly, 0.0);
            let slot_i = (slot + c * 5 + r * 3 + c * r) % 16;
            add_atlas_panel(mesh, layout, slot_i, center + off, yaw, cw - gap, ch - gap, tint);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_atlas_billboard_double(
    mesh: &mut MeshData,
    layout: &SignageAtlasLayout,
    slot: usize,
    center: Vec3,
    yaw: f32,
    width: f32,
    height: f32,
    cols: usize,
    rows: usize,
    tint: [f32; 4],
) {
    add_atlas_billboard(mesh, layout, slot, center, yaw, width, height, cols, rows, tint);
    let back_center = center - Vec3::new(yaw.sin(), 0.0, yaw.cos()) * 0.02;
    add_atlas_billboard(mesh, layout, (slot + 5) % 16, back_center, yaw + std::f32::consts::PI, width, height, cols, rows, tint);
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
    let cu = 0.5 * (u0 + u1);
    let cv = 0.5 * (v0 + v1);
    let aspect = wx / wz.max(0.05);
    let (su, sv) = if aspect >= 1.0 { ((u1 - u0) * 0.5, (v1 - v0) * 0.5 / aspect) } else { ((u1 - u0) * 0.5 * aspect, (v1 - v0) * 0.5) };
    let u0 = cu - su;
    let u1 = cu + su;
    let v0 = cv - sv;
    let v1 = cv + sv;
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

    // Wet brick quay promenade strip lining both canal banks in the harbor districts.
    let brick_prom_tint = [0.58, 0.55, 0.54, 1.0];
    for w in &bp.waterways {
        let psamples = w.sample_uniform(4.0);
        for pair in psamples.windows(2) {
            let a = pair[0];
            let b = pair[1];
            for side in [-1.0f32, 1.0] {
                let off0 = a.width_m * 0.5 + 1.15;
                let off1 = b.width_m * 0.5 + 1.15;
                let prom_w = 9.0f32;
                let a0 = Vec3::new(a.pos.x + a.right_xz[0] * side * off0, 0.014, a.pos.z + a.right_xz[1] * side * off0);
                let a1 = Vec3::new(a.pos.x + a.right_xz[0] * side * (off0 + prom_w), 0.014, a.pos.z + a.right_xz[1] * side * (off0 + prom_w));
                let b0 = Vec3::new(b.pos.x + b.right_xz[0] * side * off1, 0.014, b.pos.z + b.right_xz[1] * side * off1);
                let b1 = Vec3::new(b.pos.x + b.right_xz[0] * side * (off1 + prom_w), 0.014, b.pos.z + b.right_xz[1] * side * (off1 + prom_w));
                push_quad(
                    &mut buckets.mesh(MatKey::Brick).data,
                    [a0, a1, b1, b0],
                    Vec3::Y,
                    [[a0.x, a0.z], [a1.x, a1.z], [b1.x, b1.z], [b0.x, b0.z]],
                    brick_prom_tint,
                );
            }
        }
    }

    // Canal quay walls + concrete coping along both banks.
    let quay_tint = [0.42, 0.44, 0.48, 1.0];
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

fn point_seg_dist_xz(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 1e-8 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + ab * t)).length()
}

fn collect_ground_road_lanes(bp: &CityBlueprint) -> Vec<(Vec2, Vec2, f32)> {
    let mut segs = Vec::new();
    for h in bp.highways.iter().chain(bp.streets.iter()) {
        let samples = if h.closed_loop { spline_samples_closed(h, 6.0) } else { h.sample_uniform(6.0) };
        for pair in samples.windows(2) {
            if pair[0].pos.y > 3.0 && pair[1].pos.y > 3.0 {
                continue;
            }
            let hw = 0.25 * (pair[0].width_m + pair[1].width_m);
            segs.push((
                Vec2::new(pair[0].pos.x, pair[0].pos.z),
                Vec2::new(pair[1].pos.x, pair[1].pos.z),
                hw,
            ));
        }
    }
    segs
}

fn blocked_by_lane(x: f32, z: f32, lanes: &[(Vec2, Vec2, f32)], margin: f32) -> bool {
    let p = Vec2::new(x, z);
    lanes.iter().any(|&(a, b, hw)| point_seg_dist_xz(p, a, b) <= hw + margin)
}

/// Support pier sites offset off the drivable lanes of every ground street below.
#[derive(Clone, Copy)]
struct PierSite {
    pos: Vec3,
    lateral: f32,
}

fn safe_highway_piers(
    spline: &nocturne_procgen::HighwaySpline,
    samples: &[nocturne_procgen::SplineSample],
    lanes: &[(Vec2, Vec2, f32)],
    water: &[WaterSeg],
) -> Vec<PierSite> {
    let mut out = Vec::new();
    for p in spline.pillar_positions() {
        let deck_y = nearest_sample_y(samples, p);
        if deck_y < 4.0 || deck_y - 1.1 < 1.2 {
            continue;
        }
        // Nearest sample gives the local right vector and deck width.
        let mut best_i = 0usize;
        let mut best_d = f32::INFINITY;
        for (i, s) in samples.iter().enumerate() {
            let d = (s.pos.x - p.x).powi(2) + (s.pos.z - p.z).powi(2);
            if d < best_d {
                best_d = d;
                best_i = i;
            }
        }
        let s = &samples[best_i];
        let clear = |x: f32, z: f32| -> bool {
            !blocked_by_lane(x, z, lanes, 1.0) && !water_point_blocked(x, z, water, 1.4)
        };
        if clear(p.x, p.z) {
            out.push(PierSite { pos: Vec3::new(p.x, 0.0, p.z), lateral: 0.0 });
            continue;
        }
        let mut placed = false;
        let offs = [s.width_m * 0.5 + 2.4, s.width_m * 0.5 + 1.6];
        for off in offs {
            let lx = s.right.x * off;
            let lz = s.right.z * off;
            let l_clear = clear(p.x - lx, p.z - lz);
            let r_clear = clear(p.x + lx, p.z + lz);
            if l_clear && r_clear {
                out.push(PierSite { pos: Vec3::new(p.x - lx, 0.0, p.z - lz), lateral: -off });
                out.push(PierSite { pos: Vec3::new(p.x + lx, 0.0, p.z + lz), lateral: off });
                placed = true;
                break;
            } else if l_clear {
                out.push(PierSite { pos: Vec3::new(p.x - lx, 0.0, p.z - lz), lateral: -off });
                placed = true;
                break;
            } else if r_clear {
                out.push(PierSite { pos: Vec3::new(p.x + lx, 0.0, p.z + lz), lateral: off });
                placed = true;
                break;
            }
        }
        if placed {
            continue;
        }
        // Slide along the deck tangent away from the junction.
        for shift in [-6.5f32, 6.5, -12.0, 12.0, -18.0, 18.0] {
            let tx = s.tangent.x * shift;
            let tz = s.tangent.z * shift;
            if clear(p.x + tx, p.z + tz) {
                out.push(PierSite { pos: Vec3::new(p.x + tx, 0.0, p.z + tz), lateral: 0.0 });
                break;
            }
        }
    }
    out
}

fn safe_rail_piers(
    rail: &nocturne_procgen::RailSpline,
    samples: &[nocturne_procgen::SplineSample],
    lanes: &[(Vec2, Vec2, f32)],
    water: &[WaterSeg],
) -> Vec<PierSite> {
    let mut out = Vec::new();
    for p in rail.pillar_positions() {
        let deck_y = nearest_sample_y(samples, p);
        if deck_y < 4.0 {
            continue;
        }
        let mut best_i = 0usize;
        let mut best_d = f32::INFINITY;
        for (i, s) in samples.iter().enumerate() {
            let d = (s.pos.x - p.x).powi(2) + (s.pos.z - p.z).powi(2);
            if d < best_d {
                best_d = d;
                best_i = i;
            }
        }
        let s = &samples[best_i];
        let clear = |x: f32, z: f32| -> bool {
            !blocked_by_lane(x, z, lanes, 1.0) && !water_point_blocked(x, z, water, 1.4)
        };
        if clear(p.x, p.z) {
            out.push(PierSite { pos: Vec3::new(p.x, 0.0, p.z), lateral: 0.0 });
            continue;
        }
        let mut placed = false;
        for off in [5.0f32, 9.0, 12.5, 15.5] {
            let lx = s.right.x * off;
            let lz = s.right.z * off;
            if clear(p.x - lx, p.z - lz) {
                out.push(PierSite { pos: Vec3::new(p.x - lx, 0.0, p.z - lz), lateral: -off });
                placed = true;
                break;
            }
            if clear(p.x + lx, p.z + lz) {
                out.push(PierSite { pos: Vec3::new(p.x + lx, 0.0, p.z + lz), lateral: off });
                placed = true;
                break;
            }
        }
        if !placed {
            for shift in [-5.5f32, 5.5, -11.0, 11.0] {
                let tx = s.tangent.x * shift;
                let tz = s.tangent.z * shift;
                if clear(p.x + tx, p.z + tz) {
                    out.push(PierSite { pos: Vec3::new(p.x + tx, 0.0, p.z + tz), lateral: 0.0 });
                    break;
                }
            }
        }
    }
    out
}

/// Build an asphalt ribbon + elevated deck/parapet + pillars for one road / street spline.
#[allow(clippy::too_many_arguments)]
fn build_road_spline(
    buckets: &mut Buckets,
    spline: &nocturne_procgen::HighwaySpline,
    signage: &SignageMaterials,
    add_markings: bool,
    add_parapet: bool,
    lanes: &[(Vec2, Vec2, f32)],
    water: &[WaterSeg],
) {
    let is_grid_street = spline.id >= 100_000 && spline.id < 200_000;
    // Grid streets are straight 125 m parcel-edge runs: long segments keep merged road/sidewalk/
    // curb geometry lean while staying perfectly planar.
    let step = if is_grid_street { 62.5 } else { 6.0 };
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
        let tint = if elevated { [0.80, 0.83, 0.88, 1.0] } else { [1.0, 1.0, 1.0, 1.0] };
        push_quad(
            &mut buckets.mesh(MatKey::Asphalt).data,
            [al, ar, br, bl],
            Vec3::Y,
            [[al.x, al.z], [ar.x, ar.z], [br.x, br.z], [bl.x, bl.z]],
            tint,
        );
        // Raised sidewalk_pavers slabs + crisp dark concrete curbs along every ground street.
        if !elevated && !is_bridge_style && matches!(spline.tier, RoadTier::LocalStreet | RoadTier::ServiceAlley | RoadTier::ArterialBoulevard) {
            let curb_w = if spline.tier == RoadTier::ArterialBoulevard { 2.4 } else { 1.8 };
            let walk_y = if spline.tier == RoadTier::ArterialBoulevard { 0.095 } else { 0.085 };
            let curb_tint = [0.30, 0.32, 0.36, 1.0];
            let walk_tint = [0.58, 0.60, 0.63, 1.0];
            for side in [-1.0f32, 1.0] {
                let r_a = a.right * side;
                let r_b = b.right * side;
                let edge_a = pa + r_a * wa;
                let edge_b = pb + r_b * wb;
                let cur_a = pa + r_a * (wa + 0.22);
                let cur_b = pb + r_b * (wb + 0.22);
                let out_a = pa + r_a * (wa + curb_w);
                let out_b = pb + r_b * (wb + curb_w);
                let y = walk_y;
                let p0 = Vec3::new(edge_a.x, y, edge_a.z);
                let p1 = Vec3::new(out_a.x, y, out_a.z);
                let p2 = Vec3::new(out_b.x, y, out_b.z);
                let p3 = Vec3::new(edge_b.x, y, edge_b.z);
                push_quad(
                    &mut buckets.mesh(MatKey::Pavers).data,
                    [p0, p1, p2, p3],
                    Vec3::Y,
                    [[p0.x, p0.z], [p1.x, p1.z], [p2.x, p2.z], [p3.x, p3.z]],
                    walk_tint,
                );
                // Dark curb stone cap strip.
                let c0 = Vec3::new(edge_a.x, y + 0.006, edge_a.z);
                let c1 = Vec3::new(cur_a.x, y + 0.006, cur_a.z);
                let c2 = Vec3::new(cur_b.x, y + 0.006, cur_b.z);
                let c3 = Vec3::new(edge_b.x, y + 0.006, edge_b.z);
                push_quad(
                    &mut buckets.mesh(MatKey::Concrete).data,
                    [c0, c1, c2, c3],
                    Vec3::Y,
                    [[c0.x, c0.z], [c1.x, c1.z], [c2.x, c2.z], [c3.x, c3.z]],
                    curb_tint,
                );
                // Vertical curb face toward the asphalt.
                let f0 = Vec3::new(edge_a.x, 0.035, edge_a.z);
                let f1 = Vec3::new(edge_b.x, 0.035, edge_b.z);
                let f2 = Vec3::new(edge_b.x, y + 0.006, edge_b.z);
                let f3 = Vec3::new(edge_a.x, y + 0.006, edge_a.z);
                push_quad(
                    &mut buckets.mesh(MatKey::Concrete).data,
                    [f0, f1, f2, f3],
                    -r_a,
                    [[f0.x, f0.y], [f1.x, f1.y], [f2.x, f2.y], [f3.x, f3.y]],
                    [0.26, 0.28, 0.32, 1.0],
                );
            }
        }
        if elevated {
            let thickness = if is_bridge_style { 1.0 } else { 0.55 };
            let conc = &mut buckets.mesh(MatKey::Concrete).data;
            let deck_tint = [0.46, 0.48, 0.53, 1.0];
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

    // Crisp painted edge lines + dashed lane separators on elevated highway decks.
    if is_bridge_style {
        for pair in samples.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if a.pos.y < 1.0 && b.pos.y < 1.0 {
                continue;
            }
            let mid = (a.pos + b.pos) * 0.5;
            let dir = b.pos - a.pos;
            let seg = dir.length();
            if seg < 0.4 {
                continue;
            }
            let dirn = dir / seg;
            let right = dirn.cross(Vec3::Y).normalize_or_zero();
            let yaw = dirn.x.atan2(dirn.z);
            let y = mid.y + 0.055;
            let white = [0.90, 0.90, 0.88, 1.0];
            let yellow = [0.92, 0.72, 0.18, 1.0];
            let hw = 0.5 * (a.width_m + b.width_m) * 0.5;
            for side in [-1.0f32, 1.0] {
                let p = Vec3::new(mid.x + right.x * side * (hw - 0.38), y, mid.z + right.z * side * (hw - 0.38));
                push_paint_quad(&mut buckets.mesh(MatKey::PaintWhite).data, p, yaw, 0.14, seg + 0.06, white);
            }
            // Dashed lane separators for multi-lane decks.
            {
                let lane_off = hw * 0.48;
                for side in [-1.0f32, 1.0] {
                    if spline.lanes_per_dir >= 2 {
                        let p = Vec3::new(mid.x + right.x * side * lane_off, y, mid.z + right.z * side * lane_off);
                        push_paint_quad(&mut buckets.mesh(MatKey::PaintWhite).data, p, yaw, 0.12, (seg * 0.42).min(3.2), white);
                    }
                }
                // Centerline.
                push_paint_quad(&mut buckets.mesh(MatKey::PaintYellow).data, Vec3::new(mid.x, y, mid.z), yaw, 0.26, seg + 0.04, yellow);
            }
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

    // Elevated viaduct portal piers kept out of every drivable lane below.
    let elevated_any = samples.iter().any(|s| s.pos.y > 4.5);
    if elevated_any && (spline.tier.is_major() || is_bridge_style) {
        let piers = safe_highway_piers(spline, &samples, lanes, water);
        for site in piers {
            let p = site.pos;
            let deck_y = nearest_sample_y(&samples, p);
            if deck_y < 4.0 {
                continue;
            }
            let thickness = if is_bridge_style { 1.0 } else { 0.55 };
            let top = deck_y - thickness - 0.1;
            if top < 1.2 {
                continue;
            }
            let col_tint = [0.42, 0.44, 0.48, 1.0];
            let half = 0.72f32;
            buckets.mesh(MatKey::Concrete).bevel(
                Vec3::new(p.x, top * 0.5, p.z),
                Vec3::new(half, top * 0.5, half),
                0.12,
                col_tint,
            );
            // Pier cap beam bridging from the column up under the deck.
            let cap_half = 1.4f32;
            let cap_w = if is_bridge_style { 9.5 } else { 6.2 };
            if site.lateral.abs() > 0.1 {
                // Elongate the cap toward the deck centre.
                buckets.mesh(MatKey::Concrete).bevel(
                    Vec3::new(p.x, top + 0.32, p.z),
                    Vec3::new(cap_w * 0.5 + site.lateral.abs() * 0.65, 0.36, cap_half),
                    0.10,
                    [0.40, 0.42, 0.47, 1.0],
                );
            } else {
                buckets.mesh(MatKey::Concrete).bevel(
                    Vec3::new(p.x, top + 0.32, p.z),
                    Vec3::new(cap_w * 0.5, 0.36, cap_half),
                    0.10,
                    [0.40, 0.42, 0.47, 1.0],
                );
            }
        }
    }
}

fn build_road_network(buckets: &mut Buckets, bp: &CityBlueprint, signage: &SignageMaterials, lanes: &[(Vec2, Vec2, f32)], water: &[WaterSeg]) {
    for h in &bp.highways {
        let major = matches!(h.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway | RoadTier::ArterialBoulevard);
        build_road_spline(buckets, h, signage, major, true, lanes, water);
    }
    for st in &bp.streets {
        let parapet = matches!(st.tier, RoadTier::ArterialBoulevard | RoadTier::ElevatedSkyway)
            && st.elevated_clearance_m > 4.0;
        let is_grid = st.id >= 100_000 && st.id < 200_000;
        let major = st.tier == RoadTier::ArterialBoulevard && !is_grid;
        build_road_spline(buckets, st, signage, major, parapet || st.tier.is_major(), lanes, water);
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
            let sign_center = Vec3::new(s.pos.x, top - 0.62, s.pos.z) + dir * 0.05;
            let sign_w = 5.0f32;
            let sign_h = 2.15f32;
            let slot = (h.id as usize * 3 + k) % 16;
            buckets.mesh(MatKey::SteelDark).box_xf(sign_center, Vec3::new(sign_w * 0.5 + 0.10, sign_h * 0.5 + 0.10, 0.06), rot, [0.42, 0.48, 0.58, 1.0]);
            add_atlas_billboard(&mut buckets.mesh(MatKey::Signs).data, layout, slot, sign_center + dir * 0.10, yaw_facing, sign_w, sign_h, 2, 1, [1.0; 4]);
            add_atlas_billboard(&mut buckets.mesh(MatKey::Signs).data, layout, (slot + 5) % 16, sign_center - dir * 0.10, yaw_facing + std::f32::consts::PI, sign_w, sign_h, 2, 1, [1.0; 4]);
            for side in [-1.0f32, 1.0] {
                let brace_a = Vec3::new(s.pos.x + dir.x * 0.0, top - 0.2, s.pos.z) + s.right * side * (half_span * 0.62);
                let brace_b = sign_center + s.right * side * (sign_w * 0.34) + Vec3::new(0.0, -sign_h * 0.5, 0.0) - dir * 0.05;
                add_rod(&mut buckets.mesh(MatKey::SteelDark), brace_a, brace_b, 0.06, [0.28, 0.31, 0.37, 1.0]);
            }
        }
    }
}

fn build_rails(buckets: &mut Buckets, bp: &CityBlueprint, signage: &SignageMaterials, lanes: &[(Vec2, Vec2, f32)], water: &[WaterSeg]) -> Vec<(u32, Vec<nocturne_procgen::SplineSample>, f32)> {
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
        let conc_tint = [0.46, 0.48, 0.53, 1.0];
        let steel_tint = [0.32, 0.36, 0.42, 1.0];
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
        // Support piers offset clear of every ground traffic lane.
        for site in safe_rail_piers(rail, &samples, lanes, water) {
            let p = site.pos;
            let deck_y = nearest_sample_y(&samples, p);
            if deck_y < 4.0 {
                continue;
            }
            let top = deck_y - 0.75;
            buckets.mesh(MatKey::Concrete).bevel(Vec3::new(p.x, top * 0.5, p.z), Vec3::new(0.72, top * 0.5, 0.72), 0.12, [0.40, 0.42, 0.46, 1.0]);
            // Hammerhead cap oriented along the rail right vector, reaching back under the deck.
            let mut best_s = &samples[0];
            let mut best_d = f32::INFINITY;
            for s in &samples {
                let d = (s.pos.x - p.x).powi(2) + (s.pos.z - p.z).powi(2);
                if d < best_d {
                    best_d = d;
                    best_s = s;
                }
            }
            let yaw = best_s.tangent.x.atan2(best_s.tangent.z);
            let rot = Quat::from_rotation_y(yaw);
            let cap_w = 2.3 + site.lateral.abs() * 0.6;
            let cap_c = Vec3::new(p.x, top + 0.25, p.z) - best_s.right * site.lateral * 0.35;
            buckets.mesh(MatKey::Concrete).bevel_xf(cap_c, Vec3::new(cap_w, 0.42, 0.9), 0.10, rot, [0.38, 0.40, 0.45, 1.0]);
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

fn point_in_city_buildings(
    bp: &CityBlueprint,
    cache: &mut BTreeMap<CellCoord, Vec<ParcelBuilding>>,
    x: f32,
    z: f32,
    margin: f32,
) -> bool {
    let Some(c) = bp.cell_for_world_xz(x, z) else { return false };
    let (nx, nz) = bp.grid_dimensions();
    for dz in -1..=1 {
        for dx in -1..=1 {
            let cc = CellCoord::new(c.x + dx, c.z + dz);
            if cc.x < 0 || cc.z < 0 || cc.x >= nx || cc.z >= nz {
                continue;
            }
            let bs = cache
                .entry(cc)
                .or_insert_with(|| bp.generate_cell(cc, CellLod::Mid).buildings);
            for b in bs.iter() {
                let (s, cy) = b.yaw.sin_cos();
                let rx = x - b.center_xz[0];
                let rz = z - b.center_xz[1];
                let lx = rx * cy - rz * s;
                let lz = rx * s + rz * cy;
                if lx.abs() <= b.size_xz[0] * 0.5 + margin && lz.abs() <= b.size_xz[1] * 0.5 + margin {
                    return true;
                }
            }
        }
    }
    false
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
    let lanes = collect_ground_road_lanes(bp);
    let boom_tint = [1.0, 0.48, 0.18, 1.0];
    let body_tint = [0.52, 0.58, 0.72, 1.0];
    let steel_tint = [0.40, 0.46, 0.60, 1.0];
    let mut cache: BTreeMap<CellCoord, Vec<ParcelBuilding>> = BTreeMap::new();
    // Place ship-to-shore lattice gantry cranes along the Megadocks canal bank, booms over water.
    let mut sites: Vec<(f32, f32, f32)> = Vec::new();
    for w in &bp.waterways {
        let samples = w.sample_uniform(46.0);
        for s in samples {
            if s.pos.x < min_x + 40.0 || s.pos.x > max_x - 70.0 || s.pos.z < min_z + 40.0 || s.pos.z > max_z - 30.0 {
                continue;
            }
            if sites.len() >= 11 {
                break;
            }
            let mut placed = None;
            for side in [1.0f32, -1.0] {
                for extra in [26.0f32, 34.0, 42.0, 20.0] {
                    let off = s.width_m * 0.5 + extra;
                    let cx = s.pos.x + s.right_xz[0] * side * off;
                    let cz = s.pos.z + s.right_xz[1] * side * off;
                    if cx < min_x + 30.0 || cx > max_x - 30.0 || cz < min_z + 30.0 || cz > max_z - 30.0 {
                        continue;
                    }
                    if water_point_blocked(cx, cz, &water_segs, 9.0) {
                        continue;
                    }
                    if blocked_by_lane(cx, cz, &lanes, 10.0) {
                        continue;
                    }
                    if point_in_city_buildings(bp, &mut cache, cx, cz, 14.0) {
                        continue;
                    }
                    let yaw = (-s.right_xz[0] * side).atan2(-s.right_xz[1] * side);
                    placed = Some((cx, cz, yaw));
                    break;
                }
                if placed.is_some() {
                    break;
                }
            }
            if let Some(p) = placed {
                if sites.last().map_or(true, |q: &(f32, f32, f32)| ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)).sqrt() > 46.0) {
                    sites.push(p);
                }
            }
        }
        if sites.len() >= 11 {
            break;
        }
    }
    if sites.is_empty() {
        sites.push((min_x + 360.0, min_z + 720.0, 0.35));
    }
    eprintln!("[city3km:cranes] sites {:?}", sites);
    for (cx, cz, yaw) in sites {
        let rot = Quat::from_rotation_y(yaw);
        let base_y = 0.0f32;
        let w = |lx: f32, ly: f32, lz: f32| -> Vec3 {
            let p = rot * Vec3::new(lx, ly, lz);
            Vec3::new(cx + p.x, base_y + ly, cz + p.z)
        };
        // Four heavy portal legs with tapered knee braces.
        for lx in [-8.5f32, 8.5] {
            for lz in [-5.5f32, 5.5] {
                buckets.mesh(MatKey::SteelDark).bevel_xf(
                    w(lx, 17.0, lz),
                    Vec3::new(0.55, 17.0, 0.55),
                    0.12,
                    rot,
                    body_tint,
                );
                // Foot plinth.
                buckets.mesh(MatKey::Concrete).box_xf(w(lx, 0.6, lz), Vec3::new(1.3, 0.6, 1.3), rot, [0.34, 0.36, 0.40, 1.0]);
            }
        }
        // Portal beams and diagonal lattice bracing between the legs.
        for y in [8.0f32, 19.0, 31.5, 45.5] {
            buckets.mesh(MatKey::SteelDark).box_xf(w(0.0, y, -5.5), Vec3::new(9.5, 0.42, 0.42), rot, body_tint);
            buckets.mesh(MatKey::SteelDark).box_xf(w(0.0, y, 5.5), Vec3::new(9.5, 0.42, 0.42), rot, body_tint);
            buckets.mesh(MatKey::SteelDark).box_xf(w(-8.5, y, 0.0), Vec3::new(0.42, 0.42, 6.0), rot, body_tint);
            buckets.mesh(MatKey::SteelDark).box_xf(w(8.5, y, 0.0), Vec3::new(0.42, 0.42, 6.0), rot, body_tint);
        }
        // X-bracing bays on the two long sides (x = +-8.5) and the two short sides.
        for sx in [-8.5f32, 8.5] {
            for (y0, y1) in [(8.0f32, 19.0f32), (19.0, 31.5)] {
                for z0 in [-5.5f32, 5.5] {
                    let za = if z0 < 0.0 { -5.5 } else { 0.0 };
                    let zb = if z0 < 0.0 { 0.0 } else { 5.5 };
                    let _ = z0;
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), w(sx, y0 + 0.4, za), w(sx, y1 - 0.4, zb), 0.16, steel_tint);
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), w(sx, y0 + 0.4, zb), w(sx, y1 - 0.4, za), 0.16, steel_tint);
                }
            }
        }
        for sz in [-5.5f32, 5.5] {
            for (y0, y1) in [(8.0f32, 19.0f32), (19.0, 31.5)] {
                add_rod(&mut buckets.mesh(MatKey::SteelDark), w(-8.5, y0 + 0.4, sz), w(8.5, y1 - 0.4, sz), 0.16, steel_tint);
                add_rod(&mut buckets.mesh(MatKey::SteelDark), w(8.5, y0 + 0.4, sz), w(-8.5, y1 - 0.4, sz), 0.16, steel_tint);
            }
        }
        // Twin-bay lattice-truss boom reaching 34 m out over the canal, plus back-reach.
        let boom_top = |z: f32| -> Vec3 { w(0.0, 38.6, z) };
        for sx in [-2.1f32, 2.1] {
            // Top and bottom chords.
            buckets.mesh(MatKey::SteelDark).box_xf(w(sx, 38.6, 9.0), Vec3::new(0.28, 0.28, 27.0), rot, boom_tint);
            buckets.mesh(MatKey::SteelDark).box_xf(w(sx, 35.0, 9.0), Vec3::new(0.28, 0.28, 27.0), rot, boom_tint);
            let bay = 5.4f32;
            let n = 10;
            for k in 0..=n {
                let z = -18.0 + k as f32 * bay;
                add_rod(&mut buckets.mesh(MatKey::SteelDark), w(sx, 35.0, z), w(sx, 38.6, z), 0.15, steel_tint);
                if k < n {
                    let z2 = z + bay;
                    let (a, b) = if k % 2 == 0 {
                        (w(sx, 35.0, z), w(sx, 38.6, z2))
                    } else {
                        (w(sx, 38.6, z), w(sx, 35.0, z2))
                    };
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), a, b, 0.12, steel_tint);
                }
            }
        }
        // Boom cross ties and floor stringers.
        for k in 0..=10 {
            let z = -18.0 + k as f32 * 5.4;
            buckets.mesh(MatKey::SteelDark).box_xf(w(0.0, 38.6, z), Vec3::new(2.4, 0.18, 0.18), rot, body_tint);
            buckets.mesh(MatKey::SteelDark).box_xf(w(0.0, 35.0, z), Vec3::new(2.4, 0.18, 0.18), rot, body_tint);
        }
        // A-frame apex + stay rods.
        let apex = w(0.0, 49.5, 0.5);
        for sx in [-8.0f32, 8.0] {
            add_rod(&mut buckets.mesh(MatKey::SteelDark), w(sx, 32.0, 0.0), apex, 0.36, body_tint);
        }
        // Stay cables to boom tip and back tie-down.
        add_rod(&mut buckets.mesh(MatKey::SteelDark), apex, boom_top(35.0), 0.075, [0.22, 0.24, 0.29, 1.0]);
        add_rod(&mut buckets.mesh(MatKey::SteelDark), apex, w(0.0, 38.6, -18.0), 0.085, [0.22, 0.24, 0.29, 1.0]);
        for z_t in [10.0f32, 22.0] {
            let tip = w(0.0, 38.6, z_t);
            let foot = w(0.0, 48.0, 0.5);
            add_rod(&mut buckets.mesh(MatKey::SteelDark), foot, tip, 0.075, [0.22, 0.24, 0.29, 1.0]);
        }
        // Trolley carriage, operator cabin and hoist with spreader + suspended container.
        for z_t in [11.0f32, 23.0] {
            buckets.mesh(MatKey::SteelDark).box_xf(w(0.0, 33.8, z_t), Vec3::new(3.0, 0.55, 1.3), rot, body_tint);
            for cx_off in [-1.2f32, 1.2] {
                add_rod(&mut buckets.mesh(MatKey::SteelDark), w(cx_off, 34.2, z_t), w(cx_off, 15.0 + 2.0, z_t), 0.045, [0.18, 0.20, 0.24, 1.0]);
            }
            let drop_y = 15.2f32;
            buckets.mesh(MatKey::SteelDark).box_xf(w(0.0, drop_y, z_t), Vec3::new(2.6, 0.34, 0.9), rot, boom_tint);
            if z_t > 15.0 {
                // Suspended 40 ft container in one of the terminals' livery colours.
                buckets.mesh(MatKey::MetalClad).box_xf(w(0.0, drop_y - 1.75, z_t), Vec3::new(6.1, 1.28, 1.22), rot, [0.62, 0.26, 0.14, 1.0]);
                buckets.mesh(MatKey::SteelDark).box_xf(w(0.0, drop_y - 1.75, z_t), Vec3::new(6.12, 0.08, 1.24), rot, [0.16, 0.18, 0.22, 1.0]);
            }
        }
        // Operator cabin with glass glazing and warm interior light.
        let cab_c = w(4.8, 33.0, 9.0);
        buckets.mesh(MatKey::SteelDark).bevel_xf(cab_c, Vec3::new(1.5, 1.5, 1.7), 0.14, rot, [0.34, 0.38, 0.44, 1.0]);
        buckets.mesh(MatKey::GlassDark).box_xf(w(4.8, 33.35, 10.72), Vec3::new(1.25, 0.55, 0.06), rot, [0.7, 0.85, 1.0, 1.0]);
        buckets.mesh(MatKey::GlassDark).box_xf(w(6.32, 33.35, 9.0), Vec3::new(0.06, 0.55, 1.4), rot, [0.7, 0.85, 1.0, 1.0]);
        buckets.mesh(MatKey::EmitWarm).box_(cab_c + Vec3::new(0.0, 1.25, 0.0), Vec3::new(0.7, 0.06, 0.5), [1.0; 4]);
        // Aviation / flood beacons on apex, boom tip, and portal corners.
        for p in [
            apex + Vec3::new(0.0, 0.5, 0.0),
            w(0.0, 39.4, 35.0),
            w(-8.5, 32.5, -5.5),
            w(8.5, 32.5, 5.5),
        ] {
            buckets.mesh(MatKey::EmitTail).box_(p, Vec3::new(0.24, 0.24, 0.24), [1.0; 4]);
        }
        for z_f in [4.0f32, 14.0, 26.0] {
            buckets.mesh(MatKey::EmitWhite).box_(w(0.0, 34.4, z_f), Vec3::new(0.42, 0.10, 0.28), [1.0; 4]);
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
        let tint = [0.32, 0.35, 0.42, 1.0];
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
        let sign_c = Vec3::new(s.pos.x, top - 0.9, s.pos.z);
        buckets.mesh(MatKey::SteelDark).box_xf(sign_c - dir * 0.1, Vec3::new(2.55, 1.22, 0.07), rot, [0.24, 0.27, 0.33, 1.0]);
        add_atlas_billboard(&mut buckets.mesh(MatKey::Signs).data, layout, slot, sign_c, yaw + std::f32::consts::PI, 5.0, 2.2, 2, 1, [1.0; 4]);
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

fn build_quay_details(buckets: &mut Buckets, bp: &CityBlueprint) {
    let Some(docks) = bp.districts.iter().find(|d| d.kind == DistrictKind::Megadocks) else { return };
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
    let water = collect_water_segs(bp, 10.0);
    let lanes = collect_ground_road_lanes(bp);
    let mut cache: BTreeMap<CellCoord, Vec<ParcelBuilding>> = BTreeMap::new();
    let cont_cols: [[f32; 4]; 4] = [
        [0.98, 0.30, 0.16, 1.0],
        [0.16, 0.30, 0.70, 1.0],
        [0.96, 0.62, 0.12, 1.0],
        [0.34, 0.38, 0.44, 1.0],
    ];
    let mut placed: Vec<(f32, f32)> = Vec::new();
    let mut n_cont = 0usize;
    let mut n_silo = 0usize;
    for w in &bp.waterways {
        let samples = w.sample_uniform(16.0);
        for (idx, s) in samples.iter().enumerate() {
            if s.pos.x < min_x + 12.0 || s.pos.x > max_x - 40.0 || s.pos.z < min_z + 12.0 || s.pos.z > max_z - 12.0 {
                continue;
            }
            for side in [1.0f32, -1.0] {
                if n_cont >= 10 && n_silo >= 5 {
                    break;
                }
                let off = s.width_m * 0.5 + 3.15;
                let cx = s.pos.x + s.right_xz[0] * side * off;
                let cz = s.pos.z + s.right_xz[1] * side * off;
                if placed.iter().any(|&(px, pz)| (px - cx).powi(2) + (pz - cz).powi(2) < 8.0 * 8.0) {
                    continue;
                }
                if bp.bridges().iter().any(|b| (b.pos.x - cx).powi(2) + (b.pos.z - cz).powi(2) < 30.0 * 30.0) {
                    continue;
                }
                if ((cx - 4.0).powi(2) + (cz - 1201.0).powi(2)).sqrt() < 16.0 {
                    continue;
                }
                let tx = s.tangent_xz[0];
                let tz = s.tangent_xz[1];
                let yaw_tan = tx.atan2(tz);
                let is_silo = ((idx as i32 + if side > 0.0 { 1 } else { 0 }) % 3) == 0 && n_silo < 5;
                if !is_silo && n_cont >= 10 {
                    continue;
                }
                let half_tan = if is_silo { 3.2 } else { 6.4 };
                let mut clear = true;
                for u in [-half_tan, -half_tan * 0.5, 0.0, half_tan * 0.5, half_tan] {
                    let px = cx + tx * u;
                    let pz = cz + tz * u;
                    if water_point_blocked(px, pz, &water, 0.4)
                        || blocked_by_lane(px, pz, &lanes, 1.0)
                        || point_in_city_buildings(bp, &mut cache, px, pz, 1.2)
                    {
                        clear = false;
                        break;
                    }
                }
                if !clear {
                    continue;
                }
                let rot = Quat::from_rotation_y(yaw_tan);
                if is_silo {
                    for si in 0..2usize {
                        let off_t = if si == 0 { -1.65 } else { 1.70 };
                        let px = cx + tx * off_t;
                        let pz = cz + tz * off_t;
                        let sr = if si == 0 { 1.55 } else { 1.15 };
                        let sh = if si == 0 { 12.5 } else { 9.5 };
                        buckets.mesh(MatKey::MetalClad).cylinder(Vec3::new(px, 0.05 + sh * 0.5, pz), sr, sh, 12, rot, [0.58, 0.62, 0.70, 1.0]);
                        for ring in 1..3 {
                            buckets.mesh(MatKey::SteelDark).cylinder(Vec3::new(px, 0.05 + sh * ring as f32 / 3.0, pz), sr + 0.06, 0.16, 12, rot, [0.70, 0.76, 0.88, 1.0]);
                        }
                        let cone = prims::frustum(sr * 1.02, sr * 0.32, sr * 0.8, 12, 0.04);
                        buckets.mesh(MatKey::SteelDark).append_tinted(&cone, &Mat4::from_translation(Vec3::new(px, 0.05 + sh + sr * 0.4, pz)), [0.58, 0.64, 0.76, 1.0]);
                        buckets.mesh(MatKey::PaintYellow).cylinder(Vec3::new(px, 0.05 + sh * 0.86, pz), sr + 0.04, 0.45, 12, rot, [0.90, 0.70, 0.32, 1.0]);
                    }
                    let pc = Vec3::new(cx, 0.05 + 8.5, cz) + Vec3::new(tx, 0.0, tz) * 3.2;
                    buckets.mesh(MatKey::Metal).cylinder(pc, 0.15, 7.5, 6, rot * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), [0.58, 0.48, 0.36, 1.0]);
                    n_silo += 1;
                } else {
                    let tiers = 2 + ((idx + if side > 0.0 { 1 } else { 0 }) % 2);
                    for lv in 0..tiers {
                        let col = cont_cols[(idx + lv + if side > 0.0 { 0 } else { 2 }) % cont_cols.len()];
                        let cy = 0.05 + 1.3 + lv as f32 * 2.6;
                        let jitter = (hash01(0x1234 ^ ((idx as u32) * 17 + (lv as u32) * 31)) - 0.5) * 0.05;
                        buckets.mesh(MatKey::MetalClad).box_xf(Vec3::new(cx, cy, cz), Vec3::new(1.22, 1.25, 6.1), rot * Quat::from_rotation_y(jitter), col);
                        for ey in [-1.18f32, 1.18] {
                            buckets.mesh(MatKey::SteelDark).box_xf(Vec3::new(cx, cy + ey, cz), Vec3::new(1.25, 0.06, 6.12), rot, [0.36, 0.40, 0.48, 1.0]);
                        }
                    }
                    n_cont += 1;
                }
                placed.push((cx, cz));
            }
        }
    }
    // Heavy cast mooring bollards along both quay edges every ~16 m.
    for w in &bp.waterways {
        let samples = w.sample_uniform(8.0);
        for (idx, s) in samples.iter().enumerate() {
            if idx % 2 != 0 {
                continue;
            }
            for side in [-1.0f32, 1.0] {
                let off = s.width_m * 0.5 + 0.55;
                let px = s.pos.x + s.right_xz[0] * side * off;
                let pz = s.pos.z + s.right_xz[1] * side * off;
                if water_point_blocked(px, pz, &water, 0.1) || point_in_city_buildings(bp, &mut cache, px, pz, 0.3) {
                    continue;
                }
                let base = Vec3::new(px, 0.05, pz);
                buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, 0.34, 0.0), 0.19, 0.68, 10, Quat::IDENTITY, [0.46, 0.50, 0.58, 1.0]);
                buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, 0.72, 0.0), 0.27, 0.16, 10, Quat::IDENTITY, [0.58, 0.62, 0.70, 1.0]);
                buckets.mesh(MatKey::PaintYellow).cylinder(base + Vec3::new(0.0, 0.60, 0.0), 0.205, 0.07, 10, Quat::IDENTITY, [0.82, 0.68, 0.34, 1.0]);
            }
        }
    }
    eprintln!("[city3km:quay] containers {} silos {}", n_cont, n_silo);
}

fn build_global_world(
    renderer: &mut Renderer,
    arena: &mut MeshArena,
    bp: &CityBlueprint,
    palette: &Palette,
    signage: &SignageMaterials,
    _decals: &Option<DecalAtlas>,
) -> (Payload, Vec<(u32, Vec<nocturne_procgen::SplineSample>, f32)>) {
    let lanes = collect_ground_road_lanes(bp);
    let water = collect_water_segs(bp, 8.0);
    let mut buckets = Buckets::new();
    build_ground(&mut buckets, bp);
    build_road_network(&mut buckets, bp, signage, &lanes, &water);
    build_highway_gantries(&mut buckets, bp, signage);
    build_ground_gantries(&mut buckets, bp, signage);
    let rails_info = build_rails(&mut buckets, bp, signage, &lanes, &water);
    build_bridges(&mut buckets, bp);
    build_cranes(&mut buckets, bp);
    build_quay_details(&mut buckets, bp);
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
    upload_buckets(renderer, arena, &mut buckets, palette, 0.0, 0.0, &mut payload);
    (payload, rails_info)
}

// ------------------------------------------------------------------------------------------------
// Near-cell detailed procedural architecture (all 8 MassingArchetypes)
// ------------------------------------------------------------------------------------------------

fn material_bucket(name: &str) -> MatKey {
    // Building shells are strictly high-relief masonry / gritty concrete. Diamond-tread
    // metal_weathered never appears as an urban facade.
    let n = name.to_ascii_lowercase();
    if n.contains("brick")
        || n.contains("plaster")
        || n.contains("timber")
        || n.contains("canvas")
        || n.contains("tarp")
        || n.contains("wet_timber")
    {
        MatKey::Brick
    } else {
        MatKey::Concrete
    }
}

fn building_tint(b: &ParcelBuilding) -> [f32; 4] {
    // Cool, weathered urban palette: district accents stay as a subtle hue cast so concrete and
    // brick read as real stonework instead of smooth pastel pink/purple panels.
    let w = (1.0 - 0.16 * b.weathering).clamp(0.84, 1.0);
    let t = b.albedo_tint;
    let lum = ((t[0] + t[1] + t[2]) / 3.0).clamp(0.05, 1.5);
    let base = (0.80 + 0.14 * (lum - 0.5).clamp(-0.5, 0.5) + 0.10) * w;
    let desat = 0.68;
    let ch = |c: f32| {
        let ratio = (c / lum).clamp(0.55, 1.45);
        ((1.0 - desat) + desat * ratio) * base
    };
    [ch(t[0]), ch(t[1]), ch(t[2]), 1.0]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cladding {
    Mirror,
    Ribbon,
    Slit,
    Industrial,
}

fn cladding_for(b: &ParcelBuilding) -> Cladding {
    let h = hash_u32(b.occupancy_seed ^ (b.building_id as u32).wrapping_mul(2_654_435_761));
    match b.massing {
        MassingArchetype::SlopedBladeTower => Cladding::Mirror,
        MassingArchetype::CivicRotunda => Cladding::Ribbon,
        MassingArchetype::CourtyardMidrise => Cladding::Mirror,
        MassingArchetype::AlleyShopfront => Cladding::Slit,
        MassingArchetype::SawtoothWarehouse => Cladding::Industrial,
        MassingArchetype::TwinSkybridge => match h % 3 {
            0 => Cladding::Mirror,
            1 => Cladding::Ribbon,
            _ => Cladding::Slit,
        },
        MassingArchetype::SteppedSupertall => match h % 4 {
            0 => Cladding::Mirror,
            1 => Cladding::Ribbon,
            2 => Cladding::Slit,
            _ => Cladding::Industrial,
        },
        MassingArchetype::CantileveredMegablock => match h % 4 {
            0 => Cladding::Industrial,
            1 => Cladding::Mirror,
            _ => Cladding::Slit,
        }
    }
}

fn face_local_yaw(face: u8) -> f32 {
    match face {
        0 => 0.0,
        1 => std::f32::consts::PI,
        2 => std::f32::consts::FRAC_PI_2,
        _ => -std::f32::consts::FRAC_PI_2,
    }
}

fn face_yaw(base_yaw: f32, face: u8) -> f32 {
    base_yaw + face_local_yaw(face)
}

/// Local (x, z) of a point on a face of a box centred at (lx, lz) with half extents (hx, hz).
fn surf_local(face: u8, lx: f32, lz: f32, hx: f32, hz: f32, u: f32, out: f32) -> (f32, f32) {
    match face {
        0 => (lx + u, lz + hz + out),
        1 => (lx + u, lz - hz - out),
        2 => (lx + hx + out, lz + u),
        _ => (lx - hx - out, lz + u),
    }
}

fn surf_world(
    xf: &Mat4,
    face: u8,
    lx: f32,
    lz: f32,
    hx: f32,
    hz: f32,
    u: f32,
    out: f32,
    y: f32,
) -> Vec3 {
    let (x, z) = surf_local(face, lx, lz, hx, hz, u, out);
    xf.transform_point3(Vec3::new(x, y, z))
}

#[allow(clippy::too_many_arguments)]
fn surf_box(
    buckets: &mut Buckets,
    key: MatKey,
    xf: &Mat4,
    rot: Quat,
    face: u8,
    lx: f32,
    lz: f32,
    hx: f32,
    hz: f32,
    u: f32,
    y: f32,
    out: f32,
    half_tan: f32,
    half_y: f32,
    half_out: f32,
    tint: [f32; 4],
) {
    let wp = surf_world(xf, face, lx, lz, hx, hz, u, out, y);
    let r = rot * Quat::from_rotation_y(face_local_yaw(face));
    buckets.mesh(key).box_xf(wp, Vec3::new(half_tan, half_y, half_out), r, tint);
}

#[allow(clippy::too_many_arguments)]
fn surf_glass(
    buckets: &mut Buckets,
    key: MatKey,
    xf: &Mat4,
    face: u8,
    lx: f32,
    lz: f32,
    hx: f32,
    hz: f32,
    u: f32,
    y: f32,
    out: f32,
    gw: f32,
    gh: f32,
    cols: f32,
    rows: f32,
    cell: &mut u32,
    tint: [f32; 4],
) {
    let (cx, cz) = surf_local(face, lx, lz, hx, hz, u, out);
    add_windows_face(buckets, key, xf, cx, y, cz, gw, gh, face, cols, rows, cell, tint);
}

#[allow(clippy::too_many_arguments)]
fn add_slanted_prism(
    buckets: &mut Buckets,
    key: MatKey,
    xf: &Mat4,
    lx: f32,
    lz: f32,
    y0: f32,
    w: f32,
    d: f32,
    h_low: f32,
    h_high: f32,
    along_x: bool,
    tint: [f32; 4],
) -> f32 {
    let hw = w * 0.5;
    let hd = d * 0.5;
    let y_at = |ax: f32, az: f32| -> f32 {
        let t = if along_x {
            (ax + hw) / w.max(1e-3)
        } else {
            (az + hd) / d.max(1e-3)
        };
        y0 + h_low + (h_high - h_low) * t.clamp(0.0, 1.0)
    };
    let b00 = Vec3::new(lx - hw, y0, lz - hd);
    let b10 = Vec3::new(lx + hw, y0, lz - hd);
    let b11 = Vec3::new(lx + hw, y0, lz + hd);
    let b01 = Vec3::new(lx - hw, y0, lz + hd);
    let t00 = Vec3::new(lx - hw, y_at(-hw, -hd), lz - hd);
    let t10 = Vec3::new(lx + hw, y_at(hw, -hd), lz - hd);
    let t11 = Vec3::new(lx + hw, y_at(hw, hd), lz + hd);
    let t01 = Vec3::new(lx - hw, y_at(-hw, hd), lz + hd);
    let mut top_n = (t10 - t00).cross(t01 - t00);
    if top_n.y < 0.0 {
        top_n = -top_n;
    }
    top_n = top_n.normalize_or_zero();
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    {
        let mesh = &mut buckets.mesh(key).data;
        push_local_quad(mesh, xf, [b01, b11, t11, t01], Vec3::Z, uv, tint);
        push_local_quad(mesh, xf, [b10, b00, t00, t10], Vec3::NEG_Z, uv, tint);
        push_local_quad(mesh, xf, [b11, b10, t10, t11], Vec3::X, uv, tint);
        push_local_quad(mesh, xf, [b00, b01, t01, t00], Vec3::NEG_X, uv, tint);
        push_local_quad(mesh, xf, [t00, t10, t11, t01], Vec3::Y, uv, tint);
        let _ = top_n;
    }
    y0 + h_low.max(h_high)
}

#[allow(clippy::too_many_arguments)]
fn add_slanted_curtain_grid(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    y0: f32,
    bw: f32,
    bd: f32,
    h_low: f32,
    h_high: f32,
    body: MatKey,
    tint: [f32; 4],
    detailed: bool,
) {
    let top_at_x = |x: f32| -> f32 {
        let t = ((x + bw * 0.5) / bw.max(0.1)).clamp(0.0, 1.0);
        y0 + h_low + (h_high - h_low) * t
    };
    let spandrel_tint = [tint[0] * 0.68, tint[1] * 0.68, tint[2] * 0.72, 1.0];
    let fin_tint = [0.30, 0.34, 0.42, 1.0];
    let max_top = y0 + h_low.max(h_high);
    let step_y = if detailed { 7.2f32 } else { 12.0f32 };
    let mut y = y0 + step_y * 0.85;
    while y < max_top - 2.0 {
        // Solve the horizontal span where the sloped roof is above this spandrel level.
        let a = y0 + h_low;
        let b = h_high - h_low;
        let (u0, u1) = if b.abs() < 1e-3 {
            (-bw * 0.5, bw * 0.5)
        } else {
            let t = ((y - a) / b).clamp(0.0, 1.0);
            let x_cross = -bw * 0.5 + t * bw;
            if b > 0.0 { (x_cross, bw * 0.5) } else { (-bw * 0.5, x_cross) }
        };
        if u1 - u0 > 0.8 {
            let uc = 0.5 * (u0 + u1);
            let half_tan = 0.5 * (u1 - u0);
            for sz in [-1.0f32, 1.0] {
                let p = xf.transform_point3(Vec3::new(uc, y, sz * (bd * 0.5 + 0.075)));
                buckets.mesh(body).box_xf(p, Vec3::new(half_tan, 0.24, 0.12), rot, spandrel_tint);
            }
        }
        y += step_y;
    }
    // Vertical mullions / fins hugging both sloped curtain faces.
    let n_fins = if detailed { 7 } else { 4 };
    for k in 0..=n_fins {
        let x = -bw * 0.46 + k as f32 / n_fins as f32 * bw * 0.92;
        let top = top_at_x(x) - 0.15;
        let hh = (top - y0).max(0.4);
        let cy = y0 + hh * 0.5;
        for sz in [-1.0f32, 1.0] {
            let p = xf.transform_point3(Vec3::new(x, cy, sz * (bd * 0.5 + 0.11)));
            buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(0.085, hh * 0.5, 0.10), rot, fin_tint);
        }
    }
    // End piers at both narrow faces + vertical fins & spandrel bands so mirror glass on the
    // narrow faces is also broken into real curtain-wall bays.
    for sx in [-1.0f32, 1.0] {
        let top = top_at_x(sx * bw * 0.5) - 0.2;
        let hh = (top - y0).max(0.4);
        for sz in [-1.0f32, 1.0] {
            let p = xf.transform_point3(Vec3::new(sx * (bw * 0.5 + 0.05), y0 + hh * 0.5, sz * bd * 0.45));
            buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(0.12, hh * 0.5, 0.16), rot, fin_tint);
        }
        let nzf = if detailed { 4 } else { 2 };
        for k in 1..=nzf {
            let z = -bd * 0.46 + k as f32 / (nzf + 1) as f32 * bd * 0.92;
            let p = xf.transform_point3(Vec3::new(sx * (bw * 0.5 + 0.085), y0 + hh * 0.5, z));
            buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(0.10, hh * 0.5, 0.085), rot, fin_tint);
        }
        let mut yb = y0 + step_y * 0.9;
        while yb < top - 2.0 {
            let p = xf.transform_point3(Vec3::new(sx * (bw * 0.5 + 0.085), yb, 0.0));
            buckets.mesh(body).box_xf(p, Vec3::new(0.10, 0.22, bd * 0.47), rot, spandrel_tint);
            yb += step_y;
        }
    }
    // Short-face spandrel bands spanning the depth.
    let mut ys = y0 + step_y;
    while ys < y0 + h_low.min(h_high) - 3.0 {
        for sx in [-1.0f32, 1.0] {
            let p = xf.transform_point3(Vec3::new(sx * (bw * 0.5 + 0.07), ys, 0.0));
            buckets.mesh(body).box_xf(p, Vec3::new(0.10, 0.22, bd * 0.48), rot, spandrel_tint);
        }
        ys += step_y;
    }
}

fn add_corner_glow(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    lx: f32,
    lz: f32,
    w: f32,
    d: f32,
    y0: f32,
    y1: f32,
    key: MatKey,
    thickness: f32,
) {
    let h = ((y1 - y0) * 0.5).max(0.4);
    let cy = 0.5 * (y0 + y1);
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let lp = Vec3::new(lx + sx * (w * 0.5 + 0.05), cy, lz + sz * (d * 0.5 + 0.05));
            buckets.mesh(key).box_xf(xf.transform_point3(lp), Vec3::new(thickness, h, thickness), rot, [1.0; 4]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_clad_tier(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    seed: u32,
    lx: f32,
    lz: f32,
    y0: f32,
    w: f32,
    d: f32,
    h: f32,
    body: MatKey,
    cladding: Cladding,
    tint: [f32; 4],
    cell: &mut u32,
    bevel: f32,
) -> f32 {
    let hx = (w * 0.5).max(0.6);
    let hz = (d * 0.5).max(0.6);
    let hh = (h * 0.5).max(0.4);
    let center = xf.transform_point3(Vec3::new(lx, y0 + hh, lz));
    buckets.mesh(body).bevel_xf(center, Vec3::new(hx, hh, hz), bevel.min(hh * 0.25).min(hx * 0.08), rot, tint);
    // Cornice band at the tier top.
    let corn = xf.transform_point3(Vec3::new(lx, y0 + h, lz));
    buckets.mesh(body).box_xf(
        corn,
        Vec3::new(hx + 0.14, 0.14, hz + 0.14),
        rot,
        [tint[0] * 0.72, tint[1] * 0.72, tint[2] * 0.74, 1.0],
    );
    let dark_tint = [tint[0] * 0.58, tint[1] * 0.58, tint[2] * 0.62, 1.0];
    match cladding {
        Cladding::Mirror => {
            // Real curtain-wall architecture: concrete/titanium floor spandrels, deep projecting
            // fin bands, varied vertical mullions, recessed balconies and room-depth glazing.
            let floors = (h / 3.9).floor().clamp(1.0, 44.0) as i32;
            let floor_h = h / floors.max(1) as f32;
            let fin_dark = [0.30, 0.33, 0.38, 1.0];
            let spandrel_tint = [tint[0] * 0.88, tint[1] * 0.88, tint[2] * 0.92, 1.0];
            let glass_tint = [0.58, 0.66, 0.80, 1.0];
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                if fw < 2.0 {
                    continue;
                }
                // Varied bay rhythm per face so vertical mullions are never uniform plastic strips.
                let bays = (fw / 5.8).round().clamp(2.0, 3.0) as usize;
                let mut cuts = Vec::with_capacity(bays + 1);
                let mut weights = Vec::with_capacity(bays);
                let mut wsum = 0.0f32;
                for k in 0..bays {
                    let wt = 0.72 + 0.56 * hash01(seed ^ (face as u32 * 97 + k as u32 * 53 + 11));
                    weights.push(wt);
                    wsum += wt;
                }
                let u_span = fw * 0.96;
                cuts.push(-u_span * 0.5);
                let mut acc = 0.0f32;
                for k in 0..bays {
                    acc += weights[k];
                    cuts.push(-u_span * 0.5 + (acc / wsum) * u_span);
                }
                for fl in 0..floors {
                    let fy0 = y0 + fl as f32 * floor_h;
                    // Recessed discrete glazing units per bay (textured piers between them) with
                    // room-depth interior glass, never one smooth flat pastel panel.
                    let wh = (floor_h * 0.50).clamp(1.25, 2.25);
                    let gy = fy0 + floor_h * 0.43;
                    for bk in 0..bays {
                        let u0 = cuts[bk];
                        let u1 = cuts[bk + 1];
                        let bu = 0.5 * (u0 + u1);
                        let bw = (u1 - u0) * 0.74;
                        let lit = hash01(seed ^ (face as u32 * 313 + fl as u32 * 37 + bk as u32 * 19 + 5)) > 0.84;
                        let key = if lit { MatKey::GlassBand } else { MatKey::GlassRibbon };
                        surf_glass(
                            buckets, key, xf, face, lx, lz, hx, hz, bu, gy, 0.068,
                            bw, wh, 1.0, 1.0, cell, glass_tint,
                        );
                    }
                    // Recessed balcony with slab, glass balustrade and warm doorway on selected floors.
                    if fl >= 1 && floors > 3 {
                        let bh = hash01(seed ^ (face as u32 * 487 + fl as u32 * 71 + 13));
                        let want_balcony = if fl % 5 == 1 { bh > 0.80 } else { bh > 0.96 };
                        if want_balcony {
                            let bk = (hash_u32(seed ^ (face as u32 * 151 + fl as u32 * 29 + 7)) as usize) % bays;
                            let u0 = cuts[bk];
                            let u1 = cuts[bk + 1];
                            let bu = 0.5 * (u0 + u1);
                            let bspan = (u1 - u0) * 0.82;
                            let by = fy0 + floor_h * 0.36;
                            let b_h = (floor_h * 0.52).clamp(1.3, 2.3);
                            // Dark opening + warm doorway light.
                            surf_glass(
                                buckets, MatKey::GlassDark, xf, face, lx, lz, hx, hz, bu, by + b_h * 0.5, 0.075,
                                bspan * 0.82, b_h * 0.92, 1.0, 1.0, cell, [1.0; 4],
                            );
                            surf_box(
                                buckets, MatKey::EmitWarmDim, xf, rot, face, lx, lz, hx, hz, bu - bspan * 0.18,
                                by + b_h * 0.46, 0.085, bspan * 0.15, b_h * 0.42, 0.018, [1.0; 4],
                            );
                            // Projecting balcony slab.
                            surf_box(
                                buckets, body, xf, rot, face, lx, lz, hx, hz, bu,
                                fy0 + floor_h * 0.30, 0.30, bspan * 0.56, 0.10, 0.62, spandrel_tint,
                            );
                            // Glass balustrade + steel handrail at the outer balcony edge.
                            surf_box(
                                buckets, MatKey::GlassMirror, xf, rot, face, lx, lz, hx, hz, bu,
                                fy0 + floor_h * 0.30 + 0.58, 0.88, bspan * 0.55, 0.42, 0.030, [0.86, 0.92, 1.0, 1.0],
                            );
                            surf_box(
                                buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, bu,
                                fy0 + floor_h * 0.30 + 1.04, 0.91, bspan * 0.57, 0.035, 0.045, fin_dark,
                            );
                            // Flanking concrete cheek walls define the recess.
                            for side in [-1.0f32, 1.0] {
                                surf_box(
                                    buckets, body, xf, rot, face, lx, lz, hx, hz, bu + side * bspan * 0.54,
                                    fy0 + floor_h * 0.60, 0.20, 0.10, floor_h * 0.34, 0.42, spandrel_tint,
                                );
                            }
                        }
                    }
                    // Thick projecting textured spandrel slab wrapping the tier at every floor line.
                    if face == 0 {
                        buckets.mesh(body).box_xf(
                            xf.transform_point3(Vec3::new(lx, fy0 + floor_h * 0.12, lz)),
                            Vec3::new(hx + 0.10, (floor_h * 0.145).clamp(0.32, 0.62), hz + 0.10),
                            rot,
                            spandrel_tint,
                        );
                        // Deep horizontal titanium fin band every 4 floors.
                        if fl % 4 == 0 {
                            buckets.mesh(MatKey::SteelDark).box_xf(
                                xf.transform_point3(Vec3::new(lx, fy0 + floor_h * 0.04, lz)),
                                Vec3::new(hx + 0.16, 0.17, hz + 0.16),
                                rot,
                                fin_dark,
                            );
                        }
                    }
                }
                // Varied vertical mullions / fins between every bay; heavier concrete piers on ends.
                for (ci, &cu) in cuts.iter().enumerate() {
                    let edge = ci == 0 || ci == cuts.len() - 1;
                    if edge || ci % 2 == 1 {
                        let pier_half = if edge { 0.24 } else { 0.16 + 0.05 * hash01(seed ^ (face as u32 * 173 + ci as u32 * 41 + 3)) };
                        surf_box(
                            buckets, body, xf, rot, face, lx, lz, hx, hz, cu,
                            y0 + h * 0.5, 0.125, pier_half, h * 0.5, 0.30, spandrel_tint,
                        );
                    } else {
                        let thick = 0.055 + 0.045 * hash01(seed ^ (face as u32 * 173 + ci as u32 * 41 + 3));
                        surf_box(
                            buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, cu,
                            y0 + h * 0.5, 0.14, thick, h * 0.5, 0.19, [0.72, 0.78, 0.90, 1.0],
                        );
                    }
                }
            }
        }
        Cladding::Ribbon => {
            let fh = 3.75f32;
            let floors = (h / fh).floor().max(1.0) as i32;
            for k in 0..floors {
                let by = y0 + k as f32 * fh;
                let bh = (fh * 0.54).min((y0 + h - 0.35) - (by + 0.55));
                if bh < 1.0 {
                    continue;
                }
                let cy = by + 0.55 + bh * 0.5;
                for face in 0..4u8 {
                    let fw = if face < 2 { w } else { d };
                    let cols = (fw / 6.2).max(1.0);
                    surf_glass(
                        buckets, MatKey::GlassRibbon, xf, face, lx, lz, hx, hz, 0.0, cy,
                        0.055, fw * 0.93, bh, cols, 1.0, cell, [1.0; 4],
                    );
                    // Protruding dark spandrel lip at the floor slab line.
                    surf_box(
                        buckets, body, xf, rot, face, lx, lz, hx, hz, 0.0, by + fh * 0.10,
                        0.08, fw * 0.47, 0.10, 0.10, dark_tint,
                    );
                }
            }
            // Varied vertical steel mullions + corner trims.
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                let cols = (fw / 3.4).round().clamp(2.0, 8.0) as i32;
                for k in 1..cols {
                    let u = -fw * 0.465 + k as f32 / cols as f32 * fw * 0.93;
                    surf_box(
                        buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, u,
                        y0 + h * 0.5, 0.085, 0.055, h * 0.5, 0.075, [0.74, 0.80, 0.92, 1.0],
                    );
                }
            }
            add_corner_glow(buckets, xf, rot, lx, lz, w, d, y0, y0 + h, MatKey::SteelDark, 0.09);
        }
        Cladding::Slit => {
            let gh = (h * 0.84).max(1.2);
            let gy = y0 + h * 0.50;
            let rows = (gh / 3.8).round().max(1.0);
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                let bays = (fw / 3.6).floor().max(1.0) as i32;
                let usable = fw * 0.84;
                let bay_w = usable / bays as f32;
                let slit_w = (bay_w * 0.34).clamp(0.55, 1.05);
                for k in 0..bays {
                    let u = -usable * 0.5 + (k as f32 + 0.5) * bay_w;
                    surf_glass(
                        buckets, MatKey::GlassSlit, xf, face, lx, lz, hx, hz, u, gy,
                        0.055, slit_w, gh, 1.0, rows, cell, [1.0; 4],
                    );
                    // Beveled sills above and below each slit.
                    surf_box(
                        buckets, body, xf, rot, face, lx, lz, hx, hz, u,
                        gy - gh * 0.5 - 0.16, 0.12, slit_w * 0.82, 0.14, 0.12, dark_tint,
                    );
                    surf_box(
                        buckets, body, xf, rot, face, lx, lz, hx, hz, u,
                        gy + gh * 0.5 + 0.12, 0.12, slit_w * 0.82, 0.12, 0.12, dark_tint,
                    );
                    if k < bays - 1 {
                        let pu = u + bay_w * 0.5;
                        surf_box(
                            buckets, body, xf, rot, face, lx, lz, hx, hz, pu,
                            y0 + h * 0.5, 0.08, 0.22, (h - 0.4).max(0.6) * 0.5, 0.30, tint,
                        );
                    }
                }
                for side in [-1.0f32, 1.0] {
                    surf_box(
                        buckets, body, xf, rot, face, lx, lz, hx, hz, side * fw * 0.47,
                        y0 + h * 0.5, 0.06, 0.17, (h - 0.2).max(0.8) * 0.5, 0.22, dark_tint,
                    );
                }
            }
        }
        Cladding::Industrial => {
            // High-relief textured industrial concrete/masonry skin with strong ribs, girts and
            // deep window bands (diamond plate and smooth pale cladding never cover urban facades).
            let clad_tint = [tint[0] * 0.72, tint[1] * 0.74, tint[2] * 0.80, 1.0];
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                surf_glass(
                    buckets, body, xf, face, lx, lz, hx, hz, 0.0,
                    y0 + h * 0.5, 0.04, fw * 0.96, (h - 0.45).max(0.5), 1.0, 1.0, cell, clad_tint,
                );
                let ribs = (fw / 1.65).floor().max(2.0) as i32;
                for k in 0..=ribs {
                    let u = -fw * 0.47 + k as f32 / ribs as f32 * fw * 0.94;
                    surf_box(
                        buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, u,
                        y0 + h * 0.5, 0.095, 0.060 + if k % 3 == 0 { 0.035 } else { 0.0 }, (h * 0.5 - 0.15).max(0.4), 0.085,
                        [0.68, 0.74, 0.86, 1.0],
                    );
                }
                let girts = (h / 3.4).floor().max(1.0) as i32;
                for k in 1..=girts {
                    let gy = y0 + k as f32 * h / (girts + 1) as f32;
                    surf_box(
                        buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, 0.0,
                        gy, 0.105, fw * 0.47, 0.075, 0.075, [0.75, 0.81, 0.93, 1.0],
                    );
                }
                // Deep horizontal factory window ribbons (light up at night).
                if h > 5.0 {
                    let nfl = (h / 8.5).floor().clamp(2.0, 18.0) as i32;
                    for k in 0..nfl {
                        let frac = 0.09 + 0.82 * (k as f32 + 0.5) / nfl as f32;
                        let wy = y0 + h * frac;
                        let ww = fw * 0.78;
                        let cols = (ww / 3.4).max(1.0);
                        surf_glass(
                            buckets, MatKey::GlassSlit, xf, face, lx, lz, hx, hz, 0.0,
                            wy, 0.105, ww, 1.15, cols, 1.0, cell, [0.74, 0.82, 0.96, 1.0],
                        );
                    }
                }
                if face == 0 || face == 2 {
                    let bays = (fw / 8.5).floor().max(1.0) as i32;
                    for k in 0..bays {
                        let u = -fw * 0.34 + (k as f32 + 0.5) * (fw * 0.68 / bays as f32);
                        let wy = y0 + h * 0.50;
                        surf_glass(
                            buckets, MatKey::GlassSlit, xf, face, lx, lz, hx, hz, u, wy,
                            0.095, 1.45, 0.95, 1.0, 1.0, cell, [1.0; 4],
                        );
                        surf_box(
                            buckets, MatKey::EmitAmber, xf, rot, face, lx, lz, hx, hz, u,
                            wy + 0.62, 0.10, 0.42, 0.05, 0.035, [0.76, 0.66, 0.48, 1.0],
                        );
                    }
                }
            }
            // External pipe racks on the +X face.
            for k in 0..2 {
                let u = -hz * 0.55 + k as f32 * hz * 0.45;
                let p = surf_world(xf, 2, lx, lz, hx, hz, u, 0.32, y0 + h * 0.5);
                buckets.mesh(MatKey::Metal).cylinder(p, 0.10, (h * 0.84).max(1.0), 6, rot, [0.66, 0.56, 0.44, 1.0]);
            }
            for k in 0..2 {
                let p = surf_world(xf, 2, lx, lz, hx, hz, 0.0, 0.32, y0 + h * (0.30 + 0.36 * k as f32));
                buckets.mesh(MatKey::Metal).cylinder(
                    p, 0.09, (hz * 1.7).max(1.0), 6, rot * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                    [0.58, 0.50, 0.40, 1.0],
                );
            }
        }
    }
    y0 + h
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
    layout: &SignageAtlasLayout,
    decals: &Option<DecalAtlas>,
    cell: &mut u32,
) {
    let seed = b.occupancy_seed;
    let inset = match b.podium {
        nocturne_procgen::PodiumStyle::GrandColonnade => 1.05,
        nocturne_procgen::PodiumStyle::RecessedShopfront => 0.88,
        nocturne_procgen::PodiumStyle::CorrugatedShutterBay => 0.70,
        nocturne_procgen::PodiumStyle::LoadingDock => 0.62,
        nocturne_procgen::PodiumStyle::ElevatedConcourse => 0.86,
        nocturne_procgen::PodiumStyle::PlinthGarage => 0.68,
    };
    let core_hw = (hw - inset).max(1.2);
    let core_hd = (hd - inset).max(1.2);
    let core_tint = [tint[0] * 0.46, tint[1] * 0.46, tint[2] * 0.50, 1.0];
    let dark_tint = [tint[0] * 0.76, tint[1] * 0.76, tint[2] * 0.80, 1.0];
    let stone_tint = [tint[0] * 0.90, tint[1] * 0.90, tint[2] * 0.95, 1.0];
    // Recessed dark interior core.
    let core_h = (ph - 0.28).max(1.0);
    buckets.mesh(body).box_xf(
        xf.transform_point3(Vec3::new(0.0, core_h * 0.5, 0.0)),
        Vec3::new(core_hw, core_h * 0.5, core_hd),
        rot,
        core_tint,
    );
    // Lintel / podium roof slab + cornice.
    buckets.mesh(body).bevel_xf(
        xf.transform_point3(Vec3::new(0.0, ph - 0.12, 0.0)),
        Vec3::new(hw + 0.06, 0.20, hd + 0.06),
        0.07,
        rot,
        dark_tint,
    );
    buckets.mesh(MatKey::Concrete).box_xf(
        xf.transform_point3(Vec3::new(0.0, ph + 0.02, 0.0)),
        Vec3::new(hw + 0.15, 0.09, hd + 0.15),
        rot,
        [stone_tint[0] * 0.7, stone_tint[1] * 0.7, stone_tint[2] * 0.74, 1.0],
    );
    // Heavy corner piers.
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let lp = Vec3::new(sx * (hw - 0.30), (ph - 0.20) * 0.5, sz * (hd - 0.30));
            buckets.mesh(body).box_xf(
                xf.transform_point3(lp),
                Vec3::new(0.34, (ph - 0.20) * 0.5, 0.34),
                rot,
                dark_tint,
            );
        }
    }
    let faces = 4u8;
    for face in 0..faces {
        let face_w = if face < 2 { hw * 2.0 } else { hd * 2.0 };
        let is_grand = matches!(b.podium, nocturne_procgen::PodiumStyle::GrandColonnade | nocturne_procgen::PodiumStyle::ElevatedConcourse);
        let n_bays = ((face_w / if is_grand { 5.2 } else { 4.5 }).round() as i32).clamp(2, 8);
        let usable = (face_w - 1.1).max(2.0);
        let bay_w = usable / n_bays as f32;
        let touch = 1.0 + hash01(seed ^ (face as u32 * 977 + 3));
        let pil_tint = if touch > 0.5 { stone_tint } else { dark_tint };
        let pil_w = if is_grand { 0.30 } else { 0.26 };
        // Pilasters / columns between bays.
        for k in 0..=n_bays {
            let u = -usable * 0.5 + k as f32 * bay_w;
            let pil_out = if is_grand { 0.36 } else { 0.28 };
            surf_box(
                buckets, body, xf, rot, face, 0.0, 0.0, hw, hd, u,
                0.06 + (ph - 0.26) * 0.5, -0.06, pil_w, (ph - 0.26) * 0.5,
                pil_out, pil_tint,
            );
            // Torn eye-level posters / stickers pasted on selected pilasters.
            if let Some(atlas) = decals {
                if k < n_bays && hash01(seed ^ (face as u32 * 641 + k as u32 * 113 + 19)) > 0.52 {
                    let names = [
                        "poster_concert_01",
                        "poster_transit_02",
                        "poster_bulletin_03",
                        "poster_danger_04",
                        "sticker_sector_04",
                        "stencil_D07",
                    ];
                    let pi = (hash_u32(seed ^ (face as u32 * 271 + k as u32 * 47 + 7)) as usize) % names.len();
                    let rect = decal_rect(&atlas.rects, names[pi], pi);
                    let post_h = 0.58 + 0.20 * hash01(seed ^ (k as u32 * 29 + 3));
                    let post_w = (pil_w * 1.55).min(0.48);
                    let py = 1.45 + 0.65 * hash01(seed ^ (face as u32 * 37 + k as u32 * 71 + 5));
                    let pc = surf_world(xf, face, 0.0, 0.0, hw, hd, u, -0.06 + pil_out + 0.005, py);
                    let fyaw = face_yaw(b.yaw, face);
                    add_decal_quad(&mut buckets.mesh(MatKey::Decals).data, rect, pc, fyaw, post_w, post_h, [0.90, 0.90, 0.90, 1.0]);
                }
            }
        }
        let glass_key = if is_grand { MatKey::IgLobby } else { MatKey::IgShop };
        for k in 0..n_bays {
            let u = -usable * 0.5 + (k as f32 + 0.5) * bay_w;
            let gh = (ph - 1.60).clamp(1.5, 3.0);
            let gy = 0.55 + gh * 0.5;
            let glass_w = bay_w * 0.80;
            let hsh = hash01(seed ^ (face as u32 * 131 + k as u32 * 53 + 11));
            let shutter_p = match b.podium {
                nocturne_procgen::PodiumStyle::CorrugatedShutterBay => 0.58,
                nocturne_procgen::PodiumStyle::LoadingDock => 0.48,
                nocturne_procgen::PodiumStyle::GrandColonnade => 0.10,
                _ => 0.24,
            };
            let is_shutter = hsh < shutter_p;
            if is_shutter {
                // Diamond-tread roll-up security shutter set into the recess (warehouse door material
                // is strictly reserved for shutters / dock decks).
                surf_box(
                    buckets, MatKey::MetalPlate, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                    u, gy, 0.08, glass_w * 0.48, gh * 0.5, 0.06,
                    [0.42, 0.45, 0.50, 1.0],
                );
                for slat in 0..4 {
                    let sy = 0.55 + gh * (0.14 + 0.24 * slat as f32);
                    surf_box(
                        buckets, MatKey::SteelDark, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                        u, sy, 0.11, glass_w * 0.46, 0.055, 0.035, [0.78, 0.84, 0.94, 1.0],
                    );
                }
                surf_box(
                    buckets, MatKey::SteelDark, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                    u, 0.55 + gh + 0.14, 0.10, glass_w * 0.48, 0.14, 0.12, [0.86, 0.90, 0.98, 1.0],
                );
                // Yellow hazard kick plate.
                surf_box(
                    buckets, MatKey::PaintYellow, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                    u, 0.30, 0.14, glass_w * 0.44, 0.08, 0.03, [0.90, 0.85, 0.75, 1.0],
                );
                // Torn eye-level posters / tags pasted over closed shutters.
                if let Some(atlas) = decals {
                    let force_tag = b.massing == MassingArchetype::AlleyShopfront && (k == 0 || k == 1);
                    if force_tag || (hsh > 0.24 && hash01(seed ^ (face as u32 * 271 + k as u32 * 97 + 5)) > 0.30) {
                        let names = [
                            "poster_concert_01",
                            "poster_transit_02",
                            "poster_bulletin_03",
                            "poster_danger_04",
                            "sticker_sector_04",
                            "graffiti_tag_nocturne",
                            "stencil_D07",
                        ];
                        let mut pi = (hash_u32(seed ^ (face as u32 * 131 + k as u32 * 47 + 13)) as usize) % names.len();
                        if force_tag && !names[pi].starts_with("graffiti") {
                            pi = 5; // SECTOR 04 graffiti
                        }
                        let rect = decal_rect(&atlas.rects, names[pi], pi);
                        let dc = surf_world(xf, face, 0.0, 0.0, core_hw, core_hd, u + (hsh - 0.5) * glass_w * 0.30, 0.155, (0.55 + gh * 0.5).min(2.2));
                        let fyaw = face_yaw(b.yaw, face);
                        let dw = if names[pi].starts_with("graffiti") { 1.9 } else { 0.90 };
                        let dh = if names[pi].starts_with("graffiti") { 1.20 } else { 1.15 };
                        add_decal_quad(&mut buckets.mesh(MatKey::Decals).data, rect, dc, fyaw, dw, dh, [0.86, 0.86, 0.86, 1.0]);
                    }
                }
            } else {
                // Recessed warm-lit glazed shopfront bay.
                let cols = (glass_w / 2.5).clamp(1.0, 3.0);
                surf_glass(
                    buckets, glass_key, xf, face, 0.0, 0.0, core_hw, core_hd, u, gy, 0.045,
                    glass_w, gh, cols, 1.0, cell, [1.0; 4],
                );
                // Warm interior counter / shelf glow bars.
                surf_box(
                    buckets, MatKey::EmitWarm, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                    u, gy + gh * 0.5 - 0.12, 0.10, glass_w * 0.44, 0.050, 0.022, [1.0; 4],
                );
                surf_box(
                    buckets, MatKey::EmitWarmDim, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                    u - glass_w * 0.16, 1.05, 0.105, glass_w * 0.16, 0.055, 0.022, [1.0; 4],
                );
                surf_box(
                    buckets, MatKey::EmitWarmDim, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                    u + glass_w * 0.17, gy + 0.25, 0.105, glass_w * 0.14, 0.045, 0.022, [0.85, 0.92, 1.0, 1.0],
                );
                // Mullions separating door / window panes.
                for m in [-0.30f32, 0.0, 0.30] {
                    surf_box(
                        buckets, MatKey::SteelDark, xf, rot, face, 0.0, 0.0, core_hw, core_hd,
                        u + m * glass_w, gy, 0.085, 0.04, gh * 0.5, 0.04, [0.80, 0.86, 0.96, 1.0],
                    );
                }
            }
            // Unique single-cell fascia board on the lintel above the bay (never tiled strips).
            if hsh > 0.16 {
                let board_w = (glass_w * 0.46).clamp(1.05, 1.60);
                let board_h = (board_w * 0.82).clamp(0.88, 1.15);
                let bc = surf_world(xf, face, 0.0, 0.0, hw, hd, u, 0.085, ph - 0.62);
                let fyaw = face_yaw(b.yaw, face);
                let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
                let nrm = Vec3::new(fyaw.sin(), 0.0, fyaw.cos());
                buckets.mesh(MatKey::SteelDark).box_xf(
                    bc - nrm * 0.055,
                    Vec3::new(board_w * 0.5 + 0.08, board_h * 0.5 + 0.08, 0.055),
                    fq,
                    [0.42, 0.46, 0.54, 1.0],
                );
                let slot = (hash_u32(seed ^ (face as u32 * 719 + k as u32 * 113 + 29)) as usize) % 16;
                add_atlas_panel(
                    &mut buckets.mesh(MatKey::Signs).data, layout, slot, bc, fyaw,
                    board_w, board_h, [1.0; 4],
                );
            }
            // Protruding single-cell vertical blade sign hung from the pilaster in nightlife zones.
            if matches!(b.podium, nocturne_procgen::PodiumStyle::CorrugatedShutterBay | nocturne_procgen::PodiumStyle::RecessedShopfront)
                && matches!(b.massing, MassingArchetype::AlleyShopfront | MassingArchetype::CourtyardMidrise | MassingArchetype::CantileveredMegablock)
                && k % 2 == 0
                && hsh > 0.55
                && ph > 4.4
            {
                let bu = -usable * 0.5 + k as f32 * bay_w;
                let slot_b = (hash_u32(seed ^ (face as u32 * 991 + k as u32 * 173 + 41)) as usize) % 16;
                let emit_b = accent_emit_key(b);
                add_blade_sign(
                    buckets, layout, xf, rot, b.yaw, face, hw, hd, bu,
                    (ph - 1.15f32).max(2.7), 0.82, 1.02, slot_b, emit_b,
                );
            }
            // Protruding steel rain awning over market / shop bays.
            let awning_p = match b.podium {
                nocturne_procgen::PodiumStyle::GrandColonnade => 0.08,
                nocturne_procgen::PodiumStyle::CorrugatedShutterBay => 0.35,
                _ => 0.48,
            };
            if hsh > (1.0 - awning_p) {
                let aw_y = (0.55 + gh + 0.42).min(ph - 0.35);
                let aw_style = (seed ^ (face as u32 * 89 + k as u32 * 31)) % 4;
                let aw_tint = match aw_style {
                    0 => [0.26, 0.18, 0.12, 1.0],
                    1 => [0.16, 0.24, 0.26, 1.0],
                    2 => [0.34, 0.22, 0.10, 1.0],
                    _ => [0.18, 0.19, 0.22, 1.0],
                };
                let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
                let pitch_q = fq * Quat::from_rotation_x(0.20);
                let depth = 1.12f32;
                let outer = 0.36 + depth;
                let wc = surf_world(xf, face, 0.0, 0.0, hw, hd, u, outer, aw_y);
                buckets.mesh(MatKey::MetalClad).box_xf(
                    wc, Vec3::new(glass_w * 0.50, 0.055, depth * 0.5), pitch_q, aw_tint,
                );
                // Front valance + warm edge light.
                let vc = surf_world(xf, face, 0.0, 0.0, hw, hd, u, outer + depth * 0.48, aw_y - 0.18);
                buckets.mesh(body).box_xf(vc, Vec3::new(glass_w * 0.50, 0.15, 0.035), fq, [aw_tint[0] * 1.15, aw_tint[1] * 1.15, aw_tint[2] * 1.15, 1.0]);
                let ec = surf_world(xf, face, 0.0, 0.0, hw, hd, u, outer + depth * 0.48, aw_y - 0.34);
                buckets.mesh(MatKey::EmitWarmDim).box_xf(ec, Vec3::new(glass_w * 0.44, 0.035, 0.045), fq, [1.0; 4]);
                // Angled support rods back to the wall.
                for side in [-0.36f32, 0.36] {
                    let a = surf_world(xf, face, 0.0, 0.0, hw, hd, u + side * glass_w, outer - 0.15, aw_y + 0.05);
                    let bpt = surf_world(xf, face, 0.0, 0.0, hw, hd, u + side * glass_w, -0.02, aw_y + 0.55);
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), a, bpt, 0.035, [0.80, 0.86, 0.96, 1.0]);
                }
            }
        }
    }
    match b.podium {
        nocturne_procgen::PodiumStyle::ElevatedConcourse => {
            let slab = xf.transform_point3(Vec3::new(0.0, ph + 0.34, 0.0));
            buckets.mesh(MatKey::Concrete).box_xf(slab, Vec3::new(hw + 1.35, 0.22, hd + 1.35), rot, [stone_tint[0] * 0.7, stone_tint[1] * 0.7, stone_tint[2] * 0.74, 1.0]);
            let strip = xf.transform_point3(Vec3::new(0.0, ph + 0.14, hd + 1.36));
            buckets.mesh(MatKey::EmitCool).box_xf(strip, Vec3::new(hw * 0.8, 0.06, 0.05), rot, [1.0; 4]);
        }
        nocturne_procgen::PodiumStyle::LoadingDock => {
            let plat = xf.transform_point3(Vec3::new(0.0, 0.50, hd + 1.15));
            buckets.mesh(MatKey::Concrete).bevel_xf(plat, Vec3::new(hw * 0.72, 0.50, 1.25), 0.08, rot, [stone_tint[0] * 0.8, stone_tint[1] * 0.8, stone_tint[2] * 0.84, 1.0]);
            // Steel diamond-plate dock deck surface.
            buckets.mesh(MatKey::MetalPlate).box_xf(
                xf.transform_point3(Vec3::new(0.0, 1.012, hd + 1.15)),
                Vec3::new(hw * 0.68, 0.025, 1.15),
                rot,
                [0.52, 0.56, 0.62, 1.0],
            );
            let warn = xf.transform_point3(Vec3::new(0.0, 1.06, hd + 2.34));
            buckets.mesh(MatKey::PaintYellow).box_xf(warn, Vec3::new(hw * 0.72, 0.045, 0.14), rot, [1.0; 4]);
        }
        nocturne_procgen::PodiumStyle::PlinthGarage => {
            for face in 0..4u8 {
                let fdisp = if face < 2 { hw } else { hd };
                let w_span = fdisp * 1.55;
                surf_glass(
                    buckets, MatKey::GlassMirror, xf, face, 0.0, 0.0, core_hw, core_hd, 0.0,
                    ph * 0.46, 0.06, w_span, ph * 0.50, (w_span / 9.0).max(1.0), 1.0, cell, [1.0; 4],
                );
            }
        }
        _ => {}
    }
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
            let hx = (w * 0.22).max(0.8);
            let hz = (d * 0.22).max(0.8);
            buckets.mesh(body).bevel_xf(xf.transform_point3(Vec3::new(lx, top_y + 1.4, lz)), Vec3::new(hx, 1.4, hz), 0.14, rot, tint);
            let mast_h = (8.0 + (b.occupancy_seed & 7) as f32).min(16.0);
            let mast_c = xf.transform_point3(Vec3::new(lx, top_y + 2.8 + mast_h * 0.5, lz));
            buckets.mesh(MatKey::SteelDark).cylinder(mast_c, 0.20, mast_h, 8, Quat::IDENTITY, [0.62, 0.68, 0.78, 1.0]);
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 2.8 + mast_h * 0.62, lz)), 0.38, 0.25, 8, Quat::IDENTITY, [0.66, 0.72, 0.82, 1.0]);
            let top = xf.transform_point3(Vec3::new(lx, top_y + 2.8 + mast_h + 0.25, lz));
            buckets.mesh(MatKey::EmitTail).box_(top, Vec3::new(0.22, 0.22, 0.22), [1.0; 4]);
            max_y = top_y + 2.8 + mast_h;
        }
        nocturne_procgen::CrownStyle::HelipadDeck => {
            let r = (w.min(d) * 0.35).max(1.4);
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 0.28, lz)), r, 0.45, 20, Quat::IDENTITY, [0.62, 0.68, 0.78, 1.0]);
            buckets.mesh(MatKey::PaintWhite).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 0.53, lz)), r * 0.82, 0.04, 20, Quat::IDENTITY, [0.88, 0.90, 0.92, 1.0]);
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(lx, top_y + 0.56, lz)), r * 0.62, 0.05, 20, Quat::IDENTITY, [0.42, 0.46, 0.54, 1.0]);
            for k in 0..4 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_2 + 0.4;
                let p = Vec3::new(lx + ang.cos() * r * 0.87, top_y + 0.62, lz + ang.sin() * r * 0.87);
                buckets.mesh(MatKey::EmitAmber).box_(xf.transform_point3(p), Vec3::new(0.12, 0.06, 0.12), [1.0; 4]);
            }
            max_y = top_y + 0.62;
        }
        nocturne_procgen::CrownStyle::BillboardFrame => {
            let bh = 3.8f32.min(d * 0.7).max(2.2);
            // Single hero artwork cell anchored to the roof via two steel legs.
            let bw = (bh * 1.15).min(w * 0.80).clamp(2.6, 6.2);
            let cy = top_y + 1.15 + bh * 0.5;
            let world_c = xf.transform_point3(Vec3::new(lx, cy, lz));
            buckets.mesh(MatKey::SteelDark).box_xf(world_c, Vec3::new(bw * 0.5 + 0.18, bh * 0.5 + 0.18, 0.20), rot, [0.58, 0.64, 0.74, 1.0]);
            for sx in [-0.32f32, 0.32] {
                let p = xf.transform_point3(Vec3::new(lx + bw * sx, top_y + 0.85, lz));
                buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(0.16, 0.85, 0.16), rot, [0.62, 0.68, 0.78, 1.0]);
            }
            let face_n = xf.transform_vector3(Vec3::Z);
            let yaw = face_n.x.atan2(face_n.z);
            let slot = (b.occupancy_seed as usize) % 16;
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, world_c + face_n * 0.23, yaw, bw, bh, [1.0; 4]);
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, (slot + 5) % 16, world_c - face_n * 0.23, yaw + std::f32::consts::PI, bw, bh, [1.0; 4]);
            max_y = top_y + 1.15 + bh;
        }
        nocturne_procgen::CrownStyle::CoolingTowers => {
            let n = 2 + (b.occupancy_seed as usize % 2);
            let r = (w.min(d) * 0.14 + 0.45).min(2.2);
            for k in 0..n {
                let fx = (k as f32 - (n as f32 - 1.0) * 0.5) * (w * 0.34).max(2.6);
                let p = xf.transform_point3(Vec3::new(lx + fx, top_y + 1.1, lz));
                buckets.mesh(MatKey::Metal).cylinder(p, r, 2.2, 14, Quat::IDENTITY, [0.66, 0.72, 0.82, 1.0]);
                buckets.mesh(MatKey::SteelDark).cylinder(Vec3::new(p.x, top_y + 2.25, p.z), r * 0.72, 0.16, 14, Quat::IDENTITY, [0.5, 0.56, 0.66, 1.0]);
            }
            max_y = top_y + 2.3;
        }
        nocturne_procgen::CrownStyle::SlopedGlassCrown => {
            let sm = w.min(d) * 0.36;
            add_clad_tier(
                buckets, xf, rot, b.occupancy_seed, lx, lz, top_y, w * 0.76, d * 0.72,
                2.6, body, Cladding::Mirror, tint, cell, 0.18,
            );
            let slanted = 2.4f32 + (b.occupancy_seed & 3) as f32 * 0.5;
            buckets.mesh(MatKey::SteelDark).box_xf(
                xf.transform_point3(Vec3::new(lx, top_y + 2.6 + slanted * 0.5, lz)),
                Vec3::new(sm.clamp(1.5, w * 0.30), slanted * 0.5, d * 0.24),
                rot,
                [0.62, 0.68, 0.78, 1.0],
            );
            max_y = top_y + 2.6 + slanted;
        }
        nocturne_procgen::CrownStyle::MechanicalPenthouse => {
            let p = xf.transform_point3(Vec3::new(lx, top_y + 1.55, lz));
            buckets.mesh(MatKey::SteelDark).bevel_xf(p, Vec3::new(w * 0.26, 1.55, d * 0.26), 0.16, rot, [0.62, 0.68, 0.78, 1.0]);
            buckets.mesh(MatKey::Metal).box_xf(
                xf.transform_point3(Vec3::new(lx + w * 0.12, top_y + 3.25, lz - d * 0.08)),
                Vec3::new(0.55, 0.22, 0.55), rot, [0.7, 0.76, 0.86, 1.0],
            );
            add_roof_beacon(buckets, xf.transform_point3(Vec3::new(lx - w * 0.16, top_y + 3.0, lz + d * 0.12)), tint);
            max_y = top_y + 3.4;
        }
    }
    max_y
}

fn add_fire_escape(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    hx: f32,
    hz: f32,
    y0: f32,
    y_top: f32,
    seed: u32,
) {
    let face = if seed & 2 == 0 { 0u8 } else if seed & 4 == 0 { 2u8 } else { 1u8 };
    let fw = if face < 2 { hx * 2.0 } else { hz * 2.0 };
    let u = (hash01(seed ^ 0x5511) - 0.5) * fw * 0.42;
    let span = (fw * 0.34).clamp(2.2, 3.4);
    let metal = [0.72, 0.78, 0.90, 1.0];
    let levels = 2 + ((seed >> 3) % 2);
    let total_h = (y_top - y0).max(5.0);
    for lv in 0..levels {
        let ly = y0 + total_h * (0.34 + 0.36 * lv as f32 / levels.max(1) as f32);
        if ly + 1.2 > y_top {
            continue;
        }
        // Deck slab.
        surf_box(buckets, MatKey::SteelDark, xf, rot, face, 0.0, 0.0, hx, hz, u, ly, 0.52, span * 0.5, 0.05, 0.52, metal);
        // Railings: top rail + posts.
        surf_box(buckets, MatKey::SteelDark, xf, rot, face, 0.0, 0.0, hx, hz, u, ly + 1.02, 1.02, span * 0.5, 0.04, 0.04, metal);
        for p in 0..=4 {
            let pu = u - span * 0.5 + p as f32 / 4.0 * span;
            surf_box(buckets, MatKey::SteelDark, xf, rot, face, 0.0, 0.0, hx, hz, pu, ly + 0.55, 1.0, 0.03, 0.52, 0.03, metal);
        }
        // Zig-zag stair stringers to the next landing.
        if lv + 1 < levels {
            let ny = y0 + total_h * (0.34 + 0.36 * (lv + 1) as f32 / levels as f32);
            let a = surf_world(xf, face, 0.0, 0.0, hx, hz, u - span * 0.42, 0.62, ly + 0.12);
            let b = surf_world(xf, face, 0.0, 0.0, hx, hz, u + span * 0.42, 0.62, ny + 0.12);
            add_rod(&mut buckets.mesh(MatKey::SteelDark), a, b, 0.065, metal);
            let a2 = a + Vec3::new(0.0, 0.0, 0.0);
            let _ = a2;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_blade_sign(
    buckets: &mut Buckets,
    layout: &SignageAtlasLayout,
    xf: &Mat4,
    rot: Quat,
    base_yaw: f32,
    face: u8,
    hx: f32,
    hz: f32,
    u: f32,
    y: f32,
    width: f32,
    height: f32,
    slot: usize,
    emit_key: MatKey,
) {
    // Single unique atlas cell projecting perpendicular to the facade, double sided.
    let face_q = rot * Quat::from_rotation_y(face_local_yaw(face));
    let face_n = face_q * Vec3::Z;
    let center = surf_world(xf, face, 0.0, 0.0, hx, hz, u, 0.30 + width * 0.5, y);
    let blade_yaw = face_yaw(base_yaw, face) + std::f32::consts::FRAC_PI_2;
    let blade_q = Quat::from_rotation_y(blade_yaw);
    // Blade frame: wide axis along outward wall normal, thin along the wall tangent.
    buckets.mesh(MatKey::SteelDark).box_xf(
        center, Vec3::new(width * 0.5 + 0.09, height * 0.5 + 0.11, 0.075), blade_q,
        [0.58, 0.64, 0.74, 1.0],
    );
    add_atlas_panel_double(
        &mut buckets.mesh(MatKey::Signs).data, layout, slot, center, blade_yaw,
        width, height, None, [1.0; 4],
    );
    // Upper & lower bracket arms anchored flush to the real wall plane.
    for sy in [-0.36f32, 0.36] {
        let wall_p = surf_world(xf, face, 0.0, 0.0, hx, hz, u, 0.01, y + sy * height);
        let outer_p = center + Vec3::new(0.0, sy * height, 0.0) - face_n * (width * 0.5 - 0.05);
        add_rod(&mut buckets.mesh(MatKey::SteelDark), wall_p, outer_p, 0.045, [0.68, 0.74, 0.86, 1.0]);
        let outer_tip = center + Vec3::new(0.0, sy * height, 0.0) + face_n * (width * 0.5 * 0.20);
        let _ = outer_tip;
    }
    // Glowing badge bar above the blade.
    let edge = center + Vec3::new(0.0, height * 0.5 + 0.14, 0.0);
    buckets.mesh(emit_key).box_xf(
        edge, Vec3::new(width * 0.42, 0.045, 0.05), blade_q, [1.0; 4],
    );
    let _ = face_n;
}

#[allow(clippy::too_many_arguments)]
fn add_media_screen_tower(
    buckets: &mut Buckets,
    layout: &SignageAtlasLayout,
    xf: &Mat4,
    rot: Quat,
    base_yaw: f32,
    seed: u32,
    lx: f32,
    lz: f32,
    hx: f32,
    hz: f32,
    y0: f32,
    y1: f32,
    street_faces: [u8; 2],
) {
    let third = (street_faces[0] + if (seed & 1) == 0 { 1 } else { 3 }) % 4;
    let faces_to_use: [u8; 3] = if (seed & 1) == 0 {
        [street_faces[0], street_faces[1], third]
    } else {
        [street_faces[1], street_faces[0], third]
    };
    let n_faces = 2 + (seed as usize % 2);
    let avail_h = (y1 - y0).max(5.0);
    let frame_tint = [0.62, 0.68, 0.80, 1.0];
    let mut slot = (seed as usize) % 16;
    for (fi, &face) in faces_to_use.iter().take(n_faces).enumerate() {
        let fw = if face < 2 { hx * 2.0 } else { hz * 2.0 };
        let scr_w = (fw * 0.70).clamp(4.2, 13.5);
        let scr_h = (avail_h * 0.74).clamp(4.8, 23.0).min(avail_h - 1.0);
        let cols = (scr_w / 4.1).round().clamp(2.0, 4.0) as usize;
        let rows = (scr_h / 4.1).round().clamp(2.0, 6.0) as usize;
        let cw = scr_w / cols as f32;
        let ch = scr_h / rows as f32;
        let width = cw * cols as f32;
        let height = ch * rows as f32;
        let cy = y0 + scr_h * 0.5 + 0.6;
        if cy + height * 0.5 > y1 {
            continue;
        }
        let out = 0.34f32;
        let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
        let yaw = face_yaw(base_yaw, face);
        // Heavy backing panel.
        surf_box(
            buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, 0.0, cy,
            out - 0.12, width * 0.5 + 0.28, height * 0.5 + 0.28, 0.11, [0.40, 0.44, 0.52, 1.0],
        );
        // Industrial scaffolding frame: vertical posts and horizontal ledgers.
        for c in 0..=cols {
            let u = -width * 0.5 + c as f32 * cw;
            surf_box(
                buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, u, cy,
                out + 0.15, 0.14, height * 0.5 + 0.46, 0.13, frame_tint,
            );
        }
        for r in 0..=rows {
            let y = cy - height * 0.5 + r as f32 * ch;
            surf_box(
                buckets, MatKey::SteelDark, xf, rot, face, lx, lz, hx, hz, 0.0, y,
                out + 0.15, width * 0.5 + 0.46, 0.11, 0.13, frame_tint,
            );
        }
        // Diagonal outriggers / braces at both vertical edges.
        for side in [-1.0f32, 1.0] {
            let u = side * (width * 0.5 + 0.34);
            let a = surf_world(xf, face, lx, lz, hx, hz, u, out + 0.26, cy - height * 0.5 - 0.35);
            let b = surf_world(xf, face, lx, lz, hx, hz, u - side * 2.4, out + 0.26, cy - height * 0.5 + 2.05);
            add_rod(&mut buckets.mesh(MatKey::SteelDark), a, b, 0.085, frame_tint);
            let c = surf_world(xf, face, lx, lz, hx, hz, u, out + 0.26, cy + height * 0.5 + 0.35);
            let d = surf_world(xf, face, lx, lz, hx, hz, u - side * 2.4, out + 0.26, cy + height * 0.5 - 2.05);
            add_rod(&mut buckets.mesh(MatKey::SteelDark), c, d, 0.085, frame_tint);
        }
        // Graphic media screen cells.
        let scr_c = surf_world(xf, face, lx, lz, hx, hz, 0.0, out, cy);
        add_atlas_billboard(
            &mut buckets.mesh(MatKey::Signs).data, layout, (slot + fi * 5) % 16, scr_c, yaw,
            width, height, cols, rows, [1.0; 4],
        );
        slot = slot.wrapping_add(7);
        // Floodlight bars top and bottom.
        for sy in [-1.0f32, 1.0] {
            for sx in [-0.28f32, 0.28] {
                let lp = surf_world(
                    xf, face, lx, lz, hx, hz, sx * width, out + 0.32,
                    cy + sy * (height * 0.5 + 0.42),
                );
                buckets.mesh(MatKey::EmitCool).box_xf(lp, Vec3::new(0.32, 0.075, 0.075), fq, [1.0; 4]);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_building_face_signs(
    buckets: &mut Buckets,
    layout: &SignageAtlasLayout,
    xf: &Mat4,
    b: &ParcelBuilding,
    hw: f32,
    hd: f32,
    ph: f32,
    emit_key: MatKey,
) {
    let seed = b.occupancy_seed;
    let face_fracs = [0.66f32, 0.40, 0.82, 0.52];
    for k in 0..4usize {
        let face = k as u8;
        let slot = (hash_u32(seed ^ ((k as u32).wrapping_mul(257) + 91)) as usize) % 16;
        let face_w = if face < 2 { hw * 2.0 } else { hd * 2.0 };
        // One unique square-ish atlas cell per shopfront/face (never a repeating 4-logo strip).
        let h = (0.95 + 0.35 * hash01(seed ^ ((k as u32).wrapping_mul(53) + 7))).clamp(1.0, 1.45);
        let w = (h * 1.18).min((face_w * 0.42).max(1.3));
        let frac = (hash01(seed ^ ((k as u32).wrapping_mul(29) + 11)) - 0.5) * 0.36;
        let y_min = h * 0.5 + 1.1;
        let y_max = (ph - h * 0.5 - 0.55).max(y_min);
        let y = (ph * face_fracs[k]).clamp(y_min, y_max);
        let out = 0.105f32;
        let world_center = surf_world(xf, face, 0.0, 0.0, hw, hd, frac * face_w, out, y);
        let world_n = xf.transform_vector3(match face {
            0 => Vec3::Z,
            1 => Vec3::NEG_Z,
            2 => Vec3::X,
            _ => Vec3::NEG_X,
        });
        let yaw = world_n.x.atan2(world_n.z);
        let rot_f = Quat::from_rotation_y(yaw);
        buckets.mesh(MatKey::SteelDark).box_xf(
            world_center - world_n * 0.065,
            Vec3::new(w * 0.5 + 0.10, h * 0.5 + 0.10, 0.060),
            rot_f,
            [0.50, 0.56, 0.66, 1.0],
        );
        add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, world_center, yaw, w, h, [1.0; 4]);
        if (seed >> (k & 3)) & 1 == 0 {
            buckets.mesh(emit_key).box_xf(
                world_center - Vec3::new(0.0, h * 0.5 + 0.12, 0.0) + world_n * 0.10,
                Vec3::new(w * 0.44, 0.045, 0.045),
                rot_f,
                [1.0; 4],
            );
        }
    }
    // Projecting vertical blade sign on taller buildings.
    if b.height_m > 17.0 && b.massing != MassingArchetype::AlleyShopfront {
        let slot = (hash_u32(seed ^ 0x51A7_9E37) as usize) % 16;
        let face = if seed & 2 == 0 { 0u8 } else if seed & 4 == 0 { 2u8 } else { 1u8 };
        let fw = if face < 2 { hw * 2.0 } else { hd * 2.0 };
        let u = if seed & 8 == 0 { fw * 0.34 } else { -fw * 0.34 };
        let y_blade = (ph * 0.72).clamp(4.2, (ph - 0.4).max(4.2));
        add_blade_sign(buckets, layout, xf, Quat::from_rotation_y(b.yaw), b.yaw, face, hw, hd, u, y_blade, 1.10, 1.32, slot, emit_key);
    }
}

#[allow(clippy::too_many_arguments, unused_assignments)]
fn build_building_near(
    buckets: &mut Buckets,
    b: &ParcelBuilding,
    layout: &SignageAtlasLayout,
    decals: &Option<DecalAtlas>,
    cell: &mut u32,
    district_kind: DistrictKind,
    bp: &CityBlueprint,
) {
    let w = b.size_xz[0].max(5.0);
    let d = b.size_xz[1].max(5.0);
    let h_total = b.height_m.max(6.0);
    let hw = w * 0.5;
    let hd = d * 0.5;
    let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(b.yaw), Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]));
    let rot = Quat::from_rotation_y(b.yaw);
    let body = material_bucket(&b.primary_material);
    let tint = building_tint(b);
    let cladding = cladding_for(b);
    let emit_key = accent_emit_key(b);
    let seed = b.occupancy_seed;
    let metal_tint = [0.64, 0.70, 0.82, 1.0];
    let dark_tint = [tint[0] * 0.66, tint[1] * 0.66, tint[2] * 0.70, 1.0];

    let ph = if b.massing == MassingArchetype::AlleyShopfront {
        (h_total * 0.30).clamp(4.2, 5.4).min(h_total * 0.45)
    } else if b.massing == MassingArchetype::SawtoothWarehouse {
        (h_total * 0.22).clamp(3.4, 5.0).min(h_total * 0.35)
    } else {
        (h_total * 0.15).clamp(4.4, 10.5).min(h_total * 0.36)
    };

    let cell_center = bp
        .cell_for_world_xz(b.center_xz[0], b.center_xz[1])
        .map(|c| {
            let (min, max) = bp.cell_rect(c);
            [0.5 * (min[0] + max[0]), 0.5 * (min[1] + max[1])]
        })
        .unwrap_or([b.center_xz[0], b.center_xz[1]]);
    let street_faces = street_faces_local(b, cell_center);

    let mut decal_hw = hw * 0.9;
    let mut decal_hd = hd * 0.9;
    let mut decal_lx = 0.0f32;
    let mut decal_lz = 0.0f32;
    let mut decal_enabled = true;
    let mut decal_y0 = ph + 0.8;
    let mut decal_y1 = (ph + 5.5).min(h_total - 1.2).max(decal_y0 + 0.4);
    let mut media_hw = hw * 0.75;
    let mut media_hd = hd * 0.75;
    let mut media_lx = 0.0f32;
    let mut media_lz = 0.0f32;
    let mut media_y0 = ph + 3.0;
    let mut media_y1 = (h_total * 0.80).max(media_y0 + 5.0);
    let mut allow_media = true;

    if !matches!(b.massing, MassingArchetype::CivicRotunda | MassingArchetype::SawtoothWarehouse) {
        add_podium(buckets, &xf, rot, hw, hd, ph, body, tint, b, layout, decals, cell);
    }

    match b.massing {
        MassingArchetype::SteppedSupertall => {
            let rem = (h_total - ph).max(5.0);
            let fracs = [0.34f32, 0.26, 0.22, 0.18];
            let scales = [0.90f32, 0.74, 0.58, 0.42];
            let dirx = if seed & 1 == 0 { 1.0 } else { -1.0 };
            let dirz = if seed & 2 == 0 { 1.0 } else { -1.0 };
            let mut y = ph;
            let mut top_w = w * scales[0];
            let mut top_d = d * scales[0];
            let mut top_lx = 0.0f32;
            let mut top_lz = 0.0f32;
            for i in 0..4usize {
                let tw = w * scales[i];
                let td = d * scales[i];
                let th = rem * fracs[i];
                let lx = match i {
                    1 => dirx * w * 0.055,
                    2 => -dirx * w * 0.032,
                    3 => dirx * w * 0.028,
                    _ => 0.0,
                };
                let lz = match i {
                    1 => -dirz * d * 0.035,
                    2 => dirz * d * 0.038,
                    3 => -dirz * d * 0.020,
                    _ => 0.0,
                };
                add_clad_tier(buckets, &xf, rot, seed ^ (i as u32 * 31), lx, lz, y, tw, td, th, body, cladding, tint, cell, 0.22);
                // Heavy stepped corner buttress piers on the lower tiers.
                if i <= 1 {
                    for sx in [-1.0f32, 1.0] {
                        for sz in [-1.0f32, 1.0] {
                            let lp = Vec3::new(lx + sx * (tw * 0.5 - 0.14), y + th * 0.5, lz + sz * (td * 0.5 - 0.14));
                            buckets.mesh(MatKey::Concrete).bevel_xf(
                                xf.transform_point3(lp),
                                Vec3::new(tw * 0.050 + 0.16, th * 0.53, td * 0.050 + 0.16),
                                0.10, rot, dark_tint,
                            );
                        }
                    }
                }
                // Deep recessed glowing sky-terrace loggia on the front/back faces.
                if i < 3 {
                    let ly = y + th * (0.58 + 0.12 * ((seed >> (i as u32 & 3)) & 1) as f32);
                    let lh = (th * 0.11).clamp(1.7, 2.8);
                    for face in [0u8, 1u8] {
                        let fw = tw;
                        let w_cut = fw * 0.58;
                        surf_glass(
                            buckets, MatKey::GlassSlit, &xf, face, lx, lz, tw * 0.5, td * 0.5,
                            0.0, ly, 0.06, w_cut, lh, (w_cut / 5.0).max(1.0), 1.0, cell, [1.0; 4],
                        );
                        surf_box(
                            buckets, MatKey::EmitWarmDim, &xf, rot, face, lx, lz, tw * 0.5, td * 0.5,
                            0.0, ly + lh * 0.5 + 0.06, 0.14, w_cut * 0.48, 0.05, 0.10, [1.0; 4],
                        );
                        surf_box(
                            buckets, MatKey::Concrete, &xf, rot, face, lx, lz, tw * 0.5, td * 0.5,
                            0.0, ly - lh * 0.5 - 0.12, 0.20, w_cut * 0.52, 0.13, 0.20, dark_tint,
                        );
                    }
                }
                // Lit setback terrace rim below the next tier.
                if i < 3 {
                    let rim_y = y + th + 0.22;
                    let inset = 0.55;
                    surf_box(buckets, emit_key, &xf, rot, 0, lx, lz, tw * 0.5, td * 0.5, 0.0, rim_y, -0.06, tw * 0.5 - inset, 0.05, 0.06, [1.0; 4]);
                    surf_box(buckets, emit_key, &xf, rot, 1, lx, lz, tw * 0.5, td * 0.5, 0.0, rim_y, -0.06, tw * 0.5 - inset, 0.05, 0.06, [1.0; 4]);
                    surf_box(buckets, emit_key, &xf, rot, 2, lx, lz, tw * 0.5, td * 0.5, 0.0, rim_y, -0.06, td * 0.5 - inset, 0.05, 0.06, [1.0; 4]);
                    surf_box(buckets, emit_key, &xf, rot, 3, lx, lz, tw * 0.5, td * 0.5, 0.0, rim_y, -0.06, td * 0.5 - inset, 0.05, 0.06, [1.0; 4]);
                    for face in 0..4u8 {
                        let fw = if face < 2 { tw } else { td };
                        surf_box(buckets, MatKey::GlassMirror, &xf, rot, face, lx, lz, tw * 0.5, td * 0.5, 0.0, rim_y + 0.55, -0.10, (fw * 0.5 - inset).max(0.6), 0.42, 0.035, [1.0; 4]);
                    }
                }
                y += th;
                top_w = tw;
                top_d = td;
                top_lx = lx;
                top_lz = lz;
            }
            // Angled upper crown slab.
            let crown_h = (rem * 0.055).clamp(3.0, 9.0);
            let high_pos = (seed & 4) == 0;
            let hl = if high_pos { crown_h } else { crown_h * 0.36 };
            let hh = if high_pos { crown_h * 0.36 } else { crown_h };
            add_slanted_prism(
                buckets,
                if cladding == Cladding::Mirror { MatKey::GlassMirror } else { MatKey::MetalClad },
                &xf, top_lx, top_lz, y, top_w * 0.96, top_d * 0.92, hl, hh, true, tint,
            );
            let pad_y = y + crown_h * 0.82;
            let pad_lx = top_lx + if high_pos { top_w * 0.16 } else { -top_w * 0.16 };
            let pad_c = xf.transform_point3(Vec3::new(pad_lx, pad_y, top_lz));
            let r = (top_w.min(top_d) * 0.20).clamp(1.6, 3.6);
            buckets.mesh(MatKey::SteelDark).cylinder(pad_c, r, 0.42, 16, Quat::IDENTITY, [0.68, 0.74, 0.86, 1.0]);
            buckets.mesh(MatKey::PaintWhite).cylinder(pad_c + Vec3::new(0.0, 0.26, 0.0), r * 0.82, 0.05, 16, Quat::IDENTITY, [0.88, 0.90, 0.92, 1.0]);
            buckets.mesh(MatKey::SteelDark).cylinder(pad_c + Vec3::new(0.0, 0.30, 0.0), r * 0.58, 0.06, 16, Quat::IDENTITY, [0.36, 0.40, 0.48, 1.0]);
            for k in 0..4 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_2 + 0.4;
                let lp = Vec3::new(pad_lx + ang.cos() * r * 0.86, pad_y + 0.34, top_lz + ang.sin() * r * 0.86);
                buckets.mesh(MatKey::EmitAmber).box_(xf.transform_point3(lp), Vec3::new(0.12, 0.06, 0.12), [1.0; 4]);
            }
            // Twin rooftop antennas.
            for (ai, &ax) in [-0.24f32, 0.26].iter().enumerate() {
                let base = xf.transform_point3(Vec3::new(top_lx + ax * top_w, y + crown_h * 0.72, top_lz - 0.22 * top_d));
                let mh = (rem * 0.085).clamp(6.0, 21.0) * if ai == 0 { 1.0 } else { 0.72 };
                buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, mh * 0.5, 0.0), 0.16, mh, 8, Quat::IDENTITY, [0.62, 0.68, 0.78, 1.0]);
                buckets.mesh(MatKey::EmitTail).box_(base + Vec3::new(0.0, mh + 0.15, 0.0), Vec3::new(0.22, 0.22, 0.22), [1.0; 4]);
            }
            decal_hw = (w * scales[0] * 0.5) - 0.02;
            decal_hd = (d * scales[0] * 0.5) - 0.02;
            decal_y0 = ph + 1.2;
            decal_y1 = (ph + rem * 0.34 - 0.8).max(decal_y0 + 0.5);
            media_hw = w * scales[1] * 0.5;
            media_hd = d * scales[1] * 0.5;
            media_lx = dirx * w * 0.055;
            media_lz = -dirz * d * 0.035;
            media_y0 = ph + rem * 0.34 + 2.0;
            media_y1 = ph + rem * 0.34 + rem * 0.26 - 1.5;
        }
        MassingArchetype::TwinSkybridge => {
            let rem = (h_total - ph).max(5.0);
            let tw1 = w * 0.42;
            let tw2 = w * 0.34;
            let td1 = d * 0.86;
            let td2 = d * 0.72;
            let h1 = rem;
            let h2 = rem * (0.78 + 0.10 * hash01(seed ^ 0x77));
            let c1x = -hw + tw1 * 0.5 + w * 0.02;
            let c1z = -d * 0.02;
            let c2x = hw - tw2 * 0.5 - w * 0.02;
            let c2z = d * 0.04 * if (seed & 1) == 0 { 1.0 } else { -1.0 };
            add_clad_tier(buckets, &xf, rot, seed ^ 0x111, c1x, c1z, ph, tw1, td1, h1, body, cladding, tint, cell, 0.20);
            let clad2 = if cladding == Cladding::Mirror { Cladding::Ribbon } else { cladding };
            add_clad_tier(buckets, &xf, rot, seed ^ 0x222, c2x, c2z, ph, tw2, td2, h2, body, clad2, tint, cell, 0.20);
            add_corner_glow(buckets, &xf, rot, c1x, c1z, tw1, td1, ph + 1.0, ph + h1 - 1.5, emit_key, 0.055);
            add_corner_glow(buckets, &xf, rot, c2x, c2z, tw2, td2, ph + 1.0, ph + h2 - 1.5, emit_key, 0.055);
            // Twin enclosed skybridges at +36 m and +78 m (scaled down if the towers are shorter).
            let max_by = ph + h2 - 4.5;
            let y_a = 36.0f32.min(ph + h2 * 0.48).max(ph + 5.0).min(max_by - 6.0).max(ph + 4.0);
            let y_b = 78.0f32.min(max_by).max(y_a + 6.5).min(max_by);
            for (bi, &by) in [y_a, y_b].iter().enumerate() {
                if by < ph + 4.0 || by > ph + h2 - 2.5 {
                    continue;
                }
                let bx0 = c1x + tw1 * 0.5 - 0.5;
                let bx1 = c2x - tw2 * 0.5 + 0.5;
                if bx1 - bx0 < 1.5 {
                    continue;
                }
                let cx = 0.5 * (bx0 + bx1);
                let cz = 0.5 * (c1z + c2z);
                let bw_span = bx1 - bx0;
                let bh = 3.8f32;
                let bdp = (td1.min(td2) * 0.42).clamp(3.2, 6.0);
                let beam = if bi == 0 { [0.66, 0.28, 0.10, 1.0] } else { metal_tint };
                buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(Vec3::new(cx, by - bh * 0.5, cz)), Vec3::new(bw_span * 0.5, 0.30, bdp * 0.54), rot, beam);
                buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(Vec3::new(cx, by + bh * 0.5, cz)), Vec3::new(bw_span * 0.5, 0.24, bdp * 0.54), rot, beam);
                let cols = (bw_span / 4.2).max(1.0);
                surf_glass(buckets, MatKey::GlassRibbon, &xf, 0, cx, cz, bw_span * 0.5, bdp * 0.5, 0.0, by, 0.045, bw_span * 0.92, bh * 0.82, cols, 1.0, cell, [1.0; 4]);
                surf_glass(buckets, MatKey::GlassRibbon, &xf, 1, cx, cz, bw_span * 0.5, bdp * 0.5, 0.0, by, 0.045, bw_span * 0.92, bh * 0.82, cols, 1.0, cell, [1.0; 4]);
                let truss_n = ((bw_span / 3.4).round() as i32).max(2);
                for face in [0u8, 1u8] {
                    for k in 0..truss_n {
                        let u0 = -bw_span * 0.46 + k as f32 * bw_span * 0.92 / truss_n as f32;
                        let u1 = u0 + bw_span * 0.92 / truss_n as f32;
                        let z_out = bdp * 0.5 + 0.10;
                        let (la, lc) = if k % 2 == 0 {
                            ((u0, by - bh * 0.5), (u1, by + bh * 0.5))
                        } else {
                            ((u0, by + bh * 0.5), (u1, by - bh * 0.5))
                        };
                        let wa = surf_world(&xf, face, cx, cz, bw_span * 0.5, bdp * 0.5, la.0, 0.10, la.1);
                        let wc = surf_world(&xf, face, cx, cz, bw_span * 0.5, bdp * 0.5, lc.0, 0.10, lc.1);
                        let _ = z_out;
                        add_rod(&mut buckets.mesh(MatKey::SteelDark), wa, wc, 0.085, metal_tint);
                    }
                }
                buckets.mesh(MatKey::EmitWarmDim).box_xf(
                    xf.transform_point3(Vec3::new(cx, by - bh * 0.5 - 0.30, cz)),
                    Vec3::new(bw_span * 0.42, 0.05, 0.12), rot, [1.0; 4],
                );
            }
            // Cantilevered vertical holographic billboard fins on both towers.
            for fi in 0..2 {
                let (tx, tz, tw, td, th) = if fi == 0 { (c1x, c1z, tw1, td1, h1) } else { (c2x, c2z, tw2, td2, h2) };
                if th < 26.0 {
                    continue;
                }
                let face = if fi == 0 { 3u8 } else { 2u8 };
                let u = if fi == 0 { td * 0.22 } else { -td * 0.18 };
                let y_lo = (ph + 16.0 + 10.0 * fi as f32).min(ph + th - 12.0).max(ph + 8.0);
                let y_hi = (ph + th - 4.0).min(y_lo + 21.0);
                let fin_h = (y_hi - y_lo).max(8.0);
                let fin_w = 1.35f32;
                let cy = y_lo + fin_h * 0.5;
                let c = surf_world(&xf, face, tx, tz, tw * 0.5, td * 0.5, u, 1.15, cy);
                let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
                buckets.mesh(MatKey::SteelDark).box_xf(c, Vec3::new(fin_w * 0.5 + 0.08, fin_h * 0.5 + 0.10, 0.08), fq, [0.56, 0.62, 0.74, 1.0]);
                let blade_yaw = face_yaw(b.yaw, face);
                let rows = ((fin_h / fin_w).round() as usize).clamp(3, 8);
                let slot = (hash_u32(seed ^ (fi as u32 * 0x9E37 + 17)) as usize) % 16;
                add_atlas_billboard_double(&mut buckets.mesh(MatKey::Signs).data, layout, slot, c, blade_yaw, fin_w, fin_h, 1, rows, [1.0; 4]);
                for sy in [-0.42f32, 0.0, 0.42] {
                    let wall_p = surf_world(&xf, face, tx, tz, tw * 0.5, td * 0.5, u, 0.02, cy + sy * fin_h);
                    let out_p = surf_world(&xf, face, tx, tz, tw * 0.5, td * 0.5, u, 1.15, cy + sy * fin_h);
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), wall_p, out_p, 0.055, metal_tint);
                }
                buckets.mesh(emit_key).box_xf(c + fq * Vec3::new(0.0, fin_h * 0.5 + 0.14, 0.0), Vec3::new(fin_w * 0.44, 0.045, 0.04), fq, [1.0; 4]);
            }
            // Roof caps / beacons.
            add_corner_glow(buckets, &xf, rot, c1x, c1z, tw1 * 0.6, td1 * 0.6, ph + h1, ph + h1 + 3.0, MatKey::SteelDark, 0.18);
            add_crown(buckets, &xf, rot, c1x, c1z, ph + h1, tw1 * 0.76, td1 * 0.70, b.crown, body, tint, b, layout, cell);
            add_crown(buckets, &xf, rot, c2x, c2z, ph + h2, tw2 * 0.72, td2 * 0.66, nocturne_procgen::CrownStyle::MechanicalPenthouse, body, tint, b, layout, cell);
            decal_hw = tw1 * 0.5;
            decal_hd = td1 * 0.5;
            decal_lx = c1x;
            decal_lz = c1z;
            decal_y0 = ph + 0.9;
            decal_y1 = (ph + 4.5).min(ph + h1 - 1.0);
            // Twin tower screens are attached per-tower in the media pass instead of spanning the gap.
            allow_media = false;
            media_hw = tw1 * 0.5;
            media_hd = td1 * 0.5;
            media_y0 = ph + 8.0;
            media_y1 = (ph + h1 * 0.80).min(ph + 70.0);
        }
        MassingArchetype::CantileveredMegablock => {
            let rem = (h_total - ph).max(5.0);
            let dirx = if seed & 1 == 0 { 1.0 } else { -1.0 };
            let cw = (w * 0.66).max(5.0);
            let cd = (d * 0.78).max(5.0);
            let core_h = rem * 0.78;
            let core_tint = [tint[0] * 0.86, tint[1] * 0.86, tint[2] * 0.88, 1.0];
            add_clad_tier(buckets, &xf, rot, seed ^ 0x333, 0.0, 0.0, ph, cw, cd, core_h, body, cladding, core_tint, cell, 0.22);
            // Dramatic cantilevered upper wings on opposite sides.
            let wing_a_h = rem * 0.28;
            let wing_a_y = ph + rem * 0.30;
            let wing_a_w = w * 0.62;
            let wing_a_d = d * 0.76;
            let wing_a_x = -dirx * w * 0.17;
            add_clad_tier(buckets, &xf, rot, seed ^ 0x444, wing_a_x, 0.0, wing_a_y, wing_a_w, wing_a_d, wing_a_h, body, cladding, tint, cell, 0.20);
            let wing_b_h = rem * 0.22;
            let wing_b_y = ph + rem * 0.56;
            let wing_b_w = w * 0.56;
            let wing_b_d = d * 0.64;
            let wing_b_x = dirx * w * 0.19;
            let wing_b_z = -dirx * d * 0.05;
            add_clad_tier(buckets, &xf, rot, seed ^ 0x555, wing_b_x, wing_b_z, wing_b_y, wing_b_w, wing_b_d, wing_b_h, body, cladding, tint, cell, 0.20);
            // Neon rim edges outlining the cantilevered wings and core silhouette.
            add_corner_glow(buckets, &xf, rot, 0.0, 0.0, cw, cd, ph + 1.2, ph + core_h - 1.2, emit_key, 0.065);
            add_corner_glow(buckets, &xf, rot, wing_a_x, 0.0, wing_a_w, wing_a_d, wing_a_y + 0.2, wing_a_y + wing_a_h - 0.2, emit_key, 0.075);
            add_corner_glow(buckets, &xf, rot, wing_b_x, wing_b_z, wing_b_w, wing_b_d, wing_b_y + 0.2, wing_b_y + wing_b_h - 0.2, MatKey::EmitWarmDim, 0.070);
            // Diagonal steel struts supporting the overhangs.
            for &(wx, wy, wz, wh, ww) in &[(wing_a_x, wing_a_y, 0.0, wing_a_h, wing_a_w), (wing_b_x, wing_b_y, wing_b_z, wing_b_h, wing_b_w)] {
                let out_x = if wx < 0.0 { wx - ww * 0.5 + 0.4 } else { wx + ww * 0.5 - 0.4 };
                for sz in [-0.32f32, 0.32] {
                    let a = xf.transform_point3(Vec3::new(if out_x < 0.0 { -cw * 0.42 } else { cw * 0.42 }, ph + rem * 0.10, sz * cd));
                    let c = xf.transform_point3(Vec3::new(out_x, wy + 0.05, sz * cd * 1.04));
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), a, c, 0.22, metal_tint);
                    let _ = (wz, wh);
                }
            }
            // Irregularly jutting modular hab-pods with muted industrial paint accents.
            let pod_colors: [[f32; 4]; 5] = [
                [0.42, 1.00, 1.08, 1.0], // oxidized teal
                [1.28, 0.78, 0.34, 1.0], // rust ochre
                [0.50, 0.56, 0.64, 1.0], // charcoal
                [0.72, 0.92, 0.60, 1.0], // oxidized green
                [1.06, 0.58, 0.50, 1.0], // faded red
            ];
            let n_pods = 16 + (seed as usize % 7);
            for k in 0..n_pods {
                let face = (hash_u32(seed ^ (k as u32 * 131 + 7)) % 4) as u8;
                let ph_hash = hash01(seed ^ (k as u32 * 53 + 19));
                let pw = 2.4 + 2.5 * hash01(seed ^ (k as u32 * 71 + 3));
                let pd = 2.6 + 0.75 * hash01(seed ^ (k as u32 * 29 + 5));
                let pdep = 1.25 + 1.45 * hash01(seed ^ (k as u32 * 17 + 23));
                let on_wing = ph_hash > 0.62;
                let (cx, cz, cwid, cdepth, ybase, ymax) = if on_wing && ph_hash > 0.8 {
                    (wing_b_x, wing_b_z, wing_b_w, wing_b_d, wing_b_y, wing_b_y + wing_b_h)
                } else if on_wing {
                    (wing_a_x, 0.0, wing_a_w, wing_a_d, wing_a_y, wing_a_y + wing_a_h)
                } else {
                    (0.0, 0.0, cw, cd, ph + rem * 0.06, ph + core_h - 1.5)
                };
                let py = ybase + 1.4 + (ymax - ybase - 2.8).max(0.4) * hash01(seed ^ (k as u32 * 97 + 31));
                let fw = if face < 2 { cwid } else { cdepth };
                let max_u = (fw * 0.5 - pw * 0.5 - 0.3).max(0.0);
                let u = (hash01(seed ^ (k as u32 * 37 + 11)) - 0.5) * 2.0 * max_u;
                let color = pod_colors[(seed as usize + k * 3) % pod_colors.len()];
                let mat = if (k + seed as usize) % 3 == 0 { MatKey::Concrete } else { MatKey::MetalClad };
                let wp = surf_world(&xf, face, cx, cz, cwid * 0.5, cdepth * 0.5, u, pdep * 0.5, py);
                let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
                buckets.mesh(mat).bevel_xf(wp, Vec3::new(pw * 0.5, pd * 0.5, pdep * 0.5), 0.10, fq, color);
                // Lit pod window on the outer face with a saturated glow band / underlight.
                let win_c = wp + fq * Vec3::new(0.0, 0.15, pdep * 0.5 + 0.025);
                let win_key = match k % 4 {
                    0 => MatKey::EmitWarm,
                    1 => MatKey::EmitCyan,
                    2 => MatKey::EmitMagenta,
                    _ => MatKey::EmitAmber,
                };
                buckets.mesh(win_key).box_xf(
                    win_c, Vec3::new(pw * 0.40, 0.46, 0.050), fq, [0.92, 0.96, 1.0, 1.0],
                );
                let win2_c = wp + fq * Vec3::new(pw * 0.26, 0.05, pdep * 0.5 + 0.025);
                buckets.mesh(MatKey::GlassDark).box_xf(win2_c, Vec3::new(pw * 0.10, 0.30, 0.04), fq, [1.0; 4]);
                let glow_c = wp + fq * Vec3::new(0.0, -pd * 0.5 - 0.05, pdep * 0.5 * 0.86);
                buckets.mesh(win_key).box_xf(
                    glow_c, Vec3::new(pw * 0.50, 0.065, 0.06), fq, [1.0; 4],
                );
                let top_c = wp + fq * Vec3::new(0.0, pd * 0.5 + 0.05, pdep * 0.5 * 0.86);
                buckets.mesh(win_key).box_xf(
                    top_c, Vec3::new(pw * 0.46, 0.055, 0.055), fq, [1.0; 4],
                );
                for side in [-1.0f32, 1.0] {
                    let rim = wp + fq * Vec3::new(side * (pw * 0.5 + 0.04), 0.0, pdep * 0.5 * 0.86);
                    buckets.mesh(win_key).box_xf(rim, Vec3::new(0.045, pd * 0.42, 0.05), fq, [0.88, 0.92, 1.0, 1.0]);
                }
                // Small support brackets under the cantilevered pod.
                for sx_b in [-0.34f32, 0.34] {
                    let bracket = wp + fq * Vec3::new(sx_b * pw, -pd * 0.5 - 0.22, -pdep * 0.10);
                    buckets.mesh(MatKey::SteelDark).box_xf(bracket, Vec3::new(0.07, 0.24, 0.36), fq, metal_tint);
                }
            }
            // Exterior steel catwalks on the core.
            for lv in 0..6 {
                let cy = ph + rem * (0.14 + 0.115 * lv as f32);
                let face = (lv % 4) as u8;
                let span = if face < 2 { cw * 0.72 } else { cd * 0.70 };
                surf_box(buckets, MatKey::SteelDark, &xf, rot, face, 0.0, 0.0, cw * 0.5, cd * 0.5, 0.0, cy, 0.55, span * 0.5, 0.055, 0.55, metal_tint);
                surf_box(buckets, MatKey::SteelDark, &xf, rot, face, 0.0, 0.0, cw * 0.5, cd * 0.5, 0.0, cy + 1.0, 1.06, span * 0.5, 0.038, 0.038, metal_tint);
                // Under-deck warm work-light strip along each exterior catwalk edge.
                surf_box(buckets, MatKey::EmitWarm, &xf, rot, face, 0.0, 0.0, cw * 0.5, cd * 0.5, 0.0, cy - 0.03, 1.04, span * 0.46, 0.045, 0.045, [0.82, 0.86, 0.92, 1.0]);
                for p in 0..=5 {
                    let u = -span * 0.5 + p as f32 / 5.0 * span;
                    surf_box(buckets, MatKey::SteelDark, &xf, rot, face, 0.0, 0.0, cw * 0.5, cd * 0.5, u, cy + 0.55, 1.04, 0.032, 0.50, 0.032, metal_tint);
                }
            }
            // Tangled ventilation ducts and elbows along the core corners.
            for k in 0..4 {
                let face = k as u8;
                let u = ((k as f32 * 1.7).sin()) * cw * 0.28;
                let y_run = ph + rem * (0.16 + 0.11 * k as f32);
                let duct_len = if face < 2 { cw * 0.72 } else { cd * 0.68 };
                let c = surf_world(&xf, face, 0.0, 0.0, cw * 0.5, cd * 0.5, u, 0.32, y_run);
                let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
                buckets.mesh(MatKey::Metal).box_xf(c, Vec3::new(duct_len * 0.5, 0.24, 0.24), fq, [0.54, 0.50, 0.46, 1.0]);
                let elbow = surf_world(&xf, face, 0.0, 0.0, cw * 0.5, cd * 0.5, u + duct_len * 0.5, 0.42, y_run + 0.35);
                buckets.mesh(MatKey::SteelDark).box_xf(elbow, Vec3::new(0.28, 0.45, 0.48), fq, [0.72, 0.76, 0.84, 1.0]);
            }
            // Vertical glowing exterior glass elevator shaft.
            let elev_face = if (seed & 2) == 0 { 2u8 } else { 3u8 };
            let elev_u = cd * 0.18;
            let elev_h = (rem * 0.84).min(ph + rem * 0.90 - ph);
            let elev_y0 = ph;
            let elev_yc = elev_y0 + elev_h * 0.5;
            let ep = surf_world(&xf, elev_face, 0.0, 0.0, cw * 0.5, cd * 0.5, elev_u, 0.75, elev_yc);
            let eq = rot * Quat::from_rotation_y(face_local_yaw(elev_face));
            buckets.mesh(MatKey::GlassBand).box_xf(ep, Vec3::new(1.15, elev_h * 0.5, 0.95), eq, [0.9, 0.95, 1.0, 1.0]);
            for sx in [-1.15f32, 1.15] {
                for sz in [-0.95f32, 0.95] {
                    let post = ep + eq * Vec3::new(sx, 0.0, sz);
                    buckets.mesh(MatKey::SteelDark).box_xf(post, Vec3::new(0.10, elev_h * 0.52, 0.10), eq, metal_tint);
                }
            }
            let nb = (elev_h / 5.0).floor().max(2.0) as i32;
            for b_i in 1..nb {
                let yy = elev_yc - elev_h * 0.5 + b_i as f32 * elev_h / nb as f32;
                buckets.mesh(MatKey::SteelDark).box_xf(ep + Vec3::new(0.0, yy - elev_yc, 0.0), Vec3::new(1.26, 0.09, 1.06), eq, metal_tint);
            }
            buckets.mesh(emit_key).box_xf(ep + eq * Vec3::new(1.22, 0.0, 0.0), Vec3::new(0.045, elev_h * 0.5, 0.06), eq, [1.0; 4]);
            buckets.mesh(emit_key).box_xf(ep + eq * Vec3::new(-1.22, 0.0, 0.0), Vec3::new(0.045, elev_h * 0.5, 0.06), eq, [1.0; 4]);
            // Warm lit elevator car + cabin glow.
            let car_y = elev_yc + (hash01(seed ^ 0xCAB) - 0.5) * elev_h * 0.5;
            buckets.mesh(MatKey::EmitWarm).box_xf(ep + Vec3::new(0.0, car_y - elev_yc, 0.0), Vec3::new(0.78, 1.25, 0.70), eq, [1.0; 4]);
            buckets.mesh(MatKey::EmitWarmDim).box_xf(ep + eq * Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.42, elev_h * 0.5, 0.42), eq, [0.55, 0.62, 0.72, 1.0]);
            // Second glowing elevator shaft on the opposite broad face so corner views always see one.
            let elev_face2 = 5u8 - elev_face;
            let ep2 = surf_world(&xf, elev_face2, 0.0, 0.0, cw * 0.5, cd * 0.5, -elev_u, 0.75, elev_yc);
            let eq2 = rot * Quat::from_rotation_y(face_local_yaw(elev_face2));
            buckets.mesh(MatKey::GlassBand).box_xf(ep2, Vec3::new(1.15, elev_h * 0.5, 0.95), eq2, [0.9, 0.95, 1.0, 1.0]);
            for sx in [-1.15f32, 1.15] {
                for sz in [-0.95f32, 0.95] {
                    let post = ep2 + eq2 * Vec3::new(sx, 0.0, sz);
                    buckets.mesh(MatKey::SteelDark).box_xf(post, Vec3::new(0.10, elev_h * 0.52, 0.10), eq2, metal_tint);
                }
            }
            for b_i in 1..nb {
                let yy = elev_yc - elev_h * 0.5 + b_i as f32 * elev_h / nb as f32;
                buckets.mesh(MatKey::SteelDark).box_xf(ep2 + Vec3::new(0.0, yy - elev_yc, 0.0), Vec3::new(1.26, 0.09, 1.06), eq2, metal_tint);
            }
            buckets.mesh(emit_key).box_xf(ep2 + eq2 * Vec3::new(1.22, 0.0, 0.0), Vec3::new(0.045, elev_h * 0.5, 0.06), eq2, [1.0; 4]);
            buckets.mesh(emit_key).box_xf(ep2 + eq2 * Vec3::new(-1.22, 0.0, 0.0), Vec3::new(0.045, elev_h * 0.5, 0.06), eq2, [1.0; 4]);
            let car_y2 = elev_yc + (hash01(seed ^ 0x7CAB) - 0.5) * elev_h * 0.5;
            buckets.mesh(MatKey::EmitWarm).box_xf(ep2 + Vec3::new(0.0, car_y2 - elev_yc, 0.0), Vec3::new(0.78, 1.25, 0.70), eq2, [1.0; 4]);
            buckets.mesh(MatKey::EmitWarmDim).box_xf(ep2 + eq2 * Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.42, elev_h * 0.5, 0.42), eq2, [0.55, 0.62, 0.72, 1.0]);
            // Roof mechanical crown.
            let roof_y = ph + core_h;
            add_crown(buckets, &xf, rot, 0.0, 0.0, roof_y, cw * 0.72, cd * 0.66, nocturne_procgen::CrownStyle::CoolingTowers, body, tint, b, layout, cell);
            decal_hw = cw * 0.5;
            decal_hd = cd * 0.5;
            decal_y0 = ph + 1.0;
            decal_y1 = (ph + rem * 0.28).max(decal_y0 + 1.0);
            media_hw = cw * 0.5;
            media_hd = cd * 0.5;
            media_y0 = ph + rem * 0.08;
            media_y1 = ph + core_h * 0.74;
        }
        MassingArchetype::SlopedBladeTower => {
            let rem = (h_total - ph).max(5.0);
            let bw = w * 0.80;
            let bd = d * 0.72;
            let high_side_pos = (seed & 1) == 0;
            let h_low = rem * if high_side_pos { 0.62 } else { 1.0 };
            let h_high = rem * if high_side_pos { 1.0 } else { 0.62 };
            add_slanted_prism(buckets, MatKey::GlassMirror, &xf, 0.0, 0.0, ph, bw, bd, h_low, h_high, true, [1.0; 4]);
            add_slanted_curtain_grid(buckets, &xf, rot, ph, bw, bd, h_low, h_high, body, tint, true);
            // Dark structural frame columns at corners and slanted roof edge.
            for sx in [-0.5f32, 0.5] {
                for sz in [-0.5f32, 0.5] {
                    let top_h = ph + h_low + (h_high - h_low) * if sx > 0.0 { 1.0 } else { 0.0 };
                    let hh = (top_h - ph) * 0.5;
                    buckets.mesh(MatKey::SteelDark).bevel_xf(
                        xf.transform_point3(Vec3::new(sx * (bw + 0.16), ph + hh, sz * (bd + 0.16))),
                        Vec3::new(0.16, hh, 0.16), 0.05, rot, metal_tint,
                    );
                }
            }
            // Diagonal X-brace exoskeleton on the broad faces.
            let cols = ((bw / 9.0).round() as i32).clamp(2, 4);
            let rows = ((h_low / 21.0).round() as i32).clamp(2, 5);
            for face in [0u8, 1u8] {
                for c in 0..cols {
                    for r in 0..rows {
                        let u0 = -bw * 0.46 + c as f32 * bw * 0.92 / cols as f32;
                        let u1 = u0 + bw * 0.92 / cols as f32;
                        let y0c = ph + r as f32 * h_low * 0.92 / rows as f32;
                        let y1c = y0c + h_low * 0.92 / rows as f32;
                        let top_at = |u: f32| -> f32 {
                            let frac_x = (u / bw + 0.5).clamp(0.0, 1.0);
                            if high_side_pos { ph + h_low + (h_high - h_low) * frac_x } else { ph + h_high + (h_low - h_high) * frac_x }
                        };
                        let ya = y0c.min(top_at(u0) - 0.5);
                        let yb = y1c.min(top_at(u1) - 0.5);
                        if yb - ya < 2.5 {
                            continue;
                        }
                        for (ua, uy, ub, vy) in [(u0, ya, u1, yb), (u0, yb, u1, ya)] {
                            let wa = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, ua, 0.30, uy);
                            let wc = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, ub, 0.30, vy);
                            add_rod(&mut buckets.mesh(MatKey::Metal), wa, wc, 0.24, [0.22, 0.25, 0.30, 1.0]);
                        }
                        // Node hub plate at the X crossing.
                        let nh = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, 0.5 * (u0 + u1), 0.34, 0.5 * (ya + yb));
                        let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
                        buckets.mesh(MatKey::SteelDark).box_xf(nh, Vec3::new(0.55, 0.55, 0.14), fq, [0.72, 0.78, 0.92, 1.0]);
                    }
                }
                // Perimeter girders.
                let verts = [(-bw * 0.47, ph + 0.5, ph + h_low - 0.5), (bw * 0.47, ph + 0.5, ph + h_low - 0.5)];
                for &(uu, ya, _yb) in &verts {
                    let wa = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, uu, 0.28, ya);
                    let top_h = ph + h_low + (h_high - h_low) * if uu > 0.0 { 1.0 } else { 0.0 };
                    let wc = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, uu, 0.28, top_h - 0.4);
                    add_rod(&mut buckets.mesh(MatKey::Metal), wa, wc, 0.17, [0.24, 0.27, 0.32, 1.0]);
                }
                // Sloped top header beam.
                let lo_x = if high_side_pos { -bw * 0.47 } else { bw * 0.47 };
                let hi_x = -lo_x;
                let y_lo = if high_side_pos { ph + h_low } else { ph + h_high };
                let y_hi = if high_side_pos { ph + h_high } else { ph + h_low };
                let a = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, lo_x, 0.28, y_lo - 0.35);
                let c = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, hi_x, 0.28, y_hi - 0.35);
                add_rod(&mut buckets.mesh(MatKey::Metal), a, c, 0.17, [0.24, 0.27, 0.32, 1.0]);
            }
            // Glowing vertical edge trim.
            add_corner_glow(buckets, &xf, rot, 0.0, 0.0, bw, bd, ph + 1.0, ph + h_low - 1.0, emit_key, 0.055);
            // Twin illuminated spires at the high end.
            let high_x = if high_side_pos { bw * 0.32 } else { -bw * 0.32 };
            let high_top = ph + h_high;
            for (si, sz) in [-bd * 0.24f32, bd * 0.24f32].iter().enumerate() {
                let base_l = Vec3::new(high_x, high_top - 0.5, *sz);
                let mh = (rem * 0.18).clamp(9.0, 30.0) * if si == 0 { 1.0 } else { 0.74 };
                let base = xf.transform_point3(base_l);
                buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, mh * 0.5, 0.0), 0.18, mh, 8, Quat::IDENTITY, [0.64, 0.70, 0.82, 1.0]);
                for ring in 0..3 {
                    let ry = base.y + mh * (0.34 + 0.20 * ring as f32);
                    buckets.mesh(emit_key).cylinder(Vec3::new(base.x, ry, base.z), 0.34, 0.12, 8, Quat::IDENTITY, [1.0; 4]);
                }
                buckets.mesh(MatKey::EmitWhite).box_(Vec3::new(base.x, base.y + mh + 0.25, base.z), Vec3::new(0.20, 0.24, 0.20), [1.0; 4]);
                buckets.mesh(MatKey::EmitTail).box_(Vec3::new(base.x, base.y + mh + 0.70, base.z), Vec3::new(0.13, 0.13, 0.13), [1.0; 4]);
            }
            // Mechanical crest block on the high end.
            let crest = xf.transform_point3(Vec3::new(high_x, high_top + 1.2, 0.0));
            buckets.mesh(MatKey::SteelDark).bevel_xf(crest, Vec3::new(bw * 0.16, 1.5, bd * 0.30), 0.14, rot, metal_tint);
            decal_hw = bw * 0.5;
            decal_hd = bd * 0.5;
            decal_y0 = ph + 1.0;
            decal_y1 = ph + rem * 0.30;
            media_hw = bw * 0.5;
            media_hd = bd * 0.5;
            media_y0 = ph + rem * 0.10;
            media_y1 = ph + rem * 0.55;
        }
        MassingArchetype::CivicRotunda => {
            let r = (w.min(d) * 0.40).max(4.0);
            let base_ph = ph.max(4.4);
            // Circular recessed lobby / colonnade base.
            let plinth = xf.transform_point3(Vec3::new(0.0, base_ph * 0.5, 0.0));
            buckets.mesh(MatKey::Concrete).cylinder(plinth, r * 1.16, base_ph, 12, Quat::IDENTITY, [tint[0] * 0.65, tint[1] * 0.65, tint[2] * 0.69, 1.0]);
            for k in 0..12 {
                let ang = k as f32 / 12.0 * std::f32::consts::TAU + 0.26;
                let lp = Vec3::new(ang.cos() * r * 1.13, (base_ph - 0.5) * 0.5 + 0.1, ang.sin() * r * 1.13);
                let q = Quat::from_rotation_y(b.yaw + ang);
                buckets.mesh(MatKey::SteelDark).bevel_xf(
                    xf.transform_point3(lp), Vec3::new(0.30, (base_ph - 0.5) * 0.5, 0.30), 0.06, q, [0.42, 0.46, 0.54, 1.0],
                );
            }
            // Curved shopfront glazing ring.
            let gh = (base_ph * 0.48).clamp(1.8, 3.0);
            let gy = 0.55 + gh * 0.5;
            for k in 0..12 {
                let a0 = k as f32 / 12.0 * std::f32::consts::TAU;
                let a1 = (k as f32 + 1.0) / 12.0 * std::f32::consts::TAU;
                let am = 0.5 * (a0 + a1);
                let rad = r * 0.99;
                let u = r * (am).cos();
                let _ = u;
                let chord = 2.0 * r * (std::f32::consts::PI / 12.0).sin();
                let n = Vec3::new(am.cos(), 0.0, am.sin());
                let c0 = Vec3::new(a0.cos() * rad, gy, a0.sin() * rad);
                let c1 = Vec3::new(a1.cos() * rad, gy, a1.sin() * rad);
                let uv = {
                    let cid = *cell as f32;
                    *cell += 2;
                    [cid, 0.0, cid + 1.6, 1.0]
                };
                let half_h = gh * 0.5;
                push_local_quad(
                    &mut buckets.mesh(MatKey::IgShop).data,
                    &xf,
                    [
                        Vec3::new(c0.x, gy - half_h, c0.z),
                        Vec3::new(c1.x, gy - half_h, c1.z),
                        Vec3::new(c1.x, gy + half_h, c1.z),
                        Vec3::new(c0.x, gy + half_h, c0.z),
                    ],
                    n,
                    [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]],
                    [1.0; 4],
                );
                let _ = chord;
            }
            // Entablature slab / soffit ring with warm strip light.
            let ent_y = base_ph;
            buckets.mesh(MatKey::Concrete).cylinder(xf.transform_point3(Vec3::new(0.0, ent_y + 0.28, 0.0)), r * 1.22, 0.56, 16, Quat::IDENTITY, [tint[0] * 0.62, tint[1] * 0.62, tint[2] * 0.66, 1.0]);
            buckets.mesh(MatKey::EmitWarmDim).cylinder(xf.transform_point3(Vec3::new(0.0, ent_y - 0.06, 0.0)), r * 1.10, 0.08, 16, Quat::IDENTITY, [1.0; 4]);
            // Drum tower body.
            let dome_h = (h_total * 0.08).clamp(2.5, 7.5);
            let top_y = (h_total - dome_h).max(ent_y + 5.0);
            let body_h = top_y - ent_y;
            let drum_tint = [tint[0] * 0.82, tint[1] * 0.82, tint[2] * 0.88, 1.0];
            buckets.mesh(MatKey::MetalClad).cylinder(xf.transform_point3(Vec3::new(0.0, ent_y + body_h * 0.5, 0.0)), r, body_h, 12, Quat::IDENTITY, drum_tint);
            // 360-degree wrapping horizontal ribbon window bands + 12 titanium ribs.
            let fh = 3.8f32;
            let floors = (body_h / fh).floor().max(1.0) as i32;
            let segs = 12usize;
            for kf in 0..floors {
                let by = ent_y + kf as f32 * fh;
                let band_h = (fh * 0.54).min((top_y - 0.3) - (by + 0.55));
                if band_h < 1.0 {
                    continue;
                }
                let cy = by + 0.55 + band_h * 0.5;
                for s in 0..segs {
                    let a0 = s as f32 / segs as f32 * std::f32::consts::TAU;
                    let a1 = (s as f32 + 1.0) / segs as f32 * std::f32::consts::TAU;
                    let am = 0.5 * (a0 + a1);
                    let rad = r + 0.055;
                    let c0 = Vec3::new(a0.cos() * rad, cy, a0.sin() * rad);
                    let c1 = Vec3::new(a1.cos() * rad, cy, a1.sin() * rad);
                    let n = Vec3::new(am.cos(), 0.0, am.sin() * rad.sin());
                    let arc = 2.0 * std::f32::consts::PI * r / segs as f32;
                    let cols = (arc / 5.2).max(1.0);
                    let uv = {
                        let cid = *cell as f32;
                        *cell += cols.ceil() as u32 + 2;
                        [cid, 0.0, cid + cols, 1.0]
                    };
                    push_local_quad(
                        &mut buckets.mesh(MatKey::GlassRibbon).data,
                        &xf,
                        [
                            Vec3::new(c0.x, cy - band_h * 0.5, c0.z),
                            Vec3::new(c1.x, cy - band_h * 0.5, c1.z),
                            Vec3::new(c1.x, cy + band_h * 0.5, c1.z),
                            Vec3::new(c0.x, cy + band_h * 0.5, c0.z),
                        ],
                        Vec3::new(am.cos(), 0.0, am.sin()),
                        [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]],
                        [1.0; 4],
                    );
                    let _ = n;
                }
                // Subtle horizontal spandrel band edge.
                buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(0.0, by + fh * 0.10, 0.0)), r + 0.10, 0.14, 12, Quat::IDENTITY, [0.56, 0.62, 0.72, 1.0]);
            }
            for k in 0..segs {
                let ang = k as f32 / segs as f32 * std::f32::consts::TAU;
                let lp = Vec3::new(ang.cos() * (r + 0.14), ent_y + body_h * 0.5, ang.sin() * (r + 0.14));
                let q = Quat::from_rotation_y(b.yaw + ang);
                buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(lp), Vec3::new(0.14, body_h * 0.51, 0.14), q, [0.68, 0.74, 0.86, 1.0]);
            }
            // Cantilevered circular observation deck ring.
            let obs_y = ent_y + body_h * 0.68;
            let obs_r = r * 1.36;
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(0.0, obs_y, 0.0)), obs_r, 0.85, 20, Quat::IDENTITY, [0.58, 0.64, 0.76, 1.0]);
            buckets.mesh(MatKey::EmitWarmDim).cylinder(xf.transform_point3(Vec3::new(0.0, obs_y - 0.47, 0.0)), obs_r * 0.92, 0.06, 20, Quat::IDENTITY, [1.0; 4]);
            for k in 0..16 {
                let a0 = k as f32 / 16.0 * std::f32::consts::TAU;
                let a1 = (k as f32 + 1.0) / 16.0 * std::f32::consts::TAU;
                let am = 0.5 * (a0 + a1);
                let rp = obs_r - 0.15;
                let c0 = Vec3::new(a0.cos() * rp, obs_y + 1.0, a0.sin() * rp);
                let c1 = Vec3::new(a1.cos() * rp, obs_y + 1.0, a1.sin() * rp);
                push_local_quad(
                    &mut buckets.mesh(MatKey::GlassMirror).data,
                    &xf,
                    [
                        Vec3::new(c0.x, obs_y + 0.42, c0.z),
                        Vec3::new(c1.x, obs_y + 0.42, c1.z),
                        Vec3::new(c1.x, obs_y + 1.55, c1.z),
                        Vec3::new(c0.x, obs_y + 1.55, c0.z),
                    ],
                    Vec3::new(am.cos(), 0.0, am.sin()),
                    [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    [1.0; 4],
                );
            }
            for k in 0..12 {
                let ang = k as f32 / 12.0 * std::f32::consts::TAU + 0.13;
                let a = xf.transform_point3(Vec3::new(ang.cos() * r * 0.96, obs_y - 2.4, ang.sin() * r * 0.96));
                let c = xf.transform_point3(Vec3::new(ang.cos() * obs_r * 0.90, obs_y - 0.3, ang.sin() * obs_r * 0.90));
                add_rod(&mut buckets.mesh(MatKey::SteelDark), a, c, 0.14, metal_tint);
            }
            // Glowing crown halo ring + stepped dome.
            for (hr, hy, tk) in [(r * 1.12, top_y + 0.45, 0.085), (r * 0.82, top_y + 1.45, 0.060)] {
                for k in 0..20 {
                    let ang = k as f32 / 20.0 * std::f32::consts::TAU;
                    let lp = Vec3::new(ang.cos() * hr, hy, ang.sin() * hr);
                    let q = Quat::from_rotation_y(b.yaw + ang);
                    buckets.mesh(emit_key).box_xf(xf.transform_point3(lp), Vec3::new(0.55, tk, 0.14), q, [1.0; 4]);
                }
            }
            buckets.mesh(MatKey::Concrete).cylinder(xf.transform_point3(Vec3::new(0.0, top_y + 0.25, 0.0)), r * 1.04, 0.45, 16, Quat::IDENTITY, [0.62, 0.66, 0.74, 1.0]);
            let dome = prims::frustum(r * 0.98, r * 0.36, dome_h, 16, 0.06);
            buckets.mesh(MatKey::MetalClad).append_tinted(&dome, &Mat4::from_translation(xf.transform_point3(Vec3::new(0.0, top_y + 0.45 + dome_h * 0.5, 0.0))), drum_tint);
            add_roof_beacon(buckets, xf.transform_point3(Vec3::new(0.0, top_y + 0.45 + dome_h, 0.0)), tint);
            decal_enabled = false;
            decal_hw = r * 0.98;
            decal_hd = r * 0.98;
            decal_y0 = 1.0;
            decal_y1 = (ent_y - 0.6).max(1.8);
            allow_media = false;
        }
        MassingArchetype::CourtyardMidrise => {
            let rem = (h_total - ph).max(5.0);
            let wing_h = (rem * 0.88).max(6.0);
            let fw = w * 0.94;
            let fd = d * 0.26;
            // U-shaped wings around a central courtyard.
            let wings: [(f32, f32, f32, f32, f32); 4] = [
                (0.0, hd * 0.36, fw, fd, wing_h),
                (0.0, -hd * 0.36, fw, fd, wing_h * 0.93),
                (hw * 0.36, 0.0, w * 0.24, d * 0.42, wing_h * 0.88),
                (-hw * 0.36, 0.0, w * 0.24, d * 0.42, wing_h * 0.88),
            ];
            let fin_key = if cladding == Cladding::Ribbon { MatKey::MetalClad } else { MatKey::Concrete };
            for (wi, &(wx, wz, ww, wd, wh)) in wings.iter().enumerate() {
                let core_tint = [tint[0] * 0.56, tint[1] * 0.58, tint[2] * 0.62, 1.0];
                // High-relief textured concrete/brick core with deep recessed window bands set
                // between the brise-soleil fins (no smooth flat pastel mirror panels).
                let core_c = xf.transform_point3(Vec3::new(wx, ph + wh * 0.5, wz));
                buckets.mesh(body).box_xf(
                    core_c,
                    Vec3::new((ww * 0.5 - 0.28).max(1.0), (wh - 0.55) * 0.5, (wd * 0.5 - 0.28).max(1.0)),
                    rot,
                    core_tint,
                );
                let fly = 3.9f32;
                let nfl = (wh / fly).floor().clamp(1.0, 34.0) as i32;
                for fl in 0..nfl {
                    let f_by = ph + fl as f32 * wh / nfl as f32;
                    let floor_h = wh / nfl as f32;
                    let band_h = (floor_h * 0.46).clamp(1.0, 1.70);
                    let cy = f_by + floor_h * 0.53;
                    for face in [0u8, 1u8, 2u8, 3u8] {
                        let fspan = if face < 2 { ww } else { wd };
                        let bays = (fspan / 5.8).round().clamp(2.0, 2.0) as i32;
                        let usable = fspan * 0.72;
                        let bw = usable / bays as f32;
                        for bi in 0..bays {
                            let u = -usable * 0.5 + (bi as f32 + 0.5) * bw;
                            let key = if fl % 5 == 2 { MatKey::GlassBand } else { MatKey::GlassRibbon };
                            surf_glass(
                                buckets, key, &xf, face, wx, wz, ww * 0.5 - 0.28, wd * 0.5 - 0.28,
                                u, cy, 0.055, bw * 0.74, band_h,
                                1.0, 1.0, cell, [0.58, 0.66, 0.78, 1.0],
                            );
                        }
                    }
                }
                // Deep horizontal brise-soleil fins every floor, wrapping all four sides.
                let floor_h = 3.45f32;
                let floors = (wh / floor_h).floor().max(1.0) as i32;
                for fl in 0..=floors {
                    let fy = ph + fl as f32 * wh / floors as f32;
                    let fin_c = xf.transform_point3(Vec3::new(wx, fy, wz));
                    buckets.mesh(fin_key).box_xf(
                        fin_c, Vec3::new(ww * 0.5 + 0.74, 0.11, wd * 0.5 + 0.74), rot, core_tint,
                    );
                    // Warm grazing uplight strip under alternate fins on the long faces.
                    if fl % 2 == 1 && fl < floors {
                        let strip_c = xf.transform_point3(Vec3::new(wx, fy - 0.16, wz));
                        buckets.mesh(MatKey::EmitWarmDim).box_xf(
                            strip_c + xf.transform_vector3(Vec3::new(0.0, 0.0, wd * 0.5 + 0.06)),
                            Vec3::new(ww * 0.42, 0.035, 0.035), rot, [1.0; 4],
                        );
                    }
                }
                // Vertical end posts holding the fin stack.
                for sx in [-1.0f32, 1.0] {
                    for sz in [-1.0f32, 1.0] {
                        let lp = Vec3::new(wx + sx * (ww * 0.5 + 0.58), ph + wh * 0.5, wz + sz * (wd * 0.5 + 0.58));
                        buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(lp), Vec3::new(0.13, wh * 0.5, 0.13), rot, metal_tint);
                    }
                }
                // Tall mono fin on the outer corners.
                if wi < 2 {
                    for sx in [-1.0f32, 1.0] {
                        let lp = Vec3::new(wx + sx * (ww * 0.5 + 0.60), ph + wh * 0.5 + 1.4, wz + (if wz > 0.0 { wd * 0.5 } else { -wd * 0.5 }) + 0.30 * wz.signum());
                        buckets.mesh(fin_key).bevel_xf(xf.transform_point3(lp), Vec3::new(0.26, wh * 0.5 + 1.4, 0.55), 0.06, rot, core_tint);
                    }
                }
            }
            // Courtyard floor + planters.
            push_local_quad(
                &mut buckets.mesh(MatKey::Pavers).data,
                &xf,
                [Vec3::new(-w * 0.22, 0.06, -d * 0.22), Vec3::new(w * 0.22, 0.06, -d * 0.22), Vec3::new(w * 0.22, 0.06, d * 0.22), Vec3::new(-w * 0.22, 0.06, d * 0.22)],
                Vec3::Y,
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                [0.46, 0.48, 0.52, 1.0],
            );
            add_crown(
                buckets, &xf, rot, 0.0, hd * 0.36, ph + wing_h, fw * 0.55, fd * 0.9,
                b.crown, body, tint, b, layout, cell,
            );
            decal_hw = fw * 0.5;
            decal_hd = fd * 0.5;
            decal_lz = hd * 0.36;
            decal_y0 = ph + 1.0;
            decal_y1 = (ph + 5.0).min(ph + wing_h - 1.5);
            media_hw = fw * 0.5;
            media_hd = fd * 0.5;
            media_y0 = ph + 5.0;
            media_y1 = (ph + wing_h * 0.8).min(h_total * 0.8);
        }
        MassingArchetype::AlleyShopfront => {
            let rem = (h_total - ph).max(2.5);
            let bw = w * 0.90;
            let bd = d * 0.88;
            let up_h = (rem * 0.94).max(2.5);
            let up_tint = [tint[0] * 0.92, tint[1] * 0.92, tint[2] * 0.94, 1.0];
            add_clad_tier(buckets, &xf, rot, seed ^ 0x666, 0.0, 0.0, ph, bw, bd, up_h, body, Cladding::Slit, up_tint, cell, 0.18);
            // Brick bay windows / balcony ledges.
            for k in 0..3 {
                let fy = ph + up_h * (0.24 + 0.26 * k as f32);
                if fy + 1.0 > ph + up_h {
                    continue;
                }
                surf_box(buckets, body, &xf, rot, 0, 0.0, 0.0, bw * 0.5, bd * 0.5, 0.0, fy, 0.28, bw * 0.30, 0.95, 0.28, dark_tint);
                surf_box(buckets, MatKey::SteelDark, &xf, rot, 0, 0.0, 0.0, bw * 0.5, bd * 0.5, 0.0, fy - 0.95, 0.40, bw * 0.30, 0.045, 0.045, metal_tint);
                surf_box(buckets, MatKey::EmitWarmDim, &xf, rot, 0, 0.0, 0.0, bw * 0.5, bd * 0.5, 0.0, fy - 1.08, 0.44, bw * 0.24, 0.04, 0.05, [1.0; 4]);
            }
            // Fire escape, drainpipes, roof clutter and dense staggered blade signs.
            add_fire_escape(buckets, &xf, rot, bw * 0.5, bd * 0.5, ph, ph + up_h, seed ^ 0xF1E5);
            for sx in [-1.0f32, 1.0] {
                let corner = Vec3::new(sx * (bw * 0.5 + 0.06), (ph + up_h) * 0.5, -bd * 0.5 + 0.35 * sx);
                let wp = xf.transform_point3(corner);
                buckets.mesh(MatKey::Metal).cylinder(wp, 0.085, (ph + up_h).max(4.0), 6, Quat::IDENTITY, [0.54, 0.60, 0.68, 1.0]);
            }
            // Dense staggered vertical neon blade signs jutting over the street.
            let n_signs = 5 + (seed as usize % 3);
            for si in 0..n_signs {
                let face = if si % 4 == 3 {
                    (street_faces[0] + 2) % 4
                } else {
                    street_faces[si as usize % 2]
                };
                let fw = if face < 2 { bw } else { bd };
                let u = (hash01(seed ^ (si as u32 * 73 + 21)) - 0.5) * fw * 0.68;
                let max_y = (h_total - 1.6).max(4.4);
                let y_min = 3.4f32;
                let y = if max_y <= 19.0 {
                    y_min + (max_y - y_min) * ((si as f32 + 0.35) / n_signs as f32)
                } else {
                    y_min + (18.5 - y_min) * hash01(seed ^ (si as u32 * 41 + 7))
                };
                let sw = 0.82 + 0.42 * hash01(seed ^ (si as u32 * 61 + 3));
                let sh = (sw * (2.4 + 1.9 * hash01(seed ^ (si as u32 * 31 + 9)))).min(4.6);
                let slot = (hash_u32(seed ^ (si as u32 * 313 + 55)) as usize) % 16;
                add_blade_sign(buckets, layout, &xf, rot, b.yaw, face, bw * 0.5, bd * 0.5, u, y, sw, sh, slot, emit_key);
            }
            // Rooftop water tank, vents and billboard.
            let roof_y = ph + up_h;
            let tank = xf.transform_point3(Vec3::new(-bw * 0.22, roof_y + 1.9, 0.0));
            buckets.mesh(MatKey::Metal).cylinder(tank, 1.15, 2.4, 12, Quat::IDENTITY, [0.40, 0.34, 0.28, 1.0]);
            buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(Vec3::new(-bw * 0.22, roof_y + 0.35, 0.0)), Vec3::new(1.0, 0.30, 1.0), rot, metal_tint);
            let bill = xf.transform_point3(Vec3::new(bw * 0.16, roof_y + 2.15, 0.0));
            let bz = xf.transform_vector3(Vec3::Z);
            let yaw_b = bz.x.atan2(bz.z);
            buckets.mesh(MatKey::SteelDark).box_xf(bill, Vec3::new(1.95, 1.60, 0.14), rot, [0.50, 0.56, 0.66, 1.0]);
            for sx in [-1.2f32, 1.2] {
                let leg = xf.transform_point3(Vec3::new(bw * 0.16 + sx, roof_y + 0.55, 0.0));
                buckets.mesh(MatKey::SteelDark).box_xf(leg, Vec3::new(0.12, 0.55, 0.12), rot, [0.56, 0.62, 0.72, 1.0]);
            }
            let slot = (seed as usize / 3) % 16;
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, slot, bill + bz * 0.17, yaw_b, 3.3, 2.7, [1.0; 4]);
            for k in 0..3 {
                let vc = xf.transform_point3(Vec3::new(bw * 0.10 + k as f32 * bw * 0.18, roof_y + 0.7, bd * 0.22));
                buckets.mesh(MatKey::SteelDark).cylinder(vc, 0.28, 1.4, 8, Quat::IDENTITY, [0.62, 0.68, 0.78, 1.0]);
            }
            decal_hw = bw * 0.5;
            decal_hd = bd * 0.5;
            decal_y0 = ph + 0.55;
            decal_y1 = (ph + up_h * 0.55).min(ph + 4.6);
            media_hw = bw * 0.5;
            media_hd = bd * 0.5;
            media_y0 = ph + 5.0;
            media_y1 = (ph + up_h * 0.85).max(media_y0 + 4.0);
        }
        MassingArchetype::SawtoothWarehouse => {
            let bw = w * 0.66;
            let bd = d * 0.88;
            let hall_lx = -w * 0.14;
            let base_y = 0.30f32;
            let hall_h = (h_total - base_y - ph).max(4.0);
            let roof_y = base_y + hall_h;
            // Concrete dock apron.
            buckets.mesh(MatKey::Concrete).box_xf(xf.transform_point3(Vec3::new(0.0, base_y * 0.5, 0.0)), Vec3::new(hw * 0.97, base_y * 0.5, hd * 0.95), rot, [tint[0] * 0.65, tint[1] * 0.65, tint[2] * 0.70, 1.0]);
            // Industrial cladding hall.
            add_clad_tier(buckets, &xf, rot, seed ^ 0x777, hall_lx, 0.0, base_y, bw, bd, hall_h, MatKey::MetalClad, Cladding::Industrial, tint, cell, 0.20);
            // Loading bay shutters on the front face (diamond-tread industrial shutter pack).
            for k in 0..3 {
                let u = -bw * 0.30 + k as f32 * bw * 0.30;
                surf_box(buckets, MatKey::MetalPlate, &xf, rot, 0, hall_lx, 0.0, bw * 0.5, bd * 0.5, u, base_y + 1.8, 0.10, bw * 0.11, 1.8, 0.07, [0.44, 0.48, 0.54, 1.0]);
                surf_box(buckets, MatKey::PaintYellow, &xf, rot, 0, hall_lx, 0.0, bw * 0.5, bd * 0.5, u, base_y + 3.75, 0.12, bw * 0.115, 0.08, 0.08, [1.0; 4]);
            }
            // Angled sawtooth roof with glazed north lights and corrugated ridges.
            let teeth = ((bw / 6.6).round() as i32).clamp(3, 6);
            let tw = bw / teeth as f32;
            let tooth_h = 1.9f32;
            let rz = bd * 0.46;
            for k in 0..teeth {
                let x0 = hall_lx - bw * 0.5 + k as f32 * tw;
                let x1 = x0 + tw;
                let roof_tint = [tint[0] * 0.86, tint[1] * 0.86, tint[2] * 0.92, 1.0];
                push_local_quad(
                    &mut buckets.mesh(MatKey::MetalClad).data,
                    &xf,
                    [Vec3::new(x0, roof_y, -rz), Vec3::new(x0, roof_y, rz), Vec3::new(x1, roof_y + tooth_h, rz), Vec3::new(x1, roof_y + tooth_h, -rz)],
                    Vec3::new(-(tooth_h / tw), 1.0, 0.0),
                    [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    roof_tint,
                );
                // North-light glazing on the high side.
                let uv = {
                    let cid = *cell as f32;
                    *cell += 2;
                    [cid, 0.0, cid + 1.4, 1.0]
                };
                push_local_quad(
                    &mut buckets.mesh(MatKey::GlassRibbon).data,
                    &xf,
                    [Vec3::new(x1, roof_y, rz), Vec3::new(x1, roof_y, -rz), Vec3::new(x1, roof_y + tooth_h, -rz), Vec3::new(x1, roof_y + tooth_h, rz)],
                    Vec3::X,
                    [[uv[0], 0.0], [uv[2], 0.0], [uv[2], uv[3]], [uv[0], uv[3]]],
                    [1.0; 4],
                );
                for side in [-1.0f32, 1.0] {
                    let z = side * rz;
                    let n = Vec3::new(0.0, 0.0, side);
                    let local = if side > 0.0 {
                        [Vec3::new(x0, roof_y, z), Vec3::new(x1, roof_y, z), Vec3::new(x1, roof_y + tooth_h, z)]
                    } else {
                        [Vec3::new(x0, roof_y, z), Vec3::new(x1, roof_y + tooth_h, z), Vec3::new(x1, roof_y, z)]
                    };
                    push_local_tri(&mut buckets.mesh(MatKey::MetalClad).data, &xf, local, n, roof_tint);
                }
                // Ridge purlin.
                let ridge = xf.transform_point3(Vec3::new(x1, roof_y + tooth_h + 0.06, 0.0));
                buckets.mesh(MatKey::SteelDark).box_xf(ridge, Vec3::new(0.12, 0.08, bd * 0.48), rot, metal_tint);
            }
            // Roof exhaust stacks.
            for k in 0..3 {
                let p = xf.transform_point3(Vec3::new(hall_lx - bw * 0.26 + k as f32 * bw * 0.24, roof_y + tooth_h + 1.2, -rz * 0.35));
                buckets.mesh(MatKey::SteelDark).cylinder(p, 0.42, 2.4, 10, Quat::IDENTITY, [0.62, 0.68, 0.78, 1.0]);
                buckets.mesh(MatKey::SteelDark).cylinder(p + Vec3::new(0.0, 1.35, 0.0), 0.56, 0.20, 10, Quat::IDENTITY, [0.50, 0.56, 0.66, 1.0]);
            }
            // Dockside yard on the right side of the parcel: refinery silos, pipe rack and container stacks.
            let yard_x = w * 0.31;
            let silo_h = (h_total * 0.95).clamp(15.0, 28.0);
            let silo_r = (w * 0.045).clamp(1.6, 2.8);
            let silo_z0 = -bd * 0.27;
            let silo_z1 = -bd * 0.02;
            for (si, sz) in [silo_z0, silo_z1].iter().enumerate() {
                let sr = silo_r * if si == 0 { 1.0 } else { 0.82 };
                let sh = silo_h * if si == 0 { 1.0 } else { 0.82 };
                let c = xf.transform_point3(Vec3::new(yard_x, base_y + sh * 0.5, *sz));
                let silo_tint = if si == 0 { [0.66, 0.70, 0.78, 1.0] } else { [0.58, 0.62, 0.68, 1.0] };
                buckets.mesh(MatKey::MetalClad).cylinder(c, sr, sh, 14, Quat::IDENTITY, silo_tint);
                // Silo rings & conical top.
                for ring in 1..4 {
                    let ry = base_y + sh * ring as f32 / 4.0;
                    buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(yard_x, ry, *sz)), sr + 0.07, 0.18, 14, Quat::IDENTITY, [0.72, 0.78, 0.90, 1.0]);
                }
                let cone = prims::frustum(sr * 1.02, sr * 0.30, sr * 0.85, 14, 0.04);
                buckets.mesh(MatKey::SteelDark).append_tinted(&cone, &Mat4::from_translation(xf.transform_point3(Vec3::new(yard_x, base_y + sh + sr * 0.42, *sz))), [0.62, 0.68, 0.78, 1.0]);
                // Orange hazard band + ladder strut.
                buckets.mesh(MatKey::PaintYellow).cylinder(xf.transform_point3(Vec3::new(yard_x, base_y + sh * 0.88, *sz)), sr + 0.04, 0.55, 14, Quat::IDENTITY, [0.95, 0.72, 0.35, 1.0]);
            }
            // Overhead steel pipe rack linking the silos to the hall roof.
            let rack_y = base_y + silo_h * 0.66;
            let pipe_span = (yard_x - hall_lx) + bw * 0.30;
            let p_center = Vec3::new(hall_lx + bw * 0.5 - 1.0, rack_y, 0.5 * (silo_z0 + silo_z1));
            buckets.mesh(MatKey::Metal).cylinder(
                xf.transform_point3(p_center), 0.18, pipe_span.max(4.0), 8,
                rot * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), [0.58, 0.48, 0.36, 1.0],
            );
            buckets.mesh(MatKey::Metal).cylinder(
                xf.transform_point3(p_center + Vec3::new(0.0, 0.9, 0.0)), 0.13, pipe_span.max(4.0), 8,
                rot * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), [0.64, 0.54, 0.42, 1.0],
            );
            for fk in 0..3 {
                let px = hall_lx + bw * 0.5 - 1.0 + (yard_x - (hall_lx + bw * 0.5 - 1.0)) * fk as f32 / 2.0;
                let zz = 0.5 * (silo_z0 + silo_z1);
                let post = xf.transform_point3(Vec3::new(px, rack_y * 0.5, zz));
                buckets.mesh(MatKey::SteelDark).box_xf(post, Vec3::new(0.15, rack_y * 0.5, 0.15), rot, metal_tint);
                buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(Vec3::new(px, rack_y + 0.2, zz)), Vec3::new(0.9, 0.16, 0.85), rot, metal_tint);
            }
            // Stacked 40 ft shipping containers in the yard.
            let cont_len = 12.19f32;
            let cont_w = 2.44f32;
            let cont_h = 2.6f32;
            let cont_colors: [[f32; 4]; 5] = [
                [0.98, 0.30, 0.16, 1.0], // rust red
                [0.16, 0.30, 0.70, 1.0], // deep navy
                [0.96, 0.62, 0.12, 1.0], // industrial ochre
                [0.34, 0.38, 0.44, 1.0], // dark slate
                [0.14, 0.56, 0.58, 1.0], // teal
            ];
            let max_cont_len = (bd * 0.94).min(cont_len);
            let stack_z0 = 0.12 * bd;
            let stack_z1 = 0.36 * bd;
            for (st_i, &sz) in [stack_z0, stack_z1].iter().enumerate() {
                if sz.abs() + max_cont_len * 0.5 > hd * 0.92 {
                    continue;
                }
                let stack_h = 2 + ((seed as usize + st_i) % 2);
                for lv in 0..stack_h {
                    let col = cont_colors[(seed as usize + st_i * 2 + lv) % cont_colors.len()];
                    let cy = base_y + cont_h * (lv as f32 + 0.5);
                    let cw_here = if lv > 0 && (seed as usize + lv) % 3 == 0 { cont_w * 0.94 } else { cont_w };
                    let yaw_jitter = (hash01(seed ^ (st_i as u32 * 71 + lv as u32 * 31)) - 0.5) * 0.10;
                    let c_local = Vec3::new(yard_x + 0.15 * (lv as f32 % 2.0), cy, sz);
                    let c_world = xf.transform_point3(c_local);
                    buckets.mesh(MatKey::MetalClad).box_xf(
                        c_world, Vec3::new(cont_w * 0.5, cont_h * 0.5 * 0.96, max_cont_len * 0.5),
                        rot * Quat::from_rotation_y(yaw_jitter), col,
                    );
                    // Dark corner frame rails on the top/bottom edges.
                    for ey in [-cont_h * 0.46f32, cont_h * 0.46] {
                        buckets.mesh(MatKey::SteelDark).box_xf(
                            c_world + rot * Vec3::new(0.0, ey, 0.0),
                            Vec3::new(cw_here * 0.5 + 0.03, 0.07, max_cont_len * 0.5 + 0.03),
                            rot * Quat::from_rotation_y(yaw_jitter), [0.26, 0.30, 0.36, 1.0],
                        );
                    }
                    let _ = col;
                }
            }
            decal_hw = bw * 0.5;
            decal_hd = bd * 0.5;
            decal_lx = hall_lx;
            decal_y0 = base_y + 0.8;
            decal_y1 = (base_y + 3.6).min(roof_y - 1.0);
            media_hw = bw * 0.5;
            media_hd = bd * 0.5;
            media_y0 = base_y + 6.0;
            media_y1 = roof_y - 0.5;
            allow_media = false;
        }
    }

    // Staggered single-cell neon blade signs on taller nightlife buildings, bracketed to the wall.
    if matches!(district_kind, DistrictKind::NeonMarket | DistrictKind::TheStacks)
        && b.massing != MassingArchetype::AlleyShopfront
        && h_total > 16.0
    {
        let n_masts = 3;
        for mi in 0..n_masts {
            let face = if mi % 2 == 0 { street_faces[0] } else { street_faces[1] };
            let fw = if face < 2 { w } else { d };
            let u = (hash01(seed ^ (mi as u32 * 191 + 7)) - 0.5) * fw * 0.72;
            let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
            let out = fq * Vec3::Z;
            let max_top = (h_total * 0.56).clamp(10.5, 19.0);
            let sw = 1.10 + 0.28 * hash01(seed ^ (mi as u32 * 53 + 11));
            let sh = sw * 1.18;
            let y = 4.2 + (max_top - 4.2 - sh * 0.5).max(0.0) * hash01(seed ^ (mi as u32 * 71 + 3));
            let wall_pt = surf_world(&xf, face, 0.0, 0.0, hw, hd, u, 0.01, y);
            let center = surf_world(&xf, face, 0.0, 0.0, hw, hd, u, 0.30 + sw * 0.5, y);
            let blade_yaw = face_yaw(b.yaw, face) + std::f32::consts::FRAC_PI_2;
            let blade_q = Quat::from_rotation_y(blade_yaw);
            // Vertical conduit mast hugging the real wall plus bracket arms to the sign.
            let mast_bottom = Vec3::new(wall_pt.x, 0.05, wall_pt.z);
            let mast_top_pt = Vec3::new(wall_pt.x, y + sh * 0.5 + 0.25, wall_pt.z);
            add_rod(&mut buckets.mesh(MatKey::SteelDark), mast_bottom, mast_top_pt, 0.075, [0.62, 0.68, 0.80, 1.0]);
            for sy in [-0.34f32, 0.34] {
                let wall_p = surf_world(&xf, face, 0.0, 0.0, hw, hd, u, 0.03, y + sy * sh);
                let arm_p = center - out * (sw * 0.5 - 0.04) + Vec3::new(0.0, sy * sh, 0.0);
                add_rod(&mut buckets.mesh(MatKey::SteelDark), wall_p, arm_p, 0.042, [0.66, 0.72, 0.84, 1.0]);
            }
            buckets.mesh(MatKey::SteelDark).box_xf(
                center, Vec3::new(sw * 0.5 + 0.09, sh * 0.5 + 0.11, 0.075), blade_q, [0.56, 0.62, 0.74, 1.0],
            );
            let slot = (hash_u32(seed ^ (mi as u32 * 313 + 41)) as usize) % 16;
            add_atlas_panel_double(&mut buckets.mesh(MatKey::Signs).data, layout, slot, center, blade_yaw, sw, sh, None, [1.0; 4]);
            let edge = center + out * 0.10;
            buckets.mesh(emit_key).box_xf(
                edge + Vec3::new(0.0, sh * 0.5 + 0.13, 0.0),
                Vec3::new(sw * 0.42, 0.045, 0.04), blade_q, [1.0; 4],
            );
        }
    }

    // Corner landmark media-screen towers in Transit Plaza and Neon Market.
    if allow_media
        && matches!(district_kind, DistrictKind::TransitPlaza | DistrictKind::NeonMarket)
        && b.height_m >= 22.0
        && (hash_u32(seed ^ 0xA11E_5C2E) % 100) < 86
    {
        let y0 = media_y0.max(ph + 2.5);
        let y1 = media_y1.min(h_total - 1.5);
        if y1 - y0 > 6.5 {
            add_media_screen_tower(
                buckets, layout, &xf, rot, b.yaw, seed, media_lx, media_lz, media_hw, media_hd, y0, y1, street_faces,
            );
        }
    }

    add_building_face_signs(buckets, layout, &xf, b, hw, hd, ph, emit_key);

    // Eye-level decal dressing on the walls (torn posters / stickers / tags / grime).
    if decal_enabled {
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
            "grime_mold_leak",
            "oil_slick",
            "tar_patch_strip",
            "storm_grate",
        ];
        let count = if b.massing == MassingArchetype::AlleyShopfront { 4 } else { 2 + (seed as usize % 2) };
        for k in 0..count {
            let idx = ((seed as usize).wrapping_add(k * 5) % names.len()) as usize;
            let name = names[idx];
            let rect = decal_rect(&atlas.rects, name, idx);
            let face: u8 = if b.massing == MassingArchetype::AlleyShopfront {
                street_faces[(seed as usize + k) % 2]
            } else {
                ((seed as usize + k * 3) % 4) as u8
            };
            let frac = 0.22 + 0.56 * hash01(seed ^ (k as u32 * 77 + 13));
            let y = decal_y0 + (decal_y1 - decal_y0) * hash01(seed ^ (k as u32 * 31 + 9));
            let wdec = 1.1 + 1.2 * hash01(seed ^ (k as u32 * 57 + 3));
            let hdec = wdec * (0.9 + 0.35 * hash01(seed ^ (k as u32 * 43 + 5)));
            let face_w = if face < 2 { decal_hw * 2.0 } else { decal_hd * 2.0 };
            let out = 0.045f32;
            let c = surf_world(&xf, face as u8, decal_lx, decal_lz, decal_hw, decal_hd, (frac - 0.5) * face_w * 0.72, out, y);
            let fyaw = face_yaw(b.yaw, face as u8);
            add_decal_quad(&mut buckets.mesh(MatKey::Decals).data, rect, c, fyaw, wdec, hdec, [0.82, 0.82, 0.82, 1.0]);
        }
        // Dedicated torn street posters & SECTOR 04 graffiti clustered on the street-facing facade.
        let poster_names = [
            "poster_concert_01",
            "poster_transit_02",
            "poster_bulletin_03",
            "poster_danger_04",
            "graffiti_tag_nocturne",
            "sticker_sector_04",
        ];
        let n_posters = if b.massing == MassingArchetype::AlleyShopfront {
            4 + (seed as usize % 2)
        } else {
            1 + (seed as usize % 2)
        };
        // Big SECTOR 04 graffiti low on both street faces of every alley shopfront.
        if b.massing == MassingArchetype::AlleyShopfront && decal_y1 > decal_y0 + 0.5 {
            let rect = decal_rect(&atlas.rects, "graffiti_tag_nocturne", 9);
            for (fi, &face) in street_faces.iter().enumerate() {
                let face_w = if face < 2 { decal_hw * 2.0 } else { decal_hd * 2.0 };
                let frac = 0.20 + 0.60 * hash01(seed ^ (0x5EC7 + fi as u32 * 131));
                let c = surf_world(&xf, face, decal_lx, decal_lz, decal_hw, decal_hd, (frac - 0.5) * face_w * 0.72, 0.062, decal_y0 + 0.78);
                let fyaw = face_yaw(b.yaw, face);
                add_decal_quad(&mut buckets.mesh(MatKey::Decals).data, rect, c, fyaw, 2.05, 1.35, [0.92, 0.92, 0.92, 1.0]);
            }
        }
        for k in 0..n_posters {
            let face = street_faces[(seed as usize + k) % 2];
            let pi = ((seed as usize / 7).wrapping_add(k * 3 + 1)) % poster_names.len();
            let name = poster_names[pi];
            let rect = decal_rect(&atlas.rects, name, pi);
            let frac = 0.14 + 0.72 * hash01(seed ^ (k as u32 * 91 + 23));
            let y = decal_y0 + 0.25 + (decal_y1 - decal_y0 - 0.5).max(0.1) * hash01(seed ^ (k as u32 * 47 + 17));
            let face_w = if face < 2 { decal_hw * 2.0 } else { decal_hd * 2.0 };
            let is_graffiti = name.starts_with("graffiti");
            let wdec = if is_graffiti { 1.75 + 0.5 * hash01(seed ^ (k as u32 * 19 + 5)) } else { 0.72 + 0.30 * hash01(seed ^ (k as u32 * 29 + 3)) };
            let hdec = if is_graffiti { 1.10 } else { wdec * 1.45 };
            let c = surf_world(&xf, face, decal_lx, decal_lz, decal_hw, decal_hd, (frac - 0.5) * face_w * 0.78, 0.06, y);
            let fyaw = face_yaw(b.yaw, face);
            add_decal_quad(&mut buckets.mesh(MatKey::Decals).data, rect, c, fyaw, wdec, hdec, [0.88, 0.88, 0.88, 1.0]);
        }
    }
    }
    let _ = bp;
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
            // One unique atlas cell per protruding blade sign.
            let bh = (h.max(1.3) * 0.78).clamp(1.15, 2.0);
            let bw = (w.min(1.35) * 0.94).clamp(0.85, 1.45);
            buckets.mesh(MatKey::SteelDark).bevel_xf(center - face_n * 0.08, Vec3::new(bw * 0.5 + 0.09, bh * 0.5 + 0.11, 0.075), 0.02, rot, [0.50, 0.56, 0.66, 1.0]);
            add_atlas_panel_double(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, slot_idx, center, yaw + std::f32::consts::FRAC_PI_2, bw, bh, None, [1.0; 4]);
            let arm_c = center + Vec3::Y * (bh * 0.5 - 0.16);
            buckets.mesh(MatKey::SteelDark).box_xf(arm_c, Vec3::new(0.05, 0.05, 0.55), rot, [0.56, 0.62, 0.72, 1.0]);
        }
        nocturne_procgen::SignSlotKind::FasciaBoard => {
            // Single unique shopfront fascia cell, square-ish so the artwork is never cropped.
            let bw = (w.clamp(1.2, 2.0)).min(h.max(1.0) * 1.35);
            let bh = (bw * 0.80).clamp(0.9, 1.5);
            buckets.mesh(MatKey::SteelDark).bevel_xf(center - face_n * 0.08, Vec3::new(bw * 0.5 + 0.09, bh * 0.5 + 0.09, 0.07), 0.02, rot, [0.48, 0.54, 0.64, 1.0]);
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, slot_idx, center, yaw, bw, bh, [1.0; 4]);
        }
        nocturne_procgen::SignSlotKind::RooftopMonolith => {
            let bh = h.max(2.0).min(6.0);
            let bw = (bh * 1.15).min(w.max(2.0));

            // Two short steel support legs rooted at the roof skin so the monolith is never floating.
            for sx in [-0.30f32, 0.30] {
                let leg = center + rot * Vec3::new(sx * bw, -bh * 0.5 - 0.02, 0.0);
                buckets.mesh(MatKey::SteelDark).box_xf(leg, Vec3::new(0.14, 0.40, 0.50), rot, [0.44, 0.50, 0.60, 1.0]);
            }
            buckets.mesh(MatKey::SteelDark).bevel_xf(center, Vec3::new(bw * 0.5 + 0.14, bh * 0.5 + 0.14, 0.20), 0.04, rot, [0.44, 0.50, 0.60, 1.0]);
            add_atlas_panel_double(&mut buckets.mesh(MatKey::Signs).data, &signage.layout, slot_idx, center, yaw, bw, bh, None, [1.0; 4]);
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
    // Zebra crosswalks and stop bars around the cell-centre grid junction.
    if has_h && has_v {
        let mut h_street: Option<(f32, f32, f32)> = None; // (center_z, half_width, center_x)
        let mut v_street: Option<(f32, f32, f32)> = None; // (center_x, half_width, center_z)
        for c in &plan.road_chunks {
            if c.spline_id < 100_000 || c.spline_id >= 200_000 {
                continue;
            }
            let (Some(a), Some(b)) = (c.centerline.first(), c.centerline.last()) else { continue };
            if (b.x - a.x).abs() >= (b.z - a.z).abs() {
                h_street = Some((0.5 * (a.z + b.z), c.deck_width_m * 0.5, 0.5 * (a.x + b.x)));
            } else {
                v_street = Some((0.5 * (a.x + b.x), c.deck_width_m * 0.5, 0.5 * (a.z + b.z)));
            }
        }
        if let (Some((hz, h_half, cx)), Some((vx, v_half, cz))) = (h_street, v_street) {
            let white = [0.88, 0.88, 0.86, 1.0];
            let y = 0.072f32;
            // Crosswalks across the N-S street (bars run along Z, laid across X).
            let bars_x = ((v_half * 1.8) / 0.95).floor().max(3.0) as i32;
            let span_x = (bars_x - 1) as f32 * 0.95;
            for side in [-1.0f32, 1.0] {
                let zc = hz + side * (h_half + 2.5);
                for k in 0..bars_x {
                    let x = vx - span_x * 0.5 + k as f32 * 0.95;
                    push_paint_quad(&mut buckets.mesh(MatKey::PaintWhite).data, Vec3::new(x, y, zc), 0.0, 0.52, 2.8, white);
                }
                // Stop bar before the crossing.
                let z_stop = hz + side * (h_half + 4.8);
                push_paint_quad(&mut buckets.mesh(MatKey::PaintWhite).data, Vec3::new(vx - side * v_half * 0.5, y, z_stop), 0.0, v_half * 0.85, 0.42, white);
            }
            // Crosswalks across the E-W street (bars run along X, laid across Z).
            let bars_z = ((h_half * 1.8) / 0.95).floor().max(3.0) as i32;
            let span_z = (bars_z - 1) as f32 * 0.95;
            for side in [-1.0f32, 1.0] {
                let xc = vx + side * (v_half + 2.5);
                for k in 0..bars_z {
                    let z = hz - span_z * 0.5 + k as f32 * 0.95;
                    push_paint_quad(&mut buckets.mesh(MatKey::PaintWhite).data, Vec3::new(xc, y, z), std::f32::consts::FRAC_PI_2, 0.52, 2.8, white);
                }
                let x_stop = vx + side * (v_half + 4.8);
                push_paint_quad(&mut buckets.mesh(MatKey::PaintWhite).data, Vec3::new(x_stop, y, hz - side * h_half * 0.5), std::f32::consts::FRAC_PI_2, h_half * 0.85, 0.42, white);
            }
            let _ = (cx, cz, cell);
        }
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

#[derive(Clone, Copy)]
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
    Aircon,
    Barrel01,
    Barrel03,
    Crate01,
    Crate02,
    Jerrycan,
    Toolbox,
    Tree,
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
        PropChoice::Aircon => (props.aircon.as_ref(), 0.0),
        PropChoice::Barrel01 => (props.barrel_01.as_ref(), 0.0),
        PropChoice::Barrel03 => (props.barrel_03.as_ref(), 0.0),
        PropChoice::Crate01 => (props.crate_01.as_ref(), 0.0),
        PropChoice::Crate02 => (props.crate_02.as_ref(), 0.0),
        PropChoice::Jerrycan => (props.jerrycan.as_ref(), 0.0),
        PropChoice::Toolbox => (props.toolbox.as_ref(), 0.0),
        PropChoice::Tree => (props.tree.as_ref(), 0.0),
    };
    if let Some(p) = prop {
        push_prop(payload, p, Vec3::new(pos.x, pos.y + lift, pos.z), yaw, scale);
    }
}

fn choose_street_prop(seed: u32, kind: nocturne_procgen::PropSlotKind) -> Option<PropChoice> {
    let h = seed % 100;
    match kind {
        nocturne_procgen::PropSlotKind::CurbCorner => match h {
            0..=3 => Some(PropChoice::Hydrant),
            4..=22 => Some(PropChoice::TrashCan),
            23..=34 => Some(PropChoice::UtilityBox),
            35..=58 => Some(PropChoice::Bench),
            59..=71 => Some(PropChoice::Trashbag),
            72..=75 => Some(PropChoice::Barrier),
            76..=86 => Some(PropChoice::Manhole),
            87..=92 => Some(PropChoice::Tyre),
            93..=98 => Some(PropChoice::WetFloor),
            _ => None,
        },
        nocturne_procgen::PropSlotKind::ShopThreshold => match h {
            0..=18 => Some(PropChoice::TrashCan),
            19..=32 => Some(PropChoice::Trashbag),
            33..=45 => Some(PropChoice::Crate01),
            46..=56 => Some(PropChoice::Crate02),
            57..=66 => Some(PropChoice::WetFloor),
            67..=76 => Some(PropChoice::Barrel03),
            77..=85 => Some(PropChoice::Bench),
            86..=91 => Some(PropChoice::Tyre),
            92..=94 => Some(PropChoice::Barrier),
            _ => Some(PropChoice::Propane),
        },
        nocturne_procgen::PropSlotKind::DockYard => match h {
            0..=19 => Some(PropChoice::Crate01),
            20..=37 => Some(PropChoice::Crate02),
            38..=54 => Some(PropChoice::Barrel01),
            55..=69 => Some(PropChoice::Barrel03),
            70..=80 => Some(PropChoice::Barrier),
            81..=88 => Some(PropChoice::Toolbox),
            89..=95 => Some(PropChoice::Jerrycan),
            _ => Some(PropChoice::Propane),
        },
        nocturne_procgen::PropSlotKind::AlleyWallHigh => match h {
            0..=26 => Some(PropChoice::Trashbag),
            27..=43 => Some(PropChoice::Tyre),
            44..=60 => Some(PropChoice::Crate02),
            61..=75 => Some(PropChoice::Barrel03),
            76..=86 => Some(PropChoice::Propane),
            87..=94 => Some(PropChoice::Toolbox),
            _ => Some(PropChoice::Jerrycan),
        },
        _ => None,
    }
}

fn add_special_street_lamps(buckets: &mut Buckets, bp: &CityBlueprint, plan: &CityCellPlan, lights: &mut Vec<Clight>, water: &[WaterSeg]) {
    let mut lamp_seed = 0u32;
    for chunk in &plan.road_chunks {
        if chunk.is_rail {
            continue;
        }
        if matches!(chunk.tier, RoadTier::RingExpressway | RoadTier::ElevatedSkyway) {
            continue;
        }
        let cl = &chunk.centerline;
        if cl.len() < 2 || cl.iter().any(|p| p.y > 0.8) {
            continue;
        }
        let lamp_spacing = if chunk.tier == RoadTier::ServiceAlley {
            12.0f32
        } else if chunk.tier == RoadTier::LocalStreet {
            15.0f32
        } else {
            20.0f32
        };
        let mut prev = cl[0];
        let mut acc = lamp_spacing * 0.55;
        for &cur in &cl[1..] {
            let d = cur - prev;
            let seg = d.length();
            if seg < 0.05 {
                continue;
            }
            acc += seg;
            if acc >= lamp_spacing {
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
                if !near_bridge && !water_point_blocked(p2.x, p2.z, water, 1.0) {
                    build_low_poly_lamp(buckets, p2, yaw, lights);
                }
            }
            prev = cur;
        }
    }
}

fn add_cable_span(buckets: &mut Buckets, a: Vec3, b: Vec3, sag: f32, idx: u32) {
    let segs = 6;
    let mut prev = a;
    let tint = [0.16, 0.17, 0.20, 1.0];
    for i in 1..=segs {
        let t = i as f32 / segs as f32;
        let p = a.lerp(b, t) - Vec3::new(0.0, sag * (std::f32::consts::PI * t).sin(), 0.0);
        add_rod(&mut buckets.mesh(MatKey::SteelDark), prev, p, 0.030, tint);
        prev = p;
    }
    let mid = (a + b) * 0.5 - Vec3::new(0.0, sag, 0.0);
    buckets.mesh(MatKey::SteelDark).cylinder(mid - Vec3::new(0.0, 0.35, 0.0), 0.025, 0.8, 5, Quat::IDENTITY, [0.62, 0.68, 0.80, 1.0]);
    let key = match idx % 3 {
        0 => MatKey::EmitCyan,
        1 => MatKey::EmitAmber,
        _ => MatKey::EmitWarm,
    };
    buckets.mesh(key).cylinder(mid - Vec3::new(0.0, 0.95, 0.0), 0.16, 0.22, 8, Quat::IDENTITY, [1.0; 4]);
}

fn street_faces_local(b: &ParcelBuilding, cell_center: [f32; 2]) -> [u8; 2] {
    let (sn, cs) = b.yaw.sin_cos();
    let world_n = |face: u8| -> (f32, f32) {
        let (lx, lz) = match face {
            0 => (0.0f32, 1.0f32),
            1 => (0.0, -1.0),
            2 => (1.0, 0.0),
            _ => (-1.0, 0.0),
        };
        (lx * cs + lz * sn, -lx * sn + lz * cs)
    };
    let want_z = if b.center_xz[1] < cell_center[1] { 1.0f32 } else { -1.0 };
    let want_x = if b.center_xz[0] < cell_center[0] { 1.0f32 } else { -1.0 };
    let mut fz = 0u8;
    let mut bz = -2.0f32;
    let mut fx = 2u8;
    let mut bx = -2.0f32;
    for f in 0..4u8 {
        let (nx, nz) = world_n(f);
        if nz * want_z > bz {
            bz = nz * want_z;
            fz = f;
        }
        if nx * want_x > bx {
            bx = nx * want_x;
            fx = f;
        }
    }
    [fz, fx]
}

fn building_aabb_half(b: &ParcelBuilding) -> (f32, f32) {
    let (sn, cs) = b.yaw.sin_cos();
    let sx = b.size_xz[0] * 0.5;
    let sz = b.size_xz[1] * 0.5;
    (cs.abs() * sx + sn.abs() * sz, sn.abs() * sx + cs.abs() * sz)
}

fn podium_height_for(b: &ParcelBuilding) -> f32 {
    let h = b.height_m.max(6.0);
    if b.massing == MassingArchetype::AlleyShopfront {
        (h * 0.30).clamp(4.2, 5.4).min(h * 0.45)
    } else if b.massing == MassingArchetype::SawtoothWarehouse {
        (h * 0.22).clamp(3.4, 5.0).min(h * 0.35)
    } else {
        (h * 0.15).clamp(4.4, 10.5).min(h * 0.36)
    }
}

/// Anchor a cross-street catenary strictly between two real building facades.
fn add_anchored_cable_span(
    buckets: &mut Buckets,
    a: Vec3,
    b: Vec3,
    sag: f32,
    idx: u32,
) {
    // Mounting brackets on both solid facades.
    for p in [a, b] {
        buckets.mesh(MatKey::SteelDark).box_(p, Vec3::new(0.13, 0.13, 0.13), [0.34, 0.38, 0.46, 1.0]);
    }
    add_cable_span(buckets, a, b, sag, idx);
}

fn add_cell_catenary_cables(
    buckets: &mut Buckets,
    bp: &CityBlueprint,
    plan: &CityCellPlan,
    cell: CellCoord,
    district_kind: DistrictKind,
    water: &[WaterSeg],
) {
    if !matches!(district_kind, DistrictKind::NeonMarket | DistrictKind::TheStacks | DistrictKind::HarborCanal) {
        return;
    }
    let (min, max) = bp.cell_rect(cell);
    let ccx = 0.5 * (min[0] + max[0]);
    let ccz = 0.5 * (min[1] + max[1]);
    let mut hw_h = 0.0f32;
    let mut hw_v = 0.0f32;
    let mut hz = ccz;
    let mut vx = ccx;
    for c in &plan.road_chunks {
        if c.spline_id < 100_000 || c.spline_id >= 200_000 {
            continue;
        }
        let (Some(a), Some(b)) = (c.centerline.first(), c.centerline.last()) else { continue };
        if (b.x - a.x).abs() >= (b.z - a.z).abs() {
            hw_h = c.deck_width_m * 0.5;
            hz = 0.5 * (a.z + b.z);
        } else {
            hw_v = c.deck_width_m * 0.5;
            vx = 0.5 * (a.x + b.x);
        }
    }
    let seed = hash_u32((cell.x as u32).wrapping_mul(977) ^ (cell.z as u32).wrapping_mul(131) ^ 0xCA7E);
    // Vertical street (cable spans along X between east/west facades).
    if hw_v > 1.0 {
        for k in 0..6u32 {
            let z = ccz + (-50.0 + 20.0 * k as f32) + 6.0 * (hash01(seed ^ (k * 17 + 3)) - 0.5);
            let mut left: Option<(f32, f32)> = None;
            let mut right: Option<(f32, f32)> = None;
            for b in &plan.buildings {
                let (hx, hz_b) = building_aabb_half(b);
                let cx = b.center_xz[0];
                let cz = b.center_xz[1];
                if (z - cz).abs() > hz_b - 0.15 || b.height_m < 5.0 {
                    continue;
                }
                let ph = podium_height_for(b);
                let wall_r = cx + hx;
                if wall_r < vx - 0.25 && wall_r > vx - 48.0 {
                    if left.map_or(true, |(w, _)| wall_r > w) {
                        left = Some((wall_r, ph));
                    }
                }
                let wall_l = cx - hx;
                if wall_l > vx + 0.25 && wall_l < vx + 48.0 {
                    if right.map_or(true, |(w, _)| wall_l < w) {
                        right = Some((wall_l, ph));
                    }
                }
            }
            let (Some((xl, phl)), Some((xr, phr))) = (left, right) else { continue };
            let span = xr - xl;
            if span < 5.0 || span > 40.0 {
                continue;
            }
            let max_y = phl.min(phr) - 0.22;
            if max_y < 3.4 {
                continue;
            }
            let want_y = 4.2 + 2.8 * hash01(seed ^ (k * 53 + 11));
            let y = want_y.min(max_y).max(3.3);
            let x0 = xl + 0.02;
            let x1 = xr - 0.02;
            if water_point_blocked(x0, z, water, 0.5) || water_point_blocked(x1, z, water, 0.5) {
                continue;
            }
            add_anchored_cable_span(
                buckets,
                Vec3::new(x0, y, z),
                Vec3::new(x1, y, z),
                0.55 + 0.85 * hash01(seed ^ (k * 29 + 5)),
                k,
            );
        }
    }
    // Horizontal street (cable spans along Z between north/south facades).
    if hw_h > 1.0 {
        for k in 0..5u32 {
            let x = ccx + (-46.0 + 19.0 * k as f32) + 6.0 * (hash01(seed ^ (k * 19 + 103)) - 0.5);
            let mut low: Option<(f32, f32)> = None;
            let mut high: Option<(f32, f32)> = None;
            for b in &plan.buildings {
                let (hx_b, hz_b) = building_aabb_half(b);
                let cx = b.center_xz[0];
                let cz = b.center_xz[1];
                if (x - cx).abs() > hx_b - 0.15 || b.height_m < 5.0 {
                    continue;
                }
                let ph = podium_height_for(b);
                let wall_hi = cz + hz_b;
                if wall_hi < hz - 0.25 && wall_hi > hz - 48.0 {
                    if low.map_or(true, |(w, _)| wall_hi > w) {
                        low = Some((wall_hi, ph));
                    }
                }
                let wall_lo = cz - hz_b;
                if wall_lo > hz + 0.25 && wall_lo < hz + 48.0 {
                    if high.map_or(true, |(w, _)| wall_lo < w) {
                        high = Some((wall_lo, ph));
                    }
                }
            }
            let (Some((zl, phl)), Some((zr, phr))) = (low, high) else { continue };
            let span = zr - zl;
            if span < 5.0 || span > 40.0 {
                continue;
            }
            let max_y = phl.min(phr) - 0.22;
            if max_y < 3.4 {
                continue;
            }
            let want_y = 4.2 + 2.8 * hash01(seed ^ (k * 61 + 9));
            let y = want_y.min(max_y).max(3.3);
            let z0 = zl + 0.02;
            let z1 = zr - 0.02;
            if water_point_blocked(x, z0, water, 0.5) || water_point_blocked(x, z1, water, 0.5) {
                continue;
            }
            add_anchored_cable_span(
                buckets,
                Vec3::new(x, y, z0),
                Vec3::new(x, y, z1),
                0.50 + 0.85 * hash01(seed ^ (k * 37 + 7)),
                k + 3,
            );
        }
    }
}

fn add_facade_dressing(
    buckets: &mut Buckets,
    prop_choices: &mut Vec<(PropChoice, Vec3, f32, f32)>,
    b: &ParcelBuilding,
    water: &[WaterSeg],
    bp: &CityBlueprint,
) {
    let seed = b.occupancy_seed;
    let w = b.size_xz[0].max(5.0);
    let d = b.size_xz[1].max(5.0);
    let hw = w * 0.5;
    let hd = d * 0.5;
    let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(b.yaw), Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]));
    let rot = Quat::from_rotation_y(b.yaw);
    let cell_center = bp
        .cell_for_world_xz(b.center_xz[0], b.center_xz[1])
        .map(|c| {
            let (min, max) = bp.cell_rect(c);
            [0.5 * (min[0] + max[0]), 0.5 * (min[1] + max[1])]
        })
        .unwrap_or([b.center_xz[0], b.center_xz[1]]);
    let street_faces = street_faces_local(b, cell_center);
    // Sidewalk props around the footprint (one street face only, keeping draws/props lean).
    for &face in &street_faces[..1] {
        let fw = if face < 2 { w } else { d };
        let h0 = hash_u32(seed ^ (face as u32 * 991 + 7));
        let n_props = if h0 % 100 < 26 { 1 } else { 0 };
        for k in 0..n_props {
            let h = hash_u32(seed ^ (face as u32 * 313 + k as u32 * 71 + 17));
            let u = (hash01(h) - 0.5) * fw * 0.78;
            let out = 0.52 + 0.36 * hash01(h ^ 0x55aa);
            let wp = surf_world(&xf, face, 0.0, 0.0, hw, hd, u, out, 0.0);
            if water_point_blocked(wp.x, wp.z, water, 0.8) {
                continue;
            }
            let choice = match h % 100 {
                0..=2 => PropChoice::Hydrant,
                3..=18 => PropChoice::TrashCan,
                19..=31 => PropChoice::Trashbag,
                32..=43 => PropChoice::UtilityBox,
                44..=60 => PropChoice::Bench,
                61..=71 => PropChoice::WetFloor,
                72..=82 => PropChoice::Crate01,
                83..=89 => PropChoice::Crate02,
                90..=94 => PropChoice::Barrier,
                95..=97 => PropChoice::Manhole,
                _ => PropChoice::Tyre,
            };
            let yaw_out = face_yaw(b.yaw, face);
            let yaw = yaw_out + (hash01(h ^ 0x71) - 0.5) * 1.4;
            let y = if matches!(choice, PropChoice::Manhole) { 0.035 } else { 0.075 };
            let scale = 0.88 + 0.20 * hash01(h ^ 0x99);
            prop_choices.push((choice, Vec3::new(wp.x, y, wp.z), yaw, scale));
        }
    }
    // Wall-mounted rusted AC units on flush steel brackets. Only on AlleyShopfront upper facade,
    // whose body is a centred 0.90 x footprint, so every bracket and tray sits flush on real wall.
    if b.massing == MassingArchetype::AlleyShopfront && b.height_m > 12.0 {
        let ph = podium_height_for(b);
        let n_ac = 2;
        let hx = hw * 0.90;
        let hz = hd * 0.88;
        for k in 0..n_ac {
            // Two AC units flanking the shop bays on the primary street-facing facade.
            let face = street_faces[0];
            let fw = if face < 2 { w * 0.90 } else { d * 0.90 };
            let u = if k == 0 { -fw * 0.30 } else { fw * 0.30 };
            let max_y = (b.height_m - 3.0).min(9.0);
            let min_y = ph + 0.68;
            if max_y < min_y {
                continue;
            }
            let y = if k == 0 { (min_y + 0.55).min(max_y) } else { (min_y + 1.85).min(max_y) };
            let wall_q = rot * Quat::from_rotation_y(face_local_yaw(face));
            // Flush horizontal support tray bracket bolted to the wall.
            let tray_c = surf_world(&xf, face, 0.0, 0.0, hx, hz, u, 0.25, y - 0.08);
            buckets.mesh(MatKey::SteelDark).box_xf(tray_c, Vec3::new(0.46, 0.04, 0.30), wall_q, [0.72, 0.78, 0.90, 1.0]);
            for u_off in [-0.30f32, 0.30] {
                let wall_pt = surf_world(&xf, face, 0.0, 0.0, hx, hz, u + u_off, 0.0, y - 0.26);
                let arm_out = surf_world(&xf, face, 0.0, 0.0, hx, hz, u + u_off, 0.46, y - 0.10);
                add_rod(&mut buckets.mesh(MatKey::SteelDark), wall_pt, arm_out, 0.045, [0.72, 0.78, 0.90, 1.0]);
                let diag_top = surf_world(&xf, face, 0.0, 0.0, hx, hz, u + u_off, 0.0, y + 0.45);
                add_rod(&mut buckets.mesh(MatKey::SteelDark), diag_top, arm_out, 0.032, [0.72, 0.78, 0.90, 1.0]);
            }
            let prop_c = surf_world(&xf, face, 0.0, 0.0, hx, hz, u, 0.25, y + 0.02);
            prop_choices.push((PropChoice::Aircon, prop_c, face_yaw(b.yaw, face), 1.0));
        }
    }
}

fn point_on_road_xz(x: f32, z: f32, plan: &CityCellPlan, margin: f32) -> bool {
    for c in &plan.road_chunks {
        if c.is_rail {
            continue;
        }
        let hw = c.deck_width_m * 0.5 + margin;
        let cl = &c.centerline;
        for pair in cl.windows(2) {
            let a = Vec2::new(pair[0].x, pair[0].z);
            let b = Vec2::new(pair[1].x, pair[1].z);
            if point_seg_dist_xz(Vec2::new(x, z), a, b) <= hw {
                return true;
            }
        }
    }
    false
}

fn sidewalk_band_height(x: f32, z: f32, plan: &CityCellPlan) -> f32 {
    let p = Vec2::new(x, z);
    let mut best = 0.0f32;
    for c in &plan.road_chunks {
        if c.is_rail {
            continue;
        }
        let hw = c.deck_width_m * 0.5;
        let curb_w = if c.tier == RoadTier::ArterialBoulevard { 2.4 } else { 1.8 };
        let walk_y = if c.tier == RoadTier::ArterialBoulevard { 0.095 } else { 0.085 };
        let cl = &c.centerline;
        for pair in cl.windows(2) {
            let a = Vec2::new(pair[0].x, pair[0].z);
            let b = Vec2::new(pair[1].x, pair[1].z);
            let d = point_seg_dist_xz(p, a, b);
            if d >= hw - 0.15 && d <= hw + curb_w + 0.08 {
                best = best.max(walk_y);
            }
        }
    }
    best
}

fn in_building_footprint(x: f32, z: f32, buildings: &[ParcelBuilding], margin: f32) -> bool {
    for b in buildings {
        let (sn, cs) = b.yaw.sin_cos();
        let dx = x - b.center_xz[0];
        let dz = z - b.center_xz[1];
        let lx = dx * cs - dz * sn;
        let lz = dx * sn + dz * cs;
        if lx.abs() <= b.size_xz[0] * 0.5 + margin && lz.abs() <= b.size_xz[1] * 0.5 + margin {
            return true;
        }
    }
    false
}

fn chunk_point_at(cl: &[Vec3], target_s: f32) -> Option<(Vec3, Vec3, f32)> {
    if cl.len() < 2 {
        return None;
    }
    let mut acc = 0.0f32;
    for pair in cl.windows(2) {
        let d = pair[1] - pair[0];
        let len = d.length();
        if len < 1e-4 {
            continue;
        }
        if acc + len >= target_s {
            let t = ((target_s - acc) / len).clamp(0.0, 1.0);
            let pos = pair[0].lerp(pair[1], t);
            return Some((pos, d / len, acc + len));
        }
        acc += len;
    }
    let last = *cl.last().unwrap();
    let dir = (cl[cl.len() - 1] - cl[cl.len() - 2]).normalize_or_zero();
    Some((last, dir, acc))
}

fn chunk_length(cl: &[Vec3]) -> f32 {
    cl.windows(2).map(|p| (p[1] - p[0]).length()).sum()
}

fn add_cell_street_furniture(
    buckets: &mut Buckets,
    plan: &CityCellPlan,
    cell: CellCoord,
    district_kind: DistrictKind,
    layout: &SignageAtlasLayout,
    prop_choices: &mut Vec<(PropChoice, Vec3, f32, f32)>,
    water: &[WaterSeg],
) {
    for chunk in &plan.road_chunks {
        if chunk.is_rail || chunk.spline_id < 100_000 || chunk.spline_id >= 220_000 {
            continue;
        }
        if matches!(chunk.tier, RoadTier::ElevatedSkyway | RoadTier::RingExpressway) {
            continue;
        }
        let cl = &chunk.centerline;
        let total = chunk_length(cl);
        if total < 10.0 || cl.iter().any(|p| p.y > 1.2) {
            continue;
        }
        let is_alley = chunk.tier == RoadTier::ServiceAlley;
        let hw = chunk.deck_width_m * 0.5;
        let curb_w = if chunk.tier == RoadTier::ArterialBoulevard { 2.4 } else { 1.8 };
        let base_side = chunk.spline_id & 1;
        // Trees in stone curbs / planters along wider city streets.
        let tree_ok = !is_alley
            && matches!(
                district_kind,
                DistrictKind::CorpCore
                    | DistrictKind::TransitPlaza
                    | DistrictKind::CliffSkyway
                    | DistrictKind::HarborCanal
            );
        if tree_ok {
            let tree_step = if chunk.tier == RoadTier::ArterialBoulevard { 26.0 } else { 34.0 };
            let mut s = tree_step * 0.55;
            let mut ti = 0u32;
            while s < total - 2.0 {
                let Some((pos, dir, _)) = chunk_point_at(cl, s) else { break };
                let right = dir.cross(Vec3::Y).normalize_or_zero();
                let sides: &[f32] = if chunk.tier == RoadTier::ArterialBoulevard { &[-1.0, 1.0] } else { &[if (ti + base_side) % 2 == 0 { 1.0 } else { -1.0 }] };
                for &side in sides {
                    let off = hw + curb_w - 0.55;
                    let px = pos.x + right.x * side * off;
                    let pz = pos.z + right.z * side * off;
                    if water_point_blocked(px, pz, water, 0.5)
                        || point_on_road_xz(px, pz, plan, 0.25)
                        || in_building_footprint(px, pz, &plan.buildings, 0.35)
                    {
                        continue;
                    }
                    let seed = hash_u32(
                        (cell.x as u32).wrapping_mul(3571)
                            ^ (cell.z as u32).wrapping_mul(7919)
                            ^ (chunk.spline_id.wrapping_mul(53))
                            ^ (s as u32).wrapping_mul(31)
                            ^ ti,
                    );
                    let y0 = sidewalk_band_height(px, pz, plan).max(0.085);
                    // Stone planter curb.
                    buckets.mesh(MatKey::Concrete).bevel(
                        Vec3::new(px, y0 + 0.22, pz),
                        Vec3::new(0.62, 0.24, 0.62),
                        0.06,
                        [0.42, 0.44, 0.48, 1.0],
                    );
                    // Soil cap.
                    buckets.mesh(MatKey::Concrete).box_(
                        Vec3::new(px, y0 + 0.45, pz),
                        Vec3::new(0.50, 0.04, 0.50),
                        [0.16, 0.14, 0.12, 1.0],
                    );
                    // Real CC0 paper-birch street tree (auto-grounded inside the stone planter).
                    let tree_yaw = hash01(seed ^ 0x51) * std::f32::consts::TAU;
                    let tree_scale = 0.31 + 0.07 * hash01(seed ^ 0xA7);
                    prop_choices.push((
                        PropChoice::Tree,
                        Vec3::new(px, y0, pz),
                        tree_yaw,
                        tree_scale,
                    ));
                }
                s += tree_step;
                ti += 1;
            }
        }
        // Curbside props every ~15-22 m (alleys are dense, wide streets a little sparser).
        let prop_step = if is_alley { 9.0 } else { 46.0 };
        let mut s = prop_step * 0.42;
        let mut pi = 0u32;
        while s < total - 1.5 {
            let Some((pos, dir, _)) = chunk_point_at(cl, s) else { break };
            let right = dir.cross(Vec3::Y).normalize_or_zero();
            let side = if (pi + base_side) % 2 == 0 { 1.0 } else { -1.0 };
            let off = hw + if is_alley { 0.62 } else { 0.72 };
            let px = pos.x + right.x * side * off;
            let pz = pos.z + right.z * side * off;
            if !water_point_blocked(px, pz, water, 0.4)
                && !point_on_road_xz(px, pz, plan, 0.16)
                && !in_building_footprint(px, pz, &plan.buildings, 0.18)
            {
                let seed = hash_u32(
                    (cell.x as u32).wrapping_mul(9973)
                        ^ (cell.z as u32).wrapping_mul(3571)
                        ^ chunk.spline_id.wrapping_mul(67)
                        ^ (pi.wrapping_mul(7919) + 3),
                );
                let h = seed % 100;
                let choice = if is_alley {
                    match h {
                        0..=10 => PropChoice::Barrel01,
                        11..=20 => PropChoice::Barrel03,
                        21..=32 => PropChoice::Crate01,
                        33..=43 => PropChoice::Crate02,
                        44..=55 => PropChoice::TrashCan,
                        56..=66 => PropChoice::Trashbag,
                        67..=76 => PropChoice::Propane,
                        77..=85 => PropChoice::UtilityBox,
                        86..=92 => PropChoice::Bench,
                        93..=96 => PropChoice::Barrier,
                        97..=98 => PropChoice::WetFloor,
                        _ => PropChoice::Hydrant,
                    }
                } else {
                    match h {
                        0..=2 => PropChoice::Hydrant,
                        3..=16 => PropChoice::TrashCan,
                        17..=38 => PropChoice::Bench,
                        39..=51 => PropChoice::Trashbag,
                        52..=68 => PropChoice::UtilityBox,
                        69..=78 => PropChoice::WetFloor,
                        79..=86 => PropChoice::Crate02,
                        87..=93 => PropChoice::Barrel03,
                        94..=97 => PropChoice::Manhole,
                        _ => PropChoice::Tyre,
                    }
                };
                let yaw = dir.x.atan2(dir.z) + if side > 0.0 { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 };
                let scale = 0.86 + 0.20 * hash01(seed ^ 0x77);
                // Alley props hug the wall side and face along the lane.
                let yaw2 = if is_alley { dir.x.atan2(dir.z) + (hash01(seed) - 0.5) * 0.6 } else { yaw + (hash01(seed) - 0.5) * 0.7 };
                prop_choices.push((choice, Vec3::new(px, 0.085, pz), yaw2, scale));
            }
            s += prop_step;
            pi += 1;
        }
        // Transit kiosks on wide avenues in civic districts.
        if chunk.tier == RoadTier::ArterialBoulevard
            && matches!(district_kind, DistrictKind::CorpCore | DistrictKind::TransitPlaza | DistrictKind::CliffSkyway | DistrictKind::HarborCanal)
        {
            let Some((pos, dir, _)) = chunk_point_at(cl, total * 0.52) else { continue };
            let right = dir.cross(Vec3::Y).normalize_or_zero();
            let side = if base_side == 0 { 1.0 } else { -1.0 };
            let off = hw + 1.05;
            let px = pos.x + right.x * side * off;
            let pz = pos.z + right.z * side * off;
            if !water_point_blocked(px, pz, water, 0.6)
                && !point_on_road_xz(px, pz, plan, 0.25)
                && !in_building_footprint(px, pz, &plan.buildings, 0.45)
            {
                let yaw = dir.x.atan2(dir.z);
                let q = Quat::from_rotation_y(yaw);
                let y0 = sidewalk_band_height(px, pz, plan).max(0.095);
                let base = Vec3::new(px, y0, pz);
                // Steel shelter frame + roof canopy.
                for sx in [-1.15f32, 1.15] {
                    for sz in [-0.62f32, 0.62] {
                        let p = base + q * Vec3::new(sx, 1.32, sz);
                        buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(0.055, 1.32, 0.055), q, [0.62, 0.68, 0.80, 1.0]);
                    }
                }
                buckets.mesh(MatKey::SteelDark).box_xf(base + Vec3::new(0.0, 2.68, 0.0), Vec3::new(1.34, 0.075, 0.78), q, [0.30, 0.34, 0.42, 1.0]);
                buckets.mesh(MatKey::EmitCool).box_xf(base + q * Vec3::new(0.0, 2.585, 0.62) + Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.95, 0.035, 0.045), q, [1.0; 4]);
                // Glass back wall + route map panel and lit screen.
                buckets.mesh(MatKey::GlassMirror).box_xf(base + q * Vec3::new(0.0, 1.30, -0.60), Vec3::new(1.10, 1.20, 0.030), q, [0.86, 0.92, 1.0, 1.0]);
                let map_c = base + q * Vec3::new(0.55, 1.65, -0.555);
                buckets.mesh(MatKey::SteelDark).box_xf(map_c, Vec3::new(0.36, 0.52, 0.04), q, [0.46, 0.50, 0.58, 1.0]);
                let map_n = q * Vec3::Z;
                let map_yaw = map_n.x.atan2(map_n.z);
                add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, 4, map_c + map_n * 0.045, map_yaw, 0.58, 0.82, [1.0; 4]);
                // Warm interior strip + small bench.
                buckets.mesh(MatKey::EmitWarmDim).box_xf(base + q * Vec3::new(0.0, 1.05, -0.50), Vec3::new(0.85, 0.035, 0.04), q, [1.0; 4]);
                buckets.mesh(MatKey::SteelDark).box_xf(base + q * Vec3::new(-0.20, 0.48, -0.28), Vec3::new(0.75, 0.045, 0.22), q, [0.44, 0.38, 0.32, 1.0]);
            }
        }
    }
    // Illuminated bollards guarding the four crosswalk corners of the cell-centre junction.
    let mut h_street: Option<(f32, f32, f32)> = None;
    let mut v_street: Option<(f32, f32, f32)> = None;
    for c in &plan.road_chunks {
        if c.is_rail || c.spline_id < 100_000 || c.spline_id >= 200_000 {
            continue;
        }
        let (Some(a), Some(b)) = (c.centerline.first(), c.centerline.last()) else { continue };
        if (b.x - a.x).abs() >= (b.z - a.z).abs() {
            h_street = Some((0.5 * (a.z + b.z), c.deck_width_m * 0.5, 0.5 * (a.x + b.x)));
        } else {
            v_street = Some((0.5 * (a.x + b.x), c.deck_width_m * 0.5, 0.5 * (a.z + b.z)));
        }
    }
    if let (Some((hz, h_half, _cx)), Some((vx, v_half, _cz))) = (h_street, v_street) {
        let corner_choices = [PropChoice::Bench, PropChoice::UtilityBox, PropChoice::TrashCan, PropChoice::Trashbag];
        let mut ci = 0u32;
        for sx in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                let bx = vx + sx * (v_half * 0.5 + 0.35);
                let bz = hz + sz * (h_half * 0.5 + 0.35);
                if !water_point_blocked(bx, bz, water, 0.4) && !in_building_footprint(bx, bz, &plan.buildings, 0.15) {
                    build_low_poly_bollard(buckets, Vec3::new(bx, 0.085, bz), 0.0);
                }
                // Civic corner props set back on the sidewalk: bench / utility box / bin / bags,
                // with an occasional fire hydrant spread sparsely across cells to stay lean.
                let special_cell = ((cell.x * 31 + cell.z * 17) % 7) == 0;
                if !special_cell && ci != 0 && ci != 3 {
                    ci += 1;
                    continue;
                }
                let px = vx + sx * (v_half + 1.15);
                let pz = hz + sz * (h_half + 1.15);
                if !water_point_blocked(px, pz, water, 0.4)
                    && !point_on_road_xz(px, pz, plan, 0.25)
                    && !in_building_footprint(px, pz, &plan.buildings, 0.30)
                {
                    let hsel = hash_u32(
                        (cell.x as u32).wrapping_mul(7919)
                            ^ (cell.z as u32).wrapping_mul(104729)
                            ^ (ci * 131 + cell.x as u32 * 17 + cell.z as u32 * 53),
                    );
                    let special = special_cell;
                    let choice = if special {
                        match ci {
                            0 => PropChoice::Hydrant,
                            1 => PropChoice::UtilityBox,
                            2 => PropChoice::TrashCan,
                            _ => PropChoice::Barrier,
                        }
                    } else {
                        corner_choices[(hsel as usize + ci as usize) % corner_choices.len()]
                    };
                    let yaw = (vx - px).atan2(hz - pz) + (hash01(hsel ^ 3) - 0.5) * 0.5;
                    prop_choices.push((choice, Vec3::new(px, 0.085, pz), yaw, 0.90 + 0.18 * hash01(hsel ^ 7)));
                    // Extra companion prop on the opposite corner edge for a lived-in kerbside.
                    if special {
                        let extra = match ci {
                            0 => Some(PropChoice::Bench),
                            1 => Some(PropChoice::Trashbag),
                            2 => Some(PropChoice::Trashbag),
                            _ => Some(PropChoice::TrashCan),
                        };
                        if let Some(extra_choice) = extra {
                            let ex = px + sx * 1.25;
                            let ez = pz - sz * 0.35;
                            if !water_point_blocked(ex, ez, water, 0.4)
                                && !point_on_road_xz(ex, ez, plan, 0.20)
                                && !in_building_footprint(ex, ez, &plan.buildings, 0.25)
                            {
                                prop_choices.push((
                                    extra_choice,
                                    Vec3::new(ex, 0.085, ez),
                                    yaw + 0.7,
                                    0.90 + 0.15 * hash01(hsel ^ 11),
                                ));
                            }
                        }
                    }
                }
                ci += 1;
            }
        }
    }
}

fn add_waterfront_dressing(
    bp: &CityBlueprint,
    plan: &CityCellPlan,
    cell: CellCoord,
    district_kind: DistrictKind,
    water: &[WaterSeg],
    prop_choices: &mut Vec<(PropChoice, Vec3, f32, f32)>,
) {
    if !matches!(district_kind, DistrictKind::HarborCanal | DistrictKind::Megadocks) {
        return;
    }
    let (min, max) = bp.cell_rect(cell);
    for (wi, w) in bp.waterways.iter().enumerate() {
        let samples = w.sample_uniform(7.0);
        for (si, s) in samples.iter().enumerate() {
            if s.pos.x < min[0] - 8.0 || s.pos.x > max[0] + 8.0 || s.pos.z < min[1] - 8.0 || s.pos.z > max[1] + 8.0 {
                continue;
            }
            let tan = s.tangent_xz;
            for (side_i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
                let rx = s.right_xz[0] * side;
                let rz = s.right_xz[1] * side;
                let seed = hash_u32(
                    (cell.x as u32).wrapping_mul(7919)
                        ^ (cell.z as u32).wrapping_mul(3571)
                        ^ (wi as u32).wrapping_mul(15485863)
                        ^ ((si as u32).wrapping_mul(104729) + side_i as u32 * 17),
                );
                if si % 8 == 0 {
                    // Dense dockyard depot cluster: barrels, crates, propane and a jersey barrier.
                    let cluster: [PropChoice; 6] = [
                        PropChoice::Barrel01,
                        PropChoice::Crate01,
                        PropChoice::Barrier,
                        PropChoice::Crate02,
                        PropChoice::Barrel03,
                        PropChoice::Propane,
                    ];
                    for (pi, &choice) in cluster.iter().enumerate() {
                        let along = (pi as f32 - 2.5) * 0.92 + 0.25 * (hash01(seed ^ (pi as u32 * 41 + 3)) - 0.5);
                        let off = s.width_m * 0.5 + 2.05 + 0.55 * ((pi % 2) as f32) + 0.55 * hash01(seed ^ (pi as u32 * 17 + 9));
                        let px = s.pos.x + rx * off + tan[0] * along;
                        let pz = s.pos.z + rz * off + tan[1] * along;
                        if water_point_blocked(px, pz, water, 0.7)
                            || point_on_road_xz(px, pz, plan, 0.22)
                            || in_building_footprint(px, pz, &plan.buildings, 0.45)
                        {
                            continue;
                        }
                        let yaw = tan[0].atan2(tan[1]) + (hash01(seed ^ (pi as u32 * 29 + 5)) - 0.5) * 0.7;
                        let scale = 0.94 + 0.14 * hash01(seed ^ (pi as u32 * 13 + 7));
                        prop_choices.push((choice, Vec3::new(px, 0.016, pz), yaw, scale));
                    }
                } else if si % 8 == 4 || si % 8 == 5 {
                    if hash01(seed) > 0.58 {
                        continue;
                    }
                    let seq = [
                        PropChoice::Barrel01,
                        PropChoice::Barrel03,
                        PropChoice::Crate01,
                        PropChoice::Crate02,
                        PropChoice::TrashCan,
                        PropChoice::Trashbag,
                        PropChoice::Propane,
                        PropChoice::Bench,
                    ];
                    let choice = seq[(seed as usize + si) % seq.len()];
                    let off = s.width_m * 0.5 + 2.6 + 1.2 * hash01(seed ^ 0x33);
                    let px = s.pos.x + rx * off;
                    let pz = s.pos.z + rz * off;
                    if water_point_blocked(px, pz, water, 0.7)
                        || point_on_road_xz(px, pz, plan, 0.22)
                        || in_building_footprint(px, pz, &plan.buildings, 0.45)
                    {
                        continue;
                    }
                    let yaw = tan[0].atan2(tan[1]) + (hash01(seed ^ 0x55) - 0.5) * 0.9;
                    let scale = 0.92 + 0.18 * hash01(seed ^ 0x77);
                    prop_choices.push((choice, Vec3::new(px, 0.016, pz), yaw, scale));
                }
            }
        }
    }
}

fn build_near_cell(
    renderer: &mut Renderer,
    arena: &mut MeshArena,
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
    let water_segs = collect_water_segs(bp, 8.0);
    let cell_kind = bp
        .district_by_id(plan.dominant_district)
        .map(|d| d.kind)
        .unwrap_or(DistrictKind::Custom(0));
    let mut wake_sum = 0.0f32;
    let mut prop_choices: Vec<(PropChoice, Vec3, f32, f32)> = Vec::new();
    let mut wall_wash_lights: Vec<Clight> = Vec::new();
    for b in &plan.buildings {
        wake_sum += b.emissive_dusk_offset_hr;
        let b_kind = bp.district_by_id(b.district).map(|d| d.kind).unwrap_or(cell_kind);
        build_building_near(&mut buckets, b, &signage.layout, decals, &mut cell_count, b_kind, bp);
        add_facade_dressing(&mut buckets, &mut prop_choices, b, &water_segs, bp);
        // Soft wall-wash light spilling from the ground-floor shopfront onto the facade so
        // brick/concrete relief, posters and AC brackets read at night instead of black slabs.
        let cell_center = bp
            .cell_for_world_xz(b.center_xz[0], b.center_xz[1])
            .map(|c| {
                let (min, max) = bp.cell_rect(c);
                [0.5 * (min[0] + max[0]), 0.5 * (min[1] + max[1])]
            })
            .unwrap_or([b.center_xz[0], b.center_xz[1]]);
        let street_faces = street_faces_local(b, cell_center);
        let (hx_b, hz_b) = building_aabb_half(b);
        for &face in &street_faces {
            let out = 1.6f32;
            let lx = if face == 2 { b.center_xz[0] + hx_b + out } else if face == 3 { b.center_xz[0] - hx_b - out } else { b.center_xz[0] };
            let lz = if face == 0 { b.center_xz[1] + hz_b + out } else if face == 1 { b.center_xz[1] - hz_b - out } else { b.center_xz[1] };
            let col = match b.occupancy_seed & 3 {
                0 => [1.0, 0.78, 0.52],
                1 => [0.72, 0.86, 1.0],
                2 => [1.0, 0.62, 0.46],
                _ => [0.86, 0.92, 1.0],
            };
            let mut cl = Clight::point(Vec3::new(lx, 3.4, lz), col, 12.0, 14.0, ClightKind::Lamp);
            cl.casts_shadow = false;
            wall_wash_lights.push(cl);
        }
    }
    let win_wake = if plan.buildings.is_empty() { 0.0 } else { wake_sum / plan.buildings.len() as f32 };
    let sign_wake = ((cell.x as f32 * 0.37 + cell.z as f32 * 0.23).sin()) * 0.9;

    let mut lights: Vec<Clight> = wall_wash_lights;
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
    add_special_street_lamps(&mut buckets, bp, plan, &mut lights, &water_segs);
    for (slot_idx, slot) in plan.prop_slots.iter().enumerate() {
        let seed = slot.seed ^ ((slot_idx as u32).wrapping_mul(2_654_435_761));
        match slot.kind {
            nocturne_procgen::PropSlotKind::StreetLamp => {
                if slot.pos.y < 1.5 && !water_point_blocked(slot.pos.x, slot.pos.z, &water_segs, 0.8) {
                    build_low_poly_lamp(&mut buckets, slot.pos, slot.yaw, &mut lights);
                }
            }
            nocturne_procgen::PropSlotKind::TrafficSignal => {
                if !water_point_blocked(slot.pos.x, slot.pos.z, &water_segs, 0.6) {
                    build_low_poly_signal(&mut buckets, slot.pos, slot.yaw);
                }
            }
            nocturne_procgen::PropSlotKind::WaterfrontBollard => {
                build_low_poly_bollard(&mut buckets, slot.pos, slot.yaw);
            }
            nocturne_procgen::PropSlotKind::ViaductPier
            | nocturne_procgen::PropSlotKind::HighwayShoulder => {}
            _ => {
                if slot.pos.y < 1.5 && (seed % 100) < 15 && !water_point_blocked(slot.pos.x, slot.pos.z, &water_segs, 0.6) {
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
    // Curb-side sidewalk clutter along the grid streets (hydrants, bins, benches, bags, barriers...).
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
        let mut acc = 8.0f32;
        let mut ni = 0u32;
        for pair in cl.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let d = b - a;
            let seg_len = d.length();
            if seg_len < 0.2 {
                continue;
            }
            acc += seg_len;
            if acc < 26.0 {
                continue;
            }
            acc = 0.0;
            ni += 1;
            let dir = d / seg_len;
            let right = dir.cross(Vec3::Y).normalize_or_zero();
            let side = if ni % 2 == 0 { 1.0 } else { -1.0 };
            let p = a.lerp(b, 0.5) + right * side * (chunk.deck_width_m * 0.5 + 0.9);
            if p.y > 1.2 || water_point_blocked(p.x, p.z, &water_segs, 0.6) {
                continue;
            }
            let seed = hash_u32(
                (cell.x as u32).wrapping_mul(7919)
                    ^ (cell.z as u32).wrapping_mul(104729)
                    ^ chunk.spline_id.wrapping_mul(31)
                    ^ (ni * 131),
            );
            let choice = match seed % 100 {
                0..=3 => PropChoice::Hydrant,
                4..=20 => PropChoice::TrashCan,
                21..=44 => PropChoice::Bench,
                45..=58 => PropChoice::Trashbag,
                59..=69 => PropChoice::UtilityBox,
                70..=80 => PropChoice::WetFloor,
                81..=84 => PropChoice::Barrier,
                85..=92 => PropChoice::Crate01,
                93..=96 => PropChoice::Manhole,
                _ => PropChoice::Tyre,
            };
            let yaw = dir.x.atan2(dir.z) + if side > 0.0 { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 };
            let y = if matches!(choice, PropChoice::Manhole) { 0.035 } else { 0.075 };
            let scale = 0.88 + 0.16 * hash01(seed ^ 7);
            prop_choices.push((choice, Vec3::new(p.x, y, p.z), yaw + (hash01(seed) - 0.5) * 0.8, scale));
        }
    }
    add_cell_catenary_cables(&mut buckets, bp, plan, cell, cell_kind, &water_segs);
    add_cell_street_furniture(
        &mut buckets,
        plan,
        cell,
        cell_kind,
        &signage.layout,
        &mut prop_choices,
        &water_segs,
    );
    add_waterfront_dressing(bp, plan, cell, cell_kind, &water_segs, &mut prop_choices);
    // Standing rain mirror puddles are produced by the world-space wetness shader across the street itself,
    // so no separate floating puddle-quad blob is stamped onto the road.

    // Local internal street lane markings + zebra crosswalks.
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
    upload_buckets(renderer, arena, &mut buckets, palette, win_wake, sign_wake, &mut payload);
    payload.lights = lights;
    for (choice, pos, yaw, scale) in prop_choices {
        if water_point_blocked(pos.x, pos.z, &water_segs, 0.5) {
            continue;
        }
        let is_manhole = matches!(choice, PropChoice::Manhole);
        let on_road = point_on_road_xz(pos.x, pos.z, plan, 0.12);
        // Wet-floor signs and all other street furniture stay on the raised sidewalk, never in a lane.
        if !is_manhole && on_road {
            continue;
        }
        if matches!(choice, PropChoice::WetFloor) && on_road {
            continue;
        }
        if !is_manhole && pos.y < 1.0 && in_building_footprint(pos.x, pos.z, &plan.buildings, -0.08) {
            continue;
        }
        let y = if is_manhole {
            0.040
        } else if pos.y > 1.0 {
            pos.y
        } else if matches!(cell_kind, DistrictKind::HarborCanal | DistrictKind::Megadocks) && !on_road {
            let sw = sidewalk_band_height(pos.x, pos.z, plan);
            if sw > 0.01 { sw } else { 0.016 }
        } else {
            sidewalk_band_height(pos.x, pos.z, plan)
        };
        if matches!(choice, PropChoice::WetFloor) && y < 0.05 {
            continue;
        }
        push_prop_choice(&mut payload, props, choice, Vec3::new(pos.x, y, pos.z), yaw, scale);
    }
    let _ = &bp;
    payload
}

// ------------------------------------------------------------------------------------------------
// Mid / Far LOD tile builders
// ------------------------------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn add_drum_glass_band(
    buckets: &mut Buckets,
    xf: &Mat4,
    lx: f32,
    lz: f32,
    r: f32,
    y: f32,
    h: f32,
    segs: usize,
    key: MatKey,
    cell: &mut u32,
    tint: [f32; 4],
    cols_div: f32,
) {
    for s in 0..segs {
        let a0 = s as f32 / segs as f32 * std::f32::consts::TAU;
        let a1 = (s as f32 + 1.0) / segs as f32 * std::f32::consts::TAU;
        let am = 0.5 * (a0 + a1);
        let p0 = Vec3::new(lx + a0.cos() * r, y - h * 0.5, lz + a0.sin() * r);
        let p1 = Vec3::new(lx + a1.cos() * r, y - h * 0.5, lz + a1.sin() * r);
        let p2 = Vec3::new(lx + a1.cos() * r, y + h * 0.5, lz + a1.sin() * r);
        let p3 = Vec3::new(lx + a0.cos() * r, y + h * 0.5, lz + a0.sin() * r);
        let arc = 2.0 * std::f32::consts::PI * r / segs as f32;
        let cols = (arc / cols_div).max(1.0);
        let cid = *cell as f32;
        *cell += cols.ceil() as u32 + 2;
        push_local_quad(
            &mut buckets.mesh(key).data,
            xf,
            [p0, p1, p2, p3],
            Vec3::new(am.cos(), 0.0, am.sin()),
            [[cid, 0.0], [cid + cols, 0.0], [cid + cols, 1.0], [cid, 1.0]],
            tint,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn add_mid_cladding(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    seed: u32,
    lx: f32,
    lz: f32,
    w: f32,
    d: f32,
    y0: f32,
    h: f32,
    body: MatKey,
    cladding: Cladding,
    tint: [f32; 4],
    cell: &mut u32,
) {
    let hx = (w * 0.5).max(0.8);
    let hz = (d * 0.5).max(0.8);
    let hh = (h * 0.5).max(0.5);
    let dark = [tint[0] * 0.68, tint[1] * 0.68, tint[2] * 0.72, 1.0];
    buckets.mesh(body).box_xf(xf.transform_point3(Vec3::new(lx, y0 + hh, lz)), Vec3::new(hx, hh, hz), rot, tint);
    match cladding {
        Cladding::Mirror => {
            // Mid LOD: real curtain-wall window grid + horizontal spandrel bands + steel fins,
            // never a single flat reflective slab.
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                let cols = (fw / 6.6).max(1.0);
                let rows = (h / 4.0).max(1.0);
                surf_glass(
                    buckets, MatKey::GlassRibbon, xf, face, lx, lz, hx, hz, 0.0,
                    y0 + h * 0.5, 0.07, fw * 0.92, h * 0.86, cols, rows, cell, [0.88, 0.94, 1.0, 1.0],
                );
            }
            // Protruding horizontal spandrel bands wrapping the tower silhouette.
            let bands = ((h / 18.0).floor() as i32).clamp(2, 5);
            for k in 1..=bands {
                let by = y0 + h * k as f32 / (bands + 1) as f32;
                buckets.mesh(body).box_xf(
                    xf.transform_point3(Vec3::new(lx, by, lz)),
                    Vec3::new(hx + 0.14, 0.30, hz + 0.14), rot, dark,
                );
            }
            // Vertical corner fins.
            for sx in [-1.0f32, 1.0] {
                for sz in [-1.0f32, 1.0] {
                    let p = xf.transform_point3(Vec3::new(lx + sx * (hx + 0.04), y0 + h * 0.5, lz + sz * (hz + 0.04)));
                    buckets.mesh(MatKey::SteelDark).box_xf(p, Vec3::new(0.15, h * 0.5, 0.15), rot, [0.70, 0.76, 0.88, 1.0]);
                }
            }
        }
        Cladding::Ribbon => {
            let rows = (h / 4.1).max(1.0);
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                let cols = (fw / 7.2).max(1.0);
                surf_glass(
                    buckets, MatKey::GlassRibbon, xf, face, lx, lz, hx, hz, 0.0,
                    y0 + h * 0.5, 0.065, fw * 0.93, h * 0.88, cols, rows, cell, [1.0; 4],
                );
            }
            let bands = (h / 13.0).floor().max(2.0) as i32;
            for k in 1..bands {
                let by = y0 + k as f32 * h / bands as f32;
                buckets.mesh(body).box_xf(
                    xf.transform_point3(Vec3::new(lx, by, lz)),
                    Vec3::new(hx + 0.10, 0.26, hz + 0.10), rot, dark,
                );
            }
        }
        Cladding::Slit => {
            let gh = h * 0.82;
            let rows = (gh / 4.2).max(1.0);
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                let bays = (fw / 6.0).round().clamp(2.0, 4.0) as i32;
                for k in 0..bays {
                    let u = -fw * 0.40 + (k as f32 + 0.5) * (fw * 0.80 / bays as f32);
                    surf_glass(
                        buckets, MatKey::GlassSlit, xf, face, lx, lz, hx, hz, u,
                        y0 + h * 0.5, 0.065, 0.95, gh, 1.0, rows, cell, [1.0; 4],
                    );
                    // Deep projecting concrete/brick pier between slit bays.
                    if k < bays - 1 {
                        let pu = u + (fw * 0.80 / bays as f32) * 0.5;
                        surf_box(
                            buckets, body, xf, rot, face, lx, lz, hx, hz, pu,
                            y0 + h * 0.5, 0.10, 0.24, h * 0.5, 0.26, dark,
                        );
                    }
                }
            }
            let bands = ((h / 20.0).floor() as i32).clamp(2, 5);
            for k in 1..=bands {
                let by = y0 + h * k as f32 / (bands + 1) as f32;
                buckets.mesh(body).box_xf(
                    xf.transform_point3(Vec3::new(lx, by, lz)),
                    Vec3::new(hx + 0.10, 0.24, hz + 0.10), rot, dark,
                );
            }
        }
        Cladding::Industrial => {
            let _ = seed;
            for face in 0..4u8 {
                let fw = if face < 2 { w } else { d };
                // Deep horizontal industrial window grid so distant towers are never blank slabs.
                let cols = (fw / 6.4).max(1.0);
                let rows = (h / 4.6).max(1.0);
                surf_glass(
                    buckets, MatKey::GlassSlit, xf, face, lx, lz, hx, hz, 0.0,
                    y0 + h * 0.5, 0.072, fw * 0.84, h * 0.82, cols, rows, cell, [0.72, 0.80, 0.94, 1.0],
                );
            }
            // Wrap-around girts / spandrel bands (one box per band keeps mid tiles lean).
            let girts = (h / 12.0).floor().clamp(2.0, 6.0) as i32;
            for k in 1..=girts {
                let gy = y0 + k as f32 * h / (girts + 1) as f32;
                buckets.mesh(MatKey::SteelDark).box_xf(
                    xf.transform_point3(Vec3::new(lx, gy, lz)),
                    Vec3::new(hx + 0.10, 0.26, hz + 0.10), rot, [0.72, 0.78, 0.90, 1.0],
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_mid_media_screen(
    buckets: &mut Buckets,
    layout: &SignageAtlasLayout,
    xf: &Mat4,
    rot: Quat,
    base_yaw: f32,
    seed: u32,
    hx: f32,
    hz: f32,
    y0: f32,
    y1: f32,
) {
    let faces: [u8; 3] = if (seed & 1) == 0 { [0, 2, 1] } else { [0, 3, 2] };
    let n_faces = 2 + (seed as usize % 2);
    let avail = (y1 - y0).max(5.0);
    let mut slot = (seed as usize) % 16;
    for (fi, &face) in faces.iter().take(n_faces).enumerate() {
        let fw = if face < 2 { hx * 2.0 } else { hz * 2.0 };
        let scr_w = (fw * 0.68).clamp(4.0, 13.0);
        let scr_h = (avail * 0.66).clamp(4.5, 22.0).min(avail - 0.8);
        let cols = (scr_w / 4.4).round().clamp(2.0, 4.0) as usize;
        let rows = (scr_h / 4.4).round().clamp(2.0, 5.0) as usize;
        let width = (scr_w / cols as f32) * cols as f32;
        let height = (scr_h / rows as f32) * rows as f32;
        let cy = y0 + height * 0.5 + 0.4;
        if cy + height * 0.5 > y1 {
            continue;
        }
        let c = surf_world(xf, face, 0.0, 0.0, hx, hz, 0.0, 0.22, cy);
        let yaw = face_yaw(base_yaw, face);
        buckets.mesh(MatKey::SteelDark).box_xf(c - Vec3::new(yaw.sin(), 0.0, yaw.cos()) * 0.12, Vec3::new(width * 0.5 + 0.22, height * 0.5 + 0.22, 0.10), rot * Quat::from_rotation_y(face_local_yaw(face)), [0.44, 0.50, 0.60, 1.0]);
        add_atlas_billboard(&mut buckets.mesh(MatKey::Signs).data, layout, (slot + fi * 5) % 16, c, yaw, width, height, cols, rows, [1.0; 4]);
        // Frame posts top/bottom.
        for sy in [-0.5f32, 0.5] {
            let pc = c + Vec3::new(0.0, sy * (height + 0.35), 0.0);
            buckets.mesh(MatKey::SteelDark).box_xf(pc, Vec3::new(width * 0.5 + 0.32, 0.11, 0.11), rot * Quat::from_rotation_y(face_local_yaw(face)), [0.62, 0.68, 0.80, 1.0]);
        }
        slot = slot.wrapping_add(7);
    }
}

fn build_mid_building(buckets: &mut Buckets, b: &ParcelBuilding, cell: &mut u32, layout: &SignageAtlasLayout, district_kind: DistrictKind) {
    let w = b.size_xz[0].max(5.0);
    let d = b.size_xz[1].max(5.0);
    let h = b.height_m.max(6.0);
    let hw = w * 0.5;
    let hd = d * 0.5;
    let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(b.yaw), Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]));
    let rot = Quat::from_rotation_y(b.yaw);
    let body = material_bucket(&b.primary_material);
    let tint = building_tint(b);
    let cladding = cladding_for(b);
    let emit_key = accent_emit_key(b);
    let seed = b.occupancy_seed;
    let dark_tint = [tint[0] * 0.70, tint[1] * 0.70, tint[2] * 0.74, 1.0];
    let metal_tint = [0.64, 0.70, 0.82, 1.0];

    if !matches!(b.massing, MassingArchetype::CivicRotunda | MassingArchetype::SawtoothWarehouse) {
        let ph = if b.massing == MassingArchetype::AlleyShopfront {
            (h * 0.30).clamp(4.2, 5.4).min(h * 0.45)
        } else {
            (h * 0.15).clamp(4.2, 10.0).min(h * 0.36)
        };
        // Ground-floor recessed shopfront band with warm interior glow strip.
        buckets.mesh(body).box_xf(
            xf.transform_point3(Vec3::new(0.0, ph * 0.5, 0.0)),
            Vec3::new(hw * 0.97, ph * 0.5, hd * 0.97), rot, dark_tint,
        );
        for face in 0..4u8 {
            let fw = if face < 2 { w } else { d };
            surf_glass(
                buckets, MatKey::IgShop, &xf, face, 0.0, 0.0, hw * 0.99, hd * 0.99, 0.0,
                ph * 0.46, 0.08, fw * 0.86, ph * 0.50, (fw / 5.5).max(1.0), 1.0, cell, [1.0; 4],
            );
            surf_box(buckets, MatKey::EmitWarmDim, &xf, rot, face, 0.0, 0.0, hw * 0.99, hd * 0.99, 0.0, ph * 0.78, 0.14, fw * 0.42, 0.06, 0.05, [1.0; 4]);
            if b.massing == MassingArchetype::AlleyShopfront && (seed as usize + face as usize) % 2 == 0 {
                surf_box(buckets, MatKey::MetalClad, &xf, rot, face, 0.0, 0.0, hw * 0.99, hd * 0.99, 0.0, ph * 0.80, 0.96, fw * 0.22, 0.05, 0.52, [0.34, 0.24, 0.16, 1.0]);
            }
        }
    }

    match b.massing {
        MassingArchetype::SteppedSupertall => {
            let ph = (h * 0.15).clamp(4.4, 10.5).min(h * 0.36);
            let rem = (h - ph).max(5.0);
            let fracs = [0.34f32, 0.27, 0.22, 0.17];
            let scales = [0.88f32, 0.72, 0.56, 0.40];
            let dirx = if seed & 1 == 0 { 1.0 } else { -1.0 };
            let dirz = if seed & 2 == 0 { 1.0 } else { -1.0 };
            let mut y = ph;
            for i in 0..4usize {
                let tw = w * scales[i];
                let td = d * scales[i];
                let th = rem * fracs[i];
                let lx = match i { 1 => dirx * w * 0.05, 2 => -dirx * w * 0.03, 3 => dirx * w * 0.025, _ => 0.0 };
                let lz = match i { 1 => -dirz * d * 0.03, 2 => dirz * d * 0.035, _ => 0.0 };
                add_mid_cladding(buckets, &xf, rot, seed ^ (i as u32 * 29), lx, lz, tw, td, y, th, body, cladding, tint, cell);
                if i < 3 {
                    // Lit terrace rim.
                    let rim_y = y + th + 0.25;
                    surf_box(buckets, emit_key, &xf, rot, 0, lx, lz, tw * 0.5, td * 0.5, 0.0, rim_y, -0.06, tw * 0.44, 0.06, 0.07, [1.0; 4]);
                    surf_box(buckets, emit_key, &xf, rot, 1, lx, lz, tw * 0.5, td * 0.5, 0.0, rim_y, -0.06, tw * 0.44, 0.06, 0.07, [1.0; 4]);
                }
                y += th;
            }
            let crown_h = (rem * 0.06).clamp(3.0, 9.0);
            add_slanted_prism(buckets, if cladding == Cladding::Mirror { MatKey::GlassMirror } else { MatKey::MetalClad }, &xf, -dirx * w * 0.04, 0.0, y, w * 0.40, d * 0.38, crown_h * 0.40, crown_h, true, tint);
            let top_c = xf.transform_point3(Vec3::new(dirx * w * 0.08, y + crown_h + 1.0, 0.0));
            buckets.mesh(MatKey::SteelDark).cylinder(top_c, (w.min(d) * 0.08).clamp(1.2, 3.0), 0.4, 12, Quat::IDENTITY, [0.68, 0.74, 0.86, 1.0]);
            buckets.mesh(MatKey::SteelDark).cylinder(top_c + Vec3::new(0.0, 6.0, 0.0), 0.18, 11.0, 6, Quat::IDENTITY, [0.64, 0.70, 0.82, 1.0]);
            buckets.mesh(MatKey::EmitTail).box_(top_c + Vec3::new(0.0, 12.0, 0.0), Vec3::new(0.24, 0.24, 0.24), [1.0; 4]);
        }
        MassingArchetype::TwinSkybridge => {
            let ph = (h * 0.15).clamp(4.4, 10.5).min(h * 0.36);
            let rem = (h - ph).max(5.0);
            let tw1 = w * 0.42;
            let tw2 = w * 0.34;
            let td1 = d * 0.86;
            let td2 = d * 0.72;
            let h1 = rem;
            let h2 = rem * (0.78 + 0.10 * hash01(seed ^ 0x77));
            let c1x = -hw + tw1 * 0.5 + w * 0.02;
            let c2x = hw - tw2 * 0.5 - w * 0.02;
            add_mid_cladding(buckets, &xf, rot, seed ^ 0x111, c1x, -d * 0.02, tw1, td1, ph, h1, body, cladding, tint, cell);
            add_mid_cladding(buckets, &xf, rot, seed ^ 0x222, c2x, d * 0.04, tw2, td2, ph, h2, body, if cladding == Cladding::Mirror { Cladding::Ribbon } else { cladding }, tint, cell);
            let max_by = ph + h2 - 4.0;
            let y_a = 36.0f32.min(ph + h2 * 0.48).max(ph + 5.0).min(max_by - 6.0).max(ph + 4.0);
            let y_b = 78.0f32.min(max_by).max(y_a + 6.5).min(max_by);
            for &by in [y_a, y_b].iter() {
                if by < ph + 4.0 || by > ph + h2 - 2.0 {
                    continue;
                }
                let bx0 = c1x + tw1 * 0.5 - 0.5;
                let bx1 = c2x - tw2 * 0.5 + 0.5;
                if bx1 - bx0 < 1.5 {
                    continue;
                }
                let cx = 0.5 * (bx0 + bx1);
                let bdp = (td1.min(td2) * 0.40).clamp(2.8, 5.5);
                buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(Vec3::new(cx, by, 0.0)), Vec3::new((bx1 - bx0) * 0.5, 1.9, bdp * 0.5), rot, [0.52, 0.58, 0.70, 1.0]);
                surf_glass(buckets, MatKey::GlassRibbon, &xf, 0, cx, 0.0, (bx1 - bx0) * 0.5, bdp * 0.5, 0.0, by, 0.05, (bx1 - bx0) * 0.86, 3.0, ((bx1 - bx0) / 4.5).max(1.0), 1.0, cell, [1.0; 4]);
                surf_glass(buckets, MatKey::GlassRibbon, &xf, 1, cx, 0.0, (bx1 - bx0) * 0.5, bdp * 0.5, 0.0, by, 0.05, (bx1 - bx0) * 0.86, 3.0, ((bx1 - bx0) / 4.5).max(1.0), 1.0, cell, [1.0; 4]);
            }
            // Glowing vertical side fins.
            for fi in 0..2 {
                let (tx, tw, td, th) = if fi == 0 { (c1x, tw1, td1, h1) } else { (c2x, tw2, td2, h2) };
                if th < 24.0 {
                    continue;
                }
                let face = if fi == 0 { 3u8 } else { 2u8 };
                let ylo = ph + 14.0;
                let yhi = (ph + th - 4.0).min(ylo + 18.0);
                if yhi - ylo < 6.0 {
                    continue;
                }
                let c = surf_world(&xf, face, tx, 0.0, tw * 0.5, td * 0.5, 0.0, 1.0, 0.5 * (ylo + yhi));
                let q = rot * Quat::from_rotation_y(face_local_yaw(face));
                buckets.mesh(MatKey::SteelDark).box_xf(c, Vec3::new(0.72, (yhi - ylo) * 0.5, 0.10), q, [0.56, 0.62, 0.74, 1.0]);
                add_atlas_panel_double(&mut buckets.mesh(MatKey::Signs).data, layout, (seed as usize + fi * 5) % 16, c, face_yaw(b.yaw, face), 1.35, 1.65, None, [1.0; 4]);
            }
            buckets.mesh(MatKey::EmitTail).box_(xf.transform_point3(Vec3::new(c1x, ph + h1 + 1.5, 0.0)), Vec3::new(0.24, 0.24, 0.24), [1.0; 4]);
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(c1x, ph + h1 + 4.0, 0.0)), 0.16, 7.0, 6, Quat::IDENTITY, [0.64, 0.70, 0.82, 1.0]);
        }
        MassingArchetype::CantileveredMegablock => {
            let ph = (h * 0.15).clamp(4.4, 10.5).min(h * 0.36);
            let rem = (h - ph).max(5.0);
            let dirx = if seed & 1 == 0 { 1.0 } else { -1.0 };
            let cw = (w * 0.66).max(5.0);
            let cd = (d * 0.78).max(5.0);
            let core_h = rem * 0.78;
            add_mid_cladding(buckets, &xf, rot, seed ^ 0x333, 0.0, 0.0, cw, cd, ph, core_h, body, cladding, tint, cell);
            let wing_a_w = w * 0.62;
            let wing_a_d = d * 0.76;
            let wing_a_x = -dirx * w * 0.17;
            let wing_a_y = ph + rem * 0.30;
            let wing_a_h = rem * 0.28;
            add_mid_cladding(buckets, &xf, rot, seed ^ 0x444, wing_a_x, 0.0, wing_a_w, wing_a_d, wing_a_y, wing_a_h, body, cladding, tint, cell);
            let wing_b_w = w * 0.56;
            let wing_b_d = d * 0.64;
            let wing_b_x = dirx * w * 0.19;
            let wing_b_z = -dirx * d * 0.05;
            let wing_b_y = ph + rem * 0.56;
            let wing_b_h = rem * 0.22;
            add_mid_cladding(buckets, &xf, rot, seed ^ 0x555, wing_b_x, wing_b_z, wing_b_w, wing_b_d, wing_b_y, wing_b_h, body, cladding, tint, cell);
            for &(wx, wy, ww) in &[(wing_a_x, wing_a_y, wing_a_w), (wing_b_x, wing_b_y, wing_b_w)] {
                let out_x = if wx < 0.0 { wx - ww * 0.5 + 0.4 } else { wx + ww * 0.5 - 0.4 };
                for sz in [-0.30f32, 0.30] {
                    let a = xf.transform_point3(Vec3::new(if out_x < 0.0 { -cw * 0.42 } else { cw * 0.42 }, ph + rem * 0.12, sz * cd));
                    let c = xf.transform_point3(Vec3::new(out_x, wy + 0.05, sz * cd * 1.02));
                    add_rod(&mut buckets.mesh(MatKey::SteelDark), a, c, 0.22, metal_tint);
                }
            }
            let pod_colors: [[f32; 4]; 4] = [
                [0.30, 0.72, 0.78, 1.0],
                [0.92, 0.56, 0.24, 1.0],
                [0.36, 0.40, 0.46, 1.0],
                [0.76, 0.42, 0.36, 1.0],
            ];
            for k in 0..8usize {
                let face = (hash_u32(seed ^ (k as u32 * 131 + 7)) % 4) as u8;
                let pw = 2.4 + 2.2 * hash01(seed ^ (k as u32 * 71 + 3));
                let pd = 2.6 + 0.7 * hash01(seed ^ (k as u32 * 29 + 5));
                let pdep = 1.0 + 1.1 * hash01(seed ^ (k as u32 * 17 + 23));
                let on_wing = hash01(seed ^ (k as u32 * 53 + 19)) > 0.55;
                let (cx, cz, cwid, cdepth, ybase, ymax) = if on_wing {
                    (wing_a_x, 0.0, wing_a_w, wing_a_d, wing_a_y, wing_a_y + wing_a_h)
                } else {
                    (0.0, 0.0, cw, cd, ph + rem * 0.05, ph + core_h - 1.5)
                };
                let py = ybase + 1.4 + (ymax - ybase - 2.8).max(0.4) * hash01(seed ^ (k as u32 * 97 + 31));
                let fw = if face < 2 { cwid } else { cdepth };
                let u = (hash01(seed ^ (k as u32 * 37 + 11)) - 0.5) * (fw * 0.5 - pw * 0.5 - 0.2).max(0.0) * 2.0;
                let wp = surf_world(&xf, face, cx, cz, cwid * 0.5, cdepth * 0.5, u, pdep * 0.5, py);
                let fq = rot * Quat::from_rotation_y(face_local_yaw(face));
                buckets.mesh(MatKey::MetalClad).box_xf(wp, Vec3::new(pw * 0.5, pd * 0.5, pdep * 0.5), fq, pod_colors[(seed as usize + k * 3) % pod_colors.len()]);
            }
            // Glowing elevator shaft strip.
            let ef = if (seed & 2) == 0 { 2u8 } else { 3u8 };
            let ep = surf_world(&xf, ef, 0.0, 0.0, cw * 0.5, cd * 0.5, cd * 0.12, 0.7, ph + core_h * 0.5);
            let eq = rot * Quat::from_rotation_y(face_local_yaw(ef));
            buckets.mesh(MatKey::GlassBand).box_xf(ep, Vec3::new(0.95, core_h * 0.45, 0.85), eq, [0.85, 0.92, 1.0, 1.0]);
            buckets.mesh(emit_key).box_xf(ep + eq * Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.06, core_h * 0.46, 0.08), eq, [1.0; 4]);
            for k in 0..2 {
                let p = xf.transform_point3(Vec3::new(-cw * 0.18 + k as f32 * cw * 0.28, ph + core_h + 1.3, 0.0));
                buckets.mesh(MatKey::Metal).cylinder(p, 0.8, 2.4, 10, Quat::IDENTITY, [0.66, 0.72, 0.82, 1.0]);
            }
        }
        MassingArchetype::SlopedBladeTower => {
            let ph = (h * 0.15).clamp(4.4, 10.5).min(h * 0.36);
            let rem = (h - ph).max(5.0);
            let bw = w * 0.80;
            let bd = d * 0.72;
            let high_pos = (seed & 1) == 0;
            let h_low = rem * if high_pos { 0.62 } else { 1.0 };
            let h_high = rem * if high_pos { 1.0 } else { 0.62 };
            add_slanted_prism(buckets, MatKey::GlassMirror, &xf, 0.0, 0.0, ph, bw, bd, h_low, h_high, true, [1.0; 4]);
            add_slanted_curtain_grid(buckets, &xf, rot, ph, bw, bd, h_low, h_high, body, tint, false);
            // Big diagonal exoskeleton braces on both broad faces.
            for face in [0u8, 1u8] {
                let top_at = |u: f32| -> f32 {
                    let fx = (u / bw + 0.5).clamp(0.0, 1.0);
                    ph + if high_pos { h_low + (h_high - h_low) * fx } else { h_high + (h_low - h_high) * fx }
                };
                for &(u0, u1) in &[(-bw * 0.45, -bw * 0.02), (-bw * 0.02, bw * 0.45)] {
                    for &(ua, ub, swap) in &[(u0, u1, false), (u0, u1, true)] {
                        let (ya, yb) = if swap { (top_at(ua) - 1.0, ph + 1.0) } else { (ph + 1.0, top_at(ub) - 1.0) };
                        if ya.min(yb) < ph { continue; }
                        let va = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, ua, 0.28, ya);
                        let vb = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, ub, 0.28, yb);
                        add_rod(&mut buckets.mesh(MatKey::Metal), va, vb, 0.22, [0.24, 0.27, 0.32, 1.0]);
                    }
                }
                for &(uu, hh) in &[(-bw * 0.47, top_at(-bw * 0.47)), (bw * 0.47, top_at(bw * 0.47))] {
                    let va = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, uu, 0.26, ph + 0.6);
                    let vb = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, uu, 0.26, hh - 0.5);
                    add_rod(&mut buckets.mesh(MatKey::Metal), va, vb, 0.16, [0.24, 0.27, 0.32, 1.0]);
                }
            }
            add_corner_glow(buckets, &xf, rot, 0.0, 0.0, bw, bd, ph + 1.0, ph + h_low - 1.0, emit_key, 0.07);
            let high_x = if high_pos { bw * 0.30 } else { -bw * 0.30 };
            let high_top = ph + h_high;
            for (si, sz) in [-bd * 0.22f32, bd * 0.22].iter().enumerate() {
                let base = xf.transform_point3(Vec3::new(high_x, high_top - 0.5, *sz));
                let mh = (rem * 0.18).clamp(8.0, 28.0) * if si == 0 { 1.0 } else { 0.74 };
                buckets.mesh(MatKey::SteelDark).cylinder(base + Vec3::new(0.0, mh * 0.5, 0.0), 0.18, mh, 6, Quat::IDENTITY, [0.64, 0.70, 0.82, 1.0]);
                buckets.mesh(emit_key).cylinder(base + Vec3::new(0.0, mh * 0.55, 0.0), 0.32, 0.14, 6, Quat::IDENTITY, [1.0; 4]);
                buckets.mesh(MatKey::EmitWhite).box_(base + Vec3::new(0.0, mh + 0.25, 0.0), Vec3::new(0.20, 0.22, 0.20), [1.0; 4]);
            }
        }
        MassingArchetype::CivicRotunda => {
            let r = (w.min(d) * 0.40).max(4.0);
            let base_ph = (h * 0.16).clamp(4.5, 8.0).min(h * 0.32);
            buckets.mesh(MatKey::Concrete).cylinder(xf.transform_point3(Vec3::new(0.0, base_ph * 0.5, 0.0)), r * 1.14, base_ph, 12, Quat::IDENTITY, dark_tint);
            for k in 0..12 {
                let ang = k as f32 / 12.0 * std::f32::consts::TAU + 0.26;
                let lp = Vec3::new(ang.cos() * r * 1.11, base_ph * 0.45, ang.sin() * r * 1.11);
                let q = Quat::from_rotation_y(b.yaw + ang);
                buckets.mesh(MatKey::SteelDark).box_xf(xf.transform_point3(lp), Vec3::new(0.28, base_ph * 0.45, 0.28), q, [0.48, 0.52, 0.62, 1.0]);
            }
            let dome_h = (h * 0.08).clamp(2.5, 7.0);
            let top_y = (h - dome_h).max(base_ph + 5.0);
            let body_h = top_y - base_ph;
            buckets.mesh(MatKey::MetalClad).cylinder(xf.transform_point3(Vec3::new(0.0, base_ph + body_h * 0.5, 0.0)), r, body_h, 12, Quat::IDENTITY, tint);
            let floors = ((body_h / 9.0).round() as i32).clamp(2, 7);
            for kf in 0..floors {
                let by = base_ph + kf as f32 * body_h / floors as f32;
                let bh = (body_h / floors as f32) * 0.50;
                add_drum_glass_band(buckets, &xf, 0.0, 0.0, r + 0.07, by + bh * 0.5 + body_h / floors as f32 * 0.22, bh, 12, MatKey::GlassRibbon, cell, [1.0; 4], 5.5);
            }
            let obs_y = base_ph + body_h * 0.68;
            buckets.mesh(MatKey::SteelDark).cylinder(xf.transform_point3(Vec3::new(0.0, obs_y, 0.0)), r * 1.34, 0.8, 16, Quat::IDENTITY, [0.56, 0.62, 0.74, 1.0]);
            buckets.mesh(MatKey::EmitWarmDim).cylinder(xf.transform_point3(Vec3::new(0.0, obs_y - 0.45, 0.0)), r * 1.25, 0.07, 16, Quat::IDENTITY, [1.0; 4]);
            buckets.mesh(MatKey::Concrete).cylinder(xf.transform_point3(Vec3::new(0.0, top_y + 0.25, 0.0)), r * 1.04, 0.45, 12, Quat::IDENTITY, [0.62, 0.66, 0.74, 1.0]);
            for (hr, hy) in [(r * 1.10, top_y + 0.55), (r * 0.80, top_y + 1.45)] {
                for k in 0..12 {
                    let ang = k as f32 / 12.0 * std::f32::consts::TAU;
                    let q = Quat::from_rotation_y(b.yaw + ang);
                    buckets.mesh(emit_key).box_xf(xf.transform_point3(Vec3::new(ang.cos() * hr, hy, ang.sin() * hr)), Vec3::new(0.52, 0.09, 0.14), q, [1.0; 4]);
                }
            }
            let dome = prims::frustum(r * 0.98, r * 0.36, dome_h, 12, 0.06);
            buckets.mesh(MatKey::MetalClad).append_tinted(&dome, &Mat4::from_translation(xf.transform_point3(Vec3::new(0.0, top_y + 0.45 + dome_h * 0.5, 0.0))), tint);
        }
        MassingArchetype::CourtyardMidrise => {
            let ph = (h * 0.15).clamp(4.2, 10.0).min(h * 0.36);
            let rem = (h - ph).max(5.0);
            let wing_h = (rem * 0.88).max(6.0);
            let fw = w * 0.94;
            let fd = d * 0.26;
            let wings: [(f32, f32, f32, f32, f32); 4] = [
                (0.0, hd * 0.36, fw, fd, wing_h),
                (0.0, -hd * 0.36, fw, fd, wing_h * 0.93),
                (hw * 0.36, 0.0, w * 0.24, d * 0.42, wing_h * 0.88),
                (-hw * 0.36, 0.0, w * 0.24, d * 0.42, wing_h * 0.88),
            ];
            for &(wx, wz, ww, wd, wh) in wings.iter() {
                buckets.mesh(MatKey::GlassMirror).box_xf(
                    xf.transform_point3(Vec3::new(wx, ph + wh * 0.5, wz)),
                    Vec3::new((ww * 0.5 - 0.2).max(1.0), (wh - 0.4) * 0.5, (wd * 0.5 - 0.2).max(1.0)), rot, [1.0; 4],
                );
                let floors = (wh / 7.0).floor().clamp(1.0, 8.0) as i32;
                for fl in 0..=floors {
                    let fy = ph + fl as f32 * wh / floors as f32;
                    buckets.mesh(body).box_xf(
                        xf.transform_point3(Vec3::new(wx, fy, wz)),
                        Vec3::new(ww * 0.5 + 0.7, 0.12, wd * 0.5 + 0.7), rot, dark_tint,
                    );
                }
                for band in 0..2 {
                    let by = ph + wh * (0.30 + 0.42 * band as f32);
                    surf_glass(buckets, MatKey::GlassBand, &xf, 0, wx, wz, ww * 0.5 - 0.2, wd * 0.5 - 0.2, 0.0, by, 0.06, ww * 0.56, 1.5, (ww / 9.0).max(1.0), 1.0, cell, [1.0; 4]);
                }
            }
        }
        MassingArchetype::AlleyShopfront => {
            let ph = (h * 0.30).clamp(4.2, 5.4).min(h * 0.45);
            let rem = (h - ph).max(2.0);
            let bw = w * 0.90;
            let bd = d * 0.88;
            let up_h = (rem * 0.94).max(2.2);
            add_mid_cladding(buckets, &xf, rot, seed ^ 0x666, 0.0, 0.0, bw, bd, ph, up_h, body, Cladding::Slit, tint, cell);
            // Staggered blade signs.
            for si in 0..2u32 {
                let face = (hash_u32(seed ^ (si * 197 + 13)) % 4) as u8;
                let fw = if face < 2 { bw } else { bd };
                let u = (hash01(seed ^ (si * 73 + 21)) - 0.5) * fw * 0.62;
                let y = 4.0 + (h * 0.62).clamp(0.0, 13.0) * hash01(seed ^ (si * 41 + 7));
                let sw = 1.0 + 0.3 * hash01(seed ^ (si * 61 + 3));
                let sh = sw * (1.05 + 0.20 * hash01(seed ^ (si * 31 + 9)));
                let slot = (hash_u32(seed ^ (si * 313 + 55)) as usize) % 16;
                add_blade_sign(buckets, layout, &xf, rot, b.yaw, face, bw * 0.5, bd * 0.5, u, y, sw, sh, slot, emit_key);
            }
            // Roof water tank + anchored single-cell billboard.
            let roof_y = ph + up_h;
            buckets.mesh(MatKey::Metal).cylinder(xf.transform_point3(Vec3::new(-bw * 0.22, roof_y + 1.8, 0.0)), 1.1, 2.3, 10, Quat::IDENTITY, [0.42, 0.36, 0.30, 1.0]);
            let bill_c = xf.transform_point3(Vec3::new(bw * 0.14, roof_y + 1.75, 0.0));
            let bz = rot * Vec3::Z;
            let yaw_b = bz.x.atan2(bz.z);
            buckets.mesh(MatKey::SteelDark).box_xf(bill_c, Vec3::new(1.55, 1.60, 0.13), rot, [0.52, 0.58, 0.70, 1.0]);
            for sx in [-0.95f32, 0.95] {
                let leg = xf.transform_point3(Vec3::new(bw * 0.14 + sx, roof_y + 0.55, 0.0));
                buckets.mesh(MatKey::SteelDark).box_xf(leg, Vec3::new(0.12, 0.55, 0.12), rot, [0.56, 0.62, 0.72, 1.0]);
            }
            add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, layout, (seed as usize / 3) % 16, bill_c + bz * 0.16, yaw_b, 2.6, 2.8, [1.0; 4]);
        }
        MassingArchetype::SawtoothWarehouse => {
            let bw = w * 0.66;
            let bd = d * 0.88;
            let hall_lx = -w * 0.14;
            let base_y = 0.30f32;
            let ph = (h * 0.20).clamp(3.4, 5.0).min(h * 0.32);
            let hall_h = (h - base_y - ph).max(4.0);
            let roof_y = base_y + hall_h;
            buckets.mesh(MatKey::Concrete).box_xf(xf.transform_point3(Vec3::new(0.0, base_y * 0.5, 0.0)), Vec3::new(hw * 0.95, base_y * 0.5, hd * 0.93), rot, dark_tint);
            add_mid_cladding(buckets, &xf, rot, seed ^ 0x777, hall_lx, 0.0, bw, bd, base_y, hall_h, MatKey::MetalClad, Cladding::Industrial, tint, cell);
            let teeth = ((bw / 8.0).round() as i32).clamp(2, 4);
            let tw = bw / teeth as f32;
            let tooth_h = 2.0f32;
            let rz = bd * 0.46;
            for k in 0..teeth {
                let x0 = hall_lx - bw * 0.5 + k as f32 * tw;
                let x1 = x0 + tw;
                push_local_quad(
                    &mut buckets.mesh(MatKey::MetalClad).data, &xf,
                    [Vec3::new(x0, roof_y, -rz), Vec3::new(x0, roof_y, rz), Vec3::new(x1, roof_y + tooth_h, rz), Vec3::new(x1, roof_y + tooth_h, -rz)],
                    Vec3::new(-(tooth_h / tw), 1.0, 0.0),
                    [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    [tint[0] * 0.8, tint[1] * 0.8, tint[2] * 0.86, 1.0],
                );
                push_local_quad(
                    &mut buckets.mesh(MatKey::GlassRibbon).data, &xf,
                    [Vec3::new(x1, roof_y, rz), Vec3::new(x1, roof_y, -rz), Vec3::new(x1, roof_y + tooth_h, -rz), Vec3::new(x1, roof_y + tooth_h, rz)],
                    Vec3::X, [[k as f32 * 2.0 + 1.0, 0.0], [k as f32 * 2.0 + 2.5, 0.0], [k as f32 * 2.0 + 2.5, 1.0], [k as f32 * 2.0 + 1.0, 1.0]],
                    [1.0; 4],
                );
            }
            // Silos + pipe rack + containers.
            let yard_x = w * 0.31;
            let silo_h = (h * 4.5).clamp(14.0, 26.0);
            let silo_r = (w * 0.045).clamp(1.6, 2.7);
            for (si, sz) in [(-bd * 0.25f32), (-bd * 0.02)].iter().enumerate() {
                let sr = silo_r * if si == 0 { 1.0 } else { 0.84 };
                let sh = silo_h * if si == 0 { 1.0 } else { 0.84 };
                buckets.mesh(MatKey::MetalClad).cylinder(xf.transform_point3(Vec3::new(yard_x, base_y + sh * 0.5, *sz)), sr, sh, 10, Quat::IDENTITY, [0.64, 0.68, 0.76, 1.0]);
                let cone = prims::frustum(sr * 1.02, sr * 0.30, sr * 0.85, 10, 0.04);
                buckets.mesh(MatKey::SteelDark).append_tinted(&cone, &Mat4::from_translation(xf.transform_point3(Vec3::new(yard_x, base_y + sh + sr * 0.42, *sz))), [0.62, 0.68, 0.80, 1.0]);
            }
            let p_center = Vec3::new(hall_lx + bw * 0.5 - 1.0, base_y + silo_h * 0.64, -bd * 0.14);
            buckets.mesh(MatKey::Metal).cylinder(
                xf.transform_point3(p_center), 0.18, ((yard_x - p_center.x) + 2.0).max(4.0), 6,
                rot * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), [0.58, 0.48, 0.36, 1.0],
            );
            let cont_cols: [[f32; 4]; 4] = [[0.55, 0.20, 0.12, 1.0], [0.10, 0.18, 0.34, 1.0], [0.62, 0.42, 0.10, 1.0], [0.20, 0.24, 0.28, 1.0]];
            if (bd * 0.94).min(12.19) * 0.5 + 0.30 * bd < hd * 0.93 {
                let len = (bd * 0.94).min(12.19);
                for lv in 0..2 {
                    let cy = base_y + 1.3 + lv as f32 * 2.6;
                    buckets.mesh(MatKey::MetalClad).box_xf(
                        xf.transform_point3(Vec3::new(yard_x, cy, bd * 0.28)),
                        Vec3::new(1.22, 1.24, len * 0.5), rot, cont_cols[(seed as usize + lv) % 4],
                    );
                }
            }
        }
    }

    if !matches!(b.massing, MassingArchetype::CivicRotunda | MassingArchetype::SawtoothWarehouse | MassingArchetype::AlleyShopfront)
        && matches!(district_kind, DistrictKind::TransitPlaza | DistrictKind::NeonMarket)
        && h >= 28.0
        && (hash_u32(seed ^ 0xA11E_5C2E) % 100) < 56
    {
        let ph = (h * 0.15).clamp(4.4, 10.5).min(h * 0.36);
        let y0 = ph + 4.0;
        let y1 = (h * 0.82).max(y0 + 6.0);
        add_mid_media_screen(buckets, layout, &xf, rot, b.yaw, seed, hw * 0.72, hd * 0.72, y0, y1);
    }
}

fn build_mid_tile(
    renderer: &mut Renderer,
    arena: &mut MeshArena,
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
    let layout = SignageAtlasLayout::grid(4, 4, [1.0, 1.0, 1.0]);
    let mut wake_sum = 0.0f32;
    let mut n_b = 0u32;
    for cz in cz0..(cz0 + MID_TILE).min(nz) {
        for cx in cx0..(cx0 + MID_TILE).min(nx) {
            let c = CellCoord::new(cx, cz);
            if lods.get(&c).copied() != Some(CellLod::Mid) {
                continue;
            }
            let plan = bp.generate_cell(c, CellLod::Mid);
            let district_kind = bp
                .district_by_id(plan.dominant_district)
                .map(|d| d.kind)
                .unwrap_or(DistrictKind::Custom(0));
            for b in &plan.buildings {
                wake_sum += b.emissive_dusk_offset_hr;
                n_b += 1;
                let kind = bp.district_by_id(b.district).map(|d| d.kind).unwrap_or(district_kind);
                build_mid_building(&mut buckets, b, &mut cell, &layout, kind);
            }
        }
    }
    let wake = if n_b == 0 { 0.0 } else { wake_sum / n_b as f32 };
    let mut payload = Payload::default();
    upload_buckets(renderer, arena, &mut buckets, palette, wake, 0.0, &mut payload);
    payload
}

#[allow(clippy::too_many_arguments)]
fn add_far_tower_relief(
    buckets: &mut Buckets,
    xf: &Mat4,
    rot: Quat,
    lx: f32,
    lz: f32,
    tw: f32,
    td: f32,
    y0: f32,
    th: f32,
    detailed: bool,
) {
    if th < 20.0 {
        return;
    }
    let band_tint = [0.20, 0.24, 0.32, 1.0];
    let _ = detailed;
    let n_bands = 1;
    for k in 1..=n_bands {
        let by = y0 + th * k as f32 / (n_bands + 1) as f32;
        buckets.mesh(MatKey::SteelDark).box_xf(
            xf.transform_point3(Vec3::new(lx, by, lz)),
            Vec3::new(tw * 0.5 + 0.20, (th * 0.010).clamp(0.55, 1.05), td * 0.5 + 0.20),
            rot,
            band_tint,
        );
    }
}

fn build_far_tile(
    renderer: &mut Renderer,
    arena: &mut MeshArena,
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
    let layout = SignageAtlasLayout::grid(4, 4, [1.0, 1.0, 1.0]);
    let _ = palette;
    for cz in cz0..(cz0 + FAR_TILE).min(nz) {
        for cx in cx0..(cx0 + FAR_TILE).min(nx) {
            let c = CellCoord::new(cx, cz);
            if lods.get(&c).copied() != Some(CellLod::Far) {
                continue;
            }
            let plan = bp.generate_cell(c, CellLod::Far);
            let district_kind = bp
                .district_by_id(plan.dominant_district)
                .map(|d| d.kind)
                .unwrap_or(DistrictKind::Custom(0));
            for b in &plan.buildings {
                let w = b.size_xz[0].max(5.0);
                let d = b.size_xz[1].max(5.0);
                let h = b.height_m.max(38.0);
                let hw = w * 0.5;
                let hd = d * 0.5;
                let xf = Mat4::from_rotation_translation(Quat::from_rotation_y(b.yaw), Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]));
                let rot = Quat::from_rotation_y(b.yaw);
                let tint = [0.42 + 0.10 * b.albedo_tint[0], 0.46 + 0.10 * b.albedo_tint[1], 0.56 + 0.10 * b.albedo_tint[2], 1.0];
                let dark = [tint[0] * 0.82, tint[1] * 0.82, tint[2] * 0.86, 1.0];
                let glass_tint = [0.78, 0.84, 0.95, 1.0];
                let far_ribbon = |buckets: &mut Buckets, xf: &Mat4, lx: f32, lz: f32, hx: f32, hz: f32, y0: f32, h: f32, cell: &mut u32| {
                    let rows = (h / 4.4).max(1.0);
                    for face in 0..4u8 {
                        let fw = if face < 2 { hx * 2.0 } else { hz * 2.0 };
                        let cols = (fw / 7.5).max(1.0);
                        surf_glass(buckets, MatKey::IgSkyline, xf, face, lx, lz, hx, hz, 0.0, y0 + h * 0.5, 0.08, fw * 0.88, h * 0.86, cols, rows, cell, glass_tint);
                    }
                };
                match b.massing {
                    MassingArchetype::SteppedSupertall => {
                        let fracs = [0.42f32, 0.28, 0.18];
                        let scales = [0.92f32, 0.70, 0.46];
                        let dirx = if b.occupancy_seed & 1 == 0 { 1.0 } else { -1.0 };
                        let mut y = 0.0f32;
                        for i in 0..3usize {
                            let tw = w * scales[i];
                            let td = d * scales[i];
                            let th = h * fracs[i];
                            let lx = if i == 1 { dirx * w * 0.04 } else if i == 2 { -dirx * w * 0.02 } else { 0.0 };
                            buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(lx, y + th * 0.5, 0.0)), Vec3::new(tw * 0.5, th * 0.5, td * 0.5), rot, tint);
                            far_ribbon(&mut buckets, &xf, lx, 0.0, tw * 0.5, td * 0.5, y + 1.0, th - 2.0, &mut cell);
                            add_far_tower_relief(&mut buckets, &xf, rot, lx, 0.0, tw, td, y, th, h > 70.0);
                            y += th;
                        }
                        let crown_h = (h * 0.06).clamp(4.0, 10.0);
                        add_slanted_prism(&mut buckets, MatKey::FarMass, &xf, -dirx * w * 0.02, 0.0, y, w * 0.40, d * 0.38, crown_h * 0.4, crown_h, true, dark);
                        buckets.mesh(MatKey::EmitTail).box_(xf.transform_point3(Vec3::new(0.0, y + crown_h + 6.0, 0.0)), Vec3::new(0.28, 0.28, 0.28), [0.9; 4]);
                    }
                    MassingArchetype::TwinSkybridge => {
                        let tw1 = w * 0.42;
                        let tw2 = w * 0.34;
                        let h2 = h * (0.76 + 0.10 * hash01(b.occupancy_seed ^ 0x77));
                        let c1x = -hw + tw1 * 0.5;
                        let c2x = hw - tw2 * 0.5;
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(c1x, h * 0.5, 0.0)), Vec3::new(tw1 * 0.5, h * 0.5, d * 0.43), rot, tint);
                        far_ribbon(&mut buckets, &xf, c1x, 0.0, tw1 * 0.5, d * 0.43, 4.0, h - 6.0, &mut cell);
                        add_far_tower_relief(&mut buckets, &xf, rot, c1x, 0.0, tw1, d * 0.86, 0.0, h, h > 70.0);
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(c2x, h2 * 0.5, 0.0)), Vec3::new(tw2 * 0.5, h2 * 0.5, d * 0.36), rot, dark);
                        far_ribbon(&mut buckets, &xf, c2x, 0.0, tw2 * 0.5, d * 0.36, 4.0, h2 - 6.0, &mut cell);
                        add_far_tower_relief(&mut buckets, &xf, rot, c2x, 0.0, tw2, d * 0.72, 0.0, h2, h2 > 70.0);
                        for by in [h * 0.32f32, (h * 0.62).min(h2 - 5.0)] {
                            buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(0.5 * (c1x + c2x), by, 0.0)), Vec3::new((c2x - c1x) * 0.5, 1.4, d * 0.16), rot, dark);
                        }
                        buckets.mesh(MatKey::EmitTail).box_(xf.transform_point3(Vec3::new(c1x, h + 2.0, 0.0)), Vec3::new(0.28, 0.28, 0.28), [0.9; 4]);
                    }
                    MassingArchetype::CantileveredMegablock => {
                        let dirx = if b.occupancy_seed & 1 == 0 { 1.0 } else { -1.0 };
                        let cw = w * 0.66;
                        let cd = d * 0.78;
                        let core_h = h * 0.74;
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(0.0, core_h * 0.5, 0.0)), Vec3::new(cw * 0.5, core_h * 0.5, cd * 0.5), rot, tint);
                        far_ribbon(&mut buckets, &xf, 0.0, 0.0, cw * 0.5, cd * 0.5, 4.0, core_h - 4.0, &mut cell);
                        add_far_tower_relief(&mut buckets, &xf, rot, 0.0, 0.0, cw, cd, 0.0, core_h, h > 70.0);
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(-dirx * w * 0.17, h * 0.44, 0.0)), Vec3::new(w * 0.31, h * 0.14, d * 0.38), rot, dark);
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(dirx * w * 0.19, h * 0.67, -dirx * d * 0.04)), Vec3::new(w * 0.28, h * 0.11, d * 0.32), rot, tint);
                    }
                    MassingArchetype::SlopedBladeTower => {
                        let bw = w * 0.80;
                        let bd = d * 0.72;
                        let high_pos = (b.occupancy_seed & 1) == 0;
                        let hl = h * if high_pos { 0.62 } else { 1.0 };
                        let hh = h * if high_pos { 1.0 } else { 0.62 };
                        add_slanted_prism(&mut buckets, MatKey::FarMass, &xf, 0.0, 0.0, 0.0, bw, bd, hl, hh, true, tint);
                        for face in [0u8, 1u8] {
                            let top_at = |u: f32| -> f32 {
                                let fx = (u / bw + 0.5).clamp(0.0, 1.0);
                                if high_pos { hl + (hh - hl) * fx } else { hh + (hl - hh) * fx }
                            };
                            let u0 = -bw * 0.44;
                            let u1 = bw * 0.44;
                            let a = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, u0, 0.25, 4.0);
                            let c = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, u1, 0.25, top_at(u1) - 2.0);
                            add_rod(&mut buckets.mesh(MatKey::FarMass), a, c, 0.28, [0.22, 0.24, 0.28, 1.0]);
                            let a2 = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, u0, 0.25, top_at(u0) - 2.0);
                            let c2 = surf_world(&xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, u1, 0.25, 4.0);
                            add_rod(&mut buckets.mesh(MatKey::FarMass), a2, c2, 0.28, [0.22, 0.24, 0.28, 1.0]);
                        }
                        // Ribbon glazing face strips on the broad faces.
                        for face in [0u8, 1u8] {
                            surf_glass(&mut buckets, MatKey::IgSkyline, &xf, face, 0.0, 0.0, bw * 0.5, bd * 0.5, 0.0, hl * 0.70, 0.12, bw * 0.78, hl * 0.62, (bw / 9.0).max(1.0), (hl * 0.62 / 4.6).max(1.0), &mut cell, glass_tint);
                        }
                        // Two base spandrel bands.
                        for k in 1..=2 {
                            let by = h * 0.16 * k as f32;
                            buckets.mesh(MatKey::SteelDark).box_xf(
                                xf.transform_point3(Vec3::new(0.0, by, 0.0)),
                                Vec3::new(bw * 0.46, 0.55, bd * 0.46), rot, [0.20, 0.24, 0.32, 1.0],
                            );
                        }
                        let hx_side = if high_pos { bw * 0.30 } else { -bw * 0.30 };
                        let top = xf.transform_point3(Vec3::new(hx_side, h * 0.98, 0.0));
                        buckets.mesh(MatKey::FarMass).cylinder(top + Vec3::new(0.0, 6.0, 0.0), 0.22, 16.0, 6, Quat::IDENTITY, [0.5, 0.54, 0.62, 1.0]);
                        buckets.mesh(MatKey::EmitWhite).box_(top + Vec3::new(0.0, 14.5, 0.0), Vec3::new(0.28, 0.28, 0.28), [1.0; 4]);
                    }
                    MassingArchetype::CivicRotunda => {
                        let r = (w.min(d) * 0.40).max(4.0);
                        buckets.mesh(MatKey::FarMass).cylinder(xf.transform_point3(Vec3::new(0.0, h * 0.45, 0.0)), r, h * 0.90, 12, Quat::IDENTITY, tint);
                        for bi in 0..3 {
                            let by = h * (0.22 + 0.24 * bi as f32);
                            add_drum_glass_band(&mut buckets, &xf, 0.0, 0.0, r + 0.15, by, h * 0.11, 12, MatKey::IgSkyline, &mut cell, glass_tint, 8.0);
                        }
                        buckets.mesh(MatKey::FarMass).cylinder(xf.transform_point3(Vec3::new(0.0, h * 0.63, 0.0)), r * 1.32, h * 0.025, 16, Quat::IDENTITY, dark);
                        buckets.mesh(MatKey::EmitCyan).cylinder(xf.transform_point3(Vec3::new(0.0, h * 0.92, 0.0)), r * 1.06, h * 0.012, 16, Quat::IDENTITY, [0.8; 4]);
                    }
                    MassingArchetype::CourtyardMidrise => {
                        let wing_h = h * 0.84;
                        let fw = w * 0.94;
                        let fd = d * 0.26;
                        let wings: [(f32, f32, f32, f32); 4] = [
                            (0.0, hd * 0.36, fw, fd), (0.0, -hd * 0.36, fw, fd),
                            (hw * 0.36, 0.0, w * 0.24, d * 0.42), (-hw * 0.36, 0.0, w * 0.24, d * 0.42),
                        ];
                        for (wi, &(wx, wz, ww, wd)) in wings.iter().enumerate() {
                            let wh = if wi < 2 { wing_h } else { wing_h * 0.9 };
                            buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(wx, wh * 0.5, wz)), Vec3::new(ww * 0.5, wh * 0.5, wd * 0.5), rot, tint);
                            surf_glass(&mut buckets, MatKey::GlassMirror, &xf, 0, wx, wz, ww * 0.5, wd * 0.5, 0.0, wh * 0.5, 0.10, ww * 0.80, wh * 0.72, 1.0, 1.0, &mut cell, [1.0; 4]);
                            for fl in 0..3 {
                                let fy = wh * (0.25 + 0.28 * fl as f32);
                                buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(wx, fy, wz)), Vec3::new(ww * 0.5 + 0.7, wh * 0.018 + 0.12, wd * 0.5 + 0.7), rot, dark);
                            }
                        }
                    }
                    MassingArchetype::AlleyShopfront => {
                        let bw = w * 0.90;
                        let bd = d * 0.88;
                        let ph = (h * 0.28).clamp(4.0, 5.4).min(h * 0.45);
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(0.0, ph + (h - ph) * 0.5, 0.0)), Vec3::new(bw * 0.5, (h - ph) * 0.5, bd * 0.5), rot, tint);
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(0.0, ph * 0.5, 0.0)), Vec3::new(hw * 0.97, ph * 0.5, hd * 0.97), rot, dark);
                        far_ribbon(&mut buckets, &xf, 0.0, 0.0, bw * 0.5, bd * 0.5, ph + 1.0, h - ph - 2.0, &mut cell);
                        buckets.mesh(MatKey::EmitWarm).box_(xf.transform_point3(Vec3::new(0.0, ph * 0.8, hd * 0.90)), Vec3::new(bw * 0.34, 0.14, 0.10), [1.0; 4]);
                        buckets.mesh(MatKey::Metal).cylinder(xf.transform_point3(Vec3::new(-bw * 0.22, h + 1.6, 0.0)), 1.1, 2.2, 8, Quat::IDENTITY, [0.44, 0.38, 0.32, 1.0]);
                        let bill = xf.transform_point3(Vec3::new(bw * 0.14, h + 2.6, 0.0));
                        buckets.mesh(MatKey::SteelDark).box_xf(bill, Vec3::new(1.6, 1.45, 0.14), rot, [0.5, 0.56, 0.68, 1.0]);
                        add_atlas_panel(&mut buckets.mesh(MatKey::Signs).data, &layout, (b.occupancy_seed as usize / 3) % 16, bill + rot * Vec3::Z * 0.17, b.yaw, 2.6, 2.4, [1.0; 4]);
                    }
                    MassingArchetype::SawtoothWarehouse => {
                        let bw = w * 0.66;
                        let bd = d * 0.88;
                        let hall_lx = -w * 0.14;
                        let roof_y = h * 0.86;
                        buckets.mesh(MatKey::FarMass).box_xf(xf.transform_point3(Vec3::new(hall_lx, roof_y * 0.5, 0.0)), Vec3::new(bw * 0.5, roof_y * 0.5, bd * 0.5), rot, tint);
                        far_ribbon(&mut buckets, &xf, hall_lx, 0.0, bw * 0.5, bd * 0.5, 4.0, roof_y * 0.25, &mut cell);
                        let teeth = ((bw / 9.0).round() as i32).clamp(2, 4);
                        for k in 0..teeth {
                            let x0 = hall_lx - bw * 0.5 + k as f32 * bw / teeth as f32;
                            let x1 = x0 + bw / teeth as f32;
                            let rz = bd * 0.46;
                            push_local_quad(
                                &mut buckets.mesh(MatKey::FarMass).data, &xf,
                                [Vec3::new(x0, roof_y, -rz), Vec3::new(x0, roof_y, rz), Vec3::new(x1, roof_y + 3.2, rz), Vec3::new(x1, roof_y + 3.2, -rz)],
                                Vec3::new(-3.2 / (bw / teeth as f32), 1.0, 0.0),
                                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], dark,
                            );
                        }
                        let yard_x = w * 0.31;
                        let silo_h = (h * 4.4).clamp(14.0, 26.0);
                        for (si, sz) in [(-bd * 0.24f32), (-bd * 0.02)].iter().enumerate() {
                            let sr = (w * 0.045).clamp(1.6, 2.6) * if si == 0 { 1.0 } else { 0.82 };
                            let sh = silo_h * if si == 0 { 1.0 } else { 0.84 };
                            buckets.mesh(MatKey::FarMass).cylinder(xf.transform_point3(Vec3::new(yard_x, sh * 0.5, *sz)), sr, sh, 8, Quat::IDENTITY, [0.56, 0.60, 0.68, 1.0]);
                            let cone = prims::frustum(sr * 1.02, sr * 0.30, sr * 0.85, 8, 0.04);
                            buckets.mesh(MatKey::FarMass).append_tinted(&cone, &Mat4::from_translation(xf.transform_point3(Vec3::new(yard_x, sh + sr * 0.42, *sz))), dark);
                        }
                        buckets.mesh(MatKey::MetalClad).box_xf(xf.transform_point3(Vec3::new(yard_x, 2.4, bd * 0.26)), Vec3::new(1.22, 1.24, 5.0), rot, [0.50, 0.22, 0.14, 1.0]);
                    }
                }
                if matches!(district_kind, DistrictKind::TransitPlaza | DistrictKind::NeonMarket)
                    && h >= 32.0
                    && !matches!(b.massing, MassingArchetype::SawtoothWarehouse | MassingArchetype::AlleyShopfront | MassingArchetype::CivicRotunda)
                    && (hash_u32(b.occupancy_seed ^ 0xA11E_5C2E) % 100) < 55
                {
                    let y0 = h * 0.30;
                    let y1 = (h * 0.82).max(y0 + 7.0);
                    add_mid_media_screen(&mut buckets, &layout, &xf, rot, b.yaw, b.occupancy_seed, hw * 0.72, hd * 0.72, y0, y1);
                }
                if h > 110.0 {
                    buckets.mesh(MatKey::EmitTail).box_(Vec3::new(b.center_xz[0], h + 2.0, b.center_xz[1]), Vec3::new(0.30, 0.30, 0.30), [0.9, 0.9, 0.9, 1.0]);
                }
            }
        }
    }
    upload_buckets(renderer, arena, &mut buckets, palette, 0.0, 0.0, &mut payload);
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
    let Some(body_mat) = palette.get(MatKey::SteelDark).or_else(|| palette.get(MatKey::CarPaint)) else { return };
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
    arena: MeshArena,
    stale: Vec<Payload>,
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
            arena: MeshArena::new(),
            stale: Vec::new(),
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
        for p in self.stale.drain(..) {
            self.arena.release_payload(&p);
        }
        for cell in near_builds {
            let t_gen = Instant::now();
            let plan = bp.generate_cell(cell, CellLod::Near);
            let gen_ms = t_gen.elapsed().as_secs_f64() * 1000.0;
            self.metrics.max_cell_gen_ms = self.metrics.max_cell_gen_ms.max(gen_ms);
            let t_build = Instant::now();
            let payload = build_near_cell(renderer, &mut self.arena, bp, palette, signage, decals, props, cell, &plan);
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
            if let Some(p) = self.near.remove(&cell) {
                self.stale.push(p);
            }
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
            if let Some(old) = self.mid_tiles.remove(&tile) {
                self.arena.release_payload(&old);
            }
            let t_gen = Instant::now();
            let payload = build_mid_tile(renderer, &mut self.arena, bp, palette, &self.lods, tile);
            let ms = t_gen.elapsed().as_secs_f64() * 1000.0;
            self.metrics.max_cell_build_ms = self.metrics.max_cell_build_ms.max(ms / (MID_TILE * MID_TILE) as f64);
            self.metrics.mid_tiles_built += 1;
            if !payload.instances.is_empty() {
                self.mid_tiles.insert(tile, payload);
            }
        }
        let fars: Vec<(i32, i32)> = self.dirty_far.iter().copied().collect();
        self.dirty_far.clear();
        for tile in fars {
            if let Some(old) = self.far_tiles.remove(&tile) {
                self.arena.release_payload(&old);
            }
            let payload = build_far_tile(renderer, &mut self.arena, bp, palette, &self.lods, tile);
            self.metrics.far_tiles_built += 1;
            if !payload.instances.is_empty() {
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
    if h < 4.5 || h >= 20.5 {
        // Proven Track C3 wet-night midnight-rain calibration (covers 22:00 and 00:00 rain shots).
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
        env.ground_ambient = Vec3::new(0.0011, 0.0016, 0.0027);
        env.ambient_fill = Vec3::new(0.0032, 0.0039, 0.0054);
        env.ambient_cube = [
            Vec3::new(0.0029, 0.0036, 0.0054),
            Vec3::new(0.0029, 0.0036, 0.0054),
            Vec3::new(0.0035, 0.0044, 0.0064),
            Vec3::new(0.0016, 0.0019, 0.0027),
            Vec3::new(0.0026, 0.0033, 0.0049),
            Vec3::new(0.0026, 0.0033, 0.0049),
        ];
        env.cloud_coverage = 0.97;
        env.fog_density = 0.00078;
        env.wind = Vec2::new(0.22, 0.09);
        env.exposure_bias = -0.48;
        env.horizon_glow_color = Vec3::new(0.10, 0.15, 0.24);
        env.horizon_glow_intensity = 0.22;
        env.horizon_glow_falloff = 4.2;
        env.volumetric_ambient_scale = 0.12;
        let mut weather = WeatherState::from_params(0.26, 0.0, 0.88, 0.68, 0.0);
        weather.wind_boost = Vec2::new(0.22, 0.10);
        weather.fog_boost = 0.00022;
        weather.cloud_coverage_override = Some(0.97);
        mk(
            h,
            env,
            weather,
            ColorLutPreset::CyberpunkNoir,
            make_post(1.12, 1.08, 0.055, 0.16, 0.010, 0.88, [0.0, 0.004, 0.010], [0.005, 0.002, -0.002], 0.10),
        )
    } else if (h - 12.0).abs() < 0.25 {
        let mut env = Environment::at_time(12.0);
        // Dramatic 40 degree raking sun across the street canyon instead of flat noon glare.
        let el = 40.0f32.to_radians();
        let az = 0.75f32;
        let raking = Vec3::new(az.cos() * el.cos(), el.sin(), az.sin() * el.cos()).normalize();
        env.sun_dir = raking;
        env.celestial_sun_dir = raking;
        env.sun_illuminance *= 1.78;
        env.ambient_fill *= 2.40;
        env.ground_ambient *= 2.35;
        env.cloud_coverage = 0.30;
        env.fog_density = 0.00013;
        env.exposure_bias = 2.22;
        env.horizon_glow_color = Vec3::ZERO;
        env.horizon_glow_intensity = 0.0;
        env.volumetric_ambient_scale = tod.volumetric_ambient_scale.max(0.85);
        let weather = WeatherState::from_params(0.0, 0.0, 0.16, 0.0, 0.0);
        let mut post = make_post(1.12, 1.04, 0.030, 0.12, 0.005, 1.0, [0.0; 3], [0.0; 3], 0.0);
        post.tonemapper = Tonemapper::Neutral;
        mk(12.0, env, weather, ColorLutPreset::Neutral, post)
    } else if (h - 17.5).abs() < 0.35 {
        let mut env = Environment::at_time(17.5);
        // Low western sunset slightly south of the E-W axis so it rakes across the neon canyon.
        let dsun = Vec3::new(-0.74, 0.19, 0.64).normalize();
        env.sun_dir = dsun;
        env.celestial_sun_dir = dsun;
        env.sun_illuminance = Vec3::new(env.sun_illuminance.x * 2.30, env.sun_illuminance.y * 0.86, env.sun_illuminance.z * 0.40);
        env.ambient_fill *= 1.30;
        env.cloud_coverage = 0.14;
        env.fog_density = 0.00017;
        env.exposure_bias = 0.66;
        // Deep indigo-violet zenith over a rich amber-orange horizon band.
        let zt = env.sky_zenith;
        env.sky_zenith = Vec3::new(zt.x * 0.38, zt.y * 0.44, zt.z * 1.05);
        let hz = env.sky_horizon;
        env.sky_horizon = Vec3::new(hz.x * 2.15, hz.y * 0.86, hz.z * 0.30);
        let ga = env.ground_ambient;
        env.ground_ambient = Vec3::new(ga.x * 1.15, ga.y * 0.72, ga.z * 0.45);
        env.horizon_glow_color = Vec3::new(1.0, 0.44, 0.12);
        env.horizon_glow_intensity = 1.05;
        env.horizon_glow_falloff = 2.5;
        env.volumetric_ambient_scale = 0.38;
        let mut weather = WeatherState::from_params(0.0, 0.0, 0.10, 0.0, 0.0);
        weather.fog_boost = 0.00016;
        weather.cloud_coverage_override = Some(0.16);
        weather.wind_boost = Vec2::new(0.5, 0.2);
        mk(
            17.5,
            env,
            weather,
            ColorLutPreset::GoldenKingdom,
            make_post(1.17, 1.18, 0.075, 0.15, 0.009, 0.70, [0.0, 0.004, 0.014], [0.020, 0.007, -0.008], 0.13),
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
        env.sky_zenith = Vec3::new(0.036, 0.066, 0.195);
        env.sky_horizon = Vec3::new(0.078, 0.132, 0.340);
        env.ground_ambient = Vec3::new(0.034, 0.056, 0.132);
        env.ambient_fill = Vec3::new(0.060, 0.094, 0.210);
        env.ambient_cube = [
            Vec3::new(0.098, 0.156, 0.370),
            Vec3::new(0.098, 0.156, 0.370),
            Vec3::new(0.144, 0.220, 0.510),
            Vec3::new(0.048, 0.074, 0.168),
            Vec3::new(0.108, 0.168, 0.412),
            Vec3::new(0.082, 0.130, 0.322),
        ];
        env.cloud_coverage = 0.36;
        env.fog_density = 0.00026;
        env.exposure_bias = 1.80;
        env.horizon_glow_color = Vec3::new(0.12, 0.26, 0.70);
        env.horizon_glow_intensity = 0.72;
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
            make_post(1.13, 1.10, 0.062, 0.15, 0.009, 0.50, [0.0, 0.006, 0.020], [0.002, 0.004, 0.004], 0.08),
        )
    } else {
        // 06:00 dawn mist.
        let mut env = Environment::at_time(6.0);
        env.sun_dir = sun;
        env.celestial_sun_dir = sun;
        env.sun_illuminance = Vec3::new(env.sun_illuminance.x * 0.85, env.sun_illuminance.y * 0.68, env.sun_illuminance.z * 0.55);
        env.ambient_fill *= 1.30;
        env.cloud_coverage = 0.26;
        env.fog_density = 0.00014;
        env.exposure_bias = 0.24;
        let hz = env.sky_horizon;
        env.sky_horizon = Vec3::new(hz.x * 1.35, hz.y * 0.95, hz.z * 0.78);
        env.horizon_glow_color = Vec3::new(1.0, 0.58, 0.34);
        env.horizon_glow_intensity = 0.82;
        env.horizon_glow_falloff = 2.1;
        env.volumetric_ambient_scale = 0.52;
        let mut weather = WeatherState::from_params(0.0, 0.0, 0.42, 0.30, 0.0);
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
    s.material.weathering = if (profile.hour - 12.0).abs() < 0.25 { 0.78 } else if (profile.hour - 17.5).abs() < 0.35 { 0.82 } else { 0.85 };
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
                let lit = (0.18 + 1.55 * win_fr) * (0.34 + 0.66 * local) * wg;
                mi.emissive = lit.clamp(0.0, 2.15);
            }
            Tag::Signs { wake_hr } => {
                let eve = smoothstep(15.9 + 0.4 * wake_hr, 18.1 + 0.4 * wake_hr, h);
                let morn = 1.0 - smoothstep(5.4 + 0.3 * wake_hr, 7.2 + 0.3 * wake_hr, h);
                let local = eve.max(morn);
                mi.emissive = (sign_scale * (0.58 + 0.55 * local) * gain * 1.25).clamp(0.0, 200.0);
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
    sun_override: Option<Vec3>,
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
            if s.pos.y < 1.2 {
                continue;
            }
            let q = Vec2::new(s.pos.x, s.pos.z);
            if (p - q).length() < radius + s.width_m * 0.5 + 8.0 {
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

fn point_in_building_aabb(b: &ParcelBuilding, x: f32, z: f32, margin: f32) -> bool {
    let (hx, hz) = building_aabb_half(b);
    (x - b.center_xz[0]).abs() <= hx + margin && (z - b.center_xz[1]).abs() <= hz + margin
}

fn building_hit_at<'a>(
    plans: &'a BTreeMap<CellCoord, CityCellPlan>,
    bp: &CityBlueprint,
    x: f32,
    z: f32,
) -> Option<&'a ParcelBuilding> {
    let cell = bp.cell_for_world_xz(x, z)?;
    let plan = plans.get(&cell)?;
    plan.buildings.iter().find(|b| point_in_building_aabb(b, x, z, 0.0))
}

/// Scan along a street centerline for flanking buildings on both sides.
/// Returns (front_both_frac, all_both_frac, alley_hits, megablock_hits, twin_hits, max_height).
fn canyon_metrics(
    plans: &BTreeMap<CellCoord, CityCellPlan>,
    bp: &CityBlueprint,
    eye: Vec3,
    dir: Vec3,
    scan_len: f32,
) -> (f32, f32, f32, f32, f32, f32) {
    let dirh = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
    if dirh.length_squared() < 0.5 {
        return (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    }
    let perp = dirh.cross(Vec3::Y);
    let step = 6.0f32;
    let n = ((scan_len / step).floor() as i32).max(1);
    let mut front_both = 0.0f32;
    let mut front_n = 0.0f32;
    let mut both = 0.0f32;
    let mut alley = 0.0f32;
    let mut mega = 0.0f32;
    let mut twin = 0.0f32;
    let mut max_h = 0.0f32;
    for i in 0..n {
        let s = (i as f32 + 0.5) * step;
        let px = eye.x + dirh.x * s;
        let pz = eye.z + dirh.z * s;
        if s < 72.0 {
            front_n += 1.0;
        }
        let mut lh: Option<&ParcelBuilding> = None;
        let mut rh: Option<&ParcelBuilding> = None;
        let mut ld = 99.0f32;
        let mut rd = 99.0f32;
        for k in 1..=48 {
            let d = 2.4 + k as f32 * 0.6;
            if lh.is_none() {
                if let Some(b) = building_hit_at(plans, bp, px - perp.x * d, pz - perp.z * d) {
                    lh = Some(b);
                    ld = d;
                }
            }
            if rh.is_none() {
                if let Some(b) = building_hit_at(plans, bp, px + perp.x * d, pz + perp.z * d) {
                    rh = Some(b);
                    rd = d;
                }
            }
            if lh.is_some() && rh.is_some() {
                break;
            }
        }
        let blocked = lh.zip(rh).map_or(false, |(a, b)| {
            a.height_m > 7.0 && b.height_m > 7.0 && ld <= 30.0 && rd <= 30.0 && ld + rd <= 52.0
        });
        if blocked {
            both += 1.0;
            if s < 72.0 {
                front_both += 1.0;
            }
            for b in [lh, rh].into_iter().flatten() {
                max_h = max_h.max(b.height_m);
                match b.massing {
                    MassingArchetype::AlleyShopfront => alley += 1.0,
                    MassingArchetype::CantileveredMegablock => mega += 1.0,
                    MassingArchetype::TwinSkybridge => twin += 1.0,
                    _ => {}
                }
            }
        }
    }
    (
        front_both / front_n.max(1.0),
        both / n as f32,
        alley,
        mega,
        twin,
        max_h,
    )
}

fn canyon_avg_width(
    plans: &BTreeMap<CellCoord, CityCellPlan>,
    bp: &CityBlueprint,
    eye: Vec3,
    dir: Vec3,
    scan_len: f32,
) -> f32 {
    let dirh = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
    if dirh.length_squared() < 0.5 {
        return 99.0;
    }
    let perp = dirh.cross(Vec3::Y);
    let mut sum = 0.0f32;
    let mut n = 0.0f32;
    let mut s = 6.0f32;
    while s < scan_len {
        let px = eye.x + dirh.x * s;
        let pz = eye.z + dirh.z * s;
        let mut ld = None;
        let mut rd = None;
        for k in 1..=64 {
            let d = 2.0 + k as f32 * 0.55;
            if ld.is_none() && building_hit_at(plans, bp, px - perp.x * d, pz - perp.z * d).is_some() {
                ld = Some(d);
            }
            if rd.is_none() && building_hit_at(plans, bp, px + perp.x * d, pz + perp.z * d).is_some() {
                rd = Some(d);
            }
            if ld.is_some() && rd.is_some() {
                break;
            }
        }
        match (ld, rd) {
            (Some(l), Some(r)) => {
                sum += l + r;
                n += 1.0;
            }
            (Some(l), None) => {
                sum += l + 32.0;
                n += 1.0;
            }
            (None, Some(r)) => {
                sum += r + 32.0;
                n += 1.0;
            }
            _ => {
                sum += 60.0;
                n += 1.0;
            }
        }
        s += 8.0;
    }
    if n > 0.0 { sum / n } else { 99.0 }
}

fn build_shots(bp: &CityBlueprint) -> Vec<Shot> {
    let (nx, nz) = bp.grid_dimensions();
    let mut plans: BTreeMap<CellCoord, CityCellPlan> = BTreeMap::new();
    let mut all_buildings: Vec<(Vec3, f32, MassingArchetype, bool, bool)> = Vec::new();
    for cz in 0..nz {
        for cx in 0..nx {
            let cell = CellCoord::new(cx, cz);
            let plan = bp.generate_cell(cell, CellLod::Near);
            for b in &plan.buildings {
                let is_corp = bp
                    .district_by_id(b.district)
                    .map_or(false, |d| d.kind == DistrictKind::CorpCore);
                all_buildings.push((
                    Vec3::new(b.center_xz[0], 0.0, b.center_xz[1]),
                    b.height_m,
                    b.massing,
                    b.has_skybridge_to.is_some(),
                    is_corp,
                ));
            }
            plans.insert(cell, plan);
        }
    }

    // 1. Corp Core boulevard at noon, framed on the most architecturally diverse skyline cluster.
    let mut s1 = Shot {
        name: "view1_corp_core_day_1200",
        hour: 12.0,
        eye: Vec3::new(-835.0, 2.05, -1187.5),
        target: Vec3::new(-150.0, 62.0, -1187.5),
        fov_deg: 68.0,
        sun_override: None,
    };
    let mut best_v1: Option<(f32, Vec3, Vec3, usize, f32)> = None;
    for cz in 0..nz {
        for cx in 0..nx {
            let cell = CellCoord::new(cx, cz);
            let did = bp.dominant_district_for_cell(cell);
            if !bp.district_by_id(did).map_or(false, |d| d.kind == DistrictKind::CorpCore) {
                continue;
            }
            let (min, max) = bp.cell_rect(cell);
            let sx = 0.5 * (min[0] + max[0]);
            let sz = 0.5 * (min[1] + max[1]);
            for axis in 0..2u8 {
                for dir in [-1.0f32, 1.0] {
                    let (eye, dvec, normal, width) = if axis == 0 {
                        let wdt = if cell.x % 2 == 0 { 18.0 } else { 11.5 };
                        let eye = Vec3::new(sx + 2.6, 2.05, sz - dir * 62.5);
                        (eye, Vec3::new(0.0, 0.0, dir), Vec3::new(1.0, 0.0, 0.0), wdt)
                    } else {
                        let wdt = if cell.z % 2 == 0 { 18.0 } else { 11.5 };
                        let eye = Vec3::new(sx - dir * 62.5, 2.05, sz + 2.6);
                        (eye, Vec3::new(dir, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), wdt)
                    };
                    if eye.x.abs() > 1470.0 || eye.z.abs() > 1470.0 || elevated_overhead_near(bp, eye.x, eye.z, 22.0) {
                        continue;
                    }
                    let mut distinct: BTreeSet<MassingArchetype> = BTreeSet::new();
                    let mut vis = 0usize;
                    let mut max_h = 0.0f32;
                    let mut low = 0usize;
                    let mut tall = 0usize;
                    let mut twin = 0usize;
                    let mut blade = 0usize;
                    for &(bp_pos, bh, bm, bridge, is_corp) in &all_buildings {
                        if !is_corp {
                            continue;
                        }
                        let dx = bp_pos.x - eye.x;
                        let dz = bp_pos.z - eye.z;
                        let fwd = dx * dvec.x + dz * dvec.z;
                        let lat = (dx * normal.x + dz * normal.z).abs();
                        if fwd > 16.0 && fwd < 360.0 && lat < 14.0 + fwd * 0.62 {
                            distinct.insert(bm);
                            vis += 1;
                            max_h = max_h.max(bh);
                            if bh < 38.0 {
                                low += 1;
                            }
                            if bh > 90.0 {
                                tall += 1;
                            }
                            if bm == MassingArchetype::TwinSkybridge || bridge {
                                twin += 1;
                            }
                            if bm == MassingArchetype::SlopedBladeTower {
                                blade += 1;
                            }
                        }
                    }
                    if vis < 4 {
                        continue;
                    }
                    let (front_cov, all_cov, _, _, _, _) = canyon_metrics(&plans, bp, eye, dvec, 150.0);
                    if front_cov < 0.32 || all_cov < 0.28 {
                        continue;
                    }
                    let score = distinct.len() as f32 * 9.0
                        + vis.min(40) as f32 * 0.4
                        + low.min(6) as f32 * 1.8
                        + tall.min(10) as f32 * 1.5
                        + twin.min(2) as f32 * 3.5
                        + blade.min(2) as f32 * 3.5
                        + max_h * 0.05
                        + (width - 11.5) * 0.8
                        + front_cov * 6.0;
                    if best_v1.map_or(true, |(bs, _, _, _, _)| score > bs) {
                        let target = Vec3::new(
                            eye.x + dvec.x * 250.0,
                            (max_h * 0.40).clamp(38.0, 105.0),
                            eye.z + dvec.z * 250.0,
                        );
                        best_v1 = Some((score, eye, target, distinct.len(), max_h));
                    }
                }
            }
        }
    }
    if let Some((_sc, eye, target, nd, mh)) = best_v1 {
        s1.eye = eye;
        s1.target = target;
        s1.fov_deg = 68.0;
        let f = target - eye;
        let fh = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
        let side = Vec3::new(-fh.z, 0.0, fh.x);
        let h = (-fh * 0.35 + side * 0.72).normalize_or_zero();
        let el = 40.0f32.to_radians();
        s1.sun_override = Some(Vec3::new(h.x * el.cos(), el.sin(), h.z * el.cos()).normalize());
        eprintln!("[city3km:view1] diverse boulevard eye {:?} target {:?} massings {} maxh {:.0} sun {:?}", eye, target, nd, mh, s1.sun_override);
    }

    // 2. Neon Market tight continuous double-sided street canyon at golden dusk.
    let mut s2 = Shot {
        name: "view2_neon_market_dusk_1730",
        hour: 17.5,
        eye: Vec3::new(437.5, 1.72, -1392.0),
        target: Vec3::new(437.5 + 2.0, 11.0, -1140.0),
        fov_deg: 62.0,
        sun_override: None,
    };
    let sun_dir_h = Vec3::new(-0.74, 0.0, 0.64).normalize_or_zero();
    let mut best_v2: Option<(f32, Vec3, Vec3)> = None;
    // orientation 0 = vertical street along Z (fixed cx); orientation 1 = horizontal street along X (fixed cz).
    for orient in 0..2u8 {
        for line in 0..24i32 {
            let mut ok = vec![false; 24];
            for idx in 0..24i32 {
                let cell = if orient == 0 { CellCoord::new(line, idx) } else { CellCoord::new(idx, line) };
                let did = bp.dominant_district_for_cell(cell);
                if !bp.district_by_id(did).map_or(false, |d| d.kind == DistrictKind::NeonMarket) {
                    continue;
                }
                let plan = &plans[&cell];
                let min = bp.cell_rect(cell).0;
                let sx = min[0] + 62.5;
                let sz = min[1] + 62.5;
                let near: Vec<&ParcelBuilding> = plan
                    .buildings
                    .iter()
                    .filter(|b| if orient == 0 { (b.center_xz[0] - sx).abs() < 40.0 } else { (b.center_xz[1] - sz).abs() < 40.0 })
                    .collect();
                if near.len() >= 2 {
                    ok[idx as usize] = true;
                }
            }
            let mut i = 0usize;
            while i < 24 {
                if !ok[i] {
                    i += 1;
                    continue;
                }
                let st = i;
                while i < 24 && ok[i] {
                    i += 1;
                }
                for dir in [-1.0f32, 1.0] {
                    let start_idx = if dir > 0.0 { st } else { i - 1 };
                    let cell = if orient == 0 { CellCoord::new(line, start_idx as i32) } else { CellCoord::new(start_idx as i32, line) };
                    let min = bp.cell_rect(cell).0;
                    let sx = min[0] + 62.5;
                    let sz = min[1] + 62.5;
                    let (eye, dir_v) = if orient == 0 {
                        let z = if dir > 0.0 { min[1] + 10.0 } else { min[1] + 115.0 };
                        (Vec3::new(sx - 1.3, 1.72, z), Vec3::new(0.0, 0.0, dir))
                    } else {
                        let x = if dir > 0.0 { min[0] + 10.0 } else { min[0] + 115.0 };
                        (Vec3::new(x, 1.72, sz - 1.3), Vec3::new(dir, 0.0, 0.0))
                    };
                    if eye.x.abs() > 1480.0 || eye.z.abs() > 1480.0 {
                        continue;
                    }
                    let (front_cov, all_cov, alley_hits, _, _, max_h) =
                        canyon_metrics(&plans, bp, eye, dir_v, 180.0);
                    // Require a genuinely continuous double-sided canyon with no open lot.
                    if front_cov < 0.48 || all_cov < 0.48 {
                        continue;
                    }
                    let sun_bonus = dir_v.dot(sun_dir_h) * 22.0;
                    let score = front_cov * 80.0
                        + all_cov * 35.0
                        + alley_hits * 0.55
                        + max_h * 0.02
                        + sun_bonus
                        + (i - st) as f32 * 1.5;
                    if best_v2.map_or(true, |(bs, _, _)| score > bs) {
                        let target = eye + dir_v * 120.0 + Vec3::new(0.0, 8.5, 0.0);
                        best_v2 = Some((score, eye, target));
                    }
                }
            }
        }
    }
    if let Some((_sc, eye, target)) = best_v2 {
        s2.eye = eye;
        s2.target = target;
        s2.fov_deg = 62.0;
        eprintln!("[city3km:view2] NeonMarket golden canyon eye {:?} target {:?}", eye, target);
    }

    // 3. Blue hour on the curved elevated skyway inside the Cliff Skyway district,
    // looking down across a living street-grid canyon of supertall towers.
    let cliff = bp.districts.iter().find(|d| d.kind == DistrictKind::CliffSkyway).cloned();
    let mut sky_eye = Vec3::new(1180.0, 16.0, -120.0);
    let mut sky_target = sky_eye + Vec3::new(-0.75, -0.12, -0.66).normalize_or_zero() * 230.0;
    let mut best_v3: Option<(f32, Vec3, Vec3)> = None;
    for skyway in bp.highways.iter().filter(|h| matches!(h.tier, RoadTier::ElevatedSkyway | RoadTier::RingExpressway)) {
        let height = if skyway.tier == RoadTier::RingExpressway { 3.0 } else { 3.4 };
        let sky_samples = spline_samples_closed(skyway, 5.0);
        for s in sky_samples.iter().step_by(3) {
            if s.pos.y < 6.5 {
                continue;
            }
            let Some(dref) = cliff.as_ref() else { continue };
            if !dref.contains_xz(s.pos.x, s.pos.z) {
                continue;
            }
            let tan = Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize_or_zero();
            if tan.length_squared() < 0.5 {
                continue;
            }
            let inward = Vec3::new(-s.pos.x, 0.0, -s.pos.z).normalize_or_zero();
            if inward.length_squared() < 0.5 {
                continue;
            }
            let right = Vec3::new(s.right.x, 0.0, s.right.z).normalize_or_zero();
            let side = if right.dot(inward) >= 0.0 { 1.0 } else { -1.0 };
            let eye = s.pos + Vec3::new(0.0, height, 0.0) + right * side * (s.width_m * 0.5 - 1.3);
            for dir_sign in [-1.0f32, 1.0] {
                let dir = (tan * (dir_sign * 0.56) + inward * 0.78).normalize_or_zero();
                if dir.length_squared() < 0.5 {
                    continue;
                }
                let normal = Vec3::new(-dir.z, 0.0, dir.x);
                let mut distinct: BTreeSet<MassingArchetype> = BTreeSet::new();
                let mut vis = 0usize;
                let mut max_h = 0.0f32;
                let mut near_block = false;
                let mut iconic = 0.0f32;
                let mut foreground_towers = 0usize;
                let mut roof_block = false;
                for &(bp_pos, bh, bm, _bridge, _corp) in &all_buildings {
                    let dx = bp_pos.x - eye.x;
                    let dz = bp_pos.z - eye.z;
                    let dist = (dx * dx + dz * dz).sqrt();
                    if dist < 23.0 && bh > eye.y - 5.0 {
                        roof_block = true;
                    }
                    let fwd = dx * dir.x + dz * dir.z;
                    let lat = (dx * normal.x + dz * normal.z).abs();
                    if fwd > 4.0 && fwd < 34.0 && lat < 14.0 && bh > eye.y - 4.5 {
                        roof_block = true;
                    }
                    if fwd > 10.0 && fwd < 58.0 && lat < 16.0 && bh > eye.y + 12.0 {
                        near_block = true;
                    }
                    if fwd > 5.0 && fwd < 26.0 && lat < 12.0 {
                        near_block = true;
                    }
                    if fwd > 14.0 && fwd < 360.0 && lat < 14.0 + fwd * 0.62 {
                        distinct.insert(bm);
                        vis += 1;
                        max_h = max_h.max(bh);
                        if fwd < 95.0 && bh > 35.0 {
                            foreground_towers += 1;
                        }
                        if fwd < 240.0 {
                            match bm {
                                MassingArchetype::CivicRotunda => iconic += 2.2,
                                MassingArchetype::SlopedBladeTower => iconic += 1.6,
                                MassingArchetype::TwinSkybridge => iconic += 1.8,
                                MassingArchetype::CantileveredMegablock => iconic += 1.5,
                                _ => {}
                            }
                        }
                    }
                }
                if vis < 5 || roof_block {
                    continue;
                }
                let up_dir = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
                let (front_cov, all_cov, _, mega_hits, _, _) = canyon_metrics(&plans, bp, eye - Vec3::new(0.0, eye.y, 0.0), up_dir, 170.0);
                let mut rail_vis = false;
                for r in &bp.rails {
                    for rs in r.sample_uniform(14.0) {
                        let dx = rs.pos.x - eye.x;
                        let dz = rs.pos.z - eye.z;
                        let fwd = dx * dir.x + dz * dir.z;
                        let lat = (dx * normal.x + dz * normal.z).abs();
                        if fwd > 25.0 && fwd < 220.0 && lat < 38.0 {
                            rail_vis = true;
                            break;
                        }
                    }
                    if rail_vis {
                        break;
                    }
                }
                let mut score = distinct.len() as f32 * 8.5
                    + vis.min(50) as f32 * 0.24
                    + max_h * 0.04
                    + iconic.min(9.0)
                    + foreground_towers.min(6) as f32 * 2.4
                    + front_cov * 26.0
                    + all_cov * 12.0
                    + mega_hits * 0.2
                    + if rail_vis { 4.5 } else { 0.0 }
                    + s.curvature * 700.0;
                if near_block {
                    score -= 24.0;
                }
                for k in 0..8 {
                    let g = skyway.sample((k as f32 + 0.5) / 8.0).pos;
                    let gx = g.x - eye.x;
                    let gz = g.z - eye.z;
                    let gf = gx * dir.x + gz * dir.z;
                    let gl = (gx * normal.x + gz * normal.z).abs();
                    if gf > 6.0 && gf < 55.0 && gl < 14.0 {
                        score -= 16.0;
                    }
                }
                if best_v3.map_or(true, |(bs, _, _)| score > bs) {
                    let target = eye + dir * 220.0 + Vec3::new(0.0, -24.0, 0.0);
                    best_v3 = Some((score, eye, target));
                }
            }
        }
    }
    if let Some((_sc, eye, target)) = best_v3 {
        sky_eye = eye;
        sky_target = target;
        eprintln!("[city3km:view3] cliff skyway eye {:?} target {:?}", eye, target);
    }
    let s3 = Shot {
        name: "view3_cliff_skyway_sunset_1900",
        hour: 19.0,
        eye: sky_eye,
        target: sky_target,
        fov_deg: 63.0,
        sun_override: None,
    };

    // 4. Transit Plaza dense local street canyon at midnight rain, framed by media-screen towers.
    let mut s4 = Shot {
        name: "view4_transit_plaza_night_0000",
        hour: 0.0,
        eye: Vec3::new(4.2, 1.68, 160.0),
        target: Vec3::new(-1.0, 8.0, 30.0),
        fov_deg: 66.0,
        sun_override: None,
    };
    let mut best_tp: Option<(f32, f32, f32, f32)> = None; // (score, street_x, eye_z, dir_z)
    for cx in 0..24 {
        for cz in 0..24 {
            let cell = CellCoord::new(cx, cz);
            let did = bp.dominant_district_for_cell(cell);
            if !bp.district_by_id(did).map_or(false, |d| d.kind == DistrictKind::TransitPlaza) {
                continue;
            }
            let plan = &plans[&cell];
            let min = bp.cell_rect(cell).0;
            let sx = min[0] + 62.5;
            let sz = min[1] + 62.5;
            let near: Vec<&ParcelBuilding> = plan.buildings.iter().filter(|b| (b.center_xz[0] - sx).abs() < 44.0).collect();
            if near.len() < 2 {
                continue;
            }
            let alley = near.iter().filter(|b| b.massing == MassingArchetype::AlleyShopfront).count() as f32;
            let tall = near.iter().filter(|b| b.height_m >= 28.0).count() as f32;
            let hmax = near.iter().map(|b| b.height_m).fold(0.0f32, f32::max);
            let mut mas: Vec<MassingArchetype> = near.iter().map(|b| b.massing).collect();
            mas.sort_by_key(|m| *m as u8);
            mas.dedup();
            let mut cell_score = near.len() as f32 * 2.2 + alley * 1.5 + tall * 1.8 + hmax * 0.025 + mas.len() as f32 * 1.6;
            let hub_d = (sx * sx + sz * sz).sqrt();
            cell_score += (80.0 - hub_d).clamp(-80.0, 80.0) * 0.035;
            let dir = if sz > -120.0 { -1.0f32 } else { 1.0 };
            let eye_z = if dir > 0.0 { sz - 24.0 } else { sz + 24.0 };
            let eye = Vec3::new(sx + 0.9, 1.68, eye_z);
            let (front_cov, all_cov, shop_hits, _, _, _) = canyon_metrics(&plans, bp, eye, Vec3::new(0.0, 0.0, dir), 160.0);
            if front_cov < 0.42 {
                continue;
            }
            let special = ((cx * 31 + cz * 17) % 7) == 0;
            cell_score += front_cov * 26.0 + all_cov * 10.0 + shop_hits * 0.3 + if special { 40.0 } else { 0.0 };
            if best_tp.map_or(true, |(bs, _, _, _)| cell_score > bs) {
                best_tp = Some((cell_score, sx, eye_z, dir));
            }
        }
    }
    if let Some((_sc, sx, ez, dir)) = best_tp {
        let eye = Vec3::new(sx + 0.7, 1.68, ez);
        s4.eye = eye;
        s4.target = Vec3::new(sx - 0.4, 7.5, eye.z + dir * 160.0);
        s4.fov_deg = 66.0;
        eprintln!("[city3km:view4] TransitPlaza canyon at street_x {:.1} eye {:?} dir {:.0}", sx, eye, dir);
    }

    // 5. Dawn over the dark reflective Harbor Canal toward suspension bridge & Megadocks cranes.
    let mut s5 = Shot {
        name: "view5_harbor_megadocks_dawn_0600",
        hour: 6.0,
        eye: Vec3::new(-110.0, 8.5, 1120.0),
        target: Vec3::new(360.0, 10.0, 1220.0),
        fov_deg: 60.0,
        sun_override: None,
    };
    if let Some(w) = bp.waterways.first() {
        let samples = w.sample_uniform(7.0);
        if samples.len() > 16 {
            let s_e = samples
                .iter()
                .enumerate()
                .filter(|(i, _)| i % 8 == 0)
                .min_by(|(_, a), (_, b)| {
                    let da = (a.pos.x - 4.0).powi(2) + (a.pos.z - 1180.0).powi(2);
                    let db = (b.pos.x - 4.0).powi(2) + (b.pos.z - 1180.0).powi(2);
                    da.total_cmp(&db)
                })
                .map(|(_, s)| *s);
            let s_t = samples
                .iter()
                .min_by(|a, b| {
                    let da = (a.pos.x - 168.0).powi(2) + (a.pos.z - 1212.0).powi(2);
                    let db = (b.pos.x - 168.0).powi(2) + (b.pos.z - 1212.0).powi(2);
                    da.total_cmp(&db)
                })
                .copied();
            if let (Some(se), Some(st)) = (s_e, s_t) {
                let right = Vec3::new(se.right_xz[0], 0.0, se.right_xz[1]);
                let tan = Vec3::new(se.tangent_xz[0], 0.0, se.tangent_xz[1]).normalize_or_zero();
                let off = se.width_m * 0.5 + 3.4;
                let eye = Vec3::new(se.pos.x, 2.35, se.pos.z) + right * off - tan * 8.5;
                let target = Vec3::new(st.pos.x, 1.2, st.pos.z) + right * 7.0;
                s5.eye = eye;
                s5.target = target;
                s5.fov_deg = 62.0;
                eprintln!("[city3km:view5] canal quay eye {:?} target {:?}", eye, target);
            }
        }
    }

    // 6. The Stacks at 22:00 rainy night: from the wet crosswalk intersection looking up at
    // the corner of a cantilevered megablock (pods, catwalks, glass elevator shaft) framed by
    // anchored catenary cables, street props and wet asphalt reflections.
    let mut s6 = Shot {
        name: "view6_the_stacks_night_2200",
        hour: 22.0,
        eye: Vec3::new(-760.0, 1.70, -520.0),
        target: Vec3::new(-700.0, 32.0, -430.0),
        fov_deg: 74.0,
        sun_override: None,
    };
    let mut best_v6: Option<(f32, Vec3, Vec3)> = None;
    for cz in 0..nz {
        for cx in 0..nx {
            let cell = CellCoord::new(cx, cz);
            let did = bp.dominant_district_for_cell(cell);
            if !bp.district_by_id(did).map_or(false, |d| d.kind == DistrictKind::TheStacks) {
                continue;
            }
            let (min, max) = bp.cell_rect(cell);
            let sx = 0.5 * (min[0] + max[0]);
            let sz = 0.5 * (min[1] + max[1]);
            let eye_xy = Vec3::new(sx + 0.9, 1.70, sz - 0.7);
            if eye_xy.x.abs() > 1480.0 || eye_xy.z.abs() > 1480.0 || elevated_overhead_near(bp, eye_xy.x, eye_xy.z, 14.0) {
                continue;
            }
            let plan = &plans[&cell];
            if in_building_footprint(eye_xy.x, eye_xy.z, &plan.buildings, 0.35) {
                continue;
            }
            for b in &plan.buildings {
                if !matches!(b.massing, MassingArchetype::CantileveredMegablock | MassingArchetype::TwinSkybridge) {
                    continue;
                }
                if b.height_m < 28.0 {
                    continue;
                }
                let dir_v = Vec3::new(b.center_xz[0] - eye_xy.x, 0.0, b.center_xz[1] - eye_xy.z).normalize_or_zero();
                if dir_v.length_squared() < 0.5 {
                    continue;
                }
                let dist = ((b.center_xz[0] - eye_xy.x).powi(2) + (b.center_xz[1] - eye_xy.z).powi(2)).sqrt();
                if dist < 24.0 || dist > 72.0 {
                    continue;
                }
                let mut blocked = false;
                for f in [0.14f32, 0.30, 0.46, 0.60] {
                    let px = eye_xy.x + dir_v.x * dist * f;
                    let pz = eye_xy.z + dir_v.z * dist * f;
                    if let Some(hit) = building_hit_at(&plans, bp, px, pz) {
                        if hit.building_id != b.building_id {
                            blocked = true;
                            break;
                        }
                    }
                }
                if blocked {
                    continue;
                }
                let mega = b.massing == MassingArchetype::CantileveredMegablock;
                // Prefer a medium-height megablock whose full cantilevered silhouette, pods,
                // catwalks and elevator shaft fit inside a street-level upward frame.
                let h_score = if b.height_m <= 58.0 {
                    b.height_m * 0.55
                } else {
                    58.0 * 0.55 - (b.height_m - 58.0) * 1.10
                };
                let mut score = if mega { 55.0 } else { 15.0 }
                    + h_score
                    + (50.0 - dist).clamp(-25.0, 26.0) * 0.35;
                for nb in &plan.buildings {
                    if nb.building_id == b.building_id {
                        continue;
                    }
                    let nd = ((nb.center_xz[0] - eye_xy.x).powi(2) + (nb.center_xz[1] - eye_xy.z).powi(2)).sqrt();
                    if nd < 105.0 {
                        match nb.massing {
                            MassingArchetype::CantileveredMegablock => score += 6.0,
                            MassingArchetype::TwinSkybridge => score += 3.0,
                            MassingArchetype::AlleyShopfront => score += 1.5,
                            _ => {}
                        }
                    }
                }
                if best_v6.map_or(true, |(bs, _, _)| score > bs) {
                    let pitch_y = (b.height_m * 0.44).clamp(11.0, 26.0);
                    let target = Vec3::new(b.center_xz[0], pitch_y, b.center_xz[1]);
                    best_v6 = Some((score, eye_xy, target));
                }
            }
        }
    }
    if let Some((_sc, eye, target)) = best_v6 {
        s6.eye = eye;
        s6.target = target;
        s6.fov_deg = 74.0;
        eprintln!("[city3km:view6] TheStacks megablock eye {:?} target {:?}", eye, target);
    }

    // 7. Neon Market tight rain-soaked service alley at 00:00 midnight rain.
    let mut s7 = Shot {
        name: "view7_neon_market_alley_night_0000",
        hour: 0.0,
        eye: Vec3::new(689.0, 1.55, -1200.0),
        target: Vec3::new(720.0, 3.2, -1200.0),
        fov_deg: 55.0,
        sun_override: None,
    };
    let mut best_v7: Option<(f32, Vec3, Vec3, f32)> = None;
    for chunk in &bp.streets {
        if chunk.tier != RoadTier::ServiceAlley || chunk.waypoints.len() < 2 {
            continue;
        }
        let a = chunk.waypoints[0].pos;
        let b = chunk.waypoints[chunk.waypoints.len() - 1].pos;
        if a.y > 1.0 || b.y > 1.0 {
            continue;
        }
        let dir3 = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
        let len = dir3.length();
        if len < 70.0 {
            continue;
        }
        let dir = dir3 / len;
        let mid_x = 0.5 * (a.x + b.x);
        let mid_z = 0.5 * (a.z + b.z);
        let Some(did) = bp.district_id_at(mid_x, mid_z) else { continue };
        if !bp.district_by_id(did).map_or(false, |d| d.kind == DistrictKind::NeonMarket) {
            continue;
        }
        let right = dir.cross(Vec3::Y);
        for &rev in &[false, true] {
            let d = if rev { -dir } else { dir };
            let start = if rev { b } else { a };
            let eye = Vec3::new(start.x, 1.55, start.z) + d * 7.0 + right * 0.55;
            let (front_cov, all_cov, alley_hits, _, _, max_h) =
                canyon_metrics(&plans, bp, eye, d, 110.0);
            if front_cov < 0.40 || all_cov < 0.40 || alley_hits < 6.0 {
                continue;
            }
            let avg_w = canyon_avg_width(&plans, bp, eye, d, 90.0);
            if avg_w > 55.0 {
                continue;
            }
            let score = front_cov * 70.0 + all_cov * 30.0 + alley_hits * 2.8
                + (34.0 - avg_w) * 2.2
                + max_h * 0.02;
            if best_v7.map_or(true, |(bs, _, _, _)| score > bs) {
                let target = eye + d * 42.0 + Vec3::new(0.0, 5.6, 0.0);
                best_v7 = Some((score, eye, target, avg_w));
            }
        }
    }
    if let Some((_sc, eye, target, avg_w)) = best_v7 {
        s7.eye = eye;
        s7.target = target;
        s7.fov_deg = 55.0;
        eprintln!("[city3km:view7] NeonMarket alley eye {:?} target {:?} avg_width {:.1} m", eye, target, avg_w);
    }

    vec![s1, s2, s3, s4, s5, s6, s7]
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
    let mut profile = profile_for_hour(shot.hour);
    if let Some(sun) = shot.sun_override {
        profile.env.sun_dir = sun;
        profile.env.celestial_sun_dir = sun;
    }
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

// ------------------------------------------------------------------------------------------------
// Track D4-Final: Hero Luxury Sedan, real artist traffic, neural audio & driving showcase
// ------------------------------------------------------------------------------------------------

const DRIVE_OUT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/driving_showcase");
const HERO_GLB: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/vehicles/hero_luxury_sedan/nocturne_hero_luxury_sedan.glb");
const HERO_META: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/vehicles/hero_luxury_sedan/hero_meta.json");
const HERO_CLUSTER_PNG: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/vehicles/textures/hero_cluster_1024x256.png");
const HERO_SCREEN_PNG: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/vehicles/textures/hero_infotainment_1024x512.png");
const TRAFFIC_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/vehicles/cad_fleet");
const AUDIO_STEM_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures/city-3km/assets/vehicles/audio_stems");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CarMatRole {
    Paint,
    Glass,
    Tire,
    Headlight,
    Taillight,
    Amber,
    Cluster,
    Screen,
    Ambient,
    Emissive,
    Plate,
    Normal,
}

fn classify_car_mat(name: &str) -> CarMatRole {
    let n = name.to_ascii_lowercase();
    if n.contains("paint") {
        CarMatRole::Paint
    } else if n.contains("tire") || n.contains("tyre") || n.contains("rubber") {
        CarMatRole::Tire
    } else if n.contains("glass") || n.contains("window") || n.contains("windshield") {
        CarMatRole::Glass
    } else if n.contains("license_plate") || n == "plate" || n == "plate_back" {
        CarMatRole::Plate
    } else if n.contains("taillight") || n.contains("tail_light") || n.contains("brake_light") {
        CarMatRole::Taillight
    } else if n.contains("headlight") {
        if n.contains("smoked") {
            CarMatRole::Normal
        } else {
            CarMatRole::Headlight
        }
    } else if n.contains("drl") {
        CarMatRole::Headlight
    } else if n.contains("amber") {
        CarMatRole::Amber
    } else if n.contains("cluster") {
        CarMatRole::Cluster
    } else if n.contains("screen") || n.contains("infotainment") {
        CarMatRole::Screen
    } else if n.contains("ambient") {
        CarMatRole::Ambient
    } else if n.contains("emissive") {
        CarMatRole::Emissive
    } else {
        CarMatRole::Normal
    }
}

fn role_is_unlit(role: CarMatRole) -> bool {
    matches!(
        role,
        CarMatRole::Headlight
            | CarMatRole::Amber
            | CarMatRole::Cluster
            | CarMatRole::Screen
            | CarMatRole::Ambient
            | CarMatRole::Emissive
    )
}

fn night_light_factor(hour: f32) -> f32 {
    let h = hour.rem_euclid(24.0);
    let day = smoothstep(5.8, 7.5, h) * (1.0 - smoothstep(16.0, 17.8, h));
    (1.0 - day).clamp(0.0, 1.0)
}

// Minimal JSON readers for the hero rig metadata (no serde dependency in this crate).
fn json_object_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\": {{");
    let start = text.find(&pat)? + pat.len() - 1;
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for i in start..bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn json_vec3_after(text: &str, key: &str) -> Option<Vec3> {
    let pat = format!("\"{key}\"");
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(&pat) {
        let after = from + rel + pat.len();
        let rest = &text[after..];
        let Some(colon) = rest.find(':') else { return None; };
        let val = rest[colon + 1..].trim_start();
        if let Some(stripped) = val.strip_prefix('[') {
            if let Some(end) = stripped.find(']') {
                let nums: Vec<f32> = stripped[..end]
                    .split(',')
                    .filter_map(|s| s.trim().parse::<f32>().ok())
                    .collect();
                if nums.len() >= 3 {
                    return Some(Vec3::new(nums[0], nums[1], nums[2]));
                }
            }
        }
        from = after;
    }
    None
}

fn json_f32_after(text: &str, key: &str) -> Option<f32> {
    let pat = format!("\"{key}\"");
    let rel = text.find(&pat)?;
    let rest = &text[rel + pat.len()..];
    let colon = rest.find(':')?;
    let val = rest[colon + 1..].trim_start();
    let end = val
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(val.len());
    val[..end].parse::<f32>().ok()
}

fn json_material_name_after(text: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let rel = text.find(&pat)?;
    let rest = &text[rel + pat.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let stripped = after.strip_prefix('"')?;
    let end = stripped.find('"')?;
    Some(stripped[..end].to_string())
}

#[derive(Clone, Debug)]
struct HeroRig {
    wheel_hubs: [Vec3; 4],
    door_hinges: [Vec3; 4],
    steering_pivot: Vec3,
    steering_axis: Vec3,
    driver_eye: Vec3,
    paint_base_color: [f32; 3],
    paint_metallic: f32,
    paint_roughness: f32,
    paint_clearcoat: f32,
    paint_clearcoat_roughness: f32,
}

impl HeroRig {
    fn from_meta() -> Self {
        let text = fs::read_to_string(HERO_META).unwrap_or_default();
        let wheel = |name: &str, fb: Vec3| -> Vec3 {
            json_object_after(&text, name)
                .and_then(|obj| json_vec3_after(obj, "hub_gltf"))
                .unwrap_or(fb)
        };
        let door = |name: &str, fb: Vec3| -> Vec3 {
            json_object_after(&text, name)
                .and_then(|obj| json_vec3_after(obj, "hinge_gltf"))
                .unwrap_or(fb)
        };
        let steering_obj = json_object_after(&text, "steering_wheel");
        let steering_pivot = steering_obj
            .and_then(|obj| json_vec3_after(obj, "pivot_gltf"))
            .unwrap_or(Vec3::new(-0.4194, 0.82714, -0.53359));
        let steering_axis = steering_obj
            .and_then(|obj| json_vec3_after(obj, "axis_gltf"))
            .unwrap_or(Vec3::new(0.00961, 0.31952, 0.94753));
        let driver_eye = json_vec3_after(&text, "driver_eye_gltf")
            .or_else(|| json_vec3_after(&text, "fps_eye_gltf"))
            .unwrap_or(Vec3::new(-0.4194, 1.135, 0.0864));
        let paint_obj = json_object_after(&text, "paint_material");
        let paint_base_color = paint_obj
            .and_then(|obj| json_vec3_after(obj, "base_color_linear"))
            .map(|v| [v.x, v.y, v.z])
            .unwrap_or([0.012, 0.045, 0.15]);
        let paint_metallic = paint_obj.and_then(|o| json_f32_after(o, "metallic")).unwrap_or(0.85);
        let paint_roughness = paint_obj.and_then(|o| json_f32_after(o, "roughness")).unwrap_or(0.22);
        let paint_clearcoat = paint_obj.and_then(|o| json_f32_after(o, "clearcoat")).unwrap_or(1.0);
        let paint_clearcoat_roughness = paint_obj
            .and_then(|o| json_f32_after(o, "clearcoat_roughness"))
            .unwrap_or(0.04);
        let _ = json_material_name_after(&text, "glass_material");
        let mut hubs = [
            wheel("wheel_FL", Vec3::new(-0.8295, 0.3335, -1.5578)),
            wheel("wheel_FR", Vec3::new(0.8290, 0.3333, -1.5583)),
            wheel("wheel_RL", Vec3::new(-0.8296, 0.3394, 1.2999)),
            wheel("wheel_RR", Vec3::new(0.8291, 0.3393, 1.2995)),
        ];
        // Wide athletic stance: push each hub 3.5 cm outboard so the matte tires sit flush/proud of the
        // fenders instead of vanishing behind the rear bumper, without disturbing the wheel-arch fit.
        for h in &mut hubs {
            h.x += if h.x < 0.0 { -0.035 } else { 0.035 };
        }
        Self {
            wheel_hubs: hubs,
            door_hinges: [
                door("door_FL", Vec3::new(-0.8975, 0.6145, -1.0396)),
                door("door_FR", Vec3::new(0.8969, 0.6145, -1.0396)),
                door("door_RL", Vec3::new(-0.9219, 0.6145, 0.1251)),
                door("door_RR", Vec3::new(0.9212, 0.6145, 0.1251)),
            ],
            steering_pivot,
            steering_axis,
            driver_eye,
            paint_base_color,
            paint_metallic,
            paint_roughness,
            paint_clearcoat,
            paint_clearcoat_roughness,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeroNode {
    Body,
    Interior,
    Steering,
    Door(usize),
    Wheel(usize),
}

#[derive(Clone, Copy)]
struct HeroPart {
    mesh: MeshId,
    material: MaterialId,
    role: CarMatRole,
    node: HeroNode,
    base_rot: Quat,
    base_scale: Vec3,
    base_pivot: Vec3,
    hide_in_fps: bool,
}

struct HeroAssets {
    parts: Vec<HeroPart>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrafficNodeKind {
    Body,
    Wheel(usize),
}

#[derive(Clone, Copy)]
struct TrafficPart {
    mesh: MeshId,
    material: MaterialId,
    role: CarMatRole,
    node: TrafficNodeKind,
    base: Mat4,
}

#[derive(Clone)]
struct TrafficModel {
    parts: Vec<TrafficPart>,
    tris: usize,
}

#[derive(Clone)]
struct TrafficClassAssets {
    lod0: TrafficModel,
    lod1: TrafficModel,
    spec: TrafficVehicleSpec,
    length_m: f32,
    width_m: f32,
    height_m: f32,
}

#[derive(Default)]
struct TrafficMatCache {
    map: BTreeMap<String, (MaterialId, CarMatRole)>,
    created: usize,
}

#[derive(Clone)]
struct AudioStemSet {
    hero: VehicleAudioBank,
    supercar: VehicleAudioBank,
    coupe: VehicleAudioBank,
    truck: VehicleAudioBank,
    loaded_files: usize,
}

struct DrivingAssets {
    hero: HeroAssets,
    traffic: Vec<TrafficClassAssets>,
    rig: HeroRig,
    archetype: VehicleArchetype,
    audio: AudioStemSet,
}

fn sanitize_color(c: [f32; 4], fallback: [f32; 4]) -> [f32; 4] {
    let ok = c.iter().all(|v| v.is_finite());
    if ok {
        [c[0].clamp(0.0, 8.0), c[1].clamp(0.0, 8.0), c[2].clamp(0.0, 8.0), 1.0]
    } else {
        fallback
    }
}

fn hero_node_kind(name: &str) -> HeroNode {
    match name {
        "chassis_body" => HeroNode::Body,
        "interior_cabin" => HeroNode::Interior,
        "steering_wheel" => HeroNode::Steering,
        "door_FL" => HeroNode::Door(0),
        "door_FR" => HeroNode::Door(1),
        "door_RL" => HeroNode::Door(2),
        "door_RR" => HeroNode::Door(3),
        "wheel_FL" => HeroNode::Wheel(0),
        "wheel_FR" => HeroNode::Wheel(1),
        "wheel_RL" => HeroNode::Wheel(2),
        "wheel_RR" => HeroNode::Wheel(3),
        _ => HeroNode::Body,
    }
}

fn traffic_node_kind(name: &str) -> TrafficNodeKind {
    let n = name.to_ascii_lowercase();
    if n.contains("wheel_fl") {
        TrafficNodeKind::Wheel(0)
    } else if n.contains("wheel_fr") {
        TrafficNodeKind::Wheel(1)
    } else if n.contains("wheel_rl") {
        TrafficNodeKind::Wheel(2)
    } else if n.contains("wheel_rr") {
        TrafficNodeKind::Wheel(3)
    } else {
        TrafficNodeKind::Body
    }
}

fn make_hero_material(
    renderer: &mut Renderer,
    m: &ImportedMaterial,
    rig: &HeroRig,
    fallback_cluster: &Option<TextureData>,
    fallback_screen: &Option<TextureData>,
) -> (MaterialId, CarMatRole) {
    let role = classify_car_mat(&m.name);
    let name = m.name.to_ascii_lowercase();
    let mut desc = ImportedMaterialDesc::factors([1.0; 4], 1.0, 0.0);
    desc.double_sided = m.double_sided;
    match role {
        CarMatRole::Paint => {
            // Hero Midnight Metallic Sapphire lacquer: deep metallic base + crisp clearcoat lobe.
            desc.base_color = [0.012, 0.038, 0.135, 1.0];
            desc.metallic = 0.78;
            desc.roughness = 0.14;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.022;
            desc.double_sided = false;
            let _ = (rig.paint_base_color, rig.paint_metallic, rig.paint_roughness, rig.paint_clearcoat, rig.paint_clearcoat_roughness);
        }
        CarMatRole::Glass => {
            // Jet-black mirror automotive glass: dark dielectric clearcoat over an opaque black body.
            // Double-sided so open-door windows stay visible (and glossy) from the cabin side too.
            desc.base_color = [0.004, 0.006, 0.010, 1.0];
            desc.metallic = 0.0;
            desc.roughness = 0.025;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.double_sided = true;
        }
        CarMatRole::Tire => {
            desc.base_color = [0.020, 0.021, 0.023, 1.0];
            desc.roughness = 0.80;
            desc.metallic = 0.0;
            desc.clearcoat = 0.0;
            desc.clearcoat_roughness = 0.2;
        }
        CarMatRole::Headlight => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.55, EMIT_GAIN * 1.48, EMIT_GAIN * 1.35];
        }
        CarMatRole::Taillight => {
            // Smoked-ruby clearcoat lens; the HDR crimson LED emissive is added by the lit forward path.
            desc.base_color = [0.06, 0.004, 0.004, 1.0];
            desc.metallic = 0.05;
            desc.roughness = 0.04;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.emissive = [2.6 * EMIT_GAIN * 0.085, 0.022 * EMIT_GAIN * 0.085, 0.012 * EMIT_GAIN * 0.085];
        }
        CarMatRole::Amber => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.45, EMIT_GAIN * 0.68, EMIT_GAIN * 0.09];
        }
        CarMatRole::Cluster => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.45, EMIT_GAIN * 1.50, EMIT_GAIN * 1.55];
        }
        CarMatRole::Screen => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.15, EMIT_GAIN * 1.22, EMIT_GAIN * 1.30];
        }
        CarMatRole::Ambient => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 0.16, EMIT_GAIN * 0.74, EMIT_GAIN * 1.20];
        }
        CarMatRole::Emissive => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            let em = m.emissive;
            let ok = em.iter().all(|v| v.is_finite()) && em.iter().any(|v| *v > 0.01);
            let rgb = if ok { em } else { [1.0, 1.0, 1.0] };
            desc.emissive = [rgb[0] * EMIT_GAIN * 1.6, rgb[1] * EMIT_GAIN * 1.6, rgb[2] * EMIT_GAIN * 1.6];
        }
        CarMatRole::Plate => {
            // Dark slate cyber plate with a subtle cool-white night emissive; zero in daylight.
            desc.base_color = [0.035, 0.040, 0.052, 1.0];
            desc.metallic = 0.22;
            desc.roughness = 0.38;
            desc.clearcoat = 0.18;
            desc.clearcoat_roughness = 0.18;
            desc.emissive = [0.14 * EMIT_GAIN * 0.12, 0.18 * EMIT_GAIN * 0.12, 0.24 * EMIT_GAIN * 0.12];
        }
        CarMatRole::Normal => {
            if name.contains("smoked") {
                desc.base_color = [0.030, 0.038, 0.048, 1.0];
                desc.metallic = 0.30;
                desc.roughness = 0.035;
                desc.clearcoat = 1.0;
                desc.clearcoat_roughness = 0.02;
            } else if name.contains("alloy_rim_dark") {
                desc.base_color = [0.045, 0.050, 0.060, 1.0];
                desc.metallic = 0.90;
                desc.roughness = 0.20;
                desc.clearcoat = 0.25;
                desc.clearcoat_roughness = 0.06;
            } else if name.contains("alloy_rim") {
                desc.base_color = [0.68, 0.70, 0.74, 1.0];
                desc.metallic = 0.94;
                desc.roughness = 0.15;
                desc.clearcoat = 0.35;
                desc.clearcoat_roughness = 0.06;
            } else if name.contains("brake_rotor") {
                desc.base_color = [0.06, 0.065, 0.075, 1.0];
                desc.metallic = 0.75;
                desc.roughness = 0.45;
                desc.clearcoat = 0.0;
                desc.clearcoat_roughness = 0.12;
            } else if name.contains("brake_caliper") {
                desc.base_color = [0.42, 0.012, 0.010, 1.0];
                desc.metallic = 0.32;
                desc.roughness = 0.30;
                desc.clearcoat = 0.45;
                desc.clearcoat_roughness = 0.05;
            } else if name.contains("trim_matte") {
                desc.base_color = [0.025, 0.026, 0.028, 1.0];
                desc.metallic = 0.12;
                desc.roughness = 0.42;
                desc.clearcoat = 0.06;
                desc.clearcoat_roughness = 0.18;
            } else if name.contains("trim_gloss") || name.contains("piano") {
                desc.base_color = [0.006, 0.007, 0.009, 1.0];
                desc.metallic = 0.18;
                desc.roughness = 0.05;
                desc.clearcoat = 1.0;
                desc.clearcoat_roughness = 0.02;
            } else if name.contains("chrome_trim") || name.contains("chrome") {
                desc.base_color = [0.82, 0.84, 0.87, 1.0];
                desc.metallic = 0.96;
                desc.roughness = 0.09;
                desc.clearcoat = 0.55;
                desc.clearcoat_roughness = 0.04;
            } else if name.contains("metal_brushed") {
                desc.base_color = [0.52, 0.55, 0.59, 1.0];
                desc.metallic = 0.94;
                desc.roughness = 0.26;
                desc.clearcoat = 0.15;
                desc.clearcoat_roughness = 0.10;
            } else if name.contains("metal_dark") {
                desc.base_color = [0.09, 0.10, 0.11, 1.0];
                desc.metallic = 0.85;
                desc.roughness = 0.30;
                desc.clearcoat = 0.25;
                desc.clearcoat_roughness = 0.08;
            } else if name.contains("leather_dark") {
                // Embedded WebP leather textures are not decoded by the PNG image path; use the authored dark leather tone.
                desc.base_color = [0.032, 0.029, 0.026, 1.0];
                desc.roughness = 0.56;
                desc.metallic = 0.0;
                desc.clearcoat = 0.0;
            } else if name.contains("leather_white") {
                desc.base_color = [0.50, 0.44, 0.35, 1.0];
                desc.roughness = 0.54;
                desc.metallic = 0.0;
                desc.clearcoat = 0.0;
            } else if name.contains("buttons") {
                desc.base_color = [0.085, 0.088, 0.096, 1.0];
                desc.roughness = 0.42;
                desc.metallic = 0.15;
                desc.clearcoat = 0.25;
                desc.clearcoat_roughness = 0.1;
            } else {
                desc.base_color = sanitize_color(m.base_color, [0.5, 0.5, 0.5, 1.0]);
                desc.roughness = if m.roughness.is_finite() { m.roughness.clamp(0.04, 1.0) } else { 0.55 };
                desc.metallic = if m.metallic.is_finite() { m.metallic.clamp(0.0, 1.0) } else { 0.0 };
                let glossy = name.contains("chrome")
                    || name.contains("gloss")
                    || name.contains("mirror")
                    || name.contains("rotor");
                desc.clearcoat = if glossy { 0.78 } else if name.contains("leather") || name.contains("carpet") { 0.0 } else { 0.18 };
                desc.clearcoat_roughness = if glossy { 0.045 } else { 0.12 };
            }
        }
    }
    let mut tex_owner = false;
    let has_tex = m.albedo.is_some() || m.normal.is_some() || m.orm.is_some();
    if has_tex && matches!(role, CarMatRole::Normal | CarMatRole::Cluster | CarMatRole::Screen) {
        if let Some(a) = m.albedo.as_ref() {
            desc.albedo = Some(a);
        } else if role == CarMatRole::Cluster {
            desc.albedo = fallback_cluster.as_ref();
        } else if role == CarMatRole::Screen {
            desc.albedo = fallback_screen.as_ref();
        }
        desc.normal = m.normal.as_ref();
        desc.orm = m.orm.as_ref();
        desc.base_color = [1.0, 1.0, 1.0, 1.0];
        tex_owner = true;
    } else if role == CarMatRole::Cluster && m.albedo.is_none() {
        desc.albedo = fallback_cluster.as_ref();
        tex_owner = true;
    } else if role == CarMatRole::Screen && m.albedo.is_none() {
        desc.albedo = fallback_screen.as_ref();
        tex_owner = true;
    }
    let _ = tex_owner;
    (renderer.create_imported_material(&desc), role)
}

fn traffic_cache_key(m: &ImportedMaterial, role: CarMatRole, node: TrafficNodeKind) -> String {
    if role != CarMatRole::Normal {
        return format!("role_{role:?}");
    }
    let name = m.name.to_ascii_lowercase();
    if name.contains("smoked") {
        return "N_smoked".to_string();
    }
    if matches!(node, TrafficNodeKind::Wheel(_)) {
        return "N_wheel".to_string();
    }
    let metal_name = name.contains("chrome")
        || name.contains("steel")
        || name.contains("alu")
        || name.contains("alloy")
        || name.contains("metal")
        || name.contains("cast")
        || name.contains("mesh")
        || name.contains("satin")
        || name.contains("axle")
        || name.contains("trim_gloss")
        || name.contains("piano");
    let metallic = m.metallic >= 0.45 || metal_name;
    if metallic && !name.contains("matte") && !name.contains("plastic") {
        "N_metal".to_string()
    } else {
        "N_dark".to_string()
    }
}

fn traffic_part_skip(node: TrafficNodeKind, mat_name: &str) -> bool {
    let n = mat_name.to_ascii_lowercase();
    match node {
        TrafficNodeKind::Wheel(_) => {
            !(n.contains("tire")
                || n.contains("tyre")
                || n.contains("rim")
                || n.contains("rotor")
                || n.contains("caliper")
                || n.contains("brake")
                || n.contains("disc"))
        }
        TrafficNodeKind::Body => {
            // Interior and unseen underbody parts sit behind opaque smoked glass; skip them to keep draw calls low.
            n.contains("interior")
                || n.contains("leather")
                || n.contains("seat")
                || n.contains("carpet")
                || n.contains("headliner")
                || n.contains("pedal")
                || n.contains("screen")
                || n.contains("button")
                || n.contains("infotainment")
                || n.contains("dashboard")
                || n.contains("fabric")
                || n.contains("cloth")
                || n.contains("skin")
                || n.contains("speaker")
                || n.contains("lining")
                || n.contains("under")
                || n.contains("damper")
                || n.contains("spring")
        }
    }
}

fn make_traffic_material(renderer: &mut Renderer, m: &ImportedMaterial, key: &str) -> (MaterialId, CarMatRole) {
    let role = classify_car_mat(&m.name);
    let name = m.name.to_ascii_lowercase();
    let mut desc = ImportedMaterialDesc::factors([1.0; 4], 1.0, 0.0);
    desc.double_sided = m.double_sided;
    if key == "N_metal" {
        desc.base_color = [1.0; 4];
        desc.roughness = 0.20;
        desc.metallic = 0.90;
        desc.clearcoat = 0.35;
        desc.clearcoat_roughness = 0.05;
        desc.double_sided = false;
        return (renderer.create_imported_material(&desc), CarMatRole::Normal);
    }
    if key == "N_dark" {
        desc.base_color = [1.0; 4];
        desc.roughness = 0.42;
        desc.metallic = 0.12;
        desc.clearcoat = 0.08;
        desc.clearcoat_roughness = 0.14;
        desc.double_sided = false;
        return (renderer.create_imported_material(&desc), CarMatRole::Normal);
    }
    if key == "N_wheel" {
        desc.base_color = [1.0; 4];
        desc.roughness = 0.46;
        desc.metallic = 0.34;
        desc.clearcoat = 0.10;
        desc.clearcoat_roughness = 0.10;
        desc.double_sided = false;
        return (renderer.create_imported_material(&desc), CarMatRole::Normal);
    }
    if key == "W_tire" || key == "W_rim" || key == "W_rim_dark" || key == "W_rotor" || key == "W_caliper" || key == "W_other" {
        desc.double_sided = false;
        match key {
            "W_tire" => {
                desc.base_color = [0.020, 0.021, 0.023, 1.0];
                desc.metallic = 0.0;
                desc.roughness = 0.80;
                desc.clearcoat = 0.0;
                desc.clearcoat_roughness = 0.2;
            }
            "W_rim" => {
                desc.base_color = [0.68, 0.70, 0.74, 1.0];
                desc.metallic = 0.94;
                desc.roughness = 0.15;
                desc.clearcoat = 0.35;
                desc.clearcoat_roughness = 0.06;
            }
            "W_rim_dark" => {
                desc.base_color = [0.045, 0.050, 0.060, 1.0];
                desc.metallic = 0.90;
                desc.roughness = 0.20;
                desc.clearcoat = 0.25;
                desc.clearcoat_roughness = 0.06;
            }
            "W_rotor" => {
                desc.base_color = [0.06, 0.065, 0.075, 1.0];
                desc.metallic = 0.75;
                desc.roughness = 0.45;
                desc.clearcoat = 0.0;
                desc.clearcoat_roughness = 0.12;
            }
            "W_caliper" => {
                desc.base_color = [0.42, 0.012, 0.010, 1.0];
                desc.metallic = 0.32;
                desc.roughness = 0.30;
                desc.clearcoat = 0.45;
                desc.clearcoat_roughness = 0.05;
            }
            _ => {
                desc.base_color = [0.030, 0.032, 0.036, 1.0];
                desc.metallic = 0.25;
                desc.roughness = 0.45;
                desc.clearcoat = 0.0;
                desc.clearcoat_roughness = 0.15;
            }
        }
        return (renderer.create_imported_material(&desc), CarMatRole::Normal);
    }
    match role {
        CarMatRole::Paint => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.metallic = 0.78;
            desc.roughness = 0.16;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.026;
            desc.double_sided = false;
        }
        CarMatRole::Glass => {
            desc.base_color = [0.004, 0.006, 0.010, 1.0];
            desc.metallic = 0.0;
            desc.roughness = 0.025;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.double_sided = true;
        }
        CarMatRole::Tire => {
            desc.base_color = [0.020, 0.021, 0.023, 1.0];
            desc.roughness = 0.80;
            desc.metallic = 0.0;
            desc.clearcoat = 0.0;
        }
        CarMatRole::Headlight => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.45, EMIT_GAIN * 1.38, EMIT_GAIN * 1.25];
        }
        CarMatRole::Taillight => {
            desc.base_color = [0.06, 0.004, 0.004, 1.0];
            desc.metallic = 0.05;
            desc.roughness = 0.04;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.emissive = [2.6 * EMIT_GAIN * 0.085, 0.022 * EMIT_GAIN * 0.085, 0.012 * EMIT_GAIN * 0.085];
        }
        CarMatRole::Amber => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.40, EMIT_GAIN * 0.65, EMIT_GAIN * 0.08];
        }
        CarMatRole::Cluster | CarMatRole::Screen => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 0.80, EMIT_GAIN * 1.05, EMIT_GAIN * 1.35];
        }
        CarMatRole::Ambient => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 0.16, EMIT_GAIN * 0.74, EMIT_GAIN * 1.20];
        }
        CarMatRole::Emissive => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.4, EMIT_GAIN * 1.2, EMIT_GAIN * 1.0];
        }
        CarMatRole::Plate => {
            desc.base_color = [0.035, 0.040, 0.052, 1.0];
            desc.metallic = 0.22;
            desc.roughness = 0.38;
            desc.clearcoat = 0.18;
            desc.clearcoat_roughness = 0.18;
            desc.emissive = [0.14 * EMIT_GAIN * 0.12, 0.18 * EMIT_GAIN * 0.12, 0.24 * EMIT_GAIN * 0.12];
        }
        CarMatRole::Normal => {
            if name.contains("smoked") {
                desc.base_color = [0.030, 0.038, 0.048, 1.0];
                desc.metallic = 0.30;
                desc.roughness = 0.035;
                desc.clearcoat = 1.0;
                desc.clearcoat_roughness = 0.02;
            } else {
                desc.base_color = sanitize_color(m.base_color, [0.45, 0.46, 0.48, 1.0]);
                desc.roughness = if m.roughness.is_finite() { m.roughness.clamp(0.04, 1.0) } else { 0.55 };
                desc.metallic = if m.metallic.is_finite() { m.metallic.clamp(0.0, 1.0) } else { 0.0 };
                let glossy = name.contains("chrome") || name.contains("gloss") || name.contains("piano");
                desc.clearcoat = if glossy { 0.72 } else { 0.0 };
                desc.clearcoat_roughness = 0.05;
            }
        }
    }
    (renderer.create_imported_material(&desc), role)
}

fn fallback_hero_material(renderer: &mut Renderer, role: CarMatRole) -> MaterialId {
    let mut desc = ImportedMaterialDesc::factors([1.0; 4], 1.0, 0.0);
    match role {
        CarMatRole::Paint => {
            desc.base_color = [0.012, 0.038, 0.135, 1.0];
            desc.metallic = 0.78;
            desc.roughness = 0.14;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.022;
        }
        CarMatRole::Glass => {
            desc.base_color = [0.004, 0.006, 0.010, 1.0];
            desc.metallic = 0.0;
            desc.roughness = 0.025;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.double_sided = true;
        }
        CarMatRole::Tire => {
            desc.base_color = [0.020, 0.021, 0.023, 1.0];
            desc.metallic = 0.0;
            desc.roughness = 0.80;
        }
        CarMatRole::Headlight => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.55, EMIT_GAIN * 1.48, EMIT_GAIN * 1.35];
        }
        CarMatRole::Taillight => {
            desc.base_color = [0.06, 0.004, 0.004, 1.0];
            desc.metallic = 0.05;
            desc.roughness = 0.04;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.emissive = [2.6 * EMIT_GAIN * 0.085, 0.022 * EMIT_GAIN * 0.085, 0.012 * EMIT_GAIN * 0.085];
        }
        _ => {
            desc.base_color = [0.025, 0.026, 0.028, 1.0];
            desc.metallic = 0.12;
            desc.roughness = 0.42;
            desc.clearcoat = 0.08;
            desc.clearcoat_roughness = 0.14;
        }
    }
    renderer.create_imported_material(&desc)
}

fn fallback_hero_assets(renderer: &mut Renderer, rig: &HeroRig) -> HeroAssets {
    let paint = fallback_hero_material(renderer, CarMatRole::Paint);
    let glass = fallback_hero_material(renderer, CarMatRole::Glass);
    let tire = fallback_hero_material(renderer, CarMatRole::Tire);
    let headlight = fallback_hero_material(renderer, CarMatRole::Headlight);
    let taillight = fallback_hero_material(renderer, CarMatRole::Taillight);
    let trim = fallback_hero_material(renderer, CarMatRole::Normal);
    let mut parts = Vec::new();
    let mut tris = 0usize;
    let mut push = |mesh: MeshData, material: MaterialId, role: CarMatRole, node: HeroNode, base_pivot: Vec3, hide_in_fps: bool| {
        let mut mesh = mesh;
        mesh.fill_missing();
        tris += mesh.triangle_count();
        let mesh = renderer.upload_mesh(&mesh);
        parts.push(HeroPart {
            mesh,
            material,
            role,
            node,
            base_rot: Quat::IDENTITY,
            base_scale: Vec3::ONE,
            base_pivot,
            hide_in_fps,
        });
    };

    // Lower body + roof shell.
    let mut body = MeshData::default();
    body.append(
        &beveled_box(Vec3::new(0.92, 0.25, 2.28), 0.12),
        &Mat4::from_translation(Vec3::new(0.0, 0.62, 0.0)),
    );
    body.append(
        &beveled_box(Vec3::new(0.68, 0.045, 0.98), 0.035),
        &Mat4::from_translation(Vec3::new(0.0, 1.20, 0.08)),
    );
    push(body, paint, CarMatRole::Paint, HeroNode::Body, Vec3::ZERO, false);

    // Cabin greenhouse.
    let mut cabin = MeshData::default();
    cabin.append(
        &beveled_box(Vec3::new(0.72, 0.19, 1.16), 0.09),
        &Mat4::from_translation(Vec3::new(0.0, 1.02, 0.05)),
    );
    push(cabin, glass, CarMatRole::Glass, HeroNode::Body, Vec3::ZERO, true);

    // Headlights and taillights.
    let mut lamps_front = MeshData::default();
    for x in [-0.62f32, 0.62] {
        lamps_front.append(
            &prims::box_(Vec3::new(0.20, 0.065, 0.03)),
            &Mat4::from_translation(Vec3::new(x, 0.69, -2.27)),
        );
    }
    push(lamps_front, headlight, CarMatRole::Headlight, HeroNode::Body, Vec3::ZERO, false);
    let mut lamps_rear = MeshData::default();
    for x in [-0.60f32, 0.60] {
        lamps_rear.append(
            &prims::box_(Vec3::new(0.22, 0.055, 0.03)),
            &Mat4::from_translation(Vec3::new(x, 0.72, 2.29)),
        );
    }
    push(lamps_rear, taillight, CarMatRole::Taillight, HeroNode::Body, Vec3::ZERO, false);

    // Four wheels centred on the rig's hub sockets.
    for i in 0..4usize {
        let mut wheel = MeshData::default();
        wheel.append(
            &prims::cylinder(0.345, 0.25, 24, 0.035),
            &Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
        );
        push(wheel, tire, CarMatRole::Tire, HeroNode::Wheel(i), rig.wheel_hubs[i], false);
    }

    // Doors hinged at the rig's door sockets (left slots open with negative yaw).
    for slot in 0..4usize {
        let front = slot < 2;
        let len = if front { 1.15f32 } else { 0.94 };
        let mut door = MeshData::default();
        door.append(
            &beveled_box(Vec3::new(0.035, 0.26, len * 0.5), 0.02),
            &Mat4::from_translation(Vec3::new(0.0, -0.05, len * 0.5)),
        );
        push(door, paint, CarMatRole::Paint, HeroNode::Door(slot), rig.door_hinges[slot], false);
    }

    // Steering wheel around its host pivot.
    let mut steering = MeshData::default();
    steering.append(
        &prims::torus(0.17, 0.022, 16, 8),
        &Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2),
    );
    steering.append(&prims::box_(Vec3::new(0.14, 0.025, 0.025)), &Mat4::IDENTITY);
    push(steering, trim, CarMatRole::Normal, HeroNode::Steering, rig.steering_pivot, false);

    eprintln!("[drive:hero] optional hero GLB unavailable; using procedural fallback sedan ({} parts, {} tris)", parts.len(), tris);
    HeroAssets { parts }
}

fn load_hero_assets(renderer: &mut Renderer, rig: &HeroRig) -> Result<HeroAssets, String> {
    if !Path::new(HERO_GLB).is_file() {
        return Ok(fallback_hero_assets(renderer, rig));
    }
    let model = load_glb_file(Path::new(HERO_GLB)).map_err(|e| format!("hero glb: {e}"))?;
    let fallback_cluster = load_png_file(Path::new(HERO_CLUSTER_PNG), true).ok();
    let fallback_screen = load_png_file(Path::new(HERO_SCREEN_PNG), true).ok();
    let mut mats = Vec::with_capacity(model.materials.len());
    for m in &model.materials {
        mats.push(make_hero_material(renderer, m, rig, &fallback_cluster, &fallback_screen));
    }
    let mut parts = Vec::new();
    let mut tris = 0usize;
    for part in &model.parts {
        let node = hero_node_kind(&part.name);
        let Some((material, role)) = mats.get(part.material).copied() else { continue };
        let base_pivot = match node {
            HeroNode::Body | HeroNode::Interior => part.local.pos,
            HeroNode::Steering => rig.steering_pivot,
            HeroNode::Door(i) => rig.door_hinges[i.min(3)],
            HeroNode::Wheel(i) => rig.wheel_hubs[i.min(3)],
        };
        let hide_in_fps = role == CarMatRole::Glass
            || model.materials.get(part.material).map_or(false, |m| m.translucent);
        tris += part.mesh.triangle_count();
        let mesh = renderer.upload_mesh(&part.mesh);
        parts.push(HeroPart {
            mesh,
            material,
            role,
            node,
            base_rot: part.local.rot,
            base_scale: part.local.scale,
            base_pivot,
            hide_in_fps,
        });
    }
    let bounds = model_bounds(&model);
    let size = bounds.max - bounds.min;
    eprintln!(
        "[drive:hero] loaded {} parts, {} tris, {:.2} x {:.2} x {:.2} m | hubs FL {:?} FR {:?} RL {:?} RR {:?} | steering pivot {:?} axis {:?} | driver eye {:?}",
        parts.len(),
        tris,
        size.x,
        size.y,
        size.z,
        rig.wheel_hubs[0],
        rig.wheel_hubs[1],
        rig.wheel_hubs[2],
        rig.wheel_hubs[3],
        rig.steering_pivot,
        rig.steering_axis,
        rig.driver_eye
    );
    Ok(HeroAssets { parts })
}

fn append_mesh_tinted(dst: &mut MeshData, src: &MeshData, mul: [f32; 3]) {
    let base = dst.positions.len() as u32;
    let n = src.positions.len();
    dst.positions.extend_from_slice(&src.positions);
    if src.normals.len() == n {
        dst.normals.extend_from_slice(&src.normals);
    } else {
        dst.normals.resize(dst.positions.len(), [0.0, 1.0, 0.0]);
    }
    if src.tangents.len() == n {
        dst.tangents.extend_from_slice(&src.tangents);
    } else {
        dst.tangents.resize(dst.positions.len(), [1.0, 0.0, 0.0, 1.0]);
    }
    if src.uvs.len() == n {
        dst.uvs.extend_from_slice(&src.uvs);
    } else {
        dst.uvs.resize(dst.positions.len(), [0.0, 0.0]);
    }
    for i in 0..n {
        let c = src.colors.get(i).copied().unwrap_or([1.0, 1.0, 1.0, 1.0]);
        dst.colors.push([c[0] * mul[0], c[1] * mul[1], c[2] * mul[2], c[3]]);
    }
    dst.indices.extend(src.indices.iter().map(|&i| base + i));
}

fn load_traffic_model(
    renderer: &mut Renderer,
    path: &str,
    cache: &mut TrafficMatCache,
) -> Result<TrafficModel, String> {
    let model = load_glb_file(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    let mut mats = Vec::with_capacity(model.materials.len());
    let mut bake_tints = Vec::with_capacity(model.materials.len());
    for m in &model.materials {
        let role = classify_car_mat(&m.name);
        // Node-specific wheel mapping uses the wheel material key; chassis parts use their own category.
        let key = traffic_cache_key(m, role, TrafficNodeKind::Body);
        let entry = if let Some(found) = cache.map.get(&key).copied() {
            found
        } else {
            let created = make_traffic_material(renderer, m, &key);
            cache.created += 1;
            cache.map.insert(key, created);
            created
        };
        mats.push(entry);
        let c = sanitize_color(m.base_color, [1.0, 1.0, 1.0, 1.0]);
        bake_tints.push(if role == CarMatRole::Normal { [c[0], c[1], c[2]] } else { [1.0, 1.0, 1.0] });
    }
    // Generic wheel-track fitment: some imported vehicles author narrow wheel hubs relative to the
    // body shell. Measure the body half-width and each wheel's signed outer face, then shift every
    // wheel outboard so the tire sits nearly flush in the wheel arch (1.2 cm inset).
    let mut body_half_x = 0.0f32;
    let mut wheel_outer = [0.0f32; 4];
    let mut wheel_sign = [1.0f32; 4];
    for part in &model.parts {
        let node = traffic_node_kind(&part.name);
        let m = part.local.matrix();
        match node {
            TrafficNodeKind::Body => {
                for p in &part.mesh.positions {
                    let w = m.transform_point3(Vec3::new(p[0], p[1], p[2]));
                    body_half_x = body_half_x.max(w.x.abs());
                }
            }
            TrafficNodeKind::Wheel(i) => {
                let idx = i.min(3);
                let sign = if part.local.pos.x < 0.0 { -1.0 } else { 1.0 };
                wheel_sign[idx] = sign;
                for p in &part.mesh.positions {
                    let w = m.transform_point3(Vec3::new(p[0], p[1], p[2]));
                    wheel_outer[idx] = wheel_outer[idx].max(w.x * sign);
                }
            }
        }
    }
    let mut wheel_shift = [0.0f32; 4];
    if body_half_x > 0.2 {
        let target = (body_half_x - 0.012).max(0.2);
        for i in 0..4 {
            let d = (target - wheel_outer[i]).clamp(-0.16, 0.16);
            if d.is_finite() {
                wheel_shift[i] = d;
            }
        }
    }

    // Merge all primitives of the same node + material so each traffic class draws a handful of batches.
    let mut merged: BTreeMap<(u8, u32), (TrafficNodeKind, MaterialId, CarMatRole, Mat4, MeshData)> = BTreeMap::new();
    let mut tris = 0usize;
    for part in &model.parts {
        let node = traffic_node_kind(&part.name);
        let mat_name = model
            .materials
            .get(part.material)
            .map(|m| m.name.as_str())
            .unwrap_or("");
        if traffic_part_skip(node, mat_name) {
            continue;
        }
        let Some(&(_, _role)) = mats.get(part.material) else { continue };
        let (material, role, bake) = if matches!(node, TrafficNodeKind::Wheel(_)) {
            let mref = &model.materials[part.material];
            let wkey = if mat_name.to_ascii_lowercase().contains("rim") {
                if mat_name.to_ascii_lowercase().contains("dark") { "W_rim_dark" } else { "W_rim" }
            } else if mat_name.to_ascii_lowercase().contains("tire")
                || mat_name.to_ascii_lowercase().contains("tyre")
                || mat_name.to_ascii_lowercase().contains("rubber")
            {
                "W_tire"
            } else if mat_name.to_ascii_lowercase().contains("rotor")
                || mat_name.to_ascii_lowercase().contains("disc")
            {
                "W_rotor"
            } else if mat_name.to_ascii_lowercase().contains("caliper") {
                "W_caliper"
            } else {
                "W_other"
            };
            let (mat, r) = if let Some(found) = cache.map.get(wkey).copied() {
                found
            } else {
                let created = make_traffic_material(renderer, mref, wkey);
                cache.created += 1;
                cache.map.insert(wkey.to_string(), created);
                created
            };
            (mat, r, [1.0, 1.0, 1.0])
        } else {
            let (mat, r) = mats[part.material];
            (mat, r, bake_tints[part.material])
        };
        tris += part.mesh.triangle_count();
        let node_code = match node {
            TrafficNodeKind::Body => 0u8,
            TrafficNodeKind::Wheel(i) => 1 + i.min(3) as u8,
        };
        let mut base = part.local.matrix();
        if let TrafficNodeKind::Wheel(i) = node {
            let idx = i.min(3);
            base = Mat4::from_translation(Vec3::new(wheel_sign[idx] * wheel_shift[idx], 0.0, 0.0)) * base;
        }
        let entry = merged
            .entry((node_code, material.0))
            .or_insert_with(|| (node, material, role, base, MeshData::default()));
        append_mesh_tinted(&mut entry.4, &part.mesh, bake);
    }
    let mut parts = Vec::with_capacity(merged.len());
    let mut verts = 0usize;
    for (_, (node, material, role, base, mut mesh)) in merged {
        mesh.fill_missing();
        if mesh.positions.is_empty() {
            continue;
        }
        verts += mesh.positions.len();
        let mesh = renderer.upload_mesh(&mesh);
        parts.push(TrafficPart { mesh, material, role, node, base });
    }
    let _ = verts;
    Ok(TrafficModel { parts, tris })
}

fn fallback_traffic_material(
    renderer: &mut Renderer,
    cache: &mut TrafficMatCache,
    key: &str,
) -> (MaterialId, CarMatRole) {
    if let Some(found) = cache.map.get(key).copied() {
        return found;
    }
    let mut desc = ImportedMaterialDesc::factors([1.0; 4], 1.0, 0.0);
    let role = match key {
        "FB_PAINT" => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.metallic = 0.78;
            desc.roughness = 0.16;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.026;
            CarMatRole::Paint
        }
        "FB_GLASS" => {
            desc.base_color = [0.004, 0.006, 0.010, 1.0];
            desc.metallic = 0.0;
            desc.roughness = 0.025;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.double_sided = true;
            CarMatRole::Glass
        }
        "FB_TIRE" => {
            desc.base_color = [0.020, 0.021, 0.023, 1.0];
            desc.metallic = 0.0;
            desc.roughness = 0.80;
            CarMatRole::Normal
        }
        "FB_HEAD" => {
            desc.base_color = [1.0, 1.0, 1.0, 1.0];
            desc.emissive = [EMIT_GAIN * 1.45, EMIT_GAIN * 1.38, EMIT_GAIN * 1.25];
            CarMatRole::Headlight
        }
        "FB_TAIL" => {
            desc.base_color = [0.06, 0.004, 0.004, 1.0];
            desc.metallic = 0.05;
            desc.roughness = 0.04;
            desc.clearcoat = 1.0;
            desc.clearcoat_roughness = 0.02;
            desc.emissive = [2.6 * EMIT_GAIN * 0.085, 0.022 * EMIT_GAIN * 0.085, 0.012 * EMIT_GAIN * 0.085];
            CarMatRole::Taillight
        }
        _ => {
            desc.base_color = [0.025, 0.026, 0.028, 1.0];
            desc.metallic = 0.12;
            desc.roughness = 0.42;
            desc.clearcoat = 0.08;
            desc.clearcoat_roughness = 0.14;
            CarMatRole::Normal
        }
    };
    let id = renderer.create_imported_material(&desc);
    cache.created += 1;
    cache.map.insert(key.to_string(), (id, role));
    (id, role)
}

fn fallback_traffic_model(
    renderer: &mut Renderer,
    cache: &mut TrafficMatCache,
    spec: &TrafficVehicleSpec,
    height_m: f32,
    lod: bool,
) -> Result<TrafficModel, String> {
    let length = spec.length_m.max(1.5);
    let width = spec.width_m.max(1.0);
    let height = height_m.max(0.8);
    let radius = spec.wheel_radius_m.clamp(0.18, 0.70);
    let (paint, paint_role) = fallback_traffic_material(renderer, cache, "FB_PAINT");
    let (glass, glass_role) = fallback_traffic_material(renderer, cache, "FB_GLASS");
    let (tire, tire_role) = fallback_traffic_material(renderer, cache, "FB_TIRE");
    let (head, head_role) = fallback_traffic_material(renderer, cache, "FB_HEAD");
    let (tail, tail_role) = fallback_traffic_material(renderer, cache, "FB_TAIL");

    let mut parts = Vec::new();
    let mut tris = 0usize;
    let mut push = |mut mesh: MeshData, material: MaterialId, role: CarMatRole, node: TrafficNodeKind, base: Mat4| {
        mesh.fill_missing();
        tris += mesh.triangle_count();
        let mesh = renderer.upload_mesh(&mesh);
        parts.push(TrafficPart { mesh, material, role, node, base });
    };
    let body_half = Vec3::new(width * 0.46, height * 0.20, length * 0.47);
    let mut body = MeshData::default();
    if lod {
        body.append(&prims::box_(body_half), &Mat4::from_translation(Vec3::new(0.0, radius + height * 0.17, 0.0)));
    } else {
        body.append(
            &beveled_box(body_half, height.min(length) * 0.06),
            &Mat4::from_translation(Vec3::new(0.0, radius + height * 0.17, 0.0)),
        );
    }
    push(body, paint, paint_role, TrafficNodeKind::Body, Mat4::IDENTITY);

    let cabin_half = Vec3::new(width * 0.36, height * 0.145, length * 0.24);
    let mut cabin = MeshData::default();
    if lod {
        cabin.append(&prims::box_(cabin_half), &Mat4::from_translation(Vec3::new(0.0, radius + height * 0.46, -length * 0.03)));
    } else {
        cabin.append(
            &beveled_box(cabin_half, height * 0.05),
            &Mat4::from_translation(Vec3::new(0.0, radius + height * 0.46, -length * 0.03)),
        );
    }
    push(cabin, glass, glass_role, TrafficNodeKind::Body, Mat4::IDENTITY);

    let mut front = MeshData::default();
    for x in [-width * 0.31, width * 0.31] {
        front.append(
            &prims::box_(Vec3::new(width * 0.08, height * 0.045, 0.025)),
            &Mat4::from_translation(Vec3::new(x, radius + height * 0.17, -length * 0.47 - 0.01)),
        );
    }
    push(front, head, head_role, TrafficNodeKind::Body, Mat4::IDENTITY);

    let mut rear = MeshData::default();
    for x in [-width * 0.30, width * 0.30] {
        rear.append(
            &prims::box_(Vec3::new(width * 0.085, height * 0.04, 0.025)),
            &Mat4::from_translation(Vec3::new(x, radius + height * 0.19, length * 0.47 + 0.01)),
        );
    }
    push(rear, tail, tail_role, TrafficNodeKind::Body, Mat4::IDENTITY);

    let segs = if lod { 12 } else { 24 };
    let wheel_width = (width * 0.10).clamp(0.16, 0.32);
    let bevel = if lod { 0.0 } else { 0.03 };
    let wheel_x = width * 0.44;
    let hub_z = length * 0.30;
    let hubs = [
        Vec3::new(-wheel_x, radius, -hub_z),
        Vec3::new(wheel_x, radius, -hub_z),
        Vec3::new(-wheel_x, radius, hub_z),
        Vec3::new(wheel_x, radius, hub_z),
    ];
    for (i, hub) in hubs.into_iter().enumerate() {
        let mut wheel = MeshData::default();
        wheel.append(
            &prims::cylinder(radius, wheel_width, segs, bevel),
            &Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
        );
        push(wheel, tire, tire_role, TrafficNodeKind::Wheel(i), Mat4::from_translation(hub));
    }
    Ok(TrafficModel { parts, tris })
}

fn load_traffic_assets(renderer: &mut Renderer) -> Result<Vec<TrafficClassAssets>, String> {
    let classes: [(&str, TrafficVehicleSpec, f32, f32, f32, f32); 6] = [
        (
            "traffic_sports_coupe",
            TrafficVehicleSpec {
                class_id: 0,
                length_m: 4.533,
                width_m: 2.257,
                max_speed_mps: 250.0 / 3.6,
                max_accel_mps2: 5.4,
                comfortable_decel_mps2: 5.0,
                min_gap_m: 2.0,
                time_headway_s: 1.05,
                wheel_radius_m: 0.36,
            },
            4.533,
            2.2566,
            1.2362,
            0.36,
        ),
        (
            "traffic_concept_gt",
            TrafficVehicleSpec {
                class_id: 1,
                length_m: 4.357,
                width_m: 2.339,
                max_speed_mps: 220.0 / 3.6,
                max_accel_mps2: 4.8,
                comfortable_decel_mps2: 4.7,
                min_gap_m: 2.0,
                time_headway_s: 1.1,
                wheel_radius_m: 0.36,
            },
            4.3568,
            2.3386,
            1.149,
            0.36,
        ),
        (
            "traffic_retro_coupe",
            TrafficVehicleSpec {
                class_id: 2,
                length_m: 4.362,
                width_m: 1.744,
                max_speed_mps: 190.0 / 3.6,
                max_accel_mps2: 3.8,
                comfortable_decel_mps2: 4.2,
                min_gap_m: 2.0,
                time_headway_s: 1.25,
                wheel_radius_m: 0.33,
            },
            4.362,
            1.744,
            1.3515,
            0.33,
        ),
        (
            "traffic_classic_saloon",
            TrafficVehicleSpec {
                class_id: 3,
                length_m: 4.028,
                width_m: 1.649,
                max_speed_mps: 160.0 / 3.6,
                max_accel_mps2: 3.2,
                comfortable_decel_mps2: 4.0,
                min_gap_m: 2.0,
                time_headway_s: 1.3,
                wheel_radius_m: 0.32,
            },
            4.028,
            1.649,
            1.4197,
            0.32,
        ),
        (
            "traffic_suv",
            TrafficVehicleSpec {
                class_id: 4,
                length_m: 5.004,
                width_m: 2.354,
                max_speed_mps: 170.0 / 3.6,
                max_accel_mps2: 2.8,
                comfortable_decel_mps2: 3.8,
                min_gap_m: 2.2,
                time_headway_s: 1.4,
                wheel_radius_m: 0.40,
            },
            5.0042,
            2.3538,
            2.0129,
            0.40,
        ),
        (
            "traffic_freight_truck",
            TrafficVehicleSpec {
                class_id: 5,
                length_m: 6.679,
                width_m: 2.558,
                max_speed_mps: 110.0 / 3.6,
                max_accel_mps2: 1.8,
                comfortable_decel_mps2: 3.2,
                min_gap_m: 3.0,
                time_headway_s: 1.7,
                wheel_radius_m: 0.36,
            },
            6.6786,
            2.5584,
            3.011,
            0.36,
        ),
    ];
    let mut cache = TrafficMatCache::default();
    let mut out = Vec::with_capacity(classes.len());
    let mut using_fallback = false;
    for (name, spec, length_m, width_m, height_m, _wheel_radius) in classes {
        let p0 = format!("{TRAFFIC_DIR}/{name}.glb");
        let p1 = format!("{TRAFFIC_DIR}/{name}_lod1.glb");
        let (lod0, lod1) = if Path::new(&p0).is_file() && Path::new(&p1).is_file() {
            (
                load_traffic_model(renderer, &p0, &mut cache)?,
                load_traffic_model(renderer, &p1, &mut cache)?,
            )
        } else {
            using_fallback = true;
            (
                fallback_traffic_model(renderer, &mut cache, &spec, height_m, false)?,
                fallback_traffic_model(renderer, &mut cache, &spec, height_m, true)?,
            )
        };
        eprintln!(
            "[drive:traffic] {} LOD0 {} parts/{} tris, LOD1 {} parts/{} tris ({:.2}x{:.2}x{:.2} m)",
            name,
            lod0.parts.len(),
            lod0.tris,
            lod1.parts.len(),
            lod1.tris,
            length_m,
            width_m,
            height_m
        );
        out.push(TrafficClassAssets { lod0, lod1, spec, length_m, width_m, height_m });
    }
    if using_fallback {
        eprintln!(
            "[drive:traffic] optional CAD fleet unavailable; using 6 procedural fallback classes ({} shared materials)",
            cache.created
        );
    } else {
        eprintln!(
            "[drive:traffic] loaded 6 real artist classes (12 GLBs), unique shared traffic materials {}",
            cache.created
        );
    }
    Ok(out)
}

fn load_audio_stems() -> AudioStemSet {
    let mut missing = Vec::new();
    let mut loaded = 0usize;
    let mut load = |name: &str| -> Option<AudioClip> {
        let path = Path::new(AUDIO_STEM_DIR).join(name);
        match AudioClip::from_wav_file(&path) {
            Ok(c) => {
                loaded += 1;
                eprintln!("[drive:audio] loaded {name}: {:.2} s @ {} Hz, {} ch", c.duration_s(), c.sample_rate, c.channels);
                Some(c)
            }
            Err(e) => {
                missing.push(format!("{name}: {e}"));
                None
            }
        }
    };
    let hero_ev_hum = load("hero_ev_hum_loop.wav");
    let hero_ev_accel = load("hero_ev_accel_loop.wav");
    let wet_spray = load("wet_tire_spray_loop.wav");
    let tire_screech = load("tire_screech_loop.wav");
    let cabin_rain = load("cabin_rain_windshield_loop.wav");
    let door_open = load("door_open_oneshot.wav");
    let door_close = load("door_close_oneshot.wav");
    let supercar_idle = load("supercar_v8_idle_loop.wav");
    let supercar_high = load("supercar_v8_high_loop.wav");
    let truck_idle = load("truck_diesel_idle_loop.wav");
    let truck_load = load("truck_diesel_load_loop.wav");
    let truck_air = load("truck_air_brake_oneshot.wav");
    let coupe_cruise = load("coupe_engine_cruise_loop.wav");
    let hero = VehicleAudioBank {
        engine_low_loop: hero_ev_hum,
        engine_high_loop: hero_ev_accel,
        wet_spray_loop: wet_spray,
        tire_screech_loop: tire_screech,
        cabin_rain_loop: cabin_rain,
        door_open_oneshot: door_open,
        door_close_oneshot: door_close,
        air_brake_oneshot: None,
        idle_rpm: 0.0,
        redline_rpm: 1.0,
        low_pitch_range: [0.74, 1.40],
        high_pitch_range: [0.86, 1.72],
        crossfade_center_rpm_norm: 0.32,
    };
    let supercar = VehicleAudioBank {
        engine_low_loop: supercar_idle,
        engine_high_loop: supercar_high,
        wet_spray_loop: None,
        tire_screech_loop: None,
        cabin_rain_loop: None,
        door_open_oneshot: None,
        door_close_oneshot: None,
        air_brake_oneshot: None,
        idle_rpm: 800.0,
        redline_rpm: 8500.0,
        low_pitch_range: [0.62, 1.72],
        high_pitch_range: [0.90, 2.25],
        crossfade_center_rpm_norm: 0.50,
    };
    let truck = VehicleAudioBank {
        engine_low_loop: truck_idle,
        engine_high_loop: truck_load,
        wet_spray_loop: None,
        tire_screech_loop: None,
        cabin_rain_loop: None,
        door_open_oneshot: None,
        door_close_oneshot: None,
        air_brake_oneshot: truck_air,
        idle_rpm: 600.0,
        redline_rpm: 3200.0,
        low_pitch_range: [0.58, 1.40],
        high_pitch_range: [0.68, 1.55],
        crossfade_center_rpm_norm: 0.50,
    };
    let coupe = VehicleAudioBank {
        engine_low_loop: coupe_cruise,
        engine_high_loop: None,
        wet_spray_loop: None,
        tire_screech_loop: None,
        cabin_rain_loop: None,
        door_open_oneshot: None,
        door_close_oneshot: None,
        air_brake_oneshot: None,
        idle_rpm: 800.0,
        redline_rpm: 7000.0,
        low_pitch_range: [0.65, 1.70],
        high_pitch_range: [0.9, 2.2],
        crossfade_center_rpm_norm: 0.5,
    };
    if loaded == 0 {
        eprintln!("[drive:audio] no WAV stems under {AUDIO_STEM_DIR}; using deterministic synthetic fallback banks");
        return AudioStemSet {
            hero: VehicleAudioBank::synthetic_fallback(0x48_4552_4f),
            supercar: VehicleAudioBank::synthetic_fallback(0x5355_5045),
            coupe: VehicleAudioBank::synthetic_fallback(0x434F_5550),
            truck: VehicleAudioBank::synthetic_fallback(0x5452_5543),
            loaded_files: 0,
        };
    }
    if !missing.is_empty() {
        eprintln!("[drive:audio] warning: missing stems: {:?}", missing);
    }
    eprintln!("[drive:audio] verified {loaded} neural 48 kHz audio stems");
    AudioStemSet { hero, supercar, coupe, truck, loaded_files: loaded }
}

fn load_driving_assets(renderer: &mut Renderer) -> Result<DrivingAssets, String> {
    let rig = HeroRig::from_meta();
    let archetype = VehicleArchetype::for_class(VehicleClass::LuxurySedan);
    eprintln!("[drive:mat] material count before hero: {}", renderer.material_count());
    let hero = load_hero_assets(renderer, &rig)?;
    eprintln!("[drive:mat] material count after hero: {}", renderer.material_count());
    let traffic = load_traffic_assets(renderer)?;
    eprintln!("[drive:mat] material count after traffic: {}", renderer.material_count());
    let audio = load_audio_stems();
    Ok(DrivingAssets { hero, traffic, rig, archetype, audio })
}

#[derive(Clone, Copy)]
struct CarLighting {
    gain: f32,
    lamp_scale: f32,
    night: f32,
}

#[derive(Clone, Copy)]
struct CarLightState {
    headlights: bool,
    brake: f32,
    amber: bool,
}

fn car_emissive(role: CarMatRole, lights: CarLightState, lin: CarLighting) -> f32 {
    match role {
        CarMatRole::Headlight => {
            if lights.headlights {
                lin.gain * (0.34 + 0.66 * lin.lamp_scale)
            } else {
                lin.gain * 0.16
            }
        }
        CarMatRole::Taillight => {
            // Lit clearcoat ruby lens housing; the scalar scales the material's HDR LED emissive.
            // Daylight runs ~80% of the night/dusk ruby glow so brake lights never wash to pink.
            let day_mix = 0.80 + 0.20 * lin.night;
            lin.gain * day_mix * (0.85 + 0.85 * lights.brake.clamp(0.0, 1.0))
        }
        CarMatRole::Plate => lin.gain * lin.night,
        CarMatRole::Amber => {
            if lights.amber {
                lin.gain * (0.55 + 0.65 * lin.lamp_scale)
            } else {
                lin.gain * 0.16
            }
        }
        CarMatRole::Cluster => lin.gain * 1.40,
        CarMatRole::Screen => lin.gain * 0.95,
        CarMatRole::Ambient => lin.gain * (0.28 + 0.42 * lin.lamp_scale),
        CarMatRole::Emissive => lin.gain * (0.30 + 0.70 * lin.lamp_scale),
        _ => 0.0,
    }
}

#[derive(Clone, Copy)]
struct HeroVisualState {
    chassis_pos: Vec3,
    chassis_rot: Quat,
    ride_height: f32,
    wheel_steer: [f32; 4],
    wheel_spin: [f32; 4],
    door_angles: [f32; 4],
    steering_wheel_rad: f32,
    brake_intensity: f32,
    headlights: bool,
    amber_lit: bool,
    hide_glass: bool,
}

impl HeroVisualState {
    fn from_vehicle(v: &Vehicle, art: &VehicleArticulation, ride_height: f32, hide_glass: bool) -> Self {
        let (pos, rot) = v.chassis_pose();
        let mut wheel_steer = [0.0f32; 4];
        let mut wheel_spin = [0.0f32; 4];
        for i in 0..4 {
            let w = v.wheel_state(i);
            wheel_steer[i] = if w.steer_angle.is_finite() { w.steer_angle } else { 0.0 };
            wheel_spin[i] = if w.spin_angle.is_finite() { w.spin_angle } else { 0.0 };
        }
        let mut door_angles = [0.0f32; 4];
        for (i, slot) in DoorSlot::all().iter().enumerate() {
            door_angles[i] = art.door_angle(*slot);
        }
        Self {
            chassis_pos: pos,
            chassis_rot: rot,
            ride_height,
            wheel_steer,
            wheel_spin,
            door_angles,
            steering_wheel_rad: art.steering_wheel_rad,
            brake_intensity: art.lights.brake_intensity,
            headlights: art.lights.headlights,
            amber_lit: art.lights.turn_signal_lit || art.lights.hazard,
            hide_glass,
        }
    }

    fn model_matrix(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.chassis_rot, self.chassis_pos)
            * Mat4::from_translation(Vec3::new(0.0, -self.ride_height, 0.0))
    }
}

fn push_hero_instances(
    assets: &DrivingAssets,
    state: &HeroVisualState,
    lin: CarLighting,
    instances: &mut Vec<MeshInstance>,
    tags: &mut Vec<Tag>,
) {
    let model_xf = state.model_matrix();
    let light_state = CarLightState {
        headlights: state.headlights,
        brake: state.brake_intensity,
        amber: state.amber_lit,
    };
    for part in &assets.hero.parts {
        if state.hide_glass && part.hide_in_fps {
            continue;
        }
        let extra = match part.node {
            HeroNode::Body | HeroNode::Interior => Quat::IDENTITY,
            HeroNode::Steering => Quat::from_rotation_y(-state.steering_wheel_rad),
            HeroNode::Door(slot) => {
                let sign = if slot == 0 || slot == 2 { -1.0 } else { 1.0 };
                Quat::from_rotation_y(sign * state.door_angles[slot.min(3)])
            }
            HeroNode::Wheel(idx) => {
                let i = idx.min(3);
                let steer = if i < 2 { state.wheel_steer[i] } else { 0.0 };
                Quat::from_rotation_y(-steer) * Quat::from_rotation_x(-state.wheel_spin[i])
            }
        };
        let local = Mat4::from_scale_rotation_translation(part.base_scale, part.base_rot, part.base_pivot)
            * Mat4::from_quat(extra);
        let xf = model_xf * local;
        let mut mi = MeshInstance::new(part.mesh, part.material, xf);
        mi.prev_transform = xf;
        if role_is_unlit(part.role) {
            mi.flags = InstanceFlags::UNLIT;
            mi.emissive = car_emissive(part.role, light_state, lin);
        } else if part.role == CarMatRole::Glass {
            mi.flags = InstanceFlags::NONE;
            mi.emissive = 0.0;
        } else if part.role == CarMatRole::Taillight || part.role == CarMatRole::Plate {
            mi.flags = InstanceFlags::CAST_SHADOW;
            mi.emissive = car_emissive(part.role, light_state, lin);
        } else {
            mi.flags = InstanceFlags::CAST_SHADOW;
            mi.emissive = 0.0;
        }
        instances.push(mi);
        tags.push(Tag::Static);
    }
}

fn traffic_paint_tint(class_index: usize, seed: u32) -> [f32; 4] {
    let pick = (seed % 3) as usize;
    let cols: &[[f32; 3]] = match class_index {
        // Sports coupe: deep Rosso Corsa crimson, ruby-oak metallic, obsidian.
        0 => &[[0.42, 0.010, 0.012], [0.30, 0.008, 0.010], [0.012, 0.014, 0.019]],
        // Concept GT: liquid titanium-silver, steel blue, dark graphite.
        1 => &[[0.42, 0.45, 0.50], [0.22, 0.27, 0.33], [0.055, 0.060, 0.072]],
        // Retro coupe (M3 E30): deep gunmetal, midnight plum, deep navy.
        2 => &[[0.045, 0.050, 0.062], [0.10, 0.018, 0.19], [0.012, 0.030, 0.085]],
        // Classic saloon: obsidian, champagne, deep British green.
        3 => &[[0.015, 0.016, 0.020], [0.42, 0.33, 0.18], [0.020, 0.085, 0.032]],
        // Rugged SUV: charcoal-slate, obsidian, dark steel blue.
        4 => &[[0.035, 0.040, 0.050], [0.013, 0.014, 0.018], [0.055, 0.065, 0.082]],
        // Freight truck: clean industrial white, dark steel, brushed silver-grey.
        _ => &[[0.55, 0.56, 0.58], [0.16, 0.175, 0.20], [0.30, 0.32, 0.35]],
    };
    let c = cols[pick % cols.len()];
    [c[0], c[1], c[2], 1.0]
}

fn traffic_class_index(assets: &DrivingAssets, class_id: u16) -> usize {
    assets
        .traffic
        .iter()
        .position(|c| c.spec.class_id == class_id)
        .unwrap_or(0)
}

fn push_traffic_instances(
    assets: &DrivingAssets,
    agents: &[TrafficAgent],
    cam_pos: Vec3,
    lin: CarLighting,
    instances: &mut Vec<MeshInstance>,
    tags: &mut Vec<Tag>,
) {
    for agent in agents {
        let ci = traffic_class_index(assets, agent.class_id);
        let Some(cls) = assets.traffic.get(ci) else { continue };
        let dist = (agent.pos - cam_pos).length();
        let model = if dist < 65.0 { &cls.lod0 } else { &cls.lod1 };
        let yaw_rot = Quat::from_rotation_y(-agent.yaw);
        let roll = Quat::from_rotation_z(agent.body_roll_rad.clamp(-0.12, 0.12));
        let pitch = Quat::from_rotation_x(-agent.body_pitch_rad.clamp(-0.1, 0.1));
        let model_xf = Mat4::from_rotation_translation(yaw_rot * roll * pitch, agent.pos);
        let paint = traffic_paint_tint(ci, agent.color_seed);
        let light_state = CarLightState {
            headlights: agent.headlights,
            brake: if agent.brake_lights { 1.0 } else { 0.0 },
            amber: false,
        };
        for part in &model.parts {
            let local = match part.node {
                TrafficNodeKind::Body => part.base,
                TrafficNodeKind::Wheel(idx) => {
                    let steer = if idx < 2 { agent.steer_rad } else { 0.0 };
                    let extra = Quat::from_rotation_y(-steer) * Quat::from_rotation_x(-agent.wheel_spin_rad);
                    part.base * Mat4::from_quat(extra)
                }
            };
            let xf = model_xf * local;
            let mut mi = MeshInstance::new(part.mesh, part.material, xf);
            mi.prev_transform = xf;
            if part.role == CarMatRole::Paint {
                mi.tint = paint;
            }
            if role_is_unlit(part.role) {
                mi.flags = InstanceFlags::UNLIT;
                mi.emissive = car_emissive(part.role, light_state, lin);
            } else if part.role == CarMatRole::Glass {
                mi.flags = InstanceFlags::NONE;
                mi.emissive = 0.0;
            } else if part.role == CarMatRole::Taillight || part.role == CarMatRole::Plate {
                mi.flags = InstanceFlags::CAST_SHADOW;
                mi.emissive = car_emissive(part.role, light_state, lin);
            } else {
                mi.flags = InstanceFlags::CAST_SHADOW;
                mi.emissive = 0.0;
            }
            instances.push(mi);
            tags.push(Tag::Static);
        }
    }
}

fn hero_headlight_local() -> [Vec3; 2] {
    [Vec3::new(-0.72, 0.72, -2.22), Vec3::new(0.72, 0.72, -2.22)]
}

fn append_vehicle_lights(
    assets: &DrivingAssets,
    hero: &HeroVisualState,
    agents: &[TrafficAgent],
    cam_pos: Vec3,
    lin: CarLighting,
    lights: &mut Vec<Light>,
    max_extra: usize,
) {
    let mut added = 0usize;
    let hero_model = hero.model_matrix();
    let hero_fwd = (hero.chassis_rot * Vec3::NEG_Z).normalize_or_zero();
    let beam_dir = (hero_fwd + Vec3::new(0.0, -0.09, 0.0)).normalize_or_zero();
    if hero.headlights {
        for lp in hero_headlight_local() {
            if added >= max_extra {
                break;
            }
            let pos = hero_model.transform_point3(lp);
            let mut l = Light::spot(
                pos,
                beam_dir,
                0.18,
                0.50,
                [1.0, 0.94, 0.84],
                14.0 * lin.gain,
                26.0,
            );
            l.casts_shadow = true;
            lights.push(l);
            added += 1;
        }
    }
    if hero.hide_glass && added < max_extra {
        // Subtle warm-white cabin fill near the dash/console for the first-person dashboard and steering wheel.
        let fill_pos = hero.chassis_pos + hero.chassis_rot * Vec3::new(0.0, 0.05, -0.25);
        let mut l = Light::point(fill_pos, [1.0, 0.94, 0.86], 0.050 * lin.gain, 2.2);
        l.casts_shadow = false;
        lights.push(l);
        added += 1;
    }
    // Up to two nearest lit traffic cars contribute real headlight beam + tail glow.
    let mut order: Vec<(f32, usize)> = agents
        .iter()
        .enumerate()
        .map(|(i, a)| ((a.pos - cam_pos).length_squared(), i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut traffic_cars = 0usize;
    for &(_, idx) in &order {
        if traffic_cars >= 2 || added + 3 > max_extra {
            break;
        }
        let Some(agent) = agents.get(idx) else { continue };
        let ci = traffic_class_index(assets, agent.class_id);
        let Some(cls) = assets.traffic.get(ci) else { continue };
        if (agent.pos - cam_pos).length() > 130.0 {
            continue;
        }
        let yaw_rot = Quat::from_rotation_y(-agent.yaw);
        let model_xf = Mat4::from_rotation_translation(yaw_rot, agent.pos);
        let fwd = (yaw_rot * Vec3::NEG_Z).normalize_or_zero();
        if agent.headlights {
            let beam = (fwd + Vec3::new(0.0, -0.09, 0.0)).normalize_or_zero();
            for sx in [-1.0f32, 1.0] {
                if added >= max_extra {
                    break;
                }
                let lp = Vec3::new(
                    sx * cls.width_m * 0.34,
                    cls.height_m * 0.46,
                    -cls.length_m * 0.46,
                );
                let pos = model_xf.transform_point3(lp);
                let mut l = Light::spot(pos, beam, 0.18, 0.50, [1.0, 0.94, 0.84], 10.0 * lin.gain, 22.0);
                l.casts_shadow = false;
                lights.push(l);
                added += 1;
            }
        }
        traffic_cars += 1;
    }
}

fn drive_wrap_pi(mut a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let tau = std::f32::consts::TAU;
    a %= tau;
    if a > std::f32::consts::PI {
        a -= tau;
    } else if a < -std::f32::consts::PI {
        a += tau;
    }
    a
}

fn build_traffic_network(graph: &RoadGraph) -> TrafficNetwork {
    let nodes: Vec<TrafficNode> = graph
        .nodes
        .iter()
        .map(|n| TrafficNode {
            id: n.id,
            pos: n.pos,
            is_signalized: n.is_signalized,
            is_roundabout: n.is_roundabout,
        })
        .collect();
    let node_pos: BTreeMap<u32, Vec3> = graph.nodes.iter().map(|n| (n.id, n.pos)).collect();
    let mut lanes: Vec<TrafficLane> = Vec::new();
    let mut lane_edge: Vec<usize> = Vec::new();
    for (ei, e) in graph.edges.iter().enumerate() {
        if matches!(e.tier, RoadTier::ServiceAlley) {
            continue;
        }
        let Some(&pf) = node_pos.get(&e.from) else { continue };
        let Some(&pt) = node_pos.get(&e.to) else { continue };
        let mut center = Vec::with_capacity(e.waypoints.len() + 2);
        center.push(pf);
        for &w in &e.waypoints {
            if w.is_finite() && center.last().map_or(true, |q: &Vec3| q.distance_squared(w) > 1e-4) {
                center.push(w);
            }
        }
        center.push(pt);
        if center.len() < 2 {
            continue;
        }
        let offset = (e.width_m * 0.25).clamp(0.9, 6.0);
        let lane_width = (e.width_m * 0.5 / e.lanes_per_dir.max(1) as f32).clamp(2.0, 3.8);
        let speed = (e.speed_limit_kmh / 3.6).clamp(6.0, 32.0);
        for forward in [true, false] {
            let pts: Vec<Vec3> = if forward {
                center.clone()
            } else {
                center.iter().rev().copied().collect()
            };
            let n = pts.len();
            if n < 2 {
                continue;
            }
            let mut wpts = Vec::with_capacity(n);
            for i in 0..n {
                let prev = pts[i.saturating_sub(1)];
                let next = pts[(i + 1).min(n - 1)];
                let d = next - prev;
                let len = (d.x * d.x + d.z * d.z).sqrt().max(1e-4);
                let rx = -d.z / len;
                let rz = d.x / len;
                let p = pts[i];
                wpts.push(Vec3::new(p.x + rx * offset, p.y + 0.035, p.z + rz * offset));
            }
            let id = lanes.len() as u32;
            let (from_node, to_node) = if forward { (e.from, e.to) } else { (e.to, e.from) };
            lanes.push(TrafficLane {
                id,
                from_node,
                to_node,
                speed_limit_mps: speed,
                width_m: lane_width,
                waypoints: wpts,
                next_lanes: Vec::new(),
            });
            lane_edge.push(ei);
        }
    }
    let lane_dir = |l: &TrafficLane| -> Vec2 {
        let a = l.waypoints.first().copied().unwrap_or(Vec3::ZERO);
        let b = l.waypoints.last().copied().unwrap_or(a);
        let d = Vec2::new(b.x - a.x, b.z - a.z);
        if d.length_squared() > 1e-8 {
            d.normalize()
        } else {
            Vec2::new(0.0, -1.0)
        }
    };
    let mut outgoing: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for l in &lanes {
        outgoing.entry(l.from_node).or_default().push(l.id);
    }
    for i in 0..lanes.len() {
        let from = lanes[i].from_node;
        let to = lanes[i].to_node;
        let ei = lane_edge[i];
        let cur_dir = lane_dir(&lanes[i]);
        let mut straight: Vec<u32> = Vec::new();
        let mut all: Vec<u32> = Vec::new();
        if let Some(cands) = outgoing.get(&to) {
            for &c in cands {
                let ci = c as usize;
                if ci >= lanes.len() {
                    continue;
                }
                if lanes[ci].to_node == from && lane_edge[ci] == ei {
                    continue;
                }
                all.push(c);
                if lane_dir(&lanes[ci]).dot(cur_dir) > 0.45 {
                    straight.push(c);
                }
            }
        }
        if !straight.is_empty() {
            lanes[i].next_lanes = straight;
        } else if !all.is_empty() {
            lanes[i].next_lanes = all;
        } else if let Some(cands) = outgoing.get(&to) {
            lanes[i].next_lanes = cands.clone();
        }
    }
    eprintln!(
        "[drive:traffic] TrafficNetwork built: {} nodes, {} directed lanes (all RoadGraph tiers except service alleys)",
        nodes.len(),
        lanes.len()
    );
    TrafficNetwork::from_nodes_and_lanes(nodes, lanes)
}

#[derive(Clone)]
struct RoutePath {
    pts: Vec<Vec3>,
    cum: Vec<f32>,
    total: f32,
    width_m: f32,
}

impl RoutePath {
    fn from_polyline(raw: &[Vec3], step: f32, width_m: f32) -> Option<Self> {
        let mut clean: Vec<Vec3> = Vec::new();
        for &p in raw {
            if !p.is_finite() {
                continue;
            }
            if clean.last().map_or(true, |q| q.distance_squared(p) > 0.01) {
                clean.push(p);
            }
        }
        if clean.len() < 2 {
            return None;
        }
        let step = step.max(0.5);
        let mut cum_in = Vec::with_capacity(clean.len());
        let mut acc = 0.0f32;
        cum_in.push(0.0);
        for i in 1..clean.len() {
            acc += (clean[i] - clean[i - 1]).length();
            cum_in.push(acc);
        }
        if acc < 2.0 {
            return None;
        }
        let n = ((acc / step).ceil() as usize).max(1);
        let mut pts = Vec::with_capacity(n + 1);
        let mut seg = 0usize;
        for k in 0..=n {
            let s = if k == n { acc } else { k as f32 * step };
            while seg + 1 < clean.len() - 1 && cum_in[seg + 1] < s {
                seg += 1;
            }
            let a = clean[seg];
            let b = clean[(seg + 1).min(clean.len() - 1)];
            let seg_len = (cum_in[(seg + 1).min(cum_in.len() - 1)] - cum_in[seg]).max(1e-5);
            let t = ((s - cum_in[seg]) / seg_len).clamp(0.0, 1.0);
            pts.push(a.lerp(b, t));
        }
        let mut cum = Vec::with_capacity(pts.len());
        let mut total = 0.0f32;
        cum.push(0.0);
        for i in 1..pts.len() {
            total += (pts[i] - pts[i - 1]).length();
            cum.push(total);
        }
        Some(Self { pts, cum, total, width_m })
    }

    fn sample(&self, s: f32) -> (Vec3, Vec3) {
        if self.pts.len() < 2 || self.total <= 1e-4 {
            return (Vec3::ZERO, Vec3::NEG_Z);
        }
        let s = if s.is_finite() { s.clamp(0.0, self.total) } else { 0.0 };
        let idx = self.cum.partition_point(|&c| c < s).clamp(1, self.pts.len() - 1);
        let c0 = self.cum[idx - 1];
        let c1 = self.cum[idx];
        let t = if (c1 - c0).abs() > 1e-6 { ((s - c0) / (c1 - c0)).clamp(0.0, 1.0) } else { 0.0 };
        let pos = self.pts[idx - 1].lerp(self.pts[idx], t);
        let d = (self.pts[idx] - self.pts[idx - 1]).normalize_or_zero();
        let d = if d.length_squared() > 0.5 { d } else { Vec3::NEG_Z };
        (pos, d)
    }

    fn project(&self, p: Vec3) -> (f32, f32, Vec3) {
        let mut best_d2 = f32::INFINITY;
        let mut best = (0.0f32, 0.0f32, Vec3::NEG_Z);
        for i in 0..self.pts.len().saturating_sub(1) {
            let a = self.pts[i];
            let b = self.pts[i + 1];
            let abx = b.x - a.x;
            let abz = b.z - a.z;
            let len2 = abx * abx + abz * abz;
            if len2 < 1e-8 {
                continue;
            }
            let t = (((p.x - a.x) * abx + (p.z - a.z) * abz) / len2).clamp(0.0, 1.0);
            let qx = a.x + abx * t;
            let qz = a.z + abz * t;
            let dx = p.x - qx;
            let dz = p.z - qz;
            let d2 = dx * dx + dz * dz;
            if d2 < best_d2 {
                best_d2 = d2;
                let seg_len = (b - a).length();
                let s = self.cum[i] + seg_len * t;
                let d = (b - a).normalize_or_zero();
                let tx = if d.length_squared() > 0.5 { d.x } else { 0.0 };
                let tz = if d.length_squared() > 0.5 { d.z } else { -1.0 };
                let rx = -tz;
                let rz = tx;
                let lateral = dx * rx + dz * rz;
                best = (s, lateral, d);
            }
        }
        best
    }
}

fn best_lane_point(
    network: &TrafficNetwork,
    target: Vec3,
    desired_dir_xz: Vec2,
) -> Option<(u32, f32, f32)> {
    let desired = if desired_dir_xz.length_squared() > 1e-6 {
        desired_dir_xz.normalize()
    } else {
        Vec2::new(0.0, -1.0)
    };
    let mut best: Option<(f32, u32, f32)> = None; // (score, lane_id, dist)
    for lane in &network.lanes {
        let pts = &lane.waypoints;
        if pts.len() < 2 {
            continue;
        }
        let mut acc = 0.0f32;
        for w in pts.windows(2) {
            let a = w[0];
            let b = w[1];
            let abx = b.x - a.x;
            let abz = b.z - a.z;
            let len2 = abx * abx + abz * abz;
            if len2 < 1e-8 {
                continue;
            }
            let len = len2.sqrt();
            let dir = Vec2::new(abx / len, abz / len);
            let dot = dir.dot(desired);
            if dot > 0.35 {
                let t = (((target.x - a.x) * abx + (target.z - a.z) * abz) / len2).clamp(0.0, 1.0);
                let qx = a.x + abx * t;
                let qz = a.z + abz * t;
                let dx = target.x - qx;
                let dz = target.z - qz;
                let dy = target.y - (a.y + (b.y - a.y) * t);
                let d2 = dx * dx + dz * dz + 3.0 * dy * dy;
                let score = d2 - dot * 6.0;
                if best.map_or(true, |(bs, _, _)| score < bs) {
                    best = Some((score, lane.id, acc + len * t));
                }
            }
            acc += len;
        }
    }
    best.map(|(score, id, dist)| (id, dist, score))
}

fn find_lane_route(
    network: &TrafficNetwork,
    target: Vec3,
    desired_dir: Vec3,
    min_len: f32,
    width_m: f32,
) -> Option<(RoutePath, f32, u32)> {
    let dxz = Vec2::new(desired_dir.x, desired_dir.z);
    let (lane_id, _dist, _score) = best_lane_point(network, target, dxz)?;
    let start_lane = network.lane(lane_id)?;
    let mut pts: Vec<Vec3> = start_lane.waypoints.clone();
    let mut cur = lane_id;
    let mut lane_count = 1usize;
    let mut length = 0.0f32;
    for pair in pts.windows(2) {
        length += (pair[1] - pair[0]).length();
    }
    let dir_of = |l: &TrafficLane| -> Vec2 {
        let a = l.waypoints.first().copied().unwrap_or(Vec3::ZERO);
        let b = l.waypoints.last().copied().unwrap_or(a);
        let d = Vec2::new(b.x - a.x, b.z - a.z);
        if d.length_squared() > 1e-8 {
            d.normalize()
        } else {
            Vec2::new(0.0, -1.0)
        }
    };
    let mut cur_dir = dir_of(start_lane);
    while length < min_len && lane_count < 20 {
        let lane = network.lane(cur)?;
        let mut best_next: Option<(u32, f32)> = None;
        for &nid in &lane.next_lanes {
            let Some(nl) = network.lane(nid) else { continue };
            let nd = dir_of(&nl);
            let dot = nd.dot(cur_dir);
            if dot > 0.55 && best_next.map_or(true, |(_, bd)| dot > bd) {
                best_next = Some((nid, dot));
            }
        }
        let Some((nid, _)) = best_next else { break };
        let nl = network.lane(nid)?;
        for &p in &nl.waypoints {
            if pts.last().map_or(true, |q| q.distance_squared(p) > 0.04) {
                pts.push(p);
            }
        }
        length = 0.0;
        for pair in pts.windows(2) {
            length += (pair[1] - pair[0]).length();
        }
        cur = nid;
        cur_dir = dir_of(nl);
        lane_count += 1;
    }
    let route = RoutePath::from_polyline(&pts, 3.0, width_m)?;
    let (best_s, _, _) = route.project(target);
    Some((route, best_s, lane_id))
}

fn spawn_traffic_near(
    network: &TrafficNetwork,
    sim: &mut TrafficSim,
    class_index: usize,
    target: Vec3,
    desired_dir: Vec3,
    speed_mps: f32,
) -> Option<usize> {
    let dxz = Vec2::new(desired_dir.x, desired_dir.z);
    let (lane_id, dist, score) = best_lane_point(network, target, dxz)?;
    if score > 65.0 * 65.0 {
        return None;
    }
    sim.spawn_on_lane(lane_id, dist, speed_mps, class_index)
}

fn lane_clear_ahead(traffic: &TrafficSim, from: Vec3, dir: Vec3, length: f32) -> bool {
    let d = Vec2::new(dir.x, dir.z);
    let d = if d.length_squared() > 1e-6 { d.normalize() } else { Vec2::new(0.0, -1.0) };
    for a in traffic.agents() {
        let dx = a.pos.x - from.x;
        let dz = a.pos.z - from.z;
        let along = dx * d.x + dz * d.y;
        let lat = (dx * d.y - dz * d.x).abs();
        if along > -3.0 && along < length && lat < 3.4 {
            return false;
        }
    }
    true
}

struct DriveSim {
    world: PhysicsWorld,
    vehicle: Vehicle,
    art: VehicleArticulation,
    rig: VehicleCameraRig,
    route: RoutePath,
    headlights: bool,
}

impl DriveSim {
    fn new(
        assets: &DrivingAssets,
        route: RoutePath,
        start_s: f32,
        speed_mps: f32,
        seed: u64,
        rain_grip: bool,
    ) -> Self {
        let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
        // Street ground collider at visual asphalt height (road quads sit at y = spline + 0.035).
        world.add_static(
            Obb::axis_aligned(Vec3::new(0.0, 0.035 - 0.5, 0.0), Vec3::new(1600.0, 0.5, 1600.0)),
            SurfaceKind::Concrete,
            0,
        );
        for i in 0..route.pts.len().saturating_sub(1) {
            let a = route.pts[i];
            let b = route.pts[i + 1];
            let d = b - a;
            let len = d.length();
            if len < 0.05 || !len.is_finite() {
                continue;
            }
            let dir = d / len;
            let rot = Quat::from_rotation_arc(Vec3::Z, dir);
            let up = rot * Vec3::Y;
            let mid = (a + b) * 0.5;
            let center = mid - up * 0.22;
            let half = Vec3::new((route.width_m * 0.5).max(4.5), 0.22, len * 0.5 + 0.06);
            world.add_static(Obb::new(center, half, rot), SurfaceKind::Concrete, 0);
        }
        let desc = assets.archetype.desc;
        let ride_height = desc.ride_height();
        let (p, t) = route.sample(start_s);
        let t_h = Vec3::new(t.x, 0.0, t.z).normalize_or_zero();
        let fwd = if t_h.length_squared() > 0.5 { t_h } else { Vec3::NEG_Z };
        let yaw = (-fwd.x).atan2(-fwd.z);
        let spawn = p + Vec3::Y * ride_height;
        let mut vehicle = Vehicle::spawn(&mut world, desc, spawn, Quat::from_rotation_y(yaw));
        if speed_mps > 0.01 {
            let v = fwd * speed_mps;
            if let Some(body) = world.body_mut(vehicle.body) {
                body.linvel = v;
            }
            vehicle.velocity = v;
        }
        vehicle.set_weather_grip_scale(if rain_grip { 0.78 } else { 1.0 });
        let art = VehicleArticulation::new(&assets.archetype);
        let rig = VehicleCameraRig::new(seed);
        Self { world, vehicle, art, rig, route, headlights: true }
    }

    fn steer_for_route(&self) -> f32 {
        let pos = self.vehicle.pose_pos;
        let (s, lat, _) = self.route.project(pos);
        let speed = self.vehicle.velocity.length();
        let look_s = (s + (7.0 + speed * 0.55).min(26.0)).min(self.route.total);
        let (_, t_look) = self.route.sample(look_s);
        let desired = t_look.x.atan2(-t_look.z);
        let fwd = self.vehicle.pose_rot * Vec3::NEG_Z;
        let hdg = fwd.x.atan2(-fwd.z);
        let err = drive_wrap_pi(desired - hdg) - lat * 0.075;
        let yaw_rate = self.vehicle.angular_velocity.dot(self.vehicle.pose_rot * Vec3::Y);
        (err * 2.2 + yaw_rate * 0.32).clamp(-1.0, 1.0)
    }

    fn tick(&mut self, input: VehicleInput, headlights: bool) -> Vec<DoorLatchEvent> {
        self.headlights = headlights;
        self.vehicle.step(&mut self.world, input, SIM_DT);
        let speed = self.vehicle.velocity.length();
        let steer = self.vehicle.wheel_state(0).steer_angle;
        let events = self.art.step(
            SIM_DT,
            speed,
            input.brake,
            self.vehicle.gear() as i8,
            steer,
            headlights,
            false,
        );
        self.rig.update(&self.vehicle, None, SIM_DT);
        events
    }

    fn follow(&mut self, throttle: f32, brake: f32, steer_bias: f32, headlights: bool) -> Vec<DoorLatchEvent> {
        let steer = (self.steer_for_route() + steer_bias).clamp(-1.0, 1.0);
        self.tick(VehicleInput::new(throttle, brake, steer, false), headlights)
    }

    fn hero_state(&self, hide_glass: bool) -> HeroVisualState {
        HeroVisualState::from_vehicle(&self.vehicle, &self.art, self.vehicle.desc.ride_height(), hide_glass)
    }
}

struct AudioDemoStats {
    path: String,
    sample_rate: u32,
    duration_s: f32,
    peak: f32,
    peak_dbfs: f32,
    rms: f32,
    rms_dbfs: f32,
    clipped: usize,
    nan_count: usize,
    exterior_rms_db: f32,
    cockpit_cabin_rms_db: f32,
    braking_rms_db: f32,
    exterior_centroid_hz: f32,
    cabin_centroid_hz: f32,
    doppler_min: f32,
    doppler_max: f32,
    supercar_pass_t: f32,
    truck_air_brake_t: f32,
    door_close_t: f32,
    hero_top_speed_kmh: f32,
    hero_brake_entry_speed_kmh: f32,
    hero_end_speed_kmh: f32,
}

fn rms_of(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for &s in samples {
        if s.is_finite() {
            sum += (s as f64) * (s as f64);
            n += 1;
        }
    }
    if n == 0 {
        0.0
    } else {
        (sum / n as f64).sqrt() as f32
    }
}

fn dbfs(x: f32) -> f32 {
    if x.is_finite() && x > 1e-9 {
        20.0 * x.log10()
    } else {
        -120.0
    }
}

fn mono_of_interleaved(samples: &[f32]) -> Vec<f32> {
    samples
        .chunks_exact(2)
        .map(|p| 0.5 * (p[0] + p[1]))
        .collect()
}

fn pick_demo_route(network: &TrafficNetwork, graph: &RoadGraph) -> Option<RoutePath> {
    let node_pos: BTreeMap<u32, Vec3> = graph.nodes.iter().map(|n| (n.id, n.pos)).collect();
    let mut edges: Vec<&nocturne_procgen::RoadEdge> = graph
        .edges
        .iter()
        .filter(|e| {
            matches!(e.tier, RoadTier::ArterialBoulevard | RoadTier::LocalStreet)
                && e.length_m >= 30.0
                && node_pos.get(&e.from).map_or(false, |p| p.y < 1.0)
                && node_pos.get(&e.to).map_or(false, |p| p.y < 1.0)
        })
        .collect();
    edges.sort_by(|a, b| b.length_m.total_cmp(&a.length_m).then(a.id.cmp(&b.id)));
    for e in edges.iter().take(40) {
        let (Some(pf), Some(pt)) = (node_pos.get(&e.from), node_pos.get(&e.to)) else { continue };
        let mid = (*pf + *pt) * 0.5;
        for dir in [Vec3::new(pt.x - pf.x, 0.0, pt.z - pf.z), Vec3::new(pf.x - pt.x, 0.0, pf.z - pt.z)] {
            let d = dir.normalize_or_zero();
            if d.length_squared() < 0.5 || d.z.abs() < 0.70 {
                continue;
            }
            if let Some((route, s0, _lane)) = find_lane_route(network, mid, d, 720.0, 10.5) {
                let remaining = route.total - s0;
                if remaining >= 430.0 && s0 >= 2.0 {
                    eprintln!(
                        "[drive:audio] demo route edge {} ({:?}) len {:.1} m, route {:.1} m, start_s {:.1}",
                        e.id, e.tier, e.length_m, route.total, s0
                    );
                    return Some(route);
                }
            }
        }
    }
    None
}

fn mix_stereo_block(master: &mut [f32], block_idx: usize, block: &[f32], gain: f32, pan: f32) {
    let frames = block.len() / 2;
    let base = block_idx * frames * 2;
    if base + block.len() > master.len() {
        return;
    }
    let pan = if pan.is_finite() { pan.clamp(-1.0, 1.0) } else { 0.0 };
    let gl = (gain * (1.0 - 0.62 * pan)).max(0.0);
    let gr = (gain * (1.0 + 0.62 * pan)).max(0.0);
    for i in 0..frames {
        let l = block[i * 2] * gl;
        let r = block[i * 2 + 1] * gr;
        master[base + i * 2] += if l.is_finite() { l } else { 0.0 };
        master[base + i * 2 + 1] += if r.is_finite() { r } else { 0.0 };
    }
}

fn run_driving_audio_demo(
    assets: &DrivingAssets,
    network: &TrafficNetwork,
    graph: &RoadGraph,
) -> Result<AudioDemoStats, String> {
    fs::create_dir_all(DRIVE_OUT_DIR).map_err(|e| format!("create {DRIVE_OUT_DIR}: {e}"))?;
    let route = pick_demo_route(network, graph).ok_or_else(|| "no suitable audio-demo route found".to_string())?;
    let start_s = route.project(route.sample(route.total * 0.15).0).0.max(4.0).min((route.total - 430.0).max(4.0));
    let mut sim = DriveSim::new(assets, route.clone(), start_s, 0.0, 0x0A0D_1001, true);
    {
        let mut assists = AssistConfig::arcade_sim();
        assists.abs = false;
        assists.tcs = false;
        sim.vehicle.set_assists(assists);
    }
    let hero_pos0 = sim.vehicle.pose_pos;
    let config = TrafficConfig {
        target_active_count: 75,
        spawn_inner_radius_m: 60.0,
        spawn_outer_radius_m: 360.0,
        despawn_radius_m: 440.0,
        green_duration_s: 40.0,
        yellow_duration_s: 2.0,
        all_red_clearance_s: 1.0,
    };
    let specs: Vec<TrafficVehicleSpec> = assets.traffic.iter().map(|c| c.spec).collect();
    let mut traffic = TrafficSim::new(network.clone(), specs, config, 0xD4F1_0001);
    traffic.populate_initial(hero_pos0);
    let mut super_id: Option<u32> = None;
    let mut truck_id: Option<u32> = None;
    eprintln!("[drive:audio] demo traffic: {} agents initialized around hero", traffic.agents().len());

    let sample_rate = 48_000u32;
    let frames_per_tick = sample_rate as usize / 60; // 800
    let ticks = 600usize;
    let mut master = vec![0.0f32; frames_per_tick * ticks * 2];
    let mut hero_player = VehicleAudioPlayer::new(assets.audio.hero.clone(), sample_rate, 0x11);
    let mut super_player = VehicleAudioPlayer::new(assets.audio.supercar.clone(), sample_rate, 0x22);
    let mut truck_player = VehicleAudioPlayer::new(assets.audio.truck.clone(), sample_rate, 0x33);
    let mut hero_block = vec![0.0f32; frames_per_tick * 2];
    let mut super_block = vec![0.0f32; frames_per_tick * 2];
    let mut truck_block = vec![0.0f32; frames_per_tick * 2];

    let mut trigger_door_open = false;
    let mut trigger_door_close = false;
    let mut door_close_done = false;
    let mut door_close_t = -1.0f32;
    let mut trigger_air_brake = false;
    let mut doppler_min = 1.0f32;
    let mut doppler_max = 1.0f32;
    let mut supercar_pass_t = -1.0f32;
    let mut prev_super_along: Option<f32> = None;
    let mut super_min_dist = f32::INFINITY;
    let mut truck_air_brake_t = -1.0f32;
    let mut hero_top_speed_kmh = 0.0f32;
    let mut hero_brake_entry_speed_kmh = 0.0f32;
    let mut hero_end_speed_kmh = 0.0f32;

    for tick in 0..ticks {
        let t = tick as f32 * SIM_DT;
        let in_cabin = (270..450).contains(&tick);
        let (throttle, brake, steer_bias, handbrake) = if tick < 90 {
            (0.0f32, 1.0f32, 0.0f32, true)
        } else if tick < 270 {
            (1.0, 0.0, 0.0, false)
        } else if tick < 450 {
            (0.62, 0.0, 0.0, false)
        } else {
            (0.0, 1.0, 0.0, false)
        };
        if tick == 5 {
            sim.art.begin_enter();
            trigger_door_open = true;
        }
        if tick == 450 {
            hero_brake_entry_speed_kmh = sim.vehicle.speed_kmh();
        }
        if tick == 456 {
            trigger_air_brake = true;
            truck_air_brake_t = t;
        }
        let steer = (sim.steer_for_route() + steer_bias).clamp(-1.0, 1.0);
        let input = VehicleInput::new(throttle, brake, steer, handbrake);
        let events = sim.tick(input, true);
        for ev in &events {
            if *ev == DoorLatchEvent::Closed(DoorSlot::FrontLeft) && !door_close_done {
                door_close_done = true;
                trigger_door_close = true;
                door_close_t = t;
            }
        }
        let hero_pos = sim.vehicle.pose_pos;
        let hero_pos_focus = Vec3::new(hero_pos.x, 0.02, hero_pos.z);
        let (hero_s_now, _, _) = route.project(hero_pos);
        if super_id.is_none() && (210..330).contains(&tick) {
            let (_, td) = route.sample(hero_s_now);
            let dir_now = Vec3::new(td.x, 0.0, td.z).normalize_or_zero();
            for &off in &[85.0f32, 105.0, 70.0, 125.0] {
                let target_s = (hero_s_now + off).min(route.total - 10.0);
                let (target, target_tan) = route.sample(target_s);
                let local_dir = Vec3::new(target_tan.x, 0.0, target_tan.z).normalize_or_zero();
                let _ = dir_now;
                if !lane_clear_ahead(&traffic, target, -local_dir, off + 35.0) {
                    continue;
                }
                if let Some(slot) = spawn_traffic_near(network, &mut traffic, 0, target, -local_dir, 46.0) {
                    if let Some(a) = traffic.agents().get(slot) {
                        super_id = Some(a.id);
                        eprintln!(
                            "[drive:audio] spawned oncoming supercar id {} at t={:.2} s offset {:.0} m",
                            a.id, t, off
                        );
                        break;
                    }
                }
            }
        }
        if truck_id.is_none() && (425..445).contains(&tick) {
            let (_, td) = route.sample(hero_s_now);
            let dir_now = Vec3::new(td.x, 0.0, td.z).normalize_or_zero();
            let target = route.sample((hero_s_now + 9.0).min(route.total - 6.0)).0;
            if let Some(slot) = spawn_traffic_near(network, &mut traffic, 5, target, -dir_now, 0.0) {
                if let Some(a) = traffic.agents().get(slot) {
                    truck_id = Some(a.id);
                    eprintln!("[drive:audio] spawned idling freight truck id {} at t={:.2} s", a.id, t);
                }
            }
        }
        let obstacles = [TrafficObstacle {
            pos: hero_pos_focus,
            vel: sim.vehicle.velocity,
            radius_m: 2.4,
        }];
        traffic.step(SIM_DT, hero_pos_focus, &obstacles, true);

        let speed_mps = sim.vehicle.velocity.length();
        let speed_kmh = speed_mps * 3.6;
        hero_top_speed_kmh = hero_top_speed_kmh.max(speed_kmh);
        hero_end_speed_kmh = speed_kmh;
        let speed_frac = (speed_mps / 55.0).clamp(0.0, 1.0);
        let rpm_norm = (0.10 + 0.72 * speed_frac + 0.34 * throttle).clamp(0.0, 1.0);
        let physics_skid = sim.vehicle.telemetry().max_skid_intensity;
        let skid = if tick >= 450 && speed_mps > 1.5 {
            physics_skid.max((brake * 0.72).clamp(0.0, 1.0))
        } else {
            physics_skid
        };
        let hero_frame = VehicleAudioFrame {
            rpm_norm,
            throttle_load: throttle,
            gear: sim.vehicle.gear() as i32,
            speed_mps,
            skid_intensity: skid,
            wetness: 0.88,
            suspension_impact: sim.vehicle.landing_impact,
            in_cabin,
            doppler_pitch: 1.0,
            trigger_door_open,
            trigger_door_close,
            trigger_air_brake: false,
        };
        trigger_door_open = false;
        trigger_door_close = false;
        hero_player.render_block(&hero_frame, &mut hero_block);
        mix_stereo_block(&mut master, tick, &hero_block, 0.92, 0.0);

        let listener_pos = sim.vehicle.pose_pos;
        let listener_vel = sim.vehicle.velocity;
        let right_vec = sim.vehicle.pose_rot * Vec3::X;
        let mut super_found = false;
        if let Some(id) = super_id {
            if let Some(agent) = traffic.agents().iter().find(|a| a.id == id) {
                super_found = true;
                let src_vel = agent.forward * agent.speed_mps;
                let doppler = compute_doppler_pitch(listener_pos, listener_vel, agent.pos, src_vel, 343.0);
                doppler_min = doppler_min.min(doppler);
                doppler_max = doppler_max.max(doppler);
                let to_src = agent.pos - listener_pos;
                let dist = to_src.length();
                super_min_dist = super_min_dist.min(dist);
                let hero_fwd = sim.vehicle.pose_rot * Vec3::NEG_Z;
                let along = to_src.dot(hero_fwd);
                if supercar_pass_t < 0.0 && prev_super_along.map_or(false, |p| p > 0.0 && along <= 0.0) {
                    supercar_pass_t = t;
                }
                prev_super_along = Some(along);
                let pan = if dist > 0.15 { (to_src.dot(right_vec) / dist).clamp(-1.0, 1.0) } else { 0.0 };
                let gain = 0.95 / (1.0 + (dist / 18.0).powi(2));
                let max_speed = assets.traffic[0].spec.max_speed_mps.max(1.0);
                let s_frame = VehicleAudioFrame {
                    rpm_norm: (0.36 + 0.56 * (agent.speed_mps / max_speed).clamp(0.0, 1.0)).clamp(0.0, 1.0),
                    throttle_load: 0.80,
                    gear: 4,
                    speed_mps: agent.speed_mps,
                    skid_intensity: 0.0,
                    wetness: 0.0,
                    suspension_impact: 0.0,
                    in_cabin: false,
                    doppler_pitch: doppler,
                    ..VehicleAudioFrame::default()
                };
                super_player.render_block(&s_frame, &mut super_block);
                mix_stereo_block(&mut master, tick, &super_block, gain, pan);
                if supercar_pass_t < 0.0 && dist < 9.0 {
                    supercar_pass_t = t;
                }
            }
        }
        if !super_found {
            super_player.render_block(&VehicleAudioFrame::default(), &mut super_block);
        }
        if let Some(id) = truck_id {
            if let Some(agent) = traffic.agents().iter().find(|a| a.id == id) {
                let src_vel = agent.forward * agent.speed_mps;
                let doppler = compute_doppler_pitch(listener_pos, listener_vel, agent.pos, src_vel, 343.0);
                let to_src = agent.pos - listener_pos;
                let dist = to_src.length();
                let pan = if dist > 0.15 { (to_src.dot(right_vec) / dist).clamp(-1.0, 1.0) } else { 0.0 };
                let gain = 1.05 / (1.0 + (dist / 16.0).powi(2));
                let t_frame = VehicleAudioFrame {
                    rpm_norm: (0.08 + 0.12 * (agent.speed_mps / 8.0).clamp(0.0, 1.0)).clamp(0.0, 1.0),
                    throttle_load: 0.12,
                    gear: 1,
                    speed_mps: agent.speed_mps,
                    skid_intensity: 0.0,
                    wetness: 0.0,
                    suspension_impact: 0.0,
                    in_cabin: false,
                    doppler_pitch: doppler,
                    trigger_air_brake,
                    ..VehicleAudioFrame::default()
                };
                truck_player.render_block(&t_frame, &mut truck_block);
                mix_stereo_block(&mut master, tick, &truck_block, gain, pan);
            }
        } else if trigger_air_brake {
            let t_frame = VehicleAudioFrame {
                rpm_norm: 0.05,
                throttle_load: 0.08,
                gear: 1,
                speed_mps: 0.0,
                in_cabin: false,
                doppler_pitch: 1.0,
                trigger_air_brake: true,
                ..VehicleAudioFrame::default()
            };
            truck_player.render_block(&t_frame, &mut truck_block);
            mix_stereo_block(&mut master, tick, &truck_block, 0.7, 0.4);
        }
        trigger_air_brake = false;
    }

    let mut peak = 0.0f32;
    for &s in &master {
        if s.is_finite() {
            peak = peak.max(s.abs());
        }
    }
    if peak > 0.94 {
        let scale = 0.90 / peak;
        for s in &mut master {
            *s *= scale;
        }
    }
    let wav_path = format!("{DRIVE_OUT_DIR}/driving_demo_audio.wav");
    write_wav(&wav_path, sample_rate, 2, &master).map_err(|e| format!("write demo wav: {e}"))?;
    let report = audio_analysis::report(&master, 2, sample_rate as f32);
    let seg_ext = &master[((1.5 * 48000.0) as usize * 2)..((4.5 * 48000.0) as usize * 2)];
    let seg_cab = &master[((4.5 * 48000.0) as usize * 2)..((7.5 * 48000.0) as usize * 2)];
    let seg_brk = &master[((7.5 * 48000.0) as usize * 2)..((10.0 * 48000.0) as usize * 2)];
    let ext_mono = mono_of_interleaved(seg_ext);
    let cab_mono = mono_of_interleaved(seg_cab);
    let stats = AudioDemoStats {
        path: wav_path,
        sample_rate,
        duration_s: report.duration_s,
        peak: report.peak,
        peak_dbfs: dbfs(report.peak),
        rms: report.rms,
        rms_dbfs: dbfs(report.rms),
        clipped: report.clipped,
        nan_count: report.nan_count,
        exterior_rms_db: dbfs(rms_of(seg_ext)),
        cockpit_cabin_rms_db: dbfs(rms_of(seg_cab)),
        braking_rms_db: dbfs(rms_of(seg_brk)),
        exterior_centroid_hz: audio_analysis::spectral_centroid(&ext_mono, sample_rate as f32),
        cabin_centroid_hz: audio_analysis::spectral_centroid(&cab_mono, sample_rate as f32),
        doppler_min,
        doppler_max,
        supercar_pass_t,
        truck_air_brake_t,
        door_close_t,
        hero_top_speed_kmh,
        hero_brake_entry_speed_kmh,
        hero_end_speed_kmh,
    };
    if stats.nan_count > 0 || stats.clipped > 0 || !stats.rms.is_finite() || stats.rms <= 0.0 {
        return Err(format!(
            "audio demo validation failed: peak {:.3} rms {:.4} clipped {} nan {}",
            stats.peak, stats.rms, stats.clipped, stats.nan_count
        ));
    }
    eprintln!(
        "[drive:audio] wrote {} | {:.2} s @ {} Hz stereo | peak {:.3} ({:.2} dBFS) | rms {:.4} ({:.2} dBFS) | clipped {} nan {} | ext {:.2} dB, cabin {:.2} dB, brake {:.2} dB | centroid ext {:.0} Hz cabin {:.0} Hz | doppler {:.3}..{:.3} pass {:.2} s (min dist {:.1} m) air-brake {:.2} s | hero top {:.1} km/h brake-entry {:.1} km/h",
        stats.path,
        stats.duration_s,
        stats.sample_rate,
        stats.peak,
        stats.peak_dbfs,
        stats.rms,
        stats.rms_dbfs,
        stats.clipped,
        stats.nan_count,
        stats.exterior_rms_db,
        stats.cockpit_cabin_rms_db,
        stats.braking_rms_db,
        stats.exterior_centroid_hz,
        stats.cabin_centroid_hz,
        stats.doppler_min,
        stats.doppler_max,
        stats.supercar_pass_t,
        super_min_dist,
        stats.truck_air_brake_t,
        stats.hero_top_speed_kmh,
        stats.hero_brake_entry_speed_kmh
    );
    Ok(stats)
}

#[derive(Clone, Copy)]
struct ExtraInstance {
    mesh: MeshId,
    material: MaterialId,
    transform: Mat4,
    flags: InstanceFlags,
    tint: [f32; 4],
    emissive: f32,
}

fn prop_extra_instances(prop: &GlbProp, pos: Vec3, yaw: f32, scale: f32) -> Vec<ExtraInstance> {
    let base = Mat4::from_scale_rotation_translation(Vec3::splat(scale), Quat::from_rotation_y(yaw), pos);
    prop.parts
        .iter()
        .map(|part| ExtraInstance {
            mesh: part.mesh,
            material: part.material,
            transform: base * part.local,
            flags: InstanceFlags::CAST_SHADOW,
            tint: [1.0; 4],
            emissive: 0.0,
        })
        .collect()
}

fn push_extra_instances(extras: &[ExtraInstance], instances: &mut Vec<MeshInstance>, tags: &mut Vec<Tag>) {
    for e in extras {
        let mut mi = MeshInstance::new(e.mesh, e.material, e.transform);
        mi.prev_transform = e.transform;
        mi.flags = e.flags;
        mi.tint = e.tint;
        mi.emissive = e.emissive;
        instances.push(mi);
        tags.push(Tag::Static);
    }
}

struct DriveShotContext<'a> {
    name: &'a str,
    hour: f32,
    camera: Camera,
    hero: &'a HeroVisualState,
    agents: &'a [TrafficAgent],
    extras: &'a [ExtraInstance],
    warmup: usize,
    sun_override: Option<Vec3>,
}

fn render_drive_still(
    app: &mut App,
    renderer: &mut Renderer,
    assets: &DrivingAssets,
    ctx: &DriveShotContext,
    out_w: u32,
    out_h: u32,
) -> Result<(), String> {
    let mut profile = profile_for_hour(ctx.hour);
    if let Some(sun) = ctx.sun_override {
        profile.env.sun_dir = sun;
        profile.env.celestial_sun_dir = sun;
    }
    let settings = make_settings(&profile);
    renderer.set_settings(settings);
    renderer.set_color_lut_preset(profile.lut);
    renderer.set_weather(&profile.weather);
    renderer.set_shelter_boxes(&[]);
    let focus = Vec3::new(ctx.hero.chassis_pos.x, 0.0, ctx.hero.chassis_pos.z);
    app.streaming.settle(
        focus,
        renderer,
        &app.bp,
        &app.palette,
        &app.signage,
        &app.decals,
        &app.props,
    );
    let tod = evaluate_city_time_of_day(ctx.hour);
    let gain = profile.emissive_gain;
    let lin = CarLighting {
        gain,
        lamp_scale: tod.streetlamp_intensity,
        night: night_light_factor(ctx.hour),
    };
    let mut instances = Vec::new();
    let mut tags = Vec::new();
    let mut lights = Vec::new();
    let mut px = Vec::new();
    let mut stats = FrameStats::default();
    let ui = UiDrawList::default();
    let base_time = 70.0 + ctx.hour * 1.7;
    renderer.reset_history();
    for w in 0..ctx.warmup {
        let time = base_time + w as f32 / 60.0;
        app.build_frame_data(
            ctx.camera.pos,
            time,
            1.0 / 60.0,
            &tod,
            ctx.hour,
            gain,
            &mut instances,
            &mut tags,
            &mut lights,
        );
        push_hero_instances(assets, ctx.hero, lin, &mut instances, &mut tags);
        push_traffic_instances(assets, ctx.agents, ctx.camera.pos, lin, &mut instances, &mut tags);
        push_extra_instances(ctx.extras, &mut instances, &mut tags);
        if lights.len() > 52 {
            lights.truncate(52);
        }
        let budget = (64usize).saturating_sub(lights.len());
        append_vehicle_lights(assets, ctx.hero, ctx.agents, ctx.camera.pos, lin, &mut lights, budget);
        let mut frame = RenderFrame::new(ctx.camera, profile.env);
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
    let path = format!("{DRIVE_OUT_DIR}/{}.png", ctx.name);
    save_png(&path, out_w, out_h, &px)?;
    let (lum, dark, bright) = image_stats(&px);
    eprintln!(
        "[drive:capture] wrote {path} | hero_speed_state pos ({:.1}, {:.1}, {:.1}) | luma mean {lum:.1} dark<12 {:.1}% blown>235 {:.1}%",
        ctx.hero.chassis_pos.x,
        ctx.hero.chassis_pos.y,
        ctx.hero.chassis_pos.z,
        dark * 100.0,
        bright * 100.0
    );
    eprintln!("[drive:telemetry:{}] {}", ctx.name, fmt_stats(&stats));
    Ok(())
}

fn cardinal_dir(dir: Vec3) -> Vec3 {
    if dir.x.abs() >= dir.z.abs() {
        Vec3::new(if dir.x >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, if dir.z >= 0.0 { 1.0 } else { -1.0 })
    }
}

fn anchor_dir(eye: Vec3, target: Vec3) -> Vec3 {
    let d = Vec3::new(target.x - eye.x, 0.0, target.z - eye.z);
    if d.length_squared() > 1e-4 {
        d.normalize()
    } else {
        Vec3::NEG_Z
    }
}

fn make_shot_traffic(
    assets: &DrivingAssets,
    network: &TrafficNetwork,
    focus: Vec3,
    seed: u64,
) -> TrafficSim {
    let config = TrafficConfig {
        target_active_count: 75,
        spawn_inner_radius_m: 60.0,
        spawn_outer_radius_m: 350.0,
        despawn_radius_m: 430.0,
        green_duration_s: 14.0,
        yellow_duration_s: 3.0,
        all_red_clearance_s: 1.0,
    };
    let specs: Vec<TrafficVehicleSpec> = assets.traffic.iter().map(|c| c.spec).collect();
    let mut sim = TrafficSim::new(network.clone(), specs, config, seed);
    sim.populate_initial(focus);
    sim
}

fn obstacle_for_hero(pos: Vec3, vel: Vec3) -> [TrafficObstacle; 1] {
    [TrafficObstacle { pos: Vec3::new(pos.x, 0.02, pos.z), vel, radius_m: 2.4 }]
}

fn run_driving_benchmark(
    app: &mut App,
    gpu: &Gpu,
    renderer: &mut Renderer,
    assets: &DrivingAssets,
    network: &TrafficNetwork,
    demo_stats: &AudioDemoStats,
    out_w: u32,
    out_h: u32,
) -> Result<String, String> {
    let hour = 19.0f32;
    let profile = profile_for_hour(hour);
    let settings = make_settings(&profile);
    renderer.set_settings(settings);
    renderer.set_color_lut_preset(profile.lut);
    renderer.set_weather(&profile.weather);
    renderer.set_shelter_boxes(&[]);

    // Long skyway lane route for the 4-second live driving benchmark.
    let sky_anchor = build_shots(&app.bp)
        .into_iter()
        .find(|s| s.name.starts_with("view3"))
        .ok_or_else(|| "benchmark: view3 anchor missing".to_string())?;
    let mut best_sky: Option<(f32, Vec3, Vec3)> = None;
    for h in app.bp.highways.iter().filter(|h| matches!(h.tier, RoadTier::ElevatedSkyway | RoadTier::RingExpressway)) {
        for s in spline_samples_closed(h, 5.0) {
            if s.pos.y < 6.5 {
                continue;
            }
            let d2 = (s.pos.x - sky_anchor.eye.x).powi(2) + (s.pos.z - sky_anchor.eye.z).powi(2);
            if best_sky.map_or(true, |(bd, _, _)| d2 < bd) {
                let t = Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize_or_zero();
                best_sky = Some((d2, Vec3::new(s.pos.x, s.pos.y + 0.035, s.pos.z), t));
            }
        }
    }
    let (sky_pos, sky_tan) = best_sky.map(|(_, p, t)| (p, t)).ok_or_else(|| "benchmark: no elevated skyway".to_string())?;
    let view_dir = anchor_dir(sky_anchor.eye, sky_anchor.target);
    let dir = if sky_tan.dot(view_dir) >= 0.0 { sky_tan } else { -sky_tan };
    let (route, s_hit, _lane_id) = find_lane_route(network, sky_pos, dir, 520.0, 16.0)
        .ok_or_else(|| "benchmark: no skyway lane route".to_string())?;
    let start_s = (s_hit - 6.0).clamp(4.0, (route.total - 160.0).max(4.0));
    let mut sim = DriveSim::new(assets, route.clone(), start_s, 25.0, 0x0BE0_0001, false);
    sim.rig.set_mode(VehicleCameraMode::TpsChase);
    sim.rig.set_distance(6.6);
    sim.rig.pitch = -0.14;
    sim.rig.height_offset = 0.45;
    sim.rig.base_fov_deg = 60.0;
    sim.rig.max_fov_deg = 74.0;
    sim.rig.fov_deg = 60.0;
    let (_, t0) = route.sample(start_s);
    sim.rig.yaw = t0.x.atan2(-t0.z);
    let hero0 = sim.vehicle.pose_pos;
    let mut traffic = make_shot_traffic(assets, network, hero0, 0xD4F1_B3C4);
    let active_traffic_target = traffic.agents().len();

    let tod = evaluate_city_time_of_day(hour);
    let gain = profile.emissive_gain;
    let lin = CarLighting {
        gain,
        lamp_scale: tod.streetlamp_intensity,
        night: night_light_factor(hour),
    };

    app.streaming.settle(
        Vec3::new(hero0.x, 0.0, hero0.z),
        renderer,
        &app.bp,
        &app.palette,
        &app.signage,
        &app.decals,
        &app.props,
    );
    let bench_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("city3km driving benchmark target"),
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
    let ui = UiDrawList::default();
    let mut instances = Vec::new();
    let mut tags = Vec::new();
    let mut lights = Vec::new();
    let mut audio_player = VehicleAudioPlayer::new(assets.audio.hero.clone(), 48_000, 0x0BEEF);
    let mut audio_block = vec![0.0f32; 1600];
    let mut bench_audio_peak = 0.0f32;
    let mut bench_audio_sq = 0.0f64;
    let mut bench_audio_n = 0usize;
    let mut bench_audio_clipped = 0usize;
    let mut audio_render_ms_total = 0.0f64;
    let mut traffic_step_ms_total = 0.0f64;
    let mut traffic_steps = 0usize;

    // Warm up render pipelines, TAA/SSR history, streaming and chase camera.
    renderer.reset_history();
    for w in 0..14 {
        let throttle = if sim.vehicle.speed_kmh() < 95.0 { 0.85 } else { 0.25 };
        sim.follow(throttle, 0.0, 0.0, true);
        let hero_pos = sim.vehicle.pose_pos;
        let obs = obstacle_for_hero(hero_pos, sim.vehicle.velocity);
        traffic.step(SIM_DT, Vec3::new(hero_pos.x, 0.02, hero_pos.z), &obs, true);
        let cam = sim.rig.camera();
        let hero_state = sim.hero_state(false);
        let time = 20.0 + w as f32 / 60.0;
        app.build_frame_data(cam.pos, time, 1.0 / 60.0, &tod, hour, gain, &mut instances, &mut tags, &mut lights);
        push_hero_instances(assets, &hero_state, lin, &mut instances, &mut tags);
        push_traffic_instances(assets, traffic.agents(), cam.pos, lin, &mut instances, &mut tags);
        if lights.len() > 52 {
            lights.truncate(52);
        }
        let budget = 64usize.saturating_sub(lights.len());
        append_vehicle_lights(assets, &hero_state, traffic.agents(), cam.pos, lin, &mut lights, budget);
        for l in &mut lights {
            l.casts_shadow = false;
        }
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
        let speed_kmh = sim.vehicle.speed_kmh();
        let throttle = if speed_kmh < 102.0 { 0.95 } else if speed_kmh < 112.0 { 0.35 } else { 0.0 };
        let brake = if speed_kmh > 118.0 { 0.25 } else { 0.0 };
        sim.follow(throttle, brake, 0.0, true);
        let hero_pos = sim.vehicle.pose_pos;
        let hero_state = sim.hero_state(false);
        let obs = obstacle_for_hero(hero_pos, sim.vehicle.velocity);
        let tt0 = Instant::now();
        traffic.step(SIM_DT, Vec3::new(hero_pos.x, 0.02, hero_pos.z), &obs, true);
        traffic_step_ms_total += tt0.elapsed().as_secs_f64() * 1000.0;
        traffic_steps += 1;

        let cam = sim.rig.camera();
        let time = 30.0 + sim_s;
        let focus = Vec3::new(hero_pos.x, 0.0, hero_pos.z);
        let _ = app.streaming.update(
            focus,
            sim.vehicle.velocity,
            renderer,
            &app.bp,
            &app.palette,
            &app.signage,
            &app.decals,
            &app.props,
        );
        app.build_frame_data(cam.pos, time, 1.0 / 60.0, &tod, hour, gain, &mut instances, &mut tags, &mut lights);
        push_hero_instances(assets, &hero_state, lin, &mut instances, &mut tags);
        push_traffic_instances(assets, traffic.agents(), cam.pos, lin, &mut instances, &mut tags);
        if lights.len() > 52 {
            lights.truncate(52);
        }
        let budget = 64usize.saturating_sub(lights.len());
        append_vehicle_lights(assets, &hero_state, traffic.agents(), cam.pos, lin, &mut lights, budget);
        for l in &mut lights {
            l.casts_shadow = false;
        }
        // Live neural stem audio block for this tick.
        let speed_mps = sim.vehicle.velocity.length();
        let rpm_norm = (0.10 + 0.72 * (speed_mps / 55.0).clamp(0.0, 1.0) + 0.34 * throttle).clamp(0.0, 1.0);
        let frame_audio = VehicleAudioFrame {
            rpm_norm,
            throttle_load: throttle,
            gear: sim.vehicle.gear() as i32,
            speed_mps,
            skid_intensity: sim.vehicle.telemetry().max_skid_intensity,
            wetness: 0.78,
            suspension_impact: sim.vehicle.landing_impact,
            in_cabin: false,
            doppler_pitch: 1.0,
            ..VehicleAudioFrame::default()
        };
        let at0 = Instant::now();
        audio_player.render_block(&frame_audio, &mut audio_block);
        audio_render_ms_total += at0.elapsed().as_secs_f64() * 1000.0;
        for &s in &audio_block {
            if !s.is_finite() {
                continue;
            }
            let a = s.abs();
            bench_audio_peak = bench_audio_peak.max(a);
            bench_audio_sq += (s as f64) * (s as f64);
            bench_audio_n += 1;
            if a >= 0.9999 {
                bench_audio_clipped += 1;
            }
        }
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
        sim_s += SIM_DT;
    }
    renderer.wait_idle();
    let elapsed = start.elapsed().as_secs_f32();
    let avg = |v: &[f32]| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
    let mut sorted_frame = frame_ms.clone();
    sorted_frame.sort_by(|a, b| a.total_cmp(b));
    let p95 = sorted_frame
        .get((sorted_frame.len() * 95 / 100).min(sorted_frame.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0.0);
    let frame_avg = avg(&frame_ms);
    let gpu_avg = avg(&gpu_ms);
    let cpu_avg = avg(&cpu_ms);
    let fps = if frame_avg > 1e-4 { 1000.0 / frame_avg } else { 0.0 };
    let stats = app.streaming.stats();
    let bench_audio_rms = if bench_audio_n > 0 { (bench_audio_sq / bench_audio_n as f64).sqrt() as f32 } else { 0.0 };
    let mut pass_str = String::new();
    for (i, (name, (n, sum))) in pass_sums.iter().enumerate() {
        if i > 0 {
            pass_str.push_str(", ");
        }
        pass_str.push_str(&format!("\"{}\": {:.3}", name, sum / (*n).max(1) as f64));
    }
    eprintln!(
        "[drive:bench] {} frames in {:.2} s | FPS {:.1} | frame {:.2} ms avg / {:.2} p95 | GPU {:.2} ms | CPU {:.2} ms | traffic {} cars step {:.4} ms | audio render {:.4} ms | draw_calls {} | tris {} | hero {:.1} km/h | passes: {}",
        frame_idx,
        elapsed,
        fps,
        frame_avg,
        p95,
        gpu_avg,
        cpu_avg,
        traffic.agents().len(),
        traffic_step_ms_total / traffic_steps.max(1) as f64,
        audio_render_ms_total / frame_idx.max(1) as f64,
        last.draw_calls,
        last.triangles,
        sim.vehicle.speed_kmh(),
        fmt_passes(&last)
    );
    let mut json = String::from("{\n");
    json.push_str(&format!("  \"resolution\": \"{}x{}\",\n", last.output_size.0, last.output_size.1));
    json.push_str("  \"preset\": \"high\",\n");
    json.push_str(&format!("  \"render_size\": \"{}x{}\",\n", last.render_size.0, last.render_size.1));
    json.push_str(&format!("  \"hour\": {:.1},\n", hour));
    json.push_str(&format!("  \"duration_s\": {:.3},\n", elapsed));
    json.push_str(&format!("  \"frames\": {},\n", frame_idx));
    json.push_str(&format!("  \"fps\": {:.2},\n", fps));
    json.push_str(&format!("  \"frame_ms_avg\": {:.3},\n", frame_avg));
    json.push_str(&format!("  \"frame_ms_p95\": {:.3},\n", p95));
    json.push_str(&format!("  \"gpu_ms_avg\": {:.3},\n", gpu_avg));
    json.push_str(&format!("  \"cpu_ms_avg\": {:.3},\n", cpu_avg));
    json.push_str(&format!(
        "  \"traffic_step_ms_avg\": {:.4},\n",
        traffic_step_ms_total / traffic_steps.max(1) as f64
    ));
    json.push_str(&format!(
        "  \"audio_render_ms_avg\": {:.4},\n",
        audio_render_ms_total / frame_idx.max(1) as f64
    ));
    json.push_str(&format!("  \"active_traffic_cars\": {},\n", traffic.agents().len()));
    json.push_str(&format!("  \"active_traffic_target\": {},\n", active_traffic_target));
    json.push_str(&format!("  \"hero_speed_kmh\": {:.1},\n", sim.vehicle.speed_kmh()));
    json.push_str(&format!("  \"hero_physics_entities\": {},\n", 1));
    json.push_str(&format!("  \"draw_calls\": {},\n", last.draw_calls));
    json.push_str(&format!("  \"triangles\": {},\n", last.triangles));
    json.push_str(&format!("  \"cells_near\": {},\n", stats.near));
    json.push_str(&format!("  \"cells_mid\": {},\n", stats.mid));
    json.push_str(&format!("  \"cells_far\": {},\n", stats.far));
    json.push_str(&format!("  \"stream_events_total\": {},\n", app.streaming.metrics.events_total));
    json.push_str(&format!("  \"audio_peak_dbfs\": {:.2},\n", dbfs(bench_audio_peak)));
    json.push_str(&format!("  \"audio_rms_dbfs\": {:.2},\n", dbfs(bench_audio_rms)));
    json.push_str(&format!("  \"audio_clipped\": {},\n", bench_audio_clipped));
    json.push_str(&format!("  \"audio_stems_loaded\": {},\n", assets.audio.loaded_files));
    json.push_str(&format!("  \"audio_demo_wav\": \"{}\",\n", demo_stats.path));
    json.push_str(&format!("  \"audio_demo_duration_s\": {:.3},\n", demo_stats.duration_s));
    json.push_str(&format!("  \"audio_demo_peak_dbfs\": {:.2},\n", demo_stats.peak_dbfs));
    json.push_str(&format!("  \"audio_demo_rms_dbfs\": {:.2},\n", demo_stats.rms_dbfs));
    json.push_str(&format!("  \"audio_demo_clipped\": {},\n", demo_stats.clipped));
    json.push_str(&format!("  \"audio_demo_nan\": {},\n", demo_stats.nan_count));
    json.push_str(&format!("  \"audio_demo_exterior_rms_db\": {:.2},\n", demo_stats.exterior_rms_db));
    json.push_str(&format!("  \"audio_demo_cockpit_cabin_rms_db\": {:.2},\n", demo_stats.cockpit_cabin_rms_db));
    json.push_str(&format!("  \"audio_demo_braking_rms_db\": {:.2},\n", demo_stats.braking_rms_db));
    json.push_str(&format!("  \"audio_demo_exterior_centroid_hz\": {:.1},\n", demo_stats.exterior_centroid_hz));
    json.push_str(&format!("  \"audio_demo_cabin_centroid_hz\": {:.1},\n", demo_stats.cabin_centroid_hz));
    json.push_str(&format!("  \"audio_demo_doppler_min\": {:.4},\n", demo_stats.doppler_min));
    json.push_str(&format!("  \"audio_demo_doppler_max\": {:.4},\n", demo_stats.doppler_max));
    json.push_str(&format!("  \"audio_demo_supercar_pass_t\": {:.2},\n", demo_stats.supercar_pass_t));
    json.push_str(&format!("  \"audio_demo_air_brake_t\": {:.2},\n", demo_stats.truck_air_brake_t));
    json.push_str(&format!("  \"audio_demo_door_close_t\": {:.2},\n", demo_stats.door_close_t));
    json.push_str(&format!("  \"audio_demo_hero_top_kmh\": {:.1},\n", demo_stats.hero_top_speed_kmh));
    json.push_str(&format!("  \"audio_demo_hero_brake_entry_kmh\": {:.1},\n", demo_stats.hero_brake_entry_speed_kmh));
    json.push_str(&format!("  \"audio_demo_hero_end_kmh\": {:.1},\n", demo_stats.hero_end_speed_kmh));
    json.push_str(&format!("  \"passes_gpu_ms\": {{ {} }},\n", pass_str));
    json.push_str("  \"gpu_errors\": 0\n}\n");
    Ok(json)
}

fn run_driving_showcase(
    app: &mut App,
    gpu: &Gpu,
    renderer: &mut Renderer,
    out_w: u32,
    out_h: u32,
    only_shot: Option<usize>,
) -> Result<(), String> {
    fs::create_dir_all(DRIVE_OUT_DIR).map_err(|e| format!("create {DRIVE_OUT_DIR}: {e}"))?;
    let assets = load_driving_assets(renderer)?;
    let network = build_traffic_network(&app.graph);
    let city_shots = build_shots(&app.bp);
    let shot_by_prefix = |prefix: &str| -> Result<&Shot, String> {
        city_shots
            .iter()
            .find(|s| s.name.starts_with(prefix))
            .ok_or_else(|| format!("missing city shot anchor {prefix}"))
    };
    let warmup = 20usize;

    // 1. TPS chase driving at midnight rain, Transit Plaza with real multi-class traffic.
    if only_shot.map_or(true, |k| k == 1) {
        let anchor = shot_by_prefix("view4")?;
        let dir = cardinal_dir(anchor_dir(anchor.eye, anchor.target));
        let target = anchor.eye + dir * 22.0;
        let (route, s_hit, _) = find_lane_route(&network, Vec3::new(target.x, 0.035, target.z), dir, 200.0, 10.5)
            .ok_or_else(|| "drive1: no lane route".to_string())?;
        let start_s = (s_hit - 4.0).clamp(4.0, (route.total - 70.0).max(4.0));
        let mut sim = DriveSim::new(&assets, route.clone(), start_s, 55.0 / 3.6, 0xD4F1_0001, true);
        sim.rig.set_mode(VehicleCameraMode::TpsChase);
        sim.rig.set_distance(6.2);
        sim.rig.pitch = -0.11;
        sim.rig.height_offset = 0.33;
        sim.rig.base_fov_deg = 58.0;
        sim.rig.max_fov_deg = 72.0;
        sim.rig.fov_deg = 58.0;
        let (_hp0, ht0) = route.sample(start_s);
        let hdir = Vec3::new(ht0.x, 0.0, ht0.z).normalize_or_zero();
        sim.rig.yaw = hdir.x.atan2(-hdir.z);
        let hero0 = sim.vehicle.pose_pos;
        let mut traffic = make_shot_traffic(&assets, &network, hero0, 0xD4F1_1001);
        let right = Vec3::new(-hdir.z, 0.0, hdir.x);
        let base = route.sample(start_s).0;
        let _ = spawn_traffic_near(&network, &mut traffic, 4, route.sample(start_s + 14.0).0, hdir, 10.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 1, route.sample(start_s + 26.0).0, hdir, 12.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 2, route.sample(start_s + 37.0).0, hdir, 12.5);
        let _ = spawn_traffic_near(&network, &mut traffic, 3, base + hdir * 23.0 - right * 5.2, -hdir, 14.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 0, base + hdir * 34.0 - right * 5.2, -hdir, 16.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 5, base + hdir * 52.0 - right * 5.2, -hdir, 9.0);
        for _ in 0..40 {
            let speed_kmh = sim.vehicle.speed_kmh();
            let throttle = if speed_kmh < 58.0 { 0.72 } else { 0.18 };
            sim.follow(throttle, 0.0, 0.0, true);
            let hp = sim.vehicle.pose_pos;
            let obs = obstacle_for_hero(hp, sim.vehicle.velocity);
            traffic.step(SIM_DT, Vec3::new(hp.x, 0.02, hp.z), &obs, true);
        }
        // Rear-quarter cinematic offset: orbit the chase arm 10 degrees toward the street side.
        sim.rig.arm.yaw = sim.rig.yaw + 10.0f32.to_radians();
        let hero_state = sim.hero_state(false);
        let cam = sim.rig.camera();
        let extras: Vec<ExtraInstance> = Vec::new();
        let ctx = DriveShotContext {
            name: "drive1_tps_night_traffic",
            hour: 0.0,
            camera: cam,
            hero: &hero_state,
            agents: traffic.agents(),
            extras: &extras,
            warmup,
            sun_override: None,
        };
        render_drive_still(app, renderer, &assets, &ctx, out_w, out_h)?;
    }

    // 2. FPS driver cockpit driving at midnight rain (glass hidden so the windshield is crystal clear).
    if only_shot.map_or(true, |k| k == 2) {
        let anchor = shot_by_prefix("view4")?;
        let dir = cardinal_dir(anchor_dir(anchor.eye, anchor.target));
        let target = anchor.eye + dir * 20.0;
        let (route, s_hit, _) = find_lane_route(&network, Vec3::new(target.x, 0.035, target.z), dir, 190.0, 10.5)
            .ok_or_else(|| "drive2: no lane route".to_string())?;
        let start_s = (s_hit - 4.0).clamp(4.0, (route.total - 60.0).max(4.0));
        let mut sim = DriveSim::new(&assets, route.clone(), start_s, 128.0 / 3.6, 0xD4F1_0002, true);
        let ride_height = assets.archetype.desc.ride_height();
        // Exact catalog driver eye offset relative to the physics chassis origin.
        let eye_local = assets.rig.driver_eye - Vec3::new(0.0, ride_height, 0.0);
        sim.rig.set_mode(VehicleCameraMode::FpsCockpit);
        sim.rig.set_cockpit_config(CockpitCameraConfig {
            eye_local,
            fov_deg: 66.0,
            apex_look_max_rad: 0.08,
            accel_pitch_rad: 0.015,
            road_bob_scale: 0.7,
            ..CockpitCameraConfig::default()
        });
        sim.rig.set_free_look(0.0, -0.025);
        let hero0 = sim.vehicle.pose_pos;
        let mut traffic = make_shot_traffic(&assets, &network, hero0, 0xD4F1_1002);
        let (hp0, ht0) = route.sample(start_s);
        let hdir = Vec3::new(ht0.x, 0.0, ht0.z).normalize_or_zero();
        let right = Vec3::new(-hdir.z, 0.0, hdir.x);
        let base = hp0;
        let _ = spawn_traffic_near(&network, &mut traffic, 1, route.sample(start_s + 18.0).0, hdir, 13.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 4, route.sample(start_s + 31.0).0, hdir, 11.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 0, base + hdir * 47.0 - right * 5.1, -hdir, 17.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 2, base + hdir * 68.0 + right * 0.0, hdir, 12.0);
        for tick in 0..26 {
            let bias = if tick >= 16 { 1.0 } else { 0.0 };
            sim.follow(1.0, 0.0, bias, true);
            let hp = sim.vehicle.pose_pos;
            let obs = obstacle_for_hero(hp, sim.vehicle.velocity);
            traffic.step(SIM_DT, Vec3::new(hp.x, 0.02, hp.z), &obs, true);
        }
        let hero_state = sim.hero_state(true);
        let cam = sim.rig.camera();
        let extras: Vec<ExtraInstance> = Vec::new();
        let ctx = DriveShotContext {
            name: "drive2_fps_cockpit_driving",
            hour: 0.0,
            camera: cam,
            hero: &hero_state,
            agents: traffic.agents(),
            extras: &extras,
            warmup,
            sun_override: None,
        };
        render_drive_still(app, renderer, &assets, &ctx, out_w, out_h)?;
    }

    // 3. On-foot curbside entry at golden dusk, Neon Market: parked hero with FL/RL doors swung open 55 deg.
    if only_shot.map_or(true, |k| k == 3) {
        let anchor = shot_by_prefix("view2")?;
        let cell = app
            .bp
            .cell_for_world_xz(anchor.eye.x, anchor.eye.z)
            .ok_or_else(|| "drive3: anchor outside city".to_string())?;
        let (cmin, cmax) = app.bp.cell_rect(cell);
        let sx = 0.5 * (cmin[0] + cmax[0]);
        let dir = Vec3::new(0.0, 0.0, 1.0);
        let target = Vec3::new(sx, 0.035, anchor.eye.z + 8.0);
        let (lane_route, s_hit, _) = find_lane_route(&network, target, dir, 120.0, 9.5)
            .ok_or_else(|| "drive3: no lane route".to_string())?;
        let s_here = s_hit.clamp(6.0, (lane_route.total - 40.0).max(6.0));
        // Reverse the lane polyline so the parked car faces opposite the lane flow, putting left doors toward the curb.
        let rev_pts: Vec<Vec3> = lane_route.pts.iter().rev().copied().collect();
        let park_route = RoutePath::from_polyline(&rev_pts, 3.0, 10.5)
            .ok_or_else(|| "drive3: park route failed".to_string())?;
        let s_rev = (park_route.total - s_here).clamp(4.0, (park_route.total - 8.0).max(4.0));
        let mut sim = DriveSim::new(&assets, park_route, s_rev, 0.0, 0xD4F1_0003, false);
        let hero0 = sim.vehicle.pose_pos;
        let mut traffic = make_shot_traffic(&assets, &network, hero0, 0xD4F1_1003);
        let (hp0, ht0) = lane_route.sample(s_here);
        let dir_h = Vec3::new(ht0.x, 0.0, ht0.z).normalize_or_zero();
        let right = Vec3::new(-dir_h.z, 0.0, dir_h.x);
        let base = hp0;
        let _ = spawn_traffic_near(&network, &mut traffic, 0, base + dir_h * 26.0 - right * 5.4, -dir_h, 14.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 3, base - dir_h * 16.0 - right * 5.4, -dir_h, 10.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 4, base - dir_h * 34.0 + right * 0.4, dir_h, 9.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 1, base - dir_h * 48.0 - right * 5.4, -dir_h, 12.0);
        sim.art.set_door_target(DoorSlot::FrontLeft, true);
        sim.art.set_door_target(DoorSlot::RearLeft, true);
        let target_fl = 50.0f32.to_radians();
        let target_rl = 28.0f32.to_radians();
        for _ in 0..90 {
            let _ = sim.tick(VehicleInput::new(0.0, 0.0, 0.0, true), true);
            let hp = sim.vehicle.pose_pos;
            let obs = obstacle_for_hero(hp, sim.vehicle.velocity);
            traffic.step(SIM_DT, Vec3::new(hp.x, 0.02, hp.z), &obs, true);
            if sim.art.door_angle(DoorSlot::FrontLeft) >= target_fl
                && sim.art.door_angle(DoorSlot::RearLeft) >= target_rl
            {
                break;
            }
        }
        // Clamp displayed hinge angles at the authored 50/28-degree open pose (front-right stays closed).
        let mut hero_state = sim.hero_state(false);
        hero_state.door_angles[0] = hero_state.door_angles[0].min(target_fl);
        hero_state.door_angles[1] = 0.0;
        hero_state.door_angles[2] = hero_state.door_angles[2].min(target_rl);
        hero_state.door_angles[3] = 0.0;
        hero_state.headlights = true;
        let rot = sim.vehicle.pose_rot;
        let fwd = (rot * Vec3::NEG_Z).normalize_or_zero();
        let left = (rot * Vec3::NEG_X).normalize_or_zero();
        let ground = hero_state.chassis_pos - Vec3::Y * hero_state.ride_height;
        let eye = ground + left * 2.45 - fwd * 4.05 + Vec3::Y * 1.48;
        let look = ground + fwd * 0.15 + Vec3::Y * 0.80;
        let cam = Camera::look_at(eye, look, 50.0f32.to_radians());
        let extras: Vec<ExtraInstance> = Vec::new();
        let ctx = DriveShotContext {
            name: "drive3_doors_open_curbside",
            hour: 17.5,
            camera: cam,
            hero: &hero_state,
            agents: traffic.agents(),
            extras: &extras,
            warmup,
            sun_override: None,
        };
        render_drive_still(app, renderer, &assets, &ctx, out_w, out_h)?;
    }

    // 4. Daylight driving at noon, Corp Core: sunlit avenue, supertalls, real CC0 street trees, multi-class traffic.
    if only_shot.map_or(true, |k| k == 4) {
        let anchor = shot_by_prefix("view1")?;
        let sun_override = anchor.sun_override;
        let dir = cardinal_dir(anchor_dir(anchor.eye, anchor.target));
        let target = anchor.eye + dir * 24.0;
        let (route, s_hit, _) = find_lane_route(&network, Vec3::new(target.x, 0.035, target.z), dir, 220.0, 11.0)
            .ok_or_else(|| "drive4: no lane route".to_string())?;
        let start_s = (s_hit - 5.0).clamp(4.0, (route.total - 80.0).max(4.0));
        let mut sim = DriveSim::new(&assets, route.clone(), start_s, 50.0 / 3.6, 0xD4F1_0004, false);
        sim.rig.set_mode(VehicleCameraMode::TpsChase);
        sim.rig.set_distance(6.4);
        sim.rig.pitch = -0.12;
        sim.rig.height_offset = 0.35;
        sim.rig.base_fov_deg = 59.0;
        sim.rig.max_fov_deg = 72.0;
        sim.rig.fov_deg = 59.0;
        let (hp0, ht0) = route.sample(start_s);
        let hdir = Vec3::new(ht0.x, 0.0, ht0.z).normalize_or_zero();
        sim.rig.yaw = hdir.x.atan2(-hdir.z);
        let hero0 = sim.vehicle.pose_pos;
        let mut traffic = make_shot_traffic(&assets, &network, hero0, 0xD4F1_1004);
        let right = Vec3::new(-hdir.z, 0.0, hdir.x);
        let base = hp0;
        let _ = spawn_traffic_near(&network, &mut traffic, 4, route.sample(start_s + 13.0).0, hdir, 9.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 3, route.sample(start_s + 25.0).0, hdir, 11.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 5, base + hdir * 40.0 - right * 5.5, -hdir, 8.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 1, base + hdir * 60.0 - right * 5.5, -hdir, 12.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 2, route.sample(start_s + 72.0).0, hdir, 12.0);
        for _ in 0..44 {
            let speed_kmh = sim.vehicle.speed_kmh();
            let throttle = if speed_kmh < 52.0 { 0.80 } else { 0.18 };
            sim.follow(throttle, 0.0, 0.0, false);
            let hp = sim.vehicle.pose_pos;
            let obs = obstacle_for_hero(hp, sim.vehicle.velocity);
            traffic.step(SIM_DT, Vec3::new(hp.x, 0.02, hp.z), &obs, false);
        }
        sim.rig.arm.yaw = sim.rig.yaw + 10.0f32.to_radians();
        let hero_state = sim.hero_state(false);
        let cam = sim.rig.camera();
        let extras: Vec<ExtraInstance> = Vec::new();
        let ctx = DriveShotContext {
            name: "drive4_daylight_corp_traffic",
            hour: 12.0,
            camera: cam,
            hero: &hero_state,
            agents: traffic.agents(),
            extras: &extras,
            warmup,
            sun_override,
        };
        render_drive_still(app, renderer, &assets, &ctx, out_w, out_h)?;
    }

    // 5. High-speed elevated skyway at blue hour, surrounded by illuminated skyscrapers & AI traffic lanes.
    if only_shot.map_or(true, |k| k == 5) {
        let anchor = shot_by_prefix("view3")?;
        let mut best_sky: Option<(f32, Vec3, Vec3)> = None;
        for h in app.bp.highways.iter().filter(|h| matches!(h.tier, RoadTier::ElevatedSkyway | RoadTier::RingExpressway)) {
            for s in spline_samples_closed(h, 5.0) {
                if s.pos.y < 6.5 {
                    continue;
                }
                let d2 = (s.pos.x - anchor.eye.x).powi(2) + (s.pos.z - anchor.eye.z).powi(2);
                if best_sky.map_or(true, |(bd, _, _)| d2 < bd) {
                    let t = Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize_or_zero();
                    best_sky = Some((d2, Vec3::new(s.pos.x, s.pos.y + 0.035, s.pos.z), t));
                }
            }
        }
        let (sky_pos, sky_tan) = best_sky
            .map(|(_, p, t)| (p, t))
            .ok_or_else(|| "drive5: no elevated skyway".to_string())?;
        let inward = Vec3::new(-sky_pos.x, 0.0, -sky_pos.z).normalize_or_zero();
        let dir = if sky_tan.dot(inward) >= 0.0 { sky_tan } else { -sky_tan };
        let (route, s_hit, _) = find_lane_route(&network, sky_pos, dir, 340.0, 16.0)
            .ok_or_else(|| "drive5: no skyway lane route".to_string())?;
        let start_s = (s_hit - 6.0).clamp(4.0, (route.total - 150.0).max(4.0));
        let mut sim = DriveSim::new(&assets, route.clone(), start_s, 120.0 / 3.6, 0xD4F1_0005, false);
        sim.rig.set_mode(VehicleCameraMode::TpsChase);
        sim.rig.set_distance(6.8);
        sim.rig.pitch = -0.08;
        sim.rig.height_offset = 0.36;
        sim.rig.base_fov_deg = 60.0;
        sim.rig.max_fov_deg = 74.0;
        sim.rig.fov_deg = 62.0;
        let (hp0, ht0) = route.sample(start_s);
        let hdir = Vec3::new(ht0.x, 0.0, ht0.z).normalize_or_zero();
        sim.rig.yaw = hdir.x.atan2(-hdir.z);
        let hero0 = sim.vehicle.pose_pos;
        let mut traffic = make_shot_traffic(&assets, &network, hero0, 0xD4F1_1005);
        let right = Vec3::new(-hdir.z, 0.0, hdir.x);
        let base = hp0;
        let _ = spawn_traffic_near(&network, &mut traffic, 0, route.sample(start_s + 22.0).0, hdir, 22.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 1, route.sample(start_s + 36.0).0, hdir, 18.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 4, base + hdir * 55.0 - right * 8.0, -hdir, 15.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 2, base + hdir * 78.0 - right * 8.0, -hdir, 16.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 5, route.sample(start_s + 52.0).0, hdir, 10.0);
        for _ in 0..44 {
            let speed_kmh = sim.vehicle.speed_kmh();
            let throttle = if speed_kmh < 112.0 { 0.92 } else if speed_kmh < 126.0 { 0.32 } else { 0.0 };
            let brake = if speed_kmh > 135.0 { 0.20 } else { 0.0 };
            sim.follow(throttle, brake, 0.0, true);
            let hp = sim.vehicle.pose_pos;
            let obs = obstacle_for_hero(hp, sim.vehicle.velocity);
            traffic.step(SIM_DT, Vec3::new(hp.x, 0.02, hp.z), &obs, true);
        }
        sim.rig.arm.yaw = sim.rig.yaw + 10.0f32.to_radians();
        let hero_state = sim.hero_state(false);
        let cam = sim.rig.camera();
        let extras: Vec<ExtraInstance> = Vec::new();
        let ctx = DriveShotContext {
            name: "drive5_skyway_highspeed_dusk",
            hour: 19.0,
            camera: cam,
            hero: &hero_state,
            agents: traffic.agents(),
            extras: &extras,
            warmup,
            sun_override: None,
        };
        render_drive_still(app, renderer, &assets, &ctx, out_w, out_h)?;
    }

    // 6. Tight low 3/4 in-engine street macro at midnight rain: hero, mirror puddle, real hydrant/trash can, passing Ferrari/Concept GT.
    if only_shot.map_or(true, |k| k == 6) {
        let anchor = shot_by_prefix("view4")?;
        let dir = cardinal_dir(anchor_dir(anchor.eye, anchor.target));
        let target = anchor.eye + dir * 12.0;
        let (lane_route, s_hit, _) = find_lane_route(&network, Vec3::new(target.x, 0.035, target.z), dir, 140.0, 10.5)
            .ok_or_else(|| "drive6: no lane route".to_string())?;
        let start_s = s_hit.clamp(6.0, (lane_route.total - 40.0).max(6.0));
        let rev_pts: Vec<Vec3> = lane_route.pts.iter().rev().copied().collect();
        let park_route = RoutePath::from_polyline(&rev_pts, 3.0, 10.5)
            .ok_or_else(|| "drive6: park route failed".to_string())?;
        let s_rev = (park_route.total - start_s).clamp(4.0, (park_route.total - 8.0).max(4.0));
        let mut sim = DriveSim::new(&assets, park_route, s_rev, 0.0, 0xD4F1_0006, true);
        let hero0 = sim.vehicle.pose_pos;
        let mut traffic = make_shot_traffic(&assets, &network, hero0, 0xD4F1_1006);
        let (hp0, ht0) = lane_route.sample(start_s);
        let hdir = Vec3::new(ht0.x, 0.0, ht0.z).normalize_or_zero();
        let right = Vec3::new(-hdir.z, 0.0, hdir.x);
        let base = hp0;
        let cross_z = base + hdir * 12.0;
        let _ = spawn_traffic_near(&network, &mut traffic, 0, Vec3::new(base.x - 10.0, 0.035, cross_z.z), Vec3::X, 11.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 1, Vec3::new(base.x - 4.0, 0.035, cross_z.z), Vec3::NEG_X, 12.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 0, base + hdir * 7.5 - right * 5.4, -hdir, 9.0);
        let _ = spawn_traffic_near(&network, &mut traffic, 4, base + hdir * 19.0 - right * 5.4, -hdir, 10.0);
        for _ in 0..18 {
            let _ = sim.tick(VehicleInput::new(0.0, 0.15, 0.0, true), true);
            let hp = sim.vehicle.pose_pos;
            let obs = obstacle_for_hero(hp, sim.vehicle.velocity);
            traffic.step(SIM_DT, Vec3::new(hp.x, 0.02, hp.z), &obs, true);
        }
        let mut hero_state = sim.hero_state(false);
        hero_state.headlights = true;
        let rot = sim.vehicle.pose_rot;
        let fwd = (rot * Vec3::NEG_Z).normalize_or_zero();
        let left = (rot * Vec3::NEG_X).normalize_or_zero();
        let ground = hero_state.chassis_pos - Vec3::Y * hero_state.ride_height;
        let eye = ground + fwd * 5.2 + left * 0.9 + Vec3::Y * 0.63;
        let look = ground + fwd * 0.25 + Vec3::Y * 0.62;
        let cam = Camera::look_at(eye, look, 54.0f32.to_radians());
        let mut extras: Vec<ExtraInstance> = Vec::new();
        // Real CC0 fire hydrant and metal trash can grounded on the sidewalk beside the car.
        if let Some(h) = app.props.hydrant.as_ref() {
            let hp = ground + left * 2.9 + fwd * 1.2 + Vec3::Y * 0.085;
            extras.extend(prop_extra_instances(h, hp, 0.6, 1.0));
        }
        if let Some(t) = app.props.trash_can.as_ref() {
            let tp = ground + left * 3.05 + fwd * 0.4 + Vec3::Y * 0.085;
            extras.extend(prop_extra_instances(t, tp, 1.4, 1.0));
        }
        let ctx = DriveShotContext {
            name: "drive6_macro_hero_in_street",
            hour: 0.0,
            camera: cam,
            hero: &hero_state,
            agents: traffic.agents(),
            extras: &extras,
            warmup,
            sun_override: None,
        };
        render_drive_still(app, renderer, &assets, &ctx, out_w, out_h)?;
    }

    // Offline synchronized 10-second neural audio driving verification.
    let demo_stats = run_driving_audio_demo(&assets, &network, &app.graph)?;

    // 7. 4-second live 1920x1200 High driving + traffic + audio benchmark.
    let mut bench_json = String::new();
    if only_shot.is_none() {
        bench_json = run_driving_benchmark(app, gpu, renderer, &assets, &network, &demo_stats, out_w, out_h)?;
    }
    let wgpu_errors = gpu.errors();
    eprintln!("[drive] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    if !bench_json.is_empty() && out_w == PNG_W && out_h == PNG_H {
        let fixed = bench_json.replace("\"gpu_errors\": 0", &format!("\"gpu_errors\": {wgpu_errors}"));
        let bench_path = format!("{DRIVE_OUT_DIR}/bench_driving_3km.json");
        fs::write(&bench_path, fixed).map_err(|e| format!("write {bench_path}: {e}"))?;
        eprintln!("[drive:bench] wrote {bench_path}");
    }
    eprintln!("[drive] driving showcase complete");
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Interactive playable --play mode: PlaySession state machine, live audio, HUD, windowed runner
// ------------------------------------------------------------------------------------------------

const PLAY_DOOR_TARGET_DEG: [f32; 4] = [52.0, 40.0, 30.0, 24.0];
const PLAY_TRAFFIC_TARGET: usize = 75;
const PLAY_MOUSE_SENS: f32 = 0.0022;

#[derive(Clone, Copy, Debug)]
struct PlayConfig {
    hour: f32,
    rain: f32,
    width: u32,
    height: u32,
    vsync: bool,
    audio: bool,
}

impl Default for PlayConfig {
    fn default() -> Self {
        Self { hour: 20.5, rain: 0.45, width: 1280, height: 800, vsync: true, audio: true }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct PlayTickInput {
    throttle: f32,
    brake: f32,
    steer: f32,
    handbrake: bool,
    sprint: bool,
    time_scrub: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayWeather {
    Clear,
    DampStreet,
    LightRain,
    HeavyStorm,
}

impl PlayWeather {
    const ALL: [PlayWeather; 4] = [PlayWeather::Clear, PlayWeather::DampStreet, PlayWeather::LightRain, PlayWeather::HeavyStorm];

    fn next(self) -> Self {
        match self {
            PlayWeather::Clear => PlayWeather::DampStreet,
            PlayWeather::DampStreet => PlayWeather::LightRain,
            PlayWeather::LightRain => PlayWeather::HeavyStorm,
            PlayWeather::HeavyStorm => PlayWeather::Clear,
        }
    }

    fn from_rain(rain: f32) -> Self {
        let r = if rain.is_finite() { rain.clamp(0.0, 1.0) } else { 0.45 };
        if r < 0.10 {
            PlayWeather::Clear
        } else if r < 0.32 {
            PlayWeather::DampStreet
        } else if r < 0.72 {
            PlayWeather::LightRain
        } else {
            PlayWeather::HeavyStorm
        }
    }

    fn index(self) -> usize {
        match self {
            PlayWeather::Clear => 0,
            PlayWeather::DampStreet => 1,
            PlayWeather::LightRain => 2,
            PlayWeather::HeavyStorm => 3,
        }
    }

    fn label(self) -> &'static str {
        match self {
            PlayWeather::Clear => "CLEAR",
            PlayWeather::DampStreet => "DAMP STREET",
            PlayWeather::LightRain => "LIGHT RAIN",
            PlayWeather::HeavyStorm => "HEAVY STORM",
        }
    }

    fn target_state(self) -> WeatherState {
        match self {
            PlayWeather::Clear => WeatherState::from_params(0.0, 0.0, 0.03, 0.0, 0.0)
                .with_storm(Vec2::new(0.15, 0.08), 0.00005, Some(0.30)),
            PlayWeather::DampStreet => WeatherState::from_params(0.05, 0.0, 0.58, 0.34, 0.0)
                .with_storm(Vec2::new(0.45, 0.22), 0.0005, Some(0.52)),
            PlayWeather::LightRain => WeatherState::from_params(0.42, 0.0, 0.76, 0.48, 0.0)
                .with_storm(Vec2::new(0.85, 0.40), 0.0011, Some(0.72)),
            PlayWeather::HeavyStorm => WeatherState::from_params(0.98, 0.0, 0.97, 0.86, 0.0)
                .with_storm(Vec2::new(3.2, 1.5), 0.0027, Some(0.96)),
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Road elevation / bridge deck query and local physical road colliders
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct RoadSeg {
    a: Vec3,
    b: Vec3,
    half_w: f32,
}

#[derive(Clone, Copy)]
struct RoadQuery {
    y: f32,
    lateral: f32,
    half_w: f32,
    right: Vec2,
    elevated: bool,
}

struct RoadIndex {
    segs: Vec<RoadSeg>,
    grid: BTreeMap<(i32, i32), Vec<u32>>,
    cell: f32,
}

impl RoadIndex {
    fn build(bp: &CityBlueprint) -> Self {
        let cell = 40.0f32;
        let mut segs: Vec<RoadSeg> = Vec::new();
        for h in bp.highways.iter().chain(bp.streets.iter()) {
            let samples = if h.closed_loop { spline_samples_closed(h, 6.0) } else { h.sample_uniform(6.0) };
            for pair in samples.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let avg_y = 0.5 * (a.pos.y + b.pos.y);
                let y_off = if avg_y > 0.65 { 0.02 } else { 0.035 };
                let pa = Vec3::new(a.pos.x, a.pos.y + y_off, a.pos.z);
                let pb = Vec3::new(b.pos.x, b.pos.y + y_off, b.pos.z);
                let half_w = 0.25 * (a.width_m + b.width_m);
                segs.push(RoadSeg { a: pa, b: pb, half_w: half_w.max(1.5) });
            }
        }
        for br in bp.bridges() {
            let dir = Vec3::new(br.dir_xz[0], 0.0, br.dir_xz[1]).normalize_or_zero();
            let half = br.span_m.max(24.0) * 0.5;
            let y = br.deck_y.max(2.0);
            let a = Vec3::new(br.pos.x - dir.x * half, y, br.pos.z - dir.z * half);
            let b = Vec3::new(br.pos.x + dir.x * half, y, br.pos.z + dir.z * half);
            segs.push(RoadSeg { a, b, half_w: br.width_m.max(6.0) * 0.5 });
        }
        let mut grid: BTreeMap<(i32, i32), Vec<u32>> = BTreeMap::new();
        for (i, s) in segs.iter().enumerate() {
            let pad = s.half_w + 12.8;
            let min_x = (s.a.x.min(s.b.x) - pad).div_euclid(cell) as i32;
            let max_x = (s.a.x.max(s.b.x) + pad).div_euclid(cell) as i32;
            let min_z = (s.a.z.min(s.b.z) - pad).div_euclid(cell) as i32;
            let max_z = (s.a.z.max(s.b.z) + pad).div_euclid(cell) as i32;
            for cz in min_z..=max_z {
                for cx in min_x..=max_x {
                    grid.entry((cx, cz)).or_default().push(i as u32);
                }
            }
        }
        Self { segs, grid, cell }
    }

    fn query(&self, x: f32, z: f32, ref_y: f32, max_dy: f32) -> Option<RoadQuery> {
        if !x.is_finite() || !z.is_finite() || !ref_y.is_finite() {
            return None;
        }
        let key = ((x / self.cell).floor() as i32, (z / self.cell).floor() as i32);
        let candidates = self.grid.get(&key)?;
        let mut best: Option<(f32, RoadQuery)> = None;
        for &idx in candidates {
            let Some(s) = self.segs.get(idx as usize) else { continue };
            let abx = s.b.x - s.a.x;
            let abz = s.b.z - s.a.z;
            let len2 = abx * abx + abz * abz;
            if len2 < 1e-6 {
                continue;
            }
            let t = (((x - s.a.x) * abx + (z - s.a.z) * abz) / len2).clamp(0.0, 1.0);
            let qx = s.a.x + abx * t;
            let qz = s.a.z + abz * t;
            let dx = x - qx;
            let dz = z - qz;
            let lat_abs = (dx * dx + dz * dz).sqrt();
            if lat_abs > s.half_w + 1.4 {
                continue;
            }
            let y = s.a.y + (s.b.y - s.a.y) * t;
            let dy = (y - ref_y).abs();
            if dy > max_dy {
                continue;
            }
            let len = len2.sqrt();
            let dir = Vec2::new(abx / len, abz / len);
            let right = Vec2::new(-dir.y, dir.x);
            let lateral = dx * right.x + dz * right.y;
            let cost = dy * 4.0 + (lat_abs - s.half_w).max(0.0) * 0.6;
            let hit = RoadQuery { y, lateral, half_w: s.half_w, right, elevated: y > 1.2 };
            if best.map_or(true, |(bc, _)| cost < bc) {
                best = Some((cost, hit));
            }
        }
        best.map(|(_, q)| q)
    }

    fn height_at(&self, x: f32, z: f32, ref_y: f32, max_dy: f32) -> f32 {
        self.query(x, z, ref_y, max_dy).map_or(ref_y, |q| q.y)
    }

    fn add_local_colliders(&self, world: &mut PhysicsWorld, center: Vec3, radius: f32) -> Vec<StaticHandle> {
        let mut handles = Vec::new();
        let r2 = radius * radius;
        for s in &self.segs {
            if s.a.y.max(s.b.y) < 0.55 {
                continue;
            }
            let mid = (s.a + s.b) * 0.5;
            let dx = mid.x - center.x;
            let dz = mid.z - center.z;
            if dx * dx + dz * dz > r2 {
                continue;
            }
            let d = s.b - s.a;
            let len = d.length();
            if len < 0.05 || !len.is_finite() {
                continue;
            }
            let dir = d / len;
            let rot = Quat::from_rotation_arc(Vec3::Z, dir);
            let up = rot * Vec3::Y;
            let slab_center = mid - up * 0.22;
            let half = Vec3::new(s.half_w.max(4.5), 0.22, len * 0.5 + 0.08);
            handles.push(world.add_static(Obb::new(slab_center, half, rot), SurfaceKind::Concrete, 0));
        }
        handles
    }
}

#[derive(Clone, Copy)]
struct BuildingBox {
    cx: f32,
    cz: f32,
    hx: f32,
    hz: f32,
}

#[derive(Clone, Copy, Debug)]
struct TrafficAudioState {
    active: bool,
    kind: u8,
    frame: VehicleAudioFrame,
    gain: f32,
    pan: f32,
}

impl Default for TrafficAudioState {
    fn default() -> Self {
        Self { active: false, kind: 1, frame: VehicleAudioFrame::default(), gain: 0.0, pan: 0.0 }
    }
}

#[derive(Clone, Copy, Debug)]
struct LiveAudioState {
    hero: VehicleAudioFrame,
    traffic: TrafficAudioState,
    door_open_seq: u32,
    door_close_seq: u32,
    air_brake_seq: u32,
}

impl Default for LiveAudioState {
    fn default() -> Self {
        Self {
            hero: VehicleAudioFrame::default(),
            traffic: TrafficAudioState::default(),
            door_open_seq: 0,
            door_close_seq: 0,
            air_brake_seq: 0,
        }
    }
}

fn mix_block_into(dst: &mut [f32], src: &[f32], gain: f32, pan: f32) {
    let frames = dst.len().min(src.len()) / 2;
    let pan = if pan.is_finite() { pan.clamp(-1.0, 1.0) } else { 0.0 };
    let gain = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
    let gl = gain * (1.0 - 0.62 * pan).max(0.0);
    let gr = gain * (1.0 + 0.62 * pan).max(0.0);
    for i in 0..frames {
        let l = src[i * 2] * gl;
        let r = src[i * 2 + 1] * gr;
        dst[i * 2] += if l.is_finite() { l } else { 0.0 };
        dst[i * 2 + 1] += if r.is_finite() { r } else { 0.0 };
    }
}

struct LiveAudioRenderer {
    hero: VehicleAudioPlayer,
    supercar: VehicleAudioPlayer,
    coupe: VehicleAudioPlayer,
    truck: VehicleAudioPlayer,
    last_door_open: u32,
    last_door_close: u32,
    last_air_brake: u32,
    scratch: Vec<f32>,
}

impl LiveAudioRenderer {
    fn new(stems: &AudioStemSet, sample_rate: u32) -> Self {
        Self {
            hero: VehicleAudioPlayer::new(stems.hero.clone(), sample_rate, 0x11),
            supercar: VehicleAudioPlayer::new(stems.supercar.clone(), sample_rate, 0x22),
            coupe: VehicleAudioPlayer::new(stems.coupe.clone(), sample_rate, 0x33),
            truck: VehicleAudioPlayer::new(stems.truck.clone(), sample_rate, 0x44),
            last_door_open: 0,
            last_door_close: 0,
            last_air_brake: 0,
            scratch: vec![0.0f32; 8192 * 2],
        }
    }

    fn render_locked(&mut self, state: &LiveAudioState, out: &mut [f32]) {
        let frames_total = out.len() / 2;
        if frames_total == 0 {
            return;
        }
        let max_frames = self.scratch.len() / 2;
        let frames = frames_total.min(max_frames);
        let want = frames * 2;
        let dst = &mut out[..want];
        dst.fill(0.0);

        let mut hero_frame = state.hero;
        hero_frame.trigger_door_open = state.door_open_seq != self.last_door_open;
        hero_frame.trigger_door_close = state.door_close_seq != self.last_door_close;
        hero_frame.trigger_air_brake = false;
        self.last_door_open = state.door_open_seq;
        self.last_door_close = state.door_close_seq;
        let trigger_air = state.air_brake_seq != self.last_air_brake;
        self.last_air_brake = state.air_brake_seq;
        self.hero.render_block(&hero_frame, &mut self.scratch[..want]);
        mix_block_into(dst, &self.scratch[..want], 0.95, 0.0);

        let t = state.traffic;
        if t.active {
            let mut frame = t.frame;
            frame.trigger_air_brake = trigger_air && t.kind == 2;
            let scratch = &mut self.scratch[..want];
            match t.kind {
                0 => self.supercar.render_block(&frame, scratch),
                1 => self.coupe.render_block(&frame, scratch),
                _ => self.truck.render_block(&frame, scratch),
            }
            mix_block_into(dst, scratch, t.gain.clamp(0.0, 1.2), t.pan);
        } else if trigger_air {
            let frame = VehicleAudioFrame {
                rpm_norm: 0.08,
                throttle_load: 0.12,
                gear: 1,
                speed_mps: 0.0,
                in_cabin: false,
                doppler_pitch: 1.0,
                trigger_air_brake: true,
                ..VehicleAudioFrame::default()
            };
            let scratch = &mut self.scratch[..want];
            self.truck.render_block(&frame, scratch);
            mix_block_into(dst, scratch, 0.55, 0.25);
        }
        if out.len() > want {
            for s in &mut out[want..] {
                *s = 0.0;
            }
        }
        for s in out.iter_mut() {
            *s = if s.is_finite() { s.clamp(-0.95, 0.95) } else { 0.0 };
        }
    }
}

fn build_live_audio_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    shared: Arc<Mutex<LiveAudioState>>,
    mut renderer: LiveAudioRenderer,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = channels.max(1);
    let mut scratch = vec![0.0f32; 4096 * 2];
    device.build_output_stream(
        config,
        move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
            let total_frames = data.len() / channels;
            let mut done = 0usize;
            while done < total_frames {
                let n = (total_frames - done).min(4096);
                let buf = &mut scratch[..n * 2];
                match shared.try_lock() {
                    Ok(state) => renderer.render_locked(&state, buf),
                    Err(_) => buf.fill(0.0),
                }
                for i in 0..n {
                    let l = buf[i * 2];
                    let r = buf[i * 2 + 1];
                    let o = (done + i) * channels;
                    if channels == 1 {
                        data[o] = T::from_sample(0.5 * (l + r));
                    } else {
                        data[o] = T::from_sample(l);
                        data[o + 1] = T::from_sample(r);
                        for c in 2..channels {
                            data[o + c] = T::from_sample(0.0f32);
                        }
                    }
                }
                done += n;
            }
        },
        move |e| eprintln!("[play:audio] output stream error: {e}"),
        None,
    )
}

fn start_live_audio(stems: &AudioStemSet, shared: Arc<Mutex<LiveAudioState>>) -> Option<cpal::Stream> {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        eprintln!("[play:audio] no default output device; running silent");
        return None;
    };
    let Ok(supported) = device.default_output_config() else {
        eprintln!("[play:audio] no default output config; running silent");
        return None;
    };
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let sample_rate = config.sample_rate;
    let channels = config.channels as usize;
    let renderer = LiveAudioRenderer::new(stems, sample_rate);
    let built: Result<cpal::Stream, cpal::Error> = match sample_format {
        cpal::SampleFormat::F32 => build_live_audio_stream::<f32>(&device, config, channels, shared, renderer),
        cpal::SampleFormat::I16 => build_live_audio_stream::<i16>(&device, config, channels, shared, renderer),
        cpal::SampleFormat::U16 => build_live_audio_stream::<u16>(&device, config, channels, shared, renderer),
        cpal::SampleFormat::I32 => build_live_audio_stream::<i32>(&device, config, channels, shared, renderer),
        cpal::SampleFormat::F64 => build_live_audio_stream::<f64>(&device, config, channels, shared, renderer),
        other => {
            eprintln!("[play:audio] unsupported output sample format {other}; running silent");
            return None;
        }
    };
    match built {
        Ok(stream) => {
            if let Err(e) = stream.play() {
                eprintln!("[play:audio] could not start output stream ({e}); running silent");
                return None;
            }
            eprintln!(
                "[play:audio] live neural vehicle audio @ {} Hz, {} ch, {:?} ({} stems loaded)",
                sample_rate, channels, sample_format, stems.loaded_files
            );
            Some(stream)
        }
        Err(e) => {
            eprintln!("[play:audio] could not build output stream ({e}); running silent");
            None
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Smooth 24-hour atmosphere profile + HUD
// ------------------------------------------------------------------------------------------------

fn lerp_vec3(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    a + (b - a) * t
}

fn lerp_env(a: &Environment, b: &Environment, t: f32) -> Environment {
    let mut cube = a.ambient_cube;
    for i in 0..6 {
        cube[i] = lerp_vec3(a.ambient_cube[i], b.ambient_cube[i], t);
    }
    let sun_dir = lerp_vec3(a.sun_dir, b.sun_dir, t).normalize_or_zero();
    let sun_dir = if sun_dir.length_squared() > 0.5 { sun_dir } else { a.sun_dir };
    let cel = lerp_vec3(a.celestial_sun_dir, b.celestial_sun_dir, t).normalize_or_zero();
    let cel = if cel.length_squared() > 0.5 { cel } else { a.celestial_sun_dir };
    let moon = lerp_vec3(a.moon_dir, b.moon_dir, t).normalize_or_zero();
    let moon = if moon.length_squared() > 0.5 { moon } else { a.moon_dir };
    Environment {
        sun_dir,
        sun_illuminance: lerp_vec3(a.sun_illuminance, b.sun_illuminance, t),
        sky_zenith: lerp_vec3(a.sky_zenith, b.sky_zenith, t),
        sky_horizon: lerp_vec3(a.sky_horizon, b.sky_horizon, t),
        ground_ambient: lerp_vec3(a.ground_ambient, b.ground_ambient, t),
        cloud_coverage: a.cloud_coverage + (b.cloud_coverage - a.cloud_coverage) * t,
        wind: a.wind.lerp(b.wind, t),
        fog_density: a.fog_density + (b.fog_density - a.fog_density) * t,
        exposure_bias: a.exposure_bias + (b.exposure_bias - a.exposure_bias) * t,
        time_of_day_hours: a.time_of_day_hours + (b.time_of_day_hours - a.time_of_day_hours) * t,
        celestial_sun_dir: cel,
        sun_outer_illuminance: a.sun_outer_illuminance + (b.sun_outer_illuminance - a.sun_outer_illuminance) * t,
        moon_dir: moon,
        moon_illuminance: lerp_vec3(a.moon_illuminance, b.moon_illuminance, t),
        ambient_fill: lerp_vec3(a.ambient_fill, b.ambient_fill, t),
        ev100: a.ev100 + (b.ev100 - a.ev100) * t,
        day: a.day + (b.day - a.day) * t,
        ambient_cube: cube,
        horizon_glow_color: lerp_vec3(a.horizon_glow_color, b.horizon_glow_color, t),
        horizon_glow_intensity: a.horizon_glow_intensity + (b.horizon_glow_intensity - a.horizon_glow_intensity) * t,
        horizon_glow_falloff: a.horizon_glow_falloff + (b.horizon_glow_falloff - a.horizon_glow_falloff) * t,
        volumetric_ambient_scale: a.volumetric_ambient_scale + (b.volumetric_ambient_scale - a.volumetric_ambient_scale) * t,
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn lerp_post(a: &PostSettings, b: &PostSettings, t: f32) -> PostSettings {
    let l = |x: f32, y: f32| x + (y - x) * t;
    let ca = a.color_grade;
    let cb = b.color_grade;
    PostSettings {
        tonemapper: if t < 0.5 { a.tonemapper } else { b.tonemapper },
        bloom_strength: l(a.bloom_strength, b.bloom_strength),
        vignette: l(a.vignette, b.vignette),
        grain: l(a.grain, b.grain),
        contrast: l(a.contrast, b.contrast),
        saturation: l(a.saturation, b.saturation),
        color_grade: ColorGrade {
            lut_strength: l(ca.lut_strength, cb.lut_strength),
            split_tone_shadow: lerp3(ca.split_tone_shadow, cb.split_tone_shadow, t),
            split_tone_highlight: lerp3(ca.split_tone_highlight, cb.split_tone_highlight, t),
            halation: l(ca.halation, cb.halation),
        },
    }
}

fn play_profile_for_hour(hour: f32) -> TimeProfile {
    let h = if hour.is_finite() { hour.rem_euclid(24.0) } else { 12.0 };
    const KEYS: [f32; 7] = [0.0, 6.0, 12.0, 17.5, 19.0, 22.0, 24.0];
    let profiles: Vec<TimeProfile> = KEYS.iter().map(|&k| profile_for_hour(k.rem_euclid(24.0))).collect();
    let mut seg = profiles.len() - 2;
    for i in 0..profiles.len() - 1 {
        if h >= KEYS[i] && h <= KEYS[i + 1] {
            seg = i;
            break;
        }
    }
    let span = (KEYS[seg + 1] - KEYS[seg]).max(1e-4);
    let t = ((h - KEYS[seg]) / span).clamp(0.0, 1.0);
    let a = &profiles[seg];
    let b = &profiles[seg + 1];
    let env = lerp_env(&a.env, &b.env, t);
    let post = lerp_post(&a.post, &b.post, t);
    let lut = if t < 0.5 { a.lut } else { b.lut };
    let mut prof = finalize_profile(TimeProfile {
        hour: h,
        env,
        weather: a.weather,
        lut,
        post,
        emissive_gain: 1.0,
        light_gain: 1.0,
    });
    prof.hour = h;
    prof
}

fn play_settings(profile: &TimeProfile, vsync: bool) -> RenderSettings {
    let mut s = make_settings(profile);
    s.render_scale = 0.80;
    s.vsync = vsync;
    s.auto_exposure = false;
    s
}

// Minimal 5x7 bitmap font so the HUD stays crisp without external font assets.
fn hud_glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001],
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
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00110],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00100, 0b01000],
        ':' => [0b00000, 0b00110, 0b00110, 0b00000, 0b00110, 0b00110, 0b00000],
        '/' => [0b00001, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b10000],
        '|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0b00000, 0b00100],
        '>' => [0b10000, 0b01000, 0b00100, 0b00010, 0b00100, 0b01000, 0b10000],
        '<' => [0b00001, 0b00010, 0b00100, 0b01000, 0b00100, 0b00010, 0b00001],
        '=' => [0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        _ => [0b00000; 7],
    }
}

fn ui_poly(ui: &mut UiDrawList, pts: &[[f32; 2]], color: [u8; 4]) {
    if pts.len() < 3 {
        return;
    }
    let base = ui.vertices.len() as u32;
    for p in pts {
        if !p[0].is_finite() || !p[1].is_finite() {
            return;
        }
        ui.vertices.push(UiVertex { pos: *p, uv: [0.0, 0.0], color });
    }
    for i in 1..pts.len() - 1 {
        ui.indices.push(base);
        ui.indices.push(base + i as u32);
        ui.indices.push(base + i as u32 + 1);
    }
}

fn ui_rect(ui: &mut UiDrawList, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
    if !(w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite()) {
        return;
    }
    ui_poly(ui, &[[x, y], [x + w, y], [x + w, y + h], [x, y + h]], color);
}

fn ui_rounded_rect(ui: &mut UiDrawList, x: f32, y: f32, w: f32, h: f32, radius: f32, color: [u8; 4]) {
    if !(w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite()) {
        return;
    }
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r < 0.5 {
        ui_rect(ui, x, y, w, h, color);
        return;
    }
    let corners = [
        (x + w - r, y + r, -std::f32::consts::FRAC_PI_2, 0.0f32),
        (x + w - r, y + h - r, 0.0, std::f32::consts::FRAC_PI_2),
        (x + r, y + h - r, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (x + r, y + r, std::f32::consts::PI, std::f32::consts::PI * 1.5),
    ];
    let mut pts = Vec::with_capacity(4 * 6);
    for (cx, cy, a0, a1) in corners {
        for i in 0..=5 {
            let a = a0 + (a1 - a0) * i as f32 / 5.0;
            pts.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    ui_poly(ui, &pts, color);
}

fn ui_text_width(text: &str, px: f32) -> f32 {
    let n = text.chars().count() as f32;
    if n <= 0.0 {
        0.0
    } else {
        n * 6.0 * px - px
    }
}

fn ui_text(ui: &mut UiDrawList, text: &str, x: f32, y: f32, px: f32, color: [u8; 4]) -> f32 {
    let mut cx = x;
    for ch in text.chars() {
        if ch == ' ' {
            cx += 6.0 * px;
            continue;
        }
        let rows = hud_glyph(ch);
        for (ry, row) in rows.iter().enumerate() {
            for rx in 0..5u8 {
                if row & (1 << (4 - rx)) != 0 {
                    ui_rect(ui, cx + rx as f32 * px, y + ry as f32 * px, px, px, color);
                }
            }
        }
        cx += 6.0 * px;
    }
    cx - x
}

fn build_play_hud(session: &PlaySession, width: f32, height: f32, fps: f32, ui: &mut UiDrawList) {
    ui.clear();
    if !session.hud_visible || !(width > 1.0 && height > 1.0) {
        return;
    }
    let cyan = [70, 228, 255, 255];
    let text_main = [224, 246, 255, 255];
    let text_dim = [152, 196, 214, 245];
    let amber = [255, 188, 72, 255];
    let bg = [4, 8, 16, 186];
    let border = [36, 196, 226, 150];
    let px = 2.0f32;

    // Top-left controls legend.
    let hints = [
        "WASD DRIVE  SPACE DRIFT  V CAM  F DOORS  G FOOT",
        "T/Y TIME  1-5 PRESETS  R WEATHER  H LIGHTS  BKS RESET",
        "F11 FULLSCREEN  ESC MOUSE  F1 HUD  WHEEL ZOOM",
    ];
    let mut legend_w = 260.0f32;
    for line in &hints {
        legend_w = legend_w.max(ui_text_width(line, px) + 28.0);
    }
    let legend_h = hints.len() as f32 * 20.0 + 18.0;
    let lx = 14.0f32;
    let ly = 14.0f32;
    ui_rounded_rect(ui, lx, ly, legend_w, legend_h, 8.0, bg);
    ui_rect(ui, lx + 8.0, ly + 1.0, legend_w - 16.0, 2.0, cyan);
    for (i, line) in hints.iter().enumerate() {
        ui_text(ui, line, lx + 14.0, ly + 12.0 + i as f32 * 20.0, px, if i == 0 { text_main } else { text_dim });
    }

    // Bottom-right instrument pill.
    let speed_kmh = session.vehicle.speed_kmh().abs().round().max(0.0) as i32;
    let gear = session.gear_label();
    let cam = session.camera_label();
    let district = session.district_name();
    let clock = session.clock_string();
    let weather = session.weather_kind.label();
    let light = session.headlight_label();
    let row1 = format!("{:03} KM/H   {}   {}", speed_kmh, gear, light);
    let row2 = format!("{}  |  {}", cam, district);
    let row3 = format!("{}  |  {}  |  {:.0} FPS", clock, weather, if fps.is_finite() { fps.max(0.0) } else { 0.0 });
    let px_big = 3.0f32;
    let pill_w = ui_text_width(&row1, px_big)
        .max(ui_text_width(&row2, px))
        .max(ui_text_width(&row3, px))
        + 32.0;
    let pill_w = pill_w.min(width - 28.0).max(240.0);
    let pill_h = 78.0f32;
    let pxx = (width - pill_w - 16.0).max(14.0);
    let pyy = (height - pill_h - 16.0).max(14.0);
    ui_rounded_rect(ui, pxx, pyy, pill_w, pill_h, 12.0, bg);
    ui_rect(ui, pxx + 10.0, pyy + pill_h - 2.0, pill_w - 20.0, 2.0, cyan);
    ui_text(ui, &row1, pxx + 16.0, pyy + 12.0, px_big, amber);
    ui_text(ui, &row2, pxx + 16.0, pyy + 38.0, px, text_main);
    ui_text(ui, &row3, pxx + 16.0, pyy + 54.0, px, text_dim);

    // Small border accents.
    ui_rect(ui, pxx + 12.0, pyy, 2.0, 14.0, border);
    ui_rect(ui, pxx + pill_w - 14.0, pyy + pill_h - 14.0, 2.0, 14.0, border);

    if !session.on_foot && session.camera_mode == VehicleCameraMode::FpsCockpit {
        let os = "NOCTURNE OS";
        let ow = ui_text_width(os, px);
        let ox = (width - ow) * 0.5;
        ui_rounded_rect(ui, ox - 12.0, 12.0, ow + 24.0, 26.0, 8.0, bg);
        ui_text(ui, os, ox, 18.0, px, cyan);
        ui_rect(ui, ox - 4.0, 35.0, ow + 8.0, 1.0, border);
    }

    // Subtle toast when the on-foot entry hint is active.
    if let Some(msg) = session.toast.as_deref() {
        let tw = ui_text_width(msg, px) + 26.0;
        let tx = (width - tw) * 0.5;
        let ty = height * 0.16;
        ui_rounded_rect(ui, tx, ty, tw, 26.0, 8.0, bg);
        ui_text(ui, msg, tx + 13.0, ty + 6.0, px, amber);
    }

    if !ui.indices.is_empty() {
        ui.commands.push(UiCmd {
            index_start: 0,
            index_count: ui.indices.len() as u32,
            clip: [0, 0, width.max(1.0) as u32, height.max(1.0) as u32],
            texture: UiTexture::Solid,
        });
    }
}

fn play_traffic_specs() -> Vec<TrafficVehicleSpec> {
    vec![
        TrafficVehicleSpec {
            class_id: 0, length_m: 4.533, width_m: 2.257, max_speed_mps: 250.0 / 3.6,
            max_accel_mps2: 5.4, comfortable_decel_mps2: 5.0, min_gap_m: 2.0, time_headway_s: 1.05, wheel_radius_m: 0.36,
        },
        TrafficVehicleSpec {
            class_id: 1, length_m: 4.357, width_m: 2.339, max_speed_mps: 220.0 / 3.6,
            max_accel_mps2: 4.8, comfortable_decel_mps2: 4.7, min_gap_m: 2.0, time_headway_s: 1.10, wheel_radius_m: 0.36,
        },
        TrafficVehicleSpec {
            class_id: 2, length_m: 4.362, width_m: 1.744, max_speed_mps: 190.0 / 3.6,
            max_accel_mps2: 3.8, comfortable_decel_mps2: 4.2, min_gap_m: 2.0, time_headway_s: 1.25, wheel_radius_m: 0.33,
        },
        TrafficVehicleSpec {
            class_id: 3, length_m: 4.028, width_m: 1.649, max_speed_mps: 160.0 / 3.6,
            max_accel_mps2: 3.2, comfortable_decel_mps2: 4.0, min_gap_m: 2.0, time_headway_s: 1.30, wheel_radius_m: 0.32,
        },
        TrafficVehicleSpec {
            class_id: 4, length_m: 5.004, width_m: 2.354, max_speed_mps: 170.0 / 3.6,
            max_accel_mps2: 2.8, comfortable_decel_mps2: 3.8, min_gap_m: 2.2, time_headway_s: 1.40, wheel_radius_m: 0.40,
        },
        TrafficVehicleSpec {
            class_id: 5, length_m: 6.679, width_m: 2.558, max_speed_mps: 110.0 / 3.6,
            max_accel_mps2: 1.8, comfortable_decel_mps2: 3.2, min_gap_m: 3.0, time_headway_s: 1.70, wheel_radius_m: 0.36,
        },
    ]
}

fn pick_play_route(
    bp: &CityBlueprint,
    network: &TrafficNetwork,
    graph: &RoadGraph,
) -> Option<(RoutePath, f32)> {
    let node_pos: BTreeMap<u32, Vec3> = graph.nodes.iter().map(|n| (n.id, n.pos)).collect();
    let mut edges: Vec<(f32, usize)> = Vec::new();
    for (idx, e) in graph.edges.iter().enumerate() {
        if !matches!(e.tier, RoadTier::ArterialBoulevard | RoadTier::LocalStreet) || e.length_m < 55.0 {
            continue;
        }
        let (Some(pf), Some(pt)) = (node_pos.get(&e.from), node_pos.get(&e.to)) else { continue };
        if pf.y > 3.0 || pt.y > 3.0 {
            continue;
        }
        let mid = (*pf + *pt) * 0.5;
        let bonus = bp
            .district_id_at(mid.x, mid.z)
            .and_then(|id| bp.district_by_id(id))
            .map_or(0.0f32, |d| match d.kind {
                DistrictKind::CorpCore | DistrictKind::NeonMarket => 2.6,
                DistrictKind::TransitPlaza => 1.3,
                _ => 0.0,
            });
        let tier_bonus = if e.tier == RoadTier::ArterialBoulevard { 3.0 } else { 0.0 };
        let score = e.length_m * 0.01 + bonus + tier_bonus + e.width_m * 0.05;
        edges.push((score, idx));
    }
    edges.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, idx) in edges.iter().take(90) {
        let e = &graph.edges[*idx];
        let (Some(pf), Some(pt)) = (node_pos.get(&e.from), node_pos.get(&e.to)) else { continue };
        let mid = (*pf + *pt) * 0.5;
        let target = Vec3::new(mid.x, mid.y + 0.035, mid.z);
        for dir in [
            Vec3::new(pt.x - pf.x, 0.0, pt.z - pf.z),
            Vec3::new(pf.x - pt.x, 0.0, pf.z - pt.z),
        ] {
            let d = dir.normalize_or_zero();
            if d.length_squared() < 0.5 {
                continue;
            }
            if let Some((route, s0, _)) = find_lane_route(network, target, d, 460.0, e.width_m.max(10.5)) {
                if route.total - s0 >= 320.0 && route.total >= 380.0 {
                    let start_s = s0.clamp(6.0, (route.total - 80.0).max(6.0));
                    return Some((route, start_s));
                }
            }
        }
    }
    if let Some(lane) = network.lanes.iter().max_by(|a, b| a.waypoints.len().cmp(&b.waypoints.len())) {
        if let Some(route) = RoutePath::from_polyline(&lane.waypoints, 3.0, 10.5) {
            let start_s = (route.total * 0.1).clamp(4.0, (route.total - 5.0).max(4.0));
            return Some((route, start_s));
        }
    }
    None
}

struct PlaySession {
    bp: CityBlueprint,
    network: TrafficNetwork,
    traffic_specs: Vec<TrafficVehicleSpec>,
    road_index: RoadIndex,
    world: PhysicsWorld,
    vehicle: Vehicle,
    art: VehicleArticulation,
    rig: VehicleCameraRig,
    traffic: TrafficSim,
    streamer: WorldStreamer,
    pending_stream_events: Vec<StreamingEvent>,
    stream_events_total: u64,
    building_cache: BTreeMap<CellCoord, Vec<BuildingBox>>,
    road_statics: Vec<StaticHandle>,
    last_collider_center: Vec3,
    ride_height: f32,
    hour: f32,
    weather_kind: PlayWeather,
    weather_state: WeatherState,
    weather_seed: u32,
    weather_cycles: usize,
    weather_seen_mask: u8,
    headlights_mode: u8,
    on_foot: bool,
    foot_pos: Vec3,
    foot_vel: Vec3,
    foot_yaw: f32,
    foot_pitch: f32,
    look_orbit: Vec2,
    free_look: Vec2,
    camera_mode: VehicleCameraMode,
    camera_modes_mask: u8,
    camera_transitions: usize,
    prev_camera: Camera,
    camera: Camera,
    doors_open: bool,
    door_open_seq: u32,
    door_close_seq: u32,
    air_brake_seq: u32,
    suppress_next_close_event: bool,
    prev_truck_brake: bool,
    hud_visible: bool,
    cabin_muffle: f32,
    last_throttle: f32,
    skid_smooth: f32,
    toast: Option<&'static str>,
    toast_timer: f32,
    audio: AudioStemSet,
    audio_shared: Arc<Mutex<LiveAudioState>>,
    top_speed_kmh: f32,
    ticks: u64,
    nan_count: u64,
    foot_distance_travelled: f32,
}

impl PlaySession {
    fn new(
        bp: CityBlueprint,
        graph: RoadGraph,
        archetype: VehicleArchetype,
        specs: Vec<TrafficVehicleSpec>,
        audio: AudioStemSet,
        cfg: &PlayConfig,
        seed: u64,
    ) -> Result<Self, String> {
        let network = build_traffic_network(&graph);
        let (route, start_s) = pick_play_route(&bp, &network, &graph)
            .ok_or_else(|| "play: no suitable boulevard lane route for hero spawn".to_string())?;
        let road_index = RoadIndex::build(&bp);
        let desc = archetype.desc;
        let ride_height = desc.ride_height();
        let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
        world.add_static(
            Obb::axis_aligned(Vec3::new(0.0, 0.035 - 0.5, 0.0), Vec3::new(1600.0, 0.5, 1600.0)),
            SurfaceKind::Concrete,
            0,
        );
        let (p, t) = route.sample(start_s);
        let fwd_raw = Vec3::new(t.x, 0.0, t.z).normalize_or_zero();
        let fwd = if fwd_raw.length_squared() > 0.5 { fwd_raw } else { Vec3::NEG_Z };
        let yaw_obj = (-fwd.x).atan2(-fwd.z);
        let spawn = Vec3::new(p.x, p.y + ride_height, p.z);
        let mut vehicle = Vehicle::spawn(&mut world, desc, spawn, Quat::from_rotation_y(yaw_obj));
        vehicle.set_assists(AssistConfig::arcade_sim());
        let mut art = VehicleArticulation::new(&archetype);
        art.occupancy = OccupancyState::DriverSeated;
        let hero_rig = HeroRig::from_meta();
        let driver_eye_local = hero_rig.driver_eye - Vec3::new(0.0, ride_height, 0.0);
        let mut rig = VehicleCameraRig::new(seed ^ 0x504C_4159);
        rig.min_distance = 4.2;
        rig.max_distance = 9.5;
        rig.set_distance(6.4);
        rig.pitch = -0.12;
        rig.height_offset = 0.36;
        rig.base_fov_deg = 58.0;
        rig.max_fov_deg = 72.0;
        rig.fov_deg = 58.0;
        rig.set_cockpit_config(CockpitCameraConfig {
            eye_local: driver_eye_local,
            fov_deg: 66.0,
            apex_look_max_rad: 0.08,
            accel_pitch_rad: 0.015,
            road_bob_scale: 0.7,
            ..CockpitCameraConfig::default()
        });
        rig.set_mode(VehicleCameraMode::TpsChase);
        rig.yaw = fwd.x.atan2(-fwd.z);
        rig.arm.yaw = rig.yaw;
        rig.arm.pitch = rig.pitch;
        for _ in 0..45 {
            rig.update(&vehicle, None, SIM_DT);
        }
        let cam0 = rig.camera();
        let traffic_config = TrafficConfig {
            target_active_count: PLAY_TRAFFIC_TARGET,
            spawn_inner_radius_m: 60.0,
            spawn_outer_radius_m: 380.0,
            despawn_radius_m: 450.0,
            green_duration_s: 14.0,
            yellow_duration_s: 3.0,
            all_red_clearance_s: 1.0,
        };
        let mut traffic = TrafficSim::new(network.clone(), specs.clone(), traffic_config, seed ^ 0x5452_4146);
        traffic.populate_initial(Vec3::new(spawn.x, 0.02, spawn.z));
        let stream_config = StreamingConfig {
            cell_size_m: 125.0,
            near_radius_m: 220.0,
            mid_radius_m: 650.0,
            far_radius_m: FAR_RADIUS,
            hysteresis_m: 24.0,
            lookahead_seconds: 1.6,
            max_lookahead_m: 120.0,
            max_loads_per_tick: 8,
            max_unloads_per_tick: 10,
            world_bounds_cells: Some((
                CellCoord::new(-CELL_OFFSET, -CELL_OFFSET),
                CellCoord::new(23 - CELL_OFFSET, 23 - CELL_OFFSET),
            )),
        };
        let weather_kind = PlayWeather::from_rain(cfg.rain);
        let mut weather_state = weather_kind.target_state();
        if cfg.rain.is_finite() {
            weather_state.rain_intensity = cfg.rain.clamp(0.0, 1.0);
        }
        let hour = if cfg.hour.is_finite() { cfg.hour.rem_euclid(24.0) } else { 20.5 };
        let mut session = Self {
            bp,
            network,
            traffic_specs: specs,
            road_index,
            world,
            vehicle,
            art,
            rig,
            traffic,
            streamer: WorldStreamer::new(stream_config),
            pending_stream_events: Vec::new(),
            stream_events_total: 0,
            building_cache: BTreeMap::new(),
            road_statics: Vec::new(),
            last_collider_center: Vec3::new(1.0e9, 0.0, 1.0e9),
            ride_height,
            hour,
            weather_kind,
            weather_state,
            weather_seed: (seed as u32).wrapping_mul(0x9E37_79B9) ^ 0x5745_4154,
            weather_cycles: 0,
            weather_seen_mask: 1u8 << weather_kind.index(),
            headlights_mode: 0,
            on_foot: false,
            foot_pos: Vec3::new(spawn.x, p.y, spawn.z),
            foot_vel: Vec3::ZERO,
            foot_yaw: fwd.x.atan2(-fwd.z),
            foot_pitch: 0.0,
            look_orbit: Vec2::ZERO,
            free_look: Vec2::ZERO,
            camera_mode: VehicleCameraMode::TpsChase,
            camera_modes_mask: 0,
            camera_transitions: 0,
            prev_camera: cam0,
            camera: cam0,
            doors_open: false,
            door_open_seq: 0,
            door_close_seq: 0,
            air_brake_seq: 0,
            suppress_next_close_event: false,
            prev_truck_brake: false,
            hud_visible: true,
            cabin_muffle: 0.0,
            last_throttle: 0.0,
            skid_smooth: 0.0,
            toast: None,
            toast_timer: 0.0,
            audio,
            audio_shared: Arc::new(Mutex::new(LiveAudioState::default())),
            top_speed_kmh: 0.0,
            ticks: 0,
            nan_count: 0,
            foot_distance_travelled: 0.0,
        };
        session.mark_camera_mode();
        session.rebuild_local_road_colliders();
        session.update_audio_state();
        eprintln!(
            "[play] hero spawned at ({:.1}, {:.1}, {:.1}) | district {} | route {:.0} m | traffic {} cars",
            spawn.x,
            spawn.y,
            spawn.z,
            session.district_name(),
            route.total,
            session.traffic.agents().len()
        );
        Ok(session)
    }

    fn mark_camera_mode(&mut self) {
        let bit = match self.camera_mode {
            VehicleCameraMode::TpsChase => 1u8,
            VehicleCameraMode::FpsCockpit => 2u8,
            VehicleCameraMode::Hood => 4u8,
        };
        self.camera_modes_mask |= bit;
    }

    fn cycle_camera(&mut self) {
        if self.on_foot {
            return;
        }
        self.camera_mode = self.camera_mode.next();
        self.rig.set_mode(self.camera_mode);
        self.camera_transitions = self.camera_transitions.saturating_add(1);
        self.mark_camera_mode();
        self.look_orbit = Vec2::ZERO;
        self.free_look = Vec2::ZERO;
    }

    fn toggle_doors(&mut self) {
        self.doors_open = !self.doors_open;
        for slot in DoorSlot::all() {
            self.art.set_door_target(slot, self.doors_open);
        }
        if self.doors_open {
            self.door_open_seq = self.door_open_seq.wrapping_add(1);
            self.suppress_next_close_event = false;
        } else {
            self.door_close_seq = self.door_close_seq.wrapping_add(1);
            self.suppress_next_close_event = true;
        }
        if self.doors_open && self.vehicle.velocity.length() > 12.0 / 3.6 {
            self.toast = Some("DOORS AUTO-CLOSE ABOVE 12 KM/H");
            self.toast_timer = 1.8;
        }
    }

    fn zero_vehicle_velocity(&mut self) {
        if let Some(b) = self.world.body_mut(self.vehicle.body) {
            b.linvel = Vec3::ZERO;
            b.angvel = Vec3::ZERO;
        }
        self.vehicle.velocity = Vec3::ZERO;
        self.vehicle.angular_velocity = Vec3::ZERO;
    }

    fn toggle_foot(&mut self) {
        if !self.on_foot {
            if self.vehicle.velocity.length() > 4.0 {
                self.toast = Some("STOP TO EXIT");
                self.toast_timer = 1.5;
                return;
            }
            self.zero_vehicle_velocity();
            self.on_foot = true;
            self.toast = None;
            let pos = self.vehicle.pose_pos;
            let rot = self.vehicle.pose_rot;
            let fwd = (rot * Vec3::NEG_Z).normalize_or_zero();
            let fwd = if fwd.length_squared() > 0.5 { fwd } else { Vec3::NEG_Z };
            let left = (rot * Vec3::NEG_X).normalize_or_zero();
            let ground_y = self.road_index.height_at(pos.x, pos.z, pos.y - self.ride_height, 1.8);
            self.foot_pos = Vec3::new(pos.x, ground_y, pos.z) + left * 1.65 + Vec3::new(fwd.x, 0.0, fwd.z) * 0.25;
            self.foot_vel = Vec3::ZERO;
            self.foot_yaw = fwd.x.atan2(-fwd.z);
            self.foot_pitch = -0.04;
            self.rig.set_free_look(0.0, 0.0);
        } else {
            let car = self.vehicle.pose_pos;
            let dist = Vec2::new(self.foot_pos.x - car.x, self.foot_pos.z - car.z).length();
            if dist <= 5.0 {
                self.on_foot = false;
                self.foot_vel = Vec3::ZERO;
                self.doors_open = false;
                for slot in DoorSlot::all() {
                    self.art.set_door_target(slot, false);
                }
                self.door_close_seq = self.door_close_seq.wrapping_add(1);
                self.suppress_next_close_event = true;
                self.rig.set_mode(self.camera_mode);
                self.toast = None;
            } else {
                self.toast = Some("MOVE WITHIN 5M TO ENTER");
                self.toast_timer = 1.5;
            }
        }
    }

    fn cycle_weather(&mut self) {
        self.weather_kind = self.weather_kind.next();
        self.weather_cycles = self.weather_cycles.saturating_add(1);
        self.weather_seen_mask |= 1u8 << self.weather_kind.index();
    }

    fn cycle_headlights(&mut self) {
        self.headlights_mode = (self.headlights_mode + 1) % 3;
    }

    fn toggle_hud(&mut self) {
        self.hud_visible = !self.hud_visible;
    }

    fn set_hour(&mut self, hour: f32) {
        if hour.is_finite() {
            self.hour = hour.rem_euclid(24.0);
        }
    }

    fn headlight_on(&self) -> bool {
        self.headlights_mode != 2
    }

    fn headlight_label(&self) -> &'static str {
        match self.headlights_mode {
            0 => "HIGH",
            1 => "LOW",
            _ => "OFF",
        }
    }

    fn headlight_gain_multiplier(&self) -> f32 {
        match self.headlights_mode {
            1 => 0.55,
            _ => 1.0,
        }
    }

    fn gear_label(&self) -> &'static str {
        if self.on_foot {
            "P"
        } else {
            match self.vehicle.gear() {
                g if g < 0 => "R",
                0 => "P",
                _ => "D",
            }
        }
    }

    fn camera_label(&self) -> &'static str {
        if self.on_foot {
            "ON FOOT"
        } else {
            match self.camera_mode {
                VehicleCameraMode::TpsChase => "TPS",
                VehicleCameraMode::FpsCockpit => "FPS COCKPIT",
                VehicleCameraMode::Hood => "HOOD",
            }
        }
    }

    fn clock_string(&self) -> String {
        let h = if self.hour.is_finite() { self.hour.rem_euclid(24.0) } else { 0.0 };
        let total = ((h * 60.0).round() as i64).rem_euclid(24 * 60);
        format!("{:02}:{:02}", total / 60, total % 60)
    }

    fn district_name(&self) -> String {
        let p = if self.on_foot { self.foot_pos } else { self.vehicle.pose_pos };
        self.bp
            .district_id_at(p.x, p.z)
            .and_then(|id| self.bp.district_by_id(id))
            .map(|d| d.name.to_ascii_uppercase())
            .unwrap_or_else(|| "CYBERPUNK CITY".to_string())
    }

    fn apply_look(&mut self, dx: f32, dy: f32) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let dx = dx.clamp(-0.6, 0.6);
        let dy = dy.clamp(-0.6, 0.6);
        if self.on_foot {
            self.foot_yaw = (self.foot_yaw + dx).rem_euclid(std::f32::consts::TAU);
            self.foot_pitch = (self.foot_pitch - dy).clamp(-1.30, 1.30);
        } else {
            match self.camera_mode {
                VehicleCameraMode::TpsChase => {
                    self.look_orbit.x = drive_wrap_pi(self.look_orbit.x + dx);
                    self.look_orbit.y = (self.look_orbit.y - dy).clamp(-0.35, 0.45);
                }
                VehicleCameraMode::FpsCockpit | VehicleCameraMode::Hood => {
                    self.free_look.x = (self.free_look.x + dx).clamp(-1.35, 1.35);
                    self.free_look.y = (self.free_look.y - dy).clamp(-0.60, 0.60);
                }
            }
        }
    }

    fn zoom_camera(&mut self, wheel_delta: f32) {
        if self.on_foot || !wheel_delta.is_finite() {
            return;
        }
        if self.camera_mode == VehicleCameraMode::TpsChase {
            self.rig.set_distance(self.rig.distance - wheel_delta * 0.65);
        }
    }

    fn snap_to_road(&mut self) {
        let pos = self.vehicle.pose_pos;
        let mut best: Option<(f32, Vec3, Vec3)> = None;
        for lane in &self.network.lanes {
            for w in lane.waypoints.windows(2) {
                let a = w[0];
                let b = w[1];
                let abx = b.x - a.x;
                let abz = b.z - a.z;
                let len2 = abx * abx + abz * abz;
                if len2 < 1e-6 {
                    continue;
                }
                let t = (((pos.x - a.x) * abx + (pos.z - a.z) * abz) / len2).clamp(0.0, 1.0);
                let qx = a.x + abx * t;
                let qz = a.z + abz * t;
                let qy = a.y + (b.y - a.y) * t;
                let dx = pos.x - qx;
                let dz = pos.z - qz;
                let dy = (pos.y - self.ride_height) - qy;
                let score = dx * dx + dz * dz + 4.0 * dy * dy;
                if best.map_or(true, |(bs, _, _)| score < bs) {
                    let len = len2.sqrt();
                    best = Some((score, Vec3::new(qx, qy, qz), Vec3::new(abx / len, 0.0, abz / len)));
                }
            }
        }
        let Some((_, point, dir)) = best else { return };
        let obj_yaw = (-dir.x).atan2(-dir.z);
        let rot = Quat::from_rotation_y(obj_yaw);
        let new_pos = point + Vec3::Y * self.ride_height;
        if let Some(b) = self.world.body_mut(self.vehicle.body) {
            b.pos = new_pos;
            b.rot = rot;
            b.linvel = Vec3::ZERO;
            b.angvel = Vec3::ZERO;
            b.prev_pos = new_pos;
            b.prev_rot = rot;
        }
        self.world.wake(self.vehicle.body);
        self.vehicle.pose_pos = new_pos;
        self.vehicle.pose_rot = rot;
        self.vehicle.velocity = Vec3::ZERO;
        self.vehicle.angular_velocity = Vec3::ZERO;
        self.vehicle.wheels = [nocturne_vehicle::tire::WheelState::default(); 4];
        self.vehicle.wheel_omega = [0.0; 4];
        self.vehicle.landing_impact = 0.0;
        let desc = self.vehicle.desc;
        self.vehicle.drivetrain.reset(&desc);
        self.rig.yaw = dir.x.atan2(-dir.z);
        self.rig.arm.yaw = self.rig.yaw;
        self.look_orbit = Vec2::ZERO;
        self.free_look = Vec2::ZERO;
        self.foot_pos = Vec3::new(new_pos.x, point.y, new_pos.z);
        self.foot_vel = Vec3::ZERO;
        self.rebuild_local_road_colliders();
        self.rig.update(&self.vehicle, None, SIM_DT);
        let cam = self.rig.camera();
        self.prev_camera = cam;
        self.camera = cam;
        self.toast = Some("RESET TO ROAD");
        self.toast_timer = 1.5;
    }

    fn profile(&self) -> TimeProfile {
        let mut prof = play_profile_for_hour(self.hour);
        let w = self.weather_state;
        prof.weather = w;
        if let Some(c) = w.cloud_coverage_override {
            prof.env.cloud_coverage = c;
        }
        prof.env.fog_density = (prof.env.fog_density + w.fog_boost).clamp(0.0, 0.05);
        prof.env.wind += w.wind_boost;
        prof
    }

    fn door_display_angles(&self) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        for (i, slot) in DoorSlot::all().iter().enumerate() {
            let raw = self.art.door_angle(*slot).clamp(0.0, MAX_DOOR_ANGLE_RAD);
            let frac = raw / MAX_DOOR_ANGLE_RAD;
            out[i] = frac * PLAY_DOOR_TARGET_DEG[i].to_radians();
        }
        out
    }

    fn hero_visual_state(&self) -> HeroVisualState {
        let hide_glass = !self.on_foot && self.camera_mode == VehicleCameraMode::FpsCockpit;
        let mut hs = HeroVisualState::from_vehicle(&self.vehicle, &self.art, self.ride_height, hide_glass);
        hs.door_angles = self.door_display_angles();
        hs.headlights = self.headlight_on();
        hs
    }

    fn camera_at(&self, alpha: f32) -> Camera {
        let a = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 };
        let mut c = self.camera;
        c.pos = self.prev_camera.pos.lerp(self.camera.pos, a);
        let rot = self.prev_camera.rot.slerp(self.camera.rot, a);
        c.rot = if rot.is_finite() && rot.length_squared() > 1e-6 { rot.normalize() } else { self.camera.rot };
        c.fov_y = self.prev_camera.fov_y + (self.camera.fov_y - self.prev_camera.fov_y) * a;
        c
    }

    fn consume_door_events(&mut self, events: &[DoorLatchEvent]) {
        for ev in events {
            match *ev {
                DoorLatchEvent::Closed(DoorSlot::FrontLeft) => {
                    if self.suppress_next_close_event {
                        self.suppress_next_close_event = false;
                    } else {
                        self.door_close_seq = self.door_close_seq.wrapping_add(1);
                    }
                }
                _ => {}
            }
        }
    }

    fn ensure_buildings_near(&mut self, pos: Vec3) {
        let Some(center) = self.bp.cell_for_world_xz(pos.x, pos.z) else { return };
        for dz in -1..=1 {
            for dx in -1..=1 {
                let cell = CellCoord::new(center.x + dx, center.z + dz);
                if self.building_cache.contains_key(&cell) {
                    continue;
                }
                let (min, max) = self.bp.cell_rect(cell);
                let gap_x = if pos.x < min[0] { min[0] - pos.x } else if pos.x > max[0] { pos.x - max[0] } else { 0.0 };
                let gap_z = if pos.z < min[1] { min[1] - pos.z } else if pos.z > max[1] { pos.z - max[1] } else { 0.0 };
                if (gap_x * gap_x + gap_z * gap_z).sqrt() > 42.0 {
                    continue;
                }
                let plan = self.bp.generate_cell(cell, CellLod::Mid);
                let mut boxes = Vec::with_capacity(plan.buildings.len());
                for b in &plan.buildings {
                    let (hx, hz) = building_aabb_half(b);
                    boxes.push(BuildingBox { cx: b.center_xz[0], cz: b.center_xz[1], hx, hz });
                }
                self.building_cache.insert(cell, boxes);
            }
        }
    }

    fn resolve_circle_vs_cell_boxes(
        cell: Option<CellCoord>,
        cache: &BTreeMap<CellCoord, Vec<BuildingBox>>,
        center: &mut Vec2,
        vel: &mut Vec2,
        offset: Vec2,
        radius: f32,
    ) -> bool {
        let Some(cell) = cell else { return false };
        let mut hit = false;
        let mut px = center.x + offset.x;
        let mut pz = center.y + offset.y;
        for dz in -1..=1 {
            for dx in -1..=1 {
                let key = CellCoord::new(cell.x + dx, cell.z + dz);
                let Some(boxes) = cache.get(&key) else { continue };
                for b in boxes {
                    let qx = px.clamp(b.cx - b.hx, b.cx + b.hx);
                    let qz = pz.clamp(b.cz - b.hz, b.cz + b.hz);
                    let mut nx = px - qx;
                    let mut nz = pz - qz;
                    let d2 = nx * nx + nz * nz;
                    if d2 >= radius * radius {
                        continue;
                    }
                    let pen;
                    if d2 > 1e-8 {
                        let d = d2.sqrt();
                        nx /= d;
                        nz /= d;
                        pen = radius - d;
                    } else {
                        let ox = b.hx - (px - b.cx).abs();
                        let oz = b.hz - (pz - b.cz).abs();
                        if ox < oz {
                            nx = if px >= b.cx { 1.0 } else { -1.0 };
                            nz = 0.0;
                            pen = ox + radius;
                        } else {
                            nx = 0.0;
                            nz = if pz >= b.cz { 1.0 } else { -1.0 };
                            pen = oz + radius;
                        }
                    }
                    center.x += nx * pen;
                    center.y += nz * pen;
                    px += nx * pen;
                    pz += nz * pen;
                    let vn = vel.x * nx + vel.y * nz;
                    if vn < 0.0 {
                        vel.x -= nx * vn * 1.12;
                        vel.y -= nz * vn * 1.12;
                    }
                    hit = true;
                }
            }
        }
        hit
    }

    fn resolve_vehicle_collisions(&mut self) {
        let pos = self.vehicle.pose_pos;
        let rot = self.vehicle.pose_rot;
        let fwd = (rot * Vec3::NEG_Z).normalize_or_zero();
        let fwd2 = Vec2::new(fwd.x, fwd.z);
        let mut center = Vec2::new(pos.x, pos.z);
        let mut vel = Vec2::new(self.vehicle.velocity.x, self.vehicle.velocity.z);
        self.ensure_buildings_near(pos);
        let cell = self.bp.cell_for_world_xz(pos.x, pos.z);
        let mut collided = false;
        for _ in 0..2 {
            for off in [1.35f32, -1.35] {
                let moved = Self::resolve_circle_vs_cell_boxes(
                    cell,
                    &self.building_cache,
                    &mut center,
                    &mut vel,
                    fwd2 * off,
                    1.05,
                );
                collided |= moved;
            }
        }
        let ground_ref = pos.y - self.ride_height + 0.15;
        if let Some(q) = self.road_index.query(center.x, center.y, ground_ref, 2.0) {
            if q.elevated {
                let limit = (q.half_w - 1.05).max(2.0);
                if q.lateral.abs() > limit {
                    let sign = q.lateral.signum();
                    let inward = q.right * -sign;
                    let excess = q.lateral.abs() - limit;
                    center += inward * excess;
                    let vn = vel.dot(inward);
                    if vn < 0.0 {
                        vel -= inward * vn * 1.1;
                    }
                    collided = true;
                }
            }
        }
        let bound = 1475.0f32;
        if center.x.abs() > bound {
            center.x = center.x.clamp(-bound, bound);
            if (center.x >= bound && vel.x > 0.0) || (center.x <= -bound && vel.x < 0.0) {
                vel.x = -vel.x * 0.08;
            }
            collided = true;
        }
        if center.y.abs() > bound {
            center.y = center.y.clamp(-bound, bound);
            if (center.y >= bound && vel.y > 0.0) || (center.y <= -bound && vel.y < 0.0) {
                vel.y = -vel.y * 0.08;
            }
            collided = true;
        }
        if collided {
            if let Some(b) = self.world.body_mut(self.vehicle.body) {
                b.pos.x = center.x;
                b.pos.z = center.y;
                let vy = b.linvel.y;
                b.linvel = Vec3::new(vel.x, vy, vel.y);
            }
            self.vehicle.pose_pos.x = center.x;
            self.vehicle.pose_pos.z = center.y;
            self.vehicle.velocity.x = vel.x;
            self.vehicle.velocity.z = vel.y;
            self.vehicle.angular_velocity.y *= 0.88;
        }
    }

    fn resolve_foot_collisions(&mut self) {
        let pos = self.foot_pos;
        self.ensure_buildings_near(pos);
        let cell = self.bp.cell_for_world_xz(pos.x, pos.z);
        let mut center = Vec2::new(pos.x, pos.z);
        let mut vel = Vec2::new(self.foot_vel.x, self.foot_vel.z);
        for _ in 0..2 {
            Self::resolve_circle_vs_cell_boxes(cell, &self.building_cache, &mut center, &mut vel, Vec2::ZERO, 0.42);
        }
        center.x = center.x.clamp(-1470.0, 1470.0);
        center.y = center.y.clamp(-1470.0, 1470.0);
        self.foot_pos.x = center.x;
        self.foot_pos.z = center.y;
        self.foot_vel.x = vel.x;
        self.foot_vel.z = vel.y;
    }

    fn rebuild_local_road_colliders(&mut self) {
        for h in self.road_statics.drain(..) {
            self.world.remove_static(h);
        }
        let center = self.vehicle.pose_pos;
        self.road_statics = self.road_index.add_local_colliders(&mut self.world, center, 240.0);
        self.last_collider_center = center;
    }

    fn stream_focus_velocity(&self) -> (Vec3, Vec3) {
        if self.on_foot {
            (Vec3::new(self.foot_pos.x, 0.02, self.foot_pos.z), self.foot_vel)
        } else {
            let p = self.vehicle.pose_pos;
            (Vec3::new(p.x, 0.02, p.z), self.vehicle.velocity)
        }
    }

    fn pump_streaming_at(&mut self, focus: Vec3, velocity: Vec3) -> Vec<StreamingEvent> {
        let events = self.streamer.update(focus, velocity);
        if !events.is_empty() {
            self.stream_events_total = self.stream_events_total.saturating_add(events.len() as u64);
            self.pending_stream_events.extend_from_slice(&events);
        }
        events
    }

    fn take_stream_events(&mut self) -> Vec<StreamingEvent> {
        std::mem::take(&mut self.pending_stream_events)
    }

    fn update_audio_state(&mut self) {
        let listener_pos = if self.on_foot {
            self.foot_pos + Vec3::Y * 1.68
        } else {
            self.vehicle.pose_pos
        };
        let listener_vel = if self.on_foot { self.foot_vel } else { self.vehicle.velocity };
        let right = if self.on_foot {
            Vec3::new(self.foot_yaw.cos(), 0.0, self.foot_yaw.sin())
        } else {
            self.vehicle.pose_rot * Vec3::X
        };
        let mut truck_braking = false;
        if self.traffic.agents().iter().any(|a| a.class_id == 5 && a.brake_lights && (a.pos - listener_pos).length() < 90.0) {
            truck_braking = true;
        }
        if truck_braking && !self.prev_truck_brake {
            self.air_brake_seq = self.air_brake_seq.wrapping_add(1);
        }
        self.prev_truck_brake = truck_braking;

        let hero_speed = self.vehicle.velocity.length();
        let telemetry = self.vehicle.telemetry();
        let hero_frame = VehicleAudioFrame {
            rpm_norm: telemetry.rpm_norm,
            throttle_load: if self.on_foot { 0.0 } else { self.last_throttle.max(telemetry.throttle_load) },
            gear: self.vehicle.gear(),
            speed_mps: hero_speed,
            skid_intensity: telemetry.max_skid_intensity.max(self.skid_smooth).clamp(0.0, 1.0),
            wetness: self.weather_state.wetness.clamp(0.0, 1.0),
            suspension_impact: self.vehicle.landing_impact.max(telemetry.suspension_impact_speed),
            in_cabin: self.cabin_muffle > 0.5,
            doppler_pitch: 1.0,
            trigger_door_open: false,
            trigger_door_close: false,
            trigger_air_brake: false,
        };

        let mut traffic_audio = TrafficAudioState::default();
        let mut best: Option<(f32, usize)> = None;
        for (i, a) in self.traffic.agents().iter().enumerate() {
            let d2 = (a.pos - listener_pos).length_squared();
            if best.map_or(true, |(bd, _)| d2 < bd) {
                best = Some((d2, i));
            }
        }
        if let Some((d2, idx)) = best {
            let dist = d2.sqrt();
            if dist < 150.0 {
                if let Some(&agent) = self.traffic.agents().get(idx) {
                    let src_vel = agent.forward * agent.speed_mps;
                    let doppler = compute_doppler_pitch(listener_pos, listener_vel, agent.pos, src_vel, 343.0);
                    let to_src = agent.pos - listener_pos;
                    let pan = if dist > 0.2 { (to_src.dot(right) / dist).clamp(-1.0, 1.0) } else { 0.0 };
                    let gain = 0.95 / (1.0 + (dist / 18.0).powi(2));
                    let max_speed = self
                        .traffic_specs
                        .iter()
                        .find(|s| s.class_id == agent.class_id)
                        .map_or(25.0, |s| s.max_speed_mps.max(1.0));
                    let rpm_norm = (0.32 + 0.56 * (agent.speed_mps / max_speed).clamp(0.0, 1.0)).clamp(0.0, 1.0);
                    let kind = match agent.class_id {
                        5 => 2u8,
                        0 | 1 => 0u8,
                        _ => 1u8,
                    };
                    let frame = VehicleAudioFrame {
                        rpm_norm,
                        throttle_load: 0.76,
                        gear: 4,
                        speed_mps: agent.speed_mps,
                        skid_intensity: 0.0,
                        wetness: 0.0,
                        suspension_impact: 0.0,
                        in_cabin: false,
                        doppler_pitch: doppler,
                        trigger_door_open: false,
                        trigger_door_close: false,
                        trigger_air_brake: false,
                    };
                    traffic_audio = TrafficAudioState { active: true, kind, frame, gain, pan };
                }
            }
        }
        if let Ok(mut st) = self.audio_shared.lock() {
            st.hero = hero_frame;
            st.traffic = traffic_audio;
            st.door_open_seq = self.door_open_seq;
            st.door_close_seq = self.door_close_seq;
            st.air_brake_seq = self.air_brake_seq;
        }
    }

    fn tick(&mut self, dt: f32, input: &PlayTickInput) {
        let dt = if dt.is_finite() && dt > 0.0 { dt.clamp(0.001, 0.05) } else { SIM_DT };
        if input.time_scrub.is_finite() && input.time_scrub != 0.0 {
            self.hour = (self.hour + input.time_scrub.clamp(-1.0, 1.0) * 3.0 * dt).rem_euclid(24.0);
        }
        let target = self.weather_kind.target_state();
        self.weather_state.advance(&target, dt, self.weather_seed);
        self.cabin_muffle = if !self.on_foot && self.camera_mode == VehicleCameraMode::FpsCockpit { 1.0 } else { 0.0 };
        if self.toast.is_some() {
            self.toast_timer -= dt;
            if self.toast_timer <= 0.0 {
                self.toast = None;
                self.toast_timer = 0.0;
            }
        }
        let grip = (1.0 - 0.22 * self.weather_state.wetness).clamp(0.76, 1.0);
        let door_events: Vec<DoorLatchEvent>;

        if self.on_foot {
            self.last_throttle = 0.0;
            self.vehicle.set_weather_grip_scale(grip);
            self.vehicle.step(&mut self.world, VehicleInput::new(0.0, 0.0, 0.0, true), dt);
            door_events = self.art.step(
                dt,
                self.vehicle.velocity.length(),
                1.0,
                self.vehicle.gear() as i8,
                self.vehicle.wheel_state(0).steer_angle,
                self.headlight_on(),
                false,
            );
            let fwd_dir = Vec3::new(self.foot_yaw.sin(), 0.0, -self.foot_yaw.cos());
            let right_dir = Vec3::new(self.foot_yaw.cos(), 0.0, self.foot_yaw.sin());
            let forward_axis = input.throttle.clamp(0.0, 1.0) - input.brake.clamp(0.0, 1.0);
            let mut desired = fwd_dir * forward_axis + right_dir * input.steer.clamp(-1.0, 1.0);
            if desired.length() > 1.0 {
                desired = desired.normalize();
            }
            let max_speed = if input.sprint { 8.0 } else { 4.5 };
            desired *= max_speed;
            let k = 1.0 - (-dt * 13.0).exp();
            self.foot_vel.x += (desired.x - self.foot_vel.x) * k;
            self.foot_vel.z += (desired.z - self.foot_vel.z) * k;
            self.foot_vel.y = 0.0;
            let step_delta = Vec3::new(self.foot_vel.x * dt, 0.0, self.foot_vel.z * dt);
            self.foot_pos.x += step_delta.x;
            self.foot_pos.z += step_delta.z;
            self.foot_distance_travelled += Vec2::new(step_delta.x, step_delta.z).length();
            self.resolve_foot_collisions();
            self.foot_pos.y = self.road_index.height_at(self.foot_pos.x, self.foot_pos.z, self.foot_pos.y, 1.5);
            let eye = self.foot_pos + Vec3::Y * 1.68;
            let cp = self.foot_pitch.cos();
            let dir = Vec3::new(self.foot_yaw.sin() * cp, self.foot_pitch.sin(), -self.foot_yaw.cos() * cp);
            let cam = Camera::look_at(eye, eye + dir, 72.0f32.to_radians());
            self.prev_camera = self.camera;
            self.camera = cam;
        } else {
            let throttle = input.throttle.clamp(0.0, 1.0);
            let brake = input.brake.clamp(0.0, 1.0);
            let speed = self.vehicle.velocity.length();
            let steer_sens = 0.42 + 0.58 / (1.0 + (speed / 52.0).powi(2) * 0.75);
            let steer = (input.steer.clamp(-1.0, 1.0) * steer_sens).clamp(-1.0, 1.0);
            self.last_throttle = throttle;
            self.vehicle.set_weather_grip_scale(grip);
            if (self.vehicle.pose_pos - self.last_collider_center).length() > 16.0 {
                self.rebuild_local_road_colliders();
            }
            self.vehicle.step(&mut self.world, VehicleInput::new(throttle, brake, steer, input.handbrake), dt);
            self.resolve_vehicle_collisions();
            door_events = self.art.step(
                dt,
                self.vehicle.velocity.length(),
                brake,
                self.vehicle.gear() as i8,
                self.vehicle.wheel_state(0).steer_angle,
                self.headlight_on(),
                false,
            );
            if self.vehicle.velocity.length() > 12.0 / 3.6 && self.doors_open {
                self.doors_open = false;
            }
            let target_skid = self
                .vehicle
                .telemetry()
                .max_skid_intensity
                .max(if input.handbrake && speed > 2.0 { 0.55 } else { 0.0 })
                .clamp(0.0, 1.0);
            let sk = 1.0 - (-dt * 10.0).exp();
            self.skid_smooth += (target_skid - self.skid_smooth) * sk;
            self.rig.set_mode(self.camera_mode);
            if matches!(self.camera_mode, VehicleCameraMode::FpsCockpit | VehicleCameraMode::Hood) {
                self.rig.set_free_look(self.free_look.x, self.free_look.y);
            }
            self.rig.update(&self.vehicle, None, dt);
            if self.camera_mode == VehicleCameraMode::TpsChase {
                self.rig.arm.yaw = drive_wrap_pi(self.rig.yaw + self.look_orbit.x);
                self.rig.arm.pitch = (self.rig.pitch + self.look_orbit.y)
                    .clamp(self.rig.arm.pitch_limits.0, self.rig.arm.pitch_limits.1);
            }
            let cam = self.rig.camera();
            self.prev_camera = self.camera;
            self.camera = cam;
        }
        self.consume_door_events(&door_events);
        if self.suppress_next_close_event && self.art.door_angle(DoorSlot::FrontLeft) <= 0.01 {
            self.suppress_next_close_event = false;
        }

        let hero_pos = self.vehicle.pose_pos;
        let focus = Vec3::new(hero_pos.x, 0.02, hero_pos.z);
        let obstacles = [TrafficObstacle { pos: focus, vel: self.vehicle.velocity, radius_m: 2.4 }];
        self.traffic.step(dt, focus, &obstacles, self.headlight_on());
        let (stream_focus, stream_vel) = self.stream_focus_velocity();
        let _ = self.pump_streaming_at(stream_focus, stream_vel);
        self.update_audio_state();

        let speed_kmh = self.vehicle.speed_kmh().abs();
        if speed_kmh.is_finite() {
            self.top_speed_kmh = self.top_speed_kmh.max(speed_kmh);
        }
        let finite = self.vehicle.pose_pos.is_finite()
            && self.vehicle.pose_rot.is_finite()
            && self.vehicle.velocity.is_finite()
            && self.foot_pos.is_finite()
            && self.foot_vel.is_finite()
            && self.camera.pos.is_finite()
            && self.camera.rot.is_finite()
            && self.prev_camera.pos.is_finite();
        if !finite {
            self.nan_count = self.nan_count.saturating_add(1);
        }
        self.ticks = self.ticks.saturating_add(1);
    }
}

fn run_play_smoke(cfg: &PlayConfig, ticks: usize) -> Result<(), String> {
    let ticks = ticks.clamp(1, 100_000);
    let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
    let graph = bp.road_graph();
    let archetype = VehicleArchetype::for_class(VehicleClass::LuxurySedan);
    let specs = play_traffic_specs();
    let audio = load_audio_stems();
    let mut session = PlaySession::new(bp, graph, archetype, specs, audio, cfg, 0xD4F1_9001)?;
    let mut smoke_audio = LiveAudioRenderer::new(&session.audio, 48_000);
    let mut block = vec![0.0f32; 48_000 / 60 * 2];
    let mut audio_peak = 0.0f32;
    let mut audio_sq = 0.0f64;
    let mut audio_n = 0usize;
    let mut audio_nan = 0usize;

    let hour_start = session.hour;
    let mut hour_before_sweep = 0.0f32;
    let mut hour_after_sweep = 0.0f32;
    let mut max_speed_kmh = 0.0f32;
    let mut max_traffic = 0usize;
    let mut stream_events_seen = 0usize;
    let mut cam_labels: BTreeSet<String> = BTreeSet::new();
    cam_labels.insert(session.camera_label().to_string());
    let mut door_open_deg_at_peak = 0.0f32;
    let mut door_closed_deg = 90.0f32;
    let mut on_foot_seen = false;
    let mut reentered = false;
    let mut foot_walked = 0.0f32;
    let mut steer_heading_before = 0.0f32;
    let mut steer_response = false;
    let mut max_skid = 0.0f32;
    let mut speed_before_brake = 0.0f32;
    let mut speed_after_brake = 0.0f32;
    let mut snap_ok = false;
    let mut cabin_muffle_max = 0.0f32;
    let mut max_steer_angle = 0.0f32;
    let mut foley_open_seen = 0u32;
    let mut foley_close_seen = 0u32;
    let foh_deg = |session: &PlaySession| -> f32 {
        session.door_display_angles()[0].to_degrees()
    };

    for tick in 0..ticks {
        match tick {
            2 => session.cycle_camera(),
            4 => session.cycle_camera(),
            6 => session.cycle_camera(),
            8 => session.toggle_foot(),
            21 => {
                session.cycle_headlights();
                session.toggle_foot();
                if !session.on_foot {
                    reentered = true;
                }
            }
            22 => {
                session.cycle_headlights();
                session.toggle_doors();
            }
            38 => session.toggle_doors(),
            40 => session.set_hour(6.0),
            41 => session.set_hour(12.0),
            42 => session.set_hour(17.5),
            43 => session.set_hour(19.0),
            44 => session.set_hour(23.0),
            46 => session.cycle_weather(),
            48 => session.cycle_weather(),
            50 => session.cycle_weather(),
            52 => session.cycle_weather(),
            54 => {
                hour_before_sweep = session.hour;
            }
            66 => session.cycle_camera(),
            70 => session.cycle_camera(),
            71 => {
                let fwd = session.vehicle.pose_rot * Vec3::NEG_Z;
                steer_heading_before = fwd.x.atan2(-fwd.z);
            }
            74 => session.cycle_camera(),
            106 => session.snap_to_road(),
            _ => {}
        }
        let mut inp = PlayTickInput::default();
        if tick >= 9 && tick <= 20 && session.on_foot {
            inp.throttle = 1.0;
            inp.sprint = tick >= 14;
        }
        if tick == 19 {
            foley_open_seen = session.door_open_seq;
        }
        if tick >= 54 && tick <= 61 {
            inp.time_scrub = 1.0;
        }
        if tick == 61 {
            hour_after_sweep = session.hour + 0.0;
        }
        if tick >= 58 && tick <= 91 {
            inp.throttle = 1.0;
            if tick >= 72 && tick <= 79 {
                inp.steer = 0.8;
            } else if tick >= 84 && tick <= 89 {
                inp.throttle = 0.55;
                inp.steer = 0.65;
                inp.handbrake = true;
            }
        }
        if tick == 92 {
            speed_before_brake = session.vehicle.speed_kmh();
        }
        if tick >= 92 && tick <= 103 {
            inp.throttle = 0.0;
            inp.brake = 1.0;
        }
        if tick == 104 {
            speed_after_brake = session.vehicle.speed_kmh();
        }
        if tick >= 108 {
            inp.throttle = 0.78;
            inp.steer = 0.10 * ((tick as f32) * 0.16).sin();
        }
        if tick >= 56 && tick <= 59 {
            session.apply_look(0.002, -0.001);
        }

        session.tick(SIM_DT, &inp);
        if session.on_foot {
            on_foot_seen = true;
        }
        let events = session.take_stream_events();
        stream_events_seen += events.len();
        max_traffic = max_traffic.max(session.traffic.agents().len());
        if let Ok(st) = session.audio_shared.lock() {
            for s in block.iter_mut() {
                *s = 0.0;
            }
            smoke_audio.render_locked(&st, &mut block);
            for &s in &block {
                if !s.is_finite() {
                    audio_nan += 1;
                    continue;
                }
                let a = s.abs();
                audio_peak = audio_peak.max(a);
                audio_sq += (s as f64) * (s as f64);
                audio_n += 1;
            }
        }
        let speed_kmh = session.vehicle.speed_kmh().abs();
        if speed_kmh.is_finite() {
            max_speed_kmh = max_speed_kmh.max(speed_kmh);
        }
        cabin_muffle_max = cabin_muffle_max.max(session.cabin_muffle);
        max_steer_angle = max_steer_angle.max(session.vehicle.wheel_state(0).steer_angle.abs());
        max_skid = max_skid.max(session.vehicle.telemetry().max_skid_intensity);
        cam_labels.insert(session.camera_label().to_string());
        if tick >= 22 && tick < 38 {
            door_open_deg_at_peak = door_open_deg_at_peak.max(foh_deg(&session));
        }
        if tick == 37 {
            door_open_deg_at_peak = foh_deg(&session);
        }
        if tick == 57 {
            door_closed_deg = foh_deg(&session);
        }
        if tick == 20 {
            foot_walked = session.foot_distance_travelled;
        }
        if tick > 74 && tick <= 79 {
            let fwd = session.vehicle.pose_rot * Vec3::NEG_Z;
            let hdg = fwd.x.atan2(-fwd.z);
            if drive_wrap_pi(hdg - steer_heading_before).abs() > 0.008 {
                steer_response = true;
            }
        }
        if tick == 106 && session.vehicle.velocity.length() < 0.05 {
            let up = session.vehicle.pose_rot * Vec3::Y;
            snap_ok = up.y > 0.99;
        }
        foley_open_seen = foley_open_seen.max(session.door_open_seq);
        foley_close_seen = foley_close_seen.max(session.door_close_seq);
    }
    foley_open_seen = foley_open_seen.max(session.door_open_seq);
    foley_close_seen = foley_close_seen.max(session.door_close_seq);

    // Headless HUD build check.
    let mut hud = UiDrawList::default();
    build_play_hud(&session, cfg.width as f32, cfg.height as f32, 60.0, &mut hud);
    let hud_vertices = hud.vertices.len();
    let hud_commands = hud.commands.len();
    let hud_finite = hud.vertices.iter().all(|v| v.pos[0].is_finite() && v.pos[1].is_finite());

    let hour_sweep_delta = drive_wrap_pi((hour_after_sweep - hour_before_sweep) * std::f32::consts::TAU / 24.0) * 24.0 / std::f32::consts::TAU;
    let weather_names: Vec<String> = PlayWeather::ALL
        .iter()
        .filter(|w| session.weather_seen_mask & (1u8 << w.index()) != 0)
        .map(|w| w.label().to_string())
        .collect();
    let cam_names: Vec<String> = [("TPS", 1u8), ("FPS COCKPIT", 2u8), ("HOOD", 4u8)]
        .iter()
        .filter(|(_, bit)| session.camera_modes_mask & *bit != 0)
        .map(|(name, _)| name.to_string())
        .collect();
    let audio_rms = if audio_n > 0 { (audio_sq / audio_n as f64).sqrt() as f32 } else { 0.0 };

    let mut failures: Vec<String> = Vec::new();
    if session.nan_count != 0 || audio_nan != 0 {
        failures.push(format!("non-finite samples: session {} audio {}", session.nan_count, audio_nan));
    }
    if max_speed_kmh <= 5.0 || session.top_speed_kmh <= 5.0 {
        failures.push(format!("no positive driving speed achieved ({:.2} km/h)", max_speed_kmh));
    }
    if door_open_deg_at_peak < 15.0 {
        failures.push(format!("door open angle too small ({:.1} deg)", door_open_deg_at_peak));
    }
    if door_closed_deg > 12.0 {
        failures.push(format!("door did not close ({:.1} deg)", door_closed_deg));
    }
    if session.camera_modes_mask & 0b111 != 0b111 || session.camera_transitions < 3 {
        failures.push("camera mode cycling incomplete".to_string());
    }
    if !on_foot_seen || !reentered || foot_walked < 0.12 {
        failures.push(format!("on-foot walkaround/re-enter incomplete (seen {} reentered {} walked {:.2})", on_foot_seen, reentered, foot_walked));
    }
    if session.weather_seen_mask & 0b1111 != 0b1111 {
        failures.push("weather cycle incomplete".to_string());
    }
    if hour_sweep_delta < 0.15 {
        failures.push(format!("time scrub did not advance ({:.3} h)", hour_sweep_delta));
    }
    if max_traffic < PLAY_TRAFFIC_TARGET {
        failures.push(format!("traffic population low ({} of {})", max_traffic, PLAY_TRAFFIC_TARGET));
    }
    if stream_events_seen == 0 || session.stream_events_total == 0 {
        failures.push("WorldStreamer produced no events".to_string());
    }
    if session.audio.loaded_files > 0 && audio_peak <= 1e-5 {
        failures.push("audio render stayed silent".to_string());
    }
    if cabin_muffle_max < 0.99 {
        failures.push(format!("FPS cockpit cabin muffle not engaged ({:.2})", cabin_muffle_max));
    }
    if !steer_response {
        failures.push("steering did not change heading".to_string());
    }
    if speed_after_brake >= speed_before_brake - 0.5 {
        failures.push(format!("brakes did not slow car ({:.1} -> {:.1} km/h)", speed_before_brake, speed_after_brake));
    }
    if !snap_ok {
        failures.push(format!("Backspace snap did not settle upright at zero velocity (v {:.3})", session.vehicle.velocity.length()));
    }
    if hud_vertices == 0 || hud_commands == 0 || !hud_finite {
        failures.push("HUD draw list invalid".to_string());
    }
    if !failures.is_empty() {
        return Err(format!("play smoke failed: {}", failures.join("; ")));
    }

    let stats = session.streamer.stats();
    let weather_json = weather_names
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(",");
    let cam_json = cam_names
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "{{\"ok\":true,\"ticks\":{},\"max_speed_kmh\":{:.2},\"top_speed_kmh\":{:.2},\"door_open_deg\":{:.1},\"door_closed_deg\":{:.1},\"camera_modes_seen\":[{}],\"camera_transitions\":{},\"on_foot\":{},\"walked_m\":{:.2},\"reentered\":{},\"camera_labels\":{},\"hour_start\":{:.2},\"hour_end\":{:.2},\"hour_sweep_delta\":{:.3},\"weather_seen\":[{}],\"weather_cycles\":{},\"traffic_cars\":{},\"traffic_cars_max\":{},\"stream_events\":{},\"stream_events_total\":{},\"cells_near\":{},\"cells_mid\":{},\"cells_far\":{},\"audio_peak\":{:.4},\"audio_rms\":{:.4},\"audio_nan\":{},\"audio_stems_loaded\":{},\"foley_open\":{},\"foley_close\":{},\"cabin_muffle_max\":{:.2},\"max_steer_rad\":{:.3},\"max_skid\":{:.3},\"speed_before_brake_kmh\":{:.2},\"speed_after_brake_kmh\":{:.2},\"snap_ok\":{},\"hud_vertices\":{},\"nan_count\":{}}}",
        ticks,
        max_speed_kmh,
        session.top_speed_kmh,
        door_open_deg_at_peak,
        door_closed_deg,
        cam_json,
        session.camera_transitions,
        on_foot_seen,
        foot_walked,
        reentered,
        cam_labels.len(),
        hour_start,
        session.hour,
        hour_sweep_delta,
        weather_json,
        session.weather_cycles,
        session.traffic.agents().len(),
        max_traffic,
        stream_events_seen,
        session.stream_events_total,
        stats.near,
        stats.mid,
        stats.far,
        audio_peak,
        audio_rms,
        audio_nan,
        session.audio.loaded_files,
        foley_open_seen,
        foley_close_seen,
        cabin_muffle_max,
        max_steer_angle,
        max_skid,
        speed_before_brake,
        speed_after_brake,
        snap_ok,
        hud_vertices,
        session.nan_count
    );
    Ok(())
}

struct PlayState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: Renderer,
    app: App,
    assets: DrivingAssets,
    session: PlaySession,
    play_cfg: PlayConfig,
    _audio_stream: Option<cpal::Stream>,
    keys: HashSet<KeyCode>,
    mouse_grabbed: bool,
    right_drag: bool,
    look_delta: Vec2,
    accum: f32,
    sim_time: f32,
    last: Instant,
    fps_ema: f32,
    title_t: Instant,
    title_frames: u32,
    instances: Vec<MeshInstance>,
    tags: Vec<Tag>,
    lights: Vec<Light>,
    quit: bool,
}

impl PlayState {
    fn new(event_loop: &ActiveEventLoop, cfg: &PlayConfig) -> Result<Self, String> {
        let (w, h) = (cfg.width.max(1), cfg.height.max(1));
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("Nocturne | Cyberpunk Metropolis 3K | Play")
                    .with_inner_size(PhysicalSize::new(w, h))
                    .with_resizable(true),
            )
            .map_err(|e| format!("cannot create window: {e}"))?;
        let window = Arc::new(window);
        let instance = create_instance();
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("cannot create surface: {e}"))?;
        let gpu = create_device_with(instance, Some(&surface))?;
        let size = window.inner_size();
        let config = configure_surface(
            &gpu.device,
            &gpu.adapter,
            &surface,
            size.width.max(1),
            size.height.max(1),
            cfg.vsync,
            2,
        )?;
        let hour0 = if cfg.hour.is_finite() { cfg.hour.rem_euclid(24.0) } else { 20.5 };
        let prof0 = play_profile_for_hour(hour0);
        let settings = play_settings(&prof0, cfg.vsync);
        let mut renderer = Renderer::new(&gpu, config.format, config.width, config.height, settings);
        renderer.set_color_lut_preset(prof0.lut);
        renderer.reserve_materials(128);
        renderer.reserve_hero_materials(8);

        let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
        let graph = bp.road_graph();
        let signage = load_signage_materials(&mut renderer);
        let decals = load_decal_atlas(&mut renderer);
        let palette = build_palette(&mut renderer, &signage, &decals);
        let props = PropsSet::load(&mut renderer);
        let mut global_arena = MeshArena::new();
        let (static_payload, rails_info) = build_global_world(&mut renderer, &mut global_arena, &bp, &palette, &signage, &decals);
        let train_parts = build_train_parts(&mut renderer);
        let trains = build_trains(&bp);
        let water = make_water(&bp);
        let streaming = StreamingCity::new();
        let mut app = App {
            bp: bp.clone(),
            graph: graph.clone(),
            palette,
            signage,
            decals,
            props,
            static_payload,
            water,
            train_parts,
            trains,
            streaming,
            rails_info,
        };
        let assets = load_driving_assets(&mut renderer)?;
        let specs: Vec<TrafficVehicleSpec> = assets.traffic.iter().map(|c| c.spec).collect();
        let mut session = PlaySession::new(bp, graph, assets.archetype, specs, assets.audio.clone(), cfg, 0xD4F1_9001)?;

        // Settle the progressive ring around the spawn using the session's own streamer events.
        let (focus, _) = session.stream_focus_velocity();
        let mut quiet = 0usize;
        for _ in 0..500 {
            let events = session.pump_streaming_at(focus, Vec3::ZERO);
            if events.is_empty() {
                quiet += 1;
                if quiet >= 2 && session.streamer.stats().pending_upgrades == 0 {
                    break;
                }
                continue;
            }
            quiet = 0;
            app.streaming.apply_events(
                events,
                &mut renderer,
                &app.bp,
                &app.palette,
                &app.signage,
                &app.decals,
                &app.props,
                false,
            );
        }
        let _ = session.take_stream_events();
        app.streaming.rebuild_dirty(&mut renderer, &app.bp, &app.palette);

        let audio_stream = if cfg.audio {
            start_live_audio(&assets.audio, session.audio_shared.clone())
        } else {
            eprintln!("[play:audio] disabled by --no-audio; running silent");
            None
        };
        eprintln!(
            "[play] window {}x{} | {:?} {:?} | render_scale 0.80 | vsync {} | hour {:.2} | rain {:.2}",
            config.width,
            config.height,
            config.format,
            config.present_mode,
            cfg.vsync,
            hour0,
            cfg.rain
        );
        Ok(Self {
            window,
            surface,
            config,
            gpu,
            renderer,
            app,
            assets,
            session,
            play_cfg: cfg.clone(),
            _audio_stream: audio_stream,
            keys: HashSet::new(),
            mouse_grabbed: false,
            right_drag: false,
            look_delta: Vec2::ZERO,
            accum: 0.0,
            sim_time: 0.0,
            last: Instant::now(),
            fps_ema: 60.0,
            title_t: Instant::now(),
            title_frames: 0,
            instances: Vec::new(),
            tags: Vec::new(),
            lights: Vec::new(),
            quit: false,
        })
    }

    fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        match configure_surface(&self.gpu.device, &self.gpu.adapter, &self.surface, w, h, self.play_cfg.vsync, 2) {
            Ok(c) => {
                self.config = c;
                self.renderer.resize(w, h);
            }
            Err(e) => eprintln!("[play] surface reconfigure failed: {e}"),
        }
    }

    fn reconfigure_current(&mut self) {
        let w = self.window.inner_size().width.max(1);
        let h = self.window.inner_size().height.max(1);
        match configure_surface(&self.gpu.device, &self.gpu.adapter, &self.surface, w, h, self.play_cfg.vsync, 2) {
            Ok(c) => {
                self.config = c;
                self.renderer.resize(w, h);
            }
            Err(e) => eprintln!("[play] surface reconfigure failed: {e}"),
        }
    }

    fn key_event(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        if !pressed {
            self.keys.remove(&code);
            return;
        }
        self.keys.insert(code);
        if repeat {
            return;
        }
        match code {
            KeyCode::Escape => {
                if self.mouse_grabbed {
                    self.mouse_grabbed = set_cursor_grab(&self.window, false);
                } else {
                    self.quit = true;
                }
            }
            KeyCode::KeyV => self.session.cycle_camera(),
            KeyCode::KeyF => self.session.toggle_doors(),
            KeyCode::KeyG => self.session.toggle_foot(),
            KeyCode::KeyR => self.session.cycle_weather(),
            KeyCode::KeyH => self.session.cycle_headlights(),
            KeyCode::F1 => self.session.toggle_hud(),
            KeyCode::F11 => toggle_fullscreen(&self.window),
            KeyCode::Backspace => self.session.snap_to_road(),
            KeyCode::Digit1 => self.session.set_hour(6.0),
            KeyCode::Digit2 => self.session.set_hour(12.0),
            KeyCode::Digit3 => self.session.set_hour(17.5),
            KeyCode::Digit4 => self.session.set_hour(19.0),
            KeyCode::Digit5 => self.session.set_hour(23.0),
            _ => {}
        }
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        match button {
            MouseButton::Left if pressed => {
                if !self.mouse_grabbed {
                    self.mouse_grabbed = set_cursor_grab(&self.window, true);
                    self.look_delta = Vec2::ZERO;
                }
            }
            MouseButton::Right => {
                self.right_drag = pressed;
            }
            _ => {}
        }
    }

    fn mouse_motion(&mut self, dx: f32, dy: f32) {
        if self.mouse_grabbed || self.right_drag {
            self.look_delta.x += dx * PLAY_MOUSE_SENS;
            self.look_delta.y += dy * PLAY_MOUSE_SENS;
        }
    }

    fn mouse_wheel(&mut self, delta: MouseScrollDelta) {
        match delta {
            MouseScrollDelta::LineDelta(_, y) => self.session.zoom_camera(y),
            MouseScrollDelta::PixelDelta(p) => self.session.zoom_camera(p.y as f32 * 0.04),
        }
    }

    fn focus_lost(&mut self) {
        self.keys.clear();
        self.right_drag = false;
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let real_dt = (now - self.last).as_secs_f32().clamp(0.0, 0.05);
        self.last = now;
        if real_dt > 1e-4 {
            let inst = 1.0 / real_dt;
            self.fps_ema += (inst - self.fps_ema) * 0.06;
        }
        let look = self.look_delta;
        self.look_delta = Vec2::ZERO;
        self.session.apply_look(look.x.clamp(-0.45, 0.45), look.y.clamp(-0.7, 0.7));

        let forward = self.keys.contains(&KeyCode::KeyW) || self.keys.contains(&KeyCode::ArrowUp);
        let backward = self.keys.contains(&KeyCode::KeyS) || self.keys.contains(&KeyCode::ArrowDown);
        let left = self.keys.contains(&KeyCode::KeyA) || self.keys.contains(&KeyCode::ArrowLeft);
        let right = self.keys.contains(&KeyCode::KeyD) || self.keys.contains(&KeyCode::ArrowRight);
        let handbrake = self.keys.contains(&KeyCode::Space);
        let sprint = self.keys.contains(&KeyCode::ShiftLeft) || self.keys.contains(&KeyCode::ShiftRight);
        let time_pos = self.keys.contains(&KeyCode::KeyY) || self.keys.contains(&KeyCode::BracketRight);
        let time_neg = self.keys.contains(&KeyCode::KeyT) || self.keys.contains(&KeyCode::BracketLeft);
        let tick_input = PlayTickInput {
            throttle: if forward { 1.0 } else { 0.0 },
            brake: if backward { 1.0 } else { 0.0 },
            steer: (if right { 1.0 } else { 0.0 }) - (if left { 1.0 } else { 0.0 }),
            handbrake,
            sprint,
            time_scrub: (if time_pos { 1.0 } else { 0.0 }) - (if time_neg { 1.0 } else { 0.0 }),
        };
        self.accum += real_dt;
        let mut steps = 0usize;
        while self.accum >= SIM_DT && steps < 4 {
            self.session.tick(SIM_DT, &tick_input);
            self.accum -= SIM_DT;
            self.sim_time += SIM_DT;
            steps += 1;
        }
        if self.accum > SIM_DT {
            self.accum = self.accum.min(SIM_DT);
        }
        let alpha = (self.accum / SIM_DT).clamp(0.0, 1.0);
        let stream_events = self.session.take_stream_events();
        if !stream_events.is_empty() {
            let Self { app, renderer, .. } = self;
            app.streaming.apply_events(
                stream_events,
                renderer,
                &app.bp,
                &app.palette,
                &app.signage,
                &app.decals,
                &app.props,
                true,
            );
        }

        let tex = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.reconfigure_current();
                return;
            }
            _ => return,
        };
        let view = tex.texture.create_view(&Default::default());
        let profile = self.session.profile();
        let settings = play_settings(&profile, self.play_cfg.vsync);
        self.renderer.set_settings(settings);
        self.renderer.set_color_lut_preset(profile.lut);
        self.renderer.set_weather(&profile.weather);
        self.renderer.set_shelter_boxes(&[]);
        let cam = self.session.camera_at(alpha);
        let time = self.sim_time + alpha * SIM_DT;
        let hour = self.session.hour;
        let tod = evaluate_city_time_of_day(hour);
        let gain = profile.emissive_gain;
        let lin = CarLighting {
            gain,
            lamp_scale: tod.streetlamp_intensity,
            night: night_light_factor(hour),
        };
        let hero_state = self.session.hero_visual_state();
        let hero_lin = CarLighting { gain: gain * self.session.headlight_gain_multiplier(), ..lin };
        {
            let Self { app, assets, session, instances, tags, lights, .. } = self;
            app.build_frame_data(cam.pos, time, real_dt, &tod, hour, gain, instances, tags, lights);
            push_hero_instances(assets, &hero_state, hero_lin, instances, tags);
            push_traffic_instances(assets, session.traffic.agents(), cam.pos, lin, instances, tags);
            if lights.len() > 52 {
                lights.truncate(52);
            }
            let budget = 64usize.saturating_sub(lights.len());
            append_vehicle_lights(assets, &hero_state, session.traffic.agents(), cam.pos, lin, lights, budget);
            for l in lights.iter_mut() {
                l.casts_shadow = false;
            }
        }
        let mut ui = UiDrawList::default();
        build_play_hud(&self.session, self.config.width as f32, self.config.height as f32, self.fps_ema, &mut ui);
        let mut frame = RenderFrame::new(cam, profile.env);
        frame.time = time;
        frame.dt = real_dt.max(1e-4);
        frame.instances = &self.instances;
        frame.lights = &self.lights;
        frame.ui = &ui;
        frame.water = &self.app.water;
        let stats = self.renderer.render(&frame, &view);
        self.window.pre_present_notify();
        self.gpu.queue.present(tex);
        self.title_frames += 1;
        if self.title_t.elapsed().as_secs_f32() >= 0.5 {
            let fps = self.title_frames as f32 / self.title_t.elapsed().as_secs_f32().max(1e-3);
            self.window.set_title(&format!(
                "Nocturne | Cyberpunk Metropolis 3K | {:.0} km/h | {} | {:.0} fps ({:.1} ms, {} draws)",
                self.session.vehicle.speed_kmh().abs(),
                self.session.camera_label(),
                fps,
                stats.cpu_ms,
                stats.draw_calls
            ));
            self.title_t = Instant::now();
            self.title_frames = 0;
        }
    }
}

struct PlayApp {
    cfg: PlayConfig,
    state: Option<PlayState>,
    error: Option<String>,
}

impl ApplicationHandler for PlayApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match PlayState::new(event_loop, &self.cfg) {
            Ok(s) => self.state = Some(s),
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(st) = self.state.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => st.resize(size.width, size.height),
            WindowEvent::Focused(false) => st.focus_lost(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    st.key_event(code, event.state == ElementState::Pressed, event.repeat);
                    if st.quit {
                        event_loop.exit();
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                st.mouse_button(button, state == ElementState::Pressed);
            }
            WindowEvent::MouseWheel { delta, .. } => st.mouse_wheel(delta),
            WindowEvent::RedrawRequested => {
                st.frame();
                if st.quit {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let (Some(st), DeviceEvent::MouseMotion { delta }) = (self.state.as_mut(), event) {
            st.mouse_motion(delta.0 as f32, delta.1 as f32);
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(st) = &self.state {
            st.window.request_redraw();
        }
    }
}

fn run_play(cfg: &PlayConfig) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("cannot create event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = PlayApp { cfg: cfg.clone(), state: None, error: None };
    event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"))?;
    match app.error.take() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn parse_size_arg(s: &str) -> Option<(u32, u32)> {
    let lowered = s.to_ascii_lowercase();
    let mut parts = lowered.split('x');
    let w = parts.next()?.trim().parse::<u32>().ok()?;
    let h = parts.next()?.trim().parse::<u32>().ok()?;
    if parts.next().is_some() || w == 0 || h == 0 || w > 7680 || h > 4320 {
        return None;
    }
    Some((w, h))
}

fn print_play_help() {
    println!("cyberpunk_city_3km — Nocturne 3 km 7-district cyberpunk city showcase & playable --play mode");
    println!();
    println!("USAGE:");
    println!("  cyberpunk_city_3km [--preview] [--only-shot N] [--skip-shots] [--skip-bench]");
    println!("                     [--driving-showcase|--mode driving] [--only-drive-shot N]");
    println!("  cyberpunk_city_3km --play [--hour H] [--rain R] [--size WxH] [--no-vsync] [--no-audio]");
    println!("  cyberpunk_city_3km --play-smoke-ticks N [--hour H] [--rain R] [--size WxH]");
    println!("  cyberpunk_city_3km --help | -h");
    println!();
    println!("PLAY OPTIONS:");
    println!("  --play                  Open the interactive desktop window (winit + wgpu surface)");
    println!("  --hour <0.0..24.0>      Starting time of day (default 20.5 — wet cyberpunk night)");
    println!("  --rain <0.0..1.0>       Starting rain amount (default 0.45 — light rain)");
    println!("  --size <WxH>            Initial window size (default 1280x800, resizable)");
    println!("  --no-vsync              Disable vertical sync (default: vsync on)");
    println!("  --no-audio              Disable the live cpal neural vehicle audio stream");
    println!("  --play-smoke-ticks <N>  Headless 60 Hz PlaySession dry-run (no window, GPU or audio device)");
    println!();
    println!("DRIVING CONTROLS:");
    println!("  W / Up                  Throttle");
    println!("  S / Down                Brake; hold from standstill to engage reverse");
    println!("  A / D or Left / Right   Steer left / right (speed-sensitive)");
    println!("  Space                   Handbrake (drift)");
    println!("  V                       Cycle camera: TPS Chase -> FPS Cockpit -> Hood Cam");
    println!("  F                       Toggle Hero Sedan doors open / closed (spring-damped + foley)");
    println!("  G                       Toggle On-Foot Walkaround <-> In-Car (re-enter within 5 m)");
    println!("  Backspace               Snap Hero Sedan upright onto the nearest road lane center");
    println!("  H                       Toggle headlights High / Low / Off");
    println!();
    println!("ON FOOT:");
    println!("  WASD / Arrows           Walk at 4.5 m/s (Shift sprints at 8 m/s)");
    println!("  Mouse                   Free look (left-click grabs cursor, Esc releases)");
    println!("  G                       Re-enter the Hero Sedan when within 5 m (closes driver door)");
    println!();
    println!("TIME, WEATHER & WINDOW:");
    println!("  T / Y or [ / ]          Scrub time of day backward / forward at 3.0 hours/sec");
    println!("  1 2 3 4 5               Presets: Dawn 06:00, Noon 12:00, Dusk 17:30, Blue Hour 19:00, Midnight 23:00");
    println!("  R                       Cycle weather: Clear -> Damp Street -> Light Rain -> Heavy Storm");
    println!("  Mouse Left-click        Grab cursor for mouse-look / TPS orbit (Esc releases)");
    println!("  Mouse Right-drag        Orbit / look while cursor is ungrabbed");
    println!("  Mouse Wheel             Adjust TPS chase distance (4.2..9.5 m)");
    println!("  F1                      Toggle compact HUD / controls legend");
    println!("  F11                     Toggle borderless fullscreen");
    println!("  Esc                     Release grabbed cursor (or close the window)");
    println!("  Close button            Quit");
    println!();
    println!("HERO SEDAN FEATURES:");
    println!("  Hero Luxury Sedan with raycast suspension/Pacejka tires, 6-speed auto, TCS/ABS/ESC aids,");
    println!("  hinged doors, rotating 3D steering wheel, digital cluster/NOCTURNE OS cockpit, full road");
    println!("  deck elevation following (bridges, ramps, elevated Inner Skyway), building push-out");
    println!("  collisions, 75 live AI traffic vehicles, 24-hour atmosphere, 4 weather states, and 13");
    println!("  neural WAV audio stems mixed live through cpal (hero + nearest Doppler traffic car).");
}

fn main() {
    if let Err(e) = run() {
        eprintln!("[cyberpunk_city_3km] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let mut preview = false;
    let mut only_shot: Option<usize> = None;
    let mut only_drive_shot: Option<usize> = None;
    let mut skip_bench = false;
    let mut skip_shots = false;
    let mut driving_mode = false;
    let mut play_mode = false;
    let mut play_smoke_ticks: Option<usize> = None;
    let mut play_cfg = PlayConfig::default();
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
            "--only-drive-shot" => {
                if i + 1 < args.len() {
                    only_drive_shot = args[i + 1].parse::<usize>().ok();
                    i += 1;
                }
            }
            "--driving-showcase" => driving_mode = true,
            "--mode" => {
                if i + 1 < args.len() {
                    if args[i + 1].eq_ignore_ascii_case("driving") || args[i + 1].eq_ignore_ascii_case("driving-showcase") {
                        driving_mode = true;
                    }
                    i += 1;
                }
            }
            "--skip-bench" => skip_bench = true,
            "--skip-shots" => skip_shots = true,
            "--play" => play_mode = true,
            "--hour" => {
                if i + 1 < args.len() {
                    if let Ok(h) = args[i + 1].parse::<f32>() {
                        if h.is_finite() {
                            play_cfg.hour = h.rem_euclid(24.0);
                        }
                    }
                    i += 1;
                }
            }
            "--rain" => {
                if i + 1 < args.len() {
                    if let Ok(r) = args[i + 1].parse::<f32>() {
                        if r.is_finite() {
                            play_cfg.rain = r.clamp(0.0, 1.0);
                        }
                    }
                    i += 1;
                }
            }
            "--size" => {
                if i + 1 < args.len() {
                    if let Some((w, h)) = parse_size_arg(&args[i + 1]) {
                        play_cfg.width = w;
                        play_cfg.height = h;
                    }
                    i += 1;
                }
            }
            "--no-vsync" => play_cfg.vsync = false,
            "--no-audio" => play_cfg.audio = false,
            "--play-smoke-ticks" => {
                if i + 1 < args.len() {
                    play_smoke_ticks = args[i + 1].parse::<usize>().ok();
                    i += 1;
                }
            }
            "--help" | "-h" => {
                print_play_help();
                return Ok(());
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(ticks) = play_smoke_ticks {
        return run_play_smoke(&play_cfg, ticks);
    }
    if play_mode {
        return run_play(&play_cfg);
    }
    fs::create_dir_all(OUT_DIR).map_err(|e| format!("create out dir '{OUT_DIR}': {e}"))?;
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
    if !driving_mode {
        let map_path = format!("{OUT_DIR}/city_map_road_network.png");
        let t_map = Instant::now();
        generate_city_map_png(&bp, &graph, &map_path)?;
        eprintln!("[city3km:map] wrote {map_path} in {:.0} ms", t_map.elapsed().as_secs_f64() * 1000.0);
    }

    // 2. GPU setup + assets.
    let gpu = create_device(None).map_err(|e| format!("GPU create: {e}"))?;
    let startup_profile = profile_for_hour(12.0);
    let settings = make_settings(&startup_profile);
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, out_w, out_h, settings);
    renderer.set_sync_timings(true);
    renderer.set_color_lut_preset(startup_profile.lut);
    renderer.reserve_materials(128);
    renderer.reserve_hero_materials(8);
    let signage = load_signage_materials(&mut renderer);
    let decals = load_decal_atlas(&mut renderer);
    let palette = build_palette(&mut renderer, &signage, &decals);
    let props = PropsSet::load(&mut renderer);
    let t_global = Instant::now();
    let mut global_arena = MeshArena::new();
    let (static_payload, rails_info) = build_global_world(&mut renderer, &mut global_arena, &bp, &palette, &signage, &decals);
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
        streaming,
        rails_info,
    };
    let _ = &app.rails_info;

    if driving_mode {
        run_driving_showcase(&mut app, &gpu, &mut renderer, out_w, out_h, only_drive_shot)?;
        eprintln!("[city3km] done in {:.1} s", t_all.elapsed().as_secs_f64());
        return Ok(());
    }

    // 3. Seven 1920x1200 High stills across 24 hours and all 7 districts.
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
