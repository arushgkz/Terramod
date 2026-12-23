//! Chunk heightmaps and deterministic multithreaded region generation (Stages 1–5).

use super::climate::ClimateGenerator;
use super::continent::{LandClass, TerrainType, WORLD_MAX_Y, WORLD_MIN_Y};
use super::erosion::ErosionField;
use super::landform::LandformGenerator;
use super::noise::smoothstep;
use super::rivers::RiverNetwork;

pub const CHUNK_SIZE: usize = 16;
pub const CHUNK_AREA: usize = CHUNK_SIZE * CHUNK_SIZE;

/// Chunk coordinate pair `(cx, cz)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChunkPos {
    pub cx: i32,
    pub cz: i32,
}

/// Generated heightmap & biome map for a single 16×16 chunk (Stages 1–5).
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkHeightmap {
    pub pos: ChunkPos,
    pub heights: [i32; CHUNK_AREA],
    pub continentalness: [f32; CHUNK_AREA],
    pub ridges: [f32; CHUNK_AREA],
    pub erosion: [f32; CHUNK_AREA],
    pub land_classes: [LandClass; CHUNK_AREA],
    pub terrain_types: [TerrainType; CHUNK_AREA],
    pub has_beach: [bool; CHUNK_AREA],
    pub is_river: [bool; CHUNK_AREA],
    pub is_lake: [bool; CHUNK_AREA],
    pub is_waterfall: [bool; CHUNK_AREA],
    pub water_surface: [i32; CHUNK_AREA],
    pub temperature: [f32; CHUNK_AREA],
    pub moisture: [f32; CHUNK_AREA],
    pub biome_ids: [&'static str; CHUNK_AREA],
}

impl ChunkHeightmap {
    #[inline]
    pub fn index(lx: usize, lz: usize) -> usize {
        debug_assert!(lx < CHUNK_SIZE && lz < CHUNK_SIZE);
        lz * CHUNK_SIZE + lx
    }

    #[inline]
    pub fn height(&self, lx: usize, lz: usize) -> i32 {
        self.heights[Self::index(lx, lz)]
    }

    #[inline]
    pub fn continentalness(&self, lx: usize, lz: usize) -> f32 {
        self.continentalness[Self::index(lx, lz)]
    }

    #[inline]
    pub fn ridge(&self, lx: usize, lz: usize) -> f32 {
        self.ridges[Self::index(lx, lz)]
    }

    #[inline]
    pub fn erosion(&self, lx: usize, lz: usize) -> f32 {
        self.erosion[Self::index(lx, lz)]
    }

    #[inline]
    pub fn land_class(&self, lx: usize, lz: usize) -> LandClass {
        self.land_classes[Self::index(lx, lz)]
    }

    #[inline]
    pub fn terrain_type(&self, lx: usize, lz: usize) -> TerrainType {
        self.terrain_types[Self::index(lx, lz)]
    }

    #[inline]
    pub fn has_beach(&self, lx: usize, lz: usize) -> bool {
        self.has_beach[Self::index(lx, lz)]
    }

    #[inline]
    pub fn is_river(&self, lx: usize, lz: usize) -> bool {
        self.is_river[Self::index(lx, lz)]
    }

    #[inline]
    pub fn is_lake(&self, lx: usize, lz: usize) -> bool {
        self.is_lake[Self::index(lx, lz)]
    }

    #[inline]
    pub fn is_waterfall(&self, lx: usize, lz: usize) -> bool {
        self.is_waterfall[Self::index(lx, lz)]
    }

    #[inline]
    pub fn biome_id(&self, lx: usize, lz: usize) -> &'static str {
        self.biome_ids[Self::index(lx, lz)]
    }
}

