use std::collections::{HashMap, HashSet};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Commands, DetectChangesMut, IntoScheduleConfigs, Query, Res, Single, With,
};
use bevy_math::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::{
    PoseSystems, TeleportState, player_network_id, process_movement,
};
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_pose::Pose;
use sector0_medical::{
    BodyZone, DismembermentKind, LifeState, PlayerMedicalState, apply_zone_damage, step_medical,
};
use sector0_protocol::messages::{
    BodyZone as ProtoBodyZone, CorpseRagdollMsg, DismembermentKind as ProtoDismember,
    LifeStateKind, MedicalStateMsg, ServerMessage, ZoneHealthEntry,
};

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::TickBrokenBlocks;
use crate::net_bridge::broadcast_sector0;
use crate::vehicle_plugin::{
    Vehicle, VehicleCatalog, VehicleOccupant, build_seat_occupancy_msg_from_lookup,
    find_safe_exit_position,
};

const FIXED_TICK_DT_S: f32 = 0.05;
const BASE_WALK_SPEED_MPS: f64 = 4.35;

#[derive(Component, Debug, Clone, Default)]
pub struct PlayerMedical(pub PlayerMedicalState);

#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct LastTrackedPos(pub Option<DVec3>);

#[derive(Message, Clone, Copy, Debug)]
pub struct PlayerMedicalDamageEvent {
    pub player: Entity,
    pub zone: BodyZone,
    pub damage: f32,
    pub is_explosive: bool,
    pub impulse: [f32; 3],
}

#[derive(Clone, Default)]
pub struct Sector0MedicalPlugin;

impl Plugin for Sector0MedicalPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            let _ = sub_app.try_register_required_components::<Player, PlayerMedical>();
            let _ = sub_app.try_register_required_components::<Player, LastTrackedPos>();
            sub_app.add_message::<PlayerMedicalDamageEvent>();
            sub_app.add_systems(
                FixedUpdate,
                clamp_impaired_player_movement
                    .in_set(TickSet::ClientInput)
                    .after(process_movement),
            );
            sub_app.add_systems(
                FixedUpdate,
                step_medical_simulation
                    .in_set(TickSet::Simulate)
                    .after(crate::destruct_plugin::process_explosions),
            );
            sub_app.add_systems(
                FixedUpdate,
                override_downed_pose
                    .after(PoseSystems::Select)
                    .before(PoseSystems::Publish),
            );
        });
    }
}

pub fn to_proto_zone(z: BodyZone) -> ProtoBodyZone {
    match z {
        BodyZone::Head => ProtoBodyZone::Head,
        BodyZone::Thorax => ProtoBodyZone::Thorax,
        BodyZone::Stomach => ProtoBodyZone::Stomach,
        BodyZone::LeftArm => ProtoBodyZone::LeftArm,
        BodyZone::RightArm => ProtoBodyZone::RightArm,
        BodyZone::LeftLeg => ProtoBodyZone::LeftLeg,
        BodyZone::RightLeg => ProtoBodyZone::RightLeg,
    }
}

pub fn build_medical_state_msg(entity_id: u32, state: &PlayerMedicalState) -> MedicalStateMsg {
    let (life_state, bleedout_s) = match state.life_state {
        LifeState::Alive => (LifeStateKind::Alive, 0.0),
        LifeState::Downed { bleedout_s } => (LifeStateKind::Downed, bleedout_s),
        LifeState::Dead => (LifeStateKind::Dead, 0.0),
    };
    let zones = state.zones.map(|z| ZoneHealthEntry {
        zone: to_proto_zone(z.zone),
        hp: z.hp,
        max_hp: z.max_hp,
        fractured: z.fractured,
        bleeding: z.bleeding,
    });
    MedicalStateMsg {
        entity_id,
        life_state,
        bleedout_s,
        movement_speed_mult: state.movement_speed_mult,
        aim_sway_mult: state.aim_sway_mult,
        zones,
    }
}

fn build_corpse_ragdoll_msg(
    entity_id: u32,
    pos: DVec3,
    impulse: [f32; 3],
    kind: DismembermentKind,
    spawn_blood_pool: bool,
) -> CorpseRagdollMsg {
    let (dismemberment, destroyed_zone) = match kind {
        DismembermentKind::IntactRagdoll => (ProtoDismember::IntactRagdoll, None),
        DismembermentKind::ZoneDestroyed(z) => {
            (ProtoDismember::ZoneDestroyed, Some(to_proto_zone(z)))
        }
        DismembermentKind::FullBlastScatter => (ProtoDismember::FullBlastScatter, None),
        DismembermentKind::Crushed => (ProtoDismember::Crushed, None),
    };
    CorpseRagdollMsg {
        entity_id,
        pos: pos.to_array(),
        impulse,
        dismemberment,
        destroyed_zone,
        spawn_blood_pool,
    }
}

