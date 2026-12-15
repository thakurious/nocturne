# W5-9a — Engine Hemisphere Octahedral Impostors & Screen-Door Dither Fade

**Wave:** 5 (Batch 3b, Part 1 — Engine Capabilities in `nocturne_render`)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Hard Architectural Rule:** 100% generic, game-agnostic engine code in `engine/crates/nocturne_render/`. Zero `kestrel*` dependencies, zero hardcoded map/species names, zero biome assumptions.
**Blueprint Bin Reference:** `/data/blueprintbin/library/guides/vegetation/tree-impostor-capture/tree-impostor-capture--samg-coder-procthreetree.md`

---

## 1. Purpose

Open-world forests with thousands of trees cannot draw 15,000-triangle 3D crowns all the way to the 4 km horizon on an integrated GPU (Intel Arc 140V, 60+ FPS @ 1920×1200 target), nor can trees pop abruptly between 3D meshes and distant stand-ins without distracting density flickering.

This task adds two reusable engine primitives to `nocturne_render`:
1. **Screen-door dithered fade (`MeshInstance::tint[3]`)** for smooth, pop-free distance fades and complementary 3D-to-impostor cross-fades across `prepass.wgsl` and `forward.wgsl`.
2. **Hemisphere Octahedral Impostor Baker + Runtime Pass (`impostor.rs`, `passes/impostor.rs`, `shaders/impostor_bake.wgsl`, `shaders/impostor.wgsl`)** that bakes lighting-independent albedo+alpha and object-space normal+AO atlases from any uploaded `MeshId`/`MaterialId` parts, and draws thousands of distant instances in one instanced draw call per species with full scene sun, shadows, sky ambient, fog, depth, and TAA velocity.

---

## 2. Owned Files (Strict Scope)

Create / edit ONLY these files:
- `engine/crates/nocturne_render/src/impostor.rs` (NEW — octahedral math, `ImpostorDesc`, `ImpostorBakePart`, `ImpostorMeta`, `ImpostorId`, `ImpostorInstance`, unit tests)
- `engine/crates/nocturne_render/src/passes/impostor.rs` (NEW — GPU baker + runtime instanced pass + dilation/edge-bleed)
- `engine/crates/nocturne_render/src/shaders/impostor_bake.wgsl` (NEW — lighting-independent albedo+alpha & object-normal+AO ortho capture shader)
- `engine/crates/nocturne_render/src/shaders/impostor.wgsl` (NEW — octahedral lookup, multi-view blend, complementary screen-door dither, PBR + sun shadow + ambient + velocity shader)
- `engine/crates/nocturne_render/src/shaders/common.wgsl` (add shared `bayer4x4` + `dither_discard` helpers)
- `engine/crates/nocturne_render/src/shaders/prepass.wgsl` (apply `dither_discard` when `inst.tint.a < 0.999`)
- `engine/crates/nocturne_render/src/shaders/forward.wgsl` (apply identical `dither_discard` when `inst.tint.a < 0.999`)
- `engine/crates/nocturne_render/src/culling.rs` (skip instances with `inst.tint[3] <= 0.001` so zero-alpha instances cost 0 draw calls)
- `engine/crates/nocturne_render/src/types.rs` (re-export / include `ImpostorId`, `ImpostorInstance`, `ImpostorDesc`, `ImpostorBakePart`, `ImpostorMeta`; document `MeshInstance::tint[3]` dither contract; add `pub impostors: &'a [ImpostorInstance]` to `RenderFrame` with default `&[]`)
- `engine/crates/nocturne_render/src/passes/mod.rs` (register `pub mod impostor;`)
- `engine/crates/nocturne_render/src/timing.rs` (add `pub const IMPOSTORS: &str = "impostors";` and `pub const GRASS: &str = "grass";` if missing)
- `engine/crates/nocturne_render/src/shader.rs` (register `impostor_bake.wgsl` and `impostor.wgsl` in the shader table)
- `engine/crates/nocturne_render/src/renderer.rs` (own `ImpostorPass`, expose `bake_impostor` & `impostor_meta`, record `[7a2] impostors` after `grass` and before `water`, plus GPU unit tests)
- `engine/crates/nocturne_render/src/lib.rs` (export `impostor` module and public types)
- `engine/crates/nocturne_render/README.md` (document impostor baking/drawing and `tint[3]` dither fade)
- Mechanical one-line `impostors: &[],` additions ONLY to `RenderFrame { ... }` struct literals that do not use `..Default::default()` (in `engine/crates/nocturne_render/{tests,examples}/*`, `engine/samples/*`, `games/kestrel/crates/kestrel/src/game.rs`, `tools/lab/src/*.rs`, and the 2 sourced code blocks in `docs/ENGINE_GUIDE.md` so `tools/check_docs.py` stays green).

