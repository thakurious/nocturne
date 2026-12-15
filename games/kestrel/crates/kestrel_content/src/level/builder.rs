//! level::builder: mesh/material registry, piece placement with LODs, collision bookkeeping.

use crate::kit::{self, Assembly, Piece};
use crate::materials::MaterialKind;
use crate::types::*;
use nocturne_procgen::meshkit::{Detail, MeshExt};
use glam::{Quat, Vec2, Vec3};
use nocturne_core::{Heightfield, MeshData, Obb, SurfaceKind, Transform};
use std::collections::HashMap;

pub struct PieceSet {
    pub piece: Piece,
    pub mesh_ix: Vec<usize>,
}

pub struct Builder {
    pub hf: Heightfield,
    pub mats: Vec<MaterialDef>,
    pub meshes: Vec<NamedMesh>,
    pub mesh_ix: HashMap<String, usize>,
    pub statics: Vec<StaticProp>,
    pub dynamics: Vec<DynamicSpawn>,
    pub lights: Vec<LightDef>,
    pub pieces: HashMap<String, PieceSet>,
    /// Flat floor level of the compound (world y of the pads).
    pub base: f32,
    /// Triangle count accounting by category.
    pub tri_stats: HashMap<&'static str, usize>,
}

pub fn mat_index(kind: MaterialKind) -> usize {
    MaterialKind::all().iter().position(|k| *k == kind).expect("material kind in list")
}

impl Builder {
    pub fn ground(&self, x: f32, z: f32) -> f32 {
        self.hf.height_at(x, z)
    }

    pub fn add_mesh(&mut self, name: &str, mesh: MeshData) -> usize {
        if let Some(&i) = self.mesh_ix.get(name) {
            return i;
        }
        let i = self.meshes.len();
        self.mesh_ix.insert(name.to_string(), i);
        self.meshes.push(NamedMesh { name: name.to_string(), mesh });
        i
    }

    /// Register a piece (High detail; "#lod1" Medium and "#lod2" Low variants for meshes above 2000 triangles).
    pub fn piece(&mut self, key: &str, build: &dyn Fn(Detail) -> Piece) -> String {
        if self.pieces.contains_key(key) {
            return key.to_string();
        }
        let hi = build(Detail::High);
        let big = hi.meshes.iter().any(|m| m.mesh.tri_count() > 2000);
        let (med, lo) = if big { (Some(build(Detail::Medium)), Some(build(Detail::Low))) } else { (None, None) };
        let mut ix = vec![];
        for (k, m) in hi.meshes.iter().enumerate() {
            let name = format!("{key}/{}", m.name);
            ix.push(self.add_mesh(&name, m.mesh.clone()));
            if m.mesh.tri_count() > 2000 {
                if let Some(p) = &med {
                    self.add_mesh(&format!("{name}#lod1"), p.meshes[k].mesh.clone());
                }
                if let Some(p) = &lo {
                    self.add_mesh(&format!("{name}#lod2"), p.meshes[k].mesh.clone());
                }
            }
        }
        self.pieces.insert(key.to_string(), PieceSet { piece: hi, mesh_ix: ix });
        key.to_string()
    }

    /// Place a registered piece. Returns the index of the first created StaticProp.
    pub fn place(&mut self, key: &str, pos: Vec3, yaw: f32, scale: f32) -> usize {
        let rot = Quat::from_rotation_y(yaw);
        self.place_rot(key, pos, rot, scale)
    }

    pub fn place_rot(&mut self, key: &str, pos: Vec3, rot: Quat, scale: f32) -> usize {
        let first = self.statics.len();
        let (meshes, cols, surface) = {
            let ps = &self.pieces[key];
            let meshes: Vec<(usize, MaterialKind, f32)> = ps.piece.meshes.iter().zip(ps.mesh_ix.iter()).map(|(m, &i)| (i, m.material, m.emissive)).collect();
            (meshes, ps.piece.colliders.clone(), ps.piece.surface)
        };
        let world_cols: Vec<Obb> = cols.iter().map(|o| Obb::new(pos + rot * (o.center * scale), o.half * scale, rot * o.rot)).collect();
        for (n, (mi, mk, _em)) in meshes.iter().enumerate() {
            self.statics.push(StaticProp {
                mesh: *mi,
                material: mat_index(*mk),
                transform: Transform { pos, rot, scale: Vec3::splat(scale) },
                colliders: if n == 0 { world_cols.clone() } else { vec![] },
                surface,
                casts_shadow: true,
                is_terrain: false,
            });
        }
        first
    }

