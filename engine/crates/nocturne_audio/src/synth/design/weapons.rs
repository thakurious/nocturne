//! Player weapon sounds: rifle, scattergun, launcher, explosion, gauntlet, dry fire, reload, whiz.

use super::*;
use crate::synth::fx::{tanh_sat, Comb};
use crate::synth::osc::Wave;
use crate::synth::physical::{KarplusStrong, METAL_RATIOS, PLATE_RATIOS};

/// Pulse rifle: sharp click + band-passed crack + sci-fi zip + pitched thump + metallic ring + short tail.
pub fn rifle(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.6);
    let mut out = silence(n);
    // 1. transient click
    let mut click = noise_burst(c, c.n(0.004), 0.0001, 0.0009);
    hp(&mut click, sr, 2500.0, 0.7);
    mix(&mut out, &click, 0, 1.3);
    // 2. crack: broadband noise through a falling band-pass, very fast decay
    let mut crack = noise_burst(c, c.n(0.12), 0.0002, c.j(0.011, 0.2));
    let f0 = c.j(7000.0, 0.1);
    svf_sweep(&mut crack, sr, f0, 1800.0, 0.02, 0.9, Mode::Band);
    peak_normalize(&mut crack);
    mix(&mut out, &crack, 0, 1.8);
    let mut crack2 = noise_burst(c, c.n(0.05), 0.0001, 0.005);
    hp(&mut crack2, sr, 3500.0, 0.7);
    mix(&mut out, &crack2, 0, 0.9);
    // 3. energy zip (the "pulse" in pulse rifle): saw falling fast, filtered
    let f_zip = c.j(3400.0, 0.08);
    let mut zip = sweep(c, c.n(0.14), f_zip, 420.0, 0.022, Wave::Saw);
    lp(&mut zip, sr, 5200.0, 0.8);
    shape(&mut zip, sr, 0.0003, 0.04);
    mix(&mut out, &zip, 0, 0.5);
    let fm = fm_sweep(c, c.n(0.1), f_zip * 0.6, 300.0, 0.03, 1.5, 3.0, 0.02);
    let mut fm = fm;
    shape(&mut fm, sr, 0.0003, 0.03);
    mix(&mut out, &fm, 0, 0.18);
    // 4. low thump
    let f_t = c.j(185.0, 0.1);
    let th = thump(c, c.n(0.17), f_t, 66.0, 0.02, c.j(0.04, 0.2));
    mix(&mut out, &th, 0, 0.55);
    // 5. receiver ring (industrial metal)
    let ring = modal_hit(c, c.n(0.25), c.j(1250.0, 0.12), &METAL_RATIOS[..5], 0.16, 1.0, 0.6);
    mix(&mut out, &ring, c.n(0.0015), 0.16);
    // 6. short tail: lowpassed noise + faint slap
    let mut tail = noise_burst(c, n, 0.004, c.j(0.12, 0.2));
    lp(&mut tail, sr, 1100.0, 0.7);
    mix(&mut out, &tail, c.n(0.004), 0.22);
    saturate(&mut out, 1.4);
    out
}

