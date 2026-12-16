//! `XpbdFast`: sub-stepped XPBD with isometric dihedral bending, aerodynamic
//! drag/lift, per-material compliance and exact SDF Coulomb-friction contacts.

use crate::body::{project_clearance_bodies, BodyCollider};
use crate::material::ClothMaterial;
use crate::model::{dihedral_angle_grad_fast, ClothConfig, ClothModel, PhysicsParams};
use crate::wind::WindField;
use glam::Vec3;

pub struct XpbdSolver {
    pub model: ClothModel,
    pub params: PhysicsParams,
    pub config: ClothConfig,
    pub positions: Vec<Vec3>,
    pub velocity: Vec<Vec3>,
    pub time: f32,
    last_pin_targets: Vec<Vec3>,
    last_colliders: Vec<BodyCollider>,
    prev_x: Vec<Vec3>,
    forces: Vec<Vec3>,
    inv_mass: Vec<f32>,
    stretch_compliance: f32,
    hinge_compliance: Vec<f32>,
    bounds: Vec<(Vec3, f32)>,
    pass_counter: u32,
    bend_stride: u32,
}

impl XpbdSolver {
    pub fn new(model: ClothModel, params: PhysicsParams, config: ClothConfig) -> Self {
        let n = model.rest.len();
        let inv_mass: Vec<f32> = model
            .vertex_mass
            .iter()
            .enumerate()
            .map(|(i, &m)| if model.pinned[i] { 0.0 } else { 1.0 / m })
            .collect();
        let last_pin_targets: Vec<Vec3> = model
            .pin_vertices
            .iter()
            .map(|&v| model.rest[v as usize])
            .collect();
        let mat: ClothMaterial = model.material;
        let stretch_compliance = 1.0 / mat.stretch_stiffness.max(1.0);
        let hinge_compliance: Vec<f32> = model
            .hinge_length
            .iter()
            .map(|&hl| 1.0 / (mat.bend_stiffness * hl).max(1e-9))
            .collect();
        Self {
            positions: model.rest.clone(),
            velocity: vec![Vec3::ZERO; n],
            prev_x: vec![Vec3::ZERO; n],
            forces: vec![Vec3::ZERO; n],
            inv_mass,
            stretch_compliance,
            hinge_compliance,
            bounds: Vec::new(),
            pass_counter: 0,
            bend_stride: 1,
            model,
            params,
            config,
            time: 0.0,
            last_pin_targets,
            last_colliders: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        let n = self.model.rest.len();
        self.positions = self.model.rest.clone();
        self.velocity = vec![Vec3::ZERO; n];
        self.time = 0.0;
        self.last_pin_targets = self
            .model
            .pin_vertices
            .iter()
            .map(|&v| self.model.rest[v as usize])
            .collect();
        self.last_colliders.clear();
    }

    /// Advance one frame. `pin_targets` has one entry per pinned vertex.
    pub fn step_frame(
        &mut self,
        frame_dt: f32,
        wind: &WindField,
        pin_targets: &[Vec3],
        colliders: &[BodyCollider],
    ) -> Result<(), String> {
        if frame_dt <= 0.0 || !frame_dt.is_finite() {
            return Err(format!("invalid frame_dt {frame_dt}"));
        }
        if pin_targets.len() != self.model.pin_vertices.len() {
            return Err(format!(
                "pin target count {} != pinned vertex count {}",
                pin_targets.len(),
                self.model.pin_vertices.len()
            ));
        }
        if self.last_pin_targets.len() != pin_targets.len() {
            self.last_pin_targets = pin_targets.to_vec();
        }
        if self.last_colliders.len() != colliders.len() {
            self.last_colliders = colliders.to_vec();
        }
        self.bounds.clear();
        self.bounds
            .extend(colliders.iter().map(|c| c.bound_sphere()));
        // Refresh gravity + aerodynamic forces once per frame (smooth relative to
        // the 60 Hz frame) so inner substeps avoid per-face trig/geometry work.
        for f in self.forces.iter_mut() {
            *f = Vec3::ZERO;
        }
        for i in 0..self.positions.len() {
            if !self.model.pinned[i] {
                self.forces[i].y -= self.params.gravity * self.model.vertex_mass[i];
            }
        }
        if self.params.aero_rho > 0.0 {
            let t_sample = self.time + frame_dt;
            let mat = self.model.material;
            let x = &self.positions;
            let v = &self.velocity;
            for f in &self.model.faces {
                let (i, j, k) = (f[0] as usize, f[1] as usize, f[2] as usize);
                let e1 = x[j] - x[i];
                let e2 = x[k] - x[i];
                let cross = e1.cross(e2);
                let twice = cross.length();
                if twice < 1e-10 {
                    continue;
                }
                let area = 0.5 * twice;
                let normal = cross / twice;
                let centroid = (x[i] + x[j] + x[k]) / 3.0;
                let vtri = (v[i] + v[j] + v[k]) / 3.0;
                let vrel = wind.sample(centroid, t_sample) - vtri;
                let speed = vrel.length();
                let vn = vrel.dot(normal);
                let vt = vrel - normal * vn;
                let f3 = (normal * (mat.drag * vn) + vt * mat.lift)
                    * (0.5 * self.params.aero_rho * area * speed)
                    / 3.0;
                self.forces[i] += f3;
                self.forces[j] += f3;
                self.forces[k] += f3;
            }
        }
        let substeps = self.config.substeps.max(1);
        let iters = self.config.iterations.max(1);
        let total_passes = substeps * iters;
        self.bend_stride = (total_passes / 2).max(1);
        self.pass_counter = 0;
        let dt = frame_dt / substeps as f32;
        for s in 1..=substeps {
            let alpha = s as f32 / substeps as f32;
            let pins: Vec<Vec3> = self
                .last_pin_targets
                .iter()
                .zip(pin_targets.iter())
                .map(|(a, b)| a.lerp(*b, alpha))
                .collect();
            let cols = if self.last_colliders.len() == colliders.len() {
                BodyCollider::lerp_list(&self.last_colliders, colliders, alpha)
            } else {
                colliders.to_vec()
            };
            self.step_substep(dt, &pins, &cols, s % 2 == 0 || s == substeps);
        }
        project_clearance_bodies(&mut self.positions, colliders, self.config.clearance_margin);
        if self.config.enforce_stretch_clamp {
            let sweeps = self.config.stretch_sweeps.clamp(1, 12);
            let lo = (self.config.stretch_lo - 0.035).max(0.5);
            let hi = (self.config.stretch_hi + 0.04).min(1.5);
            self.clamp_strain(lo, hi, sweeps);
            project_clearance_bodies(&mut self.positions, colliders, 0.0002);
        }
        self.last_pin_targets = pin_targets.to_vec();
        self.last_colliders = colliders.to_vec();
        self.time += frame_dt;
        Ok(())
    }

    fn step_substep(&mut self, dt: f32, pins: &[Vec3], cols: &[BodyCollider], do_contact: bool) {
        let n = self.model.rest.len();
        // ---- predict with cached gravity + aerodynamic forces ----
        for i in 0..n {
            self.prev_x[i] = self.positions[i];
            if self.model.pinned[i] {
                continue;
            }
            let acc = self.forces[i] / self.model.vertex_mass[i].max(1e-9);
            self.velocity[i] += acc * dt;
            if self.params.damping_rate > 0.0 {
                self.velocity[i] *= (-self.params.damping_rate * dt).exp();
            }
            self.positions[i] += self.velocity[i] * dt;
        }
        for (k, &pv) in self.model.pin_vertices.iter().enumerate() {
            self.positions[pv as usize] = pins[k];
        }

        // ---- XPBD constraint iterations ----
        let inv_mass = &self.inv_mass;
        let iters = self.config.iterations.max(1);
        let dt2 = dt * dt;
        let alpha_stretch = self.stretch_compliance / dt2;
        for _ in 0..iters {
            let do_bend = self.pass_counter % self.bend_stride == 0;
            self.pass_counter += 1;
            if do_bend {
                for (hi, h) in self.model.bending_indices.iter().enumerate() {
                    let (i, j, k, l) =
                        (h[0] as usize, h[1] as usize, h[2] as usize, h[3] as usize);
                    let (angle, g) = dihedral_angle_grad_fast(
                        self.positions[i],
                        self.positions[j],
                        self.positions[k],
                        self.positions[l],
                    );
                    if angle.abs() < 1e-6 {
                        continue;
                    }
                    let wi = inv_mass[i];
                    let wj = inv_mass[j];
                    let wk = inv_mass[k];
                    let wl = inv_mass[l];
                    let denom = wi * g[0].length_squared()
                        + wj * g[1].length_squared()
                        + wk * g[2].length_squared()
                        + wl * g[3].length_squared()
                        + self.hinge_compliance[hi] / dt2;
                    if denom <= 1e-12 || !denom.is_finite() {
                        continue;
                    }
                    let lambda = -angle / denom;
                    self.positions[i] += g[0] * (wi * lambda);
                    self.positions[j] += g[1] * (wj * lambda);
                    self.positions[k] += g[2] * (wk * lambda);
                    self.positions[l] += g[3] * (wl * lambda);
                }
            }
            // Stretch distance constraints (structural + shear edges).
            for (ei, e) in self.model.edges.iter().enumerate() {
                let i = e[0] as usize;
                let j = e[1] as usize;
                let wi = inv_mass[i];
                let wj = inv_mass[j];
                let wsum = wi + wj;
                if wsum <= 0.0 {
                    continue;
                }
                let d = self.positions[i] - self.positions[j];
                let len = d.length();
                if len < 1e-12 {
                    continue;
                }
                let rest = self.model.rest_edge_length[ei];
                let c = len - rest;
                let lambda = -c / (wsum + alpha_stretch);
                let corr = d * (lambda / len);
                self.positions[i] += corr * wi;
                self.positions[j] -= corr * wj;
            }
        }

        // ---- exact SDF body contact + Coulomb friction ----
        if do_contact {
            solve_contacts(
                &mut self.positions,
                &self.prev_x,
                cols,
                &self.bounds,
                self.config.clearance_margin,
                self.model.material.friction,
            );
        }

        // ---- velocity update ----
        let inv_dt = 1.0 / dt;
        for i in 0..n {
            self.velocity[i] = (self.positions[i] - self.prev_x[i]) * inv_dt;
        }
    }

    fn clamp_strain(&mut self, lo: f32, hi: f32, sweeps: u32) {
        for _ in 0..sweeps {
            for (ei, e) in self.model.edges.iter().enumerate() {
                let i = e[0] as usize;
                let j = e[1] as usize;
                let pi = self.model.pinned[i];
                let pj = self.model.pinned[j];
                if pi && pj {
                    continue;
                }
                let d = self.positions[j] - self.positions[i];
                let len = d.length();
                if len < 1e-12 {
                    continue;
                }
                let rl = self.model.rest_edge_length[ei];
                let ratio = len / rl;
                let target_len = if ratio < lo {
                    rl * lo
                } else if ratio > hi {
                    rl * hi
                } else {
                    continue;
                };
                let corr = d * ((len - target_len) / len);
                match (pi, pj) {
                    (false, false) => {
                        self.positions[i] += corr * 0.5;
                        self.positions[j] -= corr * 0.5;
                    }
                    (false, true) => self.positions[i] += corr,
                    (true, false) => self.positions[j] -= corr,
                    _ => {}
                }
            }
        }
    }

    /// Dense rest edge stretch stats (min, max, mean) for diagnostics.
    pub fn edge_ratio_stats(&self) -> (f32, f32, f32) {
        let ratios = self.model.edge_ratios(&self.positions);
        if ratios.is_empty() {
            return (1.0, 1.0, 1.0);
        }
        let mut mn = f32::INFINITY;
        let mut mx = 0.0f32;
        let mut sum = 0.0f64;
        for &r in &ratios {
            mn = mn.min(r);
            mx = mx.max(r);
            sum += r as f64;
        }
        (mn, mx, (sum / ratios.len() as f64) as f32)
    }

    /// Max body penetration in millimetres at the current positions.
    pub fn max_penetration_mm(&self, colliders: &[BodyCollider], clearance: f32) -> f32 {
        let mut worst = 0.0f32;
        for p in &self.positions {
            for c in colliders {
                let (sdf, _) = c.sdf_and_normal(*p);
                let pen = (clearance - sdf).max(0.0) * 1000.0;
                if pen > worst {
                    worst = pen;
                }
            }
        }
        worst
    }
}

fn solve_contacts(
    positions: &mut [Vec3],
    prev_x: &[Vec3],
    cols: &[BodyCollider],
    bounds: &[(Vec3, f32)],
    margin: f32,
    mu: f32,
) {
    let n = positions.len();
    for i in 0..n {
        let mut p = positions[i];
        for (ci, c) in cols.iter().enumerate() {
            let (bc, br) = bounds.get(ci).copied().unwrap_or_else(|| c.bound_sphere());
            if br.is_finite() {
                let reach = br + margin + 0.02;
                if (p - bc).length_squared() > reach * reach {
                    continue;
                }
            }
            let (sdf, normal) = c.sdf_and_normal(p);
            let pen = margin - sdf;
            if pen > 0.0 {
                p += normal * pen;
                let relative = p - prev_x[i];
                let tangent = relative - normal * relative.dot(normal);
                let dist = tangent.length();
                if dist > 1e-8 && mu > 0.0 {
                    let corr = dist.min(mu * pen);
                    p -= tangent * (corr / dist);
                }
            }
        }
        positions[i] = p;
    }
}
