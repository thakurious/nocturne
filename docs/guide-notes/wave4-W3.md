# Wave 4 guide notes: rifle parts and reload (W3)

Area: `crates/kestrel/src/vx9_anim.rs` (new), `crates/kestrel/src/assets.rs`, `crates/kestrel/src/viewmodel.rs`, plus the
new loader helpers in `crates/kiln_asset/src/ops.rs`. Ratings are 1 (no help) to 5 (could build from it directly), honest.
Only guides I opened are listed.

Summary: neither of the two guides named in the specification covers rigid first-person weapon parts, event-timed reload
clips, or the viewmodel renderer. Both are short index pages plus one implementation note each, about character charms
and a 2D platformer controller. The work was driven by `assets/weapons/vx9_next/vx9_parts.json` and `events.json` and by
the existing `spring.rs` / `viewmodel.rs` conventions.

## secondary-motion-springs (guides/animate-characters/secondary-motion-springs/README.md, and its linked note secondary-motion-springs--kevintngo-pocketling2.md)
- Used for: the motion-curve policy of `vx9_anim.rs` only as a sanity check on the spring character: the guide's note
  describes damping by exponentials and fixed-rate sub-stepping for a dangling charm; I used it to confirm that
  hand-driven parts should be eased (smoothstep) and spring-released parts should leave rest with zero speed and arrive
  fast, and that discontinuities (the hidden-magazine swap, the trigger held/released step) need to be explicit rather
  than simulated through.
- Adopted: the distinction between tempered (eased) motion and released spring motion; "reset / make explicit on a
  discontinuity". The actual closed-form easing and the `u^2` spring-release curve are mine (the existing `spring.rs`
  already has the closed-form damped spring, which the viewmodel's whole-gun motion uses).
- Not used / wrong / missing: the note is about a charm swinging on a rotating handheld device (240 Hz sub-stepped
  pendulum with anchor projection and twist). Nothing in it applies to a bolt carrier sliding 95 mm on a fixed clip
  timeline, a magazine swapping meshes while hidden, or per-part hierarchy poses. No parameters transfer.
- Helpfulness: 1. Nothing concrete was taken; the motion shapes came from the event moments and the acceptance limits
  (under 12 mm and 8 degrees per 1/240 s sample).
- Counterfactual: the same function would have been written without it.

## game-feel (guides/controls-feel/game-feel/README.md, and its linked note game-feel--noelfb-celeste.md)
- Used for: nothing in the implementation. Read it because the specification listed it; it is about jump grace, input
  buffers, corner correction and variable jump height in a 2D platformer.
- Adopted: at most the idea of validating on fixed-tick replays ("Replay fixed ticks" in its validation plan), which is
  how the reload clips are sampled (every 1/240 s) and how `script.rs`'s test pins the reload start ticks. The seat-click
  impulse in the viewmodel already existed in wave 3.
- Not used / wrong / missing: no weapon animation, no reload timing, no part transforms. Its input-buffer mechanism is
  unrelated to a reload that is driven by the simulation's own clock.
- Helpfulness: 1. No help for this task.
- Counterfactual: no change.

## Second pass (W3b)

Area: `crates/kestrel/src/assets.rs` (merge static rifle parts), `crates/kestrel/src/viewmodel.rs` (visible reload
track and W3b geometric tests), `crates/kestrel/examples/sight_probe.rs` (new). No new Blueprint Bin guide was opened
in this pass; I relied on the two notes above and on the workspace source (`kiln_trace`, `vx9_parts.json`,
`vx9_low.glb`). Ratings unchanged:

- **secondary-motion-springs**: still 1 for this task. The reload pose uses the crate's existing `smootherstep`
  interpolation; the guide's charm-pendulum note was not needed.
- **game-feel**: still 1 for this task. The fixed-tick sampling check in its validation note ("replay fixed ticks")
  is the only echo: the reload criteria are sampled at 1/60 s through the real `Viewmodel` root and part matrices.

Notes on the work:
- Merge: the single-atlas model lets every non-animated part be baked into one static mesh (`vx9_body`); the 13
  parts that move or hide stay separate instances, so the rifle draws with 14 instances and 31,737 triangles.
