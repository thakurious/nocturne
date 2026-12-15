//! level_preview: a tiny software rasteriser used as "eyes" for the mesh kit and the level layout.
//!
//! Usage (always --release, prefix with nice):
//!   level_preview kit [name-filter]     turntable sheets for pieces, props, assemblies, viewmodels -> captures/level/kit/
//!   level_preview level                 site plan, oblique overview, spawn view, POI views        -> captures/level/
//! Flat colour per material from a table below; Lambert sun + hemisphere ambient; optional vertex AO (alpha).
//! Single threaded on purpose (shared laptop).

use glam::{Mat4, Vec2, Vec3, Vec4};
use nocturne_core::{MeshData, Obb};
use kestrel_content::kit;
use kestrel_content::kit::Piece;
use nocturne_procgen::meshkit::MeshExt;
use std::path::PathBuf;

// ---------------------------------------------------------------- rasteriser

struct Fb {
    w: usize,
    h: usize,
    col: Vec<[f32; 3]>,
    depth: Vec<f32>,
}

#[derive(Clone, Copy)]
enum Proj {
    Persp { fov_y: f32 },
    Ortho { half_h: f32 },
}

struct Cam {
    view: Mat4,
    proj: Proj,
    near: f32,
    aspect: f32,
}

impl Cam {
    fn look(eye: Vec3, target: Vec3, proj: Proj, aspect: f32) -> Cam {
        let up = if (target - eye).normalize().y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        let f = (target - eye).normalize();
        let r = f.cross(up).normalize();
        let u = r.cross(f);
        let view = Mat4::from_cols(Vec4::new(r.x, u.x, -f.x, 0.0), Vec4::new(r.y, u.y, -f.y, 0.0), Vec4::new(r.z, u.z, -f.z, 0.0), Vec4::new(-r.dot(eye), -u.dot(eye), f.dot(eye), 1.0));
        Cam { view, proj, near: 0.05, aspect }
    }
    fn clip(&self, p: Vec3) -> Vec4 {
        let v = self.view.transform_point3(p);
        match self.proj {
            Proj::Persp { fov_y } => {
                let f = 1.0 / (fov_y * 0.5).tan();
                Vec4::new(v.x * f / self.aspect, v.y * f, 0.0, -v.z).with_z(-v.z - self.near * 0.0)
            }
            Proj::Ortho { half_h } => Vec4::new(v.x / (half_h * self.aspect), v.y / half_h, -v.z, 1.0),
        }
    }
    fn is_persp(&self) -> bool {
        matches!(self.proj, Proj::Persp { .. })
    }
}

trait WithZ {
    fn with_z(self, z: f32) -> Self;
}
impl WithZ for Vec4 {
    fn with_z(mut self, z: f32) -> Self {
        self.z = z;
        self
    }
}

#[derive(Clone, Copy)]
struct Light {
    sun: Vec3, // direction towards the sun
    sun_col: Vec3,
    sky: Vec3,
    ground: Vec3,
}

impl Light {
    fn golden() -> Light {
        Light { sun: Vec3::new(-0.55, 0.45, 0.45).normalize(), sun_col: Vec3::new(1.35, 1.0, 0.7), sky: Vec3::new(0.38, 0.45, 0.62), ground: Vec3::new(0.34, 0.26, 0.2) }
    }
    fn studio() -> Light {
        Light { sun: Vec3::new(-0.5, 0.75, 0.55).normalize(), sun_col: Vec3::new(1.2, 1.12, 1.0), sky: Vec3::new(0.42, 0.46, 0.55), ground: Vec3::new(0.22, 0.2, 0.18) }
    }
}

