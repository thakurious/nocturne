## Verdict

**usable with limits** — it rigs clean single-mesh A-pose humanoids at 5k–250k triangles into a 22-joint skeleton, normalised skin weights and 10 clips, but refuses separate clothing shells and narrow-stance legs and deforms badly around the shoulders in `heavy_attack`.

1. Synthetic fixture: `local-autorig`, 22 joints, 10 clips, 0.222 s, 182.8 MB peak RSS (reproduces the repository pipeline-test expectation).
2. 5 of 8 real-mesh runs verified: realistic male (21,160 tris), realistic female (21,160), stylized male (25,000), male decimated to 5,000 tris, male subdivided to 250,000 tris; all five pass every skeleton threshold (joints inside or ≤2 cm, mirror ≤0.823 %H, ratios 0.841–1.204, wrist ≤0.35 %H, ankle plan distance ≤1.08 %H) and weight sum (0 error) / ≤4 influences.
3. Two real-mesh runs refused with `needs-pins`: stylized female (`fused_legs`) and realistic male with a separate inflated shirt + backpack box (`detached_large_island`); the Poly Haven `gothic_statue` was refused as `static-preview` with five reason codes.
4. Weights: zero arm/leg cross-bleed on the male, 5k and 250k meshes; 0.39–0.47 % arm bleed and 0.77 % left-leg→right-leg bleed on female; 3.34 % left-leg→right-leg bleed on stylized male; strongest-joint-correct share on a limb segment drops to 0.23–0.27 on `toe_r` and 0.50–0.75 on `upperarm`.
5. Deformation: in `heavy_attack` (t = 0.2 s) closed-mesh volume falls 5.73–7.61 %, worst-5 spikes reach 9.2 cm (male) to 23.3 cm (female) at the armpit, and edges reach 12.7×–87.0× rest length (0.96–1.64 % of edges outside 0.5–1.6×); `jump` top spikes reach 4.1–12.4 cm and `walk` mid-stride 2.2–6.1 cm.
6. Cost is low: 0.214–1.539 s and 160.4–275.5 MB peak RSS for 5k–250k triangles (single process, unoptimised TypeScript); no install script, browser, Electron or hosted service was used.

## How to run it

Everything lives under `/data/kestrel-scratch/w4-W9/`; nothing from VoxaGame was copied into `R` (`R` = the workspace root). The clone is `/data/kestrel-scratch/w4-W9/VoxaGame` at commit `8cdf212af92a5410f4789d000f5974449124c548` (2026-12-15 14:59:53 +0800, "Keep VoxaGame authors working across immutable playable checkpoints (#89)").

Driver packages were installed only in `/data/kestrel-scratch/w4-W9/driver/` with `--ignore-scripts` (55 MB `node_modules`: `@gltf-transform/core`, `extensions`, `functions` 4.5.1, `draco3dgltf` 1.5.9, `tsx` 4.23.16, `zod` 3.25.76, `acorn` 8.19.2); `VoxaGame/node_modules` is a symlink to that folder. `driver/tsconfig.json` maps `@pressmake/protocol` to the clone's TypeScript sources, so no repository build or `pnpm install` was run.

```bash
R=/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d
TSX=/data/kestrel-scratch/w4-W9/driver/node_modules/.bin/tsx
TS=/data/kestrel-scratch/w4-W9/driver/tsconfig.json
W=/data/kestrel-scratch/w4-W9

# 1. clone (recorded hash)
git clone --depth 1 https://github.com/VoxaAILabs/VoxaGame $W/VoxaGame && git -C $W/VoxaGame rev-parse HEAD

# 2. driver: synthetic fixture, then rig any static GLB
nice -n 10 $TSX --tsconfig $TS $R/tools/rigger_trial/make_fixture.ts $W/set/synthetic.glb a-pose --tris 3200 --height 0.45 --offset 0.8,-0.3,0.4
nice -n 10 $TSX --tsconfig $TS $R/tools/rigger_trial/rig.ts $W/set/synthetic.glb $W/out/synthetic.glb --height 1.75
nice -n 10 $TSX --tsconfig $TS $R/tools/rigger_trial/rig.ts <input.glb> <output.glb> [--yaw DEG] [--pins file.json] [--height M]

# 3. test-set export, measurement, pictures
nice -n 10 /home/saurabh/.local/bin/blender -b --python $R/tools/rigger_trial/export_meshes.py
nice -n 10 python3 $R/tools/rigger_trial/measure.py <rigged.glb> --json <measure.json>
nice -n 10 /home/saurabh/.local/bin/blender -b --python $R/tools/rigger_trial/render_glb.py -- <rigged.glb> $R/captures/w4-W9/<mesh> <mesh>
```

