//! W6-6 acoustics showcase: renders `storm_walk_indoor.wav`, `acoustic_field_map.png` (1280x800)
//! and `spectrogram_walkthrough.png` (1280x720) into `/data/nocturne-scratch/w6-6/`.
//!
//! Usage: nice -n 10 cargo run --release -p nocturne_audio --example acoustics_showcase

use nocturne_audio::acoustics::AcousticMixerBridge;
use nocturne_audio::analysis::{magnitude_spectrum, mono_of, spectrogram_rgb, spectral_centroid};
use nocturne_audio::occluder::*;
use nocturne_audio::propagation::*;
use nocturne_audio::synth::noise::White;
use nocturne_audio::wav::write_wav;
use nocturne_audio::*;
use nocturne_core::Vec3;
use std::f32::consts::TAU;
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

const SR: u32 = 48_000;
const OUT_DIR: &str = "/data/nocturne-scratch/w6-6";
const WALK_SECONDS: f32 = 6.0;
const MAP_W: usize = 960;
const MAP_H: usize = 720;
const MAP_TOP: usize = 40;

fn write_png(path: &Path, w: usize, h: usize, rgb: &[u8]) {
    let f = BufWriter::new(std::fs::File::create(path).unwrap());
    let mut enc = png::Encoder::new(f, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgb).unwrap();
}

// ---------------------------------------------------------------------------
// Scene: stone-walled cottage with an open front doorway + interior partition, in a courtyard.
// ---------------------------------------------------------------------------

struct ShowcaseScene {
    scene: AcousticScene,
    walk: Vec<(f32, Vec3)>,
    rain_pos: Vec3,
    thunder_pos: Vec3,
    bell_pos: Vec3,
    outdoor_start: Vec3,
}

fn add_h_wall(scene: &mut AcousticScene, x0: f32, x1: f32, y0: f32, y1: f32, z: f32, t: f32, mat: AcousticMaterial) {
    scene.add_box(Vec3::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, z), Vec3::new((x1 - x0).abs() * 0.5, (y1 - y0).abs() * 0.5, t * 0.5), mat);
}

fn add_v_wall(scene: &mut AcousticScene, x: f32, y0: f32, y1: f32, z0: f32, z1: f32, t: f32, mat: AcousticMaterial) {
    scene.add_box(Vec3::new(x, (y0 + y1) * 0.5, (z0 + z1) * 0.5), Vec3::new(t * 0.5, (y1 - y0).abs() * 0.5, (z1 - z0).abs() * 0.5), mat);
}

fn build_showcase_scene() -> ShowcaseScene {
    let mut scene = AcousticScene::new();
    let stone = AcousticMaterial::STONE;
    let timber = AcousticMaterial::TIMBER;
    let t = 0.3f32;
    // Floor + ceiling (full room x[-5,5], z[-4,4]).
    scene.add_box(Vec3::new(0.0, -t * 0.5, 0.0), Vec3::new(5.3, t * 0.5, 4.3), stone);
    scene.add_box(Vec3::new(0.0, 3.5 + t * 0.5, 0.0), Vec3::new(5.3, t * 0.5, 4.3), AcousticMaterial::BRICK);
    // Back and side walls.
    add_h_wall(&mut scene, -5.3, 5.3, 0.0, 3.8, -4.15, t, stone);
    add_v_wall(&mut scene, -5.15, 0.0, 3.8, -4.3, 4.3, t, stone);
    add_v_wall(&mut scene, 5.15, 0.0, 3.8, -4.3, 4.3, t, stone);
    // Front wall at z = 4.15 with a 1.4 m doorway centred at x = -0.5, height 2.4 m.
    add_h_wall(&mut scene, -5.3, -1.2, 0.0, 3.8, 4.15, t, stone);
    add_h_wall(&mut scene, 0.2, 5.3, 0.0, 3.8, 4.15, t, stone);
    add_h_wall(&mut scene, -1.2, 0.2, 2.4, 3.8, 4.15, t, stone);
    scene.add_portal(AcousticPortal::new(1, Vec3::new(-0.5, 1.2, 4.15), Vec3::Z, [0.7, 1.2], 1.0));
    // Interior timber partition at x = 2.0, doorway z in [0.3, 1.7].
    add_v_wall(&mut scene, 2.0, 0.0, 3.5, -4.0, 0.3, 0.25, timber);
    add_v_wall(&mut scene, 2.0, 0.0, 3.5, 1.7, 4.0, 0.25, timber);
    add_v_wall(&mut scene, 2.0, 2.4, 3.5, 0.3, 1.7, 0.25, timber);
    scene.add_portal(AcousticPortal::new(2, Vec3::new(2.0, 1.2, 1.0), Vec3::X, [0.7, 1.2], 1.0));
    // Courtyard low stone walls on the left/right, open to the storm at +z.
    add_v_wall(&mut scene, -7.6, 0.0, 1.7, -2.0, 9.0, t, stone);
    add_v_wall(&mut scene, 7.6, 0.0, 1.7, -2.0, 9.0, t, stone);
    // A short courtyard cross-wall so the outdoor field map shows a clear shadow as well.
    add_h_wall(&mut scene, -7.6, -3.2, 0.0, 1.7, 6.9, t, stone);
    scene.rebuild_bvh();

    let walk = vec![
        (0.0, Vec3::new(0.8, 1.6, 8.2)),
        (1.4, Vec3::new(0.4, 1.6, 5.6)),
        (2.6, Vec3::new(-0.5, 1.6, 4.15)),
        (3.6, Vec3::new(-0.5, 1.6, 1.0)),
        (6.0, Vec3::new(-0.5, 1.6, 0.55)),
    ];
    ShowcaseScene {
        scene,
        walk,
        rain_pos: Vec3::new(0.0, 7.0, 4.0),
        thunder_pos: Vec3::new(55.0, 25.0, -55.0),
        bell_pos: Vec3::new(4.5, 2.6, 6.8),
        outdoor_start: Vec3::new(0.8, 1.6, 8.2),
    }
}

