//! Diagnose the exact 4 tiny disconnected water slivers in the lakes close-up top band.

use ridgeforge_core::{Preset, TerrainGenerator, SEA_LEVEL};
use std::collections::VecDeque;

fn main() {
    let gen = TerrainGenerator::preset(Preset::Extreme, 1337);
    let x0 = -1620;
    let z0 = -1056;
    let w = 1024usize;
    let h = 420usize;
    gen.prefetch_region(x0 - 32, z0 - 32, x0 + w as i32 + 32, z0 + h as i32 + 32, 4);

    let mut water = vec![false; w * h];
    for py in 0..h {
        let wz = z0 + py as i32;
        for px in 0..w {
            let wx = x0 + px as i32;
            let s = gen.sample(wx, wz);
            if s.is_river || s.is_lake || s.height <= SEA_LEVEL {
                water[py * w + px] = true;
            }
        }
    }

    let mut seen = vec![false; w * h];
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
                for (dx, dy) in [
                    (-1isize, 0),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                    (1, 1),
                ] {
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
                let wx = x0 + sx as i32;
                let wz = z0 + sy as i32;
                let s = gen.sample(wx, wz);
                println!(
                    "orphan: wx={wx}, wz={wz} (px={sx}, py={sy}) size={size} | h={} river={} lake={} ws={:?} flow={:.1}",
                    s.height, s.is_river, s.is_lake, s.water_surface, s.river_flow
                );
            }
        }
    }
}