`rig.ts` prints one JSON line (mode, status, route, reasonCodes, diagnosticZh, warnings, seconds, timingsMs, peakRssMb, landmarks, 22 joint world positions read back from the output GLB, counts, metrics). Raw driver and measurement JSONs for every run are in `captures/w4-W9/results/`. The test meshes were built with `export_meshes.py` (Blender 5.3 headless, base topology, multires removed for the realistic meshes) from the CC0 Human Base Meshes bundle v1.4.1 (`https://download.blender.org/demo/asset-bundles/human-base-meshes/human-base-meshes-bundle-v1.4.1.zip`, SHA-256 `811f43accbb31a88266d932f8f5563b2d13586fca0ba2693aad1f5fe582b3515`) and from Poly Haven `gothic_statue` fetched with `R/tools/fetch_polyhaven.py fetch gothic_statue`. All commands were prefixed with `nice -n 10`; render runs used Cycles CPU, 3 fixed threads, 24 samples, 1200×1200 (no GPU). Pictures are in `captures/w4-W9/<mesh>/` (6 per verified mesh, 36 PNGs; none for the three refused inputs because no rigged GLB was produced).

## What the rigger is

Public entry point: `runLocalHumanoidAutoRig(inputBytes: Uint8Array, options?: LocalHumanoidRigOptions): Promise<LocalHumanoidRigResult>` in `packages/core/src/humanoid-rig/engine.ts`. It calls, in order: `decodeAndAnalyzeActorGlb` (`glb-geometry.ts`) → `preflightAndFitHumanoidPose` (`pose-fitter.ts`) → `computeGeodesicVoxelSkinWeights` (`voxel-skinner.ts`, 64 grid, retried at 96 when limb gaps are sub-voxel) → `retargetAndBakeMotionPack` (`retarget-ik.ts`) → `bakeAndVerifyRiggedGlb` (`glb-baker.ts`). A worker wrapper (`runLocalHumanoidAutoRigInWorker`, `worker-runner.ts` + `rig-worker.ts`) exists but was not exercised.

Options: `targetHeightMeters` (default 1.75, the input is uniformly scaled to it), `facingYawDeg` (default 0; rotation about +Y applied before landmark fitting), `posePreset` (`"a-pose"` default hint or `"t-pose"`, only a warning if the detected pose differs), `landmarkOverrides` (13 pins `head, chin/neck, pelvis, shoulderL/R, elbowL/R, wristL/R, kneeL/R, ankleL/R`, `symmetric` defaults true and mirrors a one-sided pin across the pelvis X plane, optional `facingYawDeg`), `budgets` (see limits), `originalSourceGlbSha256`, `signal`/`cancelFlag`/`onPhase` cancellation hooks.

Result modes: `status` is one of `verified` (route `local-autorig`, `bytes` present, post-bake verifier passed), `needs-pins` (route `static-preview`, no bytes; fused/ambiguous/asymmetric limbs or missing branches; `landmarks` returned so a user can move pins), `static-preview` (route `static-preview`; non-humanoid shape from simultaneous aspect + leg + arm failures, or decode failure), `failed` (route `static-preview`; malformed/non-self-contained GLB, budgets, voxel budget/leak, weight/bind/clip validation, cancellation). `route` is typed `"local-autorig" | "existing-rig" | "static-preview"`, but `runLocalHumanoidAutoRig` never returns `existing-rig`. `reasonCodes` use 25 names (`malformed_glb`, `not_self_contained`, `no_drawable_geometry`, `nonfinite_geometry`, `unsupported_primitive_mode`, `budget_exceeded`, `unsupported_skin_inheritance`, `multi_body_ambiguous`, `aspect_out_of_band`, `ambiguous_orientation`, `missing_arm_branch`, `missing_leg_branch`, `fused_arm_torso`, `fused_legs`, `fused_limb_gap`, `fused_weapon_or_garment`, `asymmetric_limbs`, `unsupported_seed`, `detached_large_island`, `voxel_budget_exceeded`, `voxel_leak_unrecoverable`, `skin_weight_error`, `bind_pose_error`, `clip_validation_failed`, `intake_rejected`, `cancelled`). `diagnosticZh` is one of two fixed Chinese strings: `"姿势或肢体粘连较严重，建议微调关节点或重新生成 A-Pose"` (fused/pose) or `"绑骨未通过变形检查，已保留原模型"` (decoder/voxel/bake failure). Successful output carries 22 canonical deformation joints (`hips, spine, spine1, spine2, neck, head, clavicle_l, upperarm_l, lowerarm_l, hand_l, clavicle_r, upperarm_r, lowerarm_r, hand_r, thigh_l, calf_l, foot_l, toe_l, thigh_r, calf_r, foot_r, toe_r`), 8 ordinary socket child nodes, a skin with exact IBMs, and 10 clips (`idle, walk, run, jump, guard, light_attack, heavy_attack, special_attack, hit, ko`).

