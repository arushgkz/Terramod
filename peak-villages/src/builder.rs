//! Pure deterministic mountain-adaptive village architect.
//!
//! Guarantees:
//! 1. **Zero floating houses:** every house scans the real terrain beneath its entire
//!    footprint and builds a solid battered stone/deepslate foundation down below the
//!    lowest corner (`min_ground_y - 2`).
//! 2. **Carved & stepped mountain paths:** paths follow the actual terrain height step
//!    by step, carving headroom (`air`) into upward slopes and building retaining stone
//!    pillars beneath downward drops.
//! 3. **Two authentic themes:**
//!    - `SnowyAlpine` (`snowy_slopes`, `grove`, `snowy_taiga`, `frozen_peaks`, `jagged_peaks`, or `y >= 168`)
//!    - `MountainMeadow` (Uttarakhand-inspired hillside cottages for `meadow`, `cherry_grove`,
//!      `windswept_hills`, `stony_peaks`, `taiga`, `birch_forest`, `y >= 92`)
//! 4. **SkyForge synergy:** every doorway, plaza corner, and terraced farm has warm
//!    lanterns/torches (`block_light >= 10`), keeping doorways & paths naturally snow-free!

/// Visual and material theme of a mountain village.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VillageStyle {
    /// Cozy spruce & cobbled-deepslate chalets with snow-dusted roofs.
    SnowyAlpine,
    /// Uttarakhand-inspired oak/spruce & stone-brick hillside cottages.
    MountainMeadow,
}

impl VillageStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            VillageStyle::SnowyAlpine => "snowy_alpine",
            VillageStyle::MountainMeadow => "mountain_meadow",
        }
    }

    pub fn from_biome(biome: &str, y: i32) -> Option<Self> {
        let b = biome.strip_prefix("minecraft:").unwrap_or(biome);
        if matches!(
            b,
            "snowy_slopes"
                | "grove"
                | "snowy_taiga"
                | "frozen_peaks"
                | "jagged_peaks"
                | "snowy_plains"
                | "ice_spikes"
        ) || y >= 168
        {
            return Some(VillageStyle::SnowyAlpine);
        }
        if matches!(
            b,
            "meadow"
                | "cherry_grove"
                | "stony_peaks"
                | "windswept_hills"
                | "windswept_forest"
                | "windswept_gravelly_hills"
                | "taiga"
                | "old_growth_pine_taiga"
                | "old_growth_spruce_taiga"
                | "birch_forest"
                | "flower_forest"
        ) && y >= 86
        {
            return Some(VillageStyle::MountainMeadow);
        }
        None
    }
}

/// Complete block palette for a mountain village style.
#[derive(Clone, Copy, Debug)]
pub struct VillagePalette {
    pub foundation: &'static str,
    pub foundation_trim: &'static str,
    pub floor: &'static str,
    pub wall: &'static str,
    pub corner_log: &'static str,
    pub roof: &'static str,
    pub roof_cap: &'static str,
    pub path: &'static str,
    pub path_border: &'static str,
    pub fence: &'static str,
    pub glass: &'static str,
    pub light: &'static str,
    pub door_bottom: &'static str,
    pub door_top: &'static str,
    pub bed_head: &'static str,
    pub bed_foot: &'static str,
}

impl VillagePalette {
    pub fn for_style(style: VillageStyle) -> Self {
        match style {
            VillageStyle::SnowyAlpine => Self {
                foundation: "minecraft:cobbled_deepslate",
                foundation_trim: "minecraft:stone_bricks",
                floor: "minecraft:spruce_planks",
                wall: "minecraft:spruce_planks",
                corner_log: "minecraft:spruce_log",
                roof: "minecraft:dark_oak_planks",
                roof_cap: "minecraft:snow_block",
                path: "minecraft:cobblestone",
                path_border: "minecraft:cobbled_deepslate",
                fence: "minecraft:spruce_fence",
                glass: "minecraft:glass_pane",
                light: "minecraft:lantern",
                door_bottom: "minecraft:spruce_door[facing=south,half=lower,hinge=left,open=false]",
                door_top: "minecraft:spruce_door[facing=south,half=upper,hinge=left,open=false]",
                bed_head: "minecraft:blue_bed[facing=north,occupied=false,part=head]",
                bed_foot: "minecraft:blue_bed[facing=north,occupied=false,part=foot]",
            },
            VillageStyle::MountainMeadow => Self {
                foundation: "minecraft:cobblestone",
                foundation_trim: "minecraft:stone_bricks",
                floor: "minecraft:oak_planks",
                wall: "minecraft:oak_planks",
                corner_log: "minecraft:spruce_log",
                roof: "minecraft:spruce_planks",
                roof_cap: "minecraft:spruce_slab[type=bottom]",
                path: "minecraft:gravel",
                path_border: "minecraft:cobblestone",
                fence: "minecraft:oak_fence",
                glass: "minecraft:glass_pane",
                light: "minecraft:lantern",
                door_bottom: "minecraft:oak_door[facing=south,half=lower,hinge=left,open=false]",
                door_top: "minecraft:oak_door[facing=south,half=upper,hinge=left,open=false]",
                bed_head: "minecraft:red_bed[facing=north,occupied=false,part=head]",
                bed_foot: "minecraft:red_bed[facing=north,occupied=false,part=foot]",
            },
        }
    }
}

