# W6 guide notes: what the guide library gave me

Task: `docs/wave4/W6-props.md`. I read one guide group from `/data/blueprintbin/library` (read-only).

## `/data/blueprintbin/library/guides/run-fast/mesh-lod-virtual-geometry/`

Three variants of the same technique ("Mesh LOD and virtual geometry", goal `run-fast`):

* `mesh-lod-virtual-geometry--zeux-niagara.md` (C++/GLSL, MIT) — packed discrete meshlet LODs, whole-mesh
  levels cooked offline, error stored per level in object-space units.
* `mesh-lod-virtual-geometry--mrdoob-three-js.md` (JavaScript, MIT) — six baked ratios with per-level relative
  errors, GPU cluster selection.
* `mesh-lod-virtual-geometry--bevyengine-bevy.md` (Rust/WESL, Apache-2.0) — border-locked meshlet hierarchy,
  `simplifyWithAttributes` with normal weights and `Sparse | ErrorAbsolute`.

### What I took from it

* **Ratios and error caps per level, not per mesh.** three.js's table (1, 0.55, 0.25, 0.10, 0.04, 0.015 at
  relative errors 0, 0.004, 0.015, 0.05, 0.14, 0.30) confirmed that a 4 % level at a 2 % geometric error budget
  is a sane target, which is what `LodSettings` defaults to.
* **Simplify the last accepted level, target a fraction of the original.** Both three.js and niagara chain
  simplification from the previous level but derive the target count from level 0. I followed that, so a level
  cannot silently target the previous level's count as the two drift apart.
* **Reject a level that barely shrank.** niagara rejects a candidate at `floor(0.85 × current)` and three.js
  retries when more than 85 % of the indices remain. The specification's bar is stricter (a level must be at
  least 25 % smaller), so `build_lods` uses `4 × new ≤ 3 × previous` and drops the rest.
* **Normal and UV weights on the attribute-aware simplifier.** niagara passes three normal weights of 1 with
  `Sparse | ErrorClamped`; bevy passes 0.5. I used weight 1.0 for the three normal components and for the two UV
  components, which keeps UV seams and hard edges from being collapsed across — the property the specification
  asks for ("so UV seams and normals are respected"). `ErrorClamped` comes from niagara and is on; `Sparse` I
  deliberately left off, because each level is compacted before the next one is built, so the index list is
  dense over its vertex buffer and `Sparse` would rescale the error.
* **Level 0 is the base mesh with optimised order, error 0.** All three variants store LOD 0 with zero error;
  `build_lods` does the same after `optimize_vertex_cache`.

### What was missing or wrong for this task

* All three guides build **meshlet/cluster** pipelines with GPU visibility buffers. Nothing in them applies to
  a single whole-mesh LOD chain for a static prop, which is all this task needs; I used only the cooking half
  and ignored clustering, culling and selection (the renderer already selects levels by projected error in
  `crates/kiln_render/src/culling.rs`).
* The guides' error values are **heuristic recurrences** ("a displacement proxy, not meshoptimizer's error
  metric"). niagara says so plainly. I therefore did not trust the simplifier's number as a bound: acceptance
  criterion 4 demanded a real measurement, and `tests/props.rs` measures the exact point-to-triangle distance
  from every sampled simplified vertex to the original surface instead.
* No guidance on **border locking for props**. `lock_border` is exposed but off by default, since a prop is a
  closed surface and locking its topological border would only block simplification of the open meshes Poly
  Haven ships (the bush's cards are open).
* No guidance on **what to do when the error cap is hit before the ratio**. I chose to end the chain there
  rather than retry with a looser cap (three.js's 4× retry would violate `max_error`), and the barrels and
  crates simply have two or three levels.

### Rating

**4 of 5.** The ratios/targets/rejection rules and the attribute-weight approach were directly usable and
saved me from designing a LOD policy; the meshlet half of every guide was irrelevant to a discrete per-mesh
LOD chain, and the error figures are explicitly unproven, so the measurement work was still mine.

## Other guides

None used. `assets/props` conversion and the review renderer were written from `crates/kiln_asset`,
`crates/kiln_render`'s documentation and Poly Haven's API responses; no other library guide covered glTF
import, JPEG → PNG re-encoding or headless capture rigs closely enough to cite.
