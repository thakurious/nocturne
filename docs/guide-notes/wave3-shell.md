# Wave 3 guide notes: game shell (S5)

Area: `crates/kestrel` (game loop, input, camera feel, viewmodel, level scene, scripted capture/bench, windowed app) and the
hero-texture path in `kiln_render/src/resources.rs`. Template: ARCHITECTURE.md section 9. Ratings are 0 to 5, honest.
Only guides I actually opened are listed. "Opened" means I read the Reference mechanism / Implementation sections.

Summary: the Blueprint Bin guides in my area (engine-core, camera, controls-feel) describe loops and camera mechanisms
well, but they are about generic engine plumbing or 2D / third-person problems. Nothing in the library covers first-person
weapon animation, view bob and sway, recoil, FOV effects, viewmodel rendering, or input latency, which is most of what
makes this shell feel like a shooter. Those came from the external research brief (`docs/references/gameplay-ai-feel-level.md`),
which was worth far more to this task than any single guide.

## Blueprint Bin guides

## fixed-timestep-loop--bevyengine-bevy (guides/engine-core/fixed-timestep-loop)
- Used for: the real-time loop `Game::advance` (`crates/kestrel/src/game.rs`), which feeds the frame delta to
  `kiln_core::time::FixedStep` and runs the due ticks; render interpolation `interp.rs` (`lerp_pose`, `view_angles`),
  `Game::frame` (entities lerped with alpha, previous-frame pose for the velocity buffer).
- Adopted: "alpha = remainder / step", "previous and current snapshot, render after the drain without modifying sim state",
  the validation idea of checking tick counts under synthetic frame times (`modes/selftest.rs` runs 144 / 60 / 30 fps and a
  jittery 40 to 90 fps regime and demands 60 ticks per second in each; measured 59.8 to 60.5).
- Not used / wrong / missing: `FixedStep` already existed from wave 1 (written from the same guide), so the guide told me nothing
  new about the accumulator. It states the interpolated picture is "one fixed step behind virtual time" and then stops: it has no
  answer for what that does to mouse look, which was the real design problem (see "what no guide covered"). It also has no
  catch-up cap (the stepper adds one).
- Helpfulness: 2. Confirmed the mechanism and gave a good validation recipe (fake clock, count ticks); the implementation was already in the tree.
- Counterfactual: identical loop. I would have written the same accumulator and the same lerp.

## bounded-frame-loop--xikhar-papertrails (guides/engine-core/bounded-frame-loop)
- Used for: the 100 ms delta clamp (in `FixedStep`), pause on focus loss with `input.release_all()` in `app.rs` (`WindowEvent::Focused(false)`),
  one-tick stall test in `selftest.rs` (a 250 ms hitch runs exactly 6 ticks and moves the player 0.45 m, not 25 m).
- Adopted: clamp huge deltas; "decide whether to reset held inputs on visibility change" (we pause, ungrab and clear held keys);
  "compute input edges once before the update" (`InputAccum::take_tick`).
- Not used / wrong / missing: its "discard the lost time" policy is the opposite of what a deterministic sim wants; we keep fixed
  ticks and drop only the excess beyond the cap. The guide admits this ("needs a separate fixed-step accumulator").
- Helpfulness: 2. A reminder of the focus-loss trap; small.
- Counterfactual: I would still have clamped and cleared held keys, probably one bug later.

## camera-shake--unity-technologies-com-unity-cinemachine (guides/camera/camera-shake)
- Used for: the structure of `camera_fx.rs`: effects sampled from the game clock (so slow motion works), several signals summed,
  one cap on the total (`SHAKE_ANGLE_CAP`, property-tested with an event storm).
- Adopted: "sample at the game clock", "combine signals and apply once at the end of the camera stage", per-channel masks
  (our per-channel user sliders: shake, bob, sway, FOV effects, tilt; reduced-motion gives exact zeros, tested).
- Not used / wrong / missing: the propagating spatial impulse machinery (distance falloff, travel time, quaternion slerp weights)
  is far more than one local player needs; I used a plain distance falloff on explosion events. The guide does not contain the
  trauma-squared model, noise choice, decay rate or any amplitude, which are what actually determine whether shake feels right.
- Helpfulness: 1. Orientation only. The brief's Eiserloh trauma model did the real work.
- Counterfactual: the same trauma shake from my own knowledge of the GDC talk; no visible difference.

## game-feel--noelfb-celeste (guides/controls-feel/game-feel)
- Used for: nothing in the shell directly. The buffered press / grace window mechanism belongs in the sim's jump and fire logic.
  The nearest equivalent in the shell is `InputAccum`: a click or key tap shorter than one 16.7 ms tick still reports held for a
  tick and sets its `pressed` edge (unit-tested). I reached that rule independently; the guide's "one pending press slot that
  expires" is the same idea one level up.
- Not used / wrong / missing: platformer specific (rectangles, dash corner correction); the quantitative values are for a 2D game.
- Helpfulness: 1.
- Counterfactual: none.

## free-camera-override--amirmushichge-worm-rider (guides/camera/free-camera-override)
- Used for: F2 free camera (`freecam.rs`, `Game::toggle_free_cam`, `Game::frame`).
- Adopted: "the override is the last writer of the view pose", "keep updating the world and replace only the render view",
  "restore input routing on exit" (the sim gets neutral input while the free camera flies; the viewmodel is hidden), pitch clamp
  so the right vector never flips.
- Not used / wrong / missing: its focus / blur remarks are irrelevant here.
- Helpfulness: 3. Short, precise, and matched exactly the behaviour wanted. I would have built the same, but it named the input-routing
  and restore details up front.
- Counterfactual: the same feature, likely forgetting the input routing until a bug showed it.

