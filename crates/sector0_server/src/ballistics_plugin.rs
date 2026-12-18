use std::collections::HashSet;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    IntoScheduleConfigs, Local, Query, Res, ResMut, Resource, Single, With, Without,
};
use bevy_ecs::system::SystemParam;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::PlayerGameMode;
use mcrs_minecraft_protocol_game::clientbound::ClientboundLevelEvent;
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_ballistics::{
    ActiveGuidance, BoneWorldTransforms, FragmentHitParams, GuidanceFlightPhase, ProjectileState,
    collect_blast_deco_bits, explosion_blast_max_radius_m, first_vehicle_surface_hit,
    resolve_fragment_vehicle_hit_with_params, resolve_vehicle_hit, step_guided_projectile,
    trace_deco_cubes,
};
use sector0_data::ammo::{GuidanceMode, ShellDef, ShellKind};
use sector0_data::uav::FragmentProfileDef;
use sector0_data::vehicle::{BackblastDef, VehicleSpec};
use sector0_destruct::BlockStrengthClass;
use sector0_medical::armor_hook::{
    ArmorSurfaceResult, BallisticHitInput, evaluate_armored_hit_with_angle,
};
use sector0_medical::{AnatomicalHit, BallisticWoundParams, BodyZone, DamageCause, LifeState};
use sector0_protocol::limits::MAX_GUIDED_UPDATES;
use sector0_protocol::messages::{
    ArmorImpactEventMsg, BLAST_SOURCE_BACKBLAST, BLAST_SOURCE_EXPLOSION, BackblastEventMsg,
    BlastWaveEventMsg, BlockDecalBatchMsg, BlockDecalEntry, CrewVoiceKind, DecalKind, ImpactKind,
    NpcPosture, ProjectileImpactMsg, ProjectileSpawnMsg, ProjectileUpdateBatchMsg,
    ProjectileUpdateEntry, SHELL_STYLE_AUTOCANNON_BULLET, SHELL_STYLE_HE_BLAST, SHELL_STYLE_HEAT,
    SHELL_STYLE_KINETIC_AP, ServerMessage, SmokeCloudMsg, TurretDetachMsg, VehicleCueKind,
    VehicleCueMsg, VehicleHitDecalMsg, WeaponBulletImpactMsg,
};
use sector0_vehicle_physics::spawn_detached_turret;
use sector0_weapons::{PlayerStance, VoxelMaterialClass, resolve_anatomical_hit_for_stance};

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{
    BlastWaveNotification, ExplosionRequest, SectorRestoreJournalRes, TickBrokenBlocks,
    VoxelRayHit, classify_block_strength, is_full_cube_decal_host, raycast_voxels_ballistic,
};
use crate::ew_jammer_plugin::{EwJammerObb, EwJammerRegistry, ray_hit_jammer_obb};
use crate::intel_plugin::{TEAM_FRIENDLY, TacticalIntelState};
use crate::map_atlas::MapSurfaceAtlas;
use crate::medical_plugin::{
    PlayerCorpseEntity, PlayerMedical, PlayerMedicalDamageEvent, apply_corpse_ballistic_damage,
    apply_corpse_kinetic_impulse, apply_postmortem_corpse_damage, is_invulnerable_gamemode,
};
use crate::net_bridge::{broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::lod::SpatialNpcRef;
use crate::npc_plugin::{
    AiAcousticBus, AiSoundEvent, AiSoundKind, NpcSpatialIndex, RagdollNpc, ZONE_BIT_OBLITERATED,
    angle_of_xz, apply_projectile_hit_to_npc, apply_shrapnel_hit_to_npc_armored,
    classify_lying_corpse_hit_zone, classify_npc_hit_zone, shell_can_hit_dead_corpse,
};
use crate::proving_ground::GROUND_SURFACE_Y;
use crate::uav_plugin::{UavCatalog, UavRegistry, resolve_projectile_against_uavs};
use crate::vehicle_plugin::{
    NextIds, SmokeCloudEntry, SmokeClouds, Vehicle, VehicleCatalog, VehicleOccupant,
    compute_vehicle_bones,
};
use crate::weapon_plugin::{
    MATERIAL_CLASS_FLESH, PlayerArmorLoadout, PlayerStanceServerState,
    estimate_armor_graze_angle_deg, ray_segment_corpse_obb_hit, ray_segment_prone_obb_hit,
    s0_yaw_from_mc_yaw_deg,
};

const FIXED_TICK_DT_S: f32 = 0.05;
const SHELL_MAX_AGE_S: f32 = 6.0;
pub const FRAGMENT_MAX_AGE_S: f32 = 1.60;
pub const MAX_ACTIVE_FRAGMENTS: usize = 384;
const FRAGMENT_MIN_SPEED_MPS: f32 = 65.0;
const MAX_FRAGMENT_IMPACTS_PER_TICK: usize = 16;
const MAX_FRAGMENT_FLESH_IMPACTS_PER_TICK: usize = 48;
const VEHICLE_BROADPHASE_RADIUS_SQ: f64 = 100.0;
pub const GUIDED_UPDATE_INTERVAL_S: f32 = 0.20;
const GUIDED_TIMER_EPS_S: f32 = 1e-5;
const BACKBLAST_MAX_KNOCKBACK_MPS: f32 = 9.0;
const BACKBLAST_MAX_BLOCK_RANGE_M: f32 = 24.0;
const MAX_GLASS_SHATTERS_PER_PROJ_TICK: usize = 4;
const GLASS_PENETRATION_VEL_MULT: f64 = 0.94;
const GLASS_BREAK_AI_SOUND_RANGE_M: f32 = 22.0;
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;

/// Returns `true` when a Minecraft block identifier represents shatterable glass
/// (`glass`, `glass_pane`, `tinted_glass`, `*_stained_glass*`).
pub fn is_shatterable_glass_block(name: &str) -> bool {
    let bare = name.rsplit_once(':').map_or(name, |(_, path)| path);
    bare.contains("glass")
}

pub(crate) fn is_shatterable_glass_state(blocks: &Blocks, state_id: BlockStateId) -> bool {
    if state_id == BlockStateId::AIR {
        return false;
    }
    blocks
        .0
        .owner(state_id)
        .is_some_and(|entry| is_shatterable_glass_block(entry.identifier.path()))
}

#[derive(Message, Clone, Debug)]
pub struct SpawnProjectileRequest {
    pub owner_vehicle_id: u32,
    pub shooter_player: Option<PlayerSession>,
    pub shell: ShellDef,
    pub origin: glam::DVec3,
    pub dir: glam::DVec3,
    pub seed: u64,
}

/// Extended projectile spawn request supporting team IDs, 3-phase guidance, and rocket motors.
#[derive(Message, Clone, Debug)]
pub struct PendingProjectileSpawn {
    pub owner_vehicle_id: u32,
    pub owner_team_id: u8,
    pub shooter_player: Option<PlayerSession>,
    pub shell: ShellDef,
    pub origin: glam::DVec3,
    pub dir: glam::DVec3,
    pub seed: u64,
    pub guidance: Option<ActiveGuidance>,
    pub motor_burn_s: f32,
    pub motor_accel_mps2: f32,
}

impl PendingProjectileSpawn {
    /// Builds a spawn request defaulting `owner_team_id` to `TEAM_FRIENDLY (1)` and
    /// auto-populating rocket motor burn/accel from `shell.rocket_motor`.
    pub fn from_shell(
        owner_vehicle_id: u32,
        shooter_player: Option<PlayerSession>,
        shell: ShellDef,
        origin: glam::DVec3,
        dir: glam::DVec3,
        seed: u64,
    ) -> Self {
        let (motor_burn_s, motor_accel_mps2) = shell
            .rocket_motor
            .as_ref()
            .map_or((0.0, 0.0), |m| (m.burn_time_s, m.thrust_accel_mps2));
        Self {
            owner_vehicle_id,
            owner_team_id: TEAM_FRIENDLY,
            shooter_player,
            shell,
            origin,
            dir,
            seed,
            guidance: None,
            motor_burn_s,
            motor_accel_mps2,
        }
    }
}

/// Physical parameters carried by each simulated shrapnel fragment (`FragmentProjectile`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FragmentMeta {
    pub hitbox_radius_m: f32,
    pub mass_g: f32,
    pub initial_speed_mps: f32,
    pub rha_pen_mm: f32,
}

/// Queued custom physical fragment burst (grenades, UAV warheads, airbursts).
#[derive(Debug, Clone, PartialEq)]
pub struct CustomFragmentBurst {
    pub origin: glam::DVec3,
    pub normal: glam::Vec3,
    pub spherical: bool,
    pub profile: FragmentProfileDef,
    pub owner_entity: Option<Entity>,
    pub team_id: u8,
}

#[derive(Resource, Default, Debug, Clone)]
pub struct PendingFragmentBursts(pub Vec<CustomFragmentBurst>);

#[derive(Debug, Clone)]
pub struct ActiveProjectile {
    pub id: u32,
    pub owner_vehicle_id: u32,
    pub owner_team_id: u8,
    pub shooter_player: Option<PlayerSession>,
    pub shell: ShellDef,
    pub state: ProjectileState,
    pub seed: u64,
    pub bounces: u8,
    pub is_fragment: bool,
    pub ignore_vehicle_id: Option<u32>,
    pub max_age_s: f32,
    pub fragment_meta: Option<FragmentMeta>,
}

#[derive(Resource, Default)]
pub struct ActiveProjectiles(pub Vec<ActiveProjectile>);

#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct GuidedUpdateTimer(pub f32);

/// Queued MLRS rocket launch backblast cone resolved on the next simulation tick.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingBackblast {
    pub vehicle_id: u32,
    pub origin: glam::DVec3,
    pub dir: glam::Vec3,
    pub length_m: f32,
    pub half_angle_deg: f32,
    pub max_infantry_dmg: f32,
    pub block_break_range_m: f32,
    pub intensity: f32,
    pub blast_source_kind: u8,
}

impl PendingBackblast {
    /// Resolves a vehicle's bone-local [`BackblastDef`] into world-space cone parameters.
    pub fn from_def(
        vehicle_id: u32,
        bones: &BoneWorldTransforms,
        def: &BackblastDef,
        intensity: f32,
    ) -> Option<Self> {
        Self::from_def_with_pos(vehicle_id, bones, def, def.pos, intensity)
    }

    /// Resolves a [`BackblastDef`] using an explicit bone-local origin (`u`) such as a fired tube's rear.
    pub fn from_def_with_pos(
        vehicle_id: u32,
        bones: &BoneWorldTransforms,
        def: &BackblastDef,
        local_pos_u: [f32; 3],
        intensity: f32,
    ) -> Option<Self> {
        let mat = bones.get(&def.parent_bone)?;
        let origin = mat.transform_point3(glam::Vec3::from_array(local_pos_u));
        let dir = mat
            .transform_vector3(glam::Vec3::from_array(def.dir))
            .normalize_or_zero();
        if !origin.is_finite()
            || !dir.is_finite()
            || dir.length_squared() <= 1e-8
            || !def.length_m.is_finite()
            || def.length_m <= 0.0
            || !def.half_angle_deg.is_finite()
            || def.half_angle_deg <= 0.0
            || def.half_angle_deg >= 90.0
        {
            return None;
        }
        Some(Self {
            vehicle_id,
            origin: origin.as_dvec3(),
            dir,
            length_m: def.length_m,
            half_angle_deg: def.half_angle_deg,
            max_infantry_dmg: if def.max_infantry_dmg.is_finite() {
                def.max_infantry_dmg.max(0.0)
            } else {
                0.0
            },
            block_break_range_m: if def.block_break_range_m.is_finite() {
                def.block_break_range_m.max(0.0)
            } else {
                0.0
            },
            intensity: if intensity.is_finite() {
                intensity.clamp(0.0, 2.0)
            } else {
                1.0
            },
            blast_source_kind: BLAST_SOURCE_BACKBLAST,
        })
    }
}

#[derive(Resource, Default, Debug, Clone)]
pub struct PendingBackblasts(pub Vec<PendingBackblast>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackblastHit {
    pub dist_m: f32,
    pub attenuation: f32,
    pub damage: f32,
    pub impulse: glam::Vec3,
}

#[derive(Clone, Default)]
pub struct Sector0BallisticsPlugin;

impl Plugin for Sector0BallisticsPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<ActiveProjectiles>();
            sub_app.init_resource::<PendingBackblasts>();
            sub_app.init_resource::<PendingFragmentBursts>();
            sub_app.init_resource::<GuidedUpdateTimer>();
            sub_app.add_message::<SpawnProjectileRequest>();
            sub_app.add_message::<PendingProjectileSpawn>();
            sub_app.add_systems(
                FixedUpdate,
                (
                    (spawn_projectiles, spawn_fragment_bursts, process_backblasts)
                        .chain()
                        .in_set(TickSet::Simulate)
                        .after(crate::vehicle_plugin::step_vehicles)
                        .before(crate::destruct_plugin::process_explosions),
                    (step_projectiles, apply_explosion_jammer_damage)
                        .chain()
                        .in_set(TickSet::Simulate)
                        .after(crate::destruct_plugin::process_explosions)
                        .before(crate::destruct_plugin::step_fuel_fire_patches),
                ),
            );
        });
    }
}

/// Computes unified `(blast_power, max_crater_depth)` for HE/HEAT/artillery/MLRS shells.
/// Returns `None` for smoke shells, kinetic rounds, APHE, bullets, or non-positive explosive mass.
pub fn shell_explosion_params(shell: &ShellDef) -> Option<(f32, i32)> {
    if matches!(shell.kind, ShellKind::SmokeShell | ShellKind::Aphe)
        || !shell.kind.is_explosive()
        || !shell.explosive_mass_kg.is_finite()
        || !shell.blast_radius_m.is_finite()
        || shell.explosive_mass_kg <= 0.0
        || shell.blast_radius_m <= 0.0
    {
        return None;
    }
    let power = (shell.explosive_mass_kg * 1.4)
        .min(shell.blast_radius_m * 1.04)
        .clamp(2.5, 12.5);
    let depth = if power >= 9.0 { 4 } else { 3 };
    Some((power, depth))
}

/// Maps a shell definition to `VehicleHitDecalMsg::shell_style` (`0..=3`).
pub fn shell_decal_style(shell: &ShellDef) -> u8 {
    match shell.kind {
        ShellKind::Apfsds | ShellKind::Aphe => SHELL_STYLE_KINETIC_AP,
        ShellKind::Heat => SHELL_STYLE_HEAT,
        ShellKind::He
        | ShellKind::Rocket
        | ShellKind::GuidedRocket
        | ShellKind::GuidedArtillery => SHELL_STYLE_HE_BLAST,
        ShellKind::Bullet | ShellKind::SmokeShell => SHELL_STYLE_AUTOCANNON_BULLET,
    }
}

/// Chooses a persistent surface `DecalKind` for heavy (`>= 40 mm`) non-explosive kinetic terrain
/// impacts (tank APFSDS/APHE); small-caliber `< 40 mm` MGs/autocannons return `None` so clients
/// stamp crisp caliber-sized bullet holes directly instead of oversized block-decal squares.
pub fn kinetic_terrain_decal_kind(shell: &ShellDef, face: u8) -> Option<DecalKind> {
    if shell.kind == ShellKind::SmokeShell
        || shell_explosion_params(shell).is_some()
        || !shell.caliber_mm.is_finite()
        || shell.caliber_mm < 40.0
    {
        return None;
    }
    if face == 1 {
        Some(DecalKind::BlastScorch)
    } else {
        Some(DecalKind::ShrapnelChips)
    }
}

/// Computes actual external detonation yield (`kg` TNT eq.) at the impact point for `0x05`.
pub fn external_detonation_tnt_kg(shell: &ShellDef, kind: ImpactKind, ricocheted: bool) -> f32 {
    let shell_tnt =
        if !ricocheted && kind != ImpactKind::Ricochet && shell_explosion_params(shell).is_some() {
            shell.explosive_mass_kg.max(0.0)
        } else {
            0.0
        };
    if kind == ImpactKind::TurretToss {
        shell_tnt.max(12.0)
    } else {
        shell_tnt
    }
}

/// Returns a shell's authoritative max flight time (`45–60 s` for artillery/MLRS, `6 s` min).
pub fn shell_max_age_s(shell: &ShellDef) -> f32 {
    if shell.max_flight_time_s.is_finite() {
        shell.max_flight_time_s.max(SHELL_MAX_AGE_S)
    } else {
        SHELL_MAX_AGE_S
    }
}

/// Encodes active flight stage (`0 = Boost`, `1 = Midcourse`, `2 = TerminalDive`) for `0x13`.
pub fn projectile_flight_phase(state: &ProjectileState) -> u8 {
    if let Some(g) = state.guidance {
        g.phase as u8
    } else if state.motor_remaining_s.is_finite() && state.motor_remaining_s > 0.0 {
        GuidanceFlightPhase::Boost as u8
    } else {
        GuidanceFlightPhase::Midcourse as u8
    }
}

/// Collects up to `MAX_GUIDED_UPDATES` (`32`) trajectory updates for active rocket/guided rounds.
pub fn collect_guided_projectile_updates(
    projectiles: &[ActiveProjectile],
) -> Vec<ProjectileUpdateEntry> {
    projectiles
        .iter()
        .filter(|p| {
            !p.is_fragment
                && p.state.alive
                && p.state.pos.is_finite()
                && p.state.vel.is_finite()
                && ((p.state.motor_accel_mps2.is_finite() && p.state.motor_accel_mps2 > 0.0)
                    || p.state.guidance.is_some()
                    || p.shell.caliber_mm >= 140.0)
        })
        .take(MAX_GUIDED_UPDATES)
        .map(|p| ProjectileUpdateEntry {
            projectile_id: p.id,
            pos: p.state.pos.to_array(),
            vel: p.state.vel.as_vec3().to_array(),
            flight_phase: projectile_flight_phase(&p.state),
        })
        .collect()
}

fn tick_guided_batch_timer(timer_s: &mut f32, dt: f32) -> bool {
    if !dt.is_finite() || dt <= 0.0 {
        return false;
    }
    if !timer_s.is_finite() || *timer_s < 0.0 {
        *timer_s = 0.0;
    }
    *timer_s += dt;
    if *timer_s + GUIDED_TIMER_EPS_S >= GUIDED_UPDATE_INTERVAL_S {
        let rem = (*timer_s - GUIDED_UPDATE_INTERVAL_S).max(0.0) % GUIDED_UPDATE_INTERVAL_S;
        *timer_s = if rem < GUIDED_TIMER_EPS_S { 0.0 } else { rem };
        true
    } else {
        false
    }
}

fn point_in_backblast_cone(
    origin: glam::DVec3,
    dir_d: glam::DVec3,
    max_range_m: f32,
    min_cos: f64,
    point: glam::DVec3,
) -> Option<f64> {
    if !point.is_finite() {
        return None;
    }
    let rel = point - origin;
    let dist_sq = rel.length_squared();
    let max_r = f64::from(max_range_m);
    if !dist_sq.is_finite() || dist_sq > max_r * max_r {
        return None;
    }
    let dist = dist_sq.sqrt();
    if dist > 1e-6 {
        let cos_angle = (rel / dist).dot(dir_d);
        if !cos_angle.is_finite() || cos_angle < min_cos {
            return None;
        }
    }
    Some(dist)
}

/// Evaluates whether `target_pos` lies inside an MLRS rear backblast cone and computes damage
/// (`max_infantry_dmg * (1 - d/L)^1.6`) plus knockback impulse (clamped to `<= 9.0 m/s`).
pub fn evaluate_backblast_cone(
    origin: glam::DVec3,
    dir: glam::Vec3,
    length_m: f32,
    half_angle_deg: f32,
    max_infantry_dmg: f32,
    target_pos: glam::DVec3,
) -> Option<BackblastHit> {
    if !origin.is_finite()
        || !dir.is_finite()
        || !target_pos.is_finite()
        || !length_m.is_finite()
        || length_m <= 0.0
        || !half_angle_deg.is_finite()
        || half_angle_deg <= 0.0
        || half_angle_deg >= 90.0
    {
        return None;
    }
    let dir_len_sq = dir.length_squared();
    if !dir_len_sq.is_finite() || dir_len_sq <= 1e-8 {
        return None;
    }
    let dir_unit = dir / dir_len_sq.sqrt();
    let min_cos = f64::from(half_angle_deg.to_radians().cos());
    let dist = point_in_backblast_cone(origin, dir_unit.as_dvec3(), length_m, min_cos, target_pos)?;

    let frac = (1.0 - (dist as f32) / length_m).clamp(0.0, 1.0);
    let attenuation = frac.powf(1.6);
    let safe_max_dmg = if max_infantry_dmg.is_finite() {
        max_infantry_dmg.max(0.0)
    } else {
        0.0
    };
    let damage = safe_max_dmg * attenuation;
    let kb_speed =
        (BACKBLAST_MAX_KNOCKBACK_MPS * attenuation).clamp(0.0, BACKBLAST_MAX_KNOCKBACK_MPS);

    let raw_horiz = glam::Vec3::new(dir_unit.x, 0.0, dir_unit.z);
    let horiz_dir = if raw_horiz.length_squared() > 1e-6 {
        raw_horiz.normalize()
    } else {
        glam::Vec3::Z
    };
    let raw_impulse = horiz_dir * (kb_speed * 0.94) + glam::Vec3::Y * (kb_speed * 0.32).min(3.0);
    let imp_len = raw_impulse.length();
    let impulse = if imp_len > BACKBLAST_MAX_KNOCKBACK_MPS {
        raw_impulse * (BACKBLAST_MAX_KNOCKBACK_MPS / imp_len)
    } else {
        raw_impulse
    };

    Some(BackblastHit {
        dist_m: dist as f32,
        attenuation,
        damage,
        impulse,
    })
}

