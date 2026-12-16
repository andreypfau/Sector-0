#![recursion_limit = "256"]

use std::path::PathBuf;

use bevy_app::{App, SubApp, TaskPoolOptions, TaskPoolPlugin};
use bevy_asset::AssetPlugin;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::Messages;
use bevy_ecs::prelude::{DetectChanges, With};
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
use mcrs_minecraft_engine_player::{PersistedSnapshotExt, PlayerPersistencePlugin};
use mcrs_minecraft_engine_registries::{
    install_item_table, install_registries, test_corpus, test_item_table,
};
use mcrs_minecraft_engine_server::Placement;
use mcrs_minecraft_engine_shared::{
    DefaultGameMode, DefaultOpLevel, GameProfile, InboundPlayerDespawn, InboundPlayerPacket,
    InboundPlayerSpawn, OpList, OpListEntry, OutboundPlayerAttached, OutboundPlayerPacket,
    PacketPayload, PersistedSnapshot, PlayerOpLevel,
};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
use mcrs_minecraft_engine_world::session::{
    Owner, Place, PlayerSession, PlayerSessionCounter, SessionPlacement,
};
use mcrs_minecraft_engine_world::world::dimension::{Dimension as WorldDim, DimensionTypeConfig};
use mcrs_minecraft_engine_world::world::dimension_builders::{DimensionBuild, DimensionBuilders};
use mcrs_minecraft_engine_world::world::lifecycle::column_loading::ColumnLoading;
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
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_network::metrics::PacketDispatcher;
use mcrs_minecraft_network::{ConnectionState, Instant};
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::uuid::Uuid;
use mcrs_minecraft_protocol::{Bounded, Decode, Encode, Packet, VarInt};
use mcrs_minecraft_protocol_game::serverbound::ServerboundPlayerLoaded;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_registries::Resolver;
use mcrs_minecraft_resource::{ResourceKeyBuf, rl};
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_vanilla_inventory::{VanillaInventoryPlugin, VanillaInventoryRequests};
use mcrs_voxel::{BlockPos, BlockStateId, LocalPos, SectionPos};
use sector0_protocol::messages::{
    ClientMessage, FPV_INPUT_FLAG_DETONATE_MANUAL, FPV_INPUT_FLAG_MOTORS_ARMED, FpvControlInputMsg,
    ImpactKind, ServerMessage, UAV_FLAG_OPERATOR_LIVE, UavCameraSwitchMsg, UavCommandMsg,
    UavEquipmentActionMsg, UavFlightPhase, UavLaunchOrderMsg, UavLauncherInteractMsg,
    UavPayloadDropMsg, UavStateEntry, UavWaypointEntry,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_server::Sector0ServerPlugin;
use sector0_server::equipment_items::{
    EquipmentRequestSource, ITEM_ID_FIBER_SPOOL_MODULE, ITEM_ID_FPV_CONTROLLER,
    ITEM_ID_FPV_GOGGLES, ITEM_ID_FPV_QUAD_10, ITEM_ID_HEDP_DROP_MUN, ITEM_ID_LANCET_3,
    ITEM_ID_LANCET_3_CATAPULT, ITEM_ID_M67_FRAG_GRENADE, ITEM_ID_MAVIC_3T, ITEM_ID_MAVIC_RC,
    ITEM_ID_PG7VL_WARHEAD, ITEM_ID_RQ20_PUMA, ITEM_ID_SHAHED_136, ITEM_ID_SHAHED_LAUNCHER_RAIL,
    ITEM_ID_TACTICAL_RADIO, ITEM_ID_UAV_BATTERY, ITEM_ID_UAV_TABLET, ITEM_ID_VOG_17_DROP,
    give_equipment_item_with_count, place_equipment_in_slot, player_count_item_anywhere,
};
use sector0_server::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY, TacticalIntelState};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::uav_plugin::{UavChunkTicketTracker, UavFlightDynamics, UavRegistry};
use sector0_server::vehicle_plugin::{
    NextIds, SmokeCloudEntry, SmokeClouds, StrategicCameraView, Vehicle, VehicleCatalog,
    VehicleIndex, spawn_vehicle_with_team,
};

const OP_UUID: Uuid = Uuid::from_u128(0x000F_8001_0001);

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
            uuid: OP_UUID,
            name: "Operator".into(),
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
        server.load_flat_columns(-3..=3, -4..=3);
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

    fn join_player_facing(
        &mut self,
        uuid: Uuid,
        name: &str,
        pos: DVec3,
        yaw_deg: f32,
        pitch_deg: f32,
    ) -> (Entity, PlayerSession) {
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
        let snapshot = PersistedSnapshot::joining_player(
            uuid,
            name.into(),
            pos,
            Vec2::new(yaw_deg, pitch_deg),
            None,
        );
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
        (anchor, session)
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

    fn give_item(&mut self, player: Entity, item_id: &str, count: u8, slot: Option<u8>) -> bool {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        let ok = world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      players: bevy_ecs::prelude::Query<(&Slots, Option<&PlayerGameMode>)>,
                      custom_data: bevy_ecs::prelude::Query<&CustomData>,
                      counts: bevy_ecs::prelude::Query<&Count>,
                      table: Option<bevy_ecs::prelude::Res<ItemTable>>,
                      vanilla_req: Option<bevy_ecs::prelude::Res<VanillaInventoryRequests>>,
                      eq_src: Option<bevy_ecs::prelude::Res<EquipmentRequestSource>>| {
                    let Ok((slots, gm)) = players.get(player) else {
                        return false;
                    };
                    give_equipment_item_with_count(
                        player,
                        &item_id,
                        count,
                        slot,
                        true,
                        slots,
                        gm,
                        &custom_data,
                        Some(&counts),
                        table.as_deref(),
                        vanilla_req.is_some(),
                        eq_src.map(|s| s.0),
                        &mut commands,
                    )
                },
            )
            .expect("give_equipment_item_with_count runs");
        self.ticks_all(1);
        ok
    }

    fn count_item(&mut self, player: Entity, item_id: &str) -> u32 {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(
                move |players: bevy_ecs::prelude::Query<&Slots>,
                      custom_data: bevy_ecs::prelude::Query<&CustomData>,
                      counts: bevy_ecs::prelude::Query<&Count>| {
                    let Ok(slots) = players.get(player) else {
                        return 0;
                    };
                    player_count_item_anywhere(slots, &custom_data, &counts, &item_id)
                },
            )
            .expect("player_count_item_anywhere runs")
    }

    fn fill_all_main_slots_except(&mut self, player: Entity, leave_free: usize) {
        let world = self.dim_world();
        world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      players: bevy_ecs::prelude::Query<(&Slots, Option<&PlayerGameMode>)>,
                      table: Option<bevy_ecs::prelude::Res<ItemTable>>,
                      vanilla_req: Option<bevy_ecs::prelude::Res<VanillaInventoryRequests>>,
                      eq_src: Option<bevy_ecs::prelude::Res<EquipmentRequestSource>>| {
                    let Ok((slots, gm)) = players.get(player) else {
                        return;
                    };
                    let mut free_left = leave_free;
                    for idx in 0..36_u16 {
                        if slots.get(usize::from(idx)).is_none() {
                            if free_left > 0 {
                                free_left -= 1;
                                continue;
                            }
                            let ok = place_equipment_in_slot(
                                player,
                                ITEM_ID_TACTICAL_RADIO,
                                idx,
                                gm,
                                table.as_deref(),
                                vanilla_req.is_some(),
                                eq_src.as_deref().map(|s| s.0),
                                &mut commands,
                            );
                            assert!(ok, "place_equipment_in_slot failed for slot {idx}");
                        }
                    }
                },
            )
            .expect("fill_all_main_slots_except runs");
        self.ticks_all(1);
    }

    fn is_dim_column_loaded(&mut self, col: ColumnPos) -> bool {
        let world = self.dim_world();
        world
            .query_filtered::<&ColumnLoading, With<WorldDim>>()
            .single(world)
            .map(|cl| cl.is_column_loaded(col))
            .unwrap_or(false)
    }

    fn set_block(&mut self, x: i32, y: i32, z: i32, name: &str) {
        let world = self.dim_world();
        let state = world
            .resource::<Blocks>()
            .default_state(name)
            .expect("block name exists");
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        world.write_message(BlockSetRequest {
            dimension: dim,
            pos: BlockPos::new(x, y, z),
            new_state: state,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
    }

    fn spawn_vehicle(&mut self, spec_id: &str, pos: GlamDVec3, yaw_rad: f32, team_id: u8) -> u32 {
        let spec_id = spec_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      catalog: bevy_ecs::prelude::Res<VehicleCatalog>,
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
                        yaw_rad,
                        team_id,
                    )
                    .expect("vehicle spawned")
                },
            )
            .expect("spawn vehicle system runs")
    }
}

fn decode_all_packets(packets: &[OutboundPlayerPacket]) -> Vec<ServerMessage> {
    let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload").unwrap();
    let mut out = Vec::new();
    for pkt in packets {
        if let PacketPayload::OwnEntityState(bytes) = &pkt.data {
            let mut slice = bytes.as_ref();
            if let Ok(id) = VarInt::decode(&mut slice)
                && id.0 == custom_payload_id
                && let Ok(common::clientbound::Payload::Raw(raw)) =
                    common::clientbound::Payload::decode(&mut slice)
                && raw.channel == rl!("sector0:v1")
            {
                out.push(decode_server(raw.data.0.0).expect("valid server message"));
            }
        }
    }
    out
}

