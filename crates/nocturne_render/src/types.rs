//! The frame description: everything the game hands the renderer each frame, plus handle types.
//!
//! These types are the contract between gameplay code and the renderer. All of them are defined now
//! even for passes that are still stubs (particles, decals, UI, clouds...) so the game can code against them.
//! Conventions: right-handed, +Y up, -Z forward, metres; colours linear; HDR values allowed.

use glam::{Mat4, Quat, Vec2, Vec3};
use std::ops::BitOr;
use std::sync::Arc;

pub use crate::impostor::{ImpostorBakePart, ImpostorDesc, ImpostorId, ImpostorInstance, ImpostorMeta};

/// Handle to a mesh uploaded with `Renderer::upload_mesh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshId(pub u32);
/// Handle to a material created with `Renderer::create_material`. Also its layer index in the texture arrays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MaterialId(pub u32);

/// Per-instance behaviour flags (bit set). Combine with `|`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct InstanceFlags(pub u32);

impl InstanceFlags {
    pub const NONE: Self = Self(0);
    /// Rendered into shadow maps.
    pub const CAST_SHADOW: Self = Self(1);
    /// First-person weapon: own FOV (`RenderSettings::viewmodel_fov_deg`) and compressed depth range so it never
    /// clips into world geometry. Lit normally. Not frustum culled. Its `transform` is a WORLD transform
    /// (typically camera transform * local offset).
    pub const VIEWMODEL: Self = Self(2);
    /// Skip frustum culling for this instance (huge or vertex-displaced meshes).
    pub const NO_CULL_FRUSTUM: Self = Self(4);
    /// Vertex sway driven by vertex colour alpha (weight), `Environment::wind` and `RenderFrame::time`.
    pub const WIND: Self = Self(8);
    /// Output emissive only (`tint.rgb * emissive` times the material emissive colour); no lighting.
    pub const UNLIT: Self = Self(16);

    pub fn contains(self, o: Self) -> bool {
        self.0 & o.0 == o.0
    }
}
impl BitOr for InstanceFlags {
    type Output = Self;
    fn bitor(self, r: Self) -> Self {
        Self(self.0 | r.0)
    }
}

/// One drawn object. `prev_transform` is last frame's transform (for velocity); pass `transform` again when unknown.
#[derive(Clone, Copy, Debug)]
pub struct MeshInstance {
    pub mesh: MeshId,
    pub material: MaterialId,
    pub transform: Mat4,
    pub prev_transform: Mat4,
    /// Multiplies base colour (rgb, linear). `a` is the screen-door dither fade in `[0, 1]`: `1.0` is the opaque
    /// fast path; values in `(0, 1)` discard a deterministic 4x4 Bayer pattern in both prepass and forward;
    /// `<= 0.001` is treated as culled by the CPU cull step (zero GPU work).
    pub tint: [f32; 4],
    /// Multiplier on the material emissive colour (1 = as authored). For UNLIT instances this is the output brightness.
    pub emissive: f32,
    pub flags: InstanceFlags,
}

