//! WGSL preprocessor + embedded shader library.
//!
//! Directives (one per line, `#` in column 0 after optional whitespace):
//! - `#include "file.wgsl"`   include once per compile (include guard is implicit)
//! - `#define NAME [value]`   a value makes NAME a token replacement in following lines; no value = flag only
//! - `#undef NAME`
//! - `#ifdef NAME` / `#ifndef NAME` / `#else` / `#endif`   (nestable)
//!
//! All shader sources are embedded with `include_str!`, so the binary is self-contained. Every emitted
//! line remembers its (file, line) origin so naga errors are reported against the original file.
//! Guides: none (bgfx/filament guides do not cover shader tooling).

use std::collections::{HashMap, HashSet};

/// Every shader file, embedded. Add new files here (the unit test validates all entry variants).
pub const FILES: &[(&str, &str)] = &[
    ("common.wgsl", include_str!("shaders/common.wgsl")),
    ("lib/hash_noise.wgsl", include_str!("shaders/lib/hash_noise.wgsl")),
    ("lib/sdf.wgsl", include_str!("shaders/lib/sdf.wgsl")),
    ("lib/color_fog.wgsl", include_str!("shaders/lib/color_fog.wgsl")),
    ("shafts.wgsl", include_str!("shaders/shafts.wgsl")),
    ("lighting_bindings.wgsl", include_str!("shaders/lighting_bindings.wgsl")),
    ("surface.wgsl", include_str!("shaders/surface.wgsl")),
    ("pbr.wgsl", include_str!("shaders/pbr.wgsl")),
    ("sky_model.wgsl", include_str!("shaders/sky_model.wgsl")),
    ("sky_common.wgsl", include_str!("shaders/sky_common.wgsl")),
    ("sky_luts.wgsl", include_str!("shaders/sky_luts.wgsl")),
    ("clouds.wgsl", include_str!("shaders/clouds.wgsl")),
    ("shadow_sampling.wgsl", include_str!("shaders/shadow_sampling.wgsl")),
    ("cloud_shadow.wgsl", include_str!("shaders/cloud_shadow.wgsl")),
    ("shadow_depth.wgsl", include_str!("shaders/shadow_depth.wgsl")),
    ("shadow_clear.wgsl", include_str!("shaders/shadow_clear.wgsl")),
    ("local_lights.wgsl", include_str!("shaders/local_lights.wgsl")),
    ("ambient.wgsl", include_str!("shaders/ambient.wgsl")),
    ("material_textures.wgsl", include_str!("shaders/material_textures.wgsl")),
    ("interior_glass.wgsl", include_str!("shaders/interior_glass.wgsl")),
    ("prepass.wgsl", include_str!("shaders/prepass.wgsl")),
    ("forward.wgsl", include_str!("shaders/forward.wgsl")),
    ("sky.wgsl", include_str!("shaders/sky.wgsl")),
    ("post.wgsl", include_str!("shaders/post.wgsl")),
    ("lines.wgsl", include_str!("shaders/lines.wgsl")),
    ("particles.wgsl", include_str!("shaders/particles.wgsl")),
    ("decals.wgsl", include_str!("shaders/decals.wgsl")),
    ("ui.wgsl", include_str!("shaders/ui.wgsl")),
    ("gtao_hooks.wgsl", include_str!("shaders/gtao_hooks.wgsl")),
    ("gtao.wgsl", include_str!("shaders/gtao.wgsl")),
    ("taa.wgsl", include_str!("shaders/taa.wgsl")),
    ("bloom.wgsl", include_str!("shaders/bloom.wgsl")),
    ("meter.wgsl", include_str!("shaders/meter.wgsl")),
    ("upscale.wgsl", include_str!("shaders/upscale.wgsl")),
    ("grass.wgsl", include_str!("shaders/grass.wgsl")),
    ("impostor_bake.wgsl", include_str!("shaders/impostor_bake.wgsl")),
    ("impostor.wgsl", include_str!("shaders/impostor.wgsl")),
    ("weather.wgsl", include_str!("shaders/weather.wgsl")),
    ("tracks.wgsl", include_str!("shaders/tracks.wgsl")),
    ("skinned_common.wgsl", include_str!("shaders/skinned_common.wgsl")),
    ("trail.wgsl", include_str!("shaders/trail.wgsl")),
    ("ssr.wgsl", include_str!("shaders/ssr.wgsl")),
    ("hiz.wgsl", include_str!("shaders/hiz.wgsl")),
    ("volumetric_fog.wgsl", include_str!("shaders/volumetric_fog.wgsl")),
];

