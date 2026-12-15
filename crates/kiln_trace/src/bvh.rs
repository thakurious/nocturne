//! Bounding-volume hierarchy: the builder (shared by meshes and scenes) and the per-mesh triangle tree.

use glam::Vec3;

/// One tree node, 32 bytes. `count == 0`: interior, children are `a` and `a + 1`. Otherwise a leaf holding
/// `count` primitives starting at `a` in the reordered primitive list.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Node {
    pub min: Vec3,
    pub a: u32,
    pub max: Vec3,
    pub count: u32,
}

const BINS: usize = 12;
const LEAF_MAX: usize = 4;
/// Deepest traversal stack ever needed: the builder never makes a tree deeper than this.
pub(crate) const MAX_DEPTH: usize = 62;

fn area(min: Vec3, max: Vec3) -> f32 {
    let e = (max - min).max(Vec3::ZERO);
    e.x * e.y + e.y * e.z + e.z * e.x
}

/// Build a tree over boxes with the binned surface-area heuristic. Returns the nodes (root = 0) and the order in
/// which leaves reference the input boxes. Deterministic: the same input always gives the same tree.
pub(crate) fn build(boxes: &[(Vec3, Vec3)]) -> (Vec<Node>, Vec<u32>) {
    let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
    let mut nodes = Vec::with_capacity(boxes.len().max(1) * 2);
    if boxes.is_empty() {
        nodes.push(Node { min: Vec3::ZERO, a: 0, max: Vec3::ZERO, count: 0 });
        return (nodes, order);
    }
    let cent: Vec<Vec3> = boxes.iter().map(|b| (b.0 + b.1) * 0.5).collect();
    nodes.push(Node { min: Vec3::ZERO, a: 0, max: Vec3::ZERO, count: 0 });
    // Explicit work list instead of recursion: (node index, lo, hi, depth).
    let mut work = vec![(0u32, 0usize, boxes.len(), 0usize)];
    while let Some((ni, lo, hi, depth)) = work.pop() {
        let (mut mn, mut mx) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        let (mut cmn, mut cmx) = (mn, mx);
        for &i in &order[lo..hi] {
            let b = boxes[i as usize];
            mn = mn.min(b.0);
            mx = mx.max(b.1);
            cmn = cmn.min(cent[i as usize]);
            cmx = cmx.max(cent[i as usize]);
        }
        let n = hi - lo;
        let leaf = |nodes: &mut Vec<Node>| nodes[ni as usize] = Node { min: mn, a: lo as u32, max: mx, count: n as u32 };
        if n <= LEAF_MAX || depth >= MAX_DEPTH - 1 {
            leaf(&mut nodes);
            continue;
        }
        // Best split over the three axes: bin the centroids, sweep for the cheapest (area x count) partition.
        let mut best = (f32::INFINITY, 0usize, 0usize);
        for axis in 0..3 {
            let (c0, c1) = (cmn[axis], cmx[axis]);
            if c1 - c0 < 1e-9 {
                continue;
            }
            let scale = BINS as f32 / (c1 - c0);
            let mut bin_n = [0u32; BINS];
            let mut bin_b = [(Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)); BINS];
            for &i in &order[lo..hi] {
                let k = (((cent[i as usize][axis] - c0) * scale) as usize).min(BINS - 1);
                bin_n[k] += 1;
                bin_b[k].0 = bin_b[k].0.min(boxes[i as usize].0);
                bin_b[k].1 = bin_b[k].1.max(boxes[i as usize].1);
            }
            let mut right_cost = [0f32; BINS];
            let (mut rb, mut rn) = ((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), 0u32);
            for k in (1..BINS).rev() {
                rb = (rb.0.min(bin_b[k].0), rb.1.max(bin_b[k].1));
                rn += bin_n[k];
                right_cost[k] = if rn == 0 { f32::INFINITY } else { area(rb.0, rb.1) * rn as f32 };
            }
            let (mut lb, mut ln) = ((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), 0u32);
            for k in 0..BINS - 1 {
                lb = (lb.0.min(bin_b[k].0), lb.1.max(bin_b[k].1));
                ln += bin_n[k];
                if ln == 0 {
                    continue;
                }
                let cost = area(lb.0, lb.1) * ln as f32 + right_cost[k + 1];
                if cost < best.0 {
                    best = (cost, axis, k + 1);
                }
            }
        }
        let mid = if best.0.is_finite() {
            let (axis, split) = (best.1, best.2);
            let (c0, c1) = (cmn[axis], cmx[axis]);
            let scale = BINS as f32 / (c1 - c0);
            // Partition in place: everything in bins below `split` goes left.
            let (mut i, mut j) = (lo, hi);
            while i < j {
                let k = (((cent[order[i] as usize][axis] - c0) * scale) as usize).min(BINS - 1);
                if k < split {
                    i += 1;
                } else {
                    j -= 1;
                    order.swap(i, j);
                }
            }
            i
        } else {
            lo // every centroid coincides: fall through to the median split below
        };
        let mid = if mid == lo || mid == hi {
            // No useful split (all centroids equal). Halve the range so the tree still has bounded leaves.
            if n <= 16 {
                leaf(&mut nodes);
                continue;
            }
            lo + n / 2
        } else {
            mid
        };
        let child = nodes.len() as u32;
        nodes.push(Node { min: Vec3::ZERO, a: 0, max: Vec3::ZERO, count: 0 });
        nodes.push(Node { min: Vec3::ZERO, a: 0, max: Vec3::ZERO, count: 0 });
        nodes[ni as usize] = Node { min: mn, a: child, max: mx, count: 0 };
        work.push((child + 1, mid, hi, depth + 1));
        work.push((child, lo, mid, depth + 1));
    }
    (nodes, order)
}

