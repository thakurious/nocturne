//! Finding the game's asset files and turning the imported rifle into a first-person weapon.
//!
//! Asset root: `KESTREL_ASSETS` (env) or else `assets/` next to the current directory, or two or three levels above the
//! executable (`target/release/kestrel` lives under the workspace root). If the files are missing the shell falls back to
//! the code-built rifle and logs once (docs/WAVE3.md section 7).

use crate::scene::{VmAsset, VmPart, EMISSIVE_KNIT};
use glam::{Mat4, Quat, Vec3};
use nocturne_asset::{ImportedModel, PartsPoseMap, WeaponMeta};
use nocturne_core::{TextureData, TextureKind};
use nocturne_render::{ImportedMaterialDesc, Renderer};
use std::path::{Path, PathBuf};

/// Prefix of every `VmPart.name` that belongs to the 32-part vx9_next rifle. The viewmodel keys its per-part
/// animation on `name.strip_prefix(VX9_PART_PREFIX)`, and the prefix keeps those parts apart from the old fused
/// model's parts and from the code-built rifle's ("mag", "charging_handle", ...).
pub const VX9_PART_PREFIX: &str = "vx9n:";

/// Parts of the vx9_next model that are not drawn in first person. One named list: the spare magazine is modelled
/// beside the receiver for third-person/inspection views, so in the player's hands it would hang in mid-air.
pub const HIDDEN_IN_FIRST_PERSON: &[&str] = &["magazine_spare"];

/// Longest edge the renderer stores for an imported ("hero") texture set: `MaterialTable::add_hero_layer` in
/// `crates/nocturne_render/src/resources.rs` allocates the hero arrays with `.clamp(16, 2048)`. Larger source maps are
/// downsampled once at load, before upload, so the VRAM stays the same as the old 2048 px rifle set.
pub const HERO_TEXTURE_MAX_PX: u32 = 2048;

