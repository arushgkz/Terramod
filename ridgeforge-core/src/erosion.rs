//! Stage 3: Seamless, deterministic hydraulic and thermal erosion.
//!
//! Architecture for ZERO chunk/erosion-tile seams & thread-count independence:
//! - The world is covered by overlapping square erosion tiles whose centers sit
//!   on a `TILE_SPACING = 128` block lattice. Each tile spans `2 * TILE_SPACING`
//!   (`256×256` blocks) sampled on a fast `GRID_STEP = 4` block lattice (`65×65`
//!   height nodes).
//! - Each tile runs a deterministic droplet hydraulic erosion simulation followed
//!   by iterative thermal talus relaxation, seeded solely from `(world_seed, tx, tz)`.
//! - Every world point `(x, z)` lies inside **4 overlapping tiles** whose
//!   smoothstep weights form an exact partition of unity (`sum == 1.0`).
//!   Because every tile's erosion delta is multiplied by its C1 smoothstep weight
//!   (which vanishes smoothly to `0.0` at tile borders), **tile seams are
//!   mathematically impossible** and results are **bit-identical on any thread count**.

use super::continent::Preset;
use super::landform::LandformGenerator;
use super::noise::smoothstep;
use super::rng::{derive_seed, splitmix64};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Distance between neighboring overlapping tile centers (blocks).
pub const TILE_SPACING: i32 = 128;
/// Full width/height of each overlapping tile (blocks).
pub const TILE_SPAN: i32 = TILE_SPACING * 2; // 256 blocks
/// Simulation sample spacing inside each tile (blocks).
pub const GRID_STEP: i32 = 4;
/// Number of height nodes along each axis of a tile (`256 / 4 + 1 = 65`).
pub const GRID_DIM: usize = (TILE_SPAN / GRID_STEP) as usize + 1;