fn pos_at(walk: &[(f32, Vec3)], t: f32) -> Vec3 {
    if t <= walk[0].0 {
        return walk[0].1;
    }
    for w in walk.windows(2) {
        let (t0, p0) = w[0];
        let (t1, p1) = w[1];
        if t <= t1 {
            let f = ((t - t0) / (t1 - t0).max(1e-4)).clamp(0.0, 1.0);
            return p0.lerp(p1, f);
        }
    }
    walk[walk.len() - 1].1
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---------------------------------------------------------------------------
// Audio synthesis: storm rain, distant thunder and a courtyard bell.
// ---------------------------------------------------------------------------

fn synth_rain(secs: f32) -> SoundBuffer {
    let n = (secs * SR as f32) as usize;
    let mut w = White::new(0x5241_494E);
    let mut low = 0.0f32;
    let mut slow = 0.0f32;
    let mut s = vec![0.0f32; n];
    for (i, v) in s.iter_mut().enumerate() {
        let x = w.tick();
        low += 0.32 * (x - low);
        slow += 0.015 * (x - slow);
        let bright = x - low * 0.65;
        let body = low * 0.55 + slow * 1.6;
        let env = ((i as f32) / 480.0).min(1.0) * (((n - 1 - i) as f32) / 480.0).min(1.0);
        *v = (bright * 0.42 + body * 0.35) * 0.55 * env;
    }
    SoundBuffer::mono(SR, s)
}

fn synth_thunder(secs: f32) -> SoundBuffer {
    let n = (secs * SR as f32) as usize;
    let mut w = White::new(0x5448_554E);
    let mut lp1 = 0.0f32;
    let mut lp2 = 0.0f32;
    let mut s = vec![0.0f32; n];
    for (i, v) in s.iter_mut().enumerate() {
        let t = i as f32 / SR as f32;
        let x = w.tick();
        lp1 += 0.020 * (x - lp1);
        lp2 += 0.006 * (x - lp2);
        let env = (t / 0.35).min(1.0) * (-t * 0.85).exp();
        let rumble = (lp1 * 2.8 + lp2 * 5.5) * env;
        let crackle = (t * 38.0).sin() * 0.05 * (-t * 3.5).exp();
        *v = (rumble + crackle) * 0.85;
    }
    SoundBuffer::mono(SR, s)
}

fn synth_bell(secs: f32) -> SoundBuffer {
    let n = (secs * SR as f32) as usize;
    let partials = [(1.0f32, 0.56f32), (2.01, 0.25), (2.98, 0.15), (4.10, 0.085), (5.40, 0.045)];
    let base = 523.25f32;
    let s: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            let mut v = 0.0f32;
            for (ratio, amp) in partials {
                v += amp * (TAU * base * ratio * t).sin() * (-t * (2.8 + ratio)).exp();
            }
            v * 0.42
        })
        .collect();
    SoundBuffer::mono(SR, s)
}

fn spatial_params(bus: Bus, pos: Vec3, min_dist: f32, max_dist: f32, rolloff: f32, gain: f32, looped: bool, reverb_send: f32, delay: f32) -> PlayParams {
    PlayParams {
        bus,
        gain,
        pitch: 1.0,
        looped,
        spatial: Some(Spatial { pos, vel: Vec3::ZERO, min_dist, max_dist, rolloff }),
        priority: 200,
        occlusion: 0.0,
        reverb_send,
        start_delay_s: delay,
        seed: 0,
    }
}

struct WalkMetrics {
    audio: Vec<f32>,
    exposure_curve: Vec<f32>,
    centroid_outdoor: f32,
    centroid_indoor: f32,
    rms_outdoor_db: f32,
    rms_indoor_db: f32,
    peak: f32,
    clipped: usize,
    non_finite: usize,
    max_jump: f32,
}

fn rms_db(x: &[f32]) -> f32 {
    let r = nocturne_audio::synth::loudness::rms(x);
    if r <= 1e-12 {
        -120.0
    } else {
        20.0 * r.log10()
    }
}

