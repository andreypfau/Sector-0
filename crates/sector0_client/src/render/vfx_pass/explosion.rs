//! Parametric 4-phase explosion profiles, surface-material impact tables,
//! ricocheting hot spark-fragments, delayed crater debris rain, crater ember plumes,
//! and indoor ceiling plaster crumble.

use glam::IVec3;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::messages::{
    BLAST_SOURCE_BACKBLAST, BLAST_SOURCE_GRENADE_BLAST, BLAST_SOURCE_RATO_LAUNCH,
    BLAST_SOURCE_SHAHED_DETONATION,
};

use crate::render::decal_pass::Sector0DecalStore;
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};

use super::{
    BlockChipParticle, MAX_BLOCK_CHIPS, MAX_PARTICLES, Particle, ParticleKind, Sector0VfxPool,
    gunfire, rain,
};

pub const MAX_RICOCHET_SPARKS: usize = 1_024;
pub const MAX_BLAST_EMITTERS: usize = 64;
pub const INDOOR_CEILING_CRUMBLE_RANGE_M: f64 = 18.0;

/// Ordnance/detonation profile governing all 4 explosion phases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExplosionProfile {
    Frag,
    HeatFpv,
    He125,
    Arty152,
    Cookoff,
    HeavyRocket,
}

impl ExplosionProfile {
    #[cfg(test)]
    pub const ALL: [Self; 6] = [
        Self::Frag,
        Self::HeatFpv,
        Self::He125,
        Self::Arty152,
        Self::Cookoff,
        Self::HeavyRocket,
    ];

    /// Maps authoritative `(tnt_eq_kg, source_kind)` to a canonical explosion profile.
    #[must_use]
    pub fn from_blast(tnt_eq_kg: f32, source_kind: u8) -> Self {
        if source_kind == BLAST_SOURCE_SHAHED_DETONATION {
            return Self::Arty152;
        }
        if matches!(
            source_kind,
            BLAST_SOURCE_BACKBLAST | BLAST_SOURCE_RATO_LAUNCH
        ) {
            return Self::Frag;
        }
        let tnt = if tnt_eq_kg.is_finite() {
            tnt_eq_kg.max(0.0)
        } else {
            0.0
        };
        if source_kind == BLAST_SOURCE_GRENADE_BLAST && tnt <= 0.65 {
            return Self::Frag;
        }
        if tnt < 0.55 {
            Self::Frag
        } else if tnt < 2.2 {
            Self::HeatFpv
        } else if tnt < 6.0 {
            Self::He125
        } else if tnt < 16.0 {
            Self::Arty152
        } else {
            Self::HeavyRocket
        }
    }

    /// Maps a visual blast radius in meters (legacy/grenade/UAV callers) to a canonical profile.
    #[must_use]
    pub fn from_radius(radius_m: f32) -> Self {
        if !radius_m.is_finite() || radius_m <= 4.0 {
            Self::Frag
        } else if radius_m <= 6.2 {
            Self::HeatFpv
        } else if radius_m <= 8.8 {
            Self::He125
        } else {
            Self::Arty152
        }
    }

    /// Data-driven parameters for Phases 1–4 of the explosion.
    #[must_use]
    pub const fn params(self) -> ExplosionParams {
        match self {
            Self::Frag => ExplosionParams {
                flash_intensity: 1.00,
                flash_radius_m: 1.30,
                fireball_count: 5,
                ejecta_count: 10,
                skirt_count: 8,
                chip_count: 10,
                spark_count: 12,
                smoke_count: 14,
                smoke_lift: 2.20,
                smoke_lifetime_s: 5.5,
                debris_rain_delay_s: 0.50,
                debris_rain_duration_s: 1.00,
                debris_rain_radius_m: 4.5,
                ember_duration_s: 3.5,
                light_color: [1.00, 0.62, 0.24],
                light_intensity: 7.5,
                light_radius_m: 20.0,
                scorch_radius_m: 2.0,
                shock_radius_m: 3.2,
            },
            Self::HeatFpv => ExplosionParams {
                flash_intensity: 1.25,
                flash_radius_m: 1.90,
                fireball_count: 7,
                ejecta_count: 13,
                skirt_count: 10,
                chip_count: 14,
                spark_count: 18,
                smoke_count: 18,
                smoke_lift: 2.80,
                smoke_lifetime_s: 7.0,
                debris_rain_delay_s: 0.50,
                debris_rain_duration_s: 1.35,
                debris_rain_radius_m: 6.2,
                ember_duration_s: 4.8,
                light_color: [1.00, 0.60, 0.20],
                light_intensity: 10.0,
                light_radius_m: 26.0,
                scorch_radius_m: 2.8,
                shock_radius_m: 4.8,
            },
            Self::He125 => ExplosionParams {
                flash_intensity: 1.55,
                flash_radius_m: 2.90,
                fireball_count: 9,
                ejecta_count: 17,
                skirt_count: 14,
                chip_count: 20,
                spark_count: 22,
                smoke_count: 24,
                smoke_lift: 3.60,
                smoke_lifetime_s: 9.0,
                debris_rain_delay_s: 0.50,
                debris_rain_duration_s: 1.75,
                debris_rain_radius_m: 8.8,
                ember_duration_s: 6.4,
                light_color: [1.00, 0.55, 0.18],
                light_intensity: 13.5,
                light_radius_m: 34.0,
                scorch_radius_m: 4.2,
                shock_radius_m: 6.8,
            },
            Self::Arty152 => ExplosionParams {
                flash_intensity: 1.85,
                flash_radius_m: 4.20,
                fireball_count: 12,
                ejecta_count: 22,
                skirt_count: 18,
                chip_count: 28,
                spark_count: 28,
                smoke_count: 30,
                smoke_lift: 4.60,
                smoke_lifetime_s: 11.5,
                debris_rain_delay_s: 0.50,
                debris_rain_duration_s: 2.10,
                debris_rain_radius_m: 12.5,
                ember_duration_s: 8.0,
                light_color: [1.00, 0.52, 0.16],
                light_intensity: 17.5,
                light_radius_m: 44.0,
                scorch_radius_m: 5.8,
                shock_radius_m: 9.5,
            },
            Self::Cookoff => ExplosionParams {
                flash_intensity: 2.05,
                flash_radius_m: 4.50,
                fireball_count: 14,
                ejecta_count: 16,
                skirt_count: 14,
                chip_count: 18,
                spark_count: 36,
                smoke_count: 34,
                smoke_lift: 5.20,
                smoke_lifetime_s: 12.5,
                debris_rain_delay_s: 0.50,
                debris_rain_duration_s: 1.80,
                debris_rain_radius_m: 10.5,
                ember_duration_s: 9.0,
                light_color: [1.00, 0.46, 0.12],
                light_intensity: 19.5,
                light_radius_m: 48.0,
                scorch_radius_m: 4.8,
                shock_radius_m: 8.2,
            },
            Self::HeavyRocket => ExplosionParams {
                flash_intensity: 2.35,
                flash_radius_m: 5.40,
                fireball_count: 16,
                ejecta_count: 26,
                skirt_count: 24,
                chip_count: 34,
                spark_count: 42,
                smoke_count: 40,
                smoke_lift: 6.20,
                smoke_lifetime_s: 14.0,
                debris_rain_delay_s: 0.50,
                debris_rain_duration_s: 2.50,
                debris_rain_radius_m: 15.0,
                ember_duration_s: 10.5,
                light_color: [1.00, 0.50, 0.14],
                light_intensity: 23.5,
                light_radius_m: 56.0,
                scorch_radius_m: 7.2,
                shock_radius_m: 13.5,
            },
        }
    }
}

/// Exact parametric tuning bundle returned by `ExplosionProfile::params`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExplosionParams {
    pub flash_intensity: f32,
    pub flash_radius_m: f32,
    pub fireball_count: usize,
    pub ejecta_count: usize,
    pub skirt_count: usize,
    pub chip_count: usize,
    pub spark_count: usize,
    pub smoke_count: usize,
    pub smoke_lift: f32,
    pub smoke_lifetime_s: f32,
    pub debris_rain_delay_s: f32,
    pub debris_rain_duration_s: f32,
    pub debris_rain_radius_m: f32,
    pub ember_duration_s: f32,
    pub light_color: [f32; 3],
    pub light_intensity: f32,
    pub light_radius_m: f32,
    pub scorch_radius_m: f32,
    pub shock_radius_m: f32,
}

/// Six canonical explosion surface materials driving color, spray, spark, and plume response.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceMaterial {
    Dirt,
    Stone,
    Wood,
    Metal,
    Water,
    Snow,
}

impl SurfaceMaterial {
    #[cfg(test)]
    pub const ALL: [Self; 6] = [
        Self::Dirt,
        Self::Stone,
        Self::Wood,
        Self::Metal,
        Self::Water,
        Self::Snow,
    ];
}

/// Per-surface explosion tint and material-specific ejecta behavior.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceImpactSpec {
    pub dust_tint: [f32; 3],
    pub smoke_tint: [f32; 3],
    pub clod_tint: [f32; 3],
    pub spark_mult: f32,
    pub spark_color_hdr: [f32; 3],
    pub water_geyser: bool,
    pub snow_plume: bool,
    pub clod_gravity: f32,
}

/// Lookup table mapping `SurfaceMaterial` to deterministic explosion tint & spray rules.
pub struct SurfaceImpactTable;

impl SurfaceImpactTable {
    #[must_use]
    pub const fn lookup(surface: SurfaceMaterial) -> SurfaceImpactSpec {
        match surface {
            SurfaceMaterial::Dirt => SurfaceImpactSpec {
                dust_tint: [0.24, 0.18, 0.12],
                smoke_tint: [0.12, 0.10, 0.08],
                clod_tint: [0.16, 0.11, 0.07],
                spark_mult: 0.85,
                spark_color_hdr: [3.2, 1.85, 0.52],
                water_geyser: false,
                snow_plume: false,
                clod_gravity: 17.5,
            },
            SurfaceMaterial::Stone => SurfaceImpactSpec {
                dust_tint: [0.52, 0.51, 0.48],
                smoke_tint: [0.29, 0.29, 0.28],
                clod_tint: [0.42, 0.41, 0.39],
                spark_mult: 1.15,
                spark_color_hdr: [3.5, 2.05, 0.62],
                water_geyser: false,
                snow_plume: false,
                clod_gravity: 18.5,
            },
            SurfaceMaterial::Wood => SurfaceImpactSpec {
                dust_tint: [0.44, 0.32, 0.20],
                smoke_tint: [0.19, 0.15, 0.11],
                clod_tint: [0.36, 0.24, 0.13],
                spark_mult: 0.90,
                spark_color_hdr: [3.3, 1.75, 0.45],
                water_geyser: false,
                snow_plume: false,
                clod_gravity: 13.5,
            },
            SurfaceMaterial::Metal => SurfaceImpactSpec {
                dust_tint: [0.40, 0.42, 0.46],
                smoke_tint: [0.10, 0.11, 0.13],
                clod_tint: [0.28, 0.30, 0.34],
                spark_mult: 2.20,
                spark_color_hdr: [4.6, 3.10, 1.35],
                water_geyser: false,
                snow_plume: false,
                clod_gravity: 16.0,
            },
            SurfaceMaterial::Water => SurfaceImpactSpec {
                dust_tint: [0.72, 0.86, 0.98],
                smoke_tint: [0.64, 0.77, 0.88],
                clod_tint: [0.82, 0.92, 1.00],
                spark_mult: 0.25,
                spark_color_hdr: [2.8, 1.65, 0.55],
                water_geyser: true,
                snow_plume: false,
                clod_gravity: 11.5,
            },
            SurfaceMaterial::Snow => SurfaceImpactSpec {
                dust_tint: [0.90, 0.95, 1.02],
                smoke_tint: [0.78, 0.85, 0.93],
                clod_tint: [0.94, 0.97, 1.03],
                spark_mult: 0.35,
                spark_color_hdr: [3.1, 1.80, 0.52],
                water_geyser: false,
                snow_plume: true,
                clod_gravity: 8.5,
            },
        }
    }
}

/// Phase 3 incandescent fragment spark supporting up to 2 voxel bounces with damping.
#[derive(Clone, Debug)]
pub struct RicochetSpark {
    pub pos_world: [f64; 3],
    pub vel: [f32; 3],
    pub size: f32,
    pub color_hdr: [f32; 3],
    pub alpha: f32,
    pub gravity: f32,
    pub drag: f32,
    pub age: f32,
    pub lifetime: f32,
    pub bounces_left: u8,
}

