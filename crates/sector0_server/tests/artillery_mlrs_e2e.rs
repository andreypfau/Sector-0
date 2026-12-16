#![recursion_limit = "256"]

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;

use bevy_app::{App, TaskPoolOptions, TaskPoolPlugin};
use bevy_asset::AssetPlugin;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::Messages;
use bevy_ecs::prelude::With;
use bevy_ecs::world::World;
use bevy_math::{DVec3, Vec2};
use bevy_state::app::{AppExtStates, StatesPlugin};
use bevy_state::prelude::NextState;
use bevy_time::{Fixed, Time, TimePlugin};
use bytes::Bytes;
use flate2::read::ZlibDecoder;
use mcrs_minecraft_assets::AppState;
use mcrs_minecraft_assets::packs::{PackLayering, PackRoots, register_pack_sources};
use mcrs_minecraft_block::definition::{Blocks, build_block_definitions};
use mcrs_minecraft_chunk::ColumnHeights;
use mcrs_minecraft_command_engine::CommandPlugin;
use mcrs_minecraft_command_vanilla::{VanillaCommands, VanillaCommandsPlugin};
use mcrs_minecraft_datapack::{
    AvailablePack, Features, PackFiles, PackSelection, VANILLA_PACK, pack_stack,
};
use mcrs_minecraft_dimension::Dimension as DimKey;
use mcrs_minecraft_dimension_environment::dimension_type::DimensionTypeFile;
use mcrs_minecraft_engine::drain_dim_spawn_queue;
use mcrs_minecraft_engine_edge::{
    Answers, DimInputs, DimInputsPlugin, HostAnchorRef, SessionBundle, deliver_answers,
};
use mcrs_minecraft_engine_host::{
    DimCells, DimCellsPlugin, DimSubAppHandle, JoinPlaced, JoinRequested, ToDim,
};
use mcrs_minecraft_engine_player::{PersistedSnapshotExt, PlayerPersistencePlugin};
use mcrs_minecraft_engine_registries::install_registries;
use mcrs_minecraft_engine_server::Placement;
use mcrs_minecraft_engine_shared::{
    DefaultOpLevel, GameProfile, InboundPlayerDespawn, InboundPlayerPacket, InboundPlayerSpawn,
    OpList, OpListEntry, OutboundPlayerAttached, OutboundPlayerPacket, PacketPayload,
    PersistedSnapshot, PlayerOpLevel,
};
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
use mcrs_minecraft_engine_world::session::{
    Owner, Place, PlayerSession, PlayerSessionCounter, SessionPlacement,
};
use mcrs_minecraft_engine_world::world::dimension::{Dimension as WorldDim, DimensionTypeConfig};
use mcrs_minecraft_engine_world::world::storage::column::{
    ColumnIndex, ColumnPos, ColumnSections, ColumnSlot,
};
use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
use mcrs_minecraft_engine_world::world::storage::section_stage::SectionStage;
use mcrs_minecraft_engine_world::world::sub_app::{
    DimDespawnQueue, DimSpawnQueue, DimSpawnRequest,
};
use mcrs_minecraft_engine_world::world_placement::WorldPlacement;
use mcrs_minecraft_heightmap::{
    MotionHeightmap, NoLeavesHeightmap, SolidHeightmap, SurfaceHeightmap,
};
use mcrs_minecraft_item::{ItemDefinitions, Items};
use mcrs_minecraft_network::metrics::PacketDispatcher;
use mcrs_minecraft_network::{ConnectionState, Instant};
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::uuid::Uuid;
use mcrs_minecraft_protocol::{Bounded, Decode, Encode, Packet, RawBytes, VarInt};
use mcrs_minecraft_protocol_game::serverbound::{
    ServerboundChatCommand, ServerboundCustomPayload, ServerboundPlayerLoaded,
};
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_registries::{Declaration, Registries, Resolver};
use mcrs_minecraft_resource::{ResourceKeyBuf, ResourceLocation, rl};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId, LocalPos, SectionPos};

use sector0_ballistics::{CANONICAL_DT_S, ProjectileState, step_guided_projectile};
use sector0_protocol::messages::{
    BLAST_SOURCE_BACKBLAST, BLAST_SOURCE_CANNON_MUZZLE, BLAST_SOURCE_EXPLOSION, ClientMessage,
    CrewVoiceKind, DeployToggleMsg, EXT_FLAG_CAB_HAZARD, EXT_FLAG_DEPLOYED, EXT_FLAG_DEPLOYING,
    EXT_FLAG_MRSI_ACTIVE, EXT_FLAG_POD_RELOADING, EXT_FLAG_SALVO_ACTIVE, IndirectAimRequestMsg,
    IndirectFireOrderMsg, LrfPingMsg, ManualQuadrantInputMsg, MapTileRequestEntry,
    MapTilesRequestMsg, OpticMode, SeatActionKind, SeatActionMsg, ServerMessage,
    SpotTargetRequestMsg, VehicleCueKind, VehicleInputMsg, VehicleStateMsg,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_server::Sector0ServerPlugin;
use sector0_server::ballistics_plugin::PendingProjectileSpawn;
use sector0_server::indirect_fire::{
    MODE_MLRS_AREA, MODE_MLRS_MULTI_TARGET, MODE_SPG_MRSI, MODE_SPG_POINT, ORDER_CANCEL,
    ORDER_EXECUTE, ORDER_RELOAD_POD,
};
use sector0_server::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY};
use sector0_server::map_atlas::TILE_RAW_BYTES;
use sector0_server::proving_ground::{
    GROUND_SURFACE_Y, ProvingGroundState, SUPPLY_PAD_POS, SupplyZones, TARGET_ABRAMS_SPAWN,
};
use sector0_server::vehicle_plugin::{SmokeClouds, Vehicle, VehicleCatalog, VehicleIndex};

const OPERATOR_UUID: Uuid = Uuid::from_u128(0x000A_11CE_0001);

fn build_test_blocks() -> Blocks {
    let names = [
        "minecraft:air",
        "minecraft:bedrock",
        "minecraft:stone",
        "minecraft:grass_block",
        "minecraft:dirt",
        "minecraft:oak_fence",
        "minecraft:bricks",
        "minecraft:iron_block",
        "minecraft:oak_planks",
        "minecraft:barrel",
        "minecraft:sand",
        "minecraft:mud",
    ];
    let mut files = Vec::new();
    for (id, name) in names.iter().enumerate() {
        let collision = if *name == "minecraft:air" {
            "[]"
        } else {
            "true"
        };
        let occlusion = if *name == "minecraft:air" {
            "[]"
        } else {
            "true"
        };
        let resistance = if *name == "minecraft:bedrock" {
            3_600_000.0
        } else {
            6.0
        };
        let replaceable = if *name == "minecraft:air" {
            r#""minecraft:replaceable": {},"#
        } else {
            ""
        };
        let json = format!(
            r##"{{
              "format_version": "1.21.130",
              "minecraft:block": {{
                "description": {{
                  "identifier": "{name}",
                  "protocol_id": {id},
                  "base_state_id": {id},
                  "default_state_id": {id}
                }},
                "components": {{
                  "minecraft:light_emission": 0,
                  "minecraft:light_dampening": 15,
                  "minecraft:friction": 0.6,
                  "minecraft:map_color": "#707070",
                  "minecraft:collision_box": {collision},
                  "minecraft:selection_box": {collision},
                  "minecraft:destructible_by_explosion": {{ "explosion_resistance": {resistance} }},
                  "minecraft:redstone_conductivity": {{ "redstone_conductor": false }},
                  "minecraft:movable": {{ "movement_type": "push_pull" }},
                  "minecraft:instrument_sound": {{ "down": "harp" }},
                  {replaceable}
                  "minecraft:destructible_by_mining": true,
                  "mcrs:use_shape_for_light_occlusion": false,
                  "mcrs:occlusion_shape": {occlusion},
                  "mcrs:emissive_rendering": false
                }},
                "permutations": []
              }}
            }}"##
        );
        files.push((format!("{name}.json"), json.into_bytes()));
    }
    let (defs, _) = build_block_definitions(&names, files).expect("test block definitions build");
    Blocks(Arc::new(defs))
}