impl Fb {
    fn new(w: usize, h: usize, bg_top: Vec3, bg_bot: Vec3) -> Fb {
        let mut col = Vec::with_capacity(w * h);
        for y in 0..h {
            let t = y as f32 / h as f32;
            let c = bg_top.lerp(bg_bot, t);
            for _ in 0..w {
                col.push(c.to_array());
            }
        }
        Fb { w, h, col, depth: vec![f32::INFINITY; w * h] }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_mesh(&mut self, cam: &Cam, mesh: &MeshData, model: &Mat4, base: Vec3, emissive: f32, light: &Light, use_ao: bool, use_vcol: bool) {
        let nm = glam::Mat3::from_mat4(*model).inverse().transpose();
        let n = mesh.positions.len();
        let mut wp = Vec::with_capacity(n);
        let mut cp = Vec::with_capacity(n);
        for p in &mesh.positions {
            let w = model.transform_point3(Vec3::from_array(*p));
            cp.push(cam.clip(w));
            wp.push(w);
        }
        let eye_dir = cam.view.inverse().transform_vector3(Vec3::NEG_Z).normalize();
        let eye_pos = cam.view.inverse().transform_point3(Vec3::ZERO);
        // per-vertex lighting
        let mut lit = Vec::with_capacity(n);
        for i in 0..n {
            let nn = (nm * Vec3::from_array(mesh.normals[i])).normalize_or_zero();
            let c = mesh.colors[i];
            let albedo = if use_vcol { base * Vec3::new(c[0], c[1], c[2]) } else { base };
            let ao = if use_ao { c[3] } else { 1.0 };
            let ndl = nn.dot(light.sun).max(0.0);
            let hemi = light.ground.lerp(light.sky, nn.y * 0.5 + 0.5);
            let v = if cam.is_persp() { (eye_pos - wp[i]).normalize_or_zero() } else { -eye_dir };
            let hv = (light.sun + v).normalize_or_zero();
            let spec = nn.dot(hv).max(0.0).powf(40.0) * 0.08 * ndl;
            let col = albedo * (light.sun_col * ndl + hemi * ao) + Vec3::splat(spec) + albedo * emissive;
            lit.push(col);
        }
        for t in mesh.indices.chunks_exact(3) {
            let ids = [t[0] as usize, t[1] as usize, t[2] as usize];
            // polygon clip against near plane (w > near) in perspective
            let mut poly: Vec<(Vec4, Vec3)> = ids.iter().map(|&i| (cp[i], lit[i])).collect();
            if cam.is_persp() {
                let near = cam.near;
                let mut out: Vec<(Vec4, Vec3)> = vec![];
                for k in 0..poly.len() {
                    let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
                    let (ina, inb) = (a.0.w > near, b.0.w > near);
                    if ina {
                        out.push(a);
                    }
                    if ina != inb {
                        let s = (near - a.0.w) / (b.0.w - a.0.w);
                        out.push((a.0 + (b.0 - a.0) * s, a.1 + (b.1 - a.1) * s));
                    }
                }
                poly = out;
                if poly.len() < 3 {
                    continue;
                }
            }
            for k in 1..poly.len() - 1 {
                self.raster_tri(cam, &poly[0], &poly[k], &poly[k + 1]);
            }
        }
    }

    fn raster_tri(&mut self, cam: &Cam, a: &(Vec4, Vec3), b: &(Vec4, Vec3), c: &(Vec4, Vec3)) {
        let (w, h) = (self.w as f32, self.h as f32);
        let persp = cam.is_persp();
        let sc = |v: &Vec4| -> (f32, f32, f32, f32) {
            let iw = if persp { 1.0 / v.w } else { 1.0 };
            ((v.x * iw * 0.5 + 0.5) * w, (1.0 - (v.y * iw * 0.5 + 0.5)) * h, if persp { v.w } else { v.z }, iw)
        };
        let (pa, pb, pc) = (sc(&a.0), sc(&b.0), sc(&c.0));
        let area = (pb.0 - pa.0) * (pc.1 - pa.1) - (pc.0 - pa.0) * (pb.1 - pa.1);
        if area >= 0.0 {
            return; // back face (screen y flipped => CCW front gives negative area)
        }
        let minx = pa.0.min(pb.0).min(pc.0).floor().max(0.0) as usize;
        let maxx = (pa.0.max(pb.0).max(pc.0).ceil().min(w - 1.0)).max(0.0) as usize;
        let miny = pa.1.min(pb.1).min(pc.1).floor().max(0.0) as usize;
        let maxy = (pa.1.max(pb.1).max(pc.1).ceil().min(h - 1.0)).max(0.0) as usize;
        if pa.0.max(pb.0).max(pc.0) < 0.0 || pa.1.max(pb.1).max(pc.1) < 0.0 {
            return;
        }
        let inv = 1.0 / area;
        for y in miny..=maxy {
            for x in minx..=maxx {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((pb.0 - px) * (pc.1 - py) - (pc.0 - px) * (pb.1 - py)) * inv;
                let w1 = ((pc.0 - px) * (pa.1 - py) - (pa.0 - px) * (pc.1 - py)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let (d, colr) = if persp {
                    let (l0, l1, l2) = (w0 * pa.3, w1 * pb.3, w2 * pc.3);
                    let s = 1.0 / (l0 + l1 + l2);
                    (1.0 / (l0 + l1 + l2), (a.1 * l0 + b.1 * l1 + c.1 * l2) * s)
                } else {
                    (pa.2 * w0 + pb.2 * w1 + pc.2 * w2, a.1 * w0 + b.1 * w1 + c.1 * w2)
                };
                let idx = y * self.w + x;
                if d < self.depth[idx] {
                    self.depth[idx] = d;
                    self.col[idx] = colr.to_array();
                }
            }
        }
    }

    fn draw_line(&mut self, cam: &Cam, p0: Vec3, p1: Vec3, color: Vec3, depth_test: bool) {
        let (mut a, mut b) = (cam.clip(p0), cam.clip(p1));
        if cam.is_persp() {
            if a.w <= cam.near && b.w <= cam.near {
                return;
            }
            if a.w <= cam.near {
                a = a + (b - a) * ((cam.near - a.w) / (b.w - a.w));
            }
            if b.w <= cam.near {
                b = b + (a - b) * ((cam.near - b.w) / (a.w - b.w));
            }
        }
        let proj = |v: Vec4, s: &Fb| -> (f32, f32, f32) {
            let iw = if cam.is_persp() { 1.0 / v.w } else { 1.0 };
            ((v.x * iw * 0.5 + 0.5) * s.w as f32, (1.0 - (v.y * iw * 0.5 + 0.5)) * s.h as f32, if cam.is_persp() { v.w } else { v.z })
        };
        let (sa, sb) = (proj(a, self), proj(b, self));
        let steps = ((sb.0 - sa.0).abs().max((sb.1 - sa.1).abs()).ceil() as usize).clamp(1, 6000);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let (x, y) = (sa.0 + (sb.0 - sa.0) * t, sa.1 + (sb.1 - sa.1) * t);
            if x < 0.0 || y < 0.0 || x >= self.w as f32 || y >= self.h as f32 {
                continue;
            }
            let d = sa.2 + (sb.2 - sa.2) * t;
            let idx = y as usize * self.w + x as usize;
            if !depth_test || d < self.depth[idx] * 1.002 {
                self.col[idx] = color.to_array();
            }
        }
    }

    fn draw_obb(&mut self, cam: &Cam, o: &Obb, color: Vec3, depth_test: bool) {
        let m = Mat4::from_rotation_translation(o.rot, o.center);
        let c: Vec<Vec3> = (0..8)
            .map(|i| m.transform_point3(Vec3::new(if i & 1 == 0 { -o.half.x } else { o.half.x }, if i & 2 == 0 { -o.half.y } else { o.half.y }, if i & 4 == 0 { -o.half.z } else { o.half.z })))
            .collect();
        for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
            self.draw_line(cam, c[a], c[b], color, depth_test);
        }
    }