Canonical actor space is +Y up, +Z front, +X actor-left, metres, grounded minY = 0, centred in X/Z. Blender's Human Base Meshes face −Y, and Blender's glTF exporter maps that to +Z, so no `--yaw` was needed on any test mesh; all four successful A-pose base meshes were detected as `a-pose` with no explicit yaw.

Input limits (`DEFAULT_RIG_BUDGETS` in `glb-geometry.ts`): file ≤ 100 MiB; ≤ 600,000 vertices; ≤ 300,000 triangles; ≤ 256 primitives/instances; ≤ 2,048 nodes; ≤ 64 scenes; ≤ 8,192 accessors; ≤ 16,384 bufferViews; ≤ 256 buffers/images/materials; ≤ 128 MiB decoded accessor bytes; max triangle-box work ≤ 18,000,000; fallback weight ratio ≤ 0.25; voxel resolution 64 or 96. Input must be a self-contained binary GLB (no external URIs, data URIs allowed), TRIANGLES only, no existing skin/weights/morph targets/animations, no shared mesh across two nodes, no GPU instancing. Geometry screening: aspect W/H in 0.30–1.38 and D/H in 0.06–0.62 (otherwise `aspect_out_of_band`), automatic orientation check (warns/refuses `ambiguous_orientation` if depth > 1.12× width and depth > 0.38H), legs must separate over 55 % of slices in y 0.08–0.34H with ≥1.85 voxel cells air gap at 64/96 (else `fused_legs`), arms need A-pose angle 15–74° below horizontal or level T-pose with 3D air gaps (else `fused_arm_torso`/`fused_limb_gap`), arm length 0.16–0.56H, left/right arm and leg length symmetry within 25 % (`asymmetric_limbs`), one full-height body (`multi_body_ambiguous`). Zero-area triangles are ignored; open shells are allowed (synthetic fixture is open). Note the source comment says "zero external native dependencies"; GLB reading/writing goes through `@gltf-transform/*` and a Draco WASM decoder.

## Test set

| Mesh | Source | Licence | Triangles | Pose / notes |
|---|---|---|---|---|
| `synthetic` | VoxaGame `test-fixtures.ts` `buildStaticHumanoidGlb({variant:"a-pose", targetTriangles:3200, heightMeters:0.45, rootOffset:[0.8,-0.3,0.4]})` | Apache-2.0 (repository code) | 3,276 | A-pose, arms 43.45° below horizontal; 14 separate open capsule tubes; baseline |
| `realistic_male` | Blender Human Base Meshes bundle v1.4.1, `GEO-body_male_realistic` base topology (multires removed) | CC0 1.0 (bundle README and asset metadata) | 21,160 | A-pose (rigger: 67.5°/68.3° below horizontal = low A-pose, ~22° from body); 40 pre-weld seam components |
| `realistic_female` | bundle, `GEO-body_female_realistic` base topology (multires removed) | CC0 1.0 (asset metadata) | 21,160 | A-pose (69.0°/69.0° below horizontal); 10,590 pre-weld components in glTF (split vertices, welded to 10,582) |
| `stylized_male` | bundle, `GEO-body_male_stylized` | CC0 1.0 per asset metadata (bundle also embeds a Rain Rig CC-BY 4.0 note; see Licence notes) | 25,000 | A-pose (71.8°/71.9° below horizontal); narrow inner-leg gap 5.5 cm passed on 96 grid |
| `stylized_female` | bundle, `GEO-body_female_stylized` | CC0 1.0 per asset metadata (same note) | 25,000 | A-pose; inner-leg gap 4.2–4.4 cm at y 0.30–0.34H; no arms' pose measured because refused |
| `male_clothing` | realistic male + `Shirt` (torso and upper-arm vertices duplicated, inflated 1.5 cm along normals, 3,730 tris) + `Backpack` rigid box touching the back (12 tris) | CC0 1.0 | 24,902 | A-pose; three separate mesh objects/components in one GLB |
| `male_5k` | realistic male, Triangulate + Decimate Collapse to 5,000 tris | CC0 1.0 | 5,000 | A-pose (69.9°/70.4°); boundary-test low poly |
| `male_250k` | realistic male, Subsurf level 2 (338,720 tris) then Decimate to 250,000 to stay under the 300k limit | CC0 1.0 | 250,000 | A-pose (70.0°/70.6°); boundary-test high poly |
| `gothic_statue` | Poly Haven `gothic_statue`, 1k glTF via `tools/fetch_polyhaven.py fetch`, `https://polyhaven.com/a/gothic_statue` | CC0 1.0 (Poly Haven) | 27,739 | Standing statue/relief-like single mesh, 1.48 × 1.56 × 1.72 m; not an A/T-pose humanoid; intended refusal |

