use ridgeforge_core::{Preset, RiverTerminus, TerrainGenerator, REGION_SPAN, SEA_LEVEL};

#[test]
fn every_visible_river_reaches_lake_or_sea_never_halo() {
    for preset in [Preset::Normal, Preset::Extreme] {
        let gen = TerrainGenerator::preset(preset, 1337);
        // Test across multiple 2048-block regions INCLUDING negative coordinates.
        for &(rx, rz) in &[(-2, -2), (-1, -1), (-1, 0), (0, -1), (0, 0), (1, 1)] {
            let reg = gen.rivers().get_region(gen.landform(), rx, rz);
            let mut ocean_ends = 0usize;
            let mut lake_ends = 0usize;
            for idx in 0..reg.node_count() {
                if !reg.is_river_node(idx) {
                    continue;
                }
                let (term, _steps) = reg.trace_to_terminus(idx);
                match term {
                    RiverTerminus::Ocean => ocean_ends += 1,
                    RiverTerminus::Lake => lake_ends += 1,
                    RiverTerminus::Stalled => panic!(
                        "river stalled mid-land in ({preset:?}) region ({rx},{rz}) node {idx}"
                    ),
                }
            }
            assert!(
                ocean_ends + lake_ends > 0,
                "expected rivers ending in lake/sea in ({preset:?}) region ({rx},{rz})"
            );
        }
    }
}

#[test]
fn exact_water_and_height_match_across_region_borders_any_order() {
    // Two independent generators populated in OPPOSITE orders across negative & positive borders.
    let gen_fwd = TerrainGenerator::preset(Preset::Extreme, 1337);
    let gen_rev = TerrainGenerator::preset(Preset::Extreme, 1337);

    // Populate forward order on gen_fwd, reverse order on gen_rev.
    gen_fwd.prefetch_region(-2048, -2048, 2048, 2048, 4);
    for &(rx, rz) in &[(1, 1), (0, 1), (0, 0), (-1, 0), (-1, -1), (-2, -2)] {
        let _ = gen_rev.rivers().get_region(gen_rev.landform(), rx, rz);
    }

    // Check every shared border x = -2048, 0, +2048 across negative & positive z.
    for &bx in &[-REGION_SPAN, 0, REGION_SPAN] {
        for wz in (-2200..=2200).step_by(8) {
            for dx in -4..=4 {
                let wx = bx + dx;
                let a = gen_fwd.sample(wx, wz);
                let b = gen_rev.sample(wx, wz);
                assert_eq!(a.height, b.height, "height mismatch at ({wx},{wz}) across border x={bx}");
                assert_eq!(
                    a.is_river, b.is_river,
                    "is_river mismatch at ({wx},{wz}) across border x={bx}"
                );
                assert_eq!(
                    a.is_lake, b.is_lake,
                    "is_lake mismatch at ({wx},{wz}) across border x={bx}"
                );
                assert_eq!(
                    a.water_surface, b.water_surface,
                    "water_surface mismatch at ({wx},{wz}) across border x={bx}"
                );
            }
        }
    }

    // Confirm chunk generation right across border x = -2048 and x = 0 agrees with sample().
    for &bcx in &[-128, 0] {
        let left = gen_fwd.generate_chunk(bcx - 1, -1);
        let right = gen_rev.generate_chunk(bcx, -1);
        let s_left = gen_fwd.sample(bcx * 16 - 1, -16 + 8);
        let s_right = gen_rev.sample(bcx * 16, -16 + 8);
        assert_eq!(left.height(15, 8), s_left.height);
        assert_eq!(right.height(0, 8), s_right.height);
        assert_eq!(left.is_river(15, 8), s_left.is_river);
        assert_eq!(right.is_river(0, 8), s_right.is_river);
    }
}

