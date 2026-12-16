//! Small-arms and vehicle gunfire VFX helpers: muzzle profiles, pixel tracers,
//! caliber casings, projectile smoke trails, and surface-aware kinetic/blast impacts.
use glam::Vec3;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::tactical::physics::{CasingKind, SecondaryPhysicsState};

use super::{Particle, ParticleKind, Sector0VfxPool, rain};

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
        || weapon_id.contains("s0_cinder")
        || weapon_id.contains("s0_dune")
        || weapon_id.contains("mk18")
        || weapon_id.contains("xm7")
    {
        1
    } else if weapon_id.contains("awm") {
        2
    } else if weapon_id.contains("svds")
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
    let smoke_push = if is_local_first_person { 0.32 } else { 0.10 };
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
            spec.gas_alpha * 0.65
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

    if spec.light_radius_m > 0.1
        && let Some(lights) = lights
    {
        lights.push_transient(
            DynamicLightInput::point(
                origin,
                spec.light_radius_m,
                [1.0, 0.72, 0.34],
                spec.light_intensity,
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

/// Emits client-tracked infantry tracers, ricochet streaks, and readable non-tracer bullet streaks.
pub(crate) fn emit_bullet_tracers(phys: &SecondaryPhysicsState, out: &mut Vec<Particle>) {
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
                pos_world: [b.pos.x, b.pos.y, b.pos.z],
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
                pos_world: [b.pos.x, b.pos.y, b.pos.z],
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

/// Emits velocity-aligned pixel HDR tracers for live server vehicle projectiles.
pub(crate) fn emit_vehicle_tracers(ws: &Sector0ClientWorldState, out: &mut Vec<Particle>) {
    for p in ws.projectiles.values() {
        let v = Vec3::from_array(p.vel);
        let speed = v.length();
        let dir = if speed > 1e-3 { v / speed } else { Vec3::NEG_Z };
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

/// Leaves a light pixel smoke ribbon behind rockets in active motor burn and heavy cannon shells in flight.
pub(crate) fn step_projectile_trails(
    pool: &mut Sector0VfxPool,
    ws: &Sector0ClientWorldState,
    accum_s: &mut f32,
    dt: f32,
) {
    *accum_s += dt;
    if *accum_s < 0.028 {
        return;
    }
    *accum_s %= 0.028;
    for p in ws.projectiles.values() {
        if p.caliber_mm < 35.0 || !p.pos.iter().all(|v| v.is_finite()) {
            continue;
        }
        let is_rocket = p.motor_burn_s > 0.0 && p.age_s < p.motor_burn_s;
        let shade = if is_rocket { 0.72 } else { 0.56 };
        let part = Particle {
            pos_world: p.pos,
            vel: [
                pool.rand_signed() * 0.25,
                0.22 + pool.next_rand() * 0.20,
                pool.rand_signed() * 0.25,
            ],
            size: if is_rocket { 0.22 } else { 0.11 },
            grow_rate: if is_rocket { 0.72 } else { 0.28 },
            color_hdr: [shade, shade * 0.98, shade * 0.94],
            alpha: if is_rocket { 0.62 } else { 0.28 },
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.15,
            drag: 2.0,
            age: 0.0,
            lifetime: if is_rocket { 1.85 } else { 0.85 },
            soft_fade: 0.45,
        };
        pool.push(part);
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
        });
        let mut out = Vec::new();
        emit_bullet_tracers(&phys, &mut out);
        assert!(out.is_empty(), "tracer should stay dark before ignition distance");

        phys.bullets[0].dist_traveled_m = 16.0;
        emit_bullet_tracers(&phys, &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].color_hdr[1] > 5.0);

        phys.bullets[0].tracer_rgb = None;
        phys.bullets[0].ricochet_glow_s = 0.25;
        out.clear();
        emit_bullet_tracers(&phys, &mut out);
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
        });
        let mut out = Vec::new();
        emit_bullet_tracers(&phys, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, ParticleKind::Tracer);
        assert!(out[0].alpha >= 0.30, "expected alpha >= 0.30 at 2m, got {}", out[0].alpha);
        assert!(out[0].size >= 0.02, "expected size >= 0.02 at 2m, got {}", out[0].size);

        phys.bullets[0].dist_traveled_m = 20.0;
        out.clear();
        emit_bullet_tracers(&phys, &mut out);
        assert_eq!(out.len(), 1);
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
}