Step 3c (realistic male with arms lowered to 20° and 60° from the body) was **skipped as the specification allows**: the bundle contains no armature at all (`ARMATURE` objects: 0; its `Skeleton - Realistic` collection holds 135 separate bone-shaped meshes, not a rig for the body), so the body cannot be re-posed with its own rig.

## Results

`measure.py` reads only the output GLB. "Inside" is a generalized winding number ≥ 0.5 on the position-welded surface (for open shells such as the synthetic fixture, the nearest-face outward-normal signed distance < 0 also counts); anything else passes only if unsigned distance to a triangle ≤ 2 cm. Mirror symmetry is L vs mirrored R around the pelvis X in % of measured mesh height H (1.75 m for all rigs). Ratios are joint-to-joint segment lengths. Wrist distance is nearest vertex in the distal 18 % of lateral reach per side. Ankle threshold is horizontal distance from the ankle joint to the nearest floor-contact vertex (y ≤ minY + 1 %H); ankle height is always the rigger's fixed `0.06 H` = 10.5 cm (6.0 %H), and 3D distance to the nearest floor vertex is 8.9–10.0 cm — if "within 4 %H of floor contact" is read as 3D, all rigs fail that vertical reading. Weights regions are a position-only Voronoi partition of vertices to the 22 rest bone segments. Poses: `walk` frame 15 at t = 0.5 s (clip midpoint of 31 frames, 1.0 s), `jump` frame 13 at t = 0.4 s (max hips height, 30 frames, 0.9 s), `heavy_attack` frame 12 at t = 0.2 s (nearest key to the authored impact peak p = 0.44 of 0.4667 s). Deformation uses our own numpy LBS with the GLB's IBMs and animation keyframes (rest reconstruction max error 5.1e-8 m). Edges/volume/spikes use exact-position-welded topology.

### Modes, cost, skeleton and weights

| Mesh | Mode (reason codes) | Time s | Peak MB | Joints inside/≤2 cm | Mirror worst %H | Ratios ua/fa, th/sh | Wrist %H L/R | Ankle plan %H L/R | Weight sum err / max infl / dup | Max cross-bleed | Min segment correct |
|---|---|---|---|---|---|---|---|---|---|---|---|
| synthetic | local-autorig | 0.222 | 182.8 | pass (0 fail) | 0.781 pass | 1.054/1.069, 1.139/1.139 pass | 2.43/2.41 pass | 0.14/0.16 pass | 0.0 / 4 / 0 pass | 0 % | 0.667 (toe no verts) |
| realistic_male | local-autorig | 0.347 | 169.3 | pass (0 fail) | 0.823 pass | 0.891/0.891, 1.198/1.204 pass | 0.34/0.35 pass | 0.31/0.07 pass | 0.0 / 4 / 0 pass | 0 % | 0.229 (`toe_r`) |
| realistic_female | local-autorig | 0.520 | 182.1 | pass (0 fail) | 0.264 pass | 0.841/0.845, 1.157/1.158 pass | 0.13/0.14 pass | 0.27/0.06 pass | 0.0 / 4 / 0 pass | 0.774 % legs | 0.435 (`toe_r`) |
| stylized_male | local-autorig | 0.635 | 187.6 | pass (0 fail) | 0.089 pass | 0.988/0.988, 1.174/1.174 pass | 0.26/0.29 pass | 0.32/0.30 pass | 0.0 / 4 / 0 pass | 3.34 % legs | 0.343 (`toe_r`) |
| stylized_female | needs-pins (`fused_legs`) | 0.335 | 173.9 | — | — | — | — | — | — | — | — |
| male_clothing | needs-pins (`detached_large_island`) | 0.179 | 168.3 | — | — | — | — | — | — | — | — |
| male_5k | local-autorig | 0.214 | 160.4 | pass (0 fail) | 0.781 pass | 0.865/0.865, 1.188/1.193 pass | 0.14/0.17 pass | 1.08/0.93 pass | 0.0 / 4 / 0 pass | 0 % | 0.271 (`toe_r`) |
| male_250k | local-autorig | 1.539 | 275.5 | pass (0 fail) | 0.793 pass | 0.865/0.869, 1.186/1.192 pass | 0.11/0.08 pass | 0.11/0.05 pass | 0.0 / 4 / 0 pass | 0.120 % legs | 0.239 (`toe_r`) |
| gothic_statue | static-preview (`aspect_out_of_band`, `fused_legs`, `fused_arm_torso`, `fused_limb_gap`, `fused_weapon_or_garment`) | 0.234 | 176.0 | — | — | — | — | — | — | — | — |

