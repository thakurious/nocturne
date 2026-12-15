# Guide notes: physics (kiln_physics)

Honest entries per guide, written after the code existed. Short version: the two Catto/Rapier guides gave
me real, usable specifics (solver step order and softness formula; controller probe sequence). The
determinism and flight guides were close to irrelevant for a single-threaded, same-machine engine. The
fracture and XPBD guides were skimmed only. The biggest parts of the engine (narrowphase, broadphase,
islands/sleeping, speculative margins, shape casts) are covered by none of them.

## rigid-body-solver--erincatto-solver2d (/data/blueprintbin/library/guides/physics/rigid-body-solver/rigid-body-solver--erincatto-solver2d.md)
- Used for: the whole contact solver, `crates/kiln_physics/src/solver.rs` (`make_soft` L52, row prep ~L200-245,
  `integrate_velocities`, `warm_start`, `solve_mans` L381, `restitution` L487).
- Adopted: SoftStep schedule (per substep: integrate velocities -> warm start -> solve with bias -> integrate
  positions -> relax without bias; restitution once after the substeps; impulses stored at the end). The softness
  coefficients (omega = 2*pi*hz, a1 = 2*zeta + h*omega, a2 = h*omega*a1, a3 = 1/(1+a2); bias rate omega/a1, mass scale
  a2*a3, impulse scale a3) and "double the stiffness when one side is static", "hertz capped at 0.25 / h". The
  contact-row data contract: anchors measured from body centres, gap offset `a = s0 - dot(rB0 - rA0, n)` with the current
  gap recomputed from accumulated delta position + rotated anchors, but velocities using the start-of-step levers
  (`adj` at solver.rs:231, separation in `solve_mans`). Positive gap = speculative (`bias = s/h`, no softness). Clamped
  accumulated impulses, apply only the delta. Penetration push speed cap.
- Not used / wrong / missing: Everything is 2D: no 3D friction (I used two tangents with a circular clamp, solved
  before the normal row), no rolling/twist resistance, no inertia tensors, no quaternion integration, I had to design all
  of that. The guide explicitly leaves out manifold generation, so nothing on feature ids, persistence or box-box
  clipping. No islands/sleeping, no CCD. Its "proposed starting profile" (beta 0.2, slop 0.005, V = 2 m/s, contactHz 30,
  cold starts) did not work best for us: I ended on 30 Hz (as in the guide), slop 0.003 m, push speed 3 m/s and WARM starts (persistent
  manifolds). The 8-box stack drift was very sensitive to slop (slop 0.01 gave 22 mm top drift vs 2 mm at slop 0 in my
  sweep), and the 300-body pile's time-to-sleep was chaotically sensitive to hertz/slop (a 45 Hz/0.002 m setting left 57 bodies awake forever, 30 Hz/0.003 m put all five seeds I tried to sleep); the guide does not warn about either. The XPBD, PGS and sticky-TGS halves were not needed. The "Worked
  acceptance case" is a nice sanity fixture but I did not port it (3D, different API).
- Helpfulness: 3 (I knew Box2D v3 soft step from memory; the guide confirmed the exact order and gave the softness
  formula and gap-offset bookkeeping in one place, which saved a few hours of re-derivation and one wrong guess about
  which anchors to use where).
- Counterfactual: I would have built the same SoftStep-style solver from memory of Box2D v3, probably with slightly
  different constants and a less careful anchor/gap treatment (I would likely have used current rotated anchors for
  velocities too).

## deterministic-physics--erincatto-box2d (/data/blueprintbin/library/guides/physics/deterministic-physics/deterministic-physics--erincatto-box2d.md)
- Used for: the *principle* only. Iteration order is independent of anything but body index / sorted pair keys
  (`world.rs` `gen_candidates` sorts and dedups pair keys at L788; manifolds live in an index-ordered slab; the hash map is
  lookup-only; solver rows are built in sorted-key order), rejecting non-finite input (`add_body`, NaN rollback in
  `solve`), and its test idea (capture state bits, compare runs: `tests/pile.rs::pile_is_bitwise_deterministic`,
  `testkit::state_hash`).
- Adopted: "fix the order of state changes independently of scheduling"; bitwise trace comparison as the regression
  test; "fail loudly on non-finite input" (I clamp instead of failing).
- Not used / wrong / missing: Almost all of it targets cross-platform and multi-threaded determinism: custom
  atan2/sin/cos approximations, worker bitsets merged in index order, completion barriers. We are single-threaded and only
  need same-machine, same-binary repeatability, where none of that matters; I used glam/std trig freely. The guide is also
  2D (rotation as cos/sin). It is mostly a description of a bitset merge, not of how to make a *solver* deterministic.
- Helpfulness: 1 (confirmed what I already do; the specific mechanisms do not apply to our constraints).
- Counterfactual: identical engine. I would have sorted candidate pairs and avoided HashMap iteration anyway.

