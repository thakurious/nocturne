//! load_model: load assets/weapons/mk4_pistol/mk4_pistol.glb, print one JSON line with parts and materials.
//!   nice -n 10 cargo run --release -p kiln_samples --example load_model

fn main() {
    match kiln_samples::load_model::run() {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("load_model failed: {e}");
            std::process::exit(1);
        }
    }
}
