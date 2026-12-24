//! PeakVillages — Adaptive mountain & snowy alpine villages native mod for Horizon.
//!
//! Portable, zero-mixin native mod designed to harmonize with **RidgeForge** terrain
//! and **SkyForge Weather**:
//! - Every house adapts to the real mountainside with deep solid stone/deepslate
//!   foundations reaching below its lowest ground corner (**zero floating houses**).
//! - Paths carve cleanly into upward slopes and build stepped stone retaining walls
//!   across drops to connect every house to the central plaza and terraced farm.
//! - Two distinct themes:
//!   - **Snowy Alpine** (`snowy_slopes`, `grove`, `snowy_taiga`, `frozen_peaks`, `jagged_peaks`, `y >= 168`)
//!   - **Uttarakhand Mountain Meadow** (`meadow`, `cherry_grove`, `windswept_hills`, `stony_peaks`, `taiga`, `y >= 86`)
//! - Warm glowing lanterns keep doorways, plazas, and terraced farms clear of stacking
//!   snow when running alongside **SkyForge Weather**.
//! - **Commands**:
//!   - `/peakvillage build` — builds a mountain village adapted to the slope right here
//!   - `/peakvillage snowy` — builds a snowy alpine chalet village right here
//!   - `/peakvillage meadow` — builds a Uttarakhand mountain meadow village right here
//!   - `/peakvillage status` — prints built count and active style info

mod builder;

use builder::{
    build_house, build_mountain_path, build_plaza, build_terraced_farm, splitmix64, BlockOp,
    HouseSite, VillagePalette, VillageStyle,
};
use mod_api::{
    self, BlockEdit, BlockRun, BlockState, Flow, Heightmap, Hooks, RegisterCommandsEvent,
    Registrar, RegistrationContext, RunModCommandEvent, ServerHost, ServerTickEvent, Text,
};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

const GRID_CELL_SIZE: i32 = 384; // At most 1 automatic mountain village per 384x384 block cell.
const AUTO_CHECK_INTERVAL: u64 = 100; // Check every 5 seconds (zero lag).

#[derive(Default)]
struct VillageState {
    ticks: u64,
    rng: u64,
    visited_cells: HashSet<(i32, i32)>,
    built_count: usize,
}

// Lazy Mutex wrapper to avoid non-const static HashSet::new().
static VILLAGES: std::sync::OnceLock<Mutex<VillageState>> = std::sync::OnceLock::new();

fn state() -> &'static Mutex<VillageState> {
    VILLAGES.get_or_init(|| {
        Mutex::new(VillageState {
            ticks: 0,
            rng: 0x9E37_79B9_2026_7777,
            visited_cells: HashSet::new(),
            built_count: 0,
        })
    })
}

#[derive(Default)]
pub struct PeakVillagesMod;

impl PeakVillagesMod {
    fn query_height(host: &mut dyn ServerHost, dim: &str, x: i32, z: i32) -> Option<i32> {
        let cols = [(x, z)];
        let res = host
            .surface_heights(dim, &cols, Heightmap::MotionBlocking)
            .ok()?;
        res.into_iter().next().flatten().map(|h| h - 1)
    }

    fn sample_footprint_bounds(
        host: &mut dyn ServerHost,
        dim: &str,
        cx: i32,
        cz: i32,
        hw: i32,
        hd: i32,
    ) -> Option<(i32, i32)> {
        let mut cols = Vec::new();
        for dx in [-hw, 0, hw] {
            for dz in [-hd, 0, hd] {
                cols.push((cx + dx, cz + dz));
            }
        }
        let heights = host
            .surface_heights(dim, &cols, Heightmap::MotionBlocking)
            .ok()?;
        let mut min_h = i32::MAX;
        let mut max_h = i32::MIN;
        let mut sum = 0i32;
        let mut count = 0i32;
        for h in heights.into_iter().flatten() {
            let y = h - 1;
            min_h = min_h.min(y);
            max_h = max_h.max(y);
            sum += y;
            count += 1;
        }
        if count < 5 {
            return None;
        }
        // Sit the floor near the upper half of the slope so downhill corners get deep
        // solid foundations and uphill walls tuck naturally into the mountainside.
        let floor_y = (sum / count).max(min_h + 1);
        Some((floor_y, min_h))
    }

    fn apply_ops(host: &mut dyn ServerHost, dim: &str, ops: Vec<BlockOp>) -> usize {
        let mut palette: Vec<BlockState> = Vec::new();
        let mut idx_map: HashMap<&'static str, u32> = HashMap::new();
        let mut runs: Vec<BlockRun> = Vec::with_capacity(ops.len());

        for op in ops {
            let p_idx = if let Some(&existing) = idx_map.get(op.state) {
                existing
            } else if let Some(st) = host.block_state_id(op.state) {
                let i = palette.len() as u32;
                palette.push(st);
                idx_map.insert(op.state, i);
                i
            } else {
                continue;
            };
            runs.push(BlockRun {
                x: op.x,
                z: op.z,
                y: op.y,
                height: 1,
                surface: None,
                block: p_idx,
                only: None,
            });
        }

        if runs.is_empty() {
            return 0;
        }
        let edit = BlockEdit {
            palette,
            filters: Vec::new(),
            runs,
        };
        host.edit_blocks(dim, &edit).unwrap_or(0) as usize
    }