impl RicochetSpark {
    #[must_use]
    pub fn to_particle(&self) -> Particle {
        Particle {
            pos_world: self.pos_world,
            vel: self.vel,
            size: self.size,
            grow_rate: 0.0,
            color_hdr: self.color_hdr,
            alpha: self.alpha,
            kind: ParticleKind::Spark,
            rot_rad: 0.0,
            gravity: self.gravity,
            drag: self.drag,
            age: self.age,
            lifetime: self.lifetime,
            soft_fade: 0.05,
        }
    }
}

/// Phase 3 delayed debris rain emitter ticking over `0.5..2.6 s` after detonation.
#[derive(Clone, Debug)]
pub struct DebrisRainEmitter {
    pub origin: [f64; 3],
    pub radius_m: f32,
    pub delay_s: f32,
    pub elapsed_s: f32,
    pub duration_s: f32,
    pub accum_s: f32,
    pub interval_s: f32,
    pub surface: SurfaceMaterial,
    pub clod_tint: [f32; 3],
    pub dust_tint: [f32; 3],
    pub chip_block_state: Option<u16>,
    pub chip_fallback_rgb: [f32; 3],
}

/// Phase 4 rising crater ember + underlit/wispy smoke emitter ticking over `0.15..9.0 s`.
#[derive(Clone, Debug)]
pub struct CraterEmberEmitter {
    pub origin: [f64; 3],
    pub radius_m: f32,
    pub elapsed_s: f32,
    pub duration_s: f32,
    pub accum_s: f32,
    pub interval_s: f32,
    pub surface: SurfaceMaterial,
    pub smoke_tint: [f32; 3],
    pub smoke_lift: f32,
    pub is_cookoff: bool,
    pub emit_smoke: bool,
}

/// Computes canonical horizontal wind velocity `(wx, wz)` in m/s from Sector-0's shared `wind::clock`
/// along the `+X/+Z` (`0.8, 0.6`) foliage/smoke gust axis.
#[must_use]
pub fn sample_wind_xz(wind_sec: f64, rain_level: f32, thunder_level: f32) -> [f32; 2] {
    let t = if wind_sec.is_finite() { wind_sec } else { 0.0 };
    let rain = if rain_level.is_finite() {
        rain_level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thunder = if thunder_level.is_finite() {
        thunder_level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gust = 0.78 + 0.32 * (t * 1.65).sin() as f32 + 0.14 * (t * 0.73).cos() as f32;
    let weather = 1.0 + 0.75 * rain + 1.15 * thunder;
    let speed = (1.20 * gust * weather).clamp(0.45, 5.20);
    [0.8 * speed, 0.6 * speed]
}

/// Pure block-name surface classifier reusing `gunfire::classify_block_name_surface`.
#[must_use]
pub fn classify_block_name(name: &str, is_water: bool, is_snowy: bool) -> SurfaceMaterial {
    match gunfire::classify_block_name_surface(name, is_water, is_snowy, 0.0, 0.0, 0.0) {
        gunfire::ImpactSurface::Water => SurfaceMaterial::Water,
        gunfire::ImpactSurface::Snow => SurfaceMaterial::Snow,
        gunfire::ImpactSurface::Metal => SurfaceMaterial::Metal,
        gunfire::ImpactSurface::Wood => SurfaceMaterial::Wood,
        gunfire::ImpactSurface::StoneConcrete => SurfaceMaterial::Stone,
        gunfire::ImpactSurface::DirtDry
        | gunfire::ImpactSurface::WetMud
        | gunfire::ImpactSurface::Foliage => SurfaceMaterial::Dirt,
    }
}

/// Samples the voxel neighborhood around crater center `pos` to classify the dominant surface.
#[must_use]
pub fn classify_surface(
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    pos: [f64; 3],
) -> SurfaceMaterial {
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return SurfaceMaterial::Dirt;
    };
    if !pos.iter().all(|v| v.is_finite()) {
        return SurfaceMaterial::Dirt;
    }
    let bx = pos[0].floor() as i32;
    let by = pos[1].floor() as i32;
    let bz = pos[2].floor() as i32;
    // Probe center, directly beneath, and cardinal crater rim blocks so pre-carved craters still resolve.
    const PROBES: [[i32; 3]; 7] = [
        [0, 0, 0],
        [0, -1, 0],
        [0, -2, 0],
        [1, -1, 0],
        [-1, -1, 0],
        [0, -1, 1],
        [0, -1, -1],
    ];
    for [dx, dy, dz] in PROBES {
        let bp = BlockPos::new(
            bx.saturating_add(dx),
            by.saturating_add(dy),
            bz.saturating_add(dz),
        );
        let Ok(id) = columns.block(bp) else {
            continue;
        };
        let state = blocks.state(id);
        if state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id()) {
            return SurfaceMaterial::Water;
        }
        if rain::is_snowy_block(blocks, id).0 {
            return SurfaceMaterial::Snow;
        }
        if !state.flags.contains(BlockStateFlags::IS_AIR) {
            let name = blocks.owner(id).map_or("", |o| o.identifier.path());
            return classify_block_name(name, false, false);
        }
    }
    SurfaceMaterial::Dirt
}

/// Fallback tint for a `BlockChipParticle` when the terrain sprite cache has not observed that block yet.
#[must_use]
pub(crate) fn block_fallback_rgb(name: &str) -> [f32; 3] {
    if name.contains("snow") || name.contains("ice") {
        [0.90, 0.94, 0.98]
    } else if name.contains("sand") {
        [0.80, 0.74, 0.54]
    } else if name.contains("brick") {
        [0.56, 0.27, 0.22]
    } else if name.contains("grass") || name.contains("leaves") || name.contains("moss") {
        [0.34, 0.46, 0.22]
    } else if name.contains("dirt") || name.contains("mud") || name.contains("podzol") {
        [0.38, 0.27, 0.17]
    } else if name.contains("wood")
        || name.contains("planks")
        || name.contains("log")
        || name.contains("oak")
        || name.contains("spruce")
        || name.contains("birch")
    {
        [0.54, 0.40, 0.24]
    } else if name.contains("iron") || name.contains("metal") || name.contains("copper") {
        [0.62, 0.64, 0.68]
    } else {
        [0.48, 0.49, 0.51]
    }
}

/// Samples up to 9 real solid blocks in `(x ± 1..2, y - 1..+1, z ± 1..2)` around crater `pos`.
fn sample_crater_blocks(
    columns: &ColumnStore,
    blocks: &Blocks,
    pos: [f64; 3],
) -> Vec<(BlockPos, u16, [f32; 3])> {
    const OFFSETS: [[i32; 3]; 19] = [
        [0, -1, 0],
        [1, -1, 0],
        [-1, -1, 0],
        [0, -1, 1],
        [0, -1, -1],
        [1, 0, 0],
        [-1, 0, 0],
        [0, 0, 1],
        [0, 0, -1],
        [1, -1, 1],
        [-1, -1, 1],
        [1, -1, -1],
        [-1, -1, -1],
        [2, -1, 0],
        [-2, -1, 0],
        [0, -1, 2],
        [0, -1, -2],
        [0, 1, 0],
        [1, 1, 0],
    ];
    let bx = pos[0].floor() as i32;
    let by = pos[1].floor() as i32;
    let bz = pos[2].floor() as i32;
    let mut found = Vec::with_capacity(9);
    for [dx, dy, dz] in OFFSETS {
        if found.len() >= 9 {
            break;
        }
        let bp = BlockPos::new(
            bx.saturating_add(dx),
            by.saturating_add(dy),
            bz.saturating_add(dz),
        );
        let Ok(id) = columns.block(bp) else {
            continue;
        };
        let state = blocks.state(id);
        if state.flags.contains(BlockStateFlags::IS_AIR)
            || !state.flags.contains(BlockStateFlags::IS_SOLID_RENDER)
            || state.fluid.is_some()
        {
            continue;
        }
        let state_u16 = id.number();
        let name = blocks.owner(id).map_or("", |o| o.identifier.path());
        found.push((bp, state_u16, block_fallback_rgb(name)));
    }
    found
}

/// Ejects textured `BlockChipParticle` chunks matching the sampled crater blocks.
fn spawn_crater_block_chips(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    params: ExplosionParams,
    spec: SurfaceImpactSpec,
    sampled: &[(BlockPos, u16, [f32; 3])],
) {
    let scale = (params.flash_radius_m / 2.2).clamp(0.65, 2.10);
    if sampled.is_empty() {
        // Fallback when called without world columns (e.g., headless tests or unloaded chunks).
        let clod_cnt = params.chip_count.clamp(6, 22);
        for _ in 0..clod_cnt {
            let ang = pool.next_rand() * std::f32::consts::TAU;
            let spd = (2.8 + pool.next_rand() * 5.2) * scale.sqrt();
            let part = Particle {
                pos_world: [pos[0], pos[1] + 0.28, pos[2]],
                vel: [
                    ang.cos() * spd,
                    (3.4 + pool.next_rand() * 6.0) * scale.sqrt(),
                    ang.sin() * spd,
                ],
                size: 0.08 + pool.next_rand() * 0.09,
                grow_rate: 0.0,
                color_hdr: spec.clod_tint,
                alpha: 1.0,
                kind: ParticleKind::VoxelClod,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: spec.clod_gravity,
                drag: 0.25,
                age: 0.0,
                lifetime: 1.2 + pool.next_rand() * 1.0,
                soft_fade: 0.0,
            };
            pool.push(part);
        }
        return;
    }

    let n_blocks = sampled.len();
    for i in 0..params.chip_count {
        let Some(&(bp, state_u16, fb_rgb)) = sampled.get(i % n_blocks) else {
            continue;
        };
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let out_spd = (2.6 + pool.next_rand() * 5.6) * scale.sqrt();
        let shade = 0.85 + pool.next_rand() * 0.25;
        let chip = BlockChipParticle {
            pos_world: [
                f64::from(bp.x) + 0.5 + f64::from(pool.rand_signed() * 0.35),
                f64::from(bp.y) + 0.85 + f64::from(pool.next_rand() * 0.35),
                f64::from(bp.z) + 0.5 + f64::from(pool.rand_signed() * 0.35),
            ],
            vel: [
                ang.cos() * out_spd,
                (3.8 + pool.next_rand() * 6.6) * scale.sqrt(),
                ang.sin() * out_spd,
            ],
            size: 0.055 + pool.next_rand() * 0.068,
            block_state: state_u16,
            uv_crop: [pool.next_rand() * 0.75, pool.next_rand() * 0.75],
            fallback_rgb: [
                (fb_rgb[0] * shade).min(1.0),
                (fb_rgb[1] * shade).min(1.0),
                (fb_rgb[2] * shade).min(1.0),
            ],
            gravity: spec.clod_gravity,
            drag: 0.38,
            age: 0.0,
            lifetime: 0.95 + pool.next_rand() * 0.95,
        };
        pool.push_block_chip(chip);
    }
}

/// Phase 2 water geyser / snow powder plume for `Water` and `Snow` craters.
fn spawn_surface_spray_burst(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    params: ExplosionParams,
    spec: SurfaceImpactSpec,
    wind_xz: [f32; 2],
) {
    let scale = (params.flash_radius_m / 2.2).clamp(0.65, 2.20);
    if spec.water_geyser {
        let jet_cnt = ((14.0 * scale).round() as usize).clamp(10, 32);
        for _ in 0..jet_cnt {
            let ang = pool.next_rand() * std::f32::consts::TAU;
            let rad = pool.next_rand() * 0.85 * scale;
            let out_spd = (1.4 + pool.next_rand() * 3.4) * scale.sqrt();
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(ang.cos() * rad),
                    pos[1] + 0.15,
                    pos[2] + f64::from(ang.sin() * rad),
                ],
                vel: [
                    ang.cos() * out_spd + wind_xz[0] * 0.25,
                    (6.8 + pool.next_rand() * 7.8) * scale.sqrt(),
                    ang.sin() * out_spd + wind_xz[1] * 0.25,
                ],
                size: (0.16 + pool.next_rand() * 0.14) * scale.sqrt(),
                grow_rate: 0.18 * scale,
                color_hdr: spec.clod_tint,
                alpha: 0.90,
                kind: ParticleKind::Splash,
                rot_rad: 0.0,
                gravity: 11.8,
                drag: 0.42,
                age: 0.0,
                lifetime: 0.85 + pool.next_rand() * 0.65,
                soft_fade: 0.0,
            };
            pool.push(part);
        }
        for i in 0..2 {
            pool.push(Particle {
                pos_world: [pos[0], pos[1] + 0.04 + f64::from(i as f32 * 0.02), pos[2]],
                vel: [0.0; 3],
                size: (0.65 + i as f32 * 0.45) * scale,
                grow_rate: (4.4 + i as f32 * 2.2) * scale,
                color_hdr: [0.80, 0.92, 1.0],
                alpha: 0.78 - i as f32 * 0.16,
                kind: ParticleKind::Ripple,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 0.85 + i as f32 * 0.35,
                soft_fade: 0.0,
            });
        }
    } else if spec.snow_plume {
        let flake_cnt = ((16.0 * scale).round() as usize).clamp(12, 34);
        for _ in 0..flake_cnt {
            let ang = pool.next_rand() * std::f32::consts::TAU;
            let spd = (3.0 + pool.next_rand() * 5.2) * scale.sqrt();
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(pool.rand_signed() * 0.75 * scale),
                    pos[1] + 0.20,
                    pos[2] + f64::from(pool.rand_signed() * 0.75 * scale),
                ],
                vel: [
                    ang.cos() * spd + wind_xz[0] * 0.55,
                    (3.4 + pool.next_rand() * 5.4) * scale.sqrt(),
                    ang.sin() * spd + wind_xz[1] * 0.55,
                ],
                size: 0.032 + pool.next_rand() * 0.028,
                grow_rate: 0.0,
                color_hdr: [0.95, 0.98, 1.05],
                alpha: 0.92,
                kind: ParticleKind::Snow,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: 4.4,
                drag: 1.05,
                age: 0.0,
                lifetime: 1.15 + pool.next_rand() * 0.85,
                soft_fade: 0.0,
            };
            pool.push(part);
        }
    }
}

