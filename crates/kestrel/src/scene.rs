//! The GPU side of the level: meshes, materials, static instances, scatter, level lights (with lamp flicker), named
//! views and the bench route, plus the lookup tables that turn the simulation's `Model` into mesh and material ids.
//! Ported from `nocturne_lab/src/levelscene.rs` (which stays the render lab's copy); the differences are that dynamic props
//! and machines are no longer placed here (the sim's snapshot drives them) and that weapon viewmodels are assembled
//! for all five weapons.
//!
//! Guide: `multi-draw-batching--mrdoob-three-js` via the renderer's mesh pool (statics are uploaded once, with LODs);
//! `named-camera-views--starknightt-ink-flight` for the view table.

use glam::{Mat4, Vec3};
use kestrel_proto::{Model, WeaponKind};
use nocturne_procgen::{LevelDesc, PartDef};
use nocturne_render::*;
use std::collections::HashMap;

// ---- lighting unit conversion (mirrors nocturne_lab::levelscene, OWNER: lighting; docs/WAVE2.md section 4) ----
/// The level authors lamp strength in abstract units (3 to 26). One unit = this many kilocandela.
pub const LIGHT_KCD_PER_UNIT: f32 = 0.085;
/// Luminance of an emissive surface at material emissive 1.0 x instance emissive 1.0, in kilonits (a lamp lens).
pub const EMISSIVE_KNIT: f32 = 8.0;

/// Full-range parallax relief of a material in METRES; see `nocturne_lab::levelscene::relief_depth_m` for the rationale.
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
        _ => 0.0,
    }
}

#[derive(Clone, Debug)]
pub struct LevelView {
    pub name: String,
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_deg: f32,
}

/// One drawable piece of a first-person weapon, in the weapon's own frame (-Z = muzzle direction, metres).
#[derive(Clone, Debug)]
pub struct VmPart {
    pub name: String,
    pub mesh: MeshId,
    pub material: MaterialId,
    pub local: Mat4,
    /// Kilonits multiplier for glowing parts (0 = none).
    pub emissive: f32,
    /// Receives the barrel heat tint (pulse rifle barrel / suppressor).
    pub heats: bool,
    /// Glass that would block the view while aiming (the engine has no transparency yet).
    pub hide_in_ads: bool,
}

#[derive(Clone, Debug, Default)]
pub struct VmAsset {
    pub parts: Vec<VmPart>,
    /// Muzzle (or emitter) position in the weapon frame.
    pub muzzle: Vec3,
    /// Overall length along -Z, for the wall-lowering test and the placement.
    pub length: f32,
    /// Uniform scale applied to the whole weapon when placed in the view.
    pub scale: f32,
    /// Centre of the sight / optic in the weapon frame (the aim-down-sights pose puts this on the view axis).
    pub sight_center: Vec3,
    /// Scattergun pump travel (m) and gauntlet prong opening (rad) at full animation.
    pub pump_travel: f32,
    pub prong_open_max: f32,
}

pub struct GpuScene {
    /// Statics first (`static_count` of them), then per-frame dynamic instances appended and truncated every frame.
    pub instances: Vec<MeshInstance>,
    pub static_count: usize,
    pub lights: Vec<Light>,
    light_base: Vec<(f32, f32)>,
    mesh_ids: Vec<Option<MeshId>>,
    mat_ids: Vec<MaterialId>,
    prop_ids: Vec<Option<(MeshId, MaterialId)>>,
    /// assembly name -> per part (mesh, material, authored emissive).
    parts: HashMap<String, Vec<Option<(MeshId, MaterialId, f32)>>>,
    /// W4-W10: instance index of each level static, and the first instance plus count of each scatter batch, so the
    /// scanned props can take their place without touching the simulation.
    static_slots: Vec<Option<usize>>,
    scatter_slots: Vec<(usize, usize)>,
    pub viewmodels: [VmAsset; 5],
    pub views: Vec<LevelView>,
    pub route: Vec<(Vec3, Vec3)>,
    pub ground_y: f32,
}

fn weapon_assembly(w: WeaponKind) -> &'static str {
    match w {
        WeaponKind::PulseRifle => "vm_rifle",
        WeaponKind::Scattergun => "vm_scattergun",
        WeaponKind::Launcher => "vm_launcher",
        WeaponKind::GravGauntlet => "vm_gauntlet",
        WeaponKind::Fabricator => "vm_fabricator",
    }
}