fn build_test_registries() -> Registries {
    let declarations = vec![
        Declaration::fixed(rl!("minecraft:block").into(), vec![]),
        Declaration::fixed(rl!("minecraft:timeline").into(), vec![]),
        Declaration::fixed(rl!("minecraft:world_clock").into(), vec![]),
        Declaration::data::<DimensionTypeFile>().into(),
    ];
    let selected = pack_stack(
        &PackSelection::default(),
        &[AvailablePack::vanilla()],
        &Features::default(),
        true,
    );
    let mut files = PackFiles::default();
    files.insert(
        VANILLA_PACK,
        "data/minecraft/tags/block/infiniburn_overworld.json",
        br#"{"values": []}"#,
    );
    files.insert(
        VANILLA_PACK,
        "data/minecraft/dimension_type/overworld.json",
        br##"{
          "has_skylight": true,
          "has_ceiling": false,
          "has_ender_dragon_fight": false,
          "coordinate_scale": 1.0,
          "min_y": -64,
          "height": 384,
          "logical_height": 384,
          "infiniburn": "#minecraft:infiniburn_overworld",
          "ambient_light": 0.0,
          "monster_spawn_block_light_limit": 0,
          "monster_spawn_light_level": 7,
          "timelines": []
        }"##,
    );
    let (registries, _) = Registries::load(declarations, Arc::new(selected.stack), files)
        .expect("minimal test registries load");
    registries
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

        let blocks = build_test_blocks();
        let registries = build_test_registries();
        let items = Items(Arc::new(ItemDefinitions::default()));
        install_registries(app.world_mut(), registries.clone(), blocks, items);

        app.add_plugins(CommandPlugin::<VanillaCommands>::new());
        app.add_plugins(VanillaCommandsPlugin);
        app.add_plugins(Sector0ServerPlugin);

        app.insert_resource(OpList::new([OpListEntry {
            uuid: OPERATOR_UUID,
            name: "Operator".into(),
            level: 2,
            bypasses_player_limit: false,
        }]));
        app.insert_resource(DefaultOpLevel(PlayerOpLevel(0)));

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

    fn join_player_facing(
        &mut self,
        uuid: Uuid,
        name: &str,
        pos: DVec3,
        yaw_deg: f32,
        pitch_deg: f32,
    ) -> PlayerSession {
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
        session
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
        let channel: ResourceLocation<'_> = rl!("sector0:v1");
        let pkt = ServerboundCustomPayload(common::serverbound::Payload::Raw(
            common::serverbound::CustomPayload {
                channel,
                data: Bounded(RawBytes(&bytes)),
            },
        ));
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

    fn move_player_near_vehicle(&mut self, session: PlayerSession, vehicle_id: u32) {
        let veh_pos = self.vehicle_clone(vehicle_id).chassis.pos;
        let stand = DVec3::new(veh_pos.x + 2.8, f64::from(GROUND_SURFACE_Y), veh_pos.z);
        let world = self.dim_world();
        for (owner, mut tf) in world
            .query_filtered::<(&Owner, &mut Transform), With<Player>>()
            .iter_mut(world)
        {
            if owner.0 == session {
                tf.translation = stand;
                // Face -X toward vehicle center (Minecraft yaw +90 deg looks toward -X).
                tf.rotation =
                    mcrs_minecraft_engine_world::entity::physics::Rotation::new(90.0, 0.0);
            }
        }
    }

    fn enter_vehicle(&mut self, session: PlayerSession, vehicle_id: u32) {
        self.move_player_near_vehicle(session, vehicle_id);
        self.send_sector0(
            session,
            &ClientMessage::SeatAction(SeatActionMsg {
                vehicle_id,
                seat_id: "driver_main".into(),
                kind: SeatActionKind::Enter,
            }),
        );
        self.ticks_all(2);
        let v = self.vehicle_clone(vehicle_id);
        assert!(
            v.seats.contains_key("driver_main"),
            "player failed to board vehicle {vehicle_id} ({})",
            v.spec_id
        );
    }

    fn exit_vehicle(&mut self, session: PlayerSession, vehicle_id: u32) {
        self.send_sector0(
            session,
            &ClientMessage::SeatAction(SeatActionMsg {
                vehicle_id,
                seat_id: "driver_main".into(),
                kind: SeatActionKind::Exit,
            }),
        );
        self.ticks_all(2);
    }

    fn vehicle_clone(&mut self, vehicle_id: u32) -> Vehicle {
        let world = self.dim_world();
        let entity = *world
            .resource::<VehicleIndex>()
            .0
            .get(&vehicle_id)
            .expect("vehicle exists in index");
        world
            .get::<Vehicle>(entity)
            .expect("Vehicle component")
            .clone()
    }

    fn vehicle_mut(&mut self, vehicle_id: u32, f: impl FnOnce(&mut Vehicle)) {
        let world = self.dim_world();
        let entity = *world
            .resource::<VehicleIndex>()
            .0
            .get(&vehicle_id)
            .expect("vehicle exists in index");
        let mut v = world.get_mut::<Vehicle>(entity).expect("Vehicle component");
        f(&mut v);
    }

    fn spawn_via_command(
        &mut self,
        session: PlayerSession,
        cmd: &str,
        expected_spec: &str,
    ) -> (u32, u8) {
        self.send_command(session, cmd);
        let pkts = self.ticks_all(2);
        let msgs = decode_sector0_packets(&pkts);
        msgs.into_iter()
            .find_map(|m| match m {
                ServerMessage::VehicleSpawn(s) if s.spec_id == expected_spec => {
                    Some((s.vehicle_id, s.team_id))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected VehicleSpawn({expected_spec}) from `{cmd}`"))
    }

    fn block_at(&mut self, x: i32, y: i32, z: i32) -> BlockStateId {
        let world = self.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        let mut state: bevy_ecs::system::SystemState<
            mcrs_minecraft_engine_world::world::storage::view::WorldView,
        > = bevy_ecs::system::SystemState::new(world);
        let view = state.get(world).unwrap();
        view.get(dim)
            .unwrap()
            .block(BlockPos::new(x, y, z))
            .unwrap_or(BlockStateId::AIR)
    }
}

fn decode_sector0_packets(packets: &[OutboundPlayerPacket]) -> Vec<ServerMessage> {
    decode_sector0_packets_filtered(packets, None)
}

fn decode_sector0_packets_for(
    packets: &[OutboundPlayerPacket],
    session: PlayerSession,
) -> Vec<ServerMessage> {
    decode_sector0_packets_filtered(packets, Some(session))
}

fn decode_sector0_packets_filtered(
    packets: &[OutboundPlayerPacket],
    only_session: Option<PlayerSession>,
) -> Vec<ServerMessage> {
    let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload").unwrap();
    let mut out = Vec::new();
    for pkt in packets {
        if only_session.is_some_and(|s| pkt.session != s) {
            continue;
        }
        match &pkt.data {
            PacketPayload::OwnEntityState(bytes) => {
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
            PacketPayload::Replication(records) => {
                for rec in records {
                    let mut rest: &[u8] = rec;
                    while let Some((len_bytes, tail)) = rest.split_first_chunk::<4>() {
                        let len = u32::from_be_bytes(*len_bytes) as usize;
                        let (mut body, next) = tail.split_at(len);
                        rest = next;
                        if let Ok(id) = VarInt::decode(&mut body)
                            && id.0 == custom_payload_id
                            && let Ok(common::clientbound::Payload::Raw(raw)) =
                                common::clientbound::Payload::decode(&mut body)
                            && raw.channel == rl!("sector0:v1")
                        {
                            out.push(decode_server(raw.data.0.0).expect("valid server message"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn drive_input(
    vehicle_id: u32,
    throttle: f32,
    steer: f32,
    brake: bool,
    aim_world: [f32; 3],
    fire_primary: bool,
) -> ClientMessage {
    ClientMessage::VehicleInput(VehicleInputMsg {
        vehicle_id,
        seq: 1,
        throttle,
        steer,
        brake,
        aim_world,
        fire_primary,
        fire_secondary: false,
        selected_ammo_slot: 0,
        headlights_on: false,
        stabilizer_on: true,
        optic_mode: OpticMode::Normal,
        optic_zoom_index: 0,
        repair_requested: false,
        ess_on: false,
        ir_spotlight_on: false,
        hunter_killer_active: false,
        commander_slew_requested: false,
        commander_aim_world: aim_world,
    })
}

fn has_crew_voice(msgs: &[ServerMessage], vehicle_id: u32, voice: CrewVoiceKind) -> bool {
    msgs.iter().any(|m| {
        matches!(
            m,
            ServerMessage::VehicleCue(c)
                if c.vehicle_id == vehicle_id && c.kind == VehicleCueKind::CrewVoice(voice)
        )
    })
}

fn latest_state(msgs: &[ServerMessage], vehicle_id: u32) -> Option<VehicleStateMsg> {
    msgs.iter().rev().find_map(|m| match m {
        ServerMessage::VehicleState(s) if s.vehicle_id == vehicle_id => Some(s.clone()),
        _ => None,
    })
}

#[test]
fn spawn_four_new_vehicles_and_wheeled_ackermann_steering() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(-8.0, ground_y, 20.0),
        180.0,
        0.0,
    );

    // 1) All 4 Phase-3 artillery/MLRS vehicles spawn cleanly via `/s0 spawn` on TEAM_FRIENDLY,
    //    and `/s0 target` spawns on TEAM_ENEMY.
    let (pzh_id, pzh_team) = server.spawn_via_command(operator, "s0 spawn pzh_2000", "pzh_2000");
    assert_eq!(pzh_team, TEAM_FRIENDLY);
    server.vehicle_mut(pzh_id, |v| {
        v.chassis.pos = glam::DVec3::new(-20.0, ground_y, 20.0);
    });

    let (msta_id, msta_team) =
        server.spawn_via_command(operator, "s0 spawn msta_s_2s19m2", "msta_s_2s19m2");
    assert_eq!(msta_team, TEAM_FRIENDLY);
    server.vehicle_mut(msta_id, |v| {
        v.chassis.pos = glam::DVec3::new(-12.0, ground_y, 20.0);
    });

    let (himars_id, himars_team) =
        server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    assert_eq!(himars_team, TEAM_FRIENDLY);
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = glam::DVec3::new(12.0, ground_y, 24.0);
    });

    let (enemy_grad_id, enemy_team) =
        server.spawn_via_command(operator, "s0 target bm21_grad", "bm21_grad");
    assert_eq!(enemy_team, TEAM_ENEMY);
    server.vehicle_mut(enemy_grad_id, |v| {
        v.chassis.pos = glam::DVec3::new(22.0, ground_y, -30.0);
    });

    let (grad_id, grad_team) =
        server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    assert_eq!(grad_team, TEAM_FRIENDLY);
    server.vehicle_mut(grad_id, |v| {
        v.chassis.pos = glam::DVec3::new(0.0, ground_y, 22.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(4);

    // 2) Board BM-21 Grad and verify ZERO neutral steer at standstill while steer_angle_rad replicates.
    server.enter_vehicle(operator, grad_id);
    let initial_yaw = server.vehicle_clone(grad_id).chassis.yaw_rad;
    let aim = [0.0_f32, GROUND_SURFACE_Y as f32 + 2.0, -40.0];
    server.send_sector0(operator, &drive_input(grad_id, 0.0, 1.0, false, aim, false));
    let stopped_pkts = server.ticks_all(20);
    let stopped_msgs = decode_sector0_packets(&stopped_pkts);
    let stopped_state = latest_state(&stopped_msgs, grad_id).expect("grad state");
    let standstill_yaw_delta = (stopped_state.yaw_rad - initial_yaw).abs();
    assert!(
        standstill_yaw_delta < 0.015,
        "wheeled vehicle must have ZERO neutral steer at standstill, got delta={standstill_yaw_delta}"
    );
    assert!(
        stopped_state.steer_angle_rad > 0.20,
        "front Ackermann steer_angle_rad must replicate (> 0.20 rad), got {}",
        stopped_state.steer_angle_rad
    );

    // 3) Drive forward with full steering: Ackermann geometry turns the hull smoothly.
    let start_pos = server.vehicle_clone(grad_id).chassis.pos;
    server.send_sector0(operator, &drive_input(grad_id, 1.0, 1.0, false, aim, false));
    let moving_pkts = server.ticks_all(45);
    let moving_msgs = decode_sector0_packets(&moving_pkts);
    let moving_state = latest_state(&moving_msgs, grad_id).expect("grad moving state");
    let moved_dist = (glam::DVec3::from_array(moving_state.pos) - start_pos).length();
    let turned_yaw = (moving_state.yaw_rad - initial_yaw).abs();
    assert!(
        moved_dist > 2.5,
        "wheeled Grad should accelerate forward, moved {moved_dist} m"
    );
    assert!(
        turned_yaw > 0.12,
        "Ackermann steering must turn hull while moving, yaw delta={turned_yaw} rad"
    );
}

#[test]
fn deploy_toggle_spade_outriggers_himars_boom_lift_and_fire_locks() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(-6.0, ground_y, 20.0),
        180.0,
        0.0,
    );

    // 1) Msta-S: moving fire lock (> 2 m/s), then DeployToggle spade lock + Deploying/Deployed voices.
    let (msta_id, _) =
        server.spawn_via_command(operator, "s0 spawn msta_s_2s19m2", "msta_s_2s19m2");
    server.vehicle_mut(msta_id, |v| {
        v.chassis.pos = glam::DVec3::new(-14.0, ground_y, 20.0);
        v.chassis.yaw_rad = 0.0;
    });
    server.ticks_all(4);
    server.enter_vehicle(operator, msta_id);

    let aim_ahead = [-14.0_f32, GROUND_SURFACE_Y as f32 + 2.0, -40.0];
    // Give Msta-S forward speed above 2 m/s and press primary fire -> must be blocked.
    server.vehicle_mut(msta_id, |v| {
        v.chassis.vel = glam::DVec3::new(0.0, 0.0, -5.0);
    });
    server.send_sector0(
        operator,
        &drive_input(msta_id, 1.0, 0.0, false, aim_ahead, true),
    );
    let moving_fire_msgs = decode_sector0_packets(&server.ticks_all(3));
    assert!(
        !moving_fire_msgs.iter().any(
            |m| matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == msta_id)
        ),
        "Msta-S must block firing while moving above 2 m/s"
    );

    // Stop Msta-S and deploy rear spade.
    server.vehicle_mut(msta_id, |v| {
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.send_sector0(
        operator,
        &drive_input(msta_id, 0.0, 0.0, true, aim_ahead, false),
    );
    server.ticks_all(2);
    server.send_sector0(
        operator,
        &ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: msta_id,
            deploy: true,
        }),
    );
    let msta_dep_msgs = decode_sector0_packets(&server.ticks_all(50)); // 2.5 s > 2.0 s deploy_time_s
    assert!(
        has_crew_voice(&msta_dep_msgs, msta_id, CrewVoiceKind::Deploying),
        "Msta-S must emit Deploying voice"
    );
    assert!(
        has_crew_voice(&msta_dep_msgs, msta_id, CrewVoiceKind::Deployed),
        "Msta-S must emit Deployed voice"
    );
    assert!(
        msta_dep_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleState(s)
                if s.vehicle_id == msta_id && (s.ext_flags & EXT_FLAG_DEPLOYING) != 0
        )),
        "EXT_FLAG_DEPLOYING must be observed during Msta-S deploy"
    );
    let msta_final = latest_state(&msta_dep_msgs, msta_id).expect("msta deployed state");
    assert_ne!(msta_final.ext_flags & EXT_FLAG_DEPLOYED, 0);
    assert!((msta_final.deploy_progress - 1.0).abs() < 1e-4);

    // Movement must stay locked while deployed.
    let locked_pos = glam::DVec3::from_array(msta_final.pos);
    server.send_sector0(
        operator,
        &drive_input(msta_id, 1.0, 1.0, false, aim_ahead, false),
    );
    server.ticks_all(20);
    let after_try_drive = server.vehicle_clone(msta_id).chassis.pos;
    assert!(
        (after_try_drive - locked_pos).length() < 0.15,
        "deployed Msta-S must lock movement"
    );
    server.exit_vehicle(operator, msta_id);

    // 2) HIMARS: undeployed fire blocked + NotDeployed solver reply, then DeployToggle lifts boom >= 12 deg.
    let (himars_id, _) = server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = glam::DVec3::new(0.0, ground_y, 24.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(4);
    server.enter_vehicle(operator, himars_id);

    // Attempt direct fire while undeployed -> must be blocked.
    let himars_ground_aim = [0.0_f32, GROUND_SURFACE_Y as f32 + 1.0, -40.0];
    server.send_sector0(
        operator,
        &drive_input(himars_id, 0.0, 0.0, true, himars_ground_aim, true),
    );
    let undep_fire = decode_sector0_packets(&server.ticks_all(4));
    assert!(
        !undep_fire.iter().any(
            |m| matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == himars_id)
        ),
        "HIMARS must not fire while undeployed"
    );

    // IndirectAimRequest while undeployed -> reject_reason == 7 (NotDeployed).
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [0.0, ground_y, -500.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let sol_msgs = decode_sector0_packets(&server.ticks_all(2));
    let undep_sol = sol_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == himars_id => Some(s),
            _ => None,
        })
        .expect("HIMARS IndirectSolution");
    assert!(!undep_sol.feasible);
    assert_eq!(undep_sol.reject_reason, 7, "expected NotDeployed (7)");

    // Deploy HIMARS while driver aim stays at ground level -> boom must still lift >= 6 deg.
    server.send_sector0(
        operator,
        &drive_input(himars_id, 0.0, 0.0, true, himars_ground_aim, false),
    );
    server.send_sector0(
        operator,
        &ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: himars_id,
            deploy: true,
        }),
    );
    let himars_dep_msgs = decode_sector0_packets(&server.ticks_all(75)); // 3.75 s > 3.0 s deploy_time_s
    assert!(has_crew_voice(
        &himars_dep_msgs,
        himars_id,
        CrewVoiceKind::Deploying
    ));
    assert!(has_crew_voice(
        &himars_dep_msgs,
        himars_id,
        CrewVoiceKind::Deployed
    ));
    let himars_state = latest_state(&himars_dep_msgs, himars_id).expect("HIMARS deployed state");
    assert_ne!(himars_state.ext_flags & EXT_FLAG_DEPLOYED, 0);
    assert!((himars_state.deploy_progress - 1.0).abs() < 1e-4);
    assert!(
        himars_state.turret_pitch_rad >= 5.8_f32.to_radians(),
        "HIMARS launcher_boom must lift to >= 6 deg when deployed, got {:.2} deg",
        himars_state.turret_pitch_rad.to_degrees()
    );
}

#[test]
fn pzh2000_indirect_mrsi_three_round_burst_and_smoke_shell() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (pzh_id, _) = server.spawn_via_command(operator, "s0 spawn pzh_2000", "pzh_2000");
    server.vehicle_mut(pzh_id, |v| {
        v.chassis.pos = glam::DVec3::new(0.0, ground_y, 22.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(4);
    server.enter_vehicle(operator, pzh_id);

    // 1) SpgPoint solution at ~800 m.
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: pzh_id,
            mode: MODE_SPG_POINT,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [0.0, ground_y, -778.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let pt_msgs = decode_sector0_packets(&server.ticks_all(2));
    let pt_sol = pt_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == pzh_id => Some(s.clone()),
            _ => None,
        })
        .expect("SpgPoint IndirectSolution");
    assert!(pt_sol.feasible, "800 m SpgPoint must be feasible");
    assert_eq!(pt_sol.reject_reason, 0);
    assert!(pt_sol.flight_time_s > 4.0);

    // 2) SpgMrsi 3-round solution at ~800 m -> Execute slews & fires all 3 rounds!
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: pzh_id,
            mode: MODE_SPG_MRSI,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 3,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [0.0, ground_y, -778.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let mrsi_sol_msgs = decode_sector0_packets(&server.ticks_all(2));
    let mrsi_sol = mrsi_sol_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == pzh_id => Some(s.clone()),
            _ => None,
        })
        .expect("SpgMrsi IndirectSolution");
    assert!(mrsi_sol.feasible, "800 m SpgMrsi must be feasible");
    assert_eq!(
        mrsi_sol.mrsi_schedule.len(),
        3,
        "PzH 2000 800 m MRSI must schedule 3 rounds"
    );

    let max_delay_s = mrsi_sol
        .mrsi_schedule
        .last()
        .map_or(10.0, |s| s.fire_delay_s);
    let burst_ticks = ((max_delay_s + 12.0) * 20.0).ceil() as usize;
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: pzh_id,
            action: ORDER_EXECUTE,
        }),
    );
    let burst_msgs = decode_sector0_packets(&server.ticks_all(burst_ticks));
    let spawned_count = burst_msgs
        .iter()
        .filter(|m| matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == pzh_id))
        .count();
    assert_eq!(
        spawned_count, 3,
        "PzH 2000 MRSI Execute must fire all 3 rounds"
    );
    assert!(
        has_crew_voice(&burst_msgs, pzh_id, CrewVoiceKind::SalvoAway),
        "MRSI launch must emit SalvoAway crew voice"
    );
    assert!(
        burst_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleState(s)
                if s.vehicle_id == pzh_id && (s.ext_flags & EXT_FLAG_MRSI_ACTIVE) != 0
        )),
        "EXT_FLAG_MRSI_ACTIVE must be set while MRSI burst executes"
    );
    let post_mrsi = server.vehicle_clone(pzh_id);
    assert!(
        post_mrsi.active_indirect_order.is_none(),
        "MRSI order should clear after 3rd round fires"
    );
    assert!(
        post_mrsi.mrsi_cooldown_s > 0.0,
        "MRSI cooldown should be active after 3-round burst finishes"
    );

    // 3) Fire DM105 155mm smoke shell into loaded terrain -> thermal-blocking SmokeCloud without cratering!
    let impact_x = -8;
    let impact_z = -20;
    let grass_before = server.block_at(impact_x, GROUND_SURFACE_Y - 1, impact_z);
    assert_ne!(grass_before, BlockStateId::AIR);

    let smoke_shell = {
        let world = server.dim_world();
        world
            .resource::<VehicleCatalog>()
            .get("pzh_2000")
            .unwrap()
            .find_shell("dm105_155_smoke")
            .expect("dm105_155_smoke shell")
            .clone()
    };
    server
        .dim_world()
        .write_message(PendingProjectileSpawn::from_shell(
            pzh_id,
            Some(operator),
            smoke_shell,
            glam::DVec3::new(
                f64::from(impact_x) + 0.5,
                ground_y + 12.0,
                f64::from(impact_z) + 0.5,
            ),
            glam::DVec3::NEG_Y,
            42,
        ));
    let smoke_msgs = decode_sector0_packets(&server.ticks_all(15));
    let smoke_cloud = smoke_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::SmokeCloud(c) => Some(c.clone()),
            _ => None,
        })
        .expect("dm105_155_smoke must spawn a SmokeCloud");
    assert!(
        smoke_cloud.blocks_thermal,
        "155mm smoke shell cloud must block thermal"
    );
    assert!(smoke_cloud.radius_m >= 8.0);
    assert_eq!(
        server.block_at(impact_x, GROUND_SURFACE_Y - 1, impact_z),
        grass_before,
        "smoke shell must NOT crater terrain"
    );
}

