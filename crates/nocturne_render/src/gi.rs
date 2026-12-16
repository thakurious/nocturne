//! Bounce light from probes. OWNER: lighting.
//!
//! A probe remembers what it sees (traced once, on a worker thread, against the static scene the game hands over);
//! whenever the sun, moon or sky changes enough, the worker re-lights the remembered surfaces and the result is
//! uploaded as six irradiance colours per probe. Shading reads those instead of the single world-wide ambient
//! cube, so a wall in shade is lit by the sunlit ground beside it, rooms are dark unless light gets in, and lamps
//! spill onto what is around them. All the tracing and lighting maths is in `nocturne_trace::probes`; this file only
//! schedules it and keeps the GPU texture.
//!
//! Two nested grids: a fine one that follows the camera and a coarse one that stays put over the whole scene.
//! Moving objects receive this light but do not cast it. Until the first result arrives the old ambient is used.

use crate::types::Environment;
use glam::{UVec3, Vec3, Vec4};
use nocturne_trace::probes::{
    lamp_radiance, probe_face_clearances, relight, trace_probes, ProbeData, ProbeGrid,
    ProbeIrradiance, ProbeLamp, ProbeSun, TraceSettings,
};
use nocturne_trace::Scene;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Probes per grid along x, y, z. The texture layout and `ambient.wgsl` assume exactly these.
pub const GI_DIMS: UVec3 = UVec3::new(64, 8, 64);
pub const GI_CASCADES: usize = 2;
/// Probe spacing in metres: [near, far].
const SPACING: [f32; GI_CASCADES] = [2.0, 8.0];
/// The near grid is re-centred when the camera has moved this many probes from its centre.
const RECENTRE_PROBES: i32 = 8;

/// What the game hands over: the static scene, the colour of each surface, and the steady lamps.
pub struct GiSource {
    pub scene: Arc<Scene>,
    /// Linear surface colour by the `tag` of the instance that was hit. Missing tags count as mid grey.
    pub albedo: Vec<[f32; 3]>,
    pub lamps: Vec<ProbeLamp>,
}

impl GiSource {
    /// Build from plain scene data, so any game can supply it without this crate knowing its level format.
    /// `meshes`: positions and indices of each distinct mesh. `instances`: (mesh index, placement, surface index)
    /// for every STATIC object. `albedo`: linear colour per surface index (see [`mean_albedo`]).
    pub fn build<'a>(
        meshes: impl Iterator<Item = (&'a [[f32; 3]], &'a [u32])>,
        instances: impl Iterator<Item = (usize, glam::Mat4, usize)>,
        albedo: Vec<[f32; 3]>,
        lamps: Vec<ProbeLamp>,
    ) -> Self {
        let bvhs: Vec<nocturne_trace::MeshBvh> = meshes
            .map(|(p, i)| nocturne_trace::MeshBvh::build(p, i))
            .collect();
        let inst: Vec<nocturne_trace::Instance> = instances
            .map(|(m, t, a)| nocturne_trace::Instance {
                mesh: m as u32,
                world_from_local: t,
                tag: a as u32,
            })
            .collect();
        Self {
            scene: Arc::new(Scene::build(bvhs, &inst)),
            albedo,
            lamps,
        }
    }
}

