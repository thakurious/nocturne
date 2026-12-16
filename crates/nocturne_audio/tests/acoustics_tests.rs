//! W6-6 acceptance tests: geometric occlusion, portal diffraction, room probes, offline mixer
//! integration and the per-frame 32-source performance budget.

mod common;
use common::*;
use nocturne_audio::acoustics::AcousticMixerBridge;
use nocturne_audio::analysis::*;
use nocturne_audio::occluder::*;
use nocturne_audio::propagation::*;
use nocturne_audio::*;
use nocturne_core::Vec3;
use std::time::Instant;

fn clear_scene() -> AcousticScene {
    AcousticScene::new()
}

fn add_room(scene: &mut AcousticScene, w: f32, h: f32, d: f32, t: f32, material: AcousticMaterial) {
    let hx = w * 0.5;
    let hz = d * 0.5;
    // floor / ceiling
    scene.add_box(Vec3::new(0.0, -t * 0.5, 0.0), Vec3::new(hx + t, t * 0.5, hz + t), material);
    scene.add_box(Vec3::new(0.0, h + t * 0.5, 0.0), Vec3::new(hx + t, t * 0.5, hz + t), material);
    // side walls
    scene.add_box(Vec3::new(-hx - t * 0.5, h * 0.5, 0.0), Vec3::new(t * 0.5, h * 0.5 + t, hz + t), material);
    scene.add_box(Vec3::new(hx + t * 0.5, h * 0.5, 0.0), Vec3::new(t * 0.5, h * 0.5 + t, hz + t), material);
    // front / back
    scene.add_box(Vec3::new(0.0, h * 0.5, -hz - t * 0.5), Vec3::new(hx + t, h * 0.5 + t, t * 0.5), material);
    scene.add_box(Vec3::new(0.0, h * 0.5, hz + t * 0.5), Vec3::new(hx + t, h * 0.5 + t, t * 0.5), material);
}

fn build_portal_room(material: AcousticMaterial) -> (AcousticScene, u32) {
    // Interior x[-4,4], y[0,4], z[-4,4], front wall at z=4.1 with a doorway at x=2.0.
    let mut scene = AcousticScene::new();
    let t = 0.2f32;
    // floor, ceiling, back and side walls
    scene.add_box(Vec3::new(0.0, -t * 0.5, 0.0), Vec3::new(4.2, t * 0.5, 4.2), material);
    scene.add_box(Vec3::new(0.0, 4.0 + t * 0.5, 0.0), Vec3::new(4.2, t * 0.5, 4.2), material);
    scene.add_box(Vec3::new(0.0, 2.0, -4.0 - t * 0.5), Vec3::new(4.2, 2.0 + t, 0.1), material);
    scene.add_box(Vec3::new(-4.0 - t * 0.5, 2.0, 0.0), Vec3::new(0.1, 2.0 + t, 4.2), material);
    scene.add_box(Vec3::new(4.0 + t * 0.5, 2.0, 0.0), Vec3::new(0.1, 2.0 + t, 4.2), material);
    // front wall pieces around a 1.4 m wide, 3.0 m tall doorway at (x=2.0, z=4.1)
    scene.add_box(Vec3::new(-1.45, 2.0, 4.1), Vec3::new(2.75, 2.0, 0.1), material);
    scene.add_box(Vec3::new(3.45, 2.0, 4.1), Vec3::new(0.75, 2.0, 0.1), material);
    scene.add_box(Vec3::new(2.0, 3.5, 4.1), Vec3::new(0.7, 0.5, 0.1), material);
    let portal = AcousticPortal::new(1, Vec3::new(2.0, 1.5, 4.1), Vec3::Z, [0.7, 1.5], 0.0);
    scene.add_portal(portal);
    scene.rebuild_bvh();
    (scene, 1)
}