fn render_storm_walk() -> WalkMetrics {
    let mut sc = build_showcase_scene();
    let rain = synth_rain(2.0);
    let thunder = synth_thunder(4.0);
    let bell = synth_bell(3.0);
    let mut engine = AudioEngine::offline(SR);
    let rain_s = engine.register(rain);
    let thunder_s = engine.register(thunder);
    let bell_s = engine.register(bell);
    let h_rain = engine.play(
        rain_s,
        spatial_params(Bus::Ambience, sc.rain_pos, 7.0, 160.0, 0.8, 0.62, true, 0.12, 0.0),
    );
    let h_thunder_a = engine.play(
        thunder_s,
        spatial_params(Bus::Ambience, sc.thunder_pos, 120.0, 420.0, 0.35, 0.92, false, 0.10, 0.45),
    );
    let h_thunder_b = engine.play(
        thunder_s,
        spatial_params(Bus::Ambience, sc.thunder_pos, 120.0, 420.0, 0.35, 0.78, false, 0.10, 3.30),
    );
    let h_bell = engine.play(
        bell_s,
        spatial_params(Bus::Ambience, sc.bell_pos, 4.0, 100.0, 1.0, 0.72, true, 0.22, 0.0),
    );
    let mut bridge = AcousticMixerBridge::new();
    bridge.track_voice(h_rain, sc.rain_pos, 1.2);
    bridge.track_voice(h_thunder_a, sc.thunder_pos, 1.5);
    bridge.track_voice(h_thunder_b, sc.thunder_pos, 1.5);
    bridge.track_voice(h_bell, sc.bell_pos, 0.3);
    engine.set_listener(sc.outdoor_start, -Vec3::Z, Vec3::Y, Vec3::ZERO);

    let total = (WALK_SECONDS * SR as f32) as usize;
    let block = 128usize;
    let dt = block as f32 / SR as f32;
    let blocks = total / block;
    let mut audio = Vec::with_capacity(total * 2);
    let mut exposure_curve = Vec::with_capacity(blocks);
    let mut prev_pos = sc.outdoor_start;
    for blk in 0..blocks {
        let t = blk as f32 * dt;
        let pos = pos_at(&sc.walk, t);
        let vel = (pos - prev_pos) / dt;
        prev_pos = pos;
        engine.set_listener(pos, -Vec3::Z, Vec3::Y, vel);
        // Door swings shut behind the listener (4.0 .. 4.8 s) while the interior door stays open.
        let open1 = 1.0 - smoothstep(4.0, 4.8, t);
        sc.scene.set_portal_openness(1, open1);
        let room = bridge.update(&mut engine, &sc.scene, dt);
        exposure_curve.push(room.outdoor_exposure);
        let out = engine.render(block);
        audio.extend_from_slice(&out);
    }
    write_wav(Path::new(OUT_DIR).join("storm_walk_indoor.wav"), SR, 2, &audio).unwrap();

    let mono = mono_of(&audio, 2);
    let seg = |a: f32, b: f32| -> Vec<f32> { mono[(a * SR as f32) as usize..(b * SR as f32) as usize].to_vec() };
    let outdoor = seg(0.3, 1.9);
    let indoor = seg(4.9, 5.9);
    let centroid_outdoor = spectral_centroid(&outdoor, SR as f32);
    let centroid_indoor = spectral_centroid(&indoor, SR as f32);
    let rms_outdoor_db = rms_db(&outdoor);
    let rms_indoor_db = rms_db(&indoor);
    let peak = audio.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let clipped = audio.iter().filter(|x| x.abs() >= 0.9999).count();
    let non_finite = audio.iter().filter(|x| !x.is_finite()).count();
    let mut max_jump = 0.0f32;
    for w in audio.chunks_exact(2).collect::<Vec<_>>().windows(2) {
        max_jump = max_jump.max((w[1][0] - w[0][0]).abs());
    }
    WalkMetrics {
        audio,
        exposure_curve,
        centroid_outdoor,
        centroid_indoor,
        rms_outdoor_db,
        rms_indoor_db,
        peak,
        clipped,
        non_finite,
        max_jump,
    }
}

// ---------------------------------------------------------------------------
// Room acoustic probes + 32-source performance benchmark.
// ---------------------------------------------------------------------------

fn add_room(scene: &mut AcousticScene, w: f32, h: f32, d: f32, t: f32, material: AcousticMaterial) {
    let hx = w * 0.5;
    let hz = d * 0.5;
    scene.add_box(Vec3::new(0.0, -t * 0.5, 0.0), Vec3::new(hx + t, t * 0.5, hz + t), material);
    scene.add_box(Vec3::new(0.0, h + t * 0.5, 0.0), Vec3::new(hx + t, t * 0.5, hz + t), material);
    scene.add_box(Vec3::new(-hx - t * 0.5, h * 0.5, 0.0), Vec3::new(t * 0.5, h * 0.5 + t, hz + t), material);
    scene.add_box(Vec3::new(hx + t * 0.5, h * 0.5, 0.0), Vec3::new(t * 0.5, h * 0.5 + t, hz + t), material);
    scene.add_box(Vec3::new(0.0, h * 0.5, -hz - t * 0.5), Vec3::new(hx + t, h * 0.5 + t, t * 0.5), material);
    scene.add_box(Vec3::new(0.0, h * 0.5, hz + t * 0.5), Vec3::new(hx + t, h * 0.5 + t, t * 0.5), material);
}

fn probe_rooms() -> (RoomAcoustics, RoomAcoustics, RoomAcoustics) {
    let solver = AcousticSolver::default();
    let open_field = solver.evaluate_listener_room(&AcousticScene::new(), Vec3::new(0.0, 1.5, 0.0));
    let mut cottage = AcousticScene::new();
    add_room(&mut cottage, 8.0, 3.0, 6.0, 0.2, AcousticMaterial::TIMBER);
    cottage.rebuild_bvh();
    let timber_cottage = solver.evaluate_listener_room(&cottage, Vec3::new(0.0, 1.5, 0.0));
    let mut hall = AcousticScene::new();
    add_room(&mut hall, 14.0, 7.0, 10.0, 0.3, AcousticMaterial::STONE);
    hall.rebuild_bvh();
    let stone_hall = solver.evaluate_listener_room(&hall, Vec3::new(0.0, 3.5, 0.0));
    (open_field, timber_cottage, stone_hall)
}

fn build_village_60_boxes() -> AcousticScene {
    let mut scene = AcousticScene::new();
    for gx in 0..4 {
        for gz in 0..3 {
            let cx = gx as f32 * 12.0 - 18.0;
            let cz = gz as f32 * 12.0 - 12.0;
            let (w, d, h, t) = (7.0f32, 7.0f32, 3.2f32, 0.2f32);
            let mat = match (gx + gz) % 3 {
                0 => AcousticMaterial::TIMBER,
                1 => AcousticMaterial::BRICK,
                _ => AcousticMaterial::STONE,
            };
            scene.add_box(Vec3::new(cx, -t * 0.5, cz), Vec3::new(w * 0.5 + t, t * 0.5, d * 0.5 + t), mat);
            scene.add_box(Vec3::new(cx, h + t * 0.5, cz), Vec3::new(w * 0.5 + t, t * 0.5, d * 0.5 + t), mat);
            scene.add_box(Vec3::new(cx - w * 0.5 - t * 0.5, h * 0.5, cz), Vec3::new(t * 0.5, h * 0.5 + t, d * 0.5 + t), mat);
            scene.add_box(Vec3::new(cx + w * 0.5 + t * 0.5, h * 0.5, cz), Vec3::new(t * 0.5, h * 0.5 + t, d * 0.5 + t), mat);
            scene.add_box(Vec3::new(cx, h * 0.5, cz + d * 0.5 + t * 0.5), Vec3::new(w * 0.5 + t, h * 0.5 + t, t * 0.5), mat);
        }
    }
    scene.add_portal(AcousticPortal::new(1, Vec3::new(-18.0, 1.2, -8.5), Vec3::Z, [0.7, 1.2], 1.0));
    scene.add_portal(AcousticPortal::new(2, Vec3::new(-6.0, 1.2, -8.5), Vec3::Z, [0.7, 1.2], 0.7));
    scene.add_portal(AcousticPortal::new(3, Vec3::new(6.0, 1.2, 3.5), Vec3::Z, [0.7, 1.2], 0.2));
    scene.rebuild_bvh();
    scene
}

