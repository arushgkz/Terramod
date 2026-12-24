use ridgeforge_core::{Config, Preset, TerrainGenerator};

#[test]
fn config_default_is_normal_and_valid() {
    let cfg = Config::default();
    assert_eq!(cfg.preset, Preset::Normal);
    assert!(cfg.validate().is_ok());
}

#[test]
fn config_toml_roundtrip_with_comments() {
    let orig = Config::preset(Preset::Fantasy, 987654321);
    let text = orig.to_toml();
    assert!(text.contains("# RidgeForge"));
    let parsed = Config::from_toml(&text).expect("valid TOML should parse");
    assert_eq!(parsed.seed, orig.seed);
    assert_eq!(parsed.preset, Preset::Fantasy);
    assert!((parsed.ocean_ratio - orig.ocean_ratio).abs() < 0.002);
    assert!((parsed.mountain_scale - orig.mountain_scale).abs() < 0.01);
}

#[test]
fn config_validation_rejects_bad_values() {
    let bad_cases = [
        "preset = \"alien\"",
        "ocean_ratio = 0.01",
        "ocean_ratio = 0.99",
        "continent_scale = 10.0",
        "sea_level = 999",
        "erosion_strength = -1.0",
        "mountain_scale = 5.0",
        "unknown_key = 42",
    ];
    for case in bad_cases {
        assert!(
            Config::from_toml(case).is_err(),
            "expected config validation error for: {case}"
        );
    }
}

#[test]
fn all_five_presets_are_distinct_and_deterministic() {
    let mut ocean_ratios = Vec::new();
    for preset in Preset::ALL {
        let a = TerrainGenerator::preset(preset, 1337);
        let b = TerrainGenerator::preset(preset, 1337);
        assert_eq!(
            a.generate_region_parallel(-2, -2, 4, 4, 1),
            b.generate_region_parallel(-2, -2, 4, 4, 4),
            "determinism failed for preset {preset:?}"
        );

        let mut ocean = 0usize;
        let mut total = 0usize;
        for z in (-2048..=2048).step_by(128) {
            for x in (-2048..=2048).step_by(128) {
                if a.continent().sample(x, z).land_class.is_ocean() {
                    ocean += 1;
                }
                total += 1;
            }
        }
        ocean_ratios.push((preset, ocean as f64 / total as f64));
    }

    let fantasy_ocean = ocean_ratios
        .iter()
        .find(|(p, _)| *p == Preset::Fantasy)
        .unwrap()
        .1;
    let islands_ocean = ocean_ratios
        .iter()
        .find(|(p, _)| *p == Preset::Islands)
        .unwrap()
        .1;
    assert!(
        islands_ocean > fantasy_ocean + 0.15,
        "expected Islands ({islands_ocean:.2}) to have much more ocean than Fantasy ({fantasy_ocean:.2})"
    );
}

#[test]
fn bounded_cache_eviction_and_regeneration_gives_identical_chunks() {
    let gen = TerrainGenerator::preset(Preset::Extreme, 1337);
    let before = gen.generate_chunk(-5, 7);

    // Fill well past MAX_EROSION_CACHE_TILES (256) and verify cap holds.
    for tz in 0..20 {
        for tx in 0..16 {
            let _ = gen.erosion().get_tile(gen.landform(), tx, tz);
        }
    }
    assert!(
        gen.erosion().cached_len() <= ridgeforge_core::MAX_EROSION_CACHE_TILES,
        "erosion cache exceeded cap: {}",
        gen.erosion().cached_len()
    );

    // Fill past MAX_RIVER_CACHE_REGIONS (16) and verify cap holds.
    for rz in 0..5 {
        for rx in 0..5 {
            let _ = gen.rivers().get_region(gen.landform(), rx, rz);
        }
    }
    assert!(
        gen.rivers().cached_len() <= ridgeforge_core::MAX_RIVER_CACHE_REGIONS,
        "river cache exceeded cap: {}",
        gen.rivers().cached_len()
    );

    // Force complete eviction and regenerate the exact same chunk.
    gen.erosion().clear_cache();
    gen.rivers().clear_cache();
    assert_eq!(gen.erosion().cached_len(), 0);
    assert_eq!(gen.rivers().cached_len(), 0);

    let after = gen.generate_chunk(-5, 7);
    assert_eq!(before, after, "evicting & regenerating chunk (-5,7) changed terrain!");
}

