//! Per-material recipes built from the kit. Colours are authored in sRGB.
use nocturne_procgen::texgen::kit::*;
use super::MaterialKind;
use nocturne_procgen::noise::*;
use nocturne_core::Rng;

const TAU: f32 = std::f32::consts::TAU;

fn paint(p: &mut Pbr, f: impl Fn(usize) -> Rgb) {
    for i in 0..p.n * p.n {
        p.albedo[i] = f(i);
    }
}
/// Size-relative pixel count (so features keep their physical size across 256/512/1024).
fn px(n: usize, at1024: f32) -> f32 {
    (at1024 * n as f32 / 1024.0).max(0.8)
}

pub fn build(kind: MaterialKind, n: usize, seed: u32) -> Pbr {
    use MaterialKind::*;
    let mut p = build_base(kind, n, seed);
    // (macro variation, dust in cavities, dust colour)
    let (m, d, col) = match kind {
        Sand => (0.05, 0.0, c(200, 170, 130)),
        PackedDirt => (0.08, 0.0, c(200, 170, 130)),
        Rock | DesertRock => (0.12, 0.35, c(196, 172, 140)),
        Concrete | ConcreteStained | Asphalt => (0.12, 0.45, c(172, 156, 130)),
        CorrugatedSteel | PaintedMetalOlive | PaintedMetalOrange | PaintedMetalWhite | RustedMetal | GalvanizedSteel | HazardStripe => (0.10, 0.5, c(176, 156, 124)),
        WalkerShell | TurretShell | WeaponMetal | BareMetal => (0.08, 0.35, c(150, 134, 112)),
        WoodCrate | WoodPlank | DryBark | Canvas | DryFoliage | Rubber | PlasticRed => (0.10, 0.4, c(178, 156, 124)),
        DroneShell | TargetPaint => (0.07, 0.3, c(170, 154, 130)),
        WeaponPolymer => (0.05, 0.2, c(120, 110, 100)),
        DarkGlass | EmissivePanel | Plasma => (0.0, 0.0, c(120, 110, 100)),
    };
    if m > 0.0 || d > 0.0 {
        p.weather(seed, m, d, col);
    }
    p
}

fn build_base(kind: MaterialKind, n: usize, seed: u32) -> Pbr {
    use MaterialKind::*;
    let s = seed;
    match kind {
        Sand => sand(n, s),
        Rock => rock(n, s),
        PackedDirt => packed_dirt(n, s),
        Concrete => concrete(n, s, false),
        ConcreteStained => concrete(n, s, true),
        Asphalt => asphalt(n, s),
        CorrugatedSteel => corrugated(n, s),
        PaintedMetalOlive => painted(n, s, c(86, 92, 58), PaintStyle::Panels),
        PaintedMetalOrange => painted(n, s, c(178, 100, 50), PaintStyle::Panels),
        PaintedMetalWhite => painted(n, s, c(228, 227, 221), PaintStyle::Panels),
        BareMetal => bare_metal(n, s),
        RustedMetal => rusted(n, s),
        GalvanizedSteel => galvanized(n, s),
        HazardStripe => hazard(n, s),
        WoodCrate => wood_crate(n, s),
        WoodPlank => wood_plank(n, s),
        Rubber => rubber(n, s),
        PlasticRed => plastic_red(n, s),
        Canvas => canvas(n, s),
        DesertRock => desert_rock(n, s),
        DryBark => dry_bark(n, s),
        DryFoliage => dry_foliage(n, s),
        DroneShell => drone_shell(n, s),
        WalkerShell => walker_shell(n, s),
        TurretShell => painted(n, s, c(78, 86, 56), PaintStyle::Armour),
        WeaponPolymer => weapon_polymer(n, s),
        WeaponMetal => weapon_metal(n, s),
        DarkGlass => dark_glass(n, s),
        EmissivePanel => emissive_panel(n, s),
        Plasma => plasma(n, s),
        TargetPaint => target_paint(n, s),
    }
}

// ------------------------------------------------------------------------------------------------
// terrain layers
// ------------------------------------------------------------------------------------------------

fn sand(n: usize, s: u32) -> Pbr {
    let big = fbm(n, 4, s + 1, 4);
    let amp = fbm(n, 3, s + 2, 2);
    // wind ripples: asymmetric sawtooth along a slanted axis (integer wave numbers keep it periodic)
    let rip = Field::from_fn(n, |u, v| {
        let w = pnoise2(u * 5.0, v * 5.0, 5, s + 3) * 0.45 + pnoise2(u * 17.0, v * 17.0, 17, s + 4) * 0.06;
        let f = fract(18.0 * u + 4.0 * v + w);
        let t = if f < 0.72 { f / 0.72 } else { (1.0 - f) / 0.28 };
        t * t * (3.0 - 2.0 * t)
    });
    let grain = white(n, s + 5);
    let grain2 = fbm(n, 64, s + 6, 2);
    let height = rip.mul(&amp.levels(0.2, 0.8).addk(0.25)).mulk(0.5).add(&big.mulk(0.35)).add(&grain2.mulk(0.06)).add(&grain.mulk(0.03));
    let mut p = Pbr::new(n);
    let (b0, b1, b2) = (c(206, 168, 122), c(192, 158, 116), c(176, 142, 106));
    paint(&mut p, |i| {
        let t = big.d[i];
        let mut col = ramp(t, &[(0.0, b2), (0.5, b1), (1.0, b0)]);
        let shade = 0.9 + 0.16 * rip.d[i] * amp.d[i];
        let gr = grain.d[i];
        let speck = if gr > 0.992 { 1.25 } else if gr < 0.01 { 0.6 } else { 1.0 };
        col = scalec(col, shade * (0.94 + 0.12 * gr) * speck);
        col
    });
    p.rough = Field::new(n, 0.93).sub(&grain2.mulk(0.08));
    p.height = height;
    p.normal_strength = 3.0;
    p.cavity_gain = 2.5;
    p
}

/// Sandstone strata (4.7 of the brief; the D8 "bacon strip" fix). Heavy-tailed, per-band thickness (not a single
/// `fract(v*n)` with identical bands), per-band palette entry (not one continuous colour ramp), strong
/// low-frequency lateral warp so lobes differ along x (kills the uniform-wave 4x4 tiling look), vertical desert
/// varnish via O-STREAK, pits/cracks confined to soft bands.
fn rock(n: usize, s: u32) -> Pbr {
    let bands_n = 9usize;
    let mut rng = Rng::new(s as u64 ^ 0xB0C3_57A7);
    let mut cum = vec![0.0f32; bands_n + 1];
    let mut hardness = vec![0.0f32; bands_n];
    let mut palette_i = vec![0usize; bands_n];
    for i in 0..bands_n {
        let t = 0.35 + rng.f32().powf(1.6) * 2.4; // heavy-tailed: mostly thin bands, a few thick ones
        cum[i + 1] = cum[i] + t;
        hardness[i] = rng.f32();
        palette_i[i] = rng.index(4);
    }
    let total = cum[bands_n];
    for c in cum.iter_mut() {
        *c /= total;
    }
    // palette entries (ochre, cream, red, grey-brown) per brief 4.7 point 2
    let palette: [Rgb; 4] = [c(150, 95, 60), c(190, 160, 120), c(125, 70, 50), c(110, 95, 85)];
    // strong, low-frequency, x-dependent lateral warp: lobes are not identical laterally (fixes the "bacon strip")
    let warp = |u: f32, v: f32| -> f32 {
        0.07 * pnoise2xy(u * 2.0, v * 2.0, 2, 2, s + 33)
            + 0.05 * pnoise2xy(u * 4.0, v * 5.0, 4, 5, s + 2)
            + 0.02 * pnoise2xy(u * 11.0, v * 30.0, 11, 30, s + 7)
            + 0.006 * pnoise2xy(u * 24.0, v * 24.0, 24, 24, s + 8)
    };
    let (layer_f, layer_id, hard, lip_shadow) = {
        let (mut lf, mut lid, mut hd, mut ls) = (vec![0.0f32; n * n], vec![0.0f32; n * n], vec![0.0f32; n * n], vec![0.0f32; n * n]);
        let inv = 1.0 / n as f32;
        for y in 0..n {
            for x in 0..n {
                let (u, v) = ((x as f32 + 0.5) * inv, (y as f32 + 0.5) * inv);
                let vw = fract(v + warp(u, v));
                let mut bi = bands_n - 1;
                for i in 0..bands_n {
                    if vw < cum[i + 1] {
                        bi = i;
                        break;
                    }
                }
                let local = ((vw - cum[bi]) / (cum[bi + 1] - cum[bi]).max(1e-5)).clamp(0.0, 1.0);
                let idx = y * n + x;
                lf[idx] = local;
                lid[idx] = hash2f(bi as i32, palette_i[bi] as i32, s + 9);
                hd[idx] = hardness[bi];
                ls[idx] = sstep(0.0, 0.18, local) * (0.7 + 0.3 * local) - 0.35 * sstep(0.88, 1.0, local);
            }
        }
        (Field { n, d: lf }, Field { n, d: lid }, Field { n, d: hd }, Field { n, d: ls })
    };
    let hard_mask = hard.smooth(0.42, 0.58);
    let (_f1, edge, cid) = cells_warped(n, 5, s + 3, 6, 0.42);
    let crack = edge.map(|e| 1.0 - sstep(0.0, 0.014, e)).mul(&cid.map(|i| if i > 0.82 { 1.0 } else { 0.0 }));
    let fine = fbm(n, 48, s + 5, 4);
    let lump = fbm(n, 6, s + 6, 4);
    let grain = fbm(n, 120, s + 10, 2);
    let wgrain = white(n, s + 11);
    let rills = Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 70.0, v * 7.0, 70, 7, s + 13, 3, 0.55));
    let clump = fbm(n, 28, s + 14, 4);
    let (pf1, _pe, pid) = cells(n, 34, 34, s + 12);
    let soft_n = hard_mask.invert();
    let pits = pf1.map(|d| 1.0 - sstep(0.0, 0.4, d)).mul(&pid.map(|i| if i > 0.7 { 1.0 } else { 0.0 })).mul(&soft_n).map(|x| x * x);
    // desert varnish: vertical dark streaks on exposed (harder) faces, gated so it's patchy not uniform
    let varnish_gate = gate(n, 4, s + 40, 0.5, 0.7, 2.0, 0.08);
    let varnish_src = hard_mask.mul(&varnish_gate).mulk(0.5);
    let varnish = streak(&varnish_src, &soft_n.mulk(0.3), 0.975).clamp01();
    let height = lip_shadow
        .mul(&hard_mask.mulk(0.35).addk(0.55))
        .mulk(0.5)
        .add(&lump.mulk(0.2))
        .add(&fine.mulk(0.1))
        .add(&grain.mulk(0.05))
        .add(&wgrain.mulk(0.025))
        .add(&rills.mul(&soft_n.addk(0.3)).mulk(0.1))
        .add(&clump.mulk(0.12))
        .sub(&crack.mulk(0.28))
        .sub(&pits.mulk(0.3))
        .addk(0.2);
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let mut col = ramp(layer_id.d[i], &[(0.0, palette[0]), (0.34, palette[1]), (0.5, palette[2]), (0.68, palette[3]), (1.0, palette[0])]);
        col = scalec(col, 0.84 + 0.2 * fine.d[i] + 0.1 * (grain.d[i] - 0.5) + 0.1 * (lump.d[i] - 0.5) + 0.16 * (wgrain.d[i] - 0.5) + 0.16 * (clump.d[i] - 0.5) - 0.12 * (rills.d[i] - 0.5));
        col = mixc(col, [0.55, 0.48, 0.42], 0.18);
        col = scalec(col, 1.0 - 0.45 * pits.d[i]);
        col = mixc(col, c(55, 48, 46), varnish.d[i] * 0.4);
        // sun-baked lip, shadowed base within each band
        col = scalec(col, 0.78 + 0.3 * sstep(0.0, 0.3, layer_f.d[i]) * (1.0 - 0.25 * sstep(0.85, 1.0, layer_f.d[i])));
        scalec(col, 1.0 - 0.5 * crack.d[i])
    });
    p.rough = fine.mulk(0.1).addk(0.8).sub(&hard_mask.mulk(0.06)).add(&varnish.mulk(0.05));
    p.height = height.clamp01();
    p.normal_strength = 5.5;
    p.cavity_gain = 3.0;
    p
}

