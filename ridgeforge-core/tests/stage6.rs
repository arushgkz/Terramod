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
fn structures_enabled_defaults_false_and_parses_in_toml() {
    let cfg = Config::default();
    assert!(!cfg.structures_enabled);
    let parsed = Config::from_toml("preset = \"islands\"\nstructures_enabled = true\n").unwrap();
    assert_eq!(parsed.preset, Preset::Islands);
    assert!(parsed.structures_enabled);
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
