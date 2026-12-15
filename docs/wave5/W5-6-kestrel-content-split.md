# W5-6: Separate `kestrel_content` Out of `nocturne_procgen` (Enforcing Hard Two-Part Separation)

Read `AGENTS.md` (NOTE rule #1: hard two-part engine vs. game separation!) and `docs/WAVE5.md` first.
Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agents W5-4 and W5-5 are running concurrently on disjoint files — do NOT touch files outside your ownership!).

## Goal

Enforce the owner's hard two-part separation rule on `nocturne_procgen`:
- Currently `engine/crates/nocturne_procgen/` mixes **generic engine tools** (`noise`, `terrain`, `scatter`, `meshkit` builder/primitives/AO, `texgen` graph kit, generic `types`) with **Kestrel Range game content** (`level/` Kestrel site plan, `texgen/recipes.rs` 31 Kestrel materials, `meshkit/kit/` Kestrel bunkers/weapons/Wasp/Tick/Sentry machines)!
- Move ALL Kestrel-specific content (`level/`, `texgen/recipes.rs`, `meshkit/kit/`, Kestrel level tests & preview example) into `games/kestrel/crates/kestrel_content/`.
- Leave `engine/crates/nocturne_procgen/` **100% game-agnostic** — zero mentions of Kestrel Range, bunkers, firing ranges, Wasp/Tick/Sentry, or game-specific level layouts, and ZERO `kestrel*` dependencies in ANY engine crate or `engine/samples`!

## Read before writing code

- `engine/crates/nocturne_procgen/src/lib.rs`, `types.rs`, `texgen/mod.rs`, `meshkit/mod.rs`, `level/mod.rs`
- `engine/samples/src/gen_level.rs` and `engine/samples/tests/samples.rs`
- `engine/crates/nocturne_trace/examples/level_probes.rs`
- `docs/ENGINE_GUIDE.md` (around the `nocturne_procgen` chapter!)

## Files you own

- `games/kestrel/crates/kestrel_content/README.md` (NEW), `games/kestrel/crates/kestrel_content/src/*`, `games/kestrel/crates/kestrel_content/tests/*` (`kestrel_content/Cargo.toml` and all consumer `Cargo.toml`s are ALREADY wired!)
- `engine/crates/nocturne_procgen/*` (`src/`, `tests/`, `examples/`, `README.md`) — do NOT edit `Cargo.toml`!
- `games/kestrel/crates/kestrel_sim/src/*` and `games/kestrel/crates/kestrel_sim/tests/*` (update imports to `kestrel_content`)
- `games/kestrel/crates/kestrel_enemies/src/*`, `tests/*`, `examples/*` (update imports to `kestrel_content`)
- `games/kestrel/crates/kestrel/src/{game,scene,script,prop_models}.rs` and `games/kestrel/crates/kestrel/src/modes/{mod,headless,capture}.rs` (update imports to `kestrel_content` — **do NOT touch `kestrel/src/app.rs` or `kestrel/src/input.rs`**, owned by W5-4!)
- `tools/lab/src/{levelscene,testscene}.rs` and `tools/lab/src/modes/bcreport.rs` (update imports to `kestrel_content` — **do NOT touch `tools/lab/src/modes/{bench,capture}.rs`**, owned by W5-5!)
- `engine/samples/src/gen_level.rs`, `engine/samples/tests/samples.rs`, `engine/crates/nocturne_trace/examples/level_probes.rs` (update to use generic `nocturne_procgen` tools with ZERO `kestrel_content` dependency!)
- `docs/ENGINE_GUIDE.md` (update `nocturne_procgen` chapter & sourced code block to match the cleaned `nocturne_procgen` + `gen_level.rs` so `tools/check_docs.py` passes!).
- Do NOT edit ANY `Cargo.toml`, `nocturne_platform`, `nocturne_app`, `nocturne_render`, or run `git commit/reset/checkout/stash`.

## What to build