fn latest_uav_state(msgs: &[ServerMessage], uav_id: u32) -> Option<UavStateEntry> {
    msgs.iter()
        .filter_map(|m| match m {
            ServerMessage::UavStateBatch(b) => b.entries.iter().find(|e| e.uav_id == uav_id),
            _ => None,
        })
        .next_back()
        .cloned()
}

#[test]
fn empty_launcher_placement_inventory_reload_and_pack_up_returns_loaded_drone() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);

    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL, 1, Some(1)));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3_CATAPULT, 1, Some(2)));

    // 1) Aliasing "shahed_136" as a launcher ID for PlaceLauncher must be rejected.
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, 1, Some(3)));
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_SHAHED_136.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let alias_pkts = s.ticks_all(2);
    assert!(
        decode_all_packets(&alias_pkts)
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavLauncherState(_))),
        "standalone shahed_136 item must NOT place a launcher"
    );
    assert_eq!(s.count_item(op_ent, ITEM_ID_SHAHED_136), 1);

    // 2) Place Shahed rail -> spawns EMPTY (state == 3 = LAUNCHER_STATE_EMPTY, reserve_drones == 0).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_SHAHED_LAUNCHER_RAIL.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let rail_state = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == ITEM_ID_SHAHED_LAUNCHER_RAIL => {
                Some(ls)
            }
            _ => None,
        })
        .expect("PlaceLauncher emits UavLauncherState");
    assert_eq!(
        rail_state.state, 3,
        "player-placed rail must spawn EMPTY (state=3)"
    );
    assert_eq!(rail_state.reserve_drones, 0);

    // Cannot launch from empty rail.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: rail_state.launcher_id,
            uav_spec_id: ITEM_ID_SHAHED_136.into(),
            terminal_mode: 1,
            default_cruise_alt_m: 120.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -400.0],
        }),
    );
    assert!(
        decode_all_packets(&s.ticks_all(2))
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavSpawn(_))),
        "empty launcher must refuse launch"
    );

    // 3) Place Lancet catapult -> wait 3s deploy -> transitions to EMPTY (state=3), reload denied without lancet_3.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.7, -0.5, -0.5],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let cat_msgs = decode_all_packets(&s.ticks_all(62));
    let cat_final = cat_msgs
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == ITEM_ID_LANCET_3_CATAPULT => {
                Some(ls)
            }
            _ => None,
        })
        .next_back()
        .expect("catapult finishes deploy");
    assert_eq!(cat_final.state, 3, "deployed catapult must be EMPTY");
    assert_eq!(cat_final.reserve_drones, 0);

    // Reload denied without lancet_3 in inventory.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_final.launcher_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    {
        let world = s.dim_world();
        let cat = world
            .resource::<UavRegistry>()
            .find_launcher(cat_final.launcher_id)
            .unwrap();
        assert!(!cat.loaded_drone && cat.reload_remaining_s <= 0.0);
    }

    // 4) Reload Shahed rail with carried shahed_136 -> consumes 1 shahed_136, arms after 6.0 s!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_state.launcher_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    assert_eq!(s.count_item(op_ent, ITEM_ID_SHAHED_136), 0);
    // Still reloading at 2.0 s, armed by 6.1 s (122 ticks total).
    s.ticks_all(40);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(rail_state.launcher_id)
            .unwrap()
            .state_code(),
        2
    );
    s.ticks_all(85);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(rail_state.launcher_id)
            .unwrap()
            .state_code(),
        0
    );

    // 5) Pack up empty catapult -> succeeds and returns lancet_3_catapult without lancet_3!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_final.launcher_id,
            action: 3,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(cat_final.launcher_id)
            .is_none()
    );
    assert_eq!(s.count_item(op_ent, ITEM_ID_LANCET_3_CATAPULT), 1);
    assert_eq!(s.count_item(op_ent, ITEM_ID_LANCET_3), 0);

    // 6) Pack up armed rail with only 1 free slot fails atomically; with >= 2 free slots returns BOTH rail + shahed_136!
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3, 1, None));
    s.fill_all_main_slots_except(op_ent, 1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_state.launcher_id,
            action: 3,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(rail_state.launcher_id)
            .is_some(),
        "armed PackUp with only 1 free slot must fail atomically without losing drone"
    );

    // Clear 2 slots by placing catapult again -> wait 62 ticks -> pack up armed rail -> returns rail + shahed_136!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.7, -0.5, -0.5],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let cat2_id = decode_all_packets(&s.ticks_all(62))
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == ITEM_ID_LANCET_3_CATAPULT => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .next_back()
        .unwrap();
    // Free 1 more slot by reloading lancet_3 into cat2.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat2_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(85);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(cat2_id)
            .unwrap()
            .state_code(),
        0,
        "Lancet catapult must finish 4.0 s reload when loaded with lancet_3"
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_state.launcher_id,
            action: 3,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(rail_state.launcher_id)
            .is_none()
    );
    assert_eq!(s.count_item(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL), 1);
    assert_eq!(s.count_item(op_ent, ITEM_ID_SHAHED_136), 1);
}

#[test]
fn place_quad_ground_connect_arm_takeoff_disconnect_hover_and_reconnect() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);

    assert!(s.give_item(op_ent, ITEM_ID_FPV_QUAD_10, 2, None));
    assert!(s.give_item(op_ent, ITEM_ID_UAV_BATTERY, 1, None));
    assert!(s.give_item(op_ent, ITEM_ID_PG7VL_WARHEAD, 1, None));
    assert!(s.give_item(op_ent, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item(op_ent, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item(op_ent, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item(op_ent, ITEM_ID_MAVIC_RC, 1, None));

    // 1) Place FPV on ground WITHOUT battery -> spawns in GroundedIdle, 0 battery, recovery gives NO free battery.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 6, // PlaceQuadGround
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.5, -0.866],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let nobat_spawn = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u),
            _ => None,
        })
        .expect("PlaceQuadGround spawns unbatteried FPV on ground");
    assert_eq!(nobat_spawn.flags & UAV_FLAG_OPERATOR_LIVE, 0);
    {
        let world = s.dim_world();
        let u = world
            .resource::<UavRegistry>()
            .find_uav(nobat_spawn.uav_id)
            .unwrap();
        assert_eq!(u.phase(), UavFlightPhase::GroundedIdle);
        assert_eq!(u.operator_live, None);
        assert_eq!(u.remaining_fuel_s(), 0.0);
    }
    // Recover unbatteried quad -> battery count stays 1 (no free battery).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 4,
            target_uav_id: nobat_spawn.uav_id,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.5, -0.866],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    assert_eq!(s.count_item(op_ent, ITEM_ID_FPV_QUAD_10), 2);
    assert_eq!(s.count_item(op_ent, ITEM_ID_UAV_BATTERY), 1);

    // 2) Place FPV on ground WITH battery + PG-7VL warhead -> spawns GroundedIdle, operator_live == None.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 6, // PlaceQuadGround
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.5, -0.866],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    let place_pkts = s.ticks_all(4);
    let place_msgs = decode_all_packets(&place_pkts);
    let fpv_spawn = place_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.clone()),
            _ => None,
        })
        .expect("PlaceQuadGround emits UavSpawn");
    assert_eq!(fpv_spawn.flags & UAV_FLAG_OPERATOR_LIVE, 0);
    assert_eq!(s.count_item(op_ent, ITEM_ID_FPV_QUAD_10), 1);
    assert_eq!(s.count_item(op_ent, ITEM_ID_UAV_BATTERY), 0);
    assert_eq!(s.count_item(op_ent, ITEM_ID_PG7VL_WARHEAD), 0);
    let fpv_id = fpv_spawn.uav_id;
    let initial_batt = {
        let world = s.dim_world();
        let u = world.resource::<UavRegistry>().find_uav(fpv_id).unwrap();
        assert_eq!(u.phase(), UavFlightPhase::GroundedIdle);
        assert_eq!(u.operator_live, None);
        assert!((u.pos().y - (ground_y + 0.08)).abs() < 0.05);
        u.remaining_fuel_s()
    };

    // Wait 10 ticks parked -> stays GroundedIdle with 0 battery drain and 0 rpm.
    let parked_msgs = decode_all_packets(&s.ticks_all(10));
    let parked_st = latest_uav_state(&parked_msgs, fpv_id).unwrap();
    assert_eq!(parked_st.flight_phase, UavFlightPhase::GroundedIdle);
    assert_eq!(parked_st.prop_rpm, 0.0);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(fpv_id)
            .unwrap()
            .remaining_fuel_s(),
        initial_batt
    );

    // 3) Connect via EnterFeed -> still GroundedIdle until motors armed + throttle!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0, // EnterFeed
            uav_id: fpv_id,
        }),
    );
    s.ticks_all(2);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(fpv_id)
            .unwrap()
            .operator_live,
        Some(op_ent)
    );

    // Arm & climb for 20 ticks (1.0 s) to gain altitude.
    for seq in 1..=20_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fpv_id,
                seq,
                flight_mode: 0,
                throttle: 0.75,
                pitch: 0.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: FPV_INPUT_FLAG_MOTORS_ARMED,
            }),
        );
        s.ticks_all(1);
    }
    let airborne_y = {
        let world = s.dim_world();
        let u = world.resource::<UavRegistry>().find_uav(fpv_id).unwrap();
        assert_eq!(u.phase(), UavFlightPhase::ManualFpvFlight);
        assert!(
            u.pos().y > ground_y + 3.0,
            "armed throttle must lift off ground, got y={}",
            u.pos().y
        );
        u.pos().y
    };

    // 4) Intentional ExitFeed -> airborne FPV stays hovering (`detached_hover == true`) for 3.0 s!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 1, // ExitFeed
            uav_id: 0,
        }),
    );
    s.ticks_all(2);
    {
        let world = s.dim_world();
        let u = world.resource::<UavRegistry>().find_uav(fpv_id).unwrap();
        assert_eq!(u.operator_live, None);
        let UavFlightDynamics::Quad(q) = &u.dynamics else {
            panic!("expected quad");
        };
        assert!(
            q.detached_hover,
            "intentional ExitFeed must engage detached_hover on airborne FPV"
        );
    }

    // Allow initial upward climb velocity from throttle=0.75 to damp out into hover,
    // then verify detached FPV holds altitude within 0.1 m over 3.0 full seconds.
    s.ticks_all(20);
    let hover_settled_y = s
        .dim_world()
        .resource::<UavRegistry>()
        .find_uav(fpv_id)
        .unwrap()
        .pos()
        .y;
    s.ticks_all(60); // 3.0 s
    {
        let world = s.dim_world();
        let u = world
            .resource::<UavRegistry>()
            .find_uav(fpv_id)
            .expect("airborne FPV must survive 3 s after intentional disconnect");
        assert!(
            u.pos().y > airborne_y && (u.pos().y - hover_settled_y).abs() <= 0.1,
            "detached FPV hover must hold settled altitude within 0.1 m over 3 s (climb={airborne_y:.2}, settled={hover_settled_y:.2}, after={:.2})",
            u.pos().y
        );
        assert!(
            u.vel().length() < 0.05,
            "detached FPV hover must damp velocity near 0, got {:.3}",
            u.vel().length()
        );
    }

    // 5) Reconnect via EnterFeed -> clears detached_hover and resumes full manual control!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: fpv_id,
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let u = world.resource::<UavRegistry>().find_uav(fpv_id).unwrap();
        assert_eq!(u.operator_live, Some(op_ent));
        let UavFlightDynamics::Quad(q) = &u.dynamics else {
            panic!("expected quad");
        };
        assert!(
            !q.detached_hover,
            "reconnecting via EnterFeed must clear detached_hover"
        );
    }
    let y_before_resume = s
        .dim_world()
        .resource::<UavRegistry>()
        .find_uav(fpv_id)
        .unwrap()
        .pos()
        .y;
    for seq in 21..=30_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fpv_id,
                seq,
                flight_mode: 0,
                throttle: 0.85,
                pitch: 0.4,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: FPV_INPUT_FLAG_MOTORS_ARMED,
            }),
        );
        s.ticks_all(1);
    }
    let u_resumed = s
        .dim_world()
        .resource::<UavRegistry>()
        .find_uav(fpv_id)
        .unwrap()
        .clone();
    assert_eq!(u_resumed.phase(), UavFlightPhase::ManualFpvFlight);
    assert!(u_resumed.pos().y > y_before_resume + 0.5);

    // 6) Dimension ColumnLoading ticket integration check: spawn far UAV at x=400 (col 25,0) -> ColumnLoading marks col (25,0) loaded, and unloads after abort!
    assert!(!s.is_dim_column_loaded(ColumnPos::new(25, 0)));
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(fpv_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.pos = GlamDVec3::new(400.0, ground_y + 20.0, 0.0);
            q.prev_pos = q.pos;
        }
    }
    s.ticks_all(2);
    assert!(
        s.is_dim_column_loaded(ColumnPos::new(25, 0)),
        "active UAV at x=400 must add ColumnLoading ticket on Dimension for ColumnPos(25, 0)"
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(sector0_protocol::messages::UavCommandMsg {
            uav_id: fpv_id,
            action: 2, // AbortSelfDestruct
            new_target_pos: None,
        }),
    );
    s.ticks_all(2);
    assert!(
        !s.is_dim_column_loaded(ColumnPos::new(25, 0)),
        "despawned UAV must release ColumnLoading ticket on Dimension for ColumnPos(25, 0)"
    );
}

