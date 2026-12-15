//! W4-W3c: mounting the HX-2 holographic sight and building its holographic reticle.
//!
//! The optic is a separate glb (`assets/weapons/vx9_attachments/hx2_low.glb`) with its own sockets in the optic's
//! frame. Opaque parts are merged into one rifle-frame piece; the two glass windows are not drawn because the
//! renderer has no transparent opaque path for them. The reticle is a flat emissive ring and dot sized from the
//! chosen eye position, drawn unlit and kept on the view axis so weapon sway cannot smear it.

use glam::{Mat4, Vec3};
use nocturne_core::MeshData;

use crate::scene::VmAsset;

/// Name of the single merged opaque optic instance.
pub const OPTIC_BODY_NAME: &str = "optic:hx2";
/// Name of the reticle instance.
pub const OPTIC_RETICLE_NAME: &str = "optic:reticle";

/// Rifle socket the HX-2 mounts on (`vx9_parts.json`).
pub const RIFLE_MOUNT_SOCKET: &str = "OpticMount2";

/// HX-2 sockets in its own frame (+X right, +Y up, -Z forward), metres (`attach_parts.json`).
pub const MOUNT: Vec3 = Vec3::new(0.0, 0.0, 0.0);
pub const OCULAR: Vec3 = Vec3::new(0.0, 0.033, 0.0512);
pub const RETICLE: Vec3 = Vec3::new(0.0, 0.033, 0.0);
pub const OBJECTIVE: Vec3 = Vec3::new(0.0, 0.033, -0.0512);

/// Lens radius and eye relief from `hx2_optic.tres` (the file's value is 0.28 m; the effective value used for the
/// aimed pose may be shorter if the 0.28 m pose fails the W3c crowding check).
pub const LENS_RADIUS_M: f32 = 0.0155;
pub const FILE_EYE_RELIEF_M: f32 = 0.28;
/// Effective eye relief used by the aimed pose (the file's 0.28 m passed D4, so the 0.16 m alternative is not used).
pub const EYE_RELIEF_M: f32 = FILE_EYE_RELIEF_M;

/// Reticle spec: 65 arc-minute ring, 1.8 arc-minute line width, 2 arc-minute dot, colour (1, 0.1, 0.06).
pub const RETICLE_RING_DIAMETER_ARCMIN: f32 = 65.0;
pub const RETICLE_LINE_WIDTH_ARCMIN: f32 = 1.8;
pub const RETICLE_DOT_DIAMETER_ARCMIN: f32 = 2.0;
pub const RETICLE_COLOR: [f32; 3] = [1.0, 0.1, 0.06];
pub const RETICLE_SEGMENTS: usize = 64;
/// Emissive brightness (kilonits) before exposure/tonemap; unlit, so scene lighting does not scale it.
pub const RETICLE_BRIGHTNESS: f32 = 15.5;

/// Parts of the vx9 rifle that are only drawn in the aimed view when an optic is mounted. This is one named
/// list: the rear stock pieces would poke through the eye at 0.28 m eye relief, and the front sight post (plus the
/// front sight housing component of `barrel_assembly`, extracted in `assets.rs`) stands on the optical axis inside
/// the window. All are baked into one separate mesh with `hide_in_ads = true`.
pub const AIM_HIDDEN_RIFLE_PARTS: &[&str] = &["stock_slider", "stock_release_lever", "front_sight_post"];
/// Name of the separate mesh holding `AIM_HIDDEN_RIFLE_PARTS` when an optic is mounted.
pub const AIM_HIDDEN_PART_NAME: &str = "vx9_aim_hidden";

/// One loaded HX-2 optic with its sockets and optic-file data.
#[derive(Clone, Debug)]
pub struct OpticAsset {
    pub model: nocturne_asset::ImportedModel,
    pub mount: Vec3,
    pub ocular: Vec3,
    pub reticle: Vec3,
    pub objective: Vec3,
    pub lens_radius: f32,
    pub eye_relief_file: f32,
    pub reticle_color: [f32; 3],
}

/// Transform that places the optic's own frame in the rifle's gun-local frame: its Mount socket sits on the
/// rifle's `OpticMount2` socket and the axes stay aligned.
pub fn mount_local(rifle_mount: Vec3, optic_mount: Vec3) -> Mat4 {
    Mat4::from_translation(rifle_mount - optic_mount)
}

/// True when the first-person rifle asset carries the mounted HX-2.
pub fn has_optic(asset: &VmAsset) -> bool {
    asset.parts.iter().any(|p| p.name == OPTIC_BODY_NAME)
}

