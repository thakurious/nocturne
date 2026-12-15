//! meshkit::ao: bake vertex ambient occlusion into colour alpha using hemisphere rays against the mesh's own
//! triangles (small median-split BVH). alpha = 1 means open. Deterministic (hash-seeded ray rotation).

use glam::Vec3;
use nocturne_core::MeshData;

struct Tri {
    a: Vec3,
    e1: Vec3,
    e2: Vec3,
}

struct Node {
    min: Vec3,
    max: Vec3,
    left: u32,
    right: u32, // for leaves: first/count packed in left/right
    leaf: bool,
}

struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
    tris: Vec<Tri>,
}

fn build(tris: &[Tri]) -> Bvh {
    let mut b = Bvh { nodes: vec![], order: (0..tris.len() as u32).collect(), tris: tris.iter().map(|t| Tri { a: t.a, e1: t.e1, e2: t.e2 }).collect() };
    let centers: Vec<Vec3> = tris.iter().map(|t| t.a + (t.e1 + t.e2) / 3.0).collect();
    let n = tris.len();
    if n > 0 {
        let mut order = std::mem::take(&mut b.order);
        rec(&mut b, tris, &centers, &mut order, 0, n);
        b.order = order;
    }
    b
}

fn rec(b: &mut Bvh, tris: &[Tri], centers: &[Vec3], order: &mut [u32], lo: usize, hi: usize) -> u32 {
    let mut mn = Vec3::splat(f32::INFINITY);
    let mut mx = Vec3::splat(f32::NEG_INFINITY);
    for &i in &order[lo..hi] {
        let t = &tris[i as usize];
        for p in [t.a, t.a + t.e1, t.a + t.e2] {
            mn = mn.min(p);
            mx = mx.max(p);
        }
    }
    let id = b.nodes.len() as u32;
    b.nodes.push(Node { min: mn, max: mx, left: 0, right: 0, leaf: false });
    if hi - lo <= 4 {
        b.nodes[id as usize].leaf = true;
        b.nodes[id as usize].left = lo as u32;
        b.nodes[id as usize].right = hi as u32;
        return id;
    }
    let ext = mx - mn;
    let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
    order[lo..hi].sort_by(|&p, &q| centers[p as usize][axis].partial_cmp(&centers[q as usize][axis]).unwrap_or(std::cmp::Ordering::Equal));
    let mid = (lo + hi) / 2;
    let l = rec(b, tris, centers, order, lo, mid);
    let r = rec(b, tris, centers, order, mid, hi);
    b.nodes[id as usize].left = l;
    b.nodes[id as usize].right = r;
    id
}

fn hit_box(o: Vec3, inv: Vec3, mn: Vec3, mx: Vec3, tmax: f32) -> bool {
    let t1 = (mn - o) * inv;
    let t2 = (mx - o) * inv;
    let tn = t1.min(t2).max_element();
    let tf = t2.max(t1).min_element();
    tf >= tn.max(0.0) && tn <= tmax
}

fn hit_tri(o: Vec3, d: Vec3, t: &Tri, tmax: f32) -> Option<f32> {
    let p = d.cross(t.e2);
    let det = t.e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - t.a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(t.e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let tt = t.e2.dot(q) * inv;
    if tt > 1e-4 && tt < tmax {
        Some(tt)
    } else {
        None
    }
}

impl Bvh {
    fn occluded(&self, o: Vec3, d: Vec3, tmax: f32) -> Option<f32> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = Vec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
        let mut stack = [0u32; 64];
        let mut sp = 1;
        stack[0] = 0;
        let mut best: Option<f32> = None;
        while sp > 0 {
            sp -= 1;
            let nd = &self.nodes[stack[sp] as usize];
            let lim = best.unwrap_or(tmax);
            if !hit_box(o, inv, nd.min, nd.max, lim) {
                continue;
            }
            if nd.leaf {
                for k in nd.left..nd.right {
                    let t = &self.tris[self.order[k as usize] as usize];
                    if let Some(h) = hit_tri(o, d, t, best.unwrap_or(tmax)) {
                        best = Some(h);
                    }
                }
            } else if sp + 2 <= 64 {
                stack[sp] = nd.left;
                stack[sp + 1] = nd.right;
                sp += 2;
            }
        }
        best
    }
}

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}

pub fn bake(m: &mut MeshData, rays: usize, max_dist: f32, strength: f32) {
    let tris: Vec<Tri> = m
        .indices
        .chunks_exact(3)
        .map(|t| {
            let a = Vec3::from_array(m.positions[t[0] as usize]);
            let b = Vec3::from_array(m.positions[t[1] as usize]);
            let c = Vec3::from_array(m.positions[t[2] as usize]);
            Tri { a, e1: b - a, e2: c - a }
        })
        .collect();
    let bvh = build(&tris);
    let rays = rays.max(4);
    for i in 0..m.positions.len() {
        let p = Vec3::from_array(m.positions[i]);
        let n = Vec3::from_array(m.normals[i]);
        let a = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let t = n.cross(a).normalize();
        let b = n.cross(t);
        let rot = hash(i as u32 ^ 0x9e37) as f32 / u32::MAX as f32 * std::f32::consts::TAU;
        let mut occ = 0.0;
        for k in 0..rays {
            // cosine-weighted fibonacci hemisphere
            let u = (k as f32 + 0.5) / rays as f32;
            let phi = k as f32 * 2.399963 + rot;
            let r = u.sqrt();
            let (x, y, z) = (r * phi.cos(), r * phi.sin(), (1.0 - u).sqrt());
            let d = (t * x + b * y + n * z).normalize();
            if let Some(h) = bvh.occluded(p + n * 0.003, d, max_dist) {
                occ += 1.0 - 0.5 * (h / max_dist);
            }
        }
        let ao = 1.0 - strength * (occ / rays as f32);
        m.colors[i][3] = (m.colors[i][3] * ao).clamp(0.0, 1.0);
    }
}
