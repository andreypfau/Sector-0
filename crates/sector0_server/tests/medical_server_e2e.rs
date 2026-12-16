#![recursion_limit = "256"]

use std::path::PathBuf;
use std::time::Instant;

use bevy_app::{App, SubApp, TaskPoolOptions, TaskPoolPlugin};
use bevy_asset::AssetPlugin;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::Messages;
use bevy_ecs::prelude::{Commands, Query, Res, With};
use bevy_ecs::system::RunSystemOnce;
use bevy_ecs::world::World;
use bevy_math::{DVec3, Vec2};
use bevy_state::app::{AppExtStates, StatesPlugin};
use bevy_state::prelude::NextState;
use bevy_time::{Fixed, Time, TimePlugin};
use bytes::Bytes;
use glam::DVec3 as GlamDVec3;
use mcrs_minecraft_assets::AppState;
use mcrs_minecraft_assets::packs::{PackLayering, PackRoots, register_pack_sources};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_chunk::ColumnHeights;
use mcrs_minecraft_command_engine::CommandPlugin;
use mcrs_minecraft_command_vanilla::{VanillaCommands, VanillaCommandsPlugin};
use mcrs_minecraft_dimension::Dimension as DimKey;
use mcrs_minecraft_engine::drain_dim_spawn_queue;
use mcrs_minecraft_engine_edge::{
    Answers, DimInputs, DimInputsPlugin, HostAnchorRef, SessionBundle, deliver_answers,
};
use mcrs_minecraft_engine_host::{
    DimCells, DimCellsPlugin, DimSubAppHandle, JoinPlaced, JoinRequested, ToDim,
};
use mcrs_minecraft_engine_item::{ItemPlugin, Slots};
use mcrs_minecraft_engine_player::{
    PersistedSnapshotExt, PlayerPersistencePlugin, player_network_id,
};
use mcrs_minecraft_engine_registries::{
    install_item_table, install_registries, test_corpus, test_item_table,
};
use mcrs_minecraft_engine_server::Placement;
use mcrs_minecraft_engine_shared::{
    DefaultGameMode, DefaultOpLevel, GameProfile, InboundPlayerDespawn, InboundPlayerPacket,
    InboundPlayerSpawn, OpList, OpListEntry, OutboundPlayerAttached, OutboundPlayerPacket,
    PacketPayload, PacketTarget, PersistedSnapshot, PlayerOpLevel,
};
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
use mcrs_minecraft_engine_world::session::{
    Owner, Place, PlayerSession, PlayerSessionCounter, SessionPlacement,
};
use mcrs_minecraft_engine_world::world::dimension::{Dimension as WorldDim, DimensionTypeConfig};
use mcrs_minecraft_engine_world::world::dimension_builders::{DimensionBuild, DimensionBuilders};
use mcrs_minecraft_engine_world::world::storage::column::{
    ColumnIndex, ColumnPos, ColumnSections, ColumnSlot,
};
use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
use mcrs_minecraft_engine_world::world::storage::section_stage::SectionStage;
use mcrs_minecraft_engine_world::world::sub_app::{
    DimDespawnQueue, DimSpawnQueue, DimSpawnRequest,
};
use mcrs_minecraft_engine_world::world_placement::WorldPlacement;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_game_registries::registry_load::test_registries;
use mcrs_minecraft_heightmap::{
    MotionHeightmap, NoLeavesHeightmap, SolidHeightmap, SurfaceHeightmap,
};
use mcrs_minecraft_inventory_server::InventoryServerPlugin;
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_network::ConnectionState;
use mcrs_minecraft_network::metrics::PacketDispatcher;
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::uuid::Uuid;
use mcrs_minecraft_protocol::{Bounded, Decode, Encode, Packet, VarInt};
use mcrs_minecraft_protocol_game::serverbound::ServerboundPlayerLoaded;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_registries::Resolver;
use mcrs_minecraft_resource::{ResourceKeyBuf, rl};
use mcrs_minecraft_vanilla_inventory::{VanillaInventoryPlugin, VanillaInventoryRequests};
use mcrs_voxel::{BlockStateId, LocalPos, SectionPos};
use sector0_medical::{AnatomicalHit, BodyZone, DamageCause, LifeState, WoundKind};
use sector0_protocol::messages::{
    BodyZone as ProtoBodyZone, ClientMessage, MedicalActionCommitMsg, MedicalHoldMsg, NpcPosture,
    SeatActionKind, SeatActionMsg, ServerMessage,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_server::Sector0ServerPlugin;
use sector0_server::equipment_items::EquipmentRequestSource;
use sector0_server::intel_plugin::TEAM_FRIENDLY;
use sector0_server::medical_items::{
    ITEM_ID_ADRENALINE_SYRINGE, ITEM_ID_ANALGIN_BLISTER, ITEM_ID_ASEPTIC_BANDAGE,
    ITEM_ID_FIELD_PLASTER, give_full_medkit, read_blister_mask_from_custom_data,
    read_slot_medical_item,
};
use sector0_server::medical_plugin::{
    ACK_ACCEPTED, ACK_CANCELLED, ACK_COMPLETED, PlayerCorpseEntity, PlayerMedical,
    PlayerMedicalDamageEvent, PlayerPostureState,
};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleIndex, spawn_vehicle_with_team,
};

const ALICE_UUID: Uuid = Uuid::from_u128(0x000E_2001_0001);
const BOB_UUID: Uuid = Uuid::from_u128(0x000E_2001_0002);
const CHARLIE_UUID: Uuid = Uuid::from_u128(0x000E_2001_0003);

fn build_dimension_inventory(host: &World, _: &DimensionBuild<'_>, sub_app: &mut SubApp) {
    if let Some(table) = host.get_resource::<ItemTable>().copied() {
        sub_app.insert_resource(table);
    }
    sub_app.add_plugins((
        ItemPlugin::default(),
        VanillaInventoryPlugin,
        InventoryServerPlugin,
    ));
}

struct TestServer {
    app: App,
    dim: Entity,
}

