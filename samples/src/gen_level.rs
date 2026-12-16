//! gen_level: generate generic procedural content twice with the same seed, print counts, prove both runs match.
//! Uses only `nocturne_procgen` (terrain + erosion, meshkit primitives, Poisson scatter, PBR texture synthesis).

use glam::{Mat4, Vec2, Vec3};
use nocturne_core::{MeshData, Rng};
use nocturne_procgen::meshkit::{bevel_box, cylinder, uv_sphere};
use nocturne_procgen::noise::fbm2;
use nocturne_procgen::scatter::{poisson_disc_excluding, Exclusion};
use nocturne_procgen::terrain::{build_chunks, generate_terrain, FlatPad, TerrainChunk, TerrainData, TerrainParams};
use nocturne_procgen::texgen::kit::{self, Field, Pbr};
use nocturne_procgen::texgen::TextureSet;

const TERRAIN_SAMPLES: usize = 129;
const MATERIAL_SIZE: u32 = 128;
const STRUCTURES: usize = 3;

pub struct LevelCounts {
    pub seed: u64,
    pub terrain_chunks: usize,
    pub terrain_triangles: usize,
    pub structures: usize,
    pub structure_triangles: usize,
    pub scatter_instances: usize,
    pub material_maps: usize,
    pub material_size: u32,
    pub material_hash: u64,
    pub triangles: usize,
    pub hash: u64,
}

struct Generated {
    terrain: TerrainData,
    chunks: Vec<TerrainChunk>,
    structures: MeshData,
    scatter: Vec<Vec2>,
    texture: TextureSet,
}

fn fnv_mix(h: &mut u64, v: u64) {
    *h ^= v;
    *h = h.wrapping_mul(0x100000001b3);
}

fn build(seed: u64) -> Generated {
    let pads = vec![FlatPad { center: Vec2::ZERO, radius: 18.0, falloff: 12.0, height: Some(8.0) }];
    let params = TerrainParams { seed, samples: TERRAIN_SAMPLES, cell: 4.0, erosion_droplets: 6_000, pads: pads.clone(), playable_radius: 190.0, rim_height: 32.0 };
    let terrain = generate_terrain(&params);
    let chunks = build_chunks(&terrain, 64, &pads);

    // Meshkit primitives placed on the terrain around the flattened pad.
    let prims = [
        bevel_box(Vec3::new(2.0, 1.2, 2.0), 0.08, 2),
        cylinder(0.35, 3.2, 16, 0.04),
        uv_sphere(1.0, 16, 8),
    ];
    let mut structures = MeshData::default();
    for (i, &(x, z)) in [(0.0f32, 0.0f32), (14.0, -8.0), (-12.0, 10.0)].iter().enumerate() {
        let y = terrain.heightfield.height_at(x, z);
        let xf = Mat4::from_translation(Vec3::new(x, y + 1.2, z)) * Mat4::from_rotation_y(i as f32 * 0.7);
        structures.append(&prims[i % STRUCTURES], &xf);
    }

    // Poisson-disc scatter: spacing tightens with a low-frequency fbm density field, keep-out circles protect the pad.
    let mut rng = Rng::new(seed ^ 0x5CA7_7E12);
    let keepout = [
        Exclusion::Circle { center: Vec2::ZERO, radius: 18.0 },
        Exclusion::Circle { center: Vec2::new(14.0, -8.0), radius: 5.0 },
        Exclusion::Circle { center: Vec2::new(-12.0, 10.0), radius: 5.0 },
    ];
    let scatter = poisson_disc_excluding(
        &mut rng,
        Vec2::splat(-110.0),
        Vec2::splat(110.0),
        &|p| {
            let d = fbm2(p.x * 0.02, p.y * 0.02, seed as u32, 3, 2.0, 0.5).clamp(0.0, 1.0);
            Some(6.5 - 3.0 * d)
        },
        &keepout,
        2.0,
        220,
    );

    // Procedural PBR texture set built from the generic texture-synthesis kit (no game material recipe).
    let n = MATERIAL_SIZE as usize;
    let mut pbr = Pbr::new(n);
    let s = seed as u32;
    let macro_f = kit::fbm(n, 3, s, 4);
    let grain = kit::fbm(n, 16, s ^ 0x55, 3);
    let worn = kit::scratches(n, s ^ 0x99, 18, 36.0, 0.5, 4.0);
    pbr.rough = grain.levels(0.25, 0.75).mulk(0.35).addk(0.45);
    pbr.metal = Field::new(n, 0.0);
    pbr.height = macro_f.mulk(0.45).add(&grain.mulk(0.35)).add(&worn.mulk(0.2));
    let base = kit::c(132, 126, 116);
    let light = kit::c(205, 196, 180);
    for i in 0..n * n {
        let t = (macro_f.d[i] * 0.7 + grain.d[i] * 0.3 + worn.d[i] * 0.2).clamp(0.0, 1.0);
        pbr.albedo[i] = kit::mixc(base, light, t * 0.6);
    }
    pbr.weather(s, 0.08, 0.25, kit::c(180, 165, 140));
    let texture = pbr.finish();

    Generated { terrain, chunks, structures, scatter, texture }
}