#[inline]
pub(crate) fn is_invulnerable_gamemode(gm: Option<&PlayerGameMode>) -> bool {
    matches!(
        gm,
        Some(PlayerGameMode(GameMode::Creative | GameMode::Spectator))
    )
}

type ImpairedPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static PlayerMedical,
        Option<&'static PlayerGameMode>,
        Option<&'static VehicleOccupant>,
        &'static mut Transform,
        &'static mut TeleportState,
        &'static mut LastTrackedPos,
    ),
    With<Player>,
>;

type MedicalPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static mut Transform,
        &'static mut LastTrackedPos,
        &'static mut PlayerMedical,
        Option<&'static VehicleOccupant>,
    ),
    With<Player>,
>;

fn clamp_impaired_player_movement(mut players: ImpairedPlayerQuery<'_, '_>) {
    let dt = f64::from(FIXED_TICK_DT_S);
    for (med, gm, occupant, mut transform, mut tp_state, mut last_pos) in &mut players {
        if occupant.is_some() || is_invulnerable_gamemode(gm) {
            last_pos.0 = Some(transform.translation);
            continue;
        }
        let mult = f64::from(med.0.movement_speed_mult);
        if mult >= 0.999 {
            last_pos.0 = Some(transform.translation);
            continue;
        }
        let Some(prev) = last_pos.0 else {
            last_pos.0 = Some(transform.translation);
            continue;
        };
        if med.0.life_state == LifeState::Dead {
            // Lock KIA players in place without calling `tp_state.sync`, so MCRS snaps clients
            // back to their death spot instead of allowing client-side crawling.
            if (transform.translation - prev).length_squared() > 1e-8 {
                transform.set_if_neq(transform.with_translation(prev));
            }
            last_pos.0 = Some(transform.translation);
            continue;
        }
        let max_horiz_step = BASE_WALK_SPEED_MPS * mult * dt;
        let dx = transform.translation.x - prev.x;
        let dz = transform.translation.z - prev.z;
        let horiz_dist = (dx * dx + dz * dz).sqrt();
        if horiz_dist > max_horiz_step + 1e-4 {
            let scale = if horiz_dist > 1e-9 {
                max_horiz_step / horiz_dist
            } else {
                0.0
            };
            let clamped = DVec3::new(
                prev.x + dx * scale,
                transform.translation.y.min(prev.y + 0.1),
                prev.z + dz * scale,
            );
            transform.set_if_neq(transform.with_translation(clamped));
            tp_state.sync(*transform);
        }
        last_pos.0 = Some(transform.translation);
    }
}