#[test]
fn material_transmission_stone_muffles_highs_far_more_than_wood_or_glass() {
    let solver = AcousticSolver::default();
    let listener = Vec3::ZERO;
    let source = Vec3::new(0.0, 0.0, -10.0);
    let clear = solver.evaluate_source(&clear_scene(), listener, source, 0.1);
    assert_eq!(clear.visibility, 1.0, "clear line of sight must be fully visible");
    assert!(clear.lowpass_hz >= 18000.0, "clear lowpass {} must be >= 18 kHz", clear.lowpass_hz);

    let materials = [
        ("Air", AcousticMaterial::AIR),
        ("Glass", AcousticMaterial::GLASS),
        ("Timber", AcousticMaterial::TIMBER),
        ("Brick", AcousticMaterial::BRICK),
        ("Stone", AcousticMaterial::STONE),
    ];
    let mut results = Vec::new();
    for (name, mat) in materials {
        let mut scene = AcousticScene::new();
        scene.add_box(Vec3::new(0.0, 0.0, -5.0), Vec3::new(8.0, 6.0, 0.1), mat);
        scene.rebuild_bvh();
        let p = solver.evaluate_source(&scene, listener, source, 0.2);
        results.push((name, p));
    }
    for w in results.windows(2) {
        let (n0, p0) = &w[0];
        let (n1, p1) = &w[1];
        assert!(
            p0.transmission_bands[2] > p1.transmission_bands[2],
            "high-band transmission must be strictly ordered: {n0} {} vs {n1} {}",
            p0.transmission_bands[2],
            p1.transmission_bands[2]
        );
        assert!(p0.lowpass_hz >= p1.lowpass_hz, "lowpass ordering {n0} {} vs {n1} {}", p0.lowpass_hz, p1.lowpass_hz);
    }
    let (_, stone) = results.last().unwrap();
    let high_drop_db = 20.0 * (stone.transmission_bands[2] / clear.transmission_bands[2]).max(1e-6).log10();
    assert!(high_drop_db < -18.0, "stone must drop highs > 18 dB, got {high_drop_db:.1} dB");
    assert!(stone.combined_gain < 0.25, "stone combined gain {}", stone.combined_gain);
    assert!(stone.lowpass_hz < 1800.0, "stone lowpass {}", stone.lowpass_hz);
}

#[test]
fn volumetric_occlusion_transitions_smoothly_across_corner() {
    let solver = AcousticSolver::new(PropagationConfig { source_radius: 0.35, occlusion_rays: 9, max_portal_hops: 2, reverb_rays: 24 });
    let mut scene = AcousticScene::new();
    // Wall spans x <= 0 at z = -5; source at z = -10 sweeps across the vertical edge x = 0.
    scene.add_box(Vec3::new(-3.0, 0.0, -5.0), Vec3::new(3.0, 5.0, 0.1), AcousticMaterial::STONE);
    scene.rebuild_bvh();
    let listener = Vec3::ZERO;
    let steps = 20usize;
    let mut gains = Vec::with_capacity(steps + 1);
    let mut vis = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let x = -2.0 + 4.0 * i as f32 / steps as f32;
        let p = solver.evaluate_source(&scene, listener, Vec3::new(x, 0.0, -10.0), 0.35);
        gains.push(p.combined_gain);
        vis.push(p.visibility);
    }
    let mut partial = false;
    for i in 0..=steps {
        if gains[i] > 0.1 && gains[i] < 0.9 {
            partial = true;
        }
        if i > 0 {
            let dg = gains[i] - gains[i - 1];
            let dv = vis[i] - vis[i - 1];
            assert!(dg >= -1e-4, "combined_gain must be monotonic at step {i}: {} -> {}", gains[i - 1], gains[i]);
            assert!(dv >= -1e-4, "visibility must be monotonic at step {i}: {} -> {}", vis[i - 1], vis[i]);
            assert!(dg.abs() <= 0.35, "combined_gain jumped by {dg} at step {i}");
            assert!(dv.abs() <= 0.35, "visibility jumped by {dv} at step {i}");
        }
    }
    assert!(partial, "expected a smooth partial-occlusion region near the wall edge: {gains:?}");
    assert!(gains[0] < 0.2 && gains[steps] > 0.95, "endpoints must be occluded -> clear: {} -> {}", gains[0], gains[steps]);
    assert!((vis[0] - 0.0).abs() < 1e-4 && (vis[steps] - 1.0).abs() < 1e-4);
}

