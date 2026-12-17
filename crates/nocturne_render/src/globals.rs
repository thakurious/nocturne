//! The per-frame globals uniform (group 0, binding 0). Layout mirrors `struct Globals` in shaders/common.wgsl.

use crate::settings::RenderSettings;
use crate::types::{Camera, Environment};
use crate::weather::{WeatherState, MAX_SHELTER_BOXES};
use glam::{Mat4, Vec2, Vec3, Vec4};
use nocturne_core::Aabb;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GlobalsGpu {
    pub view: Mat4,
    pub inv_view: Mat4,
    pub proj: Mat4,
    pub inv_proj: Mat4,
    pub view_proj: Mat4,
    pub inv_view_proj: Mat4,
    pub view_proj_nj: Mat4,
    pub prev_view_proj_nj: Mat4,
    pub vm_view_proj: Mat4,
    pub vm_view_proj_nj: Mat4,
    pub prev_vm_view_proj_nj: Mat4,
    pub camera_pos: Vec4,
    pub camera_fwd: Vec4,
    pub sun_dir: Vec4,
    pub sun_illum: Vec4,
    pub sky_zenith: Vec4,
    pub sky_horizon: Vec4,
    pub ground_ambient: Vec4,
    pub wind: Vec4,
    pub render_size: Vec4,
    pub output_size: Vec4,
    pub jitter: Vec4,
    pub time: Vec4,
    pub params: [u32; 4],
    /// x parallax_quality, y contact_shadows, z gi_quality, w ssr_quality
    pub quality: [u32; 4],
    /// x pre-exposure multiplier this frame, y previous frame's, z EV100 in use, w day factor (1 day .. 0 night)
    pub exposure: Vec4,
    /// xyz direction towards the real sun, w = top-of-atmosphere illuminance (klx)
    pub celestial_sun: Vec4,
    /// xyz direction towards the moon, w = luminance of `moon_color` (klx)
    pub celestial_moon: Vec4,
    /// xyz moonlight illuminance at ground (klx RGB)
    pub moon_color: Vec4,
    /// xyz uniform ambient irradiance fill (klx RGB)
    pub ambient_fill: Vec4,
    /// Ambient irradiance (klx RGB) for normals +X, -X, +Y, -Y, +Z, -Z (fill already included).
    pub ambient_cube: [Vec4; 6],
    /// Probe grids (near, far): xyz = world position of probe (0,0,0), w = spacing in metres (0 = no data).
    pub gi_origin: [Vec4; 2],
    /// x = how much probe light replaces the global ambient (0..1); yzw unused.
    pub gi_params: Vec4,
    /// x rain intensity, y snow intensity, z wetness, w puddle level.
    pub weather: Vec4,
    /// x snow cover, y lightning flash, z track window origin X, w track window origin Z (render space).
    pub weather2: Vec4,
    /// x track window size in metres, y 1 / size, z track strength, w active (1 = tracks present).
    pub track_params: Vec4,
    /// x = number of valid shelter exclusion boxes (0..=16); yzw unused.
    pub shelter_count: [u32; 4],
    /// Up to 16 axis-aligned shelter boxes as interleaved min/max pairs (2 vec4f per box, xyz used).
    pub shelter_box: [Vec4; 2 * MAX_SHELTER_BOXES],
    /// xyz = foliage seasonal tint (linear RGB, default 1,1,1), w = storm wind gust strength 0..1.
    pub foliage_season_tint: Vec4,
    /// xyz = horizon glow color * intensity (display-referred target radiance; divide by exposure in shaders),
    /// w = angular elevation falloff (1/radians, default 4.0).
    pub horizon_glow: Vec4,
}

/// Camera matrices that survive to the next frame (previous-frame matrices for velocity).
#[derive(Clone, Copy, Debug)]
pub struct HistoryMatrices {
    pub view_proj_nj: Mat4,
    pub vm_view_proj_nj: Mat4,
    pub jitter: Vec2,
}

