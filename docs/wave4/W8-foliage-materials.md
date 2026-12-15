# W8: foliage materials. Cut-out transparency, two-sided surfaces, wind data from imported plants

Read `AGENTS.md` and `docs/WAVE4.md` first, then `docs/wave4/reports/treegen.md` (sections "What the exports
contain" and "What the engine cannot use yet") and `docs/wave4/reports/props.md`.
`R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Why

Seven generated plants (`R/assets/plants/`) and one scanned bush (`R/assets/props/wild_rooibos_bush/`) load and
draw, but wrongly: leaves are solid rectangles because the engine ignores the texture's alpha, surfaces seen from
behind vanish because back faces are culled, and the per-vertex wind data in the files is thrown away. This task
makes leaves and grass draw correctly. It is the base that all vegetation work builds on.

## Files

You own (may edit freely): in `crates/kiln_asset`: `src/glb.rs`, `tests/plants.rs`, and a new `tests/foliage.rs`;
in `crates/kiln_render`: `src/passes/prepass.rs`, `src/passes/shadows.rs`, `src/passes/forward.rs`,
`src/shaders/prepass.wgsl`, `src/shaders/shadow_depth.wgsl`, `src/shaders/forward.wgsl`,
`src/shaders/material_textures.wgsl`, `src/culling.rs`, `src/resources.rs`, and a new `tests/foliage.rs`;
`crates/kiln_samples/examples/plants_review.rs`.
Shared files you may add lines to, each marked `// W4-W8`: `crates/kiln_render/src/types.rs` (new fields with
defaults, new flags), `crates/kiln_render/src/shader.rs` (shader variant list), `crates/kiln_asset/src/lib.rs`.
You may NOT edit: `crates/kiln_render/src/renderer.rs`, `layouts.rs`, `globals.rs`, `lighting.rs`,
`src/shaders/ambient.wgsl`, `lighting_bindings.wgsl`, `shadow_sampling.wgsl`, `common.wgsl`, any water file, any
file in `passes/` not listed above. The lighting owner is editing those at the same time. If you believe one of
them must change, stop and report the exact change needed instead.

Every existing construction of a struct you add a field to must keep compiling: give new fields defaults through
`Default` or constructor functions, and if a struct is built with a literal elsewhere (other crates do this), add
the field there too with the default value and mark the line `// W4-W8`. Find them with `grep` first.

## Part 1: the loader (`crates/kiln_asset/src/glb.rs`)

- `ImportedMaterial` gains `alpha_cutoff: Option<f32>` (`Some(c)` when the glTF material has `alphaMode` `MASK`,
  with its `alphaCutoff`, default 0.5; `Some(0.5)` also for `alphaMode` `BLEND` on a material whose base colour
  texture has an alpha channel, because the engine has no blending for meshes) and `double_sided: bool`.
- The albedo texture keeps its alpha channel (check that it is not discarded or forced to 255 anywhere on the way
  to the renderer).
- Vertex attribute `_WIND` (normalised RGBA8, 4 values per vertex: base-to-tip weight, phase, flexibility, span)
  is read. The renderer's existing wind sway uses vertex colour alpha as the weight (see `InstanceFlags::WIND` in
  `types.rs` and `wind_offset` / `instance_position` in `shaders/common.wgsl`): store `weight * flexibility` in
  `MeshData.colors[i][3]` and expose a per-part flag `has_wind: bool` on `ImportedPart`. Parts without `_WIND` keep
  alpha exactly as they do today. Unknown custom attributes are skipped with one warning per attribute name.

## Part 2: the renderer

A material can be **cut-out** (`alpha_cutoff: Some(c)`) and/or **two-sided**. Add both to the material
descriptions (`MaterialDesc` and `ImportedMaterialDesc`) with defaults "opaque, one-sided".

