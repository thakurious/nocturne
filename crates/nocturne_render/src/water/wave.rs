//! CPU wave model: four wavelength bands, each a square tile of travelling Gerstner waves selected from a
//! directional JONSWAP wind-sea spectrum by direct summation. No GPU types live here.

use glam::{Vec2, Vec3};
use nocturne_core::Rng;
use std::f32::consts::{PI, TAU};

/// Gravity, m/s^2.
pub const GRAVITY: f32 = 9.81;

/// Tile side length (metres) of each band. Every wave in a band fits its tile a whole number of times.
pub const BAND_TILES: [f32; 4] = [256.0, 61.0, 17.0, 4.3];

/// Wavelength range `[min, max)` held by each band, metres. Band 0 is open-ended.
pub const BAND_WAVELENGTHS: [(f32, f32); 4] = [(30.0, f32::INFINITY), (8.0, 30.0), (2.0, 8.0), (0.25, 2.0)];

/// Shortest wavelength in each band (metres): used by the geometry and shading band fades.
pub const BAND_SHORTEST: [f32; 4] = [30.0, 8.0, 2.0, 0.25];

/// Number of equal-log-wavelength sub-ranges each band's wavelength range is split into.
pub const BAND_SUBRANGES: usize = 4;

/// One travelling wave in a band tile. `k = (2*pi/L) * (m, n)`.
#[derive(Clone, Copy, Debug)]
pub struct Wave {
    pub k: Vec2,
    pub amplitude: f32,
    pub omega: f32,
    pub phase: f32,
}

#[derive(Clone, Debug)]
pub struct WaveSet {
    pub bands: [Vec<Wave>; 4],
    pub chop: f32,
    wind_speed: f32,
    wave_scale: f32,
    depth: f32,
    slope_var: [f32; 4],
    rescale: f32,
}

/// World XZ position of the centre of texel `(ix, iy)` in band `band`'s 256 x 256 tile texture.
pub fn band_tile_center(band: usize, ix: u32, iy: u32) -> Vec2 {
    let l = BAND_TILES[band.min(3)];
    let n = 256.0;
    Vec2::new((ix.min(255) as f32 + 0.5) / n * l, (iy.min(255) as f32 + 0.5) / n * l)
}

/// Wavelength bounds `(min, max)` of a band in metres. Band 0's open upper end is capped at its tile side,
/// because no integer pair in the tile can have a wavelength longer than the tile.
pub fn band_wavelength_bounds(band: usize) -> (f64, f64) {
    let b = band.min(3);
    let (lo, hi_raw) = BAND_WAVELENGTHS[b];
    let lo = lo as f64;
    let hi = if hi_raw.is_finite() { hi_raw as f64 } else { BAND_TILES[b] as f64 };
    (lo, hi)
}

#[derive(Clone, Copy)]
struct Cand {
    m: i32,
    n: i32,
    energy: f64,
    k: Vec2,
    k_abs: f32,
    wavelength: f64,
}

