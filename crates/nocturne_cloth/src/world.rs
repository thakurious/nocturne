//! `ClothWorld`: multi-garment hybrid cloth scene with shared wind, body colliders
//! and per-garment backend selection.

use crate::body::BodyCollider;
use crate::gpu_nedo::{
    BatchStepStats, GarmentFrameOut, GpuFrameGarment, GpuGarmentInit, NeDoHeroGpu,
};
use crate::material::ClothMaterial;
use crate::mesh::ClothMesh;
use crate::model::{ClothConfig, ClothModel, PhysicsParams};
use crate::nedo::NeDoSolver;
use crate::weights::NeDoWeights;
use crate::wind::WindField;
use crate::xpbd::XpbdSolver;
use glam::Vec3;

/// Per-garment simulation backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClothBackend {
    /// Fast real-time sub-stepped XPBD with dihedral bending + aerodynamic wind.
    XpbdFast,
    /// Fused/batched WGSL NVIDIA NeDO learned-optimizer solver (GPU).
    NeDoHero,
    /// Deterministic CPU NeDO solver for headless tests and parity checks.
    NeDoCpu,
}

impl Default for ClothBackend {
    fn default() -> Self {
        ClothBackend::XpbdFast
    }
}

/// Handle to a cloth garment inside a [`ClothWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClothHandle(pub usize);

impl ClothHandle {
    pub fn index(self) -> usize {
        self.0
    }
}

/// Description of a cloth garment to add to a [`ClothWorld`].
#[derive(Clone, Debug)]
pub struct ClothDesc {
    pub rest: Vec<Vec3>,
    pub faces: Vec<[u32; 3]>,
    pub pinned: Vec<bool>,
    pub material: ClothMaterial,
    pub backend: ClothBackend,
    pub config: ClothConfig,
    pub pin_targets: Option<Vec<Vec3>>,
}

impl ClothDesc {
    pub fn new(
        rest: Vec<Vec3>,
        faces: Vec<[u32; 3]>,
        pinned: Vec<bool>,
        material: ClothMaterial,
        backend: ClothBackend,
    ) -> Self {
        Self {
            rest,
            faces,
            pinned,
            material,
            backend,
            config: ClothConfig::default(),
            pin_targets: None,
        }
    }

    pub fn with_config(mut self, config: ClothConfig) -> Self {
        self.config = config;
        self
    }

    pub fn from_mesh(mesh: &ClothMesh, material: ClothMaterial, backend: ClothBackend) -> Self {
        Self::new(
            mesh.rest.clone(),
            mesh.faces.clone(),
            mesh.pinned.clone(),
            material,
            backend,
        )
    }
}

enum BackendState {
    Xpbd(XpbdSolver),
    NeDoCpu(NeDoSolver),
    NeDoHero,
}

struct GarmentSlot {
    model: ClothModel,
    backend: ClothBackend,
    config: ClothConfig,
    positions: Vec<Vec3>,
    velocity: Vec<Vec3>,
    pin_targets: Vec<Vec3>,
    colliders_override: Option<Vec<BodyCollider>>,
    last_colliders: Vec<BodyCollider>,
    state: BackendState,
}

struct StepInput {
    pin_targets: Vec<Vec3>,
    colliders: Vec<BodyCollider>,
    prev_colliders: Vec<BodyCollider>,
}

/// Multi-garment cloth world.
pub struct ClothWorld {
    pub wind: WindField,
    pub physics: PhysicsParams,
    pub colliders: Vec<BodyCollider>,
    garments: Vec<Option<GarmentSlot>>,
    active: usize,
    weights: Option<NeDoWeights>,
    gpu_device: Option<wgpu::Device>,
    gpu_queue: Option<wgpu::Queue>,
    batch: Option<NeDoHeroGpu>,
    batch_order: Vec<usize>,
    batch_dirty: bool,
    pub time: f32,
}