fn apply_backblast_to_npc(npc: &mut RagdollNpc, hit: BackblastHit, dir_unit: glam::Vec3) {
    if npc.is_dead() || !hit.damage.is_finite() {
        return;
    }
    let base = hit.damage.max(0.0);
    let op = (base * 4.0).min(450.0);
    let batch_hits = [
        sector0_medical::AnatomicalBatchHit {
            hit: AnatomicalHit::default_for(BodyZone::Thorax),
            damage: base * 1.40,
            rng_unit: 0.25,
        },
        sector0_medical::AnatomicalBatchHit {
            hit: AnatomicalHit::default_for(BodyZone::Head),
            damage: base * 0.75,
            rng_unit: 0.25,
        },
    ];
    let outcome = sector0_medical::apply_anatomical_damage_batch(
        &mut npc.medical,
        &batch_hits,
        DamageCause::Backblast,
        0.0,
        op,
        hit.dist_m,
    );
    let raw_horiz = glam::Vec3::new(dir_unit.x, 0.0, dir_unit.z);
    let horiz_dir = if raw_horiz.length_squared() > 1e-6 {
        raw_horiz.normalize()
    } else {
        glam::Vec3::Z
    };
    npc.lean_dir_rad = angle_of_xz(horiz_dir);
    npc.impulse = hit.impulse;
    npc.vel = hit.impulse;
    match outcome.life_state {
        LifeState::Dead => {
            npc.posture = NpcPosture::DeadIntact;
            npc.anim_progress = 0.0;
            npc.corpse_age_s = 0.0;
        }
        LifeState::Downed { .. } => {
            npc.posture = NpcPosture::KnockedDown;
            npc.anim_progress = 0.0;
        }
        LifeState::Alive if hit.impulse.length() >= 3.0 => {
            npc.posture = NpcPosture::KnockedDown;
            npc.get_up_timer_s = 4.0;
            npc.anim_progress = 0.0;
        }
        LifeState::Alive => {}
    }
    npc.bump_event();
}

fn build_projectile_spawn_msg(
    projectile_id: u32,
    owner_vehicle_id: u32,
    shell: &ShellDef,
    state: &ProjectileState,
    is_ricochet: bool,
) -> ProjectileSpawnMsg {
    let (motor_burn_s, motor_accel_mps2, guidance_mode) = if is_ricochet {
        (0.0, 0.0, 0)
    } else {
        let burn = if state.motor_remaining_s.is_finite() {
            state.motor_remaining_s.max(0.0)
        } else {
            0.0
        };
        let accel = if state.motor_accel_mps2.is_finite() {
            state.motor_accel_mps2.max(0.0)
        } else {
            0.0
        };
        let mode = state
            .guidance
            .map(|g| g.mode)
            .or_else(|| shell.guidance.as_ref().map(|g| g.mode));
        let guidance = match mode {
            Some(GuidanceMode::GpsTerminalPn) => 1,
            Some(GuidanceMode::LaserDesignatorPn) => 2,
            Some(GuidanceMode::None) | None => 0,
        };
        (burn, accel, guidance)
    };
    let render_scale =
        if shell.projectile_render_scale.is_finite() && shell.projectile_render_scale > 0.0 {
            shell.projectile_render_scale
        } else {
            1.0
        };
    ProjectileSpawnMsg {
        projectile_id,
        owner_vehicle_id,
        shell_id: shell.id.clone(),
        origin: state.pos.to_array(),
        velocity: state.vel.as_vec3().to_array(),
        caliber_mm: shell.caliber_mm,
        drag_coeff: state.drag_coeff,
        motor_burn_s,
        motor_accel_mps2,
        guidance_mode,
        projectile_model_id: shell.projectile_model_id.clone().unwrap_or_default(),
        render_scale,
    }
}

fn spawn_one_projectile(
    req: &PendingProjectileSpawn,
    sessions: &[PlayerSession],
    next_ids: &mut NextIds,
    active: &mut ActiveProjectiles,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
) {
    let mut state = ProjectileState::from_shell(req.origin, req.dir, &req.shell);
    if !state.alive {
        return;
    }
    if req.motor_burn_s.is_finite()
        && req.motor_burn_s > 0.0
        && req.motor_accel_mps2.is_finite()
        && req.motor_accel_mps2 > 0.0
    {
        state = state.with_rocket_motor(req.motor_burn_s, req.motor_accel_mps2);
    }
    if let Some(guidance) = req.guidance {
        state = state.with_guidance(guidance);
    }
    let id = next_ids.alloc_projectile();
    let spawn_msg = build_projectile_spawn_msg(id, req.owner_vehicle_id, &req.shell, &state, false);
    active.0.push(ActiveProjectile {
        id,
        owner_vehicle_id: req.owner_vehicle_id,
        owner_team_id: req.owner_team_id,
        shooter_player: req.shooter_player,
        shell: req.shell.clone(),
        state,
        seed: req.seed,
        bounces: 0,
        is_fragment: false,
        ignore_vehicle_id: None,
        max_age_s: shell_max_age_s(&req.shell),
        fragment_meta: None,
    });
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::ProjectileSpawn(spawn_msg),
    );
}

fn spawn_projectiles(
    mut legacy_reader: MessageReader<SpawnProjectileRequest>,
    mut pending_reader: MessageReader<PendingProjectileSpawn>,
    players: Query<&Owner, With<Player>>,
    mut next_ids: ResMut<NextIds>,
    mut active: ResMut<ActiveProjectiles>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let sessions: Vec<PlayerSession> = players.iter().map(|o| o.0).collect();
    for req in legacy_reader.read() {
        let pending = PendingProjectileSpawn::from_shell(
            req.owner_vehicle_id,
            req.shooter_player,
            req.shell.clone(),
            req.origin,
            req.dir,
            req.seed,
        );
        spawn_one_projectile(
            &pending,
            &sessions,
            &mut next_ids,
            &mut active,
            &mut packets,
        );
    }
    for req in pending_reader.read() {
        spawn_one_projectile(req, &sessions, &mut next_ids, &mut active, &mut packets);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn process_backblasts(
    dimension: Single<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut backblasts: ResMut<PendingBackblasts>,
    mut journal: Option<ResMut<SectorRestoreJournalRes>>,
    mut tick_broken: Option<ResMut<TickBrokenBlocks>>,
    mut map_atlas: Option<ResMut<MapSurfaceAtlas>>,
    mut ragdoll_npcs: Query<&mut RagdollNpc>,
    unseated_players: UnseatedPlayerQuery<'_, '_>,
    seated_players: Query<&Owner, (With<Player>, With<VehicleOccupant>)>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut blast_waves: MessageWriter<BlastWaveNotification>,
    mut tick_seq: Local<u32>,
) {
    *tick_seq = tick_seq.wrapping_add(1);
    if backblasts.0.is_empty() {
        return;
    }
    let view = world.get(*dimension);
    let sessions: Vec<PlayerSession> = unseated_players
        .iter()
        .map(|(_, o, ..)| o.0)
        .chain(seated_players.iter().map(|o| o.0))
        .collect();

    for bb in backblasts.0.drain(..) {
        if !bb.origin.is_finite()
            || !bb.dir.is_finite()
            || bb.dir.length_squared() <= 1e-8
            || !bb.length_m.is_finite()
            || bb.length_m <= 0.0
            || !bb.half_angle_deg.is_finite()
            || bb.half_angle_deg <= 0.0
            || bb.half_angle_deg >= 90.0
        {
            continue;
        }
        let dir_unit = bb.dir.normalize();
        let dir_d = dir_unit.as_dvec3();
        let half_angle_rad = bb.half_angle_deg.to_radians();
        let min_cos = f64::from(half_angle_rad.cos());

        for mut npc in &mut ragdoll_npcs {
            if npc.is_dead() {
                continue;
            }
            let torso_y = if matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning) {
                1.0
            } else {
                0.45
            };
            let torso = glam::DVec3::new(npc.pos.x, npc.pos.y + torso_y, npc.pos.z);
            if let Some(hit) = evaluate_backblast_cone(
                bb.origin,
                dir_unit,
                bb.length_m,
                bb.half_angle_deg,
                bb.max_infantry_dmg,
                torso,
            ) {
                apply_backblast_to_npc(&mut npc, hit, dir_unit);
            }
        }

        for (p_entity, _, tf, med, _, stance_opt, gm) in &unseated_players {
            if med.0.life_state == LifeState::Dead || is_invulnerable_gamemode(gm) {
                continue;
            }
            let downed = matches!(med.0.life_state, LifeState::Downed { .. });
            let stance = if downed {
                PlayerStance::Prone
            } else {
                stance_opt.map_or(PlayerStance::Standing, |s| s.controller.current)
            };
            let torso_y = match stance {
                PlayerStance::Prone => 0.45,
                PlayerStance::Crouching => 0.80,
                PlayerStance::Standing => 1.0,
            };
            let torso = glam::DVec3::new(
                tf.translation.x,
                tf.translation.y + torso_y,
                tf.translation.z,
            );
            if let Some(hit) = evaluate_backblast_cone(
                bb.origin,
                dir_unit,
                bb.length_m,
                bb.half_angle_deg,
                bb.max_infantry_dmg,
                torso,
            ) && hit.damage >= 1.0
            {
                med_damage.write(PlayerMedicalDamageEvent {
                    player: p_entity,
                    hit: AnatomicalHit::default_for(BodyZone::Thorax),
                    damage: hit.damage,
                    cause: DamageCause::Backblast,
                    caliber_mm: 0.0,
                    overpressure_kpa: (hit.damage * 4.0).min(450.0),
                    blast_dist_m: (torso - bb.origin).length() as f32,
                    impulse: hit.impulse.to_array(),
                    ballistic_wound: None,
                    shrapnel_rng_unit: None,
                });
            }
        }

        let break_range = if bb.block_break_range_m.is_finite() {
            bb.block_break_range_m
                .min(bb.length_m)
                .clamp(0.0, BACKBLAST_MAX_BLOCK_RANGE_M)
        } else {
            0.0
        };
        if break_range > 0.0
            && let (Some(dim_view), Some(blocks_ref)) = (view.as_ref(), blocks.as_deref())
        {
            let tip = bb.origin + dir_d * f64::from(break_range);
            let pad = (f64::from(break_range) * f64::from(half_angle_rad.sin())).ceil() as i32 + 1;
            let min_x = (bb.origin.x.min(tip.x).floor() as i32).saturating_sub(pad);
            let max_x = (bb.origin.x.max(tip.x).floor() as i32).saturating_add(pad);
            let min_y = (bb.origin.y.min(tip.y).floor() as i32).saturating_sub(pad);
            let max_y = (bb.origin.y.max(tip.y).floor() as i32).saturating_add(pad);
            let min_z = (bb.origin.z.min(tip.z).floor() as i32).saturating_sub(pad);
            let max_z = (bb.origin.z.max(tip.z).floor() as i32).saturating_add(pad);

            let mut dirty_bounds: Option<(i32, i32, i32, i32)> = None;
            for x in min_x..=max_x {
                for y in min_y..=max_y {
                    for z in min_z..=max_z {
                        let pos = [x, y, z];
                        if tick_broken.as_deref().is_some_and(|tb| tb.0.contains(&pos)) {
                            continue;
                        }
                        let center = glam::DVec3::new(
                            f64::from(x) + 0.5,
                            f64::from(y) + 0.5,
                            f64::from(z) + 0.5,
                        );
                        if point_in_backblast_cone(bb.origin, dir_d, break_range, min_cos, center)
                            .is_none()
                        {
                            continue;
                        }
                        let Ok(state_id) = dim_view.block(BlockPos::new(x, y, z)) else {
                            continue;
                        };
                        let strength = classify_block_strength(blocks_ref, state_id);
                        if !matches!(
                            strength,
                            BlockStrengthClass::Fragile | BlockStrengthClass::WoodFence
                        ) {
                            continue;
                        }
                        if let Some(j) = journal.as_deref_mut() {
                            j.0.record_block(pos, u32::from(state_id.number()));
                        }
                        if let Some(tb) = tick_broken.as_deref_mut() {
                            tb.0.insert(pos);
                        }
                        sets.write(BlockSetRequest {
                            dimension: *dimension,
                            pos: BlockPos::new(x, y, z),
                            new_state: BlockStateId::AIR,
                            flags: BlockUpdateFlags::CLIENTS,
                            recursion_left: 0,
                        });
                        dirty_bounds = Some(match dirty_bounds {
                            Some((lo_x, lo_z, hi_x, hi_z)) => {
                                (lo_x.min(x), lo_z.min(z), hi_x.max(x), hi_z.max(z))
                            }
                            None => (x, z, x, z),
                        });
                    }
                }
            }
            if let (Some(atlas), Some((lo_x, lo_z, hi_x, hi_z))) =
                (map_atlas.as_deref_mut(), dirty_bounds)
            {
                atlas.mark_dirty_rect(lo_x, lo_z, hi_x, hi_z);
            }
        }

        let intensity = if bb.intensity.is_finite() {
            bb.intensity.clamp(0.0, 2.0)
        } else {
            1.0
        };
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::BackblastEvent(BackblastEventMsg {
                vehicle_id: bb.vehicle_id,
                origin: bb.origin.to_array(),
                dir: dir_unit.to_array(),
                length_m: bb.length_m,
                half_angle_deg: bb.half_angle_deg,
                intensity,
            }),
        );
        let bb_tnt = if bb.max_infantry_dmg.is_finite() {
            (bb.max_infantry_dmg / 350.0).clamp(0.25, 0.65)
        } else {
            0.35
        };
        broadcast_sector0(
            &mut packets,
            sessions.iter().copied(),
            &ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                origin: bb.origin.to_array(),
                tnt_eq_kg: bb_tnt,
                dir: dir_unit.to_array(),
                directivity: 0.85,
                source_kind: bb.blast_source_kind,
                max_radius_m: 60.0,
                emitted_tick: *tick_seq,
            }),
        );
        blast_waves.write(BlastWaveNotification {
            origin: bb.origin,
            tnt_eq_kg: bb_tnt,
            dir: dir_unit,
            directivity: 0.85,
            source_kind: bb.blast_source_kind,
            max_radius_m: 60.0,
        });
    }
}

fn turret_local_offset_m(spec: &VehicleSpec, geo: &sector0_data::geo::GeoModel) -> glam::Vec3 {
    let inv_u = 1.0 / spec.units_per_meter.max(1.0);
    geo.find_bone(&spec.turret.yaw_bone)
        .map(|b| glam::Vec3::new(-b.pivot[0] * inv_u, b.pivot[1] * inv_u, b.pivot[2] * inv_u))
        .unwrap_or_else(|| glam::Vec3::new(0.0, 1.5, 0.0))
}

pub(crate) fn detach_vehicle_turret(
    vehicle: &mut Vehicle,
    catalog: &VehicleCatalog,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    seed: u64,
) {
    let offset = catalog
        .get(&vehicle.spec_id)
        .zip(catalog.geo(&vehicle.spec_id))
        .map_or_else(
            || glam::Vec3::new(0.0, 1.5, 0.0),
            |(spec, geo)| turret_local_offset_m(spec, geo),
        );
    let dt_state = spawn_detached_turret(
        vehicle.chassis.pos,
        vehicle.chassis.rotation(),
        vehicle.chassis.vel.as_vec3(),
        vehicle.turret.yaw_rad,
        offset,
        seed,
    );
    vehicle.detached_turret = Some(dt_state);
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::TurretDetach(TurretDetachMsg {
            vehicle_id: vehicle.id,
            pos: dt_state.pos.to_array(),
            linear_vel: dt_state.linear_vel.to_array(),
            angular_vel: dt_state.angular_vel.to_array(),
            yaw_rad: dt_state.yaw_rad,
            pitch_rad: dt_state.pitch_rad,
            roll_rad: dt_state.roll_rad,
        }),
    );
    let cookoff_tnt = 12.0_f32;
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: dt_state.pos.to_array(),
            tnt_eq_kg: cookoff_tnt,
            dir: [0.0, 1.0, 0.0],
            directivity: 0.0,
            source_kind: BLAST_SOURCE_EXPLOSION,
            max_radius_m: explosion_blast_max_radius_m(cookoff_tnt),
            emitted_tick: vehicle.tick_counter,
        }),
    );
}

fn ray_segment_swept_capsule_hit(
    origin: glam::DVec3,
    dir: glam::DVec3,
    seg_len: f64,
    foot_pos: bevy_math::DVec3,
    height: f64,
    body_radius: f64,
    frag_radius: f64,
) -> Option<f64> {
    let r = body_radius + frag_radius.max(0.0);
    if !origin.is_finite()
        || !dir.is_finite()
        || !foot_pos.is_finite()
        || r <= 0.0
        || height <= 0.0
        || seg_len < 0.0
    {
        return None;
    }
    let cap_off = body_radius.min(height * 0.5);
    let y_lo = foot_pos.y + cap_off;
    let y_hi = (foot_pos.y + height - cap_off).max(y_lo);
    let r_sq = r * r;

    let ox = origin.x - foot_pos.x;
    let oz = origin.z - foot_pos.z;
    let clamped_y = origin.y.clamp(y_lo, y_hi);
    if ox * ox + (origin.y - clamped_y).powi(2) + oz * oz <= r_sq {
        return Some(0.0);
    }

    let mut best = f64::INFINITY;
    let a = dir.x * dir.x + dir.z * dir.z;
    if a > 1e-12 {
        let b = ox * dir.x + oz * dir.z;
        let c = ox * ox + oz * oz - r_sq;
        let disc = b * b - a * c;
        if disc >= 0.0 {
            let t_cyl = (-b - disc.sqrt()) / a;
            if t_cyl >= 0.0 && t_cyl <= seg_len {
                let y = origin.y + dir.y * t_cyl;
                if y >= y_lo && y <= y_hi {
                    best = best.min(t_cyl);
                }
            }
        }
    }

    for cap_y in [y_lo, y_hi] {
        let oy = origin.y - cap_y;
        let b_s = ox * dir.x + oy * dir.y + oz * dir.z;
        let c_s = ox * ox + oy * oy + oz * oz - r_sq;
        let disc_s = b_s * b_s - c_s;
        if disc_s >= 0.0 {
            let t_sph = -b_s - disc_s.sqrt();
            if t_sph >= 0.0 && t_sph <= seg_len {
                best = best.min(t_sph);
            }
        }
    }

    best.is_finite().then_some(best)
}

#[cfg(test)]
fn classify_player_hit_zone(
    foot_pos: glam::DVec3,
    yaw_rad: f32,
    downed: bool,
    hit_pos: glam::DVec3,
) -> BodyZone {
    let rel_y = (hit_pos.y - foot_pos.y) as f32;
    let rel_xz = glam::Vec3::new(
        (hit_pos.x - foot_pos.x) as f32,
        0.0,
        (hit_pos.z - foot_pos.z) as f32,
    );
    let left = glam::Vec3::new(yaw_rad.cos(), 0.0, yaw_rad.sin());
    let lat = rel_xz.dot(left);
    if downed {
        if rel_y >= 0.45 {
            return BodyZone::Thorax;
        }
        return if lat >= 0.0 {
            BodyZone::LeftLeg
        } else {
            BodyZone::RightLeg
        };
    }
    if rel_y >= 1.42 {
        BodyZone::Head
    } else if rel_y >= 1.00 {
        if lat > 0.22 {
            BodyZone::LeftArm
        } else if lat < -0.22 {
            BodyZone::RightArm
        } else {
            BodyZone::Thorax
        }
    } else if rel_y >= 0.72 {
        BodyZone::Stomach
    } else if lat >= 0.0 {
        BodyZone::LeftLeg
    } else {
        BodyZone::RightLeg
    }
}

