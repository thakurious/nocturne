# W1: water surface

Read `docs/WAVE4.md` first. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Goal

Draw bodies of water in the Kiln renderer: an open sea that reaches the horizon and a bounded pond or reservoir.
Waves driven by the wind, reflection of sky and sun, the bed seen through the water with refraction and
depth-dependent colour, foam at the shore and on breaking crests, correct at noon, sunset and night.

## Read before writing code

1. `crates/kiln_render/README.md` and `docs/ARCHITECTURE.md` section 5 (renderer).
2. `crates/kiln_render/src/passes/water.rs`: the stub you will fill. Its header comment lists exactly what the
   renderer gives you. `crates/kiln_render/src/passes/decals.rs` and `forward.rs` are working examples of a pass.
3. `crates/kiln_render/src/types.rs`: `WaterBody`, `RenderFrame::water`, `Environment` (wind, sun).
4. Shader includes you must reuse instead of rewriting: `shaders/common.wgsl` (globals `G`), `pbr.wgsl` (`d_ggx`,
   `v_smith_ggx`, `f_schlick`), `shadow_sampling.wgsl` (`sun_shadow`), `cloud_shadow.wgsl` (`cloud_shadow`),
   `local_lights.wgsl` (`eval_local_lights`), `ambient.wgsl` (`ambient_radiance`, `ambient_irradiance`).
   `shaders/forward.wgsl` shows how they are included and called. `shaders/prepass.wgsl` shows how velocity is written.
5. Guides (read-only): `/data/blueprintbin/library/guides/add-water/ocean-waves/README.md` and both files beside it;
   `/data/blueprintbin/library/guides/add-water/water-surface-effects/water-surface-effects--wave-harmonic-crest.md`.

## Shared files you may add lines to (see `docs/WAVE4.md` section 1 for the rule)

`crates/kiln_render/src/lib.rs` (one `pub mod water;` line and re-exports), `crates/kiln_render/src/settings.rs`
(one `water_quality: Level` field, its default, and its value in each preset), `crates/kiln_lab/src/main.rs`,
`crates/kiln_lab/src/cli.rs`, `crates/kiln_lab/src/modes/capture.rs`, `crates/kiln_lab/src/modes/bench.rs`
(only to add `--scene water`). You may NOT edit `renderer.rs`, `targets.rs`, `types.rs`, `layouts.rs` or any other
pass or shader. The stub's function signatures (`WaterPass::new`, `WaterPass::record`) must not change.

## Design (decided; do not substitute another method)

### A. Wave model: band tiles by direct summation (CPU and GPU agree exactly)

The sea is a sum of travelling sine waves. They are grouped into 4 bands by wavelength. Each band has a square
tile of side `L` metres that repeats forever, and every wave in a band fits the tile a whole number of times, so
the tile repeats with no seam.

| Band | Tile side L (m) | Wavelengths it holds (m) |
|---|---|---|
| 0 | 256.0 | 30 and longer |
| 1 | 61.0 | 8 to 30 |
| 2 | 17.0 | 2 to 8 |
| 3 | 4.3 | 0.25 to 2 |

- A wave in a band is defined by an integer pair `(m, n)`, not both zero: wave vector `k = (2*pi/L) * (m, n)`,
  wavelength `2*pi/|k|`, amplitude `a`, phase `phi` in `[0, 2*pi)`.
- Angular frequency from the dispersion relation: `omega = sqrt(g * |k| * tanh(|k| * depth))`, `g = 9.81`.
- Per band, take the `N` integer pairs whose wavelength lies in the band's range and whose spectrum energy is
  largest (`N` = 12 / 24 / 32 for water quality Low / Medium / High and above).
- Spectrum: use the directional wind-sea spectrum given in the ocean-waves guides (JONSWAP with a directional
  spreading function). If the guides do not give a usable formula, use Phillips:
  `P(k) = exp(-1 / (|k| * Lw)^2) / |k|^4 * (dot(k_hat, wind_hat))^2`, with `Lw = V^2 / g`, `V` = wind speed in m/s, and zero
  for waves travelling against the wind (`dot < 0`). Say in your report which one you used.
- Amplitude of a wave: `a = sqrt(2 * P(k)) * (2*pi/L)`, then ALL amplitudes are scaled by one common factor so that
  the significant wave height `Hs = 4 * sqrt(sum(a^2) / 2)` equals `0.21 * V^2 / g * wave_scale`. This makes the size
  of the sea correct whatever the spectrum constants are. With `V` = 0 or `wave_scale` = 0 every amplitude is 0.
- Phases come from `kiln_core::Rng` with a fixed seed.
- Displacement of the surface point that rests at horizontal position `x` (Gerstner waves, `chop` = 0.8):
  `theta = dot(k, x) - omega * t + phi`
  `D.y  = sum( a * cos(theta) )`
  `D.xz = sum( -chop * a * k_hat * sin(theta) )`
- If the horizontal compression exceeds what the surface can do (Jacobian of `x + D.xz` below 0.05 anywhere),
  reduce `chop` for that wave set until it does not. Implement this as a CPU check when the wave set is built.

