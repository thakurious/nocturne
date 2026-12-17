# nocturne_rig

Universal any-topology rigging, Geodesic Voxel Binding (SIGGRAPH 2013), rigid armor plate locking,
Dual-Quaternion Skinning math, glTF 2.0 `.glb` rigged export, and automated Mesh + 12-Pose Combat
Deformation Stress QA. Pure Rust (`0` `unsafe`, deterministic, `0` warnings).

Planned in `docs/wave7/WAVE7_MASTER_PLAN.md` and `docs/wave7/W7-1B-universal-rigger-and-qa.md`.

## Modules

- `src/skeleton.rs`: `JointRole`, `SwingTwistLimit::clamp_rotation` (exact swing-twist
  decomposition), `JointDesc`, `SocketDesc`, `Skeleton`
  (`humanoid_warrior()` ~58 joints, `winged_quadruped_wyvern()` ~72 joints),
  `bind_globals`, `compute_global_poses`, `compute_skin_dual_quats`,
  `socket_world_transform`, and `DualQuat` (`from_mat4`, `from_trs`, hemisphere-aligned
  `blend4`, `transform_point`, `transform_dir`).
- `src/gvb.rs`: `BindConfig`, `RigidIslandRule`, `SkinWeights`,
  `bind_geodesic_voxel` (solid interior voxelization via exterior flood-fill, connected
  mesh island locking, 26-neighbor multi-source geodesic Dijkstra strictly through occupied
  voxels, inverse-distance top-4 weights, graph-Laplacian smoothing),
  `enforce_jaw_separation` (welded surface-geodesic separation of the mandible from the
  upper snout/head when a skeleton provides a `jaw_tip` socket), `uv_seam_groups` /
  `unify_uv_seam_weights` (deterministic 1 cm/10^-4 m position-weld clustering and unified
  top-4 seam weights so coincident UV-seam vertices never tear apart) and
  `transfer_weights_from_body` for layered clothing.
- `src/qa.rs`: `MeshQaReport` / `verify_mesh_topology` (consistency, NaN/Inf, degenerates,
  non-manifold and boundary edges, unit normals, triangle budget) and
  `DeformationQaConfig` / `DeformationQaReport` / `verify_rig_deformation` (12 extreme
  combat poses through CPU DQS measuring inverted triangles, organic area stretch,
  maximum stretched edge ratio, rigid-plate strain, weight-sum error, non-finite vertices
  and maximum UV-seam crack opening in millimetres).
- `src/glb_export.rs`: `RiggedGlbPart`, `GlbPbrMaterial`, `export_rigged_glb` writing
  `POSITION`, `NORMAL`, `TANGENT`, `TEXCOORD_0`, `JOINTS_0` (`u16x4`), `WEIGHTS_0`
  (`f32x4`), indices, `skins` with `inverseBindMatrices`, joint hierarchy nodes, socket
  child nodes (`extras.nocturne_socket = true`), materials and embedded PNG textures.

## Types and functions

| Name | Module | Purpose |
| --- | --- | --- |
| `Skeleton` | `skeleton` | Universal skeleton with bind globals, inverse binds and pose evaluation |
| `JointDesc` | `skeleton` | Joint name, parent, role, bind TRS, inverse bind, limit and bone length |
| `SocketDesc` | `skeleton` | Named local attachment on a joint |
| `JointRole` | `skeleton` | Semantic bone role for humanoids and arbitrary creatures |
| `SwingTwistLimit` | `skeleton` | Exact swing-twist rotation clamp |
| `DualQuat` | `skeleton` | Rigid dual-quaternion math and 4-influence blending |
| `BindConfig` | `gvb` | Voxel resolution, falloff, smoothing and rigid-island rules |
| `RigidIslandRule` | `gvb` | Selects connected islands locked 100% to one anchor joint |
| `SkinWeights` | `gvb` | Per-vertex joints, weights and rigid mask |
| `bind_geodesic_voxel` | `gvb` | Geodesic Voxel Binding with rigid-plate locking |
| `enforce_jaw_separation` | `gvb` | Surface-geodesic lower-jaw / upper-head weight separation using the `jaw_tip` socket |
| `uv_seam_groups` | `gvb` | Deterministic coincident-position weld clusters for UV-seam duplicates |
| `unify_uv_seam_weights` | `gvb` | Average and unify top-4 weights across every UV-seam cluster |
| `transfer_weights_from_body` | `gvb` | Barycentric + smoothed garment weight transfer |
| `MeshQaReport` | `qa` | Mesh topology QA metrics and diagnostics |
| `verify_mesh_topology` | `qa` | Hard topology QA gate |
| `DeformationQaConfig` | `qa` | Deformation QA thresholds |
| `DeformationQaReport` | `qa` | 12-pose deformation stress QA results |
| `PoseQaReport` | `qa` | Per-pose metrics |
| `verify_rig_deformation` | `qa` | 12-pose CPU DQS deformation stress gate |
| `RiggedGlbPart` | `glb_export` | One skinned mesh part + material for `.glb` export |
| `GlbPbrMaterial` | `glb_export` | PBR factors and optional PNG textures |
| `export_rigged_glb` | `glb_export` | Export rigged multi-part `.glb` bytes |
