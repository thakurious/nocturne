//! W4-W10: scanned props drawn in place of the code-built crates, barrels and rocks.
//!
//! This is a visual replacement only. The level description, its hash, the collision shapes and the physics keep the
//! code-built meshes' boxes: this module decides which mesh and material the renderer draws for a prop, and nothing
//! else. `assets/props` holds the eleven photo-scanned Poly Haven models converted in W6; the ones used here are loaded
//! once, given detail levels with `nocturne_asset::build_lods`, and substituted where the scanned shape fits the space of
//! the code-built mesh it replaces (`fit_prop`). A prop that does not fit is never stretched: the code-built mesh stays
//! and the rejection is logged and listed in the report.
//!
//! The fitting rule (docs/wave4/W10-props-in-level.md step 2): one uniform scale and a rotation by a multiple of 90
//! degrees about the vertical axis, the base on the same ground contact, the height equal to the replaced mesh's
//! bounding box; then on each horizontal axis the scanned size must be within 15 percent of the replaced size for a
//! dynamic prop and within 30 percent for a rock.

use glam::{Mat4, Quat, Vec3};
use nocturne_asset::{build_lods, load_glb_file, LodSettings};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_procgen::{LevelDesc, PropKind};
use nocturne_render::{ImportedMaterialDesc, MaterialId, MeshId, Renderer};
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

/// Horizontal size tolerance for a dynamic prop (fraction of the replaced mesh's size).
pub const DYNAMIC_TOLERANCE: f32 = 0.15;
/// Horizontal size tolerance for a rock.
pub const ROCK_TOLERANCE: f32 = 0.30;
/// The renderer stores at most four detail levels per mesh.
pub const MAX_LODS: usize = 4;
/// Finest level a scanned boulder is drawn at. The three scans have 65k to 109k triangles at level 0, which costs more
/// per frame than rocks decorating the level may spend; level 1 differs from level 0 by 0.26 to 0.30 percent of the
/// prop's size (W6 report), which cannot be seen at the distances a boulder is viewed from, and it halves the cost.
pub const ROCK_LOD_START: usize = 1;

/// Code-built prop kind -> scanned props that may stand in for it. Where several fit, the tightest-fitting one is drawn
/// (a per-entity choice would need the entity id, which `GpuScene::resolve` is not given; see the module report).
pub const DYNAMIC_TABLE: &[(PropKind, &[&str])] = &[
    (PropKind::WoodCrate, &["wooden_crate_01", "wooden_crate_02"]),
    (PropKind::Barrel, &["barrel_03"]),
    (PropKind::ExplosiveBarrel, &["Barrel_01"]),
];

/// The three desert boulder scans, for the level's rock meshes.
pub const ROCK_PROPS: &[&str] = &["namaqualand_boulder_03", "namaqualand_boulder_05", "namaqualand_boulder_06"];

/// Rock mesh names the boulder scans fit, used only to aim the close review view (`scene::prop_views`) at a rock the
/// replacement actually reaches, so the with-props and without-props pictures show the same boulder. The replacement
/// itself never uses this list: it measures every rock mesh against the scans (`plan`).
pub const ROCK_VIEW_PREFERENCE: &[&str] = &["boulder3", "boulder0"];

/// Every scanned prop this module may load (deduplicated, in table order).
pub fn wanted_props() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for (_, props) in DYNAMIC_TABLE {
        for p in props.iter() {
            if !out.contains(p) {
                out.push(p);
            }
        }
    }
    for p in ROCK_PROPS {
        if !out.contains(p) {
            out.push(p);
        }
    }
    out
}

/// True when a level mesh is one of the code-built rocks the boulder scans stand in for. The level names them
/// `boulder<shape>` (static boulders with colliders) and `rubble<shape>` (the same five shapes scattered as small
/// rocks); both are rocks, `pebble<shape>` is not in this list because pebbles are gravel, not boulders.
pub fn is_rock_mesh_name(name: &str) -> bool {
    let base = name.split('#').next().unwrap_or(name);
    let base = base.rsplit('/').next().unwrap_or(base);
    let lower = base.to_ascii_lowercase();
    lower.starts_with("rock") || lower.starts_with("boulder") || lower.starts_with("rubble")
}

