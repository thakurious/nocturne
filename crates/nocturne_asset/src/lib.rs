//! nocturne_asset: importing models made outside the engine (binary glTF). Pure CPU.
//!
//! The glTF parser, the JSON parser and the PNG-to-material conversion are all in
//! this crate; the only third-party decoding is the `png` crate for image bytes.
//! See `glb` for what of the glTF 2.0 spec is supported and how coordinates map onto
//! the engine's conventions.

mod error;
mod glb;
mod image;
mod json;
mod lod; // W4-W6
mod ops;
mod pbr_pack;

pub use error::AssetError;
pub use glb::{
    clean_model, load_glb, load_glb_file, ImportedAnimChannel, ImportedChannelTarget, ImportedClip,
    ImportedInterpolation, ImportedJoint, ImportedMaterial, ImportedModel, ImportedPart, ImportedSkin,
    ImportedSocket, SkinVertexData,
};
pub use image::{decode_png, load_png_file, pack_orm, resize_texture};
pub use ops::{
    attach_png_set, attach_texture_set, dominant_facing, longest_extent, merge_parts_by_material, model_bounds,
    parse_materials_json, parse_parts_json, triangle_count, triangle_report, weld_vertices, Marker, MaterialMapping,
    PartMotion, PartsMap, WeaponMeta,
};
pub use ops::{parse_events_json, parse_parts_pose_json, ClipMoment, EventClip, EventClips, PartPoseSpec, PartsPoseMap}; // W4-W3
pub use lod::{build_lods, LodLevel, LodSettings}; // W4-W6
pub use pbr_pack::{
    load_pbr_pack, PbrTexturePack, DEFAULT_PBR_RESOLUTION, DEFAULT_PBR_ROUGHNESS,
};