/// Phase 2 indoor ceiling plaster crumble: when the camera is within `18.0 m` of the blast
/// and under a solid ceiling (`+1..=+8` blocks overhead), drops fine plaster dust and real
/// ceiling `BlockChipParticle` chips from overhead blocks.
pub(crate) fn spawn_indoor_ceiling_crumble(
    pool: &mut Sector0VfxPool,
    blast_pos: [f64; 3],
    params: ExplosionParams,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    camera_pos: Option<[f64; 3]>,
) {
    let (Some(columns), Some(blocks), Some(cam)) = (columns, blocks, camera_pos) else {
        return;
    };
    if !blast_pos.iter().all(|v| v.is_finite()) || !cam.iter().all(|v| v.is_finite()) {
        return;
    }
    let dx = blast_pos[0] - cam[0];
    let dy = blast_pos[1] - cam[1];
    let dz = blast_pos[2] - cam[2];
    let dist_m = (dx * dx + dy * dy + dz * dz).sqrt();
    if !dist_m.is_finite() || dist_m > INDOOR_CEILING_CRUMBLE_RANGE_M {
        return;
    }

    const HORIZ_PROBES: [[i32; 2]; 9] = [
        [0, 0],
        [1, 0],
        [-1, 0],
        [0, 1],
        [0, -1],
        [2, 0],
        [-2, 0],
        [0, 2],
        [0, -2],
    ];
    let cx = cam[0].floor() as i32;
    let cy = cam[1].floor() as i32;
    let cz = cam[2].floor() as i32;
    let mut ceiling_hits: Vec<(BlockPos, u16, [f32; 3])> = Vec::with_capacity(10);

    for [ox, oz] in HORIZ_PROBES {
        let px = cx.saturating_add(ox);
        let pz = cz.saturating_add(oz);
        for up in 1..=8 {
            let py = cy.saturating_add(up);
            let bp = BlockPos::new(px, py, pz);
            let Ok(id) = columns.block(bp) else {
                continue;
            };
            let state = blocks.state(id);
            if !state.flags.contains(BlockStateFlags::IS_AIR)
                && state.flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                && state.fluid.is_none()
            {
                let state_u16 = id.number();
                let name = blocks.owner(id).map_or("", |o| o.identifier.path());
                ceiling_hits.push((bp, state_u16, block_fallback_rgb(name)));
                break;
            }
        }
    }
    if ceiling_hits.is_empty() {
        return;
    }

    let prox = (1.0 - (dist_m / INDOOR_CEILING_CRUMBLE_RANGE_M) as f32).clamp(0.20, 1.0);
    let scale = (params.flash_radius_m / 2.2).clamp(0.75, 1.85);
    let dust_cnt = ((7.0 * prox * scale).round() as usize).clamp(3, 14);
    let chip_cnt = ((9.0 * prox * scale).round() as usize).clamp(4, 18);
    let n_hits = ceiling_hits.len();

    for i in 0..dust_cnt {
        let Some(&(bp, _, _)) = ceiling_hits.get(i % n_hits) else {
            continue;
        };
        let shade = 0.62 + pool.next_rand() * 0.14;
        let part = Particle {
            pos_world: [
                f64::from(bp.x) + 0.5 + f64::from(pool.rand_signed() * 0.45),
                f64::from(bp.y) - 0.12,
                f64::from(bp.z) + 0.5 + f64::from(pool.rand_signed() * 0.45),
            ],
            vel: [
                pool.rand_signed() * 0.45,
                -(0.30 + pool.next_rand() * 0.65),
                pool.rand_signed() * 0.45,
            ],
            size: 0.16 + pool.next_rand() * 0.12,
            grow_rate: 0.34,
            color_hdr: [shade, shade * 0.98, shade * 0.93],
            alpha: (0.48 * prox).clamp(0.18, 0.54),
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 0.85,
            drag: 1.8,
            age: 0.0,
            lifetime: 1.5 + pool.next_rand() * 1.2,
            soft_fade: 0.55,
        };
        pool.push(part);
    }

    for i in 0..chip_cnt {
        let Some(&(bp, state_u16, fb_rgb)) = ceiling_hits.get(i % n_hits) else {
            continue;
        };
        let shade = 0.85 + pool.next_rand() * 0.22;
        let chip = BlockChipParticle {
            pos_world: [
                f64::from(bp.x) + 0.5 + f64::from(pool.rand_signed() * 0.42),
                f64::from(bp.y) - 0.10,
                f64::from(bp.z) + 0.5 + f64::from(pool.rand_signed() * 0.42),
            ],
            vel: [
                pool.rand_signed() * 0.85,
                -(0.45 + pool.next_rand() * 1.20),
                pool.rand_signed() * 0.85,
            ],
            size: 0.028 + pool.next_rand() * 0.026,
            block_state: state_u16,
            uv_crop: [pool.next_rand() * 0.75, pool.next_rand() * 0.75],
            fallback_rgb: [
                (fb_rgb[0] * shade).min(1.0),
                (fb_rgb[1] * shade).min(1.0),
                (fb_rgb[2] * shade).min(1.0),
            ],
            gravity: 11.5,
            drag: 0.75,
            age: 0.0,
            lifetime: 0.75 + pool.next_rand() * 0.70,
        };
        pool.push_block_chip(chip);
    }
}

/// Emits ONLY voxel-dependent crater extras (textured block chips, water/snow burst, indoor
/// ceiling crumble) for explosions whose fireball/smoke/light were spawned by an external caller
/// without `ColumnStore`/`Blocks` access (e.g., hand grenades or UAV detonations).
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_crater_voxel_extras(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    profile: ExplosionProfile,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    camera_pos: Option<[f64; 3]>,
    wind_xz: [f32; 2],
) {
    if !pos.iter().all(|v| v.is_finite()) {
        return;
    }
    let params = profile.params();
    let surface = classify_surface(columns, blocks, pos);
    let spec = SurfaceImpactTable::lookup(surface);
    if let (Some(cols), Some(blks)) = (columns, blocks) {
        let sampled = sample_crater_blocks(cols, blks, pos);
        if !sampled.is_empty() {
            spawn_crater_block_chips(pool, pos, params, spec, &sampled);
        }
    }
    if spec.water_geyser || spec.snow_plume {
        let w = [
            if wind_xz[0].is_finite() { wind_xz[0] } else { 0.0 },
            if wind_xz[1].is_finite() { wind_xz[1] } else { 0.0 },
        ];
        spawn_surface_spray_burst(pool, pos, params, spec, w);
    }
    spawn_indoor_ceiling_crumble(pool, pos, params, columns, blocks, camera_pos);
}

/// Spawns a complete 4-phase parametric explosion driven by `ExplosionProfile` and the voxel surface.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_parametric_explosion(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    profile: ExplosionProfile,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    camera_pos: Option<[f64; 3]>,
    wind_xz_raw: [f32; 2],
    lights: Option<&mut Sector0DynamicLights>,
    decals: Option<&mut Sector0DecalStore>,
) {
    spawn_parametric_explosion_with_yield(
        pool,
        pos,
        profile,
        columns,
        blocks,
        camera_pos,
        wind_xz_raw,
        lights,
        decals,
        None,
    );
}