// ---------------------------------------------------------------------------------------------- properties

/// One scanned prop, loaded and levelled, with the maps of its first textured material.
pub struct PropAsset {
    pub id: String,
    pub lods: Vec<MeshData>,
    pub triangles: Vec<usize>,
    /// Bounding box of the full-detail mesh in its own frame.
    pub min: Vec3,
    pub size: Vec3,
    pub albedo: TextureData,
    pub normal: TextureData,
    pub orm: TextureData,
}

/// The scanned props a scene needs, loaded once.
pub struct PropSet {
    pub assets: Vec<PropAsset>,
    pub load_ms: f32,
    pub source_bytes: usize,
}

fn flat_normal() -> TextureData {
    TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255])
}

fn flat_orm() -> TextureData {
    TextureData::solid(8, 8, TextureKind::Linear, [255, 255, 255, 128])
}

impl PropSet {
    /// Load every prop this module can use from `<root>/props/<id>/<id>.glb`. Fails with one readable sentence when the
    /// folder or a file is missing, so the caller can fall back to the code-built meshes.
    pub fn load(root: &Path) -> Result<PropSet, String> {
        let t0 = Instant::now();
        let mut assets = Vec::new();
        let mut source_bytes = 0usize;
        for id in wanted_props() {
            let path = root.join("props").join(id).join(format!("{id}.glb"));
            if !path.is_file() {
                return Err(format!("missing {}", path.display()));
            }
            source_bytes += std::fs::metadata(&path).map(|m| m.len() as usize).unwrap_or(0);
            assets.push(load_one(&path, id)?);
        }
        Ok(PropSet { assets, load_ms: t0.elapsed().as_secs_f32() * 1000.0, source_bytes })
    }

    pub fn get(&self, id: &str) -> Option<(usize, &PropAsset)> {
        self.assets.iter().enumerate().find(|(_, a)| a.id == id)
    }
}

fn load_one(path: &Path, id: &str) -> Result<PropAsset, String> {
    let mut model = load_glb_file(path).map_err(|e| format!("{}: {e:?}", path.display()))?;
    if model.parts.is_empty() {
        return Err(format!("{id}: no parts"));
    }
    // One mesh for the whole prop: the converter points every material of a model at the same three maps, and keeping
    // the node transforms is what puts the scans in metres, +Y up.
    let mut mesh = MeshData::default();
    for part in &model.parts {
        mesh.append(&part.mesh, &part.local.matrix());
    }
    if !mesh.is_consistent() || mesh.triangle_count() == 0 {
        return Err(format!("{id}: merged mesh is not drawable"));
    }
    mesh.fill_missing();
    let b = mesh.aabb();
    let (albedo, normal, orm) = pick_maps(&mut model, id)?;
    let levels = build_lods(&mesh, &LodSettings::default());
    // Keep the whole chain (build_lods gives up to five levels): the renderer stores four, and the rock window drops
    // the finest level while keeping the coarsest one, which is what distant rocks are drawn at.
    let lods: Vec<MeshData> = levels.into_iter().map(|l| l.mesh).collect();
    let triangles = lods.iter().map(|m| m.triangle_count()).collect();
    Ok(PropAsset { id: id.to_string(), lods, triangles, min: b.min, size: b.max - b.min, albedo, normal, orm })
}

/// Take the maps of the first material that has an albedo map; flat maps stand in for a missing normal or ORM.
fn pick_maps(model: &mut nocturne_asset::ImportedModel, id: &str) -> Result<(TextureData, TextureData, TextureData), String> {
    for mat in model.materials.iter_mut() {
        if mat.albedo.is_some() {
            let albedo = mat.albedo.take().unwrap();
            let normal = mat.normal.take().unwrap_or_else(flat_normal);
            let orm = mat.orm.take().unwrap_or_else(flat_orm);
            return Ok((albedo, normal, orm));
        }
    }
    Err(format!("{id}: no material with an albedo map"))
}

