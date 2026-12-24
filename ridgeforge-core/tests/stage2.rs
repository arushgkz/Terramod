use ridgeforge_core::{
    Config, TerrainGenerator, TerrainType, CHUNK_SIZE, SEA_LEVEL, WORLD_MAX_Y, WORLD_MIN_Y,
};

#[test]
fn stage2_determinism_same_seed_same_chunks() {
    let a = TerrainGenerator::from_seed(1337);
    let b = TerrainGenerator::from_seed(1337);

    for cz in -3..=3 {
        for cx in -3..=3 {
            assert_eq!(a.generate_chunk(cx, cz), b.generate_chunk(cx, cz));
        }
    }
}

#[test]
fn stage2_parallel_matches_single_threaded() {
    let gen = TerrainGenerator::from_seed(987654321);
    let single = gen.generate_region_parallel(-4, -4, 8, 8, 1);
    let multi = gen.generate_region_parallel(-4, -4, 8, 8, 4);
    assert_eq!(single, multi);
}

#[test]
fn stage2_no_chunk_seams() {
    let gen = TerrainGenerator::from_seed(424242);
    for cz in -4..4 {
        for cx in -4..4 {
            let c00 = gen.generate_chunk(cx, cz);
            let c10 = gen.generate_chunk(cx + 1, cz);
            let c01 = gen.generate_chunk(cx, cz + 1);

            for lz in 0..CHUNK_SIZE {
                let h_left = c00.height(CHUNK_SIZE - 1, lz);
                let h_right = c10.height(0, lz);
                let r_left = c00.ridge(CHUNK_SIZE - 1, lz);
                let r_right = c10.ridge(0, lz);
                assert!(
                    (h_left - h_right).abs() <= 14,
                    "east-west height seam at chunk ({cx},{cz}) lz={lz}: {h_left} vs {h_right}"
                );
                assert!(
                    (r_left - r_right).abs() < 0.08,
                    "east-west ridge seam at chunk ({cx},{cz}) lz={lz}: {r_left} vs {r_right}"
                );
            }

            for lx in 0..CHUNK_SIZE {
                let h_north = c00.height(lx, CHUNK_SIZE - 1);
                let h_south = c01.height(lx, 0);
                assert!(
                    (h_north - h_south).abs() <= 14,
                    "north-south height seam at chunk ({cx},{cz}) lx={lx}: {h_north} vs {h_south}"
                );
            }
        }
    }
}

#[test]
fn stage2_variable_beaches_include_no_sand_coasts() {
    let gen = TerrainGenerator::new(Config::with_seed(1337).with_erosion(false));
    let mut sandy = 0usize;
    let mut rocky = 0usize;
    let step = 16;
    let mut z = -4096;
    while z <= 4096 {
        let mut x = -4096;
        while x <= 4096 {
            match gen.sample(x, z).terrain_type {
                TerrainType::SandyCoast => sandy += 1,
                TerrainType::RockyCoast => rocky += 1,
                _ => {}
            }
            x += step;
        }
        z += step;
    }
    assert!(sandy > 0, "expected some sandy coastlines");
    assert!(rocky > 0, "expected some rocky/no-sand coastlines");
}

#[test]
fn stage2_ocean_ratio_calibrated_across_seeds() {
    let seeds = [1_u64, 42, 1337, 2026, 424242, 99999, 314159, 987654321];
    let mut sum_ocean = 0.0_f64;
    for &seed in &seeds {
        let gen = TerrainGenerator::new(Config::with_seed(seed).with_erosion(false)); // default 0.34
        let mut ocean = 0usize;
        let mut total = 0usize;
        let mut z = -8192;
        while z <= 8192 {
            let mut x = -8192;
            while x <= 8192 {
                if gen.continent().sample(x, z).land_class.is_ocean() {
                    ocean += 1;
                }
                total += 1;
                x += 256;
            }
            z += 256;
        }
        sum_ocean += ocean as f64 / total as f64;
    }
    let mean_ocean = sum_ocean / seeds.len() as f64;
    assert!(
        (0.28..=0.40).contains(&mean_ocean),
        "calibrated ocean_ratio=0.34 averaged {mean_ocean:.3} across {} seeds",
        seeds.len()
    );
}

#[test]
fn stage2_generates_all_landforms_and_tall_ranges() {
    let gen = TerrainGenerator::new(Config::with_seed(1337).with_erosion(false));
    let mut saw_mtn = false;
    let mut saw_plat = false;
    let mut saw_valley = false;
    let mut saw_hills = false;
    let mut saw_plains = false;
    let mut max_h = i32::MIN;

    let mut z = -4096;
    while z <= 4096 {
        let mut x = -4096;
        while x <= 4096 {
            let s = gen.sample(x, z);
            assert!((WORLD_MIN_Y..=WORLD_MAX_Y).contains(&s.height));
            if s.height > max_h {
                max_h = s.height;
            }
            match s.terrain_type {
                TerrainType::MountainRange => saw_mtn = true,
                TerrainType::Plateau => saw_plat = true,
                TerrainType::Valley => saw_valley = true,
                TerrainType::Hills => saw_hills = true,
                TerrainType::Plains => saw_plains = true,
                _ => {}
            }
            x += 32;
        }
        z += 32;
    }

    assert!(saw_mtn, "missing mountain ranges");
    assert!(saw_plat, "missing plateaus");
    assert!(saw_valley, "missing valleys");
    assert!(saw_hills, "missing hills");
    assert!(saw_plains, "missing plains");
    assert!(max_h >= SEA_LEVEL + 90, "expected dramatic mountains, max_h={max_h}");
}
