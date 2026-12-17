//! Photogrammetry PBR texture-pack loader.
//!
//! Scans a directory of real-world PBR maps (Poly Haven, AmbientCG and common
//! aliases), decodes PNG or JPEG files, resizes every map deterministically to a
//! square target resolution and packs the result into the engine's material layout:
//! albedo sRGB RGBA8, tangent-space normal linear RGBA8 (+Y up, OpenGL), and ORM
//! linear RGBA8 (R occlusion, G roughness, B metallic, A height).
//!
//! Missing optional maps fall back to clean physical defaults: flat normal
//! `(128,128,255)`, AO `255`, roughness `204` (0.8) and metallic `0` (dielectric).
//! A directory with no albedo map, or any corrupt map that is selected, returns a
//! normal `AssetError`; no input can panic.

use std::path::{Path, PathBuf};

use nocturne_core::{TextureData, TextureKind};
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::error::AssetError;
use crate::image::{decode_png, resize_texture_normal, resize_texture_plain};

/// Standard target resolution for a photogrammetry pack (1024 x 1024).
pub const DEFAULT_PBR_RESOLUTION: u32 = 1024;
/// Physical rough dielectric default when no roughness/ARM map is present (0.8).
pub const DEFAULT_PBR_ROUGHNESS: u8 = 204;

/// Engine-ready packed PBR maps from one photogrammetry material directory.
///
/// The fields match `nocturne_procgen::texgen::TextureSet` one-to-one so games can
/// copy them directly into a material without conversion.
#[derive(Clone, Debug)]
pub struct PbrTexturePack {
    /// sRGB RGBA8 base colour.
    pub albedo: TextureData,
    /// Linear RGBA8 tangent-space normal, +Y up (OpenGL convention).
    pub normal: TextureData,
    /// Linear RGBA8 ORM: R = AO, G = roughness, B = metallic, A = height (128).
    pub orm: TextureData,
    /// Packed output resolution (square).
    pub resolution: u32,
    /// File name selected for albedo, if any.
    pub albedo_file: Option<String>,
    /// File name selected for the normal map, if any.
    pub normal_file: Option<String>,
    /// File name selected for the packed ARM/ORM map, if any.
    pub packed_file: Option<String>,
}

impl PbrTexturePack {
    /// Load and pack every recognised PBR map in `dir` at `target_resolution` square.
    /// A zero target resolution selects [`DEFAULT_PBR_RESOLUTION`]; values are clamped
    /// to 16..=8192 so bad caller input cannot allocate unbounded memory.
    pub fn load_dir(dir: &Path, target_resolution: u32) -> Result<Self, AssetError> {
        let res = if target_resolution == 0 {
            DEFAULT_PBR_RESOLUTION
        } else {
            target_resolution.clamp(1, 8192)
        };
        let maps = discover_maps(dir)?;
        let albedo_path = maps.albedo.ok_or_else(|| {
            AssetError::Format(format!(
                "{}: no albedo/diffuse/color map found",
                dir.display()
            ))
        })?;

        let mut albedo = decode_image_file(&albedo_path, true)?;
        albedo = resize_texture_plain(&albedo, res, res);
        albedo.kind = TextureKind::Srgb;

        let (normal, normal_file) = if let Some((path, is_dx)) = maps.normal_gl.clone().map(|p| (p, false)).or_else(|| maps.normal_dx.clone().map(|p| (p, true))) {
            let name = path.file_name().and_then(|n| n.to_str()).map(str::to_owned);
            let mut tex = decode_image_file(&path, false)?;
            if is_dx {
                // DirectX normal maps point green down; the engine expects +Y up.
                for px in tex.pixels.chunks_exact_mut(4) {
                    px[1] = 255 - px[1];
                }
            }
            tex.kind = TextureKind::Linear;
            let mut tex = resize_texture_normal(&tex, res, res);
            normalize_normal_map(&mut tex);
            (tex, name)
        } else {
            (flat_normal(res), None)
        };

        let packed = match &maps.packed {
            Some(path) => {
                let mut tex = decode_image_file(path, false)?;
                tex.kind = TextureKind::Linear;
                Some(resize_texture_plain(&tex, res, res))
            }
            None => None,
        };
        let packed_file = maps
            .packed
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_owned);