#[test]
fn uav_chunk_ticket_tracker_adds_migrates_shares_and_releases_tickets() {
    let mut tracker = UavChunkTicketTracker::default();
    let mut loading = ColumnLoading::bounded(-4..=19);

    let col0 = ColumnPos::new(0, 0);
    let col3 = ColumnPos::new(3, 0);
    let col4 = ColumnPos::new(4, 0);
    let col5 = ColumnPos::new(5, 0);
    let col_far = ColumnPos::new(20, 0);

    // 1) Spawn UAV 1 in (0, 0).
    tracker.sync_uavs(
        [(1, GlamDVec3::new(5.0, 64.0, 5.0))].into_iter(),
        &mut loading,
    );
    assert!(loading.is_column_loaded(col0));
    assert_eq!(tracker.column_refcount(col0), 1);
    assert_eq!(tracker.uav_column(1), Some(col0));

    // 2) Spawn UAV 2 in same column (0, 0) -> shared refcount 2.
    tracker.sync_uavs(
        [
            (1, GlamDVec3::new(5.0, 64.0, 5.0)),
            (2, GlamDVec3::new(15.9, 64.0, 15.9)),
        ]
        .into_iter(),
        &mut loading,
    );
    assert_eq!(tracker.column_refcount(col0), 2);
    assert!(loading.is_column_loaded(col0));

    // 3) Move UAV 1 to (3, 0) (disjoint 3x3 ring) while UAV 2 stays in (0, 0) -> both refcount 1, both loaded!
    tracker.sync_uavs(
        [
            (1, GlamDVec3::new(48.5, 64.0, 5.0)),
            (2, GlamDVec3::new(15.9, 64.0, 15.9)),
        ]
        .into_iter(),
        &mut loading,
    );
    assert_eq!(tracker.column_refcount(col0), 1);
    assert_eq!(tracker.column_refcount(col3), 1);
    assert!(loading.is_column_loaded(col0));
    assert!(loading.is_column_loaded(col3));

    // 4) Move UAV 1 alone from (3, 0) -> (5, 0):
    //    verify overlapping column (4, 0) between their 3x3 rings never enters `cooling`!
    tracker.sync_uavs(
        [(1, GlamDVec3::new(48.5, 64.0, 5.0))].into_iter(),
        &mut loading,
    );
    assert!(!loading.is_column_loaded(col_far));
    loading.cool_and_release(|_| true);
    tracker.sync_uavs(
        [(1, GlamDVec3::new(80.5, 64.0, 5.0))].into_iter(),
        &mut loading,
    );
    assert!(
        !loading.cooling().contains(&col4),
        "add-before-remove migration across (3,0)->(5,0) must not put shared column (4,0) into cooling"
    );

    // 5) Move UAV 1 to far column (20, 0) -> old (5, 0) unloads, (20, 0) loads.
    tracker.sync_uavs(
        [(1, GlamDVec3::new(320.0, 64.0, 0.0))].into_iter(),
        &mut loading,
    );
    assert_eq!(tracker.column_refcount(col5), 0);
    assert_eq!(tracker.column_refcount(col_far), 1);
    assert!(loading.is_column_loaded(col_far));
    assert!(!loading.is_column_loaded(col5));

    // 6) Despawn all UAVs + repeated empty sync -> zero leak and zero underflow.
    tracker.sync_uavs(std::iter::empty(), &mut loading);
    tracker.sync_uavs(std::iter::empty(), &mut loading);
    assert_eq!(tracker.tracked_uav_count(), 0);
    assert_eq!(tracker.column_refcount(col_far), 0);
    assert!(!loading.is_column_loaded(col_far));
}

