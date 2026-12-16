# nocturne_fracture

Deterministic AAA 3D structural destruction for Nocturne: Voronoi volumetric shell/convex fracture, chipped
jagged interior relief, shard connectivity & ground-anchor support graphs with compound-body toppling and
secondary ground-impact shattering, hollow-shell plank fracture, general concave triangle-mesh plane slicing,
and live `nocturne_physics` bodies.

## Modules

- `crates/nocturne_fracture/src/voronoi.rs` — deterministic seed generation, 3D Sutherland-Hodgman
  half-space clipping, contact-tagged bisector caps, planar interior UV projection, and the `FracturePattern`
  site distributions.
- `crates/nocturne_fracture/src/shard.rs` — exact signed-tetrahedron volume and centroid, recentered
  exterior/interior `MeshData`, shared bisector `ShardContact` records, sharp creased normals, hull point
  clouds, and mass properties.
- `crates/nocturne_fracture/src/config.rs` — `FractureOptions` (interior roughness, noise frequency, wood
  grain axis) and `FractureMode::HollowShell { wall_thickness }`.
- `crates/nocturne_fracture/src/relief.rs` — deterministic multi-octave rock/wood fracture noise, concentric
  ring subdivision of interior faces with fixed watertight boundary rings, and crisp per-triangle creased normals.
- `crates/nocturne_fracture/src/graph.rs` — `FractureStructure` contact adjacency/bond graph, ground/wall
  anchoring, localized `apply_impact` stress bonds, anchored-island preservation, detached-island
  `Shape::Compound` spawning, and secondary ground-impact fracture into individual `Shape::ConvexHull` rubble.
- `crates/nocturne_fracture/src/hollow.rs` — hollow box shell decomposition into non-overlapping top/bottom/
  side panels fractured into elongated planks/splinters with a genuinely empty interior cavity.
- `crates/nocturne_fracture/src/concave.rs` — `slice_mesh_by_plane` triangle-plane clipping with 2D loop
  tracing & ear-clipping concave cap triangulation, plus recursive `fracture_concave_mesh`.
- `crates/nocturne_fracture/src/destructible.rs` — one-call `nocturne_physics` integration that
  registers convex hulls, spawns dynamic shard bodies, and applies radial/directional/spin impulses.
- `crates/nocturne_fracture/src/lib.rs` — crate root and public re-exports.

## Fracture Patterns

- `Uniform` — evenly scattered jittered 3D Voronoi seeds (Latin-hypercube stratified).
- `ImpactClustered { local_point, concentration }` — dense tiny splinters near the impact crater,
  with larger structural chunks farther away.
- `WoodSplinters { grain_axis, anisotropy }` — anisotropic Voronoi metric stretched along the grain
  axis for long jagged wooden splinters.
- `StoneMasonry { courses }` — horizontally bedded seed courses producing blocky masonry rubble.

## Structural Destruction (`FractureStructure`)

`FractureStructure::from_result` builds the pairwise shard contact graph from shared bisector face areas
(`shared_area > 1e-4 m² → bond_strength = shared_area * tensile_strength`) and marks grounded shards
(`y <= min_y + anchor_band`, optionally plus a `WallAnchor` plane). `apply_impact(world_point, radius, force)`
breaks only bonds inside the stress radius weighted by `1 / dist^2`, detaches direct blast-core shards as
individual convex hulls with impulses, keeps the anchored island static & intact, and queues every detached
multi-shard connected island as one `Shape::Compound` body (spawned by `spawn_detached`). Feeding
`PhysicsWorld::drain_contact_events` into `handle_contact_events` detects falling compounds hitting static
ground above `impact_break_speed` and shatters them into tumbling individual `Shape::ConvexHull` rubble.

## Entry Points

