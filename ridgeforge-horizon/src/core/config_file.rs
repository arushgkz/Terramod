//! Zero-dependency TOML config file parser, validator, and documented writer.

use super::continent::{Config, Preset};
use std::fmt;
use std::fs;
use std::path::Path;

/// Validation or parse error returned when reading a `ridgeforge.toml` config file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "config error on line {line}: {}", self.message)
        } else {
            write!(f, "config error: {}", self.message)
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Validate all configuration ranges, returning a descriptive error on bad input.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !self.continent_scale.is_finite() || self.continent_scale < 200.0 || self.continent_scale > 16_000.0 {
            return Err(ConfigError {
                line: None,
                message: format!(
                    "continent_scale must be between 200 and 16000 (got {})",
                    self.continent_scale
                ),
            });
        }
        if !self.ocean_ratio.is_finite() || self.ocean_ratio <= 0.05 || self.ocean_ratio >= 0.95 {
            return Err(ConfigError {
                line: None,
                message: format!(
                    "ocean_ratio must be strictly between 0.05 and 0.95 (got {})",
                    self.ocean_ratio
                ),
            });
        }
        if !self.warp_strength.is_finite() || self.warp_strength < 0.0 || self.warp_strength > 2_000.0 {
            return Err(ConfigError {
                line: None,
                message: format!(
                    "warp_strength must be between 0 and 2000 (got {})",
                    self.warp_strength
                ),
            });
        }
        if !self.coast_detail.is_finite() || self.coast_detail < 0.0 || self.coast_detail > 0.6 {
            return Err(ConfigError {
                line: None,
                message: format!(
                    "coast_detail must be between 0.0 and 0.6 (got {})",
                    self.coast_detail
                ),
            });
        }
        if self.sea_level < -32 || self.sea_level > 160 {
            return Err(ConfigError {
                line: None,
                message: format!(
                    "sea_level must be between -32 and 160 (got {})",
                    self.sea_level
                ),
            });
        }
        if !self.erosion_strength.is_finite() || self.erosion_strength < 0.0 || self.erosion_strength > 2.5 {
            return Err(ConfigError {
                line: None,
                message: format!(
                    "erosion_strength must be between 0.0 and 2.5 (got {})",
                    self.erosion_strength
                ),
            });
        }
        if !self.mountain_scale.is_finite() || self.mountain_scale < 0.25 || self.mountain_scale > 2.0 {
            return Err(ConfigError {
                line: None,
                message: format!(
                    "mountain_scale must be between 0.25 and 2.0 (got {})",
                    self.mountain_scale
                ),
            });
        }
        Ok(())
    }

    /// Serialize this configuration as a clearly commented TOML document.
    pub fn to_toml(&self) -> String {
        format!(
            "\
# RidgeForge terrain generation configuration
# Valid presets: \"normal\" (default), \"realistic\", \"fantasy\", \"islands\", \"extreme\"

# Deterministic world seed (unsigned 64-bit integer)
seed = {seed}

# Preset profile; setting keys below overrides the preset's defaults
preset = \"{preset}\"

# Approximate width (in blocks) of primary continental masses [200..16000]
continent_scale = {continent_scale:.1}

# Target ocean fraction strictly between 0.05 and 0.95 (0.55 ≈ 55% ocean / 45% land)
ocean_ratio = {ocean_ratio:.3}

# Domain-warp displacement (in blocks) shaping peninsulas and bays [0..2000]
warp_strength = {warp_strength:.1}

# Fine shoreline breakup noise near sea level [0.0..0.6]
coast_detail = {coast_detail:.3}

# Sea level block elevation [-32..160]
sea_level = {sea_level}

# Enable Stage 3 hydraulic + thermal erosion
erosion_enabled = {erosion_enabled}

# Erosion strength multiplier [0.0..2.5]
erosion_strength = {erosion_strength:.2}

# Vertical relief multiplier for mountains and plateaus [0.25..2.0]
mountain_scale = {mountain_scale:.2}

# Enable vanilla structures in Horizon (true by default so villages, temples,
# ruins, outposts, mansions, monuments, trial chambers, and strongholds generate).
# Note: Horizon c666da0ce8 currently places structure starts using vanilla
# multi_noise/noise_settings until structure_terrain is exposed in horizon-mod-api.
structures_enabled = {structures_enabled}
",
            seed = self.seed,
            preset = self.preset.as_str(),
            continent_scale = self.continent_scale,
            ocean_ratio = self.ocean_ratio,
            warp_strength = self.warp_strength,
            coast_detail = self.coast_detail,
            sea_level = self.sea_level,
            erosion_enabled = self.erosion_enabled,
            erosion_strength = self.erosion_strength,
            mountain_scale = self.mountain_scale,
            structures_enabled = self.structures_enabled,
        )
    }

    /// Parse and validate a `ridgeforge.toml` string.
    /// Safe defaults come from `Config::default()` (or the specified `preset`).
    pub fn from_toml(input: &str) -> Result<Self, ConfigError> {
        let mut entries: Vec<(usize, String, String)> = Vec::new();
        for (idx, raw_line) in input.lines().enumerate() {
            let line_no = idx + 1;
            let stripped = raw_line.split('#').next().unwrap_or("").trim();
            if stripped.is_empty() {
                continue;
            }
            let (k, v) = stripped.split_once('=').ok_or_else(|| ConfigError {
                line: Some(line_no),
                message: format!("expected key = value, got '{stripped}'"),
            })?;
            entries.push((line_no, k.trim().to_string(), v.trim().to_string()));
        }

        // Apply `preset` (and `seed`) first so explicit overrides take precedence.
        let mut seed = 0_u64;
        let mut preset = Preset::Normal;
        for (line_no, k, v) in &entries {
            match k.as_str() {
                "seed" => {
                    seed = v.parse::<u64>().map_err(|_| ConfigError {
                        line: Some(*line_no),
                        message: format!("invalid seed integer '{v}'"),
                    })?;
                }
                "preset" => {
                    let clean = v.trim_matches('"').trim_matches('\'');
                    preset = Preset::parse(clean).ok_or_else(|| ConfigError {
                        line: Some(*line_no),
                        message: format!(
                            "unknown preset '{clean}' (expected normal, realistic, fantasy, islands, or extreme)"
                        ),
                    })?;
                }
                _ => {}
            }
        }

        let mut cfg = Config::preset(preset, seed);
        for (line_no, k, v) in entries {
            match k.as_str() {
                "seed" | "preset" => {}
                "continent_scale" => {
                    cfg.continent_scale = v.parse::<f64>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid float for continent_scale: '{v}'"),
                    })?;
                }
                "ocean_ratio" => {
                    cfg.ocean_ratio = v.parse::<f64>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid float for ocean_ratio: '{v}'"),
                    })?;
                }
                "warp_strength" => {
                    cfg.warp_strength = v.parse::<f64>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid float for warp_strength: '{v}'"),
                    })?;
                }
                "coast_detail" => {
                    cfg.coast_detail = v.parse::<f64>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid float for coast_detail: '{v}'"),
                    })?;
                }
                "sea_level" => {
                    cfg.sea_level = v.parse::<i32>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid integer for sea_level: '{v}'"),
                    })?;
                }
                "erosion_enabled" => {
                    cfg.erosion_enabled = v.parse::<bool>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid boolean for erosion_enabled: '{v}'"),
                    })?;
                }
                "erosion_strength" => {
                    cfg.erosion_strength = v.parse::<f64>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid float for erosion_strength: '{v}'"),
                    })?;
                }
                "mountain_scale" => {
                    cfg.mountain_scale = v.parse::<f64>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid float for mountain_scale: '{v}'"),
                    })?;
                }
                "structures_enabled" => {
                    cfg.structures_enabled = v.parse::<bool>().map_err(|_| ConfigError {
                        line: Some(line_no),
                        message: format!("invalid boolean for structures_enabled: '{v}'"),
                    })?;
                }
                other => {
                    return Err(ConfigError {
                        line: Some(line_no),
                        message: format!("unknown config key '{other}'"),
                    });
                }
            }
        }

        cfg.validate()?;
        Ok(cfg)
    }

    /// Write a documented `ridgeforge.toml` file to `path`.
    pub fn save_toml<P: AsRef<Path>>(&self, path: P) -> std::io::Result<()> {
        fs::write(path, self.to_toml())
    }

    /// Read and validate `path`, returning `Config::default()` if the file does not exist.
    pub fn load_or_default<P: AsRef<Path>>(path: P) -> Result<Self, ConfigError> {
        let p = path.as_ref();
        if !p.exists() {
            return Ok(Config::default());
        }
        let text = fs::read_to_string(p).map_err(|e| ConfigError {
            line: None,
            message: format!("failed to read {}: {e}", p.display()),
        })?;
        Config::from_toml(&text)
    }
}