impl WaveSet {
    /// Build a wave set for the given wind (XZ velocity, m/s), depth (m), overall amplitude scale, number of waves
    /// kept per band, and random seed for the phases. `wave_scale = 0` or `wind = 0` yields zero amplitudes.
    pub fn new(wind: Vec2, depth: f32, wave_scale: f32, waves_per_band: usize, seed: u64) -> Self {
        let wind = if wind.is_finite() { wind } else { Vec2::ZERO };
        let wave_scale = if wave_scale.is_finite() { wave_scale.max(0.0) } else { 0.0 };
        let depth = if depth.is_finite() { depth.max(0.05) } else { 200.0 };
        let speed = wind.length();
        let mut bands: [Vec<Wave>; 4] = Default::default();
        if speed <= 1e-6 || wave_scale <= 0.0 {
            return Self { bands, chop: 0.8, wind_speed: speed, wave_scale, depth, slope_var: [0.0; 4], rescale: 0.0 };
        }

        let wind_hat = wind / speed;
        // Fully developed sea peak frequency (Pierson-Moskowitz, ~0.877 g / V).
        let omega_p = peak_omega(speed);
        let mut rng = Rng::new(seed);
        let per_sub = (waves_per_band / BAND_SUBRANGES).max(1);
        let min_angle = 5.0f32.to_radians();

        for b in 0..4 {
            let l = BAND_TILES[b] as f64;
            let (lo, hi) = band_wavelength_bounds(b);
            let (_, hi_raw) = BAND_WAVELENGTHS[b];
            let inclusive_hi = !hi_raw.is_finite();
            let r_max = l / lo;
            let m_max = (r_max.ceil() as i32).clamp(1, 4096);
            let log_span = (hi / lo).ln();
            let mut by_sub: [Vec<Cand>; BAND_SUBRANGES] = Default::default();
            for m in -m_max..=m_max {
                for n in -m_max..=m_max {
                    if m == 0 && n == 0 {
                        continue;
                    }
                    let r = ((m * m + n * n) as f64).sqrt();
                    let k_abs = (TAU as f64 / l) * r;
                    let wavelength = (TAU as f64) / k_abs;
                    let in_range = if inclusive_hi { wavelength >= lo && wavelength <= hi + 1e-9 } else { wavelength >= lo && wavelength < hi };
                    if !in_range {
                        continue;
                    }
                    let kx = (TAU as f64 / l) * m as f64;
                    let kz = (TAU as f64 / l) * n as f64;
                    let cos_dir = (kx * wind_hat.x as f64 + kz * wind_hat.y as f64) / k_abs;
                    if cos_dir <= 0.0 {
                        continue;
                    }
                    let energy = jonswap_energy(k_abs, depth as f64, omega_p, cos_dir);
                    if !(energy > 0.0) || !energy.is_finite() {
                        continue;
                    }
                    let t = ((wavelength / lo).ln() / log_span).clamp(0.0, 1.0);
                    let sub = ((t * BAND_SUBRANGES as f64).floor() as usize).min(BAND_SUBRANGES - 1);
                    by_sub[sub].push(Cand { m, n, energy, k: Vec2::new(kx as f32, kz as f32), k_abs: k_abs as f32, wavelength });
                }
            }

            let mut band_waves = Vec::with_capacity(per_sub * BAND_SUBRANGES);
            let mut edge_prev = lo;
            for sub in 0..BAND_SUBRANGES {
                let frac = (sub + 1) as f64 / BAND_SUBRANGES as f64;
                let edge_next = lo * (hi / lo).powf(frac);
                let cands = &mut by_sub[sub];
                // Deterministic order: strongest first, then by integer pair.
                cands.sort_by(|a, c| c.energy.total_cmp(&a.energy).then(a.m.cmp(&c.m)).then(a.n.cmp(&c.n)));
                let mut selected: Vec<Cand> = Vec::with_capacity(per_sub);
                let sub_log_lo = edge_prev.ln();
                let sub_log_span = (edge_next.ln() - sub_log_lo).max(1e-9);
                // Stratify the strongest picks across the sub-range's log-wavelength span so high-wavenumber
                // modes (which carry most of the slope variance) are not squeezed out by the falling tail.
                let n_bins = per_sub.min(BAND_SUBRANGES).max(1);
                let mut bins: Vec<Vec<&Cand>> = vec![Vec::new(); n_bins];
                for c in cands.iter() {
                    let t = ((c.wavelength.ln() - sub_log_lo) / sub_log_span).clamp(0.0, 1.0);
                    let bin = ((t * n_bins as f64).floor() as usize).min(n_bins - 1);
                    bins[bin].push(c);
                }
                let try_add = |c: &Cand, selected: &mut Vec<Cand>| {
                    // Avoid near-duplicate modes: same direction within 5 degrees and same wavelength within 5%.
                    for s in selected.iter() {
                        let cos_angle = ((c.k.x * s.k.x + c.k.y * s.k.y) / (c.k_abs * s.k_abs)).clamp(-1.0, 1.0);
                        let angle = cos_angle.acos();
                        let rel = ((c.wavelength - s.wavelength).abs() / c.wavelength.max(s.wavelength)) as f32;
                        if angle < min_angle && rel < 0.05 {
                            return;
                        }
                    }
                    selected.push(*c);
                };
                for bin in &bins {
                    if selected.len() >= per_sub {
                        break;
                    }
                    if let Some(c) = bin.first() {
                        try_add(c, &mut selected);
                    }
                }
                for c in cands.iter() {
                    if selected.len() >= per_sub {
                        break;
                    }
                    if selected.iter().any(|s| s.m == c.m && s.n == c.n) {
                        continue;
                    }
                    try_add(c, &mut selected);
                }
                selected.sort_by(|a, c| c.energy.total_cmp(&a.energy).then(a.m.cmp(&c.m)).then(a.n.cmp(&c.n)));
                // Conserve the spectrum's variance for this sub-range: all selected waves together carry the
                // integral of the directional spectrum over this wavelength range and all directions.
                let energy_sub = spectrum_integral(edge_prev, edge_next, depth as f64, omega_p, 0.0);
                let weight_sum: f64 = selected.iter().map(|c| c.energy).sum();
                if energy_sub > 0.0 && weight_sum > 0.0 && !selected.is_empty() {
                    for c in &selected {
                        let phase = rng.f32() * TAU;
                        let raw = (2.0 * energy_sub / selected.len() as f64).sqrt();
                        let mut amp = raw as f32;
                        // Keep a selected sub-range's wave non-zero even when the spectrum's tail is below f32 range.
                        if raw > 0.0 && amp == 0.0 {
                            amp = f32::from_bits(1);
                        }
                        let omega = (GRAVITY as f64 * c.k_abs as f64 * (c.k_abs as f64 * depth as f64).tanh()).sqrt();
                        band_waves.push(Wave { k: c.k, amplitude: amp, omega: omega as f32, phase });
                    }
                }
                edge_prev = edge_next;
            }
            bands[b] = band_waves;
        }

        // One common scale so the significant wave height matches the wind-sea target exactly.
        let sum_a2: f32 = bands.iter().flatten().map(|w| w.amplitude * w.amplitude).sum();
        let hs_raw = 4.0 * (0.5 * sum_a2).max(0.0).sqrt();
        let hs_target = 0.21 * speed * speed / GRAVITY * wave_scale;
        let mut rescale = 0.0f32;
        if hs_raw > 0.0 && hs_target > 0.0 {
            let s = hs_target / hs_raw;
            rescale = s;
            for w in bands.iter_mut().flatten() {
                w.amplitude *= s;
            }
        } else {
            for w in bands.iter_mut().flatten() {
                w.amplitude = 0.0;
            }
        }

        let mut slope_var = [0.0f32; 4];
        for b in 0..4 {
            slope_var[b] = bands[b].iter().map(|w| (w.amplitude * w.k.length()).powi(2)).sum::<f32>() * 0.5;
        }

        let chop = chop_for_jacobian(&bands);
        Self { bands, chop, wind_speed: speed, wave_scale, depth, slope_var, rescale }
    }

