//! physics_drop: floor + 20 boxes, 300 fixed 60 Hz ticks, prints one JSON line with the final height of each box.
//!   nice -n 10 cargo run --release -p nocturne_samples --example physics_drop

fn main() {
    match nocturne_samples::physics_drop::run() {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("physics_drop failed: {e}");
            std::process::exit(1);
        }
    }
}
