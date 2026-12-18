//! Small-arms and vehicle gunfire VFX helpers: muzzle profiles, pixel tracers,
//! caliber casings, projectile smoke trails, and surface-aware kinetic/blast impacts.
use glam::Vec3;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

use sector0_protocol::messages::UavFlightPhase;

use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::tactical::physics::{CasingKind, SecondaryPhysicsState};

use super::{BoreWispEmitter, Particle, ParticleKind, Sector0VfxPool, explosion, rain};

/// Shared 1P/3P muzzle-signature profile derived from weapon class + muzzle attachment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MuzzleFxSpec {
    pub suppressed: bool,
    pub flame_scale: f32,
    pub side_brake_scale: f32,
    pub gas_alpha: f32,
    pub spark_count: u8,
    pub light_radius_m: f32,
    pub light_intensity: f32,
    pub light_ttl_s: f32,
    pub vm_flash_emissive: f32,
    pub vm_flash_tint: [f32; 3],
    pub vm_gun_light: f32,
}

#[must_use]
pub(crate) fn weapon_kind_from_id(weapon_id: &str) -> u8 {
    if weapon_id.contains("m4")
        || weapon_id == "s0_m249"
        || weapon_id.contains("s0_cinder")
        || weapon_id.contains("s0_dune")
        || weapon_id.contains("mk18")
        || weapon_id.contains("xm7")
    {
        1
    } else if weapon_id.contains("awm") || matches!(weapon_id, "s0_sv98" | "s0_m24" | "s0_m82") {
        2
    } else if weapon_id.contains("svds")
        || matches!(weapon_id, "s0_pkm" | "s0_m240b")
        || weapon_id.contains("svd")
        || weapon_id.contains("s0_ochre")
        || weapon_id.contains("scar")
    {
        3
    } else if weapon_id.contains("glock") {
        4
    } else if weapon_id.contains("deagle") {
        5
    } else if weapon_id.contains("shotgun")
        || weapon_id.contains("s0_nocturne")
        || weapon_id.contains("s0_taiga")
        || weapon_id.contains("s0_rift")
        || weapon_id.contains("s0_storm")
    {
        6
    } else {
        // ak12_2023, s0_slate, s0_ember (5.45x39) and default fallback.
        0
    }
}

#[must_use]
pub(crate) fn muzzle_kind_from_attachment(att_id: &str) -> u8 {
    if att_id.is_empty() {
        0
    } else if att_id.contains("supp") || att_id.contains("socom") || att_id.contains("silenc") {
        3
    } else if att_id.contains("brake") || att_id.contains("dtk") {
        1
    } else if att_id.contains("flash") || att_id.contains("sf3p") {
        2
    } else {
        1
    }
}

/// Maps wire `(weapon_kind, muzzle_kind, suppressed)` to a consistent 1P/3P muzzle VFX profile.
/// Wire `muzzle_kind`: `0` = bare barrel, `1` = muzzle brake (DTK), `2` = flash hider, `3` = suppressor.
#[must_use]
pub(crate) fn muzzle_fx_spec(weapon_kind: u8, muzzle_kind: u8, suppressed: bool) -> MuzzleFxSpec {
    let cal_scale: f32 = match weapon_kind {
        1 => 0.95, // M4A1 5.56
        2 => 1.45, // AWM .338 Lapua
        3 => 1.25, // SVDS 7.62x54R
        4 => 0.72, // Glock-17 9x19
        5 => 1.32, // Deagle .50 AE
        6 => 1.40, // Shotgun 12g
        _ => 1.00, // AK-12 5.45
    };
    if suppressed || muzzle_kind == 3 {
        return MuzzleFxSpec {
            suppressed: true,
            flame_scale: 0.0,
            side_brake_scale: 0.0,
            gas_alpha: (0.48 * cal_scale).clamp(0.36, 0.64),
            spark_count: 1,
            light_radius_m: 0.0,
            light_intensity: 0.0,
            light_ttl_s: 0.0,
            vm_flash_emissive: 0.85,
            vm_flash_tint: [0.46, 0.48, 0.52],
            vm_gun_light: 0.06,
        };
    }
    match muzzle_kind {
        // Muzzle brake / DTK: compact forward jet + prominent left/right side gas jets.
        1 => MuzzleFxSpec {
            suppressed: false,
            flame_scale: 0.82 * cal_scale,
            side_brake_scale: 0.95 * cal_scale,
            gas_alpha: 0.44,
            spark_count: if cal_scale > 1.2 { 5 } else { 3 },
            light_radius_m: 6.4 * cal_scale,
            light_intensity: 2.35 * cal_scale,
            light_ttl_s: 0.065,
            vm_flash_emissive: 5.2,
            vm_flash_tint: [1.0, 0.84, 0.54],
            vm_gun_light: (0.85 * cal_scale).min(1.15),
        },
        // Flash hider (SF3P / SVDS prongs): tighter, dimmer signature.
        2 => MuzzleFxSpec {
            suppressed: false,
            flame_scale: 0.54 * cal_scale,
            side_brake_scale: 0.0,
            gas_alpha: 0.36,
            spark_count: 2,
            light_radius_m: 4.2 * cal_scale,
            light_intensity: 1.45 * cal_scale,
            light_ttl_s: 0.055,
            vm_flash_emissive: 3.4,
            vm_flash_tint: [1.0, 0.80, 0.48],
            vm_gun_light: (0.50 * cal_scale).min(0.75),
        },
        // Bare barrel / pistols: crisp bright pixel plume.
        _ => MuzzleFxSpec {
            suppressed: false,
            flame_scale: 1.05 * cal_scale,
            side_brake_scale: 0.0,
            gas_alpha: 0.40,
            spark_count: if cal_scale > 1.15 { 5 } else { 3 },
            light_radius_m: 6.8 * cal_scale,
            light_intensity: 2.65 * cal_scale,
            light_ttl_s: 0.070,
            vm_flash_emissive: 5.8,
            vm_flash_tint: [1.0, 0.86, 0.58],
            vm_gun_light: (0.95 * cal_scale).min(1.25),
        },
    }
}

/// Surface class sampled from the client voxel world for impacts and cannon ground blast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImpactSurface {
    Snow,
    Water,
    WetMud,
    StoneConcrete,
    Wood,
    Metal,
    Foliage,
    DirtDry,
}

#[must_use]
pub(crate) fn classify_block_name_surface(
    name: &str,
    is_water: bool,
    is_snowy: bool,
    wetness: f32,
    rain_level: f32,
    snow_cover: f32,
) -> ImpactSurface {
    if is_water {
        return ImpactSurface::Water;
    }
    if is_snowy {
        return ImpactSurface::Snow;
    }
    if name.contains("iron")
        || name.contains("copper")
        || name.contains("gold")
        || name.contains("anvil")
        || name.contains("rail")
        || name.contains("chain")
        || name.contains("netherite")
        || name.contains("metal")
        || name.contains("cauldron")
        || name.contains("hopper")
    {
        return ImpactSurface::Metal;
    }
    if name.contains("planks")
        || name.contains("log")
        || name.contains("wood")
        || name.contains("oak")
        || name.contains("spruce")
        || name.contains("birch")
        || name.contains("jungle")
        || name.contains("acacia")
        || name.contains("mangrove")
        || name.contains("cherry")
        || name.contains("bamboo")
        || name.contains("fence")
        || name.contains("barrel")
        || name.contains("chest")
        || name.contains("bookshelf")
    {
        return ImpactSurface::Wood;
    }
    if name.contains("leaves")
        || name.contains("moss")
        || name.contains("vine")
        || name.contains("fern")
        || name.contains("bush")
        || name.contains("hay")
        || name.contains("azalea")
    {
        return ImpactSurface::Foliage;
    }
    if name.contains("stone")
        || name.contains("cobble")
        || name.contains("brick")
        || name.contains("concrete")
        || name.contains("deepslate")
        || name.contains("andesite")
        || name.contains("diorite")
        || name.contains("granite")
        || name.contains("basalt")
        || name.contains("tuff")
        || name.contains("terracotta")
        || name.contains("blackstone")
        || name.contains("quartz")
        || name.contains("sandstone")
        || name.contains("prismarine")
        || name.contains("obsidian")
        || name.contains("gravel")
        || name.contains("asphalt")
    {
        return ImpactSurface::StoneConcrete;
    }
    if wetness > 0.28 || (rain_level > 0.25 && snow_cover < 0.35) {
        ImpactSurface::WetMud
    } else {
        ImpactSurface::DirtDry
    }
}

/// Samples the surface class at `pos` (optionally stepping slightly into the hit surface along `-normal`).
#[must_use]
pub(crate) fn sample_impact_surface(
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    pos: [f64; 3],
    normal: [f32; 3],
    wetness: f32,
    rain_level: f32,
    snow_cover: f32,
) -> ImpactSurface {
    let Some((columns, blocks)) = columns.zip(blocks) else {
        return classify_block_name_surface("", false, false, wetness, rain_level, snow_cover);
    };
    let n = Vec3::from_array(normal).normalize_or(Vec3::Y);
    let probes = [
        [pos[0], pos[1], pos[2]],
        [
            pos[0] - f64::from(n.x * 0.18),
            pos[1] - f64::from(n.y * 0.18),
            pos[2] - f64::from(n.z * 0.18),
        ],
        [pos[0], pos[1] - 0.35, pos[2]],
    ];
    for p in probes {
        let bp = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
        let Ok(id) = columns.block(bp) else {
            continue;
        };
        let state = blocks.state(id);
        let is_water = state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id());
        if is_water {
            return ImpactSurface::Water;
        }
        if rain::is_snowy_block(blocks, id).0 {
            return ImpactSurface::Snow;
        }
        if !state.flags.contains(BlockStateFlags::IS_AIR) {
            let name = blocks.owner(id).map_or("", |o| o.identifier.path());
            return classify_block_name_surface(name, false, false, wetness, rain_level, snow_cover);
        }
    }
    classify_block_name_surface("", false, false, wetness, rain_level, snow_cover)
}

/// Probes downward up to `max_drop_m` below a cannon muzzle to find actual ground height & surface.
#[must_use]
pub(crate) fn probe_ground_below(
    columns: Option<&ColumnStore>,
    blocks: Option<&Blocks>,
    origin: [f64; 3],
    max_drop_m: i32,
    wetness: f32,
    rain_level: f32,
    snow_cover: f32,
) -> Option<(f64, ImpactSurface)> {
    let (columns, blocks) = columns.zip(blocks)?;
    let bx = origin[0].floor() as i32;
    let bz = origin[2].floor() as i32;
    let start_y = origin[1].floor() as i32;
    for dy in 0..=max_drop_m {
        let by = start_y - dy;
        let Ok(id) = columns.block(BlockPos::new(bx, by, bz)) else {
            continue;
        };
        let state = blocks.state(id);
        let is_water = state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id());
        if is_water {
            return Some((f64::from(by + 1), ImpactSurface::Water));
        }
        let is_snowy = rain::is_snowy_block(blocks, id).0;
        if is_snowy || (!state.flags.contains(BlockStateFlags::IS_AIR) && state.flags.contains(BlockStateFlags::IS_SOLID_RENDER)) {
            let name = blocks.owner(id).map_or("", |o| o.identifier.path());
            let surf =
                classify_block_name_surface(name, false, is_snowy, wetness, rain_level, snow_cover);
            return Some((f64::from(by + 1), surf));
        }
    }
    None
}

/// Very small, short-lived puff at the sampled block top near a low muzzle.
/// The terrain probe has to confirm support. Metal and wet ground stay clean.
pub(crate) fn disturb_surface(
    pool: &mut Sector0VfxPool,
    origin: [f64; 3],
    direction: Vec3,
    ground: f64,
    surface: ImpactSurface,
) {
    let [x, y, z] = origin;
    if !(0.02..0.57).contains(&(y - ground)) || !direction.is_finite() || direction.y > 0.42 {
        return;
    }
    let (color, alpha) = match surface {
        ImpactSurface::DirtDry => ([0.39, 0.31, 0.23], 0.26),
        ImpactSurface::Snow => ([0.90, 0.95, 1.02], 0.29),
        ImpactSurface::StoneConcrete => ([0.46, 0.45, 0.43], 0.12),
        ImpactSurface::Wood => ([0.42, 0.33, 0.22], 0.09),
        _ => return,
    };
    let strength = (1. - (y - ground) as f32 / 0.57).sqrt();
    let fwd = direction.with_y(0.).normalize_or(Vec3::NEG_Z);
    for side in [-1., 1.] {
        let drift = (fwd * 0.49 + fwd.cross(Vec3::Y) * side * 0.69) * strength;
        let part = Particle {
            pos_world: [x, ground + 0.026, z],
            vel: (drift + Vec3::Y * (0.14 + pool.next_rand() * 0.22)).to_array(),
            size: 0.045 + pool.next_rand() * 0.033,
            grow_rate: 0.42,
            color_hdr: color,
            alpha: alpha * strength,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.04,
            drag: 2.1,
            age: 0.,
            lifetime: 0.29 + pool.next_rand() * 0.15,
            soft_fade: 0.14,
        };
        pool.push(part);
    }
}

