//! RidgeForge native Horizon adapter.
//!
//! Uses ONLY Horizon's official `ChunkGenerator` API (`register_chunk_generator` +
//! `replace_level_generator`) pinned to commit `c666da0ce8`. Zero mixins.
//!
//! Config lookup order:
//! 1. `config/ridgeforge.toml` (recommended player location inside the Horizon instance)
//! 2. `ridgeforge.toml` (working directory)
//! 3. Safe `Preset::Normal` defaults (`structures_enabled = false`)

pub mod core;

use core::noise::gradient3;
use core::{Config, Preset, TerrainGenerator, CHUNK_SIZE};
use mod_api::{
    self, BlockKey, ChunkAccess, ChunkBiomes, ChunkGenerator, ChunkPos, Hooks, Registrar,
    RegistrationContext, VanillaStages,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

const CONFIG_PATHS: [&str; 2] = ["config/ridgeforge.toml", "ridgeforge.toml"];

/// Shared handle read by the `structure_terrain` provider module so structures reuse
/// the exact same config and bounded LRU caches as `ChunkGenerator`.
static ACTIVE_CONFIG: OnceLock<Config> = OnceLock::new();
static ACTIVE_GENERATORS: OnceLock<Mutex<HashMap<i64, Arc<TerrainGenerator>>>> = OnceLock::new();

/// Whether vanilla structures are enabled in the active `ridgeforge.toml`.
pub fn structures_enabled() -> bool {
    ACTIVE_CONFIG
        .get()
        .map(|c| c.structures_enabled)
        .unwrap_or(true)
}

/// Exact `(surface_y, water_top_y_or_i32_min, biome_id)` column query used by
/// Horizon's `structure_terrain::Provider` mixin so every surface and underground
/// structure spawns grounded on RidgeForge's real terrain and biomes.
pub fn structure_column(seed: i64, x: i32, z: i32) -> (i32, i32, &'static str) {
    let cache = ACTIVE_GENERATORS.get_or_init(|| Mutex::new(HashMap::new()));
    let rf = {
        let mut map = cache.lock().unwrap();
        if let Some(g) = map.get(&seed) {
            Arc::clone(g)
        } else {
            let mut cfg = ACTIVE_CONFIG
                .get()
                .cloned()
                .unwrap_or_else(RidgeForgeMod::load_config);
            cfg.seed = seed as u64;
            let g = Arc::new(TerrainGenerator::new(cfg));
            map.insert(seed, Arc::clone(&g));
            g
        }
    };
    let ocean_top = rf.config().sea_level - 1;
    let s = rf.sample(x, z);
    let water_top = if s.is_river || s.is_lake {
        s.water_surface.unwrap_or(ocean_top).max(ocean_top)
    } else if s.height < ocean_top {
        ocean_top
    } else {
        i32::MIN
    };
    (s.height, water_top, s.biome_id)
}

/// Thread-safe, per-seed cache of `TerrainGenerator` instances for world workers.
#[derive(Debug)]
pub struct RidgeForgeGenerator {
    base_config: Config,
    stone: BlockKey,
    deepslate: BlockKey,
    bedrock: BlockKey,
    water: BlockKey,
    by_seed: Mutex<HashMap<i64, Arc<TerrainGenerator>>>,
}

/// Exact 3D biome ID for `structure_terrain::Terrain::biome` (includes underground
/// `deep_dark`, `lush_caves`, and `dripstone_caves` matching `create_biomes`).
pub fn structure_biome_at(seed: i64, x: i32, y: i32, z: i32, surface_biome: &'static str) -> &'static str {
    if y >= 48 {
        return surface_biome;
    }
    let cache = ACTIVE_GENERATORS.get_or_init(|| Mutex::new(HashMap::new()));
    let rf = {
        let mut map = cache.lock().unwrap();
        if let Some(g) = map.get(&seed) {
            Arc::clone(g)
        } else {
            let mut cfg = ACTIVE_CONFIG
                .get()
                .cloned()
                .unwrap_or_else(RidgeForgeMod::load_config);
            cfg.seed = seed as u64;
            let g = Arc::new(TerrainGenerator::new(cfg));
            map.insert(seed, Arc::clone(&g));
            g
        }
    };
    rf.biome_at_3d(x, y, z)
}

impl RidgeForgeGenerator {
    pub fn new(
        base_config: Config,
        stone: BlockKey,
        deepslate: BlockKey,
        bedrock: BlockKey,
        water: BlockKey,
    ) -> Self {
        Self {
            base_config,
            stone,
            deepslate,
            bedrock,
            water,
            by_seed: Mutex::new(HashMap::new()),
        }
    }

    pub fn generator_for_seed(&self, seed: i64) -> Arc<TerrainGenerator> {
        let mut map = self.by_seed.lock().unwrap();
        if let Some(g) = map.get(&seed) {
            return Arc::clone(g);
        }
        let shared = ACTIVE_GENERATORS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut smap = shared.lock().unwrap();
        if let Some(g) = smap.get(&seed) {
            map.insert(seed, Arc::clone(g));
            return Arc::clone(g);
        }
        let mut cfg = self.base_config.clone();
        cfg.seed = seed as u64;
        let g = Arc::new(TerrainGenerator::new(cfg));
        smap.insert(seed, Arc::clone(&g));
        map.insert(seed, Arc::clone(&g));
        g
    }

    /// Returns `true` if `chunk` contains any ocean, river, or lake water.
    /// Used by `stages_at` to disable vanilla carvers on water chunks so caves/ravines
    /// never punch rectangular trenches into oceans or drain elevated mountain rivers/lakes.
    pub fn chunk_has_water(&self, seed: i64, pos: ChunkPos) -> bool {
        let rf = self.generator_for_seed(seed);
        let ocean_top = rf.config().sea_level - 1;
        let base_x = pos.x * CHUNK_SIZE as i32;
        let base_z = pos.z * CHUNK_SIZE as i32;
        // Sample on a 2-block grid across the chunk so narrow streams and coastlines never miss.
        for lz in (0..CHUNK_SIZE as i32).step_by(2) {
            for lx in (0..CHUNK_SIZE as i32).step_by(2) {
                let s = rf.sample(base_x + lx, base_z + lz);
                if s.is_river || s.is_lake || s.height < ocean_top {
                    return true;
                }
            }
        }
        false
    }
}

impl ChunkGenerator for RidgeForgeGenerator {
    fn create_biomes(&self, chunk: &mut dyn ChunkBiomes) {
        let rf = self.generator_for_seed(chunk.seed());
        chunk.fill_biomes_from_noise(&mut |[qx, qy, qz]| {
            let wx = (qx << 2) + 2;
            let wy = (qy << 2) + 2;
            let wz = (qz << 2) + 2;
            Cow::Borrowed(rf.biome_at_3d(wx, wy, wz))
        });
    }

    fn build_terrain(&self, chunk: &mut dyn ChunkAccess) {
        let rf = self.generator_for_seed(chunk.seed());
        let pos = chunk.pos();
        let min_y = chunk.min_y();
        let max_y = min_y + chunk.height() - 1;
        let sea = rf.config().sea_level;

        let stone = chunk.state(self.stone);
        let deepslate = chunk.state(self.deepslate);
        let bedrock = chunk.state(self.bedrock);
        let water = chunk.state(self.water);

        let base_x = pos.x * CHUNK_SIZE as i32;
        let base_z = pos.z * CHUNK_SIZE as i32;
        let hm = rf.generate_chunk(pos.x, pos.z);
        let cave_seed = (chunk.seed() as u64) ^ 0xCA7E_5EED_1234_5678;

        // Fast 3D cheese-cavern lattice (4×4×4 spacing) so Deep Dark Ancient Cities,
        // Lush Caves, and Dripstone Caves get spacious vaulted underground halls with
        // zero chunk seams and zero surface holes.
        const CAVE_MIN_Y: i32 = -52;
        const CAVE_MAX_Y: i32 = 52;
        const CAVE_NY: usize = ((CAVE_MAX_Y - CAVE_MIN_Y) / 4) as usize + 2; // 28 (covers cy_i + 1 at y == CAVE_MAX_Y)
        let mut cave_grid = [[[0.0_f32; 5]; CAVE_NY]; 5];
        for gz in 0..5 {
            let wz = (base_z + (gz as i32) * 4) as f64;
            for gx in 0..5 {
                let wx = (base_x + (gx as i32) * 4) as f64;
                for gy in 0..CAVE_NY {
                    let wy = (CAVE_MIN_Y + (gy as i32) * 4) as f64;
                    let broad = gradient3(wx * (1.0 / 34.0), wy * (1.0 / 18.0), wz * (1.0 / 34.0), cave_seed);
                    let detail = gradient3(
                        wx * (1.0 / 15.0),
                        wy * (1.0 / 11.0),
                        wz * (1.0 / 15.0),
                        cave_seed.wrapping_add(0x9E37_79B9_7F4A_7C15),
                    );
                    cave_grid[gx][gy][gz] = (broad * 0.78 + detail * 0.22) as f32;
                }
            }
        }

        for lz in 0..CHUNK_SIZE {
            let wz = base_z + lz as i32;
            let cz_i = lz >> 2;
            let tz = (lz & 3) as f32 * 0.25;
            for lx in 0..CHUNK_SIZE {
                let wx = base_x + lx as i32;
                let cx_i = lx >> 2;
                let tx = (lx & 3) as f32 * 0.25;
                let top_h = hm.height(lx, lz).clamp(min_y, max_y);
                let idx = lz * CHUNK_SIZE + lx;
                let is_water_col = hm.is_river[idx] || hm.is_lake[idx] || top_h < sea - 1;
                // Safe solid ceiling thickness under surface (extra thick under water).
                let safe_roof = (top_h - if is_water_col { 18 } else { 14 }).min(CAVE_MAX_Y);

                chunk.set_block([wx, min_y, wz], bedrock);
                for y in (min_y + 1)..=top_h {
                    let mut is_air_cave = false;
                    if y >= CAVE_MIN_Y && y <= safe_roof {
                        let ry = (y - CAVE_MIN_Y) as usize;
                        let cy_i = (ry >> 2).min(CAVE_NY - 2);
                        let ty = (ry & 3) as f32 * 0.25;
                        let d000 = cave_grid[cx_i][cy_i][cz_i];
                        let d100 = cave_grid[cx_i + 1][cy_i][cz_i];
                        let d010 = cave_grid[cx_i][cy_i + 1][cz_i];
                        let d110 = cave_grid[cx_i + 1][cy_i + 1][cz_i];
                        let d001 = cave_grid[cx_i][cy_i][cz_i + 1];
                        let d101 = cave_grid[cx_i + 1][cy_i][cz_i + 1];
                        let d011 = cave_grid[cx_i][cy_i + 1][cz_i + 1];
                        let d111 = cave_grid[cx_i + 1][cy_i + 1][cz_i + 1];
                        let dx00 = d000 + (d100 - d000) * tx;
                        let dx10 = d010 + (d110 - d010) * tx;
                        let dx01 = d001 + (d101 - d001) * tx;
                        let dx11 = d011 + (d111 - d011) * tx;
                        let dxy0 = dx00 + (dx10 - dx00) * ty;
                        let dxy1 = dx01 + (dx11 - dx01) * ty;
                        let density = dxy0 + (dxy1 - dxy0) * tz;

                        // Open vast vaulted chambers deep underground (y <= -8 for Deep Dark /
                        // Ancient Cities, and generous caverns up to y <= 40 for Lush & Dripstone).
                        let thresh = if y <= -16 {
                            0.18
                        } else if y <= 16 {
                            0.24
                        } else {
                            0.30
                        };
                        if density > thresh {
                            is_air_cave = true;
                        }
                    }
                    if !is_air_cave {
                        let state = if y < 0 { deepslate } else { stone };
                        chunk.set_block([wx, y, wz], state);
                    }
                }

                // Horizon/vanilla `sea_level = 63` fills ocean water at `y < sea_level` (`<= 62`).
                let ocean_top = sea - 1;
                let water_top = if hm.is_river[idx] || hm.is_lake[idx] {
                    hm.water_surface[idx].max(ocean_top)
                } else {
                    ocean_top
                };
                if top_h < water_top {
                    let w_max = water_top.min(max_y);
                    for y in (top_h + 1)..=w_max {
                        chunk.set_block([wx, y, wz], water);
                    }
                }
            }
        }
    }

    fn vanilla_stages(&self) -> VanillaStages {
        VanillaStages {
            surface: true,
            carvers: true,
            structures: self.base_config.structures_enabled,
            features: true,
        }
    }

    /// Enable per-chunk `stages_at` while still owning every chunk (`owns_chunk` returns true).
    fn declines_chunks(&self) -> bool {
        true
    }

    fn owns_chunk(&self, _level: &str, _seed: i64, _pos: ChunkPos) -> bool {
        true
    }

    /// Protect oceans, elevated rivers, and alpine lakes from vanilla carvers
    /// punching trenches into the sea or draining elevated channels.
    fn stages_at(&self, _level: &str, seed: i64, pos: ChunkPos) -> VanillaStages {
        VanillaStages {
            surface: true,
            carvers: !self.chunk_has_water(seed, pos),
            structures: self.base_config.structures_enabled,
            features: true,
        }
    }

    /// Enable vanilla passive & structure creature spawn packs on generated chunks.
    fn vanilla_mobs_at(&self, _level: &str, _seed: i64, _pos: ChunkPos) -> bool {
        true
    }
}

/// Top-level native mod entry implementing `Hooks::register`.
#[derive(Default)]
pub struct RidgeForgeMod;

impl RidgeForgeMod {
    pub fn load_config() -> Config {
        for path in CONFIG_PATHS {
            let p = Path::new(path);
            if p.exists() {
                return match Config::load_or_default(p) {
                    Ok(cfg) => cfg,
                    Err(err) => {
                        eprintln!(
                            "[ridgeforge] invalid {path} ({err}); falling back to Normal defaults"
                        );
                        Config::preset(Preset::Normal, 0)
                    }
                };
            }
        }
        Config::preset(Preset::Normal, 0)
    }
}

#[mod_api::horizon_mod]
impl Hooks for RidgeForgeMod {
    fn register(&self, r: &mut dyn Registrar, _ctx: &RegistrationContext) {
        let cfg = Self::load_config();
        let _ = ACTIVE_CONFIG.set(cfg.clone());
        eprintln!(
            "[ridgeforge] loaded v0.1.8 (preset={}, structures_enabled={})",
            cfg.preset.as_str(),
            cfg.structures_enabled
        );
        let stone = r.block_key("minecraft:stone");
        let deepslate = r.block_key("minecraft:deepslate");
        let bedrock = r.block_key("minecraft:bedrock");
        let water = r.block_key("minecraft:water");

        r.register_chunk_generator(
            "overworld",
            RidgeForgeGenerator::new(cfg, stone, deepslate, bedrock, water),
        );
        r.replace_level_generator("minecraft:overworld", "ridgeforge:overworld");
    }
}
