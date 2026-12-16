//! nav_path: build a NavGrid with one wall obstacle, find a path around it, print one JSON line with its length.
//!   nice -n 10 cargo run --release -p nocturne_samples --example nav_path

fn main() {
    match nocturne_samples::nav_path::run() {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("nav_path failed: {e}");
            std::process::exit(1);
        }
    }
}
