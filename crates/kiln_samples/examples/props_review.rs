//! props_review: render every imported prop for review, one JSON line per prop then a summary.
//!   flock R/target/gpu.lock nice -n 10 cargo run --release -p kiln_samples --example props_review

fn main() {
    match kiln_samples::props_review::run() {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
        }
        Err(e) => {
            eprintln!("props_review failed: {e}");
            std::process::exit(1);
        }
    }
}