/// Scattergun: bigger boom, longer crack, barrel flutter, heavy tail.
pub fn shotgun(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(1.1);
    let mut out = silence(n);
    let mut click = noise_burst(c, c.n(0.006), 0.0001, 0.0014);
    hp(&mut click, sr, 1800.0, 0.7);
    mix(&mut out, &click, 0, 0.9);
    let mut crack = noise_burst(c, c.n(0.25), 0.0003, c.j(0.03, 0.15));
    svf_sweep(&mut crack, sr, c.j(6000.0, 0.1), 900.0, 0.05, 0.8, Mode::Band);
    peak_normalize(&mut crack);
    mix(&mut out, &crack, 0, 1.0);
    // blast body: broadband noise, lowpass sweeping down
    let mut body = noise_burst(c, c.n(0.4), 0.0008, c.j(0.1, 0.15));
    svf_sweep(&mut body, sr, 5000.0, 400.0, 0.08, 0.7, Mode::Low);
    peak_normalize(&mut body);
    mix(&mut out, &body, 0, 0.9);
    // boom
    let th = thump(c, c.n(0.6), c.j(130.0, 0.1), 36.0, 0.05, c.j(0.2, 0.15));
    mix(&mut out, &th, 0, 1.1);
    // barrel flutter: comb on a copy of the transient
    let mut fl = out[..c.n(0.15)].to_vec();
    let mut comb = Comb::new((sr * 0.0047) as usize, 0.55, 0.4);
    for s in fl.iter_mut() {
        *s = comb.tick(*s * 0.5);
    }
    mix(&mut out, &fl, 0, 0.35);
    let ring = modal_hit(c, c.n(0.5), c.j(480.0, 0.1), &METAL_RATIOS[..6], 0.3, 0.8, 0.65);
    mix(&mut out, &ring, c.n(0.002), 0.2);
    let mut tail = noise_burst(c, n, 0.01, c.j(0.3, 0.15));
    lp(&mut tail, sr, 750.0, 0.7);
    mix(&mut out, &tail, c.n(0.01), 0.5);
    saturate(&mut out, 1.8);
    out
}

/// Grenade launcher "thoomp": hollow tube resonance, soft pop, propellant fizz.
pub fn launcher(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(1.1);
    let mut out = silence(n);
    let th = thump(c, c.n(0.8), c.j(95.0, 0.08), 30.0, 0.06, c.j(0.28, 0.15));
    mix(&mut out, &th, 0, 1.0);
    let mut puff = noise_burst(c, c.n(0.6), 0.012, c.j(0.2, 0.2));
    lp(&mut puff, sr, 650.0, 0.8);
    peak_normalize(&mut puff);
    mix(&mut out, &puff, 0, 0.8);
    // tube resonance
    let mut ks = KarplusStrong::new(sr, c.j(112.0, 0.1), 0.35, c.next_u64());
    let mut tube: Vec<f32> = (0..c.n(0.5)).map(|_| ks.tick()).collect();
    lp(&mut tube, sr, 900.0, 0.7);
    shape(&mut tube, sr, 0.002, 0.2);
    peak_normalize(&mut tube);
    mix(&mut out, &tube, 0, 0.4);
    let mut pop = noise_burst(c, c.n(0.02), 0.0002, 0.004);
    bp(&mut pop, sr, 1400.0, 1.0);
    peak_normalize(&mut pop);
    mix(&mut out, &pop, 0, 0.6);
    let mut fizz = noise_burst(c, c.n(0.7), 0.02, 0.3);
    hp(&mut fizz, sr, 2200.0, 0.7);
    mix(&mut out, &fizz, c.n(0.03), 0.16);
    saturate(&mut out, 1.3);
    out
}

