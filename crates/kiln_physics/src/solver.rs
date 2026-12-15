//! Soft-step contact solver (Catto, "Solver2D" SoftStep) translated to 3D.
//!
//! Per step: build constraint rows from the persistent manifolds, then for each of N substeps:
//! integrate velocities -> warm start -> solve with soft-constraint bias -> integrate positions -> relax
//! (solve again without bias). After all substeps a restitution pass runs. Contacts are softened springs
//! (30 Hz, zeta 10, capped at a quarter of the substep rate; twice as stiff against static geometry), positive gaps are speculative (impulse may only
//! remove the approach speed that would close the gap within the substep). Friction uses two tangents with a
//! circular clamp and is solved before the normal row. Rolling/twist resistance is a per-manifold angular
//! constraint so spheres and barrels come to rest.

use crate::math::*;
use crate::world::*;
use glam::{Mat3, Quat, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct SolverConfig {
    pub substeps: u32,
    pub contact_hertz: f32,
    pub contact_damping_ratio: f32,
    /// Max speed at which penetration is pushed out (m/s).
    pub push_velocity: f32,
    /// Allowed penetration before the soft bias engages (m).
    pub slop: f32,
    pub restitution_threshold: f32,
    pub max_linear_speed: f32,
    pub max_angular_speed: f32,
    /// Rolling resistance coefficient (torque arm = coefficient * radius).
    pub rolling_resistance: f32,
}
impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            substeps: 4,
            contact_hertz: 30.0,
            contact_damping_ratio: 10.0,
            push_velocity: 3.0,
            slop: 0.003,
            restitution_threshold: 1.0,
            max_linear_speed: 200.0,
            max_angular_speed: 60.0,
            rolling_resistance: 0.05,
        }
    }
}

#[derive(Clone, Copy)]
struct Softness {
    bias_rate: f32,
    mass_scale: f32,
    impulse_scale: f32,
}
fn make_soft(hertz: f32, zeta: f32, h: f32) -> Softness {
    if hertz <= 0.0 {
        return Softness { bias_rate: 0.0, mass_scale: 1.0, impulse_scale: 0.0 };
    }
    let omega = 2.0 * std::f32::consts::PI * hertz;
    let a1 = 2.0 * zeta + h * omega;
    let a2 = h * omega * a1;
    let a3 = 1.0 / (1.0 + a2);
    Softness { bias_rate: omega / a1, mass_scale: a2 * a3, impulse_scale: a3 }
}

#[derive(Clone, Copy)]
pub(crate) struct SBody {
    v: Vec3,
    w: Vec3,
    dp: Vec3,
    dq: Quat,
    inv_m: f32,
    iinv: Mat3,
    grav: Vec3,
    lin_damp: f32,
    ang_damp: f32,
}

#[derive(Clone, Copy, Default)]
struct SPoint {
    ra: Vec3,
    rb: Vec3,
    n: Vec3,
    t1: Vec3,
    t2: Vec3,
    adj: f32,
    nm: f32,
    t1m: f32,
    t2m: f32,
    jn: f32,
    jt1: f32,
    jt2: f32,
    rel_v0: f32,
    max_jn: f32,
    sum_jn: f32,
    sep0: f32,
}

#[derive(Clone, Copy)]
struct SMan {
    a: u32,
    b: u32,
    mi: u32,
    n: u32,
    friction: f32,
    restitution: f32,
    soft: Softness,
    roll_coef: f32,
    twist_coef: f32,
    roll_k: f32,
    roll_imp: Vec3,
    nrm: Vec3,
    pts: [SPoint; 4],
}

#[derive(Default)]
pub(crate) struct SolverScratch {
    bodies: Vec<SBody>,
    mans: Vec<SMan>,
    /// body slot index -> solver body index (0 = not simulated this step / static).
    pub(crate) sidx: Vec<u32>,
}

