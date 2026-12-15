//! Drone, walker and turret sounds.

use super::*;
use crate::synth::osc::{Osc, Wave};
use crate::synth::physical::METAL_RATIOS;

/// Hover-drone rotor hum loop: detuned rotor harmonics with slow beating + blade-pass noise.
/// All tonal frequencies are multiples of 1/period so the loop is exactly periodic.
pub fn drone_hum(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let period = 4.0f32;
    let len = c.n(period);
    let base = if c.variant % 2 == 0 { 148.0 } else { 171.0 };
    let q = |f: f32| (f * period).round() / period; // quantise to integer cycles per loop
    let blade = q(38.0 + 6.0 * (c.variant % 2) as f32);
    let phases: Vec<f32> = (0..32).map(|_| c.u()).collect();
    let tonal = steady_period(len, |total| {
        let mut f_main: Vec<(Osc, f32, f32)> = Vec::new();
        for h in 1..=12u32 {
            let amp = 1.0 / (h as f32).powf(0.85);
            // pairs of slightly detuned partials make the slow beating (0.25 .. 0.75 Hz)
            for (k, det) in [0.0f32, 0.5 + 0.25 * (h % 3) as f32].into_iter().enumerate() {
                let f = q(base * h as f32 + det);
                f_main.push((Osc::new(if h == 1 && k == 0 { Wave::Saw } else { Wave::Sine }, sr).with_phase(phases[(h as usize * 2 + k) % 32]), f, amp * if k == 0 { 1.0 } else { 0.7 }));
            }
        }
        let mut lo = Biquad::lowpass(sr, 2600.0, 0.7);
        let mut am_ph = 0.0f32;
        let mut out = Vec::with_capacity(total);
        for _ in 0..total {
            let mut s = 0.0;
            for (o, f, a) in f_main.iter_mut() {
                s += o.tick(*f) * *a;
            }
            am_ph += blade / sr;
            let am = 1.0 - 0.28 + 0.28 * (TAU * am_ph).sin();
            out.push(lo.tick(s * am * 0.18));
        }
        out
    });
    // rotor air noise (non-periodic): crossfade loop, amplitude-modulated at the blade-pass rate
    let xf = c.n(0.5);
    let mut nz = {
        let mut w = c.white();
        (0..len + xf).map(|_| w.tick()).collect::<Vec<f32>>()
    };
    bp(&mut nz, sr, 1500.0, 0.8);
    for (i, x) in nz.iter_mut().enumerate() {
        let t = i as f32 / sr;
        *x *= 0.7 + 0.3 * (TAU * blade * t).sin();
    }
    let nz = xfade_loop(&nz, xf);
    let mut out = tonal;
    mix(&mut out, &nz, 0, 0.16);
    out
}

pub fn drone_alert(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.6);
    let mut out = silence(n);
    let f1 = c.j(880.0, 0.06);
    for (k, f) in [f1, f1 * 1.335, f1 * 1.335].into_iter().enumerate() {
        let len = c.n(if k == 2 { 0.22 } else { 0.13 });
        let at = c.n([0.0, 0.14, 0.3][k]);
        let mut o = Osc::new(Wave::Square, sr);
        let mut tone: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f32 / sr;
                let vib = 1.0 + 0.012 * (TAU * 9.0 * t).sin();
                o.tick_pw(f * vib, 0.3 + 0.2 * (TAU * 4.0 * t).sin())
            })
            .collect();
        lp(&mut tone, sr, 3200.0, 0.9);
        for (i, x) in tone.iter_mut().enumerate() {
            let t = i as f32 / sr;
            *x *= (0.7 + 0.3 * (TAU * 32.0 * t).sin()) * ad(t, 0.003, 0.09);
        }
        mix(&mut out, &tone, at, 0.5);
    }
    let w = fm_sweep(c, c.n(0.5), 400.0, 700.0, 0.2, 2.0, 2.5, 0.2);
    let mut w = w;
    shape(&mut w, sr, 0.02, 0.2);
    mix(&mut out, &w, 0, 0.18);
    saturate(&mut out, 1.3);
    out
}

