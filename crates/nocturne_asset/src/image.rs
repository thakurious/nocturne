//! PNG decoding into `TextureData`, and texture resampling.
//!
//! `png` 0.18 does the container and filter work. Everything around it (channel
//! expansion to RGBA8, sRGB vs linear, resizing) is ours, because the engine's
//! material layout is specific: albedo is sRGB RGBA8, normals are linear with +Y
//! up, ORM packs occlusion / roughness / metallic / height.
//!
//! Resampling is sRGB-correct for albedo (decode, filter, re-encode) and
//! renormalises normal maps after filtering, so a downscaled normal stays a unit
//! vector instead of averaging towards flat.

use nocturne_core::{TextureData, TextureKind};
use png::{BitDepth, ColorType, Transformations};

use crate::error::AssetError;

/// Decode a PNG file. `srgb` selects the texture kind; it does not touch the bytes
/// (PNG colour is already sRGB for albedo, and linear data is stored the same way).
pub fn load_png_file(path: &std::path::Path, srgb: bool) -> Result<TextureData, AssetError> {
    let bytes = std::fs::read(path).map_err(|e| AssetError::Io(format!("{}: {e}", path.display())))?;
    let mut tex = decode_png(&bytes).map_err(|e| AssetError::Format(format!("{}: {e}", path.display())))?;
    tex.kind = if srgb { TextureKind::Srgb } else { TextureKind::Linear };
    Ok(tex)
}

/// Decode PNG bytes to RGBA8. Handles 8-bit and 16-bit grey, grey+alpha, RGB, RGBA
/// and indexed colour. 16-bit channels are reduced to 8 by keeping the high byte.
pub fn decode_png(bytes: &[u8]) -> Result<TextureData, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("png header: {e}"))?;
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let frame = reader.next_frame(&mut buf).map_err(|e| format!("png frame: {e}"))?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    if width == 0 || height == 0 {
        return Err("png has zero dimension".into());
    }
    let channels = match frame.color_type {
        ColorType::Grayscale => 1,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        ColorType::Indexed => return Err("indexed png survived EXPAND".into()),
    };
    if frame.bit_depth != BitDepth::Eight {
        return Err(format!("expected 8-bit output, got {:?}", frame.bit_depth));
    }
    let src = &buf[..frame.buffer_size()];
    let need = (width as usize) * (height as usize) * channels;
    if src.len() < need {
        return Err(format!("png buffer short: {} < {need}", src.len()));
    }
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for px in src[..need].chunks_exact(channels) {
        match channels {
            1 => pixels.extend_from_slice(&[px[0], px[0], px[0], 255]),
            2 => pixels.extend_from_slice(&[px[0], px[0], px[0], px[1]]),
            3 => pixels.extend_from_slice(&[px[0], px[1], px[2], 255]),
            4 => pixels.extend_from_slice(px),
            _ => unreachable!(),
        }
    }
    Ok(TextureData { width, height, kind: TextureKind::Linear, pixels })
}

/// Box-filter down, bilinear up. Albedo is filtered in linear light and written
/// back sRGB; normal maps are renormalised after the filter so the result stays a
/// unit tangent-space normal (+Y up). Other linear textures are filtered as-is.
pub fn resize_texture(src: &TextureData, width: u32, height: u32) -> TextureData {
    resize_impl(src, width, height, None)
}

/// Resize a linear data map (ORM, packed ARM, roughness/AO/metallic) without the
/// normal-map renormalisation heuristic, which would corrupt packed channel data.
pub(crate) fn resize_texture_plain(src: &TextureData, width: u32, height: u32) -> TextureData {
    resize_impl(src, width, height, Some(false))
}

/// Resize a tangent-space normal map, always renormalising each filtered sample.
pub(crate) fn resize_texture_normal(src: &TextureData, width: u32, height: u32) -> TextureData {
    resize_impl(src, width, height, Some(true))
}

fn resize_impl(
    src: &TextureData,
    width: u32,
    height: u32,
    force_normal: Option<bool>,
) -> TextureData {
    if width == 0 || height == 0 || src.width == 0 || src.height == 0 {
        return TextureData::new(width, height, src.kind);
    }
    if width == src.width && height == src.height {
        return src.clone();
    }
    let down = width <= src.width && height <= src.height;
    let mut out = TextureData::new(width, height, src.kind);
    let normal = force_normal.unwrap_or_else(|| is_normal(src));
    for y in 0..height {
        for x in 0..width {
            let rgba = if down {
                box_sample(src, x, y, width, height, normal)
            } else {
                bilinear_sample(src, x, y, width, height, normal)
            };
            out.put(x, y, rgba);
        }
    }
    out
}

