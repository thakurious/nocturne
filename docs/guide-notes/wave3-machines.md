# Wave 3 machines (`crates/kestrel_enemies`): guide notes (agent S2)

Scope: the three range machines (Wasp hover drone, Tick hexapod walker, Sentry turret) — perception, behaviour,
procedural flight/gait/turret animation, hit volumes, damage, death/debris, on top of `kiln_ai`. About 2,300 lines
of crate source plus roughly 900 lines across 7 test files (20 tests) and a CSV-dump example.

**Short version.** Of the five Blueprint Bin guides I opened, the hexapod procedural-animation one (PhilS94
spider-IK) and the two-bone IK one (ozz-animation) earned their keep, and in one very specific way: the ozz-animation
guide's "soft reach" idea is the reason the Tick's legs don't jitter near full extension, which they otherwise would
have, because the authored rig's rest stance sits at ~97% of `leg_upper_len + leg_lower_len` with almost no slack.
The other three (libtcod/Hauberk perception, GDQuest/RVO2 steering, BehaviorTree.CPP/LimboAI trees) were read for
completeness but added nothing beyond what `kiln_ai`'s existing `perception`/`steering` modules already implement —
those modules cite the same guides themselves, one wave earlier. `docs/references/gameplay-ai-feel-level.md` (not a
Blueprint Bin guide, the project's own research brief) is where almost every concrete number in this crate came from
(sight ranges, hearing radii, telegraph times, gait formulas, turret slew numbers): it is cited throughout as "the
reference doc" below. No guide, Blueprint Bin or otherwise, covers hand-building a gait scheduler against an asset
whose rest pose has almost no reach margin, which was the hardest actual problem in this crate (section below).

I opened INDEX.md, then `smart-npcs/{ai-perception,ai-planners,behavior-trees,crowd-avoidance-steering}` and
`animate-characters/{procedural-animation,inverse-kinematics}` before designing. I did not open
`smart-npcs/{pathfinding,navmesh-navigation,llm-npcs}` (pathfinding/navmesh: `kiln_ai::nav` already exists and I only
consume it through `EnemyHost::find_path`; llm-npcs: not applicable to three small mechanical state machines) or
`gameplay-systems/*` beyond what the reference doc already distilled (plate-armour-penetration looked relevant for
weak-spot multipliers but the reference doc's own zone-multiplier table, Section 4.2, was simpler and already
tailored to this game).

## Blueprint Bin guides

## procedural-animation--phils94-unity-procedural-ik-wall-walking-spider
(`/data/blueprintbin/library/guides/animate-characters/procedural-animation/procedural-animation--phils94-unity-procedural-ik-wall-walking-spider.md`)
- Used for: the overall shape of `tick.rs`'s `step_gait` — a per-leg scheduler that separates "does this leg want to
  step" (drift from a moving, velocity-adjusted home point) from "is it allowed to" (tripod-group gating), landing by
  raycast, and a swing with a height curve and a zero-velocity plant.
- Adopted: (1) the home point is velocity-adjusted ("stance-relative... with measured end-effector velocity"), my
  `step_gait`'s `lead_time` term; (2) landing is found by a fresh ground raycast at the moment the swing triggers, not
  interpolated from memory; (3) the single most load-bearing thing I took from it was the warning implicit in its own
  failure mode ("Frozen followers: inspect the blocked queue head") — i.e. a gating scheme that defers a leg's step
  indefinitely will let it drift arbitrarily far first. That is exactly the bug I hit (see "what no guide covered"),
  and re-reading this guide's queue-admission section after finding it by trial and error confirmed the scheduler
  needed an urgency override, which the guide's own "admits airborne targets regardless of cooldown" rule gestures at
  (admit immediately when the normal gate would otherwise block something that cannot wait) even though it never
  states the reach-safety version of that rule.
- Not used / wrong / missing: I tried its explicit "retarget the landing point while swinging, at most 3 times"
  technique and it made things *worse* here, not better (see below) — the guide doesn't give the interpolation
  formula precisely enough to tell whether its own implementation retargets the whole lerp or re-bases the ease, and
  I could not get a stable version of continuous retargeting working in the time available, so I reverted to a fixed
  target per swing instead. The guide is also deliberately obfuscated prose (an "audited paraphrase" of someone
  else's C#, not pseudocode, no formulas you can lift directly) which made translating "calculateDesiredPosition"
  into actual vector math slower than writing it from kinematics directly would have been.
- Helpfulness: 3. Right architecture, wrong on the one place I tried to follow it literally (retargeting), and the
  single largest bug in this crate (the backlog/starvation gait deadlock) still had to be found by instrumenting the
  code and reasoning from first principles, not by the guide flagging it.
- Counterfactual: without it I would still have arrived at "home point + swing + raycast landing" (it's the obvious
  design for a procedural hexapod), but probably later, and I likely would not have tried continuous retargeting at
  all, saving the hour I spent discovering it doesn't work here.

## inverse-kinematics--guillaumeblanc-ozz-animation
(`/data/blueprintbin/library/guides/animate-characters/inverse-kinematics/inverse-kinematics--guillaumeblanc-ozz-animation.md`)
- Used for: `geom::two_bone_ik`'s soft-reach softening (the `soften`/`soft_from`/`band` logic and the quartic falloff
  curve), used by every Tick leg every tick, and tested in `geom::tests::two_bone_ik_*`.
- Adopted: the core idea that a *hard* clamp right at full extension is what produces visible IK instability (the
  guide's own worked numbers: `ρ = L − D·[3/(3+(r−A)/D)]⁴`), and the ratio I used (soften starting at 80% of max
  reach) is my own tuning, not from the guide, which gives a worked example at `soften=0.8` too but for an unrelated
  target distance (10 units, lengths 5+5) — I only reused the functional form, not its numbers, since this rig's
  numbers are completely different (0.55 m / 0.78 m legs standing nearly straight).
- Not used / wrong / missing: the pole-vector/hinge-sign machinery (`FromVectors`, `rotate_plane_ss`, the signed
  hinge angle) is built for a general offline rig with arbitrary joint axes; this rig's legs are each authored
  hanging straight down from their own local origin with a known, fixed bend direction (radially outward), so a much
  simpler construction (my `two_bone_ik`: pick the knee direction directly in the plane spanned by the hip→target
  line and the outward pole, no separate "swing then correct" step) was both correct and much shorter. The aim-IK
  half of the guide (for a look-at joint) was not used at all; Tick's head tracking is a simple `SpringAngle` toward
  a clamped yaw, not a full aim solve.
- Helpfulness: 4. The soft-reach idea is precisely why `planted_feet_do_not_slide_and_ik_never_produces_nan` passes;
  I would not have thought to soften *that* aggressively (starting at 80%, not "just before 100%") without first
  hitting the instability and recognising it as a reach-margin problem, at which point I came back to this guide
  specifically for the shape of the fix.
- Counterfactual: I know the law-of-cosines two-bone IK construction independently (it's standard), so I would have
  built the same `knee_dir = dir*cos(hip_angle) + pole*sin(hip_angle)` either way; the soft-reach curve specifically
  is the part I would not have added unprompted, and would likely have hard-clamped instead, re-discovering the
  jitter the hard way (which, to be fair, I still did on the *gait* side of the problem — see below).

## ai-perception--libtcod-libtcod and ai-perception--munificent-hauberk
(`/data/blueprintbin/library/guides/smart-npcs/ai-perception/`)
- Used for: cross-checking that `kiln_ai::perception`'s design (vision cone + peripheral cone + near radius,
  awareness meter with hysteresis and a stimulus log sorted by decaying "interest") matches what these two guides
  describe, before relying on it for all three machines via `perceive.rs`.
- Adopted: nothing new — `kiln_ai::perception`'s own module doc comments already cite "the Hauberk guide: alertness
  as a decaying accumulator" and "the grid shadowcasting guide (libtcod)" for exactly the pieces these guides
  describe, because the AI-foundation agent in an earlier wave built from them first. I used their *output*
  (`Perceiver`, `Awareness`, `SightConfig`) directly rather than re-deriving anything.
- Not used / wrong / missing: libtcod's actual shadowcasting algorithm (line-of-sight over a grid for a roguelike) is
  not applicable here at all — this is a 3D FPS with a raycast `line_clear` closure, not a 2D tile map.
- Helpfulness: 1 for my own work specifically (I did not write perception code, I consumed an existing module), but
  I am recording this honestly rather than inflating it: the *module* they informed is a 5, I just didn't do that
  part of the work.
- Counterfactual: n/a — I would have used `kiln_ai::perception` exactly as it stands regardless of reading these.

## crowd-avoidance-steering--snape-rvo2
(`/data/blueprintbin/library/guides/smart-npcs/crowd-avoidance-steering/crowd-avoidance-steering--snape-rvo2.md`)
- Used for: confirming `kiln_ai::steering`'s existing `predictive_avoid` (3D, drones) and `separation` (generic)
  functions were the right tools for Wasp-Wasp and Tick-Tick spacing, respectively, without needing the full ORCA
  solver (`kiln_ai::steering::orca`) for either.
- Adopted: nothing directly — I ended up *not* using `Orca` at all. I planned to (WAVE3's brief explicitly mentions
  ORCA), but given the time the gait bug consumed, I used the simpler `separation()` behaviour for Ticks and
  `predictive_avoid()` for Wasps instead, both already present in `kiln_ai::steering` and already informed by this
  same guide one wave earlier. This is a real scope cut: ORCA would give Ticks more correct reciprocal avoidance in
  a crowd (several Ticks converging on one player point) than plain separation, which can still let two Ticks jostle
  at close range. Flagged in the final report.
- Not used / wrong / missing: n/a.
- Helpfulness: 1 for the same reason as the perception guides above (I read it, didn't end up needing its specific
  solver).
- Counterfactual: with more time I would wire `Orca` in for Tick-Tick spacing (it is a drop-in replacement for the
  `separation()` call in `tick.rs`'s `tick()` — build one `OrcaAgent` per live Tick with `pref_vel` = the path-follow
  desired velocity, same pattern as the existing `kiln_ai` tests use it).

## smart-npcs/behavior-trees (BehaviorTree.CPP / LimboAI)
- Used for: deciding *not* to use `kiln_ai::bt` for the top-level state machines, after reading both this guide and
  `kiln_ai::bt`'s own API (`Node<C>`, `BehaviorTree<C>`).
- Adopted: nothing code-wise. The decision itself: `kiln_ai::bt`'s leaves are `'static` closures over a context `C`
  (`action::<C: 'static>(name, f: impl FnMut(&mut Tick<C>) -> Status + 'static)`), which does not fit a context that
  needs a *fresh* `&mut dyn EnemyHost` borrow every tick (the trait object's lifetime is tied to the caller's stack
  frame, not `'static`). Building a context type that owns the host, or re-plumbing the BT runtime to take a borrowed
  context per tick, was more machinery than three four-to-eight-state machines justified; WAVE3.md explicitly allows
  "an equivalent clear state structure" and that is what I built (`enum State` + timers, one per machine kind).