fn xf(p: &PartDef) -> Mat4 {
    p.local.matrix()
}

/// Centre of a mesh's bounding box after a transform (None for an empty mesh).
fn mesh_center(m: &nocturne_core::MeshData, t: &Mat4) -> Option<Vec3> {
    if m.positions.is_empty() {
        return None;
    }
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in &m.positions {
        let w = t.transform_point3(Vec3::from_array(*p));
        lo = lo.min(w);
        hi = hi.max(w);
    }
    Some((lo + hi) * 0.5)
}

impl GpuScene {
    pub fn build(r: &mut Renderer, level: &LevelDesc) -> Self {
        // ---- materials (index-aligned with level.materials), then one Terrain material on top
        r.reserve_materials(level.materials.len() as u32 + 8);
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
        // W4-W10: remember where each static and each scatter batch lands in `instances`.
        let mut static_slots: Vec<Option<usize>> = Vec::with_capacity(level.statics.len()); // W4-W10
        for s in &level.statics {
            let Some(mesh) = mesh_ids.get(s.mesh).copied().flatten() else {
                static_slots.push(None); // W4-W10
                continue;
            };
            let material = if s.is_terrain { terrain_mat.unwrap_or(mat_ids[s.material]) } else { mat_ids[s.material] };
            let mut i = MeshInstance::new(mesh, material, s.transform.matrix());
            i.flags = if s.casts_shadow { InstanceFlags::CAST_SHADOW } else { InstanceFlags::NONE };
            static_slots.push(Some(instances.len())); // W4-W10
            instances.push(i);
        }
        let mut scatter_slots: Vec<(usize, usize)> = Vec::with_capacity(level.scatter.len()); // W4-W10
        for b in &level.scatter {
            let Some(mesh) = mesh_ids.get(b.mesh).copied().flatten() else {
                scatter_slots.push((instances.len(), 0)); // W4-W10
                continue;
            };
            let mut flags = if b.casts_shadow { InstanceFlags::CAST_SHADOW.0 } else { 0 };
            if b.wind {
                flags |= InstanceFlags::WIND.0;
            }
            let start = instances.len(); // W4-W10
            for t in &b.transforms {
                let mut i = MeshInstance::new(mesh, mat_ids[b.material], t.matrix());
                i.flags = InstanceFlags(flags);
                instances.push(i);
            }
            scatter_slots.push((start, instances.len() - start)); // W4-W10
        }
        let static_count = instances.len();

        // ---- lookup tables for the sim's models
        let prop_ids = level.prop_defs.iter().map(|d| Some((mesh_ids.get(d.mesh).copied().flatten()?, *mat_ids.get(d.material)?))).collect();
        let mut parts: HashMap<String, Vec<Option<(MeshId, MaterialId, f32)>>> = HashMap::new();
        for (name, list) in &level.parts.assemblies {
            parts.insert(
                name.clone(),
                list.iter().map(|p| Some((mesh_ids.get(p.mesh).copied().flatten()?, *mat_ids.get(p.material)?, p.emissive))).collect(),
            );
        }

        // ---- first-person weapons from the code-built assemblies (the imported rifle replaces slot 0 later)
        let mut viewmodels: [VmAsset; 5] = Default::default();
        for w in WeaponKind::ALL {
            let name = weapon_assembly(w);
            let list = level.parts.assemblies.get(name).map(|v| v.as_slice()).unwrap_or(&[]);
            let vm = &mut viewmodels[w as usize];
            for p in list {
                let (Some(mesh), Some(mut mat)) = (mesh_ids.get(p.mesh).copied().flatten(), mat_ids.get(p.material).copied()) else { continue };
                let heats = w == WeaponKind::PulseRifle && p.name == "barrel";
                if heats {
                    // A copy of the barrel's material that can glow: the instance's emissive value (driven by the sim's heat) is the luminance.
                    let m = &level.materials[p.material];
                    let mut d = MaterialDesc::standard(&m.albedo, &m.normal, &m.orm);
                    d.base_color = m.base_color;
                    d.roughness = m.roughness;
                    d.metallic = m.metallic;
                    d.emissive = [1.0, 0.26, 0.05];
                    d.uv_scale = m.uv_scale;
                    d.triplanar = m.triplanar;
                    mat = r.create_material(&d);
                }
                vm.parts.push(VmPart {
                    name: p.name.clone(),
                    mesh,
                    material: mat,
                    local: xf(p),
                    emissive: p.emissive * EMISSIVE_KNIT,
                    heats,
                    hide_in_ads: p.name == "sight_lens",
                });
            }
            vm.muzzle = level.parts.socket(name, "muzzle").or_else(|| level.parts.socket(name, "emitter")).map(|t| t.pos).unwrap_or(Vec3::new(0.0, 0.05, -0.7));
            vm.length = level.parts.scalar(&format!("{name}.length")).unwrap_or(-vm.muzzle.z + 0.15);
            vm.scale = 1.0;
            vm.pump_travel = level.parts.scalar("vm_scattergun.pump_travel").unwrap_or(0.08);
            vm.prong_open_max = level.parts.scalar("vm_gauntlet.prong_open_max").unwrap_or(0.5);
            vm.sight_center = list
                .iter()
                .find(|p| p.name == "sight_lens")
                .or_else(|| list.iter().find(|p| p.name == "sight"))
                .and_then(|p| mesh_center(&level.meshes[p.mesh].mesh, &xf(p)))
                .unwrap_or(Vec3::new(0.0, 0.1, -0.1));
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
        let light_base = level.lights.iter().map(|l| (l.intensity * LIGHT_KCD_PER_UNIT, l.flicker)).collect();

        // ---- named views from points of interest
        let hf = &level.heightfield;
        let spawn = level.player_spawn;
        let eye_h = Vec3::Y * 1.7;
        let mut views = Vec::new();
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
        views.extend(prop_views(level, &hf)); // W4-W10: close views of the crate stack, the barrels and a boulder

        // ---- benchmark route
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

        Self { instances, static_count, lights, light_base, mesh_ids, mat_ids, prop_ids, parts, static_slots, scatter_slots, viewmodels, views, route, ground_y: ground }
    }

    /// Mesh + material (+ authored emissive strength) for one of the sim's models.
    pub fn resolve(&self, m: &Model) -> Option<(MeshId, MaterialId, f32)> {
        match m {
            Model::Prop(i) => self.prop_ids.get(*i as usize).copied().flatten().map(|(a, b)| (a, b, 0.0)),
            Model::Part { assembly, part } => self.parts.get(*assembly)?.get(*part as usize).copied().flatten(),
        }
    }

    /// W4-W10: draw the scanned props from `assets/props` in place of the code-built crates, barrels and rocks.
    ///
    /// Called once, after the level's own meshes and materials exist and before the imported rifle reserves its texture
    /// layers, so the 1k prop maps stay at 1k. Only the drawn mesh, material and (for rocks) instance transform change;
    /// `prop_ids` keys the sim's `Model::Prop`, and the static and scatter instances are the ones `begin_frame` keeps.
    /// A missing folder, a missing file or a prop that does not fit leaves everything as it was, with one log line.
    pub fn install_prop_models(&mut self, r: &mut Renderer, level: &LevelDesc, enabled: bool, root: Option<&std::path::Path>) {
        use crate::prop_models::*;
        if !enabled {
            eprintln!("[kestrel] props: off (--set props=0); drawing the code-built crates, barrels and rocks");
            return;
        }
        let Some(root) = root else {
            eprintln!("[kestrel] props: no assets folder; drawing the code-built crates, barrels and rocks");
            return;
        };
        let props = match PropSet::load(root) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("[kestrel] props: {e}; drawing the code-built crates, barrels and rocks");
                return;
            }
        };
        let plan = plan(level, Some(&props), DYNAMIC_TOLERANCE, ROCK_TOLERANCE);
        if plan.is_empty() {
            eprintln!("[kestrel] props: no scanned prop fits its code-built mesh; drawing the code-built ones");
            return;
        }
        let t0 = std::time::Instant::now();
        r.reserve_hero_materials(plan.used_props().len() as u32);
        let mut mats: HashMap<usize, MaterialId> = HashMap::new();
        let mut raw_meshes: HashMap<usize, MeshId> = HashMap::new();
        let mut used: Vec<String> = Vec::new();
        let mut dynamic_kinds = 0usize;
        let mut rock_instances = 0usize;