    /// Box-filter downsample by integer factor.
    fn downsample(&self, f: usize) -> Vec<[f32; 3]> {
        let (nw, nh) = (self.w / f, self.h / f);
        let mut out = Vec::with_capacity(nw * nh);
        for y in 0..nh {
            for x in 0..nw {
                let mut s = Vec3::ZERO;
                for j in 0..f {
                    for i in 0..f {
                        s += Vec3::from_array(self.col[(y * f + j) * self.w + x * f + i]);
                    }
                }
                out.push((s / (f * f) as f32).to_array());
            }
        }
        out
    }
}

fn tonemap(c: Vec3) -> [u8; 3] {
    let c = c * 0.95;
    let m = (c * (Vec3::splat(2.51) * c + Vec3::splat(0.03))) / (c * (Vec3::splat(2.43) * c + Vec3::splat(0.59)) + Vec3::splat(0.14));
    let g = m.clamp(Vec3::ZERO, Vec3::ONE).powf(1.0 / 2.2);
    [(g.x * 255.0) as u8, (g.y * 255.0) as u8, (g.z * 255.0) as u8]
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(tag);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// Minimal PNG writer (RGB8, stored deflate blocks) so the example needs no extra crate.
fn write_png(path: &PathBuf, w: usize, h: usize, px: &[[f32; 3]]) {
    std::fs::create_dir_all(path.parent().unwrap()).ok();
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            raw.extend_from_slice(&tonemap(Vec3::from_array(px[y * w + x])));
        }
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65_535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 0x01 } else { 0x00 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png_chunk(&mut png, b"IHDR", &ihdr);
    png_chunk(&mut png, b"IDAT", &z);
    png_chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).expect("write png");
    println!("wrote {}", path.display());
}

/// Flat albedo per material (linear-ish), the "texture" of the preview.
fn mat_color(name: &str) -> Vec3 {
    let c = match name {
        "Sand" => (0.55, 0.42, 0.26),
        "Rock" => (0.40, 0.31, 0.24),
        "PackedDirt" => (0.45, 0.34, 0.22),
        "Concrete" => (0.50, 0.49, 0.46),
        "ConcreteStained" => (0.40, 0.39, 0.36),
        "Asphalt" => (0.12, 0.12, 0.13),
        "CorrugatedSteel" => (0.45, 0.47, 0.46),
        "PaintedMetalOlive" => (0.22, 0.27, 0.15),
        "PaintedMetalOrange" => (0.70, 0.30, 0.07),
        "PaintedMetalWhite" => (0.72, 0.72, 0.70),
        "BareMetal" => (0.55, 0.55, 0.57),
        "RustedMetal" => (0.38, 0.17, 0.08),
        "GalvanizedSteel" => (0.58, 0.60, 0.60),
        "HazardStripe" => (0.75, 0.58, 0.05),
        "WoodCrate" => (0.55, 0.38, 0.20),
        "WoodPlank" => (0.50, 0.36, 0.22),
        "Rubber" => (0.06, 0.06, 0.06),
        "PlasticRed" => (0.65, 0.07, 0.05),
        "Canvas" => (0.50, 0.46, 0.33),
        "DesertRock" => (0.50, 0.34, 0.22),
        "DryBark" => (0.28, 0.22, 0.17),
        "DryFoliage" => (0.55, 0.48, 0.25),
        "DroneShell" => (0.82, 0.82, 0.80),
        "WalkerShell" => (0.40, 0.42, 0.36),
        "TurretShell" => (0.35, 0.38, 0.40),
        "WeaponPolymer" => (0.10, 0.10, 0.11),
        "WeaponMetal" => (0.35, 0.36, 0.38),
        "DarkGlass" => (0.03, 0.05, 0.07),
        "EmissivePanel" => (1.0, 0.85, 0.5),
        "Plasma" => (0.2, 0.9, 1.0),
        "TargetPaint" => (0.8, 0.12, 0.08),
        _ => (0.7, 0.2, 0.7),
    };
    Vec3::new(c.0, c.1, c.2)
}

