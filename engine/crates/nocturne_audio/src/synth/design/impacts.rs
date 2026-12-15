//! Surface-dependent sounds: impacts, prop collisions, footsteps, landings; plus jump, slide, crate break.

use super::*;
use crate::synth::osc::Wave;
use crate::synth::physical::{add_noise_grain, METAL_RATIOS, PLATE_RATIOS, WOOD_RATIOS};
use nocturne_core::SurfaceKind as S;

/// Bullet/object hit on a surface. `heavy` makes it a prop collision (lower, longer, more body).
pub fn impact(c: &Ctx, s: S, heavy: bool) -> Vec<f32> {
    let sr = c.sr;
    let h = if heavy { 0.62 } else { 1.0 }; // frequency scale
    let l: f32 = if heavy { 1.6 } else { 1.0 }; // length scale
    let n = c.n(match s {
        S::Metal => 0.9 * l.min(1.3),
        S::Machine => 0.55 * l,
        S::Energy => 0.55,
        _ => 0.38 * l,
    });
    let mut out = silence(n);
    let mut click = noise_burst(c, c.n(0.006), 0.0001, 0.0012);
    match s {
        S::Sand => {
            let th = thump(c, c.n(0.2), c.j(115.0, 0.1) * h, 60.0 * h, 0.03, c.j(0.06, 0.2) * l);
            mix(&mut out, &th, 0, 0.9);
            let mut puff = noise_burst(c, c.n(0.3), 0.006, c.j(0.07, 0.2) * l);
            lp(&mut puff, sr, 1100.0, 0.7);
            peak_normalize(&mut puff);
            mix(&mut out, &puff, 0, 0.9);
            let sp = crackle(c, c.n(0.25), 14, 0.05, 1500.0, 4500.0, 0.08, (0.5, 2.5));
            mix(&mut out, &sp, c.n(0.01), 0.25);
        }
        S::Rock => {
            hp(&mut click, sr, 2500.0, 0.7);
            mix(&mut out, &click, 0, 0.8);
            let body = modal_hit(c, c.n(0.3), c.j(780.0, 0.15) * h, &PLATE_RATIOS, 0.12 * l, 1.2, 0.7);
            mix(&mut out, &body, 0, 0.9);
            let th = thump(c, c.n(0.15), c.j(210.0, 0.1) * h, 90.0 * h, 0.02, 0.04 * l);
            mix(&mut out, &th, 0, 0.25);
            let deb = crackle(c, c.n(0.3), 7, 0.08, 1800.0, 6000.0, 0.1, (0.6, 2.5));
            mix(&mut out, &deb, c.n(0.015), 0.35);
        }
        S::Concrete => {
            hp(&mut click, sr, 1800.0, 0.7);
            mix(&mut out, &click, 0, 0.6);
            let th = thump(c, c.n(0.2), c.j(165.0, 0.1) * h, 70.0 * h, 0.03, 0.05 * l);
            mix(&mut out, &th, 0, 0.9);
            let mut gr = noise_burst(c, c.n(0.2), 0.001, 0.03 * l);
            bp(&mut gr, sr, c.j(1400.0, 0.15), 0.9);
            peak_normalize(&mut gr);
            mix(&mut out, &gr, 0, 0.7);
            let body = modal_hit(c, c.n(0.2), c.j(430.0, 0.15) * h, &WOOD_RATIOS, 0.09 * l, 1.5, 0.6);
            mix(&mut out, &body, 0, 0.3);
            let deb = crackle(c, c.n(0.3), 6, 0.06, 1200.0, 4000.0, 0.08, (0.8, 3.0));
            mix(&mut out, &deb, c.n(0.01), 0.25);
        }
        S::Metal => {
            hp(&mut click, sr, 3000.0, 0.7);
            mix(&mut out, &click, 0, 0.7);
            let base = c.j(1050.0, 0.2) * h;
            let ring = modal_hit(c, n, base, &METAL_RATIOS, 0.85 * l.min(1.4), 0.7, 0.78);
            mix(&mut out, &ring, 0, 0.9);
            let low = modal_hit(c, n, base * 0.42, &METAL_RATIOS[..3], 0.5 * l.min(1.4), 0.8, 0.6);
            mix(&mut out, &low, 0, 0.4);
            let mut cl = noise_burst(c, c.n(0.04), 0.0002, 0.008);
            bp(&mut cl, sr, 3200.0, 0.9);
            peak_normalize(&mut cl);
            mix(&mut out, &cl, 0, 0.55);
        }
        S::Wood => {
            hp(&mut click, sr, 1500.0, 0.7);
            mix(&mut out, &click, 0, 0.4);
            let body = modal_hit(c, c.n(0.4), c.j(330.0, 0.15) * h, &WOOD_RATIOS, 0.14 * l, 0.6, 0.78);
            mix(&mut out, &body, 0, 1.0);
            let th = thump(c, c.n(0.12), c.j(190.0, 0.1) * h, 100.0 * h, 0.015, 0.03 * l);
            mix(&mut out, &th, 0, 0.22);
            let mut kn = noise_burst(c, c.n(0.05), 0.0004, 0.01);
            bp(&mut kn, sr, 1100.0, 1.4);
            peak_normalize(&mut kn);
            mix(&mut out, &kn, 0, 0.4);
        }
        S::Rubber => {
            let th = thump(c, c.n(0.25), c.j(100.0, 0.1) * h, 52.0 * h, 0.05, 0.07 * l);
            mix(&mut out, &th, 0, 1.0);
            let mut nz = noise_burst(c, c.n(0.1), 0.003, 0.03);
            lp(&mut nz, sr, 500.0, 0.7);
            peak_normalize(&mut nz);
            mix(&mut out, &nz, 0, 0.5);
        }
        S::Machine => {
            hp(&mut click, sr, 2200.0, 0.7);
            mix(&mut out, &click, 0, 0.6);
            let ring = modal_hit(c, c.n(0.5), c.j(540.0, 0.15) * h, &METAL_RATIOS[..6], 0.3 * l, 1.0, 0.7);
            mix(&mut out, &ring, 0, 0.8);
            // electrical buzz: three short square bursts
            for k in 0..3 {
                let len = c.n(0.03);
                let mut b = sweep(c, len, 140.0 * (1.0 + 0.2 * k as f32), 140.0, 1.0, Wave::Square);
                lp(&mut b, sr, 2500.0, 0.7);
                shape(&mut b, sr, 0.001, 0.015);
                mix(&mut out, &b, c.n(0.02 + 0.045 * k as f32), 0.25);
            }
            let sp = crackle(c, c.n(0.4), 10, 0.06, 2500.0, 7000.0, 0.1, (0.3, 1.5));
            mix(&mut out, &sp, 0, 0.4);
            let th = thump(c, c.n(0.15), 150.0 * h, 70.0 * h, 0.02, 0.04);
            mix(&mut out, &th, 0, 0.5);
        }
        S::Energy => {
            let mut nz = noise_burst(c, c.n(0.4), 0.0005, 0.1 * l.min(1.3));
            hp(&mut nz, sr, 3500.0, 0.7);
            // 60 Hz-ish crackle modulation
            let mf = c.rg(55.0, 95.0);
            for (i, x) in nz.iter_mut().enumerate() {
                let t = i as f32 / sr;
                *x *= 0.5 + 0.5 * (TAU * mf * t).sin().signum() * (0.6 + 0.4 * (TAU * 7.0 * t).sin());
            }
            peak_normalize(&mut nz);
            mix(&mut out, &nz, 0, 0.8);
            let mut fm = fm_sweep(c, c.n(0.4), c.j(2200.0, 0.15) * h, 600.0, 0.08, 3.3, 5.0, 0.07);
            shape(&mut fm, sr, 0.0005, 0.09);
            mix(&mut out, &fm, 0, 0.6);
            let th = thump(c, c.n(0.1), 300.0 * h, 120.0, 0.02, 0.03);
            mix(&mut out, &th, 0, 0.4);
            let sp = crackle(c, c.n(0.45), 10, 0.1, 3000.0, 9000.0, 0.15, (0.2, 1.0));
            mix(&mut out, &sp, 0, 0.35);
        }
    }
    out.truncate(n);
    out
}