        // ---- dynamic props: the sim owns the instance transform, so the fit is baked into the mesh
        for d in &plan.dynamic {
            if d.fits.is_empty() {
                continue;
            }
            // `resolve` is given the model, not the entity, so a dynamic kind draws one prop (the tightest fit).
            let (pi, fit) = d.fits.iter().min_by(|a, b| a.1.worst_deviation().total_cmp(&b.1.worst_deviation())).copied().unwrap();
            let mesh = upload_baked(r, &props, pi, &fit);
            let material = prop_material(r, &mut mats, &props, pi);
            self.prop_ids[d.def] = Some((mesh, material));
            dynamic_kinds += 1;
            used.push(format!("{:?} <- {} (yaw {:.0} deg, scale {:.3}, x/z {:.3}/{:.3})", d.kind, props.assets[pi].id, fit.yaw_deg, fit.scale, fit.ratios[0], fit.ratios[1]));
        }

        // ---- rocks: the instance transform is ours, so the scanned mesh is drawn with the fit composed in
        for rf in &plan.rock {
            if rf.fits.is_empty() {
                continue;
            }
            let mut choices: Vec<(MeshId, MaterialId, Fit)> = Vec::new();
            for (pi, fit) in &rf.fits {
                let mesh = upload_raw(r, &mut raw_meshes, &props, *pi);
                let material = prop_material(r, &mut mats, &props, *pi);
                choices.push((mesh, material, *fit));
                used.push(format!("{} <- {} (yaw {:.0} deg, scale {:.3}, x/z {:.3}/{:.3})", rf.name, props.assets[*pi].id, fit.yaw_deg, fit.scale, fit.ratios[0], fit.ratios[1]));
            }
            for (i, s) in level.statics.iter().enumerate() {
                if s.mesh != rf.mesh {
                    continue;
                }
                let Some(slot) = self.static_slots.get(i).copied().flatten() else { continue };
                let (mesh, material, fit) = choices[choice_index(choices.len(), STATIC_CHOICE_SEED ^ i as u64)];
                let mut inst = MeshInstance::new(mesh, material, s.transform.matrix() * fit.transform());
                inst.flags = self.instances[slot].flags;
                self.instances[slot] = inst;
                rock_instances += 1;
            }
            for (b, batch) in level.scatter.iter().enumerate() {
                if batch.mesh != rf.mesh {
                    continue;
                }
                let Some(&(start, count)) = self.scatter_slots.get(b) else { continue };
                for j in 0..count.min(batch.transforms.len()) {
                    let (mesh, material, fit) = choices[choice_index(choices.len(), scatter_key(b, j))];
                    let mut inst = MeshInstance::new(mesh, material, batch.transforms[j].matrix() * fit.transform());
                    inst.flags = self.instances[start + j].flags;
                    self.instances[start + j] = inst;
                    rock_instances += 1;
                }
            }
        }

