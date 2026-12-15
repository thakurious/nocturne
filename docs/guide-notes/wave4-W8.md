# Guide notes: wave 4 W8 (foliage materials)

I read all four guides under `/data/blueprintbin/library/guides/vegetation/` before building.
None of them covers glTF material import (`alphaMode: MASK`, `alphaCutoff`, `doubleSided`), custom vertex
attributes, cut-out alpha testing, two-sided normal flipping or the mip-scaled alpha cutoff; those parts were
built from the glTF 2.0 specification and the existing `kiln_render` architecture. The guides are listed here
with what they did (or did not) contribute.

## grass-rendering--brunosimon-folio-2025 (vegetation/grass-rendering/grass-rendering--brunosimon-folio-2025.md)
- Used for: orientation only. Its per-triangle blade tip weighting and wind direction/time idea is a
  grass-field system, not the per-vertex wind channel used by the imported plants' `_WIND` attribute.
- Adopted: nothing directly; it reinforced keeping the wind weight at the tip (alpha = 0 at the root) when
  converting `_WIND` in `crates/kiln_asset/src/glb.rs` (`colors[i][3] = weight * flexibility`).
- Not used / wrong / missing: toroidal wrapping, camera-facing blade rotation, terrain hide offsets and
  procedural blade grids are out of scope for this task (no grass fields, no wind animation changes).
- Helpfulness: 1.
- Counterfactual: without it I would have implemented the same weight conversion from the TreeGen `_WIND`
  description; the guide added no loader or material code.

## procedural-scatter--hungryproton-scatter (vegetation/procedural-scatter/procedural-scatter--hungryproton-scatter.md)
- Used for: nothing in this task (placement/scattering is not part of foliage materials).
- Adopted: none.
- Not used / wrong / missing: Poisson sampling, GPU relaxation and placement transforms are irrelevant to
  cut-out/shadow/two-sided material rendering.
- Helpfulness: 0 for this task (read to check for relevant material guidance; none).
- Counterfactual: identical without reading it.

## procedural-tree-growth--samg-coder-procthreetree (vegetation/procedural-tree-growth/procedural-tree-growth--samg-coder-procthreetree.md)
- Used for: background on where the exported plant vertex data and leaf wind attributes come from, and how
  the TreeGen leaf/wind cards are meant to be read. The actual export details came from
  `docs/wave4/reports/treegen.md` and the GLB inspection.
- Adopted: confirmation that leaf cards hold the wind attributes and branches are separate (`bark` / `leaf`
  materials), matching the `has_wind` per-part flag in `crates/kiln_asset/src/glb.rs`.
- Not used / wrong / missing: growth algorithms, seed streams and LOD generation are out of scope.
- Helpfulness: 2.
- Counterfactual: the same loader code; it is context only.

## tree-impostor-capture--samg-coder-procthreetree (vegetation/tree-impostor-capture/tree-impostor-capture--samg-coder-procthreetree.md)
- Used for: nothing in this task (impostors are explicitly out of scope).
- Adopted: none.
- Not used / wrong / missing: hemisphere capture directions, atlas layout and alpha-aware mip notes did not
  apply; the review program renders full meshes directly.
- Helpfulness: 0 for this task (read to confirm nothing there was required for cut-out materials).
- Counterfactual: identical without reading it.

## Needed and not covered by any guide
- Reading glTF `alphaMode`/`alphaCutoff`/`doubleSided` and mapping `BLEND` with an alpha channel to a cut-out
  cutoff; reading normalized RGBA8 `_WIND` and skipping unknown custom attributes once per name.
- Preserving albedo alpha through the renderer's BC7 albedo path (`bcn::MapKind::Albedo` ignores alpha, so
  cut-out materials use a local all-channel BC7 encode in `resources.rs`).
- Mip-scaled alpha cutoff, prepass/shadow cut-out pipelines with a material bind group, per-variant batching,
  and the two-sided transmission term.