/// 2x2 box downsample of a texture whose sides are even. Albedo (sRGB) is averaged in linear light and re-encoded;
/// a tangent-space normal map is averaged (which is linear in the stored `n * 0.5 + 0.5` encoding) and renormalised;
/// linear data (ORM: occlusion, roughness, metallic) is averaged directly.
pub fn downsample_2x2(src: &TextureData, normal_map: bool) -> TextureData {
    let dw = (src.width / 2).max(1);
    let dh = (src.height / 2).max(1);
    let mut out = TextureData::new(dw, dh, src.kind);
    let srgb = src.kind == TextureKind::Srgb;
    let px = |x: u32, y: u32| -> [u8; 4] {
        let p = src.get(x.min(src.width - 1), y.min(src.height - 1));
        p
    };
    for y in 0..dh {
        for x in 0..dw {
            let a = px(x * 2, y * 2);
            let b = px(x * 2 + 1, y * 2);
            let c = px(x * 2, y * 2 + 1);
            let d = px(x * 2 + 1, y * 2 + 1);
            let mut rgba = [0u8; 4];
            for k in 0..4 {
                let mut sum = 0.0f32;
                for t in [a, b, c, d] {
                    sum += if srgb && k < 3 { srgb_to_linear(t[k]) } else { t[k] as f32 };
                }
                let avg = sum / 4.0;
                rgba[k] = if srgb && k < 3 {
                    linear_to_srgb(avg)
                } else {
                    avg.round().clamp(0.0, 255.0) as u8
                };
            }
            if normal_map {
                let n = Vec3::new(rgba[0] as f32 / 127.5 - 1.0, rgba[1] as f32 / 127.5 - 1.0, rgba[2] as f32 / 127.5 - 1.0);
                let n = n.normalize_or(Vec3::Z);
                rgba[0] = ((n.x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[1] = ((n.y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[2] = ((n.z * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            out.put(x, y, rgba);
        }
    }
    out
}

fn srgb_to_linear(b: u8) -> f32 {
    let u = b as f32 / 255.0;
    if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let u = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (u * 255.0).round() as u8
}

/// Load one texture of a hero set and shrink it to `HERO_TEXTURE_MAX_PX` when the source is larger.
pub(crate) fn load_hero_texture(path: &Path, srgb: bool, normal_map: bool) -> Result<TextureData, String> { // W4-W3c: optic loader shares this
    let src = nocturne_asset::load_png_file(path, srgb).map_err(|e| format!("{}: {e:?}", path.display()))?;
    let longest = src.width.max(src.height);
    if longest <= HERO_TEXTURE_MAX_PX {
        return Ok(src);
    }
    let scale = HERO_TEXTURE_MAX_PX as f32 / longest as f32;
    let (w, h) = (((src.width as f32 * scale).round() as u32).max(1), ((src.height as f32 * scale).round() as u32).max(1));
    if src.width == w * 2 && src.height == h * 2 {
        Ok(downsample_2x2(&src, normal_map))
    } else {
        Ok(nocturne_asset::resize_texture(&src, w, h))
    }
}

pub fn assets_root() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("KESTREL_ASSETS") {
        cands.push(PathBuf::from(p));
    }
    if let Ok(cwd) = std::env::current_dir() {
        cands.push(cwd.join("assets"));
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut d = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..4 {
            if let Some(dir) = d {
                cands.push(dir.join("assets"));
                d = dir.parent().map(|p| p.to_path_buf());
            } else {
                break;
            }
        }
    }
    cands.into_iter().find(|c| c.join("weapons").is_dir())
}

pub struct ImportedRifle {
    pub model: ImportedModel,
    pub meta: WeaponMeta,
    /// Part pivots and extreme poses from `vx9_parts.json`; `Some` only for the 32-part vx9_next model.
    pub parts_pose: Option<PartsPoseMap>,
    /// W4-W3c: the HX-2 holographic sight when all its files are present and valid, otherwise `None`.
    pub optic: Option<crate::optic::OpticAsset>,
}

/// Load the first-person rifle: the 32-part `weapons/vx9_next/vx9_low.glb` with its 4096 px texture set, part map
/// and events. If any of those files is missing or fails to load, log one line and fall back to the older fused
/// `weapons/vx9/vx9.glb` exactly as before.
pub fn load_vx9(root: &Path) -> Result<ImportedRifle, String> {
    match load_vx9_next(root) {
        Ok(rifle) => Ok(rifle),
        Err(e) => {
            eprintln!("[kestrel] vx9_next model unavailable ({e}); using the older fused vx9 model");
            load_vx9_legacy(root)
        }
    }
}

/// Load `weapons/vx9_next/`: the rifle, its one texture set (downsampled to the renderer's hero limit when larger),
/// the part-motion map and the animation events. Fails if any file is missing, unreadable or inconsistent.
pub fn load_vx9_next(root: &Path) -> Result<ImportedRifle, String> {
    let dir = root.join("weapons").join("vx9_next");
    let mut model = nocturne_asset::load_glb_file(&dir.join("vx9_low.glb")).map_err(|e| format!("vx9_low.glb: {e:?}"))?;
    let tex = dir.join("tex");
    let albedo = load_hero_texture(&tex.join("vx9_albedo.png"), true, false)?;
    let normal = load_hero_texture(&tex.join("vx9_normal.png"), false, true)?;
    let orm = load_hero_texture(&tex.join("vx9_orm.png"), false, false)?;
    // One atlas texture set for the whole rifle: every material of the model takes it unless it carries its own.
    nocturne_asset::attach_texture_set(&mut model, None, Some(albedo), Some(normal), Some(orm));
    let parts_text = std::fs::read_to_string(dir.join("vx9_parts.json")).map_err(|e| format!("vx9_parts.json: {e}"))?;
    let parts_pose = nocturne_asset::parse_parts_pose_json(&parts_text).map_err(|e| format!("vx9_parts.json: {e:?}"))?;
    let events_text = std::fs::read_to_string(dir.join("events.json")).map_err(|e| format!("events.json: {e}"))?;
    let events = nocturne_asset::parse_events_json(&events_text).map_err(|e| format!("events.json: {e:?}"))?;
    // The model and its sidecars must agree, or the animation would drive parts that are not there.
    for p in &model.parts {
        if parts_pose.part(&p.name).is_none() {
            return Err(format!("part '{}' is in vx9_low.glb but not in vx9_parts.json", p.name));
        }
    }
    for info in &crate::vx9_anim::PARTS {
        let Some(p) = model.parts.iter().find(|p| p.name == info.name) else {
            return Err(format!("animated part '{}' is not in vx9_low.glb", info.name));
        };
        // The viewmodel poses parts about the pivot in the animation table; it must be the model's own pivot.
        if (p.local.pos - info.pivot).length() > 1e-3 {
            return Err(format!("part '{}' has its pivot at {:?} in the model but {:?} in the animation table", info.name, p.local.pos, info.pivot));
        }
    }
    for socket in ["Muzzle", "Ejection"] {
        if parts_pose.socket(socket).is_none() {
            return Err(format!("socket '{socket}' missing from vx9_parts.json"));
        }
    }
    if parts_pose.ejection_direction.length_squared() < 1e-8 {
        return Err("ejection_direction_gun_local missing from vx9_parts.json".into());
    }
    for clip in ["fire", "fire_last", "reload_empty", "reload_tactical"] {
        if events.clip(clip).is_none() {
            return Err(format!("clip '{clip}' missing from events.json"));
        }
    }
    // The animation runs on the clip moments compiled into vx9_anim; refuse the model if events.json disagrees.
    for (clip, moment, want) in crate::vx9_anim::REQUIRED_EVENTS {
        let got = events.moment(clip, moment).ok_or_else(|| format!("clip {clip} lacks moment {moment}"))?;
        if (got - want).abs() > 1e-3 {
            return Err(format!("events.json has {clip}/{moment} at {got} s, the animation expects {want} s"));
        }
    }
    // W4-W3c: the optic is optional; a missing or broken optic file must never stop the rifle from loading.
    let optic = match crate::optic::load_hx2(root) {
        Ok(o) => Some(o),
        Err(e) => {
            eprintln!("[kestrel] hx2 optic unavailable ({e}); loading the rifle without an optic");
            None
        }
    };
    Ok(ImportedRifle { model, meta: WeaponMeta::default(), parts_pose: Some(parts_pose), optic })
}

/// Load the older fused `weapons/vx9/vx9.glb`, attach its 2048 px texture set and read the marker file.
fn load_vx9_legacy(root: &Path) -> Result<ImportedRifle, String> {
    let dir = root.join("weapons").join("vx9");
    let mut model = nocturne_asset::load_glb_file(&dir.join("vx9.glb")).map_err(|e| format!("vx9.glb: {e:?}"))?;
    // Only the body material ("vx9") takes the texture set; the lens materials stay factor-only.
    let tex = dir.join("textures");
    let load = |name: &str, srgb: bool| nocturne_asset::load_png_file(&tex.join(name), srgb).map_err(|e| format!("vx9 textures {name}: {e:?}"));
    nocturne_asset::attach_texture_set(&mut model, Some("vx9"), Some(load("vx9_albedo.png", true)?), Some(load("vx9_normal.png", false)?), Some(load("vx9_orm.png", false)?));
    let meta = std::fs::read_to_string(dir.join("materials.json"))
        .map_err(|e| format!("materials.json: {e}"))
        .and_then(|t| nocturne_asset::parse_materials_json(&t).map_err(|e| format!("materials.json: {e:?}")))?;
    Ok(ImportedRifle { model, meta, parts_pose: None, optic: None })
}

/// Split a mesh into its connected components (vertices welded by position to 0.1 mm) and return the triangle index lists with
/// their bounding boxes. Used to find parts of the imported rifle that should not be drawn first-person.
pub fn connected_components(m: &nocturne_core::MeshData) -> Vec<(Vec<u32>, Vec3, Vec3)> {
    use std::collections::HashMap;
    let key = |p: [f32; 3]| ((p[0] * 1e4).round() as i64, (p[1] * 1e4).round() as i64, (p[2] * 1e4).round() as i64);
    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut parent: Vec<usize> = Vec::new();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let vid: Vec<usize> = m
        .positions
        .iter()
        .map(|p| {
            *ids.entry(key(*p)).or_insert_with(|| {
                parent.push(parent.len());
                parent.len() - 1
            })
        })
        .collect();
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (vid[t[0] as usize], vid[t[1] as usize], vid[t[2] as usize]);
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        parent[rb] = ra;
        let (ra, rc) = (find(&mut parent, a), find(&mut parent, c));
        parent[rc] = ra;
    }
    let mut comps: HashMap<usize, (Vec<u32>, Vec3, Vec3)> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        let r = find(&mut parent, vid[t[0] as usize]);
        let e = comps.entry(r).or_insert_with(|| (Vec::new(), Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)));
        e.0.extend_from_slice(t);
        for &i in t {
            let v = Vec3::from_array(m.positions[i as usize]);
            e.1 = e.1.min(v);
            e.2 = e.2.max(v);
        }
    }
    let mut v: Vec<_> = comps.into_values().collect();
    v.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.1.x.total_cmp(&b.1.x)));
    v
}

/// The vx9 body mesh carries a sling that hangs in free air in first person (and a closed loop looks wrong under the gun):
/// drop thin components longer than 0.6 m.
pub fn without_sling(m: &nocturne_core::MeshData) -> nocturne_core::MeshData {
    let mut out = m.clone();
    let drop: Vec<u32> = connected_components(m)
        .into_iter()
        .filter(|(idx, lo, hi)| (hi.x - lo.x) > 0.6 && (hi.z - lo.z) < 0.05 && idx.len() / 3 < 1500)
        .flat_map(|(idx, _, _)| idx)
        .collect();
    if drop.is_empty() {
        return out;
    }
    let dropped: std::collections::HashSet<(u32, u32, u32)> = drop.chunks_exact(3).map(|t| (t[0], t[1], t[2])).collect();
    out.indices = m.indices.chunks_exact(3).filter(|t| !dropped.contains(&(t[0], t[1], t[2]))).flatten().copied().collect();
    out
}

/// Split the optic (tube, bells, turrets: components above the rail, between the mounts, in model space) from the rest of the
/// body. The engine has no transparency, so the optic is hidden while aiming (`hide_in_ads`).
pub fn split_scope(m: &nocturne_core::MeshData) -> (nocturne_core::MeshData, nocturne_core::MeshData) {
    let comps = connected_components(m);
    let mut scope_idx: Vec<u32> = Vec::new();
    let mut body_idx: Vec<u32> = Vec::new();
    for (idx, lo, hi) in comps {
        let optic = lo.y >= 0.060 && hi.y <= 0.130 && lo.x >= -0.17 && hi.x <= 0.17 && (hi.z - lo.z) < 0.07;
        if optic { scope_idx.extend(idx) } else { body_idx.extend(idx) }
    }
    let (mut body, mut scope) = (m.clone(), m.clone());
    body.indices = body_idx;
    scope.indices = scope_idx;
    (body, scope)
}

/// The glb faces +X with the markers in the authoring tool's frame (X forward, Y lateral, Z up): convert a marker to the
/// glTF frame (x, z, -y).
pub fn marker_to_gltf(m: Vec3) -> Vec3 {
    Vec3::new(m.x, m.z, -m.y)
}

/// Rotation from the model's frame (muzzle toward +X) to the engine's weapon frame (muzzle toward -Z).
pub fn model_to_weapon() -> Quat {
    Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)
}

