# W4: engine documentation for AI agents, with a sample crate that proves it

Read `docs/WAVE4.md` first. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Goal

Kiln (the `kiln_*` crates) is an engine meant to be used by AI coding agents to build games. `kestrel*` is the
first game built on it. Today an agent that did not write Kiln cannot use it: there is one architecture document,
one crate README, and no entry point. Write the documentation an outside agent needs, and prove every statement
in it with code that compiles and runs.

The reader is an AI agent with a terminal and no screen, starting with zero knowledge of this workspace. It reads
files in full, follows instructions literally, and cannot ask questions. Write for that reader: exact paths, exact
commands, exact type and function names, no adjectives, no history of how things came to be.

## The rule that matters most: nothing unverified

- Every type, function, field, flag and file path you mention must exist. Before writing a name, find it in the
  source with `grep`. Never write an API from memory or from what would be reasonable.
- Every code block longer than 3 lines must be copied from a file in `crates/kiln_samples/` that compiles and runs
  (below). Under each such block write the path it was copied from.
- Every command you document must have been run by you, and must work as written from `R`.
- If something is missing, awkward or broken in the engine, do NOT paper over it. Record it in the "Gaps" section
  of `docs/ENGINE_GUIDE.md`. An honest list of gaps is one of this task's deliverables.
- Other agents are changing `crates/kiln_render/src/passes/water.rs`, `crates/kiln_render/src/water/`,
  `crates/kiln_fluid/` and `crates/kestrel/src/viewmodel.rs`, `assets.rs`, `vx9_anim.rs` while you work. Do not
  document water, fluid or the rifle's part animation; mention them only as "in progress, see `docs/WAVE4.md`".
  If a build fails because of one of those files, wait 10 minutes and retry (up to 6 times) before reporting it.

## Read first

`docs/ARCHITECTURE.md`, `crates/kiln_render/README.md`, `docs/WAVE3.md` sections 3 and 5, every crate's
`src/lib.rs` and `Cargo.toml`, the `--help` output of `kiln_lab` and `kestrel`
(`nice -n 10 cargo run --release -p kiln_lab -- --help`; same for `-p kestrel`).

## Shared files you may add lines to

None in code. The crate skeleton `crates/kiln_samples/` (`Cargo.toml`, `src/lib.rs`) already exists and is already
listed in `R/Cargo.toml`: do not edit `R/Cargo.toml`. You may not edit any `.rs` file outside `crates/kiln_samples/`. In `crates/kiln_render/README.md` you may only append a section at the end.

## Deliverables

### 1. `R/AGENTS.md` (at most 150 lines) and `R/CLAUDE.md` (one line: `@AGENTS.md`)

The first file any agent reads. Contents, in this order:

1. What this workspace is, in 5 lines: engine crates, game crates, where documentation lives.
2. A table of every crate: name, one-line purpose, engine or game, the crates it depends on.
3. The rules for working here, copied in substance from `docs/WAVE4.md` section 2 (machine courtesy, the GPU lock,
   `--release`, no deleting) and section 3 (conventions).
4. "How to check your work without a screen": the exact commands for unit tests, the headless simulation,
   captures, benchmarks and offline sound, each with what its output looks like and what counts as a failure.