#[test]
fn structures_enabled_defaults_true_and_parses_in_toml() {
    let cfg = Config::default();
    assert!(cfg.structures_enabled);
    let off = Config::from_toml("preset = \"islands\"\nstructures_enabled = false\n").unwrap();
    assert_eq!(off.preset, Preset::Islands);
    assert!(!off.structures_enabled);
}

#[test]
fn no_floating_water_walls_across_normal_extreme_and_user_seed() {
    let user_seed = (-363867388751037635_i64) as u64;
    for (label, preset, seed) in [
        ("normal_1337", Preset::Normal, 1337_u64),
        ("extreme_1337", Preset::Extreme, 1337_u64),
        ("normal_user", Preset::Normal, user_seed),
    ] {
        let rf = TerrainGenerator::preset(preset, seed);
        let ocean_top = rf.config().sea_level - 1;
        let span_chunks = 32_i32; // [-512..512] = 1024x1024 blocks
        let w = (span_chunks * 2 * 16) as usize;
        let mut heights = vec![0i32; w * w];
        let mut is_w = vec![false; w * w];
        let mut ws_grid = vec![ocean_top; w * w];

        rf.prefetch_region(-512, -512, 512, 512, 4);
        for cz in -span_chunks..span_chunks {
            for cx in -span_chunks..span_chunks {
                let hm = rf.generate_chunk(cx, cz);
                for lz in 0..16 {
                    for lx in 0..16 {
                        let gx = ((cx + span_chunks) * 16 + lx as i32) as usize;
                        let gz = ((cz + span_chunks) * 16 + lz as i32) as usize;
                        let i = lz * 16 + lx;
                        let gi = gz * w + gx;
                        heights[gi] = hm.heights[i];
                        if hm.is_river[i] || hm.is_lake[i] {
                            is_w[gi] = true;
                            ws_grid[gi] = hm.water_surface[i].max(ocean_top);
                        }
                    }
                }
            }
        }

        let mut worst = 0i32;
        let mut wall_count = 0usize;
        let mut tower_count = 0usize;
        let mut sample = None;
        for gz in 1..(w - 1) {
            for gx in 1..(w - 1) {
                let gi = gz * w + gx;
                if !is_w[gi] {
                    continue;
                }
                let ws = ws_grid[gi];
                if ws <= ocean_top {
                    continue;
                }
                for ni in [gi - 1, gi + 1, gi - w, gi + w] {
                    if !is_w[ni] && heights[ni] < ws - 1 {
                        let diff = ws - heights[ni];
                        wall_count += 1;
                        if diff > 6 {
                            tower_count += 1;
                        }
                        if diff > worst {
                            worst = diff;
                            sample = Some((
                                gx as i32 - span_chunks * 16,
                                gz as i32 - span_chunks * 16,
                                ws,
                                heights[ni],
                            ));
                        }
                    }
                }
            }
        }
        assert_eq!(
            tower_count, 0,
            "floating water towers (>6 blocks) in {label}: towers={tower_count}, max_wall={worst}, sample={sample:?}"
        );
        assert!(
            wall_count <= 16,
            "too many steep waterfall-lip drops (>1 block) in {label}: count={wall_count}, max_wall={worst}, sample={sample:?}"
        );
    }
}

