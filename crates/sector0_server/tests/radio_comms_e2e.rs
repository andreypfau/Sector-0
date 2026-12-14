#![recursion_limit = "256"]

use std::collections::HashSet;
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bevy_app::{App, SubApp, TaskPoolOptions, TaskPoolPlugin};
use bevy_asset::AssetPlugin;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::Messages;
use bevy_ecs::prelude::With;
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
    PacketPayload, PersistedSnapshot, PlayerOpLevel,
};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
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
use mcrs_minecraft_network::metrics::PacketDispatcher;
use mcrs_minecraft_network::{ConnectionState, Instant as NetInstant};
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::uuid::Uuid;
use mcrs_minecraft_protocol::{Bounded, Decode, Encode, Packet, VarInt};
use mcrs_minecraft_protocol_game::serverbound::{ServerboundChatCommand, ServerboundPlayerLoaded};
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_registries::Resolver;
use mcrs_minecraft_resource::{ResourceKeyBuf, rl};
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_vanilla_inventory::{
    PlayerInventoryCommandsExt, VanillaInventoryPlugin, VanillaInventoryRequests,
};
use mcrs_voxel::{BlockPos, BlockStateId, LocalPos, SectionPos};
use sector0_medical::{BodyZone, LifeState};
use sector0_protocol::messages::{
    ClientMessage, EwJammerConfigMsg, RadioDeviceControlMsg, RadioPttStateMsg, RadioScanResultMsg,
    RadioSpectrumSnapshotMsg, RadioStateSyncMsg, RadioUdpAuthRequestMsg, RadioUdpSessionMsg,
    SeatActionKind, SeatActionMsg, ServerMessage,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_radio::adpcm::{ImaAdpcmState, decode_frame_640, encode_frame_640};
use sector0_radio::udp_wire::{
    SOURCE_FLAG_HANDHELD_VOICE, SOURCE_FLAG_PTT_START_EDGE, UdpAudioPacket, decode_udp, encode_udp,
};
use sector0_radio::{
    AUDIO_FRAME_MS, AUDIO_FRAME_SAMPLES, AUDIO_SAMPLE_RATE_HZ, ReceiverKind, STATION_88_KHZ,
    UdpPacketKind,
};
use sector0_server::Sector0ServerPlugin;
use sector0_server::equipment_items::{
    EquipmentRequestSource, ITEM_ID_EW_JAMMER_DOME, give_equipment_item, player_has_equipment,
};
use sector0_server::intel_plugin::TEAM_FRIENDLY;
use sector0_server::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::radio_plugin::RadioServerState;
use sector0_server::radio_udp::{
    PlayerRoutingSnapshot, RadioRoutingSnapshot, start_radio_udp_runtime,
};
use sector0_server::vehicle_plugin::{
    NextIds, VehicleCatalog, VehicleIndex, spawn_vehicle_with_team,
};

const ALICE_UUID: Uuid = Uuid::from_u128(0x000E_1001_0001);
const BOB_UUID: Uuid = Uuid::from_u128(0x000E_1002_0002);
const CHARLIE_UUID: Uuid = Uuid::from_u128(0x000E_1003_0003);

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}_{}_{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir creates");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_pcm_wav_stereo_44100(path: &std::path::Path, freq_hz: f32, amp: f32, duration_s: f32) {
    let sample_rate = 44_100_u32;
    let channels = 2_u16;
    let num_frames = (sample_rate as f32 * duration_s) as u32;
    let data_bytes = num_frames * u32::from(channels) * 2;
    let riff_size = 36 + data_bytes;

    let mut bytes = Vec::with_capacity((44 + data_bytes) as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * u32::from(channels) * 2).to_le_bytes());
    bytes.extend_from_slice(&(channels * 2).to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..num_frames {
        let t = i as f32 / sample_rate as f32;
        let sample = ((2.0 * std::f32::consts::PI * freq_hz * t).sin() * amp * 32767.0)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        let le = sample.to_le_bytes();
        bytes.extend_from_slice(&le);
        bytes.extend_from_slice(&le);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("wav parent dir");
    }
    std::fs::write(path, bytes).expect("write wav");
}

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
    _stations_dir: TempDirGuard,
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

        app.insert_resource(OpList::new([
            OpListEntry {
                uuid: ALICE_UUID,
                name: "Alice".into(),
                level: 4,
                bypasses_player_limit: false,
            },
            OpListEntry {
                uuid: BOB_UUID,
                name: "Bob".into(),
                level: 4,
                bypasses_player_limit: false,
            },
        ]));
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

        let stations_dir = TempDirGuard::new("sector0_test_srv_stations");
        std::fs::create_dir_all(stations_dir.path().join("88.0")).expect("88.0 dir");
        let mut server = Self {
            app,
            dim,
            _stations_dir: stations_dir,
        };
        let dir = server._stations_dir.path().to_path_buf();
        server
            .dim_world()
            .resource_mut::<RadioServerState>()
            .rebind_udp_runtime(0, dir)
            .expect("rebind isolated ephemeral udp runtime");
        server.load_flat_columns(-2..=2, -20..=2);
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
                    arrival: NetInstant::now(),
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

    fn send_command(&mut self, session: PlayerSession, cmd: &str) {
        self.send_packet(
            session,
            &ServerboundChatCommand {
                command: Bounded(cmd),
            },
        );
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
                    .expect("vehicle spawns")
                },
            )
            .expect("spawn vehicle system runs")
    }

    fn give_item(
        &mut self,
        player: Entity,
        item_id: &str,
        slot: Option<u8>,
        allow_duplicate: bool,
    ) -> bool {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        let granted = world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      players: bevy_ecs::prelude::Query<(&Slots, Option<&PlayerGameMode>)>,
                      custom_data: bevy_ecs::prelude::Query<&CustomData>,
                      table: Option<bevy_ecs::prelude::Res<ItemTable>>,
                      vanilla_req: Option<bevy_ecs::prelude::Res<VanillaInventoryRequests>>,
                      eq_src: Option<bevy_ecs::prelude::Res<EquipmentRequestSource>>| {
                    let Ok((slots, gm)) = players.get(player) else {
                        return false;
                    };
                    give_equipment_item(
                        player,
                        &item_id,
                        slot,
                        allow_duplicate,
                        slots,
                        gm,
                        &custom_data,
                        table.as_deref(),
                        vanilla_req.is_some(),
                        eq_src.map(|s| s.0),
                        &mut commands,
                    )
                },
            )
            .expect("give_equipment_item system runs");
        self.ticks_all(1);
        granted
    }

    fn select_slot(&mut self, player: Entity, slot: u8) {
        let world = self.dim_world();
        world.commands().entity(player).select_slot(slot);
        world.flush();
        self.ticks_all(1);
    }

    fn has_equipment(&mut self, player: Entity, item_id: &str) -> bool {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(
                move |players: bevy_ecs::prelude::Query<&Slots>,
                      mut stacks: mcrs_minecraft_engine_item::Stacks| {
                    let Ok(slots) = players.get(player) else {
                        return false;
                    };
                    player_has_equipment(slots, &mut stacks, &item_id)
                },
            )
            .expect("has equipment query runs")
    }

    fn place_stone_wall(
        &mut self,
        x_range: std::ops::RangeInclusive<i32>,
        y_range: std::ops::RangeInclusive<i32>,
        z_range: std::ops::RangeInclusive<i32>,
    ) {
        let world = self.dim_world();
        let stone = world
            .resource::<Blocks>()
            .default_state("minecraft:stone")
            .unwrap();
        let dim_ent = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        let mut reqs = Vec::new();
        for x in x_range {
            for y in y_range.clone() {
                for z in z_range.clone() {
                    reqs.push(BlockSetRequest {
                        dimension: dim_ent,
                        pos: BlockPos::new(x, y, z),
                        new_state: stone,
                        flags: BlockUpdateFlags::NONE,
                        recursion_left: 0,
                    });
                }
            }
        }
        world.write_message_batch(reqs);
        self.ticks_all(1);
    }
}

