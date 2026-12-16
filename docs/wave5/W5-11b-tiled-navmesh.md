# W5-11b — Tiled Navigation Mesh for 5×5 km Worlds (`nocturne_ai::nav::tiled`)

## Goal
Implement scalable, streaming-friendly **tiled navigation (`TiledNavMesh`)** for large open worlds (up to 5×5 km and beyond, `ROADMAP.md` §5.5) inside `crates/nocturne_ai/`, pure CPU, zero new external crates, 100% deterministic, behind a clean engine-agnostic interface (accepting height/slope/obstacle queries as closures so `nocturne_ai` stays decoupled from terrain/game crates).

## Owned Files (STRICTLY DISJOINT from W5-11a and FormFrame spike — ONLY modify/create these 4 files in `/data/nocturne`)
- `crates/nocturne_ai/src/nav/tiled.rs` (new)
- `crates/nocturne_ai/src/nav/mod.rs`
- `crates/nocturne_ai/tests/tiled_nav_tests.rs` (new)
- `crates/nocturne_ai/README.md`

Do NOT touch `Cargo.toml`, `crates/nocturne_ai/Cargo.toml`, `crates/nocturne_world`, `crates/nocturne`, `tools/`, or `docs/WAVE5.md`. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

## Exact Specification

### 1. Data Structures & Tile Streaming (`crates/nocturne_ai/src/nav/tiled.rs`)
- **`NavTileCoord { tx: i32, tz: i32 }`** (`Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash`)
- **`TiledNavConfig`:**
  - `tile_size_m: f32` (default `64.0`, matches terrain tile sub-blocks cleanly)
  - `cells_per_tile: u32` (default `32`, i.e. `2.0 m` nav resolution per cell; clamped `[8, 128]`)
  - `max_slope_deg: f32` (default `35.0`)
  - `max_step_height_m: f32` (default `0.75`, max elevation delta between adjacent walkable cells)
  - `agent_radius_m: f32` (default `0.5`, erodes 1 cell around impassable obstacle footprints if `>= 0.5 * cell_size`)
  - `max_cached_tiles: usize` (default `256` — supports a `1024×1024 m` active window around agents with deterministic LRU/furthest eviction)
- **`NavSample`:** returned by caller's world-query closure `Fn(f32, f32) -> NavSample`:
  - `height: f32`
  - `slope_deg: f32`
  - `blocked: bool` (water too deep, cottage footprint, steep cliff, rock obstacle)
  - `cost: f32` (traversal cost multiplier, e.g. `1.0` meadow, `0.65` road/cobble lane, `1.5` steep/mud; clamped `>= 0.1`)
- **`NavTile`:**
  - Baked from `NavTileCoord` + `TiledNavConfig` + `sample_fn`:
    - Stores `walkable: Vec<bool>`, `heights: Vec<f32>`, `costs: Vec<f32>` (`cells_per_tile²`), plus **connected component region IDs (`regions: Vec<u16>`)** (flood-filled within the tile!) and **border portals (`NavPortal`)** along all 4 edges (`North/South/East/West`) recording contiguous walkable edge spans + region ID + midpoint height!
    - Baking one `32×32` tile must take **`< 0.5 ms`** in `--release`!
- **`TiledNavMesh`:**
  - `new(config: TiledNavConfig) -> Self`
  - `build_or_insert_tile(&mut self, coord: NavTileCoord, sample: &impl Fn(f32, f32) -> NavSample) -> &NavTile`
  - `remove_tile(&mut self, coord: NavTileCoord) -> bool`
  - `ensure_radius(&mut self, center_xz: Vec2, radius_m: f32, sample: &impl Fn(f32, f32) -> NavSample) -> usize` (builds missing tiles inside `radius_m`, evicts furthest tiles above `max_cached_tiles`, rebuilds cross-tile portal links cleanly!)
  - `tile_count(&self) -> usize`, `portal_link_count(&self) -> usize`, `is_walkable(&self, world_xz: Vec2) -> bool`, `sample_height(&self, world_xz: Vec2) -> Option<f32>`
  - **Hierarchical Cross-Tile Pathfinding (`find_path(&self, start: Vec3, goal: Vec3) -> Option<Vec<Vec3>>`):**
    1. Snap `start` and `goal` to nearest walkable cell within a small search radius (`<= 4` cells); return `None` cleanly if unreachable or outside loaded tiles.
    2. **Stage 1 (Coarse Portal Graph A*):** if `start` and `goal` are in different tiles (or disconnected regions), run A* over the inter-tile `(NavTileCoord, region_id)` portal graph (deterministic tie-breaking!) to find the sequence of tiles/portals connecting `start` → `goal`.
    3. **Stage 2 (Local Corridor A* + Line-of-Sight String Pulling):** refine across the corridor tiles (8-connected with corner-cutting prevention, respecting `max_step_height_m` and `cost` multipliers), then smooth with ray/Bresenham walkable line-of-sight string pulling so paths are crisp, natural, low-waypoint 3D polylines (`Vec<Vec3>` with real terrain `y` heights) instead of zig-zag grid stairs!
    4. **Dynamic obstacle invalidation:** `invalidate_tile(&mut self, coord)` + rebuild updates neighbor portal links cleanly (so opening/closing a gate or building a wall re-routes agents immediately!).

### 2. Exports & Docs (`crates/nocturne_ai/src/nav/mod.rs`, `crates/nocturne_ai/README.md`)
- Export `pub mod tiled;` and re-export `NavTileCoord`, `TiledNavConfig`, `NavSample`, `NavTile`, `NavPortal`, `TiledNavMesh` from `nav::mod`.
- Update `crates/nocturne_ai/README.md` with the new tiled navmesh types and functions (matching `tools/check_docs.py` exact public-item checks!).

### 3. Tests (`crates/nocturne_ai/tests/tiled_nav_tests.rs`)
Write comprehensive deterministic tests covering:
1. **Single-tile & cross-tile obstacle detour:** path routes cleanly across 4+ tiles around a river/canyon barrier with a single narrow bridge crossing, and string-pull reduces waypoints significantly while staying 100% on walkable cells.
2. **5×5 km scale streaming & eviction:** stream a `512 m` window along a 2 km journey (`x = -1000 .. +1000`), asserting `tile_count() <= max_cached_tiles`, zero leaks, and valid multi-tile paths (`> 400 m` long) across rolling hills + steep impassable cliffs + cheaper road bonus (`road` path preferred over higher-cost rough ground!).
3. **Unreachable / island detection:** separated by water or cliff wall returns `None` fast via the coarse portal graph.
4. **Dynamic tile rebuild:** blocking a bridge tile and rebuilding re-routes via an alternate bridge (or returns `None` when no other bridge exists).
5. **Performance & determinism:** two runs produce bit-identical paths; tile build `< 1.0 ms` (target `< 0.5 ms`), cross-tile `500 m` path query `< 5.0 ms` in `--release`.

## Acceptance Criteria
1. **A1:** `nice -n 10 cargo test --release -p nocturne_ai` — 100% pass (all existing AI tests + all new tiled navmesh tests), **0 warnings**.
2. **A2:** `nice -n 10 python3 tools/check_docs.py` — exit 0.
3. **A3:** Report exact test count, per-tile build ms, and 500 m cross-tile query ms.
