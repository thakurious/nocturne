//! A small technical sans typeface, designed and rasterised entirely in code (no font files, no font crate, per
//! `docs/ARCHITECTURE.md`'s from-scratch rule). ASCII 32..126. Each glyph is a set of monoline strokes (line
//! segments and arcs) in em-space; `build_atlas` rasterises them into a signed-distance field (R8 coverage, 0.5 =
//! the stroke edge), which `shaders/ui.wgsl` turns into crisp, resolution-independent anti-aliased edges
//! (`smoothstep` around 0.5 using the screen-space derivative) so the same atlas reads well at 12, 16 and 28 px.
//!
//! Metrics: proportional advance widths with a hand-picked kerning table for the usual tight/loose pairs (`AV`,
//! `To`, `LT`, ...); digits share one advance ("tabular", so numeric HUD readouts do not jitter as they change).

use std::collections::HashMap;

pub const FIRST_CHAR: u32 = 32;
pub const LAST_CHAR: u32 = 126;
const SW: f32 = 0.058; // stroke half-width, em (thin but not hairline: hairline strokes alias away when
                        // minified for small HUD text, even with mips — see font-legibility note in the report)
const X_H: f32 = 0.5; // x-height
const CAP: f32 = 0.70; // cap height
const ASC: f32 = 0.74; // ascender top (slight overshoot above cap for round letters)
const DESC: f32 = -0.22; // descender bottom

type P = (f32, f32);
type Poly = Vec<P>;

fn seg(a: P, b: P) -> Poly {
    vec![a, b]
}
fn poly(pts: &[P]) -> Poly {
    pts.to_vec()
}
/// Elliptical arc, degrees, 0 = +x axis, increasing counter-clockwise.
fn arc(cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32, n: usize) -> Poly {
    (0..=n)
        .map(|i| {
            let t = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
            (cx + rx * t.cos(), cy + ry * t.sin())
        })
        .collect()
}
/// An "S" stroke as two semicircles (radius `r`, sharing a centre x `cx`), stacked so the upper one's bottom
/// point is exactly the lower one's top point: both have a horizontal (vertical-radius) tangent there, so the
/// join is smooth (C1) by construction, and each lobe is a simple 180-degree sweep, never a closed loop. (Two
/// earlier attempts — big arcs with hand-picked gap angles, then a single cosine/sine wiggle — produced a
/// figure-8 and a kinked "?" respectively; this is the one with an actual continuity argument behind it.)
fn s_curve(cx: f32, top: f32, bottom: f32, n: usize) -> Poly {
    // The stroke starts at the upper-right terminal, runs round the LEFT of the upper bowl to the middle, then
    // round the RIGHT of the lower bowl to the lower-left terminal. Both bowls are half-ellipses that meet at the
    // middle with a horizontal tangent, so the spine is smooth; the terminals overshoot the half turn so the
    // letter cannot be read as a mirrored "2". The lower bowl is a touch wider, as in drawn typefaces.
    let ry = (top - bottom) * 0.25;
    let mid = (top + bottom) * 0.5;
    let (rx_top, rx_bot) = (ry * 0.92, ry * 1.04);
    let mut pts = arc(cx, mid + ry, rx_top, ry, 28.0, 270.0, n + 4); // upper bowl: terminal, over the top, down the left
    pts.extend(arc(cx, mid - ry, rx_bot, ry, 90.0, -152.0, n + 4).into_iter().skip(1)); // lower bowl: down the right, round to the terminal
    pts
}
fn dot(cx: f32, cy: f32) -> Poly {
    // A short vertical stroke at one point reads as a round dot once the stroke half-width rounds its caps.
    vec![(cx, cy - 0.01), (cx, cy + 0.01)]
}

/// One glyph: advance width (em) and the strokes that make it up.
struct Glyph {
    advance: f32,
    strokes: Vec<Poly>,
}
fn g(advance: f32, strokes: Vec<Poly>) -> Glyph {
    Glyph { advance, strokes }
}

const DIGIT_ADVANCE: f32 = 0.56;

