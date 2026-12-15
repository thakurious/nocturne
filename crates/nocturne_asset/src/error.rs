//! Error type for the asset crate. Kept in its own module so every other module can
//! name it without depending on the glTF loader.

use std::fmt;

#[derive(Debug)]
pub enum AssetError {
    Io(String),
    /// The file is well-formed enough to recognise but violates the format: truncated,
    /// inconsistent offsets, bad JSON. Never a panic.
    Format(String),
    /// Something the importer deliberately does not handle (JPEG images, point and line
    /// primitives). Callers can skip that piece and keep the rest.
    Unsupported(String),
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssetError::Io(s) => write!(f, "io: {s}"),
            AssetError::Format(s) => write!(f, "format: {s}"),
            AssetError::Unsupported(s) => write!(f, "unsupported: {s}"),
        }
    }
}

impl std::error::Error for AssetError {}