/// Explosion: sub drop + broadband burst + crackling debris + long filtered rumble tail.
pub fn explosion(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(4.2);
    let mut out = silence(n);
    // pre-click
    let mut click = noise_burst(c, c.n(0.004), 0.0001, 0.001);
    hp(&mut click, sr, 1500.0, 0.7);
    mix(&mut out, &click, 0, 0.5);
    // sub drop
    let sub = thump(c, c.n(2.5), c.j(78.0, 0.1), 23.0, 0.32, c.j(0.7, 0.1));
    mix(&mut out, &sub, 0, 1.3);
    // broadband burst, low-passed sweeping down
    let mut burst = noise_burst(c, c.n(1.2), 0.002, c.j(0.17, 0.15));
    svf_sweep(&mut burst, sr, 9500.0, 450.0, 0.22, 0.7, Mode::Low);
    peak_normalize(&mut burst);
    mix(&mut out, &burst, 0, 1.1);
    // mid body (pink-ish, 1.2 kHz)
    let mut body = pink_noise(c, c.n(2.0));
    lp(&mut body, sr, 1300.0, 0.7);
    shape(&mut body, sr, 0.012, c.j(0.5, 0.2));
    peak_normalize(&mut body);
    mix(&mut out, &body, 0, 0.7);
    // debris crackle
    let deb = crackle(c, c.n(3.6), 110, 0.9, 700.0, 6000.0, 1.3, (0.8, 6.0));
    mix(&mut out, &deb, c.n(0.06), 0.8);
    // rumble: brown noise, low-passed, slowly pulsing, long decay
    let mut rum = brown_noise(c, n);
    lp(&mut rum, sr, 170.0, 0.7);
    lp(&mut rum, sr, 240.0, 0.7);
    let lfo_f = c.rg(3.0, 6.0);
    let lfo_p = c.u() * TAU;
    for (i, s) in rum.iter_mut().enumerate() {
        let t = i as f32 / sr;
        *s *= ad(t, 0.06, c.j(1.1, 0.05)) * (1.0 + 0.3 * (TAU * lfo_f * t + lfo_p).sin());
    }
    peak_normalize(&mut rum);
    mix(&mut out, &rum, 0, 1.25);
    let mut rum2 = brown_noise(c, n);
    lp(&mut rum2, sr, 480.0, 0.7);
    shape(&mut rum2, sr, 0.03, 1.0);
    peak_normalize(&mut rum2);
    mix(&mut out, &rum2, 0, 0.55);
    for s in out.iter_mut() {
        *s = tanh_sat(*s, 1.2);
    }
    // gentle end fade
    let f = c.n(0.5);
    for i in 0..f {
        let k = n - 1 - i;
        out[k] *= i as f32 / f as f32;
    }
    out
}

/// Far blast: the crack and the debris are gone, the body rises slowly and the rumble carries it.
/// A distant explosion is a different sound, not a quiet copy of a near one.
pub fn explosion_far(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(5.0);
    let mut out = silence(n);
    let mut body = pink_noise(c, c.n(3.0));
    lp(&mut body, sr, 280.0, 0.7);
    lp(&mut body, sr, 360.0, 0.7);
    shape(&mut body, sr, 0.08, c.j(0.9, 0.15));
    peak_normalize(&mut body);
    mix(&mut out, &body, c.n(0.03), 0.8);
    let sub = thump(c, c.n(3.0), c.j(48.0, 0.08), 20.0, 0.5, c.j(1.1, 0.1));
    mix(&mut out, &sub, c.n(0.02), 1.2);
    let mut rum = brown_noise(c, n);
    lp(&mut rum, sr, 140.0, 0.7);
    shape(&mut rum, sr, 0.12, 1.4);
    peak_normalize(&mut rum);
    mix(&mut out, &rum, 0, 1.3);
    let f = c.n(0.6);
    for i in 0..f {
        out[n - 1 - i] *= i as f32 / f as f32;
    }
    out
}

/// Gauntlet grab: rising FM hum + noise swell, ending in a magnetic clamp.
pub fn grav_grab(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.55);
    let mut out = silence(n);
    let n_rise = c.n(0.4);
    let f0 = c.j(130.0, 0.08);
    let mut ph = 0.0;
    let mut tone: Vec<f32> = (0..n_rise)
        .map(|i| {
            let t = i as f32 / n_rise as f32;
            let f = f0 * (1.0 + 2.6 * t * t);
            ph += f / sr;
            ph -= ph.floor();
            ((ph * TAU).sin() + 0.5 * (ph * 2.01 * TAU + 3.0 * (1.0 - t) * (ph * TAU).sin()).sin()) * (0.2 + 0.8 * t).min(1.0)
        })
        .collect();
    fade_edges(&mut tone, sr, 0.01, 0.0);
    mix(&mut out, &tone, 0, 0.7);
    let mut saw = sweep(c, n_rise, f0 * 1.005, f0 * 3.5, 10.0, Wave::Saw);
    // frequency here is mostly flat (tf huge): detuned saw pad
    lp(&mut saw, sr, 1400.0, 0.8);
    fade_edges(&mut saw, sr, 0.04, 0.0);
    mix(&mut out, &saw, 0, 0.2);
    let mut sw = noise_burst(c, n_rise, 0.2, 1.0);
    svf_sweep(&mut sw, sr, 500.0, 2400.0, -1.0, 1.5, Mode::Band); // tau<0 clamps: static; fine
    bp(&mut sw, sr, 1200.0, 1.2);
    peak_normalize(&mut sw);
    mix(&mut out, &sw, 0, 0.22);
    // clamp
    let at = c.n(0.38);
    let th = thump(c, c.n(0.15), 180.0, 70.0, 0.02, 0.05);
    mix(&mut out, &th, at, 0.8);
    let mut cl = noise_burst(c, c.n(0.03), 0.0002, 0.006);
    bp(&mut cl, sr, 2200.0, 1.5);
    peak_normalize(&mut cl);
    mix(&mut out, &cl, at, 0.5);
    let ring = modal_hit(c, c.n(0.2), 880.0, &PLATE_RATIOS[..4], 0.12, 1.0, 0.6);
    mix(&mut out, &ring, at, 0.18);
    out
}