/// Build the first-person rifle from the imported model: the 32-part vx9_next model when the loader found it (one
/// `VmPart` per named part, each with its own pivot as `local`), otherwise the older fused vx9 model.
pub fn build_imported_rifle(r: &mut Renderer, rifle: &ImportedRifle) -> Result<VmAsset, String> {
    match &rifle.parts_pose {
        Some(spec) => build_vx9_next(r, rifle, spec),
        None => build_vx9_legacy(r, rifle),
    }
}

/// Parts that stay separate because the animation moves or hides them (or, for the rear sight, raises it in
/// aim-down-sights). Everything else never moves and is merged into one static mesh at load.
const VX9_SEPARATE_PARTS: &[&str] = &[
    "bolt_carrier_group",
    "bolt",
    "extractor",
    "ejector_plunger",
    "ejection_port_cover",
    "trigger",
    "hammer",
    "bolt_catch",
    "magazine_catch_button",
    "magazine",
    "magazine_follower",
    "round_in_mag",
    "rear_flip_sight",
];

/// Name of the single merged mesh for parts that never move or hide.
pub const VX9_STATIC_BODY_NAME: &str = "vx9_body";

/// W4-W3c: which imported material a CPU draw part uses. Rifle and optic each have their own material table
/// (the optic has its own texture set); the reticle uses one factor-only unlit material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vx9MaterialSource { // W4-W3c
    Rifle(usize), // W4-W3c
    Optic(usize), // W4-W3c
    Reticle, // W4-W3c
} // W4-W3c

/// W4-W3c: one first-person rifle draw piece before GPU upload (the GPU build and the geometric tests share this).
#[derive(Clone, Debug)]
pub struct Vx9DrawPart { // W4-W3c
    pub name: String, // W4-W3c
    pub mesh: nocturne_core::MeshData, // W4-W3c
    pub material: Vx9MaterialSource, // W4-W3c
    pub local: Mat4, // W4-W3c
    pub emissive: f32, // W4-W3c
    pub hide_in_ads: bool, // W4-W3c
} // W4-W3c

struct Vx9MeshPart {
    name: String,
    mesh: nocturne_core::MeshData,
    material: usize,
    local: Mat4,
    hide_in_ads: bool,
}

fn append_transformed(dst: &mut nocturne_core::MeshData, src: &nocturne_core::MeshData, m: &Mat4) {
    let mut tmp = src.clone();
    tmp.fill_missing();
    dst.append(&tmp, m);
}

/// Turn the 32-part model into the first-person draw pieces: one merged static body in the common rifle frame, plus
/// one piece for each part the animation moves or hides.
fn vx9_next_mesh_parts(model: &ImportedModel) -> Result<Vec<Vx9MeshPart>, String> {
    let mut body = nocturne_core::MeshData::default();
    let mut body_mat = None;
    let mut separate: Vec<Vx9MeshPart> = Vec::new();
    for p in &model.parts {
        if p.mesh.indices.is_empty() || HIDDEN_IN_FIRST_PERSON.contains(&p.name.as_str()) {
            continue;
        }
        if VX9_SEPARATE_PARTS.contains(&p.name.as_str()) {
            separate.push(Vx9MeshPart {
                name: format!("{VX9_PART_PREFIX}{}", p.name),
                mesh: p.mesh.clone(),
                material: p.material,
                local: p.local.matrix(),
                hide_in_ads: false,
            });
        } else {
            match body_mat {
                None => body_mat = Some(p.material),
                Some(m) if m == p.material => {}
                Some(_) => return Err(format!("vx9_next: merged static part '{}' uses a different material than the rest", p.name)),
            }
            append_transformed(&mut body, &p.mesh, &p.local.matrix());
        }
    }
    let mut out = Vec::new();
    if !body.indices.is_empty() {
        out.push(Vx9MeshPart { name: VX9_STATIC_BODY_NAME.into(), mesh: body, material: body_mat.unwrap(), local: Mat4::IDENTITY, hide_in_ads: false });
    }
    out.extend(separate);
    Ok(out)
}

