use ridgeforge_core::{
    Config, LandClass, TerrainGenerator, CHUNK_SIZE, SEA_LEVEL, WORLD_MAX_Y, WORLD_MIN_Y,
};

#[test]
fn determinism_same_seed_same_chunks() {
    let a = TerrainGenerator::from_seed(1337);
    let b = TerrainGenerator::from_seed(1337);

    for cz in -3..=3 {
        for cx in -3..=3 {
            let ca = a.generate_chunk(cx, cz);
            let cb = b.generate_chunk(cx, cz);
            assert_eq!(ca, cb, "mismatch at chunk ({cx}, {cz})");
        }
    }
}

#[test]
fn different_seeds_produce_different_worlds() {
    let a = TerrainGenerator::from_seed(1);
    let b = TerrainGenerator::from_seed(2);
    let ca = a.generate_chunk(0, 0);
    let cb = b.generate_chunk(0, 0);
    assert_ne!(ca.continentalness, cb.continentalness);
}

#[test]
fn no_chunk_seams_across_borders() {
    let gen = TerrainGenerator::from_seed(424242);
    for cz in -4..4 {
        for cx in -4..4 {
            let c00 = gen.generate_chunk(cx, cz);
            let c10 = gen.generate_chunk(cx + 1, cz);
            let c01 = gen.generate_chunk(cx, cz + 1);

            for lz in 0..CHUNK_SIZE {
                let h_left = c00.height(CHUNK_SIZE - 1, lz);
                let h_right = c10.height(0, lz);
                let c_left = c00.continentalness(CHUNK_SIZE - 1, lz);
                let c_right = c10.continentalness(0, lz);
                assert!(
                    (h_left - h_right).abs() <= 14,
                    "east-west height seam at chunk ({cx},{cz}) lz={lz}: {h_left} vs {h_right}"
                );
                assert!(
                    (c_left - c_right).abs() < 0.05,
                    "east-west continentalness seam at chunk ({cx},{cz}) lz={lz}: {c_left} vs {c_right}"
                );
            }

            for lx in 0..CHUNK_SIZE {
                let h_north = c00.height(lx, CHUNK_SIZE - 1);
                let h_south = c01.height(lx, 0);
                let c_north = c00.continentalness(lx, CHUNK_SIZE - 1);
                let c_south = c01.continentalness(lx, 0);
                assert!(
                    (h_north - h_south).abs() <= 14,
                    "north-south height seam at chunk ({cx},{cz}) lx={lx}: {h_north} vs {h_south}"
                );
                assert!(
                    (c_north - c_south).abs() < 0.05,
                    "north-south continentalness seam at chunk ({cx},{cz}) lx={lx}: {c_north} vs {c_south}"
                );
            }
        }
    }
}

#[test]
fn parallel_matches_single_threaded_bit_for_bit() {
    let gen = TerrainGenerator::from_seed(987654321);
    let single = gen.generate_region_parallel(-4, -4, 8, 8, 1);
    let multi = gen.generate_region_parallel(-4, -4, 8, 8, 4);
    assert_eq!(single, multi);
}

#[test]
fn sample_matches_chunk_heightmap() {
    let gen = TerrainGenerator::from_seed(1337);
    let chunk = gen.generate_chunk(-5, 7);
    for lz in 0..CHUNK_SIZE {
        for lx in 0..CHUNK_SIZE {
            let wx = -5 * CHUNK_SIZE as i32 + lx as i32;
            let wz = 7 * CHUNK_SIZE as i32 + lz as i32;
            let s = gen.sample(wx, wz);
            assert_eq!(s.height, chunk.height(lx, lz));
            assert_eq!(s.land_class, chunk.land_class(lx, lz));
            assert!((s.continentalness as f32 - chunk.continentalness(lx, lz)).abs() < f32::EPSILON);
        }
    }
}

#[test]
fn heights_in_bounds_and_balanced_land_ocean() {
    for &seed in &[1337_u64, 424242, 987654321] {
        let gen = TerrainGenerator::new(Config::with_seed(seed).with_erosion(false));
        let mut ocean = 0usize;
        let mut land = 0usize;
        let mut coast = 0usize;
        let step = 32;
        for z in -2048..=2048 {
            if z % step != 0 {
                continue;
            }
            for x in -2048..=2048 {
                if x % step != 0 {
                    continue;
                }
                let s = gen.sample(x, z);
                assert!((WORLD_MIN_Y..=WORLD_MAX_Y).contains(&s.height));
                if s.land_class.is_ocean() {
                    ocean += 1;
                } else {
                    land += 1;
                    assert!(
                        s.height >= SEA_LEVEL || s.is_river || s.is_lake,
                        "land height below sea level at ({x},{z}): y={}",
                        s.height
                    );
                }
                if s.land_class == LandClass::Coast {
                    coast += 1;
                }
            }
        }
        let total = (ocean + land) as f64;
        let land_ratio = land as f64 / total;
        assert!(
            (0.20..=0.80).contains(&land_ratio),
            "seed {seed} unbalanced land ratio: {land_ratio:.2}"
        );
        assert!(coast > 0, "seed {seed} produced no coastlines");
    }
}

fn measure_ocean_ratio(gen: &TerrainGenerator, half_span: i32, step: i32) -> f64 {
    let mut ocean = 0usize;
    let mut total = 0usize;
    let mut z = -half_span;
    while z <= half_span {
        let mut x = -half_span;
        while x <= half_span {
            if gen.continent().sample(x, z).land_class.is_ocean() {
                ocean += 1;
            }
            total += 1;
            x += step;
        }
        z += step;
    }
    ocean as f64 / total as f64
}

#[test]
fn ocean_ratio_config_controls_land_ocean_balance() {
    let low = TerrainGenerator::new(Config::with_seed(1337).with_ocean_ratio(0.30).with_erosion(false));
    let mid = TerrainGenerator::new(Config::with_seed(1337).with_erosion(false)); // default 0.55
    let high = TerrainGenerator::new(Config::with_seed(1337).with_ocean_ratio(0.75).with_erosion(false));

    let r_low = measure_ocean_ratio(&low, 8192, 128);
    let r_mid = measure_ocean_ratio(&mid, 8192, 128);
    let r_high = measure_ocean_ratio(&high, 8192, 128);

    assert!(
        r_low < r_mid && r_mid < r_high,
        "expected monotonic ocean ratios: low={r_low:.3}, mid={r_mid:.3}, high={r_high:.3}"
    );
    assert!(
        (0.45..=0.65).contains(&r_mid),
        "default ocean_ratio=0.55 produced {r_mid:.3} over 16k area"
    );
}