/// Returns average milliseconds per frame (32 spatial sources + 1 room probe).
fn benchmark_32_sources() -> (f32, f32) {
    let scene = build_village_60_boxes();
    let solver = AcousticSolver::default();
    let listener = Vec3::new(0.0, 1.6, 0.0);
    let sources: Vec<Vec3> = (0..32)
        .map(|i| {
            let a = i as f32 * 0.77;
            let r = 4.0 + (i % 8) as f32 * 3.0;
            Vec3::new(r * a.cos(), 1.4 + (i % 3) as f32 * 0.5, r * a.sin())
        })
        .collect();
    for s in &sources {
        let _ = solver.evaluate_source(&scene, listener, *s, 0.35);
    }
    let _ = solver.evaluate_listener_room(&scene, listener);
    let frames = 200usize;
    let mut acc = 0.0f32;
    let t0 = Instant::now();
    for _ in 0..frames {
        for s in &sources {
            let p = solver.evaluate_source(&scene, listener, *s, 0.35);
            acc += p.combined_gain;
        }
        acc += solver.evaluate_listener_room(&scene, listener).enclosure;
    }
    let elapsed = t0.elapsed();
    let _ = acc;
    let ms = elapsed.as_secs_f32() * 1000.0 / frames as f32;
    (ms, ms * 1000.0)
}

// ---------------------------------------------------------------------------
// Canvas drawing helpers + compact 5x7 bitmap font.
// ---------------------------------------------------------------------------

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize, bg: (u8, u8, u8)) -> Self {
        let mut px = vec![0u8; w * h * 3];
        for c in px.chunks_exact_mut(3) {
            c[0] = bg.0;
            c[1] = bg.1;
            c[2] = bg.2;
        }
        Self { w, h, px }
    }
    fn set(&mut self, x: i32, y: i32, c: (u8, u8, u8)) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let o = (y as usize * self.w + x as usize) * 3;
        self.px[o] = c.0;
        self.px[o + 1] = c.1;
        self.px[o + 2] = c.2;
    }
    fn blend(&mut self, x: i32, y: i32, c: (u8, u8, u8), a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let o = (y as usize * self.w + x as usize) * 3;
        let a = a.clamp(0.0, 1.0);
        self.px[o] = (self.px[o] as f32 * (1.0 - a) + c.0 as f32 * a) as u8;
        self.px[o + 1] = (self.px[o + 1] as f32 * (1.0 - a) + c.1 as f32 * a) as u8;
        self.px[o + 2] = (self.px[o + 2] as f32 * (1.0 - a) + c.2 as f32 * a) as u8;
    }
    fn fill_rect(&mut self, x0: i32, y0: i32, w: i32, h: i32, c: (u8, u8, u8)) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                self.set(x, y, c);
            }
        }
    }
    fn blend_rect(&mut self, x0: i32, y0: i32, w: i32, h: i32, c: (u8, u8, u8), a: f32) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                self.blend(x, y, c, a);
            }
        }
    }
    fn rect_outline(&mut self, x0: i32, y0: i32, w: i32, h: i32, c: (u8, u8, u8)) {
        for x in x0..x0 + w {
            self.set(x, y0, c);
            self.set(x, y0 + h - 1, c);
        }
        for y in y0..y0 + h {
            self.set(x0, y, c);
            self.set(x0 + w - 1, y, c);
        }
    }
    fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: (u8, u8, u8), thick: i32) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let (mut x, mut y) = (x0, y0);
        loop {
            let r = thick / 2;
            for oy in -r..=r {
                for ox in -r..=r {
                    self.set(x + ox, y + oy, c);
                }
            }
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }
    fn dashed_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: (u8, u8, u8), thick: i32, dash: i32, gap: i32) {
        let steps = ((x1 - x0).abs().max((y1 - y0).abs())).max(1);
        let period = (dash + gap).max(1);
        for i in 0..=steps {
            if (i % period) >= dash {
                continue;
            }
            let f = i as f32 / steps as f32;
            let x = x0 as f32 + (x1 - x0) as f32 * f;
            let y = y0 as f32 + (y1 - y0) as f32 * f;
            let r = thick / 2;
            for oy in -r..=r {
                for ox in -r..=r {
                    self.set(x.round() as i32 + ox, y.round() as i32 + oy, c);
                }
            }
        }
    }
    fn circle(&mut self, cx: i32, cy: i32, r: i32, c: (u8, u8, u8), filled: bool, thick: i32) {
        for y in -r..=r {
            for x in -r..=r {
                let d2 = x * x + y * y;
                if filled {
                    if d2 <= r * r {
                        self.set(cx + x, cy + y, c);
                    }
                } else {
                    let inner = (r - thick).max(0);
                    if d2 <= r * r && d2 >= inner * inner {
                        self.set(cx + x, cy + y, c);
                    }
                }
            }
        }
    }
    fn text(&mut self, x: i32, y: i32, scale: i32, c: (u8, u8, u8), s: &str) {
        let mut cx = x;
        for ch in s.chars() {
            let g = glyph(ch.to_ascii_uppercase());
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                self.set(cx + col * scale + sx, y + row as i32 * scale + sy, c);
                            }
                        }
                    }
                }
            }
            cx += 6 * scale;
        }
    }
}

fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '.' => [0, 0, 0, 0, 0, 0b00110, 0b00110],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ':' => [0, 0b00110, 0b00110, 0, 0b00110, 0b00110, 0],
        '%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '>' => [0b10000, 0b01000, 0b00100, 0b00010, 0b00100, 0b01000, 0b10000],
        _ => [0; 7],
    }
}

