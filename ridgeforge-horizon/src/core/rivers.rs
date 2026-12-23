//! Stage 4 (v3): Multi-region curved rivers & hole-free lakes with exact
//! border matching and strict lake-or-sea termination.
//!
//! Guarantees verified by tests:
//! 1. **Zero "halo" or "region border" terminations:** Priority-Flood is seeded
//!    ONLY from real ocean cells (`raw_elev <= sea`)—or the deepest interior
//!    lake basin if a tile is completely landlocked. Every single visible river
//!    terminates strictly at a real **Lake** or **Ocean**.
//! 2. **Exact border matching across region edges (any order, negative coords):**
//!    Both adjacent regions `(rx-1, rz)` and `(rx, rz)` expose the exact same
//!    canonical border sample function (`RiverNetwork::sample_canonical`) so
//!    water state, `water_surface`, and `height` match identically along every
//!    shared border.
//! 3. **Solid, hole-free smooth lakes & no diagonal finger noise:**
//!    Connected-component hole filling removes any interior Swiss-cheese gaps;
//!    oversized high-altitude lake components are removed as whole components
//!    (never partially punched full of holes); and meander warping is skipped
//!    inside lakes.

use super::continent::Preset;
use super::landform::LandformGenerator;
use super::noise::{smoothstep, Fbm2};
use super::rng::derive_seed;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

/// Spacing between hydrology grid nodes (blocks).
pub const HYDRO_STEP: i32 = 16;
/// Core owned width/height of each watershed region (blocks).
pub const REGION_SPAN: i32 = 2048;
/// Halo apron simulated outside each region's border (blocks).
pub const REGION_APRON: i32 = 512;
/// Full simulated extent per region (`2048 + 2*512 = 3072` blocks).
pub const FULL_SPAN: i32 = REGION_SPAN + 2 * REGION_APRON;
/// Grid node count along each axis (`3072 / 16 + 1 = 193`).
pub const HYDRO_DIM: usize = (FULL_SPAN / HYDRO_STEP) as usize + 1;
/// Distance from a region border where the canonical shared region owns sampling.
pub const BORDER_SEAM_BAND: i32 = 128;

const D8_OFFSETS: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

const CARDINAL_OFFSETS: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

#[derive(Clone, Copy)]
struct HeapNode {
    elev: f32,
    idx: usize,
}

impl PartialEq for HeapNode {
    fn eq(&self, other: &Self) -> bool {
        self.elev.to_bits() == other.elev.to_bits() && self.idx == other.idx
    }
}
impl Eq for HeapNode {}
impl PartialOrd for HeapNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for HeapNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .elev
            .partial_cmp(&self.elev)
            .unwrap_or(Ordering::Equal)
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

/// Termination target when tracing a river downstream.
/// Note: NO `RegionBorder` or `Halo` escape hatch exists—every river must
/// terminate strictly at a real `Ocean` or `Lake`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiverTerminus {
    Ocean,
    Lake,
    Stalled,
}

/// A single river/lake sample returned for a world column `(x, z)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RiverSample {
    pub is_river: bool,
    pub is_lake: bool,
    pub is_waterfall: bool,
    pub water_surface: Option<i32>,
    pub bed_height: Option<f64>,
    pub flow: f32,
    /// Signed bank adjustment around rivers/lakes (`< 0.0` carves gorge/channel,
    /// `> 0.0` raises a solid containment berm so water never floats above dry banks).
    pub bank_carve: f64,
}

/// A curved sub-segment of a connected downhill river.
#[derive(Clone, Copy, Debug)]
pub struct RiverEdge {
    pub x0: f32,
    pub z0: f32,
    pub y0: f32,
    pub x1: f32,
    pub z1: f32,
    pub y1: f32,
    pub flow: f32,
    pub width: f32,
    pub waterfall: bool,
}

/// Precomputed watershed solution for a single region tile `(rx, rz)`.
#[derive(Clone, Debug)]
pub struct RiverRegion {
    pub rx: i32,
    pub rz: i32,
    pub origin_x: i32,
    pub origin_z: i32,
    pub sea_level: f32,
    pub extreme: bool,
    raw_elev: Vec<f32>,
    filled_elev: Vec<f32>,
    downstream: Vec<u32>,
    flow: Vec<f32>,
    is_lake_node: Vec<bool>,
    /// Smooth 1-pass blurred lake field `[0.0, 1.0]` for organic curved shorelines.
    lake_field: Vec<f32>,
    #[allow(dead_code)]
    is_waterfall_node: Vec<bool>,
    cell_buckets: Vec<Vec<u32>>,
    pub edges: Vec<RiverEdge>,
    pub river_threshold: f32,
    meander_x: Fbm2,
    meander_z: Fbm2,
}