/// An entry shader plus the defines it is compiled with. The unit test compiles every variant with naga (no GPU).
pub struct Variant {
    pub entry: &'static str,
    pub defines: &'static [(&'static str, &'static str)],
}

pub const NO_DEFINES: &[(&str, &str)] = &[];
pub const POST_SRGB_ENCODE: &[(&str, &str)] = &[("OUTPUT_SRGB_ENCODE", "1")];
pub const UI_SRGB_ENCODE: &[(&str, &str)] = &[("OUTPUT_SRGB_ENCODE", "1")];
/// GTAO quality tiers Low / Medium / High: (slices, steps per side). See passes/gtao.rs.
pub const GTAO_VARIANTS: &[&[(&str, &str)]] = &[&[("SLICES", "1"), ("STEPS", "3")], &[("SLICES", "2"), ("STEPS", "3")], &[("SLICES", "3"), ("STEPS", "4")]];
/// `sky_luts.wgsl` compiles one kernel per pipeline; the define picks which `#ifdef` block is emitted
/// (see passes/sky.rs). Each is its own module (naga validates the whole file, so only one kernel's bindings
/// may be live at a time).
pub const KERNEL_TRANSMITTANCE: &[(&str, &str)] = &[("KERNEL_TRANSMITTANCE", "")];
pub const KERNEL_MULTISCATTER: &[(&str, &str)] = &[("KERNEL_MULTISCATTER", "")];
pub const KERNEL_SKYVIEW: &[(&str, &str)] = &[("KERNEL_SKYVIEW", "")];
pub const KERNEL_AERIAL: &[(&str, &str)] = &[("KERNEL_AERIAL", "")];
pub const KERNEL_CLOUDS_COMPUTE: &[(&str, &str)] = &[("KERNEL_CLOUDS_COMPUTE", "")];
pub const KERNEL_CLOUDS_COMPOSITE: &[(&str, &str)] = &[("KERNEL_CLOUDS_COMPOSITE", "")];
pub const KERNEL_SHAFTS_RAYS: &[(&str, &str)] = &[("KERNEL_SHAFTS_RAYS", "")];
pub const KERNEL_SHAFTS_BLUR: &[(&str, &str)] = &[("KERNEL_SHAFTS_BLUR", "")];
pub const KERNEL_SHAFTS_COMPOSITE: &[(&str, &str)] = &[("KERNEL_SHAFTS_COMPOSITE", "")];
pub const KERNEL_TRACK_SCROLL: &[(&str, &str)] = &[("KERNEL_TRACK_SCROLL", "")];
pub const KERNEL_TRACK_STAMP: &[(&str, &str)] = &[("KERNEL_TRACK_STAMP", "")];
pub const KERNEL_TRACK_DECAY: &[(&str, &str)] = &[("KERNEL_TRACK_DECAY", "")];
pub const KERNEL_TRACK_BLIT: &[(&str, &str)] = &[("KERNEL_TRACK_BLIT", "")];
pub const KERNEL_SSR_RAYMARCH: &[(&str, &str)] = &[("KERNEL_SSR_TRACE", "")];
pub const KERNEL_SSR_COMPOSITE: &[(&str, &str)] = &[("KERNEL_SSR_COMPOSITE", "")];
pub const KERNEL_SSR_TEMPORAL: &[(&str, &str)] = &[("KERNEL_SSR_TEMPORAL", "")];
pub const KERNEL_HIZ_DEPTH: &[(&str, &str)] = &[("KERNEL_HIZ_DEPTH", "")];
pub const KERNEL_HIZ_DOWN: &[(&str, &str)] = &[("KERNEL_HIZ_DOWN", "")];
pub const KERNEL_VFOG_INJECT: &[(&str, &str)] = &[("KERNEL_VFOG_INJECT", "")];
pub const KERNEL_VFOG_INTEGRATE: &[(&str, &str)] = &[("KERNEL_VFOG_INTEGRATE", "")];
pub const KERNEL_VFOG_APPLY: &[(&str, &str)] = &[("KERNEL_VFOG_APPLY", "")];

