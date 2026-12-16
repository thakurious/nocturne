//! Live courtyard AAA structural destruction showcase for `nocturne_fracture` (W6-2b).
//!
//! Run under the shared GPU lock:
//! `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_fracture --example fracture_showcase`
//!
//! Three-stage 5.0 s sequence:
//!  1. Mid-height impact punches a jagged crater out of a stone pillar; the anchored base stays
//!     planted while the intact upper column topples as a connected `Shape::Compound` body.
//!  2. The toppled column slams into the cobblestones and shatters on secondary impact into
//!     individual chipped convex rubble pieces.
//!  3. A side impact bursts a real hollow wooden crate into splintered planks.
//!
//! Writes 4 keyframe PNGs (1280x800, native-res TAA-off to eliminate temporal ghosting) and a
//! 5-second 150-frame 30 fps H.264 MP4 (960x600) into `/data/nocturne-scratch/w6-2b/`.

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{Obb, SurfaceKind, Transform, SIM_DT};
use nocturne_fracture::{
    box_mesh, fracture_hollow_box_with_options, spawn_fracture_shards, FractureOptions,
    FracturePattern, FractureShard, FractureStructure, ImpactImpulse, SpawnedShard,
    StructureConfig,
};
use nocturne_physics::PhysicsWorld;
use nocturne_procgen::texgen::materials;
use nocturne_procgen::texgen::TextureSet;
use nocturne_render::*;
use std::f32::consts::TAU;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

const OUT_DIR: &str = "/data/nocturne-scratch/w6-2b";
const TOTAL_TICKS: usize = 300; // 5.0 s @ 60 Hz
const PILLAR_TICK: usize = 15; // 0.25 s
const CRATE_TICK: usize = 84; // 1.40 s
const PILLAR_SHARDS: usize = 30;
const CRATE_SHARDS: usize = 28;
const PILLAR_SEED: u32 = 7001;
const CRATE_SEED: u32 = 0x6A2F_0002;

struct Mats {
    cobble: MaterialId,
    brick: MaterialId,
    stone: MaterialId,
    granite: MaterialId,
    timber: MaterialId,
    timber_raw: MaterialId,
    door_wood: MaterialId,
    lamp: MaterialId,
}

fn make_mat(
    renderer: &mut Renderer,
    set: &TextureSet,
    base_color: [f32; 4],
    uv_scale: f32,
    roughness: f32,
    metallic: f32,
    detail: f32,
    emissive: [f32; 3],
) -> MaterialId {
    let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    d.base_color = base_color;
    d.uv_scale = uv_scale;
    d.triplanar = false;
    d.roughness = roughness;
    d.metallic = metallic;
    d.detail_scale = 6.0;
    d.detail_strength = detail;
    d.emissive = emissive;
    renderer.create_material(&d)
}

fn create_materials(renderer: &mut Renderer) -> Mats {
    let sz = 512usize;
    let cobble_set = materials::cobblestones(sz, 201);
    let brick_set = materials::flemish_brick(sz, 202);
    let stone_set = materials::dry_stone_wall(sz, 203);
    let granite_set = materials::granite_rock(sz, 204);
    let timber_set = materials::timber_planks(sz, 205);

    let cobble = make_mat(renderer, &cobble_set, [0.92, 0.90, 0.86, 1.0], 0.55, 1.0, 1.0, 0.45, [0.0; 3]);
    let brick = make_mat(renderer, &brick_set, [0.96, 0.92, 0.88, 1.0], 0.70, 1.0, 1.0, 0.45, [0.0; 3]);
    let stone = make_mat(renderer, &stone_set, [1.04, 1.00, 0.94, 1.0], 0.78, 1.0, 1.0, 0.50, [0.0; 3]);
    let granite = make_mat(renderer, &granite_set, [1.04, 1.00, 0.93, 1.0], 1.15, 0.96, 1.0, 0.60, [0.0; 3]);
    let timber = make_mat(renderer, &timber_set, [1.0, 0.96, 0.88, 1.0], 0.66, 1.0, 1.0, 0.45, [0.0; 3]);
    let timber_raw = make_mat(renderer, &timber_set, [1.24, 1.12, 0.86, 1.0], 0.95, 0.92, 1.0, 0.55, [0.0; 3]);
    let door_wood = make_mat(renderer, &timber_set, [0.66, 0.54, 0.42, 1.0], 0.52, 1.0, 1.0, 0.40, [0.0; 3]);
    let lamp = make_mat(renderer, &stone_set, [1.0, 0.72, 0.42, 1.0], 0.5, 0.5, 0.2, 0.0, [7.0, 3.1, 0.9]);

    Mats { cobble, brick, stone, granite, timber, timber_raw, door_wood, lamp }
}