// ---------------------------------------------------------------- turntable sheets

struct Item {
    mesh: MeshData,
    mat: String,
    model: Mat4,
    emissive: f32,
}

fn items_bounds(items: &[Item]) -> (Vec3, Vec3) {
    let (mut mn, mut mx) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for it in items {
        let b = it.mesh.aabb().transformed(&it.model);
        mn = mn.min(b.min);
        mx = mx.max(b.max);
    }
    (mn, mx)
}

fn render_tile(items: &[Item], cols: &[Obb], az: f32, el: f32, w: usize, h: usize, ss: usize, vcol: bool) -> Vec<[f32; 3]> {
    let (mn, mx) = items_bounds(items);
    let c = (mn + mx) * 0.5;
    let rad = ((mx - mn).length() * 0.5).max(0.3);
    let fov = 32f32.to_radians();
    let zoom: f32 = std::env::var("NOCTURNE_ZOOM").ok().and_then(|z| z.parse().ok()).unwrap_or(1.0);
    let dist = rad / (fov * 0.5).sin() * 0.92 * zoom;
    let dir = Vec3::new(el.cos() * az.sin(), el.sin(), el.cos() * az.cos());
    let cam = Cam::look(c + dir * dist, c, Proj::Persp { fov_y: fov }, w as f32 / h as f32);
    let light = Light::studio();
    let mut fb = Fb::new(w * ss, h * ss, Vec3::new(0.30, 0.33, 0.38), Vec3::new(0.16, 0.16, 0.17));
    // ground grid (1 m) and human marker
    let gy = mn.y;
    let ext = (rad * 1.4).ceil().max(2.0);
    let gc = Vec3::new(0.18, 0.18, 0.2);
    let mut x = -ext;
    while x <= ext {
        let gx = (c.x + x).round();
        fb.draw_line(&cam, Vec3::new(gx, gy, c.z - ext), Vec3::new(gx, gy, c.z + ext), gc, true);
        let gz = (c.z + x).round();
        fb.draw_line(&cam, Vec3::new(c.x - ext, gy, gz), Vec3::new(c.x + ext, gy, gz), gc, true);
        x += 1.0;
    }
    let man = nocturne_procgen::meshkit::capsule(0.22, 1.36, 10, 4);
    let man_pos = Vec3::new(mx.x + 0.8 + rad * 0.15, gy + 0.9, c.z);
    for it in items {
        fb.draw_mesh(&cam, &it.mesh, &it.model, mat_color(&it.mat), it.emissive, &light, vcol, vcol);
    }
    if rad > 0.7 {
        fb.draw_mesh(&cam, &man, &Mat4::from_translation(man_pos), Vec3::new(0.25, 0.4, 0.7), 0.0, &light, false, false);
    }
    for o in cols {
        fb.draw_obb(&cam, o, Vec3::new(0.1, 1.0, 0.3), false);
    }
    fb.downsample(ss)
}

fn sheet(name: &str, dir: &str, items: &[Item], cols: &[Obb], vcol: bool) {
    let (w, h) = (640usize, 400usize);
    let views = [(0.6f32, 0.30f32), (2.2, 0.3), (3.7, 0.25), (0.6, 1.2)];
    let mut out = vec![[0.0f32; 3]; w * 2 * h * 2];
    for (i, (az, el)) in views.iter().enumerate() {
        let tile = render_tile(items, cols, *az, *el, w, h, 2, vcol);
        let (ox, oy) = ((i % 2) * w, (i / 2) * h);
        for y in 0..h {
            for x in 0..w {
                out[(oy + y) * w * 2 + ox + x] = tile[y * w + x];
            }
        }
    }
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("../../../captures/level");
    p.push(dir);
    p.push(format!("{name}.png"));
    write_png(&p, w * 2, h * 2, &out);
}

/// One-angle contact sheet of many objects (columns x rows of 400x300 tiles).
fn contact(name: &str, dir: &str, objs: &[(String, Vec<Item>)], az: f32, el: f32) {
    let (w, h) = (400usize, 300usize);
    let cols = 3usize;
    let rows = (objs.len() + cols - 1) / cols;
    let mut out = vec![[0.0f32; 3]; w * cols * h * rows];
    for (i, (_n, items)) in objs.iter().enumerate() {
        let tile = render_tile(items, &[], az, el, w, h, 2, true);
        let (ox, oy) = ((i % cols) * w, (i / cols) * h);
        for y in 0..h {
            for x in 0..w {
                out[(oy + y) * w * cols + ox + x] = tile[y * w + x];
            }
        }
    }
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("../../../captures/level");
    p.push(dir);
    p.push(format!("{name}.png"));
    write_png(&p, w * cols, h * rows, &out);
}