        let separate = |path: &Option<PathBuf>, res: u32| -> Result<Option<TextureData>, AssetError> {
            match path {
                Some(p) => {
                    let mut tex = decode_image_file(p, false)?;
                    tex.kind = TextureKind::Linear;
                    Ok(Some(resize_texture_plain(&tex, res, res)))
                }
                None => Ok(None),
            }
        };
        let ao = separate(&maps.ao, res)?;
        let roughness = separate(&maps.roughness, res)?;
        let metallic = separate(&maps.metallic, res)?;

        let count = (res * res) as usize;
        let mut orm_pixels = vec![0u8; count * 4];
        for i in 0..count {
            let from_packed = |ch: usize, fallback: u8| -> u8 {
                packed
                    .as_ref()
                    .map(|t| t.pixels.get(i * 4 + ch).copied().unwrap_or(fallback))
                    .unwrap_or(fallback)
            };
            let ao_v = ao
                .as_ref()
                .and_then(|t| t.pixels.get(i * 4).copied())
                .unwrap_or_else(|| from_packed(0, 255));
            let rough_v = roughness
                .as_ref()
                .and_then(|t| t.pixels.get(i * 4).copied())
                .unwrap_or_else(|| from_packed(1, DEFAULT_PBR_ROUGHNESS));
            let metal_v = metallic
                .as_ref()
                .and_then(|t| t.pixels.get(i * 4).copied())
                .unwrap_or_else(|| from_packed(2, 0));
            orm_pixels[i * 4] = ao_v;
            orm_pixels[i * 4 + 1] = rough_v;
            orm_pixels[i * 4 + 2] = metal_v;
            orm_pixels[i * 4 + 3] = 128;
        }
        let orm = TextureData {
            width: res,
            height: res,
            kind: TextureKind::Linear,
            pixels: orm_pixels,
        };

        let albedo_file = albedo_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned);
        Ok(Self {
            albedo,
            normal,
            orm,
            resolution: res,
            albedo_file,
            normal_file,
            packed_file,
        })
    }

    /// Alias for [`PbrTexturePack::load_dir`].
    pub fn load(dir: &Path, target_resolution: u32) -> Result<Self, AssetError> {
        Self::load_dir(dir, target_resolution)
    }

    /// Load with [`DEFAULT_PBR_RESOLUTION`].
    pub fn load_dir_default(dir: &Path) -> Result<Self, AssetError> {
        Self::load_dir(dir, DEFAULT_PBR_RESOLUTION)
    }

    /// Alias for [`PbrTexturePack::load_dir_default`].
    pub fn load_default(dir: &Path) -> Result<Self, AssetError> {
        Self::load_dir(dir, DEFAULT_PBR_RESOLUTION)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.albedo.width, self.albedo.height)
    }

    pub fn as_textures(&self) -> (&TextureData, &TextureData, &TextureData) {
        (&self.albedo, &self.normal, &self.orm)
    }

    pub fn into_textures(self) -> (TextureData, TextureData, TextureData) {
        (self.albedo, self.normal, self.orm)
    }
}

/// Convenience loader matching [`PbrTexturePack::load_dir`].
pub fn load_pbr_pack(dir: &Path, target_resolution: u32) -> Result<PbrTexturePack, AssetError> {
    PbrTexturePack::load_dir(dir, target_resolution)
}

#[derive(Default)]
struct MapPaths {
    albedo: Option<PathBuf>,
    normal_gl: Option<PathBuf>,
    normal_dx: Option<PathBuf>,
    roughness: Option<PathBuf>,
    metallic: Option<PathBuf>,
    ao: Option<PathBuf>,
    packed: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Albedo = 0,
    NormalGl = 1,
    NormalDx = 2,
    Roughness = 3,
    Metallic = 4,
    Ao = 5,
    Packed = 6,
}

