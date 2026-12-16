# W6-5: Procedural Settlements, 3D Wave Function Collapse & Rich Enterable Interiors

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_procgen/src/**` (add `wfc3d.rs`, `building.rs`, `interior.rs`, `settlement.rs`; wire exports in `src/lib.rs`)
  - `crates/nocturne_procgen/tests/settlement_wfc_tests.rs` (new)
  - `crates/nocturne_procgen/examples/settlement_showcase.rs` (new)
  - `crates/nocturne_procgen/README.md` (update)
- **DO NOT touch:** `Cargo.toml` (dev-deps `nocturne_render`, `nocturne_physics`, `png` are already wired), `Cargo.lock`, `docs/**`, `tools/**`, or any other crate.
- **Rules:** `0` compiler warnings, `0` `unsafe`, `0` wgpu validation errors, deterministic from seed, `nice -n 10` on all commands, wrap EVERY GPU run with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.

---

## 1. Objective & AAA Quality Bar

Deliver a production, general-purpose procedural architecture, 3D WFC, and settlement generation toolkit inside `nocturne_procgen` that any Nocturne game (medieval RPG, tactical FPS compound, frontier village, ruined fortress) can use out of the box.

Visual & structural benchmark: *Kingdom Come: Deliverance* / *The Witcher 3* / *Elden Ring* — grounded stone foundations graded into terrain (zero floating corners), genuinely enterable multi-story timber-and-stone buildings with walkable staircases & landings, physically hinged doors (`DoorSpec` ready for Rapier `JointDesc::Revolute`), rich furnished interiors (warm hearths, tables, benches, shelves, barrels, crates, wall torches), organic curved cobblestone roads, and 3D WFC modular ruins/towers.

---

## 2. Architecture & Required Modules

### 2.1 `src/wfc3d.rs` — Deterministic 3D Wave Function Collapse Solver
Generic, data-driven 3D WFC solver (zero hardcoded geometry):
- `SocketId(pub u16)`, `Dir3D::{PosX, NegX, PosY, NegY, PosZ, NegZ}`, `RotY` (0°, 90°, 180°, 270°).
- `WfcTileDesc`: `id: u16`, `name: &'static str`, `weight: f32`, `sockets: [SocketId; 6]` (matching `Dir3D`), `allow_rotations: bool`, `vertical_symmetric: bool`.
- `WfcGridConfig`: `dims: [usize; 3]` (`x, y, z`), `seed: u64`, `max_backtracks: usize`.
- `WfcSolver3D`:
  - Expands rotatable tiles into oriented variants (`TileVariant { tile_id, rot_y }`), rotating horizontal sockets (`+X -> +Z -> -X -> -Z` consistently!).
  - Supports pre-seeding/pinning boundary cells (`pin_cell(x, y, z, allowed_tile_ids)` — e.g. empty air at top boundary, solid ground/foundation at `y = 0`, central doorway/courtyard constraints).
  - Shannon entropy cell selection with deterministic tie-breaking from seeded RNG, AC-3/AC-4 constraint propagation queue, and snapshot-based backtracking on contradiction (returns clean `Result<WfcSolution3D, WfcError>`).
  - Performance: solving a `10×6×10` 3D grid with ≥ 12 modular architectural tiles completes in **< 25 ms** in `--release`.

### 2.2 `src/interior.rs` — Furnished Interior Props & Room Kits
Data-driven procedural furniture & interior props built with `meshkit` (outward normals, tangents, metric UVs, separated by material role `MaterialRole::{Stone, Plaster, Timber, Roof, Cobble, Iron, Fabric, Ember, LanternGlass}`):
- `RoomFurnitureSpec`: `room_min: Vec3`, `room_max: Vec3`, `doorway_pos: Vec3`, `doorway_dir: Vec3`, `hearth_pos: Option<Vec3>`, `stair_footprint: Option<(Vec3, Vec3)>`, `room_kind: RoomKind::{LivingRoom, TavernHall, Guardhouse, Bedroom, Storage}`, `seed: u64`.
- Generates collision-checked, non-overlapping furniture (strictly keeping doorway clearance corridor and staircase landing unobstructed!):
  - Heavy trestle timber table + benches/stools, wooden wall shelving with crates/bottles, banded oak barrels, storage crates, framed bed with folded fabric blanket/rug, iron wall sconces/chandelier anchor, fireplace log grate.
- Returns `InteriorLayout`: merged meshes per `MaterialRole`, `light_anchors: Vec<LightAnchor>` (position, color, intensity, radius), `collider_boxes: Vec<ColliderBox>` (`center, half_extents, yaw`).

### 2.3 `src/building.rs` — Multi-Story Enterable Buildings & Hinged Doors
Extends the existing `arch.rs` cottage kit into full multi-story enterable buildings (`BuildingArchetype::{Cottage, TwoStoryHouse, TavernHall, Watchtower, RuinedTower}`):
- `BuildingSpec`: `archetype`, `footprint_m: [f32; 2]`, `stories: u8` (1..=3), `wall_thickness_m: f32` (≥ 0.36 m), `foundation_depth_m: f32` (skirt extending below `y = 0` so buildings NEVER float on sloped terrain!), `seed: u64`.
- Genuine multi-story enterable construction:
  - Thick masonry base + timber-framed upper stories (overhanging jetty beams, quoined stone corners, gable rafters, pitched slate/tile roof with chimney).
  - Real openings for doorways and framed recessed windows (with lintels, sills, and mullions — NO z-fighting solid walls covering doors!).
  - **Walkable interior staircase** connecting floor `0` to floor `1` (and `2` on towers/tall houses) with proper riser/tread geometry (`riser <= 0.22 m`, `tread >= 0.26 m`), wooden railing/newel posts, and clear stairwell opening cut through the upper floor slab!
  - **Physically hinged door leaf metadata (`DoorSpec`):** `hinge_pos_local: Vec3`, `hinge_axis: Vec3` (`+Y`), `leaf_size: Vec3` (width, height, thickness), `open_angle_range: [f32; 2]` (e.g. `0.0..1.85 rad`), `mesh: MeshData`, ready to mount directly onto a Rapier `JointDesc::Revolute`!
  - **First-class cross-system metadata (zero rendering/audio coupling):**
    - `shelter_boxes_local: Vec<([f32; 3], [f32; 3])>` — exact interior AABBs for `Renderer::set_shelter_boxes` (W6-4b rain/snow indoor dry exclusion!).
    - `acoustic_portals_local: Vec<PortalSpec>` — doorway & window openings (`center`, `normal`, `width`, `height`, `is_door`) for W6-6 spatial audio diffraction!
    - `collider_boxes_local: Vec<ColliderBox>` — wall segments, floors, stair treads, roof slopes for physics!
    - `light_anchors_local: Vec<LightAnchor>` — hearth fire, hanging lanterns, porch lamps!
  - Furnishes each story via `interior::populate_room` and includes WFC-driven ruined/fortified tower variants via `wfc3d::WfcSolver3D`!

### 2.4 `src/settlement.rs` — Terrain-Conforming Procedural Settlements
Generic settlement layout generator taking ANY height query `height_fn: impl Fn(f32, f32) -> f32`:
- `SettlementKind::{Village, Town, RuinedKeep}`.
- `SettlementSpec`: `kind`, `center: [f32; 2]`, `radius_m: f32`, `building_count: usize`, `seed: u64`.
- Generates:
  - Smooth organic curved cobblestone main road + plaza/well square + branching footpath strips conforming closely to terrain height (embedded slightly at edges with zero floating gaps).
  - Slope-aware building placement along roads & around the central plaza: samples terrain under all 4 footprint corners, skips cliffs (`slope > 0.35`), sets foundation skirt depth automatically from `max_y - min_y + 0.5 m` so **0 corners ever float**, enforces minimum building-to-building & road clearance (`0` overlapping footprints!).
  - Perimeter low dry-stone courtyard walls / ruined battlements + entrance gate arch + street lantern posts + cloth banner pole anchors (`BannerAnchor`) + scatter props (cart, crates, barrels, well).
  - Aggregates world-space meshes per `MaterialRole`, world-space `doors: Vec<DoorSpec>`, `shelter_boxes`, `acoustic_portals`, `collider_boxes`, `light_anchors`, and `banner_anchors`.

---

## 3. Acceptance Criteria

- **A1 (Unit & Integration Tests — `tests/settlement_wfc_tests.rs`):**
  1. `wfc3d_solves_deterministic_modular_tower_with_valid_sockets`: solves a `8×6×8` 3D modular architecture grid deterministically from seed (`2` runs produce byte-identical solutions), verifies **100%** of adjacent internal cell pairs match socket IDs, and completes in `< 25 ms`.
  2. `wfc3d_backtracks_cleanly_and_respects_pinned_boundaries`: pins floor/roof/doorway cells, verifies constraints hold and solver backtracks without panicking.
  3. `multistory_building_has_open_doorway_walkable_stairs_and_shelter_aabb`: verifies `TwoStoryHouse` and `TavernHall` produce non-empty meshes, valid `DoorSpec` hinge within doorframe, `stair_steps` with riser `<= 0.24 m`, interior `shelter_boxes`, `acoustic_portals`, and zero furniture intersecting the doorway clearance box.
  4. `settlement_on_sloped_terrain_has_zero_floating_or_overlapping_buildings`: runs `Village`, `Town`, and `RuinedKeep` over a rolling hillside height function; verifies zero building-building footprint overlaps, zero road-building collisions, every building's foundation skirt extends below its lowest terrain corner, and deterministic reproducibility.
  5. `hinged_door_opens_smoothly_in_rapier_revolute_joint`: mounts a generated `DoorSpec` in `nocturne_physics::PhysicsWorld` with `JointDesc::Revolute`, applies a gentle push impulse, and verifies the door swings open smoothly within its angle limits and stops cleanly without exploding.
- **A2 (AAA Visual Showcase — `examples/settlement_showcase.rs`):**
  - Renders a generated hilly riverside/meadow settlement (using `nocturne_procgen::texgen::materials` PBR textures: `dry_stone_wall`, `aged_lime_plaster`, `timber_planks`, `slate_shingles`, `cobblestones`, `forged_iron`, `wool_cloth` + warm golden-hour & dusk lighting + live Rapier hinged doors swinging open!) with `nocturne_render` at `1280×800` (TAA off or converged cleanly, 0 wgpu validation errors).
  - Writes to `/data/nocturne-scratch/w6-5/`:
    1. `settlement_aerial.png` (`1280×800`) — elevated 3/4 overview showing the generated town/village layout, curved cobble main street, plaza well, multi-story timber-and-stone buildings, stone walls, grounded foundations on sloped terrain.
    2. `street_courtyard.png` (`1280×800`) — street-level view down the cobblestone lane looking past a two-story overhanging timber house, warm porch lanterns, open hinged wooden door, and stone courtyard wall.
    3. `enterable_interior.png` (`1280×800`) — **inside** a furnished multi-story building showing the timber staircase going upstairs, trestle table & benches, shelving/barrels, warm glowing fireplace hearth, and the Rapier-hinged wooden door swung open onto the sunlit cobblestone street outside!
    4. `wfc_ruined_keep.png` (`1280×800`) — 3D WFC-generated modular ruined stone watchtower/keep with arches, battlements, broken walls, and courtyard rubble.
    5. `settlement_demo.mp4` (`960×600`, 150 frames, 30 fps, `5.0 s`, H.264 `yuv420p`) — smooth camera walkthrough gliding down the cobblestone street, through the Rapier-hinged door as it swings open, and into the warm hearth-lit interior looking up the staircase!
- **A3 (Hygiene & Gates):**
  - `nice -n 10 cargo test --release -p nocturne_procgen` — all tests pass, **0 warnings**, **0 `unsafe`**.
  - `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
  - GPU showcase runs under `flock /data/nocturne/target/gpu.lock` and reports **0 wgpu validation errors**.
