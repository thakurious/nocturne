//! White, pink (Paul Kellet economy filter) and brown noise generators with their own tiny PRNG.

#[derive(Clone, Debug)]
pub struct White {
    s: u64,
}

impl White {
    pub fn new(seed: u64) -> Self {
        let mut w = Self { s: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03 };
        for _ in 0..4 {
            w.next_u32();
        }
        w
    }
    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        // splitmix64 step: fast, good enough statistically for audio noise.
        self.s = self.s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) as u32
    }
    /// Uniform in [-1, 1).
    #[inline]
    pub fn tick(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0
    }
    /// Uniform in [0, 1).
    #[inline]
    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

#[derive(Clone, Debug)]
pub struct Pink {
    w: White,
    b0: f32,
    b1: f32,
    b2: f32,
}

impl Pink {
    pub fn new(seed: u64) -> Self {
        Self { w: White::new(seed), b0: 0.0, b1: 0.0, b2: 0.0 }
    }
    /// Roughly unit-RMS-ish pink noise (-3 dB/oct).
    #[inline]
    pub fn tick(&mut self) -> f32 {
        let x = self.w.tick();
        self.b0 = 0.99765 * self.b0 + x * 0.0990460;
        self.b1 = 0.96300 * self.b1 + x * 0.2965164;
        self.b2 = 0.57000 * self.b2 + x * 1.0526913;
        (self.b0 + self.b1 + self.b2 + x * 0.1848) * 0.35
    }
}

#[derive(Clone, Debug)]
pub struct Brown {
    w: White,
    y: f32,
}

impl Brown {
    pub fn new(seed: u64) -> Self {
        Self { w: White::new(seed), y: 0.0 }
    }
    /// Brown (-6 dB/oct) noise via leaky integration, scaled to be comparable in level to white.
    #[inline]
    pub fn tick(&mut self) -> f32 {
        self.y = (self.y + 0.04 * self.w.tick()) / 1.04;
        self.y * 3.5
    }
}