/// Reticle socket position in the rifle frame for a mounted optic.
pub fn reticle_socket_rifle(rifle_mount: Vec3, optic: &OpticAsset) -> Vec3 {
    mount_local(rifle_mount, optic.mount).transform_point3(optic.reticle)
}

/// Distance from the eye to the Reticle plane when the eye sits `eye_relief` behind the Ocular socket along +Z.
pub fn eye_to_reticle(eye_relief: f32) -> f32 {
    (eye_relief + OCULAR.z - RETICLE.z).max(0.02)
}

/// Reticle mesh in its own plane (XY, normal +Z toward the eye), centred on the Reticle socket. Angles are sized
/// from an eye `eye_relief` behind the Ocular socket, so the ring subtends 65 arc-minutes and the dot 2.
pub fn build_reticle_mesh(eye_relief: f32) -> MeshData {
    let d = eye_to_reticle(eye_relief);
    let arcmin = std::f32::consts::PI / (180.0 * 60.0);
    let ring_radius_deg = (RETICLE_RING_DIAMETER_ARCMIN * 0.5) * arcmin;
    let half_width = (RETICLE_LINE_WIDTH_ARCMIN * 0.5) * arcmin;
    let r_in = (ring_radius_deg - half_width).tan() * d;
    let r_out = (ring_radius_deg + half_width).tan() * d;
    let r_dot = (RETICLE_DOT_DIAMETER_ARCMIN * 0.5 * arcmin).tan() * d;

    let mut m = MeshData::default();
    let mut push_vertex = |x: f32, y: f32| -> u32 {
        let i = m.positions.len() as u32;
        m.positions.push([x, y, 0.0]);
        m.normals.push([0.0, 0.0, 1.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push([0.5 + 0.5 * x / r_out.max(1e-6), 0.5 + 0.5 * y / r_out.max(1e-6)]);
        m.colors.push([1.0, 1.0, 1.0, 1.0]);
        i
    };

    // Ring: 64 flat quads (two triangles each), CCW seen from +Z.
    for s in 0..RETICLE_SEGMENTS {
        let a0 = std::f32::consts::TAU * s as f32 / RETICLE_SEGMENTS as f32;
        let a1 = std::f32::consts::TAU * (s + 1) as f32 / RETICLE_SEGMENTS as f32;
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();
        let i0 = push_vertex(r_in * c0, r_in * s0);
        let o0 = push_vertex(r_out * c0, r_out * s0);
        let o1 = push_vertex(r_out * c1, r_out * s1);
        let i1 = push_vertex(r_in * c1, r_in * s1);
        m.indices.extend([i0, o0, o1, i0, o1, i1]);
    }
    // Centre dot: a 16-segment disc, 2 arc-minutes across.
    let dot_segments = 16usize;
    let centre = push_vertex(0.0, 0.0);
    let mut prev = 0u32;
    for s in 0..=dot_segments {
        let a = std::f32::consts::TAU * s as f32 / dot_segments as f32;
        let (sa, ca) = a.sin_cos();
        let cur = push_vertex(r_dot * ca, r_dot * sa);
        if s > 0 {
            m.indices.extend([centre, prev, cur]);
        }
        prev = cur;
    }
    m
}

/// Eye-box opacity of the reticle: full while the weapon's Reticle socket stays within 75 % of the lens radius
/// of the view axis, fading to zero at the window radius (the reticle itself stays on the view axis at infinity).
pub fn eye_box_alpha(weapon_root: Mat4, reticle_socket_rifle: Vec3, lens_radius: f32) -> f32 {
    let v = weapon_root.transform_point3(reticle_socket_rifle);
    if v.z >= -1e-4 || lens_radius <= 1e-6 {
        return 0.0;
    }
    let off = (v.x * v.x + v.y * v.y).sqrt();
    let t = ((off - 0.75 * lens_radius) / (0.25 * lens_radius)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Overall reticle opacity: hidden whenever `aim_blend <= 0.6`, then limited by the optic's eye box.
pub fn reticle_opacity(aim_blend: f32, weapon_root: Mat4, reticle_socket_rifle: Vec3, lens_radius: f32) -> f32 {
    if aim_blend <= 0.6 {
        return 0.0;
    }
    eye_box_alpha(weapon_root, reticle_socket_rifle, lens_radius)
}

fn halton(mut i: u32, base: u32) -> f32 {
    let mut f = 1.0;
    let mut r = 0.0;
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

/// Sub-pixel TAA jitter in image pixels (x right, y down) for a native-resolution 8-frame sequence; mirrors
/// `nocturne_render::passes::taa::jitter_pixels` so the tiny reticle dot can cancel the jitter and stay sample-aligned.
pub fn taa_jitter_pixels(frame_index: u32) -> glam::Vec2 {
    let i = frame_index % 8 + 1;
    glam::Vec2::new(halton(i, 2) - 0.5, halton(i, 3) - 0.5)
}

/// Load `weapons/vx9_attachments/`: the HX-2 glb, its shared 4096 px texture set (downsampled to the renderer's
/// hero limit exactly like the rifle's), its sockets from `attach_parts.json` and the optic data file. Fails if
/// any of those files is missing or malformed so the caller can load the rifle without an optic.
pub fn load_hx2(root: &std::path::Path) -> Result<OpticAsset, String> {
    let dir = root.join("weapons").join("vx9_attachments");
    let mut model = nocturne_asset::load_glb_file(&dir.join("hx2_low.glb")).map_err(|e| format!("hx2_low.glb: {e:?}"))?;
    let sockets_text = std::fs::read_to_string(dir.join("attach_parts.json")).map_err(|e| format!("attach_parts.json: {e}"))?;
    let hx2 = object_after(&sockets_text, "hx2").map_err(|e| format!("attach_parts.json: {e}"))?;
    let sockets = object_after(hx2, "sockets").map_err(|e| format!("attach_parts.json hx2: {e}"))?;
    let mount = array_after(sockets, "Mount").map_err(|e| format!("attach_parts.json hx2: {e}"))?;
    let ocular = array_after(sockets, "Ocular").map_err(|e| format!("attach_parts.json hx2: {e}"))?;
    let reticle = array_after(sockets, "Reticle").map_err(|e| format!("attach_parts.json hx2: {e}"))?;
    let objective = array_after(sockets, "Objective").map_err(|e| format!("attach_parts.json hx2: {e}"))?;
    if (mount - MOUNT).length() > 1e-4 || (ocular - OCULAR).length() > 1e-4 || (reticle - RETICLE).length() > 1e-4 || (objective - OBJECTIVE).length() > 1e-4 {
        return Err("attach_parts.json hx2 sockets do not match the HX-2 optical layout".into());
    }

    let tres_text = std::fs::read_to_string(dir.join("optics").join("hx2_optic.tres")).map_err(|e| format!("hx2_optic.tres: {e}"))?;
    let data = parse_tres(&tres_text)?;
    if data.mount_socket != RIFLE_MOUNT_SOCKET {
        return Err(format!("hx2_optic.tres mounts on '{}', expected '{RIFLE_MOUNT_SOCKET}'", data.mount_socket));
    }

    let tex = dir.join("tex");
    let albedo = crate::assets::load_hero_texture(&tex.join("vx9_albedo.png"), true, false)?;
    let normal = crate::assets::load_hero_texture(&tex.join("vx9_normal.png"), false, true)?;
    let orm = crate::assets::load_hero_texture(&tex.join("vx9_orm.png"), false, false)?;
    if !model.materials.iter().any(|m| m.name.contains("vx9_atlas")) {
        return Err("hx2_low.glb has no vx9_atlas material for its texture set".into());
    }
    nocturne_asset::attach_texture_set(&mut model, Some("vx9_atlas"), Some(albedo), Some(normal), Some(orm));

    Ok(OpticAsset {
        model,
        mount,
        ocular,
        reticle,
        objective,
        lens_radius: data.lens_radius,
        eye_relief_file: data.eye_relief,
        reticle_color: data.reticle_color,
    })
}

/// True for the two glass window parts of the HX-2, which are never drawn (opaque renderer only).
pub fn is_glass_part(name: &str) -> bool {
    name.contains("window_")
}

/// Merge the opaque parts of the mounted optic into one mesh in the optic's own frame (the VmPart local then
/// places it on `OpticMount2`). Returns the merged mesh and the material index its parts share.
pub fn merge_opaque_parts(optic: &OpticAsset) -> Result<(MeshData, usize), String> {
    let mut out = MeshData::default();
    let mut material = None;
    for p in &optic.model.parts {
        if p.mesh.indices.is_empty() || is_glass_part(&p.name) {
            continue;
        }
        if optic.model.materials.get(p.material).map_or(false, |m| m.translucent) {
            continue;
        }
        match material {
            None => material = Some(p.material),
            Some(m) if m == p.material => {}
            Some(_) => return Err(format!("hx2: opaque part '{}' uses a different material than the rest", p.name)),
        }
        let mut tmp = p.mesh.clone();
        tmp.fill_missing();
        out.append(&tmp, &p.local.matrix());
    }
    let material = material.ok_or("hx2: no opaque parts")?;
    if out.indices.is_empty() {
        return Err("hx2: no opaque triangles".into());
    }
    Ok((out, material))
}

struct TresData {
    mount_socket: String,
    lens_radius: f32,
    eye_relief: f32,
    reticle_color: [f32; 3],
}

fn parse_tres(text: &str) -> Result<TresData, String> {
    let mut mount_socket = None;
    let mut lens_radius = None;
    let mut eye_relief = None;
    let mut reticle_color = None;
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "mount_socket" => mount_socket = Some(v.trim_matches('&').trim_matches('"').to_string()),
            "lens_radius_m" => lens_radius = v.parse::<f32>().ok(),
            "eye_relief_m" => eye_relief = v.parse::<f32>().ok(),
            "reticle_color" => reticle_color = parse_color(v),
            _ => {}
        }
    }
    Ok(TresData {
        mount_socket: mount_socket.ok_or("hx2_optic.tres: mount_socket missing")?,
        lens_radius: lens_radius.ok_or("hx2_optic.tres: lens_radius_m missing")?,
        eye_relief: eye_relief.ok_or("hx2_optic.tres: eye_relief_m missing")?,
        reticle_color: reticle_color.unwrap_or(RETICLE_COLOR),
    })
}

fn parse_color(v: &str) -> Option<[f32; 3]> {
    let inner = v.trim().strip_prefix("Color(")?.strip_suffix(')')?;
    let nums: Vec<f32> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (nums.len() >= 3).then(|| [nums[0], nums[1], nums[2]])
}

/// Extract the balanced `{...}` object following `"key"` in a JSON text. Focused on the fixed structure of
/// `attach_parts.json`, but string-aware and bounds-checked so a damaged file returns an error, not a panic.
fn object_after<'a>(text: &'a str, key: &str) -> Result<&'a str, String> {
    let pat = format!("\"{key}\"");
    let idx = text.find(&pat).ok_or_else(|| format!("no \"{key}\" object"))?;
    let after = &text[idx + pat.len()..];
    let open = after.find('{').ok_or_else(|| format!("\"{key}\" has no object"))?;
    let bytes = after.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escape = false;
    for (j, &b) in bytes.iter().enumerate().skip(open) {
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(&after[open..=j]);
                }
            }
            _ => {}
        }
    }
    Err(format!("\"{key}\" object is truncated"))
}

