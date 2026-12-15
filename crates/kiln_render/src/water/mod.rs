//! Water surface model: CPU wave set (band tiles by direct summation) and the GPU helper that bakes the same
//! sums into per-band displacement and derivative textures. OWNER: wave 4 water task.
//!
//! The CPU and GPU use the exact same wave list, so gameplay code (`WaveSet::height_at`, `normal_at`) agrees with
//! what is drawn.

pub mod noise;
pub mod shader;
pub mod tiles;
pub mod wave;

pub use tiles::BandTiles;
pub use wave::{
    band_tile_center, band_wavelength_bounds, jonswap_energy, peak_omega, radial_spectrum, spectrum_integral,
    Wave, WaveSet, BAND_SHORTEST, BAND_SUBRANGES, BAND_TILES, BAND_WAVELENGTHS, GRAVITY,
};
