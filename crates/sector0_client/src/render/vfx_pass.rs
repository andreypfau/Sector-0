use std::collections::HashMap;

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::render_resource::PipelineCache;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::clock_sync::ClientGameTime;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_mesh::pack::{
    FACE_SPRITE, FACE_TINT, QUAD_FACE, QUAD_FACE_BASE, QUAD_X, QUAD_Y, QUAD_Z,
};
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{
    CameraOrigin, DEPTH_COMPARE, FrameView, Placement, Terrain, Upload, Uploads, WorldPass,
};
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::BlockPos;
use sector0_data::ModuleKind;
use sector0_data::vehicle::EngineKind;
use sector0_protocol::ServerMessage;
use sector0_protocol::messages::{
    BLAST_SOURCE_EXPLOSION, BLAST_SOURCE_GRENADE_BLAST, BLAST_SOURCE_SHAHED_DETONATION,
    FLAG_BLOWOUT_VENTING, FLAG_ENGINE_DISABLED, FLAG_ESS_ACTIVE, FLAG_FIRE_ACTIVE,
    FLAG_KNOCKED_OUT, FLAG_TURRET_DETACHED, ImpactKind, VehicleCueKind,
};
use sector0_weapons::VoxelMaterialClass;

use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::render::atmosphere::{LightningStrikeEvent, Sector0AtmosphereState};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::render::water_pass::run_water_pass;
use crate::tactical::physics::SecondaryPhysicsState;
use crate::vehicle::catalog::VehicleSpecCatalog;

pub mod explosion;
pub(crate) mod gunfire;
pub(crate) mod rain;