#[test]
fn portal_diffraction_bends_sound_through_open_door_and_responds_to_door_angle() {
    let (mut scene, portal_id) = build_portal_room(AcousticMaterial::STONE);
    let solver = AcousticSolver::default();
    let listener = Vec3::new(0.0, 1.5, 0.0);
    let source = Vec3::new(-2.0, 1.5, 8.0);
    let door_center = Vec3::new(2.0, 1.5, 4.1);

    scene.set_portal_openness(portal_id, 0.0);
    let closed = solver.evaluate_source(&scene, listener, source, 0.35);
    assert!(closed.combined_gain < 0.25, "closed door combined_gain {}", closed.combined_gain);
    assert!(closed.lowpass_hz < 1800.0, "closed door lowpass {}", closed.lowpass_hz);

    scene.set_portal_openness(portal_id, 0.5);
    let half = solver.evaluate_source(&scene, listener, source, 0.35);

    scene.set_portal_openness(portal_id, 1.0);
    let open = solver.evaluate_source(&scene, listener, source, 0.35);
    let boost_db = 20.0 * (open.combined_gain / closed.combined_gain.max(1e-6)).log10();
    assert!(boost_db > 6.0, "open door must boost diffraction energy > 6 dB, got {boost_db:.1} dB");
    assert!(open.lowpass_hz > closed.lowpass_hz, "open door raises lowpass: {} -> {}", closed.lowpass_hz, open.lowpass_hz);
    assert!(open.diffraction_gain > 0.15, "open doorway diffraction gain {}", open.diffraction_gain);
    assert!(half.combined_gain > closed.combined_gain && half.combined_gain < open.combined_gain, "door angle must scale smoothly");
    let d_source = (open.apparent_pos - source).length();
    let d_door = (open.apparent_pos - door_center).length();
    let source_to_door = (source - door_center).length();
    assert!(d_door < source_to_door * 0.4, "apparent_pos must pull toward doorway: source dist {d_source}, door dist {d_door}");
    assert!(d_door < 1.5, "apparent_pos should sit near the doorway, got {d_door} m away");
    assert!(open.effective_distance > closed.effective_distance, "portal path should lengthen effective distance");
}

#[test]
fn room_acoustics_distinguishes_open_field_timber_cottage_and_stone_hall() {
    let solver = AcousticSolver::default();
    let listener = Vec3::new(0.0, 1.5, 0.0);
    let open_field = solver.evaluate_listener_room(&clear_scene(), listener);
    assert!(open_field.enclosure < 0.15, "open field enclosure {}", open_field.enclosure);
    assert!(open_field.outdoor_exposure > 0.85, "open field exposure {}", open_field.outdoor_exposure);

    let mut cottage = AcousticScene::new();
    add_room(&mut cottage, 8.0, 3.0, 6.0, 0.2, AcousticMaterial::TIMBER);
    cottage.rebuild_bvh();
    let timber_cottage = solver.evaluate_listener_room(&cottage, Vec3::new(0.0, 1.5, 0.0));
    assert!(timber_cottage.enclosure > 0.70, "timber cottage enclosure {}", timber_cottage.enclosure);
    assert!(
        timber_cottage.rt60_s >= 0.35 && timber_cottage.rt60_s <= 0.9,
        "timber cottage RT60 {} must be warm and short (0.35..0.9 s)",
        timber_cottage.rt60_s
    );

    let mut hall = AcousticScene::new();
    add_room(&mut hall, 14.0, 7.0, 10.0, 0.3, AcousticMaterial::STONE);
    hall.rebuild_bvh();
    let stone_hall = solver.evaluate_listener_room(&hall, Vec3::new(0.0, 3.5, 0.0));
    assert!(stone_hall.enclosure > 0.85, "stone hall enclosure {}", stone_hall.enclosure);
    assert!(
        stone_hall.rt60_s > timber_cottage.rt60_s * 1.4,
        "stone hall RT60 {} must be much longer than timber cottage {}",
        stone_hall.rt60_s,
        timber_cottage.rt60_s
    );
    assert!(stone_hall.rt60_s >= 1.2, "stone hall should have a lush tail, got {}", stone_hall.rt60_s);
}

