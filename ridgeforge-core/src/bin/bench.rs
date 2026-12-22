//! Single-threaded vs multithreaded benchmark for Stage 3 (Normal & Extreme presets with erosion).

use ridgeforge_core::{Preset, TerrainGenerator, CHUNK_AREA};
use std::time::Instant;

fn bench_preset(preset: Preset, threads: usize, width: usize, depth: usize) -> f64 {
    let gen = TerrainGenerator::preset(preset, 1337);
    let total_chunks = width * depth;
    let total_cols = total_chunks * CHUNK_AREA;
    let start = Instant::now();
    let chunks = gen.generate_region_parallel(
        -((width / 2) as i32),
        -((depth / 2) as i32),
        width,
        depth,
        threads,
    );
    let elapsed = start.elapsed().as_secs_f64();
    std::hint::black_box(chunks.len());
    let chunks_per_sec = total_chunks as f64 / elapsed;
    let cols_per_sec = total_cols as f64 / elapsed;
    let ms_per_chunk = (elapsed * 1000.0) / total_chunks as f64;
    println!(
        "{:<7} threads={:<2} | {:>5} chunks ({:>7} cols) | {:>7.2} ms | {:>8.0} chunks/s | {:>5.2} M cols/s | {:>6.4} ms/chunk",
        preset.as_str(),
        threads,
        total_chunks,
        total_cols,
        elapsed * 1000.0,
        chunks_per_sec,
        cols_per_sec / 1_000_000.0,
        ms_per_chunk
    );
    elapsed
}

fn main() {
    let width = 64;
    let depth = 64; // 4,096 chunks = 1,048,576 columns
    let available = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut thread_counts = vec![1usize, 2usize, 4usize, available];
    thread_counts.sort_unstable();
    thread_counts.dedup();

    println!(
        "RidgeForge Stage 3 benchmark (region {}x{} chunks, host threads={})",
        width, depth, available
    );
    for preset in [Preset::Normal, Preset::Extreme] {
        let mut t1 = 0.0_f64;
        let mut best_t = f64::MAX;
        for &threads in &thread_counts {
            if threads <= available {
                let t = bench_preset(preset, threads, width, depth);
                if threads == 1 {
                    t1 = t;
                }
                if t < best_t {
                    best_t = t;
                }
            }
        }
        println!("  {} best speedup vs 1 thread: {:.2}x", preset.as_str(), t1 / best_t);
    }
}