fn asm_items(a: &kestrel_content::kit::Assembly) -> Vec<Item> {
    let mut items: Vec<Item> = a
        .parts
        .iter()
        .filter(|p| !(a.name == "walker" && ["leg_upper", "leg_lower", "foot"].contains(&p.name.as_str())))
        .map(|p| Item { mesh: p.mesh.clone(), mat: format!("{:?}", p.material), model: p.local.matrix(), emissive: p.emissive })
        .collect();
    if a.name == "walker" {
        let sc = |k: &str| a.scalars.iter().find(|s| s.0 == k).unwrap().1;
        let (l1, l2, rest, bh) = (sc("walker.leg_upper_len"), sc("walker.leg_lower_len"), sc("walker.rest_stance_radius"), sc("walker.body_height"));
        let get = |n: &str| a.parts.iter().find(|p| p.name == n).unwrap();
        for i in 0..6 {
            let hs = a.sockets.iter().find(|s| s.0 == format!("hip{i}")).unwrap().1;
            let h = hs.pos;
            let out = hs.rot * Vec3::X;
            let f = Vec3::new(out.x, 0.0, out.z).normalize() * rest + Vec3::new(0.0, -bh, 0.0) + Vec3::new(0.0, 0.0, 0.0);
            let d = f - h;
            let dx = Vec2::new(d.x, d.z).length();
            let dist = d.length().min(l1 + l2 - 0.01);
            let ang = d.y.atan2(dx) + ((l1 * l1 + dist * dist - l2 * l2) / (2.0 * l1 * dist)).clamp(-1.0, 1.0).acos();
            let u = Vec3::new(d.x, 0.0, d.z).normalize();
            let dir1 = u * ang.cos() + Vec3::Y * ang.sin();
            let knee = h + dir1 * l1;
            let dir2 = (f - knee).normalize();
            let place = |o: Vec3, dir: Vec3| -> Mat4 {
                let x = (u - dir * dir.dot(u)).normalize_or_zero();
                let m = kestrel_content::kit::greeble::basis(o, x, -dir);
                m.0
            };
            for (n, o, dir) in [("leg_upper", h, dir1), ("leg_lower", knee, dir2)] {
                items.push(Item { mesh: get(n).mesh.clone(), mat: format!("{:?}", get(n).material), model: place(o, dir), emissive: 0.0 });
            }
            items.push(Item { mesh: get("foot").mesh.clone(), mat: "WeaponPolymer".into(), model: Mat4::from_translation(knee + dir2 * l2), emissive: 0.0 });
        }
    }
    items
}

