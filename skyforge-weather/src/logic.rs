//! Pure deterministic calendar, weather spell, snow stacking, and seasonal palette
//! logic for SkyForge Weather. Zero Horizon dependencies so every function is
//! unit-testable with plain `rustc --test`.

/// Maximum number of full snow blocks that can stack above base solid ground.
pub const MAX_SNOW_STACK_BLOCKS: i32 = 3;

/// Default number of in-game days per month (12 months * 25 days = 300 days/year).
pub const DEFAULT_DAYS_PER_MONTH: i64 = 25;

/// In-game ticks per Minecraft day.
pub const TICKS_PER_DAY: i64 = 24_000;

/// High-altitude snowline outside pre-winter/winter.
pub const SUMMER_SNOWLINE_Y: i32 = 168;

/// Lowered snowline during Pre-winter/Hemant.
pub const PREWINTER_SNOWLINE_Y: i32 = 144;

/// Lowest snowline during Winter/Shishir.
pub const WINTER_SNOWLINE_Y: i32 = 120;

/// SplitMix64 fast deterministic PRNG step.
#[inline]
pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Deterministic integer in `[min, max]` inclusive derived from `seed`.
#[inline]
fn roll_range(seed: u64, min: i64, max: i64) -> i64 {
    if max <= min {
        return min;
    }
    let span = (max - min + 1) as u64;
    min + (splitmix64(seed) % span) as i64
}

/// User configuration loaded from `config/skyforge.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkyForgeConfig {
    /// Number of in-game days in one calendar month (`>= 1`, default `25`).
    /// 1 year = `12 * days_per_month` days, 1 season = `2 * days_per_month` days.
    pub days_per_month: i64,
    /// Optional deterministic salt for weather spell generation.
    pub weather_seed: u64,
}

impl Default for SkyForgeConfig {
    fn default() -> Self {
        Self {
            days_per_month: DEFAULT_DAYS_PER_MONTH,
            weather_seed: 0x5EED_C1A0_2026_0001,
        }
    }
}

impl SkyForgeConfig {
    pub fn days_per_season(&self) -> i64 {
        self.days_per_month.max(1) * 2
    }

    pub fn days_per_year(&self) -> i64 {
        self.days_per_month.max(1) * 12
    }

    /// Minimal zero-dependency TOML parser for `config/skyforge.toml`.
    pub fn from_toml(text: &str) -> Self {
        let mut cfg = Self::default();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "days_per_month" => {
                        if let Ok(n) = val.parse::<i64>() {
                            cfg.days_per_month = n.clamp(1, 365);
                        }
                    }
                    "weather_seed" => {
                        if let Ok(s) = val.parse::<u64>() {
                            cfg.weather_seed = s;
                        }
                    }
                    _ => {}
                }
            }
        }
        cfg
    }

    pub fn to_toml(&self) -> String {
        format!(
            "\
# SkyForge Weather configuration
# 1 year = 12 months, 1 season = 2 months.
# Default days_per_month = 25 -> 300 in-game days/year, 50 days/season.
days_per_month = {days}

# Deterministic seed salt for seasonal weather spells.
weather_seed = {seed}
",
            days = self.days_per_month.max(1),
            seed = self.weather_seed,
        )
    }
}

/// The six Indian seasons (2 months each).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Season {
    Spring = 0,    // Vasant, months 1-2
    Summer = 1,    // Grishma, months 3-4
    Monsoon = 2,   // Varsha, months 5-6
    Autumn = 3,    // Sharad, months 7-8
    PreWinter = 4, // Hemant, months 9-10
    Winter = 5,    // Shishir, months 11-12
}