impl TestServer {
    fn start() -> Self {
        let mut app = App::new();
        app.add_plugins(TaskPoolPlugin {
            task_pool_options: TaskPoolOptions::with_num_threads(2),
        });
        register_pack_sources(
            &mut app,
            &PackRoots {
                assets: ".".to_owned(),
                vanilla: PathBuf::from("."),
            },
            PackLayering {
                local_packs: Vec::new(),
                builtin: |_| None,
            },
        );
        app.add_plugins(AssetPlugin {
            watch_for_changes_override: Some(false),
            file_path: ".".to_owned(),
            ..Default::default()
        });
        app.add_plugins(TimePlugin);
        app.insert_resource(Time::<Fixed>::from_hz(20.0));
        app.add_plugins(StatesPlugin);
        app.add_plugins(PlayerPersistencePlugin);
        app.init_state::<AppState>();

        app.add_message::<OutboundPlayerPacket>();
        app.add_message::<InboundPlayerPacket>();
        app.add_message::<OutboundPlayerAttached>();
        app.add_message::<InboundPlayerDespawn>();
        app.add_message::<JoinRequested>();
        app.add_message::<JoinPlaced>();
        app.init_resource::<DimSpawnQueue>();
        app.init_resource::<DimDespawnQueue>();
        app.init_resource::<PlayerSessionCounter>();
        app.insert_resource(WorldPlacement(Placement::Inline));
        app.add_plugins((DimCellsPlugin, DimInputsPlugin));

        let registries = test_registries().clone();
        let (blocks, items) = test_corpus();
        install_registries(
            app.world_mut(),
            registries.clone(),
            blocks.clone(),
            items.clone(),
        );
        install_item_table(app.world_mut(), test_item_table()).expect("item table installs");

        app.world_mut()
            .get_resource_or_init::<DimensionBuilders>()
            .add(build_dimension_inventory);

        app.add_plugins(CommandPlugin::<VanillaCommands>::new());
        app.add_plugins(VanillaCommandsPlugin);
        app.add_plugins(Sector0ServerPlugin);

        app.insert_resource(OpList::new([OpListEntry {
            uuid: ALICE_UUID,
            name: "Alice".into(),
            level: 4,
            bypasses_player_limit: false,
        }]));
        app.insert_resource(DefaultOpLevel(PlayerOpLevel(0)));
        app.insert_resource(DefaultGameMode(GameMode::Survival));

        app.finish();
        app.world_mut()
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Playing);
        app.update();

        for _ in 0..16 {
            app.world_mut().spawn_empty();
        }
        let dim_type = Resolver::id(
            &registries,
            &ResourceKeyBuf::from_location(rl!("minecraft:overworld").into()),
        )
        .expect("overworld dimension type exists");
        app.world_mut()
            .resource_mut::<DimSpawnQueue>()
            .0
            .push(DimSpawnRequest {
                dimension: ResourceKeyBuf::from_location(rl!("minecraft:overworld").into()),
                dimension_type: dim_type,
            });
        drain_dim_spawn_queue(&mut app);

        let dim = app
            .world()
            .try_query::<(Entity, &DimSubAppHandle, &ResourceKeyBuf<DimKey>)>()
            .expect("dim handle query")
            .iter(app.world())
            .find(|(_, _, key)| key.as_str() == "minecraft:overworld")
            .map(|(entity, _, _)| entity)
            .expect("overworld spawned");

        let mut server = Self { app, dim };
        server.load_flat_columns(-2..=2, -4..=2);
        server.ticks_all(2);
        server
    }

    fn dim_world(&mut self) -> &mut World {
        self.app
            .world_mut()
            .resource_mut::<DimCells>()
            .into_inner()
            .cell_sub_apps_mut(self.dim)
            .next()
            .expect("dim sub_app")
            .world_mut()
    }

    fn load_flat_columns(
        &mut self,
        cx_range: std::ops::RangeInclusive<i32>,
        cz_range: std::ops::RangeInclusive<i32>,
    ) {
        let world = self.dim_world();
        let blocks = world.resource::<Blocks>().clone();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let dirt = blocks.default_state("minecraft:dirt").unwrap();
        let grass = blocks.default_state("minecraft:grass_block").unwrap();
        let bedrock = blocks.default_state("minecraft:bedrock").unwrap();

        let (dimension, config) = world
            .query_filtered::<(Entity, &DimensionTypeConfig), With<WorldDim>>()
            .single(world)
            .map(|(e, c)| (e, *c))
            .unwrap();
        let min_section = config.min_y >> 4;
        let section_count = config.section_count as usize;
        let flat_section = GROUND_SURFACE_Y >> 4;

        for cx in cx_range {
            for cz in cz_range.clone() {
                let mut sections = ColumnSections::new(min_section, section_count);
                for chunk_y in min_section..min_section + config.section_count as i32 {
                    let states = if chunk_y < flat_section {
                        SectionStates::homogeneous(stone)
                    } else if chunk_y == flat_section {
                        let mut s = SectionStates::homogeneous(BlockStateId::AIR);
                        for lx in 0..16_u8 {
                            for lz in 0..16_u8 {
                                s.set(LocalPos::new(lx, 0, lz), bedrock);
                                s.set(LocalPos::new(lx, 1, lz), dirt);
                                s.set(LocalPos::new(lx, 2, lz), dirt);
                                s.set(LocalPos::new(lx, 3, lz), grass);
                            }
                        }
                        s
                    } else {
                        SectionStates::homogeneous(BlockStateId::AIR)
                    };
                    let section = world.spawn(SectionStage::Loaded).id();
                    let pos = SectionPos::new(cx, chunk_y, cz);
                    let mut index = world.get_mut::<SectionIndex>(dimension).unwrap();
                    index.insert(pos, section);
                    index.land(pos, section, ChunkBlocks::new(states), None, false);
                    sections.set_loaded(chunk_y, section);
                }
                let mut surface = ColumnHeights::new(config.height, config.min_y);
                for x in 0..16 {
                    for z in 0..16 {
                        surface.set(x, z, GROUND_SURFACE_Y);
                    }
                }
                let col = world
                    .spawn((
                        sections,
                        SurfaceHeightmap(surface.clone()),
                        SolidHeightmap(surface.clone()),
                        MotionHeightmap(surface.clone()),
                        NoLeavesHeightmap(surface),
                    ))
                    .id();
                world.get_mut::<ColumnIndex>(dimension).unwrap().insert(
                    ColumnPos::new(cx, cz),
                    ColumnSlot {
                        entity: col,
                        section_count: config.section_count,
                    },
                );
            }
        }
    }

    fn join_player(&mut self, uuid: Uuid, name: &str, pos: DVec3) -> (Entity, PlayerSession) {
        let session = self
            .app
            .world_mut()
            .resource_mut::<PlayerSessionCounter>()
            .next();
        let anchor = self
            .app
            .world_mut()
            .spawn((
                GameProfile {
                    id: uuid,
                    username: name.into(),
                    properties: Vec::new(),
                },
                SessionBundle::placed(session, SessionPlacement::new(Place::Joining(self.dim), 0)),
            ))
            .id();
        self.app.world_mut().spawn(HostAnchorRef(anchor));
        let snapshot =
            PersistedSnapshot::joining_player(uuid, name.into(), pos, Vec2::new(0.0, 0.0), None);
        let sent = self
            .app
            .world_mut()
            .resource_mut::<DimInputs>()
            .send_control(
                self.dim,
                ToDim::Spawn(InboundPlayerSpawn {
                    session,
                    snapshot,
                    dimensions: Vec::new().into(),
                }),
            );
        assert!(sent);
        self.ticks_all(2);
        self.send_packet(session, &ServerboundPlayerLoaded);
        self.ticks_all(1);
        (self.player_entity(session), session)
    }

    fn despawn_player(&mut self, session: PlayerSession) {
        let _ = self
            .app
            .world_mut()
            .resource_mut::<DimInputs>()
            .send_control(self.dim, ToDim::Despawn(InboundPlayerDespawn { session }));
        self.ticks_all(2);
    }

    fn send_packet<P: Packet + Encode>(&mut self, session: PlayerSession, packet: &P) {
        let mut data = Vec::new();
        packet.encode(&mut data).unwrap();
        let data = Bytes::from(data);
        let trigger = PacketDispatcher::serverbound()
            .with_play(mcrs_minecraft_engine_edge::GAME_SERVERBOUND)
            .dispatch(ConnectionState::Game, P::ID, &data)
            .unwrap();
        let sent = self
            .app
            .world_mut()
            .resource_mut::<DimInputs>()
            .try_send_serverbound(
                self.dim,
                InboundPlayerPacket {
                    session,
                    id: P::ID,
                    data,
                    trigger,
                    acknowledged_tick: 0,
                    arrival: Instant::now(),
                },
            );
        assert!(sent.is_ok());
    }

    fn send_sector0(&mut self, session: PlayerSession, msg: &ClientMessage) {
        let bytes = encode_client(msg).expect("client msg encodes");
        let channel = rl!("sector0:v1");
        let pkt = mcrs_minecraft_protocol_game::serverbound::ServerboundCustomPayload(
            common::serverbound::Payload::Raw(common::serverbound::CustomPayload {
                channel,
                data: Bounded(mcrs_minecraft_protocol::RawBytes(&bytes)),
            }),
        );
        self.send_packet(session, &pkt);
    }

    fn ticks_all(&mut self, n: usize) -> Vec<OutboundPlayerPacket> {
        let mut out = Vec::new();
        for _ in 0..n {
            self.app.update();
            mcrs_minecraft_engine_server::runner::between_ticks(&mut self.app);
            deliver_answers(self.app.world_mut(), Answers::All);
            out.extend(
                self.app
                    .world_mut()
                    .resource_mut::<Messages<OutboundPlayerPacket>>()
                    .drain(),
            );
        }
        out
    }

    fn player_entity(&mut self, session: PlayerSession) -> Entity {
        let world = self.dim_world();
        world
            .query_filtered::<(Entity, &Owner), With<Player>>()
            .iter(world)
            .find(|(_, owner)| owner.0 == session)
            .map(|(e, _)| e)
            .expect("player exists in dim")
    }

    fn give_medkit(&mut self, player: Entity) {
        let world = self.dim_world();
        let granted = world
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<(&Slots, Option<&PlayerGameMode>)>,
                      table: Option<Res<ItemTable>>,
                      vanilla_req: Option<Res<VanillaInventoryRequests>>,
                      eq_src: Option<Res<EquipmentRequestSource>>| {
                    let (slots, gm) = players.get(player).unwrap();
                    give_full_medkit(
                        player,
                        slots,
                        gm,
                        table.as_deref(),
                        vanilla_req.is_some(),
                        eq_src.map(|s| s.0),
                        &mut commands,
                    )
                },
            )
            .unwrap();
        assert_eq!(granted, 16);
        self.ticks_all(2);
    }

    fn find_med_slot(&mut self, player: Entity, want_id: &str) -> Option<(u8, u16)> {
        let want = want_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(move |players: Query<&Slots>, cd: Query<&CustomData>| {
                let slots = players.get(player).ok()?;
                for idx in 0..36u16 {
                    if let Some((id, charges, _)) = read_slot_medical_item(slots, idx, &cd)
                        && id == want
                    {
                        return Some((idx as u8, charges));
                    }
                }
                None
            })
            .unwrap()
    }

    fn spawn_vehicle(&mut self, spec_id: &str, pos: GlamDVec3) -> u32 {
        let spec_id = spec_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(
                move |mut commands: Commands,
                      catalog: Res<VehicleCatalog>,
                      mut next_ids: bevy_ecs::prelude::ResMut<NextIds>,
                      mut index: bevy_ecs::prelude::ResMut<VehicleIndex>,
                      mut packets: bevy_ecs::prelude::MessageWriter<OutboundPlayerPacket>| {
                    spawn_vehicle_with_team(
                        &mut commands,
                        &catalog,
                        &mut next_ids,
                        &mut index,
                        &mut packets,
                        &[],
                        &spec_id,
                        pos,
                        0.0,
                        TEAM_FRIENDLY,
                    )
                    .expect("vehicle spawns")
                },
            )
            .unwrap()
    }
}

