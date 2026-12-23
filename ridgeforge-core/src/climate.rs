//! Stage 5: Balanced climate-based biomes with Uttarakhand-inspired alpine zoning,
//! smooth irregular transitions, and ALL real Minecraft 26.3 Overworld surface biomes.
//!
//! Combines:
//! - Warm-centered latitude bands (so lowlands aren't trapped in endless snow!)
//! - Uttarakhand-inspired gentle lowland lapse rate + steep high-altitude lapse rate
//!   so valleys and foothills host lush meadows, cherry groves, flower forests, and
//!   diverse global biomes while towering peaks above ~y=170 wear snow and glaciers
//! - Domain-warped moisture/precipitation boosted near oceans, rivers, and lakes
//! - Organic boundary warping with cold transition belts (`snowy_taiga`/`grove`/`taiga`)
//!   between polar snow and green temperate land

use super::continent::{Config, LandClass, Preset, TerrainSample, TerrainType};
use super::noise::{smoothstep, DomainWarp2, Fbm2};
use super::rng::derive_seed;

/// Full climate evaluation for a world column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClimateSample {
    /// Temperature in `[-1.0, 1.0]` (`< -0.22` is cold/freezing, `> 0.25` is warm/hot).
    pub temperature: f32,
    /// Moisture/humidity in `[-1.0, 1.0]` (`< -0.14` is dry/arid, `> 0.22` is wet/lush).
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
    rare_noise: Fbm2,
    transition_warp: DomainWarp2,
}

impl ClimateGenerator {
    pub fn new(config: Config) -> Self {
        let seed = config.seed;
        Self {
            climate_warp: DomainWarp2::new(derive_seed(seed, 0x5101), 3, 1.0 / 1600.0, 380.0),
            temp_noise: Fbm2::new(derive_seed(seed, 0x5102), 4, 1.0 / 1150.0, 2.02, 0.50),
            moisture_noise: Fbm2::new(derive_seed(seed, 0x5103), 4, 1.0 / 980.0, 2.04, 0.50),
            variety_noise: Fbm2::new(derive_seed(seed, 0x5104), 3, 1.0 / 480.0, 2.05, 0.48),
            rare_noise: Fbm2::new(derive_seed(seed, 0x5106), 3, 1.0 / 640.0, 2.04, 0.48),
            transition_warp: DomainWarp2::new(derive_seed(seed, 0x5105), 3, 1.0 / 185.0, 68.0),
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

        // 1) Temperature: balanced warm-centered latitude cycle (~10k blocks) + regional
        //    variation + Uttarakhand-inspired altitude lapse rate:
        //    - gentle cooling from y=63..158 so mountain valleys hold lush meadows,
        //      cherry groves, forests, deserts, savannas, and jungles
        //    - steeper cooling above y=158 so towering Himalayan spires wear snow/glaciers
        let lat_band = (wz / 1700.0).sin() * 0.40;
        let regional_t = self.temp_noise.sample(wx, wz) * 1.18;
        let alt = (s.height_f - sea).max(0.0);
        let low_lapse = alt.min(95.0) * 0.0016;
        let high_lapse = (alt - 95.0).max(0.0) * if extreme { 0.0068 } else { 0.0074 };
        let temp = (0.17 + lat_band + regional_t - low_lapse - high_lapse).clamp(-1.0, 1.0);

        // 2) Moisture: rich regional humidity + coast & river/lake boosts.
        let base_m = self.moisture_noise.sample(wx * 1.04, wz * 1.04) * 1.32;
        let coast_boost = (1.0 - smoothstep(0.0, 0.24, s.continentalness.max(0.0))) * 0.08;
        let water_boost = if s.is_river || s.is_lake {
            0.34
        } else if s.valley > 0.28 {
            s.valley * 0.20
        } else {
            0.0
        };
        let high_dry = smoothstep(sea + 120.0, sea + 220.0, s.height_f) * 0.10;
        let moist = (base_m + coast_boost + water_boost - high_dry).clamp(-1.0, 1.0);

        let var = self.variety_noise.sample(tx, tz);
        let rare = self.rare_noise.sample(tx * 1.12, tz * 1.12);
        let (biome_id, color) = pick_biome(s, temp, moist, var, rare, sea, extreme);

        ClimateSample {
            temperature: temp as f32,
            moisture: moist as f32,
            biome_id,
            color,
        }
    }

    /// 3D underground cave biome classification for `(s, y)`.
    /// Matches Minecraft 26.3 rules so `minecraft:ancient_city` generates inside
    /// `minecraft:deep_dark` beneath mountains/highlands, alongside `lush_caves`
    /// and `dripstone_caves` underground.
    #[inline]
    pub fn classify_3d(&self, s: &TerrainSample, y: i32) -> &'static str {
        // Keep surface and shallow soil layers purely on the surface biome.
        if y >= s.height - 14 || y >= 48 {
            return s.biome_id;
        }
        let sea = self.config.sea_level;
        // Deep Dark forms beneath mountains, ridges, plateaus, and elevated highlands
        // (low erosion/high terrain — exact natural home for Ancient Cities at y=-51!).
        if y <= -8 && !s.land_class.is_ocean() {
            let under_highland =
                s.ridge > 0.12 || s.height >= sea + 32 || s.terrain_type == TerrainType::Plateau;
            if under_highland {
                let n = self.variety_noise.sample(s.x as f64 * 0.85, s.z as f64 * 0.85);
                if n > -0.35 {
                    return "minecraft:deep_dark";
                }
            }
        }
        // Lush & dripstone cave biomes at mid-to-deep underground elevations.
        if y <= 40 && !s.land_class.is_ocean() {
            if s.moisture > 0.24 {
                return "minecraft:lush_caves";
            }
            if s.moisture < -0.22 {
                return "minecraft:dripstone_caves";
            }
        }
        s.biome_id
    }
}

