# Guide notes: kiln_ai (navigation, perception, behaviour trees, steering)

Honest per-guide entries (template from docs/ARCHITECTURE.md section 9). Paths are under
`crates/kiln_ai/`. Guide base: `/data/blueprintbin/library/guides/smart-npcs/`.

Overall: these guides are dense *mechanism* summaries pinned to one repo each. Most are written for 2D
roguelike grids, RTS maps or Godot/Recast navmeshes, so the value for a 3D FPS is in (a) a few exact
algorithms that transfer unchanged (ORCA line construction, reactive-tick semantics) and (b) checklists
of edge cases and acceptance tests. They contain no numbers tuned for our game, and nothing about 3D
specifics (heightfields, flying agents, vertical FOV).

## ai-perception--munificent-hauberk (ai-perception/ai-perception--munificent-hauberk.md)
- Used for: awareness model and hearing in `src/perception/awareness.rs`, `src/perception/hearing.rs`.
- Adopted: alertness as a decaying accumulator fed by both senses (Hauberk's `A = clamp(0.75A + 0.2W)` idea
  became our meter with explicit rise time + grace period + decay); volume falloff as the SQUARE of
  normalised distance `(1 - d/r)^2` (`hearing.rs`, `hear`); sight term shaped like `light * (1 - d/V)`
  (`sight.rs`, `evaluate_sight`: distance falloff x light factor); injectable randomness/LOS so tests do not
  depend on a renderer (all our LOS/occlusion are closures); the "asleep -> awake only above a threshold,
  falls back below a LOWER threshold" structure motivated the hysteresis test.
- Not used / wrong / missing: the sound *flow field* (Dijkstra over tile costs, door/wall costs, 16-tile
  cutoff) is a grid-roguelike construct; for open 3D terrain we use straight distance times a caller
  occlusion multiplier instead. Its FOV (octant shadowcasting) is for hero rendering, not NPC sight, as the
  guide itself says. No states above "awake" (no suspicious/alert/combat), no last-known-position memory, no
  position error for heard noises: we invented those. Fear/sleep states irrelevant.
- Helpfulness: 3. Good orientation on how sight+hearing combine into one stored scalar with decay, and the
  validation plan style. The numbers (0.75/0.2, 5+95 cubic wake roll) are roguelike-turn based and unusable.
- Counterfactual: I would have built the same awareness meter from standard stealth-game knowledge; the guide
  mostly confirmed the squared falloff and "alertness persists between updates" design. Slightly less
  attention to the unit-test seams (injected LOS).

## ai-perception--libtcod-libtcod (ai-perception/ai-perception--libtcod-libtcod.md)
- Used for: nothing in code. Read for sight-model background; our `evaluate_sight` is a cone + closure.
- Adopted: only the principle "radius is a post-filter / exclusive at exactly R" (we use `d > range` reject)
  and the discipline of an acceptance table of tiny worked cases.
- Not used / wrong / missing: symmetric shadowcasting computes a tile visibility *mask* on an integer grid
  with transparent/opaque tiles. An FPS has continuous geometry and gets LOS from physics raycasts, so the
  whole algorithm is the wrong tool. Could be reused for a 2D "which nav cells can the threat see" cover
  map; I did not, because `find_cover` with an LOS closure and a sample budget was simpler and exact against
  the real colliders.
- Helpfulness: 1. Correct and clear, but irrelevant to 3D line of sight.
- Counterfactual: identical; I would not have used shadowcasting anyway.

## behavior-trees--behaviortree-behaviortree-cpp (behavior-trees/behavior-trees--behaviortree-behaviortree-cpp.md)
- Used for: `src/bt/nodes.rs` (`Control`, `Parallel`, `Decorator`), `src/bt/mod.rs`, tests in `tests/bt_tests.rs`.
- Adopted: reactive sequence/fallback = rescan from child 0 each tick and halt the running child that lost
  selection (`Control::tick`, `reactive` flag); fallback is the sequence with SUCCESS/FAILURE roles swapped
  (`continue_on`); halt of an idle node is a no-op and repeated halt is safe, so cleanup runs exactly once
  (`Action::halt` checks `running`); a node's own stored state is reset on completion; memory vs reactive as
  two modes of the same composite; the acceptance case (guard flips false on tick 3, action halted exactly
  once, never ticked again) became `memory_sequence_does_not_recheck_but_reactive_does`.
- Not used / wrong / missing: threaded/coroutine actions, SKIPPED status, wake-up signals, the
  "different RUNNING index throws" diagnostic, XML/script loading: not needed. The guide does not say how to
  design the Rust ownership (closures vs trait objects, context passing) or the blackboard; the debug-trace
  string idea is not in it. Doesn't discuss Parallel policy semantics at all (I used my own).
- Helpfulness: 4. The reactive-halt semantics and the exact accounting of when children are reset are
  easy to get subtly wrong and the guide states them precisely with a numbered worked trace.
- Counterfactual: I would have written memory sequences and probably a reactive variant that forgot to halt
  siblings or double-halted. The guide's "halt every other child, including visited predecessors" rule and
  "return the result separately from the reset" saved iterations.

