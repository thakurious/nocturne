//! Deterministic PNG writing, named camera views and quick image statistics for headless self-checks.

use glam::Vec3;
use nocturne_render::Camera;
use std::path::Path;

/// A named camera view: an explicit eye/target pair, vertical field of view in degrees and a short note on
/// what the view is meant to show. Generic over worlds; games supply their own view tables as data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NamedView {
    pub name: &'static str,
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_deg: f32,
    pub about: &'static str,
}

impl NamedView {
    /// Build the render camera for this view, with a 5 cm near plane and infinite reverse-Z far plane.
    pub fn camera(&self) -> Camera {
        Camera::look_at(self.eye, self.target, self.fov_deg.to_radians())
    }
}

/// Write tightly packed RGBA8 pixels to a PNG file, creating parent directories when needed.
/// Fails instead of writing a truncated or mis-sized image when the buffer length does not match
/// `width * height * 4`.
pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(format!("write_png: invalid image size {width}x{height}"));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| format!("write_png: image size {width}x{height} overflows"))?;
    if rgba.len() != expected {
        return Err(format!(
            "write_png: buffer length {} does not match {width}x{height}x4 = {expected}",
            rgba.len()
        ));
    }
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        }
    }
    let file = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(rgba))
        .map_err(|e| format!("png encode {}: {e}", path.display()))
}

/// Summary statistics of an RGBA8 image, useful for agent self-checks (black frame, contrast, exposure).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageStats {
    pub mean_luma: f32,
    pub min_luma: u8,
    pub max_luma: u8,
    pub non_black_fraction: f32,
}

/// Compute luma statistics with Rec.709 weights over tightly packed RGBA8 pixels.
/// An empty or truncated trailing-pixel buffer returns all zeros rather than panicking.
pub fn image_stats(rgba: &[u8]) -> ImageStats {
    let mut pixels: u64 = 0;
    let mut sum_luma: f64 = 0.0;
    let mut min_luma: u8 = 255;
    let mut max_luma: u8 = 0;
    let mut non_black: u64 = 0;
    for px in rgba.chunks_exact(4) {
        let luma = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
        let luma_u8 = luma.round().clamp(0.0, 255.0) as u8;
        sum_luma += luma as f64;
        min_luma = min_luma.min(luma_u8);
        max_luma = max_luma.max(luma_u8);
        if luma_u8 > 0 {
            non_black += 1;
        }
        pixels += 1;
    }
    if pixels == 0 {
        return ImageStats::default();
    }
    ImageStats {
        mean_luma: (sum_luma / pixels as f64) as f32,
        min_luma,
        max_luma,
        non_black_fraction: non_black as f32 / pixels as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_magic_ok(bytes: &[u8]) -> bool {
        bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10])
    }

    #[test]
    fn named_view_camera_matches_eye_target_fov() {
        let view = NamedView {
            name: "over",
            eye: Vec3::new(1.0, 2.0, 3.0),
            target: Vec3::new(4.0, 5.0, 6.0),
            fov_deg: 70.0,
            about: "test view",
        };
        let cam = view.camera();
        assert_eq!(cam.pos, view.eye);
        assert!((cam.fov_y - 70f32.to_radians()).abs() < 1e-6);
        let fwd = cam.forward();
        let want = (view.target - view.eye).normalize();
        assert!((fwd - want).length() < 1e-4, "forward {fwd:?} want {want:?}");
    }

    #[test]
    fn write_png_roundtrip_magic_dimensions_and_pixels() {
        let w = 3u32;
        let h = 2u32;
        let rgba: Vec<u8> = (0..(w * h * 4) as u8).map(|i| i.wrapping_mul(7).wrapping_add(3)).collect();
        let path = std::env::temp_dir().join(format!("nocturne_app_roundtrip_{}.png", std::process::id()));
        let _ = std::fs::remove_file(&path);
        write_png(&path, w, h, &rgba).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(png_magic_ok(&bytes), "missing PNG magic: {bytes:?}");
        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let mut reader = decoder.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (w, h));
        assert_eq!(reader.info().color_type, png::ColorType::Rgba);
        assert_eq!(reader.info().bit_depth, png::BitDepth::Eight);
        let mut out = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        assert_eq!(info.buffer_size(), rgba.len());
        assert_eq!(&out[..info.buffer_size()], rgba.as_slice());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn write_png_rejects_mismatched_buffer_length() {
        let path = std::env::temp_dir().join(format!("nocturne_app_mismatch_{}.png", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let err = write_png(&path, 2, 2, &[0u8; 12]).unwrap_err();
        assert!(err.contains("does not match"), "{err}");
        assert!(!path.exists(), "must not create a file for a bad buffer");
        let err = write_png(&path, 0, 2, &[]).unwrap_err();
        assert!(err.contains("invalid image size"), "{err}");
    }

    #[test]
    fn write_png_creates_parent_directories() {
        let dir = std::env::temp_dir()
            .join(format!("nocturne_app_parent_{}", std::process::id()))
            .join("nested");
        let path = dir.join("view.png");
        let _ = std::fs::remove_file(&path);
        write_png(&path, 1, 1, &[255, 0, 0, 255]).unwrap();
        assert!(path.exists());
        let bytes = std::fs::read(&path).unwrap();
        assert!(png_magic_ok(&bytes));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_stats_all_black() {
        let rgba = vec![0u8; 4 * 16];
        let s = image_stats(&rgba);
        assert_eq!(s.mean_luma, 0.0);
        assert_eq!(s.min_luma, 0);
        assert_eq!(s.max_luma, 0);
        assert_eq!(s.non_black_fraction, 0.0);
    }

    #[test]
    fn image_stats_mid_grey() {
        let rgba: Vec<u8> = std::iter::repeat([128u8, 128, 128, 255]).take(25).flatten().collect();
        let s = image_stats(&rgba);
        assert!((s.mean_luma - 128.0).abs() < 0.05, "mean {}", s.mean_luma);
        assert_eq!(s.min_luma, 128);
        assert_eq!(s.max_luma, 128);
        assert_eq!(s.non_black_fraction, 1.0);
    }

    #[test]
    fn image_stats_gradient() {
        let mut rgba = Vec::new();
        for i in 0..=10u8 {
            rgba.extend_from_slice(&[i.wrapping_mul(25), i.wrapping_mul(25), i.wrapping_mul(25), 255]);
        }
        let s = image_stats(&rgba);
        assert!(s.min_luma == 0, "min {}", s.min_luma);
        assert!(s.max_luma >= 250, "max {}", s.max_luma);
        assert!(s.mean_luma > 50.0 && s.mean_luma < 200.0, "mean {}", s.mean_luma);
        assert_eq!(s.non_black_fraction, 10.0 / 11.0);
    }

    #[test]
    fn image_stats_empty_is_safe() {
        let s = image_stats(&[]);
        assert_eq!(s, ImageStats::default());
        let s = image_stats(&[10, 20, 30]);
        assert_eq!(s, ImageStats::default());
    }
}