/// W4-W3c: with an optic mounted the rear sight never flips up (it is folded for good), the stock pieces and front
/// sight post are pulled out into one mesh hidden while aiming, and the rifle still draws with 14 pieces at rest.
fn vx9_next_mesh_parts_optic(model: &ImportedModel) -> Result<Vec<Vx9MeshPart>, String> { // W4-W3c
    let mut body = nocturne_core::MeshData::default(); // W4-W3c
    let mut body_mat = None; // W4-W3c
    let mut aim_hidden = nocturne_core::MeshData::default(); // W4-W3c
    let mut aim_mat = None; // W4-W3c
    let mut separate: Vec<Vx9MeshPart> = Vec::new(); // W4-W3c
    for p in &model.parts { // W4-W3c
        if p.mesh.indices.is_empty() || HIDDEN_IN_FIRST_PERSON.contains(&p.name.as_str()) { // W4-W3c
            continue; // W4-W3c
        } // W4-W3c
        if crate::optic::AIM_HIDDEN_RIFLE_PARTS.contains(&p.name.as_str()) { // W4-W3c
            match aim_mat { // W4-W3c
                None => aim_mat = Some(p.material), // W4-W3c
                Some(m) if m == p.material => {} // W4-W3c
                Some(_) => return Err(format!("vx9_next: aim-hidden part '{}' uses a different material than the rest", p.name)), // W4-W3c
            } // W4-W3c
            append_transformed(&mut aim_hidden, &p.mesh, &p.local.matrix()); // W4-W3c
            continue; // W4-W3c
        } // W4-W3c
        // The barrel assembly includes the front sight housing/guard as its own connected component; it stands on the
        // optical axis inside the HX-2 window, so it joins the aim-hidden mesh while the barrel stays in the body. // W4-W3c
        if p.name == "barrel_assembly" { // W4-W3c
            match body_mat { // W4-W3c
                None => body_mat = Some(p.material), // W4-W3c
                Some(m) if m == p.material => {} // W4-W3c
                Some(_) => return Err("vx9_next: barrel_assembly uses a different material than the rest".into()), // W4-W3c
            } // W4-W3c
            match aim_mat { // W4-W3c
                None => aim_mat = Some(p.material), // W4-W3c
                Some(m) if m == p.material => {} // W4-W3c
                Some(_) => return Err("vx9_next: barrel_assembly uses a different material than the rest".into()), // W4-W3c
            } // W4-W3c
            let local = p.local.matrix(); // W4-W3c
            for (idx, lo, hi) in connected_components(&p.mesh) { // W4-W3c
                let mut min_y = f32::MAX; // W4-W3c
                for c in 0..8 { // W4-W3c
                    let q = Vec3::new(if c & 1 == 0 { lo.x } else { hi.x }, if c & 2 == 0 { lo.y } else { hi.y }, if c & 4 == 0 { lo.z } else { hi.z }); // W4-W3c
                    min_y = min_y.min(local.transform_point3(q).y); // W4-W3c
                } // W4-W3c
                let mut tmp = p.mesh.clone(); // W4-W3c
                tmp.indices = idx; // W4-W3c
                tmp.fill_missing(); // W4-W3c
                if min_y >= 0.015 { // W4-W3c
                    aim_hidden.append(&tmp, &local); // W4-W3c
                } else { // W4-W3c
                    body.append(&tmp, &local); // W4-W3c
                } // W4-W3c
            } // W4-W3c
            continue; // W4-W3c
        } // W4-W3c
        // With the optic mounted the flip sight is folded at all times, so it is just more static geometry. // W4-W3c
        if p.name == "rear_flip_sight" || !VX9_SEPARATE_PARTS.contains(&p.name.as_str()) { // W4-W3c
            match body_mat { // W4-W3c
                None => body_mat = Some(p.material), // W4-W3c
                Some(m) if m == p.material => {} // W4-W3c
                Some(_) => return Err(format!("vx9_next: merged static part '{}' uses a different material than the rest", p.name)), // W4-W3c
            } // W4-W3c
            append_transformed(&mut body, &p.mesh, &p.local.matrix()); // W4-W3c
        } else { // W4-W3c
            separate.push(Vx9MeshPart { // W4-W3c
                name: format!("{VX9_PART_PREFIX}{}", p.name), // W4-W3c
                mesh: p.mesh.clone(), // W4-W3c
                material: p.material, // W4-W3c
                local: p.local.matrix(), // W4-W3c
                hide_in_ads: false, // W4-W3c
            }); // W4-W3c
        } // W4-W3c
    } // W4-W3c
    let mut out = Vec::new(); // W4-W3c
    if !body.indices.is_empty() { // W4-W3c
        out.push(Vx9MeshPart { name: VX9_STATIC_BODY_NAME.into(), mesh: body, material: body_mat.unwrap(), local: Mat4::IDENTITY, hide_in_ads: false }); // W4-W3c
    } // W4-W3c
    if !aim_hidden.indices.is_empty() { // W4-W3c
        out.push(Vx9MeshPart { name: crate::optic::AIM_HIDDEN_PART_NAME.into(), mesh: aim_hidden, material: aim_mat.unwrap(), local: Mat4::IDENTITY, hide_in_ads: true }); // W4-W3c
    } // W4-W3c
    out.extend(separate); // W4-W3c
    Ok(out) // W4-W3c
} // W4-W3c

/// W4-W3c: all first-person draw pieces of the vx9_next rifle (plus the mounted optic and its reticle when the
/// optic files loaded), in the CPU form the GPU build uploads and the geometric tests trace.
pub fn vx9_draw_parts(rifle: &ImportedRifle) -> Result<Vec<Vx9DrawPart>, String> { // W4-W3c
    let spec = rifle.parts_pose.as_ref().ok_or("vx9_next: not the 32-part rifle")?; // W4-W3c
    let pieces = if rifle.optic.is_some() { vx9_next_mesh_parts_optic(&rifle.model)? } else { vx9_next_mesh_parts(&rifle.model)? }; // W4-W3c
    let mut out: Vec<Vx9DrawPart> = pieces // W4-W3c
        .into_iter() // W4-W3c
        .map(|e| Vx9DrawPart { name: e.name, mesh: e.mesh, material: Vx9MaterialSource::Rifle(e.material), local: e.local, emissive: 0.0, hide_in_ads: e.hide_in_ads }) // W4-W3c
        .collect(); // W4-W3c
    if let Some(optic) = &rifle.optic { // W4-W3c
        let mount_pos = spec.socket(crate::optic::RIFLE_MOUNT_SOCKET).ok_or("vx9_next: no OpticMount2 socket")?; // W4-W3c
        let local = crate::optic::mount_local(mount_pos, optic.mount); // W4-W3c
        let (mesh, mat) = crate::optic::merge_opaque_parts(optic)?; // W4-W3c
        out.push(Vx9DrawPart { name: crate::optic::OPTIC_BODY_NAME.into(), mesh, material: Vx9MaterialSource::Optic(mat), local, emissive: 0.0, hide_in_ads: false }); // W4-W3c
        let reticle_socket = crate::optic::reticle_socket_rifle(mount_pos, optic); // W4-W3c
        let mesh = crate::optic::build_reticle_mesh(crate::optic::EYE_RELIEF_M); // W4-W3c
        out.push(Vx9DrawPart { name: crate::optic::OPTIC_RETICLE_NAME.into(), mesh, material: Vx9MaterialSource::Reticle, local: Mat4::from_translation(reticle_socket), emissive: crate::optic::RETICLE_BRIGHTNESS, hide_in_ads: false }); // W4-W3c
    } // W4-W3c
    Ok(out) // W4-W3c
} // W4-W3c