/// Digit shapes share a width (tabular) and a common frame so `0`..`9` are built from the same seven-segment-ish
/// skeleton as a monoline stroke font (rounded, not blocky: curves use `arc`).
fn digit(c: char) -> Glyph {
    let (l, r, t, m, b) = (0.10, 0.46, CAP, X_H * 0.98, 0.0);
    let (cx, cyt, cyb) = (0.28, (t + m) / 2.0, (m + b) / 2.0);
    let rx = 0.18;
    let ry_t = (t - m) / 2.0;
    let ry_b = (m - b) / 2.0;
    let strokes = match c {
        '0' => vec![arc(cx, (t + b) / 2.0, rx, (t - b) / 2.0, 0.0, 360.0, 28)],
        '1' => vec![seg((l + 0.02, t * 0.82), (cx, t)), seg((cx, t), (cx, b)), seg((l - 0.02, b), (r + 0.02, b))],
        '2' => vec![poly(&[(l, cyt + ry_t * 0.3)]), arc(cx, cyt, rx, ry_t, 200.0, -20.0, 14), seg((r, m), (l, b)), seg((l, b), (r, b))],
        '3' => vec![arc(cx, cyt, rx, ry_t, 200.0, -70.0, 14), arc(cx, cyb, rx, ry_b, 70.0, -200.0, 14)],
        // The diagonal's top and the vertical's top must stay well apart (more than a stroke width, ~0.09 em at
        // this weight) or they merge into one blob at small sizes and the glyph reads as a bare "1" with a foot
        // (found by rendering the HUD help panel at 12 px and comparing against the source string).
        '4' => {
            // Stem at about three quarters of the width, the diagonal running from the stem's top to the left end of
            // a crossbar that sits low (about 30 percent up) and pokes out past the stem: the closed triangle is what
            // makes a 4 a 4. (An earlier form with the stem at the far right and an open top read as a 9.)
            let (vx, cy) = (l + (r - l) * 0.70, b + (t - b) * 0.30);
            vec![poly(&[(vx, b), (vx, t), (l - 0.01, cy), (r + 0.04, cy)])]
        }
        '5' => {
            // Flag, a short stem, then an open bowl: it starts where the stem ends, bulges right and stops at a
            // lower-left terminal WELL short of closing (a closed bowl read as a 6).
            let ry = (m - b) / 2.0 * 1.18;
            let bowl = arc(cx - 0.01, b + ry, rx + 0.01, ry, 138.0, -142.0, 18);
            let start = bowl[0];
            vec![poly(&[(r - 0.01, t), (l + 0.03, t), (l + 0.02, start.1 - 0.02), start]), bowl]
        }
        '6' => vec![poly(&[(r * 0.9, t)]), arc(cx * 1.05, (t + b) / 2.0 + 0.02, rx * 1.05, (t - b) / 2.0 + 0.02, 100.0, 260.0, 10), arc(cx, cyb, rx, ry_b, 0.0, 360.0, 20)],
        '7' => vec![seg((l, t), (r, t)), seg((r, t), (l + 0.04, b))],
        '8' => vec![arc(cx, cyt, rx * 0.95, ry_t, 0.0, 360.0, 20), arc(cx, cyb, rx, ry_b, 0.0, 360.0, 20)],
        '9' => vec![arc(cx, cyt, rx, ry_t, 0.0, 360.0, 20), arc(cx * 0.95, (t + b) / 2.0 - 0.02, rx * 1.05, (t - b) / 2.0, -80.0, 80.0, 10)],
        _ => vec![],
    };
    g(DIGIT_ADVANCE, strokes)
}

