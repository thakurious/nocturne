//! Four game cloth archetypes used by tests and the showcase:
//! hero cape, castle banner, pole flag and striding tunic skirt.

use crate::body::BodyCollider;
use crate::material::ClothMaterial;
use crate::mesh::ClothMesh;
use crate::model::{ClothConfig, Control, InitMode};
use crate::world::{ClothBackend, ClothDesc, ClothHandle, ClothWorld};
use glam::{Mat4, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GarmentKind {
    Cape,
    Banner,
    Flag,
    Tunic,
}

#[derive(Clone)]
pub struct ArchetypeGarment {
    pub kind: GarmentKind,
    pub name: &'static str,
    pub mesh: ClothMesh,
    pub material: ClothMaterial,
    local_pins: Vec<Vec3>,
    root_base: Vec3,
    yaw0: f32,
}

impl ArchetypeGarment {
    pub fn build(kind: GarmentKind) -> Result<Self, String> {
        match kind {
            GarmentKind::Cape => Self::build_cape(),
            GarmentKind::Banner => Self::build_banner(),
            GarmentKind::Flag => Self::build_flag(),
            GarmentKind::Tunic => Self::build_tunic(),
        }
    }

    pub fn config_for(&self, backend: ClothBackend) -> ClothConfig {
        let base = ClothConfig {
            clearance_margin: 0.004,
            enforce_stretch_clamp: true,
            stretch_lo: 0.94,
            stretch_hi: 1.04,
            stretch_sweeps: 48,
            max_log_scale: 0.015f32.ln(),
            initialization: InitMode::Adaptive,
            ..ClothConfig::default()
        };
        match backend {
            ClothBackend::XpbdFast => ClothConfig {
                substeps: 20,
                iterations: 2,
                ..base
            },
            ClothBackend::NeDoHero => ClothConfig {
                substeps: 1,
                iterations: 8,
                ..base
            },
            ClothBackend::NeDoCpu => ClothConfig {
                substeps: 1,
                iterations: 12,
                ..base
            },
        }
    }

    /// Add this archetype to a world with the given backend and initial t=0 controls.
    pub fn add_to_world(
        &self,
        world: &mut ClothWorld,
        backend: ClothBackend,
    ) -> Result<ClothHandle, String> {
        let ctrl0 = self.control_at(0.0);
        let desc = ClothDesc {
            rest: self.mesh.rest.clone(),
            faces: self.mesh.faces.clone(),
            pinned: self.mesh.pinned.clone(),
            material: self.material,
            backend,
            config: self.config_for(backend),
            pin_targets: Some(ctrl0.pin_targets),
        };
        let handle = world.add_cloth(desc)?;
        world.set_garment_colliders(handle, Some(ctrl0.colliders))?;
        Ok(handle)
    }

    /// Update the world's pin targets and collider rig for this archetype at time `t`.
    pub fn apply_control(
        &self,
        world: &mut ClothWorld,
        handle: ClothHandle,
        t: f32,
    ) -> Result<Control, String> {
        let ctrl = self.control_at(t);
        world.set_pin_targets(handle, &ctrl.pin_targets)?;
        world.set_garment_colliders(handle, Some(ctrl.colliders.clone()))?;
        Ok(ctrl)
    }

    pub fn control_at(&self, t: f32) -> Control {
        match self.kind {
            GarmentKind::Cape => self.control_cape(t),
            GarmentKind::Banner => Control {
                pin_targets: self.local_pins.clone(),
                colliders: vec![BodyCollider::ground_plane(0.0)],
            },
            GarmentKind::Flag => Control {
                pin_targets: self.local_pins.clone(),
                colliders: vec![
                    BodyCollider::ground_plane(0.0),
                    BodyCollider::capsule(Vec3::new(3.0, 0.0, 0.25), Vec3::new(3.0, 3.9, 0.25), 0.055),
                ],
            },
            GarmentKind::Tunic => self.control_tunic(t),
        }
    }

    fn root_cape_tunic(&self, t: f32) -> Mat4 {
        match self.kind {
            GarmentKind::Cape => {
                let pos = self.root_base
                    + Vec3::new(
                        0.22 * (0.8 * t).sin(),
                        0.012 * (1.6 * t).sin(),
                        0.08 * (1.0 - (0.8 * t).cos()),
                    );
                let yaw = self.yaw0 + 0.35 * (0.8 * t).sin();
                Mat4::from_translation(pos) * Mat4::from_rotation_y(yaw)
            }
            GarmentKind::Tunic => {
                let pos = self.root_base
                    + Vec3::new(0.26 * (1.05 * t).sin(), 0.0, 0.10 * (0.6 * t).sin());
                let yaw = self.yaw0 + 0.16 * (1.05 * t).sin();
                Mat4::from_translation(pos) * Mat4::from_rotation_y(yaw)
            }
            _ => Mat4::IDENTITY,
        }
    }

    fn control_cape(&self, t: f32) -> Control {
        let root = self.root_cape_tunic(t);
        let pins: Vec<Vec3> = self
            .local_pins
            .iter()
            .map(|&p| root.transform_point3(p))
            .collect();
        let mut local_cols: Vec<(Vec3, Vec3, f32)> = Vec::new();
        local_cols.push((Vec3::new(0.0, 0.95, 0.0), Vec3::new(0.0, 1.42, 0.0), 0.16));
        local_cols.push((Vec3::new(-0.22, 1.44, 0.0), Vec3::new(0.22, 1.44, 0.0), 0.095));
        local_cols.push((Vec3::new(0.0, 1.46, 0.0), Vec3::new(0.0, 1.58, 0.0), 0.055));
        local_cols.push((Vec3::new(0.0, 1.66, 0.0), Vec3::new(0.0, 1.66, 0.0), 0.105));
        let sw_l = 0.42 * (1.4 * t).sin();
        let sw_r = -0.42 * (1.4 * t).sin();
        for (side, swing) in [(-1.0f32, sw_l), (1.0f32, sw_r)] {
            let shoulder = Vec3::new(side * 0.27, 1.43, 0.0);
            let dir = Mat4::from_rotation_x(swing)
                .transform_vector3(Vec3::new(side * 0.05, -0.44, 0.0));
            let hand = shoulder + dir;
            local_cols.push((shoulder, hand, 0.06));
            local_cols.push((hand, hand, 0.055));
        }
        for side in [-1.0f32, 1.0f32] {
            let hip = Vec3::new(side * 0.09, 0.92, 0.0);
            let knee = Vec3::new(side * 0.095, 0.50, 0.0);
            let ankle = Vec3::new(side * 0.10, 0.08, 0.0);
            local_cols.push((hip, knee, 0.075));
            local_cols.push((knee, ankle, 0.06));
            local_cols.push((ankle, ankle + Vec3::new(0.0, -0.02, 0.10), 0.05));
        }
        let mut colliders: Vec<BodyCollider> = local_cols
            .into_iter()
            .map(|(a, b, r)| {
                let wa = root.transform_point3(a);
                let wb = root.transform_point3(b);
                if (wa - wb).length() < 1e-4 {
                    BodyCollider::sphere(wa, r)
                } else {
                    BodyCollider::capsule(wa, wb, r)
                }
            })
            .collect();
        colliders.push(BodyCollider::ground_plane(0.0));
        Control { pin_targets: pins, colliders }
    }

    fn control_tunic(&self, t: f32) -> Control {
        let root = self.root_cape_tunic(t);
        let pins: Vec<Vec3> = self
            .local_pins
            .iter()
            .map(|&p| root.transform_point3(p))
            .collect();
        let mut local_cols: Vec<(Vec3, Vec3, f32)> = Vec::new();
        local_cols.push((Vec3::new(0.0, 0.86, 0.0), Vec3::new(0.0, 1.0, 0.0), 0.145));
        local_cols.push((Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.42, 0.0), 0.145));
        local_cols.push((Vec3::new(-0.20, 1.44, 0.0), Vec3::new(0.20, 1.44, 0.0), 0.085));
        local_cols.push((Vec3::new(0.0, 1.48, 0.0), Vec3::new(0.0, 1.56, 0.0), 0.05));
        local_cols.push((Vec3::new(0.0, 1.63, 0.0), Vec3::new(0.0, 1.63, 0.0), 0.10));
        let phi = std::f32::consts::TAU * 1.15 * t;
        for (side, phase) in [(-1.0f32, 0.0f32), (1.0f32, std::f32::consts::PI)] {
            let sw = 0.36 * (phi + phase).sin();
            let shoulder = Vec3::new(side * 0.25, 1.42, 0.0);
            let dir = Mat4::from_rotation_x(sw)
                .transform_vector3(Vec3::new(side * 0.06, -0.42, 0.0));
            let hand = shoulder + dir;
            local_cols.push((shoulder, hand, 0.058));
            local_cols.push((hand, hand, 0.052));
        }
        for (side, phase) in [(-1.0f32, 0.0f32), (1.0f32, std::f32::consts::PI)] {
            let s = phi + phase;
            let hip_angle = 0.45 * s.sin();
            let knee_bend = 0.50 * (0.5 + 0.5 * (2.0 * s + 0.8).sin());
            let hip = Vec3::new(side * 0.085, 0.86, 0.0);
            let thigh_dir = Mat4::from_rotation_x(hip_angle).transform_vector3(Vec3::new(0.0, -1.0, 0.0));
            let knee = hip + thigh_dir * 0.40;
            let shin_angle = hip_angle + knee_bend;
            let shin_dir = Mat4::from_rotation_x(shin_angle).transform_vector3(Vec3::new(0.0, -1.0, 0.0));
            let ankle = knee + shin_dir * 0.42;
            local_cols.push((hip, knee, 0.072));
            local_cols.push((knee, ankle, 0.058));
            let toe = ankle + Mat4::from_rotation_x(shin_angle).transform_vector3(Vec3::new(0.0, -0.02, 0.11));
            local_cols.push((ankle, toe, 0.05));
        }
        let mut colliders: Vec<BodyCollider> = local_cols
            .into_iter()
            .map(|(a, b, r)| {
                let wa = root.transform_point3(a);
                let wb = root.transform_point3(b);
                if (wa - wb).length() < 1e-4 {
                    BodyCollider::sphere(wa, r)
                } else {
                    BodyCollider::capsule(wa, wb, r)
                }
            })
            .collect();
        colliders.push(BodyCollider::ground_plane(0.0));
        Control { pin_targets: pins, colliders }
    }

    fn build_cape() -> Result<Self, String> {
        let cols = 20usize;
        let rows = 28usize;
        let root_base = Vec3::new(-2.35, 0.0, 0.15);
        let yaw0 = -0.25f32;
        let t0 = Mat4::from_translation(root_base) * Mat4::from_rotation_y(yaw0);
        let mut local = Vec::with_capacity(cols * rows);
        let mut uvs = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            for c in 0..cols {
                let fx = c as f32 / (cols - 1) as f32;
                let fy = r as f32 / (rows - 1) as f32;
                let x = (fx - 0.5) * 0.64;
                let y = 1.48 - fy * 1.06;
                let z = -0.165 - 0.085 * (1.0 - (x / 0.32).powi(2)).max(0.0);
                local.push(Vec3::new(x, y, z));
                uvs.push([fx, fy]);
            }
        }
        let mut faces = Vec::new();
        for r in 0..rows - 1 {
            for c in 0..cols - 1 {
                let a = (r * cols + c) as u32;
                let b = a + 1;
                let d = a + cols as u32;
                let e = d + 1;
                faces.push([a, b, d]);
                faces.push([b, e, d]);
            }
        }
        let mut pinned = vec![false; cols * rows];
        for c in 0..cols {
            pinned[c] = true;
        }
        let rest: Vec<Vec3> = local.iter().map(|&p| t0.transform_point3(p)).collect();
        let local_pins: Vec<Vec3> = (0..cols).map(|c| local[c]).collect();
        let mesh = ClothMesh {
            rest,
            faces,
            pinned,
            uvs,
            colors: vec![[1.0, 1.0, 1.0, 1.0]; cols * rows],
            cols,
            rows,
        };
        Ok(Self {
            kind: GarmentKind::Cape,
            name: "hero_cape",
            mesh,
            material: ClothMaterial::HEAVY_CLOAK,
            local_pins,
            root_base,
            yaw0,
        })
    }

    fn build_banner() -> Result<Self, String> {
        let cols = 16usize;
        let rows = 32usize;
        let w = 1.0f32;
        let h = 1.70f32;
        let top_y = 2.72f32;
        let z = 1.55f32;
        let mut mesh = crate::mesh::build_grid_cloth(cols, rows, w, h, Vec3::new(0.0, top_y, z));
        mesh.uvs.clear();
        for r in 0..rows {
            for c in 0..cols {
                let fx = c as f32 / (cols - 1) as f32;
                let fy = r as f32 / (rows - 1) as f32;
                mesh.uvs.push([fx, fy]);
            }
        }
        let mesh = mesh.pin_row(0);
        let local_pins: Vec<Vec3> = (0..cols).map(|c| mesh.rest[c]).collect();
        Ok(Self {
            kind: GarmentKind::Banner,
            name: "castle_banner",
            mesh,
            material: ClothMaterial::BANNER_CANVAS,
            local_pins,
            root_base: Vec3::ZERO,
            yaw0: 0.0,
        })
    }

    fn build_flag() -> Result<Self, String> {
        let cols = 26usize;
        let rows = 16usize;
        let width = 1.60f32;
        let height = 1.0f32;
        let hoist_x = 2.94f32;
        let top_y = 3.62f32;
        let z = 0.25f32;
        let mut rest = Vec::with_capacity(cols * rows);
        let mut uvs = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            for c in 0..cols {
                let fx = c as f32 / (cols - 1) as f32;
                let fy = r as f32 / (rows - 1) as f32;
                rest.push(Vec3::new(hoist_x - fx * width, top_y - fy * height, z));
                uvs.push([fx, fy]);
            }
        }
        let mut faces = Vec::with_capacity((cols - 1) * (rows - 1) * 2);
        for r in 0..rows - 1 {
            for c in 0..cols - 1 {
                let a = (r * cols + c) as u32;
                let b = a + 1;
                let d = a + cols as u32;
                let e = d + 1;
                faces.push([a, b, d]);
                faces.push([b, e, d]);
            }
        }
        let mut pinned = vec![false; cols * rows];
        for r in 0..rows {
            pinned[r * cols] = true;
        }
        let local_pins: Vec<Vec3> = (0..rows).map(|r| rest[r * cols]).collect();
        let mesh = ClothMesh {
            rest,
            faces,
            pinned,
            uvs,
            colors: vec![[1.0, 1.0, 1.0, 1.0]; cols * rows],
            cols,
            rows,
        };
        Ok(Self {
            kind: GarmentKind::Flag,
            name: "pole_flag",
            mesh,
            material: ClothMaterial::FLAG_RIPSTOP,
            local_pins,
            root_base: Vec3::ZERO,
            yaw0: 0.0,
        })
    }

    fn build_tunic() -> Result<Self, String> {
        let cols = 28usize;
        let rows = 18usize;
        let root_base = Vec3::new(0.85, 0.0, -0.35);
        let yaw0 = -0.18f32;
        let t0 = Mat4::from_translation(root_base) * Mat4::from_rotation_y(yaw0);
        let top_y = 1.02f32;
        let height = 0.56f32;
        let r_top = 0.158f32;
        let r_bot = 0.305f32;
        let skirt = crate::mesh::build_cylinder_skirt(
            cols,
            rows,
            r_top,
            r_bot,
            height,
            Vec3::new(0.0, top_y, 0.0),
        );
        let mut mesh = skirt.pin_row(0).transform(t0);
        let mut colors = vec![[1.0, 1.0, 1.0, 1.0]; cols * rows];
        for r in 0..rows {
            for c in 0..cols {
                colors[r * cols + c] = if r < 2 {
                    [0.50, 0.20, 0.24, 1.0]
                } else if r == 2 {
                    [0.85, 0.78, 0.68, 1.0]
                } else {
                    [1.0, 1.0, 1.0, 1.0]
                };
            }
        }
        mesh.colors = colors;
        let local_pins: Vec<Vec3> = (0..cols)
            .map(|c| t0.inverse().transform_point3(mesh.rest[c]))
            .collect();
        // local_pins are in un-transformed local space so control_at can transform by animated root.
        let local_pins: Vec<Vec3> = local_pins;
        Ok(Self {
            kind: GarmentKind::Tunic,
            name: "tunic_skirt",
            mesh,
            material: ClothMaterial::WOOL,
            local_pins,
            root_base,
            yaw0,
        })
    }
}
