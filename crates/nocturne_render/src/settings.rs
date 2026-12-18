//! Renderer settings and quality presets. Every knob later passes need already exists here.

/// Off / Low / Medium / High ladder shared by several effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Off = 0,
    Low = 1,
    Medium = 2,
    High = 3,
    Ultra = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QualityPreset {
    Low,
    Medium,
    High,
    Ultra,
}

impl QualityPreset {
    pub const ALL: [QualityPreset; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];
    pub fn next(self) -> Self {
        match self {
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Ultra,
            Self::Ultra => Self::Low,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }
}

/// Debug visualisations. `Lit` is the normal image. The numeric values are what the shaders see (`globals.params.y`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum DebugView {
    Lit = 0,
    Albedo = 1,
    /// World-space shading normals (after normal mapping), remapped to 0..1.
    Normals = 2,
    Roughness = 3,
    Metallic = 4,
    /// Linearised depth (metres, log-compressed).
    Depth = 5,
    /// Screen-space velocity (red/green = +x/+y motion, amplified).
    Velocity = 6,
    /// Ambient occlusion texture.
    Ao = 7,
    /// Instance/batch id hashed to a colour (batching diagnostics).
    BatchId = 8,
    /// Key-light visibility (shadow term) in grey, tinted by which shadow layer served the pixel.
    SunShadow = 9,
    /// Number of local lights in the pixel's cluster (heat map).
    LightCount = 10,
    /// Direct key light only (sun or moon with shadows), no ambient or local lights.
    DirectOnly = 11,
    /// Ambient only.
    AmbientOnly = 12,
    /// Local (clustered) lights only.
    LocalOnly = 13,
}

impl DebugView {
    pub const ALL: [DebugView; 14] = [
        Self::Lit,
        Self::Albedo,
        Self::Normals,
        Self::Roughness,
        Self::Metallic,
        Self::Depth,
        Self::Velocity,
        Self::Ao,
        Self::BatchId,
        Self::SunShadow,
        Self::LightCount,
        Self::DirectOnly,
        Self::AmbientOnly,
        Self::LocalOnly,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Lit => "lit",
            Self::Albedo => "albedo",
            Self::Normals => "normals",
            Self::Roughness => "roughness",
            Self::Metallic => "metallic",
            Self::Depth => "depth",
            Self::Velocity => "velocity",
            Self::Ao => "ao",
            Self::BatchId => "batch",
            Self::SunShadow => "shadow",
            Self::LightCount => "lights",
            Self::DirectOnly => "direct",
            Self::AmbientOnly => "ambient",
            Self::LocalOnly => "local",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        Self::ALL.iter().copied().find(|v| v.name() == s || (s == "normal" && *v == Self::Normals) || (s == "batch_id" && *v == Self::BatchId))
    }
}

/// Display transform (scene-referred linear -> display). AgX is the default; Neutral is the faithful-colour option.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tonemapper {
    AgX = 0,
    /// Khronos PBR Neutral: base colours preserved, compression only above ~0.8.
    Neutral = 1,
    /// Hill ACES fit (stylised: contrasty, hue skews). Kept for comparison.
    Aces = 2,
}

impl Tonemapper {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "agx" | "0" => Some(Self::AgX),
            "neutral" | "pbr" | "1" => Some(Self::Neutral),
            "aces" | "2" => Some(Self::Aces),
            _ => None,
        }
    }
}

/// How a render scale below 1.0 is brought to output resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Upscaler {
    /// TAA accumulates at OUTPUT resolution from jittered render-resolution samples ("TAAU-lite"); history is independent of the render scale.
    Temporal = 0,
    /// TAA at render resolution, then an edge-adaptive spatial upscale (EASU-like) + contrast-adaptive sharpen.
    Spatial = 1,
}

/// Resolution of the hardware-sampled 3D colour-grading LUT (N x N x N, `Rgba8Unorm`).
pub const COLOR_LUT_SIZE: u32 = 16;
/// Byte length of an `[R,G,B,A]` 16x16x16 colour LUT upload.
pub const COLOR_LUT_BYTES: usize = 16 * 16 * 16 * 4;

