# Deep Research: Realistic, Multi-Biome & Optimized Foliage and Rocks for Nocturne

Prepared 15 Dec 2026 before starting any foliage/rock implementation.

## 1. What Blueprint Bin already gives us (`library/guides/vegetation/`)

Blueprint Bin has **four dedicated vegetation guides** covering the full runtime & baking stack:

| Guide | Reference | Technique | Best fit in Nocturne |
|---|---|---|---|
| `grass-rendering--brunosimon-folio-2025.md` | `brunosimon/folio-2025` (MIT) | **Toroidally wrapped GPU grass buffer**: fixed anchor grid wrapped modulo `S` around the camera (`c + mod(p - c + S/2, S) - S/2`); zero CPU buffer uploads on movement; terrain height/density/color + dual-wave wind sampled in shader | Core foundation for runtime GPU grass & ground cover |
| `procedural-scatter--hungryproton-scatter.md` | `HungryProton/scatter` (MIT) | **Seeded Poisson disk scatter + neighbor grid + optional GPU relaxation** over bounded domains with slope/height/exclusion predicates | Tile-streamed deterministic placement of trees, shrubs, cacti, boulders on each 128 m terrain tile |
| `procedural-tree-growth--samg-coder-procthreetree.md` | `SamG-Coder/ProcThreeTree` (MIT) | **Seed-isolated branch + leaf procedural growth**: separate structure vs leaf RNG streams, golden-angle phyllotaxis (`2.39996 rad`), branch wind anchors | Understanding how exported trees carry `_WIND` and LOD structure (no need to reimplement 1,444 species in Rust) |
| `tree-impostor-capture--samg-coder-procthreetree.md` | `SamG-Coder/ProcThreeTree` (MIT) | **Hemisphere octahedral impostor capture**: `g × g` directional atlas (5×5 or 8×8, albedo + normal + depth, ~12.5 MiB/species), half-texel inset, camera-direction view blend | Distant forest & mountain trees (>150–250 m) at 1 quad per tree |

Plus `library/guides/run-fast/culling/` and `multi-draw-batching/` for GPU compute frustum + Hi-Z occlusion culling and indirect drawing.

---

## 2. Cutting-edge open-source tools & pipelines (web + local audit)

### A. Major finding about the tool we ALREADY have (`ProcThreeTree` / TreeGen Studio, MIT)
From inspecting `/data/kestrel-scratch/w4-W7/list.jsonl` (already cloned & proven offline headless via `tools/treegen_export.mjs` in Wave 4):
**It is NOT only for trees!** Its offline catalog holds **1,444 species across 30 families** covering every biome we need:
- **Desert / Oasis:** 19 cacti (*Saguaro, Organ Pipe, Golden Barrel, Prickly Pear*), 51 succulents (*Agave, Aloe, Century Plant*), 5 desert scrub (*Saltbush, Emu Bush*), 181 shrubs (*Creosote Bush*), Date Palms, Red Sandstone rocks.
- **Forest:** 686 trees (*English Oak, Silver Birch, Red Maple...*), 16 ferns (*Western Sword Fern, Ostrich Fern*), 16 fungi (*Porcini, Chanterelle, Morel*), 14 fallen logs & stumps (*Mossy Fallen Timber, Hollow Log*), 6 climbers (*Ivy, Liana*), 5 mosses.
- **Mountains / Alpine:** Conifers (*Blue Spruce, Scots Pine*), 37 arctic/alpine herbs (*Arctic Willow, Mountain Avens, Saxifrage*), 4 lichens (*Reindeer Lichen*), 25 rocks (*Granite Boulder, Columnar Basalt, Banded Gneiss, Limestone Outcrop*).
- **Grassland:** 93 grasses (*Blue Grama, Blue Fescue, Kangaroo Grass, Feather Grass*), 92 wildflowers (*Oxeye Daisy, Poppy, Lupine, Cornflower*).
- **River / Lake / Coast:** 20 aquatic plants (*Broadleaf Cattail, Water Lily*), 9 marsh reeds/sedges (*Papyrus, Soft Rush*), 8 shore shells, 4 marine kelp.
- Exports `.glb` + separate LOD meshes + `_WIND` vertex weights + leaf transform data, deterministically and completely offline.

### B. Complementary cutting-edge open-source tools (2024–2026)