1. **Move Kestrel content into `games/kestrel/crates/kestrel_content/`**:
   - Move `level/` (`builder.rs`, `check.rs`, `mod.rs`, `nature.rs`, `reservoir.rs`, `world.rs`) -> `kestrel_content/src/level/`.
   - Move `texgen/recipes.rs` (and `MaterialKind` + `generate_material` + `generate_all_materials` + Kestrel material recipe tests from `texgen/tests.rs`) -> `kestrel_content/src/materials.rs` (or `texgen/recipes.rs`), keeping the generic procedural texture graph primitives (`texgen/kit.rs`, `PbrOutput`, `TextureSize`, etc.) in `nocturne_procgen::texgen`!
   - Move `meshkit/kit/` (`arch.rs`, `equip.rs`, `greeble.rs`, `machines.rs`, `mod.rs`, `nature.rs`, `site.rs`, `toybox.rs`, `weapons.rs`) -> `kestrel_content/src/kit/`, keeping the generic mesh builder, primitives, part-assembly, and vertex AO (`meshkit/{core,prims,part,ao}.rs`) in `nocturne_procgen::meshkit`!
   - Move `engine/crates/nocturne_procgen/tests/level.rs` -> `games/kestrel/crates/kestrel_content/tests/level.rs`!
   - Note on `nocturne_procgen::types`: keep generic scene/level data structures (`LevelGenParams`, `NamedMesh`, `MaterialDef`, `StaticProp`, `ScatterBatch`, `PropKind`/`PropShape`/`PropDef`/`DynamicSpawn`, `LightDef`, `EnemyKind`/`EnemySpawn`, `PartDef`, `PartLibrary`, `LevelDesc`, `WaterVolume`) in `nocturne_procgen::types` for now (or move Kestrel-specific `PropKind`/`EnemyKind` later in Batch 3 when `nocturne_world` replaces `LevelDesc`) so `kestrel_sim`/`kestrel_enemies`/`kestrel_present` don't break! `kestrel_content` re-exports `pub use nocturne_procgen::types::*;` plus `pub use level::generate_level;`.
   - **CRITICAL:** `kestrel_content::generate_level(&params)` MUST produce the **exact same level layout, counts, and deterministic `level_hash`** as before, so `kestrel --headless-sim --ticks 3600 --bot` produces `"failures":[]` with identical simulation behaviour!
2. **Clean `engine/crates/nocturne_procgen/`**:
   - Remove `level/`, `meshkit/kit/`, and Kestrel's `texgen/recipes.rs` from `nocturne_procgen`.
   - Remove or update `examples/level_preview.rs` (move it to `kestrel_content/examples/level_preview.rs` or keep generic `procgen_preview.rs` using `nocturne_procgen` primitives only — note `examples/level_preview.rs` is Kestrel's level preview, so moving it to `kestrel_content/examples/` is super clean!).
   - Update `engine/crates/nocturne_procgen/README.md` to document only the generic procedural engine tools (`noise`, `terrain`, `scatter`, `meshkit`, `texgen`, `types`).
3. **Update engine samples & trace example to be 100% Kestrel-free**:
   - `engine/samples/src/gen_level.rs`: prove deterministic procedural terrain + procedural meshkit primitives + Poisson scatter + procedural PBR textures using ONLY `nocturne_procgen` (zero `kestrel*` dependency!). Update `engine/samples/tests/samples.rs` and `docs/ENGINE_GUIDE.md`'s `nocturne_procgen` chapter + `Source: engine/samples/src/gen_level.rs` block so `check_docs.py` passes!
   - `engine/crates/nocturne_trace/examples/level_probes.rs`: build a small generic procedural terrain + box structures scene using `nocturne_procgen::{terrain, meshkit}` (zero `kestrel*` dependency!).
4. **Update Kestrel & Lab imports**:
   - Update `kestrel_sim`, `kestrel_enemies`, `kestrel` (only your owned files!), and `tools/lab/src/{levelscene,testscene,modes/bcreport}.rs` to call `kestrel_content::generate_level`, `kestrel_content::kit`, `kestrel_content::materials` (or `texgen`).
   - Add `games/kestrel/crates/kestrel_content/README.md` with a checked "Public types and functions" table.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_procgen` passes with 0 failures (generic noise, terrain, scatter, meshkit prims, texgen kit tests).
A2. `nice -n 10 cargo test --release -p kestrel_content` passes with 0 failures (including moved `tests/level.rs` and material recipe tests!).
A3. `nice -n 10 cargo test --release -p kestrel_sim -p kestrel_enemies -p nocturne_samples` passes with 0 failures.
A4. `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` exits 0 with `"failures":[]` (if sibling W5-4/W5-5 are mid-editing, wait a few seconds and retry without touching their files!).
A5. Verify ZERO mentions of `Kestrel Range` or `kestrel_content` remain in `engine/crates/nocturne_procgen/src/` or `engine/samples/src/gen_level.rs`, and `engine/crates/nocturne_procgen/Cargo.toml` + `engine/samples/Cargo.toml` have ZERO `kestrel*` dependencies.
A6. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).

## Finishing

Do NOT run `git commit` or `git push`. Report exact files moved/created/modified, test counts, headless sim output, and A1–A6 results.