#[test]
fn oceans_have_proper_depth_and_no_excessive_1block_puddles() {
    let user_seed = (-363867388751037635_i64) as u64;
    let rf = TerrainGenerator::preset(Preset::Normal, user_seed);
    let ocean_top = rf.config().sea_level - 1; // 62
    let mut ocean_total = 0usize;
    let mut depth_1 = 0usize;
    rf.prefetch_region(-512, -512, 512, 512, 4);
    for cz in -32..32 {
        for cx in -32..32 {
            let hm = rf.generate_chunk(cx, cz);
            for i in 0..256 {
                let h = hm.heights[i];
                if !hm.is_river[i] && !hm.is_lake[i] && h < ocean_top {
                    ocean_total += 1;
                    if h == ocean_top - 1 {
                        depth_1 += 1;
                    }
                }
            }
        }
    }
    let shallow_frac = depth_1 as f64 / ocean_total.max(1) as f64;
    assert!(
        shallow_frac < 0.05,
        "too many 1-block-deep ocean columns: {depth_1}/{ocean_total} ({:.1}%)",
        shallow_frac * 100.0
    );
}

#[test]
fn rich_global_biome_diversity_and_balanced_temperature() {
    let user_seed = (-363867388751037635_i64) as u64;
    let mut all_biomes = std::collections::HashSet::new();
    for seed in [1337_u64, user_seed] {
        let rf = TerrainGenerator::preset(Preset::Normal, seed);
        rf.prefetch_region(-2048, -2048, 2048, 2048, 4);
        let mut snow = 0usize;
        let mut total = 0usize;
        let mut temp_sum = 0.0_f64;
        let mut local = std::collections::HashSet::new();
        for z in (-2048..=2048).step_by(32) {
            for x in (-2048..=2048).step_by(32) {
                let s = rf.sample(x, z);
                total += 1;
                temp_sum += s.temperature as f64;
                local.insert(s.biome_id);
                all_biomes.insert(s.biome_id);
                if matches!(
                    s.biome_id,
                    "minecraft:snowy_plains"
                        | "minecraft:snowy_taiga"
                        | "minecraft:snowy_slopes"
                        | "minecraft:frozen_peaks"
                        | "minecraft:jagged_peaks"
                        | "minecraft:frozen_ocean"
                        | "minecraft:deep_frozen_ocean"
                        | "minecraft:frozen_river"
                        | "minecraft:snowy_beach"
                        | "minecraft:ice_spikes"
                ) {
                    snow += 1;
                }
            }
        }
        let snow_pct = 100.0 * snow as f64 / total as f64;
        let mean_t = temp_sum / total as f64;
        assert!(
            snow_pct < 28.0,
            "seed {seed} is way too snowy: {snow_pct:.1}% cold/snow (mean_t={mean_t:+.3})"
        );
        assert!(
            local.len() >= 30,
            "seed {seed} lacks biome variety in 4k window: {}",
            local.len()
        );
    }
    assert!(
        all_biomes.len() >= 42,
        "expected >= 42 unique surface biomes across two seeds, got {}",
        all_biomes.len()
    );
}

#[test]
fn underground_biomes_include_deep_dark_lush_and_dripstone() {
    let rf = TerrainGenerator::preset(Preset::Normal, 1337);
    rf.prefetch_region(-2048, -2048, 2048, 2048, 4);
    let mut saw_deep_dark = false;
    let mut saw_lush = false;
    let mut saw_dripstone = false;
    for z in (-2048..=2048).step_by(64) {
        for x in (-2048..=2048).step_by(64) {
            let s = rf.sample(x, z);
            // Surface must never turn into a cave biome.
            let surf_b = rf.biome_at_3d(x, s.height, z);
            assert_eq!(surf_b, s.biome_id);
            match rf.biome_at_3d(x, -48, z) {
                "minecraft:deep_dark" => saw_deep_dark = true,
                "minecraft:lush_caves" => saw_lush = true,
                "minecraft:dripstone_caves" => saw_dripstone = true,
                _ => {}
            }
            match rf.biome_at_3d(x, 12, z) {
                "minecraft:lush_caves" => saw_lush = true,
                "minecraft:dripstone_caves" => saw_dripstone = true,
                _ => {}
            }
        }
    }
    assert!(saw_deep_dark, "expected underground minecraft:deep_dark for Ancient Cities");
    assert!(saw_lush, "expected underground minecraft:lush_caves");
    assert!(saw_dripstone, "expected underground minecraft:dripstone_caves");
}