## behavior-trees--limbonaut-limboai (behavior-trees/behavior-trees--limbonaut-limboai.md)
- Used for: small lifecycle decisions only: elapsed time accumulates only while a task is Running
  (`Timeout`/`Wait` start their clock on first tick and clear on halt); abort visits children then self
  (`Decorator::halt`).
- Adopted: the FRESH/RUNNING lifecycle idea (we keep `running` flags per node), halt restores initial state.
- Not used / wrong / missing: 80% of the guide is about hosting a BT inside a hierarchical state machine
  (BTState, event dispatch, guarded transitions, cargo). We went with an FPS-style BT-only design plus a
  small utility chooser for "which behaviour", so none of the HSM material applies. Nothing on blackboards
  beyond "scoped map".
- Helpfulness: 2. A fine description of a different architecture than the one we built.
- Counterfactual: same design from the BehaviorTree.CPP guide + experience.

## pathfinding--openra-openra (pathfinding/pathfinding--openra-openra.md)
- Used for: connected-component labelling in `src/nav/mod.rs` (`label_components`, `reachable`) and its
  invalidation policy (`ComponentState`, `stamp_obstacle`).
- Adopted: "domains" so unreachable queries are O(1) (`reachable()` -> `Some(false)`, checked in
  `PathSearch::begin` before any search); the rule "do not apply a flood-fill equality to a graph unless the
  legality predicate is symmetric" (our `step_ok` is the single shared edge predicate for A*, LOS and
  labelling, and is symmetric); dirty-marking on legality changes and lazy relabel (`refresh_components`);
  `MaybeSplit` vs `Stale` distinction is our refinement of "blocking can only split, unblocking can merge".
  Heuristic scaled by a weight >1 (our `heuristic_weight`) matches its `heuristicWeightPercentage` idea.
- Not used / wrong / missing: the 10x10 chunk hierarchy with representatives and goal-rooted coarse
  Dijkstra guiding cell A*. At 1M cells with a weighted octile A* we measured 0.04 ms mean / 0.95 ms worst
  for map-crossing paths, so the hierarchy was unnecessary and I did not build it. Multi-layer, custom-layer
  and crushable-actor material is RTS specific. The guide is the only one that discusses incremental repair,
  but it is repair of an *abstract graph*; we simply relabel (6 to 9 ms for 512x512).
- Helpfulness: 3. The region/domain idea and the invalidation rules were exactly what I needed; the rest is
  scale we do not have.
- Counterfactual: I would have still labelled components (standard trick) but likely forgotten the "stale
  after unblock must never claim unreachable" subtlety until a test caught it.

## pathfinding--vleue-polyanya (pathfinding/pathfinding--vleue-polyanya.md)
- Used for: orientation only. Our any-angle result comes from string pulling on A* cells
  (`PathSearch::extract`), not Polyanya.
- Adopted: the framing "any-angle routes without a separate smoothing pass" prompted the check that smoothed
  length is compared against an independent optimum (visibility graph in `tests/nav_tests.rs`); the
  "budget exhaustion is distinct from no route" advice shaped `PathQueue` (node budgets, restart on grid
  change) and `SearchStatus`.
- Not used / wrong / missing: Polyanya needs a convex-polygon navmesh with portals; we have a grid, so
  none of the interval/root/corner mechanics apply. No grid variant offered.
- Helpfulness: 1. Interesting, but it presupposes a navmesh we deliberately did not build.
- Counterfactual: identical (grid A* + LOS smoothing is what I'd have written).

## navmesh-navigation--recastnavigation-recastnavigation (navmesh-navigation/navmesh-navigation--recastnavigation-recastnavigation.md)
- Used for: `PathFollower` structure in `src/nav/follow.rs`.
- Adopted: "navigation owns legal positions, steering owns desired velocity" (follower outputs a target +
  status, never moves the agent); a short look-ahead corner/target with near-point pruning; "request a new
  route when the remaining corridor is invalid or no intersection exists" (our `Blocked`, `OffPath`,
  `Stuck` statuses); bounded reusable storage.
- Not used / wrong / missing: polygon corridor splice/merge of visited polys, funnel/string-pull on portals,
  off-mesh links. We follow a post-smoothed polyline. The guide is short (4.8 KB) and only covers the
  corridor-repair step, not mesh generation, despite the title.
- Helpfulness: 2. Sound principles, little that a polyline follower needed beyond the separation of
  concerns and the replan triggers.
- Counterfactual: would have built the same follower; the guide mainly confirmed the replan conditions.

## navmesh-navigation--godotengine-godot (navmesh-navigation/navmesh-navigation--godotengine-godot.md)
- Used for: background only; considered a navmesh and rejected it.
- Adopted: the idea of snapping start/goal to the nearest valid location and returning a partial/empty
  result rather than failing loudly (`nearest_idx`, `snap_radius`, `find_path` returns false with empty out).
- Not used / wrong / missing: edge stitching, margin merging, region layers, portal A*, funneling: all about
  assembling a polygon graph from multiple baked regions. Irrelevant for a single heightfield + box list
  baked into one grid, and the guide explicitly leaves baking out.
