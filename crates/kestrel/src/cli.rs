//! Command line (no external crates). Modes: play, `--capture`, `--bench`, `--headless-sim`, `--list-views`
//! (docs/ARCHITECTURE.md section 5.6). Everything except play and `--bench --windowed` runs without a window.

use nocturne_render::{DebugView, QualityPreset};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Play,
    Capture { views: Vec<String>, out: PathBuf, warmup: u32 },
    Bench { seconds: f32, windowed: bool },
    HeadlessSim { ticks: u64, bot: bool },
    ListViews,
    ListScripts,
    SelfTest,
}

#[derive(Debug, Clone)]
pub struct Cli {
    pub mode: Mode,
    pub size: Option<(u32, u32)>,
    pub preset: Option<QualityPreset>,
    pub debug_view: Option<DebugView>,
    pub time_of_day: Option<f32>,
    pub exit_after: Option<u32>,
    pub no_vsync: bool,
    /// No audio device and no sound at all.
    pub mute: bool,
    /// Material texture size of the generated level (256, 512, 1024, 2048).
    pub texture_size: u32,
    /// `--script NAME[:TICKS]`: scripted input run before a capture / during a bench.
    pub script: Option<String>,
    pub overrides: Vec<(String, f32)>,
    pub ab: Vec<(String, f32)>,
    pub converge: u32,
    pub seed: Option<u64>,
    /// Keep dynamic resolution on in a bench (it is on by default in play and off in captures).
    pub drs: Option<bool>,
    /// `--sens X`, `--fov DEG`.
    pub sensitivity: Option<f32>,
    pub fov: Option<f32>,
    /// `--no-viewmodel`: hide the weapon (named level views hide it anyway).
    pub no_viewmodel: bool,
    /// `--bench --pipelined`: offscreen bench that keeps 2 frames in flight like the windowed game (no `wait_idle`).
    pub pipelined: bool,
}

pub const USAGE: &str = "kestrel [OPTIONS]
  (no args)                      play: window, vsync, mouse grab, dynamic resolution
  --capture V[,V...]             headless deterministic PNG capture of named views   (--out DIR --size WxH --warmup N --converge N)
                                 --script NAME[:TICKS] runs a scripted input sequence first (see --list-scripts)
  --bench                        scripted route benchmark WITH the sim and a scripted firefight; one JSON object
                                 (--seconds S --size WxH --preset P --windowed --script NAME)
                                 --pipelined: 2 frames in flight like the game (frame pacing); default waits for the GPU every frame
  --headless-sim --ticks N [--bot]   full sim, no GPU, no audio; prints JSON, exit 1 on failed invariants
  --list-views                   print the named camera views
  --list-scripts                 print the scripted sequences
  --selftest                     run the real-time loop against synthetic frame times and mouse input (no window); JSON, exit 1 on failure
common: --preset low|medium|high|ultra   --time-of-day H   --debug-view V   --tex 256|512|1024|2048   --mute
        --no-vsync   --exit-after FRAMES (windowed: quit by itself, never grabs the mouse)   --seed N
        --sens X   --fov DEG   --drs on|off   --set key=value   --ab key=value";

fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(|| format!("bad --size '{s}', expected WxH"))?;
    let (w, h): (u32, u32) = (w.parse().map_err(|_| format!("bad width in '{s}'"))?, h.parse().map_err(|_| format!("bad height in '{s}'"))?);
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err(format!("size '{s}' out of range"));
    }
    Ok((w, h))
}