fn build_walk_cottage() -> (AcousticScene, Vec<Vec3>, f32) {
    // Interior x[-3,3], y[0,3], z[-3,3]; front wall at z=3.1 with doorway x in [0.9,2.1].
    let mut scene = AcousticScene::new();
    let t = 0.2f32;
    let mat = AcousticMaterial::BRICK;
    scene.add_box(Vec3::new(0.0, -t * 0.5, 0.0), Vec3::new(3.4, t * 0.5, 3.4), mat);
    scene.add_box(Vec3::new(0.0, 3.0 + t * 0.5, 0.0), Vec3::new(3.4, t * 0.5, 3.4), mat);
    scene.add_box(Vec3::new(0.0, 1.5, -3.0 - t * 0.5), Vec3::new(3.4, 1.5 + t, 0.1), mat);
    scene.add_box(Vec3::new(-3.0 - t * 0.5, 1.5, 0.0), Vec3::new(0.1, 1.5 + t, 3.4), mat);
    scene.add_box(Vec3::new(3.0 + t * 0.5, 1.5, 0.0), Vec3::new(0.1, 1.5 + t, 3.4), mat);
    scene.add_box(Vec3::new(-1.15, 1.5, 3.1), Vec3::new(2.05, 1.5, 0.1), mat);
    scene.add_box(Vec3::new(2.65, 1.5, 3.1), Vec3::new(0.55, 1.5, 0.1), mat);
    scene.add_box(Vec3::new(1.5, 2.65, 3.1), Vec3::new(0.6, 0.35, 0.1), mat);
    scene.add_portal(AcousticPortal::new(1, Vec3::new(1.5, 1.15, 3.1), Vec3::Z, [0.6, 1.15], 1.0));
    scene.rebuild_bvh();
    (scene, vec![Vec3::new(0.8, 1.5, 5.2), Vec3::new(1.5, 1.5, 0.2)], 3.0)
}

fn walk_pos(path: &[Vec3], u: f32) -> Vec3 {
    if path.len() < 2 {
        return path.first().copied().unwrap_or(Vec3::ZERO);
    }
    let seg = (u * (path.len() - 1) as f32).clamp(0.0, (path.len() - 1) as f32);
    let i = (seg.floor() as usize).min(path.len() - 2);
    let f = seg - i as f32;
    path[i].lerp(path[i + 1], f)
}