// ---------------------------------------------------------------------------------------------- fitting

/// One accepted replacement transform, in the replaced mesh's own frame: `transform()` maps a prop vertex into the
/// frame the code-built mesh lives in, so the prop occupies the same box.
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub quat: Quat,
    pub yaw_deg: f32,
    pub scale: f32,
    pub offset: Vec3,
    /// Scanned horizontal size divided by the replaced mesh's size, after the rotation and the scale.
    pub ratios: [f32; 2],
}

impl Fit {
    pub fn transform(&self) -> Mat4 {
        Mat4::from_translation(self.offset) * Mat4::from_quat(self.quat) * Mat4::from_scale(Vec3::splat(self.scale))
    }
    /// Worst horizontal deviation from the replaced size, 0 = identical.
    pub fn worst_deviation(&self) -> f32 {
        (self.ratios[0] - 1.0).abs().max((self.ratios[1] - 1.0).abs())
    }
}

/// The best of the four 90-degree rotations, whether or not it is inside the tolerance.
#[derive(Clone, Copy, Debug)]
pub struct FitAttempt {
    pub fit: Option<Fit>,
    pub ratios: [f32; 2],
    pub yaw_deg: f32,
}

/// Fit `prop` (its bounding box in its own frame) into the box of the mesh it replaces. The height decides the
/// uniform scale; each of the four 90-degree yaw rotations is tried and the one with the smallest horizontal
/// deviation wins. Accepted only when that deviation is inside `tol` on both horizontal axes.
pub fn fit_prop(prop_min: Vec3, prop_size: Vec3, replaced_min: Vec3, replaced_size: Vec3, tol: f32) -> FitAttempt {
    if prop_size.y <= 1e-5 || replaced_size.y <= 1e-5 || replaced_size.x <= 1e-5 || replaced_size.z <= 1e-5 {
        return FitAttempt { fit: None, ratios: [f32::INFINITY; 2], yaw_deg: 0.0 };
    }
    let scale = replaced_size.y / prop_size.y;
    let mut best: Option<(f32, u32, [f32; 2])> = None;
    for k in 0..4u32 {
        let (px, pz) = if k % 2 == 0 { (prop_size.x, prop_size.z) } else { (prop_size.z, prop_size.x) };
        let ratios = [scale * px / replaced_size.x, scale * pz / replaced_size.z];
        let dev = (ratios[0] - 1.0).abs().max((ratios[1] - 1.0).abs());
        if best.map_or(true, |b| dev < b.0) {
            best = Some((dev, k, ratios));
        }
    }
    let (dev, k, ratios) = best.unwrap_or((f32::INFINITY, 0, [1.0; 2]));
    let yaw_deg = k as f32 * 90.0;
    if !(dev <= tol) {
        return FitAttempt { fit: None, ratios, yaw_deg };
    }
    let quat = Quat::from_rotation_y(k as f32 * std::f32::consts::FRAC_PI_2);
    // Put the prop's box centre on the replaced box's centre: same base and same height, since the height matches.
    let prop_centre = prop_min + prop_size * 0.5;
    let replaced_centre = replaced_min + replaced_size * 0.5;
    let offset = replaced_centre - quat * (prop_centre * scale);
    FitAttempt { fit: Some(Fit { quat, yaw_deg, scale, offset, ratios }), ratios, yaw_deg }
}

// ---------------------------------------------------------------------------------------------- choice

/// Stable per-instance choice between `n` alternatives: the same key always gives the same index, and the splitmix64
/// finaliser spreads consecutive keys over the alternatives. Used for rocks (hash of the batch and instance index).
pub fn choice_index(n: usize, key: u64) -> usize {
    if n <= 1 {
        return 0;
    }
    let mut z = key.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z % n as u64) as usize
}