pub struct GlobalsInput<'a> {
    pub camera: &'a Camera,
    pub env: &'a Environment,
    pub settings: &'a RenderSettings,
    pub render_size: (u32, u32),
    pub output_size: (u32, u32),
    pub jitter: Vec2,
    pub history: Option<HistoryMatrices>,
    pub time: f32,
    pub dt: f32,
    pub frame_index: u32,
    pub light_count: u32,
    /// (current, previous) pre-exposure multipliers from the ExposureController.
    pub exposure: (f32, f32),
    /// Probe grids and blend weight from `GiVolume::uniforms`.
    pub gi: ([Vec4; 2], f32),
    /// Surface weather state for this frame.
    pub weather: WeatherState,
    /// Render-space centre of the toroidal ground-track window.
    pub track_origin_xz: Vec2,
    /// Toroidal ground-track window side in metres and strength/active flag.
    pub track_size_m: f32,
    pub track_strength: f32,
    pub track_active: bool,
    /// World-space (render-space) indoor/roof exclusion volumes; interiors stay 100% dry.
    pub shelter_boxes: &'a [Aabb],
    /// Multiplicative foliage/grass seasonal tint (linear RGB; `[1, 1, 1]` is the neutral default).
    pub foliage_season_tint: [f32; 3],
    /// Normalised storm wind gust strength `0..1` (drives stronger grass gust waves and bend).
    pub wind_gust_strength: f32,
}