## character-controller--dimforge-rapier (/data/blueprintbin/library/controls-feel/character-controller/character-controller--dimforge-rapier.md)
- Used for: `crates/kiln_physics/src/character.rs` (`move_and_slide` L105, `slide` L175, `try_step` L246,
  `push_body` L274, `depenetrate` L296).
- Adopted: shape cast along the remaining displacement with a target gap (skin) and iterate (guide: up to 20; I use 8);
  spend the safe travel and re-plan at the hit; the autostep sequence (up probe, forward probe needing a minimum landing
  width, down probe for the landing, accept only if the landing normal is walkable); slope response with a max-climb
  angle; grounded from nearby contacts rather than from the movement hit (I use a short downward probe); optional
  snap-to-ground when previously grounded and not moving up; push impulse along the contact normal scaled by closing speed
  and reduced mass converted with dt; an idle overlap-recovery loop of a few passes with a per-pass push cap. The skin is
  implemented by casting an inflated capsule, which is the "target distance" idea.
- Not used / wrong / missing: Its API is in Rapier's relative-length units; irrelevant. Moving the character
  forward by min(W, remaining) after a step did not work for a 0.35 m radius capsule against a 0.3 m ledge (the landing
  normal comes from the ledge edge and is tilted); I lift vertically only and let the main loop carry the horizontal
  motion. The guide says nothing about stairs: edge contacts return tilted normals even on flat treads, so the grounded
  test failed at 8 m/s down stairs until I added a straight-down ray fallback (`ground_hit`). Nothing on riding moving
  platforms beyond a note on kinematic contact velocities (I add the ground body's point velocity * dt). The guide's
  reduced-mass impulse alone pushes a 2,000 kg crate (equilibrium ~0.9 m/s against friction), so I added a force cap
  (`push_force * dt`). The guide leaves the primitives (shape casts, penetration queries) as "supplied"; I had to write
  those (`geom::cast_segment` conservative advancement, `capsule_contacts`).
- Helpfulness: 4 (the probe order and the "grounded from nearby contacts" distinction gave me the architecture; I
  still had to find three real-world fixes myself).
- Counterfactual: I would have built a collide-and-slide loop with a Quake-style step move (lift, move, drop). The
  guide's explicit minimum-landing-width test, the separate snap pass and the idle depenetration loop would have come
  later, after bug reports.

## fixed-step-flight-physics--fableflightteam-fableflight (/data/blueprintbin/library/guides/physics/fixed-step-flight-physics/fixed-step-flight-physics--fableflightteam-fableflight.md)
- Used for: `Body::prev_pos/prev_rot` (stored at the start of every awake step, `world.rs` `step`) for render
  interpolation; no-wall-clock rule (the only `Instant` use is `stats().step_ms`, never fed back into the sim).
- Adopted: previous/current pose pair with interpolation fraction; "cap catch-up work". The accumulator and its cap belong
  to the game loop (kestrel), not here.
- Not used / wrong / missing: It is about an aircraft sim at 1/180 s with replay; nothing about contacts or bodies. Its
  1/180 s tick and 45-step catch-up ceiling are not our design (60 Hz, 4 internal substeps).
- Helpfulness: 1 (short, correct, confirms the usual fixed-step/interpolation pattern).
- Counterfactual: identical.

## mesh-fracture--dgreenheck-openfracture (/data/blueprintbin/library/guides/physics/mesh-fracture/mesh-fracture--dgreenheck-openfracture.md)
- Skimmed only (not used). Relevance for later: planar mesh splitting is a render/geometry task, but the debris it
  produces needs physics shapes. kiln_physics currently has only Box/Sphere/Capsule, so fracture debris must be
  approximated with small boxes or spheres (a `Shape::Convex` / compound path is NOT implemented). Rated 0 for this task
  because I did not apply it; not a judgement of the guide.

## xpbd-soft-bodies-cloth--matthias-research-pages (/data/blueprintbin/library/guides/physics/xpbd-soft-bodies-cloth/xpbd-soft-bodies-cloth--matthias-research-pages.md)
- Skimmed only (not used). Its predict / project / reconstruct-velocity loop would suit cloth flags or soft props, kept
  separate from the rigid solver. Note: the guide describes position-based distance projection and itself says it is "not
  XPBD" (no compliance), and it is built around GPU atomics, so a CPU port needs re-thinking. Rated 0 for this task
  (not applied).

## Needed but not covered by any guide
Convex narrowphase (sphere/capsule/box pairs, SAT + reference/incident face clipping, edge-edge contacts, point
reduction to 4), stable feature ids for warm starting, heightfield collision (triangle grid + sample-point scheme, DDA
raycast), the dynamic AABB tree broadphase, islands with union-find and sleeping/waking rules, speculative-margin sizing
for fast bodies plus the CCD sweep, conservative-advancement shape casts, rolling/twist resistance, inertia tensors for
capsules, contact event rules and rate limiting, and the test scenarios themselves.