fn decode_for_session(
    packets: &[OutboundPlayerPacket],
    session: PlayerSession,
) -> Vec<ServerMessage> {
    let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload").unwrap();
    let mut out = Vec::new();
    for pkt in packets {
        let matches = match &pkt.target {
            PacketTarget::SinglePlayer(s) => *s == session,
            PacketTarget::PlayerSet(set) => set.contains(&session),
            PacketTarget::AllPlayers | PacketTarget::AllInDim(_) => true,
        };
        if !matches {
            continue;
        }
        if let PacketPayload::OwnEntityState(bytes) = &pkt.data {
            let mut slice = bytes.as_ref();
            if let Ok(id) = VarInt::decode(&mut slice)
                && id.0 == custom_payload_id
                && let Ok(common::clientbound::Payload::Raw(raw)) =
                    common::clientbound::Payload::decode(&mut slice)
                && raw.channel == rl!("sector0:v1")
            {
                out.push(decode_server(raw.data.0.0).expect("valid server msg"));
            }
        }
    }
    out
}

#[test]
fn restored_medical_component_publishes_life_state_without_waiting_for_new_damage() {
    let mut server = TestServer::start();
    let (player, session) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0.0, -60.0, 2.0));
    let mut saved = PlayerMedical::default();
    saved.0.life_state = LifeState::Dead;
    server
        .dim_world()
        .entity_mut(player)
        .remove::<PlayerMedical>()
        .insert(saved);
    let packets = server.ticks_all(2);
    let messages = decode_for_session(&packets, session);
    assert!(messages.iter().any(|m| matches!(m, ServerMessage::MedicalState(s) if s.life_state == sector0_protocol::LifeStateKind::Dead)));
    assert!(messages.iter().any(|m| matches!(m, ServerMessage::MedicalDetailedState(s) if s.life_state == sector0_protocol::LifeStateKind::Dead)));
}