// ---------------------------------------------------------------------------
// Acoustic field map (1280x800).
// ---------------------------------------------------------------------------

fn lp_color(t: f32) -> (f32, f32, f32) {
    let stops: [(f32, [f32; 3]); 5] = [
        (0.0, [10.0, 26.0, 92.0]),
        (0.25, [46.0, 40.0, 150.0]),
        (0.5, [152.0, 52.0, 132.0]),
        (0.75, [246.0, 128.0, 48.0]),
        (1.0, [255.0, 238.0, 160.0]),
    ];
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if t <= w[1].0 {
            let u = (t - w[0].0) / (w[1].0 - w[0].0);
            return (
                w[0].1[0] + (w[1].1[0] - w[0].1[0]) * u,
                w[0].1[1] + (w[1].1[1] - w[0].1[1]) * u,
                w[0].1[2] + (w[1].1[2] - w[0].1[2]) * u,
            );
        }
    }
    (255.0, 238.0, 160.0)
}

fn draw_field_map(sc: &ShowcaseScene, rooms: (RoomAcoustics, RoomAcoustics, RoomAcoustics)) {
    let solver = AcousticSolver::default();
    let source = Vec3::new(4.0, 1.6, 7.5);
    let listener = Vec3::new(-0.8, 1.6, 0.8);
    let (xmin, xmax) = (-13.0f32, 13.0f32);
    let (zmin, zmax) = (-9.0f32, 10.5f32);
    let grid_w = 240usize;
    let grid_h = 180usize;
    let mut gain_grid = vec![0.0f32; grid_w * grid_h];
    let mut lp_grid = vec![0.0f32; grid_w * grid_h];
    for gy in 0..grid_h {
        let z = zmax - (gy as f32 + 0.5) / grid_h as f32 * (zmax - zmin);
        for gx in 0..grid_w {
            let x = xmin + (gx as f32 + 0.5) / grid_w as f32 * (xmax - xmin);
            let p = solver.evaluate_source(&sc.scene, Vec3::new(x, 1.6, z), source, 0.35);
            let idx = gy * grid_w + gx;
            gain_grid[idx] = p.combined_gain;
            lp_grid[idx] = p.lowpass_hz;
        }
    }
    let mut cv = Canvas::new(1280, 800, (12, 14, 20));
    // Heatmap region: 960 x 720 at y = 40.
    for py in 0..MAP_H {
        let fy = (py as f32 + 0.5) / 4.0 - 0.5;
        let y0 = fy.floor().max(0.0) as usize;
        let y1 = (y0 + 1).min(grid_h - 1);
        let ty = (fy - fy.floor()).clamp(0.0, 1.0);
        for px in 0..MAP_W {
            let fx = (px as f32 + 0.5) / 4.0 - 0.5;
            let x0 = fx.floor().max(0.0) as usize;
            let x1 = (x0 + 1).min(grid_w - 1);
            let tx = (fx - fx.floor()).clamp(0.0, 1.0);
            let s = |g: &[f32]| -> f32 {
                let a = g[y0 * grid_w + x0];
                let b = g[y0 * grid_w + x1];
                let c = g[y1 * grid_w + x0];
                let d = g[y1 * grid_w + x1];
                (a * (1.0 - tx) + b * tx) * (1.0 - ty) + (c * (1.0 - tx) + d * tx) * ty
            };
            let gain = s(&gain_grid).clamp(1e-4, 1.0);
            let lp = s(&lp_grid).clamp(300.0, 20000.0);
            let db = 20.0 * gain.log10();
            let bright = ((db + 38.0) / 38.0).clamp(0.0, 1.0).powf(0.62);
            let t = (lp / 300.0).ln() / (20000.0f32 / 300.0).ln();
            let (r, g, b) = lp_color(t);
            let amb = 0.08;
            let col = (
                ((r * bright + amb * 10.0) as f32).min(255.0) as u8,
                ((g * bright + amb * 14.0) as f32).min(255.0) as u8,
                ((b * bright + amb * 26.0) as f32).min(255.0) as u8,
            );
            cv.set(px as i32, (MAP_TOP + py) as i32, col);
        }
    }
    let w2px = |x: f32, z: f32| -> (i32, i32) {
        let px = (x - xmin) / (xmax - xmin) * MAP_W as f32;
        let py = (zmax - z) / (zmax - zmin) * MAP_H as f32;
        (px.round() as i32, MAP_TOP as i32 + py.round() as i32)
    };
    // Walls (vertical boxes crossing y = 1.6).
    for b in sc.scene.boxes() {
        let y_min = b.center.y - b.half_extents.y;
        let y_max = b.center.y + b.half_extents.y;
        if !(y_min <= 1.6 && y_max >= 1.6) {
            continue;
        }
        let (x0, z0) = (b.center.x - b.half_extents.x, b.center.z - b.half_extents.z);
        let (x1, z1) = (b.center.x + b.half_extents.x, b.center.z + b.half_extents.z);
        let (px0, py0) = w2px(x0, z1);
        let (px1, py1) = w2px(x1, z0);
        let rw = (px1 - px0).max(1);
        let rh = (py1 - py0).max(1);
        cv.blend_rect(px0, py0, rw, rh, (188, 192, 204), 0.86);
        cv.rect_outline(px0, py0, rw, rh, (34, 38, 48));
    }
    // Portals: draw the doorway plane across the wall gap.
    for p in sc.scene.portals() {
        let open = p.openness > 0.5;
        let col = if open { (54, 245, 168) } else { (245, 72, 72) };
        let (u, _v) = {
            let n = p.normal.normalize();
            let up = if n.y.abs() < 0.95 { Vec3::Y } else { Vec3::Z };
            let u = n.cross(up).normalize();
            (u, u.cross(n))
        };
        let a = p.center - u * p.half_extents[0];
        let b = p.center + u * p.half_extents[0];
        let (ax, ay) = w2px(a.x, a.z);
        let (bx, by) = w2px(b.x, b.z);
        cv.line(ax, ay, bx, by, col, 5);
        cv.circle(ax, ay, 5, col, true, 1);
        cv.circle(bx, by, 5, col, true, 1);
        let (cx, cy) = w2px(p.center.x, p.center.z);
        cv.circle(cx, cy, 8, col, false, 2);
    }
    let (sx, sy) = w2px(source.x, source.z);
    let (lx, ly) = w2px(listener.x, listener.z);
    // Direct ray (blocked) dashed red.
    cv.dashed_line(sx, sy, lx, ly, (255, 84, 76), 3, 14, 9);
    // Diffraction rays through the open front doorway (-0.5, 1.2, 4.15) and its edges.
    let door = Vec3::new(-0.5, 1.2, 4.15);
    let (dx, dy) = w2px(door.x, door.z);
    let door_edges = [Vec3::new(-1.2, 1.2, 4.15), Vec3::new(0.2, 1.2, 4.15)];
    for e in door_edges {
        let (ex, ey) = w2px(e.x, e.z);
        cv.dashed_line(sx, sy, ex, ey, (88, 206, 255), 2, 8, 6);
        cv.dashed_line(ex, ey, lx, ly, (88, 206, 255), 2, 8, 6);
    }
    cv.line(sx, sy, dx, dy, (112, 232, 255), 3);
    cv.line(dx, dy, lx, ly, (112, 232, 255), 3);
    cv.circle(dx, dy, 9, (136, 244, 255), false, 2);
    // Listener walk path from the rendered storm walk.
    let mut prev: Option<(i32, i32)> = None;
    for i in 0..=120 {
        let t = i as f32 / 120.0 * WALK_SECONDS;
        let p = pos_at(&sc.walk, t);
        let (px, py) = w2px(p.x, p.z);
        if let Some((qx, qy)) = prev {
            cv.line(qx, qy, px, py, (255, 224, 92), 3);
        }
        prev = Some((px, py));
        if i % 15 == 0 {
            cv.circle(px, py, 4, (255, 236, 128), true, 1);
        }
    }
    // Source and listener markers.
    cv.circle(sx, sy, 16, (255, 96, 72), false, 3);
    for rr in [24, 32] {
        cv.circle(sx, sy, rr, (255, 110, 84), false, 1);
    }
    cv.circle(sx, sy, 8, (255, 224, 180), true, 1);
    cv.circle(lx, ly, 10, (255, 255, 255), true, 1);
    cv.circle(lx, ly, 14, (120, 232, 255), false, 2);
    // Title strip above the map.
    cv.text(18, 12, 2, (238, 242, 250), "ACOUSTIC FIELD MAP  SPL + LOWPASS");
    cv.text(770, 16, 1, (150, 162, 182), "OPEN DOOR PORTAL 1280X800");
    // Right legend / stats panel.
    let px0 = 960i32;
    cv.fill_rect(px0, 0, 320, 800, (17, 20, 28));
    cv.fill_rect(px0, 0, 3, 800, (44, 50, 66));
    cv.text(px0 + 18, 24, 2, (244, 246, 252), "ACOUSTIC FIELD");
    cv.text(px0 + 18, 50, 1, (150, 164, 190), "W6-6 OCCLUSION + DIFFRACTION");
    // dB + lowpass swatches.
    cv.text(px0 + 18, 92, 1, (220, 228, 242), "HEATMAP: SPL (DB) + LOWPASS");
    for x in 0..120 {
        let t = x as f32 / 119.0;
        let (r, g, b) = lp_color(t);
        let bright = 0.28 + 0.72 * t;
        for y in 0..16 {
            cv.set(px0 + 18 + x as i32, 116 + y, ((r * bright) as u8, (g * bright) as u8, (b * bright) as u8));
        }
    }
    cv.text(px0 + 18, 138, 1, (160, 176, 204), "300 HZ  DARK MUFFLED");
    cv.text(px0 + 18, 152, 1, (160, 176, 204), "20 KHZ  BRIGHT OPEN");
    // Legend entries.
    let legend: [((u8, u8, u8), &str); 6] = [
        ((54, 245, 168), "OPEN DOOR PORTAL"),
        ((188, 192, 204), "STONE WALL"),
        ((112, 232, 255), "PORTAL DIFFRACTION"),
        ((255, 84, 76), "DIRECT RAY BLOCKED"),
        ((255, 224, 92), "LISTENER WALK PATH"),
        ((255, 255, 255), "LISTENER / SOURCE"),
    ];
    for (i, (col, label)) in legend.iter().enumerate() {
        let y = 190 + i as i32 * 28;
        cv.fill_rect(px0 + 18, y, 20, 12, *col);
        cv.rect_outline(px0 + 18, y, 20, 12, (80, 88, 108));
        cv.text(px0 + 48, y + 2, 1, (222, 230, 244), label);
    }
    // Propagation values at the map listener.
    let prop = solver.evaluate_source(&sc.scene, listener, source, 0.35);
    let gain_db = 20.0 * prop.combined_gain.max(1e-5).log10();
    cv.text(px0 + 18, 384, 1, (220, 228, 242), "AT LISTENER (INSIDE COTTAGE)");
    cv.text(px0 + 18, 402, 1, (160, 226, 255), &format!("GAIN {:.1} DB  LP {:.0} HZ", gain_db, prop.lowpass_hz));
    cv.text(px0 + 18, 420, 1, (160, 226, 255), &format!("OCCLUSION {:.2}  DIFFRACTION {:.2}", prop.occlusion_factor, prop.diffraction_gain));
    // Room acoustic metrics.
    cv.text(px0 + 18, 464, 1, (220, 228, 242), "ROOM PROBE RT60");
    cv.text(px0 + 18, 486, 1, (170, 180, 202), &format!("OPEN FIELD   {:.2} S", rooms.0.rt60_s));
    cv.text(px0 + 18, 504, 1, (170, 180, 202), &format!("TIMBER ROOM  {:.2} S", rooms.1.rt60_s));
    cv.text(px0 + 18, 522, 1, (170, 180, 202), &format!("STONE HALL   {:.2} S", rooms.2.rt60_s));
    cv.text(px0 + 18, 558, 1, (220, 228, 242), "SOURCE IN COURTYARD");
    cv.text(px0 + 18, 576, 1, (170, 180, 202), "GREEN = OPEN DOORWAY");
    cv.text(px0 + 18, 594, 1, (170, 180, 202), "CYAN = BENT SOUND PATH");
    cv.text(px0 + 18, 634, 1, (140, 152, 176), "WAVE 6 - W6-6");
    cv.text(px0 + 18, 652, 1, (140, 152, 176), "STORM WALK INSIDE COTTAGE");
    // Frame border.
    cv.rect_outline(0, MAP_TOP as i32 - 1, 1280, 800 - MAP_TOP as i32, (40, 46, 60));
    write_png(&Path::new(OUT_DIR).join("acoustic_field_map.png"), 1280, 800, &cv.px);
}

