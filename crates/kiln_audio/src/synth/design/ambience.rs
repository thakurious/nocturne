//! Seamless loops: wind, range machinery hum, gauntlet hum.

use super::*;
use crate::synth::osc::{Osc, Wave};

/// Long wind loop: pink noise through two slowly moving band-passes, gusting amplitude, faint whistle.
/// Modulators are periodic in the loop length; the noise uses a tail-to-head crossfade.
pub fn wind(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let period = 24.0f32;
    let len = c.n(period);
    let xf = c.n(2.5);
    let gust = PeriodicLfo::new(c, period, &[1, 2, 3, 5, 8, 13]);
    let sweep_l = PeriodicLfo::new(c, period, &[2, 3, 7, 11]);
    let whistle_l = PeriodicLfo::new(c, period, &[3, 5, 9]);
    let mut pink = {
        let mut p = super::super::noise::Pink::new(c.next_u64());
        (0..len + xf).map(|_| p.tick()).collect::<Vec<f32>>()
    };
    let mut white = c.white();
    let mut s1 = Svf::new(sr);
    let mut s2 = Svf::new(sr);
    let mut s3 = Svf::new(sr);
    let mut lo = Svf::new(sr);
    lo.set(130.0, 0.6);
    for (i, x) in pink.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let g = (0.5 + 0.5 * gust.at(t)).clamp(0.0, 1.0);
        let gust_amt = g * g * (3.0 - 2.0 * g); // smoothstep: lulls and surges
        if i % 32 == 0 {
            s1.set(320.0 + 180.0 * sweep_l.at(t) + 330.0 * gust_amt, 1.1);
            s2.set(850.0 + 350.0 * sweep_l.at(t + 3.7) + 500.0 * gust_amt, 1.6);
            let w = (0.5 + 0.5 * whistle_l.at(t)).powi(3);
            s3.set(1450.0 + 450.0 * whistle_l.at(t + 1.3), 28.0);
            let _ = w;
        }
        let n1 = *x;
        let a = s1.tick(n1).band;
        let b = s2.tick(n1 * 0.7).band;
        let wh = s3.tick(white.tick()).band;
        let whistle_gain = (0.5 + 0.5 * whistle_l.at(t)).powi(3) * gust_amt * gust_amt;
        let low = lo.tick(n1).low * 0.6;
        *x = (a * 0.9 + b * 0.5 + low) * (0.28 + 0.72 * gust_amt) + wh * 0.05 * whistle_gain;
    }
    xfade_loop(&pink, xf)
}

/// Range machinery: mains hum harmonics (60 Hz series), transformer buzz, sub drone, faint servo whine,
/// a few relay clicks. 10 s, exactly periodic tones.
pub fn range_hum(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let period = 10.0f32;
    let len = c.n(period);
    let lfo = PeriodicLfo::new(c, period, &[1, 2, 3]);
    let ph: Vec<f32> = (0..8).map(|_| c.u()).collect();
    let tonal = steady_period(len, |total| {
        let mut oscs: Vec<(Osc, f32, f32, f32)> = vec![
            (Osc::new(Wave::Sine, sr).with_phase(ph[0]), 60.0, 1.0, 0.0),
            (Osc::new(Wave::Sine, sr).with_phase(ph[1]), 120.0, 0.8, 1.0),
            (Osc::new(Wave::Sine, sr).with_phase(ph[2]), 180.0, 0.35, 2.0),
            (Osc::new(Wave::Sine, sr).with_phase(ph[3]), 240.0, 0.3, 3.0),
            (Osc::new(Wave::Sine, sr).with_phase(ph[4]), 360.0, 0.12, 4.0),
            (Osc::new(Wave::Sine, sr).with_phase(ph[5]), 38.0, 0.7, 5.0),
            (Osc::new(Wave::Sine, sr).with_phase(ph[6]), 1800.0, 0.025, 6.0),
        ];
        let mut sq = Osc::new(Wave::Square, sr);
        let mut buzz = Biquad::lowpass(sr, 700.0, 0.8);
        (0..total)
            .map(|i| {
                let t = i as f32 / sr;
                let mut s = 0.0;
                for (o, f, a, d) in oscs.iter_mut() {
                    let m = 0.75 + 0.25 * lfo.at(t + *d * 1.7);
                    s += o.tick(*f) * *a * m;
                }
                s * 0.25 + buzz.tick(sq.tick(120.0)) * 0.05
            })
            .collect()
    });
    let xf = c.n(0.8);
    let mut nz = pink_noise(c, len + xf);
    lp(&mut nz, sr, 320.0, 0.7);
    let nz = xfade_loop(&nz, xf);
    let mut out = tonal;
    mix(&mut out, &nz, 0, 0.35);
    // relay clicks and a distant thunk
    for &t in &[2.9f32, 4.1, 7.3] {
        let at = c.n(t);
        let m = modal_hit(c, c.n(0.12), c.rg(600.0, 900.0), &[1.0, 2.3, 4.1], 0.06, 1.0, 0.5);
        mix(&mut out, &m, at, 0.06);
    }
    let th = thump(c, c.n(0.5), 70.0, 40.0, 0.08, 0.15);
    mix(&mut out, &th, c.n(5.6), 0.08);
    out.truncate(len);
    out
}

/// Gauntlet hum: detuned saws + shimmer, 2 s loop (beating at 0.5 Hz, tremolo at 6 Hz).
pub fn grav_hum(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let period = 2.0f32;
    let len = c.n(period);
    let ph: Vec<f32> = (0..6).map(|_| c.u()).collect();
    steady_period(len, |total| {
        let mut o: Vec<(Osc, f32, f32)> = vec![
            (Osc::new(Wave::Saw, sr).with_phase(ph[0]), 110.0, 0.5),
            (Osc::new(Wave::Saw, sr).with_phase(ph[1]), 110.5, 0.5),
            (Osc::new(Wave::Saw, sr).with_phase(ph[2]), 220.5, 0.25),
            (Osc::new(Wave::Sine, sr).with_phase(ph[3]), 55.0, 0.6),
            (Osc::new(Wave::Sine, sr).with_phase(ph[4]), 880.0, 0.06),
            (Osc::new(Wave::Sine, sr).with_phase(ph[5]), 882.5, 0.06),
        ];
        let mut lo = Svf::new(sr);
        (0..total)
            .map(|i| {
                let t = i as f32 / sr;
                let trem = 0.8 + 0.2 * (TAU * 6.0 * t).sin();
                let cut = 700.0 + 300.0 * (TAU * t / period).sin();
                if i % 16 == 0 {
                    lo.set(cut, 0.9);
                }
                let mut s = 0.0;
                for (osc, f, a) in o.iter_mut() {
                    s += osc.tick(*f) * *a;
                }
                lo.tick(s * 0.3).low * trem
            })
            .collect()
    })
}