/// Letters and punctuation. Hand-drawn monoline strokes, lowercase x-height `X_H`, uppercase cap-height `CAP`.
fn letter(c: char) -> Option<Glyph> {
    let s = match c {
        // ---- uppercase
        'A' => g(0.62, vec![seg((0.02, 0.0), (0.31, CAP)), seg((0.31, CAP), (0.60, 0.0)), seg((0.14, CAP * 0.36), (0.48, CAP * 0.36))]),
        'B' => g(0.58, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.08, CAP), (0.36, CAP)), arc(0.36, CAP * 0.74, 0.17, CAP * 0.26, -90.0, 90.0, 10), seg((0.08, CAP * 0.5), (0.38, CAP * 0.5)), arc(0.38, CAP * 0.25, 0.19, CAP * 0.25, -90.0, 90.0, 10), seg((0.08, 0.0), (0.40, 0.0))]),
        'C' => g(0.58, vec![arc(0.30, CAP * 0.5, 0.26, CAP * 0.5, 50.0, 310.0, 22)]),
        'D' => g(0.60, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.08, CAP), (0.26, CAP)), arc(0.26, CAP * 0.5, 0.24, CAP * 0.5, -90.0, 90.0, 18), seg((0.26, 0.0), (0.08, 0.0))]),
        'E' => g(0.52, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.08, CAP), (0.46, CAP)), seg((0.08, CAP * 0.52), (0.36, CAP * 0.52)), seg((0.08, 0.0), (0.46, 0.0))]),
        'F' => g(0.50, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.08, CAP), (0.46, CAP)), seg((0.08, CAP * 0.52), (0.36, CAP * 0.52))]),
        'G' => g(0.62, vec![arc(0.31, CAP * 0.5, 0.27, CAP * 0.5, 20.0, 310.0, 22), seg((0.58, CAP * 0.46), (0.58, CAP * 0.18)), seg((0.34, CAP * 0.42), (0.58, CAP * 0.42))]),
        'H' => g(0.60, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.52, 0.0), (0.52, CAP)), seg((0.08, CAP * 0.52), (0.52, CAP * 0.52))]),
        'I' => g(0.24, vec![seg((0.12, 0.0), (0.12, CAP))]),
        'J' => g(0.46, vec![seg((0.38, CAP), (0.38, 0.18)), arc(0.24, 0.18, 0.14, 0.18, 0.0, -180.0, 14)]),
        'K' => g(0.58, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.50, CAP), (0.08, CAP * 0.42)), seg((0.08, CAP * 0.42), (0.50, 0.0))]),
        'L' => g(0.48, vec![seg((0.08, CAP), (0.08, 0.0)), seg((0.08, 0.0), (0.44, 0.0))]),
        'M' => g(0.74, vec![seg((0.06, 0.0), (0.06, CAP)), seg((0.06, CAP), (0.37, CAP * 0.3)), seg((0.37, CAP * 0.3), (0.68, CAP)), seg((0.68, CAP), (0.68, 0.0))]),
        'N' => g(0.62, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.08, CAP), (0.54, 0.0)), seg((0.54, 0.0), (0.54, CAP))]),
        'O' => g(0.64, vec![arc(0.32, CAP * 0.5, 0.27, CAP * 0.5, 0.0, 360.0, 26)]),
        'P' => g(0.54, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.08, CAP), (0.34, CAP)), arc(0.34, CAP * 0.74, 0.18, CAP * 0.26, -90.0, 90.0, 12), seg((0.34, CAP * 0.48), (0.08, CAP * 0.48))]),
        'Q' => g(0.64, vec![arc(0.32, CAP * 0.52, 0.27, CAP * 0.5, 0.0, 360.0, 26), seg((0.36, CAP * 0.2), (0.58, -0.06))]),
        'R' => g(0.58, vec![seg((0.08, 0.0), (0.08, CAP)), seg((0.08, CAP), (0.34, CAP)), arc(0.34, CAP * 0.74, 0.18, CAP * 0.26, -90.0, 90.0, 12), seg((0.34, CAP * 0.48), (0.08, CAP * 0.48)), seg((0.26, CAP * 0.48), (0.52, 0.0))]),
        'S' => g(0.50, vec![s_curve(0.26, CAP, 0.0, 14)]),
        'T' => g(0.54, vec![seg((0.02, CAP), (0.52, CAP)), seg((0.27, CAP), (0.27, 0.0))]),
        'U' => g(0.60, vec![seg((0.08, CAP), (0.08, 0.22)), arc(0.30, 0.22, 0.22, 0.22, 180.0, 360.0, 16), seg((0.52, CAP), (0.52, 0.22))]),
        'V' => g(0.60, vec![seg((0.02, CAP), (0.30, 0.0)), seg((0.30, 0.0), (0.58, CAP))]),
        'W' => g(0.82, vec![seg((0.02, CAP), (0.22, 0.0)), seg((0.22, 0.0), (0.41, CAP * 0.62)), seg((0.41, CAP * 0.62), (0.60, 0.0)), seg((0.60, 0.0), (0.80, CAP))]),
        'X' => g(0.58, vec![seg((0.04, CAP), (0.54, 0.0)), seg((0.04, 0.0), (0.54, CAP))]),
        'Y' => g(0.56, vec![seg((0.02, CAP), (0.28, CAP * 0.46)), seg((0.54, CAP), (0.28, CAP * 0.46)), seg((0.28, CAP * 0.46), (0.28, 0.0))]),
        'Z' => g(0.54, vec![seg((0.04, CAP), (0.50, CAP)), seg((0.50, CAP), (0.04, 0.0)), seg((0.04, 0.0), (0.50, 0.0))]),
        // ---- digits
        '0'..='9' => digit(c),
        // ---- lowercase
        'a' => g(0.52, vec![arc(0.27, X_H * 0.48, 0.21, X_H * 0.48, -20.0, 300.0, 20), seg((0.48, X_H * 0.48), (0.48, 0.0))]),
        'b' => g(0.54, vec![seg((0.08, ASC), (0.08, 0.0)), arc(0.28, X_H * 0.5, 0.2, X_H * 0.5, -100.0, 100.0, 18)]),
        'c' => g(0.46, vec![arc(0.26, X_H * 0.5, 0.21, X_H * 0.5, 40.0, 320.0, 18)]),
        'd' => g(0.54, vec![seg((0.46, ASC), (0.46, 0.0)), arc(0.26, X_H * 0.5, 0.2, X_H * 0.5, 80.0, 280.0, 18)]),
        'e' => g(0.50, vec![arc(0.26, X_H * 0.46, 0.21, X_H * 0.46, -10.0, 330.0, 18), seg((0.06, X_H * 0.5), (0.46, X_H * 0.5))]),
        'f' => g(0.32, vec![arc(0.26, CAP * 0.88, 0.1, CAP * 0.12, 0.0, 180.0, 8), seg((0.16, CAP * 0.88), (0.16, 0.0)), seg((0.02, X_H * 0.9), (0.30, X_H * 0.9))]),
        'g' => g(0.52, vec![arc(0.27, X_H * 0.48, 0.21, X_H * 0.48, -20.0, 300.0, 18), seg((0.48, X_H * 0.95), (0.48, DESC * 0.7)), arc(0.27, DESC * 0.7, 0.21, -DESC * 0.5, 0.0, -180.0, 14)]),
        'h' => g(0.54, vec![seg((0.08, ASC), (0.08, 0.0)), seg((0.08, X_H * 0.78), (0.08, X_H * 0.78)), arc(0.28, X_H * 0.55, 0.2, X_H * 0.45, 180.0, 0.0, 12), seg((0.48, X_H * 0.55), (0.48, 0.0))]),
        'i' => g(0.24, vec![seg((0.12, X_H), (0.12, 0.0)), dot(0.12, X_H * 1.28)]),
        'j' => g(0.28, vec![seg((0.18, X_H), (0.18, DESC * 0.75)), arc(0.08, DESC * 0.75, 0.1, -DESC * 0.5, 0.0, -100.0, 10), dot(0.18, X_H * 1.28)]),
        'k' => g(0.50, vec![seg((0.08, ASC), (0.08, 0.0)), seg((0.42, X_H), (0.08, X_H * 0.38)), seg((0.08, X_H * 0.38), (0.42, 0.0))]),
        'l' => g(0.22, vec![seg((0.1, ASC), (0.1, 0.0))]),
        'm' => g(0.80, vec![seg((0.08, X_H), (0.08, 0.0)), arc(0.26, X_H * 0.55, 0.18, X_H * 0.45, 180.0, 0.0, 10), seg((0.44, X_H * 0.55), (0.44, 0.0)), arc(0.62, X_H * 0.55, 0.18, X_H * 0.45, 180.0, 0.0, 10), seg((0.80, X_H * 0.55), (0.80, 0.0))]),
        'n' => g(0.54, vec![seg((0.08, X_H), (0.08, 0.0)), arc(0.28, X_H * 0.55, 0.2, X_H * 0.45, 180.0, 0.0, 12), seg((0.48, X_H * 0.55), (0.48, 0.0))]),
        'o' => g(0.52, vec![arc(0.26, X_H * 0.5, 0.21, X_H * 0.5, 0.0, 360.0, 22)]),
        'p' => g(0.54, vec![seg((0.08, X_H), (0.08, DESC)), arc(0.28, X_H * 0.5, 0.2, X_H * 0.5, -100.0, 100.0, 18)]),
        'q' => g(0.54, vec![seg((0.46, X_H), (0.46, DESC)), arc(0.26, X_H * 0.5, 0.2, X_H * 0.5, 80.0, 280.0, 18)]),
        'r' => g(0.36, vec![seg((0.08, X_H), (0.08, 0.0)), arc(0.26, X_H * 0.72, 0.16, X_H * 0.28, 160.0, 20.0, 10)]),
        's' => g(0.42, vec![s_curve(0.22, X_H, 0.0, 12)]),
        't' => g(0.34, vec![seg((0.17, CAP * 0.82), (0.17, X_H * 0.22)), arc(0.26, X_H * 0.22, 0.09, X_H * 0.22, 180.0, 90.0, 8), seg((0.02, X_H * 0.95), (0.32, X_H * 0.95))]),
        'u' => g(0.54, vec![seg((0.08, X_H), (0.08, X_H * 0.22)), arc(0.28, X_H * 0.22, 0.2, X_H * 0.22, 180.0, 360.0, 14), seg((0.48, X_H), (0.48, 0.0))]),
        'v' => g(0.48, vec![seg((0.04, X_H), (0.24, 0.0)), seg((0.24, 0.0), (0.44, X_H))]),
        'w' => g(0.70, vec![seg((0.02, X_H), (0.16, 0.0)), seg((0.16, 0.0), (0.35, X_H * 0.62)), seg((0.35, X_H * 0.62), (0.54, 0.0)), seg((0.54, 0.0), (0.68, X_H))]),
        'x' => g(0.46, vec![seg((0.04, X_H), (0.42, 0.0)), seg((0.04, 0.0), (0.42, X_H))]),
        'y' => g(0.48, vec![seg((0.04, X_H), (0.24, DESC * 0.4)), seg((0.44, X_H), (0.1, DESC))]),
        'z' => g(0.44, vec![seg((0.04, X_H), (0.40, X_H)), seg((0.40, X_H), (0.04, 0.0)), seg((0.04, 0.0), (0.40, 0.0))]),
        // ---- punctuation / symbols
        ' ' => g(0.28, vec![]),
        '!' => g(0.22, vec![seg((0.11, CAP), (0.11, X_H * 0.55)), dot(0.11, -0.02)]),
        '"' => g(0.34, vec![seg((0.08, CAP), (0.06, CAP * 0.72)), seg((0.26, CAP), (0.24, CAP * 0.72))]),
        '#' => g(0.60, vec![seg((0.14, 0.0), (0.22, CAP)), seg((0.38, 0.0), (0.46, CAP)), seg((0.06, X_H * 0.3), (0.54, X_H * 0.3)), seg((0.06, X_H * 0.8), (0.54, X_H * 0.8))]),
        '$' => g(0.50, vec![s_curve(0.26, CAP, 0.0, 14), seg((0.26, CAP * 0.95), (0.26, -0.05))]),
        '%' => g(0.58, vec![arc(0.14, CAP * 0.78, 0.12, CAP * 0.22, 0.0, 360.0, 14), arc(0.44, CAP * 0.22, 0.12, CAP * 0.22, 0.0, 360.0, 14), seg((0.04, 0.0), (0.54, CAP))]),
        '&' => g(0.58, vec![arc(0.22, X_H * 0.42, 0.18, X_H * 0.42, 60.0, 360.0, 16), seg((0.16, X_H * 0.65), (0.50, -0.02)), seg((0.36, X_H * 0.3), (0.50, X_H * 0.5))]),
        '\'' => g(0.2, vec![seg((0.1, CAP), (0.08, CAP * 0.72))]),
        '(' => g(0.30, vec![arc(0.34, CAP * 0.4, 0.22, CAP * 0.62, 110.0, 250.0, 16)]),
        ')' => g(0.30, vec![arc(-0.04, CAP * 0.4, 0.22, CAP * 0.62, -70.0, 70.0, 16)]),
        '*' => g(0.42, vec![seg((0.21, X_H * 0.2), (0.21, X_H * 0.95)), seg((0.06, X_H * 0.32), (0.36, X_H * 0.82)), seg((0.36, X_H * 0.32), (0.06, X_H * 0.82))]),
        '+' => g(0.52, vec![seg((0.26, 0.04), (0.26, X_H * 0.86)), seg((0.04, X_H * 0.45), (0.48, X_H * 0.45))]),
        ',' => g(0.24, vec![seg((0.12, 0.02), (0.04, DESC * 0.65))]),
        '-' => g(0.34, vec![seg((0.04, X_H * 0.42), (0.30, X_H * 0.42))]),
        '.' => g(0.22, vec![dot(0.11, -0.0)]),
        '/' => g(0.36, vec![seg((0.02, DESC * 0.5), (0.34, CAP))]),
        ':' => g(0.22, vec![dot(0.11, X_H * 0.65), dot(0.11, 0.0)]),
        ';' => g(0.24, vec![dot(0.11, X_H * 0.65), seg((0.12, 0.02), (0.04, DESC * 0.65))]),
        '<' => g(0.44, vec![seg((0.38, X_H * 0.85), (0.06, X_H * 0.45)), seg((0.06, X_H * 0.45), (0.38, X_H * 0.05))]),
        '=' => g(0.46, vec![seg((0.04, X_H * 0.3), (0.42, X_H * 0.3)), seg((0.04, X_H * 0.65), (0.42, X_H * 0.65))]),
        '>' => g(0.44, vec![seg((0.06, X_H * 0.85), (0.38, X_H * 0.45)), seg((0.38, X_H * 0.45), (0.06, X_H * 0.05))]),
        '?' => g(0.44, vec![arc(0.22, CAP * 0.78, 0.17, CAP * 0.22, 200.0, -40.0, 10), seg((0.3, X_H * 0.62), (0.22, X_H * 0.32)), dot(0.22, -0.0)]),
        '@' => g(0.68, vec![arc(0.34, X_H * 0.5, 0.28, X_H * 0.5, 0.0, 360.0, 22), arc(0.36, X_H * 0.5, 0.12, X_H * 0.32, -60.0, 260.0, 14)]),
        '[' => g(0.26, vec![seg((0.2, CAP), (0.06, CAP)), seg((0.06, CAP), (0.06, DESC * 0.3)), seg((0.06, DESC * 0.3), (0.2, DESC * 0.3))]),
        '\\' => g(0.36, vec![seg((0.02, CAP), (0.34, DESC * 0.5))]),
        ']' => g(0.26, vec![seg((0.06, CAP), (0.2, CAP)), seg((0.2, CAP), (0.2, DESC * 0.3)), seg((0.2, DESC * 0.3), (0.06, DESC * 0.3))]),
        '^' => g(0.40, vec![seg((0.04, X_H * 0.5), (0.2, CAP * 0.95)), seg((0.2, CAP * 0.95), (0.36, X_H * 0.5))]),
        '_' => g(0.44, vec![seg((0.0, DESC * 0.55), (0.44, DESC * 0.55))]),
        '`' => g(0.26, vec![seg((0.06, CAP), (0.18, CAP * 0.74))]),
        '{' => g(0.30, vec![arc(0.28, CAP * 0.85, 0.12, CAP * 0.15, 90.0, 220.0, 8), seg((0.16, CAP * 0.7), (0.16, X_H * 0.55)), seg((0.16, X_H * 0.55), (0.04, X_H * 0.45)), seg((0.04, X_H * 0.45), (0.16, X_H * 0.35)), seg((0.16, X_H * 0.35), (0.16, DESC * 0.5)), arc(0.28, DESC * 0.35, 0.12, CAP * 0.15, 140.0, 270.0, 8)]),
        '|' => g(0.22, vec![seg((0.11, CAP), (0.11, DESC))]),
        '}' => g(0.30, vec![arc(0.02, CAP * 0.85, 0.12, CAP * 0.15, -40.0, 90.0, 8), seg((0.14, CAP * 0.7), (0.14, X_H * 0.55)), seg((0.14, X_H * 0.55), (0.26, X_H * 0.45)), seg((0.26, X_H * 0.45), (0.14, X_H * 0.35)), seg((0.14, X_H * 0.35), (0.14, DESC * 0.5)), arc(0.02, DESC * 0.35, 0.12, CAP * 0.15, -90.0, 40.0, 8)]),
        '~' => g(0.46, vec![poly(&[(0.02, X_H * 0.4), (0.12, X_H * 0.65), (0.22, X_H * 0.4), (0.32, X_H * 0.65), (0.42, X_H * 0.4)])]),
        _ => return None,
    };
    Some(s)
}