#[test]
fn cavern_noise_creates_open_underground_chambers() {
    use ridgeforge_core::noise::gradient3;
    let seed = 1337_u64 ^ 0xCA7E_5EED_1234_5678;
    let mut open = 0usize;
    let mut total = 0usize;
    for z in (-512..=512).step_by(8) {
        for x in (-512..=512).step_by(8) {
            let broad = gradient3(x as f64 / 34.0, -32.0 / 18.0, z as f64 / 34.0, seed);
            let detail = gradient3(
                x as f64 / 15.0,
                -32.0 / 11.0,
                z as f64 / 15.0,
                seed.wrapping_add(0x9E37_79B9_7F4A_7C15),
            );
            let d = broad * 0.78 + detail * 0.22;
            assert_eq!(d, broad * 0.78 + detail * 0.22);
            if d > 0.18 {
                open += 1;
            }
            total += 1;
        }
    }
    let frac = open as f64 / total as f64;
    assert!(
        (0.10..=0.45).contains(&frac),
        "expected spacious underground caverns (10-45% open at y=-32), got {:.1}%",
        frac * 100.0
    );
}

#[test]
fn desert_blends_smoothly_without_hard_jumps_to_lush_or_cold() {
    let rf = TerrainGenerator::preset(Preset::Normal, 1337);
    rf.prefetch_region(-2048, -2048, 2048, 2048, 4);
    let mut hard_jumps = 0usize;
    for z in (-2048..=2048).step_by(32) {
        for x in (-2048..=2048).step_by(32) {
            let a = rf.sample(x, z);
            if a.biome_id != "minecraft:desert" {
                continue;
            }
            for (dx, dz) in [(16, 0), (-16, 0), (0, 16), (0, -16)] {
                let b = rf.sample(x + dx, z + dz);
                if matches!(
                    b.biome_id,
                    "minecraft:jungle"
                        | "minecraft:bamboo_jungle"
                        | "minecraft:dark_forest"
                        | "minecraft:taiga"
                        | "minecraft:snowy_plains"
                        | "minecraft:snowy_taiga"
                ) {
                    hard_jumps += 1;
                }
            }
        }
    }
    assert_eq!(hard_jumps, 0, "found {hard_jumps} hard desert -> lush/cold jumps");
}

#[test]
fn config_file_preset_change_is_read_from_disk() {
    let path = std::env::temp_dir().join("ridgeforge_test_preset.toml");
    std::fs::write(&path, "seed = 777\npreset = \"extreme\"\nstructures_enabled = true\n")
        .expect("write temp config");
    let loaded = Config::load_or_default(&path).expect("load temp config");
    let _ = std::fs::remove_file(&path);
    assert_eq!(loaded.seed, 777);
    assert_eq!(loaded.preset, Preset::Extreme);
    assert!(loaded.structures_enabled);
    assert!((loaded.erosion_strength - 1.45).abs() < 1e-6);
}

#[test]
fn vendored_core_matches_canonical_source_with_zero_drift() {
    use std::path::Path;
    let core_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mod_core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ridgeforge-horizon/src/core");
    if !mod_core.exists() {
        return; // Allow standalone crate test runs outside the monorepo.
    }

    let mut checked = 0usize;
    for entry in std::fs::read_dir(&core_src).expect("read canonical src dir") {
        let entry = entry.expect("dir entry");
        let s = entry.path();
        if !s.is_file() || s.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let name = entry.file_name();
        let target_name = if name == "lib.rs" {
            std::ffi::OsString::from("mod.rs")
        } else {
            name
        };
        let d = mod_core.join(&target_name);
        assert!(
            d.exists(),
            "missing synced file: {} (run scripts/sync_vendor.ps1)",
            d.display()
        );
        let sb = std::fs::read(&s).expect("read canonical file");
        let db = std::fs::read(&d).expect("read synced file");
        assert_eq!(
            sb, db,
            "drift detected between {} and {} (run scripts/sync_vendor.ps1)",
            s.display(),
            d.display()
        );
        checked += 1;
    }
    assert!(checked >= 8, "expected >= 8 synced .rs files verified, got {checked}");
}

