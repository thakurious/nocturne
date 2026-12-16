//! `probe-image`: decode a PNG and report objective luminance/RGB statistics plus exact pixel values.
//!
//! Pixel coordinates are PNG row-major with `(0, 0)` at the top-left. `srgb` values are byte/255,
//! `linear` values are the sRGB-decoded channel values (IEC 61966-2-1), and luma uses Rec.709
//! weights (0.2126, 0.7152, 0.0722). Linear luminance drives the dark (<0.02) and bright (>0.95)
//! ratios and the primary min/mean/max/p50/p95 statistics; sRGB luma statistics are reported too.

use std::path::Path;

use png::{BitDepth, ColorType, Transformations};

use crate::envelope::ErrorInfo;
use nocturne_world::json_f64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LumaStats {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
}

fn not_found(path: &Path, err: impl std::fmt::Display) -> ErrorInfo {
    ErrorInfo::new(
        "file_not_found",
        format!("cannot read image \"{}\": {err}", path.display()),
        "a readable PNG file path",
        "check the path exists and is readable",
    )
}

/// Decode a PNG file into tightly packed RGBA8 (handles 8/16-bit grey, RGB, RGBA and indexed).
pub fn decode_png(path: &Path) -> Result<ImageData, ErrorInfo> {
    let bytes = std::fs::read(path).map_err(|e| not_found(path, e))?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| {
        ErrorInfo::new(
            "invalid_png",
            format!("invalid PNG header in \"{}\": {e}", path.display()),
            "a valid PNG image",
            "verify the file is a real PNG (starts with the PNG signature)",
        )
    })?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let frame = reader.next_frame(&mut buf).map_err(|e| {
        ErrorInfo::new(
            "invalid_png",
            format!("cannot decode PNG frame in \"{}\": {e}", path.display()),
            "a valid 8-bit or 16-bit PNG image",
            "re-save the image with a standard PNG encoder",
        )
    })?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    if width == 0 || height == 0 {
        return Err(ErrorInfo::new(
            "invalid_png",
            "PNG has zero width or height",
            "a PNG with width >= 1 and height >= 1",
            "re-export the image at a non-zero size",
        ));
    }
    let channels = match frame.color_type {
        ColorType::Grayscale => 1u32,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        ColorType::Indexed => {
            return Err(ErrorInfo::new(
                "invalid_png",
                "indexed PNG unexpectedly survived EXPAND",
                "grayscale, RGB or RGBA PNG output",
                "convert the image to RGB/RGBA before probing",
            ));
        }
    };
    if frame.bit_depth != BitDepth::Eight {
        return Err(ErrorInfo::new(
            "invalid_png",
            format!("expected 8-bit output after decode, got {:?}", frame.bit_depth),
            "8-bit or 16-bit PNG with standard channels",
            "re-save as 8-bit PNG",
        ));
    }
    let need = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(channels as usize))
        .ok_or_else(|| {
            ErrorInfo::new(
                "invalid_png",
                "PNG dimensions overflow addressable pixel count",
                "a reasonably sized image",
                "downscale the image before probing",
            )
        })?;
    let src = &buf[..frame.buffer_size()];
    if src.len() < need {
        return Err(ErrorInfo::new(
            "invalid_png",
            format!("PNG buffer is short: {} bytes < {need} expected", src.len()),
            "complete decoded pixel data",
            "the file may be truncated; re-export it",
        ));
    }
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for px in src[..need].chunks_exact(channels as usize) {
        match channels {
            1 => pixels.extend_from_slice(&[px[0], px[0], px[0], 255]),
            2 => pixels.extend_from_slice(&[px[0], px[0], px[0], px[1]]),
            3 => pixels.extend_from_slice(&[px[0], px[1], px[2], 255]),
            4 => pixels.extend_from_slice(px),
            _ => unreachable!(),
        }
    }
    Ok(ImageData { width, height, pixels })
}