/// Dedicated heavy MLRS rocket detonation (`ExplosionProfile::HeavyRocket`):
/// layered incandescent core flash, turbulent long-burning orange-red fireball billows,
/// brief warm-amber shock flash (no pale-blue Wilson dome), directional dark soil/debris
/// ejection, bright spark showers, short 0.65-2.0 s soot/dust/under-lit accents (no duplicate
/// long-lived 2D smoke billboards on top of server volumetric blast smoke), and crater embers.
#[allow(clippy::too_many_arguments)]
fn spawn_heavy_rocket_explosion(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    params: ExplosionParams,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    camera_pos: Option<[f64; 3]>,
    wind_xz: [f32; 2],
    lights: Option<&mut Sector0DynamicLights>,
    decals: Option<&mut Sector0DecalStore>,
    yield_tnt_kg: Option<f32>,
) {
    let surface = classify_surface(columns, blocks, pos);
    let spec = SurfaceImpactTable::lookup(surface);
    let tnt = yield_tnt_kg
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(23.0);
    let is_himars_tier = tnt >= 14.0;
    let y_scale = if is_himars_tier {
        (tnt / 16.0).clamp(1.15, 1.55)
    } else {
        (tnt / 6.4).clamp(0.85, 1.12)
    };
    let s = (1.65 * y_scale).clamp(1.35, 2.55);

    // --- 1. Layered incandescent flash core + turbulent orange-red fireball billows (0.68..1.32 s) ---
    let flash_layers: [(f64, f32, f32, [f32; 3], f32, f32); 3] = [
        (0.75, 2.35 * y_scale, 18.0 * y_scale, [7.4, 5.8, 3.4], 0.98, 0.13),
        (1.20, 1.95 * y_scale, 11.4 * y_scale, [5.6, 2.75, 0.66], 0.96, 0.28),
        (1.70, 1.60 * y_scale, 6.2 * y_scale, [3.9, 1.32, 0.22], 0.94, 0.45),
    ];
    let layer_cnt = if is_himars_tier { 3 } else { 2 };
    for &(y_off, size, grow, col, alpha, life) in flash_layers.iter().take(layer_cnt) {
        let rot = pool.next_rand() * std::f32::consts::TAU;
        pool.push(Particle {
            pos_world: [pos[0], pos[1] + y_off * f64::from(y_scale), pos[2]],
            vel: [wind_xz[0] * 0.15, 1.8 * y_scale, wind_xz[1] * 0.15],
            size,
            grow_rate: grow,
            color_hdr: col,
            alpha,
            kind: ParticleKind::Fireball,
            rot_rad: rot,
            gravity: -0.9,
            drag: 3.2,
            age: 0.0,
            lifetime: life,
            soft_fade: 0.65,
        });
    }

    let base_az = pool.next_rand() * std::f32::consts::TAU;
    if !is_himars_tier {
        for cluster in 0..4 {
            let c_az = base_az + (cluster as f32) * std::f32::consts::FRAC_PI_2 + pool.rand_signed() * 0.24;
            let cx = c_az.cos() * 1.15 * y_scale;
            let cz = c_az.sin() * 1.15 * y_scale;
            for j in 0..4 {
                let lift = (2.8 + j as f32 * 1.7 + pool.next_rand() * 2.6) * y_scale;
                let swirl = c_az + (j as f32 - 1.5) * 0.35;
                let rot = pool.next_rand() * std::f32::consts::TAU;
                let col = match j {
                    0 => [4.2, 1.75, 0.30],
                    1 => [3.4, 1.15, 0.18],
                    _ => [2.65, 0.72, 0.10],
                };
                let part = Particle {
                    pos_world: [
                        pos[0] + f64::from(cx + pool.rand_signed() * 0.55),
                        pos[1] + 0.55 + f64::from(j as f32 * 0.58),
                        pos[2] + f64::from(cz + pool.rand_signed() * 0.55),
                    ],
                    vel: [
                        swirl.cos() * (2.8 + pool.next_rand() * 2.6) + wind_xz[0] * 0.25,
                        lift,
                        swirl.sin() * (2.8 + pool.next_rand() * 2.6) + wind_xz[1] * 0.25,
                    ],
                    size: (0.88 + pool.next_rand() * 0.48) * y_scale,
                    grow_rate: 2.35 * y_scale,
                    color_hdr: col,
                    alpha: 0.95,
                    kind: ParticleKind::Fireball,
                    rot_rad: rot,
                    gravity: -1.60,
                    drag: 1.75,
                    age: 0.0,
                    lifetime: 0.68 + pool.next_rand() * 0.48,
                    soft_fade: 0.80,
                };
                pool.push(part);
            }
        }
    } else {
        for i in 0..22 {
            let upper = i >= 13;
            let ang = base_az + (i as f32) * 0.68 + pool.rand_signed() * 0.32;
            let rad = if upper { 1.55 } else { 1.05 } * y_scale * (0.35 + pool.next_rand() * 0.75);
            let rot = pool.next_rand() * std::f32::consts::TAU;
            let col = if i < 7 {
                [4.6, 1.88, 0.34]
            } else if i < 15 {
                [3.55, 1.18, 0.18]
            } else {
                [2.75, 0.74, 0.10]
            };
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(ang.cos() * rad),
                    pos[1] + if upper { 2.5 } else { 0.85 } + f64::from(pool.next_rand() * 1.5 * y_scale),
                    pos[2] + f64::from(ang.sin() * rad),
                ],
                vel: [
                    ang.cos() * (2.6 + pool.next_rand() * 3.4) * y_scale + wind_xz[0] * 0.25,
                    (if upper { 5.8 } else { 3.6 } + pool.next_rand() * 4.8) * y_scale,
                    ang.sin() * (2.6 + pool.next_rand() * 3.4) * y_scale + wind_xz[1] * 0.25,
                ],
                size: (1.02 + pool.next_rand() * 0.56) * y_scale,
                grow_rate: 2.75 * y_scale,
                color_hdr: col,
                alpha: 0.96,
                kind: ParticleKind::Fireball,
                rot_rad: rot,
                gravity: -1.85,
                drag: 1.65,
                age: 0.0,
                lifetime: 0.78 + pool.next_rand() * 0.54,
                soft_fade: 0.85,
            };
            pool.push(part);
        }
    }

    // --- 2. Brief warm-amber shock flash (replaces pale-blue Wilson dome & blue-white ring) ---
    pool.push(Particle {
        pos_world: [pos[0], pos[1] + 0.65, pos[2]],
        vel: [0.0, 0.35 * y_scale, 0.0],
        size: 0.95 * y_scale,
        grow_rate: 22.0 * y_scale,
        color_hdr: [2.2, 1.35, 0.55],
        alpha: 0.30,
        kind: ParticleKind::ShockRing,
        rot_rad: 0.0,
        gravity: 0.0,
        drag: 0.0,
        age: 0.0,
        lifetime: 0.14,
        soft_fade: 0.85,
    });

    if let Some(lights) = lights {
        lights.push_transient(
            DynamicLightInput::point(
                [pos[0], pos[1] + 1.8 * f64::from(y_scale), pos[2]],
                (params.light_radius_m * y_scale.sqrt()).clamp(36.0, 72.0),
                [1.0, 0.88, 0.62],
                (params.light_intensity * 1.40 * y_scale.sqrt()).clamp(18.0, 38.0),
            ),
            0.16,
        );
        lights.push_transient(
            DynamicLightInput::point(
                [pos[0], pos[1] + 1.4 * f64::from(y_scale), pos[2]],
                (params.light_radius_m * 0.92).clamp(32.0, 62.0),
                params.light_color,
                (params.light_intensity * 0.88).clamp(12.0, 26.0),
            ),
            if is_himars_tier { 0.95 } else { 0.72 },
        );
    }
    if let Some(decals) = decals
        && surface != SurfaceMaterial::Water
    {
        decals.push_scorch(pos, (params.scorch_radius_m * y_scale.sqrt()).clamp(4.8, 8.5));
    }

    // --- 3. Crater voxel chips, directional dark soil/debris ejection, spray, ceiling crumble ---
    let sampled_blocks = match (columns, blocks) {
        (Some(cols), Some(blks)) => sample_crater_blocks(cols, blks, pos),
        _ => Vec::new(),
    };
    let primary_chip = sampled_blocks.first().copied();
    if surface != SurfaceMaterial::Water {
        spawn_crater_block_chips(pool, pos, params, spec, &sampled_blocks);
        // High-arcing directional dark soil/debris plumes bursting out of the crater rim.
        let debris_cnt = if is_himars_tier { 18 } else { 12 };
        let dark_soil = [
            (spec.clod_tint[0] * 0.65).clamp(0.03, 0.92),
            (spec.clod_tint[1] * 0.65).clamp(0.03, 0.92),
            (spec.clod_tint[2] * 0.65).clamp(0.03, 0.95),
        ];
        for i in 0..debris_cnt {
            let jet = (i % 4) as f32;
            let az = base_az + jet * std::f32::consts::FRAC_PI_2 + pool.rand_signed() * 0.34;
            let out_spd = (3.4 + pool.next_rand() * 6.8) * y_scale;
            let up_spd = (8.0 + pool.next_rand() * 9.5) * y_scale;
            let shade = 0.78 + pool.next_rand() * 0.36;
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(az.cos() * 0.55 * y_scale),
                    pos[1] + 0.35 + f64::from(pool.next_rand() * 0.45),
                    pos[2] + f64::from(az.sin() * 0.55 * y_scale),
                ],
                vel: [
                    az.cos() * out_spd + wind_xz[0] * 0.20,
                    up_spd,
                    az.sin() * out_spd + wind_xz[1] * 0.20,
                ],
                size: (0.085 + pool.next_rand() * 0.095) * y_scale.sqrt(),
                grow_rate: 0.0,
                color_hdr: [
                    (dark_soil[0] * shade).clamp(0.02, 0.95),
                    (dark_soil[1] * shade).clamp(0.02, 0.95),
                    (dark_soil[2] * shade).clamp(0.02, 0.98),
                ],
                alpha: 1.0,
                kind: ParticleKind::VoxelClod,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: spec.clod_gravity,
                drag: 0.22,
                age: 0.0,
                lifetime: 1.15 + pool.next_rand() * 1.05,
                soft_fade: 0.0,
            };
            pool.push(part);
        }
    }
    spawn_surface_spray_burst(pool, pos, params, spec, wind_xz);
    spawn_indoor_ceiling_crumble(pool, pos, params, columns, blocks, camera_pos);

    // --- 4. Short 0.65..2.0 s soot, dust-skirt & fire-lit core accents (volumetric smoke owns the column) ---
    let soot_mix = [
        (spec.dust_tint[0] * 0.42 + 0.048).clamp(0.03, 0.95),
        (spec.dust_tint[1] * 0.42 + 0.042).clamp(0.03, 0.95),
        (spec.dust_tint[2] * 0.42 + 0.038).clamp(0.03, 0.98),
    ];
    let soot_cnt = if is_himars_tier { 8 } else { 6 };
    for i in 0..soot_cnt {
        let az = base_az + (i as f32 / soot_cnt as f32) * std::f32::consts::TAU + pool.rand_signed() * 0.25;
        let var = 0.74 + pool.next_rand() * 0.42;
        let out_spd = (2.2 + pool.next_rand() * 2.8) * y_scale;
        let up_spd = (7.2 + pool.next_rand() * 6.5) * y_scale;
        let part = Particle {
            pos_world: [
                pos[0] + f64::from(az.cos() * 0.85 * y_scale),
                pos[1] + 0.45 + f64::from(pool.next_rand() * 1.2 * y_scale),
                pos[2] + f64::from(az.sin() * 0.85 * y_scale),
            ],
            vel: [
                az.cos() * out_spd + wind_xz[0] * 0.35,
                up_spd,
                az.sin() * out_spd + wind_xz[1] * 0.35,
            ],
            size: (0.72 + pool.next_rand() * 0.36) * y_scale,
            grow_rate: 1.15 * y_scale,
            color_hdr: [
                (soot_mix[0] * var).clamp(0.03, 1.0),
                (soot_mix[1] * var).clamp(0.03, 1.0),
                (soot_mix[2] * var).clamp(0.03, 1.02),
            ],
            alpha: 0.78,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: if spec.water_geyser { 3.4 } else { 2.4 },
            drag: 1.35,
            age: 0.0,
            lifetime: 0.85 + pool.next_rand() * 0.95,
            soft_fade: 0.50,
        };
        pool.push(part);
    }

    let skirt_cnt = if is_himars_tier { 8 } else { 6 };
    for k in 0..skirt_cnt {
        let ang = (k as f32 / skirt_cnt as f32) * std::f32::consts::TAU + pool.rand_signed() * 0.22;
        let spd = (7.6 + pool.next_rand() * 5.2) * y_scale;
        let var = 0.82 + pool.next_rand() * 0.34;
        let part = Particle {
            pos_world: [
                pos[0] + f64::from(ang.cos() * 1.05 * y_scale),
                pos[1] + 0.32 + f64::from(pool.next_rand() * 0.28),
                pos[2] + f64::from(ang.sin() * 1.05 * y_scale),
            ],
            vel: [
                ang.cos() * spd + wind_xz[0] * 0.40,
                0.70 + pool.next_rand() * 0.95,
                ang.sin() * spd + wind_xz[1] * 0.40,
            ],
            size: (0.65 + pool.next_rand() * 0.32) * y_scale,
            grow_rate: 1.25 * y_scale,
            color_hdr: [
                (spec.dust_tint[0] * var).clamp(0.04, 1.05),
                (spec.dust_tint[1] * var).clamp(0.04, 1.05),
                (spec.dust_tint[2] * var).clamp(0.04, 1.08),
            ],
            alpha: 0.68,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 0.35,
            drag: 2.55,
            age: 0.0,
            lifetime: 0.85 + pool.next_rand() * 1.10,
            soft_fade: 0.45,
        };
        pool.push(part);
    }

    let warm_accent_cnt = if is_himars_tier { 6 } else { 4 };
    for i in 0..warm_accent_cnt {
        let ang = (i as f32 / warm_accent_cnt as f32) * std::f32::consts::TAU + base_az * 0.5;
        let rad = (0.85 + pool.next_rand() * 0.90) * y_scale;
        let col = if surface == SurfaceMaterial::Water {
            spec.smoke_tint
        } else {
            [1.68, 0.56, 0.12]
        };
        let part = Particle {
            pos_world: [
                pos[0] + f64::from(ang.cos() * rad),
                pos[1] + 0.95 + f64::from(pool.next_rand() * 1.15 * y_scale),
                pos[2] + f64::from(ang.sin() * rad),
            ],
            vel: [
                ang.cos() * (1.4 + pool.next_rand() * 1.6) * y_scale + wind_xz[0] * 0.45,
                (3.4 + pool.next_rand() * 3.0) * y_scale,
                ang.sin() * (1.4 + pool.next_rand() * 1.6) * y_scale + wind_xz[1] * 0.45,
            ],
            size: (0.85 + pool.next_rand() * 0.35) * y_scale,
            grow_rate: 1.25 * y_scale,
            color_hdr: col,
            alpha: 0.74,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 0.15,
            drag: 1.30,
            age: 0.0,
            lifetime: 0.65 + pool.next_rand() * 1.15,
            soft_fade: 0.55,
        };
        pool.push(part);
    }

    // --- 5. Bright incandescent spark streaks, ricocheting fragments, debris rain & crater embers ---
    let burst_sparks = if is_himars_tier { 18 } else { 12 };
    for _ in 0..burst_sparks {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let spd = (11.0 + pool.next_rand() * 13.0) * s.sqrt();
        let up_v = (5.5 + pool.next_rand() * 10.5) * s.sqrt();
        let part = Particle {
            pos_world: [pos[0], pos[1] + 0.55, pos[2]],
            vel: [ang.cos() * spd, up_v, ang.sin() * spd],
            size: 0.068 + pool.next_rand() * 0.048,
            grow_rate: 0.0,
            color_hdr: [4.6, 2.55, 0.72],
            alpha: 0.98,
            kind: ParticleKind::Spark,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 11.5,
            drag: 0.48,
            age: 0.0,
            lifetime: 0.35 + pool.next_rand() * 0.50,
            soft_fade: 0.10,
        };
        pool.push(part);
    }

    let spark_cnt = ((params.spark_count as f32 * spec.spark_mult).round() as usize).clamp(10, 64);
    let spark_hdr = [
        spec.spark_color_hdr[0] * 1.22,
        spec.spark_color_hdr[1] * 1.15,
        spec.spark_color_hdr[2] * 1.08,
    ];
    for _ in 0..spark_cnt {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let spd = (7.0 + pool.next_rand() * 13.5) * s.sqrt();
        let up_v = (4.8 + pool.next_rand() * 9.5) * s.sqrt();
        let spark = RicochetSpark {
            pos_world: [pos[0], pos[1] + 0.45, pos[2]],
            vel: [ang.cos() * spd, up_v, ang.sin() * spd],
            size: 0.10 + pool.next_rand() * 0.09,
            color_hdr: spark_hdr,
            alpha: 0.97,
            gravity: 13.5,
            drag: 0.38,
            age: 0.0,
            lifetime: 0.65 + pool.next_rand() * 1.35,
            bounces_left: 2,
        };
        pool.push_ricochet_spark(spark);
    }

    pool.push_debris_rain(DebrisRainEmitter {
        origin: pos,
        radius_m: (params.debris_rain_radius_m * y_scale.sqrt()).clamp(9.0, 20.0),
        delay_s: params.debris_rain_delay_s,
        elapsed_s: 0.0,
        duration_s: params.debris_rain_duration_s,
        accum_s: 0.0,
        interval_s: (0.09 / y_scale.sqrt()).clamp(0.05, 0.095),
        surface,
        clod_tint: spec.clod_tint,
        dust_tint: spec.dust_tint,
        chip_block_state: primary_chip.map(|(_, st, _)| st),
        chip_fallback_rgb: primary_chip.map_or(spec.clod_tint, |(_, _, rgb)| rgb),
    });

    // Server volumetric blast smoke owns the lingering rocket smoke column; keep embers only.
    pool.push_crater_ember(CraterEmberEmitter {
        origin: pos,
        radius_m: (params.scorch_radius_m * 0.70 * y_scale.sqrt()).clamp(2.4, 5.8),
        elapsed_s: 0.0,
        duration_s: if is_himars_tier {
            params.ember_duration_s
        } else {
            (params.ember_duration_s * 0.82).max(7.5)
        },
        accum_s: 0.0,
        interval_s: 0.12,
        surface,
        smoke_tint: spec.smoke_tint,
        smoke_lift: params.smoke_lift * 0.56,
        is_cookoff: is_himars_tier,
        emit_smoke: false,
    });
}

