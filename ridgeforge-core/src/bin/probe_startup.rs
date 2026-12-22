//! Measure cold first-chunk delay and approximate in-memory footprint
//! of RidgeForge's river region + 4 erosion tiles + first chunk.

use ridgeforge_core::{
    erosion::GRID_DIM, Preset, TerrainGenerator, CHUNK_AREA, HYDRO_DIM,
};
use std::time::Instant;

fn main() {
    for preset in [Preset::Normal, Preset::Extreme] {
        let t0 = Instant::now();
        let gen = TerrainGenerator::preset(preset, 1337);
        let init_ms = t0.elapsed().as_secs_f64() * 1000.0;

        // First cold river region build (covers 2048x2048 core + 512 apron = 3072x3072)
        let tr = Instant::now();
        let reg = gen.rivers().get_region(gen.landform(), 0, 0);
        let river_ms = tr.elapsed().as_secs_f64() * 1000.0;

        // First 4 cold overlapping erosion tiles required for chunk (0, 0)
        let te = Instant::now();
        let _q = gen.erosion().chunk_tiles(gen.landform(), 0, 0);
        let erosion4_ms = te.elapsed().as_secs_f64() * 1000.0;

        // Warm first chunk generation
        let tc = Instant::now();
        let chunk = gen.generate_chunk(0, 0);
        let warm_chunk_ms = tc.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(&chunk);

        // Cold total for very first chunk in a brand-new world
        let gen2 = TerrainGenerator::preset(preset, 424242);
        let tall = Instant::now();
        let c2 = gen2.generate_chunk(0, 0);
        let cold_first_chunk_ms = tall.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(&c2);

        // Analytical memory footprint per cached unit
        let hydro_nodes = HYDRO_DIM * HYDRO_DIM;
        let river_region_bytes = hydro_nodes * (4 + 4 + 4 + 4 + 1 + 4 + 1) // arrays
            + reg.edges.len() * std::mem::size_of::<ridgeforge_core::RiverEdge>()
            + hydro_nodes * std::mem::size_of::<Vec<u32>>();
        let erosion_tile_bytes = GRID_DIM * GRID_DIM * 4;
        let chunk_bytes = CHUNK_AREA * (4 + 4 + 4 + 4 + 1 + 1 + 1 + 1 + 1 + 1 + 4 + 4 + 4 + 16);

        println!("=== Preset: {} ===", preset.as_str());
        println!("  Generator init:              {init_ms:7.2} ms");
        println!("  1 cold river region (3072²): {river_ms:7.2} ms (~{:.2} MB, {} edges)", river_region_bytes as f64 / 1_048_576.0, reg.edges.len());
        println!("  4 cold erosion tiles (256²): {erosion4_ms:7.2} ms (~{:.2} KB total)", (4 * erosion_tile_bytes) as f64 / 1024.0);
        println!("  Warm chunk(0,0):             {warm_chunk_ms:7.3} ms (~{:.1} KB)", chunk_bytes as f64 / 1024.0);
        println!("  COLD first chunk(0,0) total: {cold_first_chunk_ms:7.2} ms");
    }
}