/// Generate a single 16×16 chunk deterministically with erosion, rivers, and biomes.
pub fn generate_chunk(
    landform: &LandformGenerator,
    erosion: &ErosionField,
    rivers: &RiverNetwork,
    climate: &ClimateGenerator,
    cx: i32,
    cz: i32,
) -> ChunkHeightmap {
    let base_x = cx.wrapping_mul(CHUNK_SIZE as i32);
    let base_z = cz.wrapping_mul(CHUNK_SIZE as i32);
    let sea_i = landform.config().sea_level;
    let erosion_on = landform.config().erosion_enabled && landform.config().erosion_strength > 0.0;
    let quad = if erosion_on {
        Some(erosion.chunk_tiles(landform, base_x, base_z))
    } else {
        None
    };
    let river_region = rivers.region_for_chunk(landform, base_x, base_z);

    let mut heights = [0i32; CHUNK_AREA];
    let mut continentalness = [0f32; CHUNK_AREA];
    let mut ridges = [0f32; CHUNK_AREA];
    let mut erosion_deltas = [0f32; CHUNK_AREA];
    let mut land_classes = [LandClass::Ocean; CHUNK_AREA];
    let mut terrain_types = [TerrainType::Ocean; CHUNK_AREA];
    let mut has_beach = [false; CHUNK_AREA];
    let mut is_river = [false; CHUNK_AREA];
    let mut is_lake = [false; CHUNK_AREA];
    let mut is_waterfall = [false; CHUNK_AREA];
    let mut water_surface = [i32::MIN; CHUNK_AREA];
    let mut temperature = [0f32; CHUNK_AREA];
    let mut moisture = [0f32; CHUNK_AREA];
    let mut biome_ids = ["minecraft:ocean"; CHUNK_AREA];

    for lz in 0..CHUNK_SIZE {
        let wz = base_z.wrapping_add(lz as i32);
        let row = lz * CHUNK_SIZE;
        for lx in 0..CHUNK_SIZE {
            let wx = base_x.wrapping_add(lx as i32);
            let mut s = landform.sample(wx, wz);
            let delta = if let Some(ref q) = quad {
                ErosionField::blend_quad(q, wx as f64, wz as f64)
            } else {
                0.0
            };
            if delta != 0.0 {
                let land_mask = smoothstep(sea_i as f64, sea_i as f64 + 14.0, s.height_f);
                let applied = delta * land_mask;
                s.erosion = applied;
                s.height_f = (s.height_f + applied).clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64);
                s.height = s.height_f.round() as i32;
            }
            let rs = river_region.sample(wx, wz, s.height_f);
            if rs.bank_carve != 0.0 {
                s.height_f = (s.height_f + rs.bank_carve).clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64);
                s.height = s.height_f.round() as i32;
            }
            s.is_river = rs.is_river;
            s.is_lake = rs.is_lake;
            s.is_waterfall = rs.is_waterfall;
            s.water_surface = rs.water_surface;
            s.river_flow = rs.flow;

            let cs = climate.classify(&s);

            let idx = row + lx;
            heights[idx] = s.height;
            continentalness[idx] = s.continentalness as f32;
            ridges[idx] = s.ridge as f32;
            erosion_deltas[idx] = s.erosion as f32;
            land_classes[idx] = s.land_class;
            terrain_types[idx] = s.terrain_type;
            has_beach[idx] = s.has_beach;
            is_river[idx] = rs.is_river;
            is_lake[idx] = rs.is_lake;
            is_waterfall[idx] = rs.is_waterfall;
            water_surface[idx] = rs.water_surface.unwrap_or(i32::MIN);
            temperature[idx] = cs.temperature;
            moisture[idx] = cs.moisture;
            biome_ids[idx] = cs.biome_id;
        }
    }

    ChunkHeightmap {
        pos: ChunkPos { cx, cz },
        heights,
        continentalness,
        ridges,
        erosion: erosion_deltas,
        land_classes,
        terrain_types,
        has_beach,
        is_river,
        is_lake,
        is_waterfall,
        water_surface,
        temperature,
        moisture,
        biome_ids,
    }
}

/// Generate a rectangular grid of chunks using `threads` worker threads.
#[allow(clippy::too_many_arguments)]
pub fn generate_region_parallel(
    landform: &LandformGenerator,
    erosion: &ErosionField,
    rivers: &RiverNetwork,
    climate: &ClimateGenerator,
    min_cx: i32,
    min_cz: i32,
    width_chunks: usize,
    depth_chunks: usize,
    threads: usize,
) -> Vec<ChunkHeightmap> {
    let total = width_chunks * depth_chunks;
    if total == 0 {
        return Vec::new();
    }

    let min_x = min_cx.wrapping_mul(CHUNK_SIZE as i32);
    let min_z = min_cz.wrapping_mul(CHUNK_SIZE as i32);
    let max_x = min_x.wrapping_add((width_chunks * CHUNK_SIZE) as i32);
    let max_z = min_z.wrapping_add((depth_chunks * CHUNK_SIZE) as i32);
    rivers.prefetch_region(landform, min_x, min_z, max_x, max_z, threads);

    if landform.config().erosion_enabled && landform.config().erosion_strength > 0.0 {
        erosion.prefetch_region(landform, min_x, min_z, max_x, max_z, threads);
    }

    let workers = threads.max(1).min(total);
    if workers == 1 {
        let mut out = Vec::with_capacity(total);
        for dz in 0..depth_chunks {
            for dx in 0..width_chunks {
                out.push(generate_chunk(
                    landform,
                    erosion,
                    rivers,
                    climate,
                    min_cx.wrapping_add(dx as i32),
                    min_cz.wrapping_add(dz as i32),
                ));
            }
        }
        return out;
    }

    let chunk_per_worker = (total + workers - 1) / workers;
    let mut slices: Vec<Vec<ChunkHeightmap>> = Vec::with_capacity(workers);

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for w in 0..workers {
            let start = w * chunk_per_worker;
            if start >= total {
                break;
            }
            let end = (start + chunk_per_worker).min(total);
            handles.push(scope.spawn(move || {
                let mut local = Vec::with_capacity(end - start);
                for idx in start..end {
                    let dz = idx / width_chunks;
                    let dx = idx % width_chunks;
                    local.push(generate_chunk(
                        landform,
                        erosion,
                        rivers,
                        climate,
                        min_cx.wrapping_add(dx as i32),
                        min_cz.wrapping_add(dz as i32),
                    ));
                }
                local
            }));
        }
        for h in handles {
            slices.push(h.join().expect("terrain worker thread panicked"));
        }
    });

    let mut out = Vec::with_capacity(total);
    for mut s in slices {
        out.append(&mut s);
    }
    out
}