Skeleton and weight thresholds were met by all five verified real meshes; details: voxel resolution 64 on all except stylized_male (96); fallback vertices 0 and fallback ratio 0 on all; `maxBindPoseErrorMeters` 2.2e-8–5.3e-8; `maxWeightSumError` 0; `maxFootPlantDriftMeters` ≤ 5.2e-8; `maxCombatWristErrorMeters` ≤ 6.8e-8; output GLB contains 1 skin, 22 joints, 10 animations, 32 nodes.

Cross-bleed detail (>0.01 weight on a bad joint) from `measure.py`: female left arm→right side/any leg 24/5,124 = 0.468 %, right arm→left/any leg 20/5,128 = 0.390 %, left leg→right leg 53/6,849 = 0.774 %; stylized male left leg→right leg 284/8,504 = 3.34 %; male_250k left leg→right leg 25/20,793 = 0.120 %; arm→leg and leg→arm was 0 on every mesh. Per-segment strongest-joint correctness on the realistic male: lowerarm 0.986/0.968, hand 0.793/0.939, calf 0.960/0.963, thigh 0.860/0.842, foot 0.752/0.722, upperarm 0.646/0.635, toe 0.594/0.229.

### Deformation (walk / jump / heavy_attack)

| Mesh | Walk stretch share; volume Δ; worst spike | Jump stretch share; volume Δ; worst spike | Attack stretch share; volume Δ; worst spike | Max edge ratio walk/jump/attack | Rest worst spike (cm) |
|---|---|---|---|---|---|
| synthetic | 0.098 %; n/a (open); 10.05 cm | 0.118 %; n/a (open); 9.69 cm | 0.628 %; n/a (open); 9.69 cm | 1.71 / 1.82 / 3.25 | 9.50 (open capsule rims) |
| realistic_male | 0.337 %; +1.719 %; 2.88 cm | 0.466 %; +0.657 %; 4.10 cm | 0.961 %; +7.113 %; 9.22 cm | 2.94 / 6.70 / 12.75 | 2.41 |
| realistic_female | 0.378 %; +0.729 %; 6.11 cm | 0.668 %; +1.284 %; 12.44 cm | 1.178 %; +6.356 %; 23.31 cm | 7.45 / 17.25 / 28.52 | 1.62 |
| stylized_male | 0.269 %; +1.398 %; 2.24 cm | 0.541 %; +0.780 %; 6.70 cm | 1.109 %; +7.606 %; 12.81 cm | 3.58 / 9.12 / 16.63 | 1.46 |
| male_5k | 0.467 %; +1.538 %; 6.13 cm | 0.960 %; +1.192 %; 11.84 cm | 1.640 %; +6.350 %; 21.16 cm | 5.39 / 8.97 / 18.57 | 6.14 |
| male_250k | 0.301 %; +1.195 %; 5.08 cm | 0.530 %; +1.614 %; 10.68 cm | 0.975 %; +5.730 %; 19.05 cm | 24.04 / 45.86 / 86.97 | 1.00 |

Volume change is `|V_posed − V_rest| / V_rest` on the welded closed mesh; all real bodies are closed, the synthetic fixture is not (14 uncapped capsule tubes), so its volume is N/A. Rest worst spike is reported to separate geometry baseline (e.g. 5k decimation) from deformation; the specification's spike value is the posed one. The full worst-5 lists and all 14 limb-segment shares per mesh are in `captures/w4-W9/results/*.measure.json`.