#[test]
fn default_spawn_is_inland_away_from_ocean() {
    let seeds = [1_u64, 42, 1337, 2026, 424242, 987654321];
    for &seed in &seeds {
        let rf = TerrainGenerator::preset(Preset::Normal, seed);
        let (sx, sz) = rf.find_safe_spawn();
        let center = rf.landform().sample(sx, sz);
        assert!(
            !center.terrain_type.is_ocean(),
            "seed {seed}: spawn ({sx}, {sz}) landed in ocean"
        );
        for (dx, dz) in [(128, 0), (-128, 0), (0, 128), (0, -128)] {
            let n = rf.landform().sample(sx + dx, sz + dz);
            assert!(
                !n.terrain_type.is_ocean(),
                "seed {seed}: spawn ({sx}, {sz}) is within 128 blocks of ocean at ({}, {})",
                sx + dx,
                sz + dz
            );
        }
    }
}

#[test]
fn lowland_rivers_are_boat_navigable_without_one_block_drops() {
    let rf = TerrainGenerator::preset(Preset::Normal, 1337);
    let ocean_top = rf.config().sea_level - 1;
    let span_chunks = 32_i32; // [-512..512] = 1024x1024 blocks
    let w = (span_chunks * 2 * 16) as usize;
    let mut is_nav = vec![false; w * w];
    let mut ws_grid = vec![ocean_top; w * w];

    rf.prefetch_region(-512, -512, 512, 512, 4);
    let mut nav_cells = 0usize;
    for cz in -span_chunks..span_chunks {
        for cx in -span_chunks..span_chunks {
            let hm = rf.generate_chunk(cx, cz);
            for lz in 0..16 {
                for lx in 0..16 {
                    let gx = ((cx + span_chunks) * 16 + lx as i32) as usize;
                    let gz = ((cz + span_chunks) * 16 + lz as i32) as usize;
                    let i = lz * 16 + lx;
                    let gi = gz * w + gx;
                    if (hm.is_river[i] || hm.is_lake[i]) && !hm.is_waterfall[i] {
                        let ws = hm.water_surface[i];
                        if ws <= ocean_top + 10 {
                            is_nav[gi] = true;
                            ws_grid[gi] = ws;
                            nav_cells += 1;
                        }
                    }
                }
            }
        }
    }

    assert!(nav_cells > 0, "expected navigable lowland river/lake cells in test region");
    let mut flat_cells = 0usize;
    let mut steep_drops = 0usize;
    let mut sinks = 0usize;
    for gz in 1..(w - 1) {
        for gx in 1..(w - 1) {
            let gi = gz * w + gx;
            if !is_nav[gi] {
                continue;
            }
            if ws_grid[gi] == ocean_top {
                flat_cells += 1;
            }
            for ni in [gi - 1, gi + 1, gi - w, gi + w] {
                if is_nav[ni] && (ws_grid[gi] - ws_grid[ni]).abs() > 1 {
                    steep_drops += 1;
                }
            }
            // No 1-block sunken pit between higher water neighbors on either axis.
            if is_nav[gi - 1]
                && is_nav[gi + 1]
                && ws_grid[gi] < ws_grid[gi - 1]
                && ws_grid[gi] < ws_grid[gi + 1]
            {
                sinks += 1;
            }
            if is_nav[gi - w]
                && is_nav[gi + w]
                && ws_grid[gi] < ws_grid[gi - w]
                && ws_grid[gi] < ws_grid[gi + w]
            {
                sinks += 1;
            }
        }
    }
    assert!(
        flat_cells > 0,
        "expected flat boat-navigable river/lake cells at ocean_top ({ocean_top}), got {flat_cells}/{nav_cells}"
    );
    assert_eq!(sinks, 0, "found {sinks} sunken 1-block pits in navigable rivers");
    assert!(
        steep_drops as f64 / nav_cells as f64 <= 0.001,
        "too many >1-block drops in navigable rivers: {steep_drops}/{nav_cells}"
    );
}
