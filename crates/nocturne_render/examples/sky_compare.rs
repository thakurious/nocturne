//! Compare the analytic ambient dome (lighting.rs) with the physical sky model (atmosphere.rs), which is what the
//! sky pass draws: luminance at the zenith and horizon, and the light each delivers to the ground.
use glam::Vec3;
use nocturne_render::atmosphere::{sky_radiance, sun_transmittance, SUN_OUTER_KLX};
use nocturne_render::lighting::{dome_radiance, dome_scale, luminance, SkyLight};
use std::f32::consts::PI;

fn dirs() -> Vec<Vec3> {
    (0..256).map(|i| { let y = 1.0 - (2.0 * i as f32 + 1.0) / 256.0; let r = (1.0 - y * y).max(0.0).sqrt(); let a = i as f32 * 2.399_963_1; Vec3::new(r * a.cos(), y, r * a.sin()) }).collect()
}

fn main() {
    println!("hour sun_el | zenith knit: dome phys | horizon(away) knit: dome phys | diffuse horizontal klx: lighting.rs phys | direct on a sun-facing surface klx: lighting.rs phys | direct horizontal / diffuse: lighting.rs phys");
    let w = 4.0 * PI / 256.0;
    for h in [6.5f32, 8.0, 10.0, 13.0, 16.0, 18.0, 18.8] {
        let l = SkyLight::at_time(h);
        let s = dome_scale(&l);
        let away = (Vec3::new(-l.sun_dir.x, 0.0, -l.sun_dir.z).normalize_or_zero() + Vec3::Y * 0.02).normalize();
        let (dz, dh) = (luminance(dome_radiance(&l, Vec3::Y, s)), luminance(dome_radiance(&l, away, s)));
        let (pz, ph) = (luminance(sky_radiance(Vec3::Y, l.sun_dir, 0.0)) * SUN_OUTER_KLX, luminance(sky_radiance(away, l.sun_dir, 0.0)) * SUN_OUTER_KLX);
        let mut e = 0.0;
        for d in dirs() {
            if d.y > 0.0 {
                e += luminance(sky_radiance(d, l.sun_dir, 0.0)) * SUN_OUTER_KLX * d.y * w;
            }
        }
        let direct_phys = luminance(sun_transmittance(l.sun_dir, 0.0)) * SUN_OUTER_KLX;
        let direct_l = luminance(l.sun_illuminance);
        let sy = l.sun_dir.y.max(0.0);
        println!(
            "{h:4.1} {:6.1} | {dz:6.2} {pz:6.2} | {dh:6.2} {ph:6.2} | {:6.2} {e:6.2} | {direct_l:6.1} {direct_phys:6.1} | {:5.2} {:5.2}",
            l.sun_dir.y.asin().to_degrees(), luminance(l.sky_illuminance), direct_l * sy / luminance(l.sky_illuminance), direct_phys * sy / e.max(1e-6)
        );
    }
}
