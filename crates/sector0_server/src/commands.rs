use std::f32::consts::FRAC_PI_2;
use std::sync::OnceLock;

use bevy_app::{App, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{Commands, In, Query, Res, ResMut, Single, With};
use bevy_ecs::system::SystemParam;
use mcrs_command::{ArgumentHandle, BuildError, FloatArgument, NodeId, StringArgument};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_command::{CommandLevel, PermissionCheck};
use mcrs_minecraft_command_engine::{
    AppCommandsExt, Call, CommandFailure, CommandOutput, CommandRegistrar, CommandResult, Feedback,
};
use mcrs_minecraft_command_vanilla::{VanillaCommands, VanillaContext};
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::WorldView;
use mcrs_minecraft_text::{IntoText, Text};
use sector0_data::ammo::ShellKind;
use sector0_data::armor::ModuleKind;
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::{BodyZone, PlayerMedicalState};
use sector0_protocol::limits::MAX_RAGDOLL_NPCS;
use sector0_protocol::messages::{ImpactKind, ModuleDamageDelta, ServerMessage, XRayHitMsg};
use sector0_vehicle_physics::VoxelSolidQuery;

use crate::ballistics_plugin::detach_vehicle_turret;

use crate::destruct_plugin::{SectorRestoreJournalRes, TickBrokenBlocks, restore_sector_blocks};
use crate::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY};
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent, build_medical_state_msg};
use crate::net_bridge::broadcast_sector0;
use crate::npc_plugin::{
    PROVING_GROUND_NPC_SPAWNS, RagdollNpc, spawn_proving_ground_npcs, spawn_ragdoll_npc,
};
use crate::proving_ground::{
    PLAYER_ABRAMS_SPAWN, ProvingGroundState, SUPPLY_PAD_POS, SupplyZones, TARGET_ABRAMS_SPAWN,
};
use crate::vehicle_plugin::{
    McrsWorldVoxelQuery, NextIds, Vehicle, VehicleCatalog, VehicleIndex, VehicleOccupant,
    spawn_vehicle_with_team,
};

const HIT_DAMAGE_ARG: FloatArgument = FloatArgument {
    min: 0.0,
    max: 10_000.0,
};

const AMMO_PRESETS: &[&str] = &[
    "apfsds",
    "heat",
    "he",
    "aphe",
    "rocket",
    "guided_rocket",
    "guided_artillery",
    "smoke",
    "0",
    "1",
    "2",
    "3",
];

const HIT_PRESETS: &[&str] = &[
    "hull_ammo",
    "bustle_ammo",
    "hull_carousel_ammo",
    "engine",
    "transmission",
    "breech",
    "barrel_tube",
    "gunner_optics",
    "left_track",
    "right_track",
    "turret_ring",
    "rocket_pod_main",
    "fire_control_computer",
    "wheel_tire_fl",
    "head",
    "thorax",
    "stomach",
    "left_leg",
    "right_leg",
];