impl ClothWorld {
    /// Create a CPU-only world (XpbdFast / NeDoCpu backends).
    pub fn new(wind: WindField) -> Self {
        Self {
            wind,
            physics: PhysicsParams::default(),
            colliders: Vec::new(),
            garments: Vec::new(),
            active: 0,
            weights: None,
            gpu_device: None,
            gpu_queue: None,
            batch: None,
            batch_order: Vec::new(),
            batch_dirty: false,
            time: 0.0,
        }
    }

    /// Create a world with a GPU device/queue for `ClothBackend::NeDoHero`.
    pub fn with_gpu(wind: WindField, device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mut w = Self::new(wind);
        w.attach_gpu(device, queue);
        w
    }

    /// Attach (or replace) the GPU device/queue used by `NeDoHero` garments.
    pub fn attach_gpu(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.gpu_device = Some(device.clone());
        self.gpu_queue = Some(queue.clone());
        self.batch = None;
        self.batch_dirty = true;
    }

    fn weights_copy(&mut self) -> Result<NeDoWeights, String> {
        if self.weights.is_none() {
            self.weights = Some(NeDoWeights::embedded()?);
        }
        Ok(self.weights.as_ref().unwrap().clone())
    }

    /// Add a cloth garment and return its handle.
    pub fn add_cloth(&mut self, desc: ClothDesc) -> Result<ClothHandle, String> {
        let model = ClothModel::new(desc.rest, desc.faces, desc.pinned, desc.material)?;
        let pin_count = model.pin_vertices.len();
        let pin_targets = match desc.pin_targets {
            Some(t) => {
                if t.len() != pin_count {
                    return Err(format!(
                        "pin_targets length {} != pinned vertices {pin_count}",
                        t.len()
                    ));
                }
                t
            }
            None => model
                .pin_vertices
                .iter()
                .map(|&v| model.rest[v as usize])
                .collect(),
        };
        let n = model.rest.len();
        let positions = model.rest.clone();
        let velocity = vec![Vec3::ZERO; n];
        let state = match desc.backend {
            ClothBackend::XpbdFast => {
                BackendState::Xpbd(XpbdSolver::new(model.clone(), self.physics, desc.config))
            }
            ClothBackend::NeDoCpu => {
                let weights = self.weights_copy()?;
                BackendState::NeDoCpu(NeDoSolver::new(
                    model.clone(),
                    weights,
                    self.physics,
                    desc.config,
                ))
            }
            ClothBackend::NeDoHero => {
                self.batch_dirty = true;
                BackendState::NeDoHero
            }
        };
        let slot = GarmentSlot {
            model,
            backend: desc.backend,
            config: desc.config,
            positions,
            velocity,
            pin_targets,
            colliders_override: None,
            last_colliders: Vec::new(),
            state,
        };
        let idx = if let Some(i) = self.garments.iter().position(|g| g.is_none()) {
            self.garments[i] = Some(slot);
            i
        } else {
            self.garments.push(Some(slot));
            self.garments.len() - 1
        };
        self.active += 1;
        Ok(ClothHandle(idx))
    }

    /// Convenience constructor from raw geometry.
    pub fn add_garment(
        &mut self,
        rest: Vec<Vec3>,
        faces: Vec<[u32; 3]>,
        pinned: Vec<bool>,
        material: ClothMaterial,
        backend: ClothBackend,
    ) -> Result<ClothHandle, String> {
        self.add_cloth(ClothDesc::new(rest, faces, pinned, material, backend))
    }

    /// Convenience constructor from a [`ClothMesh`] helper result.
    pub fn add_mesh(
        &mut self,
        mesh: &ClothMesh,
        material: ClothMaterial,
        backend: ClothBackend,
    ) -> Result<ClothHandle, String> {
        self.add_cloth(ClothDesc::from_mesh(mesh, material, backend))
    }

    pub fn remove_cloth(&mut self, handle: ClothHandle) -> bool {
        if let Some(slot) = self.garments.get_mut(handle.0) {
            if slot.take().is_some() {
                self.active -= 1;
                self.batch_dirty = true;
                return true;
            }
        }
        false
    }