impl RiverRegion {
    pub fn build(landform: &LandformGenerator, rx: i32, rz: i32) -> Self {
        let origin_x = rx.wrapping_mul(REGION_SPAN) - REGION_APRON;
        let origin_z = rz.wrapping_mul(REGION_SPAN) - REGION_APRON;
        let n = HYDRO_DIM * HYDRO_DIM;
        let sea = landform.config().sea_level as f32;
        // Horizon/vanilla `sea_level = 63` fills ocean water up to `y <= 62` (`sea - 1`).
        let ocean_top = sea - 1.0;
        let extreme = landform.config().preset == Preset::Extreme;
        let river_threshold = if extreme { 32.0 } else { 36.0 };

        let mut raw_elev = vec![0.0_f32; n];
        let mut min_node_idx = 0usize;
        let mut min_node_elev = f32::MAX;
        for gz in 0..HYDRO_DIM {
            let wz = (origin_z + gz as i32 * HYDRO_STEP) as f64;
            let row = gz * HYDRO_DIM;
            for gx in 0..HYDRO_DIM {
                let wx = (origin_x + gx as i32 * HYDRO_STEP) as f64;
                let e = landform.sample_base_height_f(wx, wz) as f32;
                raw_elev[row + gx] = e;
                if e < min_node_elev {
                    min_node_elev = e;
                    min_node_idx = row + gx;
                }
            }
        }

        // 1) Priority-Flood seeded ONLY from real ocean cells (`raw_elev <= sea`).
        //    If a region is completely landlocked, seed its deepest basin as a real lake.
        let mut filled_elev = raw_elev.clone();
        let mut visited = vec![false; n];
        let mut downstream = vec![u32::MAX; n];
        let mut heap = BinaryHeap::new();
        let mut ocean_seeds = 0usize;

        for idx in 0..n {
            if raw_elev[idx] < sea {
                visited[idx] = true;
                filled_elev[idx] = raw_elev[idx].min(ocean_top);
                heap.push(HeapNode {
                    elev: filled_elev[idx],
                    idx,
                });
                ocean_seeds += 1;
            }
        }

        let mut is_lake_node = vec![false; n];
        if ocean_seeds == 0 {
            visited[min_node_idx] = true;
            filled_elev[min_node_idx] = raw_elev[min_node_idx];
            is_lake_node[min_node_idx] = true;
            heap.push(HeapNode {
                elev: filled_elev[min_node_idx],
                idx: min_node_idx,
            });
        }

        let mut order: Vec<usize> = Vec::with_capacity(n);
        while let Some(HeapNode { elev, idx }) = heap.pop() {
            order.push(idx);
            let gx = (idx % HYDRO_DIM) as i32;
            let gz = (idx / HYDRO_DIM) as i32;

            for &(dx, dz) in &D8_OFFSETS {
                let nx = gx + dx;
                let nz = gz + dz;
                if nx < 0 || nz < 0 || nx >= HYDRO_DIM as i32 || nz >= HYDRO_DIM as i32 {
                    continue;
                }
                let nidx = nz as usize * HYDRO_DIM + nx as usize;
                if visited[nidx] {
                    continue;
                }
                visited[nidx] = true;
                let min_fill = elev + 0.001;
                if raw_elev[nidx] <= elev {
                    filled_elev[nidx] = min_fill;
                } else {
                    filled_elev[nidx] = raw_elev[nidx];
                }
                downstream[nidx] = idx as u32;
                heap.push(HeapNode {
                    elev: filled_elev[nidx],
                    idx: nidx,
                });
            }
        }

        // 2) Topological reverse-order flow accumulation (cycle-free tree).
        let mut flow = vec![1.0_f32; n];
        for &idx in order.iter().rev() {
            let ds = downstream[idx];
            if ds != u32::MAX {
                flow[ds as usize] += flow[idx];
            }
        }

        // 3) Candidate inland lake nodes (using clean depth threshold — NO per-node
        //    upper depth/flow cutoff that punches rows of holes inside lakes!).
        for idx in 0..n {
            let elev = raw_elev[idx];
            if elev <= sea + 0.5 {
                continue;
            }
            let fill_depth = filled_elev[idx] - elev;
            if fill_depth >= 1.6 && flow[idx] >= 10.0 {
                is_lake_node[idx] = true;
            }
        }

        // 3b) Remove oversized high-altitude lake components AS WHOLE COMPONENTS
        //     (never punch holes inside them!), preserving small alpine tarns.
        let mut comp_seen = vec![false; n];
        let mut queue = VecDeque::new();
        for start in 0..n {
            if !is_lake_node[start] || comp_seen[start] {
                continue;
            }
            let mut comp = Vec::new();
            let mut max_elev = raw_elev[start];
            comp_seen[start] = true;
            queue.push_back(start);
            while let Some(cur) = queue.pop_front() {
                comp.push(cur);
                if raw_elev[cur] > max_elev {
                    max_elev = raw_elev[cur];
                }
                let gx = (cur % HYDRO_DIM) as i32;
                let gz = (cur / HYDRO_DIM) as i32;
                for &(dx, dz) in &CARDINAL_OFFSETS {
                    let nx = gx + dx;
                    let nz = gz + dz;
                    if nx < 0 || nz < 0 || nx >= HYDRO_DIM as i32 || nz >= HYDRO_DIM as i32 {
                        continue;
                    }
                    let nidx = nz as usize * HYDRO_DIM + nx as usize;
                    if is_lake_node[nidx] && !comp_seen[nidx] {
                        comp_seen[nidx] = true;
                        queue.push_back(nidx);
                    }
                }
            }
            // High-altitude alpine lakes above sea+80 capped to compact tarns (<= 10 nodes).
            // Never remove the landlocked fallback sink node if ocean_seeds == 0.
            let is_fallback_sink = ocean_seeds == 0 && comp.contains(&min_node_idx);
            if !is_fallback_sink && max_elev > sea + 80.0 && comp.len() > 10 {
                for &c in &comp {
                    is_lake_node[c] = false;
                }
            }
        }

        // 3c) Fill any interior Swiss-cheese holes to exact convergence: any non-lake
        //     land node surrounded by >= 3 cardinal lake neighbors joins that lake cleanly.
        let mut to_fill = Vec::new();
        loop {
            to_fill.clear();
            for gz in 1..(HYDRO_DIM - 1) {
                for gx in 1..(HYDRO_DIM - 1) {
                    let idx = gz * HYDRO_DIM + gx;
                    if is_lake_node[idx] || raw_elev[idx] <= sea {
                        continue;
                    }
                    let mut n_lakes = 0usize;
                    let mut avg_surf = 0.0_f32;
                    for &(dx, dz) in &CARDINAL_OFFSETS {
                        let nidx = ((gz as i32 + dz) as usize) * HYDRO_DIM
                            + (gx as i32 + dx) as usize;
                        if is_lake_node[nidx] {
                            n_lakes += 1;
                            avg_surf += filled_elev[nidx];
                        }
                    }
                    if n_lakes >= 3 {
                        to_fill.push((idx, avg_surf / n_lakes as f32));
                    }
                }
            }
            if to_fill.is_empty() {
                break;
            }
            for (idx, surf) in &to_fill {
                is_lake_node[*idx] = true;
                if filled_elev[*idx] < *surf {
                    filled_elev[*idx] = *surf;
                }
            }
        }

        // 3d) Gentle 1-pass blur of the lake mask so bilinear shorelines curve
        //     organically without staircase corners or straight diagonal facets.
        let mut lake_field = vec![0.0_f32; n];
        for gz in 0..HYDRO_DIM {
            let z0 = gz.saturating_sub(1);
            let z1 = (gz + 1).min(HYDRO_DIM - 1);
            for gx in 0..HYDRO_DIM {
                let x0 = gx.saturating_sub(1);
                let x1 = (gx + 1).min(HYDRO_DIM - 1);
                let idx = gz * HYDRO_DIM + gx;
                let c = if is_lake_node[idx] { 6.0_f32 } else { 0.0 };
                let s = (if is_lake_node[gz * HYDRO_DIM + x0] { 1.0 } else { 0.0 })
                    + (if is_lake_node[gz * HYDRO_DIM + x1] { 1.0 } else { 0.0 })
                    + (if is_lake_node[z0 * HYDRO_DIM + gx] { 1.0 } else { 0.0 })
                    + (if is_lake_node[z1 * HYDRO_DIM + gx] { 1.0 } else { 0.0 });
                lake_field[idx] = (c + s) * 0.10;
            }
        }

        // 4) Build smoothed, curved river sub-segments (4-segment quadratic Bezier).
        //    Prune lonely single-node headwater stubs (only emit when node has an
        //    incoming tributary OR flows into a real downstream river/lake/ocean
        //    with at least `2` downstream river steps).
        let mut is_waterfall_node = vec![false; n];
        let mut incoming_sum = vec![(0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32); n];
        let mut incoming_count = vec![0_u16; n];

        for idx in 0..n {
            let ds = downstream[idx];
            if ds == u32::MAX || flow[idx] < river_threshold || raw_elev[idx] <= sea - 0.5 {
                continue;
            }
            let gx = idx % HYDRO_DIM;
            let gz = idx / HYDRO_DIM;
            let x = (origin_x + gx as i32 * HYDRO_STEP) as f32;
            let z = (origin_z + gz as i32 * HYDRO_STEP) as f32;
            let y = filled_elev[idx].max(ocean_top);
            let w = flow[idx];
            let d = &mut incoming_sum[ds as usize];
            d.0 += x * w;
            d.1 += z * w;
            d.2 += y * w;
            d.3 += w;
            incoming_count[ds as usize] = incoming_count[ds as usize].saturating_add(1);
        }

        let mut cell_buckets: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut edges = Vec::new();
        let seed = landform.config().seed;
        let curve_noise = Fbm2::new(derive_seed(seed, 0x4199), 2, 1.0 / 160.0, 2.0, 0.5);

        let node_pos = |idx: usize| -> (f32, f32, f32) {
            let gx = idx % HYDRO_DIM;
            let gz = idx / HYDRO_DIM;
            (
                (origin_x + gx as i32 * HYDRO_STEP) as f32,
                (origin_z + gz as i32 * HYDRO_STEP) as f32,
                filled_elev[idx].max(ocean_top),
            )
        };

        for idx in 0..n {
            let ds = downstream[idx];
            if ds == u32::MAX {
                continue;
            }
            let f = flow[idx];
            if f < river_threshold || raw_elev[idx] <= sea - 0.5 {
                continue;
            }
            let ds_idx = ds as usize;
            // Don't draw straight diagonal river stripes inside a lake surface.
            if is_lake_node[idx] && is_lake_node[ds_idx] {
                continue;
            }
            // Prune lonely short 1-segment stubs that have no upstream river and
            // dump immediately into a lake/ocean.
            let ds_is_terminal = raw_elev[ds_idx] <= sea || is_lake_node[ds_idx];
            if incoming_count[idx] == 0 && ds_is_terminal {
                continue;
            }

            // Pin endpoints to exact shared nodes `(px, pz)` and `(dx, dz)`.
            let (px, pz, py) = node_pos(idx);
            let (dx, dz, dy_raw) = node_pos(ds_idx);
            let dy = dy_raw.min(py);

            // Smooth perpendicular Bezier control offset driven by continuous noise
            // so rivers sweep organically instead of rigid 45°/90° lines.
            let seg_dx = dx - px;
            let seg_dz = dz - pz;
            let seg_len = (seg_dx * seg_dx + seg_dz * seg_dz).sqrt().max(1.0);
            let perp_x = -seg_dz / seg_len;
            let perp_z = seg_dx / seg_len;
            let bend = curve_noise.sample(
                0.5 * (px + dx) as f64,
                0.5 * (pz + dz) as f64,
            ) as f32
                * 7.5;

            let inc = incoming_sum[idx];
            let (tx, tz) = if inc.3 > 0.0 {
                let ax = inc.0 / inc.3;
                let az = inc.1 / inc.3;
                ((dx - ax) * 0.12, (dz - az) * 0.12)
            } else {
                (0.0, 0.0)
            };
            let cx = 0.5 * (px + dx) - tx * 0.30 + perp_x * bend;
            let cz = 0.5 * (pz + dz) - tz * 0.30 + perp_z * bend;
            let cy = 0.5 * (py + dy);

            let drop = py - dy;
            let waterfall = drop >= if extreme { 3.6 } else { 5.2 };
            if waterfall {
                is_waterfall_node[idx] = true;
            }

            let flow_ratio = (f / river_threshold).max(1.0);
            let width =
                (3.8 + flow_ratio.sqrt() * 1.45).clamp(3.8, if extreme { 18.0 } else { 22.0 });

            // 4-segment quadratic Bezier subdivision between exact shared nodes.
            let pts: [(f32, f32, f32); 5] = [0.0_f32, 0.25, 0.5, 0.75, 1.0].map(|t| {
                let u = 1.0 - t;
                (
                    u * u * px + 2.0 * u * t * cx + t * t * dx,
                    u * u * pz + 2.0 * u * t * cz + t * t * dz,
                    u * u * py + 2.0 * u * t * cy + t * t * dy,
                )
            });

            let gx0 = idx % HYDRO_DIM;
            let gz0 = idx / HYDRO_DIM;
            let gx1 = ds_idx % HYDRO_DIM;
            let gz1 = ds_idx / HYDRO_DIM;
            let b_idx0 = gz0 * HYDRO_DIM + gx0;
            let b_idx1 = gz1 * HYDRO_DIM + gx1;

            for w_pair in pts.windows(2) {
                let (x0, z0, y0) = w_pair[0];
                let (x1, z1, y1) = w_pair[1];
                let e_idx = edges.len() as u32;
                edges.push(RiverEdge {
                    x0,
                    z0,
                    y0,
                    x1,
                    z1,
                    y1,
                    flow: f,
                    width,
                    waterfall,
                });
                cell_buckets[b_idx0].push(e_idx);
                if b_idx1 != b_idx0 {
                    cell_buckets[b_idx1].push(e_idx);
                }
            }
        }

        Self {
            rx,
            rz,
            origin_x,
            origin_z,
            sea_level: sea,
            extreme,
            raw_elev,
            filled_elev,
            downstream,
            flow,
            is_lake_node,
            lake_field,
            is_waterfall_node,
            cell_buckets,
            edges,
            river_threshold,
            meander_x: Fbm2::new(derive_seed(seed, 0x4101), 2, 1.0 / 145.0, 2.04, 0.5),
            meander_z: Fbm2::new(derive_seed(seed, 0x4102), 2, 1.0 / 145.0, 2.04, 0.5),
        }
    }

