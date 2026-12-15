# TreeGen Studio (ProcThreeTree) headless plant export test

Date: 15 Dec 2026. Clone: `https://github.com/SamG-Coder/ProcThreeTree` at
`591002a62b6807d3876162e84773770ed8c5f1d5d` (`package.json` version 2.15.0), in
`/data/kestrel-scratch/w4-W7/ProcThreeTree`. Offline page used: the clone's root `index.html`
(26,170,998 bytes), which the README describes as the generated Pages fallback standalone editor.

## Verdict

**works with limits**

- Headless/offline export works: `/usr/bin/chromium` with `--headless=new --use-gl=angle
  --use-angle=swiftshader --enable-unsafe-swiftshader` opened the `file://` page (no screen, no
  hardware GPU, no GPU lock needed), software WebGL2 initialised, and 7 plants exported 14–16
  files each (16 one-click export buttons; 14–16 written, disabled ones skipped) with zero page
  console errors and zero blocked network requests; `--list` returned 1,444 assets.
- The driver runs in a clean Node process from the workspace root (command below): 7 plant runs
  took 6.25–22.44 s each plus one 6.43 s USDZ retry for English Oak; raw exports total 1,140.45 MB
  in `/data/kestrel-scratch/w4-W7/exports/`, and `assets/plants/` is 60.98 MB (under 120 MB).
- The engine loads all 7 exported GLBs: `cargo test --release -p kiln_asset --test plants` passes
  (1 summary test passed, 7 per-plant tests ignored with reasons), and running the ignored tests
  with `-- --ignored` passes 7/7; triangles, parts, materials and heights are in range (trees
  2–40 m, shrub/grass 0.1–3 m, rock 0.2–6 m). `plants_review` rendered 15 PNGs at 1600×1000 with
  `gpu_errors:0` and mean luma 138.52–195.47.
- Limits: the loader silently drops glTF data the exports carry — `alphaMode: "MASK"` with
  `alphaCutoff: 0.43` on leaf/grass materials, `doubleSided: true` on every material, and custom
  vertex attributes `_WIND` and `_YOUNGSKIN`; `.gltf` JSON is not accepted, detail levels are
  separate files with no engine LOD field, and there is no wind/impostor runtime yet.
- Output is geometrically deterministic but not byte-deterministic across every container: main
  `.glb`, `.gltf`, `.obj`, `.ply`, `.stl`, `.ptt` and `.treegen` matched byte-for-byte on repeat
  runs, while ZIP/USDZ timestamps, one LOD2 GLB image-buffer order and 128 bytes of FBX differed.

## How to run it

From the workspace root `R = /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`:

```sh
# Clone and driver dependency already set up under /data/kestrel-scratch/w4-W7/:
#   git clone --depth 1 https://github.com/SamG-Coder/ProcThreeTree /data/kestrel-scratch/w4-W7/ProcThreeTree
#   cd /data/kestrel-scratch/w4-W7/driver && npm install puppeteer-core

# List all assets (1,444 lines of JSON: id, name, kind, botanicalName)
nice -n 10 node tools/treegen_export.mjs --list > /data/kestrel-scratch/w4-W7/list.jsonl

# Export one plant (all one-click export buttons; --variant selects a tree growth form)
nice -n 10 node tools/treegen_export.mjs --plant "Scots Pine" --out /data/kestrel-scratch/w4-W7/exports/scots-pine --seed 101
nice -n 10 node tools/treegen_export.mjs --plant "English Oak" --out /data/kestrel-scratch/w4-W7/exports/english-oak --seed 42
nice -n 10 node tools/treegen_export.mjs --plant "Canary Island Date Palm" --out /data/kestrel-scratch/w4-W7/exports/canary-island-date-palm --seed 77
nice -n 10 node tools/treegen_export.mjs --plant "Silver Birch" --out /data/kestrel-scratch/w4-W7/exports/silver-birch-dead --seed 91 --variant dead
nice -n 10 node tools/treegen_export.mjs --plant "Creosote Bush" --out /data/kestrel-scratch/w4-W7/exports/creosote-bush --seed 23
nice -n 10 node tools/treegen_export.mjs --plant "Blue Grama" --out /data/kestrel-scratch/w4-W7/exports/blue-grama --seed 58
nice -n 10 node tools/treegen_export.mjs --plant "Red Sandstone" --out /data/kestrel-scratch/w4-W7/exports/red-sandstone --seed 34

# Determinism repeat (example: Red Sandstone)
nice -n 10 node tools/treegen_export.mjs --plant "Red Sandstone" --out /data/kestrel-scratch/w4-W7/exports/red-sandstone-repeat --seed 34

# English Oak USDZ retry after the combined run failed reading the USDZ Blob:
nice -n 10 node tools/treegen_export.mjs --plant "English Oak" --out /data/kestrel-scratch/w4-W7/exports/english-oak --seed 42 --actions usdz

# Inspect raw exports
nice -n 10 python3 /data/kestrel-scratch/w4-W7/export_inspect.py

# Engine loading tests and review pictures
nice -n 10 cargo test --release -p kiln_asset --test plants
nice -n 10 cargo test --release -p kiln_asset --test plants -- --ignored
flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p kiln_samples --example plants_review
```