/// Key for one instance of a scatter batch: the batch index in the high half, the instance index in the low half.
pub fn scatter_key(batch: usize, instance: usize) -> u64 {
    ((batch as u64) << 32) ^ instance as u64
}

// ---------------------------------------------------------------------------------------------- plan

/// A mapped dynamic prop kind and the scanned props that fit it.
#[derive(Clone, Debug)]
pub struct DynamicFit {
    pub def: usize,
    pub kind: PropKind,
    pub fits: Vec<(usize, Fit)>,
    /// Every candidate tried, whether it fit or not: (prop index, ratios, yaw degrees).
    pub attempts: Vec<(usize, [f32; 2], f32)>,
}

/// A code-built rock mesh and the scanned props that fit it.
#[derive(Clone, Debug)]
pub struct RockFit {
    pub mesh: usize,
    pub name: String,
    pub fits: Vec<(usize, Fit)>,
    pub attempts: Vec<(usize, [f32; 2], f32)>,
}

/// What will be drawn in place of what. `props` is `None` when the scanned props are unavailable: the plan is then
/// empty and every code-built mesh is kept.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub dynamic: Vec<DynamicFit>,
    pub rock: Vec<RockFit>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.dynamic.iter().all(|d| d.fits.is_empty()) && self.rock.iter().all(|r| r.fits.is_empty())
    }
    pub fn used_props(&self) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        for d in &self.dynamic {
            for (p, _) in &d.fits {
                if !out.contains(p) {
                    out.push(*p);
                }
            }
        }
        for r in &self.rock {
            for (p, _) in &r.fits {
                if !out.contains(p) {
                    out.push(*p);
                }
            }
        }
        out.sort_unstable();
        out
    }
}

/// Decide every replacement from the level's mesh boxes and the scanned props' boxes. Pure CPU: no GPU, no assets if
/// `props` is None.
pub fn plan(level: &LevelDesc, props: Option<&PropSet>, dynamic_tol: f32, rock_tol: f32) -> Plan {
    let mut out = Plan::default();
    let Some(props) = props else { return out };
    for (kind, ids) in DYNAMIC_TABLE {
        let Some((def, d)) = level.prop_defs.iter().enumerate().find(|(_, d)| d.kind == *kind) else { continue };
        let b = level.meshes[d.mesh].mesh.aabb();
        let mut fits = Vec::new();
        let mut attempts = Vec::new();
        for id in ids.iter() {
            let Some((pi, asset)) = props.get(id) else { continue };
            let a = fit_prop(asset.min, asset.size, b.min, b.max - b.min, dynamic_tol);
            attempts.push((pi, a.ratios, a.yaw_deg));
            if let Some(fit) = a.fit {
                fits.push((pi, fit));
            }
        }
        out.dynamic.push(DynamicFit { def, kind: *kind, fits, attempts });
    }
    for (mesh, m) in level.meshes.iter().enumerate() {
        if m.name.contains("#lod") || m.mesh.indices.is_empty() || !is_rock_mesh_name(&m.name) {
            continue;
        }
        let b = m.mesh.aabb();
        let mut fits = Vec::new();
        let mut attempts = Vec::new();
        for id in ROCK_PROPS {
            let Some((pi, asset)) = props.get(id) else { continue };
            let a = fit_prop(asset.min, asset.size, b.min, b.max - b.min, rock_tol);
            attempts.push((pi, a.ratios, a.yaw_deg));
            if let Some(fit) = a.fit {
                fits.push((pi, fit));
            }
        }
        out.rock.push(RockFit { mesh, name: m.name.clone(), fits, attempts });
    }
    out
}

// ---------------------------------------------------------------------------------------------- GPU side

/// Create (once) the imported material of one scanned prop.
pub fn prop_material(r: &mut Renderer, caps: &mut HashMap<usize, MaterialId>, props: &PropSet, index: usize) -> MaterialId {
    if let Some(m) = caps.get(&index) {
        return *m;
    }
    let p = &props.assets[index];
    let mut d = ImportedMaterialDesc::factors([1.0, 1.0, 1.0, 1.0], 1.0, 1.0);
    d.albedo = Some(&p.albedo);
    d.normal = Some(&p.normal);
    d.orm = Some(&p.orm);
    let m = r.create_imported_material(&d);
    caps.insert(index, m);
    m
}