/// Footstep: heel + toe. `land` makes a heavier landing version.
pub fn footstep(c: &Ctx, s: S, land: bool) -> Vec<f32> {
    let sr = c.sr;
    let w: f32 = if land { 1.8 } else { 1.0 }; // weight
    let low = if land { 0.8 } else { 1.0 };
    let n = c.n(if land { 0.5 } else { 0.32 });
    let mut out = silence(n);
    let toe_at = c.n(c.rg(0.085, 0.115));
    match s {
        S::Sand => {
            // two soft filtered noise grains (heel, toe) + a few fine crunch grains
            for (k, (at, f, tau, g)) in [(0.0f32, 380.0f32, 0.05f32, 1.0f32), (toe_at as f32 / sr, 480.0, 0.035, 0.6)].into_iter().enumerate() {
                let mut gr = noise_burst(c, c.n(0.2), 0.012, c.j(tau, 0.2) * w.sqrt());
                lp(&mut gr, sr, c.j(f, 0.15) * low, 0.7);
                bp(&mut gr, sr, c.j(f * 0.9, 0.1), 0.35);
                peak_normalize(&mut gr);
                mix(&mut out, &gr, c.n(at), g);
                let cr = crackle(c, c.n(0.12), 6, 0.04, 1200.0, 3000.0, 0.06, (1.0, 4.0));
                mix(&mut out, &cr, c.n(at), 0.07 * (1.0 - 0.4 * k as f32));
            }
            let th = thump(c, c.n(0.12), c.j(85.0 * low, 0.07), 55.0, 0.02, 0.04 * w);
            mix(&mut out, &th, 0, 0.3);
        }
        S::Rock => {
            let cr = crackle(c, c.n(0.2), 18, 0.03, 1500.0, 5000.0, 0.05, (0.8, 3.5));
            mix(&mut out, &cr, 0, 1.7);
            let cr2 = crackle(c, c.n(0.15), 9, 0.03, 1500.0, 5000.0, 0.05, (0.8, 3.5));
            mix(&mut out, &cr2, toe_at, 1.1);
            let th = thump(c, c.n(0.12), 130.0 * low, 70.0, 0.02, 0.04 * w);
            mix(&mut out, &th, 0, 0.35);
        }
        S::Concrete => {
            let th = thump(c, c.n(0.15), c.j(135.0 * low, 0.07), 75.0, 0.025, 0.05 * w);
            mix(&mut out, &th, 0, 0.9);
            let mut tap = noise_burst(c, c.n(0.04), 0.0004, 0.008);
            bp(&mut tap, sr, c.j(2100.0, 0.15), 0.9);
            peak_normalize(&mut tap);
            mix(&mut out, &tap, 0, 0.55);
            mix(&mut out, &tap, toe_at, 0.35);
            let th2 = thump(c, c.n(0.08), c.j(160.0 * low, 0.07), 90.0, 0.015, 0.025);
            mix(&mut out, &th2, toe_at, 0.4);
        }
        S::Metal => {
            // dull thud + short inharmonic ring
            let th = thump(c, c.n(0.15), c.j(125.0 * low, 0.07), 70.0, 0.025, 0.04 * w);
            mix(&mut out, &th, 0, 0.35);
            let ring = modal_hit(c, c.n(0.3), c.j(640.0, 0.2) * low, &METAL_RATIOS[..6], 0.25 * w.sqrt(), 1.0, 0.8);
            mix(&mut out, &ring, 0, 1.7);
            let mut tap = noise_burst(c, c.n(0.03), 0.0003, 0.006);
            bp(&mut tap, sr, 2600.0, 1.0);
            peak_normalize(&mut tap);
            mix(&mut out, &tap, 0, 1.2);
            let th2 = thump(c, c.n(0.08), c.j(150.0, 0.07), 90.0, 0.015, 0.03);
            mix(&mut out, &th2, toe_at, 0.4);
            let ring2 = modal_hit(c, c.n(0.2), 560.0, &METAL_RATIOS[..4], 0.15, 1.0, 0.6);
            mix(&mut out, &ring2, toe_at, 0.2);
        }
        S::Wood => {
            let body = modal_hit(c, c.n(0.25), c.j(250.0, 0.15) * low, &WOOD_RATIOS, 0.13 * w.sqrt(), 0.7, 0.75);
            mix(&mut out, &body, 0, 1.0);
            let th = thump(c, c.n(0.1), c.j(140.0 * low, 0.07), 80.0, 0.015, 0.035);
            mix(&mut out, &th, 0, 0.5);
            let body2 = modal_hit(c, c.n(0.18), c.j(290.0, 0.15), &WOOD_RATIOS, 0.1, 0.8, 0.7);
            mix(&mut out, &body2, toe_at, 0.5);
        }
        S::Rubber => {
            let th = thump(c, c.n(0.15), c.j(105.0 * low, 0.07), 60.0, 0.03, 0.045 * w);
            mix(&mut out, &th, 0, 0.9);
            let mut nz = noise_burst(c, c.n(0.08), 0.004, 0.02);
            lp(&mut nz, sr, 600.0, 0.7);
            peak_normalize(&mut nz);
            mix(&mut out, &nz, toe_at, 0.4);
            let th2 = thump(c, c.n(0.1), c.j(115.0, 0.07), 70.0, 0.02, 0.03);
            mix(&mut out, &th2, toe_at, 0.35);
        }
        S::Machine => {
            let th = thump(c, c.n(0.15), c.j(120.0 * low, 0.07), 65.0, 0.02, 0.05 * w);
            mix(&mut out, &th, 0, 0.9);
            let ring = modal_hit(c, c.n(0.2), c.j(330.0, 0.15), &METAL_RATIOS[..4], 0.12, 1.0, 0.6);
            mix(&mut out, &ring, 0, 0.35);
            let mut cl = noise_burst(c, c.n(0.015), 0.0002, 0.003);
            bp(&mut cl, sr, 3800.0, 1.5);
            peak_normalize(&mut cl);
            mix(&mut out, &cl, toe_at, 0.4); // servo click
            let tick = thump(c, c.n(0.06), c.j(900.0, 0.07), 700.0, 0.02, 0.01);
            mix(&mut out, &tick, toe_at, 0.15);
        }
        S::Energy => {
            let mut nz = noise_burst(c, c.n(0.25), 0.003, 0.06 * w.sqrt());
            hp(&mut nz, sr, 2500.0, 0.7);
            for (i, x) in nz.iter_mut().enumerate() {
                *x *= 0.6 + 0.4 * (TAU * 70.0 * i as f32 / sr).sin();
            }
            peak_normalize(&mut nz);
            mix(&mut out, &nz, 0, 0.6);
            let z = fm_sweep(c, c.n(0.15), 900.0, 300.0, 0.05, 2.0, 3.0, 0.05);
            let mut z = z;
            shape(&mut z, sr, 0.002, 0.05);
            mix(&mut out, &z, 0, 0.4);
        }
    }
    if land {
        // heavy: gear rustle and a low body thump
        let mut rus = noise_burst(c, c.n(0.25), 0.02, 0.09);
        bp(&mut rus, sr, 1500.0, 0.6);
        peak_normalize(&mut rus);
        mix(&mut out, &rus, c.n(0.01), 0.22);
        let th = thump(c, c.n(0.3), c.j(85.0, 0.07), 40.0, 0.05, 0.1);
        mix(&mut out, &th, 0, 0.55);
    }
    out.truncate(n);
    out
}