impl PhysicsWorld {
    pub(crate) fn solve(&mut self, dt: f32) {
        let cfg = self.config;
        let substeps = cfg.substeps.max(1);
        let h = dt / substeps as f32;
        let mut sc = std::mem::take(&mut self.scratch);
        sc.bodies.clear();
        sc.sidx.clear();
        sc.sidx.resize(self.slots.len(), 0);
        sc.bodies.push(SBody {
            v: Vec3::ZERO,
            w: Vec3::ZERO,
            dp: Vec3::ZERO,
            dq: Quat::IDENTITY,
            inv_m: 0.0,
            iinv: Mat3::ZERO,
            grav: Vec3::ZERO,
            lin_damp: 0.0,
            ang_damp: 0.0,
        });
        for &i in &self.awake {
            let b = self.slots[i as usize].body.as_ref().unwrap();
            sc.sidx[i as usize] = sc.bodies.len() as u32;
            sc.bodies.push(SBody {
                v: b.linvel,
                w: b.angvel,
                dp: Vec3::ZERO,
                dq: Quat::IDENTITY,
                inv_m: b.inv_mass,
                iinv: b.inv_inertia_world(),
                grav: self.gravity * b.gravity_scale,
                lin_damp: b.linear_damping,
                ang_damp: b.angular_damping,
            });
        }

        let soft_c = make_soft(cfg.contact_hertz.min(0.25 * substeps as f32 / dt), cfg.contact_damping_ratio, h);
        let soft_s = make_soft(
            (2.0 * cfg.contact_hertz).min(0.25 * substeps as f32 / dt),
            cfg.contact_damping_ratio,
            h,
        );
        // Build rows: static-touching manifolds first, then body-body.
        sc.mans.clear();
        for pass in 0..2 {
            for &mi in &self.touched {
                let m = &self.manifolds[mi as usize];
                if !m.alive || m.n == 0 {
                    continue;
                }
                let a_s = if m.a < STATIC_FLAG { sc.sidx[m.a as usize] } else { 0 };
                let b_s = if m.b < STATIC_FLAG { sc.sidx[m.b as usize] } else { 0 };
                if a_s == 0 && b_s == 0 {
                    continue;
                }
                let static_pair = a_s == 0 || b_s == 0;
                if (pass == 0) != static_pair {
                    continue;
                }
                let (ba, bb) = (sc.bodies[a_s as usize], sc.bodies[b_s as usize]);
                let pos_a = if a_s != 0 { self.slots[m.a as usize].body.as_ref().unwrap().pos } else { Vec3::ZERO };
                let pos_b = if b_s != 0 { self.slots[m.b as usize].body.as_ref().unwrap().pos } else { Vec3::ZERO };
                let rr = |raw: u32| -> f32 {
                    if raw < STATIC_FLAG {
                        self.slots[raw as usize].body.as_ref().map_or(0.0, |b| b.shape.rolling_radius())
                    } else {
                        0.0
                    }
                };
                let roll_r = rr(m.a).max(rr(m.b));
                let mut sm = SMan {
                    a: a_s,
                    b: b_s,
                    mi,
                    n: m.n as u32,
                    friction: m.friction,
                    restitution: m.restitution,
                    soft: if static_pair { soft_s } else { soft_c },
                    roll_coef: cfg.rolling_resistance * roll_r,
                    twist_coef: if roll_r > 0.0 { 0.5 * m.friction * roll_r } else { 0.0 },
                    roll_k: (trace3(&ba.iinv) + trace3(&bb.iinv)) / 3.0,
                    roll_imp: m.roll_imp,
                    nrm: Vec3::Y,
                    pts: [SPoint::default(); 4],
                };
                let mut nsum = Vec3::ZERO;
                for k in 0..m.n {
                    let p = &m.pts[k];
                    let n = p.normal;
                    nsum += n;
                    let ra = if a_s == 0 { Vec3::ZERO } else { p.pos - pos_a };
                    let rb = if b_s == 0 { Vec3::ZERO } else { p.pos - pos_b };
                    let (t1, t2) = tangent_basis(n);
                    let km = |d: Vec3| -> f32 {
                        let rna = ra.cross(d);
                        let rnb = rb.cross(d);
                        let k = ba.inv_m + bb.inv_m + rna.dot(ba.iinv * rna) + rnb.dot(bb.iinv * rnb);
                        if k > 0.0 {
                            1.0 / k
                        } else {
                            0.0
                        }
                    };
                    let vr = (bb.v + bb.w.cross(rb)) - (ba.v + ba.w.cross(ra));
                    sm.pts[k] = SPoint {
                        ra,
                        rb,
                        n,
                        t1,
                        t2,
                        adj: p.sep - (rb - ra).dot(n),
                        nm: km(n),
                        t1m: km(t1),
                        t2m: km(t2),
                        jn: p.jn,
                        jt1: p.jt.dot(t1),
                        jt2: p.jt.dot(t2),
                        rel_v0: vr.dot(n),
                        max_jn: 0.0,
                        sum_jn: 0.0,
                        sep0: p.sep,
                    };
                }
                sm.nrm = safe_normalize(nsum, Vec3::Y);
                sc.mans.push(sm);
            }
        }
        self.stats.contacts = sc.mans.iter().map(|m| m.n as usize).sum();

        let nb = sc.bodies.len();
        for s in 0..substeps {
            integrate_velocities(&mut sc.bodies[1..nb], h, &cfg);
            warm_start(&mut sc.bodies, &mut sc.mans);
            solve_mans(&mut sc.bodies, &mut sc.mans, true, h, &cfg, s & 1 == 1);
            for b in sc.bodies[1..nb].iter_mut() {
                b.dp += b.v * h;
                b.dq = integrate_quat(b.dq, b.w, h);
            }
            solve_mans(&mut sc.bodies, &mut sc.mans, false, h, &cfg, s & 1 == 0);
        }
        restitution(&mut sc.bodies, &mut sc.mans, &cfg);

        // write back
        for (k, &i) in self.awake.iter().enumerate() {
            let sb = &sc.bodies[k + 1];
            let b = self.slots[i as usize].body.as_mut().unwrap();
            b.pos += sb.dp;
            b.rot = (sb.dq * b.rot).normalize();
            b.linvel = sb.v;
            b.angvel = sb.w;
            if !is_finite3(b.pos) || !is_finite3(b.linvel) || !is_finite3(b.angvel) || !b.rot.is_finite() {
                // never let a NaN poison the world: reset to last good pose
                b.pos = b.prev_pos;
                b.rot = b.prev_rot;
                b.linvel = Vec3::ZERO;
                b.angvel = Vec3::ZERO;
            }
        }
        let min_gap = (self.event_config.cooldown_s / dt).ceil() as u32;
        for sm in &sc.mans {
            let ec = self.event_config;
            let (a_raw, b_raw, frame) = {
                let m = &self.manifolds[sm.mi as usize];
                (m.a, m.b, self.frame)
            };
            let mut touching = false;
            let mut approach = 0.0f32;
            let mut total = 0.0f32;
            let mut best = 0usize;
            for k in 0..sm.n as usize {
                let p = &sm.pts[k];
                // engaged = overlapping, or a speculative contact that actually received an impulse this step
                if p.sep0 < 0.01 || p.max_jn > 0.0 {
                    touching = true;
                    approach = approach.max(-p.rel_v0);
                }
                total += p.sum_jn;
                if p.sep0 < sm.pts[best].sep0 {
                    best = k;
                }
            }
            let (ca, cb, sa, sb2) =
                (self.collider_ref(a_raw), self.collider_ref(b_raw), self.surface_of(a_raw), self.surface_of(b_raw));
            let m = &mut self.manifolds[sm.mi as usize];
            for k in 0..sm.n as usize {
                let p = &sm.pts[k];
                m.pts[k].jn = p.jn;
                m.pts[k].jt = p.t1 * p.jt1 + p.t2 * p.jt2;
            }
            m.roll_imp = sm.roll_imp;
            let began = touching && !m.touching;
            m.touching = touching;
            if touching
                && frame.wrapping_sub(m.last_event_frame) >= min_gap
                && ((began && approach > ec.min_begin_speed) || approach > ec.min_impact_speed)
                && self.events.len() < ec.max_queued
            {
                m.last_event_frame = frame;
                let bp = m.pts[best];
                self.events.push(ContactEvent {
                    a: ca,
                    b: cb,
                    point: bp.pos,
                    normal: bp.normal,
                    impulse: total,
                    rel_speed: approach,
                    surface_a: sa,
                    surface_b: sb2,
                });
            }
        }
        self.scratch = sc;
    }
}