    pub fn len(&self) -> usize {
        self.active
    }

    pub fn is_empty(&self) -> bool {
        self.active == 0
    }

    pub fn set_colliders(&mut self, colliders: &[BodyCollider]) {
        self.colliders = colliders.to_vec();
    }

    pub fn set_garment_colliders(
        &mut self,
        handle: ClothHandle,
        colliders: Option<Vec<BodyCollider>>,
    ) -> Result<(), String> {
        let slot = self
            .garments
            .get_mut(handle.0)
            .and_then(|s| s.as_mut())
            .ok_or_else(|| format!("invalid cloth handle {}", handle.0))?;
        slot.colliders_override = colliders;
        Ok(())
    }

    pub fn set_pin_targets(&mut self, handle: ClothHandle, targets: &[Vec3]) -> Result<(), String> {
        let slot = self
            .garments
            .get_mut(handle.0)
            .and_then(|s| s.as_mut())
            .ok_or_else(|| format!("invalid cloth handle {}", handle.0))?;
        if targets.len() != slot.model.pin_vertices.len() {
            return Err(format!(
                "pin target count {} != pinned vertices {}",
                targets.len(),
                slot.model.pin_vertices.len()
            ));
        }
        if targets.iter().any(|p| !p.is_finite()) {
            return Err("non-finite pin target".into());
        }
        slot.pin_targets = targets.to_vec();
        Ok(())
    }

    pub fn set_backend(&mut self, handle: ClothHandle, backend: ClothBackend) -> Result<(), String> {
        let idx = handle.0;
        let old_backend = {
            let slot = self
                .garments
                .get_mut(idx)
                .and_then(|s| s.as_mut())
                .ok_or_else(|| format!("invalid cloth handle {}", handle.0))?;
            slot.backend
        };
        if old_backend == backend {
            return Ok(());
        }
        let weights_opt = if backend == ClothBackend::NeDoCpu {
            Some(self.weights_copy()?)
        } else {
            None
        };
        let slot = self.garments[idx].as_mut().unwrap();
        slot.backend = backend;
        slot.positions = slot.model.rest.clone();
        slot.velocity = vec![Vec3::ZERO; slot.model.rest.len()];
        slot.last_colliders.clear();
        slot.state = match backend {
            ClothBackend::XpbdFast => {
                BackendState::Xpbd(XpbdSolver::new(slot.model.clone(), self.physics, slot.config))
            }
            ClothBackend::NeDoCpu => BackendState::NeDoCpu(NeDoSolver::new(
                slot.model.clone(),
                weights_opt.unwrap(),
                self.physics,
                slot.config,
            )),
            ClothBackend::NeDoHero => BackendState::NeDoHero,
        };
        if old_backend == ClothBackend::NeDoHero || backend == ClothBackend::NeDoHero {
            self.batch_dirty = true;
        }
        Ok(())
    }

    pub fn positions(&self, handle: ClothHandle) -> Option<&[Vec3]> {
        self.garments
            .get(handle.0)
            .and_then(|s| s.as_ref())
            .map(|s| s.positions.as_slice())
    }

    pub fn velocity(&self, handle: ClothHandle) -> Option<&[Vec3]> {
        self.garments
            .get(handle.0)
            .and_then(|s| s.as_ref())
            .map(|s| s.velocity.as_slice())
    }

    pub fn model(&self, handle: ClothHandle) -> Option<&ClothModel> {
        self.garments
            .get(handle.0)
            .and_then(|s| s.as_ref())
            .map(|s| &s.model)
    }

    pub fn backend(&self, handle: ClothHandle) -> Option<ClothBackend> {
        self.garments
            .get(handle.0)
            .and_then(|s| s.as_ref())
            .map(|s| s.backend)
    }

    pub fn pin_targets(&self, handle: ClothHandle) -> Option<&[Vec3]> {
        self.garments
            .get(handle.0)
            .and_then(|s| s.as_ref())
            .map(|s| s.pin_targets.as_slice())
    }