Put this in `crates/kiln_render/src/water/` as plain Rust with no GPU types:

```rust
pub struct Wave { pub k: Vec2, pub amplitude: f32, pub omega: f32, pub phase: f32 }
pub struct WaveSet { pub bands: [Vec<Wave>; 4], pub chop: f32, /* ... */ }
impl WaveSet {
    pub fn new(wind: Vec2, depth: f32, wave_scale: f32, waves_per_band: usize, seed: u64) -> Self;
    pub fn displacement(&self, x: Vec2, t: f32) -> Vec3;      // D for the rest position x
    pub fn height_at(&self, world_xz: Vec2, t: f32) -> f32;   // surface height ABOVE the still level at a world position (3 fixed-point steps to undo the horizontal shift)
    pub fn normal_at(&self, world_xz: Vec2, t: f32) -> Vec3;
    pub fn significant_height(&self) -> f32;
    pub fn slope_variance(&self, band: usize) -> f32;         // sum((a * |k|)^2) / 2 for that band
}
```

`height_at` exists so that gameplay code can float objects later. Keep it allocation-free.

On the GPU: once per frame, for each band, render two 256 x 256 `Rgba16Float` textures with a fragment or compute
shader that evaluates the same sums per texel: (1) displacement `D.xyz`; (2) derivatives
`(dDy/dx, dDy/dz, dDx/dx, dDz/dz)` and, in the alpha of (1), `dDx/dz`. Sampler: linear, repeat. One wave set is
shared by all bodies; each body scales it by its own `wave_scale` in the surface shader (build the set with
`wave_scale = 1`). Rebuild the wave set only when wind or quality changes by more than 2 percent, never per frame.

### B. Surface mesh

One static grid mesh centred under the camera, finest at the centre and growing outward, so it reaches at least
8 km from the camera with at most 150,000 triangles. Required properties:

- It moves with the camera in whole steps of its finest cell, so waves never "swim" when the camera moves.
- No cracks or T-junction holes between rings of different cell size.
- Each vertex is displaced by the sum of the bands whose shortest wavelength is at least 4 times the local cell
  size (finer bands only affect shading, not geometry).
- Bounded bodies: fragments outside `center +- half_extent` are discarded. Where the terrain is above the water the
  depth test hides the water; that is how the shoreline appears.
- The far edge meets the horizon with no visible gap against the sky.

### C. Shading (fragment shader `shaders/water.wgsl`)

Inputs: world position of the surface, view direction, the band textures, `targets.scene_copy` and
`targets.depth_copy` (bind them in your own bind group, group 3), groups 0 and 1 from the renderer (use the
`water_lighting_bg` argument as group 1).

1. **Normal.** From the derivative textures of all 4 bands. A band's contribution fades out with distance once one
   screen pixel covers more than half of that band's shortest wavelength (this prevents sparkle and moire). When a
   band is faded out, add its `slope_variance` to the squared roughness instead, so distant water becomes a smooth
   glossy sheet and never a noisy one. Base roughness of water: 0.02.
2. **Fresnel.** Schlick with `F0 = 0.02`.
3. **Reflection.** `ambient_radiance(reflect_dir, roughness)` for the sky, plus the sun highlight with `d_ggx` and
   `v_smith_ggx`, multiplied by `sun_shadow(...)` and `cloud_shadow(...)`. Reflection directions that point below
   the horizon are flipped back above it. Add `eval_local_lights` so lamps and muzzle flashes glint on the water.
   Keep the reflection lookup in ONE function named `water_reflection(dir, roughness, world_pos)`: the lighting
   owner will replace its body with screen-space reflections later.
4. **Refraction.** Offset the screen position by the normal's horizontal part (scaled by water depth, at most
   3 percent of the screen height) and sample `scene_copy` there. If the depth at the offset position is in front
   of the water surface, use the un-offset sample instead (otherwise objects above the water smear into it).
5. **Absorption and scattering.** Water path length `d` = distance from the surface point to the bed along the
   view ray (from `depth_copy`), limited to 60 m. Seen-through colour = `bed_colour * exp(-absorption * d)` plus
   `scatter_colour * (1 - exp(-(absorption + scattering) * d))`, where `scatter_colour` is `scattering /
   (absorption + scattering)` times the light reaching the water (sun illuminance times `sun_shadow`, plus
   `ambient_irradiance(up)`), divided by pi. Use the body's `absorption` and `scattering`.
6. **Caustics on the bed** (only where `d` < 8 m): brighten the bed colour by a pattern taken from the band-2 and
   band-3 derivative textures sampled at the bed's world XZ position shifted along the sun direction. Mean
   brightness change must be zero (it redistributes light, it does not add any). Fade out with depth and at night.
7. **Foam.** Crest foam where the Jacobian from the derivative textures is below a threshold; shore foam where
   `d` is below 0.35 m, broken up by a noise pattern and moving with the waves. Foam is a rough white diffuse
   surface (albedo 0.85, roughness 0.7) lit by sun and ambient like any other surface: it must go dark at night.