/// Build the first-person rifle from the 32-part model. The model is already in the gun-local frame (+X right, +Y up,
/// -Z muzzle), which is also the weapon frame; static parts are merged into one body mesh so the rifle is drawn with
/// at most 14 instances at rest. Parts in `HIDDEN_IN_FIRST_PERSON` are skipped here so they are never uploaded or drawn.
fn build_vx9_next(r: &mut Renderer, rifle: &ImportedRifle, spec: &PartsPoseMap) -> Result<VmAsset, String> {
    // One hero layer for the rifle's atlas and, when the HX-2 loaded, a second for its own attachment texture set.
    r.reserve_hero_materials(if rifle.optic.is_some() { 2 } else { 1 }); // W4-W3c
    let mut mats: Vec<Option<(nocturne_render::MaterialId, f32)>> = vec![None; rifle.model.materials.len()];
    let mut optic_mats: Vec<Option<(nocturne_render::MaterialId, f32)>> = vec![None; rifle.optic.as_ref().map_or(0, |o| o.model.materials.len())]; // W4-W3c
    let mut reticle_mat: Option<nocturne_render::MaterialId> = None; // W4-W3c
    let mut parts: Vec<VmPart> = Vec::new();
    let mut triangles = 0usize;
    let hidden = rifle.model.parts.iter().filter(|p| !p.mesh.indices.is_empty() && HIDDEN_IN_FIRST_PERSON.contains(&p.name.as_str())).count();
    let mut optic_triangles = 0usize; // W4-W3c
    for entry in vx9_draw_parts(rifle)? { // W4-W3c
        let (mid, glow, is_rifle) = match entry.material { // W4-W3c
            Vx9MaterialSource::Rifle(i) => { // W4-W3c
                let mat = rifle.model.materials.get(i).ok_or("vx9_next: part references a missing material")?; // W4-W3c
                if mats[i].is_none() { // W4-W3c
                    let d = imported_material_desc(mat); // W4-W3c
                    mats[i] = Some((r.create_imported_material(&d), 0.0)); // W4-W3c
                } // W4-W3c
                let (m, g) = mats[i].unwrap(); // W4-W3c
                (m, g, true) // W4-W3c
            } // W4-W3c
            Vx9MaterialSource::Optic(i) => { // W4-W3c
                let optic = rifle.optic.as_ref().ok_or("vx9_next: optic part without optic asset")?; // W4-W3c
                let mat = optic.model.materials.get(i).ok_or("hx2: part references a missing material")?; // W4-W3c
                if optic_mats[i].is_none() { // W4-W3c
                    let d = imported_material_desc(mat); // W4-W3c
                    optic_mats[i] = Some((r.create_imported_material(&d), 0.0)); // W4-W3c
                } // W4-W3c
                let (m, g) = optic_mats[i].unwrap(); // W4-W3c
                (m, g, false) // W4-W3c
            } // W4-W3c
            Vx9MaterialSource::Reticle => { // W4-W3c
                if reticle_mat.is_none() { // W4-W3c
                    let color = rifle.optic.as_ref().map(|o| o.reticle_color).unwrap_or(crate::optic::RETICLE_COLOR); // W4-W3c
                    let mut d = ImportedMaterialDesc::factors([1.0, 1.0, 1.0, 1.0], 1.0, 0.0); // W4-W3c
                    d.emissive = color; // W4-W3c
                    reticle_mat = Some(r.create_imported_material(&d)); // W4-W3c
                } // W4-W3c
                (reticle_mat.unwrap(), 0.0, false) // W4-W3c
            } // W4-W3c
        }; // W4-W3c
        let mesh = r.upload_mesh(&entry.mesh);
        if is_rifle { triangles += entry.mesh.triangle_count(); } else { optic_triangles += entry.mesh.triangle_count(); } // W4-W3c
        parts.push(VmPart {
            name: entry.name,
            mesh,
            material: mid,
            local: entry.local,
            emissive: if entry.emissive > 0.0 { entry.emissive } else { glow }, // W4-W3c
            heats: false,
            hide_in_ads: entry.hide_in_ads,
        });
    }
    if parts.is_empty() {
        return Err("vx9_next: no drawable parts".into());
    }
    let muzzle = spec.socket("Muzzle").ok_or("vx9_next: no Muzzle socket")?;
    let sight_center = sight_center_next(rifle, spec);
    let mut asset = VmAsset { parts, muzzle, length: 0.0, scale: 1.0, sight_center, pump_travel: 0.0, prong_open_max: 0.0 };
    asset.length = -muzzle.z + 0.44;
    eprintln!("[kestrel] vx9_next rifle: {} parts drawn ({} hidden), {} triangles", asset.parts.len(), hidden, triangles);
    if let Some(optic) = &rifle.optic { // W4-W3c
        eprintln!( // W4-W3c
            "[kestrel] hx2 optic mounted: 1 opaque mesh + reticle ({} triangles incl. reticle); 2 glass windows not drawn; lens radius {:.4} m, file eye relief {:.2} m, ocular {:?}, objective {:?}", // W4-W3c
            optic_triangles, optic.lens_radius, optic.eye_relief_file, optic.ocular, optic.objective // W4-W3c
        ); // W4-W3c
    } // W4-W3c
    Ok(asset)
}

/// W4-W3c: turn one imported glTF material into the renderer's imported-material description.
fn imported_material_desc(mat: &nocturne_asset::ImportedMaterial) -> ImportedMaterialDesc<'_> { // W4-W3c
    if mat.albedo.is_some() || mat.normal.is_some() || mat.orm.is_some() { // W4-W3c
        // Textured: the atlas carries colour and surface response, so the glTF grey factors must not scale it. // W4-W3c
        let mut d = ImportedMaterialDesc::factors([1.0, 1.0, 1.0, 1.0], 1.0, if mat.orm.is_some() { 1.0 } else { mat.metallic }); // W4-W3c
        d.albedo = mat.albedo.as_ref(); // W4-W3c
        d.normal = mat.normal.as_ref(); // W4-W3c
        d.orm = mat.orm.as_ref(); // W4-W3c
        d.emissive = mat.emissive; // W4-W3c
        d // W4-W3c
    } else { // W4-W3c
        let mut d = ImportedMaterialDesc::factors(mat.base_color, mat.roughness, mat.metallic); // W4-W3c
        d.emissive = mat.emissive; // W4-W3c
        d // W4-W3c
    } // W4-W3c
} // W4-W3c

