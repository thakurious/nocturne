# Pilot

Three assets, chosen because each one exposes a different failure and a different pipeline. The aim is to
prove the framework on a small scale before applying it anywhere else. Nothing here should be started until
the numeric gates in [RUBRIC.md](RUBRIC.md) have an implementation, because the pilot's whole point is that
success is measured rather than asserted.

## 1. The held rifle — pipeline A

This is the asset viewed closest, and the one where the current result is weakest. Both projects have a
version of it: the Kestrel Range rifle in `kit/weapons.rs` and the stealth-game VX-9, which the asset
pipeline's own notes still describe as boxy even after its textures were finished.

**Steps.**

1. Write the reference sheet. Overall length, barrel diameter, receiver height, rail pitch, grip length and
   five more dimensions, each with a source. Name the materials: parkerised steel, anodised aluminium,
   polymer, rubber. This is a text file and it comes first.
2. Keep the existing model as the blockout. Check its bounding box against the sheet and correct it.
3. Rebuild the receiver, grip, stock and handguard in build123d. Each gets a lofted or swept profile instead
   of stacked boxes, and fillets at three named radii. The optic sits in rings, not on a box. Export a
   tessellated high-poly.
4. Low-poly in Blender at the 30–40k triangle budget, UVs at 1024 texels per metre, then bake normal, ambient
   occlusion and curvature from the high-poly.
5. Texture from the bakes using the measured material ranges.
6. Run every numeric gate. Then have a vision-capable reviewer score the rubric against a photograph.

**Cost.** No cloud compute. One to two working sessions, most of it in the CAD rebuild.

**Done when** fillet coverage, the radius ratio, the edge-angle histogram, texel density and the bake-content
checks all pass, and the rubric mean is at least 3.5 with nothing below 2. A passed silhouette score on its
own does not count — that already happened.

## 2. The walker — pipeline C, with one CAD part

The walker is seen at gameplay distance, so it does not need pipeline A's full treatment, but it is the
clearest demonstration of joints that do not read as mechanical. The code already has tapered legs, pistons
and hip pods; the remaining gap is the logic of the joints.

**Steps.**

1. Apply the six kit changes from the framework, in order: named radii, crease shading, a foot pad replacing
   the cones, a clevis and pin at the knee, a boot on the piston rod, and a check that three detail scales
   exist.
2. Model only the hip joint in build123d — a bearing race with an outer housing and a visible ring of bolts —
   and import it into the assembly. One CAD part is enough to show whether the difference reads.
3. Run the numeric gates. The vision review should look at the joints specifically, at the distance the enemy
   is actually seen.

**Cost.** No cloud compute. Under a day.

**Done when** the detail-scale and edge-angle checks pass, every joint has a part wider than its limb, and
the rubric mean is at least 3.0.

## 3. A stealth-game background prop — pipeline D, then B

Pick a mundane prop that the stealth-game currently builds from scratch and that Poly Haven or ambientCG
already has as a scan: a barrel, a pallet, a folding chair or a crate. Replace the modelled one with the scan,
scaled to the scene's texel density, decimated to budget, with its CC0 licence recorded beside it.

If no suitable scan exists, generate one prop with TRELLIS.2 on Colab instead and clean it up locally. This is
the only pilot step that spends compute, and it spends minutes of it. Skip it if the scan route works.

**Done when** the prop matches its neighbours' texel density and the rubric mean is at least 2.0 — a low bar,
deliberately, because the point is to show that a scan beats a modelled prop at a fraction of the cost.

## What the pilot decides

If asset 1 passes its gates and scores well, pipeline A becomes the default for anything held or hero-scale,
and build123d is adopted. If it passes the gates but still scores badly, the gates are too loose and get
tightened before anything else is built. If asset 2's single CAD hip joint is clearly the best part of the
walker, that argues for moving more hero parts to CAD. If asset 3's scan does not beat the modelled prop, the
assumption behind pipeline D is wrong and should be revisited.

Report the numbers either way. The failure mode this pilot exists to prevent is a verdict of "looks better"
with nothing measured.