#[test]
fn inbound_session_and_commit_heals_bleed_consumes_item_and_emits_detailed_state() {
    let mut server = TestServer::start();
    let (alice, alice_sess) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0.0, -60.0, 2.0));
    server.give_medkit(alice);

    // Apply shrapnel LightBleed (severity <= 0.65) to RightArm.
    server.dim_world().write_message(PlayerMedicalDamageEvent {
        player: alice,
        hit: AnatomicalHit::default_for(BodyZone::RightArm),
        damage: 14.0,
        cause: DamageCause::Shrapnel,
        caliber_mm: 0.0,
        overpressure_kpa: 0.0,
        blast_dist_m: 10.0,
        impulse: [0.0; 3],
        ballistic_wound: None,
        shrapnel_rng_unit: None,
    });
    server.ticks_all(2);

    // Ensure a light bleed wound is present and grab its wound_id.
    let _wound_id = {
        let world = server.dim_world();
        let med = world.get::<PlayerMedical>(alice).unwrap();
        let z = med.0.zone(BodyZone::RightArm);
        z.iter_wounds()
            .find(|w| w.kind == WoundKind::LightBleed)
            .expect("shrapnel caused LightBleed on RightArm")
            .wound_id
    };
    let (plaster_slot, init_charges) = server
        .find_med_slot(alice, ITEM_ID_FIELD_PLASTER)
        .expect("plaster in inventory");
    assert_eq!(init_charges, 1);

    // Start Plaster session on self RightArm.
    server.select_item(alice, plaster_slot);
    server.send_sector0(
        alice_sess,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            action: 0,
            request_id: 1,
            pulse: 0,
            target_kind: 0,
            target_id: player_network_id(alice_sess) as u32,
            zone: Some(ProtoBodyZone::RightArm),
            item_slot: plaster_slot,
            item_id: ITEM_ID_FIELD_PLASTER.to_owned(),
        }),
    );
    let pkts = server.ticks_all(2);
    let msgs = decode_for_session(&pkts, alice_sess);
    let session_id = msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::MedicalSessionAck(ack) if ack.status == ACK_ACCEPTED => {
                Some(ack.session_id)
            }
            _ => None,
        })
        .expect("expected MedicalSessionAck::Accepted");
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::PeerMedicalVisualSync(p) if p.anim_kind != 0)),
        "expected PeerMedicalVisualSync on procedure start"
    );

    let commit_pkts = server.finish_hold(alice_sess, 1, session_id);
    let commit_msgs = decode_for_session(&commit_pkts, alice_sess);
    assert!(
        commit_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::MedicalSessionAck(ack)
                if ack.session_id == session_id && ack.status == ACK_COMPLETED
        )),
        "expected MedicalSessionAck::Completed"
    );
    assert!(
        commit_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalDetailedState(_))),
        "expected MedicalDetailedState broadcast"
    );

    // Light bleed healed & plaster consumed from inventory.
    let med = server.dim_world().get::<PlayerMedical>(alice).unwrap();
    assert!(
        !med.0
            .zone(BodyZone::RightArm)
            .has_wound(WoundKind::LightBleed)
    );
    assert!(
        server.find_med_slot(alice, ITEM_ID_FIELD_PLASTER).is_none(),
        "single-charge field_plaster must be removed after commit"
    );
}

#[test]
fn medic_moving_beyond_2_5m_or_disconnecting_cancels_session_and_releases_lock() {
    let mut server = TestServer::start();
    let (alice, alice_sess) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0.0, -60.0, 2.0));
    let (bob, bob_sess) = server.join_player(BOB_UUID, "Bob", DVec3::new(1.5, -60.0, 2.0));
    let (charlie, charlie_sess) =
        server.join_player(CHARLIE_UUID, "Charlie", DVec3::new(1.5, -60.0, 3.2));
    server.give_medkit(alice);
    server.give_medkit(charlie);

    // Wound Bob's Thorax with LightBleed.
    server.dim_world().write_message(PlayerMedicalDamageEvent {
        player: bob,
        hit: AnatomicalHit::default_for(BodyZone::Thorax),
        damage: 20.0,
        cause: DamageCause::Shrapnel,
        caliber_mm: 0.0,
        overpressure_kpa: 0.0,
        blast_dist_m: 10.0,
        impulse: [0.0; 3],
        ballistic_wound: None,
        shrapnel_rng_unit: None,
    });
    server.ticks_all(2);

    let bob_net = player_network_id(bob_sess) as u32;
    let (alice_band_slot, _) = server
        .find_med_slot(alice, ITEM_ID_ASEPTIC_BANDAGE)
        .unwrap();
    let (charlie_band_slot, _) = server
        .find_med_slot(charlie, ITEM_ID_ASEPTIC_BANDAGE)
        .unwrap();

    // Alice starts bandaging Bob's Thorax -> Accepted.
    server.select_item(alice, alice_band_slot);
    server.send_sector0(
        alice_sess,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            action: 0,
            request_id: 2,
            pulse: 0,
            target_kind: 1,
            target_id: bob_net,
            zone: Some(ProtoBodyZone::Thorax),
            item_slot: alice_band_slot,
            item_id: ITEM_ID_ASEPTIC_BANDAGE.to_owned(),
        }),
    );
    let pkts1 = server.ticks_all(2);
    assert!(
        decode_for_session(&pkts1, alice_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED))
    );

    // Move Alice 4.0 m away (> 2.5 m) -> auto-cancelled!
    {
        let world = server.dim_world();
        let mut tf = world.get_mut::<Transform>(alice).unwrap();
        *tf = tf.with_translation(DVec3::new(-5.0, -60.0, 2.0));
    }
    let pkts_cancel = server.ticks_all(2);
    assert!(
        decode_for_session(&pkts_cancel, alice_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_CANCELLED)),
        "moving > 2.5 m must emit MedicalSessionAck::Cancelled"
    );

    // Charlie immediately acquires the lock on Bob's Thorax -> Accepted, then Charlie disconnects -> lock released!
    server.select_item(charlie, charlie_band_slot);
    server.send_sector0(
        charlie_sess,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            action: 0,
            request_id: 3,
            pulse: 0,
            target_kind: 1,
            target_id: bob_net,
            zone: Some(ProtoBodyZone::Thorax),
            item_slot: charlie_band_slot,
            item_id: ITEM_ID_ASEPTIC_BANDAGE.to_owned(),
        }),
    );
    let pkts_c = server.ticks_all(2);
    assert!(
        decode_for_session(&pkts_c, charlie_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED))
    );

    server.despawn_player(charlie_sess);

    // Move Alice back within 1.5 m -> Alice acquires lock cleanly after Charlie's disconnect.
    {
        let world = server.dim_world();
        let mut tf = world.get_mut::<Transform>(alice).unwrap();
        *tf = tf.with_translation(DVec3::new(0.5, -60.0, 2.0));
    }
    server.ticks_all(1);
    server.select_item(alice, alice_band_slot);
    server.send_sector0(
        alice_sess,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            action: 0,
            request_id: 4,
            pulse: 0,
            target_kind: 1,
            target_id: bob_net,
            zone: Some(ProtoBodyZone::Thorax),
            item_slot: alice_band_slot,
            item_id: ITEM_ID_ASEPTIC_BANDAGE.to_owned(),
        }),
    );
    let pkts_reacquire = server.ticks_all(2);
    assert!(
        decode_for_session(&pkts_reacquire, alice_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED)),
        "disconnected medic's lock must be released immediately"
    );
}