impl Season {
    pub const ALL: [Season; 6] = [
        Season::Spring,
        Season::Summer,
        Season::Monsoon,
        Season::Autumn,
        Season::PreWinter,
        Season::Winter,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(idx: i64) -> Self {
        match idx.rem_euclid(6) {
            0 => Season::Spring,
            1 => Season::Summer,
            2 => Season::Monsoon,
            3 => Season::Autumn,
            4 => Season::PreWinter,
            _ => Season::Winter,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Season::Spring => "Spring/Vasant",
            Season::Summer => "Summer/Grishma",
            Season::Monsoon => "Monsoon/Varsha",
            Season::Autumn => "Autumn/Sharad",
            Season::PreWinter => "Pre-winter/Hemant",
            Season::Winter => "Winter/Shishir",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Season::Spring => "spring",
            Season::Summer => "summer",
            Season::Monsoon => "monsoon",
            Season::Autumn => "autumn",
            Season::PreWinter => "prewinter",
            Season::Winter => "winter",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "spring" | "vasant" => Some(Season::Spring),
            "summer" | "grishma" => Some(Season::Summer),
            "monsoon" | "varsha" => Some(Season::Monsoon),
            "autumn" | "sharad" => Some(Season::Autumn),
            "prewinter" | "pre-winter" | "pre_winter" | "hemant" => Some(Season::PreWinter),
            "winter" | "shishir" => Some(Season::Winter),
            _ => None,
        }
    }

    /// Seasonal snowline elevation (Y). Lowers from 168 to 120 in Winter/Shishir.
    pub fn snowline_y(self) -> i32 {
        match self {
            Season::PreWinter => PREWINTER_SNOWLINE_Y,
            Season::Winter => WINTER_SNOWLINE_Y,
            _ => SUMMER_SNOWLINE_Y,
        }
    }

    /// Below this altitude outside cold biomes, clear weather slowly thaws snow layers.
    pub fn thaw_below_y(self) -> i32 {
        self.snowline_y() - 16
    }

    /// Weather spell probability table (%) — every season totals strictly to 100.
    pub fn weather_chances(self) -> &'static [(WeatherPhase, u32)] {
        match self {
            Season::Spring => &[
                (WeatherPhase::Clear, 70),
                (WeatherPhase::Rain, 20),
                (WeatherPhase::Thunderstorm, 5),
                (WeatherPhase::Fog, 5),
            ],
            Season::Summer => &[
                (WeatherPhase::Clear, 50),
                (WeatherPhase::Heatwave, 35),
                (WeatherPhase::Thunderstorm, 10),
                (WeatherPhase::Rain, 5),
            ],
            Season::Monsoon => &[
                (WeatherPhase::Clear, 10),
                (WeatherPhase::Rain, 65),
                (WeatherPhase::Thunderstorm, 25),
            ],
            Season::Autumn => &[
                (WeatherPhase::Clear, 75),
                (WeatherPhase::Rain, 15),
                (WeatherPhase::Fog, 10),
            ],
            Season::PreWinter => &[
                (WeatherPhase::Clear, 60),
                (WeatherPhase::Fog, 30),
                (WeatherPhase::Snow, 10),
            ],
            Season::Winter => &[
                (WeatherPhase::Clear, 40),
                (WeatherPhase::Fog, 15),
                (WeatherPhase::Snow, 30),
                (WeatherPhase::Blizzard, 15),
            ],
        }
    }

    /// Seasonal RGB tint overrides (`0xRRGGBB`) for grass, foliage, dry foliage, and water.
    /// `None` keeps the biome's default colour.
    pub fn biome_tint(self) -> SeasonalTint {
        match self {
            Season::Spring => SeasonalTint {
                grass: 0x79C05A,
                foliage: 0x59AE30,
                dry_foliage: 0x8BA54C,
                water: 0x3F76E4,
            },
            Season::Summer => SeasonalTint {
                grass: 0x8EB949,
                foliage: 0x62A82C,
                dry_foliage: 0xA89F48,
                water: 0x3A83D9,
            },
            Season::Monsoon => SeasonalTint {
                grass: 0x4E9E3D,
                foliage: 0x3B8A2A,
                dry_foliage: 0x5E7F3B,
                water: 0x2E628E,
            },
            Season::Autumn => SeasonalTint {
                grass: 0xB89A4B,
                foliage: 0xD27D2C,
                dry_foliage: 0xB85D2B,
                water: 0x446E96,
            },
            Season::PreWinter => SeasonalTint {
                grass: 0x99955E,
                foliage: 0x8B7C4D,
                dry_foliage: 0x8C6B43,
                water: 0x42698A,
            },
            Season::Winter => SeasonalTint {
                grass: 0x7F9286,
                foliage: 0x677A72,
                dry_foliage: 0x737B78,
                water: 0x395B7A,
            },
        }
    }
}

/// Seasonal biome tint colours (`0xRRGGBB`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeasonalTint {
    pub grass: u32,
    pub foliage: u32,
    pub dry_foliage: u32,
    pub water: u32,
}