fn registered_vehicle_ids() -> &'static [String] {
    static IDS: OnceLock<Vec<String>> = OnceLock::new();
    IDS.get_or_init(|| {
        VehicleCatalog::load_default()
            .available_ids()
            .into_iter()
            .filter(|id| !id.is_empty() && *id != "vehicle_id" && !id.contains(char::is_whitespace))
            .map(str::to_owned)
            .collect()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum S0Branch {
    Spawn(u8),
    SpawnPreset(&'static str, u8),
    Target,
    TargetPreset(&'static str),
    Npc,
    Ammo,
    AmmoPreset(&'static str),
    Reset,
    Hit,
    HitPreset {
        target: &'static str,
        damage: NodeId,
    },
    Repair,
    Supply,
}

#[derive(Clone, Copy)]
struct S0Command {
    spawn_id: ArgumentHandle<StringArgument>,
    target_id: ArgumentHandle<StringArgument>,
    ammo_slot: ArgumentHandle<StringArgument>,
    hit_target: ArgumentHandle<StringArgument>,
    hit_damage: ArgumentHandle<FloatArgument>,
}

pub struct Sector0CommandsPlugin;

impl Plugin for Sector0CommandsPlugin {
    fn build(&self, app: &mut App) {
        if let Err(err) = app.add_command(build_s0_command, run_s0_command) {
            bevy_log::error!(%err, "failed to register /s0 command");
        }
    }
}

fn build_s0_command(
    r: &mut CommandRegistrar<'_, VanillaCommands, S0Branch>,
) -> Result<S0Command, BuildError> {
    let root = r
        .literal(NodeId::ROOT, "s0")
        .requires(PermissionCheck::Require(CommandLevel::Gamemasters))
        .id()?;
    let spawn = r
        .literal(root, "spawn")
        .runs(S0Branch::Spawn(TEAM_FRIENDLY))
        .id()?;
    let spawn_id = r
        .arg(spawn, "vehicle_id", StringArgument::Word)
        .runs(S0Branch::Spawn(TEAM_FRIENDLY))
        .id()?;
    let _ = r
        .literal(spawn_id, "friendly")
        .runs(S0Branch::Spawn(TEAM_FRIENDLY))
        .id()?;
    let _ = r
        .literal(spawn_id, "enemy")
        .runs(S0Branch::Spawn(TEAM_ENEMY))
        .id()?;
    let target = r.literal(root, "target").runs(S0Branch::Target).id()?;
    let target_id = r
        .arg(target, "vehicle_id", StringArgument::Word)
        .runs(S0Branch::Target)
        .id()?;
    for id in registered_vehicle_ids() {
        let id = id.as_str();
        let spawn_preset = r
            .literal(spawn, id)
            .runs(S0Branch::SpawnPreset(id, TEAM_FRIENDLY))
            .id()?;
        let _ = r
            .literal(spawn_preset, "friendly")
            .runs(S0Branch::SpawnPreset(id, TEAM_FRIENDLY))
            .id()?;
        let _ = r
            .literal(spawn_preset, "enemy")
            .runs(S0Branch::SpawnPreset(id, TEAM_ENEMY))
            .id()?;
        let _ = r
            .literal(target, id)
            .runs(S0Branch::TargetPreset(id))
            .id()?;
    }
    let _ = r.literal(root, "npc").runs(S0Branch::Npc).id()?;
    let ammo = r.literal(root, "ammo").id()?;
    let ammo_slot = r
        .arg(ammo, "slot_or_id", StringArgument::Word)
        .runs(S0Branch::Ammo)
        .id()?;
    for &preset in AMMO_PRESETS {
        let _ = r
            .literal(ammo, preset)
            .runs(S0Branch::AmmoPreset(preset))
            .id()?;
    }
    let _ = r.literal(root, "reset").runs(S0Branch::Reset).id()?;
    let hit = r.literal(root, "hit").id()?;
    let hit_target = r
        .arg(hit, "zone_or_part", StringArgument::Word)
        .runs(S0Branch::Hit)
        .id()?;
    let hit_damage = r
        .arg(hit_target, "damage", HIT_DAMAGE_ARG)
        .runs(S0Branch::Hit)
        .id()?;
    for &preset in HIT_PRESETS {
        let node = r.literal(hit, preset).id()?;
        let damage = r.arg(node, "damage", HIT_DAMAGE_ARG).id()?;
        let branch = S0Branch::HitPreset {
            target: preset,
            damage: damage.node(),
        };
        let _ = r.literal(hit, preset).runs(branch).id()?;
        let _ = r.arg(node, "damage", HIT_DAMAGE_ARG).runs(branch).id()?;
    }
    let _ = r.literal(root, "repair").runs(S0Branch::Repair).id()?;
    let _ = r.literal(root, "supply").runs(S0Branch::Supply).id()?;
    Ok(S0Command {
        spawn_id,
        target_id,
        ammo_slot,
        hit_target,
        hit_damage,
    })
}

type S0PlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        Option<&'static VehicleOccupant>,
        &'static mut PlayerMedical,
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct S0World<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    catalog: Res<'w, VehicleCatalog>,
    next_ids: ResMut<'w, NextIds>,
    index: ResMut<'w, VehicleIndex>,
    pg_state: ResMut<'w, ProvingGroundState>,
    supply_zones: ResMut<'w, SupplyZones>,
    journal: ResMut<'w, SectorRestoreJournalRes>,
    tick_broken: ResMut<'w, TickBrokenBlocks>,
    blocks: Option<Res<'w, Blocks>>,
    vehicles: Query<'w, 's, (Entity, &'static mut Vehicle)>,
    npcs: Query<'w, 's, (Entity, &'static RagdollNpc)>,
    players: S0PlayerQuery<'w, 's>,
    sets: MessageWriter<'w, BlockSetRequest>,
    med_damage: MessageWriter<'w, PlayerMedicalDamageEvent>,
    packets: MessageWriter<'w, OutboundPlayerPacket>,
}

fn resolve_ammo_slot_for_spec(spec: &VehicleSpec, arg: &str) -> Option<u8> {
    let main = spec.weapons.iter().find(|w| w.role.is_primary())?;
    let lower = arg.to_ascii_lowercase();
    if let Ok(idx) = lower.parse::<usize>()
        && idx < main.ammo_ids.len()
    {
        return u8::try_from(idx).ok();
    }
    if let Some(idx) = main
        .ammo_ids
        .iter()
        .position(|id| id.eq_ignore_ascii_case(&lower))
    {
        return u8::try_from(idx).ok();
    }
    let want_kind = match lower.as_str() {
        "apfsds" => Some(ShellKind::Apfsds),
        "heat" => Some(ShellKind::Heat),
        "he" => Some(ShellKind::He),
        "aphe" => Some(ShellKind::Aphe),
        "rocket" => Some(ShellKind::Rocket),
        "guided_rocket" => Some(ShellKind::GuidedRocket),
        "guided_artillery" => Some(ShellKind::GuidedArtillery),
        "smoke" | "smoke_shell" => Some(ShellKind::SmokeShell),
        _ => None,
    }?;
    main.ammo_ids
        .iter()
        .position(|id| spec.find_shell(id).is_some_and(|s| s.kind == want_kind))
        .and_then(|idx| u8::try_from(idx).ok())
}

fn parse_body_zone(arg: &str) -> Option<BodyZone> {
    match arg.to_ascii_lowercase().as_str() {
        "head" => Some(BodyZone::Head),
        "thorax" | "chest" => Some(BodyZone::Thorax),
        "stomach" => Some(BodyZone::Stomach),
        "left_arm" | "larm" => Some(BodyZone::LeftArm),
        "right_arm" | "rarm" => Some(BodyZone::RightArm),
        "left_leg" | "lleg" => Some(BodyZone::LeftLeg),
        "right_leg" | "rleg" => Some(BodyZone::RightLeg),
        _ => None,
    }
}

fn run_s0_command(
    In(call): In<Call<S0Branch, S0Command>>,
    context: VanillaContext,
    mut world: S0World<'_, '_>,
    mut commands: Commands,
    mut output: CommandOutput,
) -> CommandResult {
    let caller_session = call.invocation.source.player;
    let dimension = *world.dimension;
    let sessions: Vec<PlayerSession> = world.players.iter().map(|(_, o, _, _, _)| o.0).collect();

    match call.branch {
        S0Branch::Spawn(team_id) | S0Branch::SpawnPreset(_, team_id) => {
            let spec_id = match call.branch {
                S0Branch::SpawnPreset(id, _) => id.to_owned(),
                _ => context
                    .opt(&call.invocation, call.command.spawn_id)?
                    .map(|s| s.chars().collect::<String>())
                    .unwrap_or_else(|| "m1a2_sepv3_abrams".to_owned()),
            };
            if world.catalog.get(&spec_id).is_none() {
                let avail = world.catalog.available_ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестная техника (Unknown vehicle `{spec_id}`), доступно: {avail}"
                ))));
            }
            let spawn_pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _)| o.0 == s))
                .map_or_else(
                    || glam::DVec3::from_array(PLAYER_ABRAMS_SPAWN),
                    |(_, _, tf, _, _)| {
                        let yaw = tf.rotation.yaw().to_radians();
                        glam::DVec3::new(
                            tf.translation.x - f64::from(yaw.sin()) * 6.0,
                            tf.translation.y,
                            tf.translation.z + f64::from(yaw.cos()) * 6.0,
                        )
                    },
                );
            let Some(vid) = spawn_vehicle_with_team(
                &mut commands,
                &world.catalog,
                &mut world.next_ids,
                &mut world.index,
                &mut world.packets,
                &sessions,
                &spec_id,
                spawn_pos,
                0.0,
                team_id,
            ) else {
                return Err(CommandFailure::failed());
            };
            let display = world
                .catalog
                .get(&spec_id)
                .map_or(spec_id.as_str(), |s| s.display_name.as_str());
            let team_label = if team_id == TEAM_ENEMY {
                " [enemy]"
            } else {
                ""
            };
            output.success(
                &call.invocation,
                format!("Создана техника: {display} #{vid}{team_label}").into_text(),
                Feedback::Source,
            );
            Ok(vid as i32)
        }
        S0Branch::Target | S0Branch::TargetPreset(_) => {
            let spec_id = match call.branch {
                S0Branch::TargetPreset(id) => id.to_owned(),
                _ => context
                    .opt(&call.invocation, call.command.target_id)?
                    .map(|s| s.chars().collect::<String>())
                    .unwrap_or_else(|| "m1a2_sepv3_abrams".to_owned()),
            };
            if world.catalog.get(&spec_id).is_none() {
                let avail = world.catalog.available_ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестная цель `{spec_id}` (доступно: {avail})"
                ))));
            }
            if let Some(old_id) = world.pg_state.target_vehicle_id
                && let Some(&old_entity) = world.index.0.get(&old_id)
                && let Ok((_, mut old_v)) = world.vehicles.get_mut(old_entity)
            {
                let clear_seats: Vec<Entity> = old_v.seats.values().copied().collect();
                for pe in clear_seats {
                    commands.entity(pe).remove::<VehicleOccupant>();
                }
                old_v.seats.clear();
                commands.entity(old_entity).despawn();
                world.index.0.remove(&old_id);
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::VehicleDespawn(old_id),
                );
            }
            let Some(vid) = spawn_vehicle_with_team(
                &mut commands,
                &world.catalog,
                &mut world.next_ids,
                &mut world.index,
                &mut world.packets,
                &sessions,
                &spec_id,
                glam::DVec3::from_array(TARGET_ABRAMS_SPAWN),
                FRAC_PI_2,
                TEAM_ENEMY,
            ) else {
                return Err(CommandFailure::failed());
            };
            world.pg_state.target_vehicle_id = Some(vid);
            let display = world
                .catalog
                .get(&spec_id)
                .map_or(spec_id.as_str(), |s| s.display_name.as_str());
            output.success(
                &call.invocation,
                format!("Создана полигонная цель: {display} #{vid}").into_text(),
                Feedback::Source,
            );
            Ok(vid as i32)
        }
        S0Branch::Npc => {
            let mut existing: Vec<(Entity, u32, bool)> = world
                .npcs
                .iter()
                .map(|(e, n)| (e, n.npc_id, n.is_dead()))
                .collect();
            if existing.len() >= MAX_RAGDOLL_NPCS {
                // Evict oldest corpse first (or oldest NPC) so active count stays within wire batch limit.
                existing.sort_by_key(|&(_, id, is_dead)| (!is_dead, id));
                if let Some(&(evict_entity, evict_id, _)) = existing.first() {
                    commands.entity(evict_entity).despawn();
                    broadcast_sector0(
                        &mut world.packets,
                        sessions.iter().copied(),
                        &ServerMessage::RagdollNpcDespawn(evict_id),
                    );
                }
            }
            let raw_pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _)| o.0 == s))
                .map_or_else(
                    || glam::DVec3::from_array(PROVING_GROUND_NPC_SPAWNS[0].0),
                    |(_, _, tf, _, _)| {
                        let yaw = tf.rotation.yaw().to_radians();
                        glam::DVec3::new(
                            tf.translation.x - f64::from(yaw.sin()) * 5.0,
                            tf.translation.y,
                            tf.translation.z + f64::from(yaw.cos()) * 5.0,
                        )
                    },
                );
            let ground_y = world
                .world_view
                .get(dimension)
                .zip(world.blocks.as_deref())
                .and_then(|(dim_view, blocks_ref)| {
                    let query = McrsWorldVoxelQuery {
                        view: &dim_view,
                        blocks: blocks_ref,
                        tick_broken: Some(&world.tick_broken.0),
                    };
                    query.surface_height_below(raw_pos.x, raw_pos.y + 2.0, raw_pos.z, 8.0)
                })
                .unwrap_or(raw_pos.y);
            let spawn_pos = glam::DVec3::new(raw_pos.x, ground_y, raw_pos.z);
            let npc_id = spawn_ragdoll_npc(
                &mut commands,
                &mut world.next_ids,
                &mut world.packets,
                &sessions,
                spawn_pos,
                0.0,
            );
            output.success(
                &call.invocation,
                format!("Создан тестовый пехотинец #{npc_id}").into_text(),
                Feedback::Source,
            );
            Ok(npc_id as i32)
        }
        S0Branch::Ammo | S0Branch::AmmoPreset(_) => {
            let slot_text: String = match call.branch {
                S0Branch::AmmoPreset(preset) => preset.to_owned(),
                _ => context
                    .arg(&call.invocation, call.command.ammo_slot)?
                    .chars()
                    .collect(),
            };
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some(occ_entity) = world
                .players
                .iter()
                .find(|(_, o, _, _, _)| o.0 == session)
                .and_then(|(_, _, _, occ, _)| occ.map(|o| o.vehicle_entity))
            else {
                return Err(CommandFailure(Text::text(
                    "Сначала сядьте в технику для смены боеприпасов",
                )));
            };
            let Ok((_, mut v)) = world.vehicles.get_mut(occ_entity) else {
                return Err(CommandFailure::failed());
            };
            let Some(spec) = world.catalog.get(&v.spec_id) else {
                return Err(CommandFailure::failed());
            };
            let Some(slot) = resolve_ammo_slot_for_spec(spec, &slot_text) else {
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестный слот или снаряд `{slot_text}` для {}",
                    spec.display_name
                ))));
            };
            v.selected_ammo_slot = slot;
            output.success(
                &call.invocation,
                format!("Выбран слот боеприпасов {slot}").into_text(),
                Feedback::Source,
            );
            Ok(i32::from(slot))
        }
        S0Branch::Reset => {
            let Some(blocks) = world.blocks.as_deref() else {
                return Err(CommandFailure::failed());
            };
            let pending = world.journal.0.pending_restore_count();
            let restored = restore_sector_blocks(
                dimension,
                blocks,
                &mut world.journal.0,
                &mut world.tick_broken,
                &mut world.sets,
                pending.max(1),
            );
            for (npc_entity, npc) in &world.npcs {
                commands.entity(npc_entity).despawn();
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::RagdollNpcDespawn(npc.npc_id),
                );
            }
            let spawned_npcs = spawn_proving_ground_npcs(
                &mut commands,
                &mut world.next_ids,
                &mut world.packets,
                &sessions,
            );
            output.success(
                &call.invocation,
                format!(
                    "Восстановлено блоков: {restored}, возрождено тестовых бойцов: {}",
                    spawned_npcs.len()
                )
                .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(restored as i32)
        }
        S0Branch::Hit | S0Branch::HitPreset { .. } => {
            let (target_name, damage_arg) = match call.branch {
                S0Branch::HitPreset { target, damage } => (
                    target.to_owned(),
                    ArgumentHandle::<FloatArgument>::from(damage),
                ),
                _ => (
                    context
                        .arg(&call.invocation, call.command.hit_target)?
                        .chars()
                        .collect(),
                    call.command.hit_damage,
                ),
            };
            let damage = context.opt(&call.invocation, damage_arg)?.unwrap_or(50.0);
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };

            if let Some(zone) = parse_body_zone(&target_name) {
                let Some((p_entity, _, _, _, _)) =
                    world.players.iter().find(|(_, o, _, _, _)| o.0 == session)
                else {
                    return Err(CommandFailure::failed());
                };
                world.med_damage.write(PlayerMedicalDamageEvent {
                    player: p_entity,
                    zone,
                    damage,
                    is_explosive: false,
                    impulse: [0.0, 2.0, 0.0],
                });
                output.success(
                    &call.invocation,
                    format!("Нанесено {damage:.1} ед. урона зоне {target_name}").into_text(),
                    Feedback::Source,
                );
                return Ok(1);
            }

            let target_veh_entity = world
                .players
                .iter()
                .find(|(_, o, _, _, _)| o.0 == session)
                .and_then(|(_, _, _, occ, _)| occ.map(|o| o.vehicle_entity))
                .or_else(|| {
                    world
                        .pg_state
                        .target_vehicle_id
                        .and_then(|id| world.index.0.get(&id).copied())
                });
            let Some(veh_entity) = target_veh_entity else {
                return Err(CommandFailure(Text::text(
                    "Не найдена зона игрока или модуль техники",
                )));
            };
            let Ok((_, mut v)) = world.vehicles.get_mut(veh_entity) else {
                return Err(CommandFailure::failed());
            };
            let Some(m) = v
                .damage
                .modules
                .iter_mut()
                .find(|m| m.id.eq_ignore_ascii_case(&target_name))
            else {
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестная зона или модуль: {target_name}"
                ))));
            };
            m.hp = (m.hp - damage).max(0.0);
            if m.hp <= 0.0 {
                m.destroyed = true;
            }
            let mod_id = m.id.clone();
            let mod_kind = m.kind;
            let mod_blowout_panel = m.blowout_panel;
            let mod_hp = m.hp;
            let mod_max_hp = m.max_hp;
            let mod_destroyed = m.destroyed;
            if mod_kind == ModuleKind::AmmoRack && !mod_blowout_panel && mod_destroyed {
                let was_detached = v.damage.turret_detached;
                v.damage.apply_catastrophic_detonation();
                if !was_detached {
                    let vid = u64::from(v.id);
                    detach_vehicle_turret(
                        &mut v,
                        &world.catalog,
                        &mut world.packets,
                        &sessions,
                        vid,
                    );
                }
                let entry_local = world
                    .catalog
                    .get(&v.spec_id)
                    .and_then(|spec| {
                        spec.find_module(&mod_id).map(|def| {
                            let inv_u = 1.0 / spec.units_per_meter.max(1.0);
                            [
                                -def.center[0] * inv_u,
                                def.center[1] * inv_u,
                                def.center[2] * inv_u,
                            ]
                        })
                    })
                    .unwrap_or([0.0, 0.875, 0.75]);
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::XRayHit(XRayHitMsg {
                        target_vehicle_id: v.id,
                        target_spec_id: v.spec_id.clone(),
                        shell_id: "s0_hit".into(),
                        impact_kind: ImpactKind::TurretToss,
                        target_turret_yaw_rad: v.turret.yaw_rad,
                        target_turret_pitch_rad: v.turret.pitch_rad,
                        entry_point: entry_local,
                        path_points: vec![entry_local],
                        spall_rays: Vec::new(),
                        module_deltas: vec![ModuleDamageDelta {
                            id: mod_id,
                            new_hp: mod_hp,
                            max_hp: mod_max_hp,
                            destroyed: true,
                        }],
                        effective_armor_mm: 0.0,
                        penetration_mm: 0.0,
                        target_knocked_out: true,
                        aphe_burst_point: None,
                        overpressure_kill: false,
                    }),
                );
                for &p_entity in v.seats.values() {
                    world.med_damage.write(PlayerMedicalDamageEvent {
                        player: p_entity,
                        zone: BodyZone::Thorax,
                        damage: 450.0,
                        is_explosive: true,
                        impulse: [0.0, 5.0, 0.0],
                    });
                }
            }
            output.success(
                &call.invocation,
                format!("Повреждён модуль {target_name} (-{damage:.1} HP)").into_text(),
                Feedback::Source,
            );
            Ok(1)
        }
        S0Branch::Repair => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let mut target_veh = None;
            for (_, owner, _, occ, mut med) in &mut world.players {
                if owner.0 == session {
                    med.0 = PlayerMedicalState::new();
                    let net_id = player_network_id(owner.0) as u32;
                    broadcast_sector0(
                        &mut world.packets,
                        sessions.iter().copied(),
                        &ServerMessage::MedicalState(build_medical_state_msg(net_id, &med.0)),
                    );
                    target_veh = occ.map(|o| o.vehicle_entity);
                    break;
                }
            }
            let veh_entity = target_veh.or_else(|| {
                world
                    .pg_state
                    .player_vehicle_id
                    .and_then(|id| world.index.0.get(&id).copied())
            });
            if let Some(veh_entity) = veh_entity
                && let Ok((_, mut v)) = world.vehicles.get_mut(veh_entity)
                && let Some(spec) = world.catalog.get(&v.spec_id)
            {
                v.reset_combat_state(spec);
            }
            output.success(
                &call.invocation,
                "Игрок и техника полностью отремонтированы".into_text(),
                Feedback::Source,
            );
            Ok(1)
        }
        S0Branch::Supply => {
            let pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _)| o.0 == s))
                .map_or_else(
                    || glam::DVec3::from_array(SUPPLY_PAD_POS),
                    |(_, _, tf, occ, _)| {
                        occ.and_then(|o| world.vehicles.get(o.vehicle_entity).ok())
                            .map_or_else(
                                || {
                                    glam::DVec3::new(
                                        tf.translation.x,
                                        tf.translation.y,
                                        tf.translation.z,
                                    )
                                },
                                |(_, v)| v.chassis.pos,
                            )
                    },
                );
            if let Some(existing) = world
                .supply_zones
                .0
                .iter_mut()
                .find(|z| z.distance_squared(pos) <= 4.0)
            {
                *existing = pos;
            } else {
                if world.supply_zones.0.len() >= 16 {
                    world.supply_zones.0.remove(0);
                }
                world.supply_zones.0.push(pos);
            }
            output.success(
                &call.invocation,
                format!(
                    "Зона снабжения установлена в ({:.1}, {:.1}, {:.1})",
                    pos.x, pos.y, pos.z
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(world.supply_zones.0.len() as i32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_command::{NodeKind, ParseScratch, SuggestionList};
    use mcrs_minecraft_command::{NoLookup, Source, player_tree};
    use mcrs_minecraft_command_engine::{CommandPlugin, CommandTree, SetGraph};

    fn build_s0_graph() -> SetGraph<VanillaCommands> {
        let mut app = App::new();
        app.add_plugins(CommandPlugin::<VanillaCommands>::new());
        app.add_plugins(Sector0CommandsPlugin);
        app.finish();
        app.world()
            .resource::<CommandTree<VanillaCommands>>()
            .graph()
            .clone()
    }

    fn find_literal_child(
        graph: &SetGraph<VanillaCommands>,
        parent: NodeId,
        name: &str,
    ) -> Option<NodeId> {
        let parent_node = graph.node(parent)?;
        parent_node.children().iter().copied().find(|&child| {
            graph
                .node(child)
                .is_some_and(|n| matches!(n.kind(), NodeKind::Literal(lit) if &**lit == name))
        })
    }

    fn literal_children(graph: &SetGraph<VanillaCommands>, parent: NodeId) -> Vec<String> {
        let mut names: Vec<String> = graph
            .node(parent)
            .expect("parent node exists")
            .children()
            .iter()
            .filter_map(|&child| match graph.node(child)?.kind() {
                NodeKind::Literal(lit) => Some(lit.to_string()),
                _ => None,
            })
            .collect();
        names.sort_unstable();
        names
    }

    fn has_argument_child(graph: &SetGraph<VanillaCommands>, parent: NodeId, name: &str) -> bool {
        graph
            .node(parent)
            .expect("parent node exists")
            .children()
            .iter()
            .any(|&child| {
                graph.node(child).is_some_and(|n| {
                    matches!(n.kind(), NodeKind::Argument { name: arg_name, .. } if &**arg_name == name)
                })
            })
    }

    fn suggest(graph: &SetGraph<VanillaCommands>, input: &str) -> Vec<String> {
        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        let parse = graph.parse(input, 0, &source, &mut scratch);
        let mut out = Vec::new();
        graph.suggest(&parse, &source, &mut out);
        let list = SuggestionList::build(input, &mut out);
        list.iter()
            .map(|(text, _)| text.chars().collect())
            .collect()
    }

    #[test]
    fn s0_command_tree_registers_vehicle_ammo_and_hit_literals_for_tab_completion() {
        let graph = build_s0_graph();
        let s0 = find_literal_child(&graph, NodeId::ROOT, "s0").expect("/s0 literal registered");
        let spawn = find_literal_child(&graph, s0, "spawn").expect("spawn literal");
        let target = find_literal_child(&graph, s0, "target").expect("target literal");
        let ammo = find_literal_child(&graph, s0, "ammo").expect("ammo literal");
        let hit = find_literal_child(&graph, s0, "hit").expect("hit literal");

        let expected_vehicles: Vec<String> = VehicleCatalog::load_default()
            .available_ids()
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            expected_vehicles.len(),
            9,
            "expected all 9 vehicles from assets/vehicles"
        );

        assert_eq!(literal_children(&graph, spawn), expected_vehicles);
        assert!(has_argument_child(&graph, spawn, "vehicle_id"));
        assert!(graph.node(spawn).unwrap().command().is_some());

        assert_eq!(literal_children(&graph, target), expected_vehicles);
        assert!(has_argument_child(&graph, target, "vehicle_id"));
        assert!(graph.node(target).unwrap().command().is_some());

        let mut expected_ammo: Vec<String> = [
            "apfsds",
            "heat",
            "he",
            "aphe",
            "rocket",
            "guided_rocket",
            "guided_artillery",
            "smoke",
            "0",
            "1",
            "2",
            "3",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        expected_ammo.sort_unstable();
        assert_eq!(literal_children(&graph, ammo), expected_ammo);
        assert!(has_argument_child(&graph, ammo, "slot_or_id"));

        let mut expected_hit: Vec<String> = [
            "hull_ammo",
            "bustle_ammo",
            "hull_carousel_ammo",
            "engine",
            "transmission",
            "breech",
            "barrel_tube",
            "gunner_optics",
            "left_track",
            "right_track",
            "turret_ring",
            "rocket_pod_main",
            "fire_control_computer",
            "wheel_tire_fl",
            "head",
            "thorax",
            "stomach",
            "left_leg",
            "right_leg",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        expected_hit.sort_unstable();
        assert_eq!(literal_children(&graph, hit), expected_hit);
        assert!(has_argument_child(&graph, hit, "zone_or_part"));
        for hit_target in &expected_hit {
            let lit_id =
                find_literal_child(&graph, hit, hit_target).expect("hit literal registered");
            assert!(
                graph.node(lit_id).unwrap().command().is_some(),
                "/s0 hit {hit_target} must be executable with default damage"
            );
            assert!(
                has_argument_child(&graph, lit_id, "damage"),
                "/s0 hit {hit_target} must accept optional damage float arg"
            );
        }

        // Verify Brigadier suggestions & prefix filtering.
        assert_eq!(suggest(&graph, "s0 spawn "), expected_vehicles);
        assert_eq!(suggest(&graph, "s0 spawn le"), vec!["leopard_2a7v"]);
        assert_eq!(
            suggest(&graph, "s0 spawn leopard_2a7v "),
            vec!["enemy", "friendly"]
        );
        assert_eq!(suggest(&graph, "s0 spawn leopard_2a7v en"), vec!["enemy"]);
        assert_eq!(
            suggest(&graph, "s0 spawn unknown_xyz "),
            vec!["enemy", "friendly"]
        );
        assert_eq!(suggest(&graph, "s0 target "), expected_vehicles);
        assert_eq!(
            suggest(&graph, "s0 target t"),
            vec!["t55am", "t72b3", "t90m_proryv"]
        );
        assert_eq!(suggest(&graph, "s0 ammo "), expected_ammo);
        assert_eq!(suggest(&graph, "s0 hit "), expected_hit);

        // Verify fallback Word args still parse unknown/custom tokens cleanly.
        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        for cmd in [
            "s0 spawn",
            "s0 spawn leopard_2a7v",
            "s0 spawn leopard_2a7v enemy",
            "s0 spawn leopard_2a7v friendly",
            "s0 spawn unknown_xyz",
            "s0 spawn unknown_xyz enemy",
            "s0 target",
            "s0 target t90m_proryv",
            "s0 target unknown_xyz",
            "s0 ammo he",
            "s0 ammo 3bm60_apfsds",
            "s0 hit engine",
            "s0 hit engine 200",
            "s0 hit left_arm 30",
        ] {
            let parsed = graph.parse(cmd, 0, &source, &mut scratch);
            assert!(
                parsed.check(&graph).is_ok(),
                "expected `{cmd}` to parse cleanly"
            );
        }

        // Verify DeclareCommands wire tree builds cleanly for OP players.
        let wire_tree = player_tree(&graph, &source).expect("DeclareCommands tree encodes");
        assert!(wire_tree.nodes.len() > 50);
    }
}
