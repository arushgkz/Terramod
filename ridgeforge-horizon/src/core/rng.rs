//! Deterministic seeding and spatial hashing utilities.
//!
//! All functions are pure, platform-independent, and allocation-free so the
//! same seed always produces identical terrain across platforms and threads.

/// Mix a 64-bit value using the SplitMix64 finalizer.
#[inline]
pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Derive a deterministic sub-seed from a world seed and a channel salt.
#[inline]
pub fn derive_seed(world_seed: u64, salt: u64) -> u64 {
    splitmix64(world_seed ^ splitmix64(salt))
}

/// Fast, deterministic 2D integer hash returning a well-distributed `u64`.
#[inline]
pub fn hash2(x: i32, z: i32, seed: u64) -> u64 {
    let mut h = seed;
    h ^= (x as i64 as u64).wrapping_mul(0x517C_C1B7_2722_0A95);
    h = h.rotate_left(27);
    h ^= (z as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    splitmix64(h)
}