/// Weather state tracked across the calendar & spell system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WeatherPhase {
    #[default]
    Clear,
    Rain,
    Thunderstorm,
    Heatwave,
    Fog,
    Snow,
    Blizzard,
}

impl WeatherPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            WeatherPhase::Clear => "clear",
            WeatherPhase::Rain => "rain",
            WeatherPhase::Thunderstorm => "thunderstorm",
            WeatherPhase::Heatwave => "heatwave",
            WeatherPhase::Fog => "fog",
            WeatherPhase::Snow => "snow",
            WeatherPhase::Blizzard => "blizzard",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "clear" | "sun" | "sunny" => Some(WeatherPhase::Clear),
            "rain" | "rainy" => Some(WeatherPhase::Rain),
            "storm" | "thunder" | "thunderstorm" => Some(WeatherPhase::Thunderstorm),
            "heatwave" | "heat" => Some(WeatherPhase::Heatwave),
            "fog" | "foggy" | "mist" => Some(WeatherPhase::Fog),
            "snow" | "snowy" => Some(WeatherPhase::Snow),
            "blizzard" => Some(WeatherPhase::Blizzard),
            _ => None,
        }
    }

    pub fn is_precipitating(self) -> bool {
        matches!(
            self,
            WeatherPhase::Rain
                | WeatherPhase::Thunderstorm
                | WeatherPhase::Snow
                | WeatherPhase::Blizzard
        )
    }

    pub fn is_snowy(self) -> bool {
        matches!(self, WeatherPhase::Snow | WeatherPhase::Blizzard)
    }
}

/// Exact calendar date derived deterministically from `level.clock_time`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarDate {
    /// Zero-based total in-game day since world creation (`clock_time / 24000`).
    pub total_day: i64,
    /// 1-based year number.
    pub year: i64,
    /// 1-based month number (`1..=12`).
    pub month: i64,
    /// 1-based day inside the current month (`1..=days_per_month`).
    pub day_of_month: i64,
    /// 0-based day inside the current season (`0..days_per_season`).
    pub day_of_season: i64,
    /// Number of days in one season (`2 * days_per_month`).
    pub days_per_season: i64,
    /// Active Indian season.
    pub season: Season,
    /// Tick of day (`0..24000`).
    pub tick_of_day: i64,
}

/// Compute the exact calendar date from a world clock timestamp.
pub fn calendar_from_clock(clock_time: i64, days_per_month: i64) -> CalendarDate {
    let dpm = days_per_month.max(1);
    let dps = dpm * 2;
    let dpy = dpm * 12;
    let total_day = clock_time.div_euclid(TICKS_PER_DAY);
    let tick_of_day = clock_time.rem_euclid(TICKS_PER_DAY);
    let year_idx = total_day.div_euclid(dpy);
    let day_of_year = total_day.rem_euclid(dpy);
    let month_idx = day_of_year / dpm; // 0..11
    let day_of_month = (day_of_year % dpm) + 1; // 1..=dpm
    let season = Season::from_index(month_idx / 2);
    let day_of_season = day_of_year % dps;

    CalendarDate {
        total_day,
        year: year_idx + 1,
        month: month_idx + 1,
        day_of_month,
        day_of_season,
        days_per_season: dps,
        season,
        tick_of_day,
    }
}

/// Resolved spell active on a specific calendar day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveSpell {
    /// Core spell identity (e.g., `Thunderstorm` even during its rain lead-in day).
    pub core_weather: WeatherPhase,
    /// Actual active weather on this specific day (includes rain/snow ramp-in and ease-out!).
    pub effective_weather: WeatherPhase,
    /// 0-based index of the current day within this spell.
    pub day_in_spell: i64,
    /// Total length of this spell in days (including any lead-in/ease-out, capped by season end).
    pub spell_days: i64,
    /// Days remaining after today (0 = last day of this spell).
    pub days_left: i64,
    /// True during a brief dry lull inside a multi-day `Rain` spell.
    pub is_rain_break: bool,
}

