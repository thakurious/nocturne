# Guide notes: wave 4 W7 (TreeGen Studio headless export test)

Guides used from `/data/blueprintbin/library/guides/vegetation/`. Both guides pin revision
`b50623b6e55085abba9e2a9d97c7e3e65eb26c4c`; the clone made for this task is release v2.15.0 at
`591002a62b6807d3876162e84773770ed8c5f1d5d`, so cited line numbers have moved slightly.

## /data/blueprintbin/library/guides/vegetation/procedural-tree-growth/procedural-tree-growth--samg-coder-procthreetree.md
- Used for: locating and confirming how TreeGen Studio chooses and grows branches and leaves. The
  guide's stream split (leaf stream seeded with `seed + 893`), the low-discrepancy candidate rank
  `fract(0.754877666 * i)`, the opening rule `rank <= 0.22 + 1.6 * development`, the per-candidate
  seeds `seed + 104729 * (i + 1)` and `+ 893`, and the untiered azimuth step `2.39996` plus offset
  and signed jitter up to `0.44`.
- Matched the source: all of these are present in `src/grow.js` in the clone at `leafRand =
  random(p.seed + 893)` (line 199) and in the branch loop around lines 1687-1695:
  `const rank = (i * 0.754877666) % 1`, `rank > 0.22 + p.development * 1.6`, `random(p.seed +
  104729 * (i + 1))`, `random(p.seed + 104729 * (i + 1) + 893)`, `i * 2.39996 + offset + r() * 0.44`.
  The guide's `leafRand`/`rank` anchors are accurate; only line numbers moved. The guide's warning
  that seed equality alone is not portable across runtimes was relevant because the generator is
  JavaScript and the engine is Rust; we did not port it.
- Missing or wrong: it is a mechanism summary, not an export or editor guide; it says nothing about
  the `editor/generate.js` worker split, `rules()` presets, `patchGrowers`/`cardGeometry` species
  dispatch, or the GLB exporter. Its "minimal shape rule" was not needed because we ran the real
  JavaScript generator headlessly. Nothing in it contradicted the source.
- Helpfulness: 4 (exact enough to confirm the generation streams and locate them in `src/grow.js`
  within a few minutes; we still read the source directly for the export path).

## /data/blueprintbin/library/guides/vegetation/tree-impostor-capture/tree-impostor-capture--samg-coder-procthreetree.md
- Used for: confirming the impostor atlas layout and capture maths before inspecting and exporting
  atlases: hemisphere direction `x=(i+j)/(g-1)-1`, `z=(i-j)/(g-1)`,
  `y=max(0,1-|x|-|z|)`, normalisation and yaw; grids 3 through 13 and tile sizes 32 through 1024,
  with a single-view billboard exception; capture eye at two bounding radii from the shared centre
  and signed Z up for near-vertical views; 8 bytes per atlas pixel persistent cost; colour and
  surface atlases paired.
- Matched the source: `captureDirection`, `atlasInfo`, and the cursor/bake loop in `src/impostor.js`
  (lines 13-38, 40-64 and 140-175 in this clone) implement exactly that direction formula, the
  grid/tile bounds and message, `camera.position = center + d * 2 * radius`, the `Math.abs(d.y) >
  0.99999 ? (0,0,-sign(d.y)) : up` rule, and the 5×5 default grid / 192 px tile yielding 960×960
  atlases (`bytes = size * size * 8`, 3,686,400 bytes per RGBA buffer). `atlas.json` and the
  `colour.rgba` / `surface.rgba` pair match the guide's data contract (plus packed octahedral
  normal, depth and roughness channels in `surface.rgba`).
- Missing or wrong: the guide recommends capturing "one view per frame"; the current async baker
  `bakeImpostorAsync` batches `viewsPerFrame` (default 2) per animation frame, though the cursor
  logic is the same. It does not describe the packed channel encoding (`src/shaders.js`
  `captureFragment`), the opaque preview PNGs, or the optional `channels: 'separate'` five-map
  output. Cited line ranges for `atlasInfo` and `cursor` are from the older revision.
- Helpfulness: 5 (every formula and setting we checked in `src/impostor.js` and in the exported
  atlas metadata matched the guide; no source reading surprises).