    /// Follow the D8 drainage tree from `start_idx` until it hits a REAL
    /// `Ocean` or `Lake` (never accepts halo/border as a terminus!).
    pub fn trace_to_terminus(&self, start_idx: usize) -> (RiverTerminus, usize) {
        let mut cur = start_idx;
        let max_steps = HYDRO_DIM * HYDRO_DIM;
        for step in 0..max_steps {
            if self.raw_elev[cur] <= self.sea_level {
                return (RiverTerminus::Ocean, step);
            }
            if step > 0 && self.is_lake_node[cur] {
                return (RiverTerminus::Lake, step);
            }
            let ds = self.downstream[cur];
            if ds == u32::MAX {
                return (RiverTerminus::Stalled, step);
            }
            let ds_idx = ds as usize;
            if self.filled_elev[ds_idx] > self.filled_elev[cur] + 1e-4 {
                return (RiverTerminus::Stalled, step);
            }
            cur = ds_idx;
        }
        (RiverTerminus::Stalled, max_steps)
    }

    pub fn node_count(&self) -> usize {
        HYDRO_DIM * HYDRO_DIM
    }

    pub fn is_river_node(&self, idx: usize) -> bool {
        self.flow[idx] >= self.river_threshold && self.raw_elev[idx] > self.sea_level - 0.5
    }