/// Sight line of the vx9_next rifle in the weapon frame. With the HX-2 mounted this is the optic's Reticle socket
/// (the aimed pose puts it on the view axis); without it, the old iron-sight line: the rear flip sight raised in
/// aim-down-sights lines up with the front post, 1.2 mm below the post tip so the post sits just above the crosshair.
fn sight_center_next(rifle: &ImportedRifle, spec: &PartsPoseMap) -> Vec3 {
    if let Some(optic) = &rifle.optic { // W4-W3c
        if let Some(mount) = spec.socket(crate::optic::RIFLE_MOUNT_SOCKET) { // W4-W3c
            return crate::optic::reticle_socket_rifle(mount, optic); // W4-W3c
        } // W4-W3c
    } // W4-W3c
    let part = |name: &str| rifle.model.parts.iter().find(|p| p.name == name);
    let rear_z = part("rear_flip_sight").map(|p| p.local.pos.z).unwrap_or(0.021);
    let mut front_top = 0.0632f32;
    if let Some(p) = part("front_sight_post") {
        let mut hi = f32::MIN;
        for q in &p.mesh.positions {
            hi = hi.max(p.local.transform_point(Vec3::from_array(*q)).y);
        }
        front_top = hi;
    }
    Vec3::new(0.0, front_top - 0.0012, rear_z)
}

