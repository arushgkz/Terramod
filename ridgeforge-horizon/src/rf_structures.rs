use horizon_world::worldgen::structure_terrain::{
    self, Answer, Column, Dimension, Provider, Request, Terrain,
};
use std::sync::{Arc, Once};

struct RfTerrain {
    seed: i64,
}

impl Terrain for RfTerrain {
    fn column(&self, x: i32, z: i32) -> Column {
        let (surface, water_top, biome) = mod_ridgeforge::structure_column(self.seed, x, z);
        if water_top > surface {
            Column::with_water(surface, water_top, biome)
        } else {
            Column::dry(surface, biome)
        }
    }

    fn biome(&self, x: i32, y: i32, z: i32, column: &Column) -> &'static str {
        mod_ridgeforge::structure_biome_at(self.seed, x, y, z, column.biome)
    }
}

struct RfProvider;

impl Provider for RfProvider {
    fn answer(&self, request: &Request<'_>) -> Answer {
        if request.dimension() != Dimension::Overworld {
            return Answer::Vanilla;
        }
        if !mod_ridgeforge::structures_enabled() {
            return Answer::NoStructures;
        }
        Answer::Terrain(Arc::new(RfTerrain {
            seed: request.seed(),
        }))
    }
}

static REGISTER: Once = Once::new();

pub fn ensure_registered() {
    REGISTER.call_once(|| {
        structure_terrain::register("ridgeforge", Arc::new(RfProvider));
    });
}
