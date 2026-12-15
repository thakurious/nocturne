//! Renders the nav grid, paths (raw vs smoothed), cover points and an ORCA circle test to PNGs under
//! `captures/ai/` (relative to the workspace root). Run: `cargo run --release -p nocturne_ai --example nav_debug`.

use glam::{Quat, Vec2, Vec3};
use nocturne_ai::nav::*;
use nocturne_ai::steering::*;
use nocturne_core::{Heightfield, Obb};
use std::path::PathBuf;

const SCALE: usize = 4; // pixels per nav cell
struct Img {
    w: usize,
    h: usize,
    px: Vec<[u8; 3]>,
}
impl Img {
    fn new(w: usize, h: usize, c: [u8; 3]) -> Self {
        Self { w, h, px: vec![c; w * h] }
    }
    fn set(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.px[y as usize * self.w + x as usize] = c;
        }
    }
    fn dot(&mut self, x: i32, y: i32, r: i32, c: [u8; 3]) {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r {
                    self.set(x + dx, y + dy, c);
                }
            }
        }
    }
    fn line(&mut self, a: (f32, f32), b: (f32, f32), thick: i32, c: [u8; 3]) {
        let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) as i32).max(1);
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.dot((a.0 + (b.0 - a.0) * t) as i32, (a.1 + (b.1 - a.1) * t) as i32, thick, c);
        }
    }
    fn save(&self, path: &PathBuf) {
        let f = std::fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), self.w as u32, self.h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        let data: Vec<u8> = self.px.iter().flat_map(|c| c.iter().copied()).collect();
        w.write_image_data(&data).unwrap();
        println!("wrote {}", path.display());
    }
}

fn wall(x0: f32, z0: f32, x1: f32, z1: f32, h: f32) -> Obb {
    Obb::axis_aligned(Vec3::new((x0 + x1) / 2.0, h / 2.0, (z0 + z1) / 2.0), Vec3::new((x1 - x0) / 2.0, h / 2.0, (z1 - z0) / 2.0))
}

fn world() -> (Heightfield, Vec<Obb>) {
    let n = 101;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-50.0, 0.0, -50.0));
    for iz in 0..n {
        for ix in 0..n {
            let (x, z) = (ix as f32 - 50.0, iz as f32 - 50.0);
            let mut h = 0.0;
            // steep rock outcrop top-right, gentle hill bottom-left, rim at the edges
            let d = ((x - 32.0).powi(2) + (z + 30.0).powi(2)).sqrt();
            if d < 9.0 {
                h += (9.0 - d) * 1.1;
            }
            let d2 = ((x + 28.0).powi(2) + (z - 28.0).powi(2)).sqrt();
            h += 3.0 * (-d2 * d2 / 90.0).exp();
            hf.heights[iz * n + ix] = h;
        }
    }
    let mut obs = vec![
        // walled compound with a doorway on the south and a gap on the east
        wall(-20.0, -20.0, -3.0, -19.0, 3.0),
        wall(3.0, -20.0, 20.0, -19.0, 3.0),
        wall(-20.0, 19.0, 20.0, 20.0, 3.0),
        wall(-20.0, -19.0, -19.0, 19.0, 3.0),
        wall(19.0, -19.0, 20.0, -6.0, 3.0),
        wall(19.0, 6.0, 20.0, 19.0, 3.0),
        // containers inside (a small maze)
        wall(-14.0, -10.0, -4.0, -8.5, 2.6),
        wall(-4.0, -10.0, -2.5, 2.0, 2.6),
        wall(2.0, -4.0, 14.0, -2.5, 2.6),
        wall(2.0, 6.0, 2.0 + 1.5, 19.0, 2.6),
        wall(-14.0, 6.0, -2.0, 7.5, 2.6),
    ];
    // a rotated building and a few barriers outside
    obs.push(Obb::new(Vec3::new(-35.0, 2.0, -25.0), Vec3::new(6.0, 2.0, 3.0), Quat::from_rotation_y(0.5)));
    obs.push(Obb::new(Vec3::new(35.0, 1.5, 25.0), Vec3::new(1.0, 1.5, 6.0), Quat::from_rotation_y(-0.3)));
    obs.push(Obb::new(Vec3::new(0.0, 1.5, 35.0), Vec3::new(8.0, 1.5, 0.6), Quat::IDENTITY));
    (hf, obs)
}