#[test]
fn uav_chunk_ticket_tracker_uses_hysteresis_and_3x3_ring() {
    let mut tracker = UavChunkTicketTracker::default();
    let mut loading = ColumnLoading::bounded(-4..=19);

    // 1) Spawn UAV 1 in (0, 0) -> loads full 3x3 ring (-1..=1, -1..=1).
    tracker.sync_uavs(
        [(1, GlamDVec3::new(5.0, 64.0, 5.0))].into_iter(),
        &mut loading,
    );
    assert_eq!(tracker.uav_column(1), Some(ColumnPos::new(0, 0)));
    for dz in -1..=1 {
        for dx in -1..=1 {
            let col = ColumnPos::new(dx, dz);
            assert!(
                loading.is_column_loaded(col),
                "3x3 ring column ({dx}, {dz}) must be loaded"
            );
            assert_eq!(tracker.column_refcount(col), 1);
        }
    }
    assert_eq!(tracker.column_refcount(ColumnPos::new(2, 0)), 0);
    assert!(!loading.is_column_loaded(ColumnPos::new(4, 0)));

    // 2) Move within 1 chunk of anchor (to (1, 1)) -> 1-chunk hysteresis means 0 ticket churn!
    tracker.sync_uavs(
        [(1, GlamDVec3::new(20.0, 64.0, 20.0))].into_iter(),
        &mut loading,
    );
    assert_eq!(
        tracker.uav_column(1),
        Some(ColumnPos::new(0, 0)),
        "moving 1 chunk diagonally must remain anchored at (0, 0)"
    );
    assert!(
        loading.cooling().is_empty(),
        "1-chunk hysteresis move must perform zero ticket removals/churn"
    );
    assert_eq!(tracker.column_refcount(ColumnPos::new(2, 1)), 0);
    assert!(!loading.is_column_loaded(ColumnPos::new(4, 1)));
    assert_eq!(tracker.column_refcount(ColumnPos::new(-1, -1)), 1);

    // 3) Move 2 chunks from anchor (to (2, 0)) -> re-anchors to (2, 0), adds new 3x3 BEFORE removing old!
    tracker.sync_uavs(
        [(1, GlamDVec3::new(36.0, 64.0, 5.0))].into_iter(),
        &mut loading,
    );
    assert_eq!(tracker.uav_column(1), Some(ColumnPos::new(2, 0)));
    for dz in -1..=1 {
        for dx in 1..=3 {
            let col = ColumnPos::new(dx, dz);
            assert!(
                loading.is_column_loaded(col),
                "re-anchored 3x3 column ({dx}, {dz}) must be loaded"
            );
            assert_eq!(tracker.column_refcount(col), 1);
        }
        // Overlapping border column x=1 must never have dipped into cooling.
        assert!(
            !loading.cooling().contains(&ColumnPos::new(1, dz)),
            "add-before-remove re-anchor must not cool overlapping column (1, {dz})"
        );
        // Expired ticket columns x=-1, 0 must have zero refcount, and outer halo x=-2, -3 must unload.
        assert_eq!(tracker.column_refcount(ColumnPos::new(-1, dz)), 0);
        assert_eq!(tracker.column_refcount(ColumnPos::new(0, dz)), 0);
        assert!(!loading.is_column_loaded(ColumnPos::new(-2, dz)));
        assert!(!loading.is_column_loaded(ColumnPos::new(-3, dz)));
    }

    // 4) Second UAV shares the same 3x3 anchor; despawning both leaks zero tickets and never underflows.
    tracker.sync_uavs(
        [
            (1, GlamDVec3::new(36.0, 64.0, 5.0)),
            (2, GlamDVec3::new(38.0, 70.0, 8.0)),
        ]
        .into_iter(),
        &mut loading,
    );
    assert_eq!(tracker.column_refcount(ColumnPos::new(2, 0)), 2);
    tracker.sync_uavs(
        [(2, GlamDVec3::new(38.0, 70.0, 8.0))].into_iter(),
        &mut loading,
    );
    assert_eq!(tracker.column_refcount(ColumnPos::new(2, 0)), 1);
    assert!(loading.is_column_loaded(ColumnPos::new(2, 0)));

    tracker.sync_uavs(std::iter::empty(), &mut loading);
    tracker.sync_uavs(std::iter::empty(), &mut loading);
    assert_eq!(tracker.tracked_uav_count(), 0);
    for dz in -1..=1 {
        for dx in 1..=3 {
            let col = ColumnPos::new(dx, dz);
            assert_eq!(tracker.column_refcount(col), 0);
            assert!(!loading.is_column_loaded(col));
        }
    }
}

#[test]
fn fpv_detonates_on_first_hard_impact_with_ground_and_vehicle() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "ImpactOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_FPV_QUAD_10, 2, Some(1)));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 2, Some(2)));
    assert!(s.give_item(op, ITEM_ID_PG7VL_WARHEAD, 2, Some(3)));
    assert!(s.give_item(op, ITEM_ID_FPV_CONTROLLER, 1, Some(4)));
    assert!(s.give_item(op, ITEM_ID_FPV_GOGGLES, 1, None));

    // Subcase A: grazing off-center wall impact (`0.28 m` off block face, `< 0.35 m` radius) at `~2.8 m/s` (`>= 2.0 m/s`).
    for y in (GROUND_SURFACE_Y + 1)..=(GROUND_SURFACE_Y + 6) {
        s.set_block(1, y, -6, "minecraft:stone");
    }
    s.ticks_all(2);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(2);
    let fpv1_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("fpv 1 spawned");

    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(fpv1_id).expect("fpv 1 active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.flight_time_s = 1.0;
            q.warhead_armed = true;
            q.pos = GlamDVec3::new(0.72, ground_y + 2.5, -5.85);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::new(0.0, 0.0, -2.8);
            q.yaw_rad = 0.0;
            q.pitch_rad = 0.0;
            q.roll_rad = 0.0;
        }
    }
    let pkts = s.ticks_all(4);
    let msgs = decode_all_packets(&pkts);
    let wall_despawn = msgs.iter().find_map(|m| match m {
        ServerMessage::UavDespawn(d) if d.uav_id == fpv1_id => Some(*d),
        _ => None,
    });
    assert!(
        wall_despawn.is_some_and(|d| d.warhead_detonated && d.reason == 0),
        "grazing 2.8 m/s off-center wall impact must detonate armed FPV on first hit, got {wall_despawn:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::BlastWaveEvent(_))),
        "FPV wall impact detonation must emit BlastWaveEvent"
    );

    // Subcase B: grazing vehicle outer hull/track corner impact at ~3.5 m/s.
    let veh_id = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-10.0, ground_y, -12.0),
        0.0,
        1,
    );
    s.ticks_all(2);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(2);
    let fpv2_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("fpv 2 spawned");

    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(fpv2_id).expect("fpv 2 active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.flight_time_s = 1.0;
            q.warhead_armed = true;
            q.pos = GlamDVec3::new(-10.0 + 1.85, ground_y + 0.55, -12.0 + 4.4);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::new(0.0, 0.0, -3.5);
            q.yaw_rad = 0.0;
        }
    }
    let pkts = s.ticks_all(8);
    let msgs = decode_all_packets(&pkts);
    let veh_despawn = msgs.iter().find_map(|m| match m {
        ServerMessage::UavDespawn(d) if d.uav_id == fpv2_id => Some(*d),
        _ => None,
    });
    assert!(
        veh_despawn.is_some_and(|d| d.warhead_detonated && d.hit_vehicle_id == Some(veh_id)),
        "armed FPV striking vehicle hull/track edge at 3.5 m/s must detonate on first hit with hit_vehicle_id={veh_id}, got {veh_despawn:?}"
    );
}

#[test]
fn fpv_self_destruct_and_shootdown_detonate_payload_warhead() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "SelfDestructOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_FPV_QUAD_10, 1, Some(1)));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 1, Some(2)));
    assert!(s.give_item(op, ITEM_ID_PG7VL_WARHEAD, 1, Some(3)));
    assert!(s.give_item(op, ITEM_ID_FPV_CONTROLLER, 1, Some(4)));
    assert!(s.give_item(op, ITEM_ID_FPV_GOGGLES, 1, None));

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(2);
    let fpv_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("fpv spawned");

    // Enter FPV feed and lift off before remote AbortSelfDestruct (GroundedIdle quads reject self-destruct).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: fpv_id,
        }),
    );
    s.ticks_all(1);
    for seq in 1..=25_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fpv_id,
                seq,
                flight_mode: 0,
                throttle: 0.88,
                pitch: 0.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: FPV_INPUT_FLAG_MOTORS_ARMED,
            }),
        );
        s.ticks_all(1);
    }

    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: fpv_id,
            action: 2, // AbortSelfDestruct
            new_target_pos: None,
        }),
    );
    let pkts = s.ticks_all(2);
    let msgs = decode_all_packets(&pkts);
    let despawn = msgs.iter().find_map(|m| match m {
        ServerMessage::UavDespawn(d) if d.uav_id == fpv_id => Some(*d),
        _ => None,
    });
    assert!(
        despawn.is_some_and(|d| d.warhead_detonated && d.reason == 4),
        "AbortSelfDestruct on FPV carrying pg7vl_warhead must detonate payload warhead, got {despawn:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::BlastWaveEvent(_))),
        "FPV payload self-destruct must emit BlastWaveEvent"
    );
}