/// Jump: gear rustle swell + small effort thump.
pub fn jump(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.32);
    let mut out = silence(n);
    let mut r = noise_burst(c, n, 0.045, 0.09);
    svf_sweep(&mut r, sr, 500.0, 1700.0, -1.0, 0.7, Mode::Band);
    bp(&mut r, sr, c.j(1100.0, 0.2), 0.6);
    peak_normalize(&mut r);
    mix(&mut out, &r, 0, 0.7);
    let th = thump(c, c.n(0.15), 120.0, 60.0, 0.03, 0.05);
    mix(&mut out, &th, 0, 0.4);
    let mut buckle = noise_burst(c, c.n(0.02), 0.0003, 0.004);
    bp(&mut buckle, sr, 3000.0, 1.5);
    peak_normalize(&mut buckle);
    mix(&mut out, &buckle, c.n(0.04), 0.2);
    out
}

/// Slide: gritty friction (granular, amplitude-modulated) fading in and out.
pub fn slide(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.9);
    let mut out = silence(n);
    let mut g = noise_burst(c, n, 0.001, 100.0);
    bp(&mut g, sr, 1500.0, 0.5);
    let lfo = PeriodicLfo::new(c, 1.0, &[3, 7, 13, 29]);
    for (i, x) in g.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let rough = 0.65 + 0.35 * (TAU * 55.0 * t).sin().abs();
        let swell = (t / 0.07).min(1.0) * (1.0 - ((t - 0.5) / 0.4).clamp(0.0, 1.0));
        *x *= rough * (0.7 + 0.3 * lfo.at(t)) * swell;
    }
    peak_normalize(&mut g);
    mix(&mut out, &g, 0, 0.8);
    let mut rumble = brown_noise(c, n);
    lp(&mut rumble, sr, 220.0, 0.7);
    shape(&mut rumble, sr, 0.05, 0.5);
    peak_normalize(&mut rumble);
    mix(&mut out, &rumble, 0, 0.4);
    let mut grains = silence(n);
    for _ in 0..40 {
        let at = c.n(c.rg(0.0, 0.7));
        let seed = c.next_u64();
        add_noise_grain(&mut grains, sr, at, c.n(0.003), c.rg(0.2, 0.6), 3000.0, 7000.0, seed);
    }
    mix(&mut out, &grains, 0, 0.3);
    out
}

