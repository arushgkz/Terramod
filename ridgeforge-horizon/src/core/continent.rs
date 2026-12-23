//! Stage 1: Continents, oceans, continental shelves, and coastlines.
//!
//! Combines a domain-warped continental macro field with localized coastal
//! breakup noise and a piecewise smoothstep bathymetry/elevation curve.
//! All evaluation is strictly local to `(x, z)` so chunk borders never seam.

use super::noise::{smoothstep, DomainWarp2, Fbm2};
use super::rng::derive_seed;

/// Default Minecraft-compatible vertical bounds and sea level.
pub const WORLD_MIN_Y: i32 = -64;
pub const WORLD_MAX_Y: i32 = 319;
pub const SEA_LEVEL: i32 = 63;

/// Broad terrain classification produced by Stage 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum LandClass {
    DeepOcean = 0,
    Ocean = 1,
    Shelf = 2,
    Coast = 3,
    Lowland = 4,
    Inland = 5,
}

impl LandClass {
    pub fn as_str(self) -> &'static str {
        match self {
            LandClass::DeepOcean => "deep_ocean",
            LandClass::Ocean => "ocean",
            LandClass::Shelf => "shelf",
            LandClass::Coast => "coast",
            LandClass::Lowland => "lowland",
            LandClass::Inland => "inland",
        }
    }

    pub fn is_ocean(self) -> bool {
        matches!(self, LandClass::DeepOcean | LandClass::Ocean | LandClass::Shelf)
    }
}

/// Landform classification produced by Stage 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TerrainType {
    DeepOcean = 0,
    Ocean = 1,
    Shelf = 2,
    SandyCoast = 3,
    RockyCoast = 4,
    Plains = 5,
    Valley = 6,
    Hills = 7,
    Plateau = 8,
    MountainRange = 9,
}

impl TerrainType {
    pub fn as_str(self) -> &'static str {
        match self {
            TerrainType::DeepOcean => "deep_ocean",
            TerrainType::Ocean => "ocean",
            TerrainType::Shelf => "shelf",
            TerrainType::SandyCoast => "sandy_coast",
            TerrainType::RockyCoast => "rocky_coast",
            TerrainType::Plains => "plains",
            TerrainType::Valley => "valley",
            TerrainType::Hills => "hills",
            TerrainType::Plateau => "plateau",
            TerrainType::MountainRange => "mountain_range",
        }
    }

    pub fn is_ocean(self) -> bool {
        matches!(
            self,
            TerrainType::DeepOcean | TerrainType::Ocean | TerrainType::Shelf
        )
    }
}

/// Terrain generation preset controlling continents, landforms, and erosion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Normal,
    Realistic,
    Fantasy,
    Islands,
    Extreme,
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::Normal,
        Preset::Realistic,
        Preset::Fantasy,
        Preset::Islands,
        Preset::Extreme,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Preset::Normal => "normal",
            Preset::Realistic => "realistic",
            Preset::Fantasy => "fantasy",
            Preset::Islands => "islands",
            Preset::Extreme => "extreme",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(Preset::Normal),
            "realistic" => Some(Preset::Realistic),
            "fantasy" => Some(Preset::Fantasy),
            "islands" => Some(Preset::Islands),
            "extreme" => Some(Preset::Extreme),
            _ => None,
        }
    }
}

/// Configuration for Stages 1–6 terrain generation.
#[derive(Clone, Debug)]
pub struct Config {
    pub seed: u64,
    /// Landform & erosion preset (`Normal` is the default).
    pub preset: Preset,
    /// Approximate width (in blocks) of primary continental masses.
    pub continent_scale: f64,
    /// Target fraction of the world covered by ocean in `(0.05, 0.95)`.
    /// Defaults to `0.55` (~55% ocean, ~45% land).
    pub ocean_ratio: f64,
    /// Domain-warp displacement strength in blocks.
    pub warp_strength: f64,
    /// Amplitude of fine coastline breakup near sea level.
    pub coast_detail: f64,
    /// Sea level height in blocks.
    pub sea_level: i32,
    /// Enable Stage 3 hydraulic + thermal erosion pass.
    pub erosion_enabled: bool,
    /// Multiplier for erosion strength (`1.0` default).
    pub erosion_strength: f64,
    /// Multiplier for mountain & plateau vertical relief (`1.0` default).
    pub mountain_scale: f64,
    /// Enable vanilla structure generation in Horizon (`true` by default so villages,
    /// temples, monuments, ruins, mansions, trial chambers, and strongholds generate).
    /// Note: Horizon `c666da0ce8` currently evaluates structure start biomes/heights
    /// against vanilla `multi_noise`/`noise_settings` until `structure_terrain` is
    /// exposed in `horizon-mod-api`.
    pub structures_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            seed: 0,
            preset: Preset::Normal,
            continent_scale: 1850.0,
            ocean_ratio: 0.55,
            warp_strength: 380.0,
            coast_detail: 0.14,
            sea_level: SEA_LEVEL,
            erosion_enabled: true,
            erosion_strength: 1.0,
            mountain_scale: 1.0,
            structures_enabled: true,
        }
    }
}

