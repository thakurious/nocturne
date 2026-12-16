//! Shared fracture configuration: solid vs hollow-shell modes and interior fracture relief.

use glam::Vec3;

/// High-level fracture topology.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FractureMode {
    /// Solid convex Voronoi cells (the classic `fracture_mesh` path).
    Solid,
    /// Hollow shell / plank fracture with the given wall/plank thickness in metres.
    HollowShell { wall_thickness: f32 },
}

impl Default for FractureMode {
    fn default() -> Self {
        Self::Solid
    }
}

/// Options for jagged interior fracture relief and fracture topology.
///
/// `fracture_roughness` is the peak interior displacement in metres. Keeping it at `0.0` (the default)
/// preserves the exact planar interior faces of the legacy convex Voronoi fracture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FractureOptions {
    /// Peak normal displacement of interior fracture vertices in metres (`0.0` = flat legacy faces).
    pub fracture_roughness: f32,
    /// Base noise frequency in cycles per metre for the multi-octave relief field.
    pub relief_frequency: f32,
    /// Optional wood grain axis: when set, relief ridges are stretched along this direction.
    pub grain_axis: Option<Vec3>,
    /// Solid Voronoi cells or a hollow plank/shell decomposition.
    pub mode: FractureMode,
}

impl Default for FractureOptions {
    fn default() -> Self {
        Self {
            fracture_roughness: 0.0,
            relief_frequency: 15.0,
            grain_axis: None,
            mode: FractureMode::Solid,
        }
    }
}

impl FractureOptions {
    /// Chipped stone relief (typical roughness `0.015..=0.035` m).
    pub fn stone(fracture_roughness: f32) -> Self {
        Self {
            fracture_roughness: fracture_roughness.max(0.0),
            relief_frequency: 15.0,
            grain_axis: None,
            mode: FractureMode::Solid,
        }
    }

    /// Splintered wood relief (typical roughness `0.006..=0.012` m) with longitudinal ridges.
    pub fn wood(fracture_roughness: f32, grain_axis: Vec3) -> Self {
        let g = if grain_axis.is_finite() && grain_axis.length_squared() > 1e-8 {
            grain_axis.normalize()
        } else {
            Vec3::Y
        };
        Self {
            fracture_roughness: fracture_roughness.max(0.0),
            relief_frequency: 22.0,
            grain_axis: Some(g),
            mode: FractureMode::Solid,
        }
    }

    /// Override the fracture topology (for example `FractureMode::HollowShell`).
    pub fn with_mode(mut self, mode: FractureMode) -> Self {
        self.mode = mode;
        self
    }
}