impl LevelCounts {
    fn from_generated(seed: u64, g: &Generated) -> Self {
        let terrain_triangles: usize = g.chunks.iter().map(|c| c.mesh.triangle_count()).sum();
        let structure_triangles = g.structures.triangle_count();
        let mut h: u64 = 0xcbf29ce484222325;
        fnv_mix(&mut h, seed);
        for (i, v) in g.terrain.heightfield.heights.iter().enumerate().step_by(37) {
            fnv_mix(&mut h, v.to_bits() as u64 ^ i as u64);
        }
        for c in &g.chunks {
            fnv_mix(&mut h, c.mesh.positions.len() as u64);
            for p in c.mesh.positions.iter().step_by(13) {
                fnv_mix(&mut h, p[0].to_bits() as u64 ^ ((p[1].to_bits() as u64) << 21) ^ ((p[2].to_bits() as u64) << 42));
            }
        }
        for p in g.structures.positions.iter().step_by(7) {
            fnv_mix(&mut h, p[0].to_bits() as u64 ^ ((p[1].to_bits() as u64) << 21) ^ ((p[2].to_bits() as u64) << 42));
        }
        for p in g.scatter.iter().step_by(3) {
            fnv_mix(&mut h, p.x.to_bits() as u64 ^ ((p.y.to_bits() as u64) << 32));
        }
        let mut mh: u64 = 0xcbf29ce484222325;
        for tex in [&g.texture.albedo, &g.texture.normal, &g.texture.orm] {
            for (i, &b) in tex.pixels.iter().enumerate().step_by(97) {
                fnv_mix(&mut mh, b as u64 ^ (i as u64) << 8);
            }
        }
        Self {
            seed,
            terrain_chunks: g.chunks.len(),
            terrain_triangles,
            structures: STRUCTURES,
            structure_triangles,
            scatter_instances: g.scatter.len(),
            material_maps: 3,
            material_size: g.texture.albedo.width,
            material_hash: mh,
            triangles: terrain_triangles + structure_triangles,
            hash: h,
        }
    }
}

pub struct GenLevelResult {
    pub first: LevelCounts,
    pub second: LevelCounts,
    pub identical: bool,
}

/// Generate generic procedural terrain, structures, scatter and PBR textures twice with seed 2026 and compare them.
pub fn run() -> Result<GenLevelResult, String> {
    let a = build(2026);
    let b = build(2026);
    let first = LevelCounts::from_generated(2026, &a);
    let second = LevelCounts::from_generated(2026, &b);
    let identical = first.terrain_chunks == second.terrain_chunks
        && first.terrain_triangles == second.terrain_triangles
        && first.structure_triangles == second.structure_triangles
        && first.scatter_instances == second.scatter_instances
        && first.material_hash == second.material_hash
        && first.hash == second.hash;
    if first.triangles == 0 || first.scatter_instances == 0 {
        return Err("procedural generation produced no geometry or scatter".into());
    }
    Ok(GenLevelResult { first, second, identical })
}

impl GenLevelResult {
    pub fn to_json(&self) -> String {
        let c = &self.first;
        format!(
            "{{\"sample\":\"gen_level\",\"seed\":{},\"runs\":2,\"identical\":{},\"hash_a\":\"{:016x}\",\"hash_b\":\"{:016x}\",\"material_hash\":\"{:016x}\",\"terrain_chunks\":{},\"terrain_triangles\":{},\"structures\":{},\"structure_triangles\":{},\"scatter_instances\":{},\"material_maps\":{},\"material_size\":{},\"triangles\":{}}}",
            c.seed,
            self.identical,
            self.first.hash,
            self.second.hash,
            c.material_hash,
            c.terrain_chunks,
            c.terrain_triangles,
            c.structures,
            c.structure_triangles,
            c.scatter_instances,
            c.material_maps,
            c.material_size,
            c.triangles
        )
    }
}
