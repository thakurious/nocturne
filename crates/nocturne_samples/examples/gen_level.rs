//! gen_level: generate the procedural level twice with seed 2026, print one JSON line with counts and determinism.
//!   nice -n 10 cargo run --release -p nocturne_samples --example gen_level

fn main() {
    match nocturne_samples::gen_level::run() {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("gen_level failed: {e}");
            std::process::exit(1);
        }
    }
}