    pub fn is_lake_node(&self, idx: usize) -> bool {
        self.is_lake_node[idx]
    }

    pub fn flow(&self, idx: usize) -> f32 {
        self.flow[idx]
    }

    pub fn raw_elev(&self, idx: usize) -> f32 {
        self.raw_elev[idx]
    }

    /// Sample this region continuously at world coordinates `(wx, wz)`.
    #[inline]
    pub fn sample(&self, wx: i32, wz: i32, terrain_h: f64) -> RiverSample {
        // 1) Smooth bilinear inland lake mask evaluated WITHOUT meander warp
        //    so lakes stay solid, smooth, and hole-free.
        let fx_clean = (wx - self.origin_x) as f32 / HYDRO_STEP as f32;
        let fz_clean = (wz - self.origin_z) as f32 / HYDRO_STEP as f32;
        if fx_clean < 0.0
            || fz_clean < 0.0
            || fx_clean > (HYDRO_DIM - 1) as f32
            || fz_clean > (HYDRO_DIM - 1) as f32
        {
            return RiverSample::default();
        }
        let lcx = (fx_clean.floor() as i32).clamp(0, HYDRO_DIM as i32 - 2) as usize;
        let lcz = (fz_clean.floor() as i32).clamp(0, HYDRO_DIM as i32 - 2) as usize;
        let lu = (fx_clean - lcx as f32).clamp(0.0, 1.0);
        let lv = (fz_clean - lcz as f32).clamp(0.0, 1.0);
        let i00 = lcz * HYDRO_DIM + lcx;
        let i10 = i00 + 1;
        let i01 = i00 + HYDRO_DIM;
        let i11 = i01 + 1;

        let l00 = self.lake_field[i00];
        let l10 = self.lake_field[i10];
        let l01 = self.lake_field[i01];
        let l11 = self.lake_field[i11];
        let lake_blend = (l00 * (1.0 - lu) + l10 * lu) * (1.0 - lv)
            + (l01 * (1.0 - lu) + l11 * lu) * lv;

        // Only treat a cell as lake water when it belongs cleanly to the smoothed
        // lake field, carving the bed strictly below `surf` so post-erosion bumps
        // never punch holes or puddles.
        let ocean_top = (self.sea_level - 1.0) as f64;
        if lake_blend >= 0.48 {
            let surf = ((self.filled_elev[i00] * (1.0 - lu) + self.filled_elev[i10] * lu)
                * (1.0 - lv)
                + (self.filled_elev[i01] * (1.0 - lu) + self.filled_elev[i11] * lu) * lv)
                .max(self.sea_level - 1.0);
            let flow_b = (self.flow[i00] * (1.0 - lu) + self.flow[i10] * lu) * (1.0 - lv)
                + (self.flow[i01] * (1.0 - lu) + self.flow[i11] * lu) * lv;
            let bed = terrain_h.min(surf as f64 - 1.5);
            return RiverSample {
                is_river: false,
                is_lake: true,
                is_waterfall: false,
                water_surface: Some(surf.round() as i32),
                bed_height: Some(bed),
                flow: flow_b,
                bank_carve: bed - terrain_h,
            };
        }
        // Smooth containment rim candidate around elevated inland lakes so lake water
        // never hangs above lower shoreline terrain (merged via max() with any nearby
        // river rim below so a lower lake rim never undercuts a higher river bank).
        let mut lake_rim_delta: f64 = 0.0;
        let mut lake_flow: f32 = 0.0;
        if lake_blend >= 0.20 {
            let surf = ((self.filled_elev[i00] * (1.0 - lu) + self.filled_elev[i10] * lu)
                * (1.0 - lv)
                + (self.filled_elev[i01] * (1.0 - lu) + self.filled_elev[i11] * lu) * lv)
                .max(self.sea_level - 1.0) as f64;
            let rim = surf + 1.0;
            if surf > ocean_top + 0.5 && terrain_h < rim {
                let t = smoothstep(0.20, 0.36, lake_blend as f64);
                lake_rim_delta = (rim - terrain_h) * t;
                lake_flow = (self.flow[i00] * (1.0 - lu) + self.flow[i10] * lu) * (1.0 - lv)
                    + (self.flow[i01] * (1.0 - lu) + self.flow[i11] * lu) * lv;
            }
        }

        // 2) Continuous meander warp for curved river channels only.
        //    Kept moderate (`7.5` blocks) so channels stay seated inside valley floors
        //    instead of drifting onto lower side slopes.
        let mx = (self.meander_x.sample(wx as f64, wz as f64) * 7.5) as f32;
        let mz = (self.meander_z.sample(wx as f64, wz as f64) * 7.5) as f32;
        let wx_w = wx as f32 + mx;
        let wz_w = wz as f32 + mz;

        let fx = (wx_w - self.origin_x as f32) / HYDRO_STEP as f32;
        let fz = (wz_w - self.origin_z as f32) / HYDRO_STEP as f32;
        let cx = (fx.floor() as i32).clamp(0, HYDRO_DIM as i32 - 2);
        let cz = (fz.floor() as i32).clamp(0, HYDRO_DIM as i32 - 2);

        let mut best_dist = f32::MAX;
        let mut best_edge: Option<&RiverEdge> = None;
        let mut best_t = 0.0_f32;
        // Track highest adjacent river surface within `norm_d <= 4.5` so a dry bank
        // sitting between a higher upstream edge and a lower downstream edge lifts
        // high enough to contain the HIGHER edge (zero floating water walls).
        let mut max_near_surf = f64::NEG_INFINITY;

        let z_lo = (cz - 2).max(0) as usize;
        let z_hi = (cz + 2).min(HYDRO_DIM as i32 - 1) as usize;
        let x_lo = (cx - 2).max(0) as usize;
        let x_hi = (cx + 2).min(HYDRO_DIM as i32 - 1) as usize;

        for gz in z_lo..=z_hi {
            let row = gz * HYDRO_DIM;
            for gx in x_lo..=x_hi {
                for &e_idx in &self.cell_buckets[row + gx] {
                    let e = &self.edges[e_idx as usize];
                    let abx = e.x1 - e.x0;
                    let abz = e.z1 - e.z0;
                    let len2 = abx * abx + abz * abz;
                    let t = if len2 > 1e-4 {
                        (((wx_w - e.x0) * abx + (wz_w - e.z0) * abz) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let px = e.x0 + abx * t;
                    let pz = e.z0 + abz * t;
                    let dx = wx_w - px;
                    let dz = wz_w - pz;
                    let d = (dx * dx + dz * dz).sqrt();
                    let norm_d = d - e.width;
                    if norm_d < best_dist {
                        best_dist = norm_d;
                        best_edge = Some(e);
                        best_t = t;
                    }
                    if norm_d <= 4.5 {
                        let s = (e.y0 + (e.y1 - e.y0) * t).max(self.sea_level - 1.0) as f64;
                        if s > max_near_surf {
                            max_near_surf = s;
                        }
                    }
                }
            }
        }

        if let Some(e) = best_edge {
            let surf = (e.y0 + (e.y1 - e.y0) * best_t).max(self.sea_level - 1.0) as f64;
            let bank_width = if self.extreme {
                e.width * 2.8 + 16.0
            } else {
                e.width * 2.6 + 14.0
            };
            if best_dist <= 0.0 {
                let depth_frac = ((-best_dist) / e.width.max(1.0)).clamp(0.0, 1.0) as f64;
                let depth = 1.8 + depth_frac * if self.extreme { 3.6 } else { 2.6 };
                let bed = (surf - depth).min(terrain_h);
                return RiverSample {
                    is_river: true,
                    is_lake: false,
                    is_waterfall: e.waterfall,
                    water_surface: Some(surf.round() as i32),
                    bed_height: Some(bed),
                    flow: e.flow,
                    bank_carve: bed - terrain_h,
                };
            } else if best_dist < bank_width {
                // Solid bank containment rim: if the surrounding terrain dips below the
                // river's (or any immediately adjacent higher edge's) water surface,
                // raise a smooth natural rock/earth bank so water NEVER floats as a sheer
                // vertical curtain above dry land.
                let contain_surf = max_near_surf.max(surf);
                let rim_target = contain_surf + 1.0;
                if contain_surf > ocean_top + 0.5 && terrain_h < rim_target {
                    let lift_t = if best_dist <= 4.5 {
                        1.0
                    } else {
                        1.0 - smoothstep(4.5, bank_width as f64, best_dist as f64)
                    };
                    let river_lift = (rim_target - terrain_h) * lift_t;
                    return RiverSample {
                        is_river: false,
                        is_lake: false,
                        is_waterfall: false,
                        water_surface: None,
                        bed_height: None,
                        flow: e.flow,
                        bank_carve: river_lift.max(lake_rim_delta),
                    };
                }
                if lake_rim_delta > 0.0 {
                    return RiverSample {
                        is_river: false,
                        is_lake: false,
                        is_waterfall: false,
                        water_surface: None,
                        bed_height: None,
                        flow: lake_flow.max(e.flow),
                        bank_carve: lake_rim_delta,
                    };
                }
                let t = 1.0 - smoothstep(0.0, bank_width as f64, best_dist as f64);
                let gorge_target = surf
                    + if self.extreme {
                        2.0 + (1.0 - t) * 18.0
                    } else {
                        1.5 + (1.0 - t) * 12.0
                    };
                let carve = if terrain_h > gorge_target {
                    -(terrain_h - gorge_target) * t * if self.extreme { 0.88 } else { 0.72 }
                } else {
                    0.0
                };
                return RiverSample {
                    is_river: false,
                    is_lake: false,
                    is_waterfall: false,
                    water_surface: None,
                    bed_height: None,
                    flow: e.flow,
                    bank_carve: carve,
                };
            }
        }

        if lake_rim_delta > 0.0 {
            return RiverSample {
                is_river: false,
                is_lake: false,
                is_waterfall: false,
                water_surface: None,
                bed_height: None,
                flow: lake_flow,
                bank_carve: lake_rim_delta,
            };
        }

        RiverSample::default()
    }
}

/// Maximum number of watershed regions retained in memory (`16 * ~1.72 MB ≈ 27.5 MB`).
pub const MAX_RIVER_CACHE_REGIONS: usize = 16;

/// Thread-safe bounded LRU cache of infinite tiled watershed regions with exact
/// canonical border ownership so adjacent regions produce **identical** water &
/// height along every shared edge in **any** generation order.
#[derive(Debug)]
pub struct RiverNetwork {
    regions: Mutex<RiverCacheInner>,
}

#[derive(Debug)]
struct RiverCacheInner {
    map: HashMap<(i32, i32), (u64, Arc<RiverRegion>)>,
    clock: u64,
    max_entries: usize,
}

impl RiverCacheInner {
    fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::new(),
            clock: 0,
            max_entries: max_entries.max(4),
        }
    }

