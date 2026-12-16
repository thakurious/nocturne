# W5-10b — Dynamic 24-Hour World, Forest & Interior Lighting + Hillside Village Proof

## Goal
Prove **one general-purpose, fully dynamic 24-hour lighting system** across open landscapes, dense shaded forests, and **enterable interiors** — with **zero per-house lightmap baking** and full support for any 3D camera genre (FPS, 3rd-person, open world, top-down/isometric via `set_lighting_focus`).

Per the hard two-part separation rule:
1. **Engine part (`nocturne_trace`, `nocturne_render`, `nocturne_procgen`):**
   - Terrain-height-following, focus-aware, origin-shiftable relightable 2-cascade `GiVolume` with **DDGI thin-wall visibility/distance leak guard** (packing per-probe face validity/distance into the unused `.a` channel of `gi_probes`).
   - `Renderer::set_lighting_focus(Option<Vec3>)` so top-down/isometric games (e.g. LoL/PoE) center GI probes around the ground play focus instead of the high-altitude camera eye (default `None` uses `frame.camera.pos`, zero breaking API changes).
   - Wire `ambient_irradiance` (probe GI) + `eval_local_lights` (street/hearth lamps) into `grass.wgsl` and `impostor.wgsl` so forest undergrowth sits in real canopy shade at noon and catches warm lantern pools at dusk/night.
   - Generic, data-driven procedural architecture & village primitives in `crates/nocturne_procgen/src/arch.rs` (stone masonry foundation, timber-framed walls with real enterable doorway & window openings, pitched gable roof + chimney, plank floor + hearth fireplace, hanging iron street lantern post, stone village well, cobblestone lane slabs — 100% reusable for any medieval/fantasy/modern settlement).
2. **Proof part (`tools/lab/src/terrainscene.rs`):**
   - Assemble a cozy **Lord of the Rings–inspired hillside hamlet** (3 enterable stone-and-timber cottages tucked on a rolling green hillside near the Forest/Grassland edge, stone well, winding cobble lane, glowing hearths and warm wrought-iron street lanterns) built strictly from `nocturne_procgen::arch`, with static cottages + forest tree canopy sky-occlusion proxies + warm lamps fed into `GiSource` (zero baked lightmaps!) plus real `Light::spot` (`casts_shadow: true`) & `Light::point` lamps.
   - Add 4 named camera views (`village_exterior`, `village_lane`, `cottage_interior`, `forest_canopy`) and capture a **24-hour dynamic sweep** (`06:30`, `12:00`, `17:30`, `23:00`).

## Owned Files (STRICTLY DISJOINT from W5-10 — ONLY modify these 9 files in `/data/nocturne`)
- `crates/nocturne_trace/src/probes.rs`
- `crates/nocturne_render/src/gi.rs`
- `crates/nocturne_render/src/renderer.rs`
- `crates/nocturne_render/src/shaders/ambient.wgsl`
- `crates/nocturne_render/src/shaders/grass.wgsl`
- `crates/nocturne_render/src/shaders/impostor.wgsl`
- `crates/nocturne_procgen/src/arch.rs` (new file)
- `crates/nocturne_procgen/src/lib.rs`
- `tools/lab/src/terrainscene.rs`

Do NOT touch `Cargo.toml`, `settings.rs`, `passes/{taa,clouds,gtao,post}.rs`, `shaders/{taa,clouds}.wgsl`, `crates/nocturne_render/README.md`, or `docs/WAVE5.md`. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

## Exact Specification

### 1. DDGI Thin-Wall Leak Guard & Open-World Terrain-Following GI (`probes.rs`, `gi.rs`, `renderer.rs`, `ambient.wgsl`)
- **`crates/nocturne_trace/src/probes.rs`:**
  - Keep existing `ProbeIrradiance`, `ProbeData`, `trace_probes`, `relight`, `lamp_radiance` APIs backward-compatible.
  - Add a small helper `pub fn probe_face_clearances(data: &ProbeData) -> Vec<[f32; 6]>` that computes, for each probe and each of the 6 axis directions (`+X, -X, +Y, -Y, +Z, -Z`):
    - `0.0` if `!data.info[p].valid` (probe is inside solid wall/terrain geometry — must receive zero weight!).
    - Otherwise, the cosine-weighted minimum/harmonic hit distance (clamped to `[0.15, 64.0]` m, sky rays treated as `64.0`) along directions facing that axis (`dot(dir, axis) > 0.25`), so a probe sitting 0.4 m from a cottage wall records a tight wall clearance while an open-air probe records a large clearance.
  - Add a unit test verifying an inside-solid probe gets `0.0` clearance and a probe inside a closed box records clearance <= box half-extent.