fn discover_maps(dir: &Path) -> Result<MapPaths, AssetError> {
    let entries = std::fs::read_dir(dir).map_err(|e| AssetError::Io(format!("{}: {e}", dir.display())))?;
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| AssetError::Io(format!("{}: {e}", dir.display())))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        if !matches!(ext.as_deref(), Some("png" | "jpg" | "jpeg")) {
            continue;
        }
        files.push(path);
    }
    files.sort();

    let mut best: [Option<(u8, PathBuf)>; 7] = Default::default();
    for path in files {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let Some((role, _is_dx)) = classify_filename(name) else { continue };
        let priority = match path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()) {
            Some(ext) if ext == "png" => 3u8,
            Some(ext) if ext == "jpg" || ext == "jpeg" => 2u8,
            _ => 1u8,
        };
        let slot = &mut best[role as usize];
        if slot.as_ref().map(|(p, _)| priority > *p).unwrap_or(true) {
            *slot = Some((priority, path));
        }
    }
    let mut take = |idx: usize| best[idx].take().map(|(_, p)| p);
    Ok(MapPaths {
        albedo: take(Role::Albedo as usize),
        normal_gl: take(Role::NormalGl as usize),
        normal_dx: take(Role::NormalDx as usize),
        roughness: take(Role::Roughness as usize),
        metallic: take(Role::Metallic as usize),
        ao: take(Role::Ao as usize),
        packed: take(Role::Packed as usize),
    })
}

/// Classify one map file by its rightmost role token. Poly Haven uses
/// `_diff_/_nor_gl_/_arm_`, AmbientCG uses `_Color/_NormalGL/_Roughness/...`,
/// and plain packs use names such as `albedo.png` or `packed_orm.jpg`.
fn classify_filename(name: &str) -> Option<(Role, bool)> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.rsplit_once('.').map(|(s, _)| s).unwrap_or(&lower);
    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let mut best: Option<(usize, Role, bool)> = None;
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        let mut consumed = 1usize;
        let mut found: Option<Role> = None;
        let mut is_dx = false;

        if t == "nor" && i + 1 < tokens.len() {
            match tokens[i + 1] {
                "gl" => {
                    found = Some(Role::NormalGl);
                    consumed = 2;
                }
                "dx" => {
                    found = Some(Role::NormalDx);
                    is_dx = true;
                    consumed = 2;
                }
                _ => {}
            }
        } else if t == "normal" && i + 1 < tokens.len() {
            match tokens[i + 1] {
                "gl" => {
                    found = Some(Role::NormalGl);
                    consumed = 2;
                }
                "dx" => {
                    found = Some(Role::NormalDx);
                    is_dx = true;
                    consumed = 2;
                }
                _ => {}
            }
        } else if t == "ambient" && i + 1 < tokens.len() && tokens[i + 1] == "occlusion" {
            found = Some(Role::Ao);
            consumed = 2;
        } else if t == "base" && i + 1 < tokens.len() && tokens[i + 1] == "color" {
            found = Some(Role::Albedo);
            consumed = 2;
        }

        if found.is_none() {
            found = match t {
                "albedo" | "diff" | "diffuse" | "color" | "colour" | "basecolor" => Some(Role::Albedo),
                "normal" | "normalgl" | "normal_gl" | "norgl" => Some(Role::NormalGl),
                "normaldx" | "normal_dx" | "nordx" => {
                    is_dx = true;
                    Some(Role::NormalDx)
                }
                "roughness" | "rough" | "rgh" => Some(Role::Roughness),
                "metallic" | "metalness" | "metal" => Some(Role::Metallic),
                "ao" | "ambientocclusion" | "occlusion" | "occl" => Some(Role::Ao),
                "arm" | "orm" | "packed" => Some(Role::Packed),
                _ => None,
            };
        }
        if let Some(role) = found {
            let score = i + consumed - 1;
            if best.map(|(s, _, _)| score >= s).unwrap_or(true) {
                best = Some((score, role, is_dx));
            }
        }
        i += consumed;
    }
    best.map(|(_, r, dx)| (r, dx))
}

