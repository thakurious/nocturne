//! Command line parsing (no external crates).

use nocturne_render::{DebugView, QualityPreset};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub enum Mode {
    Play,
    Capture { views: Vec<String>, out: PathBuf, warmup: u32 },
    Bench { seconds: f32, windowed: bool },
    ListViews,
    /// No GPU: compress the level's materials and print quality, encode time and cache behaviour.
    BcReport,
    /// Effects + HUD demo (docs/WAVE3.md "VERIFY BY LOOKING"): scripted `GameEvent`s and a synthetic `Snapshot`
    /// fed to a real `kestrel_present::Presenter`, rendered through the real transparents pipeline.
    Fx { scenario: String, out: PathBuf, warmup: u32 },
}

#[derive(Debug, Clone)]
pub struct Cli {
    pub mode: Mode,
    pub size: Option<(u32, u32)>,
    pub preset: Option<QualityPreset>,
    pub debug_view: Option<DebugView>,
    pub exit_after: Option<u32>,
    pub no_vsync: bool,
    pub time_of_day: Option<f32>,
    /// Use the synthetic foundation test scene instead of the generated level.
    pub scene_test: bool,
    /// Use the live GPU-streamed 5 x 5 km dynamic terrain scene (`--scene terrain`).
    pub scene_terrain: bool,
    /// `--bench --pipelined`: keep 2 frames in flight like the windowed game (no per-frame wait).
    pub pipelined: bool,
    /// Material texture edge length for the generated level (256, 512, 1024, 2048).
    pub texture_size: u32,
    /// `--set key=value` overrides applied on top of the preset (ablation runs).
    pub overrides: Vec<(String, f32)>,
    /// `--ab key=value`: the bench alternates between the base settings (A) and base + these overrides (B) every 12 frames
    /// on the same route, and prints one JSON line per arm. Cancels GPU clock / background-load drift between runs.
    pub ab: Vec<(String, f32)>,
    /// `--converge N`: frames rendered with the camera held still before a capture is taken, so temporal passes (TAA) settle.
    pub converge: u32,
    /// `--seq N [--yaw DEG]`: after each still, render N more consecutive frames with the camera yawing DEG degrees per frame
    /// (default 4, a fast turn) and write them as `<view>_seq<k>.png` (temporal-pass motion checks).
    pub seq_frames: u32,
    pub seq_yaw: f32,
}

impl Cli {
    /// Apply `--set` overrides: scale, lights, parallax, aniso, lod.
    pub fn apply_overrides(&self, s: &mut nocturne_render::RenderSettings) {
        Self::apply_list(&self.overrides, s);
    }

    pub fn apply_list(list: &[(String, f32)], s: &mut nocturne_render::RenderSettings) {
        for (k, v) in list {
            match k.as_str() {
                "scale" => s.render_scale = v.clamp(0.25, 1.0),
                "lights" => s.max_lights = *v as u32,
                "parallax" => s.parallax_quality = *v as u8,
                "aniso" => s.anisotropy = (*v as u16).max(1),
                "lod" => s.lod_bias = *v,
                "skirth" => s.material.skirt_height = *v,
                "detail" => s.material.detail = *v != 0.0,
                "ablate" => s.material.ablate = *v as u32,
                "hex" => s.material.hex_tiling = *v,
                "macro" => s.material.macro_variation = *v,
                "dust" => s.material.dust = *v,
                "skirt" => s.material.skirt = *v,
                "debug" => s.debug_view = nocturne_render::DebugView::ALL[(*v as usize).min(8)],
                "minpx" => s.min_instance_px = *v,
                "shadows" => s.shadows.cascades = *v as u32,
                "ssr" => s.ssr_quality = [nocturne_render::Level::Off, nocturne_render::Level::Low, nocturne_render::Level::Medium, nocturne_render::Level::High][(*v as usize).min(3)],
                "gi" => s.gi_quality = [nocturne_render::Level::Off, nocturne_render::Level::Low, nocturne_render::Level::Medium, nocturne_render::Level::High][(*v as usize).min(3)],
                "contact" => s.contact_shadows = [nocturne_render::Level::Off, nocturne_render::Level::Low, nocturne_render::Level::Medium, nocturne_render::Level::High][(*v as usize).min(3)],
                "shadow_size" => s.shadows.size = *v as u32,
                "shadow_dist" => s.shadows.distance = *v,
                // AO / temporal / post (engineer C): ao 0..3, taa 0|1, bloom 0|1, tonemap 0 agx|1 neutral|2 aces, upscaler 0 temporal|1 spatial
                "ao" => s.gtao_quality = [nocturne_render::Level::Off, nocturne_render::Level::Low, nocturne_render::Level::Medium, nocturne_render::Level::High][(*v as usize).min(3)],
                "clouds" => s.clouds_quality = [nocturne_render::Level::Off, nocturne_render::Level::Low, nocturne_render::Level::Medium, nocturne_render::Level::High][(*v as usize).min(3)],
                "taa" => s.taa = *v != 0.0,
                "autoexp" => s.auto_exposure = *v != 0.0,
                "bloom" => s.bloom = *v != 0.0,
                "bloomk" => s.post.bloom_strength = *v,
                "tonemap" => s.post.tonemapper = [nocturne_render::Tonemapper::AgX, nocturne_render::Tonemapper::Neutral, nocturne_render::Tonemapper::Aces][(*v as usize).min(2)],
                "vignette" => s.post.vignette = *v,
                "grain" => s.post.grain = *v,
                "contrast" => s.post.contrast = *v,
                "saturation" => s.post.saturation = *v,
                "sharpen" => s.sharpen = *v,
                "upscaler" => s.upscaler = if *v >= 0.5 { nocturne_render::Upscaler::Spatial } else { nocturne_render::Upscaler::Temporal },
                "drs" => s.dynamic_resolution = *v != 0.0,
                "drs_target" => s.drs_target_ms = *v,
                "drs_min" => s.drs_min_scale = *v,
                "wind" => {} // W4-W1: handled by the water scene
                "__scene_water" => {} // W4-W1: scene marker
                "water" => s.water_quality = [nocturne_render::Level::Off, nocturne_render::Level::Low, nocturne_render::Level::Medium, nocturne_render::Level::High][(*v as usize).min(3)], // W4-W1
                _ => eprintln!("[nocturne_lab] unknown --set key '{k}'"),
            }
        }
    }
}