Driver details: it uses `puppeteer-core` from `/data/kestrel-scratch/w4-W7/driver`, Chromium
`/usr/bin/chromium`, a fresh profile under `/data/kestrel-scratch/w4-W7/profile/run-*`, blocks
every request that is not `file:`/`data:`/`blob:`, opens
`file:///data/kestrel-scratch/w4-W7/ProcThreeTree/index.html?species=...&seed=...`, waits for
`window.treeGenStudio` and `#busy` hidden, installs a `URL.createObjectURL` /
`HTMLAnchorElement.click` capture hook, clicks the page's export buttons sequentially, transfers
the captured Blob bytes to disk, closes the browser in `finally`, and prints one JSON line:
`plant`, `seed`, `variant`, `page`, `seconds`, `files` (`name`, `bytes`, `sha256`, `action`,
`seconds`), `skipped`, `failed`, `consoleErrors`, `blockedRequests`. `--actions` restricts the
button list. The undoable dead-tree variant is `--variant dead`; otherwise the recipe is the
page's normal default for that species and seed. Dialog-only exports (`rig`, `roblox`, `sprites`,
and the viewport `snap` PNG) were not scripted; the 16 one-click asset buttons were
`glb, gltf, bundle, maps, atlas, engine, nanite, shaderWind, ptt, leafTransforms, obj, objFile,
fbx, ply, stl, usdz`.

## What the tool offers

### Source reading (step 1)

- **Choosing and generating a plant.** The catalogue is built in `src/catalog.js`
  (`assetCatalog` from `speciesCatalog`, `sceneryCatalog` and `rockCatalog`; indices via
  `findAssets`). The editor `editor/app.js` resolves `?species=...&seed=...` with
  `resolveSpecies`, builds a recipe with `rules()` (`src/rules.js`) and calls `rebuild()` →
  `generate(snapshot)` from `editor/generate.js` (`generator()`). `generator()` runs three
  independent parts (`geometry`, `bark`, `leaf`, keys from `editor/parts.js` `partKey`) in an
  inline worker calling `prepare(part, recipe)`; `prepare` calls `grow(recipe)` (`src/grow.js`)
  and `generateMaps(recipe, part)` (`src/maps.js`). `grow` = `growBase` + optional
  `shadeGeometry`; `growBase` dispatches: `recipe.asset === 'nature'` → `growNature`
  (`src/nature/geometry.js`), rock → `rockGeometry` (`src/rocks/geometry.js`), patch plants
  (`isPatchMesh`) → `patchGrowers` (`growFlowers`, `growCrop`, `growFern`, `growTussock`),
  card plants (`isCard`) → `cardGeometry`/`growCards`, otherwise woody tree/shrub geometry in
  `src/grow.js` (`Batch`, `limb`, seeded `random(p.seed)` / `random(p.seed + 893)`, presets in
  `src/rules.js`). Results wrap into `new ThreeJSTreeGen(recipe, prepared)` (`src/tree.js`),
  which creates the `bark` and `leaf` meshes, sets `DoubleSide` + `alphaTest 0.43` on the leaf
  material, and adds the wind shader (`windShader` in `src/wind.js`) with the `wind` attribute
  added by `leafWind` (`src/leaf-wind.js`).