impl Config {
    pub fn with_seed(seed: u64) -> Self {
        Self {
            seed,
            ..Self::default()
        }
    }

    pub fn preset(preset: Preset, seed: u64) -> Self {
        match preset {
            Preset::Normal => Self {
                seed,
                preset,
                continent_scale: 1850.0,
                ocean_ratio: 0.55,
                warp_strength: 380.0,
                coast_detail: 0.14,
                erosion_strength: 1.0,
                mountain_scale: 1.0,
                ..Self::default()
            },
            Preset::Realistic => Self {
                seed,
                preset,
                continent_scale: 2450.0,
                ocean_ratio: 0.60,
                warp_strength: 460.0,
                coast_detail: 0.11,
                erosion_strength: 0.90,
                mountain_scale: 0.88,
                ..Self::default()
            },
            Preset::Fantasy => Self {
                seed,
                preset,
                continent_scale: 1550.0,
                ocean_ratio: 0.46,
                warp_strength: 520.0,
                coast_detail: 0.18,
                erosion_strength: 1.15,
                mountain_scale: 1.24,
                ..Self::default()
            },
            Preset::Islands => Self {
                seed,
                preset,
                continent_scale: 1120.0,
                ocean_ratio: 0.78,
                warp_strength: 310.0,
                coast_detail: 0.22,
                erosion_strength: 0.85,
                mountain_scale: 0.92,
                ..Self::default()
            },
            Preset::Extreme => Self {
                seed,
                preset,
                continent_scale: 1850.0,
                ocean_ratio: 0.55,
                warp_strength: 380.0,
                coast_detail: 0.14,
                erosion_strength: 1.45,
                mountain_scale: 1.0,
                ..Self::default()
            },
        }
    }

    pub fn with_ocean_ratio(mut self, ocean_ratio: f64) -> Self {
        self.ocean_ratio = ocean_ratio.clamp(0.05, 0.95);
        self
    }

    pub fn with_erosion(mut self, enabled: bool) -> Self {
        self.erosion_enabled = enabled;
        self
    }
}

/// Full Stage 1–3 sample at a single world column `(x, z)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainSample {
    pub x: i32,
    pub z: i32,
    /// Signed continentalness in `[-1.0, 1.0]`. Values `<= 0.0` are below sea level.
    pub continentalness: f64,
    /// Floating-point surface height prior to integer rounding.
    pub height_f: f64,
    /// Final integer block height clamped to `[WORLD_MIN_Y, WORLD_MAX_Y]`.
    pub height: i32,
    /// Broad Stage 1 classification.
    pub land_class: LandClass,
    /// Stage 2/3 landform classification.
    pub terrain_type: TerrainType,
    /// Distance-to-coast proxy (0 near shorelines, larger inland/offshore).
    pub coast_band: f64,
    /// Mountain ridge belt intensity in `[0.0, 1.0]`.
    pub ridge: f64,
    /// Variable beach width factor in `[0.0, 1.0]` (`0.0` = no sand).
    pub beach_width: f64,
    /// Whether this column has a sandy beach at the shoreline.
    pub has_beach: bool,
    /// Branching valley/canyon intensity in `[0.0, 1.0]`.
    pub valley: f64,
    /// Height delta applied by Stage 3 erosion (negative = carved, positive = deposited).
    pub erosion: f64,
    /// Stage 4 river/lake water surface elevation (if `is_river || is_lake`).
    pub water_surface: Option<i32>,
    /// True if this column is inside a connected river channel.
    pub is_river: bool,
    /// True if this column is inside an inland lake.
    pub is_lake: bool,
    /// True if this river column plunges steeply (waterfall drop).
    pub is_waterfall: bool,
    /// Upstream drainage flow accumulation proxy (larger = wider trunk river).
    pub river_flow: f32,
    /// Stage 5 temperature in `[-1.0, 1.0]`.
    pub temperature: f32,
    /// Stage 5 moisture/humidity in `[-1.0, 1.0]`.
    pub moisture: f32,
    /// Stage 5 real Minecraft 26.3 biome identifier.
    pub biome_id: &'static str,
}