/// Spawns 3P small-arms muzzle flash / suppressor gas puff / DTK side jets and transient light.
/// When `is_local_first_person` is true, omits the 3P flame quads in front of the local camera
/// while keeping the world dynamic light and subtle drifting gunsmoke.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_infantry_muzzle_vfx(
    pool: &mut Sector0VfxPool,
    origin: [f64; 3],
    dir_raw: [f32; 3],
    weapon_kind: u8,
    muzzle_kind: u8,
    suppressed: bool,
    is_local_first_person: bool,
    lights: Option<&mut Sector0DynamicLights>,
) {
    let spec = muzzle_fx_spec(weapon_kind, muzzle_kind, suppressed);
    let dir = Vec3::from_array(dir_raw).normalize_or(Vec3::NEG_Z);
    let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let right = dir.cross(up_ref).normalize_or(Vec3::X);
    let up = right.cross(dir).normalize_or(Vec3::Y);
    let rot = pool.next_rand() * std::f32::consts::TAU;

    if !is_local_first_person {
        if spec.suppressed {
            // Suppressor: crisp dark-grey propellant gas puff forward + rare faint spark, zero flame.
            for i in 0..2 {
                let d_off = 0.08 + i as f32 * 0.14;
                let s_vel = dir * (2.6 - i as f32 * 0.7)
                    + right * (pool.rand_signed() * 0.25)
                    + Vec3::Y * 0.25;
                let shade = 0.24 + pool.next_rand() * 0.10;
                let part = Particle {
                    pos_world: [
                        origin[0] + f64::from(dir.x * d_off),
                        origin[1] + f64::from(dir.y * d_off),
                        origin[2] + f64::from(dir.z * d_off),
                    ],
                    vel: s_vel.to_array(),
                    size: 0.09 + i as f32 * 0.04,
                    grow_rate: 0.55,
                    color_hdr: [shade, shade, shade * 1.02],
                    alpha: spec.gas_alpha * (1.0 - i as f32 * 0.25),
                    kind: ParticleKind::Smoke,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.25,
                    drag: 3.1,
                    age: 0.0,
                    lifetime: 0.42 + pool.next_rand() * 0.18,
                    soft_fade: 0.30,
                };
                pool.push(part);
            }
            if pool.next_rand() < 0.35 {
                let v = dir * (5.2 + pool.next_rand() * 2.5)
                    + right * (pool.rand_signed() * 0.6)
                    + up * (pool.rand_signed() * 0.5);
                pool.push(Particle {
                    pos_world: origin,
                    vel: v.to_array(),
                    size: 0.028,
                    grow_rate: 0.0,
                    color_hdr: [1.8, 0.95, 0.30],
                    alpha: 0.72,
                    kind: ParticleKind::Spark,
                    rot_rad: rot,
                    gravity: 9.8,
                    drag: 1.4,
                    age: 0.0,
                    lifetime: 0.11,
                    soft_fade: 0.05,
                });
            }
        } else {
            // Unsuppressed 3P flame jet + compact throat fireball + optional DTK side gas fins.
            let f_scale = spec.flame_scale;
            let jet_pos = [
                origin[0] + f64::from(dir.x * 0.22 * f_scale),
                origin[1] + f64::from(dir.y * 0.22 * f_scale),
                origin[2] + f64::from(dir.z * 0.22 * f_scale),
            ];
            pool.push(Particle {
                pos_world: jet_pos,
                vel: (dir * (0.44 * f_scale)).to_array(),
                size: 0.11 * f_scale,
                grow_rate: 0.28 * f_scale,
                color_hdr: [2.55, 1.50, 0.42],
                alpha: 0.94,
                kind: ParticleKind::FlameJet,
                rot_rad: rot,
                gravity: 0.0,
                drag: 2.5,
                age: 0.0,
                lifetime: 0.072,
                soft_fade: 0.15,
            });
            pool.push(Particle {
                pos_world: origin,
                vel: (dir * 0.16).to_array(),
                size: 0.14 * f_scale,
                grow_rate: 1.25 * f_scale,
                color_hdr: [2.45, 1.38, 0.38],
                alpha: 0.90,
                kind: ParticleKind::Fireball,
                rot_rad: rot,
                gravity: 0.0,
                drag: 3.4,
                age: 0.0,
                lifetime: 0.082,
                soft_fade: 0.15,
            });
            if spec.side_brake_scale > 0.05 {
                let s = spec.side_brake_scale;
                for side in [-1.0_f32, 1.0_f32] {
                    let b_dir = (right * side * 0.94 + dir * 0.34).normalize_or(right * side);
                    let b_pos = [
                        origin[0] + f64::from((dir * 0.06 + b_dir * 0.14).x * s),
                        origin[1] + f64::from((dir * 0.06 + b_dir * 0.14).y * s),
                        origin[2] + f64::from((dir * 0.06 + b_dir * 0.14).z * s),
                    ];
                    pool.push(Particle {
                        pos_world: b_pos,
                        vel: (b_dir * (0.34 * s)).to_array(),
                        size: 0.078 * s,
                        grow_rate: 0.24 * s,
                        color_hdr: [2.25, 1.15, 0.30],
                        alpha: 0.88,
                        kind: ParticleKind::FlameJet,
                        rot_rad: rot + side * 1.4,
                        gravity: 0.0,
                        drag: 2.8,
                        age: 0.0,
                        lifetime: 0.068,
                        soft_fade: 0.14,
                    });
                }
            }
            for _ in 0..spec.spark_count {
                let v = dir * (7.5 + pool.next_rand() * 6.5)
                    + right * (pool.rand_signed() * 1.8)
                    + up * (pool.rand_signed() * 1.4);
                let part = Particle {
                    pos_world: origin,
                    vel: v.to_array(),
                    size: 0.032 + pool.next_rand() * 0.014,
                    grow_rate: 0.0,
                    color_hdr: [3.2, 2.0, 0.58],
                    alpha: 0.96,
                    kind: ParticleKind::Spark,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 9.8,
                    drag: 1.1,
                    age: 0.0,
                    lifetime: 0.14 + pool.next_rand() * 0.08,
                    soft_fade: 0.08,
                };
                pool.push(part);
            }
        }
    }

    // Light drifting muzzle smoke (visible to both 1P and 3P, pushed slightly ahead for 1P).
    let smoke_push = if is_local_first_person { 0.14 } else { 0.07 };
    let s_vel = dir * (1.45 + pool.next_rand() * 0.65)
        + right * (pool.rand_signed() * 0.35)
        + Vec3::Y * 0.32;
    let shade = if spec.suppressed { 0.30 } else { 0.44 };
    let part = Particle {
        pos_world: [
            origin[0] + f64::from(dir.x * smoke_push),
            origin[1] + f64::from(dir.y * smoke_push),
            origin[2] + f64::from(dir.z * smoke_push),
        ],
        vel: s_vel.to_array(),
        size: if is_local_first_person { 0.08 } else { 0.12 },
        grow_rate: 0.58,
        color_hdr: [shade, shade, shade * 0.96],
        alpha: if is_local_first_person {
            spec.gas_alpha * 0.53
        } else {
            spec.gas_alpha
        },
        kind: ParticleKind::Smoke,
        rot_rad: pool.next_rand() * std::f32::consts::TAU,
        gravity: -0.26,
        drag: 2.5,
        age: 0.0,
        lifetime: 0.52 + pool.next_rand() * 0.22,
        soft_fade: 0.35,
    };
    pool.push(part);

    // Vary the light pulse slightly without altering the projectile.
    let pulse = 0.93 + 0.13 * rot.cos();
    if spec.light_radius_m > 0.1
        && let Some(lights) = lights
    {
        lights.push_transient(
            DynamicLightInput::point(
                origin,
                spec.light_radius_m,
                [1.0, 0.72, 0.34],
                spec.light_intensity * pulse,
            ),
            spec.light_ttl_s,
        );
    }
}

/// Spawns muzzle VFX for a `WeaponShotBroadcast`, deduplicating against locally triggered
/// 0 ms 1P muzzle VFX recorded via `Sector0VfxPool::record_local_1p_muzzle_vfx`.
/// Remote shots are never suppressed. Returns `true` when muzzle VFX was emitted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_weapon_shot_broadcast_muzzle_vfx(
    pool: &mut Sector0VfxPool,
    origin: [f64; 3],
    dir_raw: [f32; 3],
    weapon_kind: u8,
    muzzle_kind: u8,
    suppressed: bool,
    is_local_shooter: bool,
    is_local_first_person: bool,
    local_shot_seq: u32,
    now_s: f64,
    lights: Option<&mut Sector0DynamicLights>,
) -> bool {
    if is_local_shooter && pool.consume_local_1p_muzzle_vfx(local_shot_seq, now_s) {
        return false;
    }
    spawn_infantry_muzzle_vfx(
        pool,
        origin,
        dir_raw,
        weapon_kind,
        muzzle_kind,
        suppressed,
        is_local_first_person,
        lights,
    );
    true
}

