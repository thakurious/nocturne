//! Reusable render-settings and common CLI parsers shared by every Nocturne game and tool.

use nocturne_render::{DebugView, Level, QualityPreset, RenderSettings, Tonemapper, Upscaler};

/// Parse a `WIDTHxHEIGHT` size string (for example `1280x800`). Accepts lowercase or uppercase `x`,
/// rejects zero and sizes above 8192 in either dimension.
pub fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(|| format!("bad --size '{s}', expected WxH"))?;
    let (w, h): (u32, u32) = (
        w.trim().parse().map_err(|_| format!("bad width in '{s}'"))?,
        h.trim().parse().map_err(|_| format!("bad height in '{s}'"))?,
    );
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err(format!("size '{s}' out of range"));
    }
    Ok((w, h))
}

/// Parse a quality preset name: `low`, `medium`, `high` or `ultra`.
pub fn parse_preset(s: &str) -> Result<QualityPreset, String> {
    QualityPreset::parse(s.trim()).ok_or_else(|| format!("unknown preset '{s}' (low|medium|high|ultra)"))
}

/// Parse a debug-view name (for example `lit`, `albedo`, `normals`, `depth`, `ao`, `batch`).
pub fn parse_debug_view(s: &str) -> Result<DebugView, String> {
    DebugView::parse(s.trim()).ok_or_else(|| format!("unknown debug view '{s}'"))
}

/// Parse a `key=value` pair used by `--set` and `--ab` (for example `scale=0.8`).
pub fn parse_kv(s: &str) -> Result<(String, f32), String> {
    let (k, v) = s.split_once('=').ok_or_else(|| format!("bad key=value '{s}'"))?;
    let key = k.trim();
    if key.is_empty() {
        return Err(format!("bad key in '{s}'"));
    }
    let value: f32 = v.trim().parse().map_err(|_| format!("bad number in '{s}'"))?;
    if !value.is_finite() {
        return Err(format!("non-finite value in '{s}'"));
    }
    Ok((key.to_string(), value))
}

fn level(v: f32) -> Level {
    if !v.is_finite() {
        return Level::Off;
    }
    let idx = (v as i64).clamp(0, 3) as usize;
    [Level::Off, Level::Low, Level::Medium, Level::High][idx]
}

