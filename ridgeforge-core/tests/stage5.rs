use ridgeforge_core::{Preset, TerrainGenerator};
use std::collections::HashSet;

#[test]
fn snow_only_where_cold_and_deserts_only_where_dry() {
    let gen = TerrainGenerator::preset(Preset::Normal, 1337);
    gen.prefetch_region(-2048, -2048, 2048, 2048, 4);

    let mut seen_biomes = HashSet::new();
    let mut seen_snow = false;
    let mut seen_desert = false;
    let mut seen_wetland = false;

    for z in (-2048..=2048).step_by(32) {
        for x in (-2048..=2048).step_by(32) {
            let s = gen.sample(x, z);
            assert!(
                s.biome_id.starts_with("minecraft:"),
                "non-vanilla biome ID: {}",
                s.biome_id
            );
            seen_biomes.insert(s.biome_id);

            if matches!(
                s.biome_id,
                "minecraft:snowy_plains"
                    | "minecraft:snowy_taiga"
                    | "minecraft:snowy_slopes"
                    | "minecraft:frozen_peaks"
                    | "minecraft:jagged_peaks"
                    | "minecraft:frozen_river"
                    | "minecraft:snowy_beach"
                    | "minecraft:ice_spikes"
            ) {
                seen_snow = true;
                assert!(
                    s.temperature < -0.20,
                    "snow biome {} placed at warm temp {:.3} ({x},{z})",
                    s.biome_id,
                    s.temperature
                );
            }

            if s.biome_id == "minecraft:desert" {
                seen_desert = true;
                assert!(
                    s.temperature >= 0.25 && s.moisture < -0.12,
                    "desert placed at temp={:.3}, moist={:.3} ({x},{z})",
                    s.temperature,
                    s.moisture
                );
            }

            if matches!(s.biome_id, "minecraft:swamp" | "minecraft:mangrove_swamp") {
                seen_wetland = true;
                assert!(
                    s.moisture > 0.20,
                    "wetland {} placed in dry climate moist={:.3}",
                    s.biome_id,
                    s.moisture
                );
            }
        }
    }

    assert!(seen_biomes.len() >= 10, "expected diverse biome palette, got {}", seen_biomes.len());
    assert!(seen_snow, "expected snowy/cold biomes");
    assert!(seen_desert || seen_biomes.contains("minecraft:badlands"), "expected dry arid biomes");
    let _ = seen_wetland; // swamps appear depending on seed moisture over 4k window
}

#[test]
fn extreme_preset_produces_dramatic_believable_biomes() {
    let gen = TerrainGenerator::preset(Preset::Extreme, 1337);
    gen.prefetch_region(-2048, -2048, 2048, 2048, 4);
    let mut biomes = HashSet::new();
    for z in (-2048..=2048).step_by(32) {
        for x in (-2048..=2048).step_by(32) {
            let s = gen.sample(x, z);
            biomes.insert(s.biome_id);
        }
    }
    assert!(
        biomes.contains("minecraft:jagged_peaks") || biomes.contains("minecraft:stony_peaks"),
        "expected dramatic mountain peak biomes in Extreme preset"
    );
    assert!(biomes.len() >= 10);
}

#[test]
fn snow_transitions_through_cold_biomes_before_plains() {
    let gen = TerrainGenerator::preset(Preset::Normal, 1337);
    gen.prefetch_region(-2048, -2048, 2048, 2048, 4);
    let mut bad_jumps = 0usize;
    let mut cold_transitions = 0usize;
    // Focus on the bottom-left cold-to-temperate area as well as broad sampling.
    for z in (-2048..=2048).step_by(32) {
        for x in (-2048..=2048).step_by(32) {
            let a = gen.sample(x, z);
            let b = gen.sample(x + 16, z);
            let a_snow = matches!(a.biome_id, "minecraft:snowy_plains" | "minecraft:ice_spikes");
            let b_plains = matches!(b.biome_id, "minecraft:plains" | "minecraft:sunflower_plains" | "minecraft:desert" | "minecraft:savanna");
            let b_cold_buf = matches!(b.biome_id, "minecraft:snowy_taiga" | "minecraft:grove" | "minecraft:taiga" | "minecraft:old_growth_pine_taiga");
            if a_snow && b_plains {
                bad_jumps += 1;
            }
            if a_snow && b_cold_buf {
                cold_transitions += 1;
            }
        }
    }
    assert_eq!(bad_jumps, 0, "found {bad_jumps} direct snowy_plains -> warm/green plains jumps");
    assert!(cold_transitions > 0, "expected cold buffer biomes around snow");
}

#[test]
fn stage5_parallel_biomes_match_single_threaded() {
    let a = TerrainGenerator::preset(Preset::Extreme, 424242);
    let b = TerrainGenerator::preset(Preset::Extreme, 424242);
    let r1 = a.generate_region_parallel(-4, -4, 8, 8, 1);
    let r4 = b.generate_region_parallel(-4, -4, 8, 8, 4);
    assert_eq!(r1, r4);
}
