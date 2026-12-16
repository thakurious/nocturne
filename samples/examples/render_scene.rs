//! render_scene (GPU): headless renderer, one mesh + one material, sunlit floor and three objects, PNG output.
//!   flock R/target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example render_scene

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| nocturne_samples::render_scene::DEFAULT_PNG.to_string());
    match nocturne_samples::render_scene::run(&path) {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("render_scene failed: {e}");
            std::process::exit(1);
        }
    }
}
