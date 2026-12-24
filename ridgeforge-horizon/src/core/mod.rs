//! RidgeForge terrain generation core.
//!
//! Stage 1: Seeded, domain-warped continents, oceans, shelves, and variable beaches.
//! Stage 2: Long connected mountain ranges, plateaus, natural branching valleys, and hills.
//! Stage 3: Seamless, deterministic hydraulic & thermal erosion + Normal/Extreme presets + safe spawn.
//! Zero Horizon or external dependencies.

pub mod chunk;
pub mod climate;
pub mod config_file;
pub mod continent;
pub mod erosion;
pub mod landform;
pub mod noise;
pub mod png;
pub mod rivers;
pub mod rng;

pub use chunk::{
    generate_chunk, generate_region_parallel, ChunkHeightmap, ChunkPos, CHUNK_AREA, CHUNK_SIZE,
};
pub use climate::{ClimateGenerator, ClimateSample};
pub use config_file::ConfigError;
pub use continent::{
    Config, ContinentGenerator, LandClass, Preset, TerrainSample, TerrainType, SEA_LEVEL,
    WORLD_MAX_Y, WORLD_MIN_Y,
};
pub use erosion::{ErosionField, MAX_EROSION_CACHE_TILES};
pub use landform::LandformGenerator;
pub use rivers::{
    RiverEdge, RiverNetwork, RiverRegion, RiverSample, RiverTerminus, BORDER_SEAM_BAND, FULL_SPAN,
    HYDRO_DIM, HYDRO_STEP, MAX_RIVER_CACHE_REGIONS, REGION_APRON, REGION_SPAN,
};

/// Top-level generator handle hosting Stages 1–6 over time.
#[derive(Clone, Debug)]
pub struct TerrainGenerator {
    landform: LandformGenerator,
    erosion: ErosionField,
    rivers: RiverNetwork,
    climate: ClimateGenerator,
}

impl TerrainGenerator {
    pub fn new(config: Config) -> Self {
        let climate = ClimateGenerator::new(config.clone());
        Self {
            landform: LandformGenerator::new(config),
            erosion: ErosionField::new(),
            rivers: RiverNetwork::new(),
            climate,
        }
    }

    pub fn from_seed(seed: u64) -> Self {
        Self::new(Config::with_seed(seed))
    }

    pub fn preset(preset: Preset, seed: u64) -> Self {
        Self::new(Config::preset(preset, seed))
    }

    pub fn config(&self) -> &Config {
        self.landform.config()
    }

    pub fn continent(&self) -> &ContinentGenerator {
        self.landform.continent()
    }

    pub fn landform(&self) -> &LandformGenerator {
        &self.landform
    }

    pub fn erosion(&self) -> &ErosionField {
        &self.erosion
    }

    pub fn rivers(&self) -> &RiverNetwork {
        &self.rivers
    }

    pub fn climate(&self) -> &ClimateGenerator {
        &self.climate
    }

    /// Precompute overlapping erosion tiles and watershed regions in parallel.
    pub fn prefetch_region(&self, min_x: i32, min_z: i32, max_x: i32, max_z: i32, threads: usize) {
        self.rivers
            .prefetch_region(&self.landform, min_x, min_z, max_x, max_z, threads);
        self.erosion
            .prefetch_region(&self.landform, min_x, min_z, max_x, max_z, threads);
    }