- Reload: the pulse rifle now swings up and rolls left (`pitch 35`, `roll 10`, `yaw 35`, `+0.10 m` up) over 0.24 s,
  holds through `mag_seat`, and returns by `bolt_forward` (empty) or the clip end (tactical). The old downward track
  and the two tests that pinned its numbers were updated.
- Aim-down-sights: stopped after the sight probe because the raised `rear_flip_sight` is a solid plate with no
  enclosed hole and no top notch (no ray along the bore passes through it). No fake aperture was added.

## Third pass (W3c)

Area: `crates/kestrel/src/optic.rs` (new), `crates/kestrel/src/assets.rs`, `crates/kestrel/src/viewmodel.rs`,
plus one value passed on the existing viewmodel call in `crates/kestrel/src/game.rs` and one `mod optic;` line in
`crates/kestrel/src/main.rs`. No new Blueprint Bin guide was opened in this pass; I read the two earlier notes and
worked from the workspace source (`assets/weapons/vx9_attachments/*`, `vx9_parts.json`, `kiln_trace`). Ratings
unchanged:

- **secondary-motion-springs**: still 1 for this task. The optic is rigid with the rifle; the reticle is fixed on
  the view axis rather than swaying.
- **game-feel**: still 1 for this task. Fixed-tick sampling from the second pass was reused for D1/D6 reload checks.

Notes on the work:
- Mount: `hx2_low.glb` is loaded with its own copy of the attachment texture set (`vx9_attachments/tex/*`,
  downsampled 4096 -> 2048 with the rifle's 2x2 box filter path). Its 6 opaque parts merge into one mesh in the
  optic frame and are placed on `OpticMount2`; the 2 glass `window_*` parts are skipped. Hero VRAM goes from
  2048 px x1 = 16.8 MB to x2 = 33.6 MB (+16.8 MB, limit +18 MB). With any optic file missing the loader logs one
  line and the rifle loads with its old 14 pieces and old iron-sight ADS pose.
- Eye relief: the file's 0.28 m passes D4 (40x25 grid 5.2 % hit, limit 34 %; no upper-side ray hits; highest
  visible view-space z -0.0952 m, limit -0.05), so 0.16 m was not used. Parts hidden while `aim_blend > 0.5`
  (one merged `vx9_aim_hidden` instance): `stock_slider` and `stock_release_lever` (behind/through the eye at
  0.28 m), `front_sight_post`, and the front-sight housing component of `barrel_assembly` (both stand on the
  optical axis inside the HX-2 window; the rest of the barrel stays in the static body). The rear flip sight is
  baked folded into the body when an optic is mounted; at rest the rifle asset has 16 parts (14 rifle + optic +
  reticle) and 15 instances are drawn (reticle hidden at hip).
- Reticle: built in code as a 64-segment flat ring (centerline 65 arc-min diameter, 1.8 arc-min radial line
  width, so outer 66.8 / inner 63.2 arc-min, mean 65.0) plus a 16-segment dot (2.0 arc-min diameter), placed at
  the `Reticle` socket, material emissive `(1, 0.1, 0.06)` with `InstanceFlags::UNLIT`. Visibility starts above
  `aim_blend` 0.6 and fades over 75..100 % of the lens radius from the actual weapon root (eye box); the drawn
  reticle stays in view space at the reticle-plane distance with zero sway transform and previous transform equal
  to current (no sway motion blur). Because the 2 arc-min dot is about 0.45 px at 1600x1000, the render transform
  adds a sub-pixel snap to the centre pixel sample and cancels the native 8-frame TAA jitter (Halton 2,3) so the
  dot does not fall between samples; the mesh angles stay exact (D5: outer 66.800, inner 63.200, mean 65.000,
  width 1.800, dot 2.000 arc-min). `RETICLE_BRIGHTNESS = 15.5` knits unlit.
- Pictures: `captures/w4-W3c/{idle,ads,ads_night,fire_rifle,reload_empty}/`. ADS vs `--no-viewmodel` (same script,
  1600x1000): 5.000 % differing pixels (>6/255), screen-centre pixel (800,500) = (186, 92, 79) (red > 180 and
  > 2x green: 186 >= 184), pixel 30 above centre differs by max 1/255 (limit 6).