## named-camera-views--starknightt-ink-flight (guides/camera/named-camera-views)
- Used for: the view table in `scene.rs` / `modes/capture.rs` (`--list-views`, per-view lens, history reset on a cut via `Renderer::reset_history`).
- Adopted: explicit field of view per view, "reject coincident eye and target", reset temporal state when cutting.
- Helpfulness: 2. Wave 2 already had this pattern in the lab; it confirms it.
- Counterfactual: same.

## deterministic-scene-capture--remorses-castle-valley (guides/save-replay/deterministic-scene-capture)
- Used for: `--capture` and `--script`: one owner of time (`FixedStep::manual`, ticks driven by the script), the same update path as
  real play ("pass a chosen interval through the same update path"), render only after state and camera are final, and print the
  authoritative tick count with the image (`script ran N ticks (sim tick M)`).
- Not used / wrong / missing: nothing about effects history; we run N converge frames with the camera held still for TAA.
- Helpfulness: 3. It made me run the real sim for gameplay captures instead of posing objects by hand, which is why the firefight
  and explosion captures exercise real code.
- Counterfactual: I would have set poses by hand for weapon shots and missed sim/shell integration bugs (for example the weapon switch
  timing the shell had to match).

## seeded-scenario-replay--kevintngo-hollowcore (guides/save-replay/seeded-scenario-replay) (index entry only)
- Opened only as a title and summary in INDEX.md (seeded start state advanced by scripted inputs). I named the idea in `script.rs`
  but did not read the guide. Helpfulness: not rated.

## External references

## docs/references/gameplay-ai-feel-level.md, Brief 3.2 (procedural first-person viewmodel animation) and 3.3 (camera feel)
- Used for: `spring.rs` (critical, under- and over-damped closed forms, the `omega = 2 ln2 / h` relation), `viewmodel.rs` (layer
  list: turn sway and rotational lag, bob phased by distance walked, breathing, jump and landing dip, per-shot kick, ADS, keyed
  reload timeline, switch pose, wall retraction), `camera_fx.rs` (trauma squared, event table, FOV effects, strafe roll, landing dip),
  and the per-weapon kick numbers in `kick_profile`.
- Adopted: the frame-rate-independence test (one 1/30 step equals two 1/60 steps, `spring::tests`), the bounded-offset invariant over
  a 60 s random run (`viewmodel::tests`), "reduced-motion preset yields exactly zero", continuity bound per tick, the rule "springs run
  in the 60 Hz tick and are interpolated", the rifle reload timeline (0.125 / 0.275 / 0.45 / 0.625 / 0.775 of the duration), wall
  retraction numbers (12 cm back, 20 degrees up, 8 degrees roll, 2 cm dead band).
- Not used / wrong / missing: the doc's "the rifle is far too large and close" remark was right and I changed hip pose and the
  viewmodel field of view (66 degrees) because of it. Its amplitudes are labelled "our judgement"; the walk bob (0.7 cm) and sway are
  tuned by reasoning only, not by feel, because nobody can play this build here. It says the wall probe is a sphere cast; the snapshot
  has no geometry so the shell ray-tests the level's static colliders (probe.rs), which ignores dynamic props.
- Helpfulness: 5. The exact formulas, amplitudes, constants and test recipes let me write all of the feel code and its tests in one pass.
  Without it I would have guessed amplitudes and skipped the invariants.
- Counterfactual: a similar structure from general knowledge, but with ad-hoc springs, no closed forms, no event table, no bounded-offset test.

## docs/references/gameplay-ai-feel-level.md, Brief 3.1 (weapon feel)
- Used for: the per-weapon kick character (light fast rifle, heavy ringing scattergun and launcher), the "camera-origin ray, muzzle-origin
  visual" split, which is why the shell moves the effect origin to the viewmodel's muzzle (`Game::align_effects`).
- Helpfulness: 3.

## What no guide covered (all of it needed, all of it written from general knowledge)
- Mouse look latency under fixed-step interpolation. The interpolated picture is one tick behind real time, which delays mouse look by
  up to 16.7 ms plus the frame time. I added the "late look" correction (`interp::late_look`): view = interpolated sim angle +
  (1 - alpha) of the look the latest tick consumed + mouse motion not yet seen by any tick. Measured by `--selftest`: view lags the mouse by
  12.6 ms mean (15.7 ms max) with plain interpolation at 144 fps, and by about 0 to 2 ms with the correction (the remainder is the sim's own
  recoil punch drifting inside the reported yaw).
- Sub-tick input: taps shorter than a tick, held-key reset on focus loss, wheel accumulation for trackpads.
- Viewmodel rendering: own FOV (66 versus the world 75), compressed depth, and the consequence that the barrel tip is somewhere else on
  screen than where the sim thinks the muzzle is. Effects are moved to the on-screen muzzle (`viewmodel_point_to_world_camera_space`);
  the sim's own point was 0.47 m away, mostly in depth.
- Importing a 2048 px unique texture set into a renderer whose material textures are 512 px tiling arrays: a second ("hero") set of
  arrays (16.8 MB for one weapon, versus about 1 MB for a layer of the 512 px tiling set; a 512 round trip of the rifle's maps measures 32 / 29 / 27 dB PSNR, visibly soft) and a flat shared layer for factor-only materials.
- Engine without transparency and a scope: the optic is split out of the mesh by connected components and hidden while aiming.
- GPU timing on a shared laptop: benches vary 2 to 3 times with desktop load; A/B and best-of-N are the only honest numbers.
- winit 0.30 specifics (cursor grab fallback Locked then Confined, `DeviceEvent::MouseMotion` for raw deltas, resumed-before-window).
- Verifying a windowed loop without a window: the synthetic-clock `--selftest` mode.
