# W10 guide notes

Task: `docs/wave4/W10-props-in-level.md`.

I used no guide from `/data/blueprintbin/library` for this task: the work is a substitution of already-imported meshes
and materials inside the existing scene builder (`crates/kestrel/src/scene.rs`), using `kiln_asset::load_glb_file` /
`build_lods` and the renderer's existing `upload_mesh_lods` and `create_imported_material` (both already documented in
`crates/kestrel/README.md` and `crates/kiln_render/README.md`). The two guide references in `scene.rs`'s module comment
predate this task and were not consulted.