/// Gauntlet throw / shockwave: downward whoosh + thump + zap.
pub fn grav_throw(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.6);
    let mut out = silence(n);
    let mut w = noise_burst(c, c.n(0.4), 0.004, 0.13);
    svf_sweep(&mut w, sr, c.j(3800.0, 0.1), 220.0, 0.12, 1.4, Mode::Band);
    peak_normalize(&mut w);
    mix(&mut out, &w, 0, 0.9);
    let th = thump(c, c.n(0.4), c.j(240.0, 0.1), 48.0, 0.04, 0.12);
    mix(&mut out, &th, 0, 1.0);
    let mut zap = fm_sweep(c, c.n(0.2), 1100.0, 180.0, 0.05, 2.0, 4.0, 0.05);
    shape(&mut zap, sr, 0.001, 0.06);
    mix(&mut out, &zap, 0, 0.45);
    let mut hum = sweep(c, c.n(0.4), 320.0, 140.0, 0.15, Wave::Saw);
    lp(&mut hum, sr, 700.0, 0.8);
    shape(&mut hum, sr, 0.01, 0.12);
    mix(&mut out, &hum, 0, 0.3);
    saturate(&mut out, 1.2);
    out
}

/// Dry fire: two hammer clicks with a short plate ring.
pub fn dry_fire(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.25);
    let mut out = silence(n);
    for (k, (at, g)) in [(0.0f32, 1.0f32), (c.rg(0.07, 0.1), 0.45)].into_iter().enumerate() {
        let mut cl = noise_burst(c, c.n(0.012), 0.00015, 0.0025);
        bp(&mut cl, sr, c.j(2600.0, 0.15), 1.2);
        peak_normalize(&mut cl);
        let i = c.n(at);
        mix(&mut out, &cl, i, g);
        let ring = modal_hit(c, c.n(0.12), c.j(1700.0, 0.1) * (1.0 - 0.1 * k as f32), &PLATE_RATIOS[..4], 0.06, 1.0, 0.6);
        mix(&mut out, &ring, i, 0.35 * g);
        let tk = thump(c, c.n(0.05), 400.0, 200.0, 0.01, 0.015);
        mix(&mut out, &tk, i, 0.3 * g);
    }
    out
}