/// Registry of every shader variant the renderer builds. Passes reference these entries; new passes add theirs.
pub const VARIANTS: &[Variant] = &[
    // Standalone validation of the verified WGSL stdlib modules (no GPU required).
    Variant { entry: "lib/hash_noise.wgsl", defines: NO_DEFINES },
    Variant { entry: "lib/sdf.wgsl", defines: NO_DEFINES },
    Variant { entry: "lib/color_fog.wgsl", defines: NO_DEFINES },
    Variant { entry: "prepass.wgsl", defines: NO_DEFINES },
    Variant { entry: "prepass.wgsl", defines: &[("CUTOUT", "1")] }, // W4-W8
    Variant { entry: "prepass.wgsl", defines: &[("SKINNED", "1")] }, // W7-1A
    Variant { entry: "prepass.wgsl", defines: &[("SKINNED", "1"), ("CUTOUT", "1")] }, // W7-1A
    Variant { entry: "shadow_depth.wgsl", defines: NO_DEFINES },
    Variant { entry: "shadow_depth.wgsl", defines: &[("CUTOUT", "1")] }, // W4-W8
    Variant { entry: "shadow_depth.wgsl", defines: &[("SKINNED", "1"), ("SKINNED_SHADOW", "1")] }, // W7-1A
    Variant { entry: "shadow_depth.wgsl", defines: &[("SKINNED", "1"), ("SKINNED_SHADOW", "1"), ("CUTOUT", "1")] }, // W7-1A
    Variant { entry: "shadow_clear.wgsl", defines: NO_DEFINES },
    Variant { entry: "forward.wgsl", defines: NO_DEFINES },
    Variant { entry: "forward.wgsl", defines: &[("FOLIAGE_CUTOUT", "1")] }, // W4-W8
    Variant { entry: "forward.wgsl", defines: &[("FOLIAGE_TWO_SIDED", "1")] }, // W4-W8
    Variant { entry: "forward.wgsl", defines: &[("FOLIAGE_CUTOUT", "1"), ("FOLIAGE_TWO_SIDED", "1")] }, // W4-W8
    Variant { entry: "forward.wgsl", defines: &[("SKINNED", "1")] }, // W7-1A
    Variant { entry: "forward.wgsl", defines: &[("SKINNED", "1"), ("FOLIAGE_CUTOUT", "1")] }, // W7-1A
    Variant { entry: "forward.wgsl", defines: &[("SKINNED", "1"), ("FOLIAGE_TWO_SIDED", "1")] }, // W7-1A
    Variant { entry: "forward.wgsl", defines: &[("SKINNED", "1"), ("FOLIAGE_CUTOUT", "1"), ("FOLIAGE_TWO_SIDED", "1")] }, // W7-1A
    Variant { entry: "trail.wgsl", defines: NO_DEFINES }, // W7-1A
    Variant { entry: "sky.wgsl", defines: NO_DEFINES },
    Variant { entry: "post.wgsl", defines: NO_DEFINES },
    Variant { entry: "post.wgsl", defines: POST_SRGB_ENCODE },
    Variant { entry: "lines.wgsl", defines: NO_DEFINES },
    Variant { entry: "particles.wgsl", defines: NO_DEFINES },
    Variant { entry: "decals.wgsl", defines: NO_DEFINES },
    Variant { entry: "ui.wgsl", defines: NO_DEFINES },
    Variant { entry: "ui.wgsl", defines: UI_SRGB_ENCODE },
    Variant { entry: "gtao.wgsl", defines: GTAO_VARIANTS[0] },
    Variant { entry: "gtao.wgsl", defines: GTAO_VARIANTS[1] },
    Variant { entry: "gtao.wgsl", defines: GTAO_VARIANTS[2] },
    Variant { entry: "taa.wgsl", defines: NO_DEFINES },
    Variant { entry: "bloom.wgsl", defines: NO_DEFINES },
    Variant { entry: "meter.wgsl", defines: NO_DEFINES },
    Variant { entry: "upscale.wgsl", defines: NO_DEFINES },
    Variant { entry: "sky_luts.wgsl", defines: KERNEL_TRANSMITTANCE },
    Variant { entry: "sky_luts.wgsl", defines: KERNEL_MULTISCATTER },
    Variant { entry: "sky_luts.wgsl", defines: KERNEL_SKYVIEW },
    Variant { entry: "sky_luts.wgsl", defines: KERNEL_AERIAL },
    Variant { entry: "clouds.wgsl", defines: KERNEL_CLOUDS_COMPUTE },
    Variant { entry: "clouds.wgsl", defines: KERNEL_CLOUDS_COMPOSITE },
    Variant { entry: "shafts.wgsl", defines: KERNEL_SHAFTS_RAYS },
    Variant { entry: "shafts.wgsl", defines: KERNEL_SHAFTS_BLUR },
    Variant { entry: "shafts.wgsl", defines: KERNEL_SHAFTS_COMPOSITE },
    Variant { entry: "grass.wgsl", defines: NO_DEFINES },
    Variant { entry: "impostor_bake.wgsl", defines: NO_DEFINES },
    Variant { entry: "impostor.wgsl", defines: NO_DEFINES },
    Variant { entry: "weather.wgsl", defines: NO_DEFINES },
    Variant { entry: "tracks.wgsl", defines: KERNEL_TRACK_SCROLL },
    Variant { entry: "tracks.wgsl", defines: KERNEL_TRACK_STAMP },
    Variant { entry: "tracks.wgsl", defines: KERNEL_TRACK_DECAY },
    Variant { entry: "tracks.wgsl", defines: KERNEL_TRACK_BLIT },
    Variant { entry: "ssr.wgsl", defines: KERNEL_SSR_RAYMARCH },
    Variant { entry: "ssr.wgsl", defines: KERNEL_SSR_TEMPORAL },
    Variant { entry: "ssr.wgsl", defines: KERNEL_SSR_COMPOSITE },
    Variant { entry: "hiz.wgsl", defines: KERNEL_HIZ_DEPTH },
    Variant { entry: "hiz.wgsl", defines: KERNEL_HIZ_DOWN },
    Variant { entry: "volumetric_fog.wgsl", defines: KERNEL_VFOG_INJECT },
    Variant { entry: "volumetric_fog.wgsl", defines: KERNEL_VFOG_INTEGRATE },
    Variant { entry: "volumetric_fog.wgsl", defines: KERNEL_VFOG_APPLY },
];