#[test]
fn grad_mlrs_salvo_backblast_cab_hazard_and_himars_pod_reload() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    // 1) BM-21 Grad cab exclusion hazard + MlrsArea 6-rocket salvo with BackblastEvent (0x14).
    let (grad_id, _) = server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    server.vehicle_mut(grad_id, |v| {
        v.chassis.pos = glam::DVec3::new(0.0, ground_y, 20.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        v.turret.yaw_rad = 0.0;
        v.turret.pitch_rad = 4.0_f32.to_radians(); // inside cab_exclusion_zone (|yaw|<22 deg, pitch<14 deg)
    });
    server.ticks_all(2);
    server.enter_vehicle(operator, grad_id);

    let low_cab_aim = [0.0_f32, GROUND_SURFACE_Y as f32 + 1.5, -20.0];
    server.send_sector0(
        operator,
        &drive_input(grad_id, 0.0, 0.0, true, low_cab_aim, true),
    );
    let cab_msgs = decode_sector0_packets(&server.ticks_all(6));
    let cab_state = latest_state(&cab_msgs, grad_id).expect("grad cab hazard state");
    assert_ne!(
        cab_state.ext_flags & EXT_FLAG_CAB_HAZARD,
        0,
        "aiming low over Grad cab must set EXT_FLAG_CAB_HAZARD"
    );
    assert!(
        !cab_msgs.iter().any(
            |m| matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == grad_id)
        ),
        "cab hazard must inhibit Grad rocket launch"
    );
    assert!(
        has_crew_voice(&cab_msgs, grad_id, CrewVoiceKind::CabHazard),
        "cab hazard must emit CabHazard crew voice"
    );

    // Release manual fire and execute a 6-rocket MlrsArea salvo at 400 m.
    server.send_sector0(
        operator,
        &drive_input(grad_id, 0.0, 0.0, true, low_cab_aim, false),
    );
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: grad_id,
            mode: MODE_MLRS_AREA,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 6,
            zone_radius_m: 16.0,
            target_a: [0.0, ground_y, -380.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let grad_sol_msgs = decode_sector0_packets(&server.ticks_all(2));
    let grad_sol = grad_sol_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == grad_id => Some(s),
            _ => None,
        })
        .expect("Grad MlrsArea IndirectSolution");
    assert!(grad_sol.feasible, "Grad 400 m MlrsArea must be feasible");

    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: grad_id,
            action: ORDER_EXECUTE,
        }),
    );
    let salvo_msgs = decode_sector0_packets(&server.ticks_all(180)); // 9 s covers elevation slew + 6 rockets @ 0.5 s
    let grad_rockets = salvo_msgs
        .iter()
        .filter(|m| matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == grad_id))
        .count();
    let grad_backblasts = salvo_msgs
        .iter()
        .filter(|m| matches!(m, ServerMessage::BackblastEvent(b) if b.vehicle_id == grad_id))
        .count();
    assert_eq!(grad_rockets, 6, "Grad MlrsArea salvo must fire 6 rockets");
    assert_eq!(
        grad_backblasts, 6,
        "each Grad rocket launch must emit BackblastEvent (0x14)"
    );
    assert!(has_crew_voice(
        &salvo_msgs,
        grad_id,
        CrewVoiceKind::SalvoAway
    ));
    assert!(salvo_msgs.iter().any(|m| matches!(
        m,
        ServerMessage::VehicleState(s)
            if s.vehicle_id == grad_id && (s.ext_flags & EXT_FLAG_SALVO_ACTIVE) != 0
    )));
    server.exit_vehicle(operator, grad_id);

    // 2) HIMARS: multi-target GMLRS launch + `/s0 supply` + `0x08 ReloadPod` full pod swap refill.
    let (himars_id, _) = server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    // Place HIMARS > 15 m away from default supply pad [14, -60, 8].
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = glam::DVec3::new(-16.0, ground_y, 24.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, himars_id);

    // Deploy HIMARS and fire 2 guided GMLRS rockets via MlrsMultiTarget.
    server.send_sector0(
        operator,
        &ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: himars_id,
            deploy: true,
        }),
    );
    server.ticks_all(70); // 3.5 s to finish deploy

    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 2,
            zone_radius_m: 0.0,
            target_a: [400.0, ground_y, -900.0],
            target_b: None,
            extra_targets: vec![[500.0, ground_y, -950.0]],
        }),
    );
    let h_sol_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(
        h_sol_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::IndirectSolution(s) if s.vehicle_id == himars_id && s.feasible)),
        "deployed HIMARS multi-target solution must be feasible"
    );
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: himars_id,
            action: ORDER_EXECUTE,
        }),
    );
    let gmlrs_msgs = decode_sector0_packets(&server.ticks_all(220));
    let himars_rockets = gmlrs_msgs
        .iter()
        .filter(
            |m| matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == himars_id),
        )
        .count();
    assert_eq!(
        himars_rockets, 2,
        "HIMARS multi-target order must fire 2 GMLRS rockets"
    );
    assert!(
        gmlrs_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::ProjectileUpdateBatch(b) if !b.updates.is_empty())),
        "guided GMLRS rockets must emit 5 Hz ProjectileUpdateBatch (0x13)"
    );
    assert_eq!(server.vehicle_clone(himars_id).damage.hull_ammo_count, 4);

    // ReloadPod outside supply radius must NOT start reload.
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: himars_id,
            action: ORDER_RELOAD_POD,
        }),
    );
    server.ticks_all(3);
    assert!(
        !server.vehicle_clone(himars_id).pod_reload_active,
        "pod reload must not start outside supply_radius_m"
    );

    // Register a supply zone right at HIMARS via `/s0 supply`, then execute ReloadPod!
    let prev_zones = server.dim_world().resource::<SupplyZones>().0.len();
    server.send_command(operator, "s0 supply");
    server.ticks_all(2);
    assert_eq!(
        server.dim_world().resource::<SupplyZones>().0.len(),
        prev_zones + 1,
        "/s0 supply must register caller position in SupplyZones"
    );

    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: himars_id,
            action: ORDER_RELOAD_POD,
        }),
    );
    let reload_start_msgs = decode_sector0_packets(&server.ticks_all(20)); // 1.0 s into 25 s swap
    assert!(
        has_crew_voice(&reload_start_msgs, himars_id, CrewVoiceKind::PodReloading),
        "ReloadPod must emit PodReloading crew voice"
    );
    let mid_state = latest_state(&reload_start_msgs, himars_id).expect("HIMARS reloading state");
    assert_ne!(mid_state.ext_flags & EXT_FLAG_POD_RELOADING, 0);
    assert!(
        mid_state.pod_reload_progress > 0.01 && mid_state.pod_reload_progress < 0.9,
        "pod_reload_progress should advance smoothly, got {}",
        mid_state.pod_reload_progress
    );

    // Finish remaining 24+ seconds of 25 s pod swap.
    let reload_done_msgs = decode_sector0_packets(&server.ticks_all(500));
    assert!(
        has_crew_voice(&reload_done_msgs, himars_id, CrewVoiceKind::Loaded),
        "pod swap completion must emit Loaded crew voice"
    );
    let final_state = latest_state(&reload_done_msgs, himars_id).expect("HIMARS reloaded state");
    assert_eq!(final_state.ext_flags & EXT_FLAG_POD_RELOADING, 0);
    assert_eq!(final_state.hull_ammo_count, 6);
    assert_eq!(final_state.per_slot_ammo.first().copied(), Some(6));
}

#[test]
fn manual_spotting_cooldown_tactical_snapshot_and_map_tile_crater_invalidation() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(-8.0, ground_y, -32.0),
        180.0,
        0.0,
    );

    let (player_abrams_id, target_abrams_id) = {
        let pg = server.dim_world().resource::<ProvingGroundState>();
        (
            pg.player_vehicle_id.expect("player Abrams"),
            pg.target_vehicle_id.expect("enemy target Abrams"),
        )
    };
    assert_eq!(
        server.vehicle_clone(player_abrams_id).team_id,
        TEAM_FRIENDLY
    );
    assert_eq!(server.vehicle_clone(target_abrams_id).team_id, TEAM_ENEMY);

    // 1) Unspotted enemy target Abrams must NOT appear in 4 Hz TacticalMapSnapshot (0x12).
    let init_snap_msgs = decode_sector0_packets(&server.ticks_all(8));
    let init_snap = init_snap_msgs
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(s) => Some(s.clone()),
            _ => None,
        })
        .expect("4 Hz TacticalMapSnapshot must broadcast");
    assert!(
        !init_snap.blips.iter().any(|b| b.id == player_abrams_id),
        "unoccupied friendly Abrams must stay hidden under Fog of War until occupied or spotted"
    );
    assert!(
        !init_snap.blips.iter().any(|b| b.id == target_abrams_id),
        "unspotted enemy Abrams must be hidden from tactical map"
    );

    // 2) Manual SpotTargetRequest (0x0A) miss uses tiny 0.4 s anti-spam guard (NOT 5 s!),
    //    while a confirmed hit arms the full 5.0 s cooldown!
    // Position sightline in open flat terrain clear of the West dirt ramp and NPCs toward target Abrams.
    let eye = [-8.0_f64, ground_y + 2.0, -32.0];
    server.send_sector0(
        operator,
        &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: eye,
            look_dir: [1.0, 0.25, 0.0], // open sky east -> miss
            flags: 0,
        }),
    );
    let miss_msgs = decode_sector0_packets(&server.ticks_all(2));
    let miss_fb = miss_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::SpotFeedback(f) => Some(*f),
            _ => None,
        })
        .expect("SpotFeedback on miss");
    assert!(!miss_fb.hit);
    assert!(
        miss_fb.cooldown_s >= 0.35 && miss_fb.cooldown_s <= 0.45,
        "miss must arm only ~0.4 s anti-spam guard (not 5 s), got {}",
        miss_fb.cooldown_s
    );

    // Immediate retry within 0.4 s guard must be rejected briefly.
    let target_center = glam::DVec3::from_array(TARGET_ABRAMS_SPAWN) + glam::DVec3::Y * 1.2;
    let to_target = (target_center - glam::DVec3::from_array(eye))
        .normalize()
        .as_vec3();
    server.send_sector0(
        operator,
        &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: eye,
            look_dir: to_target.to_array(),
            flags: 0,
        }),
    );
    let spam_msgs = decode_sector0_packets(&server.ticks_all(2));
    let spam_fb = spam_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::SpotFeedback(f) => Some(*f),
            _ => None,
        })
        .expect("SpotFeedback on short miss-guard spam");
    assert!(!spam_fb.hit, "0.4 s guard must reject immediate retry");
    assert!(spam_fb.cooldown_s > 0.0 && spam_fb.cooldown_s < 0.45);

    // 3) Wait just 0.5 s (10 ticks) -> miss guard clears -> spot enemy target Abrams -> arms full 5.0 s cooldown!
    server.ticks_all(10);
    server.send_sector0(
        operator,
        &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: eye,
            look_dir: to_target.to_array(),
            flags: 0,
        }),
    );
    let hit_msgs = decode_sector0_packets(&server.ticks_all(8));
    let hit_fb = hit_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::SpotFeedback(f) => Some(*f),
            _ => None,
        })
        .expect("SpotFeedback on hit");
    assert!(hit_fb.hit, "clear LOS spot on enemy Abrams must succeed");
    assert!(
        hit_fb.cooldown_s >= 4.9,
        "confirmed spot hit must arm full 5.0 s cooldown, got {}",
        hit_fb.cooldown_s
    );
    assert_eq!(hit_fb.target_id, Some(target_abrams_id));

    // Retry immediately after a confirmed hit must be locked out by the full 5.0 s cooldown.
    server.send_sector0(
        operator,
        &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: eye,
            look_dir: to_target.to_array(),
            flags: 0,
        }),
    );
    let post_hit_msgs = decode_sector0_packets(&server.ticks_all(2));
    let post_hit_fb = post_hit_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::SpotFeedback(f) => Some(*f),
            _ => None,
        })
        .expect("SpotFeedback during post-hit cooldown");
    assert!(!post_hit_fb.hit);
    assert!(post_hit_fb.cooldown_s > 4.0);

    let spotted_snap = hit_msgs
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(s) => Some(s.clone()),
            _ => None,
        })
        .expect("TacticalMapSnapshot after spotting");
    let enemy_blip = spotted_snap
        .blips
        .iter()
        .find(|b| b.id == target_abrams_id)
        .expect("spotted enemy Abrams must appear live in TacticalMapSnapshot");
    assert_eq!(enemy_blip.team, TEAM_ENEMY);
    assert!(enemy_blip.remaining_s > 8.0);

    // 4) MapTilesRequest (0x0B) -> zlib MapTileChunk (0x16) with step_blocks=2, side_cells=64, rev=1,
    //    then artillery explosion crater inside tile bumps revision to 2!
    let tile_req = ClientMessage::MapTilesRequest(MapTilesRequestMsg {
        tiles: vec![MapTileRequestEntry {
            tile_x: 0,
            tile_z: -1,
            known_revision: 0,
        }],
    });
    server.send_sector0(operator, &tile_req);
    let tile_msgs = decode_sector0_packets(&server.ticks_all(2));
    let chunk1 = tile_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::MapTileChunk(c) if c.tile_x == 0 && c.tile_z == -1 => Some(c.clone()),
            _ => None,
        })
        .expect("MapTileChunk (0, -1) rev 1");
    assert_eq!(chunk1.step_blocks, 2);
    assert_eq!(chunk1.side_cells, 64);
    assert_eq!(chunk1.revision, 1);

    let mut raw = Vec::new();
    ZlibDecoder::new(chunk1.zlib_payload.as_slice())
        .read_to_end(&mut raw)
        .expect("zlib tile payload must decompress cleanly");
    assert_eq!(raw.len(), TILE_RAW_BYTES);

    // Clean re-request with known_revision = 1 skips retransmission.
    server.send_sector0(
        operator,
        &ClientMessage::MapTilesRequest(MapTilesRequestMsg {
            tiles: vec![MapTileRequestEntry {
                tile_x: 0,
                tile_z: -1,
                known_revision: 1,
            }],
        }),
    );
    let unchanged_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(
        !unchanged_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::MapTileChunk(_))),
        "up-to-date tile must not retransmit"
    );

    // Detonate a 155mm HE shell inside tile (0, -1) at (4, -60, -20) to carve a crater!
    let he_shell = {
        let world = server.dim_world();
        world
            .resource::<VehicleCatalog>()
            .get("pzh_2000")
            .unwrap()
            .find_shell("l15a2_155_he")
            .expect("155mm HE shell")
            .clone()
    };
    server
        .dim_world()
        .write_message(PendingProjectileSpawn::from_shell(
            player_abrams_id,
            Some(operator),
            he_shell,
            glam::DVec3::new(4.5, ground_y + 10.0, -19.5),
            glam::DVec3::NEG_Y,
            99,
        ));
    server.ticks_all(12);
    assert_eq!(
        server.block_at(4, GROUND_SURFACE_Y - 1, -20),
        BlockStateId::AIR,
        "155mm HE impact must carve terrain crater"
    );

    // Re-request tile (0, -1) with stale known_revision = 1 -> rebuilt with revision == 2!
    server.send_sector0(
        operator,
        &ClientMessage::MapTilesRequest(MapTilesRequestMsg {
            tiles: vec![MapTileRequestEntry {
                tile_x: 0,
                tile_z: -1,
                known_revision: 1,
            }],
        }),
    );
    let dirty_msgs = decode_sector0_packets(&server.ticks_all(2));
    let chunk2 = dirty_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::MapTileChunk(c) if c.tile_x == 0 && c.tile_z == -1 => Some(c.clone()),
            _ => None,
        })
        .expect("MapTileChunk (0, -1) rebuilt after crater");
    assert_eq!(
        chunk2.revision, 2,
        "crater explosion must bump tile revision from 1 to 2"
    );
    assert_ne!(
        chunk2.zlib_payload, chunk1.zlib_payload,
        "rebuilt crater tile payload must differ from pristine flat grass"
    );
}

