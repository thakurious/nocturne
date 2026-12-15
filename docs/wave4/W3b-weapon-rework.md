# W3b: the rifle, second pass. Make the reload visible, fix aiming, cut draw calls

Read `AGENTS.md`, `docs/WAVE4.md` and `docs/wave4/W3-weapon.md` first. Then read the first pass's own notes:
`docs/guide-notes/wave4-W3.md`, and the code it produced: `crates/kestrel/src/vx9_anim.rs`,
`crates/kestrel/src/viewmodel.rs`, `crates/kestrel/src/assets.rs`.
`R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## What the review of the first pass found

The first pass (task W3) passed all its numeric tests. The orchestrator then looked at its pictures
(`R/captures/w4-W3/`). Three things are wrong and none of them was covered by a test:

1. **The reload cannot be seen.** During the whole magazine change the rifle is lowered and tilted so that the
   magazine well is below the bottom edge of the screen. The parts move correctly, off screen.
2. **Aiming down the sights is broken.** The eye sits about 0.27 m behind the sights. The rear face of the stock
   fills the bottom third of the screen as a large flat shape, and the raised rear sight is a solid black block
   over the target: the player is not looking through it.
3. **31 separate parts are drawn every frame**, most of which never move. That added 50 draw calls.

Fix these three. Everything else from W3 stays as it is and all of W3's tests must keep passing.

## Files

You own: `crates/kestrel/src/viewmodel.rs`, `crates/kestrel/src/assets.rs`, `crates/kestrel/src/vx9_anim.rs`,
`crates/kestrel/examples/sight_probe.rs` (new). Shared files you may add lines to, each marked `// W4-W3b`:
`crates/kestrel/Cargo.toml` (one line under `[dev-dependencies]`: `kiln_trace = { workspace = true }`; create the
section if it does not exist), `crates/kestrel/src/script.rs` (new entries only), `crates/kestrel/src/game.rs` and
`crates/kestrel/src/modes/mod.rs` (only lines that call the viewmodel or load the rifle; there you may change a
line if a call's arguments changed). Do not edit anything else. `kestrel_proto` is frozen.

`kiln_trace` is a CPU ray tracer in this workspace: `kiln_trace::MeshBvh::build(positions, indices)` and
`.intersect(origin, dir, tmin, tmax)`. Read `crates/kiln_trace/src/lib.rs`. Use it in tests where a criterion
below says "a ray".

## Conventions used below

- **View space**: the camera is at the origin looking down -Z, +X right, +Y up, metres.
- **Screen position** of a view-space point: project it with the same projection the first-person weapon is drawn
  with (find the viewmodel field of view and how `Viewmodel::root` and `instances` build the matrices; use a
  16:10 aspect ratio), giving `x` and `y` from -1 (left, bottom) to +1 (right, top).
- **Gun-local**: +X right, +Y up, -Z muzzle (as in `vx9_parts.json`).
- Write one helper in the tests that returns the view-space matrix of the rifle root and of every part for a given
  `VmPose`, and use it for every criterion below.

## Task 1: a reload the player can see

Replace the pulse rifle's track in `reload_key` (and anything it needs) so that during the magazine change the
rifle is raised and rolled toward the player: the left side of the receiver and the magazine well face the eye,
the muzzle points up and to the left, and the magazine leaves and returns in full view. The rifle returns level
for the bolt release at the end, as now.

Acceptance, tested for BOTH reload kinds, sampling every 1/60 s:

A1. From `mag_release` until `mag_seat`: the `MagWell` socket's screen position has `x` between -0.45 and 0.55
    and `y` between -0.65 and 0.10, and its view-space distance from the eye is between 0.28 and 0.60 m.
A2. From `mag_release` until `mag_out`, and from `mag_insert` until `mag_seat` (the times the magazine is visible
    and moving): all 8 corners of the magazine's bounding box, in its current pose, have screen `x` between -0.97
    and 0.97 and `y` between -0.97 and 0.97, and view-space `z` below -0.12 (in front of the near plane).
A3. During the same times the receiver's left side faces the eye: the gun-local direction -X, taken to view space
    (direction only), has a `z` component of at least +0.35.
A4. During the same times the `Muzzle` socket is on screen (`x`, `y` within -0.97..0.97) and higher on the screen
    than the `MagWell` socket by at least 0.25.
A5. The rifle never jumps: between consecutive 1/60 s samples of the whole clip the root's position changes by
    less than 25 mm and its orientation by less than 9 degrees.
A6. Entering the pose takes between 0.18 and 0.30 s and is finished before `mag_release`. The rifle is back within
    1 mm and 0.2 degrees of its normal hip pose at `bolt_forward` (empty reload) and at the end of the clip (tactical).
A7. No bounding-box corner of any visible rifle part has view-space `z` above -0.06 at any sample of either clip
    (nothing pokes through the camera).

## Task 2: aiming down the iron sights

First find the sight geometry. Write `crates/kestrel/examples/sight_probe.rs`: it loads the new rifle, raises the
rear sight to its extreme pose, and looks along the bore from behind (gun-local +Z toward -Z). It prints (a) a text
picture, 1 character per 0.5 mm, of the area 30 mm around the top of the raised rear sight, `#` where a ray
parallel to the bore hits the rear sight part and `.` where it does not; (b) the same for the front sight post;
(c) the centre and size of the opening in the rear sight you look through (an enclosed hole, or a notch open at
the top), in gun-local X and Y; (d) the gun-local position of the top centre of the front sight post. Put (c) and
(d) in your report. If the rear sight has no opening at all, say so, stop Task 2, and report the text pictures.

Then make the aimed pose (`aim_blend` = 1) satisfy:

B1. The centre of the rear sight's opening is on the view axis: view-space `|x|` and `|y|` below 0.3 mm.
B2. The top centre of the front sight post is on the view axis horizontally (`|x|` below 0.3 mm) and its top is
    at `y` between -0.6 mm and 0.0 mm (the target sits on top of the post).
B3. The rear sight's opening is between 0.065 and 0.090 m in front of the eye.
B4. Clear line of sight: 9 rays from the eye (a 3 x 3 grid spanning 40 percent of the opening's width and height
    at the rear sight's distance, all aimed parallel to the view axis, plus the centre ray raised by 1 mm) hit no
    rifle part between the eye and 0.2 m beyond the front sight. Use `kiln_trace` against the parts' triangles in
    their posed positions.
B5. The stock does not block the view: no triangle of any rifle part is hit by rays from the eye toward the
    screen positions `(x, y)` for `x` in {-0.9, -0.5, 0, 0.5, 0.9} and `y` in {0.2, 0.5, 0.9} (the upper part of
    the screen is free), and at most 30 percent of a 40 x 25 grid of rays covering the whole screen hit the rifle.
    If part of the stock would be inside the near plane or behind the eye, hide exactly those parts while
    `aim_blend` is above 0.5 and list them in the report.
B6. Moving between hip and aimed poses stays smooth (same limits as A5).
B7. Hip-fire pose and every other weapon: unchanged (test that the hip root matrix for the rifle equals the value
    before your change, which you record first).

## Task 3: fewer draw calls

At load, merge every part that has no entry in the animation (never moves and is never hidden) into one mesh, and
keep only moving or hideable parts as separate instances. Merged geometry must be transformed into the common
rifle frame so the picture is unchanged.

C1. At rest the rifle is drawn with at most 14 instances; total triangles drawn are unchanged (31,737).
C2. A capture of `--script idle` after the change differs from one taken before the change (take it first) in
    fewer than 0.2 percent of pixels (threshold 6/255 per channel).

## Checks and pictures

- `nice -n 10 cargo test --release -p kestrel` : all previous tests (75) plus yours pass.
- `flock R/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --selftest` exits 0.
- Pictures at 1600x1000 into `R/captures/w4-W3b/`: `idle`; `ads`; `fire_rifle` at the same 3 ticks as before;
  `reload_empty` and `reload_tactical` at the same ticks as before plus one tick at each of `mag_release`,
  `mag_out`, `mag_insert`, `mag_seat` and (empty only) `bolt_release`. For `ads` also capture with
  `--no-viewmodel` into `/data/kestrel-scratch/w4-W3b/` and report: the share of pixels that differ, whether the
  pixel 8 pixels above the screen centre is unchanged, and whether the pixel 12 pixels below the centre differs.
- Report draw calls from `--bench --seconds 4` before (run it first) and after.

You probably cannot view images: say so once, never describe how a picture looks.

## Out of scope

Hands and arms, optics and other attachments, hiding the HUD crosshair while aiming, shell casings, sounds, the
other four weapons. Do not start them.
