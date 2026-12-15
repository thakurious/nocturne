//! Dynamic AABB tree (incremental SAH insertion + AVL rotations).
//!
//! Broadphase choice: a fat-AABB dynamic tree. Bodies span ~0.1 m to ~4 m, the world is unbounded in
//! practice (debris flies far), and the same structure serves ray/shape queries; a grid or SAP would need
//! tuning per size class. Sleeping bodies stay in the tree and cost nothing per step; only awake bodies
//! re-insert (when they leave their fat box) and query.

use nocturne_core::Aabb;
use glam::Vec3;

const NULL: i32 = -1;

#[derive(Clone)]
struct Node {
    aabb: Aabb,
    parent: i32, // also free-list link
    left: i32,
    right: i32,
    height: i32,
    data: u32,
}

#[derive(Clone)]
pub struct DynTree {
    nodes: Vec<Node>,
    root: i32,
    free: i32,
}

#[inline]
fn area(a: &Aabb) -> f32 {
    let d = a.max - a.min;
    2.0 * (d.x * d.y + d.y * d.z + d.z * d.x)
}

impl Default for DynTree {
    fn default() -> Self {
        Self::new()
    }
}

impl DynTree {
    pub fn new() -> Self {
        Self { nodes: Vec::new(), root: NULL, free: NULL }
    }

    fn alloc(&mut self) -> i32 {
        if self.free != NULL {
            let i = self.free;
            self.free = self.nodes[i as usize].parent;
            self.nodes[i as usize] =
                Node { aabb: Aabb::EMPTY, parent: NULL, left: NULL, right: NULL, height: 0, data: 0 };
            i
        } else {
            self.nodes.push(Node { aabb: Aabb::EMPTY, parent: NULL, left: NULL, right: NULL, height: 0, data: 0 });
            self.nodes.len() as i32 - 1
        }
    }
    fn release(&mut self, i: i32) {
        self.nodes[i as usize].parent = self.free;
        self.nodes[i as usize].height = -1;
        self.free = i;
    }

    pub fn insert(&mut self, aabb: Aabb, data: u32) -> i32 {
        let leaf = self.alloc();
        {
            let n = &mut self.nodes[leaf as usize];
            n.aabb = aabb;
            n.data = data;
        }
        self.insert_leaf(leaf);
        leaf
    }

    pub fn remove(&mut self, proxy: i32) {
        self.remove_leaf(proxy);
        self.release(proxy);
    }

    pub fn move_proxy(&mut self, proxy: i32, aabb: Aabb) {
        self.remove_leaf(proxy);
        self.nodes[proxy as usize].aabb = aabb;
        self.insert_leaf(proxy);
    }

    fn insert_leaf(&mut self, leaf: i32) {
        if self.root == NULL {
            self.root = leaf;
            self.nodes[leaf as usize].parent = NULL;
            return;
        }
        let laabb = self.nodes[leaf as usize].aabb;
        let mut index = self.root;
        while self.nodes[index as usize].left != NULL {
            let n = &self.nodes[index as usize];
            let (c1, c2) = (n.left, n.right);
            let a = area(&n.aabb);
            let comb = area(&n.aabb.union(&laabb));
            let cost = 2.0 * comb;
            let inh = 2.0 * (comb - a);
            let cost_of = |c: i32| -> f32 {
                let cn = &self.nodes[c as usize];
                let u = area(&cn.aabb.union(&laabb));
                if cn.left == NULL {
                    u + inh
                } else {
                    u - area(&cn.aabb) + inh
                }
            };
            let cost1 = cost_of(c1);
            let cost2 = cost_of(c2);
            if cost < cost1 && cost < cost2 {
                break;
            }
            index = if cost1 < cost2 { c1 } else { c2 };
        }
        let sibling = index;
        let old_parent = self.nodes[sibling as usize].parent;
        let new_parent = self.alloc();
        {
            let sa = self.nodes[sibling as usize].aabb;
            let sh = self.nodes[sibling as usize].height;
            let p = &mut self.nodes[new_parent as usize];
            p.parent = old_parent;
            p.aabb = laabb.union(&sa);
            p.height = sh + 1;
            p.left = sibling;
            p.right = leaf;
        }
        self.nodes[sibling as usize].parent = new_parent;
        self.nodes[leaf as usize].parent = new_parent;
        if old_parent != NULL {
            let op = &mut self.nodes[old_parent as usize];
            if op.left == sibling {
                op.left = new_parent;
            } else {
                op.right = new_parent;
            }
        } else {
            self.root = new_parent;
        }
        let mut i = self.nodes[leaf as usize].parent;
        while i != NULL {
            i = self.balance(i);
            let (l, r) = (self.nodes[i as usize].left, self.nodes[i as usize].right);
            let u = self.nodes[l as usize].aabb.union(&self.nodes[r as usize].aabb);
            let h = 1 + self.nodes[l as usize].height.max(self.nodes[r as usize].height);
            let n = &mut self.nodes[i as usize];
            n.aabb = u;
            n.height = h;
            i = n.parent;
        }
    }