pub fn drone_shot(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.4);
    let mut out = silence(n);
    let f0 = c.j(2400.0, 0.1);
    let mut z = sweep(c, c.n(0.25), f0, 260.0, 0.055, Wave::Saw);
    lp(&mut z, sr, 6000.0, 0.8);
    shape(&mut z, sr, 0.0005, 0.07);
    mix(&mut out, &z, 0, 0.7);
    let mut f = fm_sweep(c, c.n(0.25), f0 * 0.5, 180.0, 0.06, 1.41, 4.0, 0.05);
    shape(&mut f, sr, 0.0005, 0.06);
    mix(&mut out, &f, 0, 0.6);
    let mut nb = noise_burst(c, c.n(0.05), 0.0002, 0.012);
    bp(&mut nb, sr, 3200.0, 0.9);
    peak_normalize(&mut nb);
    mix(&mut out, &nb, 0, 0.6);
    let th = thump(c, c.n(0.2), 150.0, 60.0, 0.03, 0.06);
    mix(&mut out, &th, 0, 0.6);
    // plasma sizzle tail
    let mut sz = noise_burst(c, c.n(0.35), 0.01, 0.1);
    hp(&mut sz, sr, 4000.0, 0.7);
    for (i, x) in sz.iter_mut().enumerate() {
        *x *= 0.6 + 0.4 * (TAU * 80.0 * i as f32 / sr).sin();
    }
    mix(&mut out, &sz, 0, 0.2);
    saturate(&mut out, 1.3);
    out
}

pub fn drone_death(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(1.5);
    let mut out = silence(n);
    // falling whine with wobble
    let n_w = c.n(0.95);
    let mut ph = 0.0f32;
    let mut whine: Vec<f32> = (0..n_w)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 120.0 + 1900.0 * (-t / 0.35).exp() * (1.0 + 0.08 * (TAU * 11.0 * t).sin());
            ph += f / sr;
            ph -= ph.floor();
            let saw = 2.0 * ph - 1.0;
            ((ph * TAU).sin() * 0.7 + saw * 0.3) * (1.0 - t / 0.95).max(0.0).sqrt()
        })
        .collect();
    lp(&mut whine, sr, 3500.0, 0.8);
    mix(&mut out, &whine, 0, 0.6);
    // sparks: increasing density of tiny grains
    let sp = crackle(c, c.n(1.0), 55, 0.35, 2500.0, 8000.0, 0.8, (0.3, 1.8));
    mix(&mut out, &sp, 0, 0.6);
    // motor sputter
    let mut sput = noise_burst(c, c.n(0.9), 0.01, 0.35);
    bp(&mut sput, sr, 420.0, 1.0);
    for (i, x) in sput.iter_mut().enumerate() {
        let t = i as f32 / sr;
        *x *= (0.5 + 0.5 * (TAU * (30.0 - 18.0 * t) * t).sin()).max(0.0);
    }
    peak_normalize(&mut sput);
    mix(&mut out, &sput, 0, 0.45);
    // crash
    let at = c.n(0.82);
    let mut cr = noise_burst(c, c.n(0.4), 0.0005, 0.07);
    svf_sweep(&mut cr, sr, 6000.0, 700.0, 0.1, 0.8, Mode::Low);
    peak_normalize(&mut cr);
    mix(&mut out, &cr, at, 0.9);
    let th = thump(c, c.n(0.4), 140.0, 45.0, 0.04, 0.12);
    mix(&mut out, &th, at, 1.0);
    let m = modal_hit(c, c.n(0.7), c.j(370.0, 0.12), &METAL_RATIOS, 0.55, 0.9, 0.72);
    mix(&mut out, &m, at, 0.7);
    let deb = crackle(c, c.n(0.6), 20, 0.15, 1500.0, 6000.0, 0.3, (0.5, 3.0));
    mix(&mut out, &deb, at, 0.5);
    saturate(&mut out, 1.2);
    out
}