/// Spawns a complete 4-phase parametric explosion with optional authoritative TNT yield (kg)
/// for tier-specific scaling (e.g. 6.4 kg Grad 4-cluster vs 23 kg HIMARS 2-cap mushroom).
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_parametric_explosion_with_yield(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    profile: ExplosionProfile,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    camera_pos: Option<[f64; 3]>,
    wind_xz_raw: [f32; 2],
    lights: Option<&mut Sector0DynamicLights>,
    decals: Option<&mut Sector0DecalStore>,
    yield_tnt_kg: Option<f32>,
) {
    if !pos.iter().all(|v| v.is_finite()) {
        return;
    }
    let wind_xz = [
        if wind_xz_raw[0].is_finite() {
            wind_xz_raw[0].clamp(-8.0, 8.0)
        } else {
            0.0
        },
        if wind_xz_raw[1].is_finite() {
            wind_xz_raw[1].clamp(-8.0, 8.0)
        } else {
            0.0
        },
    ];
    let params = profile.params();
    if profile == ExplosionProfile::HeavyRocket {
        spawn_heavy_rocket_explosion(
            pool,
            pos,
            params,
            columns,
            blocks,
            camera_pos,
            wind_xz,
            lights,
            decals,
            yield_tnt_kg,
        );
        return;
    }
    let surface = classify_surface(columns, blocks, pos);
    let spec = SurfaceImpactTable::lookup(surface);
    let s = (params.flash_radius_m / 2.2).clamp(0.58, 2.25);
    let is_cookoff = profile == ExplosionProfile::Cookoff;
    let is_heavy_warhead = matches!(
        profile,
        ExplosionProfile::He125 | ExplosionProfile::Arty152 | ExplosionProfile::Cookoff
    );
    let has_volumetric_blast_smoke = matches!(
        profile,
        ExplosionProfile::HeatFpv | ExplosionProfile::He125 | ExplosionProfile::Arty152
    );

    // --- Phase 1: White-hot flash core, turbulent orange-red fireball billows, warm-amber shock flash ---
    let fi = params.flash_intensity;
    let flash = Particle {
        pos_world: [pos[0], pos[1] + 0.55, pos[2]],
        vel: [0.0, 0.55, 0.0],
        size: params.flash_radius_m * 0.58,
        grow_rate: params.flash_radius_m * 4.2,
        color_hdr: [
            (3.6 * fi).clamp(2.4, 7.5),
            (3.0 * fi).clamp(1.9, 6.2),
            (1.9 * fi).clamp(1.0, 4.0),
        ],
        alpha: 0.96,
        kind: ParticleKind::Fireball,
        rot_rad: pool.next_rand() * std::f32::consts::TAU,
        gravity: 0.0,
        drag: 4.5,
        age: 0.0,
        lifetime: 0.12,
        soft_fade: 0.55,
    };
    pool.push(flash);
    if is_heavy_warhead {
        let rot = pool.next_rand() * std::f32::consts::TAU;
        pool.push(Particle {
            pos_world: [pos[0], pos[1] + 0.90, pos[2]],
            vel: [wind_xz[0] * 0.15, 1.35 * s, wind_xz[1] * 0.15],
            size: params.flash_radius_m * 0.44,
            grow_rate: params.flash_radius_m * 2.6,
            color_hdr: [4.6, 2.25, 0.52],
            alpha: 0.94,
            kind: ParticleKind::Fireball,
            rot_rad: rot,
            gravity: -0.9,
            drag: 3.1,
            age: 0.0,
            lifetime: 0.26,
            soft_fade: 0.68,
        });
    }

    let fb_count = params.fireball_count + if is_heavy_warhead { 4 } else { 2 };
    let fb_base_az = pool.next_rand() * std::f32::consts::TAU;
    for i in 0..fb_count {
        let ang = fb_base_az + (i as f32 / fb_count.max(1) as f32) * std::f32::consts::TAU + pool.rand_signed() * 0.35;
        let spread = (0.35 + pool.next_rand() * 0.52) * s;
        let lift = if is_cookoff {
            3.8
        } else if is_heavy_warhead {
            2.8
        } else {
            1.8
        };
        let fb_life = if is_heavy_warhead {
            0.68 + pool.next_rand() * 0.56
        } else if profile == ExplosionProfile::HeatFpv {
            0.50 + pool.next_rand() * 0.38
        } else {
            0.36 + pool.next_rand() * 0.26
        };
        let col = if is_cookoff {
            if i % 2 == 0 { [4.1, 1.50, 0.24] } else { [3.1, 0.88, 0.14] }
        } else if i % 3 == 0 {
            [3.85, 1.55, 0.28]
        } else if i % 3 == 1 {
            [3.25, 1.08, 0.18]
        } else {
            [2.65, 0.72, 0.12]
        };
        let part = Particle {
            pos_world: [
                pos[0] + f64::from(ang.cos() * spread),
                pos[1] + 0.45 + f64::from(pool.next_rand() * spread * 1.15),
                pos[2] + f64::from(ang.sin() * spread),
            ],
            vel: [
                ang.cos() * (1.8 + pool.next_rand() * 2.4) * s + wind_xz[0] * 0.25,
                lift + pool.next_rand() * 3.8 * s,
                ang.sin() * (1.8 + pool.next_rand() * 2.4) * s + wind_xz[1] * 0.25,
            ],
            size: (0.48 + pool.next_rand() * 0.28) * s,
            grow_rate: 1.75 * s,
            color_hdr: col,
            alpha: 0.94,
            kind: ParticleKind::Fireball,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: if is_heavy_warhead { -1.55 } else { -1.05 },
            drag: if is_heavy_warhead { 1.75 } else { 2.05 },
            age: 0.0,
            lifetime: fb_life,
            soft_fade: 0.78,
        };
        pool.push(part);
    }

    // Brief warm-amber shock flash (muted alpha & short lifetime, zero blue halo).
    pool.push(Particle {
        pos_world: [pos[0], pos[1] + 0.42, pos[2]],
        vel: [0.0, 0.12, 0.0],
        size: 0.48 * s,
        grow_rate: (params.shock_radius_m * 2.35).clamp(5.0, 22.0),
        color_hdr: [2.2, 1.35, 0.55],
        alpha: 0.30,
        kind: ParticleKind::ShockRing,
        rot_rad: 0.0,
        gravity: 0.0,
        drag: 0.0,
        age: 0.0,
        lifetime: 0.15,
        soft_fade: 0.80,
    });

    if let Some(lights) = lights {
        // Peak white-hot flash (0..0.12 s) followed by warm fireball glow.
        lights.push_transient(
            DynamicLightInput::point(
                [pos[0], pos[1] + 1.35, pos[2]],
                params.light_radius_m.clamp(14.0, 56.0),
                [1.0, 0.88, 0.62],
                (params.light_intensity * 1.35).clamp(5.0, 28.0),
            ),
            0.12,
        );
        lights.push_transient(
            DynamicLightInput::point(
                [pos[0], pos[1] + 1.15, pos[2]],
                (params.light_radius_m * 0.85).clamp(12.0, 48.0),
                params.light_color,
                (params.light_intensity * 0.78).clamp(3.5, 18.0),
            ),
            if is_cookoff {
                0.85
            } else if is_heavy_warhead {
                0.68
            } else {
                0.42
            },
        );
    }
    if let Some(decals) = decals
        && surface != SurfaceMaterial::Water
    {
        decals.push_scorch(pos, params.scorch_radius_m.clamp(0.8, 6.5));
    }

    // --- Phase 2: Crater voxel block chips, directional dark soil/debris, surface spray, ceiling crumble ---
    let sampled_blocks = match (columns, blocks) {
        (Some(cols), Some(blks)) => sample_crater_blocks(cols, blks, pos),
        _ => Vec::new(),
    };
    let primary_chip = sampled_blocks.first().copied();
    if surface != SurfaceMaterial::Water {
        spawn_crater_block_chips(pool, pos, params, spec, &sampled_blocks);
        // Directional dark soil/debris ejection cone bursting out of the crater.
        let debris_cnt = if is_heavy_warhead { 12 } else { 6 };
        let dark_soil = [
            (spec.clod_tint[0] * 0.72).clamp(0.03, 0.92),
            (spec.clod_tint[1] * 0.72).clamp(0.03, 0.92),
            (spec.clod_tint[2] * 0.72).clamp(0.03, 0.95),
        ];
        for i in 0..debris_cnt {
            let az = fb_base_az + (i as f32 / debris_cnt as f32) * std::f32::consts::TAU + pool.rand_signed() * 0.30;
            let out_spd = (2.6 + pool.next_rand() * 5.2) * s.sqrt();
            let up_spd = (5.5 + pool.next_rand() * 7.5) * s.sqrt();
            let shade = 0.78 + pool.next_rand() * 0.34;
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(az.cos() * 0.35 * s),
                    pos[1] + 0.28 + f64::from(pool.next_rand() * 0.25),
                    pos[2] + f64::from(az.sin() * 0.35 * s),
                ],
                vel: [
                    az.cos() * out_spd + wind_xz[0] * 0.20,
                    up_spd,
                    az.sin() * out_spd + wind_xz[1] * 0.20,
                ],
                size: (0.068 + pool.next_rand() * 0.065) * s.sqrt().clamp(0.85, 1.45),
                grow_rate: 0.0,
                color_hdr: [
                    (dark_soil[0] * shade).clamp(0.02, 0.95),
                    (dark_soil[1] * shade).clamp(0.02, 0.95),
                    (dark_soil[2] * shade).clamp(0.02, 0.98),
                ],
                alpha: 1.0,
                kind: ParticleKind::VoxelClod,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: spec.clod_gravity,
                drag: 0.24,
                age: 0.0,
                lifetime: 1.00 + pool.next_rand() * 0.90,
                soft_fade: 0.0,
            };
            pool.push(part);
        }
    }
    spawn_surface_spray_burst(pool, pos, params, spec, wind_xz);
    spawn_indoor_ceiling_crumble(pool, pos, params, columns, blocks, camera_pos);

    // Surface-tinted vertical ejecta column (short accent when server volumetric smoke is active).
    let ejecta_cnt = if has_volumetric_blast_smoke {
        params.ejecta_count.min(10)
    } else {
        params.ejecta_count
    };
    for _ in 0..ejecta_cnt {
        let var = 0.78 + pool.next_rand() * 0.44;
        let part = Particle {
            pos_world: [
                pos[0] + f64::from(pool.rand_signed() * 0.62 * s),
                pos[1] + 0.30,
                pos[2] + f64::from(pool.rand_signed() * 0.62 * s),
            ],
            vel: [
                pool.rand_signed() * 3.0 * s + wind_xz[0] * 0.35,
                (5.0 + pool.next_rand() * 5.2) * s.sqrt(),
                pool.rand_signed() * 3.0 * s + wind_xz[1] * 0.35,
            ],
            size: (0.54 + pool.next_rand() * 0.42) * s,
            grow_rate: 1.15 * s,
            color_hdr: [
                (spec.dust_tint[0] * var).clamp(0.03, 1.05),
                (spec.dust_tint[1] * var).clamp(0.03, 1.05),
                (spec.dust_tint[2] * var).clamp(0.03, 1.08),
            ],
            alpha: if spec.snow_plume { 0.84 } else { 0.82 },
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: if spec.water_geyser { 3.6 } else { 2.35 },
            drag: 1.25,
            age: 0.0,
            lifetime: if has_volumetric_blast_smoke {
                0.90 + pool.next_rand() * 1.10
            } else {
                1.8 + pool.next_rand() * 1.4
            },
            soft_fade: 0.42,
        };
        pool.push(part);
    }

    // Low-altitude radial blast dust skirt hugging terrain.
    let skirt_cnt = if has_volumetric_blast_smoke {
        params.skirt_count.min(10)
    } else {
        params.skirt_count
    };
    for k in 0..skirt_cnt {
        let ang = (k as f32 / skirt_cnt.max(1) as f32) * std::f32::consts::TAU
            + pool.rand_signed() * 0.25;
        let spd = (3.4 + pool.next_rand() * 3.8) * s.sqrt();
        let var = 0.80 + pool.next_rand() * 0.38;
        let part = Particle {
            pos_world: [
                pos[0] + f64::from(ang.cos() * 0.55 * s),
                pos[1] + 0.32 + f64::from(pool.next_rand() * 0.32),
                pos[2] + f64::from(ang.sin() * 0.55 * s),
            ],
            vel: [
                ang.cos() * spd + wind_xz[0] * 0.45,
                0.52 + pool.next_rand() * 0.90,
                ang.sin() * spd + wind_xz[1] * 0.45,
            ],
            size: (0.58 + pool.next_rand() * 0.36) * s,
            grow_rate: 1.32 * s,
            color_hdr: [
                (spec.dust_tint[0] * var).clamp(0.04, 1.05),
                (spec.dust_tint[1] * var).clamp(0.04, 1.05),
                (spec.dust_tint[2] * var).clamp(0.04, 1.08),
            ],
            alpha: 0.72,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 0.26,
            drag: 2.25,
            age: 0.0,
            lifetime: if has_volumetric_blast_smoke {
                0.95 + pool.next_rand() * 1.15
            } else {
                2.6 + pool.next_rand() * 2.0
            },
            soft_fade: 0.38,
        };
        pool.push(part);
    }

    // --- Phase 3: Bright spark streaks, hot ricocheting spark-fragments + delayed DebrisRainEmitter ---
    let burst_sparks = if is_heavy_warhead { 10 } else { 5 };
    for _ in 0..burst_sparks {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let spd = (9.0 + pool.next_rand() * 11.0) * s.sqrt();
        let up_v = (4.5 + pool.next_rand() * 8.0) * s.sqrt();
        let part = Particle {
            pos_world: [pos[0], pos[1] + 0.40, pos[2]],
            vel: [ang.cos() * spd, up_v, ang.sin() * spd],
            size: 0.055 + pool.next_rand() * 0.040,
            grow_rate: 0.0,
            color_hdr: [4.4, 2.45, 0.68],
            alpha: 0.98,
            kind: ParticleKind::Spark,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 11.5,
            drag: 0.50,
            age: 0.0,
            lifetime: 0.30 + pool.next_rand() * 0.45,
            soft_fade: 0.08,
        };
        pool.push(part);
    }

    let spark_cnt = ((params.spark_count as f32 * spec.spark_mult).round() as usize).clamp(4, 56);
    let spark_hdr = [
        spec.spark_color_hdr[0] * 1.20,
        spec.spark_color_hdr[1] * 1.14,
        spec.spark_color_hdr[2] * 1.08,
    ];
    for _ in 0..spark_cnt {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let spd = (5.5 + pool.next_rand() * 10.5) * s.sqrt();
        let up_v = if is_cookoff {
            (6.5 + pool.next_rand() * 9.5) * s.sqrt()
        } else {
            (3.4 + pool.next_rand() * 6.8) * s.sqrt()
        };
        let spark = RicochetSpark {
            pos_world: [pos[0], pos[1] + 0.35, pos[2]],
            vel: [ang.cos() * spd, up_v, ang.sin() * spd],
            size: 0.09 + pool.next_rand() * 0.08,
            color_hdr: spark_hdr,
            alpha: 0.96,
            gravity: 13.5,
            drag: 0.42,
            age: 0.0,
            lifetime: 0.55 + pool.next_rand() * 1.15,
            bounces_left: 2,
        };
        pool.push_ricochet_spark(spark);
    }

    if params.debris_rain_duration_s > 0.05 {
        pool.push_debris_rain(DebrisRainEmitter {
            origin: pos,
            radius_m: params.debris_rain_radius_m,
            delay_s: params.debris_rain_delay_s,
            elapsed_s: 0.0,
            duration_s: params.debris_rain_duration_s,
            accum_s: 0.0,
            interval_s: (0.11 / s.sqrt()).clamp(0.055, 0.11),
            surface,
            clod_tint: spec.clod_tint,
            dust_tint: spec.dust_tint,
            chip_block_state: primary_chip.map(|(_, st, _)| st),
            chip_fallback_rgb: primary_chip.map_or(spec.clod_tint, |(_, _, rgb)| rgb),
        });
    }

    // --- Phase 4 (0.3..9.0 s): Wind-advected smoke plume with fireball underglow + CraterEmberEmitter ---
    // Heavy ordnance / UAV warheads (blast_power >= 3.0) already receive the server's 3D volumetric
    // blast-smoke column; skip duplicate rising 2D billboard smoke plumes so drones never show two smoke types.
    if !has_volumetric_blast_smoke {
        for i in 0..params.smoke_count {
            let var = 0.72 + pool.next_rand() * 0.52;
            let y_off = 0.65 + pool.next_rand() * 1.25 * s;
            // Lower-stem smoke born during the initial fireball flash picks up warm orange underglow.
            let underglow = if surface == SurfaceMaterial::Water {
                0.0
            } else {
                let low_frac = (1.0 - y_off / (2.2 * s).max(1.0)).clamp(0.0, 1.0);
                if i < params.smoke_count / 2 {
                    (0.28 + 0.36 * low_frac) * if is_cookoff { 1.35 } else { 1.0 }
                } else {
                    0.08 * low_frac
                }
            }
            .clamp(0.0, 0.72);
            let base_col = [
                (spec.smoke_tint[0] * var).clamp(0.04, 0.95),
                (spec.smoke_tint[1] * var).clamp(0.04, 0.95),
                (spec.smoke_tint[2] * var).clamp(0.04, 0.98),
            ];
            let col = [
                base_col[0] + (1.35 - base_col[0]) * underglow,
                base_col[1] + (0.46 - base_col[1]) * underglow,
                base_col[2] + (0.12 - base_col[2]) * underglow,
            ];
            let wind_gain = 0.65 + pool.next_rand() * 0.55;
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(pool.rand_signed() * 0.92 * s),
                    pos[1] + f64::from(y_off),
                    pos[2] + f64::from(pool.rand_signed() * 0.92 * s),
                ],
                vel: [
                    pool.rand_signed() * 1.45 * s + wind_xz[0] * wind_gain,
                    params.smoke_lift * (0.55 + pool.next_rand() * 0.75),
                    pool.rand_signed() * 1.45 * s + wind_xz[1] * wind_gain,
                ],
                size: (0.72 + pool.next_rand() * 0.50) * s,
                grow_rate: 1.42 * s,
                color_hdr: col,
                alpha: 0.86,
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: if spec.water_geyser { 0.45 } else { -0.34 },
                drag: 0.98,
                age: 0.0,
                lifetime: params.smoke_lifetime_s * (0.72 + pool.next_rand() * 0.55),
                soft_fade: 0.48,
            };
            pool.push(part);
        }
    }

    if params.ember_duration_s > 0.1 {
        pool.push_crater_ember(CraterEmberEmitter {
            origin: pos,
            radius_m: (params.scorch_radius_m * 0.65).clamp(0.8, 3.8),
            elapsed_s: 0.0,
            duration_s: params.ember_duration_s,
            accum_s: 0.0,
            interval_s: if is_cookoff { 0.11 } else { 0.16 },
            surface,
            smoke_tint: spec.smoke_tint,
            smoke_lift: params.smoke_lift * 0.52,
            is_cookoff,
            emit_smoke: !has_volumetric_blast_smoke,
        });
    }
}