#[test]
fn offline_mixer_renders_audible_muffling_and_reverb_shift_without_clicks() {
    let sr = SR as f32;
    let (mut scene, path, walk_s) = build_walk_cottage();
    let mut engine = AudioEngine::offline(SR);
    // Broadband smooth loop (exact integer cycles over 2 s so the loop is seamless).
    let secs = 2.0f32;
    let n = (secs * sr) as usize;
    let freqs = [150.0f32, 300.0, 600.0, 1200.0, 2400.0, 4800.0];
    let amps = [0.16f32, 0.14, 0.12, 0.10, 0.08, 0.06];
    let samples: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let mut v = 0.0f32;
            for (f, a) in freqs.iter().zip(amps.iter()) {
                v += a * (std::f32::consts::TAU * f * t).sin();
            }
            v * 0.25
        })
        .collect();
    let sound = engine.register(SoundBuffer::mono(SR, samples));
    let source_pos = Vec3::new(-1.5, 1.6, 6.0);
    let mut sp = Spatial::at(source_pos);
    sp.min_dist = 1.5;
    sp.max_dist = 80.0;
    let voice = engine.play(sound, PlayParams { spatial: Some(sp), looped: true, gain: 1.0, reverb_send: 0.35, ..Default::default() });
    engine.set_listener(path[0], -Vec3::Z, Vec3::Y, Vec3::ZERO);
    let mut bridge = AcousticMixerBridge::new();
    bridge.track_voice(voice, source_pos, 0.35);
    let total_frames = (walk_s * sr) as usize;
    let block = 128usize;
    let dt = block as f32 / sr;
    let mut audio = Vec::with_capacity(total_frames * 2);
    let mut first_room = None;
    let mut last_room = None;
    let blocks = total_frames / block;
    for blk in 0..blocks {
        let t = (blk * block) as f32 / sr;
        let u = (t / walk_s).clamp(0.0, 1.0);
        let pos = walk_pos(&path, u);
        let prev = walk_pos(&path, ((blk.saturating_sub(1)) * block) as f32 / sr / walk_s);
        let vel = (pos - prev) / dt;
        engine.set_listener(pos, -Vec3::Z, Vec3::Y, vel);
        // Door stays open while the listener walks in, then closes behind them.
        let close = ((t - 1.5) / 0.5).clamp(0.0, 1.0);
        let openness = 1.0 - close * close * (3.0 - 2.0 * close);
        scene.set_portal_openness(1, openness);
        let room = bridge.update(&mut engine, &scene, dt);
        if first_room.is_none() {
            first_room = Some(room);
        }
        last_room = Some(room);
        let out = engine.render(block);
        audio.extend_from_slice(&out);
    }
    assert_eq!(audio.len(), total_frames * 2);
    assert!(audio.iter().all(|x| x.is_finite()), "mixer produced NaN/Inf");
    let peak = audio.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak < 1.0, "peak {peak} must stay below full scale");
    let mono = mono_of(&audio, 2);
    let est = |a: f32, b: f32| -> f32 { spectral_centroid(&mono[(a * sr) as usize..(b * sr) as usize], sr) };
    let centroid_outdoor = est(0.25, 1.0);
    let centroid_indoor = est(2.1, 2.9);
    assert!(
        centroid_indoor < centroid_outdoor * 0.65,
        "indoor spectrum must darken: outdoor {centroid_outdoor:.0} Hz -> indoor {centroid_indoor:.0} Hz"
    );
    let r0 = first_room.unwrap();
    let r1 = last_room.unwrap();
    assert!(r1.enclosure > r0.enclosure + 0.1, "room probe should see more enclosure indoors: {} -> {}", r0.enclosure, r1.enclosure);
    assert!((r1.rt60_s - r0.rt60_s).abs() > 0.05, "reverb RT60 should shift: {} -> {}", r0.rt60_s, r1.rt60_s);
    let max_jump = audio
        .chunks_exact(2)
        .map(|f| f[0])
        .collect::<Vec<f32>>()
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(max_jump < 0.06, "click discontinuity detected: max sample jump {max_jump}");
    assert_eq!(engine.stats().clipped, 0);
}

fn build_village_60_boxes() -> AcousticScene {
    let mut scene = AcousticScene::new();
    // 12 small rooms in a 4 x 3 grid, 5 boxes each = 60 boxes.
    let mut idx = 0;
    for gx in 0..4 {
        for gz in 0..3 {
            let cx = gx as f32 * 12.0 - 18.0;
            let cz = gz as f32 * 12.0 - 12.0;
            let w = 7.0f32;
            let d = 7.0f32;
            let h = 3.2f32;
            let t = 0.2f32;
            let mat = match (gx + gz) % 3 {
                0 => AcousticMaterial::TIMBER,
                1 => AcousticMaterial::BRICK,
                _ => AcousticMaterial::STONE,
            };
            let add = |scene: &mut AcousticScene, c: Vec3, he: Vec3| {
                scene.add_box(c, he, mat);
            };
            add(&mut scene, Vec3::new(cx, -t * 0.5, cz), Vec3::new(w * 0.5 + t, t * 0.5, d * 0.5 + t));
            add(&mut scene, Vec3::new(cx, h + t * 0.5, cz), Vec3::new(w * 0.5 + t, t * 0.5, d * 0.5 + t));
            add(&mut scene, Vec3::new(cx - w * 0.5 - t * 0.5, h * 0.5, cz), Vec3::new(t * 0.5, h * 0.5 + t, d * 0.5 + t));
            add(&mut scene, Vec3::new(cx + w * 0.5 + t * 0.5, h * 0.5, cz), Vec3::new(t * 0.5, h * 0.5 + t, d * 0.5 + t));
            add(&mut scene, Vec3::new(cx, h * 0.5, cz + d * 0.5 + t * 0.5), Vec3::new(w * 0.5 + t, h * 0.5 + t, t * 0.5));
            idx += 1;
            let _ = idx;
        }
    }
    // A few dynamic doorways for realistic portal search load.
    scene.add_portal(AcousticPortal::new(1, Vec3::new(-18.0, 1.2, -8.5), Vec3::Z, [0.7, 1.2], 1.0));
    scene.add_portal(AcousticPortal::new(2, Vec3::new(-6.0, 1.2, -8.5), Vec3::Z, [0.7, 1.2], 0.7));
    scene.add_portal(AcousticPortal::new(3, Vec3::new(6.0, 1.2, 3.5), Vec3::Z, [0.7, 1.2], 0.2));
    scene.rebuild_bvh();
    assert_eq!(scene.boxes().len(), 60);
    scene
}