- **Cut-out**: wherever the surface writes depth (the depth prepass, every shadow pass, and the forward pass if
  it does not rely on the prepass's depth), fragments whose albedo alpha is below the cutoff are discarded. To
  avoid thin leaves dissolving at distance, sample alpha with the texture's normal mip selection and scale the
  cutoff test as `alpha * (1 + mip_level * 0.25) < cutoff` (keeps coverage roughly constant across mips).
  The prepass and shadow passes currently bind no material textures: add a second pipeline variant for cut-out
  surfaces that binds the material group and passes UVs, and use it ONLY for cut-out materials. Opaque materials
  must go through exactly the pipelines they use today.
- **Two-sided**: no back-face culling for those surfaces, and in the fragment shader the normal (and tangent
  frame) is flipped when the back of the triangle is seen, so both sides are lit correctly.
- **Batching**: draws are batched in `culling.rs`. Group batches so each pipeline variant (opaque, cut-out,
  two-sided, cut-out and two-sided) is bound once per pass, not once per batch. Keep the existing order among
  opaque batches unchanged.
- **Leaves and light**: a lit leaf seen from its shaded side is not black in reality. For two-sided cut-out
  materials only, add transmitted sunlight: `albedo * sun_illuminance * shadow * max(dot(-N, L), 0) * 0.35 / pi`
  with `N` the shading normal facing the viewer. Reuse the forward shader's existing sun terms; do not write a
  new lighting path.
- **Wind**: nothing new in the shaders. Instances of parts with `has_wind` get `InstanceFlags::WIND` in the
  review program.

## Part 3: review program

Update `crates/kiln_samples/examples/plants_review.rs` so it uses the new material fields and the wind flag, also
loads `R/assets/props/wild_rooibos_bush/`, and writes to `R/captures/w4-W8/` at 1600x1000, preset High: each plant
from two directions at midday; the line-up at 13:00, 17:30 and 23:00; one close view of the oak's crown from
underneath looking up toward the sun (transmitted light); the pine at two times 0.5 s apart with wind 8 m/s
(`pine_wind_a.png`, `pine_wind_b.png`).

## Acceptance

Regression guards (the most important part):

G1. With no cut-out or two-sided material in the scene the output is BIT-IDENTICAL to before your change. Before
    editing anything, the reference pictures exist in `/data/kestrel-scratch/w4-check/base2/` (`overview.png`,
    `viewmodel.png` from `kiln_lab --scene test`; `yard.png`, `spawn.png` from `kiln_lab --scene level`, all
    `--size 960x600`). After your change, re-capture with
    `flock R/target/gpu.lock nice -n 10 cargo run --release -p kiln_lab -- --scene test --capture overview,viewmodel --out /data/kestrel-scratch/w4-W8/after --size 960x600`
    (and `--scene level --capture yard,spawn`) and compare with `cmp`. All four must be identical. If one is not,
    your change altered the opaque path: find out why and fix it.
G2. `flock R/target/gpu.lock nice -n 10 cargo test --release -p kiln_render` (105 tests) and
    `nice -n 10 cargo test --release -p kiln_asset` and `-p kestrel` and `-p kiln_lab` all pass.
G3. Bench before and after (`flock R/target/gpu.lock nice -n 10 cargo run --release -p kiln_lab -- --bench --seconds 4`,
    run each three times, before any edit and at the end): mean GPU time must not rise by more than 0.2 ms.

New behaviour (tests in `crates/kiln_render/tests/foliage.rs`, headless GPU, and `crates/kiln_asset/tests/foliage.rs`):

F1. Loader: for each plant file, the leaf material reports `alpha_cutoff` 0.43 and `double_sided` true, the bark
    material `None` and true; parts with `_WIND` have `has_wind` and at least one vertex with colour alpha above
    0.3 and one below 0.05; the birch (no `_WIND`) has `has_wind` false. Remove the `#[ignore]` attributes in
    `tests/plants.rs` for the gaps this task closes.
F2. Coverage: a 1 x 1 m square facing the camera with a cut-out texture whose alpha is a centred disc covering
    50.3 percent of the texture (radius 0.4) is rendered; the share of the square's screen area that is drawn is
    between 47 and 54 percent, at 2 m distance and again at 40 m distance (between 40 and 60 percent there).
F3. Shadow: the same square standing upright on a ground plane in sunlight casts a shadow with a disc shape: the
    shadowed ground area is between 42 and 58 percent of the area the full square would shadow.
F4. Depth: pixels inside the square but outside the disc show the ground behind and have the ground's depth.
F5. Two-sided: a square with a two-sided material seen from behind is drawn, and its lit brightness when the sun
    is on the viewer's side equals, within 5 percent, the same view of a one-sided square facing the viewer.
    A one-sided square seen from behind is still not drawn.
F6. Transmission: a two-sided cut-out square between the camera and the sun is at least 3 times brighter than the
    same square with the 0.35 factor set to 0 (use a test-only setting), and less than half as bright as its
    sun-facing side.
F7. Wind: with `InstanceFlags::WIND` and wind 8 m/s, two renders of the pine 0.5 s apart differ in more than 2
    percent of the pixels the tree covers; with wind 0 they are identical.
F8. Draw calls: the line-up scene (8 plants) uses at most 3 pipeline switches per pass more than the same scene
    with all materials forced opaque (report the counts).

You probably cannot view images: say so once, never describe how a picture looks.

## Out of scope

Detail-level files of plants, impostors, grass fields, placing plants in a level, alpha blending, subsurface
models beyond the one transmission term, changing wind animation, any change to lighting or water files.
