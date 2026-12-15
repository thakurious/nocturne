//! How much of the imported rifle's 2048 px textures would a 512 px tiling-array layer lose? Down to 512 with the renderer's own
//! box-filter mip chain, back up with bilinear, PSNR against the original (higher = less lost; below about 35 dB is visible softening).
use nocturne_render::resources::{build_mips, resample_square, MipKind};
fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let mut se = 0.0f64;
    let mut n = 0usize;
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        for k in 0..3 {
            let d = p[k] as f64 - q[k] as f64;
            se += d * d;
            n += 1;
        }
    }
    10.0 * (255.0 * 255.0 / (se / n as f64).max(1e-9)).log10()
}
fn main() {
    let dir = std::path::Path::new("assets/weapons/vx9/textures");
    for (name, srgb, kind) in [("vx9_albedo.png", true, MipKind::Srgb), ("vx9_normal.png", false, MipKind::Normal), ("vx9_orm.png", false, MipKind::Linear)] {
        let t = nocturne_asset::load_png_file(&dir.join(name), srgb).unwrap();
        let mips = build_mips(t.pixels.clone(), t.width, kind);
        let small = mips[2].clone(); // 512
        let small_tex = nocturne_core::TextureData { width: 512, height: 512, kind: t.kind, pixels: small };
        let up = resample_square(&small_tex, t.width);
        let mut half = nocturne_core::TextureData { width: 1024, height: 1024, kind: t.kind, pixels: mips[1].clone() };
        let up_half = resample_square(&half, t.width);
        half.width = 1024;
        println!("{name}: {}x{}; PSNR after 512 round trip {:.1} dB, after 1024 round trip {:.1} dB", t.width, t.height, psnr(&t.pixels, &up), psnr(&t.pixels, &up_half));
    }
}
