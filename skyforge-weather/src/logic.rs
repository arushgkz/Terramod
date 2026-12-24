//! Pure deterministic weather physics & IRL accumulation rules for SkyForge.

/// Maximum number of full snow blocks that can stack above base solid ground.
pub const MAX_SNOW_STACK_BLOCKS: i32 = 3;

/// High-altitude threshold where Uttarakhand-style peaks always receive snow during storms.
pub const ALPINE_SNOWLINE_Y: i32 = 168;

/// Below this altitude in non-polar biomes, sunny weather gradually melts stacked snow.
pub const THAW_BELOW_Y: i32 = 152;

/// SplitMix64 fast deterministic PRNG step.
#[inline]
pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Weather state tracked across the active dynamic cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherPhase {
    Clear,
    Rain,
    Thunderstorm,
    Blizzard,
}

impl WeatherPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            WeatherPhase::Clear => "clear",
            WeatherPhase::Rain => "rain",
            WeatherPhase::Thunderstorm => "thunderstorm",
            WeatherPhase::Blizzard => "blizzard",
        }
    }

    pub fn is_precipitating(self) -> bool {
        !matches!(self, WeatherPhase::Clear)
    }
}

/// Broad biome climate category used to decide snow vs rain vs dry overcast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BiomeClimate {
    ColdSnow,
    DryNoRain,
    TemperateRain,
}

/// Classify a Minecraft 26.3 biome ID and altitude into its precipitation behavior.
pub fn classify_biome(biome: &str, y: i32) -> BiomeClimate {
    let b = biome.strip_prefix("minecraft:").unwrap_or(biome);

    // Dry arid biomes get overcast/wind effects instead of liquid rain or snow.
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

    // Polar/cold biomes always receive snow.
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

    // High-altitude alpine peaks (Uttarakhand Himalayas!) receive snow even in stony peaks / meadows.
    if y >= ALPINE_SNOWLINE_Y {
        return BiomeClimate::ColdSnow;
    }

    BiomeClimate::TemperateRain
}

/// Return `true` if `block_id` is a vanilla crop whose growth benefits from rain/hydration.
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

/// Return `true` if a block is a sturdy, full top surface on which IRL snow layers can stack.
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

/// Next snow state string when one IRL snowfall increment lands on `current_block`.
/// `snow[layers=1]` -> `2` -> ... -> `7` -> `minecraft:snow_block` (and then starts a
/// new `snow[layers=1]` layer on top up to `MAX_SNOW_STACK_BLOCKS`).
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

/// Previous snow state string when sunny weather melts one layer down.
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

/// Check if a block is a light-emitting heat source that prevents snow accumulation nearby.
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