    fn spawn_village(
        host: &mut dyn ServerHost,
        dim: &str,
        cx: i32,
        cz: i32,
        style: VillageStyle,
    ) -> Option<(i32, usize, usize)> {
        let (plaza_y, plaza_min) = Self::sample_footprint_bounds(host, dim, cx, cz, 4, 4)?;
        let pal = VillagePalette::for_style(style);
        let mut ops: Vec<BlockOp> = Vec::with_capacity(8192);

        // 1) Pre-sample surrounding ground grid once for smooth mountain paths.
        let mut gmap: HashMap<(i32, i32), i32> = HashMap::new();
        let mut cols = Vec::with_capacity(45 * 45);
        for dx in -22..=22 {
            for dz in -22..=22 {
                cols.push((cx + dx, cz + dz));
            }
        }
        if let Ok(hs) = host.surface_heights(dim, &cols, Heightmap::MotionBlocking) {
            for (&(x, z), hy) in cols.iter().zip(hs.into_iter()) {
                if let Some(h) = hy {
                    gmap.insert((x, z), h - 1);
                }
            }
        }

        // 2) Pre-compute all house & farm sites FIRST so paths NEVER carve into walls/interiors!
        let offsets = [
            (-13, -11, 3, 3, true),
            (13, -10, 3, 3, false),
            (-12, 12, 3, 2, false),
            (13, 12, 3, 3, true),
        ];
        let mut houses: Vec<(HouseSite, bool)> = Vec::with_capacity(offsets.len());
        let mut protected: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(offsets.len() + 1);
        for (ox, oz, hw, hd, tall) in offsets {
            let hx = cx + ox;
            let hz = cz + oz;
            if let Some((floor_y, min_ground_y)) =
                Self::sample_footprint_bounds(host, dim, hx, hz, hw, hd)
            {
                let site = HouseSite {
                    cx: hx,
                    cz: hz,
                    hw,
                    hd,
                    floor_y,
                    min_ground_y,
                };
                houses.push((site, tall));
                // Include a 1-block roof-eave padding around every house footprint.
                protected.push((hx - hw - 1, hz - hd - 1, hx + hw + 1, hz + hd + 1));
            }
        }

        let fx = cx;
        let fz = cz - 13;
        let farm_bounds = Self::sample_footprint_bounds(host, dim, fx, fz, 3, 2);
        if farm_bounds.is_some() {
            protected.push((fx - 3, fz - 2, fx + 3, fz + 2));
        }

        // 3) Build stepped mountain paths FIRST (strictly avoiding all protected footprints).
        for &(site, _) in &houses {
            let door = (site.cx, site.floor_y, site.cz + site.hd + 2);
            let plaza_edge = (cx, plaza_y, cz);
            build_mountain_path(&mut ops, door, plaza_edge, pal, &protected, &|x, z| {
                *gmap.get(&(x, z)).unwrap_or(&plaza_y)
            });
        }
        if let Some((farm_y, _)) = farm_bounds {
            build_mountain_path(
                &mut ops,
                (fx, farm_y, fz + 3),
                (cx, plaza_y, cz - 4),
                pal,
                &protected,
                &|x, z| *gmap.get(&(x, z)).unwrap_or(&plaza_y),
            );
        }

        // 4) Build central plaza terrace.
        build_plaza(&mut ops, cx, cz, plaza_y, plaza_min, pal);

        // 5) Build ALL houses and terraced farm LAST so every wall, window, door & interior is 100% intact!
        for &(site, tall) in &houses {
            build_house(&mut ops, site, pal, tall);
        }
        if let Some((farm_y, farm_min)) = farm_bounds {
            build_terraced_farm(&mut ops, fx, fz, farm_y, farm_min, pal);
        }

        let placed = Self::apply_ops(host, dim, ops);

        // 6) Populate village with living villagers (1 per house + 2 in plaza) and an iron golem!
        let mut villagers_spawned = 0usize;
        for &(site, _) in &houses {
            let pos = [site.cx as f64 + 0.5, (site.floor_y + 1) as f64, site.cz as f64 + 0.5];
            if host
                .summon(dim, "minecraft:villager", pos, Default::default())
                .is_some()
            {
                villagers_spawned += 1;
            }
        }
        for (dx, dz) in [(2.5, 2.5), (-2.5, -2.5)] {
            let pos = [cx as f64 + dx, (plaza_y + 1) as f64, cz as f64 + dz];
            if host
                .summon(dim, "minecraft:villager", pos, Default::default())
                .is_some()
            {
                villagers_spawned += 1;
            }
        }
        let _ = host.summon(
            dim,
            "minecraft:iron_golem",
            [cx as f64 + 2.5, (plaza_y + 1) as f64, cz as f64 - 2.5],
            Default::default(),
        );

        if let Ok(mut st) = state().lock() {
            st.built_count += 1;
        }
        Some((plaza_y, placed, villagers_spawned))
    }
}