#[test]
fn manual_quadrant_pertube_reload_lrf_laser_spot_tire_blown_and_himars_autodeploy() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );

    // 1) LrfPing from friendly Abrams records an allied laser spot visible in TacticalMapSnapshot (0x12).
    let player_abrams_id = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .expect("player Abrams");
    server.enter_vehicle(operator, player_abrams_id);
    server.send_sector0(
        operator,
        &ClientMessage::LrfPing(LrfPingMsg {
            vehicle_id: player_abrams_id,
            aim_world: [0.0, GROUND_SURFACE_Y as f32 + 1.0, -40.0],
        }),
    );
    let lrf_msgs = decode_sector0_packets(&server.ticks_all(8));
    let lrf_snap = lrf_msgs
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(s) => Some(s.clone()),
            _ => None,
        })
        .expect("TacticalMapSnapshot after LrfPing");
    assert!(
        lrf_snap
            .laser_spots
            .iter()
            .any(|l| l.spotter_id == player_abrams_id && l.remaining_s > 6.0),
        "allied LrfPing must record active laser spot for Krasnopol & tactical map"
    );
    server.exit_vehicle(operator, player_abrams_id);

    // 2) ManualQuadrantInput (0x09) updates charge index & nudges PzH 2000 elevation smoothly.
    let (pzh_id, _) = server.spawn_via_command(operator, "s0 spawn pzh_2000", "pzh_2000");
    server.vehicle_mut(pzh_id, |v| {
        v.chassis.pos = glam::DVec3::new(-16.0, ground_y, 22.0);
        v.chassis.yaw_rad = 0.0;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, pzh_id);
    let pitch_before = server.vehicle_clone(pzh_id).turret.pitch_rad;
    server.send_sector0(
        operator,
        &ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
            vehicle_id: pzh_id,
            charge_index: 1,
            arc: 1,
            salvo_count: 1,
            azimuth_delta_rad: 0.15,
            elevation_delta_rad: 0.25,
        }),
    );
    let mq_msgs = decode_sector0_packets(&server.ticks_all(25));
    let mq_state = latest_state(&mq_msgs, pzh_id).expect("PzH state after manual quadrant");
    assert_eq!(mq_state.active_charge_index, 1);
    assert!(
        mq_state.turret_pitch_rad > pitch_before + 0.15,
        "ManualQuadrantInput must elevate turret smoothly"
    );
    server.exit_vehicle(operator, pzh_id);

    // 3) BM-21 Grad near default proving-ground supply pad: PerTube reload interruption keeps
    //    partially loaded rockets, and blowing a tire emits TireBlown crew voice!
    let (grad_id, _) = server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    server.vehicle_mut(grad_id, |v| {
        // Park 4 m south of default proving-ground supply pad [14, -60, 8].
        v.chassis.pos = glam::DVec3::new(SUPPLY_PAD_POS[0], ground_y, SUPPLY_PAD_POS[2] + 5.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        // Expend 10 rockets (40 -> 30) to exercise per-tube refill.
        for _ in 0..10 {
            let _ = v.damage.consume_main_ammo();
        }
        if let Some(slot0) = v.per_slot_ammo.first_mut() {
            *slot0 = 30;
        }
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, grad_id);

    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: grad_id,
            action: ORDER_RELOAD_POD,
        }),
    );
    // 3.7 s @ 1.2 s/tube loads 3 rockets (30 -> 33), then Cancel interrupts reload.
    server.ticks_all(74);
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: grad_id,
            action: ORDER_CANCEL,
        }),
    );
    server.ticks_all(2);
    let grad_after = server.vehicle_clone(grad_id);
    assert!(!grad_after.pod_reload_active);
    assert!(
        grad_after.damage.hull_ammo_count >= 32 && grad_after.damage.hull_ammo_count < 40,
        "interrupting PerTube reload must retain partial rockets, got {}",
        grad_after.damage.hull_ammo_count
    );

    // Destroy front-left wheel tire -> TireBlown crew voice must emit.
    server.vehicle_mut(grad_id, |v| {
        if let Some(m) = v
            .damage
            .modules
            .iter_mut()
            .find(|m| m.id == "wheel_tire_fl")
        {
            m.hp = 0.0;
            m.destroyed = true;
        }
    });
    let tire_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(
        has_crew_voice(&tire_msgs, grad_id, CrewVoiceKind::TireBlown),
        "destroying a wheeled tire must emit TireBlown crew voice"
    );
    server.exit_vehicle(operator, grad_id);

    // 4) HIMARS auto-deploy on `0x08 Execute` from Mobile phase.
    let (himars_id, _) = server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = glam::DVec3::new(0.0, ground_y, 24.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, himars_id);

    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [400.0, ground_y, -900.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let undep_sol_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(undep_sol_msgs.iter().any(|m| matches!(
        m,
        ServerMessage::IndirectSolution(s) if s.vehicle_id == himars_id && !s.feasible && s.reject_reason == 7
    )));

    // Execute while Mobile triggers auto-deploy (3 s) -> slews -> fires GMLRS automatically!
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: himars_id,
            action: ORDER_EXECUTE,
        }),
    );
    let auto_msgs = decode_sector0_packets(&server.ticks_all(180));
    assert!(
        auto_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::IndirectSolution(s)
                if s.vehicle_id == himars_id && s.feasible && s.reject_reason == 0
        )),
        "auto-deploy ORDER_EXECUTE must send re-solved feasible IndirectSolution immediately"
    );
    assert!(has_crew_voice(
        &auto_msgs,
        himars_id,
        CrewVoiceKind::Deploying
    ));
    assert!(has_crew_voice(
        &auto_msgs,
        himars_id,
        CrewVoiceKind::Deployed
    ));
    assert!(
        auto_msgs.iter().any(
            |m| matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == himars_id)
        ),
        "HIMARS Execute from Mobile must auto-deploy and fire GMLRS rocket"
    );
}

#[test]
fn tactical_snapshot_broadcast_isolates_friendly_and_enemy_sessions() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let friendly = server.join_player_facing(
        OPERATOR_UUID,
        "FriendlyOp",
        DVec3::new(0.0, ground_y, 18.0),
        180.0,
        0.0,
    );
    let enemy = server.join_player_facing(
        Uuid::from_u128(0x000A_11CE_0002),
        "EnemyOp",
        DVec3::new(10.0, ground_y, 18.0),
        180.0,
        0.0,
    );

    let (player_abrams_id, target_abrams_id) = {
        let pg = server.dim_world().resource::<ProvingGroundState>();
        (
            pg.player_vehicle_id.expect("player Abrams"),
            pg.target_vehicle_id.expect("enemy target Abrams"),
        )
    };
    server.enter_vehicle(friendly, player_abrams_id);
    server.enter_vehicle(enemy, target_abrams_id);

    let pkts = server.ticks_all(8);
    let friendly_snap = decode_sector0_packets_for(&pkts, friendly)
        .into_iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(s) => Some(s),
            _ => None,
        })
        .expect("friendly player receives TacticalMapSnapshot");
    let enemy_snap = decode_sector0_packets_for(&pkts, enemy)
        .into_iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(s) => Some(s),
            _ => None,
        })
        .expect("enemy player receives TacticalMapSnapshot");

    assert!(
        friendly_snap
            .blips
            .iter()
            .any(|b| b.id == player_abrams_id && b.team == TEAM_FRIENDLY)
    );
    assert!(
        !friendly_snap.blips.iter().any(|b| b.id == target_abrams_id),
        "friendly session must not see unspotted enemy Abrams"
    );

    assert!(
        enemy_snap
            .blips
            .iter()
            .any(|b| b.id == target_abrams_id && b.team == TEAM_ENEMY),
        "enemy session must see its own TEAM_ENEMY Abrams"
    );
    assert!(
        !enemy_snap.blips.iter().any(|b| b.id == player_abrams_id),
        "enemy session must not see unspotted TEAM_FRIENDLY Abrams"
    );
}

fn replay_spawned_projectile_to_y(
    spawn: &sector0_protocol::messages::ProjectileSpawnMsg,
    target_y: f64,
) -> Option<glam::DVec3> {
    let mut state = ProjectileState::new(
        glam::DVec3::from_array(spawn.origin),
        glam::DVec3::new(
            f64::from(spawn.velocity[0]),
            f64::from(spawn.velocity[1]),
            f64::from(spawn.velocity[2]),
        ),
        spawn.drag_coeff,
    );
    for _ in 0..1400 {
        let (prev, cur) = step_guided_projectile(&mut state, CANONICAL_DT_S, None);
        if state.vel.y <= 0.0 && prev.y >= target_y && cur.y <= target_y && prev.y > cur.y {
            let alpha = ((prev.y - target_y) / (prev.y - cur.y)).clamp(0.0, 1.0);
            return Some(prev.lerp(cur, alpha));
        }
    }
    None
}

#[test]
fn artillery_lrf_drag_aware_solver_hits_400_800_1100m_on_c2_and_c3() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    // Spawn an enemy target vehicle we can relocate to 400 m, 800 m, and 1100 m for true LrfPing hits!
    let (target_id, _) =
        server.spawn_via_command(operator, "s0 target m1a2_sepv3_abrams", "m1a2_sepv3_abrams");

    for spec_id in ["pzh_2000", "msta_s_2s19m2"] {
        let (spg_id, _) =
            server.spawn_via_command(operator, &format!("s0 spawn {spec_id}"), spec_id);
        // Open firing lane at x = 30 (inside loaded flat chunks cx = -2..=2, clear of structures & Abrams).
        let spg_origin = glam::DVec3::new(30.0, ground_y, 20.0);
        server.vehicle_mut(spg_id, |v| {
            v.chassis.pos = spg_origin;
            v.chassis.yaw_rad = 0.0;
            v.chassis.vel = glam::DVec3::ZERO;
        });
        server.ticks_all(3);
        server.enter_vehicle(operator, spg_id);

        for range_m in [400.0_f64, 800.0_f64, 1100.0_f64] {
            let target_pos = glam::DVec3::new(30.0, ground_y, spg_origin.z - range_m);
            let target_aim = [
                target_pos.x as f32,
                (ground_y + 1.5) as f32,
                target_pos.z as f32,
            ];

            for initial_charge in [1_u8, 2_u8] {
                server.dim_world().resource_mut::<SmokeClouds>().0.clear();
                server.vehicle_mut(spg_id, |v| {
                    v.chassis.pos = spg_origin;
                    v.chassis.yaw_rad = 0.0;
                    v.chassis.pitch_rad = 0.0;
                    v.chassis.roll_rad = 0.0;
                    v.chassis.vel = glam::DVec3::ZERO;
                    v.chassis.angular_vel = glam::Vec3::ZERO;
                    v.active_charge_index = initial_charge;
                    v.lrf_zero_m = None;
                    v.lrf_distance_m = None;
                    v.weapon_cooldowns_s.fill(0.0);
                    v.turret.yaw_rad = 0.0;
                    v.turret.pitch_rad = 0.0;
                });
                server.ticks_all(2);

                // Place target fresh right before LRF ping (400..1100 m is beyond loaded flat chunks).
                server.vehicle_mut(target_id, |v| {
                    v.chassis.pos = target_pos;
                    v.chassis.yaw_rad = 0.0;
                    v.chassis.vel = glam::DVec3::ZERO;
                });

                // Press V (`LrfPing`) directly onto the target at `range_m`.
                server.send_sector0(
                    operator,
                    &ClientMessage::LrfPing(LrfPingMsg {
                        vehicle_id: spg_id,
                        aim_world: target_aim,
                    }),
                );
                // Slew turret with LRF active until aligned (max ~4 s for 30 deg @ 8 deg/s).
                server.send_sector0(
                    operator,
                    &drive_input(spg_id, 0.0, 0.0, true, target_aim, false),
                );
                server.ticks_all(110);
                let lrf_measured = server.vehicle_clone(spg_id).lrf_zero_m;
                assert!(
                    lrf_measured.is_some_and(|d| (f64::from(d) - range_m).abs() < 15.0),
                    "{spec_id} LRF at {range_m} m C{} measured unexpected range {lrf_measured:?}",
                    initial_charge + 1
                );

                // Fire primary shell and capture ProjectileSpawn + cannon muzzle BlastWaveEvent!
                server.send_sector0(
                    operator,
                    &drive_input(spg_id, 0.0, 0.0, true, target_aim, true),
                );
                let fire_msgs = decode_sector0_packets(&server.ticks_all(2));
                server.send_sector0(
                    operator,
                    &drive_input(spg_id, 0.0, 0.0, true, target_aim, false),
                );

                let spawn = fire_msgs
                    .iter()
                    .find_map(|m| match m {
                        ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == spg_id => {
                            Some(p.clone())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "{spec_id} failed to fire at {range_m} m on C{}",
                            initial_charge + 1
                        )
                    });
                assert!(
                    fire_msgs.iter().any(|m| matches!(
                        m,
                        ServerMessage::BlastWaveEvent(b)
                            if b.source_kind == BLAST_SOURCE_CANNON_MUZZLE
                                && (b.directivity - 0.65).abs() < 1e-4
                                && (b.max_radius_m - 95.0).abs() < 1e-4
                                && b.tnt_eq_kg > 0.1
                    )),
                    "{spec_id} cannon shot must broadcast BLAST_SOURCE_CANNON_MUZZLE BlastWaveEvent"
                );

                // If C2 couldn't reach 1100 m, LRF auto-selected C3 (index 2); at 400/800 m C2 stays C2.
                let v_after = server.vehicle_clone(spg_id);
                if initial_charge == 1 && range_m <= 800.0 {
                    assert_eq!(
                        v_after.active_charge_index, 1,
                        "{spec_id} at {range_m} m should keep C2"
                    );
                } else if initial_charge == 1 && range_m >= 1100.0 {
                    assert_eq!(
                        v_after.active_charge_index, 2,
                        "{spec_id} at {range_m} m on C2 must auto-step to C3"
                    );
                }

                let impact =
                    replay_spawned_projectile_to_y(&spawn, ground_y + 1.5).unwrap_or_else(|| {
                        panic!(
                            "{spec_id} shot at {range_m} m C{} failed to cross target plane",
                            initial_charge + 1
                        )
                    });
                let err_m = (impact.x - target_pos.x).hypot(impact.z - target_pos.z);
                assert!(
                    err_m <= 15.0,
                    "{spec_id} LRF at {range_m} m (init C{}, active C{}) landed {err_m:.2} m off target (impact={impact:?}, target={target_pos:?})",
                    initial_charge + 1,
                    v_after.active_charge_index + 1
                );
            }
        }
        server.exit_vehicle(operator, spg_id);
    }
}