// ---------------------------------------------------------------------------
// Spectrogram + RMS / centroid / outdoor-exposure walkthrough (1280x720).
// ---------------------------------------------------------------------------

fn window_centroid(mono: &[f32], start: usize, len: usize, sr: f32) -> f32 {
    let n = 2048usize;
    let s = start.min(mono.len());
    let e = (s + len).min(mono.len());
    if e - s < 64 {
        return 0.0;
    }
    let mag = magnitude_spectrum(&mono[s..e], n);
    let (mut num, mut den) = (0.0f64, 0.0f64);
    for (k, &m) in mag.iter().enumerate().skip(1) {
        let p = (m * m) as f64;
        num += p * k as f64 * sr as f64 / n as f64;
        den += p;
    }
    if den > 0.0 {
        (num / den) as f32
    } else {
        0.0
    }
}

fn downsample(v: &[f32], target: usize) -> Vec<f32> {
    if v.is_empty() {
        return vec![0.0; target];
    }
    (0..target)
        .map(|i| {
            let a = i * v.len() / target;
            let b = ((i + 1) * v.len() / target).max(a + 1).min(v.len());
            let s: f32 = v[a..b].iter().sum();
            s / (b - a) as f32
        })
        .collect()
}

fn draw_plot(
    cv: &mut Canvas,
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    title: &str,
    color: (u8, u8, u8),
    ys: &[f32],
    y_min: f32,
    y_max: f32,
    time_events: &[(f32, &str)],
) {
    cv.fill_rect(x0, y0, w, h, (17, 21, 31));
    cv.rect_outline(x0, y0, w, h, (64, 74, 96));
    cv.text(x0 + 10, y0 - 18, 1, (218, 226, 242), title);
    for g in 0..=4 {
        let gy = y0 + h - 1 - (h - 1) * g / 4;
        for x in x0 + 1..x0 + w - 1 {
            if g > 0 && g < 4 {
                cv.blend(x, gy, (90, 100, 124), 0.35);
            }
        }
        let label = y_min + (y_max - y_min) * g as f32 / 4.0;
        let txt = if (y_max - y_min).abs() >= 100.0 { format!("{:.0}", label) } else { format!("{:.2}", label) };
        cv.text(x0 + 6, gy - 6, 1, (132, 146, 172), &txt);
    }
    for e in time_events {
        let ex = x0 + ((e.0 / WALK_SECONDS).clamp(0.0, 1.0) * (w - 1) as f32) as i32;
        cv.dashed_line(ex, y0 + 1, ex, y0 + h - 2, (240, 244, 252), 1, 5, 5);
    }
    if ys.len() >= 2 {
        let span = (y_max - y_min).max(1e-6);
        let pts: Vec<(i32, i32)> = ys
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let fx = i as f32 / (ys.len() - 1) as f32;
                let fy = ((v - y_min) / span).clamp(0.0, 1.0);
                (x0 + 1 + (fx * (w - 3) as f32) as i32, y0 + h - 2 - (fy * (h - 4) as f32) as i32)
            })
            .collect();
        for w2 in pts.windows(2) {
            cv.line(w2[0].0, w2[0].1, w2[1].0, w2[1].1, color, 2);
        }
        // soft fill under the curve
        for pair in pts.windows(2) {
            let (ax, ay) = pair[0];
            let (bx, by) = pair[1];
            if ax == bx {
                continue;
            }
            let x_start = ax.min(bx);
            let x_end = ax.max(bx);
            for x in x_start..=x_end {
                let f = (x - ax) as f32 / (bx - ax) as f32;
                let y = ay as f32 + (by - ay) as f32 * f;
                for yy in (y.round() as i32)..(y0 + h - 1) {
                    cv.blend(x, yy, color, 0.10);
                }
            }
        }
    }
    // Time axis labels.
    for t in [0.0f32, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0] {
        let tx = x0 + ((t / WALK_SECONDS) * (w - 1) as f32) as i32;
        cv.text(tx.min(x0 + w - 24), y0 + h + 4, 1, (132, 146, 172), &format!("{:.0}", t));
    }
}

