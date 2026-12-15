//! gen_level: generate the procedural level twice with the same seed, print counts, prove both runs match.

use nocturne_procgen::level::check::level_hash;
use nocturne_procgen::{generate_level, LevelDesc, LevelGenParams};

pub struct LevelCounts {
    pub seed: u64,
    pub meshes: usize,
    pub materials: usize,
    pub statics: usize,
    pub terrain_chunks: usize,
    pub scatter_batches: usize,
    pub scatter_instances: usize,
    pub dynamics: usize,
    pub prop_defs: usize,
    pub lights: usize,
    pub enemy_spawns: usize,
    pub patrol_points: usize,
    pub points_of_interest: usize,
    pub triangles: usize,
    pub hash: u64,
}

impl LevelCounts {
    fn from_level(seed: u64, l: &LevelDesc) -> Self {
        let tri = |mesh_idx: usize| l.meshes[mesh_idx].mesh.triangle_count();
        let mut triangles = 0usize;
        let mut terrain_chunks = 0usize;
        for s in &l.statics {
            triangles += tri(s.mesh);
            if s.is_terrain {
                terrain_chunks += 1;
            }
        }
        let mut scatter_instances = 0usize;
        for b in &l.scatter {
            triangles += tri(b.mesh) * b.transforms.len();
            scatter_instances += b.transforms.len();
        }
        for d in &l.dynamics {
            if let Some(def) = l.prop_def(d.kind) {
                triangles += tri(def.mesh);
            }
        }
        Self {
            seed,
            meshes: l.meshes.len(),
            materials: l.materials.len(),
            statics: l.statics.len(),
            terrain_chunks,
            scatter_batches: l.scatter.len(),
            scatter_instances,
            dynamics: l.dynamics.len(),
            prop_defs: l.prop_defs.len(),
            lights: l.lights.len(),
            enemy_spawns: l.enemy_spawns.len(),
            patrol_points: l.patrol_points.len(),
            points_of_interest: l.points_of_interest.len(),
            triangles,
            hash: level_hash(l),
        }
    }
}

pub struct GenLevelResult {
    pub first: LevelCounts,
    pub second: LevelCounts,
    pub identical: bool,
}

/// Run `generate_level(LevelGenParams::fast())` twice with seed 2026 and compare every reported count and hash.
pub fn run() -> Result<GenLevelResult, String> {
    let params = LevelGenParams { seed: 2026, ..LevelGenParams::fast() };
    let a = generate_level(&params);
    let b = generate_level(&params);
    let first = LevelCounts::from_level(params.seed, &a);
    let second = LevelCounts::from_level(params.seed, &b);
    let identical = a.meshes.len() == b.meshes.len()
        && a.statics.len() == b.statics.len()
        && a.scatter.len() == b.scatter.len()
        && a.dynamics.len() == b.dynamics.len()
        && a.lights.len() == b.lights.len()
        && first.triangles == second.triangles
        && first.scatter_instances == second.scatter_instances
        && first.hash == second.hash;
    if first.triangles == 0 {
        return Err("level generation produced no triangles".into());
    }
    Ok(GenLevelResult { first, second, identical })
}

impl GenLevelResult {
    pub fn to_json(&self) -> String {
        let c = &self.first;
        format!(
            "{{\"sample\":\"gen_level\",\"seed\":{},\"runs\":2,\"identical\":{},\"hash_a\":\"{:016x}\",\"hash_b\":\"{:016x}\",\"meshes\":{},\"materials\":{},\"statics\":{},\"terrain_chunks\":{},\"scatter_batches\":{},\"scatter_instances\":{},\"dynamics\":{},\"prop_defs\":{},\"lights\":{},\"enemy_spawns\":{},\"patrol_points\":{},\"points_of_interest\":{},\"triangles\":{}}}",
            c.seed,
            self.identical,
            self.first.hash,
            self.second.hash,
            c.meshes,
            c.materials,
            c.statics,
            c.terrain_chunks,
            c.scatter_batches,
            c.scatter_instances,
            c.dynamics,
            c.prop_defs,
            c.lights,
            c.enemy_spawns,
            c.patrol_points,
            c.points_of_interest,
            c.triangles
        )
    }
}