#[test]
fn mlrs_tube_mask_per_tube_backblast_finite_ammo_timed_replenish_and_himars_reject_reply() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    // 1) Initial rocket_tube_mask on Grad (40 bits), HIMARS (6 bits), and Abrams (0).
    let (grad_id, _) = server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    let (himars_id, _) = server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    let player_abrams_id = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .expect("player Abrams");

    let init_msgs = decode_sector0_packets(&server.ticks_all(2));
    let grad_init = latest_state(&init_msgs, grad_id).expect("grad init state");
    let himars_init = latest_state(&init_msgs, himars_id).expect("himars init state");
    let abrams_init = latest_state(&init_msgs, player_abrams_id).expect("abrams init state");
    assert_eq!(grad_init.rocket_tube_mask, (1_u64 << 40) - 1);
    assert_eq!(himars_init.rocket_tube_mask, 0x3F);
    assert_eq!(abrams_init.rocket_tube_mask, 0);

    // 2) Undeployed HIMARS spotting at 300+ m with widened 3 deg cone (zero deploy/cab gates!).
    let (enemy_id, _) =
        server.spawn_via_command(operator, "s0 target m1a2_sepv3_abrams", "m1a2_sepv3_abrams");
    server.vehicle_mut(enemy_id, |v| {
        v.chassis.pos = glam::DVec3::new(10.0, ground_y, -300.0);
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = glam::DVec3::new(-24.0, ground_y, 24.0); // > 12 m from supply pad [14, -60, 8]
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::new(0.0, 0.0, -4.0); // moving & undeployed!
    });
    server.enter_vehicle(operator, himars_id);
    let eye = [-24.0, ground_y + 2.5, 24.0];
    let exact_dir =
        (glam::DVec3::new(10.0, ground_y + 1.2, -300.0) - glam::DVec3::from_array(eye)).normalize();
    // Offset look direction by ~2.2 deg (inside 3.0 deg cone, outside old 1.5 deg cone!).
    let rot_2_2 = glam::Quat::from_rotation_y(2.2_f32.to_radians());
    let offset_dir = (rot_2_2 * exact_dir.as_vec3()).normalize();
    server.send_sector0(
        operator,
        &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: eye,
            look_dir: offset_dir.to_array(),
            flags: 0,
        }),
    );
    let spot_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(
        spot_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::SpotFeedback(fb) if fb.hit && fb.target_id == Some(enemy_id)
        )),
        "moving undeployed HIMARS must spot enemy 300+ m away within 3.0 deg cone"
    );

    // 3) Undeployed HIMARS ORDER_EXECUTE on TooClose target MUST always reply with IndirectSolution(TooClose).
    server.vehicle_mut(himars_id, |v| {
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(2);
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [-24.0, ground_y, 23.8], // 0.2 m -> TooClose (reject_reason == 2)!
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    server.ticks_all(2);
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: himars_id,
            action: ORDER_EXECUTE,
        }),
    );
    let reject_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(
        reject_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::IndirectSolution(s)
                if s.vehicle_id == himars_id && !s.feasible && s.reject_reason == 2
        )),
        "undeployed HIMARS ORDER_EXECUTE on TooClose target must reply with exact reject_reason=2 (TooClose)"
    );

    // 4) Deploy HIMARS, fire ALL 6 rockets, verify fire_order tube mask bits clear cleanly,
    //    per-tube backblast origins differ, BlastWaveEvent(Backblast) emits, and ammo stops at 0!
    server.send_sector0(
        operator,
        &ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: himars_id,
            deploy: true,
        }),
    );
    server.ticks_all(70);

    let safe_high_aim = [-24.0_f32, (ground_y + 220.0) as f32, -260.0];
    server.send_sector0(
        operator,
        &drive_input(himars_id, 0.0, 0.0, true, safe_high_aim, false),
    );
    server.ticks_all(80); // elevate launcher above cab exclusion zone

    let expected_order: [u32; 6] = [0, 5, 2, 3, 1, 4];
    let mut expected_mask: u64 = 0x3F;
    let mut backblast_origins: Vec<[f64; 3]> = Vec::new();

    for &tube in &expected_order {
        server.vehicle_mut(himars_id, |v| {
            v.weapon_cooldowns_s.fill(0.0);
        });
        server.send_sector0(
            operator,
            &drive_input(himars_id, 0.0, 0.0, true, safe_high_aim, true),
        );
        let shot_msgs = decode_sector0_packets(&server.ticks_all(2));
        server.send_sector0(
            operator,
            &drive_input(himars_id, 0.0, 0.0, true, safe_high_aim, false),
        );
        assert!(
            shot_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == himars_id
            )),
            "HIMARS tube {tube} must spawn rocket"
        );
        let bb = shot_msgs
            .iter()
            .find_map(|m| match m {
                ServerMessage::BackblastEvent(b) if b.vehicle_id == himars_id => Some(*b),
                _ => None,
            })
            .expect("BackblastEvent per HIMARS rocket");
        backblast_origins.push(bb.origin);
        assert!(
            shot_msgs.iter().any(|m| matches!(
                m,
                ServerMessage::BlastWaveEvent(w)
                    if w.source_kind == BLAST_SOURCE_BACKBLAST
                        && (w.directivity - 0.85).abs() < 1e-4
                        && (w.max_radius_m - 60.0).abs() < 1e-4
            )),
            "MLRS rocket launch must broadcast BLAST_SOURCE_BACKBLAST BlastWaveEvent"
        );
        expected_mask &= !(1_u64 << tube);
        let st = latest_state(&shot_msgs, himars_id).expect("himars state after shot");
        assert_eq!(
            st.rocket_tube_mask, expected_mask,
            "HIMARS tube {tube} bit must clear in fire_order"
        );
    }
    assert_eq!(expected_mask, 0);
    // Tube 0 (col 0, row 0) and tube 5 (col 2, row 1) must have distinct rear backblast origins!
    let dist_0_5 = (glam::DVec3::from_array(backblast_origins[0])
        - glam::DVec3::from_array(backblast_origins[1]))
    .length();
    assert!(
        dist_0_5 > 0.5,
        "per-tube backblast must originate from each fired tube rear, not static pod center (dist={dist_0_5:.3} m)"
    );

    // 7th shot attempt at 0 ammo MUST NOT fire!
    server.vehicle_mut(himars_id, |v| {
        v.weapon_cooldowns_s.fill(0.0);
    });
    server.send_sector0(
        operator,
        &drive_input(himars_id, 0.0, 0.0, true, safe_high_aim, true),
    );
    let empty_msgs = decode_sector0_packets(&server.ticks_all(4));
    assert!(
        !empty_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == himars_id
        )),
        "HIMARS must stop firing completely at 0 ammo"
    );
    server.send_sector0(
        operator,
        &drive_input(himars_id, 0.0, 0.0, true, safe_high_aim, false),
    );

    // 5) Timed automatic field replenishment on HIMARS: 5.0 s idle + 12.0 s/rocket -> tube 0 refills!
    let mid_wait_msgs = decode_sector0_packets(&server.ticks_all(180)); // 9.0 s (< 17 s -> still 0, progress > 0)
    let mid_st = latest_state(&mid_wait_msgs, himars_id).expect("himars mid replenish state");
    assert_eq!(mid_st.hull_ammo_count, 0);
    assert!(
        mid_st.pod_reload_progress > 0.1 && mid_st.pod_reload_progress < 0.9,
        "HUD pod_reload_progress must advance during field replenishment, got {}",
        mid_st.pod_reload_progress
    );

    let field_refill_msgs = decode_sector0_packets(&server.ticks_all(170)); // +8.5 s -> total 17.5 s > 17.0 s
    let refilled_st = latest_state(&field_refill_msgs, himars_id).expect("himars refilled state");
    assert_eq!(refilled_st.hull_ammo_count, 1);
    assert_eq!(
        refilled_st.rocket_tube_mask, 0b000001,
        "first replenished rocket must restore lowest empty tube in fire_order (tube 0)"
    );

    // 6) Near supply zone (<= 12 m): BM-21 Grad fast automatic replenishment @ 1.2 s/rocket!
    server.exit_vehicle(operator, himars_id);
    server.vehicle_mut(grad_id, |v| {
        v.chassis.pos = glam::DVec3::new(SUPPLY_PAD_POS[0], ground_y, SUPPLY_PAD_POS[2] + 4.0);
        v.chassis.vel = glam::DVec3::ZERO;
        v.damage.consume_main_ammo();
        v.damage.consume_main_ammo();
        if let Some(s0) = v.per_slot_ammo.first_mut() {
            *s0 = 38;
        }
        v.rocket_tube_mask &= !0b11;
        v.last_fire_s = (v.tick_counter as f32) * 0.05;
        v.passive_reload_accum_s = 0.0;
    });
    // Wait 5.0 s idle + 2.5 s (>= 2 * 1.2 s) -> both empty tubes refill automatically!
    let grad_replenish_msgs = decode_sector0_packets(&server.ticks_all(154));
    let grad_full = latest_state(&grad_replenish_msgs, grad_id).expect("grad replenished state");
    assert_eq!(grad_full.hull_ammo_count, 40);
    assert_eq!(grad_full.rocket_tube_mask, (1_u64 << 40) - 1);
}

#[test]
fn pit_fall_ramming_preserves_vertical_velocity_and_ignores_pit_rim_blocks() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (tank_id, _) =
        server.spawn_via_command(operator, "s0 spawn m1a2_sepv3_abrams", "m1a2_sepv3_abrams");

    // Build a stone-walled pit in open ground around (30.5, -56, -24) with air floor inside and solid rim walls.
    {
        let world = server.dim_world();
        let blocks = world.resource::<Blocks>().clone();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        let mut reqs = Vec::new();
        for y in (GROUND_SURFACE_Y + 1)..=(GROUND_SURFACE_Y + 5) {
            for z in -29..=-19 {
                reqs.push(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(27, y, z),
                    new_state: stone,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
                reqs.push(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(33, y, z),
                    new_state: stone,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
            }
            for x in 27..=33 {
                // Rear pit rim at z = -19 and front pit wall at z = -29.
                reqs.push(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(x, y, -19),
                    new_state: stone,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
                reqs.push(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(x, y, -29),
                    new_state: stone,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
            }
        }
        world
            .resource_mut::<Messages<mcrs_minecraft_engine_world::block_update::BlockSetRequest>>()
            .write_batch(reqs);
    }
    server.ticks_all(2);

    // 1) Pure vertical drop inside the stone-walled pit: ramming MUST NOT fire or zero vel.y!
    server.vehicle_mut(tank_id, |v| {
        v.chassis.pos = glam::DVec3::new(30.5, ground_y + 4.5, -24.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::new(0.0, -5.0, 0.0);
    });
    server.ticks_all(12);
    let after_drop = server.vehicle_clone(tank_id);
    assert!(
        after_drop.chassis.pos.y < ground_y + 1.0,
        "tank falling vertically into pit must reach pit floor, y={}",
        after_drop.chassis.pos.y
    );

    // 2) Falling while grazing forward into the front stone wall (vel = (0, -4, -1.5)):
    //    horizontal braking from ramming MUST NEVER zero vel.y and MUST ignore rear rim wall!
    server.vehicle_mut(tank_id, |v| {
        v.chassis.pos = glam::DVec3::new(30.5, ground_y + 4.0, -25.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::new(0.0, -4.0, -1.5);
    });
    server.ticks_all(2);
    let mid_diag = server.vehicle_clone(tank_id);
    assert!(
        mid_diag.chassis.vel.y < -3.0,
        "ramming keep factor must preserve vertical fall velocity vel.y, got {}",
        mid_diag.chassis.vel.y
    );
    assert_ne!(
        server.block_at(30, GROUND_SURFACE_Y + 4, -19),
        BlockStateId::AIR,
        "rear pit rim block behind movement direction must never be broken by forward ramming"
    );
}

#[test]
fn blast_wave_event_broadcasts_for_he_detonation_and_ammo_cookoff() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let pzh_he = {
        let world = server.dim_world();
        world
            .resource::<VehicleCatalog>()
            .get("pzh_2000")
            .unwrap()
            .find_shell("l15a2_155_he")
            .expect("155mm HE")
            .clone()
    };
    server
        .dim_world()
        .write_message(PendingProjectileSpawn::from_shell(
            999,
            Some(operator),
            pzh_he,
            glam::DVec3::new(2.5, ground_y + 10.0, -15.5),
            glam::DVec3::NEG_Y,
            7,
        ));
    let exp_msgs = decode_sector0_packets(&server.ticks_all(12));
    let blast = exp_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::BlastWaveEvent(b) if b.source_kind == BLAST_SOURCE_EXPLOSION => Some(*b),
            _ => None,
        })
        .expect("155mm HE detonation must broadcast BLAST_SOURCE_EXPLOSION BlastWaveEvent");
    assert!((blast.tnt_eq_kg - 11.3).abs() < 1e-3);
    assert_eq!(blast.directivity, 0.0);
    let expected_r = (11.3_f32.cbrt() * 55.0).clamp(35.0, 260.0);
    assert!((blast.max_radius_m - expected_r).abs() < 1e-2);

    // Catastrophic ammo rack cookoff via `/s0 hit hull_ammo 500` also broadcasts BlastWaveEvent(Explosion).
    server.send_command(operator, "s0 hit hull_ammo 500");
    let cookoff_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(
        cookoff_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::BlastWaveEvent(b)
                if b.source_kind == BLAST_SOURCE_EXPLOSION && b.tnt_eq_kg >= 10.0
        )),
        "ammo cookoff turret toss must broadcast BLAST_SOURCE_EXPLOSION BlastWaveEvent"
    );
}