struct ShardRender {
    ext: Option<MeshId>,
    int: Option<MeshId>,
}

fn upload_shards(renderer: &mut Renderer, shards: &[FractureShard]) -> Vec<ShardRender> {
    shards
        .iter()
        .map(|s| ShardRender {
            ext: if s.exterior_mesh.triangle_count() > 0 {
                Some(renderer.upload_mesh(&s.exterior_mesh))
            } else {
                None
            },
            int: if s.interior_mesh.triangle_count() > 0 {
                Some(renderer.upload_mesh(&s.interior_mesh))
            } else {
                None
            },
        })
        .collect()
}

#[derive(Clone)]
struct ShardPose {
    index: usize,
    pos: Vec3,
    rot: Quat,
}

struct Scene {
    static_instances: Vec<MeshInstance>,
    static_lights: Vec<Light>,
    env: Environment,
    pillar_shards: Vec<ShardRender>,
    crate_shards: Vec<ShardRender>,
    crate_rest_poses: Vec<ShardPose>,
    mats: Mats,
}

struct Dust {
    pos: Vec3,
    vel: Vec3,
    size: f32,
    seed: u32,
    age: f32,
    life: f32,
    color: [f32; 3],
    density: f32,
}

fn simple_rng(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    ((*seed >> 8) as f32) / 16_777_216.0
}

fn burst_dust(
    dust: &mut Vec<Dust>,
    center: Vec3,
    push_dir: Vec3,
    seed_base: u32,
    count: usize,
    color: [f32; 3],
) {
    let mut seed = seed_base;
    for i in 0..count {
        let u = simple_rng(&mut seed);
        let v = simple_rng(&mut seed);
        let w = simple_rng(&mut seed);
        let theta = u * TAU;
        let y = v * 1.6 - 0.35;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let radial = Vec3::new(r * theta.cos(), y, r * theta.sin());
        let pos = center + radial * (0.08 + w * 0.30);
        let vel = radial * (0.55 + simple_rng(&mut seed) * 0.95)
            + push_dir * (0.35 + simple_rng(&mut seed) * 0.65)
            + Vec3::Y * 0.30;
        dust.push(Dust {
            pos,
            vel,
            size: 0.25 + simple_rng(&mut seed) * 0.36,
            seed: seed_base.wrapping_add(i as u32 * 37),
            age: 0.0,
            life: 0.80 + simple_rng(&mut seed) * 0.60,
            color,
            density: 0.40 + simple_rng(&mut seed) * 0.18,
        });
    }
}

fn step_dust(dust: &mut Vec<Dust>, dt: f32) {
    for d in dust.iter_mut() {
        d.age += dt;
        d.vel *= 1.0 - 1.65 * dt;
        d.vel.y += 0.08 * dt;
        d.pos += d.vel * dt;
        if d.pos.y < 0.06 {
            d.pos.y = 0.06;
            d.vel.y = d.vel.y.abs() * 0.25;
        }
    }
    dust.retain(|d| d.age < d.life);
}

fn dust_sprites(dust: &[Dust]) -> Vec<ParticleSprite> {
    let mut out = Vec::with_capacity(dust.len());
    for d in dust {
        let f = (d.age / d.life.max(0.01)).clamp(0.0, 1.0);
        let fade = (1.0 - f).powf(1.35);
        if fade <= 0.015 {
            continue;
        }
        let mut p = ParticleSprite::new(
            d.pos,
            d.size * (0.85 + 1.15 * f),
            [d.color[0], d.color[1], d.color[2], (0.60 * fade).clamp(0.0, 1.0)],
            ParticleKind::Smoke,
        );
        p.shape = 0;
        p.rotation = (d.seed as f32) * 0.37;
        p.softness = 2.0;
        p.lit = true;
        p.age = f;
        p.seed = d.seed;
        p.density = d.density;
        out.push(p);
    }
    out
}