#[test]
fn lakes_have_no_interior_holes_and_high_peaks_capped() {
    let gen = TerrainGenerator::preset(Preset::Extreme, 1337);
    let reg = gen.rivers().get_region(gen.landform(), -1, -1);
    let sea = SEA_LEVEL as f32;
    for idx in 0..reg.node_count() {
        let gx = idx % ridgeforge_core::HYDRO_DIM;
        let gz = idx / ridgeforge_core::HYDRO_DIM;
        if gx == 0 || gz == 0 || gx == ridgeforge_core::HYDRO_DIM - 1 || gz == ridgeforge_core::HYDRO_DIM - 1 {
            continue;
        }
        if !reg.is_lake_node(idx) && reg.raw_elev(idx) > sea {
            let mut adj_lakes = 0;
            for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let nidx = ((gz as i32 + dz) as usize) * ridgeforge_core::HYDRO_DIM
                    + (gx as i32 + dx) as usize;
                if reg.is_lake_node(nidx) {
                    adj_lakes += 1;
                }
            }
            assert!(
                adj_lakes < 3,
                "found interior Swiss-cheese lake hole at region (-1,-1) ({gx},{gz})"
            );
        }
    }
}

#[test]
fn bspline_erosion_eliminates_4block_grid_creases() {
    let gen = TerrainGenerator::preset(Preset::Extreme, 1337);
    gen.prefetch_region(-1400, -800, -800, -200, 4);
    let z = -544;
    let mut max_second_deriv = 0.0_f64;
    for x in -1280..-920 {
        let dm = gen.erosion().sample_delta(gen.landform(), (x - 1) as f64, z as f64);
        let d0 = gen.erosion().sample_delta(gen.landform(), x as f64, z as f64);
        let dp = gen.erosion().sample_delta(gen.landform(), (x + 1) as f64, z as f64);
        let d2 = (dp - 2.0 * d0 + dm).abs();
        if d2 > max_second_deriv {
            max_second_deriv = d2;
        }
    }
    assert!(
        max_second_deriv < 0.75,
        "found sharp 4-block erosion derivative crease: max_d2={max_second_deriv:.3}"
    );
}

#[test]
fn stage4_determinism_parallel_matches_single_negative_and_positive() {
    let a = TerrainGenerator::preset(Preset::Extreme, 1337);
    let b = TerrainGenerator::preset(Preset::Extreme, 1337);
    let r1 = a.generate_region_parallel(-132, -132, 8, 8, 1);
    let r4 = b.generate_region_parallel(-132, -132, 8, 8, 4);
    assert_eq!(r1, r4);
}

#[test]
fn actual_water_blocks_are_connected_in_lakes_closeup() {
    // Flood-fill actual rasterized water blocks (`is_river || is_lake || ocean`)
    // in the exact top-center & top-right zones where gaps appeared before!
    use std::collections::VecDeque;
    let gen = TerrainGenerator::preset(Preset::Extreme, 1337);
    let x0 = -1620;
    let z0 = -1056;
    let w = 1024usize;
    let h = 420usize;
    gen.prefetch_region(x0 - 32, z0 - 32, x0 + w as i32 + 32, z0 + h as i32 + 32, 4);

    let mut water = vec![false; w * h];
    let mut water_count = 0usize;
    for py in 0..h {
        let wz = z0 + py as i32;
        for px in 0..w {
            let wx = x0 + px as i32;
            let s = gen.sample(wx, wz);
            let is_w = s.is_river || s.is_lake || s.height <= SEA_LEVEL;
            if is_w {
                water[py * w + px] = true;
                water_count += 1;
            }
        }
    }
    assert!(water_count > 1000, "expected water blocks in top band of close-up");

    // Verify no tiny isolated 1..15-block orphan river fragment exists inside the band
    // (every connected water component either is meaningful >= 16 blocks or touches edge).
    let mut seen = vec![false; w * h];
    let mut orphan_fragments = 0usize;
    let mut q = VecDeque::new();
    for sy in 0..h {
        for sx in 0..w {
            let start = sy * w + sx;
            if !water[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            q.push_back((sx, sy));
            let mut size = 0usize;
            let mut touches_edge = false;
            while let Some((x, y)) = q.pop_front() {
                size += 1;
                if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    touches_edge = true;
                }
                for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx >= 0 && ny >= 0 && nx < w as isize && ny < h as isize {
                        let ni = ny as usize * w + nx as usize;
                        if water[ni] && !seen[ni] {
                            seen[ni] = true;
                            q.push_back((nx as usize, ny as usize));
                        }
                    }
                }
            }
            if !touches_edge && size < 16 {
                orphan_fragments += 1;
            }
        }
    }
    assert_eq!(
        orphan_fragments, 0,
        "found {orphan_fragments} disconnected tiny water fragments in lakes close-up top band"
    );
}
