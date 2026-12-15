//! The real Kestrel Range level, loaded statically into the renderer (no gameplay, no physics): every static,
//! scatter batch, dynamic prop at its spawn pose, light, and one of each enemy at its spawn point.
//! This is the render lab's view of real content; the game binary (`kestrel`) owns the playable version.

use glam::{Mat4, Quat, Vec3};
use nocturne_core::Transform;
use kestrel_content::{EnemyKind, LevelDesc, LevelGenParams, PartDef};
use nocturne_render::*;
use std::collections::HashMap;

// ---- lighting unit conversion (OWNER: lighting; docs/WAVE2.md section 4) ----
/// The level authors lamp strength in abstract units (3 to 26). One unit = this many kilocandela.
/// A 26-unit sodium pylon lamp becomes 2.2 kcd: about 45 lux on the ground 7 m below it.
pub const LIGHT_KCD_PER_UNIT: f32 = 0.085;
/// Luminance of an emissive surface at material emissive 1.0 x instance emissive 1.0, in kilonits (a lamp lens).
pub const EMISSIVE_KNIT: f32 = 8.0;

/// Everything bounce light needs from a level: static geometry, average surface colours, steady lamps.
pub fn gi_source(level: &LevelDesc) -> nocturne_render::GiSource {
    use nocturne_render::nocturne_trace::probes::ProbeLamp;
    let albedo = level.materials.iter().map(|m| nocturne_render::mean_albedo(&m.albedo, m.base_color)).collect();
    let statics = level.statics.iter().map(|s| (s.mesh, s.transform.matrix(), s.material));
    let scatter = level.scatter.iter().flat_map(|b| b.transforms.iter().map(move |t| (b.mesh, t.matrix(), b.material)));
    let lamps = level
        .lights
        .iter()
        .map(|l| ProbeLamp {
            pos: l.pos,
            intensity: glam::Vec3::from(l.color) * (l.intensity * LIGHT_KCD_PER_UNIT),
            radius: l.radius,
            spot: l.spot.map(|(d, inner, outer)| (d.normalize_or_zero(), inner.cos(), outer.cos())),
        })
        .collect();
    nocturne_render::GiSource::build(level.meshes.iter().map(|m| (m.mesh.positions.as_slice(), m.mesh.indices.as_slice())), statics.chain(scatter), albedo, lamps)
}

/// Full-range parallax relief of a material in METRES (the height texture spans 0..1 over this depth). The shader's
/// `height_scale` is in texture-tile units, so the renderer value is `depth_m * uv_scale` (one tile = 1 / uv_scale metres).
/// Zero = no parallax march at all (thin coatings: the normal map already carries the detail, and the march costs
/// fetches). Values follow what each surface physically does (docs/references/materials-terrain-modelling.md section 4):
/// concrete pits and aggregate ~5 cm, sand ripples ~5 cm, desert rock strata ~12 cm, corrugation ribs ~2.5 cm, wood grain ~1 cm,
/// painted / bare / galvanised metal under 5 mm. The materials engineer's own suggested table did not reach
/// `docs/guide-notes/wave2-materials.md`, so these are renderer-side judgement; tune by eye from close-up captures.
pub fn relief_depth_m(material: &str) -> f32 {
    match material {
        "sand" => 0.05,
        "rock" => 0.10,
        "packed_dirt" => 0.04,
        "concrete" | "concrete_stained" => 0.05,
        "asphalt" => 0.025,
        "corrugated_steel" => 0.025,
        "rusted_metal" => 0.012,
        "wood_crate" | "wood_plank" => 0.012,
        "rubber" => 0.008,
        "canvas" => 0.006,
        "desert_rock" => 0.12,
        "dry_bark" => 0.03,
        _ => 0.0, // thin-coated metals, plastics, shells, glass, emissive, weapon parts, foliage
    }
}

pub struct LevelView {
    pub name: String,
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_deg: f32,
}

pub struct LevelScene {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    /// (steady intensity in kcd, flicker amount 0..1) per light; `frame` animates `lights` from these.
    light_base: Vec<(f32, f32)>,
    ui: UiDrawList,
    viewmodel: Vec<(usize, Mat4)>,
    last_camera: Option<Camera>,
    pub views: Vec<LevelView>,
    pub route: Vec<(Vec3, Vec3)>,
    pub time_of_day: f32,
    pub tick_count: u64,
}