#[allow(clippy::too_many_arguments)]
fn unseat_player(
    commands: &mut Commands,
    catalog: &VehicleCatalog,
    view: Option<&DimensionView<'_>>,
    blocks: Option<&Blocks>,
    tick_broken: &HashSet<[i32; 3]>,
    vehicles: &mut Query<&mut Vehicle>,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    net_ids: &HashMap<Entity, u32>,
    player: Entity,
    occupant: Option<&VehicleOccupant>,
    transform: &mut Transform,
    last_pos: &mut LastTrackedPos,
) -> DVec3 {
    let mut final_pos = transform.translation;
    if let Some(occ) = occupant {
        if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity) {
            if let Some(spec) = catalog.get(&v.spec_id) {
                final_pos =
                    find_safe_exit_position(spec, &v, &occ.seat_id, view, blocks, tick_broken);
            } else {
                let pref_sign = if occ.seat_id == "commander_sight" {
                    1.0_f64
                } else {
                    -1.0_f64
                };
                let right = v.chassis.rotation() * glam::Vec3::X;
                let hull_exit = v.chassis.pos + right.as_dvec3() * (3.0 * pref_sign);
                final_pos = DVec3::new(hull_exit.x, v.chassis.pos.y, hull_exit.z);
            }
            v.remove_occupant(player, &occ.seat_id);
            let occ_msg = build_seat_occupancy_msg_from_lookup(&v, |e| net_ids.get(&e).copied());
            broadcast_sector0(
                packets,
                sessions.iter().copied(),
                &ServerMessage::SeatOccupancy(occ_msg),
            );
        }
        // Omit `tp_state.sync` so MCRS sends `ClientboundPlayerPosition` placing ejected crew clear of the wreck.
        if transform.translation != final_pos {
            *transform = transform.with_translation(final_pos);
        }
        last_pos.0 = Some(final_pos);
        commands.entity(player).remove::<VehicleOccupant>();
    }
    final_pos
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_medical_simulation(
    dimension: Single<Entity, With<Dimension>>,
    catalog: Res<VehicleCatalog>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    mut events: MessageReader<PlayerMedicalDamageEvent>,
    mut players: MedicalPlayerQuery<'_, '_>,
    mut vehicles: Query<&mut Vehicle>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let dt = FIXED_TICK_DT_S;
    let view = world.get(*dimension);
    let sessions: Vec<PlayerSession> = players.iter().map(|(_, o, _, _, _, _, _)| o.0).collect();
    let net_ids: HashMap<Entity, u32> = players
        .iter()
        .map(|(e, o, _, _, _, _, _)| (e, player_network_id(o.0) as u32))
        .collect();
    let mut dirty_players: Vec<Entity> = Vec::new();

    for ev in events.read() {
        let Ok((entity, owner, gm, mut transform, mut last_pos, mut med, occupant)) =
            players.get_mut(ev.player)
        else {
            continue;
        };
        if is_invulnerable_gamemode(gm) {
            continue;
        }
        let outcome = apply_zone_damage(&mut med.0, ev.zone, ev.damage, ev.is_explosive);
        let net_id = player_network_id(owner.0) as u32;
        if !dirty_players.contains(&entity) {
            dirty_players.push(entity);
        }
        if let Some(kind) = outcome.ragdoll {
            let ragdoll_pos = unseat_player(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                entity,
                occupant,
                &mut transform,
                &mut last_pos,
            );
            last_pos.0 = Some(ragdoll_pos);
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::CorpseRagdoll(build_corpse_ragdoll_msg(
                    net_id,
                    ragdoll_pos,
                    ev.impulse,
                    kind,
                    outcome.spawn_blood_pool,
                )),
            );
        } else if matches!(outcome.life_state, LifeState::Downed { .. }) {
            let _ = unseat_player(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                entity,
                occupant,
                &mut transform,
                &mut last_pos,
            );
        }
    }

    for (entity, owner, gm, mut transform, mut last_pos, mut med, occupant) in &mut players {
        if is_invulnerable_gamemode(gm) {
            let healthy = PlayerMedicalState::new();
            if med.0 != healthy {
                med.0 = healthy;
                if !dirty_players.contains(&entity) {
                    dirty_players.push(entity);
                }
            }
            continue;
        }
        let prev_life = med.0.life_state;
        let any_bleeding = med.0.zones.iter().any(|z| z.bleeding);
        if !matches!(prev_life, LifeState::Downed { .. }) && !any_bleeding {
            continue;
        }
        let ragdoll = step_medical(&mut med.0, dt);
        if !dirty_players.contains(&entity) && (med.0.life_state != prev_life || ragdoll.is_some())
        {
            dirty_players.push(entity);
        }
        if prev_life != LifeState::Dead
            && let Some(kind) = ragdoll
        {
            let ragdoll_pos = unseat_player(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                entity,
                occupant,
                &mut transform,
                &mut last_pos,
            );
            last_pos.0 = Some(ragdoll_pos);
            let net_id = player_network_id(owner.0) as u32;
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::CorpseRagdoll(build_corpse_ragdoll_msg(
                    net_id,
                    ragdoll_pos,
                    [0.0, 0.5, 0.0],
                    kind,
                    true,
                )),
            );
        } else if matches!(prev_life, LifeState::Alive)
            && matches!(med.0.life_state, LifeState::Downed { .. })
        {
            let _ = unseat_player(
                &mut commands,
                &catalog,
                view.as_ref(),
                blocks.as_deref(),
                &tick_broken.0,
                &mut vehicles,
                &mut packets,
                &sessions,
                &net_ids,
                entity,
                occupant,
                &mut transform,
                &mut last_pos,
            );
        }
    }

    for entity in dirty_players {
        if let Ok((_, owner, _, _, _, med, _)) = players.get(entity) {
            let net_id = player_network_id(owner.0) as u32;
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::MedicalState(build_medical_state_msg(net_id, &med.0)),
            );
        }
    }
}

fn override_downed_pose(
    mut all_impaired: Query<(&PlayerMedical, Option<&PlayerGameMode>, &mut Pose), With<Player>>,
) {
    for (med, gm, mut pose) in &mut all_impaired {
        if is_invulnerable_gamemode(gm) {
            continue;
        }
        match med.0.life_state {
            LifeState::Downed { .. } => {
                pose.set_if_neq(Pose::Swimming);
            }
            LifeState::Dead => {
                pose.set_if_neq(Pose::Dying);
            }
            LifeState::Alive => {}
        }
    }
}