    /// Displacement `D` of the surface point that rests at horizontal position `x` at time `t`.
    /// `D.y` is height above the still level, `D.xz` the Gerstner horizontal shift.
    #[inline]
    pub fn displacement(&self, x: Vec2, t: f32) -> Vec3 {
        let mut dy = 0.0f32;
        let mut dx = 0.0f32;
        let mut dz = 0.0f32;
        let chop = self.chop;
        for band in &self.bands {
            for w in band {
                let theta = w.k.dot(x) - w.omega * t + w.phase;
                let (s, c) = theta.sin_cos();
                let inv_k = 1.0 / w.k.length();
                let a = w.amplitude;
                dy += a * c;
                let h = -chop * a * inv_k * s;
                dx += h * w.k.x;
                dz += h * w.k.y;
            }
        }
        Vec3::new(dx, dy, dz)
    }

    /// Surface height above the still level at a world XZ position. Undoes the horizontal shift by three
    /// fixed-point steps (allocation-free).
    #[inline]
    pub fn height_at(&self, world_xz: Vec2, t: f32) -> f32 {
        let mut x = world_xz;
        for _ in 0..3 {
            let d = self.displacement(x, t);
            x = world_xz - Vec2::new(d.x, d.z);
        }
        self.displacement(x, t).y
    }

    /// Unit surface normal at a world XZ position (consistent with `height_at`'s rest position).
    pub fn normal_at(&self, world_xz: Vec2, t: f32) -> Vec3 {
        let mut x = world_xz;
        for _ in 0..3 {
            let d = self.displacement(x, t);
            x = world_xz - Vec2::new(d.x, d.z);
        }
        let (mut dxx, mut dzz, mut dxz, mut dyx, mut dyz) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let chop = self.chop;
        for band in &self.bands {
            for w in band {
                let theta = w.k.dot(x) - w.omega * t + w.phase;
                let (s, c) = theta.sin_cos();
                let k_abs = w.k.length();
                let inv_k = 1.0 / k_abs;
                let a = w.amplitude;
                dyx -= a * w.k.x * s;
                dyz -= a * w.k.y * s;
                let ch = -chop * a * inv_k * c;
                dxx += ch * w.k.x * w.k.x;
                dzz += ch * w.k.y * w.k.y;
                dxz += ch * w.k.x * w.k.y;
            }
        }
        // P(x) = (x + Dx, Dy, z + Dz); tangent_x = (1 + dxx, dyx, dxz), tangent_z = (dxz, dyz, 1 + dzz).
        let tx = Vec3::new(1.0 + dxx, dyx, dxz);
        let tz = Vec3::new(dxz, dyz, 1.0 + dzz);
        tz.cross(tx).normalize_or_zero()
    }

