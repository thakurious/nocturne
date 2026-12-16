use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use glam::Vec3;
use nocturne_fluid::{Collider, FluidStats};

pub fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("crate is inside engine/crates/")
        .to_path_buf()
}

pub fn captures_dir() -> PathBuf {
    let dir = workspace_root().join("captures").join("w4-W2");
    std::fs::create_dir_all(&dir).expect("create captures directory");
    dir
}

#[derive(Clone, Copy)]
pub struct View {
    pub x_min: f32,
    pub x_max: f32,
    pub y_min: f32,
    pub y_max: f32,
}

pub struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: usize, height: usize, background: [u8; 3]) -> Self {
        let mut pixels = vec![0u8; width * height * 3];
        for chunk in pixels.chunks_exact_mut(3) {
            chunk.copy_from_slice(&background);
        }
        Self { width, height, pixels }
    }

    fn to_px(&self, view: &View, x: f32, y: f32) -> (f32, f32) {
        let u = (x - view.x_min) / (view.x_max - view.x_min);
        let v = (y - view.y_min) / (view.y_max - view.y_min);
        (
            u * (self.width - 1) as f32,
            (1.0 - v) * (self.height - 1) as f32,
        )
    }

    fn set_px(&mut self, x: i32, y: i32, color: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = (y as usize * self.width + x as usize) * 3;
        self.pixels[idx] = color[0];
        self.pixels[idx + 1] = color[1];
        self.pixels[idx + 2] = color[2];
    }

    fn brighten_px(&mut self, x: i32, y: i32, grey: u8) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = (y as usize * self.width + x as usize) * 3;
        if grey > self.pixels[idx] {
            self.pixels[idx] = grey;
            self.pixels[idx + 1] = grey;
            self.pixels[idx + 2] = grey;
        }
    }

    fn disc(&mut self, cx: f32, cy: f32, radius: f32, grey: u8) {
        let r = radius.max(0.5);
        let x0 = (cx - r).floor() as i32;
        let x1 = (cx + r).ceil() as i32;
        let y0 = (cy - r).floor() as i32;
        let y1 = (cy + r).ceil() as i32;
        let r2 = r * r;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                if dx * dx + dy * dy <= r2 {
                    self.brighten_px(x, y, grey);
                }
            }
        }
    }

    pub fn line_px(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [u8; 3]) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = (x0 + dx * t).round() as i32;
            let y = (y0 + dy * t).round() as i32;
            self.set_px(x, y, color);
            self.set_px(x + 1, y, color);
            self.set_px(x, y + 1, color);
        }
    }

    pub fn line_world(
        &mut self,
        view: &View,
        a: (f32, f32),
        b: (f32, f32),
        color: [u8; 3],
    ) {
        let (ax, ay) = self.to_px(view, a.0, a.1);
        let (bx, by) = self.to_px(view, b.0, b.1);
        self.line_px(ax, ay, bx, by, color);
    }

    pub fn outline_box(
        &mut self,
        view: &View,
        min: Vec3,
        max: Vec3,
        color: [u8; 3],
    ) {
        let corners = [
            (min.x, min.y),
            (max.x, min.y),
            (max.x, max.y),
            (min.x, max.y),
        ];
        for i in 0..4 {
            self.line_world(view, corners[i], corners[(i + 1) % 4], color);
        }
    }

    pub fn outline_sphere(
        &mut self,
        view: &View,
        center: Vec3,
        radius: f32,
        color: [u8; 3],
    ) {
        let (cx, cy) = self.to_px(view, center.x, center.y);
        let sx = self.width as f32 / (view.x_max - view.x_min);
        let sy = self.height as f32 / (view.y_max - view.y_min);
        let r = radius * 0.5 * (sx + sy);
        let segments = 96;
        let mut prev = (cx + r, cy);
        for i in 1..=segments {
            let a = i as f32 / segments as f32 * std::f32::consts::TAU;
            let cur = (cx + r * a.cos(), cy + r * a.sin());
            self.line_px(prev.0, prev.1, cur.0, cur.1, color);
            prev = cur;
        }
    }

    pub fn outline_plane(
        &mut self,
        view: &View,
        point: Vec3,
        normal: Vec3,
        color: [u8; 3],
    ) {
        let len = (normal.x * normal.x + normal.y * normal.y).sqrt();
        if len <= 1.0e-6 {
            return;
        }
        let nx = normal.x / len;
        let ny = normal.y / len;
        let tx = -ny;
        let ty = nx;
        let span = (view.x_max - view.x_min).max(view.y_max - view.y_min) * 2.0;
        self.line_world(
            view,
            (point.x - tx * span, point.y - ty * span),
            (point.x + tx * span, point.y + ty * span),
            color,
        );
    }

    pub fn outline_collider(&mut self, view: &View, c: &Collider, color: [u8; 3]) {
        match *c {
            Collider::Box { min, max } => self.outline_box(view, min, max, color),
            Collider::Sphere { center, radius, .. } => {
                self.outline_sphere(view, center, radius, color)
            }
            Collider::Plane { point, normal } => self.outline_plane(view, point, normal, color),
        }
    }

    pub fn draw_particles(
        &mut self,
        view: &View,
        positions: &[Vec3],
        velocities: &[Vec3],
        speed_scale: f32,
        radius_px: f32,
    ) {
        for (p, v) in positions.iter().zip(velocities.iter()) {
            let speed = v.length();
            let t = (speed / speed_scale.max(1.0e-6)).clamp(0.0, 1.0);
            let grey = (32.0 + 223.0 * t) as u8;
            let (cx, cy) = self.to_px(view, p.x, p.y);
            self.disc(cx, cy, radius_px, grey);
        }
    }

    pub fn save_png(&self, path: &Path) {
        let file = File::create(path).expect("create PNG file");
        let mut enc = png::Encoder::new(BufWriter::new(file), self.width as u32, self.height as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("PNG header");
        writer.write_image_data(&self.pixels).expect("PNG data");
    }
}

#[allow(dead_code)]
pub fn stats_json_entry(image: usize, time: f32, s: &FluidStats) -> String {
    format!(
        "  {{\"image\": {}, \"time\": {:.3}, \"particles\": {}, \"total_mass\": {:.6}, \"kinetic_energy\": {:.6}, \"potential_energy\": {:.6}, \"max_speed\": {:.6}, \"min_density\": {:.3}, \"max_density\": {:.3}, \"substeps\": {}, \"step_ms\": {:.3}}}",
        image,
        time,
        s.particles,
        s.total_mass,
        s.kinetic_energy,
        s.potential_energy,
        s.max_speed,
        s.min_density,
        s.max_density,
        s.substeps,
        s.step_ms
    )
}