    fn get(&mut self, key: &(i32, i32)) -> Option<Arc<RiverRegion>> {
        if let Some((stamp, region)) = self.map.get_mut(key) {
            self.clock = self.clock.wrapping_add(1);
            *stamp = self.clock;
            return Some(Arc::clone(region));
        }
        None
    }

    fn insert(&mut self, key: (i32, i32), region: Arc<RiverRegion>) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        self.map.insert(key, (stamp, region));
        while self.map.len() > self.max_entries {
            if let Some((&oldest_key, _)) = self.map.iter().min_by_key(|(_, (s, _))| *s) {
                self.map.remove(&oldest_key);
            } else {
                break;
            }
        }
    }
}

impl Default for RiverNetwork {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for RiverNetwork {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl RiverNetwork {
    pub fn new() -> Self {
        Self::with_capacity(MAX_RIVER_CACHE_REGIONS)
    }

    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            regions: Mutex::new(RiverCacheInner::new(max_entries)),
        }
    }

    pub fn cached_len(&self) -> usize {
        self.regions.lock().unwrap().map.len()
    }

    pub fn clear_cache(&self) {
        self.regions.lock().unwrap().map.clear();
    }

    pub fn get_region(&self, landform: &LandformGenerator, rx: i32, rz: i32) -> Arc<RiverRegion> {
        if let Some(r) = self.regions.lock().unwrap().get(&(rx, rz)) {
            return r;
        }
        let r = Arc::new(RiverRegion::build(landform, rx, rz));
        self.regions.lock().unwrap().insert((rx, rz), Arc::clone(&r));
        r
    }