pub fn walker_step(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.4);
    let mut out = silence(n);
    let th = thump(c, c.n(0.25), c.j(105.0, 0.1), 45.0, 0.03, 0.08);
    mix(&mut out, &th, 0, 1.0);
    let m = modal_hit(c, c.n(0.3), c.j(340.0, 0.15), &METAL_RATIOS[..6], 0.22, 1.0, 0.7);
    mix(&mut out, &m, 0, 0.55);
    let mut cl = noise_burst(c, c.n(0.02), 0.0002, 0.004);
    bp(&mut cl, sr, 2800.0, 1.2);
    peak_normalize(&mut cl);
    mix(&mut out, &cl, 0, 0.5);
    // hydraulic hiss
    let mut hs = noise_burst(c, c.n(0.25), 0.03, 0.07);
    hp(&mut hs, sr, 3500.0, 0.7);
    peak_normalize(&mut hs);
    mix(&mut out, &hs, c.n(0.02), 0.28);
    // servo blip
    let sv = fm_sweep(c, c.n(0.15), 520.0, 760.0, 0.05, 1.5, 2.0, 0.05);
    let mut sv = sv;
    shape(&mut sv, sr, 0.01, 0.05);
    mix(&mut out, &sv, c.n(0.01), 0.15);
    out
}

/// Whining FM glide with gear grit (rises, then settles).
pub fn walker_servo(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.75);
    let f0 = c.j(380.0, 0.1);
    let f1 = f0 * c.rg(2.0, 2.5);
    let (mut pc, mut pm) = (0.0f32, 0.0f32);
    let mut o: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let g = (t * 1.4).min(1.0);
            let f = f0 + (f1 - f0) * (g * g * (3.0 - 2.0 * g)) - 60.0 * ((t - 0.7).max(0.0) / 0.3);
            pc += f / sr;
            pm += f * 1.5 / sr;
            pc -= pc.floor();
            pm -= pm.floor();
            let idx = 2.5 + 1.5 * (TAU * 6.0 * t).sin();
            (pc * TAU + idx * (pm * TAU).sin()).sin()
        })
        .collect();
    let mut gear = Osc::new(Wave::Saw, sr);
    let gr: Vec<f32> = (0..n).map(|i| gear.tick(f0 * 0.25 * (1.0 + i as f32 / n as f32))).collect();
    for (i, (a, g)) in o.iter_mut().zip(gr.iter()).enumerate() {
        let t = i as f32 / sr;
        let grit = 0.5 + 0.5 * (TAU * 85.0 * t).sin();
        *a = (*a * 0.8 + *g * 0.2 * grit) * (t / 0.04).min(1.0) * (1.0 - ((t - 0.5) / 0.25).clamp(0.0, 1.0));
    }
    let mut hs = noise_burst(c, n, 0.05, 0.5);
    bp(&mut hs, sr, 2400.0, 1.0);
    mix(&mut o, &hs, 0, 0.06);
    lp(&mut o, sr, 4200.0, 0.7);
    o
}

pub fn walker_alert(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.9);
    let f0 = c.j(620.0, 0.1);
    let mut o1 = Osc::new(Wave::Saw, sr);
    let mut o2 = Osc::new(Wave::Square, sr);
    let mut a: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = f0 * (1.0 + 1.3 * (t / 0.5).min(1.0).powf(0.7)) * (1.0 + 0.03 * (TAU * 13.0 * t).sin());
            let s = o1.tick(f) * 0.6 + o2.tick(f * 1.5) * 0.3;
            s * (0.55 + 0.45 * (TAU * 68.0 * t).sin())
        })
        .collect();
    bp(&mut a, sr, 1900.0, 1.8);
    let mut b = a.clone();
    lp(&mut b, sr, 800.0, 0.7);
    mix(&mut a, &b, 0, 0.4);
    let mut hs = noise_burst(c, n, 0.1, 0.4);
    hp(&mut hs, sr, 3000.0, 0.7);
    mix(&mut a, &hs, 0, 0.12);
    for (i, x) in a.iter_mut().enumerate() {
        let t = i as f32 / sr;
        *x *= (t / 0.02).min(1.0) * (1.0 - ((t - 0.55) / 0.35).clamp(0.0, 1.0));
    }
    saturate(&mut a, 2.0);
    a
}

