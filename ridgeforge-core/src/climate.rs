//! Stage 5: Climate-based biomes with smooth, irregular transitions and
//! real Minecraft 26.3 biome identifiers.
//!
//! Combines:
//! - Latitude-like temperature bands warped organically by low-frequency noise
//! - Altitude lapse rate (higher = colder, stronger on Extreme peaks)
//! - Domain-warped moisture/precipitation field boosted near oceans, rivers, and lakes
//! - Organic boundary warping so biome edges weave smoothly with no straight lines

use super::continent::{Config, LandClass, Preset, TerrainSample, TerrainType};
use super::noise::{smoothstep, DomainWarp2, Fbm2};
use super::rng::derive_seed;

/// Full climate evaluation for a world column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClimateSample {
    /// Temperature in `[-1.0, 1.0]` (`< -0.22` is cold/freezing, `> 0.25` is warm/hot).
    pub temperature: f32,
    /// Moisture/humidity in `[-1.0, 1.0]` (`< -0.22` is dry/arid, `> 0.22` is wet/lush).
    pub moisture: f32,
    /// Real Minecraft 26.3 biome ID (e.g. `"minecraft:jagged_peaks"`).
    pub biome_id: &'static str,
    /// RGB preview color for map rendering.
    pub color: [u8; 3],
}

/// Deterministic Stage 5 climate & biome classifier.
#[derive(Clone, Debug)]
pub struct ClimateGenerator {
    config: Config,
    climate_warp: DomainWarp2,
    temp_noise: Fbm2,
    moisture_noise: Fbm2,
    variety_noise: Fbm2,
    transition_warp: DomainWarp2,
}

impl ClimateGenerator {
    pub fn new(config: Config) -> Self {
        let seed = config.seed;
        Self {
            climate_warp: DomainWarp2::new(derive_seed(seed, 0x5101), 3, 1.0 / 2600.0, 620.0),
            temp_noise: Fbm2::new(derive_seed(seed, 0x5102), 4, 1.0 / 2100.0, 2.02, 0.50),
            moisture_noise: Fbm2::new(derive_seed(seed, 0x5103), 4, 1.0 / 1750.0, 2.04, 0.50),
            variety_noise: Fbm2::new(derive_seed(seed, 0x5104), 3, 1.0 / 680.0, 2.05, 0.48),
            transition_warp: DomainWarp2::new(derive_seed(seed, 0x5105), 2, 1.0 / 140.0, 38.0),
            config,
        }
    }

    /// Evaluate temperature, moisture, and Minecraft 26.3 biome ID at `(sample)`.
    #[inline]
    pub fn classify(&self, s: &TerrainSample) -> ClimateSample {
        let sea = self.config.sea_level as f64;
        let extreme = self.config.preset == Preset::Extreme;

        // Organic border warp eliminates hard straight noise transitions.
        let (tx, tz) = self.transition_warp.warp(s.x as f64, s.z as f64);
        let (wx, wz) = self.climate_warp.warp(tx, tz);

        // 1) Temperature: warped latitude wave + regional noise - altitude lapse rate.
        let lat_band = (wz / 4200.0).sin() * 0.52;
        let regional_t = self.temp_noise.sample(wx, wz) * 0.95;
        let alt_above_sea = (s.height_f - sea).max(0.0);
        let lapse = if extreme { 0.0046 } else { 0.0052 };
        let temp = (lat_band + regional_t - alt_above_sea * lapse).clamp(-1.0, 1.0);

        // 2) Moisture: macro humidity + proximity-to-water boost - subtle high-peak rain shadow.
        let base_m = self.moisture_noise.sample(wx * 1.06, wz * 1.06) * 1.15;
        // Coast/ocean proximity boosts moisture smoothly inland.
        let coast_boost = (1.0 - smoothstep(0.0, 0.28, s.continentalness.max(0.0))) * 0.12;
        // Rivers & lakes create lush damp corridors / wetlands.
        let water_boost = if s.is_river || s.is_lake {
            0.38
        } else if s.valley > 0.30 {
            s.valley * 0.22
        } else {
            0.0
        };
        let high_dry = smoothstep(sea + 95.0, sea + 190.0, s.height_f) * 0.14;
        let moist = (base_m + coast_boost + water_boost - high_dry).clamp(-1.0, 1.0);

        let var = self.variety_noise.sample(tx, tz);
        let (biome_id, color) = pick_biome(s, temp, moist, var, sea, extreme);

        ClimateSample {
            temperature: temp as f32,
            moisture: moist as f32,
            biome_id,
            color,
        }
    }
}