/// Upload one scanned prop's detail levels unchanged: used where the instance transform is ours to change (rocks).
pub fn upload_raw(r: &mut Renderer, meshes: &mut HashMap<usize, MeshId>, props: &PropSet, index: usize) -> MeshId {
    if let Some(m) = meshes.get(&index) {
        return *m;
    }
    let lods: Vec<&MeshData> = props.assets[index].lods.iter().skip(ROCK_LOD_START).take(MAX_LODS).collect();
    let m = r.upload_mesh_lods(&lods);
    meshes.insert(index, m);
    m
}

/// Upload one scanned prop with a fit baked into its vertices: used for dynamic props, whose instance transform comes
/// from the simulation and must not change.
pub fn upload_baked(r: &mut Renderer, props: &PropSet, index: usize, fit: &Fit) -> MeshId {
    let m = fit.transform();
    let baked: Vec<MeshData> = props.assets[index]
        .lods
        .iter()
        .map(|lod| {
            let mut out = MeshData::default();
            out.append(lod, &m);
            out
        })
        .collect();
    let refs: Vec<&MeshData> = baked.iter().collect();
    r.upload_mesh_lods(&refs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn workspace_assets() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets")
    }

    fn fast_level() -> LevelDesc {
        nocturne_procgen::generate_level(&nocturne_procgen::LevelGenParams::fast())
    }

    /// A1: every mapping in use passes the fit check; the measured ratios are printed. The table of every candidate is
    /// printed too, so a rejected prop can be checked by eye in the report.
    #[test]
    fn a1_every_used_mapping_fits_and_ratios_are_printed() {
        let level = fast_level();
        let props = PropSet::load(&workspace_assets()).expect("load assets/props");
        let p = plan(&level, Some(&props), DYNAMIC_TOLERANCE, ROCK_TOLERANCE);
        eprintln!("[A1] scanned props loaded: {} in {:.0} ms", props.assets.len(), props.load_ms);
        for d in &p.dynamic {
            for (pi, ratios, yaw) in &d.attempts {
                let fit = d.fits.iter().find(|(i, _)| i == pi).map(|(_, f)| f.worst_deviation());
                eprintln!(
                    "[A1] {:?} <- {} yaw {yaw:.0} deg: x {:.3} z {:.3} (dev {:.3}) {}",
                    d.kind,
                    props.assets[*pi].id,
                    ratios[0],
                    ratios[1],
                    fit.unwrap_or((ratios[0] - 1.0).abs().max((ratios[1] - 1.0).abs())),
                    if fit.is_some() { "USED".to_string() } else { format!("not used (limit {DYNAMIC_TOLERANCE})") }
                );
            }
        }
        for r in &p.rock {
            for (pi, ratios, yaw) in &r.attempts {
                let fit = r.fits.iter().find(|(i, _)| i == pi).map(|(_, f)| f.worst_deviation());
                eprintln!(
                    "[A1] {} <- {} yaw {yaw:.0} deg: x {:.3} z {:.3} (dev {:.3}) {}",
                    r.name,
                    props.assets[*pi].id,
                    ratios[0],
                    ratios[1],
                    fit.unwrap_or((ratios[0] - 1.0).abs().max((ratios[1] - 1.0).abs())),
                    if fit.is_some() { "USED".to_string() } else { format!("not used (limit {ROCK_TOLERANCE})") }
                );
            }
        }
        assert!(!p.dynamic.is_empty() && !p.rock.is_empty(), "the level must offer mapped kinds and rock meshes");
        assert!(!p.is_empty(), "at least one scanned prop must be used, or nothing was proven");
        // The close review view aims at one of these shapes, so each must really be reached by a scan.
        for want in ROCK_VIEW_PREFERENCE {
            let row = p.rock.iter().find(|r| r.name == *want).unwrap_or_else(|| panic!("rock view preference '{want}' is not a level rock mesh"));
            assert!(!row.fits.is_empty(), "rock view preference '{want}' has no fitting scan");
        }
        for d in &p.dynamic {
            for (pi, f) in &d.fits {
                assert!(f.worst_deviation() <= DYNAMIC_TOLERANCE + 1e-6, "{:?} <- {}: dev {:.4} over the {DYNAMIC_TOLERANCE} limit", d.kind, props.assets[*pi].id, f.worst_deviation());
            }
        }
        for r in &p.rock {
            for (pi, f) in &r.fits {
                assert!(f.worst_deviation() <= ROCK_TOLERANCE + 1e-6, "{} <- {}: dev {:.4} over the {ROCK_TOLERANCE} limit", r.name, props.assets[*pi].id, f.worst_deviation());
            }
        }
        // Every accepted fit puts the prop's box centre on the replaced box centre, and therefore BOTH the base and the
        // top of the prop on the replaced base and top (the height is matched by construction).
        for d in &p.dynamic {
            let m = &level.meshes[level.prop_defs[d.def].mesh].mesh;
            let b = m.aabb();
            for (pi, f) in &d.fits {
                let asset = &props.assets[*pi];
                let t = f.transform();
                let centre = t.transform_point3(asset.min + asset.size * 0.5);
                let want = (b.min + b.max) * 0.5;
                assert!((centre - want).length() < 1e-4, "{:?}: centre offset {:.5} m", d.kind, (centre - want).length());
                let base_y = t.transform_point3(Vec3::new(asset.min.x, asset.min.y, asset.min.z)).y;
                assert!((base_y - b.min.y).abs() < 1e-3, "{:?}: prop base {base_y:.4} vs replaced base {:.4}", d.kind, b.min.y);
                let top_y = t.transform_point3(Vec3::new(asset.min.x, asset.min.y + asset.size.y, asset.min.z)).y;
                assert!((top_y - b.max.y).abs() < 1e-3, "{:?}: prop top {top_y:.4} vs replaced top {:.4}", d.kind, b.max.y);
            }
        }
    }

    /// A2: the per-instance choice is stable and spreads over the alternatives.
    #[test]
    fn a2_choice_is_stable_and_spread() {
        for n in [2usize, 3] {
            let mut counts = vec![0usize; n];
            let ids: Vec<u64> = (0..200u64).map(|i| 0x1000_0000 + i * 7).collect();
            for &id in &ids {
                let a = choice_index(n, id);
                let b = choice_index(n, id);
                assert_eq!(a, b, "same key must give the same prop");
                counts[a] += 1;
            }
            for (i, c) in counts.iter().enumerate() {
                let share = *c as f32 / ids.len() as f32;
                assert!((0.20..=0.80).contains(&share), "{n} alternatives: alternative {i} used {:.1}% of 200", share * 100.0);
            }
            eprintln!("[A2] {n} alternatives over 200 keys: {counts:?}");
        }
        // Scatter keys are distinct between batches and instances, and repeated use is stable.
        assert_ne!(scatter_key(0, 1), scatter_key(1, 0));
        assert_eq!(choice_index(3, scatter_key(2, 5)), choice_index(3, scatter_key(2, 5)));
    }

    /// A3: with the assets folder absent the plan is empty, so scene building keeps every code-built mesh.
    #[test]
    fn a3_missing_assets_folder_keeps_code_built_meshes() {
        let level = fast_level();
        let missing = std::env::temp_dir().join(format!("kestrel-props-absent-{}", std::process::id()));
        assert!(PropSet::load(&missing).is_err(), "a missing folder must be reported, not panicked on");
        let p = plan(&level, None, DYNAMIC_TOLERANCE, ROCK_TOLERANCE);
        assert!(p.dynamic.is_empty() && p.rock.is_empty(), "no assets means no replacement");
    }
}