#[test]
fn enclosed_vehicle_fire_or_knockout_cancels_active_medical_session() {
    let mut server = TestServer::start();
    let vid = server.spawn_vehicle("m1a2_sepv3_abrams", GlamDVec3::new(0.0, -60.0, 6.0));
    let (alice, alice_sess) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0.0, -60.0, 3.0));
    server.give_medkit(alice);

    // Board Abrams driver seat (enclosed cab).
    server.send_sector0(
        alice_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: vid,
            seat_id: "driver_main".to_owned(),
        }),
    );
    server.ticks_all(2);
    assert!(
        server
            .dim_world()
            .get::<sector0_server::vehicle_plugin::VehicleOccupant>(alice)
            .is_some(),
        "Alice must be seated in driver_main"
    );

    // Wound Alice's RightArm with LightBleed and start bandaging inside the enclosed cab (legal on arms!).
    server.dim_world().write_message(PlayerMedicalDamageEvent {
        player: alice,
        hit: AnatomicalHit::default_for(BodyZone::RightArm),
        damage: 18.0,
        cause: DamageCause::Shrapnel,
        caliber_mm: 0.0,
        overpressure_kpa: 0.0,
        blast_dist_m: 10.0,
        impulse: [0.0; 3],
        ballistic_wound: None,
        shrapnel_rng_unit: None,
    });
    server.ticks_all(2);

    let (band_slot, _) = server
        .find_med_slot(alice, ITEM_ID_ASEPTIC_BANDAGE)
        .unwrap();
    server.select_item(alice, band_slot);
    server.send_sector0(
        alice_sess,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            action: 0,
            request_id: 5,
            pulse: 0,
            target_kind: 0,
            target_id: player_network_id(alice_sess) as u32,
            zone: Some(ProtoBodyZone::RightArm),
            item_slot: band_slot,
            item_id: ITEM_ID_ASEPTIC_BANDAGE.to_owned(),
        }),
    );
    let pkts_start = server.ticks_all(2);
    assert!(
        decode_for_session(&pkts_start, alice_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED))
    );

    // Trigger interior vehicle fire -> active medical session must cancel immediately!
    {
        let world = server.dim_world();
        let v_ent = *world.resource::<VehicleIndex>().0.get(&vid).unwrap();
        let mut veh = world.get_mut::<Vehicle>(v_ent).unwrap();
        veh.damage.fuel_fire_active = true;
    }
    let pkts_fire = server.ticks_all(2);
    assert!(
        decode_for_session(&pkts_fire, alice_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_CANCELLED)),
        "enclosed vehicle fire must cancel active medical session"
    );
}

#[test]
fn respawn_after_3s_resets_medical_and_postmortem_corpse_crush_leaves_live_player_untouched() {
    let mut server = TestServer::start();
    let death_spot = DVec3::new(8.0, -60.0, -10.0);
    let (alice, alice_sess) = server.join_player(ALICE_UUID, "Alice", death_spot);

    // Lethal 12.7 mm headshot -> Dead (IntactRagdoll) + spawns PlayerCorpseEntity.
    server.dim_world().write_message(PlayerMedicalDamageEvent {
        player: alice,
        hit: AnatomicalHit::default_for(BodyZone::Head),
        damage: 120.0,
        cause: DamageCause::Ballistic,
        caliber_mm: 12.7,
        overpressure_kpa: 0.0,
        blast_dist_m: 20.0,
        impulse: [1.0, 0.5, 0.0],
        ballistic_wound: None,
        shrapnel_rng_unit: None,
    });
    server.ticks_all(2);

    assert_eq!(
        server
            .dim_world()
            .get::<PlayerMedical>(alice)
            .unwrap()
            .0
            .life_state,
        LifeState::Dead
    );
    let corpse_count = {
        let world = server.dim_world();
        world.query::<&PlayerCorpseEntity>().iter(world).count()
    };
    assert_eq!(
        corpse_count, 1,
        "death must spawn a tracked PlayerCorpseEntity"
    );

    // Immediate respawn request right after death MUST be accepted without waiting!
    server.send_sector0(alice_sess, &ClientMessage::MedicalRespawnRequest);
    server.ticks_all(2);
    {
        let world = server.dim_world();
        let med = world.get::<PlayerMedical>(alice).unwrap();
        assert_eq!(med.0.life_state, LifeState::Alive);
        assert!((med.0.total_hp() - 440.0).abs() < 0.01);
        assert!((med.0.meta.energy - 100.0).abs() < 0.01);
        assert!((med.0.meta.hydration - 100.0).abs() < 0.01);
        assert_eq!(
            *world.get::<PlayerPostureState>(alice).unwrap(),
            PlayerPostureState::Normal
        );
    }

    // Drive a moving Abrams track band straight over the old PlayerCorpseEntity at death_spot!
    let vid = server.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(death_spot.x + 1.4, death_spot.y, death_spot.z),
    );
    {
        let world = server.dim_world();
        let v_ent = *world.resource::<VehicleIndex>().0.get(&vid).unwrap();
        let mut veh = world.get_mut::<Vehicle>(v_ent).unwrap();
        veh.chassis.vel = glam::DVec3::new(0.0, 0.0, -4.0);
    }
    let crush_pkts = server.ticks_all(4);
    let crush_msgs = decode_for_session(&crush_pkts, alice_sess);
    assert!(
        crush_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::CorpsePostMortemUpdate(u) if u.posture == NpcPosture::DeadCrushed
        )),
        "tank track running over old PlayerCorpseEntity must emit CorpsePostMortemUpdate(DeadCrushed)"
    );

    // Live respawned player remains completely healthy at 440 HP!
    let live_med = server.dim_world().get::<PlayerMedical>(alice).unwrap();
    assert_eq!(live_med.0.life_state, LifeState::Alive);
    assert!((live_med.0.total_hp() - 440.0).abs() < 0.01);
}

