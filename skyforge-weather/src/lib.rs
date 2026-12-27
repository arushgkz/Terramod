//! SkyForge Weather v0.2.0 — Indian 6-season calendar, multi-day deterministic spells,
//! survival consequences, custom 3D snowfall, seasonal foliage tints, and persistent
//! SkyForge-placed snow tracking. Portable, zero-mixin Horizon native mod (`26.4.1`).

mod logic;

use logic::{
    calendar_from_clock, can_stack_snow_on, classify_biome_seasonal,
    is_rain_crop, next_snow_layer, prev_snow_layer, resolve_spell, splitmix64, ActiveSpell,
    BiomeClimate, CalendarDate, Season, SkyForgeConfig, WeatherPhase, MAX_SNOW_STACK_BLOCKS,
};
use mod_api::{
    self, client::fog::{FogData, FogType}, ActiveEffect, BiomeColors, BiomeColorsEvent,
    BlockChangedEvent, BlockEdit, BlockRun, Command, ComputeFogColorEvent,
    EquipmentSlot, Flow, GameMode, GameRuleValue, Heightmap, Hooks, LevelRef, LightLayer,
    RegisterCommandsEvent, Registrar, RegistrationContext, RenderFogEvent, RenderWeatherEvent,
    RunModCommandEvent, ServerHost, ServerTickEvent, SkyEnvironmentEvent,
    SubmitCustomGeometryEvent, Text, TickWeatherEffectsEvent, WorldDepth, WorldDrawContext,
    WorldQuad, WorldSavedEvent,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const CONFIG_PATH: &str = "config/skyforge.toml";
const TICK_INTERVAL: u64 = 20; // Run weather physics once per second.
const SAMPLES_PER_PLAYER: usize = 28;
const SAMPLE_RADIUS: i32 = 24;
const SNOW_FLAKE_COUNT: usize = 160;
const BLIZZARD_FLAKE_COUNT: usize = 320;

struct SharedState {
    config: SkyForgeConfig,
    ticks: u64,
    rng: u64,
    gamerule_set: bool,
    last_season: Option<Season>,
    last_visual_season: Option<Season>,
    needs_biome_refresh: bool,
    /// Temporary command overrides (NEVER modify the world clock).
    season_override: Option<Season>,
    weather_override: Option<WeatherPhase>,
    /// Current resolved weather shared with client hooks in singleplayer.
    active_season: Season,
    active_weather: WeatherPhase,
    active_is_rain_break: bool,
    active_snowing_here: bool,
    /// Per-dimension set of `minecraft:snow_block` positions placed by SkyForge.
    placed_snow: HashMap<String, HashSet<[i32; 3]>>,
    snow_block_state: Option<mod_api::BlockState>,
    world_tag: String,
    snow_dirty: bool,
}

static STATE: OnceLock<Mutex<SharedState>> = OnceLock::new();

fn state() -> &'static Mutex<SharedState> {
    STATE.get_or_init(|| {
        let cfg = load_config();
        let seed = cfg.weather_seed;
        Mutex::new(SharedState {
            config: cfg,
            ticks: 0,
            rng: seed,
            gamerule_set: false,
            last_season: None,
            last_visual_season: None,
            needs_biome_refresh: true,
            season_override: None,
            weather_override: None,
            active_season: Season::Spring,
            active_weather: WeatherPhase::Clear,
            active_is_rain_break: false,
            active_snowing_here: false,
            placed_snow: HashMap::new(),
            snow_block_state: None,
            world_tag: "default".to_string(),
            snow_dirty: false,
        })
    })
}

fn load_config() -> SkyForgeConfig {
    let p = PathBuf::from(CONFIG_PATH);
    if let Ok(text) = fs::read_to_string(&p) {
        return SkyForgeConfig::from_toml(&text);
    }
    let cfg = SkyForgeConfig::default();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&p, cfg.to_toml());
    cfg
}

fn snow_file_path(world_tag: &str, dim: &str) -> PathBuf {
    let safe_world: String = world_tag
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let safe_dim: String = dim
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    PathBuf::from(format!("config/skyforge_snow/{safe_world}__{safe_dim}.txt"))
}