impl GlobalsGpu {
    /// Returns the globals and the matrices to keep as next frame's history.
    pub fn build(i: &GlobalsInput) -> (Self, HistoryMatrices) {
        let (rw, rh) = (i.render_size.0.max(1) as f32, i.render_size.1.max(1) as f32);
        let aspect = rw / rh;
        let view = i.camera.view_matrix();
        let proj_nj = i.camera.projection(aspect);
        let jit = Mat4::from_translation(glam::Vec3::new(i.jitter.x, i.jitter.y, 0.0));
        let proj = jit * proj_nj;
        let vm_proj_nj = crate::math::perspective_infinite_reverse_rh(i.settings.viewmodel_fov_deg.to_radians().clamp(0.2, 2.5), aspect, i.camera.near);
        let vm_proj = jit * vm_proj_nj;
        let view_proj_nj = proj_nj * view;
        let vm_view_proj_nj = vm_proj_nj * view;
        let hist = i.history.unwrap_or(HistoryMatrices { view_proj_nj, vm_view_proj_nj, jitter: i.jitter });
        let fwd = i.camera.forward();
        let e = i.env;
        let w = &i.weather;
        let mut shelter_count = [0u32; 4];
        let mut shelter_box = [Vec4::ZERO; 2 * MAX_SHELTER_BOXES];
        let mut n = 0usize;
        for b in i.shelter_boxes.iter().take(MAX_SHELTER_BOXES) {
            if !b.is_valid() || !b.min.is_finite() || !b.max.is_finite() {
                continue;
            }
            shelter_box[2 * n] = Vec4::new(b.min.x, b.min.y, b.min.z, 0.0);
            shelter_box[2 * n + 1] = Vec4::new(b.max.x, b.max.y, b.max.z, 0.0);
            n += 1;
        }
        shelter_count[0] = n as u32;
        let track_size = if i.track_size_m.is_finite() && i.track_size_m > 0.0 { i.track_size_m } else { 64.0 };
        let g = Self {
            view,
            inv_view: view.inverse(),
            proj,
            inv_proj: proj.inverse(),
            view_proj: proj * view,
            inv_view_proj: (proj * view).inverse(),
            view_proj_nj,
            prev_view_proj_nj: hist.view_proj_nj,
            vm_view_proj: vm_proj * view,
            vm_view_proj_nj,
            prev_vm_view_proj_nj: hist.vm_view_proj_nj,
            camera_pos: i.camera.pos.extend(i.camera.near),
            camera_fwd: fwd.extend((i.camera.fov_y * 0.5).tan()),
            sun_dir: e.sun_dir.normalize_or_zero().extend(0.0),
            sun_illum: e.sun_illuminance.extend(1.0),
            sky_zenith: e.sky_zenith.extend(e.cloud_coverage),
            sky_horizon: e.sky_horizon.extend(e.fog_density),
            ground_ambient: e.ground_ambient.extend(e.time_of_day_hours),
            wind: Vec4::new(e.wind.x, e.wind.y, 0.0, 0.0),
            render_size: Vec4::new(rw, rh, 1.0 / rw, 1.0 / rh),
            output_size: Vec4::new(i.output_size.0 as f32, i.output_size.1 as f32, 1.0 / i.output_size.0.max(1) as f32, 1.0 / i.output_size.1.max(1) as f32),
            jitter: Vec4::new(i.jitter.x, i.jitter.y, hist.jitter.x, hist.jitter.y),
            time: Vec4::new(i.time, i.dt, i.settings.render_scale, 0.0),
            params: [i.frame_index, i.settings.debug_view as u32, i.light_count, i.settings.shadows.cascades],
            quality: [i.settings.parallax_quality as u32, i.settings.contact_shadows as u32, i.settings.gi_quality as u32, i.settings.ssr_quality as u32],
            exposure: Vec4::new(i.exposure.0, i.exposure.1, crate::lighting::ev100_from_multiplier(i.exposure.0), e.day),
            celestial_sun: e.celestial_sun_dir.normalize_or_zero().extend(e.sun_outer_illuminance),
            celestial_moon: e.moon_dir.normalize_or_zero().extend(crate::lighting::luminance(e.moon_illuminance)),
            moon_color: e.moon_illuminance.extend(0.0),
            ambient_fill: e.ambient_fill.extend(0.0),
            ambient_cube: [0, 1, 2, 3, 4, 5].map(|i| e.ambient_cube[i].extend(0.0)),
            gi_origin: i.gi.0,
            gi_params: Vec4::new(i.gi.1, 0.0, 0.0, 0.0),
            weather: Vec4::new(w.rain_intensity.clamp(0.0, 1.0), w.snow_intensity.clamp(0.0, 1.0), w.wetness.clamp(0.0, 1.0), w.puddle_level.clamp(0.0, 1.0)),
            weather2: Vec4::new(w.snow_cover.clamp(0.0, 1.0), w.lightning_flash.clamp(0.0, 1.0), i.track_origin_xz.x, i.track_origin_xz.y),
            track_params: Vec4::new(track_size, 1.0 / track_size, i.track_strength.max(0.0), if i.track_active { 1.0 } else { 0.0 }),
            shelter_count,
            shelter_box,
            foliage_season_tint: Vec4::new(
                i.foliage_season_tint[0],
                i.foliage_season_tint[1],
                i.foliage_season_tint[2],
                i.wind_gust_strength.clamp(0.0, 1.0),
            ),
            horizon_glow: {
                let intensity = if e.horizon_glow_intensity.is_finite() { e.horizon_glow_intensity.max(0.0) } else { 0.0 };
                let color = if e.horizon_glow_color.is_finite() { e.horizon_glow_color.max(Vec3::ZERO) } else { Vec3::ZERO };
                let falloff = if e.horizon_glow_falloff.is_finite() { e.horizon_glow_falloff.clamp(0.25, 16.0) } else { 4.0 };
                (color * intensity).extend(falloff)
            },
        };
        (g, HistoryMatrices { view_proj_nj, vm_view_proj_nj, jitter: i.jitter })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_is_multiple_of_16() {
        assert_eq!(std::mem::size_of::<GlobalsGpu>() % 16, 0);
        assert_eq!(std::mem::size_of::<GlobalsGpu>(), 11 * 64 + 26 * 16 + 32 + 3 * 16 + 16 + 32 * 16 + 32);
        assert_eq!(std::mem::size_of::<GlobalsGpu>(), 110 * 16);
    }
}