/// Steps Phase 3 ricocheting spark-fragments with voxel solid-collision reflection (up to 2 bounces).
pub(crate) fn step_ricochet_sparks(
    sparks: &mut Vec<RicochetSpark>,
    dt: f32,
    is_solid: &impl Fn(IVec3) -> bool,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    sparks.retain_mut(|s| {
        s.age += dt;
        if s.age >= s.lifetime {
            return false;
        }
        let damp = (1.0 - s.drag * dt).clamp(0.1, 1.0);
        s.vel[0] *= damp;
        s.vel[1] = (s.vel[1] - s.gravity * dt) * damp;
        s.vel[2] *= damp;

        let px = s.pos_world[0];
        let py = s.pos_world[1];
        let pz = s.pos_world[2];
        let nx = px + f64::from(s.vel[0] * dt);
        let ny = py + f64::from(s.vel[1] * dt);
        let nz = pz + f64::from(s.vel[2] * dt);
        let next_cell = IVec3::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32);

        if is_solid(next_cell) {
            if s.bounces_left == 0 {
                return false;
            }
            s.bounces_left -= 1;
            let cur_x = px.floor() as i32;
            let cur_y = py.floor() as i32;
            let cur_z = pz.floor() as i32;
            let hit_x = next_cell.x != cur_x && is_solid(IVec3::new(next_cell.x, cur_y, cur_z));
            let hit_y = next_cell.y != cur_y && is_solid(IVec3::new(cur_x, next_cell.y, cur_z));
            let hit_z = next_cell.z != cur_z && is_solid(IVec3::new(cur_x, cur_y, next_cell.z));
            const RESTITUTION: f32 = 0.48;
            const TANGENT_DAMP: f32 = 0.74;
            if hit_x || hit_y || hit_z {
                if hit_x {
                    s.vel[0] = -s.vel[0] * RESTITUTION;
                } else {
                    s.vel[0] *= TANGENT_DAMP;
                }
                if hit_y {
                    s.vel[1] = -s.vel[1] * RESTITUTION;
                } else {
                    s.vel[1] *= TANGENT_DAMP;
                }
                if hit_z {
                    s.vel[2] = -s.vel[2] * RESTITUTION;
                } else {
                    s.vel[2] *= TANGENT_DAMP;
                }
            } else {
                s.vel[0] = -s.vel[0] * RESTITUTION;
                s.vel[1] = s.vel[1].abs().max(1.2) * RESTITUTION;
                s.vel[2] = -s.vel[2] * RESTITUTION;
            }
            s.pos_world = [
                if hit_x { px } else { nx },
                if hit_y {
                    if s.vel[1] > 0.0 {
                        f64::from(next_cell.y + 1) + 0.04
                    } else {
                        py
                    }
                } else {
                    ny
                },
                if hit_z { pz } else { nz },
            ];
            s.color_hdr[0] *= 0.92;
            s.color_hdr[1] *= 0.80;
            s.color_hdr[2] *= 0.68;
        } else {
            s.pos_world = [nx, ny, nz];
        }
        true
    });
}

