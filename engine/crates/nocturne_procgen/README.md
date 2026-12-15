# nocturne_procgen

Generic deterministic procedural content tools for any 3D game, generated from a seed: noise and fractals,
heightfield terrain with hydraulic erosion and chunk/LOD meshes, mesh primitives and an assembly builder,
a tileable PBR texture-synthesis toolkit, Poisson-disc scatter and a generic level-description contract.
No game-specific layouts, material recipes or models live here; games build those on top of these tools.

## Modules

- `src/noise.rs`: value/gradient/simplex noise, fbm/ridged/billow, Worley, domain warp, tileable periodic variants.
- `src/terrain.rs`: `TerrainParams`, `TerrainData`, `generate_terrain`, hydraulic `erode`, maps, chunk and LOD meshes.
- `src/meshkit/mod.rs`: re-exports; submodules `core` (`Xf`, `MeshExt`), `prims` (box/bevel/lathe/sweep/stairs/beams), `part` (`Part`, `Piece`, `Assembly`, `Detail`, generic over the material key), `ao` (vertex AO bake).
- `src/texgen/mod.rs`: `TextureSet`; submodule `kit` (tileable float-field toolkit and `Pbr` material output).
- `src/scatter.rs`: Poisson-disc placement, exclusions, density radii, scatter clusters.
- `src/types.rs`: generic level contract (`LevelGenParams`, `LevelDesc`, `NamedMesh`, `MaterialDef`, `StaticProp`, `ScatterBatch`, `PropKind`, `PropDef`, `LightDef`, `PartLibrary`, `WaterVolume`).
- `src/lib.rs`: re-exports all `types`.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `fbm2` | `pub fn fbm2(x: f32, y: f32, seed: u32, octaves: u32, lacunarity: f32, gain: f32) -> f32` | Fractal Brownian motion for terrain, scatter density or texture fields. |
| `generate_terrain` | `pub fn generate_terrain(p: &TerrainParams) -> TerrainData` | Terrain heightfield generation and hydraulic erosion. |
| `build_chunks` | `pub fn build_chunks(t: &TerrainData, chunk_cells: usize, pads: &[FlatPad]) -> Vec<TerrainChunk>` | Split terrain data into mesh chunks (see `build_chunks_lod` for LOD). |
| `poisson_disc` | `pub fn poisson_disc(rng: &mut Rng, min: Vec2, max: Vec2, radius_at: &dyn Fn(Vec2) -> Option<f32>, max_points: usize) -> Vec<Vec2>` | Evenly spaced scatter points with variable radius. |
| `bevel_box` | `pub fn bevel_box(half: Vec3, r: f32, segs: usize) -> Mesh` | Rounded/chamfered box primitive for objects and floors. |
| `Part` | `pub struct Part` | Assembly builder that merges primitives with detail-dependent segment counts. |
| `Detail` | `pub enum Detail` | Level-of-detail setting (`Low`, `Medium`, `High`) for kit and part generation. |
| `Piece` | `pub struct Piece<M>` | Static kit piece (named meshes with a material key, colliders and surface) generic over the material type. |
| `Assembly` | `pub struct Assembly<M>` | Multi-part object with named parts, sockets and scalars, generic over the material type. |
| `Pbr` | `pub struct Pbr` | Material-under-construction output node in `texgen::kit` that packs albedo/normal/ORM. |
| `TextureSet` | `pub struct TextureSet` | Packed tileable albedo/normal/ORM texture data returned by `Pbr::finish`. |
| `generate_terrain` | `pub fn generate_terrain(p: &TerrainParams) -> TerrainData` | Terrain heightfield generation/erosion without any game level layout. |
| `LevelGenParams` | `pub struct LevelGenParams` | Seed, texture size (256/512/1024), terrain samples and erosion droplet count. |
| `LevelGenParams::fast` | `pub fn fast() -> Self` | Smaller textures and fewer droplets for tests and quick captures. |
| `LevelDesc` | `pub struct LevelDesc` | Generic level description: heightfield, mesh/material libraries, statics, scatter, props, lights, spawns, parts. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_procgen` — 30 unit + 3 integration tests passed, 1 ignored (the
  `part.rs` doc-test skeleton), 0 failed, about 0.6 s wall time: generic noise, terrain, scatter, meshkit primitive and
  texgen kit tests.
- `nice -n 10 cargo run --release -p nocturne_samples --example gen_level` — generic terrain + meshkit + scatter +
  PBR texture sample using only this crate (see `docs/ENGINE_GUIDE.md`).

## Feature limits

- The crate provides tools and a generic level contract, not a finished game level; a game authors its own layout,
  material recipes and themed models.
- Terrain is a regular grid of samples at a fixed cell size; no arbitrary terrain splines.
- No skeletal rigs, skinning, morph targets, UV unwrap or boolean mesh operations.
- Texture synthesis is CPU-only and tileable; sizes 256 to 2048 work but larger sizes cost seconds at startup.
- Mesh kit output is static meshes with baked vertex colour/AO; animation is the game's responsibility.