pub const USAGE: &str = "nocturne_lab [OPTIONS]
  (no args)                      play: window, vsync, fly camera
  --capture V[,V...]             headless deterministic PNG capture of named views  (--out DIR --size WxH --warmup N --converge N)
  --bench                        scripted-route benchmark, prints one JSON object   (--seconds S --size WxH --windowed)
  --list-views                   print the named camera views
  --bc-report                    compress the level's materials (no GPU): PSNR / angular error, encode time, cache check
  --fx SCENARIO                  effects + HUD demo (--out DIR --size WxH --warmup N); scenarios:
                                    firefight, explosion, sparks, sand, hud, menu-spawn, menu-sandbox, help, pause
common: --scene level|test|water|terrain (default level)   --tex 256|512|1024|2048 (level texture size, default 512)
        --preset low|medium|high|ultra   --debug-view lit|albedo|normals|roughness|metallic|depth|velocity|ao|batch
        --time-of-day H   --no-vsync   --drs on|off   --pipelined (2 frames in flight)
        --exit-after FRAMES (windowed runs: quit by itself, never grabs the mouse)";

fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(|| format!("bad --size '{s}', expected WxH"))?;
    let (w, h): (u32, u32) = (w.parse().map_err(|_| format!("bad width in '{s}'"))?, h.parse().map_err(|_| format!("bad height in '{s}'"))?);
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err(format!("size '{s}' out of range"));
    }
    Ok((w, h))
}