fn glyph(c: char) -> Glyph {
    letter(c).unwrap_or_else(|| g(0.5, vec![poly(&[(0.05, 0.0), (0.45, 0.0), (0.45, CAP), (0.05, CAP), (0.05, 0.0)])]))
}

/// Worst kerning pairs for this face: advance adjustment in em, applied between the two characters.
fn kern_pair(a: char, b: char) -> f32 {
    match (a, b) {
        ('A', 'V') | ('A', 'W') | ('A', 'Y') | ('V', 'A') | ('W', 'A') | ('Y', 'A') => -0.06,
        ('F', 'A') | ('P', 'A') | ('L', 'T') | ('L', 'Y') | ('L', 'V') => -0.05,
        ('T', 'o') | ('T', 'a') | ('T', 'e') | ('T', 'r') | ('T', 'y') => -0.08,
        ('W', 'a') | ('W', 'e') | ('W', 'o') | ('V', 'o') | ('V', 'a') => -0.05,
        ('Y', 'o') | ('Y', 'a') | ('Y', 'e') => -0.07,
        ('r', 'o') | ('r', 'a') | ('r', 'e') | ('r', 'y') => -0.02,
        ('f', 'f') | ('f', 'i') => -0.01,
        ('\'', '\'') => -0.02,
        _ => 0.0,
    }
}