fn decode_sector0_for(
    packets: &[OutboundPlayerPacket],
    session: PlayerSession,
) -> Vec<ServerMessage> {
    let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload").unwrap();
    let mut out = Vec::new();
    for pkt in packets {
        if !matches!(
            pkt.target,
            mcrs_minecraft_engine_shared::PacketTarget::SinglePlayer(s) if s == session
        ) {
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
                out.push(decode_server(raw.data.0.0).expect("valid server message"));
            }
        }
    }
    out
}

fn request_udp_session(
    server: &mut TestServer,
    session: PlayerSession,
    nonce: u32,
) -> RadioUdpSessionMsg {
    server.send_sector0(
        session,
        &ClientMessage::RadioUdpAuthRequest(RadioUdpAuthRequestMsg {
            client_nonce: nonce,
        }),
    );
    let pkts = server.ticks_all(1);
    decode_sector0_for(&pkts, session)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::RadioUdpSession(s) => Some(s),
            _ => None,
        })
        .next_back()
        .expect("RadioUdpSession received")
}

fn latest_spectrum(
    packets: &[OutboundPlayerPacket],
    session: PlayerSession,
    device_kind: u8,
) -> Option<RadioSpectrumSnapshotMsg> {
    decode_sector0_for(packets, session)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::RadioSpectrumSnapshot(s) if s.device_kind == device_kind => Some(s),
            _ => None,
        })
        .next_back()
}

fn latest_state_sync(
    packets: &[OutboundPlayerPacket],
    session: PlayerSession,
) -> Option<RadioStateSyncMsg> {
    decode_sector0_for(packets, session)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::RadioStateSync(s) => Some(s),
            _ => None,
        })
        .next_back()
}

fn scan_results(
    packets: &[OutboundPlayerPacket],
    session: PlayerSession,
    target: u8,
) -> Vec<RadioScanResultMsg> {
    decode_sector0_for(packets, session)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::RadioScanResult(r) if r.target == target => Some(r),
            _ => None,
        })
        .collect()
}

