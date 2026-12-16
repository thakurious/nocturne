//! A scene of mesh instances with a tree over their world-space boxes.

use crate::bvh::{box_entry, build, safe_inv, MeshBvh, Node, MAX_DEPTH};
use glam::{Mat4, Vec3};

/// One placed mesh.
#[derive(Clone, Copy, Debug)]
pub struct Instance {
    /// Index into the mesh list given to [`Scene::build`].
    pub mesh: u32,
    /// Places the mesh in the world. Must be affine and invertible (rotation, translation, any non-zero scale).
    pub world_from_local: Mat4,
    /// Whatever the caller wants back on a hit: a material index, an object id.
    pub tag: u32,
}

/// Closest hit of a ray with the scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub t: f32,
    /// Index into the instance list given to [`Scene::build`].
    pub instance: u32,
    pub tag: u32,
    /// Triangle index within the instance's mesh, and barycentric weights of its second and third corner.
    pub tri: u32,
    pub u: f32,
    pub v: f32,
    /// Unit geometric normal in world space, turned to face the ray's origin.
    pub normal: Vec3,
    /// True when the ray struck the back of the triangle (by winding order). Many back-face hits from one point
    /// usually mean that point is inside solid geometry.
    pub back_face: bool,
}

pub struct Scene {
    meshes: Vec<MeshBvh>,
    /// Instances in leaf order, with the inverse transform ready for rays.
    inst: Vec<(Instance, Mat4, u32)>,
    nodes: Vec<Node>,
}

impl Scene {
    /// Instances that reference a missing or empty mesh, or whose transform cannot be inverted, are left out.
    pub fn build(meshes: Vec<MeshBvh>, instances: &[Instance]) -> Self {
        let mut kept: Vec<(Instance, Mat4, u32)> = Vec::with_capacity(instances.len());
        let mut boxes = Vec::with_capacity(instances.len());
        for (i, ins) in instances.iter().enumerate() {
            let Some(m) = meshes.get(ins.mesh as usize) else { continue };
            let det = ins.world_from_local.determinant();
            if m.triangle_count() == 0 || !det.is_finite() || det.abs() < 1e-12 {
                continue;
            }
            let (mn, mx) = m.bounds();
            let (mut wmn, mut wmx) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            for c in 0..8 {
                let p = Vec3::new(if c & 1 == 0 { mn.x } else { mx.x }, if c & 2 == 0 { mn.y } else { mx.y }, if c & 4 == 0 { mn.z } else { mx.z });
                let w = ins.world_from_local.transform_point3(p);
                wmn = wmn.min(w);
                wmx = wmx.max(w);
            }
            if !(wmn.is_finite() && wmx.is_finite()) {
                continue;
            }
            kept.push((*ins, ins.world_from_local.inverse(), i as u32));
            boxes.push((wmn, wmx));
        }
        let (nodes, order) = build(&boxes);
        let inst = order.iter().map(|&i| kept[i as usize]).collect();
        Self { meshes, inst, nodes }
    }

    pub fn instance_count(&self) -> usize {
        self.inst.len()
    }

    pub fn triangle_count(&self) -> u64 {
        self.inst.iter().map(|(i, _, _)| self.meshes[i.mesh as usize].triangle_count() as u64).sum()
    }

    /// World-space box around everything (`min`, `max`); both zero when the scene is empty.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        if self.inst.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { (self.nodes[0].min, self.nodes[0].max) }
    }

    /// Closest hit with `tmin < t < tmax`.
    pub fn intersect(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> Option<Hit> {
        self.traverse(o, d, tmin, tmax, false)
    }

    /// True when anything blocks the ray between `tmin` and `tmax`.
    pub fn occluded(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> bool {
        self.traverse(o, d, tmin, tmax, true).is_some()
    }

    fn traverse(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32, any: bool) -> Option<Hit> {
        if self.inst.is_empty() || !(o.is_finite() && d.is_finite()) {
            return None;
        }
        let inv = safe_inv(d);
        let mut best = tmax;
        let mut out: Option<Hit> = None;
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
                    let (ins, local_from_world, index) = &self.inst[k as usize];
                    let mesh = &self.meshes[ins.mesh as usize];
                    // The direction is NOT renormalised, so `t` means the same in both spaces.
                    let lo = local_from_world.transform_point3(o);
                    let ld = local_from_world.transform_vector3(d);
                    if any {
                        if mesh.occluded(lo, ld, tmin, best) {
                            return Some(Hit { t: best, instance: *index, tag: ins.tag, tri: 0, u: 0.0, v: 0.0, normal: Vec3::Y, back_face: false });
                        }
                    } else if let Some((h, n_local)) = mesh.intersect(lo, ld, tmin, best) {
                        best = h.t;
                        // Normals transform with the inverse transpose of the placing matrix. That keeps the normal on
                        // the mesh's outer side even under a mirroring transform, so no sign fix is needed.
                        let nw = local_from_world.transpose().transform_vector3(n_local).normalize_or_zero();
                        let back = nw.dot(d) > 0.0;
                        out = Some(Hit { t: h.t, instance: *index, tag: ins.tag, tri: h.tri, u: h.u, v: h.v, normal: if back { -nw } else { nw }, back_face: back });
                    }
                }
            } else {
                let (l, r) = (n.a, n.a + 1);
                let (nl, nr) = (&self.nodes[l as usize], &self.nodes[r as usize]);
                let tl = box_entry(o, inv, nl.min, nl.max, tmin, best);
                let tr = box_entry(o, inv, nr.min, nr.max, tmin, best);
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