/// Parse `--pixels x1,y1;x2,y2` (also tolerates whitespace around entries).
pub fn parse_pixel_spec(spec: &str) -> Result<Vec<(u32, u32)>, ErrorInfo> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for part in trimmed.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((xs, ys)) = part.split_once(',') else {
            return Err(ErrorInfo::new(
                "invalid_pixels",
                format!("pixel entry \"{part}\" is not in x,y form"),
                "semicolon-separated x,y pairs such as 640,400;100,100",
                "use unsigned integers for x and y, separated by a comma",
            ));
        };
        let x = parse_coord(xs.trim(), part)?;
        let y = parse_coord(ys.trim(), part)?;
        out.push((x, y));
    }
    Ok(out)
}

fn parse_coord(text: &str, entry: &str) -> Result<u32, ErrorInfo> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ErrorInfo::new(
            "invalid_pixels",
            format!("pixel entry \"{entry}\" has a non-integer coordinate"),
            "unsigned integer pixel coordinates",
            "coordinates are non-negative integers in pixels, origin top-left",
        ));
    }
    text.parse::<u32>().map_err(|_| {
        ErrorInfo::new(
            "invalid_pixels",
            format!("pixel entry \"{entry}\" coordinate is out of range"),
            "unsigned 32-bit integer coordinates",
            "use the image's pixel coordinates",
        )
    })
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luma(r: f64, g: f64, b: f64) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (p / 100.0) * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        let t = idx - lo as f64;
        sorted[lo] * (1.0 - t) + sorted[hi] * t
    }
}

fn stats_of(sorted: &[f64], mean: f64) -> LumaStats {
    LumaStats {
        min: sorted.first().copied().unwrap_or(0.0),
        max: sorted.last().copied().unwrap_or(0.0),
        mean,
        p50: percentile(sorted, 50.0),
        p95: percentile(sorted, 95.0),
    }
}

fn stats_json(s: &LumaStats) -> String {
    format!(
        "{{\"mean\":{},\"min\":{},\"max\":{},\"p50\":{},\"p95\":{}}}",
        json_f64(s.mean),
        json_f64(s.min),
        json_f64(s.max),
        json_f64(s.p50),
        json_f64(s.p95)
    )
}

fn pixel_value_json(img: &ImageData, x: u32, y: u32) -> String {
    let i = ((y as usize) * (img.width as usize) + (x as usize)) * 4;
    let r8 = img.pixels[i];
    let g8 = img.pixels[i + 1];
    let b8 = img.pixels[i + 2];
    let a8 = img.pixels[i + 3];
    let sr = r8 as f64 / 255.0;
    let sg = g8 as f64 / 255.0;
    let sb = b8 as f64 / 255.0;
    let lr = srgb_to_linear(sr);
    let lg = srgb_to_linear(sg);
    let lb = srgb_to_linear(sb);
    format!(
        "{{\"x\":{x},\"y\":{y},\"rgb8\":[{r8},{g8},{b8},{a8}],\"srgb\":[{},{},{}],\"linear\":[{},{},{}],\"srgb_luma\":{},\"linear_luma\":{}}}",
        json_f64(sr),
        json_f64(sg),
        json_f64(sb),
        json_f64(lr),
        json_f64(lg),
        json_f64(lb),
        json_f64(luma(sr, sg, sb)),
        json_f64(luma(lr, lg, lb))
    )
}

