//! Procedural PBR texture-synthesis toolkit. OWNER: terrain + materials agent.
//!
//! Guide: RodZill4/material-maker. Its generator -> filter -> combiner graph vocabulary shaped `kit` (float
//! fields on the unit torus, tileable by construction); its shader-codegen machinery was not applicable.
//!
//! Texture-space conventions (document for UV authors): image row 0 is the TOP and +V is DOWN the image, which is
//! also the direction weathering runs (rust runs, water stains, drips all flow toward +V). Orient UVs so +V points
//! toward the ground on vertical surfaces. Normal maps are +Y up in image space (OpenGL), derived from the ORM
//! height field (alpha, 0.5 = mean surface); all features are defined in UV units so 256..2048 sizes differ only
//! in micro detail.
//!
//! The toolkit is generic: games define their own material look-up and recipes on top of `kit`.

pub mod graph;
pub mod kit;
pub mod materials;

pub use graph::*;

use nocturne_core::TextureData;

/// Packed tileable PBR texture set (albedo sRGB, normal linear +Y up, ORM linear: AO, roughness, metallic, height).
#[derive(Clone, Debug)]
pub struct TextureSet {
    pub albedo: TextureData,
    pub normal: TextureData,
    pub orm: TextureData,
}

#[cfg(test)]
mod tests;