#[test]
fn station_loader_skips_corrupt_and_zero_byte_files_and_falls_back_to_beacon() {
    let temp = TempDirGuard::new("sector0_station_loader");
    let dir_88 = temp.path().join("88.0");
    std::fs::create_dir_all(&dir_88).unwrap();
    // 0-byte mp3 + garbage ogg must be skipped cleanly with zero panic
    std::fs::write(dir_88.join("empty.mp3"), b"").unwrap();
    std::fs::write(
        dir_88.join("corrupt.ogg"),
        b"NOT_A_VALID_OGG_STREAM_0123456789",
    )
    .unwrap();

    let handle = start_radio_udp_runtime(0, temp.path().to_path_buf()).expect("runtime binds");
    let port = handle.udp_port();
    assert_ne!(port, 0);

    let status = handle.status();
    let st88 = status
        .stations
        .iter()
        .find(|s| s.freq_khz == STATION_88_KHZ)
        .expect("88.0 station always registered");
    assert_eq!(st88.stream_id, 0);
    assert_eq!(st88.track_count, 0);
    assert!(st88.using_beacon, "must fall back to BeaconGenerator");

    // Register a listener session and verify BeaconGenerator frames stream over UDP.
    let token = 0x1122_3344_5566_7788_u64;
    let entity = Entity::from_raw_u32(77).unwrap();
    handle.update_routing_snapshot(RadioRoutingSnapshot {
        players: vec![PlayerRoutingSnapshot {
            entity,
            net_id: 77,
            session_token: token,
            stream_id: 2001,
            pos: GlamDVec3::ZERO,
            alive: true,
            can_receive: true,
            handheld_present: true,
            handheld_power: true,
            handheld_freq_khz: STATION_88_KHZ,
            handheld_vol: 0.75,
            handheld_squelch: true,
            ptt_active: false,
            enclosure_mult: 1.0,
            seated_vehicle_id: None,
            overhead_voxels: 0,
            j_rx_handheld: 0.0,
            j_tx: 0.0,
        }],
        ..Default::default()
    });

    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.set_read_timeout(Some(Duration::from_millis(600)))
        .unwrap();
    let keepalive = encode_udp(&UdpAudioPacket {
        packet_kind: UdpPacketKind::KeepAlive,
        session_token: token,
        stream_id: 0,
        seq: 1,
        freq_khz: 0,
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: 0,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: 0,
        adpcm_predictor: 0,
        receiver_id: 0,
        adpcm_payload: None,
    })
    .unwrap();
    sock.send_to(&keepalive, ("127.0.0.1", port)).unwrap();

    let mut buf = [0_u8; 512];
    let mut received_beacon = None;
    for _ in 0..8 {
        if let Ok((len, _)) = sock.recv_from(&mut buf) {
            let pkt = decode_udp(&buf[..len]).expect("valid ServerRadioRx");
            if pkt.packet_kind == UdpPacketKind::ServerRadioRx && pkt.stream_id == 0 {
                received_beacon = Some(pkt);
                break;
            }
        }
    }
    let beacon_pkt = received_beacon.expect("received 88.0 beacon packet");
    assert_eq!(beacon_pkt.freq_khz, STATION_88_KHZ);
    assert_eq!(beacon_pkt.source_flags & SOURCE_FLAG_HANDHELD_VOICE, 0);

    // Now drop a valid stereo 44.1 kHz low-amplitude WAV track and hot-reload.
    write_pcm_wav_stereo_44100(&dir_88.join("tone_440.wav"), 440.0, 0.20, 1.5);
    write_pcm_wav_stereo_44100(&temp.path().join("95.5").join("alt.wav"), 660.0, 0.25, 1.0);
    let reloaded = handle.reload_blocking().expect("hot reload succeeds");
    let st88_after = reloaded
        .iter()
        .find(|s| s.freq_khz == STATION_88_KHZ)
        .expect("88.0 exists after reload");
    assert_eq!(st88_after.track_count, 1);
    assert!(!st88_after.using_beacon);
    let st95 = reloaded
        .iter()
        .find(|s| s.freq_khz == 95_500)
        .expect("95.5 station loaded");
    assert!((1..=99).contains(&st95.stream_id));
    assert_eq!(st95.track_count, 1);

    // Wait a couple of frames and confirm real track normalized toward -3 dBFS (~23197 peak) plays.
    std::thread::sleep(Duration::from_millis(120));
    while sock.recv_from(&mut buf).is_ok() {
        // drain old buffered frames before checking freshly streamed track frames
        sock.set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
    }
    sock.set_read_timeout(Some(Duration::from_millis(600)))
        .unwrap();
    let mut max_peak = 0_i32;
    for _ in 0..8 {
        if let Ok((len, _)) = sock.recv_from(&mut buf) {
            let pkt = decode_udp(&buf[..len]).unwrap();
            if let Some(payload) = pkt.adpcm_payload.as_ref() {
                let pcm =
                    decode_frame_640(payload, pkt.adpcm_predictor, pkt.adpcm_step_index).unwrap();
                for s in pcm {
                    max_peak = max_peak.max(i32::from(s).abs());
                }
            }
        }
    }
    assert!(
        max_peak > 14_000,
        "decoded normalized track should exceed quiet -12dBFS input (~23197 peak), got {max_peak}"
    );
}

