//! terrain_stream: stream a seeded 5 x 5 km terrain along a short camera path (CPU only) and print one JSON line.
//!   nice -n 10 cargo run --release -p nocturne_samples --example terrain_stream

fn main() {
    match nocturne_samples::terrain_stream::run() {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("terrain_stream failed: {e}");
            std::process::exit(1);
        }
    }
}
