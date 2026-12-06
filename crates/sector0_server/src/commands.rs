use std::f32::consts::FRAC_PI_2;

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
use sector0_ballistics::VehicleDamageState;
use sector0_medical::{BodyZone, PlayerMedicalState};
use sector0_protocol::limits::MAX_RAGDOLL_NPCS;
use sector0_protocol::messages::{ImpactKind, ModuleDamageDelta, ServerMessage, XRayHitMsg};
use sector0_vehicle_physics::{BarrelHeatState, TurretState, VoxelSolidQuery};

use crate::ballistics_plugin::detach_vehicle_turret;

use crate::destruct_plugin::{SectorRestoreJournalRes, TickBrokenBlocks, restore_sector_blocks};
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent, build_medical_state_msg};
use crate::net_bridge::broadcast_sector0;
use crate::npc_plugin::{
    PROVING_GROUND_NPC_SPAWNS, RagdollNpc, spawn_proving_ground_npcs, spawn_ragdoll_npc,
};
use crate::proving_ground::{PLAYER_ABRAMS_SPAWN, ProvingGroundState, TARGET_ABRAMS_SPAWN};
use crate::vehicle_plugin::{
    McrsWorldVoxelQuery, NextIds, Vehicle, VehicleCatalog, VehicleIndex, VehicleOccupant,
    spawn_vehicle,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum S0Branch {
    Spawn,
    Target,
    Npc,
    Ammo,
    Reset,
    Hit,
    Repair,
}

#[derive(Clone, Copy)]
struct S0Command {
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
    let _ = r.literal(root, "spawn").runs(S0Branch::Spawn).id()?;
    let _ = r.literal(root, "target").runs(S0Branch::Target).id()?;
    let _ = r.literal(root, "npc").runs(S0Branch::Npc).id()?;
    let ammo = r.literal(root, "ammo").id()?;
    let ammo_slot = r
        .arg(ammo, "slot_or_id", StringArgument::Word)
        .runs(S0Branch::Ammo)
        .id()?;
    let _ = r.literal(root, "reset").runs(S0Branch::Reset).id()?;
    let hit = r.literal(root, "hit").id()?;
    let hit_target = r
        .arg(hit, "zone_or_part", StringArgument::Word)
        .runs(S0Branch::Hit)
        .id()?;
    let hit_damage = r
        .arg(
            hit_target,
            "damage",
            FloatArgument {
                min: 0.0,
                max: 10_000.0,
            },
        )
        .runs(S0Branch::Hit)
        .id()?;
    let _ = r.literal(root, "repair").runs(S0Branch::Repair).id()?;
    Ok(S0Command {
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

fn parse_ammo_slot(arg: &str) -> Option<u8> {
    match arg.to_ascii_lowercase().as_str() {
        "0" | "m829a4" | "apfsds" => Some(0),
        "1" | "m830a1" | "heat" => Some(1),
        "2" | "m908_he" | "he" => Some(2),
        _ => None,
    }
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
        S0Branch::Spawn => {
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
            let Some(vid) = spawn_vehicle(
                &mut commands,
                &world.catalog,
                &mut world.next_ids,
                &mut world.index,
                &mut world.packets,
                &sessions,
                "m1a2_sepv3_abrams",
                spawn_pos,
                0.0,
            ) else {
                return Err(CommandFailure::failed());
            };
            output.success(
                &call.invocation,
                format!("Spawned Abrams #{vid}").into_text(),
                Feedback::Source,
            );
            Ok(vid as i32)
        }
        S0Branch::Target => {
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
            let Some(vid) = spawn_vehicle(
                &mut commands,
                &world.catalog,
                &mut world.next_ids,
                &mut world.index,
                &mut world.packets,
                &sessions,
                "m1a2_sepv3_abrams",
                glam::DVec3::from_array(TARGET_ABRAMS_SPAWN),
                FRAC_PI_2,
            ) else {
                return Err(CommandFailure::failed());
            };
            world.pg_state.target_vehicle_id = Some(vid);
            output.success(
                &call.invocation,
                format!("Spawned proving ground target Abrams #{vid}").into_text(),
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
                format!("Spawned test soldier NPC #{npc_id}").into_text(),
                Feedback::Source,
            );
            Ok(npc_id as i32)
        }
        S0Branch::Ammo => {
            let slot_str = context.arg(&call.invocation, call.command.ammo_slot)?;
            let slot_text: String = slot_str.chars().collect();
            let Some(slot) = parse_ammo_slot(&slot_text) else {
                return Err(CommandFailure(Text::text(format!(
                    "Unknown ammo slot or shell ID: {slot_text}"
                ))));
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
                    "Enter a vehicle before switching ammo",
                )));
            };
            let Ok((_, mut v)) = world.vehicles.get_mut(occ_entity) else {
                return Err(CommandFailure::failed());
            };
            v.selected_ammo_slot = slot;
            output.success(
                &call.invocation,
                format!("Selected ammo slot {slot}").into_text(),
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
                    "Restored {restored} destructible blocks & respawned {} test NPCs",
                    spawned_npcs.len()
                )
                .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(restored as i32)
        }
        S0Branch::Hit => {
            let target_str = context.arg(&call.invocation, call.command.hit_target)?;
            let target_name: String = target_str.chars().collect();
            let damage = context
                .opt(&call.invocation, call.command.hit_damage)?
                .unwrap_or(50.0);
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
                    format!("Applied {damage:.1} medical damage to {target_name}").into_text(),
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
                    "No target player zone or vehicle module found",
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
                    "Unknown zone or module: {target_name}"
                ))));
            };
            m.hp = (m.hp - damage).max(0.0);
            if m.hp <= 0.0 {
                m.destroyed = true;
            }
            let mod_id = m.id.clone();
            let mod_hp = m.hp;
            let mod_max_hp = m.max_hp;
            let mod_destroyed = m.destroyed;
            if target_name.eq_ignore_ascii_case("hull_ammo") && mod_destroyed {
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
                format!("Damaged module {target_name} (-{damage:.1} HP)").into_text(),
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
                v.damage = VehicleDamageState::new(spec);
                v.barrel_heat = vec![BarrelHeatState::default(); spec.weapons.len()];
                v.weapon_cooldowns_s = vec![0.0; spec.weapons.len()];
                v.detached_turret = None;
                v.turret = TurretState::default();
            }
            output.success(
                &call.invocation,
                "Repaired player & vehicle".into_text(),
                Feedback::Source,
            );
            Ok(1)
        }
    }
}
