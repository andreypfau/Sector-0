use std::collections::{HashMap, HashSet, VecDeque};

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::render_resource::PipelineCache;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::clock_sync::ClientGameTime;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::{CurrentDimension, JoinedGame};
use mcrs_minecraft_client_world::neighbourhood::Neighbourhood;
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_mesh::pack::{
    FACE_SPRITE, FACE_TINT, QUAD_FACE, QUAD_FACE_BASE, QUAD_X, QUAD_Y, QUAD_Z,
};
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{
    CameraOrigin, DEPTH_COMPARE, FrameView, Placement, Terrain, Upload, Uploads, WorldPass,
};
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::{BlockPos, ColumnPos, LocalPos};
use sector0_data::ModuleKind;
use sector0_data::vehicle::{EngineKind, WeaponRole};
use sector0_protocol::ServerMessage;
use sector0_protocol::messages::{
    BLAST_SOURCE_BACKBLAST, BLAST_SOURCE_EXPLOSION, BLAST_SOURCE_GRENADE_BLAST,
    BLAST_SOURCE_RATO_LAUNCH, BLAST_SOURCE_SHAHED_DETONATION, FLAG_BLOWOUT_VENTING,
    FLAG_ENGINE_DISABLED, FLAG_ESS_ACTIVE, FLAG_FIRE_ACTIVE, FLAG_KNOCKED_OUT,
    FLAG_TURRET_DETACHED, ImpactKind, UAV_FLAG_ENGINE_DAMAGED, UAV_FLAG_FUEL_LEAK,
    UAV_FLAG_ON_FIRE, UavFlightPhase, VehicleCueKind,
};
use sector0_weapons::VoxelMaterialClass;

use crate::infantry::state::ActiveLaserBeam;
use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::render::atmosphere::{LightningStrikeEvent, Sector0AtmosphereState, WorldHeatPlume};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::decal_pass::{DecalEntry, DecalKind, Sector0DecalStore};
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
pub(crate) const SMOKE_MAX_RADIUS_EXPLOSION_M: f32 = 4.5;
pub(crate) const SMOKE_MAX_RADIUS_TRAIL_M: f32 = 2.2;
const VFX_HORIZON_NIGHT: [f32; 3] = [0.0028, 0.0046, 0.0085];

/// Hard upper radius cap for `ParticleKind::Smoke`: gently expanding rocket/exhaust trails
/// (`grow_rate <= 0.85` and `size <= 2.2 m`) cap at `2.2 m`; explosion accents cap at `4.5 m`.
#[inline]
pub(crate) fn smoke_max_radius_m(p: &Particle) -> f32 {
    if p.grow_rate <= 0.85 && p.size <= SMOKE_MAX_RADIUS_TRAIL_M {
        SMOKE_MAX_RADIUS_TRAIL_M
    } else {
        SMOKE_MAX_RADIUS_EXPLOSION_M
    }
}

#[inline]
fn particle_evict_tier(kind: ParticleKind) -> u8 {
    match kind {
        ParticleKind::Smoke
        | ParticleKind::Rain
        | ParticleKind::Snow
        | ParticleKind::Splash
        | ParticleKind::Ripple => 2,
        ParticleKind::VoxelClod | ParticleKind::GlassShard | ParticleKind::ShockRing => 1,
        ParticleKind::Fireball
        | ParticleKind::Spark
        | ParticleKind::FlameJet
        | ParticleKind::Tracer
        | ParticleKind::Lightning
        | ParticleKind::Laser
        | ParticleKind::LaserDot => 0,
    }
}

/// Blends `ParticleKind::Smoke` lighting toward unattenuated self-emission (`1.0`) for
/// warm fire-lit blast smoke so explosion smoke glows warmly at night instead of being
/// crushed ~6x by ambient skylight, cooling smoothly back to `base_tint` as embers fade.
#[inline]
fn smoke_lighting_tint(color_hdr: [f32; 3], base_tint: [f32; 3]) -> [f32; 3] {
    let self_lit = ((color_hdr[0] - color_hdr[2] * 2.35) / 0.55).clamp(0.0, 1.0);
    [
        base_tint[0] + (1.0 - base_tint[0]) * self_lit,
        base_tint[1] + (1.0 - base_tint[1]) * self_lit,
        base_tint[2] + (1.0 - base_tint[2]) * self_lit,
    ]
}

/// Computes linear particle fog color aligned with `hdr_lighting::HORIZON_NIGHT` at night
/// so smoke particles never pick up a bright daytime-grey floor or haze tint after dark.
#[inline]
fn vfx_fog_rgb(
    sky_fog_srgb: Option<[f32; 3]>,
    daylight: f32,
    combat_haze: f32,
    blizzard_haze: f32,
) -> [f32; 3] {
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
    let day = clamp_f(daylight, 0.0, 1.0, 1.0);
    if let Some(sky_fog) = sky_fog_srgb {
        let raw_base = [
            srgb_to_lin(clamp_f(sky_fog[0], 0.005, 1.0, 0.72)),
            srgb_to_lin(clamp_f(sky_fog[1], 0.006, 1.0, 0.83)),
            srgb_to_lin(clamp_f(sky_fog[2], 0.010, 1.0, 0.96)),
        ];
        let base = if day < 0.25 && blizzard_haze < 0.01 {
            let t = (day / 0.25).clamp(0.0, 1.0);
            let s = t * t * (3.0 - 2.0 * t);
            [
                VFX_HORIZON_NIGHT[0] + (raw_base[0] - VFX_HORIZON_NIGHT[0]) * s,
                VFX_HORIZON_NIGHT[1] + (raw_base[1] - VFX_HORIZON_NIGHT[1]) * s,
                VFX_HORIZON_NIGHT[2] + (raw_base[2] - VFX_HORIZON_NIGHT[2]) * s,
            ]
        } else {
            raw_base
        };
        let haze = clamp_f(combat_haze, 0.0, 1.0, 0.0) * 0.55;
        let haze_target = [
            VFX_HORIZON_NIGHT[0] + (0.42 - VFX_HORIZON_NIGHT[0]) * day,
            VFX_HORIZON_NIGHT[1] + (0.40 - VFX_HORIZON_NIGHT[1]) * day,
            VFX_HORIZON_NIGHT[2] + (0.37 - VFX_HORIZON_NIGHT[2]) * day,
        ];
        [
            base[0] + (haze_target[0] - base[0]) * haze,
            base[1] + (haze_target[1] - base[1]) * haze,
            base[2] + (haze_target[2] - base[2]) * haze,
        ]
    } else {
        [
            VFX_HORIZON_NIGHT[0] + (0.52 - VFX_HORIZON_NIGHT[0]) * day,
            VFX_HORIZON_NIGHT[1] + (0.68 - VFX_HORIZON_NIGHT[1]) * day,
            VFX_HORIZON_NIGHT[2] + (0.86 - VFX_HORIZON_NIGHT[2]) * day,
        ]
    }
}

/// Normalized Gribb-Hartmann frustum planes extracted from `clip_from_relative` (handles
/// infinite reverse-Z, finite reverse-Z, standard perspective, and orthographic matrices).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParticleFrustum {
    planes: [Vec4; 6],
    count: usize,
}

impl ParticleFrustum {
    #[must_use]
    pub(crate) fn from_clip_from_rel(m: Mat4) -> Self {
        let r0 = m.row(0);
        let r1 = m.row(1);
        let r2 = m.row(2);
        let r3 = m.row(3);
        let raw = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r3 - r2, r2];
        let mut planes = [Vec4::ZERO; 6];
        let mut count = 0usize;
        for p in raw {
            let len = p.truncate().length();
            if len.is_finite() && len > 1e-6 && p.w.is_finite() {
                planes[count] = p / len;
                count += 1;
            }
        }
        Self { planes, count }
    }

    #[inline]
    #[must_use]
    pub(crate) fn intersects_sphere(&self, center: Vec3, radius: f32) -> bool {
        if !center.is_finite() {
            return false;
        }
        let r = if radius.is_finite() && radius > 0.0 {
            radius
        } else {
            0.0
        };
        for &pl in &self.planes[..self.count] {
            if pl.x * center.x + pl.y * center.y + pl.z * center.z + pl.w < -r {
                return false;
            }
        }
        true
    }
}

#[inline]
fn particle_cull_radius(p: &Particle) -> f32 {
    let base = p.size.max(0.04) * 1.45;
    match p.kind {
        ParticleKind::Lightning => base + Vec3::from_array(p.vel).length().clamp(0.35, 24.0),
        ParticleKind::Tracer => base + Vec3::from_array(p.vel).length().clamp(0.25, 6.0),
        ParticleKind::FlameJet => base + (Vec3::from_array(p.vel).length() * 1.35).clamp(0.25, 3.2),
        ParticleKind::Rain => base + p.vel[1].abs().min(8.0),
        ParticleKind::Snow if p.soft_fade > 0.05 => base + p.grow_rate.clamp(0.20, 1.25),
        ParticleKind::Spark => base + 0.45,
        ParticleKind::VoxelClod => base + 0.40,
        _ => base,
    }
}

const LOCAL_1P_MUZZLE_PRUNE_S: f64 = 1.0;
const LOCAL_1P_MUZZLE_SEQ_WINDOW_S: f64 = 0.8;
const LOCAL_1P_MUZZLE_UNSEQ_WINDOW_S: f64 = 0.12;
const MAX_LOCAL_1P_MUZZLE_ENTRIES: usize = 32;
const BLOODY_TRACK_STAMP_STEP_M: f32 = 0.42;
const BLOODY_TRACK_SOAK_RADIUS_M: f64 = 8.0;
const BLOODY_TRACK_CENTERLINE_HALF_M: f32 = 0.7;
const NORMAL_TRACK_STAMP_STEP_M: f32 = 0.50;
const BLOODY_TRACK_PROTECT_RADIUS_M: f64 = 0.45;

const PRESERVE_DST_ALPHA: wgpu::BlendComponent = wgpu::BlendComponent {
    src_factor: wgpu::BlendFactor::Zero,
    dst_factor: wgpu::BlendFactor::One,
    operation: wgpu::BlendOperation::Add,
};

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
    GlassShard = 12,
    Laser = 13,
    LaserDot = 14,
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
    pub left_blood_m: f32,
    pub right_blood_m: f32,
    pub left_blood_max_m: f32,
    pub right_blood_max_m: f32,
    pub last_left_stamp: Option<[f64; 3]>,
    pub last_right_stamp: Option<[f64; 3]>,
    pub left_last_dist: Option<f32>,
    pub right_last_dist: Option<f32>,
    pub cannon_heat_s: f32,
    pub prev_fpe_charges: Option<u8>,
}

impl VehicleVfxTrack {
    /// Charges blood soak on the left track (`lat < -0.7`), right track (`lat > +0.7`),
    /// or both tracks (`|lat| < 0.7`) for `distance_m` (clamped `8..=14 m`, nominal `10..12 m`).
    pub fn soak_blood(&mut self, lateral_right_m: f32, distance_m: f32) {
        let dist = if distance_m.is_finite() {
            distance_m.clamp(8.0, 14.0)
        } else {
            11.0
        };
        let lat = if lateral_right_m.is_finite() {
            lateral_right_m
        } else {
            0.0
        };
        if lat.abs() < BLOODY_TRACK_CENTERLINE_HALF_M {
            self.left_blood_m = self.left_blood_m.max(dist);
            self.left_blood_max_m = self.left_blood_max_m.max(self.left_blood_m);
            self.right_blood_m = self.right_blood_m.max(dist);
            self.right_blood_max_m = self.right_blood_max_m.max(self.right_blood_m);
        } else if lat < 0.0 {
            self.left_blood_m = self.left_blood_m.max(dist);
            self.left_blood_max_m = self.left_blood_max_m.max(self.left_blood_m);
        } else {
            self.right_blood_m = self.right_blood_m.max(dist);
            self.right_blood_max_m = self.right_blood_max_m.max(self.right_blood_m);
        }
    }

