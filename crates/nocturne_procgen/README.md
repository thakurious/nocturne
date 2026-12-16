# nocturne_procgen

Generic deterministic procedural content tools for any 3D game, generated from a seed: noise and fractals,
heightfield terrain with hydraulic erosion and chunk/LOD meshes, mesh primitives and an assembly builder,
a tileable PBR texture-synthesis toolkit, Poisson-disc scatter and a generic level-description contract.
No game-specific layouts, material recipes or models live here; games build those on top of these tools.

## Modules

- `src/noise.rs`: value/gradient/simplex noise, fbm/ridged/billow, Worley, domain warp, tileable periodic variants.
- `src/terrain.rs`: `TerrainParams`, `TerrainData`, `generate_terrain`, hydraulic `erode`, maps, chunk and LOD meshes.
- `src/meshkit/mod.rs`: re-exports; submodules `core` (`Xf`, `MeshExt`), `prims` (box/bevel/lathe/sweep/stairs/beams), `part` (`Part`, `Piece`, `Assembly`, `Detail`, generic over the material key), `ao` (vertex AO bake).
- `src/texgen/mod.rs`: `TextureSet`; submodule `kit` (tileable float-field toolkit and `Pbr` material output) and `materials` (24 generic procedural PBR material presets, split into `materials/{masonry,natural,metals,fabric}.rs`, plus cavity-hugging weathering).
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
| `dry_stone_wall` | `pub fn dry_stone_wall(size: usize, seed: u32) -> TextureSet` | Tileable irregular coursed limestone/granite wall with mortar joints and chipped bevels. |
| `slate_shingles` | `pub fn slate_shingles(size: usize, seed: u32) -> TextureSet` | Tileable double-lapped blue-slate roof courses with lap shadows and oxide blooms. |
| `aged_lime_plaster` | `pub fn aged_lime_plaster(size: usize, seed: u32) -> TextureSet` | Tileable warm cream-ochre limewash plaster with trowel sweeps and hairline cracks. |
| `timber_planks` | `pub fn timber_planks(size: usize, seed: u32) -> TextureSet` | Tileable jointed oak/cedar planks with V-groove seams, growth rings and knots. |
| `cobblestones` | `pub fn cobblestones(size: usize, seed: u32) -> TextureSet` | Tileable worn domed cobblestone setts with damp mossy joints. |
| `forged_iron` | `pub fn forged_iron(size: usize, seed: u32) -> TextureSet` | Tileable dark hammered/cast iron with micro-stipple and sparse oxidized pits. |
| `woven_cloth` | `pub fn woven_cloth(size: usize, seed: u32, base_srgb: [f32; 3]) -> TextureSet` | Tileable 2/2 twill woven cloth with yarn twist relief around a base dye colour. |
| `granular_snow_ice` | `pub fn granular_snow_ice(size: usize, seed: u32) -> TextureSet` | Tileable wind-carved sastrugi snow with crystalline granular frost micro-facets. |
| `flemish_brick` | `pub fn flemish_brick(size: usize, seed: u32) -> TextureSet` | Tileable Flemish-bond brickwork (alternating stretchers/headers) with kiln terracotta hues and recessed lime mortar. |
| `clay_roof_tiles` | `pub fn clay_roof_tiles(size: usize, seed: u32) -> TextureSet` | Tileable curved Mediterranean clay barrel/mission roof tiles with overlapping courses, drip lips, soot and lichen. |
| `terracotta_stucco` | `pub fn terracotta_stucco(size: usize, seed: u32) -> TextureSet` | Tileable sun-washed terracotta/ochre lime stucco with trowel relief, rain-wash streaks and settlement cracks. |
| `board_concrete` | `pub fn board_concrete(size: usize, seed: u32) -> TextureSet` | Tileable board-formed architectural concrete with timber grain imprint, tie-rod dimples, pores and efflorescence. |
| `asphalt` | `pub fn asphalt(size: usize, seed: u32) -> TextureSet` | Tileable dark bituminous asphalt with mineral aggregate speckle and occasional sealed tar hairline cracks. |
| `wet_asphalt` | `pub fn wet_asphalt(size: usize, seed: u32) -> TextureSet` | Tileable rain-slick asphalt with low-roughness puddle basins and damp aggregate crowns. |
| `granite_rock` | `pub fn granite_rock(size: usize, seed: u32) -> TextureSet` | Tileable fractured granite with quartz/feldspar/mica crystals, stratified cleavage and crevice AO. |
| `tree_bark` | `pub fn tree_bark(size: usize, seed: u32) -> TextureSet` | Tileable vertically furrowed oak/pine bark with deep fissures, lenticels and pale lichen flecks. |
| `sand_ripples` | `pub fn sand_ripples(size: usize, seed: u32) -> TextureSet` | Tileable wind-sculpted asymmetric sand ripples with sparkling quartz grain micro-facets. |
| `cracked_mud` | `pub fn cracked_mud(size: usize, seed: u32) -> TextureSet` | Tileable polygonal desiccation mud plates with curled rims and deep dry fissures. |
| `brushed_aluminum` | `pub fn brushed_aluminum(size: usize, seed: u32) -> TextureSet` | Tileable satin-brushed aluminium alloy with anisotropic linear scratches and roughness 0.24-0.38. |
| `copper_patina` | `pub fn copper_patina(size: usize, seed: u32) -> TextureSet` | Tileable burnished copper with downward-running turquoise verdigris streaks (metallic 0.90 clean / 0.05 patina). |
| `rusted_steel` | `pub fn rusted_steel(size: usize, seed: u32) -> TextureSet` | Tileable pitted industrial steel with flaky orange-brown rust crust (metallic 0.85 bare / 0.05 rust). |
| `stitched_leather` | `pub fn stitched_leather(size: usize, seed: u32, base_srgb: [f32; 3]) -> TextureSet` | Tileable pebbled grain leather with pores, creases, a stitched seam and warm satin sheen. |
| `chainmail` | `pub fn chainmail(size: usize, seed: u32) -> TextureSet` | Tileable interlocking 4-in-1 riveted steel rings over a dark suede backing. |
| `glazed_ceramic_tiles` | `pub fn glazed_ceramic_tiles(size: usize, seed: u32, base_srgb: [f32; 3]) -> TextureSet` | Tileable glossy square/subway ceramic tiles with craquelure micro-cracks and matte recessed grout. |
| `apply_weathering` | `pub fn apply_weathering(set: &mut TextureSet, moss_amount: f32, stain_amount: f32, seed: u32)` | Adds cavity-hugging moss/lichen and downward (`+V`) rain staining to any tileable set. |
| `MaterialPreset` | `pub enum MaterialPreset` | Preset selector for the built-in 24-material library with `ALL`, `name`, `is_metal` and `generate`. |
| `MaterialPreset::generate` | `pub fn generate(self, size: usize, seed: u32) -> TextureSet` | Synthesizes a selected preset on the unit torus deterministically. |
| `MaterialPreset::ALL` | `pub const ALL: [MaterialPreset; 24]` | Every built-in material preset in stable iteration order. |
| `generate_terrain` | `pub fn generate_terrain(p: &TerrainParams) -> TerrainData` | Terrain heightfield generation/erosion without any game level layout. |
| `LevelGenParams` | `pub struct LevelGenParams` | Seed, texture size (256/512/1024), terrain samples and erosion droplet count. |
| `LevelGenParams::fast` | `pub fn fast() -> Self` | Smaller textures and fewer droplets for tests and quick captures. |
| `LevelDesc` | `pub struct LevelDesc` | Generic level description: heightfield, mesh/material libraries, statics, scatter, props, lights, spawns, parts. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_procgen` — 39 unit + 3 integration tests passed, 1 ignored (the
  `part.rs` doc-test skeleton), 0 failed, about 2 s wall time: generic noise, terrain, scatter, meshkit primitive,
  texgen kit and the 24 tileable material presets (determinism, PBR ranges, seamless wrap, 512x512 budget under
  150 ms per preset and contact-sheet PNG dump).
- `nice -n 10 cargo run --release -p nocturne_samples --example gen_level` — generic terrain + meshkit + scatter +
  PBR texture sample using only this crate (see `docs/ENGINE_GUIDE.md`).

## Feature limits

- The crate provides tools and a generic level contract, not a finished game level; a game authors its own layout,
  material recipes and themed models.
- Terrain is a regular grid of samples at a fixed cell size; no arbitrary terrain splines.
- No skeletal rigs, skinning, morph targets, UV unwrap or boolean mesh operations.
- Texture synthesis is CPU-only and tileable; sizes 256 to 2048 work but larger sizes cost seconds at startup.
- Mesh kit output is static meshes with baked vertex colour/AO; animation is the game's responsibility.