#[inline]
fn next_unit_f64(state: &mut u64) -> f64 {
    *state = splitmix64(*state);
    (*state >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// Precomputed erosion height-delta field for one overlapping tile.
#[derive(Clone, Debug)]
pub struct ErosionTile {
    pub tx: i32,
    pub tz: i32,
    /// Height change (`eroded - base`) in blocks at each `GRID_DIM × GRID_DIM` node.
    deltas: Vec<f32>,
}

impl ErosionTile {
    /// Simulate hydraulic + thermal erosion for tile `(tx, tz)`.
    pub fn compute(landform: &LandformGenerator, tx: i32, tz: i32) -> Self {
        let cfg = landform.config();
        let origin_x = (tx - 1).wrapping_mul(TILE_SPACING);
        let origin_z = (tz - 1).wrapping_mul(TILE_SPACING);

        let mut base = vec![0.0_f64; GRID_DIM * GRID_DIM];
        let mut h = vec![0.0_f64; GRID_DIM * GRID_DIM];

        for gz in 0..GRID_DIM {
            let wz = origin_z + (gz as i32) * GRID_STEP;
            let row = gz * GRID_DIM;
            for gx in 0..GRID_DIM {
                let wx = origin_x + (gx as i32) * GRID_STEP;
                let v = landform.sample_base_height_f(wx as f64, wz as f64);
                base[row + gx] = v;
                h[row + gx] = v;
            }
        }

        if cfg.erosion_enabled && cfg.erosion_strength > 0.0 {
            let extreme = cfg.preset == Preset::Extreme;
            let strength = cfg.erosion_strength.clamp(0.0, 2.5);
            let sea = cfg.sea_level as f64;

            // Deterministic per-tile RNG seeded purely from world seed + tile coords.
            let tile_hash = (tx as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (tz as i64 as u64).rotate_left(31).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let mut rng = derive_seed(cfg.seed, tile_hash ^ 0xE205_1044);

            // 1) Particle hydraulic erosion (rain droplets carving branching gullies
            //    and depositing alluvial fans at slope breaks).
            let droplets = ((if extreme { 2_000.0 } else { 1_100.0 }) * strength.max(0.5)) as usize;
            let inertia = 0.24_f64;
            let gravity = 4.0_f64;
            let evaporate = 0.032_f64;
            let erode_rate = (if extreme { 0.36 } else { 0.24 }) * strength;
            let deposit_rate = 0.26_f64;
            let capacity_mul = if extreme { 3.4 } else { 2.6 };
            let max_steps = 28usize;

            let max_pos = (GRID_DIM - 2) as f64;
            for _ in 0..droplets {
                let mut px = 1.0 + next_unit_f64(&mut rng) * (max_pos - 1.0);
                let mut pz = 1.0 + next_unit_f64(&mut rng) * (max_pos - 1.0);
                let mut dx = 0.0_f64;
                let mut dz = 0.0_f64;
                let mut speed = 1.0_f64;
                let mut water = 1.0_f64;
                let mut sediment = 0.0_f64;

                for _step in 0..max_steps {
                    let ix = px.floor() as usize;
                    let iz = pz.floor() as usize;
                    if ix == 0 || iz == 0 || ix >= GRID_DIM - 1 || iz >= GRID_DIM - 1 {
                        break;
                    }
                    let u = px - ix as f64;
                    let v = pz - iz as f64;
                    let idx00 = iz * GRID_DIM + ix;
                    let h00 = h[idx00];
                    let h10 = h[idx00 + 1];
                    let h01 = h[idx00 + GRID_DIM];
                    let h11 = h[idx00 + GRID_DIM + 1];

                    // Local bilinear height & gradient.
                    let cur_h = (h00 * (1.0 - u) + h10 * u) * (1.0 - v)
                        + (h01 * (1.0 - u) + h11 * u) * v;
                    if cur_h <= sea + 0.5 {
                        break;
                    }
                    let gx = (h10 - h00) * (1.0 - v) + (h11 - h01) * v;
                    let gz = (h01 - h00) * (1.0 - u) + (h11 - h10) * u;

                    dx = dx * inertia - gx * (1.0 - inertia);
                    dz = dz * inertia - gz * (1.0 - inertia);
                    let len = (dx * dx + dz * dz).sqrt();
                    if len < 1e-5 {
                        break;
                    }
                    dx /= len;
                    dz /= len;

                    let nx = px + dx;
                    let nz = pz + dz;
                    if nx < 1.0 || nz < 1.0 || nx >= max_pos || nz >= max_pos {
                        break;
                    }

                    let nix = nx.floor() as usize;
                    let niz = nz.floor() as usize;
                    let nu = nx - nix as f64;
                    let nv = nz - niz as f64;
                    let nidx00 = niz * GRID_DIM + nix;
                    let new_h = (h[nidx00] * (1.0 - nu) + h[nidx00 + 1] * nu) * (1.0 - nv)
                        + (h[nidx00 + GRID_DIM] * (1.0 - nu) + h[nidx00 + GRID_DIM + 1] * nu) * nv;

                    let dh = new_h - cur_h;
                    let capacity = (-dh).max(0.08) * speed * water * capacity_mul;

                    if sediment > capacity || dh > 0.0 {
                        let deposit = if dh > 0.0 {
                            dh.min(sediment)
                        } else {
                            (sediment - capacity) * deposit_rate
                        };
                        sediment -= deposit;
                        h[idx00] += deposit * (1.0 - u) * (1.0 - v);
                        h[idx00 + 1] += deposit * u * (1.0 - v);
                        h[idx00 + GRID_DIM] += deposit * (1.0 - u) * v;
                        h[idx00 + GRID_DIM + 1] += deposit * u * v;
                    } else {
                        let erode = ((capacity - sediment) * erode_rate).min((-dh).max(0.0) * 0.65);
                        sediment += erode;
                        // Slightly soften the erosion footprint across the 2×2 cell.
                        h[idx00] -= erode * (1.0 - u) * (1.0 - v);
                        h[idx00 + 1] -= erode * u * (1.0 - v);
                        h[idx00 + GRID_DIM] -= erode * (1.0 - u) * v;
                        h[idx00 + GRID_DIM + 1] -= erode * u * v;
                    }

                    speed = (speed * speed + (-dh).max(0.0) * gravity).sqrt().clamp(0.4, 6.0);
                    water *= 1.0 - evaporate;
                    px = nx;
                    pz = nz;
                }
            }

            // 2) Iterative thermal erosion (talus relaxation) turning unstable
            //    debris into natural scree aprons while preserving sheer cliff cores.
            let thermal_iters = if extreme { 6 } else { 4 };
            // Talus threshold per GRID_STEP (4 blocks).
            let talus = if extreme { 5.8 } else { 4.2 };
            let talus_rate = 0.28 * strength.min(1.5);
            let mut next_delta = vec![0.0_f64; GRID_DIM * GRID_DIM];

            for _ in 0..thermal_iters {
                next_delta.fill(0.0);
                for gz in 1..(GRID_DIM - 1) {
                    let row = gz * GRID_DIM;
                    for gx in 1..(GRID_DIM - 1) {
                        let idx = row + gx;
                        let ch = h[idx];
                        if ch <= sea + 1.0 {
                            continue;
                        }
                        let neighbors = [idx - 1, idx + 1, idx - GRID_DIM, idx + GRID_DIM];
                        let mut max_diff = 0.0_f64;
                        let mut total_excess = 0.0_f64;
                        let mut diffs = [0.0_f64; 4];
                        for i in 0..4 {
                            let d = ch - h[neighbors[i]];
                            if d > talus {
                                diffs[i] = d - talus;
                                total_excess += diffs[i];
                                if d > max_diff {
                                    max_diff = d;
                                }
                            }
                        }
                        if total_excess > 0.0 {
                            let move_amt = (max_diff - talus) * talus_rate;
                            next_delta[idx] -= move_amt;
                            let inv = move_amt / total_excess;
                            for i in 0..4 {
                                if diffs[i] > 0.0 {
                                    next_delta[neighbors[i]] += diffs[i] * inv;
                                }
                            }
                        }
                    }
                }
                for i in 0..h.len() {
                    h[i] += next_delta[i];
                }
            }
        }

        // Gentle 1-pass smoothing on the erosion delta itself removes high-frequency
        // single-cell droplet noise while preserving carved branching gullies.
        let mut raw_d = vec![0.0_f64; GRID_DIM * GRID_DIM];
        for i in 0..raw_d.len() {
            raw_d[i] = (h[i] - base[i]).clamp(-26.0, 20.0);
        }
        let mut deltas = vec![0.0_f32; GRID_DIM * GRID_DIM];
        for gz in 0..GRID_DIM {
            let z0 = gz.saturating_sub(1);
            let z1 = (gz + 1).min(GRID_DIM - 1);
            for gx in 0..GRID_DIM {
                let x0 = gx.saturating_sub(1);
                let x1 = (gx + 1).min(GRID_DIM - 1);
                let c = raw_d[gz * GRID_DIM + gx] * 4.0;
                let s = raw_d[gz * GRID_DIM + x0]
                    + raw_d[gz * GRID_DIM + x1]
                    + raw_d[z0 * GRID_DIM + gx]
                    + raw_d[z1 * GRID_DIM + gx];
                deltas[gz * GRID_DIM + gx] = ((c + s) * 0.125) as f32;
            }
        }

        Self { tx, tz, deltas }
    }

    /// Uniform cubic B-spline weight kernel (C2-continuous, zero overshoot,
    /// completely eliminates 4×4 bilinear derivative creases on snowy slopes).
    #[inline]
    fn bspline_weights(t: f64) -> [f64; 4] {
        let t2 = t * t;
        let t3 = t2 * t;
        let inv = 1.0 - t;
        let w0 = (inv * inv * inv) * (1.0 / 6.0);
        let w1 = (3.0 * t3 - 6.0 * t2 + 4.0) * (1.0 / 6.0);
        let w2 = (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) * (1.0 / 6.0);
        let w3 = t3 * (1.0 / 6.0);
        [w0, w1, w2, w3]
    }

    /// C2-continuous bicubic B-spline sample of this tile's erosion delta at `(wx, wz)`.
    #[inline]
    pub fn sample_delta(&self, wx: f64, wz: f64) -> f64 {
        let origin_x = ((self.tx - 1).wrapping_mul(TILE_SPACING)) as f64;
        let origin_z = ((self.tz - 1).wrapping_mul(TILE_SPACING)) as f64;
        let lx = ((wx - origin_x) / GRID_STEP as f64).clamp(0.0, (GRID_DIM - 1) as f64);
        let lz = ((wz - origin_z) / GRID_STEP as f64).clamp(0.0, (GRID_DIM - 1) as f64);

        let ix = (lx.floor() as isize).min((GRID_DIM - 2) as isize);
        let iz = (lz.floor() as isize).min((GRID_DIM - 2) as isize);
        let wx4 = Self::bspline_weights(lx - ix as f64);
        let wz4 = Self::bspline_weights(lz - iz as f64);

        let max_i = (GRID_DIM - 1) as isize;
        let mut acc = 0.0_f64;
        for j in 0..4 {
            let gz = (iz + j as isize - 1).clamp(0, max_i) as usize;
            let row = gz * GRID_DIM;
            let mut row_val = 0.0_f64;
            for i in 0..4 {
                let gx = (ix + i as isize - 1).clamp(0, max_i) as usize;
                row_val += self.deltas[row + gx] as f64 * wx4[i];
            }
            acc += row_val * wz4[j];
        }
        acc
    }
}

/// Maximum number of erosion tiles retained in memory (`256 * ~16.5 KB ≈ 4.2 MB`).
pub const MAX_EROSION_CACHE_TILES: usize = 256;

/// Thread-safe, deterministic bounded LRU cache of overlapping erosion tiles.
#[derive(Debug)]
pub struct ErosionField {
    cache: Mutex<ErosionCacheInner>,
}

#[derive(Debug)]
struct ErosionCacheInner {
    map: HashMap<(i32, i32), (u64, Arc<ErosionTile>)>,
    clock: u64,
    max_entries: usize,
}

impl ErosionCacheInner {
    fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::new(),
            clock: 0,
            max_entries: max_entries.max(4),
        }
    }

    fn get(&mut self, key: &(i32, i32)) -> Option<Arc<ErosionTile>> {
        if let Some((stamp, tile)) = self.map.get_mut(key) {
            self.clock = self.clock.wrapping_add(1);
            *stamp = self.clock;
            return Some(Arc::clone(tile));
        }
        None
    }

    fn insert(&mut self, key: (i32, i32), tile: Arc<ErosionTile>) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        self.map.insert(key, (stamp, tile));
        while self.map.len() > self.max_entries {
            if let Some((&oldest_key, _)) = self.map.iter().min_by_key(|(_, (s, _))| *s) {
                self.map.remove(&oldest_key);
            } else {
                break;
            }
        }
    }
}