    /// Stamps `DecalKind::BloodyTrackMark` decals along soaked left/right tracks every
    /// `>= 0.42 m` of dry-ground travel, fading from wet crimson to dried dark brown.
    #[allow(clippy::too_many_arguments)]
    pub fn step_bloody_track_marks(
        &mut self,
        left_world: [f64; 3],
        right_world: [f64; 3],
        yaw_rad: f32,
        left_ground: (Option<IVec3>, bool),
        right_ground: (Option<IVec3>, bool),
        decals: &mut Sector0DecalStore,
    ) {
        if !yaw_rad.is_finite() {
            return;
        }
        Self::step_bloody_track_side(
            &mut self.left_blood_m,
            &mut self.left_blood_max_m,
            &mut self.last_left_stamp,
            left_world,
            yaw_rad,
            left_ground.0,
            left_ground.1,
            0.17,
            decals,
        );
        Self::step_bloody_track_side(
            &mut self.right_blood_m,
            &mut self.right_blood_max_m,
            &mut self.last_right_stamp,
            right_world,
            yaw_rad,
            right_ground.0,
            right_ground.1,
            0.73,
            decals,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn step_bloody_track_side(
        blood_m: &mut f32,
        blood_max_m: &mut f32,
        last_stamp: &mut Option<[f64; 3]>,
        track_pos: [f64; 3],
        yaw_rad: f32,
        dry_support: Option<IVec3>,
        in_water: bool,
        side_seed_off: f32,
        decals: &mut Sector0DecalStore,
    ) {
        if !blood_m.is_finite() || *blood_m <= 0.0 || !track_pos.iter().all(|v| v.is_finite()) {
            *blood_m = 0.0;
            *last_stamp = None;
            return;
        }
        let Some(prev) = *last_stamp else {
            if dry_support.is_some() {
                *last_stamp = Some(track_pos);
            }
            return;
        };
        let dist = (track_pos[0] - prev[0]).hypot(track_pos[2] - prev[2]) as f32;
        if !dist.is_finite() || dist > 6.0 {
            *last_stamp = Some(track_pos);
            return;
        }
        if in_water {
            // Driving through water washes blood off tracks without stamping underwater.
            *blood_m = (*blood_m - dist * 2.5).max(0.0);
            *last_stamp = if *blood_m > 0.0 {
                Some(track_pos)
            } else {
                None
            };
            return;
        }
        let Some(support) = dry_support else {
            // Airborne: update anchor so airtime does not fake ground travel.
            *last_stamp = Some(track_pos);
            return;
        };
        if dist < BLOODY_TRACK_STAMP_STEP_M {
            return;
        }
        let max_m = if blood_max_m.is_finite() && *blood_max_m > 0.1 {
            *blood_max_m
        } else {
            *blood_m
        };
        let frac = (*blood_m / max_m).clamp(0.0, 1.0);
        // Smooth fade from wet crimson [0.24, 0.008, 0.011] (alpha 0.92)
        // to dried dark brown [0.10, 0.018, 0.018] (alpha 0.14).
        let color = [
            0.10 + (0.24 - 0.10) * frac,
            0.018 + (0.008 - 0.018) * frac,
            0.018 + (0.011 - 0.018) * frac,
        ];
        let alpha = 0.14 + (0.92 - 0.14) * frac;
        let seed = ((support.x.wrapping_mul(37) ^ support.z.wrapping_mul(17)) as f32) * 0.11
            + side_seed_off
            + *blood_m * 0.23;
        decals.push(DecalEntry {
            pos_world: [track_pos[0], f64::from(support.y + 1) + 0.02, track_pos[2]],
            yaw_rad,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.34, 0.22, 0.30],
            kind: DecalKind::BloodyTrackMark,
            color,
            alpha,
            seed,
            support_block: Some(support),
            support_state: None,
        });
        *blood_m = (*blood_m - dist).max(0.0);
        *last_stamp = if *blood_m > 0.0 {
            Some(track_pos)
        } else {
            None
        };
    }

    /// Stamps client-side `DecalKind::TrackMark` every `0.50 m` of track travel on soft terrain,
    /// skipping hard surfaces / water / air and never clobbering active `BloodyTrackMark` decals within `0.45 m`.
    #[allow(clippy::too_many_arguments)]
    pub fn step_normal_track_marks(
        &mut self,
        left_world: [f64; 3],
        right_world: [f64; 3],
        left_dist_m: f32,
        right_dist_m: f32,
        yaw_rad: f32,
        track_half_width_m: f32,
        left_soft: Option<(IVec3, f64, [f32; 3], f32)>,
        right_soft: Option<(IVec3, f64, [f32; 3], f32)>,
        decals: &mut Sector0DecalStore,
    ) {
        if !yaw_rad.is_finite() {
            return;
        }
        Self::step_normal_track_side(
            &mut self.left_last_dist,
            self.left_blood_m,
            left_world,
            left_dist_m,
            yaw_rad,
            track_half_width_m,
            left_soft,
            decals,
        );
        Self::step_normal_track_side(
            &mut self.right_last_dist,
            self.right_blood_m,
            right_world,
            right_dist_m,
            yaw_rad,
            track_half_width_m,
            right_soft,
            decals,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn step_normal_track_side(
        last_dist: &mut Option<f32>,
        blood_m: f32,
        track_pos: [f64; 3],
        dist_m: f32,
        yaw_rad: f32,
        track_half_width_m: f32,
        soft_ground: Option<(IVec3, f64, [f32; 3], f32)>,
        decals: &mut Sector0DecalStore,
    ) {
        if !dist_m.is_finite() || !track_pos.iter().all(|v| v.is_finite()) {
            return;
        }
        let Some(prev) = *last_dist else {
            *last_dist = Some(dist_m);
            return;
        };
        let delta = (dist_m - prev).abs();
        if !delta.is_finite() || delta > 6.0 {
            *last_dist = Some(dist_m);
            return;
        }
        if delta < NORMAL_TRACK_STAMP_STEP_M {
            return;
        }
        *last_dist = Some(dist_m);
        if blood_m > 0.0 {
            return;
        }
        let Some((support, surface_y, color, alpha)) = soft_ground else {
            return;
        };
        let stamp_pos = [track_pos[0], surface_y, track_pos[2]];
        if decals.has_bloody_track_near(stamp_pos, BLOODY_TRACK_PROTECT_RADIUS_M) {
            return;
        }
        decals.push_track_mark(DecalEntry {
            pos_world: stamp_pos,
            yaw_rad,
            normal: [0.0, 1.0, 0.0],
            half_extents: [track_half_width_m.clamp(0.18, 0.42), 0.22, 0.32],
            kind: DecalKind::TrackMark,
            color,
            alpha,
            seed: 0.0,
            support_block: Some(support),
            support_state: None,
        });
    }
}

/// Returns true only for soft deformable terrain blocks that receive tank chevron track marks
/// (dirt, grass, mud, sand, snow, gravel, clay, podzol, mycelium, soul_sand, farmland).
#[must_use]
pub(crate) fn is_soft_track_terrain_block(name: &str) -> bool {
    if name.is_empty()
        || name.contains("stone")
        || name.contains("concrete")
        || name.contains("cobble")
        || name.contains("brick")
        || name.contains("iron")
        || name.contains("wood")
        || name.contains("planks")
        || name.contains("log")
        || name.contains("water")
        || name.contains("air")
        || name.contains("terracotta")
        || name.contains("asphalt")
        || name.contains("metal")
        || name.contains("copper")
        || name.contains("gold")
        || name.contains("obsidian")
        || name.contains("glass")
        || name.contains("ice")
    {
        return false;
    }
    name.contains("dirt")
        || name.contains("grass")
        || name.contains("mud")
        || name.contains("sand")
        || name.contains("snow")
        || name.contains("gravel")
        || name.contains("clay")
        || name.contains("podzol")
        || name.contains("mycelium")
        || name.contains("soul_sand")
        || name.contains("soul_soil")
        || name.contains("farmland")
}

/// Probes the voxel column beneath `pos` for a soft terrain block eligible for normal `TrackMark` stamps.
fn probe_soft_track_ground(
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    pos: [f64; 3],
    wetness: f32,
) -> Option<(IVec3, f64, [f32; 3], f32)> {
    let (columns, blocks) = columns.zip(blocks)?;
    if !pos.iter().all(|v| v.is_finite()) {
        return None;
    }
    let bx = pos[0].floor() as i32;
    let bz = pos[2].floor() as i32;
    let start_y = (pos[1] + 0.25).floor() as i32;
    for dy in 0..=2 {
        let by = start_y - dy;
        let Ok(id) = columns.block(BlockPos::new(bx, by, bz)) else {
            continue;
        };
        let state = blocks.state(id);
        if state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id()) {
            return None;
        }
        let (is_snowy, snow_h) = rain::is_snowy_block(blocks, id);
        if state.flags.contains(BlockStateFlags::IS_AIR) {
            continue;
        }
        if !is_snowy && !state.flags.contains(BlockStateFlags::IS_SOLID_RENDER) {
            continue;
        }
        let name = blocks.owner(id).map_or("", |o| o.identifier.path());
        if !is_snowy && !is_soft_track_terrain_block(name) {
            return None;
        }
        let surface_y = if is_snowy && snow_h > 0.0 && snow_h < 0.995 {
            f64::from(by) + f64::from(snow_h) + 0.02
        } else {
            f64::from(by + 1) + 0.02
        };
        let (color, alpha) = if is_snowy {
            ([0.24, 0.30, 0.42], 0.62)
        } else if name.contains("sand") {
            ([0.26, 0.21, 0.13], 0.56)
        } else if name.contains("gravel") || name.contains("clay") {
            ([0.16, 0.15, 0.14], 0.58)
        } else if name.contains("mud") || wetness > 0.28 {
            ([0.045, 0.036, 0.026], 0.72)
        } else {
            ([0.055, 0.042, 0.028], 0.78)
        };
        return Some((IVec3::new(bx, by, bz), surface_y, color, alpha));
    }
    None
}

#[must_use]
pub(crate) fn kinetic_bullet_hole_half_extents(
    caliber_mm: f32,
    u_size: f32,
    u_ax: f32,
    u_az: f32,
) -> [f32; 3] {
    let cal = if caliber_mm.is_finite() && caliber_mm > 0.0 {
        caliber_mm
    } else {
        7.62
    };
    let s = u_size.clamp(0.0, 1.0);
    let base = if cal <= 9.0 {
        0.075 + s * 0.040
    } else if cal <= 15.0 {
        0.095 + s * 0.050
    } else if cal <= 35.0 {
        0.150 + s * 0.070
    } else {
        0.220 + s * 0.080
    };
    let rx = (base * (0.88 + u_ax.clamp(0.0, 1.0) * 0.24)).clamp(0.075, 0.30);
    let rz = (base * (0.88 + u_az.clamp(0.0, 1.0) * 0.24)).clamp(0.075, 0.30);
    let ry = (base * 0.85).clamp(0.075, 0.24);
    [rx, ry, rz]
}

#[allow(clippy::too_many_arguments)]
fn push_kinetic_terrain_bullet_hole(
    pool: &mut Sector0VfxPool,
    decals: &mut Sector0DecalStore,
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    pos: [f64; 3],
    normal_raw: [f32; 3],
    caliber_mm: f32,
    surface: gunfire::ImpactSurface,
) {
    if !pos.iter().all(|v| v.is_finite()) || surface == gunfire::ImpactSurface::Water {
        return;
    }
    let n = if normal_raw.iter().all(|v| v.is_finite()) {
        Vec3::from_array(normal_raw).normalize_or(Vec3::Y)
    } else {
        Vec3::Y
    };
    let support_block = if let (Some(cols), Some(blks)) = (columns, blocks) {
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
        let mut found = None;
        for p in probes {
            let bp = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
            let Ok(id) = cols.block(bp) else {
                continue;
            };
            let state = blks.state(id);
            if state.flags.contains(BlockStateFlags::IS_AIR) || state.fluid.is_some() {
                continue;
            }
            let name = blks.owner(id).map_or("", |o| o.identifier.path());
            if name.contains("glass") {
                return;
            }
            if state.flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                || !blks.shape(state.collision_shape).is_empty()
                || rain::is_snowy_block(blks, id).0
            {
                found = Some(IVec3::new(bp.x, bp.y, bp.z));
                break;
            }
        }
        let Some(sup) = found else {
            return;
        };
        Some(sup)
    } else {
        Some(IVec3::new(
            (pos[0] - f64::from(n.x * 0.18)).floor() as i32,
            (pos[1] - f64::from(n.y * 0.18)).floor() as i32,
            (pos[2] - f64::from(n.z * 0.18)).floor() as i32,
        ))
    };

    let half_extents = kinetic_bullet_hole_half_extents(
        caliber_mm,
        pool.next_rand(),
        pool.next_rand(),
        pool.next_rand(),
    );
    let color = match surface {
        gunfire::ImpactSurface::DirtDry | gunfire::ImpactSurface::WetMud => [0.045, 0.032, 0.020],
        gunfire::ImpactSurface::StoneConcrete => [0.055, 0.054, 0.052],
        gunfire::ImpactSurface::Wood => [0.075, 0.048, 0.025],
        gunfire::ImpactSurface::Metal => [0.050, 0.052, 0.058],
        gunfire::ImpactSurface::Snow => [0.24, 0.28, 0.34],
        gunfire::ImpactSurface::Foliage => [0.038, 0.045, 0.026],
        gunfire::ImpactSurface::Water => return,
    };
    let yaw_rad = pool.next_rand() * std::f32::consts::TAU;
    let seed = pool.next_rand();
    decals.push(DecalEntry {
        pos_world: pos,
        yaw_rad,
        normal: n.to_array(),
        half_extents,
        kind: DecalKind::BulletHole,
        color,
        alpha: 0.88,
        seed,
        support_block,
        support_state: None,
    });
}

/// Probes the voxel column beneath `pos` to return `(dry_support_block, is_water)`.
fn probe_dry_ground_block(
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    pos: [f64; 3],
) -> (Option<IVec3>, bool) {
    let Some((columns, blocks)) = columns.zip(blocks) else {
        return (None, false);
    };
    if !pos.iter().all(|v| v.is_finite()) {
        return (None, false);
    }
    let bx = pos[0].floor() as i32;
    let bz = pos[2].floor() as i32;
    let start_y = (pos[1] + 0.25).floor() as i32;
    for dy in 0..=2 {
        let by = start_y - dy;
        let Ok(id) = columns.block(BlockPos::new(bx, by, bz)) else {
            continue;
        };
        let state = blocks.state(id);
        if state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id()) {
            return (None, true);
        }
        if !state.flags.contains(BlockStateFlags::IS_AIR)
            && state.flags.contains(BlockStateFlags::IS_SOLID_RENDER)
        {
            return (Some(IVec3::new(bx, by, bz)), false);
        }
    }
    (None, false)
}

/// Computes world-space left and right track contact centers for a vehicle hull.
fn vehicle_track_contact_points(
    pos: [f64; 3],
    q: glam::Quat,
    spec: Option<&sector0_data::vehicle::VehicleSpec>,
) -> ([f64; 3], [f64; 3]) {
    let mut left_local = Vec3::new(-1.35, 0.05, 0.35);
    let mut right_local = Vec3::new(1.35, 0.05, 0.35);
    if let Some(sp) = spec {
        let sc = 1.0 / sp.units_per_meter.max(1.0);
        let side_contact = |side: &sector0_data::vehicle::TrackSideDef| -> Option<Vec3> {
            if side.roadwheel_centers.is_empty() {
                return None;
            }
            let n = side.roadwheel_centers.len() as f32;
            let mut sum = Vec3::ZERO;
            for c in &side.roadwheel_centers {
                sum += Vec3::new(-c[0] * sc, (c[1] - side.roadwheel_radius) * sc + 0.05, c[2] * sc);
            }
            Some(sum / n)
        };
        if let Some(l) = sp.tracks_left.as_ref().and_then(side_contact) {
            left_local = l;
        }
        if let Some(r) = sp.tracks_right.as_ref().and_then(side_contact) {
            right_local = r;
        }
        if sp.tracks_left.is_none()
            && sp.tracks_right.is_none()
            && let Some(wheeled) = sp.wheeled.as_ref()
            && !wheeled.wheels.is_empty()
        {
            let mut l_sum = Vec3::ZERO;
            let mut l_n = 0.0_f32;
            let mut r_sum = Vec3::ZERO;
            let mut r_n = 0.0_f32;
            for w in &wheeled.wheels {
                let p = Vec3::new(
                    -w.center[0] * sc,
                    (w.center[1] - w.radius_u) * sc + 0.05,
                    w.center[2] * sc,
                );
                if w.side == sector0_data::vehicle::WheelSide::Left {
                    l_sum += p;
                    l_n += 1.0;
                } else {
                    r_sum += p;
                    r_n += 1.0;
                }
            }
            if l_n > 0.0 {
                left_local = l_sum / l_n;
            }
            if r_n > 0.0 {
                right_local = r_sum / r_n;
            }
        }
    }
    let lw = q * left_local;
    let rw = q * right_local;
    (
        [
            pos[0] + f64::from(lw.x),
            pos[1] + f64::from(lw.y),
            pos[2] + f64::from(lw.z),
        ],
        [
            pos[0] + f64::from(rw.x),
            pos[1] + f64::from(rw.y),
            pos[2] + f64::from(rw.z),
        ],
    )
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
    pub(crate) recent_backblasts: Vec<([f64; 3], f32)>,
    pub(crate) rocket_projectile_ids: HashMap<u32, f32>,
    pub(crate) rocket_trail_anchors: HashMap<u32, ([f64; 3], f32, f32)>,
    pub(crate) uav_rato_anchors: HashMap<u32, ([f64; 3], f32)>,
    pub(crate) uav_damage_accum_s: f32,
    pub(crate) reset_epoch: u64,
    local_1p_muzzle_vfx: VecDeque<(u32, f64, Option<[f64; 3]>)>,
    tracer_anchors: gunfire::TracerAnchors,
    local_hot_barrel_accum_s: f32,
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

    pub fn push(&mut self, mut p: Particle) {
        if !p.pos_world.iter().all(|v| v.is_finite())
            || !p.vel.iter().all(|v| v.is_finite())
            || !p.size.is_finite()
            || !p.lifetime.is_finite()
            || p.lifetime <= 0.0
        {
            return;
        }
        if p.kind == ParticleKind::Smoke {
            p.size = p.size.min(SMOKE_MAX_RADIUS_EXPLOSION_M);
        }
        if self.particles.len() >= MAX_PARTICLES {
            // Prefer evicting oldest Smoke before debris/clods and before fresh Fireball/Spark.
            let incoming_tier = particle_evict_tier(p.kind);
            let mut victim_idx = 0usize;
            let mut victim_tier = 0u8;
            let mut victim_age_frac = -1.0_f32;
            let mut victim_age = -1.0_f32;
            for (i, existing) in self.particles.iter().enumerate() {
                let tier = particle_evict_tier(existing.kind);
                if tier < victim_tier {
                    continue;
                }
                let age_frac = (existing.age / existing.lifetime).clamp(0.0, 1.0);
                if tier > victim_tier
                    || age_frac > victim_age_frac
                    || (age_frac == victim_age_frac && existing.age > victim_age)
                {
                    victim_idx = i;
                    victim_tier = tier;
                    victim_age_frac = age_frac;
                    victim_age = existing.age;
                }
            }
            if incoming_tier > victim_tier {
                return;
            }
            self.particles.swap_remove(victim_idx);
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
        if self.recent_voxel_blasts.len() >= explosion::MAX_BLAST_EMITTERS {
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

    pub(crate) fn record_backblast_vfx(&mut self, pos: [f64; 3]) {
        if !pos.iter().all(|v| v.is_finite()) {
            return;
        }
        if self.recent_backblasts.len() >= 32 {
            self.recent_backblasts.remove(0);
        }
        self.recent_backblasts.push((pos, 0.0));
    }

    #[must_use]
    pub(crate) fn has_recent_backblast_vfx(&self, pos: [f64; 3], tol_m: f64) -> bool {
        if !pos.iter().all(|v| v.is_finite()) || !tol_m.is_finite() {
            return false;
        }
        let tol2 = tol_m * tol_m;
        self.recent_backblasts.iter().any(|(prev, _)| {
            let dx = prev[0] - pos[0];
            let dy = prev[1] - pos[1];
            let dz = prev[2] - pos[2];
            dx * dx + dy * dy + dz * dz <= tol2
        })
    }

    fn prune_local_1p_muzzle_vfx(&mut self, now_s: f64) {
        while self
            .local_1p_muzzle_vfx
            .front()
            .is_some_and(|&(_, t, _)| now_s < t || (now_s - t) > LOCAL_1P_MUZZLE_PRUNE_S)
        {
            self.local_1p_muzzle_vfx.pop_front();
        }
    }

    /// Records a locally triggered 0 ms 1P muzzle VFX shot so the echoing server
    /// `WeaponShotBroadcast` does not double-spawn muzzle flash/smoke/light.
    /// Matches `shot_seq` within `0.8 s` or falls back to `<= 0.12 s`.
    pub fn record_local_1p_muzzle_vfx(&mut self, shot_seq: u32, now_s: f64) {
        self.push_local_muzzle(shot_seq, now_s, None);
    }

    pub(crate) fn record_local_muzzle_at(&mut self, seq: u32, now_s: f64, at: [f64; 3]) {
        self.push_local_muzzle(seq, now_s, at.iter().all(|v| v.is_finite()).then_some(at));
    }

    fn push_local_muzzle(&mut self, shot_seq: u32, now_s: f64, origin: Option<[f64; 3]>) {
        if !now_s.is_finite() {
            return;
        }
        self.prune_local_1p_muzzle_vfx(now_s);
        if self.local_1p_muzzle_vfx.len() >= MAX_LOCAL_1P_MUZZLE_ENTRIES {
            self.local_1p_muzzle_vfx.pop_front();
        }
        self.local_1p_muzzle_vfx
            .push_back((shot_seq, now_s, origin));
    }

    fn local_muzzle_index(&mut self, expected_shot_seq: u32, now_s: f64) -> Option<usize> {
        if !now_s.is_finite() {
            return None;
        }
        self.prune_local_1p_muzzle_vfx(now_s);
        if expected_shot_seq != 0
            && let Some(idx) = self.local_1p_muzzle_vfx.iter().position(|&(seq, t, _)| {
                seq == expected_shot_seq && (now_s - t) <= LOCAL_1P_MUZZLE_SEQ_WINDOW_S
            })
        {
            return Some(idx);
        }
        self.local_1p_muzzle_vfx.iter().position(|&(seq, t, _)| {
            let age = now_s - t;
            if expected_shot_seq != 0 && seq != 0 {
                age <= LOCAL_1P_MUZZLE_SEQ_WINDOW_S && expected_shot_seq.wrapping_sub(seq) <= 16
            } else {
                age <= LOCAL_1P_MUZZLE_UNSEQ_WINDOW_S
            }
        })
    }

    fn local_muzzle_origin(&mut self, seq: u32, now_s: f64) -> Option<[f64; 3]> {
        let index = self.local_muzzle_index(seq, now_s)?;
        self.local_1p_muzzle_vfx.get(index)?.2
    }

    pub(crate) fn consume_local_1p_muzzle_vfx(&mut self, seq: u32, now_s: f64) -> bool {
        let Some(index) = self.local_muzzle_index(seq, now_s) else {
            return false;
        };
        self.local_1p_muzzle_vfx.remove(index).is_some()
    }

    /// Spawns ballistic `ParticleKind::GlassShard` fragments along a shattered glass pane:
    /// 65% forward cone (`22°-40°` around `impulse_dir`, `5.0..12.0 m/s`),
    /// 22% larger chunks near the frame (`2.2..4.8 m/s`), and
    /// 13% back-spall (`1.2..2.6 m/s`), tinted by `tint_rgb`.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_glass_shards(
        &mut self,
        origin: [f64; 3],
        impulse_dir: [f32; 3],
        speed_mps: f32,
        caliber_scale: f32,
        tint_rgb: [f32; 3],
        count: usize,
        seed: u32,
    ) {
        if !origin.iter().all(|v| v.is_finite()) {
            return;
        }
        let total = count.clamp(1, 64);
        let dir = if impulse_dir.iter().all(|v| v.is_finite()) {
            Vec3::from_array(impulse_dir).normalize_or(Vec3::NEG_Z)
        } else {
            Vec3::NEG_Z
        };
        let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
        let t1 = dir.cross(up_ref).normalize_or(Vec3::X);
        let t2 = dir.cross(t1).normalize_or(Vec3::Y);

        let cal = if caliber_scale.is_finite() {
            caliber_scale.clamp(0.45, 2.2)
        } else {
            1.0
        };
        let cal_sz = cal.sqrt().clamp(0.75, 1.45);
        let speed_boost = if speed_mps.is_finite() && speed_mps > 0.0 {
            (speed_mps / 600.0).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let base_tint = [
            if tint_rgb[0].is_finite() {
                tint_rgb[0].clamp(0.05, 1.5)
            } else {
                0.78
            },
            if tint_rgb[1].is_finite() {
                tint_rgb[1].clamp(0.05, 1.5)
            } else {
                0.88
            },
            if tint_rgb[2].is_finite() {
                tint_rgb[2].clamp(0.05, 1.5)
            } else {
                0.95
            },
        ];

        // Deterministic PRNG seeded by caller `seed` (independent of pool RNG state).
        let mut rng = u64::from(seed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ 0xBF58_476D_1CE4_E5B9;
        let mut next_u01 = || -> f32 {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((rng >> 40) as f32) / ((1u32 << 24) as f32)
        };

        let forward_count = ((total as f32) * 0.65).round() as usize;
        let back_count = ((total as f32) * 0.13).round() as usize;
        let frame_count = total.saturating_sub(forward_count + back_count);

        for i in 0..total {
            let phi = next_u01() * std::f32::consts::TAU;
            let (plane_r, vel, size) = if i < forward_count {
                // 65% forward ballistic cone: 22..40 deg around impulse_dir, 5.0..12.0 m/s.
                let theta = (22.0 + next_u01() * 18.0).to_radians();
                let lateral = t1 * phi.cos() + t2 * phi.sin();
                let vdir = (dir * theta.cos() + lateral * theta.sin()).normalize_or(dir);
                let spd = (5.0 + (0.20 * speed_boost + 0.80 * next_u01()) * 7.0).clamp(5.0, 12.0);
                let sz = (0.028 + next_u01() * 0.030) * cal_sz;
                (0.06 + next_u01() * 0.34, vdir * spd, sz)
            } else if i < forward_count + frame_count {
                // 22% larger chunks near the pane perimeter: 2.2..4.8 m/s.
                let lateral = t1 * phi.cos() + t2 * phi.sin();
                let vdir = (dir * (0.28 + next_u01() * 0.28)
                    + lateral * 0.74
                    + Vec3::Y * (0.08 + next_u01() * 0.24))
                    .normalize_or(dir);
                let spd = (2.2 + (0.20 * speed_boost + 0.80 * next_u01()) * 2.6).clamp(2.2, 4.8);
                let sz = (0.058 + next_u01() * 0.036) * cal_sz;
                (0.28 + next_u01() * 0.20, vdir * spd, sz)
            } else {
                // 13% back-spall opposite impulse_dir: 1.2..2.6 m/s.
                let theta = (16.0 + next_u01() * 26.0).to_radians();
                let lateral = t1 * phi.cos() + t2 * phi.sin();
                let vdir = (-dir * theta.cos() + lateral * theta.sin()).normalize_or(-dir);
                let spd = (1.2 + (0.20 * speed_boost + 0.80 * next_u01()) * 1.4).clamp(1.2, 2.6);
                let sz = (0.024 + next_u01() * 0.024) * cal_sz;
                (0.04 + next_u01() * 0.26, vdir * spd, sz)
            };

            let plane_off = (t1 * phi.cos() + t2 * phi.sin()) * plane_r;
            let shade = 0.88 + next_u01() * 0.24;
            let shard_seed = (i as f32) * 1.637 + next_u01() * 64.0;
            let part = Particle {
                pos_world: [
                    origin[0] + f64::from(plane_off.x),
                    origin[1] + f64::from(plane_off.y),
                    origin[2] + f64::from(plane_off.z),
                ],
                vel: vel.to_array(),
                size,
                grow_rate: 0.0,
                color_hdr: [
                    base_tint[0] * shade,
                    base_tint[1] * shade,
                    base_tint[2] * shade,
                ],
                alpha: 0.56 + next_u01() * 0.22,
                kind: ParticleKind::GlassShard,
                rot_rad: next_u01() * std::f32::consts::TAU,
                gravity: 13.5,
                drag: 0.45,
                age: 0.0,
                lifetime: 1.8 + next_u01() * 1.4,
                // Stable per-shard seed passed to GPU via `axis_len.x` (depth soft-fade disabled for shards).
                soft_fade: shard_seed,
            };
            self.push(part);
        }
    }

    /// Emits subtle rising thin wisps from the live 1P barrel muzzle when weapon barrel heat > 0.45.
    pub(crate) fn step_local_hot_barrel_wisp(
        &mut self,
        dt: f32,
        heat_01: f32,
        muzzle_pose: Option<(glam::DVec3, Vec3)>,
        wind_xz_raw: [f32; 2],
    ) {
        if !dt.is_finite() || dt <= 0.0 || !heat_01.is_finite() || heat_01 <= 0.45 {
            self.local_hot_barrel_accum_s = 0.0;
            return;
        }
        let Some((muzzle_pos, muzzle_dir)) = muzzle_pose else {
            self.local_hot_barrel_accum_s = 0.0;
            return;
        };
        if !muzzle_pos.is_finite() || !muzzle_dir.is_finite() {
            return;
        }
        let heat_frac = ((heat_01 - 0.45) / 0.55).clamp(0.0, 1.0);
        let interval = 0.24 - 0.13 * heat_frac;
        self.local_hot_barrel_accum_s += dt.min(0.15);
        if self.local_hot_barrel_accum_s < interval {
            return;
        }
        self.local_hot_barrel_accum_s = (self.local_hot_barrel_accum_s - interval).min(interval);
        let dir = muzzle_dir.normalize_or(Vec3::NEG_Z);
        let wind_x = if wind_xz_raw[0].is_finite() {
            wind_xz_raw[0].clamp(-6.0, 6.0)
        } else {
            0.0
        };
        let wind_z = if wind_xz_raw[1].is_finite() {
            wind_xz_raw[1].clamp(-6.0, 6.0)
        } else {
            0.0
        };
        let pos = [
            muzzle_pos.x + f64::from(dir.x * 0.05),
            muzzle_pos.y + f64::from(dir.y * 0.05) + 0.015,
            muzzle_pos.z + f64::from(dir.z * 0.05),
        ];
        let vel = [
            wind_x * 0.16 + self.rand_signed() * 0.05,
            0.28 + self.next_rand() * 0.22 + heat_frac * 0.12,
            wind_z * 0.16 + self.rand_signed() * 0.05,
        ];
        let size = 0.06 + self.next_rand() * 0.05;
        let alpha = (0.18 + heat_frac * 0.14).clamp(0.18, 0.32);
        let part = Particle {
            pos_world: pos,
            vel,
            size,
            grow_rate: 0.08 + heat_frac * 0.06,
            color_hdr: [0.56, 0.58, 0.62],
            alpha,
            kind: ParticleKind::Smoke,
            rot_rad: self.next_rand() * std::f32::consts::TAU,
            gravity: -0.18,
            drag: 1.85,
            age: 0.0,
            lifetime: 0.55 + self.next_rand() * 0.35,
            soft_fade: 0.25,
        };
        self.push(part);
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

    /// Emits a crisp white pressurized CO2/halon discharge burst from a vehicle's engine
    /// compartment louvers when FPE activates.
    pub fn spawn_fpe_discharge(&mut self, pos: [f64; 3], hull_quat: glam::Quat) {
        if !pos.iter().all(|v| v.is_finite()) {
            return;
        }
        let q = if hull_quat.is_finite() {
            hull_quat
        } else {
            glam::Quat::IDENTITY
        };
        // 14 dense bright-white pressurized CO2/halon billow clouds hugging and venting off the deck.
        for i in 0..14 {
            let ang = (i as f32 / 14.0) * std::f32::consts::TAU + self.rand_signed() * 0.25;
            let radial = Vec3::new(ang.cos(), 0.0, ang.sin());
            let local_vel = radial * (2.2 + self.next_rand() * 2.4)
                + Vec3::Y * (1.8 + self.next_rand() * 1.9);
            let w_vel = q * local_vel;
            let local_off = radial * (0.20 + self.next_rand() * 0.55) + Vec3::Y * 0.12;
            let w_off = q * local_off;
            let shade = 0.94 + self.next_rand() * 0.08;
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(w_off.x),
                    pos[1] + f64::from(w_off.y),
                    pos[2] + f64::from(w_off.z),
                ],
                vel: w_vel.to_array(),
                size: 0.20 + self.next_rand() * 0.14,
                grow_rate: 1.15,
                color_hdr: [0.92 * shade, 0.96 * shade, 1.02 * shade],
                alpha: 0.72 + self.next_rand() * 0.14,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 0.45,
                drag: 3.4,
                age: 0.0,
                lifetime: 0.75 + self.next_rand() * 0.60,
                soft_fade: 0.48,
            };
            self.push(part);
        }
        // 6 high-velocity pressurized mist jets shooting straight through the deck louvers.
        for i in 0..6 {
            let ang = (i as f32 / 6.0) * std::f32::consts::TAU + self.rand_signed() * 0.35;
            let local_vel = Vec3::new(
                ang.cos() * (1.6 + self.next_rand() * 1.8),
                4.0 + self.next_rand() * 2.5,
                ang.sin() * (1.6 + self.next_rand() * 1.8),
            );
            let w_vel = q * local_vel;
            let part = Particle {
                pos_world: pos,
                vel: w_vel.to_array(),
                size: 0.12 + self.next_rand() * 0.06,
                grow_rate: 0.85,
                color_hdr: [0.96, 0.99, 1.04],
                alpha: 0.62,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 0.25,
                drag: 4.6,
                age: 0.0,
                lifetime: 0.40 + self.next_rand() * 0.28,
                soft_fade: 0.36,
            };
            self.push(part);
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
            if p.kind == ParticleKind::GlassShard {
                let below = IVec3::new(
                    p.pos_world[0].floor() as i32,
                    (p.pos_world[1] - 0.06).floor() as i32,
                    p.pos_world[2].floor() as i32,
                );
                let resting = p.vel[0].abs() < 1e-3
                    && p.vel[1].abs() < 1e-3
                    && p.vel[2].abs() < 1e-3
                    && is_solid(below);
                if resting {
                    return true;
                }
                let damp = (1.0 - p.drag * dt).clamp(0.1, 1.0);
                p.vel[0] *= damp;
                p.vel[1] = (p.vel[1] - p.gravity * dt) * damp;
                p.vel[2] *= damp;

                let old_x = p.pos_world[0];
                let old_y = p.pos_world[1];
                let old_z = p.pos_world[2];
                let mut nx = old_x + f64::from(p.vel[0] * dt);
                let mut ny = old_y + f64::from(p.vel[1] * dt);
                let mut nz = old_z + f64::from(p.vel[2] * dt);

                // X wall ricochet
                let cell_x = IVec3::new(nx.floor() as i32, old_y.floor() as i32, old_z.floor() as i32);
                if p.vel[0].abs() > 1e-4 && is_solid(cell_x) {
                    p.vel[0] = -p.vel[0] * 0.46;
                    p.vel[2] *= 0.78;
                    p.rot_rad = (p.rot_rad + 1.37).rem_euclid(std::f32::consts::TAU);
                    nx = old_x;
                }
                // Z wall ricochet
                let cell_z = IVec3::new(nx.floor() as i32, old_y.floor() as i32, nz.floor() as i32);
                if p.vel[2].abs() > 1e-4 && is_solid(cell_z) {
                    p.vel[2] = -p.vel[2] * 0.46;
                    p.vel[0] *= 0.78;
                    p.rot_rad = (p.rot_rad + 1.91).rem_euclid(std::f32::consts::TAU);
                    nz = old_z;
                }
                // Floor / ceiling bounce (2-3 crisp floor bounces with horizontal friction & spin randomization).
                let cell_y = IVec3::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32);
                if is_solid(cell_y) {
                    if p.vel[1] < 0.0 {
                        let hash_01 = (p.rot_rad * 3.17 + p.soft_fade * 0.37).fract().abs();
                        let restitution = 0.28 + 0.16 * hash_01;
                        let bounced_vy = -p.vel[1] * restitution;
                        p.vel[0] *= 0.62;
                        p.vel[2] *= 0.62;
                        p.rot_rad = (p.rot_rad + 1.618 + bounced_vy * 0.47)
                            .rem_euclid(std::f32::consts::TAU);
                        ny = f64::from(cell_y.y + 1) + 0.025;
                        if bounced_vy >= 0.45 {
                            p.vel[1] = bounced_vy;
                        } else {
                            p.vel = [0.0, 0.0, 0.0];
                            // Rest and glimmer on the floor for 1.2-2.2 s before fading out.
                            let rest_hold = 1.2 + (p.rot_rad / std::f32::consts::TAU) * 1.0;
                            p.lifetime = p.lifetime.min(p.age + rest_hold).max(p.age + 0.6);
                        }
                    } else if p.vel[1] > 0.0 {
                        p.vel[1] = -p.vel[1] * 0.30;
                        ny = old_y;
                    }
                } else {
                    let h_spd = p.vel[0].hypot(p.vel[2]);
                    p.rot_rad = (p.rot_rad + dt * (5.5 + h_spd * 1.15))
                        .rem_euclid(std::f32::consts::TAU);
                }
                p.pos_world = [nx, ny, nz];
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
            // Under-lit orange blast smoke cools organically toward lingering dark charcoal smoke.
            // Fiery under-lit orange blast smoke cools smoothly toward dark lingering charcoal.
            if p.kind == ParticleKind::Smoke
                && p.color_hdr[0] > 0.24
                && p.color_hdr[0] > p.color_hdr[2] * 2.35
            {
                let cool = (-1.35 * dt).exp();
                p.color_hdr[0] = 0.12 + (p.color_hdr[0] - 0.12) * cool;
                p.color_hdr[1] = 0.11 + (p.color_hdr[1] - 0.11) * cool;
                p.color_hdr[2] = 0.10 + (p.color_hdr[2] - 0.10) * cool;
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
            let min_size = if matches!(p.kind, ParticleKind::Laser | ParticleKind::LaserDot) {
                0.0005
            } else {
                0.04
            };
            let next_size = (p.size + p.grow_rate * grow_scale * dt).max(min_size);
            p.size = if p.kind == ParticleKind::Smoke {
                next_size.min(smoke_max_radius_m(p))
            } else {
                next_size
            };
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
        self.recent_backblasts.retain_mut(|(_, age)| {
            *age += dt;
            *age < 0.15
        });
    }
}

/// Computes the world-space turret ammo bustle blowout vent offset rotated by hull orientation
/// and live `turret_yaw_rad` so blowout flames track the rotated turret bustle (90°-180°).
#[must_use]
pub(crate) fn turret_bustle_blowout_world_offset(
    hull_quat: glam::Quat,
    turret_yaw_rad: f32,
) -> Vec3 {
    let q = if hull_quat.is_finite() {
        hull_quat
    } else {
        glam::Quat::IDENTITY
    };
    let yaw = if turret_yaw_rad.is_finite() {
        turret_yaw_rad
    } else {
        0.0
    };
    let turret_rot = q * glam::Quat::from_rotation_y(yaw);
    turret_rot * Vec3::new(0.0, 2.55, 1.15)
}

/// Smooth distance fade factor for tactical laser beams & surface dots toward `max_range_m`
/// (`75 m` visible / `135 m` IR). Matches `vfx_particle.wgsl` `1.0 - smoothstep(0.50, 1.0, frac)`.
#[must_use]
pub(crate) fn laser_range_fade(dist_m: f32, max_range_m: f32) -> f32 {
    if !dist_m.is_finite() || !max_range_m.is_finite() || max_range_m <= 0.0 {
        return 0.0;
    }
    let frac = (dist_m.max(0.0) / max_range_m).clamp(0.0, 1.0);
    let t = ((frac - 0.50) / 0.50).clamp(0.0, 1.0);
    let s = t * t * (3.0 - 2.0 * t);
    1.0 - s
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LaserBeamVisuals {
    pub beam_radius_m: f32,
    pub beam_alpha: f32,
    pub beam_color_hdr: [f32; 3],
    pub dot_radius_m: f32,
    pub dot_alpha: f32,
    pub dot_color_hdr: [f32; 3],
    pub beam_len_m: f32,
    pub max_range_m: f32,
}

/// Computes adaptive beam diameter (2-4 mm), air-scatter alpha, pure laser hue, and range-faded
/// surface dot parameters for a 1-frame ephemeral `ActiveLaserBeam`.
#[must_use]
pub(crate) fn compute_laser_beam_visuals(
    beam: &ActiveLaserBeam,
    rain_level: f32,
    haze_01: f32,
) -> Option<LaserBeamVisuals> {
    if !beam.origin.iter().all(|v| v.is_finite()) || !beam.end.iter().all(|v| v.is_finite()) {
        return None;
    }
    let dx = beam.end[0] - beam.origin[0];
    let dy = beam.end[1] - beam.origin[1];
    let dz = beam.end[2] - beam.origin[2];
    let beam_len_m = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
    if !beam_len_m.is_finite() || beam_len_m < 0.02 {
        return None;
    }
    let max_range_m = if beam.max_range_m.is_finite() && beam.max_range_m > 1.0 {
        beam.max_range_m
    } else if beam.is_ir {
        135.0
    } else {
        75.0
    };
    let ambient = if beam.ambient_light_01.is_finite() {
        beam.ambient_light_01.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let rain = if rain_level.is_finite() {
        rain_level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let haze = if haze_01.is_finite() {
        haze_01.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (beam_radius_m, beam_alpha, beam_color_hdr, dot_base_alpha, dot_color_hdr) = if beam.is_ir {
        // IR laser under NVG: crisp ~3.6 mm beam, bright 0.75 alpha up to 135 m.
        (
            0.0018_f32,
            0.75_f32,
            [0.65_f32, 3.80, 0.85],
            0.98_f32,
            [1.05_f32, 5.80, 1.30],
        )
    } else {
        // Visible tactical laser:
        // - Bright sunlight (> 0.7): ~2.2 mm diameter, subtle translucent 0.04..0.09 air beam.
        // - Darkness / indoors (< 0.4): ~3.0 mm diameter, clearer 0.35..0.55 air beam.
        let base_alpha = if ambient >= 0.7 {
            let t = ((ambient - 0.7) / 0.3).clamp(0.0, 1.0);
            0.085 - 0.035 * t
        } else if ambient <= 0.4 {
            let t = (ambient / 0.4).clamp(0.0, 1.0);
            0.52 - 0.14 * t
        } else {
            let t = ((ambient - 0.4) / 0.3).clamp(0.0, 1.0);
            let s = t * t * (3.0 - 2.0 * t);
            0.38 + (0.085 - 0.38) * s
        };
        let scatter = (rain * 0.55 + haze * 0.75).clamp(0.0, 1.0);
        let alpha = (base_alpha + (0.48 - base_alpha).max(0.0) * scatter * 0.75).clamp(0.04, 0.55);
        let radius = 0.0015 - 0.0004 * ((ambient - 0.4) / 0.6).clamp(0.0, 1.0);
        let dot_a = 0.82 + 0.14 * (1.0 - ambient);
        (
            radius,
            alpha,
            [3.60_f32, 0.14, 0.12],
            dot_a.clamp(0.75, 0.96),
            [5.80_f32, 0.24, 0.18],
        )
    };

    let dot_fade = laser_range_fade(beam_len_m, max_range_m);
    let dot_radius_m = (0.014 + beam_len_m * 0.0008).clamp(0.014, 0.075);
    let dot_alpha = if beam.hit_surface {
        (dot_base_alpha * dot_fade).clamp(0.0, 1.0)
    } else {
        0.0
    };

    Some(LaserBeamVisuals {
        beam_radius_m,
        beam_alpha,
        beam_color_hdr,
        dot_radius_m,
        dot_alpha,
        dot_color_hdr,
        beam_len_m,
        max_range_m,
    })
}

/// Appends 1-frame ephemeral `Laser` (+ optional `LaserDot`) instances straight into the GPU
/// additive list (completely bypassing `step_vfx_pool` for zero persistence/smear/stutter).
fn append_live_laser_gpu_instances(
    beam: &ActiveLaserBeam,
    cam_sec: [i32; 3],
    rain_level: f32,
    haze_01: f32,
    out: &mut Vec<ParticleInstanceGpu>,
) {
    let Some(vis) = compute_laser_beam_visuals(beam, rain_level, haze_01) else {
        return;
    };
    let dir = Vec3::new(
        (beam.end[0] - beam.origin[0]) as f32,
        (beam.end[1] - beam.origin[1]) as f32,
        (beam.end[2] - beam.origin[2]) as f32,
    )
    .normalize_or(Vec3::NEG_Z);
    let sx = f64::from(cam_sec[0]) * 16.0;
    let sy = f64::from(cam_sec[1]) * 16.0;
    let sz = f64::from(cam_sec[2]) * 16.0;
    let mid_rel = Vec3::new(
        ((beam.origin[0] + beam.end[0]) * 0.5 - sx) as f32,
        ((beam.origin[1] + beam.end[1]) * 0.5 - sy) as f32,
        ((beam.origin[2] + beam.end[2]) * 0.5 - sz) as f32,
    );
    out.push(ParticleInstanceGpu {
        pos_size: [mid_rel.x, mid_rel.y, mid_rel.z, vis.beam_radius_m],
        color_alpha: [
            vis.beam_color_hdr[0],
            vis.beam_color_hdr[1],
            vis.beam_color_hdr[2],
            vis.beam_alpha,
        ],
        meta: [
            ParticleKind::Laser as u32 as f32,
            vis.beam_len_m,
            vis.max_range_m,
            0.0,
        ],
        axis_len: [dir.x, dir.y, dir.z, vis.beam_len_m * 0.5],
    });
    if beam.hit_surface && vis.dot_alpha > 0.005 {
        let pull = 0.018_f32.min(vis.beam_len_m * 0.25);
        let dot_rel = Vec3::new(
            (beam.end[0] - sx) as f32 - dir.x * pull,
            (beam.end[1] - sy) as f32 - dir.y * pull,
            (beam.end[2] - sz) as f32 - dir.z * pull,
        );
        out.push(ParticleInstanceGpu {
            pos_size: [dot_rel.x, dot_rel.y, dot_rel.z, vis.dot_radius_m],
            color_alpha: [
                vis.dot_color_hdr[0],
                vis.dot_color_hdr[1],
                vis.dot_color_hdr[2],
                vis.dot_alpha,
            ],
            meta: [ParticleKind::LaserDot as u32 as f32, 0.0, 0.0, 0.0],
            axis_len: [0.0; 4],
        });
    }
}

/// Emits engine fire flames/smoke/sparks and vaporized fuel-leak trails behind damaged active UAVs.
pub(crate) fn step_uav_damage_trails(
    pool: &mut Sector0VfxPool,
    ws: &Sector0ClientWorldState,
    dt: f32,
    mut lights: Option<&mut Sector0DynamicLights>,
) {
    if !dt.is_finite() || dt <= 0.0 || ws.uavs.is_empty() {
        return;
    }
    pool.uav_damage_accum_s += dt;
    const CADENCE_S: f32 = 0.045;
    if pool.uav_damage_accum_s < CADENCE_S {
        return;
    }
    pool.uav_damage_accum_s %= CADENCE_S;

    for u in ws.uavs.values() {
        let on_fire = (u.flags & UAV_FLAG_ON_FIRE) != 0;
        let fuel_leak = (u.flags & UAV_FLAG_FUEL_LEAK) != 0;
        let engine_damaged = (u.flags & UAV_FLAG_ENGINE_DAMAGED) != 0;
        let damaged_glide = u.flight_phase == UavFlightPhase::BurningSpiral;
        if !on_fire && !fuel_leak && !engine_damaged && !damaged_glide {
            continue;
        }
        let pose = u.render_pose();
        if !pose.pos.is_finite() {
            continue;
        }
        let rear_dir = (pose.body * Vec3::Z).try_normalize().unwrap_or_else(|| {
            let v = Vec3::from_array(u.vel);
            (-v).normalize_or(Vec3::Z)
        });
        let tail_z = if u.spec_id == "shahed_136" { 1.475 } else { 0.55 };
        let tail_off = pose.body * Vec3::new(0.0, 0.0, tail_z);
        let emit_pos = [
            pose.pos.x + f64::from(tail_off.x),
            pose.pos.y + f64::from(tail_off.y),
            pose.pos.z + f64::from(tail_off.z),
        ];
        if !emit_pos.iter().all(|v| v.is_finite()) {
            continue;
        }

        if on_fire {
            let flame = Particle {
                pos_world: emit_pos,
                vel: [
                    rear_dir.x * 1.4 + pool.rand_signed() * 0.45,
                    rear_dir.y * 1.4 + 0.35 + pool.next_rand() * 0.45,
                    rear_dir.z * 1.4 + pool.rand_signed() * 0.45,
                ],
                size: 0.22 + pool.next_rand() * 0.12,
                grow_rate: 0.55,
                color_hdr: [2.8, 1.15, 0.22],
                alpha: 0.90,
                kind: ParticleKind::Fireball,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: -0.8,
                drag: 1.8,
                age: 0.0,
                lifetime: 0.22 + pool.next_rand() * 0.14,
                soft_fade: 0.35,
            };
            pool.push(flame);
            let smoke = Particle {
                pos_world: emit_pos,
                vel: [
                    rear_dir.x * 0.9 + pool.rand_signed() * 0.35,
                    0.45 + pool.next_rand() * 0.40,
                    rear_dir.z * 0.9 + pool.rand_signed() * 0.35,
                ],
                size: 0.24 + pool.next_rand() * 0.10,
                grow_rate: 0.85,
                color_hdr: [0.07, 0.065, 0.06],
                alpha: 0.78,
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: -0.35,
                drag: 1.15,
                age: 0.0,
                lifetime: 1.8 + pool.next_rand() * 0.8,
                soft_fade: 0.55,
            };
            pool.push(smoke);
            let spark = Particle {
                pos_world: emit_pos,
                vel: [
                    rear_dir.x * 2.5 + pool.rand_signed() * 1.6,
                    rear_dir.y * 2.5 + pool.rand_signed() * 1.2,
                    rear_dir.z * 2.5 + pool.rand_signed() * 1.6,
                ],
                size: 0.048,
                grow_rate: 0.0,
                color_hdr: [3.2, 1.8, 0.45],
                alpha: 0.95,
                kind: ParticleKind::Spark,
                rot_rad: 0.0,
                gravity: 6.5,
                drag: 0.9,
                age: 0.0,
                lifetime: 0.30 + pool.next_rand() * 0.18,
                soft_fade: 0.15,
            };
            pool.push(spark);
            if let Some(ref mut l) = lights {
                l.push_transient(
                    DynamicLightInput::point(emit_pos, 10.0, [1.0, 0.48, 0.14], 2.8),
                    0.10,
                );
            }
        }
        if fuel_leak {
            let mist = Particle {
                pos_world: emit_pos,
                vel: [
                    rear_dir.x * 1.1 + pool.rand_signed() * 0.28,
                    rear_dir.y * 1.1 - 0.15 + pool.rand_signed() * 0.18,
                    rear_dir.z * 1.1 + pool.rand_signed() * 0.28,
                ],
                size: 0.14 + pool.next_rand() * 0.08,
                grow_rate: 0.55,
                color_hdr: [0.76, 0.80, 0.84],
                alpha: 0.42,
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: 0.35,
                drag: 1.4,
                age: 0.0,
                lifetime: 1.4 + pool.next_rand() * 0.6,
                soft_fade: 0.45,
            };
            pool.push(mist);
        } else if engine_damaged && !on_fire {
            let puff = Particle {
                pos_world: emit_pos,
                vel: [
                    rear_dir.x * 0.8 + pool.rand_signed() * 0.25,
                    0.25 + pool.next_rand() * 0.25,
                    rear_dir.z * 0.8 + pool.rand_signed() * 0.25,
                ],
                size: 0.16 + pool.next_rand() * 0.08,
                grow_rate: 0.45,
                color_hdr: [0.22, 0.21, 0.20],
                alpha: 0.52,
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: -0.20,
                drag: 1.3,
                age: 0.0,
                lifetime: 1.2 + pool.next_rand() * 0.4,
                soft_fade: 0.45,
            };
            pool.push(puff);
        }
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
    sun_dir: [f32; 4],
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PlacementKey {
    sections_offset: u64,
    quads_offset: u64,
    quads_len: usize,
    quads_ptr: usize,
    vertices_offset: u64,
    vertices_len: usize,
    vertices_ptr: usize,
    faces_offset: u64,
    section: [i32; 3],
}

#[derive(Resource, Default)]
pub(crate) struct BlockSpriteCache {
    /// `BlockStateId::number() as u16 -> (sprite_id, tint_idx, face_priority)`.
    by_state: HashMap<u16, (u16, u8, u8)>,
    /// Fingerprints of `Upload::Geometry(Placement)` entries already inspected in `Uploads`,
    /// swapped with `next_seen_placements` each extract so extraction is O(new uploads) with zero allocs.
    seen_placements: HashSet<PlacementKey>,
    next_seen_placements: HashSet<PlacementKey>,
    last_reset_epoch: u64,
    last_dimension_key: Option<String>,
}

impl BlockSpriteCache {
    fn clear_if_reset(&mut self, reset_epoch: u64, dim_key: Option<&str>) {
        let epoch_changed = self.last_reset_epoch != reset_epoch;
        let dim_changed = match (&self.last_dimension_key, dim_key) {
            (Some(prev), Some(curr)) => prev != curr,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if epoch_changed || dim_changed {
            self.by_state.clear();
            self.seen_placements.clear();
            self.next_seen_placements.clear();
        }
        self.last_reset_epoch = reset_epoch;
        self.last_dimension_key = dim_key.map(str::to_owned);
    }

    fn placement_key(p: &Placement) -> Option<PlacementKey> {
        let [desc] = p.sections.1.as_slice() else {
            return None;
        };
        if desc.scale != 1 || (p.quads.1.is_empty() && p.vertices.1.is_empty()) {
            return None;
        }
        Some(PlacementKey {
            sections_offset: p.sections.0,
            quads_offset: p.quads.0,
            quads_len: p.quads.1.len(),
            quads_ptr: p.quads.1.as_ptr() as usize,
            vertices_offset: p.vertices.0,
            vertices_len: p.vertices.1.len(),
            vertices_ptr: p.vertices.1.as_ptr() as usize,
            faces_offset: p.faces.0,
            section: desc.section,
        })
    }

    fn observe_uploads(&mut self, queue: &Uploads, columns: &ColumnStore) -> usize {
        self.observe_uploads_with(queue, |cache, p| cache.observe_placement(p, columns))
    }

    fn observe_uploads_with(
        &mut self,
        queue: &Uploads,
        mut on_new: impl FnMut(&mut Self, &Placement),
    ) -> usize {
        let waiting = queue.waiting();
        if waiting == 0 {
            self.seen_placements.clear();
            return 0;
        }
        self.next_seen_placements.clear();
        let mut newly_inspected = 0usize;
        for _ in 0..waiting {
            let Some(upload) = queue.pop() else { break };
            if let Upload::Geometry(p) = &upload
                && let Some(key) = Self::placement_key(p)
            {
                if self.seen_placements.contains(&key) {
                    self.next_seen_placements.insert(key);
                } else {
                    on_new(self, p);
                    self.next_seen_placements.insert(key);
                    newly_inspected += 1;
                }
            }
            queue.push(upload);
        }
        std::mem::swap(&mut self.seen_placements, &mut self.next_seen_placements);
        self.next_seen_placements.clear();
        newly_inspected
    }

    fn observe_placement(&mut self, p: &Placement, columns: &ColumnStore) {
        let [desc] = p.sections.1.as_slice() else {
            return;
        };
        if desc.scale != 1 {
            return;
        }
        let sec_base = IVec3::from_array(desc.section) * 16;
        // Cache `desc.section` once per meshed section instead of hashing `ColumnStore` per quad.
        let cached_sec = columns
            .get(ColumnPos::new(desc.section[0], desc.section[2]))
            .and_then(|col| col.section(desc.section[1]));
        let lookup_state = |lx: i32, ly: i32, lz: i32| -> Option<mcrs_voxel::BlockStateId> {
            if (0..16).contains(&lx)
                && (0..16).contains(&ly)
                && (0..16).contains(&lz)
                && let Some(sec) = cached_sec
            {
                let idx = LocalPos::new(lx as u8, ly as u8, lz as u8).index();
                return sec.blocks.get(idx).copied();
            }
            columns
                .block(BlockPos::new(
                    sec_base.x + lx,
                    sec_base.y + ly,
                    sec_base.z + lz,
                ))
                .ok()
        };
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
            if let Some(state) = lookup_state(x, y, z) {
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
            if let Some(state) = lookup_state(local.x, local.y, local.z) {
                let key = state.number();
                self.by_state.entry(key).or_insert((sprite, tint, 2));
            }
        }
    }
}

/// Caches the camera 3x3 chunk `Neighbourhood` plus the last out-of-range chunk neighbourhood
/// so per-particle voxel light sampling eliminates ~2.6M `HashMap` lookups/sec during rain/snow.
struct CachedLightSampler<'a> {
    columns: &'a ColumnStore,
    primary: Option<(ColumnPos, Neighbourhood)>,
    last_far: Option<(ColumnPos, Neighbourhood)>,
}

impl<'a> CachedLightSampler<'a> {
    fn new(columns: &'a ColumnStore, cam_origin: Option<&CameraOrigin>) -> Self {
        let primary = cam_origin.map(|o| {
            let pos = ColumnPos::new(o.section.x, o.section.z);
            (pos, columns.around(pos))
        });
        Self {
            columns,
            primary,
            last_far: None,
        }
    }

    #[inline]
    fn sample(&mut self, pos_world: [f64; 3]) -> u8 {
        if !pos_world.iter().all(|v| v.is_finite()) {
            return 0x0F;
        }
        let bx = pos_world[0].floor() as i32;
        let by = pos_world[1].floor() as i32;
        let bz = pos_world[2].floor() as i32;
        let bp = BlockPos::new(bx, by, bz);
        let cx = bx.div_euclid(16);
        let cz = bz.div_euclid(16);
        if let Some((origin, ref nb)) = self.primary
            && cx.abs_diff(origin.x) <= 1
            && cz.abs_diff(origin.z) <= 1
        {
            return nb.light(bp).unwrap_or(0x0F);
        }
        if let Some((origin, ref nb)) = self.last_far
            && cx.abs_diff(origin.x) <= 1
            && cz.abs_diff(origin.z) <= 1
        {
            return nb.light(bp).unwrap_or(0x0F);
        }
        let col_pos = ColumnPos::new(cx, cz);
        let nb = self.columns.around(col_pos);
        let val = nb.light(bp).unwrap_or(0x0F);
        self.last_far = Some((col_pos, nb));
        val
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
    bgl: wgpu::BindGroupLayout,
    instances_buf: wgpu::Buffer,
}

#[derive(Default)]
struct VfxScratch {
    opaque_parts: Vec<ParticleInstanceGpu>,
    weather_parts: Vec<ParticleInstanceGpu>,
    glass_parts: Vec<(f32, ParticleInstanceGpu)>,
    smoke_parts: Vec<(f32, ParticleInstanceGpu)>,
    additive_parts: Vec<ParticleInstanceGpu>,
    flat: Vec<ParticleInstanceGpu>,
    chip_gpu: Vec<BlockChipInstanceGpu>,
}

impl VfxScratch {
    fn clear(&mut self) {
        self.opaque_parts.clear();
        self.weather_parts.clear();
        self.glass_parts.clear();
        self.smoke_parts.clear();
        self.additive_parts.clear();
        self.flat.clear();
        self.chip_gpu.clear();
    }
}

#[derive(Resource)]
pub(crate) struct VfxGpuPipeline {
    opaque_pipeline: wgpu::RenderPipeline,
    weather_pipeline: wgpu::RenderPipeline,
    glass_shard_pipeline: wgpu::RenderPipeline,
    smoke_pipeline: wgpu::RenderPipeline,
    additive_pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    instances_buf: wgpu::Buffer,
    _fallback_occl_tex: wgpu::Texture,
    fallback_occl_view: wgpu::TextureView,
    fallback_occl_samp: wgpu::Sampler,
    scratch: VfxScratch,
}

#[derive(SystemParam)]
struct StepVfxWorld<'w> {
    columns: Option<Res<'w, ColumnStore>>,
    blocks: Option<Res<'w, Blocks>>,
    world_state: Option<Res<'w, Sector0ClientWorldState>>,
    catalog: Option<Res<'w, VehicleSpecCatalog>>,
    render_cfg: Option<Res<'w, Sector0RenderConfig>>,
    inf: Option<Res<'w, crate::infantry::state::InfantryControlState>>,
    live_muzzle: Option<Res<'w, super::viewmodel_pass::LiveMuzzlePoseShare>>,
}

#[derive(SystemParam)]
struct StepVfxOutputs<'w> {
    atm: Option<ResMut<'w, Sector0AtmosphereState>>,
    lights: Option<ResMut<'w, Sector0DynamicLights>>,
    decals: Option<ResMut<'w, Sector0DecalStore>>,
    blood_soak: Option<ResMut<'w, super::geo_gbuffer::VehicleBloodSoakQueue>>,
    pool: ResMut<'w, Sector0VfxPool>,
}

#[derive(SystemParam)]
pub(crate) struct VfxPassTargets<'w> {
    depth_copy: Option<Res<'w, Sector0DepthCopy>>,
    hdr_target: Option<Res<'w, Sector0HdrTarget>>,
    smoke_occl: Option<Res<'w, super::smoke::SmokeOcclusionTarget>>,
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
    time: Res<Time>,
    state: Option<Res<Sector0ClientWorldState>>,
    sockets: Option<Res<super::geo_gbuffer::FxSockets>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut atm: Option<ResMut<Sector0AtmosphereState>>,
    joined: Query<&JoinedGame>,
    camera: Option<Res<CameraMode>>,
    cam_origin: Option<Res<CameraOrigin>>,
    inf: Option<Res<crate::infantry::state::InfantryControlState>>,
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
                if p.motor_burn_s.is_finite() && p.motor_burn_s > 0.0 {
                    if pool.rocket_projectile_ids.len() >= 256 {
                        pool.rocket_projectile_ids.clear();
                    }
                    pool.rocket_projectile_ids
                        .insert(p.projectile_id, p.caliber_mm);
                    gunfire::spawn_rocket_tube_ignition(
                        &mut pool,
                        p.origin,
                        p.velocity,
                        p.caliber_mm,
                        Some(&mut lights),
                    );
                } else {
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
                    if p.caliber_mm >= 35.0 {
                        if p.owner_vehicle_id != 0 {
                            pool.vehicle_tracks
                                .entry(p.owner_vehicle_id)
                                .or_default()
                                .cannon_heat_s = 4.5;
                        }
                        if let Some(atm) = atm.as_deref_mut()
                            && p.origin.iter().all(|v| v.is_finite())
                        {
                            atm.push_heat_plume(WorldHeatPlume {
                                pos_world: p.origin,
                                radius_m: 0.90,
                                height_m: 1.75,
                                strength: (0.58 + (p.caliber_mm / 155.0).clamp(0.0, 0.37))
                                    .clamp(0.55, 0.95),
                                rise_speed: 2.8,
                                age_s: 0.0,
                                lifetime_s: 3.0,
                            });
                        }
                    }
                }
            }
            ServerMessage::BackblastEvent(bb) => {
                // Vehicle MLRS pod backblast (`vehicle_id != 0`); launcher RATO (`vehicle_id == 0`)
                // is rendered with dedicated solid-rocket VFX on `BlastWaveEvent(BLAST_SOURCE_RATO_LAUNCH)`.
                if bb.vehicle_id != 0
                    && bb.origin.iter().all(|v| v.is_finite())
                    && !pool.has_recent_backblast_vfx(bb.origin, 2.5)
                {
                    let dir = Vec3::from_array(bb.dir).normalize_or(Vec3::Z);
                    let probe_d = (bb.length_m * 0.28).clamp(1.5, 5.5);
                    let probe_pos = [
                        bb.origin[0] + f64::from(dir.x * probe_d),
                        bb.origin[1] + f64::from(dir.y * probe_d),
                        bb.origin[2] + f64::from(dir.z * probe_d),
                    ];
                    let ground = gunfire::probe_ground_below(
                        columns.as_deref(),
                        blocks.as_deref(),
                        probe_pos,
                        6,
                        atm_wetness,
                        atm_rain,
                        atm_snow,
                    );
                    gunfire::spawn_backblast_cone(
                        &mut pool,
                        bb.origin,
                        bb.dir,
                        bb.length_m,
                        bb.half_angle_deg,
                        bb.intensity,
                        ground,
                        Some(&mut lights),
                    );
                    if let Some(atm) = atm.as_deref_mut() {
                        atm.push_heat_plume(WorldHeatPlume {
                            pos_world: [
                                bb.origin[0] + f64::from(dir.x * 2.2),
                                bb.origin[1] + f64::from(dir.y * 2.2),
                                bb.origin[2] + f64::from(dir.z * 2.2),
                            ],
                            radius_m: (bb.length_m * 0.22).clamp(1.6, 3.6),
                            height_m: 4.2,
                            strength: (0.95 * bb.intensity.clamp(0.6, 1.5)).clamp(0.85, 1.35),
                            rise_speed: 4.2,
                            age_s: 0.0,
                            lifetime_s: 3.4,
                        });
                    }
                    pool.record_backblast_vfx(bb.origin);
                }
            }
            ServerMessage::WeaponShotBroadcast(shot) => {
                let dir = Vec3::from_array(shot.velocity)
                    .normalize_or(Vec3::NEG_Z)
                    .to_array();
                let is_local_shooter = local_id == Some(shot.shooter_entity_id);
                let is_local_fp = first_person && is_local_shooter;
                let local_shot_seq = inf.as_deref().map_or(0, |i| i.shot_seq);
                let now = time.elapsed_secs_f64();
                let source = glam::DVec3::from_array(shot.muzzle_world);
                // Reuse the submitted flash, even if the camera or the model
                // has moved before the corresponding network event arrived.
                let saved = if is_local_shooter {
                    pool.local_muzzle_origin(local_shot_seq, now)
                        .map(glam::DVec3::from_array)
                        .filter(|pos| pos.distance_squared(source) < 9.0)
                } else {
                    None
                };
                let visible = saved
                    .or_else(|| sockets.as_deref()?.get(shot).map(|fx| fx.flash))
                    .unwrap_or(source);
                let origin = visible.to_array();
                if !origin.iter().all(|x| x.is_finite()) {
                    continue;
                }
                pool.tracer_anchors
                    .record(shot.shooter_entity_id, now, source, visible);
                gunfire::handle_weapon_shot_broadcast_muzzle_vfx(
                    &mut pool,
                    origin,
                    dir,
                    shot.weapon_kind,
                    shot.muzzle_kind,
                    shot.suppressed,
                    is_local_shooter,
                    is_local_fp,
                    local_shot_seq,
                    time.elapsed_secs_f64(),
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
                let was_rocket = pool
                    .rocket_projectile_ids
                    .remove(&imp.projectile_id)
                    .is_some();
                if matches!(imp.kind, ImpactKind::Ricochet | ImpactKind::NonPenetration)
                    && (imp.hit_vehicle_id.is_some() || imp.kind == ImpactKind::Ricochet)
                {
                    // Metallic armor spark fan + short flash strictly on vehicle hits or ricochets.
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
                    if imp.hit_vehicle_id.is_some() && imp.caliber_mm >= 40.0 {
                        gunfire::spawn_armor_spark_shower(
                            &mut pool,
                            imp.pos,
                            imp.normal,
                            imp.caliber_mm,
                            0.0,
                        );
                    }
                } else if imp.tnt_eq_kg.is_finite() && imp.tnt_eq_kg > 0.01 {
                    let profile = if matches!(imp.kind, ImpactKind::TurretToss | ImpactKind::Blowout)
                    {
                        explosion::ExplosionProfile::Cookoff
                    } else if was_rocket {
                        explosion::ExplosionProfile::HeavyRocket
                    } else {
                        explosion::ExplosionProfile::from_blast(
                            imp.tnt_eq_kg,
                            BLAST_SOURCE_EXPLOSION,
                        )
                    };
                    explosion::spawn_parametric_explosion_with_yield(
                        &mut pool,
                        imp.pos,
                        profile,
                        columns.as_deref(),
                        blocks.as_deref(),
                        cam_world_pos,
                        wind_xz,
                        Some(&mut lights),
                        Some(&mut decals),
                        Some(imp.tnt_eq_kg),
                    );
                    if let Some(atm) = atm.as_deref_mut() {
                        let y_scale = imp.tnt_eq_kg.cbrt();
                        atm.push_heat_plume(WorldHeatPlume {
                            pos_world: imp.pos,
                            radius_m: (1.35 + y_scale * 0.85).clamp(1.35, 5.5),
                            height_m: (3.2 + y_scale * 1.1).clamp(3.2, 7.5),
                            strength: (0.85 + y_scale * 0.14).clamp(0.85, 1.30),
                            rise_speed: 3.4,
                            age_s: 0.0,
                            lifetime_s: (2.5 + y_scale * 0.85).clamp(2.5, 5.0),
                        });
                    }
                    if imp.hit_vehicle_id.is_some() {
                        gunfire::spawn_armor_spark_shower(
                            &mut pool,
                            imp.pos,
                            imp.normal,
                            imp.caliber_mm,
                            imp.tnt_eq_kg,
                        );
                    }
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
                    if imp.hit_vehicle_id.is_none() {
                        push_kinetic_terrain_bullet_hole(
                            &mut pool,
                            &mut decals,
                            columns.as_deref(),
                            blocks.as_deref(),
                            imp.pos,
                            imp.normal,
                            imp.caliber_mm,
                            surface,
                        );
                    }
                    if imp.hit_vehicle_id.is_some() && imp.caliber_mm >= 40.0 {
                        gunfire::spawn_armor_spark_shower(
                            &mut pool,
                            imp.pos,
                            imp.normal,
                            imp.caliber_mm,
                            0.0,
                        );
                    }
                }
            }
            ServerMessage::BlastWaveEvent(blast) => {
                if blast.source_kind == BLAST_SOURCE_RATO_LAUNCH
                    && blast.origin.iter().all(|v| v.is_finite())
                {
                    let dir = Vec3::from_array(blast.dir).normalize_or(Vec3::Z);
                    let probe_pos = [
                        blast.origin[0] + f64::from(dir.x * 2.5),
                        blast.origin[1] + f64::from(dir.y * 2.5),
                        blast.origin[2] + f64::from(dir.z * 2.5),
                    ];
                    let ground = gunfire::probe_ground_below(
                        columns.as_deref(),
                        blocks.as_deref(),
                        probe_pos,
                        6,
                        atm_wetness,
                        atm_rain,
                        atm_snow,
                    );
                    gunfire::spawn_rato_launch_vfx(
                        &mut pool,
                        blast.origin,
                        blast.dir,
                        ground,
                        Some(&mut lights),
                    );
                    if let Some(atm) = atm.as_deref_mut() {
                        atm.push_heat_plume(WorldHeatPlume {
                            pos_world: probe_pos,
                            radius_m: 1.9,
                            height_m: 3.6,
                            strength: 1.05,
                            rise_speed: 3.8,
                            age_s: 0.0,
                            lifetime_s: 3.0,
                        });
                    }
                    pool.record_backblast_vfx(blast.origin);
                } else if blast.source_kind == BLAST_SOURCE_BACKBLAST
                    && blast.origin.iter().all(|v| v.is_finite())
                    && !pool.has_recent_backblast_vfx(blast.origin, 2.5)
                {
                    let dir = Vec3::from_array(blast.dir).normalize_or(Vec3::Z);
                    let probe_pos = [
                        blast.origin[0] + f64::from(dir.x * 3.5),
                        blast.origin[1] + f64::from(dir.y * 3.5),
                        blast.origin[2] + f64::from(dir.z * 3.5),
                    ];
                    let ground = gunfire::probe_ground_below(
                        columns.as_deref(),
                        blocks.as_deref(),
                        probe_pos,
                        6,
                        atm_wetness,
                        atm_rain,
                        atm_snow,
                    );
                    gunfire::spawn_backblast_cone(
                        &mut pool,
                        blast.origin,
                        blast.dir,
                        14.0,
                        26.0,
                        1.0,
                        ground,
                        Some(&mut lights),
                    );
                    if let Some(atm) = atm.as_deref_mut() {
                        atm.push_heat_plume(WorldHeatPlume {
                            pos_world: probe_pos,
                            radius_m: 2.6,
                            height_m: 4.2,
                            strength: 1.05,
                            rise_speed: 4.2,
                            age_s: 0.0,
                            lifetime_s: 3.4,
                        });
                    }
                    pool.record_backblast_vfx(blast.origin);
                } else if matches!(
                    blast.source_kind,
                    BLAST_SOURCE_EXPLOSION
                        | BLAST_SOURCE_SHAHED_DETONATION
                        | BLAST_SOURCE_GRENADE_BLAST
                ) && blast.tnt_eq_kg.is_finite()
                    && blast.tnt_eq_kg > 0.01
                    && !pool.has_recent_voxel_blast(blast.origin, 2.0)
                {
                    // Never double-spawn a full explosion fireball/mushroom cloud at the cannon muzzle;
                    // for non-muzzle explosions already spawned via `spawn_explosion` without world
                    // columns (grenades, UAV/drop ordnance), attach voxel chips, spray & ceiling crumble.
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
                    if let Some(atm) = atm.as_deref_mut() {
                        let y_scale = blast.tnt_eq_kg.cbrt();
                        atm.push_heat_plume(WorldHeatPlume {
                            pos_world: blast.origin,
                            radius_m: (1.35 + y_scale * 0.85).clamp(1.35, 5.5),
                            height_m: (3.2 + y_scale * 1.1).clamp(3.2, 7.5),
                            strength: (0.85 + y_scale * 0.14).clamp(0.85, 1.30),
                            rise_speed: 3.4,
                            age_s: 0.0,
                            lifetime_s: (2.5 + y_scale * 0.85).clamp(2.5, 5.0),
                        });
                    }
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
                        if let Some(atm) = atm.as_deref_mut() {
                            atm.push_heat_plume(WorldHeatPlume {
                                pos_world: cue.pos,
                                radius_m: 2.0,
                                height_m: 5.0,
                                strength: 1.2,
                                rise_speed: 4.0,
                                age_s: 0.0,
                                lifetime_s: 4.2,
                            });
                        }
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
                        if let Some(atm) = atm.as_deref_mut() {
                            atm.push_heat_plume(WorldHeatPlume {
                                pos_world: cue.pos,
                                radius_m: 1.3,
                                height_m: 3.0,
                                strength: 0.95,
                                rise_speed: 3.4,
                                age_s: 0.0,
                                lifetime_s: 2.5,
                            });
                        }
                        pool.record_voxel_blast(cue.pos);
                    }
                    _ => {}
                }
            }
            ServerMessage::SmokeCloud(smoke) => {
                // Accept instant smoke cloud broadcasts in both debug and release builds;
                // `smoke::receive` deduplicates by `cloud_id` and snapshots reconcile in-place.
                super::smoke::receive(&mut pool.smoke_clouds, smoke);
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
                            [0.14 + u0 * 0.10, 0.22, 0.14 + u1 * 0.10],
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
                    let seed = if matches!(d.kind, sector0_protocol::DecalKind::ShrapnelChips) {
                        f32::from(((h >> 16) ^ h) as u16) / 65536.0
                    } else {
                        (d.pos[0].wrapping_mul(31) ^ d.pos[2]) as f32 * 0.13
                    };
                    decals.push(DecalEntry {
                        pos_world: pos,
                        yaw_rad,
                        normal,
                        half_extents: half,
                        kind,
                        color,
                        alpha,
                        seed,
                        support_block: support,
                        support_state: None,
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
    world: StepVfxWorld,
    out: StepVfxOutputs,
) {
    let StepVfxWorld {
        columns,
        blocks,
        world_state,
        catalog,
        render_cfg,
        inf,
        live_muzzle,
    } = world;
    let StepVfxOutputs {
        mut atm,
        mut lights,
        mut decals,
        mut blood_soak,
        mut pool,
    } = out;
    if ended.read().next().is_some() {
        pool.particles.clear();
        pool.block_chips.clear();
        pool.smoke_clouds.clear();
        pool.bore_wisps.clear();
        pool.ricochet_sparks.clear();
        pool.debris_rains.clear();
        pool.crater_embers.clear();
        pool.recent_voxel_blasts.clear();
        pool.recent_backblasts.clear();
        pool.rocket_projectile_ids.clear();
        pool.rocket_trail_anchors.clear();
        pool.uav_rato_anchors.clear();
        pool.uav_damage_accum_s = 0.0;
        pool.reset_epoch = pool.reset_epoch.wrapping_add(1);
        pool.local_1p_muzzle_vfx.clear();
        pool.tracer_anchors = Default::default();
        pool.local_hot_barrel_accum_s = 0.0;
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
        tr.cannon_heat_s = (tr.cannon_heat_s - dt).max(0.0);
    }
    if let Some(ws) = world_state.as_deref() {
        let mut accum = pool.projectile_trail_accum_s;
        gunfire::step_projectile_trails(&mut pool, ws, &mut accum, dt, lights.as_deref_mut());
        pool.projectile_trail_accum_s = accum;
        gunfire::step_uav_rato_trails(&mut pool, ws, dt, lights.as_deref_mut());
        step_uav_damage_trails(&mut pool, ws, dt, lights.as_deref_mut());
    }

    // Step post-shot bore-evacuator and heated small-arms wisps with shared wind drift.
    pool.step_bore_wisps(dt, wind_xz);

    // Hot-barrel smoke wisp (§8.9): emit subtle rising thin wisps from live 1P barrel when heat_01 > 0.45.
    let local_heat_01 = inf.as_deref().map_or(0.0, |i| {
        let recoil_heat = if i.recoil.heat_01.is_finite() {
            i.recoil.heat_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let synced_heat = i
            .qa
            .weapon_override
            .as_ref()
            .or_else(|| world_state.as_deref().and_then(|ws| ws.local_weapon.as_ref()))
            .map_or(0.0, |w| f32::from(w.heat_q) / 255.0);
        recoil_heat.max(synced_heat).clamp(0.0, 1.0)
    });
    let live_muzzle_pose = live_muzzle
        .as_deref()
        .and_then(|share| share.0.try_read().ok().and_then(|g| *g));
    // Keep the emitter threshold independent from the much higher simulation
    // overheat limit. Pause during service so smoke cannot trail through a hand.
    let visual_heat = inf.as_deref().map_or(0., |i| {
        if i.displayed_weapon.is_none()
            || i.fire_anim_s < 0.14
            || i.viewmodel_pose.reload_progress_01 > 0.
            || i.stow_remaining_s > 0.
        {
            return 0.;
        }
        crate::infantry::traversal::smooth((local_heat_01 - 0.045) / 0.31)
    });
    pool.step_local_hot_barrel_wisp(dt, visual_heat, live_muzzle_pose, wind_xz);

    // Drain Tank Crush 2.0 blood-soak events and charge nearest vehicle track(s) within <= 5.5 m.
    if let Some(soak_queue) = blood_soak.as_deref_mut()
        && !soak_queue.0.is_empty()
    {
        for ev in soak_queue.0.drain(..) {
            if !ev.crush_pos.is_finite() {
                continue;
            }
            let Some(ws) = world_state.as_deref() else {
                continue;
            };
            let max_d2 = BLOODY_TRACK_SOAK_RADIUS_M * BLOODY_TRACK_SOAK_RADIUS_M;
            let nearest = ws
                .vehicles
                .iter()
                .filter_map(|(&vid, v)| {
                    let vp = v.smooth_pos();
                    let dx = ev.crush_pos.x - vp[0];
                    let dy = ev.crush_pos.y - vp[1];
                    let dz = ev.crush_pos.z - vp[2];
                    let d2 = dx * dx + dy * dy + dz * dz;
                    (d2.is_finite() && d2 <= max_d2).then_some((d2, vid, vp, v.smooth_hull_quat()))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, vid, vp, q)) = nearest {
                let right_world = q * Vec3::X;
                let right_xz = Vec3::new(right_world.x, 0.0, right_world.z).normalize_or(Vec3::X);
                let delta = Vec3::new(
                    (ev.crush_pos.x - vp[0]) as f32,
                    0.0,
                    (ev.crush_pos.z - vp[2]) as f32,
                );
                let lat = delta.dot(right_xz);
                pool.vehicle_tracks
                    .entry(vid)
                    .or_default()
                    .soak_blood(lat, ev.distance_m);
            }
        }
    }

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
        let mut fpe_jobs: Vec<([f64; 3], glam::Quat)> = Vec::new();
        let mut light_jobs: Vec<[f64; 3]> = Vec::new();
        let mut heat_plume_jobs: Vec<WorldHeatPlume> = Vec::new();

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
            if let Some(prev_fpe) = tr.prev_fpe_charges
                && v.fpe_charges < prev_fpe
            {
                let deck_local = spec
                    .and_then(|sp| {
                        let sc = 1.0 / sp.units_per_meter.max(1.0);
                        sp.modules
                            .iter()
                            .find(|m| m.kind == ModuleKind::Engine)
                            .map(|m| {
                                Vec3::new(
                                    -m.center[0] * sc,
                                    (m.center[1] + m.half_extents[1] + 2.0) * sc,
                                    m.center[2] * sc,
                                )
                            })
                    })
                    .unwrap_or(Vec3::new(0.0, 1.68, 2.65));
                let w_off = q * deck_local;
                fpe_jobs.push((
                    [
                        pos[0] + f64::from(w_off.x),
                        pos[1] + f64::from(w_off.y),
                        pos[2] + f64::from(w_off.z),
                    ],
                    q,
                ));
            }
            tr.prev_fpe_charges = Some(v.fpe_charges);
            tr.prev_rpm = v.engine_rpm;
            tr.prev_vy = v.vel[1];

            // Stamp double bloody track trail (8-12 m) after crushing an infantry body,
            // and stamp normal chevron `DecalKind::TrackMark` every 0.50 m on soft terrain.
            if let Some(decals_store) = decals.as_deref_mut() {
                let (left_pos, right_pos) = vehicle_track_contact_points(pos, q, spec);
                let yaw_rad = v.smooth_yaw_rad();
                if tr.left_blood_m > 0.0 || tr.right_blood_m > 0.0 {
                    let left_ground =
                        probe_dry_ground_block(columns.as_deref(), blocks.as_deref(), left_pos);
                    let right_ground =
                        probe_dry_ground_block(columns.as_deref(), blocks.as_deref(), right_pos);
                    tr.step_bloody_track_marks(
                        left_pos,
                        right_pos,
                        yaw_rad,
                        left_ground,
                        right_ground,
                        decals_store,
                    );
                }
                let u_per_m = spec
                    .map(|s| s.units_per_meter)
                    .filter(|u| u.is_finite() && *u > 0.0)
                    .unwrap_or(16.0);
                let left_dist_m = v.smooth_left_track_distance() / u_per_m;
                let right_dist_m = v.smooth_right_track_distance() / u_per_m;
                let left_due = tr.left_last_dist.is_some_and(|p| {
                    let d = (left_dist_m - p).abs();
                    d >= NORMAL_TRACK_STAMP_STEP_M && d <= 6.0
                });
                let right_due = tr.right_last_dist.is_some_and(|p| {
                    let d = (right_dist_m - p).abs();
                    d >= NORMAL_TRACK_STAMP_STEP_M && d <= 6.0
                });
                let left_soft = if left_due {
                    probe_soft_track_ground(
                        columns.as_deref(),
                        blocks.as_deref(),
                        left_pos,
                        atm_wetness,
                    )
                } else {
                    None
                };
                let right_soft = if right_due {
                    probe_soft_track_ground(
                        columns.as_deref(),
                        blocks.as_deref(),
                        right_pos,
                        atm_wetness,
                    )
                } else {
                    None
                };
                let track_half_w = if spec
                    .is_some_and(|s| s.tracks_left.is_none() && s.tracks_right.is_none())
                {
                    0.22
                } else {
                    0.34
                };
                tr.step_normal_track_marks(
                    left_pos,
                    right_pos,
                    left_dist_m,
                    right_dist_m,
                    yaw_rad,
                    track_half_w,
                    left_soft,
                    right_soft,
                    decals_store,
                );
            }

            // World heat-haze plumes: engine exhausts (strongest on Abrams AGT1500 gas turbine)
            // and heated / recently fired cannon barrels.
            if !knocked_out {
                let (ex_strength, ex_radius, ex_height, ex_rise) = if is_turbine {
                    (
                        (0.78 + 0.22 * rpm_norm).clamp(0.78, 1.0),
                        1.25_f32,
                        2.6_f32,
                        3.2 + rpm_norm * 1.4,
                    )
                } else {
                    (
                        (0.55 + 0.20 * rpm_norm).clamp(0.55, 0.75),
                        0.90_f32,
                        1.9_f32,
                        2.2 + rpm_norm * 1.0,
                    )
                };
                let mut pushed_ex_plume = false;
                if let Some(sp) = spec {
                    let scale = 1.0 / sp.units_per_meter.max(1.0);
                    for ex in &sp.exhausts {
                        let local =
                            Vec3::new(-ex.pos[0] * scale, ex.pos[1] * scale, ex.pos[2] * scale);
                        let local_dir =
                            Vec3::new(-ex.dir[0], ex.dir[1], ex.dir[2]).normalize_or(Vec3::Z);
                        let w_off = q * local + (q * local_dir).normalize_or(Vec3::Z) * 0.40;
                        heat_plume_jobs.push(WorldHeatPlume {
                            pos_world: [
                                pos[0] + f64::from(w_off.x),
                                pos[1] + f64::from(w_off.y),
                                pos[2] + f64::from(w_off.z),
                            ],
                            radius_m: ex_radius,
                            height_m: ex_height,
                            strength: ex_strength,
                            rise_speed: ex_rise,
                            age_s: 0.0,
                            lifetime_s: 0.28,
                        });
                        pushed_ex_plume = true;
                    }
                }
                if !pushed_ex_plume {
                    let w_off = q * Vec3::new(0.0, 1.16, 4.15);
                    heat_plume_jobs.push(WorldHeatPlume {
                        pos_world: [
                            pos[0] + f64::from(w_off.x),
                            pos[1] + f64::from(w_off.y),
                            pos[2] + f64::from(w_off.z),
                        ],
                        radius_m: ex_radius,
                        height_m: ex_height,
                        strength: ex_strength,
                        rise_speed: ex_rise,
                        age_s: 0.0,
                        lifetime_s: 0.28,
                    });
                }

                let max_barrel_heat = v
                    .barrel_heat
                    .iter()
                    .copied()
                    .filter(|h| h.is_finite())
                    .fold(0.0_f32, f32::max)
                    .clamp(0.0, 1.0);
                let recent_cannon_heat = (tr.cannon_heat_s / 4.5).clamp(0.0, 1.0) * 0.85;
                let eff_barrel_heat = max_barrel_heat.max(recent_cannon_heat);
                if eff_barrel_heat > 0.15 {
                    let primary_cannon = spec.and_then(|sp| {
                        sp.weapons.iter().find(|w| {
                            matches!(
                                w.role,
                                WeaponRole::MainCannon | WeaponRole::ArtilleryHowitzer
                            )
                        })
                    });
                    if primary_cannon.is_some() || tr.cannon_heat_s > 0.0 {
                        let (barrel_y_m, barrel_len_m) = if let (Some(sp), Some(w)) =
                            (spec, primary_cannon)
                        {
                            let sc = 1.0 / sp.units_per_meter.max(1.0);
                            (
                                (w.muzzle_pos[1] * sc).clamp(1.2, 3.8),
                                ((-w.muzzle_pos[2] * sc) - 0.65).clamp(1.2, 6.2),
                            )
                        } else {
                            (2.05, 4.2)
                        };
                        let turret_rot = q * glam::Quat::from_rotation_y(v.smooth_turret_yaw_rad());
                        let barrel_dir = (turret_rot
                            * glam::Quat::from_rotation_x(v.smooth_turret_pitch_rad())
                            * Vec3::NEG_Z)
                            .normalize_or(Vec3::NEG_Z);
                        let breech_off = turret_rot * Vec3::new(0.0, barrel_y_m, -0.65);
                        let along = barrel_len_m * 0.72;
                        heat_plume_jobs.push(WorldHeatPlume {
                            pos_world: [
                                pos[0] + f64::from(breech_off.x + barrel_dir.x * along),
                                pos[1] + f64::from(breech_off.y + barrel_dir.y * along),
                                pos[2] + f64::from(breech_off.z + barrel_dir.z * along),
                            ],
                            radius_m: 0.75 + eff_barrel_heat * 0.45,
                            height_m: 1.55 + eff_barrel_heat * 0.85,
                            strength: (0.24 + ((eff_barrel_heat - 0.15) / 0.85) * 0.66)
                                .clamp(0.24, 0.90),
                            rise_speed: 2.2 + eff_barrel_heat * 1.2,
                            age_s: 0.0,
                            lifetime_s: 0.30,
                        });
                    }
                }
            }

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
                if on_fire || turret_off {
                    heat_plume_jobs.push(WorldHeatPlume {
                        pos_world: w_pos,
                        radius_m: 1.65,
                        height_m: 4.5,
                        strength: 1.1,
                        rise_speed: 3.8,
                        age_s: 0.0,
                        lifetime_s: 0.35,
                    });
                } else if knocked_out {
                    heat_plume_jobs.push(WorldHeatPlume {
                        pos_world: w_pos,
                        radius_m: 1.35,
                        height_m: 3.2,
                        strength: 0.72,
                        rise_speed: 2.6,
                        age_s: 0.0,
                        lifetime_s: 0.35,
                    });
                }
                if (v.flags & FLAG_BLOWOUT_VENTING) != 0 {
                    let bust = turret_bustle_blowout_world_offset(q, v.smooth_turret_yaw_rad());
                    heat_plume_jobs.push(WorldHeatPlume {
                        pos_world: [
                            pos[0] + f64::from(bust.x),
                            pos[1] + f64::from(bust.y),
                            pos[2] + f64::from(bust.z),
                        ],
                        radius_m: 1.55,
                        height_m: 4.5,
                        strength: 1.1,
                        rise_speed: 4.2,
                        age_s: 0.0,
                        lifetime_s: 0.35,
                    });
                }
                tr.fire_accum_s += dt;
                if tr.fire_accum_s >= 0.10 {
                    tr.fire_accum_s %= 0.10;
                    if on_fire || knocked_out {
                        deck_smoke_jobs.push((w_pos, on_fire || turret_off, turret_off));
                        if on_fire {
                            light_jobs.push(w_pos);
                        }
                    }
                    if (v.flags & FLAG_BLOWOUT_VENTING) != 0 {
                        let bust =
                            turret_bustle_blowout_world_offset(q, v.smooth_turret_yaw_rad());
                        let bust_pos = [
                            pos[0] + f64::from(bust.x),
                            pos[1] + f64::from(bust.y),
                            pos[2] + f64::from(bust.z),
                        ];
                        deck_smoke_jobs.push((bust_pos, true, true));
                        light_jobs.push(bust_pos);
                    }
                }
            }
        }

        if let Some(atm) = atm.as_deref_mut() {
            for plume in heat_plume_jobs {
                atm.push_heat_plume(plume);
            }
        }
        for (fpe_pos, fq) in fpe_jobs {
            pool.spawn_fpe_discharge(fpe_pos, fq);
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
    dim: bevy::render::Extract<Query<&CurrentDimension>>,
    mut extracted: ResMut<ExtractedVfx>,
    uploads: Option<ResMut<Uploads>>,
    mut sprite_cache: ResMut<BlockSpriteCache>,
) {
    extracted.particles.clear();
    extracted.particle_lights.clear();
    extracted.block_chips.clear();
    extracted.block_chip_lights.clear();
    let pool_epoch = main
        .get_resource::<Sector0VfxPool>()
        .map_or(0, |p| p.reset_epoch);
    let dim_key = dim.iter().next().map(|d| d.key.as_str());
    sprite_cache.clear_if_reset(pool_epoch, dim_key);
    if main.get_resource::<ColumnStore>().is_none() {
        sprite_cache.by_state.clear();
        sprite_cache.seen_placements.clear();
        sprite_cache.next_seen_placements.clear();
    }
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
    // Inspect only newly queued terrain placements once (O(new uploads)) to populate
    // BlockStateId -> (sprite_id, tint_idx) without perturbing mcrs's FIFO upload queue.
    if let (Some(queue), Some(columns)) = (uploads.as_deref(), main.get_resource::<ColumnStore>()) {
        sprite_cache.observe_uploads(queue, columns);
    }
    // Live 3D vehicle projectile tracers, client small-arms tracers, and caliber shell casings.
    if let Some(ws) = main.get_resource::<Sector0ClientWorldState>() {
        gunfire::emit_vehicle_tracers(ws, &mut extracted.particles);
    }
    if let Some(phys) = main.get_resource::<SecondaryPhysicsState>() {
        let anchors = main
            .get_resource::<Sector0VfxPool>()
            .zip(main.get_resource::<Time>())
            .map(|(pool, time)| (&pool.tracer_anchors, time.elapsed_secs_f64()));
        gunfire::emit_bullet_tracers(phys, &mut extracted.particles, anchors);
        gunfire::emit_shell_casings(phys, &mut extracted.particles);
    }
    // Ambient weather only borrows unused capacity after gameplay particles.
    rain::emit(&main, &mut extracted);
    // Sample packed local voxel (block << 4 | sky) lighting for non-emissive particles using a
    // cached 3x3 chunk Neighbourhood so impact dust, smoke, rain, and snow avoid 2.6M HashMap lookups/sec.
    let columns = main.get_resource::<ColumnStore>();
    let cam_origin = main.get_resource::<CameraOrigin>();
    let mut light_sampler = columns.map(|c| CachedLightSampler::new(c, cam_origin));
    let ex = &mut *extracted;
    ex.particle_lights.reserve(ex.particles.len());
    for p in &ex.particles {
        let light = match p.kind {
            ParticleKind::Smoke
            | ParticleKind::VoxelClod
            | ParticleKind::GlassShard
            | ParticleKind::Rain
            | ParticleKind::Splash
            | ParticleKind::Ripple
            | ParticleKind::Snow => light_sampler
                .as_mut()
                .map_or(0x0F, |sampler| sampler.sample(p.pos_world)),
            _ => 0xFF,
        };
        ex.particle_lights.push(light);
    }
    ex.block_chip_lights.reserve(ex.block_chips.len());
    for c in &ex.block_chips {
        let light = light_sampler
            .as_mut()
            .map_or(0x0F, |sampler| sampler.sample(c.pos_world));
        ex.block_chip_lights.push(light);
    }
    if let Some(probe) = main.get_resource::<crate::qa_bridge::weather::WeatherProbe>() {
        probe.publish(&extracted.particles, extracted.particles.capacity());
    }
}

fn create_vfx_pipeline(device: &wgpu::Device, queue: &wgpu::Queue) -> VfxGpuPipeline {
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
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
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

    // Preserve Sector0HdrTarget.a (smoke transmittance) on every non-smoke VFX pipeline.
    let alpha_preserve_blend = Some(wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: PRESERVE_DST_ALPHA,
    });
    let opaque_pipeline = make_pipe("sector0_vfx_opaque_pipeline", alpha_preserve_blend);
    let weather_pipeline = make_pipe("sector0_vfx_weather_pipeline", alpha_preserve_blend);
    let glass_shard_pipeline = make_pipe("sector0_vfx_glass_shard_pipeline", alpha_preserve_blend);
    // Unified depth-sorted premultiplied-alpha pass for `Smoke` (`vec4(col*a, a)`) and `Fireball`
    // (`vec4(col*a, 0.0)`): back-to-front sorting lets smoke cleanly occlude fire behind it while
    // fire in front glows additively, and ONLY smoke updates destination alpha transmittance!
    let smoke_pipeline = make_pipe(
        "sector0_vfx_smoke_pipeline",
        Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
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
            alpha: PRESERVE_DST_ALPHA,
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

    // 1x1 Rgba16Float fallback occlusion texture ([1e4, 1.0, 1e4, 1e4] = clear/no active smoke).
    let fallback_occl_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_vfx_fallback_smoke_occl"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let clear_occl: [u16; 4] = [
        rain::f32_to_f16_bits(1.0e4),
        rain::f32_to_f16_bits(1.0),
        rain::f32_to_f16_bits(1.0e4),
        rain::f32_to_f16_bits(1.0e4),
    ];
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &fallback_occl_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&clear_occl),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(8),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let fallback_occl_view =
        fallback_occl_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let fallback_occl_samp = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_vfx_fallback_smoke_occl_samp"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        ..Default::default()
    });

    VfxGpuPipeline {
        opaque_pipeline,
        weather_pipeline,
        glass_shard_pipeline,
        smoke_pipeline,
        additive_pipeline,
        bgl,
        uniform_buf,
        instances_buf,
        _fallback_occl_tex: fallback_occl_tex,
        fallback_occl_view,
        fallback_occl_samp,
        scratch: VfxScratch::default(),
    }
}

fn create_block_chip_pipeline(
    device: &wgpu::Device,
    cache: &PipelineCache,
    terrain: &Terrain,
) -> BlockChipGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_vfx_block_chip_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/vfx_block_chip.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_vfx_block_chip_bgl"),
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
    let tiles_bgl = cache.get_bind_group_layout(terrain.draw_layout());
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_vfx_block_chip_layout"),
        bind_group_layouts: &[Some(&bgl), Some(&tiles_bgl)],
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
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: PRESERVE_DST_ALPHA,
                }),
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
        bgl,
        instances_buf,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_vfx_pass(
    mut commands: Commands,
    extracted: Res<ExtractedVfx>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    targets: VfxPassTargets,
    extracted_laser: Option<Res<super::viewmodel_pass::ExtractedLaserBeam>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<ResMut<VfxGpuPipeline>>,
    terrain: Option<Res<Terrain>>,
    pipeline_cache: Res<PipelineCache>,
    sprite_cache: Res<BlockSpriteCache>,
    chip_pipe_opt: Option<Res<BlockChipGpuPipeline>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let VfxPassTargets {
        depth_copy,
        hdr_target,
        smoke_occl,
    } = targets;
    let wgpu_dev = device.wgpu_device();
    let wgpu_queue: &wgpu::Queue = &queue;
    if pipe_opt.is_none() {
        commands.insert_resource(create_vfx_pipeline(wgpu_dev, wgpu_queue));
        return;
    }
    let Some(mut pipe) = pipe_opt else {
        return;
    };
    let pipe = &mut *pipe;
    if chip_pipe_opt.is_none()
        && let Some(t) = terrain.as_deref()
    {
        commands.insert_resource(create_block_chip_pipeline(wgpu_dev, &pipeline_cache, t));
    }
    let live_laser = super::viewmodel_pass::latest_live_laser_beam()
        .or_else(|| extracted_laser.as_deref().and_then(|r| r.0.clone()));
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline
        || !plan.enable_vfx
        || (extracted.particles.is_empty()
            && extracted.block_chips.is_empty()
            && live_laser.is_none())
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
    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let frustum = ParticleFrustum::from_clip_from_rel(clip_from_rel);
    pipe.scratch.clear();

    let daylight = sky.as_deref().map_or(1., |sky| {
        super::atmosphere::field_daylight(sky.uniform.angles[0], sky.uniform.sky_light[3])
    });
    let flir_active = matches!(
        extracted.config.optics,
        OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot
    );
    let particle_limit = MAX_PARTICLES.saturating_sub(if live_laser.is_some() { 2 } else { 0 });
    let mut emitted = 0usize;
    for (idx, p) in extracted.particles.iter().enumerate() {
        if emitted >= particle_limit {
            break;
        }
        let rel = Vec3::new(
            (p.pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
            (p.pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
            (p.pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
        );
        if !frustum.intersects_sphere(rel, particle_cull_radius(p)) {
            continue;
        }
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
            ParticleKind::GlassShard => {
                // Keep shards crisp while bouncing & glimmering on floor, then fade smoothly over final 25%.
                let fo = ((age_01 - 0.75) / 0.25).clamp(0.0, 1.0);
                1.0 - fo * fo * (3.0 - 2.0 * fo)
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
            ParticleKind::GlassShard => {
                let spd = Vec3::from_array(p.vel).length();
                let seed_val = if p.soft_fade.is_finite() {
                    p.soft_fade
                } else {
                    0.0
                };
                let spin = if spd > 0.25 {
                    16.0 + seed_val.fract().abs() * 14.0
                } else {
                    4.0 + seed_val.fract().abs() * 3.0
                };
                // w = 0.0 keeps GlassShard as a billboard quad while carrying stable seed & spin.
                [seed_val, spin, 0.0, 0.0]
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
            ParticleKind::GlassShard => voxel_rgb(0.28, 0.30),
            ParticleKind::Smoke => smoke_lighting_tint(p.color_hdr, voxel_rgb(0.14, 1.0)),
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
                if p.kind == ParticleKind::GlassShard {
                    0.0
                } else {
                    p.soft_fade
                },
            ],
            axis_len,
        };
        match p.kind {
            ParticleKind::VoxelClod => pipe.scratch.opaque_parts.push(inst),
            ParticleKind::GlassShard => {
                pipe.scratch
                    .glass_parts
                    .push((rel.distance_squared(cam_off), inst));
            }
            ParticleKind::Smoke | ParticleKind::Fireball => {
                pipe.scratch
                    .smoke_parts
                    .push((rel.distance_squared(cam_off), inst));
            }
            ParticleKind::Rain
            | ParticleKind::Ripple
            | ParticleKind::Splash
            | ParticleKind::Snow => pipe.scratch.weather_parts.push(inst),
            ParticleKind::ShockRing
            | ParticleKind::Spark
            | ParticleKind::Tracer
            | ParticleKind::FlameJet
            | ParticleKind::Lightning
            | ParticleKind::Laser
            | ParticleKind::LaserDot => pipe.scratch.additive_parts.push(inst),
        }
        emitted += 1;
    }
    // Emit live 1-frame ephemeral tactical laser beam (+ surface hit dot) directly into the GPU
    // additive list with 0-frame lag (bypassing `step_vfx_pool` completely).
    if let Some(ref beam) = live_laser {
        let haze_01 = extracted.combat_haze.max(extracted.blizzard_haze);
        append_live_laser_gpu_instances(
            beam,
            [cam_sec.x, cam_sec.y, cam_sec.z],
            extracted.rain_level,
            haze_01,
            &mut pipe.scratch.additive_parts,
        );
    }
    // Sort frustum-culled translucent smoke & glass shards back-to-front in-place (zero heap alloc).
    if pipe.scratch.glass_parts.len() > 1 {
        pipe.scratch
            .glass_parts
            .sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    }
    if pipe.scratch.smoke_parts.len() > 1 {
        pipe.scratch
            .smoke_parts
            .sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    }

    let opaque_count = pipe.scratch.opaque_parts.len() as u32;
    let weather_count = pipe.scratch.weather_parts.len() as u32;
    let glass_count = pipe.scratch.glass_parts.len() as u32;
    let smoke_count = pipe.scratch.smoke_parts.len() as u32;
    let additive_count = pipe.scratch.additive_parts.len() as u32;
    let total = opaque_count + weather_count + glass_count + smoke_count + additive_count;

    if chip_pipe_opt.is_some() && terrain.is_some() && !extracted.block_chips.is_empty() {
        let origin_x = (cam_sec.x * 16) as u32;
        let origin_z = (cam_sec.z * 16) as u32;
        for (idx, c) in extracted.block_chips.iter().enumerate() {
            if pipe.scratch.chip_gpu.len() >= MAX_BLOCK_CHIPS {
                break;
            }
            let rel = Vec3::new(
                (c.pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
                (c.pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
                (c.pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
            );
            if !frustum.intersects_sphere(rel, c.size.max(0.04) * 1.5) {
                continue;
            }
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
            pipe.scratch.chip_gpu.push(BlockChipInstanceGpu {
                pos_size: [rel.x, rel.y, rel.z, c.size],
                light_alpha: color_light,
                atlas_origin: [sprite_id, tint_idx, origin_x, origin_z],
                crop_world_xz: [c.uv_crop[0], c.uv_crop[1], rel.x, rel.z],
            });
        }
    }
    let chip_count = pipe.scratch.chip_gpu.len() as u32;
    if total == 0 && chip_count == 0 {
        return;
    }

    if total > 0 {
        let scratch = &mut pipe.scratch;
        scratch.flat.extend_from_slice(&scratch.opaque_parts);
        scratch.flat.extend_from_slice(&scratch.weather_parts);
        scratch
            .flat
            .extend(scratch.glass_parts.iter().map(|&(_, g)| g));
        scratch
            .flat
            .extend(scratch.smoke_parts.iter().map(|&(_, g)| g));
        scratch.flat.extend_from_slice(&scratch.additive_parts);
        queue.write_buffer(&pipe.instances_buf, 0, bytemuck::cast_slice(&scratch.flat));
    }
    if let (Some(cp), true) = (chip_pipe_opt.as_deref(), chip_count > 0) {
        queue.write_buffer(
            &cp.instances_buf,
            0,
            bytemuck::cast_slice(&pipe.scratch.chip_gpu),
        );
    }

    let rel_from_clip = clip_from_rel.inverse();
    // Extract camera right/up vectors from inverse view-projection at screen center.
    let c0 = rel_from_clip.project_point3(Vec3::new(0.0, 0.0, 0.5));
    let cr = rel_from_clip.project_point3(Vec3::new(0.1, 0.0, 0.5));
    let cu = rel_from_clip.project_point3(Vec3::new(0.0, 0.1, 0.5));
    let cam_right = (cr - c0).normalize_or_zero();
    let cam_up = (cu - c0).normalize_or_zero();

    let fog_rgb = vfx_fog_rgb(
        sky.as_deref()
            .map(|s| [s.uniform.fog[0], s.uniform.fog[1], s.uniform.fog[2]]),
        daylight,
        extracted.combat_haze,
        extracted.blizzard_haze,
    );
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

    let sun_dir = sky
        .as_deref()
        .map_or(Vec3::new(0.45, 0.82, 0.35).normalize(), |s| {
            let angle = s.uniform.angles[0];
            if angle.is_finite() {
                Vec3::new(angle.sin(), angle.cos().max(0.18), 0.32).normalize_or(Vec3::Y)
            } else {
                Vec3::new(0.45, 0.82, 0.35).normalize()
            }
        });

    let u = VfxUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        cam_right: [cam_right.x, cam_right.y, cam_right.z, 0.0],
        cam_up: [cam_up.x, cam_up.y, cam_up.z, 0.0],
        cam_pos_time: [cam_off.x, cam_off.y, cam_off.z, extracted.time_sec],
        viewport: [hdr_target.size.x as f32, hdr_target.size.y as f32, 0.0, 0.0],
        fog_color_density: [fog_rgb[0], fog_rgb[1], fog_rgb[2], fog_density],
        sun_dir: [sun_dir.x, sun_dir.y, sun_dir.z, daylight],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let (smoke_occl_view, smoke_occl_samp) = smoke_occl
        .as_deref()
        .filter(|s| s.has_active_smoke)
        .map_or(
            (&pipe.fallback_occl_view, &pipe.fallback_occl_samp),
            |s| (&s.view, &s.sampler),
        );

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
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(smoke_occl_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(smoke_occl_samp),
            },
        ],
    });

    let chip_bg = if let (Some(cp), true) = (chip_pipe_opt.as_deref(), chip_count > 0) {
        Some(wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_vfx_block_chip_bg"),
            layout: &cp.bgl,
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
        let weather_start = opaque_count;
        let weather_end = weather_start + weather_count;
        if weather_count > 0 {
            pass.set_pipeline(&pipe.weather_pipeline);
            pass.draw(0..6, weather_start..weather_end);
        }
        let glass_start = weather_end;
        let glass_end = glass_start + glass_count;
        if glass_count > 0 {
            pass.set_pipeline(&pipe.glass_shard_pipeline);
            pass.draw(0..6, glass_start..glass_end);
        }
        let smoke_start = glass_end;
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
        let vfx_src = include_str!("../shaders/vfx_particle.wgsl");
        for (name, src) in [
            ("vfx_particle.wgsl", vfx_src),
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
        // Preserve Wave 2.2 animated FlameJet (kind == 6u), crisp pixelated smoke without Bayer
        // checkerboard dither, screen-space smoke radius clamp, and strict fire-behind-smoke occlusion.
        assert!(vfx_src.contains("kind == 6u") && vfx_src.contains("mach_diamond"));
        assert!(!vfx_src.contains("bayer4"), "Bayer checkerboard dither must be removed from smoke");
        assert!(vfx_src.contains("smoke_r"), "Smoke vertex path must clamp screen-space radius");
        assert!(
            vfx_src.contains("fb_start = occ.r + 0.25") && !vfx_src.contains("max(occ.g, 0.12)"),
            "Fireball must strictly occlude behind opaque volumetric smoke without a 0.12 bleed floor"
        );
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

    #[test]
    fn vfx_uniforms_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<VfxUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<VfxUniforms>(), 224);
    }

    #[test]
    fn spawn_glass_shards_produces_65_22_13_distribution_and_bounces_with_ricochet() {
        let mut pool = Sector0VfxPool::default();
        let dir = Vec3::new(0.0, 0.0, -1.0);
        pool.spawn_glass_shards(
            [0.0, 66.0, 0.0],
            dir.to_array(),
            720.0,
            1.0,
            [0.45, 0.85, 0.95],
            40,
            1337,
        );
        assert_eq!(pool.particles.len(), 40);

        let mut forward = 0usize;
        let mut frame = 0usize;
        let mut back = 0usize;
        let mut forward_size_sum = 0.0_f32;
        let mut frame_size_sum = 0.0_f32;
        let cos_min = 40.2_f32.to_radians().cos();
        let cos_max = 21.8_f32.to_radians().cos();

        for p in &pool.particles {
            assert_eq!(p.kind, ParticleKind::GlassShard);
            assert!((p.gravity - 13.5).abs() < 1e-4);
            assert!((p.drag - 0.45).abs() < 1e-4);
            assert!((1.8..=3.201).contains(&p.lifetime), "lifetime={}", p.lifetime);
            assert!(
                p.color_hdr[2] > p.color_hdr[1] && p.color_hdr[1] > p.color_hdr[0],
                "tint ordering should preserve stained glass rgb: {:?}",
                p.color_hdr
            );
            let v = Vec3::from_array(p.vel);
            let spd = v.length();
            let dot = v.normalize_or_zero().dot(dir);
            if dot < 0.0 {
                back += 1;
                assert!((1.19..=2.61).contains(&spd), "back-spall speed={spd}");
            } else if spd >= 4.95 {
                forward += 1;
                forward_size_sum += p.size;
                assert!((4.99..=12.01).contains(&spd), "forward speed={spd}");
                assert!(
                    (cos_min..=cos_max).contains(&dot),
                    "forward cone dot={dot} outside 22..40 deg"
                );
            } else {
                frame += 1;
                frame_size_sum += p.size;
                assert!((2.19..=4.81).contains(&spd), "frame chunk speed={spd}");
            }
        }
        assert_eq!(forward, 26, "expected 65% (26/40) forward shards");
        assert_eq!(frame, 9, "expected 22.5% (9/40) frame chunks");
        assert_eq!(back, 5, "expected 12.5% (5/40) back-spall shards");
        assert!(
            frame_size_sum / frame as f32 > forward_size_sum / forward as f32,
            "frame chunks must be larger on average than forward shards"
        );

        // Count clamping to 1..=64.
        pool.particles.clear();
        pool.spawn_glass_shards([0.0, 66.0, 0.0], dir.to_array(), 500.0, 1.0, [0.9; 3], 0, 1);
        assert_eq!(pool.particles.len(), 1);
        pool.particles.clear();
        pool.spawn_glass_shards([0.0, 66.0, 0.0], dir.to_array(), 500.0, 1.0, [0.9; 3], 200, 2);
        assert_eq!(pool.particles.len(), 64);

        // Physics: X wall ricochet + multi-floor bounce + resting glimmer.
        pool.particles.clear();
        pool.push(Particle {
            pos_world: [0.95, 65.1, 0.5],
            vel: [5.0, -6.5, 0.0],
            size: 0.04,
            grow_rate: 0.0,
            color_hdr: [0.8, 0.9, 1.0],
            alpha: 0.7,
            kind: ParticleKind::GlassShard,
            rot_rad: 0.4,
            gravity: 13.5,
            drag: 0.45,
            age: 0.0,
            lifetime: 2.8,
            soft_fade: 3.14,
        });
        let solid = |b: IVec3| b.y < 64 || b.x >= 1;
        let mut saw_x_ricochet = false;
        let mut floor_bounces = 0usize;
        let mut prev_vy = -6.5_f32;
        for _ in 0..80 {
            pool.step(0.02, solid);
            let p = &pool.particles[0];
            if p.vel[0] < -0.5 {
                saw_x_ricochet = true;
            }
            if prev_vy < -0.1 && p.vel[1] > 0.3 {
                floor_bounces += 1;
            }
            prev_vy = p.vel[1];
        }
        assert!(saw_x_ricochet, "glass shard should ricochet off solid X wall");
        assert!(
            floor_bounces >= 2,
            "glass shard should bounce at least twice on floor, got {floor_bounces}"
        );
        assert!(
            pool.particles[0].vel == [0.0, 0.0, 0.0] && pool.particles[0].pos_world[1] >= 64.0,
            "glass shard should settle on floor after bounces: {:?}",
            pool.particles[0]
        );
    }

    #[test]
    fn vehicle_blood_soak_stamps_bloody_track_marks_fading_crimson_to_brown() {
        let mut tr = VehicleVfxTrack::default();
        // Left-only soak (lat < -0.7 m).
        tr.soak_blood(-1.2, 11.0);
        assert!((tr.left_blood_m - 11.0).abs() < 1e-4);
        assert_eq!(tr.right_blood_m, 0.0);

        // Centerline soak (|lat| < 0.7 m) charges BOTH tracks.
        let mut dual = VehicleVfxTrack::default();
        dual.soak_blood(0.25, 10.5);
        assert!((dual.left_blood_m - 10.5).abs() < 1e-4);
        assert!((dual.right_blood_m - 10.5).abs() < 1e-4);

        // Drive soaked left track 12.6 m in 0.21 m increments on dry ground.
        let mut decals = Sector0DecalStore::default();
        let yaw = 0.35_f32;
        // Step 0 anchors last_left_stamp at z = 0.0 without stamping.
        tr.step_bloody_track_marks(
            [-1.3, 64.0, 0.0],
            [1.3, 64.0, 0.0],
            yaw,
            (Some(IVec3::new(-2, 63, 0)), false),
            (Some(IVec3::new(1, 63, 0)), false),
            &mut decals,
        );
        assert!(decals.decals.is_empty());

        // Step 1 moves only 0.22 m (< 0.42 m threshold) -> still 0 stamps.
        tr.step_bloody_track_marks(
            [-1.3, 64.0, -0.22],
            [1.3, 64.0, -0.22],
            yaw,
            (Some(IVec3::new(-2, 63, -1)), false),
            (Some(IVec3::new(1, 63, -1)), false),
            &mut decals,
        );
        assert!(decals.decals.is_empty());

        for step in 2..=65 {
            let z = -(step as f64) * 0.22;
            let bz = z.floor() as i32;
            tr.step_bloody_track_marks(
                [-1.3, 64.0, z],
                [1.3, 64.0, z],
                yaw,
                (Some(IVec3::new(-2, 63, bz)), false),
                (Some(IVec3::new(1, 63, bz)), false),
                &mut decals,
            );
        }

        assert!(
            (22..=28).contains(&decals.decals.len()),
            "expected ~26 stamps over 11 m at 0.42 m spacing, got {}",
            decals.decals.len()
        );
        assert_eq!(tr.left_blood_m, 0.0);

        for d in &decals.decals {
            assert_eq!(d.kind, DecalKind::BloodyTrackMark);
            assert!(d.support_block.is_some());
            assert_eq!(d.support_state, None);
            assert!((d.yaw_rad - yaw).abs() < 1e-4);
        }
        // Check spacing >= 0.42 m between consecutive stamps.
        for pair in decals.decals.windows(2) {
            let d = (pair[1].pos_world[0] - pair[0].pos_world[0])
                .hypot(pair[1].pos_world[2] - pair[0].pos_world[2]);
            assert!(d >= 0.419, "stamps must be spaced >= 0.42 m, got {d}");
        }
        // First stamp: wet crimson [0.24, 0.008, 0.011], alpha ~0.92.
        let first = &decals.decals[0];
        assert!(first.color[0] > 0.22 && first.color[1] < 0.010);
        assert!(first.alpha > 0.88);
        // Final stamp: dried dark brown approaching [0.10, 0.018, 0.018], low alpha.
        let last = &decals.decals[decals.decals.len() - 1];
        assert!(last.color[0] < 0.13 && last.color[1] > 0.016);
        assert!(last.alpha < 0.24 && last.alpha >= 0.14);

        // Verify real Abrams track contact geometry aligns left (-X) and right (+X) treads at
        // ground-probe height and soak radius spans the full ~8 m hull length + latency margin.
        const _: () = assert!(BLOODY_TRACK_SOAK_RADIUS_M >= 8.0);
        let (lp, rp) = vehicle_track_contact_points([100.0, -60.0, 20.0], glam::Quat::IDENTITY, None);
        assert!((lp[0] - 98.65).abs() < 0.05 && (rp[0] - 101.35).abs() < 0.05);
        assert!((lp[1] - (-59.95)).abs() < 0.05 && (rp[1] - (-59.95)).abs() < 0.05);
    }

    #[test]
    fn hot_barrel_wisp_emits_only_above_threshold_with_subtle_smoke_params() {
        let mut pool = Sector0VfxPool::default();
        let pose = Some((glam::DVec3::new(1.0, 65.5, -2.0), Vec3::NEG_Z));
        for _ in 0..5 {
            pool.step_local_hot_barrel_wisp(0.10, 0.40, pose, [0.5, 0.3]);
        }
        assert!(
            pool.particles.is_empty(),
            "heat <= 0.45 must not emit hot-barrel wisps"
        );

        for _ in 0..5 {
            pool.step_local_hot_barrel_wisp(0.10, 0.80, pose, [0.5, 0.3]);
        }
        assert!(
            !pool.particles.is_empty(),
            "heat > 0.45 must emit hot-barrel smoke wisps"
        );
        for p in &pool.particles {
            assert_eq!(p.kind, ParticleKind::Smoke);
            assert!((0.06..=0.111).contains(&p.size), "wisp size={}", p.size);
            assert!((0.18..=0.321).contains(&p.alpha), "wisp alpha={}", p.alpha);
            assert!(p.vel[1] > 0.25, "wisp must drift gently upward: {:?}", p.vel);
        }
    }

    #[test]
    fn uav_rato_boost_emits_tail_flame_smoke_and_light_and_stops_in_cruise() {
        use sector0_protocol::messages::{UavFlightPhase, UavSpawnMsg};

        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::UavSpawn(UavSpawnMsg {
            uav_id: 77,
            owner_launcher_id: 3,
            owner_entity_id: 1,
            team_id: 1,
            spec_id: "shahed_136".to_owned(),
            payload_id: "shahed_136_warhead".to_owned(),
            pos: [0.0, 68.0, 0.0],
            vel: [0.0, 12.0, -36.0],
            yaw_rad: 0.0,
            pitch_rad: 0.31,
            roll_rad: 0.0,
            flags: sector0_protocol::messages::UAV_FLAG_RATO_ATTACHED,
            terminal_mode: 0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, 64.0, -500.0],
        }));
        if let Some(u) = ws.uavs.get_mut(&77) {
            u.flight_phase = UavFlightPhase::RatoBoost;
        }
        let mut pool = Sector0VfxPool::default();
        let mut lights = Sector0DynamicLights::default();
        gunfire::step_uav_rato_trails(&mut pool, &ws, 0.02, Some(&mut lights));
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::FlameJet));
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Fireball));
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Smoke));
        assert_eq!(lights.transient_lights.len(), 1);

        // Switch to Cruise: no more RATO flame/smoke/light emitted.
        pool.particles.clear();
        lights.transient_lights.clear();
        if let Some(u) = ws.uavs.get_mut(&77) {
            u.flight_phase = UavFlightPhase::Cruise;
        }
        gunfire::step_uav_rato_trails(&mut pool, &ws, 0.02, Some(&mut lights));
        assert!(pool.particles.is_empty());
        assert!(lights.transient_lights.is_empty());
    }

    #[test]
    fn underlit_orange_blast_smoke_cools_toward_dark_charcoal_over_time() {
        let mut pool = Sector0VfxPool::default();
        pool.push(Particle {
            pos_world: [0.0, 66.0, 0.0],
            vel: [0.0, 2.0, 0.0],
            size: 1.4,
            grow_rate: 1.0,
            color_hdr: [1.55, 0.50, 0.14],
            alpha: 0.88,
            kind: ParticleKind::Smoke,
            rot_rad: 0.0,
            gravity: -0.3,
            drag: 1.0,
            age: 0.0,
            lifetime: 10.0,
            soft_fade: 0.5,
        });
        let initial_r = pool.particles[0].color_hdr[0];
        for _ in 0..20 {
            pool.step(0.05, |_| false);
        }
        assert!(
            pool.particles[0].color_hdr[0] < initial_r * 0.55,
            "under-lit orange smoke must cool toward dark lingering smoke, got {:?}",
            pool.particles[0].color_hdr
        );
    }

    #[test]
    fn normal_track_marks_filter_soft_terrain_step_half_meter_and_protect_bloody_tracks() {
        for soft in [
            "dirt",
            "grass_block",
            "mud",
            "sand",
            "red_sand",
            "snow_block",
            "gravel",
            "clay",
            "podzol",
            "mycelium",
            "soul_sand",
            "farmland",
        ] {
            assert!(
                is_soft_track_terrain_block(soft),
                "expected soft terrain: {soft}"
            );
        }
        for hard in [
            "stone",
            "gray_concrete",
            "cobblestone",
            "bricks",
            "mud_bricks",
            "sandstone",
            "iron_block",
            "oak_planks",
            "oak_log",
            "dark_oak_wood",
            "water",
            "air",
        ] {
            assert!(
                !is_soft_track_terrain_block(hard),
                "expected non-soft terrain skipped: {hard}"
            );
        }

        let mut tr = VehicleVfxTrack::default();
        let mut decals = Sector0DecalStore::default();
        // Active bloody track mark at (-1.3, 64.02, -0.55) to verify 0.45 m protection.
        decals.push(DecalEntry {
            pos_world: [-1.3, 64.02, -0.55],
            yaw_rad: 0.0,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.34, 0.22, 0.30],
            kind: DecalKind::BloodyTrackMark,
            color: [0.24, 0.008, 0.011],
            alpha: 0.90,
            seed: 1.0,
            support_block: Some(IVec3::new(-2, 63, -1)),
            support_state: None,
        });

        let soft_l = Some((IVec3::new(-2, 63, 0), 64.02, [0.065, 0.05, 0.034], 0.64));
        let soft_r = Some((IVec3::new(1, 63, 0), 64.02, [0.065, 0.05, 0.034], 0.64));
        // Anchor at 0.0 m -> no stamp.
        tr.step_normal_track_marks(
            [-1.3, 64.0, 0.0],
            [1.3, 64.0, 0.0],
            0.0,
            0.0,
            0.0,
            0.34,
            soft_l,
            soft_r,
            &mut decals,
        );
        assert_eq!(decals.decals.len(), 1);

        // Travel 0.30 m (< 0.50 m) -> still no stamp.
        tr.step_normal_track_marks(
            [-1.3, 64.0, -0.30],
            [1.3, 64.0, -0.30],
            0.30,
            0.30,
            0.0,
            0.34,
            soft_l,
            soft_r,
            &mut decals,
        );
        assert_eq!(decals.decals.len(), 1);

        // Travel to 0.52 m (>= 0.50 m): left is within 0.45 m of bloody track (skipped!), right stamps!
        tr.step_normal_track_marks(
            [-1.3, 64.0, -0.52],
            [1.3, 64.0, -0.52],
            0.52,
            0.52,
            0.0,
            0.34,
            soft_l,
            soft_r,
            &mut decals,
        );
        let normal_tracks: Vec<&DecalEntry> = decals
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::TrackMark)
            .collect();
        assert_eq!(normal_tracks.len(), 1);
        assert!((normal_tracks[0].pos_world[0] - 1.3).abs() < 1e-4);

        // Travel to 1.20 m (far from bloody track): both left and right stamp.
        tr.step_normal_track_marks(
            [-1.3, 64.0, -1.20],
            [1.3, 64.0, -1.20],
            1.20,
            1.20,
            0.0,
            0.34,
            soft_l,
            soft_r,
            &mut decals,
        );
        let normal_count = decals
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::TrackMark)
            .count();
        assert_eq!(normal_count, 3);
    }

    #[test]
    fn kinetic_bullet_hole_extents_scale_by_caliber_within_bounds() {
        let mg762 = kinetic_bullet_hole_half_extents(7.62, 0.5, 0.5, 0.5);
        let hmg127 = kinetic_bullet_hole_half_extents(12.7, 0.5, 0.5, 0.5);
        let ac30 = kinetic_bullet_hole_half_extents(30.0, 0.5, 0.5, 0.5);
        let ap120 = kinetic_bullet_hole_half_extents(120.0, 0.5, 0.5, 0.5);
        assert!(mg762[0] < hmg127[0] && hmg127[0] < ac30[0] && ac30[0] < ap120[0]);
        for cal in [5.56_f32, 7.62, 12.7, 25.0, 120.0, f32::NAN] {
            for u in [0.0_f32, 0.5, 1.0] {
                let h = kinetic_bullet_hole_half_extents(cal, u, u, 1.0 - u);
                assert!((0.075..=0.30).contains(&h[0]));
                assert!((0.075..=0.30).contains(&h[2]));
                assert!((0.075..=0.24).contains(&h[1]));
            }
        }
    }

    #[test]
    fn active_laser_beam_adaptive_alpha_diameter_and_range_falloff() {
        let day_beam = ActiveLaserBeam {
            origin: [0.0, 65.5, 0.0],
            end: [0.0, 65.5, -20.0],
            hit_surface: true,
            is_ir: false,
            ambient_light_01: 0.90,
            max_range_m: 75.0,
        };
        let day_vis = compute_laser_beam_visuals(&day_beam, 0.0, 0.0).expect("day laser valid");
        assert!(
            (0.04..=0.09).contains(&day_vis.beam_alpha),
            "bright sunlight beam alpha must stay subtle 0.04..0.09, got {}",
            day_vis.beam_alpha
        );
        assert!(
            day_vis.beam_radius_m * 2.0 < 0.01,
            "laser diameter must stay < 1 cm (no 0.04 m clamp!), got {}",
            day_vis.beam_radius_m * 2.0
        );
        assert!(
            day_vis.dot_alpha > 0.70,
            "daylight surface dot must stay crisp and readable, got {}",
            day_vis.dot_alpha
        );

        let dark_beam = ActiveLaserBeam {
            ambient_light_01: 0.15,
            ..day_beam.clone()
        };
        let dark_vis = compute_laser_beam_visuals(&dark_beam, 0.0, 0.0).expect("dark laser valid");
        assert!(
            (0.35..=0.55).contains(&dark_vis.beam_alpha),
            "darkness/indoors beam alpha must be 0.35..0.55, got {}",
            dark_vis.beam_alpha
        );
        assert!(dark_vis.beam_radius_m * 2.0 < 0.01);

        let ir_beam = ActiveLaserBeam {
            origin: [0.0, 65.5, 0.0],
            end: [0.0, 65.5, -90.0],
            hit_surface: true,
            is_ir: true,
            ambient_light_01: 0.05,
            max_range_m: 135.0,
        };
        let ir_vis = compute_laser_beam_visuals(&ir_beam, 0.0, 0.0).expect("IR laser valid");
        assert!(
            (ir_vis.beam_alpha - 0.75).abs() < 1e-4,
            "IR laser alpha must be ~0.75, got {}",
            ir_vis.beam_alpha
        );
        assert!(ir_vis.beam_radius_m * 2.0 < 0.01);
        assert!(ir_vis.dot_alpha > 0.15, "IR dot at 90 m must remain visible within 135 m range");

        // Smooth range falloff toward 75 m (visible) and 135 m (IR).
        assert!((laser_range_fade(0.0, 75.0) - 1.0).abs() < 1e-5);
        assert!((laser_range_fade(37.5, 75.0) - 1.0).abs() < 1e-5);
        assert!(laser_range_fade(56.25, 75.0) > 0.45 && laser_range_fade(56.25, 75.0) < 0.55);
        assert!(laser_range_fade(75.0, 75.0) <= 1e-5);
        assert!(laser_range_fade(100.0, 135.0) > 0.45);
        assert!(laser_range_fade(135.0, 135.0) <= 1e-5);

        // GPU emission emits beam + dot when hit_surface=true, and beam only when hit_surface=false.
        let mut gpu = Vec::new();
        append_live_laser_gpu_instances(&day_beam, [0, 4, 0], 0.0, 0.0, &mut gpu);
        assert_eq!(gpu.len(), 2);
        assert_eq!(gpu[0].meta[0], ParticleKind::Laser as u32 as f32);
        assert!(gpu[0].pos_size[3] < 0.005, "GPU laser radius must not be clamped to 0.04");
        assert_eq!(gpu[1].meta[0], ParticleKind::LaserDot as u32 as f32);

        let mut no_hit = day_beam;
        no_hit.hit_surface = false;
        gpu.clear();
        append_live_laser_gpu_instances(&no_hit, [0, 4, 0], 0.0, 0.0, &mut gpu);
        assert_eq!(gpu.len(), 1);

        // Pool stepping must never clamp ParticleKind::Laser up to 0.04 m either.
        let mut pool = Sector0VfxPool::default();
        pool.push(Particle {
            pos_world: [0.0, 65.5, -5.0],
            vel: [0.0, 0.0, 0.0],
            size: 0.0014,
            grow_rate: 0.0,
            color_hdr: [3.6, 0.14, 0.12],
            alpha: 0.4,
            kind: ParticleKind::Laser,
            rot_rad: 0.0,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 0.1,
            soft_fade: 0.0,
        });
        pool.step(0.016, |_| false);
        assert!(
            pool.particles[0].size < 0.005,
            "step_with_wind must never bloat Laser size to 0.04 m, got {}",
            pool.particles[0].size
        );
    }

    #[test]
    fn turret_bustle_blowout_rotates_with_live_turret_yaw() {
        let hull = glam::Quat::IDENTITY;
        let off_0 = turret_bustle_blowout_world_offset(hull, 0.0);
        assert!((off_0.x - 0.0).abs() < 1e-4);
        assert!((off_0.y - 2.55).abs() < 1e-4);
        assert!((off_0.z - 1.15).abs() < 1e-4);

        let off_90 = turret_bustle_blowout_world_offset(hull, std::f32::consts::FRAC_PI_2);
        assert!((off_90.x - 1.15).abs() < 1e-4, "90 deg turret yaw bustle={off_90:?}");
        assert!((off_90.y - 2.55).abs() < 1e-4);
        assert!(off_90.z.abs() < 1e-4);

        let off_180 = turret_bustle_blowout_world_offset(hull, std::f32::consts::PI);
        assert!(off_180.x.abs() < 1e-4, "180 deg turret yaw bustle={off_180:?}");
        assert!((off_180.y - 2.55).abs() < 1e-4);
        assert!((off_180.z - (-1.15)).abs() < 1e-4);
    }

    #[test]
    fn uav_fire_fuel_leak_and_fpe_discharge_emit_expected_particles() {
        use sector0_protocol::messages::UavSpawnMsg;

        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::UavSpawn(UavSpawnMsg {
            uav_id: 91,
            owner_launcher_id: 1,
            owner_entity_id: 1,
            team_id: 1,
            spec_id: "rq20_puma".to_owned(),
            payload_id: String::new(),
            pos: [0.0, 90.0, 0.0],
            vel: [0.0, 0.0, -25.0],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            flags: UAV_FLAG_ON_FIRE | UAV_FLAG_FUEL_LEAK,
            terminal_mode: 0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, 64.0, -300.0],
        }));

        let mut pool = Sector0VfxPool::default();
        let mut lights = Sector0DynamicLights::default();
        step_uav_damage_trails(&mut pool, &ws, 0.05, Some(&mut lights));
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Fireball));
        assert!(pool.particles.iter().any(|p| p.kind == ParticleKind::Spark));
        // Both dark fire smoke and pale fuel-leak mist should be present.
        assert!(
            pool.particles
                .iter()
                .any(|p| p.kind == ParticleKind::Smoke && p.color_hdr[0] < 0.15)
        );
        assert!(
            pool.particles
                .iter()
                .any(|p| p.kind == ParticleKind::Smoke && p.color_hdr[2] > 0.75)
        );
        assert_eq!(lights.transient_lights.len(), 1);

        // FPE CO2/halon discharge burst emits crisp white pressurized smoke clouds.
        pool.particles.clear();
        pool.spawn_fpe_discharge([10.0, 65.5, 10.0], glam::Quat::IDENTITY);
        assert!(pool.particles.len() >= 18);
        assert!(
            pool.particles
                .iter()
                .all(|p| p.kind == ParticleKind::Smoke && p.color_hdr[0] > 0.85 && p.color_hdr[2] > 0.95)
        );
    }

    #[test]
    fn block_sprite_cache_clears_on_connection_end_and_dimension_change() {
        let mut cache = BlockSpriteCache::default();
        cache.by_state.insert(42, (7, 1, 3));
        cache.clear_if_reset(0, Some("minecraft:overworld"));
        assert_eq!(cache.by_state.len(), 1);

        // Same epoch & dimension retains cache.
        cache.clear_if_reset(0, Some("minecraft:overworld"));
        assert_eq!(cache.by_state.len(), 1);

        // Dimension switch clears stale sprites.
        cache.clear_if_reset(0, Some("minecraft:the_nether"));
        assert!(cache.by_state.is_empty());

        // ConnectionEnded epoch bump clears stale sprites.
        cache.by_state.insert(99, (12, 0, 2));
        cache.clear_if_reset(1, Some("minecraft:the_nether"));
        assert!(cache.by_state.is_empty());
    }

    #[test]
    fn smoke_radius_enforces_hard_caps_for_trails_and_explosion_accents() {
        let mut pool = Sector0VfxPool::default();
        let make_smoke = |size: f32, grow_rate: f32| Particle {
            pos_world: [0.0, 66.0, 0.0],
            vel: [0.0, 1.0, 0.0],
            size,
            grow_rate,
            color_hdr: [0.45, 0.45, 0.45],
            alpha: 0.7,
            kind: ParticleKind::Smoke,
            rot_rad: 0.0,
            gravity: 0.0,
            drag: 1.0,
            age: 0.0,
            lifetime: 12.0,
            soft_fade: 0.5,
        };
        pool.push(make_smoke(0.35, 0.65)); // rocket trail
        pool.push(make_smoke(1.10, 2.20)); // explosion accent
        pool.push(make_smoke(9.50, 1.50)); // oversized smoke clamped immediately on push
        assert!(pool.particles[2].size <= SMOKE_MAX_RADIUS_EXPLOSION_M + 1e-5);

        for _ in 0..100 {
            pool.step(0.1, |_| false);
        }
        assert_eq!(pool.particles.len(), 3);
        assert!(
            pool.particles[0].size <= SMOKE_MAX_RADIUS_TRAIL_M + 1e-5
                && pool.particles[0].size > 1.8,
            "rocket trail smoke must cap at <= 2.2 m, got {}",
            pool.particles[0].size
        );
        assert!(
            pool.particles[1].size <= SMOKE_MAX_RADIUS_EXPLOSION_M + 1e-5
                && pool.particles[1].size > 3.5,
            "explosion accent smoke must cap at <= 4.5 m, got {}",
            pool.particles[1].size
        );
        assert!(
            pool.particles[2].size <= SMOKE_MAX_RADIUS_EXPLOSION_M + 1e-5,
            "oversized smoke must remain <= 4.5 m, got {}",
            pool.particles[2].size
        );
    }

    #[test]
    fn particle_eviction_prefers_old_smoke_over_fresh_fireball_and_spark() {
        let mut pool = Sector0VfxPool::default();
        let make = |kind: ParticleKind, age: f32, lifetime: f32| Particle {
            pos_world: [0.0, 65.0, 0.0],
            vel: [0.0, 1.0, 0.0],
            size: 0.4,
            grow_rate: 0.2,
            color_hdr: [1.0, 0.8, 0.4],
            alpha: 0.9,
            kind,
            rot_rad: 0.0,
            gravity: 0.0,
            drag: 1.0,
            age,
            lifetime,
            soft_fade: 0.4,
        };
        for _ in 0..16 {
            pool.push(make(ParticleKind::Fireball, 0.0, 1.0));
        }
        for _ in 0..16 {
            pool.push(make(ParticleKind::Spark, 0.0, 1.0));
        }
        for _ in 0..10 {
            pool.push(make(ParticleKind::Smoke, 4.5, 5.0));
        }
        for _ in 0..(MAX_PARTICLES - 42) {
            pool.push(make(ParticleKind::Smoke, 0.5, 5.0));
        }
        assert_eq!(pool.particles.len(), MAX_PARTICLES);

        // Push 10 fresh Fireballs + 10 fresh Sparks: must evict old Smoke, never Fireball/Spark.
        for _ in 0..10 {
            pool.push(make(ParticleKind::Fireball, 0.0, 1.0));
            pool.push(make(ParticleKind::Spark, 0.0, 1.0));
        }
        assert_eq!(pool.particles.len(), MAX_PARTICLES);
        assert_eq!(
            pool.particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Fireball)
                .count(),
            26
        );
        assert_eq!(
            pool.particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Spark)
                .count(),
            26
        );
        assert_eq!(
            pool.particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Smoke && p.age >= 4.0)
                .count(),
            0,
            "all 10 oldest Smoke particles should have been evicted first"
        );

        // When pool is 100% Fireballs, an incoming Smoke must NOT evict any Fireball.
        pool.particles.clear();
        for _ in 0..MAX_PARTICLES {
            pool.push(make(ParticleKind::Fireball, 0.0, 1.0));
        }
        pool.push(make(ParticleKind::Smoke, 0.0, 5.0));
        assert_eq!(
            pool.particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Fireball)
                .count(),
            MAX_PARTICLES
        );
    }

    #[test]
    fn particle_frustum_culls_behind_camera_and_offscreen_keeps_visible() {
        let proj_rev = Mat4::perspective_infinite_reverse_rh(70_f32.to_radians(), 16.0 / 9.0, 0.1);
        let view = Mat4::look_to_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let frustum = ParticleFrustum::from_clip_from_rel(proj_rev * view);

        assert!(frustum.intersects_sphere(Vec3::new(0.0, 0.0, -15.0), 1.0));
        assert!(!frustum.intersects_sphere(Vec3::new(0.0, 0.0, 10.0), 1.0));
        assert!(!frustum.intersects_sphere(Vec3::new(45.0, 0.0, -10.0), 1.0));
        assert!(!frustum.intersects_sphere(Vec3::new(-45.0, 0.0, -10.0), 1.0));
        assert!(!frustum.intersects_sphere(Vec3::new(0.0, 35.0, -10.0), 1.0));

        // Standard finite perspective also culls behind-camera and far-beyond particles.
        let proj_std = Mat4::perspective_rh(70_f32.to_radians(), 16.0 / 9.0, 0.1, 100.0);
        let frustum_std = ParticleFrustum::from_clip_from_rel(proj_std * view);
        assert!(frustum_std.intersects_sphere(Vec3::new(0.0, 0.0, -25.0), 1.0));
        assert!(!frustum_std.intersects_sphere(Vec3::new(0.0, 0.0, 8.0), 1.0));
        assert!(!frustum_std.intersects_sphere(Vec3::new(0.0, 0.0, -150.0), 1.0));
    }

    #[test]
    fn night_fog_and_firelit_smoke_lighting_preserve_glow_without_daytime_grey() {
        let night_fog = vfx_fog_rgb(Some([0.72, 0.83, 0.96]), 0.0, 1.0, 0.0);
        for (got, expected) in night_fog.into_iter().zip(VFX_HORIZON_NIGHT) {
            assert!(
                (got - expected).abs() < 1e-5,
                "night particle fog must align with HORIZON_NIGHT, got {night_fog:?}"
            );
        }
        let night_tint = [0.16, 0.16, 0.18];
        let fire_lit = smoke_lighting_tint([1.55, 0.50, 0.14], night_tint);
        assert!(
            fire_lit[0] > 0.99 && fire_lit[1] > 0.99,
            "self-luminous orange blast smoke must not be crushed 6x at night: {fire_lit:?}"
        );
        let cold_smoke = smoke_lighting_tint([0.44, 0.46, 0.50], night_tint);
        assert_eq!(cold_smoke, night_tint);
    }

    #[test]
    fn block_sprite_cache_skips_already_inspected_uploads_in_queue() {
        use mcrs_minecraft_render::SectionDesc;

        let queue = Uploads::default();
        queue.push(Upload::Geometry(Placement {
            sections: (
                0,
                vec![SectionDesc {
                    section: [1, 4, 2],
                    scale: 1,
                    face_base: 0,
                }],
            ),
            quads: (64, vec![[1, 2]]),
            ..Default::default()
        }));
        let mut cache = BlockSpriteCache::default();
        let mut visits = 0usize;
        assert_eq!(cache.observe_uploads_with(&queue, |_, _| visits += 1), 1);
        assert_eq!(visits, 1);
        assert_eq!(queue.waiting(), 1);

        // Second frame with same queued placement: zero re-inspection.
        assert_eq!(cache.observe_uploads_with(&queue, |_, _| visits += 1), 0);
        assert_eq!(visits, 1);

        // Push a second new placement: inspects ONLY the 1 new placement.
        queue.push(Upload::Geometry(Placement {
            sections: (
                16,
                vec![SectionDesc {
                    section: [2, 4, 2],
                    scale: 1,
                    face_base: 0,
                }],
            ),
            quads: (128, vec![[3, 4]]),
            ..Default::default()
        }));
        assert_eq!(cache.observe_uploads_with(&queue, |_, _| visits += 1), 1);
        assert_eq!(visits, 2);
        assert_eq!(queue.waiting(), 2);
    }
}
