//! Render Stage 5: river-gap-fixed close-up, climate-based biome maps (Normal & Extreme),
//! plus temperature and moisture heatmaps.

use ridgeforge_core::{png, Preset, TerrainGenerator};
use std::collections::HashMap;
use std::path::Path;

const MAP_PX: usize = 1024;

#[inline]
fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f64 + (b[0] as f64 - a[0] as f64) * t).round() as u8,
        (a[1] as f64 + (b[1] as f64 - a[1] as f64) * t).round() as u8,
        (a[2] as f64 + (b[2] as f64 - a[2] as f64) * t).round() as u8,
    ]
}

enum MapMode {
    Biomes,
    Temperature,
    Moisture,
}

fn render_map(
    label: &str,
    gen: &TerrainGenerator,
    center_x: i32,
    center_z: i32,
    blocks_per_px: i32,
    mode: MapMode,
    out_path: &Path,
) {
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
    let mut biome_counts: HashMap<&'static str, usize> = HashMap::new();

    for py in 0..MAP_PX {
        let wz = min_z + (py as i32) * blocks_per_px;
        for px in 0..MAP_PX {
            let wx = min_x + (px as i32) * blocks_per_px;
            let s = gen.sample(wx, wz);
            let cs = gen.climate().classify(&s);
            let idx = py * MAP_PX + px;
            heights[idx] = s.height_f;
            is_water[idx] = s.is_river || s.is_lake || s.height <= gen.config().sea_level;
            *biome_counts.entry(cs.biome_id).or_insert(0) += 1;
            colors[idx] = match mode {
                MapMode::Biomes => cs.color,
                MapMode::Temperature => {
                    let t = (cs.temperature as f64 * 0.5 + 0.5).clamp(0.0, 1.0);
                    if t < 0.35 {
                        lerp_rgb([64, 128, 224], [190, 224, 240], t / 0.35)
                    } else if t < 0.65 {
                        lerp_rgb([120, 196, 118], [234, 214, 112], (t - 0.35) / 0.30)
                    } else {
                        lerp_rgb([234, 214, 112], [218, 76, 54], (t - 0.65) / 0.35)
                    }
                }
                MapMode::Moisture => {
                    let m = (cs.moisture as f64 * 0.5 + 0.5).clamp(0.0, 1.0);
                    if m < 0.4 {
                        lerp_rgb([204, 152, 82], [178, 194, 112], m / 0.4)
                    } else {
                        lerp_rgb([178, 194, 112], [28, 116, 146], (m - 0.4) / 0.6)
                    }
                }
            };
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

            let shade = match mode {
                MapMode::Biomes => {
                    if is_water[idx] {
                        0.94 + 0.08 * dot
                    } else {
                        0.58 + 0.52 * dot
                    }
                }
                _ => 0.86 + 0.18 * dot,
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
    println!(
        "{:<30} -> {} | unique biomes: {}",
        label,
        out_path.display(),
        biome_counts.len()
    );
}

fn main() {
    let out_dir = Path::new("maps");

    let normal = TerrainGenerator::preset(Preset::Normal, 1337);
    let extreme = TerrainGenerator::preset(Preset::Extreme, 1337);

    // 1) Same lakes close-up proving the top-center & top-right river gaps are gone.
    render_map(
        "Stage5 Lakes Gaps FIXED",
        &extreme,
        -1108,
        -544,
        1,
        MapMode::Biomes,
        &out_dir.join("stage5_lakes_gaps_fixed_closeup.png"),
    );

    // 2) Full 4096×4096 climate-based biome maps (Normal & Extreme).
    render_map(
        "Stage5 Biomes (Normal)",
        &normal,
        0,
        0,
        4,
        MapMode::Biomes,
        &out_dir.join("stage5_biomes_normal_seed_1337.png"),
    );
    render_map(
        "Stage5 Biomes (Extreme)",
        &extreme,
        0,
        0,
        4,
        MapMode::Biomes,
        &out_dir.join("stage5_biomes_extreme_seed_1337.png"),
    );

    // 3) Temperature & moisture heatmaps (4096×4096).
    render_map(
        "Stage5 Temperature",
        &normal,
        0,
        0,
        4,
        MapMode::Temperature,
        &out_dir.join("stage5_climate_temp_seed_1337.png"),
    );
    render_map(
        "Stage5 Moisture",
        &normal,
        0,
        0,
        4,
        MapMode::Moisture,
        &out_dir.join("stage5_climate_moisture_seed_1337.png"),
    );
}
