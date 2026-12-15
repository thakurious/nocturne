//! Deterministic PCG32 random numbers. Every system that needs randomness takes a seed;
//! the same seed must always produce the same world, sounds and encounters.

use glam::{Vec2, Vec3};

#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
    inc: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut r = Self { state: 0, inc: (seed << 1) | 1 };
        r.next_u32();
        r.state = r.state.wrapping_add(splitmix64(seed));
        r.next_u32();
        r
    }
    /// Derive an independent stream (e.g. one per chunk / per entity) without disturbing this one.
    pub fn fork(&self, salt: u64) -> Rng {
        Rng::new(splitmix64(self.state ^ splitmix64(salt)))
    }
    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(6364136223846793005).wrapping_add(self.inc);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }
    pub fn next_u64(&mut self) -> u64 {
        ((self.next_u32() as u64) << 32) | self.next_u32() as u64
    }
    /// Uniform in [0, 1).
    pub fn f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
    /// Uniform in [lo, hi).
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
    /// Uniform integer in [lo, hi) (hi > lo).
    pub fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next_u32() % (hi - lo).max(1))
    }
    pub fn index(&mut self, len: usize) -> usize {
        (self.next_u32() as usize) % len.max(1)
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.f32() < p
    }
    /// Approximately normal(0, 1) (sum of uniforms).
    pub fn gauss(&mut self) -> f32 {
        (self.f32() + self.f32() + self.f32() + self.f32() - 2.0) * 1.7320508
    }
    pub fn unit_circle(&mut self) -> Vec2 {
        let a = self.f32() * std::f32::consts::TAU;
        Vec2::new(a.cos(), a.sin())
    }
    pub fn in_circle(&mut self) -> Vec2 {
        self.unit_circle() * self.f32().sqrt()
    }
    pub fn unit_sphere(&mut self) -> Vec3 {
        let z = self.range(-1.0, 1.0);
        let a = self.f32() * std::f32::consts::TAU;
        let r = (1.0 - z * z).max(0.0).sqrt();
        Vec3::new(r * a.cos(), r * a.sin(), z)
    }
    pub fn in_sphere(&mut self) -> Vec3 {
        self.unit_sphere() * self.f32().cbrt()
    }
}

pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E3779B97F4A7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB);
    x ^ (x >> 31)
}

/// Stateless integer hash → [0,1). Handy for per-cell / per-instance variation.
pub fn hash01(a: u32, b: u32, seed: u32) -> f32 {
    let h = splitmix64(((a as u64) << 32 | b as u64) ^ ((seed as u64) << 17));
    (h >> 40) as f32 * (1.0 / 16_777_216.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_bounded() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..1000 {
            let (x, y) = (a.f32(), b.f32());
            assert_eq!(x, y);
            assert!((0.0..1.0).contains(&x));
        }
        let mut c = Rng::new(43);
        assert_ne!(a.next_u32(), c.next_u32());
    }
}