/// Packed dirt / compacted soil (4.9 of the brief). Stones are a clustered, heavy-tailed scatter (O-SCATTER-
/// CLUSTER) with warped, non-circular edges, not a dense regular Worley "bubble wrap" (D1-style fix); tyre
/// tracks are warped off a straight line and kept low-contrast so 4x4 tiling does not read as a mechanical grid
/// of bars.
fn packed_dirt(n: usize, s: u32) -> Pbr {
    let big = fbm(n, 3, s + 1, 5);
    let mid = fbm(n, 12, s + 2, 4);
    let fine = fbm(n, 64, s + 3, 3);
    let grain = white(n, s + 4);
    // stones: clustered, heavy-tailed sizes, warped (non-circular) edges
    let stone_gate = gate(n, 3, s + 20, 0.3, 0.55, 1.5, 0.35);
    let stone_h = scatter_clusters(n, s + 10, 16, (3, 7), (0.4, 1.4), (px(n, 4.0), px(n, 34.0)), 1.4, &stone_gate, None, 0.0);
    let (_stone_id, stone_rel) = flood_fill(&stone_h, 0.08, s + 21);
    let dry = fbm(n, 4, s + 13, 3).levels(0.52, 0.7);
    let (_, cedge, cid) = cells_warped(n, 6, s + 12, 5, 0.45);
    let cracks = cedge.map(|e| 1.0 - sstep(0.0, 0.05, e)).mul(&cid.map(|i| if i > 0.35 { 1.0 } else { 0.0 })).mul(&dry);
    // tyre tracks: two shallow troughs, each warped off a straight line so repeats do not read as a mechanical grid
    let track = Field::from_fn(n, |u, v| {
        let wob = 0.04 * pnoise2(v * 3.0, 0.0, 3, s + 14) + 0.015 * pnoise2(v * 9.0, 1.0, 9, s + 15);
        let b = |c: f32| 1.0 - sstep(0.025, 0.055, (u - c - wob).abs());
        let t = b(0.27).max(b(0.73));
        let lug = (fract(30.0 * v + (fract(u * 20.0) - 0.5).abs() * 1.5) < 0.45) as i32 as f32;
        t * (0.4 + 0.5 * lug) * (0.6 + 0.4 * (0.5 + 0.5 * pfbm2(u * 4.0, v * 4.0, 4, s + 16, 2, 0.5)))
    });
    let height = big
        .mulk(0.35)
        .add(&mid.mulk(0.18))
        .add(&fine.mulk(0.08))
        .add(&grain.mulk(0.03))
        .add(&stone_h.mulk(0.45))
        .sub(&cracks.mulk(0.22))
        .sub(&track.mulk(0.045));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let soil = ramp(big.d[i] * 0.6 + mid.d[i] * 0.4, &[(0.0, c(98, 78, 60)), (0.5, c(128, 104, 80)), (1.0, c(158, 132, 102))]);
        let mut col = scalec(soil, 0.9 + 0.16 * fine.d[i] + 0.1 * (grain.d[i] - 0.5));
        let stone_c = ramp(stone_rel.d[i], &[(0.0, c(104, 96, 88)), (0.35, c(150, 128, 104)), (0.7, c(122, 108, 98)), (1.0, c(176, 154, 124))]).map(|x| x * (0.85 + 0.3 * grain.d[i]));
        col = mixc(col, stone_c, sstep(0.05, 0.3, stone_h.d[i]));
        // tracks are a soft compaction-polish hint, not a hard dark rut (keeps it from reading as a repeating grid)
        col = scalec(col, 1.0 - 0.55 * cracks.d[i] - 0.08 * track.d[i]);
        col
    });
    p.rough = Field::new(n, 0.86).add(&fine.mulk(0.1)).sub(&stone_h.mulk(0.12)).add(&track.mulk(0.05));
    p.height = height;
    p.normal_strength = 3.2;
    p.cavity_gain = 4.0;
    p
}

// ------------------------------------------------------------------------------------------------
// architecture
// ------------------------------------------------------------------------------------------------

/// Weathered formed concrete (4.1 of the materials brief). Height-first: board-formed panel base, exposed
/// aggregate, tie holes (jittered, each a plug with a 30-40% chance of a stain running from it), bug holes
/// clustered in the top third of each "lift" and near panel edges, shrinkage cracks seeded near tie holes and
/// corners, spalls at panel edges. `stained` adds rain streaks from the top edge / tie holes, wash lanes and
/// lower-third efflorescence (the weathered-bunker look, section 4.1 point 6).
fn concrete(n: usize, s: u32, stained: bool) -> Pbr {
    // --- base form: horizontal board-formed panel (0.15-0.25 m boards) + 1-2 poured panels per tile ---
    let rows = 7;
    let (board_gap, board_id, _along) = planks(n, rows, 1, 0.012, s + 1);
    let (seam_straight, pid) = panels(n, 2, 1, 0.009, s + 2);
    // gentle formwork waviness only (a few mm of real-world tolerance), not a dramatic snake-like line
    let seam = seam_straight.warp_dir(&fbm(n, 2, s + 20, 3), 0.4, px(n, 3.5), true);
    let edge_dist = distance_transform(&seam, 0.5);
    // --- aggregate / paste: cement mottling (5-20cm) + fine grain + ~8% exposed aggregate ---
    let mott = fbm(n, 4, s + 3, 5);
    let fine = fbm(n, 36, s + 4, 3);
    let (af1, _ae, aid) = cells(n, 40, 40, s + 5);
    let agg = af1.map(|d| 1.0 - sstep(0.0, 0.3, d)).mul(&aid.map(|i| if i > 0.92 { 1.0 } else { 0.0 }));
    let pores = Field::from_fn(n, |u, v| pfbm2(u * 90.0, v * 90.0, 90, s + 6, 2, 0.5)).levels(0.30, 0.52);
    // --- tie holes: jittered 4x4-ish grid, irregular, each with a 40% chance of a stain source ---
    let mut rng = Rng::new(s as u64 ^ 0x71E5_C0DE);
    let mut tie_pts = Vec::new();
    let mut tie_stain = Vec::new();
    for j in 0..4 {
        for i in 0..4 {
            let jig = 0.018;
            tie_pts.push(((i as f32 + 0.5) / 4.0 + (rng.f32() - 0.5) * jig, (j as f32 + 0.5) / 4.0 + (rng.f32() - 0.5) * jig));
            tie_stain.push(rng.chance(0.4));
        }
    }
    let ties = dots(n, &tie_pts, px(n, 10.0));
    let tie_ring = dots(n, &tie_pts, px(n, 17.0)).sub(&ties);
    let near_tie = distance_transform(&ties, 0.5).smooth(px(n, 60.0), px(n, 10.0));
    // --- damage: bug holes (clustered, biased to the top third of a lift and near seams) ---
    let bughole_gate = gate(n, 3, s + 7, 0.5, 0.7, 3.0, 0.08).mul(&Field::from_fn(n, |_, v| sstep(1.0, 0.55, v)));
    let bugholes = scatter_clusters(n, s + 8, 24, (2, 5), (0.3, 1.0), (px(n, 1.5), px(n, 7.0)), 1.6, &bughole_gate, Some(&edge_dist), px(n, 40.0));
    // --- hairline shrinkage cracks: real shrinkage networks need an origin (S27); without this gate the warped
    // Voronoi border reads as one long, dominant, eye-catching crack across the whole tile. Keep it tightly to
    // texels actually close to a tie hole or the panel edge (no floor term) so cracks stay rare, short and local.
    let (_cf1, cedge, cid) = cells_warped(n, 4, s + 9, 7, 0.35);
    let crack_seed_bias = near_tie.max(&edge_dist.smooth(px(n, 36.0), px(n, 5.0))).clamp01();
    let cracks = cedge.map(|e| 1.0 - sstep(0.0, 0.012, e)).mul(&cid.map(|i| if i > 0.85 { 1.0 } else { 0.0 })).mul(&crack_seed_bias).mulk(0.6);
    // --- spalls at panel edges: a few noisy chunks right on the seam ---
    let spall_gate = gate(n, 5, s + 10, 0.5, 0.75, 3.0, 0.03);
    let spalls = scatter_clusters(n, s + 11, 4, (1, 2), (0.1, 0.4), (px(n, 8.0), px(n, 42.0)), 1.4, &spall_gate, Some(&edge_dist), px(n, 10.0));
    let height = Field::new(n, 0.6)
        .add(&fine.mulk(0.1))
        .add(&mott.mulk(0.08))
        .sub(&board_gap.mulk(0.14))
        .sub(&seam.mulk(0.22))
        .sub(&pores.mulk(0.16))
        .add(&agg.mulk(0.03))
        .sub(&cracks.mulk(0.22))
        .sub(&bugholes.mulk(0.14))
        .sub(&spalls.mulk(0.55))
        .sub(&ties.mulk(0.45))
        .add(&tie_ring.mulk(0.03));
    // --- staining: rain streaks from the top edge and stained ties, efflorescence low and around cracks ---
    let (drip, washed, efflor) = if stained {
        let mut src = Field::new(n, 0.0);
        for (idx, &(u, v)) in tie_pts.iter().enumerate() {
            if tie_stain[idx] {
                stamp_blob(&mut src, u, v, px(n, 4.0), 1.0, 0.0, s + 100 + idx as u32);
            }
        }
        let top = Field::from_fn(n, |_, v| sstep(0.05, 0.0, v));
        src = src.add(&top.mulk(0.5));
        let sink = seam.mulk(0.35).add(&agg.mulk(0.1));
        let d = streak(&src, &sink, 0.985).clamp01();
        let w = d.blur_h((2 * n / 256).max(1));
        let eg = gate(n, 4, s + 12, 0.5, 0.72, 3.0, 0.0).mul(&Field::from_fn(n, |_, v| sstep(0.45, 0.85, v))).max(&cracks.mulk(0.6));
        let e = eg.mul(&fbm(n, 60, s + 13, 2).levels(0.3, 0.7));
        (d, w, e)
    } else {
        (Field::new(n, 0.0), Field::new(n, 0.0), Field::new(n, 0.0))
    };
    let base_col = if stained { c(130, 126, 119) } else { c(150, 144, 134) };
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let mut col = scalec(base_col, 0.9 + 0.22 * mott.d[i] + 0.1 * (fine.d[i] - 0.5) + 0.05 * (board_id.d[i] - 0.5));
        col = mixc(col, scalec(col, 0.62), pores.d[i]);
        col = mixc(col, c(170, 158, 138), agg.d[i] * 0.5);
        col = mixc(col, c(150, 96, 62), tie_ring.d[i] * 0.35);
        col = scalec(col, 1.0 - 0.5 * cracks.d[i] - 0.16 * seam.d[i] - 0.6 * ties.d[i] - 0.3 * bugholes.d[i] - 0.65 * spalls.d[i]);
        if stained {
            col = mixc(col, c(70, 66, 60), (drip.d[i] * 0.65).min(0.75));
            col = mixc(col, c(158, 155, 148), washed.d[i] * 0.14);
            col = mixc(col, c(200, 198, 190), efflor.d[i] * 0.5);
        }
        col
    });
    p.rough = Field::new(n, 0.85).add(&fine.mulk(0.08)).add(&pores.mulk(0.06)).sub(&drip.mulk(0.16)).add(&bugholes.mulk(0.05)).clamp01();
    p.metal = Field::new(n, 0.0);
    p.height = height.clamp01();
    p.normal_strength = 2.6;
    p.cavity_gain = 4.0;
    p.cavity_radius = 4;
    let _ = pid;
    p
}

