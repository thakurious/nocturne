//! Preview tool: writes terrain maps, a software-rendered terrain view and material contact sheets into
//! captures/procgen/. Usage: procgen_preview [terrain|materials|all] [--size N] [--only name,name] [--fast]
use nocturne_core::{SurfaceKind, TextureData, Vec2, Vec3};
use nocturne_procgen::terrain::*;
use nocturne_procgen::texgen::kit::{self, Field, Pbr};
use nocturne_procgen::MaterialDef;
use std::time::Instant;

const OUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../captures/procgen");

fn write_png(name: &str, w: usize, h: usize, rgb: &[u8]) {
    std::fs::create_dir_all(OUT).unwrap();
    let f = std::io::BufWriter::new(std::fs::File::create(format!("{OUT}/{name}")).unwrap());
    let mut e = png::Encoder::new(f, w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(rgb).unwrap();
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}
fn lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

// ------------------------------------------------------------------------------------------------
// terrain maps
// ------------------------------------------------------------------------------------------------

fn hypso(t: f32) -> [f32; 3] {
    let stops: [(f32, [f32; 3]); 5] = [(0.0, [0.55, 0.45, 0.30]), (0.25, [0.78, 0.66, 0.45]), (0.5, [0.80, 0.52, 0.30]), (0.75, [0.70, 0.35, 0.22]), (1.0, [0.95, 0.88, 0.80])];
    for w in stops.windows(2) {
        if t <= w[1].0 {
            let u = (t - w[0].0) / (w[1].0 - w[0].0);
            return [0, 1, 2].map(|i| w[0].1[i] + (w[1].1[i] - w[0].1[i]) * u);
        }
    }
    stops[4].1
}

fn terrain_images(t: &TerrainData, maps: &TerrainMaps) {
    let hf = &t.heightfield;
    let n = hf.nx;
    let (lo, hi) = hf.heights.iter().fold((f32::MAX, f32::MIN), |a, &h| (a.0.min(h), a.1.max(h)));
    let sun = Vec3::new(-0.6, 0.55, -0.5).normalize();
    let mut height = vec![0u8; n * n * 3];
    let mut slope = vec![0u8; n * n * 3];
    let mut splat = vec![0u8; n * n * 3];
    let mut ao = vec![0u8; n * n * 3];
    let mut sf = vec![0u8; n * n * 3];
    for z in 0..n {
        for x in 0..n {
            let i = z * n + x;
            let nrm = hf.normal_at(hf.origin.x + x as f32 * hf.cell, hf.origin.z + z as f32 * hf.cell);
            let shade = (nrm.dot(sun)).max(0.0) * 0.8 + 0.2;
            let c = hypso((hf.heights[i] - lo) / (hi - lo));
            for k in 0..3 {
                height[i * 3 + k] = to_u8(c[k] * shade);
            }
            let s = slope_at(hf, x, z).to_degrees();
            let u = (s / 45.0).clamp(0.0, 1.0);
            let col = if s < 25.0 { [u * 1.6, 0.8, 0.2] } else if s < 35.0 { [1.0, 0.8 - (s - 25.0) / 10.0 * 0.5, 0.1] } else { [0.8, 0.1, 0.1] };
            for k in 0..3 {
                slope[i * 3 + k] = to_u8(col[k]);
            }
            for k in 0..3 {
                splat[i * 3 + k] = to_u8(maps.splat[i][k]);
            }
            let a = maps.ao[i];
            for k in 0..3 {
                ao[i * 3 + k] = to_u8(a);
            }
            // sediment (red = eroded, green = deposited), flow (blue)
            let sd = t.sediment[i] - 0.5;
            sf[i * 3] = to_u8(0.15 + (-sd * 2.0).max(0.0));
            sf[i * 3 + 1] = to_u8(0.15 + (sd * 2.0).max(0.0));
            sf[i * 3 + 2] = to_u8(0.15 + t.flow[i]);
        }
    }
    write_png("terrain_height.png", n, n, &height);
    write_png("terrain_slope.png", n, n, &slope);
    write_png("terrain_splat.png", n, n, &splat);
    write_png("terrain_ao.png", n, n, &ao);
    write_png("terrain_sediment_flow.png", n, n, &sf);
}

// ------------------------------------------------------------------------------------------------
// tiny software rasteriser
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct V {
    p: [f32; 4],
    a: [f32; 10], // normal(3) colour(3) ao world(3)
}
fn vlerp(a: &V, b: &V, t: f32) -> V {
    let mut o = *a;
    for i in 0..4 {
        o.p[i] = a.p[i] + (b.p[i] - a.p[i]) * t;
    }
    for i in 0..10 {
        o.a[i] = a.a[i] + (b.a[i] - a.a[i]) * t;
    }
    o
}

struct Cam {
    eye: Vec3,
    fwd: Vec3,
    right: Vec3,
    up: Vec3,
    f: f32,
    aspect: f32,
    fog: f32,
}
impl Cam {
    fn new(eye: Vec3, target: Vec3, fov_deg: f32, aspect: f32) -> Self {
        let fwd = (target - eye).normalize();
        let right = fwd.cross(Vec3::Y).normalize();
        let up = right.cross(fwd);
        Self { eye, fwd, right, up, f: 1.0 / (fov_deg.to_radians() * 0.5).tan(), aspect, fog: 0.0022 }
    }
    fn clip(&self, p: Vec3) -> [f32; 4] {
        let d = p - self.eye;
        let (x, y, z) = (d.dot(self.right), d.dot(self.up), d.dot(self.fwd));
        [x * self.f / self.aspect, y * self.f, z, z]
    }
}

fn sky(dir_y: f32) -> [f32; 3] {
    let t = dir_y.clamp(0.0, 1.0).powf(0.5);
    let h = [1.0, 0.78, 0.55];
    let z = [0.30, 0.48, 0.80];
    [0, 1, 2].map(|i| h[i] + (z[i] - h[i]) * t)
}

fn render_mesh(chunks: &[TerrainChunk], cam: &Cam, w: usize, h: usize, name: &str) {
    let mut zbuf = vec![f32::MAX; w * h];
    let mut img = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let dir = (cam.fwd + cam.right * ((x as f32 / w as f32 * 2.0 - 1.0) * cam.aspect / cam.f) + cam.up * ((1.0 - y as f32 / h as f32 * 2.0) / cam.f)).normalize();
            img[y * w + x] = sky(dir.y);
        }
    }
    let sun = Vec3::new(-0.55, 0.38, -0.45).normalize();
    let pal = [[0.76f32, 0.60, 0.42], [0.60, 0.38, 0.27], [0.50, 0.40, 0.30]];
    let pal: Vec<[f32; 3]> = pal.iter().map(|c| c.map(lin)).collect();
    for ch in chunks {
        let m = &ch.mesh;
        let verts: Vec<V> = (0..m.positions.len())
            .map(|i| {
                let p = Vec3::from_array(m.positions[i]);
                let c = m.colors[i];
                let col = [0, 1, 2].map(|k| pal[0][k] * c[0] + pal[1][k] * c[1] + pal[2][k] * c[2]);
                V { p: cam.clip(p), a: [m.normals[i][0], m.normals[i][1], m.normals[i][2], col[0], col[1], col[2], c[3], p.x, p.y, p.z] }
            })
            .collect();
        for tri in m.indices.chunks_exact(3) {
            let t = [verts[tri[0] as usize], verts[tri[1] as usize], verts[tri[2] as usize]];
            // near clip at w = 0.3
            let near = 0.3;
            let mut poly: Vec<V> = Vec::with_capacity(4);
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let (ina, inb) = (a.p[3] >= near, b.p[3] >= near);
                if ina {
                    poly.push(a);
                }
                if ina != inb {
                    poly.push(vlerp(&a, &b, (near - a.p[3]) / (b.p[3] - a.p[3])));
                }
            }
            if poly.len() < 3 {
                continue;
            }
            for k in 1..poly.len() - 1 {
                raster(&[poly[0], poly[k], poly[k + 1]], w, h, &mut zbuf, &mut img, cam, sun);
            }
        }
    }
    let mut out = vec![0u8; w * h * 3];
    for (i, c) in img.iter().enumerate() {
        // simple filmic-ish tonemap
        for k in 0..3 {
            let v = c[k] * 1.0;
            out[i * 3 + k] = to_u8(srgb(v / (1.0 + v * 0.25)));
        }
    }
    write_png(name, w, h, &out);
}