struct Snap {
    time: f32,
    pillar_poses: Vec<ShardPose>,
    crate_broken: bool,
    crate_poses: Vec<ShardPose>,
    particles: Vec<ParticleSprite>,
}

fn collect_structure_poses(world: &PhysicsWorld, structure: &FractureStructure) -> Vec<ShardPose> {
    let mut out = Vec::with_capacity(structure.shards().len());
    for index in 0..structure.shards().len() {
        if let Some(pose) = structure.shard_world_pose(world, index) {
            out.push(ShardPose { index, pos: pose.pos, rot: pose.rot });
        }
    }
    out
}

fn collect_spawned_poses(world: &PhysicsWorld, spawned: &[SpawnedShard]) -> Vec<ShardPose> {
    let mut out = Vec::with_capacity(spawned.len());
    for s in spawned {
        if let Some(b) = world.body(s.body) {
            out.push(ShardPose { index: s.shard_index, pos: b.pos, rot: b.rot });
        }
    }
    out
}

fn render_frame(
    renderer: &mut Renderer,
    scene: &Scene,
    snap: &Snap,
    camera: Camera,
    ui: &UiDrawList,
) -> Vec<u8> {
    let mut instances = scene.static_instances.clone();

    // Pillar: anchored static shards, crater core shards, compound-toppled column and rubble.
    for pose in &snap.pillar_poses {
        let Some(sr) = scene.pillar_shards.get(pose.index) else { continue };
        let xf = Mat4::from_rotation_translation(pose.rot, pose.pos);
        if let Some(mesh) = sr.ext {
            instances.push(MeshInstance::new(mesh, scene.mats.stone, xf));
        }
        if let Some(mesh) = sr.int {
            instances.push(MeshInstance::new(mesh, scene.mats.granite, xf));
        }
    }

    // Crate: assembled hollow planks before impact, then individual tumbling planks.
    let crate_poses: &[ShardPose] = if snap.crate_broken {
        &snap.crate_poses
    } else {
        &scene.crate_rest_poses
    };
    // The assembled crate is drawn with a tiny plank seam gap so its slatted hollow construction reads
    // clearly before the side impact (all shards return to full size once they burst free).
    let crate_rest_scale = if snap.crate_broken { 1.0 } else { 0.972 };
    for pose in crate_poses {
        let Some(sr) = scene.crate_shards.get(pose.index) else { continue };
        let xf = if snap.crate_broken {
            Mat4::from_rotation_translation(pose.rot, pose.pos)
        } else {
            Mat4::from_scale_rotation_translation(Vec3::splat(crate_rest_scale), pose.rot, pose.pos)
        };
        if let Some(mesh) = sr.ext {
            instances.push(MeshInstance::new(mesh, scene.mats.timber, xf));
        }
        if let Some(mesh) = sr.int {
            instances.push(MeshInstance::new(mesh, scene.mats.timber_raw, xf));
        }
    }

    let mut frame = RenderFrame::new(camera, scene.env);
    frame.time = snap.time;
    frame.dt = 1.0 / 60.0;
    frame.instances = &instances;
    frame.lights = &scene.static_lights;
    frame.particles = &snap.particles;
    frame.ui = ui;
    renderer.render_to_rgba8(&frame)
}