pub(crate) fn ray_segment_capsule_hit(
    origin: glam::DVec3,
    dir: glam::DVec3,
    seg_len: f64,
    foot_pos: bevy_math::DVec3,
    height: f64,
    radius: f64,
) -> Option<f64> {
    let p_min = glam::DVec3::new(foot_pos.x - radius, foot_pos.y, foot_pos.z - radius);
    let p_max = glam::DVec3::new(
        foot_pos.x + radius,
        foot_pos.y + height,
        foot_pos.z + radius,
    );
    let mut tmin = 0.0_f64;
    let mut tmax = seg_len;
    for axis in 0..3 {
        let d = dir[axis];
        let o = origin[axis];
        if d.abs() < 1e-12 {
            if o < p_min[axis] || o > p_max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (p_min[axis] - o) * inv;
            let mut t2 = (p_max[axis] - o) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

/// Returns `(height_m, body_radius_m)` for unseated player capsule hitboxes by stance.
/// Keeps `body_radius <= height / 2` for Prone/Downed so swept shrapnel never bulges above cover.
pub(crate) fn player_projectile_capsule_dims(stance: PlayerStance, downed: bool) -> (f64, f64) {
    if downed || stance == PlayerStance::Prone {
        (0.60, 0.30)
    } else if stance == PlayerStance::Crouching {
        (1.40, 0.38)
    } else {
        (1.80, 0.38)
    }
}

type UnseatedPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        &'static PlayerMedical,
        Option<&'static mut PlayerArmorLoadout>,
        Option<&'static PlayerStanceServerState>,
        Option<&'static PlayerGameMode>,
    ),
    (With<Player>, Without<VehicleOccupant>),
>;

struct CachedVehiclePose {
    entity: Entity,
    id: u32,
    spec_id: String,
    center: glam::DVec3,
    bones: Option<BoneWorldTransforms>,
}

fn ensure_vehicle_bones(
    veh: &mut CachedVehiclePose,
    catalog: &VehicleCatalog,
    vehicles: &Query<(Entity, &mut Vehicle)>,
) -> bool {
    if veh.bones.is_some() {
        return true;
    }
    let Ok((_, v)) = vehicles.get(veh.entity) else {
        return false;
    };
    let (Some(spec), Some(geo)) = (catalog.get(&veh.spec_id), catalog.geo(&veh.spec_id)) else {
        return false;
    };
    veh.bones = Some(compute_vehicle_bones(geo, spec, v));
    true
}

pub(crate) fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub(crate) fn next_unit_f32(state: &mut u64) -> f32 {
    let bits = (splitmix64(state) >> 40) as u32;
    bits as f32 / ((1_u32 << 24) as f32)
}

fn normal_to_mc_face(n: glam::Vec3) -> u8 {
    let ax = n.x.abs();
    let ay = n.y.abs();
    let az = n.z.abs();
    if ay >= ax && ay >= az {
        if n.y >= 0.0 { 1 } else { 0 }
    } else if az >= ax {
        if n.z >= 0.0 { 3 } else { 2 }
    } else if n.x >= 0.0 {
        5
    } else {
        4
    }
}

pub(crate) fn segment_hits_vehicle_sphere(
    p0: glam::DVec3,
    seg_dir: glam::DVec3,
    seg_len: f64,
    center: glam::DVec3,
) -> Option<f64> {
    let rel = center - p0;
    let t_proj = rel.dot(seg_dir).clamp(0.0, seg_len);
    let closest = p0 + seg_dir * t_proj;
    ((closest - center).length_squared() <= VEHICLE_BROADPHASE_RADIUS_SQ).then_some(t_proj)
}

fn shell_fragment_profile(shell: &ShellDef) -> Option<FragmentProfileDef> {
    match shell.kind {
        ShellKind::He
        | ShellKind::Rocket
        | ShellKind::GuidedRocket
        | ShellKind::GuidedArtillery => {
            if shell.explosive_mass_kg >= 10.0 {
                Some(FragmentProfileDef {
                    ground_count: 64,
                    airburst_count: 64,
                    speed_min_mps: 900.0,
                    speed_max_mps: 1280.0,
                    drag_min_inv_m: 0.013,
                    drag_max_inv_m: 0.017,
                    hitbox_radius_m: 0.070,
                    mass_min_g: 10.0,
                    mass_max_g: 22.0,
                    rha_pen_min_mm: 12.0,
                    rha_pen_max_mm: 16.0,
                })
            } else if shell.explosive_mass_kg >= 5.0 {
                Some(FragmentProfileDef {
                    ground_count: 48,
                    airburst_count: 48,
                    speed_min_mps: 850.0,
                    speed_max_mps: 1200.0,
                    drag_min_inv_m: 0.014,
                    drag_max_inv_m: 0.018,
                    hitbox_radius_m: 0.065,
                    mass_min_g: 8.0,
                    mass_max_g: 16.0,
                    rha_pen_min_mm: 10.0,
                    rha_pen_max_mm: 14.0,
                })
            } else {
                Some(FragmentProfileDef {
                    ground_count: 36,
                    airburst_count: 36,
                    speed_min_mps: 850.0,
                    speed_max_mps: 1150.0,
                    drag_min_inv_m: 0.015,
                    drag_max_inv_m: 0.018,
                    hitbox_radius_m: 0.060,
                    mass_min_g: 6.0,
                    mass_max_g: 14.0,
                    rha_pen_min_mm: 8.0,
                    rha_pen_max_mm: 12.0,
                })
            }
        }
        ShellKind::Heat => Some(FragmentProfileDef {
            ground_count: 18,
            airburst_count: 18,
            speed_min_mps: 750.0,
            speed_max_mps: 1000.0,
            drag_min_inv_m: 0.016,
            drag_max_inv_m: 0.018,
            hitbox_radius_m: 0.060,
            mass_min_g: 4.0,
            mass_max_g: 10.0,
            rha_pen_min_mm: 6.0,
            rha_pen_max_mm: 9.0,
        }),
        ShellKind::Apfsds | ShellKind::Aphe => Some(FragmentProfileDef {
            ground_count: 4,
            airburst_count: 4,
            speed_min_mps: 180.0,
            speed_max_mps: 260.0,
            drag_min_inv_m: 0.009,
            drag_max_inv_m: 0.009,
            hitbox_radius_m: 0.055,
            mass_min_g: 4.0,
            mass_max_g: 8.0,
            rha_pen_min_mm: 4.0,
            rha_pen_max_mm: 6.0,
        }),
        ShellKind::Bullet | ShellKind::SmokeShell => None,
    }
}

pub(crate) fn default_fragment_shell(profile: &FragmentProfileDef) -> ShellDef {
    ShellDef {
        id: "shrapnel_frag".to_owned(),
        display_name: "Shrapnel Fragment".to_owned(),
        kind: ShellKind::He,
        caliber_mm: 0.0,
        mass_kg: (profile.mass_min_g.max(1.0) * 0.001).max(0.001),
        muzzle_velocity_mps: profile.speed_max_mps.max(1.0),
        pen_0deg_mm: profile.rha_pen_max_mm.max(0.0),
        pen_60deg_mm: (profile.rha_pen_max_mm * 0.5).max(0.0),
        normalization_deg: 0.0,
        ricochet_start_deg: 75.0,
        ricochet_guaranteed_deg: 85.0,
        explosive_mass_kg: 0.0,
        blast_radius_m: 0.0,
        spall_cone_deg: 0.0,
        spall_rays: 0,
        drag_coeff: profile.drag_min_inv_m.max(0.0),
        max_flight_time_s: FRAGMENT_MAX_AGE_S,
        projectile_model_id: None,
        projectile_render_scale: 1.0,
        propellant_charges: Vec::new(),
        rocket_motor: None,
        guidance: None,
        smoke_cloud_radius_m: 0.0,
        smoke_cloud_duration_s: 0.0,
        smoke_blocks_thermal: false,
    }
}

pub(crate) fn enforce_fragment_pool_cap(
    projectiles: &mut Vec<ActiveProjectile>,
    incoming_count: usize,
) {
    let keep = MAX_ACTIVE_FRAGMENTS.saturating_sub(incoming_count.min(MAX_ACTIVE_FRAGMENTS));
    let current_frags = projectiles
        .iter()
        .filter(|p| p.is_fragment && p.state.alive)
        .count();
    if current_frags <= keep {
        return;
    }
    let to_remove = current_frags - keep;
    let mut ranked: Vec<(usize, f32, f64)> = projectiles
        .iter()
        .enumerate()
        .filter(|(_, p)| p.is_fragment && p.state.alive)
        .map(|(idx, p)| (idx, p.state.age_s, p.state.vel.length_squared()))
        .collect();
    // Evict oldest (largest age_s) and slowest (smallest speed^2) fragments first.
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.2.total_cmp(&b.2)));
    for (idx, _, _) in ranked.into_iter().take(to_remove) {
        projectiles[idx].state.alive = false;
    }
    projectiles.retain(|p| p.state.alive);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_fragment_burst_entries(
    next_ids: &mut NextIds,
    shell: &ShellDef,
    profile: &FragmentProfileDef,
    owner_vehicle_id: u32,
    owner_team_id: u8,
    impact_pos: glam::DVec3,
    impact_normal: glam::Vec3,
    spherical: bool,
    ignore_vehicle_id: Option<u32>,
    seed: u64,
    out: &mut Vec<ActiveProjectile>,
) {
    let raw_count = if spherical {
        usize::from(profile.airburst_count)
    } else {
        usize::from(profile.ground_count)
    };
    let budget = MAX_ACTIVE_FRAGMENTS.saturating_sub(out.len());
    let count = raw_count.min(budget);
    if count == 0 || !impact_pos.is_finite() {
        return;
    }

    let has_normal = impact_normal.is_finite() && impact_normal.length_squared() > 1e-6;
    let n = if has_normal {
        impact_normal.normalize()
    } else {
        glam::Vec3::Y
    };
    let up_ref = if n.y.abs() < 0.9 {
        glam::Vec3::Y
    } else {
        glam::Vec3::X
    };
    let tangent = n.cross(up_ref).normalize_or_zero();
    let bitangent = n.cross(tangent).normalize_or_zero();
    let spawn_origin = if spherical {
        if has_normal {
            impact_pos + n.as_dvec3() * 0.05
        } else {
            impact_pos
        }
    } else {
        impact_pos + n.as_dvec3() * 0.14
    };

    const GOLDEN_ANGLE: f32 = 2.399_963_2;
    let mut rng = seed ^ 0xA24B_AED4_963E_E407;
    let phi_base = next_unit_f32(&mut rng) * std::f32::consts::TAU;
    let speed_min = profile.speed_min_mps.max(70.0);
    let speed_max = profile.speed_max_mps.max(speed_min);
    let drag_min = profile.drag_min_inv_m.max(0.0);
    let drag_max = profile.drag_max_inv_m.max(drag_min);
    let mass_min = profile.mass_min_g.max(0.5);
    let mass_max = profile.mass_max_g.max(mass_min);
    let rha_min = profile.rha_pen_min_mm.max(0.0);
    let rha_max = profile.rha_pen_max_mm.max(rha_min);
    let hitbox_r = if profile.hitbox_radius_m.is_finite() && profile.hitbox_radius_m > 0.0 {
        profile.hitbox_radius_m
    } else {
        0.060
    };

    const COMBAT_BELT_FRAC: f32 = 0.84;
    let combat_belt_max_sin = 27.0_f32.to_radians().sin();
    for i in 0..count {
        let u = (i as f32 + 0.5 + (next_unit_f32(&mut rng) - 0.5) * 0.35).clamp(0.0, count as f32)
            / (count as f32);
        let sin_elev = if spherical {
            (1.0 - 2.0 * u).clamp(-1.0, 1.0)
        } else if u < COMBAT_BELT_FRAC {
            // 84% of ground-burst shrapnel launches into the lethal 0..=27° combat belt.
            let local = u / COMBAT_BELT_FRAC;
            local * combat_belt_max_sin
        } else {
            let local = (u - COMBAT_BELT_FRAC) / (1.0 - COMBAT_BELT_FRAC);
            combat_belt_max_sin + local * (0.92 - combat_belt_max_sin)
        };
        let cos_elev = (1.0 - sin_elev * sin_elev).max(0.0).sqrt();
        let phi = phi_base + (i as f32) * GOLDEN_ANGLE + (next_unit_f32(&mut rng) - 0.5) * 0.14;
        let frag_dir = (n * sin_elev + (tangent * phi.cos() + bitangent * phi.sin()) * cos_elev)
            .normalize_or_zero();
        if frag_dir.length_squared() < 1e-6 {
            continue;
        }
        let speed = speed_min + (speed_max - speed_min) * next_unit_f32(&mut rng);
        let drag = drag_min + (drag_max - drag_min) * next_unit_f32(&mut rng);
        let mass_g = mass_min + (mass_max - mass_min) * next_unit_f32(&mut rng);
        let rha_pen_mm = rha_min + (rha_max - rha_min) * next_unit_f32(&mut rng);
        let state =
            ProjectileState::new(spawn_origin, frag_dir.as_dvec3() * f64::from(speed), drag);
        if !state.alive {
            continue;
        }
        let frag_id = next_ids.alloc_projectile();
        let frag_seed = splitmix64(&mut rng);
        out.push(ActiveProjectile {
            id: frag_id,
            owner_vehicle_id,
            owner_team_id,
            shooter_player: None,
            shell: shell.clone(),
            state,
            seed: frag_seed,
            bounces: 0,
            is_fragment: true,
            ignore_vehicle_id,
            max_age_s: FRAGMENT_MAX_AGE_S,
            fragment_meta: Some(FragmentMeta {
                hitbox_radius_m: hitbox_r,
                mass_g,
                initial_speed_mps: speed,
                rha_pen_mm,
            }),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_shrapnel_fragments(
    next_ids: &mut NextIds,
    shell: &ShellDef,
    owner_vehicle_id: u32,
    impact_pos: glam::DVec3,
    impact_normal: glam::Vec3,
    ignore_vehicle_id: Option<u32>,
    seed: u64,
    out: &mut Vec<ActiveProjectile>,
) {
    let Some(profile) = shell_fragment_profile(shell) else {
        return;
    };
    spawn_fragment_burst_entries(
        next_ids,
        shell,
        &profile,
        owner_vehicle_id,
        TEAM_FRIENDLY,
        impact_pos,
        impact_normal,
        false,
        ignore_vehicle_id,
        seed,
        out,
    );
}

pub(crate) fn spawn_fragment_bursts(
    mut bursts: ResMut<PendingFragmentBursts>,
    mut next_ids: ResMut<NextIds>,
    mut active: ResMut<ActiveProjectiles>,
) {
    if bursts.0.is_empty() {
        return;
    }
    let mut spawned = Vec::new();
    for (idx, burst) in bursts.0.drain(..).enumerate() {
        let shell = default_fragment_shell(&burst.profile);
        let owner_seed = burst
            .owner_entity
            .map_or(0_u64, |e| u64::from(e.index_u32()))
            ^ (idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ burst.origin.x.to_bits()
            ^ burst.origin.z.to_bits().rotate_left(19);
        spawn_fragment_burst_entries(
            &mut next_ids,
            &shell,
            &burst.profile,
            0,
            burst.team_id,
            burst.origin,
            burst.normal,
            burst.spherical,
            None,
            owner_seed,
            &mut spawned,
        );
    }
    if !spawned.is_empty() {
        enforce_fragment_pool_cap(&mut active.0, spawned.len());
        active
            .0
            .extend(spawned.into_iter().take(MAX_ACTIVE_FRAGMENTS));
    }
}

fn mark_atlas_crater_dirty(atlas: &mut MapSurfaceAtlas, center: glam::DVec3, blast_power: f32) {
    if !center.is_finite() || !blast_power.is_finite() || blast_power <= 0.0 {
        return;
    }
    let cx = center.x.floor() as i32;
    let cz = center.z.floor() as i32;
    let r = (blast_power.ceil() as i32).clamp(1, 32).saturating_add(1);
    atlas.mark_dirty_rect(
        cx.saturating_sub(r),
        cz.saturating_sub(r),
        cx.saturating_add(r),
        cz.saturating_add(r),
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_shell_explosion(
    explosions: &mut MessageWriter<ExplosionRequest>,
    blast_waves: &mut MessageWriter<BlastWaveNotification>,
    map_atlas: Option<&mut MapSurfaceAtlas>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    emitted_tick: u32,
    center: glam::DVec3,
    in_dir: glam::Vec3,
    seed: u64,
    tnt_mass_kg: f32,
    blast_power: f32,
    blast_radius_m: f32,
    max_crater_depth: i32,
    exclude_player: Option<Entity>,
) {
    let smoke_tnt_kg = (tnt_mass_kg.is_finite() && tnt_mass_kg > 0.0).then_some(tnt_mass_kg);
    explosions.write(ExplosionRequest {
        center,
        in_dir,
        seed,
        blast_power,
        blast_radius_m,
        max_crater_depth,
        exclude_player,
        smoke_tnt_kg,
        ..Default::default()
    });
    if let Some(atlas) = map_atlas {
        mark_atlas_crater_dirty(atlas, center, blast_power);
    }
    if center.is_finite() {
        let tnt_eq_kg = if tnt_mass_kg.is_finite() {
            tnt_mass_kg.max(0.25)
        } else {
            0.25
        };
        let max_radius_m = explosion_blast_max_radius_m(tnt_eq_kg);
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                origin: center.to_array(),
                tnt_eq_kg,
                dir: [0.0, 1.0, 0.0],
                directivity: 0.0,
                source_kind: BLAST_SOURCE_EXPLOSION,
                max_radius_m,
                emitted_tick,
            }),
        );
        blast_waves.write(BlastWaveNotification {
            origin: center,
            tnt_eq_kg,
            dir: glam::Vec3::Y,
            directivity: 0.0,
            source_kind: BLAST_SOURCE_EXPLOSION,
            max_radius_m,
        });
    }
}

fn build_smoke_shell_cloud(
    next_ids: &mut NextIds,
    owner_vehicle_id: u32,
    shell: &ShellDef,
    impact_pos: glam::DVec3,
) -> Option<(SmokeCloudEntry, SmokeCloudMsg)> {
    if !impact_pos.is_finite()
        || !shell.smoke_cloud_radius_m.is_finite()
        || shell.smoke_cloud_radius_m <= 0.0
        || !shell.smoke_cloud_duration_s.is_finite()
        || shell.smoke_cloud_duration_s <= 0.0
    {
        return None;
    }
    let cloud_id = next_ids.alloc_smoke();
    let velocity = glam::Vec3::new(0.0, 0.45, 0.0);
    let msg = SmokeCloudMsg {
        cloud_id,
        vehicle_id: owner_vehicle_id,
        center: impact_pos.to_array(),
        velocity: velocity.to_array(),
        radius_m: shell.smoke_cloud_radius_m,
        duration_s: shell.smoke_cloud_duration_s,
        blocks_thermal: shell.smoke_blocks_thermal,
    };
    let entry = SmokeCloudEntry {
        cloud_id,
        vehicle_id: owner_vehicle_id,
        center: impact_pos,
        velocity,
        radius_m: msg.radius_m,
        remaining_s: msg.duration_s,
        blocks_thermal: msg.blocks_thermal,
    };
    Some((entry, msg))
}

fn spawn_smoke_shell_cloud(
    next_ids: &mut NextIds,
    smoke_clouds: Option<&mut SmokeClouds>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    owner_vehicle_id: u32,
    shell: &ShellDef,
    impact_pos: glam::DVec3,
) {
    let Some((entry, msg)) = build_smoke_shell_cloud(next_ids, owner_vehicle_id, shell, impact_pos)
    else {
        return;
    };
    if let Some(clouds) = smoke_clouds {
        clouds.0.push(entry);
    }
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::SmokeCloud(msg),
    );
}

pub(crate) fn is_unloaded_ground_column(view: Option<&DimensionView<'_>>, x: i32, z: i32) -> bool {
    let Some(dim_view) = view else {
        return true;
    };
    dim_view
        .block(BlockPos::new(x, GROUND_SURFACE_Y - 1, z))
        .is_err()
}

pub(crate) fn unloaded_ground_hit(
    prev_pos: glam::DVec3,
    pos: glam::DVec3,
    seg_len: f64,
    is_chunk_unloaded: impl FnOnce(i32, i32) -> bool,
) -> Option<VoxelRayHit> {
    let ground_y = f64::from(GROUND_SURFACE_Y);
    if !prev_pos.is_finite() || !pos.is_finite() || pos.y > ground_y {
        return None;
    }
    let (hit_dist, hit_pos) = if prev_pos.y >= ground_y {
        let dy = prev_pos.y - pos.y;
        let frac = if dy > 1e-9 {
            ((prev_pos.y - ground_y) / dy).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let seg = pos - prev_pos;
        (
            seg_len * frac,
            glam::DVec3::new(
                prev_pos.x + seg.x * frac,
                ground_y,
                prev_pos.z + seg.z * frac,
            ),
        )
    } else if pos.y <= prev_pos.y {
        (0.0, glam::DVec3::new(prev_pos.x, ground_y, prev_pos.z))
    } else {
        return None;
    };
    let bx = hit_pos.x.floor() as i32;
    let bz = hit_pos.z.floor() as i32;
    if !is_chunk_unloaded(bx, bz) {
        return None;
    }
    Some(VoxelRayHit {
        dist: hit_dist,
        pos: hit_pos,
        voxel: [bx, GROUND_SURFACE_Y - 1, bz],
        normal: glam::Vec3::Y,
    })
}

#[derive(SystemParam)]
pub struct BallisticsAuxParams<'w> {
    treatment_bodies: Option<Res<'w, crate::medical_plugin::pose::TreatmentBodies>>,
    intel: Option<Res<'w, TacticalIntelState>>,
    map_atlas: Option<ResMut<'w, MapSurfaceAtlas>>,
    smoke_clouds: Option<ResMut<'w, SmokeClouds>>,
    smoke_ripples: Option<ResMut<'w, crate::net_bridge::environment::PendingSmokeRipples>>,
    guided_timer: Option<ResMut<'w, GuidedUpdateTimer>>,
    ew_jammers: Option<ResMut<'w, EwJammerRegistry>>,
    uavs: Option<ResMut<'w, UavRegistry>>,
    uav_catalog: Option<Res<'w, UavCatalog>>,
    blast_waves: MessageWriter<'w, BlastWaveNotification>,
    journal: Option<ResMut<'w, SectorRestoreJournalRes>>,
    sets: MessageWriter<'w, BlockSetRequest>,
    npc_spatial: Option<Res<'w, NpcSpatialIndex>>,
    acoustic_bus: Option<ResMut<'w, AiAcousticBus>>,
}

#[allow(clippy::too_many_arguments)]
fn commit_pending_glass(
    pending_glass: &mut Vec<(VoxelRayHit, BlockStateId)>,
    max_dist: f64,
    dimension: Entity,
    seg_dir: glam::DVec3,
    proj: &mut ActiveProjectile,
    tick_broken: &mut TickBrokenBlocks,
    mut journal: Option<&mut SectorRestoreJournalRes>,
    map_atlas: Option<&mut MapSurfaceAtlas>,
    mut acoustic_bus: Option<&mut AiAcousticBus>,
    sets: &mut MessageWriter<BlockSetRequest>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
) {
    if pending_glass.is_empty() {
        return;
    }
    let mut dirty_bounds: Option<(i32, i32, i32, i32)> = None;
    let mut shattered = 0_u32;
    for (vhit, old_state) in pending_glass.drain(..) {
        if vhit.dist > max_dist + 1e-4 {
            tick_broken.0.remove(&vhit.voxel);
            continue;
        }
        shattered += 1;
        if let Some(bus) = acoustic_bus.as_deref_mut() {
            bus.push_sound(AiSoundEvent {
                pos: vhit.pos,
                kind: AiSoundKind::GlassBreak,
                source_team_id: Some(proj.owner_team_id),
                source_entity: None,
                base_range_m: GLASS_BREAK_AI_SOUND_RANGE_M,
            });
        }
        let bpos = BlockPos::new(vhit.voxel[0], vhit.voxel[1], vhit.voxel[2]);
        if let Some(j) = journal.as_deref_mut() {
            j.0.record_block(vhit.voxel, u32::from(old_state.number()));
        }
        sets.write(BlockSetRequest {
            dimension,
            pos: bpos,
            new_state: BlockStateId::AIR,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
        dirty_bounds = Some(match dirty_bounds {
            Some((lo_x, lo_z, hi_x, hi_z)) => (
                lo_x.min(vhit.voxel[0]),
                lo_z.min(vhit.voxel[2]),
                hi_x.max(vhit.voxel[0]),
                hi_z.max(vhit.voxel[2]),
            ),
            None => (vhit.voxel[0], vhit.voxel[2], vhit.voxel[0], vhit.voxel[2]),
        });
        for &session in sessions {
            packets.write(to(
                session,
                PacketPayload::LevelEvent(ClientboundLevelEvent {
                    effect: LEVEL_EVENT_BLOCK_BREAK,
                    pos: bpos,
                    effect_data: i32::from(old_state.number()),
                    global: false,
                }),
            ));
        }
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                pos: vhit.pos.to_array(),
                normal: vhit.normal.to_array(),
                material_class: VoxelMaterialClass::Glass.wire_tag(),
                ammo_id: 0,
                penetrated: true,
                exit_pos: Some((vhit.pos + seg_dir * 0.25).to_array()),
                break_block: true,
            }),
        );
    }
    if shattered > 0 {
        if proj.state.alive {
            proj.state.vel *= GLASS_PENETRATION_VEL_MULT.powi(shattered as i32);
        }
        if let (Some(atlas), Some((lo_x, lo_z, hi_x, hi_z))) = (map_atlas, dirty_bounds) {
            atlas.mark_dirty_rect(lo_x, lo_z, hi_x, hi_z);
        }
    }
}

fn jammer_projectile_damage(caliber_mm: f32) -> f32 {
    if !caliber_mm.is_finite() || caliber_mm <= 0.0 {
        return 0.0;
    }
    if caliber_mm <= 9.0 {
        20.0
    } else if caliber_mm <= 15.0 {
        45.0
    } else {
        60.0
    }
}

fn find_earliest_jammer_hit(
    obbs: &[EwJammerObb],
    origin: glam::DVec3,
    dir: glam::DVec3,
    max_dist: f64,
    ignore_vehicle_id: Option<u32>,
) -> Option<(EwJammerObb, f64, glam::Vec3)> {
    let mut best: Option<(EwJammerObb, f64, glam::Vec3)> = None;
    for &obb in obbs {
        if ignore_vehicle_id.is_some_and(|vid| vid != 0 && obb.attach_vehicle_id == vid) {
            continue;
        }
        if let Some((t, normal)) = ray_hit_jammer_obb(&obb, origin, dir, max_dist)
            && best.as_ref().is_none_or(|(_, bt, _)| t < *bt)
        {
            best = Some((obb, t, normal));
        }
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn apply_projectile_jammer_hit(
    ew_jammers: Option<&mut EwJammerRegistry>,
    jammer_obbs: &mut Vec<EwJammerObb>,
    vehicles: &mut Query<(Entity, &mut Vehicle)>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    projectile_id: u32,
    hit_pos: glam::DVec3,
    normal: glam::Vec3,
    in_dir: glam::Vec3,
    caliber_mm: f32,
    tnt_eq_kg: f32,
    obb: EwJammerObb,
    damage: f32,
    emit_impact: bool,
) {
    if let Some(reg) = ew_jammers
        && reg.apply_damage(obb.jammer_id, damage)
    {
        jammer_obbs.retain(|entry| entry.jammer_id != obb.jammer_id);
        if obb.attach_vehicle_id != 0 {
            for (_, mut v) in vehicles.iter_mut() {
                if v.id == obb.attach_vehicle_id {
                    v.ew_jammer_mounted = reg.vehicle_has_mounted_jammer(v.id);
                    break;
                }
            }
        }
    }
    if emit_impact {
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                projectile_id,
                pos: hit_pos.to_array(),
                normal: normal.to_array(),
                kind: ImpactKind::NonPenetration,
                hit_vehicle_id: (obb.attach_vehicle_id != 0).then_some(obb.attach_vehicle_id),
                in_dir: in_dir.to_array(),
                caliber_mm: caliber_mm.max(0.0),
                tnt_eq_kg: tnt_eq_kg.max(0.0),
            }),
        );
    }
}

pub(crate) fn apply_explosion_jammer_damage(
    mut reader: MessageReader<ExplosionRequest>,
    mut ew_jammers: Option<ResMut<EwJammerRegistry>>,
    mut vehicles: Query<&mut Vehicle>,
) {
    let Some(registry) = ew_jammers.as_deref_mut() else {
        reader.clear();
        return;
    };
    let mut any_destroyed = false;
    for req in reader.read() {
        let destroyed =
            registry.apply_explosion_damage(req.center, req.blast_radius_m, req.blast_power);
        if !destroyed.is_empty() {
            any_destroyed = true;
        }
    }
    if any_destroyed {
        for mut v in &mut vehicles {
            let has_jammer = registry.vehicle_has_mounted_jammer(v.id);
            if v.ew_jammer_mounted != has_jammer {
                v.ew_jammer_mounted = has_jammer;
            }
        }
    }
}

fn vehicle_mg_corpse_impulse(seg_dir: glam::DVec3, safe_cal: f32) -> glam::Vec3 {
    let horiz = glam::Vec3::new(seg_dir.x as f32, 0.0, seg_dir.z as f32).normalize_or_zero();
    let kb_scale = if safe_cal >= 20.0 {
        2.6
    } else if safe_cal >= 12.0 {
        2.0
    } else {
        1.3
    };
    (horiz * kb_scale).clamp_length_max(2.8)
}

#[allow(clippy::too_many_arguments)]
pub fn step_projectiles(
    dimension: Single<Entity, With<Dimension>>,
    catalog: Res<VehicleCatalog>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut tick_broken: ResMut<TickBrokenBlocks>,
    mut next_ids: ResMut<NextIds>,
    mut active: ResMut<ActiveProjectiles>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
    mut ragdoll_npcs: Query<(Entity, &mut RagdollNpc)>,
    mut player_corpses: Query<(Entity, &mut PlayerCorpseEntity)>,
    mut unseated_players: UnseatedPlayerQuery<'_, '_>,
    seated_players: Query<(Entity, &Owner, &VehicleOccupant), With<Player>>,
    mut explosions: MessageWriter<ExplosionRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    mut aux: BallisticsAuxParams<'_>,
) {
    if active.0.is_empty() {
        if let Some(timer) = aux.guided_timer.as_deref_mut() {
            timer.0 = 0.0;
        }
        return;
    }

    let dt = FIXED_TICK_DT_S;
    let emitted_tick = aux
        .intel
        .as_deref()
        .map_or(0, TacticalIntelState::server_tick);
    let view = world.get(*dimension);
    let sessions: Vec<PlayerSession> = unseated_players
        .iter()
        .map(|(_, o, ..)| o.0)
        .chain(seated_players.iter().map(|(_, o, _)| o.0))
        .collect();

    // Collect lightweight vehicle broadphase descriptors once per tick; compute full
    // BoneWorldTransforms lazily only when a vehicle carries an EW jammer or a projectile
    // enters its broadphase sphere.
    let mut cached_vehicles: Vec<CachedVehiclePose> = vehicles
        .iter()
        .filter_map(|(veh_entity, v)| {
            let (spec, geo) = (catalog.get(&v.spec_id)?, catalog.geo(&v.spec_id)?);
            let bones = if let Some(reg) = aux.ew_jammers.as_deref_mut()
                && reg.vehicle_has_mounted_jammer(v.id)
            {
                let b = compute_vehicle_bones(geo, spec, v);
                reg.sync_mounted_poses_from_bones(v.id, &b, v.chassis.yaw_rad);
                Some(b)
            } else {
                None
            };
            Some(CachedVehiclePose {
                entity: veh_entity,
                id: v.id,
                spec_id: v.spec_id.clone(),
                center: v.chassis.pos + glam::DVec3::new(0.0, 1.5, 0.0),
                bones,
            })
        })
        .collect();

    let total_npcs = ragdoll_npcs.iter().len();
    let use_npc_spatial = aux
        .npc_spatial
        .as_deref()
        .is_some_and(|sp| total_npcs > 0 && sp.npc_count() == total_npcs);
    let mut npc_candidates: Vec<SpatialNpcRef> = Vec::new();

    let mut jammer_obbs = aux
        .ew_jammers
        .as_deref()
        .map_or_else(Vec::new, EwJammerRegistry::active_jammer_obbs);

    let mut spawned_fragments: Vec<ActiveProjectile> = Vec::new();
    let mut shrapnel_decals: Vec<BlockDecalEntry> = Vec::new();
    let mut seen_decal_faces: HashSet<([i32; 3], u8)> = HashSet::new();
    let mut frag_impact_count = 0_usize;
    let mut frag_flesh_impact_count = 0_usize;

    for proj in &mut active.0 {
        if !proj.state.alive {
            continue;
        }
        let active_laser_spot = proj
            .state
            .guidance
            .as_ref()
            .filter(|g| g.mode == GuidanceMode::LaserDesignatorPn)
            .and_then(|g| {
                aux.intel.as_deref().and_then(|intel| {
                    intel.nearest_laser_spot(
                        proj.owner_team_id,
                        g.target_pos,
                        f64::from(g.laser_capture_radius_m),
                    )
                })
            });
        let pre_step_speed = proj.state.vel.length() as f32;
        let _ = step_guided_projectile(&mut proj.state, dt, active_laser_spot);
        if let Some(ripples) = aux.smoke_ripples.as_deref_mut() {
            ripples.push_streak(proj.state.prev_pos, proj.state.pos);
        }
        let seg = proj.state.pos - proj.state.prev_pos;
        let orig_seg_len = seg.length();
        if orig_seg_len <= 1e-9 || !orig_seg_len.is_finite() {
            if proj.state.age_s > proj.max_age_s {
                proj.state.alive = false;
            }
            continue;
        }
        let seg_dir = seg / orig_seg_len;
        let mut seg_len = orig_seg_len;
        let post_step_speed = proj.state.vel.length() as f32;
        let impact_speed = post_step_speed;
        let speed_at_t = |t_hit: f64| -> f32 {
            let frac = (t_hit / orig_seg_len).clamp(0.0, 1.0) as f32;
            (pre_step_speed + (post_step_speed - pre_step_speed) * frac).max(1.0)
        };

        // March up to 4 shatterable glass blocks along the swept segment before finding the first
        // stopping solid voxel (unreached glass behind a closer vehicle/entity is rolled back).
        let mut pending_glass: Vec<(VoxelRayHit, BlockStateId)> = Vec::new();
        let loaded_voxel = match (view.as_ref(), blocks.as_deref()) {
            (Some(dim_view), Some(blocks_ref)) => {
                let can_shatter_glass = proj.shell.kind != ShellKind::SmokeShell;
                let mut march_origin = proj.state.prev_pos;
                let mut march_dist = 0.0_f64;
                let mut solid_hit: Option<VoxelRayHit> = None;
                for _ in 0..=MAX_GLASS_SHATTERS_PER_PROJ_TICK {
                    let rem = seg_len - march_dist;
                    if rem <= 1e-6 {
                        break;
                    }
                    let Some(mut step_hit) = raycast_voxels_ballistic(
                        dim_view,
                        blocks_ref,
                        Some(&tick_broken.0),
                        march_origin,
                        seg_dir,
                        rem,
                    ) else {
                        break;
                    };
                    let local_dist = step_hit.dist;
                    let total_dist = march_dist + local_dist;
                    step_hit.dist = total_dist;
                    let bpos = BlockPos::new(step_hit.voxel[0], step_hit.voxel[1], step_hit.voxel[2]);
                    let glass_state = if can_shatter_glass {
                        dim_view
                            .block(bpos)
                            .ok()
                            .filter(|&st| is_shatterable_glass_state(blocks_ref, st))
                    } else {
                        None
                    };
                    if let Some(old_state) = glass_state {
                        if pending_glass.len() < MAX_GLASS_SHATTERS_PER_PROJ_TICK {
                            tick_broken.0.insert(step_hit.voxel);
                            pending_glass.push((step_hit, old_state));
                            march_dist = (march_dist + local_dist.max(1e-4)).min(seg_len);
                            march_origin = proj.state.prev_pos + seg_dir * march_dist;
                            continue;
                        }
                        // Cap at 4 shattered glass blocks per tick per projectile; pause just before
                        // the 5th glass block so flight continues cleanly through it on the next tick.
                        let clamp_dist = (total_dist - 0.02).max(0.0);
                        proj.state.pos = proj.state.prev_pos + seg_dir * clamp_dist;
                        seg_len = clamp_dist;
                        break;
                    }
                    solid_hit = Some(step_hit);
                    break;
                }
                solid_hit
            }
            _ => None,
        };
        let fallback_ground =
            unloaded_ground_hit(proj.state.prev_pos, proj.state.pos, seg_len, |bx, bz| {
                is_unloaded_ground_column(view.as_ref(), bx, bz)
            });
        let best_voxel = match (loaded_voxel, fallback_ground) {
            (Some(v), Some(g)) => Some(if v.dist <= g.dist { v } else { g }),
            (Some(v), None) => Some(v),
            (None, Some(g)) => Some(g),
            (None, None) => None,
        };
        let mut glass_commit_dist = seg_len;

        // Earliest unseated player hit.
        let frag_radius = if proj.is_fragment {
            proj.fragment_meta
                .map_or(0.0, |m| f64::from(m.hitbox_radius_m.max(0.0)))
        } else {
            0.0
        };
        let mut posed_surface = None;
        let mut best_player: Option<(Entity, f64, glam::DVec3, f32, PlayerStance)> = None;
        for (p_entity, owner, tf, med, _, stance_opt, gm) in &unseated_players {
            if med.0.life_state == LifeState::Dead || is_invulnerable_gamemode(gm) {
                continue;
            }
            let downed = matches!(med.0.life_state, LifeState::Downed { .. });
            let stance = if downed {
                PlayerStance::Prone
            } else {
                stance_opt.map_or(PlayerStance::Standing, |s| s.controller.current)
            };
            let (h, body_r) = player_projectile_capsule_dims(stance, downed);
            let foot = glam::DVec3::from_array(tf.translation.to_array());
            // Swept-radius fragments require the capsule fallback (skin_contact is zero-radius).
            let contact = crate::medical_plugin::pose::avatar_contact(
                aux.treatment_bodies
                    .as_deref()
                    .filter(|_| !downed && stance != PlayerStance::Prone && !proj.is_fragment),
                player_network_id(owner.0) as u32,
                foot,
                proj.state.prev_pos,
                proj.state.pos,
                || {
                    if proj.is_fragment {
                        ray_segment_swept_capsule_hit(
                            proj.state.prev_pos,
                            seg_dir,
                            seg_len,
                            tf.translation,
                            h,
                            body_r,
                            frag_radius,
                        )
                    } else if stance == PlayerStance::Prone && !downed {
                        let s0_yaw = s0_yaw_from_mc_yaw_deg(tf.rotation.yaw());
                        ray_segment_prone_obb_hit(
                            proj.state.prev_pos,
                            seg_dir,
                            seg_len,
                            foot,
                            s0_yaw,
                        )
                    } else {
                        ray_segment_capsule_hit(
                            proj.state.prev_pos,
                            seg_dir,
                            seg_len,
                            tf.translation,
                            h,
                            body_r,
                        )
                    }
                },
            );
            if let Some((t, surface)) = contact
                && best_player.as_ref().is_none_or(|(_, pt, _, _, _)| t < *pt)
            {
                posed_surface = surface;
                best_player = Some((p_entity, t, foot, tf.rotation.yaw(), stance));
            }
        }

        // Earliest ragdoll NPC hit (living NPCs for all rounds; non-obliterated corpses for shrapnel,
        // heavy cannon/explosives, and >= 7.62 mm vehicle-mounted MGs).
        let is_heavy_apfsds = !proj.is_fragment
            && proj.shell.kind == ShellKind::Apfsds
            && proj.shell.caliber_mm >= 40.0;
        let is_veh_mg_corpse_round = !proj.is_fragment
            && proj.shell.kind != ShellKind::SmokeShell
            && proj.shell.caliber_mm >= 7.62;
        let can_hit_corpse =
            proj.is_fragment || shell_can_hit_dead_corpse(&proj.shell) || is_veh_mg_corpse_round;
        let npc_max_dist = best_voxel
            .as_ref()
            .map_or(seg_len, |h| h.dist.clamp(0.0, seg_len));
        let mut best_npc: Option<(Entity, f64)> = None;
        let mut apfsds_npc_hits: Vec<(Entity, f64)> = Vec::new();
        if total_npcs > 0 {
            let mut test_npc = |n_entity: Entity, npc: &RagdollNpc| {
                if npc.is_obliterated() || (npc.is_dead() && !can_hit_corpse) {
                    return;
                }
                let hit_t = if (proj.is_fragment || (is_veh_mg_corpse_round && npc.is_dead()))
                    && !matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning)
                {
                    ray_segment_corpse_obb_hit(
                        proj.state.prev_pos,
                        seg_dir,
                        npc_max_dist,
                        npc.pos,
                        npc.lean_dir_rad,
                    )
                } else {
                    let (h, r) = npc.capsule_dimensions();
                    let foot = bevy_math::DVec3::new(npc.pos.x, npc.pos.y, npc.pos.z);
                    if proj.is_fragment {
                        ray_segment_swept_capsule_hit(
                            proj.state.prev_pos,
                            seg_dir,
                            npc_max_dist,
                            foot,
                            h,
                            r,
                            frag_radius,
                        )
                    } else {
                        ray_segment_capsule_hit(
                            proj.state.prev_pos,
                            seg_dir,
                            npc_max_dist,
                            foot,
                            h,
                            r,
                        )
                    }
                };
                if let Some(t) = hit_t {
                    if is_heavy_apfsds {
                        apfsds_npc_hits.push((n_entity, t));
                    } else if best_npc.as_ref().is_none_or(|(_, nt)| t < *nt) {
                        best_npc = Some((n_entity, t));
                    }
                }
            };

            if use_npc_spatial
                && let Some(sp) = aux.npc_spatial.as_deref()
            {
                let npc_mid = proj.state.prev_pos + seg_dir * (npc_max_dist * 0.5);
                let npc_radius = npc_max_dist * 0.5 * seg_dir.x.hypot(seg_dir.z) + 2.5;
                sp.query_npcs_within(npc_mid, npc_radius, &mut npc_candidates);
                for cand in &npc_candidates {
                    if let Ok((n_entity, npc)) = ragdoll_npcs.get(cand.entity) {
                        test_npc(n_entity, npc);
                    }
                }
            } else {
                for (n_entity, npc) in &ragdoll_npcs {
                    test_npc(n_entity, npc);
                }
            }
        }

        let mut best_frag_corpse: Option<(Entity, f64)> = None;
        if proj.is_fragment {
            for (c_entity, corpse) in &player_corpses {
                if (corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED) != 0 {
                    continue;
                }
                let corpse_pos = glam::DVec3::new(corpse.pos.x, corpse.pos.y, corpse.pos.z);
                if let Some(t) = ray_segment_corpse_obb_hit(
                    proj.state.prev_pos,
                    seg_dir,
                    seg_len,
                    corpse_pos,
                    corpse.lean_dir_rad,
                ) && best_frag_corpse.as_ref().is_none_or(|(_, ct)| t < *ct)
                {
                    best_frag_corpse = Some((c_entity, t));
                }
            }
        }

        let tw = best_voxel.as_ref().map_or(f64::INFINITY, |h| h.dist);
        let tp = best_player
            .as_ref()
            .map_or(f64::INFINITY, |(_, t, _, _, _)| *t);
        let tn = best_npc.as_ref().map_or(f64::INFINITY, |(_, t)| *t);
        let tc = best_frag_corpse.as_ref().map_or(f64::INFINITY, |(_, t)| *t);

        if proj.is_fragment {
            // Lightweight physical shrapnel fragment: never triggers explosions, X-ray popups, or recursive fragments.
            let max_veh_dist = seg_len.min(tw).min(tp).min(tn);
            let ignore_frag_vid = (proj.state.age_s <= dt * 1.5)
                .then_some(proj.ignore_vehicle_id)
                .flatten();
            let best_jammer_frag = find_earliest_jammer_hit(
                &jammer_obbs,
                proj.state.prev_pos,
                seg_dir,
                max_veh_dist,
                ignore_frag_vid,
            );
            let veh_limit = best_jammer_frag.map_or(max_veh_dist, |(_, t, _)| t);
            let mut broadphase_hits: Vec<(f64, usize)> = Vec::new();
            for (veh_idx, veh) in cached_vehicles.iter().enumerate() {
                if proj.state.age_s <= dt * 1.5 && proj.ignore_vehicle_id == Some(veh.id) {
                    continue;
                }
                if let Some(t_proj) =
                    segment_hits_vehicle_sphere(proj.state.prev_pos, seg_dir, veh_limit, veh.center)
                {
                    broadphase_hits.push((t_proj, veh_idx));
                }
            }
            broadphase_hits.sort_by(|a, b| a.0.total_cmp(&b.0));

            let frag_params = proj
                .fragment_meta
                .map_or_else(FragmentHitParams::default, |meta| {
                    let speed_ratio =
                        (impact_speed / meta.initial_speed_mps.max(1.0)).clamp(0.05, 1.25);
                    FragmentHitParams {
                        mass_g: meta.mass_g.max(0.0),
                        speed_mps: impact_speed.max(1.0),
                        rha_pen_mm: meta.rha_pen_mm.max(0.0) * speed_ratio,
                    }
                });

            let mut hit_vehicle = false;
            for &(_, veh_idx) in &broadphase_hits {
                if !ensure_vehicle_bones(&mut cached_vehicles[veh_idx], &catalog, &vehicles) {
                    continue;
                }
                let veh = &cached_vehicles[veh_idx];
                let Some(bones) = veh.bones.as_ref() else {
                    continue;
                };
                if let Ok((_, mut target)) = vehicles.get_mut(veh.entity)
                    && let Some(spec) = catalog.get(&veh.spec_id)
                    && let Some(fhit) = resolve_fragment_vehicle_hit_with_params(
                        spec,
                        &mut target.damage,
                        bones,
                        proj.state.prev_pos,
                        seg_dir,
                        veh_limit as f32,
                        frag_params,
                        proj.seed ^ u64::from(veh.id),
                    )
                {
                    if frag_impact_count < MAX_FRAGMENT_IMPACTS_PER_TICK {
                        frag_impact_count += 1;
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                                projectile_id: proj.id,
                                pos: fhit.entry_world.to_array(),
                                normal: fhit.normal_world.to_array(),
                                kind: fhit.kind,
                                hit_vehicle_id: Some(veh.id),
                                in_dir: seg_dir.as_vec3().to_array(),
                                caliber_mm: 0.0,
                                tnt_eq_kg: 0.0,
                            }),
                        );
                    }
                    glass_commit_dist = (fhit.entry_world - proj.state.prev_pos)
                        .dot(seg_dir)
                        .clamp(0.0, seg_len);
                    proj.state.alive = false;
                    hit_vehicle = true;
                    break;
                }
            }

            if !hit_vehicle && let Some((obb, t_jam, norm_jam)) = best_jammer_frag {
                let mut rng = proj.seed ^ 0xA5A5_5A5A_1111_2222;
                let speed_scale = proj.fragment_meta.map_or(1.0, |meta| {
                    (impact_speed / meta.initial_speed_mps.max(1.0)).clamp(0.2, 1.2)
                });
                let dmg = (12.0 + next_unit_f32(&mut rng) * 13.0) * speed_scale;
                let hit_pos = proj.state.prev_pos + seg_dir * t_jam;
                let emit = frag_impact_count < MAX_FRAGMENT_IMPACTS_PER_TICK;
                if emit {
                    frag_impact_count += 1;
                }
                apply_projectile_jammer_hit(
                    aux.ew_jammers.as_deref_mut(),
                    &mut jammer_obbs,
                    &mut vehicles,
                    &mut packets,
                    &sessions,
                    proj.id,
                    hit_pos,
                    norm_jam,
                    seg_dir.as_vec3(),
                    0.0,
                    0.0,
                    obb,
                    dmg,
                    emit,
                );
                glass_commit_dist = t_jam;
                proj.state.alive = false;
                hit_vehicle = true;
            }

            if !hit_vehicle {
                let mut rng = proj.seed ^ 0x9E37_79B9_7F4A_7C15;
                let calc_frag_dmg_and_pen = |t_hit: f64, rng_s: &mut u64| -> (f32, f32) {
                    let hit_spd = speed_at_t(t_hit);
                    if let Some(meta) = proj.fragment_meta {
                        let ratio = (hit_spd / meta.initial_speed_mps.max(1.0)).clamp(0.05, 1.25);
                        let dmg = (14.0 + 1.4 * meta.mass_g.max(0.0)) * ratio.powf(1.15);
                        let pen = meta.rha_pen_mm.max(0.0) * ratio;
                        (dmg, pen)
                    } else {
                        (18.0 + next_unit_f32(rng_s) * 16.0, 2.0)
                    }
                };

                if tn <= tp && tn <= tc && tn <= tw && tn.is_finite() {
                    if let Some((n_entity, t_hit)) = best_npc
                        && let Ok((_, mut npc)) = ragdoll_npcs.get_mut(n_entity)
                    {
                        let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                        let (frag_dmg, rha_pen) = calc_frag_dmg_and_pen(t_hit, &mut rng);
                        let (_, surface) = apply_shrapnel_hit_to_npc_armored(
                            &mut npc, hit_pos, seg_dir, frag_dmg, rha_pen,
                        );
                        if frag_flesh_impact_count < MAX_FRAGMENT_FLESH_IMPACTS_PER_TICK {
                            frag_flesh_impact_count += 1;
                            let mat_class = if surface == ArmorSurfaceResult::StoppedByArmor {
                                VoxelMaterialClass::MetalArmor.wire_tag()
                            } else {
                                MATERIAL_CLASS_FLESH
                            };
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                                    pos: hit_pos.to_array(),
                                    normal: (-seg_dir).as_vec3().to_array(),
                                    material_class: mat_class,
                                    ammo_id: 0,
                                    penetrated: false,
                                    exit_pos: None,
                                    break_block: false,
                                }),
                            );
                        }
                        glass_commit_dist = t_hit;
                        proj.state.alive = false;
                    }
                } else if tp <= tc && tp <= tw && tp.is_finite() {
                    if let Some((p_entity, t_hit, p_foot, p_yaw_deg, p_stance)) = best_player {
                        let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                        let (frag_dmg, rha_pen) = calc_frag_dmg_and_pen(t_hit, &mut rng);
                        let s0_yaw = s0_yaw_from_mc_yaw_deg(p_yaw_deg);
                        let anat = posed_surface.unwrap_or_else(|| {
                            resolve_anatomical_hit_for_stance(
                                p_foot.to_array(),
                                s0_yaw,
                                p_stance,
                                hit_pos.to_array(),
                                seg_dir.as_vec3().to_array(),
                            )
                        });
                        let ball_input = BallisticHitInput {
                            zone: anat.zone,
                            surface_side: anat.surface_side,
                            surface_u: anat.surface_u,
                            surface_v: anat.surface_v,
                            caliber_mm: 4.5,
                            pen_power: (rha_pen.max(0.0) * 3.5).clamp(0.0, 60.0),
                            flesh_damage: frag_dmg,
                            armor_damage: (frag_dmg * 0.35).clamp(1.0, 25.0),
                            bleed_chance: 0.85,
                            fracture_chance: 0.15,
                            cause: DamageCause::Shrapnel,
                        };
                        let (eff_dmg, cause, wound_params, surface, armor_event) =
                            if let Ok((_, p_owner, _, _, Some(mut armor), _, _)) =
                                unseated_players.get_mut(p_entity)
                            {
                                let (graze_deg, surf_normal) = estimate_armor_graze_angle_deg(
                                    anat.zone,
                                    anat.surface_side,
                                    anat.surface_u,
                                    anat.surface_v,
                                    s0_yaw,
                                    glam::Vec3::new(
                                        seg_dir.x as f32,
                                        seg_dir.y as f32,
                                        seg_dir.z as f32,
                                    ),
                                );
                                let eval = evaluate_armored_hit_with_angle(
                                    &mut armor.0,
                                    ball_input,
                                    graze_deg,
                                    next_unit_f32(&mut rng),
                                );
                                let ev_msg = eval.surface.wire_outcome().map(|outcome| {
                                    ArmorImpactEventMsg {
                                        target_entity_id: player_network_id(p_owner.0) as u32,
                                        body_zone: anat.zone.wire_index(),
                                        outcome,
                                        material: eval.hit_material.map_or(0, |m| m.wire_tag()),
                                        pos: hit_pos.to_array(),
                                        normal: surf_normal.to_array(),
                                    }
                                });
                                if matches!(
                                    eval.surface,
                                    ArmorSurfaceResult::StoppedByArmor
                                        | ArmorSurfaceResult::RicochetedOffArmor
                                ) {
                                    (
                                        eval.effective_damage,
                                        DamageCause::BluntImpact,
                                        Some(BallisticWoundParams {
                                            bleed_chance: 0.0,
                                            fracture_chance: 0.0,
                                            rng_unit: 0.99,
                                        }),
                                        eval.surface,
                                        ev_msg,
                                    )
                                } else {
                                    (
                                        eval.effective_damage,
                                        DamageCause::Shrapnel,
                                        None,
                                        eval.surface,
                                        ev_msg,
                                    )
                                }
                            } else {
                                (
                                    frag_dmg,
                                    DamageCause::Shrapnel,
                                    None,
                                    ArmorSurfaceResult::Unarmored,
                                    None,
                                )
                            };
                        if surface != ArmorSurfaceResult::RicochetedOffArmor {
                            med_damage.write(PlayerMedicalDamageEvent {
                                player: p_entity,
                                hit: anat,
                                damage: eff_dmg,
                                cause,
                                caliber_mm: 0.0,
                                overpressure_kpa: 0.0,
                                blast_dist_m: 100.0,
                                impulse: (seg_dir.as_vec3() * 1.4 + glam::Vec3::Y * 0.4).to_array(),
                                ballistic_wound: wound_params,
                                shrapnel_rng_unit: Some(next_unit_f32(&mut rng)),
                            });
                        }
                        if let Some(a_msg) = armor_event {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::ArmorImpactEvent(a_msg),
                            );
                        }
                        if frag_flesh_impact_count < MAX_FRAGMENT_FLESH_IMPACTS_PER_TICK {
                            frag_flesh_impact_count += 1;
                            let mat_class = if matches!(
                                surface,
                                ArmorSurfaceResult::StoppedByArmor
                                    | ArmorSurfaceResult::RicochetedOffArmor
                            ) {
                                VoxelMaterialClass::MetalArmor.wire_tag()
                            } else {
                                MATERIAL_CLASS_FLESH
                            };
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                                    pos: hit_pos.to_array(),
                                    normal: (-seg_dir).as_vec3().to_array(),
                                    material_class: mat_class,
                                    ammo_id: 0,
                                    penetrated: false,
                                    exit_pos: None,
                                    break_block: false,
                                }),
                            );
                        }
                        glass_commit_dist = t_hit;
                        proj.state.alive = false;
                    }
                } else if tc <= tw && tc.is_finite() {
                    if let Some((c_entity, t_hit)) = best_frag_corpse
                        && let Ok((_, mut corpse)) = player_corpses.get_mut(c_entity)
                    {
                        let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                        let imp = (seg_dir.as_vec3() * 0.95 + glam::Vec3::Y * 0.18).to_array();
                        if let Some(upd) = apply_corpse_kinetic_impulse(&mut corpse, imp) {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::CorpsePostMortemUpdate(upd),
                            );
                        }
                        if frag_flesh_impact_count < MAX_FRAGMENT_FLESH_IMPACTS_PER_TICK {
                            frag_flesh_impact_count += 1;
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                                    pos: hit_pos.to_array(),
                                    normal: (-seg_dir).as_vec3().to_array(),
                                    material_class: MATERIAL_CLASS_FLESH,
                                    ammo_id: 0,
                                    penetrated: false,
                                    exit_pos: None,
                                    break_block: false,
                                }),
                            );
                        }
                        glass_commit_dist = t_hit;
                        proj.state.alive = false;
                    }
                } else if let Some(vhit) = best_voxel {
                    let face = normal_to_mc_face(vhit.normal);
                    let host_full = match (view.as_ref(), blocks.as_deref()) {
                        (Some(dim_view), Some(blocks_ref)) => dim_view
                            .block(BlockPos::new(vhit.voxel[0], vhit.voxel[1], vhit.voxel[2]))
                            .ok()
                            .is_some_and(|st| is_full_cube_decal_host(blocks_ref, st)),
                        _ => true,
                    };
                    if host_full && seen_decal_faces.insert((vhit.voxel, face)) {
                        shrapnel_decals.push(BlockDecalEntry {
                            pos: vhit.voxel,
                            face,
                            kind: DecalKind::ShrapnelChips,
                        });
                    }
                    glass_commit_dist = vhit.dist;
                    proj.state.alive = false;
                }
            }

            commit_pending_glass(
                &mut pending_glass,
                glass_commit_dist,
                *dimension,
                seg_dir,
                proj,
                &mut tick_broken,
                aux.journal.as_deref_mut(),
                aux.map_atlas.as_deref_mut(),
                aux.acoustic_bus.as_deref_mut(),
                &mut aux.sets,
                &mut packets,
                &sessions,
            );

            if proj.state.age_s > proj.max_age_s
                || proj.state.vel.length() < f64::from(FRAGMENT_MIN_SPEED_MPS)
            {
                proj.state.alive = false;
            }
            continue;
        }

        // Primary shell: earliest vehicle hit along swept segment using lazy per-tick bones + broadphase sphere.
        let mut best_vehicle: Option<(usize, f64, glam::Vec3)> = None;
        let mut best_deco_only: Option<(usize, sector0_ballistics::DecoCubeHit)> = None;
        for veh_idx in 0..cached_vehicles.len() {
            if proj.bounces == 0 && cached_vehicles[veh_idx].id == proj.owner_vehicle_id {
                continue;
            }
            if segment_hits_vehicle_sphere(
                proj.state.prev_pos,
                seg_dir,
                seg_len,
                cached_vehicles[veh_idx].center,
            )
            .is_none()
            {
                continue;
            }
            if !ensure_vehicle_bones(&mut cached_vehicles[veh_idx], &catalog, &vehicles) {
                continue;
            }
            let veh = &cached_vehicles[veh_idx];
            let Some(bones) = veh.bones.as_ref() else {
                continue;
            };
            let Some(spec) = catalog.get(&veh.spec_id) else {
                continue;
            };
            if let Some((t_enter, normal_world)) =
                first_vehicle_surface_hit(spec, bones, proj.state.prev_pos, seg_dir)
                && f64::from(t_enter) <= seg_len
            {
                let t = f64::from(t_enter);
                if best_vehicle.as_ref().is_none_or(|(_, bt, _)| t < *bt) {
                    best_vehicle = Some((veh_idx, t, normal_world));
                }
            }
            if let Some(deco_cubes) = catalog.deco_cubes(&veh.spec_id)
                && let Ok((_, target_ro)) = vehicles.get(veh.entity)
            {
                let deco_hits = trace_deco_cubes(
                    deco_cubes,
                    target_ro.destroyed_deco_mask,
                    bones,
                    proj.state.prev_pos,
                    seg_dir,
                    seg_len as f32,
                );
                if let Some(&first_deco) = deco_hits.first()
                    && best_deco_only
                        .as_ref()
                        .is_none_or(|(_, bh)| first_deco.t_enter < bh.t_enter)
                {
                    best_deco_only = Some((veh_idx, first_deco));
                }
            }
        }

        let tv = best_vehicle.as_ref().map_or(f64::INFINITY, |(_, t, _)| *t);

        // Break any deployed/mounted EW jammer domes or individual exterior decorative cubes
        // intersected along the shot ray BEFORE hitting armor/terrain/players.
        let stop_before = tv.min(tw).min(tp).min(tn).min(seg_len);
        let ignore_vid =
            (proj.bounces == 0 && proj.owner_vehicle_id != 0).then_some(proj.owner_vehicle_id);
        if let Some((obb, t_jam, norm_jam)) = find_earliest_jammer_hit(
            &jammer_obbs,
            proj.state.prev_pos,
            seg_dir,
            stop_before + 0.05,
            ignore_vid,
        ) && best_deco_only.is_none_or(|(_, deco)| t_jam <= f64::from(deco.t_enter))
        {
            let dmg = jammer_projectile_damage(proj.shell.caliber_mm);
            let stop_here = proj.shell.caliber_mm < 20.0;
            let hit_pos = proj.state.prev_pos + seg_dir * t_jam;
            let jammer_tnt =
                external_detonation_tnt_kg(&proj.shell, ImpactKind::NonPenetration, false);
            apply_projectile_jammer_hit(
                aux.ew_jammers.as_deref_mut(),
                &mut jammer_obbs,
                &mut vehicles,
                &mut packets,
                &sessions,
                proj.id,
                hit_pos,
                norm_jam,
                seg_dir.as_vec3(),
                proj.shell.caliber_mm,
                jammer_tnt,
                obb,
                dmg,
                stop_here,
            );
            if stop_here {
                proj.state.alive = false;
                commit_pending_glass(
                    &mut pending_glass,
                    t_jam,
                    *dimension,
                    seg_dir,
                    proj,
                    &mut tick_broken,
                    aux.journal.as_deref_mut(),
                    aux.map_atlas.as_deref_mut(),
                    aux.acoustic_bus.as_deref_mut(),
                    &mut aux.sets,
                    &mut packets,
                    &sessions,
                );
                continue;
            }
        }

        if let Some((deco_veh_idx, first_deco)) = best_deco_only
            && f64::from(first_deco.t_enter) <= stop_before + 0.05
        {
            let deco_veh = &cached_vehicles[deco_veh_idx];
            if let Some(deco_bones) = deco_veh.bones.as_ref()
                && let Some(deco_cubes) = catalog.deco_cubes(&deco_veh.spec_id)
                && let Ok((_, mut target)) = vehicles.get_mut(deco_veh.entity)
            {
                let deco_hits = trace_deco_cubes(
                    deco_cubes,
                    target.destroyed_deco_mask,
                    deco_bones,
                    proj.state.prev_pos,
                    seg_dir,
                    (stop_before + 0.35) as f32,
                );
                if proj.shell.caliber_mm < 20.0 {
                    // MG bullets snap the first struck deco piece with metallic sparks and stop there.
                    if let Some(&hit) = deco_hits.first()
                        && f64::from(hit.t_enter) < tv
                    {
                        target.destroyed_deco_mask |= 1_u64 << hit.bit;
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                                projectile_id: proj.id,
                                pos: hit.entry_world.to_array(),
                                normal: hit.normal_world.to_array(),
                                kind: ImpactKind::NonPenetration,
                                hit_vehicle_id: Some(target.id),
                                in_dir: seg_dir.as_vec3().to_array(),
                                caliber_mm: proj.shell.caliber_mm.max(0.0),
                                tnt_eq_kg: 0.0,
                            }),
                        );
                        proj.state.alive = false;
                        commit_pending_glass(
                            &mut pending_glass,
                            f64::from(hit.t_enter),
                            *dimension,
                            seg_dir,
                            proj,
                            &mut tick_broken,
                            aux.journal.as_deref_mut(),
                            aux.map_atlas.as_deref_mut(),
                            aux.acoustic_bus.as_deref_mut(),
                            &mut aux.sets,
                            &mut packets,
                            &sessions,
                        );
                        continue;
                    }
                } else {
                    // Cannon rounds shear through every deco piece on the ray and continue unimpeded into armor/terrain.
                    for hit in deco_hits {
                        target.destroyed_deco_mask |= 1_u64 << hit.bit;
                    }
                }
            }
        }

        // Heavy APFSDS kinetic penetrators over-penetrate soft humanoid targets and continue to
        // impact armor/terrain behind them on the same tick.
        if !apfsds_npc_hits.is_empty() {
            let stop_t = tv.min(tw).min(tp);
            apfsds_npc_hits.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (n_entity, t_hit) in apfsds_npc_hits {
                if t_hit > stop_t {
                    break;
                }
                if let Ok((_, mut npc)) = ragdoll_npcs.get_mut(n_entity) {
                    let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                    apply_projectile_hit_to_npc(
                        &mut npc,
                        &proj.shell,
                        hit_pos,
                        seg_dir,
                        impact_speed.max(1.0),
                        proj.seed,
                    );
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                            projectile_id: proj.id,
                            pos: hit_pos.to_array(),
                            normal: (-seg_dir).as_vec3().to_array(),
                            kind: ImpactKind::Penetration,
                            hit_vehicle_id: None,
                            in_dir: seg_dir.as_vec3().to_array(),
                            caliber_mm: proj.shell.caliber_mm.max(0.0),
                            tnt_eq_kg: 0.0,
                        }),
                    );
                }
            }
        }

        let uav_stop = tv.min(tw).min(tp).min(tn).min(seg_len);
        if let (Some(uav_reg), Some(uav_cat)) =
            (aux.uavs.as_deref_mut(), aux.uav_catalog.as_deref())
            && resolve_projectile_against_uavs(
                uav_reg,
                uav_cat,
                &mut next_ids,
                proj.state.prev_pos,
                seg_dir,
                uav_stop,
                proj.shell.caliber_mm,
                proj.id,
                proj.seed,
                &mut spawned_fragments,
                &mut explosions,
                aux.map_atlas.as_deref_mut(),
                &mut packets,
                &sessions,
            )
        {
            proj.state.alive = false;
            commit_pending_glass(
                &mut pending_glass,
                uav_stop,
                *dimension,
                seg_dir,
                proj,
                &mut tick_broken,
                aux.journal.as_deref_mut(),
                aux.map_atlas.as_deref_mut(),
                aux.acoustic_bus.as_deref_mut(),
                &mut aux.sets,
                &mut packets,
                &sessions,
            );
            continue;
        }

        if tv <= tw && tv <= tp && tv <= tn && tv.is_finite() {
            if let Some((veh_idx, t_hit, norm)) = best_vehicle {
                glass_commit_dist = t_hit;
                let veh_entity = cached_vehicles[veh_idx].entity;
                let veh_spec_id = cached_vehicles[veh_idx].spec_id.clone();
                if let Ok((_, mut target)) = vehicles.get_mut(veh_entity)
                    && let Some(spec) = catalog.get(&veh_spec_id)
                {
                    let entry_world = proj.state.prev_pos + seg_dir * t_hit;
                    let seed = proj.seed ^ u64::from(target.id);
                    let was_on_fire = target.damage.fuel_fire_active;
                    let was_already_dead = target.damage.knocked_out;

                    let hit_outcome = cached_vehicles[veh_idx].bones.as_ref().and_then(|bones| {
                        resolve_vehicle_hit(
                            spec,
                            &mut target.damage,
                            bones,
                            &proj.shell,
                            proj.state.prev_pos,
                            seg_dir,
                            impact_speed.max(1.0),
                            seed,
                        )
                    });
                    if let Some(mut outcome) = hit_outcome {
                        outcome.xray.target_vehicle_id = target.id;
                        let impact_tnt = external_detonation_tnt_kg(
                            &proj.shell,
                            outcome.kind,
                            outcome.ricochet_vel.is_some(),
                        );
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                                projectile_id: proj.id,
                                pos: entry_world.to_array(),
                                normal: norm.to_array(),
                                kind: outcome.kind,
                                hit_vehicle_id: Some(target.id),
                                in_dir: seg_dir.as_vec3().to_array(),
                                caliber_mm: proj.shell.caliber_mm.max(0.0),
                                tnt_eq_kg: impact_tnt,
                            }),
                        );
                        if proj.shell.caliber_mm >= 20.0 {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
                                    vehicle_id: target.id,
                                    parent_bone: outcome.hit_plate_bone.clone(),
                                    local_pos: outcome.hit_local_pos,
                                    local_normal: outcome.hit_local_normal,
                                    caliber_mm: proj.shell.caliber_mm.max(0.0),
                                    kind: outcome.kind,
                                    local_dir: outcome.hit_local_dir,
                                    shell_style: shell_decal_style(&proj.shell),
                                }),
                            );
                        }
                        if let Some(era_pos) = outcome.era_detonated_pos {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: target.id,
                                    kind: VehicleCueKind::EraDetonate,
                                    pos: era_pos.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                        }
                        let victim_sessions: Vec<PlayerSession> = seated_players
                            .iter()
                            .filter(|(_, _, occ)| occ.vehicle_entity == veh_entity)
                            .map(|(_, o, _)| o.0)
                            .collect();
                        if outcome.track_broken_now {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: target.id,
                                    kind: VehicleCueKind::TrackSnap,
                                    pos: entry_world.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::TrackBroken),
                                        pos: target.chassis.pos.to_array(),
                                        intensity: 1.0,
                                    }),
                                );
                            }
                        }
                        if outcome.barrel_damaged_now {
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::CrewVoice(
                                            CrewVoiceKind::BarrelDamaged,
                                        ),
                                        pos: target.chassis.pos.to_array(),
                                        intensity: 1.0,
                                    }),
                                );
                            }
                        }
                        if !was_on_fire && target.damage.fuel_fire_active {
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::FireAlert),
                                        pos: target.chassis.pos.to_array(),
                                        intensity: 1.0,
                                    }),
                                );
                            }
                        }
                        if matches!(
                            outcome.kind,
                            ImpactKind::NonPenetration | ImpactKind::Ricochet
                        ) && proj.shell.caliber_mm >= 40.0
                        {
                            let conc_intensity = (proj.shell.caliber_mm / 120.0).clamp(0.4, 1.0);
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::ConcussionNonPen,
                                        pos: entry_world.to_array(),
                                        intensity: conc_intensity,
                                    }),
                                );
                            }
                        }
                        if !was_already_dead {
                            if let Some(session) = proj.shooter_player {
                                send_sector0_to_player(
                                    &mut packets,
                                    session,
                                    &ServerMessage::XRayHit(outcome.xray),
                                );
                                if proj.shell.caliber_mm >= 20.0 {
                                    let shooter_voice = if outcome.knocked_out_now {
                                        CrewVoiceKind::TargetDestroyed
                                    } else {
                                        match outcome.kind {
                                            ImpactKind::Penetration
                                            | ImpactKind::Blowout
                                            | ImpactKind::TurretToss => CrewVoiceKind::Penetration,
                                            ImpactKind::Ricochet => CrewVoiceKind::Ricochet,
                                            ImpactKind::NonPenetration
                                            | ImpactKind::TerrainBlast => CrewVoiceKind::NonPen,
                                        }
                                    };
                                    send_sector0_to_player(
                                        &mut packets,
                                        session,
                                        &ServerMessage::VehicleCue(VehicleCueMsg {
                                            vehicle_id: proj.owner_vehicle_id,
                                            kind: VehicleCueKind::CrewVoice(shooter_voice),
                                            pos: entry_world.to_array(),
                                            intensity: 1.0,
                                        }),
                                    );
                                }
                            } else {
                                broadcast_sector0(
                                    &mut packets,
                                    sessions.iter().copied(),
                                    &ServerMessage::XRayHit(outcome.xray),
                                );
                            }
                        }

                        if outcome.detach_turret {
                            detach_vehicle_turret(
                                &mut target,
                                &catalog,
                                &mut packets,
                                &sessions,
                                seed,
                            );
                            if let Some(geo) = catalog.geo(&veh_spec_id)
                                && let Some(bones) = cached_vehicles[veh_idx].bones.as_mut()
                            {
                                bones.remove_bone_subtree(geo, &spec.turret.yaw_bone);
                            }
                        }

                        if outcome.knocked_out_now || outcome.crew_blast_damage > 0.0 {
                            let (blast_dmg, is_explosive) = if outcome.crew_blast_damage > 0.0 {
                                (outcome.crew_blast_damage.max(350.0), true)
                            } else {
                                (85.0, false)
                            };
                            let impulse =
                                (seg_dir.as_vec3() * 4.0 + glam::Vec3::Y * 3.0).to_array();
                            for (player_entity, _, occ) in &seated_players {
                                if occ.vehicle_entity == veh_entity {
                                    med_damage.write(PlayerMedicalDamageEvent {
                                        player: player_entity,
                                        hit: AnatomicalHit::default_for(BodyZone::Thorax),
                                        damage: blast_dmg,
                                        cause: if is_explosive {
                                            DamageCause::Blast
                                        } else {
                                            DamageCause::VehicleInterior
                                        },
                                        caliber_mm: proj.shell.caliber_mm,
                                        overpressure_kpa: if outcome.detach_turret {
                                            800.0
                                        } else {
                                            0.0
                                        },
                                        blast_dist_m: if outcome.detach_turret {
                                            1.0
                                        } else {
                                            10.0
                                        },
                                        impulse,
                                        ballistic_wound: None,
                                        shrapnel_rng_unit: None,
                                    });
                                }
                            }
                        }

                        if outcome.ricochet_vel.is_none() {
                            if proj.shell.kind == ShellKind::SmokeShell {
                                spawn_smoke_shell_cloud(
                                    &mut next_ids,
                                    aux.smoke_clouds.as_deref_mut(),
                                    &mut packets,
                                    &sessions,
                                    proj.owner_vehicle_id,
                                    &proj.shell,
                                    entry_world,
                                );
                            } else if let Some((blast_power, max_crater_depth)) =
                                shell_explosion_params(&proj.shell)
                            {
                                // Localized HE/HEAT blast knocks off nearby exterior decorative parts
                                // (bustle bars, smoke tubes, louvers) without stripping the opposite side.
                                if let Some(deco_cubes) = catalog.deco_cubes(&veh_spec_id)
                                    && let Some(bones) = cached_vehicles[veh_idx].bones.as_ref()
                                {
                                    let blast_deco = collect_blast_deco_bits(
                                        deco_cubes,
                                        target.destroyed_deco_mask,
                                        bones,
                                        entry_world,
                                        1.45,
                                    );
                                    target.destroyed_deco_mask |= blast_deco;
                                }
                                emit_shell_explosion(
                                    &mut explosions,
                                    &mut aux.blast_waves,
                                    aux.map_atlas.as_deref_mut(),
                                    &mut packets,
                                    &sessions,
                                    emitted_tick,
                                    entry_world,
                                    seg_dir.as_vec3(),
                                    proj.seed,
                                    proj.shell.explosive_mass_kg,
                                    blast_power,
                                    proj.shell.blast_radius_m,
                                    max_crater_depth,
                                    None,
                                );
                            }
                            spawn_shrapnel_fragments(
                                &mut next_ids,
                                &proj.shell,
                                proj.owner_vehicle_id,
                                entry_world,
                                norm,
                                Some(target.id),
                                seed ^ 0xF1A9_0001,
                                &mut spawned_fragments,
                            );
                        }

                        if let Some(refl_vel) = outcome.ricochet_vel
                            && proj.bounces < 2
                        {
                            let new_id = next_ids.alloc_projectile();
                            proj.id = new_id;
                            proj.state.pos = entry_world + norm.as_dvec3() * 0.08;
                            proj.state.prev_pos = proj.state.pos;
                            proj.state.vel = refl_vel;
                            proj.state.motor_remaining_s = 0.0;
                            proj.state.motor_accel_mps2 = 0.0;
                            proj.state.guidance = None;
                            proj.bounces += 1;
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::ProjectileSpawn(build_projectile_spawn_msg(
                                    new_id,
                                    proj.owner_vehicle_id,
                                    &proj.shell,
                                    &proj.state,
                                    true,
                                )),
                            );
                        } else {
                            proj.state.alive = false;
                        }
                    } else {
                        proj.state.alive = false;
                    }
                }
            }
        } else if tn <= tw && tn <= tp && tn.is_finite() {
            if let Some((n_entity, t_hit)) = best_npc
                && let Ok((_, mut npc)) = ragdoll_npcs.get_mut(n_entity)
            {
                glass_commit_dist = t_hit;
                let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                if npc.is_dead() && !shell_can_hit_dead_corpse(&proj.shell) {
                    // Vehicle-mounted MG / autocannon (>= 7.62 mm) hitting an ALREADY-DEAD NPC:
                    // accumulate post-mortem zone mutilation without ever affecting living entities.
                    let safe_cal = if proj.shell.caliber_mm.is_finite() {
                        proj.shell.caliber_mm.max(0.0)
                    } else {
                        0.0
                    };
                    let zone = classify_npc_hit_zone(&npc, hit_pos);
                    let dmg = if safe_cal >= 20.0 {
                        160.0
                    } else if safe_cal >= 12.0 {
                        90.0
                    } else {
                        42.0
                    };
                    let quadrant = ((proj.seed ^ u64::from(npc.event_seq)) & 0b11) as u8;
                    npc.accumulate_corpse_zone_damage(
                        zone,
                        dmg,
                        safe_cal,
                        1,
                        false,
                        false,
                        quadrant,
                    );
                    let twitch = vehicle_mg_corpse_impulse(seg_dir, safe_cal);
                    let base_vel = if npc.vel.is_finite() {
                        npc.vel.with_y(0.0)
                    } else {
                        glam::Vec3::ZERO
                    };
                    npc.impulse = twitch;
                    npc.vel = (base_vel * 0.20 + twitch * 0.35).clamp_length_max(1.2);
                    npc.bump_event();
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                            pos: hit_pos.to_array(),
                            normal: (-seg_dir).as_vec3().to_array(),
                            material_class: MATERIAL_CLASS_FLESH,
                            ammo_id: 0,
                            penetrated: false,
                            exit_pos: None,
                            break_block: false,
                        }),
                    );
                } else {
                    apply_projectile_hit_to_npc(
                        &mut npc,
                        &proj.shell,
                        hit_pos,
                        seg_dir,
                        impact_speed.max(1.0),
                        proj.seed,
                    );
                }
                if proj.shell.kind == ShellKind::SmokeShell {
                    spawn_smoke_shell_cloud(
                        &mut next_ids,
                        aux.smoke_clouds.as_deref_mut(),
                        &mut packets,
                        &sessions,
                        proj.owner_vehicle_id,
                        &proj.shell,
                        hit_pos,
                    );
                } else if let Some((blast_power, max_crater_depth)) =
                    shell_explosion_params(&proj.shell)
                {
                    emit_shell_explosion(
                        &mut explosions,
                        &mut aux.blast_waves,
                        aux.map_atlas.as_deref_mut(),
                        &mut packets,
                        &sessions,
                        emitted_tick,
                        hit_pos,
                        seg_dir.as_vec3(),
                        proj.seed,
                        proj.shell.explosive_mass_kg,
                        blast_power,
                        proj.shell.blast_radius_m,
                        max_crater_depth,
                        None,
                    );
                }
                let npc_tnt =
                    external_detonation_tnt_kg(&proj.shell, ImpactKind::Penetration, false);
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                        projectile_id: proj.id,
                        pos: hit_pos.to_array(),
                        normal: (-seg_dir).as_vec3().to_array(),
                        kind: ImpactKind::Penetration,
                        hit_vehicle_id: None,
                        in_dir: seg_dir.as_vec3().to_array(),
                        caliber_mm: proj.shell.caliber_mm.max(0.0),
                        tnt_eq_kg: npc_tnt,
                    }),
                );
                proj.state.alive = false;
            }
        } else if tp <= tw && tp.is_finite() {
            if let Some((p_entity, t_hit, p_foot, p_yaw_deg, p_stance)) = best_player {
                glass_commit_dist = t_hit;
                let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                let s0_yaw = s0_yaw_from_mc_yaw_deg(p_yaw_deg);
                let anat_hit = posed_surface.unwrap_or_else(|| {
                    resolve_anatomical_hit_for_stance(
                        p_foot.to_array(),
                        s0_yaw,
                        p_stance,
                        hit_pos.to_array(),
                        seg_dir.as_vec3().to_array(),
                    )
                });
                // Players must NEVER die or get downed from 1 single MG bullet (even Head = 35 HP
                // or a simultaneous Coax 7.62 + CROWS 12.7 tap on Thorax = 85 HP); 20mm+ cannons stay lethal.
                let base_dmg = if proj.shell.caliber_mm >= 20.0 {
                    250.0
                } else if proj.shell.caliber_mm >= 12.0 {
                    26.0
                } else {
                    16.0
                };
                let is_expl =
                    proj.shell.kind != ShellKind::SmokeShell && proj.shell.explosive_mass_kg > 0.1;
                let is_ballistic_round = !is_expl && proj.shell.kind != ShellKind::SmokeShell;

                let (eff_dmg, eff_cause, wound_params, ricocheted, armor_ev) = if is_ballistic_round
                    && let Ok((_, p_owner, _, _, Some(mut armor), _, _)) =
                        unseated_players.get_mut(p_entity)
                {
                    let veh_pen = if proj.shell.caliber_mm >= 20.0 {
                        120.0
                    } else if proj.shell.caliber_mm >= 12.0 {
                        56.0
                    } else {
                        36.0
                    };
                    let ball_input = BallisticHitInput {
                        zone: anat_hit.zone,
                        surface_side: anat_hit.surface_side,
                        surface_u: anat_hit.surface_u,
                        surface_v: anat_hit.surface_v,
                        caliber_mm: proj.shell.caliber_mm.max(5.56),
                        pen_power: veh_pen,
                        flesh_damage: base_dmg,
                        armor_damage: (proj.shell.caliber_mm * 2.2).clamp(12.0, 90.0),
                        bleed_chance: 0.70,
                        fracture_chance: 0.25,
                        cause: DamageCause::Ballistic,
                    };
                    let (graze_deg, surf_normal) = estimate_armor_graze_angle_deg(
                        anat_hit.zone,
                        anat_hit.surface_side,
                        anat_hit.surface_u,
                        anat_hit.surface_v,
                        s0_yaw,
                        glam::Vec3::new(seg_dir.x as f32, seg_dir.y as f32, seg_dir.z as f32),
                    );
                    let mut veh_rng = u64::from(proj.id).wrapping_add(0x9E37_79B9_7F4A_7C15);
                    let eval = evaluate_armored_hit_with_angle(
                        &mut armor.0,
                        ball_input,
                        graze_deg,
                        next_unit_f32(&mut veh_rng),
                    );
                    let ev_msg = eval.surface.wire_outcome().map(|outcome| ArmorImpactEventMsg {
                        target_entity_id: player_network_id(p_owner.0) as u32,
                        body_zone: anat_hit.zone.wire_index(),
                        outcome,
                        material: eval.hit_material.map_or(0, |m| m.wire_tag()),
                        pos: hit_pos.to_array(),
                        normal: surf_normal.to_array(),
                    });
                    let wp = BallisticWoundParams {
                        bleed_chance: eval.bleed_chance,
                        fracture_chance: eval.fracture_chance,
                        rng_unit: if eval.surface == ArmorSurfaceResult::StoppedByArmor {
                            0.99
                        } else {
                            next_unit_f32(&mut veh_rng)
                        },
                    };
                    (
                        eval.effective_damage,
                        eval.effective_cause,
                        Some(wp),
                        eval.surface == ArmorSurfaceResult::RicochetedOffArmor,
                        ev_msg,
                    )
                } else {
                    (
                        base_dmg,
                        if is_expl {
                            DamageCause::Blast
                        } else {
                            DamageCause::Ballistic
                        },
                        None,
                        false,
                        None,
                    )
                };

                if !ricocheted {
                    med_damage.write(PlayerMedicalDamageEvent {
                        player: p_entity,
                        hit: anat_hit,
                        damage: eff_dmg,
                        cause: eff_cause,
                        caliber_mm: proj.shell.caliber_mm,
                        overpressure_kpa: if is_expl && proj.shell.explosive_mass_kg >= 1.5 {
                            700.0
                        } else {
                            0.0
                        },
                        blast_dist_m: 0.5,
                        impulse: (seg_dir.as_vec3() * 3.5 + glam::Vec3::Y * 1.5).to_array(),
                        ballistic_wound: wound_params,
                        shrapnel_rng_unit: None,
                    });
                }
                if let Some(a_msg) = armor_ev {
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::ArmorImpactEvent(a_msg),
                    );
                }
                if proj.shell.kind == ShellKind::SmokeShell {
                    spawn_smoke_shell_cloud(
                        &mut next_ids,
                        aux.smoke_clouds.as_deref_mut(),
                        &mut packets,
                        &sessions,
                        proj.owner_vehicle_id,
                        &proj.shell,
                        hit_pos,
                    );
                } else if let Some((blast_power, max_crater_depth)) =
                    shell_explosion_params(&proj.shell)
                {
                    emit_shell_explosion(
                        &mut explosions,
                        &mut aux.blast_waves,
                        aux.map_atlas.as_deref_mut(),
                        &mut packets,
                        &sessions,
                        emitted_tick,
                        hit_pos,
                        seg_dir.as_vec3(),
                        proj.seed,
                        proj.shell.explosive_mass_kg,
                        blast_power,
                        proj.shell.blast_radius_m,
                        max_crater_depth,
                        Some(p_entity),
                    );
                }
                let player_tnt =
                    external_detonation_tnt_kg(&proj.shell, ImpactKind::Penetration, false);
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                        projectile_id: proj.id,
                        pos: hit_pos.to_array(),
                        normal: (-seg_dir).as_vec3().to_array(),
                        kind: ImpactKind::Penetration,
                        hit_vehicle_id: None,
                        in_dir: seg_dir.as_vec3().to_array(),
                        caliber_mm: proj.shell.caliber_mm.max(0.0),
                        tnt_eq_kg: player_tnt,
                    }),
                );
                proj.state.alive = false;
            }
        } else {
            // Check direct >= 7.62 mm vehicle MG / cannon hits against resting post-mortem `PlayerCorpseEntity` bodies.
            let mut stopped_in_player_corpse = false;
            if proj.shell.kind != ShellKind::SmokeShell && proj.shell.caliber_mm >= 7.62 {
                let safe_cal = if proj.shell.caliber_mm.is_finite() {
                    proj.shell.caliber_mm.max(0.0)
                } else {
                    0.0
                };
                let max_t = seg_len.min(tw);
                for (_, mut corpse) in &mut player_corpses {
                    if (corpse.destroyed_zones_mask & ZONE_BIT_OBLITERATED) != 0 {
                        continue;
                    }
                    let corpse_pos = glam::DVec3::new(corpse.pos.x, corpse.pos.y, corpse.pos.z);
                    let obb_t = ray_segment_corpse_obb_hit(
                        proj.state.prev_pos,
                        seg_dir,
                        max_t,
                        corpse_pos,
                        corpse.lean_dir_rad,
                    );
                    let hit_t = obb_t.or_else(|| {
                        let center = glam::DVec3::new(corpse.pos.x, corpse.pos.y + 0.35, corpse.pos.z);
                        let proj_t = (center - proj.state.prev_pos).dot(seg_dir);
                        if proj_t < 0.0 || proj_t > max_t {
                            return None;
                        }
                        let closest = proj.state.prev_pos + seg_dir * proj_t;
                        ((closest - center).length_squared() <= 0.65 * 0.65).then_some(proj_t)
                    });
                    let Some(t_hit) = hit_t else {
                        continue;
                    };
                    let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                    let zone = classify_lying_corpse_hit_zone(
                        corpse_pos,
                        corpse.lean_dir_rad,
                        hit_pos,
                    );
                    let is_heavy = safe_cal >= sector0_medical::DISMEMBER_CALIBER_MM
                        || (proj.shell.kind.is_explosive() && proj.shell.explosive_mass_kg >= 1.5);
                    if is_heavy {
                        let is_expl = proj.shell.explosive_mass_kg >= 1.5;
                        let imp = (seg_dir.as_vec3() * 12.0 + glam::Vec3::Y * 4.0).to_array();
                        if let Some(upd) = apply_postmortem_corpse_damage(
                            &mut corpse,
                            zone,
                            6.0,
                            if is_expl {
                                DamageCause::Blast
                            } else {
                                DamageCause::Ballistic
                            },
                            safe_cal,
                            if is_expl { 750.0 } else { 0.0 },
                            0.5,
                            imp,
                        ) {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::CorpsePostMortemUpdate(upd),
                            );
                        }
                    } else {
                        let dmg = if safe_cal >= 20.0 {
                            160.0
                        } else if safe_cal >= 12.0 {
                            90.0
                        } else {
                            42.0
                        };
                        let imp = vehicle_mg_corpse_impulse(seg_dir, safe_cal).to_array();
                        let quadrant = ((proj.seed ^ u64::from(corpse.event_seq)) & 0b11) as u8;
                        if let Some(upd) = apply_corpse_ballistic_damage(
                            &mut corpse,
                            zone,
                            dmg,
                            safe_cal,
                            false,
                            false,
                            quadrant,
                            imp,
                        ) {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::CorpsePostMortemUpdate(upd),
                            );
                        }
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
                                pos: hit_pos.to_array(),
                                normal: (-seg_dir).as_vec3().to_array(),
                                material_class: MATERIAL_CLASS_FLESH,
                                ammo_id: 0,
                                penetrated: false,
                                exit_pos: None,
                                break_block: false,
                            }),
                        );
                        if safe_cal < 20.0 {
                            glass_commit_dist = t_hit;
                            proj.state.alive = false;
                            stopped_in_player_corpse = true;
                        }
                    }
                    break;
                }
            }
            if !stopped_in_player_corpse
                && let Some(vhit) = best_voxel
            {
                let kind = if proj.shell.kind == ShellKind::SmokeShell {
                    spawn_smoke_shell_cloud(
                        &mut next_ids,
                        aux.smoke_clouds.as_deref_mut(),
                        &mut packets,
                        &sessions,
                        proj.owner_vehicle_id,
                        &proj.shell,
                        vhit.pos,
                    );
                    ImpactKind::NonPenetration
                } else if let Some((blast_power, max_crater_depth)) =
                    shell_explosion_params(&proj.shell)
                {
                    emit_shell_explosion(
                        &mut explosions,
                        &mut aux.blast_waves,
                        aux.map_atlas.as_deref_mut(),
                        &mut packets,
                        &sessions,
                        emitted_tick,
                        vhit.pos,
                        seg_dir.as_vec3(),
                        proj.seed,
                        proj.shell.explosive_mass_kg,
                        blast_power,
                        proj.shell.blast_radius_m,
                        max_crater_depth,
                        None,
                    );
                    ImpactKind::TerrainBlast
                } else {
                    let face = normal_to_mc_face(vhit.normal);
                    if let Some(decal_kind) = kinetic_terrain_decal_kind(&proj.shell, face) {
                        let host_full = match (view.as_ref(), blocks.as_deref()) {
                            (Some(dim_view), Some(blocks_ref)) => dim_view
                                .block(BlockPos::new(vhit.voxel[0], vhit.voxel[1], vhit.voxel[2]))
                                .ok()
                                .is_some_and(|st| is_full_cube_decal_host(blocks_ref, st)),
                            _ => true,
                        };
                        if host_full && seen_decal_faces.insert((vhit.voxel, face)) {
                            shrapnel_decals.push(BlockDecalEntry {
                                pos: vhit.voxel,
                                face,
                                kind: decal_kind,
                            });
                        }
                    }
                    ImpactKind::NonPenetration
                };
                spawn_shrapnel_fragments(
                    &mut next_ids,
                    &proj.shell,
                    proj.owner_vehicle_id,
                    vhit.pos,
                    vhit.normal,
                    None,
                    proj.seed ^ 0xF1A9_0002,
                    &mut spawned_fragments,
                );
                let voxel_tnt = external_detonation_tnt_kg(&proj.shell, kind, false);
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                        projectile_id: proj.id,
                        pos: vhit.pos.to_array(),
                        normal: vhit.normal.to_array(),
                        kind,
                        hit_vehicle_id: None,
                        in_dir: seg_dir.as_vec3().to_array(),
                        caliber_mm: proj.shell.caliber_mm.max(0.0),
                        tnt_eq_kg: voxel_tnt,
                    }),
                );
                glass_commit_dist = vhit.dist;
                proj.state.alive = false;
            }
        }

        commit_pending_glass(
            &mut pending_glass,
            glass_commit_dist,
            *dimension,
            seg_dir,
            proj,
            &mut tick_broken,
            aux.journal.as_deref_mut(),
            aux.map_atlas.as_deref_mut(),
            aux.acoustic_bus.as_deref_mut(),
            &mut aux.sets,
            &mut packets,
            &sessions,
        );

        if proj.state.age_s > proj.max_age_s {
            proj.state.alive = false;
        }
    }

    if !shrapnel_decals.is_empty() {
        for chunk in shrapnel_decals.chunks(sector0_protocol::limits::MAX_DECAL_BATCH) {
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::BlockDecalBatch(BlockDecalBatchMsg {
                    decals: chunk.to_vec(),
                }),
            );
        }
    }

    active.0.retain(|p| p.state.alive);
    if let Some(timer) = aux.guided_timer.as_deref_mut()
        && tick_guided_batch_timer(&mut timer.0, dt)
    {
        let updates = collect_guided_projectile_updates(&active.0);
        if !updates.is_empty() {
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::ProjectileUpdateBatch(ProjectileUpdateBatchMsg { updates }),
            );
        }
    }
    if !spawned_fragments.is_empty() {
        enforce_fragment_pool_cap(&mut active.0, spawned_fragments.len());
        active
            .0
            .extend(spawned_fragments.into_iter().take(MAX_ACTIVE_FRAGMENTS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY, TacticalIntelState};
    use crate::map_atlas::{DEFAULT_GROUND_Y, MapSurfaceAtlas, flat_ground_cell};
    use glam::{DVec3, Vec3};
    use sector0_ballistics::{
        ActiveGuidance, GuidanceFlightPhase, IndirectArc, IndirectSolveInput,
        aim_dir_from_yaw_pitch, solve_indirect_ballistics, step_guided_projectile,
    };
    use sector0_data::vehicle::{VehicleSpec, parse_vehicle_spec};
    use sector0_protocol::{decode_server, encode_server};

    const ABRAMS_JSON: &str =
        include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");
    const T90M_JSON: &str =
        include_str!("../../../assets/vehicles/t90m_proryv/t90m_proryv.sector0.json");
    const LEO2A7V_JSON: &str =
        include_str!("../../../assets/vehicles/leopard_2a7v/leopard_2a7v.sector0.json");
    const T72B3_JSON: &str = include_str!("../../../assets/vehicles/t72b3/t72b3.sector0.json");
    const T55AM_JSON: &str = include_str!("../../../assets/vehicles/t55am/t55am.sector0.json");
    const PZH_JSON: &str = include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json");
    const MSTA_JSON: &str =
        include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.sector0.json");
    const GRAD_JSON: &str =
        include_str!("../../../assets/vehicles/bm21_grad/bm21_grad.sector0.json");
    const HIMARS_JSON: &str =
        include_str!("../../../assets/vehicles/m142_himars/m142_himars.sector0.json");

    fn load_spec(json: &str) -> VehicleSpec {
        parse_vehicle_spec(json).expect("vehicle spec must parse")
    }

    fn assert_explosion_params(
        spec: &VehicleSpec,
        shell_id: &str,
        expected_power: f32,
        expected_depth: i32,
    ) {
        let shell = spec
            .find_shell(shell_id)
            .unwrap_or_else(|| panic!("missing shell {shell_id} in {}", spec.id));
        let (power, depth) = shell_explosion_params(shell)
            .unwrap_or_else(|| panic!("{shell_id} should produce explosion params"));
        assert!(
            (power - expected_power).abs() < 1e-3,
            "{shell_id}: expected power {expected_power}, got {power}"
        );
        assert_eq!(depth, expected_depth, "{shell_id}: depth mismatch");
    }

    #[test]
    fn shell_explosion_params_matches_all_nine_vehicles_and_skips_smoke_shell() {
        let abrams = load_spec(ABRAMS_JSON);
        let t90m = load_spec(T90M_JSON);
        let leo = load_spec(LEO2A7V_JSON);
        let t72 = load_spec(T72B3_JSON);
        let t55 = load_spec(T55AM_JSON);
        let pzh = load_spec(PZH_JSON);
        let msta = load_spec(MSTA_JSON);
        let grad = load_spec(GRAD_JSON);
        let himars = load_spec(HIMARS_JSON);

        // MBT HE & HEAT rounds across all 5 MBTs.
        assert_explosion_params(&abrams, "m908_he", 4.76, 3);
        assert_explosion_params(&abrams, "m830a1", 3.36, 3);
        assert_explosion_params(&t90m, "3of26_he", 4.76, 3);
        assert_explosion_params(&t90m, "3bk29m_heat", 2.66, 3);
        assert_explosion_params(&leo, "dm11_he", 4.20, 3);
        assert_explosion_params(&leo, "dm12a1_heat", 3.08, 3);
        assert_explosion_params(&t72, "3of26_he", 4.76, 3);
        assert_explosion_params(&t72, "3bk18m_heat", 2.50, 3);
        assert_explosion_params(&t55, "of412_he", 2.50, 3);
        assert_explosion_params(&t55, "3bk17m_heat", 2.50, 3);

        // Artillery & MLRS warheads across all 4 indirect-fire vehicles.
        assert_explosion_params(&grad, "9m22u_122_rocket", 8.84, 3);
        assert_explosion_params(&msta, "3of39_krasnopol_152", 8.96, 3);
        assert_explosion_params(&msta, "3of45_152_he", 10.40, 4);
        assert_explosion_params(&pzh, "m982_excalibur_155", 9.88, 4);
        assert_explosion_params(&pzh, "l15a2_155_he", 10.92, 4);
        assert_explosion_params(&himars, "m31_227_gmlrs", 11.96, 4);

        // Smoke shells, kinetic APFSDS, APHE, and MG bullets (including 12.7mm with 0.002 kg) must return None.
        let dm105 = pzh.find_shell("dm105_155_smoke").unwrap();
        let d4_smoke = msta.find_shell("3d4_152_smoke").unwrap();
        assert_eq!(shell_explosion_params(dm105), None);
        assert_eq!(shell_explosion_params(d4_smoke), None);
        let mut ids = NextIds::default();
        let (cloud_entry, cloud_msg) =
            build_smoke_shell_cloud(&mut ids, 1, dm105, DVec3::new(10.0, -60.0, -400.0))
                .expect("DM105 SmokeShell must spawn a thermal-blocking cloud");
        assert!((cloud_entry.radius_m - 16.0).abs() < 1e-4);
        assert!((cloud_entry.remaining_s - 40.0).abs() < 1e-4);
        assert!(cloud_entry.blocks_thermal);
        assert!(encode_server(&ServerMessage::SmokeCloud(cloud_msg)).is_ok());
        assert_eq!(
            shell_explosion_params(abrams.find_shell("m829a4").unwrap()),
            None
        );
        assert_eq!(
            shell_explosion_params(abrams.find_shell("127x99_m33").unwrap()),
            None
        );
        assert_eq!(
            shell_explosion_params(t55.find_shell("br412d_aphe").unwrap()),
            None
        );

        // Non-finite explosive mass is safely ignored.
        let mut bad = pzh.find_shell("l15a2_155_he").unwrap().clone();
        bad.explosive_mass_kg = f32::NAN;
        assert_eq!(shell_explosion_params(&bad), None);
    }

    #[test]
    fn long_flight_artillery_shell_survives_past_6s_and_guided_batch_encodes_phases() {
        let abrams = load_spec(ABRAMS_JSON);
        let pzh = load_spec(PZH_JSON);
        let msta = load_spec(MSTA_JSON);
        let himars = load_spec(HIMARS_JSON);

        let tank_he = abrams.find_shell("m908_he").unwrap();
        let pzh_he = pzh.find_shell("l15a2_155_he").unwrap();
        let gmlrs = himars.find_shell("m31_227_gmlrs").unwrap();
        let krasnopol = msta.find_shell("3of39_krasnopol_152").unwrap();

        assert!((shell_max_age_s(tank_he) - 6.0).abs() < 1e-4);
        assert!((shell_max_age_s(pzh_he) - 45.0).abs() < 1e-4);
        assert!((shell_max_age_s(krasnopol) - 50.0).abs() < 1e-4);
        assert!((shell_max_age_s(gmlrs) - 60.0).abs() < 1e-4);

        // Solve a 1200 m off-cab GMLRS trajectory and construct an ActiveProjectile with motor + GPS guidance.
        let origin = DVec3::new(0.0, f64::from(GROUND_SURFACE_Y) + 3.0, 0.0);
        let target = DVec3::new(848.528, f64::from(GROUND_SURFACE_Y), -848.528);
        let sol = solve_indirect_ballistics(
            &himars,
            gmlrs,
            &IndirectSolveInput {
                origin,
                target,
                hull_yaw_rad: 0.0,
                arc: IndirectArc::Low,
                charge_index: None,
                is_deployed: true,
                jack_disabled: false,
                fcc_disabled: false,
                aim_bloom: 1.0,
            },
            |_, _| None,
        );
        assert!(
            sol.feasible,
            "1200 m off-cab GMLRS solution must be feasible: {sol:?}"
        );
        let dir = aim_dir_from_yaw_pitch(sol.target_world_yaw_rad, sol.target_pitch_rad);
        let pending = PendingProjectileSpawn::from_shell(1, None, gmlrs.clone(), origin, dir, 1);
        assert_eq!(pending.owner_team_id, TEAM_FRIENDLY);
        assert!((pending.motor_burn_s - 2.8).abs() < 1e-4);
        assert!((pending.motor_accel_mps2 - 72.0).abs() < 1e-4);

        let gdef = gmlrs.guidance.as_ref().expect("GMLRS guidance");
        let active_guidance = ActiveGuidance {
            mode: gdef.mode,
            target_pos: target,
            cep_bias: DVec3::ZERO,
            nav_constant: gdef.nav_constant,
            max_lat_accel_mps2: gdef.max_lat_accel_mps2,
            midcourse_lat_accel_mps2: gdef.midcourse_lat_accel_mps2,
            terminal_dive_angle_deg: gdef.terminal_dive_angle_deg,
            terminal_gate_height_m: gdef.terminal_gate_height_m,
            laser_capture_radius_m: gdef.laser_capture_radius_m,
            expected_flight_time_s: sol.flight_time_s,
            phase: GuidanceFlightPhase::Boost,
            gate_passed: false,
        };
        let state = ProjectileState::from_shell(origin, dir, gmlrs).with_guidance(active_guidance);
        let spawn_msg = build_projectile_spawn_msg(77, 1, gmlrs, &state, false);
        assert!((spawn_msg.drag_coeff - gmlrs.drag_coeff).abs() < 1e-6);
        assert!((spawn_msg.motor_burn_s - 2.8).abs() < 1e-4);
        assert!((spawn_msg.motor_accel_mps2 - 72.0).abs() < 1e-4);
        assert_eq!(spawn_msg.guidance_mode, 1);
        assert_eq!(spawn_msg.projectile_model_id, "rocket_227_gmlrs");
        assert!(encode_server(&ServerMessage::ProjectileSpawn(spawn_msg)).is_ok());

        let mut gmlrs_proj = ActiveProjectile {
            id: 77,
            owner_vehicle_id: 1,
            owner_team_id: TEAM_FRIENDLY,
            shooter_player: None,
            shell: gmlrs.clone(),
            state,
            seed: 1,
            bounces: 0,
            is_fragment: false,
            ignore_vehicle_id: None,
            max_age_s: shell_max_age_s(gmlrs),
            fragment_meta: None,
        };
        // Also keep a regular tank shell alongside it to prove unguided shells are excluded from 0x13.
        let tank_proj = ActiveProjectile {
            id: 78,
            owner_vehicle_id: 1,
            owner_team_id: TEAM_FRIENDLY,
            shooter_player: None,
            shell: tank_he.clone(),
            state: ProjectileState::from_shell(origin, DVec3::NEG_Z, tank_he),
            seed: 2,
            bounces: 0,
            is_fragment: false,
            ignore_vehicle_id: None,
            max_age_s: shell_max_age_s(tank_he),
            fragment_meta: None,
        };

        let mut timer = 0.0_f32;
        let mut saw_phases = [false; 3];
        let mut survived_past_6s = false;
        let mut batch_count = 0_u32;
        let mut hit_unloaded_ground = false;

        for _ in 0..800 {
            let _ = step_guided_projectile(&mut gmlrs_proj.state, FIXED_TICK_DT_S, None);
            if gmlrs_proj.state.age_s > 6.5 && gmlrs_proj.state.alive {
                survived_past_6s = true;
            }
            let seg = gmlrs_proj.state.pos - gmlrs_proj.state.prev_pos;
            if let Some(vhit) = unloaded_ground_hit(
                gmlrs_proj.state.prev_pos,
                gmlrs_proj.state.pos,
                seg.length(),
                |_, _| true,
            ) {
                assert!((vhit.pos.y - f64::from(GROUND_SURFACE_Y)).abs() < 1e-6);
                assert_eq!(vhit.normal, Vec3::Y);
                hit_unloaded_ground = true;
                break;
            }
            if tick_guided_batch_timer(&mut timer, FIXED_TICK_DT_S) {
                let updates =
                    collect_guided_projectile_updates(&[gmlrs_proj.clone(), tank_proj.clone()]);
                assert_eq!(updates.len(), 1, "only guided/motor projectiles enter 0x13");
                assert_eq!(updates[0].projectile_id, 77);
                saw_phases[usize::from(updates[0].flight_phase)] = true;
                batch_count += 1;
                let msg =
                    ServerMessage::ProjectileUpdateBatch(ProjectileUpdateBatchMsg { updates });
                let encoded = encode_server(&msg).expect("0x13 batch encodes");
                assert_eq!(decode_server(&encoded).expect("0x13 batch decodes"), msg);
            }
        }
        assert!(
            survived_past_6s,
            "artillery/MLRS round must survive past 6.0 s"
        );
        assert!(
            hit_unloaded_ground,
            "long-range round must hit unloaded flat ground at y = -60"
        );
        assert!(
            batch_count >= 25,
            "5 Hz timer should emit frequent batches, got {batch_count}"
        );
        assert_eq!(
            saw_phases,
            [true, true, true],
            "GMLRS batch updates must record Boost(0), Midcourse(1), and TerminalDive(2)"
        );

        // Loaded chunks must NOT trigger the unloaded-ground fallback (allows craters below y = -60).
        assert!(
            unloaded_ground_hit(
                DVec3::new(0.0, -59.5, 0.0),
                DVec3::new(0.0, -61.0, 0.0),
                1.5,
                |_, _| false,
            )
            .is_none()
        );

        // Verify MAX_GUIDED_UPDATES cap (32) and Krasnopol allied laser spot lookup.
        let many: Vec<ActiveProjectile> = (0..40_u32)
            .map(|i| {
                let mut p = gmlrs_proj.clone();
                p.id = 1000 + i;
                p
            })
            .collect();
        assert_eq!(
            collect_guided_projectile_updates(&many).len(),
            MAX_GUIDED_UPDATES
        );

        let mut intel = TacticalIntelState::default();
        let laser_target = DVec3::new(10.0, f64::from(GROUND_SURFACE_Y), -600.0);
        intel.record_laser_spot(1, TEAM_ENEMY, laser_target);
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, laser_target, 45.0),
            None
        );
        intel.record_laser_spot(2, TEAM_FRIENDLY, laser_target);
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, laser_target, 45.0),
            Some(laser_target)
        );

        // Verify MapSurfaceAtlas live dirty-rect invalidation on crater center.
        let mut atlas = MapSurfaceAtlas::default();
        let _ = atlas
            .get_or_build_tile(0, 0, |_, _| flat_ground_cell(DEFAULT_GROUND_Y))
            .expect("tile builds");
        assert_eq!(atlas.tile_revision(0, 0), Some(1));
        mark_atlas_crater_dirty(&mut atlas, DVec3::new(12.0, -60.0, 14.0), 10.92);
        assert_eq!(atlas.tile_revision(0, 0), Some(2));
    }

    #[test]
    fn backblast_cone_attenuation_and_angle_filter() {
        let grad = load_spec(GRAD_JSON);
        let himars = load_spec(HIMARS_JSON);
        let grad_bb = grad
            .indirect_fire
            .as_ref()
            .and_then(|f| f.backblast.as_ref())
            .expect("Grad backblast");
        let himars_bb = himars
            .indirect_fire
            .as_ref()
            .and_then(|f| f.backblast.as_ref())
            .expect("HIMARS backblast");

        let origin = DVec3::new(0.0, -58.0, 0.0);
        let dir = Vec3::Z; // rear jet along +Z

        // 1) Exact power-law attenuation `max_infantry_dmg * (1 - d/L)^1.6` along centerline.
        let mid_dist = f64::from(grad_bb.length_m) * 0.5;
        let mid_hit = evaluate_backblast_cone(
            origin,
            dir,
            grad_bb.length_m,
            grad_bb.half_angle_deg,
            grad_bb.max_infantry_dmg,
            origin + DVec3::new(0.0, 0.0, mid_dist),
        )
        .expect("centerline target at L/2 must be hit");
        let expected_mid_atten = 0.5_f32.powf(1.6);
        assert!((mid_hit.attenuation - expected_mid_atten).abs() < 1e-4);
        assert!(
            (mid_hit.damage - grad_bb.max_infantry_dmg * expected_mid_atten).abs() < 1e-3,
            "expected {}, got {}",
            grad_bb.max_infantry_dmg * expected_mid_atten,
            mid_hit.damage
        );
        assert!(mid_hit.impulse.length() <= BACKBLAST_MAX_KNOCKBACK_MPS + 1e-4);
        assert!(mid_hit.impulse.z > 0.0, "knockback must push along jet dir");

        // Close range (0.5 m behind HIMARS) hits hard and clamps knockback <= 9.0 m/s.
        let close_hit = evaluate_backblast_cone(
            origin,
            dir,
            himars_bb.length_m,
            himars_bb.half_angle_deg,
            himars_bb.max_infantry_dmg,
            origin + DVec3::new(0.0, 0.0, 0.5),
        )
        .expect("close target must be hit");
        assert!(close_hit.damage > 120.0);
        assert!(close_hit.impulse.length() <= BACKBLAST_MAX_KNOCKBACK_MPS + 1e-4);

        // 2) Angle filter: just inside 25° hits; just outside 25° misses; in front misses; beyond L misses.
        let inside_angle = 20.0_f64.to_radians();
        let outside_angle = 30.0_f64.to_radians();
        let r = 6.0_f64;
        assert!(
            evaluate_backblast_cone(
                origin,
                dir,
                grad_bb.length_m,
                grad_bb.half_angle_deg,
                grad_bb.max_infantry_dmg,
                origin + DVec3::new(r * inside_angle.sin(), 0.0, r * inside_angle.cos()),
            )
            .is_some()
        );
        assert!(
            evaluate_backblast_cone(
                origin,
                dir,
                grad_bb.length_m,
                grad_bb.half_angle_deg,
                grad_bb.max_infantry_dmg,
                origin + DVec3::new(r * outside_angle.sin(), 0.0, r * outside_angle.cos()),
            )
            .is_none()
        );
        assert!(
            evaluate_backblast_cone(
                origin,
                dir,
                grad_bb.length_m,
                grad_bb.half_angle_deg,
                grad_bb.max_infantry_dmg,
                origin + DVec3::new(0.0, 0.0, -3.0),
            )
            .is_none(),
            "in front of breech must never be hit"
        );
        assert!(
            evaluate_backblast_cone(
                origin,
                dir,
                grad_bb.length_m,
                grad_bb.half_angle_deg,
                grad_bb.max_infantry_dmg,
                origin + DVec3::new(0.0, 0.0, f64::from(grad_bb.length_m) + 0.5),
            )
            .is_none(),
            "beyond cone length must never be hit"
        );

        // 3) NPC reaction: close HIMARS backblast kills; mid-range Grad backblast damages & knocks down.
        let mut close_npc = RagdollNpc::new(1, origin + DVec3::new(0.0, -1.0, 0.5), 0.0);
        apply_backblast_to_npc(&mut close_npc, close_hit, dir);
        assert!(close_npc.is_dead());
        assert_eq!(close_npc.posture, NpcPosture::DeadIntact);

        let mut mid_npc = RagdollNpc::new(2, origin + DVec3::new(0.0, -1.0, mid_dist), 0.0);
        apply_backblast_to_npc(&mut mid_npc, mid_hit, dir);
        assert!(!mid_npc.is_dead());
        assert!(mid_npc.medical.total_hp() < 440.0);
        assert!(mid_npc.impulse.length() > 0.0 && mid_npc.impulse.length() <= 9.0 + 1e-4);

        // 4) Wire encode/decode roundtrip of BackblastEvent (0x14).
        let bb_msg = ServerMessage::BackblastEvent(BackblastEventMsg {
            vehicle_id: 42,
            origin: origin.to_array(),
            dir: dir.to_array(),
            length_m: himars_bb.length_m,
            half_angle_deg: himars_bb.half_angle_deg,
            intensity: 1.0,
        });
        let encoded = encode_server(&bb_msg).expect("0x14 encodes");
        assert_eq!(decode_server(&encoded).expect("0x14 decodes"), bb_msg);
    }

    #[test]
    fn external_detonation_tnt_and_shell_style_follow_spec_contract() {
        let abrams = load_spec(ABRAMS_JSON);
        let t55 = load_spec(T55AM_JSON);
        let pzh = load_spec(PZH_JSON);
        let himars = load_spec(HIMARS_JSON);

        let apfsds = abrams.find_shell("m829a4").unwrap();
        let heat = abrams.find_shell("m830a1").unwrap();
        let mg = abrams.find_shell("127x99_m33").unwrap();
        let aphe = t55.find_shell("br412d_aphe").unwrap();
        let he155 = pzh.find_shell("l15a2_155_he").unwrap();
        let smoke155 = pzh.find_shell("dm105_155_smoke").unwrap();
        let gmlrs = himars.find_shell("m31_227_gmlrs").unwrap();

        assert_eq!(
            external_detonation_tnt_kg(apfsds, ImpactKind::NonPenetration, false),
            0.0
        );
        assert_eq!(
            external_detonation_tnt_kg(aphe, ImpactKind::NonPenetration, false),
            0.0
        );
        assert_eq!(
            external_detonation_tnt_kg(smoke155, ImpactKind::NonPenetration, false),
            0.0
        );
        assert_eq!(
            external_detonation_tnt_kg(he155, ImpactKind::Ricochet, true),
            0.0
        );
        assert!(
            (external_detonation_tnt_kg(he155, ImpactKind::Penetration, false) - 11.3).abs() < 1e-3
        );
        assert!(
            (external_detonation_tnt_kg(he155, ImpactKind::NonPenetration, false) - 11.3).abs()
                < 1e-3
        );
        assert!(
            (external_detonation_tnt_kg(he155, ImpactKind::TerrainBlast, false) - 11.3).abs()
                < 1e-3
        );
        assert!(external_detonation_tnt_kg(apfsds, ImpactKind::TurretToss, false) >= 12.0);
        assert!(
            (external_detonation_tnt_kg(gmlrs, ImpactKind::TurretToss, false)
                - gmlrs.explosive_mass_kg)
                .abs()
                < 1e-3
        );

        assert_eq!(
            shell_decal_style(apfsds),
            sector0_protocol::messages::SHELL_STYLE_KINETIC_AP
        );
        assert_eq!(
            shell_decal_style(aphe),
            sector0_protocol::messages::SHELL_STYLE_KINETIC_AP
        );
        assert_eq!(
            shell_decal_style(heat),
            sector0_protocol::messages::SHELL_STYLE_HEAT
        );
        assert_eq!(
            shell_decal_style(he155),
            sector0_protocol::messages::SHELL_STYLE_HE_BLAST
        );
        assert_eq!(
            shell_decal_style(gmlrs),
            sector0_protocol::messages::SHELL_STYLE_HE_BLAST
        );
        assert_eq!(
            shell_decal_style(mg),
            sector0_protocol::messages::SHELL_STYLE_AUTOCANNON_BULLET
        );
    }

    #[test]
    fn kinetic_terrain_decal_kind_marks_non_explosive_rounds_and_skips_he_and_smoke() {
        let abrams = load_spec(ABRAMS_JSON);
        let t55 = load_spec(T55AM_JSON);
        let pzh = load_spec(PZH_JSON);
        let grad = load_spec(GRAD_JSON);

        let coax = abrams.find_shell("762x51_m80").unwrap();
        let mg = abrams.find_shell("127x99_m33").unwrap();
        let apfsds = abrams.find_shell("m829a4").unwrap();
        let aphe = t55.find_shell("br412d_aphe").unwrap();
        let he155 = pzh.find_shell("l15a2_155_he").unwrap();
        let smoke155 = pzh.find_shell("dm105_155_smoke").unwrap();
        let grad_rocket = grad.find_shell("9m22u_122_rocket").unwrap();

        // Small-caliber (< 40 mm) MGs skip coarse server block decals (clients render caliber holes).
        assert_eq!(kinetic_terrain_decal_kind(coax, 1), None);
        assert_eq!(kinetic_terrain_decal_kind(coax, 2), None);
        assert_eq!(kinetic_terrain_decal_kind(mg, 1), None);
        assert_eq!(kinetic_terrain_decal_kind(mg, 2), None);
        assert_eq!(
            kinetic_terrain_decal_kind(apfsds, 1),
            Some(DecalKind::BlastScorch)
        );
        assert_eq!(
            kinetic_terrain_decal_kind(apfsds, 2),
            Some(DecalKind::ShrapnelChips)
        );
        assert_eq!(
            kinetic_terrain_decal_kind(aphe, 1),
            Some(DecalKind::BlastScorch)
        );
        assert_eq!(
            kinetic_terrain_decal_kind(aphe, 4),
            Some(DecalKind::ShrapnelChips)
        );
        assert_eq!(kinetic_terrain_decal_kind(he155, 1), None);
        assert_eq!(kinetic_terrain_decal_kind(grad_rocket, 1), None);
        assert_eq!(kinetic_terrain_decal_kind(smoke155, 1), None);
    }

    #[test]
    fn shatterable_glass_classifier_and_small_caliber_decal_gating() {
        for glass in [
            "glass",
            "minecraft:glass",
            "glass_pane",
            "tinted_glass",
            "white_stained_glass",
            "minecraft:light_blue_stained_glass_pane",
        ] {
            assert!(
                is_shatterable_glass_block(glass),
                "{glass} must be classified as shatterable glass"
            );
        }
        for solid in [
            "air",
            "grass",
            "grass_block",
            "stone",
            "bricks",
            "oak_planks",
            "iron_bars",
            "white_concrete",
        ] {
            assert!(
                !is_shatterable_glass_block(solid),
                "{solid} must NOT be classified as shatterable glass"
            );
        }

        let abrams = load_spec(ABRAMS_JSON);
        let mut border = abrams.find_shell("m829a4").unwrap().clone();
        border.caliber_mm = 39.9;
        assert_eq!(kinetic_terrain_decal_kind(&border, 1), None);
        assert_eq!(kinetic_terrain_decal_kind(&border, 2), None);
        border.caliber_mm = 40.0;
        assert_eq!(
            kinetic_terrain_decal_kind(&border, 1),
            Some(DecalKind::BlastScorch)
        );
        assert_eq!(
            kinetic_terrain_decal_kind(&border, 2),
            Some(DecalKind::ShrapnelChips)
        );
    }

    #[test]
    fn swept_capsule_and_player_zone_classifier_respect_radius_and_height() {
        let foot = bevy_math::DVec3::new(0.0, -60.0, 0.0);
        let dir = DVec3::NEG_Z;
        // Outside body_radius (0.38) but inside body_radius + frag_radius (0.38 + 0.06 = 0.44): HIT!
        let graze = ray_segment_swept_capsule_hit(
            DVec3::new(0.41, -58.8, 5.0),
            dir,
            10.0,
            foot,
            1.8,
            0.38,
            0.06,
        );
        assert!(graze.is_some(), "0.41 m offset must hit 0.44 m capsule");

        // Outside 0.38 + 0.06 = 0.44 m: MISS!
        let miss = ray_segment_swept_capsule_hit(
            DVec3::new(0.46, -58.8, 5.0),
            dir,
            10.0,
            foot,
            1.8,
            0.38,
            0.06,
        );
        assert!(miss.is_none(), "0.46 m offset must miss 0.44 m capsule");

        // Zone classification by height
        let g_foot = DVec3::new(0.0, -60.0, 0.0);
        assert_eq!(
            classify_player_hit_zone(g_foot, 0.0, false, DVec3::new(0.0, -58.50, 0.0)),
            BodyZone::Head
        );
        assert_eq!(
            classify_player_hit_zone(g_foot, 0.0, false, DVec3::new(0.0, -58.80, 0.0)),
            BodyZone::Thorax
        );
        assert_eq!(
            classify_player_hit_zone(g_foot, 0.0, false, DVec3::new(0.30, -58.80, 0.0)),
            BodyZone::LeftArm
        );
        assert_eq!(
            classify_player_hit_zone(g_foot, 0.0, false, DVec3::new(0.0, -59.15, 0.0)),
            BodyZone::Stomach
        );
        assert_eq!(
            classify_player_hit_zone(g_foot, 0.0, false, DVec3::new(-0.15, -59.65, 0.0)),
            BodyZone::RightLeg
        );
        // Rotated yaw = +PI/2 (facing -X): character's left is +Z (up x forward = (cos, 0, sin)).
        assert_eq!(
            classify_player_hit_zone(
                g_foot,
                std::f32::consts::FRAC_PI_2,
                false,
                DVec3::new(0.0, -58.80, 0.30)
            ),
            BodyZone::LeftArm
        );
        assert_eq!(
            classify_player_hit_zone(
                g_foot,
                std::f32::consts::FRAC_PI_2,
                false,
                DVec3::new(0.0, -58.80, -0.30)
            ),
            BodyZone::RightArm
        );
        // Downed capsule (height = 0.65, body_radius = 0.38 -> cap_off = 0.325) at negative Y must never panic in clamp.
        assert!(
            ray_segment_swept_capsule_hit(
                DVec3::new(0.0, -59.60, 2.0),
                DVec3::NEG_Z,
                5.0,
                bevy_math::DVec3::new(g_foot.x, g_foot.y, g_foot.z),
                0.65,
                0.38,
                0.055,
            )
            .is_some()
        );
    }

    #[test]
    fn fragment_pool_cap_evicts_oldest_and_respects_384_limit() {
        let profile = sector0_data::uav::FragmentProfileDef {
            ground_count: 80,
            airburst_count: 96,
            speed_min_mps: 950.0,
            speed_max_mps: 1350.0,
            drag_min_inv_m: 0.012,
            drag_max_inv_m: 0.016,
            hitbox_radius_m: 0.075,
            mass_min_g: 12.0,
            mass_max_g: 28.0,
            rha_pen_min_mm: 14.0,
            rha_pen_max_mm: 18.0,
        };
        let shell = default_fragment_shell(&profile);
        let mut ids = NextIds::default();
        let mut pool = Vec::new();
        for burst_idx in 0..5_u32 {
            let mut batch = Vec::new();
            spawn_fragment_burst_entries(
                &mut ids,
                &shell,
                &profile,
                0,
                TEAM_FRIENDLY,
                DVec3::new(0.0, -58.0, 0.0),
                Vec3::Y,
                burst_idx % 2 == 1,
                None,
                u64::from(burst_idx) + 1,
                &mut batch,
            );
            for frag in &mut batch {
                frag.state.age_s = (4 - burst_idx) as f32 * 0.25;
            }
            enforce_fragment_pool_cap(&mut pool, batch.len());
            pool.extend(batch);
        }
        assert_eq!(pool.len(), MAX_ACTIVE_FRAGMENTS);
        let remaining_oldest = pool
            .iter()
            .filter(|f| (f.state.age_s - 1.0).abs() < 1e-4)
            .count();
        assert_eq!(
            remaining_oldest, 32,
            "overflow of 48 must evict 48 of the 80 oldest (age_s=1.0) fragments, leaving 32"
        );

        // One more 96-fragment burst evicts all remaining age_s=1.0 fragments.
        let mut extra = Vec::new();
        spawn_fragment_burst_entries(
            &mut ids,
            &shell,
            &profile,
            0,
            TEAM_FRIENDLY,
            DVec3::new(0.0, -58.0, 0.0),
            Vec3::Y,
            true,
            None,
            99,
            &mut extra,
        );
        enforce_fragment_pool_cap(&mut pool, extra.len());
        pool.extend(extra);
        assert_eq!(pool.len(), MAX_ACTIVE_FRAGMENTS);
        assert!(
            pool.iter().all(|f| f.state.age_s < 1.0),
            "oldest fragments (age_s=1.0) must be completely evicted when newer bursts overflow 384"
        );
    }

    #[test]
    fn stance_gamemode_shrapnel_rng_glass_break_and_npc_spatial_index() {
        use bevy_ecs::message::Messages;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_minecraft_game_mode::GameMode;
        use mcrs_voxel::{LocalPos, SectionPos};

        // 1) Stance capsule dimensions prevent prone players behind 1-block cover from being hit in thin air.
        assert_eq!(player_projectile_capsule_dims(PlayerStance::Standing, false), (1.80, 0.38));
        assert_eq!(player_projectile_capsule_dims(PlayerStance::Crouching, false), (1.40, 0.38));
        assert_eq!(player_projectile_capsule_dims(PlayerStance::Prone, false), (0.60, 0.30));
        assert_eq!(player_projectile_capsule_dims(PlayerStance::Standing, true), (0.60, 0.30));

        let foot = bevy_math::DVec3::new(0.0, 1.0, 0.0);
        let (ph, pr) = player_projectile_capsule_dims(PlayerStance::Prone, false);
        assert!(
            ray_segment_swept_capsule_hit(
                DVec3::new(0.0, 2.05, 5.0),
                DVec3::NEG_Z,
                10.0,
                foot,
                ph,
                pr,
                0.06,
            )
            .is_none(),
            "horizontal shrapnel above a 1-block wall (rel_y=1.05) must miss a Prone player"
        );
        let (ch, cr) = player_projectile_capsule_dims(PlayerStance::Crouching, false);
        assert!(
            ray_segment_swept_capsule_hit(
                DVec3::new(0.0, 2.05, 5.0),
                DVec3::NEG_Z,
                10.0,
                foot,
                ch,
                cr,
                0.06,
            )
            .is_some(),
            "rel_y=1.05 must still hit a Crouching player"
        );

        // 2) Full step_projectiles ECS check: Creative skipped, Prone missed above cover,
        //    Survival receives distinct per-fragment shrapnel_rng_unit, GlassBreak pushed to
        //    AiAcousticBus, and NpcSpatialIndex narrows NPC hits cleanly.
        let (blocks, _) = test_corpus();
        let glass = blocks.default_state("minecraft:glass").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        states.set(LocalPos::new(3, 2, 12), glass);

        let mut app = App::new();
        let spos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = app.world_mut().spawn_empty().id();
        index.insert(spos, section);
        index.land(spos, section, ChunkBlocks::new(states), None, false);
        app.world_mut()
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)));
        app.insert_resource(blocks.clone());
        app.insert_resource(VehicleCatalog::load_default());
        app.init_resource::<TickBrokenBlocks>();
        app.init_resource::<NextIds>();
        app.init_resource::<ActiveProjectiles>();
        app.init_resource::<AiAcousticBus>();
        app.init_resource::<NpcSpatialIndex>();
        app.add_message::<ExplosionRequest>();
        app.add_message::<PlayerMedicalDamageEvent>();
        app.add_message::<OutboundPlayerPacket>();
        app.add_message::<BlastWaveNotification>();
        app.add_message::<BlockSetRequest>();
        app.add_systems(FixedUpdate, step_projectiles);

        let creative_p = app
            .world_mut()
            .spawn((
                Player,
                Owner(PlayerSession(1)),
                Transform::from_translation(bevy_math::DVec3::new(5.0, 1.0, 5.0)),
                PlayerMedical::default(),
                PlayerStanceServerState::default(),
                PlayerGameMode(GameMode::Creative),
            ))
            .id();

        let mut prone_stance = PlayerStanceServerState::default();
        prone_stance.controller.current = PlayerStance::Prone;
        let prone_p = app
            .world_mut()
            .spawn((
                Player,
                Owner(PlayerSession(2)),
                Transform::from_translation(bevy_math::DVec3::new(5.0, 1.0, 7.0)),
                PlayerMedical::default(),
                prone_stance,
                PlayerGameMode(GameMode::Survival),
            ))
            .id();

        let survival_p = app
            .world_mut()
            .spawn((
                Player,
                Owner(PlayerSession(3)),
                Transform::from_translation(bevy_math::DVec3::new(5.0, 1.0, 9.0)),
                PlayerMedical::default(),
                PlayerStanceServerState::default(),
                PlayerGameMode(GameMode::Survival),
            ))
            .id();

        let npc_pos = DVec3::new(8.0, 1.0, 14.0);
        let npc_ent = app
            .world_mut()
            .spawn(RagdollNpc::new(77, npc_pos, 0.0))
            .id();
        app.world_mut()
            .resource_mut::<NpcSpatialIndex>()
            .clear_and_rebuild_npcs([SpatialNpcRef {
                entity: npc_ent,
                npc_id: 77,
                team_id: crate::intel_plugin::TEAM_ENEMY,
                pos: npc_pos,
                alive: true,
                alerted: false,
                crouching: false,
                speed_mps: 0.0,
                shared_target: None,
            }]);

        let frag_profile = FragmentProfileDef {
            ground_count: 1,
            airburst_count: 1,
            speed_min_mps: 800.0,
            speed_max_mps: 800.0,
            drag_min_inv_m: 0.0,
            drag_max_inv_m: 0.0,
            hitbox_radius_m: 0.06,
            mass_min_g: 8.0,
            mass_max_g: 8.0,
            rha_pen_min_mm: 6.0,
            rha_pen_max_mm: 6.0,
        };
        let frag_shell = default_fragment_shell(&frag_profile);
        let make_frag = |id: u32, origin: DVec3, vel: DVec3, seed: u64| ActiveProjectile {
            id,
            owner_vehicle_id: 0,
            owner_team_id: TEAM_FRIENDLY,
            shooter_player: None,
            shell: frag_shell.clone(),
            state: ProjectileState::new(origin, vel, 0.0),
            seed,
            bounces: 0,
            is_fragment: true,
            ignore_vehicle_id: None,
            max_age_s: FRAGMENT_MAX_AGE_S,
            fragment_meta: Some(FragmentMeta {
                hitbox_radius_m: 0.06,
                mass_g: 8.0,
                initial_speed_mps: 800.0,
                rha_pen_mm: 6.0,
            }),
        };

        app.world_mut().resource_mut::<ActiveProjectiles>().0 = vec![
            // Aimed straight through Creative player chest (must skip).
            make_frag(1, DVec3::new(1.0, 2.0, 5.0), DVec3::new(800.0, 0.0, 0.0), 101),
            // Aimed at rel_y=1.05 above Prone player (must miss in thin air).
            make_frag(2, DVec3::new(1.0, 2.05, 7.0), DVec3::new(800.0, 0.0, 0.0), 102),
            // Two distinct fragments aimed into Survival player (distinct shrapnel_rng_unit).
            make_frag(3, DVec3::new(1.0, 2.0, 9.0), DVec3::new(800.0, 0.0, 0.0), 103),
            make_frag(4, DVec3::new(1.0, 1.9, 9.0), DVec3::new(800.0, 0.0, 0.0), 204),
            // Aimed through glass block at [3, 2, 12] (must push AiSoundKind::GlassBreak).
            make_frag(5, DVec3::new(1.0, 2.5, 12.5), DVec3::new(800.0, 0.0, 0.0), 305),
            // Aimed at spatial-indexed NPC at (8.0, 1.0, 14.0).
            make_frag(6, DVec3::new(1.0, 2.0, 14.0), DVec3::new(800.0, 0.0, 0.0), 406),
        ];

        app.world_mut().run_schedule(FixedUpdate);

        let med_events: Vec<PlayerMedicalDamageEvent> = app
            .world_mut()
            .resource_mut::<Messages<PlayerMedicalDamageEvent>>()
            .drain()
            .collect();
        assert!(
            med_events.iter().all(|e| e.player != creative_p),
            "Creative player must never receive shrapnel damage"
        );
        assert!(
            med_events.iter().all(|e| e.player != prone_p),
            "Prone player behind 1-block height must not be hit at rel_y=1.05"
        );
        let surv_rngs: Vec<f32> = med_events
            .iter()
            .filter(|e| e.player == survival_p)
            .map(|e| e.shrapnel_rng_unit.expect("shrapnel hit must carry shrapnel_rng_unit"))
            .collect();
        assert_eq!(surv_rngs.len(), 2, "Survival player must receive both shrapnel hits");
        assert!(surv_rngs.iter().all(|r| (0.0..1.0).contains(r)));
        assert!(
            (surv_rngs[0] - surv_rngs[1]).abs() > 1e-6,
            "distinct fragments must produce distinct shrapnel_rng_unit rolls: {surv_rngs:?}"
        );

        let bus = app.world().resource::<AiAcousticBus>();
        assert!(
            bus.sounds.iter().any(|s| s.kind == AiSoundKind::GlassBreak),
            "shrapnel shattering glass must push AiSoundKind::GlassBreak onto AiAcousticBus"
        );

        let npc = app.world().get::<RagdollNpc>(npc_ent).unwrap();
        assert!(
            npc.medical.total_hp() < 440.0,
            "spatial-indexed NPC must be hit by shrapnel"
        );
    }

    #[test]
    fn vehicle_mg_corpse_impulse_stays_horizontal_and_bounded() {
        let steep_dir = glam::DVec3::new(0.6, 0.8, 0.0).normalize();
        for cal in [7.62_f32, 12.7, 20.0, 25.0] {
            let imp = vehicle_mg_corpse_impulse(steep_dir, cal);
            assert_eq!(imp.y, 0.0, "dead-corpse vehicle MG impulse must have zero Y");
            assert!(
                imp.length() > 0.5 && imp.length() <= 2.8 + 1e-4,
                "dead-corpse vehicle MG impulse for {cal}mm must be in (0.5, 2.8], got {imp:?}"
            );
        }
    }
}