    /// Significant wave height `Hs = 4 * sqrt(sum(a^2) / 2)`.
    pub fn significant_height(&self) -> f32 {
        let sum_a2: f32 = self.bands.iter().flatten().map(|w| w.amplitude * w.amplitude).sum();
        4.0 * (0.5 * sum_a2).sqrt()
    }

    /// Slope variance of one band: `sum((a * |k|)^2) / 2` (dimensionless, for the distance roughness fade).
    pub fn slope_variance(&self, band: usize) -> f32 {
        if band < 4 { self.slope_var[band] } else { 0.0 }
    }

    /// The common amplitude rescale applied so the significant height matches the wind-sea target.
    pub fn rescale_factor(&self) -> f32 {
        self.rescale
    }

    /// Cox and Munk (1954) total mean-square slope for this wind speed (m/s).
    pub fn mss_total(&self) -> f32 {
        0.003 + 0.00512 * self.wind_speed
    }

    /// Mean-square slope carried by waves shorter than the modelled spectrum (0.25 m), in the set's own
    /// `wave_scale` units: `max(mss_total * wave_scale^2 - sum slope_variance, 0)`.
    pub fn mss_missing(&self) -> f32 {
        let resolved: f32 = self.slope_var.iter().sum();
        (self.mss_total() * self.wave_scale * self.wave_scale - resolved).max(0.0)
    }

    /// GGX roughness-squared parameter (`alpha^2`) for the missing-slope roughness at an additional body scale.
    /// `alpha^2 = clamp(0.0004 + mss_missing * extra_scale^2, 0.0004, 0.09)`.
    pub fn base_alpha_sq(&self, extra_scale: f32) -> f32 {
        let e = if extra_scale.is_finite() { extra_scale.max(0.0) } else { 0.0 };
        (0.0004 + self.mss_missing() * e * e).clamp(0.0004, 0.09)
    }

    pub fn wind_speed(&self) -> f32 {
        self.wind_speed
    }
    pub fn wave_scale(&self) -> f32 {
        self.wave_scale
    }
    pub fn depth(&self) -> f32 {
        self.depth
    }
}

/// Peak angular frequency (rad/s) of the fully developed wind-sea spectrum for a wind speed in m/s.
pub fn peak_omega(speed: f32) -> f64 {
    let speed = if speed.is_finite() { speed.max(1e-6) as f64 } else { 1e-6 };
    0.877 * GRAVITY as f64 / speed
}

/// Directional JONSWAP wind-sea wavenumber spectrum `P(k)` (m^4) after folding the dispersion `d omega / d k`
/// and spreading function into wavenumber space. Only relative values across modes matter because all amplitudes
/// are rescaled to the target significant wave height.
pub fn jonswap_energy(k: f64, depth: f64, omega_p: f64, cos_dir: f64) -> f64 {
    let g = GRAVITY as f64;
    let kd = k * depth;
    let th = kd.tanh();
    let omega = (g * k * th).sqrt();
    if !(omega > 0.0) || !omega.is_finite() {
        return 0.0;
    }
    // JONSWAP shape (the ocean-waves guides' formula: sigma 0.07 / 0.09, gamma 3.3, alpha 0.0081).
    let ratio = omega / omega_p;
    let sigma = if omega <= omega_p { 0.07 } else { 0.09 };
    let r = (-((ratio - 1.0).powi(2)) / (2.0 * sigma * sigma)).exp();
    let gamma = 3.3f64;
    let alpha = 0.0081;
    let s_omega = alpha * g * g * omega.powi(-5) * (-1.25 * ratio.powi(-4)).exp() * gamma.powf(r);
    // TMA shallow-water correction (guides: energy/wave-harmonic-crest).
    let x = omega * (depth / g).sqrt();
    let tma = if x <= 1.0 {
        0.5 * x * x
    } else if x < 2.0 {
        1.0 - 0.5 * (2.0 - x).powi(2)
    } else {
        1.0
    };
    // Directional spreading D(theta) = 2 cos^2(theta) / pi into the wind hemisphere.
    let spread = 2.0 * cos_dir * cos_dir / PI as f64;
    // d omega / d k for finite depth.
    let sech2 = 1.0 - th * th;
    let dw_dk = g * (th + kd * sech2) / (2.0 * omega);
    // S(omega) -> P(k): d^2k = k dk dtheta.
    s_omega * tma * spread * dw_dk / k
}