- **`crates/nocturne_render/src/gi.rs`:**
  - **Terrain-height-following BOTH cascades:** in `GiVolume::grid_for(cascade, focus)`:
    - Center Cascade 0 (`2 m` spacing → `128×16×128 m`) around `focus` snapped in steps of `RECENTRE_PROBES` (`16 m` XZ, `4 m` Y), with `origin.y = c.y - 2.5 * s` (`-5 m .. +11 m` around `focus.y`).
    - Center Cascade 1 (`8 m` spacing → `512×64×512 m`) around `focus` snapped in steps of `8 * 8 = 64 m` XZ and `16 m` Y (with `origin.y = c1.y - 2.5 * s`), instead of hardcoding `y = -16 m`! (Fallback to `self.centre` only if `focus` is non-finite.)
    - In `update()`, allow BOTH cascade 0 AND cascade 1 to re-trace when `c.traced != Some(want)` (prioritizing cascade 0 first so near lighting settles fastest!).
  - **Pack per-face clearance into `gi_probes.a`:**
    - Worker computes `clearances = nocturne_trace::probes::probe_face_clearances(d)` once per trace and sends it alongside `irradiance` on `Done`.
    - In `GiVolume::upload`, write `staging[o + 3] = f16(clearance[f])` (0.0 for invalid probes, `0.15..64.0` m for valid probes) instead of hardcoded `f16(1.0)`!
  - **Add `GiVolume::shift_origin(&mut self, delta: Vec3)`** (or allow `set_source` rebuild) so when a large-world scene shifts its floating render origin by `delta`, `shown`/`traced` grid origins translate cleanly without corrupting world alignment!
- **`crates/nocturne_render/src/renderer.rs`:**
  - Add `lighting_focus: Option<Vec3>` field (default `None`) on `Renderer`, plus public methods:
    - `pub fn set_lighting_focus(&mut self, focus: Option<Vec3>)`
    - `pub fn lighting_focus(&self) -> Option<Vec3>`
  - Pass `self.lighting_focus.unwrap_or(frame.camera.pos)` into `self.gi.update(...)` instead of `frame.camera.pos` directly!
  - Also expose `pub fn shift_gi_origin(&mut self, delta: Vec3)` forwarding to `self.gi.shift_origin(delta)`.
  - Add a unit test in `gi.rs` verifying `grid_for` tracks `focus.y = 85.0` for BOTH cascade 0 and cascade 1 (never stuck at `y = -16 m`).
- **`crates/nocturne_render/src/shaders/ambient.wgsl`:**
  - Upgrade `gi_grid(p, n, c)` to use the packed `.a` clearance & validity for **DDGI thin-wall leak suppression**:
    - Bias the sample point gently along `n * (0.25 * o.w)` and evaluate the **2×2×2 enclosing probe cell** (8 corners of `floor(g)`):
      - For each corner `(dx, dy, dz)` in `{0, 1}^3`:
        - Compute trilinear weight `tri_w`.
        - Compute vector `to_probe = probe_world - p`, distance `dist = length(to_probe)`.
        - Smooth backface weight: `back_w = pow(clamp((dot(to_probe / max(dist, 1e-4), n) + 1.0) * 0.5, 0.0, 1.0), 1.6) + 0.05`.
        - Sample the 3 axis-aligned faces (`fx, fy, fz`) with `textureLoad` at the integer texel `(face * 64 + ix, c * 8 + iy, iz)` — reading BOTH `rgb` irradiance AND `a` clearance!
        - If `min_clearance <= 0.001` (invalid probe inside solid wall), set `vis_w = 0.0`!
        - Otherwise, **thin-wall visibility check**: compare `dist` against `probe_clear` along the direction toward `p` (`let crush = smoothstep(probe_clear * 0.85, probe_clear * 1.45 + 0.35, dist); let vis_w = 1.0 - 0.92 * crush;`). When a bright exterior probe sits on the other side of a 0.35 m cottage wall, its clearance toward the wall is ~0.3–0.8 m while `dist` to the interior point is ~1.5–2.2 m → its weight drops sharply, stopping noon sunlight from leaking through cottage walls!
      - Normalize by `w_sum` (falling back smoothly to a single bilinear sample if `w_sum < 1e-4`).
    - Keep total cost super fast: `textureLoad` on a tiny 3D texture in L1 cache is very cheap on Intel Arc!