Pictures: 36 PNGs in `captures/w4-W9/<mesh>/` for the six verified meshes (synthetic, realistic_male, realistic_female, stylized_male, male_5k, male_250k), each `rest_front.png`, `rest_side.png` (emissive bone cylinders/spheres offset along the orthographic view axis so they draw in front), `weights.png` (per-vertex strongest-joint colour, 22-colour HSV palette, checked numerically: 86–97 % of foreground pixels have RGB saturation > 0.3), `walk.png`, `jump.png`, `attack.png`. Blender imported every rigged GLB with `{'FINISHED'}`, 22 bones, 22 vertex groups, 10 actions and no importer warnings or errors in the logs. I cannot view images, so I do not describe how they look; numeric sanity: all 1200×1200, foreground share 6.5–15.9 %, mean luma 0.38–0.49 (not black).

## Where it breaks

1. **Separate clothing shell is refused as a detached island.** `male_clothing` → `needs-pins`, `reasonCodes: ["detached_large_island"]`, warning `"Detected 1 large disconnected island(s) outside the main body."`, `diagnosticZh: "姿势或肢体粘连较严重，建议微调关节点或重新生成 A-Pose"`. Decoding the input shows the body (21,160 tris, 1.906 m²) is `body-core`; the inflated shirt shell (3,730 tris, 1.027 m², bounds ×0.376 ×0.732–1.513 ×0.243) is `unknown-large`; the 12-tri backpack box (0.49 × 0.42 × 0.23 m in canonical space, surface area 0.835 m²) is misclassified `draped-cloth` by the rear-cape rule (`maxY ≥ 0.58H`, `centroid.z ≤ −0.04H`, `sy ≥ 0.18H`), not `rigid-small`. In `glb-geometry.ts` touching-component clustering is skipped once a standalone full-height body exists (`if (standaloneBodies.length === 0)`), so any touching garment or rigid add-on component is never merged into the body and a >12 %-area island raises `detached_large_island` before fitting.
2. **Narrow-stance stylized legs are refused (`fused_legs`).** `stylized_female` → `needs-pins`, `reasonCodes: ["fused_legs"]`, same Chinese diagnostic. Its inner-leg air gap is 4.2–5.4 cm over y = 0.30–0.34 H (0.027–0.042 m at H = 1.617 on the input; canonical 4.6–5.9 cm), below the rigger's clearance test (needs ≥1.85 voxel cells at the 96 grid, i.e. ~3.4 cm plus the grid-centre offset; the 64-grid pass already flagged it and the engine's automatic 96-grid retry still returned `fused_legs`). The stylized male with a ~5.5 cm gap at 0.34 H passed at 96.
3. **Statue is refused cleanly, with five reason codes.** `gothic_statue` → `static-preview`, `reasonCodes: ["aspect_out_of_band", "fused_legs", "fused_arm_torso", "fused_limb_gap", "fused_weapon_or_garment"]`, `diagnosticZh: "姿势或肢体粘连较严重，建议微调关节点或重新生成 A-Pose"`. Input depth/height is 1.56/1.72 = 0.91 > 0.62 (`aspect_out_of_band`), and its silhouette has no separate A/T arms or two legs. This refusal works as intended.
4. **Heavy shoulder deformation in the baked clips.** On every accepted real mesh `heavy_attack` at t = 0.2 s loses 5.73–7.61 % volume and produces 9.22–23.31 cm spikes; female's worst vertices are at `x = ±0.204…0.213, y ≈ 1.15, z ≈ −0.04` in the armpit/chest, one weighted `{spine1 0.37, spine 0.29, spine2 0.21, hips 0.13}` next to another weighted `{upperarm_r 0.49, lowerarm_r 0.27, spine1 0.13, spine 0.10}`. The geodesic skinner's anatomical zone mask + top-4 Gaussian falloff creates a sharp spine/upper-arm boundary that tears when the arm goes overhead and the torso twists. Maximum edge stretch reaches 12.7× (male), 28.5× (female), 87.0× (250k) while 0.96–1.64 % of edges exceed 1.6× or fall below 0.5×. Jump spikes reach 12.44 cm on female; walk 6.11 cm.
5. **Limb-segment ownership is weak at toe and upper arm.** Strongest-joint-correct share on `toe_r` is 0.229 (male), 0.271 (5k), 0.239 (250k) and on `upperarm_l/r` 0.50–0.75; proximity-based regions partly overlap joints, but the right toe region is clearly split between `foot_r` and `toe_r` (left toe 0.594 on male vs right 0.229). Stylized male has 3.34 % of left-leg-region vertices with >0.01 weight on a right-leg joint; female has 0.39–0.47 % arm→opposite/leg bleed.
6. **Ankle height is fixed rather than fitted.** The rigger places `foot_l/r` at `minY + 0.06 H` = 10.5 cm (6.0 %H) and `toe_l/r` at 0.035 H; horizontal placement is within 0.05–1.08 %H of the floor-contact patch (passes the 4 %H threshold), but 3D distance to the nearest floor vertex is 8.9–10.0 cm (5.1–5.7 %H) if the threshold is read in 3D.
7. **Unsupported paths not exercised on real meshes:** T-pose (all Blender base meshes come in A-pose and the bundle has no rig for 3c re-posing), landmark pin overrides (`--pins` was implemented in `rig.ts` but no run used pins), Draco-compressed inputs (README fixtures test Draco; our inputs were uncompressed), worker-thread mode, and multiple-primitive input where one primitive is a separate material region (our inputs were single-material; realistic_female/male have vertex splits but one primitive).