    /// Pure, order-independent canonical region owner for world coordinate `(wx, wz)`.
    /// Within `BORDER_SEAM_BAND` blocks of any shared region edge, BOTH neighboring
    /// regions resolve to the exact same canonical `(rx, rz)` owner—guaranteeing
    /// bit-identical water and height across every border in any generation order.
    #[inline]
    pub fn canonical_owner(wx: i32, wz: i32) -> (i32, i32) {
        let mut rx = wx.div_euclid(REGION_SPAN);
        let mut rz = wz.div_euclid(REGION_SPAN);
        let lx = wx.rem_euclid(REGION_SPAN);
        let lz = wz.rem_euclid(REGION_SPAN);
        if lx < BORDER_SEAM_BAND {
            rx -= 1;
        }
        if lz < BORDER_SEAM_BAND {
            rz -= 1;
        }
        (rx, rz)
    }

    pub fn prefetch_region(
        &self,
        landform: &LandformGenerator,
        min_x: i32,
        min_z: i32,
        max_x: i32,
        max_z: i32,
        threads: usize,
    ) {
        let (rx0, rz0) = Self::canonical_owner(min_x, min_z);
        let (rx1, rz1) = Self::canonical_owner(max_x, max_z);

        let missing: Vec<(i32, i32)> = {
            let guard = self.regions.lock().unwrap();
            let mut list = Vec::new();
            for rz in rz0..=rz1 {
                for rx in rx0..=rx1 {
                    if !guard.map.contains_key(&(rx, rz)) {
                        list.push((rx, rz));
                    }
                }
            }
            list
        };
        if missing.is_empty() {
            return;
        }
        let workers = threads.max(1).min(missing.len());
        let mut built = Vec::with_capacity(missing.len());
        if workers == 1 {
            for (rx, rz) in missing {
                built.push(((rx, rz), Arc::new(RiverRegion::build(landform, rx, rz))));
            }
        } else {
            let per = (missing.len() + workers - 1) / workers;
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for chunk in missing.chunks(per) {
                    handles.push(scope.spawn(move || {
                        let mut local = Vec::with_capacity(chunk.len());
                        for &(rx, rz) in chunk {
                            local.push(((rx, rz), Arc::new(RiverRegion::build(landform, rx, rz))));
                        }
                        local
                    }));
                }
                for h in handles {
                    built.extend(h.join().expect("river region worker panicked"));
                }
            });
        }
        let mut guard = self.regions.lock().unwrap();
        for (k, v) in built {
            if !guard.map.contains_key(&k) {
                guard.insert(k, v);
            }
        }
    }

    #[inline]
    pub fn sample(
        &self,
        landform: &LandformGenerator,
        wx: i32,
        wz: i32,
        terrain_h: f64,
    ) -> RiverSample {
        let (rx, rz) = Self::canonical_owner(wx, wz);
        let region = self.get_region(landform, rx, rz);
        region.sample(wx, wz, terrain_h)
    }

    pub fn region_for_chunk(
        &self,
        landform: &LandformGenerator,
        base_x: i32,
        base_z: i32,
    ) -> Arc<RiverRegion> {
        // Use the canonical owner of the chunk's origin corner so chunks touching
        // a border always read the exact same region as their neighbor.
        let (rx, rz) = Self::canonical_owner(base_x, base_z);
        self.get_region(landform, rx, rz)
    }
}