#[test]
fn udp_relay_rejects_bad_token_and_rate_limits_above_35_pps_and_routes_with_opaque_stream_id() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    let grad_vid = server.spawn_vehicle(
        "bm21_grad",
        GlamDVec3::new(24.0, ground_y, 8.0),
        0.0,
        TEAM_FRIENDLY,
    );
    server.ticks_all(1);

    let (_, alice_sess) = server.join_player_facing(
        ALICE_UUID,
        "Alice",
        DVec3::new(-20.0, ground_y, 8.0),
        0.0,
        0.0,
    );
    let (_, bob_sess) =
        server.join_player_facing(BOB_UUID, "Bob", DVec3::new(26.6, ground_y, 8.0), 90.0, 0.0);
    let (_, charlie_sess) = server.join_player_facing(
        CHARLIE_UUID,
        "Charlie",
        DVec3::new(20.0, ground_y, 12.0), // <= 7 m from Bob after Bob steps out
        0.0,
        0.0,
    );
    let alice_ent = server.player_entity(alice_sess);
    let bob_ent = server.player_entity(bob_sess);
    let charlie_ent = server.player_entity(charlie_sess);
    let alice_net_id = player_network_id(alice_sess) as u32;
    let charlie_net_id = player_network_id(charlie_sess) as u32;

    // Power on Alice (47.3 MHz), Bob (47.3 MHz), Charlie (47.3 MHz, vol 0.80 > 0.35), and Grad cab (47.3 MHz).
    for sess in [alice_sess, bob_sess, charlie_sess] {
        server.send_sector0(
            sess,
            &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
                target: 0,
                vehicle_id: 0,
                power_on: true,
                freq_khz: 47_300,
                volume_01: 0.80,
                squelch_on: true,
                scan_request: false,
            }),
        );
    }
    // Bob seats in Grad temporarily to turn on cab radio, then steps out <= 16 m.
    server.send_sector0(
        bob_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: grad_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .get::<sector0_server::vehicle_plugin::VehicleOccupant>(bob_ent)
            .is_some(),
        "Bob must seat in Grad to toggle cab radio"
    );
    server.send_sector0(
        bob_sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 1,
            vehicle_id: grad_vid,
            power_on: true,
            freq_khz: 47_300,
            volume_01: 0.75,
            squelch_on: false,
            scan_request: false,
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        bob_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: grad_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(bob_ent).unwrap().translation = DVec3::new(20.0, ground_y, 8.0);
        world.get_mut::<Transform>(charlie_ent).unwrap().translation =
            DVec3::new(20.0, ground_y, 12.0);
    }
    server.send_sector0(
        alice_sess,
        &ClientMessage::RadioPttState(RadioPttStateMsg { transmitting: true }),
    );
    server.ticks_all(1);

    let alice_udp = request_udp_session(&mut server, alice_sess, 101);
    let bob_udp = request_udp_session(&mut server, bob_sess, 202);
    assert_eq!(alice_udp.udp_port, bob_udp.udp_port);
    assert_eq!(alice_udp.sample_rate_hz, AUDIO_SAMPLE_RATE_HZ);
    assert_eq!(alice_udp.frame_ms, AUDIO_FRAME_MS);
    let udp_port = alice_udp.udp_port;

    let alice_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let bob_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    bob_sock
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();

    // Bob binds address via KeepAlive (freq_khz == 0 must be accepted).
    let bob_ka = encode_udp(&UdpAudioPacket {
        packet_kind: UdpPacketKind::KeepAlive,
        session_token: bob_udp.session_token,
        stream_id: 0,
        seq: 1,
        freq_khz: 0,
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: 0,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: 0,
        adpcm_predictor: 0,
        receiver_id: 0,
        adpcm_payload: None,
    })
    .unwrap();
    bob_sock.send_to(&bob_ka, ("127.0.0.1", udp_port)).unwrap();
    std::thread::sleep(Duration::from_millis(50));

    let mut enc = ImaAdpcmState::default();
    let pcm = [1200_i16; AUDIO_FRAME_SAMPLES];
    let (payload, pred, step) = encode_frame_640(&pcm, &mut enc);

    // 1) Bad session token must be silently dropped.
    let bad_pkt = encode_udp(&UdpAudioPacket {
        packet_kind: UdpPacketKind::ClientVoiceTx,
        session_token: alice_udp.session_token ^ 0xCAFE_BABE_1234_5678,
        stream_id: alice_net_id,
        seq: 1,
        freq_khz: 47_300,
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: SOURCE_FLAG_HANDHELD_VOICE | SOURCE_FLAG_PTT_START_EDGE,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: step,
        adpcm_predictor: pred,
        receiver_id: 0,
        adpcm_payload: Some(payload),
    })
    .unwrap();
    alice_sock
        .send_to(&bad_pkt, ("127.0.0.1", udp_port))
        .unwrap();

    let mut buf = [0_u8; 512];
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        bob_sock.recv_from(&mut buf).is_err(),
        "bad session_token must be dropped and never relayed"
    );

    // 2) Valid ClientVoiceTx routes to OwnHandheld(0,0), VehicleCab(1,grad_vid), PeerHandheld(2,charlie_net_id)
    //    with opaque stream_id >= 1000 (!= entity/net ID) and server-authoritative freq_khz.
    let good_pkt = encode_udp(&UdpAudioPacket {
        packet_kind: UdpPacketKind::ClientVoiceTx,
        session_token: alice_udp.session_token,
        stream_id: alice_net_id, // server MUST ignore client stream_id
        seq: 2,
        freq_khz: 88_000, // server MUST override with Alice's authoritative 47_300
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: SOURCE_FLAG_HANDHELD_VOICE | SOURCE_FLAG_PTT_START_EDGE,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: step,
        adpcm_predictor: pred,
        receiver_id: 0,
        adpcm_payload: Some(payload),
    })
    .unwrap();
    alice_sock
        .send_to(&good_pkt, ("127.0.0.1", udp_port))
        .unwrap();

    let mut routes: HashSet<(u8, u32)> = HashSet::new();
    let deadline = Instant::now() + Duration::from_millis(400);
    while Instant::now() < deadline && routes.len() < 3 {
        if let Ok((len, _)) = bob_sock.recv_from(&mut buf) {
            let rx = decode_udp(&buf[..len]).expect("valid ServerRadioRx");
            assert_eq!(rx.packet_kind, UdpPacketKind::ServerRadioRx);
            assert!(rx.stream_id >= 1000, "stream_id must be >= 1000");
            assert_ne!(
                rx.stream_id, alice_net_id,
                "stream_id must NEVER equal speaker net_id"
            );
            assert_ne!(
                rx.stream_id,
                alice_ent.index_u32(),
                "stream_id must NEVER equal raw Entity index"
            );
            assert_eq!(rx.freq_khz, 47_300);
            assert_ne!(rx.source_flags & SOURCE_FLAG_HANDHELD_VOICE, 0);
            routes.insert((rx.receiver_kind as u8, rx.receiver_id));
        }
    }
    assert!(
        routes.contains(&(0, 0)),
        "missing OwnHandheld route: {routes:?}"
    );
    assert!(
        routes.contains(&(1, grad_vid)),
        "missing VehicleCab route for nearby Grad: {routes:?}"
    );
    assert!(
        routes.contains(&(2, charlie_net_id)),
        "missing PeerHandheld route for nearby Charlie: {routes:?}"
    );

    // Standing beside Bob and the powered cab must not loop the sender's own
    // voice back through their speakers. Bob must continue receiving her.
    server
        .dim_world()
        .get_mut::<Transform>(alice_ent)
        .unwrap()
        .translation = DVec3::new(18.0, ground_y, 8.0);
    server.ticks_all(2);
    alice_sock
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let mut speech = decode_udp(&good_pkt).unwrap();
    speech.seq += 1;
    alice_sock
        .send_to(&encode_udp(&speech).unwrap(), ("127.0.0.1", udp_port))
        .unwrap();
    let (len, _) = bob_sock
        .recv_from(&mut buf)
        .expect("nearby listener still receives voice");
    let rx = decode_udp(&buf[..len]).unwrap();
    assert_eq!(rx.session_token, bob_udp.session_token);
    assert_ne!(rx.source_flags & SOURCE_FLAG_HANDHELD_VOICE, 0);
    assert!(
        matches!(alice_sock.recv_from(&mut buf), Err(err)
            if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)),
        "sender must not hear their own voice via peer or cab"
    );

    // 3) Burst 60 packets (> 35 pkt/s) -> server rate-limits cleanly above 35 pkt/s.
    std::thread::sleep(Duration::from_millis(1050)); // fresh 1s window
    while bob_sock.recv_from(&mut buf).is_ok() {
        bob_sock
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
    }
    bob_sock
        .set_read_timeout(Some(Duration::from_millis(120)))
        .unwrap();

    for seq in 10..70_u32 {
        let burst = encode_udp(&UdpAudioPacket {
            packet_kind: UdpPacketKind::ClientVoiceTx,
            session_token: alice_udp.session_token,
            stream_id: 0,
            seq,
            freq_khz: 47_300,
            signal_q_u8: 0,
            detune_u8: 0,
            jammer_u8: 0,
            source_flags: SOURCE_FLAG_HANDHELD_VOICE,
            receiver_kind: ReceiverKind::OwnHandheld,
            adpcm_step_index: step,
            adpcm_predictor: pred,
            receiver_id: 0,
            adpcm_payload: Some(payload),
        })
        .unwrap();
        alice_sock.send_to(&burst, ("127.0.0.1", udp_port)).unwrap();
    }

    let mut own_handheld_count = 0_usize;
    let burst_deadline = Instant::now() + Duration::from_millis(450);
    while Instant::now() < burst_deadline {
        if let Ok((len, _)) = bob_sock.recv_from(&mut buf)
            && let Ok(rx) = decode_udp(&buf[..len])
            && rx.receiver_kind == ReceiverKind::OwnHandheld
        {
            own_handheld_count += 1;
        }
    }
    assert!(
        (1..=35).contains(&own_handheld_count),
        "rate limiter must relay <= 35 frames per second from 60-frame burst, got {own_handheld_count}"
    );
}

