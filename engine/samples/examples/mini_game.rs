//! mini_game (GPU): 180 fixed 60 Hz ticks of physics + scripted input, one PNG every 60 ticks.
//!   flock R/target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example mini_game

fn main() {
    let out_dir = std::env::args().nth(1).unwrap_or_else(|| nocturne_samples::mini_game::DEFAULT_OUT_DIR.to_string());
    match nocturne_samples::mini_game::run(&out_dir) {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("mini_game failed: {e}");
            std::process::exit(1);
        }
    }
}
