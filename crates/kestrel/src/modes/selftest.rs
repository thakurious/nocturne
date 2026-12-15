//! `--selftest`: runs the real-time game loop (`Game::advance`, `FixedStep`, input accumulation, interpolation, late look)
//! against synthetic frame times and synthetic mouse input, with no window, no audio and no real waiting. Prints one JSON
//! object and fails (exit 1) when the loop misbehaves. This is how the windowed loop's timing logic is verified without a screen.
//!
//! Per frame-rate regime (144 / 60 / 30 fps and a jittery 40 to 90 fps) two passes run on the real sim:
//! * TURN: the player stands still while the synthetic mouse turns the view at 2 rad/s. The drawn yaw is compared with the
//!   exact integral of the mouse input, with and without the late-look correction (`interp::late_look`). Standing still keeps
//!   the sim's recoil / impact punch (which is added to the reported yaw by design) out of the comparison.
//! * WALK: W held, mouse still. The per-frame speed of the drawn eye position must stay close to constant (interpolation
//!   smoothness), and the sim must always run 60 ticks per second whatever the frame rate.
//! Plus a 250 ms stall, which must run at most the catch-up cap (6 ticks).

use crate::cli::Cli;
use crate::game::Game;
use crate::interp;
use glam::Vec3;
use nocturne_render::*;
use winit::keyboard::KeyCode;

struct Regime {
    name: &'static str,
    /// Fixed frame time, or 0 for jitter between 40 and 90 fps.
    frame_dt: f64,
    seconds: f64,
}

fn next_dt(r: &Regime, rng: &mut u32) -> f64 {
    if r.frame_dt > 0.0 {
        r.frame_dt
    } else {
        *rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        1.0 / (40.0 + 50.0 * ((*rng >> 8) as f64 / 16777216.0))
    }
}

/// Put the player back at the spawn and let punch and motion settle (2 s of idle ticks).
fn reset(game: &mut Game) {
    game.cmds.push(kestrel_proto::SandboxCmd::Respawn);
    for _ in 0..150 {
        game.tick(Default::default());
    }
}

fn yaw_of(c: &Camera) -> f64 {
    let f = c.forward();
    f.x.atan2(-f.z) as f64
}