- **Local scripting interface.** `editor/tools.js` (`studioTools`, `connectStudio`) exposes 19
  tools on `window.treeGenStudio = {list, call}`: `treegen_search`, `treegen_select`,
  `treegen_state`, `treegen_controls`, `treegen_edit`, `treegen_growth`, `treegen_impostor`,
  `treegen_forest`, `treegen_project`, `treegen_lod`, `treegen_history`, `treegen_export`,
  `treegen_preview`, `treegen_wind`, `treegen_grass`, ... `treegen_export` only opens and
  focuses the menu button; it does not download. The page's `download(data, file)` in
  `editor/export.js` creates a Blob URL on an `<a download>` and clicks it, which the driver
  intercepts.
- **Export functions.** `editor/app.js` wires each menu button to:
  - `glb` / `gltf`: `glb(model, binary, collision)` in `editor/export.js`, using Three's
    `GLTFExporter().parseAsync(exportGroup(tree, ...))`; `exportGroup` builds meshes with
    `gltfGeometry` (`editor/model-export.js`), converts materials with `canvasMaterial`, and
    clips vertex colours; `binary=false` is the JSON glTF.
  - `bundle` (LOD bundle): `lodBundle(renderer, tree, atlas, options)` in `editor/export.js` →
    `planTreeLODs`/`createMeshLOD`/`createTreeColliders` (`src/lod.js`, `src/colliders.js`),
    `glb()` per level, `atlasEntries`, `zipSync`.
  - `maps` (PBR textures): `textures(tree)` → `textureEntries` → `canvasFrom`/`png` → ZIP.
  - `atlas` (impostor atlas): `ensureAtlas` (`captureAtlas` → `bakeImpostorAsync` in
    `src/impostor.js`, built on `atlasInfo`, `captureDirection`, `beginBake`) then
    `atlasFiles` → `atlasEntries` (`renderer.readRenderTargetPixels` for `colour.rgba` and
    `surface.rgba`, previews via `canvasFrom`, `atlas.json`); `editor/atlas-maps.js`
    `unpackAtlasMap` adds separate maps only for `channels: 'separate'`.
  - `engine` / `nanite`: `enginePack(tree, settings, windSettings)` in
    `editor/engine-pack.js` → `planTreeLODs`, `createMeshLOD`, `part()` (adds the packed
    `wind` RGBA8 bytes per vertex), `maps()`, `pack('TGE1', header, ...)`; header holds
    `wind`, `materials`, `levels`, `capsules`, `recipe`; nanite uses one full level.
  - `ptt` (BlenderCLI): `ptt(model, profile)` in `editor/engine-pack.js` → `part(...,
    includeWind=false)` and `pack('PTT1', ...)` with `zlibSync`; no wind and no extra LODs.
  - `shaderWind`: `shaderBundle(model, windSettings)` (`editor/shader-export.js`) → ZIP of
    `model.glb` + `wind.js` (`attachTreeWind`) + `README.md`.
  - `leafTransforms`: `leafDocument(tree, options)` (`editor/leaf-files.js`) JSON.
  - `obj`, `objFile`, `fbx`, `ply`, `stl`, `usdz`: `obj`/`objMesh`/`meshFile` in
    `editor/export.js`.
  - `exportCutout()` (`editor/preferences.js`) forces leaf opacity 1 for exports when the
    "force cutout" preference is enabled; default is off (leaf opacity 100% already means
    `MASK` cutout in the glTF exporter).
- **Offline build note.** Root `index.html` is the prebuilt standalone bundle; the source
  `editor/engine-pack.js` wraps the TGE1 body in `zlibSync`, but the built page's TGE1 body is
  uncompressed (verified by byte length; see Problems met). PTT1 is zlib-compressed in both.