fn load_placed_snow_for_dim(world_tag: &str, dim: &str) -> HashSet<[i32; 3]> {
    let mut set = HashSet::new();
    let path = snow_file_path(world_tag, dim);
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            let mut parts = line.split(',');
            if let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next()) {
                if let (Ok(x), Ok(y), Ok(z)) =
                    (xs.trim().parse(), ys.trim().parse(), zs.trim().parse())
                {
                    set.insert([x, y, z]);
                }
            }
        }
    }
    set
}

fn save_placed_snow(world_tag: &str, map: &HashMap<String, HashSet<[i32; 3]>>) {
    for (dim, set) in map {
        let path = snow_file_path(world_tag, dim);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut buf = String::with_capacity(set.len() * 18);
        for [x, y, z] in set {
            buf.push_str(&format!("{x},{y},{z}\n"));
        }
        let _ = fs::write(path, buf);
    }
}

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

    fn record_placed_snow(dim: &str, pos: [i32; 3]) {
        if let Ok(mut st) = state().lock() {
            let world_tag = st.world_tag.clone();
            let entry = st
                .placed_snow
                .entry(dim.to_string())
                .or_insert_with(|| load_placed_snow_for_dim(&world_tag, dim));
            if entry.insert(pos) {
                st.snow_dirty = true;
            }
        }
    }

    fn is_skyforge_placed_snow(dim: &str, pos: [i32; 3]) -> bool {
        if let Ok(mut st) = state().lock() {
            let world_tag = st.world_tag.clone();
            let entry = st
                .placed_snow
                .entry(dim.to_string())
                .or_insert_with(|| load_placed_snow_for_dim(&world_tag, dim));
            return entry.contains(&pos);
        }
        false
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
        season: Season,
        weather: WeatherPhase,
        is_rain_break: bool,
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
        let climate = classify_biome_seasonal(&biome, y, season);
        let Some(top_state) = level.block_state(host, top_pos) else {
            return;
        };
        let Some(top_str) = host.block_state_string(top_state) else {
            return;
        };
        let top_id = top_str.split('[').next().unwrap_or(top_str.as_str());

        match weather {
            WeatherPhase::Clear | WeatherPhase::Fog => {
                // Slow sunny/clear thaw in warm areas — NEVER melts player-placed snow blocks!
                if weather == WeatherPhase::Clear
                    && y < season.thaw_below_y()
                    && climate != BiomeClimate::ColdSnow
                {
                    if top_id == "minecraft:snow" {
                        let layers = top_str
                            .split("layers=")
                            .nth(1)
                            .and_then(|s| s.trim_end_matches(']').parse::<i32>().ok())
                            .unwrap_or(1);
                        if (Self::next_rand(rng) % 100) < 22 {
                            Self::set_single_block(host, dim, top_pos, prev_snow_layer(layers));
                        }
                    } else if top_id == "minecraft:snow_block"
                        && Self::is_skyforge_placed_snow(dim, top_pos)
                        && (Self::next_rand(rng) % 100) < 6
                    {
                        Self::set_single_block(host, dim, top_pos, prev_snow_layer(8));
                    }
                }
            }
            WeatherPhase::Heatwave => {
                // Dry farmland away from water & stall crops.
                if top_id == "minecraft:farmland" {
                    let moisture = top_str
                        .split("moisture=")
                        .nth(1)
                        .and_then(|s| s.trim_end_matches(']').parse::<i32>().ok())
                        .unwrap_or(0);
                    if moisture > 0 && (Self::next_rand(rng) % 100) < 35 {
                        let _ = host.set_block_property(
                            top_pos,
                            "moisture",
                            &(moisture - 1).to_string(),
                        );
                    }
                }
                // Fast melt during heatwave for SkyForge-placed snow only.
                if top_id == "minecraft:snow" {
                    Self::set_single_block(host, dim, top_pos, "minecraft:air");
                } else if top_id == "minecraft:snow_block"
                    && Self::is_skyforge_placed_snow(dim, top_pos)
                    && (Self::next_rand(rng) % 100) < 20
                {
                    Self::set_single_block(host, dim, top_pos, prev_snow_layer(8));
                }
            }
            WeatherPhase::Rain | WeatherPhase::Thunderstorm => {
                if is_rain_break && weather == WeatherPhase::Rain {
                    return;
                }
                if climate == BiomeClimate::DryNoRain {
                    return;
                }
                let is_storm = weather == WeatherPhase::Thunderstorm;
                if top_id == "minecraft:fire" {
                    Self::set_single_block(host, dim, top_pos, "minecraft:air");
                    return;
                }
                if top_id == "minecraft:farmland" {
                    let _ = host.set_block_property(top_pos, "moisture", "7");
                }
                if is_rain_crop(top_id) {
                    let roll = Self::next_rand(rng) % 100;
                    if is_storm && roll < 8 {
                        // Wind stress damages some mature crops during thunderstorms.
                        if let Some(age_s) = top_str.split("age=").nth(1) {
                            if let Ok(age) = age_s.trim_end_matches(']').parse::<i32>() {
                                if age >= 3 {
                                    let _ = host.set_block_property(
                                        top_pos,
                                        "age",
                                        &(age - 1).to_string(),
                                    );
                                }
                            }
                        }
                    } else if roll < if is_storm { 48 } else { 42 } {
                        let _ = level.block_random_tick(host, top_pos);
                    }
                }
                if top_id == "minecraft:dirt" && (Self::next_rand(rng) % 100) < if is_storm { 3 } else { 1 } {
                    Self::set_single_block(host, dim, top_pos, "minecraft:mud");
                }
            }
            WeatherPhase::Snow | WeatherPhase::Blizzard => {
                let is_blizzard = weather == WeatherPhase::Blizzard;
                if climate == BiomeClimate::ColdSnow {
                    // Respect warm block light (torches, lanterns, campfires, lava).
                    let block_light = level
                        .brightness(host, LightLayer::Block, above_pos)
                        .unwrap_or(0);
                    if block_light >= 10 {
                        return;
                    }
                    // Blizzards build snow up much faster than gentle snowfall.
                    let chance = if is_blizzard { 90 } else { 45 };
                    if (Self::next_rand(rng) % 100) >= chance {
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
                        if next == "minecraft:snow_block" {
                            Self::record_placed_snow(dim, top_pos);
                        }
                    } else if top_id == "minecraft:snow_block" {
                        let depth = Self::snow_depth_below(host, level, above_pos);
                        if depth < MAX_SNOW_STACK_BLOCKS {
                            Self::set_single_block(host, dim, above_pos, "minecraft:snow[layers=1]");
                        }
                    } else if can_stack_snow_on(top_id) {
                        Self::set_single_block(host, dim, above_pos, "minecraft:snow[layers=1]");
                    }
                } else if climate == BiomeClimate::TemperateRain {
                    // Elsewhere, snow & blizzard days fall as cold rain.
                    if top_id == "minecraft:fire" {
                        Self::set_single_block(host, dim, top_pos, "minecraft:air");
                    } else if top_id == "minecraft:farmland" {
                        let _ = host.set_block_property(top_pos, "moisture", "7");
                    }
                }
            }
        }
    }

    fn apply_player_consequences(
        host: &mut dyn ServerHost,
        level: LevelRef,
        weather: WeatherPhase,
        is_rain_break: bool,
        ticks: u64,
    ) {
        let slowness_key = host.effect_key("minecraft:slowness");
        let players = host.players().server_players();
        for p in players {
            if p.game_mode(host) != Some(GameMode::Survival) {
                continue;
            }
            let Some(pos) = p.entity().position_at(host, 1.0) else {
                continue;
            };
            let bpos = [
                pos[0].floor() as i32,
                pos[1].floor() as i32,
                pos[2].floor() as i32,
            ];
            if !level.can_see_sky(host, bpos).unwrap_or(false) {
                continue;
            }

            let near_heat = level
                .brightness(host, LightLayer::Block, bpos)
                .unwrap_or(0)
                >= 10;

            match weather {
                WeatherPhase::Heatwave => {
                    // Hunger drains faster under the blazing sun.
                    let _ = p.add_exhaustion(host, 0.35);
                }
                WeatherPhase::Thunderstorm => {
                    if let (Some(key), Some(living)) = (slowness_key, host.living(p.entity())) {
                        let _ = living.add_effect(
                            host,
                            &ActiveEffect::new(key, 45, 0, true, false, true),
                        );
                    }
                }
                WeatherPhase::Snow => {
                    if !near_heat {
                        if let (Some(key), Some(living)) = (slowness_key, host.living(p.entity())) {
                            let _ = living.add_effect(
                                host,
                                &ActiveEffect::new(key, 45, 0, true, false, true),
                            );
                        }
                    }
                }
                WeatherPhase::Blizzard => {
                    let leather_keys = [
                        "leather_helmet",
                        "leather_chestplate",
                        "leather_leggings",
                        "leather_boots",
                    ]
                    .map(|path| {
                        mod_api::Identifier::from_parts("minecraft", path)
                            .ok()
                            .and_then(|id| host.item_key(&id))
                    });
                    let living_opt = host.living(p.entity());
                    let has_leather = living_opt.is_some_and(|living| {
                        [
                            EquipmentSlot::Head,
                            EquipmentSlot::Chest,
                            EquipmentSlot::Legs,
                            EquipmentSlot::Feet,
                        ]
                        .into_iter()
                        .any(|slot| {
                            living
                                .equipment(host, slot)
                                .is_some_and(|st| leather_keys.contains(&Some(st.item())))
                        })
                    });
                    if !near_heat && !has_leather && (ticks % 40 == 0) {
                        let _ = p.entity().hurt(host, "minecraft:freeze", 1.0, None, None);
                    }
                    if !near_heat {
                        if let (Some(key), Some(living)) = (slowness_key, living_opt) {
                            let _ = living.add_effect(
                                host,
                                &ActiveEffect::new(key, 45, 1, true, false, true),
                            );
                        }
                    }
                }
                WeatherPhase::Rain if !is_rain_break => {}
                _ => {}
            }
        }
    }

    fn current_calendar_and_spell(
        clock_time: i64,
        cfg: &SkyForgeConfig,
        season_override: Option<Season>,
        weather_override: Option<WeatherPhase>,
    ) -> (CalendarDate, ActiveSpell) {
        let date = calendar_from_clock(clock_time, cfg.days_per_month);
        let mut spell = resolve_spell(date, cfg.weather_seed, season_override);
        if let Some(w) = weather_override {
            spell.core_weather = w;
            spell.effective_weather = w;
            spell.is_rain_break = false;
        }
        (date, spell)
    }
}