/// Decode `path` and build the compact JSON value object for `probe-image`.
pub fn probe_image(path: &Path, pixels: &[(u32, u32)]) -> Result<String, ErrorInfo> {
    let img = decode_png(path)?;
    if img.pixels.len() != img.width as usize * img.height as usize * 4 {
        return Err(ErrorInfo::new(
            "invalid_png",
            "decoded RGBA buffer length does not match dimensions",
            "tightly packed RGBA8 pixels",
            "re-export the PNG",
        ));
    }
    for &(x, y) in pixels {
        if x >= img.width || y >= img.height {
            return Err(ErrorInfo::new(
                "pixel_out_of_bounds",
                format!(
                    "requested pixel ({x}, {y}) is outside {}x{} image",
                    img.width, img.height
                ),
                format!("0 <= x < {}, 0 <= y < {}", img.width, img.height),
                "pixel coordinates originate at the top-left and must be in bounds",
            ));
        }
    }

    let count = img.width as usize * img.height as usize;
    let mut srgb_lumas = Vec::with_capacity(count);
    let mut linear_lumas = Vec::with_capacity(count);
    let mut sum_srgb = [0.0f64; 3];
    let mut sum_linear = [0.0f64; 3];
    let mut sum_srgb_luma = 0.0f64;
    let mut sum_linear_luma = 0.0f64;
    let mut dark = 0usize;
    let mut bright = 0usize;

    for px in img.pixels.chunks_exact(4) {
        let sr = px[0] as f64 / 255.0;
        let sg = px[1] as f64 / 255.0;
        let sb = px[2] as f64 / 255.0;
        let lr = srgb_to_linear(sr);
        let lg = srgb_to_linear(sg);
        let lb = srgb_to_linear(sb);
        let ys = luma(sr, sg, sb);
        let yl = luma(lr, lg, lb);
        srgb_lumas.push(ys);
        linear_lumas.push(yl);
        sum_srgb[0] += sr;
        sum_srgb[1] += sg;
        sum_srgb[2] += sb;
        sum_linear[0] += lr;
        sum_linear[1] += lg;
        sum_linear[2] += lb;
        sum_srgb_luma += ys;
        sum_linear_luma += yl;
        if yl < 0.02 {
            dark += 1;
        }
        if yl > 0.95 {
            bright += 1;
        }
    }

    let inv = if count == 0 { 0.0 } else { 1.0 / count as f64 };
    srgb_lumas.sort_by(|a, b| a.total_cmp(b));
    linear_lumas.sort_by(|a, b| a.total_cmp(b));
    let srgb_stats = stats_of(&srgb_lumas, sum_srgb_luma * inv);
    let linear_stats = stats_of(&linear_lumas, sum_linear_luma * inv);

    let mut out = String::from("{\"width\":");
    out.push_str(&img.width.to_string());
    out.push_str(",\"height\":");
    out.push_str(&img.height.to_string());
    out.push_str(",\"pixel_count\":");
    out.push_str(&count.to_string());
    out.push_str(",\"linear_luma\":");
    out.push_str(&stats_json(&linear_stats));
    out.push_str(",\"srgb_luma\":");
    out.push_str(&stats_json(&srgb_stats));
    out.push_str(",\"mean_rgb\":[");
    out.push_str(&json_f64(sum_srgb[0] * inv));
    out.push(',');
    out.push_str(&json_f64(sum_srgb[1] * inv));
    out.push(',');
    out.push_str(&json_f64(sum_srgb[2] * inv));
    out.push_str("],\"mean_rgb_linear\":[");
    out.push_str(&json_f64(sum_linear[0] * inv));
    out.push(',');
    out.push_str(&json_f64(sum_linear[1] * inv));
    out.push(',');
    out.push_str(&json_f64(sum_linear[2] * inv));
    out.push_str("],\"dark_fraction\":");
    out.push_str(&json_f64(dark as f64 * inv));
    out.push_str(",\"bright_fraction\":");
    out.push_str(&json_f64(bright as f64 * inv));
    out.push_str(",\"dark_threshold\":0.02,\"bright_threshold\":0.95,\"requested_pixels\":[");
    for (i, &(x, y)) in pixels.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&pixel_value_json(&img, x, y));
    }
    out.push_str("]}");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_world::parse_json;
    use std::path::PathBuf;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nocturne_cli_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir.join(name)
    }

    fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
        let file = std::fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(rgba).unwrap();
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1.0e-6, "{a} != {b}");
    }

    #[test]
    fn probe_synthetic_png_exact_pixel_and_stats() {
        let path = temp_path("synthetic_probe.png");
        // 2x2: black, white, pure red, mid grey.
        let rgba = [
            0, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 255, 128, 128, 128, 255,
        ];
        write_png(&path, 2, 2, &rgba);
        let json = probe_image(&path, &[(0, 0), (1, 0), (0, 1), (1, 1)]).unwrap();
        let v = parse_json(&json).unwrap();
        assert_eq!(v.get("width").unwrap().as_f64(), Some(2.0));
        assert_eq!(v.get("height").unwrap().as_f64(), Some(2.0));
        assert_eq!(v.get("pixel_count").unwrap().as_f64(), Some(4.0));

        let req = v.get("requested_pixels").unwrap().as_array().unwrap();
        assert_eq!(req.len(), 4);
        let black = &req[0];
        assert_eq!(black.get("rgb8").unwrap().as_array().unwrap()[0].as_f64(), Some(0.0));
        close(black.get("srgb_luma").unwrap().as_f64().unwrap(), 0.0);
        close(black.get("linear_luma").unwrap().as_f64().unwrap(), 0.0);

        let white = &req[1];
        close(white.get("srgb_luma").unwrap().as_f64().unwrap(), 1.0);
        close(white.get("linear_luma").unwrap().as_f64().unwrap(), 1.0);
        let linear = white.get("linear").unwrap().as_array().unwrap();
        close(linear[0].as_f64().unwrap(), 1.0);

        let red = &req[2];
        close(red.get("srgb").unwrap().as_array().unwrap()[0].as_f64().unwrap(), 1.0);
        close(red.get("srgb_luma").unwrap().as_f64().unwrap(), 0.2126);
        close(red.get("linear_luma").unwrap().as_f64().unwrap(), 0.2126);

        let grey = &req[3];
        let expected_srgb = 128.0 / 255.0;
        let expected_linear = srgb_to_linear(expected_srgb);
        close(grey.get("linear").unwrap().as_array().unwrap()[0].as_f64().unwrap(), expected_linear);
        close(grey.get("srgb_luma").unwrap().as_f64().unwrap(), expected_srgb);
        close(grey.get("linear_luma").unwrap().as_f64().unwrap(), expected_linear);

        // mean RGB across the four pixels in sRGB domain.
        let mean_rgb = v.get("mean_rgb").unwrap().as_array().unwrap();
        close(mean_rgb[0].as_f64().unwrap(), (0.0 + 1.0 + 1.0 + expected_srgb) / 4.0);
        close(mean_rgb[2].as_f64().unwrap(), (0.0 + 1.0 + 0.0 + expected_srgb) / 4.0);
        // One dark pixel (black) and one bright pixel (white).
        close(v.get("dark_fraction").unwrap().as_f64().unwrap(), 0.25);
        close(v.get("bright_fraction").unwrap().as_f64().unwrap(), 0.25);
        // linear mean luma
        let expected_mean = (0.0 + 1.0 + 0.2126 + expected_linear) / 4.0;
        close(v.get("linear_luma").unwrap().get("mean").unwrap().as_f64().unwrap(), expected_mean);
        close(v.get("linear_luma").unwrap().get("min").unwrap().as_f64().unwrap(), 0.0);
        close(v.get("linear_luma").unwrap().get("max").unwrap().as_f64().unwrap(), 1.0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn probe_out_of_bounds_pixel_error() {
        let path = temp_path("oob.png");
        write_png(&path, 2, 2, &[255u8; 16]);
        let err = probe_image(&path, &[(2, 0)]).unwrap_err();
        assert_eq!(err.code, "pixel_out_of_bounds");
        assert!(err.expected.contains("0 <= x < 2"));
        assert!(err.hint.contains("top-left"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn probe_missing_and_invalid_files_structured_errors() {
        let missing = temp_path("does_not_exist_nocturne.png");
        let err = decode_png(&missing).unwrap_err();
        assert_eq!(err.code, "file_not_found");
        assert!(!err.hint.is_empty());

        let bad = temp_path("not_a_png.png");
        std::fs::write(&bad, b"not a png").unwrap();
        let err = decode_png(&bad).unwrap_err();
        assert_eq!(err.code, "invalid_png");
        let _ = std::fs::remove_file(&bad);
    }

    #[test]
    fn parse_pixel_spec_accepts_lists_and_rejects_bad_entries() {
        assert_eq!(parse_pixel_spec("").unwrap(), Vec::<(u32, u32)>::new());
        assert_eq!(parse_pixel_spec("640,400;100,100").unwrap(), vec![(640, 400), (100, 100)]);
        assert_eq!(parse_pixel_spec(" 1,2 ; 3,4 ").unwrap(), vec![(1, 2), (3, 4)]);
        assert_eq!(parse_pixel_spec("1").unwrap_err().code, "invalid_pixels");
        assert_eq!(parse_pixel_spec("-1,2").unwrap_err().code, "invalid_pixels");
        assert_eq!(parse_pixel_spec("1,2.5").unwrap_err().code, "invalid_pixels");
    }
}