fn part_instance(mesh_ids: &[Option<MeshId>], mat_ids: &[MaterialId], p: &PartDef, root: Mat4, local_override: Option<Mat4>) -> Option<MeshInstance> {
    let mesh = (*mesh_ids.get(p.mesh)?)?;
    let m = root * local_override.unwrap_or_else(|| p.local.matrix());
    let mut i = MeshInstance::new(mesh, *mat_ids.get(p.material)?, m);
    if p.emissive > 0.0 {
        i.emissive = p.emissive;
    }
    Some(i)
}

impl LevelScene {
    pub fn new(r: &mut Renderer, texture_size: u32) -> Self {
        let t0 = std::time::Instant::now();
        let params = LevelGenParams { texture_size, ..LevelGenParams::default() };
        let level = kestrel_content::generate_level(&params);
        eprintln!("[nocturne_lab] generate_level: {:.2} s", t0.elapsed().as_secs_f32());
        let t1 = std::time::Instant::now();
        let scene = Self::from_level(r, &level);
        // Bounce light: hand the renderer the static geometry, each material's average colour and the lamps.
        let t2 = std::time::Instant::now();
        r.set_gi_source(Some(gi_source(&level)));
        eprintln!("[nocturne_lab] bounce-light scene: {:.2} s", t2.elapsed().as_secs_f32());
        eprintln!(
            "[nocturne_lab] upload: {:.2} s ({} instances, {} lights, {} meshes, {} materials)",
            t1.elapsed().as_secs_f32(),
            scene.instances.len(),
            scene.lights.len(),
            level.meshes.len(),
            level.materials.len()
        );
        let ts = r.texture_stats();
        eprintln!(
            "[nocturne_lab] material textures: {} {} px, {}/{} layers, VRAM {:.1} MB (old RGBA8 allocation {:.1} MB, x{:.2}), cache {} hits / {} misses, encode {:.2} s, create_material total {:.2} s",
            if r.textures_compressed() { "BC7/BC5" } else { "RGBA8" },
            r.texture_size_px(),
            ts.layers_used,
            ts.layers_allocated,
            ts.vram_bytes as f64 / 1e6,
            ts.rgba8_equivalent_bytes as f64 / 1e6,
            ts.rgba8_equivalent_bytes as f64 / ts.vram_bytes.max(1) as f64,
            ts.cache.hits,
            ts.cache.misses,
            ts.cache.encode_secs,
            ts.create_secs
        );
        scene
    }