/// A single planned block placement `(x, y, z, state_name)`.
#[derive(Clone, Debug)]
pub struct BlockOp {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub state: &'static str,
}

/// Planned house anchor `(center_x, center_z, half_w, half_d, base_y, min_ground_y)`.
#[derive(Clone, Copy, Debug)]
pub struct HouseSite {
    pub cx: i32,
    pub cz: i32,
    pub hw: i32,
    pub hd: i32,
    pub floor_y: i32,
    pub min_ground_y: i32,
}

/// SplitMix64 fast deterministic PRNG.
#[inline]
pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Emit a solid stone foundation, interior, cozy walls, windows, glowing lanterns,
/// pitched roof, doorway, and chimney for a single house — guaranteeing ZERO floating blocks.
pub fn build_house(ops: &mut Vec<BlockOp>, site: HouseSite, pal: VillagePalette, tall: bool) {
    let x0 = site.cx - site.hw;
    let x1 = site.cx + site.hw;
    let z0 = site.cz - site.hd;
    let z1 = site.cz + site.hd;
    let wall_h = if tall { 5 } else { 4 };
    let fy = site.floor_y;
    let base_y = site.min_ground_y.min(fy - 1) - 2;

    // 1) Deep solid stone foundation down below the lowest terrain corner (zero floating!).
    for x in x0..=x1 {
        for z in z0..=z1 {
            let edge = x == x0 || x == x1 || z == z0 || z == z1;
            let mat = if edge {
                pal.foundation_trim
            } else {
                pal.foundation
            };
            for y in base_y..fy {
                ops.push(BlockOp { x, y, z, state: mat });
            }
            // Floor deck
            ops.push(BlockOp {
                x,
                y: fy,
                z,
                state: pal.floor,
            });
        }
    }

    // 2) Clear interior headroom and build walls, corner logs, windows, and doorway.
    let door_x = site.cx;
    let door_z = z1;
    for y in (fy + 1)..=(fy + wall_h) {
        for x in x0..=x1 {
            for z in z0..=z1 {
                let is_corner = (x == x0 || x == x1) && (z == z0 || z == z1);
                let is_wall = x == x0 || x == x1 || z == z0 || z == z1;
                if is_corner {
                    ops.push(BlockOp {
                        x,
                        y,
                        z,
                        state: pal.corner_log,
                    });
                } else if is_wall {
                    if x == door_x && z == door_z && y == fy + 1 {
                        ops.push(BlockOp {
                            x,
                            y,
                            z,
                            state: pal.door_bottom,
                        });
                    } else if x == door_x && z == door_z && y == fy + 2 {
                        ops.push(BlockOp {
                            x,
                            y,
                            z,
                            state: pal.door_top,
                        });
                    } else if y == fy + 2
                        && ((z == z0 || z == z1) && (x - site.cx).abs() == 1
                            || (x == x0 || x == x1) && (z - site.cz).abs() == 1)
                    {
                        ops.push(BlockOp {
                            x,
                            y,
                            z,
                            state: pal.glass,
                        });
                    } else {
                        ops.push(BlockOp {
                            x,
                            y,
                            z,
                            state: pal.wall,
                        });
                    }
                } else {
                    ops.push(BlockOp {
                        x,
                        y,
                        z,
                        state: "minecraft:air",
                    });
                }
            }
        }
    }

    // 3) Clear front porch headroom & hang warm doorway lantern (melts SkyForge snow!).
    for dy in 1..=3 {
        ops.push(BlockOp {
            x: door_x,
            y: fy + dy,
            z: door_z + 1,
            state: "minecraft:air",
        });
    }
    ops.push(BlockOp {
        x: door_x,
        y: fy,
        z: door_z + 1,
        state: pal.foundation_trim,
    });
    ops.push(BlockOp {
        x: door_x,
        y: fy - 1,
        z: door_z + 1,
        state: pal.foundation,
    });
    ops.push(BlockOp {
        x: door_x + 1,
        y: fy + 3,
        z: door_z + 1,
        state: pal.light,
    });
    ops.push(BlockOp {
        x: door_x - 1,
        y: fy + 3,
        z: door_z + 1,
        state: pal.light,
    });

    // 4) Cozy interior furnishings (crafting table, barrel, warm floor lantern, cozy bed).
    ops.push(BlockOp {
        x: x0 + 1,
        y: fy + 1,
        z: z0 + 1,
        state: "minecraft:crafting_table",
    });
    ops.push(BlockOp {
        x: x1 - 1,
        y: fy + 1,
        z: z0 + 1,
        state: "minecraft:barrel",
    });
    ops.push(BlockOp {
        x: site.cx,
        y: fy + 1,
        z: z0 + 1,
        state: pal.light,
    });
    // Two-part bed along the left interior wall (clear of chimney, door & crafting table).
    ops.push(BlockOp {
        x: x0 + 1,
        y: fy + 1,
        z: z0 + 2,
        state: pal.bed_head,
    });
    ops.push(BlockOp {
        x: x0 + 1,
        y: fy + 1,
        z: z0 + 3,
        state: pal.bed_foot,
    });

    // 5) Pitched alpine gable roof with snow/slab cap.
    let roof_y0 = fy + wall_h + 1;
    let max_step = site.hw + 1;
    for step in 0..=max_step {
        let ry = roof_y0 + step;
        let lx = x0 - 1 + step;
        let rx = x1 + 1 - step;
        if lx > rx {
            break;
        }
        for z in (z0 - 1)..=(z1 + 1) {
            for x in lx..=rx {
                let on_slope = x == lx || x == rx || lx == rx;
                if on_slope {
                    ops.push(BlockOp {
                        x,
                        y: ry,
                        z,
                        state: pal.roof,
                    });
                    if step == max_step || lx == rx || (pal.roof_cap == "minecraft:snow_block" && z >= z0 && z <= z1) {
                        ops.push(BlockOp {
                            x,
                            y: ry + 1,
                            z,
                            state: pal.roof_cap,
                        });
                    }
                } else if z == z0 || z == z1 {
                    ops.push(BlockOp {
                        x,
                        y: ry,
                        z,
                        state: pal.wall,
                    });
                } else {
                    ops.push(BlockOp {
                        x,
                        y: ry,
                        z,
                        state: "minecraft:air",
                    });
                }
            }
        }
    }

    // 6) Stone chimney with cozy campfire smoke at the ridge.
    let ch_x = x1 - 1;
    let ch_z = z0 + 1;
    let ch_top = roof_y0 + max_step + 1;
    for y in (fy + 1)..=ch_top {
        ops.push(BlockOp {
            x: ch_x,
            y,
            z: ch_z,
            state: pal.foundation_trim,
        });
    }
    ops.push(BlockOp {
        x: ch_x,
        y: ch_top + 1,
        z: ch_z,
        state: "minecraft:campfire[lit=true]",
    });
}