/// Spawns surface-aware cannon ground overpressure dust/snow/water wave below a firing cannon barrel.
pub(crate) fn spawn_cannon_ground_blast(
    pool: &mut Sector0VfxPool,
    muzzle: [f64; 3],
    dir: Vec3,
    scale: f32,
    ground_y: f64,
    surface: ImpactSurface,
) {
    let (dust_col, clod_col, dust_alpha) = match surface {
        ImpactSurface::Snow => ([0.90, 0.95, 1.02], [0.95, 0.98, 1.04], 0.54),
        ImpactSurface::Water => ([0.66, 0.80, 0.94], [0.72, 0.86, 0.98], 0.50),
        ImpactSurface::WetMud => ([0.20, 0.18, 0.16], [0.14, 0.12, 0.10], 0.50),
        ImpactSurface::StoneConcrete => ([0.48, 0.47, 0.45], [0.38, 0.37, 0.35], 0.46),
        ImpactSurface::Wood => ([0.42, 0.33, 0.22], [0.32, 0.21, 0.11], 0.44),
        ImpactSurface::Metal => ([0.46, 0.48, 0.50], [0.34, 0.36, 0.38], 0.36),
        ImpactSurface::Foliage => ([0.26, 0.34, 0.18], [0.16, 0.34, 0.12], 0.44),
        ImpactSurface::DirtDry => ([0.34, 0.28, 0.21], [0.19, 0.14, 0.09], 0.46),
    };
    let cx = muzzle[0] + f64::from(dir.x * 1.45 * scale);
    let cz = muzzle[2] + f64::from(dir.z * 1.45 * scale);
    for i in 0..8 {
        let ang = (i as f32 / 8.0) * std::f32::consts::TAU + pool.rand_signed() * 0.25;
        let out = Vec3::new(ang.cos(), 0.16, ang.sin());
        let part = Particle {
            pos_world: [
                cx + f64::from(out.x * 0.85),
                ground_y + 0.12,
                cz + f64::from(out.z * 0.85),
            ],
            vel: (out * (3.4 + pool.next_rand() * 2.2) + Vec3::Y * 0.52).to_array(),
            size: (0.28 + pool.next_rand() * 0.12) * scale,
            grow_rate: 0.50 * scale,
            color_hdr: dust_col,
            alpha: dust_alpha,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.10,
            drag: 2.0,
            age: 0.0,
            lifetime: 1.15 + pool.next_rand() * 0.55,
            soft_fade: 0.72,
        };
        pool.push(part);
    }
    match surface {
        ImpactSurface::Water => {
            for _ in 0..10 {
                let ang = pool.next_rand() * std::f32::consts::TAU;
                let part = Particle {
                    pos_world: [
                        cx + f64::from(ang.cos() * 0.9),
                        ground_y + 0.08,
                        cz + f64::from(ang.sin() * 0.9),
                    ],
                    vel: [
                        ang.cos() * (3.4 + pool.next_rand() * 2.5),
                        2.6 + pool.next_rand() * 2.8,
                        ang.sin() * (3.4 + pool.next_rand() * 2.5),
                    ],
                    size: 0.14 + pool.next_rand() * 0.08,
                    grow_rate: 0.12,
                    color_hdr: [0.70, 0.85, 0.98],
                    alpha: 0.85,
                    kind: ParticleKind::Splash,
                    rot_rad: 0.0,
                    gravity: 9.8,
                    drag: 0.55,
                    age: 0.0,
                    lifetime: 0.52 + pool.next_rand() * 0.25,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
            pool.push(Particle {
                pos_world: [cx, ground_y + 0.03, cz],
                vel: [0.0; 3],
                size: 0.55 * scale,
                grow_rate: 3.4 * scale,
                color_hdr: [0.76, 0.90, 1.0],
                alpha: 0.72,
                kind: ParticleKind::Ripple,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 0.65,
                soft_fade: 0.0,
            });
        }
        ImpactSurface::Snow => {
            for _ in 0..12 {
                let ang = pool.next_rand() * std::f32::consts::TAU;
                let part = Particle {
                    pos_world: [
                        cx + f64::from(ang.cos() * 0.95),
                        ground_y + 0.10,
                        cz + f64::from(ang.sin() * 0.95),
                    ],
                    vel: [
                        ang.cos() * (3.6 + pool.next_rand() * 3.0),
                        2.1 + pool.next_rand() * 2.8,
                        ang.sin() * (3.6 + pool.next_rand() * 3.0),
                    ],
                    size: 0.032 + pool.next_rand() * 0.022,
                    grow_rate: 0.0,
                    color_hdr: [0.95, 0.98, 1.04],
                    alpha: 0.90,
                    kind: ParticleKind::Snow,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 4.6,
                    drag: 1.1,
                    age: 0.0,
                    lifetime: 0.85 + pool.next_rand() * 0.45,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
        }
        _ => {
            for _ in 0..8 {
                let ang = pool.next_rand() * std::f32::consts::TAU;
                let part = Particle {
                    pos_world: [
                        cx + f64::from(ang.cos() * 0.85),
                        ground_y + 0.12,
                        cz + f64::from(ang.sin() * 0.85),
                    ],
                    vel: [
                        ang.cos() * (3.2 + pool.next_rand() * 2.8),
                        2.0 + pool.next_rand() * 3.0,
                        ang.sin() * (3.2 + pool.next_rand() * 2.8),
                    ],
                    size: 0.065 + pool.next_rand() * 0.04,
                    grow_rate: 0.0,
                    color_hdr: clod_col,
                    alpha: 1.0,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 16.0,
                    drag: 0.25,
                    age: 0.0,
                    lifetime: 0.9 + pool.next_rand() * 0.5,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
        }
    }
}

/// Spawns surface-aware terrain kinetic impact VFX (for vehicle MG/autocannon/APFSDS hits).
pub(crate) fn spawn_surface_kinetic_terrain_impact(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    n: Vec3,
    caliber_mm: f32,
    surface: ImpactSurface,
) {
    let big = caliber_mm >= 40.0;
    let med = caliber_mm >= 20.0;
    let (plume_col, chip_col) = match surface {
        ImpactSurface::Snow => ([0.90, 0.95, 1.03], [0.95, 0.98, 1.05]),
        ImpactSurface::Water => ([0.72, 0.86, 0.98], [0.76, 0.90, 1.0]),
        ImpactSurface::WetMud => ([0.20, 0.17, 0.14], [0.14, 0.12, 0.09]),
        ImpactSurface::StoneConcrete => ([0.50, 0.49, 0.46], [0.38, 0.38, 0.36]),
        ImpactSurface::Wood => ([0.44, 0.34, 0.23], [0.34, 0.22, 0.11]),
        ImpactSurface::Metal => ([0.54, 0.55, 0.58], [0.40, 0.42, 0.45]),
        ImpactSurface::Foliage => ([0.26, 0.38, 0.18], [0.16, 0.34, 0.12]),
        ImpactSurface::DirtDry => ([0.26, 0.21, 0.15], [0.19, 0.14, 0.09]),
    };

    let plume_cnt = if big {
        6
    } else if med {
        4
    } else {
        3
    };
    let plume_up = if big {
        4.2
    } else if med {
        2.5
    } else {
        1.4
    };
    let plume_size = if big {
        0.42
    } else if med {
        0.26
    } else {
        0.16
    };

    for _ in 0..plume_cnt {
        let part = Particle {
            pos_world: [
                pos[0] + f64::from(pool.rand_signed() * 0.28),
                pos[1] + 0.16,
                pos[2] + f64::from(pool.rand_signed() * 0.28),
            ],
            vel: [
                n.x * 1.9 + pool.rand_signed() * (if med { 1.7 } else { 1.1 }),
                plume_up + pool.next_rand() * (if big { 2.8 } else { 1.5 }),
                n.z * 1.9 + pool.rand_signed() * (if med { 1.7 } else { 1.1 }),
            ],
            size: plume_size,
            grow_rate: if big { 0.92 } else { 0.52 },
            color_hdr: plume_col,
            alpha: if surface == ImpactSurface::Snow { 0.72 } else { 0.64 },
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: if surface == ImpactSurface::Water { 4.2 } else { 2.0 },
            drag: 1.5,
            age: 0.0,
            lifetime: if big { 1.35 } else { 0.75 } + pool.next_rand() * 0.55,
            soft_fade: 0.6,
        };
        pool.push(part);
    }

    match surface {
        ImpactSurface::Water => {
            let splash_cnt = if big { 14 } else if med { 9 } else { 6 };
            for _ in 0..splash_cnt {
                let part = Particle {
                    pos_world: [pos[0], pos[1] + 0.10, pos[2]],
                    vel: [
                        pool.rand_signed() * (if big { 3.2 } else { 1.8 }),
                        (if big { 6.2 } else if med { 4.0 } else { 2.6 }) + pool.next_rand() * 2.5,
                        pool.rand_signed() * (if big { 3.2 } else { 1.8 }),
                    ],
                    size: if big { 0.20 } else { 0.11 } + pool.next_rand() * 0.06,
                    grow_rate: 0.10,
                    color_hdr: [0.74, 0.88, 1.0],
                    alpha: 0.88,
                    kind: ParticleKind::Splash,
                    rot_rad: 0.0,
                    gravity: 10.5,
                    drag: 0.45,
                    age: 0.0,
                    lifetime: 0.55 + pool.next_rand() * 0.35,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
            pool.push(Particle {
                pos_world: [pos[0], pos[1] + 0.03, pos[2]],
                vel: [0.0; 3],
                size: if big { 0.45 } else { 0.20 },
                grow_rate: if big { 2.8 } else { 1.5 },
                color_hdr: [0.78, 0.92, 1.0],
                alpha: 0.76,
                kind: ParticleKind::Ripple,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 0.60,
                soft_fade: 0.0,
            });
        }
        ImpactSurface::Snow => {
            let flake_cnt = if big { 14 } else if med { 9 } else { 6 };
            for _ in 0..flake_cnt {
                let part = Particle {
                    pos_world: [pos[0], pos[1] + 0.12, pos[2]],
                    vel: [
                        n.x * 2.6 + pool.rand_signed() * (if big { 3.6 } else { 2.0 }),
                        (if big { 4.2 } else { 2.2 }) + pool.next_rand() * 2.8,
                        n.z * 2.6 + pool.rand_signed() * (if big { 3.6 } else { 2.0 }),
                    ],
                    size: 0.028 + pool.next_rand() * 0.024,
                    grow_rate: 0.0,
                    color_hdr: [0.95, 0.98, 1.05],
                    alpha: 0.92,
                    kind: ParticleKind::Snow,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 5.2,
                    drag: 1.0,
                    age: 0.0,
                    lifetime: 0.75 + pool.next_rand() * 0.45,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
        }
        ImpactSurface::Metal => {
            let spark_cnt = if big { 14 } else if med { 9 } else { 6 };
            for _ in 0..spark_cnt {
                let part = Particle {
                    pos_world: pos,
                    vel: [
                        n.x * 5.2 + pool.rand_signed() * 3.8,
                        n.y * 5.2 + 1.5 + pool.next_rand() * 3.4,
                        n.z * 5.2 + pool.rand_signed() * 3.8,
                    ],
                    size: if big { 0.06 } else { 0.038 },
                    grow_rate: 0.0,
                    color_hdr: [3.8, 2.2, 0.62],
                    alpha: 0.96,
                    kind: ParticleKind::Spark,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 10.5,
                    drag: 0.75,
                    age: 0.0,
                    lifetime: 0.24 + pool.next_rand() * 0.22,
                    soft_fade: 0.12,
                };
                pool.push(part);
            }
        }
        _ => {
            let clod_cnt = if big { 12 } else if med { 7 } else { 4 };
            for _ in 0..clod_cnt {
                let part = Particle {
                    pos_world: [pos[0], pos[1] + 0.15, pos[2]],
                    vel: [
                        n.x * 3.2 + pool.rand_signed() * (if big { 3.6 } else { 2.0 }),
                        (if big { 3.0 } else { 1.8 }) + pool.next_rand() * (if big { 4.2 } else { 2.2 }),
                        n.z * 3.2 + pool.rand_signed() * (if big { 3.6 } else { 2.0 }),
                    ],
                    size: if big { 0.075 } else { 0.045 } + pool.next_rand() * 0.04,
                    grow_rate: 0.0,
                    color_hdr: chip_col,
                    alpha: 1.0,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: if surface == ImpactSurface::Foliage { 5.5 } else { 15.0 },
                    drag: if surface == ImpactSurface::Foliage { 1.6 } else { 0.30 },
                    age: 0.0,
                    lifetime: 0.70 + pool.next_rand() * 0.65,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
            if surface == ImpactSurface::StoneConcrete {
                for _ in 0..(if med { 4 } else { 2 }) {
                    let part = Particle {
                        pos_world: pos,
                        vel: [
                            n.x * 3.5 + pool.rand_signed() * 2.4,
                            n.y * 3.5 + 1.0 + pool.next_rand() * 2.0,
                            n.z * 3.5 + pool.rand_signed() * 2.4,
                        ],
                        size: 0.032,
                        grow_rate: 0.0,
                        color_hdr: [3.2, 1.9, 0.55],
                        alpha: 0.90,
                        kind: ParticleKind::Spark,
                        rot_rad: 0.0,
                        gravity: 10.0,
                        drag: 0.9,
                        age: 0.0,
                        lifetime: 0.18,
                        soft_fade: 0.08,
                    };
                    pool.push(part);
                }
            }
        }
    }
}

/// Short-lived visual offsets captured at the flash, never sampled from a
/// moving hand after the fact. No writes to the tracked world positions.
#[derive(Default, Debug)]
pub(crate) struct TracerAnchors(std::collections::VecDeque<(u32, f64, glam::DVec3)>);

impl TracerAnchors {
    const FADE_S: f64 = 0.08;

    pub(super) fn record(&mut self, actor: u32, now: f64, source: glam::DVec3, shown: glam::DVec3) {
        let shift = shown - source;
        if !now.is_finite() || !shift.is_finite() || shift.length_squared() >= 9.0 {
            return;
        }
        while self
            .0
            .front()
            .is_some_and(|&(_, t, _)| now < t || now - t > Self::FADE_S || self.0.len() >= 128)
        {
            self.0.pop_front();
        }
        self.0.push_back((actor, now, shift));
    }

    fn offset(&self, actor: u32, now: f64, age: f32) -> glam::DVec3 {
        let age = f64::from(age);
        if !(0.0..Self::FADE_S).contains(&age) || !now.is_finite() {
            return glam::DVec3::ZERO;
        }
        let mut best = Self::FADE_S;
        let mut shift = glam::DVec3::ZERO;
        for &(id, t, delta) in self.0.iter().rev() {
            if now - t > Self::FADE_S {
                break;
            }
            let error = ((now - t) - age).abs();
            if id == actor && now >= t && error < best {
                best = error;
                shift = delta;
            }
        }
        let u = age / Self::FADE_S;
        shift * (1.0 - u * u * (3.0 - 2.0 * u))
    }
}

/// Emits client-tracked infantry tracers, ricochet streaks, and readable non-tracer bullet streaks.
pub(crate) fn emit_bullet_tracers(
    phys: &SecondaryPhysicsState,
    out: &mut Vec<Particle>,
    anchors: Option<(&TracerAnchors, f64)>,
) {
    for b in &phys.bullets {
        if !b.pos.is_finite() || !b.vel.is_finite() || !b.dist_traveled_m.is_finite() {
            continue;
        }
        let speed = b.vel.length();
        if !speed.is_finite() || speed < 15.0 {
            continue;
        }
        let dir = b.vel / speed;
        if b.ricochet_glow_s.is_finite() && b.ricochet_glow_s > 0.0 {
            let fade = (b.ricochet_glow_s / 0.28).clamp(0.0, 1.0);
            let half_len = (0.75 + speed * 0.0022).clamp(0.65, 1.55);
            out.push(Particle {
                pos_world: [b.pos.x, b.pos.y, b.pos.z],
                vel: (dir * half_len).to_array(),
                size: 0.036,
                grow_rate: 0.0,
                color_hdr: [7.2, 3.6, 0.95],
                alpha: 0.96 * fade,
                kind: ParticleKind::Tracer,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                soft_fade: 0.08,
            });
            continue;
        }
        let shown = b.pos
            + anchors.map_or(glam::DVec3::ZERO, |(anchors, now)| {
                anchors.offset(b.shooter_entity_id, now, b.age_s)
            });
        if let Some(rgb) = b.tracer_rgb {
            let ign = if b.tracer_ignition_m.is_finite() {
                b.tracer_ignition_m.clamp(0.0, 5.0)
            } else {
                5.0
            };
            if b.dist_traveled_m < ign {
                continue;
            }
            let ignite = ((b.dist_traveled_m - ign) / 5.0).clamp(0.30, 1.0);
            let base_half_len = (1.35 + speed * 0.0018).clamp(1.25, 2.65);
            let half_len = base_half_len.min((b.dist_traveled_m * 0.45).max(0.45));
            out.push(Particle {
                pos_world: shown.to_array(),
                vel: (dir * half_len).to_array(),
                size: 0.042,
                grow_rate: 0.0,
                color_hdr: rgb,
                alpha: 0.98 * ignite,
                kind: ParticleKind::Tracer,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                soft_fade: 0.08,
            });
        } else if b.dist_traveled_m >= 1.2 {
            // Warm brass / supersonic air-wake streak so non-tracer rounds remain visible in flight.
            let heavy = b.caliber_mm.is_finite() && b.caliber_mm >= 7.5;
            let fade_in = ((b.dist_traveled_m - 1.2) / 1.8).clamp(0.18, 1.0);
            let base_half_len =
                (if heavy { 0.88 } else { 0.72 } + speed * 0.00145).clamp(0.72, 1.95);
            let half_len = base_half_len.min((b.dist_traveled_m * 0.45).max(0.35));
            out.push(Particle {
                pos_world: shown.to_array(),
                vel: (dir * half_len).to_array(),
                size: if heavy { 0.032 } else { 0.025 },
                grow_rate: 0.0,
                color_hdr: if heavy {
                    [4.2, 3.35, 2.05]
                } else {
                    [3.4, 2.85, 1.95]
                },
                alpha: (if heavy { 0.84 } else { 0.74 }) * fade_in,
                kind: ParticleKind::Tracer,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                soft_fade: 0.06,
            });
        }
    }
}

/// Spawns compact forward tube-mouth ignition flash + glowing propellant gas ring for MLRS
/// rockets (BM-21 Grad 122mm, M142 HIMARS 227mm) — intentionally WITHOUT tank side muzzle-brake jets.
pub(crate) fn spawn_rocket_tube_ignition(
    pool: &mut Sector0VfxPool,
    origin: [f64; 3],
    dir_raw: [f32; 3],
    caliber_mm: f32,
    lights: Option<&mut Sector0DynamicLights>,
) {
    if !origin.iter().all(|v| v.is_finite()) {
        return;
    }
    let dir = if dir_raw.iter().all(|v| v.is_finite()) {
        Vec3::from_array(dir_raw).normalize_or(Vec3::NEG_Z)
    } else {
        Vec3::NEG_Z
    };
    let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let right = dir.cross(up_ref).normalize_or(Vec3::X);
    let up = right.cross(dir).normalize_or(Vec3::Y);
    let is_heavy = caliber_mm.is_finite() && caliber_mm >= 200.0;
    let scale = if is_heavy {
        1.42
    } else if caliber_mm.is_finite() && caliber_mm > 10.0 {
        (caliber_mm / 122.0).clamp(0.75, 1.32)
    } else {
        1.0
    };
    let rot = pool.next_rand() * std::f32::consts::TAU;

    // 1. Compact forward tube-mouth flame jet (no side brake fins), pre-aged past the 0.14 fade-in.
    let jet_life = 0.12_f32;
    let jet_pos = [
        origin[0] + f64::from(dir.x * 0.78 * scale),
        origin[1] + f64::from(dir.y * 0.78 * scale),
        origin[2] + f64::from(dir.z * 0.78 * scale),
    ];
    pool.push(Particle {
        pos_world: jet_pos,
        vel: (dir * (1.45 * scale)).to_array(),
        size: 0.30 * scale,
        grow_rate: 0.65 * scale,
        color_hdr: [4.2, 2.25, 0.62],
        alpha: 0.96,
        kind: ParticleKind::FlameJet,
        rot_rad: rot,
        gravity: 0.0,
        drag: 2.6,
        age: jet_life * 0.20,
        lifetime: jet_life,
        soft_fade: 0.30,
    });
    // 2. Incandescent throat core + forward ignition burst right at the tube exit.
    let core_life = 0.13_f32;
    pool.push(Particle {
        pos_world: [
            origin[0] + f64::from(dir.x * 0.14 * scale),
            origin[1] + f64::from(dir.y * 0.14 * scale),
            origin[2] + f64::from(dir.z * 0.14 * scale),
        ],
        vel: (dir * (0.85 * scale)).to_array(),
        size: 0.28 * scale,
        grow_rate: 1.35 * scale,
        color_hdr: [4.8, 2.85, 0.92],
        alpha: 0.96,
        kind: ParticleKind::Fireball,
        rot_rad: rot,
        gravity: 0.0,
        drag: 3.8,
        age: core_life * 0.20,
        lifetime: core_life,
        soft_fade: 0.28,
    });
    let burst_life = 0.11_f32;
    pool.push(Particle {
        pos_world: [
            origin[0] + f64::from(dir.x * 0.44 * scale),
            origin[1] + f64::from(dir.y * 0.44 * scale),
            origin[2] + f64::from(dir.z * 0.44 * scale),
        ],
        vel: (dir * (2.4 * scale)).to_array(),
        size: 0.22 * scale,
        grow_rate: 1.65 * scale,
        color_hdr: [3.9, 1.85, 0.45],
        alpha: 0.92,
        kind: ParticleKind::Fireball,
        rot_rad: rot + 1.1,
        gravity: 0.0,
        drag: 3.5,
        age: burst_life * 0.20,
        lifetime: burst_life,
        soft_fade: 0.30,
    });
    // 3. Crisp glowing ignition gas ring right at the tube mouth.
    pool.push(Particle {
        pos_world: [
            origin[0] + f64::from(dir.x * 0.20 * scale),
            origin[1] + f64::from(dir.y * 0.20 * scale),
            origin[2] + f64::from(dir.z * 0.20 * scale),
        ],
        vel: (dir * (0.90 * scale)).to_array(),
        size: 0.20 * scale,
        grow_rate: 4.8 * scale,
        color_hdr: [2.25, 1.38, 0.58],
        alpha: 0.68,
        kind: ParticleKind::ShockRing,
        rot_rad: 0.0,
        gravity: 0.0,
        drag: 0.0,
        age: 0.0,
        lifetime: 0.16,
        soft_fade: 0.35,
    });
    let ring_puffs: usize = if is_heavy { 10 } else { 8 };
    for i in 0..ring_puffs {
        let ang = (i as f32 / ring_puffs as f32) * std::f32::consts::TAU + pool.rand_signed() * 0.18;
        let radial = right * ang.cos() + up * ang.sin();
        let p_pos = [
            origin[0] + f64::from((dir * 0.18 + radial * 0.18).x * scale),
            origin[1] + f64::from((dir * 0.18 + radial * 0.18).y * scale),
            origin[2] + f64::from((dir * 0.18 + radial * 0.18).z * scale),
        ];
        let v = radial * ((1.9 + pool.next_rand() * 1.1) * scale)
            + dir * ((1.3 + pool.next_rand() * 0.9) * scale)
            + Vec3::Y * 0.14;
        let warm = 0.66 + pool.next_rand() * 0.18;
        let part = Particle {
            pos_world: p_pos,
            vel: v.to_array(),
            size: (0.16 + pool.next_rand() * 0.08) * scale,
            grow_rate: 0.44 * scale,
            color_hdr: [warm * 1.18, warm * 0.92, warm * 0.70],
            alpha: 0.54,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.10,
            drag: 2.8,
            age: 0.0,
            lifetime: 0.65 + pool.next_rand() * 0.35,
            soft_fade: 0.45,
        };
        pool.push(part);
    }
    // 4. Directional forward ignition sparks exiting the tube + lingering tube smoke wisp.
    let spark_cnt: usize = if is_heavy { 16 } else { 10 };
    for _ in 0..spark_cnt {
        let v = dir * ((9.5 + pool.next_rand() * 9.5) * scale.sqrt())
            + right * (pool.rand_signed() * 2.2 * scale)
            + up * (pool.rand_signed() * 2.2 * scale);
        let part = Particle {
            pos_world: [
                origin[0] + f64::from(dir.x * 0.18 * scale),
                origin[1] + f64::from(dir.y * 0.18 * scale),
                origin[2] + f64::from(dir.z * 0.18 * scale),
            ],
            vel: v.to_array(),
            size: (0.048 + pool.next_rand() * 0.032) * scale.sqrt(),
            grow_rate: 0.0,
            color_hdr: [4.2, 2.45, 0.72],
            alpha: 0.97,
            kind: ParticleKind::Spark,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 9.5,
            drag: 1.15,
            age: 0.0,
            lifetime: 0.22 + pool.next_rand() * 0.22,
            soft_fade: 0.10,
        };
        pool.push(part);
    }
    if pool.bore_wisps.len() < 24 {
        pool.bore_wisps.push(BoreWispEmitter {
            pos_world: origin,
            dir: dir.to_array(),
            remaining_s: 1.9,
            total_s: 1.9,
            accum_s: 0.0,
            is_cannon: true,
        });
    }
    if let Some(lights) = lights {
        lights.push_transient(
            DynamicLightInput::point(
                origin,
                (16.0 * scale).clamp(12.0, 26.0),
                [1.0, 0.68, 0.28],
                (6.2 * scale).clamp(4.5, 10.5),
            ),
            0.14,
        );
    }
}

/// Shared surface-aware ground dust ring + clod/snow/water kickup beneath a directional rocket exhaust cone.
fn spawn_exhaust_ground_disturbance(
    pool: &mut Sector0VfxPool,
    origin: [f64; 3],
    dir: Vec3,
    scale: f32,
    ground_y: f64,
    surface: ImpactSurface,
    puff_count: usize,
    clod_count: usize,
) {
    let (dust_col, clod_col, dust_alpha) = match surface {
        ImpactSurface::Snow => ([0.90, 0.95, 1.02], [0.95, 0.98, 1.04], 0.64),
        ImpactSurface::Water => ([0.66, 0.80, 0.94], [0.72, 0.86, 0.98], 0.56),
        ImpactSurface::WetMud => ([0.20, 0.18, 0.16], [0.14, 0.12, 0.10], 0.64),
        ImpactSurface::StoneConcrete => ([0.48, 0.47, 0.45], [0.38, 0.37, 0.35], 0.58),
        ImpactSurface::Wood => ([0.42, 0.33, 0.22], [0.32, 0.21, 0.11], 0.56),
        ImpactSurface::Metal => ([0.46, 0.48, 0.50], [0.34, 0.36, 0.38], 0.46),
        ImpactSurface::Foliage => ([0.26, 0.34, 0.18], [0.16, 0.34, 0.12], 0.58),
        ImpactSurface::DirtDry => ([0.34, 0.27, 0.19], [0.19, 0.14, 0.09], 0.64),
    };
    let horiz = Vec3::new(dir.x, 0.0, dir.z).normalize_or(Vec3::Z);
    let cx = origin[0] + f64::from(horiz.x * (2.2 * scale));
    let cz = origin[2] + f64::from(horiz.z * (2.2 * scale));

    for i in 0..puff_count {
        let ang = (i as f32 / puff_count.max(1) as f32) * std::f32::consts::TAU
            + pool.rand_signed() * 0.22;
        let out = Vec3::new(ang.cos(), 0.0, ang.sin());
        let vel_h = out * (3.6 + pool.next_rand() * 3.2) * scale + horiz * (4.2 * scale);
        let part = Particle {
            pos_world: [
                cx + f64::from(out.x * 1.15 * scale),
                ground_y + 0.18,
                cz + f64::from(out.z * 1.15 * scale),
            ],
            vel: [vel_h.x, (0.50 + pool.next_rand() * 0.75) * scale.sqrt(), vel_h.z],
            size: (0.36 + pool.next_rand() * 0.20) * scale,
            grow_rate: 0.52 * scale.min(1.15),
            color_hdr: dust_col,
            alpha: dust_alpha * 0.85,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: if surface == ImpactSurface::Water { 1.4 } else { -0.06 },
            drag: 1.75,
            age: 0.0,
            lifetime: 1.4 + pool.next_rand() * 0.9,
            soft_fade: 0.65,
        };
        pool.push(part);
    }

    match surface {
        ImpactSurface::Water => {
            for _ in 0..clod_count {
                let ang = pool.next_rand() * std::f32::consts::TAU;
                let out = Vec3::new(ang.cos(), 0.0, ang.sin());
                let vh = out * (3.2 + pool.next_rand() * 3.0) + horiz * (4.0 * scale);
                let part = Particle {
                    pos_world: [
                        cx + f64::from(out.x * 1.0),
                        ground_y + 0.10,
                        cz + f64::from(out.z * 1.0),
                    ],
                    vel: [vh.x, 3.0 + pool.next_rand() * 3.8, vh.z],
                    size: 0.15 + pool.next_rand() * 0.09,
                    grow_rate: 0.14,
                    color_hdr: [0.72, 0.86, 0.98],
                    alpha: 0.86,
                    kind: ParticleKind::Splash,
                    rot_rad: 0.0,
                    gravity: 10.2,
                    drag: 0.50,
                    age: 0.0,
                    lifetime: 0.58 + pool.next_rand() * 0.32,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
            pool.push(Particle {
                pos_world: [cx, ground_y + 0.04, cz],
                vel: [0.0; 3],
                size: 0.70 * scale,
                grow_rate: 4.0 * scale,
                color_hdr: [0.76, 0.90, 1.0],
                alpha: 0.74,
                kind: ParticleKind::Ripple,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 0.70,
                soft_fade: 0.0,
            });
        }
        ImpactSurface::Snow => {
            for _ in 0..clod_count {
                let ang = pool.next_rand() * std::f32::consts::TAU;
                let out = Vec3::new(ang.cos(), 0.0, ang.sin());
                let vh = out * (3.6 + pool.next_rand() * 3.4) + horiz * (4.6 * scale);
                let part = Particle {
                    pos_world: [
                        cx + f64::from(out.x * 1.0),
                        ground_y + 0.12,
                        cz + f64::from(out.z * 1.0),
                    ],
                    vel: [vh.x, 2.5 + pool.next_rand() * 3.4, vh.z],
                    size: 0.036 + pool.next_rand() * 0.024,
                    grow_rate: 0.0,
                    color_hdr: [0.95, 0.98, 1.04],
                    alpha: 0.92,
                    kind: ParticleKind::Snow,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 4.5,
                    drag: 1.05,
                    age: 0.0,
                    lifetime: 0.95 + pool.next_rand() * 0.55,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
        }
        _ => {
            for _ in 0..clod_count {
                let ang = pool.next_rand() * std::f32::consts::TAU;
                let out = Vec3::new(ang.cos(), 0.0, ang.sin());
                let vh = out * (3.2 + pool.next_rand() * 3.6) + horiz * (5.2 * scale);
                let part = Particle {
                    pos_world: [
                        cx + f64::from(out.x * 1.0 * scale),
                        ground_y + 0.14,
                        cz + f64::from(out.z * 1.0 * scale),
                    ],
                    vel: [vh.x, 2.4 + pool.next_rand() * 4.2, vh.z],
                    size: 0.072 + pool.next_rand() * 0.052,
                    grow_rate: 0.0,
                    color_hdr: clod_col,
                    alpha: 1.0,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: 16.0,
                    drag: 0.28,
                    age: 0.0,
                    lifetime: 0.95 + pool.next_rand() * 0.65,
                    soft_fade: 0.0,
                };
                pool.push(part);
            }
        }
    }
}

/// Spawns a true rearward directional MLRS backblast danger cone behind a firing rocket pod:
/// fierce incandescent flame core, dense rolling gray-brown propellant smoke, hot flying embers,
/// kicked-up dirt clods & ground dust ring, and intense orange dynamic flash light.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_backblast_cone(
    pool: &mut Sector0VfxPool,
    origin: [f64; 3],
    dir_raw: [f32; 3],
    length_m: f32,
    half_angle_deg: f32,
    intensity: f32,
    ground: Option<(f64, ImpactSurface)>,
    lights: Option<&mut Sector0DynamicLights>,
) {
    if !origin.iter().all(|v| v.is_finite()) {
        return;
    }
    let dir = if dir_raw.iter().all(|v| v.is_finite()) {
        Vec3::from_array(dir_raw).normalize_or(Vec3::Z)
    } else {
        Vec3::Z
    };
    let cone_len = if length_m.is_finite() {
        length_m.clamp(6.0, 24.0)
    } else {
        12.0
    };
    let half_deg = if half_angle_deg.is_finite() {
        half_angle_deg.clamp(12.0, 42.0)
    } else {
        26.0
    };
    let inten = if intensity.is_finite() {
        intensity.clamp(0.4, 1.8)
    } else {
        1.0
    };
    let tan_half = half_deg.to_radians().tan();
    let scale = (cone_len / 12.0).clamp(0.78, 1.60) * inten.sqrt();
    let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let right = dir.cross(up_ref).normalize_or(Vec3::X);
    let up = right.cross(dir).normalize_or(Vec3::Y);

    // 1. Fierce incandescent directional flame core shooting rearward down the cone.
    for j in 0..3 {
        let off_m = (0.65 + j as f32 * 0.92) * scale;
        let jitter = (right * pool.rand_signed() + up * pool.rand_signed()) * (0.14 * off_m);
        let j_pos = [
            origin[0] + f64::from(dir.x * off_m + jitter.x),
            origin[1] + f64::from(dir.y * off_m + jitter.y),
            origin[2] + f64::from(dir.z * off_m + jitter.z),
        ];
        let jet_col = if j == 0 {
            [4.1, 2.35, 0.68]
        } else if j == 1 {
            [3.3, 1.50, 0.34]
        } else {
            [2.6, 1.05, 0.22]
        };
        let rot = pool.next_rand() * std::f32::consts::TAU;
        let jet_life = 0.14 + j as f32 * 0.045;
        pool.push(Particle {
            pos_world: j_pos,
            vel: (dir * ((2.6 + j as f32 * 0.65) * scale)).to_array(),
            size: (0.34 + j as f32 * 0.08) * scale,
            grow_rate: 0.95 * scale,
            color_hdr: jet_col,
            alpha: 0.95 - j as f32 * 0.08,
            kind: ParticleKind::FlameJet,
            rot_rad: rot,
            gravity: 0.0,
            drag: 2.3,
            age: jet_life * 0.18,
            lifetime: jet_life,
            soft_fade: 0.42,
        });
    }
    for i in 0..6 {
        let frac = (i as f32 + 0.3) / 6.0;
        let dist = (0.35 + frac * 3.4) * scale;
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let rad = dist * tan_half * 0.42 * pool.next_rand();
        let lat = right * (ang.cos() * rad) + up * (ang.sin() * rad);
        let spd = (7.0 + pool.next_rand() * 6.5) * scale;
        let v = dir * spd + (right * ang.cos() + up * ang.sin()) * (spd * tan_half * 0.32);
        let rot = pool.next_rand() * std::f32::consts::TAU;
        let fb_life = 0.19 + pool.next_rand() * 0.14;
        let p = Particle {
            pos_world: [
                origin[0] + f64::from(dir.x * dist + lat.x),
                origin[1] + f64::from(dir.y * dist + lat.y),
                origin[2] + f64::from(dir.z * dist + lat.z),
            ],
            vel: v.to_array(),
            size: (0.36 + frac * 0.36 + pool.next_rand() * 0.14) * scale,
            grow_rate: 1.75 * scale,
            color_hdr: if i < 2 {
                [3.6, 1.85, 0.42]
            } else {
                [2.65, 1.05, 0.22]
            },
            alpha: 0.92,
            kind: ParticleKind::Fireball,
            rot_rad: rot,
            gravity: -0.45,
            drag: 3.1,
            age: fb_life * 0.18,
            lifetime: fb_life,
            soft_fade: 0.55,
        };
        pool.push(p);
    }

    // 2. Dense rolling gray-brown propellant smoke cone filling the danger sector.
    let smoke_cnt = ((20.0 * scale).round() as usize).clamp(16, 28);
    for i in 0..smoke_cnt {
        let frac = (i as f32 + pool.next_rand() * 0.5) / smoke_cnt as f32;
        let dist = 0.45 + frac * cone_len * 0.55;
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let rad = dist * tan_half * (0.18 + pool.next_rand() * 0.65);
        let lat = right * (ang.cos() * rad) + up * (ang.sin() * rad);
        let spd = (9.5 + (1.0 - frac * 0.45) * 9.0 + pool.next_rand() * 4.5) * scale.sqrt();
        let spread_v = (right * ang.cos() + up * ang.sin()) * (spd * tan_half * 0.45);
        let warm_near = (1.0 - frac * 2.2).clamp(0.0, 1.0);
        let base = 0.32 + pool.next_rand() * 0.18;
        let col = [
            base * 1.12 + warm_near * 0.85,
            base * 1.02 + warm_near * 0.28,
            base * 0.90 + warm_near * 0.05,
        ];
        let part = Particle {
            pos_world: [
                origin[0] + f64::from(dir.x * dist + lat.x),
                origin[1] + f64::from(dir.y * dist + lat.y),
                origin[2] + f64::from(dir.z * dist + lat.z),
            ],
            vel: (dir * spd + spread_v + Vec3::Y * 0.12).to_array(),
            size: (0.28 + frac * 0.34 + pool.next_rand() * 0.14) * scale,
            grow_rate: 0.42 + frac * 0.18,
            color_hdr: col,
            alpha: (0.52 + pool.next_rand() * 0.12).clamp(0.48, 0.66),
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.06,
            drag: 2.05,
            age: 0.0,
            lifetime: 1.4 + pool.next_rand() * 0.8,
            soft_fade: 0.62,
        };
        pool.push(part);
    }

    // 3. Hot flying embers & propellant sparks streaking rearward down the cone.
    let spark_cnt = ((20.0 * scale).round() as usize).clamp(16, 30);
    for _ in 0..spark_cnt {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let spread_r = pool.next_rand().sqrt() * tan_half * 0.85;
        let spd = (13.0 + pool.next_rand() * 16.0) * scale.sqrt();
        let v = (dir + (right * ang.cos() + up * ang.sin()) * spread_r).normalize_or(dir) * spd
            + Vec3::Y * (pool.rand_signed() * 1.4);
        let part = Particle {
            pos_world: [
                origin[0] + f64::from(dir.x * 0.35),
                origin[1] + f64::from(dir.y * 0.35),
                origin[2] + f64::from(dir.z * 0.35),
            ],
            vel: v.to_array(),
            size: 0.055 + pool.next_rand() * 0.042,
            grow_rate: 0.0,
            color_hdr: [4.1, 2.35, 0.66],
            alpha: 0.97,
            kind: ParticleKind::Spark,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 9.5,
            drag: 0.72,
            age: 0.0,
            lifetime: 0.34 + pool.next_rand() * 0.62,
            soft_fade: 0.12,
        };
        pool.push(part);
    }

    // 4. Kicked-up dirt clods & rolling ground dust ring beneath the backblast jet.
    let (ground_y, surface) = ground.unwrap_or((origin[1] - 1.9, ImpactSurface::DirtDry));
    let dust_n = ((13.0 * scale).round() as usize).clamp(10, 18);
    let clod_n = ((11.0 * scale).round() as usize).clamp(8, 16);
    spawn_exhaust_ground_disturbance(pool, origin, dir, scale, ground_y, surface, dust_n, clod_n);

    // 5. Brief intense orange dynamic flash light + warm afterglow behind the pod.
    if let Some(lights) = lights {
        lights.push_transient(
            DynamicLightInput::point(
                [
                    origin[0] + f64::from(dir.x * 1.3 * scale),
                    origin[1] + f64::from(dir.y * 1.3 * scale),
                    origin[2] + f64::from(dir.z * 1.3 * scale),
                ],
                (26.0 * scale).clamp(18.0, 46.0),
                [1.0, 0.62, 0.22],
                (13.5 * scale).clamp(8.5, 22.0),
            ),
            0.16,
        );
        lights.push_transient(
            DynamicLightInput::point(
                [
                    origin[0] + f64::from(dir.x * 2.8 * scale),
                    origin[1] + f64::from(dir.y * 2.8 * scale),
                    origin[2] + f64::from(dir.z * 2.8 * scale),
                ],
                (20.0 * scale).clamp(14.0, 36.0),
                [1.0, 0.48, 0.14],
                (5.8 * scale).clamp(3.8, 10.5),
            ),
            0.34,
        );
    }
}

/// Spawns Shahed-136 solid-rocket RATO rail launch VFX (`BLAST_SOURCE_RATO_LAUNCH`):
/// intense white-gold flame jet, dense bright white-gray rearward propellant smoke & ground dust
/// plume erupting from the rail backblast nozzle, hot sparks, and warm orange dynamic flash light.
pub(crate) fn spawn_rato_launch_vfx(
    pool: &mut Sector0VfxPool,
    origin: [f64; 3],
    dir_raw: [f32; 3],
    ground: Option<(f64, ImpactSurface)>,
    lights: Option<&mut Sector0DynamicLights>,
) {
    if !origin.iter().all(|v| v.is_finite()) {
        return;
    }
    let dir = if dir_raw.iter().all(|v| v.is_finite()) {
        Vec3::from_array(dir_raw).normalize_or(Vec3::Z)
    } else {
        Vec3::Z
    };
    let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let right = dir.cross(up_ref).normalize_or(Vec3::X);
    let up = right.cross(dir).normalize_or(Vec3::Y);
    let tan_half = 26.0_f32.to_radians().tan();

    // 1. Bright white-gold solid-rocket RATO flame jet core.
    for j in 0..3 {
        let off = 0.55 + j as f32 * 0.85;
        let rot = pool.next_rand() * std::f32::consts::TAU;
        pool.push(Particle {
            pos_world: [
                origin[0] + f64::from(dir.x * off),
                origin[1] + f64::from(dir.y * off),
                origin[2] + f64::from(dir.z * off),
            ],
            vel: (dir * (3.0 + j as f32 * 0.55)).to_array(),
            size: 0.36 + j as f32 * 0.08,
            grow_rate: 0.95,
            color_hdr: if j == 0 {
                [4.8, 3.05, 1.05]
            } else {
                [3.6, 1.68, 0.38]
            },
            alpha: 0.96,
            kind: ParticleKind::FlameJet,
            rot_rad: rot,
            gravity: 0.0,
            drag: 2.1,
            age: 0.0,
            lifetime: 0.22 + j as f32 * 0.05,
            soft_fade: 0.40,
        });
    }
    for i in 0..5 {
        let dist = 0.30 + i as f32 * 0.62;
        let rot = pool.next_rand() * std::f32::consts::TAU;
        let lat = (right * pool.rand_signed() + up * pool.rand_signed()) * (0.28 * dist);
        let p = Particle {
            pos_world: [
                origin[0] + f64::from(dir.x * dist + lat.x),
                origin[1] + f64::from(dir.y * dist + lat.y),
                origin[2] + f64::from(dir.z * dist + lat.z),
            ],
            vel: (dir * (8.5 + pool.next_rand() * 5.0) + lat * 1.4).to_array(),
            size: 0.38 + i as f32 * 0.12,
            grow_rate: 1.65,
            color_hdr: if i < 2 {
                [4.2, 2.45, 0.72]
            } else {
                [3.1, 1.32, 0.28]
            },
            alpha: 0.94,
            kind: ParticleKind::Fireball,
            rot_rad: rot,
            gravity: -0.35,
            drag: 2.7,
            age: 0.0,
            lifetime: 0.24 + pool.next_rand() * 0.14,
            soft_fade: 0.52,
        };
        pool.push(p);
    }

    // 2. Dense rearward solid-propellant smoke plume (bright white-gray core with warm nozzle glow).
    for i in 0..22 {
        let frac = (i as f32 + pool.next_rand() * 0.5) / 22.0;
        let dist = 0.40 + frac * 6.2;
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let rad = dist * tan_half * (0.16 + pool.next_rand() * 0.62);
        let lat = right * (ang.cos() * rad) + up * (ang.sin() * rad);
        let spd = 10.5 + (1.0 - frac * 0.45) * 7.5 + pool.next_rand() * 3.8;
        let spread_v = (right * ang.cos() + up * ang.sin()) * (spd * tan_half * 0.40);
        let warm = (1.0 - frac * 2.6).clamp(0.0, 1.0);
        let shade = 0.72 + pool.next_rand() * 0.16;
        let part = Particle {
            pos_world: [
                origin[0] + f64::from(dir.x * dist + lat.x),
                origin[1] + f64::from(dir.y * dist + lat.y),
                origin[2] + f64::from(dir.z * dist + lat.z),
            ],
            vel: (dir * spd + spread_v + Vec3::Y * 0.55).to_array(),
            size: 0.36 + frac * 0.46 + pool.next_rand() * 0.18,
            grow_rate: 1.15,
            color_hdr: [
                (shade + warm * 0.65).min(1.45),
                (shade * 0.98 + warm * 0.22).min(1.15),
                (shade * 0.94).min(1.0),
            ],
            alpha: 0.78,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.24,
            drag: 1.85,
            age: 0.0,
            lifetime: 2.8 + pool.next_rand() * 2.4,
            soft_fade: 0.65,
        };
        pool.push(part);
    }

    // 3. Solid-rocket propellant sparks + ground dust/clod kickup.
    for _ in 0..20 {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let spread_r = pool.next_rand().sqrt() * tan_half * 0.80;
        let spd = 14.0 + pool.next_rand() * 14.0;
        let v = (dir + (right * ang.cos() + up * ang.sin()) * spread_r).normalize_or(dir) * spd;
        let part = Particle {
            pos_world: origin,
            vel: v.to_array(),
            size: 0.052 + pool.next_rand() * 0.036,
            grow_rate: 0.0,
            color_hdr: [4.4, 2.75, 0.85],
            alpha: 0.97,
            kind: ParticleKind::Spark,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 9.0,
            drag: 0.75,
            age: 0.0,
            lifetime: 0.36 + pool.next_rand() * 0.54,
            soft_fade: 0.10,
        };
        pool.push(part);
    }
    let (ground_y, surface) = ground.unwrap_or((origin[1] - 0.55, ImpactSurface::DirtDry));
    spawn_exhaust_ground_disturbance(pool, origin, dir, 1.05, ground_y, surface, 12, 10);

    // 4. Warm orange dynamic RATO ignition light.
    if let Some(lights) = lights {
        lights.push_transient(
            DynamicLightInput::point(
                [
                    origin[0] + f64::from(dir.x * 1.1),
                    origin[1] + f64::from(dir.y * 1.1) + 0.35,
                    origin[2] + f64::from(dir.z * 1.1),
                ],
                30.0,
                [1.0, 0.66, 0.24],
                15.0,
            ),
            0.24,
        );
        lights.push_transient(
            DynamicLightInput::point(
                [
                    origin[0] + f64::from(dir.x * 2.4),
                    origin[1] + f64::from(dir.y * 2.4) + 0.30,
                    origin[2] + f64::from(dir.z * 2.4),
                ],
                22.0,
                [1.0, 0.50, 0.16],
                6.8,
            ),
            0.42,
        );
    }
}

/// Emits a rich ballistic armor-spark shower (both fast sparks and voxel-bouncing `RicochetSpark`s)
/// when heavy rockets or cannon shells strike an armored vehicle hull/turret.
pub(crate) fn spawn_armor_spark_shower(
    pool: &mut Sector0VfxPool,
    pos: [f64; 3],
    normal_raw: [f32; 3],
    caliber_mm: f32,
    tnt_eq_kg: f32,
) {
    if !pos.iter().all(|v| v.is_finite()) {
        return;
    }
    let n = if normal_raw.iter().all(|v| v.is_finite()) {
        Vec3::from_array(normal_raw).normalize_or(Vec3::Y)
    } else {
        Vec3::Y
    };
    let up_ref = if n.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let t1 = n.cross(up_ref).normalize_or(Vec3::X);
    let t2 = n.cross(t1).normalize_or(Vec3::Z);
    let cal_s = if caliber_mm.is_finite() {
        (caliber_mm / 120.0).clamp(0.70, 1.85)
    } else {
        1.0
    };
    let tnt_s = if tnt_eq_kg.is_finite() && tnt_eq_kg > 0.0 {
        (1.0 + tnt_eq_kg * 0.045).clamp(1.0, 1.75)
    } else {
        1.0
    };
    let scale = (cal_s * tnt_s).clamp(0.80, 2.20);
    let spark_cnt = ((18.0 * scale).round() as usize).clamp(14, 38);
    let ricochet_cnt = ((10.0 * scale).round() as usize).clamp(8, 22);

    for _ in 0..spark_cnt {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let lat_f = 0.25 + pool.next_rand() * 0.95;
        let out = (n * (0.55 + pool.next_rand() * 0.85)
            + (t1 * ang.cos() + t2 * ang.sin()) * lat_f)
            .normalize_or(n);
        let spd = (7.5 + pool.next_rand() * 14.5) * scale.sqrt();
        let part = Particle {
            pos_world: pos,
            vel: [out.x * spd, out.y * spd + 1.8, out.z * spd],
            size: (0.048 + pool.next_rand() * 0.044) * scale.sqrt(),
            grow_rate: 0.0,
            color_hdr: [4.8, 3.15, 1.25],
            alpha: 0.98,
            kind: ParticleKind::Spark,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: 12.0,
            drag: 0.55,
            age: 0.0,
            lifetime: 0.28 + pool.next_rand() * 0.42,
            soft_fade: 0.12,
        };
        pool.push(part);
    }

    for _ in 0..ricochet_cnt {
        let ang = pool.next_rand() * std::f32::consts::TAU;
        let lat_f = 0.35 + pool.next_rand() * 1.15;
        let out = (n * (0.45 + pool.next_rand() * 0.75)
            + (t1 * ang.cos() + t2 * ang.sin()) * lat_f)
            .normalize_or(n);
        let spd = (9.0 + pool.next_rand() * 15.0) * scale.sqrt();
        let spark = explosion::RicochetSpark {
            pos_world: [
                pos[0] + f64::from(n.x * 0.12),
                pos[1] + f64::from(n.y * 0.12),
                pos[2] + f64::from(n.z * 0.12),
            ],
            vel: [out.x * spd, out.y * spd + 2.4, out.z * spd],
            size: (0.075 + pool.next_rand() * 0.055) * scale.sqrt(),
            color_hdr: [5.0, 3.35, 1.40],
            alpha: 0.98,
            gravity: 13.5,
            drag: 0.40,
            age: 0.0,
            lifetime: 0.55 + pool.next_rand() * 0.95,
            bounces_left: 2,
        };
        pool.push_ricochet_spark(spark);
    }
}

/// Emits velocity-aligned pixel HDR tracers for live server vehicle projectiles,
/// and continuous incandescent rocket nozzle flame plumes for actively burning MLRS rockets.
pub(crate) fn emit_vehicle_tracers(ws: &Sector0ClientWorldState, out: &mut Vec<Particle>) {
    for p in ws.projectiles.values() {
        if !p.pos.iter().all(|v| v.is_finite()) || !p.vel.iter().all(|v| v.is_finite()) {
            continue;
        }
        let v = Vec3::from_array(p.vel);
        let speed = v.length();
        let dir = if speed > 1e-3 { v / speed } else { Vec3::NEG_Z };
        if p.motor_burn_s > 0.0 {
            if p.age_s < p.motor_burn_s {
                let himars_scale = if p.caliber_mm >= 200.0 { 1.45 } else { 1.0 };
                let traveled = (speed * p.age_s).max(0.0);
                let nozzle_back = (if p.caliber_mm >= 200.0 { 1.45_f32 } else { 1.05_f32 })
                    .min((traveled * 0.55).max(0.25));
                let nozzle_pos = [
                    p.pos[0] - f64::from(dir.x * nozzle_back),
                    p.pos[1] - f64::from(dir.y * nozzle_back),
                    p.pos[2] - f64::from(dir.z * nozzle_back),
                ];
                let flicker = 0.92 + 0.14 * (p.age_s * 54.0 + p.projectile_id as f32 * 1.7).sin();
                // White-gold incandescent nozzle core attached directly to the rocket motor throat.
                // `age: 0.22` (age_01 = 0.22) sits past the 0.14 fade-in ramp so 1-frame emitters never discard.
                out.push(Particle {
                    pos_world: nozzle_pos,
                    vel: (-dir * (0.25 * himars_scale)).to_array(),
                    size: 0.28 * himars_scale * flicker,
                    grow_rate: 0.0,
                    color_hdr: [5.4, 3.35, 1.18],
                    alpha: 0.98,
                    kind: ParticleKind::Fireball,
                    rot_rad: p.age_s * 14.0,
                    gravity: 0.0,
                    drag: 0.0,
                    age: 0.22,
                    lifetime: 1.0,
                    soft_fade: 0.14,
                });
                // Directional incandescent exhaust plume streaming rearward from the nozzle.
                let plume_half = (1.15 * himars_scale * flicker).clamp(0.45, 2.4);
                out.push(Particle {
                    pos_world: [
                        nozzle_pos[0] - f64::from(dir.x * plume_half * 0.65),
                        nozzle_pos[1] - f64::from(dir.y * plume_half * 0.65),
                        nozzle_pos[2] - f64::from(dir.z * plume_half * 0.65),
                    ],
                    vel: (-dir * plume_half).to_array(),
                    size: 0.24 * himars_scale * flicker,
                    grow_rate: 0.0,
                    color_hdr: [3.9, 1.78, 0.38],
                    alpha: 0.95,
                    kind: ParticleKind::FlameJet,
                    rot_rad: (p.projectile_id as f32) * 1.618,
                    gravity: 0.0,
                    drag: 0.0,
                    age: 0.22,
                    lifetime: 1.0,
                    soft_fade: 0.18,
                });
            }
            // Burnt-out rockets coast with a thin smoke contrail only — never a static cannon tracer oval.
            continue;
        }
        // 152/155 mm artillery shells fly at 54..240 m/s with a visible 1.13 m 3D shell mesh:
        // emit a compact base-bleed glow strictly BEHIND the tail instead of a 6.8 m tank laser rod
        // protruding 3.4 m ahead of the nose.
        if p.caliber_mm >= 140.0 {
            let traveled = speed * p.age_s;
            let half_len = (0.45 + speed * 0.0045).clamp(0.45, 1.25).min((traveled * 0.40).max(0.28));
            let tail_shift = half_len + 0.55;
            out.push(Particle {
                pos_world: [
                    p.pos[0] - f64::from(dir.x * tail_shift),
                    p.pos[1] - f64::from(dir.y * tail_shift),
                    p.pos[2] - f64::from(dir.z * tail_shift),
                ],
                vel: (dir * half_len).to_array(),
                size: 0.082,
                grow_rate: 0.0,
                color_hdr: [5.6, 3.0, 0.85],
                alpha: 0.82,
                kind: ParticleKind::Tracer,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                soft_fade: 0.14,
            });
            continue;
        }
        let (base_half_len, size, color): (f32, f32, [f32; 3]) = if p.caliber_mm >= 115.0 {
            (3.4, 0.145, [9.5, 5.2, 1.55])
        } else if p.caliber_mm >= 30.0 {
            (2.25, 0.085, [8.4, 3.8, 1.0])
        } else if p.caliber_mm >= 11.0 {
            (1.75, 0.062, [8.0, 3.4, 0.85])
        } else {
            (1.40, 0.048, [7.6, 3.2, 0.80])
        };
        // Avoid stretching tracer tail backward through the muzzle on the first frame after launch.
        let traveled = speed * p.age_s;
        let half_len = base_half_len.min((traveled * 0.45).max(0.35));
        out.push(Particle {
            pos_world: p.pos,
            vel: (dir * half_len).to_array(),
            size,
            grow_rate: 0.0,
            color_hdr: color,
            alpha: 0.99,
            kind: ParticleKind::Tracer,
            rot_rad: 0.0,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 1.0,
            soft_fade: 0.14,
        });
    }
}

/// Emits interpolated spiral rocket smoke trails (`0.9..1.3 m` base spacing widened dynamically
/// during >4-rocket salvos, `2.5..3.8 s` life, `1.45x` scaled for 227mm HIMARS), trailing motor
/// sparks, and flying warm-orange dynamic lights during active rocket motor burn, plus light smoke
/// ribbons behind coasting heavy shells and burnt-out rockets.
pub(crate) fn step_projectile_trails(
    pool: &mut Sector0VfxPool,
    ws: &Sector0ClientWorldState,
    accum_s: &mut f32,
    dt: f32,
    mut lights: Option<&mut Sector0DynamicLights>,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    pool.rocket_trail_anchors
        .retain(|id, _| ws.projectiles.contains_key(id));

    let airborne_rockets = ws
        .projectiles
        .values()
        .filter(|p| p.motor_burn_s > 0.0 && p.pos.iter().all(|v| v.is_finite()))
        .count();
    let salvo_spacing_scale = if airborne_rockets > 4 {
        (airborne_rockets as f32 / 4.0).sqrt().clamp(1.0, 2.5)
    } else {
        1.0
    };

    let mut rocket_lights_emitted = 0usize;
    let light_ttl = (dt * 2.2).clamp(0.05, 0.09);

    for p in ws.projectiles.values() {
        if !p.pos.iter().all(|v| v.is_finite()) || !p.prev_pos.iter().all(|v| v.is_finite()) {
            continue;
        }
        let is_burning_rocket = p.motor_burn_s > 0.0 && p.age_s < p.motor_burn_s;
        if !is_burning_rocket {
            // Subtle pale smoke/base-bleed ribbon behind coasting 152/155 mm artillery shells.
            if p.caliber_mm >= 140.0 && p.motor_burn_s <= 0.0 && p.age_s > 0.05 {
                let v = Vec3::from_array(p.vel);
                let speed = v.length();
                let dir = if speed > 1e-3 { v / speed } else { Vec3::NEG_Z };
                let (mut anchor, mut rem_dist, spiral_phase) = pool
                    .rocket_trail_anchors
                    .get(&p.projectile_id)
                    .copied()
                    .unwrap_or((p.prev_pos, 0.0, 0.0));
                let dx = p.pos[0] - anchor[0];
                let dy = p.pos[1] - anchor[1];
                let dz = p.pos[2] - anchor[2];
                let seg_len = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
                if !seg_len.is_finite() || seg_len > 90.0 {
                    anchor = p.prev_pos;
                    rem_dist = 0.0;
                }
                let dx = p.pos[0] - anchor[0];
                let dy = p.pos[1] - anchor[1];
                let dz = p.pos[2] - anchor[2];
                let seg_len = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
                if seg_len.is_finite() && seg_len > 1e-3 {
                    let mut cursor = -rem_dist;
                    let mut spawned = 0usize;
                    while spawned < 8 {
                        let step_m = 2.4 + pool.next_rand() * 0.9;
                        let next_d = cursor + step_m;
                        if next_d > seg_len {
                            rem_dist = (seg_len - cursor).max(0.0);
                            break;
                        }
                        cursor = next_d;
                        spawned += 1;
                        let t = f64::from((cursor / seg_len).clamp(0.0, 1.0));
                        let shade = 0.82 + pool.next_rand() * 0.10;
                        let puff_size = 0.22 + pool.next_rand() * 0.10;
                        let puff_rot = pool.next_rand() * std::f32::consts::TAU;
                        let puff_life = 0.85 + pool.next_rand() * 0.35;
                        pool.push(Particle {
                            pos_world: [
                                anchor[0] + dx * t - f64::from(dir.x * 0.70),
                                anchor[1] + dy * t - f64::from(dir.y * 0.70),
                                anchor[2] + dz * t - f64::from(dir.z * 0.70),
                            ],
                            vel: (-dir * 0.8 + Vec3::Y * 0.18).to_array(),
                            size: puff_size,
                            grow_rate: 0.18,
                            color_hdr: [shade, shade * 0.98, shade * 0.94],
                            alpha: 0.24,
                            kind: ParticleKind::Smoke,
                            rot_rad: puff_rot,
                            gravity: 0.0,
                            drag: 1.4,
                            age: 0.0,
                            lifetime: puff_life,
                            soft_fade: 0.22,
                        });
                    }
                    pool.rocket_trail_anchors
                        .insert(p.projectile_id, (p.pos, rem_dist, spiral_phase));
                }
            }
            continue;
        }
        let v = Vec3::from_array(p.vel);
        let speed = v.length();
        let dir = if speed > 1e-3 { v / speed } else { Vec3::NEG_Z };
        let is_himars = p.caliber_mm >= 200.0;
        let scale = if is_himars { 1.45 } else { 1.0 };
        let spin_rate = if is_himars { 8.0_f32 } else { 12.0_f32 };
        let up_ref = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
        let right = dir.cross(up_ref).normalize_or(Vec3::X);
        let up = right.cross(dir).normalize_or(Vec3::Y);

        let nozzle_back = (if is_himars { 1.45_f32 } else { 1.05_f32 }).min((speed * p.age_s * 0.55).max(0.25));
        let nozzle_pos = [
            p.pos[0] - f64::from(dir.x * nozzle_back),
            p.pos[1] - f64::from(dir.y * nozzle_back),
            p.pos[2] - f64::from(dir.z * nozzle_back),
        ];

        // Flying warm-orange dynamic light moving smoothly with the burning rocket.
        if rocket_lights_emitted < 16
            && let Some(l) = lights.as_deref_mut()
        {
            l.push_transient(
                DynamicLightInput::point(
                    nozzle_pos,
                    if is_himars { 30.0 } else { 22.0 },
                    [1.0, 0.60, 0.20],
                    if is_himars { 10.5 } else { 7.5 },
                ),
                light_ttl,
            );
            rocket_lights_emitted += 1;
        }

        // Interpolated spiral smoke ribbon between previous recorded anchor (or `p.prev_pos`) and `p.pos`.
        let (mut anchor, mut rem_dist, mut spiral_phase) = pool
            .rocket_trail_anchors
            .get(&p.projectile_id)
            .copied()
            .unwrap_or((p.prev_pos, 0.0, (p.projectile_id as f32) * 1.618));

        let dx = p.pos[0] - anchor[0];
        let dy = p.pos[1] - anchor[1];
        let dz = p.pos[2] - anchor[2];
        let seg_len = (dx * dx + dy * dy + dz * dz).sqrt() as f32;

        if !seg_len.is_finite() || seg_len > 90.0 {
            anchor = p.prev_pos;
            rem_dist = 0.0;
        }

        let dx = p.pos[0] - anchor[0];
        let dy = p.pos[1] - anchor[1];
        let dz = p.pos[2] - anchor[2];
        let seg_len = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
        if seg_len.is_finite() && seg_len > 1e-3 {
            let mut cursor = -rem_dist;
            let mut spawned = 0usize;
            while spawned < 18 {
                let step_m = (0.9 + pool.next_rand() * 0.4) * salvo_spacing_scale;
                let next_d = cursor + step_m;
                if next_d > seg_len {
                    rem_dist = (seg_len - cursor).max(0.0);
                    break;
                }
                cursor = next_d;
                spawned += 1;
                let t = f64::from((cursor / seg_len).clamp(0.0, 1.0));
                spiral_phase = (spiral_phase + step_m * (0.48 + spin_rate * 0.045)) % std::f32::consts::TAU;
                let radial = right * spiral_phase.cos() + up * spiral_phase.sin();
                let tangent = right * (-spiral_phase.sin()) + up * spiral_phase.cos();
                let spiral_r = 0.14 * scale;
                let base_pos = [
                    anchor[0] + dx * t - f64::from(dir.x * nozzle_back * 0.65)
                        + f64::from(radial.x * spiral_r),
                    anchor[1] + dy * t - f64::from(dir.y * nozzle_back * 0.65)
                        + f64::from(radial.y * spiral_r),
                    anchor[2] + dz * t - f64::from(dir.z * nozzle_back * 0.65)
                        + f64::from(radial.z * spiral_r),
                ];
                let shade = 0.78 + pool.next_rand() * 0.12;
                let puff_vel = tangent * (0.42 * scale)
                    + radial * (0.35 * scale)
                    - dir * (1.25 * scale)
                    + Vec3::Y * (0.28 + pool.next_rand() * 0.25);
                let puff = Particle {
                    pos_world: base_pos,
                    vel: puff_vel.to_array(),
                    size: (0.30 + pool.next_rand() * 0.14) * scale,
                    grow_rate: 0.22 + pool.next_rand() * 0.10,
                    color_hdr: [shade * 1.02, shade * 0.98, shade * 0.92],
                    alpha: 0.45 + pool.next_rand() * 0.15,
                    kind: ParticleKind::Smoke,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.14,
                    drag: 1.65,
                    age: 0.0,
                    lifetime: 2.5 + pool.next_rand() * 1.3,
                    soft_fade: 0.55,
                };
                pool.push(puff);

                // Trailing glowing motor sparks ejected rearward off the burning propellant stream.
                if pool.next_rand() < 0.48 {
                    let s_vel = -dir * (4.5 + pool.next_rand() * 6.5)
                        + radial * (1.1 + pool.next_rand() * 1.6) * scale
                        + tangent * (pool.rand_signed() * 1.2);
                    let spark = Particle {
                        pos_world: base_pos,
                        vel: s_vel.to_array(),
                        size: (0.042 + pool.next_rand() * 0.028) * scale.sqrt(),
                        grow_rate: 0.0,
                        color_hdr: [3.95, 2.25, 0.62],
                        alpha: 0.96,
                        kind: ParticleKind::Spark,
                        rot_rad: pool.next_rand() * std::f32::consts::TAU,
                        gravity: 8.5,
                        drag: 1.05,
                        age: 0.0,
                        lifetime: 0.24 + pool.next_rand() * 0.28,
                        soft_fade: 0.08,
                    };
                    pool.push(spark);
                }
            }
            if spawned >= 18 {
                rem_dist = 0.0;
            }
        }
        pool.rocket_trail_anchors
            .insert(p.projectile_id, (p.pos, rem_dist, spiral_phase));
    }

    // Light periodic smoke ribbon behind coasting heavy cannon shells and burned-out rockets.
    *accum_s += dt;
    if *accum_s < 0.028 {
        return;
    }
    *accum_s %= 0.028;
    for p in ws.projectiles.values() {
        if p.caliber_mm < 35.0 || !p.pos.iter().all(|v| v.is_finite()) {
            continue;
        }
        let is_burning_rocket = p.motor_burn_s > 0.0 && p.age_s < p.motor_burn_s;
        if is_burning_rocket {
            continue;
        }
        let is_coasting_rocket = p.motor_burn_s > 0.0;
        let shade = if is_coasting_rocket { 0.64 } else { 0.56 };
        let part = Particle {
            pos_world: p.pos,
            vel: [
                pool.rand_signed() * 0.25,
                0.22 + pool.next_rand() * 0.20,
                pool.rand_signed() * 0.25,
            ],
            size: if is_coasting_rocket { 0.16 } else { 0.11 },
            grow_rate: if is_coasting_rocket { 0.26 } else { 0.28 },
            color_hdr: [shade, shade * 0.98, shade * 0.94],
            alpha: if is_coasting_rocket { 0.40 } else { 0.28 },
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.15,
            drag: 2.0,
            age: 0.0,
            lifetime: if is_coasting_rocket { 1.35 } else { 0.85 },
            soft_fade: 0.45,
        };
        pool.push(part);
    }
}

/// Emits a continuous hot glowing rocket tail flame, bright interpolated solid-propellant smoke
/// trail, sparks, and flying warm-orange light behind live Shahed UAVs in `UavFlightPhase::RatoBoost`.
pub(crate) fn step_uav_rato_trails(
    pool: &mut Sector0VfxPool,
    ws: &Sector0ClientWorldState,
    dt: f32,
    mut lights: Option<&mut Sector0DynamicLights>,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    pool.uav_rato_anchors.retain(|id, _| {
        ws.uavs
            .get(id)
            .is_some_and(|u| u.flight_phase == UavFlightPhase::RatoBoost)
    });

    let flame_life = (dt * 2.2).clamp(0.045, 0.085);
    for u in ws.uavs.values() {
        if u.flight_phase != UavFlightPhase::RatoBoost {
            continue;
        }
        let pose = u.render_pose();
        if !pose.pos.is_finite() {
            continue;
        }
        // Shahed-136 RATO booster mounts under the tail (`+Z` rear, `-Y` ventral).
        let rear_dir = (pose.body * Vec3::Z).try_normalize().unwrap_or_else(|| {
            let v = Vec3::from_array(u.vel);
            (-v).normalize_or(Vec3::Z)
        });
        let nozzle_off = pose.body * Vec3::new(0.0, -0.28, 1.35);
        let nozzle = [
            pose.pos.x + f64::from(nozzle_off.x),
            pose.pos.y + f64::from(nozzle_off.y),
            pose.pos.z + f64::from(nozzle_off.z),
        ];
        if !nozzle.iter().all(|v| v.is_finite()) {
            continue;
        }

        // 1. Hot glowing RATO rocket tail flame glued to the booster nozzle.
        let rot = pool.next_rand() * std::f32::consts::TAU;
        let core = Particle {
            pos_world: nozzle,
            vel: (rear_dir * 0.85).to_array(),
            size: 0.28 + pool.next_rand() * 0.06,
            grow_rate: 0.5,
            color_hdr: [5.0, 3.05, 1.05],
            alpha: 0.98,
            kind: ParticleKind::Fireball,
            rot_rad: rot,
            gravity: 0.0,
            drag: 2.0,
            age: 0.0,
            lifetime: flame_life,
            soft_fade: 0.16,
        };
        pool.push(core);
        pool.push(Particle {
            pos_world: [
                nozzle[0] + f64::from(rear_dir.x * 0.65),
                nozzle[1] + f64::from(rear_dir.y * 0.65),
                nozzle[2] + f64::from(rear_dir.z * 0.65),
            ],
            vel: (rear_dir * 1.45).to_array(),
            size: 0.26,
            grow_rate: 0.6,
            color_hdr: [4.1, 1.95, 0.46],
            alpha: 0.95,
            kind: ParticleKind::FlameJet,
            rot_rad: rot,
            gravity: 0.0,
            drag: 2.0,
            age: 0.0,
            lifetime: flame_life,
            soft_fade: 0.18,
        });

        // 2. Flying warm-orange dynamic light illuminating the rail, wings, and nearby ground.
        if let Some(l) = lights.as_deref_mut() {
            l.push_transient(
                DynamicLightInput::point(nozzle, 24.0, [1.0, 0.62, 0.22], 8.0),
                flame_life,
            );
        }

        // 3. Interpolated dense bright solid-rocket boost smoke trail + trailing sparks.
        let (mut anchor, mut rem_dist) = pool
            .uav_rato_anchors
            .get(&u.uav_id)
            .copied()
            .unwrap_or((nozzle, 0.0));
        let dx = nozzle[0] - anchor[0];
        let dy = nozzle[1] - anchor[1];
        let dz = nozzle[2] - anchor[2];
        let seg_len = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
        if !seg_len.is_finite() || seg_len > 40.0 {
            anchor = nozzle;
            rem_dist = 0.0;
        }
        let dx = nozzle[0] - anchor[0];
        let dy = nozzle[1] - anchor[1];
        let dz = nozzle[2] - anchor[2];
        let seg_len = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
        if seg_len.is_finite() && seg_len > 1e-3 {
            let mut cursor = -rem_dist;
            let mut spawned = 0usize;
            while spawned < 12 {
                let step_m = 0.65 + pool.next_rand() * 0.30;
                let next_d = cursor + step_m;
                if next_d > seg_len {
                    rem_dist = (seg_len - cursor).max(0.0);
                    break;
                }
                cursor = next_d;
                spawned += 1;
                let t = f64::from((cursor / seg_len).clamp(0.0, 1.0));
                let p_pos = [
                    anchor[0] + dx * t,
                    anchor[1] + dy * t,
                    anchor[2] + dz * t,
                ];
                let shade = 0.80 + pool.next_rand() * 0.14;
                let puff = Particle {
                    pos_world: p_pos,
                    vel: [
                        rear_dir.x * 2.2 + pool.rand_signed() * 0.45,
                        rear_dir.y * 2.2 + 0.35 + pool.next_rand() * 0.30,
                        rear_dir.z * 2.2 + pool.rand_signed() * 0.45,
                    ],
                    size: 0.28 + pool.next_rand() * 0.12,
                    grow_rate: 0.68,
                    color_hdr: [shade, shade * 0.98, shade * 0.94],
                    alpha: 0.78,
                    kind: ParticleKind::Smoke,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.18,
                    drag: 1.75,
                    age: 0.0,
                    lifetime: 3.8 + pool.next_rand() * 1.8,
                    soft_fade: 0.55,
                };
                pool.push(puff);

                if pool.next_rand() < 0.55 {
                    let spark = Particle {
                        pos_world: p_pos,
                        vel: [
                            rear_dir.x * (6.0 + pool.next_rand() * 5.0) + pool.rand_signed() * 1.2,
                            rear_dir.y * (6.0 + pool.next_rand() * 5.0) + pool.rand_signed() * 1.0,
                            rear_dir.z * (6.0 + pool.next_rand() * 5.0) + pool.rand_signed() * 1.2,
                        ],
                        size: 0.044 + pool.next_rand() * 0.024,
                        grow_rate: 0.0,
                        color_hdr: [4.3, 2.65, 0.80],
                        alpha: 0.96,
                        kind: ParticleKind::Spark,
                        rot_rad: pool.next_rand() * std::f32::consts::TAU,
                        gravity: 8.5,
                        drag: 1.1,
                        age: 0.0,
                        lifetime: 0.22 + pool.next_rand() * 0.22,
                        soft_fade: 0.08,
                    };
                    pool.push(spark);
                }
            }
            if spawned >= 12 {
                rem_dist = 0.0;
            }
        } else {
            // Stationary initial frame on rail: still emit a dense bright puff right at the booster nozzle.
            let shade = 0.84;
            let init_puff = Particle {
                pos_world: nozzle,
                vel: [
                    rear_dir.x * 3.8 + pool.rand_signed() * 0.4,
                    rear_dir.y * 3.8 + 0.35,
                    rear_dir.z * 3.8 + pool.rand_signed() * 0.4,
                ],
                size: 0.30,
                grow_rate: 0.72,
                color_hdr: [shade, shade * 0.98, shade * 0.94],
                alpha: 0.78,
                kind: ParticleKind::Smoke,
                rot_rad: pool.next_rand() * std::f32::consts::TAU,
                gravity: -0.18,
                drag: 1.75,
                age: 0.0,
                lifetime: 4.0,
                soft_fade: 0.55,
            };
            pool.push(init_puff);
        }
        pool.uav_rato_anchors.insert(u.uav_id, (nozzle, rem_dist));
    }
}

/// Emits tumbled 3D metallic shell casings scaled and tinted by real caliber class.
pub(crate) fn emit_shell_casings(phys: &SecondaryPhysicsState, out: &mut Vec<Particle>) {
    for c in phys.casings.iter().take(128) {
        let axis = (c.rot * Vec3::Z).normalize_or(Vec3::X);
        let (col, half_len, radius) = match c.kind {
            CasingKind::Rifle545 => ([0.44, 0.46, 0.28], 0.019, 0.0046),
            CasingKind::Rifle556 => ([0.96, 0.74, 0.24], 0.020, 0.0046),
            CasingKind::Rifle762 => ([0.82, 0.48, 0.22], 0.024, 0.0056),
            CasingKind::Sniper338 => ([1.05, 0.80, 0.26], 0.030, 0.0072),
            CasingKind::Pistol9mm => ([0.94, 0.72, 0.24], 0.011, 0.0044),
            CasingKind::Pistol50Ae => ([1.02, 0.78, 0.26], 0.016, 0.0062),
            CasingKind::Shotgun12g => ([0.82, 0.14, 0.12], 0.028, 0.0085),
            CasingKind::Artillery152 => ([1.08, 0.78, 0.24], 0.24, 0.068),
            CasingKind::Tank120Stub => ([0.95, 0.72, 0.26], 0.14, 0.062),
            CasingKind::Mg127Brass => ([1.02, 0.78, 0.25], 0.050, 0.010),
        };
        out.push(Particle {
            pos_world: [c.pos.x, c.pos.y, c.pos.z],
            vel: (axis * half_len).to_array(),
            size: radius,
            grow_rate: 0.0,
            color_hdr: col,
            alpha: 0.98,
            kind: ParticleKind::VoxelClod,
            rot_rad: 0.0,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 1.0,
            soft_fade: 0.05,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tactical::physics::ClientBullet;
    use glam::DVec3;

    #[test]
    fn low_muzzle_disturbs_only_dry_supported_surface() {
        let mut pool = Sector0VfxPool::default();
        for (height, surface) in [
            (0.23, ImpactSurface::Water),
            (0.80, ImpactSurface::Snow),
            (-0.2, ImpactSurface::DirtDry),
        ] {
            disturb_surface(&mut pool, [0., height, 0.], Vec3::NEG_Z, 0., surface);
        }
        assert!(pool.particles.is_empty());
        disturb_surface(
            &mut pool,
            [0., 0.24, 0.],
            Vec3::NEG_Z,
            0.,
            ImpactSurface::DirtDry,
        );
        assert_eq!(pool.particles.len(), 2);
        assert!(
            pool.particles
                .iter()
                .all(|p| p.pos_world[1] < 0.04 && p.vel[1] > 0.)
        );
    }

    #[test]
    fn suppressor_eliminates_flame_and_world_light_while_dtk_adds_side_jets() {
        let supp = muzzle_fx_spec(0, 3, true);
        assert_eq!(supp.flame_scale, 0.0);
        assert_eq!(supp.light_radius_m, 0.0);
        assert!(supp.gas_alpha > 0.35);

        let dtk = muzzle_fx_spec(2, 1, false);
        assert!(dtk.side_brake_scale > 1.0);
        assert!(dtk.light_radius_m > 8.0);

        let flash = muzzle_fx_spec(1, 2, false);
        let bare = muzzle_fx_spec(1, 0, false);
        assert!(flash.flame_scale < bare.flame_scale);
        assert!(flash.light_radius_m < bare.light_radius_m);
    }

    #[test]
    fn presentation_fx_tracer_starts_at_the_snapshot_and_rejoins_without_moving_the_source() {
        let mut anchors = TracerAnchors::default();
        let origin = DVec3::new(1_000_000.02, 4.0, 0.0);
        let visible = origin + DVec3::X * 0.25;
        anchors.record(7, 0.0, origin, visible);
        assert_eq!(anchors.offset(7, 0.0, 0.0), DVec3::X * 0.25);
        assert_eq!(anchors.offset(8, 0.0, 0.0), DVec3::ZERO);
        let mid = anchors.offset(7, 0.04, 0.04);
        assert!(mid.x > 0.0 && mid.x < 0.25);
        assert_eq!(anchors.offset(7, 0.10, 0.10), DVec3::ZERO);
        assert_eq!(anchors.offset(7, 3.0, 0.01), DVec3::ZERO);
        anchors.record(7, 3.0, origin, DVec3::NAN);
        assert_eq!(anchors.offset(7, 3.0, 0.0), DVec3::ZERO);
        anchors.record(7, 3.1, origin, DVec3::ZERO);
        assert_eq!(anchors.offset(7, 3.1, 0.0), DVec3::ZERO);
    }

    #[test]
    fn presentation_fx_local_echo_keeps_the_original_flash_position() {
        let mut pool = Sector0VfxPool::default();
        let at = [2.4, 3.5, 6.7];
        pool.record_local_muzzle_at(4, 1.0, at);
        assert_eq!(pool.local_muzzle_origin(4, 1.05), Some(at));
        assert!(pool.consume_local_1p_muzzle_vfx(4, 1.05));
        assert_eq!(pool.local_muzzle_origin(4, 1.05), None);
        pool.record_local_muzzle_at(5, 2.0, at);
        assert_eq!(pool.local_muzzle_origin(5, 3.0), None);
    }

    #[test]
    fn tracer_ignites_only_after_ignition_distance_and_ricochet_always_glows() {
        let mut phys = SecondaryPhysicsState::default();
        phys.spawn_bullet(ClientBullet {
            pos: DVec3::new(0.0, 2.0, 3.0),
            prev_pos: DVec3::new(0.0, 2.0, 0.0),
            vel: Vec3::new(0.0, 0.0, 880.0),
            drag_coeff: 0.0015,
            tracer_rgb: Some([1.9, 7.1, 3.0]),
            tracer_ignition_m: 12.0,
            dist_traveled_m: 3.0,
            supersonic: true,
            caliber_mm: 5.45,
            shooter_entity_id: 1,
            ricochet_glow_s: 0.0,
            age_s: 0.01,
            flyby_emitted: false,
            carve_seed: 0.0,
        });
        let mut out = Vec::new();
        emit_bullet_tracers(&phys, &mut out, None);
        assert!(
            out.is_empty(),
            "tracer should stay dark before ignition distance"
        );

        phys.bullets[0].dist_traveled_m = 16.0;
        emit_bullet_tracers(&phys, &mut out, None);
        assert_eq!(out.len(), 1);
        assert!(out[0].color_hdr[1] > 5.0);

        phys.bullets[0].tracer_rgb = None;
        phys.bullets[0].ricochet_glow_s = 0.25;
        out.clear();
        emit_bullet_tracers(&phys, &mut out, None);
        assert_eq!(out.len(), 1);
        assert!(out[0].color_hdr[0] > 6.0);
    }

    #[test]
    fn non_tracer_rifle_round_emits_visible_streak_from_close_to_mid_range() {
        let mut phys = SecondaryPhysicsState::default();
        phys.spawn_bullet(ClientBullet {
            pos: DVec3::new(0.0, 2.0, 2.0),
            prev_pos: DVec3::new(0.0, 2.0, 0.0),
            vel: Vec3::new(0.0, 0.0, 880.0),
            drag_coeff: 0.0015,
            tracer_rgb: None,
            tracer_ignition_m: 12.0,
            dist_traveled_m: 2.0,
            supersonic: true,
            caliber_mm: 5.45,
            shooter_entity_id: 1,
            ricochet_glow_s: 0.0,
            age_s: 0.003,
            flyby_emitted: false,
            carve_seed: 0.0,
        });
        let mut out = Vec::new();
        let mut anchors = TracerAnchors::default();
        let original = phys.bullets[0].pos;
        let start = phys.bullets[0].prev_pos;
        anchors.record(1, 0.0, start, start + DVec3::X * 0.25);
        emit_bullet_tracers(&phys, &mut out, Some((&anchors, 0.003)));
        assert_eq!(out.len(), 1);
        assert!(out[0].pos_world[0] > 0.24);
        assert_eq!(phys.bullets[0].pos, original);
        assert_eq!(out[0].kind, ParticleKind::Tracer);
        assert!(out[0].alpha >= 0.30, "expected alpha >= 0.30 at 2m, got {}", out[0].alpha);
        assert!(out[0].size >= 0.02, "expected size >= 0.02 at 2m, got {}", out[0].size);

        phys.bullets[0].dist_traveled_m = 20.0;
        out.clear();
        emit_bullet_tracers(&phys, &mut out, Some((&anchors, 0.2)));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pos_world, original.to_array());
        assert_eq!(out[0].kind, ParticleKind::Tracer);
        assert!(out[0].alpha >= 0.70, "expected alpha >= 0.70 at 20m, got {}", out[0].alpha);
    }

    #[test]
    fn surface_classifier_distinguishes_snow_water_concrete_wood_and_metal() {
        assert_eq!(
            classify_block_name_surface("snow_block", false, true, 0.0, 0.0, 1.0),
            ImpactSurface::Snow
        );
        assert_eq!(
            classify_block_name_surface("water", true, false, 1.0, 1.0, 0.0),
            ImpactSurface::Water
        );
        assert_eq!(
            classify_block_name_surface("gray_concrete", false, false, 0.0, 0.0, 0.0),
            ImpactSurface::StoneConcrete
        );
        assert_eq!(
            classify_block_name_surface("oak_planks", false, false, 0.0, 0.0, 0.0),
            ImpactSurface::Wood
        );
        assert_eq!(
            classify_block_name_surface("iron_block", false, false, 0.0, 0.0, 0.0),
            ImpactSurface::Metal
        );
    }

    #[test]
    fn weapon_kind_from_id_maps_all_s0_and_legacy_weapons() {
        assert_eq!(weapon_kind_from_id("ak12_2023"), 0);
        assert_eq!(weapon_kind_from_id("s0_slate"), 0);
        assert_eq!(weapon_kind_from_id("s0_ember"), 0);

        assert_eq!(weapon_kind_from_id("m4a1_block2"), 1);
        assert_eq!(weapon_kind_from_id("s0_cinder"), 1);
        assert_eq!(weapon_kind_from_id("s0_dune"), 1);

        assert_eq!(weapon_kind_from_id("awm_338"), 2);

        assert_eq!(weapon_kind_from_id("svds"), 3);
        assert_eq!(weapon_kind_from_id("s0_ochre"), 3);
        assert_eq!(weapon_kind_from_id("s0_pkm"), 3);
        assert_eq!(weapon_kind_from_id("s0_m249"), 1);
        assert_eq!(weapon_kind_from_id("s0_m240b"), 3);
        assert_eq!(weapon_kind_from_id("s0_rpk74"), 0);
        assert_eq!(weapon_kind_from_id("s0_sv98"), 2);
        assert_eq!(weapon_kind_from_id("s0_m24"), 2);
        assert_eq!(weapon_kind_from_id("s0_m82"), 2);

        assert_eq!(weapon_kind_from_id("glock17"), 4);
        assert_eq!(weapon_kind_from_id("deagle_50"), 5);

        assert_eq!(weapon_kind_from_id("shotgun"), 6);
        assert_eq!(weapon_kind_from_id("s0_nocturne"), 6);
        assert_eq!(weapon_kind_from_id("s0_taiga"), 6);
        assert_eq!(weapon_kind_from_id("s0_rift"), 6);
        assert_eq!(weapon_kind_from_id("s0_storm"), 6);
    }

    #[test]
    fn record_local_1p_muzzle_vfx_deduplicates_local_echo_without_suppressing_remote() {
        let mut pool = Sector0VfxPool::default();
        let mut lights = Sector0DynamicLights::default();

        // Record a local 1P shot at t = 10.0 with shot_seq = 42.
        pool.record_local_1p_muzzle_vfx(42, 10.0);

        // A remote shooter's broadcast arriving right afterward must NOT be suppressed or consume local entry.
        let remote_emitted = handle_weapon_shot_broadcast_muzzle_vfx(
            &mut pool,
            [5.0, 65.0, 5.0],
            [0.0, 0.0, -1.0],
            3,
            0,
            false,
            false,
            false,
            42,
            10.04,
            Some(&mut lights),
        );
        assert!(remote_emitted, "remote shooter muzzle VFX must never be suppressed");
        assert!(!pool.particles.is_empty());

        // Now the local shooter's echoing broadcast arrives at t = 10.45 (within 0.8s seq window) -> deduplicated!
        let before = pool.particles.len();
        let local_emitted = handle_weapon_shot_broadcast_muzzle_vfx(
            &mut pool,
            [0.0, 65.0, 0.0],
            [0.0, 0.0, -1.0],
            3,
            0,
            false,
            true,
            true,
            42,
            10.45,
            Some(&mut lights),
        );
        assert!(!local_emitted, "matching local 1P shot_seq within 0.8s must be deduplicated");
        assert_eq!(pool.particles.len(), before);

        // Unsequenced fallback matches within <= 0.12s, and expires after 0.12s.
        pool.record_local_1p_muzzle_vfx(0, 20.0);
        assert!(!handle_weapon_shot_broadcast_muzzle_vfx(
            &mut pool,
            [0.0, 65.0, 0.0],
            [0.0, 0.0, -1.0],
            1,
            0,
            false,
            true,
            true,
            0,
            20.10,
            None,
        ));
        pool.record_local_1p_muzzle_vfx(0, 21.0);
        assert!(handle_weapon_shot_broadcast_muzzle_vfx(
            &mut pool,
            [0.0, 65.0, 0.0],
            [0.0, 0.0, -1.0],
            1,
            0,
            false,
            true,
            true,
            0,
            21.20,
            None,
        ));
    }

    #[test]
    fn rocket_tube_ignition_emits_compact_forward_flash_and_ring_without_side_brake_jets() {
        let mut pool = Sector0VfxPool::default();
        let mut lights = Sector0DynamicLights::default();
        spawn_rocket_tube_ignition(
            &mut pool,
            [0.0, 66.0, 0.0],
            [0.0, 0.4, -1.0],
            227.0,
            Some(&mut lights),
        );
        let flame_jets = pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::FlameJet)
            .count();
        let rings = pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::ShockRing)
            .count();
        assert_eq!(flame_jets, 1, "rocket tube ignition must have 1 forward jet and zero tank side brake jets");
        assert_eq!(rings, 1, "rocket tube ignition must emit a glowing tube-mouth gas ring");
        assert_eq!(lights.transient_lights.len(), 1);
    }

    #[test]
    fn backblast_cone_and_rato_launch_project_rearward_with_dynamic_light() {
        let mut pool = Sector0VfxPool::default();
        let mut lights = Sector0DynamicLights::default();
        spawn_backblast_cone(
            &mut pool,
            [0.0, 66.0, 3.0],
            [0.0, 0.0, 1.0],
            18.0,
            28.0,
            1.0,
            Some((64.0, ImpactSurface::DirtDry)),
            Some(&mut lights),
        );
        let rear_jets = pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::FlameJet && p.vel[2] > 0.5)
            .count();
        let rear_smoke = pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::Smoke && p.vel[2] > 2.0)
            .count();
        let clods = pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::VoxelClod)
            .count();
        assert!(rear_jets >= 3, "backblast cone must project incandescent flame jets rearward");
        assert!(rear_smoke >= 16, "backblast cone must project dense propellant smoke rearward");
        assert!(clods >= 8, "backblast cone must kick up ground dirt clods");
        assert_eq!(lights.transient_lights.len(), 2);

        let mut rato_pool = Sector0VfxPool::default();
        let mut rato_lights = Sector0DynamicLights::default();
        spawn_rato_launch_vfx(
            &mut rato_pool,
            [0.0, 64.5, 1.65],
            [0.0, 0.0, 1.0],
            Some((64.0, ImpactSurface::DirtDry)),
            Some(&mut rato_lights),
        );
        assert!(
            rato_pool
                .particles
                .iter()
                .any(|p| p.kind == ParticleKind::FlameJet && p.vel[2] > 1.0)
        );
        assert!(
            rato_pool
                .particles
                .iter()
                .filter(|p| p.kind == ParticleKind::Smoke && p.vel[2] > 2.0)
                .count()
                >= 18
        );
        assert_eq!(rato_lights.transient_lights.len(), 2);
    }

    #[test]
    fn burning_rocket_trail_interpolates_dense_spiral_smoke_and_scales_himars() {
        use sector0_protocol::ServerMessage;
        use sector0_protocol::messages::ProjectileSpawnMsg;

        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
            projectile_id: 10,
            owner_vehicle_id: 1,
            shell_id: "9m22u_122_rocket".to_owned(),
            origin: [0.0, 70.0, 0.0],
            velocity: [0.0, 30.0, -90.0],
            caliber_mm: 122.0,
            drag_coeff: 0.00055,
            motor_burn_s: 1.6,
            motor_accel_mps2: 68.0,
            guidance_mode: 0,
            projectile_model_id: "rocket_122_grad".to_owned(),
            render_scale: 1.0,
        }));
        ws.apply_server_message(&ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
            projectile_id: 11,
            owner_vehicle_id: 2,
            shell_id: "m31_227_gmlrs".to_owned(),
            origin: [20.0, 70.0, 0.0],
            velocity: [0.0, 30.0, -90.0],
            caliber_mm: 227.0,
            drag_coeff: 0.00032,
            motor_burn_s: 2.8,
            motor_accel_mps2: 72.0,
            guidance_mode: 1,
            projectile_model_id: "rocket_227_gmlrs".to_owned(),
            render_scale: 1.0,
        }));
        // Simulate 10 m of travel for both rockets while motor is burning.
        for (&id, p) in &mut ws.projectiles {
            p.prev_pos = p.pos;
            p.pos[2] -= 10.0;
            p.age_s = 0.25;
            let _ = id;
        }

        let mut pool = Sector0VfxPool::default();
        let mut lights = Sector0DynamicLights::default();
        let mut accum = 0.0_f32;
        step_projectile_trails(&mut pool, &ws, &mut accum, 0.016, Some(&mut lights));

        let grad_smoke: Vec<&Particle> = pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::Smoke && p.pos_world[0] < 10.0)
            .collect();
        let himars_smoke: Vec<&Particle> = pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::Smoke && p.pos_world[0] > 10.0)
            .collect();
        assert!(
            (7..=12).contains(&grad_smoke.len()),
            "10 m travel at 0.9..1.3 m spacing should emit ~9 puffs, got {}",
            grad_smoke.len()
        );
        assert!(
            (7..=12).contains(&himars_smoke.len()),
            "HIMARS 10 m travel should emit ~9 puffs, got {}",
            himars_smoke.len()
        );
        let grad_avg_sz = grad_smoke.iter().map(|p| p.size).sum::<f32>() / grad_smoke.len() as f32;
        let himars_avg_sz =
            himars_smoke.iter().map(|p| p.size).sum::<f32>() / himars_smoke.len() as f32;
        assert!(
            himars_avg_sz > grad_avg_sz * 1.25,
            "HIMARS smoke puffs must scale ~1.45x larger than Grad (grad={grad_avg_sz}, himars={himars_avg_sz})"
        );
        for p in grad_smoke.iter().chain(himars_smoke.iter()) {
            assert!(
                (2.5..=3.81).contains(&p.lifetime),
                "rocket trail puff lifetime must be 2.5..3.8 s, got {}",
                p.lifetime
            );
            assert!(
                (0.22..=0.321).contains(&p.grow_rate),
                "rocket trail puff grow_rate must be 0.22..0.32, got {}",
                p.grow_rate
            );
            assert!(
                (0.45..=0.601).contains(&p.alpha),
                "rocket trail puff alpha must be 0.45..0.60, got {}",
                p.alpha
            );
        }
        assert_eq!(
            lights.transient_lights.len(),
            2,
            "each burning rocket must emit a flying warm-orange dynamic light"
        );

        let mut frame_out = Vec::new();
        emit_vehicle_tracers(&ws, &mut frame_out);
        assert_eq!(
            frame_out
                .iter()
                .filter(|p| p.kind == ParticleKind::FlameJet)
                .count(),
            2,
            "each burning rocket must emit an attached nozzle flame jet"
        );
    }

    #[test]
    fn active_rocket_motor_flame_is_visible_on_frame_one_and_burnout_emits_no_tracer() {
        use sector0_protocol::ServerMessage;
        use sector0_protocol::messages::ProjectileSpawnMsg;

        let mut ws = Sector0ClientWorldState::default();
        ws.apply_server_message(&ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
            projectile_id: 21,
            owner_vehicle_id: 1,
            shell_id: "9m22u_122_rocket".to_owned(),
            origin: [0.0, 70.0, 0.0],
            velocity: [0.0, 30.0, -90.0],
            caliber_mm: 122.0,
            drag_coeff: 0.00055,
            motor_burn_s: 1.6,
            motor_accel_mps2: 68.0,
            guidance_mode: 0,
            projectile_model_id: "rocket_122_grad".to_owned(),
            render_scale: 1.0,
        }));
        ws.apply_server_message(&ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
            projectile_id: 22,
            owner_vehicle_id: 2,
            shell_id: "dm63_120_apfsds".to_owned(),
            origin: [10.0, 70.0, 0.0],
            velocity: [0.0, 0.0, -1400.0],
            caliber_mm: 120.0,
            drag_coeff: 0.0002,
            motor_burn_s: 0.0,
            motor_accel_mps2: 0.0,
            guidance_mode: 0,
            projectile_model_id: String::new(),
            render_scale: 1.0,
        }));

        // Active rocket motor (age_s < motor_burn_s): Fireball & FlameJet must clear 0.14 fade-in.
        ws.projectiles.get_mut(&21).unwrap().age_s = 0.35;
        ws.projectiles.get_mut(&22).unwrap().age_s = 0.05;
        let mut out = Vec::new();
        emit_vehicle_tracers(&ws, &mut out);

        let fireballs: Vec<&Particle> = out
            .iter()
            .filter(|p| p.kind == ParticleKind::Fireball)
            .collect();
        let flame_jets: Vec<&Particle> = out
            .iter()
            .filter(|p| p.kind == ParticleKind::FlameJet)
            .collect();
        let tracers: Vec<&Particle> = out
            .iter()
            .filter(|p| p.kind == ParticleKind::Tracer)
            .collect();
        assert_eq!(fireballs.len(), 1);
        assert_eq!(flame_jets.len(), 1);
        assert_eq!(tracers.len(), 1, "only the non-rocket cannon shell may emit a Tracer");
        for p in fireballs.into_iter().chain(flame_jets.into_iter()) {
            let age_01 = p.age / p.lifetime;
            assert!(
                age_01 > 0.14 && age_01 <= 0.25,
                "1-frame rocket flame must sit on full-fade plateau (0.14..=0.25), got age_01={age_01}"
            );
        }

        // Burnt-out rocket (age_s >= motor_burn_s): must NOT emit FlameJet, Fireball, or Tracer.
        ws.projectiles.remove(&22);
        ws.projectiles.get_mut(&21).unwrap().age_s = 1.65;
        out.clear();
        emit_vehicle_tracers(&ws, &mut out);
        assert!(
            out.is_empty(),
            "burnt-out rocket must not fall through to ParticleKind::Tracer, got {} particles",
            out.len()
        );
    }

    #[test]
    fn tube_ignition_and_backblast_flames_clear_fade_in_and_backblast_smoke_stays_bounded() {
        let mut tube_pool = Sector0VfxPool::default();
        spawn_rocket_tube_ignition(
            &mut tube_pool,
            [0.0, 66.0, 0.0],
            [0.0, 0.4, -1.0],
            122.0,
            None,
        );
        let tube_flames: Vec<&Particle> = tube_pool
            .particles
            .iter()
            .filter(|p| matches!(p.kind, ParticleKind::FlameJet | ParticleKind::Fireball))
            .collect();
        assert!(tube_flames.len() >= 3, "tube ignition should emit jet + flame burst cores");
        for p in tube_flames {
            let age_01 = p.age / p.lifetime;
            assert!(
                age_01 > 0.14,
                "tube ignition {:?} must be visible on frame 1 (age_01 > 0.14), got {age_01}",
                p.kind
            );
        }
        let tube_sparks = tube_pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::Spark)
            .count();
        assert!(tube_sparks >= 10, "tube ignition must eject directional sparks");

        let mut bb_pool = Sector0VfxPool::default();
        spawn_backblast_cone(
            &mut bb_pool,
            [0.0, 66.0, 3.0],
            [0.0, 0.0, 1.0],
            18.0,
            28.0,
            1.0,
            Some((64.0, ImpactSurface::DirtDry)),
            None,
        );
        let cone_smoke: Vec<&Particle> = bb_pool
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::Smoke && (p.soft_fade - 0.62).abs() < 1e-4)
            .collect();
        assert!(cone_smoke.len() >= 16);
        for p in &cone_smoke {
            assert!(
                (0.42..=0.601).contains(&p.grow_rate),
                "backblast smoke grow_rate must stay in 0.42..0.60, got {}",
                p.grow_rate
            );
            assert!(
                (1.4..=2.21).contains(&p.lifetime),
                "backblast smoke lifetime must stay in 1.4..2.2 s, got {}",
                p.lifetime
            );
            assert!(
                (p.gravity - (-0.06)).abs() < 1e-5,
                "backblast smoke gravity must be -0.06, got {}",
                p.gravity
            );
        }
        let bb_flames: Vec<&Particle> = bb_pool
            .particles
            .iter()
            .filter(|p| matches!(p.kind, ParticleKind::FlameJet | ParticleKind::Fireball))
            .collect();
        assert_eq!(bb_flames.len(), 9);
        for p in bb_flames {
            let age_01 = p.age / p.lifetime;
            assert!(
                age_01 > 0.14,
                "backblast {:?} must clear 0.14 fade-in on frame 1, got age_01={age_01}",
                p.kind
            );
        }
    }

    #[test]
    fn rocket_trail_salvo_throttling_widens_spacing_above_four_airborne_rockets() {
        use sector0_protocol::ServerMessage;
        use sector0_protocol::messages::ProjectileSpawnMsg;

        let make_world = |count: u32| {
            let mut ws = Sector0ClientWorldState::default();
            for i in 0..count {
                ws.apply_server_message(&ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
                    projectile_id: 100 + i,
                    owner_vehicle_id: 1,
                    shell_id: "9m22u_122_rocket".to_owned(),
                    origin: [f64::from(i) * 5.0, 70.0, 0.0],
                    velocity: [0.0, 30.0, -90.0],
                    caliber_mm: 122.0,
                    drag_coeff: 0.00055,
                    motor_burn_s: 1.6,
                    motor_accel_mps2: 68.0,
                    guidance_mode: 0,
                    projectile_model_id: "rocket_122_grad".to_owned(),
                    render_scale: 1.0,
                }));
            }
            for p in ws.projectiles.values_mut() {
                p.prev_pos = p.pos;
                p.pos[2] -= 20.0;
                p.age_s = 0.25;
            }
            ws
        };

        let ws_small = make_world(2);
        let mut pool_small = Sector0VfxPool::default();
        let mut accum_small = 0.0_f32;
        step_projectile_trails(&mut pool_small, &ws_small, &mut accum_small, 0.016, None);
        let puffs_per_rocket_small = pool_small
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::Smoke)
            .count() as f32
            / 2.0;

        let ws_salvo = make_world(16);
        let mut pool_salvo = Sector0VfxPool::default();
        let mut accum_salvo = 0.0_f32;
        step_projectile_trails(&mut pool_salvo, &ws_salvo, &mut accum_salvo, 0.016, None);
        let salvo_smoke: Vec<&Particle> = pool_salvo
            .particles
            .iter()
            .filter(|p| p.kind == ParticleKind::Smoke)
            .collect();
        let puffs_per_rocket_salvo = salvo_smoke.len() as f32 / 16.0;

        assert!(
            puffs_per_rocket_salvo < puffs_per_rocket_small * 0.70,
            "16-rocket salvo must widen smoke spacing vs 2 rockets (small={puffs_per_rocket_small}, salvo={puffs_per_rocket_salvo})"
        );
        for p in salvo_smoke {
            assert!((0.22..=0.321).contains(&p.grow_rate));
            assert!((2.5..=3.81).contains(&p.lifetime));
            assert!((0.45..=0.601).contains(&p.alpha));
        }
    }
}