    pub fn from_level(r: &mut Renderer, level: &LevelDesc) -> Self {
        // ---- materials (index-aligned with level.materials), then one Terrain material on top
        r.reserve_materials(level.materials.len() as u32 + 1); // allocate the texture arrays once, at the final size
        let mut mat_ids: Vec<MaterialId> = Vec::with_capacity(level.materials.len());
        for m in &level.materials {
            let mut d = MaterialDesc::standard(&m.albedo, &m.normal, &m.orm);
            d.base_color = m.base_color;
            d.roughness = m.roughness;
            d.metallic = m.metallic;
            d.emissive = m.emissive;
            d.uv_scale = m.uv_scale;
            d.triplanar = m.triplanar;
            d.height_scale = relief_depth_m(&m.name) * m.uv_scale;
            d.detail_strength = 0.5;
            d.detail_scale = if m.triplanar { 2.0 } else { 10.0 };
            mat_ids.push(r.create_material(&d));
        }
        let layer = |name: &str| level.material_index(name).map(|i| mat_ids[i]);
        let terrain_mat = match (layer("sand"), layer("rock"), layer("packed_dirt"), level.material_index("sand")) {
            (Some(s), Some(k), Some(p), Some(si)) => {
                let m = &level.materials[si];
                let mut d = MaterialDesc::standard(&m.albedo, &m.normal, &m.orm);
                d.uv_scale = m.uv_scale;
                d.triplanar = true;
                d.height_scale = relief_depth_m("sand") * m.uv_scale;
                d.detail_strength = 0.5;
                d.detail_scale = 2.0;
                d.kind = MaterialKind::Terrain { layers: [s, k, p] };
                Some(r.create_material(&d))
            }
            _ => None,
        };

        // ---- meshes: group "<name>#lodN" variants under their base mesh
        let by_name: HashMap<&str, usize> = level.meshes.iter().enumerate().map(|(i, m)| (m.name.as_str(), i)).collect();
        let mut mesh_ids: Vec<Option<MeshId>> = vec![None; level.meshes.len()];
        for (i, m) in level.meshes.iter().enumerate() {
            if m.name.contains("#lod") || m.mesh.indices.is_empty() {
                continue;
            }
            let mut lods = vec![&m.mesh];
            for n in 1..4 {
                match by_name.get(format!("{}#lod{}", m.name, n).as_str()) {
                    Some(&j) if !level.meshes[j].mesh.indices.is_empty() => lods.push(&level.meshes[j].mesh),
                    _ => break,
                }
            }
            mesh_ids[i] = Some(r.upload_mesh_lods(&lods));
        }

        let mut instances: Vec<MeshInstance> = Vec::new();
        // ---- statics
        for s in &level.statics {
            let Some(mesh) = mesh_ids.get(s.mesh).copied().flatten() else { continue };
            let material = if s.is_terrain { terrain_mat.unwrap_or(mat_ids[s.material]) } else { mat_ids[s.material] };
            let mut i = MeshInstance::new(mesh, material, s.transform.matrix());
            i.flags = if s.casts_shadow { InstanceFlags::CAST_SHADOW } else { InstanceFlags::NONE };
            instances.push(i);
        }
        // ---- scatter
        for b in &level.scatter {
            let Some(mesh) = mesh_ids.get(b.mesh).copied().flatten() else { continue };
            let mut flags = if b.casts_shadow { InstanceFlags::CAST_SHADOW.0 } else { 0 };
            if b.wind {
                flags |= InstanceFlags::WIND.0;
            }
            for t in &b.transforms {
                let mut i = MeshInstance::new(mesh, mat_ids[b.material], t.matrix());
                i.flags = InstanceFlags(flags);
                instances.push(i);
            }
        }
        // ---- dynamic props at their spawn pose
        for d in &level.dynamics {
            let Some(def) = level.prop_def(d.kind) else { continue };
            let Some(mesh) = mesh_ids.get(def.mesh).copied().flatten() else { continue };
            instances.push(MeshInstance::new(mesh, mat_ids[def.material], d.transform.matrix()));
        }
        // ---- enemies in their rest pose
        let lib = &level.parts;
        for (n, e) in level.enemy_spawns.iter().enumerate() {
            let yaw = Quat::from_rotation_y(n as f32 * 1.7);
            match e.kind {
                EnemyKind::Drone | EnemyKind::Turret => {
                    let key = if e.kind == EnemyKind::Drone { "drone" } else { "turret" };
                    let root = Mat4::from_rotation_translation(yaw, e.pos);
                    for p in lib.assemblies.get(key).map(|v| v.as_slice()).unwrap_or(&[]) {
                        instances.extend(part_instance(&mesh_ids, &mat_ids, p, root, None));
                    }
                }
                EnemyKind::Walker => {
                    let body_h = lib.scalar("walker.body_height").unwrap_or(0.86);
                    let l1 = lib.scalar("walker.leg_upper_len").unwrap_or(0.55);
                    let l2 = lib.scalar("walker.leg_lower_len").unwrap_or(0.78);
                    let stance = lib.scalar("walker.rest_stance_radius").unwrap_or(0.98);
                    let legs = lib.scalar("walker.leg_count").unwrap_or(6.0) as usize;
                    let root = Mat4::from_rotation_translation(yaw, e.pos + Vec3::Y * body_h);
                    let parts = lib.assemblies.get("walker").map(|v| v.as_slice()).unwrap_or(&[]);
                    let find = |name: &str| parts.iter().find(|p| p.name == name);
                    for p in parts {
                        if matches!(p.name.as_str(), "leg_upper" | "leg_lower" | "foot") {
                            continue;
                        }
                        instances.extend(part_instance(&mesh_ids, &mat_ids, p, root, None));
                    }
                    // Static 2-bone pose per leg in the hip's (outward = +X, up = +Y) plane.
                    for k in 0..legs {
                        let Some(hip) = lib.socket("walker", &format!("hip{k}")) else { continue };
                        let hip_m = Transform::from_pos_rot(hip.pos, hip.rot).matrix();
                        let reach = (stance - Vec3::new(hip.pos.x, 0.0, hip.pos.z).length()).max(0.25);
                        let (fx, fy) = (reach, -(body_h + hip.pos.y));
                        let d = (fx * fx + fy * fy).sqrt().min(l1 + l2 - 1e-3);
                        let a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0).acos();
                        let base = fy.atan2(fx);
                        let (kx, ky) = ((base + a).cos() * l1, (base + a).sin() * l1); // knee above the hip-foot line
                        let th1 = kx.atan2(-ky);
                        let th2 = (fx - kx).atan2(-(fy - ky));
                        let upper = hip_m * Mat4::from_rotation_z(th1);
                        let lower = hip_m * Mat4::from_translation(Vec3::new(kx, ky, 0.0)) * Mat4::from_rotation_z(th2);
                        let foot = hip_m * Mat4::from_translation(Vec3::new(fx, fy, 0.0));
                        for (name, m) in [("leg_upper", upper), ("leg_lower", lower), ("foot", foot)] {
                            if let Some(p) = find(name) {
                                instances.extend(part_instance(&mesh_ids, &mat_ids, p, root, Some(m)));
                            }
                        }
                    }
                }
            }
        }
        // ---- first-person rifle (camera-relative, placed every frame)
        let mut viewmodel = Vec::new();
        let grip = Mat4::from_translation(Vec3::new(0.2, -0.2, -0.32));
        for p in lib.assemblies.get("vm_rifle").map(|v| v.as_slice()).unwrap_or(&[]) {
            if let Some(mut i) = part_instance(&mesh_ids, &mat_ids, p, Mat4::IDENTITY, None) {
                i.flags = InstanceFlags(InstanceFlags::VIEWMODEL.0);
                viewmodel.push((instances.len(), grip * p.local.matrix()));
                instances.push(i);
            }
        }

