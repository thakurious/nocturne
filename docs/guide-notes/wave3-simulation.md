# Wave 3 simulation (`crates/kestrel_sim`): guide notes (agent S1)

Scope: the whole game simulation: player movement, weapons, props and breakage, explosions, Grav Gauntlet,
Fabricator, sandbox commands, `EnemyHost`, save/load, the scripted bot and the headless soak. About 5,200 lines of
Rust (src) plus about 1,400 lines and 63 tests (3 more are `#[ignore]`d soak/census tools).

**Short version.** Of the nine Blueprint Bin guides I opened, one (Celeste "forgiving inputs") gave me test cases and
exact tick windows I used directly; four more (Rapier controller, Fyrox save, HollowCore seeded replay, Box2D
determinism) mostly confirmed things I would have done anyway and added one or two small checks each; four
(Cinemachine shake, ability system, plate armour, reversible state) gave me essentially nothing for this crate. The
two research briefs written for this project (`physics-movement.md`, `gameplay-ai-feel-level.md`) were the real
source of almost every number and mechanism: they are the reason movement, weapons, explosions and the grab spring
exist in the form they do. No guide covers weapon feel, explosion/destruction design, the Gauntlet's hold, FPS
air control, or sandbox tooling: that is most of this crate (list at the end).

I opened INDEX.md and the guides in `controls-feel`, `camera`, `save-replay`, `physics` (determinism only) and the two
`gameplay-systems` guides that sounded related before designing; I did not open the rest of `gameplay-systems`
(dialogue, inventory, wanted level, pet controls, energy turns) or `physics/rigid-body-solver`, `mesh-fracture`,
`xpbd-soft-bodies-cloth` (the physics agent already used the solver guide, and destruction here is pre-modelled debris,
not runtime fracture).

## Blueprint Bin guides

## game-feel--noelfb-celeste (/data/blueprintbin/library/guides/controls-feel/game-feel/game-feel--noelfb-celeste.md)
- Used for: jump forgiveness in `crates/kestrel_sim/src/player.rs` (timers `coyote`, `jump_buf`, `jumped`; the
  jump block in `step_player`) and the movement tests in `tests/movement.rs`
  (`coyote_time_allows_late_jump_but_not_too_late`, `jump_buffer_fires_on_landing`,
  `jump_apex_air_time_and_variable_height`).
- Adopted: (1) track "last supported" and "last pressed" as independent timestamps, never as one combined flag, so a
  jump press a few ticks before landing and a press a few ticks after leaving a ledge both work and small timing errors
  do not have to coincide; (2) one-slot buffer, consumed on use; (3) clear support on an actual jump (the guide's
  "double jump after walking off a ledge means stale support": my `jumped` flag); (4) release clamp to end a jump
  early (I used gravity x2.5 on release from the research brief instead of a velocity clamp, same effect); (5) its
  validation plan became tests: press inside the window must launch once, press outside must not, held apex higher than
  released apex. Windows: the guide's 6 ticks (0.10 s) for coyote, 7 ticks (0.12 s) for the buffer from the brief.
- Not used / wrong / missing: everything 2D: rectangle sweeps, one-way platforms, red-dash nudge, the upward corner
  correction (finite left/right probes when a rising jump clips a ledge). Corner correction would help a 3D capsule
  clipping a ceiling lip, I did not build it. The guide states its numbers are "target choices, not upstream claims",
  fair, but it means there is no tuning for a 3D shooter in it.
- Helpfulness: 3. It was the only guide that handed me concrete acceptance cases for the jump tests, and the
  independent-timestamps framing is the right data layout. A reader who knows coyote time and input buffering gets
  the same design from memory; the value is the test list and the stale-support warning.
- Counterfactual: I would have written coyote + buffer from memory with one combined "can jump" check and probably
  hit the stale-support double jump once.

## character-controller--dimforge-rapier (.../controls-feel/character-controller/character-controller--dimforge-rapier.md)
- Used for: configuring and driving `kiln_physics::CharacterController` from `player.rs` (`step_player`: the
  `move_and_slide` call, the ground-snap interplay, `LAYER_HELD` / `LAYER_DEBRIS` filter so a held crate or small
  debris never blocks the capsule, `can_stand` for un-crouch).
- Adopted: the guide's step order (overlap correction, then slides, then step probes, then "if initially grounded and
  A.u <= 0 a downward snap can run even when currently grounded"). That last sentence is why I keep `vel.y` at or
  below zero while grounded: a positive desired Y disables the snap and the player pops off slopes. Also its
  "points to log" advice for stair refusal (I printed the step test numbers).