/// Average linear colour of an albedo texture (sRGB or linear RGBA8) times a base colour: what the surface
/// reflects on average, which is all that bounce light needs.
pub fn mean_albedo(tex: &nocturne_core::TextureData, base_color: [f32; 4]) -> [f32; 3] {
    let srgb = matches!(tex.kind, nocturne_core::TextureKind::Srgb);
    let to_lin = |v: u8| {
        let x = v as f32 / 255.0;
        if !srgb {
            x
        } else if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    let n = (tex.pixels.len() / 4).max(1);
    let step = (n / 4096).max(1);
    let (mut sum, mut cnt) = ([0f32; 3], 0f32);
    for px in tex.pixels.chunks_exact(4).step_by(step) {
        for c in 0..3 {
            sum[c] += to_lin(px[c]);
        }
        cnt += 1.0;
    }
    if cnt == 0.0 {
        return [
            0.45 * base_color[0],
            0.45 * base_color[1],
            0.45 * base_color[2],
        ];
    }
    [0, 1, 2].map(|c| (sum[c] / cnt * base_color[c]).clamp(0.0, 0.95))
}

#[derive(Clone, Copy)]
struct Lighting {
    sun_dir: Vec3,
    sun: Vec3,
    zenith: Vec3,
    horizon: Vec3,
    ground: Vec3,
}

impl Lighting {
    fn of(env: &Environment) -> Self {
        Self {
            sun_dir: env.sun_dir.normalize_or_zero(),
            sun: env.sun_illuminance,
            zenith: env.sky_zenith,
            horizon: env.sky_horizon,
            ground: env.ground_ambient,
        }
    }
    /// Same sky as `ambient_radiance` in ambient.wgsl with zero roughness, so bounce light and reflections agree.
    fn sky(&self, d: Vec3) -> Vec3 {
        let up = d.y.clamp(0.0, 1.0);
        let sky = self.horizon.lerp(self.zenith, up.powf(0.45));
        let t = ((d.y + 0.03) / 0.06).clamp(0.0, 1.0);
        self.ground.lerp(sky, t * t * (3.0 - 2.0 * t))
    }
    fn differs(&self, o: &Lighting) -> bool {
        let lum = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let rel = |a: Vec3, b: Vec3| (lum(a) - lum(b)).abs() > 0.03 * lum(a).max(lum(b)).max(1e-6);
        self.sun_dir.dot(o.sun_dir) < 0.99997
            || rel(self.sun, o.sun)
            || rel(self.zenith, o.zenith)
            || rel(self.horizon, o.horizon)
    }
}

enum Job {
    Trace { cascade: usize, grid: ProbeGrid },
    Relight { cascade: usize, light: Lighting },
}

struct Done {
    cascade: usize,
    grid: ProbeGrid,
    /// `None` after a trace (nothing to show yet), the irradiance after a re-light.
    irradiance: Option<Vec<[Vec3; 6]>>,
    /// Per-probe axis-face clearances for DDGI thin-wall visibility (0 = invalid probe inside solid).
    clearances: Option<Vec<[f32; 6]>>,
}

fn worker(source: GiSource, jobs: Receiver<Job>, done: Sender<Done>) {
    let threads = std::env::var("NOCTURNE_MAX_THREADS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(3)
        .clamp(1, 8)
        .saturating_sub(1)
        .max(1);
    let mut data: [Option<(ProbeData, Vec<Vec3>)>; GI_CASCADES] = [None, None];
    let mut face_clearances: [Option<Vec<[f32; 6]>>; GI_CASCADES] = [None, None];
    let mut last: [Option<ProbeIrradiance>; GI_CASCADES] = [None, None];
    let albedo = |h: &nocturne_trace::Hit| {
        source
            .albedo
            .get(h.tag as usize)
            .copied()
            .unwrap_or([0.45, 0.42, 0.38])
    };
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Trace { cascade, grid } => {
                let settings = TraceSettings {
                    threads,
                    max_distance: if cascade == 0 { 120.0 } else { 400.0 },
                    ..Default::default()
                };
                let d = trace_probes(&source.scene, grid, &settings, &albedo);
                let clearances = probe_face_clearances(&d);
                let lamps = lamp_radiance(&source.scene, &d, &source.lamps, threads);
                data[cascade] = Some((d, lamps));
                face_clearances[cascade] = Some(clearances.clone());
                last[cascade] = None;
                if done
                    .send(Done {
                        cascade,
                        grid,
                        irradiance: None,
                        clearances: Some(clearances),
                    })
                    .is_err()
                {
                    return;
                }
            }
            Job::Relight { cascade, light } => {
                let Some((d, lamps)) = &data[cascade] else {
                    continue;
                };
                let sky = |dir: Vec3| light.sky(dir);
                let sun = ProbeSun {
                    dir: light.sun_dir,
                    illuminance: light.sun,
                    sky: &sky,
                };
                // Light that has already bounced comes from this grid's own last result, or (for the fine grid's
                // first result) from the coarse grid, so the first picture already has more than one bounce.
                let prev =
                    last[cascade]
                        .as_ref()
                        .or(if cascade == 0 { last[1].as_ref() } else { None });
                let r = relight(&source.scene, d, &sun, lamps, prev, threads);
                let e = r.e.clone();
                last[cascade] = Some(r);
                if done
                    .send(Done {
                        cascade,
                        grid: d.grid,
                        irradiance: Some(e),
                        clearances: face_clearances[cascade].clone(),
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

struct Cascade {
    /// Grid whose data is on the GPU (`None` until the first upload).
    shown: Option<ProbeGrid>,
    /// Grid the worker holds traced data for.
    traced: Option<ProbeGrid>,
    lit_with: Option<Lighting>,
    /// Extra re-lights still owed after a change, so light settles over several bounces.
    settle: u32,
}

pub struct GiVolume {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    cascades: [Cascade; GI_CASCADES],
    jobs: Option<Sender<Job>>,
    done: Option<Receiver<Done>>,
    busy: bool,
    centre: Vec3,
    staging: Vec<u16>,
    /// 0 until any data is shown, then eased to 1 so the change from the old ambient is not a pop.
    weight: f32,
    enabled: bool,
}

/// IEEE half float from f32 (round to nearest; values beyond the range clamp).
fn f16(v: f32) -> u16 {
    let v = v.clamp(0.0, 65000.0);
    let b = v.to_bits();
    let e = ((b >> 23) & 0xff) as i32 - 127 + 15;
    let m = b & 0x7f_ffff;
    if v == 0.0 || e <= 0 {
        // Subnormal halves: enough precision for light levels down to about 6e-5.
        let f = (v * 16_777_216.0).round() as u32; // v / 2^-24
        return f.min(0x3ff) as u16;
    }
    let half = ((e as u32) << 10) | (m >> 13);
    (half + ((m >> 12) & 1)) as u16
}

/// Grid placement for a cascade around `focus` (falling back to `centre` if `focus` is non-finite).
/// Both cascades follow focus in XZ and Y: Cascade 0 snaps in 16 m XZ / 4 m Y steps and Cascade 1 in 64 m XZ /
/// 16 m Y steps, each shifted down by 2.5 probe spacings so the near layers stay below the eye.
fn grid_for_focus(cascade: usize, focus: Vec3, centre: Vec3) -> ProbeGrid {
    let s = SPACING[cascade];
    let half = GI_DIMS.as_vec3() * 0.5;
    let f = if focus.is_finite() { focus } else { centre };
    let step_xz = s * RECENTRE_PROBES as f32;
    let step_y = if cascade == 0 { 4.0 } else { 16.0 };
    let c = Vec3::new(
        (f.x / step_xz).round() * step_xz,
        (f.y / step_y).round() * step_y,
        (f.z / step_xz).round() * step_xz,
    );
    let origin = Vec3::new(c.x - half.x * s, c.y - 2.5 * s, c.z - half.z * s);
    ProbeGrid {
        origin,
        spacing: Vec3::splat(s),
        dims: GI_DIMS,
    }
}

impl GiVolume {
    pub fn new(device: &wgpu::Device) -> Self {
        let size = wgpu::Extent3d {
            width: 6 * GI_DIMS.x,
            height: GI_CASCADES as u32 * GI_DIMS.y,
            depth_or_array_layers: GI_DIMS.z,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gi probe irradiance"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let c = || Cascade {
            shown: None,
            traced: None,
            lit_with: None,
            settle: 0,
        };
        Self {
            texture,
            view,
            cascades: [c(), c()],
            jobs: None,
            done: None,
            busy: false,
            centre: Vec3::ZERO,
            staging: Vec::new(),
            weight: 0.0,
            enabled: true,
        }
    }

    /// Start (or replace) the scene that bounce light is computed from. `None` turns it off.
    pub fn set_source(&mut self, source: Option<GiSource>) {
        self.jobs = None; // dropping the sender ends the old worker after its current job
        self.done = None;
        self.busy = false;
        self.weight = 0.0;
        for c in &mut self.cascades {
            *c = Cascade {
                shown: None,
                traced: None,
                lit_with: None,
                settle: 0,
            };
        }
        let Some(source) = source else { return };
        let (mn, mx) = source.scene.bounds();
        self.centre = (mn + mx) * 0.5;
        let (jt, jr) = channel();
        let (dt, dr) = channel();
        if std::thread::Builder::new()
            .name("nocturne-gi".into())
            .spawn(move || worker(source, jr, dt))
            .is_ok()
        {
            self.jobs = Some(jt);
            self.done = Some(dr);
        }
    }

    fn grid_for(&self, cascade: usize, focus: Vec3) -> ProbeGrid {
        grid_for_focus(cascade, focus, self.centre)
    }

    /// Translate every grid origin (shown and in-flight/traced) when the game shifts its floating render origin.
    /// `delta` is how far render-space coordinates moved (old origin minus new origin), so probe lighting stays
    /// locked to the same world geometry instead of sliding across it.
    pub fn shift_origin(&mut self, delta: Vec3) {
        if !delta.is_finite() {
            return;
        }
        self.centre += delta;
        for c in &mut self.cascades {
            if let Some(g) = &mut c.shown {
                g.origin += delta;
            }
            if let Some(g) = &mut c.traced {
                g.origin += delta;
            }
        }
    }

    /// Call once per frame. Collects finished work, uploads it, and hands the worker its next job.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        camera: Vec3,
        env: &Environment,
        enabled: bool,
        dt: f32,
    ) {
        let any_shown = self.cascades.iter().any(|c| c.shown.is_some());
        // Fade in when the first data arrives. Switching the setting off takes effect at once (and back on at the
        // weight already reached), so an alternating on/off benchmark measures the real cost of the lookups.
        self.enabled = enabled;
        if any_shown {
            self.weight += (1.0 - self.weight) * (1.0 - (-dt.clamp(0.0, 0.25) * 2.5).exp());
            if self.weight > 0.996 {
                self.weight = 1.0;
            }
        }
        let (Some(jobs), Some(done)) = (self.jobs.clone(), self.done.as_ref()) else {
            return;
        };
        let mut finished = Vec::new();
        while let Ok(d) = done.try_recv() {
            finished.push(d);
        }
        for d in finished {
            self.busy = false;
            let c = &mut self.cascades[d.cascade];
            match d.irradiance {
                None => {
                    c.traced = Some(d.grid);
                    c.lit_with = None;
                    c.settle = 2;
                }
                Some(e) => {
                    if c.traced == Some(d.grid) {
                        c.shown = Some(d.grid);
                        let clearances = d.clearances.as_deref().unwrap_or(&[]);
                        Self::upload(
                            queue,
                            &self.texture,
                            &mut self.staging,
                            d.cascade,
                            &e,
                            clearances,
                        );
                    }
                }
            }
        }
        if !enabled || self.busy {
            return;
        }
        let light = Lighting::of(env);
        // Re-trace any cascade that has no data or whose grid has moved, near cascade first so close lighting
        // settles fastest (both cascades follow the focus, including vertically on hillsides).
        let mut job = None;
        for ci in [0usize, 1] {
            let want = self.grid_for(ci, camera);
            let c = &mut self.cascades[ci];
            if c.traced != Some(want) {
                job = Some(Job::Trace {
                    cascade: ci,
                    grid: want,
                });
                break;
            }
        }
        if job.is_none() {
            for ci in [0usize, 1] {
                let c = &mut self.cascades[ci];
                let stale = c.lit_with.map_or(true, |l| l.differs(&light));
                if stale || c.settle > 0 {
                    if stale {
                        c.settle = c.settle.max(1);
                    } else {
                        c.settle -= 1;
                    }
                    c.lit_with = Some(light);
                    job = Some(Job::Relight { cascade: ci, light });
                    break;
                }
            }
        }
        if let Some(j) = job {
            self.busy = jobs.send(j).is_ok();
        }
    }

    fn upload(
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        staging: &mut Vec<u16>,
        cascade: usize,
        e: &[[Vec3; 6]],
        clearances: &[[f32; 6]],
    ) {
        let (w, h, d) = (
            6 * GI_DIMS.x as usize,
            GI_DIMS.y as usize,
            GI_DIMS.z as usize,
        );
        staging.clear();
        staging.resize(w * h * d * 4, 0);
        let grid = ProbeGrid {
            origin: Vec3::ZERO,
            spacing: Vec3::ONE,
            dims: GI_DIMS,
        };
        for k in 0..d {
            for j in 0..h {
                for i in 0..GI_DIMS.x as usize {
                    let pi = grid.index(i as u32, j as u32, k as u32);
                    let p = &e[pi];
                    let probe_clearance = clearances.get(pi);
                    for (f, c) in p.iter().enumerate() {
                        let o = ((k * h + j) * w + f * GI_DIMS.x as usize + i) * 4;
                        staging[o] = f16(c.x);
                        staging[o + 1] = f16(c.y);
                        staging[o + 2] = f16(c.z);
                        staging[o + 3] = f16(probe_clearance.map_or(0.0, |cl| cl[f]));
                    }
                }
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: (cascade * h) as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(staging),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((w * 8) as u32),
                rows_per_image: Some(h as u32),
            },
            wgpu::Extent3d {
                width: w as u32,
                height: h as u32,
                depth_or_array_layers: d as u32,
            },
        );
    }

    /// For the globals block: world position of probe (0, 0, 0) and the spacing of each grid (w = 0 when that grid
    /// has nothing to show), and the overall blend weight.
    pub fn uniforms(&self) -> ([Vec4; GI_CASCADES], f32) {
        let mut o = [Vec4::ZERO; GI_CASCADES];
        for (i, c) in self.cascades.iter().enumerate() {
            if let Some(g) = c.shown {
                o[i] = g.origin.extend(g.spacing.x);
            }
        }
        (o, if self.enabled { self.weight } else { 0.0 })
    }

    /// True while a trace or re-light is still owed or running (captures wait for this to settle).
    pub fn pending(&self) -> bool {
        self.jobs.is_some()
            && (self.busy
                || self
                    .cascades
                    .iter()
                    .any(|c| c.shown.is_none() || c.settle > 0 || c.lit_with.is_none()))
    }
}

#[cfg(test)]
mod tests {
    use super::{f16, grid_for_focus, GI_DIMS};
    use glam::Vec3;

    #[test]
    fn grid_for_tracks_vertical_focus_for_both_cascades() {
        let focus = Vec3::new(12.0, 85.0, -34.0);
        for cascade in 0..2 {
            let g = grid_for_focus(cascade, focus, Vec3::ZERO);
            let max_y = g.origin.y + g.spacing.y * (GI_DIMS.y - 1) as f32;
            assert!(
                g.origin.y > 0.0,
                "cascade {cascade} origin.y {} stuck near ground",
                g.origin.y
            );
            assert!(
                85.0 >= g.origin.y && 85.0 <= max_y,
                "cascade {cascade} vertical range {}..{max_y} misses focus 85",
                g.origin.y
            );
            assert!(
                g.origin.y > -16.0 + 1.0,
                "cascade {cascade} must not stay hardcoded at -16 m"
            );
        }
        // Non-finite focus falls back to the supplied centre rather than producing NaN probes.
        let g = grid_for_focus(
            1,
            Vec3::new(f32::NAN, f32::NAN, f32::NAN),
            Vec3::new(5.0, 3.0, 7.0),
        );
        assert!(g.origin.is_finite());
    }
    #[test]
    fn half_floats_round_trip_light_levels() {
        // Decode a half the slow way and compare over the range light levels take (1e-4 klx to 200 klx).
        let dec = |h: u16| {
            let (e, m) = ((h >> 10) & 31, (h & 1023) as f32);
            if e == 0 {
                m * 2f32.powi(-24)
            } else {
                (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15)
            }
        };
        for v in [
            0.0f32, 1e-4, 0.003, 0.02, 0.5, 1.0, 3.14159, 19.45, 105.4, 200.0,
        ] {
            let back = dec(f16(v));
            assert!((back - v).abs() <= v * 0.001 + 4e-8, "{v} -> {back}");
        }
        assert_eq!(f16(-1.0), 0);
    }
}