/// Built-in procedural filmic colour-grading LUT presets (all applied after tonemapping in display-referred
/// sRGB-encoded space; `Neutral` is an exact identity LUT).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorLutPreset {
    /// Bit-exact identity (matches disabling the LUT within 1 LSB).
    Neutral,
    /// Deep teal-indigo shadows, clean neutral midtones, electric magenta/cyan/amber highlights preserved.
    CyberpunkNoir,
    /// Warm sunlit golden highlights, cool slate-blue shadows, rich filmic contrast.
    GoldenKingdom,
    /// Brooding desaturated slate-silver with warm ember-gold highlights.
    SoulsAshen,
}

impl ColorLutPreset {
    pub const ALL: [ColorLutPreset; 4] = [Self::Neutral, Self::CyberpunkNoir, Self::GoldenKingdom, Self::SoulsAshen];
    pub fn name(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::CyberpunkNoir => "cyberpunk_noir",
            Self::GoldenKingdom => "golden_kingdom",
            Self::SoulsAshen => "souls_ashen",
        }
    }
}

/// Generic filmic display-referred colour grade applied after the display transform (tonemapper).
/// Defaults are a pure identity: `lut_strength = 0`, zero split-tone offsets, no halation, so existing scenes are
/// bit-identical unless the caller opts in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorGrade {
    /// Blend strength of the 3D colour LUT in `[0, 1]` (0 = off, 1 = full LUT output). Opt in after uploading a LUT
    /// with `Renderer::set_color_lut` or selecting a built-in `ColorLutPreset`.
    pub lut_strength: f32,
    /// Additive RGB split-tone offset applied to shadows in display-encoded space (`[0, 0, 0]` = neutral).
    pub split_tone_shadow: [f32; 3],
    /// Additive RGB split-tone offset applied to highlights in display-encoded space (`[0, 0, 0]` = neutral).
    pub split_tone_highlight: [f32; 3],
    /// Warm red-orange highlight halation sampled from the bloom pyramid (0 = off; typical 0.05..0.2). Requires the
    /// bloom pyramid to be enabled (`RenderSettings::bloom` and `PostSettings::bloom_strength > 0`).
    pub halation: f32,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self { lut_strength: 0.0, split_tone_shadow: [0.0; 3], split_tone_highlight: [0.0; 3], halation: 0.0 }
    }
}

/// Final composite look. Defaults are a restrained, photographic grade (slight contrast, no oversaturation).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostSettings {
    pub tonemapper: Tonemapper,
    /// Energy-preserving bloom mix (0 = off). Only used when `RenderSettings::bloom` is true.
    pub bloom_strength: f32,
    /// 0 = off. Corner darkening in stops is roughly 1.2 x this.
    pub vignette: f32,
    /// 0 = off. Monochrome film grain amplitude as a fraction of full range.
    pub grain: f32,
    /// Contrast about mid-grey in display space (1 = identity).
    pub contrast: f32,
    /// Saturation after the display transform (1 = identity).
    pub saturation: f32,
    /// Optional filmic 3D LUT / split-tone / halation polish (default identity = zero change).
    pub color_grade: ColorGrade,
}

impl Default for PostSettings {
    fn default() -> Self {
        Self {
            tonemapper: Tonemapper::AgX,
            bloom_strength: 0.06,
            vignette: 0.18,
            grain: 0.012,
            contrast: 1.14,
            saturation: 1.10,
            color_grade: ColorGrade::default(),
        }
    }
}

// ------------------------------------------------------------------------------------------ procedural LUT presets

#[inline]
fn lut_luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}
#[inline]
fn lut_smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
#[inline]
fn lut_mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
#[inline]
fn lut_contrast(c: [f32; 3], amount: f32) -> [f32; 3] {
    [
        {
            let x = c[0].clamp(0.0, 1.0);
            x + (x * x * (3.0 - 2.0 * x) - x) * amount
        },
        {
            let x = c[1].clamp(0.0, 1.0);
            x + (x * x * (3.0 - 2.0 * x) - x) * amount
        },
        {
            let x = c[2].clamp(0.0, 1.0);
            x + (x * x * (3.0 - 2.0 * x) - x) * amount
        },
    ]
}
#[inline]
fn lut_sat(c: [f32; 3], k: f32) -> [f32; 3] {
    let l = lut_luma(c);
    [l + (c[0] - l) * k, l + (c[1] - l) * k, l + (c[2] - l) * k]
}