#[test]
fn handheld_spectrum_snapshot_always_has_empty_peaks_while_cab_and_ew_see_test_tx_peak() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    let grad_vid = server.spawn_vehicle(
        "bm21_grad",
        GlamDVec3::new(24.0, ground_y, 8.0),
        0.0,
        TEAM_FRIENDLY,
    );
    server.ticks_all(1);

    // Operator starts at (24.0, ground_y, -242.0) to drop `/s0 radio test_tx 47.3`, then moves back next to Grad.
    let (_, op_sess) = server.join_player_facing(
        ALICE_UUID,
        "Alice",
        DVec3::new(24.0, ground_y, -242.0),
        90.0,
        0.0,
    );
    let op_ent = server.player_entity(op_sess);
    server.send_command(op_sess, "s0 radio test_tx 47.3");
    server.ticks_all(1);

    // Move operator next to Grad at (26.6, ground_y, 8.0) facing Grad, power on handheld at 47.3, give + select jammer in RF mode.
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(op_ent).unwrap().translation = DVec3::new(26.6, ground_y, 8.0);
    }
    server.send_sector0(
        op_sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 0,
            vehicle_id: 0,
            power_on: true,
            freq_khz: 47_300,
            volume_01: 0.75,
            squelch_on: true,
            scan_request: false,
        }),
    );
    assert!(server.give_item(op_ent, ITEM_ID_EW_JAMMER_DOME, Some(1), false));
    server.select_slot(op_ent, 1);
    server.send_sector0(
        op_sess,
        &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: 0,
            active: false,
            jam_mode: 1, // RadioNarrow
            center_freq_khz: STATION_88_KHZ,
            bandwidth_khz: 500,
        }),
    );

    // Unseated holding RF jammer + handheld ON -> check device_kind 0 (empty peaks!) and 2 (has peaks!).
    let pkts_unseated = server.ticks_all(3);
    let hh_snap = latest_spectrum(&pkts_unseated, op_sess, 0).expect("handheld snapshot");
    assert!(
        hh_snap.peaks.is_empty(),
        "ANTI-CHEAT: handheld device_kind=0 must ALWAYS have empty peaks"
    );
    assert!(hh_snap.signal_q > 0.25);
    assert_eq!(hh_snap.rx_kind, 2);

    let ew_snap = latest_spectrum(&pkts_unseated, op_sess, 2).expect("jammer RF snapshot");
    assert!(
        ew_snap
            .peaks
            .iter()
            .any(|p| p.freq_khz == 47_300 && p.kind == 2),
        "RF jammer must see 47.3 test_tx peak: {:?}",
        ew_snap.peaks
    );
    assert!(
        ew_snap
            .peaks
            .iter()
            .any(|p| p.freq_khz == STATION_88_KHZ && p.kind == 1),
        "RF jammer must see 88.0 station peak: {:?}",
        ew_snap.peaks
    );

    // Switch off jammer slot so boarding is allowed, enter Grad, power on cab radio at 47.3 MHz.
    server.select_slot(op_ent, 0);
    server.send_sector0(
        op_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: grad_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        op_sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 1,
            vehicle_id: grad_vid,
            power_on: true,
            freq_khz: 47_300,
            volume_01: 0.75,
            squelch_on: false,
            scan_request: false,
        }),
    );
    let pkts_cab = server.ticks_all(3);
    let cab_open = latest_spectrum(&pkts_cab, op_sess, 1).expect("cab radio snapshot");
    let cab_peak_open = cab_open
        .peaks
        .iter()
        .find(|p| p.freq_khz == 47_300 && p.kind == 2)
        .expect("cab radio must see 47.3 test_tx peak")
        .strength_u8;
    assert!(
        latest_spectrum(&pkts_cab, op_sess, 0).is_some_and(|s| s.peaks.is_empty()),
        "handheld peaks must stay empty even inside vehicle"
    );

    // Build a 12-block thick stone wall between Grad (x=24, z=8) and test_tx (x=24, z=-242) -> occlusion attenuates signal.
    server.place_stone_wall(
        18..=30,
        GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 6),
        -30..=-19,
    );
    let pkts_wall = server.ticks_all(3);
    let cab_wall = latest_spectrum(&pkts_wall, op_sess, 1).expect("cab snapshot after wall");
    let cab_peak_wall = cab_wall
        .peaks
        .iter()
        .find(|p| p.freq_khz == 47_300 && p.kind == 2)
        .map_or(0, |p| p.strength_u8);
    assert!(
        cab_peak_wall < cab_peak_open / 2,
        "12-block stone wall must heavily attenuate test_tx signal ({cab_peak_open} -> {cab_peak_wall})"
    );

    // Exit Grad, mount jammer or activate carried RadioNarrow at 88.0, and verify 88.0 is jammed!
    server.send_sector0(
        op_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: grad_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    server.select_slot(op_ent, 1);
    server.send_sector0(
        op_sess,
        &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: 0,
            active: true,
            jam_mode: 1, // RadioNarrow
            center_freq_khz: STATION_88_KHZ,
            bandwidth_khz: 500,
        }),
    );
    server.send_sector0(
        op_sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 0,
            vehicle_id: 0,
            power_on: true,
            freq_khz: STATION_88_KHZ,
            volume_01: 0.75,
            squelch_on: true,
            scan_request: false,
        }),
    );
    let pkts_jam = server.ticks_all(3);
    let hh_jammed = latest_spectrum(&pkts_jam, op_sess, 0).expect("handheld snapshot when jammed");
    assert!(hh_jammed.peaks.is_empty(), "handheld peaks must stay empty");
    assert!(
        hh_jammed.jammer_01 >= 0.75,
        "RadioNarrow at 88.0 must strongly jam 88.0, got jammer_01={}",
        hh_jammed.jammer_01
    );
    assert!(
        hh_jammed.signal_q <= 0.20,
        "station 88.0 signal_q must collapse under jammer, got {}",
        hh_jammed.signal_q
    );
    assert!(
        hh_jammed
            .jammed_bands
            .iter()
            .any(|b| b.center_khz == STATION_88_KHZ && b.half_bw_khz == 500)
    );
}