/// Expanded WGSL with a map from output line (0-based) to (file, 1-based line).
pub struct Preprocessed {
    pub source: String,
    pub line_map: Vec<(u16, u32)>,
    pub files: Vec<&'static str>,
}

impl Preprocessed {
    pub fn origin(&self, out_line_1based: usize) -> (String, u32) {
        match self.line_map.get(out_line_1based.saturating_sub(1)) {
            Some(&(f, l)) => (self.files[f as usize].to_string(), l),
            None => ("<unknown>".into(), 0),
        }
    }
}

struct State {
    defines: HashMap<String, String>,
    included: HashSet<&'static str>,
    out: String,
    map: Vec<(u16, u32)>,
    files: Vec<&'static str>,
}

/// Preprocess `entry` with the given external defines.
pub fn preprocess(entry: &str, defines: &[(&str, &str)]) -> Result<Preprocessed, String> {
    preprocess_with(&|n| FILES.iter().find(|(f, _)| *f == n).map(|(f, s)| (*f, *s)), entry, defines)
}

/// Like [`preprocess`] with a custom file table (used by the unit tests).
pub fn preprocess_with(
    lookup: &dyn Fn(&str) -> Option<(&'static str, &'static str)>,
    entry: &str,
    defines: &[(&str, &str)],
) -> Result<Preprocessed, String> {
    let mut st = State {
        defines: defines.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        included: HashSet::new(),
        out: String::new(),
        map: Vec::new(),
        files: Vec::new(),
    };
    include_file(&mut st, lookup, entry, 0, "<root>", 0)?;
    Ok(Preprocessed { source: st.out, line_map: st.map, files: st.files })
}