/// Filmic toe: pulls deep shadows down with a smooth quadratic toe while leaving midtones and highlights
/// untouched, giving rich photographic blacks with no milky lift and no crushed midtone detail.
#[inline]
fn lut_filmic_toe(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    let toe = t * t / (t + 0.035);
    let w = 1.0 - lut_smooth(0.18, 0.58, t);
    t + (toe - t) * (0.85 * w)
}

fn grade_preset_sample(preset: ColorLutPreset, c: [f32; 3]) -> [f32; 3] {
    let mut o = [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)];
    match preset {
        ColorLutPreset::Neutral => {}
        ColorLutPreset::CyberpunkNoir => {
            o = lut_contrast(o, 0.22);
            // Crisp photographic filmic S-curve toe: deep rich darks, clean preserved midtones.
            o = [lut_filmic_toe(o[0]), lut_filmic_toe(o[1]), lut_filmic_toe(o[2])];
            o = lut_sat(o, 1.12);
            let l = lut_luma(o);
            let chroma = o[0].max(o[1]).max(o[2]) - o[0].min(o[1]).min(o[2]);
            // Deep teal-indigo shadows: lift green/blue while pulling red down in the darks.
            let s = (1.0 - lut_smooth(0.0, 0.55, l)).powi(2);
            o[0] -= 0.014 * s;
            o[1] += 0.016 * s;
            o[2] += 0.056 * s;
            // Electric highlight preservation: boost chroma on saturated magenta/cyan/amber hues, keep neutral
            // highlights clean with only a faint warm-amber catch.
            let h = lut_smooth(0.50, 1.0, l);
            let chroma_w = lut_smooth(0.10, 0.42, chroma);
            o = lut_sat(o, 1.0 + 0.16 * h * chroma_w);
            let neutral_w = 1.0 - chroma_w;
            o[0] += 0.015 * h * neutral_w;
            o[1] += 0.006 * h * neutral_w;
            o[2] -= 0.007 * h * neutral_w;
        }
        ColorLutPreset::GoldenKingdom => {
            o = lut_contrast(o, 0.26);
            o = lut_sat(o, 1.08);
            let l = lut_luma(o);
            // Cool slate-blue shadows.
            let s = (1.0 - lut_smooth(0.0, 0.55, l)).powi(2);
            o[0] -= 0.012 * s;
            o[1] += 0.004 * s;
            o[2] += 0.036 * s;
            // Warm sunlit golden highlights with a rich filmic midtone warmth.
            let h = lut_smooth(0.42, 1.0, l);
            o[0] += 0.050 * h + 0.010 * (1.0 - s) * l;
            o[1] += 0.022 * h + 0.004 * (1.0 - s) * l;
            o[2] -= 0.022 * h + 0.008 * s;
        }
        ColorLutPreset::SoulsAshen => {
            // Desaturate toward slate-silver, deepen contrast, cool the shadows, and let bright embers/gold highlights
            // glow warm against the ashen midtones.
            let l = lut_luma(o);
            o = lut_mix3(o, [l, l, l], 0.50);
            o = lut_contrast(o, 0.24);
            o = lut_sat(o, 0.84);
            let l2 = lut_luma(o);
            let s = (1.0 - lut_smooth(0.0, 0.55, l2)).powi(2);
            o[0] -= 0.006 * s;
            o[1] += 0.008 * s;
            o[2] += 0.034 * s;
            let h = lut_smooth(0.42, 1.0, l2);
            o[0] += 0.058 * h;
            o[1] += 0.027 * h;
            o[2] -= 0.004 * h;
        }
    }
    o
}