/// Choose a weather phase from `season`'s chance table, never repeating `prev` when
/// another option exists.
fn pick_next_weather(season: Season, prev: Option<WeatherPhase>, seed: u64) -> WeatherPhase {
    let table = season.weather_chances();
    let eligible_total: u32 = table
        .iter()
        .filter(|(w, _)| Some(*w) != prev)
        .map(|(_, c)| *c)
        .sum();
    if eligible_total == 0 {
        return table[0].0;
    }
    let mut pick = (splitmix64(seed) % eligible_total as u64) as u32;
    for &(w, chance) in table {
        if Some(w) == prev {
            continue;
        }
        if pick < chance {
            return w;
        }
        pick -= chance;
    }
    table[0].0
}

/// Compute total spell length in days (core duration + ramp-in/ease-out for severe storms).
fn spell_duration(season: Season, weather: WeatherPhase, seed: u64) -> (i64, i64, i64) {
    // Returns (lead_in_days, core_days, ease_out_days).
    match weather {
        WeatherPhase::Clear => (0, roll_range(seed, 3, 7), 0),
        WeatherPhase::Rain => {
            if season == Season::Monsoon {
                (0, roll_range(seed, 5, 10), 0)
            } else {
                (0, roll_range(seed, 3, 6), 0)
            }
        }
        WeatherPhase::Thunderstorm => (1, roll_range(seed, 1, 2), 1),
        WeatherPhase::Heatwave => (0, roll_range(seed, 4, 8), 0),
        WeatherPhase::Fog => (0, roll_range(seed, 2, 4), 0),
        WeatherPhase::Snow => (0, roll_range(seed, 2, 5), 0),
        WeatherPhase::Blizzard => (1, roll_range(seed, 1, 3), 1),
    }
}

/// Deterministically resolve the active weather spell for `date` from the world clock.
/// Guaranteed identical after restarts or sleeping.
pub fn resolve_spell(date: CalendarDate, weather_seed: u64, season_override: Option<Season>) -> ActiveSpell {
    let season = season_override.unwrap_or(date.season);
    let mut cursor = 0_i64;
    let mut spell_idx = 0_u64;
    let mut prev: Option<WeatherPhase> = None;

    let season_seed = splitmix64(
        weather_seed
            ^ (date.year as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (season.index() as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9),
    );

    while cursor < date.days_per_season {
        let s_pick = splitmix64(season_seed ^ spell_idx.wrapping_mul(0x94D0_49BB_1331_11EB));
        let s_len = splitmix64(s_pick ^ 0xA24B_AED4_963E_E407);
        let core_weather = pick_next_weather(season, prev, s_pick);
        let (lead_in, core_days, ease_out) = spell_duration(season, core_weather, s_len);
        let raw_total = lead_in + core_days + ease_out;
        let remaining_in_season = date.days_per_season - cursor;
        let total = raw_total.min(remaining_in_season).max(1);

        if date.day_of_season < cursor + total {
            let day_in_spell = date.day_of_season - cursor;
            let days_left = total - day_in_spell - 1;

            // Ramp gradually into and out of Thunderstorm (Rain) and Blizzard (Snow).
            let effective_weather = match core_weather {
                WeatherPhase::Thunderstorm => {
                    if total >= 3 && (day_in_spell < lead_in || day_in_spell >= total - ease_out) {
                        WeatherPhase::Rain
                    } else {
                        WeatherPhase::Thunderstorm
                    }
                }
                WeatherPhase::Blizzard => {
                    if total >= 3 && (day_in_spell < lead_in || day_in_spell >= total - ease_out) {
                        WeatherPhase::Snow
                    } else {
                        WeatherPhase::Blizzard
                    }
                }
                other => other,
            };

            // Short deterministic breaks inside multi-day Rain spells so it doesn't pour nonstop.
            let is_rain_break = if effective_weather == WeatherPhase::Rain && total >= 3 {
                let block = date.tick_of_day / 4_000; // 6 windows per in-game day (3m20s each).
                let br_seed = splitmix64(
                    s_len ^ (day_in_spell as u64).rotate_left(17) ^ (block as u64).rotate_left(31),
                );
                // ~20% chance of a brief dry break outside Monsoon, ~12% in Monsoon.
                let break_pct = if season == Season::Monsoon { 12 } else { 20 };
                // Never break on the first window of day 0 so the spell starts noticeably wet.
                !(day_in_spell == 0 && block == 0) && (br_seed % 100) < break_pct
            } else {
                false
            };

            return ActiveSpell {
                core_weather,
                effective_weather,
                day_in_spell,
                spell_days: total,
                days_left,
                is_rain_break,
            };
        }

        cursor += total;
        prev = Some(core_weather);
        spell_idx += 1;
    }

    // Unreachable for days_per_season >= 1, safe fallback.
    ActiveSpell {
        core_weather: WeatherPhase::Clear,
        effective_weather: WeatherPhase::Clear,
        day_in_spell: 0,
        spell_days: 1,
        days_left: 0,
        is_rain_break: false,
    }
}

/// Broad biome climate category used to decide snow vs rain vs dry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BiomeClimate {
    ColdSnow,
    DryNoRain,
    TemperateRain,
}