#[inline]
fn pick_biome(
    s: &TerrainSample,
    temp: f64,
    moist: f64,
    var: f64,
    sea: f64,
    extreme: bool,
) -> (&'static str, [u8; 3]) {
    let rel = s.height_f - sea;

    // 1) Oceans (deep vs shallow stratified by temperature).
    if s.height <= sea as i32 && !s.is_river && !s.is_lake {
        let deep = s.land_class == LandClass::DeepOcean;
        return if temp < -0.26 {
            if deep {
                ("minecraft:deep_frozen_ocean", [32, 54, 112])
            } else {
                ("minecraft:frozen_ocean", [62, 102, 168])
            }
        } else if temp < -0.05 {
            if deep {
                ("minecraft:deep_cold_ocean", [24, 52, 110])
            } else {
                ("minecraft:cold_ocean", [36, 78, 146])
            }
        } else if temp < 0.24 {
            if deep {
                ("minecraft:deep_ocean", [16, 42, 96])
            } else {
                ("minecraft:ocean", [30, 84, 152])
            }
        } else if temp < 0.45 {
            if deep {
                ("minecraft:deep_lukewarm_ocean", [18, 62, 118])
            } else {
                ("minecraft:lukewarm_ocean", [34, 114, 166])
            }
        } else if deep {
            ("minecraft:lukewarm_ocean", [32, 106, 162])
        } else {
            ("minecraft:warm_ocean", [44, 154, 196])
        };
    }

    // 2) Rivers & inland lakes (frozen only when genuinely cold!).
    if s.is_river {
        if s.is_waterfall {
            return ("minecraft:river", [210, 240, 255]);
        }
        return if temp < -0.22 {
            ("minecraft:frozen_river", [148, 196, 232])
        } else {
            ("minecraft:river", [44, 148, 220])
        };
    }
    if s.is_lake {
        return if temp < -0.22 {
            ("minecraft:frozen_river", [142, 190, 228])
        } else if moist > 0.22 && temp > 0.10 && rel < 22.0 {
            ("minecraft:swamp", [72, 126, 112])
        } else {
            ("minecraft:river", [48, 134, 206])
        };
    }

    // 3) Shorelines (snowy, sandy, or rocky no-sand shore).
    if s.terrain_type == TerrainType::SandyCoast && s.has_beach {
        return if temp < -0.22 {
            ("minecraft:snowy_beach", [222, 230, 236])
        } else {
            ("minecraft:beach", [226, 208, 142])
        };
    }
    if s.terrain_type == TerrainType::RockyCoast {
        return ("minecraft:stony_shore", [132, 134, 128]);
    }

    // 4) High alpine & mountain peaks (believably cold & snowy when cold enough,
    //    rocky stony peaks when warmer!).
    if s.terrain_type == TerrainType::MountainRange || rel > 74.0 {
        if rel > 110.0 || (extreme && rel > 96.0) {
            return if temp < -0.22 {
                if extreme {
                    ("minecraft:jagged_peaks", [238, 244, 250])
                } else {
                    ("minecraft:frozen_peaks", [216, 228, 242])
                }
            } else {
                ("minecraft:stony_peaks", [150, 150, 148])
            };
        }
        if temp < -0.22 {
            return if moist > 0.10 {
                ("minecraft:grove", [176, 198, 206])
            } else {
                ("minecraft:snowy_slopes", [214, 224, 236])
            };
        }
        if temp > 0.22 && moist < -0.18 {
            return if extreme {
                ("minecraft:eroded_badlands", [198, 118, 72])
            } else {
                ("minecraft:badlands", [186, 114, 68])
            };
        }
        if rel > 72.0 {
            return ("minecraft:stony_peaks", [138, 138, 134]);
        }
        return if moist > 0.12 {
            ("minecraft:meadow", [122, 168, 94])
        } else {
            ("minecraft:windswept_hills", [126, 138, 110])
        };
    }

    // 5) Plateaus / mesas.
    if s.terrain_type == TerrainType::Plateau {
        if temp < -0.22 {
            return ("minecraft:snowy_taiga", [168, 192, 188]);
        }
        if temp > 0.20 && moist < -0.12 {
            return if extreme && var > 0.1 {
                ("minecraft:eroded_badlands", [204, 122, 74])
            } else if var > 0.15 {
                ("minecraft:wooded_badlands", [168, 124, 78])
            } else {
                ("minecraft:badlands", [192, 118, 70])
            };
        }
        if temp > 0.15 {
            return ("minecraft:savanna_plateau", [172, 164, 92]);
        }
        return if moist > 0.15 {
            ("minecraft:cherry_grove", [214, 162, 182])
        } else {
            ("minecraft:meadow", [128, 174, 96])
        };
    }

    // 6) Wetlands near low-elevation valleys, rivers, and lakes.
    if rel < 16.0 && moist > 0.30 && temp > -0.10 {
        return if temp > 0.34 {
            ("minecraft:mangrove_swamp", [72, 128, 72])
        } else {
            ("minecraft:swamp", [92, 130, 82])
        };
    }

    // 7) Cold lowlands & hills (snow only where `temp < -0.22`).
    if temp < -0.32 {
        return if moist > 0.16 {
            ("minecraft:snowy_taiga", [156, 184, 180])
        } else if var > 0.35 && rel < 22.0 {
            ("minecraft:ice_spikes", [186, 214, 238])
        } else {
            ("minecraft:snowy_plains", [228, 236, 244])
        };
    }

    // 7b) Cold transition belt (`-0.32 .. -0.10`): buffers snow into green land
    //     through snowy_taiga, grove, taiga, and old_growth_pine_taiga.
    if temp < -0.10 {
        return if temp < -0.22 {
            if moist > 0.05 {
                ("minecraft:snowy_taiga", [156, 184, 180])
            } else {
                ("minecraft:grove", [176, 198, 206])
            }
        } else if moist > 0.22 {
            ("minecraft:old_growth_pine_taiga", [64, 108, 78])
        } else {
            ("minecraft:taiga", [74, 122, 86])
        };
    }

    // 8) Cool temperate belts.
    if temp < 0.05 {
        return if moist > 0.25 {
            ("minecraft:old_growth_pine_taiga", [64, 108, 78])
        } else if moist > -0.05 {
            ("minecraft:taiga", [74, 122, 86])
        } else if s.terrain_type == TerrainType::Hills {
            ("minecraft:windswept_gravelly_hills", [128, 132, 124])
        } else {
            ("minecraft:plains", [124, 168, 86])
        };
    }

    // 9) Warm temperate belts.
    if temp < 0.28 {
        return if moist > 0.30 {
            ("minecraft:dark_forest", [56, 98, 52])
        } else if moist > 0.08 {
            if var > 0.22 {
                ("minecraft:birch_forest", [112, 160, 84])
            } else if var < -0.28 {
                ("minecraft:flower_forest", [104, 168, 92])
            } else {
                ("minecraft:forest", [76, 136, 68])
            }
        } else if var > 0.26 {
            ("minecraft:sunflower_plains", [148, 178, 82])
        } else {
            ("minecraft:plains", [132, 176, 84])
        };
    }

    // 10) Hot / arid & tropical belts.
    if moist < -0.14 {
        if s.terrain_type == TerrainType::Hills || (extreme && var > 0.25) {
            ("minecraft:badlands", [194, 120, 72])
        } else {
            ("minecraft:desert", [222, 198, 124])
        }
    } else if moist < 0.12 {
        if extreme && s.terrain_type == TerrainType::Hills {
            ("minecraft:windswept_savanna", [164, 154, 86])
        } else {
            ("minecraft:savanna", [176, 168, 88])
        }
    } else if moist < 0.30 {
        ("minecraft:sparse_jungle", [78, 146, 56])
    } else if var > 0.28 {
        ("minecraft:bamboo_jungle", [94, 156, 52])
    } else {
        ("minecraft:jungle", [58, 126, 44])
    }
}
