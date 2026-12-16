//! Round-trip verification: load exported hero .glb files through
//! nocturne_asset::load_glb_file and assert skins, joints, inverse bind
//! matrices, per-vertex skin data and embedded PBR textures are present.

use std::path::Path;

use nocturne_asset::load_glb_file;

fn mat_finite(m: &[f32; 16]) -> bool {
    m.iter().all(|v| v.is_finite())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: nocturne_hero_roundtrip <file.glb>...");
        std::process::exit(2);
    }
    let mut failed = false;
    for path in &args {
        let p = Path::new(path);
        match load_glb_file(p) {
            Ok(model) => {
                let verts: usize = model.parts.iter().map(|part| part.mesh.positions.len()).sum();
                let tris = nocturne_asset::triangle_count(&model);
                let bounds = nocturne_asset::model_bounds(&model);
                let skins = model.skins.len();
                let joint_count: usize = model.skins.iter().map(|s| s.joints.len()).sum();
                let socket_count: usize = model.skins.iter().map(|s| s.sockets.len()).sum();
                let ibm_ok = model
                    .skins
                    .iter()
                    .all(|s| s.joints.iter().all(|j| mat_finite(&j.inverse_bind.to_cols_array())));
                let ibm_non_identity = model
                    .skins
                    .iter()
                    .any(|s| s.joints.iter().any(|j| {
                        let c = j.inverse_bind.to_cols_array();
                        c.iter().enumerate().any(|(i, v)| {
                            let id = if i % 5 == 0 { 1.0 } else { 0.0 };
                            (v - id).abs() > 1e-4
                        })
                    }));
                let skin_data_parts = model.parts.iter().filter(|p| p.skin_data.is_some()).count();
                let mut weights_ok = true;
                let mut max_inf = 0usize;
                for part in &model.parts {
                    if let Some(sd) = &part.skin_data {
                        if sd.weights.len() != part.mesh.positions.len() || sd.joints.len() != part.mesh.positions.len() {
                            weights_ok = false;
                            continue;
                        }
                        for w in &sd.weights {
                            let sum: f32 = w.iter().sum();
                            if (sum - 1.0).abs() > 1e-4 {
                                weights_ok = false;
                            }
                            max_inf = max_inf.max(w.iter().filter(|v| **v > 1e-6).count());
                        }
                    }
                }
                let mut pbr_ok = !model.materials.is_empty();
                let mut mat_desc = Vec::new();
                let mut albedo_dims = Vec::new();
                for m in &model.materials {
                    let has_all = m.albedo.is_some() && m.normal.is_some() && m.orm.is_some();
                    if !has_all {
                        pbr_ok = false;
                    }
                    if let Some(a) = &m.albedo {
                        albedo_dims.push(format!("{}x{}", a.width, a.height));
                    }
                    mat_desc.push(format!(
                        "{{\"name\":\"{}\",\"albedo\":{},\"normal\":{},\"orm\":{},\"double_sided\":{},\"emissive\":[{:.3},{:.3},{:.3}]}}",
                        m.name,
                        m.albedo.is_some(),
                        m.normal.is_some(),
                        m.orm.is_some(),
                        m.double_sided,
                        m.emissive[0],
                        m.emissive[1],
                        m.emissive[2],
                    ));
                }
                let parts_desc: Vec<String> = model
                    .parts
                    .iter()
                    .map(|part| {
                        format!(
                            "{{\"name\":\"{}\",\"verts\":{},\"tris\":{},\"skinned\":{},\"material\":{}}}",
                            part.name,
                            part.mesh.positions.len(),
                            part.mesh.triangle_count(),
                            part.skin_data.is_some(),
                            part.material
                        )
                    })
                    .collect();
                let sockets_desc: Vec<String> = model
                    .skins
                    .iter()
                    .flat_map(|s| s.sockets.iter())
                    .map(|s| format!("\"{}\"", s.name))
                    .collect();
                let ok = skins > 0
                    && joint_count > 0
                    && socket_count > 0
                    && ibm_ok
                    && (ibm_non_identity || joint_count == 1)
                    && skin_data_parts == model.parts.len()
                    && weights_ok
                    && max_inf <= 4
                    && pbr_ok
                    && verts > 0
                    && tris > 0;
                if !ok {
                    failed = true;
                }
                println!(
                    "ROUNDTRIP_JSON {{\"file\":\"{}\",\"ok\":{},\"vertices\":{},\"triangles\":{},\"parts\":{},\"materials\":{},\"skins\":{},\"joints\":{},\"sockets\":{},\"socket_names\":[{}],\"inverse_bind_finite\":{},\"inverse_bind_non_identity\":{},\"skinned_parts\":{},\"weights_normalized\":{},\"max_influences\":{},\"pbr_textures_complete\":{},\"warnings\":{},\"bounds_min\":[{:.4},{:.4},{:.4}],\"bounds_max\":[{:.4},{:.4},{:.4}],\"texture_sizes\":{},\"material_details\":[{}],\"part_details\":[{}]}}",
                    p.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                    ok,
                    verts,
                    tris,
                    model.parts.len(),
                    model.materials.len(),
                    skins,
                    joint_count,
                    socket_count,
                    sockets_desc.join(","),
                    ibm_ok,
                    ibm_non_identity,
                    skin_data_parts,
                    weights_ok,
                    max_inf,
                    pbr_ok,
                    model.warnings.len(),
                    bounds.min.x, bounds.min.y, bounds.min.z,
                    bounds.max.x, bounds.max.y, bounds.max.z,
                    format!("[\"{}\"]", albedo_dims.join("\",\"")),
                    mat_desc.join(","),
                    parts_desc.join(","),
                );
                if !model.warnings.is_empty() {
                    eprintln!("warnings for {}: {:?}", path, model.warnings);
                }
            }
            Err(e) => {
                failed = true;
                println!("ROUNDTRIP_JSON {{\"file\":\"{}\",\"ok\":false,\"error\":\"{}\"}}", path, e.to_string().replace('"', "'"));
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