pub const MAX_PARTICLES: usize = 16_384;
pub const MAX_BLOCK_CHIPS: usize = 2_048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleKind {
    Smoke = 0,
    Fireball = 1,
    ShockRing = 2,
    Spark = 3,
    VoxelClod = 4,
    Tracer = 5,
    FlameJet = 6,
    Rain = 7,
    Splash = 8,
    Ripple = 9,
    Snow = 10,
    Lightning = 11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightningPattern {
    ForkedCrown,
    TwinStrike,
    SteppedWhip,
    SpiderAnvil,
    HeavyNeedle,
}

impl LightningPattern {
    pub const ALL: [Self; 5] = [
        Self::ForkedCrown,
        Self::TwinStrike,
        Self::SteppedWhip,
        Self::SpiderAnvil,
        Self::HeavyNeedle,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroundSprayKind {
    Dry,
    WetMud,
    Water,
    Snow,
}

#[must_use]
pub(crate) fn classify_surface_kind(
    is_water: bool,
    is_snowy: bool,
    wetness: f32,
    rain_level: f32,
    snow_cover: f32,
) -> GroundSprayKind {
    if is_water {
        GroundSprayKind::Water
    } else if is_snowy {
        GroundSprayKind::Snow
    } else if wetness > 0.28 || (rain_level > 0.25 && snow_cover < 0.35) {
        GroundSprayKind::WetMud
    } else {
        GroundSprayKind::Dry
    }
}

fn sample_ground_spray(
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    pos: [f64; 3],
    wetness: f32,
    rain_level: f32,
    snow_cover: f32,
) -> GroundSprayKind {
    let mut is_water = false;
    let mut is_snowy = false;
    if let (Some(columns), Some(blocks)) = (columns, blocks) {
        let bx = pos[0].floor() as i32;
        let bz = pos[2].floor() as i32;
        let y_probes = [
            (pos[1] + 0.12).floor() as i32,
            (pos[1] - 0.16).floor() as i32,
            (pos[1] - 0.62).floor() as i32,
        ];
        for by in y_probes {
            let Ok(id) = columns.block(BlockPos::new(bx, by, bz)) else {
                continue;
            };
            let state = blocks.state(id);
            if state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id()) {
                is_water = true;
                break;
            }
            if rain::is_snowy_block(blocks, id).0 {
                is_snowy = true;
            }
        }
    }
    classify_surface_kind(is_water, is_snowy, wetness, rain_level, snow_cover)
}

#[derive(Clone, Debug)]
pub struct Particle {
    pub pos_world: [f64; 3],
    pub vel: [f32; 3],
    pub size: f32,
    pub grow_rate: f32,
    pub color_hdr: [f32; 3],
    pub alpha: f32,
    pub kind: ParticleKind,
    pub rot_rad: f32,
    pub gravity: f32,
    pub drag: f32,
    pub age: f32,
    pub lifetime: f32,
    pub soft_fade: f32,
}

pub use super::smoke::ActiveSmokeCloud;

#[derive(Clone, Debug, Default)]
pub struct VehicleVfxTrack {
    pub prev_rpm: f32,
    pub prev_vy: f32,
    pub exhaust_accum_s: f32,
    pub track_accum_s: f32,
    pub fire_accum_s: f32,
    pub wheel_cursor: usize,
    pub mg_heat_01: f32,
}

#[derive(Clone, Debug)]
pub struct BoreWispEmitter {
    pub pos_world: [f64; 3],
    pub dir: [f32; 3],
    pub remaining_s: f32,
    pub total_s: f32,
    pub accum_s: f32,
    pub is_cannon: bool,
}

#[derive(Clone, Debug)]
pub struct BlockChipParticle {
    pub pos_world: [f64; 3],
    pub vel: [f32; 3],
    pub size: f32,
    pub block_state: u16,
    pub uv_crop: [f32; 2],
    pub fallback_rgb: [f32; 3],
    pub gravity: f32,
    pub drag: f32,
    pub age: f32,
    pub lifetime: f32,
}

#[derive(Resource, Default, Debug)]
pub struct Sector0VfxPool {
    pub particles: Vec<Particle>,
    pub block_chips: Vec<BlockChipParticle>,
    pub smoke_clouds: Vec<ActiveSmokeCloud>,
    pub(crate) cloud_stamp: (u32, Option<u32>),
    pub bore_wisps: Vec<BoreWispEmitter>,
    pub ricochet_sparks: Vec<explosion::RicochetSpark>,
    pub debris_rains: Vec<explosion::DebrisRainEmitter>,
    pub crater_embers: Vec<explosion::CraterEmberEmitter>,
    pub vehicle_tracks: HashMap<u32, VehicleVfxTrack>,
    pub shooter_heat: HashMap<u32, f32>,
    pub vehicle_fire_accum_s: f32,
    pub projectile_trail_accum_s: f32,
    pub(crate) last_wind_xz: [f32; 2],
    pub(crate) last_camera_pos: Option<[f64; 3]>,
    pub(crate) recent_voxel_blasts: Vec<([f64; 3], f32)>,
    lightning_seq: u32,
    rng_state: u64,
}

impl Sector0VfxPool {
    fn apply_cloud_frame(
        &mut self,
        generation: u32,
        snapshot: Option<&sector0_protocol::EnvironmentSnapshot>,
    ) {
        // The network may already have the next sample while QA observes the
        // previous render frame. Label the data when we actually consume it.
        let stamp = (generation, snapshot.map(|frame| frame.sequence));
        if self.cloud_stamp == stamp {
            return;
        }
        if let Some(frame) = snapshot {
            // Reconcile existing clouds in-place by cloud_id to avoid 5 Hz visual stutter
            // while restoring cleanly on reconnect / join.
            let mut prev = std::mem::take(&mut self.smoke_clouds);
            for cloud in &frame.clouds {
                if let Some(idx) = prev
                    .iter()
                    .position(|c| c.cloud_id() == cloud.event.cloud_id)
                {
                    let mut existing = prev.swap_remove(idx);
                    existing.reconcile(cloud);
                    self.smoke_clouds.push(existing);
                } else {
                    self.smoke_clouds.push(ActiveSmokeCloud::from_snapshot(cloud));
                }
            }
        } else {
            self.smoke_clouds.clear();
        }
        self.cloud_stamp = stamp;
    }

    pub(crate) fn next_rand(&mut self) -> f32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.rng_state >> 40) as f32) / ((1u32 << 24) as f32)
    }

    pub(crate) fn rand_signed(&mut self) -> f32 {
        self.next_rand() * 2.0 - 1.0
    }

    pub fn push_block_chip(&mut self, chip: BlockChipParticle) {
        if !chip.pos_world.iter().all(|v| v.is_finite())
            || !chip.vel.iter().all(|v| v.is_finite())
            || !chip.size.is_finite()
            || !chip.lifetime.is_finite()
            || chip.lifetime <= 0.0
        {
            return;
        }
        if self.block_chips.len() >= MAX_BLOCK_CHIPS {
            self.block_chips.swap_remove(0);
        }
        self.block_chips.push(chip);
    }

    pub fn push(&mut self, p: Particle) {
        if !p.pos_world.iter().all(|v| v.is_finite())
            || !p.vel.iter().all(|v| v.is_finite())
            || !p.size.is_finite()
            || !p.lifetime.is_finite()
            || p.lifetime <= 0.0
        {
            return;
        }
        if self.particles.len() >= MAX_PARTICLES {
            self.particles.swap_remove(0);
        }
        self.particles.push(p);
    }

    pub fn push_ricochet_spark(&mut self, spark: explosion::RicochetSpark) {
        if !spark.pos_world.iter().all(|v| v.is_finite())
            || !spark.vel.iter().all(|v| v.is_finite())
            || !spark.size.is_finite()
            || !spark.lifetime.is_finite()
            || spark.lifetime <= 0.0
        {
            return;
        }
        if self.ricochet_sparks.len() >= explosion::MAX_RICOCHET_SPARKS {
            self.ricochet_sparks.swap_remove(0);
        }
        self.ricochet_sparks.push(spark);
    }

    pub fn push_debris_rain(&mut self, emitter: explosion::DebrisRainEmitter) {
        if !emitter.origin.iter().all(|v| v.is_finite())
            || !emitter.radius_m.is_finite()
            || !emitter.duration_s.is_finite()
            || emitter.duration_s <= 0.0
        {
            return;
        }
        if self.debris_rains.len() >= explosion::MAX_BLAST_EMITTERS {
            self.debris_rains.remove(0);
        }
        self.debris_rains.push(emitter);
    }

    pub fn push_crater_ember(&mut self, emitter: explosion::CraterEmberEmitter) {
        if !emitter.origin.iter().all(|v| v.is_finite())
            || !emitter.radius_m.is_finite()
            || !emitter.duration_s.is_finite()
            || emitter.duration_s <= 0.0
        {
            return;
        }
        if self.crater_embers.len() >= explosion::MAX_BLAST_EMITTERS {
            self.crater_embers.remove(0);
        }
        self.crater_embers.push(emitter);
    }

    pub(crate) fn record_voxel_blast(&mut self, pos: [f64; 3]) {
        if !pos.iter().all(|v| v.is_finite()) {
            return;
        }
        if self.recent_voxel_blasts.len() >= 16 {
            self.recent_voxel_blasts.remove(0);
        }
        self.recent_voxel_blasts.push((pos, 0.0));
    }

    #[must_use]
    pub(crate) fn has_recent_voxel_blast(&self, pos: [f64; 3], tol_m: f64) -> bool {
        if !pos.iter().all(|v| v.is_finite()) || !tol_m.is_finite() {
            return false;
        }
        let tol2 = tol_m * tol_m;
        self.recent_voxel_blasts.iter().any(|(prev, _)| {
            let dx = prev[0] - pos[0];
            let dy = prev[1] - pos[1];
            let dz = prev[2] - pos[2];
            dx * dx + dy * dy + dz * dz <= tol2
        })
    }

    fn upsert_small_arms_bore_wisp(&mut self, pos_world: [f64; 3], dir: [f32; 3], duration_s: f32) {
        if !pos_world.iter().all(|v| v.is_finite()) || !duration_s.is_finite() || duration_s <= 0.0
        {
            return;
        }
        if let Some(existing) = self.bore_wisps.iter_mut().find(|bw| {
            !bw.is_cannon && {
                let dx = bw.pos_world[0] - pos_world[0];
                let dy = bw.pos_world[1] - pos_world[1];
                let dz = bw.pos_world[2] - pos_world[2];
                dx * dx + dy * dy + dz * dz <= 1.44
            }
        }) {
            existing.pos_world = pos_world;
            existing.dir = dir;
            existing.remaining_s = existing.remaining_s.max(duration_s);
            existing.total_s = existing.total_s.max(duration_s);
            return;
        }
        if self.bore_wisps.len() >= 32 {
            self.bore_wisps.remove(0);
        }
        self.bore_wisps.push(BoreWispEmitter {
            pos_world,
            dir,
            remaining_s: duration_s,
            total_s: duration_s,
            accum_s: 0.0,
            is_cannon: false,
        });
    }

    /// Accumulates per-shooter small-arms barrel heat and activates lingering `BoreWispEmitter`
    /// wisps from muzzle (and breech on hot barrels) once `heat > 0.22`.
    pub fn record_small_arms_shot_heat(
        &mut self,
        shooter_entity_id: u32,
        muzzle_world: [f64; 3],
        dir_raw: [f32; 3],
        weapon_kind: u8,
        suppressed: bool,
    ) -> f32 {
        if !muzzle_world.iter().all(|v| v.is_finite()) {
            return 0.0;
        }
        let dir_v = if dir_raw.iter().all(|v| v.is_finite()) {
            Vec3::from_array(dir_raw).normalize_or(Vec3::NEG_Z)
        } else {
            Vec3::NEG_Z
        };
        let base_delta = match weapon_kind {
            2 => 0.13,  // AWM .338
            3 => 0.11,  // SVDS 7.62x54R
            6 => 0.12,  // Shotgun 12g
            5 => 0.10,  // Deagle .50 AE
            4 => 0.055, // Glock-17 9mm
            _ => 0.075, // AK-12 / M4A1
        };
        let heat_delta = base_delta * if suppressed { 1.25 } else { 1.0 };
        if self.shooter_heat.len() >= 256 && !self.shooter_heat.contains_key(&shooter_entity_id) {
            self.shooter_heat.retain(|_, h| *h > 0.05);
        }
        let entry = self.shooter_heat.entry(shooter_entity_id).or_insert(0.0);
        let prev = if entry.is_finite() { *entry } else { 0.0 };
        let heat = (prev + heat_delta).clamp(0.0, 1.0);
        *entry = heat;

        if heat > 0.22 {
            let duration_s = (0.95 + heat * 1.85).clamp(0.95, 2.80);
            self.upsert_small_arms_bore_wisp(muzzle_world, dir_v.to_array(), duration_s);
            if heat > 0.45 {
                let breech_pos = [
                    muzzle_world[0] - f64::from(dir_v.x * 0.36),
                    muzzle_world[1] - f64::from(dir_v.y * 0.36) + 0.03,
                    muzzle_world[2] - f64::from(dir_v.z * 0.36),
                ];
                let breech_dir = Vec3::new(0.0, 1.0, 0.0).to_array();
                self.upsert_small_arms_bore_wisp(breech_pos, breech_dir, duration_s * 0.65);
            }
        }
        heat
    }

    /// Emits a low-lying radial muzzle-blast dust/snow/water spray when firing prone or close to
    /// the ground (`origin.y - ground_y <= 0.85 m`).
    pub(crate) fn spawn_prone_muzzle_dust(
        &mut self,
        muzzle: [f64; 3],
        dir_raw: [f32; 3],
        ground_y: f64,
        surface: gunfire::ImpactSurface,
        weapon_kind: u8,
        suppressed: bool,
    ) {
        if !muzzle.iter().all(|v| v.is_finite()) || !ground_y.is_finite() {
            return;
        }
        let height_m = muzzle[1] - ground_y;
        if !(-0.25..=0.85).contains(&height_m) {
            return;
        }
        let dir = if dir_raw.iter().all(|v| v.is_finite()) {
            Vec3::from_array(dir_raw).normalize_or(Vec3::NEG_Z)
        } else {
            Vec3::NEG_Z
        };
        let horiz = Vec3::new(dir.x, 0.0, dir.z).normalize_or(Vec3::NEG_Z);
        let right = horiz.cross(Vec3::Y).normalize_or(Vec3::X);

        let closeness = (1.0 - (height_m.max(0.0) / 0.85) as f32).clamp(0.28, 1.0);
        let cal_scale: f32 = match weapon_kind {
            2 => 1.35,
            3 | 5 | 6 => 1.15,
            4 => 0.68,
            _ => 0.95,
        };
        let supp_mult = if suppressed { 0.38 } else { 1.0 };
        let strength = (closeness * cal_scale * supp_mult).clamp(0.18, 1.45);

        let (dust_col, clod_col) = match surface {
            gunfire::ImpactSurface::Snow => ([0.90, 0.95, 1.02], [0.95, 0.98, 1.04]),
            gunfire::ImpactSurface::Water => ([0.70, 0.85, 0.98], [0.76, 0.90, 1.00]),
            gunfire::ImpactSurface::WetMud => ([0.22, 0.19, 0.16], [0.14, 0.12, 0.09]),
            gunfire::ImpactSurface::StoneConcrete => ([0.50, 0.49, 0.46], [0.40, 0.39, 0.37]),
            gunfire::ImpactSurface::Wood => ([0.44, 0.34, 0.22], [0.34, 0.23, 0.12]),
            gunfire::ImpactSurface::Metal => ([0.46, 0.48, 0.50], [0.36, 0.38, 0.40]),
            gunfire::ImpactSurface::Foliage => ([0.28, 0.38, 0.18], [0.18, 0.34, 0.12]),
            gunfire::ImpactSurface::DirtDry => ([0.34, 0.27, 0.19], [0.20, 0.15, 0.10]),
        };

        let cx = muzzle[0] + f64::from(horiz.x * 0.32);
        let cz = muzzle[2] + f64::from(horiz.z * 0.32);
        let gy = ground_y + 0.06;
        let puff_cnt: usize = if suppressed { 3 } else { 6 };

        for i in 0..puff_cnt {
            let frac = (i as f32 + 0.5) / puff_cnt as f32;
            let fan = (frac - 0.5) * 2.4 + self.rand_signed() * 0.25;
            let out = (horiz * 0.72 + right * fan.sin() * 0.95).normalize_or(horiz);
            let spd = (1.9 + self.next_rand() * 2.1) * strength;
            let part = Particle {
                pos_world: [
                    cx + f64::from(out.x * 0.18),
                    gy,
                    cz + f64::from(out.z * 0.18),
                ],
                vel: [
                    out.x * spd,
                    (0.28 + self.next_rand() * 0.45) * strength,
                    out.z * spd,
                ],
                size: (0.11 + self.next_rand() * 0.07) * strength.sqrt(),
                grow_rate: 0.42 * strength.sqrt(),
                color_hdr: dust_col,
                alpha: (0.48 * strength).clamp(0.14, 0.60),
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: if surface == gunfire::ImpactSurface::Water {
                    1.2
                } else {
                    0.12
                },
                drag: 2.75,
                age: 0.0,
                lifetime: 0.45 + self.next_rand() * 0.45,
                soft_fade: 0.48,
            };
            self.push(part);
        }

        match surface {
            gunfire::ImpactSurface::Snow => {
                let cnt = if suppressed { 2 } else { 5 };
                for _ in 0..cnt {
                    let out = (horiz * 0.75 + right * self.rand_signed() * 1.15).normalize_or(horiz);
                    let spd = (2.1 + self.next_rand() * 2.4) * strength;
                    let part = Particle {
                        pos_world: [cx, gy + 0.02, cz],
                        vel: [out.x * spd, 0.85 + self.next_rand() * 1.35, out.z * spd],
                        size: 0.022 + self.next_rand() * 0.016,
                        grow_rate: 0.0,
                        color_hdr: clod_col,
                        alpha: 0.88,
                        kind: ParticleKind::Snow,
                        rot_rad: self.next_rand() * std::f32::consts::TAU,
                        gravity: 4.5,
                        drag: 1.2,
                        age: 0.0,
                        lifetime: 0.55 + self.next_rand() * 0.35,
                        soft_fade: 0.0,
                    };
                    self.push(part);
                }
            }
            gunfire::ImpactSurface::Water => {
                let cnt = if suppressed { 2 } else { 5 };
                for _ in 0..cnt {
                    let out = (horiz * 0.75 + right * self.rand_signed() * 1.10).normalize_or(horiz);
                    let spd = (2.0 + self.next_rand() * 2.2) * strength;
                    let part = Particle {
                        pos_world: [cx, gy + 0.02, cz],
                        vel: [out.x * spd, 1.2 + self.next_rand() * 1.6, out.z * spd],
                        size: 0.075 + self.next_rand() * 0.045,
                        grow_rate: 0.06,
                        color_hdr: clod_col,
                        alpha: 0.82,
                        kind: ParticleKind::Splash,
                        rot_rad: 0.0,
                        gravity: 9.8,
                        drag: 0.65,
                        age: 0.0,
                        lifetime: 0.38 + self.next_rand() * 0.24,
                        soft_fade: 0.0,
                    };
                    self.push(part);
                }
                self.push(Particle {
                    pos_world: [cx, ground_y + 0.03, cz],
                    vel: [0.0; 3],
                    size: 0.18 * strength.sqrt(),
                    grow_rate: 1.45 * strength.sqrt(),
                    color_hdr: [0.76, 0.90, 1.0],
                    alpha: 0.62,
                    kind: ParticleKind::Ripple,
                    rot_rad: 0.0,
                    gravity: 0.0,
                    drag: 0.0,
                    age: 0.0,
                    lifetime: 0.42,
                    soft_fade: 0.0,
                });
            }
            _ => {
                let cnt = if suppressed { 1 } else { 3 };
                for _ in 0..cnt {
                    let out = (horiz * 0.75 + right * self.rand_signed() * 1.05).normalize_or(horiz);
                    let spd = (1.8 + self.next_rand() * 2.2) * strength;
                    let part = Particle {
                        pos_world: [cx, gy + 0.02, cz],
                        vel: [out.x * spd, 0.85 + self.next_rand() * 1.25, out.z * spd],
                        size: 0.032 + self.next_rand() * 0.024,
                        grow_rate: 0.0,
                        color_hdr: clod_col,
                        alpha: 1.0,
                        kind: ParticleKind::VoxelClod,
                        rot_rad: self.next_rand() * std::f32::consts::TAU,
                        gravity: 14.5,
                        drag: 0.4,
                        age: 0.0,
                        lifetime: 0.48 + self.next_rand() * 0.34,
                        soft_fade: 0.0,
                    };
                    self.push(part);
                }
            }
        }
    }

    /// Spawns close-range wall impact dust and real textured `BlockChipParticle` chips when a
    /// round hits a nearby surface (`<= 3.5 m` from the player).
    pub fn spawn_close_wall_dust(
        &mut self,
        pos: [f64; 3],
        normal: [f32; 3],
        material_class: u8,
        columns: Option<&ColumnStore>,
        blocks: Option<&Blocks>,
    ) {
        if !pos.iter().all(|v| v.is_finite()) || material_class == 8 {
            return;
        }
        let n = if normal.iter().all(|v| v.is_finite()) {
            Vec3::from_array(normal).normalize_or(Vec3::Y)
        } else {
            Vec3::Y
        };
        let up_ref = if n.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
        let t1 = n.cross(up_ref).normalize_or(Vec3::X);
        let t2 = n.cross(t1).normalize_or(Vec3::Z);

        let mat = VoxelMaterialClass::from_wire_tag(material_class);
        let (dust_col, default_chip_rgb, is_water) = match mat {
            Some(VoxelMaterialClass::Glass) => ([0.74, 0.82, 0.86], [0.78, 0.88, 0.94], false),
            Some(VoxelMaterialClass::Foliage) => ([0.28, 0.40, 0.20], [0.24, 0.44, 0.16], false),
            Some(VoxelMaterialClass::Wood) => ([0.46, 0.35, 0.22], [0.54, 0.40, 0.24], false),
            Some(VoxelMaterialClass::DirtSand) => ([0.36, 0.29, 0.21], [0.38, 0.27, 0.17], false),
            Some(VoxelMaterialClass::BrickPlaster) => ([0.62, 0.54, 0.48], [0.58, 0.32, 0.26], false),
            Some(VoxelMaterialClass::StoneConcrete) => ([0.58, 0.56, 0.53], [0.50, 0.50, 0.52], false),
            Some(VoxelMaterialClass::MetalArmor) => ([0.46, 0.48, 0.52], [0.62, 0.64, 0.68], false),
            Some(VoxelMaterialClass::Water) => ([0.72, 0.86, 0.98], [0.76, 0.90, 1.00], true),
            None => ([0.54, 0.52, 0.49], [0.48, 0.48, 0.50], false),
        };

        let mut sampled_block: Option<(u16, [f32; 3])> = None;
        if let (Some(cols), Some(blks)) = (columns, blocks) {
            let probes = [
                [
                    pos[0] - f64::from(n.x * 0.18),
                    pos[1] - f64::from(n.y * 0.18),
                    pos[2] - f64::from(n.z * 0.18),
                ],
                [
                    pos[0] - f64::from(n.x * 0.36),
                    pos[1] - f64::from(n.y * 0.36),
                    pos[2] - f64::from(n.z * 0.36),
                ],
                pos,
            ];
            for p in probes {
                let bp = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
                let Ok(id) = cols.block(bp) else {
                    continue;
                };
                let state = blks.state(id);
                if !state.flags.contains(BlockStateFlags::IS_AIR) && state.fluid.is_none() {
                    let state_u16 = id.number();
                    let name = blks.owner(id).map_or("", |o| o.identifier.path());
                    sampled_block = Some((state_u16, explosion::block_fallback_rgb(name)));
                    break;
                }
            }
        }

        // Fine lingering wall dust puff directly off the struck face.
        for _ in 0..5 {
            let spread = t1 * self.rand_signed() * 0.95 + t2 * self.rand_signed() * 0.95;
            let vel = n * (0.85 + self.next_rand() * 1.25) + spread + Vec3::Y * 0.18;
            let shade = 0.85 + self.next_rand() * 0.25;
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(n.x * 0.05 + spread.x * 0.08),
                    pos[1] + f64::from(n.y * 0.05 + spread.y * 0.08),
                    pos[2] + f64::from(n.z * 0.05 + spread.z * 0.08),
                ],
                vel: vel.to_array(),
                size: 0.085 + self.next_rand() * 0.055,
                grow_rate: 0.42,
                color_hdr: [
                    (dust_col[0] * shade).min(1.05),
                    (dust_col[1] * shade).min(1.05),
                    (dust_col[2] * shade).min(1.05),
                ],
                alpha: 0.56,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 0.45,
                drag: 2.6,
                age: 0.0,
                lifetime: 0.58 + self.next_rand() * 0.55,
                soft_fade: 0.42,
            };
            self.push(part);
        }

        if is_water {
            for _ in 0..5 {
                let spread = t1 * self.rand_signed() * 1.4 + t2 * self.rand_signed() * 1.4;
                let vel = n * (1.8 + self.next_rand() * 1.8) + spread + Vec3::Y * 1.2;
                let part = Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.065 + self.next_rand() * 0.04,
                    grow_rate: 0.05,
                    color_hdr: dust_col,
                    alpha: 0.84,
                    kind: ParticleKind::Splash,
                    rot_rad: 0.0,
                    gravity: 10.0,
                    drag: 0.55,
                    age: 0.0,
                    lifetime: 0.36 + self.next_rand() * 0.24,
                    soft_fade: 0.0,
                };
                self.push(part);
            }
            return;
        }

        // Textured block chips matching the struck voxel (with clean material fallback when uncached).
        let (state_u16, base_rgb) = sampled_block.unwrap_or((u16::MAX, default_chip_rgb));
        for _ in 0..6 {
            let spread = t1 * self.rand_signed() * 1.85 + t2 * self.rand_signed() * 1.85;
            let vel = n * (1.8 + self.next_rand() * 2.4) + spread + Vec3::Y * (0.45 + self.next_rand() * 0.95);
            let shade = 0.82 + self.next_rand() * 0.28;
            let chip = BlockChipParticle {
                pos_world: [
                    pos[0] + f64::from(n.x * 0.04),
                    pos[1] + f64::from(n.y * 0.04),
                    pos[2] + f64::from(n.z * 0.04),
                ],
                vel: vel.to_array(),
                size: 0.026 + self.next_rand() * 0.024,
                block_state: state_u16,
                uv_crop: [self.next_rand() * 0.75, self.next_rand() * 0.75],
                fallback_rgb: [
                    (base_rgb[0] * shade).min(1.0),
                    (base_rgb[1] * shade).min(1.0),
                    (base_rgb[2] * shade).min(1.0),
                ],
                gravity: 13.0,
                drag: 1.05,
                age: 0.0,
                lifetime: 0.42 + self.next_rand() * 0.44,
            };
            self.push_block_chip(chip);
        }
    }

    /// Steps active cannon and small-arms `BoreWispEmitter` strands with wind drift.
    pub fn step_bore_wisps(&mut self, dt: f32, wind_xz_raw: [f32; 2]) {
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
        let mut wisp_spawns = Vec::new();
        self.bore_wisps.retain_mut(|bw| {
            bw.remaining_s -= dt;
            if bw.remaining_s <= 0.0 {
                return false;
            }
            bw.accum_s += dt;
            let interval = if bw.is_cannon { 0.10 } else { 0.14 };
            if bw.accum_s >= interval {
                bw.accum_s -= interval;
                let fade = (bw.remaining_s / bw.total_s.max(0.1)).clamp(0.0, 1.0);
                wisp_spawns.push((bw.pos_world, bw.dir, fade, bw.is_cannon));
            }
            true
        });
        for (pos, dir, fade, is_cannon) in wisp_spawns {
            let (fwd_spd, size, grow, alpha, life) = if is_cannon {
                (0.55, 0.11, 0.36, (0.40 * fade).clamp(0.05, 0.42), 1.05)
            } else {
                (0.24, 0.048, 0.20, (0.34 * fade).clamp(0.04, 0.36), 0.78)
            };
            let part = Particle {
                pos_world: pos,
                vel: [
                    dir[0] * fwd_spd + wind_xz[0] * 0.32 + self.rand_signed() * 0.12,
                    0.36 + self.next_rand() * 0.22,
                    dir[2] * fwd_spd + wind_xz[1] * 0.32 + self.rand_signed() * 0.12,
                ],
                size,
                grow_rate: grow,
                color_hdr: [0.46, 0.45, 0.43],
                alpha,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: -0.25,
                drag: 1.5,
                age: 0.0,
                lifetime: life,
                soft_fade: 0.45,
            };
            self.push(part);
        }
    }

    pub fn spawn_explosion(
        &mut self,
        pos: [f64; 3],
        radius: f32,
        lights: Option<&mut Sector0DynamicLights>,
        decals: Option<&mut Sector0DecalStore>,
    ) {
        let profile = explosion::ExplosionProfile::from_radius(radius);
        let cam = self.last_camera_pos;
        let wind = self.last_wind_xz;
        explosion::spawn_parametric_explosion(
            self, pos, profile, None, None, cam, wind, lights, decals,
        );
    }

    /// Kinetic (non-HE) impact: APFSDS dart geyser/armor flash or compact MG dust/spark puff.
    pub fn spawn_kinetic_impact(
        &mut self,
        pos: [f64; 3],
        normal_raw: [f32; 3],
        caliber_mm: f32,
        hit_vehicle: bool,
        lights: Option<&mut Sector0DynamicLights>,
    ) {
        self.spawn_kinetic_impact_on_surface(
            pos,
            normal_raw,
            caliber_mm,
            hit_vehicle,
            gunfire::ImpactSurface::DirtDry,
            lights,
        );
    }

    pub(crate) fn spawn_kinetic_impact_on_surface(
        &mut self,
        pos: [f64; 3],
        normal_raw: [f32; 3],
        caliber_mm: f32,
        hit_vehicle: bool,
        surface: gunfire::ImpactSurface,
        lights: Option<&mut Sector0DynamicLights>,
    ) {
        let n = Vec3::from_array(normal_raw).normalize_or(Vec3::Y);
        if !hit_vehicle {
            gunfire::spawn_surface_kinetic_terrain_impact(self, pos, n, caliber_mm, surface);
            return;
        }
        if caliber_mm < 20.0 {
            // 7.62mm / 12.7mm coax & RCWS MG hit on vehicle armor: crisp hot spark fan + small flash.
            let s = (caliber_mm / 12.7).clamp(0.55, 1.15);
            let part = Particle {
                pos_world: pos,
                vel: (n * 0.4).to_array(),
                size: 0.14 * s,
                grow_rate: 0.55 * s,
                color_hdr: [2.6, 1.65, 0.48],
                alpha: 0.88,
                kind: ParticleKind::Fireball,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 0.0,
                drag: 3.5,
                age: 0.0,
                lifetime: 0.08,
                soft_fade: 0.25,
            };
            self.push(part);
            for _ in 0..2 {
                let p = Particle {
                    pos_world: pos,
                    vel: [
                        n.x * 1.4 + self.rand_signed() * 0.9,
                        n.y * 1.4 + 0.5 + self.next_rand() * 0.8,
                        n.z * 1.4 + self.rand_signed() * 0.9,
                    ],
                    size: 0.16 * s,
                    grow_rate: 0.55 * s,
                    color_hdr: [0.30, 0.30, 0.31],
                    alpha: 0.52,
                    kind: ParticleKind::Smoke,
                    rot_rad: self.next_rand() * std::f32::consts::TAU,
                    gravity: 0.4,
                    drag: 2.2,
                    age: 0.0,
                    lifetime: 0.55 + self.next_rand() * 0.35,
                    soft_fade: 0.35,
                };
                self.push(p);
            }
            for _ in 0..8 {
                let p = Particle {
                    pos_world: pos,
                    vel: [
                        n.x * 4.4 + self.rand_signed() * 3.0,
                        n.y * 4.4 + 1.3 + self.next_rand() * 2.6,
                        n.z * 4.4 + self.rand_signed() * 3.0,
                    ],
                    size: 0.042 * s,
                    grow_rate: 0.0,
                    color_hdr: [3.6, 2.2, 0.62],
                    alpha: 0.96,
                    kind: ParticleKind::Spark,
                    rot_rad: self.next_rand() * std::f32::consts::TAU,
                    gravity: 11.0,
                    drag: 0.85,
                    age: 0.0,
                    lifetime: 0.20 + self.next_rand() * 0.18,
                    soft_fade: 0.1,
                };
                self.push(p);
            }
            return;
        }

        // >= 20mm kinetic (e.g. 120mm M829A4 APFSDS) on vehicle armor: flash + hot sparks + dark smoke.
        let big = caliber_mm >= 40.0;
        let part = Particle {
            pos_world: pos,
            vel: (n * 0.6).to_array(),
            size: if big { 0.44 } else { 0.24 },
            grow_rate: if big { 1.4 } else { 0.8 },
            color_hdr: [2.6, 1.55, 0.48],
            alpha: 0.94,
            kind: ParticleKind::Fireball,
            rot_rad: self.next_rand() * std::f32::consts::TAU,
            gravity: 0.0,
            drag: 3.0,
            age: 0.0,
            lifetime: if big { 0.16 } else { 0.11 },
            soft_fade: 0.4,
        };
        self.push(part);
        for _ in 0..(if big { 16 } else { 9 }) {
            let p = Particle {
                pos_world: pos,
                vel: [
                    n.x * 6.8 + self.rand_signed() * 4.8,
                    n.y * 6.8 + 1.8 + self.next_rand() * 4.2,
                    n.z * 6.8 + self.rand_signed() * 4.8,
                ],
                size: if big { 0.068 } else { 0.048 },
                grow_rate: 0.0,
                color_hdr: [3.8, 2.3, 0.65],
                alpha: 0.96,
                kind: ParticleKind::Spark,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 11.0,
                drag: 0.7,
                age: 0.0,
                lifetime: 0.28 + self.next_rand() * 0.28,
                soft_fade: 0.15,
            };
            self.push(p);
        }
        for _ in 0..(if big { 6 } else { 3 }) {
            let p = Particle {
                pos_world: pos,
                vel: [
                    n.x * 1.6 + self.rand_signed() * 1.4,
                    1.0 + self.next_rand() * 1.8,
                    n.z * 1.6 + self.rand_signed() * 1.4,
                ],
                size: if big { 0.36 } else { 0.22 },
                grow_rate: if big { 0.95 } else { 0.55 },
                color_hdr: [0.16, 0.15, 0.14],
                alpha: 0.72,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: -0.25,
                drag: 1.4,
                age: 0.0,
                lifetime: 1.5 + self.next_rand() * 1.0,
                soft_fade: 0.7,
            };
            self.push(p);
        }
        if big && let Some(lights) = lights {
            lights.push_transient(
                DynamicLightInput::point(pos, 14.0, [1.0, 0.68, 0.28], 5.0),
                0.14,
            );
        }
    }

    pub fn spawn_muzzle_blast(
        &mut self,
        pos: [f64; 3],
        dir_raw: [f32; 3],
        caliber_mm: f32,
        lights: Option<&mut Sector0DynamicLights>,
    ) {
        self.spawn_muzzle_blast_with_ground(pos, dir_raw, caliber_mm, None, lights);
    }

    pub(crate) fn spawn_muzzle_blast_with_ground(
        &mut self,
        pos: [f64; 3],
        dir_raw: [f32; 3],
        caliber_mm: f32,
        ground: Option<(f64, gunfire::ImpactSurface)>,
        lights: Option<&mut Sector0DynamicLights>,
    ) {
        let dir = Vec3::from_array(dir_raw).normalize_or(Vec3::NEG_Z);
        let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
        let right = dir.cross(up_ref).normalize_or(Vec3::X);
        let up = right.cross(dir).normalize_or(Vec3::Y);
        let rot = self.next_rand() * std::f32::consts::TAU;

        if caliber_mm >= 35.0 {
            let scale = (caliber_mm / 120.0).clamp(0.55, 1.35);
            // 1. Crisp directional cannon flame jet (Java proportions: compact, controlled HDR so bloom doesn't white-out).
            let jet_pos = [
                pos[0] + f64::from(dir.x * 0.95 * scale),
                pos[1] + f64::from(dir.y * 0.95 * scale),
                pos[2] + f64::from(dir.z * 0.95 * scale),
            ];
            self.push(Particle {
                pos_world: jet_pos,
                vel: (dir * (1.55 * scale)).to_array(),
                size: 0.34 * scale,
                grow_rate: 0.75 * scale,
                color_hdr: [2.35, 1.28, 0.32],
                alpha: 0.94,
                kind: ParticleKind::FlameJet,
                rot_rad: rot,
                gravity: 0.0,
                drag: 2.4,
                age: 0.0,
                lifetime: 0.12,
                soft_fade: 0.45,
            });
            // 2. Two angled side muzzle-brake petals (left & right, Java sideFinRadiusM).
            for sign in [-1.0_f32, 1.0_f32] {
                let petal_dir = (right * sign * 0.92 + dir * 0.39).normalize_or(right * sign);
                let p_pos = [
                    pos[0] + f64::from((dir * 0.32 + petal_dir * 0.48).x * scale),
                    pos[1] + f64::from((dir * 0.32 + petal_dir * 0.48).y * scale),
                    pos[2] + f64::from((dir * 0.32 + petal_dir * 0.48).z * scale),
                ];
                self.push(Particle {
                    pos_world: p_pos,
                    vel: (petal_dir * (0.95 * scale)).to_array(),
                    size: 0.24 * scale,
                    grow_rate: 0.65 * scale,
                    color_hdr: [2.05, 0.96, 0.22],
                    alpha: 0.88,
                    kind: ParticleKind::FlameJet,
                    rot_rad: rot + sign * 1.3,
                    gravity: 0.0,
                    drag: 2.6,
                    age: 0.0,
                    lifetime: 0.10,
                    soft_fade: 0.4,
                });
            }
            // 3. Compact incandescent throat flash + 3 forward pixel fireballs (Java 0.26..0.44m, 0.12..0.18s).
            self.push(Particle {
                pos_world: [
                    pos[0] + f64::from(dir.x * 0.30 * scale),
                    pos[1] + f64::from(dir.y * 0.30 * scale),
                    pos[2] + f64::from(dir.z * 0.30 * scale),
                ],
                vel: (dir * 1.0).to_array(),
                size: 0.28 * scale,
                grow_rate: 0.95 * scale,
                color_hdr: [2.25, 1.32, 0.38],
                alpha: 0.88,
                kind: ParticleKind::Fireball,
                rot_rad: rot,
                gravity: 0.0,
                drag: 3.8,
                age: 0.0,
                lifetime: 0.11,
                soft_fade: 0.35,
            });
            for i in 0..3 {
                let d_off = (0.36 + i as f32 * 0.30) * scale;
                let part = Particle {
                    pos_world: [
                        pos[0] + f64::from(dir.x * d_off),
                        pos[1] + f64::from(dir.y * d_off),
                        pos[2] + f64::from(dir.z * d_off),
                    ],
                    vel: (dir * (4.2 + self.next_rand() * 2.8) + right * self.rand_signed() * 0.65)
                        .to_array(),
                    size: (0.20 + self.next_rand() * 0.10) * scale,
                    grow_rate: 0.95 * scale,
                    color_hdr: [2.05, 0.88, 0.20],
                    alpha: 0.80,
                    kind: ParticleKind::Fireball,
                    rot_rad: self.next_rand() * std::f32::consts::TAU,
                    gravity: 0.0,
                    drag: 4.5,
                    age: 0.0,
                    lifetime: 0.13 + self.next_rand() * 0.06,
                    soft_fade: 0.4,
                };
                self.push(part);
            }
            // 4. Directional muzzle-brake gas burst (replaces artificial round ShockRing).
            for sign in [-1.0_f32, 1.0_f32] {
                let gas_dir = (right * sign * 0.78 + dir * 0.62).normalize_or(right * sign);
                let g_pos = [
                    pos[0] + f64::from((dir * 0.42 + gas_dir * 0.36).x * scale),
                    pos[1] + f64::from((dir * 0.42 + gas_dir * 0.36).y * scale),
                    pos[2] + f64::from((dir * 0.42 + gas_dir * 0.36).z * scale),
                ];
                let part = Particle {
                    pos_world: g_pos,
                    vel: (gas_dir * (5.2 * scale) + Vec3::Y * 0.35).to_array(),
                    size: 0.28 * scale,
                    grow_rate: 0.95 * scale,
                    color_hdr: [0.68, 0.62, 0.54],
                    alpha: 0.46,
                    kind: ParticleKind::Smoke,
                    rot_rad: self.next_rand() * std::f32::consts::TAU,
                    gravity: -0.25,
                    drag: 3.4,
                    age: 0.0,
                    lifetime: 0.55 + self.next_rand() * 0.25,
                    soft_fade: 0.55,
                };
                self.push(part);
            }
            // 5. 10 compact radial+forward voxel gunsmoke puffs (Java: ~0.26 -> ~1.05m radius = ~2.1m diameter).
            for i in 0..10 {
                let ang = (i as f32 / 10.0) * std::f32::consts::TAU + self.rand_signed() * 0.22;
                let radial = right * ang.cos() + up * ang.sin();
                let v =
                    dir * (2.2 + self.next_rand() * 2.8) + radial * (1.8 + self.next_rand() * 1.4);
                let s_pos = [
                    pos[0] + f64::from((dir * 0.35 + radial * 0.22).x * scale),
                    pos[1] + f64::from((dir * 0.35 + radial * 0.22).y * scale),
                    pos[2] + f64::from((dir * 0.35 + radial * 0.22).z * scale),
                ];
                let shade = 0.36 + self.next_rand() * 0.14;
                let part = Particle {
                    pos_world: s_pos,
                    vel: v.to_array(),
                    size: (0.24 + self.next_rand() * 0.12) * scale,
                    grow_rate: 0.52 * scale,
                    color_hdr: [shade * 1.04, shade, shade * 0.94],
                    alpha: 0.56,
                    kind: ParticleKind::Smoke,
                    rot_rad: self.next_rand() * std::f32::consts::TAU,
                    gravity: -0.35,
                    drag: 2.55,
                    age: 0.0,
                    lifetime: 1.35 + self.next_rand() * 0.65,
                    soft_fade: 0.70,
                };
                self.push(part);
            }
            // 6. Surface-aware ground overpressure blast below barrel (snow/water/concrete/mud/dirt).
            let (ground_y, surface) =
                ground.unwrap_or((pos[1] - 1.55, gunfire::ImpactSurface::DirtDry));
            gunfire::spawn_cannon_ground_blast(self, pos, dir, scale, ground_y, surface);
            // 7. Hot propellant embers + queue 2.5s post-shot bore-evacuator wisps.
            for _ in 0..6 {
                let v = dir * (8.5 + self.next_rand() * 7.5)
                    + right * (self.rand_signed() * 3.0)
                    + up * (self.rand_signed() * 2.2 + 0.7);
                let part = Particle {
                    pos_world: pos,
                    vel: v.to_array(),
                    size: 0.11 + self.next_rand() * 0.08,
                    grow_rate: 0.0,
                    color_hdr: [2.8, 1.55, 0.45],
                    alpha: 0.94,
                    kind: ParticleKind::Spark,
                    rot_rad: self.next_rand() * std::f32::consts::TAU,
                    gravity: 9.0,
                    drag: 1.2,
                    age: 0.0,
                    lifetime: 0.25 + self.next_rand() * 0.22,
                    soft_fade: 0.2,
                };
                self.push(part);
            }
            if self.bore_wisps.len() < 16 {
                self.bore_wisps.push(BoreWispEmitter {
                    pos_world: pos,
                    dir: dir.to_array(),
                    remaining_s: 2.5,
                    total_s: 2.5,
                    accum_s: 0.0,
                    is_cannon: true,
                });
            }
            if let Some(lights) = lights {
                lights.push_transient(
                    DynamicLightInput::point(pos, 22.0 * scale, [1.0, 0.68, 0.28], 7.5),
                    0.13,
                );
            }
        } else {
            // Coaxial / RCWS MG (7.62mm / 12.7mm / 14.5mm): compact crisp pixel flash + 1 wisp + sparks.
            let mg_scale = if caliber_mm >= 10.0 { 1.12 } else { 0.85 };
            let jet_pos = [
                pos[0] + f64::from(dir.x * 0.28 * mg_scale),
                pos[1] + f64::from(dir.y * 0.28 * mg_scale),
                pos[2] + f64::from(dir.z * 0.28 * mg_scale),
            ];
            self.push(Particle {
                pos_world: jet_pos,
                vel: (dir * (0.42 * mg_scale)).to_array(),
                size: 0.14 * mg_scale,
                grow_rate: 0.35,
                color_hdr: [2.45, 1.45, 0.42],
                alpha: 0.94,
                kind: ParticleKind::FlameJet,
                rot_rad: rot,
                gravity: 0.0,
                drag: 2.2,
                age: 0.0,
                lifetime: 0.08,
                soft_fade: 0.18,
            });
            self.push(Particle {
                pos_world: pos,
                vel: (dir * 0.18).to_array(),
                size: 0.20 * mg_scale,
                grow_rate: 1.6 * mg_scale,
                color_hdr: [2.4, 1.35, 0.38],
                alpha: 0.92,
                kind: ParticleKind::Fireball,
                rot_rad: rot,
                gravity: 0.0,
                drag: 3.0,
                age: 0.0,
                lifetime: 0.095,
                soft_fade: 0.18,
            });
            let s_vel = dir * (1.2 + self.next_rand() * 0.8)
                + right * (self.rand_signed() * 0.45)
                + Vec3::Y * 0.35;
            let part = Particle {
                pos_world: pos,
                vel: s_vel.to_array(),
                size: 0.16 * mg_scale,
                grow_rate: 0.92 * mg_scale,
                color_hdr: [0.44, 0.43, 0.41],
                alpha: 0.46,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: -0.22,
                drag: 2.2,
                age: 0.0,
                lifetime: 0.65,
                soft_fade: 0.4,
            };
            self.push(part);
            for _ in 0..2 {
                let v = dir * (6.5 + self.next_rand() * 4.5)
                    + right * (self.rand_signed() * 1.4)
                    + up * (self.rand_signed() * 1.2);
                let part = Particle {
                    pos_world: pos,
                    vel: v.to_array(),
                    size: 0.055,
                    grow_rate: 0.0,
                    color_hdr: [2.8, 1.8, 0.55],
                    alpha: 0.95,
                    kind: ParticleKind::Spark,
                    rot_rad: rot,
                    gravity: 9.5,
                    drag: 1.0,
                    age: 0.0,
                    lifetime: 0.14 + self.next_rand() * 0.06,
                    soft_fade: 0.1,
                };
                self.push(part);
            }
        if let Some(lights) = lights {
            lights.push_transient(
                DynamicLightInput::point(pos, 7.5 * mg_scale, [1.0, 0.72, 0.35], 3.2),
                0.075,
            );
        }
        }
    }

    /// Spawns a dramatic pixel-art 3D lightning strike descending from storm clouds to `pos`,
    /// rotating across 5 distinct bolt silhouettes with ground-crawling arcs (no shockwave ring),
    /// electric sparks, scorched ozone smoke, and twin HDR lights.
    pub fn spawn_lightning(
        &mut self,
        pos: [f64; 3],
        lights: Option<&mut Sector0DynamicLights>,
    ) {
        if !pos.iter().all(|v| v.is_finite()) {
            return;
        }
        // Mix coordinates & monotonic strike counter so consecutive strikes always vary wildly.
        let pos_mix = pos[0].to_bits()
            ^ pos[1].to_bits().rotate_left(17)
            ^ pos[2].to_bits().rotate_left(37);
        self.rng_state = self
            .rng_state
            .wrapping_add(pos_mix)
            .wrapping_add(u64::from(self.lightning_seq).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let _ = self.next_rand();
        let idx = (self.lightning_seq as usize) % LightningPattern::ALL.len();
        self.lightning_seq = self.lightning_seq.wrapping_add(1);
        self.spawn_lightning_with_pattern(pos, LightningPattern::ALL[idx], lights);
    }

    pub fn spawn_lightning_with_pattern(
        &mut self,
        pos: [f64; 3],
        pattern: LightningPattern,
        lights: Option<&mut Sector0DynamicLights>,
    ) {
        if !pos.iter().all(|v| v.is_finite()) {
            return;
        }
        let push_segment = |pool: &mut Self,
                            a: [f64; 3],
                            b: [f64; 3],
                            width: f32,
                            color: [f32; 3],
                            alpha: f32,
                            lifetime: f32| {
            let d = Vec3::new(
                (b[0] - a[0]) as f32,
                (b[1] - a[1]) as f32,
                (b[2] - a[2]) as f32,
            );
            let len = d.length();
            if len < 0.05 {
                return;
            }
            let half = len * 0.52;
            let dir = d / len;
            let mid = [
                (a[0] + b[0]) * 0.5,
                (a[1] + b[1]) * 0.5,
                (a[2] + b[2]) * 0.5,
            ];
            let rot = pool.next_rand() * std::f32::consts::TAU;
            pool.push(Particle {
                pos_world: mid,
                vel: (dir * half).to_array(),
                size: width,
                grow_rate: 0.0,
                color_hdr: color,
                alpha,
                kind: ParticleKind::Lightning,
                rot_rad: rot,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime,
                soft_fade: 0.0,
            });
        };

        let emit_branch = |pool: &mut Self,
                           start: [f64; 3],
                           mut az: f32,
                           steps: usize,
                           horiz_step: f32,
                           drop_step: f32,
                           start_w: f32,
                           core_col: [f32; 3],
                           halo_col: [f32; 3],
                           sub_fork_prob: f32,
                           min_y: f64| {
            let mut cur = start;
            let mut dir_x = f64::from(az.cos());
            let mut dir_z = f64::from(az.sin());
            for s in 0..steps {
                let frac = s as f32 / steps.max(1) as f32;
                dir_x += f64::from(pool.rand_signed() * 0.52);
                dir_z += f64::from(pool.rand_signed() * 0.52);
                let step_len = f64::from(horiz_step * (0.65 + pool.next_rand() * 0.70));
                let drop = f64::from(drop_step * (0.55 + pool.next_rand() * 0.90));
                let next = [
                    cur[0] + dir_x * step_len,
                    (cur[1] - drop).max(min_y),
                    cur[2] + dir_z * step_len,
                ];
                let w = (start_w * (1.0 - 0.58 * frac)).max(0.09);
                push_segment(pool, cur, next, w, core_col, 0.88 - 0.28 * frac, 0.24);
                push_segment(pool, cur, next, w * 2.0, halo_col, 0.24, 0.22);
                if s >= 1 && s + 1 < steps && pool.next_rand() < sub_fork_prob {
                    az += pool.rand_signed() * 1.15;
                    let sub_mid = [
                        next[0] + f64::from(az.cos() * horiz_step * 0.75),
                        (next[1] - f64::from(drop_step * 0.85)).max(min_y),
                        next[2] + f64::from(az.sin() * horiz_step * 0.75),
                    ];
                    let sub_end = [
                        sub_mid[0] + f64::from((az + pool.rand_signed() * 0.7).cos() * horiz_step * 0.65),
                        (sub_mid[1] - f64::from(drop_step * 0.95)).max(min_y),
                        sub_mid[2] + f64::from((az + pool.rand_signed() * 0.7).sin() * horiz_step * 0.65),
                    ];
                    push_segment(pool, next, sub_mid, (w * 0.62).max(0.08), core_col, 0.72, 0.20);
                    push_segment(pool, sub_mid, sub_end, (w * 0.45).max(0.07), core_col, 0.54, 0.18);
                }
                cur = next;
            }
        };

        // Subtle electric palette variety per pattern (ice-cyan, crisp white-blue, violet-white).
        let (core_col, halo_col, branch_col) = match pattern {
            LightningPattern::ForkedCrown => ([3.8, 4.6, 7.2], [1.05, 1.50, 3.60], [2.7, 3.5, 6.2]),
            LightningPattern::TwinStrike => ([4.0, 4.5, 7.4], [1.20, 1.35, 3.90], [2.8, 3.3, 6.4]),
            LightningPattern::SteppedWhip => ([3.6, 4.9, 7.2], [0.85, 1.65, 3.60], [2.4, 3.8, 6.0]),
            LightningPattern::SpiderAnvil => ([4.1, 4.3, 7.5], [1.35, 1.20, 4.00], [2.9, 3.1, 6.5]),
            LightningPattern::HeavyNeedle => ([4.6, 5.2, 7.8], [1.30, 1.75, 4.20], [3.0, 3.8, 6.6]),
        };

        // 1. Build main jagged trunk tailored to the chosen pattern.
        let top_h = 115.0_f64;
        let (segments, top_spread, jitter_amp, base_w, end_w) = match pattern {
            LightningPattern::ForkedCrown => (18usize, 5.2_f32, 4.4_f32, 0.56_f32, 0.40_f32),
            LightningPattern::TwinStrike => (17usize, 6.5_f32, 4.0_f32, 0.52_f32, 0.36_f32),
            LightningPattern::SteppedWhip => (16usize, 22.0_f32, 8.2_f32, 0.50_f32, 0.36_f32),
            LightningPattern::SpiderAnvil => (18usize, 4.2_f32, 3.2_f32, 0.52_f32, 0.42_f32),
            LightningPattern::HeavyNeedle => (22usize, 2.2_f32, 2.3_f32, 0.84_f32, 0.62_f32),
        };
        let top_az = self.next_rand() * std::f32::consts::TAU;
        let top_r = f64::from(top_spread * (0.45 + self.next_rand() * 0.55));
        let top_off_x = f64::from(top_az.cos()) * top_r;
        let top_off_z = f64::from(top_az.sin()) * top_r;

        // SteppedWhip gets a strong mid-altitude dog-leg bend for an unmistakably crooked silhouette.
        let bend_az = top_az + 1.4 + self.rand_signed() * 0.8;
        let bend_amp = if pattern == LightningPattern::SteppedWhip {
            f64::from(8.5 + self.next_rand() * 6.5)
        } else {
            0.0
        };

        let mut nodes = Vec::with_capacity(segments + 1);
        for i in 0..=segments {
            let t = i as f64 / segments as f64;
            let envelope = (t * std::f64::consts::PI).sin();
            let jx = if i == 0 || i == segments {
                0.0
            } else {
                f64::from(self.rand_signed() * jitter_amp) * envelope
            };
            let jz = if i == 0 || i == segments {
                0.0
            } else {
                f64::from(self.rand_signed() * jitter_amp) * envelope
            };
            let dogleg = (t * std::f64::consts::TAU).sin() * envelope * bend_amp;
            nodes.push([
                pos[0] + top_off_x * (1.0 - t) + jx + f64::from(bend_az.cos()) * dogleg,
                pos[1] + top_h * (1.0 - t),
                pos[2] + top_off_z * (1.0 - t) + jz + f64::from(bend_az.sin()) * dogleg,
            ]);
        }
        let main_life = if pattern == LightningPattern::HeavyNeedle {
            0.34
        } else {
            0.30
        };
        for i in 0..segments {
            let t = i as f32 / segments as f32;
            let core_w = base_w + (end_w - base_w) * t;
            push_segment(self, nodes[i], nodes[i + 1], core_w, core_col, 0.98, main_life);
            push_segment(
                self,
                nodes[i],
                nodes[i + 1],
                core_w * 2.35,
                halo_col,
                0.34,
                main_life - 0.02,
            );
        }

        // 2. Pattern-specific branching / twin touchdown / anvil crawler topology.
        let mut second_ground: Option<[f64; 3]> = None;
        match pattern {
            LightningPattern::ForkedCrown => {
                for &idx in &[2usize, 4, 7, 10, 13] {
                    let az = self.next_rand() * std::f32::consts::TAU;
                    emit_branch(
                        self,
                        nodes[idx],
                        az,
                        6,
                        5.2,
                        4.8,
                        0.30,
                        branch_col,
                        halo_col,
                        0.65,
                        pos[1] + 1.5,
                    );
                }
            }
            LightningPattern::TwinStrike => {
                // Split high on the trunk into a second full bolt reaching the ground nearby!
                let split_i = 5usize.min(segments - 3);
                let twin_az = self.next_rand() * std::f32::consts::TAU;
                let twin_dist = f64::from(4.5 + self.next_rand() * 4.5);
                let ground2 = [
                    pos[0] + f64::from(twin_az.cos()) * twin_dist,
                    pos[1],
                    pos[2] + f64::from(twin_az.sin()) * twin_dist,
                ];
                second_ground = Some(ground2);
                let start = nodes[split_i];
                let sub_segs = 12usize;
                let mut prev = start;
                for s in 1..=sub_segs {
                    let frac = s as f64 / sub_segs as f64;
                    let env = (frac * std::f64::consts::PI).sin();
                    let next = if s == sub_segs {
                        ground2
                    } else {
                        [
                            start[0] + (ground2[0] - start[0]) * frac
                                + f64::from(self.rand_signed() * 3.8) * env,
                            start[1] + (ground2[1] - start[1]) * frac,
                            start[2] + (ground2[2] - start[2]) * frac
                                + f64::from(self.rand_signed() * 3.8) * env,
                        ]
                    };
                    let w = 0.42 - 0.12 * frac as f32;
                    push_segment(self, prev, next, w, core_col, 0.94, 0.28);
                    push_segment(self, prev, next, w * 2.2, halo_col, 0.30, 0.26);
                    prev = next;
                }
                for &idx in &[3usize, 9] {
                    let az = self.next_rand() * std::f32::consts::TAU;
                    emit_branch(
                        self,
                        nodes[idx],
                        az,
                        4,
                        4.2,
                        4.5,
                        0.22,
                        branch_col,
                        halo_col,
                        0.45,
                        pos[1] + 2.0,
                    );
                }
            }
            LightningPattern::SteppedWhip => {
                for &idx in &[3usize, 6, 9, 11] {
                    let az = bend_az + self.rand_signed() * 1.4;
                    emit_branch(
                        self,
                        nodes[idx],
                        az,
                        5,
                        5.8,
                        3.6,
                        0.24,
                        branch_col,
                        halo_col,
                        0.50,
                        pos[1] + 2.0,
                    );
                }
            }
            LightningPattern::SpiderAnvil => {
                // Wide horizontal cloud-crawling anvil filaments spreading high across the storm ceiling.
                let base_az = self.next_rand() * std::f32::consts::TAU;
                for b in 0..4usize {
                    let idx = 2 + b * 2;
                    let az = base_az + b as f32 * (std::f32::consts::TAU / 4.0) + self.rand_signed() * 0.35;
                    emit_branch(
                        self,
                        nodes[idx],
                        az,
                        7,
                        7.2,
                        1.4,
                        0.26,
                        branch_col,
                        halo_col,
                        0.75,
                        pos[1] + 22.0,
                    );
                }
                // One lower downward fork off the spear.
                let az = self.next_rand() * std::f32::consts::TAU;
                emit_branch(
                    self,
                    nodes[11],
                    az,
                    4,
                    3.8,
                    5.2,
                    0.20,
                    branch_col,
                    halo_col,
                    0.35,
                    pos[1] + 2.0,
                );
            }
            LightningPattern::HeavyNeedle => {
                // Brutal thick bolt with only 2-3 short crisp barbs so the core silhouette dominates.
                for &idx in &[5usize, 11, 15] {
                    let az = self.next_rand() * std::f32::consts::TAU;
                    emit_branch(
                        self,
                        nodes[idx],
                        az,
                        3,
                        3.2,
                        3.8,
                        0.24,
                        branch_col,
                        halo_col,
                        0.25,
                        pos[1] + 2.0,
                    );
                }
            }
        }

        // 3. Ground strike discharge: short jagged ground-crawling arcs (NO circle/ring!),
        // vertical electric spark fountain, scorched ozone smoke & ash clods.
        let emit_ground_arcs = |pool: &mut Self, origin: [f64; 3], count: usize| {
            let start_az = pool.next_rand() * std::f32::consts::TAU;
            for a_i in 0..count {
                let mut cur = [origin[0], origin[1] + 0.18, origin[2]];
                let mut az = start_az
                    + (a_i as f32 / count.max(1) as f32) * std::f32::consts::TAU
                    + pool.rand_signed() * 0.45;
                for s in 0..3 {
                    let frac = s as f32 / 3.0;
                    az += pool.rand_signed() * 0.75;
                    let step = f64::from(0.85 + pool.next_rand() * 1.15);
                    let next = [
                        cur[0] + f64::from(az.cos()) * step,
                        origin[1] + f64::from(0.10 + pool.next_rand() * 0.34),
                        cur[2] + f64::from(az.sin()) * step,
                    ];
                    let w = 0.16 - 0.05 * frac;
                    push_segment(pool, cur, next, w, core_col, 0.86 - 0.25 * frac, 0.19);
                    push_segment(pool, cur, next, w * 2.1, halo_col, 0.24, 0.17);
                    cur = next;
                }
            }
        };
        let arc_count = if pattern == LightningPattern::HeavyNeedle { 5 } else { 3 };
        emit_ground_arcs(self, pos, arc_count);
        if let Some(g2) = second_ground {
            emit_ground_arcs(self, g2, 2);
        }

        let spark_count = if pattern == LightningPattern::HeavyNeedle { 24 } else { 18 };
        for _ in 0..spark_count {
            let ang = self.next_rand() * std::f32::consts::TAU;
            let spd = 3.8 + self.next_rand() * 8.8;
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(self.rand_signed() * 0.45),
                    pos[1] + 0.25 + f64::from(self.next_rand() * 1.1),
                    pos[2] + f64::from(self.rand_signed() * 0.45),
                ],
                vel: [
                    ang.cos() * spd,
                    3.6 + self.next_rand() * 7.8,
                    ang.sin() * spd,
                ],
                size: 0.10 + self.next_rand() * 0.07,
                grow_rate: 0.0,
                color_hdr: core_col,
                alpha: 0.96,
                kind: ParticleKind::Spark,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 12.0,
                drag: 0.85,
                age: 0.0,
                lifetime: 0.36 + self.next_rand() * 0.32,
                soft_fade: 0.15,
            };
            self.push(part);
        }
        for _ in 0..6 {
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(self.rand_signed() * 0.70),
                    pos[1] + 0.40,
                    pos[2] + f64::from(self.rand_signed() * 0.70),
                ],
                vel: [
                    self.rand_signed() * 1.5,
                    1.2 + self.next_rand() * 1.8,
                    self.rand_signed() * 1.5,
                ],
                size: 0.52 + self.next_rand() * 0.28,
                grow_rate: 1.10,
                color_hdr: [0.18, 0.21, 0.26],
                alpha: 0.58,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: -0.32,
                drag: 1.4,
                age: 0.0,
                lifetime: 1.7 + self.next_rand() * 1.1,
                soft_fade: 0.75,
            };
            self.push(part);
        }
        for _ in 0..6 {
            let ang = self.next_rand() * std::f32::consts::TAU;
            let spd = 2.4 + self.next_rand() * 4.2;
            let part = Particle {
                pos_world: [pos[0], pos[1] + 0.25, pos[2]],
                vel: [ang.cos() * spd, 2.8 + self.next_rand() * 3.8, ang.sin() * spd],
                size: 0.07 + self.next_rand() * 0.04,
                grow_rate: 0.0,
                color_hdr: [0.10, 0.10, 0.12],
                alpha: 1.0,
                kind: ParticleKind::VoxelClod,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 15.0,
                drag: 0.35,
                age: 0.0,
                lifetime: 0.75 + self.next_rand() * 0.45,
                soft_fade: 0.0,
            };
            self.push(part);
        }

        // 4. Twin dynamic HDR point lights: intense ground strike flash + high-column cloud flash.
        if let Some(lights) = lights {
            let intensity = if pattern == LightningPattern::HeavyNeedle {
                30.0
            } else {
                26.0
            };
            lights.push_transient(
                DynamicLightInput::point(
                    [pos[0], pos[1] + 4.5, pos[2]],
                    72.0,
                    [0.74, 0.88, 1.0],
                    intensity,
                ),
                0.28,
            );
            lights.push_transient(
                DynamicLightInput::point(
                    [pos[0], pos[1] + 42.0, pos[2]],
                    95.0,
                    [0.68, 0.84, 1.0],
                    16.0,
                ),
                0.24,
            );
        }
    }

    pub fn step(&mut self, dt: f32, is_solid: impl Fn(IVec3) -> bool) {
        self.step_with_wind(dt, self.last_wind_xz, is_solid);
    }

    pub fn step_with_wind(
        &mut self,
        dt: f32,
        wind_xz_raw: [f32; 2],
        is_solid: impl Fn(IVec3) -> bool,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.1);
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
        let has_wind = wind_xz[0].abs() > 1e-4 || wind_xz[1].abs() > 1e-4;
        self.particles.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.lifetime {
                return false;
            }
            if p.kind == ParticleKind::Lightning {
                // Lightning ribbons store `dir * half_len` in `vel` and stay anchored in world space.
                return true;
            }
            let damp = (1.0 - p.drag * dt).clamp(0.1, 1.0);
            p.vel[0] *= damp;
            p.vel[1] = (p.vel[1] - p.gravity * dt) * damp;
            p.vel[2] *= damp;
            if has_wind && p.kind == ParticleKind::Smoke {
                let adv = (dt * 0.42).min(0.35);
                p.vel[0] += (wind_xz[0] - p.vel[0]) * adv;
                p.vel[2] += (wind_xz[1] - p.vel[2]) * adv;
            }

            let nx = p.pos_world[0] + f64::from(p.vel[0] * dt);
            let ny = p.pos_world[1] + f64::from(p.vel[1] * dt);
            let nz = p.pos_world[2] + f64::from(p.vel[2] * dt);
            let cell = IVec3::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32);
            if p.kind == ParticleKind::VoxelClod && p.vel[1] < 0.0 && is_solid(cell) {
                p.vel[0] *= 0.35;
                p.vel[1] = 0.0;
                p.vel[2] *= 0.35;
                p.pos_world[1] = f64::from(cell.y + 1) + 0.06;
            } else {
                p.pos_world = [nx, ny, nz];
            }
            // Ease-out radius expansion for smoke (matches Java Sector0VfxRenderer 1-(1-t)^2).
            let grow_scale = if p.kind == ParticleKind::Smoke {
                let age_01 = (p.age / p.lifetime).clamp(0.0, 1.0);
                (2.0 * (1.0 - age_01)).clamp(0.15, 2.0)
            } else {
                1.0
            };
            p.size = (p.size + p.grow_rate * grow_scale * dt).max(0.04);
            true
        });
        self.block_chips.retain_mut(|c| {
            c.age += dt;
            if c.age >= c.lifetime {
                return false;
            }
            let damp = (1.0 - c.drag * dt).clamp(0.1, 1.0);
            c.vel[0] *= damp;
            c.vel[1] = (c.vel[1] - c.gravity * dt) * damp;
            c.vel[2] *= damp;
            let nx = c.pos_world[0] + f64::from(c.vel[0] * dt);
            let ny = c.pos_world[1] + f64::from(c.vel[1] * dt);
            let nz = c.pos_world[2] + f64::from(c.vel[2] * dt);
            let cell = IVec3::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32);
            if c.vel[1] < 0.0 && is_solid(cell) {
                c.vel[0] *= 0.42;
                c.vel[1] = 0.0;
                c.vel[2] *= 0.42;
                c.pos_world[1] = f64::from(cell.y + 1) + 0.045;
            } else {
                c.pos_world = [nx, ny, nz];
            }
            true
        });
        explosion::step_ricochet_sparks(&mut self.ricochet_sparks, dt, &|c| {
            is_solid(IVec3::new(c.x, c.y, c.z))
        });
        explosion::step_blast_emitters(self, dt, wind_xz);
        self.recent_voxel_blasts.retain_mut(|(_, age)| {
            *age += dt;
            *age < 0.15
        });
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VfxUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    cam_pos_time: [f32; 4],
    viewport: [f32; 4],
    fog_color_density: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParticleInstanceGpu {
    pos_size: [f32; 4],
    color_alpha: [f32; 4],
    meta: [f32; 4],
    axis_len: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlockChipInstanceGpu {
    pos_size: [f32; 4],
    light_alpha: [f32; 4],
    atlas_origin: [u32; 4],
    crop_world_xz: [f32; 4],
}

#[derive(Resource, Default)]
pub(crate) struct BlockSpriteCache {
    /// `BlockStateId::number() as u16 -> (sprite_id, tint_idx, face_priority)`.
    by_state: HashMap<u16, (u16, u8, u8)>,
}

impl BlockSpriteCache {
    fn observe_placement(&mut self, p: &Placement, columns: &ColumnStore) {
        let [desc] = p.sections.1.as_slice() else {
            return;
        };
        if desc.scale != 1 {
            return;
        }
        let sec_base = IVec3::from_array(desc.section) * 16;
        for &[w0, w1] in &p.quads.1 {
            let x = QUAD_X.get(u64::from(w0)) as i32;
            let y = QUAD_Y.get(u64::from(w0)) as i32;
            let z = QUAD_Z.get(u64::from(w0)) as i32;
            let face = QUAD_FACE.get(u64::from(w0)) as u8;
            let base = QUAD_FACE_BASE.get(u64::from(w1)) as usize;
            let Some(&face_words) = p.faces.1.get(base) else {
                continue;
            };
            let sprite = FACE_SPRITE.get(u64::from(face_words[0])) as u16;
            let tint = FACE_TINT.get(u64::from(face_words[1])) as u8;
            // Prefer side faces (2..=5) over top (0) and bottom (1), matching vanilla TerrainParticle.
            let prio = match face {
                2..=5 => 3,
                0 => 2,
                _ => 1,
            };
            let wp = BlockPos::new(sec_base.x + x, sec_base.y + y, sec_base.z + z);
            if let Ok(state) = columns.block(wp) {
                let key = state.number();
                if self
                    .by_state
                    .get(&key)
                    .is_none_or(|&(_, _, old_p)| prio > old_p)
                {
                    self.by_state.insert(key, (sprite, tint, prio));
                }
            }
        }
        for quad in p.vertices.1.as_chunks::<12>().0 {
            let mut total = IVec3::ZERO;
            for &[xyz, ..] in quad.as_chunks::<3>().0 {
                total += IVec3::new(
                    (xyz & 1023) as i32,
                    ((xyz >> 10) & 1023) as i32,
                    ((xyz >> 20) & 1023) as i32,
                );
            }
            let local = total / 128 - IVec3::splat(2);
            if local.min_element() < 0 || local.max_element() >= 16 {
                continue;
            }
            let sprite = (quad[2] & 0xFFFF) as u16;
            let tint = (((quad[1] >> 28) & 0xF) | (((quad[0] >> 30) & 0x3) << 4)) as u8;
            let wp = BlockPos::new(
                sec_base.x + local.x,
                sec_base.y + local.y,
                sec_base.z + local.z,
            );
            if let Ok(state) = columns.block(wp) {
                let key = state.number();
                self.by_state.entry(key).or_insert((sprite, tint, 2));
            }
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedVfx {
    config: Sector0RenderConfig,
    particles: Vec<Particle>,
    particle_lights: Vec<u8>,
    block_chips: Vec<BlockChipParticle>,
    block_chip_lights: Vec<u8>,
    time_sec: f32,
    rain_level: f32,
    thunder_level: f32,
    combat_haze: f32,
    blizzard_haze: f32,
}

#[derive(Resource)]
pub(crate) struct BlockChipGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    instances_buf: wgpu::Buffer,
}

#[derive(Resource)]
pub(crate) struct VfxGpuPipeline {
    opaque_pipeline: wgpu::RenderPipeline,
    smoke_pipeline: wgpu::RenderPipeline,
    additive_pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    instances_buf: wgpu::Buffer,
}

pub struct Sector0VfxPassPlugin;

impl Plugin for Sector0VfxPassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<rain::Roofs>()
            .add_systems(PostUpdate, rain::refresh)
            .init_resource::<Sector0VfxPool>()
            .add_systems(Update, (consume_server_vfx_events, step_vfx_pool).chain());

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedVfx>()
            .init_resource::<BlockSpriteCache>()
            .add_systems(ExtractSchedule, extract_vfx)
            .add_systems(
                Core3d,
                run_vfx_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .after(run_water_pass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

#[allow(clippy::too_many_arguments)]
fn consume_server_vfx_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut lightning_events: MessageReader<LightningStrikeEvent>,
    state: Option<Res<Sector0ClientWorldState>>,
    sockets: Option<Res<super::geo_gbuffer::FxSockets>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    atm: Option<Res<Sector0AtmosphereState>>,
    joined: Query<&JoinedGame>,
    camera: Option<Res<CameraMode>>,
    cam_origin: Option<Res<CameraOrigin>>,
    mut pool: ResMut<Sector0VfxPool>,
    mut lights: ResMut<Sector0DynamicLights>,
    mut decals: ResMut<Sector0DecalStore>,
) {
    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let first_person = camera
        .as_deref()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    let cam_world_pos = cam_origin
        .as_deref()
        .map(|o| {
            [
                f64::from(o.section.x) * 16.0 + f64::from(o.offset.x),
                f64::from(o.section.y) * 16.0 + f64::from(o.offset.y),
                f64::from(o.section.z) * 16.0 + f64::from(o.offset.z),
            ]
        })
        .filter(|p| p.iter().all(|v| v.is_finite()));
    let (atm_wetness, atm_rain, atm_snow) = atm
        .as_deref()
        .map_or((0.0, 0.0, 0.0), |a| (a.wetness, a.rain_level, a.snow_cover));
    let wind_xz = if pool.last_wind_xz[0].abs() > 1e-4 || pool.last_wind_xz[1].abs() > 1e-4 {
        pool.last_wind_xz
    } else {
        [0.92, 0.69]
    };
    for strike in lightning_events.read() {
        pool.spawn_lightning(strike.pos.to_array(), Some(&mut lights));
    }
    let authoritative = state.as_deref().and_then(|s| s.environment.latest.as_ref());
    let stamp = state.as_deref().map_or((0, None), |s| s.environment.stamp());
    pool.apply_cloud_frame(stamp.0, authoritative);
    for ev in events.read() {
        match &ev.message {
            ServerMessage::ProjectileSpawn(p) => {
                let dir = Vec3::from_array(p.velocity).normalize_or(Vec3::NEG_Z);
                let ground = if p.caliber_mm >= 35.0 {
                    let probe_pos = [
                        p.origin[0] + f64::from(dir.x * 1.45),
                        p.origin[1],
                        p.origin[2] + f64::from(dir.z * 1.45),
                    ];
                    gunfire::probe_ground_below(
                        columns.as_deref(),
                        blocks.as_deref(),
                        probe_pos,
                        5,
                        atm_wetness,
                        atm_rain,
                        atm_snow,
                    )
                } else {
                    None
                };
                pool.spawn_muzzle_blast_with_ground(
                    p.origin,
                    p.velocity,
                    p.caliber_mm,
                    ground,
                    Some(&mut lights),
                );
            }
            ServerMessage::WeaponShotBroadcast(shot) => {
                let dir = Vec3::from_array(shot.velocity)
                    .normalize_or(Vec3::NEG_Z)
                    .to_array();
                let origin = sockets
                    .as_deref()
                    .and_then(|s| s.get(shot))
                    .map_or(shot.muzzle_world, |fx| fx.flash.to_array());
                if !origin.iter().all(|x| x.is_finite()) {
                    continue;
                }
                let is_local_fp = first_person && local_id == Some(shot.shooter_entity_id);
                gunfire::spawn_infantry_muzzle_vfx(
                    &mut pool,
                    origin,
                    dir,
                    shot.weapon_kind,
                    shot.muzzle_kind,
                    shot.suppressed,
                    is_local_fp,
                    Some(&mut lights),
                );
                pool.record_small_arms_shot_heat(
                    shot.shooter_entity_id,
                    origin,
                    dir,
                    shot.weapon_kind,
                    shot.suppressed,
                );
                let probe_pos = [
                    origin[0] + f64::from(dir[0] * 0.25),
                    origin[1],
                    origin[2] + f64::from(dir[2] * 0.25),
                ];
                if let Some((ground_y, surface)) = gunfire::probe_ground_below(
                    columns.as_deref(),
                    blocks.as_deref(),
                    probe_pos,
                    2,
                    atm_wetness,
                    atm_rain,
                    atm_snow,
                ) && (origin[1] - ground_y) <= 0.85
                {
                    pool.spawn_prone_muzzle_dust(
                        origin,
                        dir,
                        ground_y,
                        surface,
                        shot.weapon_kind,
                        shot.suppressed,
                    );
                }
            }
            ServerMessage::ProjectileImpact(imp) => {
                if matches!(imp.kind, ImpactKind::Ricochet | ImpactKind::NonPenetration) {
                    // Ricochet / non-penetration: bright pixel spark fan + short flash, no scorch crater.
                    let spark_cnt = if imp.caliber_mm >= 40.0 { 14 } else { 6 };
                    for _ in 0..spark_cnt {
                        let part = Particle {
                            pos_world: imp.pos,
                            vel: [
                                imp.normal[0] * 4.2 + pool.rand_signed() * 3.4,
                                imp.normal[1] * 4.2 + 1.5 + pool.next_rand() * 3.4,
                                imp.normal[2] * 4.2 + pool.rand_signed() * 3.4,
                            ],
                            size: if imp.caliber_mm >= 40.0 { 0.068 } else { 0.042 },
                            grow_rate: 0.0,
                            color_hdr: [3.6, 2.15, 0.58],
                            alpha: 0.96,
                            kind: ParticleKind::Spark,
                            rot_rad: 0.0,
                            gravity: 9.8,
                            drag: 0.6,
                            age: 0.0,
                            lifetime: 0.36,
                            soft_fade: 0.25,
                        };
                        pool.push(part);
                    }
                } else if imp.tnt_eq_kg.is_finite() && imp.tnt_eq_kg > 0.01 {
                    let profile = if matches!(imp.kind, ImpactKind::TurretToss | ImpactKind::Blowout)
                    {
                        explosion::ExplosionProfile::Cookoff
                    } else {
                        explosion::ExplosionProfile::from_blast(
                            imp.tnt_eq_kg,
                            BLAST_SOURCE_EXPLOSION,
                        )
                    };
                    explosion::spawn_parametric_explosion(
                        &mut pool,
                        imp.pos,
                        profile,
                        columns.as_deref(),
                        blocks.as_deref(),
                        cam_world_pos,
                        wind_xz,
                        Some(&mut lights),
                        Some(&mut decals),
                    );
                    pool.record_voxel_blast(imp.pos);
                } else {
                    let surface = gunfire::sample_impact_surface(
                        columns.as_deref(),
                        blocks.as_deref(),
                        imp.pos,
                        imp.normal,
                        atm_wetness,
                        atm_rain,
                        atm_snow,
                    );
                    pool.spawn_kinetic_impact_on_surface(
                        imp.pos,
                        imp.normal,
                        imp.caliber_mm,
                        imp.hit_vehicle_id.is_some(),
                        surface,
                        Some(&mut lights),
                    );
                }
            }
            ServerMessage::BlastWaveEvent(blast) => {
                // Never double-spawn a full explosion fireball/mushroom cloud at the cannon muzzle;
                // for non-muzzle explosions already spawned via `spawn_explosion` without world
                // columns (grenades, UAV/drop ordnance), attach voxel chips, spray & ceiling crumble.
                if matches!(
                    blast.source_kind,
                    BLAST_SOURCE_EXPLOSION
                        | BLAST_SOURCE_SHAHED_DETONATION
                        | BLAST_SOURCE_GRENADE_BLAST
                ) && blast.tnt_eq_kg.is_finite()
                    && blast.tnt_eq_kg > 0.01
                    && !pool.has_recent_voxel_blast(blast.origin, 2.0)
                {
                    let profile = explosion::ExplosionProfile::from_blast(
                        blast.tnt_eq_kg,
                        blast.source_kind,
                    );
                    explosion::spawn_crater_voxel_extras(
                        &mut pool,
                        blast.origin,
                        profile,
                        columns.as_deref(),
                        blocks.as_deref(),
                        cam_world_pos,
                        wind_xz,
                    );
                    pool.record_voxel_blast(blast.origin);
                }
            }
            ServerMessage::VehicleCue(cue) if cue.pos.iter().all(|v| v.is_finite()) => {
                match cue.kind {
                    VehicleCueKind::CookoffPop => {
                        explosion::spawn_parametric_explosion(
                            &mut pool,
                            cue.pos,
                            explosion::ExplosionProfile::Cookoff,
                            columns.as_deref(),
                            blocks.as_deref(),
                            cam_world_pos,
                            wind_xz,
                            Some(&mut lights),
                            Some(&mut decals),
                        );
                        pool.record_voxel_blast(cue.pos);
                    }
                    VehicleCueKind::EraDetonate => {
                        explosion::spawn_parametric_explosion(
                            &mut pool,
                            cue.pos,
                            explosion::ExplosionProfile::HeatFpv,
                            columns.as_deref(),
                            blocks.as_deref(),
                            cam_world_pos,
                            wind_xz,
                            Some(&mut lights),
                            None,
                        );
                        pool.record_voxel_blast(cue.pos);
                    }
                    _ => {}
                }
            }
            ServerMessage::SmokeCloud(smoke) => {
                if authoritative.is_none() || (cfg!(debug_assertions) && smoke.cloud_id >= 0x8000_0000) {
                    super::smoke::receive(&mut pool.smoke_clouds, smoke);
                }
            }
            ServerMessage::BlockDecalBatch(batch) => {
                for d in &batch.decals {
                    let (off, normal) = match d.face {
                        0 => ([0.5, 0.0, 0.5], [0.0, -1.0, 0.0]),
                        2 => ([0.5, 0.5, 0.0], [0.0, 0.0, -1.0]),
                        3 => ([0.5, 0.5, 1.0], [0.0, 0.0, 1.0]),
                        4 => ([0.0, 0.5, 0.5], [-1.0, 0.0, 0.0]),
                        5 => ([1.0, 0.5, 0.5], [1.0, 0.0, 0.0]),
                        _ => ([0.5, 1.0, 0.5], [0.0, 1.0, 0.0]),
                    };
                    let pos = [
                        f64::from(d.pos[0]) + off[0],
                        f64::from(d.pos[1]) + off[1],
                        f64::from(d.pos[2]) + off[2],
                    ];
                    let support = Some(IVec3::new(d.pos[0], d.pos[1], d.pos[2]));
                    let h = (d.pos[0].wrapping_mul(73856093)
                        ^ d.pos[1].wrapping_mul(19349663)
                        ^ d.pos[2].wrapping_mul(83492791)) as u32;
                    let u0 = ((h & 0xff) as f32) / 255.0;
                    let u1 = (((h >> 8) & 0xff) as f32) / 255.0;
                    let u2 = (((h >> 16) & 0xff) as f32) / 255.0;
                    let (kind, color, half, alpha) = match d.kind {
                        sector0_protocol::DecalKind::BlastScorch => {
                            let sx = 0.66 + u0 * 0.48;
                            let sz = 0.66 + u1 * 0.48;
                            let tint = 0.018 + u2 * 0.018;
                            (
                                crate::render::decal_pass::DecalKind::ScorchCrater,
                                [tint * 1.15, tint, tint * 0.92],
                                [sx, 0.45, sz],
                                0.72 + u0 * 0.20,
                            )
                        }
                        sector0_protocol::DecalKind::ShrapnelChips => (
                            crate::render::decal_pass::DecalKind::BulletHole,
                            [0.06, 0.06, 0.06],
                            [0.34 + u0 * 0.16, 0.40, 0.34 + u1 * 0.16],
                            0.74 + u2 * 0.16,
                        ),
                        sector0_protocol::DecalKind::TrackRut => (
                            crate::render::decal_pass::DecalKind::TrackMark,
                            [0.04, 0.035, 0.028],
                            [0.65, 0.35, 0.65],
                            0.72,
                        ),
                        sector0_protocol::DecalKind::BloodPool => (
                            crate::render::decal_pass::DecalKind::BloodDecal,
                            [0.24, 0.012, 0.012],
                            [0.50 + u0 * 0.18, 0.35, 0.50 + u1 * 0.18],
                            0.88,
                        ),
                    };
                    let yaw_rad = if matches!(d.kind, sector0_protocol::DecalKind::TrackRut) {
                        state
                            .as_deref()
                            .and_then(|ws| {
                                ws.vehicles
                                    .values()
                                    .filter_map(|v| {
                                        let vp = v.smooth_pos();
                                        let dx = vp[0] - pos[0];
                                        let dz = vp[2] - pos[2];
                                        let d2 = dx * dx + dz * dz;
                                        (d2 < 64.0).then_some((d2, v.smooth_yaw_rad()))
                                    })
                                    .min_by(|a, b| a.0.total_cmp(&b.0))
                                    .map(|(_, yaw)| yaw)
                            })
                            .unwrap_or(0.0)
                    } else {
                        u2 * std::f32::consts::TAU
                    };
                    decals.push(crate::render::decal_pass::DecalEntry {
                        pos_world: pos,
                        yaw_rad,
                        normal,
                        half_extents: half,
                        kind,
                        color,
                        alpha,
                        seed: (d.pos[0].wrapping_mul(31) ^ d.pos[2]) as f32 * 0.13,
                        support_block: support,
                    });
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn step_vfx_pool(
    mut ended: MessageReader<mcrs_minecraft_network::client::ConnectionEnded>,
    time: Res<Time>,
    fixed_time: Option<Res<Time<Fixed>>>,
    game_time: Option<Res<ClientGameTime>>,
    cam_origin: Option<Res<CameraOrigin>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    atm: Option<Res<Sector0AtmosphereState>>,
    world_state: Option<Res<Sector0ClientWorldState>>,
    catalog: Option<Res<VehicleSpecCatalog>>,
    render_cfg: Option<Res<Sector0RenderConfig>>,
    mut lights: Option<ResMut<Sector0DynamicLights>>,
    mut pool: ResMut<Sector0VfxPool>,
) {
    if ended.read().next().is_some() {
        pool.particles.clear();
        pool.block_chips.clear();
        pool.smoke_clouds.clear();
        pool.bore_wisps.clear();
        pool.ricochet_sparks.clear();
        pool.debris_rains.clear();
        pool.crater_embers.clear();
        pool.recent_voxel_blasts.clear();
        pool.vehicle_tracks.clear();
        pool.shooter_heat.clear();
    }
    let dt = time.delta_secs().clamp(0.0, 0.15);
    let (atm_wetness, atm_rain, atm_thunder, atm_snow) = atm
        .as_deref()
        .map_or((0.0, 0.0, 0.0, 0.0), |a| {
            (a.wetness, a.rain_level, a.thunder_level, a.snow_cover)
        });
    let wind_sec = super::wind::seconds(
        game_time.as_deref().and_then(|v| v.0),
        fixed_time.as_deref().map_or(0.0, |t| t.overstep_fraction()),
        time.elapsed_secs_f64(),
    );
    let wind_xz = explosion::sample_wind_xz(wind_sec, atm_rain, atm_thunder);
    pool.last_wind_xz = wind_xz;
    pool.last_camera_pos = cam_origin
        .as_deref()
        .map(|o| {
            [
                f64::from(o.section.x) * 16.0 + f64::from(o.offset.x),
                f64::from(o.section.y) * 16.0 + f64::from(o.offset.y),
                f64::from(o.section.z) * 16.0 + f64::from(o.offset.z),
            ]
        })
        .filter(|p| p.iter().all(|v| v.is_finite()));
    let flir_active = render_cfg.as_deref().is_some_and(|c| {
        matches!(
            c.optics,
            OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot
        )
    });

    pool.smoke_clouds.retain_mut(|cloud| cloud.advance(time.delta_secs()));
    pool.shooter_heat.retain(|_, heat| {
        *heat = (*heat - dt * 0.22).max(0.0);
        *heat > 0.005
    });
    for tr in pool.vehicle_tracks.values_mut() {
        tr.mg_heat_01 = (tr.mg_heat_01 - dt * 0.20).max(0.0);
    }
    if let Some(ws) = world_state.as_deref() {
        let mut accum = pool.projectile_trail_accum_s;
        gunfire::step_projectile_trails(&mut pool, ws, &mut accum, dt);
        pool.projectile_trail_accum_s = accum;
    }

    // Step post-shot bore-evacuator and heated small-arms wisps with shared wind drift.
    pool.step_bore_wisps(dt, wind_xz);

    // Permanent & conditional vehicle particles: rear exhaust (RPM/turbine/diesel/damaged/ESS),
    // roadwheel track dust + clods + landing bursts, hull-anchored fire & knocked-out smoke.
    if let Some(ws) = world_state.as_deref() {
        pool.vehicle_tracks.retain(|id, _| ws.vehicles.contains_key(id));

        // Collect per-vehicle spawn work first so we can mutate `pool` cleanly.
        struct ExhaustJob {
            pos: [f64; 3],
            dir: Vec3,
            rpm_norm: f32,
            is_turbine: bool,
            throttle_spike: bool,
            engine_damaged: bool,
            ess_active: bool,
        }
        let mut exhaust_jobs: Vec<ExhaustJob> = Vec::new();
        let mut deck_smoke_jobs: Vec<([f64; 3], bool, bool)> = Vec::new();
        let mut track_jobs: Vec<([f64; 3], Vec3, f32, bool)> = Vec::new();
        let mut landing_jobs: Vec<([f64; 3], f32)> = Vec::new();
        let mut light_jobs: Vec<[f64; 3]> = Vec::new();

        for (&vid, v) in &ws.vehicles {
            let spec = catalog.as_deref().and_then(|c| c.get(&v.spec_id));
            let pos = v.smooth_pos();
            let q = v.smooth_hull_quat();
            let speed_mps = v.vel[0].hypot(v.vel[2]);
            let rpm_norm = (v.engine_rpm / 3000.0).clamp(0.1, 1.0);
            let knocked_out = (v.flags & FLAG_KNOCKED_OUT) != 0;
            let on_fire = (v.flags & FLAG_FIRE_ACTIVE) != 0;
            let ess_active = (v.flags & FLAG_ESS_ACTIVE) != 0;
            let engine_hp = v
                .module_health
                .iter()
                .find(|m| m.id.contains("engine"))
                .map(|m| m.hp_ratio)
                .unwrap_or(1.0);
            let engine_damaged = (v.flags & FLAG_ENGINE_DISABLED) != 0 || engine_hp < 0.5;
            let is_turbine = spec
                .map(|s| s.mobility.engine_kind == EngineKind::Turbine)
                .unwrap_or(false);

            let tr = pool.vehicle_tracks.entry(vid).or_default();
            let throttle_spike = (v.engine_rpm - tr.prev_rpm) > 90.0 || v.engine_rpm > 2100.0;
            if tr.prev_vy < -2.1 && v.vel[1] > -0.6 {
                landing_jobs.push((pos, (-tr.prev_vy).clamp(2.0, 9.0)));
            }
            tr.prev_rpm = v.engine_rpm;
            tr.prev_vy = v.vel[1];

            // A. Rear exhaust anchored to `spec.exhausts` (or rear-hull fallback).
            if !knocked_out {
                let cadence_s = if engine_damaged || ess_active {
                    0.05 // 20 Hz
                } else if throttle_spike || rpm_norm > 0.55 {
                    0.10 // 10 Hz
                } else {
                    0.15 // 6.7 Hz idle
                };
                tr.exhaust_accum_s += dt;
                if tr.exhaust_accum_s >= cadence_s {
                    tr.exhaust_accum_s %= cadence_s;
                    let mut emitted_any = false;
                    if let Some(sp) = spec {
                        let scale = 1.0 / sp.units_per_meter.max(1.0);
                        for ex in &sp.exhausts {
                            let local =
                                Vec3::new(-ex.pos[0] * scale, ex.pos[1] * scale, ex.pos[2] * scale);
                            let local_dir =
                                Vec3::new(-ex.dir[0], ex.dir[1], ex.dir[2]).normalize_or(Vec3::Z);
                            let w_off = q * local;
                            let w_dir = (q * local_dir).normalize_or(Vec3::Z);
                            exhaust_jobs.push(ExhaustJob {
                                pos: [
                                    pos[0] + f64::from(w_off.x),
                                    pos[1] + f64::from(w_off.y),
                                    pos[2] + f64::from(w_off.z),
                                ],
                                dir: w_dir,
                                rpm_norm,
                                is_turbine,
                                throttle_spike,
                                engine_damaged,
                                ess_active,
                            });
                            emitted_any = true;
                        }
                    }
                    if !emitted_any {
                        let w_off = q * Vec3::new(0.0, 1.16, 3.98);
                        let w_dir = (q * Vec3::new(0.0, 0.1, 1.0)).normalize_or(Vec3::Z);
                        exhaust_jobs.push(ExhaustJob {
                            pos: [
                                pos[0] + f64::from(w_off.x),
                                pos[1] + f64::from(w_off.y),
                                pos[2] + f64::from(w_off.z),
                            ],
                            dir: w_dir,
                            rpm_norm,
                            is_turbine,
                            throttle_spike,
                            engine_damaged,
                            ess_active,
                        });
                    }
                    // When engine is damaged, also rise thick dark soot directly from the engine deck!
                    if engine_damaged {
                        let deck_local = spec
                            .and_then(|sp| {
                                let sc = 1.0 / sp.units_per_meter.max(1.0);
                                sp.modules
                                    .iter()
                                    .find(|m| m.kind == ModuleKind::Engine)
                                    .map(|m| {
                                        Vec3::new(
                                            -m.center[0] * sc,
                                            (m.center[1] + m.half_extents[1] + 2.5) * sc,
                                            m.center[2] * sc,
                                        )
                                    })
                            })
                            .unwrap_or(Vec3::new(0.0, 1.69, 3.0));
                        let w_off = q * deck_local;
                        deck_smoke_jobs.push((
                            [
                                pos[0] + f64::from(w_off.x),
                                pos[1] + f64::from(w_off.y),
                                pos[2] + f64::from(w_off.z),
                            ],
                            false,
                            false,
                        ));
                    }
                }
            }

            // B. Track & wheel spray (dust, wet mud/rain spray, water arcs, or snow powder).
            let max_slip = v.left_slip.abs().max(v.right_slip.abs());
            if speed_mps >= 0.65 || max_slip >= 0.16 {
                let heavy_spin = max_slip > 0.35;
                let t_cadence = if heavy_spin || speed_mps > 2.2 {
                    0.05
                } else {
                    0.10
                };
                tr.track_accum_s += dt;
                if tr.track_accum_s >= t_cadence {
                    tr.track_accum_s %= t_cadence;
                    let samples = if heavy_spin {
                        3
                    } else if speed_mps > 5.0 {
                        2
                    } else {
                        1
                    };
                    let vel_vec = Vec3::from_array(v.vel);
                    if let Some(sp) = spec {
                        let sc = 1.0 / sp.units_per_meter.max(1.0);
                        let mut emitted_contacts = false;
                        let sides = [
                            (sp.tracks_left.as_ref(), v.smooth_left_wheel_offsets()),
                            (sp.tracks_right.as_ref(), v.smooth_right_wheel_offsets()),
                        ];
                        for (side_opt, offsets) in sides {
                            let Some(side) = side_opt else {
                                continue;
                            };
                            let n_w = side.roadwheel_centers.len();
                            if n_w == 0 {
                                continue;
                            }
                            for s_i in 0..samples {
                                let wi = (tr.wheel_cursor + s_i * 2) % n_w;
                                let c = side.roadwheel_centers[wi];
                                let w_off_y = offsets.get(wi).copied().unwrap_or(0.0);
                                let local = Vec3::new(
                                    -c[0] * sc,
                                    (c[1] - side.roadwheel_radius + w_off_y) * sc + 0.08,
                                    c[2] * sc,
                                );
                                let w_off = q * local;
                                track_jobs.push((
                                    [
                                        pos[0] + f64::from(w_off.x),
                                        pos[1] + f64::from(w_off.y),
                                        pos[2] + f64::from(w_off.z),
                                    ],
                                    vel_vec,
                                    speed_mps,
                                    heavy_spin,
                                ));
                                emitted_contacts = true;
                            }
                        }
                        if !emitted_contacts
                            && let Some(wheeled) = sp.wheeled.as_ref()
                            && !wheeled.wheels.is_empty()
                        {
                            let n_w = wheeled.wheels.len();
                            let w_samples = (samples * 2).min(n_w);
                            let left_off = v.smooth_left_wheel_offsets();
                            let right_off = v.smooth_right_wheel_offsets();
                            for s_i in 0..w_samples {
                                let wi = (tr.wheel_cursor + s_i) % n_w;
                                let w = &wheeled.wheels[wi];
                                let offs = if w.side == sector0_data::vehicle::WheelSide::Left {
                                    left_off
                                } else {
                                    right_off
                                };
                                let w_off_y = offs.get(usize::from(w.axle_index)).copied().unwrap_or(0.0);
                                let local = Vec3::new(
                                    -w.center[0] * sc,
                                    (w.center[1] - w.radius_u + w_off_y) * sc + 0.08,
                                    w.center[2] * sc,
                                );
                                let w_off = q * local;
                                track_jobs.push((
                                    [
                                        pos[0] + f64::from(w_off.x),
                                        pos[1] + f64::from(w_off.y),
                                        pos[2] + f64::from(w_off.z),
                                    ],
                                    vel_vec,
                                    speed_mps,
                                    heavy_spin,
                                ));
                            }
                        }
                    }
                    tr.wheel_cursor = tr.wheel_cursor.wrapping_add(1);
                }
            }

            // C. Active fire, blowout venting & knocked-out wreck smoke (hull-rotated anchor).
            if on_fire || knocked_out || (v.flags & FLAG_BLOWOUT_VENTING) != 0 {
                tr.fire_accum_s += dt;
                if tr.fire_accum_s >= 0.10 {
                    tr.fire_accum_s %= 0.10;
                    let turret_off = (v.flags & FLAG_TURRET_DETACHED) != 0;
                    let anchor_local = if turret_off {
                        Vec3::new(0.0, 1.85, -0.18)
                    } else {
                        Vec3::new(0.0, 1.72, 2.95)
                    };
                    let w_off = q * anchor_local;
                    let w_pos = [
                        pos[0] + f64::from(w_off.x),
                        pos[1] + f64::from(w_off.y),
                        pos[2] + f64::from(w_off.z),
                    ];
                    if on_fire || knocked_out {
                        deck_smoke_jobs.push((w_pos, on_fire || turret_off, turret_off));
                        if on_fire {
                            light_jobs.push(w_pos);
                        }
                    }
                    if (v.flags & FLAG_BLOWOUT_VENTING) != 0 {
                        let bust = q * Vec3::new(0.0, 2.55, 1.15);
                        deck_smoke_jobs.push((
                            [
                                pos[0] + f64::from(bust.x),
                                pos[1] + f64::from(bust.y),
                                pos[2] + f64::from(bust.z),
                            ],
                            true,
                            true,
                        ));
                    }
                }
            }
        }

        // Emit rear exhaust particles (preserving clear distinction: subtle turbine haze vs diesel vs dark damaged smoke vs ESS).
        for ExhaustJob {
            pos: epos,
            dir: edir,
            rpm_norm,
            is_turbine,
            throttle_spike,
            engine_damaged,
            ess_active,
        } in exhaust_jobs
        {
            let (col, alpha, start_r, grow, life, speed, drag, grav) = if ess_active {
                (
                    [0.72, 0.74, 0.70],
                    if flir_active { 0.85 } else { 0.74 },
                    0.42,
                    0.75,
                    2.8 + pool.next_rand() * 0.9,
                    2.6 + rpm_norm * 2.2,
                    0.85,
                    -0.30,
                )
            } else if engine_damaged {
                // Damaged engine: dense, dark, long-lived charcoal soot smoke!
                (
                    if flir_active {
                        [1.35, 1.35, 1.35]
                    } else {
                        [0.08, 0.075, 0.07]
                    },
                    0.72,
                    0.24,
                    0.62,
                    1.85,
                    1.5 + rpm_norm * 2.2,
                    1.35,
                    -0.65,
                )
            } else if is_turbine {
                // Healthy Abrams AGT1500 turbine: clean, lighter translucent grey-silver heat exhaust reacting to RPM!
                let base_a = 0.22 + rpm_norm * 0.16 + if throttle_spike { 0.10 } else { 0.0 };
                (
                    if flir_active {
                        [1.45, 1.45, 1.45]
                    } else {
                        [0.44, 0.46, 0.50]
                    },
                    base_a.clamp(0.18, 0.48),
                    0.16 + rpm_norm * 0.08,
                    0.50 + rpm_norm * 0.28,
                    0.95 + rpm_norm * 0.35,
                    1.6 + rpm_norm * 2.8,
                    1.35,
                    -0.55,
                )
            } else if throttle_spike {
                (
                    [0.10, 0.095, 0.09],
                    (0.48 + rpm_norm * 0.22).clamp(0.45, 0.72),
                    0.22,
                    0.62,
                    1.65,
                    1.7 + rpm_norm * 2.6,
                    1.35,
                    -0.60,
                )
            } else {
                (
                    [0.18, 0.175, 0.17],
                    (0.30 + rpm_norm * 0.16).clamp(0.28, 0.50),
                    0.16,
                    0.48,
                    1.20 + rpm_norm * 0.35,
                    1.6 + rpm_norm * 2.4,
                    1.35,
                    -0.55,
                )
            };
            let vel = [
                edir.x * speed + pool.rand_signed() * 0.18,
                edir.y * speed + 0.45 + pool.next_rand() * 0.25,
                edir.z * speed + pool.rand_signed() * 0.18,
            ];
            let part = Particle {
                pos_world: epos,
                vel,
                size: start_r,
                grow_rate: grow,
                color_hdr: col,
                alpha,
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: grav,
                drag,
                age: 0.0,
                lifetime: life,
                soft_fade: 0.55,
            };
            pool.push(part);
        }

        // Emit engine-deck damaged smoke / active fire / knocked-out plumes.
        for (dpos, with_flame, heavy_jet) in deck_smoke_jobs {
            if with_flame {
                let fpart = Particle {
                    pos_world: dpos,
                    vel: [
                        pool.rand_signed() * 0.35,
                        if heavy_jet {
                            4.2
                        } else {
                            1.8 + pool.next_rand() * 1.0
                        },
                        pool.rand_signed() * 0.35,
                    ],
                    size: if heavy_jet { 0.55 } else { 0.28 },
                    grow_rate: if heavy_jet { 1.1 } else { 0.75 },
                    color_hdr: [2.4, 1.05, 0.20],
                    alpha: 0.88,
                    kind: ParticleKind::Fireball,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.9,
                    drag: 1.4,
                    age: 0.0,
                    lifetime: 0.44 + pool.next_rand() * 0.18,
                    soft_fade: 0.55,
                };
                pool.push(fpart);
            }
            let spart = Particle {
                pos_world: [dpos[0], dpos[1] + 0.18, dpos[2]],
                vel: [
                    pool.rand_signed() * 0.45,
                    1.6 + pool.next_rand() * 1.1,
                    pool.rand_signed() * 0.45,
                ],
                size: if with_flame { 0.42 } else { 0.28 },
                grow_rate: if with_flame { 0.85 } else { 0.62 },
                color_hdr: if with_flame {
                    [0.06, 0.055, 0.05]
                } else {
                    [0.09, 0.085, 0.08]
                },
                alpha: if with_flame { 0.76 } else { 0.66 },
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: -0.45,
                drag: 0.95,
                age: 0.0,
                lifetime: if with_flame { 2.6 } else { 1.95 },
                soft_fade: 0.85,
            };
            pool.push(spart);
        }
        for lpos in light_jobs {
            if let Some(ref mut l) = lights {
                l.push_transient(
                    DynamicLightInput::point(lpos, 14.0, [1.0, 0.45, 0.12], 3.0),
                    0.16,
                );
            }
        }

        // Emit surface-aware track/wheel plumes, snow powder, water/mud spray & voxel clods.
        for (tpos, vvel, speed_mps, heavy_spin) in track_jobs {
            let surface = sample_ground_spray(
                columns.as_deref(),
                blocks.as_deref(),
                tpos,
                atm_wetness,
                atm_rain,
                atm_snow,
            );
            let extra = (speed_mps * 0.04).min(0.55) + if heavy_spin { 0.35 } else { 0.0 };
            let (plume_col, plume_alpha, clod_col) = match surface {
                GroundSprayKind::Snow => (
                    [0.86, 0.91, 0.98],
                    if heavy_spin { 0.66 } else { 0.54 },
                    [0.93, 0.96, 1.0],
                ),
                GroundSprayKind::Water => (
                    [0.58, 0.72, 0.84],
                    if heavy_spin { 0.56 } else { 0.44 },
                    [0.64, 0.78, 0.90],
                ),
                GroundSprayKind::WetMud => (
                    [0.32, 0.36, 0.41],
                    if heavy_spin { 0.50 } else { 0.38 },
                    [0.10, 0.08, 0.06],
                ),
                GroundSprayKind::Dry => (
                    [0.24, 0.19, 0.13],
                    if heavy_spin { 0.58 } else { 0.46 },
                    [0.18, 0.13, 0.09],
                ),
            };
            let dust = Particle {
                pos_world: tpos,
                vel: [
                    -vvel.x * 0.22 + pool.rand_signed() * 0.70,
                    0.50 + pool.next_rand() * 0.65 + if heavy_spin { 0.40 } else { 0.0 },
                    -vvel.z * 0.22 + pool.rand_signed() * 0.70,
                ],
                size: 0.24 + pool.next_rand() * 0.09,
                grow_rate: 0.68 + extra * 0.52,
                color_hdr: plume_col,
                alpha: plume_alpha,
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: if matches!(surface, GroundSprayKind::Water) {
                    1.6
                } else {
                    -0.18
                },
                drag: 1.75,
                age: 0.0,
                lifetime: match surface {
                    GroundSprayKind::Snow => 1.05 + pool.next_rand() * 0.55,
                    GroundSprayKind::Water => 0.55 + pool.next_rand() * 0.30,
                    _ => 0.85 + pool.next_rand() * 0.50,
                },
                soft_fade: 0.6,
            };
            pool.push(dust);

            // Surface-specific pixel droplets: snow powder spray, water fan + ripple, or wet rain spray.
            match surface {
                GroundSprayKind::Snow => {
                    let count = if heavy_spin || speed_mps > 3.5 { 2 } else { 1 };
                    for _ in 0..count {
                        let flake = Particle {
                            pos_world: [
                                tpos[0] + f64::from(pool.rand_signed() * 0.18),
                                tpos[1] + 0.08,
                                tpos[2] + f64::from(pool.rand_signed() * 0.18),
                            ],
                            vel: [
                                -vvel.x * 0.32 + pool.rand_signed() * 1.6,
                                1.1 + pool.next_rand() * 1.9,
                                -vvel.z * 0.32 + pool.rand_signed() * 1.6,
                            ],
                            size: 0.022 + pool.next_rand() * 0.018,
                            grow_rate: 0.0,
                            color_hdr: [0.94, 0.97, 1.03],
                            alpha: 0.86,
                            kind: ParticleKind::Snow,
                            rot_rad: pool.next_rand() * std::f32::consts::TAU,
                            gravity: 4.8,
                            drag: 1.2,
                            age: 0.0,
                            lifetime: 0.62 + pool.next_rand() * 0.38,
                            soft_fade: 0.0,
                        };
                        pool.push(flake);
                    }
                }
                GroundSprayKind::Water | GroundSprayKind::WetMud => {
                    let splash_cnt = if surface == GroundSprayKind::Water {
                        2
                    } else if heavy_spin || speed_mps > 2.2 {
                        1
                    } else {
                        0
                    };
                    for _ in 0..splash_cnt {
                        let sp_part = Particle {
                            pos_world: [
                                tpos[0] + f64::from(pool.rand_signed() * 0.16),
                                tpos[1] + 0.08,
                                tpos[2] + f64::from(pool.rand_signed() * 0.16),
                            ],
                            vel: [
                                -vvel.x * 0.35 + pool.rand_signed() * 1.8,
                                1.35 + pool.next_rand() * (if surface == GroundSprayKind::Water { 2.4 } else { 1.6 }),
                                -vvel.z * 0.35 + pool.rand_signed() * 1.8,
                            ],
                            size: 0.085 + pool.next_rand() * 0.055,
                            grow_rate: 0.06,
                            color_hdr: if surface == GroundSprayKind::Water {
                                [0.62, 0.78, 0.94]
                            } else {
                                [0.46, 0.58, 0.72]
                            },
                            alpha: if surface == GroundSprayKind::Water { 0.84 } else { 0.68 },
                            kind: ParticleKind::Splash,
                            rot_rad: 0.0,
                            gravity: 9.8,
                            drag: 0.55,
                            age: 0.0,
                            lifetime: 0.38 + pool.next_rand() * 0.24,
                            soft_fade: 0.0,
                        };
                        pool.push(sp_part);
                    }
                    if surface == GroundSprayKind::Water {
                        pool.push(Particle {
                            pos_world: [tpos[0], tpos[1] + 0.02, tpos[2]],
                            vel: [0.0, 0.0, 0.0],
                            size: 0.18,
                            grow_rate: 1.65,
                            color_hdr: [0.68, 0.84, 0.98],
                            alpha: 0.65,
                            kind: ParticleKind::Ripple,
                            rot_rad: 0.0,
                            gravity: 0.0,
                            drag: 0.0,
                            age: 0.0,
                            lifetime: 0.42,
                            soft_fade: 0.0,
                        });
                    }
                }
                GroundSprayKind::Dry => {}
            }

            // Kick up voxel dirt/mud/snow clods when moving briskly or spinning tracks/wheels.
            if (heavy_spin || speed_mps > 2.4) && surface != GroundSprayKind::Water {
                let clod = Particle {
                    pos_world: tpos,
                    vel: [
                        -vvel.x * 0.26 + pool.rand_signed() * 1.45,
                        1.4 + pool.next_rand() * 1.8,
                        -vvel.z * 0.26 + pool.rand_signed() * 1.45,
                    ],
                    size: 0.055 + pool.next_rand() * 0.04,
                    grow_rate: 0.0,
                    color_hdr: clod_col,
                    alpha: 1.0,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 14.0,
                    drag: 0.3,
                    age: 0.0,
                    lifetime: 0.65 + pool.next_rand() * 0.45,
                    soft_fade: 0.0,
                };
                pool.push(clod);
            }
        }
        for (lpos, impact_spd) in landing_jobs {
            let l_surface = sample_ground_spray(
                columns.as_deref(),
                blocks.as_deref(),
                lpos,
                atm_wetness,
                atm_rain,
                atm_snow,
            );
            let land_col = match l_surface {
                GroundSprayKind::Snow => [0.88, 0.93, 0.99],
                GroundSprayKind::Water => [0.60, 0.74, 0.88],
                GroundSprayKind::WetMud => [0.22, 0.23, 0.25],
                GroundSprayKind::Dry => [0.25, 0.20, 0.14],
            };
            for i in 0..8 {
                let a = (i as f32 / 8.0) * std::f32::consts::TAU;
                let ldust = Particle {
                    pos_world: [
                        lpos[0] + f64::from(a.cos() * 1.6),
                        lpos[1] + 0.15,
                        lpos[2] + f64::from(a.sin() * 1.6),
                    ],
                    vel: [
                        a.cos() * (1.8 + impact_spd * 0.35),
                        0.6 + pool.next_rand() * 0.5,
                        a.sin() * (1.8 + impact_spd * 0.35),
                    ],
                    size: 0.35,
                    grow_rate: 0.95,
                    color_hdr: land_col,
                    alpha: 0.56,
                    kind: ParticleKind::Smoke,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.15,
                    drag: 1.8,
                    age: 0.0,
                    lifetime: 1.15,
                    soft_fade: 0.7,
                };
                pool.push(ldust);
            }
        }

        // Detached flying turrets leave dark smoke trails.
        pool.vehicle_fire_accum_s += dt;
        if pool.vehicle_fire_accum_s >= 0.12 {
            pool.vehicle_fire_accum_s = 0.0;
            for td in ws.detached_turrets.values() {
                if !td.state.resting {
                    let tsmoke = Particle {
                        pos_world: [td.state.pos.x, td.state.pos.y + 0.5, td.state.pos.z],
                        vel: [0.0, 1.2, 0.0],
                        size: 0.85,
                        grow_rate: 1.0,
                        color_hdr: [0.10, 0.095, 0.09],
                        alpha: 0.72,
                        kind: ParticleKind::Smoke,
                        rot_rad: pool.next_rand() * std::f32::consts::TAU,
                        gravity: -0.25,
                        drag: 1.0,
                        age: 0.0,
                        lifetime: 1.6,
                        soft_fade: 0.8,
                    };
                    pool.push(tsmoke);
                }
            }
        }
    }

    pool.step_with_wind(dt, wind_xz, |b| {
        if let (Some(columns), Some(blocks)) = (columns.as_deref(), blocks.as_deref()) {
            columns.block(BlockPos::new(b.x, b.y, b.z)).is_ok_and(|id| {
                let flags = blocks.state(id).flags;
                !flags.contains(BlockStateFlags::IS_AIR)
                    && flags.contains(BlockStateFlags::IS_SOLID_RENDER)
            })
        } else {
            false
        }
    });
}

fn extract_vfx(
    main: Res<MainWorld>,
    mut extracted: ResMut<ExtractedVfx>,
    uploads: Option<Res<Uploads>>,
    mut sprite_cache: ResMut<BlockSpriteCache>,
) {
    extracted.particles.clear();
    extracted.particle_lights.clear();
    extracted.block_chips.clear();
    extracted.block_chip_lights.clear();
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(atm) = main.get_resource::<Sector0AtmosphereState>() {
        extracted.rain_level = atm.rain_level;
        extracted.thunder_level = atm.thunder_level;
        extracted.combat_haze = atm.combat_haze;
        extracted.blizzard_haze = atm.blizzard_haze;
    }
    if let Some(time) = main.get_resource::<Time>() {
        extracted.time_sec = time.elapsed_secs();
    }
    if let Some(pool) = main.get_resource::<Sector0VfxPool>() {
        extracted.particles.extend(pool.particles.iter().cloned());
        let spark_room = MAX_PARTICLES.saturating_sub(extracted.particles.len());
        extracted.particles.extend(
            pool.ricochet_sparks
                .iter()
                .take(spark_room)
                .map(explosion::RicochetSpark::to_particle),
        );
        extracted.block_chips.extend(pool.block_chips.iter().cloned());
    }
    // Peek newly meshed terrain placements once to populate BlockStateId -> (sprite_id, tint_idx)
    // without perturbing mcrs's upload queue order or backpressure.
    if let (Some(queue), Some(columns)) = (uploads.as_deref(), main.get_resource::<ColumnStore>()) {
        for _ in 0..queue.waiting() {
            let Some(upload) = queue.pop() else { break };
            if let Upload::Geometry(p) = &upload {
                sprite_cache.observe_placement(p, columns);
            }
            queue.push(upload);
        }
    }
    // Live 3D vehicle projectile tracers, client small-arms tracers, and caliber shell casings.
    if let Some(ws) = main.get_resource::<Sector0ClientWorldState>() {
        gunfire::emit_vehicle_tracers(ws, &mut extracted.particles);
    }
    if let Some(phys) = main.get_resource::<SecondaryPhysicsState>() {
        gunfire::emit_bullet_tracers(phys, &mut extracted.particles);
        gunfire::emit_shell_casings(phys, &mut extracted.particles);
    }
    // Ambient weather only borrows unused capacity after gameplay particles.
    rain::emit(&main, &mut extracted);
    // Sample packed local voxel (block << 4 | sky) lighting for non-emissive particles so impact
    // dust, smoke, blood mist, and debris match dark rooms and torchlight instead of self-glowing.
    let columns = main.get_resource::<ColumnStore>();
    let ex = &mut *extracted;
    ex.particle_lights.reserve(ex.particles.len());
    for p in &ex.particles {
        let light = match p.kind {
            ParticleKind::Smoke
            | ParticleKind::VoxelClod
            | ParticleKind::Rain
            | ParticleKind::Splash
            | ParticleKind::Ripple
            | ParticleKind::Snow => columns
                .and_then(|c| {
                    c.light(BlockPos::new(
                        p.pos_world[0].floor() as i32,
                        p.pos_world[1].floor() as i32,
                        p.pos_world[2].floor() as i32,
                    ))
                    .ok()
                })
                .unwrap_or(0x0F),
            _ => 0xFF,
        };
        ex.particle_lights.push(light);
    }
    ex.block_chip_lights.reserve(ex.block_chips.len());
    for c in &ex.block_chips {
        let light = columns
            .and_then(|col| {
                col.light(BlockPos::new(
                    c.pos_world[0].floor() as i32,
                    c.pos_world[1].floor() as i32,
                    c.pos_world[2].floor() as i32,
                ))
                .ok()
            })
            .unwrap_or(0x0F);
        ex.block_chip_lights.push(light);
    }
    if let Some(probe) = main.get_resource::<crate::qa_bridge::weather::WeatherProbe>() {
        probe.publish(&extracted.particles, extracted.particles.capacity());
    }
}

fn create_vfx_pipeline(device: &wgpu::Device) -> VfxGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_vfx_particle_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/vfx_particle.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_vfx_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_vfx_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let make_pipe = |label: &str, blend: Option<wgpu::BlendState>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(DEPTH_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: Sector0HdrTarget::FORMAT,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };

    let opaque_pipeline = make_pipe("sector0_vfx_opaque_pipeline", None);
    // Smoke updates destination alpha as transmittance: dst_a' = dst_a * (1 - src_a) so post_final
    // attenuates sky godrays and FLIR thermal heat cleanly through smoke plumes!
    let smoke_pipeline = make_pipe(
        "sector0_vfx_smoke_pipeline",
        Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        }),
    );
    let additive_pipeline = make_pipe(
        "sector0_vfx_additive_pipeline",
        Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        }),
    );
    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vfx_uniforms"),
        size: std::mem::size_of::<VfxUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let instances_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vfx_instances"),
        size: (MAX_PARTICLES * std::mem::size_of::<ParticleInstanceGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    VfxGpuPipeline {
        opaque_pipeline,
        smoke_pipeline,
        additive_pipeline,
        bgl,
        uniform_buf,
        instances_buf,
    }
}

fn create_block_chip_pipeline(
    device: &wgpu::Device,
    cache: &PipelineCache,
    vfx_bgl: &wgpu::BindGroupLayout,
    terrain: &Terrain,
) -> BlockChipGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_vfx_block_chip_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/vfx_block_chip.wgsl").into()),
    });
    let tiles_bgl = cache.get_bind_group_layout(terrain.draw_layout());
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_vfx_block_chip_layout"),
        bind_group_layouts: &[Some(vfx_bgl), Some(&tiles_bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_vfx_block_chip_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: Sector0HdrTarget::FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let instances_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vfx_block_chip_instances"),
        size: (MAX_BLOCK_CHIPS * std::mem::size_of::<BlockChipInstanceGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    BlockChipGpuPipeline {
        pipeline,
        instances_buf,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_vfx_pass(
    mut commands: Commands,
    extracted: Res<ExtractedVfx>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<VfxGpuPipeline>>,
    terrain: Option<Res<Terrain>>,
    pipeline_cache: Res<PipelineCache>,
    sprite_cache: Res<BlockSpriteCache>,
    chip_pipe_opt: Option<Res<BlockChipGpuPipeline>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_vfx_pipeline(wgpu_dev));
        return;
    }
    let Some(pipe) = pipe_opt else {
        return;
    };
    if chip_pipe_opt.is_none()
        && let Some(t) = terrain.as_deref()
    {
        commands.insert_resource(create_block_chip_pipeline(
            wgpu_dev,
            &pipeline_cache,
            &pipe.bgl,
            t,
        ));
    }
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline
        || !plan.enable_vfx
        || (extracted.particles.is_empty() && extracted.block_chips.is_empty())
    {
        return;
    }
    let (Some(frame_view), Some(depth_copy), Some(hdr_target)) =
        (frame_view, depth_copy, hdr_target)
    else {
        return;
    };

    let cam_sec = frame_view.camera_section;
    let cam_off = Vec3::new(
        frame_view.camera_offset.x,
        frame_view.camera_offset.y,
        frame_view.camera_offset.z,
    );
    let mut opaque_parts: Vec<ParticleInstanceGpu> = Vec::new();
    let mut weather_parts: Vec<ParticleInstanceGpu> = Vec::new();
    let mut smoke_parts: Vec<(f32, ParticleInstanceGpu)> = Vec::new();
    let mut additive_parts: Vec<ParticleInstanceGpu> = Vec::new();

    let daylight = sky.as_deref().map_or(1., |sky| {
        super::atmosphere::field_daylight(sky.uniform.angles[0], sky.uniform.sky_light[3])
    });
    for (idx, p) in extracted.particles.iter().take(MAX_PARTICLES).enumerate() {
        let rel = Vec3::new(
            (p.pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
            (p.pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
            (p.pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
        );
        let age_01 = (p.age / p.lifetime).clamp(0.0, 1.0);
        // Java Sector0VfxRenderer lifecycle curves: smooth fade-in & gradual organic fade-out.
        let fade = match p.kind {
            ParticleKind::Smoke => {
                let fi = (age_01 / 0.10).clamp(0.0, 1.0);
                let fade_in = fi * fi * (3.0 - 2.0 * fi);
                let fade_out = ((1.0 - age_01) / 0.85).clamp(0.0, 1.0).powf(1.85);
                fade_in * fade_out
            }
            ParticleKind::Fireball | ParticleKind::FlameJet => {
                let fi = (age_01 / 0.14).clamp(0.0, 1.0);
                let fade_in = fi * fi * (3.0 - 2.0 * fi);
                let fo = ((age_01 - 0.25) / 0.75).clamp(0.0, 1.0);
                let fade_out = 1.0 - fo * fo * (3.0 - 2.0 * fo);
                fade_in * fade_out
            }
            ParticleKind::Lightning => 1.0,
            _ => (1.0 - age_01 * age_01).clamp(0.0, 1.0),
        };
        let mut snow_stretch = 0.0_f32;
        let axis_len = match p.kind {
            ParticleKind::Rain => [p.vel[0], -1.0, p.vel[2], p.vel[1]],
            ParticleKind::Lightning => {
                let v = Vec3::from_array(p.vel);
                let len = v.length().clamp(0.35, 24.0);
                let dir = v.normalize_or(Vec3::NEG_Y);
                [dir.x, dir.y, dir.z, len]
            }
            ParticleKind::Snow if p.soft_fade > 0.05 => {
                let dir = Vec3::from_array(p.vel).normalize_or(Vec3::new(0.8, -0.04, 0.6));
                let half_len = p.grow_rate.clamp(0.20, 1.25);
                [dir.x, dir.y, dir.z, half_len]
            }
            ParticleKind::Snow => {
                let v = Vec3::from_array(p.vel);
                let horiz = v.x.hypot(v.z);
                if horiz > 1.6 {
                    let stretch = ((horiz - 1.6) * 0.45).clamp(0.0, 1.0);
                    snow_stretch = stretch;
                    let dir = v.normalize_or(Vec3::new(0.6, -0.6, 0.45));
                    let half_len = (p.size * (1.0 + 1.45 * stretch)).clamp(p.size, p.size.max(0.052));
                    [dir.x, dir.y, dir.z, half_len]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                }
            }
            ParticleKind::Spark => {
                let v = Vec3::from_array(p.vel);
                let spd = v.length();
                if spd > 0.35 {
                    let dir = v / spd;
                    let half_len = (p.size * 1.6 + spd * 0.022).clamp(p.size * 1.6, 0.42);
                    [dir.x, dir.y, dir.z, half_len]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                }
            }
            ParticleKind::Tracer => {
                let v = Vec3::from_array(p.vel);
                let len = v.length().clamp(0.25, 6.0);
                let dir = v.normalize_or(Vec3::NEG_Z);
                [dir.x, dir.y, dir.z, len]
            }
            ParticleKind::FlameJet => {
                let v = Vec3::from_array(p.vel);
                let dir = v.normalize_or(Vec3::NEG_Z);
                let half_len = (v.length() * (0.85 + age_01 * 0.45)).clamp(0.22, 3.2);
                [dir.x, dir.y, dir.z, half_len]
            }
            ParticleKind::VoxelClod
                if p.gravity == 0.0 && Vec3::from_array(p.vel).length_squared() > 1e-5 =>
            {
                let v = Vec3::from_array(p.vel);
                let len = v.length().clamp(0.008, 0.40);
                let dir = v.normalize_or(Vec3::X);
                [dir.x, dir.y, dir.z, len]
            }
            _ => [0.0, 0.0, 0.0, 0.0],
        };
        let flir_active = matches!(
            extracted.config.optics,
            OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot
        );
        // Light dust/exhaust plumes stay partially transparent in FLIR while dense multispectral
        // smoke screens (alpha >= 0.80) stay opaque and block thermal signatures.
        let flir_alpha_scale = if flir_active && p.kind == ParticleKind::Smoke && p.alpha < 0.80 {
            0.42
        } else {
            1.0
        };
        let packed_light = extracted.particle_lights.get(idx).copied().unwrap_or(0x0F);
        let sky_l = (f32::from(packed_light & 0x0F) / 15.0).powf(1.35);
        let blk_l = (f32::from(packed_light >> 4) / 15.0).powf(1.7);
        let voxel_rgb = |day_floor: f32, flir_mult: f32| -> [f32; 3] {
            if flir_active {
                return [flir_mult; 3];
            }
            let sky_lit = sky_l * (day_floor + (1.0 - day_floor) * daylight);
            [
                (sky_lit * 0.96 + blk_l * 1.12 + 0.025).min(1.35),
                (sky_lit * 0.99 + blk_l * 0.84 + 0.025).min(1.30),
                (sky_lit * 1.06 + blk_l * 0.52 + 0.030).min(1.30),
            ]
        };
        let tint_rgb = match p.kind {
            ParticleKind::Snow => voxel_rgb(0.24, 0.18),
            ParticleKind::Rain | ParticleKind::Ripple | ParticleKind::Splash => {
                voxel_rgb(0.16, 0.18)
            }
            ParticleKind::VoxelClod => voxel_rgb(0.18, 0.35),
            ParticleKind::Smoke => voxel_rgb(0.14, 1.0),
            _ => [1.0, 1.0, 1.0],
        };
        let inst = ParticleInstanceGpu {
            pos_size: [rel.x, rel.y, rel.z, p.size],
            color_alpha: [
                p.color_hdr[0] * tint_rgb[0],
                p.color_hdr[1] * tint_rgb[1],
                p.color_hdr[2] * tint_rgb[2],
                (p.alpha * fade * flir_alpha_scale).clamp(0.0, 1.0),
            ],
            meta: [
                p.kind as u32 as f32,
                p.rot_rad,
                if p.kind == ParticleKind::Snow && p.soft_fade <= 0.05 {
                    snow_stretch
                } else {
                    age_01
                },
                p.soft_fade,
            ],
            axis_len,
        };
        match p.kind {
            ParticleKind::VoxelClod => opaque_parts.push(inst),
            ParticleKind::Smoke => smoke_parts.push((rel.distance_squared(cam_off), inst)),
            ParticleKind::Rain
            | ParticleKind::Ripple
            | ParticleKind::Splash
            | ParticleKind::Snow => weather_parts.push(inst),
            ParticleKind::Fireball
            | ParticleKind::ShockRing
            | ParticleKind::Spark
            | ParticleKind::Tracer
            | ParticleKind::FlameJet
            | ParticleKind::Lightning => additive_parts.push(inst),
        }
    }
    // Sort ONLY translucent smoke puffs (~<200); keep up to 16k rain/snow/splash particles unsorted.
    if smoke_parts.len() > 1 {
        smoke_parts.sort_by(|a, b| b.0.total_cmp(&a.0));
    }

    let opaque_count = opaque_parts.len() as u32;
    let smoke_count = (weather_parts.len() + smoke_parts.len()) as u32;
    let additive_count = additive_parts.len() as u32;
    let total = opaque_count + smoke_count + additive_count;

    let mut chip_gpu: Vec<BlockChipInstanceGpu> = Vec::new();
    let flir_active = matches!(
        extracted.config.optics,
        OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot
    );
    if chip_pipe_opt.is_some() && terrain.is_some() && !extracted.block_chips.is_empty() {
        let origin_x = (cam_sec.x * 16) as u32;
        let origin_z = (cam_sec.z * 16) as u32;
        chip_gpu.reserve(extracted.block_chips.len().min(MAX_BLOCK_CHIPS));
        for (idx, c) in extracted.block_chips.iter().take(MAX_BLOCK_CHIPS).enumerate() {
            let rel = Vec3::new(
                (c.pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
                (c.pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
                (c.pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
            );
            let age_01 = (c.age / c.lifetime).clamp(0.0, 1.0);
            let alpha = (1.0 - age_01 * age_01 * 0.65).clamp(0.0, 1.0);
            let packed_light = extracted.block_chip_lights.get(idx).copied().unwrap_or(0x0F);
            let sky_l = (f32::from(packed_light & 0x0F) / 15.0).powf(1.35);
            let blk_l = (f32::from(packed_light >> 4) / 15.0).powf(1.7);
            let light_rgb = if flir_active {
                [0.32; 3]
            } else {
                let sky_lit = sky_l * (0.18 + 0.82 * daylight);
                [
                    (sky_lit * 0.96 + blk_l * 1.12 + 0.03).min(1.35),
                    (sky_lit * 0.99 + blk_l * 0.84 + 0.03).min(1.30),
                    (sky_lit * 1.06 + blk_l * 0.52 + 0.035).min(1.30),
                ]
            };
            let (sprite_id, tint_idx) = sprite_cache
                .by_state
                .get(&c.block_state)
                .map_or((0xFFFF_u32, 0_u32), |&(sp, ti, _)| (u32::from(sp), u32::from(ti)));
            let color_light = if sprite_id >= 0xFFFF {
                [
                    c.fallback_rgb[0] * light_rgb[0],
                    c.fallback_rgb[1] * light_rgb[1],
                    c.fallback_rgb[2] * light_rgb[2],
                    alpha,
                ]
            } else {
                [light_rgb[0], light_rgb[1], light_rgb[2], alpha]
            };
            chip_gpu.push(BlockChipInstanceGpu {
                pos_size: [rel.x, rel.y, rel.z, c.size],
                light_alpha: color_light,
                atlas_origin: [sprite_id, tint_idx, origin_x, origin_z],
                crop_world_xz: [c.uv_crop[0], c.uv_crop[1], rel.x, rel.z],
            });
        }
    }
    let chip_count = chip_gpu.len() as u32;
    if total == 0 && chip_count == 0 {
        return;
    }

    if total > 0 {
        let mut flat: Vec<ParticleInstanceGpu> = Vec::with_capacity(total as usize);
        flat.extend(opaque_parts);
        flat.extend(weather_parts);
        flat.extend(smoke_parts.into_iter().map(|(_, g)| g));
        flat.extend(additive_parts);
        queue.write_buffer(&pipe.instances_buf, 0, bytemuck::cast_slice(&flat));
    }
    if let (Some(cp), true) = (chip_pipe_opt.as_deref(), chip_count > 0) {
        queue.write_buffer(&cp.instances_buf, 0, bytemuck::cast_slice(&chip_gpu));
    }

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();
    // Extract camera right/up vectors from inverse view-projection at screen center.
    let c0 = rel_from_clip.project_point3(Vec3::new(0.0, 0.0, 0.5));
    let cr = rel_from_clip.project_point3(Vec3::new(0.1, 0.0, 0.5));
    let cu = rel_from_clip.project_point3(Vec3::new(0.0, 0.1, 0.5));
    let cam_right = (cr - c0).normalize_or_zero();
    let cam_up = (cu - c0).normalize_or_zero();

    let fog_rgb = if let Some(sky) = sky.as_deref() {
        let clamp_f = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        let srgb_to_lin = |c: f32| {
            let x = c.clamp(0.0, 1.0);
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        let base = [
            srgb_to_lin(clamp_f(sky.uniform.fog[0], 0.05, 1.0, 0.72)),
            srgb_to_lin(clamp_f(sky.uniform.fog[1], 0.06, 1.0, 0.83)),
            srgb_to_lin(clamp_f(sky.uniform.fog[2], 0.08, 1.0, 0.96)),
        ];
        let haze = extracted.combat_haze.clamp(0.0, 1.0) * 0.55;
        [
            base[0] + (0.42 - base[0]) * haze,
            base[1] + (0.40 - base[1]) * haze,
            base[2] + (0.37 - base[2]) * haze,
        ]
    } else {
        [0.52, 0.68, 0.86]
    };
    let fog_density = if plan.enable_atmosphere && extracted.config.optics == OpticsMode::None {
        0.0032
            * (1.0
                + extracted.rain_level * 1.4
                + extracted.combat_haze * 1.8
                + extracted.blizzard_haze * 3.2)
            * 0.72
    } else {
        0.0
    };

    let u = VfxUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        cam_right: [cam_right.x, cam_right.y, cam_right.z, 0.0],
        cam_up: [cam_up.x, cam_up.y, cam_up.z, 0.0],
        cam_pos_time: [cam_off.x, cam_off.y, cam_off.z, extracted.time_sec],
        viewport: [hdr_target.size.x as f32, hdr_target.size.y as f32, 0.0, 0.0],
        fog_color_density: [fog_rgb[0], fog_rgb[1], fog_rgb[2], fog_density],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_vfx_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: pipe.instances_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
        ],
    });

    let chip_bg = if let (Some(cp), true) = (chip_pipe_opt.as_deref(), chip_count > 0) {
        Some(wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_vfx_block_chip_bg"),
            layout: &pipe.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: pipe.uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: cp.instances_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&depth_copy.view),
                },
            ],
        }))
    } else {
        None
    };

    let gpu_time = details.begin(wgpu_dev, "particles");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_vfx_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_copy.view,
                // depth_ops: None marks attachment DEPTH_STENCIL_READ so depth_copy can also be sampled.
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    if let (Some(cp), Some(cbg), Some(t)) =
        (chip_pipe_opt.as_deref(), chip_bg.as_ref(), terrain.as_deref())
    {
        pass.set_pipeline(&cp.pipeline);
        pass.set_bind_group(0, cbg, &[]);
        pass.set_bind_group(1, t.draw_bind_group(), &[]);
        pass.draw(0..6, 0..chip_count);
    }
    if total > 0 {
        pass.set_bind_group(0, &bg, &[]);
        if opaque_count > 0 {
            pass.set_pipeline(&pipe.opaque_pipeline);
            pass.draw(0..6, 0..opaque_count);
        }
        let smoke_start = opaque_count;
        let smoke_end = smoke_start + smoke_count;
        if smoke_count > 0 {
            pass.set_pipeline(&pipe.smoke_pipeline);
            pass.draw(0..6, smoke_start..smoke_end);
        }
        let add_start = smoke_end;
        let add_end = add_start + additive_count;
        if additive_count > 0 {
            pass.set_pipeline(&pipe.additive_pipeline);
            pass.draw(0..6, add_start..add_end);
        }
    }
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_samples_only_advertise_the_frame_already_applied_to_the_pool() {
        let mut pool = Sector0VfxPool::default();
        let mut snapshot = sector0_protocol::EnvironmentSnapshot {
            generation: 5,
            sequence: 42,
            decor: 12,
            clouds: vec![sector0_protocol::EnvironmentCloud {
                event: sector0_protocol::SmokeCloudMsg {
                    cloud_id: 1,
                    vehicle_id: 0,
                    center: [0.; 3],
                    velocity: [0.; 3],
                    radius_m: 3.,
                    duration_s: 20.,
                    blocks_thermal: true,
                },
                age_ticks: 40,
                density: Some(Box::new([192; 512])),
            }],
        };
        pool.apply_cloud_frame(5, Some(&snapshot));
        snapshot.sequence += 4;
        snapshot.clouds[0].density = None;
        assert_eq!(pool.cloud_stamp, (5, Some(42)));
        assert_eq!(pool.smoke_clouds[0].density_info().2, 192 * 512);
        pool.apply_cloud_frame(5, Some(&snapshot));
        assert_eq!(pool.cloud_stamp, (5, Some(46)));
        assert_eq!(pool.smoke_clouds[0].density_info().2, 255 * 512);
        pool.apply_cloud_frame(6, None);
        assert!(pool.smoke_clouds.is_empty());
        assert_eq!(pool.cloud_stamp, (6, None));
    }

    #[test]
    fn test_vfx_pool_enforces_16384_cap_and_finite_physics() {
        let mut pool = Sector0VfxPool::default();
        for _ in 0..400 {
            pool.spawn_explosion([0.0, -59.0, 0.0], 3.0, None, None);
        }
        assert!(pool.particles.len() <= MAX_PARTICLES);
        pool.step(f32::NAN, |_| false);
        pool.step(0.016, |b| b.y < -60);
        for p in &pool.particles {
            assert!(p.pos_world.iter().all(|v| v.is_finite()));
            assert!(p.vel.iter().all(|v| v.is_finite()));
            assert!(p.size.is_finite());
        }
    }

    #[test]
    fn vfx_particle_wgsl_validates() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        for (name, src) in [
            ("vfx_particle.wgsl", include_str!("../shaders/vfx_particle.wgsl")),
            ("vfx_block_chip.wgsl", include_str!("../shaders/vfx_block_chip.wgsl")),
            ("viewmodel.wgsl", include_str!("../shaders/viewmodel.wgsl")),
            ("decal.wgsl", include_str!("../shaders/decal.wgsl")),
        ] {
            let module = wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
        }
    }

    #[test]
    fn lightning_bolt_spawns_five_distinct_patterns_without_shock_ring() {
        let mut counts = Vec::new();
        for pattern in LightningPattern::ALL {
            let mut pool = Sector0VfxPool::default();
            let mut lights = Sector0DynamicLights::default();
            pool.spawn_lightning_with_pattern([12.0, -60.0, -24.0], pattern, Some(&mut lights));
            let bolts = pool
                .particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Lightning)
                .count();
            let sparks = pool
                .particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Spark)
                .count();
            let rings = pool
                .particles
                .iter()
                .filter(|p| p.kind == ParticleKind::ShockRing)
                .count();
            assert_eq!(rings, 0, "{pattern:?} must not emit ground shockwave ring");
            assert!(bolts >= 50, "{pattern:?}: expected >=50 bolt segments, got {bolts}");
            assert!(sparks >= 18, "{pattern:?}: expected >=18 sparks, got {sparks}");
            counts.push((pattern, bolts));

            // Stepping anchors lightning ribbons in place while expiring them cleanly after 0.40s.
            let before = pool.particles[0].pos_world;
            pool.step(0.05, |_| false);
            assert_eq!(pool.particles[0].pos_world, before);
            for _ in 0..10 {
                pool.step(0.05, |_| false);
            }
            assert!(
                pool.particles
                    .iter()
                    .all(|p| p.kind != ParticleKind::Lightning)
            );
        }
        // Verify consecutive `spawn_lightning` calls cycle cleanly across all 5 distinct patterns.
        let mut pool = Sector0VfxPool::default();
        let mut widths = Vec::new();
        for _ in 0..5 {
            pool.particles.clear();
            pool.spawn_lightning([0.0, -60.0, -25.0], None);
            assert!(pool.particles.iter().all(|p| p.kind != ParticleKind::ShockRing));
            widths.push(pool.particles[0].size);
        }
        let unique_widths = widths
            .iter()
            .map(|w| (w * 100.0).round() as i32)
            .collect::<std::collections::HashSet<_>>();
        assert!(
            unique_widths.len() >= 3,
            "consecutive strikes should vary bolt profiles, widths={widths:?}"
        );
    }

    #[test]
    fn ground_spray_classifies_water_snow_wet_mud_and_dry_surfaces() {
        assert_eq!(
            classify_surface_kind(true, true, 1.0, 1.0, 1.0),
            GroundSprayKind::Water
        );
        assert_eq!(
            classify_surface_kind(false, true, 0.0, 0.0, 0.0),
            GroundSprayKind::Snow
        );
        assert_eq!(
            classify_surface_kind(false, false, 0.5, 0.0, 0.0),
            GroundSprayKind::WetMud
        );
        assert_eq!(
            classify_surface_kind(false, false, 0.0, 0.8, 0.0),
            GroundSprayKind::WetMud
        );
        assert_eq!(
            classify_surface_kind(false, false, 0.1, 0.0, 0.0),
            GroundSprayKind::Dry
        );
    }

    #[test]
    fn snow_stretch_clamp_never_panics_for_large_spray_flakes() {
        for size in [0.008_f32, 0.025, 0.052, 0.065, 0.12] {
            for stretch in [0.0_f32, 0.5, 1.0] {
                let half_len = (size * (1.0 + 1.45 * stretch)).clamp(size, size.max(0.052));
                assert!(half_len >= size && half_len.is_finite());
            }
        }
    }

    #[test]
    fn small_arms_shooter_heat_activates_bore_wisp_emitter() {
        let mut pool = Sector0VfxPool::default();
        let h1 = pool.record_small_arms_shot_heat(7, [0.0, 65.0, 0.0], [0.0, 0.0, -1.0], 0, false);
        assert!(h1 < 0.22);
        assert!(pool.bore_wisps.is_empty());

        let mut last_heat = h1;
        for _ in 0..4 {
            last_heat =
                pool.record_small_arms_shot_heat(7, [0.0, 65.0, 0.0], [0.0, 0.0, -1.0], 0, false);
        }
        assert!(last_heat > 0.22, "expected heat > 0.22, got {last_heat}");
        assert!(
            pool.bore_wisps.iter().any(|bw| !bw.is_cannon),
            "expected small-arms BoreWispEmitter after sustained firing"
        );

        let wind = [1.2, 0.9];
        pool.step_bore_wisps(0.16, wind);
        assert!(
            pool.particles
                .iter()
                .any(|p| p.kind == ParticleKind::Smoke && p.vel[0] > 0.15),
            "bore wisp should emit wind-drifted smoke"
        );
        for _ in 0..40 {
            pool.step_bore_wisps(0.1, wind);
        }
        assert!(pool.bore_wisps.is_empty());
    }

    #[test]
    fn prone_muzzle_dust_and_close_wall_dust_respect_bounds_and_materials() {
        let mut pool = Sector0VfxPool::default();
        // Too high above ground (> 0.85 m): emits nothing.
        pool.spawn_prone_muzzle_dust(
            [0.0, 65.2, 0.0],
            [0.0, 0.0, -1.0],
            64.0,
            gunfire::ImpactSurface::DirtDry,
            0,
            false,
        );
        assert!(pool.particles.is_empty());

        // Prone height (0.35 m above snow): emits snow powder & smoke.
        pool.spawn_prone_muzzle_dust(
            [0.0, 64.35, 0.0],
            [0.0, 0.0, -1.0],
            64.0,
            gunfire::ImpactSurface::Snow,
            0,
            false,
        );
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Snow));
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Smoke));

        // Close wall dust skips flesh (tag 8) and emits dust + block chips for concrete (tag 5).
        pool.particles.clear();
        pool.block_chips.clear();
        pool.spawn_close_wall_dust([1.0, 65.0, 1.0], [0.0, 0.0, 1.0], 8, None, None);
        assert!(pool.particles.is_empty() && pool.block_chips.is_empty());

        pool.spawn_close_wall_dust(
            [1.0, 65.0, 1.0],
            [0.0, 0.0, 1.0],
            VoxelMaterialClass::StoneConcrete.wire_tag(),
            None,
            None,
        );
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Smoke));
        assert!(!pool.block_chips.is_empty());
    }
}