fn piece_items(p: &Piece) -> Vec<Item> {
    p.meshes
        .iter()
        .map(|m| Item { mesh: m.mesh.clone(), mat: format!("{:?}", m.material), model: Mat4::IDENTITY, emissive: m.emissive })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("kit");
    let filter = args.get(2).cloned();
    let want = |n: &str| filter.as_ref().map(|f| n.contains(f.as_str())).unwrap_or(true);
    match mode {
        "kit" => {
            for p in kit::toybox::all(nocturne_procgen::meshkit::Detail::High) {
                let n = format!("prop_{:?}", p.kind);
                if want(&n) && filter.is_some() {
                    let it = vec![Item { mesh: p.mesh.clone(), mat: format!("{:?}", p.material), model: Mat4::IDENTITY, emissive: 0.0 }];
                    let col = match p.shape {
                        kestrel_content::PropShape::Box { half } => vec![Obb::axis_aligned(Vec3::ZERO, half)],
                        _ => vec![],
                    };
                    println!("{n}: {} tris", p.mesh.tri_count());
                    sheet(&n, "kit", &it, &col, true);
                }
            }
            if filter.is_some() {
                for p in kit::all_pieces() {
                    if want(&p.name) {
                        println!("{}: {} tris, {} colliders  [{}]", p.name, p.tris(), p.colliders.len(), p.meshes.iter().map(|m| format!("{}={}", m.name, m.mesh.tri_count())).collect::<Vec<_>>().join(" "));
                        let cols: Vec<Obb> = if std::env::var("NOCTURNE_COLS").is_ok() { p.colliders.clone() } else { vec![] };
                        sheet(&p.name, "kit", &piece_items(&p), &cols, true);
                    }
                }
            }
            if want("contact_pieces") {
                let all: Vec<_> = kit::all_pieces().into_iter().filter(|p| !["bunker", "hangar", "watchtower", "container"].iter().any(|k| p.name.contains(k))).collect();
                for (pg, chunk) in all.chunks(9).enumerate() {
                    let objs: Vec<(String, Vec<Item>)> = chunk.iter().map(|p| (p.name.clone(), piece_items(p))).collect();
                    for p in chunk {
                        println!("{}: {} tris [{}]", p.name, p.tris(), p.meshes.iter().map(|m| format!("{}={}", m.name, m.mesh.tri_count())).collect::<Vec<_>>().join(" "));
                    }
                    contact(&format!("contact_pieces_{pg}"), "kit", &objs, 0.7, 0.3);
                }
            }
            if want("contact_nature") {
                let mut objs: Vec<(String, Vec<Item>)> = vec![];
                for i in 0..5 {
                    let r = kit::nature::rock(i, nocturne_procgen::meshkit::Detail::High);
                    println!("rock{i}: {} tris", r.mesh.tri_count());
                    objs.push((r.name, vec![Item { mesh: r.mesh, mat: "DesertRock".into(), model: Mat4::IDENTITY, emissive: 0.0 }]));
                }
                for i in 0..3 {
                    let t = kit::nature::dead_tree(i, nocturne_procgen::meshkit::Detail::High);
                    println!("tree{i}: {} tris", t.tris());
                    objs.push((t.name.clone(), piece_items(&t)));
                }
                let sh = kit::nature::shrub(1, nocturne_procgen::meshkit::Detail::High);
                println!("shrub: {} tris", sh.tri_count());
                objs.push(("shrub".into(), vec![Item { mesh: sh, mat: "DryFoliage".into(), model: Mat4::IDENTITY, emissive: 0.0 }]));
                contact("contact_nature", "kit", &objs, 0.7, 0.3);
            }
            if filter.as_deref().map_or(true, |f| f.starts_with("asm_")) {
                for a in kit::all_assemblies(nocturne_procgen::meshkit::Detail::High) {
                    let n = format!("asm_{}", a.name);
                    if !a.name.starts_with("debris") && want(&n) && (a.name == "drone" || a.name == "walker" || a.name == "turret" || a.name.starts_with("vm_")) {
                        println!("{n}: {} tris [{}]", a.tris(), a.parts.iter().map(|p| format!("{}={}", p.name, p.mesh.tri_count())).collect::<Vec<_>>().join(" "));
                        sheet(&n, "kit", &asm_items(&a), &[], true);
                    }
                }
            }
            if filter.as_deref() == Some("fp") {
                let (w, h) = (640usize, 400usize);
                let names = ["vm_rifle", "vm_scattergun", "vm_launcher", "vm_gauntlet", "vm_fabricator"];
                let asms = kit::all_assemblies(nocturne_procgen::meshkit::Detail::High);
                let mut out = vec![[0.0f32; 3]; w * 2 * h * 3];
                for (i, n) in names.iter().enumerate() {
                    let a = asms.iter().find(|a| a.name == *n).unwrap();
                    let items = asm_items(a);
                    let ss = 2;
                    let cam = Cam::look(Vec3::new(-0.25, 0.2, 0.45), Vec3::new(-0.25, 0.2 - 0.02, -0.55), Proj::Persp { fov_y: 58f32.to_radians() }, w as f32 / h as f32);
                    let mut fb = Fb::new(w * ss, h * ss, Vec3::new(0.55, 0.62, 0.72), Vec3::new(0.35, 0.3, 0.25));
                    let light = Light::golden();
                    for it in &items {
                        fb.draw_mesh(&cam, &it.mesh, &it.model, mat_color(&it.mat), it.emissive, &light, true, true);
                    }
                    let tile = fb.downsample(ss);
                    let (ox, oy) = ((i % 2) * w, (i / 2) * h);
                    for y in 0..h {
                        for x in 0..w {
                            out[(oy + y) * w * 2 + ox + x] = tile[y * w + x];
                        }
                    }
                }
                let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                p.push("../../../captures/level/kit/fp_viewmodels.png");
                write_png(&p, w * 2, h * 3, &out);
            }
            if want("contact_props") {
                let objs: Vec<(String, Vec<Item>)> = kit::toybox::all(nocturne_procgen::meshkit::Detail::High)
                    .into_iter()
                    .map(|p| (format!("{:?}", p.kind), vec![Item { mesh: p.mesh.clone(), mat: format!("{:?}", p.material), model: Mat4::IDENTITY, emissive: 0.0 }]))
                    .collect();
                contact("contact_props", "kit", &objs, 0.7, 0.35);
            }
            let _ = (piece_items as fn(&Piece) -> Vec<Item>, Vec2::ZERO);
        }
        "level" => level_views(filter.as_deref()),
        "stats" => level_stats(),
        _ => println!("unknown mode"),
    }
}


// ---------------------------------------------------------------- whole-level views

fn pick_lod(l: &kestrel_content::LevelDesc, mesh: usize, dist: f32) -> usize {
    let name = &l.meshes[mesh].name;
    let want = if dist > 150.0 { "#lod2" } else if dist > 60.0 { "#lod1" } else { return mesh };
    l.mesh_index(&format!("{name}{want}")).or_else(|| if want == "#lod2" { l.mesh_index(&format!("{name}#lod1")) } else { None }).unwrap_or(mesh)
}

fn terrain_albedo(m: &MeshData) -> MeshData {
    let mut o = m.clone();
    for c in o.colors.iter_mut() {
        let (r, g, b) = (c[0], c[1], c[2]);
        let s = (r + g + b).max(1e-3);
        let col = (Vec3::new(0.62, 0.47, 0.30) * r + Vec3::new(0.42, 0.33, 0.26) * g + Vec3::new(0.50, 0.40, 0.28) * b) / s;
        *c = [col.x, col.y, col.z, c[3]];
    }
    o
}

struct SceneCache {
    terrain: std::collections::HashMap<usize, MeshData>,
}