pub fn parse(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli { mode: Mode::Play, size: None, preset: None, debug_view: None, exit_after: None, no_vsync: false, time_of_day: None, scene_test: false, scene_terrain: false, pipelined: false, texture_size: 512, overrides: Vec::new(), ab: Vec::new(), converge: 8, seq_frames: 0, seq_yaw: 4.0 };
    let (mut capture, mut bench, mut list, mut bc_report, mut fx) = (None::<Vec<String>>, false, false, false, None::<String>);
    let (mut out, mut warmup, mut seconds, mut windowed) = (PathBuf::from("captures"), 30u32, 10.0f32, false);
    let mut it = args.iter();
    let val = |it: &mut std::slice::Iter<String>, flag: &str| it.next().cloned().ok_or_else(|| format!("{flag} needs a value"));
    while let Some(a) = it.next() {
        match a.as_str() {
            "--capture" => capture = Some(val(&mut it, a)?.split(',').filter(|s| !s.is_empty()).map(String::from).collect()),
            "--out" => out = PathBuf::from(val(&mut it, a)?),
            "--size" => cli.size = Some(parse_size(&val(&mut it, a)?)?),
            "--warmup" => warmup = val(&mut it, a)?.parse().map_err(|_| "bad --warmup")?,
            "--preset" => {
                let v = val(&mut it, a)?;
                cli.preset = Some(QualityPreset::parse(&v).ok_or_else(|| format!("unknown preset '{v}'"))?);
            }
            "--debug-view" => {
                let v = val(&mut it, a)?;
                cli.debug_view = Some(DebugView::parse(&v).ok_or_else(|| format!("unknown debug view '{v}'"))?);
            }
            "--time-of-day" => cli.time_of_day = Some(val(&mut it, a)?.parse().map_err(|_| "bad --time-of-day")?),
            "--exit-after" => cli.exit_after = Some(val(&mut it, a)?.parse().map_err(|_| "bad --exit-after")?),
            "--seconds" => seconds = val(&mut it, a)?.parse().map_err(|_| "bad --seconds")?,
            "--bench" => bench = true,
            "--windowed" => windowed = true,
            "--no-vsync" => cli.no_vsync = true,
            "--list-views" => list = true,
            "--bc-report" => bc_report = true,
            "--fx" => fx = Some(val(&mut it, a)?),
            "--pipelined" => cli.pipelined = true,
            "--drs" => {
                let v = val(&mut it, a)?;
                let on = match v.as_str() {
                    "on" | "1" | "true" => true,
                    "off" | "0" | "false" => false,
                    _ => return Err(format!("--drs expects on|off, got '{v}'")),
                };
                cli.overrides.push(("drs".to_string(), if on { 1.0 } else { 0.0 }));
            }
            "--scene" => {
                let v = val(&mut it, a)?;
                cli.overrides.retain(|(k, _)| k != "__scene_water");
                cli.scene_terrain = false;
                cli.scene_test = match v.as_str() {
                    "test" => true,
                    "level" => false,
                    "water" => { cli.overrides.push(("__scene_water".to_string(), 1.0)); false } // W4-W1
                    "terrain" => { cli.scene_terrain = true; false } // W5-3c
                    _ => return Err(format!("unknown scene '{v}' (test|level|water|terrain)")),
                };
            }
            "--set" => {
                let v = val(&mut it, a)?;
                let (k, x) = v.split_once('=').ok_or("--set needs key=value")?;
                cli.overrides.push((k.to_string(), x.parse().map_err(|_| "bad --set value")?));
            }
            "--seq" => cli.seq_frames = val(&mut it, a)?.parse().map_err(|_| "bad --seq")?,
            "--yaw" => cli.seq_yaw = val(&mut it, a)?.parse().map_err(|_| "bad --yaw")?,
            "--converge" => cli.converge = val(&mut it, a)?.parse().map_err(|_| "bad --converge")?,
            "--ab" => {
                let v = val(&mut it, a)?;
                let (k, x) = v.split_once('=').ok_or("--ab needs key=value")?;
                cli.ab.push((k.to_string(), x.parse().map_err(|_| "bad --ab value")?));
            }
            "--tex" => cli.texture_size = val(&mut it, a)?.parse().map_err(|_| "bad --tex")?,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    cli.mode = if list {
        Mode::ListViews
    } else if bc_report {
        Mode::BcReport
    } else if let Some(scenario) = fx {
        Mode::Fx { scenario, out, warmup }
    } else if let Some(views) = capture {
        if views.is_empty() {
            return Err("--capture needs at least one view name".into());
        }
        Mode::Capture { views, out, warmup }
    } else if bench {
        Mode::Bench { seconds: seconds.max(0.5), windowed }
    } else {
        Mode::Play
    };
    Ok(cli)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &str) -> Result<Cli, String> {
        parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }
    #[test]
    fn capture_parses() {
        let c = p("--capture overview,lights --out x --size 640x400 --preset low --debug-view normals").unwrap();
        assert!(matches!(c.mode, Mode::Capture { ref views, .. } if views == &["overview", "lights"]));
        assert_eq!(c.size, Some((640, 400)));
        assert_eq!(c.preset, Some(QualityPreset::Low));
    }
    #[test]
    fn terrain_scene_and_bench_flags_parse() {
        let c = p("--scene terrain --capture mountains --pipelined --drs off --bench --seconds 4").unwrap();
        assert!(c.scene_terrain);
        assert!(c.pipelined);
        assert!(c.overrides.iter().any(|(k, v)| k == "drs" && *v == 0.0));
        assert!(matches!(c.mode, Mode::Capture { .. }));
        assert!(!p("--scene water --capture sea_horizon").unwrap().scene_terrain);
        assert!(p("--scene dunes").is_err());
    }
    #[test]
    fn bad_args_error() {
        assert!(p("--size 12").is_err());
        assert!(p("--bogus").is_err());
        assert!(p("--capture").is_err());
        assert!(matches!(p("").unwrap().mode, Mode::Play));
    }
}