    /// Last-step GPU batch telemetry (if a `NeDoHero` batch has been built/stepped).
    pub fn batch_stats(&self) -> Option<BatchStepStats> {
        self.batch.as_ref().map(|b| b.last_stats())
    }

    /// Mutable access to a garment's config (marks the GPU batch dirty if needed).
    pub fn config_mut(&mut self, handle: ClothHandle) -> Option<&mut ClothConfig> {
        if let Some(slot) = self.garments.get_mut(handle.0).and_then(|s| s.as_mut()) {
            if slot.backend == ClothBackend::NeDoHero {
                self.batch_dirty = true;
            }
            Some(&mut slot.config)
        } else {
            None
        }
    }

    fn rebuild_batch_if_needed(&mut self) -> Result<(), String> {
        if !self.batch_dirty && self.batch.is_some() {
            return Ok(());
        }
        self.batch_order.clear();
        let hero_indices: Vec<usize> = self
            .garments
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                Some(slot) if slot.backend == ClothBackend::NeDoHero => Some(i),
                _ => None,
            })
            .collect();
        if hero_indices.is_empty() {
            self.batch = None;
            self.batch_dirty = false;
            return Ok(());
        }
        let device = self
            .gpu_device
            .clone()
            .ok_or_else(|| "ClothBackend::NeDoHero requires ClothWorld::with_gpu / attach_gpu".to_string())?;
        let queue = self
            .gpu_queue
            .clone()
            .ok_or_else(|| "ClothBackend::NeDoHero requires a GPU queue".to_string())?;
        let weights = self.weights_copy()?;
        let mut inits = Vec::with_capacity(hero_indices.len());
        for &idx in &hero_indices {
            let slot = self.garments[idx].as_ref().unwrap();
            inits.push(GpuGarmentInit {
                model: slot.model.clone(),
                config: slot.config,
                positions: slot.positions.clone(),
                velocity: slot.velocity.clone(),
                pin_targets: slot.pin_targets.clone(),
            });
        }
        let batch = NeDoHeroGpu::new_batch(&device, &queue, &weights, &inits)?;
        self.batch = Some(batch);
        self.batch_order = hero_indices;
        self.batch_dirty = false;
        Ok(())
    }

    fn current_colliders(slot: &GarmentSlot, shared: &[BodyCollider]) -> Vec<BodyCollider> {
        match &slot.colliders_override {
            Some(list) => list.clone(),
            None => shared.to_vec(),
        }
    }

    /// Advance the whole world by `dt` seconds.
    pub fn step(&mut self, dt: f32) -> Result<(), String> {
        if dt <= 0.0 || !dt.is_finite() {
            return Err(format!("invalid dt {dt}"));
        }
        self.rebuild_batch_if_needed()?;

        // Build per-garment inputs before borrowing slots mutably.
        let mut inputs: Vec<Option<StepInput>> = Vec::with_capacity(self.garments.len());
        for slot_opt in &self.garments {
            match slot_opt {
                Some(slot) => {
                    let colliders = Self::current_colliders(slot, &self.colliders);
                    let prev_colliders = if slot.last_colliders.len() == colliders.len() {
                        slot.last_colliders.clone()
                    } else {
                        colliders.clone()
                    };
                    inputs.push(Some(StepInput {
                        pin_targets: slot.pin_targets.clone(),
                        colliders,
                        prev_colliders,
                    }));
                }
                None => inputs.push(None),
            }
        }

        // Submit the fused/batched NeDoHero GPU command chain first so CPU XPBD
        // garments can overlap with GPU execution.
        if let Some(batch) = self.batch.as_mut() {
            let frame_garments: Vec<GpuFrameGarment> = self
                .batch_order
                .iter()
                .map(|&idx| {
                    let inp = inputs[idx].as_ref().unwrap();
                    GpuFrameGarment {
                        pin_targets: &inp.pin_targets,
                        colliders: &inp.colliders,
                        prev_colliders: &inp.prev_colliders,
                    }
                })
                .collect();
            batch.begin_frame(
                &frame_garments,
                dt,
                self.time + dt,
                &self.wind,
                &self.physics,
            )?;
        }

        // Step CPU garments (XpbdFast / NeDoCpu), in parallel across garments.
        let wind = self.wind;
        let physics = self.physics;
        {
            let mut cpu_slots: Vec<(usize, &mut GarmentSlot)> = Vec::new();
            for (i, slot_opt) in self.garments.iter_mut().enumerate() {
                if let Some(slot) = slot_opt.as_mut() {
                    if !matches!(slot.backend, ClothBackend::NeDoHero) && inputs[i].is_some() {
                        cpu_slots.push((i, slot));
                    }
                }
            }
            use rayon::prelude::*;
            if cpu_slots.len() <= 1 {
                for (i, slot) in cpu_slots.iter_mut() {
                    let inp = inputs[*i].as_ref().unwrap();
                    step_cpu_slot(slot, inp, dt, &wind, &physics)?;
                }
            } else {
                let results: Result<Vec<()>, String> = cpu_slots
                    .par_iter_mut()
                    .map(|(i, slot)| {
                        let inp = inputs[*i].as_ref().unwrap();
                        step_cpu_slot(slot, inp, dt, &wind, &physics)
                    })
                    .collect();
                results?;
            }
        }

        // Finish GPU readback and publish host-visible positions for NeDoHero garments.
        let hero_outs: Option<Vec<GarmentFrameOut>> = match self.batch.as_mut() {
            Some(batch) => Some(batch.end_frame()?),
            None => None,
        };
        if let Some(outs) = hero_outs {
            for (k, &slot_idx) in self.batch_order.iter().enumerate() {
                let slot = self.garments[slot_idx].as_mut().unwrap();
                let out = &outs[k];
                if out.positions.len() != slot.positions.len() {
                    return Err(format!(
                        "NeDoHero batch output length mismatch {} vs {}",
                        out.positions.len(),
                        slot.positions.len()
                    ));
                }
                slot.positions.copy_from_slice(&out.positions);
                slot.velocity.copy_from_slice(&out.velocity);
                if let Some(inp) = inputs[slot_idx].as_ref() {
                    slot.last_colliders = inp.colliders.clone();
                }
            }
        }

        // Update last colliders for CPU garments and publish their positions/velocity.
        for (i, slot_opt) in self.garments.iter_mut().enumerate() {
            if let Some(slot) = slot_opt.as_mut() {
                if let Some(inp) = inputs[i].as_ref() {
                    if !matches!(slot.backend, ClothBackend::NeDoHero) {
                        match &mut slot.state {
                            BackendState::Xpbd(s) => {
                                slot.positions.copy_from_slice(&s.positions);
                                slot.velocity.copy_from_slice(&s.velocity);
                            }
                            BackendState::NeDoCpu(s) => {
                                slot.positions.copy_from_slice(&s.positions);
                                slot.velocity.copy_from_slice(&s.velocity);
                            }
                            BackendState::NeDoHero => {}
                        }
                        slot.last_colliders = inp.colliders.clone();
                    }
                }
            }
        }

        self.time += dt;
        Ok(())
    }
}

fn step_cpu_slot(
    slot: &mut GarmentSlot,
    inp: &StepInput,
    dt: f32,
    wind: &WindField,
    physics: &PhysicsParams,
) -> Result<(), String> {
    match &mut slot.state {
        BackendState::Xpbd(solver) => {
            solver.params = *physics;
            solver.config = slot.config;
            solver.step_frame(dt, wind, &inp.pin_targets, &inp.colliders)
        }
        BackendState::NeDoCpu(solver) => {
            solver.params = *physics;
            solver.config = slot.config;
            solver.step_frame(dt, wind, &inp.pin_targets, &inp.colliders)
        }
        BackendState::NeDoHero => Ok(()),
    }
}

impl Default for ClothWorld {
    fn default() -> Self {
        Self::new(WindField::default())
    }
}