- Not used / wrong / missing: n/a — this guide's actual content (reactive ticks, halt-on-abort, the `Tick<C>`
  struct) is already what `kiln_ai::bt` implements; the guide itself isn't wrong, the fit to this specific borrowing
  shape is what didn't work.
- Helpfulness: 2. Confirmed a design decision rather than producing one; a fair "decent orientation" guide, not
  wrong, not something I could not have worked out from reading `kiln_ai::bt`'s own signatures directly (which is in
  fact exactly what I did to find the `'static` mismatch).
- Counterfactual: without it I would have reached the same decision by trying to use `kiln_ai::bt` directly, hitting
  the lifetime error, and making the same call — a few minutes slower, not a different outcome.

## External references

- `docs/references/gameplay-ai-feel-level.md` (project research brief, not Blueprint Bin). This is where nearly
  every tuning number in the crate came from: sight ranges/FOVs (Section 4.2), awareness rise/decay times, the
  "0.8 s sight to first shot" fairness rule I built `FIRST_SHOT_GUARD_S` around, the Wasp strafe/orbit band and
  banking formulas (Brief 3.5, used almost verbatim in `wasp.rs::integrate`), the hexapod swing-curve shape
  (`sin(pi*t)` height, smoothstep horizontal — a simplification of the brief's `L*(t - sin(2 pi t)/(2 pi))` form,
  close enough for this rig and much cheaper), and the turret's sweep period/arc, lock delay, slew caps, and lead
  solve. I did *not* use its per-zone health table (Wasp 45/Tick 80 split by part) — WAVE3.md's single-pool
  40/90/160 wins per that file's own "THIS FILE WINS" rule, and I kept a single health pool rather than per-part
  sub-health (scope cut, below). Helpfulness: 5 — building this crate without it would have meant inventing every
  one of those numbers from nothing, and they would almost certainly have been worse-tuned and undocumented.