#[inline]
fn pick_biome(
    s: &TerrainSample,
    temp: f64,
    moist: f64,
    var: f64,
    rare: f64,
    sea: f64,
    extreme: bool,
) -> (&'static str, [u8; 3]) {
    let rel = s.height_f - sea;

    // 1) Oceans (deep vs shallow stratified by temperature).
    if s.height < sea as i32 && !s.is_river && !s.is_lake {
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
            ("minecraft:deep_lukewarm_ocean", [22, 74, 134])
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

    // 2b) Rare isolated mushroom islands offshore (temperate coastal islands only).
    if s.continentalness < 0.14 && rel < 26.0 && temp >= -0.05 && temp <= 0.30 && rare > 0.46 {
        return ("minecraft:mushroom_fields", [142, 118, 138]);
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

    // 4) Uttarakhand-style mountain ranges: lush bugyal meadows & cherry/pine
    //    slopes rising into alpine rocky spires & snow-capped Himalayan peaks.
    if s.terrain_type == TerrainType::MountainRange || rel > 82.0 {
        if rel > 128.0 || (extreme && rel > 112.0) {
            return if temp < -0.22 {
                if extreme {
                    ("minecraft:jagged_peaks", [238, 244, 250])
                } else if var > 0.05 {
                    ("minecraft:jagged_peaks", [236, 242, 248])
                } else {
                    ("minecraft:frozen_peaks", [216, 228, 242])
                }
            } else {
                ("minecraft:stony_peaks", [150, 150, 148])
            };
        }
        if temp < -0.22 {
            return if moist > 0.08 {
                ("minecraft:grove", [176, 198, 206])
            } else {
                ("minecraft:snowy_slopes", [214, 224, 236])
            };
        }
        if temp > 0.34 && moist < -0.34 && rare > 0.25 {
            return if extreme || var > 0.22 {
                ("minecraft:eroded_badlands", [198, 118, 72])
            } else {
                ("minecraft:badlands", [186, 114, 68])
            };
        }
        if rel > 96.0 {
            return ("minecraft:stony_peaks", [138, 138, 134]);
        }
        // Scenic mid-montane Uttarakhand slopes: meadows, blossom groves, windswept forests.
        return if var > 0.26 && moist > -0.05 {
            ("minecraft:cherry_grove", [218, 164, 186])
        } else if moist > 0.18 {
            ("minecraft:windswept_forest", [88, 128, 86])
        } else if moist > -0.06 {
            ("minecraft:meadow", [122, 174, 96])
        } else {
            ("minecraft:windswept_hills", [126, 138, 110])
        };
    }

    // 5) Plateaus / highland meadows / mesas.
    if s.terrain_type == TerrainType::Plateau {
        if temp < -0.22 {
            return if moist > 0.0 {
                ("minecraft:snowy_taiga", [168, 192, 188])
            } else {
                ("minecraft:grove", [178, 200, 208])
            };
        }
        if temp > 0.34 && moist < -0.32 && rare > 0.22 {
            return if var > 0.24 {
                ("minecraft:eroded_badlands", [204, 122, 74])
            } else if var < -0.10 {
                ("minecraft:wooded_badlands", [168, 124, 78])
            } else {
                ("minecraft:badlands", [192, 118, 70])
            };
        }
        if temp > 0.18 {
            return ("minecraft:savanna_plateau", [172, 164, 92]);
        }
        return if var > 0.22 && moist > 0.05 {
            ("minecraft:cherry_grove", [218, 164, 186])
        } else if moist > 0.22 {
            ("minecraft:meadow", [126, 178, 96])
        } else {
            ("minecraft:meadow", [132, 176, 98])
        };
    }

    // 6) Scenic Uttarakhand valleys (green meadows, flowering valleys, cherry slopes).
    if s.terrain_type == TerrainType::Valley && temp >= -0.06 && temp < 0.28 {
        if rel < 16.0 && moist > 0.30 {
            return ("minecraft:swamp", [92, 130, 82]);
        }
        if moist > 0.24 && var > 0.18 {
            return ("minecraft:flower_forest", [104, 172, 94]);
        }
        if moist > 0.10 && var < -0.22 {
            return ("minecraft:cherry_grove", [218, 164, 186]);
        }
        if moist > -0.10 {
            return ("minecraft:meadow", [122, 174, 94]);
        }
    }

    // 7) Wetlands near low-elevation valleys, rivers, and lakes.
    if rel < 18.0 && moist > 0.24 && temp > -0.08 {
        return if temp > 0.32 {
            ("minecraft:mangrove_swamp", [72, 128, 72])
        } else {
            ("minecraft:swamp", [92, 130, 82])
        };
    }

    // 8) Cold lowlands & hills (snow ONLY where genuinely polar `temp < -0.22`).
    if temp < -0.32 {
        return if moist > 0.14 {
            ("minecraft:snowy_taiga", [156, 184, 180])
        } else if var > 0.28 && rel < 28.0 {
            ("minecraft:ice_spikes", [186, 214, 238])
        } else {
            ("minecraft:snowy_plains", [228, 236, 244])
        };
    }

    // 8b) Cold transition belt (`-0.32 .. -0.10`): buffers snow smoothly into green land
    //     through snowy_taiga, grove, taiga, old_growth_pine_taiga, and old_growth_spruce_taiga.
    if temp < -0.10 {
        return if temp < -0.22 {
            if moist > 0.04 {
                ("minecraft:snowy_taiga", [156, 184, 180])
            } else {
                ("minecraft:grove", [176, 198, 206])
            }
        } else if moist > 0.26 {
            ("minecraft:old_growth_spruce_taiga", [58, 98, 74])
        } else if moist > 0.12 {
            ("minecraft:old_growth_pine_taiga", [64, 108, 78])
        } else {
            ("minecraft:taiga", [74, 122, 86])
        };
    }

    // 9) Cool temperate belts (rich Himalayan foothill forests & meadows).
    if temp < 0.06 {
        return if moist > 0.28 {
            ("minecraft:old_growth_spruce_taiga", [58, 98, 74])
        } else if moist > 0.12 {
            ("minecraft:old_growth_pine_taiga", [64, 108, 78])
        } else if moist > -0.10 {
            if var > 0.28 {
                ("minecraft:meadow", [124, 174, 96])
            } else if var < -0.32 {
                ("minecraft:windswept_forest", [84, 126, 82])
            } else {
                ("minecraft:taiga", [74, 122, 86])
            }
        } else if s.terrain_type == TerrainType::Hills {
            ("minecraft:windswept_gravelly_hills", [128, 132, 124])
        } else {
            ("minecraft:plains", [124, 168, 86])
        };
    }

    // 10) Warm temperate belts (meadows, birch, oak, flower, dark forest, pale garden).
    if temp < 0.28 {
        return if moist > 0.30 {
            if rare > 0.24 {
                ("minecraft:pale_garden", [112, 118, 116])
            } else {
                ("minecraft:dark_forest", [56, 98, 52])
            }
        } else if moist > 0.04 {
            if var > 0.28 {
                ("minecraft:old_growth_birch_forest", [122, 168, 88])
            } else if var > 0.06 {
                ("minecraft:birch_forest", [112, 160, 84])
            } else if var < -0.20 {
                ("minecraft:flower_forest", [104, 168, 92])
            } else if rare < -0.26 {
                ("minecraft:cherry_grove", [218, 164, 186])
            } else {
                ("minecraft:forest", [76, 136, 68])
            }
        } else if var > 0.20 {
            ("minecraft:sunflower_plains", [148, 178, 82])
        } else if var < -0.18 {
            ("minecraft:meadow", [126, 176, 94])
        } else {
            ("minecraft:plains", [132, 176, 84])
        };
    }

    // 11) Hot / arid & tropical belts with smooth desert -> savanna -> sunflower_plains
    //     transitions so deserts blend naturally into greener lands with no hard edge.
    if moist < -0.10 {
        if moist < -0.34 && rare > 0.28 {
            if rare > 0.46 {
                ("minecraft:eroded_badlands", [204, 122, 74])
            } else if var < -0.10 {
                ("minecraft:wooded_badlands", [168, 124, 78])
            } else {
                ("minecraft:badlands", [194, 120, 72])
            }
        } else if temp >= 0.31 && moist < -0.20 {
            ("minecraft:desert", [222, 198, 124])
        } else if moist < -0.14 && var > 0.10 {
            ("minecraft:savanna", [176, 168, 88])
        } else {
            ("minecraft:sunflower_plains", [148, 178, 82])
        }
    } else if moist < 0.12 {
        if s.terrain_type == TerrainType::Hills || (extreme && var > 0.15) {
            ("minecraft:windswept_savanna", [164, 154, 86])
        } else {
            ("minecraft:savanna", [176, 168, 88])
        }
    } else if moist < 0.28 {
        ("minecraft:sparse_jungle", [78, 146, 56])
    } else if var > 0.18 {
        ("minecraft:bamboo_jungle", [94, 156, 52])
    } else {
        ("minecraft:jungle", [58, 126, 44])
    }
}