    pub fn dynamic(&mut self, kind: PropKind, pos: Vec3, rot: Quat) {
        self.dynamics.push(DynamicSpawn { kind, transform: Transform::from_pos_rot(pos, rot) });
    }

    pub fn light(&mut self, pos: Vec3, color: [f32; 3], intensity: f32, radius: f32, spot: Option<(Vec3, f32, f32)>, flicker: f32) {
        self.lights.push(LightDef { pos, color, intensity, radius, spot, flicker });
    }

    /// Add a world-space merged mesh as one static prop (no per-instance transform).
    /// Register `name` plus "#lod1"/"#lod2" by vertex-clustering decimation when above 2000 triangles.
    pub fn add_mesh_lods(&mut self, name: &str, mesh: MeshData) -> usize {
        let n = mesh.tri_count();
        let i = self.add_mesh(name, mesh.clone());
        if n > 2000 {
            let bb = mesh.aabb();
            let ext = (bb.max - bb.min).max_element().max(1.0);
            for (suffix, target) in [("#lod1", 0.33f32), ("#lod2", 0.1)] {
                let mut cell = ext / 400.0;
                let mut m = mesh.decimated(cell);
                let mut guard = 0;
                while m.tri_count() as f32 > n as f32 * target && guard < 14 {
                    cell *= 1.5;
                    m = mesh.decimated(cell);
                    guard += 1;
                }
                if m.tri_count() == 0 {
                    m = mesh.clone();
                }
                self.add_mesh(&format!("{name}{suffix}"), m);
            }
        }
        i
    }

    pub fn static_mesh(&mut self, name: &str, mesh: MeshData, mat: MaterialKind, colliders: Vec<Obb>, surface: SurfaceKind, shadow: bool) -> usize {
        let mi = self.add_mesh_lods(name, mesh);
        self.statics.push(StaticProp { mesh: mi, material: mat_index(mat), transform: Transform::IDENTITY, colliders, surface, casts_shadow: shadow, is_terrain: false });
        self.statics.len() - 1
    }
}

/// Register an assembly's parts (LOD0 from High, "#lod1"/"#lod2" from Medium/Low for parts above 2000 tris).
pub fn register_assembly(b: &mut Builder, name: &str, hi: &Assembly, med: Option<&Assembly>, lo: Option<&Assembly>, lib: &mut PartLibrary) {
    let mut parts = vec![];
    for (k, p) in hi.parts.iter().enumerate() {
        let mname = format!("asm/{name}/{}", p.name);
        let mi = b.add_mesh(&mname, p.mesh.clone());
        if p.mesh.tri_count() > 2000 {
            if let Some(m) = med {
                b.add_mesh(&format!("{mname}#lod1"), m.parts[k].mesh.clone());
            }
            if let Some(l) = lo {
                b.add_mesh(&format!("{mname}#lod2"), l.parts[k].mesh.clone());
            }
        }
        parts.push(PartDef { name: p.name.clone(), mesh: mi, material: mat_index(p.material), local: p.local, emissive: p.emissive });
    }
    lib.assemblies.insert(name.to_string(), parts);
    if !hi.sockets.is_empty() {
        lib.sockets.insert(name.to_string(), hi.sockets.clone());
    }
    for (k, v) in &hi.scalars {
        lib.scalars.insert(k.clone(), *v);
    }
}

pub fn build_parts(b: &mut Builder) -> PartLibrary {
    let mut lib = PartLibrary::default();
    let hi = kit::all_assemblies(Detail::High);
    let med = kit::all_assemblies(Detail::Medium);
    let lo = kit::all_assemblies(Detail::Low);
    for (i, a) in hi.iter().enumerate() {
        let big = a.parts.iter().any(|p| p.mesh.tri_count() > 2000);
        register_assembly(b, &a.name, a, if big { Some(&med[i]) } else { None }, if big { Some(&lo[i]) } else { None }, &mut lib);
    }
    lib
}

pub fn v2(x: f32, z: f32) -> Vec2 {
    Vec2::new(x, z)
}