/// Steps all active `DebrisRainEmitter` and `CraterEmberEmitter` instances on `pool`,
/// respecting particle/chip budgets and expiring finished emitters cleanly.
pub(crate) fn step_blast_emitters(pool: &mut Sector0VfxPool, dt: f32, wind_xz_raw: [f32; 2]) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    let wind_xz = [
        if wind_xz_raw[0].is_finite() {
            wind_xz_raw[0].clamp(-8.0, 8.0)
        } else {
            0.0
        },
        if wind_xz_raw[1].is_finite() {
            wind_xz_raw[1].clamp(-8.0, 8.0)
        } else {
            0.0
        },
    ];

    // 1. Delayed Phase 3 DebrisRainEmitter (0.5..2.6 s).
    struct RainDropJob {
        origin: [f64; 3],
        radius_m: f32,
        surface: SurfaceMaterial,
        clod_tint: [f32; 3],
        dust_tint: [f32; 3],
        chip_block_state: Option<u16>,
        chip_fallback_rgb: [f32; 3],
        fade: f32,
    }
    let mut rain_jobs: Vec<RainDropJob> = Vec::new();
    pool.debris_rains.retain_mut(|em| {
        em.elapsed_s += dt;
        let end_s = em.delay_s + em.duration_s;
        if em.elapsed_s >= end_s {
            return false;
        }
        if em.elapsed_s < em.delay_s {
            return true;
        }
        em.accum_s += dt;
        let interval = em.interval_s.max(0.04);
        let mut ticks = 0u8;
        while em.accum_s >= interval && ticks < 3 {
            em.accum_s -= interval;
            ticks += 1;
            let active_frac = ((em.elapsed_s - em.delay_s) / em.duration_s.max(0.1)).clamp(0.0, 1.0);
            rain_jobs.push(RainDropJob {
                origin: em.origin,
                radius_m: em.radius_m,
                surface: em.surface,
                clod_tint: em.clod_tint,
                dust_tint: em.dust_tint,
                chip_block_state: em.chip_block_state,
                chip_fallback_rgb: em.chip_fallback_rgb,
                fade: 1.0 - active_frac * 0.55,
            });
        }
        true
    });

    for job in rain_jobs {
        if pool.particles.len() + 2 >= MAX_PARTICLES {
            break;
        }
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let dist = job.radius_m * (0.20 + pool.next_rand() * 0.85);
        let drop_pos = [
            job.origin[0] + f64::from(ang.cos() * dist + wind_xz[0] * 0.55),
            job.origin[1] + f64::from(4.5 + pool.next_rand() * 6.5),
            job.origin[2] + f64::from(ang.sin() * dist + wind_xz[1] * 0.55),
        ];
        match job.surface {
            SurfaceMaterial::Water => {
                let part = Particle {
                    pos_world: drop_pos,
                    vel: [
                        wind_xz[0] * 0.45 + pool.rand_signed() * 0.6,
                        -(3.6 + pool.next_rand() * 3.8),
                        wind_xz[1] * 0.45 + pool.rand_signed() * 0.6,
                    ],
                    size: 0.09 + pool.next_rand() * 0.06,
                    grow_rate: 0.02,
                    color_hdr: job.clod_tint,
                    alpha: (0.82 * job.fade).clamp(0.2, 0.88),
                    kind: ParticleKind::Splash,
                    rot_rad: 0.0,
                    gravity: 11.5,
                    drag: 0.35,
                    age: 0.0,
                    lifetime: 0.95 + pool.next_rand() * 0.55,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
            SurfaceMaterial::Snow => {
                let part = Particle {
                    pos_world: drop_pos,
                    vel: [
                        wind_xz[0] * 0.75 + pool.rand_signed() * 0.9,
                        -(2.2 + pool.next_rand() * 2.4),
                        wind_xz[1] * 0.75 + pool.rand_signed() * 0.9,
                    ],
                    size: 0.030 + pool.next_rand() * 0.024,
                    grow_rate: 0.0,
                    color_hdr: job.clod_tint,
                    alpha: (0.88 * job.fade).clamp(0.25, 0.92),
                    kind: ParticleKind::Snow,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 4.5,
                    drag: 0.9,
                    age: 0.0,
                    lifetime: 1.25 + pool.next_rand() * 0.75,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
            _ => {
                if let Some(state_u16) = job.chip_block_state
                    && pool.block_chips.len() + 1 < MAX_BLOCK_CHIPS
                    && pool.next_rand() < 0.45
                {
                    let chip = BlockChipParticle {
                        pos_world: drop_pos,
                        vel: [
                            wind_xz[0] * 0.35 + pool.rand_signed() * 0.9,
                            -(3.4 + pool.next_rand() * 4.2),
                            wind_xz[1] * 0.35 + pool.rand_signed() * 0.9,
                        ],
                        size: 0.042 + pool.next_rand() * 0.036,
                        block_state: state_u16,
                        uv_crop: [pool.next_rand() * 0.75, pool.next_rand() * 0.75],
                        fallback_rgb: job.chip_fallback_rgb,
                        gravity: 15.5,
                        drag: 0.25,
                        age: 0.0,
                        lifetime: 1.15 + pool.next_rand() * 0.65,
                    };
                    pool.push_block_chip(chip);
                } else {
                    let part = Particle {
                        pos_world: drop_pos,
                        vel: [
                            wind_xz[0] * 0.35 + pool.rand_signed() * 0.9,
                            -(3.6 + pool.next_rand() * 4.4),
                            wind_xz[1] * 0.35 + pool.rand_signed() * 0.9,
                        ],
                        size: 0.052 + pool.next_rand() * 0.048,
                        grow_rate: 0.0,
                        color_hdr: job.clod_tint,
                        alpha: 1.0,
                        kind: ParticleKind::VoxelClod,
                        rot_rad: pool.next_rand() * std::f32::consts::TAU,
                        gravity: 16.5,
                        drag: 0.22,
                        age: 0.0,
                        lifetime: 1.15 + pool.next_rand() * 0.70,
                        soft_fade: 0.0,
                    };
                    pool.push(part);
                }
                if pool.next_rand() < 0.32 {
                    let part = Particle {
                        pos_world: drop_pos,
                        vel: [
                            wind_xz[0] * 0.65 + pool.rand_signed() * 0.5,
                            -(1.4 + pool.next_rand() * 1.5),
                            wind_xz[1] * 0.65 + pool.rand_signed() * 0.5,
                        ],
                        size: 0.20 + pool.next_rand() * 0.14,
                        grow_rate: 0.35,
                        color_hdr: job.dust_tint,
                        alpha: (0.34 * job.fade).clamp(0.10, 0.42),
                        kind: ParticleKind::Smoke,
                        rot_rad: pool.next_rand() * std::f32::consts::TAU,
                        gravity: 1.2,
                        drag: 1.4,
                        age: 0.0,
                        lifetime: 0.95 + pool.next_rand() * 0.55,
                        soft_fade: 0.45,
                    };
                    pool.push(part);
                }
            }
        }
    }

    // 2. Phase 4 CraterEmberEmitter (warm underlit smoke during 0..1.4 s, rising embers + wisps to 3.5..9.0 s).
    struct EmberJob {
        origin: [f64; 3],
        radius_m: f32,
        elapsed_s: f32,
        fade: f32,
        surface: SurfaceMaterial,
        smoke_tint: [f32; 3],
        smoke_lift: f32,
        is_cookoff: bool,
        emit_smoke: bool,
    }
    let mut ember_jobs: Vec<EmberJob> = Vec::new();
    pool.crater_embers.retain_mut(|em| {
        em.elapsed_s += dt;
        if em.elapsed_s >= em.duration_s {
            return false;
        }
        em.accum_s += dt;
        let interval = em.interval_s.max(0.06);
        let mut ticks = 0u8;
        while em.accum_s >= interval && ticks < 2 {
            em.accum_s -= interval;
            ticks += 1;
            let frac = (em.elapsed_s / em.duration_s.max(0.1)).clamp(0.0, 1.0);
            ember_jobs.push(EmberJob {
                origin: em.origin,
                radius_m: em.radius_m,
                elapsed_s: em.elapsed_s,
                fade: (1.0 - frac).clamp(0.08, 1.0),
                surface: em.surface,
                smoke_tint: em.smoke_tint,
                smoke_lift: em.smoke_lift,
                is_cookoff: em.is_cookoff,
                emit_smoke: em.emit_smoke,
            });
        }
        true
    });

    for job in ember_jobs {
        if pool.particles.len() + 3 >= MAX_PARTICLES {
            break;
        }
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let r = job.radius_m * pool.next_rand().sqrt();
        let emit_pos = [
            job.origin[0] + f64::from(ang.cos() * r),
            job.origin[1] + 0.18 + f64::from(pool.next_rand() * 0.22),
            job.origin[2] + f64::from(ang.sin() * r),
        ];

        // Rising glowing ember from crater floor (suppressed on open water).
        if job.surface != SurfaceMaterial::Water {
            let ember_cnt = if job.is_cookoff { 2 } else { 1 };
            for _ in 0..ember_cnt {
                let part = Particle {
                    pos_world: emit_pos,
                    vel: [
                        wind_xz[0] * 0.72 + pool.rand_signed() * 0.55,
                        0.85 + pool.next_rand() * 1.45,
                        wind_xz[1] * 0.72 + pool.rand_signed() * 0.55,
                    ],
                    size: 0.028 + pool.next_rand() * 0.026,
                    grow_rate: 0.0,
                    color_hdr: [
                        3.1 * (0.65 + 0.35 * job.fade),
                        1.08 * (0.55 + 0.45 * job.fade),
                        0.20,
                    ],
                    alpha: (0.92 * job.fade).clamp(0.15, 0.94),
                    kind: ParticleKind::Spark,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.58,
                    drag: 0.85,
                    age: 0.0,
                    lifetime: 1.1 + pool.next_rand() * 1.2,
                    soft_fade: 0.05,
                };
                pool.push(part);
            }
        }

        if job.emit_smoke {
            // Wispy dark crater smoke advected by wind; smoke born within first 1.4 s keeps warm fireball underglow.
            let underglow = if job.surface == SurfaceMaterial::Water {
                0.0
            } else {
                ((1.0 - job.elapsed_s / 1.4).clamp(0.0, 1.0)) * if job.is_cookoff { 0.65 } else { 0.48 }
            };
            let smoke_col = [
                job.smoke_tint[0] + (1.40 - job.smoke_tint[0]) * underglow,
                job.smoke_tint[1] + (0.48 - job.smoke_tint[1]) * underglow,
                job.smoke_tint[2] + (0.14 - job.smoke_tint[2]) * underglow,
            ];
            let part = Particle {
                pos_world: [emit_pos[0], emit_pos[1] + 0.14, emit_pos[2]],
                vel: [
                    wind_xz[0] * (0.75 + pool.next_rand() * 0.40) + pool.rand_signed() * 0.35,
                    (0.75 + job.smoke_lift * 0.35) * (0.75 + pool.next_rand() * 0.45),
                    wind_xz[1] * (0.75 + pool.next_rand() * 0.40) + pool.rand_signed() * 0.35,
                ],
                size: 0.28 + pool.next_rand() * 0.22,
                grow_rate: 0.58,
                color_hdr: smoke_col,
                alpha: (0.46 * job.fade).clamp(0.08, 0.52),
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: -0.26,
                drag: 1.15,
                age: 0.0,
                lifetime: 2.2 + pool.next_rand() * 1.8,
                soft_fade: 0.55,
            };
            pool.push(part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_protocol::messages::BLAST_SOURCE_EXPLOSION;

    #[test]
    fn explosion_profiles_scale_monotonically_with_finite_parameters() {
        let all = ExplosionProfile::ALL.map(ExplosionProfile::params);
        for (idx, p) in all.iter().enumerate() {
            assert!(p.flash_intensity.is_finite() && p.flash_intensity > 0.0);
            assert!(p.flash_radius_m.is_finite() && p.flash_radius_m > 0.0);
            assert!(p.smoke_lift.is_finite() && p.smoke_lift > 0.0);
            assert!(p.smoke_lifetime_s.is_finite() && p.smoke_lifetime_s > 0.0);
            assert!(p.debris_rain_delay_s.is_finite() && p.debris_rain_delay_s >= 0.4);
            assert!(p.debris_rain_duration_s.is_finite() && p.debris_rain_duration_s > 0.0);
            assert!(p.ember_duration_s.is_finite() && (3.5..=12.0).contains(&p.ember_duration_s));
            assert!(p.light_intensity.is_finite() && p.light_intensity > 0.0);
            assert!(p.light_radius_m.is_finite() && p.light_radius_m > 0.0);
            assert!(p.light_color.iter().all(|c| c.is_finite() && *c >= 0.0));
            if idx > 0 {
                let prev = all[idx - 1];
                // Thermal/fire/spark/ember/light metrics scale monotonically across all 5 variants.
                assert!(p.flash_intensity > prev.flash_intensity);
                assert!(p.flash_radius_m > prev.flash_radius_m);
                assert!(p.spark_count > prev.spark_count);
                assert!(p.smoke_count > prev.smoke_count);
                assert!(p.smoke_lift > prev.smoke_lift);
                assert!(p.ember_duration_s > prev.ember_duration_s);
                assert!(p.light_intensity > prev.light_intensity);
                assert!(p.light_radius_m > prev.light_radius_m);
            }
        }
        // Crater excavation metrics scale strictly monotonically across ordnance tiers Frag..Arty152.
        for i in 1..4 {
            assert!(all[i].chip_count > all[i - 1].chip_count);
            assert!(all[i].debris_rain_duration_s > all[i - 1].debris_rain_duration_s);
            assert!(all[i].scorch_radius_m > all[i - 1].scorch_radius_m);
        }

        // Verify from_blast and from_radius classifiers map representative payloads cleanly.
        assert_eq!(
            ExplosionProfile::from_blast(0.20, BLAST_SOURCE_GRENADE_BLAST),
            ExplosionProfile::Frag
        );
        assert_eq!(
            ExplosionProfile::from_blast(1.2, BLAST_SOURCE_EXPLOSION),
            ExplosionProfile::HeatFpv
        );
        assert_eq!(
            ExplosionProfile::from_blast(4.0, BLAST_SOURCE_EXPLOSION),
            ExplosionProfile::He125
        );
        assert_eq!(
            ExplosionProfile::from_blast(8.5, BLAST_SOURCE_EXPLOSION),
            ExplosionProfile::Arty152
        );
        assert_eq!(
            ExplosionProfile::from_blast(23.0, BLAST_SOURCE_EXPLOSION),
            ExplosionProfile::HeavyRocket
        );
        assert_eq!(
            ExplosionProfile::from_blast(1.0, BLAST_SOURCE_SHAHED_DETONATION),
            ExplosionProfile::Arty152
        );
        assert_eq!(
            ExplosionProfile::from_blast(f32::NAN, BLAST_SOURCE_EXPLOSION),
            ExplosionProfile::Frag
        );
        assert_eq!(ExplosionProfile::from_radius(3.2), ExplosionProfile::Frag);
        assert_eq!(ExplosionProfile::from_radius(5.4), ExplosionProfile::HeatFpv);
        assert_eq!(ExplosionProfile::from_radius(7.2), ExplosionProfile::He125);
        assert_eq!(ExplosionProfile::from_radius(11.5), ExplosionProfile::Arty152);
    }

    #[test]
    fn surface_impact_table_distinguishes_all_six_surfaces() {
        let specs = SurfaceMaterial::ALL.map(SurfaceImpactTable::lookup);
        for spec in specs {
            assert!(spec.dust_tint.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(spec.smoke_tint.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(spec.clod_tint.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(spec.spark_mult.is_finite() && spec.spark_mult > 0.0);
        }
        let dirt = SurfaceImpactTable::lookup(SurfaceMaterial::Dirt);
        let stone = SurfaceImpactTable::lookup(SurfaceMaterial::Stone);
        let wood = SurfaceImpactTable::lookup(SurfaceMaterial::Wood);
        let metal = SurfaceImpactTable::lookup(SurfaceMaterial::Metal);
        let water = SurfaceImpactTable::lookup(SurfaceMaterial::Water);
        let snow = SurfaceImpactTable::lookup(SurfaceMaterial::Snow);

        assert!(water.water_geyser && !snow.water_geyser && !dirt.water_geyser && !wood.water_geyser);
        assert!(snow.snow_plume && !water.snow_plume && !stone.snow_plume);
        assert!(metal.spark_mult > stone.spark_mult && metal.spark_mult >= 2.0);
        assert!(metal.spark_color_hdr[0] > dirt.spark_color_hdr[0]);
        // All 6 dust tints are distinct.
        for i in 0..specs.len() {
            for j in (i + 1)..specs.len() {
                assert_ne!(
                    specs[i].dust_tint, specs[j].dust_tint,
                    "surfaces {:?} and {:?} must have distinct dust tints",
                    SurfaceMaterial::ALL[i],
                    SurfaceMaterial::ALL[j]
                );
            }
        }
    }

    #[test]
    fn debris_rain_and_crater_ember_emitters_tick_cap_and_expire_cleanly() {
        let mut pool = Sector0VfxPool::default();
        let wind = sample_wind_xz(12.0, 0.2, 0.1);
        assert!(wind[0] > 0.0 && wind[1] > 0.0);

        spawn_parametric_explosion(
            &mut pool,
            [0.0, 64.0, 0.0],
            ExplosionProfile::He125,
            None,
            None,
            None,
            wind,
            None,
            None,
        );
        assert_eq!(pool.debris_rains.len(), 1);
        assert_eq!(pool.crater_embers.len(), 1);
        assert!(!pool.ricochet_sparks.is_empty());

        // Before 0.5 s delay: debris rain stays armed without expiring; crater embers start ticking.
        pool.particles.clear();
        for _ in 0..4 {
            pool.step_with_wind(0.1, wind, |_| false);
        }
        assert_eq!(pool.debris_rains.len(), 1);
        assert_eq!(pool.crater_embers.len(), 1);

        // During 0.5..2.3 s: debris rain spawns falling clods and expires after ~2.25 s.
        let mut saw_clod = false;
        for _ in 0..25 {
            pool.step_with_wind(0.1, wind, |_| false);
            if pool
                .particles
                .iter()
                .any(|p| p.kind == ParticleKind::VoxelClod && p.vel[1] < -2.0)
            {
                saw_clod = true;
            }
            assert!(pool.particles.len() <= MAX_PARTICLES);
        }
        assert!(saw_clod, "DebrisRainEmitter should spawn falling debris clods");
        assert!(
            pool.debris_rains.is_empty(),
            "DebrisRainEmitter should expire cleanly after delay + duration"
        );
        assert_eq!(
            pool.crater_embers.len(),
            1,
            "CraterEmberEmitter should still be active at ~2.9 s"
        );

        // Step past 7.0 s total so CraterEmberEmitter expires cleanly to zero.
        for _ in 0..50 {
            pool.step_with_wind(0.1, wind, |_| false);
            assert!(pool.particles.len() <= MAX_PARTICLES);
        }
        assert!(pool.crater_embers.is_empty());
    }

    #[test]
    fn ricochet_spark_bounces_twice_then_expires_on_third_impact() {
        let mut sparks = vec![RicochetSpark {
            pos_world: [0.5, 1.05, 0.5],
            vel: [2.0, -5.0, 0.0],
            size: 0.08,
            color_hdr: [3.5, 2.0, 0.6],
            alpha: 1.0,
            gravity: 12.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 5.0,
            bounces_left: 2,
        }];
        let floor = |cell: IVec3| cell.y <= 0;

        // First impact reflects velocity upward and decrements bounces_left to 1.
        step_ricochet_sparks(&mut sparks, 0.05, &floor);
        assert_eq!(sparks.len(), 1);
        assert_eq!(sparks[0].bounces_left, 1);
        assert!(sparks[0].vel[1] > 0.0, "expected upward reflection after bounce 1");

        // Step until 2nd bounce then 3rd hit expiry.
        let mut saw_zero_left = false;
        for _ in 0..80 {
            step_ricochet_sparks(&mut sparks, 0.05, &floor);
            if sparks.first().is_some_and(|s| s.bounces_left == 0) {
                saw_zero_left = true;
            }
            if sparks.is_empty() {
                break;
            }
        }
        assert!(saw_zero_left, "spark should reach bounces_left == 0 after 2nd bounce");
        assert!(sparks.is_empty(), "spark should expire cleanly on 3rd solid hit");
    }

    #[test]
    fn heavy_blast_profiles_skip_duplicate_rising_billboard_smoke_while_frag_keeps_it() {
        let wind = [1.0, 0.6];
        for heavy in [
            ExplosionProfile::HeatFpv,
            ExplosionProfile::He125,
            ExplosionProfile::Arty152,
        ] {
            let mut pool = Sector0VfxPool::default();
            spawn_parametric_explosion(
                &mut pool,
                [0.0, 64.0, 0.0],
                heavy,
                None,
                None,
                None,
                wind,
                None,
                None,
            );
            assert!(
                !pool
                    .particles
                    .iter()
                    .any(|p| p.kind == ParticleKind::Smoke && p.gravity < 0.0),
                "{heavy:?} uses volumetric server blast smoke and must not duplicate rising 2D smoke"
            );
            assert_eq!(pool.crater_embers.len(), 1);
            assert!(!pool.crater_embers[0].emit_smoke);
        }

        let mut frag_pool = Sector0VfxPool::default();
        spawn_parametric_explosion(
            &mut frag_pool,
            [0.0, 64.0, 0.0],
            ExplosionProfile::Frag,
            None,
            None,
            None,
            wind,
            None,
            None,
        );
        assert!(
            frag_pool
                .particles
                .iter()
                .any(|p| p.kind == ParticleKind::Smoke && p.gravity < 0.0),
            "Frag grenade has no server volumetric smoke cloud and must keep rising 2D smoke"
        );
        assert!(frag_pool.crater_embers[0].emit_smoke);
    }

    #[test]
    fn heavy_rocket_rework_mutes_wilson_dome_beefs_fireball_and_avoids_smoke_flood() {
        assert_eq!(MAX_BLAST_EMITTERS, 64);
        let wind = [1.0, 0.6];
        for (yield_kg, min_fireballs) in [(6.4_f32, 16usize), (23.0_f32, 22usize)] {
            let mut pool = Sector0VfxPool::default();
            let mut lights = Sector0DynamicLights::default();
            spawn_parametric_explosion_with_yield(
                &mut pool,
                [0.0, 64.0, 0.0],
                ExplosionProfile::HeavyRocket,
                None,
                None,
                None,
                wind,
                Some(&mut lights),
                None,
                Some(yield_kg),
            );
            let shock_rings: Vec<&Particle> = pool
                .particles
                .iter()
                .filter(|p| p.kind == ParticleKind::ShockRing)
                .collect();
            assert_eq!(shock_rings.len(), 1, "expected single brief warm-amber shock flash");
            let sr = shock_rings[0];
            assert!(
                sr.color_hdr[0] > sr.color_hdr[1] && sr.color_hdr[1] > sr.color_hdr[2],
                "shock flash must be warm amber, not pale blue: {:?}",
                sr.color_hdr
            );
            assert!(sr.alpha <= 0.32, "shock flash alpha must stay <= 0.32, got {}", sr.alpha);
            assert!(sr.lifetime <= 0.16, "shock flash lifetime must stay <= 0.16 s, got {}", sr.lifetime);

            let smoke: Vec<&Particle> = pool
                .particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Smoke)
                .collect();
            assert!(
                smoke.len() <= 30,
                "yield {yield_kg} kg must not flood redundant 2D smoke billboards, got {}",
                smoke.len()
            );
            assert!(
                !smoke.iter().any(|p| p.color_hdr[2] > 1.0 || p.color_hdr[2] > p.color_hdr[0]),
                "must not emit pale-blue Wilson dome squares"
            );
            assert!(
                smoke.iter().all(|p| p.lifetime >= 0.5 && p.lifetime <= 2.2),
                "heavy rocket 2D smoke accents must stay short (0.5..=2.2 s)"
            );
            assert!(
                !smoke.iter().any(|p| p.gravity < 0.0),
                "heavy rocket must not spawn lingering rising 2D smoke columns over volumetric smoke"
            );

            let long_fireballs = pool
                .particles
                .iter()
                .filter(|p| {
                    p.kind == ParticleKind::Fireball
                        && p.lifetime >= 0.65
                        && p.lifetime <= 1.35
                })
                .count();
            assert!(
                long_fireballs >= min_fireballs,
                "yield {yield_kg} kg expected >= {min_fireballs} turbulent 0.65..1.35 s fireballs, got {long_fireballs}"
            );
            let clods = pool
                .particles
                .iter()
                .filter(|p| p.kind == ParticleKind::VoxelClod)
                .count();
            assert!(clods >= 12, "expected directional dark debris clods, got {clods}");
            assert!(
                pool.particles.iter().any(|p| p.kind == ParticleKind::Spark),
                "expected bright initial spark burst"
            );
            assert!(!pool.ricochet_sparks.is_empty());
            assert_eq!(pool.debris_rains.len(), 1);
            assert_eq!(pool.crater_embers.len(), 1);
            assert!(
                !pool.crater_embers[0].emit_smoke,
                "CraterEmberEmitter must disable 2D smoke when volumetric blast smoke is active"
            );
            assert_eq!(lights.transient_lights.len(), 2);
        }
    }

    #[test]
    fn parametric_explosions_beef_up_fireball_core_and_warm_amber_shock_flash() {
        let wind = [0.8, 0.4];
        for (profile, min_life, max_life) in [
            (ExplosionProfile::Frag, 0.35_f32, 0.65_f32),
            (ExplosionProfile::He125, 0.65_f32, 1.35_f32),
            (ExplosionProfile::Arty152, 0.65_f32, 1.35_f32),
        ] {
            let mut pool = Sector0VfxPool::default();
            spawn_parametric_explosion(
                &mut pool,
                [0.0, 64.0, 0.0],
                profile,
                None,
                None,
                None,
                wind,
                None,
                None,
            );
            let sr = pool
                .particles
                .iter()
                .find(|p| p.kind == ParticleKind::ShockRing)
                .expect("expected warm-amber shock flash");
            assert!(sr.color_hdr[0] > sr.color_hdr[1] && sr.color_hdr[1] > sr.color_hdr[2]);
            assert!(sr.alpha <= 0.32 && sr.lifetime <= 0.16);
            let billows = pool
                .particles
                .iter()
                .filter(|p| {
                    p.kind == ParticleKind::Fireball
                        && p.lifetime >= min_life
                        && p.lifetime <= max_life
                })
                .count();
            assert!(
                billows >= profile.params().fireball_count,
                "{profile:?}: expected >= {} flame billows in {min_life}..={max_life} s, got {billows}",
                profile.params().fireball_count
            );
            assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::VoxelClod));
            assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Spark));
        }
    }
}
