# W3c: the rifle, third pass. Mount a holographic sight and aim through it

Read `AGENTS.md`, `docs/WAVE4.md`, `docs/wave4/W3-weapon.md`, `docs/wave4/W3b-weapon-rework.md` and
`docs/guide-notes/wave4-W3.md` (both passes) first, then `crates/kestrel/src/assets.rs`, `viewmodel.rs`,
`vx9_anim.rs`. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Why

The second pass found that the rifle's rear iron sight is a solid plate with no opening, so aiming down the iron
sights cannot work. The rifle kit includes optics. This task mounts one and makes aiming work through it.

## What is in the workspace (use only these)

`R/assets/weapons/vx9_attachments/`:
- `hx2_low.glb`: the "HX-2 holographic" sight, 1,458 triangles. Parts: `body`, `window_rear`, `window_front`
  (both role "glass", 12 triangles each) and others listed in `attach_parts.json` under `hx2`.
- `attach_parts.json`: for `hx2`: `parts` (pivot, role, motion) and `sockets` in the optic's own frame (+X right,
  +Y up, -Z forward, metres): `Mount` (0, 0, 0), `Ocular` (0, 0.033, 0.0512), `Reticle` (0, 0.033, 0),
  `Objective` (0, 0.033, -0.0512).
- `tex/vx9_albedo.png`, `vx9_normal.png`, `vx9_orm.png`: one 4096 px texture set shared by all attachments.
- `optics/hx2_optic.tres` (a text file from another engine; read it as data only): mounts on the rifle socket
  `OpticMount2`; `lens_radius_m = 0.0155`; `eye_relief_m = 0.28`; `optical_axis_height_m = 0.033`;
  `reticle_color = (1, 0.1, 0.06)`; reticle "holo_65_1": a ring of 65 arc-minutes diameter with a 1 arc-minute
  centre dot.
- The rifle's sockets `OpticMount` and `OpticMount2` are in `R/assets/weapons/vx9_next/vx9_parts.json`.

## Files

You own: `crates/kestrel/src/viewmodel.rs`, `crates/kestrel/src/assets.rs`, `crates/kestrel/src/vx9_anim.rs`,
`crates/kestrel/src/optic.rs` (new). Shared files you may add lines to, each marked `// W4-W3c`:
`crates/kestrel/src/main.rs` (one `mod optic;` line), `crates/kestrel/src/game.rs` and
`crates/kestrel/src/modes/mod.rs` (only lines that load the rifle or call the viewmodel; there you may change a
line whose call arguments changed), `crates/kestrel/src/script.rs` (new entries only). `kestrel_proto` is frozen.
Do not edit `kestrel_present` (the HUD) or `kiln_render`.

## What to build

1. **Load and mount.** Load `hx2_low.glb` with the attachment texture set (downsampled to the renderer's hero
   limit exactly as the rifle's set is; report texture memory before and after, growth at most 18 MB). Place the
   optic so its `Mount` socket sits on the rifle's `OpticMount2` socket, axes aligned. Merge its opaque parts
   into one mesh (one extra instance). If any optic file is missing, the rifle loads without an optic and behaves
   as it does today.
2. **Glass.** The renderer draws opaque surfaces only. Do not draw the two `window_*` glass parts at all.
3. **Fold the iron sights.** With an optic mounted, the rear flip sight stays folded at all times (undo the second
   pass's "flip up while aiming" rotation when an optic is present).
4. **Aimed pose.** With `aim_blend` = 1 the optic's `Reticle` socket is on the view axis and the eye is on the
   optical axis `eye_relief` behind the `Ocular` socket. Use 0.16 m instead of the file's 0.28 m if 0.28 m fails
   criterion D4 below; report which value you used and why.
5. **Reticle.** Draw the holographic reticle as an unlit, emissive piece of geometry (look at how the old rifle's
   emissive lens parts and the `emissive` field of `VmPart` / `InstanceFlags` work in `assets.rs` and
   `viewmodel.rs`): a thin ring of 65 arc-minutes angular diameter and a centre dot of 2 arc-minutes (1 is below a
   pixel), colour (1, 0.1, 0.06), placed at the `Reticle` socket and sized so those ANGLES are correct as seen
   from the aimed eye position. Build the ring as a flat mesh in code (64 segments). It is visible only when
   `aim_blend` is above 0.6 and only when the eye is within the optic's eye box: fade it out as the reticle's
   screen position moves away from the view axis by more than the window radius. Its brightness must not depend
   on scene lighting, and it must not be blurred by weapon sway: it stays on the view axis (that is how a
   holographic sight behaves: the reticle appears at infinity).

## Acceptance (tests in `crates/kestrel`, using the second pass's view-matrix helper and `kiln_trace`)

D1. Mounted: the optic's `Mount` socket coincides with the rifle's `OpticMount2` socket within 0.1 mm at rest and
    in every sample of both reload clips (it moves with the rifle).
D2. Aimed: the `Reticle` socket's view-space `|x|`, `|y|` are below 0.2 mm; `Ocular` is `eye_relief` (the value you
    chose) in front of the eye within 2 mm.
D3. Clear view through the window: 25 rays from the eye through a 5 x 5 grid covering 70 percent of the window's
    radius (at the `Reticle` plane) hit no geometry of the rifle or the optic.
D4. The view is not crowded: of a 40 x 25 grid of rays over the whole screen, at most 34 percent hit the rifle or
    optic, and none of the rays through screen positions `(x, y)` with `x` in {-0.9, -0.5, 0.5, 0.9} and `y` in
    {0.3, 0.6, 0.9} hit anything. Nothing has a view-space `z` above -0.05 (hide parts that would poke through
    the camera while `aim_blend` is above 0.5, and list them).
D5. Reticle geometry: the ring's angular diameter from the eye is 65 arc-minutes within 3 percent, its line width
    is between 1.5 and 3 arc-minutes, the dot is 2 arc-minutes within 20 percent.
D6. Hip pose unchanged (the recorded hip root matrix from the second pass still matches), reload criteria A1 to A7
    of the second pass still pass with the optic mounted, rifle instance count at rest is at most 16.
D7. Fallback: with the optic files absent the rifle loads, all earlier tests pass, and the aimed pose is the one
    used before this task.
D8. `nice -n 10 cargo test --release -p kestrel` passes (81 existing tests plus yours);
    `flock R/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --selftest` exits 0.

Pictures at 1600x1000 into `R/captures/w4-W3c/`: `idle`, `ads`, `fire_rifle` at 3 ticks, `reload_empty` at 6
ticks, and `ads` at `--time-of-day 23`. For `ads` also render with `--no-viewmodel` into
`/data/kestrel-scratch/w4-W3c/` and report: the share of differing pixels; the colour of the screen-centre pixel
(it must be red-dominant: red above 180/255 and at least twice the green); whether the pixel 30 pixels above the
centre is unchanged from the no-viewmodel picture within 6/255.

You probably cannot view images: say so once, never describe how a picture looks.

## Out of scope

Other optics, magnification, hands, hiding the HUD crosshair (it belongs to another crate: list it under
"Changes needed in files I do not own"), suppressors, lights, lasers.