#[test]
fn fall_damage_over_8_5_mps_fractures_legs_and_sprinting_blacked_leg_drains_hp() {
    let mut server = TestServer::start();
    let (alice, _) = server.join_player(ALICE_UUID, "Alice", DVec3::new(-24.0, -50.0, 2.0));

    // Simulate realistic >= 5.0 block (6.0 m) fall across ticks (0.60 m per 0.05 s tick = 12 m/s) then 2 steady landing ticks.
    for y in [
        -50.0, -50.60, -51.20, -51.80, -52.40, -53.00, -53.60, -54.20, -54.80, -55.40, -56.00,
        -56.00, -56.00,
    ] {
        {
            let world = server.dim_world();
            let mut tf = world.get_mut::<Transform>(alice).unwrap();
            *tf = tf.with_translation(DVec3::new(-24.0, y, 2.0));
        }
        server.ticks_all(1);
    }

    let after_fall = server
        .dim_world()
        .get::<PlayerMedical>(alice)
        .unwrap()
        .0
        .clone();
    assert!(
        after_fall.zone(BodyZone::LeftLeg).fractured
            || after_fall.zone(BodyZone::RightLeg).fractured,
        "fall impact >= 5 blocks must fracture legs"
    );
    assert!(after_fall.total_hp() < 440.0);

    // Black out LeftLeg (0 HP) with active painkiller so sprint is mechanically possible, then sprint 1.0 s!
    {
        let world = server.dim_world();
        let mut med = world.get_mut::<PlayerMedical>(alice).unwrap();
        med.0.zone_mut(BodyZone::LeftLeg).hp = 0.0;
        med.0.meta.painkiller_s = 60.0;
        med.0.meta.painkiller_strength = 0.9;
        med.0.recompute_modifiers();
    }
    let hp_before_sprint = server
        .dim_world()
        .get::<PlayerMedical>(alice)
        .unwrap()
        .0
        .total_hp();
    for step in 1..=20 {
        {
            let world = server.dim_world();
            let mut tf = world.get_mut::<Transform>(alice).unwrap();
            // 0.30 m per 0.05 s tick = 6.0 m/s sprint on clear flat ground!
            *tf = tf.with_translation(DVec3::new(-24.0, -60.0, 2.0 + (step as f64) * 0.30));
        }
        server.ticks_all(1);
    }
    let hp_after_sprint = server
        .dim_world()
        .get::<PlayerMedical>(alice)
        .unwrap()
        .0
        .total_hp();
    assert!(
        hp_after_sprint < hp_before_sprint - 1.0,
        "sprinting on blacked 0 HP leg must drain body HP (before={hp_before_sprint}, after={hp_after_sprint})"
    );
}

#[test]
fn creative_blister_consumes_exact_pills_and_preserves_pharma_effects() {
    let mut server = TestServer::start();
    let (alice, alice_sess) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0.0, -60.0, 2.0));
    server.give_medkit(alice);

    // Switch Alice to Creative mode so invulnerable player path is exercised end-to-end.
    {
        let world = server.dim_world();
        if let Some(mut gm) = world.get_mut::<PlayerGameMode>(alice) {
            gm.0 = GameMode::Creative;
        }
    }
    server.ticks_all(2);

    let (blister_slot, init_pills) = server
        .find_med_slot(alice, ITEM_ID_ANALGIN_BLISTER)
        .expect("analgin blister in inventory");
    assert_eq!(init_pills, 6);

    // Each hold spends exactly one remaining cell.
    server.select_item(alice, blister_slot);
    server.send_sector0(
        alice_sess,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            action: 0,
            request_id: 6,
            pulse: 0,
            target_kind: 0,
            target_id: player_network_id(alice_sess) as u32,
            zone: Some(ProtoBodyZone::Head),
            item_slot: blister_slot,
            item_id: ITEM_ID_ANALGIN_BLISTER.to_owned(),
        }),
    );
    let pkts = server.ticks_all(2);
    let session_id = decode_for_session(&pkts, alice_sess)
        .iter()
        .find_map(|m| match m {
            ServerMessage::MedicalSessionAck(ack) if ack.status == ACK_ACCEPTED => {
                Some(ack.session_id)
            }
            _ => None,
        })
        .expect("blister session accepted");

    let pkts = server.finish_hold(alice_sess, 6, session_id);
    let msgs = decode_for_session(&pkts, alice_sess);
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_COMPLETED)),
        "Creative blister hold must complete"
    );

    // Blister pack in Creative must now have 5 pills left and exact bitmask 0b0001_1111!
    let (_, after_pills) = server
        .find_med_slot(alice, ITEM_ID_ANALGIN_BLISTER)
        .expect("remaining analgin blister");
    assert_eq!(after_pills, 5);
    let after_mask = server
        .dim_world()
        .run_system_once(
            move |q: Query<&Slots, With<Player>>, cd: Query<&CustomData>| {
                let slots = q.get(alice).unwrap();
                let ent = slots.get(usize::from(blister_slot)).unwrap();
                read_blister_mask_from_custom_data(cd.get(ent).unwrap())
            },
        )
        .unwrap();
    assert_eq!(after_mask, Some(0b0001_1111));

    // Analgin painkiller timer must survive Creative mode invulnerability ticks!
    let med_after_pills = server
        .dim_world()
        .get::<PlayerMedical>(alice)
        .unwrap()
        .0
        .clone();
    assert!(med_after_pills.meta.painkiller_s > 60.0);
    assert!((med_after_pills.meta.painkiller_strength - 0.78).abs() < 1e-3);

    // Inject Adrenaline syringe in Creative and verify adrenaline_s survives ticks!
    let adr_slot = 0;
    server.equip_medical(alice, ITEM_ID_ADRENALINE_SYRINGE, adr_slot);
    server.send_sector0(
        alice_sess,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            action: 0,
            request_id: 7,
            pulse: 0,
            target_kind: 0,
            target_id: player_network_id(alice_sess) as u32,
            zone: Some(ProtoBodyZone::LeftArm),
            item_slot: adr_slot,
            item_id: ITEM_ID_ADRENALINE_SYRINGE.to_owned(),
        }),
    );
    let pkts = server.ticks_all(2);
    let adr_session = decode_for_session(&pkts, alice_sess)
        .iter()
        .find_map(|m| match m {
            ServerMessage::MedicalSessionAck(ack) if ack.status == ACK_ACCEPTED => {
                Some(ack.session_id)
            }
            _ => None,
        })
        .expect("adrenaline session accepted");
    server.finish_hold(alice_sess, 7, adr_session);
    let med_after_adr = server
        .dim_world()
        .get::<PlayerMedical>(alice)
        .unwrap()
        .0
        .clone();
    assert!(
        med_after_adr.meta.adrenaline_s > 20.0,
        "Creative mode must preserve active adrenaline_s (got {})",
        med_after_adr.meta.adrenaline_s
    );
}

#[path = "common/medical_hold.rs"]
mod medical_hold;

