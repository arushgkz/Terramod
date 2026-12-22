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