/// Reload: mag release, mag slide, mag seat, charge whine, bolt clack.
pub fn reload(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(1.6);
    let mut out = silence(n);
    let click = |c: &Ctx, f: f32| -> Vec<f32> {
        let mut cl = noise_burst(c, c.n(0.02), 0.0001, 0.003);
        bp(&mut cl, c.sr, f, 1.5);
        peak_normalize(&mut cl);
        cl
    };
    // mag release
    let cl = click(c, 2400.0);
    mix(&mut out, &cl, 0, 0.7);
    let kn = modal_hit(c, c.n(0.15), 700.0, &METAL_RATIOS[..4], 0.08, 1.0, 0.6);
    mix(&mut out, &kn, 0, 0.4);
    // slide out: scrape noise
    let mut sc = noise_burst(c, c.n(0.18), 0.02, 0.07);
    bp(&mut sc, sr, 1800.0, 0.8);
    peak_normalize(&mut sc);
    mix(&mut out, &sc, c.n(0.1), 0.25);
    // mag clank on the ground-ish / hand
    let kn = modal_hit(c, c.n(0.2), 520.0, &METAL_RATIOS[..5], 0.15, 1.0, 0.6);
    mix(&mut out, &kn, c.n(0.3), 0.3);
    // mag in: scrape then seat
    let mut sc = noise_burst(c, c.n(0.15), 0.03, 0.06);
    bp(&mut sc, sr, 1500.0, 0.9);
    peak_normalize(&mut sc);
    mix(&mut out, &sc, c.n(0.52), 0.22);
    let at = c.n(0.68);
    let th = thump(c, c.n(0.15), 170.0, 70.0, 0.02, 0.05);
    mix(&mut out, &th, at, 0.8);
    let kn = modal_hit(c, c.n(0.25), 950.0, &METAL_RATIOS[..5], 0.14, 1.0, 0.6);
    mix(&mut out, &kn, at, 0.35);
    let cl = click(c, 3000.0);
    mix(&mut out, &cl, at, 0.6);
    // charge whine (capacitor): rising sine
    let n_w = c.n(0.28);
    let mut ph = 0.0;
    let mut whine: Vec<f32> = (0..n_w)
        .map(|i| {
            let t = i as f32 / n_w as f32;
            ph += (700.0 + 2400.0 * t * t) / sr;
            ph -= ph.floor();
            (ph * TAU).sin() * t.sqrt()
        })
        .collect();
    fade_edges(&mut whine, sr, 0.01, 0.01);
    mix(&mut out, &whine, c.n(0.9), 0.12);
    // bolt: ratchet + clack
    let mut rat = noise_burst(c, c.n(0.12), 0.01, 0.05);
    svf_sweep(&mut rat, sr, 1400.0, 3200.0, -1.0, 1.0, Mode::Band);
    bp(&mut rat, sr, 2200.0, 1.0);
    peak_normalize(&mut rat);
    let at = c.n(1.15);
    mix(&mut out, &rat, at, 0.3);
    let at2 = at + c.n(0.13);
    let th = thump(c, c.n(0.1), 220.0, 90.0, 0.015, 0.04);
    mix(&mut out, &th, at2, 0.7);
    let kn = modal_hit(c, c.n(0.3), 1100.0, &METAL_RATIOS[..6], 0.2, 1.0, 0.65);
    mix(&mut out, &kn, at2, 0.4);
    let cl = click(c, 3400.0);
    mix(&mut out, &cl, at2, 0.8);
    out
}

/// Bullet whiz-by: band-passed noise sweeping down, with a faint pitched zing.
pub fn bullet_whiz(c: &Ctx) -> Vec<f32> {
    let sr = c.sr;
    let n = c.n(0.4);
    let mut w = {
        let mut ww = c.white();
        (0..n).map(|_| ww.tick()).collect::<Vec<f32>>()
    };
    let f0 = c.j(7500.0, 0.1);
    svf_sweep(&mut w, sr, f0, 1600.0, 0.11, 2.0, Mode::Band);
    let mut zing = sweep(c, n, 3200.0, 1300.0, 0.12, Wave::Sine);
    for (i, (a, z)) in w.iter_mut().zip(zing.iter_mut()).enumerate() {
        let t = i as f32 / sr;
        let hump = (-((t - 0.11) / 0.06).powi(2)).exp();
        *a = (*a * 1.0 + *z * 0.18) * hump;
    }
    let mut air = noise_burst(c, n, 0.04, 0.15);
    lp(&mut air, sr, 800.0, 0.7);
    mix(&mut w, &air, 0, 0.1);
    w
}