#[mod_api::horizon_mod]
impl Hooks for SkyForgeMod {
    fn register(&self, _r: &mut dyn Registrar, _ctx: &RegistrationContext) {
        let _ = state();
        eprintln!("[skyforge] loaded v0.2.0 (Indian 6-season calendar, spells, custom snow, fog, seasonal foliage)");
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new("skyforge"));
        event.commands.push(Command::new("skyforge status"));
        event.commands.push(Command::new("skyforge auto"));
        for cmd in [
            "skyforge setseason spring",
            "skyforge setseason summer",
            "skyforge setseason monsoon",
            "skyforge setseason autumn",
            "skyforge setseason prewinter",
            "skyforge setseason winter",
            "skyforge setweather clear",
            "skyforge setweather rain",
            "skyforge setweather storm",
            "skyforge setweather heatwave",
            "skyforge setweather fog",
            "skyforge setweather snow",
            "skyforge setweather blizzard",
        ] {
            event.commands.push(Command::new(cmd));
        }
    }

    fn run_mod_command(&self, host: &mut dyn ServerHost, event: &mut RunModCommandEvent<'_>) -> Flow {
        let path = &event.command.literals;
        if path.first().map(|s| s.as_str()) != Some("skyforge") {
            return Flow::Continue;
        }
        let sub = path.get(1).map(|s| s.as_str()).unwrap_or("status");
        let arg = path.get(2).map(|s| s.as_str());
        let levels = host.levels().list_levels();
        let Some(overworld) = levels.into_iter().next() else {
            return Flow::Cancel;
        };
        let clock = overworld.clock_time(host).unwrap_or(0);

        let reply = match sub {
            "auto" => {
                if let Ok(mut st) = state().lock() {
                    st.season_override = None;
                    st.weather_override = None;
                    st.needs_biome_refresh = true;
                }
                "SkyForge: Returned to automatic Indian seasonal calendar (world clock untouched)."
                    .to_string()
            }
            "setseason" => {
                if let Some(s) = arg.and_then(Season::parse) {
                    if let Ok(mut st) = state().lock() {
                        st.season_override = Some(s);
                        st.active_season = s;
                        st.needs_biome_refresh = true;
                    }
                    format!(
                        "SkyForge: Season override set to {} (world clock unchanged; use /skyforge auto to reset).",
                        s.display_name()
                    )
                } else {
                    "SkyForge: Unknown season. Use: spring|summer|monsoon|autumn|prewinter|winter."
                        .to_string()
                }
            }
            "setweather" => {
                if let Some(w) = arg.and_then(WeatherPhase::parse) {
                    if let Ok(mut st) = state().lock() {
                        st.weather_override = Some(w);
                        st.active_weather = w;
                        st.active_is_rain_break = false;
                    }
                    format!(
                        "SkyForge: Weather override set to {} (world clock unchanged; use /skyforge auto to reset).",
                        w.as_str()
                    )
                } else {
                    "SkyForge: Unknown weather. Use: clear|rain|storm|heatwave|fog|snow|blizzard."
                        .to_string()
                }
            }
            _ => {
                let (cfg, s_ovr, w_ovr) = state()
                    .lock()
                    .map(|s| (s.config.clone(), s.season_override, s.weather_override))
                    .unwrap_or_else(|_| (SkyForgeConfig::default(), None, None));
                let (date, spell) = Self::current_calendar_and_spell(clock, &cfg, s_ovr, w_ovr);
                let season = s_ovr.unwrap_or(date.season);
                let break_note = if spell.is_rain_break { " (short dry break)" } else { "" };
                let ovr_note = if s_ovr.is_some() || w_ovr.is_some() {
                    " [override active]"
                } else {
                    ""
                };
                format!(
                    "SkyForge v0.2.0 | Year {} Month {} Day {} | {} | Weather: {}{} | {} day(s) left in spell{}",
                    date.year,
                    date.month,
                    date.day_of_month,
                    season.display_name(),
                    spell.effective_weather.as_str(),
                    break_note,
                    spell.days_left,
                    ovr_note
                )
            }
        };
        let _ = host.messages().broadcast(Text::literal(reply));
        Flow::Cancel
    }

    fn block_changed(&self, _host: &dyn mod_api::LevelHost, event: &mut BlockChangedEvent) {
        // Remove broken or replaced SkyForge-placed snow blocks immediately.
        let dim = match event.dimension {
            mod_api::LevelDimension::Overworld => "minecraft:overworld",
            mod_api::LevelDimension::Nether => "minecraft:the_nether",
            mod_api::LevelDimension::End => "minecraft:the_end",
            _ => "minecraft:overworld",
        };
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if let Ok(mut st) = state().lock() {
            if st.snow_block_state == Some(event.new) {
                return;
            }
            if let Some(set) = st.placed_snow.get_mut(dim) {
                if set.remove(&pos) {
                    st.snow_dirty = true;
                }
            }
        }
    }

    fn world_saved(&self, _host: &mut dyn ServerHost, _event: &mut WorldSavedEvent) {
        if let Ok(mut st) = state().lock() {
            if st.snow_dirty {
                save_placed_snow(&st.world_tag, &st.placed_snow);
                st.snow_dirty = false;
            }
        }
    }

    fn server_tick(&self, host: &mut dyn ServerHost, _event: &mut ServerTickEvent<'_>) {
        if !host.server_has_time() {
            return;
        }
        let levels = host.levels().list_levels();
        let Some(overworld) = levels.into_iter().next() else {
            return;
        };
        let clock = overworld.clock_time(host).unwrap_or(0);

        let (run_step, ticks, mut rng, season, weather, is_rain_break, announce, set_rule) = {
            let Ok(mut st) = state().lock() else {
                return;
            };
            st.ticks = st.ticks.wrapping_add(1);
            let (date, spell) = Self::current_calendar_and_spell(
                clock,
                &st.config,
                st.season_override,
                st.weather_override,
            );
            let season = st.season_override.unwrap_or(date.season);
            let announce = if st.last_season != Some(season) {
                let first = st.last_season.is_none();
                st.last_season = Some(season);
                st.needs_biome_refresh = true;
                if first { None } else { Some((season, date.year, date.month)) }
            } else {
                None
            };

            st.active_season = season;
            st.active_weather = spell.effective_weather;
            st.active_is_rain_break = spell.is_rain_break;

            let set_rule = if !st.gamerule_set {
                st.gamerule_set = true;
                true
            } else {
                false
            };

            (
                st.ticks % TICK_INTERVAL == 0,
                st.ticks,
                st.rng,
                season,
                spell.effective_weather,
                spell.is_rain_break,
                announce,
                set_rule,
            )
        };

        if set_rule {
            // Cache snow_block state id for fast block_changed filtering and stop vanilla weather cycle.
            if let Some(sb) = host.block_state_id("minecraft:snow_block") {
                if let Ok(mut st) = state().lock() {
                    st.snow_block_state = Some(sb);
                }
            }
            let _ = overworld.set_game_rule(host, "doWeatherCycle", GameRuleValue::Bool(false));
            let _ = overworld.set_game_rule(host, "advance_weather", GameRuleValue::Bool(false));
        }
        if let Some((new_season, year, month)) = announce {
            let _ = host.messages().broadcast(Text::literal(format!(
                "[SkyForge] A new season has begun: {} (Year {year}, Month {month})!",
                new_season.display_name()
            )));
        }

        // Keep vanilla weather state synced to our deterministic spell (blizzard has NO thunder).
        let (want_rain, want_thunder) = match weather {
            WeatherPhase::Rain if !is_rain_break => (true, false),
            WeatherPhase::Thunderstorm => (true, true),
            WeatherPhase::Snow | WeatherPhase::Blizzard => (true, false),
            _ => (false, false),
        };
        if want_rain {
            let _ = overworld.set_weather(host, 0, 20 * 60, true, want_thunder);
            let _ = overworld.set_weather_levels(host, 1.0, if want_thunder { 1.0 } else { 0.0 });
        } else {
            let _ = overworld.set_weather(host, 20 * 60, 0, false, false);
            let _ = overworld.set_weather_levels(host, 0.0, 0.0);
        }

        if !run_step {
            return;
        }

        // Consequences on players (survival + exposed to open sky).
        Self::apply_player_consequences(host, overworld, weather, is_rain_break, ticks);

        let players = host.players().server_players();
        let dim = "minecraft:overworld";
        let mut any_snowing = false;

        for p in players {
            let Some(pos) = p.entity().position_at(host, 1.0) else {
                continue;
            };
            let px = pos[0].floor() as i32;
            let py = pos[1].floor() as i32;
            let pz = pos[2].floor() as i32;

            if weather.is_snowy() {
                if let Some(b) = overworld.biome_at(host, [px, py, pz]) {
                    if classify_biome_seasonal(&b, py, season) == BiomeClimate::ColdSnow {
                        any_snowing = true;
                    }
                }
            }

            let mut cols = Vec::with_capacity(SAMPLES_PER_PLAYER);
            for _ in 0..SAMPLES_PER_PLAYER {
                let dx = ((Self::next_rand(&mut rng) % ((SAMPLE_RADIUS * 2 + 1) as u64)) as i32)
                    - SAMPLE_RADIUS;
                let dz = ((Self::next_rand(&mut rng) % ((SAMPLE_RADIUS * 2 + 1) as u64)) as i32)
                    - SAMPLE_RADIUS;
                cols.push((px + dx, pz + dz));
            }
            // BUG FIX: use Heightmap::WorldSurface so crops, fire, and snow layers are NOT skipped!
            if let Ok(heights) = host.surface_heights(dim, &cols, Heightmap::WorldSurface) {
                for (&(cx, cz), hy) in cols.iter().zip(heights.into_iter()) {
                    if let Some(top_y) = hy {
                        Self::step_column(
                            host,
                            overworld,
                            dim,
                            cx,
                            top_y - 1,
                            cz,
                            season,
                            weather,
                            is_rain_break,
                            &mut rng,
                        );
                    }
                }
            }
        }

        if let Ok(mut st) = state().lock() {
            st.rng = rng;
            st.active_snowing_here = any_snowing;
        }
    }

    fn biome_colors(&self, _host: &dyn mod_api::ClientHost, event: &mut BiomeColorsEvent<'_>) {
        let season = state()
            .lock()
            .map(|s| s.active_season)
            .unwrap_or(Season::Spring);
        let t = season.biome_tint();
        let c: &mut BiomeColors = event.colors;
        c.grass = t.grass;
        c.foliage = t.foliage;
        c.dry_foliage = t.dry_foliage;
        c.water = t.water;
    }

    fn sky_environment(&self, _host: &dyn mod_api::ClientHost, event: &mut SkyEnvironmentEvent) {
        let (weather, is_break) = state()
            .lock()
            .map(|s| (s.active_weather, s.active_is_rain_break))
            .unwrap_or((WeatherPhase::Clear, false));
        match weather {
            WeatherPhase::Clear | WeatherPhase::Heatwave => {
                event.rain = 0.0;
                event.thunder = 0.0;
            }
            WeatherPhase::Fog => {
                event.rain = 0.0;
                event.thunder = 0.0;
            }
            WeatherPhase::Rain => {
                event.rain = if is_break { 0.0 } else { 1.0 };
                event.thunder = 0.0;
            }
            WeatherPhase::Thunderstorm => {
                event.rain = 1.0;
                event.thunder = 1.0;
            }
            WeatherPhase::Snow | WeatherPhase::Blizzard => {
                event.rain = 0.85;
                event.thunder = 0.0;
            }
        }
    }

    fn render_weather(
        &self,
        _host: &mut dyn mod_api::ClientHost,
        event: &mut RenderWeatherEvent<'_>,
    ) -> Flow {
        // Cancel vanilla rain columns during SkyForge snowfall so our custom 3D snowflakes draw cleanly!
        let snowing = state()
            .lock()
            .map(|s| s.active_weather.is_snowy() && s.active_snowing_here)
            .unwrap_or(false);
        if snowing {
            event.cancelled = true;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn tick_weather_effects(
        &self,
        host: &mut dyn mod_api::ClientHost,
        event: &mut TickWeatherEffectsEvent<'_>,
    ) -> Flow {
        // Refresh client biome colours when a season changes.
        let do_refresh = if let Ok(mut st) = state().lock() {
            if st.needs_biome_refresh || st.last_visual_season != Some(st.active_season) {
                st.needs_biome_refresh = false;
                st.last_visual_season = Some(st.active_season);
                true
            } else {
                false
            }
        } else {
            false
        };
        if do_refresh {
            host.refresh_biome_colors();
        }

        // Suppress rain splash particles & rain audio when snowing or during dry breaks / fog / heatwave.
        let suppress = state()
            .lock()
            .map(|s| {
                (s.active_weather.is_snowy() && s.active_snowing_here)
                    || s.active_is_rain_break
                    || matches!(s.active_weather, WeatherPhase::Fog | WeatherPhase::Heatwave)
            })
            .unwrap_or(false);
        if suppress {
            event.cancelled = true;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn compute_fog_color(
        &self,
        _host: &dyn mod_api::ClientHost,
        event: &mut ComputeFogColorEvent<'_>,
    ) {
        if event.fog_type != FogType::Atmospheric {
            return;
        }
        let weather = state()
            .lock()
            .map(|s| s.active_weather)
            .unwrap_or(WeatherPhase::Clear);
        match weather {
            WeatherPhase::Fog => {
                *event.rgb = [0.76, 0.79, 0.82];
            }
            WeatherPhase::Blizzard => {
                *event.rgb = [0.84, 0.88, 0.94];
            }
            WeatherPhase::Heatwave => {
                event.rgb[0] = (event.rgb[0] * 1.08 + 0.04).clamp(0.0, 1.0);
                event.rgb[1] = (event.rgb[1] * 1.01 + 0.01).clamp(0.0, 1.0);
                event.rgb[2] = (event.rgb[2] * 0.86).clamp(0.0, 1.0);
            }
            _ => {}
        }
    }

    fn render_fog(&self, _host: &dyn mod_api::ClientHost, event: &mut RenderFogEvent<'_>) {
        if event.fog_type != FogType::Atmospheric {
            return;
        }
        let weather = state()
            .lock()
            .map(|s| s.active_weather)
            .unwrap_or(WeatherPhase::Clear);
        let fog: &mut FogData = event.fog;
        match weather {
            WeatherPhase::Fog => {
                fog.environmental_start = 4.0;
                fog.environmental_end = 36.0;
                fog.render_distance_start = 6.0;
                fog.render_distance_end = 42.0;
            }
            WeatherPhase::Blizzard => {
                fog.environmental_start = 1.5;
                fog.environmental_end = 18.0;
                fog.render_distance_start = 2.0;
                fog.render_distance_end = 22.0;
            }
            _ => {}
        }
    }

    fn submit_custom_geometry(
        &self,
        _host: &dyn mod_api::ClientHost,
        event: &mut SubmitCustomGeometryEvent<'_>,
    ) {
        let (weather, snowing_here) = state()
            .lock()
            .map(|s| (s.active_weather, s.active_snowing_here))
            .unwrap_or((WeatherPhase::Clear, false));
        if !weather.is_snowy() || !snowing_here {
            return;
        }
        let is_blizzard = weather == WeatherPhase::Blizzard;
        let count = if is_blizzard {
            BLIZZARD_FLAKE_COUNT
        } else {
            SNOW_FLAKE_COUNT
        };
        let t = (event.view.game_time as f64) + (event.view.partial_tick as f64);
        let cam = event.view.camera;
        let radius = if is_blizzard { 14.0 } else { 18.0 };
        let height_span = 14.0;
        let fall_speed = if is_blizzard { 0.28 } else { 0.11 };
        let wind_speed = if is_blizzard { 0.22 } else { 0.04 };
        let color: u32 = if is_blizzard { 0xE6F2F8FF } else { 0xD8FFFFFF };
        let half = if is_blizzard { 0.075 } else { 0.06 };

        let mut quads = Vec::with_capacity(count);
        for i in 0..count {
            let h1 = splitmix64(i as u64 ^ 0x9E37_79B9);
            let h2 = splitmix64(h1 ^ 0xBF58_476D);
            let h3 = splitmix64(h2 ^ 0x94D0_49BB);
            let ox = ((h1 & 0xFFFF) as f64 / 65535.0) * 2.0 * radius - radius;
            let oz = ((h2 & 0xFFFF) as f64 / 65535.0) * 2.0 * radius - radius;
            let oy = ((h3 & 0xFFFF) as f64 / 65535.0) * height_span;

            let wx = cam[0] + (ox + t * wind_speed).rem_euclid(2.0 * radius) - radius;
            let wz = cam[2] + (oz + t * wind_speed * 0.45).rem_euclid(2.0 * radius) - radius;
            let wy = cam[1] + (oy - t * fall_speed).rem_euclid(height_span) - 2.0;

            quads.push(WorldQuad::new(
                [
                    [wx - half, wy - half, wz],
                    [wx + half, wy - half, wz],
                    [wx + half, wy + half, wz],
                    [wx - half, wy + half, wz],
                ],
                color,
                WorldDepth::Tested,
            ));
        }
        let draw: &mut dyn WorldDrawContext = event.draw;
        let _ = draw.quads(&quads);
    }
}