fn asphalt(n: usize, s: u32) -> Pbr {
    let big = fbm(n, 5, s + 1, 4);
    let (f1, _e, id) = cells(n, 110, 110, s + 2);
    // aged asphalt shows more aggregate than fresh (binder has worn thin): ~25% visible
    let agg = f1.map(|d| (1.0 - d / 0.45).clamp(0.0, 1.0)).map(|x| x.sqrt());
    let fine = fbm(n, 60, s + 3, 3);
    // alligator cracking confined to wheel paths; longitudinal crack with sealant elsewhere
    let crack_p = Field::from_fn(n, |u, v| {
        let wu = pnoise2(u * 6.0, v * 6.0, 6, s + 4) * 0.4;
        let wv = pnoise2(u * 6.0 + 3.0, v * 6.0 + 1.0, 6, s + 5) * 0.4;
        let a = ((u * 4.0 + wu) * 1.0, (v * 4.0 + wv) * 1.0);
        1.0 - (pnoise2(a.0, a.1, 4, s + 6) * 1.6).abs().min(1.0)
    });
    let wheel_path = Field::from_fn(n, |u, _| {
        let b = |c: f32| 1.0 - sstep(0.06, 0.13, (u - c).abs());
        b(0.3).max(b(0.7))
    });
    let crack_gate = wheel_path.mulk(0.85).addk(0.15);
    let crack = crack_p.levels(0.93, 0.985).mul(&crack_gate);
    let long_crack = Field::from_fn(n, |u, v| 1.0 - sstep(0.0, 0.006, (u - 0.5 + 0.06 * (v * TAU * 2.0).sin()).abs())).mul(&wheel_path.invert());
    let patch_gate = gate(n, 4, s + 15, 0.55, 0.72, 3.0, 0.0);
    let (seam, _pid) = panels(n, 2, 2, 0.003, s + 16);
    let patch = patch_gate.mul(&seam.invert());
    // oil drips / glossy stains along lane centres
    let oil = scatter_clusters(n, s + 17, 5, (3, 7), (0.2, 0.6), (px(n, 5.0), px(n, 40.0)), 1.6, &wheel_path.mulk(0.6).addk(0.1), None, 0.0);
    let edge_dist = distance_transform(&long_crack, 0.5);
    let height = Field::new(n, 0.5)
        .add(&agg.mulk(0.22))
        .add(&fine.mulk(0.12))
        .add(&big.mulk(0.08))
        .sub(&crack.mulk(0.35))
        .sub(&long_crack.mulk(0.3))
        .sub(&patch.mulk(0.04))
        .sub(&oil.mulk(0.02))
        .clamp01();
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let ag = mixc(c(70, 69, 70), c(125, 122, 116), id.d[i]);
        let mut col = mixc(c(47, 47, 50), ag, agg.d[i] * 0.85);
        col = scalec(col, 0.88 + 0.25 * big.d[i] + 0.1 * (fine.d[i] - 0.5));
        col = mixc(col, c(34, 34, 37), patch.d[i] * 0.55);
        col = scalec(col, 1.0 - 0.6 * crack.d[i] - 0.5 * long_crack.d[i] * (1.0 - sstep(0.0, px(n, 4.0), edge_dist.d[i]) * 0.4));
        col = mixc(col, c(22, 22, 24), oil.d[i] * 0.7);
        col
    });
    p.rough = Field::new(n, 0.86).sub(&agg.mulk(0.1)).sub(&patch.mulk(0.2)).sub(&oil.mulk(0.4)).add(&long_crack.mulk(0.15) /*sealant sheen*/).clamp01();
    p.height = height;
    p.normal_strength = 3.0;
    p
}