#[test]
fn himars_map_order_execute_fires_150m_500m_low_and_900m_high_without_stall() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (himars_id, _) = server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    let origin = glam::DVec3::new(-16.0, ground_y, 24.0);
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = origin;
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, himars_id);

    server.send_sector0(
        operator,
        &ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: himars_id,
            deploy: true,
        }),
    );
    server.ticks_all(70); // 3.5 s > 3.0 s deploy

    let cases = [
        ("150m low", [origin.x + 150.0, ground_y, origin.z], 0_u8),
        (
            "500m low",
            [origin.x + 353.55, ground_y, origin.z - 353.55],
            0_u8,
        ),
        ("350m high", [origin.x, ground_y, origin.z - 350.0], 1_u8),
        ("900m high", [origin.x, ground_y, origin.z - 900.0], 1_u8),
    ];

    for (label, target_a, arc) in cases {
        server.vehicle_mut(himars_id, |v| {
            v.weapon_cooldowns_s.fill(0.0);
        });
        server.send_sector0(
            operator,
            &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                vehicle_id: himars_id,
                mode: MODE_MLRS_MULTI_TARGET,
                arc,
                charge_index: 0xFF,
                mrsi_rounds: 0,
                salvo_count: 1,
                zone_radius_m: 0.0,
                target_a,
                target_b: None,
                extra_targets: Vec::new(),
            }),
        );
        let sol_msgs = decode_sector0_packets(&server.ticks_all(2));
        let sol = sol_msgs
            .iter()
            .find_map(|m| match m {
                ServerMessage::IndirectSolution(s) if s.vehicle_id == himars_id => Some(s.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label}: missing IndirectSolution"));
        assert!(
            sol.feasible && sol.reject_reason == 0,
            "{label}: expected feasible HIMARS solution, got {sol:?}"
        );
        if arc == 1 {
            let min_deg = if label.contains("900m") {
                60.0_f32
            } else {
                45.0_f32
            };
            assert!(
                sol.target_pitch_rad > min_deg.to_radians(),
                "{label}: high arc must elevate above {min_deg} deg, got {:.2} deg",
                sol.target_pitch_rad.to_degrees()
            );
        }

        server.send_sector0(
            operator,
            &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                vehicle_id: himars_id,
                action: ORDER_EXECUTE,
            }),
        );
        // Max slew is <= 100 deg yaw @ 18 deg/s (~5.5 s) + 75 deg pitch @ 12 deg/s (~6.3 s) -> 160 ticks = 8 s.
        let fire_msgs = decode_sector0_packets(&server.ticks_all(160));
        let launched = fire_msgs
            .iter()
            .filter(|m| {
                matches!(m, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == himars_id)
            })
            .count();
        assert_eq!(
            launched, 1,
            "{label}: HIMARS ORDER_EXECUTE must fire rocket with zero pitch-floor stall"
        );
        assert!(
            server
                .vehicle_clone(himars_id)
                .active_indirect_order
                .is_none(),
            "{label}: active indirect order must clear after launch"
        );
    }
}

#[test]
fn live_cursor_tracking_indirect_aim_slews_blooms_and_shrinks_with_solution_updates() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (pzh_id, _) = server.spawn_via_command(operator, "s0 spawn pzh_2000", "pzh_2000");
    let origin = glam::DVec3::new(0.0, ground_y, 22.0);
    server.vehicle_mut(pzh_id, |v| {
        v.chassis.pos = origin;
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        v.turret.yaw_rad = 0.0;
        v.turret.pitch_rad = 0.0;
        v.aim_bloom = 1.0;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, pzh_id);

    // 1) Hover IndirectAimRequest (NO ORDER_EXECUTE!) slews turret live & blooms aim_bloom!
    let target_1 = [140.0, ground_y, origin.z - 780.0];
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: pzh_id,
            mode: MODE_SPG_POINT,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: target_1,
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    server.ticks_all(12);
    let v_slewing = server.vehicle_clone(pzh_id);
    assert!(
        v_slewing.active_indirect_order.is_none(),
        "live cursor tracking must work without ORDER_EXECUTE"
    );
    assert!(
        v_slewing.turret.yaw_rad < -0.05 && v_slewing.turret.pitch_rad > 0.05,
        "PzH 2000 barrel must slew toward cursor on IndirectAimRequest, got yaw={:.3}, pitch={:.3}",
        v_slewing.turret.yaw_rad,
        v_slewing.turret.pitch_rad
    );
    assert!(
        v_slewing.aim_bloom > 1.10,
        "slewing turret must bloom aim_bloom above 1.0, got {:.3}",
        v_slewing.aim_bloom
    );

    // 2) Moving cursor by > 3.0 m blooms aim_bloom upward immediately!
    let bloom_before_move = v_slewing.aim_bloom;
    let target_2 = [180.0, ground_y, origin.z - 770.0];
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: pzh_id,
            mode: MODE_SPG_POINT,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: target_2,
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    server.ticks_all(2);
    let bloom_after_move = server.vehicle_clone(pzh_id).aim_bloom;
    assert!(
        bloom_after_move > bloom_before_move + 0.15,
        "cursor jump > 3 m must bloom aim_bloom immediately ({bloom_before_move:.3} -> {bloom_after_move:.3})"
    );

    // 3) Keep cursor stationary (refreshing keepalive at same target so turret finishes slewing),
    //    then stop sending requests for 1.3 s while still inside the 1.5 s live window and verify
    //    server automatically re-pushes shrinking IndirectSolutionMsg packets!
    for _ in 0..3 {
        server.send_sector0(
            operator,
            &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                vehicle_id: pzh_id,
                mode: MODE_SPG_POINT,
                arc: 0,
                charge_index: 0xFF,
                mrsi_rounds: 0,
                salvo_count: 1,
                zone_radius_m: 0.0,
                target_a: target_2,
                target_b: None,
                extra_targets: Vec::new(),
            }),
        );
        server.ticks_all(18);
    }
    // One final refresh once turret has settled on target_2; boost bloom slightly to guarantee long visible shrink window.
    server.vehicle_mut(pzh_id, |v| {
        v.aim_bloom = 2.6;
    });
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: pzh_id,
            mode: MODE_SPG_POINT,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: target_2,
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    server.ticks_all(1); // consume initial reply to the keepalive

    // Now send ZERO client packets for 26 ticks (1.3 s < 1.5 s live window) and collect auto-pushed solutions!
    let auto_push_msgs = decode_sector0_packets(&server.ticks_all(26));
    let pushed: Vec<_> = auto_push_msgs
        .iter()
        .filter_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == pzh_id => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert!(
        pushed.len() >= 3,
        "stationary live aim must auto-push shrinking IndirectSolution updates, got {} msgs",
        pushed.len()
    );
    let first = &pushed[0];
    let last = pushed.last().unwrap();
    assert!(
        last.aim_bloom < first.aim_bloom - 0.3,
        "auto-pushed aim_bloom must shrink cleanly ({:.3} -> {:.3})",
        first.aim_bloom,
        last.aim_bloom
    );
    assert!(
        last.disp_long_m < first.disp_long_m && last.disp_lat_m < first.disp_lat_m,
        "auto-pushed dispersion ellipse must shrink proportionally with aim_bloom"
    );
    server.exit_vehicle(operator, pzh_id);

    // 4) Hovering over Grad CabHazard does NOT spam CabHazard crew voice!
    let (grad_id, _) = server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    server.vehicle_mut(grad_id, |v| {
        v.chassis.pos = glam::DVec3::new(-16.0, ground_y, 22.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, grad_id);
    for _ in 0..4 {
        server.send_sector0(
            operator,
            &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                vehicle_id: grad_id,
                mode: MODE_MLRS_AREA,
                arc: 0,
                charge_index: 0xFF,
                mrsi_rounds: 0,
                salvo_count: 6,
                zone_radius_m: 12.0,
                target_a: [-16.0, ground_y, -178.0], // straight over cab -> CabHazard
                target_b: None,
                extra_targets: Vec::new(),
            }),
        );
    }
    let hover_msgs = decode_sector0_packets(&server.ticks_all(4));
    assert!(
        !has_crew_voice(&hover_msgs, grad_id, CrewVoiceKind::CabHazard),
        "IndirectAimRequest hover must NOT spam CabHazard crew voice"
    );
}

#[test]
fn grad_arrow_key_azimuth_sign_and_cab_exit_sides_for_grad_and_himars() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    // 1) Grad ManualQuadrantInput positive azimuth_delta_rad (->) must DECREASE turret.yaw_rad (turn RIGHT).
    let (grad_id, _) = server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    let grad_pos = glam::DVec3::new(0.0, ground_y, 20.0);
    server.vehicle_mut(grad_id, |v| {
        v.chassis.pos = grad_pos;
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        v.turret.yaw_rad = 0.0;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, grad_id);

    server.send_sector0(
        operator,
        &ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
            vehicle_id: grad_id,
            charge_index: 0xFF,
            arc: 0,
            salvo_count: 1,
            azimuth_delta_rad: 0.20, // RIGHT arrow -> increasing compass azimuth -> negative yaw_rad
            elevation_delta_rad: 0.0,
        }),
    );
    server.ticks_all(25);
    let yaw_after_right = server.vehicle_clone(grad_id).turret.yaw_rad;
    assert!(
        yaw_after_right < -0.15,
        "positive azimuth_delta_rad (Right arrow) must decrease turret.yaw_rad (turn RIGHT), got {yaw_after_right:.3}"
    );

    server.send_sector0(
        operator,
        &ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
            vehicle_id: grad_id,
            charge_index: 0xFF,
            arc: 0,
            salvo_count: 1,
            azimuth_delta_rad: -0.45, // LEFT arrow -> decreasing compass azimuth -> positive yaw_rad
            elevation_delta_rad: 0.0,
        }),
    );
    server.ticks_all(40);
    let yaw_after_left = server.vehicle_clone(grad_id).turret.yaw_rad;
    assert!(
        yaw_after_left > 0.15,
        "negative azimuth_delta_rad (Left arrow) must increase turret.yaw_rad (turn LEFT), got {yaw_after_left:.3}"
    );
    server.exit_vehicle(operator, grad_id);

    // 2) Cab exit sides for BOTH bm21_grad and m142_himars:
    //    driver_main -> hull-local LEFT (-X); commander_sight -> hull-local RIGHT (+X).
    let (himars_id, _) = server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    let himars_pos = glam::DVec3::new(-16.0, ground_y, 20.0);
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = himars_pos;
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });
    server.ticks_all(3);

    for (label, veh_id, veh_pos) in [
        ("bm21_grad", grad_id, grad_pos),
        ("m142_himars", himars_id, himars_pos),
    ] {
        for (seat_id, expect_left) in [("driver_main", true), ("commander_sight", false)] {
            server.move_player_near_vehicle(operator, veh_id);
            server.send_sector0(
                operator,
                &ClientMessage::SeatAction(SeatActionMsg {
                    vehicle_id: veh_id,
                    seat_id: seat_id.into(),
                    kind: SeatActionKind::Enter,
                }),
            );
            server.ticks_all(2);
            assert!(
                server.vehicle_clone(veh_id).seats.contains_key(seat_id),
                "{label}: failed to enter {seat_id}"
            );

            server.send_sector0(
                operator,
                &ClientMessage::SeatAction(SeatActionMsg {
                    vehicle_id: veh_id,
                    seat_id: seat_id.into(),
                    kind: SeatActionKind::Exit,
                }),
            );
            server.ticks_all(2);

            let exit_pos = {
                let world = server.dim_world();
                world
                    .query_filtered::<(&Owner, &Transform), With<Player>>()
                    .iter(world)
                    .find_map(|(o, tf)| (o.0 == operator).then_some(tf.translation))
                    .expect("operator transform")
            };
            let local_x = exit_pos.x - veh_pos.x;
            let local_z = exit_pos.z - veh_pos.z;
            if expect_left {
                assert!(
                    local_x < -1.5,
                    "{label} {seat_id} must exit on hull-local LEFT (-X), got local_x={local_x:.2} (pos={exit_pos:?})"
                );
            } else {
                assert!(
                    local_x > 1.5,
                    "{label} {seat_id} must exit on hull-local RIGHT (+X), got local_x={local_x:.2} (pos={exit_pos:?})"
                );
            }
            assert!(
                local_z < -0.5,
                "{label} {seat_id} cab exit must align forward near cab_z (< -0.5 m), got local_z={local_z:.2}"
            );
        }
    }
}

