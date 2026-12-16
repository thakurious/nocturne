# W7-1B: Universal Any-Topology Rigger, Geodesic Voxel Binding, GLB Writer & Deformation QA (`nocturne_rig`)

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_rig/src/**`
  - `crates/nocturne_rig/tests/**`
  - `crates/nocturne_rig/README.md`
- **DO NOT touch:** `Cargo.toml`, `Cargo.lock`, `docs/**`, `tools/**`, or any other crate (`nocturne_rig/Cargo.toml` already lists `nocturne_core`, `glam`, and dev-deps `nocturne_asset`, `nocturne_procgen`).
- **Rules:** `0` compiler warnings, `0` `unsafe`, deterministic, pure Rust, `nice -n 10` on all commands.

---

## 1. Objective

Build `crates/nocturne_rig` — Nocturne's clean-room MIT **universal any-topology rigging, skin-binding, GLB export, and automated QA crate** supporting BOTH humanoids (*Elden Ring* armored warriors) AND arbitrary complex creatures (quadruped winged Stag-Wyverns, spiders, dragons, mechs).

---

## 2. Architecture & Required Modules

### 2.1 `src/skeleton.rs` — Universal Any-Topology Skeleton, Limits & Dual-Quaternion Math
- `JointRole`: `Pelvis`, `Spine`, `Chest`, `Neck`, `Head`, `Jaw`, `ClavicleL`, `ClavicleR`, `UpperArmL`, `UpperArmR`, `UpperArmTwistL`, `UpperArmTwistR`, `ForearmL`, `ForearmR`, `ForearmTwistL`, `ForearmTwistR`, `HandL`, `HandR`, `ThighL`, `ThighR`, `ThighTwistL`, `ThighTwistR`, `ShinL`, `ShinR`, `FootL`, `FootR`, `ToeL`, `ToeR`, `WingShoulderL`, `WingShoulderR`, `WingElbowL`, `WingElbowR`, `WingWristL`, `WingWristR`, `WingTipL`, `WingTipR`, `Tail(u8)`, `Plume(u8)`, `Custom(u16)`.
- `SwingTwistLimit`: `swing_y_rad: f32`, `swing_z_rad: f32`, `twist_min_rad: f32`, `twist_max_rad: f32`, plus `clamp_rotation(local_rot: Quat, twist_axis: Vec3) -> Quat` (exact swing-twist decomposition so elbows never bend backwards and shoulders never hyper-twist!).
- `JointDesc`: `name: String`, `parent: Option<usize>`, `role: JointRole`, `bind_local: Transform`, `inverse_bind: Mat4`, `limit: Option<SwingTwistLimit>`, `bone_length: f32`.
- `SocketDesc`: `name: String`, `parent_joint: usize`, `local: Transform` (e.g. `hand_r_grip`, `hilt_secondary`, `blade_base`, `blade_tip`, `cape_pin_l`, `cape_pin_r`, `mouth_vfx`).
- `Skeleton`:
  - Validates topological ordering (every `parent < index`), computes exact `bind_globals()` and `inverse_bind` matrices, evaluates `compute_global_poses(local_poses: &[Transform]) -> Vec<Mat4>` and `compute_skin_dual_quats(local_poses: &[Transform]) -> Vec<DualQuat>`, and provides `socket_world_transform(socket_name, global_poses)`.
  - `DualQuat`: `real: Quat`, `dual: Quat` — `from_mat4`, `from_trs`, `blend4(dqs, joints, weights)` (hemisphere-aligned, exact normalization), `transform_point`, `transform_dir` (matching GPU DQS math bit-for-bit!).
  - Factory templates for testing & authoring: `Skeleton::humanoid_warrior()` (~58 joints including clavicles, twist bones, toes, plume, weapon/cape sockets) and `Skeleton::winged_quadruped_wyvern()` (~72 joints: 5 spine, 3 neck, head+jaw, 4 digitigrade legs, 2×5-bone wings, 8-bone whip tail).

### 2.2 `src/gvb.rs` — Geodesic Voxel Binding (SIGGRAPH 2013) + Rigid-Plate Locking + Clothing Transfer
- `BindConfig`:
  - `voxel_resolution: usize` (default `96`, range `48..144`),
  - `falloff_power: f32` (default `3.0`),
  - `smooth_iterations: usize` (default `4`, topology-aware Laplacian smoothing),
  - `smooth_factor: f32` (default `0.45`),
  - `max_influences: usize` (`4`),
  - `rigid_islands: Vec<RigidIslandRule>` (lock named/detected rigid mesh components such as helmet, cuirass, pauldrons, vambraces, greaves to a single bone with `w = 1.0` so steel plates NEVER rubber-stretch!).
- `SkinWeights`: `joints: Vec<[u16; 4]>`, `weights: Vec<[f32; 4]>`, `rigid_mask: Vec<bool>`.
- **Algorithm (Clean-Room Geodesic Voxel Binding):**
  1. Rasterize input `MeshData` triangles into a solid interior+surface 3D voxel grid (flood-fill exterior from bounding padding so interior voxels are exact even on thick limbs!).
  2. Detect connected mesh islands (connected components via vertex-position welding / shared edges). Any island flagged rigid (or matching `RigidIslandRule`) is bound strictly `100%` (`w = [1.0, 0, 0, 0]`) to its closest valid bone!
  3. For organic/deformable meshes: project every bone segment `(parent_pos -> joint_pos)` into occupied interior voxels, then run **multi-source weighted Dijkstra strictly through occupied voxels** (26-neighbor connectivity with Euclidean step costs `1, sqrt(2), sqrt(3)` — NEVER crossing empty air gaps between thighs, armpits, or torso/arms!).
  4. Map each vertex to its nearest occupied voxel's top-4 closest bones with inverse geodesic distance weighting `1 / (d^p + eps)`, normalize, and run `smooth_iterations` of **graph-Laplacian smoothing** over the mesh connectivity (respecting rigid-island boundaries so organic cloth/skin smooths without pulling rigid armor plates!).
  5. `transfer_weights_from_body(garment: &MeshData, body: &MeshData, body_weights: &SkinWeights) -> SkinWeights`: smoothly transfers weights from an underlying rigged body mesh onto draped soft clothing layers (fixing the W9 detached-garment failure!).

### 2.3 `src/qa.rs` — Automated Mesh QA & 12-Pose Combat Deformation Stress QA
The **hard automated rejection gate** ensuring ZERO mesh bugs and ZERO body/skinning bugs:
- `MeshQaReport` (`verify_mesh_topology(mesh: &MeshData, max_tris: usize)`):
  - Checks: `is_consistent()`, `0` NaN/Inf positions/normals/tangents/UVs, `0` degenerate zero-area triangles, non-manifold edge count (edges shared by `> 2` triangles), boundary/open edge count, unit-length normals, and triangle budget.
- `DeformationQaConfig` & `DeformationQaReport` (`verify_rig_deformation(mesh: &MeshData, skeleton: &Skeleton, weights: &SkinWeights, config: &DeformationQaConfig)`):
  - Automatically generates **12 extreme stress poses** tailored to the skeleton's `JointRole`s (for humanoids: T-pose, overhead greatsword raise `155°`, cross-body slash, `180°` forearm/wrist twist, deep squat/roll `125°` knee flex, torso `60°` coil, lunge split, etc.; for quadrupeds/winged beasts: prowl crouch, full rear-up `70°`, wing full-spread & fold, `270°` coiled tail whip, jaw wide-open `50°`, pounce landing compression!).
  - Evaluates CPU Dual-Quaternion Skinning (`DualQuat::blend4`) on every pose and measures:
    - `inverted_triangles: usize` (triangle normal flipped `> 110°` relative to adjacent deformed ring or signed volume inversion — **MUST be `0`!**),
    - `max_organic_area_stretch: f32` (ratio of deformed to rest triangle area on organic vertices — target `< 2.8`),
    - `max_rigid_plate_strain: f32` (edge-length change ratio on `rigid_mask == true` triangles — **MUST be `< 0.01` = `< 1%`!**),
    - `max_weight_sum_error: f32` (`< 1e-4`),
    - `non_finite_vertices: usize` (`== 0`),
    - `passed: bool` + detailed human-readable diagnostics for every failing pose/triangle!

### 2.4 `src/glb_export.rs` — Clean glTF 2.0 `.glb` Rigged Asset Exporter
- `export_rigged_glb(name: &str, parts: &[RiggedGlbPart], skeleton: &Skeleton) -> Vec<u8>`:
  - Writes a 100% spec-compliant binary glTF 2.0 `.glb` containing `POSITION`, `NORMAL`, `TANGENT`, `TEXCOORD_0`, `JOINTS_0` (`u16x4`), `WEIGHTS_0` (`f32x4`), `indices` (`u32`), `skins` (`joints`, `inverseBindMatrices`), joint hierarchy `nodes`, socket child nodes with `extras.nocturne_socket = true`, and embedded PNG PBR textures (when supplied)!
  - Must round-trip cleanly through `nocturne_asset::load_glb`!

---

## 3. Acceptance Criteria

- **A1 (Unit & Integration Tests — `tests/rig_qa_tests.rs`):**
  1. `dual_quat_matches_rigid_transform_and_avoids_candy_wrapper_pinch`: verifies `DualQuat::blend4` preserves `>= 98%` cross-sectional radius of a cylinder twisted `180°` (vs LBS collapsing to `0%`!).
  2. `gvb_prevents_cross_gap_thigh_and_armpit_weight_leakage`: builds a 2-leg + torso + 2-arm humanoid mesh with legs separated by only `4 cm` and arms close to torso; runs `bind_geodesic_voxel`; verifies **0%** of left-thigh vertices receive right-thigh weights (`weight < 0.01`) and **0%** of arm vertices leak onto ribcage!
  3. `rigid_plate_locking_keeps_steel_armor_zero_strain_under_12_poses`: attaches rigid shoulder pauldrons & breastplate islands over a deformable torso/arm mesh; verifies `verify_rig_deformation` passes with `max_rigid_plate_strain < 0.001` (`0.1%`) and `inverted_triangles == 0` across all 12 extreme combat poses!
  4. `winged_quadruped_creature_binds_and_passes_12_pose_stress_qa`: builds a synthetic winged quadruped Stag-Wyvern mesh (torso, 4 digitigrade legs, 2 wings, 8-segment tail, neck+head) and binds to `Skeleton::winged_quadruped_wyvern()`; verifies clean weight separation between wings/torso/legs/tail and `verify_rig_deformation` passes with `0` inverted triangles!
  5. `clothing_weight_transfer_handles_layered_garments`: transfers weights from rigged torso onto a separate draped tunic shell; verifies smooth finite weights with `sum == 1.0`.
  6. `export_rigged_glb_roundtrips_cleanly`: exports a rigged multi-part mesh + skeleton + sockets to `.glb` bytes and verifies valid glTF 2.0 binary container header/JSON/accessors (and parses cleanly with `nocturne_asset::load_glb`!).
  7. `gvb_perf_budget_20k_tris`: binds a `~20,000`-triangle humanoid mesh at `voxel_resolution = 96` in **`< 2.5 s`** in `--release`.
- **A2 (Hygiene & Gates):**
  - `nice -n 10 cargo test --release -p nocturne_rig` — all tests pass, **0 warnings**, **0 `unsafe`**.
  - `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