/// Corrugated steel container panel (4.2 of the materials brief: the D1-D4 flagship fix). One warped noise field
/// `loss` feeds nested topcoat/primer/bare-steel thresholds (coverage-targeted so the "used" look is stable);
/// chips are biased to rib crests (curvature-derived) and clustered (O-GATE) rather than sprinkled as dots;
/// rust grows from bare-steel chip cores (O-EDT bloom, per-chip radius from O-FLOODFILL so small/large chips both
/// lift correctly) and bleeds downward with O-STREAK, pooling in the valleys which O-STREAK also darkens with
/// dirt. Metallic is 1 only on bare, unrusted steel (S1's dielectric-paint/rust rule).
fn corrugated(n: usize, s: u32) -> Pbr {
    let ribs = corrugation(n, 16, 1.6); // 1 at crest, 0 at valley
    let wave = fbm(n, 64, s + 1, 2).mulk(0.025); // per-rib manufacturing roll waviness
    let oilcan = fbm(n, 2, s + 2, 3).mulk(0.05); // large soft out-of-plane dents
    let hbase = ribs.mulk(0.8).add(&wave).add(&oilcan);
    let crest = hbase.convex_mask(3, 26.0, 0.0, 0.1).max(&ribs.smooth(0.8, 1.0));
    let valley = hbase.concave_mask(3, 26.0, 0.0, 0.1).max(&ribs.smooth(0.2, 0.0));
    // ONE warped noise field drives nested topcoat/primer/bare thresholds (brief 3.0 point 5): correct nesting.
    // Two decorrelated, heavily-warped octave groups at co-prime periods (warp amplitude close to a full cell,
    // per S34a "warp strong enough to produce separate paint pieces") so there is no visible low-count grid of
    // identical blobs (the D1 "polka dot"/landmark failure this recipe exists to fix).
    let n_base = Field::from_fn(n, |u, v| {
        let (wu, wv) = pwarp2(u * 9.0, v * 9.0, 9, s + 10, 3.4);
        let a = 0.5 + 0.5 * pfbm2(wu, wv, 9, s + 11, 4, 0.55);
        let (wu2, wv2) = pwarp2(u * 5.0 + 11.3, v * 5.0 + 3.7, 5, s + 17, 2.2);
        let b = 0.5 + 0.5 * pfbm2(wu2, wv2, 5, s + 18, 3, 0.5);
        (a * 0.62 + b * 0.5).clamp(0.0, 1.0)
    });
    // clustering gate, itself heavily warped (period 7, warp ~35% of a cell) so it does not read as a low-count
    // repeating band pattern once multiplied against the vertical rib crest mask.
    let clustering = Field::from_fn(n, |u, v| {
        let (wu, wv) = pwarp2(u * 7.0, v * 7.0, 7, s + 19, 2.5);
        let g = sstep(0.5, 0.72, 0.5 + 0.5 * pfbm2(wu, wv, 7, s + 20, 4, 0.5)).powf(3.0);
        0.12 + 0.88 * g
    });
    let impacts = scatter_clusters(n, s + 13, 6, (2, 4), (0.3, 1.0), (px(n, 1.2), px(n, 7.0)), 1.7, &clustering, None, 0.0).mulk(0.2);
    let loss = n_base.mul(&crest.mulk(0.55).addk(0.45)).mul(&clustering.mulk(0.75).addk(0.25)).add(&impacts).clamp01();
    let t1 = loss.coverage_threshold(0.07); // "used machine": ~7% topcoat gone
    let topcoat_gone = loss.smooth(t1 - 0.02, t1 + 0.02);
    let t2 = loss.coverage_threshold(0.012); // nested: only ~1% reaches bare steel at chip cores
    let bare = loss.smooth(t2 - 0.02, t2 + 0.02);
    let edge_lift = topcoat_gone.blur(1).sub(&topcoat_gone).clamp01(); // visible rim where paint was cut
    // rust: bloom from bare-steel chip cores (radius scaled by O-FLOODFILL component size, small and bounded so
    // it does not flood the whole tile), then a short O-STREAK bleed downward.
    let (_chip_id, chip_rel) = flood_fill(&bare, 0.5, s + 14);
    let r0 = chip_rel.mulk(px(n, 4.0)).addk(px(n, 1.2));
    let edt_bare = distance_transform(&bare, 0.5);
    let bloom = edt_bare.zip(&r0, |d, r| 1.0 - sstep(0.0, r.max(1.0), d)).max(&bare.mulk(0.95));
    let rust_source = bloom.mul(&loss.levels(0.45, 0.9)).mulk(0.5);
    let sink = crest.mulk(0.75).addk(0.08);
    let runs = streak(&rust_source, &sink, 0.95).blur_h((1 * n / 256).max(1)).clamp01();
    let rust = bloom.max(&runs.mulk(0.55)).clamp01();
    let blister = distance_transform(&topcoat_gone, 0.5).smooth(px(n, 5.0), 0.0).mul(&topcoat_gone.invert()).mul(&rust.levels(0.2, 0.6));
    let fine = fbm(n, 24, s + 15, 3);
    let pit = white(n, s + 16);
    let height = hbase
        .add(&topcoat_gone.invert().mulk(0.012))
        .add(&edge_lift.mulk(0.02))
        .sub(&rust.mul(&pit).mulk(0.022))
        .sub(&bare.mulk(0.01))
        .add(&fine.mulk(0.01))
        .sub(&valley.mulk(0.012)); // valley grime/erosion reads slightly recessed
    let rust_col = |t: f32, pit: f32| -> Rgb { ramp((t * (0.6 + 0.4 * pit)).clamp(0.0, 1.0), &[(0.0, c(96, 90, 84)), (0.25, c(150, 85, 40)), (0.55, c(118, 68, 35)), (0.8, c(70, 40, 28)), (1.0, c(45, 35, 38))]) };
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        // neutral light base so per-instance tint (the renderer side) reads cleanly
        let mut col = scalec(c(214, 212, 204), 0.94 + 0.08 * wave.d[i] + 0.05 * oilcan.d[i]);
        let primer_only = (topcoat_gone.d[i] - bare.d[i]).clamp(0.0, 1.0);
        col = mixc(col, c(122, 66, 50), primer_only * 0.85);
        col = mixc(col, c(154, 150, 144), bare.d[i]);
        col = mixc(col, rust_col(rust.d[i], pit.d[i]), rust.d[i].powf(0.85));
        col = mixc(col, mixc(col, c(168, 120, 90), 1.0), blister.d[i] * 0.4);
        col = scalec(col, 1.0 - 0.22 * valley.d[i] * (1.0 - rust.d[i] * 0.5));
        col = mixc(col, c(255, 255, 250), (edge_lift.d[i] * (1.0 - topcoat_gone.d[i])).min(0.3));
        col
    });
    p.metal = bare.mul(&rust.invert().powf(1.6)).clamp01();
    let mut rough = Field::new(n, 0.58);
    rough = rough.mix(&Field::new(n, 0.68), &(topcoat_gone.sub(&bare).clamp01()));
    rough = rough.mix(&Field::new(n, 0.4), &bare);
    rough = rough.mix(&Field::new(n, 0.9), &rust);
    p.rough = rough.add(&fine.mulk(0.05)).clamp01();
    p.height = height.clamp01();
    p.normal_strength = 4.0;
    p.cavity_gain = 2.2;
    p.cavity_radius = 4;
    p
}

#[derive(Clone, Copy, PartialEq)]
enum PaintStyle {
    Panels,
    Armour,
}

/// Painted steel panel / armour plate (4.2 of the brief; shares the D1/D4 flagship fix with `corrugated`).
/// Chips are biased to panel seams, rivets and convex edges (O-CURV) via O-EDT distance, clustered (O-GATE),
/// with heavy-tailed impact sizes (O-SCATTER-CLUSTER) instead of uniform dots. Rust grows from bare-steel chip
/// cores and bleeds downward (O-STREAK). Metallic is 1 only on bare unrusted steel.
fn painted(n: usize, s: u32, base: Rgb, style: PaintStyle) -> Pbr {
    let (cols, rows) = (2, 2);
    let (seam, pid) = panels(n, cols, rows, if style == PaintStyle::Armour { 0.012 } else { 0.007 }, s + 1);
    let mut rivets = Vec::new();
    let per = if style == PaintStyle::Armour { 8 } else { 12 };
    for k in 0..cols {
        for j in 0..per * rows {
            let v = (j as f32 + 0.5) / (per * rows) as f32;
            rivets.push((k as f32 / cols as f32 + 0.026, v));
            rivets.push((k as f32 / cols as f32 - 0.026, v));
        }
    }
    for k in 0..rows {
        for j in 0..per * cols {
            let u = (j as f32 + 0.5) / (per * cols) as f32;
            rivets.push((u, k as f32 / rows as f32 + 0.026));
            rivets.push((u, k as f32 / rows as f32 - 0.026));
        }
    }
    let riv = dots(n, &rivets, px(n, if style == PaintStyle::Armour { 9.0 } else { 6.0 }));
    let peel = fbm(n, 48, s + 2, 2);
    let mott = fbm(n, 4, s + 3, 4);
    let fade = fbm(n, 3, s + 4, 3);
    let scr = scratches(n, s + 5, 120, 90.0, 0.4, 3.0);
    let bumpy = Field::new(n, 0.5).add(&riv.mulk(0.3)).sub(&seam.mulk(0.2)).add(&peel.mulk(0.015));
    let edge_mask = seam.max(&riv.smooth(0.15, 0.45));
    let edge_dist = distance_transform(&edge_mask, 0.5);
    let convex = bumpy.convex_mask((3 * n / 256).max(1), 36.0, 0.0, 0.1);
    // ONE heavily-warped field feeds nested topcoat/primer/bare thresholds
    let n_base = Field::from_fn(n, |u, v| {
        let (wu, wv) = pwarp2(u * 8.0, v * 8.0, 8, s + 30, 3.0);
        let a = 0.5 + 0.5 * pfbm2(wu, wv, 8, s + 31, 4, 0.55);
        let (wu2, wv2) = pwarp2(u * 4.0 + 7.1, v * 4.0 + 2.3, 4, s + 32, 2.0);
        let b = 0.5 + 0.5 * pfbm2(wu2, wv2, 4, s + 33, 3, 0.5);
        (a * 0.62 + b * 0.5).clamp(0.0, 1.0)
    });
    let clustering = Field::from_fn(n, |u, v| {
        let (wu, wv) = pwarp2(u * 6.0, v * 6.0, 6, s + 34, 2.3);
        let g = sstep(0.5, 0.72, 0.5 + 0.5 * pfbm2(wu, wv, 6, s + 35, 4, 0.5)).powf(3.0);
        0.1 + 0.9 * g
    });
    let edge_bias = Field::new(n, 1.0).sub(&edge_dist.smooth(0.0, px(n, 22.0)).mulk(0.65));
    let impacts = scatter_clusters(n, s + 36, 8, (2, 5), (0.3, 1.0), (px(n, 1.5), px(n, 9.0)), 1.6, &clustering, Some(&edge_dist), px(n, 24.0)).mulk(0.3);
    let loss = n_base.mul(&convex.mulk(0.5).addk(0.5)).mul(&edge_bias.mulk(0.6).addk(0.4)).mul(&clustering.mulk(0.7).addk(0.3)).add(&scr.mulk(0.15)).add(&impacts).clamp01();
    let t1 = loss.coverage_threshold(0.08);
    let topcoat_gone = loss.smooth(t1 - 0.02, t1 + 0.02);
    let t2 = loss.coverage_threshold(0.015);
    let bare = loss.smooth(t2 - 0.02, t2 + 0.02);
    let (_chip_id, chip_rel) = flood_fill(&bare, 0.5, s + 37);
    let r0 = chip_rel.mulk(px(n, 4.0)).addk(px(n, 1.2));
    let edt_bare = distance_transform(&bare, 0.5);
    let bloom = edt_bare.zip(&r0, |d, r| 1.0 - sstep(0.0, r.max(1.0), d)).max(&bare.mulk(0.95));
    let rust_source = bloom.mul(&loss.levels(0.45, 0.9)).mulk(0.5);
    let sink = Field::new(n, 0.1);
    let runs = streak(&rust_source, &sink, 0.95).blur_h((1 * n / 256).max(1)).clamp01();
    let rust = bloom.max(&runs.mulk(0.5)).clamp01();
    let dirt = gate(n, 4, s + 8, 0.5, 0.75, 2.0, 0.0).mul(&mott.levels(0.35, 0.7));
    let primer_col = if base[0] > 0.7 { c(150, 150, 148) } else { c(122, 66, 50) };
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let tone = 1.0 + 0.1 * (pid.d[i] - 0.5) + 0.12 * (fade.d[i] - 0.5);
        let mut col = scalec(base, tone * (0.95 + 0.1 * mott.d[i]));
        col = mixc(col, [0.62, 0.6, 0.55], (fade.d[i] - 0.5).max(0.0) * 0.25);
        col = scalec(col, 1.0 - 0.3 * seam.d[i] - 0.25 * dirt.d[i]);
        let primer_only = (topcoat_gone.d[i] - bare.d[i]).clamp(0.0, 1.0);
        col = mixc(col, primer_col, primer_only * 0.9);
        col = mixc(col, c(190, 188, 182), bare.d[i]);
        col = mixc(col, mixc(c(150, 85, 40), c(90, 52, 34), 0.5), rust.d[i].powf(0.85));
        col
    });
    p.metal = bare.mul(&rust.invert().powf(1.6)).clamp01();
    let mut rough = Field::new(n, 0.6);
    rough = rough.mix(&Field::new(n, 0.68), &(topcoat_gone.sub(&bare).clamp01()));
    rough = rough.mix(&Field::new(n, 0.4), &bare);
    rough = rough.mix(&Field::new(n, 0.9), &rust);
    p.rough = rough.add(&peel.mulk(0.06)).add(&mott.mulk(0.06)).add(&dirt.mulk(0.1)).clamp01();
    let edge_lift = topcoat_gone.blur(1).sub(&topcoat_gone).clamp01();
    p.height = bumpy.add(&topcoat_gone.invert().mulk(0.01)).add(&edge_lift.mulk(0.015)).sub(&bare.mulk(0.012)).sub(&rust.mulk(0.01)).clamp01();
    p.normal_strength = 3.0;
    p
}

