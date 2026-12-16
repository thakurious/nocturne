# Nocturne WGSL Shader Skill

Practical guidance for writing, reviewing and profiling WGSL shaders in Nocturne. The verified
standard library lives in `crates/nocturne_render/src/shaders/lib/` and is registered through
`crates/nocturne_render/src/shader.rs`, so any embedded shader can reuse it without copying math.
Distilled from the MIT-licensed workflow of `gokayfem/shader-skills`; see `THIRD_PARTY_NOTICES.md`.

## 1. Nocturne conventions (read before writing a shader)

- **Coordinates and depth:** right-handed, +Y up, -Z forward. Clips are reverse-Z with an infinite
  far plane: depth 1 is the near plane, 0 is sky/infinity, compare `Greater`. Reconstruct world rays
  from `G.inv_view_proj` with NDC `(uv.x * 2 - 1, 1 - uv.y * 2)`.
- **Scene colour is linear HDR** (`Rgba16Float`) and **pre-exposed**: every pass that writes HDR
  multiplies linear radiance by `G.exposure.x`. Keep intermediate buffers (clouds, shafts raw/blur)
  in physical kilonits and multiply by `G.exposure.x` exactly once when compositing into HDR.
- **Units:** illuminance in kilolux (klx), luminance/radiance in kilonits, intensity in
  kilocandela. A white Lambertian surface lit head-on by illuminance `E` has radiance `E / PI`.
  Convert sun illuminance `G.sun_illum.xyz * (1 / PI)` before scattering integrals.
- **Group layout (frozen):** group 0 = frame globals + instance/material buffers; group 1 =
  lighting (shadows, lights, clusters, AO, sky LUTs, scene depth); group 2 = material textures;
  group 3 = pass-private. Group 0 and group 1 layouts are vertex/fragment only; a compute pass
  must use a private layout with `COMPUTE` visibility.
- **Shader registration:** add every new `.wgsl` to `shader::FILES`; add every entry-point variant
  to `shader::VARIANTS` so `cargo test -p nocturne_render --lib` validates it with naga without a GPU.
  Directives are `#include "path"` (include-once), `#define`, `#undef`, `#ifdef/#ifndef/#else/#endif`.
- **Colour pipeline:** decode authored sRGB colours with `std_srgb_to_linear`, light and shade in
  linear, tonemap in `post`, then encode display output once with `std_linear_to_srgb`.
  Only `post` writes the final display format.

## 2. Using the verified stdlib

```wgsl
#include "lib/hash_noise.wgsl"   // integer hashes, value/gradient/fBm/Voronoi noise, dithers
#include "lib/sdf.wgsl"          // 2D/3D SDF primitives + smooth boolean operators
#include "lib/color_fog.wgsl"    // sRGB/Oklab, phase functions, powder, analytic height fog
```

All three modules are self-contained (they do not require `common.wgsl`), use unique `std_` / `sd_` /
`op_` identifiers and avoid colliding `const` names, so they can be included together or from
compute kernels that do not bind the frame group. They never hash with `sin()`.

### 2a. WGSL function index