fn px(nav: &NavGrid, p: Vec3) -> (f32, f32) {
    let (ix, iz) = nav.cell_floor_pub(p);
    (ix as f32 * SCALE as f32 + SCALE as f32 / 2.0, iz as f32 * SCALE as f32 + SCALE as f32 / 2.0)
}

fn base_image(nav: &NavGrid, clearance: bool) -> Img {
    let (nx, nz) = nav.dims();
    let mut img = Img::new(nx * SCALE, nz * SCALE, [0, 0, 0]);
    for iz in 0..nz {
        for ix in 0..nx {
            let p = nav.cell_pos(ix, iz);
            let c = nav.clearance_at(p);
            let col = if nav.is_blocked(p) {
                [150, 30, 30]
            } else if clearance {
                let t = (c / 5.0).clamp(0.0, 1.0);
                if c < nav.params().agent_radius {
                    [200, 150, 30] // free but too tight for the default radius
                } else {
                    [(20.0 + 20.0 * t) as u8, (60.0 + 150.0 * t) as u8, (170.0 - 60.0 * t) as u8]
                }
            } else if c >= nav.params().agent_radius {
                [70, 80, 90]
            } else {
                [120, 100, 40]
            };
            for dy in 0..SCALE {
                for dx in 0..SCALE {
                    img.set((ix * SCALE + dx) as i32, (iz * SCALE + dy) as i32, col);
                }
            }
        }
    }
    img
}

