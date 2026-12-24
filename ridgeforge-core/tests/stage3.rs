use ridgeforge_core::{
    Preset, TerrainGenerator, TerrainType, CHUNK_SIZE, SEA_LEVEL, WORLD_MAX_Y, WORLD_MIN_Y,
};

#[test]
fn fixed_stage2_profile_has_no_vertical_step_bugs() {
    // Same slice where Stage 2 had jumps at x=-2137 (+6), x=-2099 (-7), x=-751 (+14).
    let gen = TerrainGenerator::preset(Preset::Normal, 1337);
    gen.prefetch_region(-3000, -1140, -540, -1076, 4);
    let z = -1108;
    let mut prev = gen.landform().sample(-2976, z).height;
    let mut max_step = 0i32;
    for x in -2975..=-576 {
        let cur = gen.landform().sample(x, z).height;
        let dh = (cur - prev).abs();
        if dh > max_step {
            max_step = dh;
        }
        assert!(
            dh <= 6,
            "unexpected vertical step at x={x}, z={z}: {prev} -> {cur} (dh={dh})"
        );
        prev = cur;
    }
    assert!(max_step <= 6);
}

#[test]
fn zero_chunk_and_erosion_tile_seams() {
    for preset in [Preset::Normal, Preset::Extreme] {
        let gen = TerrainGenerator::preset(preset, 1337);
        // Span across multiple 128-block erosion tile borders (e.g. x=0, 128, 256, 384).
        let region = gen.generate_region_parallel(-2, -2, 20, 20, 4);
        assert_eq!(region.len(), 400);

        // Verify the raw blended erosion field itself is continuous across tile borders (x=0, 128, 256).
        for &bx in &[0, 128, 256] {
            for wz in -16..280 {
                let d0 = gen.erosion().sample_delta(gen.landform(), (bx - 1) as f64, wz as f64);
                let d1 = gen.erosion().sample_delta(gen.landform(), bx as f64, wz as f64);
                let dm = gen.erosion().sample_delta(gen.landform(), (bx - 2) as f64, wz as f64);
                // Compare jump across tile border vs adjacent interior slope (no seam jump!).
                let border_diff = (d1 - d0).abs();
                let interior_diff = (d0 - dm).abs();
                assert!(
                    border_diff <= interior_diff + 1.5,
                    "erosion tile seam ({preset:?}) at x={bx}, z={wz}: {dm:.3} -> {d0:.3} -> {d1:.3}"
                );
            }
        }

        for dz in 0..19 {
            for dx in 0..19 {
                let c00 = &region[dz * 20 + dx];
                let c10 = &region[dz * 20 + (dx + 1)];

                for lz in 0..CHUNK_SIZE {
                    let h0 = c00.height(CHUNK_SIZE - 1, lz);
                    let h1 = c10.height(0, lz);
                    assert!(
                        (h0 - h1).abs() <= 14,
                        "height seam E-W ({preset:?}) at ({},{}) lz={lz}: {h0} vs {h1}",
                        c00.pos.cx,
                        c00.pos.cz
                    );
                }
            }
        }
    }
}

#[test]
fn determinism_any_thread_count_both_presets() {
    for preset in [Preset::Normal, Preset::Extreme] {
        let a = TerrainGenerator::preset(preset, 424242);
        let b = TerrainGenerator::preset(preset, 424242);
        let r1 = a.generate_region_parallel(-4, -4, 12, 12, 1);
        let r4 = b.generate_region_parallel(-4, -4, 12, 12, 4);
        assert_eq!(r1, r4, "thread count changed output for preset {preset:?}");
    }
}

#[test]
fn extreme_preset_reaches_high_jagged_peaks_and_erodes() {
    let gen = TerrainGenerator::preset(Preset::Extreme, 1337);
    gen.prefetch_region(-2048, -2048, 2048, 2048, 4);
    let mut max_h = i32::MIN;
    let mut saw_carve = false;
    let mut saw_deposit = false;
    let mut z = -2048;
    while z <= 2048 {
        let mut x = -2048;
        while x <= 2048 {
            let s = gen.sample(x, z);
            assert!((WORLD_MIN_Y..=WORLD_MAX_Y).contains(&s.height));
            if s.height > max_h {
                max_h = s.height;
            }
            if s.erosion < -0.5 {
                saw_carve = true;
            }
            if s.erosion > 0.5 {
                saw_deposit = true;
            }
            x += 16;
        }
        z += 16;
    }
    assert!(max_h >= 265, "expected extreme peaks near y=300, got {max_h}");
    assert!(saw_carve, "expected hydraulic/thermal erosion carving");
    assert!(saw_deposit, "expected sediment deposition");
}

#[test]
fn safe_spawn_is_dry_flat_and_playable() {
    for preset in [Preset::Normal, Preset::Extreme] {
        for &seed in &[1337_u64, 424242] {
            let gen = TerrainGenerator::preset(preset, seed);
            let (sx, sz) = gen.find_safe_spawn();
            let s = gen.sample(sx, sz);
            assert!(
                s.height >= SEA_LEVEL + 2 && s.height <= SEA_LEVEL + 34,
                "unsafe spawn height for {preset:?} seed {seed}: y={}",
                s.height
            );
            assert!(
                s.terrain_type == TerrainType::Plains || s.terrain_type == TerrainType::Valley,
                "unexpected spawn terrain {:?} for {preset:?} seed {seed}",
                s.terrain_type
            );
        }
    }
}