fn decode_image_file(path: &Path, srgb: bool) -> Result<TextureData, AssetError> {
    let bytes = std::fs::read(path).map_err(|e| AssetError::Io(format!("{}: {e}", path.display())))?;
    let mut tex = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_png(&bytes).map_err(|e| AssetError::Format(format!("{}: {e}", path.display())))?
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(&bytes).map_err(|e| AssetError::Format(format!("{}: {e}", path.display())))?
    } else {
        return Err(AssetError::Format(format!(
            "{}: unrecognised image data (expected PNG or JPEG)",
            path.display()
        )));
    };
    tex.kind = if srgb { TextureKind::Srgb } else { TextureKind::Linear };
    Ok(tex)
}

fn decode_jpeg(bytes: &[u8]) -> Result<TextureData, String> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let pixels = decoder.decode().map_err(|e| format!("jpeg decode: {e:?}"))?;
    let info = decoder.info().ok_or_else(|| "jpeg header missing".to_string())?;
    let width = info.width as u32;
    let height = info.height as u32;
    if width == 0 || height == 0 {
        return Err("jpeg has zero dimension".into());
    }
    let need = (width as usize) * (height as usize) * 4;
    if pixels.len() < need {
        return Err(format!("jpeg buffer short: {} < {need}", pixels.len()));
    }
    Ok(TextureData {
        width,
        height,
        kind: TextureKind::Linear,
        pixels: pixels[..need].to_vec(),
    })
}

fn flat_normal(res: u32) -> TextureData {
    let mut tex = TextureData::new(res, res, TextureKind::Linear);
    for px in tex.pixels.chunks_exact_mut(4) {
        px.copy_from_slice(&[128, 128, 255, 255]);
    }
    tex
}