impl MeshInstance {
    pub fn new(mesh: MeshId, material: MaterialId, transform: Mat4) -> Self {
        Self {
            mesh,
            material,
            transform,
            prev_transform: transform,
            tint: [1.0; 4],
            emissive: 1.0,
            flags: InstanceFlags::CAST_SHADOW,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub pos: Vec3,
    /// Orientation; camera looks down its local -Z with +Y up.
    pub rot: Quat,
    /// Vertical field of view, radians.
    pub fov_y: f32,
    /// Near plane, metres (infinite far plane, reverse-Z).
    pub near: f32,
}

impl Camera {
    pub fn new(pos: Vec3, rot: Quat, fov_y: f32) -> Self {
        Self { pos, rot, fov_y, near: 0.05 }
    }
    pub fn look_at(eye: Vec3, target: Vec3, fov_y: f32) -> Self {
        let m = crate::math::look_at_rh(eye, target, Vec3::Y).inverse();
        let (_, rot, _) = m.to_scale_rotation_translation();
        Self { pos: eye, rot, fov_y, near: 0.05 }
    }
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.rot, self.pos).inverse()
    }
    pub fn forward(&self) -> Vec3 {
        self.rot * Vec3::NEG_Z
    }
    pub fn right(&self) -> Vec3 {
        self.rot * Vec3::X
    }
    pub fn up(&self) -> Vec3 {
        self.rot * Vec3::Y
    }
    /// Reverse-Z infinite projection (near -> depth 1, infinity -> depth 0). `aspect` = width / height.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        crate::math::perspective_infinite_reverse_rh(self.fov_y, aspect, self.near)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Point,
    /// Cone around `dir` (unit); full intensity inside `inner`, zero outside `outer` (both half-angles, radians).
    Spot { dir: Vec3, inner: f32, outer: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub pos: Vec3,
    /// Influence radius, metres. Contribution fades smoothly to exactly zero at this distance.
    pub radius: f32,
    /// Linear colour.
    pub color: [f32; 3],
    /// Luminous-intensity-like scale: irradiance at distance d is `color * intensity / d^2` (times the radius window).
    pub intensity: f32,
    pub kind: LightKind,
    pub casts_shadow: bool,
}

impl Light {
    pub fn point(pos: Vec3, color: [f32; 3], intensity: f32, radius: f32) -> Self {
        Self { pos, radius, color, intensity, kind: LightKind::Point, casts_shadow: false }
    }
    pub fn spot(pos: Vec3, dir: Vec3, inner: f32, outer: f32, color: [f32; 3], intensity: f32, radius: f32) -> Self {
        Self { pos, radius, color, intensity, kind: LightKind::Spot { dir: dir.normalize_or_zero(), inner, outer }, casts_shadow: false }
    }
}

/// Particle blending/shape family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ParticleKind {
    /// Soft alpha-blended smoke/dust (premultiplied alpha friendly).
    Smoke = 0,
    /// Additive glow / spark.
    Additive = 1,
    /// Stretched along `axis` for `length` metres (tracers, sparks).
    Stretched = 2,
}

#[derive(Clone, Copy, Debug)]
pub struct ParticleSprite {
    pub pos: Vec3,
    /// World size (diameter), metres.
    pub size: f32,
    pub rotation: f32,
    /// Linear HDR colour, premultiplied-alpha friendly.
    pub color: [f32; 4],
    pub kind: ParticleKind,
    /// Which procedural shape: 0 = volumetric puff (smoke / dust / fire body, drawn into the half-resolution
    /// soft layer), 1 = round hot glow / spark dot, 2 = solid debris chip (`length` = aspect ratio, 0 = 1),
    /// 3 = irregular muzzle / explosion flash, 4 = thin ring (shock wave).
    pub shape: u8,
    /// Depth fade distance (soft particles), metres. 0 = hard.
    pub softness: f32,
    /// Stretch axis (unit) for `Stretched`.
    pub axis: Vec3,
    /// Stretch length for `Stretched`, metres.
    pub length: f32,
    /// When true the sprite is shaded by the scene (sun + ambient cube, cheap sun-shadow test for big ones);
    /// when false it is drawn as pure emissive `color` (sparks, glows, hot cores).
    pub lit: bool,
    /// Per-particle hash seed for procedural shape variation (shared across a particle's lifetime so it does not swim).
    pub seed: u32,
    /// Life fraction 0..1. Drives the puff's animated noise (boiling) and its edge erosion (thinning out with age).
    pub age: f32,
    /// Temperature 0..1 (0 = cold, no emission). Smoke puffs with `heat > 0` glow by a blackbody ramp
    /// (white-yellow core, orange, deep red) and are black soot once it reaches 0. For `shape` 2 (debris chip) it
    /// is the chip's own glow.
    pub heat: f32,
    /// Opacity scale of the puff's body (1 = default). Dust is thin (0.3), soot-black explosion smoke thick (1.4).
    pub density: f32,
}

