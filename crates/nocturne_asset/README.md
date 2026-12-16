# nocturne_asset

Imports models made outside the engine: a from-scratch binary glTF 2.0 (`.glb`) parser, JSON parser, PNG texture
decoder/packer and mesh/material helpers. Pure CPU; the only geometry decoding dependency is the `png` crate for
image bytes. Also includes helpers for the supplied weapon metadata JSON files.

## Modules

- `src/glb.rs`: GLB container, accessors, node hierarchy, triangle primitives (list/strip/fan), materials and embedded/URI PNG textures; `load_glb`, `load_glb_file`, `ImportedModel`, `ImportedPart`, `ImportedMaterial`, `clean_model`; W7-1A skeletal skins (`SkinVertexData`, `ImportedSkin`, `ImportedJoint`, `ImportedSocket`) and animation clips (`ImportedClip`, `ImportedAnimChannel`, `ImportedChannelTarget`, `ImportedInterpolation`).
- `src/json.rs`: internal JSON parser with depth limit and escape handling.
- `src/image.rs`: `decode_png`, `load_png_file`, `resize_texture`, `pack_orm` (engine ORM channel layout).
- `src/ops.rs`: `triangle_count`, `triangle_report`, `model_bounds`, `longest_extent`, `dominant_facing`, `weld_vertices`, `merge_parts_by_material`, `attach_texture_set`, `attach_png_set`, `parse_parts_json`, `parse_materials_json`.
- `src/error.rs`: `AssetError` (`Io`, `Format`, `Unsupported`).
- `src/lib.rs`: public re-exports.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `load_glb_file` | `pub fn load_glb_file(path: &std::path::Path) -> Result<ImportedModel, AssetError>` | Load a `.glb` from disk, resolving relative image URIs next to the file. |
| `load_glb` | `pub fn load_glb(name: &str, bytes: &[u8]) -> Result<ImportedModel, AssetError>` | Load a `.glb` already held in memory. |
| `ImportedModel` | `pub struct ImportedModel` | Imported model: `name`, `parts`, `materials`, `warnings`, `skins`, `clips`. |
| `ImportedPart` | `pub struct ImportedPart` | One drawable node primitive: `name`, `mesh`, `material`, `local` transform, optional `skin_index` and `skin_data`. |
| `ImportedMaterial` | `pub struct ImportedMaterial` | PBR factors, optional albedo/normal/ORM `TextureData`, `translucent` flag. |
| `SkinVertexData` | `pub struct SkinVertexData` | Per-vertex `joints: Vec<[u16; 4]>` and normalized `weights: Vec<[f32; 4]>` (each row sums to 1.0). |
| `ImportedSkin` | `pub struct ImportedSkin` | Skin `name`, ordered `joints`, and attached `sockets`. |
| `ImportedJoint` | `pub struct ImportedJoint` | Joint `name`, `node_index`, parent joint index, `bind_local` transform, `inverse_bind` matrix. |
| `ImportedSocket` | `pub struct ImportedSocket` | Named socket attached to a joint (`joint_index` + relative `local` transform). |
| `ImportedClip` | `pub struct ImportedClip` | Named animation clip with `duration_s` and `channels`. |
| `ImportedAnimChannel` | `pub struct ImportedAnimChannel` | Animated joint index, keyframe `times`, interpolation mode and target values. |
| `ImportedChannelTarget` | `pub enum ImportedChannelTarget` | `Translation`, `Rotation` or `Scale` output value arrays. |
| `ImportedInterpolation` | `pub enum ImportedInterpolation` | `Step`, `Linear` or `CubicSpline`. |
| `triangle_count` | `pub fn triangle_count(model: &ImportedModel) -> usize` | Total triangles over every part. |
| `triangle_report` | `pub fn triangle_report(model: &ImportedModel) -> Vec<(String, usize)>` | Per-part triangle counts for inspection. |
| `model_bounds` | `pub fn model_bounds(model: &ImportedModel) -> Aabb` | Bounding box of the model in its local space. |
| `attach_png_set` | `pub fn attach_png_set(model: &mut ImportedModel, dir: &std::path::Path, stem: &str) -> Result<(), AssetError>` | Attach `<stem>_albedo.png`, `<stem>_normal.png`, `<stem>_orm.png` to every material. |
| `parse_parts_json` | `pub fn parse_parts_json(text: &str) -> Result<PartsMap, AssetError>` | Read the weapon moving-parts metadata JSON (pivots, travel, sockets). |
| `parse_materials_json` | `pub fn parse_materials_json(text: &str) -> Result<WeaponMeta, AssetError>` | Read the weapon material marker map JSON. |
| `load_png_file` | `pub fn load_png_file(path: &std::path::Path, srgb: bool) -> Result<TextureData, AssetError>` | Decode a standalone PNG as an engine `TextureData` (sRGB or linear). |

## Tests

- `nice -n 10 cargo test --release -p nocturne_asset` — W7-1A adds `glb::tests::parses_glb_skins_weights_sockets_and_animation_clips` (in-memory rigged 2-bone cylinder with JOINTS_0, normalized u8 WEIGHTS_0, inverseBindMatrices, sockets and LINEAR rotation/translation animation). Full suite: 0 failed, 0 warnings, 0 unsafe.
- `nice -n 10 cargo run --release -p nocturne_samples --example load_model` prints part/material counts and geometry
  for `assets/props/wooden_crate_01/wooden_crate_01.glb` (13 parts, 11 materials, 8568 triangles, 1 warning; measured).

## Feature limits

- Binary glTF 2.0 (`.glb`) only; there is no separate `.gltf` + external `.bin` path.
- Triangle primitives in modes 4/5/6 only; points and lines are skipped with warnings.
- PNG images only; JPEG textures are reported unsupported for that texture and the material field stays `None`.
- Skins, JOINTS_0/WEIGHTS_0 (u8/u16 joints; f32/u8/u16 weights normalized to 1.0), inverse bind matrices, socket nodes (`extras.nocturne_socket` or empty child nodes of joints) and animation clips (translation/rotation/scale, STEP/LINEAR/CUBICSPLINE) are imported in W7-1A. Morph targets, cameras and lights are not imported.
- `translucent` is only a flag; the renderer has no glass/transmission pass yet, so callers decide how to draw it.
- Synchronous loading on the calling thread; no streaming or async asset scheduler.
- Paths and JSON helpers target the bundled weapon files; arbitrary steel-guns material JSONs need `ops` parsing checks.