## What a Rust port needs

Files actually exercised in `packages/core/src/humanoid-rig/` (all pure TypeScript except the imports below):

| File | Lines | Functions/entry points exercised |
|---|---|---|
| `engine.ts` | 300 | `runLocalHumanoidAutoRig` (the public entry; all 5 phases; phase/cancel plumbing not triggered) |
| `types.ts` | 358 | `CANONICAL_22_JOINTS`, `CANONICAL_22_PARENTS`, `CANONICAL_22_JOINT_INDEX`, `CANONICAL_SOCKET_NODES`, `CANONICAL_CLIP_NAMES`, `CANONICAL_COMBAT_CLIP_MAP`, two `LOCAL_RIG_DIAGNOSTIC_*_ZH` strings, type contracts |
| `math.ts` | 433 | Vec3/Quat/Mat4 ops, `qFromTwoVectors`, `qSlerp`, `qClampSwingTwist`, `qFromAxisAngle`, `buildAnatomicalBasisQuat`, `computeInverseBindMatrix`, `m4FromTRS`, `m4Mul`, `m4TransformPoint`, `m4NormalMatrix3` |
| `glb-geometry.ts` | 1,621 | `decodeAndAnalyzeActorGlb`, `resolveRigBudgets`, `prevalidateGlbHeaderAndBudgets`, `buildPositionalWeld`, `computeConnectedComponents`, `matchPositionalBoundaryEdges`, `separateCoincidentIslands`; component classification and body-core isolation (the failing 1 and 2 paths) |
| `pose-fitter.ts` | 1,443 | `preflightAndFitHumanoidPose` (legs, torso/neck/head, arm trace, T/A pose detect, aspect/symmetry/asymmetry checks), `buildBodyCoreSliceGrid`, `extractHorizontalSliceBlobs`, `minBlobCellGap`, `computeLandmarkRevision`, `buildFittedSkeletonFromLandmarks`, `isPointSupportedByGeometry` (`applyLandmarkOverrides` not exercised) |
| `voxel-skinner.ts` | 1,067 | `computeGeodesicVoxelSkinWeights` (SAT `triangleIntersectsCubeSAT`, flood-fill/leak guard, 18-neighbour chamfer, anatomical masks `isInAnatomicalZone`, trilinear sample, top-4 quantised weights, detached-island handling) |
| `cc0-motion-pack.ts` | 966 | `CC0_MOTION_CLIPS` (10 procedural clips, `sampleFrame`, markers), `buildClipSampleTimes`, `createCanonicalSourceSkeleton`, curve helpers |
| `retarget-ik.ts` | 761 | `retargetAndBakeMotionPack`, `retargetLocalRotation`, `retargetWorldRotation`, `evaluateSkeletonFK`, `solveTwoBoneChainLocalRotations`, `computeRetargetedArmWristTarget`, `clampPointToArmReachEnvelope`, `clampHipHeightForPlantedFeet`, `applyArmCombatIk`, `applyPlantedFootIk`, `isCombatWristContactFrame` |
| `glb-baker.ts` | 544 | `bakeAndVerifyRiggedGlb` (IBM computation, vertex bind check, clip/contact validation, glTF asset rebuild with `prune`/`unpartition`, structural `inspectGlbBufferAsync` gate, 10 animation samplers) |
| **Subtotal core** | **7,493** | |