    /// Inspect final terrain data (Stages 1–5) at `(x, z)`.
    #[inline]
    pub fn sample(&self, x: i32, z: i32) -> TerrainSample {
        let mut s = self.landform.sample(x, z);
        if self.config().erosion_enabled && self.config().erosion_strength > 0.0 {
            let sea = self.config().sea_level as f64;
            let land_mask = noise::smoothstep(sea, sea + 14.0, s.height_f);
            if land_mask > 0.0 {
                let delta = self.erosion.sample_delta(&self.landform, x as f64, z as f64) * land_mask;
                s.erosion = delta;
                s.height_f = (s.height_f + delta).clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64);
                s.height = s.height_f.round() as i32;
            }
        }
        let rs = self.rivers.sample(&self.landform, x, z, s.height_f);
        if rs.bank_carve != 0.0 {
            s.height_f = (s.height_f + rs.bank_carve).clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64);
            s.height = s.height_f.round() as i32;
        }
        s.is_river = rs.is_river;
        s.is_lake = rs.is_lake;
        s.is_waterfall = rs.is_waterfall;
        s.water_surface = rs.water_surface;
        s.river_flow = rs.flow;

        let cs = self.climate.classify(&s);
        s.temperature = cs.temperature;
        s.moisture = cs.moisture;
        s.biome_id = cs.biome_id;
        s
    }

    /// Sample exact 3D biome ID at `(x, y, z)`, including underground `deep_dark`,
    /// `lush_caves`, and `dripstone_caves` so Ancient Cities and cave features spawn.
    #[inline]
    pub fn biome_at_3d(&self, x: i32, y: i32, z: i32) -> &'static str {
        let s = self.sample(x, z);
        self.climate.classify_3d(&s, y)
    }

    /// Find a deterministic, flat, dry, temperate/scenic safe spawn point near `(0, 0)`.
    /// Prefers lush Uttarakhand-style valley meadows, plains, flower forests, and cherry
    /// groves, falling back to any dry flat lowland if needed.
    pub fn find_safe_spawn(&self) -> (i32, i32) {
        let sea = self.config().sea_level;
        let mut fallback: Option<(i32, i32)> = None;
        for radius in (0..=4096).step_by(32) {
            let steps = if radius == 0 { 1 } else { 16 };
            for i in 0..steps {
                let angle = (i as f64 / steps as f64) * std::f64::consts::TAU;
                let x = (radius as f64 * angle.cos()).round() as i32;
                let z = (radius as f64 * angle.sin()).round() as i32;
                let s = self.landform.sample(x, z);
                if s.terrain_type != TerrainType::Plains && s.terrain_type != TerrainType::Valley {
                    continue;
                }
                if s.height < sea + 3 || s.height > sea + 34 {
                    continue;
                }
                // Check local flatness in a 16-block radius.
                let mut flat = true;
                for (dx, dz) in [(16, 0), (-16, 0), (0, 16), (0, -16)] {
                    let n = self.landform.sample(x + dx, z + dz);
                    if n.height <= sea || (n.height - s.height).abs() > 5 {
                        flat = false;
                        break;
                    }
                }
                if !flat {
                    continue;
                }
                if fallback.is_none() {
                    fallback = Some((x, z));
                }
                // Prefer truly inland spawn points away from nearby ocean coastlines
                // so players don't spawn next to an ocean on every seed.
                let mut inland = true;
                for dist in [128, 256] {
                    for (dx, dz) in [
                        (dist, 0),
                        (-dist, 0),
                        (0, dist),
                        (0, -dist),
                        (dist, dist),
                        (-dist, dist),
                        (dist, -dist),
                        (-dist, -dist),
                    ] {
                        if self.landform.sample(x + dx, z + dz).terrain_type.is_ocean() {
                            inland = false;
                            break;
                        }
                    }
                    if !inland {
                        break;
                    }
                }
                if !inland {
                    continue;
                }
                let final_s = self.sample(x, z);
                if final_s.is_river || final_s.is_lake || final_s.height < sea + 2 {
                    continue;
                }
                let cs = self.climate.classify(&final_s);
                if cs.temperature >= -0.05
                    && matches!(
                        cs.biome_id,
                        "minecraft:meadow"
                            | "minecraft:plains"
                            | "minecraft:sunflower_plains"
                            | "minecraft:flower_forest"
                            | "minecraft:cherry_grove"
                            | "minecraft:forest"
                            | "minecraft:birch_forest"
                    )
                {
                    return (x, z);
                }
            }
        }
        fallback.unwrap_or((0, 0))
    }

    /// Generate a single 16×16 chunk heightmap.
    pub fn generate_chunk(&self, cx: i32, cz: i32) -> ChunkHeightmap {
        generate_chunk(&self.landform, &self.erosion, &self.rivers, &self.climate, cx, cz)
    }

    /// Generate a rectangular region of chunks using `threads` workers.
    pub fn generate_region_parallel(
        &self,
        min_cx: i32,
        min_cz: i32,
        width_chunks: usize,
        depth_chunks: usize,
        threads: usize,
    ) -> Vec<ChunkHeightmap> {
        generate_region_parallel(
            &self.landform,
            &self.erosion,
            &self.rivers,
            &self.climate,
            min_cx,
            min_cz,
            width_chunks,
            depth_chunks,
            threads,
        )
    }
}