/// Classify a Minecraft 26.4.1 biome ID and altitude against the active seasonal snowline.
pub fn classify_biome_seasonal(biome: &str, y: i32, season: Season) -> BiomeClimate {
    let b = biome.strip_prefix("minecraft:").unwrap_or(biome);

    if matches!(
        b,
        "desert"
            | "badlands"
            | "eroded_badlands"
            | "wooded_badlands"
            | "savanna"
            | "savanna_plateau"
            | "windswept_savanna"
    ) {
        return BiomeClimate::DryNoRain;
    }

    if matches!(
        b,
        "snowy_plains"
            | "ice_spikes"
            | "snowy_taiga"
            | "snowy_beach"
            | "snowy_slopes"
            | "grove"
            | "frozen_peaks"
            | "jagged_peaks"
            | "frozen_ocean"
            | "deep_frozen_ocean"
            | "frozen_river"
    ) {
        return BiomeClimate::ColdSnow;
    }

    if y >= season.snowline_y() {
        return BiomeClimate::ColdSnow;
    }

    BiomeClimate::TemperateRain
}

/// Return `true` if `block_id` is a vanilla crop affected by rain/heatwave/storms.
pub fn is_rain_crop(block_id: &str) -> bool {
    let b = block_id.strip_prefix("minecraft:").unwrap_or(block_id);
    matches!(
        b,
        "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "pumpkin_stem"
            | "melon_stem"
            | "torchflower_crop"
            | "pitcher_crop"
            | "sweet_berry_bush"
            | "sugar_cane"
            | "bamboo"
    )
}

/// Return `true` if an item ID is a piece of leather armour (protects from blizzard cold).
pub fn is_leather_armor(item_id: &str) -> bool {
    let id = item_id.strip_prefix("minecraft:").unwrap_or(item_id);
    matches!(
        id,
        "leather_helmet" | "leather_chestplate" | "leather_leggings" | "leather_boots"
    )
}

/// Return `true` if a block is a sturdy surface on which snow layers can stack.
pub fn can_stack_snow_on(block_id: &str) -> bool {
    let b = block_id.strip_prefix("minecraft:").unwrap_or(block_id);
    !matches!(
        b,
        "air"
            | "cave_air"
            | "void_air"
            | "water"
            | "lava"
            | "ice"
            | "packed_ice"
            | "blue_ice"
            | "frosted_ice"
            | "fire"
            | "soul_fire"
            | "campfire"
            | "soul_campfire"
            | "torch"
            | "soul_torch"
            | "wall_torch"
            | "soul_wall_torch"
            | "lantern"
            | "soul_lantern"
            | "magma_block"
            | "cactus"
            | "sugar_cane"
            | "bamboo"
            | "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "farmland"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "snow"
            | "barrier"
    ) && !b.ends_with("_leaves")
}

/// Next snow state string when one snowfall increment lands on `layers`.
pub fn next_snow_layer(layers: i32) -> &'static str {
    match layers {
        0 => "minecraft:snow[layers=1]",
        1 => "minecraft:snow[layers=2]",
        2 => "minecraft:snow[layers=3]",
        3 => "minecraft:snow[layers=4]",
        4 => "minecraft:snow[layers=5]",
        5 => "minecraft:snow[layers=6]",
        6 => "minecraft:snow[layers=7]",
        _ => "minecraft:snow_block",
    }
}

/// Previous snow state string when clear weather melts one layer down.
pub fn prev_snow_layer(layers: i32) -> &'static str {
    match layers {
        8 => "minecraft:snow[layers=7]",
        7 => "minecraft:snow[layers=6]",
        6 => "minecraft:snow[layers=5]",
        5 => "minecraft:snow[layers=4]",
        4 => "minecraft:snow[layers=3]",
        3 => "minecraft:snow[layers=2]",
        2 => "minecraft:snow[layers=1]",
        _ => "minecraft:air",
    }
}

