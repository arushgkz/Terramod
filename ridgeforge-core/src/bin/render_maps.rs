//! Render Stage 6: one 4096×4096 biome map per preset (Normal, Realistic, Fantasy,
//! Islands, Extreme) plus a 1024×1024 close-up of smooth curved rivers and lakes.

use ridgeforge_core::{png, Preset, TerrainGenerator};
use std::collections::HashMap;
use std::path::Path;

const MAP_PX: usize = 1024;

fn render_map(
    label: &str,
    gen: &TerrainGenerator,
    center_x: i32,
    center_z: i32,
    blocks_per_px: i32,
    out_path: &Path,
) -> (i32, i32) {
    let half_span = (MAP_PX as i32 * blocks_per_px) / 2;
    let min_x = center_x - half_span;
    let min_z = center_z - half_span;
    let max_x = center_x + half_span;
    let max_z = center_z + half_span;

    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    gen.prefetch_region(min_x, min_z, max_x, max_z, threads);

    let mut heights = vec![0.0_f64; MAP_PX * MAP_PX];
    let mut colors = vec![[0u8; 3]; MAP_PX * MAP_PX];
    let mut is_water = vec![false; MAP_PX * MAP_PX];
    let mut ocean_px = 0usize;
    let mut min_h = i32::MAX;
    let mut max_h = i32::MIN;
    let mut best_flow = 0.0_f32;
    let mut best_river = (center_x, center_z);
    let mut biomes: HashMap<&'static str, usize> = HashMap::new();

    for py in 0..MAP_PX {
        let wz = min_z + (py as i32) * blocks_per_px;
        for px in 0..MAP_PX {
            let wx = min_x + (px as i32) * blocks_per_px;
            let s = gen.sample(wx, wz);
            let cs = gen.climate().classify(&s);
            let idx = py * MAP_PX + px;
            heights[idx] = s.height_f;
            colors[idx] = cs.color;
            is_water[idx] = s.is_river || s.is_lake || s.height <= gen.config().sea_level;
            if s.land_class.is_ocean() {
                ocean_px += 1;
            }
            if s.height < min_h {
                min_h = s.height;
            }
            if s.height > max_h {
                max_h = s.height;
            }
            if s.is_river && s.river_flow > best_flow && !s.land_class.is_ocean() {
                best_flow = s.river_flow;
                best_river = (wx, wz);
            }
            *biomes.entry(cs.biome_id).or_insert(0) += 1;
        }
    }

    let mut rgba = vec![0u8; MAP_PX * MAP_PX * 4];
    let sample_dist = (blocks_per_px as f64) * 2.0;

    for py in 0..MAP_PX {
        for px in 0..MAP_PX {
            let idx = py * MAP_PX + px;
            let x_prev = px.saturating_sub(1);
            let x_next = (px + 1).min(MAP_PX - 1);
            let y_prev = py.saturating_sub(1);
            let y_next = (py + 1).min(MAP_PX - 1);
            let dx = (heights[py * MAP_PX + x_next] - heights[py * MAP_PX + x_prev]) / sample_dist;
            let dz = (heights[y_next * MAP_PX + px] - heights[y_prev * MAP_PX + px]) / sample_dist;
            let nx = -dx * 2.1;
            let nz = -dz * 2.1;
            let ny = 1.0;
            let n_len = (nx * nx + ny * ny + nz * nz).sqrt();
            let dot = ((nx * -0.58 + ny * 0.62 + nz * -0.53) / n_len).clamp(0.0, 1.0);
            let shade = if is_water[idx] {
                0.94 + 0.08 * dot
            } else {
                0.58 + 0.52 * dot
            };
            let c = colors[idx];
            let o = idx * 4;
            rgba[o] = (c[0] as f64 * shade).round().clamp(0.0, 255.0) as u8;
            rgba[o + 1] = (c[1] as f64 * shade).round().clamp(0.0, 255.0) as u8;
            rgba[o + 2] = (c[2] as f64 * shade).round().clamp(0.0, 255.0) as u8;
            rgba[o + 3] = 255;
        }
    }

    png::write_rgba_png(out_path, MAP_PX as u32, MAP_PX as u32, &rgba)
        .expect("failed to write PNG");
    let total = (MAP_PX * MAP_PX) as f64;
    println!(
        "{:<24} -> {} | ocean: {:4.1}% | y: [{}, {}] | biomes: {}",
        label,
        out_path.display(),
        100.0 * ocean_px as f64 / total,
        min_h,
        max_h,
        biomes.len()
    );
    best_river
}

fn main() {
    let out_dir = Path::new("maps");
    let mut river_spot = (0, 0);

    for preset in Preset::ALL {
        let gen = TerrainGenerator::preset(preset, 1337);
        let path = out_dir.join(format!("stage6_preset_{}.png", preset.as_str()));
        let spot = render_map(
            &format!("Preset: {}", preset.as_str()),
            &gen,
            0,
            0,
            4,
            &path,
        );
        if preset == Preset::Normal {
            river_spot = spot;
        }
    }

    // 1024×1024 river & lake close-up (1 block/px) showing smooth curves & stub-free lakes.
    let normal = TerrainGenerator::preset(Preset::Normal, 1337);
    render_map(
        "River Close-Up (Normal)",
        &normal,
        river_spot.0,
        river_spot.1,
        1,
        &out_dir.join("stage6_river_closeup.png"),
    );
}
