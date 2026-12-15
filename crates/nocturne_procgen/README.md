# nocturne_procgen

Every mesh, texture, terrain and placement in Kestrel Range, generated deterministically from a seed: noise and
fractals, heightfield terrain with hydraulic erosion and chunk LOD meshes, a mesh kit (primitives, bevels, kitbash
pieces, assemblies), procedural PBR texture sets, Poisson-disc scatter and the Kestrel Range level layout.

## Modules

- `src/noise.rs`: value/gradient/simplex noise, fbm/ridged/billow, Worley, domain warp, tileable periodic variants.
- `src/terrain.rs`: `TerrainParams`, `TerrainData`, `generate_terrain`, hydraulic `erode`, maps, chunk and LOD meshes.
- `src/meshkit/mod.rs`: re-exports; submodules `core` (`Xf`, `MeshExt`), `prims` (box/bevel/lathe/sweep/stairs/beams), `part` (`Part`, `Piece`, `Assembly`, `Detail`), `ao` (vertex AO bake), `kit` (actual game models and prop kit).
- `src/texgen/mod.rs`: `MaterialKind` (31 looks), `TextureSet`, `generate`, `material_def`, `material_defs`; submodules `kit` (float-field toolkit) and `recipes` (one recipe per material).
- `src/scatter.rs`: Poisson-disc placement, exclusions, density radii, scatter clusters.
- `src/level/mod.rs`: `generate_level`; submodules `builder` (`Builder`, `PieceSet`, `PartLibrary` builders), `check` (collider/level checks and `level_hash`), `world` (site plan), `nature` (scatter population).
- `src/types.rs`: `LevelGenParams`, `LevelDesc`, `NamedMesh`, `MaterialDef`, `StaticProp`, `ScatterBatch`, `PropKind`, `PropDef`, `LightDef`, `PartLibrary`.
- `src/lib.rs`: re-exports `generate_level` and all `types`.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `generate_level` | `pub fn generate_level(p: &LevelGenParams) -> LevelDesc` | Build the whole playable level description from a seed (the main entry point). |
| `LevelGenParams` | `pub struct LevelGenParams` | Seed, texture size (256/512/1024), terrain samples and erosion droplet count. |
| `LevelGenParams::fast` | `pub fn fast() -> Self` | Smaller textures and fewer droplets for tests and quick captures. |
| `LevelDesc` | `pub struct LevelDesc` | Complete level: heightfield, mesh/material libraries, statics, scatter, props, lights, spawns, parts. |
| `MaterialKind` | `pub enum MaterialKind` | Names the 31 built-in PBR surface looks (terrain, architecture, props, nature, machines, weapons, emissive). |
| `generate` | `pub fn generate(kind: MaterialKind, size: u32, seed: u64) -> TextureSet` | Generate one tileable albedo/normal/ORM texture set. |
| `material_def` | `pub fn material_def(kind: MaterialKind, size: u32, seed: u64) -> MaterialDef` | Texture set plus scalar material parameters for the renderer. |
| `bevel_box` | `pub fn bevel_box(half: Vec3, r: f32, segs: usize) -> Mesh` | Rounded/chamfered box primitive for objects and floors. |
| `fbm2` | `pub fn fbm2(x: f32, y: f32, seed: u32, octaves: u32, lacunarity: f32, gain: f32) -> f32` | Fractal Brownian motion for terrain, scatter density or texture fields. |
| `generate_terrain` | `pub fn generate_terrain(p: &TerrainParams) -> TerrainData` | Terrain heightfield generation and erosion without the full game level layout. |
| `build_chunks` | `pub fn build_chunks(t: &TerrainData, chunk_cells: usize, pads: &[FlatPad]) -> Vec<TerrainChunk>` | Split terrain data into mesh chunks. |
| `poisson_disc` | `pub fn poisson_disc(rng: &mut Rng, min: Vec2, max: Vec2, radius_at: &dyn Fn(Vec2) -> Option<f32>, max_points: usize) -> Vec<Vec2>` | Evenly spaced scatter points with variable radius. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_procgen` — measured 58 passed, 0 failed, 1 ignored, about 19 s wall time.
  The level test generates `generate_level(LevelGenParams::fast())` once: measured 3.56 s, 339 statics (64 terrain
  chunks), 3886 scatter instances, 113 dynamics, 61 lights, 601 meshes.
- `nice -n 10 cargo run --release -p nocturne_samples --example gen_level` — two runs of seed 2026 take about 7.9 s and
  print identical hashes and counts (see the sample output in `docs/ENGINE_GUIDE.md`).

## Feature limits

- `generate_level` builds one specific map layout (the Kestrel Range proving ground); a different game needs its own
  level builder or uses `terrain`, `meshkit`, `texgen` and `scatter` directly.
- Terrain is a 513x513-sample regular grid at 1 m cells for the default level; no arbitrary terrain splines.
- No skeletal rigs, skinning, morph targets, UV unwrap or boolean mesh operations.
- Texture recipes are CPU-only and tileable; sizes 256 to 2048 work but larger sizes cost seconds at startup.
- Mesh kit output is static meshes with baked vertex colour/AO; animation is the game's responsibility.