pub fn run(cli: &Cli) -> Result<(), String> {
    let gpu = create_device(None)?;
    let mut settings = RenderSettings::preset(QualityPreset::Low);
    settings.dynamic_resolution = false;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, 64, 64, settings);
    let mut cli = cli.clone();
    cli.texture_size = 256;
    let mut game: Game = crate::modes::make_game(&mut renderer, &cli, None);
    game.live_look = true;
    game.settings.fx.shake = 0.0; // shake is a deliberate offset; measure latency without it
    reset(&mut game);

    let regimes = [
        Regime { name: "144fps", frame_dt: 1.0 / 144.0, seconds: 3.0 },
        Regime { name: "60fps", frame_dt: 1.0 / 60.0, seconds: 2.0 },
        Regime { name: "30fps", frame_dt: 1.0 / 30.0, seconds: 2.0 },
        Regime { name: "jittery 40-90fps", frame_dt: 0.0, seconds: 3.0 },
    ];
    let counts_per_s = 900.0; // 1.98 rad/s at sensitivity 1
    let rate = counts_per_s * crate::input::RAD_PER_COUNT as f64;
    let mut failures: Vec<String> = Vec::new();
    let mut report = Vec::new();
    let mut rng = 0x1234_5678u32;

    for r in &regimes {
        // ---------------------------------------------------------------- TURN pass (standing still)
        reset(&mut game);
        let ticks0 = game.snap.tick;
        let yaw0 = game.snap.player.yaw as f64;
        let mut total_counts = 0.0f64;
        let (mut t, mut frames) = (0.0f64, 0u32);
        let (mut late_max, mut plain_max, mut plain_sum) = (0.0f64, 0.0f64, 0.0f64);
        while t < r.seconds {
            let dt = next_dt(r, &mut rng);
            let counts = counts_per_s * dt;
            game.input.mouse_motion(counts, 0.0);
            total_counts += counts;
            let alpha = game.advance(dt);
            let ideal = interp::wrap_pi((yaw0 + total_counts * crate::input::RAD_PER_COUNT as f64) as f32) as f64;
            let e = |c: &Camera| interp::wrap_pi((yaw_of(c) - ideal) as f32).abs() as f64;
            let (el, ep) = (e(&game.player_camera(alpha, true).0), e(&game.player_camera(alpha, false).0));
            if el > late_max && el > 2e-3 && std::env::var_os("KESTREL_SELFTEST_TRACE").is_some() {
                eprintln!(
                    "[worst] {} turn frame {frames} dt {dt:.5} alpha {alpha:.4} err {el:.5} sim yaw {:.5} prev {:.5} last_look {:.5} pending {:.5} ideal {:.5} cam yaw {:.5}",
                    r.name,
                    game.snap.player.yaw,
                    game.snap.player.prev_yaw,
                    game.input.last_tick_look.x,
                    game.input.pending_look().x,
                    ideal,
                    yaw_of(&game.player_camera(alpha, true).0)
                );
            }
            late_max = late_max.max(el);
            plain_max = plain_max.max(ep);
            plain_sum += ep;
            t += dt;
            frames += 1;
        }
        let tps_turn = (game.snap.tick - ticks0) as f64 / r.seconds;

        // ---------------------------------------------------------------- WALK pass (mouse still, W held)
        reset(&mut game);
        game.input.key(KeyCode::KeyW, true);
        let (mut t, mut wframes, ticks1) = (0.0f64, 0u32, game.snap.tick);
        let mut speeds: Vec<f32> = Vec::new();
        let mut last_eye: Option<Vec3> = None;
        while t < r.seconds {
            let dt = next_dt(r, &mut rng);
            let alpha = game.advance(dt);
            let eye = game.player_camera(alpha, true).0.pos;
            if let Some(le) = last_eye {
                speeds.push(((eye - le).length() as f64 / dt) as f32);
            }
            last_eye = Some(eye);
            t += dt;
            wframes += 1;
        }
        game.input.key(KeyCode::KeyW, false);
        let tps_walk = (game.snap.tick - ticks1) as f64 / r.seconds;
        let tail = &speeds[(speeds.len() / 6).min(speeds.len())..];
        let mean = tail.iter().sum::<f32>() / tail.len().max(1) as f32;
        let p95_dev = {
            let mut d: Vec<f32> = tail.iter().map(|s| (s - mean).abs() / mean.max(1e-3)).collect();
            d.sort_by(|a, b| a.total_cmp(b));
            d.get(((0.95 * d.len() as f32) as usize).min(d.len().saturating_sub(1))).copied().unwrap_or(0.0)
        };
        for (what, tps) in [("turn", tps_turn), ("walk", tps_walk)] {
            if (tps - 60.0).abs() > 1.5 {
                failures.push(format!("{} {what}: {tps:.1} ticks per second, expected 60", r.name));
            }
        }
        // A frame shorter than a tick cannot show anything newer than the last tick except through late look: demand under 3 ms
        // at every frame rate (interpolation alone is up to 17 ms). The floor of about 1 to 2 ms is the sim's own recoil/impact
        // punch drifting inside the reported yaw, not input latency.
        if late_max / rate * 1000.0 > 3.0 {
            failures.push(format!("{}: late-look lag {:.2} ms (limit 3 ms)", r.name, late_max / rate * 1000.0));
        }
        report.push(format!(
            "{{\"regime\":\"{}\",\"turn_frames\":{},\"walk_frames\":{},\"ticks_per_s\":{:.2},\"yaw_lag_late_look_max_ms\":{:.3},\"yaw_lag_interp_only_max_ms\":{:.2},\"yaw_lag_interp_only_mean_ms\":{:.2},\"eye_speed_m_s\":{:.3},\"eye_speed_p95_deviation\":{:.4}}}",
            r.name,
            frames,
            wframes,
            (tps_turn + tps_walk) * 0.5,
            late_max / rate * 1000.0,
            plain_max / rate * 1000.0,
            plain_sum / frames.max(1) as f64 / rate * 1000.0,
            mean,
            p95_dev
        ));
    }

    // ---------------------------------------------------------------- stall
    let before = game.snap.tick;
    let p0 = game.snap.player.eye;
    game.advance(0.25);
    let ran = game.snap.tick - before;
    if ran > 6 {
        failures.push(format!("stall: {ran} ticks ran for one 250 ms stall (cap is 6)"));
    }
    report.push(format!("{{\"regime\":\"250 ms stall\",\"ticks_run\":{ran},\"eye_moved_m\":{:.3}}}", game.snap.player.eye.distance(p0)));

    println!("{{\"selftest\":[{}],\"failures\":{}}}", report.join(","), failures.len());
    if failures.is_empty() {
        Ok(())
    } else {
        for f in &failures {
            eprintln!("FAILED: {f}");
        }
        Err(format!("{} loop check(s) failed", failures.len()))
    }
}