Additional files used only to build the synthetic baseline and read/write GLBs, which a Rust port must replace or re-implement: `test-fixtures.ts` 392 (baseline fixture only; not needed in engine); `../glb.ts` 1,513 (`inspectGlbBufferAsync`, `readGlbDocument`, `DRACO_EXTENSION`, `getDracoDecoderModule`, `parseGlbDocumentJson` via protocol, accessor verification, strict geometry inspection; also drags in `../image-probe.ts` 530, `../sandbox.ts` 829, `../voxa-humanoid-skeleton.ts` 472 and `../gltf-accessors.ts` 134); `@pressmake/protocol/src/node-hash.ts` 682 (only `sha256Hex` is used by the rigger, but the module re-exports zod-backed schemas and also pulls `glb-layout.ts` 63 and `draco-limits.ts` 75). Not exercised: `worker-runner.ts` 203, `rig-worker.ts` 63, `index.ts` 10, the two test files 196 + 1,005.

Outside libraries actually called at run time: `@gltf-transform/core` 4.5.1 (`Document`, `Logger`, `NodeIO`, `PropertyType`), `@gltf-transform/extensions` 4.5.1 (`ALL_EXTENSIONS`, `EXTTextureWebP`), `@gltf-transform/functions` 4.5.1 (`prune`, `unpartition`), `draco3dgltf` 1.5.9 through the repository's `getDracoDecoderModule()` (WASM decoder is initialised on every `inspectGlbBufferAsync` call even for uncompressed inputs; Draco encoder only in test-fixtures), Node built-ins (`node:crypto` SHA-256, `node:fs/promises`, `node:path`), and `tsx` 4.23.16 as the TypeScript runner. No neural network, no native addon in the rigger itself; the heavy loop is single-threaded TypeScript on one core.

A Rust port therefore needs: GLB reader/writer with skin + animation accessor emission (Kiln has a GLB reader in `kiln_asset`; it lacks skinned-mesh/animation output and Draco decode), `glam`-style math, the 7,493 lines of geometry/pose/voxel/IK/clip/baker logic, plus a skinning/animation runtime in the renderer (wave 7a.1) to use the result. The failing clothing-island path and the sharp armpit weight boundary are in `glb-geometry.ts` (clustering/classification) and `voxel-skinner.ts` (`isInAnatomicalZone` + weighting sigma), so a port that only translates the code inherits both limits.

## Licence notes

Repository `LICENSE` (201 lines) is the unmodified Apache License, Version 2.0 text (no copyright line inside the license body; opening `"Apache License / Version 2.0, January 2004 / http://www.apache.org/licenses/"`). Repository `NOTICE` text as found:

```text
VoxaGame
Copyright 2026 VoxaGame Contributors

This product includes software developed for VoxaGame
(https://github.com/VoxaAILabs/VoxaGame).

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```

`THIRD_PARTY_NOTICES.md` also carries a CC0 1.0 dedication for the first-party motion pack `packages/core/src/humanoid-rig/cc0-motion-pack.ts` (`pressmake-cc0-combat-pack-v1`, the 10 clips baked into every rigged GLB); its code constant is `CC0_PACK_LICENSE = "CC0-1.0"`. The roadmap's note that copyright lines also name "Fei Kang and PressMake Contributors" refers to `packages/core/package.json` (`@pressmake/core`) and the motion-pack dedication text ("the PressMake authors"); the root `NOTICE` itself only says "VoxaGame Contributors".

Test mesh licences: Blender Studio Human Base Meshes bundle v1.4.1, downloaded from `https://download.blender.org/demo/asset-bundles/human-base-meshes/human-base-meshes-bundle-v1.4.1.zip` (linked from the Blender demo-files asset bundles page; `www.blender.org` returned HTTP 403 to scripts, so the download.blender.org index was used). The `.blend` contains a `README` text: "All provided assets are public domain under the CC0 license. The minimum supported Blender version is 4.2!"; the four asset collections' metadata each report `license = CC0` (authors Dan Ulrich / Julien Kaspar in asset metadata, descriptive only). One caution: the `.blend` also embeds a `License` text saying "The Rain Rig is released under the Creative Commons Attribution 4.0 license. © Blender Foundation | cloud.blender.org" — the stylized female collection description says it is based on the character "Rain", so if the stylized meshes are shipped rather than used as trial inputs, re-check the CC0 vs CC-BY 4.0 status; the realistic male/female have no such note. Poly Haven `gothic_statue` (`https://polyhaven.com/a/gothic_statue`, fetched via `tools/fetch_polyhaven.py`, `info.json` license `"CC0 1.0 (Poly Haven publishes its models as CC0)"`) is CC0 1.0. The synthetic fixture is generated by Apache-2.0 repository code; our generated `.glb` test files stayed in `/data/kestrel-scratch/w4-W9/set/` and are not shipped in the workspace.