#[test]
fn scan_steps_at_4_mhz_per_sec_and_locks_on_active_carrier() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, sess) = server.join_player_facing(
        ALICE_UUID,
        "Alice",
        DVec3::new(0.0, ground_y, 8.0),
        0.0,
        0.0,
    );

    // Start at 87.0 MHz and request SCAN (at 4.0 MHz/s = 200 kHz per 50 ms tick -> 88.0 in 5 ticks).
    server.send_sector0(
        sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 0,
            vehicle_id: 0,
            power_on: true,
            freq_khz: 87_000,
            volume_01: 0.75,
            squelch_on: true,
            scan_request: true,
        }),
    );

    let t1 = scan_results(&server.ticks_all(1), sess, 0);
    assert_eq!(
        t1.last().map(|r| (r.state, r.current_freq_khz)),
        Some((0, 87_200)),
        "after 50 ms at 4.0 MHz/s, scan must reach 87.2 MHz (Stepping)"
    );

    let t3 = scan_results(&server.ticks_all(2), sess, 0);
    assert_eq!(
        t3.last().map(|r| (r.state, r.current_freq_khz)),
        Some((0, 87_600)),
        "after 150 ms at 4.0 MHz/s, scan must reach 87.6 MHz (Stepping)"
    );

    let t5_pkts = server.ticks_all(2);
    let t5 = scan_results(&t5_pkts, sess, 0);
    assert_eq!(
        t5.last().map(|r| (r.state, r.current_freq_khz)),
        Some((1, STATION_88_KHZ)),
        "after 250 ms at 4.0 MHz/s, scan must lock on 88.0 MHz"
    );

    let sync = latest_state_sync(&t5_pkts, sess).expect("RadioStateSync emitted on lock");
    assert_eq!(sync.handheld_freq_khz, STATION_88_KHZ);
    assert!(!sync.handheld_scanning);

    // Also verify wrap-around 108_000 -> 30_000 and manual tune cancellation.
    server.send_sector0(
        sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 0,
            vehicle_id: 0,
            power_on: true,
            freq_khz: 107_900,
            volume_01: 0.75,
            squelch_on: true,
            scan_request: true,
        }),
    );
    let wrap_res = scan_results(&server.ticks_all(1), sess, 0);
    assert_eq!(
        wrap_res.last().map(|r| (r.state, r.current_freq_khz)),
        Some((0, 30_000)),
        "scan stepping past 108.0 MHz must wrap cleanly to 30.0 MHz"
    );

    // Manual tune cancels scan cleanly.
    server.send_sector0(
        sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 0,
            vehicle_id: 0,
            power_on: true,
            freq_khz: 45_000,
            volume_01: 0.75,
            squelch_on: true,
            scan_request: false,
        }),
    );
    let cancel_res = scan_results(&server.ticks_all(1), sess, 0);
    assert_eq!(
        cancel_res.last().map(|r| (r.state, r.current_freq_khz)),
        Some((2, 45_000))
    );
}