/// Where a glyph lives in the atlas (pixels) and its metrics (em).
#[derive(Clone, Copy, Debug)]
pub struct GlyphMetrics {
    pub advance: f32,
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub atlas_w: u32,
    pub atlas_h: u32,
    /// Offset from the pen (baseline, left) to the glyph quad's top-left, in em.
    pub bearing_x: f32,
    pub bearing_y: f32,
}

pub struct Font {
    pub atlas_w: u32,
    pub atlas_h: u32,
    pub atlas: Vec<u8>,
    pub glyphs: HashMap<char, GlyphMetrics>,
    /// Source rasterisation resolution, texels per em: `glyph.atlas_w / px_per_em` is that glyph's width in em
    /// regardless of per-cell pixel rounding (draw.rs uses this directly, so cell sizes never need to be exact
    /// multiples of the em box).
    pub px_per_em: f32,
}

// Texels per em, source resolution. The HUD only ever draws this font at 12-28 px (`hud.rs`'s SIZE_S/M/L); a
// source resolution of 64 (built for scaled/large text that never happens) meant every actual draw minified the
// SDF 2.3x to 5.3x, and thin curved strokes alias away under plain bilinear minification even with mips (found
// by rendering "SCATTER" at 16 px and reading "?CATTER" — the external vfx-ui.md reference's own warning:
// section 2.6 recommends a SEPARATE analytic per-size path for exactly this size range and an SDF path only for
// large/scaled text; I built SDF-only and hit the exact problem the guide predicted). The real fix is that
// second path; lowering the source resolution so minification at our actual sizes is close to 1:1 is the
// pragmatic mitigation that fits the remaining time budget.
const RES: f32 = 34.0;
const CELL_EM_W: f32 = 0.9;
const CELL_EM_H: f32 = ASC - DESC + 0.06;
const SPREAD_TEXELS: f32 = 3.5; // SDF falloff width, texels

