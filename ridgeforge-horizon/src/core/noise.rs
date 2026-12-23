//! Original deterministic 2D gradient noise, FBM, and domain warping.
//!
//! Uses C2-continuous quintic interpolation (`6t^5 - 15t^4 + 10t^3`) and
//! deterministic 2D unit-circle gradients derived from `hash2`.

use super::rng::{derive_seed, hash2};

/// Quintic fade curve for smooth, C2-continuous interpolation.
#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Precomputed table of 16 evenly spaced unit gradients.
const GRADIENTS: [(f64, f64); 16] = [
    (1.0, 0.0),
    (0.9238795325112867, 0.3826834323650898),
    (0.7071067811865476, 0.7071067811865476),
    (0.3826834323650898, 0.9238795325112867),
    (0.0, 1.0),
    (-0.3826834323650898, 0.9238795323650898),
    (-0.7071067811865476, 0.7071067811865476),
    (-0.9238795325112867, 0.3826834323650898),
    (-1.0, 0.0),
    (-0.9238795325112867, -0.3826834323650898),
    (-0.7071067811865476, -0.7071067811865476),
    (-0.3826834323650898, -0.9238795323650898),
    (0.0, -1.0),
    (0.3826834323650898, -0.9238795323650898),
    (0.7071067811865476, -0.7071067811865476),
    (0.9238795325112867, -0.3826834323650898),
];

/// Sample 2D gradient noise in approximately `[-1.0, 1.0]`.
#[inline]
pub fn gradient2(x: f64, z: f64, seed: u64) -> f64 {
    let x0_f = x.floor();
    let z0_f = z.floor();
    let x0 = x0_f as i32;
    let z0 = z0_f as i32;
    let x1 = x0.wrapping_add(1);
    let z1 = z0.wrapping_add(1);

    let dx = x - x0_f;
    let dz = z - z0_f;
    let u = fade(dx);
    let v = fade(dz);

    let g00 = GRADIENTS[(hash2(x0, z0, seed) & 15) as usize];
    let g10 = GRADIENTS[(hash2(x1, z0, seed) & 15) as usize];
    let g01 = GRADIENTS[(hash2(x0, z1, seed) & 15) as usize];
    let g11 = GRADIENTS[(hash2(x1, z1, seed) & 15) as usize];

    let n00 = g00.0 * dx + g00.1 * dz;
    let n10 = g10.0 * (dx - 1.0) + g10.1 * dz;
    let n01 = g01.0 * dx + g01.1 * (dz - 1.0);
    let n11 = g11.0 * (dx - 1.0) + g11.1 * (dz - 1.0);

    let nx0 = lerp(n00, n10, u);
    let nx1 = lerp(n01, n11, u);
    // Multiply by sqrt(2) so extrema approach [-1, 1].
    (lerp(nx0, nx1, v) * std::f64::consts::SQRT_2).clamp(-1.0, 1.0)
}

/// Multi-octave fractal Brownian motion (FBM) normalized to `[-1.0, 1.0]`.
#[derive(Clone, Debug)]
pub struct Fbm2 {
    octave_seeds: Vec<u64>,
    frequency: f64,
    lacunarity: f64,
    gain: f64,
    inv_norm: f64,
}

impl Fbm2 {
    pub fn new(seed: u64, octaves: usize, frequency: f64, lacunarity: f64, gain: f64) -> Self {
        assert!(octaves > 0, "Fbm2 requires at least 1 octave");
        let mut octave_seeds = Vec::with_capacity(octaves);
        let mut amp = 1.0_f64;
        let mut sum = 0.0_f64;
        for i in 0..octaves {
            octave_seeds.push(derive_seed(seed, 0xF000_0000_u64.wrapping_add(i as u64)));
            sum += amp;
            amp *= gain;
        }
        Self {
            octave_seeds,
            frequency,
            lacunarity,
            gain,
            inv_norm: if sum > 0.0 { 1.0 / sum } else { 1.0 },
        }
    }

    #[inline]
    pub fn sample(&self, x: f64, z: f64) -> f64 {
        let mut freq = self.frequency;
        let mut amp = 1.0_f64;
        let mut acc = 0.0_f64;
        for &s in &self.octave_seeds {
            acc += gradient2(x * freq, z * freq, s) * amp;
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        (acc * self.inv_norm).clamp(-1.0, 1.0)
    }
}

/// Smooth 2D domain warp that displaces coordinates organically.
#[derive(Clone, Debug)]
pub struct DomainWarp2 {
    warp_x: Fbm2,
    warp_z: Fbm2,
    strength: f64,
}

impl DomainWarp2 {
    pub fn new(seed: u64, octaves: usize, frequency: f64, strength: f64) -> Self {
        Self {
            warp_x: Fbm2::new(derive_seed(seed, 0xA1B2_C3D4), octaves, frequency, 2.05, 0.5),
            warp_z: Fbm2::new(derive_seed(seed, 0xD4C3_B2A1), octaves, frequency, 2.05, 0.5),
            strength,
        }
    }