Function definitions and exactness tiers (also repeated in each file's doc comments):

| Function | Tier | Notes |
|---|---|---|
| `std_pcg_u32`, `std_hash11/12/13/22/23/33` | exact | Integer PCG hashes; inputs floor() to integer cells; returns `[0,1)`. |
| `std_ign(pixel, frame)`, `std_r2_dither(pixel)` | exact/bound | Screen-space dithers in `[0,1)`; `std_ign` wraps frame mod 64. |
| `std_value_noise2_d`, `std_value_noise2`, `std_value_noise3` | exact | Value noise; `_d` returns `(value, d/dx, d/dy)`, value in `[0,1]`. |
| `std_grad_noise2_d`, `std_grad_noise2`, `std_grad_noise3` | exact | Gradient noise; `_d` returns `(value, d/dx, d/dy)`, value about `[-0.7,0.7]`. |
| `std_fbm2`, `std_fbm3`, `std_ridged_fbm2`, `std_billow_fbm2`, `std_warped_fbm2` | exact | Rotated-octave fBm recipes, clamped 12 octaves. |
| `std_voronoi2`, `std_voronoi_border2`, `std_curl_noise2` | exact | Cellular F1/F2 + cell ids, true border distance + cell, divergence-free curl. |
| `sd_circle`, `sd_box2`, `sd_round_box2`, `sd_segment2` | `@exact` | 2D primitives centered at origin; rounded box per-corner radii. |
| `sd_sphere`, `sd_box`, `sd_round_box`, `sd_plane`, `sd_capsule`, `sd_cylinder`, `sd_torus`, `sd_capped_cone` | `@exact` | 3D primitives; degenerate segments and non-unit plane normals guarded. |
| `sd_octahedron` | `@bound` | L1 octahedron; gradient magnitude <= 1. |
| `sd_ellipsoid` | `@bound` | Exact zero set; exterior gradient <= 1, interior gradient can exceed 1 in eccentric shapes. |
| `op_smooth_union`, `op_smooth_union_cubic`, `op_smooth_intersection`, `op_smooth_subtraction` | `@bound` | Blend where `|a-b| < k`; `k <= 1e-6` degrades to exact `min`/`max`. |
| `op_round`, `op_onion` | `@exact` | Inflate by radius / shell of thickness `2 * thickness`. |
| `op_repeat_limited3` | `@bound` | Local offset after limited cell repetition; zero spacing guarded. |
| `std_srgb_to_linear`, `std_linear_to_srgb`, `std_luminance` | `@exact` | Piecewise sRGB transfer and Rec.709 luminance. |
| `std_linear_to_oklab`, `std_oklab_to_linear`, `std_cosine_palette`, `std_dither_tpdf` | `@exact`/`@bound` | Perceptual round-trip, IQ cosine palette, triangular PDF dither in `[-1,1]`. |
| `std_hg_phase`, `std_dual_lobe_phase`, `std_powder` | `@exact`/`@bound` | Henyey-Greenstein (forward/backward dual lobe) and Beer-Powder cloud term. |
| `std_height_fog_optical_depth` | `@exact` | Analytic exponential height-fog optical depth; singularity-safe near horizontal rays. |

Respect the tags: `@exact` distances are safe for smooth blending, AO and arbitrary step scales;
`@bound` distances never overestimate (safe for raymarch steps, not exact offsets); if a deformation
pushes the Lipschitz constant above 1, divide the field or reduce the march step scale.

## 3. Shader hygiene rules

- **No `sin()` hashes.** Use `std_hash11/12/13` or integer PCG. Integer math is bit-exact across GPUs
  and stays stable at large coordinates; `fract(sin(dot(p, k)) * 43758.5453)` degrades and differs.
- **Keep `smoothstep` edges ordered** (`lo < hi`). Use `1.0 - smoothstep(lo, hi, x)` for falling ramps.
- **Guard NaN sources:** `normalize(vec3f(0.0))`, `pow` of negatives, `sqrt` of negatives, division
  by zero-length vectors, `atan(0, 0)`. Clamp denominators with `max(x, eps)` and fall back cleanly.
- **Keep `fwidth`/`dFdx`/`dFdy` out of non-uniform branches and loops**, or pass an explicit pixel
  size. Derivative functions must execute in uniform control flow.
- **Guard smooth operators:** `k <= 1e-6` returns exact `min`/`max`; zero-size segments/spacings
  degrade to safe defaults.
- **Bind groups:** cache per-resource bind groups keyed by target view identity / buffer generation
  (zero per-frame allocations in steady state). Never bind a texture as both attachment and sampled
  resource in the same pass; copy depth (`depth_copy`) when needed.
- **Pre-exposure:** write physical units into intermediate buffers and apply `G.exposure.x` once in
  the final composite (clouds and shafts both follow this contract).
- **Licence hygiene:** copy only code whose licence permits reuse and add attribution to
  `THIRD_PARTY_NOTICES.md`.

## 4. Visual review and GPU-budget protocol

1. **Warm up before judgement.** Run deterministic captures with fixed camera/time/seed and settled
   temporal history (`--converge`, `--warmup`); reset history on camera cuts.
2. **Inspect matched crops.** Compare on/off pairs (e.g. `vfog=off` vs `vfog=medium`) at the same
   time of day and view; check silhouettes for halo/dither patterns, not just overall brightness.
3. **Measure on the real GPU.** Run `nocturne_lab --bench` under
   `flock /data/nocturne/target/gpu.lock nice -n 10 ...`, `--seconds 3` or `4` max, and report:
   FPS, total GPU ms, and per-pass GPU times from `FrameStats::passes` (`clouds`, `shafts`, ...).
   Keep High preset >= 60 FPS at 1920x1200.
4. **Check complexity budgets.** Half-resolution volumetric shafts use 12/16/24 steps for
   Low/Medium/High and a 3x3 bilateral blur; keep per-pass budgets (`shafts` <= 1.0 ms,
   `clouds` <= 0.35 ms on the reference Arc/Intel integrated GPU).
5. **Evidence:** capture PNGs and radiance/luma metrics, not impressions; record any remaining
   limitations honestly.

## 5. Automated GPU shader-math QA

Run the headless stdlib suite (skips gracefully if no adapter exists):

```sh
flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render --test shader_stdlib
```

It compiles all three stdlib modules together in a real compute shader and verifies:
- SDF exactness at known interior/surface/exterior points and finite-difference `|grad|` bounds
  (exact primitives `| |grad|-1 | < 0.03`; `@bound` SDFs and smooth booleans `|grad| <= 1.05`),
  smooth boolean ordering and exact `k = 0` degeneracy;
- hash values in `[0,1)` with mean in `[0.42, 0.58]`, NaN/Inf-freedom across negative/zero/
  fractional/large inputs, and analytic noise derivatives matching central differences `< 0.02`;
- sRGB and Oklab round-trips, HG/dual-lobe phase positivity, and finite non-negative height-fog
  optical depth on horizontal, rising and falling rays;
- volumetric fans/shafts quality levels (`Off`/`Low`/`Medium`/`High`): zero wgpu validation errors,
  deterministic `Off` baseline, and a visibly brighter image for `High` over `Off`.

## 6. `glsl-studies` procedural reference catalog (MIT)

Nocturne's procedural PBR library and future material/effect shaders are ported from the MIT-licensed
procedural study collection at `/data/nocturne-scratch/refs/glsl-studies/` (see its `LICENSE` and
`credit.md`). Treat that tree as read-only reference: port the recipe into WGSL, procedural CPU synthesis
or engine code rather than copying shader files directly, and record any reused code in
`THIRD_PARTY_NOTICES.md`. Every study lives under `<domain>/lib/NN_name.glsl`; the curated index below maps
Nocturne domains to the exact reference files available for on-demand porting.

### 6a. Architecture & settlements (W6-5)

- `construction/lib/` — `01_dovetail_joint.glsl`, `02_mortise_and_tenon.glsl`, `03_scarf_joint.glsl`,
  `04_tongue_and_groove_boards.glsl`, `05_exposed_plywood_plies.glsl`, `06_lapped_corrugated_sheet.glsl`,
  `07_standing_seam_metal_fold.glsl`, `08_flemish_brick_bond.glsl`, `09_wedge_shaped_arch_stones.glsl`,
  `10_overlapping_slate_shingles.glsl`, `11_lead_strips_joining_stained_glass.glsl`,
  `12_dry_stone_wall.glsl`, `13_clay_roof_tiles.glsl`, `14_cobblestones.glsl`, `15_glass_curtain_wall.glsl`
  (already ported as the core masonry/roof presets in `texgen::materials`).
- `urban/lib/` — `01_asphalt_aggregate_and_tar_crack.glsl`,
  `02_board_formed_architectural_concrete.glsl`, `03_retroreflective_road_paint_beads.glsl`,
  `04_wet_asphalt_puddle_and_oil_slick.glsl`, `05_flaking_lime_plaster_over_lath.glsl`,
  `06_exposed_aggregate_sidewalk_slab.glsl`, `07_tactile_paving_truncated_domes.glsl`,
  `08_cast_iron_manhole_tread_pattern.glsl`, `09_weathered_terracotta_stucco_wash.glsl`,
  `10_expansion_joint_elastomeric_sealant.glsl`.
- `ceramics/lib/` — `01_crazed_celadon_crackle_glaze.glsl`, `02_tenmoku_oil_spot_glaze.glsl`,
  `03_kintsugi_gold_lacquer_seam.glsl`, `04_translucent_bone_china_backlit.glsl`,
  `05_unglazed_terracotta_with_grog.glsl`, `06_hand_blown_glass_seeds_and_striae.glsl`,
  `07_laminated_safety_glass_spiderweb.glsl`, `08_dichroic_kiln_fused_glass.glsl`,
  `09_acid_etched_frosted_glass_stencil.glsl`, `10_ash_glaze_drip_over_raw_clay.glsl`,
  `11_nerikomi_folded_colored_clay.glsl`, `12_crystalline_zinc_silicate_glaze_fans.glsl`,
  `13_sgraffito_slip_cross_section.glsl`, `14_vitrifying_kiln_cone_bending.glsl`,
  `15_wheel_thrown_porcelain_fluting.glsl`.

### 6b. Weather, wetness, wear & tracks (W6-4)

- `wear/lib/` — `01_directional_scuff_scratches.glsl`, `02_contact_wear_on_handled_high_spots.glsl`,
  `03_fretting_marks_around_a_joint.glsl`, `04_pitting_corrosion.glsl`, `05_copper_verdigris_runoff.glsl`,
  `06_salt_efflorescence_on_masonry.glsl`, `07_hard_water_rings.glsl`,
  `08_greasy_fingerprint_ridges.glsl`, `09_rain_cleaned_tracks_through_dust.glsl`,
  `10_soot_spreading_above_a_vent.glsl`, `11_lint_trapped_along_a_seam.glsl`, `12_rust_spread.glsl`,
  `13_lichen_growth.glsl`, `14_melting.glsl`, `15_charring_front.glsl`, `16_water_staining.glsl`.
- `ice/lib/` — `01_ribbed_icicle_growth.glsl`, `02_windward_rime_accretion.glsl`,
  `03_clear_glaze_around_a_wire.glsl`, `04_needle_ice_lifting_soil.glsl`, `05_buried_ice_lenses.glsl`,
  `06_pancake_ice_with_raised_rims.glsl`, `07_snowmelt_sun_cups.glsl`, `08_penitente_spikes.glsl`,
  `09_refrozen_granular_crust.glsl`, `10_compressed_footprint_with_displaced_snow.glsl`,
  `11_meltwater_channels_incised_into_ice.glsl`, `12_frost_flowers_on_sea_ice.glsl`,
  `13_frozen_methane_bubble_stacks.glsl`, `14_hair_ice_on_decaying_wood.glsl`,
  `15_faceted_depth_hoar_cups.glsl`, `16_rotten_candle_ice_columns.glsl`.
- `materials/lib/` weather-adjacent studies: `00_common.glsl`, `00_fibre.glsl`, `06_thinfilm.glsl`,
  `09_frost.glsl`, `18_dew.glsl` (wetness/frost/tracks modifiers).

### 6c. Metals, armour & props (W6-7)

- `metals/lib/` — `01_radial_turned_brushed_aluminum.glsl`, `02_galvanized_zinc_spangle.glsl`,
  `03_metallic_flake_clearcoat_car_paint.glsl`, `04_anodized_titanium_interference_finish.glsl`,
  `05_sand_cast_iron_stipple_and_parting_line.glsl`, `06_powder_coat_orange_peel_texture.glsl`,
  `07_engine_turned_perlon_guilloche.glsl`, `08_electroplated_chrome_blistering.glsl`,
  `09_case_hardened_color_bluing.glsl`, `10_lead_free_solder_fillet_and_flux.glsl`,
  `11_dendritic_solidification_front.glsl`, `12_peened_weld_toe_and_heat_tint.glsl`,
  `13_fatigue_fracture_beach_marks.glsl`, `14_forged_layered_damascus_billet.glsl`,
  `15_bronze_casting_shrinkage_porosity.glsl`.
- `textiles/lib/14_chainmail.glsl` (riveted 4-in-1 mail), `textiles/lib/15_sequins.glsl`,
  `metals/lib/14_forged_layered_damascus_billet.glsl`, `materials/lib/19_damascus.glsl`,
  `mechanical/lib/` (props/mechanisms: `01_mating_screw_threads.glsl` through
  `11_interleaved_hinge_knuckles.glsl`, including gears, ratchets, roller chain, springs and bearings).

### 6d. Textiles, cloth & leather (W6-1a)

- `textiles/lib/` — `01_stockinette_knit_loops.glsl`, `02_cable_knit_crossings.glsl`,
  `03_crochet_chain.glsl`, `04_bobbin_lace_junctions.glsl`, `05_terry_cloth_loop_pile.glsl`,
  `06_satin_stitch_embroidery_following_a_contour.glsl`, `07_zipper_teeth_and_slider.glsl`,
  `08_two_thread_lockstitch_seam.glsl`, `09_quilted_batting_between_stitches.glsl`,
  `10_woven_selvedge.glsl`, `11_unraveling_knit_with_a_dropped_stitch.glsl`, `12_velvet.glsl`,
  `13_corduroy.glsl`, `14_chainmail.glsl`, `15_sequins.glsl`,
  `16_leno_weave_twisted_warp.glsl`, `17_double_cloth_pocket_cutaway.glsl`,
  `18_tablet_woven_turning_band.glsl`, `19_needle_felt_barbed_entanglement.glsl`,
  `20_smocked_honeycomb_pleats.glsl`.
- `materials/lib/` — `01_feather.glsl`, `02_brocade.glsl`, `15_leather.glsl`, `00_fibre.glsl`;
  `fibres/lib/` — `01_milkweed_seed.glsl`, `02_spider_web_dew.glsl`, `03_silk_membrane.glsl`,
  `04_torn_paper_edge.glsl`, `05_glass_fibre_bundle.glsl`, `06_copper_wire_wool.glsl`,
  `07_carbon_fibre_tow.glsl`, `08_dry_grass_awns.glsl`, `09_hemp_rope_end.glsl`,
  `10_hyphal_mat.glsl`, `11_dandelion_seed_dispersal.glsl`; `fur/` and `skin/lib/` for hide/skin detail.

### 6e. Terrain, granular, stone, bark & ice

- `terrain/lib/` — 67 geomorphology studies from `01_glacial_trough.glsl` and `02_dune_sea.glsl`
  through `65_star_dune_slipfaces.glsl`, `66_inselberg_pediment.glsl`,
  `67_desert_pavement_wadi.glsl` (includes `04_clay_badlands.glsl`, `09_granite_tarn.glsl`,
  `10_polygon_tundra.glsl`, `12_folded_hogbacks.glsl`, `23_redwood_ravine.glsl`,
  `29_spruce_ice_lake.glsl`, `33_wet_slate_reed_bank.glsl`, `34_snow_ridge_patch_boundary.glsl`).
- `granular/lib/` — `01_dry_sand_avalanche_and_repose.glsl`,
  `02_wet_to_dry_sand_capillary_fringe.glsl`, `03_sorted_shingle_and_pebble_bed.glsl`,
  `04_impact_crater_in_flour_powder.glsl`, `05_soil_horizon_profile_cutaway.glsl`,
  `06_glowing_ash_and_charcoal_bed.glsl`, `07_coarse_sea_salt_hopper_flakes.glsl`,
  `08_roasted_coffee_grounds_heap.glsl`, `09_wind_sorted_ripple_crests.glsl`,
  `10_crumbling_dried_clay_clods.glsl`, `11_binary_grain_segregation_drum.glsl`,
  `12_grain_arch_at_hopper_throat.glsl`, `13_armored_bedload_imbrication.glsl`,
  `14_magnetic_iron_filing_chains.glsl`, `15_vibrated_standing_grain_heaps.glsl`.
- `minerals/lib/` — `01_agate_slice_with_bands_growing_inward_from_a_cavity.glsl`,
  `02_quartz_points_lining_a_geode.glsl`, `03_splitting_mica_sheets.glsl`,
  `04_intergrown_pyrite_cubes.glsl`, `05_porous_travertine.glsl`,
  `06_interlocking_granite_grains.glsl`, `07_garnet_crystals_embedded_in_schist.glsl`,
  `08_fossil_fragments_in_a_limestone_cut.glsl`, `09_crossed_metal_bands_in_an_etched_meteorite.glsl`,
  `10_branching_manganese_stains.glsl`, `11_oriented_inclusions_producing_a_star_sapphire.glsl`,
  `12_quartz_cluster.glsl`, `13_bismuth_hopper_crystal.glsl`, `14_labradorite.glsl`,
  `15_botryoidal_malachite_shell_cutaway.glsl`, `16_desert_rose_gypsum_blades.glsl`,
  `17_oolitic_limestone_grain_coats.glsl`, `18_tourmaline_watermelon_zoning.glsl`,
  `19_fibrous_satin_spar_gypsum.glsl`.
- `plants/lib/` — bark and foliage: `01_bark_lenticels.glsl`, `12_birch_bark.glsl`,
  `13_pine_bark_plates.glsl` (plus 19 other botanical studies); `leaves/lib/` (11 leaf forms);
  `growth/lib/` (11 growth studies including `09_ivy_across_a_brick_arch.glsl`).

### 6f. VFX, liquids & thermal phenomena

- `vfx_realistic/lib/` — `01_fuel_air_fireball_explosion.glsl`,
  `02_muzzle_flash_supersonic_blast.glsl`, `03_c4_shockwave_condensation_dome.glsl`,
  `04_napalm_ground_fire_wall.glsl`, `05_smoke_grenade_volumetric_plume.glsl`,
  `06_thermite_molten_spark_shower.glsl`, `07_artillery_dirt_geyser_impact.glsl`,
  `08_underwater_depth_charge_plume.glsl`, `09_jet_afterburner_mach_diamonds.glsl`,
  `10_phosphorus_airburst_tendrils.glsl`, `11_bent_duct_smoke.glsl`.
- `vfx_stylized/lib/` — `01_crimson_oni_blade_cleave.glsl`,
  `02_emerald_venom_acid_splash.glsl`, `03_solar_gold_holy_smite_pillar.glsl`,
  `04_violet_void_blackhole_pull.glsl`, `05_frost_teal_ice_nova_spikes.glsl`,
  `06_amber_earth_seismic_fissure.glsl`, `07_sakura_pink_healing_blossom.glsl`,
  `08_neon_magenta_plasma_grenade.glsl`, `09_jade_wind_tornado_ribbons.glsl`,
  `10_indigo_shadow_smoke_decoy.glsl`.
- `vfx_palette/lib/` — `01_arcane_slash_arc.glsl`, `02_arcane_shield_hex_barrier.glsl`,
  `03_arcane_blink_teleport_burst.glsl`, `04_arcane_ground_slam_sigil.glsl`,
  `05_arcane_homing_orb_trail.glsl`, `06_arcane_channeling_beam.glsl`,
  `07_arcane_buff_aura_vortex.glsl`, `08_arcane_meteor_impact_dome.glsl`,
  `09_arcane_chain_lightning_arc.glsl`, `10_arcane_portal_rift_vortex.glsl`.
- `vfx_animated/lib/` — `01_charge_and_release_energy_nova.glsl`,
  `02_orbiting_elemental_trinity_rings.glsl`, `03_propagating_flame_wave_corridor.glsl`,
  `04_breathing_nebula_magic_sphere.glsl`, `05_rapid_combo_slash_flurry.glsl`,
  `06_rising_phoenix_wing_flare.glsl`, `07_pulsing_emp_electromagnetic_grid.glsl`,
  `08_spiraling_water_dragon_vortex.glsl`, `09_morphing_liquid_mercury_singularity.glsl`,
  `10_summoning_circle_ascension_pillar.glsl`.
- `liquids/lib/` — `01_impact_splash_crown.glsl`, `02_expanding_capillary_wave_packet.glsl`,
  `03_coalescing_droplet_neck.glsl`, `04_rivulet_splitting_around_an_obstacle.glsl`,
  `05_pinned_drop_slipping_down_a_surface.glsl`, `06_capillary_bridge_between_solids.glsl`,
  `07_kelvin_ship_wake_behind_a_moving_point.glsl`, `08_shoreline_swash_and_retreat.glsl`,
  `09_circular_hydraulic_jump.glsl`, `10_liquid_sheet_breaking_into_ligaments.glsl`,
  `11_draining_vortex_funnel.glsl`, `12_deep_water_swell.glsl`, `13_shore_break.glsl`,
  `14_rain_rings_on_a_pond.glsl`, `15_river_riffle_over_cobbles.glsl`.
- `fluids/lib/` — `01_ink_stirred_with_a_stylus.glsl`, `02_vortices_behind_a_cylinder.glsl`,
  `03_two_vortices_merging.glsl`, `04_dense_dye_falling_through_water.glsl`,
  `05_shear_waves_between_colored_layers.glsl`, `06_warm_plumes_in_a_shallow_tank.glsl`,
  `07_viscous_fingers_in_a_narrow_gap.glsl`, `08_pouring_honey_onto_a_plate.glsl`,
  `09_two_wave_sources_in_a_basin.glsl`, `10_flooding_a_miniature_valley.glsl`,
  `11_breaking_a_tiny_dam.glsl`.
- `thermal/lib/` — `01_pahoehoe_lava_crust_folding.glsl`,
  `02_steel_heat_tempering_oxide_band.glsl`, `03_lichtenberg_electrical_breakdown.glsl`,
  `04_laminar_to_turbulent_candle_flame.glsl`, `05_jacobs_ladder_plasma_arc.glsl`,
  `06_cooling_blackbody_ember_cracks.glsl`, `07_thermal_schlieren_mirage_plume.glsl`,
  `08_incandescent_coiled_tungsten_filament.glsl`, `09_welding_arc_and_molten_slag_pool.glsl`,
  `10_corona_discharge_on_high_voltage_tip.glsl`.
- Supporting domains: `foams/lib/`, `optics/lib/`, `deformation/lib/`, `resonance/lib/`,
  `coupled/lib/`, `everyday/lib/`, `food/lib/`, `fungi_marine/lib/`, `microscopic/lib/`,
  `electronics/lib/`, `volumes/`, `showcases/`.

### 6g. Porting checklist

1. Read the study header and `credit.md`; keep the MIT attribution when porting a recipe.
2. Re-express noise/hash in exact integer/WGSL or `nocturne_procgen::noise` periodic primitives — never
   `sin()` hashes; keep coordinates on the unit torus `[0,1)^2` so every material tiles seamlessly.
3. Feed procedural materials into `texgen::kit::Pbr` (albedo sRGB, ORM AO/roughness/metallic/height) so
   normals, cavity AO and texture packing stay consistent with the 24 presets.
4. Put runtime shader effects in WGSL, register `.wgsl` files in `shader::FILES` / `shader::VARIANTS`
   and validate with `cargo test -p nocturne_render --lib` (naga, no GPU needed).