#[test]
fn short_press_duplicates_old_steps_and_changed_slots_cannot_consume() {
    let mut server = TestServer::start();
    let (a, s) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0., -60., 2.));
    server.give_medkit(a);
    let (slot, initial) = server.find_med_slot(a, ITEM_ID_ANALGIN_BLISTER).unwrap();
    server.select_item(a, slot);
    let start = |request_id| {
        ClientMessage::MedicalHold(sector0_protocol::MedicalHoldMsg {
            request_id,
            action: 0,
            pulse: 0,
            target_kind: 0,
            target_id: player_network_id(s) as u32,
            zone: None,
            item_slot: slot,
            item_id: ITEM_ID_ANALGIN_BLISTER.into(),
        })
    };
    server.send_sector0(s, &start(1));
    server.send_sector0(s, &start(1));
    let initial_packets = server.ticks_all(1);
    let mut acks = decode_for_session(&initial_packets, s)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED => Some(a.session_id),
            _ => None,
        });
    let sid = acks.next().expect("one acceptance");
    assert!(acks.next().is_none());
    server.send_sector0(
        s,
        &ClientMessage::MedicalActionCommit(MedicalActionCommitMsg {
            session_id: sid,
            step_kind: 8,
            step_index: 1,
            param_u8: 2,
            zone: ProtoBodyZone::Head,
            wound_id: 0,
        }),
    );
    server.ticks_all(1);
    server.hold_signal(s, 1, 2, 0);
    let cancelled = server.ticks_all(1);
    assert!(
        decode_for_session(&cancelled, s)
            .iter()
            .any(|m| matches!(m,ServerMessage::MedicalHoldSync(sync) if sync.status==2))
    );
    server.send_sector0(s, &start(1));
    for n in 1..=21 {
        server.hold_signal(s, 1, 1, n);
        server.ticks_all(2);
    }
    assert_eq!(
        server.find_med_slot(a, ITEM_ID_ANALGIN_BLISTER),
        Some((slot, initial))
    );
    server.send_sector0(s, &start(2));
    server.ticks_all(2);
    server.select_item(a, 0);
    let changed = server.ticks_all(2);
    assert!(
        decode_for_session(&changed, s).iter().any(
            |m| matches!(m,ServerMessage::MedicalSessionAck(ack) if ack.status==ACK_CANCELLED)
        )
    );
    assert_eq!(
        server.find_med_slot(a, ITEM_ID_ANALGIN_BLISTER),
        Some((slot, initial))
    );
}

fn start_blister(
    server: &mut TestServer,
    entity: Entity,
    session: PlayerSession,
    request_id: u32,
) -> (u32, u8) {
    let (slot, _) = server
        .find_med_slot(entity, ITEM_ID_ANALGIN_BLISTER)
        .unwrap();
    server.select_item(entity, slot);
    server.send_sector0(
        session,
        &ClientMessage::MedicalHold(MedicalHoldMsg {
            request_id,
            action: 0,
            pulse: 0,
            target_kind: 0,
            target_id: player_network_id(session) as u32,
            zone: None,
            item_slot: slot,
            item_id: ITEM_ID_ANALGIN_BLISTER.into(),
        }),
    );
    let sid = decode_for_session(&server.ticks_all(1), session)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED => Some(a.session_id),
            _ => None,
        })
        .expect("hold accepted");
    (sid, slot)
}

#[test]
fn final_tick_release_wins_over_either_pulse_order_but_not_over_a_confirmed_debit() {
    for cancel_at in [Some(false), Some(true), None] {
        let mut server = TestServer::start();
        let (a, s) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0., -60., 2.));
        let (_, observer) = server.join_player(BOB_UUID, "Bob", DVec3::new(1., -60., 2.));
        server.give_medkit(a);
        let (sid, slot) = start_blister(&mut server, a, s, 1);
        let active = *server
            .dim_world()
            .resource::<sector0_server::medical_plugin::MedicalRuntimeState>()
            .ledger
            .session(sid)
            .unwrap();
        let last = active.duration_ticks();
        for n in 2..last {
            server.hold_signal(s, 1, 1, n);
            server.ticks_all(1);
        }
        assert_eq!(
            server.find_med_slot(a, ITEM_ID_ANALGIN_BLISTER),
            Some((slot, 6))
        );
        if cancel_at == Some(false) {
            server.hold_signal(s, 1, 2, 0);
        }
        server.hold_signal(s, 1, 1, last);
        if cancel_at == Some(true) {
            server.hold_signal(s, 1, 2, 0);
        }
        let mut packets = server.ticks_all(1);
        server.hold_signal(s, 1, 2, 0);
        server.hold_signal(s, 1, 1, last + 1);
        packets.extend(server.ticks_all(4));
        let status = if cancel_at.is_some() { 2 } else { 1 };
        for recipient in [s, observer] {
            let results = decode_for_session(&packets, recipient)
                .into_iter()
                .filter_map(|m| match m {
                    ServerMessage::MedicalHoldSync(h) if h.session_id == sid && h.status != 0 => {
                        Some((h.status, h.elapsed_ticks, h.duration_ticks))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(results, [(status, last, last)], "{cancel_at:?}");
        }
        let expected = if cancel_at.is_some() { 6 } else { 5 };
        assert_eq!(
            server.find_med_slot(a, ITEM_ID_ANALGIN_BLISTER),
            Some((slot, expected))
        );
    }
}

#[test]
fn rejected_inventory_debit_cannot_grant_effect_or_completed_ack() {
    use mcrs_minecraft_engine_item::{Denial, RequestCheck};
    let mut server = TestServer::start();
    let (a, s) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0., -60., 2.));
    server.give_medkit(a);
    let (sid, slot) = start_blister(&mut server, a, s, 1);
    let source = server.dim_world().resource::<EquipmentRequestSource>().0;
    server.dim_world().entity_mut(a).observe(
        move |mut event: bevy_ecs::prelude::On<RequestCheck>| {
            event.deny(Denial { source, code: 7 });
        },
    );
    let mut result = Vec::new();
    for pulse in 1..=20 {
        server.hold_signal(s, 1, 1, pulse);
        result.extend(decode_for_session(&server.ticks_all(2), s));
    }
    assert_eq!(
        server.find_med_slot(a, ITEM_ID_ANALGIN_BLISTER),
        Some((slot, 6))
    );
    assert_eq!(
        server
            .dim_world()
            .get::<PlayerMedical>(a)
            .unwrap()
            .0
            .meta
            .painkiller_s,
        0.
    );
    assert!(result.iter().any(|m|matches!(m,ServerMessage::MedicalSessionAck(ack) if ack.status==ACK_CANCELLED && ack.session_id==sid)));
    assert!(
        !result.iter().any(
            |m| matches!(m,ServerMessage::MedicalSessionAck(ack) if ack.status==ACK_COMPLETED)
        )
    );
}

#[test]
fn replacing_identical_stack_invalidates_hold_and_midway_observer_gets_current_phase() {
    let mut server = TestServer::start();
    let (a, s) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0., -60., 2.));
    server.give_medkit(a);
    let (sid, slot) = start_blister(&mut server, a, s, 1);
    let old = server
        .dim_world()
        .get::<Slots>(a)
        .unwrap()
        .get(usize::from(slot))
        .unwrap();
    server.equip_medical(a, ITEM_ID_ANALGIN_BLISTER, slot);
    let new = server
        .dim_world()
        .get::<Slots>(a)
        .unwrap()
        .get(usize::from(slot))
        .unwrap();
    assert_ne!(old, new);
    assert!(
        server
            .dim_world()
            .resource::<sector0_server::medical_plugin::MedicalRuntimeState>()
            .ledger
            .session(sid)
            .is_none()
    );
    let (current, _) = start_blister(&mut server, a, s, 2);
    let (_, observer) = server.join_player(BOB_UUID, "Bob", DVec3::new(0., -60., 3.));
    let snapshots = decode_for_session(&server.ticks_all(2), observer);
    assert!(snapshots.iter().any(|m|matches!(m, ServerMessage::MedicalHoldSync(h) if h.session_id==current && h.zone==ProtoBodyZone::Head && h.elapsed_ticks>2 && h.elapsed_ticks<h.duration_ticks)));
    server.hold_signal(s, 1, 2, 0);
    let result = server.finish_hold(s, 2, current);
    let observer_msgs = decode_for_session(&result, observer);
    assert!(observer_msgs.iter().any(
        |m| matches!(m,ServerMessage::MedicalHoldSync(h) if h.session_id==current && h.status==1)
    ));
    assert!(
        !observer_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(_)))
    );
    server.hold_signal(s, 2, 1, 80);
    server.hold_signal(s, 2, 2, 0);
    server.ticks_all(2);
    assert_eq!(
        server.find_med_slot(a, ITEM_ID_ANALGIN_BLISTER),
        Some((slot, 5))
    );
}