fn main() {
    let out = PathBuf::from(std::env::var("NOCTURNE_AI_OUT").unwrap_or_else(|_| "captures/ai".into()));
    std::fs::create_dir_all(&out).unwrap();
    let (hf, obs) = world();
    let params = NavParams { agent_radius: 0.4, extra_component_radii: vec![1.0], ..NavParams::default() };
    let nav = NavGrid::build(&hf, &obs, &params);
    let (nx, nz) = nav.dims();
    println!("nav {nx}x{nz}, components {}", nav.component_count());

    // 1. grid: blocked / walkable / clearance
    base_image(&nav, true).save(&out.join("nav_clearance.png"));
    base_image(&nav, false).save(&out.join("nav_walkable.png"));

    // 2. paths before and after smoothing
    let mut img = base_image(&nav, false);
    let trips = [
        (Vec3::new(-45.0, 0.0, -45.0), Vec3::new(45.0, 0.0, 45.0)),
        (Vec3::new(0.0, 0.0, -30.0), Vec3::new(-12.0, 0.0, 12.0)),
        (Vec3::new(-45.0, 0.0, 40.0), Vec3::new(10.0, 0.0, 0.0)),
        (Vec3::new(45.0, 0.0, -45.0), Vec3::new(-8.0, 0.0, -14.0)),
    ];
    let mut s = PathSearch::new();
    for (a, b) in trips {
        let (mut raw, mut sm) = (Vec::new(), Vec::new());
        s.begin(&nav, a, b, 0.4);
        while s.step(&nav, 5000) == SearchStatus::Searching {}
        s.extract(&nav, &mut raw, false);
        s.extract(&nav, &mut sm, true);
        println!("path {:?}->{:?}: raw {} pts {:.1} m, smoothed {} pts {:.1} m, expanded {}", a, b, raw.len(), path_length_xz(&raw), sm.len(), path_length_xz(&sm), s.expanded);
        for w in raw.windows(2) {
            img.line(px(&nav, w[0]), px(&nav, w[1]), 0, [255, 90, 90]);
        }
        for w in sm.windows(2) {
            img.line(px(&nav, w[0]), px(&nav, w[1]), 1, [250, 230, 60]);
        }
        for p in &sm {
            img.dot(px(&nav, *p).0 as i32, px(&nav, *p).1 as i32, 3, [255, 255, 255]);
        }
        img.dot(px(&nav, a).0 as i32, px(&nav, a).1 as i32, 5, [60, 255, 90]);
        img.dot(px(&nav, b).0 as i32, px(&nav, b).1 as i32, 5, [80, 160, 255]);
    }
    // an unreachable goal inside a sealed spot is reported, not drawn
    img.save(&out.join("nav_paths.png"));

    // 3. cover points against one threat
    let mut img = base_image(&nav, false);
    let threat = Vec3::new(30.0, 1.6, 0.0);
    let los = |a: Vec3, b: Vec3| {
        let d = b - a;
        let n = (d.length() / 0.25).ceil().max(1.0) as i32;
        (0..=n).all(|i| !obs.iter().any(|o| o.contains_point(a + d * (i as f32 / n as f32))))
    };
    let cp = CoverParams::default();
    for me in [Vec3::new(10.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, -14.0), Vec3::new(-40.0, 0.0, 10.0), Vec3::new(20.0, 0.0, 30.0), Vec3::new(5.0, 0.0, -35.0)] {
        let Some(me) = nav.nearest_walkable(me, 6.0) else { continue };
        let mut l = los;
        match nav.find_cover(threat, me, 14.0, &cp, &mut l) {
            Some(c) => {
                println!("cover for {:?}: {:?} (score {:.1}, {} LOS checks)", me, c.pos, c.score, c.los_checks);
                img.line(px(&nav, me), px(&nav, c.pos), 0, [120, 255, 120]);
                img.dot(px(&nav, c.pos).0 as i32, px(&nav, c.pos).1 as i32, 4, [60, 255, 90]);
            }
            None => println!("no cover for {:?}", me),
        }
        img.dot(px(&nav, me).0 as i32, px(&nav, me).1 as i32, 4, [255, 255, 255]);
    }
    let tp = px(&nav, threat);
    img.dot(tp.0 as i32, tp.1 as i32, 7, [255, 40, 40]);
    // flank points around the threat for an approaching agent
    for side in [1.0, -1.0] {
        if let Some(f) = nav.flank_point(Vec3::new(-10.0, 0.0, 0.0), threat, 10.0, side, 0.0) {
            img.dot(px(&nav, f).0 as i32, px(&nav, f).1 as i32, 4, [255, 160, 40]);
        }
    }
    img.save(&out.join("nav_cover.png"));

    // 4. ORCA circle swap trajectories
    let n = 24;
    let radius = 10.0;
    let scale = 28.0;
    let size = 640;
    let mut img = Img::new(size, size, [18, 20, 26]);
    let to_px = |p: Vec2| ((p.x * scale) as f32 + size as f32 / 2.0, (p.y * scale) as f32 + size as f32 / 2.0);
    for a in 0..720 {
        let t = a as f32 / 720.0 * std::f32::consts::TAU;
        let p = to_px(Vec2::new(t.cos(), t.sin()) * radius);
        img.set(p.0 as i32, p.1 as i32, [60, 60, 70]);
    }
    let mut agents = Vec::new();
    let mut goals = Vec::new();
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let p = Vec2::new(a.cos(), a.sin()) * radius;
        agents.push(OrcaAgent::new(p, Vec2::ZERO, 0.4, 1.4, Vec2::ZERO));
        goals.push(-p);
    }
    let dt = 1.0 / 60.0;
    let mut orca = Orca::new(OrcaParams { time_horizon: 2.5, neighbor_dist: 8.0, max_neighbors: 16, dt, ..Default::default() });
    let mut vel = Vec::new();
    let mut min_ratio = f32::INFINITY;
    let mut t = 0.0;
    while t < 40.0 {
        for (a, g) in agents.iter_mut().zip(&goals) {
            let d = *g - a.pos;
            let l = d.length();
            a.pref_vel = if l > 1e-3 { d / l * a.max_speed.min(l / 0.5) } else { Vec2::ZERO };
        }
        orca.compute(&agents, &mut vel);
        for (i, (a, v)) in agents.iter_mut().zip(&vel).enumerate() {
            a.vel = *v;
            a.pos += *v * dt;
            if ((t / dt) as i32) % 3 == 0 {
                let hue = i as f32 / n as f32 * 6.0;
                let c = [(127.0 + 127.0 * (hue).sin()) as u8, (127.0 + 127.0 * (hue + 2.1).sin()) as u8, (127.0 + 127.0 * (hue + 4.2).sin()) as u8];
                let p = to_px(a.pos);
                img.dot(p.0 as i32, p.1 as i32, 1, c);
            }
        }
        for i in 0..n {
            for j in i + 1..n {
                min_ratio = min_ratio.min((agents[i].pos - agents[j].pos).length() / 0.8);
            }
        }
        t += dt;
        if agents.iter().zip(&goals).all(|(a, g)| (a.pos - *g).length() < 0.3) {
            break;
        }
    }
    for (a, g) in agents.iter().zip(&goals) {
        let p = to_px(a.pos);
        img.dot(p.0 as i32, p.1 as i32, 5, [255, 255, 255]);
        let q = to_px(*g);
        img.dot(q.0 as i32, q.1 as i32, 2, [255, 80, 80]);
    }
    println!("ORCA circle: finished at {t:.1}s, min pair distance {:.3} x 2r", min_ratio);
    img.save(&out.join("orca_circle.png"));
}