/// Direction-integrated spectrum: `radial(k)` such that the variance in a wavenumber band is
/// `integral radial(k) * k dk` (the directional spreading integrates to 1 over the wind hemisphere).
pub fn radial_spectrum(k: f64, depth: f64, omega_p: f64) -> f64 {
    jonswap_energy(k, depth, omega_p, 1.0) * (PI as f64 / 2.0)
}

/// Numerical integral of the spectrum over wavelengths `[lam_min, lam_max]` (metres) and all directions,
/// weighted by wavenumber to the power `k_power`:
/// `integral_{lam_min}^{lam_max} integral_{directions} k^k_power P(k) d^2k`.
pub fn spectrum_integral(lam_min: f64, lam_max: f64, depth: f64, omega_p: f64, k_power: f64) -> f64 {
    if !(lam_max > lam_min) || !lam_min.is_finite() || !lam_max.is_finite() || lam_min <= 0.0 {
        return 0.0;
    }
    const N: usize = 64;
    let u0 = lam_min.ln();
    let u1 = lam_max.ln();
    let h = (u1 - u0) / N as f64;
    let mut sum = 0.0;
    for i in 0..=N {
        let u = u0 + h * i as f64;
        let k = TAU as f64 / u.exp();
        // d^2k = k dk, k = 2*pi*e^-u, |dk| = k du -> radial * k^k_power * k^2 du.
        let factor = radial_spectrum(k, depth, omega_p) * k.powf(k_power + 2.0);
        let w = if i == 0 || i == N { 1.0 } else if i % 2 == 1 { 4.0 } else { 2.0 };
        sum += w * factor;
    }
    sum * h / 3.0
}

/// Largest chop <= 0.8 for which every band's Jacobian stays above a safety margin (0.06) on a sampled tile
/// grid. The acceptance check requires >= 0.05; the margin covers the coarser check grid.
fn chop_for_jacobian(bands: &[Vec<Wave>; 4]) -> f32 {
    const G: usize = 64;
    const TARGET: f32 = 0.06;
    let n = G * G;
    let mut a = vec![0.0f32; n];
    let mut b = vec![0.0f32; n];
    let mut c = vec![0.0f32; n];
    let mut max_chop = 0.8f32;
    for (band_idx, band) in bands.iter().enumerate() {
        if band.is_empty() {
            continue;
        }
        a.fill(0.0);
        b.fill(0.0);
        c.fill(0.0);
        let l = BAND_TILES[band_idx];
        for w in band {
            let k_abs = w.k.length();
            if k_abs <= 1e-8 || w.amplitude == 0.0 {
                continue;
            }
            let ux = w.k.x / k_abs;
            let uz = w.k.y / k_abs;
            let ca = w.amplitude * k_abs * ux * ux;
            let cb = w.amplitude * k_abs * uz * uz;
            let cc = w.amplitude * k_abs * ux * uz;
            // theta at grid (i, j): phase + (k * L / G) * (i, j). The wave fits the tile, so the recurrence closes.
            let sx = w.k.x * l / G as f32;
            let sz = w.k.y * l / G as f32;
            let (sxs, cxs) = sx.sin_cos();
            let (szs, czs) = sz.sin_cos();
            // sin_cos returns (sin, cos). Advance by rotation instead of calling sin/cos per grid point.
            let (mut sj, mut cj) = w.phase.sin_cos();
            for j in 0..G {
                let (mut si, mut ci) = (sj, cj);
                let row = j * G;
                for i in 0..G {
                    a[row + i] += ca * ci;
                    b[row + i] += cb * ci;
                    c[row + i] += cc * ci;
                    let ni = ci * cxs - si * sxs;
                    let ns = si * cxs + ci * sxs;
                    ci = ni;
                    si = ns;
                }
                let nj = cj * czs - sj * szs;
                let nsj = sj * czs + cj * szs;
                cj = nj;
                sj = nsj;
            }
        }
        let min_j = |chop: f32| -> f32 {
            let mut m = f32::INFINITY;
            for i in 0..n {
                let j = (1.0 - chop * a[i]) * (1.0 - chop * b[i]) - (chop * c[i]) * (chop * c[i]);
                if j < m {
                    m = j;
                }
            }
            m
        };
        let allowed = if min_j(0.8) >= TARGET {
            0.8
        } else {
            let (mut lo, mut hi) = (0.0f32, 0.8f32);
            for _ in 0..24 {
                let mid = 0.5 * (lo + hi);
                if min_j(mid) >= TARGET {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        max_chop = max_chop.min(allowed);
    }
    max_chop.clamp(0.0, 0.8)
}