/// Reciprocal of a ray direction that is safe to multiply with: zero components become a huge finite number, so
/// the slab test below never produces NaN.
#[inline]
pub(crate) fn safe_inv(d: Vec3) -> Vec3 {
    let f = |x: f32| if x.abs() < 1e-20 { 1e20f32.copysign(if x == 0.0 { 1.0 } else { x }) } else { 1.0 / x };
    Vec3::new(f(d.x), f(d.y), f(d.z))
}

/// Distance at which the ray enters the box, or infinity when it misses or the box lies beyond `tmax`.
#[inline]
pub(crate) fn box_entry(o: Vec3, inv: Vec3, mn: Vec3, mx: Vec3, tmin: f32, tmax: f32) -> f32 {
    let t0 = (mn - o) * inv;
    let t1 = (mx - o) * inv;
    let near = t0.min(t1).max_element().max(tmin);
    let far = t0.max(t1).min_element().min(tmax);
    if near <= far { near } else { f32::INFINITY }
}

/// Result of a ray against one mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshHit {
    pub t: f32,
    /// Index of the triangle in the mesh's index buffer (triangle `i` uses indices `3i..3i+3`).
    pub tri: u32,
    /// Barycentric weights of the second and third corner.
    pub u: f32,
    pub v: f32,
}

/// Triangle tree for one mesh, in the mesh's own space.
#[derive(Clone, Debug)]
pub struct MeshBvh {
    nodes: Vec<Node>,
    /// Triangles in leaf order: corner 0, edge to corner 1, edge to corner 2 (the form the intersection test wants).
    tris: Vec<[Vec3; 3]>,
    tri_ids: Vec<u32>,
    min: Vec3,
    max: Vec3,
}