fn integrate_velocities(bodies: &mut [SBody], h: f32, cfg: &SolverConfig) {
    let max_v2 = cfg.max_linear_speed * cfg.max_linear_speed;
    let max_w2 = cfg.max_angular_speed * cfg.max_angular_speed;
    for b in bodies {
        let mut v = (b.v + b.grav * h) * (1.0 / (1.0 + h * b.lin_damp));
        let mut w = b.w * (1.0 / (1.0 + h * b.ang_damp));
        let v2 = v.length_squared();
        if v2 > max_v2 {
            v *= cfg.max_linear_speed / v2.sqrt();
        }
        let w2 = w.length_squared();
        if w2 > max_w2 {
            w *= cfg.max_angular_speed / w2.sqrt();
        }
        b.v = v;
        b.w = w;
    }
}

#[inline(always)]
fn apply(bodies: &mut [SBody], a: usize, b: usize, ra: Vec3, rb: Vec3, p: Vec3) {
    let ba = &mut bodies[a];
    ba.v -= p * ba.inv_m;
    ba.w -= ba.iinv * ra.cross(p);
    let bb = &mut bodies[b];
    bb.v += p * bb.inv_m;
    bb.w += bb.iinv * rb.cross(p);
}

fn warm_start(bodies: &mut [SBody], mans: &mut [SMan]) {
    for m in mans.iter() {
        let (a, b) = (m.a as usize, m.b as usize);
        for k in 0..m.n as usize {
            let p = &m.pts[k];
            let imp = p.n * p.jn + p.t1 * p.jt1 + p.t2 * p.jt2;
            apply(bodies, a, b, p.ra, p.rb, imp);
        }
        if m.roll_imp != Vec3::ZERO {
            let (ia, ib) = (bodies[a].iinv, bodies[b].iinv);
            bodies[a].w -= ia * m.roll_imp;
            bodies[b].w += ib * m.roll_imp;
        }
    }
}