    fn remove_leaf(&mut self, leaf: i32) {
        if leaf == self.root {
            self.root = NULL;
            return;
        }
        let parent = self.nodes[leaf as usize].parent;
        let grand = self.nodes[parent as usize].parent;
        let sibling = if self.nodes[parent as usize].left == leaf {
            self.nodes[parent as usize].right
        } else {
            self.nodes[parent as usize].left
        };
        if grand != NULL {
            let g = &mut self.nodes[grand as usize];
            if g.left == parent {
                g.left = sibling;
            } else {
                g.right = sibling;
            }
            self.nodes[sibling as usize].parent = grand;
            self.release(parent);
            let mut i = grand;
            while i != NULL {
                i = self.balance(i);
                let (l, r) = (self.nodes[i as usize].left, self.nodes[i as usize].right);
                let u = self.nodes[l as usize].aabb.union(&self.nodes[r as usize].aabb);
                let h = 1 + self.nodes[l as usize].height.max(self.nodes[r as usize].height);
                let n = &mut self.nodes[i as usize];
                n.aabb = u;
                n.height = h;
                i = n.parent;
            }
        } else {
            self.root = sibling;
            self.nodes[sibling as usize].parent = NULL;
            self.release(parent);
        }
    }

    fn balance(&mut self, ia: i32) -> i32 {
        let a = &self.nodes[ia as usize];
        if a.left == NULL || a.height < 2 {
            return ia;
        }
        let (ib, ic) = (a.left, a.right);
        let bal = self.nodes[ic as usize].height - self.nodes[ib as usize].height;
        if bal > 1 {
            self.rotate_up(ia, ic, ib, false)
        } else if bal < -1 {
            self.rotate_up(ia, ib, ic, true)
        } else {
            ia
        }
    }

    /// Rotate child `up` above `ia`; `stay` is the other child of `ia`. `left` = `up` was the left child.
    fn rotate_up(&mut self, ia: i32, up: i32, stay: i32, left: bool) -> i32 {
        let (f, g) = (self.nodes[up as usize].left, self.nodes[up as usize].right);
        let a_parent = self.nodes[ia as usize].parent;
        self.nodes[up as usize].left = ia;
        self.nodes[up as usize].parent = a_parent;
        self.nodes[ia as usize].parent = up;
        if a_parent != NULL {
            let p = &mut self.nodes[a_parent as usize];
            if p.left == ia {
                p.left = up;
            } else {
                p.right = up;
            }
        } else {
            self.root = up;
        }
        let (fh, gh) = (self.nodes[f as usize].height, self.nodes[g as usize].height);
        let (keep, give) = if fh > gh { (f, g) } else { (g, f) };
        // `keep` stays under `up`; `give` moves under `ia` in place of `up`.
        self.nodes[up as usize].right = keep;
        if left {
            self.nodes[ia as usize].left = give;
        } else {
            self.nodes[ia as usize].right = give;
        }
        self.nodes[give as usize].parent = ia;
        let ua = self.nodes[stay as usize].aabb.union(&self.nodes[give as usize].aabb);
        let ha = 1 + self.nodes[stay as usize].height.max(self.nodes[give as usize].height);
        self.nodes[ia as usize].aabb = ua;
        self.nodes[ia as usize].height = ha;
        let uu = ua.union(&self.nodes[keep as usize].aabb);
        let hu = 1 + ha.max(self.nodes[keep as usize].height);
        self.nodes[up as usize].aabb = uu;
        self.nodes[up as usize].height = hu;
        up
    }

    /// Visit every leaf whose fat box overlaps `aabb`. Return `false` from `f` to stop.
    pub fn query(&self, aabb: &Aabb, mut f: impl FnMut(u32) -> bool) {
        if self.root == NULL {
            return;
        }
        let mut stack = [0i32; 128];
        let mut sp = 1;
        stack[0] = self.root;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if !n.aabb.overlaps(aabb) {
                continue;
            }
            if n.left == NULL {
                if !f(n.data) {
                    return;
                }
            } else if sp + 2 <= stack.len() {
                stack[sp] = n.left;
                stack[sp + 1] = n.right;
                sp += 2;
            }
        }
    }

    /// Ray traversal. `f(data, max_t)` returns the (possibly reduced) max_t.
    pub fn raycast(&self, origin: Vec3, dir: Vec3, mut max_t: f32, mut f: impl FnMut(u32, f32) -> f32) {
        if self.root == NULL {
            return;
        }
        let inv = Vec3::new(safe_inv(dir.x), safe_inv(dir.y), safe_inv(dir.z));
        let mut stack = [0i32; 128];
        let mut sp = 1;
        stack[0] = self.root;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if ray_aabb(origin, inv, &n.aabb, max_t).is_none() {
                continue;
            }
            if n.left == NULL {
                max_t = f(n.data, max_t);
            } else if sp + 2 <= stack.len() {
                stack[sp] = n.left;
                stack[sp + 1] = n.right;
                sp += 2;
            }
        }
    }
}

#[inline]
fn safe_inv(d: f32) -> f32 {
    if d.abs() < 1e-12 {
        1e12f32.copysign(d)
    } else {
        1.0 / d
    }
}

/// Slab test; returns entry t (>= 0) if the segment [0,max_t] touches the box.
#[inline]
pub fn ray_aabb(o: Vec3, inv: Vec3, b: &Aabb, max_t: f32) -> Option<f32> {
    let t1 = (b.min - o) * inv;
    let t2 = (b.max - o) * inv;
    let tmin = t1.min(t2).max_element().max(0.0);
    let tmax = t1.max(t2).min_element().min(max_t);
    if tmin <= tmax {
        Some(tmin)
    } else {
        None
    }
}