5. "Where to go next": a table mapping a task ("draw something", "add a rigid body", "play a sound", "add an enemy
   behaviour", "import a model", "generate a level", "add a weapon to the game") to the document section and the
   sample that covers it.

### 2. `R/docs/ENGINE_GUIDE.md`: how to build a game with Kiln

One chapter per engine crate (`kiln_core`, `kiln_render`, `kiln_physics`, `kiln_audio`, `kiln_procgen`, `kiln_ai`,
`kiln_asset`) and one chapter "How Kestrel puts them together" (the data flow in `docs/WAVE3.md` section 3:
input, simulation tick, snapshot, presentation, sound). Each engine chapter has exactly these parts:

- **What it does** (3 to 6 lines) and **what it does not do**.
- **The 5 to 12 types and functions you will actually use**, as a table: name, signature copied from the source,
  one line on when to use it.
- **Minimal working example**: copied from `crates/kiln_samples`.
- **Units and conventions** specific to the crate.
- **Costs**: any measured time or memory number you can find in the code comments, `docs/guide-notes/`, or by
  running the crate's own benchmark or example. Give the source of each number. Do not invent numbers.
- **Mistakes that fail silently**: things that compile but give a wrong result (wrong winding order, forgetting
  the GPU lock, light units, calling a function before another). Find these in code comments and in
  `docs/guide-notes/*.md`; cite the file.

Final chapter **Gaps**: a numbered list of what an agent building a different kind of game (say, a driving game
or a top-down game) would find missing or would have to copy out of the `kestrel_*` crates because it is not in
the engine yet. For each: what, where it lives now (file path), and why it matters.

### 3. One `README.md` per crate (14 crates; `kiln_render` already has one)

Each at most 120 lines: purpose; the module list with one line per module; the public entry points (a table as
above); how to run its tests and how long they take; its feature limits. For the six `kestrel*` game crates the
README also says which parts are specific to this game and which are general enough to move into the engine.

### 4. `crates/kiln_samples/`: a new crate of small runnable programs

Its `Cargo.toml` already lists every engine crate and the allowed third-party crates; add no others. Each sample is a
file in `examples/`, under 120 lines, prints one JSON line with its result, and exits with a non-zero code on
failure. Required samples:

| Sample | What it must do |
|---|---|
| `render_scene` | create a headless GPU device, a `Renderer`, upload one mesh and one material, build a `RenderFrame` with a sun, a floor and three objects, render, write a PNG to `/data/kestrel-scratch/w4-W4/render_scene.png` |
| `physics_drop` | create a physics world with a floor and 20 boxes, step 300 ticks, print the final height of each box |
| `audio_offline` | render 2 seconds of sound through the offline audio engine to a WAV file, print its peak and RMS |
| `nav_path` | build a small navigation grid with one obstacle, find a path, print its length |
| `gen_level` | generate the procedural level with a seed, print counts of what it produced; run twice and show the results are identical |
| `load_model` | load `assets/weapons/mk4_pistol/mk4_pistol.glb`, print parts, triangle counts and materials |
| `mini_game` | the smallest complete game loop without a window: fixed 60 Hz ticks of physics, a scripted input, a rendered PNG every 60 ticks (3 images) to `/data/kestrel-scratch/w4-W4/` |

Use only public APIs of the engine crates. If a sample cannot be written without copying code from a `kestrel_*`
crate, write the sample as far as it goes, and record the obstacle in **Gaps**. Add
`crates/kiln_samples/tests/samples.rs` that runs the non-GPU samples' logic and checks their results. GPU samples
are run by hand under the GPU lock:
`flock R/target/gpu.lock nice -n 10 cargo run --release -p kiln_samples --example render_scene`.

### 5. `R/tools/check_docs.py`: a checker (Python 3 standard library only)

Run as `python3 -I tools/check_docs.py` from `R`. It must:

- find every Markdown code span of the form `` `name` `` in `AGENTS.md`, `docs/ENGINE_GUIDE.md` and
  `crates/*/README.md` that appears in the first column of a table under a heading containing "types and
  functions" or "entry points", and verify that `pub fn name`, `pub struct name`, `pub enum name`, `pub trait name`,
  `pub const name` or `pub type name` (after stripping any `Type::` prefix and argument list) exists in that
  crate's `src/`;
- verify that every file path written in backticks that starts with `crates/`, `docs/` or `assets/` exists;
- verify that every code block which is followed by a line `Source: <path>` is contained, line for line, in that file;
- print one line per failure and exit non-zero if there is any.

## Acceptance criteria

1. `python3 -I tools/check_docs.py` exits 0. Paste its output.
2. `nice -n 10 cargo test --release -p kiln_samples` passes; every sample runs and exits 0 (GPU ones under the lock).
   Paste each sample's JSON line.
3. All 14 crates have a README; `AGENTS.md`, `CLAUDE.md`, `docs/ENGINE_GUIDE.md` exist and follow the structure above.
4. The **Gaps** chapter has at least 10 specific entries, each with a file path.
5. No file outside your ownership changed.

## Out of scope

Changing engine or game code, moving code between crates, adding features, designing new APIs, writing about
plans or the roadmap. Document what exists.