fn dist_to_segment(p: P, a: P, b: P) -> f32 {
    let (px, py) = p;
    let (ax, ay) = a;
    let (bx, by) = b;
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 1e-9 { (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (cx, cy) = (ax + dx * t, ay + dy * t);
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// Build the full ASCII 32..126 atlas. Grid-packed: every glyph gets an identical-size cell (simple, no shelf
/// packer needed) sized from `CELL_EM_W`/`CELL_EM_H` at `RES` texels/em.
pub fn build_atlas() -> Font {
    let cols = 12u32;
    let chars: Vec<char> = (FIRST_CHAR..=LAST_CHAR).map(|c| char::from_u32(c).unwrap()).collect();
    let rows = ((chars.len() as u32) + cols - 1) / cols;
    let cell_px_w = (CELL_EM_W * RES).round() as u32;
    let cell_px_h = (CELL_EM_H * RES).round() as u32;
    let atlas_w = cols * cell_px_w;
    let atlas_h = rows * cell_px_h;
    let mut atlas = vec![0u8; (atlas_w * atlas_h) as usize];
    let mut glyphs = HashMap::new();

    for (i, &c) in chars.iter().enumerate() {
        let gl = glyph(c);
        let col = (i as u32) % cols;
        let row = (i as u32) / cols;
        let ox = col * cell_px_w;
        let oy = row * cell_px_h;
        // em -> cell-local pixel: x in [0, CELL_EM_W], y measured from ASC down to DESC (atlas rows top = ASC).
        let to_px = |p: P| -> P { ((p.0 + 0.08) * RES, (ASC - p.1) * RES) };
        let segs: Vec<(P, P)> = gl.strokes.iter().flat_map(|poly| poly.windows(2).map(|w| (to_px(w[0]), to_px(w[1])))).collect();
        if !segs.is_empty() {
            for y in 0..cell_px_h {
                for x in 0..cell_px_w {
                    let p = (x as f32 + 0.5, y as f32 + 0.5);
                    let mut best = f32::MAX;
                    for &(a, b) in &segs {
                        let d = dist_to_segment(p, a, b);
                        if d < best {
                            best = d;
                        }
                    }
                    let signed = best - SW * RES; // negative = inside the stroke
                    let cov = (0.5 - signed / SPREAD_TEXELS).clamp(0.0, 1.0);
                    let idx = ((oy + y) * atlas_w + (ox + x)) as usize;
                    atlas[idx] = (cov * 255.0).round() as u8;
                }
            }
        }
        glyphs.insert(
            c,
            GlyphMetrics { advance: gl.advance, atlas_x: ox, atlas_y: oy, atlas_w: cell_px_w, atlas_h: cell_px_h, bearing_x: -0.08, bearing_y: ASC },
        );
    }
    Font { atlas_w, atlas_h, atlas, glyphs, px_per_em: RES }
}

impl Font {
    /// Build the full ASCII 32..126 SDF atlas (shorthand for `build_atlas`).
    pub fn new() -> Self {
        build_atlas()
    }
    /// Texture data expected by `Renderer::set_ui_font_atlas`: `(width, height, coverage bytes)`.
    pub fn atlas(&self) -> (u32, u32, &[u8]) {
        (self.atlas_w, self.atlas_h, &self.atlas)
    }
    pub fn glyph(&self, c: char) -> GlyphMetrics {
        self.glyphs.get(&c).copied().unwrap_or_else(|| self.glyphs[&' '])
    }
    pub fn kern(&self, a: char, b: char) -> f32 {
        kern_pair(a, b)
    }
    /// Width of `text` set at `size_px` (cap-height-to-pixel scale: 1 em = `size_px` pixels).
    pub fn measure(&self, text: &str, size_px: f32) -> f32 {
        let mut w = 0.0;
        let mut prev: Option<char> = None;
        for c in text.chars() {
            if let Some(p) = prev {
                w += self.kern(p, c);
            }
            w += self.glyph(c).advance;
            prev = Some(c);
        }
        w * size_px
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_full_ascii_range() {
        let f = build_atlas();
        for c in FIRST_CHAR..=LAST_CHAR {
            assert!(f.glyphs.contains_key(&char::from_u32(c).unwrap()), "missing glyph {c}");
        }
    }

    #[test]
    fn digits_are_tabular() {
        let f = build_atlas();
        let w0 = f.glyph('0').advance;
        for d in '1'..='9' {
            assert_eq!(f.glyph(d).advance, w0, "digit {d} advance differs from '0'");
        }
    }

    #[test]
    fn atlas_has_nonzero_coverage_for_visible_glyphs() {
        let f = build_atlas();
        let gm = f.glyph('A');
        let mut any = false;
        for y in 0..gm.atlas_h {
            for x in 0..gm.atlas_w {
                let idx = ((gm.atlas_y + y) * f.atlas_w + (gm.atlas_x + x)) as usize;
                if f.atlas[idx] > 200 {
                    any = true;
                }
            }
        }
        assert!(any, "'A' has no strongly-covered (inside-stroke) texels");
    }

    #[test]
    fn space_is_blank() {
        let f = build_atlas();
        let gm = f.glyph(' ');
        for y in 0..gm.atlas_h {
            for x in 0..gm.atlas_w {
                let idx = ((gm.atlas_y + y) * f.atlas_w + (gm.atlas_x + x)) as usize;
                assert!(f.atlas[idx] < 10);
            }
        }
    }

    #[test]
    fn measure_is_monotonic_in_length() {
        let f = build_atlas();
        assert!(f.measure("HELLO", 16.0) > f.measure("HI", 16.0));
    }

    #[test]
    fn atlas_dimensions_metrics_and_ascii_measure_are_valid() {
        let f = build_atlas();
        assert!(f.atlas_w > 0 && f.atlas_h > 0);
        assert_eq!(f.atlas.len(), (f.atlas_w * f.atlas_h) as usize);
        assert!(f.px_per_em.is_finite() && f.px_per_em > 0.0);
        for c in FIRST_CHAR..=LAST_CHAR {
            let ch = char::from_u32(c).unwrap();
            let gm = f.glyph(ch);
            assert!(gm.advance.is_finite() && gm.advance > 0.0, "bad advance for {ch:?}");
            assert!(gm.bearing_x.is_finite() && gm.bearing_y.is_finite());
            assert!(gm.atlas_w > 0 && gm.atlas_h > 0);
            assert!((gm.atlas_x + gm.atlas_w) <= f.atlas_w && (gm.atlas_y + gm.atlas_h) <= f.atlas_h);
        }
        let all: String = (FIRST_CHAR..=LAST_CHAR).map(|c| char::from_u32(c).unwrap()).collect();
        let w = f.measure(&all, 16.0);
        assert!(w.is_finite() && w > 0.0);
        // Unknown characters fall back to the blank glyph instead of panicking.
        let unknown = f.glyph('\u{2603}');
        assert_eq!(unknown.atlas_w, f.glyph(' ').atlas_w);
        // `Font::new` and `Font::atlas` expose the same atlas as `build_atlas`.
        let made = Font::new();
        let (w, h, bytes) = made.atlas();
        assert_eq!((w, h, bytes.len()), (f.atlas_w, f.atlas_h, f.atlas.len()));
    }
}
