//! `--headless-sim --ticks N [--bot]`: the whole game sim with no GPU and no audio device. Prints the sim's JSON report;
//! exits non-zero (through the error return) when an invariant failed.

use crate::cli::Cli;
use nocturne_procgen::LevelGenParams;

pub fn run(cli: &Cli, ticks: u64, bot: bool) -> Result<(), String> {
    // Geometry and the sim do not depend on texture resolution: generate the smallest set.
    let t0 = std::time::Instant::now();
    let params = LevelGenParams { texture_size: 256, seed: cli.seed.unwrap_or(super::DEFAULT_SEED), ..LevelGenParams::default() };
    let level = nocturne_procgen::generate_level(&params);
    eprintln!("[kestrel] generate_level: {:.2} s", t0.elapsed().as_secs_f32());
    let t1 = std::time::Instant::now();
    let report = kestrel_sim::run_headless(&level, ticks, bot);
    eprintln!("[kestrel] headless sim: {} ticks in {:.2} s ({:.2} ms/tick)", report.ticks, t1.elapsed().as_secs_f32(), t1.elapsed().as_secs_f32() * 1000.0 / report.ticks.max(1) as f32);
    println!("{}", report.json);
    if report.failures.is_empty() {
        Ok(())
    } else {
        for f in &report.failures {
            eprintln!("FAILED: {f}");
        }
        Err(format!("{} invariant failure(s)", report.failures.len()))
    }
}