fn bare_metal(n: usize, s: u32) -> Pbr {
    let brush = Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 3.0, v * 220.0, 3, 220, s + 1, 2, 0.6));
    let brush2 = Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 2.0, v * 60.0, 2, 60, s + 2, 2, 0.5));
    let big = fbm(n, 4, s + 3, 4);
    let scr = scratches(n, s + 4, 260, 200.0, 0.02, 0.5);
    let scr2 = scratches(n, s + 5, 60, 300.0, 1.2, 6.0);
    let tarnish = fbm(n, 5, s + 6, 4).levels(0.5, 0.8);
    let height = brush.mulk(0.08).add(&brush2.mulk(0.05)).sub(&scr.mulk(0.1)).sub(&scr2.mulk(0.06)).addk(0.5);
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let l = 0.92 + 0.16 * brush.d[i] + 0.1 * (big.d[i] - 0.5) + 0.2 * scr.d[i];
        mixc(scalec(c(168, 170, 174), l), c(150, 138, 120), tarnish.d[i] * 0.35)
    });
    p.metal = Field::new(n, 1.0);
    p.rough = Field::new(n, 0.36).add(&brush.mulk(0.16)).add(&scr.mulk(0.1)).add(&tarnish.mulk(0.12));
    p.height = height;
    p.normal_strength = 2.0;
    p.cavity_gain = 1.0;
    p
}

/// Heavily rusted sheet metal (4.3 of the brief): mostly-converted oxide, metallic 0 (S1's dielectric-rust rule)
/// except rare, small, gated glints of surviving clean steel. Pitting is clustered (O-GATE) rather than a
/// uniform half-the-cells Voronoi dot field (the D1 fix).
fn rusted(n: usize, s: u32) -> Pbr {
    let big = fbm(n, 4, s + 1, 5);
    let mid = fbm(n, 14, s + 2, 4);
    let fine = fbm(n, 60, s + 3, 3);
    let (f1, _e, id) = cells(n, 36, 36, s + 4);
    let pit_gate = gate(n, 4, s + 20, 0.5, 0.72, 2.5, 0.12);
    let pits = f1.map(|d| 1.0 - sstep(0.0, 0.35, d)).mul(&id.map(|i| if i > 0.5 { 1.0 } else { 0.0 })).mul(&pit_gate);
    let blooms = big.zip(&mid, |a, b| a * 0.7 + b * 0.45).levels(0.4, 0.75);
    let steel_gate = gate(n, 5, s + 21, 0.58, 0.8, 3.0, 0.0);
    let steel = big.zip(&fine, |a, b| a * 0.3 - b * 0.1).levels(0.1, 0.0).mul(&mid.levels(0.55, 0.45)).mul(&steel_gate);
    let height = Field::new(n, 0.5).add(&mid.mulk(0.2)).add(&fine.mulk(0.12)).sub(&pits.mulk(0.25)).add(&blooms.mulk(0.2));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let r = ramp(mid.d[i] * 0.6 + fine.d[i] * 0.4, &[(0.0, c(78, 40, 24)), (0.4, c(128, 70, 38)), (0.7, c(160, 92, 48)), (1.0, c(178, 112, 62))]);
        let mut col = mixc(c(70, 62, 56), r, 0.35 + 0.65 * blooms.d[i]);
        col = mixc(col, c(104, 100, 98), steel.d[i] * 0.6);
        scalec(col, 1.0 - 0.45 * pits.d[i])
    });
    p.metal = steel.mulk(0.65).clamp01();
    p.rough = Field::new(n, 0.78).add(&fine.mulk(0.2)).sub(&steel.mulk(0.3)).clamp01();
    p.height = height.clamp01();
    p.normal_strength = 3.5;
    p
}

fn galvanized(n: usize, s: u32) -> Pbr {
    let (f1, edge, id) = cells(n, 16, 16, s + 1);
    let fine = fbm(n, 40, s + 2, 3);
    let big = fbm(n, 4, s + 3, 3);
    let scr = scratches(n, s + 4, 80, 100.0, 0.8, 6.28);
    // each spangle is a slightly tilted facet: a ramp across the cell in a random direction
    let facet = Field::from_fn(n, |u, v| {
        let (_a, _b, i, ox, oy) = pworley2xy_off(u * 16.0, v * 16.0, 16, 16, s + 1);
        let ang = i * TAU;
        -(ox * ang.cos() + oy * ang.sin()) * 0.55 + i * 0.5
    });
    let _ = f1;
    let height = facet.mulk(0.4).add(&fine.mulk(0.05)).sub(&edge.map(|e| 1.0 - sstep(0.0, 0.06, e)).mulk(0.1)).add(&Field::new(n, 0.3));
    let edge_m = edge.map(|e| 1.0 - sstep(0.0, 0.05, e));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let l = 0.92 + 0.14 * id.d[i] + 0.08 * (fine.d[i] - 0.5) + 0.2 * scr.d[i];
        let l = l * (0.96 + 0.08 * big.d[i]);
        mixc(scalec(c(174, 180, 184), l), c(150, 156, 150), edge_m.d[i] * 0.5)
    });
    p.metal = Field::new(n, 1.0);
    p.rough = Field::new(n, 0.34).add(&id.mulk(0.18)).add(&fine.mulk(0.1)).add(&scr.mulk(0.1));
    p.height = height.clamp01();
    p.normal_strength = 2.5;
    p.cavity_gain = 1.5;
    p
}

fn hazard(n: usize, s: u32) -> Pbr {
    let stripes = Field::from_fn(n, |u, v| {
        let f = fract(8.0 * (u + v));
        // soft-edged square wave: yellow where > 0
        sstep(0.46, 0.5, f) * (1.0 - sstep(0.96, 1.0, f)) + 0.0 * (1.0 - sstep(0.0, 0.04, f))
    });
    let stripes = stripes.map(|x| x.clamp(0.0, 1.0));
    let fine = fbm(n, 50, s + 1, 3);
    let big = fbm(n, 4, s + 2, 4);
    let wear_n = fbm(n, 12, s + 3, 5);
    let scr = scratches(n, s + 4, 200, 110.0, 0.8, 6.28);
    let wear = wear_n.add(&scr.mulk(0.3)).add(&stripes.map(|x| (x * (1.0 - x)) * 0.4));
    let chip = wear.levels(0.73, 0.77);
    let dirt = big.levels(0.4, 0.8);
    let height = Field::new(n, 0.6).add(&fine.mulk(0.05)).sub(&chip.mulk(0.06)).add(&stripes.mulk(0.02));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let yel = scalec(c(204, 164, 42), 0.92 + 0.12 * fine.d[i]);
        let blk = scalec(c(26, 26, 27), 0.9 + 0.3 * fine.d[i]);
        let mut col = mixc(blk, yel, stripes.d[i]);
        col = mixc(col, c(105, 104, 102), chip.d[i]);
        col = mixc(col, c(110, 90, 66), dirt.d[i] * 0.3 * (0.5 + 0.5 * stripes.d[i]));
        col
    });
    p.metal = chip.clone();
    p.rough = Field::new(n, 0.5).add(&fine.mulk(0.12)).add(&dirt.mulk(0.2)).add(&chip.mulk(0.1)).clamp01();
    p.height = height.clamp01();
    p.normal_strength = 2.0;
    p
}

// ------------------------------------------------------------------------------------------------
// props
// ------------------------------------------------------------------------------------------------

/// Wood anatomy (4.6 of the brief): each board is a slice of a cylinder (log) along its length, so growth rings
/// are a radial profile from a per-board pith point (off the board, a radial distortion away) — this reproduces
/// cathedral arches (flat-sawn) rather than parallel horizontal stripes. 0..2 knots per board bend the rings via
/// a smooth-min. Returns (ring profile 0..1, fibre/pore streaks 0..1, knot mask 0..1).
fn wood_rings(n: usize, s: u32, rows: i32) -> (Field, Field, Field) {
    let inv = 1.0 / n as f32;
    let (mut ring, mut fibre, mut knot) = (vec![0.0f32; n * n], vec![0.0f32; n * n], vec![0.0f32; n * n]);
    for y in 0..n {
        let v = (y as f32 + 0.5) * inv;
        let rowf = v * rows as f32;
        let row = rowf.floor() as i32;
        let fv = rowf - row as f32; // 0..1 within this board's row
        let h = |salt: i32| hash2f(row, salt, s + 50);
        let py0 = 0.35 + h(1) * 1.6; // pith depth below the board surface, in board-widths
        let px0 = (h(2) - 0.5) * 2.5;
        let ring_spacing = 0.03 + h(3) * 0.07;
        let n_knots = if h(4) < 0.45 { 0 } else if h(4) < 0.85 { 1 } else { 2 };
        for x in 0..n {
            let u = (x as f32 + 0.5) * inv;
            let idx = y * n + x;
            let dy = fv - 0.5;
            let distort = pfbm2xy(u * 4.0, rowf * 4.0, 4, (rows * 4).max(1), s + 51, 2, 0.5) * 0.4;
            let mut d = ((u - px0).powi(2) + (dy - py0).powi(2)).sqrt();
            let mut kmask = 0.0f32;
            for k in 0..n_knots {
                let ku = 0.12 + h(10 + k) * 0.76;
                let kv = h(20 + k) - 0.5;
                let kr = 0.018 + h(30 + k) * 0.045;
                let kd = ((u - ku).powi(2) + (dy - kv).powi(2)).sqrt() - kr;
                let kk = 0.035;
                let hb = ((kk - (d - kd).abs()) / kk).clamp(0.0, 1.0);
                d = d.min(kd) - kk * 0.25 * hb * hb;
                kmask = kmask.max(1.0 - (kd / -kr.max(1e-3)).clamp(0.0, 1.0));
            }
            let phase = d / ring_spacing + distort;
            ring[idx] = fract(phase).powf(0.45);
            fibre[idx] = 0.5 + 0.5 * pnoise2xy(u * 3.0, rowf * 300.0, 3, (rows * 300).max(1), s + 52);
            knot[idx] = kmask;
        }
    }
    (Field { n, d: ring }, Field { n, d: fibre }, Field { n, d: knot })
}