fn draw_level(fb: &mut Fb, cam: &Cam, l: &kestrel_content::LevelDesc, cache: &mut SceneCache, eye: Vec3, light: &Light, with_cols: bool, cull_r: f32) {
    let max_d = cull_r;
    for s in &l.statics {
        let pos = s.transform.pos;
        let mi0 = s.mesh;
        let bb = l.meshes[mi0].mesh.aabb();
        let c = s.transform.transform_point(bb.center());
        let rad = bb.half_extents().length() * s.transform.scale.max_element();
        let d = (c - eye).length() - rad;
        if d > max_d {
            continue;
        }
        let mi = pick_lod(l, mi0, d.max(0.0));
        let mat = &l.materials[s.material];
        let model = s.transform.matrix();
        if s.is_terrain {
            let m = cache.terrain.entry(mi).or_insert_with(|| terrain_albedo(&l.meshes[mi].mesh));
            fb.draw_mesh(cam, m, &model, Vec3::ONE, 0.0, light, true, true);
        } else {
            let em = if matches!(mat.name.as_str(), "emissive_panel" | "plasma") { 0.8 } else { 0.0 };
            fb.draw_mesh(cam, &l.meshes[mi].mesh, &model, mat_color(&to_camel(&mat.name)), em, light, true, true);
        }
        let _ = pos;
    }
    for b in &l.scatter {
        let mat = &l.materials[b.material];
        let col = mat_color(&to_camel(&mat.name));
        for t in &b.transforms {
            let d = (t.pos - eye).length();
            if d > max_d.min(260.0) {
                continue;
            }
            let mi = pick_lod(l, b.mesh, d);
            fb.draw_mesh(cam, &l.meshes[mi].mesh, &t.matrix(), col, 0.0, light, true, true);
        }
    }
    for d in &l.dynamics {
        let def = l.prop_def(d.kind).unwrap();
        if (d.transform.pos - eye).length() > 250.0 {
            continue;
        }
        let mat = &l.materials[def.material];
        fb.draw_mesh(cam, &l.meshes[def.mesh].mesh, &d.transform.matrix(), mat_color(&to_camel(&mat.name)), 0.0, light, true, true);
    }
    if with_cols {
        for s in &l.statics {
            for o in &s.colliders {
                fb.draw_obb(cam, o, Vec3::new(1.0, 0.9, 0.1), false);
            }
        }
    }
}

fn to_camel(snake: &str) -> String {
    // materials are named in snake_case by texgen; the colour table keys are CamelCase MaterialKind names
    snake.split('_').map(|w| { let mut c = w.chars(); match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() } }).collect()
}

fn draw_enemies(fb: &mut Fb, cam: &Cam, l: &kestrel_content::LevelDesc, light: &Light, scale_up: f32) {
    let asms = kit::all_assemblies(nocturne_procgen::meshkit::Detail::Medium);
    for e in &l.enemy_spawns {
        let (name, off) = match e.kind {
            kestrel_content::EnemyKind::Drone => ("drone", Vec3::ZERO),
            kestrel_content::EnemyKind::Walker => ("walker", Vec3::new(0.0, 0.86, 0.0)),
            kestrel_content::EnemyKind::Turret => ("turret", Vec3::ZERO),
        };
        let a = asms.iter().find(|a| a.name == name).unwrap();
        for it in asm_items(a) {
            let m = Mat4::from_translation(e.pos + off) * Mat4::from_scale(Vec3::splat(scale_up)) * it.model;
            fb.draw_mesh(cam, &it.mesh, &m, mat_color(&it.mat), it.emissive, light, true, true);
        }
    }
}