| Item | Description |
| --- | --- |
| `fracture_mesh` | Fracture any closed convex `MeshData` into N deterministic convex Voronoi shards (legacy flat interiors). |
| `fracture_mesh_with_options` | Fracture with `FractureOptions`: chipped interior relief, wood grain ridges, or hollow-shell mode. |
| `fracture_box` | Convenience wrapper fracturing a centered box of full extents. |
| `fracture_box_with_options` | Convenience wrapper for a centered box with relief/topology options. |
| `box_mesh` | Builds a centered CCW box `MeshData` whose UVs are measured in metres. |
| `FracturePattern` | Seed distribution strategy: uniform, impact-clustered, wood splinters, stone masonry. |
| `FractureOptions` | `fracture_roughness`, `relief_frequency`, optional `grain_axis`, and `mode`. |
| `FractureMode` | `Solid` Voronoi cells or `HollowShell { wall_thickness }` plank shell topology. |
| `FractureShard` | One shard: `exterior_mesh`, `interior_mesh`, `local_centroid`, `volume`, `mass`, `hull_points`, `contacts`. |
| `FractureShard::combined_mesh` | Merges exterior and interior geometry into one recentered mesh. |
| `ShardContact` | Shared bisector face neighbor, area, centroid, and outward normal. |
| `FractureResult` | Fracture output: `shards`, `total_volume`, `source_volume`. |
| `FractureResult::volume_error` | Relative volume conservation error. |
| `fracture_hollow_box` | Fracture a hollow box into realistic planks/splinters around an empty cavity. |
| `fracture_hollow_box_with_options` | Hollow-shell fracture with explicit seed pattern and interior relief options. |
| `slice_mesh_by_plane` | Slice any closed concave triangle mesh into `(positive, negative)` closed capped halves. |
| `fracture_concave_mesh` | Recursively plane-fracture a closed concave mesh into closed `ConcavePiece`s. |
| `ConcavePiece` | One recentered closed concave piece: `mesh`, `local_centroid`, `volume`, `mass`. |
| `ConcaveFractureResult` | Concave fracture output with `pieces`, `total_volume`, `source_volume`, `volume_error`. |
| `FractureStructure` | Contact/bond support graph, localized impacts, anchored island, compound toppling, secondary shatter. |
| `StructureConfig` | Anchor band, tensile strength, secondary impact speed threshold, core fraction, wall anchor. |
| `WallAnchor` | Optional wall support plane (`point`, `normal`, `band`) for attached shards. |
| `FractureBond` | Structural bond between shard pair with shared area, strength, centroid, broken flag. |
| `DetachedChunk` | Detached multi-shard island simulated as one `Shape::Compound` body (and its `local_offsets`). |
| `FreeShardBody` | Individual shard simulated as a `Shape::ConvexHull` body with hull handle and mass. |
| `ImpactReport` | Result of `apply_impact`: broken bonds, core shards, detached islands, anchored shards, hits. |
| `SpawnSummary` | Counts of spawned core shards, compound chunks, singleton islands, and total bodies. |
| `StructureShatterEvent` | Emitted when a falling compound shatters on static ground contact. |
| `ShardWorldPose` | Current world pose of one shard (anchored static, in compound, or free). |
| `spawn_fracture_shards` | Adds convex hulls and spawns dynamic shard bodies with impact impulses. |
| `ImpactImpulse` | World impact point, direction, strength (shard speed scale), and radial spread. |
| `ImpactImpulse::new` | Convenience constructor for `ImpactImpulse`. |
| `SpawnedShard` | Spawned body handle, hull handle, shard index, and mass. |

## Verification & Showcase

Run the automated verification suite (9 tests: 4 original + 5 W6-2b structural/relief/hollow/concave tests,
release mode):

```bash
nice -n 10 cargo test --release -p nocturne_fracture
```

Run the live courtyard AAA destruction showcase under the shared GPU lock. It renders native-resolution
TAA-off captures (zero temporal ghosting) of the 3-stage sequence and writes four 1280x800 PNGs
(`pillar_crater_topple.png`, `secondary_shatter.png`, `hollow_crate_burst.png`, `rubble_final.png`) plus the
5-second 150-frame 30 fps H.264 `fracture_aaa_demo.mp4` chunk (960x600) into `/data/nocturne-scratch/w6-2b/`:

```bash
flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_fracture --example fracture_showcase
```

The showcasing example lives at `crates/nocturne_fracture/examples/fracture_showcase.rs`; the tests
live at `crates/nocturne_fracture/tests/fracture_tests.rs`.

Documentation and architecture gates:

```bash
nice -n 10 python3 -I tools/check_docs.py
nice -n 10 python3 -I tools/check_arch.py
```