    #[inline]
    pub fn warp(&self, x: f64, z: f64) -> (f64, f64) {
        let dx = self.warp_x.sample(x, z) * self.strength;
        let dz = self.warp_z.sample(x, z) * self.strength;
        (x + dx, z + dz)
    }
}

/// Multi-octave ridged multifractal noise normalized to `[0.0, 1.0]`.
///
/// Peaks occur along zero-crossings of each gradient octave, forming sharp
/// connected crest lines instead of isolated circular blobs.
#[derive(Clone, Debug)]
pub struct Ridged2 {
    octave_seeds: Vec<u64>,
    frequency: f64,
    lacunarity: f64,
    gain: f64,
    inv_norm: f64,
}

impl Ridged2 {
    pub fn new(seed: u64, octaves: usize, frequency: f64, lacunarity: f64, gain: f64) -> Self {
        assert!(octaves > 0, "Ridged2 requires at least 1 octave");
        let mut octave_seeds = Vec::with_capacity(octaves);
        let mut amp = 1.0_f64;
        let mut sum = 0.0_f64;
        for i in 0..octaves {
            octave_seeds.push(derive_seed(seed, 0x7100_0000_u64.wrapping_add(i as u64)));
            sum += amp;
            amp *= gain;
        }
        Self {
            octave_seeds,
            frequency,
            lacunarity,
            gain,
            inv_norm: if sum > 0.0 { 1.0 / sum } else { 1.0 },
        }
    }

    #[inline]
    pub fn sample(&self, x: f64, z: f64) -> f64 {
        let mut freq = self.frequency;
        let mut amp = 1.0_f64;
        let mut weight = 1.0_f64;
        let mut acc = 0.0_f64;
        for &s in &self.octave_seeds {
            let n = gradient2(x * freq, z * freq, s);
            let mut signal = 1.0 - n.abs();
            signal *= signal;
            signal *= weight;
            weight = (signal * 1.85).clamp(0.15, 1.0);
            acc += signal * amp;
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        (acc * self.inv_norm).clamp(0.0, 1.0)
    }
}

/// Smoothstep helper clamping `x` into `[edge0, edge1]`.
#[inline]
pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smooth terraced step function for plateaus and mesa benches.
#[inline]
pub fn smooth_terrace(x: f64, steps: f64, sharpness: f64) -> f64 {
    let scaled = x * steps;
    let base = scaled.floor();
    let frac = scaled - base;
    let half = (0.5 - (frac - 0.5).abs()).clamp(0.0, 0.5) * 2.0;
    let blend = if frac < 0.5 {
        0.5 * half.powf(sharpness)
    } else {
        1.0 - 0.5 * half.powf(sharpness)
    };
    (base + blend) / steps
}

/// C1-continuous smooth minimum (polynomial) with smoothing radius `k`.
#[inline]
pub fn smooth_min(a: f64, b: f64, k: f64) -> f64 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b * (1.0 - h) + a * h - k * h * (1.0 - h)
}

/// C1-continuous smooth maximum (polynomial) with smoothing radius `k`.
#[inline]
pub fn smooth_max(a: f64, b: f64, k: f64) -> f64 {
    -smooth_min(-a, -b, k)
}

/// 12 edge-midpoint unit-ish gradients for fast, seam-free 3D gradient noise.
const GRADIENTS_3D: [(f64, f64, f64); 12] = [
    (1.0, 1.0, 0.0),
    (-1.0, 1.0, 0.0),
    (1.0, -1.0, 0.0),
    (-1.0, -1.0, 0.0),
    (1.0, 0.0, 1.0),
    (-1.0, 0.0, 1.0),
    (1.0, 0.0, -1.0),
    (-1.0, 0.0, -1.0),
    (0.0, 1.0, 1.0),
    (0.0, -1.0, 1.0),
    (0.0, 1.0, -1.0),
    (0.0, -1.0, -1.0),
];

/// Deterministic 3D gradient noise in approximately `[-1.0, 1.0]`.
/// Used for large underground cheese caverns (Deep Dark, Lush Caves, Dripstone Caves)
/// with zero chunk seams.
#[inline]
pub fn gradient3(x: f64, y: f64, z: f64, seed: u64) -> f64 {
    let x0_f = x.floor();
    let y0_f = y.floor();
    let z0_f = z.floor();
    let x0 = x0_f as i32;
    let y0 = y0_f as i32;
    let z0 = z0_f as i32;
    let x1 = x0.wrapping_add(1);
    let y1 = y0.wrapping_add(1);
    let z1 = z0.wrapping_add(1);

    let dx = x - x0_f;
    let dy = y - y0_f;
    let dz = z - z0_f;
    let u = fade(dx);
    let v = fade(dy);
    let w = fade(dz);

    let h = |ix: i32, iy: i32, iz: i32| -> (f64, f64, f64) {
        let key = hash2(ix, iz, derive_seed(seed, iy as i64 as u64));
        GRADIENTS_3D[(key % 12) as usize]
    };

    let dot = |g: (f64, f64, f64), ax: f64, ay: f64, az: f64| -> f64 {
        g.0 * ax + g.1 * ay + g.2 * az
    };

    let n000 = dot(h(x0, y0, z0), dx, dy, dz);
    let n100 = dot(h(x1, y0, z0), dx - 1.0, dy, dz);
    let n010 = dot(h(x0, y1, z0), dx, dy - 1.0, dz);
    let n110 = dot(h(x1, y1, z0), dx - 1.0, dy - 1.0, dz);
    let n001 = dot(h(x0, y0, z1), dx, dy, dz - 1.0);
    let n101 = dot(h(x1, y0, z1), dx - 1.0, dy, dz - 1.0);
    let n011 = dot(h(x0, y1, z1), dx, dy - 1.0, dz - 1.0);
    let n111 = dot(h(x1, y1, z1), dx - 1.0, dy - 1.0, dz - 1.0);

    let nx00 = lerp(n000, n100, u);
    let nx10 = lerp(n010, n110, u);
    let nx01 = lerp(n001, n101, u);
    let nx11 = lerp(n011, n111, u);
    let nxy0 = lerp(nx00, nx10, v);
    let nxy1 = lerp(nx01, nx11, v);
    lerp(nxy0, nxy1, w).clamp(-1.0, 1.0)
}