fn level_views(filter: Option<&str>) {
    let params = kestrel_content::LevelGenParams::fast();
    let t0 = std::time::Instant::now();
    let l = kestrel_content::generate_level(&params);
    println!("generated level in {:.2}s", t0.elapsed().as_secs_f32());
    let ss: usize = std::env::var("NOCTURNE_SS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let (w, h) = (1280usize, 800usize);
    let light = Light::golden();
    let mut cache = SceneCache { terrain: Default::default() };
    let outdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../captures/level");
    let want = |n: &str| filter.map(|f| n.contains(f)).unwrap_or(true);
    let sky_top = Vec3::new(0.35, 0.5, 0.8);
    let sky_bot = Vec3::new(0.95, 0.72, 0.5);
    let poi = |n: &str| l.points_of_interest.iter().find(|(k, _)| k == n).unwrap().1;

    if want("siteplan") {
        let cam = Cam { view: Mat4::look_at_down(), proj: Proj::Ortho { half_h: 132.0 }, near: 0.05, aspect: w as f32 / h as f32 };
        let mut fb = Fb::new(w * ss, h * ss, Vec3::new(0.2, 0.2, 0.22), Vec3::new(0.2, 0.2, 0.22));
        draw_level(&mut fb, &cam, &l, &mut cache, Vec3::new(0.0, 60.0, 0.0), &light, true, 1000.0);
        write_png(&outdir.join("siteplan.png"), w, h, &fb.downsample(ss));
    }
    let mut render = |name: &str, eye: Vec3, target: Vec3, fov: f32, enemies: bool, fb_ss: usize, cull: f32| {
        if !want(name) {
            return;
        }
        let cam = Cam::look(eye, target, Proj::Persp { fov_y: fov.to_radians() }, w as f32 / h as f32);
        let mut fb = Fb::new(w * fb_ss, h * fb_ss, sky_top, sky_bot);
        draw_level(&mut fb, &cam, &l, &mut cache, eye, &light, false, cull);
        if enemies {
            draw_enemies(&mut fb, &cam, &l, &light, 1.0);
        }
        write_png(&outdir.join(format!("{name}.png")), w, h, &fb.downsample(fb_ss));
    };
    let g = |x: f32, z: f32| l.heightfield.height_at(x, z);
    render("overview", Vec3::new(150.0, 125.0, 215.0), Vec3::new(0.0, 0.0, -10.0), 52.0, true, 1, 700.0);
    let sp = l.player_spawn.pos;
    render("view_spawn", sp + Vec3::new(0.0, 1.7, 0.0), sp + Vec3::new(0.0, 4.0, -60.0), 72.0, true, ss, 500.0);
    render("view_bunkers", Vec3::new(-8.0, g(-8.0, -6.0) + 1.7, -6.0), Vec3::new(0.0, g(0.0, -38.0) + 4.0, -38.0), 70.0, true, ss, 400.0);
    render("view_containers", Vec3::new(30.0, g(30.0, 8.0) + 1.7, 8.0), Vec3::new(58.0, 2.5, -14.0), 70.0, true, ss, 400.0);
    render("view_range", Vec3::new(-61.0, g(-61.0, 34.0) + 1.7, 34.0), Vec3::new(-61.0, 3.0, -60.0), 66.0, true, ss, 400.0);
    render("view_hangar", Vec3::new(-4.0, g(-4.0, 30.0) + 1.7, 30.0), Vec3::new(-16.0, 4.0, 58.0), 70.0, true, ss, 400.0);
    render("view_tanks", Vec3::new(8.0, g(8.0, 36.0) + 1.7, 36.0), Vec3::new(26.0, 2.0, 54.0), 70.0, true, ss, 400.0);
    render("view_radar", Vec3::new(-20.0, g(-20.0, -42.0) + 1.7, -42.0), Vec3::new(-32.0, g(-32.0, -66.0) + 7.0, -66.0), 66.0, true, ss, 500.0);
    render("view_gate", Vec3::new(0.0, g(0.0, 74.0) + 1.7, 74.0), Vec3::new(0.0, 3.0, 104.0), 70.0, true, ss, 400.0);
    let ov = poi("overlook");
    render("view_overlook", ov, Vec3::new(0.0, 4.0, 10.0), 62.0, true, 1, 900.0);
    let _ = (poi("yard"), Vec2::ZERO);
}

trait LookDown {
    fn look_at_down() -> Mat4;
}
impl LookDown for Mat4 {
    fn look_at_down() -> Mat4 {
        // camera above looking down -Y, screen up = -Z (north up), right = +X
        let (r, u, f) = (Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y);
        let eye = Vec3::new(0.0, 400.0, 0.0);
        Mat4::from_cols(Vec4::new(r.x, u.x, -f.x, 0.0), Vec4::new(r.y, u.y, -f.y, 0.0), Vec4::new(r.z, u.z, -f.z, 0.0), Vec4::new(-r.dot(eye), -u.dot(eye), f.dot(eye), 1.0))
    }
}


fn level_stats() {
    let params = if std::env::var("NOCTURNE_FULL").is_ok() { kestrel_content::LevelGenParams::default() } else { kestrel_content::LevelGenParams::fast() };
    let t0 = std::time::Instant::now();
    let l = kestrel_content::generate_level(&params);
    let dt = t0.elapsed().as_secs_f32();
    let tri = |m: usize| l.meshes[m].mesh.tri_count();
    let terrain: usize = l.statics.iter().filter(|s| s.is_terrain).map(|s| tri(s.mesh)).sum();
    let built: usize = l.statics.iter().filter(|s| !s.is_terrain).map(|s| tri(s.mesh)).sum();
    let scatter: usize = l.scatter.iter().map(|b| tri(b.mesh) * b.transforms.len()).sum();
    let scatter_n: usize = l.scatter.iter().map(|b| b.transforms.len()).sum();
    let dynamics: usize = l.dynamics.iter().map(|d| tri(l.prop_def(d.kind).unwrap().mesh)).sum();
    let parts: usize = l.parts.assemblies.values().flatten().map(|p| tri(p.mesh)).sum();
    let lods: usize = l.meshes.iter().filter(|m| m.name.contains("#lod")).count();
    let colliders: usize = l.statics.iter().map(|s| s.colliders.len()).sum();
    println!("generate_level({}) = {dt:.2}s", if std::env::var("NOCTURNE_FULL").is_ok() { "default 1024 textures" } else { "fast" });
    println!("statics {} ({} terrain chunks, {} colliders), meshes {} ({} LOD variants), materials {}", l.statics.len(), l.statics.iter().filter(|s| s.is_terrain).count(), colliders, l.meshes.len(), lods, l.materials.len());
    println!("triangles at LOD0: terrain {terrain}, built statics {built}, scatter {scatter} ({scatter_n} instances in {} batches), dynamics {dynamics} ({} props), total drawn {}", l.scatter.len(), l.dynamics.len(), terrain + built + scatter + dynamics);
    println!("parts library: {} assemblies, {} triangles LOD0 (not in scene)", l.parts.assemblies.len(), parts);
    println!("lights {}, enemy spawns {}, patrol points {}", l.lights.len(), l.enemy_spawns.len(), l.patrol_points.len());
    for (n, p) in &l.points_of_interest {
        println!("  POI {n}: ({:.1}, {:.1}, {:.1})", p.x, p.y, p.z);
    }
}