fn draw_spectrogram_walkthrough(m: &WalkMetrics) {
    let mono = mono_of(&m.audio, 2);
    let spec_h = 330usize;
    let spec = spectrogram_rgb(&mono, SR as f32, 1280, spec_h);
    let mut cv = Canvas::new(1280, 720, (10, 12, 18));
    cv.text(18, 12, 2, (240, 244, 250), "STORM WALK  SPECTROGRAM + ACOUSTIC CURVES");
    cv.text(860, 18, 1, (150, 164, 188), "OUTDOOR -> DOORWAY -> COTTAGE -> DOOR CLOSES");
    let spec_top = 48i32;
    for y in 0..spec_h {
        for x in 0..1280 {
            let o = (y * 1280 + x) * 3;
            cv.set(x as i32, spec_top + y as i32, (spec[o], spec[o + 1], spec[o + 2]));
        }
    }
    cv.rect_outline(0, spec_top - 1, 1280, spec_h as i32 + 2, (58, 68, 88));
    cv.text(8, spec_top + 6, 1, (236, 240, 248), "20 KHZ");
    cv.text(8, spec_top + spec_h as i32 - 14, 1, (236, 240, 248), "30 HZ");
    let events = [(2.6f32, "INDOOR"), (4.4, "DOOR CLOSED")];
    for (t, label) in events {
        let ex = ((t / WALK_SECONDS) * 1279.0) as i32;
        cv.dashed_line(ex, spec_top, ex, spec_top + spec_h as i32 - 1, (236, 242, 252), 2, 9, 7);
        cv.text((ex + 6).min(1180), spec_top + 8, 1, (240, 246, 255), label);
    }
    for s in 0..=6 {
        let x = ((s as f32 / WALK_SECONDS) * 1279.0) as i32;
        cv.text((x + 3).min(1255), spec_top + spec_h as i32 - 14, 1, (220, 226, 240), &format!("{}S", s));
    }

    let bins = 120usize;
    let mut rms_series = Vec::with_capacity(bins);
    let mut cent_series = Vec::with_capacity(bins);
    for i in 0..bins {
        let t = (i as f32 + 0.5) / bins as f32 * WALK_SECONDS;
        let center = (t * SR as f32) as usize;
        let start = center.saturating_sub(1024);
        let end = (start + 2048).min(mono.len());
        let slice = &mono[start..end];
        let r = nocturne_audio::synth::loudness::rms(slice);
        rms_series.push(if r <= 1e-12 { -90.0 } else { 20.0 * r.log10() });
        cent_series.push(window_centroid(&mono, start.saturating_sub(900), 3800, SR as f32));
    }
    let exposure_series = downsample(&m.exposure_curve, bins);
    let (rms_min, rms_max) = (rms_series.iter().cloned().fold(f32::INFINITY, f32::min) - 2.0, rms_series.iter().cloned().fold(f32::NEG_INFINITY, f32::max) + 2.0);
    let cent_max = cent_series.iter().cloned().fold(0.0f32, f32::max).max(800.0) * 1.15;

    let panel_y = 502i32;
    let panel_h = 172i32;
    let plots = [(30i32, 396i32), (446, 396), (862, 388)];
    draw_plot(&mut cv, plots[0].0, panel_y, plots[0].1, panel_h, "RMS LEVEL (DB)", (120, 220, 255), &rms_series, rms_min, rms_max, &events);
    draw_plot(
        &mut cv,
        plots[1].0,
        panel_y,
        plots[1].1,
        panel_h,
        "SPECTRAL CENTROID (HZ)",
        (255, 178, 84),
        &cent_series,
        0.0,
        cent_max,
        &events,
    );
    draw_plot(
        &mut cv,
        plots[2].0,
        panel_y,
        plots[2].1,
        panel_h,
        "OUTDOOR EXPOSURE (0-1)",
        (98, 244, 168),
        &exposure_series,
        0.0,
        1.0,
        &events,
    );
    // Summary caption strip.
    let drop_pct = (1.0 - m.centroid_indoor / m.centroid_outdoor.max(1.0)) * 100.0;
    cv.text(
        30,
        708 - 14,
        1,
        (176, 190, 214),
        &format!(
            "CENTROID {:.0} HZ -> {:.0} HZ ({:.0}% DROP)   RMS {:.1} DB -> {:.1} DB   PEAK {:.3}",
            m.centroid_outdoor, m.centroid_indoor, drop_pct, m.rms_outdoor_db, m.rms_indoor_db, m.peak
        ),
    );
    write_png(&Path::new(OUT_DIR).join("spectrogram_walkthrough.png"), 1280, 720, &cv.px);
}

