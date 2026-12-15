# W7: can TreeGen Studio (ProcThreeTree) be our plant source? A headless export test

Read `AGENTS.md` and `docs/WAVE4.md` first. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Question this task answers

The engine will need thousands of trees, shrubs and grasses for a 5 x 5 km map. The open-source project
https://github.com/SamG-Coder/ProcThreeTree ("TreeGen Studio", MIT licence) says it generates tree meshes with
detail levels, wind data and impostor atlases and exports GLB / glTF. It runs in a web browser and documents no
command-line generator. We need to know, with evidence: **can an agent with no screen drive it to export plants,
and can our engine load what it exports?** The result is a report, a driver script, and 7 exported plants.
A clear, well-evidenced "no, because ..." is an acceptable result. A vague or optimistic answer is not.

## Network exception (this task only)

1. `git clone --depth 1 https://github.com/SamG-Coder/ProcThreeTree` into `/data/kestrel-scratch/w4-W7/ProcThreeTree`.
2. `npm install puppeteer-core` (exactly this package; it downloads no browser) inside
   `/data/kestrel-scratch/w4-W7/driver/`.
Nothing else. No accounts, logins, keys or payments. Nothing installed system-wide, no `sudo`.
The browser itself must be OFFLINE: start it so that every request that is not a `file://` URL or `data:`/`blob:`
URL is blocked (request interception), and list in the report every URL the page tried to reach. If the tool
cannot work without the network, record exactly which requests it needed and stop.

## Tools on this machine

`/usr/bin/chromium` (use this one), Node 22, Python 3 with Pillow and numpy. Run Chromium headless
(`--headless=new`) with software rendering first, so it does not touch the GPU:
`--use-gl=angle --use-angle=swiftshader --enable-unsafe-swiftshader`. Only if WebGL2 does not work that way, try
hardware rendering, and then EVERY browser run must be wrapped in the GPU lock
(`flock R/target/gpu.lock ...`). One browser at a time, started with `nice -n 10`, always closed when the script
ends (check with `pgrep chromium` that you leave none of yours running; do not kill browsers you did not start).
Use a fresh profile directory under `/data/kestrel-scratch/w4-W7/profile`.

## Files

You own: `R/tools/treegen_export.mjs` (new), `R/assets/plants/**` (new), `crates/kiln_asset/tests/plants.rs`
(new), `crates/kiln_samples/examples/plants_review.rs` (new, self-contained: do not add modules to
`crates/kiln_samples/src/`), `R/docs/wave4/reports/treegen.md` (new). You may not edit anything else. If the
engine cannot load or draw something, that is a FINDING for the report, not something to fix.

## Steps

1. **Read the source before running it.** Read the repository's README and find, in its code, (a) how a plant is
   chosen and generated, (b) the functions behind each export button (GLB, glTF, impostor atlas, wind data, the
   "BlenderCLI" export the README mentions), (c) which licence applies to generated output. Write what you found,
   with file names and function names, in the report.
2. **Driver** `tools/treegen_export.mjs`: `node tools/treegen_export.mjs --plant <name> --out <dir> [--seed N]`.
   It opens the offline page (`TreeGen.html` or what the README names) from the clone, waits until it is ready,
   selects the plant, generates it, and saves every export the tool offers for it (mesh with all detail levels,
   textures, impostor atlas, wind data) into `<dir>`. Prefer calling the page's own JavaScript export functions
   and capturing the bytes (downloads directory via the DevTools protocol, or by intercepting the Blob) over
   simulating mouse clicks. It prints one JSON line: plant, seed, files written with sizes, seconds taken, and
   console errors from the page. `--list` prints the plants the tool offers (names and kinds).
3. **Export 7 plants** for a test map with forest, desert, mountain, river and oasis areas. Choose by name from
   `--list`: one conifer, one broadleaf tree, one palm, one dead or leafless tree, one dry-land shrub, one grass
   or grass clump, one rock. Raw exports go to `/data/kestrel-scratch/w4-W7/exports/<name>/`; the files the engine
   needs go to `R/assets/plants/<name>/` with a `LICENSES.md` (source, generator version or commit, plant name,
   seed, licence of the output as the project states it). `R/assets/plants/` must stay under 120 MB.
   Run the same plant twice with the same seed and report whether the files are byte-identical.
4. **Inspect what came out** (write a small Python or Node script under `/data/kestrel-scratch/w4-W7/`): for
   every GLB / glTF: meshes, triangle count per detail level and how detail levels are represented (separate
   nodes? separate files? an extension?), materials with their `alphaMode`, `alphaCutoff` and `doubleSided`
   values, textures with sizes, vertex attributes present (list every attribute name, including any custom ones
   starting with `_`), extensions used, bounding box in metres, and how wind data is stored. For the impostor
   atlas: image size, how many views, which maps (colour, normal, depth).
5. **Load in the engine**: `crates/kiln_asset/tests/plants.rs` loads each file in `R/assets/plants/` with
   `kiln_asset::load_glb_file` (read `crates/kiln_asset/src/glb.rs` first). A test per plant asserts that it
   loads, has triangles, and has a plausible height (a tree between 2 and 40 m, a shrub or grass between 0.1 and
   3 m, a rock between 0.2 and 6 m). If the loader rejects a file or silently drops data (alpha cut-out, double
   sided, custom attributes, detail levels, extensions), do NOT change the loader: mark that test `#[ignore]` with
   the reason in the attribute, and list every such gap in the report.
6. **Review pictures**: `crates/kiln_samples/examples/plants_review.rs` (headless, under the GPU lock; copy the
   approach of `crates/kiln_samples/examples/render_scene.rs` and its module) renders each plant that loads on a
   flat ground beside a 1.8 m tall, 0.5 m wide box, from two directions, 1600x1000, to
   `R/captures/w4-W7/<name>_0.png` and `_1.png`, and all of them in one row to `lineup.png`. Leaves may come out
   as solid rectangles if the engine has no cut-out transparency: that is expected, record it.
7. **Report** `R/docs/wave4/reports/treegen.md`, with these headings exactly:
   `Verdict` (one of: works headless / works with limits / does not work; 5 lines of evidence),
   `How to run it` (exact commands), `What the tool offers` (counts by kind from `--list`),
   `What the exports contain` (the table from step 4), `Time and size per plant`, `Determinism`,
   `What the engine cannot use yet` (numbered, each with the evidence: for example "leaf material has alphaMode
   MASK, `ImportedMaterial` has no cut-out field"), `Network requests the page attempted`, `Licence of the output`,
   `Problems met`.

## Acceptance

- The report exists with all headings and a verdict backed by command output.
- If the verdict is "works": 7 plants exported and inspected, the driver runs from a clean shell with the command
  in the report, `nice -n 10 cargo test --release -p kiln_asset` passes (ignored tests listed with reasons), and
  the review pictures exist. If the verdict is "does not work": the report shows the exact point of failure
  (error text, the source line involved) and what you tried (at least: software rendering, hardware rendering
  under the GPU lock, calling export functions directly).
- No browser process of yours is left running. Nothing was installed outside `/data/kestrel-scratch/w4-W7/`.

You probably cannot view images: say so once, never describe how a picture looks.

## Out of scope

Changing the engine's loader or renderer, wind animation, impostor rendering, placing plants in a level, any
other plant tool. Do not start them.