impl Default for ErosionField {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for ErosionField {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl ErosionField {
    pub fn new() -> Self {
        Self::with_capacity(MAX_EROSION_CACHE_TILES)
    }

    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            cache: Mutex::new(ErosionCacheInner::new(max_entries)),
        }
    }

    pub fn cached_len(&self) -> usize {
        self.cache.lock().unwrap().map.len()
    }

    pub fn clear_cache(&self) {
        self.cache.lock().unwrap().map.clear();
    }

    pub fn get_tile(&self, landform: &LandformGenerator, tx: i32, tz: i32) -> Arc<ErosionTile> {
        if let Some(tile) = self.cache.lock().unwrap().get(&(tx, tz)) {
            return tile;
        }
        let tile = Arc::new(ErosionTile::compute(landform, tx, tz));
        self.cache.lock().unwrap().insert((tx, tz), Arc::clone(&tile));
        tile
    }

    /// Precompute all overlapping tiles required to cover a chunk rectangle in parallel.
    pub fn prefetch_region(
        &self,
        landform: &LandformGenerator,
        min_x: i32,
        min_z: i32,
        max_x: i32,
        max_z: i32,
        threads: usize,
    ) {
        let tx0 = min_x.div_euclid(TILE_SPACING);
        let tz0 = min_z.div_euclid(TILE_SPACING);
        let tx1 = max_x.div_euclid(TILE_SPACING) + 1;
        let tz1 = max_z.div_euclid(TILE_SPACING) + 1;

        let missing: Vec<(i32, i32)> = {
            let guard = self.cache.lock().unwrap();
            let mut list = Vec::new();
            for tz in tz0..=tz1 {
                for tx in tx0..=tx1 {
                    if !guard.map.contains_key(&(tx, tz)) {
                        list.push((tx, tz));
                    }
                }
            }
            list
        };

        if missing.is_empty() {
            return;
        }

        let workers = threads.max(1).min(missing.len());
        let mut computed: Vec<((i32, i32), Arc<ErosionTile>)> = Vec::with_capacity(missing.len());

        if workers == 1 {
            for (tx, tz) in missing {
                computed.push(((tx, tz), Arc::new(ErosionTile::compute(landform, tx, tz))));
            }
        } else {
            let per_worker = (missing.len() + workers - 1) / workers;
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for chunk in missing.chunks(per_worker) {
                    handles.push(scope.spawn(move || {
                        let mut local = Vec::with_capacity(chunk.len());
                        for &(tx, tz) in chunk {
                            local.push(((tx, tz), Arc::new(ErosionTile::compute(landform, tx, tz))));
                        }
                        local
                    }));
                }
                for h in handles {
                    computed.extend(h.join().expect("erosion worker panicked"));
                }
            });
        }

        let mut guard = self.cache.lock().unwrap();
        for (key, tile) in computed {
            if !guard.map.contains_key(&key) {
                guard.insert(key, tile);
            }
        }
    }

    /// Sample the mathematically seam-free blended erosion delta at `(wx, wz)`
    /// by combining the 4 overlapping tiles covering `(wx, wz)` with C1
    /// smoothstep partition-of-unity weights.
    #[inline]
    pub fn sample_delta(&self, landform: &LandformGenerator, wx: f64, wz: f64) -> f64 {
        if !landform.config().erosion_enabled || landform.config().erosion_strength <= 0.0 {
            return 0.0;
        }
        let s = TILE_SPACING as f64;
        let tx = (wx / s).floor() as i32;
        let tz = (wz / s).floor() as i32;

        let u = smoothstep(0.0, 1.0, (wx / s) - tx as f64);
        let v = smoothstep(0.0, 1.0, (wz / s) - tz as f64);

        let (t00, t10, t01, t11) = {
            let mut guard = self.cache.lock().unwrap();
            (
                guard.get(&(tx, tz)),
                guard.get(&(tx + 1, tz)),
                guard.get(&(tx, tz + 1)),
                guard.get(&(tx + 1, tz + 1)),
            )
        };
        let t00 = t00.unwrap_or_else(|| self.get_tile(landform, tx, tz));
        let t10 = t10.unwrap_or_else(|| self.get_tile(landform, tx + 1, tz));
        let t01 = t01.unwrap_or_else(|| self.get_tile(landform, tx, tz + 1));
        let t11 = t11.unwrap_or_else(|| self.get_tile(landform, tx + 1, tz + 1));

        let d00 = t00.sample_delta(wx, wz);
        let d10 = t10.sample_delta(wx, wz);
        let d01 = t01.sample_delta(wx, wz);
        let d11 = t11.sample_delta(wx, wz);

        (d00 * (1.0 - u) + d10 * u) * (1.0 - v) + (d01 * (1.0 - u) + d11 * u) * v
    }

    /// Snapshot the 4 tiles covering a single chunk (lock once per chunk instead of per column).
    pub fn chunk_tiles(&self, landform: &LandformGenerator, min_x: i32, min_z: i32) -> [Arc<ErosionTile>; 4] {
        let tx = min_x.div_euclid(TILE_SPACING);
        let tz = min_z.div_euclid(TILE_SPACING);
        [
            self.get_tile(landform, tx, tz),
            self.get_tile(landform, tx + 1, tz),
            self.get_tile(landform, tx, tz + 1),
            self.get_tile(landform, tx + 1, tz + 1),
        ]
    }

    /// Lock-free bilinear blend using a pre-fetched 2×2 tile quad.
    #[inline]
    pub fn blend_quad(tiles: &[Arc<ErosionTile>; 4], wx: f64, wz: f64) -> f64 {
        let s = TILE_SPACING as f64;
        let tx = tiles[0].tx;
        let tz = tiles[0].tz;
        let u = smoothstep(0.0, 1.0, (wx / s) - tx as f64);
        let v = smoothstep(0.0, 1.0, (wz / s) - tz as f64);

        // Smoothly feather the tile delta using the exact bilinear `wx / s - tx` coordinate.
        let d00 = tiles[0].sample_delta(wx, wz);
        let d10 = tiles[1].sample_delta(wx, wz);
        let d01 = tiles[2].sample_delta(wx, wz);
        let d11 = tiles[3].sample_delta(wx, wz);

        (d00 * (1.0 - u) + d10 * u) * (1.0 - v) + (d01 * (1.0 - u) + d11 * u) * v
    }
}
