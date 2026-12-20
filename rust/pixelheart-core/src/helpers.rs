#[derive(Clone, Copy, Debug)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn length(self) -> f64 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    #[inline]
    pub fn normalize(&mut self) {
        let l = self.length();
        if l != 0.0 {
            self.x /= l;
            self.y /= l;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    #[inline]
    pub const fn new(r: f64, g: f64, b: f64, a: f64) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        let inv = 1.0 - t;
        Self {
            r: self.r * inv + other.r * t,
            g: self.g * inv + other.g * t,
            b: self.b * inv + other.b * t,
            a: self.a * inv + other.a * t,
        }
    }

    #[inline]
    pub fn mul_clamped(self, f: f64, max: f64) -> Self {
        Self {
            r: (self.r * f).min(max),
            g: (self.g * f).min(max),
            b: (self.b * f).min(max),
            a: (self.a * f).min(max),
        }
    }

    #[inline]
    pub fn equals_u8(self, other: Self) -> bool {
        self.r as u8 == other.r as u8
            && self.g as u8 == other.g as u8
            && self.b as u8 == other.b as u8
            && self.a as u8 == other.a as u8
    }

    #[inline]
    pub fn luminance(self) -> f64 {
        0.2126 * (self.r / 255.0) + 0.7152 * (self.g / 255.0) + 0.0722 * (self.b / 255.0)
    }

    #[inline]
    pub fn to_u8(self) -> [u8; 4] {
        [
            self.r.clamp(0.0, 255.0) as u8,
            self.g.clamp(0.0, 255.0) as u8,
            self.b.clamp(0.0, 255.0) as u8,
            self.a.clamp(0.0, 255.0) as u8,
        ]
    }
}

#[inline]
pub fn lerp_f64(v0: f64, v1: f64, t: f64) -> f64 {
    v0 * (1.0 - t) + v1 * t
}

/// Fast xorshift64* PRNG producing uniform values in [0, 1).
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        let state = if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        };
        // Mix initial seed so small sequential seeds diverge immediately.
        let mut rng = Self { state };
        rng.next_u64();
        rng.next_u64();
        rng
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    #[inline]
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / ((1u64 << 53) as f64))
    }
}
