//! Verify that directories of photogrammetry maps load through `PbrTexturePack`.
//!
//! Usage:
//!   cargo run --release -p nocturne_asset --example pbr_pack_check -- \
//!       [/data/nocturne-scratch/w9-city-b4/pbr] [resolution]

use nocturne_asset::PbrTexturePack;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "/data/nocturne-scratch/w9-city-b4/pbr".to_string()),
    );
    let res: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1024);

    let mut dirs: Vec<PathBuf> = Vec::new();
    match std::fs::read_dir(&root) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                }
            }
        }
        Err(e) => {
            eprintln!("cannot read {}: {e}", root.display());
            std::process::exit(1);
        }
    }
    dirs.sort();
    if dirs.is_empty() {
        eprintln!("no pack directories under {}", root.display());
        std::process::exit(1);
    }
    let mut ok = 0usize;
    for dir in &dirs {
        match PbrTexturePack::load_dir(dir, res) {
            Ok(pack) => {
                ok += 1;
                let (w, h) = pack.dimensions();
                let mean = |tex: &nocturne_core::TextureData| -> [f32; 3] {
                    let mut sum = [0.0f64; 3];
                    let n = (tex.width * tex.height).max(1) as f64;
                    for px in tex.pixels.chunks_exact(4) {
                        for c in 0..3 {
                            sum[c] += px[c] as f64;
                        }
                    }
                    [
                        (sum[0] / n) as f32,
                        (sum[1] / n) as f32,
                        (sum[2] / n) as f32,
                    ]
                };
                let a = mean(&pack.albedo);
                let n = mean(&pack.normal);
                let o = mean(&pack.orm);
                println!(
                    "{}: {w}x{h} albedo_mean [{:.0},{:.0},{:.0}] normal_mean [{:.0},{:.0},{:.0}] orm_mean [{:.0},{:.0},{:.0}] albedo_file={:?} normal_file={:?} packed_file={:?}",
                    dir.file_name().unwrap_or_default().to_string_lossy(),
                    a[0], a[1], a[2], n[0], n[1], n[2], o[0], o[1], o[2],
                    pack.albedo_file, pack.normal_file, pack.packed_file
                );
            }
            Err(e) => {
                eprintln!("{}: FAILED: {e}", dir.display());
                std::process::exit(1);
            }
        }
    }
    println!("verified {ok} PBR packs at {res}x{res}");
}