#[test]
fn performance_budget_32_sources_plus_room_probe() {
    let scene = build_village_60_boxes();
    let solver = AcousticSolver::default();
    let listener = Vec3::new(0.0, 1.6, 0.0);
    let mut sources = Vec::with_capacity(32);
    for i in 0..32 {
        let a = i as f32 * 0.77;
        let r = 4.0 + (i % 8) as f32 * 3.0;
        sources.push(Vec3::new(r * a.cos(), 1.4 + (i % 3) as f32 * 0.5, r * a.sin()));
    }
    // warm up
    for s in &sources {
        let _ = solver.evaluate_source(&scene, listener, *s, 0.35);
    }
    let _ = solver.evaluate_listener_room(&scene, listener);
    let frames = 120usize;
    let t0 = Instant::now();
    let mut acc = 0.0f32;
    for _ in 0..frames {
        for s in &sources {
            let p = solver.evaluate_source(&scene, listener, *s, 0.35);
            acc += p.combined_gain;
        }
        let room = solver.evaluate_listener_room(&scene, listener);
        acc += room.enclosure;
    }
    let elapsed = t0.elapsed();
    let per_frame_ms = elapsed.as_secs_f64() * 1000.0 / frames as f64;
    assert!(acc.is_finite());
    assert!(per_frame_ms < 0.5, "32 sources + room probe took {per_frame_ms:.4} ms/frame (budget 0.5 ms)");
}

#[test]
fn bvh_600_boxes_matches_bruteforce_exact() {
    let mut brute = AcousticScene::new();
    let mut bvh = AcousticScene::new();
    for i in 0..620usize {
        let gx = (i % 25) as f32 * 3.0 - 36.0;
        let gz = ((i / 25) % 25) as f32 * 3.0 - 36.0;
        let gy = ((i / 625) as f32) * 3.0 + 1.0;
        let c = Vec3::new(gx, gy, gz);
        let he = Vec3::new(0.8, 1.2, 0.8);
        brute.add_box(c, he, AcousticMaterial::STONE);
        bvh.add_box(c, he, AcousticMaterial::STONE);
    }
    bvh.rebuild_bvh();
    let dirs = [
        Vec3::X,
        -Vec3::X,
        Vec3::Z,
        -Vec3::Z,
        Vec3::new(1.0, 0.0, 1.0).normalize(),
        Vec3::new(-1.0, 0.1, 0.7).normalize(),
    ];
    let mut h_brute = Vec::new();
    let mut h_bvh = Vec::new();
    for origin in [Vec3::new(0.0, 1.0, 0.0), Vec3::new(-15.0, 1.2, 12.0), Vec3::new(21.0, 0.8, -18.0)] {
        for dir in dirs {
            h_brute.clear();
            h_bvh.clear();
            brute.raycast_all(origin, dir, 80.0, &mut h_brute);
            bvh.raycast_all(origin, dir, 80.0, &mut h_bvh);
            assert!(
                !h_brute.is_empty(),
                "expected hits from {origin:?} along {dir:?}"
            );
            assert_eq!(
                h_brute.len(),
                h_bvh.len(),
                "BVH hit count {} != brute-force {} from {origin:?} along {dir:?}",
                h_bvh.len(),
                h_brute.len()
            );
            let mut t_brute: Vec<f32> = h_brute.iter().map(|h| h.t).collect();
            let mut t_bvh: Vec<f32> = h_bvh.iter().map(|h| h.t).collect();
            t_brute.sort_by(|a, b| a.total_cmp(b));
            t_bvh.sort_by(|a, b| a.total_cmp(b));
            for (tb, tv) in t_brute.iter().zip(t_bvh.iter()) {
                assert!((tb - tv).abs() < 1e-4, "BVH t {tv} != brute t {tb}");
            }
        }
    }
}