/// Approximate inverse standard normal CDF (Beasley-Springer-Moro style)
/// used to translate target `ocean_ratio` into a continentalness shift.
fn inv_normal_cdf(p: f64) -> f64 {
    let p = p.clamp(0.01, 0.99);
    // Rational approximation (Abramowitz & Stegun 26.2.23).
    let (sign, q) = if p < 0.5 { (-1.0, p) } else { (1.0, 1.0 - p) };
    let t = (-2.0 * q.ln()).sqrt();
    let num = 2.515517 + 0.802853 * t + 0.010328 * t * t;
    let den = 1.0 + 1.432788 * t + 0.189269 * t * t + 0.001308 * t * t * t;
    sign * (t - num / den)
}

/// Stage 1 continent & coastline generator.
#[derive(Clone, Debug)]
pub struct ContinentGenerator {
    config: Config,
    continent_bias: f64,
    warp: DomainWarp2,
    macro_noise: Fbm2,
    archipelago: Fbm2,
    coast_breakup: Fbm2,
    plain_undulation: Fbm2,
    beach_variation: Fbm2,
}

impl ContinentGenerator {
    pub fn new(config: Config) -> Self {
        let seed = config.seed;
        let base_freq = 1.0 / config.continent_scale.max(200.0);
        // Calibrated across 8 seeds × 16384×16384 blocks (see calibration test).
        // Empirical std-dev of `macro_noise * 1.38 + archipelago * 0.24` ≈ 0.30,
        // with mean offset near 0.00 so default `ocean_ratio = 0.55` averages ~55%.
        let target_ocean = config.ocean_ratio.clamp(0.05, 0.95);
        let continent_bias = -0.30 * inv_normal_cdf(target_ocean);
        Self {
            continent_bias,
            warp: DomainWarp2::new(
                derive_seed(seed, 0x1001),
                3,
                base_freq * 1.15,
                config.warp_strength,
            ),
            macro_noise: Fbm2::new(derive_seed(seed, 0x2002), 5, base_freq, 2.02, 0.50),
            archipelago: Fbm2::new(
                derive_seed(seed, 0x3003),
                3,
                base_freq * 3.1,
                2.08,
                0.52,
            ),
            coast_breakup: Fbm2::new(
                derive_seed(seed, 0x4004),
                4,
                base_freq * 6.5,
                2.05,
                0.50,
            ),
            plain_undulation: Fbm2::new(
                derive_seed(seed, 0x5005),
                3,
                base_freq * 9.0,
                2.00,
                0.48,
            ),
            beach_variation: Fbm2::new(
                derive_seed(seed, 0x6006),
                3,
                base_freq * 5.2,
                2.03,
                0.50,
            ),
            config,
        }
    }