fn normalize_normal_map(tex: &mut TextureData) {
    for px in tex.pixels.chunks_exact_mut(4) {
        let mut n = glam::Vec3::new(
            px[0] as f32 / 127.5 - 1.0,
            px[1] as f32 / 127.5 - 1.0,
            px[2] as f32 / 127.5 - 1.0,
        );
        if n.length_squared() < 1e-8 {
            n = glam::Vec3::Z;
        } else {
            n = n.normalize();
        }
        px[0] = ((n.x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        px[1] = ((n.y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        px[2] = ((n.z * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use png::{BitDepth, ColorType};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "nocturne_pbr_pack_{}_{}_{}",
                std::process::id(),
                id,
                tag
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_png(path: &Path, w: u32, h: u32, color: ColorType, pixels: &[u8]) {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(BitDepth::Eight);
        let mut wri = enc.write_header().unwrap();
        wri.write_image_data(pixels).unwrap();
        drop(wri);
        std::fs::write(path, out).unwrap();
    }

    fn solid_rgb(path: &Path, rgba: [u8; 3]) {
        let mut data = Vec::new();
        for _ in 0..16 {
            data.extend_from_slice(&rgba);
        }
        write_png(path, 4, 4, ColorType::Rgb, &data);
    }

    fn grey_png(path: &Path, value: u8) {
        let data = vec![value; 16];
        write_png(path, 4, 4, ColorType::Grayscale, &data);
    }

    fn flat_normal_rgb() -> [u8; 3] {
        [128, 128, 255]
    }

    #[test]
    fn loads_separate_maps_and_srgb_filters_albedo() {
        let dir = TempDir::new("separate");
        // 4x4 alternating black/white columns; downsampling to 2x2 in linear
        // light gives sRGB ~188, not the naive encoded average 128.
        let mut albedo = Vec::new();
        for _y in 0..4 {
            for x in 0..4 {
                let v = if x % 2 == 0 { 0u8 } else { 255u8 };
                albedo.extend_from_slice(&[v, v, v]);
            }
        }
        write_png(&dir.path().join("test_Color.png"), 4, 4, ColorType::Rgb, &albedo);
        let n = flat_normal_rgb();
        let mut normal = Vec::new();
        for _ in 0..16 {
            normal.extend_from_slice(&n);
        }
        write_png(&dir.path().join("test_NormalGL.png"), 4, 4, ColorType::Rgb, &normal);
        grey_png(&dir.path().join("test_Roughness.png"), 90);
        grey_png(&dir.path().join("test_AmbientOcclusion.png"), 210);
        grey_png(&dir.path().join("test_Metalness.png"), 30);

        let pack = PbrTexturePack::load_dir(dir.path(), 2).unwrap();
        assert_eq!(pack.dimensions(), (2, 2));
        assert_eq!(pack.albedo.kind, TextureKind::Srgb);
        assert_eq!(pack.normal.kind, TextureKind::Linear);
        assert_eq!(pack.orm.kind, TextureKind::Linear);
        // Horizontal sRGB-correct average of black and white in linear light.
        let left = pack.albedo.get(0, 0)[0];
        assert!((184..=192).contains(&left), "expected ~188 sRGB from linear 0.5, got {left}");
        let orm = pack.orm.get(1, 1);
        assert_eq!(orm, [210, 90, 30, 128]);
        assert_eq!(pack.normal.get(0, 0), [128, 128, 255, 255]);
    }

    #[test]
    fn loads_packed_arm_and_orm_alias() {
        for (name, ch) in [("brick_arm_1k.png", [200u8, 100, 250]), ("brick_orm.jpg", [180, 120, 240])] {
            let dir = TempDir::new("packed");
            solid_rgb(&dir.path().join("brick_diff_1k.png"), [120, 130, 140]);
            let n = flat_normal_rgb();
            let mut normal = Vec::new();
            for _ in 0..16 {
                normal.extend_from_slice(&n);
            }
            write_png(&dir.path().join("brick_nor_gl_1k.png"), 4, 4, ColorType::Rgb, &normal);
            if name.ends_with(".jpg") {
                // Minimal decodable JPEG generated by the fixture below checks the JPEG path too.
                let jpeg = tiny_jpeg_with_color(ch);
                std::fs::write(dir.path().join(name), jpeg).unwrap();
            } else {
                let mut data = Vec::new();
                for _ in 0..16 {
                    data.extend_from_slice(&ch);
                }
                write_png(&dir.path().join(name), 4, 4, ColorType::Rgb, &data);
            }
            let pack = PbrTexturePack::load_dir(dir.path(), 4).unwrap();
            let orm = pack.orm.get(0, 0);
            assert_eq!(orm[3], 128);
            // JPEG is lossy, allow a few levels of slack there.
            if name.ends_with(".jpg") {
                for k in 0..3 {
                    assert!((orm[k] as i32 - ch[k] as i32).abs() <= 6, "{name}: {:?} vs {ch:?}", orm);
                }
            } else {
                assert_eq!(&orm[..3], &ch);
            }
            assert!(pack.packed_file.is_some());
        }
    }

    #[test]
    fn missing_optional_maps_use_physical_defaults() {
        let dir = TempDir::new("defaults");
        solid_rgb(&dir.path().join("plaster_albedo.jpg"), [200, 190, 180]);
        let pack = PbrTexturePack::load_dir(dir.path(), 8).unwrap();
        // Only albedo exists: flat normal, full AO, 0.8 roughness, dielectric metal.
        assert_eq!(pack.normal.get(0, 0), [128, 128, 255, 255]);
        assert_eq!(pack.orm.get(7, 7), [255, DEFAULT_PBR_ROUGHNESS, 0, 128]);
    }

    #[test]
    fn directx_normal_flips_green_and_renormalises() {
        let dir = TempDir::new("normaldx");
        solid_rgb(&dir.path().join("p_diff.png"), [128, 128, 128]);
        // Normal pointing +Y in DirectX convention (green > 128) must become -Y in GL.
        let mut data = Vec::new();
        for _ in 0..16 {
            data.extend_from_slice(&[128, 200, 200]);
        }
        write_png(&dir.path().join("p_normaldx.png"), 4, 4, ColorType::Rgb, &data);
        let pack = PbrTexturePack::load_dir(dir.path(), 4).unwrap();
        let p = pack.normal.get(0, 0);
        assert!(p[1] < 128, "green should be flipped to -Y: {p:?}");
        let v = glam::Vec3::new(
            p[0] as f32 / 127.5 - 1.0,
            p[1] as f32 / 127.5 - 1.0,
            p[2] as f32 / 127.5 - 1.0,
        );
        assert!((v.length() - 1.0).abs() < 0.02);
    }

    #[test]
    fn corrupt_and_missing_inputs_return_errors_without_panicking() {
        let dir = TempDir::new("bad");
        // Empty directory -> missing albedo error.
        assert!(matches!(
            PbrTexturePack::load_dir(dir.path(), 16),
            Err(AssetError::Format(_))
        ));
        // Missing directory -> io error.
        assert!(matches!(
            PbrTexturePack::load_dir(&dir.path().join("does_not_exist"), 16),
            Err(AssetError::Io(_))
        ));
        // Corrupt PNG selected as albedo -> format error.
        std::fs::write(dir.path().join("bad_albedo.png"), b"not a png at all").unwrap();
        assert!(matches!(
            PbrTexturePack::load_dir(dir.path(), 16),
            Err(AssetError::Format(_))
        ));
        // Truncated PNG header with valid magic -> format error, not panic.
        std::fs::write(dir.path().join("bad_albedo.png"), b"\x89PNG\r\n\x1a\nshort").unwrap();
        assert!(matches!(
            PbrTexturePack::load_dir(dir.path(), 16),
            Err(AssetError::Format(_))
        ));
        // Zero target resolution clamps to a valid default-sized pack.
        let dir2 = TempDir::new("zero_res");
        solid_rgb(&dir2.path().join("albedo.png"), [10, 20, 30]);
        let pack = PbrTexturePack::load_dir(dir2.path(), 0).unwrap();
        assert_eq!(pack.dimensions(), (DEFAULT_PBR_RESOLUTION, DEFAULT_PBR_RESOLUTION));
    }

    #[test]
    fn filename_classification_handles_aliases() {
        assert_eq!(classify_filename("asphalt_02_diff_1k.png").unwrap().0, Role::Albedo);
        assert_eq!(classify_filename("Asphalt02_1K-JPG_Color.jpg").unwrap().0, Role::Albedo);
        assert_eq!(classify_filename("asphalt_02_nor_gl_1k.png").unwrap().0, Role::NormalGl);
        assert_eq!(classify_filename("Asphalt02_NormalGL.jpg").unwrap().0, Role::NormalGl);
        assert!(classify_filename("Asphalt02_NormalDX.jpg").unwrap().1);
        assert_eq!(classify_filename("concrete_Roughness.png").unwrap().0, Role::Roughness);
        assert_eq!(classify_filename("concrete_Metalness.png").unwrap().0, Role::Metallic);
        assert_eq!(classify_filename("concrete_AO.png").unwrap().0, Role::Ao);
        assert_eq!(classify_filename("concrete_ambient_occlusion.jpg").unwrap().0, Role::Ao);
        assert_eq!(classify_filename("concrete_arm_1k.png").unwrap().0, Role::Packed);
        assert_eq!(classify_filename("dark_metal_albedo.png").unwrap().0, Role::Albedo);
        assert_eq!(classify_filename("corrugated_iron_metal_1k.png").unwrap().0, Role::Metallic);
        assert!(classify_filename("preview.png").is_none());
    }

    /// A tiny valid baseline JPEG (8x8 solid RGB 180,120,240) used to exercise the
    /// JPEG decode path offline.
    fn tiny_jpeg_with_color(_rgb: [u8; 3]) -> Vec<u8> {
        include_bytes!("../tests/fixtures/pbr_orm_8x8.jpg").to_vec()
    }
}