        if std::env::var_os("NOCTURNE_MESH_REPORT").is_some() {
            // Triangle budget by mesh: instances x tris per LOD, heaviest first.
            let mut by_mesh: HashMap<u32, u32> = HashMap::new();
            for i in &instances {
                *by_mesh.entry(i.mesh.0).or_default() += 1;
            }
            let mut rows: Vec<(u64, String)> = Vec::new();
            for (i, m) in level.meshes.iter().enumerate() {
                let Some(id) = mesh_ids[i] else { continue };
                let n = by_mesh.get(&id.0).copied().unwrap_or(0);
                let tri = |j: usize| level.meshes.get(j).map_or(0, |m| m.mesh.indices.len() / 3);
                let mut per_lod = vec![m.mesh.indices.len() / 3];
                for k in 1..4 {
                    match by_name.get(format!("{}#lod{}", m.name, k).as_str()) {
                        Some(&j) => per_lod.push(tri(j)),
                        None => break,
                    }
                }
                let mut errs = String::new();
                if per_lod.len() > 1 {
                    let mut chain: Vec<&nocturne_core::MeshData> = vec![&m.mesh];
                    for k in 1..per_lod.len() {
                        if let Some(&j) = by_name.get(format!("{}#lod{}", m.name, k).as_str()) {
                            chain.push(&level.meshes[j].mesh);
                        }
                    }
                    errs = format!(" err(m) {:.3?}", nocturne_render::lod::lod_errors(&chain));
                }
                rows.push((per_lod[0] as u64 * n as u64, format!("mesh {:<4} {:<28} x{:<5} lods(tris) {:?}{}", id.0, m.name, n, per_lod, errs)));
            }
            rows.sort_by(|a, b| b.0.cmp(&a.0));
            let total: u64 = rows.iter().map(|r| r.0).sum();
            eprintln!("[mesh report] total LOD0 triangles over all instances: {total}");
            for (t, r) in rows.iter().filter(|r| r.1.contains("terrain_chunk")).take(64) {
                eprintln!("[mesh report] chunk {t:>9}  {r}");
            }
            for (t, r) in rows.iter().take(40) {
                eprintln!("[mesh report] {t:>9}  {r}");
            }
        }
        // Emissive surfaces: scale authored strengths to physical luminance.
        for i in instances.iter_mut() {
            i.emissive *= EMISSIVE_KNIT;
        }

        // ---- lights
        let lights = level
            .lights
            .iter()
            .map(|l| Light {
                pos: l.pos,
                radius: l.radius,
                color: l.color,
                intensity: l.intensity * LIGHT_KCD_PER_UNIT,
                kind: match l.spot {
                    Some((dir, inner, outer)) => LightKind::Spot { dir: dir.normalize_or_zero(), inner, outer },
                    None => LightKind::Point,
                },
                casts_shadow: l.spot.is_some(),
            })
            .collect();