Do NOT edit `Cargo.toml`, `nocturne_foliage`, `nocturne_terrain`, or `terrainscene.rs` logic (beyond adding `impostors: &[],` to `RenderFrame`). Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

---

## 3. Technical Specification

### 3.1 Screen-Door Dithered Fade (`common.wgsl`, `prepass.wgsl`, `forward.wgsl`, `culling.rs`)

1. In `common.wgsl`, add a deterministic 4×4 Bayer screen-door helper:
   ```wgsl
   fn bayer4x4(p: vec2u) -> f32 {
       let x = p.x & 3u;
       let y = p.y & 3u;
       // Standard 4x4 Bayer matrix 0..15
       const M = array<u32, 16>(
            0u,  8u,  2u, 10u,
           12u,  4u, 14u,  6u,
            3u, 11u,  1u,  9u,
           15u,  7u, 13u,  5u,
       );
       return (f32(M[y * 4u + x]) + 0.5) / 16.0;
   }

   // Standard fade (alpha in [0, 1]): keeps pixels where alpha > threshold.
   // Fast path: alpha >= 0.999 never discards.
   fn dither_discard(alpha: f32, frag_xy: vec2f) -> bool {
       if (alpha >= 0.999) { return false; }
       if (alpha <= 0.001) { return true; }
       return alpha <= bayer4x4(vec2u(frag_xy));
   }

   // Complementary fade-in (alpha in [0, 1]): keeps pixels where (1 - alpha) <= threshold.
   // Exact partition with dither_discard(1.0 - alpha, frag_xy): zero gaps, zero overlap.
   fn dither_discard_complementary(alpha: f32, frag_xy: vec2f) -> bool {
       if (alpha >= 0.999) { return false; }
       if (alpha <= 0.001) { return true; }
       return (1.0 - alpha) > bayer4x4(vec2u(frag_xy));
   }
   ```
2. In `prepass.wgsl` and `forward.wgsl` (`fs_main`), call:
   ```wgsl
   if (dither_discard(inst.tint.a, in.pos.xy)) { discard; }
   ```
   **Critical invariant:** Both `prepass.wgsl` and `forward.wgsl` receive the exact same `@builtin(position) pos` (`@invariant`), so they discard the exact same pixels and the Depth-EQUAL test in `forward.wgsl` stays 100% consistent.
   Place the dither discard BEFORE any heavy texture/lighting work (after derivative computation in `forward.wgsl` so `dpdx`/`dpdy` stay in uniform control flow!).
3. In `culling.rs`, skip any `MeshInstance` whose `tint[3] <= 0.001` (treat as culled) so fully faded-out objects take zero GPU work.
4. Existing callers all pass `tint[3] == 1.0`, so zero existing rendering changes.

### 3.2 Hemisphere Octahedral Math (`engine/crates/nocturne_render/src/impostor.rs`)

Follow the Blueprint Bin guide `tree-impostor-capture--samg-coder-procthreetree` exactly:

