# W7-1C: Universal Blueprint-Over-Grammar Engine & Composable Material Graph (`nocturne_procgen`)

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_procgen/src/texgen/graph.rs` (new) + wire in `crates/nocturne_procgen/src/texgen/mod.rs`
  - `crates/nocturne_procgen/src/grammar/**` (new module tree: `mod.rs`, `blueprint.rs`, `facade.rs`, `building.rs`, `city.rs`, `props.rs`, `presets.rs`) + wire in `crates/nocturne_procgen/src/lib.rs`
  - `crates/nocturne_procgen/tests/grammar_city_tests.rs` (new)
  - `crates/nocturne_procgen/README.md` (update)
- **DO NOT touch:** `Cargo.toml`, `Cargo.lock`, existing `arch.rs`/`settlement.rs`/`texgen/materials.rs` public APIs (keep 100% backwards-compatible!), `docs/**`, `tools/**`, or any other crate.
- **Rules:** `0` compiler warnings, `0` `unsafe`, deterministic from seed, `nice -n 10` on all commands.

---

## 1. Objective & Universal Principle

Implement Nocturne's **Universal Blueprint-Over-Grammar** architecture inside `nocturne_procgen` so **ONE theme-agnostic procedural engine** can synthesize **ANY** architectural world, city, citadel, dungeon, or material purely from data blueprints — capable of driving **full 500 m × 500 m walkable, intricately detailed cities** (starting with BOTH a *Cyberpunk 2077*-vibe Sci-Fi Metropolis AND an *Elden Ring*-vibe Ancient Fantasy Kingdom, plus any future world an AI demands!) at **60+ FPS** via GPU-instancing-friendly modular output!

**ZERO cheap/lazy placeholder boxes:** Every street must carry genuine architectural rhythm and micro-detail — curb stones, gutters/grates, crosswalks/flagstone borders, recessed illuminated window grids or gothic traceried arches, pilasters/ribs/buttresses, overhanging cornices/balconies/skybridges, rooftop crowns/spires/antennas/cooling units, signage/banners, streetlamps/braziers/neon pylons, enterable ground-floor halls with working doorways & stairs, grounded terrain-graded foundations, and automatic `shelter_boxes`, `acoustic_portals`, and Rapier colliders!

---

## 2. Architecture & Required Modules

### 2.1 `src/texgen/graph.rs` — Composable Material Blueprint Graph
Pure-Rust deterministic procedural PBR texture generator driven by composable data blueprints (100% tileable at 256/512/1024 px):
- `PatternLayer`:
  - `PanelGrid { cols, rows, bevel, seam_depth, jitter }` (sci-fi hull plates, brutalist concrete, glass curtain walls),
  - `MasonryBond { courses, bricks_per_course, mortar_width, running_offset, relief }` (ashlar stone, gothic blocks, brickwork),
  - `VoronoiCells { cells, mortar_width, edge_bevel }` (flagstones, cobbles, alien scales),
  - `EmissiveWindowGrid { cols, rows, mullion_w, lit_ratio, warm_color, cool_color, neon_accent }` (skyscraper illuminated office/apartment grids with varied lit/dark rooms & interior depth tint — outputs albedo + normal + ORM + emissive glow!),
  - `NeonSignage { bars, glyphs, primary_rgb, secondary_rgb, frame_metal }` (high-contrast cyberpunk neon signage panels!),
  - `FibrousGrain { scale_x, scale_y, warp }` (wood, brushed metal, carbon weave),
  - `AsphaltTarmac { aggregate_scale, crack_density, lane_stripe: Option<LaneStripe>, wet_puddle_bias }`,
  - `OrnateStoneRelief { arch_motifs, fluting, relief_depth }` (cathedral/citadel carved stone!).
- `WearLayer`: `EdgeWear { strength, exposed_metallic }`, `CavityGrime { strength, color }`, `VerticalStreaks { density, color }` (rain/rust/moss drips), `MicroRoughness { amplitude }`.
- `MaterialBlueprint`: `name`, `base_color: [f32; 3]`, `roughness: f32`, `metallic: f32`, `emissive_strength: f32`, `pattern: PatternLayer`, `wear: Vec<WearLayer>`, `seed: u32`.
- `MaterialTextureSet`: `albedo`, `normal`, `orm` (`TextureData` matching `TextureSet`), PLUS `emissive_rgb: [f32; 3]` & optional emissive mask/intensity so neon & illuminated skyscraper windows glow crisply under HDR bloom!
- `synthesize_material(bp: &MaterialBlueprint, size: usize) -> MaterialTextureSet`: fast (`< 90 ms` @ 512²), 100% tileable, finite, deterministic.

### 2.2 `src/grammar/blueprint.rs` — Universal Architecture & Site Blueprint Schema
Completely theme-agnostic data structures (NO hardcoded `if is_medieval` branches inside the geometry engine!):
- `MassingTier`: `footprint_scale: [f32; 2]`, `height_m: f32`, `stories: u32`, `taper: f32`, `cantilever_m: f32`, `shape: FootprintShape::{Rect, ChamferedOctagon, LShape, Cross, SteppedTower}`.
- `FacadeRule`:
  - `bay_width_m: f32`, `story_height_m: f32`, `pier_width_m: f32`, `pier_depth_m: f32`,
  - `aperture: ApertureKind::{RecessedRectWindow, CurtainGlassBay, PointedGothicArch, RoseWindow, IndustrialVent, NeonSignBay, ArcadeColonnade}`,
  - `window_recess_m: f32`, `mullion_cols: u8`, `mullion_rows: u8`,
  - `cornice_height_m: f32`, `cornice_outset_m: f32`,
  - `balcony_every_n_floors: u8`, `buttress_depth_m: f32`, `pipe_conduit_density: f32`, `neon_trim_color: Option<[f32; 3]>`,
  - `wall_mat: MatSlot`, `trim_mat: MatSlot`, `window_mat: MatSlot`, `accent_mat: MatSlot`.
- `RoofRule`: `FlatParapet`, `PitchedGable { pitch_m }`, `GothicSpire { spire_height_m, pinnacles: bool }`, `SteppedCrown { tiers: u8 }`, `Dome { height_m }`, `RooftopMechanical { antennas, cooling_towers, helipad }`, `CrenellatedBattlement`.
- `ArchitectureBlueprint`: `name`, `tiers: Vec<MassingTier>`, `ground_facade: FacadeRule`, `upper_facade: FacadeRule`, `roof: RoofRule`, `enterable_ground_floor: bool`, `door_width_m: f32`, `door_height_m: f32`, `seed: u64`.
- `DistrictRule`: `name`, `radial_range: [f32; 2]` (normalized `0.0..1.0` of city half-extent), `density: f32`, `height_scale: [f32; 2]`, `building_archetypes: Vec<usize>`, `elevated_walkway_chance: f32`, `street_prop_density: f32`, `light_color: [f32; 3]`, `light_intensity: f32`, `light_spacing_m: f32`.
- `StreetTopology`: `GridWithDiagonals`, `ConcentricTerracedCitadel`, `OrganicRadial`, `MultiLevelBoulevard`.
- `SiteBlueprint`:
  - `name: String`, `extent_m: f32` (supports **`500.0`** m = 500×500m full cities!), `seed: u64`,
  - `topology: StreetTopology`, `arterial_width_m: f32`, `secondary_width_m: f32`, `alley_width_m: f32`, `curb_height_m: f32`, `sidewalk_width_m: f32`,
  - `road_mat: MatSlot`, `sidewalk_mat: MatSlot`, `plaza_mat: MatSlot`,
  - `districts: Vec<DistrictRule>`, `archetypes: Vec<ArchitectureBlueprint>`,
  - `perimeter_wall: Option<PerimeterWallRule>` (curtain wall + bastions + gatehouses OR industrial sea-wall/barrier!),
  - `hero_landmark: LandmarkRule` (central corporate megatower + neon spire OR elevated royal Gothic cathedral + grand steps!),
  - `elevated_bridges: Option<ElevatedBridgeRule>` (skybridges/monorail viaducts OR stone flying-buttress aqueducts!),
  - `street_furniture: StreetFurnitureRule` (bollards, grates, benches, market stalls/kiosks, lanterns/neon pylons, braziers, banners, overhead cables/arches!).

### 2.3 `src/grammar/{facade,building,props,city}.rs` — High-Detail Instanced 500×500m Synthesizer
**CRITICAL ENGINEERING REQUIREMENT FOR 500×500m SCALE AT 60+ FPS:**
- Do NOT bake 200 buildings into one giant 10-million-triangle un-cullable mesh!
- Instead, output a **`SynthesizedCity`** structured specifically for GPU instancing & frustum culling:
  - `kit_meshes: Vec<KitMesh>` — reusable high-detail modular meshes (building archetypes per tier/variant, road/sidewalk/curb tiles, skybridge/aqueduct spans, streetlamps/neon pylons, bollards, market stalls/kiosks, fountains/wells, gothic arches, rooftop AC/antennas, banners, doors) — each tagged with its `MatSlot` and local AABB!
  - `instances: Vec<CityInstance>` — `{ kit_mesh: usize, transform: Mat4, tint: [f32; 4], emissive: f32, district: u8, cast_shadow: bool }` — allows a rich **500×500m city** with **120–220 intricate buildings + 1,500–4,000 micro-detail street props** to stay well under `~1.8M` visible tris and draw in `< 400` instanced/batched calls!
  - `unique_meshes: Vec<(MatSlot, MeshData)>` — terrain-conforming roads/sidewalks/plazas/grand stairways/curtain walls/enterable hero interiors!
  - `hero_enterables: Vec<EnterableInterior>` — at least 2–4 fully enterable ground-floor interiors (lobby/arcade/market hall/cathedral nave) with walkable stairs, doors (`DoorSpec` with **fixed jamb clearance ≥ 0.08 m** so Rapier doors NEVER jam!), furniture, `shelter_boxes`, and `acoustic_portals`!
  - `colliders: Vec<ColliderBox>` — walkable streets, sidewalks, stairs, skybridges, building hulls, perimeter walls so the **entire 500×500m city is genuinely walkable** in `PhysicsWorld`!
  - `lights: Vec<CityLight>` — streetlamps, neon sign lights, warm braziers, plaza spotlights, interior hearth/lobby lamps!
  - `banner_anchors: Vec<BannerAnchor>` — ready for `nocturne_cloth` fluttering banners/tarps!
  - `walkable_waypoints: Vec<WalkWaypoint>` — verified ground-level, plaza, skybridge, alley, and interior camera/player waypoints for deterministic walkthroughs & automated collision checks!

### 2.4 `src/grammar/presets.rs` — Two Flagship 500×500m Blueprint Recipes (Pure Data!)
Prove the engine's universality with TWO radically different, deeply detailed **500 m × 500 m** blueprints (plus a compact 100×100m Ruined Gothic Arena blueprint for the boss fight!):
1. **`cyberpunk_metropolis_500m(seed)`:**
   - 500×500m multi-district night sci-fi metropolis (`Central Corporate Megatower Spire (120 m)` → `Neon Commercial Canyon Boulevards (35–85 m)` with multi-tier setbacks, recessed glowing window grids, vertical holographic/neon sign fins, elevated skybridges at `y = 14 m` & `28 m`, rain-slicked asphalt with lane markings, curbs, crosswalks, drainage grates, street bollards, vending kiosks, overhead power conduits → `Dense Mid-Rise Residential Alleyways` → `Industrial Perimeter`), complete with custom `MaterialBlueprint` palette!
2. **`fantasy_kingdom_500m(seed)`:**
   - 500×500m terraced ancient fantasy royal city (`Upper Terraced Citadel & Grand Gothic Cathedral with 65 m Spires, Rose Windows & Flying Buttresses` → `Grand Stepped Stone Stairways & Stone Viaduct Arches` → `Noble Timber-and-Ashlar Quarter & Fountain Plaza` with ornate gabled townhouses, colonnades, market stalls, iron braziers, fluttering banner poles → `Artisan Ward & Outer Fortified Curtain Wall with Bastion Towers & Gatehouse`), complete with custom `MaterialBlueprint` palette!
3. **`gothic_sanctuary_arena_100m(seed)`:**
   - 100×100m weathered cliffside ruined ring-arena with broken pointed-arch colonnades, mossy flagstone combat floor, perimeter brazier pillars, crumbling watchtower silhouette, and banner anchors — ready for Stage 3's *Elden Ring*-inspired Warrior vs Creature boss fight!

---

## 3. Acceptance Criteria

- **A1 (Unit & Integration Tests — `tests/grammar_city_tests.rs`):**
  1. `material_graph_synthesizes_tileable_pbr_for_scifi_and_fantasy`: synthesizes 8 distinct `MaterialBlueprint`s (`EmissiveWindowGrid`, `NeonSignage`, `AsphaltTarmac`, `PanelGrid`, `OrnateStoneRelief`, `MasonryBond`, `VoronoiCells`, `FibrousGrain`) at `256²` & `512²`; verifies finite pixels, seam tileability (`mean edge diff < 18.0`), valid normal Z > 0, and `< 120 ms` per 512² material.
  2. `same_grammar_engine_builds_500m_cyberpunk_and_500m_fantasy_cities`: runs `synthesize_city` on BOTH `cyberpunk_metropolis_500m` and `fantasy_kingdom_500m` over realistic terrain height functions:
     - verifies deterministic reproducibility (2 runs identical),
     - verifies full `>= 460 m × 460 m` spatial footprint coverage,
     - verifies `>= 80` buildings and `>= 800` street/detail instances per city,
     - verifies **0** overlapping building footprints, **0** floating building foundations, **0** inconsistent `MeshData`s,
     - verifies enterable ground-floor interiors with non-empty `shelter_boxes`, `acoustic_portals`, and non-jamming `DoorSpec` jamb clearance (`>= 0.06 m`),
     - verifies generation completes in **`< 4.0 s`** per 500×500m city in `--release`!
  3. `both_500m_cities_are_walkable_in_physics_world`: loads generated colliders into `nocturne_physics::PhysicsWorld` and verifies a `CharacterController` walks smoothly across street, sidewalk curb, stairway/plaza, and into an enterable building doorway without falling through or getting snagged!
  4. `gothic_arena_100m_provides_clean_flat_combat_floor_and_ring_cover`: verifies the 100×100m sanctuary arena has an unobstructed central `>= 36 m` diameter combat ring surrounded by ruined gothic arches, braziers, and valid colliders.
- **A2 (Zero Regressions & Hygiene):**
  - `nice -n 10 cargo test --release -p nocturne_procgen` — ALL existing (50) + new tests pass, **0 warnings**, **0 `unsafe`**.
  - `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