impl MeshBvh {
    /// Build from an indexed triangle list. Triangles that reference a missing vertex or contain a non-finite
    /// position are skipped (they can never be hit).
    pub fn build(positions: &[[f32; 3]], indices: &[u32]) -> Self {
        let mut src: Vec<([Vec3; 3], u32)> = Vec::with_capacity(indices.len() / 3);
        for (i, c) in indices.chunks_exact(3).enumerate() {
            let get = |k: u32| positions.get(k as usize).map(|p| Vec3::from_array(*p));
            if let (Some(a), Some(b), Some(c)) = (get(c[0]), get(c[1]), get(c[2])) {
                if a.is_finite() && b.is_finite() && c.is_finite() {
                    src.push(([a, b, c], i as u32));
                }
            }
        }
        let boxes: Vec<(Vec3, Vec3)> = src.iter().map(|(t, _)| (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]))).collect();
        let (nodes, order) = build(&boxes);
        let tris = order.iter().map(|&i| { let t = src[i as usize].0; [t[0], t[1] - t[0], t[2] - t[0]] }).collect();
        let tri_ids = order.iter().map(|&i| src[i as usize].1).collect();
        let (min, max) = if src.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { (nodes[0].min, nodes[0].max) };
        Self { nodes, tris, tri_ids, min, max }
    }

    pub fn triangle_count(&self) -> usize {
        self.tris.len()
    }

    /// Bounding box in mesh space (`min`, `max`). Both zero for an empty mesh.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        (self.min, self.max)
    }

    #[inline]
    fn hit_tri(t: &[Vec3; 3], o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> Option<(f32, f32, f32)> {
        // Moller-Trumbore, double-sided.
        let p = d.cross(t[2]);
        let det = t[1].dot(p);
        if det.abs() < 1e-20 {
            return None;
        }
        let inv = 1.0 / det;
        let s = o - t[0];
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        let q = s.cross(t[1]);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            return None;
        }
        let tt = t[2].dot(q) * inv;
        if tt > tmin && tt < tmax { Some((tt, u, v)) } else { None }
    }

    /// Closest hit with `tmin < t < tmax`, plus the unnormalised mesh-space normal of the triangle hit.
    pub fn intersect(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> Option<(MeshHit, Vec3)> {
        self.traverse(o, d, tmin, tmax, false)
    }

    /// True when anything lies between `tmin` and `tmax`. Stops at the first hit, so it is faster than `intersect`.
    pub fn occluded(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> bool {
        self.traverse(o, d, tmin, tmax, true).is_some()
    }

    fn traverse(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32, any: bool) -> Option<(MeshHit, Vec3)> {
        if self.tris.is_empty() {
            return None;
        }
        let inv = safe_inv(d);
        let mut best = tmax;
        let mut out = None;
        if box_entry(o, inv, self.nodes[0].min, self.nodes[0].max, tmin, best) == f32::INFINITY {
            return None;
        }
        let mut stack = [0u32; MAX_DEPTH + 2];
        let mut sp = 0usize;
        let mut ni = 0u32;
        loop {
            let n = &self.nodes[ni as usize];
            if n.count > 0 {
                for k in n.a..n.a + n.count {
                    let t = &self.tris[k as usize];
                    if let Some((tt, u, v)) = Self::hit_tri(t, o, d, tmin, best) {
                        best = tt;
                        out = Some((MeshHit { t: tt, tri: self.tri_ids[k as usize], u, v }, t[1].cross(t[2])));
                        if any {
                            return out;
                        }
                    }
                }
            } else {
                let (l, r) = (n.a, n.a + 1);
                let (nl, nr) = (&self.nodes[l as usize], &self.nodes[r as usize]);
                let tl = box_entry(o, inv, nl.min, nl.max, tmin, best);
                let tr = box_entry(o, inv, nr.min, nr.max, tmin, best);
                // Visit the nearer child first so the farther one is often culled by the hit found in the nearer.
                let (near, far, tfar) = if tl <= tr { (l, r, tr) } else { (r, l, tl) };
                if tl.min(tr) < f32::INFINITY {
                    if tfar < f32::INFINITY {
                        stack[sp] = far;
                        sp += 1;
                    }
                    ni = near;
                    continue;
                }
            }
            if sp == 0 {
                return out;
            }
            sp -= 1;
            ni = stack[sp];
        }
    }
}