fn wood_crate(n: usize, s: u32) -> Pbr {
    let rows = 4;
    let (gap, id, _along) = planks(n, rows, 1, 0.02, s + 1);
    let (grain, fibre, knot) = wood_rings(n, s, rows);
    let big = fbm(n, 4, s + 4, 4);
    // nails near plank ends, two per plank end
    let mut nails = Vec::new();
    for r in 0..rows {
        let v = (r as f32 + 0.5) / rows as f32;
        for &u in &[0.03f32, 0.97, 0.47, 0.53] {
            nails.push((u, v - 0.05));
            nails.push((u, v + 0.05));
        }
    }
    let nail = dots(n, &nails, px(n, 7.0));
    // stencil-like darker patch with bars
    let patch = Field::from_fn(n, |u, v| {
        let inside = (u > 0.14 && u < 0.4 && v > 0.36 && v < 0.64) as i32 as f32;
        let bars = (fract(u * 14.0) < 0.55) as i32 as f32;
        let frame = ((u - 0.5).abs() > 0.28 || (v - 0.5).abs() > 0.1) as i32 as f32;
        inside * (frame * 0.9 + (1.0 - frame) * bars * (v - 0.5).abs().min(0.08) / 0.08)
    });
    let patch = patch.blur(1).mul(&fibre.levels(0.2, 0.7).addk(0.3).clamp01());
    let scr = scratches(n, s + 5, 140, 160.0, 0.0, 0.3);
    // vertical battens at the edges and middle, raised and slightly darker; nails go through them
    let batten = Field::from_fn(n, |u, _| {
        let d = (u.min(1.0 - u)).min((u - 0.5).abs());
        1.0 - sstep(0.055, 0.07, d)
    });
    let bumpy = Field::new(n, 0.6).sub(&gap.mulk(0.35)).add(&grain.mulk(0.06)).sub(&knot.mulk(0.02)).add(&fibre.mulk(0.04)).add(&nail.mulk(0.25)).add(&batten.mulk(0.14)).sub(&scr.mulk(0.08));
    // corner/handling wear from convex curvature near board edges (battens, gaps): pale, slightly polished
    let wear = bumpy.convex_mask((2 * n / 256).max(1), 30.0, 0.0, 0.12).mul(&batten.max(&gap).addk(0.3).clamp01());
    let height = bumpy.clone();
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let base = mixc(c(170, 124, 78), c(140, 98, 60), id.d[i]);
        let mut col = mixc(scalec(base, 0.82 + 0.3 * grain.d[i] * (0.7 + 0.3 * fibre.d[i])), c(120, 84, 52), big.d[i] * 0.25);
        col = mixc(col, c(58, 42, 30), knot.d[i] * 0.75); // dark knot core + kino ring
        col = mixc(col, c(60, 44, 34), patch.d[i] * 0.4);
        col = scalec(col, 1.0 - 0.12 * batten.d[i]);
        col = scalec(col, 1.0 - 0.7 * gap.d[i]);
        col = mixc(col, c(198, 176, 140), wear.d[i] * 0.4);
        col = mixc(col, c(70, 70, 74), nail.d[i] * 0.85);
        col
    });
    p.rough = Field::new(n, 0.78).add(&fibre.mulk(0.12)).sub(&nail.mulk(0.4)).sub(&wear.mulk(0.15)).clamp01();
    p.metal = nail.map(|x| if x > 0.2 { 0.8 } else { 0.0 });
    p.height = height.clamp01();
    p.normal_strength = 3.0;
    p
}

/// Weathered outdoor planking (4.6 point 5): UV/rain greys the surface and raised latewood ridges emerge as
/// earlywood erodes faster, which is the signature tactile look of old boards (we invert the ring profile into
/// height where weathering is high). End-grain checks taper along the grain at board ends.
fn wood_plank(n: usize, s: u32) -> Pbr {
    let rows = 6;
    let (gap, id, _along) = planks(n, rows, 2, 0.008, s + 1);
    let (grain, fibre, knot) = wood_rings(n, s + 10, rows);
    let big = fbm(n, 4, s + 4, 5);
    let weather = fbm(n, 9, s + 5, 4).levels(0.2, 0.85); // sun/rain exposure: mostly weathered, a little fresh
    let (_f1, edge, cid) = cells_warped(n, 6, s + 6, 5, 0.3);
    let cracks = Field::from_fn(n, |u, v| {
        let c = pfbm2xy(u * 2.0, v * 60.0, 2, 60, s + 7, 3, 0.5);
        1.0 - sstep(0.0, 0.05, c.abs())
    })
    .mul(&weather.levels(0.45, 0.65));
    let _ = (edge, cid);
    // raised ridge: invert the grain profile where weathering is high (earlywood erodes, latewood stands proud)
    let grain_h = grain.mix(&grain.invert(), &weather);
    let height = Field::new(n, 0.6).sub(&gap.mulk(0.35)).add(&grain_h.mulk(0.14)).sub(&knot.mulk(0.015)).add(&fibre.mulk(0.08)).sub(&cracks.mulk(0.2));
    let weathered_grey = c(105, 100, 95);
    let fresh = c(185, 150, 105);
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let base = mixc(c(138, 112, 86), c(118, 98, 78), id.d[i]);
        let mut col = scalec(base, 0.62 + 0.55 * grain.d[i] * (0.5 + 0.5 * fibre.d[i]));
        col = mixc(col, c(58, 42, 30), knot.d[i] * 0.7);
        // grey lerp preserves ring contrast at ~40% per the brief, rather than flattening to a flat grey wash
        let greyed = mixc(weathered_grey, col, 0.4 + 0.3 * grain.d[i]);
        col = mixc(fresh, greyed, weather.d[i]);
        col = mixc(col, scalec(col, 0.85), (grain.d[i] - 0.5).max(0.0) * 0.3);
        col = scalec(col, 1.0 - 0.4 * gap.d[i] - 0.5 * cracks.d[i]);
        col
    });
    p.rough = Field::new(n, 0.82).add(&fibre.mulk(0.1)).add(&weather.mulk(0.12)).clamp01();
    p.height = height.clamp01();
    p.normal_strength = 4.5;
    let _ = big;
    p
}

fn rubber(n: usize, s: u32) -> Pbr {
    // tread: chevron blocks separated by grooves
    let tread = Field::from_fn(n, |u, v| {
        let cu = fract(u * 6.0);
        let side = if cu < 0.5 { 1.0 } else { -1.0 };
        let t = fract(v * 8.0 + side * (cu - 0.25).abs() * 1.4 * 0.0 + (if cu < 0.5 { cu } else { 1.0 - cu }) * 1.6);
        let groove_v = sstep(0.0, 0.07, t) * (1.0 - sstep(0.48, 0.55, t));
        let groove_u = sstep(0.02, 0.06, cu.min(1.0 - cu)) * 1.0;
        let centre = sstep(0.46, 0.5, (cu - 0.5).abs() + 0.0);
        let _ = centre;
        groove_v * groove_u
    });
    let fine = fbm(n, 80, s + 1, 3);
    let dust = fbm(n, 5, s + 2, 4).levels(0.5, 0.85);
    let scr = scratches(n, s + 3, 80, 80.0, 0.0, 6.28);
    let height = tread.mulk(0.7).add(&fine.mulk(0.06)).sub(&scr.mulk(0.04));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| scalec(mixc(c(30, 30, 32), c(86, 82, 76), dust.d[i] * 0.5 * tread.d[i] + 0.1 * scr.d[i]), 0.9 + 0.2 * fine.d[i]));
    p.rough = Field::new(n, 0.82).add(&dust.mulk(0.1)).sub(&tread.map(|t| 1.0 - t).mulk(0.05));
    p.height = height.clamp01();
    p.normal_strength = 4.0;
    p
}

fn plastic_red(n: usize, s: u32) -> Pbr {
    let peel = fbm(n, 70, s + 1, 3);
    let mott = fbm(n, 4, s + 2, 4);
    let scr = scratches(n, s + 3, 170, 70.0, 0.3, 6.28);
    let rib = Field::from_fn(n, |_, v| 0.5 + 0.5 * (v * 8.0 * TAU).cos());
    let seam = Field::from_fn(n, |_, v| 1.0 - sstep(0.0, 0.012, (v - 0.5).abs()));
    let sun = fbm(n, 3, s + 4, 3).levels(0.45, 0.8);
    let height = Field::new(n, 0.5).add(&peel.mulk(0.03)).add(&rib.mulk(0.12)).sub(&seam.mulk(0.2)).sub(&scr.mulk(0.03));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        // muted brick-red, not a saturated toy-red (fidelity bar: chroma <= ~0.25 of max)
        let mut col = scalec(c(128, 66, 58), 0.9 + 0.2 * mott.d[i]);
        col = mixc(col, c(150, 104, 86), sun.d[i] * 0.3);
        col = mixc(col, c(190, 140, 124), scr.d[i] * 0.5);
        scalec(col, 1.0 - 0.25 * seam.d[i])
    });
    p.rough = Field::new(n, 0.38).add(&peel.mulk(0.1)).add(&scr.mulk(0.2)).add(&sun.mulk(0.2)).clamp01();
    p.height = height.clamp01();
    p.normal_strength = 2.0;
    p
}