### 2. Wire Probe GI & Local Lights into Grass & Impostors (`grass.wgsl`, `impostor.wgsl`)
- **`crates/nocturne_render/src/shaders/grass.wgsl`:**
  - `#include "surface.wgsl"`, `#include "pbr.wgsl"`, `#include "ambient.wgsl"`, `#include "local_lights.wgsl"`.
  - In `fs_main`:
    - Set `LIGHT_FRAG = in.pos;` and `LIGHT_WORLD = vec4f(in.world, 1.0);`!
    - Replace `grass_ambient_irradiance(n_amb)` with **`ambient_irradiance(n_amb)`** (so grass under dense forest canopies or beside cottage eaves gets real probe sky-occlusion & warm interior/lantern bounce!).
    - Evaluate local lights on grass blades (skip when `light_buf.count == 0u` for zero cost in light-free scenes!):
      ```wgsl
      var local = vec3f(0.0);
      if (light_buf.count > 0u) {
          let gs = make_surface(albedo, 0.72, 0.0, ao, n, max(dot(n, v), 1e-3));
          local = eval_local_lights(in.world, n, v, gs) * (0.55 + 0.45 * t);
      }
      ```
    - Add `+ local` to `color` before exposure!
- **`crates/nocturne_render/src/shaders/impostor.wgsl`:**
  - `#include "local_lights.wgsl"`.
  - In `fs_main`, set `LIGHT_FRAG = in.pos;` and `LIGHT_WORLD = vec4f(in.world, 1.0);` BEFORE calling `ambient_irradiance(...)`, and add `eval_local_lights` (guarded by `if (light_buf.count > 0u)`) so tree impostors around the village glow softly from warm night lanterns and receive accurate canopy shade!

### 3. Generic Procedural Architecture Kit (`crates/nocturne_procgen/src/arch.rs` + `lib.rs`)
Create `crates/nocturne_procgen/src/arch.rs` (`pub mod arch;` in `lib.rs`) with 100% generic, reusable, data-driven architectural building blocks (built using `nocturne_core::MeshData` / `meshkit::Mb` with proper outward normals, tangents, UVs, and vertex colors):
- **`CottageSpec`** (data-driven dimensions: `width_m`, `depth_m`, `wall_height_m`, `roof_pitch_m`, `wall_thickness_m` (`>= 0.35 m` thick walls!), `door_width_m`, `door_height_m`, `window_count`, `seed`):
  - **`build_cottage(spec: &CottageSpec) -> CottageMeshes`**: produces cleanly separated sub-meshes by material role:
    - `stone`: grounded stone plinth/foundation extending `1.0 m` below `y = 0` (so cottages sit naturally on sloping hillsides with zero floating corners!), corner quoins, stone chimney stack, and interior hearth fireplace surround.
    - `plaster`: thick, watertight double-sided/box-extruded exterior & interior walls (`wall_thickness_m` thick) with real punched **enterable front doorway opening** (arch/lintel + threshold step) and **real window openings** (2 side windows + 1 rear/front window) so sunlight and moonlight stream genuinely through windows & doorway into the room!
    - `timber`: exposed dark oak corner posts, horizontal tie-beams, roof eaves rafters, door frame, window frames + cross mullions, interior wooden plank floor, and interior ceiling beams.
    - `roof`: pitched gable roof (thick double-sided slab with generous `0.45 m` overhanging eaves and ridge beam so ZERO sky leaks through the roof seam!).
    - `hearth_ember`: warm glowing ember bed mesh inside the fireplace (`emissive` material!).
    - `lantern_glass`: warm glowing window/porch lantern glass mesh + porch bracket.
    - Also returns `hearth_local_pos: Vec3` and `porch_lantern_local_pos: Vec3` and `interior_center_local: Vec3` so any game can place lights and cameras data-driven without hardcoding coordinates!
- **`build_lantern_post(height_m: f32) -> (MeshData /* iron_wood */, MeshData /* lantern_glass */, Vec3 /* light_offset */)`**: charming wrought-iron / timber post with curved arm, hanging lantern cage, and glowing glass core.
- **`build_stone_well(radius_m: f32) -> (MeshData /* stone */, MeshData /* timber_roof */)`**: circular stone village well with timber A-frame roof and crossbar.
- **`build_cobble_strip(points: &[[f32; 3]], half_width: f32) -> MeshData`**: conforms a gentle cobblestone village lane strip along world/local 3D waypoints slightly above terrain (`+0.04 m`).
- Add unit tests in `arch.rs` checking every mesh is `is_consistent()`, has finite unit normals, non-empty triangles, and valid doorway/interior clearance.