fn include_file(st: &mut State, lookup: &dyn Fn(&str) -> Option<(&'static str, &'static str)>, name: &str, depth: u32, from: &str, from_line: u32) -> Result<(), String> {
    if depth > 16 {
        return Err(format!("{from}:{from_line}: include depth exceeded (cycle?) while including {name}"));
    }
    let (static_name, src) = lookup(name).ok_or_else(|| format!("{from}:{from_line}: #include \"{name}\": no such embedded shader file"))?;
    if !st.included.insert(static_name) {
        return Ok(()); // already included: implicit include guard
    }
    let file_idx = st.files.len() as u16;
    st.files.push(static_name);
    // Conditional stack: (this branch active, any branch taken, parent active)
    let mut conds: Vec<(bool, bool, bool)> = Vec::new();
    let active = |c: &Vec<(bool, bool, bool)>| c.last().map_or(true, |x| x.0);
    for (i, line) in src.lines().enumerate() {
        let ln = i as u32 + 1;
        let t = line.trim_start();
        if let Some(d) = t.strip_prefix('#') {
            let d = d.trim();
            let (word, rest) = d.split_once(char::is_whitespace).map_or((d, ""), |(a, b)| (a, b.trim()));
            match word {
                "include" => {
                    if active(&conds) {
                        let inc = rest.trim().trim_matches('"');
                        if inc.is_empty() {
                            return Err(format!("{static_name}:{ln}: malformed #include"));
                        }
                        include_file(st, lookup, inc, depth + 1, static_name, ln)?;
                    }
                }
                "define" => {
                    if active(&conds) {
                        let (k, v) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
                        if k.is_empty() {
                            return Err(format!("{static_name}:{ln}: #define without a name"));
                        }
                        // An externally supplied define wins over an in-file default.
                        st.defines.entry(k.to_string()).or_insert_with(|| v.to_string());
                    }
                }
                "undef" => {
                    if active(&conds) {
                        st.defines.remove(rest);
                    }
                }
                "ifdef" | "ifndef" => {
                    let parent = active(&conds);
                    let mut cond = st.defines.contains_key(rest);
                    if word == "ifndef" {
                        cond = !cond;
                    }
                    conds.push((parent && cond, parent && cond, parent));
                }
                "else" => {
                    let c = conds.last_mut().ok_or_else(|| format!("{static_name}:{ln}: #else without #ifdef"))?;
                    c.0 = c.2 && !c.1;
                    c.1 = c.1 || c.0;
                }
                "endif" => {
                    conds.pop().ok_or_else(|| format!("{static_name}:{ln}: #endif without #ifdef"))?;
                }
                other => return Err(format!("{static_name}:{ln}: unknown directive #{other}")),
            }
            continue;
        }
        if !active(&conds) {
            continue;
        }
        let emitted = substitute(line, &st.defines);
        st.out.push_str(&emitted);
        st.out.push('\n');
        st.map.push((file_idx, ln));
    }
    if !conds.is_empty() {
        return Err(format!("{static_name}: unterminated #ifdef/#ifndef"));
    }
    Ok(())
}

/// Replace whole-identifier occurrences of defines that have a value. Stops at `//` comments.
fn substitute(line: &str, defines: &HashMap<String, String>) -> String {
    if !defines.values().any(|v| !v.is_empty()) {
        return line.to_string();
    }
    let code_end = line.find("//").unwrap_or(line.len());
    let (code, comment) = line.split_at(code_end);
    let mut out = String::with_capacity(line.len());
    let b = code.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let id = &code[s..i];
            match defines.get(id) {
                Some(v) if !v.is_empty() => out.push_str(v),
                _ => out.push_str(id),
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out.push_str(comment);
    out
}

/// Parse and validate with naga (no GPU). Errors are mapped back to the original file and line.
pub fn validate(pre: &Preprocessed, label: &str) -> Result<(), String> {
    use wgpu::naga;
    let module = naga::front::wgsl::parse_str(&pre.source).map_err(|e| {
        let loc = e.location(&pre.source);
        let at = loc.map(|l| pre.origin(l.line_number as usize)).map(|(f, l)| format!("{f}:{l}")).unwrap_or_else(|| "?".into());
        format!("shader '{label}': WGSL parse error at {at}: {}", e.emit_to_string(&pre.source))
    })?;
    let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty());
    v.validate(&module).map(|_| ()).map_err(|e| {
        let mut msg = format!("shader '{label}': validation error: {}", e.as_inner());
        for (span, note) in e.spans() {
            let l = span.location(&pre.source);
            let (f, ln) = pre.origin(l.line_number as usize);
            msg.push_str(&format!("\n  at {f}:{ln}: {note}"));
        }
        msg
    })
}

