//! Cloth material parameters and named presets.

/// Physical and aerodynamic parameters of a fabric.
///
/// `stretch_stiffness` is the neo-Hookean membrane stiffness (mu) used by the
/// NeDO energy gradient and mapped to an XPBD compliance by the fast solver.
/// `bend_stiffness` is the dihedral bending weight (N m / rad): the NeDO hinge
/// energy is `0.5 * bend_stiffness * hinge_length * angle^2` while XPBD uses
/// `compliance = 1 / bend_stiffness`.
/// `drag` is the normal aerodynamic coefficient and `lift` the tangential one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothMaterial {
    pub density: f32,
    pub stretch_stiffness: f32,
    pub bend_stiffness: f32,
    pub drag: f32,
    pub lift: f32,
    pub friction: f32,
}

impl ClothMaterial {
    /// Light, low-drag silk.
    pub const SILK: ClothMaterial = ClothMaterial {
        density: 0.12,
        stretch_stiffness: 800.0,
        bend_stiffness: 0.0008,
        drag: 0.85,
        lift: 0.18,
        friction: 0.45,
    };

    /// Everyday woven linen.
    pub const LINEN: ClothMaterial = ClothMaterial {
        density: 0.20,
        stretch_stiffness: 1400.0,
        bend_stiffness: 0.0020,
        drag: 1.00,
        lift: 0.22,
        friction: 0.55,
    };

    /// Medium-weight wool (tunic / skirt).
    pub const WOOL: ClothMaterial = ClothMaterial {
        density: 0.30,
        stretch_stiffness: 2000.0,
        bend_stiffness: 0.0100,
        drag: 1.05,
        lift: 0.24,
        friction: 0.60,
    };

    /// Heavy hero cloak.
    pub const HEAVY_CLOAK: ClothMaterial = ClothMaterial {
        density: 0.28,
        stretch_stiffness: 2400.0,
        bend_stiffness: 0.0120,
        drag: 1.10,
        lift: 0.25,
        friction: 0.60,
    };

    /// Heavy embroidered castle banner canvas.
    pub const BANNER_CANVAS: ClothMaterial = ClothMaterial {
        density: 0.35,
        stretch_stiffness: 2200.0,
        bend_stiffness: 0.0120,
        drag: 1.10,
        lift: 0.25,
        friction: 0.60,
    };

    /// Lightweight ripstop flag fabric.
    pub const FLAG_RIPSTOP: ClothMaterial = ClothMaterial {
        density: 0.20,
        stretch_stiffness: 2300.0,
        bend_stiffness: 0.0050,
        drag: 1.15,
        lift: 0.28,
        friction: 0.60,
    };

    // PascalCase aliases so callers can write `ClothMaterial::Silk` / `ClothMaterial::BannerCanvas`.
    #[allow(non_upper_case_globals)]
    pub const Silk: ClothMaterial = Self::SILK;
    #[allow(non_upper_case_globals)]
    pub const Linen: ClothMaterial = Self::LINEN;
    #[allow(non_upper_case_globals)]
    pub const Wool: ClothMaterial = Self::WOOL;
    #[allow(non_upper_case_globals)]
    pub const HeavyCloak: ClothMaterial = Self::HEAVY_CLOAK;
    #[allow(non_upper_case_globals)]
    pub const BannerCanvas: ClothMaterial = Self::BANNER_CANVAS;
    #[allow(non_upper_case_globals)]
    pub const FlagRipstop: ClothMaterial = Self::FLAG_RIPSTOP;

    pub fn silk() -> Self {
        Self::SILK
    }
    pub fn linen() -> Self {
        Self::LINEN
    }
    pub fn wool() -> Self {
        Self::WOOL
    }
    pub fn heavy_cloak() -> Self {
        Self::HEAVY_CLOAK
    }
    pub fn banner_canvas() -> Self {
        Self::BANNER_CANVAS
    }
    pub fn flag_ripstop() -> Self {
        Self::FLAG_RIPSTOP
    }

    /// Kelvins-free alias used by material presets in earlier docs.
    pub fn banner() -> Self {
        Self::BANNER_CANVAS
    }

    #[inline]
    pub(crate) fn bulk(&self) -> f32 {
        3.0 * self.stretch_stiffness
    }

    #[inline]
    pub(crate) fn slope(&self) -> f32 {
        let mu = self.stretch_stiffness;
        let bulk = self.bulk();
        (bulk * (1e-10 - 1.0) - mu) / 2e-10
    }
}

impl Default for ClothMaterial {
    fn default() -> Self {
        Self::BANNER_CANVAS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_ordered_and_finite() {
        let all = [
            ClothMaterial::Silk,
            ClothMaterial::Linen,
            ClothMaterial::Wool,
            ClothMaterial::HeavyCloak,
            ClothMaterial::BannerCanvas,
            ClothMaterial::FlagRipstop,
        ];
        for m in all {
            assert!(m.density > 0.0 && m.stretch_stiffness > 0.0 && m.bend_stiffness > 0.0);
            assert!(m.drag > 0.0 && m.lift >= 0.0 && m.friction >= 0.0);
        }
        assert!(ClothMaterial::Silk.density < ClothMaterial::HeavyCloak.density);
        assert!(ClothMaterial::Silk.bend_stiffness < ClothMaterial::HeavyCloak.bend_stiffness);
        assert_eq!(ClothMaterial::banner(), ClothMaterial::BANNER_CANVAS);
    }
}
