//! UI, pickups, player feedback and shield sounds.

use super::*;
use crate::synth::osc::{Osc, Wave};
use crate::synth::physical::PLATE_RATIOS;

fn bell(c: &Ctx, f: f32, len: f32, tau: f32) -> Vec<f32> {
    let n = c.n(len);
    let mut v = fm_sweep(c, n, f, f, 1.0, 3.5, 2.2, tau * 0.5);
    shape(&mut v, c.sr, 0.0008, tau);
    v
}

pub fn ui_click(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.06);
    let mut out = silence(n);
    let f = c.j(1900.0, 0.05);
    let mut t = sweep(c, n, f * 1.2, f, 0.006, Wave::Sine);
    shape(&mut t, sr, 0.0003, 0.012);
    mix(&mut out, &t, 0, 0.8);
    let mut cl = noise_burst(c, c.n(0.006), 0.0001, 0.0012);
    hp(&mut cl, sr, 3000.0, 0.7);
    mix(&mut out, &cl, 0, 0.4);
    out
}

pub fn ui_open(c: &Ctx) -> Vec<f32> {
    let n = c.n(0.3);
    let mut out = silence(n);
    let f = c.j(520.0, 0.05);
    for (k, m) in [1.0f32, 1.5].into_iter().enumerate() {
        let b = bell(c, f * m, 0.22, 0.06);
        mix(&mut out, &b, c.n(0.06 * k as f32), 0.5);
    }
    let mut w = noise_burst(c, c.n(0.2), 0.05, 0.05);
    bp(&mut w, c.sr, 2500.0, 1.0);
    mix(&mut out, &w, 0, 0.05);
    out
}

pub fn ui_deny(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.32);
    let mut out = silence(n);
    for (k, f) in [c.j(210.0, 0.04), c.j(160.0, 0.04)].into_iter().enumerate() {
        let len = c.n(0.12);
        let mut o = Osc::new(Wave::Square, sr);
        let mut t: Vec<f32> = (0..len).map(|_| o.tick(f)).collect();
        lp(&mut t, sr, 900.0, 1.2);
        shape(&mut t, sr, 0.003, 0.07);
        mix(&mut out, &t, c.n(0.13 * k as f32), 0.6);
    }
    out
}

pub fn spawn(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(1.0);
    let mut out = silence(n);
    let n_r = c.n(0.65);
    let mut ph = 0.0f32;
    let mut rise: Vec<f32> = (0..n_r)
        .map(|i| {
            let t = i as f32 / n_r as f32;
            ph += (300.0 * (1800.0f32 / 300.0).powf(t * t)) / sr;
            ph -= ph.floor();
            ((ph * TAU).sin() + 0.4 * (ph * 2.0 * TAU).sin()) * t
        })
        .collect();
    fade_edges(&mut rise, sr, 0.0, 0.05);
    mix(&mut out, &rise, 0, 0.45);
    let sw = thump(c, c.n(0.7), 110.0, 110.0, 1.0, 0.25);
    let mut sw = sw;
    shape(&mut sw, sr, 0.25, 0.25);
    mix(&mut out, &sw, 0, 0.5);
    // sparkle: sparse high grains, denser toward the end
    for _ in 0..45 {
        let t = c.rg(0.0, 0.65).powf(0.6) * 0.65f32.powf(0.4);
        let at = c.n(t);
        let b = bell(c, c.rg(2400.0, 6500.0), 0.12, 0.03);
        mix(&mut out, &b, at, c.rg(0.05, 0.18) * (0.4 + t));
    }
    // arrival pop
    let at = c.n(0.66);
    let p = thump(c, c.n(0.2), 260.0, 70.0, 0.03, 0.07);
    mix(&mut out, &p, at, 0.7);
    let b = bell(c, 1320.0, 0.3, 0.1);
    mix(&mut out, &b, at, 0.35);
    out
}

pub fn pickup(c: &Ctx) -> Vec<f32> {
    let n = c.n(0.55);
    let mut out = silence(n);
    let base = c.j(660.0, 0.04);
    for (k, m) in [1.0f32, 1.25, 1.5, 2.0].into_iter().enumerate() {
        let b = bell(c, base * m, 0.4, 0.12);
        mix(&mut out, &b, c.n(0.065 * k as f32), 0.55 - 0.06 * k as f32);
    }
    out
}