/// Build the first-person rifle from the older fused model: hero-textured body, factor-only emissive lenses, dark
/// glossy stand-ins for the two translucent materials (the engine has no glass yet).
fn build_vx9_legacy(r: &mut Renderer, rifle: &ImportedRifle) -> Result<VmAsset, String> {
    let rot = Mat4::from_quat(model_to_weapon());
    r.reserve_hero_materials(1);
    // One engine material per imported material that a drawn part uses.
    let mut mats: Vec<Option<(nocturne_render::MaterialId, f32)>> = vec![None; rifle.model.materials.len()];
    let mut parts: Vec<VmPart> = Vec::new();
    let mut sight = None;
    for p in &rifle.model.parts {
        // The glb carries the gun three times (full detail and two LODs); close up only the full-detail copy is drawn.
        if !(p.name == "vx9" || p.name == "vx9_extra") || p.mesh.indices.is_empty() {
            continue;
        }
        let mat = rifle.model.materials.get(p.material).ok_or("vx9: part references a missing material")?;
        if mats[p.material].is_none() {
            let lens = mat.translucent;
            let d = if mat.albedo.is_some() || mat.normal.is_some() || mat.orm.is_some() {
                // Textured: the maps carry colour and surface response, so the glTF factors (Blender's 0.8 grey default) must not scale them.
                let mut d = ImportedMaterialDesc::factors([1.0, 1.0, 1.0, 1.0], 1.0, if mat.orm.is_some() { 1.0 } else { mat.metallic });
                d.albedo = mat.albedo.as_ref();
                d.normal = mat.normal.as_ref();
                d.orm = mat.orm.as_ref();
                d
            } else if lens {
                // Lenses and windows: no translucency in the engine yet, so dark glossy opaque glass.
                ImportedMaterialDesc::factors([mat.base_color[0] * 0.35, mat.base_color[1] * 0.35, mat.base_color[2] * 0.35, 1.0], 0.04, 0.0)
            } else {
                let mut d = ImportedMaterialDesc::factors(mat.base_color, mat.roughness, mat.metallic);
                d.emissive = mat.emissive;
                d
            };
            let glow = if mat.name == "laser_lens" { 0.5 * EMISSIVE_KNIT } else { 0.0 };
            mats[p.material] = Some((r.create_imported_material(&d), glow));
        }
        let (mid, glow) = mats[p.material].unwrap();
        let local = rot * p.local.matrix();
        let (mesh, scope_mesh) = if p.name == "vx9" {
            let (body, scope) = split_scope(&without_sling(&p.mesh));
            (r.upload_mesh(&body), (!scope.indices.is_empty()).then(|| r.upload_mesh(&scope)))
        } else {
            (r.upload_mesh(&p.mesh), None)
        };
        if let Some(sm) = scope_mesh {
            parts.push(VmPart { name: format!("{}:{}:optic", p.name, mat.name), mesh: sm, material: mid, local, emissive: 0.0, heats: false, hide_in_ads: true });
        }
        if mat.name == "lens_coated" && sight.is_none() {
            // Optic centre: bounding-box centre of the sight lens in the weapon frame.
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for q in &p.mesh.positions {
                let w = local.transform_point3(Vec3::from_array(*q));
                lo = lo.min(w);
                hi = hi.max(w);
            }
            sight = Some((lo + hi) * 0.5);
        }
        parts.push(VmPart { name: format!("{}:{}", p.name, mat.name), mesh, material: mid, local, emissive: glow, heats: false, hide_in_ads: mat.name == "lens_coated" });
    }
    if parts.is_empty() {
        return Err("vx9: no drawable parts".into());
    }
    let muzzle_marker = rifle.meta.markers.iter().find(|m| m.name == "Muzzle").map(|m| m.pos).unwrap_or(Vec3::new(0.743, 0.0, 0.0));
    let muzzle = model_to_weapon() * marker_to_gltf(muzzle_marker);
    let mut asset = VmAsset { parts, muzzle, length: 1.17, scale: 1.0, sight_center: sight.unwrap_or(Vec3::new(0.0, 0.088, 0.0)) + Vec3::new(0.0, 0.010, 0.0), // eye a centimetre above the optic axis so the front sight post sits under the crosshair, not on it
         pump_travel: 0.0, prong_open_max: 0.0 };
    asset.length = -muzzle.z + 0.44;
    Ok(asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_and_rotation_put_the_muzzle_on_minus_z() {
        let m = model_to_weapon() * marker_to_gltf(Vec3::new(0.743, 0.0, 0.0));
        assert!((m - Vec3::new(0.0, 0.0, -0.743)).length() < 1e-5, "{m}");
        // The optic eye marker (x = -0.25, z = 0.088 in the authoring frame) ends up 25 cm behind the origin and 8.8 cm above it.
        let e = model_to_weapon() * marker_to_gltf(Vec3::new(-0.25, 0.0, 0.088));
        assert!((e - Vec3::new(0.0, 0.088, 0.25)).length() < 1e-5, "{e}");
    }

    #[test]
    fn sling_component_is_dropped_but_compact_parts_stay() {
        let mut m = nocturne_core::MeshData::default();
        let mut tri = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
            let base = m.positions.len() as u32;
            m.positions.extend([a, b, c]);
            m.indices.extend([base, base + 1, base + 2]);
        };
        tri([0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0]); // compact part
        tri([-0.4, -0.3, 0.0], [0.4, -0.3, 0.0], [0.0, -0.1, 0.01]); // long thin loop
        m.fill_missing();
        let out = without_sling(&m);
        assert_eq!(out.indices.len(), 3, "only the compact triangle remains");
    }

    #[test]
    fn assets_root_honours_the_environment() {
        let dir = std::env::temp_dir().join(format!("kestrel-assets-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("weapons")).unwrap();
        std::env::set_var("KESTREL_ASSETS", &dir);
        assert_eq!(assets_root().as_deref(), Some(dir.as_path()));
        std::env::remove_var("KESTREL_ASSETS");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn workspace_assets() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets")
    }

    /// Criterion 6: the loader finds all 32 named parts, every pivot is inside that part's bounding box grown by
    /// 20 mm, and every part named in the animation exists in the model (and in the part map).
    #[test]
    fn c6_loader_finds_32_parts_with_pivots_in_bounds_and_animation_parts_exist() {
        let root = workspace_assets();
        let dir = root.join("weapons/vx9_next");
        let model = nocturne_asset::load_glb_file(&dir.join("vx9_low.glb")).expect("load vx9_low.glb");
        let parts_text = std::fs::read_to_string(dir.join("vx9_parts.json")).unwrap();
        let spec = nocturne_asset::parse_parts_pose_json(&parts_text).expect("parse vx9_parts.json");
        let events = nocturne_asset::parse_events_json(&std::fs::read_to_string(dir.join("events.json")).unwrap()).unwrap();
        assert_eq!(model.parts.len(), 32, "the glb must carry 32 named parts");
        assert_eq!(spec.parts.len(), 32, "vx9_parts.json must describe 32 named parts");
        assert_eq!(crate::vx9_anim::PART_COUNT, 32);
        // Every part named in the animation exists in the model.
        for info in &crate::vx9_anim::PARTS {
            let p = model.parts.iter().find(|p| p.name == info.name).unwrap_or_else(|| panic!("animated part '{}' missing from vx9_low.glb", info.name));
            let s = spec.part(info.name).unwrap_or_else(|| panic!("animated part '{}' missing from vx9_parts.json", info.name));
            // Pivot of the model part (the translation of its rest transform) and of the JSON agree.
            assert!((p.local.pos - s.pivot).length() < 1e-4, "{}: glb pivot {:?} vs json {:?}", info.name, p.local.pos, s.pivot);
            assert!((p.local.pos - info.pivot).length() < 1e-4, "{}: glb pivot {:?} vs table {:?}", info.name, p.local.pos, info.pivot);
            // The pivot is inside the part's own bounding box (in gun-local space) grown by 20 mm.
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for q in &p.mesh.positions {
                let w = p.local.transform_point(Vec3::from_array(*q));
                lo = lo.min(w);
                hi = hi.max(w);
            }
            let c = p.local.pos;
            let inside = c.x >= lo.x - 0.02 && c.x <= hi.x + 0.02 && c.y >= lo.y - 0.02 && c.y <= hi.y + 0.02 && c.z >= lo.z - 0.02 && c.z <= hi.z + 0.02;
            assert!(inside, "{}: pivot {c:?} outside bounds {lo:?}..{hi:?} grown by 20 mm", info.name);
            // The JSON bbox (rest pose, gun-local) agrees with the geometry to within 1 mm. magazine_spare carries an
            // empty placeholder box in the JSON ("same mesh as magazine"), so only non-degenerate boxes are compared.
            if (s.bbox_max - s.bbox_min).length() > 1e-6 {
                assert!((lo - s.bbox_min).abs().max_element() < 1e-3 && (hi - s.bbox_max).abs().max_element() < 1e-3, "{}: bbox glb {lo:?}..{hi:?} vs json {:?}..{:?}", info.name, s.bbox_min, s.bbox_max);
            }
        }
        // Sockets and ejection direction needed by the viewmodel / effects are present.
        assert!((spec.socket("Muzzle").unwrap() - Vec3::new(0.0, 0.0, -0.522)).length() < 1e-6);
        assert!((spec.socket("Ejection").unwrap() - Vec3::new(0.023, 0.005, -0.062)).length() < 1e-6);
        assert!(spec.ejection_direction.length() > 0.5);
        for clip in ["fire", "fire_last", "reload_empty", "reload_tactical"] {
            assert!(events.clip(clip).is_some(), "events.json lacks clip {clip}");
        }
        // And the real loader succeeds on the workspace assets and reports the 32-part model.
        let rifle = load_vx9(&root).expect("load_vx9 with vx9_next present");
        assert!(rifle.parts_pose.is_some());
        assert_eq!(rifle.model.parts.len(), 32);
    }

    /// Criterion 7: total triangles drawn for the rifle in first person are below 34,000.
    #[test]
    fn c7_first_person_rifle_triangles_below_34000() {
        let model = nocturne_asset::load_glb_file(&workspace_assets().join("weapons/vx9_next/vx9_low.glb")).unwrap();
        let mut drawn = 0usize;
        let mut hidden = 0usize;
        for p in &model.parts {
            if p.mesh.indices.is_empty() {
                continue;
            }
            if HIDDEN_IN_FIRST_PERSON.contains(&p.name.as_str()) {
                hidden += p.mesh.triangle_count();
            } else {
                drawn += p.mesh.triangle_count();
            }
        }
        eprintln!("[test] vx9_next first-person rifle: {drawn} triangles drawn, {hidden} hidden ({HIDDEN_IN_FIRST_PERSON:?})");
        assert!(hidden > 0, "the hidden spare magazine should account for some triangles");
        assert!(drawn > 20_000, "implausibly few triangles drawn: {drawn}");
        assert!(drawn < 34_000, "rifle draws {drawn} triangles, limit is 34,000");
        // No unknown names in the hidden list.
        for h in HIDDEN_IN_FIRST_PERSON {
            assert!(model.parts.iter().any(|p| p.name == *h), "hidden part '{h}' is not in the model");
        }
    }

    /// W3b criterion C1: at rest the rifle is drawn with at most 14 instances and the same 31,737 triangles.
    #[test]
    fn w3b_c1_merged_rifle_has_at_most_14_instances_and_same_triangles() {
        let root = workspace_assets();
        let rifle = load_vx9(&root).expect("load vx9_next");
        let pieces = vx9_next_mesh_parts(&rifle.model).expect("merge static parts");
        assert!(pieces.len() <= 14, "rifle must be drawn with at most 14 instances at rest, got {}: {:?}", pieces.len(), pieces.iter().map(|p| &p.name).collect::<Vec<_>>());
        let drawn: usize = rifle.model.parts.iter().filter(|p| !p.mesh.indices.is_empty() && !HIDDEN_IN_FIRST_PERSON.contains(&p.name.as_str())).map(|p| p.mesh.triangle_count()).sum();
        let merged: usize = pieces.iter().map(|p| p.mesh.triangle_count()).sum();
        assert_eq!(merged, drawn, "merged meshes must keep every triangle of the drawn parts");
        assert_eq!(merged, 31_737, "total triangles drawn must stay 31,737");
        let body = pieces.iter().find(|p| p.name == VX9_STATIC_BODY_NAME).expect("merged static body present");
        assert_eq!(body.local, Mat4::IDENTITY, "static geometry is baked into the common rifle frame");
        assert!(!body.hide_in_ads);
        for name in VX9_SEPARATE_PARTS {
            assert!(pieces.iter().any(|p| p.name == format!("{VX9_PART_PREFIX}{name}")), "separate part {name} missing from the loaded rifle");
        }
        // Every static part's triangles are inside the merged body and the body is not one of the animated parts.
        assert_eq!(pieces.len(), 1 + VX9_SEPARATE_PARTS.len());
    }

    /// Criterion 8: pointing the loader at a directory without the new files loads the old rifle and returns Ok.
    #[test]
    fn c8_fallback_without_new_files_loads_the_old_rifle() {
        let base = std::env::temp_dir().join(format!("kestrel-vx9-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("weapons")).unwrap();
        // Only the old vx9 directory exists under this root.
        std::os::unix::fs::symlink(workspace_assets().join("weapons/vx9"), base.join("weapons/vx9")).unwrap();
        let rifle = load_vx9(&base).expect("missing vx9_next must fall back to the old model and return Ok");
        assert!(rifle.parts_pose.is_none(), "fallback must be the old fused model");
        let names: Vec<&str> = rifle.model.parts.iter().map(|p| p.name.as_str()).collect();
        assert!(names.iter().any(|n| *n == "vx9") && names.iter().any(|n| *n == "vx9_extra"), "old model parts: {names:?}");
        assert!(rifle.meta.markers.iter().any(|m| m.name == "Muzzle"));

        // A vx9_next directory that is present but broken (corrupt glb) falls back the same way.
        let broken = base.join("weapons/vx9_next");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("vx9_low.glb"), b"not a glb").unwrap();
        let rifle = load_vx9(&base).expect("broken vx9_next must fall back and return Ok");
        assert!(rifle.parts_pose.is_none());

        // A directory with the new glb but missing textures also falls back.
        std::fs::copy(workspace_assets().join("weapons/vx9_next/vx9_low.glb"), broken.join("vx9_low.glb")).unwrap();
        let rifle = load_vx9(&base).expect("incomplete vx9_next must fall back and return Ok");
        assert!(rifle.parts_pose.is_none());

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn downsample_2x2_filters_albedo_in_linear_light_and_renormalises_normals() {
        // Albedo: black and white half and half in sRGB must average to about 188 (linear 0.5), not 128.
        let mut alb = TextureData::solid(2, 2, TextureKind::Srgb, [0, 0, 0, 255]);
        alb.put(0, 0, [255, 255, 255, 255]);
        alb.put(1, 0, [255, 255, 255, 255]);
        let d = downsample_2x2(&alb, false);
        assert_eq!((d.width, d.height), (1, 1));
        assert_eq!(d.kind, TextureKind::Srgb);
        assert!((d.get(0, 0)[0] as i32 - 188).abs() <= 1, "sRGB box average: {:?}", d.get(0, 0));
        // Normal map: two opposite tilts average to flat (128, 128, 255), renormalised.
        let mut nrm = TextureData::solid(2, 2, TextureKind::Linear, [128, 128, 255, 255]);
        let tilt = |x: f32, z: f32| -> [u8; 4] {
            let v = Vec3::new(x, 0.0, z).normalize();
            [((v.x * 0.5 + 0.5) * 255.0).round() as u8, 128, ((v.z * 0.5 + 0.5) * 255.0).round() as u8, 255]
        };
        nrm.put(0, 0, tilt(1.0, 1.0));
        nrm.put(1, 0, tilt(-1.0, 1.0));
        nrm.put(0, 1, tilt(-1.0, 1.0));
        nrm.put(1, 1, tilt(1.0, 1.0));
        let d = downsample_2x2(&nrm, true);
        let p = d.get(0, 0);
        assert!((p[0] as i32 - 128).abs() <= 1 && (p[1] as i32 - 128).abs() <= 1 && p[2] == 255, "normal average: {p:?}");
        // A uniform tilted normal keeps unit length after renormalisation.
        let mut uni = TextureData::solid(2, 2, TextureKind::Linear, tilt(0.6, 0.8));
        uni.put(1, 1, tilt(0.6, 0.8));
        let d = downsample_2x2(&uni, true);
        let p = d.get(0, 0);
        let n = Vec3::new(p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0, p[2] as f32 / 127.5 - 1.0);
        assert!((n.length() - 1.0).abs() < 0.02, "normal length {}", n.length());
        // ORM (linear): plain box average, no sRGB and no normalisation.
        let mut orm = TextureData::solid(2, 2, TextureKind::Linear, [100, 150, 200, 128]);
        orm.put(0, 0, [0, 0, 255, 0]);
        let d = downsample_2x2(&orm, false);
        let p = d.get(0, 0);
        assert_eq!((p[0], p[1], p[2], p[3]), (75, 113, 214, 96));
    }

    #[test]
    fn hero_textures_are_downsampled_to_the_renderer_limit() {
        // Check the renderer's hero limit still matches the one the loader downsamples to.
        assert_eq!(HERO_TEXTURE_MAX_PX, 2048);
        let dir = workspace_assets().join("weapons/vx9_next/tex");
        let albedo = load_hero_texture(&dir.join("vx9_albedo.png"), true, false).unwrap();
        let normal = load_hero_texture(&dir.join("vx9_normal.png"), false, true).unwrap();
        let orm = load_hero_texture(&dir.join("vx9_orm.png"), false, false).unwrap();
        for (name, t, kind) in [("albedo", &albedo, TextureKind::Srgb), ("normal", &normal, TextureKind::Linear), ("orm", &orm, TextureKind::Linear)] {
            assert_eq!((t.width, t.height), (HERO_TEXTURE_MAX_PX, HERO_TEXTURE_MAX_PX), "{name} size");
            assert_eq!(t.kind, kind, "{name} kind");
            assert_eq!(t.pixels.len(), (HERO_TEXTURE_MAX_PX as usize) * (HERO_TEXTURE_MAX_PX as usize) * 4);
            assert!(t.pixels.iter().any(|&b| b != t.pixels[0]) || t.pixels.chunks_exact(4).any(|p| p[0] != t.pixels[0]), "{name} should not be blank");
        }
        // Normal map texels stay unit length after downsampling and renormalising (sample every 1021 texels).
        let mut bad = 0u32;
        let mut n = 0u32;
        for i in (0..albedo.pixels.len() / 4).step_by(1021) {
            let p = &normal.pixels[i * 4..i * 4 + 4];
            let v = Vec3::new(p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0, p[2] as f32 / 127.5 - 1.0);
            n += 1;
            if (v.length() - 1.0).abs() > 0.05 {
                bad += 1;
            }
        }
        assert_eq!(bad, 0, "{bad} of {n} sampled normals are not unit length");
    }
}
