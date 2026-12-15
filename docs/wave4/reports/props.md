# W6 report: scanned props from Poly Haven, fetched, converted, levelled, rendered

Date: 15 Dec 2026. Task: `docs/wave4/W6-props.md`. Workspace `R` =
`/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

I cannot view images. Everything below about the pictures is a number the program printed (pixel counts,
means, bounding boxes), not an impression of how anything looks; the orchestrator reviews the pictures.

## 1. What was built

| Piece | File | State |
|---|---|---|
| Fetch/list/convert tool | `tools/fetch_polyhaven.py` (Python 3 + Pillow) | works for 11 models |
| Converted props | `assets/props/<id>/<id>.glb` + `LICENSES.md`, 11 models | 57.7 MB total |
| Detail levels | `crates/kiln_asset/src/lod.rs`, re-exported from `lib.rs` | `build_lods`, `LodSettings`, `LodLevel` |
| Acceptance tests | `crates/kiln_asset/tests/props.rs` | 8 tests, all pass |
| Review renderer | `crates/kiln_samples/examples/props_review.rs` + `src/props_review.rs` | 57 pictures, `gpu_errors` 0 |
| Pictures | `captures/w4-W6/` | 71 MB, 57 PNG at 1600x1000 |

`meshopt = "0.7"` is the one new dependency (`crates/kiln_asset/Cargo.toml`, marked `# W4-W6`). It built on the
first attempt (meshopt 0.7.0, plus `float-cmp` 0.10.0 as its transitive dependency); no fallback to
full-detail-only was needed. No new dependency was added to `kiln_samples`, so `props_review` uses the
renderer's existing imported ("hero") material path.

`R/Cargo.toml` was not edited. `Cargo.lock` gained the two meshopt rows, which is unavoidable when adding a
dependency and is the only change outside my file list.

## 2. Network use and download total

* HTTPS GET to `api.polyhaven.com` and `dl.polyhaven.org` only, with `User-Agent: kiln-asset-fetch/0.1`.
* The script throttles to one request every 0.55 s (below 2 requests per second) and aborts above 600 MB.
* Requests: 22 API calls (`/assets?t=models` once, `/files/<id>` and `/info/<id>` per model) and 55 file
  downloads (`.gltf`, `.bin`, three 1k JPEGs per model).
* **Total downloaded: 29,664,038 bytes = 29.7 MB** into `/data/kestrel-scratch/w4-W6/raw/` (never into `R`).
  The API's own per-file sizes are stored in each `raw/<id>/info.json`.
* No account, key, login or payment; every file was public. Nothing had to be skipped for access.

`list` prints all 522 models the API has (`python3 -I tools/fetch_polyhaven.py list` → `# 522 models`) and
accepts a filter, e.g. `list crate` → 11 rows with id, triangles, source dimensions in millimetres, categories
and tags. `fetch` skips files that already exist at the size the API declares, so a re-run costs no bandwidth.

## 3. The eleven props and why they were chosen

The target is a dry desert military proving ground. I could not look at thumbnails, so each choice is from the
API's categories, tags, description, dimensions and polygon count: the `namaqualand` collection (the Karoo
desert scan set) for rocks and dry plants, `project_lighthouse` / `smugglers_cove` for military and shipping
props, and only models whose tags say wood/metal/dry/weathered with no moss, snow or greenery.