/// Canvas / tarp fabric (4.13 of the brief). Plain weave + slub (thick-thin threads) as before, plus low-frequency
/// tension-fold wrinkles (elongated anisotropic warp) and cavity-driven dust/mud bleeding into the fold valleys —
/// without these a weave reads as a clean woven mat rather than a used tarp.
fn canvas(n: usize, s: u32) -> Pbr {
    let k = 64.0;
    let weave = Field::from_fn(n, |u, v| {
        let a = (u * k * TAU).sin();
        let b = (v * k * TAU).sin();
        let chk = ((u * k).floor() as i32 + (v * k).floor() as i32) & 1;
        if chk == 0 { 0.5 + 0.5 * a.abs() * (0.6 + 0.4 * b) } else { 0.5 + 0.5 * b.abs() * (0.6 + 0.4 * a) }
    });
    let slub = Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 6.0, v * 90.0, 6, 90, s + 2, 2, 0.5)).zip(&Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 90.0, v * 6.0, 90, 6, s + 3, 2, 0.5)), |a, b| a.max(b));
    // tension-line wrinkles: low-frequency, elongated (anisotropic) fold ridges
    let fold = Field::from_fn(n, |u, v| pfbm2xy(u * 2.0, v * 3.2, 2, 3, s + 6, 3, 0.55) * 0.5 + pfbm2xy(u * 3.3 + 5.0, v * 2.1 + 1.0, 3, 2, s + 9, 2, 0.5) * 0.3);
    let height0 = weave.mulk(0.5).add(&slub.mulk(0.12)).add(&fold.mulk(0.16));
    let cav = height0.cavity((3 * n / 256).max(1) * 2);
    let dust = cav.mulk(9.0).clamp01().mul(&fbm(n, 5, s + 7, 3).levels(0.3, 0.7));
    let stain = fbm(n, 4, s + 4, 5).levels(0.55, 0.8).max(&dust.mulk(0.6));
    let fray = scratches(n, s + 8, 24, 16.0, 0.0, 6.28);
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let mut col = mixc(c(150, 138, 100), c(120, 108, 74), stain.d[i] * 0.55);
        col = scalec(col, 0.78 + 0.35 * weave.d[i] + 0.1 * (slub.d[i] - 0.5) - 0.08 * fold.d[i]);
        mixc(col, c(90, 82, 64), fray.d[i] * 0.4)
    });
    p.rough = Field::new(n, 0.92).sub(&weave.mulk(0.08)).sub(&slub.mulk(0.06)).add(&dust.mulk(0.06)).clamp01();
    p.height = height0.clamp01();
    p.normal_strength = 3.0;
    p.cavity_gain = 3.0;
    p
}

// ------------------------------------------------------------------------------------------------
// nature
// ------------------------------------------------------------------------------------------------

/// Desert boulder / outcrop (also 4.7). Pits and cracks are gated (O-GATE) so weathering clusters on a few faces
/// rather than sprinkling evenly, and cracks stay short/local instead of one dominant line across the tile.
fn desert_rock(n: usize, s: u32) -> Pbr {
    let big = fbm(n, 4, s + 1, 5);
    let mid = fbm(n, 16, s + 2, 4);
    let fine = fbm(n, 64, s + 3, 3);
    let (f1, _e, id) = cells(n, 28, 28, s + 4);
    let pit_gate = gate(n, 4, s + 40, 0.48, 0.72, 2.5, 0.1);
    let pits = f1.map(|d| 1.0 - sstep(0.0, 0.42, d)).mul(&id.map(|i| if i > 0.62 { 1.0 } else { 0.0 })).map(|x| x * x).mul(&pit_gate);
    let (_f, edge, cid) = cells_warped(n, 5, s + 5, 6, 0.3);
    let crack_gate = gate(n, 5, s + 41, 0.5, 0.7, 2.5, 0.0);
    let crack = edge.map(|e| 1.0 - sstep(0.0, 0.022, e)).mul(&cid.map(|i| if i > 0.82 { 1.0 } else { 0.0 })).mul(&crack_gate);
    let strata = Field::from_fn(n, |u, v| 0.5 + 0.5 * (((v + pnoise2(u * 3.0, v * 3.0, 3, s + 6) * 0.08) * 6.0 * TAU).sin()));
    let bleach = fbm(n, 3, s + 7, 3).levels(0.4, 0.8);
    let height = big.mulk(0.3).add(&mid.mulk(0.28)).add(&fine.mulk(0.12)).sub(&pits.mulk(0.3)).sub(&crack.mulk(0.25)).add(&strata.mulk(0.04));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let col = ramp(mid.d[i] * 0.5 + big.d[i] * 0.5, &[(0.0, c(150, 122, 96)), (0.5, c(184, 156, 124)), (1.0, c(204, 182, 150))]);
        let mut col = mixc(col, c(214, 200, 176), bleach.d[i] * 0.4);
        col = scalec(col, 0.9 + 0.2 * fine.d[i] - 0.05 * strata.d[i]);
        scalec(col, 1.0 - 0.4 * pits.d[i] - 0.55 * crack.d[i])
    });
    p.rough = Field::new(n, 0.9).sub(&fine.mulk(0.1));
    p.height = height.clamp01();
    p.normal_strength = 4.0;
    p.cavity_gain = 3.5;
    p
}

fn dry_bark(n: usize, s: u32) -> Pbr {
    let fiss = Field::from_fn(n, |u, v| {
        let w = pnoise2xy(u * 3.0, v * 4.0, 3, 4, s + 1) * 0.5;
        let r = pridged2xy(u * 18.0 + w * 3.0, v * 3.0, 18, 3, s + 2, 3, 0.5);
        r
    });
    // ridged peaks are the dark fissures
    let fissure = fiss.levels(0.62, 0.92);
    let fibre = Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 20.0, v * 4.0, 20, 4, s + 3, 3, 0.5));
    let big = fbm(n, 5, s + 4, 4);
    let height = Field::new(n, 0.7).sub(&fissure.mulk(0.5)).add(&fibre.mulk(0.1)).add(&big.mulk(0.1));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let base = ramp(fibre.d[i] * 0.6 + big.d[i] * 0.4, &[(0.0, c(78, 62, 48)), (0.5, c(112, 92, 72)), (1.0, c(142, 122, 98))]);
        scalec(base, 1.0 - 0.7 * fissure.d[i])
    });
    p.rough = Field::new(n, 0.92).sub(&fibre.mulk(0.08));
    p.height = height.clamp01();
    p.normal_strength = 4.5;
    p.cavity_gain = 3.0;
    p
}

fn dry_foliage(n: usize, s: u32) -> Pbr {
    let fibre = Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 4.0, v * 90.0, 4, 90, s + 1, 3, 0.55));
    let big = fbm(n, 5, s + 2, 4);
    // central rib and diagonal side veins (periodic: integer wave numbers)
    let rib = Field::from_fn(n, |u, _| 1.0 - sstep(0.0, 0.025, (u - 0.5).abs()).min(1.0));
    let veins = Field::from_fn(n, |u, v| {
        let d = (u - 0.5).abs();
        let f = fract(10.0 * v - d * 2.2);
        (1.0 - sstep(0.0, 0.06, f.min(1.0 - f))) * sstep(0.02, 0.06, d)
    });
    let height = Field::new(n, 0.5).add(&fibre.mulk(0.12)).add(&rib.mulk(0.3)).add(&veins.mulk(0.12));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let base = ramp(big.d[i], &[(0.0, c(132, 112, 62)), (0.5, c(164, 142, 84)), (1.0, c(188, 166, 104))]);
        let col = scalec(base, 0.85 + 0.25 * fibre.d[i]);
        mixc(col, c(205, 188, 130), (rib.d[i] * 0.6).max(veins.d[i] * 0.35))
    });
    p.rough = Field::new(n, 0.82).sub(&fibre.mulk(0.1));
    p.height = height.clamp01();
    p.normal_strength = 2.5;
    p
}

// ------------------------------------------------------------------------------------------------
// machines + weapons
// ------------------------------------------------------------------------------------------------

fn panel_set(n: usize, s: u32, cols: i32, rows: i32, seam_w: f32) -> (Field, Field, Field) {
    let (seam, pid) = panels(n, cols, rows, seam_w, s);
    // inner bevel line a bit inside the panel for a "ceramic tile" look
    let inner = Field::from_fn(n, |u, v| {
        let (fu, fv) = ((u * cols as f32).fract(), (v * rows as f32).fract());
        let d = fu.min(1.0 - fu).min(fv.min(1.0 - fv));
        sstep(0.06, 0.075, d) * (1.0 - sstep(0.075, 0.09, d))
    });
    (seam, pid, inner)
}

fn drone_shell(n: usize, s: u32) -> Pbr {
    let (seam, pid, inner) = panel_set(n, s + 1, 3, 3, 0.008);
    let fine = fbm(n, 60, s + 2, 2);
    let mott = fbm(n, 4, s + 3, 4);
    let scuff = scratches(n, s + 4, 90, 60.0, 0.5, 6.28);
    let grime = fbm(n, 8, s + 5, 4).levels(0.55, 0.85);
    let height = Field::new(n, 0.6).sub(&seam.mulk(0.3)).sub(&inner.mulk(0.06)).add(&fine.mulk(0.01));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let base = scalec(mixc(c(226, 228, 230), c(206, 210, 216), pid.d[i]), 0.96 + 0.06 * mott.d[i]);
        let mut col = mixc(base, c(150, 146, 140), grime.d[i] * 0.35);
        col = mixc(col, c(170, 176, 184), scuff.d[i] * 0.4);
        col = mixc(col, c(44, 46, 54), seam.d[i]);
        mixc(col, c(110, 130, 160), inner.d[i] * 0.4)
    });
    p.rough = Field::new(n, 0.26).add(&fine.mulk(0.08)).add(&grime.mulk(0.25)).add(&scuff.mulk(0.2)).clamp01();
    p.height = height.clamp01();
    p.normal_strength = 2.0;
    p
}