#[test]
fn disconnect_or_death_immediately_halts_ptt_and_revokes_udp_session() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    let (_, alice_sess) = server.join_player_facing(
        ALICE_UUID,
        "Alice",
        DVec3::new(0.0, ground_y, 8.0),
        0.0,
        0.0,
    );
    let (_, bob_sess) =
        server.join_player_facing(BOB_UUID, "Bob", DVec3::new(10.0, ground_y, 8.0), 0.0, 0.0);
    let alice_ent = server.player_entity(alice_sess);
    let alice_net_id = player_network_id(alice_sess) as u32;

    for sess in [alice_sess, bob_sess] {
        server.send_sector0(
            sess,
            &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
                target: 0,
                vehicle_id: 0,
                power_on: true,
                freq_khz: 47_300,
                volume_01: 0.75,
                squelch_on: true,
                scan_request: false,
            }),
        );
    }
    server.send_sector0(
        alice_sess,
        &ClientMessage::RadioPttState(RadioPttStateMsg { transmitting: true }),
    );
    let pkts_on = server.ticks_all(1);
    assert!(
        latest_state_sync(&pkts_on, alice_sess).is_some_and(|s| s.handheld_tx),
        "Alice must be transmitting before death"
    );
    assert!(
        latest_state_sync(&pkts_on, bob_sess).is_some_and(|s| s
            .active_peers_tx
            .iter()
            .any(|p| p.entity_id == alice_net_id && p.tx_active)),
        "Bob must see Alice transmitting"
    );

    let alice_udp = request_udp_session(&mut server, alice_sess, 1);
    let bob_udp = request_udp_session(&mut server, bob_sess, 2);
    let udp_port = alice_udp.udp_port;
    let alice_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let bob_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    bob_sock
        .set_read_timeout(Some(Duration::from_millis(120)))
        .unwrap();
    let bob_ka = encode_udp(&UdpAudioPacket {
        packet_kind: UdpPacketKind::KeepAlive,
        session_token: bob_udp.session_token,
        stream_id: 0,
        seq: 1,
        freq_khz: 0,
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: 0,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: 0,
        adpcm_predictor: 0,
        receiver_id: 0,
        adpcm_payload: None,
    })
    .unwrap();
    bob_sock.send_to(&bob_ka, ("127.0.0.1", udp_port)).unwrap();
    std::thread::sleep(Duration::from_millis(40));

    // Down Alice first -> immediately halts PTT, then revive & kill Alice -> revokes UDP session.
    server
        .dim_world()
        .write_message(PlayerMedicalDamageEvent::simple(
            alice_ent,
            BodyZone::Thorax,
            85.0,
            sector0_medical::DamageCause::Ballistic,
            [0.0; 3],
        ));
    let pkts_downed = server.ticks_all(2);
    assert!(
        matches!(
            server
                .dim_world()
                .get::<PlayerMedical>(alice_ent)
                .map(|m| m.0.life_state),
            Some(LifeState::Downed { .. })
        ),
        "Alice must be Downed after thorax trauma"
    );
    assert!(
        latest_state_sync(&pkts_downed, alice_sess).is_some_and(|s| !s.handheld_tx),
        "Downed player handheld_tx must immediately become false"
    );

    // Kill Alice -> immediately halts PTT & revokes Alice's UDP session token.
    server
        .dim_world()
        .write_message(PlayerMedicalDamageEvent::simple(
            alice_ent,
            BodyZone::Head,
            250.0,
            sector0_medical::DamageCause::Ballistic,
            [0.0; 3],
        ));
    let pkts_dead = server.ticks_all(2);
    assert_eq!(
        server
            .dim_world()
            .get::<PlayerMedical>(alice_ent)
            .map(|m| m.0.life_state),
        Some(LifeState::Dead)
    );
    assert!(
        latest_state_sync(&pkts_dead, alice_sess).is_none_or(|s| !s.handheld_tx)
            && server
                .dim_world()
                .resource::<RadioServerState>()
                .player_state(alice_ent)
                .is_some_and(|p| !p.ptt_active && p.udp_session_token.is_none()),
        "Dead player handheld_tx must remain false and UDP session token must be revoked"
    );
    assert!(
        !latest_state_sync(&pkts_dead, bob_sess).is_some_and(|s| {
            s.active_peers_tx
                .iter()
                .any(|p| p.entity_id == alice_net_id && p.tx_active)
        }),
        "Peers must no longer see dead Alice as transmitting"
    );

    let mut enc = ImaAdpcmState::default();
    let (payload, pred, step) = encode_frame_640(&[900_i16; AUDIO_FRAME_SAMPLES], &mut enc);
    let dead_voice = encode_udp(&UdpAudioPacket {
        packet_kind: UdpPacketKind::ClientVoiceTx,
        session_token: alice_udp.session_token,
        stream_id: 0,
        seq: 1,
        freq_khz: 47_300,
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: SOURCE_FLAG_HANDHELD_VOICE,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: step,
        adpcm_predictor: pred,
        receiver_id: 0,
        adpcm_payload: Some(payload),
    })
    .unwrap();
    alice_sock
        .send_to(&dead_voice, ("127.0.0.1", udp_port))
        .unwrap();
    let mut buf = [0_u8; 512];
    assert!(
        bob_sock.recv_from(&mut buf).is_err(),
        "revoked UDP session after death must not relay audio"
    );

    // Join Charlie, start PTT, authenticate UDP, then disconnect Charlie -> halts PTT & revokes token.
    let (_, charlie_sess) = server.join_player_facing(
        CHARLIE_UUID,
        "Charlie",
        DVec3::new(6.0, ground_y, 8.0),
        0.0,
        0.0,
    );
    let charlie_ent = server.player_entity(charlie_sess);
    let charlie_net_id = player_network_id(charlie_sess) as u32;
    server.send_sector0(
        charlie_sess,
        &ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 0,
            vehicle_id: 0,
            power_on: true,
            freq_khz: 47_300,
            volume_01: 0.75,
            squelch_on: true,
            scan_request: false,
        }),
    );
    server.send_sector0(
        charlie_sess,
        &ClientMessage::RadioPttState(RadioPttStateMsg { transmitting: true }),
    );
    server.ticks_all(1);
    let charlie_udp = request_udp_session(&mut server, charlie_sess, 3);

    // Despawn/disconnect Charlie from dimension world.
    server.dim_world().despawn(charlie_ent);
    let pkts_disc = server.ticks_all(2);
    assert!(
        !latest_state_sync(&pkts_disc, bob_sess).is_some_and(|s| {
            s.active_peers_tx
                .iter()
                .any(|p| p.entity_id == charlie_net_id && p.tx_active)
        }),
        "Disconnected player must immediately stop appearing as transmitting"
    );
    let disc_voice = encode_udp(&UdpAudioPacket {
        packet_kind: UdpPacketKind::ClientVoiceTx,
        session_token: charlie_udp.session_token,
        stream_id: 0,
        seq: 1,
        freq_khz: 47_300,
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: SOURCE_FLAG_HANDHELD_VOICE,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: step,
        adpcm_predictor: pred,
        receiver_id: 0,
        adpcm_payload: Some(payload),
    })
    .unwrap();
    alice_sock
        .send_to(&disc_voice, ("127.0.0.1", udp_port))
        .unwrap();
    assert!(
        bob_sock.recv_from(&mut buf).is_err(),
        "revoked UDP session after disconnect must not relay audio"
    );
}

