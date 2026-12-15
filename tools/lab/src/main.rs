//! Kestrel Range: game binary. See modules for the pieces; `cli` documents the modes.

mod app;
mod camera;
mod cli;
mod fxscene;
mod input;
mod levelscene;
mod modes;
mod scene;
mod terrainscene; // W5-3c
mod testscene;
mod views;
mod waterscene; // W4-W1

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
        cli::Mode::BcReport => modes::bcreport::run(&cli),
        cli::Mode::Capture { views, out, warmup } => modes::capture::run(&cli, views, out, *warmup),
        cli::Mode::Fx { scenario, out, warmup } => modes::fx::run(&cli, scenario, out, *warmup),
        cli::Mode::Bench { seconds, windowed: false } => modes::bench::run(&cli, *seconds),
        cli::Mode::Bench { seconds, windowed: true } => app::run(&cli, Some(*seconds)),
        cli::Mode::Play => app::run(&cli, None),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
