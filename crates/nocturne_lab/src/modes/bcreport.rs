//! `--bc-report`: no GPU. Generates the level's materials, compresses every map the way the renderer does and prints
//! per-map quality (PSNR per channel, angular error for normals), encode time and cache behaviour.
//! Used to justify the channel layout and the PSNR thresholds in `nocturne_render::bcn`'s tests.

use crate::cli::Cli;
use glam::Vec3;
use nocturne_procgen::LevelGenParams;
use nocturne_render::bcn::{self, BcFormat, CacheStats, MapKind};
use nocturne_render::resources::resample_square;
use std::time::Instant;

fn mse_channel(a: &[u8], b: &[u8], c: usize) -> f64 {
    let mut se = 0.0;
    for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let d = pa[c] as f64 - pb[c] as f64;
        se += d * d;
    }
    se / (a.len() / 4) as f64
}
fn psnr(mse: f64) -> f64 {
    if mse <= 1e-9 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() }
}

fn normal_of(p: &[u8]) -> Vec3 {
    Vec3::new(p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0, p[2] as f32 / 127.5 - 1.0).normalize_or_zero()
}

pub fn run(cli: &Cli) -> Result<(), String> {
    let t0 = Instant::now();
    let level = nocturne_procgen::generate_level(&LevelGenParams { texture_size: cli.texture_size, ..LevelGenParams::default() });
    println!("generate_level: {:.2} s, {} materials, tex {}", t0.elapsed().as_secs_f32(), level.materials.len(), cli.texture_size);
    let threads = bcn::worker_threads();
    let size = level.materials[0].albedo.width.max(level.materials[0].albedo.height).next_power_of_two().clamp(4, 2048);
    println!("threads {threads}, base size {size}");
    println!("{:<22} {:>9} {:>8} {:>8} | {:>7} {:>7} {:>7} {:>7} | {:>8} {:>8} {:>8}", "material", "albedo dB", "alb(all)", "", "AO dB", "rough", "metal", "height", "N mean°", "N p99°", "N max°");

    let (mut enc_secs, mut agg) = (0.0f64, [f64::MAX; 6]);
    let mut sums = [0.0f64; 6];
    let mut n_mat = 0;
    let mut worst_n = 0.0f32;
    let mut mean_n_sum = 0.0f64;
    let mut bases = Vec::new();
    for m in &level.materials {
        let a = resample_square(&m.albedo, size);
        let n = resample_square(&m.normal, size);
        let o = resample_square(&m.orm, size);
        let t = Instant::now();
        let ca = bcn::compress_chain(MapKind::Albedo, &a, size, threads);
        let cn = bcn::compress_chain(MapKind::Normal, &n, size, threads);
        let co = bcn::compress_chain(MapKind::Linear4, &o, size, threads);
        enc_secs += t.elapsed().as_secs_f64();
        let da = bcn::decode_level(BcFormat::Bc7, &ca.levels[0], size, size);
        let dn = bcn::decode_level(BcFormat::Bc5, &cn.levels[0], size, size);
        let d_o = bcn::decode_level(BcFormat::Bc7, &co.levels[0], size, size);
        let alb = psnr((0..3).map(|c| mse_channel(&a, &da, c)).sum::<f64>() / 3.0);
        // All mip levels together (mips regenerated the same way the encoder saw them).
        let mips = bcn::mip_chain(&a, size, MapKind::Albedo);
        let mut mse_all = 0.0;
        let mut weight = 0.0;
        for (i, lvl) in mips.iter().enumerate() {
            let s = (size >> i).max(1);
            let d = bcn::decode_level(BcFormat::Bc7, &ca.levels[i], s, s);
            let px = (s * s) as f64;
            mse_all += px * (0..3).map(|c| mse_channel(lvl, &d, c)).sum::<f64>() / 3.0;
            weight += px;
        }
        let alb_all = psnr(mse_all / weight);
        let ch: Vec<f64> = (0..4).map(|c| psnr(mse_channel(&o, &d_o, c))).collect();
        let mut degs: Vec<f32> = Vec::with_capacity((size * size) as usize);
        for (p, q) in n.chunks_exact(4).zip(dn.chunks_exact(4)) {
            let (x, y) = (q[0] as f32 / 127.5 - 1.0, q[1] as f32 / 127.5 - 1.0);
            let r = Vec3::new(x, y, (1.0 - x * x - y * y).max(0.0).sqrt()).normalize_or_zero();
            degs.push(normal_of(p).dot(r).clamp(-1.0, 1.0).acos().to_degrees());
        }
        degs.sort_by(|a, b| a.total_cmp(b));
        let mean = degs.iter().sum::<f32>() / degs.len() as f32;
        let p99 = degs[(degs.len() as f32 * 0.99) as usize];
        let max = *degs.last().unwrap();
        println!("{:<22} {:>9.2} {:>8.2} {:>8} | {:>7.2} {:>7.2} {:>7.2} {:>7.2} | {:>8.3} {:>8.3} {:>8.3}", m.name, alb, alb_all, "", ch[0], ch[1], ch[2], ch[3], mean, p99, max);
        let vals = [alb, alb_all, ch[0], ch[1], ch[2], ch[3]];
        for k in 0..6 {
            agg[k] = agg[k].min(vals[k]);
            sums[k] += vals[k];
        }
        n_mat += 1;
        worst_n = worst_n.max(max);
        mean_n_sum += mean as f64;
        bases.push((a, n, o));
    }
    // Timing split on the first material (single thread, level 0 only): mip chains vs block encoders.
    {
        let (a, n, o) = &bases[bases.len().min(4) - 1];
        let t = Instant::now();
        let _ = bcn::mip_chain(a, size, MapKind::Albedo);
        let t_mip = t.elapsed().as_secs_f64();
        let blocks = ((size / 4) * (size / 4)) as f64;
        let mut line = format!("timing (1 thread, level 0, {} blocks): mip chain {:.0} ms |", blocks as u64, t_mip * 1e3);
        for (name, kind, data) in [("BC7 albedo", MapKind::Albedo, a), ("BC5 normal", MapKind::Normal, n), ("BC7 orm+h", MapKind::Linear4, o)] {
            let t = Instant::now();
            let _ = bcn::encode_level(kind, data, size, size, 1);
            let dt = t.elapsed().as_secs_f64();
            line += &format!(" {} {:.0} ms ({:.2} us/block) |", name, dt * 1e3, dt * 1e6 / blocks);
        }
        println!("{line}");
    }
    let nm = n_mat as f64;
    println!("---- min over materials:  albedo {:.2}  albedo(all mips) {:.2}  AO {:.2}  rough {:.2}  metal {:.2}  height {:.2}  | worst normal {:.3}°", agg[0], agg[1], agg[2], agg[3], agg[4], agg[5], worst_n);
    println!("---- mean over materials: albedo {:.2}  albedo(all mips) {:.2}  AO {:.2}  rough {:.2}  metal {:.2}  height {:.2}  | mean normal {:.3}°", sums[0] / nm, sums[1] / nm, sums[2] / nm, sums[3] / nm, sums[4] / nm, sums[5] / nm, mean_n_sum / nm);
    println!("encode (3 maps x all mips x {} materials): {:.2} s on {} threads = {:.3} s/material", n_mat, enc_secs, threads, enc_secs / nm);

    // Cache: first pass populates (or hits when already warm), second pass must be all hits.
    for pass in 0..2 {
        let t = Instant::now();
        let mut st = CacheStats::default();
        for (a, n, o) in &bases {
            let _ = bcn::compress_cached(MapKind::Albedo, a, size, threads, &mut st);
            let _ = bcn::compress_cached(MapKind::Normal, n, size, threads, &mut st);
            let _ = bcn::compress_cached(MapKind::Linear4, o, size, threads, &mut st);
        }
        println!("cache pass {}: {:.2} s, {} hits, {} misses", pass + 1, t.elapsed().as_secs_f32(), st.hits, st.misses);
    }
    let bytes: usize = bases.len() * (bcn::level_bytes(BcFormat::Bc7, size, size) * 2 + bcn::level_bytes(BcFormat::Bc5, size, size)) * 4 / 3;
    let plain = bases.len() * (size * size * 4) as usize * 3 * 4 / 3;
    println!("per-material compressed ~{:.2} MB vs RGBA8 {:.2} MB (x{:.2})", bytes as f64 / bases.len() as f64 / 1e6, plain as f64 / bases.len() as f64 / 1e6, plain as f64 / bytes as f64);
    Ok(())
}