#[test]
fn s0_radio_commands_reload_give_test_tx_and_status() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = server.join_player_facing(
        ALICE_UUID,
        "Alice",
        DVec3::new(24.0, ground_y, 8.0),
        0.0,
        0.0,
    );
    let op_ent = server.player_entity(op_sess);

    // 1) `/s0 radio give jammer` and `/s0 radio give radio`
    assert!(!server.has_equipment(op_ent, ITEM_ID_EW_JAMMER_DOME));
    server.send_command(op_sess, "s0 radio give jammer");
    server.ticks_all(1);
    assert!(server.has_equipment(op_ent, ITEM_ID_EW_JAMMER_DOME));

    server.send_command(op_sess, "s0 radio give radio");
    server.ticks_all(1);
    assert!(server.has_equipment(
        op_ent,
        sector0_server::equipment_items::ITEM_ID_TACTICAL_RADIO
    ));

    // 2) `/s0 radio test_tx 47.3` & `/s0 radio test_tx 47.3 stop`
    server.send_command(op_sess, "s0 radio test_tx 47.3");
    server.ticks_all(1);
    assert_eq!(
        server
            .dim_world()
            .resource::<RadioServerState>()
            .active_test_tx(),
        vec![(47_300, GlamDVec3::new(24.0, ground_y + 1.5, 8.0))]
    );

    server.send_command(op_sess, "s0 radio test_tx 47.3 stop");
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .resource::<RadioServerState>()
            .active_test_tx()
            .is_empty()
    );

    // 3) `/s0 radio reload` picks up newly added WAV file & `/s0 radio status` runs cleanly
    let wav_path = server
        ._stations_dir
        .path()
        .join("88.0")
        .join("cmd_test.wav");
    write_pcm_wav_stereo_44100(&wav_path, 520.0, 0.3, 0.5);
    server.send_command(op_sess, "s0 radio reload");
    server.send_command(op_sess, "s0 radio status");
    server.ticks_all(1);

    let st88 = server
        .dim_world()
        .resource::<RadioServerState>()
        .udp_handle()
        .unwrap()
        .status()
        .stations
        .into_iter()
        .find(|s| s.freq_khz == STATION_88_KHZ)
        .unwrap();
    assert_eq!(st88.track_count, 1);
}

#[test]
fn reload_blocking_succeeds_inside_entered_tokio_runtime() {
    let temp = TempDirGuard::new("sector0_reload_in_tokio");
    let dir_88 = temp.path().join("88.0");
    std::fs::create_dir_all(&dir_88).unwrap();

    let handle = start_radio_udp_runtime(0, temp.path().to_path_buf()).expect("runtime binds");
    for i in 0..4 {
        write_pcm_wav_stereo_44100(
            &dir_88.join(format!("tone_in_rt_{i}.wav")),
            440.0 + i as f32 * 55.0,
            0.35,
            2.0,
        );
    }

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime builds");
    {
        let _guard = rt.enter();
        let stations = handle
            .reload_blocking()
            .expect("reload_blocking must succeed inside an entered Tokio runtime");
        let st88 = stations
            .iter()
            .find(|s| s.freq_khz == STATION_88_KHZ)
            .expect("88.0 station registered");
        assert_eq!(st88.track_count, 4);
        assert!(!st88.using_beacon);
    }
    rt.block_on(async {
        let stations = handle
            .reload_blocking()
            .expect("reload_blocking must succeed even when called from async Tokio context");
        let st88 = stations
            .iter()
            .find(|s| s.freq_khz == STATION_88_KHZ)
            .expect("88.0 station registered");
        assert_eq!(st88.track_count, 4);
        assert!(!st88.using_beacon);
    });
}

#[test]
fn udp_auth_request_before_first_simulation_tick_emits_exactly_one_session() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let session = server
        .app
        .world_mut()
        .resource_mut::<PlayerSessionCounter>()
        .next();
    let anchor = server
        .app
        .world_mut()
        .spawn((
            GameProfile {
                id: ALICE_UUID,
                username: "Alice".into(),
                properties: Vec::new(),
            },
            SessionBundle::placed(
                session,
                SessionPlacement::new(Place::Joining(server.dim), 0),
            ),
        ))
        .id();
    server.app.world_mut().spawn(HostAnchorRef(anchor));
    let snapshot = PersistedSnapshot::joining_player(
        ALICE_UUID,
        "Alice".into(),
        DVec3::new(0.0, ground_y, 8.0),
        Vec2::new(0.0, 0.0),
        None,
    );
    let sent = server
        .app
        .world_mut()
        .resource_mut::<DimInputs>()
        .send_control(
            server.dim,
            ToDim::Spawn(InboundPlayerSpawn {
                session,
                snapshot,
                dimensions: Vec::new().into(),
            }),
        );
    assert!(sent);

    // Queue RadioUdpAuthRequest BEFORE running any ticks so process_radio_client_packets handles it
    // while the player is not yet in RadioServerState.
    server.send_sector0(
        session,
        &ClientMessage::RadioUdpAuthRequest(RadioUdpAuthRequestMsg { client_nonce: 99 }),
    );
    let pkts = server.ticks_all(2);
    let udp_sessions: Vec<RadioUdpSessionMsg> = decode_sector0_for(&pkts, session)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::RadioUdpSession(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(
        udp_sessions.len(),
        1,
        "initial RadioUdpAuthRequest before first sim tick must emit exactly 1 RadioUdpSession, got {:?}",
        udp_sessions
    );
    let alice_ent = server.player_entity(session);
    assert_eq!(
        server
            .dim_world()
            .resource::<RadioServerState>()
            .player_state(alice_ent)
            .and_then(|p| p.udp_session_token),
        Some(udp_sessions[0].session_token),
        "stored UDP session token must match the single emitted RadioUdpSession"
    );
}