#[mod_api::horizon_mod]
impl Hooks for PeakVillagesMod {
    fn register(&self, _r: &mut dyn Registrar, _ctx: &RegistrationContext) {
        eprintln!("[peakvillages] loaded v0.1.2 (intact walls, cozy beds, villagers & golem, zero floating foundations)");
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(mod_api::Command::new("peakvillage"));
        event.commands.push(mod_api::Command::new("peakvillage build"));
        event.commands.push(mod_api::Command::new("peakvillage snowy"));
        event.commands.push(mod_api::Command::new("peakvillage meadow"));
        event.commands.push(mod_api::Command::new("peakvillage status"));
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        let path = &event.command.literals;
        if path.first().map(|s| s.as_str()) != Some("peakvillage") {
            return Flow::Continue;
        }
        let arg = path.get(1).map(|s| s.as_str()).unwrap_or("build");
        if arg == "status" {
            let count = state().lock().map(|s| s.built_count).unwrap_or(0);
            let _ = host.messages().broadcast(Text::literal(format!(
                "PeakVillages v0.1.2 | villages built: {count} | /peakvillage build|snowy|meadow"
            )));
            return Flow::Cancel;
        }

        let Some(p) = host.players().acting_player() else {
            return Flow::Cancel;
        };
        let Some(pos) = p.entity().position_at(host, 1.0) else {
            return Flow::Cancel;
        };
        let cx = pos[0].floor() as i32;
        let cz = pos[2].floor() as i32;
        let dim = "minecraft:overworld";
        let levels = host.levels().list_levels();
        let overworld = levels.into_iter().next();

        let style = match arg {
            "snowy" => VillageStyle::SnowyAlpine,
            "meadow" => VillageStyle::MountainMeadow,
            _ => {
                let y = Self::query_height(host, dim, cx, cz).unwrap_or(pos[1].floor() as i32);
                let biome = overworld
                    .and_then(|l| l.biome_at(host, [cx, y, cz]))
                    .unwrap_or_default();
                VillageStyle::from_biome(&biome, y).unwrap_or(VillageStyle::MountainMeadow)
            }
        };

        match Self::spawn_village(host, dim, cx, cz, style) {
            Some((py, placed, villagers)) => {
                let _ = host.messages().broadcast(Text::literal(format!(
                    "PeakVillages: Built {} village at ({cx}, {py}, {cz}) ({placed} blocks, {villagers} villagers + golem).",
                    style.as_str()
                )));
            }
            None => {
                let _ = host.messages().broadcast(Text::literal(
                    "PeakVillages: Could not read loaded terrain here; stand on loaded land and try again.",
                ));
            }
        }
        Flow::Cancel
    }

    fn server_tick(&self, host: &mut dyn ServerHost, _event: &mut ServerTickEvent<'_>) {
        if !host.server_has_time() {
            return;
        }
        let should_scan = {
            let Ok(mut st) = state().lock() else {
                return;
            };
            st.ticks = st.ticks.wrapping_add(1);
            st.ticks % AUTO_CHECK_INTERVAL == 0
        };
        if !should_scan {
            return;
        }

        let levels = host.levels().list_levels();
        let Some(overworld) = levels.into_iter().next() else {
            return;
        };
        let players = host.players().server_players();
        let dim = "minecraft:overworld";

        for p in players {
            let Some(pos) = p.entity().position_at(host, 1.0) else {
                continue;
            };
            let px = pos[0].floor() as i32;
            let pz = pos[2].floor() as i32;
            let cell = (px.div_euclid(GRID_CELL_SIZE), pz.div_euclid(GRID_CELL_SIZE));

            let (try_spawn, cx, cz) = {
                let Ok(mut st) = state().lock() else {
                    continue;
                };
                if !st.visited_cells.insert(cell) {
                    continue;
                }
                let h = splitmix64(
                    st.rng
                        ^ (cell.0 as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        ^ (cell.1 as i64 as u64).rotate_left(31),
                );
                st.rng = h;
                // Place at a deterministic offset ahead/near the cell center on ~60% of mountain cells.
                let chance = h % 100;
                let ox = ((h >> 8) as i32).rem_euclid(96) - 48;
                let oz = ((h >> 16) as i32).rem_euclid(96) - 48;
                (chance < 60, px + ox, pz + oz)
            };

            if !try_spawn {
                continue;
            }
            let Some(y) = Self::query_height(host, dim, cx, cz) else {
                continue;
            };
            let Some(biome) = overworld.biome_at(host, [cx, y, cz]) else {
                continue;
            };
            let Some(style) = VillageStyle::from_biome(&biome, y) else {
                continue;
            };
            let _ = Self::spawn_village(host, dim, cx, cz, style);
        }
    }
}