/// Check if a block is a heat source that prevents snow buildup & cold damage nearby.
pub fn is_heat_source(block_id: &str) -> bool {
    let b = block_id.strip_prefix("minecraft:").unwrap_or(block_id);
    matches!(
        b,
        "torch"
            | "wall_torch"
            | "soul_torch"
            | "soul_wall_torch"
            | "lantern"
            | "soul_lantern"
            | "campfire"
            | "soul_campfire"
            | "fire"
            | "soul_fire"
            | "lava"
            | "magma_block"
            | "glowstone"
            | "sea_lantern"
            | "shroomlight"
            | "jack_o_lantern"
            | "furnace"
            | "blast_furnace"
            | "smoker"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_season_chance_tables_total_100() {
        for season in Season::ALL {
            let sum: u32 = season.weather_chances().iter().map(|(_, c)| *c).sum();
            assert_eq!(sum, 100, "{} chance table totalled {sum}, expected 100", season.display_name());
        }
    }

    #[test]
    fn season_boundaries_and_year_rollover() {
        let dpm = 25;
        // Year 1 boundaries (50 days per season).
        let expected = [
            (0, 1, 1, 1, Season::Spring),
            (49, 1, 2, 25, Season::Spring),
            (50, 1, 3, 1, Season::Summer),
            (99, 1, 4, 25, Season::Summer),
            (100, 1, 5, 1, Season::Monsoon),
            (149, 1, 6, 25, Season::Monsoon),
            (150, 1, 7, 1, Season::Autumn),
            (199, 1, 8, 25, Season::Autumn),
            (200, 1, 9, 1, Season::PreWinter),
            (249, 1, 10, 25, Season::PreWinter),
            (250, 1, 11, 1, Season::Winter),
            (299, 1, 12, 25, Season::Winter),
            // Year 2 rollover!
            (300, 2, 1, 1, Season::Spring),
            (600, 3, 1, 1, Season::Spring),
        ];
        for (day, year, month, dom, season) in expected {
            let d = calendar_from_clock(day * TICKS_PER_DAY + 6000, dpm);
            assert_eq!(
                (d.year, d.month, d.day_of_month, d.season, d.tick_of_day),
                (year, month, dom, season, 6000),
                "mismatch at total_day={day}"
            );
        }
    }

    #[test]
    fn negative_clock_is_safe() {
        let d = calendar_from_clock(-1, 25);
        assert_eq!(d.tick_of_day, 23_999);
        assert_eq!(d.season, Season::Winter);
    }

    #[test]
    fn determinism_same_clock_same_spell() {
        for day in [0, 12, 57, 120, 175, 223, 279, 345] {
            let date = calendar_from_clock(day * TICKS_PER_DAY + 1000, 25);
            let a = resolve_spell(date, 42_000, None);
            let b = resolve_spell(date, 42_000, None);
            assert_eq!(a, b, "spell changed across identical calls on day {day}");
        }
    }

    #[test]
    fn no_consecutive_identical_spells_and_valid_lengths() {
        let dpm = 25;
        let dpy = dpm * 12;
        for year in 0..3 {
            let mut prev_core: Option<WeatherPhase> = None;
            let mut prev_season: Option<Season> = None;
            let mut day = 0;
            while day < dpy {
                let date = calendar_from_clock((year * dpy + day) * TICKS_PER_DAY, dpm);
                let sp = resolve_spell(date, 1337, None);
                if prev_season == Some(date.season) {
                    assert_ne!(
                        prev_core,
                        Some(sp.core_weather),
                        "same spell {:?} repeated back-to-back in {} day {}",
                        sp.core_weather,
                        date.season.display_name(),
                        date.day_of_season
                    );
                }
                // Check core duration bounds (accounting for season-end truncation).
                let remaining = date.days_per_season - date.day_of_season;
                let (min_len, max_len) = match sp.core_weather {
                    WeatherPhase::Clear => (3, 7),
                    WeatherPhase::Rain if date.season == Season::Monsoon => (5, 10),
                    WeatherPhase::Rain => (3, 6),
                    WeatherPhase::Thunderstorm => (3, 4), // 1-2 core + 1 rain lead-in + 1 ease-out
                    WeatherPhase::Heatwave => (4, 8),
                    WeatherPhase::Fog => (2, 4),
                    WeatherPhase::Snow => (2, 5),
                    WeatherPhase::Blizzard => (3, 5), // 1-3 core + 1 snow lead-in + 1 ease-out
                };
                if sp.spell_days < remaining {
                    assert!(
                        sp.spell_days >= min_len && sp.spell_days <= max_len,
                        "{:?} in {} had length {}, expected {min_len}..={max_len}",
                        sp.core_weather,
                        date.season.display_name(),
                        sp.spell_days
                    );
                }
                // Verify severe storms ramp in and ease out with Rain / Snow when >= 3 days.
                if sp.spell_days >= 3 && sp.core_weather == WeatherPhase::Thunderstorm {
                    assert_eq!(sp.effective_weather, WeatherPhase::Rain, "storm must start with rain");
                    let end_date = calendar_from_clock(
                        (year * dpy + day + sp.spell_days - 1) * TICKS_PER_DAY,
                        dpm,
                    );
                    let end_sp = resolve_spell(end_date, 1337, None);
                    assert_eq!(end_sp.effective_weather, WeatherPhase::Rain, "storm must ease out with rain");
                    let mid_date = calendar_from_clock(
                        (year * dpy + day + 1) * TICKS_PER_DAY,
                        dpm,
                    );
                    let mid_sp = resolve_spell(mid_date, 1337, None);
                    assert_eq!(mid_sp.effective_weather, WeatherPhase::Thunderstorm);
                }
                if sp.spell_days >= 3 && sp.core_weather == WeatherPhase::Blizzard {
                    assert_eq!(sp.effective_weather, WeatherPhase::Snow, "blizzard must start with snow");
                    let end_date = calendar_from_clock(
                        (year * dpy + day + sp.spell_days - 1) * TICKS_PER_DAY,
                        dpm,
                    );
                    let end_sp = resolve_spell(end_date, 1337, None);
                    assert_eq!(end_sp.effective_weather, WeatherPhase::Snow, "blizzard must ease out with snow");
                    let mid_date = calendar_from_clock(
                        (year * dpy + day + 1) * TICKS_PER_DAY,
                        dpm,
                    );
                    let mid_sp = resolve_spell(mid_date, 1337, None);
                    assert_eq!(mid_sp.effective_weather, WeatherPhase::Blizzard);
                }
                prev_core = Some(sp.core_weather);
                prev_season = Some(date.season);
                day += sp.spell_days;
            }
        }
    }

    #[test]
    fn snowline_lowers_in_prewinter_and_winter() {
        assert_eq!(classify_biome_seasonal("minecraft:plains", 150, Season::Summer), BiomeClimate::TemperateRain);
        assert_eq!(classify_biome_seasonal("minecraft:plains", 168, Season::Summer), BiomeClimate::ColdSnow);
        assert_eq!(classify_biome_seasonal("minecraft:plains", 144, Season::PreWinter), BiomeClimate::ColdSnow);
        assert_eq!(classify_biome_seasonal("minecraft:plains", 120, Season::Winter), BiomeClimate::ColdSnow);
        assert_eq!(classify_biome_seasonal("minecraft:plains", 119, Season::Winter), BiomeClimate::TemperateRain);
    }

    #[test]
    fn rain_breaks_happen_occasionally_inside_rain_spells() {
        let mut saw_wet = false;
        let mut saw_break = false;
        for day in 100..200 {
            for block in 0..6 {
                let d = calendar_from_clock(day * TICKS_PER_DAY + block * 4000, 25);
                let sp = resolve_spell(d, 99, None);
                if sp.effective_weather == WeatherPhase::Rain {
                    if sp.is_rain_break {
                        saw_break = true;
                    } else {
                        saw_wet = true;
                    }
                }
            }
        }
        assert!(saw_wet && saw_break, "expected both wet windows and short dry breaks inside rain spells");
    }

    #[test]
    fn config_toml_roundtrip() {
        let cfg = SkyForgeConfig {
            days_per_month: 5,
            weather_seed: 777,
        };
        let parsed = SkyForgeConfig::from_toml(&cfg.to_toml());
        assert_eq!(parsed, cfg);
    }
}