`source tris` is what is actually in the downloaded glTF; the API's `polycount` field is larger for the
photo-scanned models (Poly Haven's glTF export is decimated), so both numbers are given.

| id | name | authors | why chosen | source tris (API polycount) | size, m (x·y·z) | download |
|---|---|---|---|---|---|---|
| `Barrel_01` | Barrel 01 | Jorge Camacho | tags `barrel, oil, metal, fuel barrel, drum`: red steel oil drum, the classic proving-ground prop | 2,682 (2,682) | 0.563 × 0.880 × 0.563 | 0.69 MB |
| `barrel_03` | Barrel 03 | Serhii Khromov | `industrial, barrel, oil, fuel, painted`: weathered blue painted *steel* drum (Barrel 02 is plastic, so it was rejected) | 1,473 (1,473) | 0.634 × 0.930 × 0.639 | 0.57 MB |
| `wooden_crate_01` | Wooden Crate 01 | James Ray Cock | wooden crate/box with plank and rope handles; weathered wood reads as supply crating | 6,576 (6,576) | 0.825 × 0.350 × 0.409 | 2.28 MB |
| `wooden_crate_02` | Wooden Crate 02 | James Ray Cock, Jurita Burger | second wooden crate, dovetail joins and brass corners, different size and proportions to 01 | 5,176 (5,176) | 0.529 × 0.464 × 1.166 | 2.24 MB |
| `namaqualand_boulder_03` | Namaqualand Boulder 03 | Dario Barresi, Jenelle van Heerden | desert rock scan, tags `karoo, desert, boulder, rough, brown`: no lichen or moss, 3 m wide | 64,826 (121,546) | 2.407 × 1.473 × 3.065 | 3.78 MB |
| `namaqualand_boulder_05` | Namaqualand Boulder 05 | Dario Barresi, Jenelle van Heerden | tags `karoo, desert, dry, rock`: flatter low boulder, different silhouette from 03 | 89,618 (117,622) | 1.364 × 0.538 × 0.748 | 4.70 MB |
| `namaqualand_boulder_06` | Namaqualand Boulder 06 | Greg Zaal, Jenelle van Heerden | tall narrow desert boulder, 1.2 m wide, 0.65 m tall; third shape for scatter variety | 109,114 (204,584) | 0.675 × 0.652 × 1.212 | 5.25 MB |
| `dead_quiver_trunk` | Dead Quiver Trunk | Dario Barresi, James Ray Cock, Rico Cilliers | tags `karoo, dry, dried, dead, decayed, log, trunk`: a 2 m standing dead trunk, the one "dead tree/trunk" | 17,978 (33,706) | 0.306 × 1.994 × 0.268 | 2.27 MB |
| `wild_rooibos_bush` | Wild Rooibos Bush | James Ray Cock, Jenelle van Heerden | tags `karoo, desert, dried, dry, shrub`: dry leafless scrub, works as a dry bush (has alpha-blended cards) | 27,519 (76,521) | 2.279 × 0.541 × 0.843 | 2.46 MB |
| `metal_jerrycan_green` | Metal Jerrycan Green | Ulan Cabanilla | `jerrycan, fuel can, military, petrol, used`: 20 L military jerrycan, first of the "two others" | 9,636 (9,636) | 0.360 × 0.500 × 0.171 | 2.66 MB |
| `metal_toolbox` | Metal Toolbox | Mateusz Sadek | `metal, garage, workshop, storage, rusted`: rusty steel tool box, second of the "two others" | 14,228 (14,228) | 0.400 × 0.305 × 0.271 | 2.75 MB |

Composition against the brief: 2 wooden crates, 2 metal drums, 3 dry desert boulders, 1 dead trunk plus 1 dry
bush, and 2 others (jerrycan, tool box). Nothing is above 400,000 source triangles (largest 204,584 by the
API's count). Every model is in metres with +Y up in its glTF, which is kept unchanged.

## 4. Conversion

`python3 -I tools/fetch_polyhaven.py convert <id>` writes `assets/props/<id>/<id>.glb`: the source geometry,
node transforms and UVs untouched, plus three PNG textures embedded in the binary chunk, and rewrites every
material to point at them:

* image 0 → `baseColorTexture`, sRGB (RGBA when the source uses alpha, RGB otherwise — only the bush needs
  alpha);
* image 1 → `normalTexture` (linear, tangent-space, +Y up);
* image 2 → both `metallicRoughnessTexture` and `occlusionTexture`, so the loader's ORM pack yields
  R = occlusion, G = roughness, B = metallic, A = 128. `metallicFactor` and `roughnessFactor` are set to 1 so
  the map carries the values, and `emissiveFactor` is zeroed (no model has an emissive map).

Poly Haven's 1k glTF textures are **JPEG**; the engine decodes PNG only, so Pillow re-encodes them. That is
the only reason the tool needs Pillow.

Time per model (second run, whole pipeline except the download): 0.33 s to 0.98 s, i.e. 8.9 s for all eleven;
the large boulders convert in 0.60 s while the bush (RGBA) takes 0.33 s.

### Normal-map convention

Poly Haven publishes both conventions in `/files/<id>` (`nor_gl` and `nor_dx` keys). **All eleven glTF
variants reference `nor_gl`** — the `images[].uri` in each downloaded `.gltf` is
`textures/<id>_nor_gl_1k.jpg` — which is the OpenGL convention (+Y up) and therefore exactly what the engine
and `kiln_asset` expect. **No green flip was applied to any of the eleven.** The tool still implements the flip:
if the referenced image is ever `nor_dx`, it inverts the green channel (255 − G) before encoding, and prints
`nor_dx, green flipped` instead of `nor_gl, kept`. That path has not run on real data, because no chosen model
needs it.

## 5. Detail levels

`build_lods` (default `LodSettings`: ratios `[0.5, 0.25, 0.1, 0.04]`, `max_error` 0.02 relative to mesh
extents, `lock_border` false). Level 0 is the input with its indices reordered for the post-transform vertex
cache. Each level simplifies the previous accepted level with `meshopt::simplify_with_update` — the
attribute-aware simplifier — with normal (xyz) and UV attributes weighted 1.0 each so a UV seam or a hard
normal edge is not collapsed across, `ErrorClamped` on, `LockBorder` when `lock_border` is set. The target
triangle count is a fraction of level 0, the error cap is per step, a level that does not shrink by at least
25 % is dropped, and after simplifying the indices are cleaned of degenerate triangles, unused vertices are
removed with `optimize_vertex_fetch` and the order is optimised with `optimize_vertex_cache`.

| id | triangles per level | simplifier error per level (relative) | `build_lods` time, ms | levels |
|---|---|---|---|---|
| `Barrel_01` | 2682 → 1341 → 912 | 0 → 0.01589 → 0.01995 | 3.1 | 3 |
| `barrel_03` | 1473 → 735 | 0 → 0.01612 | 1.3 | 2 |
| `wooden_crate_01` | 6576 → 3288 → 1846 | 0 → 0.00717 → 0.01991 | 6.0 | 3 |
| `wooden_crate_02` | 5176 → 2588 → 1293 | 0 → 0.00498 → 0.01959 | 4.3 | 3 |
| `namaqualand_boulder_03` | 64826 → 32412 → 16206 → 6482 → 2960 | 0 → 0.00263 → 0.00516 → 0.01139 → 0.01990 | 60.8 | 5 |
| `namaqualand_boulder_05` | 89618 → 44808 → 22404 → 8960 → 3788 | 0 → 0.00301 → 0.00569 → 0.01169 → 0.01990 | 83.6 | 5 |
| `namaqualand_boulder_06` | 109114 → 54556 → 27278 → 10910 → 4700 | 0 → 0.00263 → 0.00517 → 0.01138 → 0.01998 | 102.5 | 5 |
| `dead_quiver_trunk` | 17978 → 8988 → 4494 → 1796 → 788 | 0 → 0.00213 → 0.00466 → 0.01087 → 0.01988 | 14.5 | 5 |
| `wild_rooibos_bush` | 27519 → 13758 → 6819 → 2473 → 1088 | 0 → 0.00551 → 0.00756 → 0.00976 → 0.00993 | 18.8 | 5 |
| `metal_jerrycan_green` | 9636 → 4817 → 2409 → 1553 | 0 → 0.00284 → 0.01050 → 0.01992 | 9.1 | 4 |
| `metal_toolbox` | 14228 → 7114 → 3555 → 2286 | 0 → 0.00097 → 0.00423 → 0.01999 | 12.4 | 4 |

Total `build_lods` for all eleven: 317 ms. Ratios that the 2 % error cap stops (the 0.1 and 0.04 ratios on the
barrels, crates and the bush) simply end the chain: for `barrel_03` the first level already spends 0.016 of the
0.02 budget, so no coarser level was accepted.

### Measured surface distance to the original (acceptance criterion 4)

For every prop, every level and a sample of up to 2,000 vertices: distance from each vertex of the level to the
nearest point of level 0's surface, exact point-to-triangle distance through a uniform grid (the same scheme as
`crates/kiln_render/src/lod.rs`), reported as the largest distance and as a share of the prop's largest
dimension. Worst case over all props and levels: **0.0074 m on a 0.400 m tool box = 0.74 %**, well inside the
3 % limit. Range over all levels: 0.00 % to 0.74 %; typical levels grow 0.1 % → 0.5 % from LOD 1 to the last
level. (The bush's foliage cards report 0.00 % because collapsing within a flat card leaves every vertex on the
original card surfaces.)

## 6. Review pictures

`flock R/target/gpu.lock nice -n 10 cargo run --release -p kiln_samples --example props_review` — exits 0 in
**32.4 s** wall (101 renders + readback, Intel Arc 140V "Intel(R) Graphics (LNL)", Vulkan, Mesa).

Settings: 1600 × 1000, `RenderSettings::preset(QualityPreset::High)`, `Environment::at_time(12.0)` (midday),
fixed exposure (`auto_exposure = false`, as captures do; with the meter running the with/without pair would
differ for reasons unrelated to the prop) and film grain off for the same reason. Sun and sky only, no local
lights. Every prop stands on a plain 80 × 80 m ground plate and is placed with its bounding-box minimum on the
floor. The scale box is 0.5 m wide, 1.8 m tall, plain grey, and stands beside the prop *relative to each camera*
(at 90° a fixed world position would put the box in front of the prop — that is how the first run failed).

Files, 57 in `captures/w4-W6/` (73.8 MB of PNG, mean luma 155 to 193, so none is black):

* `sheet_<id>_0.png` … `sheet_<id>_3.png`: four views 90° apart. Camera height 1.6 m. Distance to the prop
  centre 2.5 × the prop's largest dimension. For props under about 0.9 m tall the two rules cannot both hold
  (a 0.4 m box at 1.0 m from the centre is 1.45 m below the camera), so the height is kept and the horizontal
  distance stays at 2.5 sizes, which views those two props (tool box, jerrycan) from above rather than from
  straight above.
* `lods_<id>.png`: the levels side by side, spacing 1.15 × the largest dimension, one camera framing the row.
* `lineup_0.png` (front) and `lineup_1.png` (three-quarter): all eleven props in one row 1.5 m apart with the
  scale box at the left end.

### Pixel-difference check (acceptance criterion 5)

Each sheet view is rendered twice with the identical camera: once with the prop, once with only the ground and
the scale box. Reported per picture: the share of pixels whose peak channel differs by more than 4/255 (any
difference) and by more than 24/255 ("strong", which frame-to-frame dither and temporal antialiasing cannot
produce), the mean sRGB colour of the strongly differing pixels, and their bounding box.

| id | strong share, views 0-3 (%) | mean colour of differing pixels, view 0 | bbox of differing pixels, view 0 (x0,y0,x1,y1) |
|---|---|---|---|
| `Barrel_01` | 6.55 / 7.30 / 7.81 / 7.40 | (126, 45, 33) | 662, 275 → 1324, 728 |
| `barrel_03` | 7.00 / 7.76 / 8.32 / 7.83 | (62, 77, 93) | 654, 275 → 1327, 734 |
| `wooden_crate_01` | 5.23 / 4.75 / 6.11 / 4.75 | (109, 69, 44) | 607, 383 → 1450, 641 |
| `wooden_crate_02` | 3.31 / 4.91 / 3.64 / 4.94 | (109, 71, 48) | 700, 5 → 1323, 678 |
| `namaqualand_boulder_03` | 3.62 / 4.20 / 3.73 / 4.21 | (127, 95, 68) | 0, 253 → 1593, 638 |
| `namaqualand_boulder_05` | 3.40 / 2.77 / 4.04 / 2.70 | (107, 87, 66) | 0, 0 → 1592, 608 |
| `namaqualand_boulder_06` | 3.87 / 5.12 / 3.66 / 5.28 | (120, 91, 66) | 0, 0 → 1599, 688 |
| `dead_quiver_trunk` | 0.80 / 0.91 / 0.85 / 0.89 | (131, 124, 119) | 0, 246 → 1599, 692 |
| `wild_rooibos_bush` | 0.99 / 0.68 / 0.96 / 0.61 | (96, 85, 71) | 33, 107 → 1599, 558 |
| `metal_jerrycan_green` | 2.41 / 1.91 / 2.95 / 2.05 | (57, 52, 40) | 698, 389 → 1389, 681 |
| `metal_toolbox` | 2.39 / 2.35 / 2.42 / 2.35 | (87, 84, 72) | 682, 416 → 1424, 659 |

Every picture is above the 0.5 % floor; the lowest is the dry bush at 0.61 % and the thin 2 m trunk at 0.80 %,
which is what a sparse shrub and a 0.3 m-wide pole cover at that distance. The bounding boxes stay inside the
frame, so nothing is clipped away or off-screen. Draw calls per picture are 16 to 24 (ground, scale box and the
prop's LOD chain share one material).

Wall-clock per picture is not split out; the whole run is 101 renders in 32.4 s, about 0.32 s per render
including readback at 1600 × 1000.

### Material texture layers (the limit, and what was reserved)

* Material slots: `MAX_MATERIALS = 256` (`crates/kiln_render/src/resources.rs`).
* Texture array layers: the tiling arrays are sized `reserve_materials(n) + 1`, rounded up to 8 layers, and the
  array set is capped at `device.limits().max_texture_array_layers.min(257)`. On this adapter
  (`max_texture_array_layers = 256`) the cap is **256 layers**.
* Imported props go to the separate "hero" arrays (`create_imported_material`), one layer per material with at
  least one texture. I called `reserve_hero_materials(11)` up front, so the arrays were allocated once:
  **11 hero layers at 1024 px = 46.1 MB VRAM** (BC7 albedo, BC5 normal, BC7 ORM, mips included;
  `textures_compressed = true`). Ground and scale box are two more materials in the tiling arrays.
* So eleven props use 11 of 256 hero layers and 13 of 256 material slots. One material per prop is enough
  because the converter points every material of a model at the same three maps; the bush's three materials
  would otherwise have burned three layers for identical content.

## 7. Accepting the work

* `nice -n 10 cargo test --release -p kiln_asset`: 35 unit tests + 8 `tests/props.rs` + 5 weapon tests = 48
  passed, 0 failed.
* `flock R/target/gpu.lock nice -n 10 cargo test --release -p kiln_samples`: 5 passed, 0 failed.
* `props_review`: exit 0, `gpu_errors` 0, 57 PNG written.
* `python3 -I tools/check_docs.py`: `check_docs: ok (17 files, 259 table items, 172 paths, 10 sourced code
  blocks)`.

## 8. What went wrong

1. **First `props_review` run failed**: `Barrel_01: sheet 1 differs on only 0.06 % of its pixels`. The scale box
   stood at a fixed world position (+X), so in the +X view it hid the prop. Fixed by placing the box on the
   camera's right vector, so it is beside the prop in every view.
2. **`meshopt` attribute stride is in bytes**, not floats: the crate asserts
   `size_of_val(weights) <= stride`, so a stride of 5 floats panicked. Passing 20 bytes (5 floats) fixed it.
3. **`simplify_with_update` does not shorten the index slice**; it writes over the front and returns the count.
   The first version of `lod.rs` kept the stale tail and produced no levels at all (every candidate looked the
   same size as its input). Fixed by truncating to the returned count.
4. **The first pixel-difference metric counted render noise**: with a 4/255 threshold the differing pixels of a
   small prop spanned the whole frame (temporal antialiasing and dither differ between two renders). Added a
   second, strong threshold (24/255), which is what the table above reports, plus the bounding box of those
   pixels so a mis-framed prop cannot pass unnoticed.
5. **Two test fixtures of mine were wrong**, not the library: the cube's tangents were parallel to its normals
   and the subdivided cube's faces were offset by a unit, so it spanned 1.5 × 2.0 × 1.5 m. Both fixed in
   `tests/props.rs`.
6. **A one-triangle sliver** survived simplification on `metal_toolbox` levels 2 and 3 (area ~1e-11 m²). The
   cleanup threshold in `lod.rs` is now 1e-10, the same number the validity checks call degenerate.

## 9. Not done, or uncertain

* Props are **not** in the game level, not in `kiln_procgen`, and have no collision shapes — out of scope by the
  specification.
* Textures are 1k only, as specified; 2k/4k were not downloaded and VRAM figures would change if they were.
* The bush's foliage is `alphaMode: BLEND` in the source; the renderer draws opaque only, so the bush renders as
  solid cards. Making it read as foliage needs an alpha-test/transparency path, which does not exist yet and is
  not mine to add.
* The role of the source `arm` map as both metallic-roughness and occlusion is right for these eleven (Poly
  Haven's `arm` is R = AO, G = roughness, B = metal), but a future asset with separate AO and MR maps would need
  the tool extended; it refuses rather than guessing.
* The `nor_dx` green flip is implemented but unexercised on real data (no chosen model uses DirectX normals).
* `build_lods` runs on one thread; the three boulders take 60 to 103 ms each, 317 ms for all eleven props. That
  is fine offline; it is not a per-frame cost.
* Pictures are 1600 × 1000 as specified. I cannot see them; the numbers above are the evidence that each prop
  is in frame, on screen, and has real shading, and the orchestrator is the judge of how they look.