- **Licence of generated output.** `LICENSE` is MIT ("MIT License, Copyright (c) 2026
  SamG-Coder and contributors"); the README licence section says code is MIT, the embedded
  English prompt model is Apache 2.0, bundled dependencies keep their own licences, and field
  reference tables (`src/studies/NOTICE.md`) are CC BY 4.0. The project states no separate
  licence for generated meshes/textures; its README says all surfaces are procedural with no
  scanned assets.

### Counts by kind from `--list`

`node tools/treegen_export.mjs --list` printed 1,444 JSON lines (total 1,444; README calls
this 1,365 plant presets + 54 scenery assets + 25 rocks). Counts by `kind`:

| kind | count | kind | count | kind | count |
|---|---:|---|---:|---|---:|
| tree | 686 | shrub | 181 | grass | 93 |
| flower | 92 | succulent | 51 | epiphyte | 38 |
| herb | 37 | tropical | 35 | crop | 32 |
| rock | 25 | aquatic | 20 | cactus | 19 |
| fern | 16 | fungus | 16 | debris | 14 |
| bamboo | 9 | marsh | 9 | berry | 8 |
| shore | 8 | reef | 8 | plantation | 6 |
| ornamental | 6 | carnivorous | 6 | climber | 6 |
| moss | 5 | scrub | 5 | landscaping | 4 |
| marine | 4 | lichen | 4 | liverwort | 1 |

## What the exports contain

All values are from `/data/kestrel-scratch/w4-W7/inspection.json` (generated by
`export_inspect.py` from the raw exports). GLB and glTF carry the same LOD0 geometry and
materials; glTF stores the buffer and all PNGs as base64 `data:` URIs (e.g.
`data:application/octet-stream;base64,...`, `data:image/png;base64,...`), `asset.generator` is
`THREE.GLTFExporter r187`, and both have no `extensionsUsed`/`extensionsRequired` entries.
Each GLB has one node per material part (`bark`/`leaf` or `stone`), no node transforms, and
`mode: 4` triangle primitives.

| Plant (seed) | Meshes/parts | LOD0 / LOD1 / LOD2 / impostor triangles | Materials (`alphaMode`, `alphaCutoff`, `doubleSided`) | Textures (embedded PNG) | Vertex attributes (incl. custom) | Extensions | BBox X×Y×Z m (height) | Wind storage |
|---|---|---|---|---|---|---|---|---|
| Scots Pine (101) | 2 (`bark`,`leaf`) | 143,940 / 35,704 / 17,464 / 2 | bark: `OPAQUE`, –, `true`; leaf: `MASK`, `0.43`, `true` | 8 × 512×512 | `POSITION,NORMAL,COLOR_0,TEXCOORD_0,_YOUNGSKIN`(bark, FLOAT scalar),`_WIND`(leaf, normalized RGBA8 VEC4) | none | 13.48×16.55×13.96 (16.55) | `_WIND` in GLB/glTF; packed wind bytes + settings in `.treegen`; `wind.js` in shader-wind ZIP |
| English Oak (42) | 2 (`bark`,`leaf`) | 216,444 / 52,728 / 24,618 / 2 | bark `OPAQUE` `true`; leaf `MASK` `0.43` `true` | 8 × 512×512 | same as Scots Pine | none | 12.77×10.22×13.04 (10.22) | same as Scots Pine |
| Canary Island Date Palm (77) | 2 (`bark`,`leaf`) | 63,800 / 26,886 / 17,532 / 2 | bark `OPAQUE` `true`; leaf `MASK` `0.43` `true` | 8 × 512×512 | same as Scots Pine | none | 9.94×10.97×10.05 (10.97) | same as Scots Pine |
| Silver Birch, `dead` variant (91) | 1 (`bark`) | 40,364 / 14,210 / 6,266 / 2 | bark `OPAQUE` `true` | 4 × 512×512 | `POSITION,NORMAL,COLOR_0,TEXCOORD_0,_YOUNGSKIN` (no `_WIND`) | none | 5.50×13.81×5.89 (13.81) | `_YOUNGSKIN` only; engine pack carries zeroed wind bytes; `shaderWind` ZIP present |
| Creosote Bush (23) | 2 (`bark`,`leaf`) | 78,556 / 21,338 / 10,520 / 2 | bark `OPAQUE` `true`; leaf `MASK` `0.43` `true` | 8 × 512×512 | same as Scots Pine | none | 1.94×1.23×1.79 (1.23) | same as Scots Pine |
| Blue Grama (58) | 1 (`leaf` card) | 6 / 6 / 4 / 2 | leaf `MASK` `0.43` `true` | 4 × 512×512 | `POSITION,NORMAL,COLOR_0,TEXCOORD_0,_WIND` | none | 0.57×0.48×0.51 (0.48) | same as Scots Pine |
| Red Sandstone (34) | 1 (`stone`) | 23,232 / 6,348 / 1,728 / 2 | stone `OPAQUE` `true` | 4 × 1024×1024 | `POSITION,NORMAL,COLOR_0,TEXCOORD_0` | none | 2.42×1.32×1.53 (1.32) | none; `.treegen` has `wind.rigid:true` |

- **Detail levels:** not a glTF extension and not multiple nodes. The single `.glb`/`.gltf`
  exports only the current profile's first mesh (Full profile = full-detail LOD0). The
  `-lod.zip` bundle holds separate files `LOD0.glb`, `LOD1.glb`, `LOD2.glb` plus `lod.json`
  (`thresholds` per plant: Scots `[63,19,6]`, Oak `[69,20,6]`, Palm `[53,18,6]`, Birch
  `[48,17,6]`, Creosote `[55,18,6]`, Blue Grama `[41,16,6]`, Red Sandstone `[42,16,6]`;
  levels carry `factor`, `triangles`, and final level `impostor: "depth"` pointing at
  `atlas.json`), `recipe.json`, and the atlas files.
- **Impostor atlas (`-atlas.zip`):** every plant exported grid 5 × 5 = 25 views, 192 px per
  tile, total size 960×960 px, system `depth`, origin `bottom-left`, packed channels. Files:
  `atlas.json` (version 1, system, full `settings`, grid, tile, size, radius, center, recipe),
  `colour.rgba` and `surface.rgba` (each 960×960×4 = 3,686,400 bytes), and opaque preview PNGs
  `colour-preview.png` and `surface-preview.png` (960×960). Packed layout from
  `src/shaders.js` (`captureFragment`/`resolveFragment`) and `editor/atlas-maps.js`
  (`unpackAtlasMap`): `colour.rgba` stores sqrt-encoded colour in RGB and coverage in alpha;
  `surface.rgba` stores octahedral normal XY in R,G, depth in B, and roughness in A. Five
  separate maps (`albedo`, `coverage`, `normal`, `depth`, `roughness`) are only exported when
  `channels: 'separate'` is chosen, which was not the default.
- **Wind data:** (1) glTF custom attribute `_WIND` on foliage primitives, normalized RGBA8
  VEC4 per vertex; `src/wind.js`/ZIP README documents it as base-to-tip weight, phase,
  flexibility, span in metres. (2) `.treegen` (`TGE1`) header `wind` settings
  `{strength:0.78,direction:0,flutter:1,flutterHz:0,speed:1,rigid}` plus 4 raw wind bytes per
  vertex in the body for every part/level; `nanite.treegen` is `TGE1` with `nanite:true` and
  one full level. Body compression: actual exported TGE1 bodies are uncompressed raw chunks
  (body length equals expected raw size exactly, e.g. Red Sandstone 13,756,368 bytes) even
  though source `editor/engine-pack.js` passes `zlibSync`; PTT1 bodies are zlib-compressed
  (`0x78 0x5e`, decompress to expected raw size). (3) `-shader-wind.zip` contains `model.glb`,
  `wind.js` (6,394 bytes, `attachTreeWind`/`windShader`) and `README.md`; `model.glb` is
  content-equivalent to the main GLB (occasionally same-size bufferView image order differs).
  PTT1 (`ptt`) header has recipe/profile/parts/stats and no wind bytes, by design.
- **Other exports:** `maps.zip` has `recipe.json` + `<part>-albedo/normal/orm/height.png`
  (4 PNGs plus recipe per material; sizes match the GLB maps); `-obj.zip` has `tree.obj`,
  `tree.mtl`, PNGs and `leaf-opacity.png`; `leafTransforms` JSON (present for all except dead
  birch, rock, Blue Grama where disabled) has keys `version,species,seed,profile,space,units,
  quaternionOrder,sizeOrder,levels`; `obj` and `objFile` are text OBJ, `ply`/`stl`/`fbx` binary,
  `usdz` a zip with `model.usda`, geometry and textures.

## Time and size per plant

Driver wall time (single Node process, Chromium software renderer, all one-click exports) and
sizes; raw exports are in `/data/kestrel-scratch/w4-W7/exports/<name>/`, engine files copied to
`assets/plants/<name>/` are the main GLB plus `LICENSES.md`.

| Plant (asset kind / variant, seed) | Driver time | Files | Raw size | GLB size | LOD0/LOD1/LOD2 tris | Height | Asset GLB copied |
|---|---|---:|---:|---:|---|---:|---:|
| Scots Pine (tree, conifer; 101) | 20.84 s | 16 | 238.98 MB | 12.42 MB | 143,940 / 35,704 / 17,464 | 16.55 m | 12.42 MB |
| English Oak (tree, broadleaf; 42) | 22.44 s for 15 files + 6.43 s USDZ retry | 16 | 358.28 MB | 18.71 MB | 216,444 / 52,728 / 24,618 | 10.22 m | 18.71 MB |
| Canary Island Date Palm (tree, palm; 77) | 16.17 s | 16 | 150.15 MB | 7.57 MB | 63,800 / 26,886 / 17,532 | 10.97 m | 7.57 MB |
| Silver Birch (tree, `dead`; 91) | 9.82 s | 15 | 72.03 MB | 3.77 MB | 40,364 / 14,210 / 6,266 | 13.81 m | 3.77 MB |
| Creosote Bush (shrub; 23) | 14.76 s | 16 | 169.42 MB | 9.06 MB | 78,556 / 21,338 / 10,520 | 1.23 m | 9.06 MB |
| Blue Grama (grass; 58) | 6.25 s | 15 | 21.74 MB | 0.66 MB | 6 / 6 / 4 | 0.48 m | 0.66 MB |
| Red Sandstone (rock; 34) | 12.98 s | 14 | 129.85 MB | 8.79 MB | 23,232 / 6,348 / 1,728 | 1.32 m | 8.79 MB |

Totals: raw exports 1,140.45 MB (1024² bytes, including the English Oak USDZ); `assets/plants/`
60.98 MB of GLB + `LICENSES.md` files. Skipped buttons (recorded in result JSON): `leafTransforms`
disabled for dead Silver Birch, Blue Grama, Red Sandstone; `shaderWind` disabled for Red
Sandstone (rigid). Export button times ranged from <0.1 s (ply/stl/leafTransforms) to ~3.5 s
(bundle/atlas); English Oak took ~1–4 s per large export. No temporary browser files remain
outside scratch.

## Determinism

Same plant and seed run twice into separate directories:

- **Red Sandstone, seed 34:** `red-sandstone` vs `red-sandstone-repeat` (12.98 s second run).
  Byte-identical files: `red-sandstone-34.glb`, `.gltf`, `.obj`, `.ply`, `.stl`, `.ptt`,
  `.treegen`, `-nanite.treegen`. Different files: `-atlas.zip`, `-maps.zip`, `-obj.zip` differ
  only in ZIP entry timestamps (member contents identical); `-lod.zip` differs in `LOD2.glb`:
  same size and same set of `bufferViews`, with two embedded PNG bufferViews (1,901,932 and
  2,736,776 bytes) swapped in order (semantically identical); `-usdz` differs only in ZIP entry
  timestamps (model/geometry/texture bytes identical); `.fbx` has the same size with 128 bytes
  different (two FBX object/property blocks differ from offset 13836 onward).
- **Blue Grama, seed 58:** `blue-grama` vs `blue-grama-repeat`. Byte-identical: `.glb`,
  `.gltf`, `.obj`, `.ply`, `.stl`, `.ptt`, `.treegen`, `-nanite.treegen`. Different: all ZIP
  archives due to entry timestamps; `-shader-wind.zip`'s `model.glb` also has three embedded
  PNG bufferViews permuted (same hashes, same lengths); `.usdz` timestamp-only; `.fbx` same
  128-byte difference.
- **Conclusion:** geometry and numeric data are deterministic; container bytes are not fully
  deterministic because `fflate` ZIP entries carry current time, GLTFExporter can order
  embedded image bufferViews differently when multiple PNGs are written in one export, and FBX
  writes varying object/header bytes. Hash the main GLB (or compare decoded geometry/textures)
  when checking seeds.

## What the engine cannot use yet

1. **Leaf alpha cut-out is dropped.** All foliage/grass materials have `alphaMode: "MASK"` and
   `alphaCutoff: 0.43` (Scots Pine, English Oak, Palm, Creosote Bush, Blue Grama). In
   `crates/kiln_asset/src/glb.rs` the `ImportedMaterial` struct has only `translucent: bool`,
   and `material()` sets `translucent` only for `alphaMode == "BLEND"` or
   `KHR_materials_transmission`; `alphaMode: "MASK"` and `alphaCutoff` are never read, and
   `crates/kiln_render/src/types.rs` `MaterialDesc` has no alpha-test/cutout field. Evidence:
   the loader tests print leaf materials as non-translucent and review renders draw leaf cards
   as opaque surfaces (as expected; I cannot view images, so numeric output only). The per-plant
   tests are marked `#[ignore]` with this reason where applicable.
2. **Double-sided materials are dropped.** Every material in all 7 GLBs sets
   `doubleSided: true` (bark, leaf, stone), while `glb.rs` never reads `doubleSided`,
   `ImportedMaterial` has no such field, and `crates/kiln_asset/README.md` lists "no
   `doubleSided` import". Back faces and intended leaf-card visibility from behind are lost.
3. **Custom vertex attributes are silently dropped.** All foliage GLBs carry `_WIND`
   (normalized `UNSIGNED_BYTE` `VEC4`, one per vertex) and all woody bark GLBs carry
   `_YOUNGSKIN` (`FLOAT` `SCALAR`, one per vertex; source `src/grow.js` `youngSkin` for bark
   shader). `glb.rs` `mesh_primitives()` only reads `POSITION`, `NORMAL`, `TANGENT`,
   `TEXCOORD_0`, `COLOR_0`; any other attribute is ignored without a warning (loaded plants
   have no warnings about `_WIND`/`_YOUNGSKIN`; only bark UV warnings). The engine therefore
   has no leaf wind weights, wind phase/flexibility/span, or young-skin mask; wind animation
   remains out of scope.
4. **Detail levels and impostor atlas are separate files, not importable.** `ImportedModel`
   has no LOD list/level selection, only the exported LOD0 `.glb` loads; the `.treegen` engine
   pack (TGE1: up to 3 levels with `below` thresholds + wind) and `.ptt` (PTT1: one level,
   no wind) are custom binary formats with no reader in `kiln_asset`; the atlas `.rgba` packed
   maps and `atlas.json` have no importer/renderer path (no impostor runtime in scope).
5. **`.gltf` JSON is not supported.** `load_glb_file` accepts binary GLB only (`read_glb`
   checks `glTF` magic and version 2); README feature limits: "Binary glTF 2.0 only; there is
   no separate .gltf + external .bin path." The exported `.gltf` files embed the buffer and
   PNGs as base64 data URIs, so a JSON reader would need data-URI decoding too, which the
   loader only does for images (`uri_bytes`), not buffers.
6. **UV range warnings and engine checks.** `clean_model` warns for bark UVs exceeding 8
   (Scots Pine 2,966; English Oak 1,861; Silver Birch dead 2,218; Creosote Bush 16 vertices)
   but keeps them; no geometry was dropped. Extensions are not a gap here: `extensionsUsed` and
   `extensionsRequired` are absent/empty in all 7 GLB/glTF exports, so the loader is not
   missing any extension data in these files. Textures are PNG and load (albedo/normal/ORM
   present on every material: 512×512 plants, 1024×1024 rock).

## Network requests the page attempted

None. The driver's request interception allowed only `file:`, `data:` and `blob:` URLs and
recorded every other URL; `blockedRequests` was `[]` in every run (`--list`, 7 plant exports,
Red Sandstone repeat, Blue Grama repeat, English Oak 15-file rerun, English Oak USDZ retry) and
`consoleErrors` was `[]` in every run. Chromium was additionally launched with
`--disable-background-networking --disable-component-update --disable-sync` and no accounts,
keys, emails or workspace paths were put in any request because no external request was made.
All page assets (thumbnails, fonts, worker code) are embedded in the single HTML file or
`data:`/`blob:` URLs.

## Licence of the output

The repository's `LICENSE` is the MIT License (`Copyright (c) 2026 SamG-Coder and
contributors`). The README says: "TreeGen Studio and ThreeJSTreeGen code is available under the
MIT License (`LICENSE`)." It does **not** state a separate licence for generated meshes or
textures; it says all surfaces are procedural with no scanned assets. It also notes the
embedded English prompt model is a fine-tuned Google BERT-Tiny under Apache 2.0
(`editor/tree-prompt/LICENSE-2.0.txt`), bundled dependencies retain their own licences, and
field reference tables in `src/studies/NOTICE.md` are CC BY 4.0 (neither the prompt model nor
the study tables are part of the exported GLBs). Each plant directory under
`assets/plants/<name>/` has a `LICENSES.md` recording source repository URL, clone commit
`591002a62b6807d3876162e84773770ed8c5f1d5d`, generator version 2.15.0, plant name/seed/variant,
file name, and this MIT output statement.

## Problems met

- **English Oak USDZ blob read failure on the combined run.** The first full export of
  English Oak wrote 15 files, then failed transferring the 16th (USDZ) Blob with
  `DOMException: NotReadableError: The requested file could not be read` in
  `readBlobToFile` (`Blob.slice(...).arrayBuffer()` in page). Re-running with
  `--actions usdz` alone succeeded: 46,192,073 bytes, 3.42 s, in a 6.43 s process. The cause is
  consistent with memory pressure in the single software-rendered page after ~300 MB of
  exports; a retry or separate process works. The report/JSON records both runs; the driver
  does not auto-retry.
- **Prebuilt page differs from source for TGE1 compression.** Source `editor/engine-pack.js`
  `enginePack` passes `[zlibSync(join(chunks), { level: 3 })]` to `pack('TGE1', ...)`, and
  `docs/engines.md` describes TGE1/PTT1 as compressed streams, but the clone's root
  `index.html` bundle calls `pack('TGE1', ..., chunks)` directly: exported `.treegen` bodies
  are raw uncompressed chunks (length exactly equals the expected raw size for every plant;
  first body bytes are float vertex data, not `0x78`), while PTT1 bodies are zlib
  (`78 5e ...`, decompressing exactly). This is a source-vs-built-page discrepancy; no engine
  change was made, and our inspection accepts either.
- **No `dist/TreeGen.html` build.** The allowed network exception covered only the clone and
  `npm install puppeteer-core` in the driver directory, so `npm ci` / `npm run build` in the
  clone were not run; the clone root `index.html` standalone page was used and worked offline.
- **Raw exports are large.** 1,140.45 MB in scratch for 7 plants (bundles embed LOD0–LOD2
  GLBs each with duplicated 512 px textures); only the 60.98 MB of engine-needed GLBs are in
  `assets/plants/`. ZIP/GLB bundling took ~3.4 s and dominates bundle size.
- **Image review limitation.** I cannot view images: the 15 review PNGs were written at
  1600×1000 (`blue-grama`, `canary-island-date-palm`, `creosote-bush`, `english-oak`,
  `red-sandstone`, `scots-pine`, `silver-birch-dead` `_0.png`/`_1.png`, plus `lineup.png`);
  their numeric checks are non-black mean luma 138.52–195.47 with 0 GPU validation errors, but
  their visual appearance was not inspected and is not described.
- **Leftover browser/process check.** Every driver run closed Chromium in `finally`; after all
  runs `pgrep -a chromium` printed nothing for processes started by this task.
