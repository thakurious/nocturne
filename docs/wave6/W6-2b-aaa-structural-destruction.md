# W6-2b: AAA Structural Destruction Upgrade (`nocturne_fracture`)

Workspace: `/data/nocturne` (standalone MIT engine repo).
Depends on (read-only): `nocturne_core`, `nocturne_physics` (Rapier 0.36.1 with `Shape::ConvexHull` AND `Shape::Compound`!), `nocturne_render`, `nocturne_procgen`.

## Goal

Upgrade `crates/nocturne_fracture` from basic whole-object Voronoi slicing to **AAA structural destruction** (*Control* / *Battlefield* / *Unreal Chaos* quality):

1. **Shard Connectivity & Ground-Anchor Support Graph (`graph.rs` — `FractureStructure`):**
   - Automatically compute the **contact adjacency graph** between every pair of Voronoi shards (shared bisector face area `> 1e-4 m²` → structural bond with `bond_strength = shared_area * material_tensile_strength`) and mark **anchored/grounded shards** (shards touching the base/support plane `y <= min_y + anchor_band` or wall anchor plane).
   - **Localized damage & cascading collapse (`apply_impact(&mut self, world_point, radius, force)`):**
     - Breaks ONLY the bonds inside the impact stress radius (weighted by `1 / dist^2`)!
     - Runs BFS/DFS connectivity from anchored shards:
       - **Anchored island** stays **static & intact** (the base of a pillar stays firmly planted on the ground; an intact wall stays standing with a jagged hole punched through it!).
       - **Detached multi-shard islands** spawn as **single connected `Shape::Compound` rigid bodies** (e.g., the severed upper half of a stone pillar topples intact under gravity!) instead of instantly popping into 28 floating wedges!
       - **Secondary impact fracture:** when a falling compound chunk slams into the ground/courtyard above `impact_break_speed`, its internal bonds fracture on contact, shattering the toppled column into tumbling individual `Shape::ConvexHull` rubble pieces!!
       - **Shattered crater shards** inside the direct blast core detach immediately as individual `Shape::ConvexHull` bodies with radial/directional impulses!

2. **Chipped, Jagged Interior Fracture Relief (NO flat "sliced cheese" planes!):**
   - On every interior fracture face (`face.interior == true`), subdivide the polygon (centroid fan + mid-edge subdivision or concentric ring) and displace ONLY interior vertices (leaving shared boundary edges 100% fixed so every shard stays **watertight & manifold**!) along the face normal using deterministic multi-octave rock/wood fracture noise (`fracture_roughness: f32`, e.g., `0.015–0.035 m` on stone, `0.008 m` longitudinal ridges on wood)!
   - Recompute crisp per-triangle / creased normals so every broken stone face catches dramatic, jagged specular & shadow relief instead of looking like flat smooth triangles!

3. **Hollow-Shell Structural Fracture (Crates, Walls, Containers) + General Concave Triangle-Mesh Slicing:**
   - **Hollow-shell / plank fracture (`fracture_hollow_box` / `FractureMode::HollowShell { wall_thickness }`):** fractures hollow crates, wooden boxes, and thin walls into **realistic hollow side planks, corner posts, and wall panels** instead of solid filled blocks!
   - **General concave `MeshData` plane slicing (`slice_mesh_by_plane` / `fracture_concave_mesh`):** slices ANY arbitrary closed (even concave, L-shaped, arched, or imported `.glb`) triangle mesh against a sequence of cut planes using triangle-plane clipping + 2D loop tracing & ear-clipping cap triangulation so non-convex assets (statues, archways, ship hulls) fracture cleanly too!

4. **AAA Destruction Showcase (`examples/fracture_showcase.rs` — zero TAA ghosting!):**
   - Fix the TAA ghosting seen in W6-2 (`renderer.reset_temporal()` or disable/cleanly step TAA on sudden mesh swap + properly despawn/fade dust puffs without leaving translucent silhouettes on the brick wall!).
   - Build a dramatic, realistic **3-stage AAA destruction sequence**:
     - **Stage 1 (`t = 0.25 s`):** Focused mid-height impact punches a jagged crater out of the stone pillar — **anchored lower stub stays standing firmly on the cobblestones**, shattered crater shards fly outward in a dust burst, and the **intact upper half of the pillar tilts and topples as a connected `Shape::Compound` body!**
     - **Stage 2 (`t = 0.75–1.2 s`):** The toppling upper pillar **slams onto the cobblestones and shatters dynamically on secondary impact** into jagged, rock-chipped convex rubble!
     - **Stage 3 (`t = 1.4 s`):** Side impact smashes a **hollow wooden crate** (built from real hollow planks/slats, NOT a solid block!) sending individual splintered planks flying and tumbling across the rubble!
   - Render to `/data/nocturne-scratch/w6-2b/`:
     - `pillar_crater_topple.png` (`1280×800` — anchored base standing + mid crater + intact upper column tilting!)
     - `secondary_shatter.png` (`1280×800` — toppled upper pillar shattering dynamically on ground impact with chipped rock faces!)
     - `hollow_crate_burst.png` (`1280×800` — hollow wooden crate bursting into realistic planks/splinters!)
     - `rubble_final.png` (`1280×800` — anchored broken pillar stub still standing amid jagged settled stone rubble & wood planks, ZERO TAA ghosting on brick wall!)
     - **`fracture_aaa_demo.mp4`** (`960×600`, 150 frames = 5.0 s @ 30 fps, H.264 `yuv420p` via `nice -n 10 ffmpeg`)!

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from running W6-1d and W6-4b):**
- `crates/nocturne_fracture/**`

**Do NOT touch** root `Cargo.toml`, `Cargo.lock`, `crates/nocturne_render/**`, `crates/nocturne_world/**`, `crates/nocturne_cloth/**`, `crates/nocturne_vehicle/**`, `crates/nocturne_physics/**`, `tools/**`, `THIRD_PARTY_NOTICES.md`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Zero compiler warnings, zero `unsafe`, deterministic from seed, 0 wgpu validation errors.

## Acceptance Criteria

- **A1 (Tests):**
  `nice -n 10 cargo test --release -p nocturne_fracture` → 0 warnings, 0 failed:
  - All 4 original fracture tests STILL pass.
  - New tests pass:
    1. `connectivity_graph_keeps_base_anchored_and_topples_upper_compound`
    2. `secondary_impact_shatters_falling_compound`
    3. `chipped_interior_relief_preserves_watertight_edges_and_adds_normal_variance`
    4. `hollow_shell_crate_fractures_into_planks`
    5. `concave_l_shape_mesh_slices_into_closed_halves`
- **A2 (Visual captures & MP4):**
  All 4 PNGs (`pillar_crater_topple.png`, `secondary_shatter.png`, `hollow_crate_burst.png`, `rubble_final.png`) + `fracture_aaa_demo.mp4` exist under `/data/nocturne-scratch/w6-2b/` with 0 wgpu validation errors.
- **A3 (Docs & arch gates):**
  Update `crates/nocturne_fracture/README.md` with new modules/APIs; verify `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` both exit 0.

Return a concise summary with files, test counts, capture/video paths, and gate outputs.