8. **Soft edge.** The water fades in over the first 3 cm of depth so the waterline is not a hard polygon edge.
9. **Outputs.** Colour (pre-exposed, see conventions), velocity of the still surface point computed the same way
   `prepass.wgsl` does it, and depth through the depth attachment. Fog is added later by the sky pass: do not add fog.

The camera being under water is out of scope: if the camera is below the surface, draw nothing.

## Lab scene

Add `--scene water` to `kiln_lab` (`crates/kiln_lab/src/waterscene.rs`), following `testscene.rs`. Content: a sand
bed that slopes from 0.5 m above the water down to 12 m below it, a few boxes and cylinders standing in the
shallows and half submerged, one lamp post with a light near the shore; an ocean body. A second layout in the same
file selected by view name holds a 40 x 25 m pond with `WaterBody::pond`. Named views:

| View | What it shows |
|---|---|
| `sea_horizon` | eye 1.7 m above the shore looking out to sea |
| `sea_low` | eye 0.4 m above the water, grazing angle |
| `sea_down` | 6 m above the shallows looking 60 degrees down (bed, refraction, caustics) |
| `sea_shore` | the waterline along the beach (foam, soft edge) |
| `sea_aerial` | 120 m up looking 35 degrees down (tiling check) |
| `pond_wide` | the whole pond from 1.7 m |
| `pond_lamp` | the lamp's reflection on the pond |

## Acceptance criteria

Tests in `crates/kiln_render` (`cargo test --release -p kiln_render`, GPU tests under the GPU lock):

1. `Hs`: for wind speeds 2, 5, 10, 15 m/s, `significant_height()` is within 2 percent of `0.21 * V^2 / 9.81`.
2. Zero wind or `wave_scale` 0: displacement is exactly zero everywhere.
3. Tiling: for every band, `displacement(x)` of that band alone equals `displacement(x + (L, 0))` and `(0, L)` within 1e-4 m.
4. Dispersion: for depth 200 m, a wave of 10 m wavelength has `omega` within 0.5 percent of `sqrt(g * k)`; for depth
   0.5 m and wavelength 20 m, within 2 percent of `|k| * sqrt(g * depth)`.
5. `height_at`: for 1,000 random points and times, the result equals the height of the displaced surface above
   that world position within 5 mm at wind 5 m/s.
6. Determinism: two `WaveSet`s built with the same arguments are bit-identical.
7. Jacobian: for wind 2 to 20 m/s, the minimum Jacobian sampled on a 256 x 256 grid of each band's tile is at least 0.05.
8. GPU agreement: render the band tiles, read one back, and compare 64 texels with `WaveSet::displacement` on the
   CPU: maximum difference below 2 mm (16-bit float precision).
9. A frame with `water: &[]` produces an image bit-identical to the same frame before your change (compare with
   `/data/kestrel-scratch/w4-check/base/overview.png`, made by
   `kiln_lab --scene test --capture overview --size 960x600`).
10. Mirror test: a body with `wave_scale` 0 viewed from 0.2 m above it, looking at the horizon. The mean luminance
    of the water's reflection of the sky, 2 degrees below the horizon, is between 85 and 100 percent of the sky's
    mean luminance 2 degrees above the horizon.
11. Depth colour test, still water (`wave_scale` 0), `WaterBody::pond` values, looking straight down at a flat grey
    bed at noon. Through 0.1 m of water each colour channel of the result is within 12 percent of the same pixel
    rendered with no water. Through 8 m of water the ratio red / green of the result is below 0.10 times the
    ratio red / green of the same pixel with no water (red light is absorbed much faster than green).
12. No pixel in any capture is NaN, infinite or negative before tone mapping (add a debug assertion path or read
    back the HDR target in a test).
13. Night: in `sea_horizon` at `--time-of-day 23`, mean luminance of the foam pixels is below 5 percent of their
    mean at `--time-of-day 13`.

Performance (report the numbers; these are limits):

- GPU time of the `water` pass (it appears in the per-pass timings printed by `kiln_lab --bench`; add
  `--scene water` support to the bench with a slow camera path over the shore) at 1920x1200, preset High:
  at most 1.6 ms in total including the band tiles and the two copies.
- With no water bodies: no measurable cost.
- CPU: `WaveSet::new` under 2 ms; nothing allocated per frame.

Pictures for the orchestrator's review, in `R/captures/w4-W1/`, each view at `--size 1600x1000 --preset high`:
all 7 views at `--time-of-day 13`; `sea_horizon`, `sea_low`, `sea_shore`, `pond_lamp` also at 18.5 and 23; and
`sea_horizon` at wind speeds 2, 8 and 15 m/s (add a `--set wind=<m/s>` key). File names:
`<view>_t<hour>[_w<wind>].png`.

## Out of scope

Underwater camera, boats and floating objects, rivers with flow, rain ripples, splashes from bullets, placing
water in the game level, screen-space reflections. Do not start them.