#[test]
fn rq20_mission_launch_retarget_rth_and_tablet_feed() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) =
        s.join_player_facing(OP_UUID, "PumaOp", DVec3::new(0.0, ground_y, 0.0), 0.0, 0.0);
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_UAV_TABLET, 1, Some(0)));
    assert!(s.give_item(op, ITEM_ID_RQ20_PUMA, 1, Some(2)));

    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: 0,
            uav_spec_id: ITEM_ID_RQ20_PUMA.to_owned(),
            terminal_mode: 1,
            default_cruise_alt_m: 75.0,
            dive_angle_deg: 45.0,
            orbit_radius_m: 85.0,
            waypoints: vec![UavWaypointEntry {
                x: 40.0,
                z: -80.0,
                cruise_alt_m: 75.0,
            }],
            target_pos: [120.0, ground_y, -150.0],
        }),
    );
    let pkts = s.ticks_all(2);
    let spawn = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp),
            _ => None,
        })
        .expect("RQ-20 must spawn via UavLaunchOrderMsg with launcher_id = 0");
    assert_eq!(spawn.spec_id, ITEM_ID_RQ20_PUMA);
    assert_eq!(spawn.waypoints.len(), 1);
    assert!((spawn.orbit_radius_m - 85.0).abs() < 0.1);
    assert_eq!(s.count_item(op, ITEM_ID_RQ20_PUMA), 0);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0, // EnterFeed
            uav_id: spawn.uav_id,
        }),
    );
    let pkts = s.ticks_all(2);
    let got_tel = decode_all_packets(&pkts)
        .iter()
        .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == spawn.uav_id));
    assert!(
        got_tel,
        "operator must receive live telemetry when attaching to RQ-20"
    );

    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: spawn.uav_id,
            action: 1, // Retarget
            new_target_pos: Some([200.0, ground_y, -210.0]),
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let u = reg.find_uav(spawn.uav_id).expect("RQ-20 active");
        match &u.dynamics {
            UavFlightDynamics::FixedWing(fw) => {
                assert!((fw.target_pos.x - 200.0).abs() < 0.5);
                assert!((fw.target_pos.z + 210.0).abs() < 0.5);
            }
            _ => panic!("expected fixed wing"),
        }
    }

    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: spawn.uav_id,
            action: 3, // ReturnToHome
            new_target_pos: None,
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let u = reg.find_uav(spawn.uav_id).expect("RQ-20 active");
        match &u.dynamics {
            UavFlightDynamics::FixedWing(fw) => {
                assert!(
                    fw.waypoints.is_empty(),
                    "RTH must clear remaining outbound waypoints"
                );
                assert_eq!(
                    fw.phase,
                    UavFlightPhase::HandLaunchClimb,
                    "RTH during hand-launch climb must preserve HandLaunchClimb phase"
                );
                assert!(
                    fw.target_pos.x.abs() < 5.0 && fw.target_pos.z.abs() < 5.0,
                    "RTH must retarget RQ-20 back to operator/home, got {:?}",
                    fw.target_pos
                );
            }
            _ => panic!("expected fixed wing"),
        }
    }

    // Also verify RTH clears optical lock on fixed-wing.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(spawn.uav_id).unwrap();
        u.optical_lock_vehicle_id = 42;
        u.optical_lock_point = Some(GlamDVec3::new(100.0, ground_y + 1.0, -100.0));
        if let UavFlightDynamics::FixedWing(fw) = &mut u.dynamics {
            fw.phase = UavFlightPhase::OpticalTerminalLock;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: spawn.uav_id,
            action: 3, // ReturnToHome
            new_target_pos: None,
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let u = world
            .resource::<UavRegistry>()
            .find_uav(spawn.uav_id)
            .unwrap();
        assert_eq!(
            u.optical_lock_vehicle_id, 0,
            "RTH must clear optical_lock_vehicle_id"
        );
        assert_eq!(
            u.optical_lock_point, None,
            "RTH must clear optical_lock_point"
        );
        let UavFlightDynamics::FixedWing(fw) = &u.dynamics else {
            panic!("expected fixed wing");
        };
        assert_ne!(
            fw.phase,
            UavFlightPhase::OpticalTerminalLock,
            "RTH must exit OpticalTerminalLock"
        );
    }

    // Verify RQ-20 launch order honors cruise_alt_max_m = 260.0 (not clamped to 220.0).
    assert!(s.give_item(op, ITEM_ID_RQ20_PUMA, 2, Some(2)));
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: 0,
            uav_spec_id: ITEM_ID_RQ20_PUMA.to_owned(),
            terminal_mode: 1,
            default_cruise_alt_m: 250.0,
            dive_angle_deg: 45.0,
            orbit_radius_m: 110.0,
            waypoints: Vec::new(),
            target_pos: [80.0, ground_y, -140.0],
        }),
    );
    let pkts = s.ticks_all(2);
    let high_spawn = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp),
            _ => None,
        })
        .expect("RQ-20 at 250 m cruise altitude must spawn");
    {
        let world = s.dim_world();
        let u = world
            .resource::<UavRegistry>()
            .find_uav(high_spawn.uav_id)
            .unwrap();
        let UavFlightDynamics::FixedWing(fw) = &u.dynamics else {
            panic!("expected fixed wing");
        };
        assert!(
            (fw.default_cruise_alt_m - 250.0).abs() < 0.1,
            "RQ-20 cruise_alt must clamp to spec max 260.0 (not 220.0), got {}",
            fw.default_cruise_alt_m
        );
    }

    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: 0,
            uav_spec_id: ITEM_ID_RQ20_PUMA.to_owned(),
            terminal_mode: 1,
            default_cruise_alt_m: 295.0,
            dive_angle_deg: 45.0,
            orbit_radius_m: 90.0,
            waypoints: Vec::new(),
            target_pos: [90.0, ground_y, -160.0],
        }),
    );
    let pkts = s.ticks_all(2);
    let clamped_spawn = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp),
            _ => None,
        })
        .expect("RQ-20 at 295 m cruise altitude must clamp to 260 m");
    {
        let world = s.dim_world();
        let u = world
            .resource::<UavRegistry>()
            .find_uav(clamped_spawn.uav_id)
            .unwrap();
        let UavFlightDynamics::FixedWing(fw) = &u.dynamics else {
            panic!("expected fixed wing");
        };
        assert!(
            (fw.default_cruise_alt_m - 260.0).abs() < 0.1,
            "RQ-20 cruise_alt above 260.0 must clamp to spec max 260.0, got {}",
            fw.default_cruise_alt_m
        );
    }
}

#[test]
fn strategic_camera_view_hysteresis_skips_redundant_inserts() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) =
        s.join_player_facing(OP_UUID, "HystOp", DVec3::new(0.0, ground_y, 0.0), 0.0, 0.0);
    let op = s.player_entity(op_sess);
    // Real clients join with render distance >= 12 (up to 64); verify UAV camera honors player view distance!
    {
        let world = s.dim_world();
        if let Some(mut vd) = world
            .entity_mut(op)
            .get_mut::<mcrs_minecraft_engine_world::entity::player::chunk_view::PlayerViewDistance>(
            )
        {
            vd.distance = 16;
        }
    }
    assert!(s.give_item(op, ITEM_ID_MAVIC_3T, 1, Some(1)));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 1, Some(2)));
    assert!(s.give_item(op, ITEM_ID_MAVIC_RC, 1, Some(3)));

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(2);
    let uav_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("mavic spawned");

    let (init_view, init_change_tick) = {
        let world = s.dim_world();
        let view_ref = world
            .entity(op)
            .get_ref::<StrategicCameraView>()
            .expect("StrategicCameraView attached");
        (*view_ref, view_ref.last_changed())
    };
    assert!(
        init_view.radius >= 12,
        "UAV camera stream must honor player/default view distance (>=12) instead of shrinking to 7, got {}",
        init_view.radius
    );
    assert_eq!((init_view.center.x, init_view.center.z), (0, -1));

    // Sub-chunk movement within chunk (0, -1) must NOT redundantly re-insert StrategicCameraView.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        if let UavFlightDynamics::Quad(q) = &mut reg.find_uav_mut(uav_id).unwrap().dynamics {
            q.pos = GlamDVec3::new(10.0, ground_y + 15.0, -0.75);
            q.prev_pos = q.pos;
        }
    }
    s.ticks_all(4);
    let (after_same_chunk, after_same_tick) = {
        let world = s.dim_world();
        let view_ref = world.entity(op).get_ref::<StrategicCameraView>().unwrap();
        (*view_ref, view_ref.last_changed())
    };
    assert_eq!(
        (after_same_chunk.center.x, after_same_chunk.center.z),
        (0, -1),
        "intra-chunk UAV movement must keep StrategicCameraView anchored at (0, -1)"
    );
    assert_eq!(
        after_same_tick, init_change_tick,
        "intra-chunk UAV movement must NOT redundantly re-insert / trigger Changed<StrategicCameraView>"
    );

    // Crossing a single chunk boundary immediately shifts StrategicCameraView for uniform radial streaming.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        if let UavFlightDynamics::Quad(q) = &mut reg.find_uav_mut(uav_id).unwrap().dynamics {
            q.pos = GlamDVec3::new(20.0, ground_y + 15.0, -0.75);
            q.prev_pos = q.pos;
        }
    }
    s.ticks_all(2);
    let (after_1_chunk, after_1_tick) = {
        let world = s.dim_world();
        let view_ref = world.entity(op).get_ref::<StrategicCameraView>().unwrap();
        (*view_ref, view_ref.last_changed())
    };
    assert_eq!(
        (after_1_chunk.center.x, after_1_chunk.center.z),
        (1, -1),
        "1-chunk UAV shift must immediately update StrategicCameraView center for uniform radial chunk loading"
    );
    assert_ne!(
        after_1_tick, init_change_tick,
        "1-chunk UAV shift must update StrategicCameraView and advance its change tick"
    );
}