/// Crate break: splintering cracks, thump, plank clatter.
pub fn crate_break(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.85);
    let mut out = silence(n);
    let th = thump(c, c.n(0.3), 150.0, 60.0, 0.03, 0.08);
    mix(&mut out, &th, 0, 0.9);
    let mut crack = noise_burst(c, c.n(0.15), 0.0003, 0.02);
    svf_sweep(&mut crack, sr, 4500.0, 900.0, 0.04, 1.2, Mode::Band);
    peak_normalize(&mut crack);
    mix(&mut out, &crack, 0, 1.0);
    for k in 0..6 {
        let at = c.n(c.rg(0.02, 0.28));
        let mut sp = noise_burst(c, c.n(0.04), 0.0003, c.rg(0.004, 0.012));
        bp(&mut sp, sr, c.rg(700.0, 3200.0), 1.8);
        peak_normalize(&mut sp);
        mix(&mut out, &sp, at, c.rg(0.3, 0.7));
        let _ = k;
    }
    for k in 0..5 {
        let at = c.n(0.12 + 0.09 * k as f32 + c.rg(0.0, 0.05));
        let kn = modal_hit(c, c.n(0.25), c.rg(220.0, 520.0), &WOOD_RATIOS, c.rg(0.08, 0.16), 0.7, 0.75);
        mix(&mut out, &kn, at, c.rg(0.2, 0.6) * (1.0 - 0.12 * k as f32));
    }
    let mut dust = noise_burst(c, c.n(0.5), 0.02, 0.15);
    lp(&mut dust, sr, 1400.0, 0.7);
    peak_normalize(&mut dust);
    mix(&mut out, &dust, 0, 0.35);
    saturate(&mut out, 1.2);
    out
}
