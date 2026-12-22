//! RidgeForge native Horizon adapter.
//!
//! Uses ONLY Horizon's official `ChunkGenerator` API (`register_chunk_generator` +
//! `replace_level_generator`) pinned to commit `c666da0ce8`. Zero mixins.
//!
//! Reads `ridgeforge.toml` from the working/config directory if present, falling
//! back safely to `Preset::Normal` with `structures_enabled = false`.

use mod_api::{
    BlockKey, ChunkAccess, ChunkBiomes, ChunkGenerator, ChunkPos, Hooks, Registrar,
    RegistrationContext, VanillaStages,
};
use ridgeforge_core::{Config, Preset, TerrainGenerator, CHUNK_SIZE};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

const CONFIG_PATH: &str = "ridgeforge.toml";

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
        let mut cfg = self.base_config.clone();
        cfg.seed = seed as u64;
        let g = Arc::new(TerrainGenerator::new(cfg));
        map.insert(seed, Arc::clone(&g));
        g
    }

    pub fn base_config(&self) -> &Config {
        &self.base_config
    }
}

impl ChunkGenerator for RidgeForgeGenerator {
    fn create_biomes(&self, chunk: &mut dyn ChunkBiomes) {
        let gen = self.generator_for_seed(chunk.seed());
        chunk.fill_biomes_from_noise(&mut |[qx, _qy, qz]| {
            let wx = (qx << 2) + 2;
            let wz = (qz << 2) + 2;
            let s = gen.sample(wx, wz);
            Cow::Borrowed(s.biome_id)
        });
    }

    fn build_terrain(&self, chunk: &mut dyn ChunkAccess) {
        let gen = self.generator_for_seed(chunk.seed());
        let pos = chunk.pos();
        let min_y = chunk.min_y();
        let max_y = min_y + chunk.height() - 1;
        let sea = gen.config().sea_level;

        let stone = chunk.state(self.stone);
        let deepslate = chunk.state(self.deepslate);
        let bedrock = chunk.state(self.bedrock);
        let water = chunk.state(self.water);

        let base_x = pos.x * CHUNK_SIZE as i32;
        let base_z = pos.z * CHUNK_SIZE as i32;
        let hm = gen.generate_chunk(pos.x, pos.z);

        for lz in 0..CHUNK_SIZE {
            let wz = base_z + lz as i32;
            for lx in 0..CHUNK_SIZE {
                let wx = base_x + lx as i32;
                let top_h = hm.height(lx, lz).clamp(min_y, max_y);
                let idx = lz * CHUNK_SIZE + lx;

                // Bedrock floor + deepslate / stone body.
                chunk.set_block([wx, min_y, wz], bedrock);
                for y in (min_y + 1)..=top_h {
                    let state = if y < 0 { deepslate } else { stone };
                    chunk.set_block([wx, y, wz], state);
                }

                // Water fill for oceans, rivers, and inland lakes.
                let water_top = if hm.is_river[idx] || hm.is_lake[idx] {
                    hm.water_surface[idx].max(sea)
                } else {
                    sea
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

    /// Enable vanilla passive & structure creature spawn packs on generated chunks.
    fn mobs_at(&self, _level: &str, _seed: i64, _pos: ChunkPos) -> bool {
        true
    }
}

/// Top-level native mod entry implementing `Hooks::register`.
pub struct RidgeForgeMod;

impl RidgeForgeMod {
    pub fn load_config() -> Config {
        match Config::load_or_default(Path::new(CONFIG_PATH)) {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("[ridgeforge] invalid {CONFIG_PATH} ({err}); falling back to Normal defaults");
                Config::preset(Preset::Normal, 0)
            }
        }
    }
}

impl Hooks for RidgeForgeMod {
    fn register(&self, r: &mut dyn Registrar, _ctx: &RegistrationContext) {
        let cfg = Self::load_config();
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