#[test]
fn soft_landed_mavic_persists_and_angled_ground_fpv_takes_off_cleanly() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "TakeoffOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_MAVIC_3T, 1, Some(1)));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 2, Some(2)));
    assert!(s.give_item(op, ITEM_ID_MAVIC_RC, 1, Some(3)));
    assert!(s.give_item(op, ITEM_ID_FPV_QUAD_10, 1, Some(4)));
    assert!(s.give_item(op, ITEM_ID_PG7VL_WARHEAD, 1, Some(5)));
    assert!(s.give_item(op, ITEM_ID_FPV_CONTROLLER, 1, Some(6)));
    assert!(s.give_item(op, ITEM_ID_FPV_GOGGLES, 1, Some(7)));

    // Build an elevated stone landing pad (`y = GROUND_SURFACE_Y + 4`, top at `ground_y + 5.0`)
    // so we exercise the voxel-hit soft-landing branch directly as well as flat ground landing.
    for x in 3..=7 {
        for z in -7..=-3 {
            s.set_block(x, GROUND_SURFACE_Y + 4, z, "minecraft:stone");
        }
    }
    s.ticks_all(2);

    // (a) Spawn Mavic 3T, soft-land it onto the elevated stone pad, and verify it persists across
    // subsequent ticks (both stationary and gently lifting off) without crashing.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let mavic_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("Mavic 3T spawned");

    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(mavic_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.flight_time_s = 1.0;
            q.pos = GlamDVec3::new(5.5, ground_y + 5.35, -4.5);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::new(0.0, -1.8, 0.0);
        }
    }
    // Descend gently to touch the stone pad, then stay landed for 15 ticks.
    for seq in 1..=8_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: mavic_id,
                seq,
                flight_mode: 2, // HoverRecon
                throttle: -0.35,
                pitch: 0.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: -25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }
    let persist_pkts = s.ticks_all(15);
    let persist_msgs = decode_all_packets(&persist_pkts);
    assert!(
        persist_msgs
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavDespawn(d) if d.uav_id == mavic_id)),
        "soft-landed Mavic 3T must NOT crash on subsequent ticks"
    );
    {
        let world = s.dim_world();
        let u = world
            .resource::<UavRegistry>()
            .find_uav(mavic_id)
            .expect("soft-landed Mavic 3T must remain active in registry");
        assert!(
            (u.pos().y - (ground_y + 5.04)).abs() < 0.2,
            "Mavic 3T must rest cleanly on pad surface, got y={}",
            u.pos().y
        );
    }
    // Also verify soft-landed Mavic can take off cleanly at an angle off the pad.
    for seq in 9..=18_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: mavic_id,
                seq,
                flight_mode: 2,
                throttle: 0.55,
                pitch: 0.35,
                roll: 0.15,
                yaw: 0.0,
                cam_tilt_deg: -25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }
    {
        let world = s.dim_world();
        let u = world
            .resource::<UavRegistry>()
            .find_uav(mavic_id)
            .expect("Mavic 3T must survive angled liftoff from pad");
        assert!(
            u.pos().y > ground_y + 5.6,
            "Mavic 3T must lift cleanly off pad, got y={}",
            u.pos().y
        );
    }

    // Verify quad UAV_CMD_RTH resets stale rth_altitude_target_y and preserves grounded_idle on 0-battery quads.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        if let UavFlightDynamics::Quad(q) = &mut reg.find_uav_mut(mavic_id).unwrap().dynamics {
            q.rth_altitude_target_y = Some(ground_y + 123.0);
            q.grounded_idle = true;
            q.remaining_battery_s = 0.0;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: mavic_id,
            action: 3, // ReturnToHome
            new_target_pos: Some([12.0, ground_y, -14.0]),
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let u = world.resource::<UavRegistry>().find_uav(mavic_id).unwrap();
        let UavFlightDynamics::Quad(q) = &u.dynamics else {
            panic!("expected quad");
        };
        assert_eq!(
            q.rth_altitude_target_y, None,
            "quad RTH retarget must reset stale rth_altitude_target_y"
        );
        assert!(
            q.grounded_idle,
            "quad RTH must NOT clear grounded_idle when battery is depleted"
        );
    }

    // Exit Mavic feed before placing FPV quad.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 1, // ExitFeed
            uav_id: 0,
        }),
    );
    s.ticks_all(1);

    // (b) Ground-placed fpv_quad_10 taking off with angled pitch/roll (`pitch = 0.35, throttle = 0.55`)
    // must lift off cleanly without floor self-collision!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 6, // PlaceQuadGround
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.5, -0.866],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    let fpv_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("ground-placed FPV spawned");

    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0, // EnterFeed
            uav_id: fpv_id,
        }),
    );
    s.ticks_all(1);

    let mut takeoff_pkts = Vec::new();
    for seq in 1..=16_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fpv_id,
                seq,
                flight_mode: 0,
                throttle: 0.55,
                pitch: 0.35,
                roll: 0.20,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: FPV_INPUT_FLAG_MOTORS_ARMED,
            }),
        );
        takeoff_pkts.extend(s.ticks_all(1));
    }
    let takeoff_msgs = decode_all_packets(&takeoff_pkts);
    assert!(
        takeoff_msgs
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavDespawn(d) if d.uav_id == fpv_id)),
        "ground-placed FPV taking off with angled pitch=0.35/roll=0.20/throttle=0.55 must NOT self-collide with floor"
    );
    let world = s.dim_world();
    let u = world
        .resource::<UavRegistry>()
        .find_uav(fpv_id)
        .expect("ground-placed FPV must stay alive after angled takeoff");
    assert!(
        u.pos().y > ground_y + 1.5,
        "ground-placed FPV must gain clean altitude on angled takeoff, got y={}",
        u.pos().y
    );
}

#[test]
fn grounded_fpv_mode2_acro_ramp_takes_off_cleanly_radio_and_fiber() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "AcroTakeoffOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_FPV_QUAD_10, 2, Some(1)));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 2, Some(2)));
    assert!(s.give_item(op, ITEM_ID_PG7VL_WARHEAD, 2, Some(3)));
    assert!(s.give_item(op, ITEM_ID_FIBER_SPOOL_MODULE, 1, Some(4)));
    assert!(s.give_item(op, ITEM_ID_FPV_CONTROLLER, 1, Some(5)));
    assert!(s.give_item(op, ITEM_ID_FPV_GOGGLES, 1, Some(6)));

    for (variant_idx, fiber_spool) in [false, true].into_iter().enumerate() {
        let label = if fiber_spool { "fiber" } else { "radio" };
        let look_x = if variant_idx == 0 { 0.0 } else { 0.35 };
        s.send_sector0(
            op_sess,
            &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                action: 6, // PlaceQuadGround
                target_uav_id: 0,
                eye_pos: [0.0, ground_y + 1.62, 0.0],
                look_dir: [look_x, -0.5, -0.866],
                drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
                battery_installed: true,
                payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
                fiber_spool,
            }),
        );
        let fpv_id = decode_all_packets(&s.ticks_all(2))
            .into_iter()
            .find_map(|m| match m {
                ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} ground-placed FPV must spawn"));

        s.send_sector0(
            op_sess,
            &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                action: 0, // EnterFeed
                uav_id: fpv_id,
            }),
        );
        s.ticks_all(1);

        let mut saw_grounded_spool = false;
        let mut all_msgs = Vec::new();
        for tick in 1..=50_u32 {
            let throttle = (tick as f32 * 0.02).min(1.0);
            let flags = if throttle > 0.10 {
                FPV_INPUT_FLAG_MOTORS_ARMED
            } else {
                0
            };
            s.send_sector0(
                op_sess,
                &ClientMessage::FpvControlInput(FpvControlInputMsg {
                    uav_id: fpv_id,
                    seq: tick,
                    flight_mode: 1, // Acro (default Mode-2)
                    throttle,
                    pitch: 0.0,
                    roll: 0.0,
                    yaw: 0.0,
                    cam_tilt_deg: 25.0,
                    flags,
                }),
            );
            let msgs = decode_all_packets(&s.ticks_all(1));
            if let Some(st) = latest_uav_state(&msgs, fpv_id)
                && st.flight_phase == UavFlightPhase::GroundedIdle
                && st.prop_rpm > 0.0
            {
                saw_grounded_spool = true;
            }
            all_msgs.extend(msgs);
        }

        assert!(
            all_msgs
                .iter()
                .all(|m| !matches!(m, ServerMessage::UavDespawn(d) if d.uav_id == fpv_id)),
            "{label} ground-placed FPV in Mode-2 Acro ramp must NOT crash/despawn"
        );
        assert!(
            saw_grounded_spool,
            "{label} ground-placed FPV must visibly/audibly spool props while GroundedIdle before liftoff"
        );
        {
            let world = s.dim_world();
            let u = world
                .resource::<UavRegistry>()
                .find_uav(fpv_id)
                .unwrap_or_else(|| panic!("{label} FPV must remain active in registry"));
            assert_eq!(
                u.phase(),
                UavFlightPhase::ManualFpvFlight,
                "{label} FPV must transition to ManualFpvFlight after liftoff"
            );
            assert!(
                u.pos().y > ground_y + 6.0,
                "{label} FPV must climb well above ground during 50-tick Mode-2 Acro ramp, got y={}",
                u.pos().y
            );
            assert!(
                u.vel().y > 0.0,
                "{label} FPV must still be climbing, got vy={}",
                u.vel().y
            );
        }

        s.send_sector0(
            op_sess,
            &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
                action: 1, // ExitFeed
                uav_id: 0,
            }),
        );
        s.ticks_all(1);
    }
}

#[test]
fn armed_fpv_ground_impact_detonates_even_when_battery_exhausted() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "EmptyBattFpvOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_FPV_QUAD_10, 1, Some(1)));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 1, Some(2)));
    assert!(s.give_item(op, ITEM_ID_PG7VL_WARHEAD, 1, Some(3)));
    assert!(s.give_item(op, ITEM_ID_FPV_CONTROLLER, 1, Some(4)));
    assert!(s.give_item(op, ITEM_ID_FPV_GOGGLES, 1, None));

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    let fpv_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("fpv spawned");

    // Place armed FPV with exhausted battery right above unloaded ground slamming down.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(fpv_id).expect("fpv active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.flight_time_s = 2.0;
            q.warhead_armed = true;
            q.remaining_battery_s = 0.0;
            q.pos = GlamDVec3::new(160.0, ground_y + 0.12, -160.0);
            q.prev_pos = GlamDVec3::new(160.0, ground_y + 1.0, -160.0);
            q.vel = GlamDVec3::new(0.0, -12.0, 0.0);
        }
    }

    let msgs = decode_all_packets(&s.ticks_all(4));
    let despawn = msgs.iter().find_map(|m| match m {
        ServerMessage::UavDespawn(d) if d.uav_id == fpv_id => Some(*d),
        _ => None,
    });
    assert!(
        despawn.is_some_and(|d| d.warhead_detonated && d.reason == 0),
        "armed FPV slamming into ground with empty battery MUST detonate with DESPAWN_REASON_IMPACT (0), got {despawn:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::BlastWaveEvent(_))),
        "armed empty-battery FPV ground impact must emit BlastWaveEvent"
    );
}

