use nocturne_asset::*;
fn main() {
    let path = std::env::args().nth(1).expect("path");
    let m = load_glb_file(std::path::Path::new(&path)).unwrap();
    println!("model {} parts {} materials {} warnings {:?}", m.name, m.parts.len(), m.materials.len(), m.warnings);
    for (i, mat) in m.materials.iter().enumerate() {
        println!("mat {i} {:<22} base {:?} m {:.2} r {:.2} em {:?} tex a:{} n:{} o:{} translucent {}", mat.name, mat.base_color, mat.metallic, mat.roughness, mat.emissive, mat.albedo.is_some(), mat.normal.is_some(), mat.orm.is_some(), mat.translucent);
    }
    for p in &m.parts {
        let (mut lo, mut hi) = (glam::Vec3::splat(1e9), glam::Vec3::splat(-1e9));
        for q in &p.mesh.positions { let v = glam::Vec3::from_array(*q); lo = lo.min(v); hi = hi.max(v); }
        if p.name == "vx9" { for (n, lo, hi) in components(&p.mesh).iter().take(40) { println!("   component tris {:>6} {:.3?}..{:.3?}", n, lo, hi); } }
        println!("part {:<26} mat {} tris {:>6} uv {} local {:?} bounds {:.3?}..{:.3?}", p.name, p.material, p.mesh.indices.len()/3, !p.mesh.uvs.is_empty(), p.local.pos, lo, hi);
    }
}

#[allow(dead_code)]
fn components(m: &nocturne_core::MeshData) -> Vec<(usize, glam::Vec3, glam::Vec3)> {
    use std::collections::HashMap;
    let key = |p: [f32; 3]| ((p[0] * 1e4).round() as i64, (p[1] * 1e4).round() as i64, (p[2] * 1e4).round() as i64);
    let mut id: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut parent: Vec<usize> = Vec::new();
    fn find(p: &mut Vec<usize>, mut x: usize) -> usize { while p[x] != x { p[x] = p[p[x]]; x = p[x]; } x }
    let vid: Vec<usize> = m.positions.iter().map(|p| { let k = key(*p); *id.entry(k).or_insert_with(|| { parent.push(parent.len()); parent.len() - 1 }) }).collect();
    for t in m.indices.chunks(3) { let (a, b, c) = (vid[t[0] as usize], vid[t[1] as usize], vid[t[2] as usize]); let ra = find(&mut parent, a); let rb = find(&mut parent, b); parent[rb] = ra; let rc = find(&mut parent, c); let ra = find(&mut parent, a); parent[rc] = ra; }
    let mut comp: HashMap<usize, (usize, glam::Vec3, glam::Vec3)> = HashMap::new();
    for t in m.indices.chunks(3) {
        let r = find(&mut parent, vid[t[0] as usize]);
        let e = comp.entry(r).or_insert((0, glam::Vec3::splat(1e9), glam::Vec3::splat(-1e9)));
        e.0 += 1;
        for k in 0..3 { let v = glam::Vec3::from_array(m.positions[t[k] as usize]); e.1 = e.1.min(v); e.2 = e.2.max(v); }
    }
    let mut v: Vec<_> = comp.into_values().collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v
}