- Helpfulness: 1. Accurate but about a system we do not have.
- Counterfactual: identical.

## crowd-avoidance-steering--snape-rvo2 (crowd-avoidance-steering/crowd-avoidance-steering--snape-rvo2.md)
- Used for: `src/steering/orca.rs` (whole file), tests `orca_*` in `tests/steering_tests.rs`.
- Adopted: the three pair cases (cutoff circle / leg / overlap using the simulation step) with
  `u = ...` and `point = vel + u/2`, 100% responsibility vs static agents (our `is_static`); half-plane
  feasibility `det(d, p - v) <= 0` convention; the incremental LP (`linear_program1/2`) with speed disc and
  the `linear_program3` repair projecting earlier lines; neighbour list sorted by squared distance with
  a cap; reusable line scratch; compute-all-then-commit; the proposed starting values (horizon, radius,
  speed, neighbour cap). The "mirrored wall response means reversed winding / determinant order" advice.
  Followed the guide so closely that the first compile passed the 2-agent and pillar tests.
- Not used / wrong / missing: static polygon obstacle lines (convex vertices, legal-edge skipping, foreign
  rays): skipped; walls come from nav + probes. Missing from the guide, and what actually cost me an hour:
  perfectly symmetric crowds (24 agents on a circle, all swapping) FREEZE at the centre with plain ORCA
  because every constraint is mirrored; RVO2's own demo perturbs preferred velocities and this guide does not
  mention it. I added `perturb` plus a `right_bias` (pass-on-the-right swirl, 10% sideways pref) which gives
  the roundabout in `captures/ai/orca_circle.png`. The guide also leaves RVO_EPSILON undefined (I used 1e-5)
  and says nothing on coincident agents (I added a deterministic fallback).
- Helpfulness: 5. Precise enough to implement from; the only guide I could not have matched from memory
  (I would have botched the leg selection signs and the LP3 repair).
- Counterfactual: I would have written a velocity-obstacle or simple reciprocal-avoidance hack with
  overlaps under load. The guide delivers a correct, feasible-set solver with known failure modes.

## crowd-avoidance-steering--gdquest-godot-steering-ai-framework (crowd-avoidance-steering/crowd-avoidance-steering--gdquest-godot-steering-ai-framework.md)
- Used for: `predictive_avoid` in `src/steering/avoid.rs` and `Arbiter` in `src/steering/blend.rs`.
- Adopted: earliest-closest-approach selection among nearby agents with `t = -(p.v)/|v|^2`, reject
  `t <= 0`; steer away from the predicted contact point (or the current offset if already overlapping);
  priority arbitration with a threshold and weighted blending of requests; "evaluate all agents against one
  tick snapshot"; "put avoidance first and goal steering second for override".
- Not used / wrong / missing: tags/frame-counter caching quirks. The guide itself flags that its
  `|p| - |v|t` separation is not the true closest approach and "braking for a near miss" results; I replaced
  it with the true offset `p + vt` (3D drones used to graze each other with the scalar form in my head).
  Output is acceleration in the guide; I return a desired-velocity offset scaled by urgency so everything
  composes in one arbiter. It does not cover static obstacles; whisker probes (`Whiskers`) are mine.
  Its priority arbiter has no budget concept; the "consume speed budget by priority" rule is classic
  Reynolds, not from this guide.
- Helpfulness: 3. Good, compact 3D-capable algorithm and honest about its own approximations.
- Counterfactual: would have written a similar time-to-closest-approach check; the guide's critique of the
  scalar estimate and the arbitration structure moved me to blend/priority sooner.

## ai-planners--crashkonijn-goap (ai-planners/ai-planners--crashkonijn-goap.md) (skimmed)
- Used for: `src/utility.rs` only as a negative result: we need to pick among 3-6 candidate actions, not
  chain effects.
- Adopted: costed candidate selection and "a returned plan is not a guarantee later actions are executable"
  (so our chooser re-evaluates every tick with hysteresis instead of committing to a chain).
- Not used / wrong / missing: backward search over producer/consumer graphs, job scheduling, hash-map
  frontier sorting. A small utility scorer (response curves, compensated product, hysteresis chooser) is
  all the enemy set needs. No guide covered response curves or hysteresis; written from general knowledge.
- Helpfulness: 1 (for us). Heavily Unity/Burst specific.
- Counterfactual: identical.

## Not covered by any guide (needed anyway)
- Heightfield-specific nav: slope limits, step height per edge, obstacle vertical band vs agent height,
  conservative box rasterisation, clearance (EDT) so one grid serves several agent radii.
- 3D stuff: flying agents' ceiling grid, vertical FOV, hover-altitude hold, orbit/strafe at a range band.
- Perception tuning for an FPS (peripheral cone, near radius, crouch/light/speed factors, partial cover).
- Static-obstacle whisker probing against a physics closure with a per-tick budget; committing the slide
  side in world space (my first version flipped sides and oscillated at the wall end).
- Deterministic budgeted path queues; symmetry breaking for crowds (see RVO2 entry).
