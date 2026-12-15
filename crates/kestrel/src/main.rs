//! Kestrel Range: the game binary. Modes (docs/ARCHITECTURE.md 5.6): play, `--capture`, `--bench`, `--headless-sim`,
//! `--list-views`, `--list-scripts`. See `cli::USAGE`.

mod app;
mod assets;
mod camera_fx;
mod cli;
mod freecam;
mod game;
mod input;
mod interp;
mod menu;
mod modes;
mod optic; // W4-W3c
mod probe;
mod prop_models; // W4-W10
mod scene;
mod script;
mod spring;
mod viewmodel;
mod vx9_anim; // W4-W3

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match cli::parse(&args) {
        Ok(c) => c,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("error: {e}\n");
            }
            eprintln!("{}", cli::USAGE);
            std::process::exit(if e.is_empty() { 0 } else { 2 });
        }
    };
    let result = match &cli.mode {
        cli::Mode::ListViews => modes::capture::list_views(&cli),
        cli::Mode::ListScripts => {
            script::list();
            Ok(())
        }
        cli::Mode::SelfTest => modes::selftest::run(&cli),
        cli::Mode::HeadlessSim { ticks, bot } => modes::headless::run(&cli, *ticks, *bot),
        cli::Mode::Capture { views, out, warmup } => modes::capture::run(&cli, views, out, *warmup),
        cli::Mode::Bench { seconds, windowed: false } => modes::bench::run(&cli, *seconds),
        cli::Mode::Bench { seconds: _, windowed: true } => {
            eprintln!("[kestrel] --bench --windowed: not implemented in the shell yet; running the offscreen bench");
            modes::bench::run(&cli, if let cli::Mode::Bench { seconds, .. } = &cli.mode { *seconds } else { 4.0 })
        }
        cli::Mode::Play => app::run(&cli),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