| Tool / Project | Licence | What it excels at | Fit for Nocturne |
|---|---|---|---|
| **`reed-soul/SeedRock`** (WebGPU / Three.js) | Open source | Dedicated procedural rock & cliff generator with **hydraulic/thermal erosion, edge-wear PBR maps, slope-driven moss/snow masks, automatic LODs, impostor baking, and glTF export** | Strong candidate to trial for cliff walls & biome-matched boulders alongside Poly Haven |
| **Poly Haven** (already integrated via `tools/fetch_polyhaven.py`) | CC0 | Real **photogrammetry-scanned** boulders, cliffs, mossy rocks, and 57+ hero plants | Unbeatable close-up photorealism for hero boulders, cliff faces, and key ground cover |
| **Princeton `Infinigen`** (Blender Python) | BSD-3-Clause | 100% procedural natural world/botanical/geological factory (cacti, rocks, ferns, moss, coral, trees) exporting PBR meshes | Heavy offline factory (requires Blender); useful later if we need exotic/alien biomes not in `ProcThreeTree` |
| **`marcueberall/blender.cliffgenerator`** | GPL-3.0 (tool only; exported meshes are yours) | Blender Geometry Nodes modular cliff & macro/micro rock scattering toolkit | Good offline option for large cliff kits if `SeedRock` + Poly Haven aren't enough |
| **`SkyeShark/SeedThree` / `EZ-Tree`** | MIT | Lightweight Weber-Penn + L-system tree/shrub/succulent WebGPU generator with GLB export | Redundant with `ProcThreeTree` (which has 1,444 species and is already wired), good backup |
| **Runtime GPU Bézier Grass** (*Ghost of Tsushima* GDC + `2Retr0/GodotGrass` + `javimosch/opengrass` + Blueprint Bin `brunosimon/folio-2025`) | MIT / public GDC | **Zero-alpha-overdraw** solid curved 3–7-tri blades constructed on GPU from terrain height/biome/density maps, toroidally wrapped around the camera, wind gusts, character/vehicle trampling trails | **Must-build in Nocturne's engine** — vastly faster and far more realistic than alpha-cutout grass cards on Intel Arc 140V |
| **Nanite / Voxel Foliage (2025–2026 trend)** | Research / UE5 | Replaces distant alpha-cutout leaf cards with micro-clusters or sparse voxels to eliminate overdraw | Heavy complexity for wgpu + integrated GPU; **hemisphere octahedral impostors + compute frustum/Hi-Z culling** give 90% of the win at 10% of the cost and run cleanly on Vulkan/DX12/Metal |

---

## 3. Recommendation: Should we do procedural foliage?

**Recommendation: Hybrid — Runtime Procedural GPU Grass + Data-Driven Streaming Scatter + Offline Procedural/Scanned 3D Flora & Rocks + Engine-Baked Octahedral Impostors.**

Why NOT 100% runtime procedural 3D trees/cacti/rocks in Rust:
- Writing botanically convincing generators in Rust for oaks, pines, palms, saguaros, ferns, fallen mossy logs, and fractured granite cliffs would take months and still look inferior to `ProcThreeTree` (1,444 species) + Poly Haven photogrammetry + `SeedRock`.
- Keeping complex mesh synthesis **offline** (producing versioned `.glb` + `meshopt` LODs + engine-baked octahedral impostors) keeps runtime startup & tile streaming **under 2 ms** on integrated GPUs.

Why YES to **runtime procedural** for three specific layers (all 100% generic engine capabilities — two-part separation!):
1. **Runtime Procedural GPU Grass & Ground Tuft Pass (`nocturne_render`):**
   - Toroidally wrapped around the camera (Blueprint Bin `grass-rendering--brunosimon-folio-2025`), curved multi-segment blades (*Ghost of Tsushima* style, zero alpha-overdraw!), driven by **per-biome `GrassProfile` data** (lush green tall blades in Grassland, sparse dry wheat tufts in Desert, short alpine moss/grass in Mountains, tall reeds along River/Lake banks, suppressed on roads & Proving Ground!).
2. **Runtime Procedural Tile Scatter (`nocturne_foliage` / `nocturne_terrain`):**
   - Nothing stored per instance on disk! Each biome in `TerrainBlueprint` declares a `FoliagePalette` (species asset refs, min/max scale, slope/elevation/moisture rules, Poisson spacing radius, road/water exclusion buffers — Blueprint Bin `procedural-scatter--hungryproton-scatter`).
   - When a 128 m terrain tile streams in on a worker thread, deterministic seeded Poisson scatter generates exact transforms in `< 0.5 ms`!
3. **Engine-Baked Hemisphere Octahedral Impostors + Compute Culling (`nocturne_render`):**
   - Built once per species in `nocturne_render` (Blueprint Bin `tree-impostor-capture--samg-coder-procthreetree`), so 10,000+ forest & alpine trees draw as 1 quad each past ~140 m with smooth cross-fading into 3D LOD meshes up close.
   - Any future game (desert RPG, tropical island, alpine rally, dense jungle) just supplies its own `FoliagePalette` + exported species pack and gets dense, multi-biome, 60 FPS foliage automatically.
