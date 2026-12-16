//! Clean deterministic CPU NeDO solver (`ClothBackend::NeDoCpu`) for headless tests.

use crate::body::{project_clearance_bodies, BodyCollider};
use crate::model::{
    compute_gradient, ClothConfig, ClothModel, Control, InitMode, PhysicsParams,
};
use crate::weights::{History, NeDoWeights, OptScratch};
use crate::wind::WindField;
use glam::Vec3;

pub struct NeDoSolver {
    pub model: ClothModel,
    pub weights: NeDoWeights,
    pub params: PhysicsParams,
    pub config: ClothConfig,
    pub positions: Vec<Vec3>,
    pub velocity: Vec<Vec3>,
    pub previous_velocity: Option<Vec<Vec3>>,
    pub history: Option<History>,
    pub time: f32,
    last_pin_targets: Vec<Vec3>,
    last_colliders: Vec<BodyCollider>,
    scratch: OptScratch,
    grad_buf: Vec<Vec3>,
    inertial: Vec<Vec3>,
    candidate: Vec<Vec3>,
    target: Vec<Vec3>,
    grad_f: Vec<[f32; 3]>,
    update_f: Vec<[f32; 3]>,
}

impl NeDoSolver {
    pub fn new(
        model: ClothModel,
        weights: NeDoWeights,
        params: PhysicsParams,
        config: ClothConfig,
    ) -> Self {
        let n = model.rest.len();
        let last_pin_targets: Vec<Vec3> = model
            .pin_vertices
            .iter()
            .map(|&v| model.rest[v as usize])
            .collect();
        Self {
            positions: model.rest.clone(),
            velocity: vec![Vec3::ZERO; n],
            previous_velocity: None,
            history: None,
            time: 0.0,
            last_pin_targets,
            last_colliders: Vec::new(),
            scratch: OptScratch::default(),
            grad_buf: vec![Vec3::ZERO; n],
            inertial: vec![Vec3::ZERO; n],
            candidate: vec![Vec3::ZERO; n],
            target: vec![Vec3::ZERO; n],
            grad_f: vec![[0.0; 3]; n],
            update_f: vec![[0.0; 3]; n],
            model,
            weights,
            params,
            config,
        }
    }

