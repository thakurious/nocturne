//! Metallic PBR presets on the unit torus: brushed aluminium, copper with verdigris runoff, rusted steel.

use super::super::kit::{self, mixc, sstep, Field, Pbr};
use super::super::TextureSet;
use super::{clampf, pack};
use crate::noise::pnoise2xy;

/// Clean directional satin-brushed aluminium alloy: fine anisotropic linear scratches running along U,
/// soft rolling bands, cool neutral metallic albedo, roughness `0.24-0.38`, metallic `~0.92`.
pub fn brushed_aluminum(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 1.25;
    pbr.cavity_gain = 1.6;
    pbr.cavity_radius = 2;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut metal = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let alu_dark = [0.60f32, 0.62, 0.66];
    let alu_light = [0.79, 0.81, 0.84];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let line1 = pnoise2xy(u * 3.0, v * 192.0, 3, 192, seed ^ 0x0101);
            let line2 = pnoise2xy(u * 6.0, v * 96.0, 6, 96, seed ^ 0x0202);
            let micro = pnoise2xy(u * 16.0, v * 256.0, 16, 256, seed ^ 0x0303);
            let band = pnoise2xy(u * 1.0, v * 14.0, 1, 14, seed ^ 0x0404);
            let streak = pnoise2xy(u * 2.0, v * 5.0, 2, 5, seed ^ 0x0505);
            let h = 0.50
                + 0.055 * line1
                + 0.038 * line2
                + 0.020 * micro
                + 0.050 * band
                + 0.015 * streak;
            height.push(h);
            let tone = clampf(0.5 + 0.28 * line1 + 0.20 * band + 0.13 * line2 + 0.10 * streak + 0.06 * micro, 0.0, 1.0);
            let mut col = mixc(alu_dark, alu_light, tone);
            let glint = sstep(0.86, 0.99, 0.5 + 0.5 * line1) * 0.12;
            col = [col[0] + glint, col[1] + glint, col[2] + glint];
            albedo.push([
                clampf(col[0], 0.42, 0.88),
                clampf(col[1], 0.44, 0.89),
                clampf(col[2], 0.47, 0.91),
            ]);
            let r = (0.30 + 0.045 * line1 + 0.030 * band + 0.018 * band * band + 0.012 * micro + 0.015 * streak)
                .clamp(0.24, 0.38);
            rough.push(r);
            let m = (0.925 + 0.020 * band + 0.010 * streak).clamp(0.90, 0.96);
            metal.push(m);
            ao.push(clampf(0.96 + 0.04 * (0.5 + 0.5 * band), 0.90, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.metal = Field { n, d: metal };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Burnished copper with turquoise verdigris oxidation: clean metal keeps high metallic (`~0.90`) and
/// low roughness, while patina streaks run down `+V` (`metallic ~0.05`, matte rough crust `~0.82`).
pub fn copper_patina(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 1.9;
    pbr.cavity_gain = 3.4;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut metal = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let cu_dark = [0.52f32, 0.26, 0.14];
    let cu_light = [0.78, 0.46, 0.25];
    let verdigris_dark = [0.18, 0.36, 0.31];
    let verdigris_mid = [0.28, 0.54, 0.46];
    let verdigris_pale = [0.50, 0.71, 0.61];
    // Gravity runoff sources and porous sinks.
    let src = Field::from_fn(n, |u, v| {
        let p = 0.5 + 0.5 * pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x1010);
        let q = 0.5 + 0.5 * pnoise2xy(u * 13.0, v * 13.0, 13, 13, seed ^ 0x2020);
        let spr = sstep(0.56, 0.78, p);
        spr * (0.35 + 0.65 * q) * 0.78
    });
    let sink = Field::from_fn(n, |u, v| {
        let k = 0.5 + 0.5 * pnoise2xy(u * 9.0, v * 9.0, 9, 9, seed ^ 0x3030);
        0.0004 + 0.0014 * k
    });
    let flow = kit::streak(&src, &sink, 0.985);
    let max_flow = flow.d.iter().copied().fold(0.0f32, f32::max).max(1e-5);
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let i = y * n + x;
            let fl = (flow.d[i] / max_flow).clamp(0.0, 1.0).powf(0.72);
            let patch = 0.5 + 0.5 * pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x4040);
            let rain = 0.5 + 0.5 * pnoise2xy(u * 22.0, v * 6.0, 22, 6, seed ^ 0x5050);
            let fine = pnoise2xy(u * 64.0, v * 64.0, 64, 64, seed ^ 0x6060);
            let scratch = pnoise2xy(u * 5.0, v * 128.0, 5, 128, seed ^ 0x7070);
            let crust = pnoise2xy(u * 28.0, v * 28.0, 28, 28, seed ^ 0x8080);
            let raw_m = 0.70 * fl + 0.20 * patch + 0.12 * rain + 0.10 * (0.5 + 0.5 * pnoise2xy(u * 10.0, v * 10.0, 10, 10, seed ^ 0x9090));
            let patina = sstep(0.36, 0.52, raw_m);
            let pat_edge = sstep(0.27, 0.38, raw_m) * (1.0 - patina);
            let h = 0.50
                + 0.022 * scratch
                + 0.020 * pnoise2xy(u * 7.0, v * 7.0, 7, 7, seed ^ 0xA0A0)
                + 0.060 * patina
                + 0.030 * crust * patina
                + 0.014 * fine
                - 0.020 * pat_edge;
            height.push(h);
            let tone = clampf(0.45 + 0.28 * patch + 0.20 * scratch + 0.16 * (fine * 0.5 + 0.5), 0.0, 1.0);
            let mut cu = mixc(cu_dark, cu_light, tone);
            let glint = sstep(0.88, 0.99, 0.5 + 0.5 * scratch) * 0.06;
            cu = [cu[0] + glint, cu[1] + glint * 0.8, cu[2] + glint * 0.6];
            let vt = clampf(0.45 * crust + 0.30 * (patch * 0.5 + 0.5) + 0.25 * fl, 0.0, 1.0);
            let mut verd = if vt < 0.5 {
                mixc(verdigris_dark, verdigris_mid, vt / 0.5)
            } else {
                mixc(verdigris_mid, verdigris_pale, (vt - 0.5) / 0.5)
            };
            // White-green chalky efflorescence on the crustiest blooms.
            let chalk = sstep(0.62, 0.86, 0.5 * (crust * 0.5 + 0.5) + 0.5 * rain) * 0.45;
            verd = mixc(verd, [0.66, 0.78, 0.70], chalk);
            let col = mixc(cu, verd, patina * 0.95);
            albedo.push([
                clampf(col[0], 0.05, 0.86),
                clampf(col[1], 0.05, 0.86),
                clampf(col[2], 0.05, 0.82),
            ]);
            let r_cu = (0.33 + 0.06 * scratch + 0.04 * (patch * 0.5 + 0.5)).clamp(0.26, 0.44);
            let r_pat = (0.82 + 0.06 * crust + 0.04 * chalk).clamp(0.78, 0.92);
            rough.push(r_cu + (r_pat - r_cu) * patina);
            let m_cu = (0.90 + 0.03 * scratch).clamp(0.86, 0.94);
            let m_pat = (0.05 + 0.02 * crust).clamp(0.03, 0.08);
            metal.push(m_cu + (m_pat - m_cu) * patina);
            let ao_v = (0.96 - 0.12 * patina * (1.0 - 0.5 * chalk)) * (1.0 - 0.12 * pat_edge);
            ao.push(clampf(ao_v, 0.50, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.metal = Field { n, d: metal };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Pitted industrial steel plate: bare dark rolled steel (`metallic ~0.85`, satin roughness) breaking
/// down into flaky orange-brown rust crust (`metallic ~0.05`, rough `~0.88`) with pitting corrosion.
pub fn rusted_steel(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.3;
    pbr.cavity_gain = 3.8;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut metal = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let steel_dark = [0.19f32, 0.20, 0.22];
    let steel_light = [0.35, 0.36, 0.39];
    let rust_dark = [0.20, 0.085, 0.040];
    let rust_mid = [0.46, 0.22, 0.09];
    let rust_bright = [0.63, 0.35, 0.14];
    let pit_col = [0.095, 0.070, 0.055];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let patch = 0.5 + 0.5 * crate::noise::pfbm2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0101, 3, 0.5);
            let patch2 = 0.5 + 0.5 * pnoise2xy(u * 9.0, v * 9.0, 9, 9, seed ^ 0x0202);
            let micro = pnoise2xy(u * 64.0, v * 64.0, 64, 64, seed ^ 0x0303);
            let rolled = pnoise2xy(u * 4.0, v * 96.0, 4, 96, seed ^ 0x0404);
            let flake = 0.5 + 0.5 * pnoise2xy(u * 26.0, v * 26.0, 26, 26, seed ^ 0x0505);
            let fine = pnoise2xy(u * 112.0, v * 112.0, 112, 112, seed ^ 0x0606);
            let field = 0.66 * patch + 0.24 * patch2 + 0.10 * (0.5 + 0.5 * micro);
            let rust = sstep(0.455, 0.605, field);
            let halo = sstep(0.36, 0.47, field) * (1.0 - rust);
            // Pitting corrosion fields: sparse clustered pits on bare steel and undercut pits in rust.
            let pit_n = 0.5 * (0.5 + 0.5 * pnoise2xy(u * 48.0, v * 48.0, 48, 48, seed ^ 0x0707))
                + 0.5 * (0.5 + 0.5 * pnoise2xy(u * 24.0, v * 24.0, 24, 24, seed ^ 0x0808));
            let pit_gate = sstep(0.36, 0.56, field);
            let pit = sstep(0.60, 0.78, pit_n) * pit_gate;
            let rust_pit = pit * rust;
            let h = 0.50
                + 0.020 * rolled
                + 0.010 * micro
                + 0.014 * fine
                - 0.040 * pit
                + 0.065 * rust
                + 0.050 * flake * rust
                - 0.035 * rust_pit
                + 0.012 * halo;
            height.push(h);
            let st = clampf(0.42 + 0.28 * (patch * 0.5 + 0.5) + 0.20 * rolled + 0.14 * (micro * 0.5 + 0.5), 0.0, 1.0);
            let mut steel = mixc(steel_dark, steel_light, st);
            // Slight warm oil/heat tint streaks on bare steel.
            let heat = sstep(0.60, 0.86, 0.5 + 0.5 * rolled) * 0.16;
            steel = mixc(steel, [0.36, 0.30, 0.27], heat);
            let rt = clampf(0.30 * patch2 + 0.30 * flake + 0.24 * (micro * 0.5 + 0.5) + 0.16 * (0.5 + 0.5 * pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0909)), 0.0, 1.0);
            let mut rust_c = if rt < 0.45 {
                mixc(rust_dark, rust_mid, rt / 0.45)
            } else {
                mixc(rust_mid, rust_bright, (rt - 0.45) / 0.55)
            };
            rust_c = mixc(rust_c, pit_col, clampf(rust_pit * 0.85 + (1.0 - flake) * 0.20 * rust, 0.0, 0.9));
            // Orange staining in the transition halo before full crust.
            steel = mixc(steel, rust_mid, halo * 0.34);
            let col = mixc(steel, rust_c, rust);
            albedo.push([
                clampf(col[0], 0.035, 0.74),
                clampf(col[1], 0.030, 0.58),
                clampf(col[2], 0.025, 0.46),
            ]);
            let r_steel = (0.44 + 0.08 * (micro * 0.5 + 0.5) + 0.05 * heat - 0.04 * rust) .clamp(0.40, 0.58);
            let r_rust = (0.84 + 0.06 * flake + 0.04 * (fine * 0.5 + 0.5)).clamp(0.82, 0.93);
            rough.push((r_steel + (r_rust - r_steel) * rust + 0.04 * halo).clamp(0.40, 0.95));
            let m_steel = (0.85 + 0.04 * (patch * 0.5 + 0.5) - 0.05 * halo).clamp(0.74, 0.90);
            let m_rust = (0.05 + 0.02 * flake).clamp(0.03, 0.08);
            metal.push(m_steel + (m_rust - m_steel) * rust);
            let ao_v = (0.94 + 0.06 * (patch * 0.5 + 0.5))
                * (1.0 - 0.42 * pit)
                * (1.0 - 0.12 * rust_pit)
                * (1.0 - 0.05 * rust);
            ao.push(clampf(ao_v, 0.36, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.metal = Field { n, d: metal };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}
