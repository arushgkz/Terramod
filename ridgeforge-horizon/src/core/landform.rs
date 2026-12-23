//! Stage 2: Connected mountain ranges, plateaus, natural branching valleys, and hills.
//!
//! Fixes from Stage 2 profile diagnostics:
//! 1. Removed the hard `if base.land_class.is_ocean() { return base; }` cutoff
//!    that snapped shoreline columns vertically from sea level up to lifted hills.
//! 2. Replaced the discontinuous `if beach_width > 0.05` branch with a smooth
//!    C1 interpolation so `coast_start` never jumps across shorelines.
//! 3. Replaced the single constant-width valley stripe with a 2-tier hierarchical
//!    branching valley & canyon network with varying width and depth.

use super::continent::{
    Config, ContinentGenerator, LandClass, Preset, TerrainSample, TerrainType, WORLD_MAX_Y,
    WORLD_MIN_Y,
};
use super::noise::{smooth_max, smooth_min, smooth_terrace, smoothstep, DomainWarp2, Fbm2, Ridged2};
use super::rng::derive_seed;

/// Stage 2 landform generator layered cleanly over Stage 1 continents.
#[derive(Clone, Debug)]
pub struct LandformGenerator {
    continent: ContinentGenerator,
    /// Large-scale tectonic warp so mountain belts curve naturally like real ranges.
    range_warp: DomainWarp2,
    /// Primary belt noise: zero-crossings form continuous continental mountain chains.
    belt_noise: Fbm2,
    /// Fine ridged multifractal detail carved along mountain spines and foothills.
    ridge_detail: Ridged2,
    /// Secondary fine ridge crest detail for knife-edge summits (Extreme preset).
    crest_detail: Ridged2,
    /// Primary trunk valley warp & noise.
    trunk_warp: DomainWarp2,
    trunk_noise: Fbm2,
    /// Modulates trunk valley width and depth along its path so valleys never look striped.
    valley_width_noise: Fbm2,
    valley_depth_noise: Fbm2,
    /// Secondary tributary valley network branching obliquely into trunk valleys and hills.
    trib_warp: DomainWarp2,
    trib_noise: Fbm2,
    /// Plateau region mask and subtle top undulation.
    plateau_mask: Fbm2,
    plateau_detail: Fbm2,
    /// Rolling hills noise filling transitional lowlands and foothills.
    hills_mask: Fbm2,
    hills_detail: Fbm2,
    /// Broad safe-plains mask preserving gentle buildable areas even in Extreme mode.
    safe_plains_mask: Fbm2,
    /// Analytical high-frequency gully rills aligned down steep mountain slopes.
    gully_detail: Ridged2,
}

impl LandformGenerator {
    pub fn new(config: Config) -> Self {
        let seed = config.seed;
        let scale = config.continent_scale.max(200.0);
        let continent = ContinentGenerator::new(config);

        Self {
            continent,
            range_warp: DomainWarp2::new(
                derive_seed(seed, 0x2101),
                3,
                1.0 / (scale * 0.92),
                scale * 0.28,
            ),
            belt_noise: Fbm2::new(derive_seed(seed, 0x2102), 3, 1.0 / (scale * 1.12), 2.02, 0.46),
            ridge_detail: Ridged2::new(
                derive_seed(seed, 0x2103),
                5,
                1.0 / (scale * 0.22),
                2.08,
                0.50,
            ),
            crest_detail: Ridged2::new(
                derive_seed(seed, 0x2104),
                3,
                1.0 / (scale * 0.085),
                2.12,
                0.52,
            ),
            trunk_warp: DomainWarp2::new(
                derive_seed(seed, 0x2201),
                3,
                1.0 / (scale * 0.65),
                scale * 0.22,
            ),
            trunk_noise: Fbm2::new(derive_seed(seed, 0x2202), 2, 1.0 / (scale * 0.72), 2.0, 0.42),
            valley_width_noise: Fbm2::new(
                derive_seed(seed, 0x2203),
                2,
                1.0 / (scale * 0.42),
                2.05,
                0.50,
            ),
            valley_depth_noise: Fbm2::new(
                derive_seed(seed, 0x2204),
                2,
                1.0 / (scale * 0.50),
                2.05,
                0.48,
            ),
            trib_warp: DomainWarp2::new(
                derive_seed(seed, 0x2205),
                2,
                1.0 / (scale * 0.30),
                scale * 0.09,
            ),
            trib_noise: Fbm2::new(derive_seed(seed, 0x2206), 2, 1.0 / (scale * 0.26), 2.04, 0.46),
            plateau_mask: Fbm2::new(derive_seed(seed, 0x2301), 3, 1.0 / (scale * 0.56), 2.03, 0.48),
            plateau_detail: Fbm2::new(derive_seed(seed, 0x2302), 3, 1.0 / (scale * 0.14), 2.05, 0.48),
            hills_mask: Fbm2::new(derive_seed(seed, 0x2401), 3, 1.0 / (scale * 0.44), 2.02, 0.50),
            hills_detail: Fbm2::new(derive_seed(seed, 0x2402), 4, 1.0 / (scale * 0.12), 2.06, 0.50),
            safe_plains_mask: Fbm2::new(
                derive_seed(seed, 0x2501),
                2,
                1.0 / (scale * 0.62),
                2.02,
                0.45,
            ),
            gully_detail: Ridged2::new(
                derive_seed(seed, 0x2601),
                3,
                1.0 / (scale * 0.048),
                2.14,
                0.50,
            ),
        }
    }