#[test]
fn artillery_lrf_direct_fire_eliminates_optic_parallax_at_200m_and_500m() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (target_id, _) =
        server.spawn_via_command(operator, "s0 target m1a2_sepv3_abrams", "m1a2_sepv3_abrams");

    for (spec_id, optic_pos_u) in [
        ("pzh_2000", [-11.5_f64, 44.5_f64, -14.5_f64]),
        ("msta_s_2s19m2", [11.5_f64, 49.5_f64, -13.8_f64]),
    ] {
        let (spg_id, _) =
            server.spawn_via_command(operator, &format!("s0 spawn {spec_id}"), spec_id);
        let spg_origin = glam::DVec3::new(30.0, ground_y, 20.0);
        server.vehicle_mut(spg_id, |v| {
            v.chassis.pos = spg_origin;
            v.chassis.yaw_rad = 0.0;
            v.chassis.vel = glam::DVec3::ZERO;
        });
        server.ticks_all(3);
        server.enter_vehicle(operator, spg_id);

        // World position of the optic (mirroring geo +X -> world -X and scaling 1/16).
        let sight_world = glam::DVec3::new(
            spg_origin.x - optic_pos_u[0] / 16.0,
            spg_origin.y + optic_pos_u[1] / 16.0,
            spg_origin.z + optic_pos_u[2] / 16.0,
        );

        for range_m in [200.0_f64, 500.0_f64] {
            let target_pos = glam::DVec3::new(30.0, ground_y, spg_origin.z - range_m);
            let target_aim_pt = glam::DVec3::new(target_pos.x, ground_y + 1.4, target_pos.z);
            // Realistic 1P scope far-ray point 2000 m out along the optic sightline (previously caused 20+ m shortfall!).
            let sight_dir = (target_aim_pt - sight_world).normalize();
            let far_aim_world = sight_world + sight_dir * 2000.0;
            let far_aim_f32 = [
                far_aim_world.x as f32,
                far_aim_world.y as f32,
                far_aim_world.z as f32,
            ];

            server.vehicle_mut(spg_id, |v| {
                v.chassis.pos = spg_origin;
                v.chassis.yaw_rad = 0.0;
                v.chassis.pitch_rad = 0.0;
                v.chassis.roll_rad = 0.0;
                v.chassis.vel = glam::DVec3::ZERO;
                v.chassis.angular_vel = glam::Vec3::ZERO;
                v.active_charge_index = 2; // C3 full charge (shallowest angle -> maximum parallax sensitivity!)
                v.lrf_zero_m = None;
                v.lrf_distance_m = None;
                v.lrf_target_y = None;
                v.lrf_hit_world = None;
                v.weapon_cooldowns_s.fill(0.0);
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = 0.0;
            });
            server.ticks_all(2);

            server.vehicle_mut(target_id, |v| {
                v.chassis.pos = target_pos;
                v.chassis.yaw_rad = 0.0;
                v.chassis.vel = glam::DVec3::ZERO;
            });

            server.send_sector0(
                operator,
                &ClientMessage::LrfPing(LrfPingMsg {
                    vehicle_id: spg_id,
                    aim_world: far_aim_f32,
                }),
            );
            server.send_sector0(
                operator,
                &drive_input(spg_id, 0.0, 0.0, true, far_aim_f32, false),
            );
            server.ticks_all(80);

            let v_pre = server.vehicle_clone(spg_id);
            let lrf_hit = v_pre
                .lrf_hit_world
                .unwrap_or_else(|| panic!("{spec_id} at {range_m} m must record lrf_hit_world"));
            let lrf_y = v_pre
                .lrf_target_y
                .unwrap_or_else(|| panic!("{spec_id} at {range_m} m must record lrf_target_y"));
            assert!((lrf_y - lrf_hit.y).abs() < 1e-6);

            server.send_sector0(
                operator,
                &drive_input(spg_id, 0.0, 0.0, true, far_aim_f32, true),
            );
            let fire_msgs = decode_sector0_packets(&server.ticks_all(2));
            server.send_sector0(
                operator,
                &drive_input(spg_id, 0.0, 0.0, true, far_aim_f32, false),
            );
            let spawn = fire_msgs
                .iter()
                .find_map(|m| match m {
                    ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == spg_id => {
                        Some(p.clone())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{spec_id} failed to fire at {range_m} m"));

            let impact = replay_spawned_projectile_to_y(&spawn, lrf_hit.y)
                .unwrap_or_else(|| panic!("{spec_id} at {range_m} m failed to cross target plane"));
            let err_m = (impact.x - lrf_hit.x).hypot(impact.z - lrf_hit.z);
            assert!(
                err_m <= 5.0,
                "{spec_id} 1P-optic V LRF at {range_m} m landed {err_m:.2} m off hit point (> 5.0 m! impact={impact:?}, hit={lrf_hit:?})"
            );

            // Direct-fire guided shell (slot 1: Excalibur / Krasnopol) must target exact `lrf_hit_world`
            // instead of the 2000 m far aim point!
            if (range_m - 500.0).abs() < 1.0 {
                server.vehicle_mut(spg_id, |v| {
                    v.loaded_ammo_slot = 1;
                    v.selected_ammo_slot = 1;
                    v.weapon_cooldowns_s.fill(0.0);
                });
                server.send_sector0(
                    operator,
                    &drive_input(spg_id, 0.0, 0.0, true, far_aim_f32, true),
                );
                server.ticks_all(1);
                server.send_sector0(
                    operator,
                    &drive_input(spg_id, 0.0, 0.0, true, far_aim_f32, false),
                );
                let guided_target = {
                    let world = server.dim_world();
                    world
                        .resource::<sector0_server::ballistics_plugin::ActiveProjectiles>()
                        .0
                        .iter()
                        .rev()
                        .find_map(|p| {
                            (p.owner_vehicle_id == spg_id)
                                .then(|| p.state.guidance.map(|g| g.target_pos))
                                .flatten()
                        })
                        .unwrap_or_else(|| {
                            panic!("{spec_id} direct-fire guided shell must carry ActiveGuidance")
                        })
                };
                assert!(
                    (guided_target - lrf_hit).length() < 1e-3,
                    "{spec_id} direct-fire guided shell must target lrf_hit_world ({lrf_hit:?}), not 2000 m far aim ({guided_target:?})"
                );

                // Panning > 3 deg away from the stale lrf_hit_world must NOT hijack the guided target.
                let panned_aim_world =
                    glam::DVec3::new(spg_origin.x + 250.0, ground_y + 1.4, spg_origin.z - 400.0);
                let panned_aim_f32 = [
                    panned_aim_world.x as f32,
                    panned_aim_world.y as f32,
                    panned_aim_world.z as f32,
                ];
                server.vehicle_mut(spg_id, |v| {
                    v.weapon_cooldowns_s.fill(0.0);
                });
                server.send_sector0(
                    operator,
                    &drive_input(spg_id, 0.0, 0.0, true, panned_aim_f32, true),
                );
                server.ticks_all(1);
                server.send_sector0(
                    operator,
                    &drive_input(spg_id, 0.0, 0.0, true, panned_aim_f32, false),
                );
                let panned_guided_target = {
                    let world = server.dim_world();
                    world
                        .resource::<sector0_server::ballistics_plugin::ActiveProjectiles>()
                        .0
                        .iter()
                        .rev()
                        .find_map(|p| {
                            (p.owner_vehicle_id == spg_id)
                                .then(|| p.state.guidance.map(|g| g.target_pos))
                                .flatten()
                        })
                        .unwrap_or_else(|| {
                            panic!("{spec_id} panned guided shell must carry ActiveGuidance")
                        })
                };
                assert!(
                    (panned_guided_target - panned_aim_world).length() < 1.0,
                    "{spec_id} panned guided shell must target live aim ({panned_aim_world:?}), not stale lrf_hit_world ({lrf_hit:?}); got {panned_guided_target:?}"
                );
            }
        }
        server.exit_vehicle(operator, spg_id);
    }
}

fn replay_rocket_spawn_to_y(
    spawn: &sector0_protocol::messages::ProjectileSpawnMsg,
    motor: &sector0_data::ammo::RocketMotorDef,
    target_y: f64,
) -> Option<glam::DVec3> {
    let mut state = ProjectileState::new(
        glam::DVec3::from_array(spawn.origin),
        glam::DVec3::new(
            f64::from(spawn.velocity[0]),
            f64::from(spawn.velocity[1]),
            f64::from(spawn.velocity[2]),
        ),
        spawn.drag_coeff,
    )
    .with_rocket_motor(motor.burn_time_s, motor.thrust_accel_mps2);
    for _ in 0..1400 {
        let (prev, cur) = step_guided_projectile(&mut state, CANONICAL_DT_S, None);
        if state.vel.y <= 0.0 && prev.y >= target_y && cur.y <= target_y && prev.y > cur.y {
            let alpha = ((prev.y - target_y) / (prev.y - cur.y)).clamp(0.0, 1.0);
            return Some(prev.lerp(cur, alpha));
        }
    }
    None
}

#[test]
fn grad_converged_area_salvo_lands_strictly_inside_circle() {
    use sector0_vehicle_physics::DeployPhase;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "GradSalvoOp",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (grad_id, _) = server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    let grad_pos = glam::DVec3::new(0.0, ground_y, 20.0);
    server.vehicle_mut(grad_id, |v| {
        v.chassis.pos = grad_pos;
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        v.deploy.phase = DeployPhase::Deployed;
        v.deploy.progress = 1.0;
        v.want_deploy = true;
        v.aim_bloom = 1.0;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, grad_id);

    let zone_radius_m = 30.0_f32;
    let target_a = [0.0_f64, ground_y, -480.0];
    let aim_req = IndirectAimRequestMsg {
        vehicle_id: grad_id,
        mode: MODE_MLRS_AREA,
        arc: 0,
        charge_index: 0xFF,
        mrsi_rounds: 0,
        salvo_count: 12,
        zone_radius_m,
        target_a,
        target_b: None,
        extra_targets: Vec::new(),
    };
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(aim_req.clone()),
    );
    let sol_msgs = decode_sector0_packets(&server.ticks_all(2));
    let sol = sol_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == grad_id => Some(s.clone()),
            _ => None,
        })
        .expect("Grad area IndirectSolution");
    assert!(sol.feasible, "Grad 500 m area target must be feasible");

    // Pre-settle turret and aim bloom to 100% convergence (1.0) before executing salvo.
    server.vehicle_mut(grad_id, |v| {
        v.turret.yaw_rad = 0.0;
        v.turret.pitch_rad = sol.target_pitch_rad;
        v.aim_bloom = 1.0;
    });
    server.send_sector0(operator, &ClientMessage::IndirectAimRequest(aim_req));
    server.ticks_all(1);
    server.vehicle_mut(grad_id, |v| {
        v.aim_bloom = 1.0;
    });
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: grad_id,
            action: ORDER_EXECUTE,
        }),
    );

    let mut rocket_spawns = Vec::new();
    for _ in 0..220 {
        let msgs = decode_sector0_packets(&server.ticks_all(1));
        for m in msgs {
            if let ServerMessage::ProjectileSpawn(p) = m
                && p.owner_vehicle_id == grad_id
            {
                rocket_spawns.push(p);
            }
        }
        if rocket_spawns.len() >= 12 {
            break;
        }
    }
    assert_eq!(
        rocket_spawns.len(),
        12,
        "Grad 12-rocket MODE_MLRS_AREA salvo must fire all 12 rockets"
    );

    let motor = {
        let catalog = server.dim_world().resource::<VehicleCatalog>();
        catalog
            .get("bm21_grad")
            .expect("grad spec")
            .find_shell("9m22u_122_rocket")
            .expect("grad rocket")
            .rocket_motor
            .clone()
            .expect("grad rocket motor")
    };
    for (idx, spawn) in rocket_spawns.iter().enumerate() {
        let impact = replay_rocket_spawn_to_y(spawn, &motor, ground_y)
            .unwrap_or_else(|| panic!("Grad rocket #{idx} failed to cross target ground plane"));
        let dist_m = (impact.x - target_a[0]).hypot(impact.z - target_a[2]);
        assert!(
            dist_m <= f64::from(zone_radius_m),
            "Grad rocket #{idx} landed {dist_m:.2} m from center (> {zone_radius_m:.1} m circle; impact={impact:?})"
        );
    }
}

#[test]
fn himars_per_pin_convergence_independent_and_cep_scales() {
    use sector0_server::indirect_fire::{HIMARS_PIN_INITIAL_BLOOM, build_active_guidance};
    use sector0_vehicle_physics::DeployPhase;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "HimarsPinOp",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (himars_id, _) = server.spawn_via_command(operator, "s0 spawn m142_himars", "m142_himars");
    server.vehicle_mut(himars_id, |v| {
        v.chassis.pos = glam::DVec3::new(0.0, ground_y, 20.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        v.deploy.phase = DeployPhase::Deployed;
        v.deploy.progress = 1.0;
        v.want_deploy = true;
        v.aim_bloom = 1.0;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, himars_id);

    // Both pins sit > 20 deg off cab centerline so HIMARS low-arc shots clear cab_exclusion_zone.
    let pin_1 = [-300.0_f64, ground_y, -500.0];
    let pin_2 = [300.0_f64, ground_y, -500.0];
    let pin_3 = [-260.0_f64, ground_y, -560.0];

    // 1) Place pin #1 and let it settle over > aim_settle_time_s (2.0 s = 40 ticks).
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: pin_1,
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    server.ticks_all(1);
    let after_pin1 = server.vehicle_clone(himars_id);
    assert_eq!(after_pin1.himars_pin_locks.len(), 1);
    assert!(
        after_pin1.himars_pin_locks[0].1 > 2.5,
        "fresh pin #1 must start near HIMARS_PIN_INITIAL_BLOOM ({HIMARS_PIN_INITIAL_BLOOM}), got {}",
        after_pin1.himars_pin_locks[0].1
    );

    server.ticks_all(45);
    let settled_pin1 = server.vehicle_clone(himars_id);
    assert!(
        (settled_pin1.himars_pin_locks[0].1 - 1.0).abs() < 1e-4,
        "pin #1 must converge to 1.0 after settle window, got {}",
        settled_pin1.himars_pin_locks[0].1
    );

    // 2) Add pin #2 later -> pin #1 MUST stay converged at 1.0 while pin #2 starts near 2.8!
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 2,
            zone_radius_m: 0.0,
            target_a: pin_1,
            target_b: None,
            extra_targets: vec![pin_2],
        }),
    );
    server.ticks_all(1);
    let both_pins = server.vehicle_clone(himars_id);
    assert_eq!(both_pins.himars_pin_locks.len(), 2);
    assert!(
        (both_pins.himars_pin_locks[0].1 - 1.0).abs() < 1e-4,
        "pin #1 must remain converged at 1.0 when pin #2 is added, got {}",
        both_pins.himars_pin_locks[0].1
    );
    assert!(
        both_pins.himars_pin_locks[1].1 > 2.5,
        "newly added pin #2 must start near 2.8, got {}",
        both_pins.himars_pin_locks[1].1
    );

    // 3) Simulate closing the map (no IndirectAimRequest for 45 ticks = 2.25 s > 1.5 s live window):
    //    pin #2 converges to 1.0 while map is closed, and reopening with IndirectAimRequest
    //    preserves both converged pins with ZERO convergence loss!
    server.ticks_all(45);
    let settled_during_pause = server.vehicle_clone(himars_id);
    assert_eq!(settled_during_pause.himars_pin_locks.len(), 2);
    assert!(
        (settled_during_pause.himars_pin_locks[0].1 - 1.0).abs() < 1e-4
            && (settled_during_pause.himars_pin_locks[1].1 - 1.0).abs() < 1e-4,
        "pin #1 and pin #2 must converge to 1.0 across map-close pause, got {:?}",
        settled_during_pause.himars_pin_locks
    );
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 2,
            zone_radius_m: 0.0,
            target_a: pin_1,
            target_b: None,
            extra_targets: vec![pin_2],
        }),
    );
    server.ticks_all(1);
    let reopened = server.vehicle_clone(himars_id);
    assert_eq!(reopened.himars_pin_locks.len(), 2);
    assert!(
        (reopened.himars_pin_locks[0].1 - 1.0).abs() < 1e-4
            && (reopened.himars_pin_locks[1].1 - 1.0).abs() < 1e-4,
        "reopening map with same pins must preserve convergence without reset, got {:?}",
        reopened.himars_pin_locks
    );

    // 4) Add fresh pin #3 and immediately execute -> queued shots capture distinct per-pin blooms
    //    (1.0, 1.0, >2.4), AND ORDER_EXECUTE clears himars_pin_locks so re-pinning starts fresh!
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: himars_id,
            mode: MODE_MLRS_MULTI_TARGET,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 3,
            zone_radius_m: 0.0,
            target_a: pin_1,
            target_b: None,
            extra_targets: vec![pin_2, pin_3],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: himars_id,
            action: ORDER_EXECUTE,
        }),
    );
    server.ticks_all(1);
    let exec_veh = server.vehicle_clone(himars_id);
    let order = exec_veh
        .active_indirect_order
        .as_ref()
        .expect("HIMARS multi-target order");
    assert_eq!(order.pending_shots.len(), 3);
    assert!(
        (order.pending_shots[0].pin_bloom - 1.0).abs() < 1e-4,
        "shot #1 must capture converged pin_bloom=1.0, got {}",
        order.pending_shots[0].pin_bloom
    );
    assert!(
        (order.pending_shots[1].pin_bloom - 1.0).abs() < 1e-4,
        "shot #2 must capture converged pin_bloom=1.0, got {}",
        order.pending_shots[1].pin_bloom
    );
    assert!(
        order.pending_shots[2].pin_bloom > 2.4,
        "shot #3 must capture unconverged pin_bloom, got {}",
        order.pending_shots[2].pin_bloom
    );
    assert!(
        exec_veh.himars_pin_locks.is_empty(),
        "ORDER_EXECUTE must clear himars_pin_locks so re-pinning after firing starts fresh, got {:?}",
        exec_veh.himars_pin_locks
    );

    // 5) Verify build_active_guidance CEP scales cleanly with pin_bloom (<= 1.6 m at 1.0; wider at 2.8).
    let gmlrs = {
        let catalog = server.dim_world().resource::<VehicleCatalog>();
        catalog
            .get("m142_himars")
            .expect("himars spec")
            .shells
            .first()
            .expect("gmlrs shell")
            .clone()
    };
    let mut max_converged_cep = 0.0_f64;
    let mut max_fresh_cep = 0.0_f64;
    for seed in 1_u64..=64 {
        let g_conv = build_active_guidance(&gmlrs, glam::DVec3::from_array(pin_1), 12.0, seed, 1.0)
            .expect("converged guidance");
        let g_fresh = build_active_guidance(
            &gmlrs,
            glam::DVec3::from_array(pin_2),
            12.0,
            seed,
            HIMARS_PIN_INITIAL_BLOOM,
        )
        .expect("fresh guidance");
        max_converged_cep = max_converged_cep.max(g_conv.cep_bias.length());
        max_fresh_cep = max_fresh_cep.max(g_fresh.cep_bias.length());
    }
    assert!(
        max_converged_cep <= 1.6 + 1e-6,
        "converged HIMARS pin CEP must stay <= 1.6 m, got {max_converged_cep:.3}"
    );
    assert!(
        max_fresh_cep > 12.0 && max_fresh_cep <= 17.8 + 1e-4,
        "fresh HIMARS pin CEP at bloom=2.8 must expand up to 17.8 m, got {max_fresh_cep:.3}"
    );
}