fn walker_shell(n: usize, s: u32) -> Pbr {
    let (seam, pid, _inner) = panel_set(n, s + 1, 2, 3, 0.01);
    let fine = fbm(n, 60, s + 2, 3);
    let mott = fbm(n, 5, s + 3, 4);
    let scr = scratches(n, s + 4, 260, 120.0, 0.9, 6.28);
    let bolts = dots(n, &dot_grid(8, 12, 0.5, 0.5).into_iter().filter(|(u, v)| {
        let (fu, fv) = ((u * 2.0).fract(), (v * 3.0).fract());
        (fu < 0.1 || fu > 0.9) && (fv < 0.1 || fv > 0.9) || ((fu - 0.5).abs() > 0.0 && false)
    }).collect::<Vec<_>>(), px(n, 8.0));
    let bump = Field::new(n, 0.6).sub(&seam.mulk(0.25)).add(&bolts.mulk(0.25)).add(&fine.mulk(0.02));
    let edges = bump.convexity((3 * n / 256).max(1)).mulk(6.0);
    let wear = fbm(n, 14, s + 5, 4).add(&edges.mulk(0.8)).add(&scr.mulk(0.3));
    let bare = wear.levels(0.76, 0.86);
    let oil = drips(n, s + 6, 50, 0.4, 2.5).mul(&mott.levels(0.35, 0.65));
    // hazard accent: diagonal stripes in one panel band along the bottom edge
    let hz = Field::from_fn(n, |u, v| {
        let band = (v > 0.905 && v < 0.985) as i32 as f32;
        band * (fract(24.0 * (u + v)) > 0.5) as i32 as f32
    });
    let hz_band = Field::from_fn(n, |_, v| (v > 0.905 && v < 0.985) as i32 as f32);
    let hz_wear = wear.levels(0.55, 0.8);
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let mut col = scalec(mixc(c(58, 61, 68), c(70, 72, 78), pid.d[i]), 0.9 + 0.2 * mott.d[i]);
        col = scalec(col, 1.0 - 0.5 * seam.d[i] - 0.3 * oil.d[i]);
        col = mixc(col, c(158, 160, 166), bare.d[i]);
        let hzc = mixc(c(26, 26, 28), c(196, 158, 44), hz.d[i]);
        let hzc = mixc(hzc, c(80, 70, 56), hz_wear.d[i] * 0.6);
        mixc(col, hzc, hz_band.d[i] * 0.95)
    });
    p.metal = Field::new(n, 0.85).zip(&hz_band, |m, h| m * (1.0 - h * 0.8)).zip(&bare, |m, b| (m + b * 0.15).min(1.0));
    p.rough = Field::new(n, 0.5).add(&fine.mulk(0.12)).add(&oil.mulk(0.2)).sub(&bare.mulk(0.2)).clamp01();
    p.height = bump.sub(&bare.mulk(0.02)).clamp01();
    p.normal_strength = 3.0;
    p
}

fn weapon_polymer(n: usize, s: u32) -> Pbr {
    let (f1, _e, id) = cells(n, (n as i32 / 8).clamp(24, 128), (n as i32 / 8).clamp(24, 128), s + 1);
    let stip = f1.map(|d| (1.0 - d / 0.6).clamp(0.0, 1.0).sqrt()).mul(&id.map(|i| 0.6 + 0.4 * i));
    let mott = fbm(n, 5, s + 2, 4);
    let wear = fbm(n, 12, s + 3, 4).levels(0.7, 0.85);
    let mut p = Pbr::new(n);
    paint(&mut p, |i| scalec(mixc(c(38, 40, 42), c(70, 70, 68), wear.d[i] * 0.5), 0.9 + 0.2 * mott.d[i] + 0.12 * stip.d[i]));
    p.rough = Field::new(n, 0.6).add(&stip.mulk(0.12)).sub(&wear.mulk(0.15));
    p.height = stip.mulk(0.35).addk(0.4);
    p.normal_strength = 3.0;
    p
}

fn weapon_metal(n: usize, s: u32) -> Pbr {
    let mach = Field::from_fn(n, |u, v| 0.5 + 0.5 * pfbm2xy(u * 2.0, v * 200.0, 2, 200, s + 1, 2, 0.6));
    let fine = fbm(n, 80, s + 2, 3);
    let big = fbm(n, 4, s + 3, 4);
    let scr = scratches(n, s + 4, 240, 140.0, 0.3, 6.28);
    let edge_like = fbm(n, 14, s + 5, 4).add(&scr.mulk(0.35));
    let wear = edge_like.levels(0.76, 0.88);
    let height = Field::new(n, 0.5).add(&mach.mulk(0.05)).add(&fine.mulk(0.04)).sub(&scr.mulk(0.05));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| mixc(scalec(c(44, 46, 50), 0.88 + 0.25 * big.d[i] + 0.1 * mach.d[i]), c(168, 168, 172), wear.d[i] * 0.9));
    p.metal = Field::new(n, 1.0).sub(&fine.mulk(0.05));
    p.rough = Field::new(n, 0.5).add(&mach.mulk(0.12)).sub(&wear.mulk(0.2)).add(&big.mulk(0.1));
    p.height = height.clamp01();
    p.normal_strength = 2.0;
    p.cavity_gain = 1.5;
    p
}

fn dark_glass(n: usize, s: u32) -> Pbr {
    let smudge = fbm(n, 5, s + 1, 5);
    let fine = fbm(n, 30, s + 2, 3);
    let scr = scratches(n, s + 3, 40, 150.0, 0.7, 6.28);
    let mut p = Pbr::new(n);
    paint(&mut p, |i| scalec(c(14, 19, 24), 0.9 + 0.5 * smudge.d[i] * 0.4 + 0.5 * scr.d[i]));
    p.rough = Field::new(n, 0.05).add(&smudge.levels(0.5, 0.9).mulk(0.2)).add(&scr.mulk(0.15)).clamp01();
    p.height = Field::new(n, 0.5).add(&fine.mulk(0.01)).sub(&scr.mulk(0.01));
    p.normal_strength = 0.6;
    p
}

fn emissive_panel(n: usize, s: u32) -> Pbr {
    let cells_n = 8;
    let cell = Field::from_fn(n, |u, v| {
        let (fu, fv) = (fract(u * cells_n as f32), fract(v * cells_n as f32));
        let d = (fu - 0.5).abs().max((fv - 0.5).abs());
        1.0 - sstep(0.4, 0.43, d)
    });
    let var = Field::from_fn(n, |u, v| 0.82 + 0.18 * hash2f((u * cells_n as f32) as i32, (v * cells_n as f32) as i32, s + 1));
    let fine = fbm(n, 40, s + 2, 3);
    let height = Field::new(n, 0.7).sub(&cell.mulk(0.18)).add(&fine.mulk(0.01));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let lit = scalec(c(244, 240, 228), var.d[i] * (0.96 + 0.08 * fine.d[i]));
        mixc(c(30, 31, 35), lit, cell.d[i])
    });
    p.rough = Field::new(n, 0.5).sub(&cell.mulk(0.25));
    p.metal = cell.invert().mulk(0.6);
    p.height = height.clamp01();
    p.normal_strength = 2.0;
    p
}

fn plasma(n: usize, s: u32) -> Pbr {
    let q = Field::from_fn(n, |u, v| {
        let wx = pnoise2(u * 3.0, v * 3.0, 3, s + 1) * 0.35;
        let wy = pnoise2(u * 3.0 + 2.0, v * 3.0 + 7.0, 3, s + 2) * 0.35;
        let a = pfbm2((u + wx) * 4.0, (v + wy) * 4.0, 4, s + 3, 4, 0.55);
        0.5 + 0.5 * a * 1.3
    });
    let ridge = Field::from_fn(n, |u, v| {
        let wx = pnoise2(u * 3.0, v * 3.0, 3, s + 1) * 0.3;
        pridged2((u + wx) * 5.0, v * 5.0, 5, s + 4, 4, 0.5)
    });
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let t = (q.d[i] * 0.55 + ridge.d[i] * 0.6).clamp(0.0, 1.0);
        ramp(t, &[(0.0, c(10, 60, 170)), (0.35, c(30, 140, 240)), (0.65, c(110, 225, 255)), (0.9, c(235, 252, 255)), (1.0, c(255, 255, 255))])
    });
    p.rough = Field::new(n, 0.4);
    p.height = q.clone();
    p.normal_strength = 0.5;
    p.cavity_gain = 0.0;
    p
}

fn target_paint(n: usize, s: u32) -> Pbr {
    let fine = fbm(n, 50, s + 1, 3);
    let big = fbm(n, 4, s + 2, 4);
    let ring = Field::from_fn(n, |u, v| {
        let r = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
        // rings: 0 white, 1 red band, 2 orange bullseye
        if r < 0.06 { 2.0 } else if r < 0.12 { 0.0 } else if r < 0.18 { 1.0 } else if r < 0.24 { 0.0 } else if r < 0.30 { 1.0 } else if r < 0.36 { 0.0 } else if r < 0.42 { 1.0 } else { 0.0 }
    });
    let ring_soft = ring.blur(1);
    let wear_n = fbm(n, 16, s + 3, 5);
    let hits = scratches(n, s + 4, 120, 40.0, 0.0, 6.28);
    let chip = wear_n.add(&hits.mulk(0.2)).levels(0.7, 0.78);
    let height = Field::new(n, 0.6).add(&fine.mulk(0.03)).sub(&chip.mulk(0.05));
    let mut p = Pbr::new(n);
    paint(&mut p, |i| {
        let r = ring_soft.d[i];
        let band = if r > 1.5 { c(190, 96, 42) } else { mixc(c(214, 211, 202), c(158, 52, 44), r.min(1.0)) };
        let mut col = scalec(band, 0.9 + 0.12 * big.d[i] + 0.06 * fine.d[i]);
        col = mixc(col, c(96, 98, 102), chip.d[i]);
        col = mixc(col, c(110, 96, 80), (big.d[i] - 0.55).max(0.0) * 0.8);
        col
    });
    p.metal = chip.clone();
    p.rough = Field::new(n, 0.55).add(&fine.mulk(0.1)).add(&chip.mulk(0.1));
    p.height = height.clamp01();
    p.normal_strength = 2.0;
    p
}