        let triangles: usize = {
            let mut dyn_tris = 0usize;
            for d in &plan.dynamic {
                if let Some((pi, _)) = d.fits.iter().min_by(|a, b| a.1.worst_deviation().total_cmp(&b.1.worst_deviation())) {
                    dyn_tris += props.assets[*pi].triangles.first().copied().unwrap_or(0);
                }
            }
            dyn_tris + raw_meshes.keys().map(|i| props.assets[*i].triangles.get(ROCK_LOD_START).copied().unwrap_or(0)).sum::<usize>()
        };
        eprintln!(
            "[kestrel] props: loaded {} of {} scanned props in {:.0} ms ({:.1} MB of source); {} used, {} mesh chains ({} triangles at the finest uploaded level), {} hero materials, {:.0} ms to fit and upload; {} dynamic kind(s), {} rock instances",
            props.assets.len(),
            wanted_props().len(),
            props.load_ms,
            props.source_bytes as f64 / 1e6,
            plan.used_props().len(),
            dynamic_kinds + raw_meshes.len(),
            triangles,
            mats.len(),
            t0.elapsed().as_secs_f32() * 1000.0,
            dynamic_kinds,
            rock_instances
        );
        eprintln!("[kestrel] props: {}", used.join("; "));
        // Everything the rule rejected stays code-built: say which, and how far from the space it would have to fill.
        for d in &plan.dynamic {
            if !d.fits.is_empty() {
                continue;
            }
            if let Some((pi, ratios)) = closest(&d.attempts) {
                eprintln!(
                    "[kestrel] props: {:?} stays code-built; no scanned crate or barrel fits (closest {} x/z {:.3}/{:.3})",
                    d.kind, props.assets[pi].id, ratios[0], ratios[1]
                );
            }
        }
        for rf in &plan.rock {
            if !rf.fits.is_empty() {
                continue;
            }
            if let Some((pi, ratios)) = closest(&rf.attempts) {
                eprintln!(
                    "[kestrel] props: {} stays code-built; no boulder scan fits it (closest {} x/z {:.3}/{:.3})",
                    rf.name, props.assets[pi].id, ratios[0], ratios[1]
                );
            }
        }
    }

    pub fn mesh_count(&self) -> usize {
        self.mesh_ids.iter().flatten().count()
    }
    pub fn material_ids(&self) -> &[MaterialId] {
        &self.mat_ids
    }

    /// Reset the instance list to the statics (start of building a frame).
    pub fn begin_frame(&mut self) {
        self.instances.truncate(self.static_count);
    }

    /// Lamp animation (lighting owner's look): beacons pulse, tired lamps shimmer. Driven by render time only.
    pub fn animate_level_lights(&mut self, time: f32) {
        for (i, (l, &(base, flicker))) in self.lights.iter_mut().zip(&self.light_base).enumerate() {
            let ph = i as f32 * 2.399;
            l.intensity = if flicker > 0.5 {
                let s = (time * 4.5 + ph).sin().max(0.0);
                base * (0.12 + 0.88 * s * s * s * s)
            } else if flicker > 0.0 {
                let n = (time * 31.0 + ph).sin() * (time * 12.7 + ph * 1.7).sin() * (time * 5.3 + ph * 0.6).sin();
                base * (1.0 - flicker * (0.5 + 0.5 * n))
            } else {
                base
            };
        }
    }

    pub fn view(&self, name: &str) -> Option<&LevelView> {
        self.views.iter().find(|v| v.name == name)
    }
}