    /// Sample variable beach width in `[0.0, 1.0]`.
    /// Values around `0.0` produce rocky/grassy coastlines with no sand.
    #[inline]
    pub fn sample_beach_width(&self, x: f64, z: f64) -> f64 {
        let n = self.beach_variation.sample(x, z);
        // Roughly 30–35% of coastlines have no sand, the rest vary from narrow to wide.
        smoothstep(-0.10, 0.55, n)
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Computed continentalness bias derived from `config.ocean_ratio`.
    #[inline]
    pub fn continent_bias(&self) -> f64 {
        self.continent_bias
    }

    /// Evaluate continentalness in `[-1.0, 1.0]` at world coordinates `(x, z)`.
    #[inline]
    pub fn sample_continentalness(&self, x: f64, z: f64) -> f64 {
        let (wx, wz) = self.warp.warp(x, z);

        // Stretch the macro field slightly so landmasses feel broad and sweeping.
        let base = self.macro_noise.sample(wx, wz) * 1.38;
        let islands = self.archipelago.sample(wx * 1.05, wz * 1.05) * 0.24;
        let raw = base + islands + self.continent_bias;

        // Apply coastal breakup strongest around the shoreline band (`raw` near 0)
        // so deep oceans and inland interiors stay clean and coherent.
        let shore_weight = 1.0 - smoothstep(0.0, 0.42, raw.abs());
        let breakup = self.coast_breakup.sample(x, z) * self.config.coast_detail * shore_weight;

        (raw + breakup).clamp(-1.0, 1.0)
    }

    /// Map continentalness to a smooth base surface elevation (float blocks).
    #[inline]
    pub fn sample_base_height(&self, c: f64, x: f64, z: f64) -> f64 {
        self.shape_height(c, x, z)
    }

    /// Map continentalness to a smooth base surface elevation (float blocks).
    #[inline]
    fn shape_height(&self, c: f64, x: f64, z: f64) -> f64 {
        let sea = self.config.sea_level as f64;
        let micro = self.plain_undulation.sample(x, z);

        // Smooth piecewise curve from abyssal plain → ocean → shelf → shoreline → inland base.
        // Note: Horizon/vanilla `sea_level = 63` fills water at `y <= 62` (`y < sea_level`),
        // so continental shelves sit cleanly at `51..59` (3–11 blocks deep) instead of vast
        // 1-block-deep `y = 62` puddles.
        let h = if c < -0.45 {
            // Deep ocean floor: sea - 44 .. sea - 25 (19..38)
            let t = smoothstep(-1.0, -0.45, c);
            (sea - 44.0) + t * 19.0 + micro * 2.4
        } else if c < -0.14 {
            // Ocean basin: sea - 25 .. sea - 12 (38..51)
            let t = smoothstep(-0.45, -0.14, c);
            (sea - 25.0) + t * 13.0 + micro * 1.9
        } else if c < -0.02 {
            // Continental shelf: sea - 12 .. sea - 4 (51..59)
            let t = smoothstep(-0.14, -0.02, c);
            (sea - 12.0) + t * 8.0 + micro * 0.9
        } else if c < 0.045 {
            // Coastline & gentle beach rise: sea - 4 .. sea + 3 (59..66)
            let t = smoothstep(-0.02, 0.045, c);
            (sea - 4.0) + t * 7.0 + micro * 0.55
        } else if c < 0.28 {
            // Coastal lowlands: sea + 3 .. sea + 16 (66..79)
            let t = smoothstep(0.045, 0.28, c);
            (sea + 3.0) + t * 13.0 + micro * (2.0 + t * 2.2)
        } else {
            // Broad inland continental base: sea + 16 .. sea + 35 (79..98)
            let t = smoothstep(0.28, 1.0, c);
            (sea + 16.0) + t * 19.0 + micro * 4.5
        };

        h.clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64)
    }

    #[inline]
    pub fn classify(&self, c: f64, height: i32) -> LandClass {
        let sea = self.config.sea_level;
        if c < -0.45 {
            LandClass::DeepOcean
        } else if c < -0.14 {
            LandClass::Ocean
        } else if height < sea {
            LandClass::Shelf
        } else if c < 0.045 || height <= sea + 2 {
            LandClass::Coast
        } else if c < 0.28 {
            LandClass::Lowland
        } else {
            LandClass::Inland
        }
    }

    /// Sample full Stage 1 terrain data at integer world coordinates `(x, z)`.
    #[inline]
    pub fn sample(&self, x: i32, z: i32) -> TerrainSample {
        let xf = x as f64;
        let zf = z as f64;
        let c = self.sample_continentalness(xf, zf);
        let height_f = self.shape_height(c, xf, zf);
        let height = height_f.round().clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64) as i32;
        let land_class = self.classify(c, height);
        let beach_width = self.sample_beach_width(xf, zf);
        let coast_limit = 0.015 + beach_width * 0.055;
        let has_beach =
            !land_class.is_ocean() && beach_width > 0.05 && c < coast_limit && height <= self.config.sea_level + 4;
        let terrain_type = match land_class {
            LandClass::DeepOcean => TerrainType::DeepOcean,
            LandClass::Ocean => TerrainType::Ocean,
            LandClass::Shelf => TerrainType::Shelf,
            LandClass::Coast if has_beach => TerrainType::SandyCoast,
            LandClass::Coast => TerrainType::RockyCoast,
            LandClass::Lowland | LandClass::Inland => TerrainType::Plains,
        };
        TerrainSample {
            x,
            z,
            continentalness: c,
            height_f,
            height,
            land_class,
            terrain_type,
            coast_band: c.abs(),
            ridge: 0.0,
            beach_width,
            has_beach,
            valley: 0.0,
            erosion: 0.0,
            water_surface: None,
            is_river: false,
            is_lake: false,
            is_waterfall: false,
            river_flow: 0.0,
            temperature: 0.0,
            moisture: 0.0,
            biome_id: "minecraft:ocean",
        }
    }
}