/// Apply one `--set key=value` override to render settings. Returns `true` when the key is known and
/// applied, `false` when it is unknown or the value is non-finite (so callers can warn without panicking).
pub fn apply_setting(key: &str, value: f32, s: &mut RenderSettings) -> bool {
    if !value.is_finite() {
        return false;
    }
    match key {
        "scale" => s.render_scale = value.clamp(0.25, 1.0),
        "drs" => s.dynamic_resolution = value != 0.0,
        "drs_target" => s.drs_target_ms = value.max(0.1),
        "drs_min" => s.drs_min_scale = value.clamp(0.25, 1.0),
        "gtao" | "ao" => s.gtao_quality = level(value),
        "taa" => s.taa = value != 0.0,
        "shadows" => s.shadows.cascades = value.max(0.0) as u32,
        "shadow_size" => s.shadows.size = (value.max(1.0) as u32).min(8192),
        "shadow_dist" => s.shadows.distance = value.max(0.0),
        "lod_bias" | "lod" => s.lod_bias = value,
        "parallax" => s.parallax_quality = value.clamp(0.0, 2.0) as u8,
        "aniso" => s.anisotropy = (value.max(1.0) as u16).min(16),
        "gi" => s.gi_quality = level(value),
        "ssr" => s.ssr_quality = level(value),
        "water" => s.water_quality = level(value),
        "clouds" => s.clouds_quality = level(value),
        "fog" => s.fog_quality = level(value),
        "vfog" | "volumetric_fog" => s.volumetric_fog_quality = level(value),
        "contact" => s.contact_shadows = level(value),
        "lights" => s.max_lights = value.max(0.0) as u32,
        "debug" => {
            let idx = (value.max(0.0) as usize).min(DebugView::ALL.len() - 1);
            s.debug_view = DebugView::ALL[idx];
        }
        "minpx" => s.min_instance_px = value.max(0.0),
        "autoexp" => s.auto_exposure = value != 0.0,
        "bloom" => s.bloom = value != 0.0,
        "bloomk" => s.post.bloom_strength = value.max(0.0),
        "tonemap" => {
            s.post.tonemapper = match value as i32 {
                0 => Tonemapper::AgX,
                1 => Tonemapper::Neutral,
                _ => Tonemapper::Aces,
            };
        }
        "vignette" => s.post.vignette = value.max(0.0),
        "grain" => s.post.grain = value.max(0.0),
        "contrast" => s.post.contrast = value,
        "saturation" => s.post.saturation = value,
        "sharpen" => s.sharpen = value.clamp(0.0, 1.0),
        "upscaler" => s.upscaler = if value >= 0.5 { Upscaler::Spatial } else { Upscaler::Temporal },
        "vm_fov" => s.viewmodel_fov_deg = value.clamp(1.0, 179.0),
        "grass" | "grass_density" => s.grass_density = value.clamp(0.0, 2.0),
        "vsync" => s.vsync = value != 0.0,
        "texture_detail" => s.texture_detail = level(value),
        "detail" | "material_detail" => s.material.detail = value != 0.0,
        "ablate" | "material_ablate" => s.material.ablate = value.max(0.0) as u32,
        "skirth" | "material_skirt_height" => s.material.skirt_height = value.max(0.0),
        "hex" | "material_hex" => s.material.hex_tiling = value,
        "macro" | "material_macro" => s.material.macro_variation = value,
        "dust" | "material_dust" => s.material.dust = value,
        "skirt" | "material_skirt" => s.material.skirt = value,
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_size_accepts_valid_and_rejects_bad() {
        assert_eq!(parse_size("1280x800").unwrap(), (1280, 800));
        assert_eq!(parse_size("640X400").unwrap(), (640, 400));
        assert_eq!(parse_size("1x1").unwrap(), (1, 1));
        assert!(parse_size("12").is_err());
        assert!(parse_size("0x400").is_err());
        assert!(parse_size("400x0").is_err());
        assert!(parse_size("99999x400").is_err());
        assert!(parse_size("axb").is_err());
    }

    #[test]
    fn parse_preset_handles_all_four() {
        assert_eq!(parse_preset("low").unwrap(), QualityPreset::Low);
        assert_eq!(parse_preset("medium").unwrap(), QualityPreset::Medium);
        assert_eq!(parse_preset("high").unwrap(), QualityPreset::High);
        assert_eq!(parse_preset("ultra").unwrap(), QualityPreset::Ultra);
        assert_eq!(parse_preset("HIGH").unwrap(), QualityPreset::High);
        assert!(parse_preset("ludicrous").is_err());
    }

    #[test]
    fn parse_debug_view_known_and_unknown() {
        assert_eq!(parse_debug_view("lit").unwrap(), DebugView::Lit);
        assert_eq!(parse_debug_view("albedo").unwrap(), DebugView::Albedo);
        assert_eq!(parse_debug_view("normal").unwrap(), DebugView::Normals);
        assert_eq!(parse_debug_view("ao").unwrap(), DebugView::Ao);
        assert!(parse_debug_view("bogus").is_err());
    }

    #[test]
    fn parse_kv_parses_and_rejects_errors() {
        assert_eq!(parse_kv("scale=0.8").unwrap(), ("scale".to_string(), 0.8));
        assert_eq!(parse_kv("drift = -2.5").unwrap(), ("drift".to_string(), -2.5));
        assert!(parse_kv("scale").is_err());
        assert!(parse_kv("=1.0").is_err());
        assert!(parse_kv("scale=abc").is_err());
        assert!(parse_kv("scale=NaN").is_err());
        assert!(parse_kv("scale=inf").is_err());
    }

    #[test]
    fn apply_setting_maps_render_settings() {
        let mut s = RenderSettings::preset(QualityPreset::High);
        assert!(apply_setting("scale", 0.7, &mut s));
        assert!((s.render_scale - 0.7).abs() < 1e-6);
        assert!(apply_setting("drs", 1.0, &mut s));
        assert!(s.dynamic_resolution);
        assert!(apply_setting("drs_target", 20.0, &mut s));
        assert!((s.drs_target_ms - 20.0).abs() < 1e-6);
        assert!(apply_setting("drs_min", 0.6, &mut s));
        assert!((s.drs_min_scale - 0.6).abs() < 1e-6);
        assert!(apply_setting("gtao", 1.0, &mut s));
        assert_eq!(s.gtao_quality, Level::Low);
        assert!(apply_setting("taa", 0.0, &mut s));
        assert!(!s.taa);
        assert!(apply_setting("shadows", 2.0, &mut s));
        assert_eq!(s.shadows.cascades, 2);
        assert!(apply_setting("shadow_size", 1024.0, &mut s));
        assert_eq!(s.shadows.size, 1024);
        assert!(apply_setting("lod_bias", 1.5, &mut s));
        assert!((s.lod_bias - 1.5).abs() < 1e-6);
        assert!(apply_setting("parallax", 1.0, &mut s));
        assert_eq!(s.parallax_quality, 1);
        assert!(apply_setting("aniso", 8.0, &mut s));
        assert_eq!(s.anisotropy, 8);
        assert!(apply_setting("gi", 3.0, &mut s));
        assert_eq!(s.gi_quality, Level::High);
        assert!(apply_setting("ssr", 2.0, &mut s));
        assert_eq!(s.ssr_quality, Level::Medium);
        assert!(apply_setting("water", 1.0, &mut s));
        assert_eq!(s.water_quality, Level::Low);
        assert!(apply_setting("clouds", 0.0, &mut s));
        assert_eq!(s.clouds_quality, Level::Off);
        assert!(apply_setting("bloom", 0.0, &mut s));
        assert!(!s.bloom);
        assert!(apply_setting("vm_fov", 55.0, &mut s));
        assert!((s.viewmodel_fov_deg - 55.0).abs() < 1e-6);
        assert!(apply_setting("debug", 1.0, &mut s));
        assert_eq!(s.debug_view, DebugView::Albedo);
    }

    #[test]
    fn apply_setting_rejects_unknown_and_non_finite() {
        let mut s = RenderSettings::default();
        let before = s;
        assert!(!apply_setting("definitely_not_a_key", 1.0, &mut s));
        assert!(!apply_setting("scale", f32::NAN, &mut s));
        assert!(!apply_setting("taa", f32::INFINITY, &mut s));
        assert_eq!(s, before);
    }
}