pub fn hurt(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.5);
    let mut out = silence(n);
    let th = thump(c, c.n(0.3), c.j(110.0, 0.08), 45.0, 0.04, 0.1);
    mix(&mut out, &th, 0, 1.0);
    let mut nb = noise_burst(c, c.n(0.2), 0.001, 0.04);
    bp(&mut nb, sr, 900.0, 0.7);
    peak_normalize(&mut nb);
    mix(&mut out, &nb, 0, 0.8);
    let mut z = sweep(c, c.n(0.35), 520.0, 190.0, 0.1, Wave::Saw);
    lp(&mut z, sr, 1500.0, 0.8);
    shape(&mut z, sr, 0.003, 0.12);
    mix(&mut out, &z, 0, 0.4);
    // ringing ears: faint high sine
    let mut r = sweep(c, c.n(0.45), 3100.0, 3100.0, 1.0, Wave::Sine);
    shape(&mut r, sr, 0.05, 0.15);
    mix(&mut out, &r, 0, 0.05);
    saturate(&mut out, 1.8);
    out
}

pub fn shield_break(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(1.0);
    let mut out = silence(n);
    let sh = crackle(c, c.n(0.5), 90, 0.07, 3500.0, 11000.0, 0.15, (0.4, 2.0));
    mix(&mut out, &sh, 0, 1.0);
    let m = modal_hit(c, c.n(0.7), c.j(2300.0, 0.1), &PLATE_RATIOS, 0.45, 0.7, 0.8);
    mix(&mut out, &m, 0, 0.5);
    let mut z = fm_sweep(c, c.n(0.5), 2000.0, 160.0, 0.12, 2.0, 5.0, 0.1);
    shape(&mut z, sr, 0.001, 0.15);
    mix(&mut out, &z, 0, 0.55);
    let th = thump(c, c.n(0.5), 100.0, 38.0, 0.06, 0.2);
    mix(&mut out, &th, 0, 0.9);
    let mut nb = noise_burst(c, c.n(0.3), 0.001, 0.06);
    hp(&mut nb, sr, 2500.0, 0.7);
    mix(&mut out, &nb, 0, 0.5);
    saturate(&mut out, 1.3);
    out
}

pub fn shield_recharge(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(1.3);
    let mut out = silence(n);
    let n_r = c.n(1.0);
    let mut oscs = [Osc::new(Wave::Saw, sr), Osc::new(Wave::Saw, sr).with_phase(0.3), Osc::new(Wave::Saw, sr).with_phase(0.6)];
    let mut f_filt = Svf::new(sr);
    let rise: Vec<f32> = (0..n_r)
        .map(|i| {
            let t = i as f32 / n_r as f32;
            let f = 180.0 * (900.0f32 / 180.0).powf(t);
            if i % 16 == 0 {
                f_filt.set(300.0 + 5000.0 * t * t, 1.5);
            }
            let s = oscs[0].tick(f) + oscs[1].tick(f * 1.007) + oscs[2].tick(f * 0.994);
            f_filt.tick(s * 0.33).low * (0.2 + 0.8 * t)
        })
        .collect();
    mix(&mut out, &rise, 0, 0.6);
    let mut sh = noise_burst(c, n_r, 0.5, 1.0);
    bp(&mut sh, sr, 5000.0, 2.0);
    mix(&mut out, &sh, 0, 0.05);
    let at = c.n(0.98);
    let b = bell(c, 1760.0, 0.32, 0.12);
    mix(&mut out, &b, at, 0.5);
    let b = bell(c, 2640.0, 0.3, 0.1);
    mix(&mut out, &b, at + c.n(0.04), 0.25);
    fade_edges(&mut out, sr, 0.01, 0.02);
    out
}

pub fn hitmarker(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.09);
    let mut out = silence(n);
    let mut cl = noise_burst(c, c.n(0.01), 0.0001, 0.002);
    bp(&mut cl, sr, 3500.0, 1.0);
    peak_normalize(&mut cl);
    mix(&mut out, &cl, 0, 0.7);
    let f = c.j(1500.0, 0.05);
    let b = bell(c, f, 0.08, 0.02);
    mix(&mut out, &b, 0, 0.6);
    let b = bell(c, f * 2.0, 0.06, 0.012);
    mix(&mut out, &b, c.n(0.012), 0.35);
    out
}

pub fn kill(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.5);
    let mut out = silence(n);
    let h = hitmarker(c);
    mix(&mut out, &h, 0, 0.7);
    let th = thump(c, c.n(0.25), 180.0, 65.0, 0.03, 0.09);
    mix(&mut out, &th, 0, 0.8);
    let f = c.j(880.0, 0.03);
    let b = bell(c, f, 0.35, 0.1);
    mix(&mut out, &b, c.n(0.04), 0.5);
    let b = bell(c, f * 1.5, 0.3, 0.08);
    mix(&mut out, &b, c.n(0.09), 0.35);
    let mut sp = noise_burst(c, c.n(0.25), 0.02, 0.07);
    hp(&mut sp, sr, 5000.0, 0.7);
    mix(&mut out, &sp, c.n(0.04), 0.1);
    out
}