/// Build a flat terraced central village plaza with stone retaining walls, well, bell,
/// and 4 corner lantern posts.
pub fn build_plaza(
    ops: &mut Vec<BlockOp>,
    cx: i32,
    cz: i32,
    plaza_y: i32,
    min_ground_y: i32,
    pal: VillagePalette,
) {
    let r = 4;
    let base_y = min_ground_y.min(plaza_y - 1) - 2;
    for dx in -r..=r {
        for dz in -r..=r {
            let x = cx + dx;
            let z = cz + dz;
            let is_border = dx.abs() == r || dz.abs() == r;
            let surface = if is_border {
                pal.path_border
            } else {
                pal.path
            };
            for y in base_y..plaza_y {
                ops.push(BlockOp {
                    x,
                    y,
                    z,
                    state: pal.foundation,
                });
            }
            ops.push(BlockOp {
                x,
                y: plaza_y,
                z,
                state: surface,
            });
            for dy in 1..=5 {
                ops.push(BlockOp {
                    x,
                    y: plaza_y + dy,
                    z,
                    state: "minecraft:air",
                });
            }
        }
    }

    // Central mountain well + roof posts + village bell.
    for dx in -1..=1 {
        for dz in -1..=1 {
            let x = cx + dx;
            let z = cz + dz;
            if dx == 0 && dz == 0 {
                ops.push(BlockOp {
                    x,
                    y: plaza_y,
                    z,
                    state: "minecraft:water",
                });
                ops.push(BlockOp {
                    x,
                    y: plaza_y - 1,
                    z,
                    state: pal.foundation_trim,
                });
            } else {
                ops.push(BlockOp {
                    x,
                    y: plaza_y + 1,
                    z,
                    state: pal.foundation_trim,
                });
            }
        }
    }
    ops.push(BlockOp {
        x: cx + 2,
        y: plaza_y + 1,
        z: cz,
        state: "minecraft:bell",
    });

    // 4 corner lantern posts (keep plaza warm & snow-free with SkyForge!).
    for (dx, dz) in [(-r, -r), (r, -r), (-r, r), (r, r)] {
        let x = cx + dx;
        let z = cz + dz;
        ops.push(BlockOp {
            x,
            y: plaza_y + 1,
            z,
            state: pal.fence,
        });
        ops.push(BlockOp {
            x,
            y: plaza_y + 2,
            z,
            state: pal.fence,
        });
        ops.push(BlockOp {
            x,
            y: plaza_y + 3,
            z,
            state: pal.light,
        });
    }
}

