//! audio_offline: render 2 s of a looping tone offline, write a WAV, print one JSON line with peak and RMS.
//!   nice -n 10 cargo run --release -p kiln_samples --example audio_offline

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| kiln_samples::audio_offline::DEFAULT_WAV.to_string());
    match kiln_samples::audio_offline::run(&path) {
        Ok(r) => println!("{}", r.to_json()),
        Err(e) => {
            eprintln!("audio_offline failed: {e}");
            std::process::exit(1);
        }
    }
}
