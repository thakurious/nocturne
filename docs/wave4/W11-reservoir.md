# W11: a body of water in the game level

Read `AGENTS.md`, `docs/WAVE4.md`, `docs/wave4/W1-water.md` (what the water pass does) first.
`R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Goal

The renderer can draw water (`RenderFrame::water`, `WaterBody::pond`), but the game level has none. Add one
man-made reservoir to the procedural level: an open concrete basin filled with water, standing in the compound.

## Read before writing code

`crates/kiln_procgen/src/level/` (how the level is laid out: `world.rs`, `builder.rs`, the site and placement
helpers, how statics get colliders and how free ground is found), `crates/kiln_procgen/src/types.rs`
(`LevelDesc`, `StaticProp`), `crates/kiln_procgen/src/level/check.rs` (`level_hash` and the level checks),
`crates/kestrel/src/game.rs` (where the `RenderFrame` is built; `water: &[]` today),
`crates/kiln_render/src/types.rs` (`WaterBody`), `crates/kestrel/src/modes/capture.rs` and the named views.

## Files

You own: `crates/kiln_procgen/src/level/reservoir.rs` (new).
Shared files you may add lines to, each marked `// W4-W11`: `crates/kiln_procgen/src/level/mod.rs`,
`world.rs` and `builder.rs` (to call your module), `crates/kiln_procgen/src/types.rs` (one new struct and one
new field with a default), `crates/kiln_procgen/src/level/check.rs` (include the new field in the hash and
checks), `crates/kestrel/src/game.rs` (only: keep the water bodies and pass them in the `RenderFrame`),
the file that lists named capture views (one new view). In these files you may also change an existing line
when it constructs `LevelDesc` and needs the new field. Do NOT edit `crates/kestrel/src/scene.rs` (another agent
owns it now), `kestrel_sim`, `kestrel_proto`, `kiln_render`.

## What to build

1. `LevelDesc` gains `pub water: Vec<WaterVolume>` where
   `pub struct WaterVolume { pub center: Vec3, pub half_extent: Vec2, pub level: f32, pub depth: f32 }`
   (`center.y` is unused; `level` is the world height of the still surface; `depth` the water depth in metres).
2. `reservoir.rs` places ONE reservoir: inner size 22 x 12 m, concrete walls 0.4 m thick rising 1.3 m above the
   surrounding ground, a floor slab, water surface 0.35 m below the top of the walls (depth 0.95 m). Build the
   walls and floor from the existing box and concrete pieces and materials the level already uses for bunkers or
   barriers (find them; do not add materials). Add a 1.2 m wide concrete apron around it and one access ladder
   or step block on a long side (decorative).
   - Placement: inside the compound, on ground that is flat within 0.15 m over the footprint, at least 6 m from
     every other static prop's collider, off the roads and the paved pad, at least 25 m from the player spawn and
     not across any patrol point or enemy spawn (keep 5 m). Search candidate positions deterministically from
     the level seed; if no position qualifies, place nothing and leave `water` empty (and say so).
   - Every wall gets a collider like other statics, so the player, machines and bullets treat it as solid, and
     the navigation grid routes around it by itself.
   - Add a point of interest named `reservoir`.
3. `kestrel`: turn each `WaterVolume` into `WaterBody::pond(level, center.xz, half_extent, depth)` with
   `wave_scale` 0.06 and pass them in the `RenderFrame`. Add a capture view `reservoir`: eye 1.7 m above ground,
   9 m from a corner of the basin, looking across the water.
4. The level stays deterministic: the same seed gives the same reservoir. The level hash changes once (new
   content): update any test that pins the old hash value, and list each such change.

## Acceptance

Tests (`nice -n 10 cargo test --release -p kiln_procgen`, `-p kestrel`, `-p kestrel_sim`, `-p kestrel_enemies`):
B1. For the default seed and 5 other seeds: where a reservoir is placed, every placement rule of step 2 holds
    (assert each one), the four walls and the floor exist with colliders, and `water` has exactly one entry whose
    surface is 0.35 m below the wall tops; the two level generations with the same seed are identical.
B2. The water volume lies entirely inside the inner faces of the walls (no water outside the basin).
B3. Navigation: a path exists from the player spawn to a point 2 m outside each long side of the reservoir, and
    no walkable navigation cell lies inside the basin.
B4. All existing tests of those four crates pass (after updating pinned hash values as allowed).
B5. `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` exits 0 with
    `"failures":[]`.

GPU checks (under the GPU lock):
B6. `--selftest` exits 0; `--capture reservoir` works.
B7. Bench `flock R/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --bench --seconds 4`, three
    times: report mean GPU time and the `water` pass time. Report the same from before your change (run it
    first). The frame may gain at most the water pass's own cost when the reservoir is in view.
Pictures at 1600x1000 into `R/captures/w4-W11/`: `reservoir` at `--time-of-day` 8, 13, 17.5 and 23; `aerial` and
`overlook` at 13; one view from the top of a wall looking down into the water at 13.

You probably cannot view images: say so once, never describe how a picture looks.

## Out of scope

Swimming, buoyancy, splashes, sound, wet surfaces, a natural pond or terrain changes, more than one water body.