#[test]
fn manual_fpv_detonation_and_mavic_drops_emit_xray_hit_on_vehicle() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "XRayDroneOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_FPV_QUAD_10, 1, None));
    assert!(s.give_item(op, ITEM_ID_MAVIC_3T, 3, None));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 5, None));
    assert!(s.give_item(op, ITEM_ID_PG7VL_WARHEAD, 1, None));
    assert!(s.give_item(op, ITEM_ID_VOG_17_DROP, 2, None));
    assert!(s.give_item(op, ITEM_ID_M67_FRAG_GRENADE, 1, None));
    assert!(s.give_item(op, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item(op, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item(op, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item(op, ITEM_ID_HEDP_DROP_MUN, 1, None));

    // 1) Manual FPV detonation (LMB) hovering 1.2 m beside/above target Abrams -> must emit XRayHit to operator!
    let tank1_pos = GlamDVec3::new(0.0, ground_y, -28.0);
    let tank1_id = s.spawn_vehicle("m1a2_sepv3_abrams", tank1_pos, 0.0, 2);
    s.ticks_all(2);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    let fpv_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("fpv spawned");
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: fpv_id,
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(fpv_id).expect("fpv active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.flight_time_s = 2.0;
            q.warhead_armed = true;
            q.pos = GlamDVec3::new(tank1_pos.x + 2.4, ground_y + 1.8, tank1_pos.z);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: fpv_id,
            seq: 10,
            flight_mode: 0,
            throttle: 0.0,
            pitch: 0.0,
            roll: 0.0,
            yaw: 0.0,
            cam_tilt_deg: 25.0,
            flags: FPV_INPUT_FLAG_MOTORS_ARMED | FPV_INPUT_FLAG_DETONATE_MANUAL,
        }),
    );
    let manual_msgs = decode_all_packets(&s.ticks_all(3));
    assert!(
        manual_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::XRayHit(x) if x.target_vehicle_id == tank1_id)),
        "manual FPV detonation near tank must emit ServerMessage::XRayHit for vehicle {tank1_id}"
    );

    // 2) Impact-fuzed VOG-17 dropped from Mavic onto/beside Abrams -> must emit XRayHit to operator!
    let tank2_pos = GlamDVec3::new(24.0, ground_y, -28.0);
    let tank2_id = s.spawn_vehicle("m1a2_sepv3_abrams", tank2_pos, 0.0, 2);
    s.ticks_all(2);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.to_owned(),
            fiber_spool: false,
        }),
    );
    let mavic_vog_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("mavic vog spawned");
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(mavic_vog_id).expect("mavic active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            // Offset slightly off-center near tank side/roof edge so proximity/OBB path is exercised too.
            q.pos = GlamDVec3::new(tank2_pos.x + 2.35, ground_y + 8.0, tank2_pos.z);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: mavic_vog_id,
            slot_index: 0,
        }),
    );
    let vog_msgs = decode_all_packets(&s.ticks_all(40));
    assert!(
        vog_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::XRayHit(x) if x.target_vehicle_id == tank2_id)),
        "VOG-17 dropped from Mavic onto/beside Abrams must emit ServerMessage::XRayHit for vehicle {tank2_id}"
    );

    // 3) Timed M67 frag grenade dropped from Mavic onto Abrams roof -> on fuze detonation must emit XRayHit!
    let tank3_pos = GlamDVec3::new(-24.0, ground_y, -28.0);
    let tank3_id = s.spawn_vehicle("m1a2_sepv3_abrams", tank3_pos, 0.0, 2);
    s.ticks_all(2);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_M67_FRAG_GRENADE.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_M67_FRAG_GRENADE.to_owned(),
            fiber_spool: false,
        }),
    );
    let mavic_m67_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("mavic m67 spawned");
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(mavic_m67_id).expect("mavic m67 active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.pos = GlamDVec3::new(tank3_pos.x, ground_y + 7.5, tank3_pos.z);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: mavic_m67_id,
            slot_index: 0,
        }),
    );
    // M67 fuze is 4.2 s = 84 ticks; tick 100 to guarantee detonation.
    let m67_msgs = decode_all_packets(&s.ticks_all(100));
    assert!(
        m67_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::XRayHit(x) if x.target_vehicle_id == tank3_id)),
        "timed M67 grenade dropped from Mavic onto Abrams must emit ServerMessage::XRayHit on detonation for vehicle {tank3_id}"
    );

    // 4) Impact-fuzed 40mm HEDP dropped from Mavic onto Abrams turret/hull OBB edge -> must emit XRayHit!
    let tank4_pos = GlamDVec3::new(0.0, ground_y, -56.0);
    let tank4_id = s.spawn_vehicle("m1a2_sepv3_abrams", tank4_pos, 0.0, 2);
    s.ticks_all(2);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_HEDP_DROP_MUN.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_HEDP_DROP_MUN.to_owned(),
            fiber_spool: false,
        }),
    );
    let mavic_hedp_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("mavic hedp spawned");
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(mavic_hedp_id).expect("mavic hedp active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.pos = GlamDVec3::new(tank4_pos.x + 1.95, ground_y + 7.0, tank4_pos.z + 0.5);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: mavic_hedp_id,
            slot_index: 0,
        }),
    );
    let hedp_msgs = decode_all_packets(&s.ticks_all(40));
    assert!(
        hedp_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::XRayHit(x) if x.target_vehicle_id == tank4_id)),
        "HEDP dropped from Mavic onto Abrams OBB edge must emit ServerMessage::XRayHit for vehicle {tank4_id}"
    );
}

#[test]
fn manual_fpv_heat_airburst_at_standoff_does_not_penetrate_heavy_tank_armor() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "StandoffHeatOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_FPV_QUAD_10, 1, None));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 1, None));
    assert!(s.give_item(op, ITEM_ID_PG7VL_WARHEAD, 1, None));
    assert!(s.give_item(op, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item(op, ITEM_ID_FPV_GOGGLES, 1, None));

    let tank_pos = GlamDVec3::new(0.0, ground_y, -28.0);
    let tank_id = s.spawn_vehicle("m1a2_sepv3_abrams", tank_pos, 0.0, 2);
    s.ticks_all(2);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.to_owned(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.to_owned(),
            fiber_spool: false,
        }),
    );
    let fpv_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) => Some(sp.uav_id),
            _ => None,
        })
        .expect("fpv spawned");
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: fpv_id,
        }),
    );
    s.ticks_all(1);

    // Position armed PG-7VL FPV 3.5 m off the Abrams non-ERA rear-side hull (hull half-width 1.8 m -> +5.3 m X),
    // where a 500 mm HEAT jet would penetrate the ~200 mm spaced+side RHA, but standoff HE blast/frag must not.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(fpv_id).expect("fpv active");
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.flight_time_s = 2.0;
            q.warhead_armed = true;
            q.pos = GlamDVec3::new(tank_pos.x + 5.3, ground_y + 1.15, tank_pos.z + 2.0);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: fpv_id,
            seq: 10,
            flight_mode: 0,
            throttle: 0.0,
            pitch: 0.0,
            roll: 0.0,
            yaw: 0.0,
            cam_tilt_deg: 25.0,
            flags: FPV_INPUT_FLAG_MOTORS_ARMED | FPV_INPUT_FLAG_DETONATE_MANUAL,
        }),
    );
    let msgs = decode_all_packets(&s.ticks_all(3));
    let xray = msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::XRayHit(x) if x.target_vehicle_id == tank_id => Some(x),
            _ => None,
        })
        .expect("manual PG-7VL airburst 3.5 m from Abrams must emit XRayHit");
    assert_eq!(
        xray.impact_kind,
        ImpactKind::NonPenetration,
        "standoff PG-7VL airburst 3.5 m from Abrams must NOT penetrate heavy side armor like a direct 500 mm HEAT jet, got {:?}",
        xray.impact_kind
    );
    assert!(
        xray.penetration_mm <= 18.5,
        "standoff PG-7VL airburst must resolve with capped HE blast/frag penetration (<= 18 mm), got {} mm",
        xray.penetration_mm
    );
    assert!(
        xray.spall_rays.is_empty(),
        "standoff PG-7VL airburst must not spawn internal HEAT spall rays, got {}",
        xray.spall_rays.len()
    );
    assert!(
        !xray.target_knocked_out,
        "standoff PG-7VL airburst 3.5 m away must not knock out Abrams"
    );
}

#[test]
fn launcher_reload_broadcasts_realtime_progress_ticks() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "LauncherTimerOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_SHAHED_LAUNCHER_RAIL, 1, Some(1)));
    assert!(s.give_item(op, ITEM_ID_SHAHED_136, 1, Some(2)));

    // Deploy Shahed rail launcher directly in front of player.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1, // PlaceLauncher
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_SHAHED_LAUNCHER_RAIL.to_owned(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let launcher_id = decode_all_packets(&s.ticks_all(3))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(st) => Some(st.launcher_id),
            _ => None,
        })
        .expect("shahed launcher deployed");

    // Start reload (action = 2).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );

    let mut intermediate_progresses = Vec::new();
    for _ in 0..130 {
        let msgs = decode_all_packets(&s.ticks_all(1));
        for m in msgs {
            if let ServerMessage::UavLauncherState(st) = m
                && st.launcher_id == launcher_id
                && st.state == 2 // STATE_RELOADING
                && st.reload_progress > 0.01
                && st.reload_progress < 0.99
            {
                intermediate_progresses.push(st.reload_progress);
            }
        }
    }
    assert!(
        intermediate_progresses.len() >= 10,
        "launcher reload must broadcast multiple intermediate 5 Hz progress ticks (0 < p < 1), got {} ({intermediate_progresses:?})",
        intermediate_progresses.len()
    );
    assert!(
        intermediate_progresses.windows(2).all(|w| w[1] >= w[0]),
        "reload progress updates must be monotonically increasing: {intermediate_progresses:?}"
    );
}