- Not used / wrong / missing: the controller itself was already written from this guide by the physics agent, so I
  consumed its result, not the mechanism. The guide has nothing on crouch, slide, view bob or eye smoothing, which is
  most of what "feel" needed from my side.
- Helpfulness: 2. It explained why snapping behaved as it did once I knew to look for it; I did not need it to build
  anything.
- Counterfactual: no difference, the controller was a given.

## camera-shake--unity-technologies-com-unity-cinemachine (.../camera/camera-shake/camera-shake--unity-technologies-com-unity-cinemachine.md)
- Used for: only the layering rule behind my recoil channels in `weapons.rs` / `player.rs`: the shake is applied as a
  correction on top of the camera and is never fed back into the state that drives it ("start the next frame from its
  independently evaluated camera state"). My `punch` (recoil, hit flinch, landing) is added to the aim only when the
  view is built, `player.yaw/pitch` stay the player's own aim.
- Not used: emitters, channels, distance falloff, propagation speed, slerp-weighted rotation deltas. Trauma shake is
  presentation (S4/S5), not simulation.
- Helpfulness: 1. The one useful sentence is a general rule most camera code already follows.
- Counterfactual: identical.

## save-load-serialization--fyroxengine-fyrox (.../save-replay/save-load-serialization/save-load-serialization--fyroxengine-fyrox.md)
- Used for: `crates/kestrel_sim/src/save.rs` (`World::save`, `World::load`).
- Adopted: magic + version header; decode the whole buffer into staging values and only then touch the live world
  ("on failure keep the live scene"); reject unsupported versions and trailing bytes; bound counts against the
  buffer; refer to entities by stable ids, never handles. Tests `load_rejects_garbage_and_leaves_the_world_alone`
  and `save_load_round_trip` (save(load(save)) is byte-identical).
- Not used: the named-node visitor tree and the text codec. For a dozen plain structs a flat little-endian layout is
  smaller and simpler; the guide's cost analysis (500k sibling-name compares for 1000 entities) is a good argument
  for not building a generic tree here.
- Helpfulness: 2. A good checklist for load-failure behaviour; I already knew that pattern but did not have "reject
  trailing bytes" on my list until I read it.
- Counterfactual: a similar flat format; probably without the trailing-byte check and without the all-or-nothing
  staging until a corrupt save corrupted a world.

## seeded-scenario-replay--kevintngo-hollowcore (.../save-replay/seeded-scenario-replay/seeded-scenario-replay--kevintngo-hollowcore.md)
- Used for: the shape of the determinism tests in `tests/world.rs` (`two_worlds_same_seed_same_inputs_are_identical_
  after_600_ticks`, `determinism_holds_on_the_real_level_too`): record seed, tick length and a per-tick input
  (edges kept distinct from held), replay on a fresh world, compare logical state only.
- Adopted: "serialize logical state by stable entity ID, excluding render handles and wall-clock timestamps";
  keep one-frame edges separate from held axes (`PlayerInput::pressed` vs `held`, which the contract already had).
- Not used: the manual-step debug hook. A second consequence I took from it myself: since replay needs the RNG to
  be restorable, the sim re-derives its RNG from `(seed, tick)` every tick, so a save carries no RNG state at all.
- Helpfulness: 2. Four sentences; correct and I applied them, but I would have recorded inputs and replayed them
  anyway.
- Counterfactual: same test, minus a moment of doubt about whether to put RNG state into the save.

## deterministic-physics--erincatto-box2d (.../physics/deterministic-physics/deterministic-physics--erincatto-box2d.md)
- Used for: the principle only. In the sim that means: iterate entities in slab order (`Ents` is a `Vec`, the
  id map is lookup-only), sort the contact events by impulse with a stable sort before the token bucket, derive
  per-tick randomness from the tick, never read wall time (only `tick_ms` statistics do).
- Not used: bitset merging, custom trigonometry. Both are for multi-threaded cross-platform lockstep, which this game
  is not; the physics crate already iterates in index order.
- Helpfulness: 1. Relevant for the physics crate; for the sim it is "do not iterate a HashMap".
- Counterfactual: identical.

## gameplay-ability-system--no78vino-gameplay-ability-system-for-unity (.../gameplay-systems/gameplay-ability-system/...)
- Used for: one line. "Expose base, current, and cooldown remaining and duration separately." I show the Gauntlet's
  shockwave cooldown as `WeaponPhase::Charging(progress)` in `weapons.rs::weapon_view`.
- Not used: the attribute/aggregator/tag/effect machinery. A 100 health + 50 shield pool with one regeneration rule
  and a handful of damage sources does not justify modifier lists; the guide is about RPG-scale stat stacking.
- Helpfulness: 1. Well written, wrong scale for this game.
- Counterfactual: identical.

## plate-armor-penetration--kevin-liu-01-claude-of-tanks (.../gameplay-systems/plate-armor-penetration/...)
- Used for: nothing in this crate. I read it because machine armour zones (front plate x0.4, weak spots x2) sounded
  related. In the contract the zone lives in `kestrel_enemies` (`EnemyRayHit::weak_spot`); the sim only multiplies by
  2.0. The segment-versus-plate incidence angle would be the right basis for ricochets on Sentry plates if S2 wants
  them; the penetration formula itself is not supplied by the guide.
- Helpfulness: 0 for this wave.
- Counterfactual: identical.

## reversible-game-state--cocosgt-dsh-game-tidemark (.../save-replay/reversible-game-state/...)
- Used for: nothing. It describes a one-slot undo record for a turn-based board. The research brief asks for a
  64-step Fabricator undo; I did NOT build undo (not in my brief), so this guide stays unread in practice. If undo
  is added later, its "sparse before-image keyed by stable id, absent differs from zero" is the right data layout.
- Helpfulness: 0 for now.

## External references

## docs/references/physics-movement.md (research brief for this project)
- Used for: nearly everything numeric in `player.rs`: Source/Quake friction (5.0, stop speed 1.9) and accelerate
  (8.0 ground; 12 with a 1.6 m/s wish cap in the air, soft cap 11 m/s), half-step gravity so jump height does not
  depend on tick length (test `jump_height_is_tick_rate_independent`: apex 1.131 m at 1x and 0.5x), asymmetric
  gravity 13.75 up / 19.25 down, apex hang x0.5 and jump-cut x2.5, jump 5.5 m/s, coyote 0.10 / buffer 0.12, stair eye
  smoothing 3 m/s with 0.35 m cap, landing dip 0.012 x speed capped at 0.10 m, slide (entry >= 5.5, boost +1.5,
  cap 9.0, friction 1.0, end < 3.0, steering 15 deg/s, cooldown 0.4 s, slope term g along the plane), fall damage
  curve (3/5/15 m), capsule 0.35 / 1.8 m / 1.1 m crouched, eye 1.62 / 0.95. Section 3.4.2 (HL2 physcannon) shaped
  `tools.rs`: hold point scaled by size and clipped by a wall ray, mass limit, contact factor that slows the
  spring when the body is blocked, drop rules (error for too long, standing on it, too far), throw speed
  `clamp(18 sqrt(20/m), 6, 25)`, collision stays on, player capsule ignores the held body. Section 3.5.1 gave the
  explosion model in `explosion.rs`: visibility by ray fraction, falloff from the closest surface point, 0.3 up bias,
  70/30 torque point blend, omega clamp 25 rad/s, chain with delays and a per-tick detonation budget.
- Adopted but changed: friction 5 and accel 8 (the brief says 10; 8 gives 0.18 s to 99% instead of 0.1 s, which
  reads heavier); slide friction 1.0 gives 1.1 s and 5.9 m on the flat (brief: about 1 s). The held body is driven
  with an implicit (unconditionally stable) damped spring on velocity instead of a solver constraint, because
  kiln_physics has no joints.
- Not used / wrong / missing: mantle, wall run, view bob (presentation). The brief's own tests ("ground speed
  reaches 99 percent in <= 0.12 s at accel 10") were adapted to my constants. Its note that the air speed cap was
  "unverified" is honest: I tuned 1.6 m/s by feel-from-numbers (strafing gains at most ~0.9 m/s per second of ideal
  turning before the soft cap), nobody can confirm that feels right without playing it.
- Helpfulness: 5. Without it I would have written a plausible FPS controller from memory, but not the grab spring
  rules, the explosion visibility/falloff model or the debris budgets, and I would have had no checklist of unit
  tests. It is also candid about what was not verified, which saved me from treating guesses as facts.
- Counterfactual: Quake-style movement from memory (same friction/accelerate), no coyote/buffer windows with exact
  values, a rougher gauntlet (direct velocity set without speed cap or contact factor), linear explosion falloff
  without line of sight.

## docs/references/gameplay-ai-feel-level.md (research brief for this project)
- Used for: `weapons.rs` entirely: fire cadence with a carried remainder (test: 100 shots in 10 s at 600 RPM), camera
  ray with muzzle-origin tracer clipped at blockers, three separate recoil channels (view punch that recovers,
  spread bloom, heat) with the per-shot pattern generator `pitch_i` decaying over 14 shots and `yaw_i = Y sin(0.9 i)
  min(1, i/6)` with +/-15 % jitter and a 12 degree cap, first shot exact, reset after 0.25 s idle, fixed
  10-pellet rosette with random rotation (centre + 3 + 6), damage falloff tables, near-miss forgiveness on machines,
  grenade 22 m/s with 2.2 s fuse and 120 -> 20 damage over 5 m, shockwave cone/range/cooldown, prop mass table
  (hollow crates), chain-limit and debris budgets, the player tuning sheet (shield 4 s, fall damage), and the "testing
  without a human" lists that became about half of my tests.
- Adopted but changed: rifle recoil is 0.65 -> 0.45 deg per shot (brief: 0.40 -> 0.22) and the recovery halflife
  stretches to 0.30 s while the trigger is held, because by my arithmetic (not run) the brief's numbers climb about 2 degrees over a 30 round burst, which
  does not read as weight. Recoil measured now: climbs to 5.0 deg at shot 13 and settles around 4.3 deg;
  1 s after release it is back at 0.00 deg. Health does not regenerate (the brief has it, the task statement does not).
  Scattergun pellet impulse is capped at 6 m/s per hit so light props are not turned into bullets.
- Not used / wrong / missing: attack tokens and enemy numbers (machines are S2's). Fabricator undo stack. Wave mode.
  The brief's "player cannot fire while sprinting for 0.25 s after stopping" is implemented the other way round:
  pressing fire cancels the sprint.
- Helpfulness: 5. This is the document that made the weapons specific; every constant above came from it or from a
  deliberate edit of it. Its pitfalls list ("do not reset the fire timer to now", "randomising pellets independently
  gives zero-hit outliers", "hit marker in the same tick as damage") each corresponds to a decision in the code.
- Counterfactual: standard random-cone spread, per-shot timer reset, instant view snap recoil with no recovery,
  independent pellets. I know the failure modes but would not have had the bounded-kick, pattern and carried-timer
  specifics.

## docs/ARCHITECTURE.md sections 3, 5.1, 5.4, 6, 7; docs/WAVE3.md; crates/kestrel_proto
- Used for: units, axes, the 60 Hz rule, the performance budget table, the contract (events carry everything,
  ids, prev poses, kilocandela lights). Helpfulness: 5 for the contract: the `EnemyHost` trait is why `Core` and
  `EnemySystem` are separate fields of `World` (the machines borrow the core as host while the world ticks).

## What no guide covered (I had to design these)
- Weapon feel end to end: recoil pattern generation, spread model, cadence carry, hit feedback ordering.
- Explosions: line-of-sight falloff, damage vs impulse split, chain detonation, per-tick budget, self damage.
- The Gauntlet hold (implicit damped spring on velocity, contact factor, drop rules) and its solver-stability tests.
- FPS air control and its caps, slide model, crouch/un-crouch against a ceiling, fall damage, eye smoothing.
- Prop design: mass overrides for hollow props, health, collision damage from speed above a threshold, breakage into
  debris pieces, debris lifetime/budget, layers so debris never blocks the player.
- Nav interplay: stamping settled props into the grid. I measured `NavGrid::stamp_obstacle` at 3 ms per call (the
  clearance window was a brute-force per-cell scan) and replaced it with a windowed exact distance transform in
  `kiln_ai/src/nav/mod.rs` (about 50 us, same results, test `stamp_window_matches_brute_force_clearance`).
- Machine path queries: measured the real level's legitimate queries (p99 about 1100 node expansions, max 1327) and
  put a budget on the host (`PATH_BUDGET` 8000 per query, 24000 per tick, failures remembered 2.5 s) because one
  unreachable goal otherwise floods the 1M-cell grid for 40 to 100 ms.
- The invariant-checking soak (NaN, bounds, terrain floor, body budget) and what it found: a Fabricator placement that
  put props under the terrain when the aim ray grazed the underside of a standing canister (my bug, found by the
  18,000-tick multi-seed soak, fixed and regression-tested).
- Rust structure for "machines act on the world through a host trait while the world owns them": split borrow into
  `World { core, enemies }`, deferred explosions queued by machines.
- Visibility from time of day, lamps and flashlight for machine perception.
- Anything you can only judge by playing: whether the recoil weight, the 0.18 s ground acceleration, the air cap or
  the slide boost feel right. The numbers are reasoned, not felt.