/// Preprocess + validate + create a shader module. Panics with a readable message on failure
/// (shader errors are programmer errors; they surface at startup, never per frame).
pub fn module(device: &wgpu::Device, entry: &str, defines: &[(&str, &str)]) -> wgpu::ShaderModule {
    let label = if defines.is_empty() { entry.to_string() } else { format!("{entry} {defines:?}") };
    let pre = preprocess(entry, defines).unwrap_or_else(|e| panic!("shader preprocess failed: {e}"));
    if let Err(e) = validate(&pre, &label) {
        panic!("{e}");
    }
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(&label), source: wgpu::ShaderSource::Wgsl(pre.source.into()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shader_variant_validates_without_a_gpu() {
        for v in VARIANTS {
            let label = format!("{} {:?}", v.entry, v.defines);
            let pre = preprocess(v.entry, v.defines).unwrap_or_else(|e| panic!("{e}"));
            validate(&pre, &label).unwrap_or_else(|e| panic!("{e}"));
        }
    }

    #[test]
    fn every_embedded_file_is_reachable_from_some_variant() {
        let mut reached = HashSet::new();
        for v in VARIANTS {
            let pre = preprocess(v.entry, v.defines).unwrap();
            reached.extend(pre.files.iter().copied());
        }
        for (n, _) in FILES {
            assert!(reached.contains(n), "{n} is embedded but no shader variant includes it");
        }
    }

    fn run(src: &'static str, defs: &[(&str, &str)]) -> Result<String, String> {
        let lookup = move |n: &str| if n == "t.wgsl" { Some(("t.wgsl", src)) } else if n == "inc.wgsl" { Some(("inc.wgsl", "INC_BODY\n")) } else { None };
        preprocess_with(&lookup, "t.wgsl", defs).map(|p| p.source)
    }

    #[test]
    fn substitution_is_whole_identifier_and_skips_comments() {
        let mut d = HashMap::new();
        d.insert("N".to_string(), "64".to_string());
        assert_eq!(substitute("let a = N + NN; // N", &d), "let a = 64 + NN; // N");
    }

    #[test]
    fn conditionals_nest_and_else() {
        let s = "#define A 1\n#ifdef A\nyes\n#ifdef B\nno1\n#else\nyes2\n#endif\n#else\nno2\n#endif\n";
        assert_eq!(run(s, &[]).unwrap(), "yes\nyes2\n");
        assert_eq!(run("#ifndef A\nx\n#endif\n", &[("A", "")]).unwrap(), "");
    }

    #[test]
    fn include_is_once_only_and_external_define_wins() {
        let out = run("#include \"inc.wgsl\"\n#include \"inc.wgsl\"\n#define K 1\nlet a = K;\n", &[("K", "7")]).unwrap();
        assert_eq!(out, "INC_BODY\nlet a = 7;\n");
    }

    #[test]
    fn unterminated_if_is_an_error() {
        assert!(run("#ifdef A\nx\n", &[]).is_err());
    }

    #[test]
    fn missing_include_reports_file_and_line() {
        // Real preprocess() with a bogus entry name reports the missing file.
        let e = preprocess("nope.wgsl", &[]).err().unwrap();
        assert!(e.contains("nope.wgsl"));
    }

    #[test]
    fn broken_wgsl_error_maps_to_original_file_and_line() {
        let pre = Preprocessed { source: "fn f() -> f32 {\n  return nosuchvar;\n}\n".into(), line_map: vec![(0, 10), (0, 11), (0, 12)], files: vec!["fake.wgsl"] };
        let e = validate(&pre, "t").unwrap_err();
        assert!(e.contains("fake.wgsl:11"), "{e}");
    }
}