#[test]
fn recon_drones_auto_spot_vehicles_underneath_within_radius() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "ReconAutoSpotOp",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item(op, ITEM_ID_RQ20_PUMA, 1, Some(0)));
    assert!(s.give_item(op, ITEM_ID_MAVIC_3T, 2, Some(1)));
    assert!(s.give_item(op, ITEM_ID_UAV_BATTERY, 2, Some(2)));

    // 1) Spawn target vehicles around Puma zone (0, ground_y, -100) and Mavic zone (200, ground_y, -100).
    let puma_enemy_in = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(0.0, ground_y, -145.0),
        0.0,
        TEAM_ENEMY,
    );
    // Unoccupied friendly vehicle (proving-ground target case) must also be spotted.
    let puma_unmanned_in = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(45.0, ground_y, -100.0),
        0.0,
        TEAM_FRIENDLY,
    );
    let puma_ko_in = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-35.0, ground_y, -100.0),
        0.0,
        TEAM_ENEMY,
    );
    let puma_smoke_blocked = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(65.0, ground_y, -120.0),
        0.0,
        TEAM_ENEMY,
    );
    let puma_out_of_radius = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(0.0, ground_y, -350.0),
        0.0,
        TEAM_ENEMY,
    );
    let mavic_enemy_in = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(235.0, ground_y, -100.0),
        0.0,
        TEAM_ENEMY,
    );
    let mavic_enemy_out = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(330.0, ground_y, -100.0),
        0.0,
        TEAM_ENEMY,
    );
    let grounded_mavic_nearby = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-220.0, ground_y, 20.0),
        0.0,
        TEAM_ENEMY,
    );

    // Mark puma_ko_in as knocked out and place smoke cloud directly between Puma and puma_smoke_blocked.
    {
        let world = s.dim_world();
        let mut q = world.query::<&mut Vehicle>();
        for mut v in q.iter_mut(world) {
            if v.id == puma_ko_in {
                v.damage.knocked_out = true;
            }
        }
        world.resource_mut::<SmokeClouds>().0.push(SmokeCloudEntry {
            cloud_id: 9001,
            vehicle_id: puma_smoke_blocked,
            center: GlamDVec3::new(65.0, ground_y + 2.0, -120.0),
            velocity: glam::Vec3::ZERO,
            radius_m: 12.0,
            remaining_s: 30.0,
            blocks_thermal: true,
        });
    }

    // 2) Launch RQ-20 Puma and position it airborne at (0, ground_y + 100, -100) (radius = clamp(160, 110, 190) = 160 m).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: 0,
            uav_spec_id: ITEM_ID_RQ20_PUMA.to_owned(),
            terminal_mode: 1,
            default_cruise_alt_m: 100.0,
            dive_angle_deg: 45.0,
            orbit_radius_m: 90.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -100.0],
        }),
    );
    let puma_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(sp) if sp.spec_id == ITEM_ID_RQ20_PUMA => Some(sp.uav_id),
            _ => None,
        })
        .expect("RQ-20 Puma spawned");

    // 3) Place two Mavics: one airborne over (200, ground_y + 60, -100) (radius = clamp(84, 65, 120) = 84 m),
    // and one grounded idle near grounded_mavic_nearby (-220, ground_y, 0).
    let spawn_mavic = |s: &mut TestServer, offset_z: f64| -> u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                action: 6, // PlaceQuadGround
                target_uav_id: 0,
                eye_pos: [0.0, ground_y + 1.62, offset_z],
                look_dir: [0.0, -0.4, -0.9],
                drone_id: ITEM_ID_MAVIC_3T.to_owned(),
                battery_installed: true,
                payload_id: String::new(),
                fiber_spool: false,
            }),
        );
        decode_all_packets(&s.ticks_all(2))
            .into_iter()
            .find_map(|m| match m {
                ServerMessage::UavSpawn(sp) if sp.spec_id == ITEM_ID_MAVIC_3T => Some(sp.uav_id),
                _ => None,
            })
            .expect("Mavic 3T spawned")
    };
    let airborne_mavic_id = spawn_mavic(&mut s, 0.0);
    let grounded_mavic_id = spawn_mavic(&mut s, 0.0);

    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        if let Some(u) = reg.find_uav_mut(puma_id)
            && let UavFlightDynamics::FixedWing(fw) = &mut u.dynamics
        {
            fw.pos = GlamDVec3::new(0.0, ground_y + 100.0, -100.0);
            fw.phase = UavFlightPhase::LoiterOrbit;
        }
        if let Some(u) = reg.find_uav_mut(airborne_mavic_id)
            && let UavFlightDynamics::Quad(q) = &mut u.dynamics
        {
            q.pos = GlamDVec3::new(200.0, ground_y + 60.0, -100.0);
            q.vel = GlamDVec3::ZERO;
            q.grounded_idle = false;
            q.phase = UavFlightPhase::ManualHoverRecon;
        }
        if let Some(u) = reg.find_uav_mut(grounded_mavic_id)
            && let UavFlightDynamics::Quad(q) = &mut u.dynamics
        {
            q.pos = GlamDVec3::new(-220.0, ground_y + 0.1, 0.0);
            q.vel = GlamDVec3::ZERO;
            q.grounded_idle = true;
            q.phase = UavFlightPhase::GroundedIdle;
        }
    }

    // Step 12 ticks (0.6 s) so both the 4 Hz recon auto-spot scan and TacticalMapSnapshot broadcast fire.
    let msgs = decode_all_packets(&s.ticks_all(12));

    // Verify TacticalIntelState contents and untouched manual spot cooldown.
    {
        let world = s.dim_world();
        let intel = world.resource::<TacticalIntelState>();
        let spotted_ids: Vec<u32> = intel
            .active_spots()
            .iter()
            .filter(|e| e.spotted_by_team == TEAM_FRIENDLY && e.remaining_s > 0.0)
            .map(|e| e.target_id)
            .collect();

        assert!(
            spotted_ids.contains(&puma_enemy_in),
            "airborne RQ-20 must auto-spot living enemy tank within radius: {spotted_ids:?}"
        );
        assert!(
            spotted_ids.contains(&puma_unmanned_in),
            "airborne RQ-20 must auto-spot unoccupied target vehicle within radius: {spotted_ids:?}"
        );
        assert!(
            spotted_ids.contains(&mavic_enemy_in),
            "airborne Mavic 3T must auto-spot living enemy tank within radius: {spotted_ids:?}"
        );
        assert!(
            !spotted_ids.contains(&puma_ko_in),
            "knocked-out vehicle must NOT be auto-spotted: {spotted_ids:?}"
        );
        assert!(
            !spotted_ids.contains(&puma_smoke_blocked),
            "smoke-obscured vehicle must NOT be auto-spotted: {spotted_ids:?}"
        );
        assert!(
            !spotted_ids.contains(&puma_out_of_radius),
            "vehicle outside RQ-20 scan radius must NOT be auto-spotted: {spotted_ids:?}"
        );
        assert!(
            !spotted_ids.contains(&mavic_enemy_out),
            "vehicle outside Mavic scan radius must NOT be auto-spotted: {spotted_ids:?}"
        );
        assert!(
            !spotted_ids.contains(&grounded_mavic_nearby),
            "grounded idle Mavic must NOT auto-spot vehicles: {spotted_ids:?}"
        );
        assert_eq!(
            intel.player_cooldown_s(op.to_bits()),
            0.0,
            "recon auto-spotting must NOT consume player manual [X] spot cooldown"
        );
    }

    // Verify TacticalMapSnapshot emitted to operator includes the auto-spotted vehicles with positive remaining_s.
    let latest_snap = msgs
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(snap) => Some(snap),
            _ => None,
        })
        .expect("operator must receive TacticalMapSnapshot broadcast");
    for expected_id in [puma_enemy_in, puma_unmanned_in, mavic_enemy_in] {
        let blip = latest_snap
            .blips
            .iter()
            .find(|b| b.id == expected_id)
            .unwrap_or_else(|| {
                panic!(
                    "expected auto-spotted vehicle {expected_id} in TacticalMapSnapshot, got {:?}",
                    latest_snap.blips
                )
            });
        assert_eq!(blip.team, TEAM_ENEMY);
        assert!(
            blip.remaining_s > 0.0,
            "auto-spotted blip must carry positive remaining_s, got {}",
            blip.remaining_s
        );
    }
    for excluded_id in [
        puma_ko_in,
        puma_smoke_blocked,
        puma_out_of_radius,
        mavic_enemy_out,
        grounded_mavic_nearby,
    ] {
        assert!(
            !latest_snap.blips.iter().any(|b| b.id == excluded_id),
            "excluded vehicle {excluded_id} must NOT appear in TacticalMapSnapshot"
        );
    }
}