    pub fn config(&self) -> &Config {
        self.continent.config()
    }

    pub fn continent(&self) -> &ContinentGenerator {
        &self.continent
    }

    /// Evaluate continuous un-eroded terrain height at float coordinates `(xf, zf)`.
    /// Fast path used both by `sample()` and by the tiled erosion simulator.
    #[inline]
    pub fn sample_base_height_f(&self, xf: f64, zf: f64) -> f64 {
        let c = self.continent.sample_continentalness(xf, zf);
        let sea = self.continent.config().sea_level as f64;
        let base_h = self.continent.sample_base_height(c, xf, zf);
        let beach_width = self.continent.sample_beach_width(xf, zf);
        let (h, _, _) = self.eval_landform(xf, zf, c, base_h, beach_width, sea);
        h
    }

    #[inline]
    fn eval_landform(
        &self,
        xf: f64,
        zf: f64,
        c: f64,
        base_h: f64,
        beach_width: f64,
        sea: f64,
    ) -> (f64, f64, f64) {
        let extreme = self.continent.config().preset == Preset::Extreme;

        // Fix Bug #2: smooth C1 transition of `coast_start` across `beach_width`.
        let beach_t = smoothstep(0.0, 0.30, beach_width);
        let coast_start = 0.01 + beach_t * 0.045;

        // Fix Bug #1: continuous, gentle `land_fade` from continentalness + base height
        // so ocean floor smoothly transitions into beaches, rocky coasts, and hills.
        let inland_ramp = smoothstep(coast_start, if extreme { 0.30 } else { 0.36 }, c);
        let land_fade = smoothstep(sea, sea + 10.0, base_h);
        let mask_inland = inland_ramp * land_fade;

        if mask_inland <= 1e-6 {
            return (base_h, 0.0, 0.0);
        }

        let deep_inland = smoothstep(0.10, 0.44, c) * land_fade;

        // Broad safe-plains zones where mountains & deep canyons pull back.
        let plains_raw = self.safe_plains_mask.sample(xf, zf);
        let safe_plains = smoothstep(0.28, 0.56, plains_raw);
        let drama_scale = 1.0 - safe_plains * if extreme { 0.68 } else { 0.52 };

        // 1) Long connected mountain ranges via zero-crossings of warped belt noise.
        let (rx, rz) = self.range_warp.warp(xf, zf);
        let belt_raw = self.belt_noise.sample(rx, rz);
        let belt_width = if extreme { 0.25 } else { 0.24 };
        let belt_ribbon = (1.0 - smoothstep(0.0, belt_width, belt_raw.abs())).powf(if extreme {
            1.45
        } else {
            1.35
        });
        let foothill_skirt = (1.0 - smoothstep(0.0, 0.44, belt_raw.abs())).powf(1.2);
        let ridged = self.ridge_detail.sample(rx * 1.08, rz * 1.08);
        let knife_edge = if extreme {
            let crest = self.crest_detail.sample(rx * 1.15, rz * 1.15);
            // Sharpen peaks near the spine into dramatic knife-edge alpine ridges.
            let sharp = ridged.powf(1.32) * (0.72 + 0.46 * crest);
            sharp.clamp(0.0, 1.35)
        } else {
            ridged.powf(1.08)
        };

        let ridge_intensity = (belt_ribbon * (0.46 + 0.54 * ridged) * mask_inland * drama_scale).clamp(0.0, 1.0);
        let m_scale = self.continent.config().mountain_scale;
        // Uttarakhand-inspired proportions: towering Himalayan ranges soaring above
        // lush meadows and sweeping valleys even in the default Normal preset.
        let mtn_amp = (if extreme { 208.0 } else { 174.0 }) * m_scale;
        let foothill_amp = (if extreme { 34.0 } else { 28.0 }) * m_scale;
        let mountain_lift = (foothill_skirt * foothill_amp * (0.35 + 0.65 * ridged)
            + belt_ribbon * mtn_amp * knife_edge)
            * mask_inland
            * drama_scale;

        // 2) Broad flat-topped plateaus / mesas placed away from the sharpest peaks.
        let plat_raw = self.plateau_mask.sample(xf, zf);
        let plat_thresh = if self.continent.config().preset == Preset::Fantasy {
            0.02
        } else {
            0.10
        };
        let plat_mask = smoothstep(plat_thresh, plat_thresh + 0.26, plat_raw)
            * (1.0 - smoothstep(0.28, 0.62, belt_ribbon))
            * deep_inland
            * drama_scale;
        let plat_steps = if extreme { 4.0 } else { 3.0 };
        let plat_sharp = if extreme { 3.6 } else { 2.8 };
        let plat_base = smooth_terrace(
            (self.plateau_detail.sample(xf, zf) * 0.5 + 0.5).clamp(0.0, 1.0),
            plat_steps,
            plat_sharp,
        );
        let plateau_lift = plat_mask
            * (if extreme {
                34.0 + plat_base * 48.0
            } else {
                26.0 + plat_base * 34.0
            })
            * m_scale;

        // 3) Rolling hills across transitional lowlands and foothills.
        let hill_env = smoothstep(-0.18, 0.35, self.hills_mask.sample(xf, zf));
        let hill_shape = self.hills_detail.sample(xf, zf) * 0.5 + 0.5;
        let hills_lift = hill_env
            * (if extreme { 12.0 + 34.0 * hill_shape.powf(1.2) } else { 10.0 + 26.0 * hill_shape.powf(1.15) })
            * (0.28 + 0.72 * mask_inland)
            * (0.45 + 0.55 * drama_scale);

        let mut h = base_h + hills_lift + plateau_lift + mountain_lift;

        // 4) Natural 2-tier branching valleys & canyons (varying width & depth).
        let (vx, vz) = self.trunk_warp.warp(xf, zf);
        let trunk_raw = self.trunk_noise.sample(vx, vz).abs();
        let w_mod = self.valley_width_noise.sample(xf, zf) * 0.5 + 0.5;
        let d_mod = self.valley_depth_noise.sample(xf, zf) * 0.5 + 0.5;

        // Trunk width varies organically from narrow gorges (~0.032) to broad scenic
        // Uttarakhand-style meadow valleys (~0.155).
        let trunk_width = if extreme {
            0.032 + w_mod * 0.098
        } else {
            0.052 + w_mod * 0.105
        };
        let trunk_mask = 1.0 - smoothstep(0.0, trunk_width, trunk_raw);

        // Tributary valleys branch obliquely off trunk corridors and climb into hills/ranges.
        let (tx, tz) = self.trib_warp.warp(xf * 0.85 + zf * 0.52, -xf * 0.52 + zf * 0.85);
        let trib_raw = self.trib_noise.sample(tx, tz).abs();
        let trib_width = 0.026 + w_mod * 0.058;
        // Fade tributaries in near trunk drainage basins and upland slopes.
        let trib_reach = (1.0 - smoothstep(0.0, 0.36, trunk_raw)) * 0.85 + ridge_intensity * 0.48;
        let trib_mask = (1.0 - smoothstep(0.0, trib_width, trib_raw)) * trib_reach.clamp(0.0, 1.0);

        let valley_raw_mask = smooth_max(trunk_mask, trib_mask * 0.84, 0.14);
        let valley_mask = (valley_raw_mask * smoothstep(0.015, 0.18, c) * land_fade * (1.0 - safe_plains * 0.65)).clamp(0.0, 1.0);

        if valley_mask > 1e-4 {
            // Broad alpine valley benches and deep dramatic Himalayan gorges.
            let base_floor = sea + 5.0 + c * 11.0;
            let canyon_depth = if extreme { 0.44 + d_mod * 0.46 } else { 0.30 + d_mod * 0.34 };
            // Narrow passes through mountain ranges stay elevated like Himalayan meadows/passes.
            let pass_lift = ridge_intensity * if extreme { 52.0 } else { 42.0 };
            let target_floor = base_floor + pass_lift + (1.0 - d_mod) * 16.0;

            // Smooth C1 blend toward target floor + subtle canyon benching in Extreme mode.
            let carve_t = (valley_mask * canyon_depth).clamp(0.0, 0.90);
            let carved = smooth_min(h, target_floor + (h - target_floor) * (1.0 - carve_t), 12.0);
            let terraced_wall = if extreme && d_mod > 0.55 && h > target_floor + 12.0 {
                // Step canyon walls subtly for dramatic layered strata cliffs.
                let wall_t = smoothstep(0.0, 1.0, ((h - target_floor) / 80.0).clamp(0.0, 1.0));
                let stepped = smooth_terrace(wall_t, 3.0, 2.6) * 80.0 + target_floor;
                carved * 0.65 + stepped * 0.35
            } else {
                carved
            };
            h = h * (1.0 - valley_mask) + terraced_wall * valley_mask;
        }

        // 5) Analytical fine branching gullies carved into steep mountain & canyon slopes.
        if ridge_intensity > 0.08 || plat_mask > 0.15 {
            let gully_n = self.gully_detail.sample(rx * 1.12, rz * 1.12);
            let gully_cut = (1.0 - gully_n).powf(1.6) * if extreme { 14.0 } else { 7.5 };
            let gully_mask = (ridge_intensity * 1.2 + plat_mask * 0.35).clamp(0.0, 1.0)
                * smoothstep(sea + 16.0, sea + 80.0, h);
            h -= gully_cut * gully_mask;
        }

        h = h.clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64);
        (h, ridge_intensity, valley_mask)
    }

    /// Sample full Stage 1 + Stage 2 terrain data at integer world coordinates `(x, z)`.
    #[inline]
    pub fn sample(&self, x: i32, z: i32) -> TerrainSample {
        let xf = x as f64;
        let zf = z as f64;
        let base = self.continent.sample(x, z);
        let sea = self.continent.config().sea_level as f64;

        let (h, ridge_intensity, valley_mask) =
            self.eval_landform(xf, zf, base.continentalness, base.height_f, base.beach_width, sea);

        let height = h.round().clamp(WORLD_MIN_Y as f64, WORLD_MAX_Y as f64) as i32;
        let sea_i = self.continent.config().sea_level;

        // Re-evaluate variable beaches against the final height.
        let coast_limit = 0.015 + base.beach_width * 0.055;
        let has_beach = base.beach_width > 0.05
            && base.continentalness < coast_limit
            && height > sea_i
            && height <= sea_i + 3;

        let terrain_type = if height < sea_i {
            match base.land_class {
                LandClass::DeepOcean => TerrainType::DeepOcean,
                LandClass::Ocean => TerrainType::Ocean,
                _ => TerrainType::Shelf,
            }
        } else if base.land_class == LandClass::Coast {
            if has_beach {
                TerrainType::SandyCoast
            } else {
                TerrainType::RockyCoast
            }
        } else if ridge_intensity > 0.28 && height >= sea_i + 48 {
            TerrainType::MountainRange
        } else if valley_mask > 0.40 && height < sea_i + 74 {
            TerrainType::Valley
        } else if height >= sea_i + 46 && ridge_intensity <= 0.25 {
            TerrainType::Plateau
        } else if height >= sea_i + 22 {
            TerrainType::Hills
        } else {
            TerrainType::Plains
        };

        TerrainSample {
            height_f: h,
            height,
            terrain_type,
            ridge: ridge_intensity,
            has_beach,
            valley: valley_mask,
            ..base
        }
    }
}