fn main() {
    std::fs::create_dir_all(OUT_DIR).unwrap();
    let rooms = probe_rooms();
    let walk = render_storm_walk();
    let sc = build_showcase_scene();
    draw_field_map(&sc, rooms);
    draw_spectrogram_walkthrough(&walk);
    let (perf_ms, perf_us) = benchmark_32_sources();
    let centroid_drop = walk.centroid_outdoor - walk.centroid_indoor;
    let centroid_drop_pct = 100.0 * centroid_drop / walk.centroid_outdoor.max(1.0);
    let level_delta_db = walk.rms_indoor_db - walk.rms_outdoor_db;
    let dir = Path::new(OUT_DIR);
    let wav_path = dir.join("storm_walk_indoor.wav");
    let map_path = dir.join("acoustic_field_map.png");
    let spec_path = dir.join("spectrogram_walkthrough.png");
    println!(
        "{{\"wav\":\"{}\",\"field_map\":\"{}\",\"spectrogram\":\"{}\",\"rt60_open_field_s\":{:.3},\"rt60_timber_cottage_s\":{:.3},\"rt60_stone_hall_s\":{:.3},\"centroid_outdoor_hz\":{:.1},\"centroid_indoor_hz\":{:.1},\"centroid_drop_hz\":{:.1},\"centroid_drop_pct\":{:.1},\"rms_outdoor_db\":{:.2},\"rms_indoor_db\":{:.2},\"level_delta_db\":{:.2},\"peak\":{:.4},\"clipped\":{},\"non_finite\":{},\"max_sample_jump\":{:.4},\"perf_32_sources_plus_room_us\":{:.1},\"perf_32_sources_plus_room_ms\":{:.4}}}",
        wav_path.display(),
        map_path.display(),
        spec_path.display(),
        rooms.0.rt60_s,
        rooms.1.rt60_s,
        rooms.2.rt60_s,
        walk.centroid_outdoor,
        walk.centroid_indoor,
        centroid_drop,
        centroid_drop_pct,
        walk.rms_outdoor_db,
        walk.rms_indoor_db,
        level_delta_db,
        walk.peak,
        walk.clipped,
        walk.non_finite,
        walk.max_jump,
        perf_us,
        perf_ms
    );
}