#[test]
fn unoccupied_spawned_vehicle_hidden_until_spotted_then_red_blip() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "SpotFowOp",
        DVec3::new(-8.0, ground_y, -32.0),
        180.0,
        0.0,
    );

    let (t90_id, t90_team) =
        server.spawn_via_command(operator, "s0 spawn t90m_proryv", "t90m_proryv");
    assert_eq!(t90_team, TEAM_FRIENDLY);
    let t90_pos = glam::DVec3::new(-8.0, ground_y, -72.0);
    server.vehicle_mut(t90_id, |v| {
        v.chassis.pos = t90_pos;
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
    });

    // 1) Unoccupied spawned vehicle must NOT appear on TacticalMapSnapshot before spotting.
    let pre_msgs = decode_sector0_packets(&server.ticks_all(8));
    let pre_snap = pre_msgs
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(s) => Some(s.clone()),
            _ => None,
        })
        .expect("pre-spot TacticalMapSnapshot");
    assert!(
        !pre_snap.blips.iter().any(|b| b.id == t90_id),
        "unoccupied spawned vehicle must stay hidden under Fog of War before spotting"
    );

    // 2) Spot it manually via X (`SpotTargetRequest`) -> succeeds & appears as a red TEAM_ENEMY blip!
    let eye = [-8.0_f64, ground_y + 2.0, -32.0];
    let to_t90 = ((t90_pos + glam::DVec3::Y * 1.2) - glam::DVec3::from_array(eye))
        .normalize()
        .as_vec3();
    server.send_sector0(
        operator,
        &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: eye,
            look_dir: to_t90.to_array(),
            flags: 0,
        }),
    );
    let post_msgs = decode_sector0_packets(&server.ticks_all(8));
    let fb = post_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::SpotFeedback(f) => Some(*f),
            _ => None,
        })
        .expect("SpotFeedback on unoccupied vehicle");
    assert!(fb.hit && fb.target_id == Some(t90_id));

    let post_snap = post_msgs
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(s) => Some(s.clone()),
            _ => None,
        })
        .expect("post-spot TacticalMapSnapshot");
    let blip = post_snap
        .blips
        .iter()
        .find(|b| b.id == t90_id)
        .expect("spotted unoccupied vehicle must appear in TacticalMapSnapshot");
    assert_eq!(
        blip.team, TEAM_ENEMY,
        "spotted unoccupied vehicle must render as a red TEAM_ENEMY blip"
    );
}

#[test]
fn advisory_obstacle_allows_execute_and_crater_rim_clears() {
    use sector0_ballistics::{
        IndirectArc, IndirectRejectReason, IndirectSolveInput, solve_indirect_ballistics,
    };
    use sector0_vehicle_physics::DeployPhase;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "ObstacleOp",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (grad_id, _) = server.spawn_via_command(operator, "s0 spawn bm21_grad", "bm21_grad");
    server.vehicle_mut(grad_id, |v| {
        v.chassis.pos = glam::DVec3::new(0.0, ground_y, 20.0);
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        v.deploy.phase = DeployPhase::Deployed;
        v.deploy.progress = 1.0;
        v.want_deploy = true;
        v.aim_bloom = 1.0;
    });
    server.ticks_all(3);
    server.enter_vehicle(operator, grad_id);

    // Build a tall stone wall directly across Grad's low-arc trajectory inside loaded chunks.
    {
        let world = server.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .expect("single dim");
        let stone = world
            .resource::<Blocks>()
            .default_state("minecraft:stone")
            .expect("stone");
        for dx in -4..=4 {
            for dy in 0..=80 {
                world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(dx, GROUND_SURFACE_Y + dy, -12),
                    new_state: stone,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
            }
        }
    }
    server.ticks_all(2);

    // 1) Aim through the tall wall -> IndirectSolution flags advisory ObstacleBlocked (code 3),
    //    yet ORDER_EXECUTE STILL builds an ActiveIndirectOrder and warns TargetBlocked!
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: grad_id,
            mode: MODE_MLRS_AREA,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 6,
            zone_radius_m: 16.0,
            target_a: [0.0, ground_y, -420.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let sol_msgs = decode_sector0_packets(&server.ticks_all(2));
    let sol = sol_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == grad_id => Some(s.clone()),
            _ => None,
        })
        .expect("Grad obstacle IndirectSolution");
    assert!(!sol.feasible, "obstructed arc must report feasible=false");
    assert_eq!(
        sol.reject_reason,
        IndirectRejectReason::ObstacleBlocked as u8,
        "reject_reason must be ObstacleBlocked (3)"
    );
    assert!(
        sol.obstacle_hit.is_some(),
        "advisory red X obstacle_hit must be populated"
    );

    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: grad_id,
            action: ORDER_EXECUTE,
        }),
    );
    let exec_msgs = decode_sector0_packets(&server.ticks_all(2));
    assert!(
        server
            .vehicle_clone(grad_id)
            .active_indirect_order
            .is_some(),
        "advisory ObstacleBlocked must STILL allow ORDER_EXECUTE to create ActiveIndirectOrder"
    );
    assert!(
        has_crew_voice(&exec_msgs, grad_id, CrewVoiceKind::TargetBlocked),
        "executing through advisory obstacle should emit TargetBlocked crew warning"
    );

    // Genuine hard error (OutOfRange) must STILL reject ORDER_EXECUTE.
    server.vehicle_mut(grad_id, |v| {
        v.active_indirect_order = None;
    });
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: grad_id,
            mode: MODE_MLRS_AREA,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 6,
            zone_radius_m: 16.0,
            target_a: [0.0, ground_y, -9000.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    server.ticks_all(2);
    server.send_sector0(
        operator,
        &ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: grad_id,
            action: ORDER_EXECUTE,
        }),
    );
    server.ticks_all(2);
    assert!(
        server
            .vehicle_clone(grad_id)
            .active_indirect_order
            .is_none(),
        "hard OutOfRange error must still block ORDER_EXECUTE"
    );

    // 2) Crater rim within 16 m horiz & <= 6.5 m above target must NOT trigger false ObstacleBlocked.
    let (grad_spec, grad_rocket) = {
        let catalog = server.dim_world().resource::<VehicleCatalog>();
        let spec = catalog.get("bm21_grad").expect("grad").clone();
        let shell = spec.find_shell("9m22u_122_rocket").expect("rocket").clone();
        (spec, shell)
    };
    let target = glam::DVec3::new(0.0, ground_y, -500.0);
    let input = IndirectSolveInput {
        origin: glam::DVec3::new(0.0, ground_y + 2.0, 20.0),
        target,
        hull_yaw_rad: 0.0,
        arc: IndirectArc::Low,
        charge_index: None,
        is_deployed: true,
        jack_disabled: false,
        fcc_disabled: false,
        aim_bloom: 1.0,
    };
    let rim_sol = solve_indirect_ballistics(&grad_spec, &grad_rocket, &input, |a, b| {
        // Simulate a 4 m high crater lip 8 m short of target (z = -492).
        let rim_z = target.z + 8.0;
        let rim_top = target.y + 4.0;
        if (a.z >= rim_z && b.z <= rim_z) || (b.z >= rim_z && a.z <= rim_z) {
            let dz = b.z - a.z;
            if dz.abs() > 1e-6 {
                let t = ((rim_z - a.z) / dz).clamp(0.0, 1.0);
                let hit = a.lerp(b, t);
                if hit.y <= rim_top {
                    return Some(hit);
                }
            }
        }
        None
    });
    assert!(
        rim_sol.feasible
            && rim_sol.reject_reason == IndirectRejectReason::None
            && rim_sol.obstacle_hit.is_none(),
        "crater rim near target must NOT trigger false ObstacleBlocked: {rim_sol:?}"
    );
}

#[test]
fn artillery_bloom_scales_with_aim_error_up_to_cap_and_settles() {
    use sector0_server::indirect_fire::MAX_AIM_BLOOM;
    use sector0_vehicle_physics::DeployPhase;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let operator = server.join_player_facing(
        OPERATOR_UUID,
        "BloomScaleOp",
        DVec3::new(0.0, ground_y, 24.0),
        180.0,
        0.0,
    );

    let (pzh_id, _) = server.spawn_via_command(operator, "s0 spawn pzh_2000", "pzh_2000");
    let origin = glam::DVec3::new(0.0, ground_y, 20.0);
    server.vehicle_mut(pzh_id, |v| {
        v.chassis.pos = origin;
        v.chassis.yaw_rad = 0.0;
        v.chassis.vel = glam::DVec3::ZERO;
        v.deploy.phase = DeployPhase::Deployed;
        v.deploy.progress = 1.0;
        v.want_deploy = true;
        v.turret.yaw_rad = 0.0;
        v.turret.pitch_rad = 0.0;
        v.aim_bloom = 1.0;
    });
    server.ticks_all(2);
    server.enter_vehicle(operator, pzh_id);

    // 1) Moderate off-axis aim (~20 deg yaw + elevation error) blooms proportionally above 1.0, below MAX_AIM_BLOOM.
    let target_mid = [280.0, ground_y, origin.z - 750.0];
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: pzh_id,
            mode: MODE_SPG_POINT,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: target_mid,
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let mid_sol = decode_sector0_packets(&server.ticks_all(1))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == pzh_id => Some(s),
            _ => None,
        })
        .expect("mid-error IndirectSolution");
    assert!(
        mid_sol.aim_bloom > 1.5 && mid_sol.aim_bloom < MAX_AIM_BLOOM - 0.5,
        "moderate angular error must bloom proportionally below cap ({MAX_AIM_BLOOM}), got {:.3}",
        mid_sol.aim_bloom
    );

    // 2) Sweeping to a far opposite azimuth (~165 deg error) pushes bloom all the way to MAX_AIM_BLOOM (4.5)!
    let target_far = [200.0, ground_y, origin.z + 750.0];
    server.send_sector0(
        operator,
        &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: pzh_id,
            mode: MODE_SPG_POINT,
            arc: 0,
            charge_index: 0xFF,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: target_far,
            target_b: None,
            extra_targets: Vec::new(),
        }),
    );
    let far_sol = decode_sector0_packets(&server.ticks_all(1))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::IndirectSolution(s) if s.vehicle_id == pzh_id => Some(s),
            _ => None,
        })
        .expect("far-error IndirectSolution");
    assert!(
        (far_sol.aim_bloom - MAX_AIM_BLOOM).abs() < 1e-3,
        "large azimuth sweep must cap bloom at MAX_AIM_BLOOM ({MAX_AIM_BLOOM}), got {:.3}",
        far_sol.aim_bloom
    );
    assert!(
        far_sol.disp_long_m > mid_sol.disp_long_m * 1.3,
        "dispersion ellipse must expand with larger bloom ({:.2} vs {:.2})",
        far_sol.disp_long_m,
        mid_sol.disp_long_m
    );

    // 3) Holding cursor stationary lets barrel converge and bloom track smoothly down to 1.0!
    let mut mid_slew_bloom = MAX_AIM_BLOOM;
    for round in 0..14 {
        server.send_sector0(
            operator,
            &ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                vehicle_id: pzh_id,
                mode: MODE_SPG_POINT,
                arc: 0,
                charge_index: 0xFF,
                mrsi_rounds: 0,
                salvo_count: 1,
                zone_radius_m: 0.0,
                target_a: target_far,
                target_b: None,
                extra_targets: Vec::new(),
            }),
        );
        server.ticks_all(20);
        if round == 6 {
            mid_slew_bloom = server.vehicle_clone(pzh_id).aim_bloom;
        }
    }
    assert!(
        mid_slew_bloom < MAX_AIM_BLOOM - 0.5 && mid_slew_bloom > 1.2,
        "mid-slew bloom must track downward smoothly as barrel closes angular error, got {mid_slew_bloom:.3}"
    );
    let settled_bloom = server.vehicle_clone(pzh_id).aim_bloom;
    assert!(
        (settled_bloom - 1.0).abs() < 1e-3,
        "bloom must settle cleanly to 1.0 once barrel converges on target, got {settled_bloom:.4}"
    );
}