pub fn parse(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli {
        mode: Mode::Play,
        size: None,
        preset: None,
        debug_view: None,
        time_of_day: None,
        exit_after: None,
        no_vsync: false,
        mute: false,
        texture_size: 512,
        script: None,
        overrides: Vec::new(),
        ab: Vec::new(),
        converge: 8,
        seed: None,
        drs: None,
        sensitivity: None,
        fov: None,
        no_viewmodel: false,
        pipelined: false,
    };
    let (mut capture, mut bench, mut list, mut list_scripts, mut headless, mut selftest) = (None::<Vec<String>>, false, false, false, false, false);
    let (mut out, mut warmup, mut seconds, mut windowed) = (PathBuf::from("captures"), 30u32, 10.0f32, false);
    let (mut ticks, mut bot) = (None::<u64>, false);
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
            "--mute" => cli.mute = true,
            "--list-views" => list = true,
            "--list-scripts" => list_scripts = true,
            "--selftest" => selftest = true,
            "--headless-sim" => headless = true,
            "--ticks" => ticks = Some(val(&mut it, a)?.parse().map_err(|_| "bad --ticks")?),
            "--bot" => bot = true,
            "--script" => cli.script = Some(val(&mut it, a)?),
            "--seed" => cli.seed = Some(val(&mut it, a)?.parse().map_err(|_| "bad --seed")?),
            "--sens" => cli.sensitivity = Some(val(&mut it, a)?.parse().map_err(|_| "bad --sens")?),
            "--fov" => cli.fov = Some(val(&mut it, a)?.parse().map_err(|_| "bad --fov")?),
            "--no-viewmodel" => cli.no_viewmodel = true,
            "--pipelined" => cli.pipelined = true,
            "--drs" => {
                cli.drs = Some(match val(&mut it, a)?.as_str() {
                    "on" | "1" | "true" => true,
                    "off" | "0" | "false" => false,
                    v => return Err(format!("--drs expects on|off, got '{v}'")),
                })
            }
            "--set" => {
                let v = val(&mut it, a)?;
                let (k, x) = v.split_once('=').ok_or("--set needs key=value")?;
                cli.overrides.push((k.to_string(), x.parse().map_err(|_| "bad --set value")?));
            }
            "--ab" => {
                let v = val(&mut it, a)?;
                let (k, x) = v.split_once('=').ok_or("--ab needs key=value")?;
                cli.ab.push((k.to_string(), x.parse().map_err(|_| "bad --ab value")?));
            }
            "--converge" => cli.converge = val(&mut it, a)?.parse().map_err(|_| "bad --converge")?,
            "--tex" => cli.texture_size = val(&mut it, a)?.parse().map_err(|_| "bad --tex")?,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    cli.mode = if list {
        Mode::ListViews
    } else if list_scripts {
        Mode::ListScripts
    } else if selftest {
        Mode::SelfTest
    } else if headless {
        Mode::HeadlessSim { ticks: ticks.ok_or("--headless-sim needs --ticks N")?, bot }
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

/// Shell defaults on top of a preset (before `--set` overrides): the weapon is drawn with a 66 degree field of view, wider than the
/// renderer's 60 so the first-person rifle sits further back and smaller on screen (docs/references/gameplay-ai-feel-level.md 3.2:
/// "too large, too close").
pub fn shell_defaults(s: &mut nocturne_render::RenderSettings) {
    s.viewmodel_fov_deg = 66.0;
}

impl Cli { // W4-W10
    /// W4-W10: scanned props are drawn unless `--set props=0` was given (the last such `--set` wins).
    pub fn props_enabled(&self) -> bool { // W4-W10
        self.overrides.iter().rev().find(|(k, _)| k == "props").map_or(true, |(_, v)| *v != 0.0) // W4-W10
    } // W4-W10
} // W4-W10

/// Apply `--set` style overrides (scale, lights, parallax, aniso, lod, taa, bloom, ao, shadows, ...) to the settings.
pub fn apply_list(list: &[(String, f32)], s: &mut nocturne_render::RenderSettings) {
    use nocturne_render::Level;
    let lvl = |v: f32| [Level::Off, Level::Low, Level::Medium, Level::High][(v as usize).min(3)];
    for (k, v) in list {
        match k.as_str() {
            "scale" => s.render_scale = v.clamp(0.25, 1.0),
            "lights" => s.max_lights = *v as u32,
            "parallax" => s.parallax_quality = *v as u8,
            "aniso" => s.anisotropy = (*v as u16).max(1),
            "lod" => s.lod_bias = *v,
            "debug" => s.debug_view = DebugView::ALL[(*v as usize).min(8)],
            "minpx" => s.min_instance_px = *v,
            "shadows" => s.shadows.cascades = *v as u32,
            "shadow_size" => s.shadows.size = *v as u32,
            "shadow_dist" => s.shadows.distance = *v,
            "ao" => s.gtao_quality = lvl(*v),
            "clouds" => s.clouds_quality = lvl(*v),
            "taa" => s.taa = *v != 0.0,
            "autoexp" => s.auto_exposure = *v != 0.0,
            "bloom" => s.bloom = *v != 0.0,
            "sharpen" => s.sharpen = *v,
            "vm_fov" => s.viewmodel_fov_deg = *v,
            "drs" => s.dynamic_resolution = *v != 0.0,
            "drs_target" => s.drs_target_ms = *v,
            "drs_min" => s.drs_min_scale = *v,
            "ssr" => s.ssr_quality = lvl(*v), // screen-space reflections (water)
            "gi" => s.gi_quality = lvl(*v), // bounce light from probes (0 = the old world-wide ambient)
            "props" => {} // W4-W10: scanned props on/off, read by `Cli::props_enabled`
            _ => eprintln!("[kestrel] unknown --set key '{k}'"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &str) -> Result<Cli, String> {
        parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }
    #[test]
    fn capture_parses() {
        let c = p("--capture spawn,weapon --out x --size 640x400 --preset low --time-of-day 23 --script firefight:200 --warmup 5").unwrap();
        assert!(matches!(c.mode, Mode::Capture { ref views, warmup: 5, .. } if views == &["spawn", "weapon"]));
        assert_eq!(c.size, Some((640, 400)));
        assert_eq!(c.preset, Some(QualityPreset::Low));
        assert_eq!(c.time_of_day, Some(23.0));
        assert_eq!(c.script.as_deref(), Some("firefight:200"));
    }
    #[test]
    fn headless_sim_needs_ticks() {
        assert_eq!(p("--headless-sim --ticks 3600 --bot").unwrap().mode, Mode::HeadlessSim { ticks: 3600, bot: true });
        assert_eq!(p("--headless-sim --ticks 10").unwrap().mode, Mode::HeadlessSim { ticks: 10, bot: false });
        assert!(p("--headless-sim").is_err());
    }
    #[test]
    fn bench_and_play() {
        match p("--bench --seconds 4 --size 1920x1200 --preset high --windowed").unwrap().mode {
            Mode::Bench { seconds, windowed } => assert!(seconds == 4.0 && windowed),
            m => panic!("{m:?}"),
        }
        assert_eq!(p("").unwrap().mode, Mode::Play);
        assert_eq!(p("--list-views").unwrap().mode, Mode::ListViews);
    }
    #[test]
    fn flags_and_errors() {
        let c = p("--mute --sens 1.5 --fov 90 --drs off --set scale=0.8 --tex 1024 --seed 7").unwrap();
        assert!(c.mute && c.sensitivity == Some(1.5) && c.fov == Some(90.0) && c.drs == Some(false) && c.texture_size == 1024 && c.seed == Some(7));
        assert_eq!(c.overrides, vec![("scale".to_string(), 0.8)]);
        assert!(p("--size 12").is_err());
        assert!(p("--bogus").is_err());
        assert!(p("--capture").is_err());
        assert!(p("--drs maybe").is_err());
        assert!(p("--preset ludicrous").is_err());
        assert!(p("--ticks").is_err());
    }
    #[test]
    fn overrides_apply() {
        let mut s = nocturne_render::RenderSettings::preset(QualityPreset::High);
        apply_list(&[("scale".into(), 0.7), ("taa".into(), 0.0), ("vm_fov".into(), 55.0)], &mut s);
        assert!((s.render_scale - 0.7).abs() < 1e-6 && !s.taa && s.viewmodel_fov_deg == 55.0);
    }
}
