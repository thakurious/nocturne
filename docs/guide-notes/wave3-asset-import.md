# Wave 3 guide notes: asset import (kiln_asset)

The job was a from-scratch binary glTF 2.0 importer: JSON parser, GLB container, accessors,
meshes, node hierarchy, materials and PNG textures, plus mesh helpers. Notes below cover every
guide I opened.

## Blueprint Bin guides

## asset-streaming (guides/engine-core/asset-streaming)
- Used for: nothing in code.
- Adopted: nothing.
- Not used / wrong / missing: the guide is about scheduling asynchronous file loads across frames
  with per-channel queues (sokol). This crate loads a whole .glb synchronously on the calling
  thread, which is what the shell needs at startup; there is no frame to stall. It says nothing
  about glTF, buffer layout, materials or textures.
- Helpfulness: 0
- Counterfactual: identical. I would not have looked here for a parser.

## node-graph-materials (guides/editors-tools/node-graph-materials)
- Used for: nothing in code.
- Adopted: nothing.
- Not used / wrong / missing: both implementations compile a node graph into shader source. The
  importer consumes finished PBR factors and texture images, so the graph is upstream of it and
  already baked out by the time a .glb exists.
- Helpfulness: 0
- Counterfactual: identical.

## texture-atlas-packing (guides/editors-tools/texture-atlas-packing)
- Used for: nothing in code.
- Adopted: nothing.
- Not used / wrong / missing: guillotine rectangle packing for sprite atlases. The weapon textures
  are already authored as single images (2048 for the vx9 set, 512 for the pistol), and the
  renderer owns how they land in its arrays. Packing them here would fight that.
- Helpfulness: 0
- Counterfactual: identical.

## perceptual-image-downsampling (guides/distinct-look/perceptual-image-downsampling)
- Used for: nothing in code. `resize_texture` (crates/kiln_asset/src/image.rs) is a box filter down
  and bilinear up, with an sRGB decode/encode round trip for albedo and renormalisation for normals.
- Adopted: nothing. The guide's five-pass SSIM error-diffusion downscaler is a perceptual trick for
  shrinking screenshots, and it is the wrong tool for PBR channels: roughness and metalness are
  data, not pictures, and a normal map has to stay a unit vector, which that method does not
  guarantee.
- Not used / wrong / missing: no mention of linear-light filtering, normal renormalisation, or the
  ORM packing this engine uses.
- Helpfulness: 1 (it confirmed that a naive box filter is a defensible choice rather than something
  I was overlooking)
- Counterfactual: the same resampler. I already knew albedo must be filtered in linear light.

## External references

## glTF 2.0 specification (Khronos, https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html)
- Used for: the whole loader, crates/kiln_asset/src/glb.rs. Chunk types and padding, accessor
  component types and normalisation divisors (127, 255, 32767, 65535), the byteStride rule, sparse
  accessors, primitive modes 4/5/6 and their winding, the tangent `w` handedness, the
  metallic-roughness texture channel layout (G roughness, B metallic), occlusion in R, normal
  texture scale, and the two material extensions.
- Adopted: those layouts and the rule that unknown chunks and extensions are skipped rather than
  fatal. `KHR_materials_emissive_strength` multiplies `emissiveFactor`; `KHR_materials_transmission`
  and `alphaMode: BLEND` set `ImportedMaterial::translucent`.
- Not used / wrong / missing: the spec does not say what to do with a file that breaks its own
  rules. Every bounds check and the "skip this primitive, keep going" behaviour is mine.
- Helpfulness: 5. This is the document the format is defined by; guessing it would have been wrong
  in the details (normalisation divisors, sparse layout, strip winding alternation).
- Counterfactual: I know the broad shape of glTF, but the exact byte layouts and the extension
  reading would have been trial and error against the sample files, and the first wrong guess
  would have shipped.

## PNG specification, used indirectly through the png crate's README and source
- Used for: crates/kiln_asset/src/image.rs. `Transformations::EXPAND | STRIP_16` collapses palette,
  low bit depth and 16-bit down to 8-bit channels, and the importer only has to expand grey and
  grey-alpha to RGBA.
- Adopted: that split of work. The crate does filtering and deinterlacing; channel meaning stays
  here.
- Not used / wrong / missing: nothing in it describes the engine's texture conventions, so the
  sRGB-versus-linear decision and the ORM repack are not derivable from it.
- Helpfulness: 3
- Counterfactual: I would have written the same call. The crate's API is small enough to learn by
  reading it.

## What no guide covered

- Parsing glTF at all: the container, the JSON, accessors, sparse accessors, the node hierarchy and
  the material model. Nothing in the library is about interchange formats.
- The tangent-space convention match between glTF and this engine (`bitangent = cross(normal,
  tangent.xyz) * w`), including what to do when an exported tangent is not orthogonal to its normal.
- glTF's texture channel order versus the engine's ORM order, and the decision to put a flat 0.5 in
  the height channel when the source has no height map.
- Which way the supplied gun models face and how big they are. That had to be measured from the
  files (see the report): the vx9 low poly faces -Z and is 0.84 m, the vx9 hero faces +X and is
  1.17 m, the pistol faces -Z and is 0.38 m.
- Mesh hygiene: degenerate triangles, NaN, non-unit normals, out-of-range indices. The files do
  contain degenerate triangles (5 in vx9.glb, 26 in vx9_low.glb, 22 in mk4), which no guide mentions.
- A JSON parser with surrogate-pair handling and a depth limit. No guide discusses parsing.