#[test]
fn concurrent_holds_on_different_zones_preserve_both_effects_and_debit_each_medic_once() {
    let mut server = TestServer::start();
    let (a, sa) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0., -60., 2.));
    let (b, sb) = server.join_player(BOB_UUID, "Bob", DVec3::new(1., -60., 2.));
    let (c, sc) = server.join_player(CHARLIE_UUID, "Charlie", DVec3::new(1., -60., 3.));
    for medic in [a, c] {
        server.give_medkit(medic);
    }
    {
        let mut target = server.dim_world().get_mut::<PlayerMedical>(b).unwrap();
        for zone in [BodyZone::LeftLeg, BodyZone::RightLeg] {
            let wound_id = target.0.alloc_wound_id();
            target
                .0
                .zone_mut(zone)
                .add_wound(sector0_medical::WoundInstance {
                    kind: WoundKind::LightBleed,
                    wound_id,
                    severity_01: 0.35,
                    surface_side: 0,
                    surface_u: 0.5,
                    surface_v: 0.5,
                });
        }
    }
    for (medic, session, zone) in [
        (a, sa, ProtoBodyZone::LeftLeg),
        (c, sc, ProtoBodyZone::RightLeg),
    ] {
        let (slot, _) = server
            .find_med_slot(medic, ITEM_ID_ASEPTIC_BANDAGE)
            .unwrap();
        server.select_item(medic, slot);
        server.send_sector0(
            session,
            &ClientMessage::MedicalHold(MedicalHoldMsg {
                request_id: 1,
                action: 0,
                pulse: 0,
                target_kind: 1,
                target_id: player_network_id(sb) as u32,
                zone: Some(zone),
                item_slot: slot,
                item_id: ITEM_ID_ASEPTIC_BANDAGE.into(),
            }),
        );
    }
    let mut packets = server.ticks_all(1);
    for pulse in 1..=44 {
        for session in [sa, sc] {
            server.hold_signal(session, 1, 1, pulse);
        }
        packets.extend(server.ticks_all(2));
    }
    for (medic, session) in [(a, sa), (c, sc)] {
        assert_eq!(
            decode_for_session(&packets, session)
                .iter()
                .filter(
                    |m| matches!(m,ServerMessage::MedicalSessionAck(a) if a.status==ACK_COMPLETED)
                )
                .count(),
            1
        );
        assert_eq!(
            server
                .find_med_slot(medic, ITEM_ID_ASEPTIC_BANDAGE)
                .unwrap()
                .1,
            1
        );
    }
    let target = server.dim_world().get::<PlayerMedical>(b).unwrap();
    for zone in [BodyZone::LeftLeg, BodyZone::RightLeg] {
        assert!(!target.0.zone(zone).has_wound(WoundKind::LightBleed));
        assert_ne!(
            target.0.zone(zone).dressings_mask & sector0_medical::DRESS_BANDAGE,
            0
        );
    }
}

#[test]
fn incompatible_medical_counters_are_rejected_before_inventory_mutation() {
    use mcrs_minecraft_item_component::Count;
    use sector0_server::medical_items::{SECTOR0_MED_CHARGES_KEY, SECTOR0_MED_MAX_CHARGES_KEY};
    use sector0_server::medical_plugin::ACK_REJECTED_INVALID_ITEM;
    let mut server = TestServer::start();
    let (a, s) = server.join_player(ALICE_UUID, "Alice", DVec3::new(0., -60., 2.));
    server.give_medkit(a);
    let (slot, _) = server.find_med_slot(a, ITEM_ID_ASEPTIC_BANDAGE).unwrap();
    server.select_item(a, slot);
    let stack = server
        .dim_world()
        .get::<Slots>(a)
        .unwrap()
        .get(usize::from(slot))
        .unwrap();
    let mut data = server.dim_world().get::<CustomData>(stack).unwrap().clone();
    let zone = BodyZone::RightArm;
    server
        .dim_world()
        .get_mut::<PlayerMedical>(a)
        .unwrap()
        .0
        .zone_mut(zone)
        .add_wound(sector0_medical::WoundInstance {
            kind: WoundKind::LightBleed,
            wound_id: 1,
            severity_01: 0.35,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
    for (index, (charges, max, count)) in [(4, 4, 1), (3, 2, 1), (-1, 2, 1), (1, 0, 1), (2, 2, 4)]
        .into_iter()
        .enumerate()
    {
        data.0.put_int(SECTOR0_MED_CHARGES_KEY, charges);
        data.0.put_int(SECTOR0_MED_MAX_CHARGES_KEY, max);
        server
            .dim_world()
            .entity_mut(stack)
            .insert((data.clone(), Count::new(count).unwrap()));
        let request_id = (index + 1) as u32;
        server.send_sector0(
            s,
            &ClientMessage::MedicalHold(MedicalHoldMsg {
                request_id,
                action: 0,
                pulse: 0,
                target_kind: 0,
                target_id: player_network_id(s) as u32,
                zone: Some(ProtoBodyZone::RightArm),
                item_slot: slot,
                item_id: ITEM_ID_ASEPTIC_BANDAGE.into(),
            }),
        );
        let msgs = decode_for_session(&server.ticks_all(1), s);
        for pulse in 1..=34 {
            server.hold_signal(s, request_id, 1, pulse);
            server.ticks_all(2);
        }
        let world = server.dim_world();
        assert_eq!(
            world.get::<Slots>(a).unwrap().get(usize::from(slot)),
            Some(stack),
            "{charges}/{max} x {count}"
        );
        assert_eq!(world.get::<Count>(stack).unwrap().get(), count);
        let after = world.get::<CustomData>(stack).unwrap();
        assert_eq!(after.0.get_int(SECTOR0_MED_CHARGES_KEY), Some(charges));
        assert_eq!(after.0.get_int(SECTOR0_MED_MAX_CHARGES_KEY), Some(max));
        assert!(
            world
                .get::<PlayerMedical>(a)
                .unwrap()
                .0
                .zone(zone)
                .has_wound(WoundKind::LightBleed)
        );
        assert!(msgs.iter().any(|m|matches!(m,ServerMessage::MedicalSessionAck(a) if a.status==ACK_REJECTED_INVALID_ITEM)));
    }
}
