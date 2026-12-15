//! nocturne_samples: small runnable programs that prove the engine documentation. Specification: docs/wave4/W4-docs.md.
//!
//! Every module holds one sample's logic so `tests/samples.rs` can run the non-GPU samples without spawning
//! processes; the files in `examples/` are thin entry points that print one JSON line and exit non-zero on error.

pub mod audio_offline;
pub mod foliage_world;
pub mod gen_level;
pub mod load_model;
pub mod mini_game;
pub mod nav_path;
pub mod physics_drop;
pub mod props_review; // W4-W6
pub mod render_scene;
pub mod terrain_stream;

/// Escape a string for a JSON double-quoted value.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Write tightly packed RGBA8 pixels as a PNG, creating parent directories.
pub fn write_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<usize, String> {
    if rgba.len() != (width as usize) * (height as usize) * 4 {
        return Err(format!("pixel buffer {} bytes does not match {}x{} RGBA8", rgba.len(), width, height));
    }
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
    }
    let file = std::fs::File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let bytes = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(bytes, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| format!("png header: {e}"))?;
    writer.write_image_data(rgba).map_err(|e| format!("png data: {e}"))?;
    writer.finish().map_err(|e| format!("png finish: {e}"))?;
    Ok(std::fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0))
}

/// Mean luminance (0..255, sRGB bytes treated linearly) of an RGBA8 image, for a non-black sanity check.
pub fn mean_luma(rgba: &[u8]) -> f32 {
    if rgba.len() < 3 {
        return 0.0;
    }
    let n = rgba.len() / 4;
    let mut sum = 0.0f64;
    for px in rgba.chunks_exact(4) {
        sum += 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
    }
    (sum / n.max(1) as f64) as f32
}