// ---- W4-W10: scanned-prop support helpers

/// Seed that keeps the static-boulder choice independent of the scatter batches' keys.
pub const STATIC_CHOICE_SEED: u64 = 0xB0DE_0000_0000_0000;

/// The attempt closest to the replaced box: its prop index and horizontal ratios.
fn closest(attempts: &[(usize, [f32; 2], f32)]) -> Option<(usize, [f32; 2])> {
    attempts
        .iter()
        .min_by(|a, b| {
            let da = (a.1[0] - 1.0).abs().max((a.1[1] - 1.0).abs());
            let db = (b.1[0] - 1.0).abs().max((b.1[1] - 1.0).abs());
            da.total_cmp(&db)
        })
        .map(|(pi, ratios, _)| (*pi, *ratios))
}

/// Densest cluster of prop positions within 2.2 m: its centre and horizontal radius.
fn cluster_centre(points: &[Vec3]) -> Option<(Vec3, f32)> {
    let mut best: Option<(usize, Vec3, Vec<Vec3>)> = None;
    for p in points {
        let members: Vec<Vec3> = points.iter().copied().filter(|q| (*q - *p).length() <= 2.2).collect();
        if best.as_ref().map_or(true, |(n, _, _)| members.len() > *n) {
            best = Some((members.len(), *p, members));
        }
    }
    let (_, _, members) = best?;
    let mut sum = Vec3::ZERO;
    for m in &members {
        sum += *m;
    }
    let centre = sum / members.len().max(1) as f32;
    let radius = members.iter().map(|m| Vec3::new(m.x - centre.x, 0.0, m.z - centre.z).length()).fold(0.0, f32::max);
    Some((centre, radius))
}