        // ---- named views from points of interest
        let hf = &level.heightfield;
        let spawn = level.player_spawn;
        let eye_h = Vec3::Y * 1.7;
        let mut views = vec![LevelView { name: "spawn".into(), eye: spawn.pos + eye_h, target: spawn.pos + eye_h + spawn.rot * Vec3::NEG_Z * 10.0, fov_deg: 75.0 }];
        for (name, pos) in &level.points_of_interest {
            if name == "spawn" {
                continue;
            }
            let to_spawn = Vec3::new(spawn.pos.x - pos.x, 0.0, spawn.pos.z - pos.z);
            let (eye, target) = if name == "overlook" {
                (*pos + eye_h, Vec3::new(0.0, hf.height_at(0.0, 0.0) + 2.0, 0.0))
            } else {
                let back = if to_spawn.length() > 1.0 { to_spawn.normalize() } else { Vec3::Z };
                let mut eye = *pos + back * 20.0;
                eye.y = hf.height_at(eye.x, eye.z) + 2.2;
                (eye, *pos + Vec3::Y * 1.6)
            };
            views.push(LevelView { name: name.clone(), eye, target, fov_deg: 70.0 });
        }
        let ground = hf.height_at(0.0, 0.0);
        r.set_ground_level(ground, 125.0);
        views.push(LevelView { name: "aerial".into(), eye: Vec3::new(40.0, ground + 120.0, 190.0), target: Vec3::new(0.0, ground, -10.0), fov_deg: 55.0 });
        views.push(LevelView { name: "closeup".into(), eye: spawn.pos + Vec3::new(-1.5, 1.2, -9.0), target: spawn.pos + Vec3::new(0.0, 0.7, -14.0), fov_deg: 55.0 });

        if std::env::var_os("NOCTURNE_MESH_REPORT").is_some() {
            for v in &views {
                eprintln!("[view] {:<12} eye ({:.1}, {:.1}, {:.1}) target ({:.1}, {:.1}, {:.1}) fov {}", v.name, v.eye.x, v.eye.y, v.eye.z, v.target.x, v.target.y, v.target.z, v.fov_deg);
            }
        }
        // ---- benchmark route: a loop through the main areas at head height
        let poi = |n: &str| level.points_of_interest.iter().find(|(k, _)| k == n).map(|(_, p)| *p);
        let mut stops: Vec<Vec3> = ["spawn", "toybox", "bunkers", "radar", "containers", "yard", "tanks", "hangar", "range", "gate"].iter().filter_map(|n| poi(n)).collect();
        if stops.len() < 3 {
            stops = vec![spawn.pos, Vec3::new(40.0, ground, -20.0), Vec3::new(-40.0, ground, -20.0)];
        }
        let n = stops.len();
        let route = (0..n)
            .map(|i| {
                let mut eye = stops[i];
                eye.y = hf.height_at(eye.x, eye.z) + 3.0;
                let mut tgt = stops[(i + 1) % n];
                tgt.y = hf.height_at(tgt.x, tgt.z) + 1.5;
                (eye, tgt)
            })
            .collect();

        let light_base = level.lights.iter().map(|l| (l.intensity * LIGHT_KCD_PER_UNIT, l.flicker)).collect();
        Self { instances, lights, light_base, ui: UiDrawList::default(), viewmodel, last_camera: None, views, route, time_of_day: 17.5, tick_count: 0 }
    }

    pub fn tick(&mut self) {
        self.tick_count += 1;
    }

    pub fn frame(&mut self, camera: Camera, _alpha: f32, time: f32, dt: f32) -> RenderFrame<'_> {
        let cam_mat = |c: &Camera| Mat4::from_rotation_translation(c.rot, c.pos);
        let (cur, prev) = (cam_mat(&camera), cam_mat(&self.last_camera.unwrap_or(camera)));
        for (idx, local) in &self.viewmodel {
            let i = &mut self.instances[*idx];
            i.transform = cur * *local;
            i.prev_transform = prev * *local;
        }
        self.last_camera = Some(camera);
        // Lamp animation (lighting owner): beacons pulse slowly, tired lamps shimmer a little. Driven by render time
        // only, so captures stay deterministic.
        for (i, (l, &(base, flicker))) in self.lights.iter_mut().zip(&self.light_base).enumerate() {
            let ph = i as f32 * 2.399;
            l.intensity = if flicker > 0.5 {
                // Aviation-style beacon: a soft flash about every 1.4 s over a dim steady glow.
                let s = (time * 4.5 + ph).sin().max(0.0);
                base * (0.12 + 0.88 * s * s * s * s)
            } else if flicker > 0.0 {
                let n = (time * 31.0 + ph).sin() * (time * 12.7 + ph * 1.7).sin() * (time * 5.3 + ph * 0.6).sin();
                base * (1.0 - flicker * (0.5 + 0.5 * n))
            } else {
                base
            };
        }
        RenderFrame {
            camera,
            time,
            dt,
            env: Environment::at_time(self.time_of_day),
            instances: &self.instances,
            lights: &self.lights,
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &self.ui,
            water: &[],
            grass: None,
            impostors: &[],
        }
    }

    pub fn reset_history(&mut self) {
        self.last_camera = None;
    }
}