### 4. Cozy LotR-Inspired Hillside Village Proof (`tools/lab/src/terrainscene.rs`)
Build a small, picturesque hillside hamlet on the 5×5 km test ground using ONLY engine APIs (`nocturne_procgen::arch`, `GiSource`, `Light::spot`/`Light::point`, procedural tileable stone/plaster/timber/slate/cobble PBR materials):
- **Placement:** pick a scenic gentle rolling green slope near the **Grassland / Forest transition** (e.g. around `(-1180.0, 260.0)` or find the exact gentle slope on the test ground where Forest/Grassland meet — verify height & slope at runtime from `WorldTerrain::sample_height` so cottages sit naturally on the hillside with zero clipping/floating, and exclude trees/rocks within a `~28 m` hamlet clearing radius when emitting foliage in `terrainscene.rs` so no tree trunk pokes through a cottage roof!).
- **Hamlet layout (3 enterable cottages + well + cobble lane + 5 warm street lanterns):**
  - Cottage A (Hero enterable cottage, facing the lane & valley, with open doorway, 2 glowing interior hearth lights — 1 warm hearth `Light::point` + 1 shadow-casting `Light::spot` angled across the room/doorway — plus porch lantern!).
  - Cottage B & C tucked at varied yaws/elevations along the curving hillside cobble lane, with stone village well in the small central green and 5 warm hanging street lanterns lining the lane (`Light::point` + nearest 2–3 `Light::spot { casts_shadow: true }` downward warm pools!).
- **Dynamic 24-Hour GI (`GiSource`) — ZERO per-house lightmap baking:**
  - Build a `GiSource` containing:
    1. A local terrain surface mesh around the village + forest review area (so ground bounce light works accurately!).
    2. All village cottage meshes (`stone`, `plaster`, `timber`, `roof`) + well meshes with accurate linear albedos!
    3. **Forest canopy sky-occlusion proxies** around the `forest_floor` / `forest_canopy` trees (simple low-poly canopy umbrella hemispheres placed at each nearby forest tree crown position/radius in `GiSource` ONLY — not rendered, just traced by GI probes so the forest floor underneath gets authentic deep dappled canopy sky-occlusion at noon!).
    4. All village hearth & street lamps as `ProbeLamp`s (modulated or scaled properly: warm interior hearths glow all day/night; exterior street lanterns glow brightly at dusk/night and gently at dawn, off at bright noon — wait: `GiSource::lamps` are steady in `ProbeData`, so keep hearths & lantern `ProbeLamp` intensity warm and physically scaled so they shine naturally at dusk/night while being naturally overpowered by 100 klx sunlight at noon!).
  - Call `renderer.set_gi_source(Some(gi_source))` on scene init and rebuild/shift cleanly on origin snaps!
  - In `capture()`, wait cleanly for `renderer.gi_pending()` to settle (bounded loop with `renderer.render_to_rgba8` or `gi.update` ticks, max ~40 iterations / ~3 s) before saving the PNG so captures ALWAYS show fully settled multi-bounce GI!
- **4 New Named Views in `terrainscene::VIEWS`:**
  - `village_exterior`: sweeping 3/4 view across the hillside green, cobble lane, stone well, and all 3 timber-and-stone cottages with mountains/forest behind.
  - `village_lane`: eye-level stroll down the winding cobble lane past hanging street lanterns and cottage windows.
  - `cottage_interior`: standing INSIDE Cottage A looking past the warm glowing stone hearth, timber beams, and open doorway/window out to the sunlit or moonlit hillside! (THE ultimate test of dynamic 24h interior lighting + DDGI thin-wall leak guard!)
  - `forest_canopy`: standing deep beneath the oak/beech forest canopy looking across the shaded fern/grass floor toward a sunlit clearing edge.

## Acceptance Criteria
1. **A1 (Tests + docs):**
   - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_trace -p nocturne_procgen -p nocturne_render -p nocturne_lab` — 100% pass, **0 warnings** in modified crates.
   - `nice -n 10 python3 tools/check_docs.py` — exit 0.
2. **A2 (24-Hour Dynamic Lighting Captures — 0 wgpu errors):**
   Capture `village_exterior,village_lane,cottage_interior,forest_canopy` at `1280x800` High (`--converge 10`) across **all 4 times of day**:
   - **06:30 Dawn** → `/data/nocturne-scratch/w5-10b/t0630/`
   - **12:00 Noon** → `/data/nocturne-scratch/w5-10b/t1200/`
   - **17:30 Dusk** → `/data/nocturne-scratch/w5-10b/t1730/`
   - **23:00 Night** → `/data/nocturne-scratch/w5-10b/t2300/`
   Confirm **0 wgpu validation errors** across all 16 captures.
   Also print mean image luminance of `cottage_interior` vs `village_exterior` at `12:00` and `23:00` (proving interior is shaded vs bright noon exterior — no wall sun-leak — and warmly lit by hearth/lanterns at 23:00 night!).
3. **A3 (Perf sanity check):**
   - Run 4 s pipelined terrain bench (`--scene terrain --bench --pipelined --size 1920x1200 --preset high --drs off --seconds 4`) and report `avg_fps`, `p99_ms`, `grass` ms, `forward` ms, `shadows` ms, `peak_upload_ms`.