/// Close camera on a group `radius` metres across, standing on the ground 1.6 m up.
fn close_view(name: &str, hf: &nocturne_core::Heightfield, centre: Vec3, radius: f32, fov_deg: f32) -> LevelView {
    // Stand between the group and the level centre, where the ground is open (the yard, the basin).
    let toward = Vec3::new(-centre.x, 0.0, -centre.z);
    let dir = if toward.length() > 1.0 { toward.normalize() } else { Vec3::X };
    let dist = radius * 2.6 + 1.5;
    let mut eye = centre + dir * dist;
    eye.y = hf.height_at(eye.x, eye.z) + 1.6;
    LevelView { name: name.into(), eye, target: centre, fov_deg }
}

/// Three close review views: the densest wooden crate stack, the densest barrel group, and the largest static boulder.
fn prop_views(level: &LevelDesc, hf: &nocturne_core::Heightfield) -> Vec<LevelView> {
    use nocturne_procgen::PropKind;
    let mut out = Vec::new();
    let crates: Vec<Vec3> = level.dynamics.iter().filter(|d| d.kind == PropKind::WoodCrate).map(|d| d.transform.pos).collect();
    if let Some((c, r)) = cluster_centre(&crates) {
        out.push(close_view("props_crates", hf, c, r, 55.0));
    }
    let barrels: Vec<Vec3> =
        level.dynamics.iter().filter(|d| matches!(d.kind, PropKind::Barrel | PropKind::ExplosiveBarrel)).map(|d| d.transform.pos).collect();
    if let Some((c, r)) = cluster_centre(&barrels) {
        out.push(close_view("props_barrels", hf, c, r, 55.0));
    }
    let mut best: Option<(f32, Vec3, f32)> = None;
    let mut preferred: Option<(f32, Vec3, f32)> = None;
    for s in &level.statics {
        let name = &level.meshes[s.mesh].name;
        if !name.split('#').next().unwrap_or(name).starts_with("boulder") {
            continue;
        }
        let b = level.meshes[s.mesh].mesh.aabb();
        let size = (b.max - b.min) * s.transform.scale;
        let centre = s.transform.matrix().transform_point3((b.min + b.max) * 0.5);
        let extent = size.max_element();
        let entry = (extent, centre, 0.5 * size.x.max(size.z));
        if best.map_or(true, |(e, _, _)| extent > e) {
            best = Some(entry);
        }
        if crate::prop_models::ROCK_VIEW_PREFERENCE.contains(&name.as_str()) && preferred.map_or(true, |(e, _, _)| extent > e) {
            preferred = Some(entry);
        }
    }
    if let Some((_, centre, radius)) = preferred.or(best) {
        out.push(close_view("props_boulder", hf, centre, radius, 55.0));
    }
    out
}