/// Extract the first 3-number `[...]` array following `"key"`.
fn array_after(text: &str, key: &str) -> Result<Vec3, String> {
    let pat = format!("\"{key}\"");
    let idx = text.find(&pat).ok_or_else(|| format!("no \"{key}\" socket"))?;
    let after = &text[idx + pat.len()..];
    let open = after.find('[').ok_or_else(|| format!("\"{key}\" socket has no array"))?;
    let close = after[open..].find(']').ok_or_else(|| format!("\"{key}\" socket array is truncated"))? + open;
    let nums: Vec<f32> = after[open + 1..close].split(',').map(|x| x.trim().parse::<f32>().map_err(|_| format!("\"{key}\" socket has a bad number"))).collect::<Result<_, _>>()?;
    if nums.len() < 3 {
        return Err(format!("\"{key}\" socket needs 3 numbers"));
    }
    Ok(Vec3::new(nums[0], nums[1], nums[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optic_files_match_the_hardcoded_sockets_and_spec() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets");
        let optic = load_hx2(&root).expect("load hx2 from workspace assets");
        assert!((optic.mount - MOUNT).length() < 1e-6);
        assert!((optic.ocular - OCULAR).length() < 1e-6);
        assert!((optic.reticle - RETICLE).length() < 1e-6);
        assert!((optic.objective - OBJECTIVE).length() < 1e-6);
        assert!((optic.lens_radius - LENS_RADIUS_M).abs() < 1e-6);
        assert!((optic.eye_relief_file - FILE_EYE_RELIEF_M).abs() < 1e-6);
        assert!((optic.reticle_color[0] - RETICLE_COLOR[0]).abs() < 1e-6 && (optic.reticle_color[1] - RETICLE_COLOR[1]).abs() < 1e-6 && (optic.reticle_color[2] - RETICLE_COLOR[2]).abs() < 1e-6);
        let (mesh, _) = merge_opaque_parts(&optic).expect("merge opaque optic parts");
        // 1458 triangles in the model, minus the 24 glass triangles.
        assert_eq!(mesh.triangle_count(), 1458 - 24, "opaque optic triangles");
        for name in ["window_rear", "window_front"] {
            assert!(optic.model.parts.iter().any(|p| p.name.ends_with(name)), "glass part {name} present in glb");
        }
    }

    #[test]
    fn reticle_mesh_has_64_segment_ring_and_dot() {
        let m = build_reticle_mesh(EYE_RELIEF_M);
        assert_eq!(m.indices.len() / 3, RETICLE_SEGMENTS * 2 + 16);
        assert!(m.positions.len() > RETICLE_SEGMENTS * 2);
    }
}
