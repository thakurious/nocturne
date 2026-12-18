# nocturne_procgen

Generic deterministic procedural content tools for any 3D game, generated from a seed: noise and fractals,
heightfield terrain with hydraulic erosion and chunk/LOD meshes, mesh primitives and an assembly builder,
a tileable PBR texture-synthesis toolkit, Poisson-disc scatter and a generic level-description contract.
No game-specific layouts, material recipes or models live here; games build those on top of these tools.

## Modules

- `src/noise.rs`: value/gradient/simplex noise, fbm/ridged/billow, Worley, domain warp, tileable periodic variants.
- `src/terrain.rs`: `TerrainParams`, `TerrainData`, `generate_terrain`, hydraulic `erode`, maps, chunk and LOD meshes.
- `src/meshkit/mod.rs`: re-exports; submodules `core` (`Xf`, `MeshExt`), `prims` (box/bevel/lathe/sweep/stairs/beams), `part` (`Part`, `Piece`, `Assembly`, `Detail`, generic over the material key), `ao` (vertex AO bake).
- `src/texgen/mod.rs`: `TextureSet`; submodule `kit` (tileable float-field toolkit and `Pbr` material output), `materials` (24 generic procedural PBR material presets, split into `materials/{masonry,natural,metals,fabric}.rs`, plus cavity-hugging weathering), and `graph` (composable data-driven material blueprint graph).
- `src/scatter.rs`: Poisson-disc placement, exclusions, density radii, scatter clusters.
- `src/wfc3d.rs`: deterministic data-driven 3D Wave Function Collapse (`SocketId`, `Dir3D`, `RotY`, `WfcTileDesc`, `TileVariant`, `WfcGridConfig`, `WfcSolver3D`, `WfcSolution3D`, `WfcError`): oriented variants with `+X -> +Z -> -X -> -Z` socket rotation, `pin_cell` boundary constraints, Shannon-entropy selection with seeded tie-breaking, AC-3 propagation queue and snapshot backtracking.
- `src/interior.rs`: shared cross-system metadata (`MaterialRole`, `LightAnchor`, `ColliderBox`, `PortalSpec`, `BannerAnchor`) and collision-checked furnished room kits (`RoomKind`, `RoomFurnitureSpec`, `InteriorLayout`, `populate_room`, `doorway_clearance_box`) with trestle tables, benches, shelving, banded barrels, crates, beds, rugs, weapon racks, wall sconces, chandeliers and fireplace grates.
- `src/building.rs`: multi-story enterable buildings (`BuildingArchetype`, `BuildingSpec`, `DoorSpec`, `StairStepInfo`, `BuildingMeshes`, `build_building`, `build_wfc_ruined_keep`) with grounded foundation skirts, punched door/window openings, walkable stairs with stairwell cutouts, Rapier-ready revolute doors, shelter AABBs, acoustic portals, colliders, light anchors and WFC-driven watchtower/ruined keep variants.
- `src/settlement.rs`: terrain-conforming settlements for any height query (`SettlementKind`, `SettlementSpec`, `RoadStrip`, `PlacedBuilding`, `Settlement`, `generate_settlement`) with curved cobblestone roads, plaza + well, slope-aware grounded buildings (no floating corners or overlapping footprints), perimeter walls, gate arch, lantern posts, banners and scatter props.
- `src/texgen/graph.rs`: composable data-driven PBR material graph (`PatternLayer`, `WearLayer`, `MaterialBlueprint`, `MaterialTextureSet`, `synthesize_material`) with tileable albedo/normal/ORM and optional emissive masks for windows and neon signage.
- `src/grammar/mod.rs`: universal blueprint-over-grammar architectural engine: `blueprint` (theme-agnostic `SiteBlueprint`, `ArchitectureBlueprint`, `FacadeRule` with `bevel_m`, `MassingTier`, `RoofRule`, `DistrictRule`, rules for walls/landmarks/bridges/furniture), `bevel` (watertight chamfered `beveled_box`, `beveled_pillar`, `beveled_cornice`, `beveled_viaduct_deck`, `chamfered_window_frame` with weighted bevel normals), `facade` (data-driven facades, beveled corner fins/piers/cornices/window frames, pointed arches, rose windows, roofs, bridges), `building` (enterable hero interiors with fixed jamb clearance), `props` (detail street furniture / ruined arches / watchtowers plus the `SignageAtlasLayout` UV-region contract and `build_signage_panel` housing + beveled frame + emissive atlas face + glass rim), `city` (instancing, terrain-conforming streets/plazas/walls, colliders, lights, banners, waypoints) and `presets` (500 m cyberpunk metropolis, 500 m fantasy kingdom, 100 m ruined arena blueprints + material palettes).
- `src/city_plan.rs`: data-driven macro city blueprint and per-cell content generator (Track D1/D1.5): `CityBlueprint` with generic `DistrictDef`, `HighwaySpline` (Catmull-Rom sampling/pillars/bridges/tunnels), `RailSpline` (elevated Mag-Rail stations), `WaterwaySpline` (automatic bridge crossing detection), `BridgeCrossing`, deterministic per-cell `ParcelBuilding` / `RoadChunk` / `PropSlot` / `SignSlot` / `CityCellPlan` content with `CellLod` filtering, real road-graph `HighwayExitGantry` labels, the full 24-hour `evaluate_city_time_of_day` atmosphere schedule, an engine-generic drivable internal street network (`CityBlueprint::streets`: per-district 125 m grid avenues/cross-streets/alleys, canal embankment boulevards, roundabout + radial avenues, dockyard loop, weaving terrace avenues, scenic switchback and highway on/off-ramps) exported through the intersection-split `RoadGraph` (`RoadNode` / `RoadEdge` / `total_road_km`), and the 3 km x 3 km seven-district `CityBlueprint::cyberpunk_metropolis_3km(seed)` preset (~178 km drivable roads, 2,619 edges, 1,951 nodes, 739 intersections).
- `src/types.rs`: generic level contract (`LevelGenParams`, `LevelDesc`, `NamedMesh`, `MaterialDef`, `StaticProp`, `ScatterBatch`, `PropKind`, `PropDef`, `LightDef`, `PartLibrary`, `WaterVolume`).
- `src/lib.rs`: re-exports all `types` and `city_plan`.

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
| `WfcSolver3D` | `pub struct WfcSolver3D` | Deterministic 3D Wave Function Collapse solver with pinned boundaries, AC-3 propagation and backtracking. |
| `WfcTileDesc` | `pub struct WfcTileDesc` | Data-driven modular tile sockets/weights/rotation description for `WfcSolver3D`. |
| `build_building` | `pub fn build_building(spec: &BuildingSpec) -> BuildingMeshes` | Build a multi-story enterable building (or WFC ruined/fortified tower) with doors, stairs, shelter boxes, portals and colliders. |
| `build_wfc_ruined_keep` | `pub fn build_wfc_ruined_keep(seed: u64) -> WfcRuinedKeep` | Generate a 3D WFC modular ruined stone keep with arches, battlements, broken walls and courtyard rubble. |
| `populate_room` | `pub fn populate_room(spec: &RoomFurnitureSpec) -> InteriorLayout` | Furnish a collision-checked interior room kit keeping doorway, staircase and hearth clear. |
| `DoorSpec` | `pub struct DoorSpec` | Physically hinged door leaf metadata (hinge position/axis, leaf size, angle range, mesh) ready for `JointDesc::Revolute`. |
| `generate_settlement` | `pub fn generate_settlement(spec: &SettlementSpec, height_fn: impl Fn(f32, f32) -> f32) -> Settlement` | Generate a terrain-conforming settlement with organic cobble roads, grounded buildings, walls, lanterns, banners and props. |
| `MaterialBlueprint` | `pub struct MaterialBlueprint` | Pure-data recipe for one procedural PBR material (`PatternLayer`, `WearLayer` list, seed). |
| `PatternLayer` | `pub enum PatternLayer` | Composable tileable pattern generator vocabulary (panels, masonry, Voronoi, emissive windows, neon signage, fibrous, asphalt, ornate relief). |
| `WearLayer` | `pub enum WearLayer` | Post-pattern weathering passes (edge wear, cavity grime, vertical streaks, micro roughness). |
| `MaterialTextureSet` | `pub struct MaterialTextureSet` | Synthesized albedo/normal/ORM maps plus emissive metadata and optional emissive mask. |
| `synthesize_material` | `pub fn synthesize_material(bp: &MaterialBlueprint, size: usize) -> MaterialTextureSet` | Synthesize a 100% tileable, deterministic PBR material set from a data blueprint. |
| `SiteBlueprint` | `pub struct SiteBlueprint` | Universal data blueprint for any site / city / arena (extent, topology, districts, archetypes, rules, material palette). |
| `ArchitectureBlueprint` | `pub struct ArchitectureBlueprint` | Data-driven multi-tier building archetype (`MassingTier`, `FacadeRule`, `RoofRule`, enterable flag, door sizes, seed). |
| `FacadeRule` | `pub struct FacadeRule` | Facade rhythm/aperture rule (bays, piers, aperture kind, recess, mullions, cornice, balconies, buttresses, conduits, trim). |
| `MassingTier` | `pub struct MassingTier` | One massing tier (footprint scale, height, stories, taper, cantilever, footprint shape). |
| `RoofRule` | `pub enum RoofRule` | Roof silhouette vocabulary (parapet, gable, gothic spire, stepped crown, dome, mechanical rooftop, battlement). |
| `beveled_box` | `pub fn beveled_box(half: Vec3, bevel: f32) -> MeshData` | Watertight full-edge chamfered box (44 tris) with weighted smooth bevel strip normals. |
| `beveled_pillar` | `pub fn beveled_pillar(half: Vec3, bevel: f32) -> MeshData` | Chamfered octagonal shaft plus plinth/capital (52 tris, 1.44x a 3-box pillar). |
| `beveled_cornice` | `pub fn beveled_cornice(half: Vec3, bevel: f32) -> MeshData` | Horizontal cornice molding with front-top bevel (16 tris, 1.33x box). |
| `beveled_viaduct_deck` | `pub fn beveled_viaduct_deck(half: Vec3, bevel: f32) -> MeshData` | Viaduct/bridge deck slab with both top outer edges chamfered (20 tris). |
| `chamfered_window_frame` | `pub fn chamfered_window_frame(width: f32, height: f32, frame_w: f32, depth: f32, bevel: f32) -> MeshData` | Watertight rectangular window/sign frame with front outer+inner rim bevels (48 tris vs 32 plain, 1.5x). |
| `SignageAtlasLayout` | `pub struct SignageAtlasLayout` | Generic UV-region contract (`atlas_cols`, `atlas_rows`, `panel_uvs`, `emissive_tint_per_slot`) for artist-authored signage atlases. |
| `SignagePanelSpec` | `pub struct SignagePanelSpec` | Material slots and dimensions for a mounted signage panel. |
| `build_signage_panel` | `pub fn build_signage_panel(spec: &SignagePanelSpec, atlas: &SignageAtlasLayout, slot: usize) -> Vec<(MatSlot, MeshData)>` | Build local-space housing, beveled frame, atlas-mapped emissive face and glass rim meshes for one signage slot. |
| `DistrictRule` | `pub struct DistrictRule` | Radial district zoning rule (density, height scale, archetypes, walkways, prop density, lighting). |
| `SynthesizedCity` | `pub struct SynthesizedCity` | Complete instancing-ready city output (`kit_meshes`, `instances`, `unique_meshes`, `hero_enterables`, colliders, lights, banners, waypoints, placements). |
| `KitMesh` | `pub struct KitMesh` | Reusable single-material modular mesh tagged with `MatSlot` and local AABB for GPU instancing. |
| `CityInstance` | `pub struct CityInstance` | GPU instance referencing a `KitMesh` with transform, tint, emissive, district and shadow flag. |
| `CityBuilding` | `pub struct CityBuilding` | Terrain-grounded building placement record for overlap and foundation checks. |
| `EnterableInterior` | `pub struct EnterableInterior` | Fully enterable hero interior metadata: doors with jamb clearance, stairs, shelter boxes, acoustic portals, colliders, lights, banners and waypoints. |
| `CityLight` | `pub struct CityLight` | Street / neon / brazier / interior light record in world space. |
| `WalkWaypoint` | `pub struct WalkWaypoint` | Verified street, sidewalk, plaza, stairway, skybridge, alley and interior waypoint. |
| `synthesize_city` | `pub fn synthesize_city(site: &SiteBlueprint, height_fn: impl Fn(f32, f32) -> f32) -> SynthesizedCity` | Synthesize a full modular city or sanctuary arena purely from a `SiteBlueprint` and terrain query. |
| `cyberpunk_metropolis_500m` | `pub fn cyberpunk_metropolis_500m(seed: u64) -> SiteBlueprint` | Flagship 500 m x 500 m night sci-fi metropolis blueprint (megatower, neon canyon, residential alleys, industrial rim, skybridges). |
| `fantasy_kingdom_500m` | `pub fn fantasy_kingdom_500m(seed: u64) -> SiteBlueprint` | Flagship 500 m x 500 m terraced gothic fantasy city blueprint (cathedral, viaducts, townhouse wards, curtain wall). |
| `gothic_sanctuary_arena_100m` | `pub fn gothic_sanctuary_arena_100m(seed: u64) -> SiteBlueprint` | 100 m x 100 m ruined gothic sanctuary arena blueprint with clear 36 m combat ring, broken arches, braziers and banners. |
| `DistrictId` | `pub struct DistrictId(pub u16)` | Unique district identifier used by districts, buildings, props and signs. |
| `DistrictKind` | `pub enum DistrictKind` | Generic zoning archetype (`CorpCore`, `NeonMarket`, `TransitPlaza`, `HarborCanal`, `Megadocks`, `TheStacks`, `CliffSkyway`, `Custom(u16)`). |
| `MassingArchetype` | `pub enum MassingArchetype` | Building massing vocabulary (supertall, twin skybridge, megablock, blade tower, midrise, shopfront, warehouse, rotunda). |
| `PodiumStyle` | `pub enum PodiumStyle` | Ground-floor podium treatment vocabulary. |
| `ShaftStyle` | `pub enum ShaftStyle` | Tower shaft facade language vocabulary. |
| `CrownStyle` | `pub enum CrownStyle` | Rooftop crown treatment vocabulary. |
| `DistrictDef` | `pub struct DistrictDef` | Data-driven district zoning: polygon, height range, parcel ranges, weathering, densities, massing weights, material palette and accent colours. |
| `SplineWaypoint` | `pub struct SplineWaypoint` | Road spline control point (`pos`, `width_m`, `bank_rad`, `speed_limit_kmh`). |
| `RoadTier` | `pub enum RoadTier` | Road hierarchy (`RingExpressway`, `ElevatedSkyway`, `ArterialBoulevard`, `LocalStreet`, `ServiceAlley`). |
| `SplineSample` | `pub struct SplineSample` | Sampled spline state: `t`, `pos`, `tangent`, `right`, `elevation`, `bank_rad`, `curvature`, speed/width and automatic `is_bridge` / `is_tunnel`. |
| `HighwaySpline` | `pub struct HighwaySpline` | Catmull-Rom road / elevated expressway spline with `sample`, `sample_uniform`, `pillar_positions` and automatic bridge/tunnel classification. |
| `RailSpline` | `pub struct RailSpline` | Elevated rail viaduct spline with named stations (`sample`, `sample_uniform`, `pillar_positions`, `station_positions`). |
| `WaterwaySample` | `pub struct WaterwaySample` | Sampled canal centreline point with tangent, right vector and channel width. |
| `WaterwaySpline` | `pub struct WaterwaySpline` | Winding waterway with per-point width and automatic `detect_crossings` bridge detection against roads/rails. |
| `BridgeKind` | `pub enum BridgeKind` | Auto-detected crossing structure family (`Suspension`, `TrussRailRoad`, `UrbanArch`). |
| `BridgeCrossing` | `pub struct BridgeCrossing` | Crossing point, road direction, span, deck width, deck elevation and structural kind. |
| `ParcelBuilding` | `pub struct ParcelBuilding` | Deterministic building parcel: unique id, footprint, yaw, height, district, massing styles, materials, tint, weathering, occupancy seed, dusk wake offset and optional skybridge. |
| `RoadChunk` | `pub struct RoadChunk` | Sampled road/rail/viaduct centreline chunk clipped to one cell with tier, lanes, deck width, pillars and bridge/tunnel flags. |
| `PropSlotKind` | `pub enum PropSlotKind` | Semantic prop placement vocabulary (`CurbCorner`, `ShopThreshold`, `AlleyWallHigh`, `ViaductPier`, `HighwayShoulder`, `DockYard`, `WaterfrontBollard`, `StreetLamp`, `TrafficSignal`). |
| `PropSlot` | `pub struct PropSlot` | Deterministic prop placement record (position, yaw, kind, district, seed). |
| `SignSlotKind` | `pub enum SignSlotKind` | Semantic signage vocabulary (`BladeNeon`, `FasciaBoard`, `RooftopMonolith`, `EyeLevelPoster`, `WallStencil`, `HighwayExitGantry`). |
| `SignSlot` | `pub struct SignSlot` | Deterministic sign placement record with size, accent colour, label hint and seed. |
| `CellLod` | `pub enum CellLod` | City cell LOD (`Far`, `Mid`, `Near`) with `from_stream_lod` conversion from `StreamLod`. |
| `CityCellPlan` | `pub struct CityCellPlan` | Complete deterministic content of one cell at a requested LOD: buildings, road/rail chunks, bridges, prop slots and sign slots. |
| `CityTimeOfDayState` | `pub struct CityTimeOfDayState` | Smooth 24-hour atmosphere outputs: sun arc, lamps, neon, lit windows, ambient haze, traffic, sky glow and LUT weights. |
| `evaluate_city_time_of_day` | `pub fn evaluate_city_time_of_day(hour_0_to_24: f32) -> CityTimeOfDayState` | Evaluate the continuous wrapping 24-hour city atmosphere/emissive schedule. |
| `RoadGraph` | `pub struct RoadGraph` | Engine-generic drivable road network graph (`nodes`, `edges`, `total_road_km`) derived from a blueprint's highways and internal street splines, split at real geometric intersections and ramp connections. |
| `RoadNode` | `pub struct RoadNode` | Drivable node record: id, world position, signalized/roundabout flags, owning district and connected edge ids. |
| `RoadEdge` | `pub struct RoadEdge` | Drivable edge between two nodes: tier, lanes per direction, width, speed limit, length and intermediate centreline waypoints. |
| `RoadGraph::intersection_count` | `pub fn intersection_count(&self) -> usize` | Count nodes with three or more incident edges (real T / cross intersections, excluding degree-2 collinear joins). |
| `CityBlueprint` | `pub struct CityBlueprint` | Generic data-driven macro city blueprint with cached spline samples, building exclusion corridors and auto-detected bridges. |
| `CityBlueprint::new` | `pub fn new(seed: u64, name: impl Into<String>, size_m: f32, cell_size_m: f32, districts: Vec<DistrictDef>, highways: Vec<HighwaySpline>, rails: Vec<RailSpline>, waterways: Vec<WaterwaySpline>) -> Self` | Construct any centred city blueprint from generic data and precompute caches. |
| `CityBlueprint::cyberpunk_metropolis_3km` | `pub fn cyberpunk_metropolis_3km(seed: u64) -> Self` | Built-in data-driven 3 km x 3 km seven-district cyberpunk metropolis preset (`[-1500, 1500]`, 24x24 cells, outer ring, inner skyway, 2 rail loops + 4 stations, canal + 3 auto bridges, 3 arterials, and the dense 125 m internal street/ramp network exported by `road_graph`). |
| `CityBlueprint::with_streets` | `pub fn with_streets(self, streets: Vec<HighwaySpline>) -> Self` | Attach an explicit list of generic internal streets/ramps to any blueprint and rebuild exclusion/bridge caches. |
| `CityBlueprint::road_graph` | `pub fn road_graph(&self) -> RoadGraph` | Build the intersection-split drivable `RoadGraph` from the blueprint's highways and internal streets. |
| `CityBlueprint::generate_cell` | `pub fn generate_cell(&self, cell: CellCoord, lod: CellLod) -> CityCellPlan` | Deterministic per-cell content; `Far` keeps only buildings >= 38 m, `Mid` adds major roads/rails/bridges, `Near` adds all local roads, props and signs. |
| `CityBlueprint::district_id_at` | `pub fn district_id_at(&self, x: f32, z: f32) -> Option<DistrictId>` | Point-in-polygon district lookup in world XZ. |
| `CityBlueprint::dominant_district_for_cell` | `pub fn dominant_district_for_cell(&self, cell: CellCoord) -> DistrictId` | Sampled majority district for a cell. |
| `CityBlueprint::bridge_crossings` | `pub fn bridge_crossings(&self) -> &[BridgeCrossing]` | All automatically detected waterway bridge crossings for the blueprint. |
| `CityBlueprint::detect_bridge_crossings` | `pub fn detect_bridge_crossings(&self) -> Vec<BridgeCrossing>` | Owned clone of the auto-detected bridge crossings. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_procgen` — all unit and integration tests pass with 0 warnings and
  0 `unsafe`: generic noise, terrain, scatter, meshkit primitives, texgen kit and 24 tileable material presets, W6-5
  acceptance tests covering deterministic 3D WFC socket matching/backtracking, multi-story enterable buildings with
  stairs and shelter AABBs, terrain-conforming settlements on sloped hills (zero floating/overlapping buildings) and
  a Rapier `Revolute`-hinged door swing, plus W7-1C acceptance tests for the composable material graph, deterministic
  500 m cyberpunk/fantasy city synthesis with zero overlaps/floating foundations, Rapier walkability across curb,
  plaza, stairs and enterable doorways, and the 100 m gothic sanctuary arena. Track B4 adds `grammar::bevel::tests`
  (watertight closed shells, valid outward normals/tangents, 1.6x structural pier/frame triangle budgets) and
  `grammar::props::tests` (signage atlas grid/UV sanitisation + panel housing/frame/emissive/glass contract).
  Track D1/D1.5 adds `city_plan::tests` covering bit-deterministic 3 km preset construction, 7-district coverage
  (24x24 = 576 cells, CorpCore >= 220 m supertalls, NeonMarket 14..52 m, 200+ unique architectural combinations),
  zero building overlap with highways/arterials/rails/canal and all internal streets (oriented footprint vs road
  corridor check), exact 3 auto-detected bridges, real `HighwayExitGantry` district/distance labels, monotonic LOD
  filtering and Near cell generation speed (< 1.5 ms average in release), the continuous 24-hour atmosphere/emissive
  schedule, and a dense connected internal `RoadGraph` (>= 45 km drivable roads, >= 120 real intersections, all 7
  districts, roundabout, service alleys, highway tiers and a dominant connected component).
- `nice -n 10 cargo run --release -p nocturne_samples --example gen_level` — generic terrain + meshkit + scatter +
  PBR texture sample using only this crate (see `docs/ENGINE_GUIDE.md`).
- `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example settlement_showcase`
  — renders the W6-5 settlement/WFC showcase (4 PNGs at 1280x800 + 5 s 150-frame H.264 video) into
  `/data/nocturne-scratch/w6-5/` with 0 wgpu validation errors.

## Feature limits

- The crate provides tools and a generic level contract, not a finished game level; a game authors its own layout,
  material recipes and themed models.
- Terrain is a regular grid of samples at a fixed cell size; no arbitrary terrain splines.
- No skeletal rigs, skinning, morph targets, UV unwrap or boolean mesh operations.
- Texture synthesis is CPU-only and tileable; sizes 256 to 2048 work but larger sizes cost seconds at startup.
- Mesh kit output is static meshes with baked vertex colour/AO; animation is the game's responsibility.
- Signage atlases are an external showcase asset: the crate provides the UV-region contract and panel mesh builder, while authored 2048x2048 PNG sheets live outside git under `/data/nocturne-scratch/w9-city-b4/signage/` (generated by `tools/generate_signage_atlas.py`). The engine has no transparent glass pass yet, so the glass cover is modeled as a narrow glossy rim rather than an occluding quad.
