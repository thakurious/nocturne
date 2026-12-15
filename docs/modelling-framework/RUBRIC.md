# Rubric

Two tools in one. The scored rubric is for a vision-capable reviewer comparing renders against a reference.
The numeric checks are for any agent, including one that cannot see images at all. Both are required: the
numeric checks stop an asset shipping while objectively crude, and the rubric stops it shipping while
technically compliant but ugly. Neither alone is sufficient — the VX-9 passed a silhouette score of 0.976 and
was still judged boxy.

## Scores

Each category is scored 0 to 4. An asset passes when its mean is at or above the bar for its class and no
category is below 2.

| Class | Bar (mean) |
|---|---|
| Held weapon, hero prop | 3.5 |
| Machine, vehicle, character kit | 3.0 |
| Building module, large prop | 2.5 |
| Background prop, scatter | 2.0 |

### Silhouette

- 0 — unrecognisable; could be several different objects.
- 1 — recognisable only with the reference beside it.
- 2 — correct object, but the outline is a rectangle with small protrusions.
- 3 — the outline has clear negative space and varying thickness; identifiable at a glance.
- 4 — matches the reference outline closely, including the small asymmetries.

### Proportions

- 0 — a primary dimension is wrong by more than 25%.
- 1 — proportions are in the right direction but visibly off.
- 2 — primary dimensions within 10%, secondary ones guessed.
- 3 — all measured dimensions within 5%.
- 4 — as 3, and the relative visual weight of parts matches the reference.

### Edges and joins

- 0 — razor edges, parts floating or stabbed through each other.
- 1 — uniform small bevel on everything; parts meet flush with no overlap logic.
- 2 — bevels present and varied, but parts still sit on top of each other.
- 3 — radii vary by function, and major joins have seats, rings or overlaps.
- 4 — fillets at the joins, revealed thickness, and no two radii repeated without reason.

### Detail scales

- 0 — one form, no smaller detail.
- 1 — detail at one small size, repeated identically (the rail of identical slots).
- 2 — two scales present.
- 3 — three scales, each roughly 3–10x smaller than the last, with variation within each.
- 4 — as 3, and the smallest scale is carried by textures where geometry would be wasteful.

### Surface

- 0 — flat colour, one roughness.
- 1 — a noise texture with no relation to the form.
- 2 — per-part materials with correct rough ranges but no wear logic.
- 3 — wear follows edges and cavities; materials are distinguishable by eye.
- 4 — as 3, and albedo and roughness sit in measured ranges, with grime, edge wear and clean areas all present.

### Shading

- 0 — broken normals, black faces, obvious smoothing errors.
- 1 — everything smooth-shaded, including large flat panels (the pillow look).
- 2 — flat panels flat, but bevels facet or pinch.
- 3 — broad faces flat, bevel strips smooth, no pinching at corners.
- 4 — as 3, with face-weighted normals so highlight lines run cleanly along edges.

## Short checklist

For a fast review, pass or fail each line. Any failure means the asset goes back to the named stage.

1. Recognisable from its silhouette alone. (A0, A1)
2. At least three different edge radii, spanning 4:1. (A2 or C1)
3. No part floats or intersects; every join has a seat or overlap. (A2 or C4)
4. Detail visible at three sizes. (C5)
5. Large faces are flat-shaded; only bevel strips are smooth. (C2)
6. Normal and occlusion detail present on close-viewed assets. (A4)
7. Materials distinguishable, wear on edges, dirt in crevices. (A5)
8. Texel density consistent within 2:1. (A4)
9. Nothing the reference shows is missing from the model. (A0)

## Numeric checks

These need no vision. They operate on mesh data: vertex positions, face normals, and texture maps as arrays.
Thresholds are starting points (our judgement) and should be tightened once a few assets have passed them.

### Fillet and bevel coverage

For every edge whose adjacent faces meet at more than 50 degrees, measure the radius of the strip of faces
that bridges them (fit a circle to the cross-section). Report the fraction of such edges that have a radius
above 0.3 mm, the number of distinct radii (rounded to 0.1 mm), and the ratio between the largest and the
smallest. Pass: fraction above 0.9, at least 3 distinct radii, ratio at least 4.

### Edge-angle histogram

Compute the dihedral angle of every edge and bin it. A box-built model shows two spikes: near 90 degrees and
near the bevel angle. A well-modelled hard surface shows a spread, because drafted walls, fillets and organic
grips produce many angles. Pass: no single 10-degree bin contains more than 60% of edges. This check catches
"stack of boxes" even when every box is bevelled.

### Detail-scale spectrum

Bucket all connected components and all features (protrusions, holes, slots) by their longest dimension into
octaves: under 4 mm, 4–16 mm, 16–64 mm, 64–256 mm, above 256 mm. Pass: at least three octaves are non-empty,
and the most populated octave holds less than 70% of features. A rail of 42 identical slots fails this by
dominating one octave.

### Normal-map content

Variance of the normal map's xy deviation from flat, and the fraction of pixels where curvature is positive
versus negative. Pass: variance above 0.002, and both signs present at above 5% of pixels. A flat map, or one
that only encodes bevels in a single direction, fails.

### Texel density

For each triangle, texture area in pixels divided by surface area in square metres. Pass: the 90th percentile
is less than twice the 10th percentile, and the median is within 20% of the target for the asset class
(1024 px/m held, 512 px/m near prop, 256 px/m background).

### Material ranges

Mean albedo and mean roughness per material zone, compared against the measured-values table in the materials
brief, section 4.0. Pass: each zone's mean lies inside its documented range. This is the check that catches a
black rifle whose parts are all the same black.

### Triangle budget and degeneracy

Triangle count inside the stated budget, no triangle with area below 1e-8 of the mesh's total, no edge longer
than 5% of the bounding box on a curved surface. Pass or fail, no judgement needed.

### Silhouette deviation, numeric version

Render both the asset and the reference (or the high-poly) as masks from the six cardinal directions by
sampling rays, then compute intersection-over-union per view. Pass: every view above 0.9 and the mean above
0.95. Remember this passed for a boxy rifle before; it is necessary, not sufficient, which is why it does not
stand alone.

## Known ways these checks mislead

- **Silhouette scores reward boxes.** A correct outline with primitive construction scores well. Always pair
  with the edge-angle histogram.
- **Bevel coverage rewards uniform bevelling.** A model with every edge rounded by the same small radius
  passes the fraction test and fails the ratio test. Do not drop the ratio test.
- **Triangle count rewards density, not detail.** A subdivided box has many triangles and no detail. Count is
  a budget, not a target.
- **Normal-map variance rewards noise.** A noise texture scores high. The curvature sign test and the material
  range test exist to catch this; a noisy map with no negative curvature is wear-free noise.
- **Vision-model reviewers flatter.** BlenderGym found that the models used to judge graphics edits are weak
  at exactly this task (S3.2). Treat a high rubric score from an unassisted vision model as a lead, and trust
  it only when the numeric checks agree.