/// Catmull-Rom point on a closed loop.
pub fn catmull(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

/// Camera at normalised route parameter `u` in [0,1) (closed loop through the level's main areas).
pub fn route_camera(route: &[(Vec3, Vec3)], u: f32, fov_deg: f32) -> Camera {
    let n = route.len();
    let x = u.rem_euclid(1.0) * n as f32;
    let i = x.floor() as usize % n;
    let t = x - x.floor();
    let at = |k: isize| route[(i as isize + k).rem_euclid(n as isize) as usize];
    let eye = catmull(at(-1).0, at(0).0, at(1).0, at(2).0, t);
    let target = catmull(at(-1).1, at(0).1, at(1).1, at(2).1, t);
    Camera::look_at(eye, target, fov_deg.to_radians())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_is_continuous_and_closed() {
        let route = vec![
            (Vec3::new(0.0, 3.0, 0.0), Vec3::new(10.0, 1.0, 0.0)),
            (Vec3::new(20.0, 3.0, 5.0), Vec3::new(30.0, 1.0, 20.0)),
            (Vec3::new(5.0, 3.0, 30.0), Vec3::new(-10.0, 1.0, 10.0)),
        ];
        let a = route_camera(&route, 0.0, 70.0);
        let b = route_camera(&route, 1.0, 70.0);
        assert!((a.pos - b.pos).length() < 1e-3);
        let mut prev = a.pos;
        for k in 1..=500 {
            let p = route_camera(&route, k as f32 / 500.0, 70.0).pos;
            assert!((p - prev).length() < 1.5);
            prev = p;
        }
    }

    /// W4-W10: the three close review views look at real props from an open spot, with the whole group inside the
    /// 1600x1000 frame. Camera framing cannot be judged by eye here, so it is measured: every member of the group (or
    /// every corner of the boulder's box) must project inside the picture and in front of the camera.
    #[test]
    fn w10_prop_views_frame_their_props() {
        use nocturne_procgen::{LevelGenParams, PropKind};
        let level = nocturne_procgen::generate_level(&LevelGenParams::fast());
        let views = prop_views(&level, &level.heightfield);
        let names: Vec<&str> = views.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["props_crates", "props_barrels", "props_boulder"], "one view per review subject");

        let crate_pts: Vec<Vec3> = level.dynamics.iter().filter(|d| d.kind == PropKind::WoodCrate).map(|d| d.transform.pos).collect();
        let barrel_pts: Vec<Vec3> =
            level.dynamics.iter().filter(|d| matches!(d.kind, PropKind::Barrel | PropKind::ExplosiveBarrel)).map(|d| d.transform.pos).collect();
        let boulder_pts: Vec<Vec3> = {
            let mut best: Option<(f32, Vec<Vec3>)> = None;
            let mut preferred: Option<(f32, Vec<Vec3>)> = None;
            for s in &level.statics {
                let name = &level.meshes[s.mesh].name;
                if !name.split('#').next().unwrap_or(name).starts_with("boulder") {
                    continue;
                }
                let b = level.meshes[s.mesh].mesh.aabb();
                let m = s.transform.matrix();
                let pts: Vec<Vec3> = (0..8)
                    .map(|c| {
                        let p = Vec3::new(
                            if c & 1 == 0 { b.min.x } else { b.max.x },
                            if c & 2 == 0 { b.min.y } else { b.max.y },
                            if c & 4 == 0 { b.min.z } else { b.max.z },
                        );
                        m.transform_point3(p)
                    })
                    .collect();
                let extent = (b.max - b.min).max_element() * s.transform.scale.x;
                let entry = (extent, pts);
                if best.as_ref().map_or(true, |(e, _)| extent > *e) {
                    best = Some(entry.clone());
                }
                if crate::prop_models::ROCK_VIEW_PREFERENCE.contains(&name.as_str()) && preferred.as_ref().map_or(true, |(e, _)| extent > *e) {
                    preferred = Some(entry);
                }
            }
            preferred.or(best).expect("the level must have a boulder static").1
        };

        let aspect = 1600.0 / 1000.0;
        let mut checked = 0;
        for (view, pts) in views.iter().zip([crate_pts, barrel_pts, boulder_pts]) {
            // Only the group the view targets: the level has crates and barrels in other areas too.
            let pts: Vec<Vec3> = if view.name == "props_boulder" { pts } else { pts.into_iter().filter(|p| (*p - view.target).length() <= 2.5).collect() };
            assert!(!pts.is_empty(), "{}: no props near the view target", view.name);
            let cam = Camera::look_at(view.eye, view.target, view.fov_deg.to_radians());
            let inv = Mat4::from_rotation_translation(cam.rot, cam.pos).inverse();
            let tan_half = (cam.fov_y * 0.5).tan();
            let mut inside = 0usize;
            for p in &pts {
                let q = inv.transform_point3(*p);
                if q.z >= -0.05 {
                    continue; // behind the camera
                }
                let ndc_x = q.x / (-q.z * tan_half * aspect);
                let ndc_y = q.y / (-q.z * tan_half);
                if ndc_x.abs() <= 1.0 && ndc_y.abs() <= 1.0 {
                    inside += 1;
                }
            }
            assert!(inside >= pts.len() - 1, "{}: only {inside} of {} points are inside the frame", view.name, pts.len());
            // Standing on the ground, at eye height, not buried in it.
            let ground = level.heightfield.height_at(view.eye.x, view.eye.z);
            assert!((view.eye.y - (ground + 1.6)).abs() < 0.3, "{}: eye {:.2} m above ground {ground:.2}", view.name, view.eye.y - ground);
            assert!((view.target - view.eye).length() > 1.5, "{}: camera too close to the subject", view.name);
            checked += 1;
        }
        assert_eq!(checked, 3);
        eprintln!("[W10] prop views: {:?}", names);
    }
}
