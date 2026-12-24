//! SkyForge Weather — Dynamic IRL-inspired weather native mod for Horizon.
//!
//! Portable, zero-mixin native mod that works seamlessly alongside RidgeForge:
//! - **Snowfall / Blizzards (cold biomes & Uttarakhand peaks `y >= 168`)**:
//!   Accumulates `minecraft:snow[layers=1..=7]` -> `minecraft:snow_block` -> continues
//!   stacking up to `MAX_SNOW_STACK_BLOCKS` blocks deep! Respects warm block light
//!   (`block_light >= 10`) so torches, lanterns, and campfires keep bases clear.
//! - **Monsoon Rain (temperate & lush biomes)**:
//!   Hydrates exposed dry farmland (`moisture=7`), triggers bonus crop growth ticks
//!   on sky-exposed crops, extinguishes open `minecraft:fire`, and gradually turns
//!   occasional wet plain dirt into `minecraft:mud`.
//! - **Thunderstorms**:
//!   Accelerates irrigation + occasional wind stress on exposed mature crops.
//! - **Sunny Thaw**:
//!   Gradually melts stacked snow layers in warm/temperate lowlands (`y < 152`),
//!   leaving high Himalayan peaks and polar biomes snow-capped!
//! - **Commands**:
//!   `/skyforge status` | `clear` | `rain` | `storm` | `blizzard`

mod logic;

use logic::{
    can_stack_snow_on, classify_biome, is_rain_crop, next_snow_layer, prev_snow_layer,
    splitmix64, BiomeClimate, WeatherPhase, MAX_SNOW_STACK_BLOCKS, THAW_BELOW_Y,
};
use mod_api::{
    self, BlockEdit, BlockRun, Command, Flow, Hooks, LevelRef, LightLayer,
    RegisterCommandsEvent, Registrar, RegistrationContext, RunModCommandEvent, ServerHost,
    ServerTickEvent, Text,
};
use std::sync::Mutex;

const TICK_INTERVAL: u64 = 20; // Run weather physics once per second.
const SAMPLES_PER_PLAYER: usize = 24; // Lightweight, lag-free column budget per player.
const SAMPLE_RADIUS: i32 = 24;

#[derive(Default)]
struct WeatherState {
    ticks: u64,
    rng: u64,
    phase: WeatherPhase,
    phase_ticks_left: i32,
}

impl Default for WeatherPhase {
    fn default() -> Self {
        WeatherPhase::Clear
    }
}

static STATE: Mutex<WeatherState> = Mutex::new(WeatherState {
    ticks: 0,
    rng: 0x5EED_C1A0_2026_0001,
    phase: WeatherPhase::Clear,
    phase_ticks_left: 20 * 180,
});

#[derive(Default)]
pub struct SkyForgeMod;

impl SkyForgeMod {
    fn next_rand(rng: &mut u64) -> u64 {
        *rng = splitmix64(*rng);
        *rng
    }

    fn set_single_block(host: &mut dyn ServerHost, dim: &str, pos: [i32; 3], state_str: &str) {
        if let Some(state) = host.block_state_id(state_str) {
            let edit = BlockEdit {
                palette: vec![state],
                filters: Vec::new(),
                runs: vec![BlockRun {
                    x: pos[0],
                    z: pos[2],
                    y: pos[1],
                    height: 1,
                    surface: None,
                    block: 0,
                    only: None,
                }],
            };
            let _ = host.edit_blocks(dim, &edit);
        }
    }