fn solve_mans(bodies: &mut [SBody], mans: &mut [SMan], use_bias: bool, h: f32, cfg: &SolverConfig, reverse: bool) {
    let inv_h = 1.0 / h;
    let n = mans.len();
    for ii in 0..n {
        let m = &mut mans[if reverse { n - 1 - ii } else { ii }];
        let (a, b) = (m.a as usize, m.b as usize);
        let (ma, ia, dpa, dqa) = {
            let x = &bodies[a];
            (x.inv_m, x.iinv, x.dp, x.dq)
        };
        let (mb, ib, dpb, dqb) = {
            let x = &bodies[b];
            (x.inv_m, x.iinv, x.dp, x.dq)
        };
        let (mut va, mut wa, mut vb, mut wb) = (bodies[a].v, bodies[a].w, bodies[b].v, bodies[b].w);
        let dp = dpb - dpa;
        let soft = m.soft;
        let friction = m.friction;
        let mut sum_n = 0.0;
        for kk in 0..m.n as usize {
            let k = if reverse { m.n as usize - 1 - kk } else { kk };
            let p = &mut m.pts[k];
            let rra = if a == 0 { p.ra } else { dqa * p.ra };
            let rrb = if b == 0 { p.rb } else { dqb * p.rb };
            let s = (dp + (rrb - rra)).dot(p.n) + p.adj;
            let (bias, mass_scale, imp_scale) = if s > 0.0 {
                (s * inv_h, 1.0, 0.0)
            } else if use_bias {
                ((soft.bias_rate * (s + cfg.slop).min(0.0)).max(-cfg.push_velocity), soft.mass_scale, soft.impulse_scale)
            } else {
                (0.0, 1.0, 0.0)
            };

            // friction first (bounded by the current normal impulse)
            {
                let vr = (vb + wb.cross(p.rb)) - (va + wa.cross(p.ra));
                let max_f = friction * p.jn;
                let mut l1 = p.jt1 - p.t1m * vr.dot(p.t1);
                let mut l2 = p.jt2 - p.t2m * vr.dot(p.t2);
                let len2 = l1 * l1 + l2 * l2;
                if len2 > max_f * max_f {
                    let sc = if len2 > 0.0 { max_f / len2.sqrt() } else { 0.0 };
                    l1 *= sc;
                    l2 *= sc;
                }
                let (d1, d2) = (l1 - p.jt1, l2 - p.jt2);
                p.jt1 = l1;
                p.jt2 = l2;
                let imp = p.t1 * d1 + p.t2 * d2;
                va -= imp * ma;
                wa -= ia * p.ra.cross(imp);
                vb += imp * mb;
                wb += ib * p.rb.cross(imp);
            }
            // normal
            {
                let vr = (vb + wb.cross(p.rb)) - (va + wa.cross(p.ra));
                let vn = vr.dot(p.n);
                let imp = -p.nm * mass_scale * (vn + bias) - imp_scale * p.jn;
                let new = (p.jn + imp).max(0.0);
                let imp = new - p.jn;
                p.jn = new;
                if new > p.max_jn {
                    p.max_jn = new;
                }
                let pv = p.n * imp;
                va -= pv * ma;
                wa -= ia * p.ra.cross(pv);
                vb += pv * mb;
                wb += ib * p.rb.cross(pv);
            }
            if !use_bias {
                // per-substep impulse after relax; summed over substeps = impulse delivered this step
                p.sum_jn += p.jn;
            }
            sum_n += p.jn;
        }
        // rolling + twist resistance
        if m.roll_coef > 0.0 && m.roll_k > 0.0 && sum_n > 0.0 {
            let nrm = m.nrm;
            let wrel = wb - wa;
            let perp = wrel - nrm * wrel.dot(nrm);
            let want = m.roll_imp - perp / m.roll_k;
            let max_r = m.roll_coef * sum_n;
            let l = want.length();
            let new = if l > max_r { want * (max_r / l) } else { want };
            let d = new - m.roll_imp;
            m.roll_imp = new;
            wa -= ia * d;
            wb += ib * d;
            let twist = (wb - wa).dot(nrm);
            let max_t = m.twist_coef * sum_n;
            let dt_imp = (-twist / m.roll_k).clamp(-max_t, max_t);
            // twist impulse is applied stateless (clamped per iteration)
            wa -= ia * (nrm * dt_imp);
            wb += ib * (nrm * dt_imp);
        } else if sum_n <= 0.0 {
            m.roll_imp = Vec3::ZERO;
        }
        bodies[a].v = va;
        bodies[a].w = wa;
        bodies[b].v = vb;
        bodies[b].w = wb;
    }
}

fn restitution(bodies: &mut [SBody], mans: &mut [SMan], cfg: &SolverConfig) {
    for m in mans.iter_mut() {
        if m.restitution == 0.0 {
            continue;
        }
        let (a, b) = (m.a as usize, m.b as usize);
        for k in 0..m.n as usize {
            let p = &mut m.pts[k];
            if p.rel_v0 > -cfg.restitution_threshold || p.max_jn == 0.0 {
                continue;
            }
            let (va, wa, vb, wb) = (bodies[a].v, bodies[a].w, bodies[b].v, bodies[b].w);
            let vr = (vb + wb.cross(p.rb)) - (va + wa.cross(p.ra));
            let vn = vr.dot(p.n);
            let imp = -p.nm * (vn + m.restitution * p.rel_v0);
            let new = (p.jn + imp).max(0.0);
            let imp = new - p.jn;
            p.jn = new;
            p.sum_jn += imp.max(0.0);
            apply(bodies, a, b, p.ra, p.rb, p.n * imp);
        }
    }
}