impl ParticleSprite {
    /// Convenience constructor with the common defaults (unlit additive spark/glow). Override fields after.
    pub fn new(pos: Vec3, size: f32, color: [f32; 4], kind: ParticleKind) -> Self {
        Self { pos, size, rotation: 0.0, color, kind, shape: 0, softness: 0.0, axis: Vec3::Y, length: 0.0, lit: false, seed: 0, age: 0.0, heat: 0.0, density: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DecalKind {
    BulletHole = 0,
    Scorch = 1,
    PlasmaBurn = 2,
}

#[derive(Clone, Copy, Debug)]
pub struct Decal {
    /// Unit-cube projector: maps the [-0.5,0.5]^3 box to world; projects along its local -Z.
    pub transform: Mat4,
    pub color: [f32; 4],
    pub kind: DecalKind,
    /// 0..1 fade (age based), multiplies alpha.
    pub fade: f32,
    pub seed: u32,
    /// What the decal is projected onto, so the procedural pattern matches (crater on concrete, punched hole on
    /// metal, splinters on wood, soft pit on sand...). Additive field (nocturne_render::types, wave 3).
    pub surface: nocturne_core::SurfaceKind,
}

impl Decal {
    pub fn new(transform: Mat4, color: [f32; 4], kind: DecalKind, surface: nocturne_core::SurfaceKind, seed: u32) -> Self {
        Self { transform, color, kind, fade: 1.0, seed, surface }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DebugLine {
    pub a: Vec3,
    pub b: Vec3,
    /// Linear colour; alpha unused (lines are opaque, depth tested without writing).
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTexture {
    /// 1x1 white texel: flat-coloured geometry.
    Solid,
    /// The glyph atlas (R8 coverage). Provided by the UI engineer.
    FontAtlas,
}

/// Immediate-mode UI vertex. `pos` is in OUTPUT pixels, origin top-left, +Y down.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct UiVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    /// sRGB-encoded RGBA bytes.
    pub color: [u8; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct UiCmd {
    /// Range into `UiDrawList::indices`.
    pub index_start: u32,
    pub index_count: u32,
    /// Scissor rectangle in output pixels: x, y, w, h.
    pub clip: [u32; 4],
    pub texture: UiTexture,
}

#[derive(Clone, Debug, Default)]
pub struct UiDrawList {
    pub vertices: Vec<UiVertex>,
    pub indices: Vec<u32>,
    pub commands: Vec<UiCmd>,
}

impl UiDrawList {
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.commands.clear();
    }
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// World lighting/atmosphere state. All radiometric values are scene-linear.
///
/// Units (docs/WAVE2.md section 4): illuminance in kilolux, radiance in kilonits. A white diffuse surface lit head-on
/// by illuminance E has radiance E/pi. `sun_dir` / `sun_illuminance` describe the KEY directional light: the sun by day,
/// the moon at night. Build with `Environment::at_time(hours)` (the lighting model) and then override fields.
/// With `exposure_bias` 0 the post pass maps radiance 1.0 to roughly mid-grey-plus; golden-hour defaults
/// use illuminance ~6.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// Unit vector pointing TOWARDS the sun.
    pub sun_dir: Vec3,
    /// Linear RGB illuminance on a surface facing the sun.
    pub sun_illuminance: Vec3,
    /// Placeholder-sky / ambient hemisphere colours (linear radiance). The atmosphere engineer may
    /// ignore or recompute these.
    pub sky_zenith: Vec3,
    pub sky_horizon: Vec3,
    pub ground_ambient: Vec3,
    /// 0..1.
    pub cloud_coverage: f32,
    /// World-space wind velocity on the XZ plane, m/s (x = world X, y = world Z).
    pub wind: Vec2,
    /// Exponential fog density per metre (placeholder fog; the atmosphere pass owns the real model).
    pub fog_density: f32,
    /// Exposure compensation in stops (positive = brighter).
    pub exposure_bias: f32,
    pub time_of_day_hours: f32,
    /// Direction TOWARDS the real sun (may be below the horizon). `sun_dir` above is the KEY light instead.
    pub celestial_sun_dir: Vec3,
    /// Sun illuminance above the atmosphere, klx (white). The sky model scales its radiance by this.
    pub sun_outer_illuminance: f32,
    /// Direction TOWARDS the moon.
    pub moon_dir: Vec3,
    /// Moonlight at ground level, klx RGB (zero by day).
    pub moon_illuminance: Vec3,
    /// Uniform extra ambient irradiance, klx RGB (night fill so shadows keep form).
    pub ambient_fill: Vec3,
    /// Exposure the lighting model wants for this time of day, EV100.
    pub ev100: f32,
    /// 1 in full daylight, 0 at night.
    pub day: f32,
    /// Ambient irradiance (klx RGB) on surfaces facing +X, -X, +Y, -Y, +Z, -Z (sky dome + ground bounce + night fill).
    pub ambient_cube: [Vec3; 6],
    /// Linear RGB tint of generic horizon glow / light-pollution scatter (smoky teal-cyan or sodium-amber for a
    /// metropolis, warm dust for a desert kingdom). `Vec3::ZERO` (default) disables all horizon-glow effects so
    /// existing outdoor scenes render unchanged.
    pub horizon_glow_color: Vec3,
    /// Strength of the horizon glow (0.0 = off). Positive values lift the lower sky dome near the horizon, dissolve
    /// distant geometry into glowing haze, and under-illuminate low overcast clouds from below. The glow is applied
    /// as a display-referred additive radiance target divided by the frame exposure, so the look is consistent from
    /// moonless night to dusk; typical moody night-city values are 0.15 to 0.5.
    pub horizon_glow_intensity: f32,
    /// Angular elevation decay of the horizon glow in 1/radians (typical 3.0 to 6.0; larger = tighter band).
    pub horizon_glow_falloff: f32,
    /// Scales the ambient sky/urban fill scatter inside the volumetric fog pass. Default 1.0 preserves existing
    /// scenes; tuning it down to 0.15..0.35 at night keeps unlit air/alcoves deep dark while spot/point light
    /// cones stay richly visible. (Ambient floor only: direct light in-scatter is untouched.)
    pub volumetric_ambient_scale: f32,
}

impl Default for Environment {
    fn default() -> Self {
        Self::at_time(16.8)
    }
}

impl Environment {
    /// Cheap analytic day cycle used until the atmosphere pass exists. Sun rises at 06:00, peaks at 12:00,
    /// sets at 18:00; slightly south-tilted arc. Golden hour is around 17.5.
    pub fn at_time(hours: f32) -> Self {
        let h = hours.rem_euclid(24.0);
        let l = crate::lighting::SkyLight::at_time(h);
        // Placeholder sky colours for the analytic sky / hemisphere ambient (the atmosphere pass replaces these):
        // radiance in kilonits derived from the model's sky illuminance.
        // Radiances (kilonits) for the specular ambient: zenith, horizon and the lit ground, from the same dome
        // model the ambient cube integrates.
        let scale = crate::lighting::dome_scale(&l);
        let zenith = crate::lighting::dome_radiance(&l, Vec3::Y, scale);
        let away = Vec3::new(-l.sun_dir.x, 0.0, -l.sun_dir.z).normalize_or_zero();
        let side = Vec3::new(away.z, 0.02, -away.x).normalize_or_zero();
        let horizon = crate::lighting::dome_radiance(&l, if side == Vec3::ZERO { Vec3::X } else { side }, scale);
        let ground = crate::lighting::ground_radiance(&l);
        Self {
            sun_dir: l.key_dir,
            sun_illuminance: l.key_illuminance,
            sky_zenith: zenith,
            sky_horizon: horizon,
            ground_ambient: ground,
            cloud_coverage: 0.35,
            wind: Vec2::new(3.0, 1.0),
            fog_density: 0.0006,
            exposure_bias: 0.0,
            time_of_day_hours: h,
            celestial_sun_dir: l.sun_dir,
            sun_outer_illuminance: crate::lighting::SUN_OUTER_KLX,
            moon_dir: l.moon_dir,
            moon_illuminance: l.moon_illuminance,
            ambient_fill: l.ambient_fill,
            ev100: l.ev100,
            day: l.day,
            ambient_cube: l.ambient_cube,
            horizon_glow_color: Vec3::ZERO,
            horizon_glow_intensity: 0.0,
            horizon_glow_falloff: 4.0,
            volumetric_ambient_scale: 1.0,
        }
    }
}

/// One body of water (wave 4). The still surface is the horizontal plane `y = level`; waves displace it.
/// Drawn by `passes/water.rs` after the opaque scene and before sky/fog, so fog, TAA and particles treat the
/// surface like any other geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterBody {
    /// World height of the still surface, metres.
    pub level: f32,
    /// Extent on the XZ plane: centre and half-size, metres. `half_extent = Vec2::INFINITY` means open water to the horizon.
    pub center: Vec2,
    pub half_extent: Vec2,
    /// 0 = mirror calm, 1 = the full sea state for the current wind (`Environment::wind`). Ponds: 0.03 to 0.2.
    pub wave_scale: f32,
    /// Depth of the bed below `level`, metres: used for wave speed (shallow water is slower) where no geometry says otherwise.
    pub depth: f32,
    /// Light absorbed per metre of water, per linear RGB channel (1/m). Clear water is about (0.45, 0.09, 0.06).
    pub absorption: Vec3,
    /// Light scattered back toward the viewer per metre (1/m), linear RGB. Larger = murkier.
    pub scattering: Vec3,
}

impl WaterBody {
    /// Clear, fairly calm water of the given size: a reservoir or pond.
    pub fn pond(level: f32, center: Vec2, half_extent: Vec2, depth: f32) -> Self {
        Self { level, center, half_extent, wave_scale: 0.08, depth, absorption: Vec3::new(0.45, 0.09, 0.06), scattering: Vec3::new(0.004, 0.012, 0.010) }
    }
    /// Open sea to the horizon.
    pub fn ocean(level: f32) -> Self {
        Self { level, center: Vec2::ZERO, half_extent: Vec2::INFINITY, wave_scale: 1.0, depth: 200.0, absorption: Vec3::new(0.38, 0.07, 0.04), scattering: Vec3::new(0.002, 0.008, 0.012) }
    }
}

/// Camera-centred 2D land-cover / grass data map. Covers `[origin_xz .. origin_xz + span_m]` on the XZ plane,
/// sampled bilinearly by the toroidal grass pass at each world-locked blade anchor. All colour channels are
/// LINEAR unorm8 values (matching scene vertex colours, not sRGB-encoded), so the renderer can sample them
/// directly in linear-light shading.
///
/// The CPU generator owns this struct and bumps `revision` when any texel changes; the GPU re-uploads the
/// three small textures only when `revision` (or the map identity/size) changes.
#[derive(Clone, Debug, Default)]
pub struct GrassPatchData {
    /// Edge length in texels; must be a power of two (128 or 256 recommended).
    pub map_size: u32,
    /// World/render-space XZ coordinate of the SW corner of the data map, metres.
    pub origin_xz: [f32; 2],
    /// Metres covered by the data map (`origin .. origin + span_m`); should be larger than `2 * radius_m`
    /// so the toroidal grass window always samples inside the map with a margin.
    pub span_m: f32,
    /// Per texel, row-major `map_size * map_size`: `[ground_y, density 0..1, blade_height_m, blade_width_m]`.
    pub height_density: Vec<[f32; 4]>,
    /// Per texel: `[base_r, base_g, base_b, wind_bend_unorm8]` (linear base colour, wind bend 0..255 = 0..1).
    pub color_wind: Vec<[u8; 4]>,
    /// Per texel: `[tip_r, tip_g, tip_b, 255]` (linear tip colour; alpha reserved).
    pub tip_color: Vec<[u8; 4]>,
    /// Bumped whenever the map contents change; the GPU re-uploads only when this changes.
    pub revision: u64,
}

impl GrassPatchData {
    /// Allocate an empty patch of `map_size` x `map_size` texels (zero height/density, black colours).
    pub fn new(map_size: u32, origin_xz: [f32; 2], span_m: f32) -> Self {
        let n = map_size.saturating_mul(map_size) as usize;
        Self {
            map_size,
            origin_xz,
            span_m,
            height_density: vec![[0.0; 4]; n],
            color_wind: vec![[0; 4]; n],
            tip_color: vec![[0, 0, 0, 255]; n],
            revision: 0,
        }
    }
}

/// Toroidal, world-locked GPU Bézier grass field. `passes/grass.rs` keeps `grid_n * grid_n` persistent jittered
/// anchors; the vertex shader wraps each anchor around `center_xz` with a toroidal period `S = 2 * radius_m`
/// (floor-based modulo, so anchors stay world-locked until the wrap boundary, then jump one period behind the
/// smooth outer fade). Moving `center_xz` only updates uniforms: no vertex uploads, no buffer reallocation.
#[derive(Clone, Debug)]
pub struct GrassField {
    /// Radius of the drawn grass window in metres; toroidal square side `S = 2 * radius_m`.
    pub radius_m: f32,
    /// Anchors per axis: `grid_n * grid_n` blades (default 224 -> 50,176 blades); clamped to `32..=320` by the pass.
    pub grid_n: u32,
    /// Render-space XZ centre of the toroidal window (normally the camera XZ).
    pub center_xz: [f32; 2],
    /// Land-cover data map sampled by the shader; `None` draws nothing.
    pub patch: Option<Arc<GrassPatchData>>,
}

impl Default for GrassField {
    fn default() -> Self {
        Self { radius_m: 55.0, grid_n: 224, center_xz: [0.0, 0.0], patch: None }
    }
}

static EMPTY_UI: UiDrawList = UiDrawList { vertices: Vec::new(), indices: Vec::new(), commands: Vec::new() };

/// Everything the renderer needs for one frame. Borrowed; the renderer copies what it needs.
pub struct RenderFrame<'a> {
    pub camera: Camera,
    /// Render time in seconds (drives wind and shader animation).
    pub time: f32,
    pub dt: f32,
    pub env: Environment,
    pub instances: &'a [MeshInstance],
    pub lights: &'a [Light],
    pub particles: &'a [ParticleSprite],
    pub decals: &'a [Decal],
    pub lines: &'a [DebugLine],
    pub ui: &'a UiDrawList,
    /// Bodies of water to draw this frame (empty = the water pass costs nothing).
    pub water: &'a [WaterBody],
    /// Optional GPU toroidal Bézier grass field (`None` = the grass pass costs nothing).
    pub grass: Option<&'a GrassField>,
    /// Baked hemisphere octahedral impostor instances (empty = the impostor pass costs nothing).
    pub impostors: &'a [ImpostorInstance],
}

impl<'a> RenderFrame<'a> {
    /// Frame with every optional list empty, no grass and no impostors; set the fields you need.
    pub fn new(camera: Camera, env: Environment) -> Self {
        Self { camera, env, ..Default::default() }
    }
}

impl<'a> Default for RenderFrame<'a> {
    fn default() -> Self {
        Self {
            camera: Camera { pos: Vec3::ZERO, rot: Quat::IDENTITY, fov_y: 1.0, near: 0.05 },
            time: 0.0,
            dt: 1.0 / 60.0,
            env: Environment::default(),
            instances: &[],
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &EMPTY_UI,
            water: &[],
            grass: None,
            impostors: &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaterialKind {
    Standard,
    /// Blends three other materials' texture layers by vertex colour rgb (r, g, b = weights, normalised in
    /// the shader). Always triplanar, with height-based blend sharpening (ORM alpha = height).
    Terrain { layers: [MaterialId; 3] },
    /// Reflective architectural curtain-wall / window glass with analytical 3D ray-box
    /// interior parallax rooms behind dark tinted glass and crisp structural mullions.
    InteriorGlass {
        /// Room depth relative to one UV cell (typical 0.65..1.25).
        room_depth: f32,
        /// Fraction of rooms with interior lights turned on (0.0..1.0, typical 0.24..0.32).
        lit_ratio: f32,
        /// Border mullion width as fraction of one UV cell (typical 0.05..0.11).
        mullion_width: f32,
    },
}

pub struct MaterialDesc<'a> {
    pub albedo: &'a nocturne_core::TextureData,
    pub normal: &'a nocturne_core::TextureData,
    pub orm: &'a nocturne_core::TextureData,
    /// Linear, multiplies albedo texture (and instance tint).
    pub base_color: [f32; 4],
    /// Multiplies ORM.g (1.0 = use the texture as authored).
    pub roughness: f32,
    /// Multiplies ORM.b.
    pub metallic: f32,
    pub emissive: [f32; 3],
    /// Texture repeats per UV unit (or per metre when triplanar).
    pub uv_scale: f32,
    /// World-space triplanar projection (static geometry; slides on moving objects).
    pub triplanar: bool,
    pub kind: MaterialKind,
    /// Parallax depth in texture-uv units (0 = no parallax for this material). ORM alpha is the height map
    /// (0.5 = mean surface). Typical 0.02 to 0.06. Gated by `RenderSettings::parallax_quality`.
    pub height_scale: f32,
    /// Repeats of the shared fine-grain detail normal/roughness layer per uv unit (per metre when triplanar).
    pub detail_scale: f32,
    /// 0..1 strength of the detail layer (0 = off), faded out with distance.
    pub detail_strength: f32,
    /// Alpha-test cutoff: `Some(c)` draws the material as cut-out (discard where albedo alpha < c); // W4-W8
    /// `None` keeps the opaque path. // W4-W8
    pub alpha_cutoff: Option<f32>, // W4-W8
    /// Draw both triangle faces (no back-face culling, flip shading normal on back faces). // W4-W8
    pub double_sided: bool, // W4-W8
    /// Secondary top dielectric clearcoat lobe weight `0.0..=1.0` (`0.0` = off, zero extra shading cost).
    /// Attenuates the base layer by the coat Fresnel and adds a Kelemen/Smith GGX clearcoat lobe
    /// (F0 = 0.04) for two-layer car paint, lacquer, wet gloss and polished trim.
    pub clearcoat: f32,
    /// Perceptual roughness of the clearcoat lobe, clamped `0.04..=1.0` (default 0.08).
    pub clearcoat_roughness: f32,
    /// Organic subsurface wrap + backlit transmission strength `0.0..=1.0` (`0.0` = off, zero extra cost).
    /// Suited to skin, dragon wing membranes, ears, leaves and wax.
    pub subsurface: f32,
    /// Linear RGB transmission tint for the subsurface term (default warm dermal `[1.0, 0.35, 0.20]`).
    pub subsurface_color: [f32; 3],
    /// Grazing cloth/velvet Charlie sheen lobe weight `0.0..=1.0` (`0.0` = off, zero extra cost).
    pub sheen: f32,
    /// Perceptual roughness of the sheen lobe, clamped `0.08..=1.0` (default 0.5).
    pub sheen_roughness: f32,
    /// Linear RGB tint of the sheen lobe (default neutral white `[1.0, 1.0, 1.0]`).
    pub sheen_color: [f32; 3],
}

impl<'a> MaterialDesc<'a> {
    pub fn standard(albedo: &'a nocturne_core::TextureData, normal: &'a nocturne_core::TextureData, orm: &'a nocturne_core::TextureData) -> Self {
        Self {
            albedo,
            normal,
            orm,
            base_color: [1.0; 4],
            roughness: 1.0,
            metallic: 1.0,
            emissive: [0.0; 3],
            uv_scale: 1.0,
            triplanar: false,
            kind: MaterialKind::Standard,
            height_scale: 0.0,
            detail_scale: 8.0,
            detail_strength: 0.0,
            alpha_cutoff: None, // W4-W8
            double_sided: false, // W4-W8
            clearcoat: 0.0,
            clearcoat_roughness: 0.08,
            subsurface: 0.0,
            subsurface_color: [1.0, 0.35, 0.20],
            sheen: 0.0,
            sheen_roughness: 0.5,
            sheen_color: [1.0, 1.0, 1.0],
        }
    }
}

// Test hook for the two-sided cut-out transmitted-sunlight term: 0.35 by default, 0 disables it. // W4-W8
static FOLIAGE_TRANSMISSION_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3eb3_3333); // W4-W8
/// Test-only setting: multiplier for the foliage transmitted-sunlight term (default 0.35). // W4-W8
pub fn set_foliage_transmission_scale(scale: f32) { // W4-W8
    FOLIAGE_TRANSMISSION_SCALE.store(scale.max(0.0).to_bits(), std::sync::atomic::Ordering::Relaxed); // W4-W8
} // W4-W8
/// Current scale of the foliage transmitted-sunlight term. // W4-W8
pub fn foliage_transmission_scale() -> f32 { // W4-W8
    f32::from_bits(FOLIAGE_TRANSMISSION_SCALE.load(std::sync::atomic::Ordering::Relaxed)) // W4-W8
} // W4-W8