fn is_normal(t: &TextureData) -> bool {
    t.kind == TextureKind::Linear && looks_like_normal(t)
}

/// A normal map's texels cluster near (128, 128, 255). Used so resizing a normal
/// map renormalises, while resizing an ORM map does not.
fn looks_like_normal(t: &TextureData) -> bool {
    if t.pixels.len() < 4 {
        return false;
    }
    let step = (t.pixels.len() / 4 / 64).max(1) * 4;
    let mut n = 0u32;
    let mut blue = 0u32;
    let mut i = 0;
    while i + 3 < t.pixels.len() && n < 64 {
        if t.pixels[i + 2] > 128 {
            blue += 1;
        }
        n += 1;
        i += step;
    }
    n > 0 && blue * 4 >= n * 3
}

fn sample_linear(t: &TextureData, x: u32, y: u32) -> [f32; 4] {
    let p = t.get(x.min(t.width - 1), y.min(t.height - 1));
    if t.kind == TextureKind::Srgb {
        [srgb_to_linear(p[0]), srgb_to_linear(p[1]), srgb_to_linear(p[2]), p[3] as f32 / 255.0]
    } else {
        [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]
    }
}

fn encode(t: &TextureData, c: [f32; 4]) -> [u8; 4] {
    if t.kind == TextureKind::Srgb {
        [linear_to_srgb(c[0]), linear_to_srgb(c[1]), linear_to_srgb(c[2]), (c[3] * 255.0).round().clamp(0.0, 255.0) as u8]
    } else {
        [
            c[0].round().clamp(0.0, 255.0) as u8,
            c[1].round().clamp(0.0, 255.0) as u8,
            c[2].round().clamp(0.0, 255.0) as u8,
            c[3].round().clamp(0.0, 255.0) as u8,
        ]
    }
}

fn box_sample(src: &TextureData, x: u32, y: u32, dw: u32, dh: u32, normal: bool) -> [u8; 4] {
    let x0 = (x as u64 * src.width as u64 / dw as u64) as u32;
    let x1 = ((x as u64 + 1) * src.width as u64).div_ceil(dw as u64) as u32;
    let y0 = (y as u64 * src.height as u64 / dh as u64) as u32;
    let y1 = ((y as u64 + 1) * src.height as u64).div_ceil(dh as u64) as u32;
    let mut acc = [0.0f32; 4];
    let mut count = 0.0f32;
    for yy in y0..y1.max(y0 + 1) {
        for xx in x0..x1.max(x0 + 1) {
            let s = sample_linear(src, xx, yy);
            for k in 0..4 {
                acc[k] += s[k];
            }
            count += 1.0;
        }
    }
    for k in &mut acc {
        *k /= count;
    }
    encode(src, finish(acc, normal))
}

fn bilinear_sample(src: &TextureData, x: u32, y: u32, dw: u32, dh: u32, normal: bool) -> [u8; 4] {
    let fx = (x as f32 + 0.5) * src.width as f32 / dw as f32 - 0.5;
    let fy = (y as f32 + 0.5) * src.height as f32 / dh as f32 - 0.5;
    let x0 = fx.floor().max(0.0) as u32;
    let y0 = fy.floor().max(0.0) as u32;
    let tx = (fx - x0 as f32).clamp(0.0, 1.0);
    let ty = (fy - y0 as f32).clamp(0.0, 1.0);
    let s00 = sample_linear(src, x0, y0);
    let s10 = sample_linear(src, x0 + 1, y0);
    let s01 = sample_linear(src, x0, y0 + 1);
    let s11 = sample_linear(src, x0 + 1, y0 + 1);
    let mut acc = [0.0f32; 4];
    for k in 0..4 {
        let a = s00[k] * (1.0 - tx) + s10[k] * tx;
        let b = s01[k] * (1.0 - tx) + s11[k] * tx;
        acc[k] = a * (1.0 - ty) + b * ty;
    }
    encode(src, finish(acc, normal))
}

/// Normal maps are stored as n * 0.5 + 0.5. Renormalise in that space.
fn finish(mut c: [f32; 4], normal: bool) -> [f32; 4] {
    if normal {
        let n = glam::Vec3::new(c[0] / 127.5 - 1.0, c[1] / 127.5 - 1.0, c[2] / 127.5 - 1.0);
        let n = n.normalize_or(glam::Vec3::Z);
        c[0] = (n.x * 0.5 + 0.5) * 255.0;
        c[1] = (n.y * 0.5 + 0.5) * 255.0;
        c[2] = (n.z * 0.5 + 0.5) * 255.0;
    }
    c
}

fn srgb_to_linear(b: u8) -> f32 {
    let u = b as f32 / 255.0;
    if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let u = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (u * 255.0).round() as u8
}