    pub fn reset(&mut self) {
        let n = self.model.rest.len();
        self.positions = self.model.rest.clone();
        self.velocity = vec![Vec3::ZERO; n];
        self.previous_velocity = None;
        self.history = None;
        self.time = 0.0;
        self.last_pin_targets = self
            .model
            .pin_vertices
            .iter()
            .map(|&v| self.model.rest[v as usize])
            .collect();
        self.last_colliders.clear();
    }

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
        let substeps = self.config.substeps.max(1);
        let dt = frame_dt / substeps as f32;
        for s in 1..=substeps {
            let alpha = s as f32 / substeps as f32;
            let t_sub = self.time + frame_dt * alpha;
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
            let prev_cols = self.last_colliders.clone();
            let control = Control { pin_targets: pins, colliders: cols };
            self.step_substep(&control, &prev_cols, wind, dt, t_sub)?;
        }
        self.last_pin_targets = pin_targets.to_vec();
        self.last_colliders = colliders.to_vec();
        self.time += frame_dt;
        Ok(())
    }

    fn step_substep(
        &mut self,
        control: &Control,
        prev_colliders: &[BodyCollider],
        wind: &WindField,
        dt: f32,
        time: f32,
    ) -> Result<(), String> {
        let n = self.model.rest.len();
        debug_assert_eq!(self.model.pin_vertices.len(), control.pin_targets.len());
        if self.previous_velocity.is_none() {
            self.previous_velocity = Some(self.velocity.clone());
        }
        let prev_vel = self.previous_velocity.clone().unwrap();
        let damping = if self.params.damping_rate != 0.0 {
            (-self.params.damping_rate * dt).exp()
        } else {
            1.0
        };
        let gravity_step = self.params.gravity * dt * dt;
        for i in 0..n {
            let v = self.velocity[i];
            let inert = self.positions[i] + v * (dt * damping);
            self.inertial[i] = inert;
            let target = match self.config.initialization {
                InitMode::Inertial => inert,
                InitMode::Gravity => Vec3::new(inert.x, inert.y - gravity_step, inert.z),
                InitMode::Adaptive => {
                    let dy = ((prev_vel[i].y - v.y) * dt).clamp(0.0, gravity_step);
                    Vec3::new(inert.x, inert.y - dy, inert.z)
                }
            };
            self.target[i] = target;
            self.candidate[i] = target;
        }
        for (k, &pv) in self.model.pin_vertices.iter().enumerate() {
            let pi = pv as usize;
            self.inertial[pi] = control.pin_targets[k];
            self.target[pi] = control.pin_targets[k];
            self.candidate[pi] = control.pin_targets[k];
        }
        if self.history.is_none() {
            self.history = Some(History::zeros(n, self.weights.initial_scale));
        }
        let colliders = &control.colliders;
        let iterations = self.config.iterations.max(1);
        for _ in 0..iterations {
            compute_gradient(
                &self.model,
                &self.params,
                &self.candidate,
                &self.inertial,
                &self.positions,
                &self.velocity,
                dt,
                time,
                colliders,
                prev_colliders,
                wind,
                &mut self.grad_buf,
            );
            for i in 0..n {
                let g = self.grad_buf[i];
                self.grad_f[i] = [g.x, g.y, g.z];
            }
            let hist_ref = self.history.as_ref().unwrap();
            self.weights.forward(
                &self.grad_f,
                hist_ref,
                &self.model.pinned,
                &self.model.graph,
                &mut self.scratch,
            );
            let raw_ls = self.scratch.log_scale;
            for c in 0..3 {
                let clamped = raw_ls[c].min(self.config.max_log_scale);
                if clamped < raw_ls[c] {
                    let factor = (clamped - raw_ls[c]).exp();
                    for v in 0..n {
                        self.scratch.update[v][c] *= factor;
                    }
                    self.scratch.log_scale[c] = clamped;
                }
            }
            for i in 0..n {
                let cur = self.candidate[i];
                let u = self.scratch.update[i];
                let proposal = Vec3::new(cur.x + u[0], cur.y + u[1], cur.z + u[2]);
                let delta = proposal - cur;
                self.candidate[i] = proposal;
                self.update_f[i] = [delta.x, delta.y, delta.z];
            }
            for (k, &pv) in self.model.pin_vertices.iter().enumerate() {
                let pi = pv as usize;
                self.candidate[pi] = control.pin_targets[k];
                self.update_f[pi] = [0.0; 3];
            }
            let hist = self.history.as_mut().unwrap();
            hist.last_gradient.copy_from_slice(&self.scratch.raw_gradient);
            hist.last_update.copy_from_slice(&self.update_f);
            hist.log_scale = self.scratch.log_scale;
        }
        project_clearance_bodies(&mut self.candidate, colliders, self.config.clearance_margin);
        if self.config.enforce_stretch_clamp {
            let lo = self.config.stretch_lo;
            let hi = self.config.stretch_hi;
            let sweeps = self.config.stretch_sweeps.max(1);
            self.clamp_stretch(lo, hi, sweeps);
            project_clearance_bodies(&mut self.candidate, colliders, self.config.clearance_margin);
        }
        let old_vel = self.velocity.clone();
        for i in 0..n {
            self.velocity[i] = (self.candidate[i] - self.positions[i]) / dt;
            self.positions[i] = self.candidate[i];
        }
        self.previous_velocity = Some(old_vel);
        Ok(())
    }

    fn clamp_stretch(&mut self, lo: f32, hi: f32, sweeps: u32) {
        for _ in 0..sweeps {
            for (e, &rl) in self.model.edges.iter().zip(&self.model.rest_edge_length) {
                let (i, j) = (e[0] as usize, e[1] as usize);
                let pi = self.model.pinned[i];
                let pj = self.model.pinned[j];
                if pi && pj {
                    continue;
                }
                let d = self.candidate[j] - self.candidate[i];
                let len = d.length();
                if len < 1e-12 {
                    continue;
                }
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
                        self.candidate[i] += corr * 0.5;
                        self.candidate[j] -= corr * 0.5;
                    }
                    (false, true) => self.candidate[i] += corr,
                    (true, false) => self.candidate[j] -= corr,
                    _ => {}
                }
            }
        }
    }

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