/// Generate the RGBA8 payload for a built-in 3D colour-grading LUT preset. Layout: `x = red`, `y = green`,
/// `z = blue` texel axes (x fastest), input values are display-referred sRGB-encoded `[0, 1]`. `Neutral` writes
/// exact `i * 17` lattice values (255 / 15 = 17), making hardware trilinear sampling an exact identity.
pub fn color_lut_preset_bytes(preset: ColorLutPreset) -> [u8; COLOR_LUT_BYTES] {
    let n = COLOR_LUT_SIZE as usize;
    let mut out = [0u8; COLOR_LUT_BYTES];
    for bi in 0..n {
        for gi in 0..n {
            for ri in 0..n {
                let idx = ((bi * n + gi) * n + ri) * 4;
                if matches!(preset, ColorLutPreset::Neutral) {
                    out[idx] = (ri * 17) as u8;
                    out[idx + 1] = (gi * 17) as u8;
                    out[idx + 2] = (bi * 17) as u8;
                    out[idx + 3] = 255;
                    continue;
                }
                let inv = 1.0 / (n - 1) as f32;
                let c = [ri as f32 * inv, gi as f32 * inv, bi as f32 * inv];
                let o = grade_preset_sample(preset, c);
                out[idx] = (o[0].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                out[idx + 1] = (o[1].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                out[idx + 2] = (o[2].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                out[idx + 3] = 255;
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSettings {
    /// Shadow map resolution per cascade (square).
    pub size: u32,
    /// 0 = shadows off.
    pub cascades: u32,
    /// Max shadow distance from the camera, metres.
    pub distance: f32,
}

/// Material shading quality knobs (read by `material_textures.wgsl` through the group 2 uniform `MK`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialSettings {
    /// Distance-faded detail normal / roughness layer.
    pub detail: bool,
    /// Reserved (not implemented): hex-tiling blend for large planar surfaces. Evaluated and left off: it costs two extra albedo
    /// fetches per pixel (an albedo fetch is about 0.8 ms of the forward pass here) and the macro tone overlay already hides tone repetition.
    pub hex_tiling: f32,
    /// World-space macro tone variation / grunge on large static surfaces (0 off).
    pub macro_variation: f32,
    /// Dust / sand on upward faces (0 off).
    pub dust: f32,
    /// Dirt skirt where objects meet the ground (0 off).
    pub skirt: f32,
    /// Floor height (world y) and radius (m, from the origin) of the flat compound where the dirt skirt applies; set by the content loader.
    pub ground_y: f32,
    pub ground_radius: f32,
    /// Height of the dirt band at the base of objects, metres.
    pub skirt_height: f32,
    /// Profiling bits (lab `--set ablate=N`): 1 skip normal maps, 2 skip ORM, 4 terrain uses one layer. 0 = nothing.
    pub ablate: u32,
    /// Opt-in generic procedural weathering & micro-relief strength `0.0..=1.0` (0 = off, zero cost when also
    /// dry): high-frequency porous roughness/normal breakup, vertical rain-runoff streaks, and bottom-up ground
    /// contact grime. Wetness > 0.05 also drives the same pass automatically on steep surfaces.
    pub weathering: f32,
}

impl Default for MaterialSettings {
    fn default() -> Self {
        Self { detail: true, hex_tiling: 0.0, macro_variation: 0.0, dust: 0.0, skirt: 0.0, ground_y: 0.0, ground_radius: 0.0, skirt_height: 0.4, ablate: 0, weathering: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderSettings {
    /// Render resolution = output * render_scale (0.5..=1.0 typical; dynamic resolution drives this).
    pub render_scale: f32,
    pub shadows: ShadowSettings,
    pub gtao_quality: Level,
    pub taa: bool,
    pub bloom: bool,
    pub clouds_quality: Level,
    pub fog_quality: Level,
    pub ssr: bool,
    /// 0..1 sharpening amount after upscale/TAA.
    pub sharpen: f32,
    /// Max local lights evaluated per frame (hard cap 64 for the brute-force loop; clustered shading raises it).
    pub max_lights: u32,
    /// 0..1 multiplier for grass/scatter density (consumed by the game; kept here so presets own it).
    pub grass_density: f32,
    pub vsync: bool,
    /// Let the measured image brightness adjust exposure around the lighting model's target (off in captures).
    pub auto_exposure: bool,
    /// First-person weapon field of view, degrees.
    pub viewmodel_fov_deg: f32,
    pub debug_view: DebugView,
    /// Mesh LOD selection scale: 1.0 nominal, >1 keeps detail to greater distance, <1 switches sooner.
    /// Shadow cascades may apply their own coarser bias.
    pub lod_bias: f32,
    /// Instances whose bounding sphere projects to a radius below this many pixels (output resolution) are not drawn
    /// (pebbles and debris far away). 0 = off. Shadow views use 1.5x.
    pub min_instance_px: f32,
    /// 0 off, 1 single offset, 2 steep parallax occlusion mapping (16 steps). Uses ORM alpha as height.
    pub parallax_quality: u8,
    /// Anisotropic filtering for material textures (1, 2, 4, 8, 16).
    pub anisotropy: u16,
    /// Material texture resolution: High = full, Medium = drop the top mip, Low = drop two (hardware lod clamp).
    pub texture_detail: Level,
    /// Material shading knobs (detail layer, hex tiling, macro variation, dust, skirt).
    pub material: MaterialSettings,
    // Hooks for passes that come later (the settings exist now so presets are complete):
    pub contact_shadows: Level,
    pub gi_quality: Level,
    pub volumetric_fog_quality: Level,
    pub ssr_quality: Level,
    pub water_quality: Level, // W4-W1: wave bands / tile waves per band (Off, Low 12, Medium 24, High 32)
    /// Final composite look (tonemapper, bloom strength, vignette, grain, grade).
    pub post: PostSettings,
    /// How render_scale < 1 is upscaled.
    pub upscaler: Upscaler,
    /// Hold `drs_target_ms` of GPU time by moving the render scale between `drs_min_scale` and `render_scale` (see drs.rs).
    /// While on, `render_scale` is the UPPER bound and the live scale is chosen by the controller.
    pub dynamic_resolution: bool,
    pub drs_target_ms: f32,
    pub drs_min_scale: f32,
}

impl RenderSettings {
    /// Lowest mip level the material sampler may use (lod_min_clamp) for the current `texture_detail`.
    pub fn texture_mip_skip(&self) -> u32 {
        match self.texture_detail {
            Level::High => 0,
            Level::Medium => 1,
            _ => 2,
        }
    }
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self::preset(QualityPreset::High)
    }
}

impl RenderSettings {
    pub fn preset(p: QualityPreset) -> Self {
        let base = Self {
            render_scale: 1.0,
            shadows: ShadowSettings { size: 2048, cascades: 3, distance: 90.0 },
            gtao_quality: Level::Medium,
            taa: true,
            bloom: true,
            clouds_quality: Level::Medium,
            fog_quality: Level::Medium,
            ssr: false,
            sharpen: 0.3,
            max_lights: 64,
            grass_density: 1.0,
            vsync: true,
            auto_exposure: true,
            viewmodel_fov_deg: 60.0,
            debug_view: DebugView::Lit,
            lod_bias: 1.0,
            min_instance_px: 1.5,
            parallax_quality: 2,
            anisotropy: 16,
            texture_detail: Level::High,
            material: MaterialSettings { macro_variation: 1.0, dust: 0.5, skirt: 0.8, ..MaterialSettings::default() },
            contact_shadows: Level::Low,
            gi_quality: Level::Low,
            volumetric_fog_quality: Level::Medium,
            ssr_quality: Level::Low,
            water_quality: Level::High, // W4-W1
            post: PostSettings { tonemapper: Tonemapper::AgX, bloom_strength: 0.06, vignette: 0.18, grain: 0.012, contrast: 1.14, saturation: 1.10, color_grade: ColorGrade::default() },
            upscaler: Upscaler::Temporal,
            dynamic_resolution: false,
            drs_target_ms: 14.6,
            drs_min_scale: 0.75,
        };
        match p {
            QualityPreset::Low => Self {
                render_scale: 1.0, // Low is meant to run comfortably at native resolution on the iGPU
                lod_bias: 0.6,
                min_instance_px: 3.0,
                material: MaterialSettings { macro_variation: 0.7, dust: 0.0, skirt: 0.5, ..MaterialSettings::default() },
                parallax_quality: 0,
                anisotropy: 4,
                texture_detail: Level::Medium,
                contact_shadows: Level::Off,
                gi_quality: Level::Off,
                volumetric_fog_quality: Level::Off,
                ssr_quality: Level::Off,
                water_quality: Level::Low, // W4-W1
                shadows: ShadowSettings { size: 1024, cascades: 2, distance: 45.0 },
                gtao_quality: Level::Off,
                bloom: false,
                clouds_quality: Level::Low,
                fog_quality: Level::Low,
                sharpen: 0.5,
                max_lights: 24,
                grass_density: 0.4,
                drs_min_scale: 0.6,
                ..base
            },
            QualityPreset::Medium => Self {
                render_scale: 0.80,
                upscaler: Upscaler::Temporal,
                sharpen: 0.38,
                lod_bias: 0.85,
                min_instance_px: 2.0,
                material: MaterialSettings { macro_variation: 0.9, dust: 0.5, skirt: 0.7, ..MaterialSettings::default() },
                parallax_quality: 1,
                anisotropy: 8,
                contact_shadows: Level::Off,
                gi_quality: Level::Off,
                volumetric_fog_quality: Level::Low,
                ssr_quality: Level::Off,
                water_quality: Level::Medium, // W4-W1
                shadows: ShadowSettings { size: 2048, cascades: 2, distance: 60.0 },
                gtao_quality: Level::Low,
                clouds_quality: Level::Low,
                max_lights: 40,
                grass_density: 0.7,
                drs_min_scale: 0.60,
                ..base
            },
            // W5-10: High targets 60+ FPS @ 1920x1200 on integrated GPUs by shading at 0.80 resolution
            // (1536x960 -> 64% of the pixels) and reconstructing to the display through TAAU-lite.
            QualityPreset::High => Self {
                render_scale: 0.80,
                upscaler: Upscaler::Temporal,
                sharpen: 0.36,
                drs_min_scale: 0.65,
                volumetric_fog_quality: Level::High,
                ssr_quality: Level::High,
                ..base
            },
            // Ultra stays native (render_scale 1.0): no temporal reconstruction is needed at full resolution.
            QualityPreset::Ultra => Self {
                render_scale: 1.0,
                shadows: ShadowSettings { size: 2048, cascades: 4, distance: 130.0 },
                gtao_quality: Level::High,
                clouds_quality: Level::High,
                fog_quality: Level::High,
                ssr: true,
                sharpen: 0.20,
                lod_bias: 1.4,
                min_instance_px: 1.0,
                contact_shadows: Level::High,
                gi_quality: Level::Medium,
                volumetric_fog_quality: Level::Ultra,
                ssr_quality: Level::High,
                water_quality: Level::High, // W4-W1
                drs_min_scale: 0.85,
                ..base
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_are_monotonic_in_cost() {
        let l = RenderSettings::preset(QualityPreset::Low);
        let u = RenderSettings::preset(QualityPreset::Ultra);
        assert!(l.lod_bias < u.lod_bias && l.parallax_quality < u.parallax_quality && l.anisotropy < u.anisotropy);
        assert!(l.shadows.size < u.shadows.size);
        assert!(l.gtao_quality < u.gtao_quality);
    }
    #[test]
    fn high_preset_upscales_temporally_and_ultra_is_native() {
        let high = RenderSettings::preset(QualityPreset::High);
        let ultra = RenderSettings::preset(QualityPreset::Ultra);
        assert_eq!(high.render_scale, 0.80);
        assert_eq!(high.upscaler, Upscaler::Temporal);
        assert_eq!(ultra.render_scale, 1.0);
        // Medium follows the same temporal-upscale path; Low stays native (heavy passes are off).
        let medium = RenderSettings::preset(QualityPreset::Medium);
        assert_eq!(medium.render_scale, 0.80);
        assert_eq!(medium.upscaler, Upscaler::Temporal);
        assert_eq!(RenderSettings::preset(QualityPreset::Low).render_scale, 1.0);
    }
    #[test]
    fn debug_view_roundtrip() {
        for v in DebugView::ALL {
            assert_eq!(DebugView::parse(v.name()), Some(v));
        }
    }
}