    fn snow_depth_below(host: &dyn ServerHost, level: LevelRef, pos: [i32; 3]) -> i32 {
        let mut depth = 0;
        for dy in 1..=(MAX_SNOW_STACK_BLOCKS + 1) {
            if let Some(st) = level.block_state(host, [pos[0], pos[1] - dy, pos[2]]) {
                if let Some(name) = host.block_state_string(st) {
                    if name.starts_with("minecraft:snow_block") {
                        depth += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        depth
    }

    fn step_column(
        host: &mut dyn ServerHost,
        level: LevelRef,
        dim: &str,
        x: i32,
        y: i32,
        z: i32,
        raining: bool,
        thundering: bool,
        rng: &mut u64,
    ) {
        let top_pos = [x, y, z];
        let above_pos = [x, y + 1, z];
        if !level.can_see_sky(host, above_pos).unwrap_or(false) {
            return;
        }
        let Some(biome) = level.biome_at(host, top_pos) else {
            return;
        };
        let climate = classify_biome(&biome, y);
        let Some(top_state) = level.block_state(host, top_pos) else {
            return;
        };
        let Some(top_str) = host.block_state_string(top_state) else {
            return;
        };
        let top_id = top_str.split('[').next().unwrap_or(top_str.as_str());

        if raining {
            match climate {
                BiomeClimate::ColdSnow => {
                    // Respect torches, lanterns, campfires, lava, etc.
                    let block_light = level
                        .brightness(host, LightLayer::Block, above_pos)
                        .unwrap_or(0);
                    if block_light >= 10 {
                        return;
                    }
                    if top_id == "minecraft:snow" {
                        let layers = top_str
                            .split("layers=")
                            .nth(1)
                            .and_then(|s| s.trim_end_matches(']').parse::<i32>().ok())
                            .unwrap_or(1);
                        let next = next_snow_layer(layers);
                        Self::set_single_block(host, dim, top_pos, next);
                    } else if top_id == "minecraft:snow_block" {
                        let depth = Self::snow_depth_below(host, level, above_pos);
                        if depth < MAX_SNOW_STACK_BLOCKS {
                            Self::set_single_block(host, dim, above_pos, "minecraft:snow[layers=1]");
                        }
                    } else if can_stack_snow_on(top_id) {
                        Self::set_single_block(host, dim, above_pos, "minecraft:snow[layers=1]");
                    }
                }
                BiomeClimate::TemperateRain => {
                    // 1) Extinguish exposed open fire (never campfires / magma / netherrack).
                    if top_id == "minecraft:fire" {
                        Self::set_single_block(host, dim, top_pos, "minecraft:air");
                        return;
                    }
                    // 2) Auto-hydrate dry farmland during rain/thunderstorms.
                    if top_id == "minecraft:farmland" {
                        let _ = host.set_block_property(top_pos, "moisture", "7");
                    }
                    // 3) Bonus real-world rain growth tick on crops.
                    if is_rain_crop(top_id) {
                        let roll = Self::next_rand(rng) % 100;
                        if thundering && roll < 6 {
                            // Rare severe-storm wind stress / churn on open-sky crops.
                            let _ = level.block_random_tick(host, top_pos);
                        } else if roll < 42 {
                            let _ = level.block_random_tick(host, top_pos);
                        }
                    }
                    // 4) Occasional dirt saturation -> mud during heavy rain / storms.
                    if top_id == "minecraft:dirt" {
                        let chance = if thundering { 3 } else { 1 };
                        if (Self::next_rand(rng) % 100) < chance {
                            Self::set_single_block(host, dim, top_pos, "minecraft:mud");
                        }
                    }
                }
                BiomeClimate::DryNoRain => {
                    // Dry biomes stay overcast with no liquid rain or snow stacking.
                }
            }
        } else if y < THAW_BELOW_Y && climate != BiomeClimate::ColdSnow {
            // Gradual sunny spring thaw on lowlands while high peaks stay snow-capped!
            if top_id == "minecraft:snow" {
                let layers = top_str
                    .split("layers=")
                    .nth(1)
                    .and_then(|s| s.trim_end_matches(']').parse::<i32>().ok())
                    .unwrap_or(1);
                if (Self::next_rand(rng) % 100) < 28 {
                    Self::set_single_block(host, dim, top_pos, prev_snow_layer(layers));
                }
            } else if top_id == "minecraft:snow_block" {
                if (Self::next_rand(rng) % 100) < 8 {
                    Self::set_single_block(host, dim, top_pos, prev_snow_layer(8));
                }
            }
        }
    }
}

#[mod_api::horizon_mod]
impl Hooks for SkyForgeMod {
    fn register(&self, _r: &mut dyn Registrar, _ctx: &RegistrationContext) {
        eprintln!("[skyforge] loaded v0.1.0 (dynamic stacking snow, rain irrigation, storms, thaw)");
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new("skyforge"));
        event.commands.push(Command::new("skyforge status"));
        event.commands.push(Command::new("skyforge clear"));
        event.commands.push(Command::new("skyforge rain"));
        event.commands.push(Command::new("skyforge storm"));
        event.commands.push(Command::new("skyforge blizzard"));
    }

    fn run_mod_command(&self, host: &mut dyn ServerHost, event: &mut RunModCommandEvent<'_>) -> Flow {
        let path = &event.command.literals;
        if path.first().map(|s| s.as_str()) != Some("skyforge") {
            return Flow::Continue;
        }
        let arg = path.get(1).map(|s| s.as_str()).unwrap_or("status");
        let levels = host.levels().list_levels();
        let Some(overworld) = levels.into_iter().next() else {
            return Flow::Cancel;
        };
        let reply = match arg {
            "clear" => {
                let _ = overworld.set_weather(host, 20 * 300, 0, false, false);
                let _ = overworld.set_weather_levels(host, 0.0, 0.0);
                if let Ok(mut st) = STATE.lock() {
                    st.phase = WeatherPhase::Clear;
                    st.phase_ticks_left = 20 * 300;
                }
                "SkyForge: Weather set to Clear (thaw active in lowlands)."
            }
            "rain" => {
                let _ = overworld.set_weather(host, 0, 20 * 240, true, false);
                let _ = overworld.set_weather_levels(host, 1.0, 0.0);
                if let Ok(mut st) = STATE.lock() {
                    st.phase = WeatherPhase::Rain;
                    st.phase_ticks_left = 20 * 240;
                }
                "SkyForge: Monsoon Rain active (farmland hydrating, crops growing, snow stacking in cold/high biomes)."
            }
            "storm" | "blizzard" => {
                let _ = overworld.set_weather(host, 0, 20 * 240, true, true);
                let _ = overworld.set_weather_levels(host, 1.0, 1.0);
                if let Ok(mut st) = STATE.lock() {
                    st.phase = if arg == "blizzard" {
                        WeatherPhase::Blizzard
                    } else {
                        WeatherPhase::Thunderstorm
                    };
                    st.phase_ticks_left = 20 * 240;
                }
                "SkyForge: Severe Storm / Blizzard active (heavy snow stacking, rapid irrigation, lightning)."
            }
            _ => {
                let (rain, thunder) = overworld.weather(host).unwrap_or((0.0, 0.0));
                let phase = STATE.lock().map(|s| s.phase).unwrap_or(WeatherPhase::Clear);
                let msg = format!(
                    "SkyForge v0.1.0 | phase={} | rain={:.2} thunder={:.2} | /skyforge clear|rain|storm|blizzard",
                    phase.as_str(),
                    rain,
                    thunder
                );
                let _ = host.messages().broadcast(Text::literal(msg));
                return Flow::Cancel;
            }
        };
        let _ = host.messages().broadcast(Text::literal(reply));
        Flow::Cancel
    }

    fn server_tick(&self, host: &mut dyn ServerHost, _event: &mut ServerTickEvent<'_>) {
        if !host.server_has_time() {
            return;
        }
        let (run_step, mut rng, rotate_to) = {
            let Ok(mut st) = STATE.lock() else {
                return;
            };
            st.ticks = st.ticks.wrapping_add(1);
            st.phase_ticks_left -= 1;

            let rotate = if st.phase_ticks_left <= 0 {
                let roll = Self::next_rand(&mut st.rng) % 100;
                let (next_phase, dur) = if roll < 42 {
                    (WeatherPhase::Clear, 20 * 240)
                } else if roll < 76 {
                    (WeatherPhase::Rain, 20 * 180)
                } else if roll < 92 {
                    (WeatherPhase::Thunderstorm, 20 * 140)
                } else {
                    (WeatherPhase::Blizzard, 20 * 120)
                };
                st.phase = next_phase;
                st.phase_ticks_left = dur;
                Some((next_phase, dur))
            } else {
                None
            };

            (st.ticks % TICK_INTERVAL == 0, st.rng, rotate)
        };

        let levels = host.levels().list_levels();
        let Some(overworld) = levels.into_iter().next() else {
            return;
        };

        if let Some((phase, dur)) = rotate_to {
            match phase {
                WeatherPhase::Clear => {
                    let _ = overworld.set_weather(host, dur, 0, false, false);
                }
                WeatherPhase::Rain => {
                    let _ = overworld.set_weather(host, 0, dur, true, false);
                }
                WeatherPhase::Thunderstorm | WeatherPhase::Blizzard => {
                    let _ = overworld.set_weather(host, 0, dur, true, true);
                }
            }
        }

        if !run_step {
            return;
        }

        let (rain_lvl, thunder_lvl) = overworld.weather(host).unwrap_or((0.0, 0.0));
        let raining = rain_lvl > 0.2;
        let thundering = thunder_lvl > 0.9;
        let players = host.players().server_players();
        let dim = "minecraft:overworld";

        for p in players {
            let Some(pos) = p.entity().position_at(host, 1.0) else {
                continue;
            };
            let px = pos[0].floor() as i32;
            let pz = pos[2].floor() as i32;

            let mut cols = Vec::with_capacity(SAMPLES_PER_PLAYER);
            for _ in 0..SAMPLES_PER_PLAYER {
                let dx = ((Self::next_rand(&mut rng) % ((SAMPLE_RADIUS * 2 + 1) as u64)) as i32)
                    - SAMPLE_RADIUS;
                let dz = ((Self::next_rand(&mut rng) % ((SAMPLE_RADIUS * 2 + 1) as u64)) as i32)
                    - SAMPLE_RADIUS;
                cols.push((px + dx, pz + dz));
            }
            if let Ok(heights) =
                host.surface_heights(dim, &cols, mod_api::Heightmap::MotionBlocking)
            {
                for (&(cx, cz), hy) in cols.iter().zip(heights.into_iter()) {
                    if let Some(top_y) = hy {
                        Self::step_column(
                            host,
                            overworld,
                            dim,
                            cx,
                            top_y - 1,
                            cz,
                            raining,
                            thundering,
                            &mut rng,
                        );
                    }
                }
            }
        }

        if let Ok(mut st) = STATE.lock() {
            st.rng = rng;
        }
    }
}