1. **Types:**
   - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct ImpostorId(pub u32);`
   - `#[derive(Clone, Copy, Debug, PartialEq)] pub struct ImpostorDesc`:
     - `pub grid: u32` — views per axis, clamped to `3..=13` (default `5` → 25 hemisphere views).
     - `pub tile_size: u32` — pixels per tile, clamped to `32..=512` (default `128` → `640 × 640` atlas).
     - `pub yaw_rad: f32` — base yaw rotation around `+Y` (default `0.0`).
     - `pub alpha_cutoff: f32` — alpha test threshold for bake & runtime (default `0.45`).
   - `#[derive(Clone, Copy, Debug)] pub struct ImpostorBakePart { pub mesh: MeshId, pub material: MaterialId, pub local: Mat4 }`
   - `#[derive(Clone, Copy, Debug, PartialEq)] pub struct ImpostorMeta`:
     - `pub center: Vec3` (object-space bounding sphere center)
     - `pub radius: f32` (padded bounding sphere radius used for capture & quad sizing)
     - `pub grid: u32`
     - `pub tile_size: u32`
     - `pub yaw_rad: f32`
     - `pub alpha_cutoff: f32`
     - `pub vram_bytes: u64`
   - `#[derive(Clone, Copy, Debug)] pub struct ImpostorInstance`:
     - `pub impostor: ImpostorId`
     - `pub position: Vec3` (render-space base origin, identical to the 3D mesh's translation)
     - `pub prev_position: Vec3` (previous frame render-space origin, for TAA velocity)
     - `pub scale: f32` (uniform scale)
     - `pub yaw: f32` (radians around `+Y`)
     - `pub tint: [f32; 3]` (linear RGB multiplier, default `[1.0; 3]`)
     - `pub fade: f32` (`1.0` = fully opaque; `(0.0, 1.0)` = standard dither fade-out; `(-1.0, 0.0)` = complementary dither fade-in with opacity `-fade`; `0.0` = culled/invisible)
     - Constructors: `ImpostorInstance::new(impostor, position, scale, yaw)` (sets `prev_position = position`, `tint = [1.0; 3]`, `fade = 1.0`), `with_fade_in(self, alpha: f32) -> Self`, `with_fade_out(self, alpha: f32) -> Self`.

2. **Exact Hemisphere Octahedral Mapping:**
   - `pub fn hemisphere_capture_dir(i: u32, j: u32, grid: u32, yaw_rad: f32) -> Vec3`:
     - `gm1 = (grid.max(2) - 1) as f32`
     - `x = (i + j) as f32 / gm1 - 1.0`
     - `z = (i as f32 - j as f32) / gm1`
     - `y = (1.0 - x.abs() - z.abs()).max(0.0)`
     - `let d = Vec3::new(x, y, z).normalize();`
     - Rotate `d` around `+Y` by `yaw_rad`: `(d.x * c + d.z * s, d.y, -d.x * s + d.z * c)` (or standard `Quat::from_rotation_y(yaw_rad) * d` — keep exact sign consistency with `dir_to_hemisphere_grid`!).
   - `pub fn dir_to_hemisphere_grid(dir_obj: Vec3, grid: u32, yaw_rad: f32) -> Vec2`:
     - Undo `yaw_rad` (`Quat::from_rotation_y(-yaw_rad) * dir_obj`).
     - Clamp `d.y = d.y.max(0.0)`, normalize (if degenerate, return center `Vec2::splat((grid - 1) as f32 * 0.5)`).
     - `l1 = d.x.abs() + d.y.abs() + d.z.abs()` (always `> 0`)
     - `ox = d.x / l1`, `oz = d.z / l1`
     - `gm1 = (grid.max(2) - 1) as f32`
     - `fi = (0.5 * (ox + oz + 1.0) * gm1).clamp(0.0, gm1)`
     - `fj = (0.5 * (ox - oz + 1.0) * gm1).clamp(0.0, gm1)`
     - Return `Vec2::new(fi, fj)`.
   - `pub fn capture_basis(dir: Vec3) -> (Vec3, Vec3)`:
     - `dir` points from target (`center`) toward the capture eye.
     - Per the guide: near-vertical views (`dir.y.abs() > 0.995`) use signed `Vec3::Z` as `up_ref`, otherwise `Vec3::Y`.
     - `right = up_ref.cross(dir).normalize()`, `up = dir.cross(right).normalize()`.
     - Verify right-handed ortho camera basis: view forward = `-dir`, camera right = `+right`, camera up = `+up`.

### 3.3 GPU Impostor Baker (`passes/impostor.rs`, `shaders/impostor_bake.wgsl`)

`Renderer::bake_impostor(&mut self, parts: &[ImpostorBakePart], desc: &ImpostorDesc) -> Result<ImpostorId, String>`:
1. Validate `parts` non-empty and all `MeshId` / `MaterialId` valid.
2. Compute combined world/object-space AABB of all `parts` by transforming the 8 corners of each part's mesh AABB (`self.pool.bounds(part.mesh)`) by `part.local`.
   - `center = 0.5 * (aabb_min + aabb_max)`
   - `radius = (0.5 * (aabb_max - aabb_min)).length() * 1.04` (at least `1e-3`).
3. Clamp `grid = desc.grid.clamp(3, 13)` and `tile_size = desc.tile_size.clamp(32, 512)`.
   - `atlas_dim = grid * tile_size`.
4. Create two persistent atlas textures for this `ImpostorId`:
   - `albedo_alpha`: `atlas_dim × atlas_dim`, `Rgba8UnormSrgb` (usage `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC | COPY_DST` — or render to intermediate `Rgba8UnormSrgb` and run edge-bleed compute/blit into the final `TEXTURE_BINDING` atlas).
   - `normal_ao`: `atlas_dim × atlas_dim`, `Rgba8Unorm` (RGB = object-space normal mapped `[-1, 1] -> [0, 1]`, A = material AO * roughness or AO).
   - Transient `depth`: `atlas_dim × atlas_dim`, `Depth32Float` (dropped after bake submit).
5. In one `CommandEncoder`:
   - Clear `albedo_alpha` to `(0, 0, 0, 0)` (transparent), `normal_ao` to `(0.5, 1.0, 0.5, 1.0)` (up normal, AO=1), `depth` to `0.0` (reverse-Z, `CompareFunction::Greater`) or `1.0` (standard-Z `CompareFunction::Less` — either is fine, just be consistent with ortho matrix!).
   - For every cell `(i, j)` in `0..grid × 0..grid`:
     - `dir = hemisphere_capture_dir(i, j, grid, desc.yaw_rad)`
     - `(right, up) = capture_basis(dir)`
     - Build orthographic `view_proj` fitting `[-radius, +radius]` in X and Y, and `[0, 4 * radius]` depth from `eye = center + dir * 2.0 * radius` looking along `-dir`.
     - Set viewport `(i * tile_size, j * tile_size, tile_size, tile_size)` and matching scissor rect.
     - Draw every `ImpostorBakePart` (LOD 0 mesh from `self.pool`, using `self.materials.bind_group` for texture lookup, respecting each material's `alpha_cutoff` and `double_sided`, flipping back-face normals on two-sided leaves).
     - `impostor_bake.wgsl` writes **lighting-independent**:
       - `@location(0)`: `vec4f(albedo_linear, 1.0)` (hardware sRGB-encodes into `Rgba8UnormSrgb`!)
       - `@location(1)`: `vec4f(normalize(obj_normal) * 0.5 + 0.5, clamp(ao, 0.0, 1.0))`
   - **Cell-safe edge dilation (color & normal bleed):**
     - Run a lightweight fullscreen or compute pass (e.g. 2 iterations or 3×3 / 5×5 search strictly clamped to the fragment's own `[cell_x0..cell_x1, cell_y0..cell_y1]` texel bounds!) that fills transparent (`a == 0`) texels adjacent to opaque pixels with the nearest opaque neighbor's RGB and normal while keeping `a = 0.0`.
     - This eliminates dark alpha-edge halos during bilinear filtering and prevents cross-cell bleeding!
6. Submit the bake encoder, compute `vram_bytes = 2 * (atlas_dim as u64) * (atlas_dim as u64) * 4`, store the atlas + bind group + `ImpostorMeta`, and return `ImpostorId`.
7. **State isolation invariant:** Baking MUST NOT mutate `self.targets`, `self.history`, `self.globals_buf`, `self.instance_buf`, or any active pass state.

### 3.4 Runtime Impostor Pass (`passes/impostor.rs`, `shaders/impostor.wgsl`)

1. Recorded in `Renderer::render_impl` at `[7a2]` right after `grass` and before `water` (and before `sky_fog` + `taa`), timed under `pass_names::IMPOSTORS` (`"impostors"`).
   - Skipped with 0 draws if `frame.impostors.is_empty()` or `settings.debug_view != DebugView::Lit`.
   - Uses the same `depth_copy`-backed `lighting_bg` as `GrassPass` so it can write `targets.depth.view` while sampling shadows/aerial/ambient via group 1!
   - Color attachments: `targets.scene_color().view` (`LoadOp::Load`), `targets.velocity.view` (`LoadOp::Load`), depth attachment: `targets.depth.view` (`LoadOp::Load`, depth write enabled, `CompareFunction::Greater` reverse-Z).
2. CPU preparation per frame:
   - Frustum-cull each `ImpostorInstance` against the main camera frustum using sphere `(inst.position + rot_yaw(meta.center) * inst.scale, meta.radius * inst.scale)` and skip any instance with `inst.fade.abs() <= 0.001` or invalid `ImpostorId`.
   - Group surviving instances by `ImpostorId` (stable order), upload once into a persistent growable GPU storage/vertex buffer, and issue **one instanced draw call per active `ImpostorId`** (`draw(0..6, first..first+count)` — 2 triangles per impostor!).
3. Vertex shader (`impostor.wgsl`):
   - Computes world center `c_cur = inst.position + rot_yaw(meta.center, inst.yaw) * inst.scale` and `c_prev = inst.prev_position + rot_yaw(meta.center, inst.yaw) * inst.scale`.
   - Builds billboard quad basis from `to_cam = normalize(G.camera_pos.xyz - c_cur)` using the SAME `capture_basis(to_cam)` rule (near-vertical uses `Vec3::Z` as up ref, else `Vec3::Y`), sized `±meta.radius * inst.scale`.
   - Computes `clip = G.view_proj * vec4f(world, 1.0)`, `clip_nj = G.view_proj_nj * vec4f(world, 1.0)`, `prev_clip_nj = G.prev_view_proj_nj * vec4f(prev_world, 1.0)`.
   - Passes quad UV in `[0, 1]^2` (matching the ortho capture orientation — verify +right → +u and +up → -v so the tree is right-side-up and left-right consistent with the 3D mesh!).
4. Fragment shader (`impostor.wgsl`):
   - Computes object-space view direction `dir_obj = rot_yaw(to_cam, -inst.yaw)` and octahedral coordinates `f = dir_to_hemisphere_grid(dir_obj, grid, meta.yaw_rad)`.
   - **Smooth multi-view lookup:** compute the cell floor `(i0, j0)` and fractional weights `(fx, fy)`, sample the 3 corners of the enclosing octahedral triangle (or bilinear 2×2 of neighboring cells) with half-texel inset inside each cell:
     - `u_cell = (f32(ci) + clamp(quad_uv.x, 0.5 / ts, 1.0 - 0.5 / ts)) / f32(grid)`
     - `v_cell = (f32(cj) + clamp(quad_uv.y, 0.5 / ts, 1.0 - 0.5 / ts)) / f32(grid)`
     - Blend alpha linearly (`a = sum(w_k * a_k)`), and blend albedo/normal weighted by `w_k * a_k` (normalized by `max(a, 1e-4)`) so transparent neighbor cells never darken or skew the normal of the tree silhouette!
   - Discard if `a < meta.alpha_cutoff`.
   - Screen-door dither fade:
     - If `inst.fade > 0.0` and `inst.fade < 0.999`: `if (dither_discard(inst.fade, in.pos.xy)) { discard; }`
     - If `inst.fade < 0.0`: `if (dither_discard_complementary(-inst.fade, in.pos.xy)) { discard; }`
   - Rotate sampled object-space normal by `+inst.yaw` into world space (`n = normalize(rot_yaw(n_obj, inst.yaw))`).
   - Light with the exact same lighting helpers as `forward.wgsl`:
     - `view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz)`
     - `sun_vis = sun_shadow(in.world, n, view_depth)`
     - `albedo = sampled_albedo * inst.tint`
     - `s = make_surface(albedo, 0.82, 0.0, ao, n, max(dot(n, v), 1e-3))`
     - `direct = brdf_cos(n, v, G.sun_dir.xyz, s) * G.sun_illum.xyz * sun_vis`
     - Subtle foliage wrap/translucency: `trans = albedo * G.sun_illum.xyz * sun_vis * max(dot(-n, G.sun_dir.xyz), 0.0) * 0.22 / PI`
     - `ambient = ambient_light(n, v, s, ao)`
     - Output `@location(0)` = `vec4f(max(direct + trans + ambient, vec3f(0.0)) * G.exposure.x, 1.0)`
     - Output `@location(1)` = `(cur_ndc - prev_ndc) * vec2f(0.5, -0.5)` (exact TAA velocity!).

---

## 4. Acceptance Criteria (All Must Pass)

- **A1 — Octahedral Math & Worked Blueprint Bin Case (CPU unit tests in `impostor.rs`):**
  - `grid = 3, yaw = 0.0`: center tile `(1, 1)` points straight up `(0, 1, 0)` within `1e-5`; all 4 corners `(0,0), (2,0), (0,2), (2,2)` lie on the horizon (`|y| < 1e-5`) and have unit length.
  - Round-trip `dir_to_hemisphere_grid(hemisphere_capture_dir(i, j, g, yaw), g, yaw) == (i, j)` within `1e-4` across `g = 3, 5, 7` and `yaw = 0.0, 0.73, -1.9`.
  - `capture_basis(Vec3::Y)` produces finite, orthonormal `(right, up)` with zero NaN.
- **A2 — Screen-Door Dither Partition & GPU Verification:**
  - CPU/unit test verifying 4×4 Bayer values cover `0..15` exactly once and that `dither_discard(1.0 - t, p)` and `dither_discard_complementary(t, p)` are exact boolean complements for every `(x, y)` in `0..4 × 0..4` and `t ∈ {0.1, 0.25, 0.5, 0.75, 0.9}`.
  - GPU test in `renderer.rs`: rendering a quad with `tint[3] = 0.5` produces roughly half covered pixels (between 35% and 65% of the `tint[3] = 1.0` coverage) with 0 wgpu errors; `tint[3] = 0.0` produces 0 draws for that instance.
- **A3 — GPU Impostor Bake, Orientation, Lighting & Silhouette Match (`renderer.rs` GPU tests):**
  - Bake a synthetic 3D tree (brown cylinder/box trunk + green canopy mesh, two-part `ImpostorBakePart`) with `grid = 3, tile_size = 64` (and also verify `grid = 5, tile_size = 128`):
    - Verify `ImpostorMeta` has finite `center`, `radius > 0`, `vram_bytes == 2 * (grid * tile_size)^2 * 4`.
    - Render the 3D tree and its impostor side-by-side (or separately from the same camera at 3 different azimuths `0°, 90°, 210°` and an elevated `35°` view):
      - Impostor produces non-zero lit green canopy pixels ABOVE brown trunk pixels (proves upright orientation — NOT inverted!).
      - Impostor silhouette pixel count agrees with the 3D mesh pixel count within **±25%**.
      - Under noon vs dusk lighting (`Environment::at_time(12.5)` vs `18.5`), impostor luminance changes appropriately (proves lighting-independent bake shaded dynamically!).
      - Zero wgpu validation errors; renderer state (main render output before vs after baking) is unaffected.
      - Batching check: drawing 50 `ImpostorInstance`s of the same `ImpostorId` adds only **1** draw call!
- **A4 — Full Render & Workspace Regression:**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` passes with 0 failures and 0 new warnings.
  - `nice -n 10 cargo check --release --workspace --all-targets` passes with 0 errors.
  - `nice -n 10 python3 -I tools/check_docs.py` exits 0.
  - `engine/crates/nocturne_render/Cargo.toml` remains untouched and 100% Kestrel-free.