#[allow(clippy::too_many_arguments)]
fn raster(t: &[V; 3], w: usize, h: usize, zbuf: &mut [f32], img: &mut [[f32; 3]], cam: &Cam, sun: Vec3) {
    let sc = |v: &V| ((v.p[0] / v.p[3] * 0.5 + 0.5) * w as f32, (0.5 - v.p[1] / v.p[3] * 0.5) * h as f32);
    let (p0, p1, p2) = (sc(&t[0]), sc(&t[1]), sc(&t[2]));
    let area = (p1.0 - p0.0) * (p2.1 - p0.1) - (p2.0 - p0.0) * (p1.1 - p0.1);
    if area.abs() < 1e-6 {
        return;
    }
    let minx = p0.0.min(p1.0).min(p2.0).floor().max(0.0) as usize;
    let maxx = (p0.0.max(p1.0).max(p2.0).ceil() as isize).min(w as isize - 1);
    let miny = p0.1.min(p1.1).min(p2.1).floor().max(0.0) as usize;
    let maxy = (p0.1.max(p1.1).max(p2.1).ceil() as isize).min(h as isize - 1);
    if maxx < 0 || maxy < 0 {
        return;
    }
    let iw = [1.0 / t[0].p[3], 1.0 / t[1].p[3], 1.0 / t[2].p[3]];
    for y in miny..=maxy as usize {
        for x in minx..=maxx as usize {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let w0 = ((p1.0 - px) * (p2.1 - py) - (p2.0 - px) * (p1.1 - py)) / area;
            let w1 = ((p2.0 - px) * (p0.1 - py) - (p0.0 - px) * (p2.1 - py)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            // perspective-correct
            let (a0, a1, a2) = (w0 * iw[0], w1 * iw[1], w2 * iw[2]);
            let s = a0 + a1 + a2;
            let depth = 1.0 / s;
            let i = y * w + x;
            if depth >= zbuf[i] {
                continue;
            }
            zbuf[i] = depth;
            let mut at = [0.0f32; 10];
            for k in 0..10 {
                at[k] = (a0 * t[0].a[k] + a1 * t[1].a[k] + a2 * t[2].a[k]) / s;
            }
            let n = Vec3::new(at[0], at[1], at[2]).normalize();
            let wp = Vec3::new(at[7], at[8], at[9]);
            let diff = n.dot(sun).max(0.0);
            let sky_l = (0.5 + 0.5 * n.y) * 0.35;
            let ao = at[6];
            let sunc = [1.0, 0.72, 0.45];
            let amb = [0.30, 0.38, 0.55];
            let mut c = [0.0; 3];
            for k in 0..3 {
                c[k] = at[3 + k] * (sunc[k] * diff * 3.2 * (0.4 + 0.6 * ao) + amb[k] * sky_l * 2.0 * ao);
            }
            // aerial fog
            let dist = (wp - cam.eye).length();
            let f = 1.0 - (-dist * cam.fog).exp();
            let fogc = [0.85, 0.62, 0.45];
            for k in 0..3 {
                c[k] = c[k] * (1.0 - f) + fogc[k] * f;
            }
            img[i] = c;
        }
    }
}

fn terrain_views(chunks: &[TerrainChunk], t: &TerrainData) {
    let hf = &t.heightfield;
    let (w, h) = (960, 540);
    let eye = Vec3::new(-30.0, hf.height_at(-30.0, 60.0) + 1.8, 60.0);
    let target = Vec3::new(40.0, hf.height_at(40.0, -150.0) + 25.0, -150.0);
    render_mesh(chunks, &Cam::new(eye, target, 70.0, w as f32 / h as f32), w, h, "terrain_view_low.png");
    let eye = Vec3::new(-260.0, 230.0, 260.0);
    let mut cam = Cam::new(eye, Vec3::new(0.0, 15.0, 0.0), 55.0, w as f32 / h as f32);
    cam.fog = 0.0005;
    render_mesh(chunks, &cam, w, h, "terrain_view_overview.png");
    let eye = Vec3::new(60.0, hf.height_at(60.0, 40.0) + 1.8, 40.0);
    render_mesh(chunks, &Cam::new(eye, Vec3::new(-100.0, hf.height_at(-100.0, -110.0) + 20.0, -110.0), 70.0, w as f32 / h as f32), w, h, "terrain_view_low2.png");
}

fn terrain_section(fast: bool, droplets: Option<u32>) {
    let mut p = TerrainParams::default();
    if fast {
        p.erosion_droplets = 20_000;
    }
    if let Some(d) = droplets {
        p.erosion_droplets = d;
    }
    p.pads = vec![
        FlatPad { center: Vec2::new(0.0, -20.0), radius: 20.0, falloff: 15.0, height: None },
        FlatPad { center: Vec2::new(70.0, 30.0), radius: 12.0, falloff: 10.0, height: None },
    ];
    println!("threads (NOCTURNE_MAX_THREADS cap): {}", nocturne_procgen::noise::worker_threads());
    let t0 = Instant::now();
    let t = generate_terrain(&p);
    println!("generate_terrain {} droplets on {}x{}: {:.2?}", p.erosion_droplets, p.samples, p.samples, t0.elapsed());
    let mut pf = TerrainParams::fast();
    pf.pads = p.pads.clone();
    let t0 = Instant::now();
    let _ = generate_terrain(&pf);
    println!("generate_terrain fast() {} droplets: {:.2?}", pf.erosion_droplets, t0.elapsed());
    let t0 = Instant::now();
    let chunks = build_chunks(&t, 64, &p.pads);
    let tris: usize = chunks.iter().map(|c| c.mesh.triangle_count()).sum();
    let verts: usize = chunks.iter().map(|c| c.mesh.vertex_count()).sum();
    println!("build_chunks: {} chunks, {} triangles, {} vertices, {:.2?}", chunks.len(), tris, verts, t0.elapsed());
    let maps = compute_maps(&t, &p.pads);
    terrain_images(&t, &maps);
    let t0 = Instant::now();
    terrain_views(&chunks, &t);
    println!("software renders: {:.2?}", t0.elapsed());
}

// ------------------------------------------------------------------------------------------------
// materials
// ------------------------------------------------------------------------------------------------

fn tex_rgb(t: &TextureData, srgb_in: bool, channel: Option<usize>) -> Vec<f32> {
    let _ = srgb_in;
    let mut v = Vec::with_capacity((t.width * t.height * 3) as usize);
    for px in t.pixels.chunks_exact(4) {
        match channel {
            Some(c) => {
                let x = px[c] as f32 / 255.0;
                v.extend_from_slice(&[x, x, x]);
            }
            None => v.extend_from_slice(&[px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0]),
        }
    }
    v
}

/// Material-space sample: (linear albedo, tangent-space normal, ao, roughness, metallic, height 0..1).
fn sample_material(def: &nocturne_procgen::MaterialDef, alb_lin: &[f32], sz: usize, u: f32, v: f32) -> (Vec3, Vec3, f32, f32, f32, f32) {
    let (x, y) = (((u.rem_euclid(1.0)) * sz as f32) as usize % sz, ((v.rem_euclid(1.0)) * sz as f32) as usize % sz);
    let i = y * sz + x;
    let a = Vec3::new(alb_lin[i * 3], alb_lin[i * 3 + 1], alb_lin[i * 3 + 2]);
    let np = def.normal.get(x as u32, y as u32);
    let n = Vec3::new(np[0] as f32 / 127.5 - 1.0, np[1] as f32 / 127.5 - 1.0, np[2] as f32 / 127.5 - 1.0).normalize_or(Vec3::Z);
    let o = def.orm.get(x as u32, y as u32);
    (a, n, o[0] as f32 / 255.0, o[1] as f32 / 255.0, o[2] as f32 / 255.0, o[3] as f32 / 255.0)
}

/// Parallax-occlusion-mapped UV: marches the view ray (tangent space) into the height field (sampled via
/// `height_at`, which must itself wrap) so the returned uv reveals the height channel from a grazing view.
fn parallax_uv(height_at: impl Fn(f32, f32) -> f32, u0: f32, v0: f32, view_ts: Vec3, depth_scale: f32, steps: usize) -> (f32, f32) {
    let vz = view_ts.z.max(0.12);
    let delta = (view_ts.x / vz * depth_scale / steps as f32, view_ts.y / vz * depth_scale / steps as f32);
    let layer = 1.0 / steps as f32;
    let (mut cur_u, mut cur_v, mut cur_layer) = (u0, v0, 0.0f32);
    let mut cur_h = 1.0 - height_at(cur_u, cur_v);
    for _ in 0..steps {
        if cur_layer >= cur_h {
            break;
        }
        cur_u -= delta.0;
        cur_v -= delta.1;
        cur_h = 1.0 - height_at(cur_u, cur_v);
        cur_layer += layer;
    }
    (cur_u, cur_v)
}

/// Full Cook-Torrance GGX (Trowbridge-Reitz D, Smith-Schlick-GGX visibility, Schlick Fresnel) plus a simple
/// two-term ambient (sky + ground-bounce tinted by albedo), so the preview matches the renderer's PBR model
/// closely enough to judge roughness/metalness behaviour, not just colour.
#[allow(clippy::too_many_arguments)]
fn ggx_shade(alb: Vec3, nrm: Vec3, ao: f32, rough: f32, metal: f32, l: Vec3, v: Vec3, radiance: Vec3, ambient: f32, emissive: [f32; 3]) -> [u8; 3] {
    let nrm = nrm.normalize_or(Vec3::Z);
    let h = (l + v).normalize_or(nrm);
    let ndl = nrm.dot(l).max(0.0);
    let ndv = nrm.dot(v).max(1e-3);
    let ndh = nrm.dot(h).max(0.0);
    let vdh = v.dot(h).max(0.0);
    let a = rough.clamp(0.045, 1.0).powi(2);
    let a2 = a * a;
    let denom = (ndh * ndh * (a2 - 1.0) + 1.0).max(1e-6);
    let d = a2 / (std::f32::consts::PI * denom * denom);
    let k = (rough + 1.0).powi(2) / 8.0;
    let gl = ndl / (ndl * (1.0 - k) + k).max(1e-4);
    let gv = ndv / (ndv * (1.0 - k) + k).max(1e-4);
    let g = gl * gv;
    let f0 = Vec3::splat(0.04).lerp(alb, metal);
    let fres = f0 + (Vec3::ONE - f0) * (1.0 - vdh).powi(5);
    let spec = fres * (d * g / (4.0 * ndl.max(1e-4) * ndv).max(1e-6));
    let diff = alb * (1.0 - metal) / std::f32::consts::PI;
    let direct = (diff + spec) * radiance * ndl;
    // ambient: sky above, bounce (tinted by albedo) below, both scaled by AO
    let sky_amt = (0.5 + 0.5 * nrm.y).clamp(0.0, 1.0);
    let amb_col = Vec3::new(0.45, 0.52, 0.65).lerp(alb * 0.5, sky_amt.mul_add(-1.0, 1.0) * 0.6);
    let amb = alb * (1.0 - metal) * amb_col * ambient * ao + f0 * ambient * 0.6 * ao;
    let c = direct + amb + Vec3::from_array(emissive) * 2.2;
    [0, 1, 2].map(|k| to_u8(srgb(c[k] / (1.0 + c[k] * 0.22))))
}

/// A full material judging sheet: albedo / normal / roughness / metallic / height (1:1, no resampling) across the
/// top row; a 4x4 tiling view, a GGX-lit sphere, and two grazing-angle parallax-mapped planes (raking light, then
/// head-on light) across the bottom row. `panel` x `panel` per cell, 5 columns.
fn material_sheet(def: &nocturne_procgen::MaterialDef, panel: usize) -> (usize, usize, Vec<u8>) {
    let sz = def.albedo.width as usize;
    let pw = panel;
    let cols = 5;
    let wtot = pw * cols;
    let mut img = vec![0u8; wtot * pw * 2 * 3];
    let put = |img: &mut Vec<u8>, ox: usize, oy: usize, x: usize, y: usize, c: [u8; 3]| {
        let i = ((oy + y) * wtot + ox + x) * 3;
        img[i..i + 3].copy_from_slice(&c);
    };
    // --- top row: raw channels, 1:1 crop (centred) so micro detail is visible, not blurred by resampling ---
    let off = sz.saturating_sub(pw) / 2;
    for y in 0..pw.min(sz) {
        for x in 0..pw.min(sz) {
            let (sx, sy) = (((x + off) % sz) as u32, ((y + off) % sz) as u32);
            let a = def.albedo.get(sx, sy);
            put(&mut img, 0, 0, x, y, [a[0], a[1], a[2]]);
            let nrm = def.normal.get(sx, sy);
            put(&mut img, pw, 0, x, y, [nrm[0], nrm[1], nrm[2]]);
            let o = def.orm.get(sx, sy);
            put(&mut img, 2 * pw, 0, x, y, [o[1]; 3]); // roughness
            put(&mut img, 3 * pw, 0, x, y, [o[2]; 3]); // metallic
            put(&mut img, 4 * pw, 0, x, y, [o[3]; 3]); // height
        }
    }
    let alb = tex_rgb(&def.albedo, true, None);
    let alb_lin: Vec<f32> = alb.iter().map(|&x| lin(x)).collect();
    let height_at = |u: f32, v: f32| {
        let (_, _, _, _, _, h) = sample_material(def, &alb_lin, sz, u, v);
        h
    };
    // --- bottom-left: 4x4 tiling check (flat albedo*ao, no directional light, so repeats are judged on colour/value alone) ---
    for y in 0..pw {
        for x in 0..pw {
            let (u, v) = (x as f32 / pw as f32 * 4.0, y as f32 / pw as f32 * 4.0);
            let (a, _n, ao, _r, _m, _h) = sample_material(def, &alb_lin, sz, u, v);
            let c = (a * ao).to_array();
            put(&mut img, 0, pw, x, y, [0, 1, 2].map(|k| to_u8(srgb(c[k]))));
        }
    }
    // --- GGX-lit sphere, 2x2 tiling over its surface ---
    let key = Vec3::new(-0.5, 0.45, 0.75).normalize();
    for y in 0..pw {
        for x in 0..pw {
            let (fx, fy) = (x as f32 / pw as f32 * 2.0 - 1.0, 1.0 - y as f32 / pw as f32 * 2.0);
            let r2 = fx * fx + fy * fy;
            if r2 < 1.0 {
                let nz = (1.0 - r2).sqrt();
                let n = Vec3::new(fx, fy, nz);
                let u = (fx.atan2(nz) / std::f32::consts::PI + 0.5) * 2.0;
                let v = (fy.asin() / std::f32::consts::PI + 0.5) * 2.0;
                let (a, tn, ao, ro, me, _h) = sample_material(def, &alb_lin, sz, u, v);
                let t = Vec3::new(nz, 0.0, -fx).normalize_or_zero();
                let b = n.cross(t);
                let nn = (t * tn.x - b * tn.y + n * tn.z).normalize_or(n);
                let c = ggx_shade(a, nn, ao, ro * def.roughness, me * def.metallic, key, Vec3::Z, Vec3::splat(3.1) * Vec3::new(1.0, 0.86, 0.68), 0.5, def.emissive);
                put(&mut img, pw, pw, x, y, c);
            } else {
                put(&mut img, pw, pw, x, y, [16, 16, 20]);
            }
        }
    }
    // --- grazing-angle parallax planes: view mostly along +u (across) with a shallow 10 degree elevation out of
    // the surface, so POM shifts the apparent surface noticeably and the raking light rolls across ridges ---
    let graze = (10.0f32).to_radians();
    let view_ts = Vec3::new(graze.cos(), 0.0, graze.sin()).normalize();
    let lights = [("raking", Vec3::new(0.92, 0.0, 0.08).normalize()), ("headon", Vec3::new(0.1, 0.25, 0.95).normalize())];
    for (li, &(_name, light)) in lights.iter().enumerate() {
        for y in 0..pw {
            for x in 0..pw {
                // v sweeps 0..1 (one tile) down the panel; u sweeps 0..1.6 so the grazing foreshortening has room
                let (u0, v0) = (x as f32 / pw as f32 * 1.6, y as f32 / pw as f32);
                let (u, v) = parallax_uv(height_at, u0, v0, view_ts, 0.09, 14);
                let (a, tn, ao, ro, me, _h) = sample_material(def, &alb_lin, sz, u, v);
                let nn = tn.normalize_or(Vec3::Z);
                let c = ggx_shade(a, nn, ao, ro * def.roughness, me * def.metallic, light, view_ts, Vec3::splat(3.4) * Vec3::new(1.0, 0.9, 0.78), 0.4, def.emissive);
                put(&mut img, (3 + li) * pw, pw, x, y, c);
            }
        }
    }
    (wtot, pw * 2, img)
}

fn demo_material(name: &str, size: u32, seed: u32, base: kit::Rgb, light: kit::Rgb, rough_base: f32, metal: f32) -> MaterialDef {
    let n = size.max(8) as usize;
    let mut p = Pbr::new(n);
    let macro_f = kit::fbm(n, 3, seed, 4);
    let grain = kit::fbm(n, 13, seed ^ 0x55, 3);
    let worn = kit::scratches(n, seed ^ 0x99, 16, 30.0, 0.5, 4.0);
    p.rough = grain.levels(0.25, 0.75).mulk(0.35).addk(rough_base);
    p.metal = Field::new(n, metal);
    p.height = macro_f.mulk(0.45).add(&grain.mulk(0.35)).add(&worn.mulk(0.2));
    for i in 0..n * n {
        let t = (macro_f.d[i] * 0.7 + grain.d[i] * 0.3 + worn.d[i] * 0.2).clamp(0.0, 1.0);
        p.albedo[i] = kit::mixc(base, light, t * 0.6);
    }
    p.weather(seed, 0.08, 0.25, kit::c(180, 165, 140));
    let t = p.finish();
    MaterialDef {
        name: name.to_string(),
        albedo: t.albedo,
        normal: t.normal,
        orm: t.orm,
        base_color: [1.0; 4],
        roughness: 1.0,
        metallic: 1.0,
        emissive: [0.0; 3],
        uv_scale: 0.5,
        triplanar: true,
        surface: if metal > 0.5 { SurfaceKind::Metal } else { SurfaceKind::Rock },
    }
}

fn material_section(size: u32, only: Option<Vec<String>>, sheets: bool) {
    let t0 = Instant::now();
    let catalog: Vec<(&str, kit::Rgb, kit::Rgb, f32, f32)> = vec![
        ("demo_stone", kit::c(128, 122, 112), kit::c(198, 188, 170), 0.45, 0.0),
        ("demo_metal", kit::c(92, 98, 104), kit::c(168, 174, 180), 0.35, 1.0),
    ];
    let defs: Vec<MaterialDef> = catalog
        .into_iter()
        .filter(|(name, ..)| only.as_ref().is_none_or(|o| o.iter().any(|n| n == name)))
        .map(|(name, base, light, rough, metal)| demo_material(name, size, 1234, base, light, rough, metal))
        .collect();
    println!("demo_materials: {} materials at {}x{}: {:.2?} ({} threads)", defs.len(), size, size, t0.elapsed(), nocturne_procgen::noise::worker_threads());
    if !sheets {
        return;
    }
    for d in &defs {
        let (w, h, img) = material_sheet(d, 256);
        write_png(&format!("mat_{}.png", d.name), w, h, &img);
    }
    // montage: per material, 4x4-tiling check (top) over a GGX-lit sphere (bottom), 8 columns
    let cell = 128usize;
    let cols = 8usize;
    let rows = defs.len().div_ceil(cols);
    let mut m = vec![20u8; cols * cell * rows * cell * 2 * 3];
    for (k, d) in defs.iter().enumerate() {
        let (w, _h, img) = material_sheet(d, cell);
        let (cx, cy) = ((k % cols) * cell, (k / cols) * cell * 2);
        for y in 0..cell {
            for x in 0..cell {
                // bottom row of the sheet, column 0 = 4x4 tiling check
                let src_tile = ((cell + y) * w + x) * 3;
                let dst_tile = ((cy + y) * cols * cell + cx + x) * 3;
                m[dst_tile..dst_tile + 3].copy_from_slice(&img[src_tile..src_tile + 3]);
                // bottom row, column 1 = GGX sphere
                let src_sph = ((cell + y) * w + cell + x) * 3;
                let dst_sph = ((cy + cell + y) * cols * cell + cx + x) * 3;
                m[dst_sph..dst_sph + 3].copy_from_slice(&img[src_sph..src_sph + 3]);
            }
        }
    }
    write_png("materials_montage.png", cols * cell, rows * cell * 2, &m);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.iter().find(|a| !a.starts_with("--") && ["terrain", "materials", "all"].contains(&a.as_str())).cloned().unwrap_or("all".into());
    let fast = args.iter().any(|a| a == "--fast");
    let size: u32 = args.iter().position(|a| a == "--size").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(256);
    let only = args.iter().position(|a| a == "--only").and_then(|i| args.get(i + 1)).map(|s| s.split(',').map(String::from).collect::<Vec<_>>());
    if mode == "terrain" || mode == "all" {
        terrain_section(fast, args.iter().position(|a| a == "--droplets").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()));
    }
    if mode == "materials" || mode == "all" {
        material_section(size, only, !args.iter().any(|a| a == "--no-sheets"));
    }
}