/// Pack engine ORM from separate channels. Height defaults to 128 (the mean surface).
pub fn pack_orm(occlusion: &[u8], roughness: &[u8], metallic: &[u8], width: u32, height: u32) -> TextureData {
    let n = (width * height) as usize;
    let mut pixels = vec![0u8; n * 4];
    for i in 0..n {
        pixels[i * 4] = *occlusion.get(i).unwrap_or(&255);
        pixels[i * 4 + 1] = *roughness.get(i).unwrap_or(&255);
        pixels[i * 4 + 2] = *metallic.get(i).unwrap_or(&0);
        pixels[i * 4 + 3] = 128;
    }
    TextureData { width, height, kind: TextureKind::Linear, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_png(w: u32, h: u32, color: ColorType, bit: BitDepth, pixel: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(bit);
        let mut wri = enc.write_header().unwrap();
        let mut data = Vec::new();
        for _ in 0..(w * h) {
            data.extend_from_slice(pixel);
        }
        wri.write_image_data(&data).unwrap();
        drop(wri);
        out
    }

    #[test]
    fn decodes_channel_layouts() {
        let grey = decode_png(&solid_png(2, 2, ColorType::Grayscale, BitDepth::Eight, &[90])).unwrap();
        assert_eq!(grey.get(0, 0), [90, 90, 90, 255]);
        let ga = decode_png(&solid_png(1, 1, ColorType::GrayscaleAlpha, BitDepth::Eight, &[10, 20])).unwrap();
        assert_eq!(ga.get(0, 0), [10, 10, 10, 20]);
        let rgb = decode_png(&solid_png(1, 1, ColorType::Rgb, BitDepth::Eight, &[1, 2, 3])).unwrap();
        assert_eq!(rgb.get(0, 0), [1, 2, 3, 255]);
        let rgba = decode_png(&solid_png(3, 1, ColorType::Rgba, BitDepth::Eight, &[4, 5, 6, 7])).unwrap();
        assert_eq!((rgba.width, rgba.height), (3, 1));
        assert_eq!(rgba.get(2, 0), [4, 5, 6, 7]);
    }

    #[test]
    fn decodes_16_bit() {
        let png = solid_png(1, 1, ColorType::Rgb, BitDepth::Sixteen, &[0xAB, 0x00, 0x10, 0xFF, 0x00, 0x20]);
        let t = decode_png(&png).unwrap();
        // High byte kept.
        assert_eq!(t.get(0, 0), [0xAB, 0x10, 0x00, 255]);
    }

    #[test]
    fn resize_down_and_up() {
        let mut src = TextureData::solid(4, 2, TextureKind::Linear, [0, 0, 0, 255]);
        src.put(3, 0, [255, 0, 0, 255]);
        let small = resize_texture(&src, 2, 1);
        assert_eq!((small.width, small.height), (2, 1));
        // Left half is black, right half averages the red texel in.
        assert_eq!(small.get(0, 0)[0], 0);
        assert!(small.get(1, 0)[0] > 0, "right texel should pick up the red");
        let big = resize_texture(&src, 8, 4);
        assert_eq!((big.width, big.height), (8, 4));
        assert_eq!(big.kind, TextureKind::Linear);
    }

    #[test]
    fn resize_is_identity() {
        let src = TextureData::solid(2, 2, TextureKind::Srgb, [10, 20, 30, 40]);
        let same = resize_texture(&src, 2, 2);
        assert_eq!(same.pixels, src.pixels);
    }

    #[test]
    fn srgb_roundtrip() {
        for b in [0u8, 1, 16, 127, 200, 255] {
            let back = linear_to_srgb(srgb_to_linear(b));
            assert!((back as i32 - b as i32).abs() <= 1, "{b} -> {back}");
        }
    }

    #[test]
    fn normal_resize_stays_unit() {
        // A map of identical tilted normals. After downscaling it must still decode to a unit vector.
        let n = glam::Vec3::new(0.3, -0.4, 0.866025).normalize();
        let px = [((n.x * 0.5 + 0.5) * 255.0) as u8, ((n.y * 0.5 + 0.5) * 255.0) as u8, ((n.z * 0.5 + 0.5) * 255.0) as u8, 255];
        let src = TextureData::solid(4, 4, TextureKind::Linear, px);
        assert!(looks_like_normal(&src));
        let small = resize_texture(&src, 2, 2);
        let p = small.get(0, 0);
        let v = glam::Vec3::new(p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0, p[2] as f32 / 127.5 - 1.0);
        assert!((v.length() - 1.0).abs() < 0.02, "renormalised length {}, {:?}", v.length(), p);
    }
}