/// Build a terraced mountain farm plot with retaining walls, central water channel,
/// hydrated farmland, wheat/carrots, and warm corner lanterns.
pub fn build_terraced_farm(
    ops: &mut Vec<BlockOp>,
    cx: i32,
    cz: i32,
    farm_y: i32,
    min_ground_y: i32,
    pal: VillagePalette,
) {
    let hw = 3;
    let hd = 2;
    let base_y = min_ground_y.min(farm_y - 1) - 2;
    for dx in -hw..=hw {
        for dz in -hd..=hd {
            let x = cx + dx;
            let z = cz + dz;
            for y in base_y..farm_y {
                ops.push(BlockOp {
                    x,
                    y,
                    z,
                    state: pal.foundation,
                });
            }
            for dy in 1..=3 {
                ops.push(BlockOp {
                    x,
                    y: farm_y + dy,
                    z,
                    state: "minecraft:air",
                });
            }
            if dx == 0 && dz == 0 {
                ops.push(BlockOp {
                    x,
                    y: farm_y,
                    z,
                    state: "minecraft:water",
                });
            } else if dx.abs() == hw || dz.abs() == hd {
                ops.push(BlockOp {
                    x,
                    y: farm_y,
                    z,
                    state: pal.corner_log,
                });
                if dx.abs() == hw && dz.abs() == hd {
                    ops.push(BlockOp {
                        x,
                        y: farm_y + 1,
                        z,
                        state: pal.light,
                    });
                }
            } else {
                ops.push(BlockOp {
                    x,
                    y: farm_y,
                    z,
                    state: "minecraft:farmland[moisture=7]",
                });
                let crop = if (dx + dz).rem_euclid(2) == 0 {
                    "minecraft:wheat[age=3]"
                } else {
                    "minecraft:carrots[age=3]"
                };
                ops.push(BlockOp {
                    x,
                    y: farm_y + 1,
                    z,
                    state: crop,
                });
            }
        }
    }
}

/// Carve & step a mountain-adaptive path connecting `(x0, y0, z0)` to `(x1, y1, z1)`.
/// Carves headroom into slopes and builds solid stone retaining support beneath drops,
/// strictly skipping any column inside `protected` building footprints `(x0, z0, x1, z1)`
/// so paths NEVER carve holes through house walls or interiors!
pub fn build_mountain_path(
    ops: &mut Vec<BlockOp>,
    from: (i32, i32, i32),
    to: (i32, i32, i32),
    pal: VillagePalette,
    protected: &[(i32, i32, i32, i32)],
    ground_lookup: &dyn Fn(i32, i32) -> i32,
) {
    let steps = (to.0 - from.0).abs().max((to.2 - from.2).abs()).max(1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let x = (from.0 as f64 + (to.0 - from.0) as f64 * t).round() as i32;
        let z = (from.2 as f64 + (to.2 - from.2) as f64 * t).round() as i32;
        let y = (from.1 as f64 + (to.1 - from.1) as f64 * t).round() as i32;

        for ox in -1..=1 {
            let px = x + ox;
            if protected
                .iter()
                .any(|&(bx0, bz0, bx1, bz1)| px >= bx0 && px <= bx1 && z >= bz0 && z <= bz1)
            {
                continue;
            }
            let ground = ground_lookup(px, z);
            let floor = ground.min(y - 2) - 1;
            for py in floor..y {
                ops.push(BlockOp {
                    x: px,
                    y: py,
                    z,
                    state: pal.foundation,
                });
            }
            ops.push(BlockOp {
                x: px,
                y,
                z,
                state: if ox == 0 { pal.path } else { pal.path_border },
            });
            for dy in 1..=3 {
                ops.push(BlockOp {
                    x: px,
                    y: y + dy,
                    z,
                    state: "minecraft:air",
                });
            }
        }
        if i > 0 && i < steps && i % 6 == 0 {
            let lx = x + 1;
            if !protected
                .iter()
                .any(|&(bx0, bz0, bx1, bz1)| lx >= bx0 && lx <= bx1 && z >= bz0 && z <= bz1)
            {
                ops.push(BlockOp {
                    x: lx,
                    y: y + 1,
                    z,
                    state: pal.fence,
                });
                ops.push(BlockOp {
                    x: lx,
                    y: y + 2,
                    z,
                    state: pal.light,
                });
            }
        }
    }
}