/// Turret sweep: motor hum + whirring glide + gear ticks; periodic over 3 s.
pub fn turret_scan(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let period = 3.0f32;
    let len = c.n(period);
    let ph0 = c.u();
    let tonal = steady_period(len, |total| {
        let mut o1 = Osc::new(Wave::Tri, sr);
        let mut o2 = Osc::new(Wave::Saw, sr).with_phase(0.3);
        let mut ph = ph0;
        let mut lo = Biquad::lowpass(sr, 900.0, 0.8);
        (0..total)
            .map(|i| {
                let t = i as f32 / sr;
                let m = o1.tick(94.0) * 0.5 + o2.tick(94.67) * 0.2;
                // whirring glide: integral of f(t) = 640 + 120 sin(2 pi t / period) gives integer cycles per loop
                let f = 640.0 + 120.0 * (TAU * t / period).sin();
                ph += f / sr;
                ph -= ph.floor();
                let whir = (ph * TAU + 0.8 * (TAU * 1920.0 / 3.0 * 0.0 * t).sin()).sin() * 0.12 * (0.7 + 0.3 * (TAU * 2.0 * t / period).sin());
                lo.tick(m * 0.4) + whir
            })
            .collect()
    });
    let mut out = tonal;
    // gear ticks: 14 per second, exactly periodic
    for k in 0..(14.0 * period) as usize {
        let at = (k as f32 / 14.0 * sr) as usize;
        let mut t = noise_burst(c, c.n(0.006), 0.0001, 0.0012);
        hp(&mut t, sr, 2500.0, 0.7);
        let g = if k % 4 == 0 { 0.16 } else { 0.08 };
        for (i, v) in t.iter().enumerate() {
            let idx = (at + i) % len;
            out[idx] += v * g;
        }
    }
    let xf = c.n(0.4);
    let mut hiss = {
        let mut w = c.white();
        (0..len + xf).map(|_| w.tick()).collect::<Vec<f32>>()
    };
    bp(&mut hiss, sr, 3000.0, 0.7);
    let hiss = xfade_loop(&hiss, xf);
    mix(&mut out, &hiss, 0, 0.012);
    out
}

pub fn turret_shot(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.5);
    let mut out = silence(n);
    let mut cl = noise_burst(c, c.n(0.01), 0.0001, 0.002);
    hp(&mut cl, sr, 2000.0, 0.7);
    mix(&mut out, &cl, 0, 0.8);
    let mut cr = noise_burst(c, c.n(0.1), 0.0002, 0.015);
    svf_sweep(&mut cr, sr, 5200.0, 1100.0, 0.025, 1.0, Mode::Band);
    peak_normalize(&mut cr);
    mix(&mut out, &cr, 0, 1.0);
    let th = thump(c, c.n(0.3), c.j(125.0, 0.08), 42.0, 0.03, 0.1);
    mix(&mut out, &th, 0, 1.1);
    let m = modal_hit(c, c.n(0.35), c.j(780.0, 0.1), &METAL_RATIOS[..6], 0.25, 1.0, 0.7);
    mix(&mut out, &m, 0, 0.3);
    let mut z = sweep(c, c.n(0.15), 1800.0, 240.0, 0.03, Wave::Saw);
    lp(&mut z, sr, 3500.0, 0.8);
    shape(&mut z, sr, 0.0005, 0.04);
    mix(&mut out, &z, 0, 0.25);
    let mut tail = noise_burst(c, n, 0.005, 0.1);
    lp(&mut tail, sr, 1000.0, 0.7);
    mix(&mut out, &tail, 0, 0.3);
    saturate(&mut out, 1.5);
    out
}