- `kiln_ai`'s own module doc comments (not a guide, but worth recording): `perception/awareness.rs`,
  `steering/avoid.rs`, `steering/orca.rs` and `nav/follow.rs` each name the specific guide that informed them in
  their header comment. Reading those pointed me at which Blueprint Bin guides were already "spent" on this
  project (so I didn't need to re-derive algorithms already implemented one layer down) versus which ones (the two
  animation guides) covered ground `kiln_ai` doesn't touch at all (procedural leg placement and IK are specific to
  this crate, not the engine-agnostic AI toolkit).

## What no guide covered

- **A gait scheduler against a rig with almost no reach margin at rest.** Nothing in the animation guides, the
  reference doc, or `kiln_ai` addresses what happens when the authored rest pose already consumes ~97% of a limb's
  reach (`walker.leg_upper_len + walker.leg_lower_len = 1.33 m`; hip-to-ground at rest ≈ 1.29 m). This single fact
  produced three compounding bugs, found only by direct instrumentation of the running system, not by any guide:
  1. A construction bug: the very first rest-stance foot position was placed at *hip height*, not ground height
     (`hip_world.pos.y` used in place of a ground sample), because nothing in any source I read calls out "the first
     frame has no prior gait state to inherit a sensible foot height from" as a thing to check for explicitly.
  2. A scheduling bug: a leg blocked from stepping by strict single-tripod-group alternation can have its drift from
     a (moving) target grow unboundedly while it waits, and once finally allowed to step, covering that backlog
     distance at the *nominal* per-stride swing duration produces an effective foot speed of 20+ m/s — a visible
     "teleport". The fix (an urgency override that lets a leg step out-of-turn once its hip-to-foot distance nears
     the hard physical limit, plus sizing an overdue swing's duration by distance/max-foot-speed rather than by the
     nominal per-stride duration) is original to this crate; nothing I read anticipates it.
  3. A feedback-loop bug, unrelated to gait but found while chasing the same symptom in the Wasp: deriving a flying
     body's yaw from its own current rotation (`self.rot`'s forward vector) when horizontal velocity is small
     creates positive feedback between pitch and "how much of vertical acceleration reads as forward thrust" during
     a vertical climb, blowing the pitch spring's output well past its coded clamp every tick. The fix (track yaw as
     its own persistent scalar, decoupled entirely from the body's current pitch/roll) is a general lesson about
     vehicle-orientation code that no guide in this library addresses (the steering guides are all about *where to
     go*, never about *how attitude is derived from motion* for a vehicle that can move in a direction its body
     isn't facing).
  All three were found by writing a throwaway CSV-dump/visual-sanity tool and treating an "that looks wrong" result
  as a real bug rather than a quirk of the tool — which is itself the one process lesson worth recording: a
  verification tool that was supposed to be a nice-to-have (`examples/gait_dump.rs`) caught bugs the actual
  pass/fail unit tests, written first and passing throughout, did not, because the tests checked invariants (no
  NaN, feet don't slide, body tilts on a slope) that these bugs didn't violate in the specific scenarios the tests
  happened to construct. A fourth, much smaller bug in the same family (`current_speed()`'s match falling through to
  the wrong constant for `State::Patrol`) was also only caught this way.
- **Turret lead-shooting without a real projectile.** The reference doc's turret brief assumes a hitscan weapon that
  still "leads the target by projectile time of flight" for visual tracking; no guide addresses computing a lead
  point for aiming when the actual shot is instantaneous (`fire_hitscan`). I used `kiln_ai::steering::pursue` with a
  nominal bullet speed purely to pick where the barrel *points*, decoupled from where the shot actually lands —
  reasonable, but entirely my own call, not sourced from anything.
- **Alert propagation between independent, already-built machines.** I ended up reusing `Perceiver::hear` with a
  synthetic `NoiseKind::Voice` event as an "alert chirp" (one machine spotting the player raises a noise-like
  stimulus for every other machine within range) rather than building bespoke signalling. This worked cleanly but no
  guide suggested it; it is a case of noticing that the existing hearing API already does what a purpose-built alert
  system would need to do.