fn save_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if rgba.len() < (width * height * 4) as usize {
        return Err(format!("pixel buffer too short for {width}x{height}: {}", rgba.len()));
    }
    let file = File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let w = BufWriter::new(file);
    let mut enc = png::Encoder::new(w, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&rgba[..(width * height * 4) as usize])
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("[fracture_showcase] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    fs::create_dir_all(OUT_DIR).map_err(|e| format!("create out dir: {e}"))?;

    // ---- Fracture the source meshes (CPU generation timing) ----
    let pillar_size = Vec3::new(0.80, 2.20, 0.80);
    let crate_size = Vec3::new(0.82, 0.82, 0.82);

    // Pillar: chipped stone relief over layered masonry Voronoi cells.
    let pillar_mesh = box_mesh(pillar_size);
    let t0 = Instant::now();
    let pillar_result = nocturne_fracture::fracture_mesh_with_options(
        &pillar_mesh,
        PILLAR_SHARDS,
        FracturePattern::StoneMasonry { courses: 5 },
        PILLAR_SEED,
        2400.0,
        FractureOptions::stone(0.032),
    );
    let pillar_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = Instant::now();
    let crate_result = fracture_hollow_box_with_options(
        crate_size,
        0.055,
        CRATE_SHARDS,
        FracturePattern::WoodSplinters { grain_axis: Vec3::Y, anisotropy: 2.5 },
        CRATE_SEED,
        650.0,
        FractureOptions::wood(0.010, Vec3::Y),
    );
    let crate_ms = t1.elapsed().as_secs_f64() * 1000.0;

    println!(
        "[fracture_showcase] {}-shard pillar fracture generation: {:.3} ms, {} shards, volume error {:.4}%",
        PILLAR_SHARDS,
        pillar_ms,
        pillar_result.shards.len(),
        pillar_result.volume_error() * 100.0
    );
    println!(
        "[fracture_showcase] {}-plank hollow crate fracture generation: {:.3} ms, {} shards, volume error {:.4}%",
        CRATE_SHARDS,
        crate_ms,
        crate_result.shards.len(),
        crate_result.volume_error() * 100.0
    );
    if pillar_result.shards.len() != PILLAR_SHARDS || crate_result.shards.len() != CRATE_SHARDS {
        return Err("unexpected shard count from fracture generation".to_string());
    }

    // Pillar base sits exactly on the cobblestone plane y = 0 (box is centered at y = 1.1).
    let pillar_xf = Transform::from_pos(Vec3::new(-1.28, pillar_size.y * 0.5, -0.15));
    let crate_xf = Transform::from_pos_rot(Vec3::new(1.22, crate_size.y * 0.5, 0.16), Quat::from_rotation_y(0.36));

    // ---- Physics world: cobblestone courtyard slab + back wall ----
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.add_static(Obb::axis_aligned(Vec3::new(0.0, -0.5, 0.5), Vec3::new(12.0, 0.5, 12.0)), SurfaceKind::Concrete, 1);
    world.add_static(Obb::axis_aligned(Vec3::new(0.0, 1.5, -4.2), Vec3::new(6.5, 1.5, 0.2)), SurfaceKind::Concrete, 2);

    // ---- Structural support graph for the pillar ----
    let structure_cfg = StructureConfig { anchor_band: 0.16, ..StructureConfig::default() };
    let mut structure = FractureStructure::from_result(&pillar_result, structure_cfg).with_transform(pillar_xf);
    let pillar_dust_color = [0.66, 0.61, 0.52];
    let crate_dust_color = [0.68, 0.53, 0.35];
    let pillar_hit_local = Vec3::new(pillar_size.x * 0.5, 0.0, 0.0);
    let pillar_hit_world = pillar_xf.transform_point(pillar_hit_local);
    let pillar_dir = Vec3::new(0.90, 0.06, 0.32).normalize();

    // ---- Deterministic 5-second simulation (300 ticks @ 60 Hz) ----
    let mut snaps: Vec<Snap> = Vec::with_capacity(TOTAL_TICKS + 1);
    let crate_rest_poses: Vec<ShardPose> = crate_result
        .shards
        .iter()
        .enumerate()
        .map(|(index, s)| ShardPose {
            index,
            pos: crate_xf.transform_point(s.local_centroid),
            rot: crate_xf.rot,
        })
        .collect();
    snaps.push(Snap {
        time: 0.0,
        pillar_poses: collect_structure_poses(&world, &structure),
        crate_broken: false,
        crate_poses: Vec::new(),
        particles: Vec::new(),
    });
    let mut dust: Vec<Dust> = Vec::new();
    let mut crate_spawned: Vec<SpawnedShard> = Vec::new();
    let mut secondary_tick: Option<usize> = None;
    let mut secondary_report = String::from("none");
    let mut contact_events = Vec::new();

    for tick in 0..TOTAL_TICKS {
        if tick == PILLAR_TICK {
            let report = structure.apply_impact(pillar_hit_world, 0.95, 9000.0);
            if report.detached_islands.iter().all(|i| i.len() < 2) {
                return Err("pillar impact did not detach a connected upper compound island".to_string());
            }
            let summary = structure.spawn_detached(
                &mut world,
                Vec3::ZERO,
                Vec3::ZERO,
                SurfaceKind::Rock,
                2400.0,
                Some(ImpactImpulse::new(pillar_hit_world, pillar_dir, 5.2, 0.55)),
                10_000,
            );
            if summary.compounds == 0 {
                return Err("pillar upper island did not spawn as a Shape::Compound".to_string());
            }
            println!(
                "[fracture_showcase] t={:.2}s pillar impact: {} bonds broken, {} anchored shards, {} crater core shards, {} detached islands (largest {} shards), spawned {} compounds + {} core hulls",
                tick as f32 * SIM_DT,
                report.broken_bonds,
                report.anchored_shards.len(),
                report.core_shards.len(),
                report.detached_islands.len(),
                report.detached_islands.iter().map(|i| i.len()).max().unwrap_or(0),
                summary.compounds,
                summary.core_shards
            );
            burst_dust(
                &mut dust,
                pillar_hit_world,
                pillar_dir,
                0x5157_0001,
                28,
                pillar_dust_color,
            );
        }
        if tick == CRATE_TICK {
            let local_hit = Vec3::new(crate_size.x * 0.5, 0.05, 0.12);
            let crate_world_point = crate_xf.transform_point(local_hit);
            let dir = Vec3::new(-0.72, 0.20, 0.50).normalize();
            crate_spawned = spawn_fracture_shards(
                &mut world,
                &crate_result,
                crate_xf,
                Vec3::ZERO,
                Vec3::ZERO,
                Some(ImpactImpulse::new(crate_world_point, dir, 4.9, 1.0)),
                SurfaceKind::Wood,
                650.0,
                20_000,
            );
            if crate_spawned.len() != crate_result.shards.len() {
                return Err(format!(
                    "hollow crate spawned {} of {} planks",
                    crate_spawned.len(),
                    crate_result.shards.len()
                ));
            }
            println!(
                "[fracture_showcase] t={:.2}s crate burst: {} hollow planks spawned",
                tick as f32 * SIM_DT,
                crate_spawned.len()
            );
            burst_dust(
                &mut dust,
                crate_world_point,
                dir,
                0x5157_0002,
                24,
                crate_dust_color,
            );
        }

        world.step(SIM_DT);
        contact_events.clear();
        world.drain_contact_events(&mut contact_events);
        let shatter_events = structure.handle_contact_events(
            &mut world,
            &contact_events,
            SurfaceKind::Rock,
            2400.0,
            10_000,
        );
        for ev in shatter_events {
            if secondary_tick.is_none() {
                secondary_tick = Some(tick + 1);
                secondary_report = format!(
                    "chunk {} ({} shards) at {:.2} m/s, contact ({:.2}, {:.2}, {:.2})",
                    ev.chunk_index,
                    ev.shard_indices.len(),
                    ev.rel_speed,
                    ev.point.x,
                    ev.point.y,
                    ev.point.z
                );
            }
            burst_dust(
                &mut dust,
                ev.point + Vec3::new(0.0, 0.12, 0.0),
                Vec3::new(0.15, 0.65, 0.15),
                0x5157_0003u32.wrapping_add(ev.chunk_index as u32 * 97),
                32,
                pillar_dust_color,
            );
        }

        step_dust(&mut dust, SIM_DT);

        let crate_broken = !crate_spawned.is_empty();
        snaps.push(Snap {
            time: (tick + 1) as f32 * SIM_DT,
            pillar_poses: collect_structure_poses(&world, &structure),
            crate_broken,
            crate_poses: if crate_broken {
                collect_spawned_poses(&world, &crate_spawned)
            } else {
                Vec::new()
            },
            particles: dust_sprites(&dust),
        });
    }

    let shatter_tick = secondary_tick.ok_or_else(|| {
        "toppled upper compound never triggered secondary ground-impact shatter".to_string()
    })?;
    println!(
        "[fracture_showcase] secondary shatter at t={:.2}s: {secondary_report}",
        shatter_tick as f32 * SIM_DT
    );

    let mut finite = true;
    for s in crate_spawned.iter() {
        if let Some(b) = world.body(s.body) {
            if !b.pos.is_finite() || !b.rot.is_finite() || !b.linvel.is_finite() {
                finite = false;
            }
        }
    }
    for pose in snaps.last().unwrap().pillar_poses.iter() {
        if !pose.pos.is_finite() || !pose.rot.is_finite() {
            finite = false;
        }
    }
    let max_pen = world.max_penetration();
    let sleeping = world.stats().sleeping;
    println!(
        "[fracture_showcase] simulation: pillar {} shards rendered, crate {} planks, finite {}, sleeping {}, final penetration {:.5} m",
        snaps.last().unwrap().pillar_poses.len(),
        crate_spawned.len(),
        finite,
        sleeping,
        max_pen
    );
    if !finite {
        return Err("non-finite destruction state after simulation".to_string());
    }

    // ---- Renderer + procedural PBR materials ----
    let gpu = nocturne_render::create_device(None)?;
    let mut renderer = Renderer::new(
        &gpu,
        nocturne_render::wgpu::TextureFormat::Rgba8UnormSrgb,
        1280,
        800,
        RenderSettings::preset(QualityPreset::High),
    );
    // Native resolution with temporal AA disabled for crisp, ghost-free captures and video.
    let mut settings = RenderSettings::preset(QualityPreset::High);
    settings.taa = false;
    settings.render_scale = 1.0;
    settings.upscaler = Upscaler::Spatial;
    settings.auto_exposure = false;
    settings.sharpen = 0.18;
    renderer.set_settings(settings);
    renderer.reset_history();
    let mats = create_materials(&mut renderer);

    let ground_mesh = box_mesh(Vec3::new(24.0, 0.2, 24.0));
    let wall_mesh = box_mesh(Vec3::new(13.0, 3.0, 0.4));
    let cap_mesh = box_mesh(Vec3::new(13.45, 0.18, 0.56));
    let pilaster_mesh = box_mesh(Vec3::new(0.55, 3.15, 0.55));
    let jambs_mesh = box_mesh(Vec3::new(0.32, 2.25, 0.30));
    let lintel_mesh = box_mesh(Vec3::new(2.35, 0.36, 0.30));
    let door_mesh = box_mesh(Vec3::new(1.68, 2.15, 0.08));
    let lamp_mesh = box_mesh(Vec3::new(0.17, 0.23, 0.15));
    let pilaster_cap_mesh = box_mesh(Vec3::new(0.74, 0.16, 0.74));

    let ground_id = renderer.upload_mesh(&ground_mesh);
    let wall_id = renderer.upload_mesh(&wall_mesh);
    let cap_id = renderer.upload_mesh(&cap_mesh);
    let pilaster_id = renderer.upload_mesh(&pilaster_mesh);
    let jambs_id = renderer.upload_mesh(&jambs_mesh);
    let lintel_id = renderer.upload_mesh(&lintel_mesh);
    let door_id = renderer.upload_mesh(&door_mesh);
    let lamp_id = renderer.upload_mesh(&lamp_mesh);
    let pilaster_cap_id = renderer.upload_mesh(&pilaster_cap_mesh);
    let pillar_shards = upload_shards(&mut renderer, &pillar_result.shards);
    let crate_shards = upload_shards(&mut renderer, &crate_result.shards);

    let mut static_instances = Vec::new();
    let no_rot = Quat::IDENTITY;
    static_instances.push(MeshInstance::new(
        ground_id,
        mats.cobble,
        Mat4::from_rotation_translation(no_rot, Vec3::new(0.0, -0.1, 0.5)),
    ));
    static_instances.push(MeshInstance::new(
        wall_id,
        mats.brick,
        Mat4::from_rotation_translation(no_rot, Vec3::new(0.0, 1.5, -4.2)),
    ));
    static_instances.push(MeshInstance::new(
        cap_id,
        mats.stone,
        Mat4::from_rotation_translation(no_rot, Vec3::new(0.0, 3.09, -4.2)),
    ));
    for x in [-4.8f32, 4.8] {
        static_instances.push(MeshInstance::new(
            pilaster_id,
            mats.brick,
            Mat4::from_rotation_translation(no_rot, Vec3::new(x, 1.575, -3.98)),
        ));
        static_instances.push(MeshInstance::new(
            pilaster_cap_id,
            mats.stone,
            Mat4::from_rotation_translation(no_rot, Vec3::new(x, 3.24, -3.98)),
        ));
    }
    for x in [-0.96f32, 0.96] {
        static_instances.push(MeshInstance::new(
            jambs_id,
            mats.stone,
            Mat4::from_rotation_translation(no_rot, Vec3::new(x, 1.125, -3.96)),
        ));
    }
    static_instances.push(MeshInstance::new(
        lintel_id,
        mats.stone,
        Mat4::from_rotation_translation(no_rot, Vec3::new(0.0, 2.43, -3.96)),
    ));
    static_instances.push(MeshInstance::new(
        door_id,
        mats.door_wood,
        Mat4::from_rotation_translation(no_rot, Vec3::new(0.0, 1.08, -3.99)),
    ));

    let mut static_lights = Vec::new();
    for x in [-1.62f32, 1.62] {
        let mut lamp = MeshInstance::new(
            lamp_id,
            mats.lamp,
            Mat4::from_rotation_translation(no_rot, Vec3::new(x, 2.05, -3.88)),
        );
        lamp.emissive = 1.0;
        static_instances.push(lamp);
        static_lights.push(Light::point(Vec3::new(x, 2.05, -3.72), [1.0, 0.62, 0.30], 1.8, 6.5));
    }

    let env = Environment::at_time(16.4);
    let scene = Scene {
        static_instances,
        static_lights,
        env,
        pillar_shards,
        crate_shards,
        crate_rest_poses,
        mats,
    };

    // ---- Render 4 keyframe PNGs at 1280x800 native resolution ----
    renderer.resize(1280, 800);
    let camera = Camera::look_at(Vec3::new(3.55, 2.55, 5.85), Vec3::new(-0.10, 1.00, -0.10), 45f32.to_radians());
    let ui = UiDrawList::default();

    // Stage 1 capture: mid-crater and visibly tilting intact upper column before ground impact.
    let stage1_tick = {
        let span = shatter_tick.saturating_sub(PILLAR_TICK);
        (PILLAR_TICK + (span / 2).clamp(10, 18)).min(shatter_tick.saturating_sub(2))
    };
    // Stage 2 capture: shortly after the toppled column shatters on the cobblestones.
    let stage2_tick = (shatter_tick + 8).min(TOTAL_TICKS);
    // Stage 3 capture: hollow crate burst with planks flying.
    let stage3_tick = (CRATE_TICK + 13).min(TOTAL_TICKS);
    let keyframes = [
        ("pillar_crater_topple.png", stage1_tick),
        ("secondary_shatter.png", stage2_tick),
        ("hollow_crate_burst.png", stage3_tick),
        ("rubble_final.png", TOTAL_TICKS),
    ];
    for (name, idx) in keyframes {
        let snap = &snaps[idx.min(snaps.len() - 1)];
        renderer.reset_history();
        let pixels = render_frame(&mut renderer, &scene, snap, camera, &ui);
        let path = format!("{OUT_DIR}/{name}");
        save_png(&path, 1280, 800, &pixels)?;
        eprintln!("[fracture_showcase] wrote {path} (t={:.2}s)", snap.time);
    }

    // ---- Render 150-frame 5.0 s 960x600 video through nice -n 10 ffmpeg ----
    renderer.resize(960, 600);
    renderer.reset_history();
    let mp4_path = format!("{OUT_DIR}/fracture_aaa_demo.mp4");
    let mut ffmpeg = Command::new("nice")
        .args([
            "-n",
            "10",
            "ffmpeg",
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgba",
            "-video_size",
            "960x600",
            "-framerate",
            "30",
            "-i",
            "-",
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "19",
            "-pix_fmt",
            "yuv420p",
            "-r",
            "30",
            "-movflags",
            "+faststart",
            &mp4_path,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn ffmpeg: {e}"))?;
    let mut stdin = ffmpeg.stdin.take().ok_or_else(|| "ffmpeg stdin unavailable".to_string())?;
    for frame_i in 0..150usize {
        let idx = if frame_i == 149 { TOTAL_TICKS } else { (frame_i * 2).min(TOTAL_TICKS) };
        if idx == 0 || idx == PILLAR_TICK || idx == shatter_tick || idx == CRATE_TICK {
            renderer.reset_history();
        }
        let pixels = render_frame(&mut renderer, &scene, &snaps[idx], camera, &ui);
        stdin
            .write_all(&pixels[..(960 * 600 * 4) as usize])
            .map_err(|e| format!("write ffmpeg frame {frame_i}: {e}"))?;
    }
    drop(stdin);
    let output = ffmpeg.wait_with_output().map_err(|e| format!("wait ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    eprintln!("[fracture_showcase] wrote {mp4_path} (150 frames, 960x600, 30 fps)");

    let wgpu_errors = gpu.errors();
    eprintln!("[fracture_showcase] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    Ok(())
}
